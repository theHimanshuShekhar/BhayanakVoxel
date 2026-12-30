//! What each row of `docs/plants.md` §3, "Its place shapes it", does (#526).

use super::habit::{REACTS, Reacts, Shaping, Surroundings, shaping_of};
use super::*;

/// A warm, wet, level place with nothing round it.
fn open() -> Surroundings {
    Surroundings {
        cover: 1.0,
        temperature: 15.0,
        moisture: 0.6,
        ..Surroundings::default()
    }
}

fn of(k: &Reacts, around: Surroundings) -> Shaping {
    shaping_of(k, &around, [0.6, 0.8])
}

#[test]
fn a_tree_in_the_open_is_not_bent_nor_stunted() {
    let shaping = of(&REACTS, open());
    assert_eq!(shaping.crowd, [0.0; 4]);
    assert_eq!(shaping.reach, [1.0; 4]);
    assert_eq!(shaping.stunt, 1.0);
    assert!(!shaping.bend.bends());
}

#[test]
fn neighbours_crowd_each_side_apart() {
    let around = Surroundings {
        crowd: [1.0, 0.0, 0.0, 0.0],
        ..open()
    };
    let shaping = of(&REACTS, around);
    assert_eq!(shaping.crowd, [1.0, 0.0, 0.0, 0.0]);
}

#[test]
fn a_wall_is_grown_away_from_and_a_cliff_is_leant_over() {
    let wall = of(
        &REACTS,
        Surroundings {
            rise: [8.0, 0.0, 0.0, 0.0],
            ..open()
        },
    );
    assert!(wall.crowd[0] > 0.5 && wall.reach[0] < 0.8, "{wall:?}");
    assert!(wall.bend.lean[0] < 0.0, "{wall:?}");
    let cliff = of(
        &REACTS,
        Surroundings {
            rise: [-8.0, 0.0, 0.0, 0.0],
            ..open()
        },
    );
    assert!(cliff.bend.lean[0] > 0.0, "{cliff:?}");
    assert_eq!(cliff.reach, [1.0; 4]);
}

#[test]
fn a_plane_slope_is_neither_wall_nor_cliff_and_moves_the_butt_down_it() {
    let shaping = of(
        &REACTS,
        Surroundings {
            rise: [3.0, 0.0, -3.0, 0.0],
            ..open()
        },
    );
    assert_eq!(shaping.reach, [1.0; 4]);
    assert_eq!(shaping.bend.lean, [0.0; 2]);
    // The ground is higher ahead: down the slope is behind.
    assert!(shaping.bend.butt[0] < -0.2, "{shaping:?}");
    let trunk = shaping.bend.point([0.0, 0.0, 3.0]);
    let foot = shaping.bend.point([0.0, 0.0, 0.0]);
    assert!(trunk[0] < foot[0] - 0.2, "{trunk:?} {foot:?}");
}

#[test]
fn a_tree_leans_over_water_and_a_willow_goes_out_low_over_it() {
    let around = Surroundings {
        water: [1.0, 0.0],
        ..open()
    };
    let oak = of(&REACTS, around);
    assert!(oak.bend.lean[0] > 0.0 && oak.bend.out[0] == 0.0);
    let willow = Reacts {
        water: 0.2,
        out: 3.0,
        ..REACTS
    };
    assert_eq!(of(&willow, around).bend.out[0], 3.0);
}

#[test]
fn wind_on_a_coast_sweeps_the_crown_downwind_and_bares_the_windward_side() {
    let shaping = of(
        &REACTS,
        Surroundings {
            wind: [1.0, 0.0],
            coast: true,
            ..open()
        },
    );
    assert!(shaping.bend.sweep[0] > 0.0, "{shaping:?}");
    // The wind blows ahead, so it comes from behind.
    assert!(
        shaping.reach[2] < 0.8 && shaping.reach[0] > 1.0,
        "{shaping:?}"
    );
    // Sheltered low ground has none of it.
    let sheltered = of(
        &REACTS,
        Surroundings {
            wind: [1.0, 0.0],
            ..open()
        },
    );
    assert!(!sheltered.bend.bends());
}

#[test]
fn every_kind_answers_an_exposed_wind_the_pine_more_than_the_oak_and_a_light_one_none() {
    let coast = |wind| Surroundings {
        wind: [wind, 0.0],
        coast: true,
        ..open()
    };
    let strength =
        |kind: Kind, wind| of(&kind.form().expect("a species").reacts, coast(wind)).blown[0];
    let (first, new) = super::connected::SPECIES.split_at(NEW_KINDS);
    for &kind in first {
        assert!(strength(kind, 1.0) > 0.6, "{kind:?}");
    }
    for &kind in new {
        // A baobab does not move and an acacia hardly does.
        let range = match kind {
            Kind::Baobab => 0.0..=0.0,
            Kind::Acacia => 0.1..=0.3,
            _ => 0.4..=1.2,
        };
        assert!(range.contains(&strength(kind, 1.0)), "{kind:?}");
    }
    for kind in super::connected::SPECIES {
        assert_eq!(strength(kind, 0.2), 0.0, "{kind:?}");
    }
    assert!(strength(Kind::Pine, 1.0) > strength(Kind::Oak, 1.0));
}

#[test]
fn a_swept_crown_is_thinned_to_windward_and_its_lee_stays_inside_the_reach() {
    let shaping = of(&REACTS, {
        Surroundings {
            wind: [1.0, 0.0],
            coast: true,
            ..open()
        }
    });
    let windward = super::habit::thinned(shaping.blown, [-3.0, 0.0, 10.0]);
    assert!(windward < 0.8, "{windward}");
    assert_eq!(super::habit::thinned(shaping.blown, [3.0, 0.0, 10.0]), 1.0);
    let bend = shaping.bend.swept(25.0);
    assert!(bend.sweep[0] > 0.0);
    let top = bend.point([0.0, 0.0, 25.0]);
    assert!(top[0] > 4.0, "{top:?}");
    let lee = bend.room([1.0, 0.0], 25.0);
    assert!(lee < bend.room([-1.0, 0.0], 25.0));
    assert!(bend.point([lee, 0.0, 25.0])[0] <= SIDE_REACH / M);
    assert_eq!(super::habit::UPRIGHT.room([1.0, 0.0], 25.0), f64::INFINITY);
}

#[test]
fn the_dry_or_cold_end_of_a_range_takes_at_most_two_fifths_of_the_height() {
    for (temperature, moisture) in [(-40.0, 0.6), (15.0, 0.0)] {
        let around = Surroundings {
            temperature,
            moisture,
            ..open()
        };
        let stunt = of(&REACTS, around).stunt;
        assert!((0.6..0.85).contains(&stunt), "{stunt}");
    }
    assert_eq!(of(&REACTS, open()).stunt, 1.0);
}

#[test]
fn the_tree_line_shortens_and_twists_and_then_crawls() {
    let at = |line| of(&REACTS, Surroundings { line, ..open() });
    let low = at(0.5);
    assert!(low.stunt < 0.8 && low.bend.twist != [0.0; 2], "{low:?}");
    assert_eq!(low.bend.squash, 1.0);
    let high = at(1.5);
    assert!(
        high.stunt < low.stunt && high.bend.squash <= 0.3,
        "{high:?}"
    );
    assert_eq!(high.bend.twist, [0.0; 2]);
}

/// Where the kinds of #524 start in [`super::connected::SPECIES`].
const NEW_KINDS: usize = 8;

/// Each of #524's kinds by its own row, with the wind, a slope and water all at once on each
/// side: fronds, hanging strands, buttress planks, knees and the bottle stay on the bent trunk.
#[test]
fn a_new_kind_stays_whole_in_full_wind_on_a_slope_over_water() {
    let ways = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]];
    let cases: Vec<(Kind, usize, usize)> = (super::connected::SPECIES[NEW_KINDS..].iter())
        .flat_map(|&kind| (0..4).flat_map(move |side| (0..3).map(move |age| (kind, side, age))))
        .collect();
    machine::par_map(&cases, 1, machine::threads(), |&(kind, side, age)| {
        let mut rise = [0.0; 4];
        rise[side] = 4.0;
        rise[(side + 2) % 4] = -4.0;
        let shaping = of(
            &kind.form().expect("a species").reacts,
            Surroundings {
                wind: ways[side],
                coast: true,
                water: ways[(side + 1) % 4],
                rise,
                ..open()
            },
        );
        grows_whole(
            kind,
            age,
            shaping,
            &format!("{kind:?} age {age} side {side}"),
        );
    });
}

/// A tree of `kind` of `age` as `shaping` has it keeps its reach, its shape budget and its trunk
/// in one piece.
fn grows_whole(kind: Kind, age: usize, shaping: Shaping, name: &str) {
    let dice = super::connected::dice_of_age(kind, age);
    let tree = Tree::new(
        [0.0, 2.0e6, 0.0],
        [0.0, 1.0, 0.0],
        kind,
        false,
        None,
        &mut super::connected::dice(dice),
        Extra::Placed(shaping, super::place::Stand::Plain, None),
    );
    assert!(
        tree.height <= UP_REACH && tree.width <= SIDE_REACH,
        "{name}: {} high, {} wide",
        tree.height / M,
        tree.width / M
    );
    // A willow's plain tree has more shapes than the others' most (its row's budget).
    let most = SHAPES_MOST.max(kind.form().expect("a species has a row").budget);
    assert!(tree.prims.len() < most, "{name}: {}", tree.prims.len());
    // Where a cluster hangs decides which of its rim the holes of `tree.rs` cut off: over
    // this many places one cut is larger than in `connected`'s trees, on wood all the same.
    super::connected::assert_whole_within(&tree, name, 1600);
}

/// Every reaction at its hardest, towards each side.
fn harsh() -> Vec<Surroundings> {
    let ways = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]];
    let mut out = Vec::new();
    for (side, way) in ways.into_iter().enumerate() {
        let mut behind = [0.0; 4];
        behind[(side + 2) % 4] = 1.0;
        let mut slope = [0.0; 4];
        slope[side] = 4.0;
        slope[(side + 2) % 4] = -4.0;
        let mut cliff = [0.0; 4];
        cliff[side] = -12.0;
        out.extend([
            // A forest's edge.
            Surroundings {
                crowd: behind,
                ..open()
            },
            Surroundings {
                water: way,
                rise: slope,
                ..open()
            },
            Surroundings {
                wind: way,
                coast: true,
                rise: cliff,
                ..open()
            },
            Surroundings {
                wind: way,
                line: 0.99,
                temperature: -20.0,
                ..open()
            },
            Surroundings {
                wind: way,
                line: 2.0,
                rise: slope,
                ..open()
            },
        ]);
    }
    out
}

#[test]
fn a_shaped_tree_keeps_its_reach_its_shape_budget_and_its_trunk_in_one_piece() {
    let willow = Reacts {
        water: 0.2,
        out: 3.0,
        ..REACTS
    };
    let cases: Vec<(Kind, usize, usize)> = (super::connected::SPECIES.into_iter())
        .flat_map(|kind| {
            (0..harsh().len()).flat_map(move |place| (0..3).map(move |age| (kind, place, age)))
        })
        .collect();
    machine::par_map(&cases, 1, machine::threads(), |&(kind, place, age)| {
        let around = harsh()[place];
        let k = if place % 2 == 0 {
            kind.form().expect("a species").reacts
        } else {
            willow
        };
        let name = format!("{kind:?} age {age} place {place}");
        grows_whole(kind, age, of(&k, around), &name);
    });
}

/// The most shapes of a shaped tree.
const SHAPES_MOST: usize = 4000;
