//! Throwaway trial for #564: record the arrivals of one fill, then replay them into the scene by
//! today's path and by whole regions, and time the parts. Never merged.
//!
//! `client scene-trial [--radius-m 100 | --whole] [--runs 3] [--modes a,b] [--pictures DIR]`

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::process::ExitCode;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

use brick_store::{
    BrickCoord, TRIAL_ASK_NS, TRIAL_ASKS, TRIAL_MADE, TRIAL_MADE_NS, VOXELS_PER_METRE,
};
use render::scene::trial;
use render::{Offscreen, Resolution, RingPatch, RtBackend, Scene, SceneUpdate};

use crate::loader::Arrival;
use crate::{Loaded, SPAWN_REACH, bench_tier, default_bias, load, world_map};
use render::lod::Bands;

type Key = (usize, BrickCoord);

use planet_gen::world_map::WorldMap;

const FRAME: Duration = Duration::from_nanos(16_666_667);

/// How a replay takes the arrivals in.
#[derive(Clone, Copy)]
struct Mode {
    name: &'static str,
    /// Bricks along a region's edge; 0 is today's path, arrivals in the order they came.
    region: i32,
    /// Arrivals taken in one step: whole regions are added until there are this many.
    chunk: usize,
    /// Threads that pack; 0 is today's serial path.
    threads: usize,
    /// Waits for the GPU after each build, to time it. Its wall times are not compared.
    wait_gpu: bool,
    /// The tree's part of a step is worked out off the scene thread, on `threads` threads.
    tree: bool,
    /// Every other thread generates bricks while it runs.
    busy: bool,
}

#[derive(Clone, Copy, Default)]
struct Times {
    store: f64,
    tree: f64,
    pack: f64,
    link: f64,
    select: f64,
    made: f64,
    made_n: u64,
    asked: f64,
    asked_n: u64,
    guard: f64,
    copy: f64,
    upload: f64,
    structures: f64,
    scene_wall: f64,
    frame_wall: f64,
    frames: u64,
    frame_max_ms: f64,
    frame_p99_ms: f64,
    over_4ms: u64,
    gpu_blas: f64,
    gpu_tlas: f64,
    bytes: u64,
    blas: u64,
    boxes: u64,
    rebuilt: u64,
    total_wall: f64,
    /// Working out the tree off the scene thread, and grouping the changed bricks.
    prepare: f64,
    group: f64,
}

pub(crate) struct Recorded {
    pub(crate) map: std::sync::Arc<WorldMap>,
    pub(crate) camera: [f64; 3],
    pub(crate) arrivals: Vec<(Arrival, Duration)>,
    bricks: u64,
    seconds: f64,
}

struct Start {
    loaded: Loaded,
    bands: Bands,
}

fn start(reach: i32) -> Start {
    let (map, _) = world_map();
    let loaded = load(map, reach, None, bench_tier()).expect("the Planet loads");
    let bands = Bands::standard(f64::from(default_bias()));
    Start { loaded, bands }
}

/// Whether any of the brick is within `radius` Voxels of `from`.
pub(crate) fn within((level, coord): Key, from: [f64; 3], radius: f64) -> bool {
    let size = f64::from(8_i32 << level);
    let square: f64 = (0..3)
        .map(|a| {
            let lo = f64::from(coord.0[a]) * size;
            let d = (lo - from[a]).max(from[a] - lo - size).max(0.0);
            d * d
        })
        .sum();
    square <= radius * radius
}

fn bricks_in(arrival: &Arrival) -> u64 {
    match arrival {
        Arrival::Children { bricks, .. } => bricks.len() as u64,
        Arrival::Plant { .. } => 1,
        Arrival::Guard { bricks, .. } => bricks.len() as u64,
        Arrival::Dropped(_) => 0,
    }
}

/// Fills the Planet from a standing start as far as `radius` and keeps every arrival.
fn record(radius: f64, most: u64) -> Recorded {
    record_from(SPAWN_REACH, radius, most)
}

/// (#768) As `record`, with a spawn ring of `reach` Voxels made before the recording starts: 0
/// for a recording that has every brick of the near ground in its arrivals.
pub(crate) fn record_from(reach: i32, radius: f64, most: u64) -> Recorded {
    let started = Instant::now();
    let Start { mut loaded, bands } = start(reach);
    eprintln!("loaded in {:.1} s", started.elapsed().as_secs_f64());
    let camera = loaded.camera.position;
    let began = Instant::now();
    let mut arrivals = Vec::new();
    let mut bricks = 0;
    let mut quiet = Instant::now();
    let mut said = Instant::now();
    // What the start asked for is out already; the rest is asked for below.
    trial::THREADS.store(machine::bulk_threads(), Relaxed);
    loop {
        let mut got = loaded.loader.receive(4096);
        if said.elapsed() > Duration::from_secs(10) {
            said = Instant::now();
            eprintln!(
                "recording: {} arrivals, {bricks} bricks, {} jobs pending ({} of the Guard), {:.0} s",
                arrivals.len(),
                loaded.loader.pending(),
                loaded.loader.guard_pending(),
                began.elapsed().as_secs_f64()
            );
        }
        if got.is_empty() {
            // Only the whole view waits for the Guard's far cells.
            let guard = if radius < 1e9 {
                loaded.loader.guard_pending()
            } else {
                0
            };
            if loaded.loader.pending() == guard {
                if quiet.elapsed() > Duration::from_secs(1) {
                    break;
                }
            } else {
                quiet = Instant::now();
            }
            std::thread::sleep(Duration::from_millis(1));
            loaded.loader.sync(camera, bands);
            continue;
        }
        if bricks >= most {
            break;
        }
        quiet = Instant::now();
        let mut step = Step::default();
        for arrival in got.drain(..) {
            // The Guard is the far view: a near replay is without it.
            if radius >= 1e9 || !matches!(arrival, Arrival::Guard { .. }) {
                bricks += bricks_in(&arrival);
                arrivals.push((arrival.clone(), began.elapsed()));
            }
            step.take(&mut loaded.store, &mut loaded.scene, arrival);
        }
        if !step.plant_jobs.is_empty() {
            loaded
                .loader
                .request_plants(step.plant_jobs.drain(..), camera);
        }
        step.tell(&mut loaded.scene, &loaded.store, true, None);
        let wanted: Vec<Key> = loaded
            .scene
            .take_wanted()
            .into_iter()
            .filter(|&key| within(key, camera, radius))
            .collect();
        loaded.loader.request(&loaded.store, wanted, camera);
        loaded.loader.sync(camera, bands);
    }
    Recorded {
        map: loaded.map.clone(),
        camera,
        arrivals,
        bricks,
        seconds: began.elapsed().as_secs_f64(),
    }
}

/// One step's arrivals, held in the store and waiting to be told to the scene.
#[derive(Default)]
struct Step {
    resident: Vec<Key>,
    cells: Vec<BrickCoord>,
    rewritten: Vec<Key>,
    plant_jobs: Vec<Key>,
}

impl Step {
    /// What the scene thread does with one arrival (see `scene_worker.rs`).
    fn take(&mut self, store: &mut brick_store::BrickStore, scene: &mut Scene, arrival: Arrival) {
        match arrival {
            Arrival::Children {
                key,
                bricks,
                water,
                plants,
                answers,
            } => {
                let jobs =
                    store.hold_ground_children_with_water(key.0, key.1, bricks, &water, &plants);
                store.set_children_answers(key.0, key.1, answers);
                self.plant_jobs
                    .extend(jobs.into_iter().map(|child| (key.0 - 1, child)));
                self.resident.push(key);
            }
            Arrival::Plant { key, brick, solid } => {
                if store.apply_plant(key.0, key.1, brick, solid) {
                    self.rewritten.push(key);
                }
            }
            Arrival::Dropped(key) => scene.unwant(key),
            Arrival::Guard {
                cell,
                bricks,
                water,
            } => {
                store.hold_guard_cell(cell, bricks);
                for (level, coord, entry) in water {
                    store.hold_water(level, coord, entry);
                }
                self.cells.push(cell);
            }
        }
    }

    /// Tells the scene: the Guard's cells, then the arrivals and the Plant passes as one patch.
    /// Returns the patches and whether the scene was made again, and the Guard's seconds.
    fn tell(
        &mut self,
        scene: &mut Scene,
        store: &brick_store::BrickStore,
        together: bool,
        tree: Option<(i32, usize)>,
    ) -> (Vec<SceneUpdate>, f64, f64) {
        let mut updates = Vec::new();
        let began = Instant::now();
        if !self.cells.is_empty() {
            updates.extend(scene.add_roots(store, &self.cells).expect("the Guard fits"));
        }
        let guard = began.elapsed().as_secs_f64();
        let mut prepare = 0.0;
        if let Some((region, threads)) = tree {
            let began = Instant::now();
            let shared = &*scene;
            let pieces = self.resident.len().div_ceil(PIECE);
            let prepared = machine::par_pieces(pieces, threads, |i| {
                let parents = &self.resident[i * PIECE..self.resident.len().min((i + 1) * PIECE)];
                shared.prepare_tree(store, parents, region)
            });
            prepare = began.elapsed().as_secs_f64();
            updates.extend(
                scene
                    .arrive_prepared(store, prepared, &self.rewritten)
                    .expect("the arrivals fit"),
            );
        } else if together {
            updates.extend(
                scene
                    .arrive_group(store, &self.resident, &self.rewritten)
                    .expect("the arrivals fit"),
            );
        } else {
            // As today: the arrivals and the Plant passes are a patch each.
            updates.extend(
                scene
                    .arrive(store, &self.resident)
                    .expect("the arrivals fit"),
            );
            updates.extend(scene.rewrite(store, &self.rewritten).expect("they fit"));
        }
        self.resident.clear();
        self.cells.clear();
        self.rewritten.clear();
        (updates, guard, prepare)
    }
}

/// Parents in a piece of the tree's preparation.
const PIECE: usize = 64;

/// Every thread but one generating the children of recorded parents, as a fill's workers do.
struct Busy {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    threads: Vec<std::thread::JoinHandle<u64>>,
}

impl Busy {
    fn start(recorded: &Recorded, store: &brick_store::BrickStore) -> Self {
        let keys: std::sync::Arc<Vec<Key>> = std::sync::Arc::new(
            recorded
                .arrivals
                .iter()
                .filter_map(|a| match &a.0 {
                    Arrival::Children { key, .. } => Some(*key),
                    _ => None,
                })
                .collect(),
        );
        let source = store.source().expect("a source");
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let count = machine::threads().saturating_sub(1).max(1);
        let threads = (0..count)
            .map(|t| {
                let (keys, source, stop) = (keys.clone(), source.clone(), stop.clone());
                std::thread::spawn(move || {
                    // As the loader's workers are in a fill.
                    crate::priority::lower_current_thread();
                    let mut i = t * keys.len() / count;
                    let mut made = 0;
                    while !stop.load(Relaxed) {
                        let (level, coord) = keys[i % keys.len()];
                        std::hint::black_box(brick_store::children_generated_plants(
                            &*source,
                            level,
                            coord,
                            |_| false,
                        ));
                        i += 1;
                        made += 1;
                    }
                    made
                })
            })
            .collect();
        Self { stop, threads }
    }

    fn stop(self) -> u64 {
        self.stop.store(true, Relaxed);
        self.threads
            .into_iter()
            .map(|t| t.join().expect("it ran"))
            .sum()
    }
}

/// The order a mode takes the arrivals in, as steps of indices into the recording.
#[allow(clippy::type_complexity)]
fn steps(recorded: &Recorded, mode: Mode) -> Vec<Vec<usize>> {
    if mode.region == 0 {
        // Today's batch: at most 128 arrivals.
        let all: Vec<usize> = (0..recorded.arrivals.len()).collect();
        return all.chunks(128).map(<[usize]>::to_vec).collect();
    }
    // Keyed by the level of the bricks that arrive, coarsest first, so that a parent is in before
    // its children; within a level by when the region's first arrival came.
    let mut groups: HashMap<(usize, [i32; 3]), (usize, Vec<usize>, Vec<usize>)> = HashMap::new();
    let mut guard = Vec::new();
    let mut dropped = Vec::new();
    for (i, (arrival, _)) in recorded.arrivals.iter().enumerate() {
        let (level, at, plant) = match arrival {
            Arrival::Children { key, .. } => (
                key.0 - 1,
                key.1.0.map(|c| (c * 2).div_euclid(mode.region)),
                false,
            ),
            Arrival::Plant { key, .. } => (key.0, key.1.0.map(|c| c.div_euclid(mode.region)), true),
            Arrival::Guard { .. } => {
                guard.push(i);
                continue;
            }
            Arrival::Dropped(_) => {
                dropped.push(i);
                continue;
            }
        };
        let group = groups
            .entry((level, at))
            .or_insert((i, Vec::new(), Vec::new()));
        if plant {
            group.2.push(i);
        } else {
            group.1.push(i);
        }
    }
    let ordered: BTreeMap<(std::cmp::Reverse<usize>, usize), (Vec<usize>, Vec<usize>)> = groups
        .into_iter()
        .map(|((level, _), (first, ground, plants))| {
            ((std::cmp::Reverse(level), first), (ground, plants))
        })
        .collect();
    let mut steps: Vec<Vec<usize>> = Vec::new();
    let mut step = guard;
    let mut level_of_step = None;
    for ((std::cmp::Reverse(level), _), (ground, plants)) in ordered {
        // A tree step is of one level, so that no parent waits for another of its own step.
        if mode.tree && level_of_step.replace(level).is_some_and(|l| l != level) && !step.is_empty()
        {
            steps.push(std::mem::take(&mut step));
        }
        step.extend(ground);
        step.extend(plants);
        if step.len() >= mode.chunk.max(1) {
            steps.push(std::mem::take(&mut step));
        }
    }
    if !step.is_empty() {
        steps.push(step);
    }
    // The jobs the loader dropped, after everything: the scene gives up on them, as today's does.
    if !dropped.is_empty() {
        steps.push(dropped);
    }
    steps
}

struct Gpu {
    off: Offscreen,
    mirror: Scene,
    spare: Option<render::PatchCopy>,
}

struct Replayed {
    times: Times,
    logical: u64,
    raw: u64,
    tree: (u64, usize),
    /// The tree a line an entry, with `TRIAL_DUMP` set.
    lines: Vec<String>,
    drawn: u64,
    picture: Vec<u8>,
}

/// Sends what has gathered to the mirror and the GPU: one frame's worth of the frame thread.
fn publish(
    scene: &Scene,
    gpu: &mut Gpu,
    patch: &mut Option<RingPatch>,
    times: &mut Times,
    frames_ms: &mut Vec<f64>,
) {
    let Some(patch) = patch.take() else { return };
    let began = Instant::now();
    let copy = match gpu.spare.take() {
        Some(spare) => scene.copy_patch_into(patch, spare),
        None => scene.copy_patch(patch),
    };
    let copied = began.elapsed().as_secs_f64();
    times.scene_wall += copied;
    let frame = Instant::now();
    gpu.mirror.paste(&copy);
    let pasted = frame.elapsed().as_secs_f64();
    let update = SceneUpdate::Rings(copy.patch.clone());
    gpu.off
        .update_scene(&gpu.mirror, &update)
        .expect("the patch goes to the GPU");
    let all = frame.elapsed().as_secs_f64();
    let structures = gpu.off.take_hardware_cost().as_secs_f64();
    times.copy += copied + pasted;
    times.structures += structures;
    times.upload += (all - pasted - structures).max(0.0);
    times.frame_wall += all;
    frames_ms.push(all * 1e3);
    gpu.spare = Some(copy);
}

fn replay(recorded: &Recorded, mode: Mode, cap_bytes: usize, picture: bool) -> Replayed {
    let Start { loaded, .. } = start(SPAWN_REACH);
    let Loaded {
        mut store,
        mut scene,
        loader,
        camera,
        ..
    } = loaded;
    // The loader's workers would generate beside the clock.
    drop(loader);
    // The builds are timed only by a renderer made to wait for them.
    render::hw::set_process_wait(mode.wait_gpu);
    let mirror = scene.mirror();
    let mut off =
        Offscreen::with_backend(Resolution::native(1280, 720), &mirror, RtBackend::Hardware)
            .expect("a device with ray queries");
    off.set_hardware_wait(mode.wait_gpu);
    off.settle_hardware();
    off.take_hardware_updates();
    off.take_hardware_cost();
    let mut gpu = Gpu {
        off,
        mirror,
        spare: None,
    };
    let uploaded = gpu.off.uploaded_bytes();
    trial::THREADS.store(mode.threads, Relaxed);
    trial::take();
    trial::PARTS.iter().for_each(|p| p.store(0, Relaxed));
    let generated = [&TRIAL_MADE_NS, &TRIAL_MADE, &TRIAL_ASK_NS, &TRIAL_ASKS];
    let _ = generated.map(|c| c.swap(0, Relaxed));

    let plan = steps(recorded, mode);
    let busy = mode.busy.then(|| Busy::start(recorded, &store));
    let mut times = Times::default();
    let mut frames_ms = Vec::new();
    let mut patch: Option<RingPatch> = None;
    let mut since = 0.0;
    let mut bytes_waiting = 0;
    let replay_began = Instant::now();
    let mut outside = 0.0;
    let mut said = Instant::now();
    let tally = |gpu: &mut Gpu, times: &mut Times| {
        for log in gpu.off.take_hardware_updates() {
            times.blas += u64::from(log.blas_rebuilt);
            times.boxes += log.prims_rebuilt;
            times.gpu_blas += log.gpu_blas.as_secs_f64();
            times.gpu_tlas += log.gpu_tlas.as_secs_f64();
        }
    };
    for (n, indices) in plan.iter().enumerate() {
        // Cloned before the clock: the real path is given the bricks, not a copy of them.
        let cloned = Instant::now();
        let batch: Vec<Arrival> = indices
            .iter()
            .map(|&i| recorded.arrivals[i].0.clone())
            .collect();
        outside += cloned.elapsed().as_secs_f64();

        let began = Instant::now();
        let mut step = Step::default();
        for arrival in batch {
            step.take(&mut store, &mut scene, arrival);
        }
        let held = began.elapsed().as_secs_f64();
        let tree = (mode.tree && mode.threads > 0).then_some((mode.region, mode.threads));
        let (updates, guard, prepare) = step.tell(&mut scene, &store, mode.region > 0, tree);
        // The wanted list is emptied as today's scene thread empties it.
        let wanted = scene.take_wanted();
        std::hint::black_box(wanted.len());
        for update in updates {
            match update {
                SceneUpdate::Rings(next) => {
                    bytes_waiting += next.words() * 4;
                    match &mut patch {
                        Some(patch) => patch.merge(next),
                        None => patch = Some(next),
                    }
                }
                _ => times.rebuilt += 1,
            }
        }
        // The workers' part is not the scene thread's time.
        let whole = began.elapsed().as_secs_f64() - prepare;
        times.prepare += prepare;
        times.store += held;
        times.guard += guard;
        // `arrive` less its packing and linking is added after the loop.
        times.tree += whole - held - guard;
        times.scene_wall += whole;
        since += whole;
        if since >= FRAME.as_secs_f64() || bytes_waiting >= cap_bytes || n + 1 == plan.len() {
            publish(&scene, &mut gpu, &mut patch, &mut times, &mut frames_ms);
            tally(&mut gpu, &mut times);
            since = 0.0;
            bytes_waiting = 0;
        }
        if said.elapsed() > Duration::from_secs(20) {
            said = Instant::now();
            eprintln!("  {}: step {n} of {}", mode.name, plan.len());
        }
    }
    if let Some(n) = busy.map(Busy::stop) {
        println!("ROW {} | generated beside: {n} parents", mode.name);
    }
    let settle = Instant::now();
    gpu.off.settle_hardware();
    times.structures += settle.elapsed().as_secs_f64();
    gpu.off.take_hardware_cost();
    tally(&mut gpu, &mut times);
    times.total_wall = replay_began.elapsed().as_secs_f64() - outside;
    let [select, pack, link] = trial::take();
    let parts = std::array::from_fn::<u64, 8, _>(|i| trial::PARTS[i].swap(0, Relaxed));
    println!(
        "ROW {} | arrived_us/brick: holes {:.2} revisit {:.2} list_beside {:.2} recheck_beside {:.2} | parents {} revisits {} beside {} rechecks {}",
        mode.name,
        parts[0] as f64 / 1e3 / recorded.bricks as f64,
        parts[1] as f64 / 1e3 / recorded.bricks as f64,
        parts[2] as f64 / 1e3 / recorded.bricks as f64,
        parts[3] as f64 / 1e3 / recorded.bricks as f64,
        parts[4],
        parts[5],
        parts[6],
        parts[7],
    );
    let [made, made_n, asked, asked_n] = generated.map(|c| c.swap(0, Relaxed));
    times.select = select;
    times.made = made as f64 * 1e-9;
    times.made_n = made_n;
    times.asked = asked as f64 * 1e-9;
    times.asked_n = asked_n;
    times.pack = pack;
    times.link = link;
    times.group = trial::GROUP_NS.swap(0, Relaxed) as f64 * 1e-9;
    times.tree -= pack + link;
    if mode.tree && mode.threads > 0 {
        // The packing is the workers' too: only the writing into the buffers is left.
        times.scene_wall -= pack;
    }
    times.bytes = gpu.off.uploaded_bytes() - uploaded;
    times.frames = frames_ms.len() as u64;
    frames_ms.sort_by(f64::total_cmp);
    times.frame_max_ms = frames_ms.last().copied().unwrap_or(0.0);
    times.frame_p99_ms = frames_ms
        .get(frames_ms.len() * 99 / 100)
        .copied()
        .unwrap_or(0.0);
    times.over_4ms = frames_ms.iter().filter(|&&ms| ms > 4.0).count() as u64;

    let linked = render::scene::select::prepared::LINKED
        .each_ref()
        .map(|c| c.swap(0, Relaxed));
    if mode.tree {
        let [parents, rechecks, border] = render::scene::select::prepared::LINK_NS
            .each_ref()
            .map(|ns| ns.swap(0, Relaxed) as f64 / 1e3 / recorded.bricks as f64);
        println!(
            "ROW {} | link_us: parents {parents:.2} rechecks {rechecks:.2} border {border:.2}",
            mode.name
        );
        println!(
            "ROW {} | linked: children {} parents_serial {} rechecks {} border_looks {}",
            mode.name, linked[0], linked[1], linked[2], linked[3]
        );
    }
    let tree = scene.tree_hash();
    let lines = if std::env::var_os("TRIAL_DUMP").is_some() {
        scene.tree_lines()
    } else {
        Vec::new()
    };
    let (logical, raw, drawn) = trial::hashes(&scene);
    let (mirrored, ..) = trial::hashes(&gpu.mirror);
    assert_eq!(logical, mirrored, "the mirror is the scene");
    let picture = if picture {
        gpu.off.render(&camera).rgba
    } else {
        Vec::new()
    };
    Replayed {
        times,
        logical,
        raw,
        tree,
        lines,
        drawn,
        picture,
    }
}

/// Who else builds or renders, and any game that runs: empty when the machine is quiet.
fn beside() -> String {
    let own = std::process::id().to_string();
    let listed = std::process::Command::new("tasklist")
        .args(["/FO", "CSV", "/NH"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let mut others: Vec<&str> = listed
        .lines()
        .filter_map(|line| {
            let mut cells = line.split(',').map(|c| c.trim_matches('"'));
            let (name, pid) = (cells.next()?, cells.next()?);
            let builds = name == "cargo.exe" || name == "rustc.exe";
            (builds || (name.starts_with("client") && pid != own)).then_some(name)
        })
        .collect();
    let games = std::process::Command::new("powershell")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(r"C:\Users\hshekhar\bvx-agent\games.ps1")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    others.extend(games.lines().filter(|l| l.starts_with("GAME ")));
    others.sort_unstable();
    others.join(" ")
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

fn report(name: &str, runs: &[Replayed], bricks: u64) {
    let of = |f: fn(&Times) -> f64| median(runs.iter().map(|r| f(&r.times)).collect());
    let us = |s: f64| s * 1e6 / bricks as f64;
    println!(
        "ROW {name} | scene_us {:.2} | store {:.2} tree {:.2} pack {:.2} link {:.2} guard {:.2} copy {:.2} upload {:.2} struct_cpu {:.2} | frame_us {:.2} | total_us {:.2}",
        us(of(|t| t.scene_wall)),
        us(of(|t| t.store)),
        us(of(|t| t.tree)),
        us(of(|t| t.pack)),
        us(of(|t| t.link)),
        us(of(|t| t.guard)),
        us(of(|t| t.copy)),
        us(of(|t| t.upload)),
        us(of(|t| t.structures)),
        us(of(|t| t.frame_wall)),
        us(of(|t| t.total_wall)),
    );
    println!(
        "ROW {name} | of tree: select {:.2} | of all: made_bricks_us {:.2} ({} made) solid_asks_us {:.2} ({} asked)",
        us(of(|t| t.select)),
        us(of(|t| t.made)),
        runs[0].times.made_n,
        us(of(|t| t.asked)),
        runs[0].times.asked_n,
    );
    let t = &runs[0].times;
    println!(
        "ROW {name} | scene_s {:.2} frame_s {:.2} total_s {:.2} | frames {} max_ms {:.2} p99_ms {:.2} over4ms {} | MB {:.0} blas {} boxes {} boxes/brick {:.1} gpu_blas_s {:.3} gpu_tlas_s {:.3} rebuilt {}",
        of(|t| t.scene_wall),
        of(|t| t.frame_wall),
        of(|t| t.total_wall),
        t.frames,
        of(|t| t.frame_max_ms),
        of(|t| t.frame_p99_ms),
        t.over_4ms,
        t.bytes as f64 / 1e6,
        t.blas,
        t.boxes,
        t.boxes as f64 / bricks as f64,
        of(|t| t.gpu_blas),
        of(|t| t.gpu_tlas),
        t.rebuilt,
    );
    println!(
        "ROW {name} | prepare_us {:.2} group_us {:.2} | scene_us range {:.2} to {:.2}",
        us(of(|t| t.prepare)),
        us(of(|t| t.group)),
        us(runs
            .iter()
            .map(|r| r.times.scene_wall)
            .fold(f64::MAX, f64::min)),
        us(runs.iter().map(|r| r.times.scene_wall).fold(0.0, f64::max)),
    );
    println!(
        "ROW {name} | drawn {} logical {:016x} raw {:016x} tree {:016x} nodes {}",
        runs[0].drawn, runs[0].logical, runs[0].raw, runs[0].tree.0, runs[0].tree.1
    );
}

pub fn main(args: impl Iterator<Item = String>) -> ExitCode {
    let mut radius_m = 100.0_f64;
    let mut runs = 3;
    let mut only: Option<Vec<String>> = None;
    let mut pictures = None;
    let mut cap_mib = 2.0_f64;
    let mut quiet_min = 0.0_f64;
    let mut max_bricks = u64::MAX;
    let mut args = args;
    while let Some(arg) = args.next() {
        let mut value = || args.next().expect("a value");
        match arg.as_str() {
            "--radius-m" => radius_m = value().parse().expect("metres"),
            "--whole" => radius_m = 1e9,
            "--runs" => runs = value().parse().expect("a count"),
            "--modes" => only = Some(value().split(',').map(str::to_owned).collect()),
            "--pictures" => pictures = Some(std::path::PathBuf::from(value())),
            "--cap-mib" => cap_mib = value().parse().expect("MiB"),
            "--quiet-wait-min" => quiet_min = value().parse().expect("minutes"),
            "--max-bricks" => max_bricks = value().parse().expect("a count"),
            other => {
                eprintln!("unknown argument {other}");
                return ExitCode::FAILURE;
            }
        }
    }
    let all_threads = machine::bulk_threads();
    let mode = |name, region, chunk, threads| Mode {
        name,
        region,
        chunk,
        threads,
        wait_gpu: false,
        tree: false,
        busy: false,
    };
    let tree = |name, region, threads| Mode {
        tree: true,
        ..mode(name, region, 4096, threads)
    };
    let busy = |mode: Mode, name| Mode {
        name,
        busy: true,
        ..mode
    };
    let modes = [
        mode("today", 0, 128, 0),
        mode("region4", 4, 0, 0),
        mode("region8", 8, 0, 0),
        mode("region16", 16, 0, 0),
        mode("region32", 32, 0, 0),
        mode("chunk4k-serial", 16, 4096, 0),
        mode("par-t1", 16, 4096, 1),
        mode("par-t4", 16, 4096, 4),
        mode("par-all", 16, 4096, all_threads),
        mode("par-all-32k", 16, 32768, all_threads),
        Mode {
            wait_gpu: true,
            ..mode("today-gpu", 0, 128, 0)
        },
        Mode {
            wait_gpu: true,
            ..mode("par-all-gpu", 16, 4096, all_threads)
        },
        // The tree modes' steps with today's `arrived`: what the order of arrival alone changes.
        tree("tree-serial", 16, 0),
        tree("tree-t1", 16, 1),
        tree("tree-t4", 16, 4),
        tree("tree4-all", 4, all_threads),
        tree("tree8-all", 8, all_threads),
        tree("tree-all", 16, all_threads),
        tree("tree32-all", 32, all_threads),
        busy(mode("today", 0, 128, 0), "today-busy"),
        busy(mode("region32", 32, 0, 0), "region32-busy"),
        busy(tree("tree-all", 16, all_threads), "tree-busy"),
        busy(tree("tree32-all", 32, all_threads), "tree32-busy"),
    ];
    let radius = radius_m * VOXELS_PER_METRE;
    eprintln!("recording a fill to {radius_m} m");
    let recorded = record(radius, max_bricks);
    let count = |f: fn(&Arrival) -> bool| recorded.arrivals.iter().filter(|a| f(&a.0)).count();
    println!(
        "RECORDED radius_m {radius_m} arrivals {} (children {} plants {} guard {} dropped {}) bricks {} in {:.1} s, last arrival at {:.1} s",
        recorded.arrivals.len(),
        count(|a| matches!(a, Arrival::Children { .. })),
        count(|a| matches!(a, Arrival::Plant { .. })),
        count(|a| matches!(a, Arrival::Guard { .. })),
        count(|a| matches!(a, Arrival::Dropped(_))),
        recorded.bricks,
        recorded.seconds,
        recorded.arrivals.last().map_or(0.0, |a| a.1.as_secs_f64()),
    );
    let mut reference: Option<(u64, (u64, usize), Vec<u8>)> = None;
    let mut first_lines: Vec<String> = Vec::new();
    let mut seen = BTreeSet::new();
    let chosen: Vec<Mode> = modes
        .into_iter()
        .filter(|m| {
            only.as_ref()
                .is_none_or(|o| o.iter().any(|name| name == m.name))
        })
        .collect();
    let mut done: Vec<Vec<Replayed>> = chosen.iter().map(|_| Vec::new()).collect();
    // Round by round, so that the modes are beside the same things and a stopped run has some.
    // Round 0 runs at once; with `--quiet-wait-min`, each replay of a later round waits for a
    // quiet machine, for that long in all, and the medians leave round 0 out.
    let mut patience = Duration::from_secs_f64(quiet_min * 60.0);
    for round in 0..runs {
        for (mode, done) in chosen.iter().zip(&mut done) {
            if mode.wait_gpu && round != 1.min(runs - 1) {
                continue;
            }
            let waited = Instant::now();
            let mut before = beside();
            while round > 0 && !before.is_empty() && waited.elapsed() < patience {
                std::thread::sleep(Duration::from_secs(20));
                before = beside();
            }
            patience = patience.saturating_sub(waited.elapsed());
            let began = Instant::now();
            let replayed = replay(&recorded, *mode, (cap_mib * 1048576.0) as usize, true);
            println!(
                "ROW {} | round {round} | beside before: [{before}] after: [{}]",
                mode.name,
                beside()
            );
            eprintln!(
                "{} run {round}: scene {:.2} s, replay {:.2} s, with its load {:.0} s",
                mode.name,
                replayed.times.scene_wall,
                replayed.times.total_wall,
                began.elapsed().as_secs_f64()
            );
            seen.insert((mode.name, replayed.raw));
            report(mode.name, std::slice::from_ref(&replayed), recorded.bricks);
            match &reference {
                None => {
                    first_lines = replayed.lines.clone();
                    reference = Some((replayed.logical, replayed.tree, replayed.picture.clone()));
                }
                Some((logical, tree, picture)) => {
                    let differ = picture
                        .chunks(4)
                        .zip(replayed.picture.chunks(4))
                        .filter(|(a, b)| a != b)
                        .count();
                    let far = picture
                        .iter()
                        .zip(&replayed.picture)
                        .map(|(a, b)| a.abs_diff(*b))
                        .max()
                        .unwrap_or(0);
                    println!(
                        "ROW {} | same scene as the first: {} | same tree: {} | pixels differing {differ} of {} (largest step {far})",
                        mode.name,
                        *logical == replayed.logical,
                        *tree == replayed.tree,
                        picture.len() / 4,
                    );
                    if *tree != replayed.tree && !first_lines.is_empty() {
                        let a: BTreeSet<&String> = first_lines.iter().collect();
                        let b: BTreeSet<&String> = replayed.lines.iter().collect();
                        println!(
                            "ROW {} | only in the first {}, only here {}",
                            mode.name,
                            a.difference(&b).count(),
                            b.difference(&a).count()
                        );
                        for line in a.difference(&b).take(10) {
                            println!("ROW {} |   first: {line}", mode.name);
                        }
                        for line in b.difference(&a).take(10) {
                            println!("ROW {} |   here:  {line}", mode.name);
                        }
                    }
                }
            }
            if let Some(dir) = &pictures {
                std::fs::create_dir_all(dir).expect("the folder");
                std::fs::write(dir.join(format!("{}.rgba", mode.name)), &replayed.picture)
                    .expect("the picture is written");
            }
            done.push(replayed);
        }
    }
    println!("MEDIANS");
    for (mode, done) in chosen.iter().zip(&done) {
        let first = usize::from(quiet_min > 0.0 && done.len() > 1);
        report(mode.name, &done[first..], recorded.bricks);
    }
    println!("RAW HASHES {seen:x?}");
    ExitCode::SUCCESS
}
