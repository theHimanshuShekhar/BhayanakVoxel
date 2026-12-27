//! The bed under clear water has no holes (#584): a sea bed that slopes under 1 to 3 m of water,
//! seen from above, is seen at every pixel, with all of it at one level and where two levels meet.
//!
//! A pixel sees the bed if it changes when the bed's Material does: the Reference view with the
//! same samples gives the same number wherever the ray under the water found nothing.
//!
//! The water of a scene with no Planet is still water, which shows nothing under 3.5 m, so the
//! depth ends short of that. The selection's own test draws the bed to 5 m
//! (`every_brick_of_a_sloping_bed_that_water_touches_is_drawn`).
//!
//! These run on lavapipe in CI. Needs a Vulkan device.

use brick_store::{Brick, BrickCoord, BrickSource, BrickStore, Material, WATER_MATERIAL};
use render::lod::Bands;
use render::scene::Bound;
use render::{Camera, Offscreen, ReferenceOptions, Scene, Sun, WaterTier};

const ROCK: Material = Material(1);
const SNOW: Material = Material(14);

/// The image's side in pixels, and the half side of what it looks at, in Voxels.
const SIZE: u32 = 96;
const HALF: f64 = 44.0;

/// A sea bed of one Material under a sea at y = 0, deeper as `x + z` rises.
#[derive(Debug)]
struct Slope(Material);

impl Slope {
    /// The first Voxel of water over the bed in the column at `x`, `z`: 20 to 62 Voxels down.
    fn bed(x: i32, z: i32) -> i32 {
        -(42 + (x + z).div_euclid(4)).clamp(20, 62)
    }

    /// The least and one past the greatest y of a brick.
    fn span(level: usize, coord: BrickCoord) -> (i32, i32) {
        let size = 8i32 << level;
        (coord.0[1] * size, (coord.0[1] + 1) * size)
    }
}

impl BrickSource for Slope {
    fn brick(&self, level: usize, coord: BrickCoord) -> Brick {
        // Each Voxel is what is at its middle.
        let (size, half) = (1 << level, (1 << level) / 2);
        let at = |axis: usize, i: i32| coord.0[axis] * 8 * size + i * size + half;
        let mut brick = Brick::AIR;
        for i in 0..8 {
            for j in 0..8 {
                for k in 0..8 {
                    let (x, y, z) = (at(0, i), at(1, j), at(2, k));
                    let material = match y {
                        0.. => None,
                        y if y >= Self::bed(x, z) => Some(WATER_MATERIAL),
                        _ => Some(self.0),
                    };
                    brick.set([i as u8, j as u8, k as u8], material);
                }
            }
        }
        brick
    }

    fn water_in_reach(&self, level: usize, coord: BrickCoord) -> bool {
        let (low, high) = Self::span(level, coord);
        high > -160 && low < 0
    }
}

/// The store of a bed of `material`: 6.4 m square of it held, with the pyramid over it.
fn store_of(material: Material) -> BrickStore {
    let mut store = BrickStore::new();
    store.set_source(Slope(material));
    let source = store.source().expect("a source");
    for x in -8..8 {
        for y in -16..0 {
            for z in -8..8 {
                let coord = BrickCoord([x, y, z]);
                store.hold(0, coord, source.brick(0, coord), false);
            }
        }
    }
    store.build_lod(3);
    store
}

/// The camera `height` Voxels over the sea, looking down.
fn down_from(height: f64) -> ([f64; 3], Camera) {
    let from = [3.0, height, 2.0];
    let mut camera = Camera::looking_at(from, [0.0, -40.0, 0.0]);
    camera.fov_y = 2.0 * (HALF / (height + 40.0)).atan();
    (from, camera)
}

/// The Reference's image of a bed of `material`, three numbers a pixel.
fn image(material: Material, height: f64, d0: f64, levels: &[usize]) -> Vec<f32> {
    let (from, camera) = down_from(height);
    let bound = Bound {
        centre: [0; 3],
        radius: 120,
    };
    let scene =
        Scene::rings(&store_of(material), from, Bands::with_d0(d0), bound).expect("the scene fits");
    for level in 0..2 {
        assert_eq!(
            scene.level_bricks(level) > 0,
            levels.contains(&level),
            "level {level}"
        );
    }
    let mut offscreen = Offscreen::new(SIZE, SIZE, &scene).expect("a Vulkan device");
    offscreen.use_legacy_light();
    offscreen.set_reference_options(ReferenceOptions {
        flat_colours: true,
        ..Default::default()
    });
    // The most the water sees, and a flat calm sea.
    offscreen.set_water_tier(WaterTier::CEILING);
    offscreen.set_specular_tier(render::SpecularTier::FLOOR);
    offscreen.set_water_wind(Some([0.0; 3]));
    offscreen.set_water_time(0.0);
    offscreen.set_sun(Sun::from_angles(0.5, 1.2, 0.01));
    for _ in 0..16 {
        offscreen.reference_sample(&camera);
    }
    offscreen.read_accumulation()
}

/// Every pixel of the view from `height` sees the bed.
fn the_bed_is_seen_everywhere(height: f64, d0: f64, levels: &[usize]) {
    let rock = image(ROCK, height, d0, levels);
    let snow = image(SNOW, height, d0, levels);
    let holes: Vec<(usize, usize)> = rock
        .as_chunks::<3>()
        .0
        .iter()
        .zip(snow.as_chunks::<3>().0)
        .enumerate()
        .filter(|(_, (a, b))| a.iter().zip(*b).all(|(a, b)| (a - b).abs() < 1e-7))
        .map(|(i, _)| (i % SIZE as usize, i / SIZE as usize))
        .collect();
    assert!(
        holes.is_empty(),
        "{} of {} pixels do not see the bed, such as {:?}",
        holes.len(),
        SIZE * SIZE,
        &holes[..holes.len().min(8)]
    );
}

#[test]
fn a_sloping_bed_under_water_is_seen_at_every_pixel() {
    the_bed_is_seen_everywhere(1000.0, 1.0e5, &[0]);
}

/// The water's surface is at level 0 and the deeper bed at level 1: the ray under the water finds
/// it there too.
#[test]
fn a_sloping_bed_is_seen_where_two_levels_meet() {
    the_bed_is_seen_everywhere(150.0, 90.0, &[0, 1]);
}
