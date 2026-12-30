//! That a species' tree hangs together in its Voxels (#522): the wood is one piece, and no clump
//! of leaves hangs free of it.

use super::habit::Shaping;
use super::place::Stand;
use super::*;

const WOOD: u8 = 1;
const LEAF: u8 = 2;

/// A tree's Voxels of one level in its own frame.
struct Grid {
    dims: [usize; 3],
    cells: Vec<u8>,
}

/// The Voxels of those of `tree`'s shapes that `keep`.
fn grid(tree: &Tree, level: u8, keep: impl Fn(&Prim) -> bool) -> Grid {
    let size = f64::from(1u32 << level);
    let (mut low, mut high) = ([i64::MAX; 3], [i64::MIN; 3]);
    let box_of = |prim: &Prim| {
        let (c, r) = prim.sphere();
        // Wood is at least half a Voxel in radius.
        let r = r + size;
        let lo: [i64; 3] = std::array::from_fn(|a| ((c[a] - r) / size).floor() as i64);
        let hi: [i64; 3] = std::array::from_fn(|a| ((c[a] + r) / size).ceil() as i64);
        (lo, hi)
    };
    for prim in tree.prims.iter().filter(|p| p.shows(level) && keep(p)) {
        let (lo, hi) = box_of(prim);
        for a in 0..3 {
            low[a] = low[a].min(lo[a]);
            high[a] = high[a].max(hi[a]);
        }
    }
    let dims: [usize; 3] = std::array::from_fn(|a| (high[a] - low[a] + 1) as usize);
    let mut cells = vec![0u8; dims[0] * dims[1] * dims[2]];
    for leaf in [false, true] {
        for prim in (tree.prims.iter()).filter(|p| p.leaf == leaf && p.shows(level) && keep(p)) {
            let (lo, hi) = box_of(prim);
            for z in lo[2]..=hi[2] {
                for y in lo[1]..=hi[1] {
                    for x in lo[0]..=hi[0] {
                        let at = [x, y, z];
                        let k: [usize; 3] = std::array::from_fn(|a| (at[a] - low[a]) as usize);
                        let i = k[0] + dims[0] * (k[1] + dims[1] * k[2]);
                        if cells[i] != 0 {
                            continue;
                        }
                        let l = at.map(|v| (v as f64 + 0.5) * size);
                        if tree.prim_has_at(prim, l, tree.world_of_local(l), level, size) {
                            cells[i] = if leaf { LEAF } else { WOOD };
                        }
                    }
                }
            }
        }
    }
    Grid { dims, cells }
}

/// The wood and leaf Voxels of each piece of those of `cells` that `takes`, Voxels that share a
/// face, an edge or a corner being of one piece.
fn pieces(grid: &Grid, takes: impl Fn(u8) -> bool) -> Vec<[usize; 2]> {
    let [dx, dy, dz] = grid.dims;
    let mut seen = vec![false; grid.cells.len()];
    let mut found = Vec::new();
    let mut stack = Vec::new();
    for start in 0..grid.cells.len() {
        if seen[start] || !takes(grid.cells[start]) {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let mut count = [0usize; 2];
        while let Some(i) = stack.pop() {
            count[usize::from(grid.cells[i] == LEAF)] += 1;
            let (x, y, z) = (i % dx, i / dx % dy, i / (dx * dy));
            for nz in z.saturating_sub(1)..(z + 2).min(dz) {
                for ny in y.saturating_sub(1)..(y + 2).min(dy) {
                    for nx in x.saturating_sub(1)..(x + 2).min(dx) {
                        let j = nx + dx * (ny + dy * nz);
                        if !seen[j] && takes(grid.cells[j]) {
                            seen[j] = true;
                            stack.push(j);
                        }
                    }
                }
            }
        }
        found.push(count);
    }
    found
}

/// What hangs free in one tree.
#[derive(Clone, Copy, Default)]
struct Loose {
    /// The pieces of the wood beyond the first, and their Voxels.
    wood: (usize, usize),
    /// The pieces of leaf with no wood of at least [`CLUMP`] Voxels, their Voxels, and the most
    /// in one.
    clumps: (usize, usize, usize),
    /// Every leaf Voxel in a piece with no wood, and every leaf Voxel.
    leaf: (usize, usize),
}

/// The least Voxels of a piece that reads as a clump and not as a speck (a 20 cm cube of level 0).
const CLUMP: usize = 64;

fn loose(tree: &Tree, level: u8) -> Loose {
    let grid = grid(tree, level, |_| true);
    let mut wood = pieces(&grid, |c| c == WOOD);
    wood.sort_by_key(|p| std::cmp::Reverse(p[0]));
    let mut out = Loose {
        wood: (
            wood.len().saturating_sub(1),
            wood.iter().skip(1).map(|p| p[0]).sum(),
        ),
        ..Loose::default()
    };
    let clump = (CLUMP >> (3 * level)).max(2);
    for [wood, leaf] in pieces(&grid, |c| c != 0) {
        out.leaf.1 += leaf;
        if wood == 0 {
            out.leaf.0 += leaf;
            if leaf >= clump {
                out.clumps.0 += 1;
                out.clumps.1 += leaf;
                out.clumps.2 = out.clumps.2.max(leaf);
            }
        }
    }
    out
}

pub(super) fn dice(i: u64) -> Dice {
    Dice {
        seed: 0x9137_55aa_1234_0001 ^ i.wrapping_mul(0x9e37_79b9_7f4a_7c15),
        cube: [i as i32, 7, 0],
        drawn: 5,
    }
}

/// The first dice of a tree of `kind` of `age`.
pub(super) fn dice_of_age(kind: Kind, age: usize) -> u64 {
    (0..10_000)
        .find(|&i| tree_of(kind, 0.0, i).1 == age)
        .expect("a tree of each age")
}

/// A tree of `kind` with the dice of `i`, and its age: 0 young, 1 grown, 2 old.
fn tree_of(kind: Kind, crowd: f64, i: u64) -> (Tree, usize) {
    let mut peek = dice(i);
    peek.between(SHELL);
    let pick = peek.next();
    // The shares of `species.rs`: a tenth old, a fifth young.
    let age = if pick < 0.1 {
        2
    } else if pick < 0.3 {
        0
    } else {
        1
    };
    let tree = Tree::new(
        [0.0, 2.0e6, 0.0],
        [0.0, 1.0, 0.0],
        kind,
        false,
        None,
        &mut dice(i),
        Extra::Placed(Shaping::even(crowd), Stand::Plain, None),
    );
    (tree, age)
}

/// The first `n` dice of each age.
fn cases(kind: Kind, crowd: f64, n: usize) -> Vec<(u64, usize)> {
    let mut have = [0; 3];
    let mut out = Vec::new();
    for i in 0..10_000u64 {
        let age = tree_of(kind, crowd, i).1;
        if have[age] < n {
            have[age] += 1;
            out.push((i, age));
        }
        if have == [n; 3] {
            break;
        }
    }
    out
}

pub(super) const SPECIES: [Kind; 19] = [
    Kind::Oak,
    Kind::Maple,
    Kind::Birch,
    Kind::Beech,
    Kind::Pine,
    Kind::Spruce,
    Kind::Fir,
    Kind::Larch,
    Kind::Willow,
    Kind::Poplar,
    Kind::Cherry,
    Kind::SwampCypress,
    Kind::ColumnCypress,
    Kind::Acacia,
    Kind::Baobab,
    Kind::JungleTree,
    Kind::SmallJungleTree,
    Kind::Palm,
    Kind::Mangrove,
];

/// The most leaf Voxels of a level 0 tree in a hundred with no wood in their piece, and the most
/// in one such piece: what the holes of `tree.rs` cut off a cluster's rim.
const FREE_LEAF: f64 = 1.5;
const FREE_CLUMP: usize = 1200;

#[test]
fn a_species_trunk_is_one_piece_and_its_leaves_hang_on_its_wood() {
    let trees: Vec<(Kind, f64, u64, usize)> = (SPECIES.into_iter())
        .flat_map(|kind| [0.0, 1.0].map(|crowd| (kind, crowd)))
        .flat_map(|(kind, crowd)| {
            (cases(kind, crowd, 1).into_iter()).map(move |(i, age)| (kind, crowd, i, age))
        })
        .collect();
    machine::par_map(&trees, 1, machine::threads(), |&(kind, crowd, i, age)| {
        assert_whole(
            &tree_of(kind, crowd, i).0,
            &format!("{kind:?} age {age} crowd {crowd}"),
        );
    });
}

/// The trunk is one piece at every level, no wood hangs free, and next to no leaf does.
pub(super) fn assert_whole(tree: &Tree, name: &str) {
    assert_whole_within(tree, name, FREE_CLUMP);
}

/// [`assert_whole`] with a hanging clump of up to `clump` Voxels.
pub(super) fn assert_whole_within(tree: &Tree, name: &str, clump: usize) {
    for level in 0..3 {
        let trunk = pieces(&grid(tree, level, |p| p.trunk), |c| c == WOOD);
        assert_eq!(
            trunk.len(),
            1,
            "{name}: the trunk at level {level}: {trunk:?}"
        );
    }
    let found = loose(tree, 0);
    assert_eq!(found.wood, (0, 0), "{name}: loose pieces of wood");
    let share = 100.0 * found.leaf.0 as f64 / found.leaf.1.max(1) as f64;
    assert!(
        share <= FREE_LEAF,
        "{name}: {share:.2}% of the leaf hangs free"
    );
    assert!(
        found.clumps.2 <= clump,
        "{name}: a clump of {} Voxels hangs free",
        found.clumps.2
    );
}

/// The middle storey's young trees (#435) hang together as the grown ones do, with no clump of a
/// size to be seen floating.
#[test]
fn a_young_tree_of_the_middle_storey_hangs_together() {
    let trees: Vec<(Kind, u64)> = (SPECIES.into_iter())
        .flat_map(|kind| (0..6).map(move |i| (kind, i)))
        .collect();
    machine::par_map(&trees, 1, machine::threads(), |&(kind, i)| {
        let tree = Tree::new(
            [0.0, 2.0e6, 0.0],
            [0.0, 1.0, 0.0],
            kind,
            false,
            None,
            &mut dice(i),
            Extra::Placed(Shaping::even(1.0), Stand::Under, None),
        );
        assert_whole_within(&tree, &format!("young {kind:?} {i}"), CLUMP);
    });
}

/// An acacia's pads stand clear above its bole: at level 3 (40 cm Voxels, the savanna from
/// 500 m) its limbs must still be there, or the pads float.
#[test]
fn an_acacias_pads_stay_on_its_limbs_from_far_off() {
    for crowd in [0.0, 1.0] {
        let (mut free, mut all) = (0, 0);
        for (i, _) in cases(Kind::Acacia, crowd, 4) {
            let found = loose(&tree_of(Kind::Acacia, crowd, i).0, 3);
            free += found.leaf.0;
            all += found.leaf.1;
        }
        assert!(
            free * 20 <= all,
            "crowd {crowd}: {free} of {all} leaf Voxels hang free"
        );
    }
}

/// `cargo nextest run -p planet-gen --release --run-ignored only --no-capture print_what_hangs`
#[test]
#[ignore = "prints a measurement"]
fn print_what_hangs_free() {
    for level in [0, 1] {
        for kind in SPECIES {
            for crowd in [0.0, 1.0] {
                let cases = cases(kind, crowd, 4);
                let found = machine::par_map(&cases, 1, machine::threads(), |&(i, age)| {
                    (age, loose(&tree_of(kind, crowd, i).0, level))
                });
                for (age, name) in ["young", "grown", "old"].iter().enumerate() {
                    let mut sum = Loose::default();
                    for (_, l) in found.iter().filter(|f| f.0 == age) {
                        sum.wood.0 += l.wood.0;
                        sum.wood.1 += l.wood.1;
                        sum.clumps.0 += l.clumps.0;
                        sum.clumps.1 += l.clumps.1;
                        sum.clumps.2 = sum.clumps.2.max(l.clumps.2);
                        sum.leaf.0 += l.leaf.0;
                        sum.leaf.1 += l.leaf.1;
                    }
                    eprintln!(
                        "L{level} {kind:?} {name} crowd {crowd}: wood {} loose pieces ({} vx), \
                         {} free clumps ({} vx, largest {}), free leaf {:.2}%",
                        sum.wood.0,
                        sum.wood.1,
                        sum.clumps.0,
                        sum.clumps.1,
                        sum.clumps.2,
                        100.0 * sum.leaf.0 as f64 / sum.leaf.1.max(1) as f64
                    );
                }
            }
        }
    }
}

/// The shares of a crown seen from the side that are leaf, bare wood and sky: of each row of
/// Voxels from the lowest leaf up, between its outermost leaves.
fn side_view(tree: &Tree) -> [usize; 3] {
    let g = grid(tree, 0, |_| true);
    let [dx, dy, dz] = g.dims;
    let mut count = [0usize; 3];
    for along in 0..2 {
        let (wide, deep) = if along == 0 { (dy, dx) } else { (dx, dy) };
        for z in 0..dz {
            let row: Vec<u8> = (0..wide)
                .map(|w| {
                    let mut seen = 0;
                    for d in 0..deep {
                        let (x, y) = if along == 0 { (d, w) } else { (w, d) };
                        match g.cells[x + dx * (y + dy * z)] {
                            LEAF => return LEAF,
                            WOOD => seen = WOOD,
                            _ => {}
                        }
                    }
                    seen
                })
                .collect();
            let (Some(first), Some(last)) = (
                row.iter().position(|&c| c == LEAF),
                row.iter().rposition(|&c| c == LEAF),
            ) else {
                continue;
            };
            for &c in &row[first..=last] {
                count[match c {
                    LEAF => 0,
                    WOOD => 1,
                    _ => 2,
                }] += 1;
            }
        }
    }
    count
}

#[test]
#[ignore = "prints a measurement"]
fn print_how_full_the_crowns_look() {
    for kind in SPECIES {
        for crowd in [0.0, 1.0] {
            let cases: Vec<(u64, usize)> = cases(kind, crowd, 8)
                .into_iter()
                .filter(|c| c.1 == 1)
                .collect();
            let found = machine::par_map(&cases, 1, machine::threads(), |&(i, _)| {
                let tree = tree_of(kind, crowd, i).0;
                (side_view(&tree), tree.prims.len(), tree.width / M)
            });
            let mut sum = [0usize; 3];
            let (mut prims, mut width) = (0, 0.0);
            for (c, p, w) in &found {
                (0..3).for_each(|a| sum[a] += c[a]);
                prims += p;
                width += w;
            }
            let all = sum.iter().sum::<usize>().max(1) as f64;
            eprintln!(
                "{kind:?} crowd {crowd}: leaf {:.0}% bare wood {:.1}% sky {:.0}%, {} shapes, \
                 leaf {:.0} k vx a tree, {:.1} m to the side",
                100.0 * sum[0] as f64 / all,
                100.0 * sum[1] as f64 / all,
                100.0 * sum[2] as f64 / all,
                prims / found.len(),
                sum[0] as f64 / found.len() as f64 / 1000.0,
                width / found.len() as f64
            );
        }
    }
}
