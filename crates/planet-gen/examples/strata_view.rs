//! Pictures of the strata steps (#418): three places found on the home map (a canyon country
//! wall with mesas, a badlands slope and an alpine range), each rendered at four strengths of the
//! beds' step side by side, as a hill-shaded top-down window and an oblique ground-level view of
//! the same place. The relief is the real per-brick ground height (the map's elevation, the detail
//! and the step, with the rivers and lakes cut), not the map's texels.
//!
//! `cargo run --release -p planet-gen --example strata_view -- OUT_DIR [canyon] [badlands] [alpine] [gentle]`
//!
//! `gentle` is canyon country's gentle land, where the steps are small cliffs with soil above and
//! below. With no place names it makes the other three pairs of pictures in `OUT_DIR`
//! (`strata-{canyon,badlands,alpine}-{top,ground}.png`). `--search-only` prints the places the
//! search finds and stops without rendering. Each place also gets `strata-{name}-rock.png`: the
//! ground view at strength 1 in the real colours of the Materials the generator puts there, so the
//! rock's colour bands show as they do from outside.

// The view's colours, camera and text are a picture, not generator output.
#![allow(clippy::disallowed_methods)]

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::time::Instant;

use brick_store::{VOXELS_PER_METRE, VoxelCoord};
use materials::MaterialTable;
use planet_gen::planet::{PictureGround, Planet, tangents};
use planet_gen::provinces::{ProvinceKind, table};
use planet_gen::world_map::{ELEVATION_UNITS_PER_METRE, WorldMap, cache, scaling};
use planet_gen::{MOST_STRENGTH, STEP_REACH_M, most_shift_m};

const SEED: u64 = 0xB4A7_A9AC;
const RADIUS_KM: u32 = 100;
const MAP_SIZE: u32 = 4096;

/// Width of the top-down window and the patch of ground the ground view looks across, in metres.
const WINDOW_M: f64 = 3000.0;
/// The grid of real ground heights over the window.
const GRID: usize = 1025;
const HALF_M: f64 = WINDOW_M / 2.0;
const GRID_STEP_M: f64 = WINDOW_M / (GRID - 1) as f64;

/// The strengths in the pictures: multipliers of every Province's bed step, for the picture only.
const SCALES: [f64; 4] = [0.0, 0.5, 1.0, 1.5];
const LABELS: [&str; 4] = ["0", "0.5x", "1x", "1.5x"];

const TOP_PANEL: usize = 352;
const GROUND_W: usize = 640;
const GROUND_H: usize = 400;
const LABEL_H: usize = 28;

/// The ground camera's vertical field of view, degrees.
const FOV_DEG: f64 = 42.0;
/// How far the ground camera may stand from what it looks at, in metres.
const CAMERA_DISTS_M: [f64; 3] = [350.0, 500.0, 700.0];
/// How high above the ground the eye is, in metres: a drone's height, over the near ground.
const EYE_M: f64 = 60.0;
/// The half width of the ground the camera looks at, in metres.
const SUBJECT_M: f64 = 250.0;

/// The sun's direction in the local frame (x right/east, y up, z north/up the map): from the
/// west and north, high enough to light both walls and benches.
const SUN: [f64; 3] = [-0.50, 0.66, 0.56];

const HORIZON: [f64; 3] = [0.78, 0.84, 0.88];
const ZENITH: [f64; 3] = [0.40, 0.58, 0.80];

fn norm(v: [f64; 3]) -> [f64; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l > 0.0 { v.map(|c| c / l) } else { v }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn mix(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    let t = t.clamp(0.0, 1.0);
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
}

fn smoothstep(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The tangent basis of a place: `(right, north)`, with north the projection of +y unless the
/// place is at a pole, where `tangents` gives a direction.
fn local_basis(up: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let y = [0.0, 1.0, 0.0];
    let d = dot(up, y);
    let north = if d.abs() < 0.95 {
        norm([y[0] - up[0] * d, y[1] - up[1] * d, y[2] - up[2] * d])
    } else {
        tangents(up).1
    };
    // Looking down onto the map with north up, screen right is north x up.
    let right = norm(cross(north, up));
    (right, north)
}

/// The unit direction of `(x, z)` metres from `center`, with `x` along `right` and `z` along
/// `north`.
fn point_at(
    center: [f64; 3],
    right: [f64; 3],
    north: [f64; 3],
    x: f64,
    z: f64,
    radius_m: f64,
) -> [f64; 3] {
    let a = x / radius_m;
    let b = z / radius_m;
    norm(std::array::from_fn(|k| {
        center[k] + right[k] * a + north[k] * b
    }))
}

struct Place {
    name: &'static str,
    kind: ProvinceKind,
    face: usize,
    i: u32,
    j: u32,
    dir: [f64; 3],
    rough: f64,
    elevation_m: f64,
    relief_m: f64,
    slope: f64,
    site: usize,
    step: f64,
    contrast: f64,
    strength: f64,
    thickness_m: f64,
}

#[derive(Clone, Copy)]
struct Stats {
    elevation_m: f64,
    min_elevation_m: f64,
    max_elevation_m: f64,
    relief_m: f64,
    mean_slope: f64,
    max_slope: f64,
    steep_share: f64,
    center_slope: f64,
}

fn metrics(map: &WorldMap, face: usize, i: u32, j: u32, texel_m: f64) -> Stats {
    let half = 4i32;
    let spacing = 9i32; // 9 samples each way, 9 texels apart: +-36 texels (+-1.4 km)
    let n = 2 * half + 1;
    let height_m = |x: i32, y: i32| {
        f64::from(map.texel(face, x as u32, y as u32).elevation)
            / f64::from(ELEVATION_UNITS_PER_METRE)
    };
    let (mut low, mut high): (f64, f64) = (f64::INFINITY, f64::NEG_INFINITY);
    for dy in -half..=half {
        for dx in -half..=half {
            let x = (i as i32 + dx * spacing).clamp(0, MAP_SIZE as i32 - 1);
            let y = (j as i32 + dy * spacing).clamp(0, MAP_SIZE as i32 - 1);
            let h = height_m(x, y);
            low = low.min(h);
            high = high.max(h);
        }
    }
    let slope_at = |x: i32, y: i32| {
        let hx = (height_m(x + 1, y) - height_m(x - 1, y)) / (2.0 * texel_m);
        let hz = (height_m(x, y + 1) - height_m(x, y - 1)) / (2.0 * texel_m);
        (hx * hx + hz * hz).sqrt()
    };
    let (mut sum_slope, mut max_slope, mut steep): (f64, f64, usize) = (0.0, 0.0, 0);
    for dy in -half..=half {
        for dx in -half..=half {
            let x = (i as i32 + dx * spacing).clamp(0, MAP_SIZE as i32 - 1);
            let y = (j as i32 + dy * spacing).clamp(0, MAP_SIZE as i32 - 1);
            let s = slope_at(x, y);
            sum_slope += s;
            max_slope = max_slope.max(s);
            steep += usize::from(s > 0.6);
        }
    }
    let count = f64::from((n * n) as u32);
    let center = height_m(i as i32, j as i32);
    Stats {
        elevation_m: center,
        min_elevation_m: low,
        max_elevation_m: high,
        relief_m: high - low,
        mean_slope: sum_slope / count,
        max_slope,
        steep_share: steep as f64 / count,
        center_slope: slope_at(i as i32, j as i32),
    }
}

fn well_inside(map: &WorldMap, dir: [f64; 3], site: usize, radius_m: f64) -> bool {
    let ring = 8000.0 / radius_m;
    let (ahead, aside) = tangents(dir);
    for k in 0..8 {
        let angle = f64::from(k) * std::f64::consts::TAU / 8.0;
        let t: [f64; 3] = std::array::from_fn(|a| ahead[a] * angle.cos() + aside[a] * angle.sin());
        let p = norm(std::array::from_fn(|a| dir[a] + t[a] * ring));
        if map.provinces().nearest_site(p) != site {
            return false;
        }
    }
    true
}

fn score_for(name: &str, kind: ProvinceKind, rough: f64, s: Stats) -> Option<f64> {
    // Every place is on land: the whole window is above the sea, so no cliff to the sea can
    // stand in for a mesa wall or hide the beds near sea level.
    if s.min_elevation_m <= 30.0 {
        return None;
    }
    if name == "gentle" {
        // Land too gentle for the map's slope to bare it, but rough enough to be stepped.
        return ((0.06..=0.22).contains(&s.center_slope) && s.mean_slope < 0.22)
            .then_some(rough * 1000.0 - s.steep_share * 4000.0 + s.center_slope * 500.0);
    }
    match kind {
        ProvinceKind::CanyonCountry => {
            if s.elevation_m < 180.0
                || !(120.0..=900.0).contains(&s.relief_m)
                || rough < 0.60
                || s.center_slope < 0.45
                || s.max_slope < 0.90
            {
                return None;
            }
            Some(rough * 1700.0 + s.relief_m * 2.0 + s.center_slope * 400.0 + s.steep_share * 650.0)
        }
        ProvinceKind::Badlands => {
            if !(150.0..=2500.0).contains(&s.elevation_m)
                || !(60.0..=500.0).contains(&s.relief_m)
                || rough < 0.60
                || !(0.15..=1.0).contains(&s.mean_slope)
                || !(0.15..=1.0).contains(&s.center_slope)
                || s.max_slope < 0.50
                || s.steep_share < 0.08
            {
                return None;
            }
            Some(rough * 1700.0 + s.mean_slope * 700.0 + s.steep_share * 1000.0 + s.relief_m * 0.8)
        }
        ProvinceKind::Alpine => {
            if !(1500.0..=3000.0).contains(&s.elevation_m)
                || s.max_elevation_m < 2300.0
                || !(400.0..=2000.0).contains(&s.relief_m)
                || rough < 0.65
                || s.mean_slope < 0.30
                || s.max_slope < 0.80
            {
                return None;
            }
            Some(rough * 1500.0 + s.relief_m * 1.8 + s.elevation_m * 0.20 + s.steep_share * 500.0)
        }
        _ => None,
    }
}

fn find_place(map: &WorldMap, kind: ProvinceKind, name: &'static str) -> Place {
    let started = Instant::now();
    let size = map.size() as i32;
    let texel_m = f64::from(map.radius()) / VOXELS_PER_METRE * std::f64::consts::FRAC_PI_2
        / f64::from(map.size());
    let radius_m = f64::from(map.radius()) / VOXELS_PER_METRE;
    let margin = 64i32;
    let step = 12i32;
    let mut candidates: Vec<(f64, usize, u32, u32)> = Vec::new();
    for face in 0..6 {
        let mut j = margin;
        while j < size - margin {
            let mut i = margin;
            while i < size - margin {
                let texel = map.texel(face, i as u32, j as u32);
                let rough = f64::from(texel.rough) / 255.0;
                if !texel.is_ocean() && rough >= 0.55 {
                    let dir = map.texel_direction(face, i as u32, j as u32);
                    if map.province_at(dir) == kind {
                        let s = metrics(map, face, i as u32, j as u32, texel_m);
                        if let Some(score) = score_for(name, kind, rough, s) {
                            candidates.push((score, face, i as u32, j as u32));
                        }
                    }
                }
                i += step;
            }
            j += step;
        }
    }
    candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
    eprintln!(
        "searched {} candidates for {} in {:.1}s",
        candidates.len(),
        kind.name(),
        started.elapsed().as_secs_f64()
    );
    let rows = table();
    let row = rows.get(kind);
    let mut chosen: Option<Place> = None;
    for &(_, face, ci, cj) in candidates.iter().take(400) {
        let coarse_dir = map.texel_direction(face, ci, cj);
        let coarse_site = map.provinces().nearest_site(coarse_dir);
        if !well_inside(map, coarse_dir, coarse_site, radius_m) {
            continue;
        }
        // Refine around the coarse centre, a texel at a time.
        let mut best: Option<(f64, u32, u32)> = None;
        for dj in -6i32..=6 {
            for di in -6i32..=6 {
                let i = (ci as i32 + di).clamp(margin, size - margin - 1);
                let j = (cj as i32 + dj).clamp(margin, size - margin - 1);
                let texel = map.texel(face, i as u32, j as u32);
                let rough = f64::from(texel.rough) / 255.0;
                if texel.is_ocean() || rough < 0.55 {
                    continue;
                }
                let dir = map.texel_direction(face, i as u32, j as u32);
                if map.province_at(dir) != kind {
                    continue;
                }
                if map.provinces().nearest_site(dir) != coarse_site {
                    continue;
                }
                let s = metrics(map, face, i as u32, j as u32, texel_m);
                if let Some(score) = score_for(name, kind, rough, s)
                    && best.is_none_or(|b| score > b.0)
                {
                    best = Some((score, i as u32, j as u32));
                }
            }
        }
        let Some((_, i, j)) = best else { continue };
        let dir = map.texel_direction(face, i, j);
        if !well_inside(map, dir, coarse_site, radius_m) {
            continue;
        }
        let s = metrics(map, face, i, j, texel_m);
        let fields = map.fields_at(dir);
        let rough = fields.rough;
        let site_data = &map.provinces().sites()[coarse_site];
        let [thickness_m, hard, soft, _dip] = site_data.strata();
        let contrast = ((hard - soft) / 0.5).clamp(0.0, 1.0);
        let step = row.step;
        let strength = step * contrast;
        chosen = Some(Place {
            name,
            kind,
            face,
            i,
            j,
            dir,
            rough,
            elevation_m: fields.elevation / VOXELS_PER_METRE,
            relief_m: s.relief_m,
            slope: s.mean_slope,
            site: coarse_site,
            step,
            contrast,
            strength,
            thickness_m,
        });
        break;
    }
    chosen.expect("the home map has a place of every kind")
}

fn print_place(place: &Place) {
    let lat = place.dir[1].clamp(-1.0, 1.0).asin().to_degrees();
    let lon = place.dir[2].atan2(place.dir[0]).to_degrees();
    println!(
        "{}: face {} texel ({}, {}), {} (site {}), step {:.2}, contrast {:.2}, strength {:.2}, \
         rough {:.2}, elevation {:.0} m, relief {:.0} m, mean slope {:.2}, pairs {:.1} m \
         (lat {lat:.4}, lon {lon:.4}; well inside: same nearest site 8 km in 8 directions)",
        place.name,
        place.face,
        place.i,
        place.j,
        place.kind.name(),
        place.site,
        place.step,
        place.contrast,
        place.strength,
        place.rough,
        place.elevation_m,
        place.relief_m,
        place.slope,
        place.thickness_m
    );
}

fn print_clamps() {
    let rows = table();
    for scale in SCALES {
        let mut notes: Vec<String> = Vec::new();
        for kind in ProvinceKind::ALL {
            let row = rows.get(kind);
            let unclamped = row.step * scale;
            if unclamped > MOST_STRENGTH {
                notes.push(format!(
                    "{}: {:.2} > MOST_STRENGTH {MOST_STRENGTH}",
                    kind.name(),
                    unclamped
                ));
            }
            let max_thickness = row.strata.thickness_m.1;
            let capped = unclamped.min(MOST_STRENGTH);
            let shift = most_shift_m(capped, max_thickness);
            if shift > STEP_REACH_M {
                notes.push(format!(
                    "{}: {:.1} m > reach {STEP_REACH_M} m at {:.0} m pairs",
                    kind.name(),
                    shift,
                    max_thickness
                ));
            }
        }
        let note = if notes.is_empty() {
            "none: every row's step stays within MOST_STRENGTH=1.5 and the 40 m reach".to_string()
        } else {
            notes.join("; ")
        };
        println!("clamp at {scale}x: {note}");
    }
}

/// The grid of real per-brick ground heights over the window, in metres above sea level.
fn sample_heights(
    planet: &Planet,
    place: &Place,
    right: [f64; 3],
    north: [f64; 3],
    radius_m: f64,
    threads: usize,
) -> Vec<f64> {
    let mut grid = vec![0.0; GRID * GRID];
    let piece = 4 * GRID;
    machine::par_chunks(&mut grid, piece, threads, |from, chunk| {
        let mut cache = PictureGround::default();
        let mut row = from / GRID;
        let mut col = from % GRID;
        for slot in chunk.iter_mut() {
            let x = -HALF_M + col as f64 * GRID_STEP_M;
            let z = -HALF_M + row as f64 * GRID_STEP_M;
            let dir = point_at(place.dir, right, north, x, z, radius_m);
            *slot = planet.ground_height_cached(dir, &mut cache) / VOXELS_PER_METRE;
            col += 1;
            if col == GRID {
                col = 0;
                row += 1;
            }
        }
    });
    grid
}

fn grid_at(grid: &[f64], x: f64, z: f64) -> f64 {
    let u = ((x + HALF_M) / GRID_STEP_M).clamp(0.0, (GRID - 1) as f64);
    let v = ((z + HALF_M) / GRID_STEP_M).clamp(0.0, (GRID - 1) as f64);
    let i = (u.floor() as usize).min(GRID - 2);
    let j = (v.floor() as usize).min(GRID - 2);
    let fx = u - f64::from(i as u32);
    let fz = v - f64::from(j as u32);
    let h00 = grid[j * GRID + i];
    let h10 = grid[j * GRID + i + 1];
    let h01 = grid[(j + 1) * GRID + i];
    let h11 = grid[(j + 1) * GRID + i + 1];
    let a = h00 + (h10 - h00) * fx;
    let b = h01 + (h11 - h01) * fx;
    a + (b - a) * fz
}

fn slope_and_normal(grid: &[f64], x: f64, z: f64) -> ([f64; 3], f64) {
    let e = 2.0;
    let dx = (grid_at(grid, x + e, z) - grid_at(grid, x - e, z)) / (2.0 * e);
    let dz = (grid_at(grid, x, z + e) - grid_at(grid, x, z - e)) / (2.0 * e);
    let slope = (dx * dx + dz * dz).sqrt();
    (norm([-dx, 1.0, -dz]), slope)
}

/// The ground's colour by height above the sea, with bare rock showing on steep ground.
fn ground_color(height_m: f64, slope: f64) -> [f64; 3] {
    let water = [0.13, 0.24, 0.42];
    let green = [0.34, 0.47, 0.27];
    let tan = [0.66, 0.55, 0.33];
    let brown = [0.55, 0.38, 0.26];
    let grey = [0.50, 0.47, 0.45];
    let snow = [0.93, 0.93, 0.95];
    let base = if height_m <= 0.0 {
        water
    } else if height_m <= 100.0 {
        green
    } else if height_m <= 650.0 {
        mix(green, tan, (height_m - 100.0) / 550.0)
    } else if height_m <= 1400.0 {
        mix(tan, brown, (height_m - 650.0) / 750.0)
    } else if height_m <= 2300.0 {
        mix(brown, grey, (height_m - 1400.0) / 900.0)
    } else {
        mix(grey, snow, (height_m - 2300.0) / 1000.0)
    };
    let rock = smoothstep((slope - 0.45) / 0.55);
    mix(base, [0.42, 0.39, 0.36], rock * 0.4)
}

fn lit(color: [f64; 3], normal: [f64; 3], sun: [f64; 3]) -> [f64; 3] {
    let shade = 0.50 + 0.62 * dot(normal, sun).max(0.0);
    color.map(|c| (c * shade * 255.0).clamp(0.0, 255.0))
}

fn render_top(grid: &[f64], threads: usize) -> Vec<[u8; 3]> {
    let mut pixels = vec![[0u8; 3]; TOP_PANEL * TOP_PANEL];
    let sun = norm(SUN);
    let piece = 4 * TOP_PANEL;
    machine::par_chunks(&mut pixels, piece, threads, |from, chunk| {
        for (offset, slot) in (from..).zip(chunk.iter_mut()) {
            let py = offset / TOP_PANEL;
            let px = offset % TOP_PANEL;
            let x = -HALF_M + (px as f64 + 0.5) / TOP_PANEL as f64 * WINDOW_M;
            let z = HALF_M - (py as f64 + 0.5) / TOP_PANEL as f64 * WINDOW_M;
            let h = grid_at(grid, x, z);
            let (normal, slope) = slope_and_normal(grid, x, z);
            let c = lit(ground_color(h, slope), normal, sun);
            *slot = [c[0].round() as u8, c[1].round() as u8, c[2].round() as u8];
        }
    });
    pixels
}

struct Camera {
    pos: [f64; 3],
    right: [f64; 3],
    up: [f64; 3],
    forward: [f64; 3],
    tan_v: f64,
    aspect: f64,
}

/// Looks at the steepest part of the window from where the most of its steep ground is seen.
fn choose_camera(grid: &[f64]) -> Camera {
    let around = |x: f64, z: f64| {
        (-5i32..=5).flat_map(move |i| {
            (-5i32..=5).map(move |j| {
                (
                    x + f64::from(i) * SUBJECT_M / 5.0,
                    z + f64::from(j) * SUBJECT_M / 5.0,
                )
            })
        })
    };
    let mut subject = (f64::NEG_INFINITY, 0.0, 0.0);
    for i in -6i32..=6 {
        for j in -6i32..=6 {
            let (x, z) = (f64::from(i) * 100.0, f64::from(j) * 100.0);
            let steep: f64 = around(x, z)
                .map(|(x, z)| slope_and_normal(grid, x, z).1.min(2.0))
                .sum();
            if steep > subject.0 {
                subject = (steep, x, z);
            }
        }
    }
    let (_, tx, tz) = subject;
    let target = [tx, grid_at(grid, tx, tz), tz];
    let mut best: Option<(f64, [f64; 3])> = None;
    for k in 0..24 {
        for distance in CAMERA_DISTS_M {
            let angle = f64::from(k) * std::f64::consts::TAU / 24.0;
            let cx = tx + distance * angle.cos();
            let cz = tz + distance * angle.sin();
            let eye = [cx, grid_at(grid, cx, cz) + EYE_M, cz];
            let mut seen = 0.0;
            for (x, z) in around(tx, tz) {
                let at = [x, grid_at(grid, x, z) + 1.0, z];
                let clear = (1..60).all(|step| {
                    let p = mix(eye, at, f64::from(step) / 60.0);
                    p[1] >= grid_at(grid, p[0], p[2])
                });
                if clear {
                    let (normal, slope) = slope_and_normal(grid, x, z);
                    let to_eye = norm([eye[0] - at[0], eye[1] - at[1], eye[2] - at[2]]);
                    seen += slope.min(2.0) * dot(normal, to_eye).max(0.0);
                }
            }
            if best.is_none_or(|b| seen > b.0) {
                best = Some((seen, eye));
            }
        }
    }
    let (_, pos) = best.expect("camera");
    let forward = norm([target[0] - pos[0], target[1] - pos[1], target[2] - pos[2]]);
    let world_up = [0.0, 1.0, 0.0];
    let right = norm(cross(world_up, forward));
    let up = norm(cross(forward, right));
    Camera {
        pos,
        right,
        up,
        forward,
        tan_v: (0.5 * FOV_DEG.to_radians()).tan(),
        aspect: GROUND_W as f64 / GROUND_H as f64,
    }
}

fn sky_color(dir: [f64; 3]) -> [f64; 3] {
    mix(HORIZON, ZENITH, (dir[1] * 1.8).clamp(0.0, 1.0))
}

/// The ground view, coloured by `base(x, z, height, slope)`.
fn render_ground(
    grid: &[f64],
    cam: &Camera,
    threads: usize,
    base: &(dyn Fn(f64, f64, f64, f64) -> [f64; 3] + Sync),
) -> Vec<[u8; 3]> {
    let mut pixels = vec![[0u8; 3]; GROUND_W * GROUND_H];
    let sun = norm(SUN);
    let max_h = grid.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let max_dist = 2500.0;
    let march_step = 2.5;
    let piece = 4 * GROUND_W;
    machine::par_chunks(&mut pixels, piece, threads, |from, chunk| {
        for (offset, slot) in (from..).zip(chunk.iter_mut()) {
            let py = offset / GROUND_W;
            let px = offset % GROUND_W;
            let ndc_x = (px as f64 + 0.5) / GROUND_W as f64 * 2.0 - 1.0;
            let ndc_y = 1.0 - (py as f64 + 0.5) / GROUND_H as f64 * 2.0;
            let dir = norm([
                cam.forward[0]
                    + cam.right[0] * ndc_x * cam.tan_v * cam.aspect
                    + cam.up[0] * ndc_y * cam.tan_v,
                cam.forward[1]
                    + cam.right[1] * ndc_x * cam.tan_v * cam.aspect
                    + cam.up[1] * ndc_y * cam.tan_v,
                cam.forward[2]
                    + cam.right[2] * ndc_x * cam.tan_v * cam.aspect
                    + cam.up[2] * ndc_y * cam.tan_v,
            ]);
            let mut t = 0.5;
            let mut hit: Option<f64> = None;
            while t < max_dist {
                let x = cam.pos[0] + dir[0] * t;
                let y = cam.pos[1] + dir[1] * t;
                let z = cam.pos[2] + dir[2] * t;
                if x < -HALF_M || x > HALF_M || z < -HALF_M || z > HALF_M {
                    break;
                }
                if y > max_h + 20.0 && dir[1] >= 0.0 {
                    break;
                }
                if y <= grid_at(grid, x, z) {
                    // Refine the crossing between the last two samples.
                    let mut lo = (t - march_step).max(0.0);
                    let mut hi = t;
                    for _ in 0..7 {
                        let mid = 0.5 * (lo + hi);
                        let mx = cam.pos[0] + dir[0] * mid;
                        let my = cam.pos[1] + dir[1] * mid;
                        let mz = cam.pos[2] + dir[2] * mid;
                        if my <= grid_at(grid, mx, mz) {
                            hi = mid;
                        } else {
                            lo = mid;
                        }
                    }
                    hit = Some(0.5 * (lo + hi));
                    break;
                }
                t += march_step;
            }
            let color = match hit {
                Some(t) => {
                    let x = cam.pos[0] + dir[0] * t;
                    let z = cam.pos[2] + dir[2] * t;
                    let h = grid_at(grid, x, z);
                    let (normal, slope) = slope_and_normal(grid, x, z);
                    let lit_c = lit(base(x, z, h, slope), normal, sun);
                    let raw = [lit_c[0] / 255.0, lit_c[1] / 255.0, lit_c[2] / 255.0];
                    let fog = smoothstep((t - 1400.0) / 900.0) * 0.88;
                    mix(raw, HORIZON, fog)
                }
                None => sky_color(dir),
            };
            *slot = [
                (color[0] * 255.0).clamp(0.0, 255.0).round() as u8,
                (color[1] * 255.0).clamp(0.0, 255.0).round() as u8,
                (color[2] * 255.0).clamp(0.0, 255.0).round() as u8,
            ];
        }
    });
    pixels
}

/// A 5x7 bitmap glyph for the strength labels, one bit per column from the left.
fn glyph(ch: char) -> [u8; 7] {
    match ch {
        '0' => [
            0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
        ],
        '1' => [
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        '.' => [0, 0, 0, 0, 0, 0b00110, 0b00110],
        '5' => [
            0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
        ],
        'x' => [0, 0, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001],
        _ => [0; 7],
    }
}

fn write_composite(
    path: &Path,
    panels: &[Vec<[u8; 3]>],
    panel_w: usize,
    panel_h: usize,
    labels: &[&str],
    columns: usize,
) {
    let width = panel_w * columns;
    let height = (panel_h + LABEL_H) * panels.len().div_ceil(columns);
    let mut pixels = vec![[22u8, 24u8, 28u8]; width * height];
    for (k, panel) in panels.iter().enumerate() {
        let x0 = k % columns * panel_w;
        let y0 = k / columns * (panel_h + LABEL_H);
        for py in 0..panel_h {
            for px in 0..panel_w {
                pixels[(y0 + py + LABEL_H) * width + x0 + px] = panel[py * panel_w + px];
            }
        }
        // A thin divider between panels.
        if x0 > 0 {
            for py in y0..y0 + LABEL_H + panel_h {
                if x0 < width {
                    pixels[py * width + x0] = [70, 72, 78];
                }
            }
        }
    }
    // The labels are centred over each panel; draw them with a panel-sized width.
    for (k, label) in labels.iter().enumerate() {
        let x0 = k % columns * panel_w;
        let y0 = k / columns * (panel_h + LABEL_H);
        let scale = 3usize;
        let advance = 6 * scale;
        let total = label.chars().count() * advance - scale;
        let text_x = x0 + (panel_w - total) / 2;
        let text_y = y0 + (LABEL_H - 7 * scale) / 2;
        for (ci, ch) in label.chars().enumerate() {
            let g = glyph(ch);
            for (ry, bits) in g.iter().enumerate() {
                for rx in 0..5 {
                    if bits & (1 << (4 - rx)) != 0 {
                        for sy in 0..scale {
                            for sx in 0..scale {
                                let px = text_x + ci * advance + rx * scale + sx;
                                let py = text_y + ry * scale + sy;
                                if px < width && py < height {
                                    pixels[py * width + px] = [238, 238, 240];
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    let file = BufWriter::new(File::create(path).expect("create picture"));
    let mut encoder = png::Encoder::new(file, width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::High);
    encoder
        .write_header()
        .expect("png header")
        .write_image_data(&pixels.iter().flatten().copied().collect::<Vec<u8>>())
        .expect("png data");
    let bytes = std::fs::metadata(path).expect("picture metadata").len();
    println!(
        "wrote {} ({:.0} KiB)",
        path.display(),
        bytes as f64 / 1024.0
    );
    assert!(bytes < 1_000_000, "{} is over 1 MB", path.display());
}

/// What the steps moved, in metres, at each strength, and where they put steep risers on
/// ground that is gentle at 0x. Prints the numbers behind the handoff's honest reading.
fn report_steps(name: &str, grids: &[Vec<f64>]) {
    let at = |grid: &[f64], c: usize, r: usize| grid[r * GRID + c];
    let slope = |grid: &[f64], c: usize, r: usize| {
        let x = (c + 1).min(GRID - 1);
        let x0 = c.saturating_sub(1);
        let z = (r + 1).min(GRID - 1);
        let z0 = r.saturating_sub(1);
        let dx = (at(grid, x, r) - at(grid, x0, r)) / ((x - x0) as f64 * GRID_STEP_M);
        let dz = (at(grid, c, z) - at(grid, c, z0)) / ((z - z0) as f64 * GRID_STEP_M);
        (dx * dx + dz * dz).sqrt()
    };
    let mut gentle_total = 0usize;
    let mut gentle_steep = 0usize;
    let mut worst: Option<(f64, f64, f64, f64, f64)> = None;
    for r in 0..GRID {
        for c in 0..GRID {
            let base = slope(&grids[0], c, r);
            let stepped = slope(&grids[3], c, r);
            let moved = (at(&grids[3], c, r) - at(&grids[0], c, r)).abs();
            if base < 0.14 {
                gentle_total += 1;
                if moved > 0.5 && stepped > 0.45 && stepped > base + 0.25 {
                    gentle_steep += 1;
                    let x = -HALF_M + c as f64 * GRID_STEP_M;
                    let z = -HALF_M + r as f64 * GRID_STEP_M;
                    let score = moved;
                    if worst.is_none_or(|w| score > w.0) {
                        worst = Some((score, x, z, base, stepped));
                    }
                }
            }
        }
    }
    let mut notes: Vec<String> = Vec::new();
    for (k, scale) in SCALES.iter().enumerate().skip(1) {
        let mut max = 0.0f64;
        let mut moved = 0usize;
        for (&base, &stepped) in grids[0].iter().zip(&grids[k]) {
            let d = (stepped - base).abs();
            max = max.max(d);
            moved += usize::from(d > 2.0);
        }
        notes.push(format!(
            "{scale}x max {max:.1} m, >2 m at {:.1}%",
            100.0 * moved as f64 / (GRID * GRID) as f64
        ));
    }
    let gentle = if gentle_total == 0 {
        "none".to_string()
    } else {
        format!(
            "{} of {} gentle samples ({:.1}% of base slope < 8 deg) get a steep riser; worst at ({:.0}, {:.0}) m: slope {:.2} -> {:.2}, moved {:.1} m",
            gentle_steep,
            gentle_total,
            100.0 * gentle_steep as f64 / gentle_total as f64,
            worst.map_or(0.0, |w| w.1),
            worst.map_or(0.0, |w| w.2),
            worst.map_or(0.0, |w| w.3),
            worst.map_or(0.0, |w| w.4),
            worst.map_or(0.0, |w| w.0)
        )
    };
    println!(
        "{name}: step moves the ground at {}; gentle-ground stairs at 1.5x: {gentle}",
        notes.join(", ")
    );
}

fn render_place(base: &Planet, place: &Place, out: &Path, threads: usize) {
    let started = Instant::now();
    let (right, north) = local_basis(place.dir);
    let radius_m = base.sea_radius() / VOXELS_PER_METRE;
    let mut grids: Vec<Vec<f64>> = Vec::with_capacity(SCALES.len());
    for &scale in &SCALES {
        let planet = base.clone().with_strata_scale(scale);
        grids.push(sample_heights(
            &planet, place, right, north, radius_m, threads,
        ));
    }
    // The cached height equals the fresh one at the centre of the window.
    let fresh = base.ground_height(place.dir) / VOXELS_PER_METRE;
    let cached = grids[2][(GRID / 2) * GRID + GRID / 2];
    assert!(
        (fresh - cached).abs() < 1e-3,
        "cached ground height {cached} against fresh {fresh}"
    );
    eprintln!(
        "{}: sampled {} grids of {}x{} in {:.1}s",
        place.name,
        grids.len(),
        GRID,
        GRID,
        started.elapsed().as_secs_f64()
    );
    report_steps(place.name, &grids);
    let camera = choose_camera(&grids[2]);
    let render_started = Instant::now();
    let top: Vec<Vec<[u8; 3]>> = grids.iter().map(|grid| render_top(grid, threads)).collect();
    let ground: Vec<Vec<[u8; 3]>> = grids
        .iter()
        .map(|grid| {
            render_ground(grid, &camera, threads, &|_, _, h, slope| {
                ground_color(h, slope)
            })
        })
        .collect();
    eprintln!(
        "{}: rendered in {:.1}s; camera at ({:.0}, {:.0}) m, eye {:.1} m above sea",
        place.name,
        render_started.elapsed().as_secs_f64(),
        camera.pos[0],
        camera.pos[2],
        camera.pos[1]
    );
    let top_path = out.join(format!("strata-{}-top.png", place.name));
    let ground_path = out.join(format!("strata-{}-ground.png", place.name));
    write_composite(&top_path, &top, TOP_PANEL, TOP_PANEL, &LABELS, 4);
    write_composite(&ground_path, &ground, GROUND_W, GROUND_H, &LABELS, 2);
    let bare = base.clone().without_plants();
    let materials = MaterialTable::built_in();
    let rock = render_ground(&grids[2], &camera, threads, &|x, z, _, _| {
        let up = norm(point_at(place.dir, right, north, x, z, radius_m));
        let top = bare.sea_radius() + bare.ground_height(up);
        // The first solid Voxel at or under the ground there.
        (0..60)
            .find_map(|down| {
                let at = up.map(|u| (u * (top - 0.5 - f64::from(down))).floor() as i32);
                bare.voxel(VoxelCoord(at))
            })
            .and_then(|material| materials.get(material))
            .map_or([1.0, 0.0, 1.0], |m| {
                m.colour.map(|c| f64::from(c).powf(1.0 / 2.2))
            })
    });
    let rock_path = out.join(format!("strata-{}-rock.png", place.name));
    write_composite(&rock_path, &[rock], GROUND_W, GROUND_H, &["1x"], 1);
}

fn main() {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let out = PathBuf::from(raw.first().expect("OUT_DIR"));
    let search_only = raw.iter().any(|a| a == "--search-only");
    let names: Vec<&str> = raw
        .iter()
        .skip(1)
        .filter(|a| a.as_str() != "--search-only")
        .map(String::as_str)
        .collect();
    let names = if names.is_empty() {
        vec!["canyon", "badlands", "alpine"]
    } else {
        names
    };
    let radius = scaling::radius_voxels(RADIUS_KM);
    let dir = cache::default_dir();
    let loaded = cache::load_or_build(dir.as_deref(), SEED, MAP_SIZE, radius, machine::threads());
    let map = loaded.map;
    print_clamps();
    let targets: [(ProvinceKind, &'static str); 4] = [
        (ProvinceKind::CanyonCountry, "canyon"),
        (ProvinceKind::Badlands, "badlands"),
        (ProvinceKind::Alpine, "alpine"),
        (ProvinceKind::CanyonCountry, "gentle"),
    ];
    let mut places: Vec<Place> = Vec::new();
    for (kind, name) in targets {
        if names.contains(&name) {
            let place = find_place(&map, kind, name);
            print_place(&place);
            places.push(place);
        }
    }
    if search_only {
        return;
    }
    std::fs::create_dir_all(&out).expect("OUT_DIR");
    let threads = machine::threads();
    let planet = Planet::new(map);
    for place in &places {
        render_place(&planet, place, &out, threads);
    }
}
