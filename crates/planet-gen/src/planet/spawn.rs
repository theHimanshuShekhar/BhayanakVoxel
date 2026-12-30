//! The Spawn (#262, `docs/terrain.md` "The Spawn"): the one place on a Planet where every
//! character starts, chosen from the seed and the world map.
//!
//! It is valley or plains land in a meadow, a temperate forest or a lush valley, 20 to 300 m above
//! the sea, with a range of 2 km or more in sight within about 30 km. Every Spawn is safe: the land
//! across the 20 m spawn ring varies by at most 40 m, no river, lake or sea is in the ring, no Cave
//! is within the ring or two bricks below it, no added Formation is allowed overhead, and it is at
//! least 30 km from an active volcano (none until #299). The Formation and volcano rules hold
//! trivially until group B; the tests of the allowance and the volcano field are here so that #297
//! and #299 only have to supply the fields.
//!
//! A few hundred seeded tries are evaluated with `machine::par_map` in try order. The tries that
//! pass the safety rules are scored: a range in sight, a river or lake within a few km, and a
//! Landmark in view (none until #303). The best is taken, the earliest try on a tie. A range in
//! sight is a line-of-sight test over the world map's texels, from an eye 1.6 m over the Spawn to
//! the highest visible range texel 2 km or more above the sea within 30 km. The Spawn faces the
//! best view.
//!
//! If no try passes every rule, the rules relax in this order, and the Spawn says which step it
//! came from:
//! 0. every rule;
//! 1. drop the view (a range in sight), keeping the Biome, the height band and safety;
//! 2. drop the Biome and Landform family, keeping the height band and safety;
//! 3. drop the height band, keeping safety on any land;
//! 4. to 8. drop the safety rules one at a time over the same tries on land, the least important
//!    first ([`SafetyRule`]): Formations overhead, then the volcano's clearance, the gentle ring,
//!    the Caves and last the water. Once the gentle ring is given up, the try whose ring varies
//!    least is taken;
//! 9. if no try is on land at all, the "land that varies least" over the world map's lattice, and
//!    10, if there is no land at all, the highest ground.
//!
//! The search runs in the world map's build, on its threads, and is kept in the world map and its
//! cache file. It is a pure function of the seed and the world map (ADR 0003): the tries run in try
//! order and ties are broken by try index, so the result is the same at any thread count.

use std::fmt;

use brick_store::VOXELS_PER_METRE;

use crate::biomes::BiomeId;
use crate::world_map::{Family, NO_LAKE, SEA_LEVEL, WarpCache, WorldMap, voxels};
use crate::{distance, hash};

use super::Planet;

/// The Biomes (by name in `biomes.toml`) that the Spawn's first choice is in: temperate country.
pub const SPAWN_BIOMES: [&str; 3] = ["Meadow", "Temperate forest", "Lush valley"];

/// The spawn ring, in Voxels: 20 m, the ring the client generates before the player has control
/// (#168). The safety rules are of this ring.
pub const SPAWN_REACH: i32 = (20.0 * VOXELS_PER_METRE) as i32;

/// How many seeded tries the search makes. A fixed count, not one per thread or per machine.
const SPAWN_TRIES: u64 = 512;

/// The piece size of the tries handed to `machine::par_map`: fixed, so the work is cut the same
/// way at any thread count.
const TRY_PIECE: usize = 8;

/// Heights above sea level, in the world map's elevation units, a Spawn's texel may be at: 20 to
/// 300 m.
const SPAWN_ELEVATIONS: std::ops::RangeInclusive<i16> =
    (crate::world_map::units(20.0) as i16)..=(crate::world_map::units(300.0) as i16);

/// Most the ground may rise or fall across the spawn ring, in Voxels: 40 m.
const GENTLE: f64 = voxels(40.0) as f64;

/// The revision of the search's rules, raised when they change with no constant changing, so a
/// cached map searches again. 2: the Formation rule reads its whole box, and the safety rules
/// are dropped one at a time (#550).
const SPAWN_RULES: u64 = 2;

/// Salt of the Spawn's tries, so that they are not the world map's own randomness.
const SPAWN_SALT: u64 = 0x510e_527f_ade6_82d1;

/// A range target is a texel of the Range family at least this high above the sea: 2 km.
const RANGE_MIN_M: f64 = 2_000.0;

/// How far a range in sight, a Landmark in view and an active volcano's clearance reach: 30 km.
const VIEW_M: f64 = 30_000.0;

/// How near a river or lake scores the Spawn: a few km.
const WATER_M: f64 = 5_000.0;

/// The eye height over the Spawn's map height, in metres (the movement config's 1.6 m, so the view
/// is the one a standing character has).
const EYE_M: f64 = 1.6;

/// The score's bits: a range in sight, a river or lake within a few km, and a Landmark in view.
pub const SCORE_RANGE: u32 = 1;
pub const SCORE_WATER: u32 = 2;
pub const SCORE_LANDMARK: u32 = 4;

/// The score bits that have a meaning yet (none of the Landmark's until #303).
const SCORE_KNOWN: u32 = SCORE_RANGE | SCORE_WATER | SCORE_LANDMARK;

/// How far the line-of-sight test keeps clear of the map's ground, in Voxels: a twentieth of a
/// metre, so rounding at a grazing crest does not decide it.
const LOS_SLACK: f64 = 1.0;

/// Which step of the fallback chose the Spawn. The number is the step of `docs/terrain.md`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpawnStep {
    /// Step 0: every rule, including a range in sight.
    Full,
    /// Step 1: the view dropped, the Biome, height band and safety kept.
    NoView,
    /// Step 2: the Biome and Landform family dropped, the height band and safety kept.
    NoBiome,
    /// Step 3: the height band dropped, safety kept on any land.
    NoHeight,
    /// Steps 4 to 8: the safety rules up to and including this one dropped, on any land.
    Dropped(SafetyRule),
    /// Step 9: no try was on land; the land that varies least over the map's lattice.
    LeastRelief,
    /// Step 10: no land at all, the highest ground.
    Highest,
}

/// A safety rule of the spawn ring, least important first: the order the Spawn gives them up in
/// when no try keeps them all (#550).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SafetyRule {
    /// No added Formation is allowed overhead (#297).
    Formation,
    /// At least 30 km from an active volcano (#299).
    Volcano,
    /// The ground across the ring varies by at most 40 m.
    Gentle,
    /// No Cave is within the ring or just below it.
    Cave,
    /// No river, lake, sea or Glacier's ice is in the ring.
    Water,
}

impl SafetyRule {
    /// Every rule, in the order they are given up.
    const ALL: [SafetyRule; 5] = [
        SafetyRule::Formation,
        SafetyRule::Volcano,
        SafetyRule::Gentle,
        SafetyRule::Cave,
        SafetyRule::Water,
    ];

    /// The rule's bit in a set of rules.
    fn bit(self) -> u8 {
        1 << self as u8
    }
}

impl SpawnStep {
    /// The fallback step's number: 0 for every rule, then 1 to 9, and 10 for the highest ground.
    pub fn number(self) -> u8 {
        match self {
            SpawnStep::Full => 0,
            SpawnStep::NoView => 1,
            SpawnStep::NoBiome => 2,
            SpawnStep::NoHeight => 3,
            SpawnStep::Dropped(rule) => 4 + rule as u8,
            SpawnStep::LeastRelief => 9,
            SpawnStep::Highest => 10,
        }
    }

    /// The step's name, for a log or a report.
    pub fn name(self) -> &'static str {
        match self {
            SpawnStep::Full => "every rule",
            SpawnStep::NoView => "no view",
            SpawnStep::NoBiome => "no Biome",
            SpawnStep::NoHeight => "no height band",
            SpawnStep::Dropped(SafetyRule::Formation) => "Formations overhead allowed",
            SpawnStep::Dropped(SafetyRule::Volcano) => "Formations and volcanoes allowed",
            SpawnStep::Dropped(SafetyRule::Gentle) => "Formations, volcanoes and cliffs allowed",
            SpawnStep::Dropped(SafetyRule::Cave) => {
                "Formations, volcanoes, cliffs and Caves allowed"
            }
            SpawnStep::Dropped(SafetyRule::Water) => "no safety rule",
            SpawnStep::LeastRelief => "least varying land",
            SpawnStep::Highest => "highest ground",
        }
    }
}

impl fmt::Display for SpawnStep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "step {} ({})", self.number(), self.name())
    }
}

/// The view from the Spawn: the unit direction toward the target, how far it is, how high it
/// rises above the sea, and what it is (a range, a Landmark, or both).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// The unit direction from the Planet's centre toward the target.
    pub toward: [f64; 3],
    /// The distance from the Spawn to the target, in metres.
    pub metres: f64,
    /// The target's height above the sea, in metres.
    pub elevation_m: f64,
    /// The target is a range of 2 km or more.
    pub range: bool,
    /// The target is a Landmark (none until #303).
    pub landmark: bool,
}

/// The Spawn of a Planet: where it is, which way it faces, its view and score, and the fallback
/// step that chose it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spawn {
    /// The point on the ground, in Voxels from the Planet's centre.
    pub point: [f64; 3],
    /// The unit direction from the Planet's centre through the Spawn.
    pub direction: [f64; 3],
    /// The unit direction along the ground the character faces: toward the best view, or the
    /// default way ahead ([`super::tangents`]) when there is none.
    pub facing: [f64; 3],
    /// The best view, if one was found.
    pub view: Option<View>,
    /// The score: a sum of [`SCORE_RANGE`], [`SCORE_WATER`] and [`SCORE_LANDMARK`].
    pub score: u32,
    /// Which step of the fallback chose this Spawn.
    pub step: SpawnStep,
}

/// Number of bytes a [`Spawn`] is stored in, in the cache file.
pub(crate) const SPAWN_BYTES: usize = 24 * 3 + 4 + 1 + 1 + 24 + 8 + 8 + 1;

impl Spawn {
    /// A placeholder, for a world map during its build before the Spawn search has run.
    pub(crate) fn placeholder() -> Spawn {
        Spawn {
            point: [0.0; 3],
            direction: [0.0, 0.0, 1.0],
            facing: [1.0, 0.0, 0.0],
            view: None,
            score: 0,
            step: SpawnStep::Highest,
        }
    }

    /// Whether a range of 2 km or more is in sight from the Spawn.
    pub fn has_range_in_sight(&self) -> bool {
        self.view.is_some_and(|view| view.range)
    }

    /// Whether a river or lake is within a few km of the Spawn.
    pub fn has_water_near(&self) -> bool {
        self.score & SCORE_WATER != 0
    }

    /// Whether a Landmark is in view (none until #303).
    pub fn has_landmark_in_view(&self) -> bool {
        self.score & SCORE_LANDMARK != 0
    }

    /// The Spawn as cache bytes, little-endian, bit for bit.
    pub(crate) fn encode(&self) -> [u8; SPAWN_BYTES] {
        let mut out = [0u8; SPAWN_BYTES];
        let mut at = 0;
        for v in self
            .point
            .into_iter()
            .chain(self.direction)
            .chain(self.facing)
        {
            out[at..at + 8].copy_from_slice(&v.to_bits().to_le_bytes());
            at += 8;
        }
        out[at..at + 4].copy_from_slice(&self.score.to_le_bytes());
        at += 4;
        out[at] = self.step.number();
        at += 1;
        match self.view {
            Some(view) => {
                out[at] = 1;
                at += 1;
                for v in view.toward {
                    out[at..at + 8].copy_from_slice(&v.to_bits().to_le_bytes());
                    at += 8;
                }
                out[at..at + 8].copy_from_slice(&view.metres.to_bits().to_le_bytes());
                at += 8;
                out[at..at + 8].copy_from_slice(&view.elevation_m.to_bits().to_le_bytes());
                at += 8;
                out[at] = u8::from(view.range) | (u8::from(view.landmark) << 1);
                at += 1;
            }
            None => {
                out[at] = 0;
                at += 1 + 24 + 8 + 8 + 1;
            }
        }
        debug_assert_eq!(at, SPAWN_BYTES);
        out
    }

    /// A Spawn from the cache bytes [`Spawn::encode`] wrote, if they are valid.
    pub(crate) fn decode(bytes: &[u8; SPAWN_BYTES]) -> Option<Spawn> {
        let mut at = 0;
        let mut get_f64 = |at: &mut usize| {
            let mut word = [0u8; 8];
            word.copy_from_slice(&bytes[*at..*at + 8]);
            *at += 8;
            f64::from_bits(u64::from_le_bytes(word))
        };
        let get_point =
            |at: &mut usize, get_f64: &mut dyn FnMut(&mut usize) -> f64| -> Option<[f64; 3]> {
                let p = [get_f64(at), get_f64(at), get_f64(at)];
                p.iter().all(|v| v.is_finite()).then_some(p)
            };
        let point = get_point(&mut at, &mut get_f64)?;
        let direction = get_point(&mut at, &mut get_f64)?;
        let facing = get_point(&mut at, &mut get_f64)?;
        let mut word = [0u8; 4];
        word.copy_from_slice(&bytes[at..at + 4]);
        at += 4;
        let score = u32::from_le_bytes(word);
        if score & !SCORE_KNOWN != 0 {
            return None;
        }
        let step = match bytes[at] {
            0 => SpawnStep::Full,
            1 => SpawnStep::NoView,
            2 => SpawnStep::NoBiome,
            3 => SpawnStep::NoHeight,
            n @ 4..=8 => SpawnStep::Dropped(SafetyRule::ALL[usize::from(n) - 4]),
            9 => SpawnStep::LeastRelief,
            10 => SpawnStep::Highest,
            _ => return None,
        };
        at += 1;
        let has_view = match bytes[at] {
            0 => false,
            1 => true,
            _ => return None,
        };
        at += 1;
        let view = if has_view {
            let toward = get_point(&mut at, &mut get_f64)?;
            let metres = get_f64(&mut at);
            let elevation_m = get_f64(&mut at);
            let flags = bytes[at];
            at += 1;
            let (range, landmark) = (flags & 1 != 0, flags & 2 != 0);
            if flags & !3 != 0
                || !range && !landmark
                || !metres.is_finite()
                || metres < 0.0
                || !elevation_m.is_finite()
            {
                return None;
            }
            Some(View {
                toward,
                metres,
                elevation_m,
                range,
                landmark,
            })
        } else {
            at += 24 + 8 + 8 + 1;
            None
        };
        if at != SPAWN_BYTES {
            return None;
        }
        Some(Spawn {
            point,
            direction,
            facing,
            view,
            score,
            step,
        })
    }

    /// A stable hash of the search's rules and constants, for the world map's cache key. A Biomes
    /// choice is the column's at one Voxel (`Planet::biome_at(point, 1.0)`), not the texel's, and
    /// the Spawn's Biome list is in it too.
    pub(crate) fn key() -> u64 {
        let biomes = SPAWN_BIOMES.map(|name| {
            crate::biomes::table()
                .find(name)
                .expect("the Biome table has the Spawn's Biomes")
                .0
        });
        let words: [u64; 17] = [
            SPAWN_RULES,
            SPAWN_TRIES,
            SPAWN_SALT,
            SPAWN_REACH as u64,
            crate::world_map::units(20.0) as u64,
            crate::world_map::units(300.0) as u64,
            GENTLE.to_bits(),
            RANGE_MIN_M.to_bits(),
            VIEW_M.to_bits(),
            WATER_M.to_bits(),
            EYE_M.to_bits(),
            LOS_SLACK.to_bits(),
            u64::from(SCORE_KNOWN),
            1.0f64.to_bits(),
            u64::from(biomes[0]),
            u64::from(biomes[1]),
            u64::from(biomes[2]),
        ];
        words.into_iter().fold(0xcbf2_9ce4_8422_2325u64, |h, v| {
            (h ^ v).wrapping_mul(0x0000_0100_0000_01b3)
        })
    }
}

/// One seeded try: the texel it lands on and its index in try order.
#[derive(Clone, Copy)]
struct Try {
    order: u64,
    face: usize,
    i: u32,
    j: u32,
}

/// What a try says before it is scored: its place, whether it lands where the Spawn may be, and
/// whether it passes the safety rules.
struct Evaluated {
    order: u64,
    direction: [f64; 3],
    point: [f64; 3],
    land: bool,
    /// The Biome of the column at the point, if it is land.
    biome: Option<BiomeId>,
    safe: bool,
}

/// A scored candidate try.
struct Scored {
    order: u64,
    point: [f64; 3],
    direction: [f64; 3],
    facing: [f64; 3],
    view: Option<View>,
    score: u32,
}

impl Scored {
    fn into_spawn(self, step: SpawnStep) -> Spawn {
        Spawn {
            point: self.point,
            direction: self.direction,
            facing: self.facing,
            view: self.view,
            score: self.score,
            step,
        }
    }
}

/// A range texel 2 km or more above the sea, for line-of-sight tests.
struct Target {
    height: f64,
    direction: [f64; 3],
    order: u32,
}

// MEASURE-BEGIN (temporary, not committed)
pub mod work {
    use std::sync::atomic::{AtomicU64, Ordering};
    pub static VIEWS: AtomicU64 = AtomicU64::new(0);
    pub static LOS_TESTS: AtomicU64 = AtomicU64::new(0);
    pub static LOS_SAMPLES: AtomicU64 = AtomicU64::new(0);
    pub static EVALS: AtomicU64 = AtomicU64::new(0);
    pub static TARGETS: AtomicU64 = AtomicU64::new(0);
    pub static T_TRIES: AtomicU64 = AtomicU64::new(0);
    pub static T_EVAL: AtomicU64 = AtomicU64::new(0);
    pub static T_TARGETS: AtomicU64 = AtomicU64::new(0);
    pub static T_SCORE: AtomicU64 = AtomicU64::new(0);
    pub fn add(c: &AtomicU64, n: u64) {
        c.fetch_add(n, Ordering::Relaxed);
    }
    pub fn report() -> String {
        let g = |c: &AtomicU64| c.swap(0, Ordering::Relaxed);
        format!(
            "evals {} views {} los_tests {} los_samples {} targets {} | ms tries {} eval {} targets {} score {}",
            g(&EVALS), g(&VIEWS), g(&LOS_TESTS), g(&LOS_SAMPLES), g(&TARGETS),
            g(&T_TRIES) / 1000, g(&T_EVAL) / 1000, g(&T_TARGETS) / 1000, g(&T_SCORE) / 1000,
        )
    }
    pub fn timed<R>(c: &AtomicU64, f: impl FnOnce() -> R) -> R {
        let s = std::time::Instant::now();
        let r = f();
        add(c, s.elapsed().as_micros() as u64);
        r
    }
}
// MEASURE-END

/// Finds the Spawn of `planet` on `threads` threads (the world map's build's threads, or all of
/// the machine's when a map is stretched).
pub(crate) fn find(planet: &Planet, threads: usize) -> Spawn {
    let map = planet.map();
    let seed = map.seed() ^ SPAWN_SALT;
    let spawn_biomes = SPAWN_BIOMES.map(|name| {
        crate::biomes::table()
            .find(name)
            .expect("the Biome table has the Spawn's Biomes")
    });
    // Step 0 and 1: valley or plains land, in a temperate Biome, in the height band, safe. The
    // Biome is the column's (`Planet::biome_at`), not the texel's, so a Spawn on a border stays in
    // its Biome when the Biome borders are warped (#362).
    let full_tries = work::timed(&work::T_TRIES, || seeded_tries(map, seed, |texel| {
        texel.elevation >= SEA_LEVEL
            && matches!(texel.family, Family::Valley | Family::Plains)
            && SPAWN_ELEVATIONS.contains(&texel.elevation)
    }));
    let full_evals = work::timed(&work::T_EVAL, || evaluate_tries(planet, &full_tries, threads));
    let full = indices(&full_evals, &|e| {
        e.safe && e.biome.is_some_and(|biome| spawn_biomes.contains(&biome))
    });
    if !full.is_empty() {
        let scored = score(planet, &full_evals, &full, threads);
        if let Some(best) = best(&scored, true) {
            return best.into_spawn(SpawnStep::Full);
        }
        let best = best(&scored, false).expect("a known-spawn candidate");
        return best.into_spawn(SpawnStep::NoView);
    }
    // Step 2: any Biome and Landform family, in the height band, safe.
    let height_tries = seeded_tries(map, seed, |texel| {
        texel.elevation >= SEA_LEVEL && SPAWN_ELEVATIONS.contains(&texel.elevation)
    });
    let height_evals = evaluate_tries(planet, &height_tries, threads);
    let height = indices(&height_evals, &|e| e.safe);
    if !height.is_empty() {
        let scored = score(planet, &height_evals, &height, threads);
        let best = best(&scored, false).expect("a known-spawn candidate");
        return best.into_spawn(SpawnStep::NoBiome);
    }
    // Step 3: any land, safe.
    let land_tries = seeded_tries(map, seed, |texel| texel.elevation >= SEA_LEVEL);
    let land_evals = evaluate_tries(planet, &land_tries, threads);
    let land = indices(&land_evals, &|e| e.safe && e.land);
    if !land.is_empty() {
        let scored = score(planet, &land_evals, &land, threads);
        let best = best(&scored, false).expect("a known-spawn candidate");
        return best.into_spawn(SpawnStep::NoHeight);
    }
    // Steps 4 to 8: the safety rules, one at a time, over the same tries on land.
    if let Some(spawn) = drop_safety(planet, &land_evals, threads) {
        return spawn;
    }
    // Steps 9 and 10: no try is on land.
    least_relief(planet, threads)
}

/// Gives up the safety rules one at a time, least important first, until a try on land keeps the
/// rest: `None` only if no try is on land. Once the gentle ring is given up the flattest of
/// those tries is taken (the earliest on a tie), else the best by score.
fn drop_safety(planet: &Planet, evals: &[Evaluated], threads: usize) -> Option<Spawn> {
    let land = indices(evals, &|e| e.land);
    // Every rule of every try on land, with the ring's relief.
    let found = machine::par_map(&land, TRY_PIECE, threads, |&k| {
        let e = &evals[k];
        let ring = planet.heights_near(e.point, SPAWN_REACH);
        let broken = SafetyRule::ALL
            .into_iter()
            .filter(|&rule| !keeps(planet, rule, &e.direction, &e.point, ring))
            .fold(0, |bits, rule| bits | rule.bit());
        (broken, ring.1 - ring.0)
    });
    let mut dropped = 0;
    for rule in SafetyRule::ALL {
        dropped |= rule.bit();
        let pass = (0..land.len()).filter(|&n| found[n].0 & !dropped == 0);
        let chosen: Vec<usize> = if dropped & SafetyRule::Gentle.bit() == 0 {
            pass.map(|n| land[n]).collect()
        } else {
            // `min_by` keeps the first of equals: the earliest try.
            pass.min_by(|&a, &b| found[a].1.total_cmp(&found[b].1))
                .map(|n| land[n])
                .into_iter()
                .collect()
        };
        if !chosen.is_empty() {
            let scored = score(planet, evals, &chosen, threads);
            let best = best(&scored, false).expect("a known-spawn candidate");
            return Some(best.into_spawn(SpawnStep::Dropped(rule)));
        }
    }
    None
}

/// A few hundred seeded tries whose texel passes `accept`, in hash order. The hash is drawn from
/// the same sequence for each rule set and only the accepted texels are kept; the cap keeps a map
/// with no accepted texel from scanning the sequence forever.
fn seeded_tries(
    map: &WorldMap,
    seed: u64,
    accept: impl Fn(&crate::world_map::Texel) -> bool,
) -> Vec<Try> {
    let size = map.size();
    let area = u64::from(size) * u64::from(size) * 6;
    let mut tries = Vec::with_capacity(SPAWN_TRIES as usize);
    let mut seen = (area <= 4 * SPAWN_TRIES).then(|| vec![false; area as usize]);
    let max_draws = SPAWN_TRIES * 128;
    let mut order = 0u64;
    while tries.len() < SPAWN_TRIES as usize && order < max_draws {
        let at = hash(seed, [order as i32, 0, 0]) % area;
        order += 1;
        if let Some(seen) = &mut seen {
            if seen[at as usize] {
                continue;
            }
            seen[at as usize] = true;
        }
        let (face, rest) = (
            at / (u64::from(size) * u64::from(size)),
            at % u64::from(size).pow(2),
        );
        let (face, i, j) = (
            face as usize,
            (rest % u64::from(size)) as u32,
            (rest / u64::from(size)) as u32,
        );
        // The map is read at the shared warp's place (#417): a candidate is accepted by the
        // texel the map reads at its direction, not the raw one.
        let direction = map.texel_direction(face, i, j);
        let mut cache = WarpCache::default();
        let moved = map.warped_direction(direction, 1.0, &mut cache);
        let (wf, wi, wj) = map.locate(moved);
        if !accept(&map.texel(wf, wi, wj)) {
            continue;
        }
        tries.push(Try { order, face, i, j });
    }
    tries
}

/// Evaluates `tries` on `threads` threads, in try order.
fn evaluate_tries(planet: &Planet, tries: &[Try], threads: usize) -> Vec<Evaluated> {
    machine::par_map(tries, TRY_PIECE, threads, |t| evaluate(planet, t))
}

/// The indices into `evals` that `want` accepts, in try order.
fn indices(evals: &[Evaluated], want: &dyn Fn(&Evaluated) -> bool) -> Vec<usize> {
    (0..evals.len()).filter(|&k| want(&evals[k])).collect()
}

/// Evaluates one try: where it is, the cheap rules, and safety if it is land.
fn evaluate(planet: &Planet, t: &Try) -> Evaluated {
    work::add(&work::EVALS, 1);
    let map = planet.map();
    let direction = map.texel_direction(t.face, t.i, t.j);
    let mut cache = WarpCache::default();
    let moved = map.warped_direction(direction, 1.0, &mut cache);
    let (wf, wi, wj) = map.locate(moved);
    let texel = map.texel(wf, wi, wj);
    let (mut land, mut point, mut biome) = (false, [0.0; 3], None);
    if texel.elevation >= SEA_LEVEL {
        let p = planet.ground_point(direction);
        let height = distance(p) - planet.shape.sea;
        // Not on a Glacier (#418), at any step: the steps that drop the water rule would
        // otherwise take its ice for land.
        if height >= 0.0 && map.fields_at(direction).ice <= height {
            land = true;
            point = p;
            biome = Some(planet.biome_at(point, 1.0));
        }
    }
    let safe = land && safe(planet, &direction, &point);
    Evaluated {
        order: t.order,
        direction,
        point,
        land,
        biome,
        safe,
    }
}

/// The safety rules of the spawn ring, all of them.
fn safe(planet: &Planet, direction: &[f64; 3], point: &[f64; 3]) -> bool {
    let ring = planet.heights_near(*point, SPAWN_REACH);
    // The cheap rules first: the first one broken ends it.
    [
        SafetyRule::Gentle,
        SafetyRule::Water,
        SafetyRule::Cave,
        SafetyRule::Formation,
        SafetyRule::Volcano,
    ]
    .into_iter()
    .all(|rule| keeps(planet, rule, direction, point, ring))
}

/// Whether the ring round `point`, whose heights are within `(low, high)`, keeps `rule`.
fn keeps(
    planet: &Planet,
    rule: SafetyRule,
    direction: &[f64; 3],
    point: &[f64; 3],
    (low, high): (f64, f64),
) -> bool {
    let map = planet.map();
    match rule {
        // The land across the ring varies by at most 40 m.
        SafetyRule::Gentle => high - low <= GENTLE,
        // No water, river channel, lake or Glacier's ice (#418) in the ring: a thin Glacier on
        // gentle ground passes the rule above.
        SafetyRule::Water => {
            !planet.water_in_reach(*point, SPAWN_REACH)
                && map
                    .field_range(&Planet::ring_corners(*point, SPAWN_REACH))
                    .ice
                    <= low
        }
        // No Cave, cave mouth or ravine within the ring, or a brick or two below it.
        SafetyRule::Cave => planet.clear_of_caves_with_bounds(*point, SPAWN_REACH, low, high),
        SafetyRule::Formation => planet.clear_of_formations(*point, SPAWN_REACH),
        SafetyRule::Volcano => far_from_volcanoes(map, *direction, map.active_volcanoes()),
    }
}

/// Whether `direction` is at least 30 km from every active volcano in `volcanoes`, given as unit
/// directions from the Planet's centre. The distance is the chord on the Planet's sphere, which
/// is within 0.04% of the ground distance at 30 km on the 320 km Planet.
pub(crate) fn far_from_volcanoes(
    map: &WorldMap,
    direction: [f64; 3],
    volcanoes: &[[f64; 3]],
) -> bool {
    let radius = f64::from(map.radius());
    let reach = f64::from(voxels(VIEW_M));
    let reach2 = reach * reach;
    volcanoes.iter().all(|&v| {
        let dot = dot3(direction, v);
        let chord2 = 2.0 * radius * radius * (1.0 - dot).max(0.0);
        chord2 >= reach2
    })
}

/// Scores the candidate tries `indices` (indices into `evals`, in try order).
fn score(planet: &Planet, evals: &[Evaluated], indices: &[usize], threads: usize) -> Vec<Scored> {
    let map = planet.map();
    let targets = work::timed(&work::T_TARGETS, || range_targets(map, threads));
    work::add(&work::TARGETS, targets.len() as u64);
    let _t = std::time::Instant::now();
    let out = machine::par_map(indices, TRY_PIECE, threads, |&k| {
        let e = &evals[k];
        let view = best_view(map, e.direction, &targets);
        let water = water_within(map, e.direction);
        let mut score = 0;
        if view.is_some_and(|v| v.range) {
            score |= SCORE_RANGE;
        }
        if water {
            score |= SCORE_WATER;
        }
        if view.is_some_and(|v| v.landmark) {
            score |= SCORE_LANDMARK;
        }
        let facing = view.map_or_else(
            || super::tangents(e.direction).0,
            |v| tangent(e.direction, v.toward),
        );
        Scored {
            order: e.order,
            point: e.point,
            direction: e.direction,
            facing,
            view,
            score,
        }
    });
    work::add(&work::T_SCORE, _t.elapsed().as_micros() as u64);
    out
}

/// The best of `scored` by score, the earliest try on a tie; with `need_view`, only those with a
/// range in sight.
fn best(scored: &[Scored], need_view: bool) -> Option<Scored> {
    let mut best: Option<&Scored> = None;
    for s in scored {
        if need_view && !s.view.is_some_and(|v| v.range) {
            continue;
        }
        let better = match best {
            None => true,
            Some(b) => s.score > b.score || s.score == b.score && s.order < b.order,
        };
        if better {
            best = Some(s);
        }
    }
    best.map(|b| Scored {
        order: b.order,
        point: b.point,
        direction: b.direction,
        facing: b.facing,
        view: b.view,
        score: b.score,
    })
}

/// Every range texel of the map 2 km or more above the sea, highest first and in map order on a
/// tie: the first one in sight is the best view.
fn range_targets(map: &WorldMap, threads: usize) -> Vec<Target> {
    let size = map.size();
    let min = f64::from(voxels(RANGE_MIN_M));
    let rows = 6 * size as usize;
    let rows = machine::par_pieces(rows, threads, |row| {
        let (face, j) = (row / size as usize, (row % size as usize) as u32);
        let mut cache = WarpCache::for_brick(1.0);
        (0..size)
            .filter_map(|i| {
                let direction = map.texel_direction(face, i, j);
                let moved = map.warped_direction(direction, 1.0, &mut cache);
                let (wf, wi, wj) = map.locate(moved);
                let texel = map.texel(wf, wi, wj);
                if texel.family != Family::Range || map.elevation_of(&texel) < min {
                    return None;
                }
                let order = ((face as u64 * u64::from(size) + u64::from(j)) * u64::from(size)
                    + u64::from(i)) as u32;
                Some(Target {
                    height: map.fields_at_map(moved).elevation,
                    direction,
                    order,
                })
            })
            .collect::<Vec<_>>()
    });
    let mut targets: Vec<Target> = rows.into_iter().flatten().collect();
    targets.sort_by(|a, b| {
        b.height
            .total_cmp(&a.height)
            .then_with(|| a.order.cmp(&b.order))
    });
    targets
}

/// The best view from `up`: the highest range target within 30 km in sight, from an eye 1.6 m over
/// the map's height at the Spawn.
fn best_view(map: &WorldMap, up: [f64; 3], targets: &[Target]) -> Option<View> {
    work::add(&work::VIEWS, 1);
    let radius = f64::from(map.radius());
    let reach = f64::from(voxels(VIEW_M));
    let reach2 = reach * reach;
    let eye_height = map.elevation_at(up) + f64::from(voxels(EYE_M));
    for target in targets {
        let dot = dot3(up, target.direction);
        let chord2 = 2.0 * radius * radius * (1.0 - dot).max(0.0);
        if chord2 > reach2 {
            continue;
        }
        if !visible(map, up, eye_height, target) {
            continue;
        }
        let chord = chord2.sqrt();
        return Some(View {
            toward: target.direction,
            metres: chord / VOXELS_PER_METRE,
            elevation_m: target.height / VOXELS_PER_METRE,
            range: true,
            landmark: false,
        });
    }
    None
}

/// The unit direction along the ground at `up` toward `toward`.
fn tangent(up: [f64; 3], toward: [f64; 3]) -> [f64; 3] {
    let along = dot3(up, toward);
    let ahead: [f64; 3] = std::array::from_fn(|k| toward[k] - up[k] * along);
    let length = distance(ahead);
    if length > 0.0 {
        ahead.map(|c| c / length)
    } else {
        super::tangents(up).0
    }
}

/// Whether the target is in sight from the Spawn at `up`, whose eye is `eye_height` above the
/// sea, over the world map's texels: the straight ray from the eye to the target's top stays
/// above the map's ground (or the sea) along the way.
fn visible(map: &WorldMap, up: [f64; 3], eye_height: f64, target: &Target) -> bool {
    let sea = f64::from(map.radius()) + f64::from(SEA_LEVEL);
    let eye = up.map(|c| c * (sea + eye_height));
    let top = target.direction.map(|c| c * (sea + target.height.max(0.0)));
    let chord = distance(std::array::from_fn(|k| top[k] - eye[k]));
    let step = (map.chord() * 0.5).max(1.0);
    let samples = (chord / step).ceil().max(1.0) as usize;
    work::add(&work::LOS_TESTS, 1);
    for k in 1..samples {
        work::add(&work::LOS_SAMPLES, 1);
        let t = k as f64 / samples as f64;
        let p: [f64; 3] = std::array::from_fn(|i| eye[i] + (top[i] - eye[i]) * t);
        let r = distance(p);
        let dir = p.map(|c| c / r);
        let ground = map.elevation_at(dir).max(0.0);
        if r < sea + ground + LOS_SLACK {
            return false;
        }
    }
    true
}

/// Whether a river or a lake is within a few km of `up`.
fn water_within(map: &WorldMap, up: [f64; 3]) -> bool {
    let radius = f64::from(map.radius());
    // The map is read at the shared warp's place (#417). A water texel's physical place can be a
    // warp's reach away from its own direction, so allow for the warp's most in the reach.
    let warp = map.warp();
    let slack = 2.0 * warp.most(1.0) * radius;
    let reach = f64::from(voxels(WATER_M)) + slack;
    let reach2 = reach * reach;
    let texels = ((reach / map.chord()) * 2.0).ceil() as i32 + 2;
    let mut cache = WarpCache::default();
    let moved = map.warped_direction(up, 1.0, &mut cache);
    let (face, i, j) = map.locate(moved);
    for dj in -texels..=texels {
        for di in -texels..=texels {
            let (f, a, b) = map.resolve(face, i as i32 + di, j as i32 + dj);
            let texel = map.texel(f, a, b);
            if texel.lake == NO_LAKE && !map.is_river(f, a, b) {
                continue;
            }
            let direction = map.texel_direction(f, a, b);
            let dot = dot3(moved, direction);
            let chord2 = 2.0 * radius * radius * (1.0 - dot).max(0.0);
            if chord2 <= reach2 {
                return true;
            }
        }
    }
    false
}

/// The last fallback, for a map none of whose tries is on land: the land that varies least over
/// the map's lattice, safety and all other rules dropped; the highest ground if the map has no land.
fn least_relief(planet: &Planet, threads: usize) -> Spawn {
    let map = planet.map();
    let size = map.size();
    let stride = (size / 32).max(1) as usize;
    let mut spots = Vec::new();
    for face in 0..6 {
        for j in (stride / 2..size as usize).step_by(stride) {
            for i in (stride / 2..size as usize).step_by(stride) {
                spots.push((face, i as u32, j as u32));
            }
        }
    }
    let found = machine::par_map(&spots, TRY_PIECE, threads, |&(face, i, j)| {
        let direction = map.texel_direction(face, i, j);
        let texel = map.texel(face, i, j);
        let height = planet.ground_height(direction);
        // Not on a Glacier (#418).
        let iced = map.fields_at(direction).ice > height;
        let land = texel.elevation >= SEA_LEVEL && height >= 0.0 && !iced;
        let point = direction.map(|c| c * (planet.shape.sea + height));
        let relief = if land {
            let (low, high) = planet.heights_near(point, SPAWN_REACH);
            Some(high - low)
        } else {
            None
        };
        (land, relief, point, direction, texel.elevation)
    });
    let done = |point: [f64; 3], direction: [f64; 3], step| Spawn {
        point,
        direction,
        facing: super::tangents(direction).0,
        view: None,
        score: 0,
        step,
    };
    let mut best: Option<(f64, [f64; 3], [f64; 3])> = None;
    for &(land, relief, point, direction, _) in &found {
        if !land {
            continue;
        }
        let relief = relief.expect("land has a relief");
        if best.is_none_or(|(r, _, _)| relief < r) {
            best = Some((relief, point, direction));
        }
    }
    if let Some((_, point, direction)) = best {
        return done(point, direction, SpawnStep::LeastRelief);
    }
    // No land at all: the highest ground.
    let mut highest: Option<(i16, [f64; 3], [f64; 3])> = None;
    for &(_, _, point, direction, elevation) in &found {
        if highest.is_none_or(|(e, _, _)| elevation > e) {
            highest = Some((elevation, point, direction));
        }
    }
    let (_, point, direction) = highest.expect("a world map has texels");
    done(point, direction, SpawnStep::Highest)
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The key of the Spawn search's rules for the world map's key.
pub(crate) fn key() -> u64 {
    Spawn::key()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world_map::{TEST_MAP_SIZE, TEST_RADIUS, WORLD_RADIUS};

    fn planet(seed: u64, size: u32, radius: i32) -> Planet {
        Planet::new(WorldMap::with_radius(seed, size, radius))
    }

    fn assert_every_rule(planet: &Planet, spawn: &Spawn) {
        assert_eq!(spawn.step, SpawnStep::Full, "{}", spawn.step);
        let map = planet.map();
        let texel = map.warped_texel(spawn.point);
        assert!(
            matches!(texel.family, Family::Valley | Family::Plains),
            "family {:?}",
            texel.family
        );
        let column = planet.biome_at(spawn.point, 1.0);
        let name = &crate::biomes::table().get(column).name;
        assert!(SPAWN_BIOMES.contains(&name.as_str()), "biome {name}");
        assert!(
            SPAWN_ELEVATIONS.contains(&texel.elevation),
            "{}",
            texel.elevation
        );
        assert!(planet.ground_height(spawn.point) >= 0.0);

        // Safety.
        let (low, high) = planet.heights_near(spawn.point, SPAWN_REACH);
        assert!(
            high - low <= GENTLE,
            "{} m of relief",
            (high - low) / VOXELS_PER_METRE
        );
        assert!(!planet.water_in_reach(spawn.point, SPAWN_REACH));
        assert!(planet.clear_of_caves_with_bounds(spawn.point, SPAWN_REACH, low, high));
        assert!(planet.clear_of_formations(spawn.point, SPAWN_REACH));
        let ring = Planet::ring_corners(spawn.point, SPAWN_REACH);
        assert!(
            planet.map().field_range(&ring).ice <= low,
            "a Glacier at the Spawn"
        );
        assert!(far_from_volcanoes(
            map,
            spawn.direction,
            map.active_volcanoes()
        ));

        // The view: a range of 2 km or more in sight within 30 km, and the facing toward it.
        assert!(spawn.has_range_in_sight());
        let view = spawn.view.expect("a view");
        assert!(view.range && !view.landmark);
        assert!(view.metres <= VIEW_M + 1e-6, "{}", view.metres);
        assert!(
            view.elevation_m >= RANGE_MIN_M - 0.5,
            "{}",
            view.elevation_m
        );
        let target = map.warped_texel(view.toward);
        assert_eq!(target.family, Family::Range);
        assert!(map.elevation_of(&target) >= f64::from(voxels(RANGE_MIN_M)) - 0.5);
        let target = Target {
            height: map.elevation_at(view.toward),
            direction: view.toward,
            order: 0,
        };
        let eye = map.elevation_at(spawn.direction) + f64::from(voxels(EYE_M));
        assert!(visible(map, spawn.direction, eye, &target));
        let want = tangent(spawn.direction, view.toward);
        let got = dot3(spawn.facing, want);
        assert!(got > 1.0 - 1e-9, "facing {got} from the view");
        assert!(dot3(spawn.facing, spawn.direction).abs() < 1e-9);
        assert!((distance(spawn.facing) - 1.0).abs() < 1e-9);
        assert!((distance(spawn.direction) - 1.0).abs() < 1e-9);
        // The score has the range bit, and every bit it has is one of the known ones.
        assert_ne!(spawn.score & SCORE_RANGE, 0);
        assert_eq!(spawn.score & !SCORE_KNOWN, 0);
    }

    #[test]
    fn the_golden_seed_spawn_passes_every_rule_at_step_zero() {
        let planet = planet(0x5EED_B41A_2024, 128, WORLD_RADIUS);
        let spawn = *planet.spawn_info();
        assert_every_rule(&planet, &spawn);
        // The golden seed has a range in sight; its score, view and step are posted on #296's PR.
        assert!(spawn.has_range_in_sight());
    }

    #[test]
    fn the_client_seed_spawn_passes_every_rule_at_step_zero() {
        let planet = planet(0xB4A7_A9AC, TEST_MAP_SIZE, TEST_RADIUS);
        let spawn = *planet.spawn_info();
        assert_every_rule(&planet, &spawn);
    }

    #[test]
    fn a_try_on_a_glacier_is_not_land() {
        let planet = planet(0x417, TEST_MAP_SIZE, TEST_RADIUS);
        let map = planet.map();
        let mut iced = 0;
        for (f, i, j, _) in map.glaciers().texels().step_by(7) {
            let try_ = Try {
                order: 0,
                face: f,
                i,
                j,
            };
            let eval = evaluate(&planet, &try_);
            if map.fields_at(eval.direction).ice > planet.ground_height(eval.direction) {
                iced += 1;
                assert!(!eval.land, "land on a Glacier at {:?}", eval.direction);
            }
        }
        assert!(iced > 0, "the test Planet has no Glacier");
    }

    #[test]
    fn a_seed_with_no_fitting_view_falls_back_and_still_has_a_spawn() {
        // A coarse test map whose valleys have no range in sight at step 0: the fallback drops
        // the view and still gives a Spawn on land.
        let planet = planet(1, 64, TEST_RADIUS);
        let spawn = planet.spawn_info();
        assert_eq!(spawn.step, SpawnStep::NoView);
        assert!(planet.ground_height(spawn.point) >= 0.0);
        assert!(!planet.water_in_reach(spawn.point, SPAWN_REACH));
        assert!(planet.clear_of_caves_with_bounds(
            spawn.point,
            SPAWN_REACH,
            planet.heights_near(spawn.point, SPAWN_REACH).0,
            planet.heights_near(spawn.point, SPAWN_REACH).1
        ));
    }

    #[test]
    fn the_spawn_is_at_least_30_km_from_an_active_volcano() {
        let map = WorldMap::with_radius(0xB4A7_A9AC, 64, TEST_RADIUS);
        let up = map.texel_direction(0, 16, 16);
        let (ahead, _) = super::super::tangents(up);
        let radius = f64::from(map.radius());
        let offset = |metres: f64| {
            let chord = metres * VOXELS_PER_METRE;
            let dot = 1.0 - chord * chord / (2.0 * radius * radius);
            let side = (1.0 - dot * dot).max(0.0).sqrt();
            std::array::from_fn(|k| up[k] * dot + ahead[k] * side)
        };
        assert!(far_from_volcanoes(&map, up, &[]));
        assert!(far_from_volcanoes(&map, up, &[offset(31_000.0)]));
        assert!(!far_from_volcanoes(&map, up, &[offset(29_000.0)]));
        assert!(!far_from_volcanoes(
            &map,
            up,
            &[offset(31_000.0), offset(20_000.0)]
        ));
    }

    #[test]
    fn every_fallback_step_survives_the_cache_encoding() {
        let steps = [
            SpawnStep::Full,
            SpawnStep::NoView,
            SpawnStep::NoBiome,
            SpawnStep::NoHeight,
        ]
        .into_iter()
        .chain(SafetyRule::ALL.map(SpawnStep::Dropped))
        .chain([SpawnStep::LeastRelief, SpawnStep::Highest]);
        for (number, step) in steps.enumerate() {
            assert_eq!(usize::from(step.number()), number, "{step}");
            let spawn = Spawn {
                step,
                ..Spawn::placeholder()
            };
            assert_eq!(Spawn::decode(&spawn.encode()), Some(spawn), "{step}");
        }
    }

    /// The small radii a player can set (#543), on the map the game builds for them: every rule
    /// is met. The Formation rule used to refuse every try there, since the ring's box is more
    /// than `MAX_BOX_TEXELS` of the small texels across (#550).
    #[test]
    #[ignore = "slow: builds the full-size world map once for each radius and seed, minutes each"]
    fn small_planets_meet_every_rule_on_the_full_size_map() {
        use crate::world_map::{WORLD_MAP_SIZE, WorldMap, scaling};
        for km in [25, 30, 40, 50, 75] {
            for seed in [0xB4A7_A9AC, 7, 123_456_789] {
                let radius = scaling::radius_voxels(km);
                let threads = machine::threads();
                let (map, stages) = WorldMap::with_threads(seed, WORLD_MAP_SIZE, radius, threads);
                let planet = Planet::new(map);
                let spawn = *planet.spawn_info();
                eprintln!(
                    "{km} km, seed {seed:#x}: {}, searched in {:.2?}, at {:?}, score {}",
                    spawn.step, stages.spawn, spawn.point, spawn.score
                );
                assert!(
                    spawn.step.number() <= 1,
                    "{km} km, {seed:#x}: {}",
                    spawn.step
                );
                assert!(!planet.water_in_reach(spawn.point, SPAWN_REACH));
                assert!(planet.clear_of_formations(spawn.point, SPAWN_REACH));
                let (low, high) = planet.heights_near(spawn.point, SPAWN_REACH);
                assert!(high - low <= GENTLE);
                assert!(planet.clear_of_caves_with_bounds(spawn.point, SPAWN_REACH, low, high));
            }
        }
    }

    #[test]
    fn a_spawn_survives_the_cache_encoding_and_rejects_bad_bytes() {
        let planet = planet(0xB4A7_A9AC, TEST_MAP_SIZE, TEST_RADIUS);
        let spawn = *planet.spawn_info();
        let bytes = spawn.encode();
        assert_eq!(Spawn::decode(&bytes), Some(spawn));
        // A flipped step byte or a view flag is rejected.
        let mut bad_step = bytes;
        bad_step[24 * 3 + 4] = 200;
        assert_eq!(Spawn::decode(&bad_step), None);
        let mut bad_view = bytes;
        bad_view[24 * 3 + 4 + 1] = 200;
        assert_eq!(Spawn::decode(&bad_view), None);
    }
}
