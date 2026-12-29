//! Finds the eight Province places of the look-dev shot list (#420), one for each Province kind, on
//! the pinned 100 km Planet, and writes `lookdev/province_shots.rs`. It draws a CPU picture from
//! each camera and a hillshade of the ground round it, to check the choice by eye without a GPU.
//!
//! A place is **typical**, not extreme. Candidates are every 24th texel of the map; those that have
//! the kind's signature (a river between walls for the alpine valley, and so on) are ranked by each
//! of the kind's measures, and the one nearest the 60th percentile in all of them is taken.
//!
//! ```sh
//! cargo run --release -p planet-gen --example province_places -- OUT_DIR [SHOTS.rs]
//! ```

// A tool run by hand whose output is checked in, not generation.
#![allow(clippy::disallowed_methods)]

use std::f64::consts::{FRAC_PI_2, TAU};
use std::fmt::Write as _;
use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use brick_store::VOXELS_PER_METRE as VPM;
use planet_gen::planet::{PictureGround, Planet, tangents};
use planet_gen::provinces::ProvinceKind;
use planet_gen::world_map::{ELEVATION_UNITS_PER_METRE, FjordReport, NO_LAKE, WorldMap, scaling};

const SEED: u64 = 0xB4A7_A9AC;
const SIZE: u32 = 4096;
/// Texels between candidates, and how near a face's edge one may be.
const STEP: usize = 24;
const MARGIN: usize = 144;
/// Half the window round a candidate, in texels (2.5 km), and texels between its samples.
const HALF: i64 = 64;
const SAMPLE: i64 = 4;
/// The percentile of each measure that the chosen place is nearest to.
const TYPICAL: f64 = 0.6;
/// The most measures a kind has.
const MEASURES: usize = 2;
/// The eight ways on the texel grid; way `k + 4` is opposite way `k`.
const WAYS: [(i64, i64); 8] = [
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
    (-1, -1),
    (0, -1),
    (1, -1),
];

type V3 = [f64; 3];

/// The kinds in the order of `ProvinceKind::ALL`: the shot's name and what it shows.
const SHOTS: [(&str, &str); 8] = [
    (
        "province alpine valley",
        "an alpine valley: a river floor between high walls, the peaks behind",
    ),
    (
        "province fjord",
        "a fjord: a narrow arm of the sea between steep walls",
    ),
    (
        "province canyon",
        "canyon country: a river cut into flat-topped ground",
    ),
    (
        "province lowland river",
        "rolling lowland: a wide river across low ground",
    ),
    (
        "province karst",
        "karst: broken ground of closely spaced hills and hollows",
    ),
    (
        "province coastal range",
        "a coastal range: mountains that stand straight out of the sea",
    ),
    (
        "province badlands",
        "badlands: bare ground cut into many steep gullies",
    ),
    (
        "province moor",
        "highland moor: high, gentle ground with lakes in it",
    ),
];

#[derive(Clone, Copy)]
struct Candidate {
    face: usize,
    i: i64,
    j: i64,
    measures: [f64; MEASURES],
}

struct Finder<'a> {
    planet: &'a Planet,
    map: &'a WorldMap,
    texel_m: f64,
}

impl Finder<'_> {
    fn height(&self, face: usize, i: i64, j: i64) -> f64 {
        f64::from(self.map.texel(face, i as u32, j as u32).elevation)
            / f64::from(ELEVATION_UNITS_PER_METRE)
    }

    fn kind(&self, face: usize, i: i64, j: i64) -> ProvinceKind {
        let up = self.map.texel_direction(face, i as u32, j as u32);
        let provinces = self.map.provinces();
        provinces.sites()[provinces.nearest_site(up)].kind
    }

    /// The most the ground rises above `floor` within `reach` texels along `way`.
    fn rise(&self, face: usize, i: i64, j: i64, way: usize, reach: i64, floor: f64) -> f64 {
        let (dx, dy) = WAYS[way];
        let steps = if dx != 0 && dy != 0 {
            (reach as f64 / std::f64::consts::SQRT_2) as i64
        } else {
            reach
        };
        (1..=steps)
            .map(|k| self.height(face, i + dx * k, j + dy * k) - floor)
            .fold(0.0, f64::max)
    }

    /// The lower of the two walls across a channel at a texel, and the way along the channel.
    fn walls(&self, face: usize, i: i64, j: i64, reach: i64, floor: f64) -> (f64, usize) {
        let rises: [f64; 8] = std::array::from_fn(|w| self.rise(face, i, j, w, reach, floor));
        let along = (0..4)
            .min_by(|&a, &b| (rises[a] + rises[a + 4]).total_cmp(&(rises[b] + rises[b + 4])))
            .expect("four axes");
        let across = (along + 2) % 8;
        (rises[across].min(rises[(across + 4) % 8]), along)
    }

    /// How many steps of sea there are from a texel along `way`, at most `reach`.
    fn sea_run(&self, face: usize, i: i64, j: i64, way: usize, reach: i64) -> i64 {
        let (dx, dy) = WAYS[way];
        (1..=reach)
            .find(|&k| self.height(face, i + dx * k, j + dy * k) > 0.0)
            .map_or(reach, |k| k - 1)
    }

    /// The candidate at a lattice point, if it has the signature of its kind.
    fn candidate(&self, face: usize, i: usize, j: usize) -> Option<(usize, Candidate)> {
        let (mut i, mut j) = (i as i64, j as i64);
        let kind = self.kind(face, i, j);
        // The spot moves from the lattice point to what the kind is about: an alpine or a lowland
        // valley stands on the largest river near it, a canyon on the river (a quarter of a river's
        // catchment will do) between the highest walls, a fjord on the sea between the highest.
        if matches!(
            kind,
            ProvinceKind::Alpine
                | ProvinceKind::Fjordland
                | ProvinceKind::CanyonCountry
                | ProvinceKind::RollingLowland
        ) {
            let around: i64 = match kind {
                ProvinceKind::Alpine => 12,
                _ => 20,
            };
            let least = self.map.river_threshold().saturating_sub(32);
            let mut best: Option<(f64, i64, i64)> = None;
            for y in (j - around..=j + around).step_by(2) {
                for x in (i - around..=i + around).step_by(2) {
                    let t = self.map.texel(face, x as u32, y as u32);
                    let h = self.height(face, x, y);
                    let river = t.lake == NO_LAKE && h > 0.0;
                    let score = match kind {
                        ProvinceKind::Fjordland => {
                            (h <= 0.0).then(|| self.walls(face, x, y, 30, 0.0).0)
                        }
                        ProvinceKind::CanyonCountry => {
                            (river && t.drainage >= least).then(|| self.walls(face, x, y, 13, h).0)
                        }
                        _ => (river && t.drainage >= self.map.river_threshold())
                            .then(|| f64::from(t.drainage)),
                    };
                    if let Some(score) = score
                        && best.is_none_or(|b| score > b.0)
                    {
                        best = Some((score, x, y));
                    }
                }
            }
            (_, i, j) = best?;
        }
        // The kind holds round the spot, not only at it.
        let r = 40;
        let round = [
            (0, 0),
            (r, 0),
            (-r, 0),
            (0, r),
            (0, -r),
            (r, r),
            (-r, r),
            (r, -r),
            (-r, -r),
        ];
        let inside = round
            .iter()
            .filter(|(x, y)| self.kind(face, i + x, j + y) == kind)
            .count();
        if inside < 8 || self.kind(face, i, j) != kind {
            return None;
        }

        let here = self.height(face, i, j);
        let (mut low, mut high, mut sea, mut lakes, mut steep, mut knobs, mut samples) =
            (f64::MAX, f64::MIN, 0u32, 0u32, 0u32, 0u32, 0u32);
        for y in (j - HALF..=j + HALF).step_by(SAMPLE as usize) {
            for x in (i - HALF..=i + HALF).step_by(SAMPLE as usize) {
                samples += 1;
                let h = self.height(face, x, y);
                if h <= 0.0 {
                    sea += 1;
                    continue;
                }
                low = low.min(h);
                high = high.max(h);
                if self.map.texel(face, x as u32, y as u32).lake != NO_LAKE {
                    lakes += 1;
                }
                let step = WAYS
                    .iter()
                    .step_by(2)
                    .map(|(a, b)| (self.height(face, x + a, y + b) - h).abs())
                    .fold(0.0, f64::max);
                // Over 20 degrees: at this grid few texels are over 30.
                if step / self.texel_m > 0.364 {
                    steep += 1;
                }
                // A knob: higher than the eight samples round it, by 8 m on their mean.
                let around = WAYS.map(|(a, b)| self.height(face, x + a * SAMPLE, y + b * SAMPLE));
                if around.iter().all(|&n| h > n) && h - around.iter().sum::<f64>() / 8.0 > 8.0 {
                    knobs += 1;
                }
            }
        }
        let sea_share = f64::from(sea) / f64::from(samples);
        let steep_share = f64::from(steep) / f64::from((samples - sea).max(1));
        let relief = high - low;
        let reach = |m: f64| (m / self.texel_m).round() as i64;
        let drainage = f64::from(self.map.texel(face, i as u32, j as u32).drainage);

        // A gully: lower than the samples on two opposite sides of it, by 6 m.
        let gullies = || {
            let mut n = 0u32;
            for y in (j - HALF..=j + HALF).step_by(SAMPLE as usize) {
                for x in (i - HALF..=i + HALF).step_by(SAMPLE as usize) {
                    let h = self.height(face, x, y) + 6.0;
                    let lower = |a: i64, b: i64| {
                        h < self
                            .height(face, x + a, y + b)
                            .min(self.height(face, x - a, y - b))
                    };
                    n += u32::from(h > 6.0 && (lower(SAMPLE, 0) || lower(0, SAMPLE)));
                }
            }
            f64::from(n)
        };
        let measures = match kind {
            ProvinceKind::Alpine => {
                let (wall, _) = self.walls(face, i, j, reach(1200.0), here);
                (wall >= 200.0 && sea_share == 0.0).then_some([wall, relief])?
            }
            ProvinceKind::Fjordland => {
                if here > 0.0 {
                    return None;
                }
                let (wall, along) = self.walls(face, i, j, reach(1200.0), 0.0);
                let across = (along + 2) % 8;
                let width = self.sea_run(face, i, j, across, 30)
                    + self.sea_run(face, i, j, (across + 4) % 8, 30);
                let length = self.sea_run(face, i, j, along, 40).max(self.sea_run(
                    face,
                    i,
                    j,
                    (along + 4) % 8,
                    40,
                ));
                (wall >= 150.0 && width <= 30 && length >= 30)
                    .then_some([wall, width as f64 * self.texel_m])?
            }
            ProvinceKind::CanyonCountry => {
                let (wall, _) = self.walls(face, i, j, reach(500.0), here);
                (wall >= 60.0 && sea_share == 0.0).then_some([wall, relief])?
            }
            ProvinceKind::RollingLowland => {
                (relief <= 450.0 && sea_share < 0.05).then_some([drainage, relief])?
            }
            ProvinceKind::KarstTowers => {
                (sea_share < 0.05 && knobs >= 3).then_some([f64::from(knobs), relief])?
            }
            ProvinceKind::CoastalRanges => {
                ((0.25..=0.6).contains(&sea_share) && high >= 200.0).then_some([high, sea_share])?
            }
            ProvinceKind::Badlands => {
                (sea_share < 0.05 && lakes < 5 && relief <= 900.0 && steep_share >= 0.15)
                    .then(|| [steep_share, gullies()])?
            }
            ProvinceKind::HighlandMoor => (sea_share < 0.05 && lakes >= 6 && relief <= 350.0)
                .then_some([f64::from(lakes), relief])?,
        };
        Some((
            usize::from(kind.number()),
            Candidate {
                face,
                i,
                j,
                measures,
            },
        ))
    }
}

/// The candidate nearest the [`TYPICAL`] percentile in every measure; the first of equals.
fn typical(candidates: &[Candidate]) -> Option<Candidate> {
    let sorted: [Vec<f64>; MEASURES] = std::array::from_fn(|m| {
        let mut values: Vec<f64> = candidates.iter().map(|c| c.measures[m]).collect();
        values.sort_by(f64::total_cmp);
        values
    });
    let score = |c: &Candidate| -> f64 {
        (0..MEASURES)
            .map(|m| {
                let below = sorted[m].partition_point(|&v| v < c.measures[m]);
                (below as f64 / sorted[m].len() as f64 - TYPICAL).abs()
            })
            .sum()
    };
    candidates
        .iter()
        .min_by(|a, b| score(a).total_cmp(&score(b)))
        .copied()
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn add(a: V3, b: V3, k: f64) -> V3 {
    std::array::from_fn(|i| a[i] + b[i] * k)
}

fn unit(a: V3) -> V3 {
    let n = dot(a, a).sqrt();
    a.map(|c| c / n)
}

fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The part of `way` that runs along the ground at `up`, as a unit vector.
fn flat(way: V3, up: V3) -> V3 {
    unit(add(way, up, -dot(way, up)))
}

struct Camera {
    position: V3,
    target: V3,
    way: V3,
}

impl Finder<'_> {
    /// The direction `metres` along `way` from `up`.
    fn walk(&self, up: V3, way: V3, metres: f64) -> V3 {
        unit(add(up, way, metres * VPM / self.planet.sea_radius()))
    }

    /// The ground's height over the sea in metres, the sea's where the ground is under it.
    fn ground(&self, up: V3, cache: &mut PictureGround) -> f64 {
        (self.planet.ground_height_cached(up, cache) / VPM).max(0.0)
    }

    fn at(&self, up: V3, metres: f64) -> V3 {
        unit(up).map(|u| u * (self.planet.sea_radius() + metres * VPM))
    }

    /// The camera for the chosen spot of a kind.
    fn camera(&self, kind: ProvinceKind, c: Candidate) -> Camera {
        let cache = &mut PictureGround::default();
        let spot = self.map.texel_direction(c.face, c.i as u32, c.j as u32);
        let (ahead, aside) = tangents(spot);
        let heading = |k: u32| {
            let a = f64::from(k) * TAU / 32.0;
            add(ahead.map(|v| v * a.cos()), aside, a.sin())
        };
        let floor = self.ground(spot, cache);

        // Back from the spot, height above its floor, forward to the target, the target's height.
        let (back, height, forward, lift) = match kind {
            ProvinceKind::Alpine => (500.0, 170.0, 900.0, 90.0),
            ProvinceKind::Fjordland => (900.0, 130.0, 900.0, 50.0),
            ProvinceKind::CanyonCountry => (350.0, c.measures[0] * 1.5 + 90.0, 700.0, 10.0),
            ProvinceKind::RollingLowland => (500.0, 220.0, 500.0, 0.0),
            ProvinceKind::KarstTowers => (700.0, 170.0, 500.0, 0.0),
            ProvinceKind::CoastalRanges => (1500.0, 130.0, 300.0, 60.0),
            ProvinceKind::Badlands => (450.0, 220.0, 500.0, 0.0),
            ProvinceKind::HighlandMoor => (500.0, 200.0, 500.0, 0.0),
        };

        // Which way the camera looks.
        let way = match kind {
            // Inland: from the sea round the spot to the land round it.
            ProvinceKind::CoastalRanges => {
                let mut sum = [0.0; 3];
                for k in 0..32 {
                    for m in [400.0, 900.0, 1400.0, 1900.0] {
                        let up = self.walk(spot, heading(k), m);
                        let sign = if self.ground(up, cache) > 0.0 {
                            1.0
                        } else {
                            -1.0
                        };
                        sum = add(sum, heading(k), sign);
                    }
                }
                unit(sum)
            }
            // At the lakes.
            ProvinceKind::HighlandMoor => {
                let water = |k: u32| {
                    (1..=30)
                        .flat_map(|s| [-3i32, 0, 3].map(|d| (s, d)))
                        .filter(|&(s, d)| {
                            let up = self.walk(
                                spot,
                                heading((k as i32 + d).rem_euclid(32) as u32),
                                f64::from(s) * 60.0,
                            );
                            self.map.sample(up).lake != NO_LAKE
                        })
                        .count()
                };
                heading(
                    (0..32)
                        .max_by_key(|&k| water(k))
                        .expect("thirty-two headings"),
                )
            }
            // Across the gullies: the heading along which the ground goes up and down the most.
            ProvinceKind::Badlands => {
                let mut cut = |k: u32| {
                    let h: Vec<f64> = (2..=30)
                        .map(|s| {
                            self.ground(self.walk(spot, heading(k), f64::from(s) * 30.0), cache)
                        })
                        .collect();
                    let total: f64 = h.windows(2).map(|w| (w[1] - w[0]).abs()).sum();
                    total - (h[h.len() - 1] - h[0]).abs()
                };
                let scores: Vec<f64> = (0..32).map(&mut cut).collect();
                heading(
                    (0..32u32)
                        .max_by(|&a, &b| scores[a as usize].total_cmp(&scores[b as usize]))
                        .expect("thirty-two headings"),
                )
            }
            // Down the valley: the heading with the least ground in the way, ahead and behind.
            _ => {
                let mut blocked = |k: u32| {
                    let mut most = |sign: f64, to: f64| {
                        (1..=18)
                            .map(|s| {
                                let up =
                                    self.walk(spot, heading(k), sign * to * f64::from(s) / 18.0);
                                self.ground(up, cache) - floor
                            })
                            .fold(0.0, f64::max)
                    };
                    most(1.0, forward + 600.0) + 0.7 * most(-1.0, back)
                };
                let scores: Vec<f64> = (0..32).map(&mut blocked).collect();
                heading(
                    (0..32u32)
                        .min_by(|&a, &b| scores[a as usize].total_cmp(&scores[b as usize]))
                        .expect("thirty-two headings"),
                )
            }
        };

        // The moor looks at the nearest lake along its way.
        let forward = if kind == ProvinceKind::HighlandMoor {
            (1..=60)
                .map(|s| f64::from(s) * 30.0)
                .find(|&m| self.map.sample(self.walk(spot, way, m)).lake != NO_LAKE)
                .map_or(forward, |m| (m + 100.0).max(300.0))
        } else {
            forward
        };
        let eye_at = self.walk(spot, way, -back);
        let look_at = self.walk(spot, way, forward);
        let target_height = self.ground(look_at, cache) + lift;
        // An alpine valley of a cold range holds a Glacier, which the ground's height leaves out:
        // that much higher the camera is over the ice and not in it.
        let clear = if kind == ProvinceKind::Alpine {
            250.0
        } else {
            60.0
        };
        let mut eye_height = (floor + height).max(self.ground(eye_at, cache) + clear);
        // Raise the camera until the ground does not hide the target.
        for _ in 0..20 {
            let (a, b) = (self.at(eye_at, eye_height), self.at(look_at, target_height));
            let hidden = (1..48).any(|s| {
                let p = add(a, add(b, a, -1.0), f64::from(s) / 60.0);
                let below = (dot(p, p).sqrt() - self.planet.sea_radius()) / VPM;
                below < self.ground(unit(p), cache) + 8.0
            });
            if !hidden {
                break;
            }
            eye_height += 30.0;
        }
        Camera {
            position: self.at(eye_at, eye_height),
            target: self.at(look_at, target_height),
            way: flat(add(look_at, eye_at, -1.0), spot),
        }
    }

    /// The typical one of the fjords (by its walls and its length), seen from over its own water,
    /// looking in from the mouth's side.
    fn fjord(&self, fjords: &[FjordReport]) -> Option<(Candidate, Camera)> {
        let metres =
            |a: V3, b: V3| dot(a, b).clamp(-1.0, 1.0).acos() * self.planet.sea_radius() / VPM;
        let spots: Vec<(usize, Candidate)> = fjords
            .iter()
            .enumerate()
            .filter(|(_, f)| f.path.len() > 2)
            .map(|(n, f)| {
                let (face, i, j) = self.map.locate(f.path[f.path.len() / 2]);
                let (i, j) = (i64::from(i), i64::from(j));
                let length: f64 = f.path.windows(2).map(|w| metres(w[0], w[1])).sum();
                let wall = if (40..i64::from(SIZE) - 40).contains(&i)
                    && (40..i64::from(SIZE) - 40).contains(&j)
                {
                    self.walls(face, i, j, 30, 0.0).0
                } else {
                    0.0
                };
                println!(
                    "fjord {n}: {:.1} km, wall {wall:.0} m, depth {:.0} m, rare {}",
                    length / 1000.0,
                    f.depth_m,
                    f.rare
                );
                let c = Candidate {
                    face,
                    i,
                    j,
                    measures: [wall, length],
                };
                (n, c)
            })
            .filter(|(_, c)| c.measures[0] > 0.0)
            .collect();
        let all: Vec<Candidate> = spots.iter().map(|&(_, c)| c).collect();
        let chosen = typical(&all)?;
        let &(n, _) = spots
            .iter()
            .find(|(_, c)| (c.face, c.i, c.j) == (chosen.face, chosen.i, chosen.j))?;
        let path = &fjords[n].path;
        let middle = path.len() / 2;
        // The point of the path `far` metres from its middle, towards the mouth (-1) or the head.
        let along = |way: i64, far: f64| {
            let (mut k, mut gone) = (middle as i64, 0.0);
            while gone < far && (0..path.len() as i64).contains(&(k + way)) {
                gone += metres(path[k as usize], path[(k + way) as usize]);
                k += way;
            }
            path[k as usize]
        };
        let (eye_at, look_at) = (along(-1, 900.0), along(1, 900.0));
        println!("fjord {n} chosen");
        Some((
            chosen,
            Camera {
                position: self.at(eye_at, 130.0),
                target: self.at(look_at, 60.0),
                way: flat(add(look_at, eye_at, -1.0), unit(path[middle])),
            },
        ))
    }

    /// A picture from the camera, a column at a time: the shape of the ground, not the game's look.
    fn view(&self, camera: &Camera, path: &Path) {
        const W: usize = 640;
        const H: usize = 360;
        let up = unit(camera.position);
        let forward = unit(add(camera.target, camera.position, -1.0));
        let pitch = dot(forward, up).asin();
        let ahead = flat(forward, up);
        let right = cross(ahead, up);
        let focal = (H as f64 / 2.0) / 35f64.to_radians().tan();
        let sun = {
            let (bearing, elevation) = (-70f64.to_radians(), 25f64.to_radians());
            let level = add(ahead.map(|v| v * bearing.cos()), right, bearing.sin());
            unit(add(level.map(|v| v * elevation.cos()), up, elevation.sin()))
        };
        let columns: Vec<usize> = (0..W).collect();
        let drawn = machine::par_map(&columns, 16, machine::threads(), |&x| {
            let cache = &mut PictureGround::default();
            let yaw = ((x as f64 + 0.5 - W as f64 / 2.0) / focal).atan();
            let level = add(ahead.map(|v| v * yaw.cos()), right, yaw.sin());
            let mut column = [[0u8; 3]; H];
            for (row, pixel) in column.iter_mut().enumerate() {
                let t = (row as f64 / H as f64).min(1.0);
                *pixel = rgb([0.55 + 0.25 * t, 0.68 + 0.18 * t, 0.9]);
            }
            let mut lowest = H;
            let mut s = 8.0;
            while s < 25_000.0 && lowest > 0 {
                let there = self.walk(up, level, s);
                let raw = self.planet.ground_height_cached(there, cache) / VPM;
                let height = raw.max(0.0);
                let v = add(self.at(there, height), camera.position, -1.0);
                let rise = dot(v, up);
                let run = (dot(v, v) - rise * rise).max(1.0).sqrt();
                let angle = rise.atan2(run) - pitch;
                let row = (H as f64 / 2.0 - focal / yaw.cos() * angle.tan()).max(0.0) as usize;
                if row < lowest {
                    let colour = if raw <= 0.0 {
                        [0.14, 0.30, 0.50]
                    } else {
                        let e = (s * 0.004).max(2.0);
                        let (t1, t2) = tangents(there);
                        let dx = (self.ground(self.walk(there, t1, e), cache) - height) / e;
                        let dy = (self.ground(self.walk(there, t2, e), cache) - height) / e;
                        let normal = unit(add(add(there, t1, -dx), t2, -dy));
                        let lit = 0.35 + 0.85 * dot(normal, sun).max(0.0);
                        let flatness = dot(normal, there);
                        let t = self.map.sample(there);
                        let wet = t.lake != NO_LAKE || t.drainage >= self.map.river_threshold();
                        let base = if flatness < 0.82 {
                            [0.52, 0.47, 0.42]
                        } else if wet {
                            [0.14, 0.30, 0.50]
                        } else {
                            [0.42, 0.56, 0.30]
                        };
                        base.map(|c| c * lit)
                    };
                    let haze = 1.0 - (-s / 14_000.0).exp();
                    let colour: [f64; 3] = std::array::from_fn(|c| {
                        colour[c] * (1.0 - haze) + [0.72, 0.80, 0.92][c] * haze
                    });
                    column[row..lowest].fill(rgb(colour));
                    lowest = row;
                }
                s += (s * 0.004).max(3.0);
            }
            column
        });
        let mut pixels = Vec::with_capacity(W * H * 3);
        for row in 0..H {
            for column in &drawn {
                pixels.extend_from_slice(&column[row]);
            }
        }
        write_png(path, W as u32, H as u32, &pixels);
    }

    /// A hillshade of 9.8 km round the spot, a pixel a texel, with the camera and its way on it.
    fn chart(&self, c: Candidate, camera: &Camera, path: &Path) {
        const W: i64 = 256;
        let last = i64::from(self.map.size()) - 2;
        let (i0, j0) = (
            (c.i - W / 2).clamp(1, last - W),
            (c.j - W / 2).clamp(1, last - W),
        );
        let mut pixels = Vec::with_capacity((W * W * 3) as usize);
        for j in j0..j0 + W {
            for i in i0..i0 + W {
                let h = self.height(c.face, i, j);
                let dx = (self.height(c.face, i + 1, j) - self.height(c.face, i - 1, j))
                    / (2.0 * self.texel_m);
                let dy = (self.height(c.face, i, j + 1) - self.height(c.face, i, j - 1))
                    / (2.0 * self.texel_m);
                let normal = unit([-dx * 2.0, -dy * 2.0, 1.0]);
                let lit = 0.3 + 0.85 * dot(normal, unit([-0.5, -0.6, 0.62])).max(0.0);
                let t = self.map.texel(c.face, i as u32, j as u32);
                let colour = if h <= 0.0 {
                    [0.14, 0.30, 0.55]
                } else if t.lake != NO_LAKE || t.drainage >= self.map.river_threshold() {
                    [0.20, 0.45, 0.85]
                } else {
                    let k = (h / 1200.0).clamp(0.0, 1.0);
                    [0.45 + 0.4 * k, 0.65 + 0.1 * k, 0.35 + 0.45 * k].map(|v| v * lit)
                };
                pixels.extend_from_slice(&rgb(colour));
            }
        }
        // The camera (a red square) and its way (a red line, 1.5 km).
        let eye = unit(camera.position);
        for s in 0..=150 {
            let (face, i, j) = self
                .map
                .locate(self.walk(eye, camera.way, f64::from(s) * 10.0));
            if face != c.face {
                continue;
            }
            let r = if s == 0 { 3 } else { 0 };
            for y in -r..=r {
                for x in -r..=r {
                    let (x, y) = (i64::from(i) - i0 + x, i64::from(j) - j0 + y);
                    if (0..W).contains(&x) && (0..W).contains(&y) {
                        let at = ((y * W + x) * 3) as usize;
                        pixels[at..at + 3].copy_from_slice(&[230, 30, 20]);
                    }
                }
            }
        }
        write_png(path, W as u32, W as u32, &pixels);
    }
}

fn rgb(c: [f64; 3]) -> [u8; 3] {
    c.map(|v| (v * 255.0).clamp(0.0, 255.0) as u8)
}

fn write_png(path: &Path, width: u32, height: u32, pixels: &[u8]) {
    let file = BufWriter::new(File::create(path).expect("create"));
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .expect("header")
        .write_image_data(pixels)
        .expect("data");
}

fn main() {
    let mut args = std::env::args().skip(1).map(PathBuf::from);
    let out = args
        .next()
        .expect("usage: province_places OUT_DIR [SHOTS.rs]");
    let shots_path = args.next();
    std::fs::create_dir_all(&out).expect("the folder");

    let radius = scaling::radius_voxels(100);
    let threads = machine::threads();
    // Built fresh: the fjords the ice cut are told by the build, not kept in the cache.
    let (map, times) = WorldMap::with_threads(SEED, SIZE, radius, threads);
    let planet = Planet::new(map).without_plants();
    let map = planet.map();
    for kind in ProvinceKind::ALL {
        let sites = map.provinces().sites();
        let n = sites.iter().filter(|s| s.kind == kind).count();
        println!("{}: {n} Province sites", kind.name());
    }
    let finder = Finder {
        planet: &planet,
        map,
        texel_m: f64::from(radius) / VPM * FRAC_PI_2 / f64::from(SIZE),
    };

    let lattice: Vec<(usize, usize, usize)> = (0..6)
        .flat_map(|face| {
            (MARGIN..SIZE as usize - MARGIN)
                .step_by(STEP)
                .flat_map(move |j| {
                    (MARGIN..SIZE as usize - MARGIN)
                        .step_by(STEP)
                        .map(move |i| (face, i, j))
                })
        })
        .collect();
    let started = std::time::Instant::now();
    let found = machine::par_map(&lattice, 512, threads, |&(face, i, j)| {
        finder.candidate(face, i, j)
    });

    println!("searched in {:?}", started.elapsed());
    let mut source = String::from(
        "//! The Province places of the shot list (#420), one for each Province kind. Written by\n\
         //! `cargo run --release -p planet-gen --example province_places`; do not edit by hand.\n\n\
         use super::{Key, Shot};\n\n",
    );
    let _ = write!(
        source,
        "/// The `GENERATOR_VERSION` the places were found on.\n\
         pub const PROVINCES_RECORDED_FOR: u32 = {};\n\n\
         /// In the order of `ProvinceKind::ALL`.\n\
         pub const PROVINCE_SHOTS: [Shot; 8] = [\n",
        planet_gen::GENERATOR_VERSION
    );
    let mut spots = String::new();
    for (number, kind) in ProvinceKind::ALL.iter().enumerate() {
        let candidates: Vec<Candidate> = found
            .iter()
            .flatten()
            .filter(|(k, _)| *k == number)
            .map(|(_, c)| *c)
            .collect();
        let (name, subject) = SHOTS[number];
        let (spot, camera) = if candidates.is_empty() && *kind == ProvinceKind::Fjordland {
            // No Fjordland Province on this Planet: one of the single fjords the ice cut in
            // another kind's ground.
            let Some((spot, camera)) = finder.fjord(&times.fjords) else {
                println!("{name}: no fjord");
                continue;
            };
            (spot, camera)
        } else {
            let Some(spot) = typical(&candidates) else {
                println!("{name}: no candidate");
                continue;
            };
            (spot, finder.camera(*kind, spot))
        };
        let up = finder
            .map
            .texel_direction(spot.face, spot.i as u32, spot.j as u32);
        let slug = name.replace(' ', "-");
        let _ = writeln!(spots, "{slug} {} {} {}", spot.face, spot.i, spot.j);
        finder.view(&camera, &out.join(format!("{slug}-view.png")));
        finder.chart(spot, &camera, &out.join(format!("{slug}-map.png")));
        let target = unit(camera.target);
        let (_, i, j) = finder.map.locate(target);
        println!(
            "{name}: {} candidates, spot lat {:.4} lon {:.4} (face {} texel {},{}), measures \
             {:.1} {:.1}, camera {:.0} m over the sea, target kind {:?} ({:.0} m), texel {i},{j}",
            candidates.len(),
            up[1].asin().to_degrees(),
            up[2].atan2(up[0]).to_degrees(),
            spot.face,
            spot.i,
            spot.j,
            spot.measures[0],
            spot.measures[1],
            (dot(camera.position, camera.position).sqrt() - planet.sea_radius()) / VPM,
            finder.map.province_at(target),
            (dot(camera.target, camera.target).sqrt() - planet.sea_radius()) / VPM,
        );

        // Two keys: a slow move of 60 m the way the camera looks.
        let step = camera.way.map(|v| v * 60.0 * VPM);
        let _ = write!(
            source,
            "    Shot {{\n        name: {name:?},\n        subject: {subject:?},\n        keys: &[\n"
        );
        for k in 0..2 {
            let k = f64::from(k);
            let (p, t) = (add(camera.position, step, k), add(camera.target, step, k));
            let _ = write!(
                source,
                "            Key {{\n                position: [{:?}, {:?}, {:?}],\n                \
                 target: [{:?}, {:?}, {:?}],\n                roll: 0.0,\n            }},\n",
                p[0], p[1], p[2], t[0], t[1], t[2]
            );
        }
        source.push_str(
            "        ],\n        frames: 90,\n        places: &[],\n        cave: None,\n    },\n",
        );
    }
    source.push_str("];\n");
    std::fs::write(out.join("spots.txt"), spots).expect("write the spots");
    if let Some(path) = shots_path {
        std::fs::write(&path, source).expect("write the shots");
    }
}
