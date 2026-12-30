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
//! A few hundred seeded tries are evaluated with `machine::par_map`. The tries that pass the
//! safety rules are scored: a range in sight, a river or lake within a few km, and a Landmark in
//! view (none until #303). The best is taken, the earliest try on a tie. A range in sight is a
//! line-of-sight test over the world map's texels, from an eye 1.6 m over the Spawn to the
//! highest visible range texel 2 km or more above the sea within 30 km. The Spawn faces the best
//! view.
//!
//! The tries are looked at a batch at a time, in try order, and the search stops at the first
//! with the best score there is, since no later one can be taken instead (#573). The range
//! texels are found only near the tries whose view is looked for: the warp is worked out for the
//! blocks of the map that can hold one, not for every texel.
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
//! cache file. It is a pure function of the seed and the world map (ADR 0003): the batches and
//! blocks are of fixed sizes, the tries are taken in try order and ties are broken by try index,
//! so the result is the same at any thread count.

use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::fmt;
use std::ops::Range;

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

/// How many tries, or candidates, are looked at together before the search asks whether it is
/// done. A fixed count, so the same work is done at any thread count; they are handed to
/// `machine::par_map` one at a time, since one costs far more than another.
const BATCH: usize = 64;

/// How many texels a side of a block of the map that range targets are found by.
const TARGET_BLOCK: u32 = 64;

/// The best score a try can have: the search stops at the first that has it. A Landmark's bit
/// joins it with #303.
const BEST_SCORE: u32 = SCORE_RANGE | SCORE_WATER;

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
    /// Land that keeps every safety rule, in a Biome that was asked for.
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

/// What the safety rules are read against besides the Planet: the active volcanoes, and the rules
/// that a test forces to be broken everywhere (none in the game), since no seed makes a Planet on
/// which every try breaks one.
#[derive(Clone, Copy)]
struct Hazards<'a> {
    /// The active volcanoes, as unit directions from the Planet's centre.
    volcanoes: &'a [[f64; 3]],
    /// The bits ([`SafetyRule::bit`]) of the rules no try keeps.
    forced: u8,
}

/// Finds the Spawn of `planet` on `threads` threads (the world map's build's threads, or all of
/// the machine's when a map is stretched).
///
/// The tries are looked at in try order, [`BATCH`] at a time, and the search stops at the first
/// that no later try can beat (#573): a try with the best score there is.
pub(crate) fn find(planet: &Planet, threads: usize) -> Spawn {
    let hazards = Hazards {
        volcanoes: planet.map().active_volcanoes(),
        forced: 0,
    };
    find_with(planet, threads, hazards)
}

/// [`find`] against `hazards`.
fn find_with(planet: &Planet, threads: usize, hazards: Hazards) -> Spawn {
    let map = planet.map();
    let seed = map.seed() ^ SPAWN_SALT;
    let spawn_biomes = SPAWN_BIOMES.map(|name| {
        crate::biomes::table()
            .find(name)
            .expect("the Biome table has the Spawn's Biomes")
    });
    let mut scorer = Scorer::new(planet, threads, hazards);
    // Step 0 and 1: valley or plains land, in a temperate Biome, in the height band, safe. The
    // Biome is the column's (`Planet::biome_at`), not the texel's, so a Spawn on a border stays in
    // its Biome when the Biome borders are warped (#362).
    let full_tries = seeded_tries(map, seed, |texel| {
        texel.elevation >= SEA_LEVEL
            && matches!(texel.family, Family::Valley | Family::Plains)
            && SPAWN_ELEVATIONS.contains(&texel.elevation)
    });
    scorer.scan(&full_tries, Some(&spawn_biomes));
    if let Some(spawn) = scorer.seen_first() {
        return spawn;
    }
    // Step 2: any Biome and Landform family, in the height band, safe.
    let height_tries = seeded_tries(map, seed, |texel| {
        texel.elevation >= SEA_LEVEL && SPAWN_ELEVATIONS.contains(&texel.elevation)
    });
    scorer.scan(&height_tries, None);
    if let Some(spawn) = scorer.by_score(SpawnStep::NoBiome) {
        return spawn;
    }
    // Step 3: any land, safe.
    let land_tries = seeded_tries(map, seed, |texel| texel.elevation >= SEA_LEVEL);
    let land_evals = scorer.scan(&land_tries, None);
    if let Some(spawn) = scorer.by_score(SpawnStep::NoHeight) {
        return spawn;
    }
    // Steps 4 to 8: the safety rules, one at a time, over the same tries on land. No try was
    // safe, so the scan above went through all of them.
    if let Some(spawn) = drop_safety(&mut scorer, &land_evals) {
        return spawn;
    }
    // Steps 9 and 10: no try is on land.
    least_relief(planet, threads)
}

/// Gives up the safety rules one at a time, least important first, until a try on land keeps the
/// rest: `None` only if no try is on land. Once the gentle ring is given up the flattest of
/// those tries is taken (the earliest on a tie), else the best by score.
fn drop_safety(scorer: &mut Scorer, evals: &[Evaluated]) -> Option<Spawn> {
    let (planet, hazards) = (scorer.planet, scorer.hazards);
    let land: Vec<usize> = (0..evals.len()).filter(|&k| evals[k].land).collect();
    // Every rule of every try on land, with the ring's relief.
    let found = machine::par_map(&land, TRY_PIECE, scorer.threads, |&k| {
        let e = &evals[k];
        let ring = planet.heights_near(e.point, SPAWN_REACH);
        let broken = SafetyRule::ALL
            .into_iter()
            .filter(|&rule| !keeps(planet, hazards, rule, &e.direction, &e.point, ring))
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
            let candidates: Vec<&Evaluated> = chosen.iter().map(|&k| &evals[k]).collect();
            for batch in candidates.chunks(BATCH) {
                if scorer.take(batch) {
                    break;
                }
            }
            return scorer.by_score(SpawnStep::Dropped(rule));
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

/// Evaluates one try: where it is, the cheap rules, and safety if it is land in one of `biomes`
/// (in any, if `None`).
fn evaluate(planet: &Planet, hazards: Hazards, t: &Try, biomes: Option<&[BiomeId]>) -> Evaluated {
    let map = planet.map();
    let direction = map.texel_direction(t.face, t.i, t.j);
    let mut cache = WarpCache::default();
    let moved = map.warped_direction(direction, 1.0, &mut cache);
    let (wf, wi, wj) = map.locate(moved);
    let texel = map.texel(wf, wi, wj);
    let (mut land, mut point, mut wanted) = (false, [0.0; 3], false);
    if texel.elevation >= SEA_LEVEL {
        let p = planet.ground_point(direction);
        let height = distance(p) - planet.shape.sea;
        // Not on a Glacier (#418), at any step: the steps that drop the water rule would
        // otherwise take its ice for land.
        if height >= 0.0 && map.fields_at(direction).ice <= height {
            land = true;
            point = p;
            wanted = biomes.is_none_or(|b| b.contains(&planet.biome_at(point, 1.0)));
        }
    }
    let safe = wanted && safe(planet, hazards, &direction, &point);
    Evaluated {
        order: t.order,
        direction,
        point,
        land,
        safe,
    }
}

/// The safety rules of the spawn ring, all of them.
fn safe(planet: &Planet, hazards: Hazards, direction: &[f64; 3], point: &[f64; 3]) -> bool {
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
    .all(|rule| keeps(planet, hazards, rule, direction, point, ring))
}

/// Whether the ring round `point`, whose heights are within `(low, high)`, keeps `rule`.
fn keeps(
    planet: &Planet,
    hazards: Hazards,
    rule: SafetyRule,
    direction: &[f64; 3],
    point: &[f64; 3],
    (low, high): (f64, f64),
) -> bool {
    let map = planet.map();
    if hazards.forced & rule.bit() != 0 {
        return false;
    }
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
        SafetyRule::Volcano => far_from_volcanoes(map, *direction, hazards.volcanoes),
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

/// Scores candidate tries, given in try order, and keeps the best of them.
struct Scorer<'a> {
    planet: &'a Planet,
    threads: usize,
    hazards: Hazards<'a>,
    /// The map's range targets, made when a candidate is first scored.
    ranges: Option<Ranges<'a>>,
    /// The best candidate with a range in sight.
    seen: Option<Scored>,
    /// The best candidate with none.
    plain: Option<Scored>,
}

impl<'a> Scorer<'a> {
    fn new(planet: &'a Planet, threads: usize, hazards: Hazards<'a>) -> Scorer<'a> {
        Scorer {
            planet,
            threads,
            hazards,
            ranges: None,
            seen: None,
            plain: None,
        }
    }

    /// Evaluates `tries` in try order, [`BATCH`] at a time, and scores the safe ones (of those in
    /// `biomes`, if given) until no later one could be better. Returns what it evaluated, which is
    /// every try if none was safe.
    fn scan(&mut self, tries: &[Try], biomes: Option<&[BiomeId]>) -> Vec<Evaluated> {
        let (planet, hazards) = (self.planet, self.hazards);
        let mut evals = Vec::with_capacity(tries.len());
        for batch in tries.chunks(BATCH) {
            let found = machine::par_map(batch, 1, self.threads, |t| {
                evaluate(planet, hazards, t, biomes)
            });
            let safe: Vec<&Evaluated> = found.iter().filter(|e| e.safe).collect();
            let done = self.take(&safe);
            evals.extend(found);
            if done {
                break;
            }
        }
        evals
    }

    /// Scores the next candidates, in try order. True once a candidate has the best score there
    /// is, so that no later one can be taken instead of it.
    fn take(&mut self, batch: &[&Evaluated]) -> bool {
        if batch.is_empty() {
            return false;
        }
        let (map, threads) = (self.planet.map(), self.threads);
        let ranges = self.ranges.get_or_insert_with(|| Ranges::new(map, threads));
        let near = machine::par_map(batch, 1, threads, |e| ranges.near(e.direction));
        // Water scores only where the try could be taken: it has targets near that it may see, or
        // it may be the best with no view.
        let wet_wanted = self.plain.as_ref().is_none_or(|b| b.score < SCORE_WATER);
        let each: Vec<usize> = (0..batch.len()).collect();
        let water = machine::par_map(&each, 1, threads, |&n| {
            (wet_wanted || !near[n].is_empty()) && water_within(map, batch[n].direction)
        });
        // A view is looked for only where it could make the candidate the best: a candidate
        // with a view comes before any without (step 0), and loses a tie to an earlier one.
        let best_seen = self.seen.as_ref().map(|b| b.score);
        let look: Vec<bool> = each
            .iter()
            .map(|&n| {
                let with_view = SCORE_RANGE | if water[n] { SCORE_WATER } else { 0 };
                !near[n].is_empty() && best_seen.is_none_or(|s| s < with_view)
            })
            .collect();
        ranges.fill(
            each.iter()
                .filter(|&&n| look[n])
                .flat_map(|&n| near[n].iter().copied()),
        );
        let ranges = &*ranges;
        let views = machine::par_map(&each, 1, threads, |&n| {
            look[n]
                .then(|| ranges.best_view(batch[n].direction, &near[n]))
                .flatten()
        });
        for (n, e) in batch.iter().enumerate() {
            let view = views[n];
            let mut score = 0;
            if view.is_some_and(|v| v.range) {
                score |= SCORE_RANGE;
            }
            if water[n] {
                score |= SCORE_WATER;
            }
            if view.is_some_and(|v| v.landmark) {
                score |= SCORE_LANDMARK;
            }
            let slot = if view.is_some() {
                &mut self.seen
            } else {
                &mut self.plain
            };
            // Strictly better: the earliest try keeps a tie.
            if slot.as_ref().is_none_or(|b| score > b.score) {
                let facing = view.map_or_else(
                    || super::tangents(e.direction).0,
                    |v| tangent(e.direction, v.toward),
                );
                *slot = Some(Scored {
                    order: e.order,
                    point: e.point,
                    direction: e.direction,
                    facing,
                    view,
                    score,
                });
            }
        }
        self.seen.as_ref().is_some_and(|b| b.score == BEST_SCORE)
    }

    /// Step 0 or 1: the best candidate with a range in sight, else the best of all.
    fn seen_first(&mut self) -> Option<Spawn> {
        let (seen, plain) = (self.seen.take(), self.plain.take());
        match seen {
            Some(seen) => Some(seen.into_spawn(SpawnStep::Full)),
            None => plain.map(|p| p.into_spawn(SpawnStep::NoView)),
        }
    }

    /// The best candidate by score, the earliest try on a tie, as the Spawn of `step`.
    fn by_score(&mut self, step: SpawnStep) -> Option<Spawn> {
        let best = [self.seen.take(), self.plain.take()]
            .into_iter()
            .flatten()
            .min_by_key(|b| (std::cmp::Reverse(b.score), b.order));
        best.map(|b| b.into_spawn(step))
    }
}

/// A square of a face's texels, [`TARGET_BLOCK`] on a side, as a cap of the unit sphere that
/// holds it.
struct Cap {
    centre: [f64; 3],
    /// The chord from the centre that every direction of the block is within.
    radius: f64,
}

/// The range targets of the map, found block by block as the views ask for them (#573). A target
/// is a texel whose warped place is a range 2 km or more above the sea, so a block can only hold
/// one if a block that has such a range on the map is within the warp's reach of it.
struct Ranges<'a> {
    map: &'a WorldMap,
    threads: usize,
    caps: Vec<Cap>,
    /// The blocks that can hold a target, in map order.
    may_hold: Vec<u32>,
    /// The targets of each block that has been asked for, highest first and in map order on a
    /// tie.
    found: Vec<Option<Vec<Target>>>,
}

/// The next target of one block's list, ordered so that the highest, and on a tie the first in
/// the map's order, is the greatest.
struct Next<'a> {
    first: &'a Target,
    rest: &'a [Target],
}

impl Ord for Next<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.first
            .height
            .total_cmp(&other.first.height)
            .then_with(|| other.first.order.cmp(&self.first.order))
    }
}

impl PartialOrd for Next<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Next<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Next<'_> {}

impl<'a> Ranges<'a> {
    fn new(map: &'a WorldMap, threads: usize) -> Ranges<'a> {
        let per_side = map.size().div_ceil(TARGET_BLOCK);
        let count = 6 * (per_side * per_side) as usize;
        let ids: Vec<u32> = (0..count as u32).collect();
        let caps = machine::par_map(&ids, 16, threads, |&id| cap(map, id));
        // The blocks with a range 2 km or more high on the map itself, with no warp.
        let min = f64::from(voxels(RANGE_MIN_M));
        let high = machine::par_map(&ids, 1, threads, |&id| {
            let (face, is, mut js) = block(map.size(), id);
            js.any(|j| {
                is.clone().any(|i| {
                    let texel = map.texel(face, i, j);
                    texel.family == Family::Range && map.elevation_of(&texel) >= min
                })
            })
        });
        let high: Vec<&Cap> = (0..count).filter(|&n| high[n]).map(|n| &caps[n]).collect();
        // The warp moves a direction by at most `most` along each axis, so by at most a cube's
        // diagonal of it in all (with room for bringing it back to the unit sphere).
        let moved = map.warp().most(1.0) * 3f64.sqrt() * 1.01;
        let holds = machine::par_map(&ids, 16, threads, |&id| {
            let cap = &caps[id as usize];
            high.iter().any(|h| {
                let apart = std::array::from_fn(|k| cap.centre[k] - h.centre[k]);
                distance(apart) <= cap.radius + h.radius + moved
            })
        });
        Ranges {
            map,
            threads,
            may_hold: ids.into_iter().filter(|&id| holds[id as usize]).collect(),
            found: (0..count).map(|_| None).collect(),
            caps,
        }
    }

    /// The blocks that can hold a target within 30 km of `up`.
    fn near(&self, up: [f64; 3]) -> Vec<u32> {
        // The view's reach as a chord of the unit sphere, with room for rounding.
        let reach = f64::from(voxels(VIEW_M)) / f64::from(self.map.radius()) + 1e-6;
        self.may_hold
            .iter()
            .copied()
            .filter(|&id| {
                let cap = &self.caps[id as usize];
                let apart = std::array::from_fn(|k| up[k] - cap.centre[k]);
                distance(apart) <= reach + cap.radius
            })
            .collect()
    }

    /// Finds the targets of those of `blocks` that do not have them yet.
    fn fill(&mut self, blocks: impl Iterator<Item = u32>) {
        let mut wanted: Vec<u32> = blocks
            .filter(|&id| self.found[id as usize].is_none())
            .collect();
        wanted.sort_unstable();
        wanted.dedup();
        let map = self.map;
        let targets = machine::par_map(&wanted, 1, self.threads, |&id| block_targets(map, id));
        for (id, targets) in wanted.into_iter().zip(targets) {
            self.found[id as usize] = Some(targets);
        }
    }

    /// The best view from `up`: the highest range target within 30 km in sight, from an eye 1.6 m
    /// over the map's height at the Spawn. `near` are [`Ranges::near`] of `up`, all filled.
    fn best_view(&self, up: [f64; 3], near: &[u32]) -> Option<View> {
        let map = self.map;
        let radius = f64::from(map.radius());
        let reach = f64::from(voxels(VIEW_M));
        let reach2 = reach * reach;
        let eye_height = map.elevation_at(up) + f64::from(voxels(EYE_M));
        // The blocks' lists merged, highest target first.
        let mut lists: BinaryHeap<Next> = near
            .iter()
            .filter_map(|&id| {
                let targets = self.found[id as usize].as_deref().expect("a filled block");
                targets.split_first()
            })
            .map(|(first, rest)| Next { first, rest })
            .collect();
        let mut blocker = None;
        while let Some(Next {
            first: target,
            rest,
        }) = lists.pop()
        {
            if let Some((first, rest)) = rest.split_first() {
                lists.push(Next { first, rest });
            }
            let dot = dot3(up, target.direction);
            let chord2 = 2.0 * radius * radius * (1.0 - dot).max(0.0);
            if chord2 > reach2 || !visible(map, up, eye_height, target, &mut blocker) {
                continue;
            }
            return Some(View {
                toward: target.direction,
                metres: chord2.sqrt() / VOXELS_PER_METRE,
                elevation_m: target.height / VOXELS_PER_METRE,
                range: true,
                landmark: false,
            });
        }
        None
    }
}

/// The face and the texels `(i, j)` of block `id`.
fn block(size: u32, id: u32) -> (usize, Range<u32>, Range<u32>) {
    let per_side = size.div_ceil(TARGET_BLOCK);
    let (face, rest) = (id / (per_side * per_side), id % (per_side * per_side));
    let span = |b: u32| b * TARGET_BLOCK..((b + 1) * TARGET_BLOCK).min(size);
    (face as usize, span(rest % per_side), span(rest / per_side))
}

/// The cap that holds every direction of block `id`'s texels.
fn cap(map: &WorldMap, id: u32) -> Cap {
    let (face, is, js) = block(map.size(), id);
    // The block's edges in texel coordinates, whose texel centres are at whole numbers.
    let edges = |r: Range<u32>| {
        let (a, b) = (f64::from(r.start) - 0.5, f64::from(r.end) - 0.5);
        [a, (a + b) / 2.0, b]
    };
    let (xs, ys) = (edges(is), edges(js));
    let centre = map.node_of(face, xs[1], ys[1]);
    let mut radius = 0.0f64;
    for x in xs {
        for y in ys {
            let at = map.node_of(face, x, y);
            radius = radius.max(distance(std::array::from_fn(|k| at[k] - centre[k])));
        }
    }
    // Room for the edges' bulge between the points taken.
    Cap {
        centre,
        radius: radius * 1.02,
    }
}

/// The range targets of block `id`: its texels whose warped place is a range texel 2 km or more
/// above the sea, highest first and in map order on a tie.
fn block_targets(map: &WorldMap, id: u32) -> Vec<Target> {
    let size = map.size();
    let min = f64::from(voxels(RANGE_MIN_M));
    let (face, is, js) = block(size, id);
    let mut cache = WarpCache::for_brick(1.0);
    let mut targets = Vec::new();
    for j in js {
        for i in is.clone() {
            let direction = map.texel_direction(face, i, j);
            let moved = map.warped_direction(direction, 1.0, &mut cache);
            let (wf, wi, wj) = map.locate(moved);
            let texel = map.texel(wf, wi, wj);
            if texel.family != Family::Range || map.elevation_of(&texel) < min {
                continue;
            }
            let order = ((face as u64 * u64::from(size) + u64::from(j)) * u64::from(size)
                + u64::from(i)) as u32;
            targets.push(Target {
                height: map.fields_at_map(moved).elevation,
                direction,
                order,
            });
        }
    }
    targets.sort_by(|a, b| {
        b.height
            .total_cmp(&a.height)
            .then_with(|| a.order.cmp(&b.order))
    });
    targets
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
/// above the map's ground (or the sea) along the way. `blocker` is how far along the ray (0 to 1)
/// the last hidden target's was blocked: it is tried first, since the next target is often behind
/// the same ridge. It does not change the answer.
fn visible(
    map: &WorldMap,
    up: [f64; 3],
    eye_height: f64,
    target: &Target,
    blocker: &mut Option<f64>,
) -> bool {
    let sea = f64::from(map.radius()) + f64::from(SEA_LEVEL);
    let eye = up.map(|c| c * (sea + eye_height));
    let top = target.direction.map(|c| c * (sea + target.height.max(0.0)));
    let chord = distance(std::array::from_fn(|k| top[k] - eye[k]));
    let step = (map.chord() * 0.5).max(1.0);
    let samples = (chord / step).ceil().max(1.0) as usize;
    let blocked = |k: usize| {
        let t = k as f64 / samples as f64;
        let p: [f64; 3] = std::array::from_fn(|i| eye[i] + (top[i] - eye[i]) * t);
        let r = distance(p);
        let dir = p.map(|c| c / r);
        let ground = map.elevation_at(dir).max(0.0);
        r < sea + ground + LOS_SLACK
    };
    if let Some(t) = *blocker
        && samples > 1
        && blocked(((t * samples as f64).round() as usize).clamp(1, samples - 1))
    {
        return false;
    }
    match (1..samples).find(|&k| blocked(k)) {
        Some(k) => {
            *blocker = Some(k as f64 / samples as f64);
            false
        }
        None => true,
    }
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
            // A river's or lake's texel is always marked wet, so a dry one is passed over.
            if !map.wet_near(f, a, b) {
                continue;
            }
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
        assert!(visible(map, spawn.direction, eye, &target, &mut None));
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
            let hazards = Hazards {
                volcanoes: &[],
                forced: 0,
            };
            let eval = evaluate(&planet, hazards, &try_, None);
            if map.fields_at(eval.direction).ice > planet.ground_height(eval.direction) {
                iced += 1;
                assert!(!eval.land, "land on a Glacier at {:?}", eval.direction);
            }
        }
        assert!(iced > 0, "the test Planet has no Glacier");
    }

    /// Nothing but the Planet's own ground.
    const CLEAR: Hazards = Hazards {
        volcanoes: &[],
        forced: 0,
    };

    /// Every range target of the map, highest first and in map order on a tie.
    fn every_target(map: &WorldMap) -> Vec<Target> {
        let per_side = map.size().div_ceil(TARGET_BLOCK);
        let mut targets: Vec<Target> = (0..6 * per_side * per_side)
            .flat_map(|id| block_targets(map, id))
            .collect();
        targets.sort_by(|a, b| {
            b.height
                .total_cmp(&a.height)
                .then_with(|| a.order.cmp(&b.order))
        });
        targets
    }

    /// The candidate `e`, scored against every range target of the map.
    fn scored(map: &WorldMap, targets: &[Target], e: &Evaluated) -> Scored {
        let radius = f64::from(map.radius());
        let reach = f64::from(voxels(VIEW_M));
        let eye = map.elevation_at(e.direction) + f64::from(voxels(EYE_M));
        let view = targets.iter().find_map(|target| {
            let chord2 =
                2.0 * radius * radius * (1.0 - dot3(e.direction, target.direction)).max(0.0);
            (chord2 <= reach * reach && visible(map, e.direction, eye, target, &mut None)).then(
                || View {
                    toward: target.direction,
                    metres: chord2.sqrt() / VOXELS_PER_METRE,
                    elevation_m: target.height / VOXELS_PER_METRE,
                    range: true,
                    landmark: false,
                },
            )
        });
        let mut score = 0;
        if view.is_some() {
            score |= SCORE_RANGE;
        }
        if water_within(map, e.direction) {
            score |= SCORE_WATER;
        }
        Scored {
            order: e.order,
            point: e.point,
            direction: e.direction,
            facing: view.map_or_else(
                || super::super::tangents(e.direction).0,
                |v| tangent(e.direction, v.toward),
            ),
            view,
            score,
        }
    }

    /// Steps 0 to 3 as they were before the search stopped early (#573): every try is evaluated,
    /// and every safe one scored against every range target. `None` past step 3, which
    /// [`drop_safety`] takes with the same scorer.
    fn exhaustive(planet: &Planet, hazards: Hazards) -> Option<Spawn> {
        let map = planet.map();
        let seed = map.seed() ^ SPAWN_SALT;
        let biomes =
            SPAWN_BIOMES.map(|name| crate::biomes::table().find(name).expect("a Spawn's Biome"));
        let targets = every_target(map);
        type Accept = fn(&crate::world_map::Texel) -> bool;
        let sets: [(Accept, Option<&[BiomeId]>, SpawnStep); 3] = [
            (
                |t| {
                    t.elevation >= SEA_LEVEL
                        && matches!(t.family, Family::Valley | Family::Plains)
                        && SPAWN_ELEVATIONS.contains(&t.elevation)
                },
                Some(&biomes),
                SpawnStep::Full,
            ),
            (
                |t| t.elevation >= SEA_LEVEL && SPAWN_ELEVATIONS.contains(&t.elevation),
                None,
                SpawnStep::NoBiome,
            ),
            (|t| t.elevation >= SEA_LEVEL, None, SpawnStep::NoHeight),
        ];
        for (accept, biomes, step) in sets {
            let all: Vec<Scored> = seeded_tries(map, seed, accept)
                .iter()
                .map(|t| evaluate(planet, hazards, t, biomes))
                .filter(|e| e.safe)
                .map(|e| scored(map, &targets, &e))
                .collect();
            if all.is_empty() {
                continue;
            }
            // Step 0 takes a try with a view over any without one.
            let first = step == SpawnStep::Full && all.iter().any(|s| s.view.is_some());
            let step = if step == SpawnStep::Full && !first {
                SpawnStep::NoView
            } else {
                step
            };
            return all
                .into_iter()
                .filter(|s| !first || s.view.is_some())
                .min_by_key(|s| (std::cmp::Reverse(s.score), s.order))
                .map(|s| s.into_spawn(step));
        }
        None
    }

    #[test]
    fn stopping_early_finds_the_same_spawn_as_scoring_every_try() {
        let mut steps = Vec::new();
        for (seed, size) in [
            (1, 64),
            (2, 64),
            (3, 128),
            (7, 128),
            (0xB4A7_A9AC, 128),
            (0x5EED_B41A_2024, 128),
        ] {
            let planet = planet(seed, size, TEST_RADIUS);
            let want = exhaustive(&planet, CLEAR).expect("a safe try");
            assert_eq!(find(&planet, machine::threads()), want, "seed {seed:#x}");
            steps.push(want.step);
        }
        // Both ends of the view's rule were compared.
        assert!(steps.contains(&SpawnStep::Full), "{steps:?}");
        assert!(steps.contains(&SpawnStep::NoView), "{steps:?}");
    }

    #[test]
    fn the_spawn_is_the_same_at_1_4_and_all_threads() {
        for (seed, size) in [(1, 64), (0xB4A7_A9AC, TEST_MAP_SIZE)] {
            let planet = planet(seed, size, TEST_RADIUS);
            let one = find(&planet, 1);
            assert_eq!(find(&planet, 4), one, "seed {seed:#x}");
            assert_eq!(find(&planet, machine::threads()), one, "seed {seed:#x}");
        }
    }

    /// The blocks left out before the warp is worked out hold no target, and the blocks near a
    /// try hold every target within the view's reach of it.
    #[test]
    fn no_range_target_is_missed_by_looking_block_by_block() {
        for (seed, radius) in [(0xB4A7_A9AC, TEST_RADIUS)] {
            let map = WorldMap::with_radius(seed, TEST_MAP_SIZE, radius);
            let ranges = Ranges::new(&map, machine::threads());
            let per_side = map.size().div_ceil(TARGET_BLOCK);
            let blocks: Vec<Vec<Target>> = (0..6 * per_side * per_side)
                .map(|id| block_targets(&map, id))
                .collect();
            assert!(
                blocks.iter().any(|b| !b.is_empty()),
                "no range at {seed:#x}"
            );
            for (id, targets) in blocks.iter().enumerate() {
                assert!(
                    targets.is_empty() || ranges.may_hold.contains(&(id as u32)),
                    "seed {seed:#x}: block {id} left out"
                );
            }
            let reach = f64::from(voxels(VIEW_M)) / f64::from(map.radius());
            for t in (0..map.size()).step_by(23) {
                let up = map.texel_direction(t as usize % 6, t, (t * 7) % map.size());
                let near = ranges.near(up);
                for (id, targets) in blocks.iter().enumerate() {
                    let seen = targets.iter().any(|target| {
                        distance(std::array::from_fn(|k| up[k] - target.direction[k])) <= reach
                    });
                    assert!(!seen || near.contains(&(id as u32)), "block {id} not near");
                }
            }
        }
    }

    /// The water test passes over texels not marked wet, so every river's and lake's must be.
    #[test]
    fn every_river_and_lake_texel_is_marked_wet() {
        let map = WorldMap::with_radius(0xB4A7_A9AC, TEST_MAP_SIZE, TEST_RADIUS);
        let mut wet = 0;
        for face in 0..6 {
            for j in 0..map.size() {
                for i in 0..map.size() {
                    if map.texel(face, i, j).lake != NO_LAKE || map.is_river(face, i, j) {
                        assert!(map.wet_near(face, i, j), "{face} {i},{j}");
                        wet += 1;
                    }
                }
            }
        }
        assert!(wet > 0, "the test Planet has no water");
    }

    /// The step a search comes to when no try keeps `rule`: the rules up to and including it are
    /// dropped, the ones after it are still kept, and the Spawn is the same on any thread count.
    fn assert_falls_back(planet: &Planet, hazards: Hazards, rule: SafetyRule) {
        let spawn = find_with(planet, machine::threads(), hazards);
        assert_eq!(spawn.step, SpawnStep::Dropped(rule), "{}", spawn.step);
        assert_eq!(find_with(planet, 1, hazards), spawn);
        let ring = planet.heights_near(spawn.point, SPAWN_REACH);
        for kept in SafetyRule::ALL
            .into_iter()
            .filter(|&r| r.bit() > rule.bit())
        {
            assert!(
                keeps(planet, hazards, kept, &spawn.direction, &spawn.point, ring),
                "{kept:?} broken at {}",
                spawn.step
            );
        }
        assert!(planet.ground_height(spawn.point) >= 0.0);
        assert!(spawn.facing.iter().all(|c| c.is_finite()));
    }

    #[test]
    fn a_planet_with_volcanoes_everywhere_drops_the_volcano_rule() {
        let planet = planet(0xB4A7_A9AC, TEST_MAP_SIZE, TEST_RADIUS);
        let map = planet.map();
        // A volcano every 16 texels, about 4 km: every place is within 30 km of one.
        let volcanoes: Vec<[f64; 3]> = (0..6)
            .flat_map(|face| {
                (8..TEST_MAP_SIZE).step_by(16).flat_map(move |j| {
                    (8..TEST_MAP_SIZE)
                        .step_by(16)
                        .map(move |i| map.texel_direction(face, i, j))
                })
            })
            .collect();
        let hazards = Hazards {
            volcanoes: &volcanoes,
            forced: 0,
        };
        assert_falls_back(&planet, hazards, SafetyRule::Volcano);
        let spawn = find_with(&planet, 4, hazards);
        assert!(!far_from_volcanoes(map, spawn.direction, &volcanoes));
    }

    #[test]
    fn a_planet_with_no_gentle_ground_drops_the_gentle_rule_for_the_flattest() {
        // Every land texel 100 m or 3 km high by turns: no ring varies by 40 m or less.
        let mut map = WorldMap::with_radius(0xB4A7_A9AC, 64, TEST_RADIUS);
        for (n, texel) in map.owned_texels_mut().iter_mut().enumerate() {
            if texel.elevation >= SEA_LEVEL {
                let odd = (n % 64 + n / 64) % 2 == 1;
                let metres = if odd { 3_000.0 } else { 100.0 };
                texel.elevation = crate::world_map::units(metres) as i16;
            }
        }
        let planet = Planet::new(map);
        assert_falls_back(&planet, CLEAR, SafetyRule::Gentle);
        let spawn = find(&planet, 4);
        let (low, high) = planet.heights_near(spawn.point, SPAWN_REACH);
        assert!(high - low > GENTLE, "gentle ground after all");
    }

    #[test]
    fn a_planet_with_caves_everywhere_drops_the_cave_rule() {
        let planet = planet(0xB4A7_A9AC, TEST_MAP_SIZE, TEST_RADIUS);
        let hazards = Hazards {
            volcanoes: &[],
            forced: SafetyRule::Cave.bit(),
        };
        assert_falls_back(&planet, hazards, SafetyRule::Cave);
    }

    #[test]
    fn a_planet_with_water_everywhere_drops_every_safety_rule() {
        let planet = planet(0xB4A7_A9AC, TEST_MAP_SIZE, TEST_RADIUS);
        let hazards = Hazards {
            volcanoes: &[],
            forced: SafetyRule::Water.bit(),
        };
        assert_falls_back(&planet, hazards, SafetyRule::Water);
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
