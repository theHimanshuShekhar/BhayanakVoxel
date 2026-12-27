//! The art direction of the renderer (#202): the display transform (auto-exposure, bloom, the tone
//! curve) and the smooth computed normals, each switched on alone against what the view draws with
//! every stage off. Needs a Vulkan device (lavapipe in CI).
//!
//! The tone curve, the exposure and the normals have a CPU twin here and in `render::post`, which the
//! GPU is held to. The goldens are the check that the whole look is what was approved.

use brick_store::{Brick, BrickCoord, BrickStore, Material, VoxelCoord};
use materials::MaterialTable;
use render::reference::{Ray, trace};
use render::{
    Camera, DebugView, Image, Look, Offscreen, Resolution, Scene, ShadowWeight, Stages, Sun, camera,
};

const STONE: Material = Material(1);
const SIZE: u32 = 32;

/// A tilted plane (solid where `2 * y <= x`) held as bricks of one mip `level` of a store's
/// pyramid, with no finer bricks: a scene of rings then draws every hit at that level. Its top
/// faces are straight up; its slope's true normal is `(-1, 2, 0) / sqrt(5)`.
fn coarse_tilted_plane(level: usize) -> (BrickStore, Scene) {
    let mut store = BrickStore::new();
    store.build_lod(level);
    for bx in 0..8 {
        for bz in 0..8 {
            for by in -2..=4 {
                let mut brick = Brick::AIR;
                for lx in 0..8 {
                    for ly in 0..8 {
                        for lz in 0..8 {
                            let v = [bx * 8 + lx as i32, by * 8 + ly as i32, bz * 8 + lz as i32];
                            let centre = |a: i32| (a << level) + (1 << (level - 1));
                            if 2 * centre(v[1]) <= centre(v[0]) {
                                brick.set([lx, ly, lz], Some(STONE));
                            }
                        }
                    }
                }
                if !brick.is_air() {
                    store.insert_at(level, BrickCoord([bx, by, bz]), brick);
                }
            }
        }
    }
    let scale = (1u32 << level) as f64;
    let camera = [32.5 * scale, 40.5 * scale, 32.5 * scale];
    let bound = render::scene::Bound {
        centre: [0, 0, 0],
        radius: 64 << level,
    };
    let scene = Scene::rings(&store, camera, render::lod::Bands::with_d0(1024.0), bound).unwrap();
    (store, scene)
}

/// The same tilted plane drawn at two levels of a store's pyramid: every level-`upper` brick is
/// held, and all eight level-`lower` children under each are resident, so LOD bands that split a
/// `upper` brick near the camera draw its `lower` bricks and leave the far ones at `upper`.
fn two_level_tilted_plane(lower: usize, upper: usize) -> (BrickStore, Scene, Camera) {
    let mut store = BrickStore::new();
    store.build_lod(upper);
    let brick_at = |level: usize, coord: BrickCoord| {
        let mut brick = Brick::AIR;
        for lx in 0..8 {
            for ly in 0..8 {
                for lz in 0..8 {
                    let v = [
                        coord.0[0] * 8 + lx as i32,
                        coord.0[1] * 8 + ly as i32,
                        coord.0[2] * 8 + lz as i32,
                    ];
                    let centre = |a: i32| (a << level) + (1 << (level - 1));
                    if 2 * centre(v[1]) <= centre(v[0]) {
                        brick.set([lx, ly, lz], Some(STONE));
                    }
                }
            }
        }
        brick
    };
    for bx in 0..8 {
        for bz in 0..8 {
            for by in -2..=4 {
                let coord = BrickCoord([bx, by, bz]);
                let top = brick_at(upper, coord);
                if top.is_air() {
                    continue;
                }
                store.insert_at(upper, coord, top);
                for child in coord.children() {
                    let brick = brick_at(lower, child);
                    if !brick.is_air() {
                        store.insert_at(lower, child, brick);
                    }
                }
            }
        }
    }
    let camera = [128.5, 74.5, 128.5];
    let target = [128.5, 74.5 - 100.0 * 10f64.to_radians().tan(), 228.5];
    let bound = render::scene::Bound {
        centre: [0, 0, 0],
        radius: 2048,
    };
    // floor(upper) = d0 * 2^upper; at 3.75 that is 60 level-0 Voxels.
    let scene = Scene::rings(
        &store,
        camera,
        render::lod::Bands::with_d0(60.0 / f64::from(1u32 << upper)),
        bound,
    )
    .unwrap();
    let camera = Camera::looking_at(camera, target);
    (store, scene, camera)
}

/// A flat floor, Voxels y -8..=-1 (its top face is at y = 0), x and z -64..=63.
fn floor_of(material: Material) -> Scene {
    let mut store = BrickStore::new();
    for x in -64..64 {
        for z in -64..64 {
            for y in -8..0 {
                store.set(VoxelCoord([x, y, z]), Some(material));
            }
        }
    }
    Scene::new(&store, None)
}

fn overhead() -> Camera {
    Camera::looking_at([0.5, 20.0, 0.5], [0.5, 0.0, 0.5])
}

/// A floor with no colour variation, lit by the legacy light, drawn with `stages`.
fn lit_floor(stages: Stages) -> Image {
    let mut gpu = Offscreen::new(SIZE, SIZE, &floor_of(material("clear glass"))).unwrap();
    gpu.set_look(Look::LEGACY);
    // The floor must be the same light everywhere for these checks to be about the display
    // transform, and the per-sample weight (the default since #55) is noise on a floor at 1
    // sample a pixel that the denoiser, not these stages, is for.
    gpu.set_shadow_weight(ShadowWeight::CentreCosine);
    gpu.set_stages(stages);
    gpu.render(&overhead())
}

fn material(name: &str) -> Material {
    Material(MaterialTable::built_in().by_name(name).unwrap().id)
}

const OFF: Stages = Stages::NONE;

fn linear(image: &Image, x: u32, y: u32) -> [f64; 3] {
    let at = ((y * image.width + x) * 4) as usize;
    [0, 1, 2].map(|c| f64::from(render::srgb_decode(f32::from(image.rgba[at + c]) / 255.0)))
}

#[test]
fn auto_exposure_puts_a_uniform_scene_at_middle_grey() {
    let exposed = lit_floor(Stages {
        exposure: true,
        ..OFF
    });
    let plain = lit_floor(OFF);
    // The floor is the same light everywhere, so its mean log luminance is its luminance, and the
    // exposure puts that at 0.18 (the stage's range, -3 to +5 stops, holds this floor).
    let luminance = |c: [f64; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let before = luminance(linear(&plain, 16, 16));
    let after = luminance(linear(&exposed, 16, 16));
    assert!(
        (0.125..=32.0).contains(&(0.18 / before)),
        "the test floor is outside the exposure's range: {before}"
    );
    assert!(
        (after - 0.18).abs() < 0.18 * 0.03,
        "{after} is not 0.18 (it was {before})"
    );
}

#[test]
fn the_display_chain_is_lottes_the_grade_and_one_srgb_encode_as_its_cpu_twin_says() {
    // Bit 0 of the display transform: Lottes, then the Grade (noon here: no golden hour), then one
    // sRGB encode. The twin's curve takes the pixel's place for the vignette.
    let curved = lit_floor(Stages { tone: true, ..OFF });
    let plain = lit_floor(OFF);
    let at = |x: u32, y: u32| {
        let uv = (
            (x as f32 + 0.5) / SIZE as f32,
            (y as f32 + 0.5) / SIZE as f32,
        );
        let light = linear(&plain, x, y).map(|c| c as f32);
        render::post::display(light, 0.0, 1.0, uv)
    };
    for (x, y) in [(16, 16), (2, 2), (29, 5)] {
        let want = at(x, y);
        let shown = ((y * curved.width + x) * 4) as usize;
        for (c, &want) in want.iter().enumerate() {
            let got = f32::from(curved.rgba[shown + c]) / 255.0;
            assert!(
                (got - want).abs() < 0.012,
                "{x},{y} channel {c}: {got} is not {want}"
            );
        }
    }
}

#[test]
fn bloom_mixes_three_per_cent_of_the_blur_in_and_spreads_light_past_an_edge() {
    // A uniform scene blurs to itself, and the mix of a thing with itself is the thing: bloom adds
    // no light (#486: `mix(scene, bloom, 0.03)`, where it added 0.05 of the blur before).
    let bloomed = lit_floor(Stages { bloom: true, ..OFF });
    let plain = lit_floor(OFF);
    for (x, y) in [(2, 2), (16, 16), (29, 5)] {
        let (b, p) = (linear(&bloomed, x, y), linear(&plain, x, y));
        for c in 0..3 {
            assert!(
                (b[c] / p[c] - 1.0).abs() < 0.02,
                "{x},{y}: {} against {}",
                b[c],
                p[c]
            );
        }
    }

    // The horizon: bright sky above, a dark floor under it. Light spreads onto the floor near the
    // edge, and not far from it.
    let edge = |stages: Stages| {
        let mut gpu = Offscreen::new(128, 72, &floor_of(STONE)).unwrap();
        gpu.set_look(Look::LEGACY);
        gpu.set_stages(stages);
        gpu.render(&Camera::looking_at([0.5, 3.0, 0.5], [0.5, 3.0, -60.0]))
    };
    let (bloomed, plain) = (edge(Stages { bloom: true, ..OFF }), edge(OFF));
    let gain = |y: u32| linear(&bloomed, 64, y)[1] / linear(&plain, 64, y)[1];
    // The horizon is at the middle row. Just under it, and near the bottom.
    let (near, far) = (gain(40), gain(70));
    assert!(
        near > far + 0.01,
        "near the edge x{near:.3}, far from it x{far:.3}"
    );
    assert!((far - 1.0).abs() < 0.02, "far from the edge x{far:.3}");
}

#[test]
fn a_debug_view_is_not_exposed_bloomed_or_toned() {
    let mut gpu = Offscreen::new(SIZE, SIZE, &floor_of(STONE)).unwrap();
    gpu.set_debug_view(DebugView::Normals);
    let all = gpu.render(&overhead());
    gpu.set_stages(OFF);
    assert_eq!(gpu.render(&overhead()), all);
    // Straight up: (0, 1, 0) is (0.5, 1, 0.5).
    let at = ((16 * SIZE + 16) * 4) as usize;
    assert_eq!(&all.rgba[at..at + 3], [128, 255, 128]);
}

// -------------------------------------------------------------------------------------------
// Smooth normals

/// A slope of stair-steps: the ground is `x / 2` Voxels high at column x, over z 0..64. Seen from
/// above, the treads are 2 wide and every face normal is straight up.
fn staircase(material: Material) -> (BrickStore, Scene) {
    let mut store = BrickStore::new();
    for x in 0..64 {
        for z in 0..64 {
            for y in -4..=x / 2 {
                store.set(VoxelCoord([x, y, z]), Some(material));
            }
        }
    }
    let scene = Scene::new(&store, None);
    (store, scene)
}

/// What the shaders do (`smooth_normal` in `common.wgsl`) for a level 0 Voxel of a single-level
/// scene: the solid Voxels of a cube of 5 round the empty Voxel in front of the face, each weighted
/// by a Gaussian of 1.4 Voxels in its distance, pushed away from; kept to the face's side with
/// `bias` of its normal. (A coarse hit reads its window at its own level, `solid_at_drawn`.)
fn smooth_normal(store: &BrickStore, voxel: [i32; 3], face: [i32; 3], bias: f64) -> [f64; 3] {
    let front = [0, 1, 2].map(|a| voxel[a] + face[a]);
    let mut sum = [0.0f64; 3];
    for dz in -2..=2 {
        for dy in -2..=2 {
            for dx in -2..=2 {
                let at = [front[0] + dx, front[1] + dy, front[2] + dz];
                if store.get(VoxelCoord(at)).is_some() {
                    let d2 = f64::from(dx * dx + dy * dy + dz * dz);
                    let w = (-d2 / (2.0 * 1.4 * 1.4)).exp();
                    sum[0] += f64::from(dx) * w;
                    sum[1] += f64::from(dy) * w;
                    sum[2] += f64::from(dz) * w;
                }
            }
        }
    }
    let face = face.map(f64::from);
    let length = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let l = length(sum);
    if l * l < 1e-6 {
        return face;
    }
    let tilted = [0, 1, 2].map(|a| -sum[a] / l + bias * face[a]);
    let l = length(tilted);
    tilted.map(|c| c / l)
}

/// The ray that the shaders cast through the middle of `pixel` of an image `size` across.
fn pixel_ray(camera: &Camera, pixel: (u32, u32), size: u32) -> Ray {
    let ndc = |p: u32| (f64::from(p) + 0.5) / f64::from(size) * 2.0 - 1.0;
    let tan_half = (camera.fov_y / 2.0).tan();
    let (forward, right, up) = (camera.forward(), camera.right(), camera.up());
    let d = [0, 1, 2]
        .map(|a| forward[a] + right[a] * ndc(pixel.0) * tan_half - up[a] * ndc(pixel.1) * tan_half);
    let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let (cell, origin) = camera::split(camera.position);
    Ray {
        cell,
        origin,
        dir: d.map(|c| (c / l) as f32),
    }
}

/// The view's normal at `pixel`, from the debug image: `(n + 1) / 2`.
fn normal_of(image: &Image, (x, y): (u32, u32)) -> [f64; 3] {
    let at = ((y * image.width + x) * 4) as usize;
    [0, 1, 2].map(|c| f64::from(image.rgba[at + c]) / 255.0 * 2.0 - 1.0)
}

fn shading_normals(scene: &Scene, camera: &Camera, stages: Stages) -> Image {
    let mut gpu = Offscreen::new(SIZE, SIZE, scene).unwrap();
    gpu.set_stages(stages);
    gpu.set_debug_view(DebugView::ShadingNormals);
    gpu.render(camera)
}

/// Above the stairs, looking down: every face normal is straight up.
fn over_the_stairs(height: f64) -> Camera {
    Camera::looking_at([32.5, height, 32.5], [32.5, 16.0, 32.5])
}

#[test]
fn smooth_normals_follow_the_slope_the_stairs_make_and_match_the_cpu_twin() {
    let (store, scene) = staircase(STONE);
    let camera = over_the_stairs(60.0);
    let smooth = shading_normals(&scene, &camera, Stages::default());
    let mut compared = 0;
    let mut tilted = 0;
    for y in (2..SIZE - 2).step_by(3) {
        for x in (2..SIZE - 2).step_by(3) {
            let ray = pixel_ray(&camera, (x, y), SIZE);
            let Some(hit) = trace(&scene, &ray) else {
                continue;
            };
            let want = smooth_normal(&store, hit.voxel, hit.normal, 0.25);
            let got = normal_of(&smooth, (x, y));
            compared += 1;
            // 8 bits of a component, and the half floats it went through.
            if (0..3).all(|c| (got[c] - want[c]).abs() < 0.03) {
                tilted += 1;
            }
            // The slope rises with x, so the normal leans back towards -x, and never down.
            assert!(got[0] < 0.01 && got[1] > 0.0, "{got:?} at {x},{y}");
        }
    }
    assert!(compared >= 40, "{compared}");
    // A pixel near the edge of a tread can see a neighbouring Voxel on the GPU: nearly all agree.
    assert!(
        tilted * 10 >= compared * 9,
        "{tilted} of {compared} agree with the CPU twin"
    );
    // And it is a slope's normal, not the faces': the middle of a tread leans well over.
    let middle = normal_of(&smooth, (16, 16));
    assert!(middle[0] < -0.15, "{middle:?}");
}

#[test]
fn with_the_stage_off_every_hit_has_its_face_normal() {
    let (_, scene) = staircase(STONE);
    let camera = over_the_stairs(60.0);
    let off = shading_normals(
        &scene,
        &camera,
        Stages {
            smooth_normals: false,
            ..Stages::default()
        },
    );
    let mut gpu = Offscreen::new(SIZE, SIZE, &scene).unwrap();
    gpu.set_debug_view(DebugView::Normals);
    assert_eq!(off, gpu.render(&camera));
}

#[test]
fn built_materials_keep_their_hard_faces() {
    let (_, scene) = staircase(material("planks"));
    let camera = over_the_stairs(60.0);
    let smooth = shading_normals(&scene, &camera, Stages::default());
    let mut gpu = Offscreen::new(SIZE, SIZE, &scene).unwrap();
    gpu.set_debug_view(DebugView::Normals);
    assert_eq!(smooth, gpu.render(&camera));
}

#[test]
fn hits_past_thirty_metres_keep_their_smooth_normals() {
    let (_, scene) = staircase(STONE);
    let far = over_the_stairs(700.0);
    let mut gpu = Offscreen::new(SIZE, SIZE, &scene).unwrap();
    gpu.set_debug_view(DebugView::Normals);
    let faces = gpu.render(&far);
    // The smooth normal has no 30 m end: a single-level scene smooths at any distance (and a
    // coarse level's window reads its own level: `a_coarse_tilted_plane_is_smoothed_at_its_own_level`).
    assert_ne!(shading_normals(&scene, &far, Stages::default()), faces);
}

#[test]
fn the_reference_view_is_lit_with_the_smooth_normal_too() {
    // The same ground, the sun low over the slope's lee: with smooth normals the lit side is
    // brighter and the far side darker than the flat treads' faces are, so the two images differ,
    // in the accumulation as well as in what is shown.
    let (_, scene) = staircase(STONE);
    let camera = over_the_stairs(60.0);
    let mean = |stages: Stages| {
        let mut gpu = Offscreen::new(SIZE, SIZE, &scene).unwrap();
        gpu.set_stages(stages);
        gpu.set_sun(Sun::from_angles(-1.2, 0.5, 0.05));
        for _ in 0..8 {
            gpu.reference_sample(&camera);
        }
        gpu.read_accumulation()
    };
    let (smooth, faces) = (mean(Stages::default()), mean(Stages::NONE));
    assert_ne!(smooth, faces);
    // The display transform never touches the accumulation: switching only it off changes none.
    let only_display = mean(Stages {
        smooth_normals: true,
        ..Stages::NONE
    });
    assert_eq!(only_display, smooth);
}

#[test]
fn every_stage_has_a_pass_with_a_gpu_line_of_its_own() {
    let (_, scene) = staircase(STONE);
    let mut gpu = Offscreen::with_resolution(Resolution::native(SIZE, SIZE), &scene).unwrap();
    gpu.draw_upscaled(&over_the_stairs(60.0));
    for pass in [
        "normals",
        "shadows",
        "shade",
        "exposure",
        "exposure_adapt",
        "bloom_down",
        "bloom_h",
        "bloom_v",
        "tone",
    ] {
        assert!(gpu.timings().pass(pass).is_some(), "no pass {pass}");
    }
}

#[test]
fn the_exposure_follows_a_change_of_light_over_seconds_not_at_once() {
    use std::time::Duration;
    let mut gpu = Offscreen::new(SIZE, SIZE, &floor_of(material("clear glass"))).unwrap();
    gpu.set_stages(Stages {
        exposure: true,
        ..OFF
    });
    gpu.set_look(Look::LEGACY);
    // The sun at 45 degrees, so that the floor's light is inside the exposure's range.
    gpu.set_sun(Sun::new([0.0, 1.0, 1.0], 0.02).unwrap());
    let luminance = |image: &Image| {
        let c = linear(image, 16, 16);
        0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
    };
    // The first frame sets the exposure at once: middle grey.
    gpu.draw_frame(&overhead(), false, Duration::ZERO);
    let first = luminance(&gpu.shown());
    assert!((first - 0.18).abs() < 0.01, "{first}");
    // The sun goes down: the light drops to a fifth or so (the ambient 0.25 against 1.35). A sixtieth of a second on, the eye has barely moved:
    // the picture is dark, as it would be.
    gpu.set_sun(Sun::new([0.0, -1.0, 0.0], 0.02).unwrap());
    gpu.draw_frame(&overhead(), false, Duration::from_millis(17));
    let dark = luminance(&gpu.shown());
    assert!(dark < 0.18 * 0.5, "{dark}: the exposure moved at once");
    // It settles over some seconds (a frame is a second here: the longest step counted), towards
    // middle grey again, and goes no further than the exposure's range allows.
    let mut last = dark;
    for second in 1..=30 {
        gpu.draw_frame(&overhead(), false, Duration::from_secs(second));
        let now = luminance(&gpu.shown());
        assert!(now >= last - 1e-4, "second {second}: {now} after {last}");
        last = now;
    }
    assert!((last - 0.18).abs() < 0.01, "{last}");
}

/// The linear luminance of the middle pixel of an image.
fn middle_luminance(image: &Image) -> f64 {
    let c = linear(image, image.width / 2, image.height / 2);
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// The floor with the exposure alone on, under the legacy light with the sun at `direction`.
fn exposure_only(sun: [f32; 3]) -> Offscreen {
    let mut gpu = Offscreen::new(SIZE, SIZE, &floor_of(material("clear glass"))).unwrap();
    gpu.set_stages(Stages {
        exposure: true,
        ..OFF
    });
    gpu.set_look(Look::LEGACY);
    gpu.set_sun(Sun::new(sun, 0.02).unwrap());
    gpu
}

// Low enough that the floor is under 1 (the 8-bit image clips at 1).
const BRIGHT_SUN: [f32; 3] = [0.0, 1.0, 3.0];
const NO_SUN: [f32; 3] = [0.0, -1.0, 0.0];

#[test]
fn the_exposure_moves_one_minus_e_to_the_minus_dt_over_tau_of_the_way_in_stops() {
    use std::time::Duration;
    // What the floor is under each sun with nothing adapting: the exposure's range holds both, and
    // the exposure that settles a scene is 0.18 over its luminance.
    let settled = |sun| {
        let mut gpu = exposure_only(sun);
        gpu.set_stages(OFF);
        let image = gpu.render(&overhead());
        let mut logs = 0.0;
        for y in 0..image.height {
            for x in 0..image.width {
                let c = linear(&image, x, y);
                logs += (0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2])
                    .max(1e-4)
                    .ln();
            }
        }
        (0.18 / (logs / f64::from(image.width * image.height)).exp()).log2() as f32
    };
    let (from, to) = (settled(BRIGHT_SUN), settled(NO_SUN));
    assert!(
        (-3.0..=5.0).contains(&from) && (-3.0..=5.0).contains(&to),
        "{from} {to}"
    );

    let mut gpu = exposure_only(BRIGHT_SUN);
    gpu.draw_frame(&overhead(), false, Duration::ZERO);
    let first = gpu.exposure_stops(false).unwrap();
    assert!(
        (first - from).abs() < 0.02,
        "the first frame sets it at once: {first} for {from}"
    );
    gpu.set_sun(Sun::new(NO_SUN, 0.02).unwrap());
    // One second on (dt = 1 s, tau = 2.5 s): the exposure has moved 1 - e^(-0.4) = 33 % of the way
    // from where it was to where the dark scene settles it, measured in stops.
    gpu.draw_frame(&overhead(), false, Duration::from_secs(1));
    let stops = gpu.exposure_stops(false).unwrap();
    let moved = f64::from((stops - first) / (to - first));
    let expected = 1.0 - (-1.0f64 / 2.5).exp();
    assert!(
        (moved - expected).abs() < 0.02,
        "moved {moved} of the way, expected {expected}"
    );
}

#[test]
fn render_sets_the_exposure_exactly_to_the_frame_it_shows() {
    // `render` is a function of the frame alone: nothing carries over from the frame before,
    // the exposure included. Rate 1 has to set it exactly (not through old + (target - old),
    // whose rounding can differ by an ulp from a fresh frame's).
    let mut gpu = exposure_only(BRIGHT_SUN);
    gpu.render(&overhead());
    for sun in [NO_SUN, [0.0, 1.0, 1.0], BRIGHT_SUN, NO_SUN] {
        gpu.set_sun(Sun::new(sun, 0.02).unwrap());
        gpu.render(&overhead());
        let after = gpu.exposure_stops(false).unwrap();
        let mut fresh = exposure_only(sun);
        fresh.render(&overhead());
        let target = fresh.exposure_stops(false).unwrap();
        assert_eq!(after, target, "sun {sun:?}");
    }
}

#[test]
fn primary_keeps_its_own_exposure_through_a_still_view_of_the_reference() {
    use std::time::Duration;
    let mut gpu = exposure_only(BRIGHT_SUN);
    gpu.draw_frame(&overhead(), false, Duration::ZERO);
    let before = middle_luminance(&gpu.shown());
    assert!((before - 0.18).abs() < 0.01, "{before}");
    // The Reference view is looking at a dark scene (the sun gone), and meters it: far brighter
    // exposure than the bright floor's.
    gpu.set_sun(Sun::new(NO_SUN, 0.02).unwrap());
    gpu.reference_batch(&overhead(), 4);
    let reference = middle_luminance(&gpu.render_reference(&overhead(), 0));
    assert!(
        reference > 0.1,
        "the Reference view meters its own scene: {reference}"
    );
    // The camera moves on and the light is back: Primary's first frame starts from its own last
    // exposure, so the bright floor is what it was, not the dark scene's exposure on a bright floor.
    gpu.set_sun(Sun::new(BRIGHT_SUN, 0.02).unwrap());
    gpu.draw_frame(&overhead(), false, Duration::from_millis(17));
    let after = middle_luminance(&gpu.shown());
    assert!((after - before).abs() < 0.01, "{after} after {before}");
}

/// A courtyard, 10 Voxels square and 14 deep, in a floor: light reaches its floor by the sky and
/// the walls' bounces, so a few samples of it are mostly dark noise.
fn courtyard() -> Scene {
    let mut store = BrickStore::new();
    for x in -40..40 {
        for z in -40..40 {
            let inside = (-5..5).contains(&x) && (-5..5).contains(&z);
            let top = if inside { -14 } else { 0 };
            for y in -30..top {
                store.set(VoxelCoord([x, y, z]), Some(STONE));
            }
        }
    }
    Scene::new(&store, None)
}

#[test]
fn the_reference_view_looks_as_bright_at_four_samples_as_at_sixty_four() {
    // Looking into the courtyard: four samples' mean is mostly dark pixels, and a meter that
    // read each of them would push the exposure up. The Reference view meters the mean's 4 x 4 boxes
    // and holds the exposure from REFERENCE_METERED_UP_TO samples, so the brightness the view
    // converges at is the one it starts at, to within the noise.
    let scene = courtyard();
    let camera = Camera::looking_at([0.5, 12.0, 0.5], [0.5, -14.0, 0.5]);
    let mut gpu = Offscreen::new(SIZE * 2, SIZE * 2, &scene).unwrap();
    gpu.set_stages(Stages {
        exposure: true,
        ..OFF
    });
    gpu.set_sun(Sun::from_angles(0.3, 0.9, 0.3));
    let stops = |gpu: &mut Offscreen, taken| {
        gpu.reference_batch(&camera, taken);
        gpu.exposure_stops(true).unwrap()
    };
    let one = stops(&mut gpu, 4);
    let sixty_four = stops(&mut gpu, 60);
    take(&mut gpu, &camera, render::post::REFERENCE_METERED_UP_TO);
    let held = stops(&mut gpu, 0);
    let later = stops(&mut gpu, 192);
    eprintln!("exposure at 4: {one}, 64: {sixty_four}, held: {held}, later: {later} stops");
    // Within 0.04 stops (3 % in brightness). Metered on pixels, not boxes, the same views differ by
    // 0.065 on lavapipe: the bound is between the two.
    assert!(
        (one - sixty_four).abs() < 0.04,
        "{one} stops at 4 samples, {sixty_four} at 64"
    );
    // Held: more samples make the noise fall and do not move the brightness.
    assert_eq!(later, held, "the exposure is held");
    assert!(
        (held - sixty_four).abs() < 0.04,
        "{sixty_four} stops at 64 samples, held at {held}"
    );
}

/// Takes samples of the Reference view of `camera` until it has `samples`, in as many dispatches
/// as that is.
fn take(gpu: &mut Offscreen, camera: &Camera, samples: u32) {
    while gpu.reference_samples() < samples {
        gpu.reference_batch(camera, samples - gpu.reference_samples());
    }
}

#[test]
fn the_reference_view_meters_a_dim_view_on_enough_samples_to_see_it() {
    // A closed rock room that one window lights: at 16 samples most of its pixels have not yet
    // found the window and read as black, so a meter that held there opened far too wide (#490).
    let rock = material("rock");
    let mut store = BrickStore::new();
    for x in -16..176 {
        for y in -16..76 {
            for z in -16..176 {
                let inside = (0..160).contains(&x) && (0..60).contains(&y) && (0..160).contains(&z);
                let window =
                    (-16..0).contains(&x) && (30..46).contains(&y) && (100..116).contains(&z);
                if !inside && !window {
                    store.set(VoxelCoord([x, y, z]), Some(rock));
                }
            }
        }
    }
    let scene = Scene::new(&store, None);
    let camera = Camera::looking_at([20.0, 32.0, 20.0], [110.0, 20.0, 110.0]);
    let room = || {
        let mut gpu = Offscreen::new(SIZE, SIZE, &scene).unwrap();
        gpu.set_stages(Stages {
            exposure: true,
            ..OFF
        });
        gpu.set_sun(Sun::new([0.5, 0.866, 0.0], 0.03).unwrap());
        gpu
    };
    let mut gpu = room();
    take(&mut gpu, &camera, 16);
    let early = gpu.exposure_stops(true).unwrap();
    take(&mut gpu, &camera, render::post::REFERENCE_METERED_UP_TO);
    let held = gpu.exposure_stops(true).unwrap();
    // What a much longer mean meters: a debug view takes its samples without metering them, and
    // the lit image is then metered afresh.
    let mut long = room();
    long.set_debug_view(DebugView::Normals);
    take(&mut long, &camera, 8192);
    long.set_debug_view(DebugView::Lit);
    long.reference_batch(&camera, 1);
    assert!(long.reference_samples() > 8192);
    let truth = long.exposure_stops(true).unwrap();
    eprintln!("the dim room: {early} stops at 16 samples, held at {held}, a long mean {truth}");
    assert!(
        (held - truth).abs() < 0.1,
        "held at {held} stops, and a long mean of the room meters {truth}"
    );
}

#[test]
fn a_coarse_tilted_plane_is_smoothed_at_its_own_level() {
    let true_normal = [-1.0 / 5f64.sqrt(), 2.0 / 5f64.sqrt(), 0.0];
    for level in 3..=8 {
        let (_, scene) = coarse_tilted_plane(level);
        let scale = (1u32 << level) as f64;
        let camera = Camera::looking_at(
            [32.5 * scale, 40.5 * scale, 32.5 * scale],
            [36.5 * scale, 18.5 * scale, 32.5 * scale],
        );
        let image = shading_normals(&scene, &camera, Stages::default());
        let mut angles = Vec::new();
        for y in 2..SIZE - 2 {
            for x in 2..SIZE - 2 {
                let ray = pixel_ray(&camera, (x, y), SIZE);
                let Some(hit) = trace(&scene, &ray) else {
                    continue;
                };
                assert_eq!(hit.level, level as u32, "level {level} at {x},{y}");
                if hit.normal != [0, 1, 0] {
                    continue;
                }
                let got = normal_of(&image, (x, y));
                let dot = (0..3).map(|c| got[c] * true_normal[c]).sum::<f64>();
                let angle = dot.clamp(-1.0, 1.0).acos().to_degrees();
                angles.push(angle);
            }
        }
        assert!(angles.len() > 100, "level {level}: {} values", angles.len());
        let mean = angles.iter().sum::<f64>() / angles.len() as f64;
        let max = angles.iter().cloned().fold(0.0, f64::max);
        eprintln!("level {level}: mean {mean:.1} deg, max {max:.1} deg");
        assert!(mean < 9.0, "level {level}: mean {mean:.1} deg");
        assert!(max < 10.0, "level {level}: max {max:.1} deg");
    }
}

#[test]
fn a_border_between_drawn_levels_does_not_read_the_other_level_as_air() {
    let (_, scene, camera) = two_level_tilted_plane(3, 4);
    let image = shading_normals(&scene, &camera, Stages::default());
    let true_normal = [-1.0 / 5f64.sqrt(), 2.0 / 5f64.sqrt(), 0.0];
    let (mut seen, mut compared, mut worst) = ([0usize; 2], 0, 0.0f64);
    let mut sums = [0.0f64; 2];
    for y in 2..SIZE - 2 {
        for x in 2..SIZE - 2 {
            let ray = pixel_ray(&camera, (x, y), SIZE);
            let Some(hit) = trace(&scene, &ray) else {
                continue;
            };
            let i = match hit.level {
                3 => 0,
                4 => 1,
                other => panic!("level {other} at {x},{y}"),
            };
            seen[i] += 1;
            if hit.normal != [0, 1, 0] {
                continue;
            }
            let got = normal_of(&image, (x, y));
            let dot = (0..3).map(|c| got[c] * true_normal[c]).sum::<f64>();
            let angle = dot.clamp(-1.0, 1.0).acos().to_degrees();
            sums[i] += angle;
            worst = worst.max(angle);
            compared += 1;
            assert!(
                angle <= 12.0,
                "({x}, {y}) level {}: {angle:.1} deg from the slope's normal (worst bound 12) ({got:?})",
                hit.level
            );
        }
    }
    eprintln!(
        "levels 3/4: {} / {} hits, {compared} top faces, worst {worst:.1} deg, mean {:.1} / {:.1}",
        seen[0],
        seen[1],
        sums[0] / seen[0].max(1) as f64,
        sums[1] / seen[1].max(1) as f64
    );
    assert!(seen[0] > 20 && seen[1] > 20, "both levels: {seen:?}");
    assert!(compared > 100, "{compared}");
    let mean = sums.iter().sum::<f64>() / compared as f64;
    assert!(
        mean < 10.0,
        "the smooth norms are close to the slope: {mean:.1}"
    );
}

/// A flat ground, Voxels y -4..=-1 (its top face is at y = 0), x and z -120..120, as rings: the
/// bands' `d0` of 40 puts level 0's end at 80 Voxels, so the view crosses from level 0 into the
/// next level.
fn ringed_ground() -> Scene {
    let mut store = BrickStore::new();
    for x in -120..120 {
        for z in -120..120 {
            for y in -4..0 {
                store.set(VoxelCoord([x, y, z]), Some(STONE));
            }
        }
    }
    store.build_lod(4);
    let bound = render::scene::Bound {
        centre: [0, 0, 0],
        radius: 400,
    };
    Scene::rings(
        &store,
        [0.5, 20.0, 0.5],
        render::lod::Bands::with_d0(40.0),
        bound,
    )
    .unwrap()
}

#[test]
fn flat_ground_stays_flat_across_every_drawn_level_border() {
    // Level 0 ends at 80 Voxels (a brick is certain to be its own up to 0.95 of that). Smoothed at
    // the seam, a window of level 0 would hold the next level's bricks, which level 0 does not
    // list, as air, and the flat ground's normal would tilt along the ring where they begin. On
    // flat ground every normal is straight up, at every distance.
    let scene = ringed_ground();
    let camera = Camera::looking_at([0.5, 20.0, 0.5], [60.5, 8.0, 0.5]);
    let image = shading_normals(&scene, &camera, Stages::default());
    let mut ground = 0;
    for y in 0..image.height {
        for x in 0..image.width {
            let n = normal_of(&image, (x, y));
            if n[1] > 0.0 {
                ground += 1;
                assert!(n[1] > 0.98, "({x}, {y}): the normal {n:?} is tilted");
            }
        }
    }
    assert!(
        ground > SIZE * SIZE / 4,
        "the ground fills the view: {ground}"
    );
}

/// A flat ground drawn at level 3 beneath one top-level brick, next to a whole level-5 brick that
/// has no children (a soft miss, as the fill and the horizon cap leave them): a level-3 hit lies
/// within two Voxels of a level-5 brick, two levels coarser.
fn flat_ground_next_to_a_two_level_coarser_brick() -> (Scene, Camera) {
    let mut store = BrickStore::new();
    store.build_lod(5);
    // A flat ground across a grid of top-level bricks, with only the brick under the camera
    // refined to level 3; the others have no children, so the selection leaves them whole even
    // where their distance would split them.
    for bx in 0..=2 {
        for bz in -1..=3 {
            let coord = BrickCoord([bx, -1, bz]);
            store.insert_at(5, coord, Brick::solid(STONE));
            if (bx, bz) == (0, 0) {
                for child4 in coord.children() {
                    store.insert_at(4, child4, Brick::solid(STONE));
                    for child3 in child4.children() {
                        store.insert_at(3, child3, Brick::solid(STONE));
                    }
                }
            }
        }
    }
    let camera = [200.5, 12.5, 128.5];
    let bound = render::scene::Bound {
        centre: [0, 0, 0],
        radius: 2048,
    };
    let scene = Scene::rings(&store, camera, render::lod::Bands::with_d0(1.0), bound).unwrap();
    let camera = Camera::looking_at(camera, [300.5, 0.0, 128.5]);
    (scene, camera)
}

#[test]
fn a_hit_next_to_a_two_level_coarser_brick_is_not_read_as_air() {
    let (scene, camera) = flat_ground_next_to_a_two_level_coarser_brick();
    let image = shading_normals(&scene, &camera, Stages::default());
    let (mut seen, mut ground) = ([0usize; 2], 0);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let ray = pixel_ray(&camera, (x, y), SIZE);
            let Some(hit) = trace(&scene, &ray) else {
                continue;
            };
            match hit.level {
                3 => seen[0] += 1,
                5 => seen[1] += 1,
                4 => {}
                other => panic!("level {other} at {x},{y}"),
            }
            if hit.normal != [0, 1, 0] {
                continue;
            }
            ground += 1;
            let n = normal_of(&image, (x, y));
            assert!(
                n[1] > 0.98,
                "({x}, {y}) level {}: the normal {n:?} is tilted",
                hit.level
            );
        }
    }
    assert!(seen[0] > 20 && seen[1] > 20, "levels 3 and 5: {seen:?}");
    assert!(ground > 100, "{ground}");
}

#[test]
fn the_primary_normals_pass_reads_the_level_word_and_matches_the_reference_on_a_coarse_plane() {
    let level = 5;
    let (_, scene) = coarse_tilted_plane(level);
    let scale = (1u32 << level) as f64;
    let camera = Camera::looking_at(
        [32.5 * scale, 40.5 * scale, 32.5 * scale],
        [36.5 * scale, 18.5 * scale, 32.5 * scale],
    );
    let mut gpu = Offscreen::new(SIZE, SIZE, &scene).unwrap();
    gpu.set_stages(Stages::default());
    gpu.render(&camera);
    let primary = gpu.read_shading_normals();
    gpu.set_debug_view(DebugView::ShadingNormals);
    let reference = gpu.render_reference(&camera, 1);
    let true_normal = [-1.0 / 5f64.sqrt(), 2.0 / 5f64.sqrt(), 0.0];
    let (mut compared, mut worst) = (0, 0.0f64);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let ray = pixel_ray(&camera, (x, y), SIZE);
            let Some(hit) = trace(&scene, &ray) else {
                assert!(primary[(y * SIZE + x) as usize][3] < 0.5, "sky at {x},{y}");
                continue;
            };
            let got = primary[(y * SIZE + x) as usize];
            assert!(got[3] > 0.5, "no normal pass hit at {x},{y}");
            let want = normal_of(&reference, (x, y));
            for c in 0..3 {
                assert!(
                    (f64::from(got[c]) - want[c]).abs() < 0.03,
                    "({x},{y}): primary normal {got:?} is not the reference's {want:?}"
                );
            }
            if hit.normal == [0, 1, 0] {
                let dot = (0..3)
                    .map(|c| f64::from(got[c]) * true_normal[c])
                    .sum::<f64>();
                let angle = dot.clamp(-1.0, 1.0).acos().to_degrees();
                worst = worst.max(angle);
                compared += 1;
            }
        }
    }
    assert!(compared > 100, "{compared}");
    assert!(
        worst < 10.0,
        "the level word reached the normals pass: {worst:.1} deg"
    );
}

/// `image` (RGB, `width` wide) blurred along `axis` by a Gaussian of `sigma` pixels, its edge
/// repeated beyond it: what the prototype's CPU blur did, at full resolution.
fn gaussian(
    image: &[[f32; 3]],
    (width, height): (usize, usize),
    vertical: bool,
    sigma: f32,
) -> Vec<[f32; 3]> {
    let radius = (sigma * 3.0).ceil() as i32;
    let weights: Vec<f32> = (-radius..=radius)
        .map(|i| (-((i * i) as f32) / (2.0 * sigma * sigma)).exp())
        .collect();
    let total: f32 = weights.iter().sum();
    let mut out = vec![[0.0; 3]; image.len()];
    for y in 0..height {
        for x in 0..width {
            let mut sum = [0.0f32; 3];
            for (k, w) in weights.iter().enumerate() {
                let i = k as i32 - radius;
                let (sx, sy) = if vertical {
                    (x, (y as i32 + i).clamp(0, height as i32 - 1) as usize)
                } else {
                    ((x as i32 + i).clamp(0, width as i32 - 1) as usize, y)
                };
                for c in 0..3 {
                    sum[c] += image[sy * width + sx][c] * w;
                }
            }
            out[y * width + x] = sum.map(|v| v / total);
        }
    }
    out
}

/// The bloom of the prototype, at full resolution: the mean of three Gaussians of
/// `[2.5, 7, 18] * scale` pixels.
fn full_resolution_bloom(image: &[[f32; 3]], size: (usize, usize), scale: f32) -> Vec<[f32; 3]> {
    let blurs: Vec<_> = [2.5, 7.0, 18.0]
        .map(|s| {
            gaussian(
                &gaussian(image, size, false, s * scale),
                size,
                true,
                s * scale,
            )
        })
        .into();
    (0..image.len())
        .map(|i| std::array::from_fn(|c| (blurs[0][i][c] + blurs[1][i][c] + blurs[2][i][c]) / 3.0))
        .collect()
}

/// The GPU's quarter-size bloom, read at full-resolution pixel `(x, y)` as the `tone` pass does:
/// bilinear, at the pixel's centre.
fn bloom_at(
    bloom: &(u32, u32, Vec<[f32; 3]>),
    full: (usize, usize),
    x: usize,
    y: usize,
) -> [f32; 3] {
    let (w, h, pixels) = (bloom.0 as usize, bloom.1 as usize, &bloom.2);
    let u = (x as f32 + 0.5) / full.0 as f32 * w as f32 - 0.5;
    let v = (y as f32 + 0.5) / full.1 as f32 * h as f32 - 0.5;
    let (x0, y0) = (u.floor(), v.floor());
    let (fx, fy) = (u - x0, v - y0);
    let at = |i: f32, j: f32| {
        pixels[(j.clamp(0.0, h as f32 - 1.0) as usize) * w + i.clamp(0.0, w as f32 - 1.0) as usize]
    };
    std::array::from_fn(|c| {
        let top = at(x0, y0)[c] * (1.0 - fx) + at(x0 + 1.0, y0)[c] * fx;
        let bottom = at(x0, y0 + 1.0)[c] * (1.0 - fx) + at(x0 + 1.0, y0 + 1.0)[c] * fx;
        top * (1.0 - fy) + bottom * fy
    })
}

#[test]
fn the_bloom_of_a_bright_pixel_is_the_prototypes_blur_at_its_sigmas_within_the_quarter_size_error()
{
    // One Voxel of the molten core in a black sky, seen from 91 Voxels away, so that it is about a
    // pixel: the image is black everywhere but there, and what the GPU's bloom is, is the blur of
    // that pixel. (A lamp gives 0.17 U since #490, under the 1 U this needs.)
    let (width, height) = (640usize, 360usize);
    let mut store = BrickStore::new();
    store.set(VoxelCoord([0, 0, 0]), Some(material("molten core")));
    let scene = Scene::new(&store, None);
    let mut gpu = Offscreen::new(width as u32, height as u32, &scene).unwrap();
    gpu.set_stages(Stages { bloom: true, ..OFF });
    gpu.set_look(Look {
        sun: [0.0; 3],
        zenith: [0.0; 3],
        horizon: [0.0; 3],
        ..Look::LEGACY
    });
    gpu.render(&Camera::looking_at([0.5, 91.0, 0.5], [0.5, 0.0, 0.5]));
    let ((_, _, hdr), bloom) = gpu.read_hdr_and_bloom();
    let size = (width, height);
    let truth = full_resolution_bloom(&hdr, size, width as f32 / 640.0);
    // Over the lamp and out to 80 pixels from it, along the row it is in.
    let lamp = (0..hdr.len())
        .max_by(|&a, &b| hdr[a][1].total_cmp(&hdr[b][1]))
        .unwrap();
    let (lx, ly) = (lamp % width, lamp / width);
    let peak = truth[lamp][1];
    assert!(
        hdr[lamp][1] > 1.0 && hdr[lamp + 40][1] == 0.0,
        "one lamp in the dark"
    );
    // How far the GPU's bloom along the lamp's row, from 10 pixels out (the tail, which the
    // widest blurs make) to 60, is from a full-resolution blur at `scale` times the decided
    // sigmas, as a share of the light in that tail. The narrowest blur (2.5 pixels here) is under
    // a texel at a quarter of the size and is read bilinearly, so over the lamp itself the bloom is
    // about half its true value, and at 6 to 8 pixels out a quarter high; that is the accepted
    // departure of the quarter-size bloom, and the tail is where the sigmas are told.
    let tail = |scale: f32| {
        let blur = full_resolution_bloom(&hdr, size, width as f32 / 640.0 * scale);
        let (mut difference, mut light) = (0.0f32, 0.0f32);
        for dx in 10..=60usize {
            let at = ly * width + lx + dx;
            difference += (bloom_at(&bloom, size, lx + dx, ly)[1] - blur[at][1]).abs();
            light += truth[at][1];
        }
        difference / light
    };
    let (decided, narrower, wider) = (tail(1.0), tail(0.8), tail(1.25));
    eprintln!(
        "tail error: decided {decided:.3}, 20 % narrower {narrower:.3}, 25 % wider {wider:.3}"
    );
    assert!(decided < 0.06, "{decided}");
    assert!(
        narrower > 2.0 * decided && wider > 2.0 * decided,
        "the sigmas are told: {narrower} and {wider} against {decided}"
    );
    // Over the lamp the quarter-size bloom is about half the true one (0.5 of the peak on
    // lavapipe); it is bounded, and it is 0.05 of that which is added.
    let core = (bloom_at(&bloom, size, lx, ly)[1] - peak).abs() / peak;
    assert!(core < 0.6, "{core}");
    // The light that it carries: the bloom's total (a texel is 16 pixels) is the truth's, to 2 %.
    let gpu_total: f32 = bloom.2.iter().map(|p| p[1]).sum::<f32>() * 16.0;
    let true_total: f32 = truth.iter().map(|p| p[1]).sum();
    assert!(
        (gpu_total / true_total - 1.0).abs() < 0.02,
        "{gpu_total} against {true_total}"
    );
}

#[test]
fn the_reference_view_meters_afresh_after_a_debug_view_instead_of_holding_a_stale_exposure() {
    // A bright view is metered; a debug view is shown (the exposure passes are skipped); the view
    // changes, and more samples pass than the REFERENCE_METERED_UP_TO after which the exposure is
    // held; back on the lit image the Reference view must have metered the new view, not hold the
    // old one.
    let scene = floor_of(material("clear glass"));
    let mut gpu = Offscreen::new(SIZE, SIZE, &scene).unwrap();
    gpu.set_stages(Stages {
        exposure: true,
        ..OFF
    });
    gpu.set_look(Look::LEGACY);
    gpu.set_sun(Sun::new(BRIGHT_SUN, 0.02).unwrap());
    gpu.reference_batch(&overhead(), 4);
    let bright = gpu.exposure_stops(true).unwrap();
    gpu.set_debug_view(DebugView::Normals);
    gpu.reference_batch(&overhead(), 1);
    // The view changes (the sun goes down) and takes its samples under the debug view.
    gpu.set_sun(Sun::new(NO_SUN, 0.02).unwrap());
    take(
        &mut gpu,
        &overhead(),
        render::post::REFERENCE_METERED_UP_TO + 4,
    );
    gpu.set_debug_view(DebugView::Lit);
    gpu.reference_batch(&overhead(), 1);
    let metered = gpu.exposure_stops(true).unwrap();
    // What a fresh Reference view meters of the dark scene, with the stage on from the start.
    let mut fresh = Offscreen::new(SIZE, SIZE, &scene).unwrap();
    fresh.set_stages(Stages {
        exposure: true,
        ..OFF
    });
    fresh.set_look(Look::LEGACY);
    fresh.set_sun(Sun::new(NO_SUN, 0.02).unwrap());
    fresh.reference_batch(&overhead(), 21);
    let truth = fresh.exposure_stops(true).unwrap();
    assert!(
        (metered - truth).abs() < 0.05,
        "held {metered}, the view meters {truth} (was {bright})"
    );
    assert!(
        (metered - bright).abs() > 0.3,
        "the scene changed enough to tell"
    );
}

/// The floor under hero light B with its sun's radiance as `sun`, shown through the display
/// transform with the exposure off: the pixel at the middle of the image, and the linear light that
/// it was shown from (read from the lit image before the transform).
fn floor_through_the_display(sun: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let mut gpu = Offscreen::new(SIZE, SIZE, &floor_of(material("grassy soil"))).unwrap();
    // Hero light B's gradient with this sun (the atmosphere would make the sun's light itself).
    gpu.set_look(Look {
        sun,
        ..Look::HERO_B_GRADIENT
    });
    gpu.set_sun(Sun::new([0.3, 0.8, 0.5], 0.12).unwrap());
    gpu.set_stages(Stages { tone: true, ..OFF });
    let image = gpu.render(&overhead());
    let at = ((16 * image.width + 16) * 4) as usize;
    let shown = [0, 1, 2].map(|c| f32::from(image.rgba[at + c]) / 255.0);
    let ((width, _, light), _) = gpu.read_hdr_and_bloom();
    (shown, light[(16 * width + 16) as usize])
}

#[test]
fn the_tone_curve_shows_the_light_the_way_its_cpu_twin_says_from_the_toe_to_the_shoulder() {
    // A dim sun, and one so bright that the floor's light is far past 1, where the curve rolls off.
    let mut brightest = 0.0f32;
    let at = (16.5 / SIZE as f32, 16.5 / SIZE as f32);
    // The bright sun allows for grassy soil's halfway albedo (#486): 0.13 red, so it takes 100.
    for sun in [[0.5, 0.3, 0.1], [100.0, 33.0, 13.0]] {
        let (got, light) = floor_through_the_display(sun);
        brightest = brightest.max(light[0]);
        let want = render::post::display(light, 0.0, 1.0, at);
        for c in 0..3 {
            assert!(
                (got[c] - want[c]).abs() < 0.012,
                "channel {c}: {} is not {} (light {light:?})",
                got[c],
                want[c]
            );
        }
    }
    assert!(
        brightest > 8.0,
        "the bright case reaches the shoulder: {brightest}"
    );
}

#[test]
fn without_the_face_bias_the_smooth_normal_is_the_smooth_one_alone_and_the_image_starts_over() {
    let (store, scene) = staircase(STONE);
    let camera = over_the_stairs(60.0);
    let stages = Stages {
        normal_bias: render::NormalBias::None,
        ..Stages::default()
    };
    let unbiased = shading_normals(&scene, &camera, stages);
    let biased = shading_normals(&scene, &camera, Stages::default());
    let mut compared = 0;
    let mut agree = 0;
    for y in (2..SIZE - 2).step_by(3) {
        for x in (2..SIZE - 2).step_by(3) {
            let ray = pixel_ray(&camera, (x, y), SIZE);
            let Some(hit) = trace(&scene, &ray) else {
                continue;
            };
            let want = smooth_normal(&store, hit.voxel, hit.normal, 0.0);
            let got = normal_of(&unbiased, (x, y));
            compared += 1;
            if (0..3).all(|c| (got[c] - want[c]).abs() < 0.03) {
                agree += 1;
            }
        }
    }
    assert!(compared >= 40, "{compared}");
    assert!(
        agree * 10 >= compared * 9,
        "{agree} of {compared} agree with the CPU twin"
    );
    // Without the bias the normal leans further over the slope than with it.
    let (a, b) = (normal_of(&unbiased, (16, 16)), normal_of(&biased, (16, 16)));
    assert!(a[0] < b[0] - 0.05, "{a:?} against {b:?}");

    // The bias is part of what is lit: the Reference image starts over when it changes (and does
    // not when only the display transform does).
    let mut gpu = Offscreen::new(SIZE, SIZE, &scene).unwrap();
    let camera = over_the_stairs(60.0);
    gpu.reference_batch(&camera, 4);
    assert_eq!(gpu.reference_samples(), 4);
    gpu.set_stages(Stages {
        tone: false,
        ..Stages::default()
    });
    assert_eq!(gpu.reference_samples(), 4);
    gpu.set_stages(stages);
    assert_eq!(gpu.reference_samples(), 0);
}

#[test]
fn the_reference_mean_can_be_shown_again_without_the_tone_curve_without_taking_a_sample() {
    let mut gpu = Offscreen::new(SIZE, SIZE, &floor_of(material("grassy soil"))).unwrap();
    let camera = overhead();
    let first = gpu.render_reference(&camera, 4);
    gpu.set_stages(Stages {
        tone: false,
        ..Stages::default()
    });
    let plain = gpu.reshow_reference().unwrap();
    assert_eq!(gpu.reference_samples(), 4);
    assert_ne!(first.rgba, plain.rgba);
    gpu.set_stages(Stages::default());
    let again = gpu.reshow_reference().unwrap();
    assert_eq!(
        first.rgba, again.rgba,
        "the same mean, curve and exposure give the same image"
    );
    // After a restart there is no mean to show: not the old one.
    gpu.set_stages(Stages {
        normal_bias: render::NormalBias::None,
        ..Stages::default()
    });
    assert_eq!(gpu.reference_samples(), 0);
    assert!(gpu.reshow_reference().is_none());
}
