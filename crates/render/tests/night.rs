//! A proper night (#405): dark under the violet sky, lit by the Moon, emitters and many lights.
//! Needs a Vulkan device (lavapipe in CI).

mod common;

use brick_store::{BrickStore, Material, VoxelCoord};
use materials::MaterialTable;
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
ior = 1.0
hardness = 1.0
density = 1000.0
fluid = "none"
walk_through = false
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
fn the_nights_exposure_keeps_a_dark_night_dark_under_the_violet_sky() {
    // A flat floor under the night sky at midnight: the sky is violet and the night is dark against
    // noon, while the Moon still lights the ground.
    let mut store = BrickStore::new();
    for x in -40..40 {
        for z in -40..40 {
            store.set(
                VoxelCoord([x, -1, z]),
                Some(material(MaterialTable::built_in(), "rock")),
            );
        }
    }
    let scene = Scene::new(&store, None);
    let camera = Camera::looking_at([0.0, 22.0, 50.0], [0.0, 28.0, -40.0]);
    let render = |time: f64| {
        let mut gpu = Offscreen::new(96, 54, &scene).unwrap();
        gpu.set_ground_level(0.0);
        gpu.set_stages(Stages::default());
        gpu.set_flat_ambient(false);
        gpu.set_day_sky(render::DaySky::at(time), true);
        gpu.render(&camera)
    };
    let day = render(0.5);
    let night = render(0.0);
    let day_mean = mean_luminance(&day);
    let night_mean = mean_luminance(&night);
    eprintln!("day mean {day_mean:.3}, night mean {night_mean:.3}");
    assert!(
        night_mean < 0.35 * day_mean,
        "the night is not dark: {night_mean} against {day_mean}"
    );
    assert!(night_mean > 0.002, "the night is pitch black: {night_mean}");
    // The upper rows (the sky) lean violet: blue and red above green.
    let (mut r, mut g, mut b, mut n) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for y in 0..night.height / 5 {
        for x in 0..night.width {
            let i = ((y * night.width + x) * 4) as usize;
            r += f64::from(night.rgba[i]);
            g += f64::from(night.rgba[i + 1]);
            b += f64::from(night.rgba[i + 2]);
            n += 1.0;
        }
    }
    let (r, g, b) = (r / n, g / n, b / n);
    assert!(
        b > g * 1.15 && r > g * 1.02,
        "night sky is not violet: r {r:.1} g {g:.1} b {b:.1}"
    );
}
