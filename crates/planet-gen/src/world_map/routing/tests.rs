use std::collections::VecDeque;

use super::*;

const SEED: u64 = 0xB4A7_A9AC;
const RADIUS: i32 = 40_000;

/// A share that makes every round of two or more texels take the crew, in pieces of a few
/// texels: the parallel branch of `rounds` and `rounds_back` on a map that is small.
const SMALL: Share = Share { from: 2, piece: 3 };

/// The integer drainage areas of `elevation` by a plain queue on one thread: the texels nothing
/// drains into first, each texel adds its share to the lower neighbours it waits on (or all of it
/// to its way across a flat), and the last of a texel's donors puts it on the queue. No rounds,
/// no crew, no atomics: what the rounds must give whatever the threads.
fn areas_by_a_queue(elevation: &[i16], size: u32, weights: &[u32]) -> Vec<u32> {
    let grid = Grid::new(size);
    let count = grid.count();
    let h: Vec<i32> = elevation.iter().map(|&e| i32::from(e)).collect();
    let mut surface = vec![0; count];
    let scratch = Scratch::new(count);
    fill(&h, grid, 1, &scratch, &mut surface, false);
    let mut forest = vec![NONE; count];
    receivers(&surface, grid, 1, &mut forest);
    let units = area_units(weights);
    let mut area: Vec<u32> = (0..count)
        .map(|k| u32::from(units[k % weights.len()]))
        .collect();
    let mut waiting = vec![0u32; count];
    for t in 0..count {
        if surface[t] < 0 {
            continue;
        }
        for &n in &grid.neighbours(t) {
            if n != NONE
                && surface[n as usize] >= 0
                && (surface[n as usize] > surface[t]
                    || (forest[n as usize] == t as u32 && surface[n as usize] == surface[t]))
            {
                waiting[t] += 1;
            }
        }
    }
    let mut queue: VecDeque<usize> = (0..count)
        .filter(|&t| surface[t] >= 0 && waiting[t] == 0)
        .collect();
    while let Some(t) = queue.pop_front() {
        let around = grid.neighbours(t);
        let mine = area[t];
        let mut give = |n: u32, share: u32, queue: &mut VecDeque<usize>| {
            if surface[n as usize] < 0 {
                return;
            }
            area[n as usize] += ((u64::from(mine) * u64::from(share)) >> 16) as u32;
            waiting[n as usize] -= 1;
            if waiting[n as usize] == 0 {
                queue.push_back(n as usize);
            }
        };
        match shares(&surface, &around, surface[t]) {
            Some(parts) => {
                for (slot, &n) in around.iter().enumerate() {
                    if n != NONE && surface[n as usize] < surface[t] {
                        give(n, parts[slot], &mut queue);
                    }
                }
            }
            None => {
                if forest[t] != NONE {
                    give(forest[t], 65536, &mut queue);
                }
            }
        }
    }
    area
}

fn fields(size: u32) -> Vec<(&'static str, Vec<i16>)> {
    let count = 6 * (size as usize).pow(2);
    // The land that the landform model makes, the long rounds of a ramp that runs across the
    // faces, a flat plain with one pit (the flat's way across it, round after round), and a
    // checkerboard of two heights (a first round of half the texels).
    let land = super::super::landform::build(SEED, size, RADIUS, 3)
        .0
        .elevation;
    let ramp: Vec<i16> = (0..count).map(|k| ((k % 9_000) as i16) / 3 - 100).collect();
    let mut pit = vec![5i16; count];
    pit[count / 2] = -50;
    let board: Vec<i16> = (0..count)
        .map(|k| {
            if (k + k / size as usize).is_multiple_of(2) {
                40
            } else {
                10
            }
        })
        .collect();
    vec![
        ("land", land),
        ("ramp", ramp),
        ("pit", pit),
        ("board", board),
    ]
}

#[test]
fn the_rounds_give_the_integer_areas_of_a_queue_on_any_number_of_threads() {
    let size = 32;
    let weights = super::super::area_weights(size, 2);
    for (name, elevation) in fields(size) {
        let want = hash_areas(elevation.len(), 1, {
            let areas = areas_by_a_queue(&elevation, size, &weights);
            move |k| areas[k]
        });
        for threads in [1, 2, 64] {
            for share in [Share::DEFAULT, SMALL, Share { from: 1, piece: 1 }] {
                let routed = route_with(&elevation, size, &weights, threads, share);
                assert_eq!(
                    routed.stats.area_hash, want,
                    "{name}: {threads} threads, {share:?}"
                );
            }
        }
    }
}

#[test]
fn the_routing_is_the_same_at_1_2_and_64_threads_with_every_round_shared() {
    let size = 32;
    let weights = super::super::area_weights(size, 2);
    for (name, elevation) in fields(size) {
        let first = route_with(&elevation, size, &weights, 1, Share::DEFAULT);
        for threads in [1, 2, 64] {
            for share in [SMALL, Share { from: 1, piece: 1 }] {
                let again = route_with(&elevation, size, &weights, threads, share);
                let what = format!("{name}: {threads} threads, {share:?}");
                assert_eq!(first.stats, again.stats, "{what}");
                assert_eq!(first.receiver, again.receiver, "{what}");
                assert_eq!(first.flow, again.flow, "{what}");
                assert_eq!(first.drainage, again.drainage, "{what}");
                assert_eq!(first.lake, again.lake, "{what}");
            }
        }
    }
}

#[test]
fn the_big_rounds_of_a_map_over_the_threshold_are_shared_with_no_help_from_the_test() {
    // A checkerboard of land and sea: every land texel has the sea as its neighbours on its face
    // and no land lower than it, so it drains straight into the sea and the first round is every
    // land texel, half the 98 304, which is over `Share::DEFAULT.from` and takes the crew. (A
    // board of two land heights does not: its low squares are pits that fill, and its rounds stay
    // small, #291's review.)
    let size = 128;
    let count = 6 * (size as usize).pow(2);
    let weights = super::super::area_weights(size, 2);
    let board: Vec<i16> = (0..count)
        .map(|k| {
            if (k + k / size as usize).is_multiple_of(2) {
                40
            } else {
                -10
            }
        })
        .collect();
    let land = board.iter().filter(|&&h| h >= 0).count();
    assert!(land > Share::DEFAULT.from);
    let one = route_with(&board, size, &weights, 1, Share::DEFAULT);
    // No lakes and no sinks: every land texel drains into the sea in the first round.
    assert_eq!(
        (one.stats.lakes, one.stats.sinks),
        (0, 0),
        "{:?}",
        one.stats
    );
    for threads in [2, 4, 8] {
        let again = route_with(&board, size, &weights, threads, Share::DEFAULT);
        assert_eq!(one.stats, again.stats, "{threads} threads");
        assert_eq!(one.receiver, again.receiver, "{threads} threads");
        assert_eq!(one.drainage, again.drainage, "{threads} threads");
    }
}

#[test]
fn rounds_walk_the_same_texels_on_any_threads_and_back_in_the_order_of_the_rounds() {
    // A chain of 40 rounds, each node pushing the next two: round `k` is `2^k`-ish wide, cut at
    // a size the crew shares, and the walk back sees a round only after the rounds after it.
    for threads in [1, 2, 64] {
        let order = RwLock::new(vec![0u32]);
        let bounds = rounds(&order, true, 1 << 14, threads, SMALL, |t, next| {
            if t < 4095 {
                next.push(2 * t + 1);
                next.push(2 * t + 2);
            }
        });
        let mut sorted = read(&order).clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..8191).collect::<Vec<u32>>(), "{threads} threads");
        assert_eq!(bounds.len(), 14, "{threads} threads");
        let seen = Mutex::new(Vec::new());
        rounds_back(&order, &bounds, threads, SMALL, |t| held(&seen).push(t));
        let seen = seen.into_inner().expect("no panic");
        let depth = |t: u32| (t + 1).ilog2();
        assert!(
            seen.windows(2).all(|w| depth(w[0]) >= depth(w[1])),
            "{threads} threads: the rounds go from the last to the first"
        );
        assert_eq!(seen.len(), 8191);
    }
}

#[test]
fn on_a_map_with_no_sea_the_water_drains_to_the_lowest_pit_not_the_lowest_texel() {
    // Two pits in a plain of 50, the one with the lower texel index the higher: the lowest pit (by
    // height) is the root, so its water stays at its own height, and the other fills.
    let size = 16;
    let count = 6 * (size as usize).pow(2);
    let mut heights = vec![50i32; count];
    let (high_pit, low_pit) = (300, 900);
    heights[high_pit] = 20;
    heights[low_pit] = 5;
    let grid = Grid::new(size);
    let (mut surface, scratch) = (vec![0; count], Scratch::new(count));
    fill(&heights, grid, 2, &scratch, &mut surface, false);
    assert_eq!(
        surface[low_pit], 5,
        "the lowest pit is the root: no water over it"
    );
    assert!(surface[high_pit] > 20, "the other pit is filled");
}
