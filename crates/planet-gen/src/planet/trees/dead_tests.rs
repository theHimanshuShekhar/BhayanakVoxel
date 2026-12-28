//! What #527 asks of dead wood, very old trees, hollows, fire and storm.

use super::super::build::turn_pair;
use super::super::connected::{SPECIES, assert_whole_within};
use super::super::habit::Shaping;
use super::super::place::{Site, Stand, cube_of};
use super::super::tests::{box_at, texels_of};
use super::super::{Extra, Tree};
use super::*;
use crate::planet::tests::planet;
use std::collections::BTreeSet;

/// A tree of `kind` of the `i`th dice, alive or dead, on level ground at the top of a Planet.
fn tree(kind: Kind, i: u64, death: Option<Dead>) -> Tree {
    Tree::new(
        [0.0, 2.0e6, 0.0],
        [0.0, 1.0, 0.0],
        kind,
        false,
        None,
        &mut Dice {
            seed: 0x9137_55aa_1234_0001 ^ i.wrapping_mul(0x9e37_79b9_7f4a_7c15),
            cube: [i as i32, 7, 0],
            drawn: 5,
        },
        Extra::Placed(Shaping::even(0.5), Stand::Plain, death),
    )
}

const LYING: Dead = Dead::Fallen(Lie {
    way: [1.0, 0.0],
    long: 120.0,
    ends: [0.0, 0.0],
});

const STATES_OF_DEATH: [(&str, Dead); 3] = [
    ("standing", Dead::Standing),
    ("stump", Dead::Stump),
    ("fallen", LYING),
];

/// The most shapes of a dead tree of each state, and the most of them that are still drawn at
/// level 3 (80 cm Voxels). Without the twigs' fall a standing oak has hundreds.
const BUDGETS: [(usize, usize); 3] = [(200, 100), (70, 70), (24, 24)];

#[test]
fn a_dead_tree_is_wood_alone_within_its_level_bands_and_shape_budget() {
    let mut most = [(0usize, 0usize); 3];
    for kind in SPECIES.into_iter().filter(|&k| can_die(k)) {
        for i in 0..60 {
            let living = tree(kind, i, None);
            for (s, (name, death)) in STATES_OF_DEATH.into_iter().enumerate() {
                let t = tree(kind, i, Some(death));
                assert!(t.dead, "{kind:?} {name}");
                assert!(!t.prims.is_empty(), "{kind:?} {i} {name}: nothing is left");
                assert!(t.prims.iter().all(|p| !p.leaf), "{kind:?} {i} {name}");
                assert!(
                    t.prims.len() < living.prims.len(),
                    "{kind:?} {i} {name}: {} of {}",
                    t.prims.len(),
                    living.prims.len()
                );
                let far = t.prims.iter().filter(|p| p.shows(3)).count();
                most[s] = (most[s].0.max(t.prims.len()), most[s].1.max(far));
                // Something of it is there from a hundred metres.
                assert!(t.prims.iter().any(|p| p.shows(2)), "{kind:?} {i} {name}");
                if matches!(death, Dead::Stump) {
                    let high = highest(&t.prims);
                    assert!(
                        high <= STUMP_HIGH.1 + 1.0,
                        "{kind:?} {i}: a stump {high} high"
                    );
                }
            }
        }
    }
    eprintln!("dead trees: most shapes and most at level 3: {most:?}");
    for (s, (all, far)) in most.into_iter().enumerate() {
        let (budget, budget_far) = BUDGETS[s];
        assert!(all <= budget, "{}: {all} shapes", STATES_OF_DEATH[s].0);
        assert!(
            far <= budget_far,
            "{}: {far} at level 3",
            STATES_OF_DEATH[s].0
        );
    }
}

#[test]
fn dead_wood_is_in_one_piece() {
    let cases: Vec<(Kind, u64, usize)> = SPECIES
        .into_iter()
        .filter(|&k| can_die(k))
        .flat_map(|kind| (0..6).flat_map(move |i| (0..3).map(move |s| (kind, i, s))))
        .collect();
    machine::par_map(&cases, 1, machine::threads(), |&(kind, i, s)| {
        let (name, death) = STATES_OF_DEATH[s];
        let t = tree(kind, i, Some(death));
        assert_whole_within(&t, &format!("{kind:?} {i} {name}"), 0);
    });
}

#[test]
fn only_very_old_trees_are_broken_or_hollow_and_some_of_them_are() {
    let (mut old, mut broken, mut hollow, mut others) = (0, 0, 0, 0);
    for kind in SPECIES.into_iter().filter(|&k| k != Kind::Palm) {
        for i in 0..200u64 {
            // The dice of `species.rs`: a tenth are old.
            let mut peek = Dice {
                seed: 0x9137_55aa_1234_0001 ^ i.wrapping_mul(0x9e37_79b9_7f4a_7c15),
                cube: [i as i32, 7, 0],
                drawn: 5,
            };
            peek.between(SHELL);
            let is_old = peek.next() < 0.1;
            let t = tree(kind, i, None);
            if is_old {
                old += 1;
                broken += usize::from(t.broken);
                hollow += usize::from(t.hollow.is_some());
            } else {
                others += 1;
                assert!(!t.broken && t.hollow.is_none(), "{kind:?} {i}");
            }
        }
    }
    eprintln!("{old} old of {others} others: {broken} broken, {hollow} hollow");
    assert!(old > 100);
    let share = |n: usize| n as f64 / old as f64;
    assert!((0.3..0.7).contains(&share(broken)), "{broken} of {old}");
    assert!((0.03..0.4).contains(&share(hollow)), "{hollow} of {old}");
}

/// Whether the wood of `tree` has the Voxel of level 0 at the local point `l`.
fn wood_at(tree: &Tree, l: [f64; 3]) -> bool {
    let world = tree.world_of_local(l);
    tree.prims
        .iter()
        .any(|p| !p.leaf && tree.prim_has_at(p, l, world, 0, 1.0))
}

#[test]
fn a_hollow_is_air_within_walls_of_two_voxels_and_over_two_and_a_half_metres_a_room() {
    let (mut hollows, mut rooms) = (0, 0);
    for kind in [Kind::Oak, Kind::Beech, Kind::Baobab, Kind::Willow] {
        for i in 0..1500 {
            let t = tree(kind, i, None);
            let Some(h) = t.hollow else { continue };
            if hollows >= 8 && !h.is_room() {
                continue;
            }
            hollows += 1;
            let room = t.room();
            assert_eq!(room.is_some(), h.is_room(), "{kind:?} {i}");
            if let Some(room) = room {
                rooms += 1;
                assert!(room.radius >= 0.5 * ROOM_ACROSS - 6.0, "{room:?}");
                assert!(room.height >= 6.0, "{room:?}");
            }
            let [floor, roof, inner, door_top] = h.numbers();
            let [dx, dy] = h.door.map(f64::from);
            let mut z = floor + 1.0;
            while z < roof - 1.0 {
                let s = (z - floor) / (roof - floor);
                let mid: [f64; 2] = std::array::from_fn(|a| {
                    let (from, to) = (f64::from(h.mid[0][a]), f64::from(h.mid[1][a]));
                    from + (to - from) * s
                });
                let air = [mid[0], mid[1], z];
                assert!(!wood_at(&t, air), "{kind:?} {i}: wood inside at {z}");
                // Round the trunk in 24 steps of 15 degrees.
                let step = [0.965_925_826_289_068_3, 0.258_819_045_102_520_74];
                let mut way = [1.0, 0.0];
                for _ in 0..24 {
                    way = turn_pair(way, step);
                    let [x, y] = way;
                    // The door's side is open up to its top.
                    if z <= door_top + 1.0 && x * dx + y * dy > -0.2 {
                        continue;
                    }
                    for out in [0.6, 1.5] {
                        let q = inner + out;
                        let at = [mid[0] + x * q, mid[1] + y * q, z];
                        assert!(wood_at(&t, at), "{kind:?} {i}: a thin wall at {at:?}");
                    }
                }
                z += 3.0;
            }
            // The door is open from outside to the middle.
            let z = floor + 2.0;
            for step in 0..(2.0 * inner) as i32 {
                let q = f64::from(step);
                let at = [
                    f64::from(h.mid[0][0]) + dx * q,
                    f64::from(h.mid[0][1]) + dy * q,
                    z,
                ];
                assert!(!wood_at(&t, at), "{kind:?} {i}: the door at {at:?}");
            }
        }
    }
    eprintln!("{hollows} hollows, {rooms} rooms");
    assert!(hollows >= 8 && rooms >= 1, "{hollows} {rooms}");
}

/// The Tree sites of the box of `half` Voxels round the ground at `up`.
fn sites_round(up: [f64; 3], half: f64) -> Vec<Site> {
    let (low, high) = box_at(up, half);
    let cubes: BTreeSet<[i32; 3]> = planet()
        .plant_sites(low, high)
        .iter()
        .map(|s| s.anchor.map(|c| cube_of(c, SITE_CELL)))
        .collect();
    let cubes: Vec<_> = cubes.into_iter().collect();
    machine::par_map(&cubes, 8, machine::threads(), |&cube| {
        planet().plant_sites_in(Layer::Trees, cube, &mut detail::Cache::default())
    })
    .into_iter()
    .flatten()
    .filter(|s| (0..3).all(|a| (low[a]..=high[a]).contains(&s.spot.anchor[a])))
    .collect()
}

/// Of the trees of a Biome that can die: how many there are, the dead by state (standing,
/// fallen, stump), how many the Biome's share asks for, and those in storm gaps.
#[derive(Default, Debug)]
struct Share {
    trees: usize,
    dead: [usize; 3],
    asked: f64,
    storm: usize,
}

impl Share {
    fn of(&self) -> f64 {
        self.dead.iter().sum::<usize>() as f64 / self.trees.max(1) as f64
    }
}

fn share_in(name: &str) -> Share {
    let id = biomes::table().find(name).expect(name);
    let row = biomes::table().get(id);
    let mut share = Share::default();
    // Few trees stand in the Savanna: more of it is looked at, for a share to be measured.
    let looks = if name == "Savanna" { 160 } else { 10 };
    for up in texels_of(name, looks) {
        for site in sites_round(up, 640.0) {
            if site.spot.biome != id || !can_die(site.kind) {
                continue;
            }
            if planet().storm_gap(row, site.spot.anchor) {
                share.storm += 1;
                continue;
            }
            share.trees += 1;
            share.asked += dead_share(row, site.stand == Stand::Old, site.spot.temperature);
            if let Some(fate) = planet().fate(&site) {
                share.dead[match planet().dead_tree(&site, fate) {
                    Dead::Standing => 0,
                    Dead::Fallen(_) => 1,
                    Dead::Stump => 2,
                }] += 1;
            }
        }
    }
    eprintln!("{name}: {share:?}, {:.4} dead", share.of());
    share
}

#[test]
fn the_dead_wood_of_each_biome_is_its_share() {
    // The Biome, and the share of its forest trees that the plan asks for (a twentieth, twice
    // that in Wetlands, a fifth of it in dry lands; old forest and the tree line move it).
    for (name, plan) in [
        ("Temperate forest", 0.05),
        ("Jungle", 0.05),
        ("Boreal valley", 0.05),
        ("Wetlands", 0.1),
        ("Savanna", 0.01),
    ] {
        let share = share_in(name);
        assert!(share.trees > 400, "{name}: {share:?}");
        let asked = share.asked / share.trees as f64;
        // Four standard deviations of the draws.
        let spread = 4.0 * (asked * (1.0 - asked) / share.trees as f64).sqrt();
        assert!(
            (share.of() - asked).abs() <= spread,
            "{name}: {:.4} dead, {asked:.4} asked",
            share.of()
        );
        assert!(
            (0.6 * plan..=1.6 * plan).contains(&asked),
            "{name}: {asked:.4} asked, {plan} planned"
        );
    }
}

#[test]
fn the_dead_stand_lie_and_break_in_equal_shares_but_in_the_jungle_mostly_lie() {
    let mut even = [0usize; 3];
    for name in ["Temperate forest", "Wetlands", "Boreal valley"] {
        let share = share_in(name);
        for (sum, n) in even.iter_mut().zip(share.dead) {
            *sum += n;
        }
    }
    let all = even.iter().sum::<usize>() as f64;
    for (state, n) in even.into_iter().enumerate() {
        let part = n as f64 / all;
        assert!((0.2..0.47).contains(&part), "state {state}: {even:?}");
    }
    let jungle = share_in("Jungle").dead;
    assert!(jungle[1] > 2 * jungle[0], "{jungle:?}");
}

/// How far above the ground (below, when less than nothing) the local point `l` of `t` is, in
/// Voxels, and the ground's height over the sea.
fn above_ground(t: &Tree, l: [f64; 3]) -> (f64, f64) {
    let at = t.world_of_local(l);
    let ground = planet().ground_height(at);
    (distance(at) - planet().sea_radius() - ground, ground)
}

#[test]
fn a_fallen_trunk_rests_on_dry_ground_along_its_whole_length() {
    let mut fallen = Vec::new();
    for name in ["Temperate forest", "Wetlands", "Jungle", "Boreal valley"] {
        for up in texels_of(name, 8) {
            for site in sites_round(up, 640.0) {
                if let Some(fate @ Fate::Fallen { .. }) = planet().fate(&site)
                    && matches!(planet().dead_tree(&site, fate), Dead::Fallen(_))
                {
                    fallen.push(site);
                }
            }
        }
    }
    let step = (fallen.len() / 150).max(1);
    let (mut highest, mut lowest, mut trunks) = (f64::MIN, f64::MAX, 0);
    for site in fallen.into_iter().step_by(step) {
        let t = planet().grow(site, &mut detail::Cache::default());
        assert!(t.dead);
        trunks += 1;
        for p in t.prims.iter().filter(|p| p.trunk).filter_map(Piece::of) {
            let length = distance(minus(p.b, p.a));
            for k in 0..=(length / 4.0) as i32 {
                let s = (f64::from(k) * 4.0 / length.max(1.0)).min(1.0);
                let r = p.ra + (p.rb - p.ra) * s;
                let mid = [0, 1, 2].map(|a| p.a[a] + (p.b[a] - p.a[a]) * s);
                let (axis, ground) = above_ground(&t, mid);
                assert!(ground >= LAND_MIN, "over water at {mid:?}");
                highest = highest.max(axis - r);
                lowest = lowest.min(axis + r);
            }
        }
    }
    eprintln!(
        "{trunks} fallen trunks: the most air under one {highest:.1} Voxels, the least of one above the ground {lowest:.1}"
    );
    assert!(trunks > 50, "{trunks}");
    assert!(highest <= DIP + 3.0, "a floating trunk: {highest}");
    assert!(lowest >= 0.0, "a buried trunk: {lowest}");
}

#[test]
fn fire_scars_are_on_pines_and_the_savannas_trees_and_storm_gaps_are_small() {
    for name in ["Temperate forest", "Savanna", "Boreal valley", "Jungle"] {
        let id = biomes::table().find(name).expect(name);
        let (mut scarred, mut burnable, mut gaps, mut all) = (0, 0, 0, 0);
        for up in texels_of(name, 10) {
            for site in sites_round(up, 640.0) {
                if site.spot.biome != id {
                    continue;
                }
                let row = biomes::table().get(id);
                let burns = site.kind == Kind::Pine || (row.fire && site.kind.form().is_some());
                let scar = planet().scar(&site).is_some();
                assert!(burns || !scar, "{name}: a scarred {:?}", site.kind);
                burnable += usize::from(burns);
                scarred += usize::from(scar);
                gaps += usize::from(planet().storm_gap(row, site.spot.anchor));
                all += 1;
            }
        }
        eprintln!("{name}: {scarred} of {burnable} scarred, {gaps} of {all} in storm gaps");
        assert!(scarred * 2 <= burnable, "{name}");
        assert!(gaps * 25 <= all, "{name}: {gaps} of {all} in storm gaps");
        if name == "Savanna" {
            assert!(scarred * 20 >= burnable, "{name}: {scarred} of {burnable}");
        }
    }
}

#[test]
fn the_hollow_rooms_of_a_box_are_the_same_however_often_they_are_asked() {
    let mut found = 0;
    for up in texels_of("Savanna", 40) {
        let (low, high) = box_at(up, 640.0);
        let rooms = planet().hollow_rooms(low, high);
        if rooms.is_empty() {
            continue;
        }
        assert_eq!(planet().hollow_rooms(low, high), rooms);
        for room in &rooms {
            assert!((distance(room.door) - 1.0).abs() < 1e-6, "{room:?}");
        }
        found += rooms.len();
        if found >= 3 {
            break;
        }
    }
    eprintln!("{found} rooms");
}

#[test]
fn no_dead_wood_stands_or_lies_in_a_giants_or_a_mangroves_foot() {
    // The groves' redwoods, the lone giants of the Jungle's places and the mangroves of the
    // shores: every dead tree beside them is clear of their feet.
    let groves = planet().groves().iter().take(3).map(|g| (g.up, g.radius));
    let jungles = texels_of("Jungle", 6).into_iter().map(|up| (up, 80.0 * M));
    let shores = super::super::mangrove::tests::shores()
        .iter()
        .take(6)
        .map(|&up| (up, 40.0 * M));
    let (mut dead, mut spared, mut lying) = (0, 0, 0);
    for (up, half) in groves.chain(jungles).chain(shores) {
        let sites = sites_round(up, half);
        for site in &sites {
            let Some(fate) = planet().fate(site) else {
                spared += usize::from(planet().in_a_foot(&[site.spot.anchor]));
                continue;
            };
            dead += 1;
            let feet: Vec<([f64; 3], f64)> = great_round(site.spot.anchor);
            let clear = |p: [f64; 3]| {
                feet.iter()
                    .all(|&(at, foot)| beside(at, p) >= foot * M - 1.0)
            };
            assert!(
                clear(site.spot.anchor),
                "dead in a foot at {:?}",
                site.spot.anchor
            );
            let Dead::Fallen(lie) = planet().dead_tree(site, fate) else {
                continue;
            };
            lying += 1;
            let (ahead, aside) = tangents(site.spot.up);
            for i in 0..=16 {
                let s = (f64::from(i) / 16.0 - 0.5) * lie.long;
                let p: [f64; 3] = std::array::from_fn(|a| {
                    site.spot.anchor[a] + (ahead[a] * lie.way[0] + aside[a] * lie.way[1]) * s
                });
                assert!(clear(p), "lying across a foot at {p:?}");
            }
        }
    }
    assert!(dead > 0 && lying > 0, "{dead} dead, {lying} lying");
    // The rule does something: there are trees beside the great trunks.
    assert!(spared > 0, "no tree stands in a foot, of {dead} dead");
}

/// The giants and the mangroves round `at`, by what grows there.
fn great_round(at: [f64; 3]) -> Vec<([f64; 3], f64)> {
    let mut found = Vec::new();
    for layer in [Layer::Giants, Layer::Trees] {
        let cube = at.map(|c| cube_of(c, layer.cell()));
        let reach = (30.0 * M / f64::from(layer.cell())).ceil() as i32;
        for x in -reach..=reach {
            for y in -reach..=reach {
                for z in -reach..=reach {
                    let cube = [cube[0] + x, cube[1] + y, cube[2] + z];
                    let mut cache = detail::Cache::default();
                    for s in planet().plant_sites_in(layer, cube, &mut cache) {
                        let foot = match s.kind {
                            Kind::Redwood => REDWOOD_FOOT,
                            Kind::JungleGiant => JUNGLE_GIANT_FOOT,
                            Kind::Mangrove => MANGROVE_FOOT,
                            _ => continue,
                        };
                        found.push((s.spot.anchor, foot));
                    }
                }
            }
        }
    }
    found
}

#[test]
fn the_buttresses_of_a_giant_and_the_stilts_of_a_mangrove_stay_inside_their_foot() {
    for (kind, foot) in [
        (Kind::Redwood, REDWOOD_FOOT),
        (Kind::JungleGiant, JUNGLE_GIANT_FOOT),
        (Kind::Mangrove, MANGROVE_FOOT),
    ] {
        assert!(!can_die(kind));
        let mut wide = 0;
        for i in 0..6 {
            let t_of = tree(kind, i, None);
            // Round after round out from the foot's edge, over the first metre of the trunk.
            let out = |r: f64| {
                // Round the foot: the sides of a square, each point drawn in to the circle,
                // under a Voxel apart.
                let along = (2.0 * r).ceil() as u32;
                (0..=along).any(|a| {
                    let t = 2.0 * f64::from(a) / f64::from(along) - 1.0;
                    [[t, 1.0], [t, -1.0], [1.0, t], [-1.0, t]]
                        .iter()
                        .any(|&[x, y]| {
                            let k = r / (x * x + y * y).sqrt();
                            [0.0, 4.0, 10.0, 20.0]
                                .iter()
                                .any(|&h| wood_at(&t_of, [k * x, k * y, h]))
                        })
                })
            };
            for step in 0..10 {
                let r = foot * M + 4.0 * f64::from(step);
                assert!(!out(r), "{kind:?} {i} has wood {} m out", r / M);
            }
            wide += usize::from(out(0.35 * foot * M));
        }
        assert!(wide > 0, "{kind:?}: the foot of {foot} m is far too wide");
    }
}
