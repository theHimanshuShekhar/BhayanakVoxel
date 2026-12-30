//! The temporal upscaler on a hand-made scene, where what it must do can be worked out: the sizes
//! of the images are independent, the G-buffer holds the first hit, a still camera converges to a
//! sharp image, a moving one is not smeared, and the history length view tells the two apart.
//! Needs a Vulkan device (lavapipe in CI). The goldens of the same two behaviours on the test
//! Planet are in `golden.rs`.

use brick_store::{BrickStore, Material, VoxelCoord};
use render::{Camera, DebugView, Image, Offscreen, Resolution, Scene, SceneUpdate};

const STONE: Material = Material(1);
/// Rock in `materials.toml`.
const STONE_ALBEDO: [f64; 3] = [0.315, 0.3, 0.276];

const INTERNAL: (u32, u32) = (48, 27);
const OUTPUT: (u32, u32) = (96, 54);

/// A floor of rock whose top face is at y = 0, x and z -32..=31, with a block on it, x 0..=7,
/// y 0..=7, z -8..=-1: edges at every angle to the pixel grid for the upscaler to get wrong.
fn floor_and_block() -> Scene {
    let mut store = BrickStore::new();
    for x in -32..32 {
        for z in -32..32 {
            for y in -8..0 {
                store.set(VoxelCoord([x, y, z]), Some(STONE));
            }
        }
    }
    for x in 0..8 {
        for z in -8..0 {
            for y in 0..8 {
                store.set(VoxelCoord([x, y, z]), Some(Material(2)));
            }
        }
    }
    Scene::new(&store, None)
}

fn resolution() -> Resolution {
    Resolution {
        internal: INTERNAL,
        output: OUTPUT,
    }
}

/// On the light and display of before #202: these tests are about the upscaler, and some work out
/// colours from the Material table. The exposure of the art direction follows the light over
/// frames, so a first frame and a later one would differ by a level or two with it on.
fn gpu() -> Offscreen {
    legacy(Offscreen::with_resolution(resolution(), &floor_and_block()).unwrap())
}

fn legacy(mut gpu: Offscreen) -> Offscreen {
    gpu.use_legacy_light();
    // Primary's own light before #202 was a flat 0.25 and 0.75 of a neutral sun (the Reference
    // view's sun was 1.6): the colours below are worked out for that, and the sharpness limits
    // were set on it.
    gpu.set_look(render::Look {
        sun: [0.75; 3],
        ..render::Look::LEGACY
    });
    gpu
}

/// Looks at the block and the floor around it from above and to the side.
fn view() -> Camera {
    Camera::looking_at([14.5, 12.0, 10.5], [4.0, 2.0, -4.0])
}

/// The view, turned `frames` frames' worth of a slow pan to the left: about one output pixel a
/// frame.
fn panned(frames: u32) -> Camera {
    let mut camera = view();
    camera.turn(0.008 * f64::from(frames), 0.0);
    camera
}

/// What the camera sees, as well as it can be known at the output's resolution: traced at four
/// times as many pixels and averaged down, so that edges are anti-aliased.
fn truth(camera: &Camera) -> Image {
    let big = legacy(Offscreen::new(OUTPUT.0 * 2, OUTPUT.1 * 2, &floor_and_block()).unwrap())
        .render(camera);
    let mut rgba = Vec::new();
    for y in 0..OUTPUT.1 {
        for x in 0..OUTPUT.0 {
            for c in 0..4 {
                let sum: u32 = [(0, 0), (1, 0), (0, 1), (1, 1)]
                    .iter()
                    .map(|(dx, dy)| {
                        let at = (((2 * y + dy) * big.width + 2 * x + dx) * 4) as usize + c;
                        u32::from(big.rgba[at])
                    })
                    .sum();
                rgba.push(((sum + 2) / 4) as u8);
            }
        }
    }
    Image {
        width: OUTPUT.0,
        height: OUTPUT.1,
        rgba,
    }
}

/// Mean squared error per channel, 0..=255 scale.
fn mse(a: &Image, b: &Image) -> f64 {
    assert_eq!((a.width, a.height), (b.width, b.height));
    let sum: u64 = a
        .rgba
        .chunks(4)
        .zip(b.rgba.chunks(4))
        .flat_map(|(p, q)| (0..3).map(move |c| u64::from(p[c].abs_diff(q[c])).pow(2)))
        .sum();
    sum as f64 / (3 * a.width * a.height) as f64
}

fn pixel(image: &Image, x: u32, y: u32) -> [u8; 3] {
    let at = ((y * image.width + x) * 4) as usize;
    [image.rgba[at], image.rgba[at + 1], image.rgba[at + 2]]
}

#[test]
fn the_traced_image_and_the_presented_one_have_sizes_of_their_own() {
    let mut gpu = gpu();
    let traced = gpu.render(&view());
    assert_eq!((traced.width, traced.height), INTERNAL);
    let presented = gpu.render_upscaled(&view());
    assert_eq!((presented.width, presented.height), OUTPUT);
    assert_eq!(presented.rgba.len(), (OUTPUT.0 * OUTPUT.1 * 4) as usize);
    // And any other pair works, up as well as down.
    let mut other = Offscreen::with_resolution(
        Resolution {
            internal: (40, 30),
            output: (30, 20),
        },
        &floor_and_block(),
    )
    .unwrap();
    assert_eq!(other.render(&view()).width, 40);
    assert_eq!(other.render_upscaled(&view()).width, 30);
}

#[test]
fn the_first_frame_is_primary_visibility_stretched_to_the_output() {
    let mut gpu = gpu();
    let traced = gpu.render(&view());
    let first = gpu.render_upscaled(&view());
    // With no history, an output pixel is the traced pixel it lies in.
    for (x, y) in [(0, 0), (31, 17), (95, 53), (50, 20)] {
        assert_eq!(pixel(&first, x, y), pixel(&traced, x / 2, y / 2), "{x},{y}");
    }
}

#[test]
fn primary_visibility_writes_the_distance_the_normal_and_the_albedo_of_the_first_hit() {
    let mut gpu = gpu();
    // 20 Voxels above the floor, looking straight down at it.
    gpu.render(&Camera::looking_at([0.5, 20.0, 0.5], [0.5, 0.0, 0.5]));
    let g = gpu.gbuffer();
    assert_eq!((g.width, g.height), INTERNAL);
    let pixels = (INTERNAL.0 * INTERNAL.1) as usize;
    assert_eq!(
        (g.depth.len(), g.normal.len(), g.albedo.len()),
        (pixels, pixels, pixels * 4)
    );
    // The pixel next to the middle looks almost straight down: the floor is 20 Voxels away,
    // a little more along the ray, and faces up.
    let middle = (INTERNAL.1 / 2 * INTERNAL.0 + INTERNAL.0 / 2) as usize;
    assert!(
        (20.0..21.0).contains(&g.depth[middle]),
        "{}",
        g.depth[middle]
    );
    assert_eq!(g.normal[middle], [0.0, 1.0, 0.0]);
    let encoded = STONE_ALBEDO.map(|c| f64::from(render::srgb_encode(c as f32)) * 255.0);
    for c in 0..3 {
        // Stone's colour varies a little from Voxel to Voxel.
        let got = f64::from(g.albedo[middle * 4 + c]);
        assert!((got - encoded[c]).abs() < 25.0, "{got} vs {encoded:?}");
    }
    // Every ray hits the floor or the block, whose top is 12 Voxels below the camera; the
    // further from the middle, the further along the ray.
    assert!(g.depth.iter().all(|&d| d >= 11.99));
    assert!(g.depth[0] > g.depth[middle]);

    // Looking at the sky: no hit, no normal, black.
    gpu.render(&Camera::looking_at([0.5, 20.0, 0.5], [0.5, 40.0, 0.5]));
    let sky = gpu.gbuffer();
    assert!(sky.depth.iter().all(|&d| d < 0.0));
    assert!(sky.normal.iter().all(|&n| n == [0.0; 3]));
    assert!(sky.albedo.chunks(4).all(|p| p == [0, 0, 0, 255]));
}

#[test]
fn a_still_camera_converges_to_the_full_resolution_image() {
    let mut gpu = gpu();
    let truth = truth(&view());
    let first = mse(&gpu.render_upscaled(&view()), &truth);
    let mut last = first;
    let mut errors = vec![first];
    for _ in 0..31 {
        last = mse(&gpu.render_upscaled(&view()), &truth);
        errors.push(last);
    }
    eprintln!("mse against the supersampled image by frame: {errors:.1?}");
    assert!(last < first / 2.0, "{first} then {last}");
    // The same scene traced at every output pixel, to within the anti-aliasing the jitter adds
    // at edges: nearly all of the image is the same flat colours.
    assert!(last < 20.0, "{last}");
    // And it is steady: another frame changes nothing much.
    let next = gpu.render_upscaled(&view());
    let again = gpu.render_upscaled(&view());
    assert!(mse(&next, &again) < 2.0, "{}", mse(&next, &again));
}

#[test]
fn a_still_camera_keeps_the_edges_as_steep_as_the_supersampled_image() {
    // Sharpness as the size of the steps between neighbouring pixels along the block's top edge:
    // a blurred edge has small steps in many pixels, a sharp one a big step in a few.
    let steepest = |image: &Image| {
        let mut steps = Vec::new();
        for y in 0..image.height {
            for x in 1..image.width {
                let (a, b) = (pixel(image, x - 1, y), pixel(image, x, y));
                steps.push((0..3).map(|c| i32::from(a[c].abs_diff(b[c]))).sum::<i32>());
            }
        }
        steps.into_iter().max().unwrap()
    };
    let mut gpu = gpu();
    gpu.render_upscaled(&view());
    for _ in 0..30 {
        gpu.render_upscaled(&view());
    }
    let converged = gpu.render_upscaled(&view());
    let truth = truth(&view());
    eprintln!(
        "steepest step: {} against {}",
        steepest(&converged),
        steepest(&truth)
    );
    // The edge of the block against the floor is as steep as in the supersampled image.
    assert!(steepest(&converged) * 10 >= steepest(&truth) * 8);
}

/// The view, moved `frames` frames' worth sideways, a couple of output pixels a frame at the
/// distance of the block, with the camera still looking the same way. Unlike a turn, this moves
/// the camera, so the reprojection needs the shift between the cameras.
fn strafed(frames: u32) -> Camera {
    let mut camera = view();
    let right = camera.right();
    camera.position =
        std::array::from_fn(|a| camera.position[a] + right[a] * 0.25 * f64::from(frames));
    camera
}

/// The view, moved `frames` frames' worth towards what it looks at.
fn dollied(frames: u32) -> Camera {
    let mut camera = view();
    let forward = camera.forward();
    camera.position =
        std::array::from_fn(|a| camera.position[a] + forward[a] * 0.3 * f64::from(frames));
    camera
}

/// Flies `path` for 24 frames and checks that the last is not smeared: it is `gain` times closer
/// to what the camera sees now than to what it saw 8 frames ago, and at most `of_single` times the
/// error of one frame upscaled with no history.
fn check_motion(path: fn(u32) -> Camera, gain: f64, of_single: f64) {
    let mut gpu = gpu();
    let frames = 24;
    let mut image = gpu.render_upscaled(&path(0));
    for frame in 1..=frames {
        image = gpu.render_upscaled(&path(frame));
    }
    let now = mse(&image, &truth(&path(frames)));
    // A frame of history that was not moved with the camera would be this far from it.
    let unmoved = mse(&image, &truth(&path(frames - 8)));
    // A single upscaled frame is the least that the motion can be asked to match.
    let mut fresh = legacy(Offscreen::with_resolution(resolution(), &floor_and_block()).unwrap());
    let single = mse(&fresh.render_upscaled(&path(frames)), &truth(&path(frames)));
    eprintln!(
        "motion: {now:.1} against the camera now, {unmoved:.1} against 8 frames back, a single frame {single:.1}"
    );
    assert!(now * gain < unmoved, "{now} against {unmoved}");
    assert!(now < single * of_single, "{now} against {single}");
}

#[test]
fn a_panning_camera_is_not_smeared_beyond_what_clamping_allows() {
    check_motion(panned, 3.0, 1.0);
}

#[test]
fn a_camera_moving_sideways_is_not_smeared_beyond_what_clamping_allows() {
    // Sideways, the block uncovers what is behind it, which no history can show.
    // And history is about as good as a single frame here, no better: over paths of 20 to 28
    // frames the two errors' ratio runs from 0.80 to 1.23 around 1.00, with the old albedos and
    // the halfway ones (#486; at 24 frames 0.995 and 1.011). So 5% over is not smear.
    check_motion(strafed, 1.5, 1.05);
}

#[test]
fn a_camera_moving_forwards_is_not_smeared_beyond_what_clamping_allows() {
    check_motion(dollied, 3.0, 1.0);
}

#[test]
fn history_that_no_longer_matches_is_thrown_away_and_the_new_colour_wins_at_once() {
    // A floor of one Material that turns into another between two frames of the same view: what
    // the history holds is wrong everywhere, and the clamp cannot make it right.
    let scene = |material| {
        let mut store = BrickStore::new();
        for x in -32..32 {
            for z in -32..32 {
                store.set(VoxelCoord([x, -1, z]), Some(material));
            }
        }
        Scene::new(&store, None)
    };
    let camera = Camera::looking_at([0.5, 10.0, 0.5], [0.5, 0.0, 0.5]);
    // Twenty frames of stone, then one frame of soil, shown as `view`.
    let frame_after_the_change = |view| {
        let mut gpu = legacy(Offscreen::with_resolution(resolution(), &scene(STONE)).unwrap());
        for _ in 0..20 {
            gpu.render_upscaled(&camera);
        }
        gpu.update_scene(&scene(Material(2)), &SceneUpdate::Rebuilt)
            .unwrap();
        gpu.set_debug_view(view);
        pixel(&gpu.render_upscaled(&camera), 40, 20)
    };
    // The history has started again: one frame, the dark end of the scale (0.10, 0, 0.30).
    near(
        frame_after_the_change(DebugView::HistoryLength),
        [25.5, 0.0, 76.5],
    );
    // And the first frame already shows the new colour, to within the variation of a Voxel's
    // colour: nothing of the old shows through.
    let soil = frame_after_the_change(DebugView::Lit);
    let encoded = |c: [f64; 3]| c.map(|c| f64::from(render::srgb_encode(c as f32)) * 255.0);
    let (new, old) = (encoded([0.226, 0.245, 0.126]), encoded(STONE_ALBEDO));
    let off =
        |p: [u8; 3], to: [f64; 3]| (0..3).map(|c| (f64::from(p[c]) - to[c]).abs()).sum::<f64>();
    assert!(off(soil, new) < off(soil, old) / 3.0, "{soil:?}");
}

#[test]
fn history_length_shows_a_young_history_dark_and_an_old_one_bright() {
    let mut gpu = gpu();
    gpu.set_debug_view(DebugView::HistoryLength);
    // On the floor, away from the block and its edges.
    let at = (10, 48);
    // One frame of history: the dark end of the scale, (0.10, 0, 0.30).
    let one = gpu.render_upscaled(&view());
    near(pixel(&one, at.0, at.1), [25.5, 0.0, 76.5]);
    // Sixteen frames, which is as long as it goes: the bright end, (1, 0.9, 0.2).
    for _ in 0..15 {
        gpu.render_upscaled(&view());
    }
    let old = gpu.render_upscaled(&view());
    near(pixel(&old, at.0, at.1), [255.0, 229.5, 51.0]);
    // A camera that turns away has nothing in its history: every pixel starts again.
    let mut away = view();
    away.turn(std::f64::consts::PI, 0.0);
    let young = gpu.render_upscaled(&away);
    near(pixel(&young, at.0, at.1), [25.5, 0.0, 76.5]);
}

#[test]
fn a_local_sun_that_follows_a_carried_camera_keeps_the_history_and_a_turned_one_ends_it() {
    // The game's sun follows the camera's local up, so a camera carried over a Planet has a sun
    // whose direction moves a little on every frame (`Sun::local`). That is not a change of the
    // sun, and the upscaler's history must not start over for it (#52).
    let mut gpu = gpu();
    gpu.set_debug_view(DebugView::HistoryLength);
    gpu.set_local_sun(1.9, 0.14, 0.12);
    let at = (10, 48);
    let mut camera = view();
    let mut reds = Vec::new();
    for n in 0..8 {
        // A tilt of the local up a frame, as walking over a Planet makes.
        camera.carry_up([0.0005 * f64::from(n), 1.0, 0.0]);
        reds.push(pixel(&gpu.render_upscaled(&camera), at.0, at.1)[0]);
    }
    // Frame n has n + 1 frames of history: 25.5 + 229.5 n / 15 in red.
    let expected: Vec<f64> = (0..8).map(|n| 25.5 + 229.5 * f64::from(n) / 15.0).collect();
    for (got, want) in reds.iter().zip(&expected) {
        assert!(
            (f64::from(*got) - want).abs() <= 2.0,
            "{reds:?} vs {expected:?}"
        );
    }
    // The sun turned by the player starts it over: the next frame has one frame of history.
    gpu.set_local_sun(2.0, 0.14, 0.12);
    camera.carry_up([0.0005 * 8.0, 1.0, 0.0]);
    let after = gpu.render_upscaled(&camera);
    near(pixel(&after, at.0, at.1), [25.5, 0.0, 76.5]);
}

#[test]
fn history_length_grows_by_a_frame_at_a_time() {
    let mut gpu = gpu();
    gpu.set_debug_view(DebugView::HistoryLength);
    let mut reds = Vec::new();
    for _ in 0..5 {
        reds.push(pixel(&gpu.render_upscaled(&view()), 10, 48)[0]);
    }
    // Frame n is (n - 1) / 15 of the way from 25.5 to 255 in red.
    let expected: Vec<f64> = (0..5).map(|n| 25.5 + 229.5 * f64::from(n) / 15.0).collect();
    for (got, want) in reds.iter().zip(&expected) {
        assert!(
            (f64::from(*got) - want).abs() <= 2.0,
            "{reds:?} vs {expected:?}"
        );
    }
}

#[test]
fn a_debug_view_shows_what_was_traced_and_leaves_no_history_behind() {
    let mut gpu = gpu();
    for _ in 0..5 {
        gpu.render_upscaled(&view());
    }
    gpu.set_debug_view(DebugView::Normals);
    let normals = gpu.render_upscaled(&view());
    // The floor faces up: (0.5, 1, 0.5) once scaled to 0..1.
    near(pixel(&normals, 10, 48), [127.5, 255.0, 127.5]);
    gpu.set_debug_view(DebugView::Lit);
    let back = gpu.render_upscaled(&view());
    // The lit image is not coloured by the debug view's: it is a first frame again.
    let mut fresh = legacy(Offscreen::with_resolution(resolution(), &floor_and_block()).unwrap());
    assert_eq!(back, fresh.render_upscaled(&view()));
}

#[test]
fn a_frame_runs_the_primary_pass_then_the_upscale_pass_and_times_both() {
    let mut gpu = gpu();
    gpu.render_upscaled(&view());
    let names: Vec<_> = gpu.timings().passes().iter().map(|p| &*p.name).collect();
    // The light is drawn from the G-buffer by its own pass and the display transform makes the
    // image (#202); with its stages off (this test's light) only the tone pass's copy is left.
    assert_eq!(
        names,
        [
            "sky_probe",
            "primary",
            "shadows",
            "gi",
            "water",
            "specular",
            "denoise",
            "shade",
            "tone",
            "upscale"
        ]
    );
    if gpu.timers_supported() {
        for pass in gpu.timings().passes() {
            assert!(
                pass.times.average().is_some_and(f64::is_finite),
                "{}",
                pass.name
            );
        }
    }
}

#[test]
fn the_reference_image_is_traced_at_the_internal_resolution() {
    let mut gpu = gpu();
    let image = gpu.render_reference(&view(), 2);
    assert_eq!((image.width, image.height), INTERNAL);
}

fn near(actual: [u8; 3], expected: [f64; 3]) {
    for c in 0..3 {
        assert!(
            (f64::from(actual[c]) - expected[c]).abs() <= 2.0,
            "{actual:?} is not {expected:?}"
        );
    }
}

#[test]
fn drawing_without_reading_back_leaves_the_same_history_and_the_same_times() {
    let mut drawn = gpu();
    let mut read = gpu();
    let times = |gpu: &Offscreen, pass| gpu.timings().pass(pass).map_or(0, |p| p.times.count());
    for frame in 0..4 {
        drawn.draw_upscaled(&panned(frame));
        read.render_upscaled(&panned(frame));
        if drawn.timers_supported() {
            // Every frame is timed, and its times are in when the call returns: the bench reads
            // them straight after drawing a frame it does not read back.
            assert_eq!(times(&drawn, "primary"), u64::from(frame) + 1);
            assert_eq!(times(&drawn, "upscale"), u64::from(frame) + 1);
        }
    }
    assert_eq!(
        drawn.render_upscaled(&panned(4)),
        read.render_upscaled(&panned(4))
    );
    if drawn.timers_supported() {
        assert_eq!(times(&drawn, "primary"), times(&read, "primary"));
        assert_eq!(times(&drawn, "upscale"), times(&read, "upscale"));
    }
}

/// A flat floor of solid rock bricks whose top face is at y = 0, from x -35..35 m to z -160..0 m
/// (20 Voxels a metre): enough far ground to test the upscaler's history at grazing angles.
fn far_ground_scene() -> Scene {
    let mut store = BrickStore::new();
    for bx in -88..=87 {
        for bz in -400..=0 {
            store.insert(
                brick_store::BrickCoord([bx, -1, bz]),
                brick_store::Brick::solid(STONE),
            );
        }
    }
    Scene::new(&store, None)
}

#[test]
fn far_grazing_ground_keeps_its_history_through_a_yaw() {
    // Yaw at eye height (34 Voxels) over a flat floor, 3 output pixels a frame: the far ground past
    // 100 m is a grazing surface whose depth changes by tens of Voxels a pixel. Its history must
    // not fall to one frame: the first fix's per-pixel depth tolerance lost 720 of 720 such
    // pixels, while this head loses 12 of 720 (border pixels outside the previous view).
    let resolution = Resolution {
        internal: (90, 90),
        output: (180, 180),
    };
    let scene = far_ground_scene();
    let mut gpu = legacy(Offscreen::with_resolution(resolution, &scene).unwrap());
    let mut camera = Camera::looking_at([0.0, 34.0, 0.0], [0.0, 34.0, -1.0]);
    camera.fov_y = 15f64.to_radians();
    gpu.set_debug_view(DebugView::HistoryLength);
    let focal = 180.0 / (2.0 * (camera.fov_y / 2.0).tan());
    let turn = 3.0 / focal;
    let mut image = gpu.render_upscaled(&camera);
    for _ in 1..12 {
        camera.turn(turn, 0.0);
        image = gpu.render_upscaled(&camera);
    }
    let g = gpu.gbuffer();
    let jitter = render::upscale::jitter(11);
    let mut far = 0usize;
    let mut young = 0usize;
    for y in 0..180u32 {
        for x in 0..180u32 {
            let cx = (f64::from(x) + 0.5) * 90.0 / 180.0;
            let cy = (f64::from(y) + 0.5) * 90.0 / 180.0;
            let nx = ((cx - f64::from(jitter[0]) + 0.5).floor() as i64).clamp(0, 89) as usize;
            let ny = ((cy - f64::from(jitter[1]) + 0.5).floor() as i64).clamp(0, 89) as usize;
            let depth = g.depth[ny * 90 + nx];
            // Far ground past 100 m and inside the 160 m patch's edge, so its history is of
            // ground (the edge rows beyond it are sky in the previous jittered sample).
            if (2000.0..2900.0).contains(&depth) {
                far += 1;
                let red = image.rgba[((y * 180 + x) * 4) as usize];
                if red < 33 {
                    young += 1;
                }
            }
        }
    }
    eprintln!("far grazing ground: far {far} pixels, one-frame history {young}");
    assert!(far > 100, "the view has far ground: {far} pixels");
    assert!(
        young * 20 < far,
        "far ground fell to one frame of history: {young} of {far} pixels"
    );
}

/// FSR 1's RCAS as `sharpen.wgsl` has it, on the 8-bit image: what a sharpened frame is to be.
fn rcas(plain: &Image, strength: f64) -> Image {
    let (w, h) = (i64::from(plain.width), i64::from(plain.height));
    let load = |x: i64, y: i64| -> [f64; 3] {
        let at = ((y.clamp(0, h - 1) * w + x.clamp(0, w - 1)) * 4) as usize;
        std::array::from_fn(|c| f64::from(plain.rgba[at + c]) / 255.0)
    };
    let brightness = |c: [f64; 3]| c[1] + 0.5 * (c[0] + c[2]);
    let mut out = plain.clone();
    for y in 0..h {
        for x in 0..w {
            let around = [
                load(x, y - 1),
                load(x - 1, y),
                load(x + 1, y),
                load(x, y + 1),
            ];
            let own = load(x, y);
            let mut room = f64::NEG_INFINITY;
            for c in 0..3 {
                let low = around.iter().map(|n| n[c]).fold(1.0, f64::min);
                let high = around.iter().map(|n| n[c]).fold(0.0, f64::max);
                let to_black = low.min(own[c]) / (4.0 * high).max(1e-4);
                let to_white = (1.0 - high.max(own[c])) / (4.0 * low - 4.0).min(-1e-4);
                room = room.max((-to_black).max(to_white));
            }
            let mut lobe = room.clamp(-(0.25 - 1.0 / 16.0), 0.0) * strength;
            let lumas: Vec<f64> = around.iter().map(|&n| brightness(n)).collect();
            let o = brightness(own);
            let range =
                lumas.iter().copied().fold(o, f64::max) - lumas.iter().copied().fold(o, f64::min);
            let spike = ((0.25 * lumas.iter().sum::<f64>() - o).abs() / range.max(1e-4)).min(1.0);
            lobe *= 1.0 - 0.5 * spike;
            for c in 0..3 {
                let sum: f64 = around.iter().map(|n| n[c]).sum();
                let v = (lobe * sum + own[c]) / (4.0 * lobe + 1.0);
                out.rgba[((y * w + x) * 4) as usize + c] =
                    (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
    }
    out
}

/// The greatest difference of one channel between two images.
fn furthest(a: &Image, b: &Image) -> u8 {
    a.rgba
        .iter()
        .zip(&b.rgba)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap_or(0)
}

#[test]
fn sharpening_is_rcas_of_the_upscaled_image_and_is_not_carried_into_the_history() {
    let mut plain = gpu();
    let mut sharp = gpu();
    sharp.set_sharpening(1.0);
    // A first frame is plain primary visibility.
    assert_eq!(
        sharp.render_upscaled(&view()),
        plain.render_upscaled(&view())
    );
    for _ in 0..8 {
        let unsharpened = plain.render_upscaled(&view());
        let sharpened = sharp.render_upscaled(&view());
        let expected = rcas(&unsharpened, 1.0);
        // The shader reads the history before it is rounded to 8 bits, the CPU after.
        assert!(furthest(&sharpened, &expected) <= 3, "not RCAS");
        assert!(furthest(&sharpened, &unsharpened) > 8, "nothing sharpened");
    }
    sharp.set_sharpening(0.0);
    assert_eq!(
        sharp.render_upscaled(&view()),
        plain.render_upscaled(&view()),
        "the history was sharpened"
    );
}
