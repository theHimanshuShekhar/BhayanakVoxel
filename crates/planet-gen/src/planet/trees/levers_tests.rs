//! The levers of weak and strong machines (#534, [`crate::planet::levers`]).

use super::tests::{box_at, scan, texels_of};
use crate::planet::levers::{DETAIL_REACH, Levers};
use crate::planet::tests::planet;
use crate::planet::{PLANT_LEVELS_FLOOR, Planet};
use brick_store::{Brick, BrickCoord, Material, VoxelCoord, is_small_plant};

const GIB: u64 = machine::GIB;
const COUNTRIES: [&str; 3] = ["Temperate forest", "Jungle", "Meadow"];

fn profile(threads: usize, video: u64) -> machine::Profile {
    machine::Profile {
        threads,
        memory: 24 * GIB,
        video_memory: Some(video * GIB),
        ray_queries: true,
    }
}

/// The low-end reference, a middle machine and the high end.
fn machines() -> [Levers; 3] {
    [
        Levers::for_profile(&machine::Profile::LOW_END),
        Levers::for_profile(&profile(8, 8)),
        Levers::for_profile(&profile(32, 24)),
    ]
}

/// The bricks of mip `level` in the box of `half` Voxels round the ground of a site of `country`.
fn bricks(country: &str, level: usize, half: f64) -> Vec<BrickCoord> {
    let (low, high) = box_at(texels_of(country, 1)[0], half);
    let side = f64::from(8u32 << level);
    let range = |a: usize| (low[a] / side).floor() as i32..(high[a] / side).ceil() as i32;
    range(2)
        .flat_map(|z| range(1).flat_map(move |y| range(0).map(move |x| BrickCoord([x, y, z]))))
        .collect()
}

/// The level-0 bricks round the trunks of a dozen Plants of the scan, a metre up.
fn trunks() -> Vec<BrickCoord> {
    let sites = &scan().sites;
    sites
        .iter()
        .step_by(sites.len() / 12)
        .flat_map(|site| {
            let at = [0, 1, 2].map(|a| (site.anchor[a] + site.up[a] * 20.0).round() as i32);
            let BrickCoord([x, y, z]) = VoxelCoord(at).brick();
            (0..27).map(move |k| BrickCoord([x + k % 3 - 1, y + k / 3 % 3 - 1, z + k / 9 - 1]))
        })
        .collect()
}

fn made(planet: &Planet, level: usize, coords: &[BrickCoord], threads: usize) -> Vec<Brick> {
    machine::par_pieces(coords.len(), threads, |k| planet.generate(level, coords[k]))
}

#[test]
fn every_lever_is_at_its_floor_on_the_low_end_and_full_on_the_high_end() {
    let [low, _, high] = machines();
    assert_eq!(
        low,
        Levers {
            mass_from: 5,
            carve_up_to: 2.0,
            cover_density: 0.35,
            curtain_density: 0.35,
            kelp_share: 75.0 / 175.0,
            far_forest: 0.7,
            plant_levels: PLANT_LEVELS_FLOOR,
            detail_reach: 1.0,
        }
    );
    assert_eq!(
        high,
        Levers {
            detail_reach: DETAIL_REACH,
            ..Levers::FULL
        }
    );
    // A machine with many threads and little video memory is a weak one for trees, and the
    // other way round.
    assert_eq!(Levers::for_profile(&profile(32, 4)), low);
    assert_eq!(Levers::for_profile(&profile(4, 24)), low);
    // With the video memory unknown, however big the machine: every lever full, and no reach.
    let unknown = machine::Profile {
        video_memory: None,
        memory: 64 * machine::GIB,
        ..profile(32, 4)
    };
    assert_eq!(Levers::for_profile(&unknown), Levers::FULL);
}

/// A card as its driver reports it (#646), a little under its size, meets the levers' ends: a
/// 4 GB one is at the floor, a 5 GB one half way, a 6 GB or 8 GB one has every lever full and a
/// 16 GB one the reach too.
#[test]
fn a_card_that_reports_a_little_under_its_size_is_at_that_size_for_the_levers() {
    let [low, _, high] = machines();
    let on = |mib: u64| {
        let card = machine::Card {
            name: "a card".to_string(),
            kind: machine::CardKind::Discrete,
            heaps: vec![machine::Heap {
                bytes: mib * machine::MIB,
                device_local: true,
            }],
        };
        Levers::for_profile(&machine::Profile {
            video_memory: card.video_memory(),
            ..profile(32, 0)
        })
    };
    assert_eq!(on(4044), low);
    let half = on(5059);
    assert!(
        half.cover_density > low.cover_density && half.cover_density < 1.0,
        "{half:?}"
    );
    assert_eq!(on(6009), Levers::FULL);
    assert_eq!(on(8188), Levers::FULL);
    assert_eq!(on(16_311), high);
}

/// A good card does not make up for a PC with little free memory (#646): the levers are those of
/// the same PC whose card is not known. The reach is the threads' and the card's alone, and the
/// starting bias holds it to the memory.
#[test]
fn a_good_card_with_little_free_memory_has_the_levers_of_the_memory() {
    let [low, _, high] = machines();
    let with = |gib: u64, video_memory| {
        Levers::for_profile(&machine::Profile {
            memory: gib * GIB,
            video_memory,
            ..profile(32, 0)
        })
    };
    let card = Some(24 * GIB);
    assert_eq!(
        with(5, card),
        Levers {
            detail_reach: high.detail_reach,
            ..low
        }
    );
    for gib in [5, 6, 8, 10, 11, 24] {
        let unknown = with(gib, None);
        assert_eq!(
            with(gib, card),
            Levers {
                detail_reach: high.detail_reach,
                ..unknown
            },
            "{gib} GiB free"
        );
    }
    let half = with(8, card);
    assert!(
        half.cover_density > low.cover_density && half.cover_density < 1.0,
        "{half:?}"
    );
    assert_eq!(with(11, card), high);
}

#[test]
fn a_later_lever_moves_only_when_the_ones_before_are_at_their_floor() {
    let low = Levers::for_profile(&machine::Profile::LOW_END);
    // Whether each of the five is above its floor, and whether it is below its ceiling.
    let moved = |l: &Levers| {
        [
            (
                l.mass_from > low.mass_from,
                l.mass_from < Levers::FULL.mass_from,
            ),
            (
                l.carve_up_to > low.carve_up_to,
                l.carve_up_to < Levers::FULL.carve_up_to,
            ),
            (l.cover_density > low.cover_density, l.cover_density < 1.0),
            (l.far_forest > low.far_forest, l.far_forest < 1.0),
            (
                l.plant_levels > low.plant_levels,
                l.plant_levels < Levers::FULL.plant_levels,
            ),
        ]
    };
    // As a machine gets weaker: from 6 GiB of video memory down to 4, by 16 MiB.
    for mib in (4 * 1024..=6 * 1024).step_by(16) {
        let mut machine = profile(32, 0);
        machine.video_memory = Some(mib * machine::MIB);
        let levers = Levers::for_profile(&machine);
        let moved = moved(&levers);
        for later in 1..5 {
            if moved[later].1 {
                assert!(
                    moved[..later].iter().all(|&(above_floor, _)| !above_floor),
                    "{mib} MiB, lever {}: {levers:?}",
                    later + 1
                );
            }
        }
    }
}

#[test]
fn every_machine_has_the_same_solid_voxels_and_trees_at_level_0() {
    let mut thinned = 0;
    let places = COUNTRIES.map(|c| (c, bricks(c, 0, 40.0)));
    let mut trees = 0;
    for (country, coords) in places.into_iter().chain([("Trunks", trunks())]) {
        let worlds = machines().map(|l| {
            made(
                &planet().clone().with_levers(l),
                0,
                &coords,
                machine::threads(),
            )
        });
        for (k, coord) in coords.iter().enumerate() {
            let [low, middle, high] = [0, 1, 2].map(|m| &worlds[m][k]);
            assert_eq!(low.fingerprint(), high.fingerprint(), "{country} {coord:?}");
            assert_eq!(
                middle.fingerprint(),
                high.fingerprint(),
                "{country} {coord:?}"
            );
            thinned += usize::from(low.content_hash() != high.content_hash());
            trees += usize::from(has_wood(high));
        }
    }
    assert!(trees > 20, "{trees} bricks with wood");
    assert!(
        thinned > 0,
        "a weak machine has fewer small Plants somewhere"
    );
}

fn has_wood(brick: &Brick) -> bool {
    (0..512usize).any(|i| {
        brick.get([(i & 7) as u8, (i >> 3 & 7) as u8, (i >> 6) as u8]) == Some(super::WOOD)
    })
}

#[test]
fn a_fingerprint_leaves_out_small_plants_and_keeps_trees() {
    let at = [1, 2, 3];
    let mut brick = Brick::AIR;
    let bare = brick.fingerprint();
    // Flowers, a grass tuft, a fern, a grass blade and a vine.
    // And the leaves of a cliff's curtains, which fill air a thinned tree may have left.
    for m in [23, 71, 73, 84, 217, 248] {
        assert!(is_small_plant(Material(m)));
        brick.set(at, Some(Material(m)));
        assert_eq!(brick.fingerprint(), bare, "{m}");
    }
    // Seagrass counts as the water it stands in.
    let water = Brick::solid(brick_store::WATER_MATERIAL);
    let mut grassed = water.clone();
    grassed.set(at, Some(brick_store::SEAGRASS_MATERIAL));
    assert_eq!(grassed.fingerprint(), water.fingerprint());
    // A tree's wood and leaves are in it.
    for m in [super::WOOD, super::LEAVES] {
        assert!(!is_small_plant(m));
        brick.set(at, Some(m));
        assert_ne!(brick.fingerprint(), bare, "{m:?}");
    }
    // And a changed tree does not match: one Voxel of a forest's wood or leaves dug out.
    let world = made(planet(), 0, &trunks(), machine::threads());
    let (tree, voxel) = world
        .iter()
        .find_map(|b| {
            (0..512usize)
                .map(|i| [(i & 7) as u8, (i >> 3 & 7) as u8, (i >> 6) as u8])
                .find(|&v| {
                    b.get(v)
                        .is_some_and(|m| m == super::WOOD || m == super::LEAVES)
                })
                .map(|v| (b, v))
        })
        .expect("a tree in the box");
    let mut changed = tree.clone();
    changed.set(voxel, None);
    assert_ne!(changed.fingerprint(), tree.fingerprint());
}

#[test]
fn a_weak_machine_makes_the_same_bricks_at_1_4_and_all_threads() {
    let weak = planet()
        .clone()
        .with_levers(Levers::for_profile(&machine::Profile::LOW_END))
        .with_plant_levels(Levers::FULL.plant_levels);
    for level in [0, 3, 5] {
        let coords = bricks("Temperate forest", level, f64::from(48u32 << level));
        let hashes: Vec<Vec<_>> = machine::thread_counts([1, 4, machine::threads()])
            .map(|threads| {
                made(&weak, level, &coords, threads)
                    .iter()
                    .map(Brick::content_hash)
                    .collect()
            })
            .collect();
        assert!(hashes.iter().all(|h| *h == hashes[0]), "level {level}");
    }
}

#[test]
fn a_thinner_far_forest_is_part_of_the_full_one_and_nearer_levels_have_it_all() {
    let full = planet().clone();
    let thin = planet().clone().with_levers(Levers {
        far_forest: 0.7,
        ..Levers::FULL
    });
    for level in [2, 3, 4] {
        let coords = bricks("Temperate forest", level, f64::from(96u32 << level));
        let whole = made(&full, level, &coords, machine::threads());
        let part = made(&thin, level, &coords, machine::threads());
        for (whole, part) in whole.iter().zip(&part) {
            let (whole, part) = (whole.solid_mask(), part.solid_mask());
            assert!((0..8).all(|w| part[w] & !whole[w] == 0), "level {level}");
        }
        let count = |bricks: &[Brick]| -> u32 {
            bricks
                .iter()
                .flat_map(|b| b.solid_mask())
                .map(u64::count_ones)
                .sum()
        };
        if level == 2 {
            assert_eq!(count(&part), count(&whole));
        } else {
            assert!(count(&part) < count(&whole), "level {level}");
        }
    }
}

#[test]
fn a_weak_machines_masses_keep_a_crown_at_level_5() {
    let weak = planet().clone().with_levers(Levers {
        mass_from: 5,
        ..Levers::FULL
    });
    let coords = bricks("Temperate forest", 5, 1536.0);
    let trees = |planet: &Planet| -> usize {
        made(planet, 5, &coords, machine::threads())
            .iter()
            .flat_map(|b| {
                (0..512usize)
                    .filter_map(move |i| b.get([(i & 7) as u8, (i >> 3 & 7) as u8, (i >> 6) as u8]))
            })
            .filter(|m| super::LEAF_MATERIALS.contains(m))
            .count()
    };
    let (full, simple) = (trees(planet()), trees(&weak));
    assert!(
        simple > full / 2 && simple < full * 2,
        "{simple} against {full}"
    );
}
