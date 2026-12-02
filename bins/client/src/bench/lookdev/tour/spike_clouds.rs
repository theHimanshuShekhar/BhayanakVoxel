//! SPIKE (#323), throwaway: the cloud cost spike's bench. It replaces the standard phases when
//! `--clouds a|b` is given, builds the places of the look-dev tour (the real 320 km Planet), and
//! measures the clouds there: the cases of #323, each in the configurations that the spike compares.
//! Nothing here ships; measurement correctness matters more than the code's.

use std::error::Error;
use std::path::Path;
use std::time::Instant;

use planet_gen::planet::Planet;
use planet_gen::world_map::{TEST_MAP_SIZE, TEST_RADIUS, WorldMap};
use render::clouds::{CloudRes, CloudSettings, Counters, Regime};
use render::lod::Bands;
use render::sun::DEFAULT_ANGULAR_RADIUS;
use render::{Camera, Image, Look, Offscreen, Resolution};
use serde_json::{Value, json};

use super::world::{V3, World, add, mul, norm};
use super::{Found, Spot, find};
use crate::bench::args::{Args, CloudArgs};
use crate::bench::caves;
use crate::bench::convergence::score;
use crate::bench::lookdev::run::{RING, sun_at};
use crate::bench::path::{CameraPath, Keyframe};
use crate::bench::write_png;

/// Which built place a case is drawn in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Place {
    Valley,
    Range,
    Orbit,
}

struct Case {
    name: &'static str,
    note: &'static str,
    place: Place,
    regime: Regime,
    cover: Option<f32>,
    /// The sun's elevation over the horizon of the camera, in degrees.
    sun: f64,
}

const CASES: [Case; 6] = [
    Case {
        name: "broken",
        note: "ground under broken cumulus: clouds overhead and at the horizon (regime A)",
        place: Place::Valley,
        regime: Regime::A,
        cover: None,
        sun: 45.0,
    },
    Case {
        name: "overcast",
        note: "ground under overcast: a deck at 0.9 cover with cirrus above (regime B)",
        place: Place::Valley,
        regime: Regime::B,
        cover: Some(0.92),
        sun: 45.0,
    },
    Case {
        name: "inside",
        note: "inside a thick cloud (regime A at 0.6 cover, the densest point found by probe)",
        place: Place::Valley,
        regime: Regime::A,
        cover: Some(0.6),
        sun: 45.0,
    },
    Case {
        name: "peak",
        note: "a low layer round a peak: terrain in front of it and behind it (regime A)",
        place: Place::Range,
        regime: Regime::A,
        cover: None,
        sun: 35.0,
    },
    Case {
        name: "gap",
        note: "the gap between two layers: a deck below, cirrus above (regime B)",
        place: Place::Valley,
        regime: Regime::B,
        cover: None,
        sun: 45.0,
    },
    Case {
        name: "orbit",
        note: "orbit and a full Zoom descent as one path (regime A)",
        place: Place::Orbit,
        regime: Regime::A,
        cover: None,
        sun: 45.0,
    },
];

/// A built place: the GPU with the Planet round `site`.
struct Built {
    gpu: Offscreen,
    /// Direction of the place (unit) and the ground's height there, in metres.
    dir: V3,
    ground_m: f64,
}

fn camera_of(position: V3, target: V3) -> Camera {
    let key = Keyframe { position, target };
    CameraPath::new(vec![key, key]).radial().camera_at(0, 1)
}

fn percentile(values: &[f64], p: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let rank = ((sorted.len() as f64 * p).ceil() as usize).clamp(1, sorted.len());
    Some(sorted[rank - 1])
}

fn mean(values: &[f64]) -> Option<f64> {
    (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
}

/// The cloud passes' names, in the order they run.
const CLOUD_PASSES: [&str; 7] = [
    "cloud_noise",
    "cloud_grid",
    "cloud_shadow",
    "cloud_shadow_apply",
    "clouds",
    "clouds_temporal",
    "clouds_composite",
];

/// What a run of frames measured.
#[derive(Default)]
struct Measured {
    wall_ms: Vec<f64>,
    gpu_ms: Vec<f64>,
    /// Each cloud pass's times over the frames that ran it.
    passes: Vec<(&'static str, Vec<f64>)>,
    /// Per frame, all cloud passes' sum.
    cloud_ms: Vec<f64>,
    /// The refreshes of the grid and the shadow map over every frame drawn, warm-up included.
    fills: Vec<(&'static str, Vec<f64>)>,
    drawn: usize,
}

impl Measured {
    fn json(&self, frames: usize) -> Value {
        let passes: serde_json::Map<String, Value> = self
            .passes
            .iter()
            .filter(|(_, v)| !v.is_empty())
            .map(|(name, v)| {
                (
                    (*name).to_string(),
                    json!({
                        "frames": v.len(),
                        "mean_ms": mean(v),
                        "p99_ms": percentile(v, 0.99),
                        "max_ms": percentile(v, 1.0),
                        // Spread over every timed frame: what the pass costs a frame on average.
                        "amortised_ms": v.iter().sum::<f64>() / frames.max(1) as f64,
                    }),
                )
            })
            .collect();
        let fills: serde_json::Map<String, Value> = self
            .fills
            .iter()
            .map(|(name, v)| {
                (
                    (*name).to_string(),
                    json!({"rebuilds": v.len(), "frames_drawn": self.drawn,
                           "mean_ms_per_rebuild": mean(v), "max_ms": percentile(v, 1.0)}),
                )
            })
            .collect();
        json!({
            "frames": frames,
            "fills": fills,
            "frame_gpu_ms": {"mean": mean(&self.gpu_ms), "p99": percentile(&self.gpu_ms, 0.99), "max": percentile(&self.gpu_ms, 1.0)},
            "frame_wall_ms": {"mean": mean(&self.wall_ms), "p99": percentile(&self.wall_ms, 0.99), "max": percentile(&self.wall_ms, 1.0)},
            "cloud_ms": {"mean": mean(&self.cloud_ms), "p99": percentile(&self.cloud_ms, 0.99), "max": percentile(&self.cloud_ms, 1.0)},
            "passes": passes,
        })
    }
}

/// Draws `warm + frames` frames of `camera` (a slow yaw keeps the history reprojecting) and
/// measures the last `frames`.
fn measure(
    gpu: &mut Offscreen,
    path: &dyn Fn(u32) -> Camera,
    mut settings: CloudSettings,
    warm: u32,
    frames: u32,
) -> Measured {
    let mut m = Measured {
        passes: CLOUD_PASSES.iter().map(|n| (*n, Vec::new())).collect(),
        fills: ["cloud_grid", "cloud_shadow"]
            .iter()
            .map(|n| (*n, Vec::new()))
            .collect(),
        drawn: (warm + frames) as usize,
        ..Measured::default()
    };
    for i in 0..warm + frames {
        settings.time_s = i as f32 / 60.0;
        gpu.set_clouds(settings);
        let camera = path(i);
        let began = Instant::now();
        gpu.draw_upscaled_timed(&camera);
        let wall = began.elapsed().as_secs_f64() * 1e3;
        for (name, ms) in gpu.last_draw_pass_times() {
            if let Some((_, v)) = m.fills.iter_mut().find(|(n, _)| n == name) {
                v.push(*ms);
            }
        }
        if i < warm {
            continue;
        }
        m.wall_ms.push(wall);
        if let Some(total) = gpu.last_draw_times().gpu.and_then(|g| g.total_ms) {
            m.gpu_ms.push(total);
        }
        let mut sum = 0.0;
        for (name, ms) in gpu.last_draw_pass_times() {
            if let Some((_, v)) = m.passes.iter_mut().find(|(n, _)| n == name) {
                v.push(*ms);
                sum += *ms;
            }
        }
        m.cloud_ms.push(sum);
    }
    m
}

/// A camera that holds still but for a slow sway, which keeps the clouds' history reprojecting.
fn swaying(camera: Camera) -> impl Fn(u32) -> Camera {
    move |i| {
        let mut c = camera;
        c.yaw += 0.004 * (f64::from(i) * 0.05).sin();
        c
    }
}

struct Counted {
    json: Value,
}

fn counted(
    gpu: &mut Offscreen,
    path: &dyn Fn(u32) -> Camera,
    mut settings: CloudSettings,
    frames: u32,
) -> Counted {
    settings.counters = true;
    for i in 0..frames.max(4) {
        settings.time_s = i as f32 / 60.0;
        gpu.set_clouds(settings);
        gpu.draw_upscaled_timed(&path(i));
    }
    let c = gpu.read_cloud_counters().unwrap_or_default();
    let r = &c.raw;
    let f = |k: usize| f64::from(r[k]);
    let per = |a: usize, b: usize| (r[b] > 0).then(|| f(a) / f(b));
    Counted {
        json: json!({
            "rays": r[Counters::RAYS],
            "steps_per_ray_mean": per(Counters::STEPS, Counters::RAYS),
            "steps_per_ray_worst": r[Counters::STEPS_MAX],
            "light_samples_per_ray": per(Counters::LIGHT_SAMPLES, Counters::RAYS),
            "density_evals_per_ray": per(Counters::DENSITY_EVALS, Counters::RAYS),
            "grid_hit_share": per(Counters::GRID_HITS, Counters::LIGHT_SAMPLES),
            "impostor_rays": r[Counters::IMPOSTOR_RAYS],
            "bad_pixels": r[Counters::BAD],
            "radiance_max": f32::from_bits(r[Counters::L_MAX]),
            "inside_cloud_share": per(Counters::INSIDE, Counters::PIXELS),
            "cloud_pixel_share": per(Counters::CLOUD_PIXELS, Counters::PIXELS),
            "history": {
                "valid": r[Counters::HIST_VALID],
                "clamped": r[Counters::HIST_CLAMPED],
                "depth_rejected": r[Counters::HIST_DEPTH_REJECT],
                "new": r[Counters::HIST_NEW],
            },
        }),
    }
}

fn found_by<'a>(reports: &'a [super::Report], name: &str) -> Option<&'a Found> {
    reports
        .iter()
        .find(|r| r.name == name)
        .and_then(|r| r.found.as_ref().ok())
}

fn build(
    planet: &Planet,
    world: &World,
    size: (u32, u32),
    site: V3,
    guard_first: usize,
    look: Option<&Found>,
) -> Result<Offscreen, Box<dyn Error>> {
    let (w, h) = size;
    let d0 = f64::from(h) / (2.0 * 35f64.to_radians().tan());
    let mut store = planet.crust_around(site, RING, crate::RING_LEVELS - 1);
    crate::loader::hold_guard(&mut store, planet, guard_first);
    let mut scene = crate::planet_scene(&store, site, Bands::with_d0(d0), planet.max_radius())?;
    caves::fill(&mut scene, &mut store, site)?;
    let resolution = Resolution {
        internal: (w, h),
        output: (w * 2, h * 2),
    };
    let mut gpu = Offscreen::with_resolution(resolution, &scene)?;
    gpu.set_flat_ambient(false);
    gpu.set_denoise(render::Denoise::Full);
    gpu.set_ground_level(planet.sea_radius());
    gpu.set_look(look.map_or(Look::HERO_B, |f| super::shoot::look(f, false)));
    gpu.set_keep_history(true);
    let _ = world;
    Ok(gpu)
}

/// The settings the spike starts from: what the flags say, or the machine's floor or ceiling.
fn base_settings(c: &CloudArgs, low: bool) -> CloudSettings {
    CloudSettings {
        regime: c.regime,
        res: c.res.unwrap_or(CloudRes::Quarter),
        octaves: c.octaves.unwrap_or(if low { 1 } else { 2 }),
        grid: false,
        shadows: false,
        temporal: !c.no_temporal,
        impostor_m: (c.impostor_km * 1000.0) as f32,
        light_steps: if low { 4 } else { 6 },
        near_steps: if low { 40 } else { 64 },
        step_growth: 0.016,
        ..CloudSettings::OFF
    }
}

/// The configurations of a case: name and settings.
fn configs(c: &CloudArgs, low: bool, base: CloudSettings) -> Vec<(String, CloudSettings)> {
    let resolutions: Vec<(&str, CloudRes)> = match (c.res, low) {
        (Some(r), _) => vec![(
            if r == CloudRes::Quarter {
                "quarter"
            } else {
                "half"
            },
            r,
        )],
        (None, true) => vec![("quarter", CloudRes::Quarter)],
        (None, false) => vec![("quarter", CloudRes::Quarter), ("half", CloudRes::Half)],
    };
    let grids: Vec<bool> = match (c.grid, low) {
        (Some(g), _) => vec![g],
        (None, true) => vec![false],
        (None, false) => vec![false, true],
    };
    let shadows = c.shadows.unwrap_or(!low);
    let mut out = Vec::new();
    for (rn, r) in &resolutions {
        for &g in &grids {
            let name = format!(
                "{rn}{}{}",
                if g { "+grid" } else { "" },
                if shadows { "+shadows" } else { "" }
            );
            out.push((
                name,
                CloudSettings {
                    res: *r,
                    grid: g,
                    shadows,
                    ..base
                },
            ));
        }
    }
    out
}

pub fn run(args: &Args, c: &CloudArgs) -> Result<u8, Box<dyn Error>> {
    let began = Instant::now();
    let out = args.out.join("clouds");
    std::fs::create_dir_all(&out)?;
    let profile = machine::profile();
    let low = profile.threads <= machine::Profile::LOW_END.threads
        || profile.memory <= machine::Profile::LOW_END.memory;
    let size = args
        .size
        .unwrap_or(if args.short { (256, 144) } else { (1280, 720) });
    let frames = c.frames.unwrap_or(if args.short { 8 } else { 120 });
    let warm = if args.short { 6 } else { 24 };
    let (planet, guard_first, map_s) = if args.short {
        let map = WorldMap::with_radius(crate::SEED, TEST_MAP_SIZE, TEST_RADIUS);
        (Planet::new(map), crate::loader::GUARD_FIRST + 2, 0.0)
    } else {
        eprintln!("making the 320 km world map (about 25 s)...");
        let (map, took) = crate::world_map();
        (
            Planet::new(map),
            crate::loader::GUARD_FIRST,
            took.as_secs_f64(),
        )
    };
    let world = World::new(&planet, machine::bulk_threads());
    let t = Instant::now();
    let reports = find(&world);
    eprintln!("the places took {:.1} s to find", t.elapsed().as_secs_f64());
    for r in &reports {
        if let Err(why) = &r.found {
            eprintln!("MISSING {}: {why}", r.name);
        }
    }
    let direction = |name: &str| -> Option<V3> {
        found_by(&reports, name).map(|f| norm(f.camera.resolve(&world)))
    };
    let site_dir = |name: &str| -> Option<V3> {
        found_by(&reports, name).map(|f| norm(f.site.resolve(&world)))
    };
    let valley = site_dir("valley floor")
        .or_else(|| site_dir("30 km over the continent"))
        .or_else(|| site_dir("orbit"))
        .unwrap_or([0.0, 0.0, 1.0]);
    let range_found = found_by(&reports, "greatest range, noon");
    let range_cam = range_found.map(|f| norm(f.camera.resolve(&world)));
    let range_peak = range_found.map(|f| f.target.resolve(&world));
    let orbit_dir = direction("orbit").unwrap_or(valley);
    let base = base_settings(c, low);
    let cfgs = configs(c, low, base);
    let selected = |name: &str| c.cases.is_empty() || c.cases.iter().any(|s| s == name);
    let mut results = Vec::new();
    let mut gpu_info = Value::Null;
    let mut built: Vec<(Place, Built)> = Vec::new();
    for case in CASES.iter().filter(|k| selected(k.name)) {
        eprintln!("== {}: {}", case.name, case.note);
        // The place, built once and kept for the cases that share it.
        if !built.iter().any(|(p, _)| *p == case.place) {
            let dir = match case.place {
                Place::Valley => valley,
                Place::Range => range_cam.unwrap_or(valley),
                Place::Orbit => orbit_dir,
            };
            let site = world.eye(dir, 0.0);
            let ground_m = (world.height(dir)).max(0.0);
            eprintln!("   building the place ({:?})...", case.place);
            let look_of = match case.place {
                Place::Valley => found_by(&reports, "valley floor"),
                Place::Range => range_found,
                Place::Orbit => found_by(&reports, "30 km over the continent"),
            };
            let gpu = build(&planet, &world, size, site, guard_first, look_of)?;
            built.push((case.place, Built { gpu, dir, ground_m }));
        }
        let place = &mut built.iter_mut().find(|(p, _)| *p == case.place).unwrap().1;
        let (dir, ground_m) = (place.dir, place.ground_m);
        let gpu = &mut place.gpu;
        if gpu_info == Value::Null {
            let info = gpu.gpu_info().clone();
            gpu_info = json!({
                "name": info.name, "device_type": info.device_type, "backend": info.backend,
                "driver": info.driver, "timers": gpu.timers_supported(),
            });
            if info.device_type == "Cpu" {
                eprintln!("warning: a software renderer; the times are not a GPU's");
            }
        }
        let settings = CloudSettings {
            regime: case.regime,
            cover: case.cover,
            base_offset_m: ground_m as f32,
            ..base
        };
        // The camera and the target of the case.
        let bearing = 0.0;
        let (position, target): (V3, V3) = match case.name {
            "broken" | "overcast" => (
                world.eye(dir, 1.7),
                world.above_sea(world.walk(dir, bearing, 5.0), ground_m + 1700.0),
            ),
            "gap" => (
                world.above_sea(dir, ground_m + 2600.0),
                world.above_sea(world.walk(dir, bearing, 20.0), ground_m + 2500.0),
            ),
            "peak" => {
                let peak = range_peak
                    .unwrap_or_else(|| world.above_sea(world.walk(dir, 0.0, 20.0), 3000.0));
                (world.above_sea(dir, ground_m + 700.0), peak)
            }
            "inside" => {
                // Find the densest point in the layer on a ring of places round the site, by the
                // GPU's own density, after a frame that has put the clouds' uniforms there.
                let alt = ground_m + 1000.0;
                gpu.set_sun(sun_at(
                    &camera_of(
                        world.eye(dir, 1.7),
                        world.above_sea(world.walk(dir, 0.0, 5.0), ground_m + 1700.0),
                    ),
                    case.sun,
                ));
                gpu.set_clouds(settings);
                let cam0 = camera_of(
                    world.above_sea(dir, alt),
                    world.above_sea(world.walk(dir, 0.0, 5.0), alt),
                );
                for _ in 0..3 {
                    gpu.draw_upscaled(&cam0);
                }
                let mut pts = Vec::new();
                let mut dirs = Vec::new();
                for b in 0..16 {
                    for km in [0.0, 0.7, 1.4, 2.2, 3.0, 4.0, 5.0, 6.5, 8.0] {
                        let d = world.walk(dir, f64::from(b) * std::f64::consts::TAU / 16.0, km);
                        for a in [alt - 150.0, alt, alt + 250.0] {
                            let p = world.above_sea(d, a);
                            pts.push([
                                (p[0] / 20.0) as f32,
                                (p[1] / 20.0) as f32,
                                (p[2] / 20.0) as f32,
                                0.0,
                            ]);
                            dirs.push((d, a));
                        }
                    }
                }
                let dens = gpu.probe_clouds(&pts);
                let best = dens
                    .iter()
                    .enumerate()
                    .max_by(|a, b| a.1[0].total_cmp(&b.1[0]))
                    .map(|(i, _)| i)
                    .unwrap_or(0);
                let (d, a) = dirs[best];
                eprintln!(
                    "   densest point found: extinction {:.4}/m, od to the key {:.1}",
                    dens.get(best).map_or(0.0, |v| v[0]),
                    dens.get(best).map_or(0.0, |v| v[1])
                );
                (
                    world.above_sea(d, a),
                    world.above_sea(world.walk(d, 0.3, 0.6), a + 30.0),
                )
            }
            _ => (
                world.eye(dir, 1.7),
                world.above_sea(world.walk(dir, bearing, 5.0), ground_m + 1700.0),
            ),
        };
        if case.name == "orbit" {
            let r = orbit_zoom(
                gpu, &world, dir, ground_m, base, &cfgs, case, frames, warm, &out, args.short,
            );
            results.push(r);
            continue;
        }
        let camera = camera_of(position, target);
        gpu.set_sun(sun_at(&camera, case.sun));
        gpu.set_clouds(CloudSettings::OFF);
        gpu.reset_accumulation();
        let sway = swaying(camera);
        let off = measure(gpu, &sway, CloudSettings::OFF, warm, frames);
        let mut configs_json = serde_json::Map::new();
        for (name, cfg) in &cfgs {
            let cfg = CloudSettings {
                regime: case.regime,
                cover: case.cover,
                base_offset_m: ground_m as f32,
                ..*cfg
            };
            let m = measure(gpu, &sway, cfg, warm, frames);
            let k = counted(gpu, &sway, cfg, 6);
            let mut j = m.json(frames as usize);
            j["counters"] = k.json;
            configs_json.insert(name.clone(), j);
            eprintln!(
                "   {name}: frame gpu p99 {:?} ms, clouds mean {:?} ms",
                percentile(&m.gpu_ms, 0.99).map(|v| (v * 100.0).round() / 100.0),
                mean(&m.cloud_ms).map(|v| (v * 100.0).round() / 100.0)
            );
        }
        let mut reference_json = Value::Null;
        if c.reference {
            let full = cfgs.last().map(|(_, s)| *s).unwrap_or(base);
            let full = CloudSettings {
                regime: case.regime,
                cover: case.cover,
                base_offset_m: ground_m as f32,
                ..full
            };
            let spp = c.truth_spp.unwrap_or(if args.short { 256 } else { 8192 });
            eprintln!("   the Reference's curve with clouds ({spp} sample truth)...");
            let with = reference_curve(
                gpu,
                &camera,
                full,
                spp,
                size,
                Some(&out.join(format!("{}-reference.png", case.name))),
            );
            eprintln!("   the Reference's curve with clouds off (the surface's own noise)...");
            let without = reference_curve(gpu, &camera, CloudSettings::OFF, spp, size, None);
            let counters = reference_counters(gpu, &camera, full, 4);
            eprintln!("   reference: {}", with["curve"]);
            eprintln!("   no clouds: {}", without["curve"]);
            reference_json =
                json!({"with_clouds": with, "clouds_off": without, "counters": counters});
        }
        // The pictures: clouds off, and on at the last configuration, after the history has settled.
        gpu.set_clouds(CloudSettings::OFF);
        gpu.reset_accumulation();
        let still = |gpu: &mut Offscreen, s: CloudSettings| -> Image {
            gpu.set_clouds(s);
            gpu.reset_accumulation();
            let mut img = gpu.render_upscaled(&camera);
            for i in 1..(if args.short { 4 } else { 24 }) {
                gpu.set_clouds(CloudSettings {
                    time_s: i as f32 / 60.0,
                    ..s
                });
                img = gpu.render_upscaled(&camera);
            }
            img
        };
        let off_img = still(gpu, CloudSettings::OFF);
        write_png(&out.join(format!("{}-off.png", case.name)), &off_img)?;
        if let Some((name, cfg)) = cfgs.last() {
            let cfg = CloudSettings {
                regime: case.regime,
                cover: case.cover,
                base_offset_m: ground_m as f32,
                ..*cfg
            };
            let on_img = still(gpu, cfg);
            write_png(&out.join(format!("{}-on.png", case.name)), &on_img)?;
            eprintln!(
                "   pictures: {}-off.png, {}-on.png ({name})",
                case.name, case.name
            );
        }
        results.push(json!({
            "case": case.name,
            "note": case.note,
            "regime": format!("{:?}", case.regime),
            "cover": case.cover,
            "camera_alt_above_ground_m": (position[0].hypot(position[1]).hypot(position[2]) / 20.0
                - f64::from(planet.sea_radius() as f32) / 20.0 - ground_m),
            "baseline_off": off.json(frames as usize),
            "configs": configs_json,
            "reference": reference_json,
        }));
    }
    let report = json!({
        "schema": "cloud-spike-1",
        "issue": 323,
        "gpu": gpu_info,
        "machine": {
            "profile": machine::profile().describe(),
            "threads": profile.threads,
            "memory_mib": profile.memory / (1 << 20),
            "low_end": low,
        },
        "internal_size": [size.0, size.1],
        "frames": frames,
        "warm": warm,
        "short": args.short,
        "map_seconds": map_s,
        "settings": {
            "regime": format!("{:?}", c.regime),
            "octaves": base.octaves,
            "light_steps": base.light_steps,
            "near_steps": base.near_steps,
            "impostor_km": c.impostor_km,
        },
        "clouds": results,
        "wall_s": began.elapsed().as_secs_f64(),
    });
    std::fs::write(
        out.join("report.json"),
        serde_json::to_string_pretty(&report)? + "\n",
    )?;
    eprintln!("wrote {}", out.join("report.json").display());
    Ok(0)
}

/// The mean of what a pass took over the samples drawn after `from` entries of its history.
fn pass_mean_since(gpu: &Offscreen, name: &str, from: usize) -> Option<f64> {
    let h = gpu.timings().pass(name)?.times.history();
    mean(h.get(from..).unwrap_or(&[]))
}

fn history_len(gpu: &Offscreen, name: &str) -> usize {
    gpu.timings()
        .pass(name)
        .map_or(0, |p| p.times.history().len())
}

/// FLIP of the Reference at 1, 4, 16 and 64 samples against the truth of `truth_spp`, with the
/// clouds as `cfg` has them (or off), and what the Reference's cloud estimator cost.
fn reference_curve(
    gpu: &mut Offscreen,
    camera: &Camera,
    cfg: CloudSettings,
    truth_spp: u32,
    size: (u32, u32),
    png: Option<&Path>,
) -> Value {
    let began = Instant::now();
    gpu.set_clouds(cfg);
    gpu.reset_accumulation();
    let before = history_len(gpu, "ref_clouds");
    let before_surface = history_len(gpu, "reference");
    let checkpoints: Vec<u32> = [1, 4, 16, 64]
        .into_iter()
        .filter(|&c| c <= truth_spp)
        .collect();
    let mut images = Vec::new();
    let mut n = 0u32;
    for &cp in &checkpoints {
        while n < cp {
            gpu.reference_sample(camera);
            n += 1;
        }
        images.push((cp, gpu.render_reference(camera, 0)));
    }
    let cloud_ms = pass_mean_since(gpu, "ref_clouds", before);
    let composite_ms = pass_mean_since(gpu, "ref_clouds_composite", 0);
    let surface_ms = pass_mean_since(gpu, "reference", before_surface);
    while n < truth_spp {
        gpu.reference_sample(camera);
        n += 1;
    }
    let truth = gpu.render_reference(camera, 0);
    if let Some(png) = png {
        let _ = write_png(png, &truth);
    }
    let rgb = |i: &Image| score::rgb_of_rgba(&i.rgba);
    let dims = (truth.width as usize, truth.height as usize);
    let curve: Vec<Value> = images
        .iter()
        .map(|(cp, img)| {
            let f = score::flip(&rgb(&truth), &rgb(img), dims).ok();
            json!({"samples": cp, "flip_mean": f.map(|f| f.mean), "flip_p99": f.map(|f| f.p99)})
        })
        .collect();
    let _ = size;
    json!({
        "truth_samples": truth_spp,
        "curve": curve,
        "cloud_ms_per_sample": cloud_ms,
        "cloud_composite_ms": composite_ms,
        "surface_reference_ms_per_sample": surface_ms,
        "wall_s": began.elapsed().as_secs_f64(),
    })
}

/// What the Reference's cloud estimator counted over a few samples, and the bounce probe's cost.
fn reference_counters(
    gpu: &mut Offscreen,
    camera: &Camera,
    cfg: CloudSettings,
    bounce_rays: u32,
) -> Value {
    let cfg = CloudSettings {
        counters: true,
        ..cfg
    };
    gpu.set_clouds(cfg);
    gpu.reset_accumulation();
    for _ in 0..4 {
        gpu.reference_sample(camera);
    }
    let c = gpu.read_cloud_counters().unwrap_or_default().raw;
    let f = |k: usize| f64::from(c[k]);
    let per = |a: usize, b: usize| (c[b] > 0).then(|| f(a) / f(b));
    // The bounce probe needs a Primary frame's G-buffer, and its own counting.
    for i in 0..3 {
        gpu.set_clouds(CloudSettings {
            time_s: i as f32 / 60.0,
            ..cfg
        });
        gpu.draw_upscaled_timed(camera);
    }
    let bounce_ms = gpu.cloud_bounce_probe(bounce_rays);
    let b = gpu.read_cloud_counters().unwrap_or_default().raw;
    let fb = |k: usize| f64::from(b[k]);
    json!({
        "camera_rays_in_layers": c[Counters::R_RAYS],
        "null_collisions_per_ray": per(Counters::R_NULL, Counters::R_RAYS),
        "real_collisions_per_ray": per(Counters::R_REAL, Counters::R_RAYS),
        "collisions_worst": c[Counters::R_COLLISIONS_MAX],
        "ratio_steps_per_shadow_ray": per(Counters::R_RATIO_STEPS, Counters::R_SHADOW_RAYS),
        "bounce": {
            "rays_per_hit": bounce_rays,
            "gpu_ms": bounce_ms,
            "rays": b[Counters::R_BOUNCE_RAYS],
            "ratio_steps_per_ray": (b[Counters::R_BOUNCE_RAYS] > 0).then(|| fb(Counters::R_BOUNCE_STEPS) / fb(Counters::R_BOUNCE_RAYS)),
        },
    })
}

/// Orbit and a full Zoom descent as one path: the cost along it, and the fade sweep.
#[allow(clippy::too_many_arguments)]
fn orbit_zoom(
    gpu: &mut Offscreen,
    world: &World,
    dir: V3,
    ground_m: f64,
    base: CloudSettings,
    cfgs: &[(String, CloudSettings)],
    case: &Case,
    frames: u32,
    warm: u32,
    out: &Path,
    short: bool,
) -> Value {
    let sea_m = world.sea_voxels() / 20.0;
    let alt = |m: f64| world.above_sea(dir, m);
    let ahead = |km: f64, m: f64| world.above_sea(world.walk(dir, 0.0, km), m);
    let keys = vec![
        Keyframe {
            position: mul(dir, world.sea_voxels() * 2.3),
            target: [0.0; 3],
        },
        Keyframe {
            position: alt(150_000.0),
            target: alt(0.0),
        },
        Keyframe {
            position: alt(30_000.0),
            target: ahead(60.0, 0.0),
        },
        Keyframe {
            position: alt(5_000.0),
            target: ahead(30.0, ground_m + 1000.0),
        },
        Keyframe {
            position: alt(ground_m + 1400.0),
            target: ahead(15.0, ground_m + 1500.0),
        },
        Keyframe {
            position: world.eye(dir, 1.7),
            target: ahead(5.0, ground_m + 1700.0),
        },
    ];
    let route = CameraPath::new(keys.clone()).radial();
    let n = (frames * 2).max(24);
    let path = move |i: u32| route.camera_at(i.min(n - 1), n);
    let sun = sun_at(&path(n - 1), case.sun);
    gpu.set_sun(sun);
    // A fixed exposure and no bloom: the path runs from space to the ground and the auto-exposure
    // adapts over seconds, so each configuration would be judged at the exposure its predecessor
    // left; the comparison is of the clouds, at one exposure.
    gpu.set_stages(render::Stages {
        exposure: false,
        bloom: false,
        ..render::Stages::default()
    });
    let mut configs_json = serde_json::Map::new();
    // The settings to try: the configurations, and the impostor sweep on the first.
    // The truth of the sweep is a dense march: a 12 m step with no growth, up to 128 samples.
    let mut tries: Vec<(String, CloudSettings)> = Vec::new();
    if let Some((_, first)) = cfgs.first() {
        tries.push((
            "dense-direct".to_string(),
            CloudSettings {
                step_growth: 0.0,
                near_steps: 128,
                impostor_m: 0.0,
                ..*first
            },
        ));
    }
    tries.extend(cfgs.iter().cloned());
    if let Some((name, first)) = cfgs.first() {
        for km in [0.0, 8.0, 16.0, 32.0, 64.0, 128.0] {
            tries.push((
                format!("{name}+impostor{km}km"),
                CloudSettings {
                    impostor_m: (km * 1000.0) as f32,
                    ..*first
                },
            ));
        }
    }
    // The picture the fade's error is judged by: the same keyframe frames with no impostor.
    let key_frames: Vec<u32> = (0..keys.len() as u32)
        .map(|k| (k * (n - 1)) / (keys.len() as u32 - 1))
        .collect();
    let mut truth: Vec<Image> = Vec::new();
    for (name, cfg) in &tries {
        let cfg = CloudSettings {
            regime: case.regime,
            cover: case.cover,
            base_offset_m: ground_m as f32,
            ..*cfg
        };
        gpu.set_clouds(cfg);
        gpu.reset_accumulation();
        // The whole path, one frame at each step, timing each.
        let mut per_frame: Vec<(u32, f64, f64, f64)> = Vec::new();
        for i in 0..n + warm {
            let f = i.saturating_sub(warm);
            gpu.set_clouds(CloudSettings {
                time_s: i as f32 / 60.0,
                ..cfg
            });
            let cam = path(f);
            gpu.draw_upscaled_timed(&cam);
            if i >= warm {
                let total = gpu
                    .last_draw_times()
                    .gpu
                    .and_then(|g| g.total_ms)
                    .unwrap_or(f64::NAN);
                let cloud: f64 = gpu
                    .last_draw_pass_times()
                    .iter()
                    .filter(|(p, _)| CLOUD_PASSES.contains(&p.as_str()))
                    .map(|(_, ms)| *ms)
                    .sum();
                let above = cam.position.iter().map(|c| c * c).sum::<f64>().sqrt() / 20.0 - sea_m;
                per_frame.push((f, above, total, cloud));
            }
        }
        let totals: Vec<f64> = per_frame
            .iter()
            .map(|p| p.2)
            .filter(|v| v.is_finite())
            .collect();
        let clouds: Vec<f64> = per_frame.iter().map(|p| p.3).collect();
        // Error against the dense direct march's frames, on the keyframes.
        let mut errors = Vec::new();
        let mut images = Vec::new();
        for &kf in &key_frames {
            let cam = path(kf);
            gpu.set_clouds(cfg);
            gpu.reset_accumulation();
            let mut img = gpu.render_upscaled(&cam);
            for j in 1..(if short { 3 } else { 12 }) {
                gpu.set_clouds(CloudSettings {
                    time_s: j as f32 / 60.0,
                    ..cfg
                });
                img = gpu.render_upscaled(&cam);
            }
            images.push(img);
        }
        if truth.is_empty() {
            truth = images.clone();
        }
        for (a, b) in images.iter().zip(&truth) {
            errors.push(mean_abs_diff(a, b));
        }
        if name.contains("impostor") || name == &tries[0].0 {
            for (k, img) in images.iter().enumerate() {
                let _ = write_png(
                    &out.join(format!("orbit-{}-k{k}.png", name.replace('+', "_"))),
                    img,
                );
            }
        }
        let key_counters: Vec<Value> = key_frames
            .iter()
            .map(|&kf| {
                let cam = path(kf);
                let k = counted(gpu, &|_| cam, cfg, 4);
                k.json
            })
            .collect();
        let sample: Vec<Value> = per_frame
            .iter()
            .step_by((per_frame.len() / 24).max(1))
            .map(|p| json!({"frame": p.0, "altitude_m": p.1, "frame_gpu_ms": p.2, "cloud_ms": p.3}))
            .collect();
        configs_json.insert(
            name.clone(),
            json!({
                "frame_gpu_ms": {"mean": mean(&totals), "p99": percentile(&totals, 0.99), "max": percentile(&totals, 1.0)},
                "cloud_ms": {"mean": mean(&clouds), "p99": percentile(&clouds, 0.99), "max": percentile(&clouds, 1.0)},
                "mean_abs_error_vs_no_impostor_at_keyframes": errors,
                "path_samples": sample,
                "keyframe_counters": key_counters,
            }),
        );
        eprintln!(
            "   {name}: path frame p99 {:?} ms, clouds mean {:?} ms, error at keyframes {:?}",
            percentile(&totals, 0.99).map(|v| (v * 100.0).round() / 100.0),
            mean(&clouds).map(|v| (v * 100.0).round() / 100.0),
            errors
                .iter()
                .map(|e| (e * 1000.0).round() / 1000.0)
                .collect::<Vec<_>>()
        );
    }
    // The same keyframes with the clouds off, for the eye.
    for (k, &kf) in key_frames.iter().enumerate() {
        gpu.set_clouds(CloudSettings::OFF);
        gpu.reset_accumulation();
        let cam = path(kf);
        let mut img = gpu.render_upscaled(&cam);
        for _ in 1..(if short { 3 } else { 12 }) {
            img = gpu.render_upscaled(&cam);
        }
        let _ = write_png(&out.join(format!("orbit-clouds-off-k{k}.png")), &img);
    }
    let _ = base;
    json!({
        "case": case.name,
        "note": case.note,
        "frames_on_path": n,
        "keyframe_frames": key_frames,
        "configs": configs_json,
    })
}

/// The mean absolute difference of two images' 8-bit channels, as a share of full scale.
fn mean_abs_diff(a: &Image, b: &Image) -> f64 {
    let (pa, pb) = (&a.rgba, &b.rgba);
    let n = pa.len().min(pb.len()).max(1);
    pa.iter()
        .zip(pb)
        .map(|(x, y)| (f64::from(*x) - f64::from(*y)).abs())
        .sum::<f64>()
        / n as f64
        / 255.0
}

#[allow(dead_code)]
fn unused(_: &Found, _: Spot) -> V3 {
    add([0.0; 3], [0.0; 3])
}

#[allow(dead_code)]
const _: f32 = DEFAULT_ANGULAR_RADIUS;
