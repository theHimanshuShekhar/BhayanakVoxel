//! The vines of cliffs (#530): where the curtains hang, how much of a face the skin takes, and
//! that both are in the bricks and in nothing that is claimed as air.

use super::standing_tests::{in_slab, on_steep_land, outermost, slabs};
use super::*;
use crate::formation::cliff::{LeaningCliffs, Slab};
use crate::formation::{CURTAIN_MARGIN, Shape};
use crate::vines::{CLIFF_VINE, CLIFF_VINE_LEAVES, STRAND_MAX_LEVEL, Strand};
use crate::world_map::voxels;
use brick_store::VoxelCoord;

const M: f64 = voxels(1.0) as f64;

/// Every `n`th slab of the test Planet's steep land, with `vines` as given: the fixture's own
/// Biomes are mostly without them.
fn vined(n: usize, count: usize, vines: f64) -> Vec<Slab> {
    (slabs().iter().step_by(n).take(count))
        .map(|slab| {
            let mut slab = (**slab).clone();
            slab.vines = vines;
            slab
        })
        .collect()
}

/// All the cords of `slab`.
fn cords_of(slab: &Slab) -> Vec<Strand> {
    let reach = slab.height + slab.half_length + slab.widen + slab.jut().abs() + CURTAIN_MARGIN;
    let mut found = Vec::new();
    slab.strands(
        planet().map().seed(),
        slab.anchor.map(|c| c - reach),
        slab.anchor.map(|c| c + reach),
        1.0,
        &mut |strand| found.push(*strand),
    );
    found
}

fn along(strand: &Strand, s: f64) -> [f64; 3] {
    std::array::from_fn(|a| strand.top[a] + strand.down[a] * s)
}

#[test]
fn a_leaning_cliffs_cords_hang_from_it_in_air_uneven_with_gaps_and_no_longer_than_15_m() {
    let seed = planet().map().seed();
    let (mut slabs_seen, mut hung, mut samples, mut in_rock, mut attached) = (0, 0, 0, 0, 0);
    let (mut shortest, mut longest) = (f64::MAX, 0.0_f64);
    let (mut metres, mut with_cord) = (0, 0);
    for slab in vined(3, 40, 1.0) {
        slabs_seen += 1;
        let cords = cords_of(&slab);
        hung += cords.len();
        // The shape budget: no more than a cord every 45 cm of the widest of the slab.
        let span = slab.half_length + slab.widen;
        assert!(
            cords.len() as f64 <= 2.0 * span / (0.45 * M) + 1.0,
            "{} cords on {} m",
            cords.len(),
            2.0 * span / M
        );
        let mut held = std::collections::BTreeSet::new();
        for cord in &cords {
            shortest = shortest.min(cord.length);
            longest = longest.max(cord.length);
            let from: [f64; 3] = std::array::from_fn(|a| cord.top[a] - slab.anchor[a]);
            let x: f64 = (0..3).map(|a| from[a] * slab.along[a]).sum();
            held.insert((x / M).floor() as i32);
            let mut s = 0.5 * M;
            while s < cord.length {
                samples += 1;
                in_rock += usize::from(slab.covers(seed, along(cord, s), 0.0, &mut None));
                s += 0.25 * M;
            }
            // Its top is by the slab's rock: within a metre and a half into the hill, or a
            // little under.
            attached += usize::from((0..30).any(|k| {
                let into = f64::from(k) * 0.05 * M;
                [0.0, -0.4 * M].iter().any(|&down| {
                    let p = std::array::from_fn(|a| {
                        cord.top[a] - slab.downhill[a] * into + slab.up[a] * down
                    });
                    slab.covers(seed, p, 0.0, &mut None)
                })
            }));
        }
        let half = (slab.half_length / 2.0 / M) as i32;
        metres += 2 * half;
        with_cord += (-half..half).filter(|m| held.contains(m)).count();
    }
    let share = with_cord as f64 / f64::from(metres);
    println!(
        "{slabs_seen} slabs, {hung} cords, {:.1} to {:.1} m, {in_rock}/{samples} in rock, \
         {attached} attached, {share:.2} of the metres",
        shortest / M,
        longest / M
    );
    assert!(slabs_seen >= 20 && hung > 20 * slabs_seen, "{hung} cords");
    assert!(shortest >= 0.99 * M && longest <= 15.0 * M);
    assert!(shortest < 2.0 * M && longest > 9.0 * M, "uneven");
    assert!(in_rock * 50 < samples, "{in_rock} of {samples} in rock");
    assert!(attached * 100 >= hung * 95, "{attached} of {hung} attached");
    assert!((0.2..0.85).contains(&share), "gaps: {share}");
}

/// The share of the rock just under the face of `slab` that the skin takes, and the count asked.
fn skin_share(slab: &Slab) -> (usize, usize) {
    let (seed, sea) = (planet().map().seed(), planet().sea_radius());
    let (mut taken, mut asked) = (0, 0);
    for k in 1..8 {
        for i in -10..=10 {
            let (t, x) = (
                f64::from(k) * 0.1 * slab.height,
                f64::from(i) * 0.05 * slab.half_length,
            );
            let face = outermost(slab, t, x);
            // The outermost is found to half a metre: in from it to the first Voxel of rock.
            let Some(point) = (0..200)
                .map(|d| in_slab(slab, t, x, face + 0.5 * M - f64::from(d)))
                .find(|&p| slab.covers(seed, p, 0.0, &mut None))
            else {
                continue;
            };
            asked += 1;
            taken += usize::from(slab.skinned(seed, point, sea, 1.0));
        }
    }
    (taken, asked)
}

#[test]
fn the_skin_takes_a_patchy_share_of_a_face_more_with_more_vines_and_none_without() {
    let share = |vines: f64| {
        let (taken, asked) = vined(3, 30, vines)
            .iter()
            .map(skin_share)
            .fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
        assert!(asked > 1000, "{asked}");
        taken as f64 / asked as f64
    };
    let (none, some, full) = (share(0.0), share(0.4), share(1.0));
    println!("none {none}, some {some}, full {full}");
    assert_eq!(none, 0.0);
    assert!(some > 0.05 && some < full - 0.1);
    assert!((0.35..0.85).contains(&full), "patches with gaps: {full}");
    assert!(vined(3, 30, 0.0).iter().all(|s| cords_of(s).is_empty()));
}

#[test]
fn vines_are_the_jungles_and_the_wetlands_and_no_drier_rows() {
    let vines = |name: &str| {
        let table = biomes::table();
        table.get(table.find(name).expect(name)).vines
    };
    let materials = materials::MaterialTable::built_in();
    for (material, name, through) in [
        (CLIFF_VINE, "cliff vine", false),
        (CLIFF_VINE_LEAVES, "cliff vine leaves", true),
    ] {
        assert_eq!(materials.by_name(name).map(|def| def.id), Some(material.0));
        assert_eq!(materials::MaterialTable::walk_through(material), through);
    }
    assert_eq!(vines("Jungle mountains"), 1.0);
    assert_eq!(vines("Jungle"), 0.8);
    assert_eq!(vines("Wetlands"), 0.3);
    assert_eq!(vines("Glacial peaks"), 0.0);
    assert_eq!(vines("Rocky cliff coast"), 0.0);
}

/// The test Planet with full vines on the leaning cliffs of its steep land, and no Plants: its
/// own jungle is nowhere steep enough for a cliff (0.89 at the most, where the real world's
/// Jungle mountains have 7% of their ground over 45°).
fn vined_planet() -> &'static Planet {
    static PLANET: OnceLock<Planet> = OnceLock::new();
    PLANET.get_or_init(|| {
        let kind = LeaningCliffs::new()
            .with_rule(on_steep_land)
            .with_vines(1.0);
        Planet::from_shared_map(planet().shared_map())
            .without_plants()
            .with_formations(vec![Arc::new(kind)])
    })
}

/// A few cords of each of the cliffs of [`vined_planet`] that [`slabs`] finds.
fn planet_cords(cliffs: usize) -> Vec<Strand> {
    let planet = vined_planet();
    let mut found = Vec::new();
    for slab in slabs().iter().step_by(5).take(cliffs) {
        let at = slab.anchor;
        let reach = slab.half_length;
        let near = planet.strands(at.map(|c| c - reach), at.map(|c| c + reach), 1.0);
        found.extend(near.into_iter().step_by(11).take(2));
    }
    found
}

#[test]
fn the_curtains_are_in_the_bricks_at_every_level_they_claim_and_never_in_air() {
    let planet = vined_planet();
    let cords = planet_cords(40);
    assert!(cords.len() >= 10, "{} cords", cords.len());
    let mut seen = [0usize; STRAND_MAX_LEVEL + 1];
    for cord in cords.iter().take(30) {
        for (level, seen) in seen.iter_mut().enumerate() {
            let mut bricks = std::collections::BTreeSet::new();
            let mut s = 0.0;
            while s < cord.length {
                let p = along(cord, s).map(|c| (c / f64::from(1u32 << level)).floor() as i32);
                let brick = VoxelCoord(p).brick();
                bricks.insert(brick.0);
                s += f64::from(4u32 << level);
            }
            for coord in bricks.into_iter().map(BrickCoord) {
                let brick = planet.generate(level, coord);
                let samples = Samples::new(level, coord);
                let mut vines = 0;
                for i in 0..512usize {
                    let local = [i % 8, i / 8 % 8, i / 64].map(|c| c as u8);
                    let made = brick.get(local);
                    let asked = planet.material_sized(samples.at(local), samples.size);
                    if made == Some(CLIFF_VINE_LEAVES) || asked == Some(CLIFF_VINE_LEAVES) {
                        assert_eq!(made, asked, "level {level} {coord:?} {local:?}");
                        vines += 1;
                    }
                }
                if vines > 0 {
                    assert!(!planet.air_below(level, coord), "level {level} {coord:?}");
                }
                *seen += vines;
                // What a thread remembers of a cube drops no cord, here or some metres off.
                for off in [-9, 0, 9] {
                    let samples = Samples::new(level, BrickCoord(coord.0.map(|c| c + off)));
                    let (low, high) = (samples.corner([0; 3]), samples.corner([1; 3]));
                    let mut direct = 0;
                    planet
                        .formations
                        .hanging_near(&planet.map, low, high, &mut |_, shape| {
                            let seed = planet.map.seed();
                            shape.strands(seed, low, high, samples.size, &mut |_| direct += 1);
                            false
                        });
                    assert_eq!(planet.strands(low, high, samples.size).len(), direct);
                }
            }
        }
    }
    println!("vine Voxels by level: {seen:?}");
    assert!(seen.iter().all(|&n| n > 0), "{seen:?}");
    // Above the levels that hold them, a cord is nothing: the budget of the far view.
    assert!(cords.iter().all(|c| {
        c.material(c.top, f64::from(2u32 << STRAND_MAX_LEVEL))
            .is_none()
    }));
}

#[test]
fn a_vined_cliffs_skin_and_curtains_are_in_its_bricks_the_same_on_1_4_and_all_threads() {
    let planet = vined_planet();
    let coords: std::collections::BTreeSet<[i32; 3]> = (planet_cords(40).iter().take(20))
        .flat_map(|cord| {
            (0..6).flat_map(move |down| {
                // Into the face from a cord, where the rock is.
                (0..6).map(move |k| {
                    let p = along(cord, f64::from(down) * M);
                    let radius = distance(p);
                    let p = p.map(|c| c - c / radius * 0.1 * M);
                    let shift = f64::from(k - 3) * 0.6 * M;
                    let p = [p[0] + shift, p[1], p[2] - shift];
                    VoxelCoord(p.map(|c| c.floor() as i32)).brick().0
                })
            })
        })
        .collect();
    let coords: Vec<BrickCoord> = coords.into_iter().map(BrickCoord).collect();
    let materials = |brick: &brick_store::Brick| -> Vec<Option<Material>> {
        (0..512usize)
            .map(|i| brick.get([i % 8, i / 8 % 8, i / 64].map(|c| c as u8)))
            .collect()
    };
    let serial: Vec<_> = (coords.iter())
        .map(|&c| materials(&planet.brick(c)))
        .collect();
    // At 1, 4 and all threads, each with cold caches of its own.
    for threads in machine::thread_counts([1, 4, machine::threads()]) {
        let parallel = machine::par_map(&coords, 3, threads, |&c| materials(&planet.brick(c)));
        assert!(serial == parallel, "{threads} threads");
    }
    let count = |m: Material| serial.iter().flatten().filter(|&&v| v == Some(m)).count();
    let (skin, leaves) = (count(CLIFF_VINE), count(CLIFF_VINE_LEAVES));
    println!("{} bricks: {skin} skin, {leaves} leaves", coords.len());
    assert!(skin > 0 && leaves > 0);
}

/// The columns of the Biome `name`'s ground, `steepening` times as steep as the map has them (the
/// face of a beds' step): how many are bare rock, and how many of those wear the skin at the top.
fn skin_on_the_ground_of(name: &str, steepening: f64) -> (usize, usize) {
    let planet = planet();
    let (mut rock, mut skin) = (0, 0);
    for d in super::super::trees::tests::texels_of(name, 300) {
        for k in 0..16 {
            let mut at = d.map(|c| c * planet.sea_radius());
            at[0] += f64::from(k % 4) * 9.0 * M;
            at[2] += f64::from(k / 4) * 9.0 * M;
            let height = planet.ground_height(at);
            let radius = planet.sea_radius() + height - 1.0;
            let point = at.map(|c| c / distance(at) * radius);
            let mut cache = detail::Cache::default();
            let (_, blend) = planet
                .map
                .fields_and_blend_sized(point, 1.0, &mut cache.warp);
            let mut column = surface::Column::new(
                &blend,
                &planet.mixer,
                planet,
                point,
                radius,
                1.0,
                height,
                false,
                None,
                &mut cache,
            );
            column.steepening = steepening;
            if column.bare(1.0) {
                rock += 1;
                skin += usize::from(column.material(1.0) == CLIFF_VINE);
            }
        }
    }
    (rock, skin)
}

#[test]
fn the_jungle_mountains_steep_ground_wears_the_skin_and_a_drier_rows_is_bare() {
    // The test Planet's jungle is too gentle for bare rock of its own: its columns are made as
    // steep as a step's face.
    let jungle = skin_on_the_ground_of("Jungle mountains", 40.0);
    let glacial = skin_on_the_ground_of("Glacial peaks", 40.0);
    println!("bare columns and skinned: jungle {jungle:?}, glacial {glacial:?}");
    let share = jungle.1 as f64 / jungle.0 as f64;
    assert!(jungle.0 > 100 && (0.2..0.8).contains(&share), "{jungle:?}");
    assert!(glacial.0 > 100 && glacial.1 == 0, "{glacial:?}");
}
