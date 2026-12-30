//! The landscape golden (#166): three fixed views of the Planet's ground from the Spawn, on the
//! ground, 500 m up and 20 km up, rendered offscreen on lavapipe and compared with the approved
//! PNGs in `bins/client/golden/`. They are for judging the detail that the generator adds to the
//! map (ADR 0008): the ground that is made of it at the scale of a person, of a hill and of a
//! region.
//!
//! The views are from the steepest land near the Spawn, looking down the way it falls away, so
//! that there is relief to see (see `site`). The renderer shades a Voxel by the face of it that
//! the ray hits and the sun's angle to that face, and varies its colour from Voxel to Voxel: it has
//! no smooth normals, so a slope shows as steps of faces and as the changes of the ground's
//! Material, and gentle ground, whose Voxel tops all face up, shows as one tone.
//!
//! The Planet is the test Planet (`TEST_RADIUS`, 40 km, on a map of `TEST_MAP_SIZE` texels, which
//! has the real Planet's texel and so its detail). On a mismatch the test writes the new images
//! to the temp folder and says where; `UPDATE_GOLDEN=1 cargo test -p client --bin client
//! landscape` approves them.

use std::path::{Path, PathBuf};

use brick_store::{BrickStore, VOXELS_PER_METRE};
use planet_gen::planet::{Planet, tangents};
use planet_gen::world_map::{TEST_MAP_SIZE, TEST_RADIUS, WorldMap};
use render::lod::Bands;
use render::{Image, Offscreen};

use super::caves::fill;
use super::path::{CameraPath, Keyframe};
use super::write_png;

const WIDTH: u32 = 512;
const HEIGHT: u32 = 288;
/// Voxels at which a Voxel of level 0 covers a pixel of a 512x288 view at 70 degrees: 10.3 m.
const D0: f64 = 205.0;
/// The ring of level 0 about the Spawn: 40 m.
const RING: i32 = (40.0 * VOXELS_PER_METRE) as i32;
/// Where the Guard begins: the levels above are held, the ones below are loaded as asked.
const GUARD_FIRST: usize = crate::loader::GUARD_FIRST + 2;
/// The mean squared error, over the colour channels, that a Mesa version's rounding may add.
const MAX_MSE: f64 = 4.0;

fn unit_length(a: [f64; 3]) -> f64 {
    a.iter().map(|c| c * c).sum::<f64>().sqrt()
}

fn unit(a: [f64; 3]) -> [f64; 3] {
    a.map(|c| c / unit_length(a))
}

/// The views: a name, how high above the ground the camera is in metres, and how far it looks
/// down, in degrees.
const VIEWS: [(&str, f64, f64); 3] = [
    ("ground", 2.0, 4.0),
    ("500m", 500.0, 22.0),
    ("20km", 20_000.0, 40.0),
];

/// The steepest that the site's ground may be, in degrees over 20 m: the eroded ground has walls
/// of 70 degrees and more (canyon rims, #291), and a camera that stands at the top of one sees
/// sky and a far plain, not ground with relief in it.
const MAX_SLOPE_DEGREES: f64 = 45.0;

/// How far the ground falls, in Voxels, in the steepest of four directions 20 m from `at`.
fn drop(planet: &Planet, at: [f64; 3]) -> f64 {
    let (ahead, aside) = tangents(unit(at));
    let step = 20.0 * VOXELS_PER_METRE;
    let height = planet.ground_height(at);
    [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)]
        .into_iter()
        .map(|(s, t)| {
            let to: [f64; 3] =
                std::array::from_fn(|a| at[a] + (ahead[a] * s + aside[a] * t) * step);
            height - planet.ground_height(to)
        })
        .fold(f64::MIN, f64::max)
}

/// Where the views are from: the steepest land of the Planet, and the way to look from there.
/// The site is picked from the ground itself, since a view of ground that is all one gentle slope
/// has nothing to show: of the map's texels that are land 40 m or more above the sea, the one whose
/// ground falls most in 20 m (taken at the texel's middle and at a lattice of 49 points 40 m
/// apart around it, since the detail's relief is finer than a texel), and then the steepest of
/// that lattice, neither steeper than [`MAX_SLOPE_DEGREES`]. The way is the one of sixteen along which the ground falls away from the site
/// (the lowest mean height over the next 0.4 to 3 km, with land the whole way), so that the ground
/// recedes below the camera to the horizon and the camera does not face the hill it is on.
fn site(planet: &Planet) -> ([f64; 3], [f64; 3]) {
    let too_steep =
        |fall: f64| (fall / (20.0 * VOXELS_PER_METRE)).atan().to_degrees() > MAX_SLOPE_DEGREES;
    let map = planet.map();
    let mut best = (f64::MIN, [0.0; 3]);
    for face in 0..6 {
        for j in 0..map.size() {
            for i in 0..map.size() {
                let texel = map.texel(face, i, j);
                if i32::from(texel.elevation) < 160 {
                    continue;
                }
                let direction = map.texel_direction(face, i, j);
                let radius = planet.sea_radius() + planet.ground_height(direction);
                let at: [f64; 3] = direction.map(|d| d * radius / unit_length(direction));
                let steep = drop(planet, at);
                if steep > best.0 && !too_steep(steep) {
                    best = (steep, at);
                }
            }
        }
    }
    let (ahead, aside) = tangents(unit(best.1));
    let mut top = best;
    for i in -3..=3 {
        for j in -3..=3 {
            let step = 40.0 * VOXELS_PER_METRE;
            let around: [f64; 3] = std::array::from_fn(|a| {
                best.1[a] + (ahead[a] * f64::from(i) + aside[a] * f64::from(j)) * step
            });
            let height = planet.ground_height(around);
            let at = unit(around).map(|u| u * (planet.sea_radius() + height));
            let steep = drop(planet, at);
            if steep > top.0 && !too_steep(steep) {
                top = (steep, at);
            }
        }
    }
    eprintln!(
        "site: ground falls {:.1} Voxels in 20 m ({:.0} degrees)",
        top.0,
        (top.0 / (20.0 * VOXELS_PER_METRE)).atan().to_degrees()
    );
    let top = top.1;
    let (ahead, aside) = tangents(unit(top));
    let way = |k: i32| {
        let angle = f64::from(k) * std::f64::consts::FRAC_PI_8;
        let (s, c) = (angle.sin(), angle.cos());
        std::array::from_fn::<f64, 3, _>(|a| ahead[a] * c + aside[a] * s)
    };
    // The mean height over the next 0.4 to 3 km, or nothing (so, not chosen) if any of it is sea.
    let mean = |k: i32| -> f64 {
        let heights: Vec<f64> = (1..=13)
            .map(|n| {
                let metres = 400.0 + 200.0 * f64::from(n - 1);
                let point: [f64; 3] =
                    std::array::from_fn(|a| top[a] + way(k)[a] * metres * VOXELS_PER_METRE);
                planet.ground_height(point)
            })
            .collect();
        if heights.iter().any(|&h| h < 0.0) {
            f64::MAX
        } else {
            heights.iter().sum::<f64>() / heights.len() as f64
        }
    };
    let k = (0..16)
        .min_by(|&a, &b| mean(a).total_cmp(&mean(b)))
        .expect("sixteen ways");
    (top, way(k))
}

/// How far inland of the shore the far views stand, in metres: the 500 m view's lowest row looks
/// 526 m ahead, so with the shore 900 m ahead the coast's ground is in the lower part of the view
/// and the sea beyond it, at the rows of `FAR_SEA_BOXES`, 1.0 to 1.15 km out.
const COAST_INLAND_METRES: f64 = 900.0;
/// How far out to sea the far views need open water, in metres, from the shore (the 20 km view
/// looks 24 km along the ground at its middle).
const OPEN_SEA_METRES: f64 = 12_000.0;
/// How deep the sea is at the shallowest for it to be open sea, in metres: not a shoal or an ice
/// shelf's edge.
const OPEN_SEA_DEPTH_METRES: f64 = 8.0;

/// Where the far views are from, with the way to look: a shore of the Planet that looks out on open
/// sea (#417: the steep land of [`site`] is inland now, and its corners that the sea checks read
/// were land, forest and a lake). Of the map's texels of low land by the sea, and the sixteen ways
/// from each, the one whose sea is deepest at its shallowest over [`OPEN_SEA_METRES`] and whose
/// ground is land for [`COAST_INLAND_METRES`] behind it; the site is that far inland of the shore,
/// the way the one that looks out to sea.
fn coast_site(planet: &Planet) -> ([f64; 3], [f64; 3]) {
    let map = planet.map();
    let metre = VOXELS_PER_METRE;
    let mut best: Option<(f64, [f64; 3], [f64; 3])> = None;
    for face in 0..6 {
        for j in 1..map.size() - 1 {
            for i in 1..map.size() - 1 {
                let texel = map.texel(face, i, j);
                if !(8..80).contains(&i32::from(texel.elevation)) {
                    continue;
                }
                // By the sea: one of the four neighbours is under it.
                let wet = [(i - 1, j), (i + 1, j), (i, j - 1), (i, j + 1)]
                    .into_iter()
                    .any(|(a, b)| map.texel(face, a, b).elevation < 0);
                if !wet {
                    continue;
                }
                let direction = unit(map.texel_direction(face, i, j));
                let (ahead, aside) = tangents(direction);
                for k in 0..16 {
                    let angle = f64::from(k) * std::f64::consts::FRAC_PI_8;
                    let way: [f64; 3] =
                        std::array::from_fn(|a| ahead[a] * angle.cos() + aside[a] * angle.sin());
                    let at = |metres: f64| -> f64 {
                        let point: [f64; 3] = std::array::from_fn(|a| {
                            direction[a] * planet.sea_radius() + way[a] * metres * metre
                        });
                        planet.ground_height(point)
                    };
                    // Land behind, for the inland stretch.
                    if (1..=4).any(|n| at(-COAST_INLAND_METRES * f64::from(n) / 4.0) <= 0.0) {
                        continue;
                    }
                    // Open sea ahead, from 250 m out.
                    let mut shallowest = f64::MAX;
                    let mut metres = 250.0;
                    while metres <= OPEN_SEA_METRES {
                        shallowest = shallowest.min(-at(metres) / metre);
                        if shallowest < OPEN_SEA_DEPTH_METRES {
                            break;
                        }
                        metres += 250.0;
                    }
                    if shallowest < OPEN_SEA_DEPTH_METRES {
                        continue;
                    }
                    if best.is_none_or(|b| shallowest > b.0) {
                        let inland = at(-COAST_INLAND_METRES);
                        let ground = planet.sea_radius() + inland;
                        let behind: [f64; 3] = std::array::from_fn(|a| {
                            direction[a] * planet.sea_radius()
                                - way[a] * COAST_INLAND_METRES * metre
                        });
                        let site = unit(behind).map(|u| u * ground);
                        best = Some((shallowest, site, way));
                    }
                }
            }
        }
    }
    let (depth, site, way) = best.expect("the test Planet has a shore on open sea");
    eprintln!("coast site: open sea at least {depth:.0} m deep for {OPEN_SEA_METRES} m");
    // The way is along the tangent plane of the site, not of the shore's texel.
    let up = unit(site);
    let along: [f64; 3] = std::array::from_fn(|a| way[a]);
    let dot: f64 = (0..3).map(|a| along[a] * up[a]).sum();
    let level = unit(std::array::from_fn(|a| along[a] - up[a] * dot));
    (site, level)
}

fn keyframe(planet: &Planet, (top, way): ([f64; 3], [f64; 3]), height: f64, down: f64) -> Keyframe {
    let up = unit(top);
    let ground = planet.sea_radius() + planet.ground_height(top);
    let eye = up.map(|u| u * (ground + height * VOXELS_PER_METRE));
    // Look along `way`, `down` degrees below the horizon: the ground's, not the Planet's.
    let (run, drop) = (down.to_radians().cos(), down.to_radians().sin());
    let reach = 10_000.0 * VOXELS_PER_METRE;
    let target = std::array::from_fn(|a| eye[a] + (way[a] * run - up[a] * drop) * reach);
    Keyframe {
        position: eye,
        target,
    }
}

fn render(planet: &Planet) -> Vec<(&'static str, Image)> {
    // The ground view and the one from 500 m are of the steep land; the far views, which the sea
    // checks read, are of a shore looking out to sea (`coast_site`).
    let steep = site(planet);
    let coast = coast_site(planet);
    let bands = Bands::with_d0(D0);
    // A store and a scene for each site, made when its first view is: the views of one site go on
    // from the scene of the one before.
    let mut stores: Vec<(&str, BrickStore, Option<render::Scene>)> = Vec::new();
    let mut images = Vec::new();
    for (name, height, down) in VIEWS {
        let (at, site) = if name == "ground" {
            ("steep", steep)
        } else {
            ("coast", coast)
        };
        let key = keyframe(planet, site, height, down);
        if !stores.iter().any(|s| s.0 == at) {
            let mut store = planet.crust_around(site.0, RING, crate::RING_LEVELS - 1);
            crate::loader::hold_guard(&mut store, planet, GUARD_FIRST);
            stores.push((at, store, None));
        }
        let (_, store, scene) = stores.iter_mut().find(|s| s.0 == at).unwrap();
        let mut current = match scene.take() {
            Some(mut scene) => {
                scene.recentre(store, key.position).unwrap();
                scene
            }
            None => crate::planet_scene(store, key.position, bands, planet.max_radius()).unwrap(),
        };
        fill(&mut current, store, key.position).unwrap();
        let camera = CameraPath::new(vec![key, key]).radial().camera_at(0, 1);
        // The sun, sky and display of before #202: this is a check of the terrain at three
        // distances, and the hero light's haze (1/300 per metre) turns the 20 km view into the
        // horizon's one colour, and its low sun leaves the ground nothing to show its relief with.
        let mut gpu = Offscreen::new(WIDTH, HEIGHT, &current).unwrap();
        gpu.use_legacy_light();
        // The water in the view is drawn at a pinned time, wind and tier (docs/water.md): the golden is
        // the same on every machine and does not move with the clock.
        // The water's up is the Planet's, which the sea's radius says.
        gpu.set_planet_radius(planet.sea_radius());
        gpu.set_water_tier(render::WaterTier::FLOOR);
        gpu.set_specular_tier(render::SpecularTier::FLOOR);
        gpu.set_water_wind(Some([6.0, 0.0, 2.0]));
        gpu.set_water_time(0.0);
        // Primary's own sun before #202 was a flat 0.75 (use_legacy_light's is the Reference's 1.6).
        gpu.set_look(render::Look {
            sun: [0.75; 3],
            ..render::Look::LEGACY
        });
        images.push((name, gpu.render(&camera)));
        *scene = Some(current);
    }
    images
}

fn golden_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("golden")
        .join(format!("landscape_{name}_{WIDTH}x{HEIGHT}.png"))
}

fn read_png(path: &Path) -> Image {
    let decoder = png::Decoder::new(std::io::BufReader::new(
        std::fs::File::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display())),
    ));
    let mut reader = decoder.read_info().unwrap();
    let mut rgba = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut rgba).unwrap();
    rgba.truncate(info.buffer_size());
    Image {
        width: info.width,
        height: info.height,
        rgba,
    }
}

/// How many different colours there are in the box of `image`, with each channel taken to 16 levels,
/// of those that are at least 1% of its pixels.
fn tones(image: &Image, (x0, x1, y0, y1): (u32, u32, u32, u32)) -> usize {
    let mut counts = std::collections::HashMap::<[u8; 3], usize>::new();
    for y in y0..y1 {
        for x in x0..x1 {
            let i = ((y * image.width + x) * 4) as usize;
            let p = &image.rgba[i..i + 3];
            *counts.entry([p[0] >> 4, p[1] >> 4, p[2] >> 4]).or_default() += 1;
        }
    }
    let pixels = ((x1 - x0) * (y1 - y0)) as usize;
    counts.values().filter(|&&c| c * 100 >= pixels).count()
}

/// The mean squared error over the colour channels.
fn mse(a: &Image, b: &Image) -> f64 {
    assert_eq!((a.width, a.height), (b.width, b.height));
    let sum: u64 = a
        .rgba
        .chunks(4)
        .zip(b.rgba.chunks(4))
        .map(|(p, q)| {
            (0..3)
                .map(|c| u64::from(p[c].abs_diff(q[c])).pow(2))
                .sum::<u64>()
        })
        .sum();
    sum as f64 / f64::from(3 * a.width * a.height)
}

/// The most that the far sea's rows may alternate, in levels of luminance (0 to 255): a smooth or
/// frozen sea (each row averaged across its columns first) is under one, and the staircase of the
/// sea's coarse Voxels, whose treads and risers mirrored two skies, had about ten (#369, #392).
const SEA_STRIPES_MAX: f64 = 3.0;

/// How much the sea alternates from one row to the next in the 20 km view, where it fills the corner
/// at the bottom: the mean of the absolute second difference of the row means of luminance over
/// the columns 200 to 219 from row 262 to 287 (a smooth gradient's is near 0, stripes of two rows'
/// period are twice their height; averaging across the row cancels single-Voxel ice variation).
fn sea_stripes(image: &Image) -> f64 {
    let luma = |x: u32, y: u32| {
        let i = ((y * image.width + x) * 4) as usize;
        (3.0 * f64::from(image.rgba[i])
            + 6.0 * f64::from(image.rgba[i + 1])
            + f64::from(image.rgba[i + 2]))
            / 10.0
    };
    let means: Vec<f64> = (262..=287)
        .map(|y| (200..220).map(|x| luma(x, y)).sum::<f64>() / 20.0)
        .collect();
    let mut sum = 0.0;
    for y in 0..means.len() - 2 {
        sum += (means[y] - 2.0 * means[y + 1] + means[y + 2]).abs();
    }
    sum / (means.len() - 2) as f64
}

/// Boxes of open sea in the far view: `(x0, x1, y0, y1)`, clear of the sky, the limb and land, where
/// the polar sea's coarse voxels showed as isolated bright ice specks (20 km) and dotted arcs along
/// the coarse sea terraces (500 m) (#392).
///
/// The last number is how far (in levels of luminance) a pixel must stand over all its neighbours to
/// be a speck. The 500 m view's open water is smooth (none stands out by 15 levels). The 20 km
/// view's has the renderer's colour dither from Voxel to Voxel, which the coarse Voxels far out make
/// a pattern of dots: 131 pixels of the 8,000 stand 16 to 19 levels over their neighbours (#417:
/// the first view of open water at 20 km, the sea of before was the polar ice), so its limit is 30.
const FAR_SEA_BOXES: [(&str, u32, u32, u32, u32, f64); 2] = [
    ("500m", 180, 330, 155, 175, 15.0),
    ("20km", 180, 340, 234, 284, 30.0),
];

/// How many pixels in the box stand `contrast` levels of luminance above every one of their eight
/// neighbours: isolated bright specks, not smooth shading or a ridge.
fn isolated_bright(image: &Image, (x0, x1, y0, y1): (u32, u32, u32, u32), contrast: f64) -> usize {
    let luma = |x: u32, y: u32| {
        let i = ((y * image.width + x) * 4) as usize;
        (3.0 * f64::from(image.rgba[i])
            + 6.0 * f64::from(image.rgba[i + 1])
            + f64::from(image.rgba[i + 2]))
            / 10.0
    };
    let mut count = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            let centre = luma(x, y);
            let brightest = [
                (x - 1, y - 1),
                (x, y - 1),
                (x + 1, y - 1),
                (x - 1, y),
                (x + 1, y),
                (x - 1, y + 1),
                (x, y + 1),
                (x + 1, y + 1),
            ]
            .into_iter()
            .map(|(nx, ny)| luma(nx, ny))
            .fold(f64::MIN, f64::max);
            if centre - brightest > contrast {
                count += 1;
            }
        }
    }
    count
}

/// The most isolated bright pixels over open sea that either far view may show (#392): the sea's
/// own shading is smooth, and the polar sea's coarse ice was specks on the 20 km view and arcs of
/// them on the 500 m view.
const FAR_SEA_SPECKS_MAX: usize = 0;

#[test]
fn the_landscape_from_the_ground_500_m_and_20_km_matches_the_approved_images() {
    // The ground these tests were fitted to: without the standing Formations (#302), whose rule moves
    // the test Planet's Spawn off a cliff coast. The tour and the Planet tests have them.
    let planet = Planet::without_standing_kinds(WorldMap::with_radius(
        crate::SEED,
        TEST_MAP_SIZE,
        TEST_RADIUS,
    ));
    let images = render(&planet);
    let update = std::env::var_os("UPDATE_GOLDEN").is_some();
    let out = std::env::temp_dir().join(format!("landscape-{}", std::process::id()));
    let mut failures = Vec::new();
    for (name, image) in &images {
        let path = golden_path(name);
        if update {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            write_png(&path, image).unwrap();
            eprintln!("wrote {}", path.display());
            continue;
        }
        // Not a blank image: sky and ground both show.
        let first = &image.rgba[..4];
        assert!(
            image.rgba.chunks(4).any(|p| p[..3] != first[..3]),
            "{name} is one colour"
        );
        // The ground has relief and more than one kind of ground in it: the lower half of the view,
        // which is ground, has at least five different tones (the share of the sun on the faces
        // that the ground's steps show, and its Materials), at 16 levels a channel. The 20 km view
        // is mostly the polar sea's uniform ice sheet (#392), so its land box is the corner where
        // the land shows.
        let region = if *name == "20km" {
            (408, 432, 280, 288)
        } else {
            (0, image.width, image.height / 2, image.height)
        };
        let tones = tones(image, region);
        assert!(tones >= 5, "{name}: {tones} tones in the ground");
        if *name == "20km" {
            let stripe = sea_stripes(image);
            assert!(
                stripe < SEA_STRIPES_MAX,
                "the far sea has stripes: {stripe:.1} levels of row-to-row alternation (limit {SEA_STRIPES_MAX})"
            );
        }
        for &(view, x0, x1, y0, y1, contrast) in &FAR_SEA_BOXES {
            if *name == view {
                let specks = isolated_bright(image, (x0, x1, y0, y1), contrast);
                if specks > FAR_SEA_SPECKS_MAX {
                    std::fs::create_dir_all(&out).unwrap();
                    write_png(&out.join(format!("{name}.png")), image).unwrap();
                    failures.push(format!(
                        "{name}: {specks} isolated bright pixels over open sea (limit {FAR_SEA_SPECKS_MAX})"
                    ));
                }
            }
        }
        let error = mse(image, &read_png(&path));
        if error > MAX_MSE {
            std::fs::create_dir_all(&out).unwrap();
            write_png(&out.join(format!("{name}.png")), image).unwrap();
            failures.push(format!("{name}: mse {error:.2} (limit {MAX_MSE})"));
        }
    }
    assert!(
        failures.is_empty(),
        "{failures:?}; the new images are in {}. If the change is intended, rerun with UPDATE_GOLDEN=1",
        out.display()
    );
}
