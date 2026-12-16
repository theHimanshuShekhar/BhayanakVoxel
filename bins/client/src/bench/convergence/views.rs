//! The two still views of the convergence phase (ADR 0005), both on the patch of the **test
//! Planet** (the small sphere of 1500 Voxels, not the 320 km Planet) that the golden image tests
//! draw: the reference golden's view, and a pit dug into the same hillside.
//!
//! The numbers on #99 were taken at these cameras, suns and this pit, so a baseline made here can
//! be set beside them. The geometry is in Voxels and is the same as it was then; what a Voxel
//! measures changed from 10 cm to 5 cm (ADR 0007), so the pit is 2 m by 3 m and 2 m deep now, and
//! was 4 m by 6 m and 4 m deep. Nothing in the tracer depends on a Voxel's size in metres, so the
//! pictures are the same.

use brick_store::{BrickCoord, BrickStore, Material, VoxelCoord};
use materials::MaterialTable;
use render::{Camera, Scene, Sun};
use serde::Serialize;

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
    /// [`water_open`]): those are drawn under their own sun, not the legacy one, and are measured
    /// and not gated.
    pub water: Option<WaterLook>,
    /// What the glossy lobe traces, for the view that shows it ([`glossy`]): pinned at the ceiling
    /// so that the view is the same on every machine and its truth compares from run to run.
    pub specular: Option<render::SpecularTier>,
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
    /// Sets `gpu` up for this view: the legacy light of the phase's numbers, and for a water view
    /// its own sun and its pinned water.
    pub fn light(&self, gpu: &mut render::Offscreen) {
        gpu.use_legacy_light();
        if let Some(water) = self.water {
            gpu.set_sun(self.sun);
            gpu.set_water_tier(water.tier);
            gpu.set_water_wind(Some(water.wind));
            gpu.set_water_time(water.time);
        }
        if let Some(specular) = self.specular {
            gpu.set_specular_tier(specular);
        }
    }

    /// The description the report names: under the legacy sun, unless the view's own is drawn.
    pub fn described(mut self) -> View {
        if self.water.is_none() {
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
        specular: None,
    }
}

/// The sun-and-sky view (#52): the golden view's camera, with the **hero sun's** geometry (8
/// degrees up, 0.12 radians wide, the game's `Sun::default()`) so that Primary's shadows are
/// scored where the cosine at the disc's centre and the cosine of each sample differ most, and
/// drawn with the sun and the sky alone, no GI and no emitters, in both views. The terraces throw
/// long shadows across each other, with a wide penumbra. The legacy palette stays (see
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
            what: "the golden view's camera with the hero sun (8 degrees up, 0.12 radians wide) \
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
        specular: None,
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
        specular: None,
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

/// The glossy view (#404): a floor of granite under the legacy sun, with polished marble, ice,
/// steel and copper blocks. The camera is placed so that the floor's mirror direction at the
/// centre of the view is the sun's direction: the flat floor catches the sun's highlight, the
/// blocks show their own glints and each other's reflections, and the rough granite sees only the
/// soft sky and bounced light.
fn glossy_store() -> BrickStore {
    let mut store = BrickStore::new();
    let granite = material("granite");
    for x in -32..32 {
        for z in -32..32 {
            for y in -4..0 {
                store.set(VoxelCoord([x, y, z]), Some(granite));
            }
        }
    }
    let block =
        |store: &mut BrickStore, name: &str, x: (i32, i32), y: (i32, i32), z: (i32, i32)| {
            let m = material(name);
            for x in x.0..x.1 {
                for y in y.0..y.1 {
                    for z in z.0..z.1 {
                        store.set(VoxelCoord([x, y, z]), Some(m));
                    }
                }
            }
        };
    block(&mut store, "marble", (6, 10), (0, 5), (-4, 0));
    block(&mut store, "ice", (2, 6), (0, 3), (8, 12));
    block(&mut store, "steel", (12, 16), (0, 4), (4, 8));
    block(&mut store, "copper", (-8, -4), (0, 4), (8, 12));
    store
}

pub fn glossy() -> View {
    let (from, to) = ([-5.0, 8.0, -3.0], [0.0, 0.0, 0.0]);
    let camera = Camera::looking_at(from, to);
    let sun = Sun::legacy();
    let (azimuth, elevation) = sun.angles();
    let store = glossy_store();
    View {
        name: "glossy",
        scene_name: "a granite floor with marble, ice, steel and copper blocks (flat test scene)",
        scene: Scene::new(&store, None),
        camera,
        sun,
        description: description(
            "a granite floor with polished marble, ice, steel and copper blocks under the \
             legacy sun: the sun's highlight on the floor and the glossy blocks' reflections",
            (from, to),
            &camera,
            (azimuth, elevation, sun.angular_radius()),
            None,
        ),
        water: None,
        specular: Some(render::SpecularTier::CEILING),
    }
}

/// The rock of the room's walls and the block of light in it.
const ROOM_WALL: &str = "rock";
const ROOM_LAMP: &str = "warm light";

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
        name: "room",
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
        specular: None,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sun_view_has_the_hero_suns_geometry_and_the_others_are_named_for_the_legacy_sun() {
        let sun = sun();
        let (azimuth, elevation) = sun.sun.angles();
        assert!((elevation - 8f32.to_radians()).abs() < 1e-5, "{elevation}");
        assert_eq!(sun.sun.angular_radius(), 0.12);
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
    fn the_glossy_view_shows_the_polished_materials_and_its_floor_mirrors_the_legacy_sun() {
        let view = glossy();
        assert_eq!(view.name, "glossy");
        assert_eq!(view.specular, Some(render::SpecularTier::CEILING));
        let store = glossy_store();
        // The view's blocks are the polished and metal Materials of the ticket, on a rough floor.
        assert_eq!(store.get(VoxelCoord([8, 2, -2])), Some(material("marble")));
        assert_eq!(store.get(VoxelCoord([4, 1, 10])), Some(material("ice")));
        assert_eq!(store.get(VoxelCoord([14, 2, 6])), Some(material("steel")));
        assert_eq!(store.get(VoxelCoord([-6, 2, 10])), Some(material("copper")));
        assert_eq!(store.get(VoxelCoord([0, -1, 0])), Some(material("granite")));
        // At the centre of the floor the camera's mirror direction is the legacy sun's direction.
        let to_camera: [f64; 3] = std::array::from_fn(|a| view.camera.position[a]);
        let len = to_camera.iter().map(|c| c * c).sum::<f64>().sqrt();
        let v: [f64; 3] = std::array::from_fn(|a| to_camera[a] / len);
        let mirror = [-v[0], v[1], -v[2]];
        let sun = view.sun.direction().map(f64::from);
        for a in 0..3 {
            assert!((mirror[a] - sun[a]).abs() < 1e-6, "{mirror:?} vs {sun:?}");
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
}
