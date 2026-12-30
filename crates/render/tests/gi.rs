//! Primary's GI and emissive Voxels (#54, ADR 0005): the radiance cache and the bounce, held to the
//! Reference in a room lit by one emissive block. Needs a Vulkan device (lavapipe in CI).

mod common;

use brick_store::{Brick, BrickCoord, BrickStore, Material, VoxelCoord};
use materials::MaterialTable;
use render::{Camera, DebugView, Image, Offscreen, Resolution, RtBackend, Scene, Sun};

fn material(name: &str) -> Material {
    Material(MaterialTable::built_in().by_name(name).unwrap().id)
}

/// A closed room of rock, 40 by 16 by 40 inside, with a block of warm light on the floor.
fn lit_room() -> Scene {
    let rock = material("rock");
    let lamp = material("warm light");
    let mut store = BrickStore::new();
    for x in -2..42 {
        for y in -2..18 {
            for z in -2..42 {
                let inside = (0..40).contains(&x) && (0..16).contains(&y) && (0..40).contains(&z);
                if !inside {
                    store.set(VoxelCoord([x, y, z]), Some(rock));
                }
            }
        }
    }
    for x in 28..32 {
        for y in 0..3 {
            for z in 8..12 {
                store.set(VoxelCoord([x, y, z]), Some(lamp));
            }
        }
    }
    Scene::new(&store, None)
}

/// `lit_room` with a pillar of rock, 4 by 4 Voxels and the room's height, between the camera and
/// the wall behind the lamp.
fn pillared_room() -> Scene {
    let rock = material("rock");
    let mut store = BrickStore::new();
    for x in -2..42 {
        for y in -2..18 {
            for z in -2..42 {
                let inside = (0..40).contains(&x) && (0..16).contains(&y) && (0..40).contains(&z);
                if !inside {
                    store.set(VoxelCoord([x, y, z]), Some(rock));
                }
            }
        }
    }
    for x in 28..32 {
        for y in 0..3 {
            for z in 8..12 {
                store.set(VoxelCoord([x, y, z]), Some(material("warm light")));
            }
        }
    }
    for x in 14..18 {
        for y in 0..16 {
            for z in 22..26 {
                store.set(VoxelCoord([x, y, z]), Some(rock));
            }
        }
    }
    Scene::new(&store, None)
}

fn room_camera() -> Camera {
    Camera::looking_at([4.0, 6.0, 34.0], [26.0, 3.0, 12.0])
}

const W: u32 = 160;
const H: u32 = 90;

/// An `Offscreen` of `scene` with the light of the old constants (no exposure to adapt, so the
/// brightness of a frame is the light's) and GI.
fn gpu_of(scene: &Scene) -> Offscreen {
    gpu_with_lamp(scene, 10.0)
}

fn gpu_with_lamp(scene: &Scene, intensity: f32) -> Offscreen {
    let mut gpu = common::with_lamp(Resolution::native(W, H), scene, intensity);
    gpu.use_legacy_light();
    gpu.set_flat_ambient(false);
    gpu.set_gi_reach(render::GiReach::FLOOR);
    gpu.set_specular_tier(render::SpecularTier::FLOOR);
    gpu
}

/// `frames` frames of primary visibility with nothing carried between them but the radiance cache
/// (no upscaler: the upscaler's history clamps the noise of a sample of GI, and with it takes
/// a little of the light), the last one's image. What the cache holds is what this shows.
fn warmed(gpu: &mut Offscreen, camera: &Camera, frames: u32) -> Image {
    let mut image = gpu.render(camera);
    for _ in 1..frames {
        image = gpu.render(camera);
    }
    image
}

/// The mean luminance of an image.
fn mean(image: &Image) -> f32 {
    let l = luminance(image);
    l.iter().sum::<f32>() / l.len() as f32
}

/// `frames` frames of Primary as the window draws it (traced at the internal resolution and
/// upscaled), the last one's image.
fn settled(gpu: &mut Offscreen, camera: &Camera, frames: u32) -> Image {
    let mut image = gpu.render_upscaled(camera);
    for _ in 1..frames {
        image = gpu.render_upscaled(camera);
    }
    image
}

fn luminance(image: &Image) -> Vec<f32> {
    image
        .rgba
        .chunks(4)
        .map(|p| {
            let l = |c: u8| render::srgb_decode(f32::from(c) / 255.0);
            0.2126 * l(p[0]) + 0.7152 * l(p[1]) + 0.0722 * l(p[2])
        })
        .collect()
}

#[test]
fn a_room_lit_only_by_an_emissive_block_is_lit_as_the_reference_has_it() {
    let scene = lit_room();
    let camera = room_camera();
    let mut gpu = gpu_of(&scene);
    // The mean of several frames, so that one sample's noise is not what is measured.
    warmed(&mut gpu, &camera, 60);
    let frames: Vec<Image> = (0..8).map(|_| gpu.render(&camera)).collect();
    let p = frames.iter().map(mean).sum::<f32>() / 8.0;
    let reference = gpu.render_reference(&camera, 128);
    let r = mean(&reference);
    eprintln!("primary {p} reference {r}");
    // Rock's halfway albedo (#486) takes the Reference's room from 0.050 to 0.029.
    assert!(r > 0.02, "the room is lit: {r}");
    assert!(
        (p / r - 1.0).abs() < 0.08,
        "Primary's room is {p} bright, the Reference's {r}"
    );
    // The far wall and the ceiling are lit by what the lamp's light bounced off: not black.
    let corner = luminance(&frames[7])[(5 * W + W / 2) as usize];
    assert!(corner > 0.02, "the ceiling is {corner}");
}

/// The mean luminance of each 8 x 8 block of `image`.
fn blocks(image: &Image) -> Vec<f32> {
    let l = luminance(image);
    let (w, h) = (image.width as usize, image.height as usize);
    let mut sums = vec![0.0; (w / 8) * (h / 8)];
    for y in 0..h / 8 * 8 {
        for x in 0..w / 8 * 8 {
            sums[y / 8 * (w / 8) + x / 8] += l[y * w + x] / 64.0;
        }
    }
    sums
}

#[test]
fn a_ray_for_every_near_pixel_leaves_less_noise_and_the_same_light() {
    const FRAMES: usize = 24;
    let scene = lit_room();
    let camera = room_camera();
    // The variance from frame to frame of the light of an 8 x 8 block, which is what a filter over
    // the pixels is given to work with, and the mean light. The whole room is near at this size: a
    // Voxel is two pixels or more.
    let measure = |rays| {
        let mut gpu = common::with_lamp(Resolution::native(2 * W, 2 * H), &scene, 10.0);
        gpu.use_legacy_light();
        gpu.set_flat_ambient(false);
        gpu.set_gi_reach(render::GiReach::FLOOR);
        gpu.set_specular_tier(render::SpecularTier::FLOOR);
        gpu.pin_gi_rays(Some(rays));
        warmed(&mut gpu, &camera, 60);
        let frames: Vec<Vec<f32>> = (0..FRAMES).map(|_| blocks(&gpu.render(&camera))).collect();
        let n = frames[0].len();
        let (mut variance, mut mean) = (0.0, 0.0);
        for block in 0..n {
            let m = frames.iter().map(|f| f[block]).sum::<f32>() / FRAMES as f32;
            variance += frames.iter().map(|f| (f[block] - m).powi(2)).sum::<f32>() / FRAMES as f32;
            mean += m;
        }
        (variance / n as f32, mean / n as f32)
    };
    let (one, mean_one) = measure(render::GiRays::FLOOR);
    let (four, mean_four) = measure(render::GiRays::CEILING);
    eprintln!("variance {one} at one ray a block, {four} at four; mean {mean_one}, {mean_four}");
    assert!(four < 0.5 * one, "four rays: {four}, one: {one}");
    assert!(
        (mean_four / mean_one - 1.0).abs() < 0.03,
        "the light moved: {mean_one} to {mean_four}"
    );
}

#[test]
fn the_upscaler_does_not_take_light_from_the_noise_of_one_sample_of_gi() {
    // The history is a mean of noisy samples; a mean in a perceptual encoding of noise is darker than
    // the noise's mean (a bright and a dark sample average to less than the light of the two).
    let scene = lit_room();
    let camera = room_camera();
    let mut gpu = gpu_of(&scene);
    warmed(&mut gpu, &camera, 60);
    let frames: Vec<Image> = (0..16).map(|_| gpu.render(&camera)).collect();
    let single = frames.iter().map(mean).sum::<f32>() / 16.0;
    let mut gpu = gpu_of(&scene);
    warmed(&mut gpu, &camera, 60);
    let upscaled = mean(&settled(&mut gpu, &camera, 40));
    let reference = mean(&gpu.render_reference(&camera, 128));
    eprintln!("single {single} upscaled {upscaled} reference {reference}");
    assert!(
        (upscaled / single - 1.0).abs() < 0.04,
        "one sample's frames have {single}, the upscaled has {upscaled}"
    );
}

/// A corridor of sand that doubles back: along x, along z, back along x. The camera looks down the
/// first leg and the lamp stands at the end of the third, so nearly all the light the camera sees has
/// bounced three times or more. (The lamp is at 50 U, under the clamp on a cache sample. What is
/// still missing is cells out of date: refreshed every frame, Primary reaches 0.95 of it.)
fn doubled_back_corridor() -> Scene {
    let sand = material("sand");
    let inside = |x: i32, y: i32, z: i32| {
        (0..10).contains(&y)
            && (((0..40).contains(&x) && (0..10).contains(&z))
                || ((30..40).contains(&x) && (0..30).contains(&z))
                || ((0..40).contains(&x) && (20..30).contains(&z)))
    };
    let mut store = BrickStore::new();
    for x in -2..42 {
        for y in -2..12 {
            for z in -2..32 {
                if !inside(x, y, z) {
                    store.set(VoxelCoord([x, y, z]), Some(sand));
                }
            }
        }
    }
    for x in 0..6 {
        for y in 0..10 {
            for z in 20..30 {
                store.set(VoxelCoord([x, y, z]), Some(material("warm light")));
            }
        }
    }
    Scene::new(&store, None)
}

#[test]
fn a_cave_lit_round_two_bends_is_lit_as_the_reference_has_it() {
    let scene = doubled_back_corridor();
    let camera = Camera::looking_at([2.0, 6.0, 5.0], [34.0, 4.0, 5.0]);
    let mut gpu = gpu_with_lamp(&scene, 50.0);
    warmed(&mut gpu, &camera, 120);
    let p = (0..8).map(|_| mean(&gpu.render(&camera))).sum::<f32>() / 8.0;
    let r = mean(&gpu.render_reference(&camera, 512));
    eprintln!("primary {p} reference {r} ratio {}", p / r);
    assert!(r > 0.002, "the first leg is lit: {r}");
    assert!(
        (p / r - 1.0).abs() < 0.3,
        "Primary's corridor is {p} bright, the Reference's {r}"
    );
}
/// Mean squared error per channel of two images, 0..=255.
fn mse(a: &Image, b: &Image) -> f64 {
    let sum: u64 = a
        .rgba
        .chunks(4)
        .zip(b.rgba.chunks(4))
        .flat_map(|(p, q)| (0..3).map(move |c| u64::from(p[c].abs_diff(q[c])).pow(2)))
        .sum();
    sum as f64 / (3 * a.width * a.height) as f64
}

/// How many frames the strafe tests move for: 0.4 Voxels a frame, 16 frames end 6.4 Voxels from where
/// they began, in the room (24 would end in its wall).
const STRAFE_FRAMES: u32 = 16;

/// A camera strafing through `scene` as the window draws it: the frame after `frames` frames of
/// it, and the mse of that against the view it is of, settled, and against the view of 8 frames
/// before, settled.
fn strafe_errors(scene: &Scene, frames: u32) -> (f64, f64) {
    strafe_errors_at(scene, 0.4, frames)
}

/// The same at `step` Voxels a frame, for `frames` frames.
fn strafe_errors_at(scene: &Scene, step: f64, frames: u32) -> (f64, f64) {
    let resolution = Resolution {
        internal: (80, 45),
        output: (W, H),
    };
    let fresh = || {
        let mut gpu = common::with_bright_lamp(resolution, scene);
        gpu.use_legacy_light();
        gpu.set_flat_ambient(false);
        gpu
    };
    let at = |frames: u32| {
        let mut camera = room_camera();
        let right = camera.right();
        camera.position =
            std::array::from_fn(|a| camera.position[a] + right[a] * step * f64::from(frames));
        // Inside the room (0..40 in x and z, and the wall is rock): a frame from inside a wall is
        // the same black image whatever the history holds, and says nothing.
        assert!(
            (0.0..40.0).contains(&camera.position[0]) && (0.0..40.0).contains(&camera.position[2]),
            "the camera is in the room at frame {frames}: {:?}",
            camera.position
        );
        camera
    };
    // The cache is warm, and the history is of the first view.
    let mut moving = fresh();
    for _ in 0..60 {
        moving.render_upscaled(&at(0));
    }
    let mut image = moving.render_upscaled(&at(0));
    for frame in 1..=frames {
        image = moving.render_upscaled(&at(frame));
    }
    // What the camera sees now, settled; and what it saw 8 frames before (or first), settled.
    let settled_at = |frame: u32| {
        let mut gpu = fresh();
        settled(&mut gpu, &at(frame), 100)
    };
    (
        mse(&image, &settled_at(frames)),
        mse(&image, &settled_at(frames.saturating_sub(8))),
    )
}

#[test]
fn a_camera_moving_sideways_through_noisy_gi_has_its_history_carried_along_with_it() {
    // What this guards: the upscaler's history is reprojected with the camera's motion, in a room
    // lit by noisy GI, so the frame is closer to the view it is of than to the view of 8 frames
    // before (it fails with no reprojection: 103 against 75). What it does **not** guard is the
    // clamp's slack, which a plain wall cannot show (16.3 against 119.9 with the clamp off): that is
    // `a_wall_a_pillar_uncovers...`'s.
    let (now, unmoved) = strafe_errors(&lit_room(), STRAFE_FRAMES);
    eprintln!("strafe with GI: {now:.2} against now, {unmoved:.2} against 8 frames back");
    assert!(
        now * 2.0 < unmoved,
        "the frame is no closer to the view it is of ({now}) than to an old one ({unmoved})"
    );
}

#[test]
fn a_wall_a_pillar_uncovers_is_not_ghosted_by_the_history_of_the_pillar_in_noisy_gi() {
    // The same, with a pillar between the camera and the lamp's wall that the strafe moves across:
    // the wall it uncovers has the history of the pillar in front of it (disocclusion), which the
    // clamp's slack must not let through into a frame of lit, noisy GI. Without the clamp and its
    // rejection the frame is 164 from its view and 261 from the old one (this fails); at a slack of
    // 6 instead of 1.5, 161 and 271 (this fails); as shipped, 105 and 340.
    let (now, unmoved) = strafe_errors(&pillared_room(), STRAFE_FRAMES);
    eprintln!(
        "strafe past a pillar with GI: {now:.2} against now, {unmoved:.2} against 8 frames back"
    );
    assert!(
        now * 2.0 < unmoved,
        "the frame is no closer to the view it is of ({now}) than to an old one ({unmoved})"
    );
}

#[test]
fn the_same_room_with_the_lamp_replaced_by_rock_is_dark() {
    let rock = material("rock");
    let mut store = BrickStore::new();
    for x in -2..42 {
        for y in -2..18 {
            for z in -2..42 {
                let inside = (0..40).contains(&x) && (0..16).contains(&y) && (0..40).contains(&z);
                if !inside {
                    store.set(VoxelCoord([x, y, z]), Some(rock));
                }
            }
        }
    }
    let mut gpu = gpu_of(&Scene::new(&store, None));
    let dark = mean(&warmed(&mut gpu, &room_camera(), 40));
    let mut lit = gpu_of(&lit_room());
    let lit = mean(&warmed(&mut lit, &room_camera(), 40));
    assert!(dark < 0.01 && lit > 20.0 * dark, "dark {dark}, lit {lit}");
}

#[test]
fn the_emissive_room_is_the_same_on_a_second_run() {
    let run = || {
        let mut gpu = gpu_of(&lit_room());
        settled(&mut gpu, &room_camera(), 12)
    };
    assert_eq!(run(), run());
}

#[test]
fn the_cache_debug_view_draws_cells_where_the_cache_has_light_and_black_where_it_has_none() {
    let mut gpu = gpu_of(&lit_room());
    gpu.set_debug_view(DebugView::CacheCells);
    let camera = room_camera();
    // The first frame feeds a sixteenth of the pixels' cells and fills the cells that the bounces
    // landed on that had none: by the third the room's surfaces are all there.
    let image = settled(&mut gpu, &camera, 3);
    let pixels: Vec<[u8; 3]> = image.rgba.chunks(4).map(|p| [p[0], p[1], p[2]]).collect();
    let coloured = pixels.iter().filter(|p| **p != [0; 3]).count();
    assert!(
        coloured * 10 > pixels.len() * 9,
        "{coloured} of {} pixels show a cell",
        pixels.len()
    );
    // Neighbouring cells have colours of their own: many different ones in the picture.
    let distinct: std::collections::BTreeSet<_> = pixels.iter().collect();
    assert!(distinct.len() > 20, "{} colours", distinct.len());
    // Where nothing is hit it is black: a view of the sky.
    let mut sky = gpu_of(&Scene::default());
    sky.set_debug_view(DebugView::CacheCells);
    let image = settled(
        &mut sky,
        &Camera::looking_at([0.0, 0.0, 0.0], [0.0, 1.0, 0.1]),
        2,
    );
    assert!(image.rgba.chunks(4).all(|p| p[..3] == [0; 3]));
    // And the Reference, which has no cache, shows its image.
    gpu.set_debug_view(DebugView::Lit);
    let lit = gpu.render_reference(&camera, 4);
    gpu.set_debug_view(DebugView::CacheCells);
    assert_eq!(gpu.render_reference(&camera, 0), lit);
}

#[test]
fn light_let_into_a_dark_side_of_a_room_shows_within_half_a_second_and_settles_to_the_reference() {
    let mut store = walled_room();
    let mut scene = Scene::new(&store, None);
    let mut gpu = gpu_of(&scene);
    let camera = Camera::looking_at([4.0, 6.0, 34.0], [14.0, 3.0, 10.0]);
    let before = mean(&warmed(&mut gpu, &camera, 60));
    let mut changed = std::collections::BTreeSet::new();
    for x in 18..20 {
        for y in 2..10 {
            for z in 14..24 {
                let v = VoxelCoord([x, y, z]);
                changed.insert(v.brick());
                store.set(v, None);
            }
        }
    }
    let changed: Vec<_> = changed.into_iter().collect();
    let update = scene.update(&store, &changed).unwrap();
    gpu.update_scene(&scene, &update).unwrap();
    let series: Vec<f32> = (0..90).map(|_| mean(&gpu.render(&camera))).collect();
    let settled_at = series[89];
    let reference = mean(&gpu.render_reference(&camera, 128));
    assert!(
        (settled_at / reference - 1.0).abs() < 0.12,
        "settles to {settled_at}, the Reference has {reference}"
    );
    assert!(
        settled_at > before * 1.3,
        "the light shows: {before} to {settled_at}"
    );
    // Half a second at 60 Hz is 30 frames: by then it is within a tenth of the way.
    let at_30 = series[29];
    assert!(
        (at_30 - settled_at).abs() < 0.1 * (settled_at - before),
        "frame 30 is {at_30} of {before} to {settled_at}"
    );
}

#[test]
fn light_let_in_by_an_edit_shows_through_the_upscaler_within_half_a_second() {
    // As the window draws it: upscaled, with a history that would carry the dark side's old light
    // for a long time (16 frames of it is a time constant of 16 frames), and the Edit told to the
    // renderer, which shortens that history while the light settles.
    let mut store = walled_room();
    let mut scene = Scene::new(&store, None);
    let mut gpu = gpu_of(&scene);
    let camera = Camera::looking_at([4.0, 6.0, 34.0], [14.0, 3.0, 10.0]);
    let before = mean(&settled(&mut gpu, &camera, 90));
    let mut changed = std::collections::BTreeSet::new();
    for x in 18..20 {
        for y in 2..10 {
            for z in 14..24 {
                let v = VoxelCoord([x, y, z]);
                changed.insert(v.brick());
                store.set(v, None);
            }
        }
    }
    let changed: Vec<_> = changed.into_iter().collect();
    let update = scene.update(&store, &changed).unwrap();
    gpu.update_scene(&scene, &update).unwrap();
    gpu.edit_made(&changed);
    let series: Vec<f32> = (0..120)
        .map(|_| mean(&gpu.render_upscaled(&camera)))
        .collect();
    let end = series[119];
    assert!(end > before * 1.3, "the light shows: {before} to {end}");
    let at_30 = series[29];
    assert!(
        (at_30 - end).abs() < 0.1 * (end - before),
        "frame 30 is {at_30} of {before} to {end}"
    );
}

#[test]
fn a_wall_thinner_than_a_cell_keeps_the_light_of_the_lit_side_off_the_dark_one() {
    // The wall at x = 18..20 is inside one 8-voxel cell along x (16..24): the floors either side of
    // it must not be one cell, whatever order the two sides are looked at in.
    let scene = Scene::new(&walled_room(), None);
    let lit_side = Camera::looking_at([34.0, 6.0, 34.0], [26.0, 3.0, 12.0]);
    let dark_side = Camera::looking_at([4.0, 6.0, 34.0], [14.0, 3.0, 10.0]);
    for lit_first in [false, true] {
        let mut gpu = gpu_of(&scene);
        if lit_first {
            warmed(&mut gpu, &lit_side, 40);
        }
        let from_the_start = mean(&warmed(&mut gpu, &dark_side, 1));
        let after_a_while = mean(&warmed(&mut gpu, &dark_side, 60));
        if !lit_first {
            warmed(&mut gpu, &lit_side, 40);
        }
        let later = mean(&warmed(&mut gpu, &dark_side, 60));
        let reference = mean(&gpu.render_reference(&dark_side, 32));
        // The Reference has the dark side dark (the wall does not let light by).
        for (when, light) in [
            ("at first", from_the_start),
            ("after a while", after_a_while),
            ("after the lit side was seen", later),
        ] {
            assert!(
                light <= reference + 0.0002,
                "lit side first: {lit_first}: the dark side is {light} {when}, the Reference has {reference}"
            );
        }
    }
    let mut gpu = gpu_of(&scene);
    let lit = mean(&warmed(&mut gpu, &lit_side, 60));
    assert!(lit > 0.01, "the lit side is lit: {lit}");
}

/// The slots of the radiance cache (`GI_SLOT_WORDS` words each, `cache.wgsl`): the cells that hold light
/// (check, odd, and a weight), and the tombstones of the cells that were dropped (check 2).
fn cache_census(gpu: &mut Offscreen) -> (usize, usize, usize) {
    const TOMBSTONE: u32 = 2;
    let words = gpu.read_radiance_cache();
    let slots = words.chunks(render::tracer::GI_SLOT_WORDS as usize);
    let live: Vec<u32> = slots
        .clone()
        .filter(|s| s[0] & 1 == 1 && f32::from_bits(s[8]) > 0.0)
        .map(|s| s[0])
        .collect();
    let mut distinct = live.clone();
    distinct.sort_unstable();
    distinct.dedup();
    let dropped = slots.filter(|s| s[0] == TOMBSTONE).count();
    (live.len(), live.len() - distinct.len(), dropped)
}

#[test]
fn an_expired_cell_leaves_a_tombstone_so_the_cells_after_it_are_still_found() {
    // A free slot ends a probe, so a dropped cell's slot must not be free: the cells put beyond it
    // would not be found, and would be made again (twice in the table, until the first expired).
    // The two sides of the wall: no ray from one gets to the other, so the cells of the side that
    // is no longer looked at are fed by no one.
    let scene = Scene::new(&walled_room(), None);
    let mut gpu = gpu_of(&scene);
    let west = Camera::looking_at([4.0, 6.0, 34.0], [14.0, 3.0, 10.0]);
    let east = Camera::looking_at([34.0, 6.0, 34.0], [26.0, 3.0, 12.0]);
    warmed(&mut gpu, &west, 20);
    warmed(&mut gpu, &east, 20);
    let (both, _, none_yet) = cache_census(&mut gpu);
    assert_eq!(none_yet, 0, "nothing has expired yet");
    // 180 frames of looking only east, and the west's cells go: those that nothing east of it
    // feeds or reads.
    warmed(&mut gpu, &east, 200);
    let (live, duplicates, dropped) = cache_census(&mut gpu);
    assert!(
        dropped > 0,
        "cells expired ({both} then {live}, none dropped)"
    );
    assert!(live < both, "{both} cells, then {live}");
    assert_eq!(duplicates, 0, "a cell is in the table once");
    // Looking west again takes the tombstones' slots back, and makes each cell once.
    warmed(&mut gpu, &west, 20);
    let (_, duplicates, after) = cache_census(&mut gpu);
    assert_eq!(duplicates, 0, "a cell is in the table once");
    assert!(
        after < dropped,
        "the slots are used again: {dropped} then {after}"
    );
}

#[test]
fn the_emissive_room_is_in_the_approved_golden_images() {
    let scene = lit_room();
    let camera = room_camera();
    let mut gpu = gpu_of(&scene);
    let primary = settled(&mut gpu, &camera, 40);
    common::check_golden("emissive_room_primary.png", &primary, &common::PRIMARY);
    let reference = gpu.render_reference(&camera, 128);
    common::check_golden(
        "emissive_room_reference.png",
        &reference,
        &common::REFERENCE,
    );
}

/// The room with a wall across it that the lamp's light does not get through, at x = 18..20.
fn walled_room() -> BrickStore {
    let rock = material("rock");
    let lamp = material("warm light");
    let mut store = BrickStore::new();
    for x in -2..42 {
        for y in -2..18 {
            for z in -2..42 {
                let inside = (0..40).contains(&x) && (0..16).contains(&y) && (0..40).contains(&z);
                if !inside || (18..20).contains(&x) {
                    store.set(VoxelCoord([x, y, z]), Some(rock));
                }
            }
        }
    }
    for x in 28..32 {
        for y in 0..3 {
            for z in 8..12 {
                store.set(VoxelCoord([x, y, z]), Some(lamp));
            }
        }
    }
    store
}

/// A floor of rock 128 Voxels across, walled on three sides 48 Voxels high (a valley open towards +x),
/// and (if `ridge_at` is `Some(distance)`) a floating slab of rock `distance` Voxels away along +x, at
/// the height that the sun's disc is behind from the floor: the sun is 45 degrees up towards +x with
/// a disc of half-angle `cone`, so the slab, a brick thick, is as high as it is far, and wide
/// enough (the disc's width at that distance, and some) to put all of the valley in its shadow.
fn valley_in_a_far_ridges_shadow(ridge_at: Option<i32>, cone: f32) -> Scene {
    let rock = material("rock");
    let mut store = BrickStore::new();
    for x in -8..8 {
        for z in -8..8 {
            store.insert(BrickCoord([x, -1, z]), Brick::solid(rock));
        }
    }
    for y in 0..6 {
        for a in -8..8 {
            store.insert(BrickCoord([-8, y, a]), Brick::solid(rock));
            store.insert(BrickCoord([a, y, -8]), Brick::solid(rock));
            store.insert(BrickCoord([a, y, 7]), Brick::solid(rock));
        }
    }
    if let Some(distance) = ridge_at {
        let x = distance / 8;
        let half = (cone * distance as f32 / 8.0 * 1.5).ceil() as i32 + 8;
        for y in x - half..x + half {
            for z in -half..half {
                store.insert(BrickCoord([x, y, z]), Brick::solid(rock));
            }
        }
    }
    Scene::new(&store, None)
}

/// Primary's mean luminance of the valley of `scene` at `reach`.
fn valley_primary(scene: &Scene, camera: &Camera, sun: Sun, reach: render::GiReach) -> f32 {
    let mut gpu = gpu_of(scene);
    gpu.set_gi_reach(reach);
    gpu.set_sun(sun);
    warmed(&mut gpu, camera, 60);
    let frames: Vec<Image> = (0..8).map(|_| gpu.render(camera)).collect();
    frames.iter().map(mean).sum::<f32>() / 8.0
}

/// The Reference's mean luminance of the valley of `scene`.
fn valley_reference(scene: &Scene, camera: &Camera, sun: Sun) -> f32 {
    let mut gpu = gpu_of(scene);
    gpu.set_gi_reach(render::GiReach::FLOOR);
    gpu.set_sun(sun);
    mean(&gpu.render_reference(camera, 128))
}

/// A valley whose back wall is a coarse-level cliff at `cliff_x` Voxels on +x: the floor is rock
/// at level 0 and the cliff is solid level-4 bricks (128 Voxels each), so it costs thousands of
/// bricks instead of millions. The sun is 45 degrees up behind the cliff.
fn far_valley_wall(cliff_x: i32) -> Scene {
    let rock = material("rock");
    let mut store = BrickStore::new();
    store.build_lod(4);
    // Level-0 floor and low side walls around the origin.
    for x in -8..8 {
        for z in -8..8 {
            store.insert(BrickCoord([x, -1, z]), Brick::solid(rock));
        }
    }
    for y in 0..6 {
        for a in -8..8 {
            store.insert(BrickCoord([-8, y, a]), Brick::solid(rock));
            store.insert(BrickCoord([a, y, -8]), Brick::solid(rock));
            store.insert(BrickCoord([a, y, 7]), Brick::solid(rock));
        }
    }
    // The held air ancestors above the level-0 bricks, so the selection reaches them.
    let mut air = std::collections::BTreeSet::new();
    for x in -8..8 {
        for z in -8..8 {
            for y in [-1, 0, 1, 2, 3, 4, 5] {
                let mut c = BrickCoord([x, y, z]);
                for level in 1..=4 {
                    c = c.parent();
                    air.insert((level, c));
                }
            }
        }
    }
    for (level, coord) in air {
        store.insert_at(level, coord, Brick::AIR);
    }
    // The cliff, one level-4 brick thick at `cliff_brick` and high enough to shade the 45-degree
    // sun. The near one is wide enough to cover much of the floor's bounce hemisphere; the far one
    // keeps a similar angular width.
    let cliff_brick = cliff_x / 128;
    // The far cliff is low and wide so the whole wall stays within the ceiling's 3.3 km reach:
    // it blocks the low test sun and fills much of the floor's bounce hemisphere.
    let (height, across) = if cliff_brick > 300 {
        (156, 312)
    } else {
        (cliff_brick + 8, 63)
    };
    for y in 0..height {
        for z in -across..=across {
            store.insert_at(4, BrickCoord([cliff_brick, y, z]), Brick::solid(rock));
        }
    }
    let camera = [40.0, 24.0, 0.0];
    let bands = render::lod::Bands::with_d0(1000.0);
    let centre = [cliff_brick * 64, height * 64, 0];
    let radius = ((f64::from(centre[0]).powi(2)
        + f64::from(centre[1]).powi(2)
        + f64::from(across * 128).powi(2))
    .sqrt()
        + 3000.0)
        .ceil() as i32;
    let bound = render::scene::Bound { centre, radius };
    Scene::rings(&store, camera, bands, bound).expect("the far valley scene")
}

/// A valley under a cliff past the old 820 m reach is lit by the sky instead of the cliff at the
/// floor reach, and comes out brighter than the Reference; the machine's reach scales it down.
/// Measured on lavapipe at 64x36: the floor's reach is 3.26% brighter than the Reference, the
/// middle and ceiling 1.69% darker. The bound is 5% brighter at every tier, and within 2% at the
/// middle and ceiling (where the cliff is within the bounce's reach).
#[test]
fn a_valley_under_a_cliff_past_the_old_reach_is_not_brighter_than_the_reference() {
    let camera = Camera::looking_at([40.0, 24.0, 0.0], [-60.0, 14.0, 0.0]);
    let sun = Sun::new([1.0, 1.0, 0.0], 0.02).expect("a direction");
    let scene = far_valley_wall(16_896);
    let gpu_at = |reach| {
        let mut gpu = Offscreen::with_resolution(Resolution::native(64, 36), &scene).unwrap();
        gpu.use_legacy_light();
        gpu.set_flat_ambient(false);
        gpu.set_gi_reach(reach);
        gpu.set_sun(sun);
        gpu
    };
    let reference = mean(&gpu_at(render::GiReach::FLOOR).render_reference(&camera, 32));
    let mut primary = Vec::new();
    for reach in [
        render::GiReach::FLOOR,
        render::GiReach::MID,
        render::GiReach::CEILING,
    ] {
        let mut gpu = gpu_at(reach);
        for _ in 0..24 {
            gpu.render(&camera);
        }
        let frames: Vec<Image> = (0..2).map(|_| gpu.render(&camera)).collect();
        let got = frames.iter().map(mean).sum::<f32>() / 2.0;
        eprintln!(
            "valley {reach:?}: primary {got:.6} reference {reference:.6} ratio {:.4}%",
            (got / reference - 1.0) * 100.0
        );
        assert!(
            got <= 1.05 * reference,
            "{reach:?}: the valley floor is {got}, over 5% brighter than the Reference {reference}"
        );
        primary.push(got);
    }
    for got in &primary[1..] {
        assert!(
            (got / reference - 1.0).abs() < 0.02,
            "past the old reach the cliff is in reach: {got} against {reference}"
        );
        assert!(
            (got - reference).abs() < (primary[0] - reference).abs(),
            "the longer reach must not be further from the Reference: {got} and {reference} against {}",
            primary[0]
        );
    }
}

/// A cliff at 45 000 Voxels (2.25 km) is past both the 820 m floor and the 1.6 km middle: the
/// floor and middle miss it and come out brighter than the Reference, and only the ceiling reaches
/// all of it and stays within 2%. This separates the ceiling from the middle.
#[test]
fn a_cliff_past_the_middle_is_reached_only_by_the_ceiling() {
    let camera = Camera::looking_at([40.0, 24.0, 0.0], [-60.0, 14.0, 0.0]);
    let sun = Sun::new([1.0, 0.1, 0.0], 0.02).expect("a direction");
    let scene = far_valley_wall(45_000);
    let gpu_at = |reach| {
        let mut gpu = Offscreen::with_resolution(Resolution::native(64, 36), &scene).unwrap();
        gpu.use_legacy_light();
        gpu.set_flat_ambient(false);
        gpu.set_gi_reach(reach);
        gpu.set_sun(sun);
        gpu
    };
    let reference = mean(&gpu_at(render::GiReach::FLOOR).render_reference(&camera, 32));
    let mut primary = Vec::new();
    for reach in [
        render::GiReach::FLOOR,
        render::GiReach::MID,
        render::GiReach::CEILING,
    ] {
        let mut gpu = gpu_at(reach);
        for _ in 0..24 {
            gpu.render(&camera);
        }
        let frames: Vec<Image> = (0..2).map(|_| gpu.render(&camera)).collect();
        let got = frames.iter().map(mean).sum::<f32>() / 2.0;
        eprintln!(
            "cliff {reach:?}: primary {got:.6} reference {reference:.6} ratio {:.4}%",
            (got / reference - 1.0) * 100.0
        );
        primary.push(got);
    }
    assert!(
        primary[0] > 1.015 * reference,
        "the floor must miss the 2.25 km cliff: {} against {reference}",
        primary[0]
    );
    assert!(
        primary[1] > 1.015 * reference,
        "the middle (1.6 km) must miss the 2.25 km cliff: {} against {reference}",
        primary[1]
    );
    assert!(
        (primary[2] / reference - 1.0).abs() < 0.02,
        "the ceiling reaches the 2.25 km cliff: {} against {reference}",
        primary[2]
    );
    assert!(
        (primary[2] - reference).abs() < (primary[1] - reference).abs(),
        "the ceiling must be closer to the Reference than the middle: {} and {} against {reference}",
        primary[2],
        primary[1]
    );
}

/// The valley is in the shadow of a ridge `ridge_at` Voxels off. The sun's rays of Primary's GI
/// (`gi_fill`, which gives the cache the light of a surface the bounce landed on) must not stop at
/// the bounces' reach, or the shadowed walls and floor are lit by the sun in the cache and bounce it
/// into one another: the valley comes out brighter than the Reference's.
fn assert_far_ridges_shadow_is_held(ridge_at: i32, cone: f32) {
    let camera = Camera::looking_at([40.0, 24.0, 0.0], [-60.0, 14.0, 0.0]);
    let sun = Sun::new([1.0, 1.0, 0.0], cone).expect("a direction");
    let open_scene = valley_in_a_far_ridges_shadow(None, cone);
    let shaded_scene = valley_in_a_far_ridges_shadow(Some(ridge_at), cone);
    let open_r = valley_reference(&open_scene, &camera, sun);
    let shaded_r = valley_reference(&shaded_scene, &camera, sun);
    // The sun is what lights the open floor, and the ridge takes it away.
    assert!(
        open_r > 1.5 * shaded_r,
        "the ridge shades: {open_r} against {shaded_r}"
    );
    // Both are as the Reference has them, at the floor's reach and at the ceiling's: the open
    // one (no cap in the way) and the shaded one.
    for reach in [render::GiReach::FLOOR, render::GiReach::CEILING] {
        let open_p = valley_primary(&open_scene, &camera, sun, reach);
        let shaded_p = valley_primary(&shaded_scene, &camera, sun, reach);
        eprintln!(
            "ridge {ridge_at} reach {reach:?}: open {open_p} against {open_r}, shaded {shaded_p} against {shaded_r}"
        );
        assert!(
            (open_p / open_r - 1.0).abs() < 0.08,
            "open at {reach:?}: {open_p} against {open_r}"
        );
        assert!(
            (shaded_p / shaded_r - 1.0).abs() < 0.015,
            "in the ridge's shadow at {reach:?}: Primary {shaded_p}, the Reference's {shaded_r}"
        );
    }
}

#[test]
fn a_far_ridges_shadow_is_not_lit_by_the_bounce_as_if_the_sun_were_open() {
    // 17 000 Voxels: 850 m, past the 820 m that the bounces reach.
    assert_far_ridges_shadow_is_held(17_000, 0.02);
}

#[test]
fn a_ridge_near_the_end_of_the_suns_reach_still_shades_the_valley_for_the_bounce() {
    // The slab is 44 000 Voxels along +x and as high, 62 200 Voxels (3.1 km) along the sun's ray, which
    // is within its reach (`GI_SUN_REACH`, 65 536 Voxels, 3.3 km). What is further than that is lit
    // as if open in the cache, which ADR 0005 names; this holds the reach itself.
    assert_far_ridges_shadow_is_held(44_000, 0.01);
}

/// The active backend chooses the default reach: the compute tracer is the floor even on a big
/// CPU machine, and a pin survives the tracer being rebuilt for a backend change.
#[test]
fn the_reach_follows_the_active_backend_and_a_pin_survives_a_rebuild() {
    let scene = Scene::default();
    let resolution = Resolution::native(8, 8);
    let mut gpu = Offscreen::without_ray_queries(resolution, &scene, RtBackend::Hardware).unwrap();
    assert_eq!(gpu.rt().active, RtBackend::Compute);
    assert_eq!(gpu.gi_reach(), render::GiReach::FLOOR);
    gpu.set_gi_reach(render::GiReach::CEILING);
    assert_eq!(gpu.gi_reach(), render::GiReach::CEILING);
    gpu.set_backend(&scene, RtBackend::Compute).unwrap();
    assert_eq!(gpu.gi_reach(), render::GiReach::CEILING);
}

#[test]
fn a_pillar_passed_at_speed_does_not_ghost_in_noisy_gi() {
    // The fast version of the pillar test above: 1.2 Voxels a frame, 6 frames, across the pillar's
    // front in the lamp-lit room. The wall behind the pillar must not carry the pillar's light
    // after it passes: the frame is close to the view it is of and far from the first view. With
    // the upscaler's history carried on the same surface and clamped only by the wide still-view
    // slack (before #399's fix), the frame is 154 from its view; with the history depth check and
    // the fast-motion history shortened, it is 43 (the first view is 705 away).
    let scene = pillared_room();
    let (now, old) = strafe_errors_at(&scene, 1.2, 6);
    eprintln!("fast strafe past a pillar: {now:.1} from its view, {old:.1} from the first");
    assert!(
        now < 80.0,
        "the frame is {now} from its view (was 154 before the ghosting fix)"
    );
}

#[test]
fn a_slow_strafe_past_a_close_pillar_does_not_ghost_the_wall_behind_it() {
    // A strafe at 0.4 Voxels a frame at 160x90: the close pillar (about 2.1 output pixels a
    // frame) passes the wall behind it, which moves only about 0.85 pixels a frame (under the
    // first fix's 2-pixel per-pixel gate, so it was a no-op there). The wall must not carry the
    // pillar's light: main's upscaler gave 104.80 from its view; this head gives 52.76.
    let scene = pillared_room();
    let (now, old) = strafe_errors_at(&scene, 0.4, STRAFE_FRAMES);
    eprintln!("slow strafe past a pillar: {now:.2} from its view, {old:.2} from 8 frames back");
    assert!(
        now < 75.0,
        "the frame is {now} from its view (was 104.80 before the neighbourhood fix)"
    );
}
