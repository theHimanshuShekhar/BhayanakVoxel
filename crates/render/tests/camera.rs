//! The camera's exposure end to end (#486): the sky share its probe measures, what a cave's
//! setting is at noon and at midnight, and how far a lit cave closes down. Needs a Vulkan device
//! (lavapipe in CI).

mod common;

use brick_store::{BrickStore, Material, VoxelCoord};
use materials::MaterialTable;
use render::camera_exposure::{NIGHT_LIMIT_EV100, TRIM_DOWN_STOPS, exposure_stops_for_ev100};
use render::{Camera, Image, Offscreen, Resolution, Scene, Sun};

const W: u32 = 96;
const H: u32 = 54;

fn material(name: &str) -> Material {
    Material(MaterialTable::built_in().by_name(name).unwrap().id)
}

/// A floor, open to the sky, with a tunnel of rock on it from x = 0 on: 40 Voxels wide, 30 high
/// inside, its mouth at x = 0, its far end closed at x = 160.
fn tunnel() -> Scene {
    Scene::new(&tunnel_store(), None)
}

fn tunnel_store() -> BrickStore {
    let rock = material("rock");
    let mut store = BrickStore::new();
    for x in -120..168 {
        for z in -64..104 {
            for y in -4..0 {
                store.set(VoxelCoord([x, y, z]), Some(rock));
            }
        }
    }
    for x in 0..168 {
        for y in 0..38 {
            for z in -8..48 {
                let inside = x < 160 && y < 30 && (0..40).contains(&z);
                if !inside {
                    store.set(VoxelCoord([x, y, z]), Some(rock));
                }
            }
        }
    }
    store
}

/// The tunnel shut at both ends and with nothing round it: a cave that no light of the sun or the
/// sky reaches, not even by a bounce. (The open tunnel's far end is not one: the floor outside
/// lights it, faintly, through the mouth.)
fn sealed_cave(lamp: bool) -> Scene {
    let rock = material("rock");
    let mut store = BrickStore::new();
    for x in -8..168 {
        for y in -4..38 {
            for z in -8..48 {
                let inside = (0..160).contains(&x) && (0..30).contains(&y) && (0..40).contains(&z);
                if !inside {
                    store.set(VoxelCoord([x, y, z]), Some(rock));
                }
            }
        }
    }
    if lamp {
        lamp_block(&mut store);
    }
    Scene::new(&store, None)
}

/// A block of warm light on the floor at the tunnel's far end.
fn lamp_block(store: &mut BrickStore) {
    for x in 150..154 {
        for y in 0..4 {
            for z in 18..22 {
                store.set(VoxelCoord([x, y, z]), Some(material("warm light")));
            }
        }
    }
}

/// A floor under a closed canopy of leaves.
fn under_leaves() -> Scene {
    let mut store = BrickStore::new();
    for x in -64..64 {
        for z in -64..64 {
            store.set(VoxelCoord([x, -1, z]), Some(material("rock")));
            for y in 30..34 {
                store.set(VoxelCoord([x, y, z]), Some(material("leaves")));
            }
        }
    }
    Scene::new(&store, None)
}

/// A camera at `x` along the tunnel's middle, head high, looking down it.
fn at(x: f64) -> Camera {
    Camera::looking_at([x, 16.0, 20.0], [x + 40.0, 10.0, 20.0])
}

/// An `Offscreen` with the game's GI: its flat ambient lights a cave that no light reaches.
fn gpu_of(scene: &Scene) -> Offscreen {
    let mut gpu = Offscreen::with_resolution(Resolution::native(W, H), scene).unwrap();
    gpu.set_flat_ambient(false);
    gpu
}

/// The sun 60 degrees up.
fn noon(gpu: &mut Offscreen) {
    gpu.set_sun(Sun::new([0.5, 0.866, 0.0], 0.03).unwrap());
}

/// The sun straight down.
fn midnight(gpu: &mut Offscreen) {
    gpu.set_sun(Sun::new([0.0, -1.0, 0.0], 0.03).unwrap());
}

fn brightest(image: &Image) -> u8 {
    image
        .rgba
        .chunks(4)
        .flat_map(|p| p[..3].iter().copied())
        .max()
        .unwrap()
}

#[test]
fn the_sky_share_is_one_in_the_open_under_leaves_too_and_nothing_at_the_end_of_a_tunnel() {
    let mut gpu = gpu_of(&tunnel());
    noon(&mut gpu);
    gpu.render(&at(-100.0));
    let open = gpu.sky_share();
    assert!(open > 0.9, "in the open: {open}");
    gpu.render(&at(150.0));
    let deep = gpu.sky_share();
    assert!(deep < 0.02, "at the end of the tunnel: {deep}");

    let mut gpu = gpu_of(&under_leaves());
    noon(&mut gpu);
    gpu.render(&at(0.0));
    let forest = gpu.sky_share();
    assert!(forest > 0.9, "under a canopy: {forest}");
}

#[test]
fn the_sky_share_falls_steadily_on_a_walk_into_a_cave_and_is_the_same_on_the_way_back() {
    let mut gpu = gpu_of(&tunnel());
    noon(&mut gpu);
    // Steps of 2 Voxels (20 cm), from well outside to deep inside.
    let places: Vec<f64> = (0..=100).map(|k| -60.0 + f64::from(k) * 2.0).collect();
    let share = |gpu: &mut Offscreen, x: f64| {
        gpu.render(&at(x + 0.5));
        gpu.sky_share()
    };
    let walk: Vec<f32> = places.iter().map(|&x| share(&mut gpu, x)).collect();
    let mut largest = 0.0f32;
    for pair in walk.windows(2) {
        largest = largest.max((pair[1] - pair[0]).abs());
        // A step the wrong way is at most a few rays of the 256.
        assert!(pair[1] <= pair[0] + 4.0 / 256.0, "{walk:?}");
    }
    assert!(largest < 0.08, "a step of {largest}: {walk:?}");
    assert!(walk[0] > 0.9 && *walk.last().unwrap() < 0.02, "{walk:?}");
    for (k, &x) in places.iter().enumerate().rev().step_by(9) {
        assert_eq!(share(&mut gpu, x), walk[k], "at {x}");
    }
}

/// The camera's stops and the picture after `frames` frames from a new start, with the sun where
/// `sun` puts it: the radiance cache is as warm for one hour as for the other.
fn settled(scene: &Scene, camera: &Camera, sun: fn(&mut Offscreen), frames: u32) -> (f32, Image) {
    let mut gpu = gpu_of(scene);
    sun(&mut gpu);
    let mut image = gpu.render(camera);
    for _ in 1..frames {
        image = gpu.render(camera);
    }
    (gpu.exposure_stops(false).unwrap(), image)
}

#[test]
fn a_cave_is_exposed_the_same_at_noon_and_at_midnight_and_an_unlit_one_is_black() {
    let cave = sealed_cave(false);
    // Far enough in that the probe sees no sky.
    let camera_deep = at(150.0);
    let (by_day, day) = settled(&cave, &camera_deep, noon, 2);
    let (by_night, night) = settled(&cave, &camera_deep, midnight, 2);
    assert!(
        (by_day - by_night).abs() < 0.05,
        "noon {by_day}, midnight {by_night}"
    );
    assert!(brightest(&day) <= 2, "noon: {}", brightest(&day));
    assert!(brightest(&night) <= 2, "midnight: {}", brightest(&night));
}

#[test]
fn a_lit_cave_closes_down_further_than_the_trim() {
    let cave = sealed_cave(true);
    let night_limit = exposure_stops_for_ev100(NIGHT_LIMIT_EV100);
    let camera = at(130.0);
    let (by_day, _) = settled(&cave, &camera, noon, 8);
    let (by_night, _) = settled(&cave, &camera, midnight, 8);
    assert!(
        by_day < night_limit - TRIM_DOWN_STOPS - 0.5,
        "{by_day} against the night limit's {night_limit}"
    );
    assert!(
        (by_day - by_night).abs() < 0.05,
        "noon {by_day}, midnight {by_night}"
    );
}

/// A cave that only a dim crystal lights holds light far under the day's precision (1 / 1024 U,
/// the radiance cache's whole step), and it is the same cave at noon as at midnight: nothing of
/// the sun or the sky reaches it (#490). The precision is chosen by the light outdoors, so the
/// cache must keep a sample's remainder by day too.
#[test]
fn a_cave_lit_by_a_crystal_is_as_bright_at_noon_as_at_midnight() {
    let mut store = tunnel_store();
    // Shut the mouth and everything round it: `sealed_cave`'s shell.
    for x in -8..168 {
        for y in -4..38 {
            for z in -8..48 {
                let inside = (0..160).contains(&x) && (0..30).contains(&y) && (0..40).contains(&z);
                if !inside {
                    store.set(VoxelCoord([x, y, z]), Some(material("rock")));
                }
            }
        }
    }
    for x in 150..154 {
        for y in 0..4 {
            for z in 18..22 {
                store.set(VoxelCoord([x, y, z]), Some(material("crystal cyan")));
            }
        }
    }
    let cave = Scene::new(&store, None);
    let green = |sun: fn(&mut Offscreen)| {
        let mut gpu = gpu_of(&cave);
        sun(&mut gpu);
        for _ in 0..64 {
            gpu.render(&at(120.0));
        }
        let ((w, h, hdr), _) = gpu.read_hdr_and_bloom();
        hdr.iter().map(|p| f64::from(p[1])).sum::<f64>() / f64::from(w * h)
    };
    let by_day = green(noon);
    let by_night = green(midnight);
    assert!(by_night > 0.0, "the crystal lights the cave");
    assert!(
        (by_day / by_night - 1.0).abs() < 0.02,
        "noon {by_day:e}, midnight {by_night:e}"
    );
}

/// A wall of rock 100 m wide and 60 m high, 500 m from a floor, with the tunnel on the floor or
/// not: what a camera in the tunnel sees out of its mouth, and the same camera with no tunnel.
fn a_far_wall(tunnelled: bool) -> Scene {
    let rock = material("rock");
    let mut store = if tunnelled {
        tunnel_store()
    } else {
        BrickStore::new()
    };
    // From below the eye too: the centre pixel's ray dips under the horizon by half a pixel.
    for y in -600..600 {
        for z in -980..1020 {
            store.set(VoxelCoord([-10_000, y, z]), Some(rock));
        }
    }
    Scene::new(&store, None)
}

/// The air is faded by the camera's sky share near the camera only: a landscape seen from deep in a
/// tunnel, out of its mouth, keeps the haze that it has from outside. The sun is low beyond the
/// wall, so the face that is seen is in shade and the air's own light shows against it.
#[test]
fn a_far_wall_seen_out_of_a_cave_keeps_its_haze() {
    let centre = |tunnelled: bool| {
        // The flat ambient, not the cache: the wall's own light is then the same in both.
        let scene = a_far_wall(tunnelled);
        let mut gpu = Offscreen::with_resolution(Resolution::native(W, H), &scene).unwrap();
        gpu.set_sun(Sun::new([-0.95, 0.31, 0.0], 0.03).unwrap());
        gpu.render(&Camera::looking_at(
            [150.0, 16.0, 20.0],
            [-10_000.0, 16.0, 20.0],
        ));
        let share = gpu.sky_share();
        let ((w, h, hdr), _) = gpu.read_hdr_and_bloom();
        (share, hdr[(h / 2 * w + w / 2) as usize])
    };
    let (open_share, open) = centre(false);
    let (deep_share, inside) = centre(true);
    assert!(
        open_share > 0.9 && deep_share < 0.02,
        "{open_share} {deep_share}"
    );
    for c in 0..3 {
        // The wall's pixel, not the sky's.
        assert!(open[c] < 0.3, "{open:?}");
        // The near air is 3 to 4.5% of this (the same light as before the halfway albedos of
        // #486, on a wall 0.72 as bright); all of the air faded by the share would be 10 to 14%.
        assert!(
            (inside[c] - open[c]).abs() < 0.06 * open[c],
            "from the tunnel {inside:?}, in the open {open:?}"
        );
    }
}
