//! The still views of the convergence phase (ADR 0005): the five on the patch of the **test
//! Planet** (the small sphere of 1500 Voxels, not the home Planet) that the golden image tests
//! draw, and the three full-planet views of #399 (the forest floor, a far landscape and a night
//! with emitters), pinned on the home Planet (seed `0xB4A7A9AC`, 100 km radius).
//!
//! The numbers on #99 were taken at these cameras, suns and this pit, so a baseline made here can
//! be set beside them. The geometry is in Voxels and is the same as it was then; what a Voxel
//! measures changed from 10 cm to 5 cm (ADR 0007), so the pit is 2 m by 3 m and 2 m deep now, and
//! was 4 m by 6 m and 4 m deep. Nothing in the tracer depends on a Voxel's size in metres, so the
//! pictures are the same.

use brick_store::{Brick, BrickCoord, BrickStore, Material, VoxelCoord};
use materials::MaterialTable;
use planet_gen::planet::Planet;
use render::daylight::{DaySky, PINNED_DATE, SkyFit, latitude_degrees};
use render::lod::Bands;
use render::{Camera, Look, Offscreen, Resolution, Scene, Stages, Sun, WaterTier};
use serde::Serialize;

use crate::bench::path::level_camera;

/// The scene of the views on the patch.
const PATCH: &str = "patch of the test Planet";

/// A still camera and sun on a scene.
pub struct View {
    pub name: &'static str,
    /// What the scene is, for a truth's sidecar.
    pub scene_name: &'static str,
    pub scene: Scene,
    pub camera: Camera,
    pub sun: Sun,
    pub description: Description,
    /// What the water is pinned to, for the views that have water in them ([`water_shore`],
    /// [`water_open`] and the full-planet views): those are drawn under their own sun, not the
    /// legacy one, and are measured and not gated.
    pub water: Option<WaterLook>,
    /// Whether a view on the legacy light draws its own `sun` and not the legacy one
    /// ([`glossy`]; the water views do by having water).
    pub own_sun: bool,
    /// How the view is lit: the legacy light of the phase's first numbers, or the game's light at
    /// a pinned time of day, Weather and look (the full-planet views of #399).
    pub light: Light,
    /// Whether the view's settled FLIP and no-further gates are held. The first views gate; the
    /// full-planet views of #399 are recorded, not gating, until the optimisation pass.
    pub gated: bool,
}

/// The light a convergence view is drawn under.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Light {
    /// The light and display of before #202, which the first views' historical numbers use.
    Legacy,
    /// The game's sky at a pinned time of day, with the ground level the atmosphere measures the
    /// camera's height from; the Weather is the clear sky, and the look and stages are the game's
    /// (`View::look` is the look).
    Game { sky: DaySky, ground_level: f64 },
}

/// What a water view pins, so that its two views and every run draw the same water (ADR 0003):
/// the tier, the wind and the time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterLook {
    pub tier: render::WaterTier,
    pub wind: [f32; 3],
    pub time: f64,
}

/// The names of the views with water in them: scored and gated like the rest (#369: Primary's traced mirror and see-through bed answer the Reference's).
#[cfg(test)]
pub const WATER_VIEWS: [&str; 2] = ["water_shore", "water_open"];

impl View {
    /// The renderer that draws this view: the room's with its own lamp ([`room_materials`]).
    pub fn offscreen(
        &self,
        resolution: Resolution,
    ) -> Result<Offscreen, Box<dyn std::error::Error>> {
        if self.name == ROOM {
            Offscreen::with_materials(resolution, &self.scene, &room_materials())
        } else {
            Offscreen::with_resolution(resolution, &self.scene)
        }
    }

    /// Sets `gpu` up for this view: the legacy light of the phase's numbers, or the game's light
    /// at the view's pinned time and Weather, and its pinned water.
    pub fn light(&self, gpu: &mut render::Offscreen) {
        match self.light {
            Light::Legacy => {
                gpu.use_legacy_light();
                if self.own_sun || self.water.is_some() {
                    gpu.set_sun(self.sun);
                }
                if let Some(water) = self.water {
                    gpu.set_water_tier(water.tier);
                    gpu.set_water_wind(Some(water.wind));
                    gpu.set_water_time(water.time);
                }
            }
            Light::Game { sky, ground_level } => {
                gpu.set_look(Look::PHYSICAL);
                gpu.set_stages(Stages::default());
                gpu.set_ground_level(ground_level);
                gpu.set_weather(render::Weather::Clear);
                gpu.set_sky_frame(None);
                gpu.set_day_sky(sky, true);
                if let Some(water) = self.water {
                    gpu.set_water_tier(water.tier);
                    gpu.set_water_wind(Some(water.wind));
                    gpu.set_water_time(water.time);
                }
            }
        }
        // Pinned so that a view is the same on every machine and its truth compares from run to run.
        gpu.set_specular_tier(render::SpecularTier::CEILING);
    }

    /// The description the report names: under the legacy sun unless the view's own is drawn.
    pub fn described(mut self) -> View {
        if matches!(self.light, Light::Legacy) && self.water.is_none() && !self.own_sun {
            self.description = under_the_legacy_sun(self.description);
        }
        self
    }
}

/// What a view is made of, as the report and a truth's sidecar record it: enough to make the
/// same view again.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Description {
    pub what: &'static str,
    /// The camera's position and the point it looks at, in Voxels.
    pub camera_from: [f64; 3],
    pub camera_to: [f64; 3],
    pub fov_y_deg: f64,
    /// `Sun::from_angles`'s arguments, in radians.
    pub sun_azimuth: f32,
    pub sun_elevation: f32,
    pub sun_angular_radius: f32,
    /// The pit, for the view that has one; null for the other.
    pub pit: Option<PitDescription>,
    /// The fraction of the world clock's day a full-planet view is pinned to, and its Weather
    /// override (`"clear"`); absent on the patch views, which are on the legacy light.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_of_day: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weather: Option<&'static str>,
    /// The Moon's elevation above the camera's horizon, in degrees (for the night view).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub moon_elevation: Option<f32>,
    /// The seed and radius of the Planet a full-planet view is on (the patch views are on the
    /// test Planet, which has no world map).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub planet_seed: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub planet_radius_voxels: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PitDescription {
    /// Voxels dug out of the patch, which is the only thing that differs from the golden's scene.
    pub voxels_dug: u32,
    pub x: (i32, i32),
    pub z: (i32, i32),
    pub floor_y: i32,
    pub rim_low_y: i32,
    pub rim_high_y: i32,
}

/// The patch of the test Planet near the +y pole that the golden image test also renders:
/// Voxels x -440..=447, y 1360..=1575, z -360..=263.
pub fn patch_store() -> BrickStore {
    planet_gen::generate_region(
        crate::SEED,
        BrickCoord([-55, 170, -45]),
        BrickCoord([55, 196, 32]),
    )
}

/// Top of the patch, in Voxels: the highest `y` the pit's scan looks at.
const PATCH_TOP: i32 = 1575;
/// Bottom of the patch, in Voxels.
const PATCH_BOTTOM: i32 = 1360;

fn description(
    what: &'static str,
    (from, to): ([f64; 3], [f64; 3]),
    camera: &Camera,
    sun: (f32, f32, f32),
    pit: Option<PitDescription>,
) -> Description {
    Description {
        what,
        camera_from: from,
        camera_to: to,
        fov_y_deg: camera.fov_y.to_degrees(),
        sun_azimuth: sun.0,
        sun_elevation: sun.1,
        sun_angular_radius: sun.2,
        pit,
        time_of_day: None,
        weather: None,
        moon_elevation: None,
        planet_seed: None,
        planet_radius_voxels: None,
    }
}

/// The reference golden's view (`render_reference` in `crates/render/tests/golden.rs`): close to
/// the terraced hillside, with a low sun to the side.
pub fn golden() -> View {
    let (from, to) = ([0.0, 1535.0, 120.0], [0.0, 1508.0, 20.0]);
    let camera = Camera::looking_at(from, to);
    let sun_angles = (0.9, 0.25, 0.04);
    View {
        name: "golden",
        scene_name: PATCH,
        scene: Scene::new(&patch_store(), None),
        camera,
        sun: Sun::from_angles(sun_angles.0, sun_angles.1, sun_angles.2),
        description: description(
            "the reference golden's view: the terraced hillside, low sun to the side",
            (from, to),
            &camera,
            sun_angles,
            None,
        ),
        water: None,
        own_sun: false,
        light: Light::Legacy,
        gated: true,
    }
}

/// The sun-and-sky view (#52): the golden view's camera, with the **hero sun's** geometry (8
/// degrees up, 0.03 radians wide, the game's `Sun::default()`) so that Primary's shadows are
/// scored where the cosine at the disc's centre and the cosine of each sample differ most, and
/// drawn with the sun and the sky alone, no GI and no emitters, in both views. The terraces throw
/// long shadows across each other. The legacy palette stays (see
/// `run`), and the sun is set after it, so this is the sun that is drawn.
pub fn sun() -> View {
    let golden = golden();
    let (azimuth, elevation, radius) = (
        render::sun::DEFAULT_AZIMUTH,
        render::sun::DEFAULT_ELEVATION,
        render::sun::DEFAULT_ANGULAR_RADIUS,
    );
    View {
        name: "sun",
        sun: Sun::from_angles(azimuth, elevation, radius),
        description: Description {
            what: "the golden view's camera with the hero sun (8 degrees up, 0.03 radians wide) \
                   and the sun and the sky alone (no GI, no emitters) in both views: the \
                   terraces' shadows on each other",
            sun_azimuth: azimuth,
            sun_elevation: elevation,
            sun_angular_radius: radius,
            ..golden.description.clone()
        },
        ..golden
    }
}

/// The description of a view that is drawn under [`Sun::legacy`], whatever sun it was made with:
/// `use_legacy_light` replaces it, so the sun that the report names is the legacy one (#52).
pub fn under_the_legacy_sun(mut description: Description) -> Description {
    let (azimuth, elevation) = Sun::legacy().angles();
    description.sun_azimuth = azimuth;
    description.sun_elevation = elevation;
    description.sun_angular_radius = Sun::legacy().angular_radius();
    description
}

/// The pit: a rectangle of the hillside dug out down to a flat floor, `depth` Voxels below the
/// lowest ground on its rim. With the sun across it, one wall and the near part of the floor are
/// lit, and the far wall and the far part of the floor are lit by what those reflect.
const PIT_X: (i32, i32) = (-60, -20);
const PIT_Z: (i32, i32) = (-70, -10);
const PIT_DEPTH: i32 = 40;

/// Top solid Voxel of the column (x, z), scanning down from the top of the patch.
fn ground(store: &BrickStore, x: i32, z: i32) -> Option<i32> {
    (PATCH_BOTTOM..=PATCH_TOP)
        .rev()
        .find(|&y| store.get(VoxelCoord([x, y, z])).is_some())
}

/// The patch with the pit dug, and what was dug. Every Voxel inside the pit's box and above its
/// floor is set to air.
fn dig_pit(store: &mut BrickStore) -> PitDescription {
    // The floor is `PIT_DEPTH` below the lowest ground on the rim.
    let rim: Vec<i32> = (PIT_X.0 - 1..=PIT_X.1 + 1)
        .flat_map(|x| [(x, PIT_Z.0 - 1), (x, PIT_Z.1 + 1)])
        .chain((PIT_Z.0 - 1..=PIT_Z.1 + 1).flat_map(|z| [(PIT_X.0 - 1, z), (PIT_X.1 + 1, z)]))
        .filter_map(|(x, z)| ground(store, x, z))
        .collect();
    let rim_low = *rim.iter().min().expect("the pit's rim is on the patch");
    let rim_high = *rim.iter().max().expect("the pit's rim is on the patch");
    let floor = rim_low - PIT_DEPTH;
    let mut dug = 0;
    for x in PIT_X.0..=PIT_X.1 {
        for z in PIT_Z.0..=PIT_Z.1 {
            for y in floor + 1..=PATCH_TOP {
                let at = VoxelCoord([x, y, z]);
                if store.get(at).is_some() {
                    store.set(at, None);
                    dug += 1;
                }
            }
        }
    }
    PitDescription {
        voxels_dug: dug,
        x: PIT_X,
        z: PIT_Z,
        floor_y: floor,
        rim_low_y: rim_low,
        rim_high_y: rim_high,
    }
}

/// A view with real inter-reflection: the pit, looked into from its rim. The camera is 20 Voxels
/// above the rim's highest ground and 14 Voxels beyond the pit's +z rim, looking down
/// at about 40 degrees at the far (-z) wall. The sun is behind that wall, a little to -x and 46
/// degrees up: it lights the near part of the floor and the near wall, while the far wall and the
/// far part of the floor are in the shadow of the far rim and see the sun only by reflection.
pub fn pit() -> View {
    let mut store = patch_store();
    let pit = dig_pit(&mut store);
    let cx = f64::from(PIT_X.0 + PIT_X.1) / 2.0;
    let (from, to) = (
        [
            cx,
            f64::from(pit.rim_high_y) + 20.0,
            f64::from(PIT_Z.1) + 14.0,
        ],
        [cx, f64::from(pit.floor_y) + 8.0, f64::from(PIT_Z.0) + 25.0],
    );
    let camera = Camera::looking_at(from, to);
    let sun_angles = (std::f32::consts::PI + 0.26, 0.8, 0.04);
    View {
        name: "pit",
        scene_name: PATCH,
        scene: Scene::new(&store, None),
        camera,
        sun: Sun::from_angles(sun_angles.0, sun_angles.1, sun_angles.2),
        description: description(
            "a pit dug into the golden view's hillside, seen from its rim: the sunlit floor and \
             near wall light the far wall and the shadowed part of the floor",
            (from, to),
            &camera,
            sun_angles,
            Some(pit),
        ),
        water: None,
        own_sun: false,
        light: Light::Legacy,
        gated: true,
    }
}

/// A lake of 120 by 120 Voxels (6 m) with a bank of rock that stands above it on one side, the
/// scene of the water views (the water golden's, `crates/render/tests/water_surface.rs`).
fn lake_store() -> BrickStore {
    let (water, rock) = (material("water"), material("rock"));
    let mut store = BrickStore::new();
    for x in -60..60 {
        for z in -60..60 {
            for y in 0..8 {
                store.set(VoxelCoord([x, y, z]), Some(water));
            }
            if x >= 20 {
                for y in 8..12 {
                    store.set(VoxelCoord([x, y, z]), Some(rock));
                }
            }
        }
    }
    store
}

/// The water, pinned at the ceiling's tier, a breeze and a time that shows the waves.
fn water_look() -> WaterLook {
    WaterLook {
        tier: render::WaterTier::CEILING,
        wind: [9.0, 0.0, 3.0],
        time: 137.0,
    }
}

fn water_view(
    name: &'static str,
    what: &'static str,
    (from, to): ([f64; 3], [f64; 3]),
    sun_angles: (f32, f32, f32),
) -> View {
    let camera = Camera::looking_at(from, to);
    View {
        name,
        scene_name: "a lake with a bank of rock, 120 by 120 Voxels (flat test scene)",
        scene: Scene::new(&lake_store(), None),
        camera,
        sun: Sun::from_angles(sun_angles.0, sun_angles.1, sun_angles.2),
        description: description(what, (from, to), &camera, sun_angles, None),
        water: Some(water_look()),
        own_sun: false,
        light: Light::Legacy,
        gated: true,
    }
}

/// The water with the bank in the mirror (#368): the sun low over the bank's far side, the waves,
/// the glint, and the foam along the shore. The Reference's mirror follows the bank into the
/// water; Primary's does as well at the ceiling tier (3b's traced ray, #369), so this view's gap
/// has the waves', the bank's and the bed's, and it is the one the owner's 0.05 gate for 3b is on.
pub fn water_shore() -> View {
    water_view(
        "water_shore",
        "a lake seen from its level with the sun low over a bank of rock: waves, glint, the bank          in the mirror and foam along the shore",
        ([4.0, 11.0, 20.0], [14.0, 8.0, -4.0]),
        (2.6, 0.3, 0.04),
    )
}

/// The same lake looking away from the bank, with the sun in front: nothing but sky in the
/// mirror, so that its gap is the waves' and the glint's alone, and the difference from
/// [`water_shore`]'s is what the bank and the bed add.
pub fn water_open() -> View {
    water_view(
        "water_open",
        "the lake looking away from its bank, the sun low in front: waves and glint, only sky in          the mirror",
        ([4.0, 11.0, 20.0], [-40.0, 8.0, 0.0]),
        (-1.99, 0.3, 0.04),
    )
}

/// The glossy view (#404): a floor of granite with a slab of obsidian in it, and blocks of crystal,
/// ice, marble, steel, copper and mud round it, under a sun as wide as the game's
/// ([`render::sun::DEFAULT_ANGULAR_RADIUS`]). The camera is placed so that the slab's mirror
/// direction at the centre of the view is the sun's direction: the slab shows the sun's disc and
/// the blocks beside it, and the rough granite sees only the soft sky and bounced light.
fn glossy_store() -> BrickStore {
    let mut store = BrickStore::new();
    let mut block = |name: &str, x: (i32, i32), y: (i32, i32), z: (i32, i32)| {
        let m = material(name);
        for x in x.0..x.1 {
            for y in y.0..y.1 {
                for z in z.0..z.1 {
                    store.set(VoxelCoord([x, y, z]), Some(m));
                }
            }
        }
    };
    block("granite", (-32, 32), (-4, 0), (-32, 32));
    block("obsidian", (-6, 6), (-1, 0), (-6, 6));
    // Beside the line from the slab's centre to the sun, so that none shades the highlight.
    block("marble", (7, 11), (0, 5), (-4, 0));
    block("steel", (2, 6), (0, 4), (7, 11));
    block("copper", (12, 16), (0, 4), (2, 6));
    block("ice", (-4, 0), (0, 3), (8, 12));
    block("crystal", (12, 16), (0, 4), (-10, -6));
    block("mud", (2, 10), (0, 2), (-13, -8));
    store
}

/// The glossy view's camera position and the point it looks at, in Voxels.
const GLOSSY_CAMERA: ([f64; 3], [f64; 3]) = ([-10.0, 7.0, -6.0], [0.0, 0.0, 0.0]);

pub fn glossy() -> View {
    let (from, to) = GLOSSY_CAMERA;
    let camera = Camera::looking_at(from, to);
    // The mirror, about the floor's up, of the direction from the slab's centre to the camera.
    let mirror: [f64; 3] = [to[0] - from[0], from[1] - to[1], to[2] - from[2]];
    let azimuth = mirror[0].atan2(mirror[2]) as f32;
    let elevation = mirror[1].atan2(mirror[0].hypot(mirror[2])) as f32;
    let radius = render::sun::DEFAULT_ANGULAR_RADIUS;
    let store = glossy_store();
    View {
        name: "glossy",
        scene_name: "a granite floor with an obsidian slab and blocks of the shining Materials \
                     (flat test scene)",
        scene: Scene::new(&store, None),
        camera,
        sun: Sun::from_angles(azimuth, elevation, radius),
        description: description(
            "an obsidian slab in a granite floor with blocks of crystal, ice, marble, steel, \
             copper and mud: the slab mirrors the game's 0.03 rad sun and the blocks",
            (from, to),
            &camera,
            (azimuth, elevation, radius),
            None,
        ),
        water: None,
        own_sun: true,
        light: Light::Legacy,
        gated: true,
    }
}

/// The name of the view in the emissive room.
const ROOM: &str = "room";
/// The rock of the room's walls and the block of light in it.
const ROOM_WALL: &str = "rock";
const ROOM_LAMP: &str = "warm light";
/// The lamp's intensity in the bench's rooms, in U, as in the render tests' room. The game's is
/// 0.17 U since #490, and under the legacy light there is no camera exposure to open up for it:
/// the room would be nearly black (#673).
const ROOM_LAMP_U: f32 = 10.0;

/// The Material table the bench's rooms are drawn with: the shipped one with their lamp.
pub fn room_materials() -> MaterialTable {
    MaterialTable::built_in().with_emissive_intensity(ROOM_LAMP, ROOM_LAMP_U)
}

fn material(name: &str) -> Material {
    Material(
        MaterialTable::built_in()
            .by_name(name)
            .unwrap_or_else(|| panic!("the built-in table has {name}"))
            .id,
    )
}

/// The room's walls: a box of rock with a hollow of 40 by 16 by 40 Voxels inside (x, y and z all
/// from 0), two Voxels thick, and with a wall across it at `x = 18..20` if `wall`.
fn room_store(wall: bool) -> BrickStore {
    let rock = material(ROOM_WALL);
    let lamp = material(ROOM_LAMP);
    let mut store = BrickStore::new();
    for x in -2..42 {
        for y in -2..18 {
            for z in -2..42 {
                let inside = (0..40).contains(&x) && (0..16).contains(&y) && (0..40).contains(&z);
                if !inside || (wall && (18..20).contains(&x)) {
                    store.set(VoxelCoord([x, y, z]), Some(rock));
                }
            }
        }
    }
    // The light: a block of 4 by 3 by 4 Voxels on the floor, in the far corner from the camera.
    for x in 28..32 {
        for y in 0..3 {
            for z in 8..12 {
                store.set(VoxelCoord([x, y, z]), Some(lamp));
            }
        }
    }
    store
}

/// The emissive room (#54): a closed room of rock, lit by one block of warm light and by nothing
/// else (no sun gets in), seen from a corner. Everything the room shows is the lamp's light, bounced:
/// what Primary's GI and the Reference's emitter sampling are for. The sun's angles are the golden
/// view's, and are not seen.
pub fn room() -> View {
    let (from, to) = ([4.0, 6.0, 34.0], [26.0, 3.0, 12.0]);
    let camera = Camera::looking_at(from, to);
    let sun_angles = (0.9, 0.25, 0.04);
    View {
        name: ROOM,
        scene_name: "emissive room: a closed box of rock with a block of warm light on the floor",
        scene: Scene::new(&room_store(false), None),
        camera,
        sun: Sun::from_angles(sun_angles.0, sun_angles.1, sun_angles.2),
        description: description(
            "a closed room of rock lit only by a block of warm light on its floor, seen from \
             the opposite corner",
            (from, to),
            &camera,
            sun_angles,
            None,
        ),
        water: None,
        own_sun: false,
        light: Light::Legacy,
        gated: true,
    }
}

/// The room with a wall across it that the lamp's light does not get through, for the dig that
/// lets it through: the store, and the camera that looks at the dark side. The Voxels to dig are
/// [`room_gap`].
pub fn walled_room() -> (BrickStore, Camera) {
    (
        room_store(true),
        Camera::looking_at(DARK_SIDE.0, DARK_SIDE.1),
    )
}

/// Where the dig's camera is and what it looks at, in the room's own Voxels (x, y and z from 0).
pub const DARK_SIDE: ([f64; 3], [f64; 3]) = ([4.0, 6.0, 34.0], [14.0, 3.0, 10.0]);
/// The point of the wall the game's dig is aimed at, from the dark side's camera: the face of the
/// wall at x = 18, in its middle.
pub const WALL_AIM: [f64; 3] = [18.0, 5.5, 19.0];

/// The walled room (see [`walled_room`]) made in `store` with its corner at `at`, in Voxels:
/// the hollow is cleared, so that it may be made where there is ground. Returns the bricks it
/// changed, for the scene to take in.
pub fn put_walled_room(store: &mut BrickStore, at: [i32; 3]) -> Vec<BrickCoord> {
    let rock = material(ROOM_WALL);
    let lamp = material(ROOM_LAMP);
    let mut changed = std::collections::BTreeSet::new();
    let mut set = |store: &mut BrickStore, v: [i32; 3], m: Option<Material>| {
        let at = VoxelCoord(std::array::from_fn(|a| v[a] + at[a]));
        changed.insert(at.brick());
        store.set(at, m);
    };
    for x in -2..42 {
        for y in -2..18 {
            for z in -2..42 {
                let inside = (0..40).contains(&x) && (0..16).contains(&y) && (0..40).contains(&z);
                let wall = (18..20).contains(&x);
                set(store, [x, y, z], (!inside || wall).then_some(rock));
            }
        }
    }
    for x in 28..32 {
        for y in 0..3 {
            for z in 8..12 {
                set(store, [x, y, z], Some(lamp));
            }
        }
    }
    changed.into_iter().collect()
}

/// The Voxels of the wall that the dig takes out: a gap 2 Voxels thick, 8 high and 10 wide.
pub fn room_gap() -> Vec<VoxelCoord> {
    let mut gap = Vec::new();
    for x in 18..20 {
        for y in 2..10 {
            for z in 14..24 {
                gap.push(VoxelCoord([x, y, z]));
            }
        }
    }
    gap
}

// The full-planet views (#399) ---------------------------------------------------------------

/// The names of the full-planet views, in report order. They are recorded beside the patch views
/// and the sun-and-sky view and do not gate until the optimisation pass (after the showcase, with
/// the clouds in the Reference view, #342).
pub const WORLD_VIEWS: [&str; 3] = ["forest_floor", "far_landscape", "night_emitters"];

/// What a full-planet view pins: a place on the home Planet (its seed and radius are the client's),
/// a time of day and the clear-sky Weather override. The coordinates are in Voxels from the Planet's
/// centre, pinned on the 100 km Planet of seed `0xB4A7A9AC`, and move when the generator, the radius
/// or the seed changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PinnedWorld {
    pub name: &'static str,
    pub what: &'static str,
    pub scene_name: &'static str,
    pub from: [f64; 3],
    pub to: [f64; 3],
    /// The world clock's time of day, in `[0, 1)` (0 midnight, 0.5 noon).
    pub time_of_day: f64,
    /// Whether the scene gets the pinned emissive Voxels of the night view (`night_emitters`).
    pub emissive: bool,
    /// The camera's height above the Planet's ground at `from`, in metres: eye height for the
    /// two ground views, and 6.7 km above the sea floor (5 km above sea level) for the far one.
    /// Checked in [`build_world_view`] and by a test on the CPU, so a move of the Planet fails
    /// loudly instead of drawing a view from underground or far above the ground.
    pub height_metres: f64,
}

/// The three pinned full-planet views of #399, found on the 100 km home Planet (seed
/// `0xB4A7A9AC`, generator 26) by the look-dev tour's searches: its forest floor (247 trees within
/// 40 m, a 31 m tree 12 m ahead), its greatest range at noon from 5 km above sea level, aimed at
/// the 4596 m peak, and its valley floor at 45 m, with that peak above it within 22 km, for the
/// night camp. They move when the generator, the Planet's radius or the seed changes.
pub fn pinned_world_views() -> [PinnedWorld; 3] {
    const W: &str = "the 100 km home Planet (seed 0xB4A7A9AC)";
    [
        PinnedWorld {
            name: WORLD_VIEWS[0],
            what: "the floor of a temperate forest at eye height, 12 m from a 31 m tree, with the \
                   canopy and the generated ground cover (#205, #273) in view, midday",
            scene_name: W,
            from: [-1437298.2916968595, 1374303.1430127067, -285586.33926587104],
            to: [-1437161.4302426432, 1374500.7397682176, -285627.4007553569],
            time_of_day: 0.5,
            emissive: false,
            height_metres: 1.7,
        },
        PinnedWorld {
            name: WORLD_VIEWS[1],
            what: "the greatest range from 5 km above sea level, aimed at its 4596 m peak: the \
                   far LOD levels, the haze and the distant trees, midday",
            scene_name: W,
            from: [914463.3927431427, 1307417.1674471358, 1365436.579851737],
            to: [1112228.426918534, 1446131.0493103436, 1023605.0164755308],
            time_of_day: 0.5,
            emissive: false,
            height_metres: 6723.155,
        },
        PinnedWorld {
            name: WORLD_VIEWS[2],
            what: "a valley floor at 45 m after dark (midnight), lit by pinned emissive Voxels \
                   (crystal clusters, warm light blocks and glowing Plants) and the Moon light",
            scene_name: W,
            from: [779794.3998779084, 1430750.9007104705, 1161109.2942799812],
            to: [1112228.426918534, 1446131.0493103436, 1023605.0164755308],
            time_of_day: 0.0,
            emissive: true,
            height_metres: 1.7,
        },
    ]
}

/// The pinned water of the full-planet views: the ceiling tier, the clear sky's breeze and time 0.
/// No new view has water as its subject, but the far landscape may show the sea or a river.
fn world_water_look() -> WaterLook {
    WaterLook {
        tier: WaterTier::CEILING,
        wind: [7.0, 0.0, 3.5],
        time: 0.0,
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(a: [f64; 3]) -> [f64; 3] {
    let len = dot(a, a).sqrt();
    a.map(|c| c / len)
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] + b[i])
}

fn scale(a: [f64; 3], s: f64) -> [f64; 3] {
    a.map(|c| c * s)
}

/// A tangent frame on the sphere at `dir`: `ahead` is `forward` flattened onto the tangent plane,
/// `side` across it, and `up` the radial direction.
struct GroundFrame {
    up: [f64; 3],
    ahead: [f64; 3],
    side: [f64; 3],
    ground: [f64; 3],
}

fn ground_frame(planet: &Planet, dir: [f64; 3], forward: [f64; 3]) -> GroundFrame {
    let up = unit(dir);
    let flat = std::array::from_fn(|i| forward[i] - up[i] * dot(forward, up));
    let ahead = unit(flat);
    let side = cross(up, ahead);
    let height = planet.ground_height(up).max(0.0);
    let ground = scale(up, planet.sea_radius() + height);
    GroundFrame {
        up,
        ahead,
        side,
        ground,
    }
}

impl GroundFrame {
    /// A point `ahead`, `across` and `up` Voxels from the ground at the frame's place.
    fn at(&self, ahead: f64, across: f64, up: f64) -> [f64; 3] {
        std::array::from_fn(|i| {
            self.ground[i] + self.ahead[i] * ahead + self.side[i] * across + self.up[i] * up
        })
    }
}

/// A point on the ground `metres` ahead and `across` metres to the side of `origin`'s ground
/// direction, with its frame.
fn place_frame(
    planet: &Planet,
    origin: [f64; 3],
    forward: [f64; 3],
    ahead_m: f64,
    across_m: f64,
) -> GroundFrame {
    let m = brick_store::VOXELS_PER_METRE;
    let up = unit(origin);
    let flat = unit(std::array::from_fn(|i| {
        forward[i] - up[i] * dot(forward, up)
    }));
    let side = cross(up, flat);
    let radius = planet.sea_radius();
    let dir = unit(add(
        up,
        add(
            scale(flat, ahead_m * m / radius),
            scale(side, across_m * m / radius),
        ),
    ));
    ground_frame(planet, dir, forward)
}

/// Sets one Voxel of the pinned scene if the Planet has air there, making the brick from the
/// Planet first if it is not held.
fn put_emissive(store: &mut BrickStore, planet: &Planet, at: [f64; 3], material: Material) {
    let coord = VoxelCoord(at.map(|c| c.floor() as i32));
    if planet.voxel(coord).is_some() {
        return;
    }
    let brick = coord.brick();
    if store.brick(brick).is_none() {
        store.insert(brick, planet.brick(brick));
    }
    store.set(coord, Some(material));
}

/// Puts the pinned emissive Voxels of the night view into the ring: a crystal cluster, a couple of
/// warm light blocks and patches of glowing moss and glowing mushrooms, all in the first few
/// metres in front of the camera.
fn add_emissives(store: &mut BrickStore, planet: &Planet, spec: &PinnedWorld) {
    let forward = unit(std::array::from_fn(|i| spec.to[i] - spec.from[i]));
    let base_dir = unit(spec.from);

    // A crystal cluster 5 m ahead and a little to the left: small tapering prisms of three hues.
    let crystal = place_frame(planet, base_dir, forward, 5.0, -1.7);
    let (cyan, magenta, white, violet) = (
        material("crystal cyan"),
        material("crystal magenta"),
        material("crystal white"),
        material("crystal violet"),
    );
    for (ci, cj, height, radius, mat, lean_i, lean_j) in [
        (0.0, 0.0, 46.0, 4.2, cyan, 0.0, 0.0),
        (9.0, 7.0, 27.0, 3.0, magenta, 4.0, 2.0),
        (-8.0, 5.0, 21.0, 2.7, white, -3.0, 2.0),
        (5.0, -8.0, 16.0, 2.4, violet, 2.0, -3.0),
    ] {
        let h = height as i32;
        for level in 0..h {
            let t = level as f64 / height;
            let r = (radius * (1.0 - 0.75 * t)).max(0.8);
            let ri = r.ceil() as i32;
            let pi = ci + lean_i * t;
            let pj = cj + lean_j * t;
            for di in -ri..=ri {
                for dj in -ri..=ri {
                    if (f64::from(di * di + dj * dj)).sqrt() <= r + 0.25 {
                        let at = crystal.at(
                            pi + f64::from(di),
                            pj + f64::from(dj),
                            1.0 + f64::from(level),
                        );
                        put_emissive(store, planet, at, mat);
                    }
                }
            }
        }
    }

    // Two warm light blocks 6.5 m ahead and to the right: one squat, one a short post.
    let warm = material("warm light");
    for (ahead, across, w, depth, height) in [
        (6.5_f64, 1.4_f64, 4_i32, 4_i32, 8_i32),
        (7.2, 2.8, 2, 2, 14),
    ] {
        let frame = place_frame(planet, base_dir, forward, ahead, across);
        for h in 0..height {
            for i in -w..=w {
                for j in -depth..=depth {
                    let at = frame.at(f64::from(i), f64::from(j), 1.0 + f64::from(h));
                    put_emissive(store, planet, at, warm);
                }
            }
        }
    }

    // Glowing cover in the first few metres: moss carpets on the ground and a few glowing
    // mushrooms with stems and caps.
    let moss = material("glowing moss");
    let cap = material("glowing mushroom");
    let stem = material("mushroom stem");
    for (ahead, across, radius) in [
        (2.6_f64, 0.9_f64, 2.5_f64),
        (3.8, -0.4, 2.0),
        (4.4, 2.2, 2.4),
        (2.2, -2.0, 1.8),
        (5.8, 0.3, 1.6),
    ] {
        let frame = place_frame(planet, base_dir, forward, ahead, across);
        let r = radius.ceil() as i32;
        for i in -r..=r {
            for j in -r..=r {
                if (f64::from(i * i + j * j)).sqrt() <= radius {
                    let at = frame.at(f64::from(i), f64::from(j), 1.0);
                    put_emissive(store, planet, at, moss);
                }
            }
        }
    }
    for (ahead, across, height) in [
        (3.2_f64, 1.5_f64, 5_i32),
        (3.4, 1.85, 4),
        (4.6, -1.6, 6),
        (5.4, 1.9, 4),
        (2.8, -1.2, 4),
    ] {
        let frame = place_frame(planet, base_dir, forward, ahead, across);
        for h in 0..height {
            let at = frame.at(0.0, 0.0, 1.0 + f64::from(h));
            put_emissive(store, planet, at, stem);
        }
        for i in -2..=2 {
            for j in -2..=2 {
                if f64::from(i * i + j * j).sqrt() <= 2.3 {
                    let at = frame.at(f64::from(i), f64::from(j), 1.0 + f64::from(height));
                    put_emissive(store, planet, at, cap);
                }
            }
        }
    }
}

/// Fills a capped scene from the Planet's source in waves of the nearest wanted bricks. Unlike
/// `caves::fill` (whose 400-brick rounds keep a live frame's priority and upload bounded), a still
/// pinned view has no frame to keep up with, so it generates each wave on all the working threads
/// at once. The children are the same ones `children_from` makes for the loader, and `Scene::arrive`
/// takes them in the same order.
fn fill_scene(
    scene: &mut render::Scene,
    store: &mut BrickStore,
    position: [f64; 3],
) -> Result<(), Box<dyn std::error::Error>> {
    const WAVE: usize = 8192;
    let source = store.source().expect("the view's store has a source");
    let threads = machine::bulk_threads();
    let mut pending: Vec<(usize, BrickCoord)> = Vec::new();
    loop {
        pending.extend(scene.take_wanted());
        if pending.is_empty() {
            if scene.waiting() == 0 {
                return Ok(());
            }
            continue;
        }
        // Nearest first, as the loader does: the finest detail the camera sees is made first, and
        // the sort is by distance alone (ties are in the selection's deterministic order).
        pending.sort_by(|a, b| {
            render::lod::brick_distance(position, a.0, a.1)
                .total_cmp(&render::lod::brick_distance(position, b.0, b.1))
        });
        let take = pending.len().min(WAVE);
        let wave: Vec<(usize, BrickCoord)> = pending.drain(..take).collect();
        let made = machine::par_map(&wave, 64, threads, |&(level, coord)| {
            brick_store::children_with_solid(&*source, level, coord, |c| store.holds(level - 1, c))
        });
        for (&(level, coord), children) in wave.iter().zip(made) {
            store.hold_children_solid(level, coord, children);
        }
        scene.arrive(store, &wave)?;
    }
}

/// The height of `from`, in Voxels from the Planet's centre, above the ground under it, in metres.
fn camera_height(planet: &Planet, from: [f64; 3]) -> f64 {
    let len = from.iter().map(|v| v * v).sum::<f64>().sqrt();
    let up = from.map(|v| v / len);
    (len - planet.sea_radius() - planet.ground_height(up)) / brick_store::VOXELS_PER_METRE
}

/// Builds the scene and the view of a pinned full-planet view at `size` (the output/reference
/// resolution, which sets the LOD bands).
pub fn build_world_view(
    planet: &Planet,
    fit: SkyFit,
    spec: &PinnedWorld,
) -> Result<View, Box<dyn std::error::Error>> {
    // The camera must be at the height its spec pinned (eye height, or 5 km above sea level for
    // the far view): a move of the Planet leaves the old coordinates underground or far above it,
    // and this fails loudly rather than draw an empty view.
    let height = camera_height(planet, spec.from);
    assert!(
        (height - spec.height_metres).abs() <= 1.0,
        "pinned view {}: the camera is {:.2} m above the ground, not {:.2} m: the Planet moved \
         (pin it again)",
        spec.name,
        height,
        spec.height_metres
    );
    // A store that streams from the Planet's source, like the game's: only the bricks the
    // capped selection wants are generated, none of the whole-menu crust or Guard first. This
    // is what a still, pinned view needs (the client's loader pre-generates its spawn ring and
    // Guard for the player; a view that does not move does not need either).
    let mut store = BrickStore::new();
    store.set_source(planet_gen::planet::PlanetSource::new(planet.clone()));
    store.build_lod(crate::RING_LEVELS - 1);
    store.stream_from(crate::loader::GUARD_FIRST);
    if spec.emissive {
        add_emissives(&mut store, planet, spec);
    }
    // Pinned LOD bands as for a 360p view (d0 = 257 Voxels, 12.9 m), about a quarter of the
    // 1440p output's: the full-planet scene at the 1440p bands has millions of bricks and costs
    // the phase minutes to generate, while this keeps the forest floor's cover (level 0 to
    // 25.7 m) and far trees out to 6.6 km (level 8, the generator's last tree level) in view. The
    // Reference still traces at the output resolution.
    const WORLD_BANDS_HEIGHT: u32 = 360;
    let bands = Bands::new(WORLD_BANDS_HEIGHT, render::lod::VFOV, 1.0);
    let bound = render::scene::Bound {
        centre: [0; 3],
        radius: planet.max_radius(),
    };
    let (refs, words) = crate::expected_words(bands);
    let mut scene = render::Scene::rings_reserving_capped(
        &store,
        spec.from,
        bands,
        bound,
        refs,
        words,
        crate::horizon(planet),
    )?;
    fill_scene(&mut scene, &mut store, spec.from)?;
    drop(store);

    let camera = level_camera(spec.from, spec.to);
    let latitude = latitude_degrees(spec.from);
    let sky = DaySky::on(&fit, spec.time_of_day, PINNED_DATE, latitude);
    let (azimuth, elevation) = (
        sky.sun[0].atan2(sky.sun[2]),
        sky.sun[1].clamp(-1.0, 1.0).asin(),
    );
    let description = Description {
        what: spec.what,
        camera_from: spec.from,
        camera_to: spec.to,
        fov_y_deg: camera.fov_y.to_degrees(),
        sun_azimuth: azimuth,
        sun_elevation: elevation,
        sun_angular_radius: render::sun::DEFAULT_ANGULAR_RADIUS,
        pit: None,
        time_of_day: Some(spec.time_of_day),
        weather: Some("clear"),
        moon_elevation: Some(sky.moon_elevation_degrees()),
        planet_seed: Some(crate::SEED),
        planet_radius_voxels: Some(planet.radius()),
    };
    Ok(View {
        name: spec.name,
        scene_name: spec.scene_name,
        scene,
        camera,
        sun: Sun::default(),
        description,
        water: Some(world_water_look()),
        own_sun: false,
        light: Light::Game {
            sky,
            ground_level: planet.sea_radius(),
        },
        gated: false,
    })
}

// The motion/ghosting scene (#399) ---------------------------------------------------------

/// A pinned moving path of the ghosting measure: two camera keys in the close-object scene,
/// the resolution's vertical field of view, and the path's name and description.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionPath {
    pub name: &'static str,
    pub what: &'static str,
    pub from: [f64; 3],
    pub from_target: [f64; 3],
    pub to: [f64; 3],
    pub to_target: [f64; 3],
    pub fov_y_deg: f64,
}

/// The first pinned path: the camera starts looking left and sweeps right while moving 0.75 m
/// forward and 1 m sideways over 12 frames, a fast turn across the close trunks and bush.
pub fn motion_path() -> MotionPath {
    MotionPath {
        name: "close_object_sweep",
        what: "a fast sweep across close trunks and a low bush 2 to 2.7 m from the camera, with a \
               far backdrop 54 m behind them",
        from: [0.0, 34.0, 80.0],
        from_target: [-60.0, 30.0, 0.0],
        to: [20.0, 34.0, 65.0],
        to_target: [60.0, 30.0, 0.0],
        fov_y_deg: 70.0,
    }
}

/// The second pinned path: a strafe only, 0.7 Voxels (3.5 cm) a frame to the right for 12 frames
/// with the camera looking straight ahead, past a close trunk 2.5 m away. At 160x90 the trunk
/// moves about 2.4 output pixels a frame while the far wall behind it moves about 0.11; at
/// 2560x1440 the trunk moves about 38 and the wall about 1.7, still under the upscaler's 2-pixel
/// per-pixel motion gate (the case #399's first fix missed).
pub fn strafe_path() -> MotionPath {
    MotionPath {
        name: "strafe_past_trunk",
        what: "a pure strafe to the right at 0.7 Voxels a frame, 3.5 cm (2.1 m/s at 60 Hz), past \
               a close trunk 2.5 m ahead, with a textured wall 54 m behind it",
        from: [-100.0, 34.0, 80.0],
        from_target: [-100.0, 30.0, 0.0],
        to: [-92.3, 34.0, 80.0],
        to_target: [-92.3, 30.0, 0.0],
        fov_y_deg: 30.0,
    }
}

/// Both pinned paths of the motion measure, in report order.
pub fn motion_paths() -> [MotionPath; 2] {
    [motion_path(), strafe_path()]
}

/// The small scene of the motion measure: a flat patch of grassy ground with bark trunks, leaf
/// crowns and a bush close to the camera, against a textured far wall 54 m behind them and the
/// sky above it. It is a synthetic pin like the `golden` patch: cheap enough to run on lavapipe
/// in a test and deterministic, while showing the near-edge-against-far-background motion that
/// ghosts in play.
pub fn motion_view() -> View {
    let ground = material("grassy soil");
    let soil = material("soil");
    let bark = material("bark");
    let leaves = material("leaves");
    let mut store = BrickStore::new();
    for x in -140..=140 {
        for z in -140..=140 {
            for y in -4..=0 {
                store.set(
                    VoxelCoord([x, y, z]),
                    Some(if y == 0 { ground } else { soil }),
                );
            }
        }
    }
    let mut put = |x: i32, y: i32, z: i32, m: Material| {
        store.set(VoxelCoord([x, y, z]), Some(m));
    };
    // Trunks and their crowns: one left, one right, a low bush and a far tree for the close
    // sweep, and a green soil trunk in a clear lane 2.5 m ahead of the strafe path (its colour
    // lies inside the clamp slack of the far wall's rock-and-bark texture, as near-foreground
    // history does against noisy GI).
    let rock = material("rock");
    for (cx, cz, radius, height, material) in [
        (-20i32, 30i32, 4i32, 100i32, bark),
        (24, 42, 5, 86, bark),
        (-90, 30, 4, 90, soil),
        (-10, -35, 6, 155, bark),
        (-50, 48, 3, 60, bark),
    ] {
        for y in 1..=height {
            for i in -radius..=radius {
                for j in -radius..=radius {
                    if i * i + j * j <= radius * radius {
                        put(cx + i, y, cz + j, material);
                    }
                }
            }
        }
        // The crown is an ellipsoid round the top (not down to the ground: the trunk and the
        // far wall must show under it for the strafe path).
        let (ry, rx) = (radius * 4, radius * 5);
        for dy in -ry..=ry {
            for i in -rx..=rx {
                for j in -rx..=rx {
                    let n = dy * dy + i * i + j * j;
                    if n <= ry * ry && (i * 3 + j * 5 + dy * 7).rem_euclid(11) != 0 {
                        put(cx + i, height + dy, cz + j, leaves);
                    }
                }
            }
        }
    }
    // A low bush 1.75 m ahead and to the right of the path's start.
    let (bx, by, bz) = (30i32, 18i32, 58i32);
    for dx in -15i32..=15 {
        for dy in -14i32..=14 {
            for dz in -15i32..=15 {
                if dx * dx + dy * dy + dz * dz <= 15 * 15
                    && (dx * 5 + dy * 3 + dz * 7).rem_euclid(13) != 0
                {
                    let x = bx + dx;
                    let y = by + dy;
                    let z = bz + dz;
                    if y >= 1 {
                        put(x, y, z, leaves);
                    }
                }
            }
        }
    }
    // A textured wall 54 m behind the camera's start (z = -1008..-1001 Voxels), covering the
    // 30-degree strafe lane: 130 by 81 solid bricks of rock and bark in a checker of 0.4 m bricks.
    for bx in -77i32..=52 {
        for by in -40i32..=40 {
            let m = if (bx + by).rem_euclid(2) == 0 {
                rock
            } else {
                bark
            };
            store.insert(BrickCoord([bx, by, -126]), Brick::solid(m));
        }
    }
    let path = motion_path();
    let mut camera = Camera::looking_at(path.from, path.from_target);
    camera.fov_y = path.fov_y_deg.to_radians();
    View {
        name: "motion_scene",
        scene_name: "a pinned patch of ground with close trunks and a bush against a far wall and sky",
        scene: Scene::new(&store, None),
        camera,
        sun: Sun::legacy(),
        description: description(
            "a pinned close-object scene for the motion/ghosting score: trunks 2.5 m from the \
             camera, a low bush 1.8 m away, and a textured wall 54 m behind them against the sky",
            (path.from, path.from_target),
            &camera,
            {
                let (azimuth, elevation) = Sun::legacy().angles();
                (azimuth, elevation, Sun::legacy().angular_radius())
            },
            None,
        ),
        water: None,
        own_sun: false,
        light: Light::Legacy,
        gated: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rooms_picture_is_not_near_black() {
        let view = room();
        let mut gpu = view.offscreen(Resolution::native(64, 36)).unwrap();
        view.light(&mut gpu);
        gpu.set_flat_ambient(false);
        gpu.set_denoise(render::Denoise::Full);
        let mut image = gpu.render_upscaled(&view.camera);
        for _ in 0..31 {
            image = gpu.render_upscaled(&view.camera);
        }
        let mean = crate::bench::convergence::gi::mean_luminance(&image);
        eprintln!("the room's mean linear luminance: {mean:.4}");
        // Measured on lavapipe: 0.026 with the rooms' lamp, 0.0009 with the game's.
        assert!(mean > 0.01, "the room is nearly black: {mean:.4}");
    }

    #[test]
    fn the_sun_view_has_the_hero_suns_geometry_and_the_others_are_named_for_the_legacy_sun() {
        let sun = sun();
        let (azimuth, elevation) = sun.sun.angles();
        assert!((elevation - 8f32.to_radians()).abs() < 1e-5, "{elevation}");
        assert_eq!(sun.sun.angular_radius(), 0.03);
        assert_eq!(
            sun.description.sun_elevation,
            render::sun::DEFAULT_ELEVATION
        );
        assert!((azimuth - render::sun::DEFAULT_AZIMUTH).abs() < 1e-5);
        // The golden and the pit are drawn under the legacy sun, and say so.
        for view in [golden(), super::pit()] {
            let said = under_the_legacy_sun(view.description);
            assert_eq!(said.sun_angular_radius, 0.04);
            assert!((said.sun_elevation - Sun::legacy().angles().1).abs() < 1e-6);
            assert!(said.sun_elevation > 0.9, "about 54 degrees up");
        }
    }

    #[test]
    fn the_water_views_are_a_lake_under_their_own_sun_with_a_pinned_water() {
        let (shore, open) = (water_shore(), water_open());
        assert_eq!([shore.name, open.name], WATER_VIEWS);
        for view in [&shore, &open] {
            assert_eq!(view.water, Some(water_look()));
            // Their sun is drawn, so the description keeps it; the others are named for the legacy one.
            let said = view.description.clone();
            assert_eq!(said.sun_elevation, 0.3);
        }
        // The shore's camera sees the bank in its mirror and the open one's does not look at it.
        let towards = |v: &View| v.description.camera_to[0] - v.description.camera_from[0];
        assert!(towards(&shore) > 0.0 && towards(&open) < 0.0);
        let rock = material("rock");
        let store = lake_store();
        assert_eq!(store.get(VoxelCoord([30, 10, 0])), Some(rock));
        assert_eq!(store.get(VoxelCoord([0, 7, 0])), Some(material("water")));
        assert!(store.get(VoxelCoord([0, 8, 0])).is_none());
    }

    #[test]
    fn the_glossy_view_mirrors_the_games_sun_in_its_slab_among_the_shining_materials() {
        let view = glossy();
        assert_eq!(view.name, "glossy");
        let store = glossy_store();
        // The shining Materials of the ticket (#404), on a rough floor.
        for (at, name) in [
            ([8, 2, -2], "marble"),
            ([4, 2, 8], "steel"),
            ([14, 2, 4], "copper"),
            ([-2, 1, 10], "ice"),
            ([14, 2, -8], "crystal"),
            ([6, 1, -10], "mud"),
            ([0, -1, 0], "obsidian"),
            ([-20, -1, 0], "granite"),
        ] {
            assert_eq!(store.get(VoxelCoord(at)), Some(material(name)), "{name}");
        }
        // At the slab's centre the camera's mirror direction is the sun's, and the sun is the
        // game's width.
        assert_eq!(
            view.sun.angular_radius(),
            render::sun::DEFAULT_ANGULAR_RADIUS
        );
        let p = view.camera.position;
        let len = p.iter().map(|c| c * c).sum::<f64>().sqrt();
        let mirror = [-p[0] / len, p[1] / len, -p[2] / len];
        let sun = view.sun.direction().map(f64::from);
        for a in 0..3 {
            assert!((mirror[a] - sun[a]).abs() < 1e-6, "{mirror:?} vs {sun:?}");
        }
        // Nothing stands between the slab's centre and the sun.
        for step in 1..400 {
            let t = f64::from(step) * 0.1;
            let at: [i32; 3] = std::array::from_fn(|a| (sun[a] * t).floor() as i32);
            assert_eq!(store.get(VoxelCoord(at)), None, "{at:?} shades the slab");
        }
    }

    #[test]
    fn the_world_views_are_pinned_on_the_home_planet_with_their_times_and_clear_weather() {
        let views = pinned_world_views();
        assert_eq!(
            views.map(|v| v.name),
            ["forest_floor", "far_landscape", "night_emitters"]
        );
        for view in views {
            assert!(view.from.iter().chain(&view.to).all(|c| c.is_finite()));
            assert_ne!(view.from, view.to);
            assert!((0.0..1.0).contains(&view.time_of_day));
            assert!(view.scene_name.contains("seed 0xB4A7A9AC"));
        }
        // The night view is the one with the emitted light, and its Moon is up at midnight.
        assert!(views[2].emissive && !views[0].emissive && !views[1].emissive);
        assert_eq!(views[2].time_of_day, 0.0);
    }

    /// On the CPU, so that a Planet that moved fails in CI and not only on the machine with a GPU.
    #[test]
    fn every_world_view_has_its_camera_in_air_at_its_height_over_the_ground() {
        let planet = Planet::new(crate::world_map().0);
        for view in pinned_world_views() {
            let height = camera_height(&planet, view.from);
            assert!(
                (height - view.height_metres).abs() <= 1.0 && (1.0..10_000.0).contains(&height),
                "{}: {height} m over the ground, pinned {} m",
                view.name,
                view.height_metres
            );
            let at = VoxelCoord(view.from.map(|c| c.floor() as i32));
            assert_eq!(
                planet.voxel(at),
                None,
                "{}: the camera is in solid",
                view.name
            );
        }
    }

    #[test]
    fn the_pit_is_the_one_on_99_and_its_floor_is_the_depth_below_the_lowest_rim_ground() {
        // #99's `summary.json` is not kept, but a reviewer ran `client bench --short` on #187 and
        // its report matched it exactly. These are those values: if the generator, the patch or
        // the pit's construction changes, the pit moves, and the docs would still call it #99's.
        let mut store = patch_store();
        let pit = dig_pit(&mut store);
        assert_eq!(
            (pit.floor_y, pit.rim_low_y, pit.rim_high_y, pit.voxels_dug),
            (1470, 1510, 1518, 110_281)
        );
        assert_eq!(pit.floor_y, pit.rim_low_y - PIT_DEPTH);
        let view = super::pit();
        assert_eq!(view.description.camera_from, [-40.0, 1538.0, 4.0]);
        assert_eq!(view.description.camera_to, [-40.0, 1478.0, -45.0]);
        // Everything above the floor inside the box is air, the floor itself is not.
        for (x, z) in [(PIT_X.0, PIT_Z.0), (-40, -40), (PIT_X.1, PIT_Z.1)] {
            assert!(store.get(VoxelCoord([x, pit.floor_y + 1, z])).is_none());
            assert!(store.get(VoxelCoord([x, pit.floor_y, z])).is_some());
        }
    }
    #[test]
    fn the_motion_paths_are_pinned_across_close_objects_and_the_scene_has_them() {
        let [path, strafe] = motion_paths();
        assert_eq!(path.name, "close_object_sweep");
        assert_eq!(path.from, [0.0, 34.0, 80.0]);
        assert_eq!(path.to, [20.0, 34.0, 65.0]);
        assert_eq!(path.from_target, [-60.0, 30.0, 0.0]);
        assert_eq!(path.to_target, [60.0, 30.0, 0.0]);
        assert_eq!(path.fov_y_deg, 70.0);
        // The first camera moves 1 m sideways and 0.75 m forward, and its look sweeps right.
        assert_eq!(path.to[0] - path.from[0], 20.0);
        assert_eq!(path.to[2] - path.from[2], -15.0);
        assert!(path.to_target[0] > path.from_target[0]);
        // The second strafes only to the right, keeping its look direction: 7.7 Voxels over 11
        // intervals (0.7 a frame) with a 30-degree vertical field of view.
        assert_eq!(strafe.name, "strafe_past_trunk");
        assert_eq!(strafe.from, [-100.0, 34.0, 80.0]);
        assert_eq!(strafe.from[2], 80.0);
        assert_eq!(strafe.to[2], 80.0);
        assert!((strafe.to[0] - strafe.from[0] - 7.7).abs() < 1e-9);
        assert!((strafe.fov_y_deg - 30.0).abs() < 1e-9);
        assert_eq!(
            strafe.to_target[0] - strafe.from_target[0],
            strafe.to[0] - strafe.from[0]
        );
        let view = motion_view();
        assert_eq!(view.name, "motion_scene");
        assert!(!view.gated);
        assert!(matches!(view.light, Light::Legacy));
        assert_eq!(view.camera.position, path.from);
        // A bark trunk and the low bush are within a few metres of the path, and the ground is under it.
        assert_eq!(view.scene.level_at([0, 0, 0]), Some(0), "the ground");
        assert_eq!(view.scene.level_at([-20, 1, 30]), Some(0), "a close trunk");
        assert_eq!(
            view.scene.level_at([-90, 1, 30]),
            Some(0),
            "the strafe trunk"
        );
        assert_eq!(view.scene.level_at([30, 18, 59]), Some(0), "the low bush");
        // The far wall's front face is at z = -1001 Voxels, 54 m behind the camera at z = 80,
        // in the strafe lane at x = -100.
        assert_eq!(
            view.scene.level_at([-100, 0, -1001]),
            Some(0),
            "the far wall"
        );
    }
}
