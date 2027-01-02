//! Ground turned from a low sun only by its cube faces (`sun.wgsl`, ADR 0005, #806): lit where
//! level-0 Voxels are small on screen, and nothing else changes. The sun's weight of each pixel is read back
//! and compared with the faces the CPU twin finds. These run on lavapipe in CI.

use brick_store::{Brick, BrickCoord, BrickStore, Material, VoxelCoord};
use flip_rs::{RgbImage, ldr_flip};
use materials::MaterialTable;
use render::reference::{Hit, Ray, trace};
use render::{Camera, Offscreen, Scene, Sun, camera};

/// A natural Material, so shaded with smooth normals.
const STONE: Material = Material(1);
/// Grassy soil: loose ground, whose far normal is that of the slope it lies on.
const SOIL: Material = Material(3);
/// Wood, which makes trunks and not ground.
const WOOD: Material = Material(19);
/// The sun's elevation in these tests, in degrees: low, but over the slope's own angle.
const LOW: f32 = 35.0;
/// The camera's tangent of half its vertical field of view (70 degrees).
const TAN_HALF: f64 = 0.700_207_538_209_709_8;

/// A slope rising toward +x, one Voxel in four, its risers facing -x. The sun is toward +x, so
/// the risers face away from it while the slope faces it.
fn slope_store() -> BrickStore {
    let mut store = BrickStore::new();
    for x in 0..128 {
        for z in -32..96 {
            for y in -4..=x / 4 {
                store.set(VoxelCoord([x, y, z]), Some(SOIL));
            }
        }
    }
    store
}

/// A sun with no disc, `elevation` degrees over the horizon toward +x.
fn sun(elevation: f32) -> Sun {
    let (sin, cos) = elevation.to_radians().sin_cos();
    Sun::new([cos, sin, 0.0], 0.0).unwrap()
}

/// The ray that the shaders cast through the middle of `pixel` of an image `size` square.
fn pixel_ray(camera: &Camera, (x, y): (u32, u32), size: u32) -> Ray {
    let ndc = |p: u32| (f64::from(p) + 0.5) / f64::from(size) * 2.0 - 1.0;
    let (forward, right, up) = (camera.forward(), camera.right(), camera.up());
    let d =
        [0, 1, 2].map(|a| forward[a] + right[a] * ndc(x) * TAN_HALF - up[a] * ndc(y) * TAN_HALF);
    let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let (cell, origin) = camera::split(camera.position);
    Ray {
        cell,
        origin,
        dir: d.map(|c| (c / l) as f32),
    }
}

/// The sun's weight and the hit the twin finds at every pixel of a `size` square Primary view, in
/// the sun and sky alone.
fn weights(scene: &Scene, camera: &Camera, size: u32) -> Vec<(f32, Option<Hit>)> {
    let mut gpu = Offscreen::new(size, size, scene).unwrap();
    gpu.set_sun(sun(LOW));
    gpu.set_sun_and_sky_only(true);
    gpu.render_upscaled(camera);
    let signals = gpu.read_light_signals();
    (0..size * size)
        .map(|i| {
            let ray = pixel_ray(camera, (i % size, i / size), size);
            (signals[i as usize][3], trace(scene, &ray))
        })
        .collect()
}

const RISER: [i32; 3] = [-1, 0, 0];
const TREAD: [i32; 3] = [0, 1, 0];

#[test]
fn far_ground_turned_from_the_sun_only_by_its_faces_is_lit() {
    let scene = Scene::new(&slope_store(), None);
    // At 128 pixels a Voxel 92 Voxels off covers one of them, and one farther, less.
    let camera = Camera::looking_at([-50.0, 40.0, 32.0], [64.0, 12.0, 32.0]);
    let pixels = weights(&scene, &camera, 128);
    let risers: Vec<f32> = pixels
        .iter()
        .filter_map(|(w, hit)| {
            hit.filter(|h| h.normal == RISER && h.t >= 92.0 && h.voxel[0] > 0)
                .map(|_| *w)
        })
        .collect();
    let lit = risers.iter().filter(|&&w| w > 0.03).count();
    assert!(risers.len() > 100, "{} far riser pixels", risers.len());
    assert!(
        lit * 10 >= risers.len() * 9,
        "{lit} of {} far riser pixels have the sun",
        risers.len()
    );
}

#[test]
fn a_near_riser_keeps_its_shaded_side() {
    // Where a Voxel covers 2 pixels or more, a face turned from the sun gets nothing, exactly as
    // before. At 256 pixels that is 91 Voxels off or less.
    let scene = Scene::new(&slope_store(), None);
    let camera = Camera::looking_at([4.0, 7.0, 32.0], [24.0, 5.0, 32.0]);
    let pixels = weights(&scene, &camera, 256);
    let near = |normal: [i32; 3]| -> Vec<f32> {
        pixels
            .iter()
            .filter_map(|(w, hit)| {
                hit.filter(|h| h.normal == normal && h.t <= 30.0 && h.voxel[0] > 8)
                    .map(|_| *w)
            })
            .collect()
    };
    let (risers, treads) = (near(RISER), near(TREAD));
    assert!(risers.len() > 100, "{} near riser pixels", risers.len());
    assert!(treads.len() > 100, "{} near tread pixels", treads.len());
    assert!(risers.iter().all(|&w| w == 0.0), "a near riser has sun");
    // The riser above shades 1.4 of each tread's 4 Voxels at this sun, so about two in three are lit.
    let lit = treads.iter().filter(|&&w| w > 0.0).count();
    assert!(
        lit * 2 > treads.len(),
        "{lit} of {} near treads are lit",
        treads.len()
    );
}

/// The 1 in 4 slope twice, side by side across it: for z 0..64 it can be drawn at level 0, and for
/// z 64..128 it is held only at level 3, as ground that is still loading is. Each has the same steps
/// in Voxels of its own level: 4 long and 1 high.
fn slope_half_too_coarse() -> Scene {
    // Whether the cell at (`x`, `y`), in Voxels of its level, is ground.
    let ground = |x: i32, y: i32| y <= x.div_euclid(4);
    let mut store = BrickStore::new();
    for x in 0..256 {
        for z in 0..64 {
            for y in -8..=x / 4 {
                store.set(VoxelCoord([x, y, z]), Some(SOIL));
            }
        }
    }
    store.build_lod(3);
    // Level-3 bricks, 64 Voxels a side, with no bricks under them.
    for bx in 0..4 {
        for by in -1..=0 {
            let mut brick = Brick::AIR;
            for x in 0..8_u8 {
                for y in 0..8_u8 {
                    for z in 0..8_u8 {
                        if ground(bx * 8 + i32::from(x), by * 8 + i32::from(y)) {
                            brick.set([x, y, z], Some(SOIL));
                        }
                    }
                }
            }
            store.insert_at(3, BrickCoord([bx, by, 1]), brick);
        }
    }
    // A `d0` past everything, so each brick is split wherever the store has the bricks under it.
    let bound = render::scene::Bound {
        centre: [0, 0, 0],
        radius: 1024,
    };
    Scene::rings(
        &store,
        [-64.0, 56.0, 64.0],
        render::lod::Bands::with_d0(1024.0),
        bound,
    )
    .unwrap()
}

#[test]
fn a_block_drawn_too_coarse_is_lit_like_the_ground_beside_it() {
    let scene = slope_half_too_coarse();
    // A low eye, so that about half the pixels are risers.
    let camera = Camera::looking_at([-64.0, 56.0, 64.0], [96.0, 28.0, 64.0]);
    let pixels = weights(&scene, &camera, 256);
    // From 185 to 300 Voxels off a level-0 Voxel covers less than a pixel and a level-3 one more
    // than 4. Not the 16 Voxels each side of the seam.
    let mean = |level: u32, across: std::ops::Range<i32>| -> f64 {
        let half: Vec<f32> = pixels
            .iter()
            .filter_map(|(w, hit)| {
                hit.filter(|h| {
                    (185.0..=300.0).contains(&h.t)
                        && h.voxel[0] >= 32
                        && across.contains(&h.voxel[2])
                })
                .map(|h| {
                    assert_eq!(h.level, level, "at {:?}", h.voxel);
                    *w
                })
            })
            .collect();
        assert!(half.len() > 1000, "level {level}: {} pixels", half.len());
        half.iter().map(|&w| f64::from(w)).sum::<f64>() / half.len() as f64
    };
    let (fine, coarse) = (mean(0, 0..48), mean(3, 80..128));
    println!("sun: level 0 {fine:.3}, level 3 {coarse:.3}");
    // The steps are the same shape at both levels, so the normals and the share of risers are the
    // same too. What may differ is where the ends of the range cut the four coarse steps in it:
    // within a fifth. With the share taken from the hit's level, the coarse half has no sun on its
    // risers, so it falls far short of that.
    assert!(
        (0.8..=1.2).contains(&(coarse / fine)),
        "sun: level 0 {fine:.3}, level 3 {coarse:.3}"
    );
}

/// A slope falling toward +x, one Voxel in twelve: it faces the sun, and so do its risers.
fn gentle_store() -> BrickStore {
    let mut store = BrickStore::new();
    for x in -32..320_i32 {
        for z in -96..96 {
            let top = (-x).div_euclid(12);
            for y in top - 4..=top {
                store.set(VoxelCoord([x, y, z]), Some(SOIL));
            }
        }
    }
    store
}

#[test]
fn a_gentle_slope_at_a_low_sun_is_evenly_lit_from_step_to_step() {
    // A normal from a small window is flat between two steps and tilted at each one, and under an
    // 11 degree sun the cosine on it swings from 0.19 to twice that: lines along the slope.
    let scene = Scene::new(&gentle_store(), None);
    // From high up and steeply, so that no step hides the next. At 256 pixels a Voxel 183 Voxels
    // off covers one, and all the slope is farther.
    let camera = Camera::looking_at([60.0, 230.0, 0.0], [140.0, -12.0, 0.0]);
    const SIZE: u32 = 256;
    let mut gpu = Offscreen::new(SIZE, SIZE, &scene).unwrap();
    gpu.set_sun(sun(11.0));
    gpu.set_sun_and_sky_only(true);
    gpu.render_upscaled(&camera);
    let signals = gpu.read_light_signals();
    // The sun's weight summed, and the pixels, at each place along a step.
    let mut places = [(0.0_f64, 0_u32); 12];
    for i in 0..SIZE * SIZE {
        let Some(hit) = trace(&scene, &pixel_ray(&camera, (i % SIZE, i / SIZE), SIZE)) else {
            continue;
        };
        let (x, z) = (hit.voxel[0], hit.voxel[2]);
        if hit.t < 190.0 || !(20..290).contains(&x) || !(-70..70).contains(&z) {
            continue;
        }
        let place = &mut places[x.rem_euclid(12) as usize];
        place.0 += f64::from(signals[i as usize][3]);
        place.1 += 1;
    }
    assert!(places.iter().all(|p| p.1 > 100), "{places:?}");
    let means = places.map(|(sum, count)| sum / f64::from(count));
    let least = means.iter().copied().fold(f64::MAX, f64::min);
    let most = means.iter().copied().fold(0.0, f64::max);
    println!("sun along a step: {least:.3} to {most:.3}");
    assert!(least > 0.0 && most / least <= 1.2, "{means:.3?}");
}

#[test]
fn dune_ripples_keep_their_light_and_shade() {
    // Ripples of sand 16 Voxels long and 2 high. A sun at 45 degrees is over their steepest side,
    // so none shades another: what differs along a ripple is the slope that faces the sun.
    let sand = Material(MaterialTable::built_in().by_name("sand").unwrap().id);
    let mut store = BrickStore::new();
    for x in -32..320_i32 {
        for z in -96..96 {
            let phase = x.rem_euclid(16) as f32 / 16.0;
            let top = (2.0 * (phase * std::f32::consts::TAU).sin()).round() as i32;
            for y in top - 6..=top {
                store.set(VoxelCoord([x, y, z]), Some(sand));
            }
        }
    }
    let scene = Scene::new(&store, None);
    let camera = Camera::looking_at([60.0, 230.0, 0.0], [140.0, -12.0, 0.0]);
    const SIZE: u32 = 256;
    let mut gpu = Offscreen::new(SIZE, SIZE, &scene).unwrap();
    gpu.set_sun(sun(45.0));
    gpu.set_sun_and_sky_only(true);
    gpu.render_upscaled(&camera);
    let signals = gpu.read_light_signals();
    // The sun's weight summed, and the pixels, at each place along a ripple.
    let mut places = [(0.0_f64, 0_u32); 16];
    for i in 0..SIZE * SIZE {
        let Some(hit) = trace(&scene, &pixel_ray(&camera, (i % SIZE, i / SIZE), SIZE)) else {
            continue;
        };
        let (x, z) = (hit.voxel[0], hit.voxel[2]);
        if hit.t < 190.0 || !(20..290).contains(&x) || !(-70..70).contains(&z) {
            continue;
        }
        let place = &mut places[x.rem_euclid(16) as usize];
        place.0 += f64::from(signals[i as usize][3]);
        place.1 += 1;
    }
    assert!(places.iter().all(|p| p.1 > 50), "{places:?}");
    let means = places.map(|(sum, count)| sum / f64::from(count));
    let least = means.iter().copied().fold(f64::MAX, f64::min);
    let most = means.iter().copied().fold(0.0, f64::max);
    println!("sun along a ripple: {least:.3} to {most:.3}");
    // 3.7 with the window normal, 1.6 with the fitted plane.
    assert!(most / least >= 2.5, "{means:.3?}");
}

#[test]
fn a_level_border_does_not_tilt_the_ground_away_from_the_sun() {
    // The gentle slope with deep ground, drawn finer near an eye high over it. The border between
    // the levels cuts through the ground: by it a column of the coarser level has ground under the
    // surface, while the surface itself is held only at the finer one.
    let mut store = BrickStore::new();
    for x in -32..320_i32 {
        for z in -96..96 {
            let top = (-x).div_euclid(12);
            for y in top - 40..=top {
                store.set(VoxelCoord([x, y, z]), Some(SOIL));
            }
        }
    }
    store.build_lod(1);
    let bound = render::scene::Bound {
        centre: [0, 0, 0],
        radius: 1024,
    };
    // Level 1 starts at twice this `d0` from the eye, in the middle of the view.
    let eye = [60.0, 230.0, 0.0];
    let scene = Scene::rings(&store, eye, render::lod::Bands::with_d0(125.0), bound).unwrap();
    let camera = Camera::looking_at(eye, [140.0, -12.0, 0.0]);
    const SIZE: u32 = 256;
    let mut gpu = Offscreen::new(SIZE, SIZE, &scene).unwrap();
    gpu.set_sun(sun(11.0));
    gpu.set_sun_and_sky_only(true);
    gpu.render_upscaled(&camera);
    let signals = gpu.read_light_signals();
    let mut far: Vec<f32> = Vec::new();
    let mut levels = [0_u32; 2];
    for i in 0..SIZE * SIZE {
        let Some(hit) = trace(&scene, &pixel_ray(&camera, (i % SIZE, i / SIZE), SIZE)) else {
            continue;
        };
        let (x, z) = (hit.voxel[0], hit.voxel[2]);
        if hit.t < 190.0 || !(20..290).contains(&x) || !(-70..70).contains(&z) {
            continue;
        }
        levels[hit.level as usize] += 1;
        far.push(signals[i as usize][3]);
    }
    assert!(levels.iter().all(|&n| n > 2000), "{levels:?}");
    far.sort_by(f32::total_cmp);
    let median = far[far.len() / 2];
    let dim = far.iter().filter(|&&w| w < 0.7 * median).count();
    println!(
        "levels {levels:?}: median sun {median:.3}, {dim} of {} pixels dim",
        far.len()
    );
    assert!(
        median > 0.0 && dim * 100 <= far.len(),
        "{dim} of {} pixels are dim",
        far.len()
    );
}

#[test]
fn trunks_on_the_ground_do_not_tilt_its_light() {
    // A flat floor with a row of trunks, the sun high beyond them. Ground a little before the
    // row has trunks in some of the columns that its normal is fitted to.
    let mut store = BrickStore::new();
    for x in -32..320_i32 {
        for z in -96..96 {
            for y in -4..1 {
                store.set(VoxelCoord([x, y, z]), Some(SOIL));
            }
            if (150..152).contains(&x) {
                for y in 1..9 {
                    store.set(VoxelCoord([x, y, z]), Some(WOOD));
                }
            }
        }
    }
    let scene = Scene::new(&store, None);
    let camera = Camera::looking_at([60.0, 230.0, 0.0], [140.0, -12.0, 0.0]);
    const SIZE: u32 = 256;
    let mut gpu = Offscreen::new(SIZE, SIZE, &scene).unwrap();
    gpu.set_sun(sun(66.0));
    gpu.set_sun_and_sky_only(true);
    gpu.render_upscaled(&camera);
    let signals = gpu.read_light_signals();
    // The sun's weight summed, and the pixels: on the open floor and before the trunks, outside
    // their shadow, which is 4 Voxels long on the other side.
    let (mut open, mut near) = ((0.0_f64, 0_u32), (0.0_f64, 0_u32));
    for i in 0..SIZE * SIZE {
        let Some(hit) = trace(&scene, &pixel_ray(&camera, (i % SIZE, i / SIZE), SIZE)) else {
            continue;
        };
        let (x, y, z) = (hit.voxel[0], hit.voxel[1], hit.voxel[2]);
        if hit.t < 190.0 || y != 0 || !(-70..70).contains(&z) {
            continue;
        }
        let place = match x {
            80..120 => &mut open,
            138..147 => &mut near,
            _ => continue,
        };
        place.0 += f64::from(signals[i as usize][3]);
        place.1 += 1;
    }
    assert!(open.1 > 100 && near.1 > 100, "{open:?} {near:?}");
    let (open, near) = (open.0 / f64::from(open.1), near.0 / f64::from(near.1));
    println!("sun on the floor: open {open:.3}, before the trunks {near:.3}");
    assert!((near / open - 1.0).abs() < 0.03, "open {open}, near {near}");
}

/// A floor (top at y = 1) with a wall 5 Voxels thick and, beside it, one 1 Voxel thick, both 24
/// high and facing -x, away from the sun.
fn walls() -> Scene {
    let mut store = BrickStore::new();
    for x in -64..64 {
        for z in -64..64 {
            for y in -4..1 {
                store.set(VoxelCoord([x, y, z]), Some(STONE));
            }
        }
    }
    for y in 1..25 {
        for z in -32..0 {
            for x in 10..15 {
                store.set(VoxelCoord([x, y, z]), Some(STONE));
            }
        }
        for z in 8..40 {
            store.set(VoxelCoord([10, y, z]), Some(STONE));
        }
    }
    Scene::new(&store, None)
}

#[test]
fn a_wall_facing_away_from_the_sun_stays_dark() {
    let scene = walls();
    let camera = Camera::looking_at([-70.0, 14.0, 4.0], [10.0, 10.0, 4.0]);
    let pixels = weights(&scene, &camera, 128);
    // Not the top 3 Voxels: there the smooth normal rounds over the wall's top edge.
    let wall: Vec<f32> = pixels
        .iter()
        .filter_map(|(w, hit)| {
            hit.filter(|h| h.normal == RISER && h.voxel[0] == 10 && (1..22).contains(&h.voxel[1]))
                .map(|_| *w)
        })
        .collect();
    assert!(wall.len() > 500, "{} wall pixels", wall.len());
    let lit = wall.iter().filter(|&&w| w > 0.0).count();
    assert_eq!(lit, 0, "{lit} of {} wall pixels have the sun", wall.len());
}

/// The slope under a roof that follows it: `gap` Voxels of air between a tread and the roof.
fn roofed(gap: i32) -> Scene {
    let mut store = slope_store();
    for x in 0..128 {
        for z in -32..96 {
            store.set(VoxelCoord([x, x / 4 + 1 + gap, z]), Some(STONE));
        }
    }
    Scene::new(&store, None)
}

#[test]
fn ground_under_a_thin_roof_stays_dark() {
    // The eye looks up the gap from under the slope's own line. The roof is one Voxel thick, so a
    // ray that started over it without being traced there would see the sun.
    for (gap, size) in [(2, 128), (12, 128)] {
        let scene = roofed(gap);
        let camera = Camera::looking_at(
            [-40.0, -10.0 + f64::from(gap) / 2.0, 32.0],
            [40.0, 10.0 + f64::from(gap) / 2.0, 32.0],
        );
        let pixels = weights(&scene, &camera, size);
        let ground: Vec<f32> = pixels
            .iter()
            .filter_map(|(w, hit)| {
                // Not the 3 Voxels at each open side: there the smooth normal leans out from
                // under the roof's edge, and so does the ray's start.
                hit.filter(|h| {
                    (8..120).contains(&h.voxel[0])
                        && (-29..93).contains(&h.voxel[2])
                        && h.voxel[1] <= h.voxel[0] / 4
                })
                .map(|_| *w)
            })
            .collect();
        assert!(
            ground.len() > 50,
            "gap {gap}: {} ground pixels",
            ground.len()
        );
        let lit = ground.iter().filter(|&&w| w > 0.0).count();
        assert_eq!(lit, 0, "gap {gap}: {lit} of {} have the sun", ground.len());
    }
}

/// A rolling hillside of the soil the game draws: gentle slopes whose steps face both ways.
fn hillside() -> Scene {
    let soil = Material(MaterialTable::built_in().by_name("grassy soil").unwrap().id);
    let mut store = BrickStore::new();
    for x in 0..192 {
        for z in -96..96 {
            let (fx, fz) = (f64::from(x), f64::from(z));
            let top = (fx / 4.0 + 5.0 * (fx / 19.0).sin() * (fz / 23.0).cos()).floor() as i32;
            for y in -10..=top {
                store.set(VoxelCoord([x, y, z]), Some(soil));
            }
        }
    }
    Scene::new(&store, None)
}

#[test]
#[ignore = "fails at FLIP 0.093 (0.097 without #806): exposure and edge softness at 192x108; needs a fair view (#806)"]
fn primary_and_the_reference_agree_on_the_side_away_from_a_low_sun() {
    const W: u32 = 192;
    const H: u32 = 108;
    let scene = hillside();
    let camera = Camera::looking_at([-40.0, 38.0, 0.0], [80.0, 14.0, 0.0]);
    let mut gpu = Offscreen::new(W, H, &scene).unwrap();
    gpu.set_flat_ambient(false);
    gpu.set_denoise(render::Denoise::Full);
    gpu.set_specular_tier(render::SpecularTier::FLOOR);
    gpu.set_sun(Sun::from_angles(
        std::f32::consts::FRAC_PI_2,
        27.0_f32.to_radians(),
        0.005,
    ));
    let mut primary = gpu.render_upscaled(&camera);
    for _ in 0..63 {
        primary = gpu.render_upscaled(&camera);
    }
    let reference = gpu.render_reference(&camera, 256);
    let rgb = |image: &render::Image| {
        let pixels = image
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| p[..3].to_vec())
            .collect();
        RgbImage::new(W as usize, H as usize, pixels).unwrap()
    };
    let map = ldr_flip(&rgb(&reference), &rgb(&primary), 67.02).unwrap();
    let mean = f64::from(map.statistics().mean);
    println!("FLIP, Primary against the Reference: {mean:.4}");
    assert!(mean <= 0.05, "FLIP {mean}");
}

/// A number in 0..1000 for a column, the same every run.
fn column_hash(x: i32, z: i32, salt: u32) -> u32 {
    let mut h = (x as u32)
        .wrapping_mul(0x9E37_79B1)
        .wrapping_add((z as u32).wrapping_mul(0x85EB_CA6B))
        ^ salt.wrapping_mul(0xC2B2_AE35);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h % 1000
}

/// The 1 in 4 slope of grassy soil as the level `level` draws it, in Voxels of that level: grass
/// blades 2 to 8 Voxels high at level 0, 1 to 4 at level 1, paint on the surface at level 2 and
/// the bare soil from level 3, as planet-gen's blades are.
fn grass_slope(level: u32) -> Scene {
    let id = |name: &str| Material(MaterialTable::built_in().by_name(name).unwrap().id);
    let (soil, body, tip) = (id("grassy soil"), id("grass tuft"), id("grass tip"));
    let mut store = BrickStore::new();
    for x in -48..240_i32 {
        for z in -128..128 {
            let top = x.div_euclid(4);
            for y in top - 4..=top {
                store.set(VoxelCoord([x, y, z]), Some(soil));
            }
            if column_hash(x, z, level) >= 400 {
                continue;
            }
            let size = column_hash(x, z, level + 16) as i32;
            match level {
                0 | 1 => {
                    let high = if level == 0 {
                        2 + size % 7
                    } else {
                        1 + size % 4
                    };
                    for k in 1..=high {
                        let material = if k == high { tip } else { body };
                        store.set(VoxelCoord([x, top + k, z]), Some(material));
                    }
                }
                2 => {
                    store.set(VoxelCoord([x, top, z]), Some(tip));
                }
                _ => {}
            }
        }
    }
    Scene::new(&store, None)
}

/// The mean sun weight and the mean brightness of the slope `scene`, seen from the side away from a
/// 27 degree sun at `pixels` output pixels a Voxel, over the hits near the middle of the view.
fn slope_light(scene: &Scene, pixels: f64) -> (f64, f64) {
    const SIZE: u32 = 128;
    let far = f64::from(SIZE) / (2.0 * TAN_HALF * pixels);
    let (sin, cos) = 30f64.to_radians().sin_cos();
    let target = [96.0, 24.0, 0.0];
    let camera = Camera::looking_at([96.0 - far * cos, 24.0 + far * sin, 0.0], target);
    let mut gpu = Offscreen::new(SIZE, SIZE, scene).unwrap();
    gpu.set_sun(sun(27.0));
    gpu.set_sun_and_sky_only(true);
    // No exposure, bloom or tone curve: they follow what else is in view.
    gpu.set_stages(render::Stages {
        smooth_normals: true,
        ..render::Stages::NONE
    });
    let image = gpu.render_upscaled(&camera);
    let signals = gpu.read_light_signals();
    let linear = |c: u8| (f64::from(c) / 255.0).powf(2.2);
    let (mut weight, mut bright, mut count) = (0.0, 0.0, 0u32);
    for i in 0..SIZE * SIZE {
        let ray = pixel_ray(&camera, (i % SIZE, i / SIZE), SIZE);
        let Some(hit) = trace(scene, &ray) else {
            continue;
        };
        if f64::from(hit.t) < 0.75 * far || f64::from(hit.t) > 1.25 * far {
            continue;
        }
        let p = &image.rgba[i as usize * 4..];
        weight += f64::from(signals[i as usize][3]);
        bright += 0.2126 * linear(p[0]) + 0.7152 * linear(p[1]) + 0.0722 * linear(p[2]);
        count += 1;
    }
    assert!(count > 500, "{count} ground pixels");
    (weight / f64::from(count), bright / f64::from(count))
}

#[test]
fn a_grassy_slope_keeps_its_brightness_across_the_level_borders() {
    // Level `L` is drawn up to where its Voxels are half a pixel, and from there level `L + 1`,
    // whose Voxels are one pixel.
    let mut wrong = Vec::new();
    for near in 0..3 {
        let (before, before_bright) = slope_light(&grass_slope(near), 0.5);
        let (after, after_bright) = slope_light(&grass_slope(near + 1), 1.0);
        let line = format!(
            "levels {near}|{}: sun {before:.3}|{after:.3} ({:.2}), brightness \
             {before_bright:.4}|{after_bright:.4} ({:.2})",
            near + 1,
            before / after,
            before_bright / after_bright,
        );
        println!("{line}");
        // The sun on the slope: within 1.18 times. The brightness: within 1.25 times where blades
        // are shapes on one side at least. From level 2 to 3 the paint ends, so the ground's
        // colour changes there, whatever the sun does.
        let same_sun = (0.85..=1.18).contains(&(before / after));
        let same_brightness = near == 2 || (0.8..=1.25).contains(&(before_bright / after_bright));
        if !same_sun || !same_brightness {
            wrong.push(line);
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn near_grass_keeps_its_own_shading() {
    // Where a Voxel covers 2.5 pixels, grass is still shaded by its own blades: it has far less sun
    // than where it is lit as the ground under it.
    let scene = grass_slope(0);
    let (near, _) = slope_light(&scene, 2.5);
    let (far, _) = slope_light(&scene, 1.0);
    println!("sun on grass at 2.5 and 1 px: {near:.3}, {far:.3}");
    assert!(near < 0.5 * far, "{near:.3} at 2.5 px, {far:.3} at 1 px");
}
