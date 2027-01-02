//! #695: the faster generator method and the felling job. These read the world map (see
//! `run-695.sh` for `BHAYANAK_CACHE_DIR`), and build it when it is not there.

use crate::fall::Under;
use crate::fast;
use crate::grid::*;
use crate::job::{self, Body, Job, Outcome};
use crate::scene::*;
use crate::shapes::{self, Sums};
use crate::trial695::{Setup, body_hash, setup};
use brick_store::{BrickCoord, Material};
use planet_gen::planet::Planet;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

static PLANET: LazyLock<Arc<Planet>> = LazyLock::new(|| Arc::new(planet()));

#[test]
fn the_new_method_gives_the_old_methods_voxels_at_1_2_and_4_threads() {
    for which in ["lone", "forest"] {
        let (giant, site) = pick(&PLANET, which);
        let tree = PLANET.proto_tree(giant, site.anchor).expect("the tree");
        let claims = fast::claim_all(&tree, &fast::near(&tree, 1), 1);
        let c = fast::compare(&tree, &claims, 2);
        assert!(c.old > 100_000, "{which}: {} Voxels", c.old);
        assert_eq!((c.new, c.differing_bricks), (c.old, 0), "{which}");
        for threads in [2, 4] {
            let again = fast::claim_all(&tree, &fast::near(&tree, threads), threads);
            assert_eq!(
                fast::hash(&again),
                fast::hash(&claims),
                "{which}, {threads}"
            );
        }
    }
}

fn run(s: &mut Setup) -> job::Report {
    job::run(PLANET.clone(), &mut s.ground, s.spec, Duration::ZERO)
}

fn felled(s: &mut Setup) -> (Body, job::Counts) {
    let r = run(s);
    match r.outcome {
        Outcome::Falls(body) => (body, r.counts),
        Outcome::Held => panic!("held"),
    }
}

/// Every Voxel of the body, sorted by brick.
fn voxels(body: &Body) -> Vec<([i32; 3], Material)> {
    let mut coords: Vec<_> = body.bricks.keys().copied().collect();
    coords.sort_unstable();
    let mut out = Vec::new();
    for c in coords {
        let brick = &body.bricks[&c];
        for i in bits(&brick.solid_mask()) {
            let local = [i as u8 & 7, (i >> 3) as u8 & 7, (i >> 6) as u8];
            out.push((voxel(c, i), brick.get(local).expect("solid")));
        }
    }
    out
}

fn recount(s: &Setup, body: &Body) -> Sums {
    let origin = shapes::origin(&s.frame);
    let mut sums = Sums::default();
    for (v, m) in voxels(body) {
        sums.add(v, origin, is_leaf(m), 1);
    }
    sums
}

/// The ground's bricks that the body came out of.
fn ground_hash(s: &Setup, body: &Body) -> u64 {
    let mut coords: Vec<_> = body.bricks.keys().copied().collect();
    coords.sort_unstable();
    coords.iter().fold(0u64, |h, &c| {
        let brick = s.ground.brick(c).map_or(0, |b| b.content_hash());
        (h ^ brick).wrapping_mul(0x100_0000_01b3)
    })
}

#[test]
fn the_job_is_the_same_with_1_2_and_4_workers_and_mass_is_the_voxels_sum() {
    let mut first = None;
    for workers in [1, 2, 4] {
        let mut s = setup(&PLANET, "forest", workers, true);
        let (body, counts) = felled(&mut s);
        // 343 limbs and 4 pieces round the butt, as the shape runs make it.
        assert_eq!(body.parts.len(), 347, "{workers} workers");
        let shape = format!("{:?}", body.parts);
        let got = (body_hash(&body), ground_hash(&s, &body), body.sums, shape);
        assert_eq!(
            *first.get_or_insert_with(|| got.clone()),
            got,
            "{workers} workers"
        );
        assert_eq!(recount(&s, &body), body.sums);
        assert_eq!((body.sums.wood + body.sums.leaf) as u64, counts.loose);
        let per = 1.0 / (M * M * M);
        let kg = (body.sums.wood as f64 * 500.0 + body.sums.leaf as f64 * 25.0) * per;
        assert!((body.sums.kg() - kg).abs() < 1e-6);
        assert!((f64::from(body.sums.mass(&s.frame).mass()) - kg).abs() < kg * 1e-5);
        // The tree has left the ground.
        for (v, _) in voxels(&body) {
            assert_eq!(s.ground.material(v), None);
        }
    }
}

#[test]
fn a_tree_that_is_not_cut_through_stays_and_the_ground_is_untouched() {
    let mut s = setup(&PLANET, "forest", 2, false);
    let hash = s.ground.store.content_hash();
    assert!(matches!(run(&mut s).outcome, Outcome::Held));
    assert_eq!(s.ground.store.content_hash(), hash);
}

#[test]
fn edits_during_the_job_reach_the_body_or_the_ground() {
    let mut reference = setup(&PLANET, "forest", 2, true);
    let (whole, _) = felled(&mut reference);
    let all = voxels(&whole);
    let wood: Vec<[i32; 3]> = all
        .iter()
        .filter(|(_, m)| !is_leaf(*m))
        .map(|&(v, _)| v)
        .collect();
    let (chopped, early) = (wood[0], wood[1]);
    // Somewhere empty in a brick that the tree is in.
    let empty = all
        .iter()
        .flat_map(|&(v, _)| {
            let base = v.map(|c| c.div_euclid(8) * 8);
            (0..512).map(move |i| voxel(base.map(|c| c / 8), i))
        })
        .find(|&v| reference.ground.material(v).is_none() && all.iter().all(|a| a.0 != v))
        .expect("an empty place");
    let stone = {
        let under = reference.frame.point([0.0, 0.0, -20.0]);
        let v = under.map(|c| c.floor() as i32);
        let brick = PLANET.brick(BrickCoord(v.map(|c| c.div_euclid(8))));
        brick
            .get(v.map(|c| c.rem_euclid(8) as u8))
            .expect("ground under the tree")
    };

    let mut s = setup(&PLANET, "forest", 2, true);
    let mut job = Job::new(PLANET.clone(), s.spec);
    // Before anything is known of the tree: held back.
    assert!(job.edit(&mut s.ground, early, None));
    while job.stage() == "grow" {
        assert!(job.tick(&mut s.ground).is_none());
        std::thread::yield_now();
    }
    assert!(
        job.edit(&mut s.ground, chopped, None),
        "the tree's own waits"
    );
    assert!(
        s.ground.material(chopped).is_some(),
        "and it is still there to see"
    );
    assert!(
        !job.edit(&mut s.ground, empty, Some(stone)),
        "others do not"
    );
    assert_eq!(s.ground.material(empty), Some(stone));
    let body = loop {
        if let Some(outcome) = job.tick(&mut s.ground) {
            let Outcome::Falls(body) = outcome else {
                panic!("held");
            };
            break body;
        }
        std::thread::yield_now();
    };
    while !s.ground.fold(Duration::MAX) {}
    assert_eq!(s.ground.material(empty), Some(stone), "survives the swap");
    assert_eq!(s.ground.material(chopped), None);
    assert_eq!(s.ground.material(early), None);
    assert!(job.counts.rebuilt >= 1);
    let left = voxels(&body);
    assert_eq!(left.len(), all.len() - 2);
    assert!(left.iter().all(|(v, _)| *v != chopped && *v != early));
    assert_eq!(recount(&s, &body), body.sums);
}

/// A tree whose neighbour holds places inside it: the job must not drop the limbs behind them.
#[test]
fn a_limb_behind_a_neighbours_places_goes_with_the_tree() {
    let planet = &*PLANET;
    let mut s = setup(planet, "held:62", 2, true);
    let terrain = planet.as_ref().clone().without_plants();
    let site = crate::held695::trees(planet, 100)[62];
    let measured = crate::held695::one(planet, &terrain, &site);
    assert!(measured.held, "the row is a held tree");
    assert!(!measured.through_held);
    // A flood of the tree's own Voxels alone leaves more behind.
    assert!(measured.through_left < measured.leftover);
    let counts = run(&mut s).counts;
    assert_eq!(counts.leftover, measured.through_left);
    println!(
        "left over: {} with the rule, {} without",
        counts.leftover, measured.leftover
    );
}

/// No limb at rest may be more than [`crate::fall::UNDER`] (20 cm) under the ground straight below it, nor
/// inside the real ground's Voxels.
#[test]
fn no_limb_rests_more_than_20_cm_under_the_ground() {
    for which in ["lone", "forest"] {
        // As it rests, and moved 1 m down, to show that the check sees a sunk limb.
        let under =
            crate::trial695::rest_under(&PLANET, which, &[0.0, 1.0]).expect("comes to rest");
        let (rests, sunk) = (&under[0], &under[1]);
        assert_eq!(Under::over(&rests.deepest), 0, "{which}: {rests}");
        assert_eq!(Under::over(&rests.in_voxels), 0, "{which}: {rests}");
        assert!(Under::over(&sunk.deepest) > 0, "{which}: {sunk}");
    }
}
