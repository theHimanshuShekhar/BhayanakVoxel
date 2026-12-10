//! What the boosted flight costs the server and the client, per tick (#355): the loopback flight of
//! `tests/walk.rs` (up 20 m, then the boost's 50 m/s along the ground of the test Planet), the
//! client predicting and the server running it, stepped together so that each side's tick is timed
//! alone.
//!
//! ```text
//! cargo run --release -p sim --example flight_cost -- [--seconds N] [--walk] [--cores N] [--rate N]
//! cargo run --release -p sim --example flight_cost -- --profile low-end
//! ```
//!
//! For each side it prints the CPU time of the whole process in each of its ticks (every thread:
//! the one that ticks and the workers that make bricks, from the process's CPU clock), the wall
//! time, and the bricks made; and, from `/proc/self/task/*/stat`, the CPU of each live thread, to
//! see the main thread and the workers apart. Linux only for the CPU figures (zeros elsewhere).
//! `--cores N` makes the ground as a machine of N threads would (its ceiling and its threads);
//! `--rate N` fixes the rate, as the game had it before (1024). The flight is as long as it is
//! asked (`--seconds`, 10 by default); `--walk` runs on the ground at 7 m/s instead. `--profile
//! low-end` (or `BHAYANAK_PROFILE=low-end`) is the machine's low-end profile, as in the game.

use std::time::{Duration, Instant};

use brick_store::{BrickStore, VOXELS_PER_METRE};
use net::{ClientEnd, ServerEnd, ServerMessage, loopback};
use net::{Leash, MoveInput};
use planet_gen::planet::{Planet, PlanetSource, tangents};
use planet_gen::world_map::WorldMap;
use sim::{Ground, Predictor, Server};

const SEED: u64 = 0xB4A7_A9AC;

/// CPU time of the whole process (every thread, the ones that have ended too), in nanoseconds.
fn process_cpu_ns() -> u64 {
    #[cfg(target_os = "linux")]
    {
        let mut t = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `t` is a valid timespec for the call to write to.
        unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut t) };
        t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
    }
    #[cfg(not(target_os = "linux"))]
    0
}

/// `(thread name, CPU seconds)` of each live thread of this process.
fn thread_cpu() -> Vec<(String, f64)> {
    let ticks = 100.0;
    let Ok(dir) = std::fs::read_dir("/proc/self/task") else {
        return Vec::new();
    };
    let mut all = Vec::new();
    for entry in dir.flatten() {
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        // The name is in brackets and may hold spaces: the fields count from after the last one.
        let (Some(open), Some(close)) = (stat.find('('), stat.rfind(')')) else {
            continue;
        };
        let rest: Vec<&str> = stat[close + 2..].split_whitespace().collect();
        let (user, system): (f64, f64) = (
            rest.get(11).and_then(|v| v.parse().ok()).unwrap_or(0.0),
            rest.get(12).and_then(|v| v.parse().ok()).unwrap_or(0.0),
        );
        all.push((stat[open + 1..close].to_string(), (user + system) / ticks));
    }
    all
}

#[derive(Default)]
struct Side {
    wall: Vec<Duration>,
    cpu: Vec<u64>,
    bricks: Vec<u64>,
}

impl Side {
    fn note(&mut self, wall: Duration, cpu: u64, bricks: u64) {
        self.wall.push(wall);
        self.cpu.push(cpu);
        self.bricks.push(bricks);
    }

    fn report(&self, what: &str) -> String {
        let mean = |v: &[u64]| v.iter().sum::<u64>() as f64 / v.len().max(1) as f64;
        let p99 = |v: &[u64]| {
            let mut v = v.to_vec();
            v.sort_unstable();
            v[(v.len() * 99)
                .div_ceil(100)
                .saturating_sub(1)
                .min(v.len() - 1)]
        };
        let wall: Vec<u64> = self.wall.iter().map(|d| d.as_micros() as u64).collect();
        format!(
            "{what}: {} ticks; CPU a tick (all threads) mean {:.2} ms, p99 {:.2} ms, worst {:.2} ms; \
             wall mean {:.2} ms, p99 {:.2} ms, worst {:.2} ms; bricks a tick mean {:.0}, p99 {}, \
             worst {}",
            self.cpu.len(),
            mean(&self.cpu) / 1e6,
            p99(&self.cpu) as f64 / 1e6,
            *self.cpu.iter().max().unwrap_or(&0) as f64 / 1e6,
            mean(&wall) / 1e3,
            p99(&wall) as f64 / 1e3,
            *wall.iter().max().unwrap_or(&0) as f64 / 1e3,
            mean(&self.bricks),
            p99(&self.bricks),
            self.bricks.iter().max().unwrap_or(&0),
        )
    }
}

fn arg(name: &str) -> Option<usize> {
    let args: Vec<String> = std::env::args().collect();
    let at = args.iter().position(|a| a == name)?;
    args.get(at + 1)?.parse().ok()
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn main() {
    let args = machine::take_flags(std::env::args().collect()).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1);
    });
    let _ = machine::pin_to_profile();
    let walking = args.iter().any(|a| a == "--walk");
    let seconds = arg("--seconds").unwrap_or(10);
    let cores = arg("--cores");
    let rate = arg("--rate");
    let planet = Planet::new(WorldMap::for_tests(SEED));
    let store = || {
        let mut store = BrickStore::new();
        store.set_source(PlanetSource::new(planet.clone()));
        store
    };
    // The spot: the ground 200 m from the spawn, and the way ahead along it.
    let spawn = planet.spawn(100);
    let length = spawn.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = spawn.map(|c| c / length);
    let (tangent, _) = tangents(up);
    let start: [f64; 3] = std::array::from_fn(|a| spawn[a] + up[a] * 3.0);
    let axis = cross(up, tangent);
    let ahead = cross(axis, up);
    let point: [f64; 3] = std::array::from_fn(|a| start[a] + ahead[a] * 200.0 * VOXELS_PER_METRE);
    let radius = point.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = point.map(|c| c / radius);
    let surface = (0..8000)
        .map(|d| radius + 1600.0 - f64::from(d) * 0.5)
        .find(|&r| {
            planet
                .voxel(brick_store::VoxelCoord(up.map(|c| (c * r).round() as i32)))
                .is_some()
        })
        .expect("ground under the point");
    let feet: [f64; 3] = std::array::from_fn(|a| up[a] * surface + up[a] * 4.0);

    let (link, server_end): (ClientEnd, ServerEnd) = loopback();
    let (mut client, mut server) = (
        Predictor::new(store()),
        Server::new(store(), [0.0; 3])
            .with_debug_client(0)
            .without_dig_timing(),
    );
    if let Some(cores) = cores {
        let ceiling = Ground::ceiling_for(cores);
        let threads = machine::bulk_threads_for(cores);
        client = client.with_ground_limits(Some(ceiling), Some(threads));
        server = server
            .with_ground_ceiling(ceiling)
            .with_ground_threads(threads);
    }
    if let Some(rate) = rate {
        client = client.with_ground_rate(rate);
        server = server.with_ground_rate(rate);
    }
    println!(
        "machine: {}; ground ceiling {}, ground threads {}{}",
        machine::profile().describe(),
        cores.map_or(Ground::ceiling_for(machine::threads()), Ground::ceiling_for),
        cores.map_or(machine::bulk_threads(), machine::bulk_threads_for),
        rate.map_or(String::new(), |r| format!(", fixed rate {r}")),
    );
    link.send(client.spawn(feet)).unwrap();

    let (mut csv, mut ssv) = (Side::default(), Side::default());
    let mut in_flight: std::collections::VecDeque<Vec<ServerMessage>> = Default::default();
    let mut tick = |client: &mut Predictor, server: &mut Server, input: MoveInput, record: bool| {
        let (made, started, cpu) = (
            client.ground().generated(),
            Instant::now(),
            process_cpu_ns(),
        );
        let request = client.walk(input);
        if record {
            csv.note(
                started.elapsed(),
                process_cpu_ns() - cpu,
                client.ground().generated() - made,
            );
        }
        if let Some(request) = request {
            link.send(request).unwrap();
        }
        let made = server.ground(0).map_or(0, Ground::generated);
        let (started, cpu) = (Instant::now(), process_cpu_ns());
        server.tick(std::slice::from_ref(&server_end));
        if record {
            ssv.note(
                started.elapsed(),
                process_cpu_ns() - cpu,
                server.ground(0).map_or(0, Ground::generated) - made,
            );
        }
        in_flight.push_back(std::iter::from_fn(|| link.try_recv().ok()).collect());
        while in_flight.len() > 2 {
            for message in in_flight.pop_front().into_iter().flatten() {
                client.receive(message);
            }
        }
    };
    let state = |server: &Server| *server.character(0).unwrap().state();
    let ahead_of = |p: [f64; 3]| -> f64 { (0..3).map(|a| (p[a] - feet[a]) * ahead[a]).sum() };

    for _ in 0..90 {
        tick(&mut client, &mut server, MoveInput::default(), false);
    }
    let fly = MoveInput {
        fly: true,
        heading: ahead,
        ..MoveInput::default()
    };
    for _ in 0..if walking { 0 } else { 120 } {
        tick(
            &mut client,
            &mut server,
            MoveInput { jump: true, ..fly },
            false,
        );
    }
    // The first second of the boost is the climb to 50 m/s (or the run's start): flown, not counted.
    let boost = MoveInput {
        forward: 1,
        run: true,
        fly: !walking,
        ..fly
    };
    for _ in 0..60 {
        tick(&mut client, &mut server, boost, false);
    }
    let threads_before = thread_cpu();
    let (from, corrected, started) = (
        ahead_of(state(&server).position),
        client.body_desyncs(),
        Instant::now(),
    );
    let mut per_second = Vec::new();
    for _ in 0..seconds {
        let before = ahead_of(state(&server).position);
        for _ in 0..60 {
            tick(&mut client, &mut server, boost, true);
        }
        per_second.push((ahead_of(state(&server).position) - before) / VOXELS_PER_METRE);
    }
    let went = (ahead_of(state(&server).position) - from) / VOXELS_PER_METRE;
    println!(
        "flew {went:.0} m in {seconds} s of the boost ({:.1} m/s), by second {:.0?}; the client was \
         corrected {} times; {:.1} s of wall time",
        went / seconds as f64,
        per_second,
        client.body_desyncs() - corrected,
        started.elapsed().as_secs_f64(),
    );
    println!("{}", ssv.report("server"));
    println!("{}", csv.report("client"));
    let leash: Leash = server.character(0).unwrap().leash().unwrap();
    println!(
        "server's leash at the end: radius {:.0} Voxels ({:.1} m), {:.2} of it from its centre",
        leash.radius,
        leash.radius / VOXELS_PER_METRE,
        (0..3)
            .map(|a| {
                let d = state(&server).position[a] - leash.centre[a];
                d * d
            })
            .sum::<f64>()
            .sqrt()
            / leash.radius
    );
    // CPU of the threads that are alive (the workers of a fill are made for the fill and gone).
    let mut threads = thread_cpu();
    for (name, cpu) in &mut threads {
        let before = threads_before
            .iter()
            .find(|(n, _)| n == name)
            .map_or(0.0, |(_, c)| *c);
        *cpu -= before;
    }
    threads.retain(|(_, cpu)| *cpu > 0.0);
    println!("live threads' CPU over the measured seconds (s, 10 ms ticks): {threads:?}");
    println!(
        "process CPU over them: {:.2} s of {:.2} s of wall time",
        (ssv.cpu.iter().chain(&csv.cpu).sum::<u64>()) as f64 / 1e9,
        started.elapsed().as_secs_f64()
    );
}
