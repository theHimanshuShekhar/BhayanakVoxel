//! The clips of the light test set (#828): each is drawn a frame at a time on a 60 Hz clock, its
//! histories kept from frame to frame, and is the same camera path, events and scene on every run.
//!
//! A clip list names each clip's parts. A part stands at a still's place or in a built scene, moves
//! by keys, and has events: an Edit through the game's Edit path, a jump of the World clock, or a
//! block that moves. The renderer draws no moving body, so the block moves by changing Voxels.
//!
//! A clip is drawn twice. The first pass is the clip: its frames, its flicker, its settle times and
//! its GPU times. The second replays it and draws the Reference at five moments, so that the
//! Reference leaves the clip's own histories as they were.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::time::Duration;

use brick_store::{Brick, BrickCoord, BrickStore, Budget, Material, VOXELS_PER_METRE, VoxelCoord};
use net::{EditMode, ServerEnd, Shape, loopback};
use planet_gen::planet::Planet;
use render::daylight::SkyFit;
use render::{Camera, DaySky, Image, Offscreen, ReferenceExposure, ReferenceMean};
use serde::Deserialize;
use sim::Predictor;

use super::super::at::Shot;
use super::super::run::{CAVE_SPP_FACTOR, Options, sky_frame};
use super::super::scenes;
use super::super::tour::{self, Found, Settings, Sun};
use super::metrics::{self, Flicker};
use super::output::{self, Run, Sheet, Writer};
use super::store::{Facts, References};
use super::{Lands, scene_gpu, scene_sky};
use crate::bench::convergence::score;
use crate::loader::Loader;
use crate::showcase::offline::{follow, stream_to};
use crate::tool::Tool;
use crate::world::World;

/// Frames a second of a clip, on its own clock.
pub const FPS: u32 = 60;
/// A frame of that clock.
const STEP: Duration = Duration::from_micros(16_667);
/// Frames drawn at a part's first camera before its first frame: some to meter the view, then the
/// exposure is set at once, then the histories fill.
const METER_FRAMES: u32 = 16;
const WARM_FRAMES: u32 = 96;
/// The moments the Reference is drawn at, in tenths of the clip.
const MOMENTS: [u32; 5] = [1, 3, 5, 7, 9];
/// How far the Moon is turned from the way a clip's first camera looks (degrees).
const MOON_BEARING: f64 = 25.0;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct List {
    clip: Vec<Clip>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Clip {
    pub name: String,
    /// The plain words for a person.
    pub title: String,
    /// Part of the named small set.
    #[serde(default)]
    pub small: bool,
    pub part: Vec<Part>,
}

impl Clip {
    pub fn frames(&self) -> u32 {
        self.part.iter().map(|p| p.frames).sum()
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Part {
    /// The still whose place, time and stamps the part has, and whose camera its keys are from.
    pub place: Option<String>,
    /// A built scene, in place of `place`: the keys are then in the scene's metres.
    pub scene: Option<scenes::Kind>,
    /// The World clock's time of day, where it is not the still's.
    pub time: Option<f64>,
    pub frames: u32,
    #[serde(default)]
    pub keys: Vec<Key>,
    #[serde(default)]
    pub events: Vec<Event>,
    /// The ground streams in as the camera flies, by the stepped loader: it arrives at the same
    /// frame on any machine.
    #[serde(default)]
    pub stream: bool,
    /// The camera walks from the mouth of the bench's cave to its inside, in place of keys.
    #[serde(default)]
    pub cave: bool,
    /// The keys are joined by straight speeds, not eased.
    #[serde(default)]
    pub linear: bool,
}

/// Where the camera is at a frame: `eye` is `[right, up, back]` metres in the part's frame, `yaw`
/// degrees right of its heading and `pitch` degrees up from level (the still's if not said).
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Key {
    pub frame: u32,
    #[serde(default)]
    pub eye: [f64; 3],
    #[serde(default)]
    pub yaw: f64,
    pub pitch: Option<f64>,
}

/// Something that happens in a part. Points are in metres of the part's frame.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Event {
    /// The game's dig, a cube of `radius` Voxels, aimed at `at`.
    Dig {
        frame: u32,
        at: [f64; 3],
        radius: u16,
        label: String,
    },
    /// The game's place of `material`, aimed at `at`.
    Place {
        frame: u32,
        at: [f64; 3],
        radius: u16,
        material: String,
        label: String,
    },
    /// The World clock jumps to `time`.
    Time {
        frame: u32,
        time: f64,
        label: String,
    },
    /// A box of `size` (width, height, depth, metres) moves its base from `from` to `to` over the
    /// frames `frame` to `until`.
    Block {
        frame: u32,
        until: u32,
        from: [f64; 3],
        to: [f64; 3],
        size: [f64; 3],
        material: String,
    },
}

impl Event {
    pub fn frame(&self) -> u32 {
        match self {
            Self::Dig { frame, .. }
            | Self::Place { frame, .. }
            | Self::Time { frame, .. }
            | Self::Block { frame, .. } => *frame,
        }
    }

    /// The name of the light's change the event makes, whose settle time is measured.
    fn change(&self) -> Option<&str> {
        match self {
            Self::Dig { label, .. } | Self::Place { label, .. } | Self::Time { label, .. } => {
                Some(label)
            }
            Self::Block { .. } => None,
        }
    }
}

/// The clips of `text`, whose places are stills of `stills`.
pub fn parse(text: &str, stills: &[Shot]) -> Result<Vec<Clip>, String> {
    let list: List = toml::from_str(text).map_err(|e| e.to_string())?;
    for clip in &list.clip {
        super::check_name(&clip.name)?;
        if clip.part.is_empty() {
            return Err(format!("{}: a clip has a part", clip.name));
        }
        for part in &clip.part {
            let wrong = |why: &str| Err(format!("{}: {why}", clip.name));
            if part.place.is_some() == part.scene.is_some() {
                return wrong("a part has a place or a scene");
            }
            if let Some(place) = &part.place
                && !stills.iter().any(|s| s.name.as_ref() == Some(place))
            {
                return wrong("no still of that place");
            }
            if part.frames == 0 {
                return wrong("a part has frames");
            }
            if part.cave != part.keys.is_empty() {
                return wrong("a part has keys, or walks into the cave");
            }
            if part.keys.windows(2).any(|k| k[0].frame >= k[1].frame) {
                return wrong("the keys are in the order of their frames");
            }
            if part.events.iter().any(|e| e.frame() >= part.frames) {
                return wrong("an event is after the part's end");
            }
            let edits = part
                .events
                .iter()
                .any(|e| matches!(e, Event::Dig { .. } | Event::Place { .. }));
            if edits && part.scene.is_none() {
                return wrong("an Edit is made in a built scene");
            }
            if part.stream && part.place.is_none() {
                return wrong("only a place of the Planet streams");
            }
        }
    }
    Ok(list.clip)
}

/// The frames of each part of a clip that is drawn in `total` frames, in proportion.
fn part_frames(clip: &Clip, total: u32) -> Vec<u32> {
    let whole = u64::from(clip.frames().max(1));
    let mut done = 0u64;
    let mut end = 0u64;
    clip.part
        .iter()
        .map(|p| {
            done += u64::from(p.frames);
            let next = (done * u64::from(total) / whole).max(end + 1);
            let n = next - end;
            end = next;
            n as u32
        })
        .collect()
}

/// The frame of the drawn part (of `drawn` frames) that the list's `frame` (of `listed`) is.
fn drawn_frame(frame: u32, listed: u32, drawn: u32) -> u32 {
    (u64::from(frame) * u64::from(drawn) / u64::from(listed.max(1))) as u32
}

/// The frames of a clip of `total` that the Reference is drawn at.
fn moments(total: u32) -> [u32; 5] {
    MOMENTS.map(|tenths| (u64::from(total) * u64::from(tenths) / 10) as u32)
}

fn smooth(t: f64) -> f64 {
    t * t * (3.0 - 2.0 * t)
}

fn mix(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// The camera's eye, yaw and pitch at the list's frame `frame`.
fn pose(keys: &[Key], frame: f64, linear: bool, pitch: f64) -> ([f64; 3], f64, f64) {
    let after = keys.iter().position(|k| f64::from(k.frame) > frame);
    let (a, b) = match after {
        Some(0) => (keys[0], keys[0]),
        Some(i) => (keys[i - 1], keys[i]),
        None => (keys[keys.len() - 1], keys[keys.len() - 1]),
    };
    let span = f64::from(b.frame) - f64::from(a.frame);
    let mut t = if span > 0.0 {
        ((frame - f64::from(a.frame)) / span).clamp(0.0, 1.0)
    } else {
        0.0
    };
    if !linear {
        t = smooth(t);
    }
    (
        std::array::from_fn(|i| mix(a.eye[i], b.eye[i], t)),
        mix(a.yaw, b.yaw, t),
        mix(a.pitch.unwrap_or(pitch), b.pitch.unwrap_or(pitch), t),
    )
}

type V3 = [f64; 3];

fn add(a: V3, b: V3) -> V3 {
    std::array::from_fn(|i| a[i] + b[i])
}

fn sub(a: V3, b: V3) -> V3 {
    std::array::from_fn(|i| a[i] - b[i])
}

fn scale(a: V3, s: f64) -> V3 {
    a.map(|c| c * s)
}

fn dot(a: V3, b: V3) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn length(a: V3) -> f64 {
    dot(a, a).sqrt()
}

fn unit(a: V3) -> V3 {
    scale(a, 1.0 / length(a))
}

/// `v` with its part along `up` taken out, as a unit vector.
fn level(v: V3, up: V3) -> V3 {
    unit(sub(v, scale(up, dot(v, up))))
}

/// The frame a part's points are in.
#[derive(Clone)]
struct Frame {
    origin: V3,
    forward: V3,
    up: V3,
    /// The pitch of the still's camera, in degrees.
    pitch: f64,
    /// On the Planet, heights follow the ground.
    ground: Option<&'static Planet>,
}

impl Frame {
    /// The frame of a built scene: its own metres, looking along `-z`.
    fn scene() -> Self {
        Self {
            origin: scenes::at([0.0; 3]),
            forward: [0.0, 0.0, -1.0],
            up: [0.0, 1.0, 0.0],
            pitch: 0.0,
            ground: None,
        }
    }

    /// The frame of a still's camera on the Planet.
    fn place(planet: &'static Planet, camera: V3, target: V3) -> Self {
        let up = unit(camera);
        let look = unit(sub(target, camera));
        Self {
            origin: camera,
            forward: level(look, up),
            up,
            pitch: dot(look, up).clamp(-1.0, 1.0).asin().to_degrees(),
            ground: Some(planet),
        }
    }

    fn right(&self) -> V3 {
        cross(self.forward, self.up)
    }

    /// The eye's height over the ground where the frame starts, in Voxels.
    fn stand(&self) -> f64 {
        self.ground.map_or(0.0, |planet| {
            length(self.origin) - planet.sea_radius() - planet.ground_height(unit(self.origin))
        })
    }

    /// The point `[right, up, back]` metres of the frame, `stand` Voxels higher than the ground's
    /// own height on the Planet.
    fn point(&self, [r, u, b]: V3, stand: f64) -> V3 {
        let v = VOXELS_PER_METRE;
        let flat = add(
            self.origin,
            add(scale(self.right(), r * v), scale(self.forward, -b * v)),
        );
        match self.ground {
            Some(planet) => {
                let up = unit(flat);
                let radius = planet.sea_radius() + planet.ground_height(up) + stand + u * v;
                scale(up, radius)
            }
            None => add(flat, scale(self.up, u * v)),
        }
    }

    fn camera(&self, eye: V3, yaw: f64, pitch: f64) -> Camera {
        let position = self.point(eye, self.stand());
        let up = if self.ground.is_some() {
            unit(position)
        } else {
            self.up
        };
        let forward = level(self.forward, up);
        let (s, c) = yaw.to_radians().sin_cos();
        let heading = add(scale(forward, c), scale(cross(forward, up), s));
        let (s, c) = pitch.to_radians().sin_cos();
        let direction = add(scale(heading, c), scale(up, s));
        tour::camera_of(position, add(position, scale(direction, 1_000.0)))
    }
}

/// The walk from the cave's mouth to its inside: each way point's place and the way it looks.
#[derive(Clone, Copy)]
struct CaveWalk {
    points: [V3; 3],
    looks: [V3; 2],
}

impl CaveWalk {
    fn camera(&self, t: f64) -> Camera {
        let [a, b, c] = self.points;
        let (first, second) = (length(sub(b, a)), length(sub(c, b)));
        let along = smooth(t.clamp(0.0, 1.0)) * (first + second);
        let position = if along < first {
            add(a, scale(sub(b, a), along / first.max(f64::MIN_POSITIVE)))
        } else {
            let t = (along - first) / second.max(f64::MIN_POSITIVE);
            add(b, scale(sub(c, b), t))
        };
        let turn = smooth((along / (first + second)).clamp(0.0, 1.0));
        let direction = unit(add(
            scale(self.looks[0], 1.0 - turn),
            scale(self.looks[1], turn),
        ));
        tour::camera_of(position, add(position, scale(direction, 1_000.0)))
    }
}

/// The Voxels of an upright box with its base's centre at `base`, along the axes `right`, `up` and
/// `forward`, of `size` (width, height, depth) Voxels.
fn box_voxels(base: V3, right: V3, up: V3, forward: V3, size: V3) -> BTreeSet<VoxelCoord> {
    let reach = length(size).ceil() as i32 + 1;
    let centre = base.map(|c| c.floor() as i32);
    let mut voxels = BTreeSet::new();
    for z in -reach..=reach {
        for y in -reach..=reach {
            for x in -reach..=reach {
                let v = [centre[0] + x, centre[1] + y, centre[2] + z];
                let d = sub(v.map(|c| f64::from(c) + 0.5), base);
                let (across, high, deep) = (dot(d, right), dot(d, up), dot(d, forward));
                if across.abs() <= size[0] / 2.0
                    && (0.0..size[1]).contains(&high)
                    && deep.abs() <= size[2] / 2.0
                {
                    voxels.insert(VoxelCoord(v));
                }
            }
        }
    }
    voxels
}

/// A block as it stands: what each of its Voxels held before it came.
#[derive(Default)]
struct Block(BTreeMap<VoxelCoord, Option<Material>>);

impl Block {
    /// Moves the block to `next` in `store`, and returns the bricks that changed, in their order.
    fn move_to(
        &mut self,
        store: &mut BrickStore,
        next: &BTreeSet<VoxelCoord>,
        material: Material,
    ) -> Vec<BrickCoord> {
        let mut changed = BTreeSet::new();
        let mut set = |store: &mut BrickStore, at: VoxelCoord, voxel: Option<Material>| {
            let brick = at.brick();
            // A brick that is not held reads as its source makes it: take it in before writing it.
            if store.brick(brick).is_none() {
                let unheld: Brick = store.brick_at(0, brick).into_owned();
                store.insert(brick, unheld);
            }
            store.set(at, voxel);
            changed.insert(brick);
        };
        let left: Vec<VoxelCoord> = self
            .0
            .keys()
            .filter(|v| !next.contains(v))
            .copied()
            .collect();
        for at in left {
            if let Some(before) = self.0.remove(&at) {
                set(store, at, before);
            }
        }
        for &at in next {
            if let Entry::Vacant(held) = self.0.entry(at) {
                let before = store.brick_at(0, at.brick()).get(at.local());
                held.insert(before);
                set(store, at, Some(material));
            }
        }
        changed.into_iter().collect()
    }
}

/// What a part is drawn from.
enum Ground {
    /// Everything loaded at the start.
    Fixed {
        store: Box<BrickStore>,
        scene: Box<render::Scene>,
    },
    /// The client's world: its Edit path, and with `stream` its stepped loader.
    Live {
        world: Box<World>,
        _server: ServerEnd,
        stream: bool,
    },
}

/// A part opened: its world, its GPU and where its camera goes.
struct Stage {
    ground: Ground,
    /// The built scene or the place, and the World clock's time of day now.
    what: String,
    time: f64,
    gpu: Offscreen,
    frame: Frame,
    walk: Option<CaveWalk>,
    kind: Option<scenes::Kind>,
    /// The first time of day and the camera the sky's frame is of, on the Planet.
    sky: Option<(f64, Camera)>,
    date: u32,
    block: Block,
    spp: u32,
}

impl Stage {
    fn open(
        options: &Options,
        lands: &mut Lands,
        stills: &[Shot],
        part: &Part,
    ) -> Result<Self, Box<dyn Error>> {
        let settings = Settings::of(options);
        let spp = options.spp;
        if let Some(kind) = part.scene {
            let built = scenes::build(kind);
            let scene = render::Scene::new(&built.store, None);
            let time = part.time.unwrap_or(0.5);
            let gpu = scene_gpu(&scene, kind, time, &settings)?;
            let edits = part
                .events
                .iter()
                .any(|e| matches!(e, Event::Dig { .. } | Event::Place { .. }));
            let ground = if edits {
                let (client, server) = loopback();
                Ground::Live {
                    world: Box::new(World::new(scene, Predictor::new(built.store), client)),
                    _server: server,
                    stream: false,
                }
            } else {
                Ground::Fixed {
                    store: Box::new(built.store),
                    scene: Box::new(scene),
                }
            };
            return Ok(Self {
                ground,
                what: format!("scene {kind:?}"),
                time,
                gpu,
                frame: Frame::scene(),
                walk: None,
                kind: Some(kind),
                sky: None,
                date: settings.date,
                block: Block::default(),
                spp: spp * kind.spp_factor(),
            });
        }
        let name = part.place.as_ref().ok_or("a part has a place")?;
        let shot = stills
            .iter()
            .find(|s| s.name.as_ref() == Some(name))
            .ok_or("no still of that place")?;
        let mut found: Found = lands.find(shot, options.short)?;
        let time = part.time.or(shot.time).unwrap_or(0.5);
        found.sun = Sun::Day {
            time,
            moon: shot.moon.unwrap_or(1.0),
            moon_bearing: MOON_BEARING,
            look: render::night::NightLook::default(),
        };
        let cave = if part.cave {
            let site = lands.cave(options.short);
            let up = unit(site.mouth);
            let [outside, inside] = [site.stills[0].key, site.stills[1].key];
            Some(CaveWalk {
                points: [
                    outside.position,
                    add(site.mouth, scale(up, 0.8 * VOXELS_PER_METRE)),
                    inside.position,
                ],
                looks: [
                    unit(sub(outside.target, outside.position)),
                    unit(sub(inside.target, inside.position)),
                ],
            })
        } else {
            None
        };
        let land = lands.land(options.short);
        let planet = land.planet;
        let frame = Frame::place(
            planet,
            found.camera.resolve(&land.world),
            found.target.resolve(&land.world),
        );
        let (mut store, scene) = tour::build_stamped(
            planet,
            &land.world,
            &found,
            land.guard_first,
            &settings,
            &shot.stamps(),
            land.ground.as_mut(),
        )?;
        let placed = tour::set_up(
            planet,
            &land.world,
            &found,
            &settings,
            render::upscale::DEFAULT_SCALE,
            &store,
            &scene,
        )?;
        let ground = if part.stream {
            let bands = scene.bands().ok_or("the scene has no bands")?;
            store.set_budget(Budget {
                bricks: (crate::STREAMED_PER_D0_SQUARED * bands.d0() * bands.d0()) as usize
                    + store.len(),
                overflow: crate::BUDGET_OVERFLOW,
            });
            let source = store.source().ok_or("the Planet's store has a source")?;
            let (client, server) = loopback();
            let world = World::new(scene, Predictor::new(store), client).with_stepped_loader(
                Loader::stepped(source, found.camera.resolve(&land.world), bands),
            );
            Ground::Live {
                world: Box::new(world),
                _server: server,
                stream: true,
            }
        } else {
            Ground::Fixed {
                store: Box::new(store),
                scene: Box::new(scene),
            }
        };
        Ok(Self {
            ground,
            what: format!("place {name}"),
            time,
            gpu: placed.gpu,
            frame,
            walk: cave,
            kind: None,
            sky: Some((time, placed.camera)),
            date: settings.date,
            block: Block::default(),
            spp: if part.cave {
                spp * CAVE_SPP_FACTOR
            } else {
                spp
            },
        })
    }

    /// The camera at frame `n` of the part drawn in `frames`.
    fn camera(&self, part: &Part, n: u32, frames: u32) -> Camera {
        let listed = f64::from(n) * f64::from(part.frames) / f64::from(frames);
        match &self.walk {
            Some(walk) => walk.camera(listed / f64::from(part.frames.max(2) - 1)),
            None => {
                let (eye, yaw, pitch) = pose(&part.keys, listed, part.linear, self.frame.pitch);
                self.frame.camera(eye, yaw, pitch)
            }
        }
    }

    /// Whether the camera is inside a Voxel.
    fn buried(&self, camera: &Camera) -> bool {
        let at = VoxelCoord(camera.position.map(|c| c.floor() as i32));
        match &self.ground {
            Ground::Fixed { store, .. } => store.get(at).is_some(),
            Ground::Live { world, .. } => world.store().get(at).is_some(),
        }
    }

    /// Streams the ground for the camera, where the part streams: before the first frame until
    /// everything is there, and then a step of the clock a frame.
    fn stream(&mut self, camera: &Camera, before: V3, first: bool) -> Result<(), Box<dyn Error>> {
        let Ground::Live {
            world,
            stream: true,
            ..
        } = &mut self.ground
        else {
            return Ok(());
        };
        let velocity = scale(sub(camera.position, before), f64::from(FPS));
        if first {
            let cap = Duration::from_secs(600);
            if !stream_to(world, &mut self.gpu, camera.position, [0.0; 3], cap)?.settled {
                return Err("the ground did not arrive before the first frame".into());
            }
        } else {
            world.advance(STEP);
            follow(world, &mut self.gpu, camera.position, velocity)?;
        }
        Ok(())
    }

    /// What happens at frame `n` of the part drawn in `frames`, seen from `camera`.
    fn happen(
        &mut self,
        part: &Part,
        n: u32,
        frames: u32,
        camera: &Camera,
    ) -> Result<(), Box<dyn Error>> {
        for event in &part.events {
            let at = drawn_frame(event.frame(), part.frames, frames);
            match event {
                Event::Dig { at: p, radius, .. } if n == at => {
                    let material = scenes::material("rock");
                    self.edit(camera, *p, EditMode::Dig, *radius, material)?;
                }
                Event::Place {
                    at: p,
                    radius,
                    material,
                    ..
                } if n == at => {
                    let material = scenes::material(material);
                    self.edit(camera, *p, EditMode::Place, *radius, material)?;
                }
                Event::Time { time, .. } if n == at => self.clock(*time),
                Event::Block {
                    until,
                    from,
                    to,
                    size,
                    material,
                    ..
                } => {
                    let end = drawn_frame(*until, part.frames, frames).max(at + 1);
                    if (at..=end).contains(&n) {
                        let t = f64::from(n - at) / f64::from(end - at);
                        let p = std::array::from_fn(|i| mix(from[i], to[i], t));
                        self.place_block(p, *size, scenes::material(material))?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// The game's Edit, aimed from the camera's place at the point `p`.
    fn edit(
        &mut self,
        camera: &Camera,
        p: V3,
        mode: EditMode,
        radius: u16,
        material: Material,
    ) -> Result<(), Box<dyn Error>> {
        let target = self.frame.point(p, 0.0);
        let aim = tour::camera_of(camera.position, target);
        let Ground::Live { world, .. } = &mut self.ground else {
            return Err("an Edit needs the client's world".into());
        };
        let tool = Tool {
            mode,
            shape: Shape::Cube,
            radius,
            material,
            ..Tool::default()
        };
        let update = world
            .edit(&aim, &tool)
            .map_err(|_| "the scene thread stopped")?
            .ok_or("the Edit reached nothing")?;
        self.gpu.update_scene(world.scene(), &update)?;
        self.gpu.edit_made(&world.take_edited());
        Ok(())
    }

    fn place_block(&mut self, p: V3, size: V3, material: Material) -> Result<(), Box<dyn Error>> {
        let base = self.frame.point(p, 0.0);
        let up = if self.frame.ground.is_some() {
            unit(base)
        } else {
            self.frame.up
        };
        let forward = level(self.frame.forward, up);
        let voxels = box_voxels(
            base,
            cross(forward, up),
            up,
            forward,
            scale(size, VOXELS_PER_METRE),
        );
        let Ground::Fixed { store, scene } = &mut self.ground else {
            return Err("a block moves in a part with no Edit and no stream".into());
        };
        let changed = self.block.move_to(store, &voxels, material);
        if changed.is_empty() {
            return Ok(());
        }
        store.refresh_lod(changed.iter().copied());
        let update = scene.update(store, &changed)?;
        self.gpu.update_scene(scene, &update)?;
        self.gpu.edit_made(&changed);
        Ok(())
    }

    /// The hashes of the Voxels and the water the part holds now, and the radius of its full level
    /// of detail.
    fn held(&self) -> (u64, u64, Option<f64>) {
        let of = |store: &BrickStore, scene: &render::Scene| {
            let d0 = scene.bands().map(|b| b.d0());
            (store.content_hash(), store.water_hash(), d0)
        };
        match &self.ground {
            Ground::Fixed { store, scene } => of(store, scene),
            Ground::Live { world, .. } => of(&world.store(), world.scene()),
        }
    }

    /// The mean of the Reference at frame `f` of the clip `clip`, seen from `camera`: from the
    /// store, or drawn. `None` if it is missing and no more are drawn.
    fn reference(
        &mut self,
        references: &mut References,
        clip: &str,
        f: u32,
        camera: &Camera,
    ) -> Result<Option<ReferenceMean>, Box<dyn Error>> {
        let (voxels, water, d0) = self.held();
        let facts = Facts {
            item: format!("clip {clip} frame {f}"),
            ground: self.what.clone(),
            time: Some(self.time),
            date: match self.kind {
                Some(_) => render::daylight::PINNED_DATE,
                None => self.date,
            },
            generator: self.kind.is_none().then_some(planet_gen::GENERATOR_VERSION),
            voxels,
            water,
            d0,
        };
        self.gpu.reset_accumulation();
        references.mean(&mut self.gpu, &facts, camera, self.spp)
    }

    /// The World clock jumps to `time`.
    fn clock(&mut self, time: f64) {
        self.time = time;
        if let Some(kind) = self.kind {
            scene_sky(&mut self.gpu, kind, time);
            return;
        }
        let Some((first, camera)) = self.sky else {
            return;
        };
        let latitude = render::daylight::latitude_degrees(camera.position);
        let fit = SkyFit::at_spawn(latitude);
        // The sky's frame stays the one the part began with.
        let began = DaySky::on(&fit, first, self.date, latitude);
        let frame = sky_frame(&camera, &began, Some(MOON_BEARING));
        let sky = DaySky::on(&fit, time, self.date, latitude);
        self.gpu.set_day_sky(sky, true);
        self.gpu.set_moon_body(Some(render::MoonBody {
            phase: 1.0,
            ..sky.moon_body(&frame)
        }));
    }

    /// The histories and the exposure as they are after the view has stood at `camera`.
    fn warm(&mut self, camera: &Camera) {
        for _ in 0..METER_FRAMES {
            self.gpu.draw_upscaled(camera);
        }
        self.gpu.render_upscaled_first(camera);
        self.gpu.reset_accumulation();
        for _ in 0..WARM_FRAMES {
            self.gpu.draw_frame(camera, false, Duration::ZERO);
        }
    }
}

/// What the first pass of a clip measured.
#[derive(Default)]
struct Measured {
    /// Each frame's light before the exposure, in a clip whose light changes.
    light: Vec<metrics::Stops>,
    /// Each part's flicker and blotch flicker, with its frames.
    flicker: Vec<(f64, f64, u32)>,
    frame_ms: Vec<f64>,
    gi_ms: Vec<f64>,
    denoise_ms: Vec<f64>,
    /// The images at the moments, by frame.
    kept: BTreeMap<u32, Image>,
    /// Frames whose camera was inside a Voxel.
    buried: u32,
    /// The light's changes: their names, frames and the frames their settle is looked for in.
    changes: Vec<(String, usize, usize)>,
    adapter: String,
}

/// What is done with each frame: its stage, camera, number in the clip and image (on the measured
/// pass). False stops the clip.
type Seen<'a> =
    dyn FnMut(&mut Stage, &Camera, u32, Option<Image>) -> Result<bool, Box<dyn Error>> + 'a;

/// Draws the clip once. Each frame is given to `seen` with its stage, camera and number in the
/// clip, until `seen` says to stop.
fn play(
    options: &Options,
    lands: &mut Lands,
    stills: &[Shot],
    clip: &Clip,
    frames: &[u32],
    measured: Option<&mut Measured>,
    seen: &mut Seen<'_>,
) -> Result<(), Box<dyn Error>> {
    let mut measured = measured;
    let mut start = 0;
    let at = moments(frames.iter().sum());
    for (part, &n) in clip.part.iter().zip(frames) {
        // The replay is for the References alone: a part with none of their moments is left out.
        if measured.is_none() && !at.iter().any(|m| (start..start + n).contains(m)) {
            start += n;
            continue;
        }
        let mut stage = Stage::open(options, lands, stills, part)?;
        let first = stage.camera(part, 0, n);
        stage.stream(&first, first.position, true)?;
        stage.warm(&first);
        let mut flicker = Flicker::default();
        if let Some(m) = measured.as_deref_mut() {
            stage.gpu.set_keep_history(true);
            m.adapter = stage.gpu.gpu_info().name.clone();
            let changes: Vec<(&str, u32)> = part
                .events
                .iter()
                .filter_map(|e| Some((e.change()?, drawn_frame(e.frame(), part.frames, n))))
                .collect();
            for (i, &(label, at)) in changes.iter().enumerate() {
                let until = changes.get(i + 1).map_or(n, |&(_, at)| at);
                m.changes.push((
                    label.to_string(),
                    (start + at) as usize,
                    (start + until) as usize,
                ));
            }
        }
        let mut before = first.position;
        for f in 0..n {
            let camera = stage.camera(part, f, n);
            stage.happen(part, f, n, &camera)?;
            if f > 0 {
                stage.stream(&camera, before, false)?;
            }
            before = camera.position;
            stage.gpu.draw_frame(&camera, false, STEP * (start + f + 1));
            let image = measured.as_deref_mut().map(|m| {
                let image = stage.gpu.shown();
                if clip
                    .part
                    .iter()
                    .any(|p| p.events.iter().any(|e| e.change().is_some()))
                {
                    let ((_, _, light), _) = stage.gpu.read_hdr_and_bloom();
                    m.light.push(metrics::Stops::of(&light));
                }
                m.buried += u32::from(stage.buried(&camera));
                flicker.push(&image);
                image
            });
            if !seen(&mut stage, &camera, start + f, image)? {
                return Ok(());
            }
        }
        if let Some(m) = measured.as_deref_mut() {
            if let Some((a, b)) = flicker.finish() {
                m.flicker.push((a, b, n));
            }
            let timings = stage.gpu.timings();
            let history = |pass: &str| {
                timings
                    .pass(pass)
                    .map_or(&[] as &[f64], |p| p.times.history())
            };
            m.frame_ms.extend_from_slice(timings.total().history());
            m.gi_ms.extend_from_slice(history("gi"));
            m.denoise_ms.extend_from_slice(history("denoise"));
        }
        start += n;
    }
    Ok(())
}

/// The flicker of the parts together, each with the weight of its frames.
fn together(parts: &[(f64, f64, u32)]) -> Option<(f64, f64)> {
    let frames: f64 = parts.iter().map(|p| f64::from(p.2)).sum();
    (frames > 0.0).then(|| {
        let sum = |pick: fn(&(f64, f64, u32)) -> f64| {
            parts.iter().map(|p| pick(p) * f64::from(p.2)).sum::<f64>() / frames
        };
        (sum(|p| p.0), sum(|p| p.1))
    })
}

/// Draws the clip and its References, and writes its folder; with no `run`, only its References
/// (`--references-only`).
pub fn run(
    options: &Options,
    lands: &mut Lands,
    stills: &[Shot],
    clip: &Clip,
    references: &mut References,
    run: Option<&mut Run>,
) -> Result<(), Box<dyn Error>> {
    let total = options
        .test_set
        .frames
        .unwrap_or_else(|| clip.frames())
        .max(clip.part.len() as u32);
    let frames = part_frames(clip, total);
    let at = moments(total);
    let Some(run) = run else {
        return play(
            options,
            lands,
            stills,
            clip,
            &frames,
            None,
            &mut |stage, camera, f, _| {
                if at.contains(&f) {
                    stage.reference(references, &clip.name, f, camera)?;
                    stage.gpu.reset_accumulation();
                }
                Ok(f < at[at.len() - 1])
            },
        );
    };
    let dir = run.dir.join("clips").join(&clip.name);
    // What an earlier run of the clip left would be in the video.
    if dir.exists() {
        std::fs::remove_dir_all(&dir)?;
    }
    std::fs::create_dir_all(dir.join("frames"))?;
    std::fs::create_dir_all(dir.join("reference"))?;
    let writer = Writer::new(options.size.0 as usize * options.size.1 as usize * 4);
    let mut measured = Measured::default();
    let mut kept = BTreeMap::new();
    play(
        options,
        lands,
        stills,
        clip,
        &frames,
        Some(&mut measured),
        &mut |_, _, f, image| {
            let image = image.ok_or("the first pass reads every frame")?;
            if at.contains(&f) {
                kept.insert(f, image.clone());
            }
            writer.push(dir.join("frames").join(format!("{f:06}.png")), image)?;
            Ok(true)
        },
    )?;
    measured.kept = kept;
    let mut flips: BTreeMap<u32, f64> = BTreeMap::new();
    play(
        options,
        lands,
        stills,
        clip,
        &frames,
        None,
        &mut |stage, camera, f, _| {
            if at.contains(&f) {
                let mean = stage
                    .reference(references, &clip.name, f, camera)?
                    .ok_or("a run that scores draws every Reference")?;
                let reference = stage
                    .gpu
                    .show_reference(camera, &mean, ReferenceExposure::Primary)
                    .ok_or("the Reference is not of the frame's size")?;
                stage.gpu.reset_accumulation();
                let primary = measured.kept.get(&f).ok_or("the moment was kept")?;
                let size = (primary.width as usize, primary.height as usize);
                if (reference.width, reference.height) != (primary.width, primary.height) {
                    return Err("the Reference is not of the frame's size".into());
                }
                let flip = score::flip(
                    &score::rgb_of_rgba(&reference.rgba),
                    &score::rgb_of_rgba(&primary.rgba),
                    size,
                )?;
                flips.insert(f, flip.mean);
                writer.push(dir.join("reference").join(format!("{f:06}.png")), reference)?;
            }
            Ok(f < at[at.len() - 1])
        },
    )?;
    writer.finish()?;
    output::video(&dir, FPS)?;

    let mut scores: BTreeMap<String, Option<f64>> = BTreeMap::new();
    let flicker = together(&measured.flicker);
    scores.insert("flicker".into(), flicker.map(|f| f.0));
    scores.insert("flicker_blotch".into(), flicker.map(|f| f.1));
    let moment_flips = at.map(|f| flips.get(&f).copied());
    for (i, flip) in moment_flips.iter().enumerate() {
        scores.insert(format!("flip_{}", i + 1), *flip);
    }
    let all: Option<Vec<f64>> = moment_flips.into_iter().collect();
    scores.insert("flip".into(), all.map(|v| v.iter().sum::<f64>() / 5.0));
    let settles: Vec<(String, Option<f64>)> = measured
        .changes
        .iter()
        .map(|(label, event, until)| {
            let settle = metrics::light_settle_ms(&measured.light, *event, *until);
            (label.clone(), settle)
        })
        .collect();
    if !settles.is_empty() {
        let worst: Option<Vec<f64>> = settles.iter().map(|s| s.1).collect();
        scores.insert(
            "settle_ms".into(),
            worst.and_then(|v| v.into_iter().reduce(f64::max)),
        );
        if settles.len() > 1 {
            for (label, settle) in &settles {
                scores.insert(format!("settle_{label}_ms"), *settle);
            }
        }
    }
    let mut times = BTreeMap::new();
    metrics::times("frame", &measured.frame_ms, &mut times);
    metrics::times("gi", &measured.gi_ms, &mut times);
    metrics::times("denoise", &measured.denoise_ms, &mut times);
    if measured.buried > 0 {
        eprintln!(
            "    WARNING: the camera is inside a Voxel in {} frames",
            measured.buried
        );
    }
    Sheet {
        name: clip.name.clone(),
        title: clip.title.clone(),
        scores,
        times_ms: times,
    }
    .write(&dir)?;
    run.adapter(&measured.adapter);
    run.clip(&clip.name)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clips() -> Vec<Clip> {
        let stills = super::super::stills_of(super::super::STILLS).unwrap();
        parse(super::super::CLIPS, &stills).unwrap()
    }

    fn clip(name: &str) -> Clip {
        clips().into_iter().find(|c| c.name == name).expect(name)
    }

    #[test]
    fn the_events_are_at_their_frames() {
        let frames = |name: &str| -> Vec<u32> {
            clip(name).part[0].events.iter().map(Event::frame).collect()
        };
        assert_eq!(frames("dig-a-wall"), [60]);
        assert_eq!(frames("lamp-in-a-cave"), [60, 180]);
        assert_eq!(frames("noon-to-evening"), [60]);
        // A quick check draws the whole clip in fewer frames, and its events with it.
        assert_eq!(drawn_frame(180, 300, 30), 18);
        assert_eq!(moments(300), [30, 90, 150, 210, 270]);
    }

    /// What needs no GPU and no world: in a built scene the camera stands in air at every key,
    /// each dig and place is within the game's reach of it, and every Material named is the game's.
    #[test]
    fn a_scene_part_stays_in_air_and_within_reach_of_its_events() {
        for clip in clips() {
            for part in &clip.part {
                for event in &part.events {
                    if let Event::Place { material, .. } | Event::Block { material, .. } = event {
                        // Panics for a name the game does not have.
                        scenes::material(material);
                    }
                }
                let Some(kind) = part.scene else { continue };
                let built = scenes::build(kind);
                let pitch = part.keys.first().and_then(|k| k.pitch).unwrap_or(0.0);
                for frame in 0..part.frames {
                    let (eye, ..) = pose(&part.keys, f64::from(frame), part.linear, pitch);
                    // A key's eye is in the scene's metres.
                    let voxel = VoxelCoord(scenes::at(eye).map(|c| c.floor() as i32));
                    let here = built.store.brick(voxel.brick());
                    assert_eq!(
                        here.and_then(|b| b.get(voxel.local())),
                        None,
                        "{}: frame {frame}",
                        clip.name
                    );
                }
                for event in &part.events {
                    let (frame, at) = match event {
                        Event::Dig { frame, at, .. } | Event::Place { frame, at, .. } => {
                            (*frame, *at)
                        }
                        _ => continue,
                    };
                    let (eye, ..) = pose(&part.keys, f64::from(frame), part.linear, pitch);
                    let reach = length(sub(at, eye));
                    assert!(reach < 7.5, "{}: {reach} m at frame {frame}", clip.name);
                }
            }
        }
    }

    /// The camera of the forest's walk, turn and flight is never inside a trunk, a leaf or the
    /// ground of the client's Planet: a key's height follows the ground only, not the trees.
    ///
    /// `cargo nextest run --release -p client the_forest_clips_stay_in_air --run-ignored all`
    #[test]
    #[ignore = "makes the real world map and searches it"]
    fn the_forest_clips_stay_in_air() {
        let planet: &'static Planet = Box::leak(Box::new(crate::planet_of(crate::world_map().0)));
        let world = tour::World::new(planet, machine::bulk_threads());
        let places = crate::showcase::places::PlanetPlaces::new(&world, true);
        let stills = super::super::stills_of(super::super::STILLS).unwrap();
        for name in ["forest-walk", "forest-turn", "low-flight"] {
            let clip = clip(name);
            let part = &clip.part[0];
            let shot = stills.iter().find(|s| s.name == part.place).unwrap();
            let found = super::super::super::at::found_at(shot, planet, &places).unwrap();
            let frame = Frame::place(
                planet,
                found.camera.resolve(&world),
                found.target.resolve(&world),
            );
            let frames: Vec<u32> = (0..part.frames).collect();
            let inside = machine::par_map(&frames, 8, machine::threads(), |&n| {
                let (eye, yaw, pitch) = pose(&part.keys, f64::from(n), part.linear, frame.pitch);
                let camera = frame.camera(eye, yaw, pitch);
                let at = VoxelCoord(camera.position.map(|c| c.floor() as i32));
                planet.brick(at.brick()).get(at.local()).map(|_| n)
            });
            let inside: Vec<u32> = inside.into_iter().flatten().collect();
            assert!(inside.is_empty(), "{name}: inside a Voxel at {inside:?}");
        }
    }

    #[test]
    fn the_parts_of_a_clip_share_its_frames_in_proportion() {
        let two = clip("block-crossing");
        assert_eq!(two.part.len(), 2);
        assert_eq!(part_frames(&two, 300), [150, 150]);
        assert_eq!(part_frames(&two, 7), [3, 4]);
        assert_eq!(part_frames(&two, 2), [1, 1]);
    }

    #[test]
    fn the_keys_are_met_at_their_frames_and_eased_between() {
        let keys = [
            Key {
                frame: 0,
                ..Key::default()
            },
            Key {
                frame: 100,
                eye: [0.0, 0.0, -10.0],
                yaw: 180.0,
                pitch: Some(10.0),
            },
        ];
        assert_eq!(pose(&keys, 0.0, false, -5.0), ([0.0; 3], 0.0, -5.0));
        assert_eq!(
            pose(&keys, 100.0, false, -5.0),
            ([0.0, 0.0, -10.0], 180.0, 10.0)
        );
        assert_eq!(pose(&keys, 300.0, false, -5.0).1, 180.0);
        assert_eq!(pose(&keys, 25.0, true, -5.0).1, 45.0);
        assert!(pose(&keys, 25.0, false, -5.0).1 < 45.0);
    }

    #[test]
    fn a_camera_of_a_scene_stands_and_looks_as_its_key_says() {
        let frame = Frame::scene();
        let camera = frame.camera([1.0, 2.0, 3.0], 90.0, 0.0);
        let expected = scenes::at([1.0, 2.0, 3.0]);
        assert!(length(sub(camera.position, expected)) < 1e-6);
        let forward = camera.forward();
        assert!(forward[0] > 0.999, "yaw 90 looks right, +x: {forward:?}");
    }

    #[test]
    fn a_moving_box_leaves_what_was_there() {
        let stone = scenes::material("rock");
        let wood = scenes::material("planks");
        let mut store = BrickStore::new();
        store.set(VoxelCoord([1, 0, 0]), Some(stone));
        let axes = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]);
        let at = |x: f64| box_voxels([x, 0.0, 0.0], axes.0, axes.1, axes.2, [4.0, 6.0, 2.0]);
        assert_eq!(at(0.0).len(), 4 * 6 * 2);
        let mut block = Block::default();
        assert!(!block.move_to(&mut store, &at(0.0), wood).is_empty());
        assert_eq!(store.get(VoxelCoord([1, 0, 0])), Some(wood));
        block.move_to(&mut store, &at(20.0), wood);
        assert_eq!(store.get(VoxelCoord([1, 0, 0])), Some(stone));
        assert_eq!(store.get(VoxelCoord([20, 3, 0])), Some(wood));
        block.move_to(&mut store, &BTreeSet::new(), wood);
        assert_eq!(store.get(VoxelCoord([20, 3, 0])), None);
        // Bricks of air may be left; every Voxel reads as it did.
        for x in -4..28 {
            for y in 0..8 {
                let read = store.get(VoxelCoord([x, y, 0]));
                assert_eq!(read, (x == 1 && y == 0).then_some(stone), "{x},{y}");
            }
        }
    }

    /// The whole path of a clip, at a few dozen pixels: the dig through the game's Edit path, the
    /// frames, the References, the scores and `run.json`. It needs a GPU (lavapipe in CI).
    #[test]
    fn a_tiny_clip_is_drawn_and_scored_end_to_end() {
        let dir = std::env::temp_dir().join(format!("bvx-828-clip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let out = dir.to_string_lossy().into_owned();
        let args = [
            "--out",
            &out,
            "--test-set",
            "--only",
            "dig-a-wall",
            "--size",
            "64x36",
            "--frames",
            "20",
            "--spp",
            "2",
        ];
        let options = super::super::super::run::parse(args.map(String::from)).unwrap();
        super::super::run(&options).unwrap();
        let clip = dir.join("clips").join("dig-a-wall");
        assert_eq!(std::fs::read_dir(clip.join("frames")).unwrap().count(), 20);
        let references = std::fs::read_dir(clip.join("reference")).unwrap().count();
        assert_eq!(references, 5);
        let read = |path: std::path::PathBuf| -> serde_json::Value {
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
        };
        let scores = read(clip.join("scores.json"));
        assert_eq!(scores["name"], "dig-a-wall");
        assert!(scores["title"].is_string());
        for key in ["flicker", "flip", "flip_1", "flip_5"] {
            assert!(scores["scores"][key].is_number(), "{key}: {scores}");
        }
        assert!(scores["scores"].get("settle_ms").is_some());
        let run = read(dir.join("run.json"));
        assert_eq!(run["format"], 1);
        assert_eq!(run["clips"], serde_json::json!(["dig-a-wall"]));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A built still and the tiny clip, their References drawn one a run: the run after it draws
    /// the same pictures and scores as one that did it all, and `--resume` leaves what is finished.
    #[test]
    fn references_drawn_in_steps_give_the_same_pictures_and_resume_leaves_what_is_finished() {
        let dir = std::env::temp_dir().join(format!("bvx-828-steps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let draw = |out: &str, more: &[&str]| {
            let out = dir.join(out).to_string_lossy().into_owned();
            let mut args = vec![
                "--out",
                &out,
                "--test-set",
                "--only",
                "room-noon,dig-a-wall",
                "--size",
                "64x36",
                "--frames",
                "20",
                "--spp",
                "2",
            ];
            args.extend_from_slice(more);
            let args = args.into_iter().map(String::from);
            let options = super::super::super::run::parse(args).unwrap();
            super::super::run(&options).unwrap()
        };
        assert_eq!(draw("plain", &[]), 0);

        // One still and five moments.
        assert_eq!(draw("steps", &["--references-only", "0"]), 6);
        for left in (0..6).rev() {
            assert_eq!(draw("steps", &["--references-only", "1"]), left);
        }
        let steps = dir.join("steps");
        assert!(!steps.join("run.json").exists() && !steps.join("stills").exists());
        assert!(!steps.join("clips").exists());
        let entries = || {
            let mut names: Vec<_> = std::fs::read_dir(steps.join("references"))
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            names.sort();
            names
        };
        let kept = entries();
        assert_eq!(kept.len(), 12, "six entries of two files: {kept:?}");
        assert_eq!(draw("steps", &[]), 0);
        assert_eq!(entries(), kept, "the run found every Reference");

        let read = |run: &str, path: &str| std::fs::read(dir.join(run).join(path)).unwrap();
        let mut pictures = vec!["stills/room-noon/reference.png".to_string()];
        pictures
            .extend(super::moments(20).map(|f| format!("clips/dig-a-wall/reference/{f:06}.png")));
        for path in &pictures {
            assert!(read("plain", path) == read("steps", path), "{path}");
        }
        for path in [
            "stills/room-noon/scores.json",
            "clips/dig-a-wall/scores.json",
        ] {
            let flips = |run: &str| {
                let value: serde_json::Value = serde_json::from_slice(&read(run, path)).unwrap();
                let scores = value["scores"].as_object().unwrap().clone();
                scores
                    .into_iter()
                    .filter(|(name, _)| name.starts_with("flip"))
                    .collect::<Vec<_>>()
            };
            assert!(!flips("plain").is_empty());
            assert_eq!(flips("plain"), flips("steps"), "{path}");
        }

        // With `--resume` nothing finished is drawn again: a picture taken away stays away.
        let still = steps.join("stills/room-noon/reference.png");
        let frame = steps.join("clips/dig-a-wall/frames/000000.png");
        std::fs::remove_file(&still).unwrap();
        std::fs::remove_file(&frame).unwrap();
        assert_eq!(draw("steps", &["--resume"]), 0);
        assert!(!still.exists() && !frame.exists());
        // A still with no mark, as one that was stopped, is drawn again; the clip is not.
        std::fs::remove_file(steps.join("resume/stills-room-noon.txt")).unwrap();
        assert_eq!(draw("steps", &["--resume"]), 0);
        assert!(still.exists() && !frame.exists());
        // Without it, all is drawn as before.
        assert_eq!(draw("steps", &[]), 0);
        assert!(frame.exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
