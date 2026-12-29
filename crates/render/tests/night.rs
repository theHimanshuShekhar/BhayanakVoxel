//! Many lamps (#405): the light tree finds them at any distance and in a crowd, and the Moon comes
//! from a body. Needs a Vulkan device (lavapipe in CI).

mod common;

use brick_store::{BrickStore, Material, VoxelCoord};
use materials::MaterialTable;
use render::daylight::{DaySky, MoonBody};
use render::night::NightLook;
use render::{Camera, Image, Offscreen, Resolution, Scene, Stages, Sun};

fn material(table: &MaterialTable, name: &str) -> Material {
    Material(table.by_name(name).unwrap().id)
}

/// A table of rock, a bright lamp and a dim lamp (the many far emitters of the test), flat.
fn night_table() -> MaterialTable {
    let entry = |id: u32, name: &str, albedo: f32, emission: f32| {
        format!(
            r#"
[[material]]
id = {id}
name = "{name}"
category = "light"
colour = [{albedo}, {albedo}, {albedo}]
noise_scale = 1.0
hue_jitter = 0.0
value_jitter = 0.0
roughness = 1.0
metalness = 0.0
emissive = [1.0, 0.8, 0.6]
emissive_intensity = {emission}
transparency = 0.0
transmission = 0.0
ior = 1.0
hardness = 1.0
density = 1000.0
fluid = "none"
walk_through = false
waterlogged = false
"#
        )
    };
    MaterialTable::parse(&format!(
        "{}{}{}",
        entry(1, "rock", 0.45, 0.0),
        entry(2, "bright light", 0.2, 10.0),
        entry(3, "dim light", 0.2, 0.2)
    ))
    .unwrap()
}

/// A floor 4 m square under a block of bright light 10 m above it (beyond the old three-cell
/// reach: cell -1 to cell 3 is out of its 27 neighbours), and `emitters - 1` dim one-Voxel lamps
/// scattered over a few hundred metres on a lattice to one side. The target floor has no sun: its
/// only light is the bright lamp's.
fn lit_floor_with_emitters(emitters: usize) -> Scene {
    assert!(emitters >= 1);
    let table = night_table();
    let (rock, bright, dim) = (
        material(&table, "rock"),
        material(&table, "bright light"),
        material(&table, "dim light"),
    );
    let mut store = BrickStore::new();
    // Floor: 4 m by 4 m (80 x 80 Voxels) at y = -1.
    for x in -40..40 {
        for z in -40..40 {
            store.set(VoxelCoord([x, -1, z]), Some(rock));
        }
    }
    // The bright lamp: 8 x 8 x 8 Voxels (0.4 m), one brick, at 10 m up.
    for x in 0..8 {
        for y in 200..208 {
            for z in 0..8 {
                store.set(VoxelCoord([x, y, z]), Some(bright));
            }
        }
    }
    // The scattered lamps on a 22 x 22 x 22 lattice of 20 m spacing (420 m across), one Voxel each,
    // spread evenly for the smaller counts.
    let side = 22usize;
    let total = side * side * side;
    let mut placed = 0usize;
    for i in 0..(emitters - 1) {
        let k = i * total / (emitters - 1);
        let (ix, iy, iz) = (k % side, (k / side) % side, k / (side * side));
        let at = [
            400 + ix as i32 * 400,
            400 + iy as i32 * 400,
            400 + iz as i32 * 400,
        ];
        store.set(VoxelCoord(at), Some(dim));
        placed += 1;
    }
    assert_eq!(placed, emitters - 1);
    Scene::new(&store, None)
}

fn mean_luminance(image: &Image) -> f32 {
    let n = (image.width * image.height) as f64;
    let sum: f64 = image
        .rgba
        .chunks(4)
        .map(|p| {
            let l = |c: u8| render::srgb_decode(f32::from(c) / 255.0);
            0.2126 * l(p[0]) + 0.7152 * l(p[1]) + 0.0722 * l(p[2])
        })
        .map(f64::from)
        .sum();
    (sum / n) as f32
}

/// The mean of the encoded bytes' luma, of 255: how bright the screen shows the picture.
fn mean_shown(image: &Image) -> f32 {
    let sum: f64 = image
        .rgba
        .chunks(4)
        .map(|p| 0.2126 * f64::from(p[0]) + 0.7152 * f64::from(p[1]) + 0.0722 * f64::from(p[2]))
        .sum();
    (sum / f64::from(image.width * image.height)) as f32
}

fn central_luminance(image: &Image) -> f32 {
    let (cx, cy) = (image.width / 2, image.height / 2);
    let mut sum = 0.0f32;
    let mut n = 0.0f32;
    for y in cy.saturating_sub(3)..=(cy + 3).min(image.height - 1) {
        for x in cx.saturating_sub(3)..=(cx + 3).min(image.width - 1) {
            let i = ((y * image.width + x) * 4) as usize;
            let l = |c: u8| render::srgb_decode(f32::from(c) / 255.0);
            sum += 0.2126 * l(image.rgba[i])
                + 0.7152 * l(image.rgba[i + 1])
                + 0.0722 * l(image.rgba[i + 2]);
            n += 1.0;
        }
    }
    sum / n
}

#[test]
fn a_scene_with_100_1000_and_10000_emitters_lights_the_floor_within_a_lamps_reach() {
    for count in [100usize, 1_000, 10_000] {
        let started = std::time::Instant::now();
        let scene = lit_floor_with_emitters(count);
        let built = started.elapsed();
        let table = night_table();
        let mut gpu =
            Offscreen::with_materials(Resolution::native(32, 24), &scene, &table).unwrap();
        gpu.use_legacy_light();
        gpu.set_sun(Sun::from_angles(0.0, -1.0, 0.04));
        gpu.set_flat_ambient(false);
        let (boxes, nodes, bytes) = {
            let e = gpu.emitters();
            (e.boxes, e.tree_nodes(), e.bytes())
        };
        assert_eq!(boxes, count, "the light tree holds every emitter");
        assert_eq!(nodes, 2 * count - 1);
        assert!(bytes <= 4 * 1024 * 1024, "{bytes} bytes");
        let camera = Camera::looking_at([4.0, 70.0, 70.0], [4.0, 0.0, 4.0]);
        // Primary: a few frames, so the cache and one sample's noise settle a little (the emitter
        // sample itself is direct; the floor is lit by the bright lamp).
        let mut image = gpu.render(&camera);
        for _ in 1..8 {
            image = gpu.render(&camera);
        }
        let centre = central_luminance(&image);
        eprintln!(
            "emitters {count}: scene {:.2} s, tree built in {} ms, {} nodes, {} bytes, centre {:.3}",
            built.as_secs_f64(),
            gpu.last_emitters().as_millis(),
            nodes,
            bytes,
            centre
        );
        assert!(
            centre > 0.015,
            "emitters {count}: the floor under the bright lamp is dark ({centre})"
        );
        // The Reference agrees the floor is lit, not just Primary's sampler.
        let reference = gpu.render_reference(&camera, 4);
        let reference_mean = mean_luminance(&reference);
        let image_mean = mean_luminance(&image);
        eprintln!("  primary mean {image_mean:.4}, reference mean {reference_mean:.4}");
        assert!(reference_mean > 0.002, "{count}: reference floor is dark");
        assert!(
            image_mean > 0.001,
            "{count}: primary floor is dark ({image_mean})"
        );
        assert!(
            (image_mean / reference_mean - 1.0).abs() < 0.15,
            "{count}: Primary {image_mean} against Reference {reference_mean}"
        );
    }
}

#[test]
fn a_new_moon_night_casts_no_moonlight_and_is_darker_than_a_full_moons() {
    // A MoonBody at phase 0 casts no light: only the night sky's own glow is left. The ground is
    // nearly black, darker than by a full Moon, and the skyline shows against the sky (#490).
    let mut store = BrickStore::new();
    // Ground fills the view (20 m of it), so the mean is the night on the ground.
    for x in -200..200 {
        for z in -200..200 {
            store.set(
                VoxelCoord([x, -1, z]),
                Some(material(MaterialTable::built_in(), "rock")),
            );
        }
    }
    let scene = Scene::new(&store, None);
    let down = Camera::looking_at([0.0, 3.0, 4.0], [0.0, 0.0, 0.0]);
    let level = Camera::looking_at([0.0, 30.0, 40.0], [0.0, 30.0, 0.0]);
    let render = |phase: f32, camera: &Camera| {
        let mut gpu = Offscreen::new(96, 54, &scene).unwrap();
        gpu.set_ground_level(0.0);
        gpu.set_stages(Stages::default());
        gpu.set_flat_ambient(false);
        gpu.set_day_sky(DaySky::at(0.0), true);
        gpu.set_moon_body(Some(
            MoonBody::new([0.0, 1.0, 0.0], 0.04, phase).expect("a moon"),
        ));
        let key = gpu.key_light(camera);
        (gpu.render(camera), key)
    };
    let (new, new_key) = render(0.0, &down);
    let (half, _) = render(0.5, &down);
    let (full, full_key) = render(1.0, &down);
    let new_mean = mean_luminance(&new);
    let full_mean = mean_luminance(&full);
    eprintln!("new moon mean {new_mean:.4}, full moon mean {full_mean:.4}");
    assert!(
        new_key.radiance.iter().all(|&c| c == 0.0),
        "a new Moon casts no light: {:?}",
        new_key.radiance
    );
    assert!(
        full_key.is_moon && full_key.radiance[0] > 0.0,
        "the full Moon is the key light at midnight: {full_key:?}"
    );
    assert!(
        new_mean < 0.6 * full_mean,
        "a new-moon night is as bright as a full Moon's: {new_mean} (full Moon {full_mean})"
    );
    assert!(new_mean > 0.0, "the night sky's glow lights the ground");
    // As the screen shows it, a full Moon's ground is one to walk by, about twice a new Moon's, and
    // a half Moon's is between them.
    let [new_seen, half_seen, full_seen] = [&new, &half, &full].map(mean_shown);
    eprintln!("shown, of 255: new {new_seen:.1}, half {half_seen:.1}, full {full_seen:.1}");
    assert!(
        full_seen > 2.0 * new_seen,
        "a full Moon's ground is not clearly brighter: {full_seen} against {new_seen}"
    );
    let step = full_seen - new_seen;
    assert!(
        half_seen > new_seen + 0.25 * step && half_seen < full_seen - 0.2 * step,
        "a half Moon's ground is not between: {new_seen}, {half_seen}, {full_seen}"
    );

    // Level, over the ground's far edge: the sky at the top against the ground at the bottom.
    let (view, _) = render(0.0, &level);
    let quarter = (view.width * (view.height / 4) * 4) as usize;
    let part = |rgba: &[u8]| Image {
        rgba: rgba.to_vec(),
        width: view.width,
        height: view.height / 4,
    };
    let sky = mean_luminance(&part(&view.rgba[..quarter]));
    let ground = mean_luminance(&part(&view.rgba[view.rgba.len() - quarter..]));
    eprintln!("new moon: sky {sky:.4}, ground {ground:.4}");
    assert!(
        sky > 1.5 * ground,
        "the skyline does not show at new moon: sky {sky}, ground {ground}"
    );
}

/// A crowded cluster of lamps low over a floor, partly hidden by rock pillars: the tree has to
/// choose among close, similarly important lights with occlusion, not between one bright lamp and
/// many far ones.
fn crowded_lamps_scene() -> Scene {
    let table = night_table();
    let (rock, bright, dim) = (
        material(&table, "rock"),
        material(&table, "bright light"),
        material(&table, "dim light"),
    );
    let mut store = BrickStore::new();
    for x in -48..96 {
        for z in -48..96 {
            store.set(VoxelCoord([x, -1, z]), Some(rock));
        }
    }
    // 62 dim lamps and two bright ones in an 8 x 8 cluster 2 m across, 2 to 4 Voxels above the
    // floor, with pillars between them that hide some lamps from parts of the floor.
    for i in 0..8 {
        for j in 0..8 {
            let x = 16 + i * 5;
            let z = 16 + j * 5;
            let y = 2 + (i + j) % 3;
            let lamp = if (i, j) == (3, 4) || (i, j) == (5, 2) {
                bright
            } else {
                dim
            };
            store.set(VoxelCoord([x, y, z]), Some(lamp));
            if (i + j) % 3 == 0 {
                for dy in 0..9 {
                    store.set(VoxelCoord([x + 2, dy, z + 2]), Some(rock));
                }
            }
        }
    }
    Scene::new(&store, None)
}

#[test]
fn a_crowded_partly_hidden_cluster_agrees_between_primary_and_the_reference() {
    let scene = crowded_lamps_scene();
    let table = night_table();
    let mut gpu = Offscreen::with_materials(Resolution::native(32, 24), &scene, &table).unwrap();
    gpu.use_legacy_light();
    gpu.set_sun(Sun::from_angles(0.0, -1.0, 0.04));
    gpu.set_flat_ambient(false);
    let camera = Camera::looking_at([2.5, 2.2, 3.2], [2.5, 0.1, 1.9]);
    let mut image = gpu.render(&camera);
    for _ in 1..12 {
        image = gpu.render(&camera);
    }
    let reference = gpu.render_reference(&camera, 8);
    let primary_mean = mean_luminance(&image);
    let reference_mean = mean_luminance(&reference);
    let primary_centre = central_luminance(&image);
    let reference_centre = central_luminance(&reference);
    eprintln!(
        "crowded cluster: primary mean {primary_mean:.4} centre {primary_centre:.4}, \
         reference mean {reference_mean:.4} centre {reference_centre:.4}"
    );
    assert!(
        reference_mean > 0.01,
        "the cluster does not light the floor"
    );
    assert!(primary_mean > 0.01, "Primary's floor is dark");
    assert!(
        (primary_mean / reference_mean - 1.0).abs() < 0.15,
        "Primary {primary_mean} against Reference {reference_mean}"
    );
    assert!(
        (primary_centre / reference_centre - 1.0).abs() < 0.25,
        "Primary centre {primary_centre} against Reference {reference_centre}"
    );
}

#[test]
fn the_tree_built_beside_the_frame_is_the_one_built_in_line() {
    // More lamps than are built in line, so the update's tree comes from the other thread.
    let table = night_table();
    let dim = material(&table, "dim light");
    let side = 72;
    assert!(side * side > render::emitters::INLINE_BOXES as i32);
    let mut store = BrickStore::new();
    for x in 0..side {
        for z in 0..side {
            store.set(VoxelCoord([x * 32, 0, z * 32]), Some(dim));
        }
    }
    let mut scene = Scene::new(&store, None);
    let mut gpu = Offscreen::with_materials(Resolution::native(16, 16), &scene, &table).unwrap();
    let before = gpu.emitters().boxes;
    gpu.set_background_emitters(true);
    let lamp = VoxelCoord([20, 0, 20]);
    store.set(lamp, Some(dim));
    let update = scene.update(&store, &[lamp.brick()]).unwrap();
    gpu.update_scene(&scene, &update).unwrap();
    gpu.wait_for_emitters();
    let fresh = Offscreen::with_materials(Resolution::native(16, 16), &scene, &table).unwrap();
    assert_eq!(gpu.emitters().boxes, before + 1);
    assert!(gpu.emitters() == fresh.emitters(), "the two builds differ");
}

#[test]
fn a_full_moon_tints_open_ground_blue_and_leaves_a_warm_lamps_pool_warm() {
    let table = MaterialTable::built_in();
    let mut store = BrickStore::new();
    for x in -500..500 {
        for z in -500..500 {
            store.set(VoxelCoord([x, -1, z]), Some(material(table, "rock")));
        }
    }
    // A warm lamp 2 m over the ground, 10 m left of the camera's aim. Positions are in Voxels.
    for x in -204..-196 {
        for y in 40..48 {
            for z in -4..4 {
                store.set(VoxelCoord([x, y, z]), Some(material(table, "warm light")));
            }
        }
    }
    let scene = Scene::new(&store, None);
    let camera = Camera::looking_at([0.0, 240.0, 10.0], [0.0, 0.0, 0.0]);
    let render = |moon_tint: f32| {
        let mut gpu = Offscreen::new(96, 54, &scene).unwrap();
        gpu.set_ground_level(0.0);
        gpu.set_stages(Stages::default());
        gpu.set_flat_ambient(false);
        gpu.set_day_sky(DaySky::at(0.0), true);
        gpu.set_moon_body(Some(
            MoonBody::new([0.0, 1.0, 0.0], 0.04, 1.0).expect("a moon"),
        ));
        gpu.set_night_look(NightLook {
            moon_tint,
            ..NightLook::default()
        });
        let mut image = gpu.render(&camera);
        for _ in 1..8 {
            image = gpu.render(&camera);
        }
        image
    };
    // The mean red and blue bytes of a patch of the picture, `column` across it.
    let patch = |image: &Image, column: u32| {
        let mut sum = [0.0f32; 3];
        for y in 24..30 {
            for x in column - 3..column + 3 {
                let i = ((y * image.width + x) * 4) as usize;
                for (c, sum) in sum.iter_mut().enumerate() {
                    *sum += f32::from(image.rgba[i + c]) / 36.0;
                }
            }
        }
        [sum[0], sum[2]]
    };
    let [plain, moonlit] = [0.0, 1.0].map(render);
    // By the lamp, at the left, lit by far more than the Moon but not clipped, and on open ground
    // far from it, at the right.
    let (pool, open) = (
        (patch(&plain, 22), patch(&moonlit, 22)),
        (patch(&plain, 92), patch(&moonlit, 92)),
    );
    eprintln!("lamp pool (red, blue) {pool:?}, open ground {open:?}");
    assert!(
        open.1[1] > 1.3 * open.1[0] && open.1[1] / open.1[0] > 1.2 * (open.0[1] / open.0[0]),
        "the Moon does not tint open ground blue: {open:?}"
    );
    assert!(
        pool.1[0] > 1.15 * pool.1[1],
        "the lamp's pool is not warm: {pool:?}"
    );
    assert!(
        (pool.1[0] - pool.0[0]).abs() < 4.0 && (pool.1[1] - pool.0[1]).abs() < 4.0,
        "the Moon's tint reaches into the lamp's pool: {pool:?}"
    );
}

/// The Moon's path on the water (#621): soft and wide under the Moon in both views, and none with a
/// new Moon. The same water is seen with the Moon ahead and with it off to the side. On a Planet
/// whose up is well off the grid's the water's Voxels are a staircase whose treads are not the
/// water's plane, and the path still lies under the Moon.
#[test]
fn the_moon_lays_a_path_on_the_water_and_a_new_moon_none() {
    for tilt in [0.0, 0.6] {
        moon_path(tilt);
    }
}

fn moon_path(tilt: f64) {
    const RADIUS: f64 = 100_000.0;
    let water = material(MaterialTable::built_in(), "water");
    let (sin, cos) = tilt.sin_cos();
    // From the level frame, up +y, to the Planet's frame at the water.
    let turned = move |[x, y, z]: [f64; 3]| [x, y * cos - z * sin, y * sin + z * cos];
    let [_, middle_y, middle_z] = turned([0.0, RADIUS, 0.0]).map(|c| c.round() as i32);
    let mut store = BrickStore::new();
    for x in -128..128 {
        for z in middle_z - 128..middle_z + 128 {
            for y in middle_y - 120..middle_y + 120 {
                let over = f64::from(y) * cos + (f64::from(z) + 0.5) * sin - RADIUS;
                if (-4.0..0.0).contains(&over) {
                    store.set(VoxelCoord([x, y, z]), Some(water));
                }
            }
        }
    }
    let scene = Scene::new(&store, None);
    let height = 0.45f32;
    // Down at the water along the mirror of a Moon straight ahead.
    let camera = {
        let down = [0.0, -f64::from(height.sin()), f64::from(height.cos())];
        let at = [0.0, RADIUS, 48.0];
        let from = [0, 1, 2].map(|a| at[a] - down[a] * 80.0);
        let mut camera = Camera::looking_at(from, at);
        camera.carry_up(turned([0.0, 1.0, 0.0]));
        camera.position = turned(from);
        camera.fov_y = 0.3;
        camera
    };
    // The mean luminance of the middle of the image and how much it varies there (the standard
    // deviation), in both views.
    let render = |bearing: f32, phase: f32| {
        let mut gpu = Offscreen::new(96, 96, &scene).unwrap();
        gpu.set_ground_level(RADIUS);
        gpu.set_stages(Stages::default());
        gpu.set_flat_ambient(false);
        gpu.set_water_tier(render::WaterTier::FLOOR);
        gpu.set_water_wind(Some([0.0; 3]));
        gpu.set_water_time(0.0);
        gpu.set_day_sky(DaySky::at(0.0), true);
        let level = [
            bearing.sin() * height.cos(),
            height.sin(),
            bearing.cos() * height.cos(),
        ];
        let towards = turned(level.map(f64::from)).map(|c| c as f32);
        gpu.set_moon_body(Some(MoonBody::new(towards, 0.0045, phase).expect("a moon")));
        let primary = gpu.render(&camera);
        let reference = gpu.render_reference(&camera, 16);
        [primary, reference].map(|image| {
            let luminance: Vec<f32> = (32..64)
                .flat_map(|y| (32..64).map(move |x| (x, y)))
                .map(|(x, y)| {
                    let at = (y * image.width + x) as usize * 4;
                    let [r, g, b] = [0, 1, 2].map(|c| image.rgba[at + c]);
                    0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b)
                })
                .collect();
            let mean = luminance.iter().sum::<f32>() / luminance.len() as f32;
            let spread = luminance.iter().map(|l| (l - mean).powi(2)).sum::<f32>();
            (mean, (spread / luminance.len() as f32).sqrt())
        })
    };
    let (ahead, aside) = (render(0.0, 1.0), render(1.6, 1.0));
    let (new_ahead, new_aside) = (render(0.0, 0.0), render(1.6, 0.0));
    for (view, name) in [(0, "Primary"), (1, "the Reference")] {
        eprintln!(
            "tilt {tilt}, {name}: ahead {:?}, aside {:?}, new Moon {:?} and {:?}",
            ahead[view], aside[view], new_ahead[view], new_aside[view]
        );
        assert!(
            ahead[view].0 > 1.5 * aside[view].0,
            "tilt {tilt}: {name} has no path under the Moon"
        );
        // Flecks on the ripples, not one even patch.
        assert!(
            ahead[view].1 > 2.0 * aside[view].1 + 4.0,
            "tilt {tilt}: {name}: the path does not vary"
        );
        assert!(
            (new_ahead[view].0 - new_aside[view].0).abs() < 0.1 * new_aside[view].0.max(2.0),
            "tilt {tilt}: {name} has a path with a new Moon"
        );
    }
}
