mod bench;
mod bindings;
mod clock;
mod day;
mod dig;
mod editor;
mod flow;
mod fly;
mod ghost;
pub(crate) mod gi_reach;
mod growth;
mod intake;
mod loader;
mod mapbuild;
mod menu;
mod pictures;
mod priority;
mod scene_worker;
mod seed;
mod settings;
mod showcase;
#[cfg(test)]
mod streaming_tests;
mod tool;
mod weather;
mod world;

/// The Windows process heap is behind one lock. A Plant pass makes about 11,000 allocations, and
/// 14 threads of them spent 70 to 80% of their time in that heap, so the loader's threads mostly
/// waited for each other (#587). mimalloc keeps a heap per thread.
#[cfg(windows)]
#[global_allocator]
static HEAP: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::error::Error;
use std::process::ExitCode;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bindings::{Action, Bindings, Mods};
use brick_store::{BrickStore, Budget, VOXELS_PER_METRE};
use day::DayClock;
use dig::Dig;
use editor::{Editor, Grab, Input};
use flow::{Loads, Menus, Screen, Stop, Unsaved, Which};
use fly::Fly;
use growth::GrowthWatch;
use loader::{GUARD_FIRST, Loader};
use net::{EditMode, Leash};
use planet_gen::planet::Planet;
use planet_gen::planet::levers::Levers;
use planet_gen::world_map::{WORLD_MAP_SIZE, WORLD_RADIUS, WorldMap};
use render::cpu::{CpuBreakdown, Row};
use render::daylight::{SkyFit, latitude_degrees};
use render::lod::{self, Bands};
use render::overlay::{
    self, Controls, DayControls, GroundChoice, Hud, HudEvent, LodInfo, SceneMemory,
};
use render::scene::Bound;
use render::tracer::View;
use render::{Camera, Mode, Renderer, RingsFull, RtBackend, Scene, SceneUpdate};
use seed::seed_from_text;
use settings::{GroundSetting, RayTracing, Settings};
use sim::{
    DEFAULT_DAY_LENGTH_SECONDS, FixedTimestep, Predictor, ServerHandle, TICK_RATE_HZ, WorldClock,
};
use tool::Tool;
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{CursorGrabMode, Window, WindowId};
use world::{SceneWork, Stillness, World};

const SEED: u64 = 0xB4A7_A9AC;

/// The pinned seed's radius and the home Planet's: 100 km (ADR 0015). Tools, benches, look-dev,
/// the showcase and tests use this pinned seed and radius unless a flag says otherwise; the game
/// with no flags draws a random seed and the radius the seed draws
/// ([`planet_gen::world_map::MIN_DRAWN_RADIUS_KM`] to
/// [`planet_gen::world_map::MAX_RADIUS_KM`] km).
const HOME_RADIUS_KM: u32 = 100;

/// The `--seed` and `--radius-km` flags (#397), before they are resolved against a default. Each
/// may be given alone: a seed alone draws its radius from the seed, a radius alone keeps the
/// default seed (for a tool) or draws a random one (for a launch).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PlanetFlags {
    pub seed: Option<u64>,
    pub radius_km: Option<u32>,
}

impl PlanetFlags {
    /// Removes `--seed` and `--radius-km` (with a space or `=`) from `args`, leaving the rest for
    /// the command parser.
    pub(crate) fn take(args: &mut Vec<String>) -> Result<PlanetFlags, String> {
        let mut flags = PlanetFlags::default();
        let mut kept = Vec::with_capacity(args.len());
        let mut i = 0;
        while i < args.len() {
            let arg = args[i].clone();
            let (name, inline) = match arg.split_once('=') {
                Some((name, value)) if name == "--seed" || name == "--radius-km" => {
                    (name.to_string(), Some(value.to_string()))
                }
                _ => (arg.clone(), None),
            };
            let value = |i: &mut usize| -> Result<String, String> {
                if let Some(v) = inline.clone() {
                    return Ok(v);
                }
                *i += 1;
                args.get(*i)
                    .cloned()
                    .ok_or_else(|| format!("{name} needs a value"))
            };
            match name.as_str() {
                "--seed" => {
                    // A seed is any text, but the next flag is not one: `--seed --radius-km 40`
                    // is a seed that was left out.
                    let next_is_a_flag =
                        inline.is_none() && args.get(i + 1).is_some_and(|a| a.starts_with("--"));
                    if next_is_a_flag {
                        return Err(format!("{name} needs a value"));
                    }
                    let v = value(&mut i)?;
                    flags.seed =
                        Some(seed_from_text(&v).ok_or("--seed needs a number or some text")?);
                    if let Some(note) = seed::hashed_note(&v) {
                        eprintln!("{note}");
                    }
                }
                "--radius-km" => {
                    let v = value(&mut i)?;
                    let km: u32 = v
                        .parse()
                        .map_err(|_| format!("--radius-km {v:?} is not a whole number of km"))?;
                    let (lo, hi) = (
                        planet_gen::world_map::MIN_RADIUS_KM,
                        planet_gen::world_map::MAX_RADIUS_KM,
                    );
                    if !(lo..=hi).contains(&km) {
                        return Err(format!(
                            "--radius-km {km} is outside the {lo} to {hi} km a Planet can be"
                        ));
                    }
                    flags.radius_km = Some(km);
                }
                _ => kept.push(arg),
            }
            i += 1;
        }
        *args = kept;
        Ok(flags)
    }

    /// Resolves the flags for a tool that compares (bench, look-dev, map-build, flythrough): the
    /// pinned seed and home 100 km radius unless given. A seed alone draws its radius from the
    /// seed; a radius alone keeps the pinned seed, so the tool never draws a random one.
    pub(crate) fn resolve_pinned(self) -> PlanetConfig {
        let seed = self.seed.unwrap_or(SEED);
        let radius_km = self.radius_km.unwrap_or_else(|| {
            if self.seed.is_some() {
                planet_gen::world_map::radius_km_from_seed(seed)
            } else {
                HOME_RADIUS_KM
            }
        });
        PlanetConfig::from_km(seed, radius_km)
    }

    /// Resolves the flags for a launch of the game: no flag draws a random seed and the radius
    /// the seed draws; each may be given alone.
    pub(crate) fn resolve_launch(self) -> PlanetConfig {
        let seed = self.seed.unwrap_or_else(random_seed);
        let radius_km = self
            .radius_km
            .unwrap_or_else(|| planet_gen::world_map::radius_km_from_seed(seed));
        PlanetConfig::from_km(seed, radius_km)
    }
}

/// A fresh random seed for a launch with neither seed nor radius (#397): the clock's nanoseconds
/// mixed with the process id and a per-process counter. Nothing is kept between launches until
/// saves exist (#62).
fn random_seed() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let mut z = nanos
        ^ (u64::from(std::process::id()) << 32)
        ^ CALLS
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_mul(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// The seed and radius a launch, a tool or a saved Planet is made with (#397).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PlanetConfig {
    pub seed: u64,
    /// Sea level's distance from the centre, in Voxels.
    pub radius: i32,
}

impl PlanetConfig {
    pub fn from_km(seed: u64, radius_km: u32) -> PlanetConfig {
        PlanetConfig {
            seed,
            radius: planet_gen::world_map::scaling::radius_voxels(radius_km),
        }
    }

    /// The pinned seed at the home 100 km radius: what every tool, benchmark, golden and look-dev
    /// shot compares on unless told otherwise.
    pub fn pinned() -> PlanetConfig {
        PlanetConfig {
            seed: SEED,
            radius: WORLD_RADIUS,
        }
    }

    /// The radius in whole kilometres, as the chooser and the log say it.
    pub fn radius_km(self) -> u32 {
        (f64::from(self.radius) / VOXELS_PER_METRE / 1000.0).round() as u32
    }
}

/// The Planet the tools of this process run on: set once from `--seed`/`--radius-km` (or the
/// pinned default) before a tool runs. Tests leave it unset and get the pinned default.
static TOOL_PLANET: std::sync::OnceLock<PlanetConfig> = std::sync::OnceLock::new();

pub(crate) fn set_tool_planet(config: PlanetConfig) {
    let _ = TOOL_PLANET.set(config);
}

/// The Planet the running tool compares on ([`PlanetConfig::pinned`] unless the flags set it).
pub(crate) fn tool_planet() -> PlanetConfig {
    TOOL_PLANET
        .get()
        .copied()
        .unwrap_or_else(PlanetConfig::pinned)
}

/// Longest time step the camera takes, so that a long stall (such as uploading the Planet)
/// does not make it jump.
const MAX_FRAME_TIME: f64 = 0.1;

const TITLE: &str = "BhayanakVoxel";
/// Degrees below the horizon the client spawns looking: well short of the pitch limit, so that
/// turning left and right does not spin the view about its middle.
const SPAWN_PITCH: f64 = -25.0;
/// How far above the ground the client spawns, in Voxels: 4 m.
const SPAWN_HEIGHT: f64 = 4.0 * VOXELS_PER_METRE;
/// Voxels from the spawn point that the client generates the full crust to, along the ground (see
/// [`Planet::crust_around`]): the spawn ring, 20 m (#168: it was 40 m, 3.4 s on the dev box's eight
/// cores and 7.7 s on the first measure, at 5 cm; a ring of half the radius is a quarter of the
/// bricks). The player has control when this ring is there (ADR 0009); the loader generates the
/// rest of what the LOD bands draw, nearest first, to 40 m and then the shell (#86). The character
/// does not walk on the ring: it walks on the loader's bricks, and on those that its ticks find
/// lacking and make (see [`sim::Ground`]), inside the server's Leash.
const SPAWN_REACH: i32 = (20.0 * VOXELS_PER_METRE) as i32;
/// How far from the Spawn a camera may go before the Guard is complete, in Voxels (#220): 2 km. The
/// part of the Guard that the window waits for is every cell that a camera anywhere within this
/// of the Spawn could see (the horizon of the camera at 2 km up is 36 km), and until the rest has
/// been made the flying camera is held to it ([`World::hold_to_guard`]); the character, which
/// cannot walk 2 km in the seconds that the rest takes, is not.
const GUARD_REACH: f64 = 2000.0 * VOXELS_PER_METRE;

/// How far above the ground the character is set down, in Voxels (30 cm): it drops the last few.
const DROP_HEIGHT: f64 = 0.3 * VOXELS_PER_METRE;
/// After a stall, run at most this many character ticks to catch up and drop the rest.
const MAX_TICKS_PER_FRAME: u32 = 5;

/// How much of a day the arrow keys move the time of day by, per press (and per repeat while held):
/// half an hour of a 24-hour day.
const TIME_STEP: f64 = 1.0 / 48.0;

/// Mip levels the client draws the Planet in: the LOD bands pick one for each brick from its
/// distance (see [`render::lod`]), 0 to 13, which reaches orbit at 50 Planet radii.
const RING_LEVELS: usize = lod::LEVELS;

/// Pixels of a touchpad's scrolling that make one line of a wheel.
const PIXELS_PER_LINE: f32 = 20.0;

/// The least LOD bias the client starts with: output pixels one Voxel may cover. The overlay changes
/// it. A machine with the memory for it starts with this ([`default_bias`]).
const DEFAULT_BIAS: f32 = 1.0;

/// What the client's process holds, in bytes, as a function of the LOD bias `b`:
/// `MEMORY_FIXED + MEMORY_SCALED / b²`. Everything that grows with the draw distance (the
/// tables, the scene's host buffers, the store) goes with `d0` squared, and `d0` with the bias,
/// so it is `MEMORY_SCALED` over the square of the bias; the Guard, the spawn ring, the code and
/// the runtime do not scale and are `MEMORY_FIXED`. The low-end point is #380's 5 455 MiB at bias
/// 1.5 (`docs/research/pc-hardware-2026-12-16.md` §10). That run differs from the 4090's default
/// (10 757 MiB at 1.0) in more than the bias: hardware RT against compute, 32 threads against 4
/// (loader workers and per-thread caches), site caches of 146 against 40/48 MiB, Plant levels 8
/// against 2 and the cover's density. A two-point fit that charges all of that difference to
/// `1/bias²` gave 1 213 + 9 544/b², which made a median 16 GB PC (9–11 GiB free) start at bias
/// 1.05–1.20 instead of 1.0. The corrected fit sets the two ends it must hold:
///
/// * **5 455 MiB at bias 1.5** (the measured low-end point), and
/// * **8 192 MiB at bias 1.0** = 90% of 9 GiB free, so a machine with 9 GiB free or more still
///   starts at the default bias 1.0 (`8 192 <= 0.9 × 9 GiB`), rather than coarsening the median
///   16 GB PC.
///
/// Solving `F + S / 2.25 = 5 455` and `F + S = 8 192` gives `S = 4 927` and `F = 3 265`, so the
/// 5 GiB low end needs `sqrt(4 927 / (0.9 × 5 120 − 3 265)) = 1.92` -> **bias 1.95**, whose
/// estimated peak is `3 265 + 4 927 / 1.95² = 4 561 MiB` (4.45 GiB), under the 4.5 GiB goal. The
/// 4090's default is unchanged: 18.7 GiB free starts at 1.0, and its measured 10 757 MiB at 1.0
/// is an upper bound of the 16 GB PC class this fit keeps at 1.0. The next 4090 low-end run at
/// 1.95 is the third point to refit on. (The 6.66 GiB of #167 was the resident set after the fill
/// at 2 m, not the peak of the run, and #264's fit to 8850 and 5228 MiB was 1.1 GiB short at 1.5.)
const MEMORY_FIXED: u64 = 3_265 * machine::MIB;
const MEMORY_SCALED: u64 = 4_927 * machine::MIB;

/// The share of the memory the machine has to use that the process may hold at its peak: a tenth
/// is left to the system, the other programs and the estimate's error.
const MEMORY_USED_AT_MOST: f64 = 0.9;

/// The most the bias is raised to for want of memory: three times coarser than the default, a
/// ninth of the memory. A machine with less than the 1.8 GiB that this needs runs at this and is
/// short of memory at it: the game says so rather than refusing to start.
const MOST_BIAS: f32 = 3.0;

/// The LOD bias to start with on a machine that has `memory` bytes to use: the default where it
/// has the memory for the default's peak (9 GiB free or more: the fit keeps bias 1.0 there), and coarser (a larger bias, so the bands are
/// nearer in Voxels and fewer bricks are drawn and held) in the square root of the shortfall, up
/// to [`MOST_BIAS`], so that a machine with little memory draws less far and less fine instead of
/// running out of it. The floor of what it draws is the Guard (the whole Planet, coarse) and
/// the ring round the player, which are the same on every machine. A multiple of 0.05, rounded
/// up. The ceiling, on a machine with more memory than needed, is the default's bias: spending
/// spare memory and GPU on quality is #230's.
fn bias_for(memory: u64) -> f32 {
    let usable = memory as f64 * MEMORY_USED_AT_MOST;
    let room = (usable - MEMORY_FIXED as f64).max(machine::MIB as f64);
    let wanted = (MEMORY_SCALED as f64 / room).sqrt();
    let bias = ((wanted * 20.0).ceil() / 20.0) as f32;
    bias.clamp(DEFAULT_BIAS, MOST_BIAS)
}

/// The LOD bias the client starts with on this machine: [`bias_for`] its profile's memory, and
/// finer on a strong one ([`fine_bias`], #534).
fn default_bias() -> f32 {
    let profile = machine::profile();
    fine_bias(profile.memory, Levers::for_profile(&profile).detail_reach)
}

/// [`bias_for`] the memory, with the bands `reach` times farther ([`Levers::detail_reach`]) where
/// the default bias is kept and the fit's peak at the finer bias is still within the memory.
fn fine_bias(memory: u64, reach: f64) -> f32 {
    let bias = bias_for(memory);
    let peak = MEMORY_FIXED as f64 + MEMORY_SCALED as f64 * reach * reach;
    if bias == DEFAULT_BIAS && peak <= memory as f64 * MEMORY_USED_AT_MOST {
        DEFAULT_BIAS / reach as f32
    } else {
        bias
    }
}

/// A Planet's bricks, packed for the GPU as the bricks the LOD `bands` select from `camera`. The
/// store must have its pyramid ([`RING_LEVELS`] of it); its source gives the bricks it does not
/// hold. Nothing of the Planet is further from the centre than `radius`, the Planet's maximum
/// radius (`Planet::max_radius`; the root of `planet_gen` has another, fixed one,
/// [`planet_gen::MAX_RADIUS`], for its test sphere), so no ray need be walked beyond it.
fn planet_scene(
    store: &BrickStore,
    camera: [f64; 3],
    bands: Bands,
    radius: i32,
) -> Result<Scene, RingsFull> {
    // The scene starts as the Guard and grows by an order of magnitude as the resident set fills
    // in, and packing it again for room is a stall of seconds: so it is given the room that the
    // bands are expected to fill to begin with.
    let (refs, words) = expected_words(bands);
    Scene::rings_reserving(
        store,
        camera,
        bands,
        Bound {
            centre: [0; 3],
            radius,
        },
        refs,
        words,
    )
}

/// How much more room than the most a table held in the measured fill the tables and the scene are
/// made with, for what the measurement did not see (the camera going elsewhere on the Planet, a
/// table that is full of deleted entries and cleans itself out).
///
/// It is also how far over its constant a value that the streaming bench measures on the test
/// Planet may be (the tests of `bench::stream`).
const HEADROOM: f64 = 1.25;

/// The measurements that `room_for` and `expected_words` are sized from: the full-size Planet's
/// fill with the camera still (118 s, 9.41 million bricks generated, at 5 cm Voxels) and then a
/// 150 m walk, at a bias of 1 (`d0` of 1028.2 Voxels), on the 8-core dev box on 2026-11-09, with
/// the loader generating only the children that can be drawn (#142). They were taken before that
/// (2026-11-07, 160 s, 23.9 million bricks generated, 29.3 million counted against the budget).
/// The full-size test prints them: `cargo test --release -p client -- --ignored --nocapture
/// full_size`.
///
/// Bricks that the bands draw: 3 439 848, which is 3.25 d0² (a level's bricks are the surface
/// within its band, so they go with d0²), 0.35 d0² for each of the levels 1 to 8 and a few for
/// the levels above. The Guard's 178 000 bricks that are drawn first are in that count, as they
/// are split. (It was 3 560 809 before #142: the bricks of the deep sea, which no ray reaches,
/// were drawn while a neighbour was not known to be full.)
///
/// Checked against `streaming.sizing.measured.bricks_per_d0_squared` of the bench report (`client
/// bench --streaming`): the bricks drawn at the levels below the Guard on the test Planet when its
/// resident set is complete, per `d0` squared. It must not be over this times [`HEADROOM`], 4.06.
///
/// That is not 1.25 times what the constant counted: it counted the Guard's 178 000 bricks, which
/// the measurement leaves out (they do not scale with `d0`), so the like-for-like value at full
/// size is (3 439 848 - 178 000) / 1028.2² = 3.09, and the limit is 1.32 times it. The test Planet
/// measures 3.51: 8% over the constant, 14% over the full-size Rings' 3.09, and 86% of the limit.
///
/// #167 (18 levels, the Guard from level 13, the horizon cap): the full-size Planet's resident set
/// at 2 m, complete after 182 s, drew 2 971 209 bricks below the Guard, 2.81 per `d0` squared (3.25
/// before; 3.01 with #146's cap and 14 levels, whose Guard held level 12 apart), and 3 545 of the
/// Guard's. The test Planet (its Guard from level 10, see `bench::stream`) measures 3.69. The
/// constant is 3.1: 10% over the full-size Planet, and the limit, 3.88, 5% over the test Planet.
///
/// #287 (the 12 km column): the test Planet, whose 40 km radius now carries 8 km peaks, measures
/// 3.91 (3.69 before), over the limit of 3.875. The constant is 3.25, 5% over the old one and
/// 4% under what the test Planet measures; the limit is 4.06. It is an estimate for the 320 km
/// Planet, whose ground is not as steep a share of its bricks, until the full-size run measures
/// it there (`streaming.sizing.measured.bricks_per_d0_squared` of the 4090's real-time run).
///
/// #296's Spawn moves the test Planet into a rougher valley and it measures 4.613 there, over
/// the limit of 4.06. The test Planet is rougher than the 320 km Planet, so its check uses its
/// own constant (`bench::stream::TEST_PLANET_BRICKS_PER_D0_SQUARED`); this one stays 3.25
/// for the client until the full-size run measures it (`needs-stream-bench`, low-end run).
const BRICKS_PER_D0_SQUARED: f64 = 3.25;
/// Words of `brick_refs` and of `bricks` per brick drawn when the resident set was complete: 3.44
/// million and 117.6 million words of them. The scene's first reservation, 28 words a brick and a
/// tenth over, ran out 3.09 million bricks into the fill at 10 cm: the 10.4 s frame of #119 was
/// the scene packed again with the words that were left in pieces too small.
///
/// Checked against `streaming.sizing.measured.refs_per_brick` and `.words_per_brick` of the bench
/// report (`client bench --streaming`): the words in use per brick drawn below the Guard on the
/// test Planet when its resident set is complete, the Guard's counted apart and exactly (the
/// scene's `words_by_level`). Each must not be over its constant times [`HEADROOM`]: 1.25 and
/// 42.75.
///
/// The constants counted the Guard's bricks too, so the limits are not exactly 1.25 times what the
/// Rings alone came to. A Guard brick takes one reference and 53.8 words on the test Planet (6 627
/// bricks, 356 601 words), so the 178 000 of full size, if they weigh the same there (they are the
/// same levels, but another Planet: #162 measures at full size), take 9.6 of the 117.6 million
/// words, and the Rings alone were 33.1 words a brick: the limit of 42.75 is 1.29 times that, and
/// the references' limit is 1.25 times 1.0. The test Planet measures 1.000 and 39.78 words, 2.97
/// words (6.9% of the limit) under it, and its Rings take 20% more words a brick than the full-size
/// Planet's did.
///
/// #166 (the ground has its detail added at generation, so more of a Ring's bricks are mixed):
/// the test Planet measures 43.77 words a brick, 10% over the 39.78 it measured before, which was
/// over the limit of 42.75. The constant is raised by that ratio, 34.2 to 37.7 (limit 47.1), as an
/// estimate for the 320 km Planet until the full-size run measures it there (#162, on the 4090,
/// `needs-stream-bench`; #167 sizes the scene for 320 km). It follows from the terrain (a count of
/// words, not a time), not from the cost of making a brick.
const REFS_PER_BRICK: f64 = 1.0;
///
/// #167, measured on the full-size Planet's complete resident set at 2 m: 1.001 references and 38.6
/// words a brick (114.79 million words of `bricks` and 2.979 million of `brick_refs` for the 2.975
/// million bricks drawn, the Guard's included), and 45.3 on the test Planet, which is rougher in
/// the bricks it draws than the real one (the 37.7 was an estimate from the test Planet's 43.77
/// less what the full-size run had measured to be under it). The constant is 39.0: 1% over the
/// full-size Planet, and the limit, 48.75, 7% over the test Planet.
///
/// #380 (the sparse brick index): the test Planet's complete resident set measures **33.973**
/// words a brick (`streaming.sizing.measured.words_per_brick` of the stepped run), down from
/// 45.3 for the same bricks. Scaling the full-size Planet's 38.6 by that ratio
/// gives about 28.95, so the constant is **30.0** (about 4% over the estimate, and the limit,
/// 37.5, 10% over the test Planet): the scene's first reservation and the GPU's bricks buffer
/// shrink by 23% for the same bands, so a 4 GB card gains the memory.
const WORDS_PER_BRICK: f64 = 30.0;

/// What the tables that hold the Planet are made roomy for at the start. A table that grows in the
/// middle of a frame moves every entry (2 s for a store table and 1 s for the selection's nodes on
/// a loaded box, #494).
///
/// Sized from [`measured`]: the most each held over the fill and the walk at the low end's band
/// and at the full one, with [`HEADROOM`], and never under the climb's figures of #167
/// ([`CLIMB_HELD`] and the like), which the #494 runs did not measure again.
///
/// Reserving is not free: allocating a table commits only its control bytes on Linux, but hashing
/// spreads the entries over every page, so a table is in memory in full once a few percent of it
/// is used; and on Windows the allocation commits all of it at startup. The startup log gives the
/// total.
struct Room {
    /// Bricks held at each level, from level 0.
    held: Vec<usize>,
    /// Water entries held at each level, from level 0.
    water: Vec<usize>,
    /// Bricks whose children are resident.
    resident: usize,
    /// Nodes of the selection, and bricks waiting, stuck, and asked of the loader at once.
    nodes: usize,
    waiting: usize,
    stuck: usize,
}

/// `(d0 / 1028.2)²` of the low-end profile's band (`d0` of 527.3 Voxels): where the lower of the
/// two figures of each [`measured`] pair was taken. The upper is at 1.
const LOW_END_SCALE: f64 = 0.263;

/// The most each table held over the fill and the 150 m walk of the full-size test (#494,
/// generator 26, the 100 km Planet), as (low-end band, full band). The levels from 10 up and the
/// Guard hold the same at both: the horizon bounds them, not `d0`.
const MEASURED_HELD: [(f64, f64); RING_LEVELS] = [
    (1_534_816.0, 2_583_583.0),
    (318_481.0, 1_057_287.0),
    (269_776.0, 1_111_782.0),
    (233_631.0, 1_117_263.0),
    (233_647.0, 1_115_746.0),
    (239_096.0, 1_099_058.0),
    (271_922.0, 2_194_752.0),
    (550_503.0, 1_567_708.0),
    (380_151.0, 816_761.0),
    (210_945.0, 317_400.0),
    (85_646.0, 85_646.0),
    (25_377.0, 25_377.0),
    (8_339.0, 8_564.0),
    (30_768.0, 30_768.0),
    (5_809.0, 5_809.0),
    (1_236.0, 1_236.0),
    (279.0, 279.0),
    (56.0, 56.0),
];
const MEASURED_RESIDENT: (f64, f64) = (1_528_506.0, 6_511_608.0);
const MEASURED_NODES: (f64, f64) = (4_462_974.0, 20_226_529.0);
/// Waiting, and asked of the loader (its set and its queue): the same bricks, the frontier of the
/// fill. 2.3 per `d0²` at the low end and 2.6 at the full band, so it is the reservation of #167
/// (1.0 per `d0²`) that was out of date, not the low end asking for more than it can use.
const MEASURED_WAITING: (f64, f64) = (641_299.0, 2_715_901.0);

/// The most bricks a level held in the fill, the walk, the 5 km flight and the climb to 5 km over
/// the spawn at the full band, from level 1, with [`HEADROOM`] (#167, 320 km): the climb, not the
/// fill, is the peak from level 7 up, as a camera that rises sees the horizon's levels move out.
const CLIMB_HELD: [f64; 12] = [
    1_110_000.0,
    1_010_000.0,
    1_040_000.0,
    1_030_000.0,
    1_140_000.0,
    1_120_000.0,
    1_150_000.0,
    1_450_000.0,
    1_250_000.0,
    955_000.0,
    290_000.0,
    86_000.0,
];

/// Water entries each level below and at the Guard is made roomy for. They depend on the rivers
/// and lakes round the camera more than on `d0`; the most a level held was 3 626 (#494), and a
/// table of this size is 0.3 MB.
const WATER_HELD: usize = 8_192;

/// The figure of a [`MEASURED_HELD`]-like pair at `s`, which is `(d0 / 1028.2)²`: the line
/// between the two measurements, and in proportion to `s` below the lower and above the upper.
fn measured((low, full): (f64, f64), s: f64) -> f64 {
    if s <= LOW_END_SCALE {
        low * s / LOW_END_SCALE
    } else if s <= 1.0 {
        low + (full - low) * (s - LOW_END_SCALE) / (1.0 - LOW_END_SCALE)
    } else {
        full * s
    }
}

fn room_for(bands: Bands) -> Room {
    let s = (bands.d0() / 1028.2).powi(2);
    let scaled = |n: f64| (n * s) as usize + 1024;
    let roomy = |pair| (measured(pair, s) * HEADROOM) as usize + 1024;
    let held = (0..RING_LEVELS)
        .map(|level| {
            let climb = match level {
                0 => 1_500_000 + scaled(1_700_000.0),
                1..GUARD_FIRST => scaled(CLIMB_HELD[level - 1]),
                // 212 000 at level 13 (the Guard's 197 000 and the few the walk and the flight
                // split), 47 600 at level 14, 11 300 at level 15 and fewer above (#167).
                GUARD_FIRST => 270_000,
                14 => 60_000,
                _ => 20_000,
            };
            climb.max(roomy(MEASURED_HELD[level]))
        })
        .collect();
    let water = (0..RING_LEVELS)
        .map(|level| if level <= GUARD_FIRST { WATER_HELD } else { 0 })
        .collect();
    Room {
        held,
        water,
        // No [`HEADROOM`]: the store's resident set adds a tenth to each of its shards itself, and
        // the next size of a shard's table is twice this one.
        resident: scaled(3_050_000.0).max(measured(MEASURED_RESIDENT, s) as usize + 1024),
        nodes: scaled(11_800_000.0).max(roomy(MEASURED_NODES)),
        waiting: scaled(1_100_000.0).max(roomy(MEASURED_WAITING)),
        stuck: scaled(640_000.0),
    }
}

/// What the store may hold (`BrickStore::streamed_len`: the bricks held under the Guard, and an
/// entry for each unit whose children are resident), per d0 squared. The low end keeps this
/// budget too: #395 measured 8.53 M bricks at bias 1.5 (18.1 per d0²); at bias 1.95 the scaled
/// store is about 5.05 M bricks, under the 6.06 M limit (`19.8 × 1.1 × d0²` at bias 1.95), so
/// cutting it would only coarsen the low end below what the bias has already done. The complete resident set
/// counted 20.90 million with the margins of ADR 0004 at a `d0` of 1028.2 Voxels (#143: 18.43
/// million bricks held, 0.68 million of them the Guard's, which are not counted, and 3.15 million
/// units resident), which is 19.77 per d0 squared. Without the margins it was 16.13 million
/// (15.26 per d0 squared, 27.7 before #142 left the air and the buried bricks out of the units:
/// they are not held, and so not counted): the 1.25 radial margin and the 20 m vertical one make
/// 30% more of the store resident, and the loader generates 45% more bricks to fill it (13.67
/// million against 9.41). The complete shell, margins included, is what eviction keeps (ADR 0004;
/// the prefetch simulator of #87 sizes its budget at the shell), so a camera that stays or walks
/// never evicts; flying, which leaves a trail of the shells it passed through, does.
///
/// #87's 227 to 259 MB per scene copy at 136 bytes a brick is the bricks that are *drawn*, which
/// the bands bound (3.44 million, 474 MiB in the scene, at 34 words a brick) whatever the store
/// holds. The host store holds about four times as many bricks as are drawn: the ancestors of
/// every drawn brick, and the bricks beside and under them that the bands do not draw but split.
/// That is what is budgeted here, since it is what grows.
///
/// Checked against `streaming.sizing.measured.streamed_per_d0_squared` of the bench report
/// (`client bench --streaming`): what the store counts on the test Planet when its resident set is
/// complete, less the spawn ring it started with (which is not scaled with `d0`), per `d0`
/// squared. It must not be over this times [`HEADROOM`], once the constant has the spawn ring's
/// and level 0's share beyond the ring taken out (below): 16.49, not 24.75.
///
/// #167 re-measured it and left it at 19.8: the full-size Planet counted 13.46 million at the end
/// of its fill at 2 m (12.73 per `d0` squared; 11.86 million bricks held, 1.60 million units
/// resident) and 14.92 million (14.11) after the 5 km flight, with 18 levels and the horizon cap,
/// against 20.90 million before the cap (the bricks beyond the horizon are held whole at the coarse
/// level that holds them). It is the store's budget as well as the check, and the 4090's
/// real-time run of #146 peaked at 16.05 million counted, over the fill's 12.8 and its 10% of
/// overflow: a budget cut to the fill would evict in the turns and the flights, which the 4090
/// has not been asked to run with. It is the only bound on what the store holds: the tables are
/// sized from what the measured paths held (`room_for`), and a store that the budget lets reach
/// 20.9 million counted bricks (23.0 million with the overflow) would grow its tables where those
/// paths did not reach (the climb to 5 km reaches 16.4 million with nothing evicted, and a longer
/// climb or flight goes on from there). Reserving for the whole budget would be tables for a
/// store that no path of the benches fills, so they are left to grow beyond what was measured; a
/// lower budget would make eviction start where the paths go and is for a run that measures it.
///
/// The terrain wave (#417, generator 26) raised it to 20.5: its ground has more bricks with ground in
/// them (the canyon country's cliffs, the ridged Provinces), and the test Planet's measure is
/// 16.55 against a limit of 16.49 at 19.8 (13.09 before the wave); at 20.5 the limit is
/// (20.5 - 5.33 - 1.29) x 1.25 = 17.35. The full-size Planet's count (12.73 at 2 m, 14.11 after
/// the 5 km flight) is the 4090's to re-measure; the budget is 3.5% more bricks.
const STREAMED_PER_D0_SQUARED: f64 = 20.5;
/// The spawn ring's share of what the store counted at full size: 5.63 million of the 20.90 million
/// (level 0's bricks round the spawn, held before the fill starts), at the `d0` of 1028.2 Voxels
/// that the constant was measured at. It does not scale with `d0`.
const SPAWN_RING_STREAMED_AT_FULL_SIZE: f64 = 5_630_000.0;
/// Level 0's bricks beyond the spawn ring at full size: 1.36 million of the 6.99 million that level
/// 0 held (6.99 less the ring's 5.63), at the same `d0`. They scale with `d0`, but on the test
/// Planet level 0 (0 to 128 Voxels, 160 with the radial margin) is the spawn ring and no more, so
/// the measurement has none.
const LEVEL_0_BEYOND_THE_RING_AT_FULL_SIZE: f64 = 1_360_000.0;
const D0_OF_THE_MEASUREMENT: f64 = 1028.2;
/// The spawn ring's share of [`STREAMED_PER_D0_SQUARED`], 5.33. The bench's measurement takes the
/// ring out (it is held at the start, and is 160 Voxels whatever `d0` is): the store at the start
/// is its level 0 and nothing else under the Guard, 226 964 bricks, which are the 5.63 million's
/// counterpart, level 0 only on both sides. So the measurement is held to what is left of the
/// constant, and this is one of the two shares that are taken out of it (see
/// [`STREAMED_LEVEL_0_BEYOND_THE_RING_PER_D0_SQUARED`]).
const STREAMED_SPAWN_RING_PER_D0_SQUARED: f64 =
    SPAWN_RING_STREAMED_AT_FULL_SIZE / (D0_OF_THE_MEASUREMENT * D0_OF_THE_MEASUREMENT);
/// Level 0's bricks beyond the ring, 1.29 per `d0` squared, the other share that is taken out. The
/// measurement is held to [`STREAMED_PER_D0_SQUARED`] less both, 19.8 − 5.33 − 1.29 = 13.19, times
/// [`HEADROOM`]: 16.49, against the 13.09 measured (99% of that part, 79% of the limit). Held to
/// the whole constant the limit would be 24.75, 1.89 times what is measured and 1.71 times what
/// the measurement can show of the constant without the ring (14.47), and not 1.25.
const STREAMED_LEVEL_0_BEYOND_THE_RING_PER_D0_SQUARED: f64 =
    LEVEL_0_BEYOND_THE_RING_AT_FULL_SIZE / (D0_OF_THE_MEASUREMENT * D0_OF_THE_MEASUREMENT);
/// How far over the budget the store may go before eviction starts (ADR 0004 says 10 to 20%).
/// A flight leaves a trail of the shells it passed through, and takes the store over the complete
/// set by 12% in 840 m, 28% in 2.5 km and 57% in 5 km, measured with nothing evicted (#142, with
/// no margins), so 10% is evicted from within a kilometre. At the cap, when everything left is
/// wanted, the farthest bands are drawn coarser instead (`COARSENING` in `scene_worker`).
const BUDGET_OVERFLOW: f64 = 0.1;

/// How much the store may hold, for the full bands at a bias of 1 scaled with `d0` squared like
/// `room_for`: the tables are reserved for the most the complete fill held with [`HEADROOM`], and
/// eviction brings the store's total back to the budget. The budget bounds the total, not each
/// level: a flight holds a different mix of levels than the fill, and a table that is near the
/// size of its hash table can double once in a long flight.
fn budget_for(bands: Bands) -> Budget {
    Budget {
        bricks: (STREAMED_PER_D0_SQUARED * bands.d0() * bands.d0()) as usize,
        overflow: BUDGET_OVERFLOW,
    }
}

/// Words of `brick_refs` and `bricks` to reserve for a scene that is going to fill to what the
/// `bands` draw: what that is expected to take, with [`HEADROOM`].
fn expected_words(bands: Bands) -> (usize, usize) {
    let bricks = BRICKS_PER_D0_SQUARED * bands.d0() * bands.d0() * HEADROOM * CLIMB_ROOM;
    (
        (bricks * REFS_PER_BRICK) as usize,
        (bricks * WORDS_PER_BRICK) as usize,
    )
}

/// How much more of the scene's buffers is reserved than the bricks drawn need, for a climb. The
/// words of a region are one run of a buffer, so a camera that rises (the levels' bands move, and
/// regions are freed and taken as it goes) leaves gaps that a larger region does not fit in. In
/// #167's first run of the resident-set test the `bricks` buffer, reserved at 159.8 million words
/// for 114.8 million in use at the ground and 116.3 million at the most in use at the heights
/// (`Tables::report`), grew in the climb (to 185.5 million, which is what that growth made it, not
/// a measure of what was needed: the tests set no limit), and `brick_refs` from 4.10 to 4.19
/// million. 1.3 over what the bricks drawn need, with [`HEADROOM`], is 207.7 million words and
/// 5.33 million of refs: 1.79 times the words in use at the most, and no growth in the climbs of
/// the tests (`docs/measurements.md`, #167). Only the words in use are in the scene's gate, but
/// the buffers' GPU copies are as long.
const CLIMB_ROOM: f64 = 1.3;

/// The Planet as the client and the in-process server each hold it, the client's packed copy of
/// it, and where the client starts.
struct Loaded {
    store: BrickStore,
    server_store: BrickStore,
    scene: Scene,
    /// Generates what the scene is waiting for, on threads of its own.
    loader: Loader,
    /// The Planet the loader's source reads, and the GPU maker of regions if one was asked for
    /// (#562's trial): it wants nothing until it is given a device.
    gpu_regions: Option<(Planet, loader::gpu_maker::Handle)>,
    camera: Camera,
    /// A point on the ground to put the character down on.
    ground: [f64; 3],
    /// How long the spawn ring and the part of the Guard that can be seen from the Spawn took: the
    /// player has control when the ring is there (ADR 0009), and the window waits for that part as
    /// well, so that nothing visible past the ring is sky. The rest of the Guard is made after
    /// (#220).
    ring_took: Duration,
    guard_took: Duration,
    /// How many of the Guard's cells were made before the window opened and how many are made after
    /// it (#220, [`loader::plan_guard`]).
    guard_cells: (usize, usize),
    /// Sea level's distance from the centre, in Voxels (the horizon cap's sphere).
    sea: f64,
    /// The world map the Planet was made from: the bench reports the ground of its paths from it.
    map: std::sync::Arc<WorldMap>,
    /// The flight of `client flythrough`, with its places found on this Planet, or why it cannot be flown
    /// (#364). None in the game.
    flight: Option<Result<(showcase::flight::Flight, showcase::script::Render), String>>,
    /// The Save writer opened for this Planet (#62); none for tools and flythroughs.
    save: Option<save::Save>,
    /// What the game restores from its Save (the player's record and the World clock).
    restored: Option<save::Restored>,
    /// The bricks a loaded Save had already diverged and the latest Edit sequence, for the
    /// server to checkpoint them later and number new Edits after them (#62).
    restored_diverged: Vec<brick_store::BrickCoord>,
    restored_seq: u64,
}

/// The Planet's spawn ring as the client and the in-process server each hold it, before the
/// Guard and before it is packed for the GPU.
struct Ground {
    planet: Planet,
    store: BrickStore,
    server_store: BrickStore,
    camera: Camera,
    ground: [f64; 3],
    took: Duration,
}

/// The environment variable that pins the water tier ([`WaterPin`]).
const WATER_TIER_VARIABLE: &str = "BHAYANAK_WATER_TIER";

/// What `BHAYANAK_WATER_TIER` says of the water tier (ADR 0014): the machine's own, one of the two
/// tiers, or no reach at all, for the benches' before-numbers (the Planet as before ticket 3a).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WaterPin {
    Machine,
    Floor,
    Ceiling,
    None,
}

impl WaterPin {
    /// The pin that `text` names, if it names one.
    pub(crate) fn parse(text: &str) -> Option<WaterPin> {
        match text {
            "machine" => Some(WaterPin::Machine),
            "floor" => Some(WaterPin::Floor),
            "ceiling" => Some(WaterPin::Ceiling),
            "none" => Some(WaterPin::None),
            _ => None,
        }
    }

    /// The pin of this run, read once: an unset variable is the machine's, and a value that names
    /// no pin is a warning and the machine's too (a typo must not pass for a pin).
    pub(crate) fn of_the_run() -> WaterPin {
        static PIN: std::sync::OnceLock<WaterPin> = std::sync::OnceLock::new();
        *PIN.get_or_init(|| match std::env::var(WATER_TIER_VARIABLE) {
            Err(_) => WaterPin::Machine,
            Ok(text) => WaterPin::parse(&text).unwrap_or_else(|| {
                eprintln!(
                    "warning: {WATER_TIER_VARIABLE}={text:?} is not machine, floor, ceiling or none; \
                     the machine's own tier is used"
                );
                WaterPin::Machine
            }),
        })
    }

    /// The tier that the renderer is pinned to for this pin: the floor's or the ceiling's, and `None`
    /// (the machine's own, which the renderer finds from its adapter) for the others.
    pub(crate) fn pinned(self) -> Option<render::WaterTier> {
        match self {
            WaterPin::Floor => Some(render::WaterTier::FLOOR),
            WaterPin::Ceiling => Some(render::WaterTier::CEILING),
            WaterPin::Machine | WaterPin::None => None,
        }
    }

    /// The tier this pin gives, `machine` being the machine's own, asked only if the pin leaves it
    /// to the machine. `None` is no reach.
    pub(crate) fn tier(
        self,
        machine: impl FnOnce() -> render::WaterTier,
    ) -> Option<render::WaterTier> {
        match self {
            WaterPin::Machine => Some(machine()),
            WaterPin::Floor => Some(render::WaterTier::FLOOR),
            WaterPin::Ceiling => Some(render::WaterTier::CEILING),
            WaterPin::None => None,
        }
    }
}

/// How deep the bed is drawn under water for `tier` (`None`: not at all), in metres.
pub(crate) fn reach_metres(tier: Option<render::WaterTier>) -> f64 {
    tier.map_or(0.0, |tier| tier.depth())
}

/// The water tier of a run that has no window to ask, the benches' and the tests': the pin, or the
/// floor under test and the machine's by its profile (the low end is the floor, any other machine
/// the ceiling, as if its adapter had ray queries) otherwise. It never asks the GPU, so a counted
/// or hashed run does not depend on which one the host has; a pin makes it independent of the
/// host's profile too, and the report says which tier it ran at.
pub(crate) fn bench_tier() -> Option<render::WaterTier> {
    WaterPin::of_the_run().tier(|| {
        if cfg!(test) {
            render::WaterTier::FLOOR
        } else {
            let profile = machine::profile();
            render::WaterTier::for_machine(&profile, profile.ray_queries)
        }
    })
}

/// The Planet of `map` for a run with no window ([`bench_tier`]).
pub(crate) fn planet_of(map: WorldMap) -> Planet {
    Planet::new(map)
        .with_water_reach(reach_metres(bench_tier()))
        .with_levers(Levers::for_profile(&machine::profile()))
}

/// Whether the window's adapter has ray queries, which the renderer finds out when it is made (on
/// the main thread, while the Planet is being made on another).
static ADAPTER_RAY_QUERIES: (std::sync::Mutex<Option<bool>>, std::sync::Condvar) =
    (std::sync::Mutex::new(None), std::sync::Condvar::new());

/// Tells the loading thread whether the renderer's adapter has ray queries
/// (`Renderer::rt_unavailable` is `None`): the very adapter that the clouds' tier is chosen by
/// (`Tracer::set_adapter_ray_queries`), so the two tiers cannot disagree.
fn adapter_has_ray_queries(has: bool) {
    *ADAPTER_RAY_QUERIES
        .0
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(has);
    ADAPTER_RAY_QUERIES.1.notify_all();
}

/// How long the loading thread waits for the renderer to say, once the world map is made: the
/// renderer is made in the first moments of the run, so this is the world map's 25 seconds with
/// room to spare, and a window that never comes gets the floor.
const ADAPTER_WAIT: Duration = Duration::from_secs(120);

/// The water tier of the game (ADR 0014, `docs/water.md` "Scaling"): the pin, or the machine's:
/// the floor on the low-end profile and on an adapter without ray queries, as the clouds' tier is,
/// and the ceiling elsewhere. It waits for the renderer's adapter only when the answer depends on
/// it, and is asked once the world map is made (which takes longer than the window), so the Planet
/// is made once, at the tier it keeps for the run.
fn game_tier() -> Option<render::WaterTier> {
    WaterPin::of_the_run().tier(|| {
        let profile = machine::profile();
        if profile.is_low_end() || !profile.ray_queries {
            return render::WaterTier::FLOOR;
        }
        let (known, changed) = &ADAPTER_RAY_QUERIES;
        let guard = known.lock().unwrap_or_else(|e| e.into_inner());
        let (guard, _) = changed
            .wait_timeout_while(guard, ADAPTER_WAIT, |has| has.is_none())
            .unwrap_or_else(|e| e.into_inner());
        let has = guard.unwrap_or_else(|| {
            eprintln!("water: the renderer did not say whether the adapter has ray queries; floor");
            false
        });
        render::WaterTier::for_machine(&profile, has)
    })
}

/// Generates the spawn ring on gentle land of the Planet of `map`: the full crust at level 0
/// within `reach` Voxels, on all the cores, in a store with a pyramid of `levels` levels that
/// reads the Planet itself where it holds nothing ([`Planet::crust_around`]).
///
/// `extra` is the bench's artificial cost of each brick generated (#242, [`planet_gen::cost`]),
/// which the game never has.
fn generate_ground(
    map: WorldMap,
    reach: i32,
    levels: usize,
    extra: Option<std::sync::Arc<planet_gen::cost::ExtraCost>>,
    water: Option<render::WaterTier>,
    at: fn(&Planet) -> [f64; 3],
) -> Ground {
    // The levels with the Plants' shapes are the machine's (a coarse Plant is dear, and the ground
    // above them takes the canopy's tint): the Voxels of the levels below are the same on every
    // machine. The ground cover's share of candidates is the machine's too (#273): a small one has
    // a thinner cover, a subset of the full one's clumps.
    let making = Instant::now();
    let mut planet = Planet::new(map)
        .with_water_reach(reach_metres(water))
        .with_levers(Levers::for_profile(&machine::profile()));
    if let Some(extra) = extra {
        planet = planet.with_extra_cost(extra);
    }
    // The Spawn is the world map's: it was searched for when the map was built.
    let ground = at(&planet);
    let facing = planet.spawn_facing();
    eprintln!(
        "Planet made (Formations' allowance, Spawn) in {:.2?}",
        making.elapsed()
    );
    let started = Instant::now();
    // Listed here, on the loading thread, and only read on the frame thread.
    planet.map().mist_falls();
    let store = planet.crust_around(ground, reach, levels - 1);
    eprintln!(
        "spawn ring ({} m): {} bricks in {:.2?}",
        f64::from(reach) / VOXELS_PER_METRE,
        store.len(),
        started.elapsed()
    );
    let took = started.elapsed();
    // Generation is deterministic, so the server's Planet is what generating it again would
    // give; copying it is quicker. The server draws nothing, so it has no pyramid (an Edit there
    // would remake its coarse bricks for nothing, on the simulation thread), and it reads the
    // Planet itself beyond the ring, which the character cannot leave.
    let copying = Instant::now();
    let mut server_store = store.clone();
    server_store.build_lod(0);
    eprintln!("server store copied in {:.2?}", copying.elapsed());
    Ground {
        planet,
        store,
        server_store,
        camera: spawn_camera(ground, facing),
        ground,
        took,
    }
}

/// Where the character is set down: [`DROP_HEIGHT`] above `ground`, along the radial up.
fn drop_point(ground: [f64; 3]) -> [f64; 3] {
    let length = ground.iter().map(|c| c * c).sum::<f64>().sqrt();
    std::array::from_fn(|a| ground[a] + ground[a] / length * DROP_HEIGHT)
}

/// What the stamina bar shows, if it is shown: the stamina left (0 to 1) while the character is
/// climbing, and nothing in any other mode.
fn stamina_bar(mode: net::MoveMode, stamina: f64) -> Option<f32> {
    (mode == net::MoveMode::Climb).then_some(stamina.clamp(0.0, 1.0) as f32)
}

/// Where to put the character down when it leaves noclip with the camera at `eye`: under the
/// camera, on the ground, if the camera is within or near the character's `leash` (the ball it
/// last walked in), else at the leash's centre. Before it has walked, the camera is near enough
/// if it is within [`SPAWN_REACH`] of the spawn's line through the Planet's centre, and else the
/// character goes back to the spawn.
fn landing(eye: [f64; 3], leash: Option<Leash>, ground: [f64; 3]) -> [f64; 3] {
    let distance = |a: [f64; 3], b: [f64; 3]| {
        (0..3)
            .map(|k| (a[k] - b[k]) * (a[k] - b[k]))
            .sum::<f64>()
            .sqrt()
    };
    let near = f64::from(SPAWN_REACH) - 2.0 * sim::Movement::default().radius;
    if let Some(leash) = leash {
        return if distance(eye, leash.centre) < leash.radius + near {
            eye
        } else {
            leash.centre
        };
    }
    let length = ground.iter().map(|c| c * c).sum::<f64>().sqrt();
    let axis = ground.map(|c| c / length);
    let along: f64 = (0..3).map(|a| eye[a] * axis[a]).sum();
    let square: f64 = eye.iter().map(|c| c * c).sum::<f64>() - along * along;
    if square.is_nan() || square >= near * near {
        drop_point(ground)
    } else {
        eye
    }
}

/// The residency margins: ADR 0004's. The full-size test can run without them to measure what they
/// buy (`FULLSIZE_MARGINS=0`).
fn margins() -> render::lod::Margins {
    #[cfg(test)]
    if std::env::var_os("FULLSIZE_MARGINS").is_some_and(|v| v == "0") {
        return render::lod::Margins::NONE;
    }
    render::lod::Margins::standard()
}

/// The Planet's horizon cap (ADR 0004, #146): what is past the horizon of the camera raised by the
/// vertical margin is not refined or made resident. The full-size test can run without it to
/// measure what it buys (`FULLSIZE_HORIZON=0`).
fn horizon(planet: &Planet) -> Option<render::lod::Horizon> {
    #[cfg(test)]
    if std::env::var_os("FULLSIZE_HORIZON").is_some_and(|v| v == "0") {
        return None;
    }
    Some(render::lod::Horizon::new(planet.sea_radius()))
}

/// Makes the Planet of `map` into what the client starts with: the spawn ring on gentle land,
/// then the Guard, and the scene of the bands drawn from them, with a loader to make the resident set complete
/// (#86). The ring and the Guard are timed, and reported, apart. `extra` is the bench's cost of a
/// generated brick (see [`generate_ground`]).
fn load(
    map: WorldMap,
    reach: i32,
    extra: Option<std::sync::Arc<planet_gen::cost::ExtraCost>>,
    water: Option<render::WaterTier>,
    at: fn(&Planet) -> [f64; 3],
) -> Result<Loaded, RingsFull> {
    // Tools have no player's setting: the command line and the default decide.
    let gpu = loader::gpu_maker::decision(GroundChoice::Automatic).gpu;
    load_with_save(map, reach, extra, water, None, at, gpu)
}

/// [`load`] with the Save's diverged bricks and Journal replayed into both stores, before the
/// scene is packed (#62). With `gpu`, the loader gets the GPU maker of ground (#562), which the
/// caller starts on a device of its own ([`Loaded::gpu_regions`]).
fn load_with_save(
    map: WorldMap,
    reach: i32,
    extra: Option<std::sync::Arc<planet_gen::cost::ExtraCost>>,
    water: Option<render::WaterTier>,
    saved: Option<&save::LoadedSave>,
    at: fn(&Planet) -> [f64; 3],
    gpu: bool,
) -> Result<Loaded, RingsFull> {
    let started = Instant::now();
    let Ground {
        planet,
        mut store,
        mut server_store,
        camera,
        ground,
        took: ring_took,
    } = generate_ground(map, reach, RING_LEVELS, extra, water, at);
    let reserving = Instant::now();
    let bands = Bands::standard(f64::from(default_bias()));
    let room = room_for(bands);
    store.reserve(&room.held);
    store.reserve_water(&room.water);
    store.reserve_resident(room.resident);
    store.set_budget(budget_for(bands));
    eprintln!("store's tables reserved in {:.2?}", reserving.elapsed());
    let guarded = Instant::now();
    // The Guard is made in two parts (#220): the cells that a camera within `GUARD_REACH` of the
    // Spawn could see, which the window waits for, and the rest, which the loader makes while
    // the player plays, two of its workers at a time while there is other work.
    let (visible, later) = loader::plan_guard(
        &planet,
        RING_LEVELS,
        camera.position,
        GUARD_REACH,
        loader::GUARD_MARGIN,
    );
    let held = loader::hold_guard_cells(&mut store, &planet, GUARD_FIRST, &visible, &later);
    let guard_took = guarded.elapsed();
    eprintln!(
        "Guard (levels {GUARD_FIRST} to {}), the {} cells that could be seen from the Spawn of its {}: {held} bricks in {:.2?}; the rest are made in the background",
        RING_LEVELS - 1,
        visible.len(),
        visible.len() + later.len(),
        guarded.elapsed()
    );
    let guard_cells = (visible.len(), later.len());
    let (restored_diverged, restored_seq) = match saved {
        Some(saved) => apply_saved_to_stores(&mut store, &mut server_store, saved),
        None => (Vec::new(), 0),
    };
    let selected = Instant::now();
    // The player waits for this one: at the ordinary priority, as the ring and the Guard are made.
    let loading = machine::loading();
    let mut scene = planet_scene(&store, camera.position, bands, planet.max_radius())?;
    let scene_took = selected.elapsed();
    let cores = machine::threads();
    scene.reserve(room.nodes, room.waiting, room.stuck);
    // The horizon cap and the margins of ADR 0004, on from the start: the selection is only the
    // Guard and the spawn ring now, so looking at its bricks again is cheap.
    scene.set_horizon(&store, horizon(&planet))?;
    scene.set_margins(&store, margins());
    drop(loading);
    let mut loader = Loader::new(
        store.source().expect("the ring's store has a source"),
        camera.position,
        bands,
        loader::workers_for(cores),
    );
    // The GPU maker of regions (#562's trial) wants nothing until it has a device.
    let gpu_regions = gpu.then(|| {
        let (maker, handle) = loader::gpu_maker::maker();
        // A maker is asked by region, so the choice of the GPU turns region jobs on too.
        loader.set_region_jobs(true);
        loader.set_maker(Box::new(maker));
        (planet.clone(), handle)
    });
    loader.reserve(room.waiting);
    loader.request_guard(GUARD_FIRST, RING_LEVELS - 1, later);
    // The bricks the Guard leaves to split are asked for here, as load time, and not in the first
    // frame: there are 5 085 at 320 km (the log's "asked for the children of" line).
    let asked = Instant::now();
    let first = scene.take_wanted();
    let first_count = first.len();
    loader.request(&store, first, camera.position);
    loader.sync(camera.position, bands);
    // What the tables and the scene's buffers allocated, from the tables themselves.
    let (mut tables, mut buffers) = (0, 0);
    for table in store
        .table_sizes()
        .into_iter()
        .chain(scene.table_sizes())
        .chain(loader.table_sizes())
    {
        if table.name.ends_with(" words") {
            buffers += table.bytes;
        } else {
            tables += table.bytes;
        }
    }
    let mib = |bytes: usize| bytes as f64 / (1024.0 * 1024.0);
    eprintln!(
        "asked for the children of {first_count} bricks in {:.2?}; tables made roomy for the \
         full bands: {:.0} MiB, which is in memory in full once a few percent of each is used \
         (hashing touches every page), and on Windows is committed now; and the scene's host \
         buffers {:.0} MiB, with a GPU copy of the same size",
        asked.elapsed(),
        mib(tables),
        mib(buffers)
    );
    let bricks: Vec<usize> = (0..RING_LEVELS).map(|l| scene.level_bricks(l)).collect();
    eprintln!(
        "selected and packed {} bricks in {:.1?}, {scene_took:.1?} of it the scene (per level {bricks:?}, {:.1} MiB)",
        bricks.iter().sum::<usize>(),
        selected.elapsed(),
        scene.used_bytes() as f64 / (1024.0 * 1024.0)
    );
    // The Guard and the selection read the world map all over the Planet; from here the game reads it
    // near the player, and the rest of the Guard's cells in the background (#417). Not between the
    // two: the selection would fault all of it in again.
    planet
        .map()
        .trim_pages(machine::profile().map_pages_budget());
    eprintln!("planet ready after {:.1?}", started.elapsed());
    Ok(Loaded {
        gpu_regions,
        store,
        server_store,
        scene,
        loader,
        camera,
        ground,
        ring_took,
        guard_took,
        guard_cells,
        sea: planet.sea_radius(),
        map: planet.shared_map(),
        flight: None,
        save: None,
        restored: None,
        restored_diverged,
        restored_seq,
    })
}

/// Applies a loaded Save to the client's and the server's stores before both are packed or
/// served (#62): its diverged bricks, then its Journal replayed through `sim::apply`. Returns the
/// bricks that became diverged (for the server to checkpoint later) and the latest Edit sequence.
fn apply_saved_to_stores(
    store: &mut BrickStore,
    server_store: &mut BrickStore,
    saved: &save::LoadedSave,
) -> (Vec<brick_store::BrickCoord>, u64) {
    let mut diverged = Vec::new();
    for brick in &saved.bricks {
        if brick.body == net::BodyId::HOME {
            store.insert(brick.coord, brick.brick.clone());
            server_store.insert(brick.coord, brick.brick.clone());
            diverged.push(brick.coord);
        }
    }
    for entry in &saved.journal {
        if let Ok((seq, op)) = net::decode_journal_entry(&entry.bytes)
            && seq == entry.seq
            && op.body == net::BodyId::HOME
        {
            let plan = sim::plan_bricks(store, &op);
            let undo = sim::write_plan_from(store, &plan, None, None);
            diverged.extend(undo.bricks());
            let plan = sim::plan_bricks(server_store, &op);
            let undo = sim::write_plan_from(server_store, &plan, None, None);
            diverged.extend(undo.bricks());
        }
    }
    if !diverged.is_empty() {
        store.refresh_lod(diverged.iter().copied());
    }
    (diverged, saved.last_seq)
}

/// Puts the camera where a restored player record left it and returns where the character is set
/// down. Walking, the record holds the feet and the camera sits at the eyes; in noclip it holds
/// the camera itself.
fn restore_player_record(record: &sim::persist::PlayerRecord, camera: &mut Camera) -> [f64; 3] {
    if record.camera_mode == sim::persist::CameraMode::Walking {
        let length = record.position.iter().map(|c| c * c).sum::<f64>().sqrt();
        let eye_height = sim::Movement::default().eye_height;
        let up = if length > 1e-6 {
            record.position.map(|c| c / length)
        } else {
            [0.0, 1.0, 0.0]
        };
        camera.position = std::array::from_fn(|a| record.position[a] + up[a] * eye_height);
    } else {
        camera.position = record.position;
    }
    camera.carry_up(camera.position);
    camera.yaw = record.yaw;
    camera.pitch = record.pitch;
    camera.roll = record.roll;
    record.position
}

/// The progress of the loading thread's work for the progress screen (#417): the stage it is at,
/// the fraction of the world map build done (0 to 1, then the packing of the Planet's bricks),
/// and when this load started.
#[derive(Clone, Debug)]
struct LoadProgress {
    label: String,
    fraction: f64,
    started: Instant,
}

impl LoadProgress {
    fn new() -> Self {
        Self {
            label: "Preparing the planet".to_string(),
            fraction: 0.0,
            started: Instant::now(),
        }
    }
}

type ProgressHandle = Arc<Mutex<LoadProgress>>;

/// Publishes a loading stage to the progress screen.
fn publish_progress(progress: Option<&ProgressHandle>, label: &str, fraction: f64) {
    if let Some(progress) = progress
        && let Ok(mut p) = progress.lock()
    {
        p.label = label.to_string();
        p.fraction = fraction.clamp(0.0, 1.0);
    }
}

/// Where a game launch opens or creates its Save (#62).
struct SaveLaunch {
    data_root: Option<std::path::PathBuf>,
    settings: String,
    which: Which,
}

/// The Save a launch opens: the game gets one in its data folder; a flythrough never touches a
/// player's Save, and tools and tests never reach here (#62).
fn save_launch_for(
    flight: bool,
    data_root: Option<std::path::PathBuf>,
    settings: &str,
) -> Option<SaveLaunch> {
    if flight {
        return None;
    }
    data_root.map(|root| SaveLaunch {
        data_root: Some(root),
        settings: settings.to_string(),
        which: Which::Planet,
    })
}

#[cfg(test)]
fn load_planet() -> Loaded {
    load_planet_for(
        None,
        PlanetConfig::pinned(),
        None,
        None,
        false,
        &Stop::default(),
    )
    .expect("the Planet loads")
}

/// Generates the Planet and packs it for the GPU. The world map takes about 25 seconds on eight
/// cores in a release build (several times that in debug), so this runs on its own threads while
/// the window is already up. For `planet`, with a flythrough script's places to find on it
/// (#364), an optional progress handle for the loading screen (#417), and the Save a game launch
/// opens or creates (none for tools, tests and flythroughs, so they never touch a player's Save).
/// `gpu` says that the GPU makes ground (`loader::gpu_maker::decision`). `stop` is asked between
/// the stages: a loading that is given up ends at the next one, without a Save (#832).
fn load_planet_for(
    script: Option<std::path::PathBuf>,
    planet: PlanetConfig,
    progress: Option<ProgressHandle>,
    save_launch: Option<SaveLaunch>,
    gpu: bool,
    stop: &Stop,
) -> Result<Loaded, String> {
    eprintln!(
        "planet: seed {:#x}, radius {} km",
        planet.seed,
        planet.radius_km()
    );
    // The player waits for all of this: the pool's workers run at the ordinary priority until the
    // world is ready (#417).
    let _loading = machine::loading();
    publish_progress(progress.as_ref(), "Starting the planet", 0.0);
    let map_reporter = |bp: planet_gen::world_map::BuildProgress| {
        publish_progress(progress.as_ref(), bp.stage, bp.fraction * 0.85);
    };
    let reported: Option<&(dyn Fn(planet_gen::world_map::BuildProgress) + Send + Sync)> =
        if progress.is_some() {
            Some(&map_reporter)
        } else {
            None
        };
    let (map, _) = world_map_for_reported(planet.seed, planet.radius, reported);
    stop.check()?;
    publish_progress(
        progress.as_ref(),
        "Packing the Planet's ring of bricks",
        0.86,
    );
    let water = game_tier();
    eprintln!("water tier: {water:?}");
    // The Save is opened or created here, on the loading thread (except for a flythrough, which
    // must never touch a player's Save).
    let (save, restored, saved) = match save_launch {
        Some(launch) => {
            // The game does not end in the middle of this.
            let _gate = stop
                .gate
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            stop.check()?;
            let (save, loaded) = open_save_launch(&launch, planet, map.size())?;
            let restored = loaded.as_ref().map(save::LoadedSave::restored);
            (Some(save), restored, loaded)
        }
        None => (None, None, None),
    };
    stop.check()?;
    let mut loaded = load_with_save(
        map,
        SPAWN_REACH,
        None,
        water,
        saved.as_ref(),
        Planet::spawn,
        gpu,
    )
    .expect("the ground around the spawn fits the rings' buffers");
    loaded.save = save;
    loaded.restored = restored;
    stop.check()?;
    // The flight's places are found here, on the loading thread, once the map is made: the tour's
    // searches take a few seconds and the window is not waiting on them.
    publish_progress(progress.as_ref(), "Finding the flight's places", 0.96);
    loaded.flight = script.map(|path| showcase::window::flight_of(&path, loaded.map.clone()));
    publish_progress(progress.as_ref(), "Ready", 1.0);
    Ok(loaded)
}

/// Opens or creates the Save a game launch uses for `planet`, with `map_size` recorded on its
/// home body (#62). A wrong schema or generator version, or a damaged Save, is a clear error and
/// never overwrites the file.
fn open_save_launch(
    launch: &SaveLaunch,
    planet: PlanetConfig,
    map_size: u32,
) -> Result<(save::Save, Option<save::LoadedSave>), String> {
    let Some(data_root) = launch.data_root.as_deref() else {
        return Err("cannot find a data folder for the Save".into());
    };
    let bodies = vec![save::BodyRecord {
        body: net::BodyId::HOME,
        kind: "planet".to_string(),
        numbers: String::new(),
        radius: planet.radius,
        map_size,
    }];
    let meta =
        |id: &str, name: &str| save::Meta::new(id, name, planet.seed, launch.settings.clone());
    let cannot = |error: save::SaveError| format!("cannot open Save: {error}");
    match &launch.which {
        Which::Planet => {
            let opened = save::find_or_create(
                data_root,
                planet.seed,
                planet.radius,
                |id| meta(id, "Home"),
                &bodies,
            )
            .map_err(cannot)?;
            Ok((opened.save, opened.loaded))
        }
        Which::World(dir) => {
            let opened = save::open(dir).map_err(cannot)?;
            Ok((opened.save, Some(opened.loaded)))
        }
        Which::New(name) => {
            let save = save::create_new(data_root, |id| meta(id, name), &bodies).map_err(cannot)?;
            Ok((save, None))
        }
    }
}

/// The full-size world map of `seed` and `radius` (Voxels): read from the cache folder if it was
/// made there before, built (on the machine's threads) and written there if not (#264, see
/// `planet_gen::world_map::cache`). Says which, and how long it took, on stderr. The cache is
/// the client's: a server builds its own map.
pub(crate) fn world_map_for(seed: u64, radius: i32) -> (WorldMap, Duration) {
    world_map_for_reported(seed, radius, None)
}

/// [`world_map_for`], calling `progress` with each build stage for the loading screen (#417).
fn world_map_for_reported(
    seed: u64,
    radius: i32,
    progress: Option<&(dyn Fn(planet_gen::world_map::BuildProgress) + Send + Sync)>,
) -> (WorldMap, Duration) {
    use planet_gen::world_map::cache;
    let dir = cache::default_dir();
    let made = match progress {
        Some(progress) => cache::load_or_build_progress(
            dir.as_deref(),
            seed,
            WORLD_MAP_SIZE,
            radius,
            // The frame thread draws the progress while the map builds: it keeps a core.
            machine::bulk_threads(),
            progress,
        ),
        None => cache::load_or_build(
            dir.as_deref(),
            seed,
            WORLD_MAP_SIZE,
            radius,
            machine::threads(),
        ),
    };
    match (&made.outcome, &made.stages) {
        (cache::Outcome::Hit, _) => eprintln!("world map read from the cache in {:.2?}", made.took),
        (cache::Outcome::Built(why), stages) => {
            eprintln!("world map generated in {:.1?} ({why:?})", made.took);
            if let Some(stages) = stages {
                eprintln!("  stages {stages:.1?}");
            }
            match &made.wrote {
                Some(Ok(took)) => eprintln!("  cached in {took:.2?}"),
                Some(Err(why)) => eprintln!("  not cached: {why}"),
                None => {}
            }
        }
    }
    // Which fallback step chose the Spawn, so a dropped safety rule is seen (#550).
    eprintln!("Spawn: {}", made.map.spawn().step);
    let took = made.took;
    (made.map, took)
}

/// The full-size world map of the pinned seed and home 100 km radius: what the tools and the
/// tests compare on (#397). A launch of the game uses [`world_map_for`] with the seed and radius
/// it drew.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn world_map() -> (WorldMap, Duration) {
    let config = tool_planet();
    world_map_for(config.seed, config.radius)
}

/// The overlay's egui state. The hotbar is always shown, so it runs every frame; F1 only hides
/// the debug panel. In play `Settings::debug_window` says whether that panel is up; `visible` says
/// it for a flythrough and the menus' test page.
struct Gui {
    ctx: egui::Context,
    state: egui_winit::State,
    visible: bool,
}

/// The in-game control that sets the seed and radius before another Planet is made (#397): the
/// fields hold its text, and `requested` asks the frame loop to make it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct PlanetPanel {
    /// What was typed: any text ([`seed_from_text`]), kept as it was typed.
    seed: String,
    /// The seed drawn when an empty field was applied, shown beside it.
    drawn: Option<u64>,
    radius_km: String,
    error: Option<String>,
    requested: bool,
}

impl PlanetPanel {
    fn of(planet: PlanetConfig) -> Self {
        Self {
            seed: format!("{:#x}", planet.seed),
            drawn: None,
            radius_km: planet.radius_km().to_string(),
            error: None,
            requested: false,
        }
    }

    /// The seed the field means, as it is shown beside it: hex, or "random" for an empty field
    /// that has not been applied.
    fn seed_hex(&self) -> String {
        seed_from_text(&self.seed)
            .or(self.drawn)
            .map_or_else(|| "random".to_string(), |s| format!("{s:#x}"))
    }

    /// The Planet the fields ask for. An empty seed draws a random one, as a launch without a
    /// seed does.
    fn parse(&self) -> Result<PlanetConfig, String> {
        let seed = seed_from_text(&self.seed).unwrap_or_else(random_seed);
        let km: u32 = self
            .radius_km
            .trim()
            .parse()
            .map_err(|_| "the radius is not a whole number of km".to_string())?;
        let (lo, hi) = (
            planet_gen::world_map::MIN_RADIUS_KM,
            planet_gen::world_map::MAX_RADIUS_KM,
        );
        if !(lo..=hi).contains(&km) {
            return Err(format!("the radius must be {lo} to {hi} km"));
        }
        Ok(PlanetConfig::from_km(seed, km))
    }
}

/// The fps counter of play while the debug window is off (#867). It is only painted, so it takes
/// no input, and it has a dark backing so that it reads over bright and dark ground. `wall_ms` is
/// the frame time that the debug window's fps comes from.
fn fps_counter(ctx: &egui::Context, wall_ms: Option<f64>) {
    let text = wall_ms.filter(|&ms| ms > 0.0).map_or_else(
        || "fps: n/a".to_string(),
        |ms| format!("fps: {:.0}", 1e3 / ms),
    );
    let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::unique("fps counter"));
    let painter = ctx.layer_painter(layer);
    let text = painter.layout_no_wrap(text, egui::FontId::monospace(14.0), egui::Color32::WHITE);
    let pad = egui::vec2(6.0, 3.0);
    let at = ctx.content_rect().min + egui::vec2(8.0, 8.0);
    let backing = egui::Rect::from_min_size(at, text.size() + pad * 2.0);
    painter.rect_filled(backing, 4.0, egui::Color32::from_black_alpha(170));
    painter.galley(at + pad, text, egui::Color32::WHITE);
}

/// Draws the loading screen while a new save's world map is built and its bricks are packed
/// (#417): a dimmed window, the seed and radius, the current stage, a progress bar and the time
/// since the load began. It is painted over the sky rather than blocking the frame loop, so the
/// window keeps redrawing and stays responsive while the map builds on the loading thread.
fn loading_screen(ctx: &egui::Context, progress: &LoadProgress, planet: PlanetConfig) {
    let screen = ctx.content_rect();
    ctx.layer_painter(egui::LayerId::background()).rect_filled(
        screen,
        0.0,
        egui::Color32::from_black_alpha(185),
    );
    egui::Area::new(egui::Id::unique("loading-screen"))
        .order(egui::Order::Middle)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(430.0);
                ui.heading("Generating the Planet");
                ui.add_space(6.0);
                ui.label(format!(
                    "seed {:#x}, {} km radius",
                    planet.seed,
                    planet.radius_km()
                ));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new());
                    ui.label(&progress.label);
                });
                ui.add_space(4.0);
                ui.add(
                    egui::ProgressBar::new(progress.fraction as f32)
                        .desired_width(410.0)
                        .show_percentage(),
                );
                ui.add_space(4.0);
                ui.label(format!(
                    "{:.0} s elapsed. The window stays responsive while the world map builds on the loading thread.",
                    progress.started.elapsed().as_secs_f64()
                ));
            });
        });
}

/// Whether a loading screen is up: while a Planet is waited for, at first and whenever another is
/// loaded (a change of Planet, or of what makes the ground). Ground that still fills in after
/// control is given is play. The screen is drawn by this, and the GPU maker is told it: the
/// ground's GPU time is limited in play only (`render::share`).
fn loading_screen_up<T>(loading: &Option<Receiver<T>>) -> bool {
    loading.is_some()
}

struct App {
    window: Option<Arc<Window>>,
    /// The display's refresh rate that the clouds' budget is aimed at, as the window's monitor last said.
    cloud_hz: Option<f64>,
    renderer: Option<Renderer>,
    /// What is kept between launches (how rays find the Planet), and the file it is in, if this
    /// machine has a place for one. The overlay changes it, and it is saved at once.
    settings: Settings,
    settings_path: Option<std::path::PathBuf>,
    /// What makes the ground of the Planet that is loaded, or loading (#562), and the GPU maker
    /// that was started for it, if the GPU does.
    ground: loader::gpu_maker::Decision,
    gpu_maker: Option<loader::gpu_maker::Handle>,
    /// The maker's device, made while the loading screen is up.
    gpu_device: Option<loader::gpu_maker::Ahead<render::SideDevice>>,
    gui: Option<Gui>,
    /// The seed and radius of the Planet this launch is on, and the in-game chooser for another
    /// (#397).
    planet: PlanetConfig,
    planet_panel: PlanetPanel,
    /// The Planet, while it is still being generated.
    loading: Option<Receiver<Result<Loaded, String>>>,
    /// What the loading thread is doing, for the progress screen (#417).
    loading_progress: ProgressHandle,
    /// The loading threads, which follow one another (#832).
    loads: Loads,
    /// Home, the panel in a World and what moves between them (#832).
    menus: Menus,
    /// The Planet and the link to the server, once loaded.
    world: Option<World>,
    /// The in-process server, which runs the same simulation as the dedicated one.
    server: Option<ServerHandle>,
    /// The Save writer for this Planet (#62), and the frame thread's saving costs.
    save: Option<save::Save>,
    /// The saved picture of a Save that was left, while it is still being written (#831).
    writing_picture: Option<pictures::Writing>,
    last_save_sync: Instant,
    save_costs: SaveFrameCosts,
    /// When the Planet was handed over, until the bands are first complete.
    filling_since: Option<Instant>,
    /// The frame thread's time on the scene, frame by frame.
    scene_work: SceneWork,
    /// Logs a table that grew or a scene that was packed again (see [`growth`]).
    growth: GrowthWatch,
    /// Where the CPU time of each frame goes, for the overlay and the log of slow frames.
    cpu: CpuBreakdown,
    /// What the Weather's debug keys have set: the clouds' stand-in until the seeded Weather.
    weather: weather::Controls,
    /// What the water's debug keys have set: its wind and tier, from `BHAYANAK_WATER_TIER` at first.
    water: weather::WaterControls,
    camera: Camera,
    fly: Fly,
    /// `client flythrough`: the script to fly (None in the game), and the flight once the Planet is
    /// there to find its places on (#364).
    flight_run: Option<showcase::WindowRun>,
    flying: Option<showcase::window::Playback>,
    /// `client menu-test`: the page of the menus' controls, which is shown instead of the game's
    /// own overlay, and takes the input (#830).
    menu_test: Option<menu::MenuTest>,
    /// The flythrough has played to its end: the window closes.
    finished: bool,
    /// Walking as the character (the default), or flying the camera through everything as a
    /// debug aid (noclip, `N`).
    walking: bool,
    /// Runs the character at the server's tick rate, whatever the frame rate.
    clock: FixedTimestep,
    /// Where the character was set down, once the Planet is loaded.
    spawn: Option<[f64; 3]>,
    /// The feet of the falls of the Planet that is loaded, for their mist (#370).
    mist_falls: Vec<brick_store::FallFoot>,
    /// The eyes after the previous and the latest character tick, which the camera is drawn
    /// between so that it moves smoothly at any frame rate.
    eyes: Option<([f64; 3], [f64; 3])>,
    /// The tool and Material that a click applies, and the palette that picks them.
    editor: Editor,
    /// The button is held on a Dig, which is made once the hold has lasted as long as the
    /// Material's hardness says.
    digging: bool,
    dig: Dig,
    /// How long the Dig being held takes, for the bar that shows it.
    dig_seconds: f64,
    /// Which action each key, button and wheel does (#150).
    bindings: Bindings,
    /// The modifier keys held, which choose what the wheel does.
    modifiers: Mods,
    /// The world clock (#203), which always runs, and the hold of the sky it shows while the
    /// Reference view accumulates a Still view. The key is the view's without the sun: the camera,
    /// the LOD bias, the Edits made and the reference image's size (what the scene's key has, so
    /// the sky is held for exactly as long as the Reference view of it is).
    day: DayClock<(Camera, f32, u64, (u32, u32))>,
    /// The LOD bias in use: output pixels one Voxel may cover. The overlay changes it.
    bias: f32,
    /// How long the view the reference image is of (and the bias) has been still, and with no
    /// Edit made: see [`world::loading_paused_for`].
    still: Stillness<(View, f32, u64)>,
    /// The title last set, so that it is only set when it changes.
    title: String,
    grabbed: bool,
    last_frame: Instant,
    /// The rung of the clouds' ladder that was last logged.
    cloud_rung: Option<usize>,
    /// Set when startup fails inside the event loop, which cannot return errors itself.
    error: Option<Box<dyn Error>>,
}

/// The frame thread's measured saving costs (#62): syncing the player and clock records to the
/// writer, and asking the server for a checkpoint.
#[derive(Clone, Debug, Default)]
struct SaveFrameCosts {
    sync_calls: u64,
    sync_nanos: u64,
    sync_max_nanos: u64,
    checkpoint_requests: u64,
    checkpoint_request_nanos: u64,
    checkpoint_request_max_nanos: u64,
}

/// The latitude, in degrees, of `planet`'s Spawn as the client finds it ([`SPAWN_REACH`]): the one
/// place that says where the sky is fitted, for the game and for look-dev's day sheet.
fn spawn_latitude(planet: &Planet) -> f64 {
    latitude_degrees(planet.spawn())
}

/// The Planet's sky as fitted to its Spawn at `ground` (#339): a deterministic function of the
/// Spawn's latitude, and so of the seed. Until the Planet arrives and says where its Spawn is, there
/// is only sky to look at, from the equator.
fn sky_fit(ground: Option<[f64; 3]>) -> SkyFit {
    SkyFit::at_spawn(ground.map_or(0.0, latitude_degrees))
}

/// A camera [`SPAWN_HEIGHT`] above `ground`, a point on the Planet's ground, with the horizon
/// level to the Planet's radial up, facing the Spawn's view along the ground (`facing`), and
/// pitched down to [`SPAWN_PITCH`].
fn spawn_camera(ground: [f64; 3], facing: [f64; 3]) -> Camera {
    let length = ground.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = ground.map(|c| c / length);
    let position: [f64; 3] = std::array::from_fn(|a| ground[a] + up[a] * SPAWN_HEIGHT);
    let ahead: [f64; 3] = std::array::from_fn(|a| position[a] + facing[a]);
    let mut camera = Camera::looking_at(position, ahead);
    camera.carry_up(position);
    // `looking_at` sets a yaw in the world frame; after `carry_up` the heading is the one of the
    // tangent frame at the Spawn's ground, so set the yaw that looks along `facing` there.
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let dot = |a: [f64; 3], b: [f64; 3]| (0..3).map(|k| a[k] * b[k]).sum::<f64>();
    let side = cross(camera.horizon_up, camera.back);
    camera.yaw = (-dot(facing, side))
        .atan2(-dot(facing, camera.back))
        .rem_euclid(std::f64::consts::TAU);
    camera.turn(0.0, SPAWN_PITCH.to_radians() - camera.pitch);
    camera
}

/// Whether a copy that wrote `written` bytes made the scene's buffers again, which `scene_bytes`
/// is the size of: it wrote all of them. A copy that wrote nothing did not.
fn is_rebuild(written: u64, scene_bytes: u64) -> bool {
    written > 0 && written >= scene_bytes
}

/// Copies what changed in the Planet to the GPU, and counts the time and the bytes it took in
/// `cpu`. A copy that wrote as much as the buffers hold made them again.
fn upload(
    growth: &mut GrowthWatch,
    cpu: &mut CpuBreakdown,
    renderer: &mut Renderer,
    scene: &Scene,
    update: &SceneUpdate,
) -> Result<(), Box<dyn Error>> {
    if matches!(update, SceneUpdate::Rebuilt) {
        growth.rebuilt(scene.rebuild_reason(), Instant::now());
    }
    let (before, started) = (renderer.uploaded_bytes(), Instant::now());
    let result = renderer.update_scene(scene, update);
    cpu.add(Row::UpdateScene, started.elapsed().as_secs_f64() * 1e3);
    let written = renderer.uploaded_bytes() - before;
    cpu.add(Row::SceneBytes, written as f64);
    if is_rebuild(written, renderer.scene_bytes()) {
        cpu.add(Row::Rebuilds, 1.0);
    }
    result
}

/// The display's refresh rate in frames a second, which is the rate the machine is aimed at (the
/// clouds' budget is a share of that frame, `render::cloud_control`); none where the window's monitor
/// does not say.
fn refresh_rate(window: &Window) -> Option<f64> {
    let millihertz = window.current_monitor()?.refresh_rate_millihertz()?;
    (millihertz > 0).then(|| f64::from(millihertz) / 1000.0)
}

impl App {
    /// Aims the clouds' budget at the refresh rate of the monitor the window is on now: read when the
    /// window opens and again when it moves (it may be on another monitor, at another rate) or its
    /// scale factor changes (the same event on most systems). The budget stays tied to the display's rate.
    fn aim_clouds_at_display(&mut self, window: &Window) {
        let Some(hz) = refresh_rate(window) else {
            return;
        };
        if self.cloud_hz == Some(hz) {
            return;
        }
        self.cloud_hz = Some(hz);
        if let Some(renderer) = &mut self.renderer {
            renderer.set_cloud_target_hz(hz);
            eprintln!("clouds: aimed at {hz:.0} frames a second");
        }
    }

    fn new(
        flight_run: Option<showcase::WindowRun>,
        planet: PlanetConfig,
        menu_test: Option<menu::MenuTest>,
        screen: Screen,
    ) -> Self {
        let settings_path = settings::path();
        let settings = settings_path
            .as_deref()
            .map_or_else(Settings::default, |path| {
                let (settings, warning) = Settings::load(path);
                if let Some(warning) = warning {
                    eprintln!("warning: {warning}; the defaults are used");
                }
                settings
            });
        let (bindings, warning) = Bindings::load(bindings::path().as_deref());
        if let Some(warning) = warning {
            eprintln!("warning: {warning}; the default bindings are used");
        }
        let ground = loader::gpu_maker::decision(settings.ground.choice());
        let mut app = Self {
            window: None,
            renderer: None,
            settings,
            settings_path,
            ground,
            gpu_maker: None,
            gpu_device: None,
            gui: None,
            planet,
            planet_panel: PlanetPanel::of(planet),
            loading: None,
            loading_progress: Arc::new(Mutex::new(LoadProgress::new())),
            loads: Loads::default(),
            menus: Menus::new(screen, save::data_dir()),
            world: None,
            server: None,
            save: None,
            writing_picture: None,
            last_save_sync: Instant::now(),
            save_costs: SaveFrameCosts::default(),
            filling_since: None,
            scene_work: SceneWork::default(),
            growth: GrowthWatch::default(),
            cpu: CpuBreakdown::default(),
            // Until the Planet arrives there is only sky to look at, wherever from.
            cloud_hz: None,
            weather: weather::Controls::default(),
            water: weather::WaterControls::starting_at(WaterPin::of_the_run()),
            camera: spawn_camera([0.0, 0.0, f64::from(planet.radius)], [1.0, 0.0, 0.0]),
            fly: Fly::default(),
            flight_run,
            flying: None,
            menu_test,
            finished: false,
            walking: true,
            clock: FixedTimestep::new(Duration::from_secs(1) / TICK_RATE_HZ, MAX_TICKS_PER_FRAME),
            spawn: None,
            mist_falls: Vec::new(),
            eyes: None,
            editor: Editor::default(),
            digging: false,
            dig: Dig::default(),
            dig_seconds: 0.0,
            bindings,
            modifiers: Mods::default(),
            day: Self::new_day_clock(),
            bias: default_bias(),
            still: Stillness::default(),
            title: String::new(),
            grabbed: false,
            last_frame: Instant::now(),
            cloud_rung: None,
            error: None,
        };
        if screen == Screen::World {
            eprintln!(
                "planet: seed {:#x}, radius {} km (repeat with --seed {:#x} --radius-km {})",
                planet.seed,
                planet.radius_km(),
                planet.seed,
                planet.radius_km()
            );
            app.begin_loading(planet, Which::Planet);
        }
        app
    }

    fn init(&mut self, event_loop: &ActiveEventLoop) -> Result<(), Box<dyn Error>> {
        let mut attributes = Window::default_attributes().with_title(TITLE);
        if self.menu_test.is_some() {
            // The size the menus are drawn for.
            attributes = attributes.with_inner_size(winit::dpi::PhysicalSize::new(1280, 720));
        }
        let window = Arc::new(event_loop.create_window(attributes)?);
        let size = window.inner_size();
        // The empty scene shows only sky until the Planet arrives.
        self.renderer = Some(Renderer::new(
            Arc::clone(&window),
            size.width,
            size.height,
            &Scene::default(),
            self.settings.ray_tracing.backend(),
        )?);
        if let Some(renderer) = &self.renderer {
            adapter_has_ray_queries(renderer.rt_unavailable().is_none());
            let rt = renderer.rt();
            match &rt.fallback {
                Some(why) => eprintln!("ray tracing: compute ({why})"),
                None => eprintln!("ray tracing: {}", rt.active.name()),
            }
            eprintln!(
                "gpu device: ray-query features {}",
                if renderer.device_has_ray_queries() {
                    "on (experimental opt-in)"
                } else {
                    "off"
                }
            );
            // A hardware tracer that failed to build, or a device made with fewer demands (#271).
            if let Some(note) = renderer.rt_note() {
                eprintln!("ray tracing: {note}");
            }
        }
        if let Some(renderer) = &mut self.renderer {
            // The atmosphere measures the camera's height from the Planet's sea level.
            renderer.set_planet_radius(f64::from(self.planet.radius));
            // The clouds take about 8% of a frame at the display's rate, under the player's cap.
            renderer.set_cloud_quality(self.settings.cloud_quality.quality());
        }
        self.aim_clouds_at_display(&window);
        let ctx = egui::Context::default();
        menu::theme::install_fonts(&ctx);
        menu::motion::set_reduce_motion(&ctx, self.settings.reduce_motion);
        let state = egui_winit::State::new(
            ctx.clone(),
            egui::ViewportId::ROOT,
            &*window,
            Some(window.scale_factor() as f32),
            window.theme(),
            None,
        );
        self.gui = Some(Gui {
            ctx,
            state,
            // The F1 panel starts hidden on the menus' test page.
            visible: self.menu_test.is_none(),
        });
        self.window = Some(window);
        Ok(())
    }

    /// Hands the Planet to the renderer and starts the server once the loading thread has
    /// finished it.
    fn poll_loading(&mut self) -> Result<(), Box<dyn Error>> {
        let Some(receiver) = &self.loading else {
            return Ok(());
        };
        // Behind the loading screen, where a held-up frame does no harm (#562).
        if self.ground.gpu
            && self.gpu_device.is_none()
            && let Some(renderer) = &self.renderer
        {
            let make = renderer.side_device_maker();
            self.gpu_device = Some(loader::gpu_maker::made_ahead(make));
        }
        match receiver.try_recv() {
            Ok(Ok(mut loaded)) => {
                self.loading = None;
                self.camera = loaded.camera;
                if let Some(renderer) = &mut self.renderer {
                    renderer.set_scene(&loaded.scene)?;
                    // The atmosphere measures the camera's height from this Planet's sea level.
                    renderer.set_planet_radius(loaded.sea);
                    // The Planet's first hardware build can fall back too (#271).
                    if let Some(note) = renderer.rt_note() {
                        eprintln!("ray tracing: {note}");
                    }
                }
                let (client_end, server_end) = net::loopback();
                let server_store = loaded.server_store;
                // The single-player client may land its character anywhere (noclip), so it has
                // debug rights.
                let mut spawn_point = drop_point(loaded.ground);
                let mut restored_clock = false;
                if let Some(restored) = loaded.restored.take() {
                    if let Some(record) = restored.player
                        && record.body == net::BodyId::HOME
                    {
                        self.walking = record.camera_mode == sim::persist::CameraMode::Walking;
                        spawn_point = restore_player_record(&record, &mut self.camera);
                        self.fly.set_flight(record.fly);
                        self.editor.tool = Tool {
                            mode: record.tool,
                            shape: record.shape,
                            radius: record.radius,
                            material: record.material,
                            alignment: record.alignment,
                        };
                    }
                    if let Some(clock) = restored.clock {
                        *self.day.clock_mut() =
                            sim::WorldClock::from_absolute_seconds(clock.seconds, clock.day_length);
                        restored_clock = true;
                    }
                }
                let save_sender = loaded.save.as_ref().map(save::Save::sender);
                let restored_seq = loaded.restored_seq;
                let restored_diverged = loaded.restored_diverged.clone();
                self.server = Some(sim::spawn(
                    move || {
                        let mut server = sim::Server::new(server_store, spawn_point)
                            .with_debug_client(0)
                            .with_global_seq(restored_seq)
                            .with_diverged(restored_diverged);
                        if let Some(sender) = save_sender {
                            server = server.with_save(sender);
                        }
                        server
                    },
                    vec![server_end],
                ));
                let mut world = World::new(loaded.scene, Predictor::new(loaded.store), client_end)
                    .with_guard_hold(loaded.camera.position, GUARD_REACH)
                    .with_loader(loaded.loader);
                if let Some(renderer) = &self.renderer {
                    world.set_scene_paging(renderer.scene_paging());
                }
                world.spawn(spawn_point)?;
                // The sky is fitted to the Spawn (#339): its hemisphere's calendar and its golden
                // hour and bearing, so that the hero look holds there. A clock that nobody has
                // set yet starts at the Spawn's morning golden hour; a Save's clock is restored
                // as it was left (#62).
                let fit = sky_fit(Some(loaded.ground));
                self.day.set_fit(fit);
                if !restored_clock && self.day.clock().epoch() == 0 {
                    self.day.clock_mut().set_time_of_day(fit.start_time());
                }
                self.spawn = Some(loaded.ground);
                self.mist_falls = loaded.map.mist_falls().to_vec();
                if let (Some(flight), Some(run)) = (loaded.flight, &self.flight_run) {
                    let (flight, render) = flight?;
                    let planet = Planet::from_shared_map(loaded.map.clone());
                    let ground = move |d: [f64; 3]| showcase::places::ground_over_sea(&planet, d);
                    self.flying = Some(showcase::window::Playback::new(
                        flight,
                        render,
                        fit,
                        run.warm,
                        run.hide_ui,
                        Box::new(ground),
                    ));
                }
                self.world = Some(world);
                // The fill gets a device of its own, made and set up off the frame thread; the
                // CPU makes all ground until it is ready, and for good if it cannot be (#562).
                // No maker is running behind the loading screen (the processor makes the ring there), so
                // nothing has to wind the fill down when the screen goes (`FillService::wind_down`).
                if let (Some((planet, maker)), Some(renderer)) =
                    (loaded.gpu_regions.take(), &self.renderer)
                {
                    // Made already, unless the Planet was ready before it could be asked for.
                    let device = self.gpu_device.take().unwrap_or_else(|| {
                        loader::gpu_maker::made_ahead(renderer.side_device_maker())
                    });
                    maker.start_in_background(move || device.wait(), planet);
                    self.gpu_maker = Some(maker);
                }
                self.save = loaded.save.take();
                self.menus.world_dir = self
                    .save
                    .as_ref()
                    .and_then(|save| save.database().parent())
                    .map(std::path::Path::to_path_buf);
                self.last_save_sync = Instant::now();
                self.filling_since = Some(Instant::now());
                self.clock =
                    FixedTimestep::new(Duration::from_secs(1) / TICK_RATE_HZ, MAX_TICKS_PER_FRAME);
            }
            Ok(Err(message)) => return self.loading_failed(message),
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                return self.loading_failed("the Planet failed to generate".into());
            }
        }
        Ok(())
    }

    /// The player's record for the Save (#62): the place, orientation, flight, tool, brush,
    /// material and camera mode. Walking, the place is the character's feet; in noclip it is the
    /// camera. `None` while the walking character has not spawned yet, so an earlier place is not
    /// overwritten with the camera.
    fn save_player(&self) -> Option<sim::persist::PlayerRecord> {
        let tool = &self.editor.tool;
        let position = if self.walking {
            self.world.as_ref()?.feet()?
        } else {
            self.camera.position
        };
        Some(sim::persist::PlayerRecord {
            body: net::BodyId::HOME,
            position,
            yaw: self.camera.yaw,
            pitch: self.camera.pitch,
            roll: self.camera.roll,
            fly: self.fly.flight(),
            tool: tool.mode,
            shape: tool.shape,
            radius: tool.radius,
            alignment: tool.alignment,
            material: tool.material,
            camera_mode: if self.walking {
                sim::persist::CameraMode::Walking
            } else {
                sim::persist::CameraMode::Noclip
            },
        })
    }

    /// Hands the player and World clock records to the Save writer, at most once a second unless
    /// `force` (Esc and shutdown).
    fn sync_save(&mut self, force: bool) {
        let now = Instant::now();
        if !force && now.duration_since(self.last_save_sync) < Duration::from_secs(1) {
            return;
        }
        self.last_save_sync = now;
        let (nanos, error, writer_stopped) = {
            let Some(save) = self.save.as_ref() else {
                return;
            };
            let started = Instant::now();
            if let Some(record) = self.save_player() {
                let _ = save.set_player(0, record);
            }
            let clock = *self.day.clock();
            let _ = save.set_clock(
                net::BodyId::HOME,
                clock.absolute_seconds(),
                clock.day_length_seconds(),
            );
            let nanos = started.elapsed().as_nanos() as u64;
            (nanos, save.take_error(), save.writer_panicked())
        };
        self.save_costs.sync_calls += 1;
        self.save_costs.sync_nanos += nanos;
        self.save_costs.sync_max_nanos = self.save_costs.sync_max_nanos.max(nanos);
        if let Some(error) = error {
            eprintln!("Save: {error}");
            self.menus.warning = Some((error, Instant::now()));
        }
        // A writer that panicked reports nothing itself, and nothing else would say it (#865).
        if writer_stopped && !self.menus.writer_stopped {
            eprintln!("Save: the Save writer stopped; changes are no longer saved");
            self.menus.writer_stopped = true;
        }
    }

    /// Asks the in-process server for a checkpoint (Esc in single-player, and shutdown).
    fn request_save_checkpoint(&mut self) {
        self.sync_save(true);
        let (nanos, checkpoint) = {
            let Some(server) = self.server.as_ref() else {
                return;
            };
            let staged = self.save.is_some();
            let started = Instant::now();
            if staged {
                server.request_checkpoint();
            }
            (started.elapsed().as_nanos() as u64, staged)
        };
        if checkpoint {
            self.save_costs.checkpoint_requests += 1;
            self.save_costs.checkpoint_request_nanos += nanos;
            self.save_costs.checkpoint_request_max_nanos =
                self.save_costs.checkpoint_request_max_nanos.max(nanos);
        }
    }

    /// **The one way out of a Save** (#831): keeps the view as its newest saved picture and
    /// closes it ([`pictures::leave`]). Closing the window, a change of Planet and "Save and quit"
    /// take it. A run without a Save (a flythrough) keeps no picture, and
    /// neither does one that ends in an error: the older picture stays, as after a crash.
    fn leave_save(&mut self) {
        let began = Instant::now();
        let folder = self.save.as_ref().and_then(save::Save::pictures_dir);
        let picture = match (folder, &mut self.renderer) {
            (Some(folder), Some(renderer)) if self.error.is_none() => {
                renderer.capture().map(|view| pictures::Picture {
                    view,
                    folder,
                    frame_thread: began.elapsed(),
                })
            }
            _ => None,
        };
        let earlier = self.writing_picture.take();
        self.writing_picture = pictures::leave(picture, earlier, || self.close_save());
    }

    /// Stops the server, checkpoints the Save and closes its writer, reporting the measured costs
    /// (#62). A Save that cannot be written is kept in [`Menus::unsaved`] (#832). A server
    /// thread that panicked does not keep the Save from being closed, and Home says what happened
    /// (#865).
    fn close_save(&mut self) {
        self.sync_save(true);
        let handle = self.server.take();
        let had_server = handle.is_some();
        let stopped = handle.and_then(ServerHandle::stop);
        let server_panicked = had_server && stopped.is_none();
        // With no server there is no checkpoint, and none is needed: every Edit that the server
        // took went to the writer for the Journal as it was applied.
        if let Some(mut server) = stopped {
            let costs = server.save_costs().clone();
            server.checkpoint_now();
            let avg = |total: u64, count: u64| {
                if count == 0 {
                    0.0
                } else {
                    total as f64 / count as f64 / 1000.0
                }
            };
            eprintln!(
                "Save server tick: journal append {} calls, avg {:.2} us, max {:.1} us; checkpoint {} ticks, avg {:.2} us, max {:.1} us (tick budget {:.2} ms); handoff max {:.1} us",
                costs.journal_appends,
                avg(costs.journal_append_nanos, costs.journal_appends),
                costs.journal_append_max_nanos as f64 / 1000.0,
                costs.checkpoint_ticks,
                avg(costs.checkpoint_tick_nanos, costs.checkpoint_ticks),
                costs.checkpoint_tick_max_nanos as f64 / 1000.0,
                1000.0 / f64::from(sim::TICK_RATE_HZ),
                costs.checkpoint_handoff_max_nanos as f64 / 1000.0,
            );
        }
        let had_save = self.save.is_some();
        if let Some(mut save) = self.save.take() {
            let closed = save.finish();
            if let Some(error) = save.take_error() {
                eprintln!("Save: {error}");
            }
            if let Err(error) = closed {
                eprintln!("Save: {error}");
                self.menus.unsaved = Some(Unsaved {
                    why: error.to_string(),
                    save,
                });
            }
        }
        if server_panicked {
            let saved = had_save && self.menus.unsaved.is_none();
            self.menus.home.message = Some(flow::server_stopped(saved));
        }
        let costs = &self.save_costs;
        let avg = |total: u64, count: u64| {
            if count == 0 {
                0.0
            } else {
                total as f64 / count as f64 / 1000.0
            }
        };
        if costs.sync_calls > 0 {
            eprintln!(
                "Save frame thread: metadata sync {} calls, avg {:.2} us, max {:.1} us; checkpoint requests {} calls, avg {:.2} us, max {:.1} us",
                costs.sync_calls,
                avg(costs.sync_nanos, costs.sync_calls),
                costs.sync_max_nanos as f64 / 1000.0,
                costs.checkpoint_requests,
                avg(costs.checkpoint_request_nanos, costs.checkpoint_requests),
                costs.checkpoint_request_max_nanos as f64 / 1000.0,
            );
        }
    }

    /// Drops the Planet that is loaded and starts making another of `planet`, chosen by the
    /// in-game control (#397): the old Save is checkpointed and closed, and the new Planet opens
    /// its own Save (#62).
    fn start_planet(&mut self, planet: PlanetConfig) {
        eprintln!(
            "planet: making seed {:#x}, radius {} km (repeat with --seed {:#x} --radius-km {})",
            planet.seed,
            planet.radius_km(),
            planet.seed,
            planet.radius_km()
        );
        // The same Planet is loaded again from its Save (a change of what makes the ground):
        // the player has not left it.
        let which = match (planet == self.planet, self.menus.world_dir.clone()) {
            (true, Some(dir)) => Which::World(dir),
            _ => Which::Planet,
        };
        if planet == self.planet {
            self.close_save();
        } else {
            self.leave_save();
        }
        // Nothing else is opened while a World waits to be written.
        if self.menus.unsaved.is_some() {
            self.go_home();
            return;
        }
        self.drop_world();
        self.begin_loading(planet, which);
    }

    /// Ends the GPU maker, once the World whose loader held it is gone.
    fn stop_gpu_maker(&mut self) {
        if let Some(maker) = self.gpu_maker.take() {
            maker.stop();
        }
    }

    /// Keeps the player's choice of what makes the ground (#562). Where that changes what the
    /// loaded Planet uses, the Planet is loaded again from its Save, so that the ground round the
    /// player is all of one making; the Edits, the place and the clock come from the Save. Where
    /// there is no Save to load from, it takes effect at the next start.
    fn set_ground(&mut self, choice: GroundChoice) {
        self.settings.ground = GroundSetting::of(choice);
        if let Some(path) = &self.settings_path
            && let Err(e) = self.settings.save(path)
        {
            eprintln!("warning: cannot save {}: {e}", path.display());
        }
        let decision = loader::gpu_maker::decision(choice);
        if decision.gpu == self.ground.gpu {
            self.ground = decision;
        } else if self.world.is_some() && self.save.is_some() {
            eprintln!(
                "ground: {} chosen, loading the Planet again from its Save",
                choice.name()
            );
            self.start_planet(self.planet);
        }
    }

    /// What the panel says makes the ground.
    fn ground_in_use(&self) -> String {
        let maker = self
            .gpu_maker
            .as_ref()
            .map(loader::gpu_maker::Handle::state);
        let counts = self
            .world
            .as_ref()
            .and_then(World::loader)
            .map_or_else(Default::default, |stats| stats.regions);
        let mut said = loader::gpu_maker::status(self.ground, maker.as_ref(), counts);
        if loader::gpu_maker::decision(self.settings.ground.choice()).gpu != self.ground.gpu {
            said.push_str("; your new choice takes effect at the next start");
        }
        said
    }

    /// Takes in the server's answers to our Edits.
    fn poll_server(&mut self) -> Result<(), Box<dyn Error>> {
        let Some(world) = &mut self.world else {
            return Ok(());
        };
        let span = self.cpu.start();
        let update = world.poll()?;
        let resim = world.take_resim().as_secs_f64() * 1e3;
        self.cpu.add(Row::Resim, resim);
        let shown = self.show(update);
        self.edits_to_the_cache();
        self.cpu.finish(Row::Poll, span, resim);
        shown
    }

    /// Applies the tool where the camera looks. The Edit is drawn at once and confirmed by the
    /// server. Only the character edits: the server holds an Edit to the reach of its eyes, and the
    /// noclip camera is not where they are.
    fn edit(&mut self) -> Result<(), Box<dyn Error>> {
        let Some(world) = &mut self.world else {
            return Ok(());
        };
        if !self.walking {
            return Ok(());
        }
        let update = world.edit(&self.camera, &self.editor.tool)?;
        self.show(update)?;
        self.edits_to_the_cache();
        Ok(())
    }

    /// Tells the radiance cache which bricks Edits changed, from the Edit and not from the patch
    /// that the scene thread makes of it later: the cache follows the light there faster, and
    /// streaming, which is not an Edit, does not make it forget.
    fn edits_to_the_cache(&mut self) {
        if let Some(world) = &mut self.world {
            // Taken with no renderer too, so that the list does not grow with nothing to read it.
            let bricks = world.take_edited();
            if let (Some(renderer), false) = (&mut self.renderer, bricks.is_empty()) {
                renderer.edit_made(&bricks);
            }
        }
    }

    /// Holds a Dig for `dt` seconds, while the button is down on one: it is made, as an ordinary
    /// Edit, once the Material aimed at has been held on for as long as its hardness says.
    fn dig_step(&mut self, dt: f64) -> Result<(), Box<dyn Error>> {
        let holding = self.digging
            && self.walking
            && self.grabbed
            && !self.editor.palette_open
            && self.editor.editing;
        let aim = self
            .world
            .as_ref()
            .filter(|_| holding)
            .and_then(|world| world.dig_aim(&self.camera, &self.editor.tool));
        if let Some((_, seconds)) = aim {
            self.dig_seconds = seconds;
        }
        if self.dig.hold(dt, aim) {
            self.edit()?;
        }
        Ok(())
    }

    /// Captures or releases the mouse as the editor asks, and lets go of a Dig.
    fn apply_grab(&mut self, grab: Option<Grab>) {
        if let Some(grab) = grab {
            self.grab(grab == Grab::Capture);
        }
    }

    /// Feeds `input` to the editor. Switching Editing off lets go of a held Dig, so a button
    /// held through off and on again does not start it again.
    fn editor_input(&mut self, input: Input) -> Option<Grab> {
        apply_editor_input(
            &mut self.editor,
            input,
            self.grabbed,
            &mut self.digging,
            &mut self.dig,
        )
    }

    /// Shows what a click would change, while the character has the mouse. It is the Edit's own
    /// list of Voxels, so it is what the click does once it is up to date; while the bricks it
    /// reads are being made, or the aim moves faster than they are, it shows the last Edit made
    /// the ghost of, a little way off (see `World::show_ghost`).
    fn aim(&mut self) {
        let aimed = self.walking && self.grabbed && self.editor.editing;
        match &mut self.world {
            Some(world) if aimed => world.show_ghost(&self.camera, &self.editor.tool),
            Some(world) => world.hide_ghost(),
            None => {}
        }
    }

    /// Runs the character for the time that has passed, as ticks at the server's rate, and puts
    /// the camera at its eyes: between the last two ticks, so that it is smooth. The camera's
    /// horizon is kept level to the Planet's radial up.
    fn walk(&mut self, dt: f64) -> Result<(), Box<dyn Error>> {
        let Some(world) = &mut self.world else {
            return Ok(());
        };
        let (span, generated) = (self.cpu.start(), world.ground_generated());
        let ticks = self.clock.advance(Duration::from_secs_f64(dt));
        self.cpu.add(Row::Ticks, f64::from(ticks));
        for _ in 0..ticks {
            world.walk(self.fly.move_input(&self.camera))?;
            if let Some(eye) = world.eye() {
                let before = self.eyes.map_or(eye, |(_, latest)| latest);
                self.eyes = Some((before, eye));
            }
        }
        if let Some((before, latest)) = self.eyes {
            let step = Duration::from_secs(1) / TICK_RATE_HZ;
            let alpha = 1.0 - self.clock.until_next_tick().as_secs_f64() / step.as_secs_f64();
            self.camera.position =
                std::array::from_fn(|a| before[a] + (latest[a] - before[a]) * alpha);
            self.camera.carry_up(self.camera.position);
        }
        self.cpu.add(
            Row::GroundBricks,
            (world.ground_generated() - generated) as f64,
        );
        let fill = world.take_fill_time().as_secs_f64() * 1e3;
        self.cpu.add(Row::GroundFill, fill);
        self.cpu.finish(Row::SimTicks, span, fill);
        Ok(())
    }

    /// Switches between walking as the character and flying the camera through everything. On
    /// the way back the character is set down where the camera is.
    fn toggle_noclip(&mut self) -> Result<(), Box<dyn Error>> {
        self.walking = !self.walking;
        // The character is not flying when it is put down again.
        self.fly.set_flight(false);
        self.eyes = None;
        // The character does not roll.
        self.camera.roll = 0.0;
        if let (true, Some(world), Some(ground)) = (self.walking, &mut self.world, &self.spawn) {
            let leash = world.leash();
            world.spawn(landing(self.camera.position, leash, *ground))?;
        }
        Ok(())
    }

    /// What the scene does about a Still view in this frame, decided before the frame takes in
    /// anything the scene thread made: every scene update restarts the reference image, so a view
    /// that goes Still first has the scene catch up with the camera, with loading going on and
    /// Primary drawn, and then the scene thread takes in no arrival, does not move the scene to the
    /// camera and takes no step of coarsening (an Edit still goes through) for as long as the
    /// reference image accumulates, and does all of that in the frame that anything changes (#94,
    /// #217). An Edit ends Still (CONTEXT.md): it is part of the key ([`World::still_key`]).
    fn hold_still(&mut self) {
        let (Some(world), Some(renderer)) = (&mut self.world, &mut self.renderer) else {
            return;
        };
        let key = world.still_key(renderer.view(&self.camera), self.bias);
        let still_frames = self.still.observe(key);
        let hold = world.hold_still(renderer.mode(), still_frames, self.camera.position);
        renderer.set_reference_wait(hold == world::Hold::CatchingUp);
    }

    /// Moves the rings of the Planet to the camera, and copies what that changed to the GPU.
    fn recentre(&mut self) -> Result<(), Box<dyn Error>> {
        let Some(world) = &mut self.world else {
            return Ok(());
        };
        world.look(self.camera.forward());
        // A flight tells the loader where the camera is going, which it knows and need not measure.
        let update = match &self.flying {
            Some(flying) => world.recentre_moving(self.camera.position, flying.velocity())?,
            None => world.recentre(self.camera.position)?,
        };
        self.show(update)
    }

    /// Copies to the GPU what the scene thread made since the last frame (it takes in the bricks the
    /// loader has generated). Reports once, when the resident set is first complete for the bands:
    /// nothing waits for bricks and nothing is queued.
    fn stream(&mut self) -> Result<(), Box<dyn Error>> {
        let (Some(world), Some(renderer)) = (&mut self.world, &mut self.renderer) else {
            return Ok(());
        };
        let (cpu, growth) = (&mut self.cpu, &mut self.growth);
        world.stream(self.camera.position, |scene, update| {
            upload(growth, cpu, renderer, scene, update)
        })?;
        self.growth.check(world, Instant::now());
        if let (Some(since), Some(world)) = (self.filling_since, &self.world)
            && world.waiting() == 0
            && world.loader().is_some_and(|l| l.pending == 0)
        {
            eprintln!(
                "resident set complete for the bands {:.1?} after the first frame: {} bricks generated",
                since.elapsed(),
                world.loader().map_or(0, |l| l.generated)
            );
            self.filling_since = None;
        }
        Ok(())
    }

    /// One frame of the flythrough (#364): the camera, the sky, the Weather and the water at the
    /// script's time; and what the streaming did at that camera, for the flight to wait for or to say.
    fn fly_the_script(&mut self, dt: f64) {
        let (Some(flying), Some(world)) = (&mut self.flying, &self.world) else {
            return;
        };
        let pose = flying.pose();
        self.camera = pose.camera();
        let position = self.camera.position;
        let loader = world.loader().unwrap_or_default();
        let streaming = showcase::window::Streaming {
            caught_up: world.caught_up(position)
                && world.waiting() + world.rebanding() == 0
                && loader.pending == 0,
            lag_metres: world.lag(position) / VOXELS_PER_METRE,
            queued: loader.pending,
        };
        let t = flying.time();
        let render = flying.render();
        let weather = pose.cover.map_or(render::Weather::Clear, |cover| {
            render::Weather::Override(
                render::WeatherOverride::new(render.regime)
                    .with_cover(cover)
                    .at_time(t),
            )
        });
        if let Some(renderer) = &mut self.renderer {
            let latitude = latitude_degrees(position);
            let drive = flying.sky(&pose, latitude);
            renderer.set_day_sky(drive.sky, drive.jumped);
            renderer.set_water_time(t);
            renderer.set_weather(weather);
            let falls =
                brick_store::nearest_fall_feet(position, &self.mist_falls, &machine::profile());
            renderer.set_falls(&falls);
        }
        if flying.advance(dt, streaming) {
            eprintln!("flythrough: finished");
            self.finished = true;
        }
    }

    /// Selects the bricks again for a LOD bias of `bias`, and copies the result to the GPU.
    fn set_bias(&mut self, bias: f32) -> Result<(), Box<dyn Error>> {
        self.bias = bias;
        let Some(world) = &mut self.world else {
            return Ok(());
        };
        let update = world.set_bands(Bands::standard(f64::from(bias)))?;
        self.show(update)
    }

    /// Steps the clouds' quality cap (Auto, Low, Medium, High) and keeps it for the next launch.
    fn cycle_cloud_quality(&mut self) {
        let next = self.settings.cloud_quality.quality().next();
        self.settings.cloud_quality = settings::CloudSetting::of(next);
        if let Some(renderer) = &mut self.renderer {
            renderer.set_cloud_quality(next);
            let status = renderer.cloud_status();
            eprintln!(
                "clouds: quality {} (rung {} of {}, a budget of {:.2} ms)",
                next.name(),
                status.rung,
                status.rungs - 1,
                status.budget_ms
            );
        }
        if let Some(path) = &self.settings_path
            && let Err(e) = self.settings.save(path)
        {
            eprintln!("warning: cannot save {}: {e}", path.display());
        }
    }

    /// Says on the log when the clouds' controller has moved to another rung of its ladder.
    fn log_cloud_quality(&mut self) {
        let Some(renderer) = &self.renderer else {
            return;
        };
        let status = renderer.cloud_status();
        if self.cloud_rung != Some(status.rung) {
            if self.cloud_rung.is_some() {
                eprintln!(
                    "clouds: rung {} of {} ({:.2} ms measured of a budget of {:.2}), {:?}",
                    status.rung,
                    status.rungs - 1,
                    status.measured_ms.unwrap_or(0.0),
                    status.budget_ms,
                    renderer.cloud_tier()
                );
            }
            self.cloud_rung = Some(status.rung);
        }
    }

    /// Changes how rays find the Planet to `requested` (the overlay's setting, #50) for the Planet
    /// that is being drawn, and keeps the setting for the next launch.
    fn set_ray_tracing(&mut self, requested: RtBackend) -> Result<(), Box<dyn Error>> {
        let empty = Scene::default();
        let scene = self.world.as_ref().map_or(&empty, World::scene);
        if let Some(renderer) = &mut self.renderer {
            renderer.set_backend(scene, requested)?;
            eprintln!("ray tracing: {}", renderer.rt().active.name());
            if let Some(note) = renderer.rt_note() {
                eprintln!("ray tracing: {note}");
            }
        }
        self.settings.ray_tracing = RayTracing::of(requested);
        if let Some(path) = &self.settings_path
            && let Err(e) = self.settings.save(path)
        {
            eprintln!("warning: cannot save {}: {e}", path.display());
        }
        Ok(())
    }

    /// Copies what changed in the Planet to the GPU.
    fn show(&mut self, update: Option<SceneUpdate>) -> Result<(), Box<dyn Error>> {
        if let (Some(update), Some(world), Some(renderer)) =
            (update, &self.world, &mut self.renderer)
        {
            upload(
                &mut self.growth,
                &mut self.cpu,
                renderer,
                world.scene(),
                &update,
            )?;
        }
        Ok(())
    }

    /// Shows in the window title whether the Planet is still being generated. The rest of the
    /// state (mode, sample count, timings) is in the overlay.
    fn update_title(&mut self) {
        let Some(window) = &self.window else { return };
        let planet = format!(
            "seed {:#x}, {} km",
            self.planet.seed,
            self.planet.radius_km()
        );
        let title = if self.menus.screen == Screen::Home {
            TITLE.to_string()
        } else if self.loading.is_some() {
            format!("{TITLE} (generating {planet}...)")
        } else if !self.walking {
            format!("{TITLE} (noclip, {planet})")
        } else {
            format!("{TITLE} [{planet}] [{}]", self.editor.tool.describe())
        };
        if title != self.title {
            window.set_title(&title);
            self.title = title;
        }
    }

    /// Sets the world clock to `time_of_day` (wrapped into a day): the sun and the moon jump to
    /// where they are then.
    fn set_time_of_day(&mut self, time_of_day: f64) {
        self.day.clock_mut().set_time_of_day(time_of_day);
    }

    /// Runs the world clock for the frame and gives the renderer the sky: the clock's, unless the
    /// Reference view is accumulating a Still view, when the sky shown is held (see [`day`]). Before
    /// [`App::hold_still`], whose view has the sun in it.
    fn step_day(&mut self, seconds: f64) {
        let edits = self.world.as_ref().map_or(0, World::edits_made);
        let mode = self.renderer.as_ref().map_or(Mode::Primary, Renderer::mode);
        let size = self
            .renderer
            .as_ref()
            .map_or((0, 0), Renderer::reference_size);
        // The sun's path is tilted by the latitude of the point under the camera, at every height.
        let latitude = latitude_degrees(self.camera.position);
        let drive = self.day.frame(
            seconds,
            (self.camera, self.bias, edits, size),
            mode,
            latitude,
        );
        if let Some(renderer) = &mut self.renderer {
            renderer.set_day_sky(drive.sky, drive.jumped);
            // The water's time is the shown clock's, held and caught up as the sky is (#366).
            renderer.set_water_time(self.day.water_time());
        }
    }

    /// Hands `event` to the overlay and says whether the overlay used it, in which case the
    /// camera and the dig must ignore it. While the mouse is captured for looking around, the
    /// overlay gets no pointer events (the cursor is not on the screen) except button releases, so
    /// that it never believes a button is still down.
    fn overlay_event(&mut self, event: &WindowEvent) -> bool {
        let (Some(window), Some(gui)) = (&self.window, &mut self.gui) else {
            return false;
        };
        if matches!(event, WindowEvent::RedrawRequested) {
            return false;
        }
        let pointer = matches!(
            event,
            WindowEvent::CursorMoved { .. }
                | WindowEvent::CursorEntered { .. }
                | WindowEvent::CursorLeft { .. }
                | WindowEvent::MouseWheel { .. }
                | WindowEvent::MouseInput { .. }
                | WindowEvent::Touch(_)
        );
        let release = matches!(
            event,
            WindowEvent::MouseInput {
                state: ElementState::Released,
                ..
            }
        );
        if pointer && self.grabbed && !release {
            return false;
        }
        gui.state.on_window_event(window, event).consumed
    }

    /// Lays out the overlay for this frame (the hotbar while Editing is on, the debug panel if it
    /// is shown) and applies what the user changed in it.
    fn run_overlay(&mut self) -> Option<egui::FullOutput> {
        let ground_in_use = self.ground_in_use();
        let play = self.is_play();
        let (Some(window), Some(renderer), Some(gui)) =
            (&self.window, &mut self.renderer, &mut self.gui)
        else {
            return None;
        };
        let mut input = gui.state.take_egui_input(window);
        // The menus' pictures (`menu-test --shots`), before anything reads the renderer.
        if let Some(menu::MenuTest {
            page,
            shots: Some(shots),
            ..
        }) = &mut self.menu_test
        {
            let loading = loading_screen_up(&self.loading);
            match shots.drive(&gui.ctx, page, renderer, &mut input, loading) {
                Ok(done) => {
                    gui.visible = shots.shows_game();
                    self.finished |= done;
                }
                Err(why) => {
                    self.error = Some(why.into());
                    self.finished = true;
                }
            }
        }
        // The ghost and the hotbar are painted by the same pass, so a hidden debug panel still
        // runs it.
        let ghost = self.world.as_ref().and_then(World::ghost);
        let before = Controls {
            mode: renderer.mode(),
            debug_view: renderer.debug_view(),
            day: DayControls {
                hours: (self.day.clock().time_of_day() * f64::from(DayControls::HOURS)) as f32,
                day_minutes: (self.day.clock().day_length_seconds() / 60.0) as f32,
                paused: self.day.clock().is_paused(),
                date: self.day.clock().date(),
            },
            stages: renderer.stages(),
            bias: self.bias,
            backend: renderer.rt().requested,
            ground: self.settings.ground.choice(),
        };
        let mut controls = before;
        let rt_note = renderer.rt_note();
        let info = overlay::Info {
            timings: renderer.timings(),
            cpu: &self.cpu,
            present_mode: renderer.present_mode(),
            timers_supported: renderer.timers_supported(),
            samples: renderer.samples(),
            samples_per_frame: renderer.samples_per_frame(),
            // Only said while there is something that waits.
            loading_paused: self
                .world
                .as_ref()
                .is_some_and(|w| w.loading_paused() && w.loader().is_some_and(|l| l.pending > 0)),
            scene_memory: SceneMemory {
                used: self.world.as_ref().map_or(0, World::used_bytes),
                allocated: renderer.scene_bytes(),
            },
            lod: self.world.as_ref().and_then(lod_info),
            rt_active: renderer.rt().active,
            rt_unavailable: renderer.rt_unavailable(),
            rt_note: rt_note.as_deref(),
            gpu_errors: renderer.gpu_errors(),
            ground_in_use: &ground_in_use,
            gpu_ground_unavailable: (!loader::gpu_maker::GPU_CHOICE_READY)
                .then_some(loader::gpu_maker::GPU_NOT_READY),
        };
        let camera = &self.camera;
        let slots = tool::slot_labels();
        let status = self.editor.tool.describe();
        let (selected, material) = (self.editor.tool.slot(), self.editor.tool.material.0);
        let editing = self.editor.editing;
        let dig = self.dig.progress(self.dig_seconds);
        // The stamina bar is there only while the character is climbing.
        let stamina = self
            .world
            .as_ref()
            .and_then(World::body)
            .and_then(|(mode, stamina)| stamina_bar(mode, stamina));
        let mut palette = self.editor.palette_open.then_some(&mut self.editor.query);
        let mut events = Vec::new();
        let mut panel = self.planet_panel.clone();
        let current_planet = self.planet;
        let screen = self.menus.screen;
        let can_leave = self.flight_run.is_none() && self.menu_test.is_none();
        let menus = &mut self.menus;
        let mut choice = None;
        let kept_debug_window = self.settings.debug_window;
        // Read here, after the menus' pictures have had their say on `visible`.
        let debug_window = if play { kept_debug_window } else { gui.visible };
        let loading = loading_screen_up(&self.loading);
        let progress = loading.then(|| {
            self.loading_progress
                .lock()
                .map(|p| p.clone())
                .unwrap_or_else(|e| e.into_inner().clone())
        });
        let menu_test = &mut self.menu_test;
        let laying_out = Instant::now();
        let mut output = gui.ctx.run_pass(input, |ctx| {
            if let Some(menu_test) = menu_test
                && !menu_test.shots.as_ref().is_some_and(|s| s.shows_game())
            {
                if gui.visible {
                    overlay::show(ctx, &info, &mut controls);
                }
                menu_test.show(ctx);
            } else if screen == Screen::Home {
                choice = Self::draw_menus(menus, ctx, false, kept_debug_window);
            } else if let Some(progress) = &progress {
                loading_screen(ctx, progress, current_planet);
                choice = Self::draw_menus(menus, ctx, can_leave, kept_debug_window);
            } else {
                if play && !debug_window {
                    fps_counter(ctx, info.timings.wall().average());
                }
                if debug_window {
                    overlay::show(ctx, &info, &mut controls);
                    egui::Window::new("Planet")
                        .anchor(egui::Align2::RIGHT_TOP, [-8.0, 8.0])
                        .collapsible(true)
                        .show(ctx, |ui| {
                            ui.label(format!(
                                "now: seed {:#x}, {} km",
                                current_planet.seed,
                                current_planet.radius_km()
                            ));
                            ui.horizontal(|ui| {
                                ui.label("seed");
                                ui.add(
                                    egui::TextEdit::singleline(&mut panel.seed)
                                        .desired_width(110.0),
                                );
                                ui.label(panel.seed_hex());
                            });
                            ui.horizontal(|ui| {
                                ui.label("radius km");
                                ui.add(
                                    egui::TextEdit::singleline(&mut panel.radius_km)
                                        .desired_width(60.0),
                                );
                            });
                            if let Some(error) = &panel.error {
                                ui.colored_label(egui::Color32::LIGHT_RED, error);
                            }
                            if ui
                                .add_enabled(!loading, egui::Button::new("Make this Planet"))
                                .clicked()
                            {
                                panel.requested = true;
                            }
                        });
                }
                if let Some(ghost) = ghost {
                    ghost.paint(ctx, camera);
                }
                events = overlay::hud(
                    ctx,
                    Hud {
                        editing,
                        slots: &slots,
                        selected,
                        status: &status,
                        material,
                        dig,
                        stamina,
                        palette: palette.as_deref_mut(),
                    },
                );
                choice = Self::draw_menus(menus, ctx, false, kept_debug_window);
            }
        });
        let laid_out = laying_out.elapsed();
        // Measured once the Planet is there, as the menus will have it behind them.
        if let Some(measure) = self.menu_test.as_mut().and_then(|m| m.measure.as_mut())
            && !loading
        {
            let tessellating = Instant::now();
            let triangles = gui
                .ctx
                .tessellate(output.shapes.clone(), output.pixels_per_point);
            let tessellate = tessellating.elapsed();
            drop(triangles);
            let timings = renderer.timings();
            let report = measure.record(menu::measure::Frame {
                egui: laid_out.as_secs_f64() * 1e3,
                tessellate: tessellate.as_secs_f64() * 1e3,
                overlay_gpu: timings.pass("overlay").and_then(|p| p.times.last()),
                gpu: timings.total().last(),
                wall: timings.wall().last(),
            });
            if let Some(report) = report {
                let size = window.inner_size();
                eprintln!(
                    "menu-test: window {}x{}, present {:?}\n{report}",
                    size.width,
                    size.height,
                    renderer.present_mode()
                );
                self.finished = true;
            }
        }
        gui.state
            .handle_platform_output(window, std::mem::take(&mut output.platform_output));
        for event in events {
            match event {
                HudEvent::Slot(slot) => self.editor.tool.select(slot),
                HudEvent::Size(steps) => self.editor.tool.resize(steps),
                HudEvent::Material(id) => self.editor.pick_material(id),
            }
        }
        if controls.mode != before.mode {
            renderer.set_mode(controls.mode);
        }
        if controls.debug_view != before.debug_view {
            renderer.set_debug_view(controls.debug_view);
        }
        if controls.stages != before.stages {
            renderer.set_stages(controls.stages);
        }
        let day = self.day.clock_mut();
        if controls.day.hours != before.day.hours {
            day.set_time_of_day(f64::from(controls.day.hours) / f64::from(DayControls::HOURS));
        }
        if controls.day.day_minutes != before.day.day_minutes {
            day.set_day_length_seconds(f64::from(controls.day.day_minutes) * 60.0);
        }
        if controls.day.paused != before.day.paused {
            day.set_paused(controls.day.paused);
        }
        if controls.day.date != before.day.date {
            day.set_date(controls.day.date);
        }
        if controls.bias != before.bias
            && let Err(err) = self.set_bias(controls.bias)
        {
            self.error = Some(err);
        }
        if controls.backend != before.backend
            && let Err(err) = self.set_ray_tracing(controls.backend)
        {
            self.error = Some(err);
        }
        if controls.ground != before.ground {
            self.set_ground(controls.ground);
        }
        if panel.requested {
            panel.requested = false;
            match panel.parse() {
                Ok(planet) => {
                    panel.drawn = seed_from_text(&panel.seed).is_none().then_some(planet.seed);
                    if let Some(note) = seed::hashed_note(&panel.seed) {
                        eprintln!("{note}");
                    }
                    self.start_planet(planet);
                }
                Err(error) => panel.error = Some(error),
            }
        } else if panel.seed != self.planet_panel.seed
            || panel.radius_km != self.planet_panel.radius_km
        {
            panel.error = None;
            if panel.seed != self.planet_panel.seed {
                panel.drawn = None;
            }
        }
        self.planet_panel = panel;
        if let Some(choice) = choice
            && self.choose(choice, self.settings.reduce_motion)
        {
            self.finished = true;
        }
        Some(output)
    }

    /// Captures or releases the mouse for looking around.
    fn grab(&mut self, grab: bool) {
        let Some(window) = &self.window else { return };
        if grab {
            // The cursor leaves the overlay's sight.
            if let Some(gui) = &mut self.gui {
                gui.state
                    .egui_input_mut()
                    .events
                    .push(egui::Event::PointerGone);
            }
            // Not every platform supports locking the cursor; confining it also works for look.
            let result = window
                .set_cursor_grab(CursorGrabMode::Locked)
                .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined));
            self.grabbed = result.is_ok();
        } else {
            let _ = window.set_cursor_grab(CursorGrabMode::None);
            self.grabbed = false;
            self.digging = false;
        }
        window.set_cursor_visible(!self.grabbed);
    }
}

/// What the overlay says of the LOD bands: where level 0 ends, in metres, and the bricks drawn at
/// each level.
fn lod_info(world: &World) -> Option<LodInfo> {
    let bands = world.bands()?;
    Some(LodInfo {
        // Level 0 owns [0, 2 * d0) Voxels.
        switch_m: bands.floor(1) / VOXELS_PER_METRE,
        bricks: (0..RING_LEVELS).map(|l| world.level_bricks(l)).collect(),
    })
}

/// Feeds `input` to `editor`. When it switches Editing off, a Dig being held is let go of, so
/// holding the button through off and on again does not restart it.
fn apply_editor_input(
    editor: &mut Editor,
    input: Input,
    captured: bool,
    digging: &mut bool,
    dig: &mut Dig,
) -> Option<Grab> {
    let was_editing = editor.editing;
    let grab = editor.input(input, captured);
    if was_editing && !editor.editing {
        *digging = false;
        dig.release();
    }
    grab
}

/// Whether an editor action applies to a key event: the keys that size and pick repeat while
/// held, and the rest act once.
fn editor_action_applies(action: Action, repeat: bool) -> bool {
    !repeat || editor::repeats(action)
}

impl App {
    /// Does `action`, which its key has just `pressed` or released (`repeat`: held down and sent
    /// again), unless the overlay has the key. The order is what the keys did when they were
    /// matched one by one: the overlay's toggle, the palette's own keys, moving, then the rest.
    fn key_action(
        &mut self,
        event_loop: &ActiveEventLoop,
        action: Action,
        pressed: bool,
        repeat: bool,
        used_by_overlay: bool,
    ) {
        if action == Action::ToggleOverlay {
            if pressed && !repeat {
                self.toggle_overlay();
            }
        } else if self.menu_test.is_some() {
            // The keys are the test page's.
        } else if self.menus.have_input() {
            // The keys are the menus'. A release still counts, or the camera would keep going.
            if !pressed && action.is_held() {
                self.fly.set(action, false);
            }
        } else if pressed
            && !repeat
            && (action == Action::Palette
                || (action == Action::FreeMouse && self.editor.palette_open))
        {
            // The palette's own keys, which its search box would otherwise take.
            let grab = self.editor_input(Input::Action(action));
            self.apply_grab(grab);
        } else if action.is_held() {
            // A key the overlay is typing with does not move the camera, but its
            // release always counts, or the camera would keep going.
            if !(pressed && used_by_overlay) {
                self.fly.set(action, pressed);
            }
        } else if pressed && !used_by_overlay && !self.editor.palette_open {
            match action {
                Action::FreeMouse if !repeat => {
                    if self.world.is_some() && self.flight_run.is_none() {
                        // Opens the panel, and checkpoints the Save (#62).
                        self.open_panel();
                    } else {
                        self.grab(false);
                        self.request_save_checkpoint();
                    }
                }
                // Switches between walking and the debug noclip camera.
                Action::ToggleNoclip if !repeat => {
                    if let Err(err) = self.toggle_noclip()
                        && self.play_failed(err)
                    {
                        event_loop.exit();
                    }
                }
                // Turns the character's flight on or off (the noclip camera flies by itself).
                Action::ToggleFly if !repeat && self.walking => {
                    self.fly.set_flight(!self.fly.flight());
                }
                // Levels the noclip camera after a roll.
                Action::LevelRoll if !repeat => self.camera.roll = 0.0,
                // Cycles through the debug views.
                Action::CycleDebugView if !repeat => {
                    if let Some(renderer) = &mut self.renderer {
                        renderer.set_debug_view(renderer.debug_view().next());
                    }
                }
                // Switches between primary visibility and the reference path tracer.
                Action::ToggleReference if !repeat => {
                    if let Some(renderer) = &mut self.renderer {
                        renderer.set_mode(match renderer.mode() {
                            Mode::Primary => Mode::Reference,
                            Mode::Reference => Mode::Primary,
                        });
                    }
                }
                // The time of day, by half an hour of the 24.
                Action::TimeBack => {
                    let t = self.day.clock().time_of_day();
                    self.set_time_of_day(t - TIME_STEP);
                }
                Action::TimeForward => {
                    let t = self.day.clock().time_of_day();
                    self.set_time_of_day(t + TIME_STEP);
                }
                // Stops and starts the world clock.
                Action::PauseClock if !repeat => {
                    let clock = self.day.clock_mut();
                    clock.set_paused(!clock.is_paused());
                }
                // The Weather's debug controls: the clouds' stand-in (#335).
                Action::ToggleClouds
                | Action::CycleRegime
                | Action::CoverLess
                | Action::CoverMore
                | Action::CycleWind
                | Action::WeatherTimeBack
                | Action::WeatherTimeForward
                | Action::PauseWeather => {
                    let w = &mut self.weather;
                    match action {
                        Action::ToggleClouds if !repeat => w.toggle_clear(),
                        Action::CycleRegime if !repeat => w.next_regime(),
                        Action::CoverLess => w.nudge_cover(-1),
                        Action::CoverMore => w.nudge_cover(1),
                        Action::CycleWind if !repeat => w.next_wind(),
                        Action::WeatherTimeBack => w.scrub(-1),
                        Action::WeatherTimeForward => w.scrub(1),
                        Action::PauseWeather if !repeat => w.toggle_pause(),
                        _ => return,
                    }
                    eprintln!("{}", self.weather.describe());
                }
                // The clouds' quality cap (#337).
                Action::CycleCloudQuality if !repeat => self.cycle_cloud_quality(),
                // The water's debug controls (#368).
                Action::CycleWaterWind | Action::CycleWaterTier if !repeat => {
                    match action {
                        Action::CycleWaterWind => self.water.next_wind(),
                        _ => self.water.next_tier(),
                    }
                    eprintln!("{}", self.water.describe());
                }
                // The editor's actions; the ones that size and pick may repeat.
                action if editor_action_applies(action, repeat) => {
                    self.editor_input(Input::Action(action));
                }
                _ => {}
            }
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none()
            && let Err(err) = self.init(event_loop)
        {
            self.error = Some(err);
            event_loop.exit();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        // Whether the overlay took this event (a click on it, typing into a field of it).
        let used_by_overlay = self.overlay_event(&event);
        match event {
            WindowEvent::CloseRequested => {
                if self.close_requested() {
                    event_loop.exit();
                }
            }
            WindowEvent::Resized(size) => {
                // The menus' pictures are drawn at sizes of their own.
                let taking = self.menu_test.as_ref().is_some_and(|m| m.shots.is_some());
                if let Some(renderer) = &mut self.renderer
                    && !taking
                {
                    renderer.resize(size.width, size.height);
                }
            }
            // The window may have gone to a monitor with another refresh rate.
            WindowEvent::Moved(_) | WindowEvent::ScaleFactorChanged { .. } => {
                if let Some(window) = self.window.clone() {
                    self.aim_clouds_at_display(&window);
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let pressed = event.state == ElementState::Pressed;
                let action = bindings::Input::of_key(event.physical_key)
                    .and_then(|input| self.bindings.action_for(input));
                if let Some(action) = action {
                    self.key_action(event_loop, action, pressed, event.repeat, used_by_overlay);
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let action = bindings::Input::button(button)
                    .and_then(|input| self.bindings.action_for(input));
                if action == Some(Action::UseTool)
                    && self.menu_test.is_none()
                    && !self.menus.have_input()
                {
                    if state == ElementState::Pressed {
                        // A click on the overlay is not for the camera. The click that captures
                        // the mouse does not dig, and with the palette open there is nothing to
                        // capture it for. A Dig is made when its hold has lasted, and the other
                        // tools at once, while Editing is on; off, a captured click does nothing.
                        if !used_by_overlay && !self.editor.palette_open {
                            if !self.grabbed {
                                self.grab(true);
                            } else if self.editor.editing {
                                if self.editor.tool.mode == EditMode::Dig {
                                    self.digging = true;
                                } else if let Err(err) = self.edit()
                                    && self.play_failed(err)
                                {
                                    event_loop.exit();
                                }
                            }
                        }
                    } else {
                        self.digging = false;
                        self.dig.release();
                    }
                }
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = Mods::from(modifiers.state());
            }
            WindowEvent::MouseWheel { delta, .. }
                if !used_by_overlay && self.menu_test.is_none() && !self.menus.have_input() =>
            {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(position) => position.y as f32 / PIXELS_PER_LINE,
                };
                if let Some(action) = self.bindings.scroll(self.modifiers) {
                    let grab = self.editor_input(Input::Scroll { action, lines });
                    self.apply_grab(grab);
                }
            }
            WindowEvent::Focused(false) => {
                self.grab(false);
                // Key releases that happen while unfocused never arrive.
                self.fly = Fly::default();
            }
            WindowEvent::RedrawRequested => {
                let now = Instant::now();
                let dt = now
                    .duration_since(self.last_frame)
                    .as_secs_f64()
                    .min(MAX_FRAME_TIME);
                self.last_frame = now;
                self.step_menus(dt as f32);
                if self.flying.is_some() {
                    self.fly_the_script(dt);
                } else if self.walking {
                    if let Err(err) = self.walk(dt)
                        && self.play_failed(err)
                    {
                        event_loop.exit();
                    }
                } else {
                    self.fly.update(&mut self.camera, dt);
                    // Until the whole Guard is made the flying camera stays where the part that
                    // is made covers (#220); the walking one cannot get out of it in time.
                    if let Some(world) = &self.world {
                        let held = world.hold_to_guard(self.camera.position);
                        if held != self.camera.position {
                            self.camera.position = held;
                            self.camera.carry_up(held);
                        }
                    }
                }
                let span = self.cpu.start();
                if self.flying.is_none()
                    && let Err(err) = self.dig_step(dt)
                    && self.play_failed(err)
                {
                    event_loop.exit();
                }
                self.cpu.finish(Row::Dig, span, 0.0);
                let span = self.cpu.start();
                if self.flying.is_none() {
                    self.aim();
                }
                self.cpu.finish(Row::Aim, span, 0.0);
                // Before the scene is brought up to date, so that what the overlay changes (the
                // sun, the bias, the mode) is seen by the frame that follows it, not the next.
                // What it says of loading is as of the frame before.
                let span = self.cpu.start();
                // A flythrough with the UI hidden draws none of it.
                let overlay = if self.flying.as_ref().is_some_and(|f| f.hide_ui) {
                    None
                } else {
                    self.run_overlay()
                };
                self.cpu.finish(Row::Egui, span, 0.0);
                let scene_started = Instant::now();
                if self.flying.is_none() {
                    // No World's clock runs on Home.
                    if self.menus.screen == Screen::World {
                        self.step_day(dt);
                    }
                    self.weather.step(dt);
                }
                if let Some(renderer) = &mut self.renderer {
                    if self.flying.is_none() {
                        renderer.set_weather(self.weather.weather());
                    }
                    // The water's wind and tier: the debug keys', or `BHAYANAK_WATER_TIER`'s pin.
                    renderer.set_water_wind(self.water.wind());
                    renderer.pin_water_tier(self.water.tier());
                }
                self.log_cloud_quality();
                let span = self.cpu.start();
                self.hold_still();
                let recentred = self.recentre();
                self.cpu.finish(Row::Recentre, span, 0.0);
                let span = self.cpu.start();
                if let Err(err) = recentred.and_then(|()| self.stream())
                    && self.play_failed(err)
                {
                    event_loop.exit();
                }
                self.cpu.finish(Row::Stream, span, 0.0);
                if self.world.is_some() {
                    self.scene_work.record(scene_started.elapsed());
                }
                if let Some(maker) = &self.gpu_maker {
                    let gpu_ms = self
                        .renderer
                        .as_ref()
                        .and_then(|renderer| renderer.timings().total().average());
                    maker.frame(dt * 1e3, gpu_ms, loading_screen_up(&self.loading));
                }
                let ctx = self.gui.as_ref().map(|gui| gui.ctx.clone());
                // A lost device draws nothing: end with the reason, not a frozen window (#271).
                // One atomic load while it is not lost.
                if let Some(why) = self.renderer.as_ref().and_then(Renderer::device_lost) {
                    self.error = Some(format!("the GPU device was lost: {why}").into());
                    event_loop.exit();
                    return;
                }
                if let Some(renderer) = &mut self.renderer {
                    // The falls' feet near the camera: the mist at each foot, which runs the cloud
                    // pass under a clear sky when one is near (#371).
                    let falls = match &self.world {
                        Some(_) => brick_store::nearest_fall_feet(
                            self.camera.position,
                            &self.mist_falls,
                            &machine::profile(),
                        ),
                        None => Vec::new(),
                    };
                    renderer.set_falls(&falls);
                    renderer.render(&self.camera, overlay.zip(ctx.as_ref()).map(|(o, c)| (c, o)));
                    let drawn = renderer.last_cpu();
                    self.cpu.add(Row::Acquire, drawn.acquire_ms);
                    self.cpu.add(Row::Encode, drawn.encode_ms);
                    self.cpu.add(Row::Present, drawn.present_ms);
                }
                self.update_title();
                if let Some(line) = self.cpu.end_frame(Instant::now()) {
                    eprintln!("{line}");
                }
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _event_loop: &ActiveEventLoop, _id: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta: (dx, dy) } = event
            && self.grabbed
        {
            self.fly.look(&mut self.camera, dx, dy);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.finished {
            event_loop.exit();
        }
        if let Err(err) = self.poll_loading().and_then(|()| self.poll_server())
            && self.play_failed(err)
        {
            event_loop.exit();
        }
        self.sync_save(false);
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }

    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(summary) = self.scene_work.summary() {
            eprintln!("{summary}");
        }
        // The server is stopped and checkpointed, and the Save writer flushed, on the way out
        // (#62). The World is still here so the walking player's feet are what is saved. The
        // renderer is still here for the saved picture (#831), which is on disk before the
        // process ends.
        self.loads.end();
        self.leave_save();
        // One more try for a Save that could not be written, if the game ends on an error.
        self.retry_unsaved();
        if let Some(picture) = self.writing_picture.take() {
            picture.finish();
        }
        self.world = None;
        self.stop_gpu_maker();
        // Drop the renderer (and its surface) before the window it draws to.
        self.gui = None;
        self.renderer = None;
        self.window = None;
    }
}

fn main() -> Result<ExitCode, Box<dyn Error>> {
    // The pool's workers run below the frame thread but not below the loader's (#359).
    // `--profile low-end`, `--threads N` and the rest of the machine's overrides (#264), before
    // anything reads the machine.
    let mut args = machine::take_flags(std::env::args().skip(1).collect())?;
    // `--seed` and `--radius-km` (#397), before any subcommand parses its own arguments.
    let planet_flags = match PlanetFlags::take(&mut args) {
        Ok(flags) => flags,
        Err(message) => {
            eprintln!("{message}");
            return Ok(ExitCode::FAILURE);
        }
    };
    // `--gi-reach` pins Primary's bounce reach for any command (#406). Subcommands also parse it
    // themselves for their own tests and direct use.
    loader::take_region_jobs_flag(&mut args);
    loader::gpu_maker::take_flags(&mut args);
    let (args, gi_reach) = gi_reach::take(args)?;
    render::set_process_gi_reach(gi_reach);
    // A constrained profile holds the whole process to its threads' processors, so that the frame
    // thread, the scene thread, the simulation and the driver's threads share them too.
    let pinning = machine::pin_to_profile();
    // The card the renderers will draw with, for the profile (#646): read on a thread of its own,
    // and waited for where the first budget needs it.
    render::read_card();
    // The start-up line: it waits for the card, so the window's run says it once its loading
    // thread is under way.
    let say_machine = || {
        eprintln!(
            "machine: {}; card: {}; {}; starting LOD bias {}",
            machine::profile().describe(),
            machine::card().map_or("none read".to_string(), machine::Card::describe),
            pinning.describe(),
            default_bias()
        );
    };
    let mut args = args.into_iter();
    let mut flight_run = None;
    let mut flying_planet = None;
    let mut menu_test = None;
    match args.next().as_deref() {
        Some("bench") => {
            say_machine();
            set_tool_planet(planet_flags.resolve_pinned());
            return Ok(bench::main(args));
        }
        Some("lookdev") => {
            say_machine();
            set_tool_planet(planet_flags.resolve_pinned());
            return Ok(bench::lookdev::main(args));
        }
        Some("map-build") => {
            say_machine();
            set_tool_planet(planet_flags.resolve_pinned());
            return Ok(mapbuild::main(args));
        }
        Some("flythrough") => {
            let config = planet_flags.resolve_pinned();
            set_tool_planet(config);
            match showcase::parse(args) {
                Ok(showcase::Command::Offline(run)) => {
                    say_machine();
                    return Ok(showcase::main_offline(&run));
                }
                Ok(showcase::Command::Window(run)) => {
                    flying_planet = Some(config);
                    flight_run = Some(run);
                }
                Err(message) => {
                    eprintln!("{message}");
                    return Ok(ExitCode::FAILURE);
                }
            }
        }
        Some("menu-test") => match menu::MenuTest::parse(args) {
            Ok(test) => {
                menu_test = Some(test);
                let config = planet_flags.resolve_pinned();
                set_tool_planet(config);
                flying_planet = Some(config);
            }
            Err(message) => {
                eprintln!("{message}");
                return Ok(ExitCode::FAILURE);
            }
        },
        _ => {}
    }
    let screen = flow::start_screen(
        flight_run.is_some(),
        menu_test.is_some(),
        planet_flags != PlanetFlags::default(),
    );
    // Home loads nothing: its Planet stands for none until a World is opened.
    let planet = flying_planet.unwrap_or_else(|| match screen {
        Screen::Home => PlanetConfig::pinned(),
        Screen::World => planet_flags.resolve_launch(),
    });
    let event_loop = EventLoop::new()?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = App::new(flight_run, planet, menu_test, screen);
    say_machine();
    event_loop.run_app(&mut app)?;
    app.error.map_or(Ok(ExitCode::SUCCESS), Err)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use brick_store::VoxelCoord;

    use super::*;

    /// The life of `App::loading` and `App::filling_since`: the first load, play while the ground
    /// still fills in, and another load. It does not drive the window's event loop.
    #[test]
    fn the_loading_screen_is_up_while_a_planet_is_waited_for_and_not_while_the_ground_fills_in() {
        let (_sender, receiver) = mpsc::channel::<()>();
        let mut loading = Some(receiver);
        assert!(loading_screen_up(&loading), "the first load");
        // The Planet is handed over; its ground is not all made yet.
        loading = None;
        assert!(!loading_screen_up(&loading), "play");
        let (_sender, receiver) = mpsc::channel::<()>();
        loading = Some(receiver);
        assert!(loading_screen_up(&loading), "loading again");
    }

    /// A load-only driver for time to control (#480): the client's [`load`] on the pinned seed's
    /// full-size map, with the machine's profile (`BHAYANAK_PROFILE`), printing each step and
    /// hashes of what was made, so that two builds can be compared step for step and seen to make
    /// the same. `BHAYANAK_PROFILE=low-end cargo test --release -p client --bin client --
    /// --ignored --nocapture a_full_size_load_reports`
    #[test]
    #[ignore = "reads the full-size world map: a profile, not a test"]
    fn a_full_size_load_reports_its_steps_and_hashes() {
        machine::pin_to_profile();
        let (map, _) = world_map();
        let began = Instant::now();
        let loaded =
            load(map, SPAWN_REACH, None, bench_tier(), Planet::spawn).expect("the Planet loads");
        let took = began.elapsed();
        let bits = |p: [f64; 3]| p.map(f64::to_bits);
        eprintln!(
            "LOAD {:.2} s (ring {:.2}, Guard {:.2}) on {} threads",
            took.as_secs_f64(),
            loaded.ring_took.as_secs_f64(),
            loaded.guard_took.as_secs_f64(),
            machine::threads()
        );
        eprintln!(
            "HASHES spawn {:x?} camera {:x?} store {:016x} water {:016x} server {:016x} scene {:?} guard {:?}",
            bits(loaded.ground),
            bits(loaded.camera.position),
            loaded.store.content_hash(),
            loaded.store.water_hash(),
            loaded.server_store.content_hash(),
            (0..RING_LEVELS)
                .map(|l| loaded.scene.level_bricks(l))
                .collect::<Vec<_>>(),
            loaded.guard_cells
        );
    }

    #[test]
    fn the_seed_and_radius_flags_parse_and_resolve_and_the_launch_draws_both_randomly() {
        let mut args: Vec<String> = [
            "bench",
            "--out",
            "d",
            "--seed=0xB4A7A9AC",
            "--radius-km",
            "200",
        ]
        .map(str::to_string)
        .into();
        let flags = PlanetFlags::take(&mut args).unwrap();
        assert_eq!(args, ["bench", "--out", "d"]);
        assert_eq!(flags.seed, Some(0xB4A7_A9AC));
        assert_eq!(flags.radius_km, Some(200));
        assert_eq!(
            flags.resolve_pinned(),
            PlanetConfig {
                seed: 0xB4A7_A9AC,
                radius: planet_gen::world_map::scaling::radius_voxels(200)
            }
        );
        // A seed alone draws its radius from the seed (the pinned seed draws 100 km); a radius
        // alone keeps a tool's pinned seed.
        let mut args = vec!["--seed".to_string(), "7".to_string()];
        let flags = PlanetFlags::take(&mut args).unwrap();
        assert!(args.is_empty());
        let c = flags.resolve_pinned();
        assert_eq!(c.seed, 7);
        assert_eq!(c.radius_km(), planet_gen::world_map::radius_km_from_seed(7));
        let mut args = vec!["--radius-km".to_string(), "50".to_string()];
        let flags = PlanetFlags::take(&mut args).unwrap();
        let c = flags.resolve_pinned();
        assert_eq!(c.seed, SEED);
        assert_eq!(c.radius_km(), 50);
        // A launch with neither draws a random seed (not the pinned one) and its radius; each
        // flag alone works, and the radius alone draws a random seed.
        let launch = PlanetFlags::default().resolve_launch();
        assert!((50..=200).contains(&launch.radius_km()));
        assert_eq!(
            launch.radius_km(),
            planet_gen::world_map::radius_km_from_seed(launch.seed)
        );
        let only_seed = PlanetFlags {
            seed: Some(7),
            radius_km: None,
        }
        .resolve_launch();
        assert_eq!(only_seed.seed, 7);
        assert_eq!(
            only_seed.radius_km(),
            planet_gen::world_map::radius_km_from_seed(7)
        );
        let only_radius = PlanetFlags {
            seed: None,
            radius_km: Some(50),
        }
        .resolve_launch();
        assert_eq!(only_radius.radius_km(), 50);
        assert!(
            (50..=200).contains(&planet_gen::world_map::radius_km_from_seed(
                only_radius.seed
            ))
        );
        // Bad values are errors.
        for bad in [
            vec!["--radius-km", "24"],
            vec!["--radius-km", "201"],
            vec!["--radius-km", "abc"],
            vec!["--seed"],
            vec!["--seed", ""],
            vec!["--seed="],
            vec!["--seed", "  "],
            vec!["--seed", "--radius-km", "40"],
        ] {
            let mut args: Vec<String> = bad.iter().map(|s| s.to_string()).collect();
            assert!(PlanetFlags::take(&mut args).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_radius_can_be_set_down_to_25_km_and_a_40_km_planet_is_not_the_test_fixture() {
        use planet_gen::world_map::{Scaling, TEST_RADIUS};
        for km in [25, 30, 40, 49, 50] {
            let mut args = vec!["--radius-km".to_string(), km.to_string()];
            let flags = PlanetFlags::take(&mut args).unwrap();
            let planet = flags.resolve_pinned();
            assert_eq!(planet.radius_km(), km);
            assert_ne!(planet.radius, TEST_RADIUS, "{km} km");
            assert!(!Scaling::of(planet.radius).fixture, "{km} km");
            let mut panel = PlanetPanel::of(PlanetConfig::pinned());
            panel.radius_km = km.to_string();
            assert_eq!(panel.parse().unwrap().radius, planet.radius);
        }
        let mut panel = PlanetPanel::of(PlanetConfig::pinned());
        panel.radius_km = "24".to_string();
        assert_eq!(
            panel.parse().unwrap_err(),
            "the radius must be 25 to 200 km"
        );
    }

    #[test]
    fn the_panel_and_the_seed_flag_read_any_text_the_same() {
        for text in [
            "7",
            "0xB4A7A9AC",
            "Dragon",
            "éclair au café",
            "-5",
            "99999999999999999999",
            "0xzz",
        ] {
            let mut args = vec![format!("--seed={text}")];
            let flag = PlanetFlags::take(&mut args).unwrap().seed.unwrap();
            let mut panel = PlanetPanel::of(PlanetConfig::pinned());
            panel.seed = text.to_string();
            assert_eq!(panel.parse().unwrap().seed, flag, "{text:?}");
            // The panel keeps the text as typed and shows the hex beside it.
            assert_eq!(panel.seed, text);
            assert_eq!(panel.seed_hex(), format!("{flag:#x}"));
        }
        // An empty field draws a random seed, as a launch without one does.
        let mut panel = PlanetPanel::of(PlanetConfig::pinned());
        panel.seed = "  ".to_string();
        assert_eq!(panel.seed_hex(), "random");
        assert_ne!(panel.parse().unwrap().seed, panel.parse().unwrap().seed);
    }

    #[test]
    fn a_pin_is_one_of_four_words_and_the_machine_is_asked_only_when_it_decides() {
        use render::WaterTier as Tier;
        for (text, pin) in [
            ("machine", WaterPin::Machine),
            ("floor", WaterPin::Floor),
            ("ceiling", WaterPin::Ceiling),
            ("none", WaterPin::None),
        ] {
            assert_eq!(WaterPin::parse(text), Some(pin), "{text}");
        }
        for typo in ["celing", "Floor", "", "2", "off"] {
            assert_eq!(WaterPin::parse(typo), None, "{typo:?}");
        }
        let never = || -> Tier { panic!("the machine was asked") };
        assert_eq!(WaterPin::Floor.tier(never), Some(Tier::FLOOR));
        assert_eq!(WaterPin::Ceiling.tier(never), Some(Tier::CEILING));
        assert_eq!(WaterPin::None.tier(never), None);
        assert_eq!(
            WaterPin::Machine.tier(|| Tier::CEILING),
            Some(Tier::CEILING)
        );
        assert_eq!(reach_metres(None), 0.0);
        assert_eq!(reach_metres(Some(Tier::CEILING)), 8.0);
    }

    /// The tier of the machine, with the adapter's ray queries as the renderer says: the floor on
    /// the low end and on an adapter without them, so the water and the clouds agree.
    #[test]
    fn the_machines_tier_follows_the_renderers_adapter_as_the_clouds_do() {
        let big = machine::Profile {
            threads: 16,
            memory: 32 * machine::GIB,
            video_memory: None,
            ray_queries: true,
        };
        for (profile, adapter) in [
            (big, true),
            (big, false),
            (machine::Profile::LOW_END, true),
            (machine::Profile::LOW_END, false),
        ] {
            assert_eq!(
                render::WaterTier::for_machine(&profile, adapter).depth_m
                    == render::WaterTier::FLOOR.depth_m,
                render::CloudTier::for_machine(&profile, adapter) == render::CloudTier::FLOOR,
                "{profile:?} {adapter}"
            );
        }
    }

    fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
        (0..3).map(|i| a[i] * b[i]).sum()
    }

    #[test]
    fn the_bias_has_a_floor_at_the_default_and_a_ceiling_and_grows_as_memory_shrinks() {
        let gib = machine::GIB;
        // Memory to spare, up to the 4090 PC's (18.7 GiB to use): the default, never finer (that
        // is #230's). 9 GiB is the least that holds the corrected fit's default budget.
        for memory in [
            9 * gib,
            10 * gib,
            11 * gib,
            16 * gib,
            18 * gib + 700 * machine::MIB,
            64 * gib,
            u64::MAX,
        ] {
            assert_eq!(bias_for(memory), DEFAULT_BIAS, "{memory} bytes");
        }
        // The low-end reference (8 GB, 5 GiB free): coarser, and its estimated peak is at most 90%
        // of its memory (fitted to the 4090's low-end point 5455 MiB at 1.5, and to bias 1.0 at
        // 9 GiB free so a median 16 GB PC does not start coarser).
        let low = bias_for(machine::Profile::LOW_END.memory);
        assert_eq!(low, 1.95);
        // Every bias holds the estimate under the share of the memory it may use, from the 5 GiB
        // low-end reference up; starts coarser the less there is.
        for memory in (5..=10).map(|g| g * gib) {
            let peak =
                MEMORY_FIXED as f64 + MEMORY_SCALED as f64 / f64::from(bias_for(memory)).powi(2);
            assert!(
                peak <= memory as f64 * MEMORY_USED_AT_MOST,
                "{memory}: {peak}"
            );
        }
        // The 4 GiB machine is at the coarsening ceiling, under its memory even if over 90% of it.
        let four =
            MEMORY_FIXED as f64 + MEMORY_SCALED as f64 / f64::from(bias_for(4 * gib)).powi(2);
        assert!(four <= (4 * gib) as f64, "{four}");
        // The fit reproduces the measured low-end point (#380) and keeps the 9 GiB median at 1.0.
        let at = |bias: f64| {
            (MEMORY_FIXED as f64 + MEMORY_SCALED as f64 / (bias * bias)) / machine::MIB as f64
        };
        assert!((5450.0..5465.0).contains(&at(1.5)), "{}", at(1.5));
        assert!(at(1.0) <= 9.0 * gib as f64 * MEMORY_USED_AT_MOST / machine::MIB as f64);
        assert_eq!(bias_for(9 * gib), DEFAULT_BIAS);
        assert_eq!(bias_for(10 * gib), DEFAULT_BIAS);
        // The low end's estimated peak is under the 4.5 GiB goal.
        assert!(at(f64::from(low)) <= 4608.0, "{}", at(f64::from(low)));
        // Less and less memory is coarser and coarser, to a ceiling, and nothing makes it fail.
        let mut last = low;
        for memory in [4 * gib, 3 * gib, 2 * gib, gib, 0] {
            let bias = bias_for(memory);
            assert!(
                bias >= last && bias <= MOST_BIAS,
                "{memory}: {bias} after {last}"
            );
            last = bias;
        }
        assert_eq!(bias_for(0), bias_for(gib));
    }

    /// #494: what the full-size Planet's fill and walk held, at the low end's band and at the full
    /// one, has its room from the start. The figures are the full-size test's peaks; the
    /// reservation of #167 was as little as a third of them, which only that test (a quarter of an
    /// hour and more) showed.
    #[test]
    fn the_tables_are_made_roomy_for_the_full_size_planet_at_both_bands() {
        let low = f64::from(bias_for(machine::Profile::LOW_END.memory));
        for (bias, levels, resident, nodes, waiting) in [
            (
                low,
                [271_922, 550_503, 380_151],
                1_528_506,
                4_462_974,
                641_299,
            ),
            (
                f64::from(DEFAULT_BIAS),
                [2_194_752, 1_567_708, 816_761],
                6_511_608,
                20_226_529,
                2_715_901,
            ),
        ] {
            let room = room_for(Bands::standard(bias));
            for (level, held) in (6..).zip(levels) {
                assert!(room.held[level] >= held, "bias {bias}, level {level}");
            }
            assert!(room.resident >= resident, "bias {bias}: {}", room.resident);
            assert!(room.nodes >= nodes, "bias {bias}: {}", room.nodes);
            assert!(room.waiting >= waiting, "bias {bias}: {}", room.waiting);
            assert!(room.water[..=GUARD_FIRST].iter().all(|&n| n >= 3_626));
        }
    }

    #[test]
    fn only_a_strong_machine_with_the_memory_draws_farther() {
        let gib = machine::GIB;
        let strong = machine::Profile {
            threads: 32,
            memory: 24 * gib,
            video_memory: Some(24 * gib),
            ray_queries: true,
        };
        let reach = Levers::for_profile(&strong).detail_reach;
        assert_eq!(fine_bias(strong.memory, reach), 0.8);
        // Without the memory for the finer bands, the default; a small machine, as before.
        assert_eq!(fine_bias(11 * gib, reach), DEFAULT_BIAS);
        let low = machine::Profile::LOW_END;
        let none = Levers::for_profile(&low).detail_reach;
        assert_eq!(fine_bias(low.memory, none), bias_for(low.memory));
    }

    #[test]
    fn the_store_budget_holds_the_low_end_store_at_its_bias() {
        // The low end keeps 20.5 per d0² (19.8 before #417) (no floor cut): its #395 measurement was 8.53 M bricks
        // at bias 1.5, which scales by d0² to about 5.05 M at the starting bias 1.95; the limit
        // (budget × 1.1) is ~6.06 M, so the bias alone is what brings the low end under the floor.
        let low = f64::from(bias_for(machine::Profile::LOW_END.memory));
        let bands = Bands::standard(low);
        let budget = budget_for(bands);
        let scaled_measured = 8_530_000.0 * (1.5 / low).powi(2);
        assert!(
            (budget.limit() as f64) > scaled_measured,
            "limit {} vs measured {}",
            budget.limit(),
            scaled_measured
        );
        assert_eq!(
            budget.bricks,
            (STREAMED_PER_D0_SQUARED * bands.d0() * bands.d0()) as usize
        );
        // The default profile's budget is unchanged: the same 20.5 per d0² (19.8 before #417).
        let default = Bands::standard(f64::from(DEFAULT_BIAS));
        assert_eq!(
            budget_for(default).bricks,
            (STREAMED_PER_D0_SQUARED * default.d0() * default.d0()) as usize
        );
    }

    #[test]
    fn the_client_spawns_above_the_ground_pitched_down_with_a_level_horizon() {
        for ground in [
            [0.0, 0.0, 160_300.0],
            [-93_000.0, 90_000.0, 94_000.0],
            [160_400.0, 0.0, 0.0],
        ] {
            let up = ground.map(|c| c / dot(ground, ground).sqrt());
            let (facing, _) = planet_gen::planet::tangents(up);
            let camera = spawn_camera(ground, facing);
            let length = dot(ground, ground).sqrt();
            let radial = ground.map(|c| c / length);
            // Four metres up.
            let height = dot(camera.position, radial) - length;
            assert!((height - SPAWN_HEIGHT).abs() < 1e-6, "{height}");
            // Level: no roll relative to the Planet's horizon.
            assert!(dot(camera.right(), radial).abs() < 1e-9);
            // Pitched down, short of the 89 degree clamp.
            let pitch = dot(camera.forward(), radial).asin().to_degrees();
            assert!((pitch - SPAWN_PITCH).abs() < 1e-6, "{pitch}");
        }
    }

    #[test]
    fn the_client_faces_the_spawns_view() {
        let planet = Planet::new(WorldMap::for_tests(SEED));
        let ground = planet.spawn();
        let facing = planet.spawn_facing();
        assert!(planet.spawn_info().has_range_in_sight());
        let up = ground.map(|c| c / dot(ground, ground).sqrt());
        let camera = spawn_camera(ground, facing);
        let forward = camera.forward();
        let along = dot(forward, up);
        let flat: [f64; 3] = std::array::from_fn(|a| forward[a] - up[a] * along);
        let flat = flat.map(|c| c / dot(flat, flat).sqrt());
        assert!(
            dot(flat, facing) > 1.0 - 1e-9,
            "{flat:?} against {facing:?}"
        );
    }

    #[test]
    fn the_character_is_set_down_just_above_the_ground_and_lands_under_the_camera_near_the_spawn() {
        let ground = [-93_000.0, 90_000.0, 94_000.0];
        let length = dot(ground, ground).sqrt();
        let up = ground.map(|c| c / length);
        let drop = drop_point(ground);
        assert!((dot(drop, up) - length - DROP_HEIGHT).abs() < 1e-6);
        // Out of noclip over the spawn, it lands under the camera; far from it, it goes back to
        // the spawn.
        let over = drop.map(|c| c + 1.0);
        assert_eq!(landing(over, None, ground), over);
        let far = std::array::from_fn(|a| drop[a] + up[a] * 5.0 + [1.0, 0.0, 0.0][a] * 1e4);
        assert_eq!(landing(far, None, ground), drop);
        assert_eq!(landing([f64::NAN; 3], None, ground), drop);
    }

    #[test]
    fn the_stamina_bar_shows_only_while_climbing() {
        use net::MoveMode::*;
        assert_eq!(stamina_bar(Climb, 0.25), Some(0.25));
        assert_eq!(stamina_bar(Climb, 0.0), Some(0.0));
        for mode in [Walk, Swim, Fly] {
            assert_eq!(stamina_bar(mode, 0.25), None, "{mode:?}");
        }
    }

    #[test]
    fn switching_editing_off_cancels_a_held_dig_and_holding_the_button_does_not_restart_it() {
        let mut editor = Editor::default();
        let (mut digging, mut dig) = (false, Dig::default());
        let b = Input::Action(Action::ToggleEditing);
        let op = net::EditOp::dig_sphere(VoxelCoord([0, 0, 0]), 10);
        let aim = Some((op, 1.0));
        // B turns Editing on, and a held button starts a Dig.
        assert_eq!(
            apply_editor_input(&mut editor, b, false, &mut digging, &mut dig),
            None
        );
        assert!(editor.editing);
        digging = true;
        assert!(!dig.hold(0.5, aim));
        assert_eq!(dig.progress(1.0), Some(0.5));
        // B off while the button is held lets go of the hold and of the Dig's progress.
        apply_editor_input(&mut editor, b, false, &mut digging, &mut dig);
        assert!(!editor.editing);
        assert!(!digging);
        assert_eq!(dig.progress(1.0), None);
        // B on with the button still held does not restart the Dig: the frame sees no hold, and
        // a full second aimed at the same Edit does not make it.
        apply_editor_input(&mut editor, b, false, &mut digging, &mut dig);
        assert!(editor.editing);
        assert!(!digging);
        let frame_aim = if digging { aim } else { None };
        assert!(!dig.hold(1.0, frame_aim));
        // A new press starts it again.
        digging = true;
        let frame_aim = if digging { aim } else { None };
        assert!(!dig.hold(0.5, frame_aim));
        assert_eq!(dig.progress(1.0), Some(0.5));
    }

    #[test]
    fn a_held_b_toggles_editing_once() {
        let mut editor = Editor::default();
        let (mut digging, mut dig) = (false, Dig::default());
        // The press, then the repeats while B stays held.
        for repeat in [false, true, true] {
            if editor_action_applies(Action::ToggleEditing, repeat) {
                apply_editor_input(
                    &mut editor,
                    Input::Action(Action::ToggleEditing),
                    false,
                    &mut digging,
                    &mut dig,
                );
            }
        }
        assert!(editor.editing, "only the press toggles");
    }

    #[test]
    fn out_of_noclip_the_character_lands_under_the_camera_near_its_leash_and_at_its_centre_otherwise()
     {
        // A kilometre from the spawn, where it walked to.
        let ground = [-93_000.0, 90_000.0, 94_000.0];
        let leash = Leash {
            centre: [-92_000.0, 90_500.0, 94_200.0],
            radius: 48.0,
        };
        let over = leash.centre.map(|c| c + 30.0);
        assert_eq!(landing(over, Some(leash), ground), over);
        let past = leash.centre.map(|c| c + 600.0);
        assert_eq!(landing(past, Some(leash), ground), leash.centre);
        assert_eq!(landing([f64::NAN; 3], Some(leash), ground), leash.centre);
        // Not the spawn, which is far from it.
        assert_ne!(landing(past, Some(leash), ground), drop_point(ground));
    }

    #[test]
    fn the_client_generates_a_planet_it_stands_on_land_in_with_the_ground_around_it() {
        // Ring packing is the renderer's and is tested there; one level is the ground alone.
        let loaded = generate_ground(
            WorldMap::for_tests(SEED),
            100,
            1,
            None,
            bench_tier(),
            Planet::spawn,
        );
        let [x, y, z] = loaded.camera.position;
        let up = loaded.camera.horizon_up;
        let feet = |down: f64| {
            VoxelCoord(
                [x - up[0] * down, y - up[1] * down, z - up[2] * down].map(|c| c.round() as i32),
            )
        };
        // Standing in air, over ground that is not water.
        assert_eq!(loaded.store.voxel_at(0, feet(0.0)), None);
        let below = loaded.store.voxel_at(0, feet(SPAWN_HEIGHT + 3.0));
        assert!(
            below.is_some_and(|m| m != planet_gen::planet::WATER),
            "{below:?}"
        );
        // The server holds the same ground.
        assert_eq!(
            loaded.server_store.content_hash(),
            loaded.store.content_hash()
        );
    }

    #[test]
    fn the_server_holds_the_ground_without_a_pyramid_so_an_edit_there_remakes_no_coarse_brick() {
        let loaded = generate_ground(
            WorldMap::for_tests(SEED),
            100,
            3,
            None,
            bench_tier(),
            Planet::spawn,
        );
        assert_eq!(loaded.store.level_count(), 3);
        assert_eq!(loaded.server_store.level_count(), 1);
        assert_eq!(
            loaded.server_store.content_hash(),
            loaded.store.content_hash()
        );
    }

    #[test]
    fn the_ground_is_reachable_from_the_spawn() {
        // The full-size Planet reaches far beyond the test Planet's radius, so the sphere the
        // client clips rays to must be the full-size Planet's. With the test Planet's, every ray
        // from the spawn misses and there is only sky.
        let loaded = generate_ground(
            WorldMap::for_tests(SEED),
            100,
            1,
            None,
            bench_tier(),
            Planet::spawn,
        );
        let (cell, origin) = render::camera::split(loaded.camera.position);
        let ray = render::reference::Ray {
            cell,
            origin,
            // Straight down at the ground under the spawn.
            dir: loaded.camera.horizon_up.map(|c| -c as f32),
        };
        let scene = planet_scene(
            &loaded.store,
            loaded.camera.position,
            Bands::standard(1.0),
            loaded.planet.max_radius(),
        )
        .expect("a patch of the Planet fits the rings");
        assert!(
            render::reference::trace(&scene, &ray).is_some(),
            "the ground under the spawn is inside the sphere rays are clipped to"
        );
        let clipped = planet_scene(
            &loaded.store,
            loaded.camera.position,
            Bands::standard(1.0),
            planet_gen::MAX_RADIUS,
        )
        .expect("a patch of the Planet fits the rings");
        assert!(
            render::reference::trace(&clipped, &ray).is_none(),
            "the test Planet's radius is far inside the spawn, so it clips the ground away"
        );
    }

    #[test]
    fn a_copy_that_wrote_the_whole_scene_made_the_buffers_again() {
        assert!(is_rebuild(4096, 4096));
        assert!(is_rebuild(8192, 4096));
        assert!(!is_rebuild(4095, 4096));
        assert!(!is_rebuild(0, 0));
    }

    /// What each size of card gets of every budget that takes the video memory, and what it got
    /// while the memory was not known (#646). `cargo test -p client --bin client --
    /// --nocapture what_each_card_gets` prints it.
    #[test]
    fn what_each_card_gets_now_and_before() {
        // A high-end PC but for the card, which reports a little under its size.
        let pc = machine::Profile {
            threads: 16,
            memory: 24 * machine::GIB,
            video_memory: None,
            ray_queries: true,
        };
        let card = |mib: u64| machine::Card {
            name: "a card".to_string(),
            kind: machine::CardKind::Discrete,
            heaps: vec![machine::Heap {
                bytes: mib * machine::MIB,
                device_local: true,
            }],
        };
        let row = |name: &str, profile: machine::Profile| {
            let levers = Levers::for_profile(&profile);
            let clouds = [(1920, 1080), (2560, 1440), (3840, 2160)].map(|size| {
                match render::CloudTier::for_machine_at(&profile, true, size).march_block() {
                    1 => "full",
                    2 => "half",
                    _ => "quarter",
                }
            });
            println!(
                "| {name} | {} | {} | {} | {} | {} | {} | {} | {:.2} | {:.2} | {:.3} | {} | {:.2} |",
                profile.scene_budget() / machine::MIB,
                render::march_image_budget(&profile) / machine::MIB,
                clouds.join(" / "),
                if render::SpecularTier::for_machine(&profile, true).mirror_rays {
                    "yes"
                } else {
                    "no"
                },
                levers.mass_from,
                levers.carve_up_to * 5.0,
                levers.plant_levels,
                levers.cover_density,
                levers.kelp_share,
                levers.far_forest,
                levers.detail_reach,
                fine_bias(profile.memory, levers.detail_reach),
            );
            levers
        };
        println!(
            "| card | scene MiB | cloud MiB | clouds 1080p / 1440p / 4K | mirror rays | crowns one mass \
             from level | leaf holes to cm | tree levels | small plants | kelp | far forest | reach | \
             start bias |"
        );
        println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|");
        assert_eq!(row("before (not known)", pc), Levers::FULL);
        for (gib, mib) in [
            (4, 4044),
            (6, 6009),
            (8, 8188),
            (12, 12_282),
            (16, 16_311),
            (24, 24_564),
        ] {
            let card = card(mib);
            assert_eq!(card.video_memory(), Some(gib * machine::GIB));
            let profile = pc.limited_to(machine::Profile {
                video_memory: card.video_memory(),
                ..pc
            });
            let levers = row(&format!("{gib} GiB"), profile);
            // Both ends of the levers, as the table in the pull request says.
            match gib {
                4 => assert_eq!(levers.plant_levels, planet_gen::planet::PLANT_LEVELS_FLOOR),
                16 | 24 => assert!(levers.detail_reach > 1.0),
                _ => assert_eq!(levers, Levers::FULL),
            }
            // The low end's own run is as it was, whatever card the PC has.
            assert_eq!(
                machine::Profile::LOW_END.limited_to(profile),
                machine::Profile::LOW_END
            );
        }
    }

    fn save_test_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "bhayanak-client-save-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn save_test_player() -> sim::persist::PlayerRecord {
        sim::persist::PlayerRecord {
            body: net::BodyId::HOME,
            position: [1000.0, 0.0, 0.0],
            yaw: 0.5,
            pitch: -0.25,
            roll: 0.125,
            fly: true,
            tool: net::EditMode::Place,
            shape: net::Shape::Cylinder,
            radius: 7,
            alignment: net::Alignment::World,
            material: brick_store::Material(7),
            camera_mode: sim::persist::CameraMode::Walking,
        }
    }

    fn save_test_bodies() -> Vec<save::BodyRecord> {
        vec![save::BodyRecord {
            body: net::BodyId::HOME,
            kind: "planet".to_string(),
            numbers: String::new(),
            radius: 1000,
            map_size: 4096,
        }]
    }

    fn save_test_stone() -> BrickStore {
        let mut store = BrickStore::new();
        for x in -3..=2 {
            for y in -3..=2 {
                for z in -3..=2 {
                    store.insert(
                        brick_store::BrickCoord([x, y, z]),
                        brick_store::Brick::solid(brick_store::Material(7)),
                    );
                }
            }
        }
        store
    }

    #[test]
    fn the_game_opens_the_same_save_and_restores_the_place_clock_and_tool() {
        let root = save_test_dir("launch");
        let launch = SaveLaunch {
            which: Which::Planet,
            data_root: Some(root.clone()),
            settings: "settings".to_string(),
        };
        let planet = PlanetConfig::from_km(SEED, 25);
        let (save, loaded) = open_save_launch(&launch, planet, 256).unwrap();
        assert!(loaded.is_none(), "the first launch creates a Save");
        let player = save_test_player();
        save.set_player(0, player).unwrap();
        let clock = WorldClock::new(0.25, 1800.0).on_day(4);
        save.set_clock(
            net::BodyId::HOME,
            clock.absolute_seconds(),
            clock.day_length_seconds(),
        )
        .unwrap();
        let db = save.database().to_path_buf();
        let mut save = save;
        save.finish().unwrap();

        // A second launch finds the same Save by seed and radius, in the folder named by its
        // fixed Save id, and restores the place, clock and tool.
        let (mut reopened, loaded) = open_save_launch(&launch, planet, 256).unwrap();
        let loaded = loaded.expect("the second launch opens the existing Save");
        assert_eq!(
            loaded.meta.save_id,
            db.parent().unwrap().file_name().unwrap().to_string_lossy(),
            "the Save folder is named by its fixed Save id"
        );
        assert_eq!(
            db.parent().unwrap().parent().unwrap(),
            save::saves_root(&root).as_path()
        );
        assert_eq!(loaded.players, vec![(0u8, player)]);
        let restored = loaded.restored();
        let record = restored.player.unwrap();
        let mut camera = spawn_camera([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let feet = restore_player_record(&record, &mut camera);
        assert_eq!(feet, player.position, "the player's place is restored");
        let eye_height = sim::Movement::default().eye_height;
        assert!((camera.position[0] - (player.position[0] + eye_height)).abs() < 1e-9);
        assert_eq!(
            (camera.yaw, camera.pitch, camera.roll),
            (player.yaw, player.pitch, player.roll)
        );
        let stored_clock = restored.clock.unwrap();
        let back = WorldClock::from_absolute_seconds(stored_clock.seconds, stored_clock.day_length);
        assert_eq!(back.day(), clock.day());
        assert!((back.time_of_day() - clock.time_of_day()).abs() < 1e-12);
        reopened.finish().unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_client_applies_a_saves_bricks_and_journal_to_both_stores() {
        let root = save_test_dir("apply");
        let dir = root.join("save");
        let meta = save::Meta::new("test", "Test Save", SEED, "settings");
        let save = save::create(&dir, &meta, &save_test_bodies()).unwrap();
        let mut server = sim::Server::new(save_test_stone(), [0.0; 3])
            .without_dig_timing()
            .with_save(save.sender());
        let (client, end) = net::loopback();
        client
            .send(net::ClientMessage::Spawn {
                spawn: 1,
                position: [0.0; 3],
            })
            .unwrap();
        server.tick(std::slice::from_ref(&end));
        client
            .send(net::ClientMessage::Edit {
                client_seq: 0,
                op: net::EditOp::dig_sphere(brick_store::VoxelCoord([3, 3, 3]), 2),
            })
            .unwrap();
        server.tick(std::slice::from_ref(&end));
        server.request_checkpoint();
        while server.checkpoint_pending() {
            server.tick(std::slice::from_ref(&end));
        }
        client
            .send(net::ClientMessage::Edit {
                client_seq: 1,
                op: net::EditOp::dig_sphere(brick_store::VoxelCoord([1, 1, 1]), 1),
            })
            .unwrap();
        server.tick(std::slice::from_ref(&end));
        let expected = server.store().content_hash();
        let mut save = save;
        save.flush().unwrap();
        save.finish().unwrap();
        drop(server);

        let opened = save::open(&dir).unwrap();
        assert!(
            !opened.loaded.bricks.is_empty(),
            "the checkpoint is in the Save"
        );
        assert_eq!(
            opened.loaded.journal.len(),
            1,
            "the later Edit is only in the Journal"
        );
        let mut client_store = save_test_stone();
        let mut server_store = save_test_stone();
        let (diverged, seq) =
            apply_saved_to_stores(&mut client_store, &mut server_store, &opened.loaded);
        assert_eq!(
            seq, 2,
            "the server continues numbering Edits after the Save"
        );
        assert!(!diverged.is_empty());
        assert_eq!(client_store.content_hash(), expected);
        assert_eq!(server_store.content_hash(), expected);
        drop(opened.save);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn flythroughs_and_missing_data_folders_get_no_save_launch() {
        let root = save_test_dir("launch-wiring");
        assert!(save_launch_for(true, Some(root.clone()), "s").is_none());
        assert!(save_launch_for(false, None, "s").is_none());
        let launch = save_launch_for(false, Some(root.clone()), "s").expect("the game gets a Save");
        assert_eq!(launch.data_root, Some(root.clone()));
        assert_eq!(launch.settings, "s");
        let _ = std::fs::remove_dir_all(&root);
    }
}
