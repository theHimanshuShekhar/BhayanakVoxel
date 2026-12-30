//! Curtains on trees (#529, `docs/plants.md` §7): vines, beards and woody ropes. All three are one
//! shape, cords of walk-through leaf capsules (vines and beards ragged with clumps), hung on a finished tree from its own leaf clusters
//! and boughs. A curtain is part of its tree, never a Plant of its own. It is grown from a draw of
//! its own, so the tree's wood and crown are what they are without it.
//!
//! Which tree has what:
//!
//! | Biome | Trees | What |
//! |---|---|---|
//! | Jungle, Jungle mountains | jungle tree with vines on its bark (#525) | vines |
//! | | one more jungle tree in three | a few vines and woody ropes |
//! | | two small jungle trees in three | short vines |
//! | Wetlands | two swamp cypresses in three | beards |
//! | | one swamp cypress in six | thin vines |
//! | Temperate forest, Alpine highlands | one tree in four of 8 m or more | short pale beards |
//!
//! No curtain lies on a trunk, so none is drawn where the bark has its vine.

use super::*;

/// The Material of a beard (`materials.toml`).
pub const BEARD_MOSS: Material = Material(215);
/// The Material of a woody rope (`materials.toml`).
pub const LIANA: Material = Material(216);
/// The Material of a vine (`materials.toml`).
pub const VINE_LEAVES: Material = Material(217);

const CURTAIN_SALT: u64 = 0x5ab1_e0f7_c052_9d4b;
/// A cord's segments are about this long, and a joint sways this far from the line down, in
/// metres.
const SEGMENT: f64 = 2.2;
const SWAY: f64 = 0.25;
/// The height of a clump of leaves along a leafy cord, in metres.
const CLUMP: f64 = 0.2;
/// The levels that draw each cord. Above them a cord thinner than the Voxel would be drawn a
/// whole Voxel thick, so a curtain of vines is one column there, and a beard or a rope is not
/// drawn.
pub(super) const CORD_LEVELS: (u8, u8) = (0, 1);
/// The levels that draw a curtain of vines as one column, and its radius in metres: about as wide
/// as its strands are apart, and over 0.87 of a level-3 Voxel, so that it is one piece. Past them
/// a column would have to be a whole Voxel thick, and there is none.
pub(super) const COARSE_LEVELS: (u8, u8) = (2, 3);
const COARSE_RADIUS: f64 = 0.35;
/// The least radius of a cord, in metres: over 0.87 of a level-1 Voxel, so that a cord is one
/// piece at the levels that draw it.
const THINNEST: f64 = 0.09;
/// A rope's radius, its segments and the longest drop from its middle, in metres.
const ROPE_RADIUS: f64 = THINNEST;
const ROPE_SEGMENTS: u32 = 8;
const ROPE_DROP: f64 = 12.0;
/// The least distance of a cluster from the tree's axis for a curtain to hang from it, in metres.
const OFF_TRUNK: f64 = 1.0;
/// The lowest that a rope is made fast, in metres over the anchor.
const ROPE_FOOT: f64 = 4.0;
/// The most shapes that the curtains of one tree are (the test of the budget).
#[cfg(test)]
pub(super) const CURTAIN_BUDGET: usize = 300;

/// One sort of curtain that hangs from leaf clusters.
#[derive(Clone, Copy)]
struct Hang {
    /// The most curtains on a tree, and the strands of each.
    most: usize,
    strands: (u64, u64),
    /// Their length in metres, and the length of one in ten.
    length: (f64, f64),
    long: (f64, f64),
    /// The furthest that a strand's clumps reach from its axis, at one end of a segment and the
    /// other, in metres: never under [`THINNEST`], which its core is.
    radii: (f64, f64),
    /// How far from each other a curtain's strands start, in metres.
    spread: f64,
    leaf: Material,
    /// Whether the coarse levels draw it.
    coarse: bool,
    /// The share of the curtains that are fuller: of the most strands, each [`FULL_RADII`] thick.
    full: f64,
    /// Whether the curtains go to the lowest of the clusters rather than to any of the lower half.
    low: bool,
    /// The least distance on the level between the clusters of two curtains within [`ABOVE`] of
    /// one another, in metres, so that the curtains do not join into one sheet. 0 is none.
    apart: f64,
}

const VINES: Hang = Hang {
    most: 7,
    strands: (2, 3),
    length: (2.0, 8.0),
    long: (8.0, 15.0),
    radii: (0.2, 0.14),
    spread: 0.6,
    leaf: VINE_LEAVES,
    coarse: true,
    full: 0.0,
    low: false,
    apart: 0.0,
};
const SOME_VINES: Hang = Hang { most: 3, ..VINES };
const SHORT_VINES: Hang = Hang {
    most: 3,
    length: (2.0, 4.0),
    long: (4.0, 6.0),
    ..VINES
};
const SHORT_BEARDS: Hang = Hang {
    most: 8,
    strands: (1, 3),
    length: (0.3, 0.8),
    long: (0.8, 1.0),
    radii: (0.18, 0.1),
    spread: 0.4,
    leaf: BEARD_MOSS,
    coarse: false,
    full: 0.0,
    low: false,
    apart: 0.0,
};
/// The grey moss of the swamp cypress: long, many and low enough to see from the ground, in
/// narrow ragged strands with room between them. Its thin end is [`THINNEST`], which no other
/// beard's is: that is how [`between_clumps`] knows it.
const BEARDS: Hang = Hang {
    most: 22,
    strands: (1, 2),
    length: (0.8, 2.6),
    long: (2.6, 3.0),
    radii: (0.15, THINNEST),
    spread: 0.8,
    full: 0.25,
    low: true,
    apart: 0.9,
    ..SHORT_BEARDS
};

/// The radii of a strand of a fuller curtain, as [`Hang::radii`].
const FULL_RADII: (f64, f64) = (0.18, THINNEST);
/// The least distance from the first strand of such a curtain to another, in metres.
const STRANDS_APART: f64 = 0.3;
/// The core of a swamp cypress's beard at level 0, in metres: over 0.87 of a level-0 Voxel.
const WISP: f64 = 0.05;
/// How far above or below one another two clusters are for [`Hang::apart`] to hold, in metres.
const ABOVE: f64 = 3.0;

/// What hangs on a tree.
#[derive(Clone, Copy, Default)]
struct Habit {
    hang: Option<Hang>,
    ropes: i32,
}

/// What hangs on `tree`, which grows in the Biome called `biome`.
fn habit(tree: &Tree, biome: &str) -> Habit {
    use Kind::*;
    let hangs = |hang| Habit {
        hang: Some(hang),
        ropes: 0,
    };
    if tree.snowy {
        return Habit::default();
    }
    match biome {
        "Jungle" | "Jungle mountains" => match (tree.kind, tree.seed % 3) {
            // The jungle trees whose bark has a vine ([`Tree::new`]).
            (JungleTree, 0) => hangs(VINES),
            (JungleTree, 1) => Habit {
                hang: Some(SOME_VINES),
                ropes: 3,
            },
            (SmallJungleTree, 0 | 1) => hangs(SHORT_VINES),
            _ => Habit::default(),
        },
        "Wetlands" => match (tree.kind, tree.seed % 6) {
            (SwampCypress, 0) => hangs(SHORT_VINES),
            (SwampCypress, 1 | 2 | 4 | 5) => hangs(BEARDS),
            _ => Habit::default(),
        },
        "Temperate forest" | "Alpine highlands" => match tree.kind {
            Spruce | Fir | Larch | Pine | Oak | Beech | Maple
                if tree.seed.is_multiple_of(4) && tree.height >= 8.0 * M =>
            {
                hangs(SHORT_BEARDS)
            }
            _ => Habit::default(),
        },
        _ => Habit::default(),
    }
}

/// The draw of the curtain numbered `number` of the sort `sort` on the tree of `seed`. Each has
/// its own, so a thin Planet's curtains are the very ones that a full one has.
fn draw(seed: u64, sort: i32, number: usize) -> Dice {
    Dice {
        seed: seed ^ CURTAIN_SALT,
        cube: [sort, number as i32, 0],
        drawn: 0,
    }
}

/// Whether the local point `p` of the shape `prim` of the tree of `seed`, a Voxel `size` wide, is
/// between two clumps of a leafy cord. A cord is its core of [`THINNEST`] all along; past the core,
/// each short length of it reaches out on each of four sides as far as that side's own draw says,
/// so its outline is ragged and no Voxel is loose. A swamp cypress's beard is wispier: its core at
/// level 0 is [`WISP`], and most of its clumps are short, with a long tuft here and there.
pub(super) fn between_clumps(seed: u64, prim: &Prim, p: [f64; 3], size: f64) -> bool {
    if !matches!(prim.material, VINE_LEAVES | BEARD_MOSS) || (prim.lo, prim.hi) != CORD_LEVELS {
        return false;
    }
    let Shape::Limb { a, ab, ra, rb, .. } = prim.shape else {
        return false;
    };
    let (a, ab) = (a.map(f64::from), ab.map(f64::from));
    let len2: f64 = ab.iter().map(|v| v * v).sum();
    let along: f64 = (0..3).map(|k| (p[k] - a[k]) * ab[k]).sum();
    let t = if len2 > 0.0 {
        (along / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let d: [f64; 3] = std::array::from_fn(|k| p[k] - a[k] - ab[k] * t);
    let q = d.iter().map(|v| v * v).sum::<f64>().sqrt();
    let wispy = prim.material == BEARD_MOSS && ra.min(rb) == (THINNEST * M) as f32;
    let core = if wispy && size <= 1.0 {
        WISP * M
    } else {
        THINNEST * M
    };
    if q <= core {
        return false;
    }
    let side = i32::from(d[0] > 0.0) + 2 * i32::from(d[1] > 0.0);
    // The cord's own, so that two strands side by side do not clump alike.
    let cord = (a[0] as i32).wrapping_mul(31).wrapping_add(a[1] as i32);
    // By the height of the axis beside `p`, not of `p`: one clump then reaches in to the core, and
    // the rounded end of a cord is one clump.
    let clump = ((a[2] + ab[2] * t) / (CLUMP * M)).floor() as i32;
    let draw =
        (crate::hash(seed ^ CURTAIN_SALT, [clump, side, cord]) >> 40) as f64 / (1u64 << 24) as f64;
    let draw = if wispy { draw * draw } else { draw };
    let r = f64::from(ra) + (f64::from(rb) - f64::from(ra)) * t;
    q > core + (r - core) * draw
}

impl Tree {
    /// The tree with what hangs on it in the Biome called `biome`. A Planet keeps the `density`
    /// share of the curtains, chosen by each one's own draw.
    pub(super) fn draped(mut self, biome: &str, density: f64) -> Tree {
        let habit = habit(&self, biome);
        if habit.hang.is_none() && habit.ropes == 0 {
            return self;
        }
        // The shapes of a finished tree are where its place has them, so the builder does not
        // bend what hangs from them: it hangs straight down.
        let mut unused = Dice {
            seed: 0,
            cube: [0; 3],
            drawn: 0,
        };
        let mut builder = Builder::new(self.frame, &mut unused);
        if let Some(hang) = habit.hang {
            builder.hang_from_clusters(&self.prims, self.seed, hang, density);
        }
        builder.hang_ropes(&self.prims, self.seed, habit.ropes, density);
        let Builder { leaf, extents, .. } = builder;
        if !leaf.is_empty() {
            self.hang(leaf, &extents);
        }
        self
    }
}

/// The centre and radii in metres of each leaf cluster among `prims`, in their order.
fn clusters(prims: &[Prim]) -> Vec<([f64; 3], [f64; 3])> {
    let metres = |v: [f32; 3]| v.map(|v| f64::from(v) / M);
    (prims.iter())
        .filter(|p| p.leaf && (p.lo, p.hi) == CLUSTER_LEVELS)
        .filter_map(|p| match p.shape {
            Shape::Blob { c, r } => Some((metres(c), metres(r))),
            _ => None,
        })
        .collect()
}

/// The points in metres, on the boughs among `prims`, that a rope can be made fast to.
fn boughs(prims: &[Prim]) -> Vec<[f64; 3]> {
    (prims.iter())
        .filter(|p| !p.leaf && !p.trunk && p.lo == 0 && p.hi >= CORD_LEVELS.1)
        .filter_map(|p| match p.shape {
            Shape::Limb { a, ab, ra, rb, .. } if ra.max(rb) >= 2.0 => {
                Some(std::array::from_fn(|k| f64::from(a[k] + 0.7 * ab[k]) / M))
            }
            _ => None,
        })
        .filter(|p: &[f64; 3]| p[2] >= ROPE_FOOT)
        .collect()
}

impl Builder<'_> {
    /// Curtains of `hang`'s sort from the lower of the tree's leaf clusters.
    fn hang_from_clusters(&mut self, prims: &[Prim], seed: u64, hang: Hang, density: f64) {
        let clusters = clusters(prims);
        let middle = clusters.iter().map(|(c, _)| c[2]).sum::<f64>() / clusters.len().max(1) as f64;
        let bottom = clusters.iter().fold(middle, |low, (c, _)| low.min(c[2]));
        // The lower clusters first, each half in an order of the tree's own. A low sort also
        // leans towards the bottom: a cluster's height in the lower half counts as much as its
        // draw. Not those over the trunk, whose bark has its own vine (#525).
        let mut hosts: Vec<(bool, u64, usize)> = (clusters.iter().enumerate())
            .filter(|(_, (c, _))| c[0] * c[0] + c[1] * c[1] >= OFF_TRUNK * OFF_TRUNK)
            .map(|(i, (c, _))| {
                let mut order = crate::hash(seed ^ CURTAIN_SALT, [i as i32, 1, 1]);
                if hang.low {
                    let height = (c[2] - bottom) / (middle - bottom).max(0.1);
                    order = (order >> 2) + (height.min(1.0) * (1u64 << 62) as f64) as u64;
                }
                (c[2] > middle, order, i)
            })
            .collect();
        hosts.sort_unstable();
        let mut taken: Vec<[f64; 3]> = Vec::new();
        for &(_, _, i) in &hosts {
            if taken.len() == hang.most {
                break;
            }
            let c = clusters[i].0;
            let close = |t: &[f64; 3]| {
                let (x, y) = (c[0] - t[0], c[1] - t[1]);
                x * x + y * y < hang.apart * hang.apart && (c[2] - t[2]).abs() < ABOVE
            };
            if taken.iter().any(close) {
                continue;
            }
            taken.push(c);
            let mut dice = draw(seed, 0, i);
            if dice.next() < density {
                self.curtain(clusters[i], hang, &mut dice);
            }
        }
    }

    /// One curtain under the cluster at `c` of radii `r`.
    fn curtain(&mut self, (c, r): ([f64; 3], [f64; 3]), hang: Hang, dice: &mut Dice) {
        // Off the tree's axis, so that nothing hangs down the trunk.
        let out = unit([c[0], c[1], 0.0]).unwrap_or([1.0, 0.0, 0.0]);
        let jitter = [dice.between((-1.0, 1.0)), dice.between((-1.0, 1.0))];
        let dir = unit([out[0] + 0.8 * jitter[0], out[1] + 0.8 * jitter[1], 0.0]).unwrap_or(out);
        let reach = dice.between((0.2, 0.6));
        let from = [
            c[0] + dir[0] * r[0] * reach,
            c[1] + dir[1] * r[1] * reach,
            c[2] - 0.7 * r[2],
        ];
        let floor = dice.between((0.5, 2.5));
        let long = dice.next() < 0.1;
        let length = dice
            .between(if long { hang.long } else { hang.length })
            .min(from[2] - floor);
        if length < 0.25 {
            return;
        }
        // A sort with no fuller ones draws nothing for it, so that its curtains stay as they are.
        let (mut radii, mut strands) = (hang.radii, hang.strands);
        if hang.full > 0.0 && dice.next() < hang.full {
            (radii, strands) = (FULL_RADII, (strands.1, strands.1));
        }
        let leaf = hang.leaf;
        // The foot of the strand that hangs lowest.
        let mut lowest = from;
        for strand in 0..dice.count(strands) {
            let (mut start, mut length) = (from, length);
            if strand > 0 {
                let half = 0.5 * hang.spread;
                let (mut x, mut y) = (dice.between((-half, half)), dice.between((-half, half)));
                if hang.apart > 0.0 {
                    // Far enough from the first strand that the light shows between them.
                    let wider = (STRANDS_APART / (x * x + y * y).sqrt().max(1e-6)).max(1.0);
                    (x, y) = (x * wider, y * wider);
                }
                start[0] += x;
                start[1] += y;
                length *= dice.between((0.5, 1.0));
            }
            // Out from the cluster's heart, which has no holes, to where it falls.
            self.leaf_limb(c, start, radii, leaf, Some(CORD_LEVELS));
            let foot = self.cord(start, length, radii, leaf, dice);
            if foot[2] <= lowest[2] {
                lowest = foot;
            }
        }
        if hang.coarse {
            // From the cluster's heart to the lowest strand's end.
            let radii = (COARSE_RADIUS, COARSE_RADIUS);
            self.leaf_limb(c, lowest, radii, leaf, Some(COARSE_LEVELS));
        }
    }

    /// A cord of `length` metres from `from` down, which sways a little on its way: its foot.
    fn cord(
        &mut self,
        from: [f64; 3],
        length: f64,
        radii: (f64, f64),
        leaf: Material,
        dice: &mut Dice,
    ) -> [f64; 3] {
        let steps = (length / SEGMENT) as u32 + 1;
        let drop = length / f64::from(steps);
        let mut p = from;
        for i in 0..steps {
            let q = [
                p[0] + dice.between((-SWAY, SWAY)),
                p[1] + dice.between((-SWAY, SWAY)),
                p[2] - drop,
            ];
            let radii = if i % 2 == 0 {
                radii
            } else {
                (radii.1, radii.0)
            };
            self.leaf_limb(p, q, radii, leaf, Some(CORD_LEVELS));
            p = q;
        }
        p
    }

    /// At most `most` woody ropes, each sagging from one bough to another, some with an end that
    /// hangs from the middle towards the ground.
    fn hang_ropes(&mut self, prims: &[Prim], seed: u64, most: i32, density: f64) {
        if most == 0 {
            return;
        }
        let boughs = boughs(prims);
        for number in 0..most {
            let mut dice = draw(seed, 1, number as usize);
            if dice.next() >= density || boughs.len() < 2 {
                continue;
            }
            let one = boughs[dice.count((0, boughs.len() as u64 - 1)) as usize];
            let others: Vec<[f64; 3]> = (boughs.iter().copied())
                .filter(|q| {
                    let (x, y) = (q[0] - one[0], q[1] - one[1]);
                    (1.5 * 1.5..=6.0 * 6.0).contains(&(x * x + y * y))
                        && (q[2] - one[2]).abs() <= 3.0
                })
                .collect();
            if others.is_empty() {
                continue;
            }
            let other = others[dice.count((0, others.len() as u64 - 1)) as usize];
            let sag = dice.between((1.0, 3.0)).min(one[2].min(other[2]) - 1.5);
            let at = |i: u32| -> [f64; 3] {
                let s = f64::from(i) / f64::from(ROPE_SEGMENTS);
                let mut p: [f64; 3] = std::array::from_fn(|k| one[k] + (other[k] - one[k]) * s);
                p[2] -= sag * 4.0 * s * (1.0 - s);
                p
            };
            let radii = (ROPE_RADIUS, ROPE_RADIUS);
            for i in 0..ROPE_SEGMENTS {
                self.leaf_limb(at(i), at(i + 1), radii, LIANA, Some(CORD_LEVELS));
            }
            let middle = at(ROPE_SEGMENTS / 2);
            let length = (middle[2] - dice.between((0.5, 2.0))).min(ROPE_DROP);
            if dice.next() < 0.6 && length > 0.5 {
                self.cord(middle, length, radii, LIANA, &mut dice);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::connected::dice;
    use super::super::habit::Shaping;
    use super::super::place::Stand;
    use super::*;
    use std::collections::BTreeMap;

    /// Each Biome with curtains and the kinds that have them there.
    const HANGING: [(&str, &[Kind]); 4] = [
        ("Jungle", &[Kind::JungleTree, Kind::SmallJungleTree]),
        ("Jungle mountains", &[Kind::JungleTree]),
        ("Wetlands", &[Kind::SwampCypress]),
        (
            "Temperate forest",
            &[Kind::Oak, Kind::Spruce, Kind::Pine, Kind::Larch],
        ),
    ];

    fn tree(kind: Kind, i: u64) -> Tree {
        Tree::new(
            [0.0, 2.0e6, 0.0],
            [0.0, 1.0, 0.0],
            kind,
            false,
            None,
            &mut dice(i),
            Extra::Placed(Shaping::even(0.5), Stand::Plain, None),
        )
    }

    /// The bits of a shape's place and size, to compare two shapes by.
    fn bits(prim: &Prim) -> [u64; 5] {
        let (c, r) = prim.sphere();
        [
            c[0].to_bits(),
            c[1].to_bits(),
            c[2].to_bits(),
            r.to_bits(),
            u64::from(prim.material.0),
        ]
    }

    /// The curtains of the tree of `kind` and `i` in `biome`: its shapes beyond its own.
    fn curtains(kind: Kind, i: u64, biome: &str, density: f64) -> Vec<Prim> {
        let own = tree(kind, i).prims.len();
        tree(kind, i).draped(biome, density).prims.split_off(own)
    }

    #[test]
    fn the_bricks_among_a_cypress_s_beards_are_the_same_at_1_4_and_all_threads() {
        let planet = crate::planet::tests::planet();
        let coords: std::collections::BTreeSet<[i32; 3]> = (super::super::tests::scan().boxes)
            .iter()
            .flat_map(|&(low, high)| planet.trees_in_box(low, high))
            .find_map(|cube| {
                let tree = cube.iter().find(|t| {
                    t.kind == Kind::SwampCypress && matches!(t.seed % 6, 1 | 2 | 4 | 5)
                })?;
                Some(
                    (tree.prims.iter())
                        .filter(|p| p.material == BEARD_MOSS)
                        .map(|p| {
                            let at = tree.world_of_local(p.sphere().0);
                            brick_store::VoxelCoord(at.map(|c| c.floor() as i32))
                                .brick()
                                .0
                        })
                        .collect(),
                )
            })
            .expect("a swamp cypress with beards");
        let coords: Vec<[i32; 3]> = coords.into_iter().collect();
        let bricks = |threads: usize| {
            machine::par_pieces(coords.len(), threads, |i| {
                let brick = planet.brick(brick_store::BrickCoord(coords[i]));
                let beard = (0..8 * 8 * 8).any(|n| {
                    let at = brick_store::VoxelCoord([n % 8, n / 8 % 8, n / 64]);
                    brick.get(at.local()) == Some(BEARD_MOSS)
                });
                (brick.content_hash(), beard)
            })
        };
        let alone = bricks(1);
        assert!(
            alone.iter().any(|&(_, beard)| beard),
            "no beard in the bricks"
        );
        for threads in machine::thread_counts([4, machine::threads()]) {
            assert_eq!(bricks(threads), alone, "{threads} threads");
        }
    }

    #[test]
    fn every_curtain_has_level_bands_and_keeps_its_budget() {
        for (biome, kinds) in HANGING {
            for &kind in kinds {
                let (mut hung, mut most) = (0, 0);
                for i in 0..200 {
                    let prims = curtains(kind, i, biome, 1.0);
                    hung += usize::from(!prims.is_empty());
                    most = most.max(prims.len());
                    for p in &prims {
                        assert!(p.leaf, "{kind:?} {i} in {biome}: you walk through it");
                        let band = (p.lo, p.hi);
                        assert!(
                            band == CORD_LEVELS || band == COARSE_LEVELS,
                            "{kind:?} {i} in {biome}: a curtain at levels {band:?}"
                        );
                    }
                }
                eprintln!("{kind:?} in {biome}: {hung} of 200 trees, {most} shapes most");
                assert!(hung > 0, "no {kind:?} in {biome} has a curtain");
                assert!(most <= CURTAIN_BUDGET, "{kind:?} in {biome}: {most} shapes");
            }
        }
        assert!(curtains(Kind::Oak, 0, "Meadow", 1.0).is_empty());
    }

    #[test]
    fn a_thin_planets_curtains_are_some_of_a_full_ones() {
        for (biome, kinds) in HANGING {
            let (mut full, mut thin) = (0, 0);
            for i in 0..100 {
                let all: Vec<_> = curtains(kinds[0], i, biome, 1.0).iter().map(bits).collect();
                let some = curtains(kinds[0], i, biome, 0.35);
                assert!(some.iter().all(|p| all.contains(&bits(p))), "{biome} {i}");
                assert!(curtains(kinds[0], i, biome, 0.0).is_empty());
                full += all.len();
                thin += some.len();
            }
            assert!(
                thin > 0 && 2 * thin < full,
                "{biome}: {thin} of {full} shapes"
            );
        }
    }

    /// The Voxels of `tree` at `level` that are of what hangs after its first `own` shapes and
    /// that no path of Voxels joins to one of those shapes: what hangs in the air.
    fn adrift(tree: &Tree, own: usize, level: u8) -> usize {
        let size = f64::from(1u32 << level);
        // Every Voxel of the tree, and whether one of its own shapes is in it.
        let mut cells = BTreeMap::new();
        for (i, prim) in tree
            .prims
            .iter()
            .enumerate()
            .filter(|(_, p)| p.shows(level))
        {
            let (c, r) = prim.sphere();
            let low = c.map(|c| ((c - r - size) / size).floor() as i64);
            let high = c.map(|c| ((c + r + size) / size).ceil() as i64);
            for z in low[2]..=high[2] {
                for y in low[1]..=high[1] {
                    for x in low[0]..=high[0] {
                        let l = [x, y, z].map(|v| (v as f64 + 0.5) * size);
                        if tree.prim_has_at(prim, l, tree.world_of_local(l), level, size) {
                            *cells.entry([x, y, z]).or_insert(false) |= i < own;
                        }
                    }
                }
            }
        }
        let mut reached: Vec<[i64; 3]> = (cells.iter())
            .filter_map(|(&at, &own)| own.then_some(at))
            .collect();
        for at in &reached {
            cells.remove(at);
        }
        while let Some([x, y, z]) = reached.pop() {
            for dz in -1..=1 {
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let next = [x + dx, y + dy, z + dz];
                        if cells.remove(&next).is_some() {
                            reached.push(next);
                        }
                    }
                }
            }
        }
        cells.len()
    }

    /// Nothing starts in the air: at every level, each Voxel of a curtain is joined to a Voxel of
    /// its tree.
    #[test]
    fn a_curtain_hangs_on_its_tree() {
        for (biome, kinds) in HANGING {
            for &kind in kinds {
                let hung = (0..400)
                    .filter(|&i| !curtains(kind, i, biome, 1.0).is_empty())
                    .take(3);
                for i in hung {
                    let own = tree(kind, i).prims.len();
                    let draped = tree(kind, i).draped(biome, 1.0);
                    for level in 0..=COARSE_LEVELS.1 {
                        let adrift = adrift(&draped, own, level);
                        assert_eq!(adrift, 0, "{kind:?} {i} in {biome}, level {level}");
                    }
                }
            }
        }
    }

    /// The swamp cypress's grey moss shows from the ground (#529): about 19 beards on a tree, up
    /// to 3 m long, some fuller, most of them well down the crown, apart from one another, all
    /// inside the tree's reach and over its foot, and each joined to its tree.
    #[test]
    fn a_swamp_cypress_has_many_long_beards_low_in_its_crown() {
        let (mut trees, mut beards, mut full, mut low) = (0, 0, 0, 0);
        let mut longest: f64 = 0.0;
        for i in 0..200 {
            if !matches!(tree(Kind::SwampCypress, i).seed % 6, 1 | 2 | 4 | 5) {
                continue;
            }
            let own = tree(Kind::SwampCypress, i);
            let hosts = clusters(&own.prims);
            let middle = hosts.iter().map(|(c, _)| c[2]).sum::<f64>() / hosts.len() as f64;
            let draped = tree(Kind::SwampCypress, i).draped("Wetlands", 1.0);
            assert!(draped.width <= SIDE_REACH, "{i}: {}", draped.width);
            trees += 1;
            // A strand is a limb from its cluster's heart, then the limbs of its cord.
            let mut hearts = BTreeMap::new();
            // Where the strands of each curtain start to fall.
            let mut starts: BTreeMap<usize, Vec<[f32; 3]>> = BTreeMap::new();
            let mut length = 0.0;
            for p in &draped.prims[own.prims.len()..] {
                let Shape::Limb { a, ab, ra, rb, .. } = p.shape else {
                    panic!("{i}: a beard is limbs");
                };
                assert!(
                    f64::from(a[2] + ab[2] - ra.max(rb)) > 0.0,
                    "{i}: a beard in the ground"
                );
                let heart = hosts
                    .iter()
                    .position(|(c, _)| (0..3).all(|k| (c[k] * M - f64::from(a[k])).abs() < 1e-2));
                match heart {
                    Some(host) => {
                        hearts.insert(host, f64::from(ra.max(rb)) > 0.165 * M);
                        let start = std::array::from_fn(|k| a[k] + ab[k]);
                        starts.entry(host).or_default().push(start);
                        length = 0.0;
                    }
                    None => {
                        length -= f64::from(ab[2]) / M;
                        longest = longest.max(length);
                    }
                }
            }
            for (first, rest) in starts.values().filter_map(|s| s.split_first()) {
                for other in rest {
                    let (x, y) = (other[0] - first[0], other[1] - first[1]);
                    let apart = f64::from((x * x + y * y).sqrt()) / M;
                    assert!(
                        apart >= STRANDS_APART - 1e-3,
                        "{i}: strands {apart} m apart"
                    );
                }
            }
            for &a in hearts.keys() {
                for &b in hearts.keys().filter(|&&b| b > a) {
                    let (p, q) = (hosts[a].0, hosts[b].0);
                    let (x, y) = (p[0] - q[0], p[1] - q[1]);
                    assert!(
                        x * x + y * y >= BEARDS.apart * BEARDS.apart
                            || (p[2] - q[2]).abs() >= ABOVE,
                        "{i}: two beards on one place"
                    );
                }
            }
            if trees <= 3 {
                for level in CORD_LEVELS.0..=CORD_LEVELS.1 {
                    let adrift = adrift(&draped, own.prims.len(), level);
                    assert_eq!(adrift, 0, "{i}, level {level}");
                }
            }
            beards += hearts.len();
            full += hearts.values().filter(|&&fuller| fuller).count();
            low += hearts.keys().filter(|&&h| hosts[h].0[2] <= middle).count();
        }
        eprintln!("{trees} trees: {beards} beards, {full} fuller, {low} low, {longest:.2} m");
        assert!(trees > 50);
        assert!((17 * trees..=20 * trees).contains(&beards), "{beards}");
        assert!(
            (6 * full > beards) && (3 * full < beards),
            "{full} of {beards}"
        );
        assert!(10 * low > 9 * beards, "{low} of {beards}");
        assert!(longest > 2.7 && longest <= 3.0 + 1e-3, "{longest}");
    }
}
