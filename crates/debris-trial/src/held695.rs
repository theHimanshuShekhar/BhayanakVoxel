//! The trees that stay held under a plain flood fill, asked again with the generator method
//! (#695): does each come loose, and what was holding it.

use crate::fast;
use crate::graph::Graph;
use crate::grid::*;
use crate::scene::*;
use crate::search::*;
use brick_store::{BrickCoord, VoxelMask};
use planet_gen::planet::{Planet, PlantSite};
use std::collections::HashSet;

const BUDGET: u64 = 4_000_000;

/// Bricks as the generator makes them, and what the checks take out of or add to them.
struct World<'a, 'b> {
    lazy: &'a mut Lazy<'b>,
    gone: &'a Masks,
    /// The tree's own Voxels, added to what `lazy` gives.
    and: Option<&'a Masks>,
}

impl Source for World<'_, '_> {
    fn mask(&mut self, c: BrickCoord) -> VoxelMask {
        let mut m = self.lazy.mask(c);
        if let Some(own) = self.and.and_then(|a| a.0.get(&c.0)) {
            for z in 0..8 {
                m[z] |= own[z];
            }
        }
        if let Some(g) = self.gone.0.get(&c.0) {
            for z in 0..8 {
                m[z] &= !g[z];
            }
        }
        m
    }
}

fn held_by_flood(world: &mut World, seeds: &[([i32; 3], VoxelMask)], floor: f64) -> bool {
    let rules = Rules {
        conn: 26,
        floor: Some(floor),
        scale: 1,
        budget: BUDGET,
    };
    let found = fronts(world, seeds, rules, crate::ALL);
    // The same test as the earlier sample.
    found.loose() <= 200 && found.components.iter().all(|c| c.fate != Fate::Unknown)
}

pub struct One {
    pub height: f64,
    /// Under a plain flood fill of the whole world.
    pub held: bool,
    /// With the generator method: false when the flood inside the tree reaches the stump.
    pub loose: bool,
    pub voxels: u64,
    /// The tree's Voxels above the cut that do not hang together with the cut.
    pub leftover: u64,
    /// The tree and the ground alone hold it.
    pub by_ground: bool,
    /// Tree Voxels above the cut that touch ground, and that touch another Plant.
    pub touch_ground: u64,
    pub touch_plant: u64,
    /// The tree's Voxels by the generator that the world holds as something else: a neighbour or
    /// the ground is there.
    pub taken: u64,
    /// What would be left over if nothing took any of the tree's Voxels.
    pub alone_left: u64,
    /// What is left over if the flood may also go through the tree's places that something else
    /// holds.
    pub through_left: u64,
    /// With that flood the tree reads as still held.
    pub through_held: bool,
    /// Of the tree's own Voxels, wood and leaf: those that a neighbour also claims, with the same
    /// material. The tree that is felled first takes them.
    pub shared: [u64; 2],
    pub own: u64,
}

impl One {
    pub fn cause(&self) -> &'static str {
        match (self.by_ground, self.touch_plant > 0) {
            (true, true) => "ground and neighbour",
            (true, false) => "ground",
            (false, true) => "neighbour",
            (false, false) => "other",
        }
    }
}

struct Flood {
    loose: Masks,
    voxels: u64,
    /// Voxels above the cut that the flood did not reach.
    leftover: u64,
    /// It got down into the stump.
    stump: bool,
    seeded: bool,
}

/// What of `tree`, without the cut, hangs together with the Voxels just above the cut.
/// `from`: the Voxels that the flood may start on, just above the cut.
fn flood(tree: &Masks, from: &Masks, gone: &Masks, frame: &Frame, radius: f64) -> Flood {
    let mut left = tree.clone();
    for (c, m) in left.0.iter_mut() {
        if let Some(g) = gone.0.get(c) {
            for z in 0..8 {
                m[z] &= !g[z];
            }
        }
    }
    left.0.retain(|_, m| any(m));
    let above = |v: [i32; 3]| frame.local(v)[2] >= CUT_AT + CUT_THICK;
    let mut start = Vec::new();
    for c in left.sorted_coords() {
        let mut seed = EMPTY;
        for i in bits(&left.0[&c]) {
            if !from.has(voxel(c, i)) {
                continue;
            }
            let l = frame.local(voxel(c, i));
            if l[2] >= CUT_AT + CUT_THICK
                && l[2] < CUT_AT + CUT_THICK + 2.0
                && l[0].hypot(l[1]) <= radius
            {
                set(&mut seed, i);
            }
        }
        if any(&seed) {
            start.push((c, seed));
        }
    }
    let rules = Rules {
        conn: 26,
        floor: None,
        scale: 1,
        budget: u64::MAX >> 1,
    };
    let graph = Graph::build(&left, rules, 1);
    let found = graph.search(&graph.pieces_at(&start));
    let mut out = Flood {
        loose: Masks::default(),
        voxels: 0,
        leftover: 0,
        stump: false,
        seeded: !start.is_empty(),
    };
    let mut reached = 0u64;
    for comp in &found.components {
        for (c, m) in &comp.bricks {
            for i in bits(m) {
                let v = voxel(*c, i);
                let l = frame.local(v);
                out.voxels += 1;
                out.stump |= l[2] < CUT_AT && l[0].hypot(l[1]) <= radius;
                reached += u64::from(above(v));
                out.loose.set_voxel(v);
            }
        }
    }
    for (c, m) in &left.0 {
        out.leftover += bits(m).filter(|&i| above(voxel(*c, i))).count() as u64;
    }
    out.leftover -= reached;
    out
}

/// The tree's own Voxels that another tree claims with the same material: wood, then leaf.
fn shared(
    planet: &Planet,
    s: &PlantSite,
    claims: &[([i32; 3], fast::Claims)],
    own: &Masks,
    all: &[PlantSite],
) -> [u64; 2] {
    // For each brick, the Voxels that any neighbour claims too, so that two neighbours on one
    // Voxel count once.
    let mut both: FastMap<[i32; 3], VoxelMask> = FastMap::default();
    for o in all {
        if o.anchor == s.anchor || apart(o, s) >= o.width + s.width {
            continue;
        }
        let tree = planet.proto_tree(false, o.anchor).expect("the neighbour");
        let near = fast::near(&tree, 1);
        for (c, claim) in claims {
            let (Some(mine), Some(at)) = (own.0.get(c), near.find(*c)) else {
                continue;
            };
            let skip: VoxelMask = std::array::from_fn(|z| !mine[z]);
            for (material, theirs) in tree.claim_near(BrickCoord(*c), near.of(at), &skip) {
                for (_, m) in claim.iter().filter(|(ours, _)| *ours == material) {
                    let e = both.entry(*c).or_insert(EMPTY);
                    for z in 0..8 {
                        e[z] |= m[z] & theirs[z] & mine[z];
                    }
                }
            }
        }
    }
    let mut out = [0u64; 2];
    for (c, claim) in claims {
        let Some(b) = both.get(c) else {
            continue;
        };
        for (material, m) in claim {
            let n: u64 = (0..8).map(|z| u64::from((m[z] & b[z]).count_ones())).sum();
            out[usize::from(is_leaf(*material))] += n;
        }
    }
    out
}

pub fn one(planet: &Planet, terrain: &Planet, s: &PlantSite) -> One {
    let frame = Frame::new(s.anchor);
    let tree = planet.proto_tree(false, s.anchor).expect("tree");
    let claims = fast::claim_all(&tree, &fast::near(&tree, 1), 1);
    let mut lazy = Lazy::new(planet);
    let mut own = Masks::default();
    for (c, claim) in &claims {
        let brick = planet.brick(BrickCoord(*c));
        let mut mask = EMPTY;
        for (material, m) in claim {
            for i in bits(m) {
                let local = [i as u8 & 7, (i >> 3) as u8 & 7, (i >> 6) as u8];
                if brick.get(local) == Some(*material) && solid_material(*material) {
                    set(&mut mask, i);
                }
            }
        }
        if any(&mask) {
            own.0.insert(*c, mask);
        }
    }
    let slab = |l: [f64; 3]| l[2] >= CUT_AT && l[2] < CUT_AT + CUT_THICK;
    let mut far = 0.0f64;
    for (c, m) in &own.0 {
        for i in bits(m) {
            let l = frame.local(voxel(*c, i));
            let out = l[0].hypot(l[1]);
            if slab(l) && out <= 4.0 * M {
                far = far.max(out);
            }
        }
    }
    let radius = far + 3.0;
    let mut cut = Vec::new();
    let mut gone = Masks::default();
    for c in frame.bricks(radius, -CUT_AT + 8.0, CUT_AT + CUT_THICK + 8.0) {
        let m = lazy.mask(BrickCoord(c));
        for i in bits(&m) {
            let v = voxel(c, i);
            let l = frame.local(v);
            if slab(l) && l[0].hypot(l[1]) <= radius {
                cut.push(v);
                gone.set_voxel(v);
            }
        }
    }
    let floor = dot(s.anchor, s.anchor).sqrt() - M;
    let mut whole = World {
        lazy: &mut lazy,
        gone: &gone,
        and: None,
    };
    let cut_seeds = seeds(&mut whole, &cut, 26);
    let held = held_by_flood(&mut whole, &cut_seeds, floor);

    // The generator method: a flood inside the tree's own Voxels, from just above the cut.
    let inside = flood(&own, &own, &gone, &frame, radius);
    // The same on the whole tree as the generator makes it, with nothing in its way.
    let mut alone = Masks::default();
    for (c, claim) in &claims {
        let mut mask = EMPTY;
        for (material, m) in claim {
            if solid_material(*material) {
                for z in 0..8 {
                    mask[z] |= m[z];
                }
            }
        }
        if any(&mask) {
            alone.0.insert(*c, mask);
        }
    }
    let taken = alone.voxels() - own.voxels();
    let alone_left = flood(&alone, &alone, &gone, &frame, radius).leftover;
    let mut through = alone.clone();
    for (c, m) in through.0.iter_mut() {
        let world = lazy.mask(BrickCoord(*c));
        for z in 0..8 {
            m[z] &= world[z];
        }
        // Below the cut, own Voxels only, as the felling job does.
        let mine = own.0.get(c).copied().unwrap_or(EMPTY);
        let others: VoxelMask = std::array::from_fn(|z| m[z] & !mine[z]);
        for b in bits(&others) {
            if frame.local(voxel(*c, b))[2] < CUT_AT + CUT_THICK {
                m[b >> 6] &= !(1 << (b & 63));
            }
        }
    }
    let passed = flood(&through, &own, &gone, &frame, radius);
    let mut through_left = 0u64;
    for (c, m) in &own.0 {
        through_left += bits(m)
            .filter(|&i| {
                let v = voxel(*c, i);
                frame.local(v)[2] >= CUT_AT + CUT_THICK && !passed.loose.has(v)
            })
            .count() as u64;
    }
    let Flood {
        loose,
        voxels,
        leftover,
        stump,
        seeded,
    } = inside;

    // What else the loose Voxels above the cut touch.
    let mut ground = Lazy::new(terrain);
    let (mut touch_ground, mut touch_plant) = (0u64, 0u64);
    for c in loose.sorted_coords() {
        for i in bits(&loose.0[&c]) {
            let v = voxel(c, i);
            if frame.local(v)[2] < CUT_AT + CUT_THICK {
                continue;
            }
            let (mut on_ground, mut on_plant) = (false, false);
            for d in directions(26) {
                let n: [i32; 3] = std::array::from_fn(|a| v[a] + i32::from(d[a]));
                let b = BrickCoord(n.map(|c| c.div_euclid(8)));
                let l = n.map(|c| c.rem_euclid(8) as usize);
                let bit = l[0] + 8 * l[1] + 64 * l[2];
                if own.0.get(&b.0).is_some_and(|m| get(m, bit)) || !get(&lazy.mask(b), bit) {
                    continue;
                }
                if get(&ground.mask(b), bit) {
                    on_ground = true;
                } else {
                    on_plant = true;
                }
            }
            touch_ground += u64::from(on_ground);
            touch_plant += u64::from(on_plant);
        }
    }
    let by_ground = held && {
        let mut world = World {
            lazy: &mut ground,
            gone: &gone,
            and: Some(&own),
        };
        let from = seeds(&mut world, &cut, 26);
        held_by_flood(&mut world, &from, floor)
    };
    One {
        height: s.height / M,
        held,
        loose: !stump && seeded,
        voxels,
        leftover,
        by_ground,
        touch_ground,
        touch_plant,
        taken,
        alone_left,
        through_left,
        through_held: passed.stump || !passed.seeded,
        shared: shared(planet, s, &claims, &own, &around_spawn(planet)),
        own: own.voxels(),
    }
}

/// The same trees as the earlier sample: the `count` of at most 30 m nearest the Spawn.
pub fn trees(planet: &Planet, count: usize) -> Vec<PlantSite> {
    let all = around_spawn(planet);
    let mut near: Vec<_> = all.into_iter().filter(|s| s.height <= 30.0 * M).collect();
    let spawn = planet.spawn();
    near.sort_by(|a, b| {
        let d = |s: &PlantSite| {
            let v: [f64; 3] = std::array::from_fn(|i| s.anchor[i] - spawn[i]);
            dot(v, v)
        };
        d(a).total_cmp(&d(b))
    });
    near.truncate(count);
    near
}

pub fn run(planet: &Planet, count: usize) {
    let near = trees(planet, count);
    let terrain = planet.clone().without_plants();
    let out = machine::par_map(&near, 1, machine::threads(), |s| one(planet, &terrain, s));
    println!(
        "| tree | height m | plain flood | generator method | Voxels | left over | touching ground | touching Plants | taken by others | left over if alone | left over if the flood passes | held by |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|");
    for (k, o) in out.iter().enumerate() {
        println!(
            "| {k} | {:.1} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
            o.height,
            if o.held { "held" } else { "free" },
            if o.loose { "loose" } else { "HELD" },
            o.voxels,
            o.leftover,
            o.touch_ground,
            o.touch_plant,
            o.taken,
            o.alone_left,
            o.through_left,
            if o.held { o.cause() } else { "-" },
        );
    }
    let held: Vec<&One> = out.iter().filter(|o| o.held).collect();
    let loose: Vec<&One> = held.iter().copied().filter(|o| o.loose).collect();
    let mut voxels: Vec<u64> = loose.iter().map(|o| o.voxels).collect();
    voxels.sort_unstable();
    let causes: HashSet<&str> = held.iter().map(|o| o.cause()).collect();
    let mut causes: Vec<&str> = causes.into_iter().collect();
    causes.sort_unstable();
    println!(
        "\n{} trees, {} held under plain flood fill; of these {} come loose with the generator method",
        out.len(),
        held.len(),
        loose.len()
    );
    if !voxels.is_empty() {
        println!(
            "loose Voxels: least {}, median {}, most {}",
            voxels[0],
            voxels[voxels.len() / 2],
            voxels[voxels.len() - 1]
        );
    }
    for cause in causes {
        println!(
            "held by {cause}: {}",
            held.iter().filter(|o| o.cause() == cause).count()
        );
    }
    let much = |share: f64| {
        loose
            .iter()
            .filter(|o| o.leftover as f64 > share * (o.voxels + o.leftover) as f64)
            .count()
    };
    println!(
        "held trees that leave more than 5 % behind: {}; more than 25 %: {}; left over if each tree stood alone, all of them together: {} Voxels",
        much(0.05),
        much(0.25),
        loose.iter().map(|o| o.alone_left).sum::<u64>()
    );
    println!(
        "with a flood that may pass through places that others took: {} Voxels left over, worst tree {}",
        loose.iter().map(|o| o.through_left).sum::<u64>(),
        loose.iter().map(|o| o.through_left).max().unwrap_or(0)
    );
    let (wood, leaf) = out
        .iter()
        .fold((0, 0), |(w, l), o| (w + o.shared[0], l + o.shared[1]));
    let all: u64 = out.iter().map(|o| o.own).sum();
    let worst = out
        .iter()
        .map(|o| (o.shared[0] + o.shared[1]) as f64 / o.own.max(1) as f64)
        .fold(0.0, f64::max);
    println!(
        "claimed by two trees with the same material, over all {} trees: {wood} wood and {leaf} leaf Voxels of {all} ({:.2} %); the worst tree {:.1} % of its own",
        out.len(),
        (wood + leaf) as f64 * 100.0 / all.max(1) as f64,
        worst * 100.0
    );
    println!(
        "with that flood, trees that read as still held: {}",
        loose.iter().filter(|o| o.through_held).count()
    );
    let total: u64 = loose.iter().map(|o| o.voxels + o.leftover).sum();
    let left: u64 = loose.iter().map(|o| o.leftover).sum();
    println!(
        "left over in those trees: {left} of {total} Voxels ({:.2} %)",
        left as f64 * 100.0 / total.max(1) as f64
    );
}
