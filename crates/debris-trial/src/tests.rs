use crate::coarse::*;
use crate::graph::Graph;
use crate::grid::*;
use crate::search::*;

/// A floor at z 0..4, a column of 2×2 from it up to 60, and a second column beside it.
fn columns() -> Masks {
    let mut m = Masks::default();
    for x in 0..40 {
        for y in 0..40 {
            for z in 0..4 {
                m.set_voxel([x, y, z]);
            }
        }
    }
    for x in [10, 11, 30, 31] {
        for y in [10, 11] {
            for z in 4..60 {
                m.set_voxel([x, y, z]);
            }
        }
    }
    m
}

/// The ground is everything under z = 2: the floor test is on the distance from the centre, so
/// the world is moved out along z.
const OUT: i32 = 1 << 20;

fn moved(m: &Masks) -> Masks {
    let mut out = Masks::default();
    for c in m.sorted_coords() {
        for i in bits(&m.0[&c]) {
            let v = crate::scene::voxel(c, i);
            out.set_voxel([v[0], v[1], v[2] + OUT]);
        }
    }
    out
}

fn rules(conn: u8) -> Rules {
    Rules {
        conn,
        floor: Some(f64::from(OUT) + 2.0),
        scale: 1,
        budget: 1_000_000,
    }
}

fn cut(m: &mut Masks, x: [i32; 2], at: i32) -> Vec<[i32; 3]> {
    let mut out = Vec::new();
    for x in x {
        for y in [10, 11] {
            let v = [x, y, at + OUT];
            m.clear_voxel(v);
            out.push(v);
        }
    }
    out
}

const PLANS: [Plan; 4] = [
    Plan {
        down: false,
        smallest: false,
        last: false,
    },
    Plan {
        down: true,
        smallest: false,
        last: false,
    },
    Plan {
        down: false,
        smallest: true,
        last: true,
    },
    Plan {
        down: true,
        smallest: true,
        last: true,
    },
];

#[test]
fn a_cut_column_detaches_completely_and_the_other_stays() {
    for conn in [6, 26] {
        let mut m = moved(&columns());
        let removed = cut(&mut m, [10, 11], 20);
        let want = 4 * (60 - 21);
        let s = seeds(&mut m.clone_ref(), &removed, conn);
        let mut hashes = Vec::new();
        for plan in PLANS {
            let f = fronts(&mut m.clone_ref(), &s, rules(conn), plan);
            assert_eq!(f.loose(), want, "{}", f.summary());
            hashes.push(f.hash());
        }
        let f = voxel_flood(&mut m.clone_ref(), [10, 10, 30 + OUT], rules(conn));
        assert_eq!((f.loose(), f.hash()), (want, hashes[0]));
        let g = Graph::build(&m, rules(conn), 4);
        let f = g.search(&g.pieces_at(&s));
        assert_eq!((f.loose(), f.hash()), (want, hashes[0]));
        for threads in [1, 4, 8] {
            let mut seed = Masks::default();
            seed.set_voxel([10, 10, 30 + OUT]);
            let seed: Vec<_> = seed.0.into_iter().collect();
            let f = waves(
                &m,
                &seed,
                Rules {
                    floor: None,
                    ..rules(conn)
                },
                threads,
            );
            assert_eq!((f.visited, f.hash()), (want, hashes[0]));
        }
        assert!(hashes.iter().all(|&h| h == hashes[0]));
    }
}

#[test]
fn a_column_that_is_still_attached_does_not_detach() {
    for conn in [6, 26] {
        let mut m = moved(&columns());
        // One Voxel of the four is cut.
        let removed = vec![[10, 10, 20 + OUT]];
        m.clear_voxel(removed[0]);
        let s = seeds(&mut m.clone_ref(), &removed, conn);
        for plan in PLANS {
            let f = fronts(&mut m.clone_ref(), &s, rules(conn), plan);
            assert_eq!(f.loose(), 0, "{}", f.summary());
        }
        let g = Graph::build(&m, rules(conn), 4);
        assert_eq!(g.search(&g.pieces_at(&s)).loose(), 0);
        let f = voxel_flood(&mut m.clone_ref(), [10, 11, 30 + OUT], rules(conn));
        assert_eq!(f.loose(), 0);
    }
}

#[test]
fn a_corner_joins_with_26_neighbours_only() {
    let mut m = moved(&columns());
    // The column is cut, and one Voxel is put back that touches both ends by an edge.
    let removed = cut(&mut m, [10, 11], 20);
    m.set_voxel([9, 10, 20 + OUT]);
    // With faces only, the Voxel put back floats too.
    for (conn, loose) in [(26, 0), (6, 4 * 39 + 1)] {
        let s = seeds(&mut m.clone_ref(), &removed, conn);
        let f = fronts(&mut m.clone_ref(), &s, rules(conn), PLANS[3]);
        assert_eq!(f.loose(), loose, "{conn}: {}", f.summary());
    }
}

#[test]
fn spill_and_dilate_agree_with_the_voxel_rules() {
    // Random masks: the brick-of-bits flood finds what the Voxel flood finds.
    let mut state = 0x1234_5678_9abc_def0u64;
    let mut random = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for round in 0..40 {
        let mut m = Masks::default();
        for x in 0..24 {
            for y in 0..24 {
                for z in 0..24 {
                    if random() % 100 < 12 + round {
                        m.set_voxel([x, y, z]);
                    }
                }
            }
        }
        let start = [12, 12, 12];
        m.set_voxel(start);
        for conn in [6, 26] {
            let r = Rules {
                conn,
                floor: None,
                scale: 1,
                budget: u64::MAX >> 1,
            };
            let a = voxel_flood(&mut m.clone_ref(), start, r);
            let mut seed = Masks::default();
            seed.set_voxel(start);
            let seed: Vec<_> = seed.0.into_iter().collect();
            let b = fronts(&mut m.clone_ref(), &seed, r, PLANS[0]);
            let c = waves(&m, &seed, r, 4);
            let g = Graph::build(&m, r, 4);
            let d = g.search(&g.pieces_at(&seed));
            assert_eq!(a.visited, b.visited, "round {round}, {conn}");
            assert_eq!(a.hash(), b.hash());
            assert_eq!(a.hash(), c.hash());
            assert_eq!(a.hash(), d.hash());
        }
    }
}

#[test]
fn a_coarse_cell_holds_its_voxels() {
    let mut m = Masks::default();
    m.set_voxel([0, 0, 0]);
    m.set_voxel([17, 1, 1]);
    for factor in [2, 4] {
        let any = downsample(&m, factor, Fill::Any, 4);
        assert_eq!(any.voxels(), 2);
        assert_eq!(downsample(&m, factor, Fill::Half, 4).voxels(), 0);
        let cells: Vec<_> = any.0.iter().map(|(c, m)| (*c, *m)).collect();
        assert_eq!(write_back(&m, &cells, factor).voxels(), 2);
    }
}
