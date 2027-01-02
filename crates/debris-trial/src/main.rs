//! PROTOTYPE (issue #172): is Debris at 5 cm Voxels feasible? CPU only, throwaway.
//!
//! `debris-trial <trees|tree|held|sample|terrain|coarse|collide|many> [lone|forest|giant]`
//!
//! The #695 trial (see `run-695.sh`): `job <tree> [workers]`, `shapes <tree> [variant]`, `ten`,
//! `held695 [count]`, `generator <tree> [old]`, `field <tree>`.

mod coarse;
mod fall;
mod fast;
mod graph;
mod grid;
mod held695;
mod job;
mod phys;
mod picture;
mod scene;
mod search;
mod shapes;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests695;
mod timing;
mod trial695;
mod used;

use brick_store::{BrickCoord, Material};
use grid::*;
use planet_gen::planet::Planet;
use scene::*;
use search::*;
use std::sync::Arc;
use timing::thrice;

const BUDGET: u64 = 1_000_000;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let what = args.first().map_or("trees", String::as_str);
    let which = args.get(1).map_or("lone", String::as_str);
    println!("threads: {}", machine::threads());
    let used = used::Used::start();
    let planet = planet();
    match what {
        "trees" => trees(&planet),
        "tree" => tree(&planet, which),
        "held" => held(&planet, which),
        "sample" => sample(&planet),
        "terrain" => terrain(&planet, which),
        "coarse" => coarser(&planet, which),
        "collide" => collide(&planet, which),
        "many" => many(&planet),
        "job" => trial695::run_job(
            Arc::new(planet),
            which,
            args.get(2)
                .map_or(machine::threads().saturating_sub(1).max(1), |n| {
                    n.parse().expect("workers")
                }),
        ),
        "shapes" => trial695::run_shapes(
            Arc::new(planet),
            which,
            args.get(2).map(String::as_str),
            std::path::Path::new("target/debris_695"),
        ),
        "ten" => trial695::run_ten(Arc::new(planet)),
        "held695" => held695::run(
            &planet,
            args.get(1).map_or(100, |n| n.parse().expect("count")),
        ),
        "generator" => {
            trial695::run_generator(&planet, which, args.get(2).is_some_and(|a| a == "old"))
        }
        "field" => trial695::run_field(&planet, which),
        _ => panic!("unknown command"),
    }
    used.report();
}

fn describe(s: &planet_gen::planet::PlantSite) -> String {
    format!(
        "{:?} at {:?}, height {:.1} m, width {:.1} m",
        s.kind,
        s.anchor.map(|c| c.round() as i64),
        s.height / M,
        s.width / M
    )
}

fn trees(planet: &Planet) {
    let all = around_spawn(planet);
    println!("{} trees within 80 m of the Spawn", all.len());
    for which in ["lone", "forest", "giant"] {
        let (_, s) = pick(planet, which);
        println!(
            "{which}: {}; {} neighbours' crowns in reach",
            describe(&s),
            neighbours(&all, &s)
        );
    }
}

fn row(name: &str, found: &Found, t: timing::Time) {
    let rate = found.visited as f64 / t.mid;
    println!(
        "| {name} | {} | {} | {t} | {:.0} | {:.0} | {} |",
        found.visited,
        found.bricks,
        rate,
        rate * 16.7,
        found.summary().split(';').next().unwrap_or_default()
    );
}

fn header(title: &str) {
    println!(
        "\n### {title}\n| search | visited | bricks | time | Voxels/ms | Voxels in 16.7 ms | outcome |"
    );
    println!("|---|---|---|---|---|---|---|");
}

const NAIVE: Plan = Plan {
    down: false,
    smallest: false,
    last: false,
};
const DOWN: Plan = Plan {
    down: true,
    smallest: false,
    last: false,
};
const BOTH: Plan = Plan {
    down: false,
    smallest: true,
    last: true,
};
const ALL: Plan = Plan {
    down: true,
    smallest: true,
    last: true,
};

/// Every search on one cut. `top` is a Voxel just above the cut.
fn searches(world: &World, cut: &[[i32; 3]], top: [i32; 3], conn: u8, title: &str) {
    let rules = Rules {
        conn,
        floor: Some(world.floor),
        scale: 1,
        budget: BUDGET,
    };
    let bare = Rules {
        floor: None,
        ..rules
    };
    let seeds = seeds(&mut Stored(&world.store), cut, conn);
    let top_seed = [(top.map(|c| c.div_euclid(8)), {
        let mut m = EMPTY;
        let l = top.map(|c| c.rem_euclid(8) as usize);
        set(&mut m, l[0] + 8 * l[1] + 64 * l[2]);
        m
    })];
    header(&format!("{title}, {conn}-neighbour"));
    let (f, t) = thrice(|| voxel_flood(&mut Stored(&world.store), top, bare));
    row("one Voxel at a time, from the cut-off side", &f, t);
    let (f, t) = thrice(|| voxel_flood(&mut Stored(&world.store), top, rules));
    row("same, stops at the ground", &f, t);
    let (f, t) = thrice(|| fronts(&mut Stored(&world.store), &top_seed, bare, NAIVE));
    row("bits by brick, from the cut-off side", &f, t);
    let (f, t) = thrice(|| fronts(&mut Stored(&world.store), &top_seed, rules, DOWN));
    row("bits, stops at the ground, goes down first", &f, t);
    let (f, t) = thrice(|| fronts(&mut Stored(&world.store), &seeds, bare, BOTH));
    row("bits, both sides at once, no ground rule", &f, t);
    let (f, t) = thrice(|| fronts(&mut Stored(&world.store), &seeds, rules, ALL));
    row("bits, both sides + ground + down first", &f, t);

    // Brick-level connectivity kept ready, as a server would.
    let before = {
        let mut m = world.masks.clone();
        for &v in cut {
            m.set_voxel(v);
        }
        m
    };
    let (g, build) = thrice(|| graph::Graph::build(&before, rules, machine::threads()));
    let (_, build_one) = thrice(|| graph::Graph::build(&before, rules, 1));
    let after = graph::Graph::build(&world.masks, rules, machine::threads());
    let mut touched: Vec<[i32; 3]> = cut.iter().map(|v| v.map(|c| c.div_euclid(8))).collect();
    touched.sort_unstable();
    touched.dedup();
    let (_, relabel) = thrice(|| {
        touched
            .iter()
            .map(|&c| {
                let m = world
                    .store
                    .brick(BrickCoord(c))
                    .map(structural)
                    .unwrap_or(EMPTY);
                graph::label(c, &m, rules).len()
            })
            .sum::<usize>()
    });
    let starts = after.pieces_at(&seeds);
    let (f, t) = thrice(|| after.search(&starts));
    row("walk of the brick pieces (kept ready)", &f, t);
    println!(
        "pieces: {} bricks, {} pieces, {} links, {:.1} MiB; build {build} ({} threads), {build_one} (1 thread); re-label the {} cut bricks {relabel}",
        g.coords.len(),
        g.pieces.len(),
        g.edges.len(),
        g.bytes() as f64 / 1048576.0,
        machine::threads(),
        touched.len()
    );
    println!("hashes of the loose Voxels: walk {:016x}", f.hash());
    println!(
        "both sides + ground: {:016x}",
        fronts(&mut Stored(&world.store), &seeds, rules, ALL).hash()
    );
}

/// The flood in waves on 1, 4, 8 and all threads, over masks already in memory.
fn parallel(world: &World, top: [i32; 3], conn: u8) {
    let bare = Rules {
        conn,
        floor: None,
        scale: 1,
        budget: u64::MAX >> 1,
    };
    let bare = Rules {
        budget: 4 * BUDGET,
        ..bare
    };
    let mut m = EMPTY;
    let l = top.map(|c| c.rem_euclid(8) as usize);
    set(&mut m, l[0] + 8 * l[1] + 64 * l[2]);
    let seed = [(top.map(|c| c.div_euclid(8)), m)];
    println!(
        "\n### waves on many threads, {conn}-neighbour\n| threads | visited | time | Voxels/ms | Voxels in 16.7 ms | hash |\n|---|---|---|---|---|---|"
    );
    let mut counts = vec![1, 4, 8, machine::threads()];
    counts.dedup();
    for threads in counts {
        let (f, t) = thrice(|| waves(&world.masks, &seed, bare, threads));
        let rate = f.visited as f64 / t.mid;
        println!(
            "| {threads} | {} | {t} | {rate:.0} | {:.0} | {:016x} |",
            f.visited,
            rate * 16.7,
            f.hash()
        );
    }
    println!("\n| threads | labelling all bricks into pieces (build) |\n|---|---|");
    let rules = Rules {
        floor: Some(world.floor),
        ..bare
    };
    let mut counts = vec![1, 4, 8, machine::threads()];
    counts.dedup();
    for threads in counts {
        let (g, t) = thrice(|| graph::Graph::build(&world.masks, rules, threads));
        let mut all: Vec<_> = g
            .pieces
            .iter()
            .zip(&g.brick_of)
            .map(|(p, &b)| (g.coords[b as usize], p.mask))
            .collect();
        all.sort_unstable();
        let links = g.edges.iter().fold(0u64, |h, &e| {
            h.wrapping_mul(1_000_003).wrapping_add(u64::from(e))
        });
        println!("| {threads} | {t}; hash {:016x} |", hash(&all) ^ links);
    }
}

/// The voxels of a found set.
fn voxels_of(found: &Found, fate: Fate) -> Masks {
    let mut out = Masks::default();
    for c in found.components.iter().filter(|c| c.fate == fate) {
        for &(at, m) in &c.bricks {
            let e = out.0.entry(at).or_insert(EMPTY);
            for z in 0..8 {
                e[z] |= m[z];
            }
        }
    }
    out
}

fn list(m: &Masks) -> Vec<[i32; 3]> {
    let mut out = Vec::new();
    for c in m.sorted_coords() {
        out.extend(bits(&m.0[&c]).map(|i| voxel(c, i)));
    }
    out
}

fn minus(a: &Masks, b: &Masks) -> u64 {
    a.0.iter()
        .map(|(c, m)| {
            let other = b.0.get(c).copied().unwrap_or(EMPTY);
            let d: brick_store::VoxelMask = std::array::from_fn(|z| m[z] & !other[z]);
            count(&d)
        })
        .sum()
}

/// A tree cut through the trunk at 1 m.
struct Felling {
    world: World,
    site: planet_gen::planet::PlantSite,
    giant: bool,
    radius: f64,
    cut: Vec<[i32; 3]>,
    /// A Voxel of wood just above the cut.
    top: [i32; 3],
}

fn felling(planet: &Planet, which: &str) -> Felling {
    let (giant, site) = pick(planet, which);
    println!("\n## {which}: {}", describe(&site));
    let mut world = tree_world(planet, &site);
    let radius = trunk_radius(planet, giant, &site, &world.frame) + 3.0;
    let cut = trunk_cut(&world, radius, None);
    let tree = planet.proto_tree(giant, site.anchor).expect("tree");
    let frame = world.frame;
    // The wood of the tree nearest the axis, in the 4 Voxels above the cut.
    let top = world
        .select(|l| {
            l[2] >= CUT_AT + CUT_THICK
                && l[2] < CUT_AT + CUT_THICK + 2.0
                && l[0].hypot(l[1]) <= radius
        })
        .into_iter()
        .find(|v| {
            let c = BrickCoord(v.map(|c| c.div_euclid(8)));
            let l = v.map(|c| c.rem_euclid(8) as usize);
            let i = l[0] + 8 * l[1] + 64 * l[2];
            tree.claim(c, true).iter().any(|(_, m)| get(m, i))
        })
        .expect("wood above the cut");
    println!(
        "cut: {} Voxels at {:.1}–{:.1} m, radius {:.2} m; top seed {:?}",
        cut.len(),
        CUT_AT / M,
        (CUT_AT + CUT_THICK) / M,
        radius / M,
        frame.local(top)
    );
    world.remove(&cut);
    Felling {
        world,
        site,
        giant,
        radius,
        cut,
        top,
    }
}

/// The generator's own answer: this tree's Voxels, worked out again from the seed, kept where
/// they are still in the world with the same Material and above the cut.
struct Again {
    claimed: u64,
    kept: Masks,
    wood: u64,
}

fn again(planet: &Planet, f: &Felling, threads: usize) -> Again {
    let tree = planet.proto_tree(f.giant, f.site.anchor).expect("tree");
    let (low, high) = tree.brick_bounds();
    let mut coords = Vec::new();
    for x in low[0]..=high[0] {
        for y in low[1]..=high[1] {
            for z in low[2]..=high[2] {
                coords.push([x, y, z]);
            }
        }
    }
    let parts = machine::par_map(&coords, 16, threads, |&c| {
        let made = tree.claim(BrickCoord(c), false);
        if made.is_empty() {
            return (c, 0, EMPTY, 0);
        }
        let brick = f.world.store.brick(BrickCoord(c));
        let (mut claimed, mut kept, mut wood) = (0u64, EMPTY, 0u64);
        for (material, mask) in made {
            claimed += count(&mask);
            let Some(brick) = brick else { continue };
            for i in bits(&mask) {
                let local = [i as u8 & 7, (i >> 3) as u8 & 7, (i >> 6) as u8];
                if brick.get(local) == Some(material)
                    && solid_material(material)
                    && f.world.frame.local(voxel(c, i))[2] >= CUT_AT + CUT_THICK
                {
                    set(&mut kept, i);
                    wood += u64::from(!is_leaf(material));
                }
            }
        }
        (c, claimed, kept, wood)
    });
    let mut out = Again {
        claimed: 0,
        kept: Masks::default(),
        wood: 0,
    };
    for (c, claimed, kept, wood) in parts {
        out.claimed += claimed;
        out.wood += wood;
        if any(&kept) {
            out.kept.0.insert(c, kept);
        }
    }
    out
}

/// Voxels left floating in the region once `gone` is taken out: joined neither to the ground nor
/// to the region's edge.
fn orphans(world: &World, gone: &Masks, conn: u8) -> (u64, usize) {
    let mut left = world.masks.clone();
    for (c, m) in &gone.0 {
        if let Some(l) = left.0.get_mut(c) {
            for z in 0..8 {
                l[z] &= !m[z];
            }
        }
    }
    left.0.retain(|_, m| any(m));
    let rules = Rules {
        conn,
        floor: Some(world.floor),
        scale: 1,
        budget: u64::MAX >> 1,
    };
    let g = graph::Graph::build(&left, rules, machine::threads());
    let inside: std::collections::HashSet<[i32; 3]> = world.coords.iter().copied().collect();
    let edge = |c: [i32; 3]| directions(6).iter().any(|&d| !inside.contains(&step(c, d)));
    let mut seen = vec![false; g.pieces.len()];
    let (mut voxels, mut number) = (0u64, 0);
    for start in 0..g.pieces.len() {
        if seen[start] {
            continue;
        }
        let mut stack = vec![start];
        seen[start] = true;
        let (mut n, mut held) = (0u64, false);
        while let Some(p) = stack.pop() {
            n += u64::from(g.pieces[p].voxels);
            held |= g.pieces[p].ground || edge(g.coords[g.brick_of[p] as usize]);
            for &q in &g.edges[g.edge_start[p] as usize..g.edge_start[p + 1] as usize] {
                if !seen[q as usize] {
                    seen[q as usize] = true;
                    stack.push(q as usize);
                }
            }
        }
        if !held {
            voxels += n;
            number += 1;
        }
    }
    (voxels, number)
}

fn volume(voxels: u64) -> String {
    format!("{voxels} Voxels = {:.1} m³", voxels as f64 / (M * M * M))
}

fn tree(planet: &Planet, which: &str) {
    let f = felling(planet, which);
    let world = &f.world;

    searches(world, &f.cut, f.top, 26, "cut through: the tree is free");
    searches(world, &f.cut, f.top, 6, "cut through: the tree is free");
    parallel(world, f.top, 26);

    // Still attached: a sliver of trunk is left.
    {
        let mut held = felling_restore(world, &f.cut);
        let sliver = trunk_cut(&held, f.radius, Some((f.radius - 3.0) * 0.4));
        held.remove(&sliver);
        println!(
            "\nsliver left: removed {} of {} Voxels",
            sliver.len(),
            f.cut.len()
        );
        searches(&held, &sliver, f.top, 26, "still attached by a sliver");
    }

    println!(
        "\n## how to find what falls\n| way | Voxels | wood | time | ≤ 1M | ≤ 500 m³ (4M) |\n|---|---|---|---|---|---|"
    );
    let mut floods = Vec::new();
    for conn in [26u8, 6] {
        let rules = Rules {
            conn,
            floor: Some(world.floor),
            scale: 1,
            budget: 64 * BUDGET,
        };
        let s = seeds(&mut Stored(&world.store), &f.cut, conn);
        let (found, t) = thrice(|| fronts(&mut Stored(&world.store), &s, rules, ALL));
        let loose = voxels_of(&found, Fate::Loose);
        let n = loose.voxels();
        let wood = list(&loose)
            .iter()
            .filter(|&&v| world.material(v).is_some_and(|m| !is_leaf(m)))
            .count();
        println!(
            "| flood, {conn}-neighbour | {n} | {wood} | {t} | {} | {} |",
            n <= BUDGET,
            n <= 4 * BUDGET
        );
        println!("|   outcome: {} |", found.summary());
        floods.push(loose);
    }
    let (gen1, t1) = thrice(|| again(planet, &f, 1));
    let (genn, tn) = thrice(|| again(planet, &f, machine::threads()));
    let (genmid, t4) = thrice(|| again(planet, &f, 4));
    let n = genn.kept.voxels();
    println!(
        "| generator again ({} threads) | {n} | {} | {tn} | {} | {} |",
        machine::threads(),
        genn.wood,
        n <= BUDGET,
        n <= 4 * BUDGET
    );
    println!("| generator again (4 threads) | | | {t4} | | |");
    println!("| generator again (1 thread) | | | {t1} | | |");
    let h = |m: &Masks| {
        let mut all: Vec<_> = m.0.iter().map(|(c, m)| (*c, *m)).collect();
        all.sort_unstable();
        hash(&all)
    };
    println!(
        "generator hashes 1/4/all: {:016x} {:016x} {:016x}; claimed by the tree before filtering {}",
        h(&gen1.kept),
        h(&genmid.kept),
        h(&genn.kept),
        genn.claimed
    );
    let flood = &floods[0];
    println!(
        "against the 26-neighbour flood: {} in the flood only (hanging vines, snow, neighbours' parts, things on it), {} in the generator's only",
        minus(flood, &genn.kept),
        minus(&genn.kept, flood)
    );
    // What of the flood's extra is leaves, and what of the generator's set other trees also claim.
    let extra_leaves = list(flood)
        .iter()
        .filter(|&&v| !genn.kept.has(v) && world.material(v).is_some_and(is_leaf))
        .count();
    let all = trees_near(planet, f.site.anchor, 40.0 * M);
    let mut shared = Masks::default();
    let mut others = 0;
    for s in all
        .iter()
        .filter(|s| s.anchor != f.site.anchor && apart(s, &f.site) < s.bound + f.site.bound)
    {
        others += 1;
        let Some(other) = planet.proto_tree(false, s.anchor) else {
            continue;
        };
        for (c, m) in &genn.kept.0 {
            for (_, o) in other.claim(BrickCoord(*c), false) {
                let e = shared.0.entry(*c).or_insert(EMPTY);
                for z in 0..8 {
                    e[z] |= m[z] & o[z];
                }
            }
        }
    }
    println!(
        "flood-only leaves: {extra_leaves}; {} of the generator's Voxels are also in {others} neighbours' shapes",
        shared.voxels()
    );
    for (name, gone) in [
        ("generator's set", &genn.kept),
        ("26-neighbour flood", flood),
    ] {
        let (v, n) = orphans(world, gone, 26);
        println!("orphans after taking the {name}: {v} Voxels in {n} floating pieces");
    }
    println!("felled tree: {}", volume(n));
}

/// A copy of the world with the Voxels `cut` put back.
fn felling_restore(world: &World, cut: &[[i32; 3]]) -> World {
    let mut out = World {
        frame: world.frame,
        store: brick_store::BrickStore::new(),
        coords: world.coords.clone(),
        masks: world.masks.clone(),
        floor: world.floor,
    };
    for c in &world.coords {
        if let Some(b) = world.store.brick(BrickCoord(*c)) {
            out.store.insert(BrickCoord(*c), b.clone());
        }
    }
    let wood: Material = planet_gen::planet::WOOD;
    out.place(cut, wood);
    out
}

/// Many trees near the Spawn, cut at 1 m: does each come free?
fn sample(planet: &Planet) {
    let all = around_spawn(planet);
    let mut near: Vec<_> = all.iter().filter(|s| s.height <= 30.0 * M).collect();
    let spawn = planet.spawn();
    near.sort_by(|a, b| {
        let d = |s: &planet_gen::planet::PlantSite| {
            let v: [f64; 3] = std::array::from_fn(|i| s.anchor[i] - spawn[i]);
            dot(v, v)
        };
        d(a).total_cmp(&d(b))
    });
    near.truncate(100);
    let start = std::time::Instant::now();
    // 0 held, 1 free, 2 unknown, for 26, 6 and wood-carries-only; and the free Voxels.
    let out = machine::par_map(&near, 1, machine::threads(), |s| {
        let frame = Frame::new(s.anchor);
        let tree = planet.proto_tree(false, s.anchor).expect("tree");
        let mut lazy = Lazy::new(planet);
        let mut far = 0.0f64;
        for c in frame.bricks(4.0 * M, 0.0, CUT_AT + 12.0) {
            for (_, m) in tree.claim(BrickCoord(c), true) {
                for i in bits(&m) {
                    let l = frame.local(voxel(c, i));
                    if l[2] >= CUT_AT && l[2] < CUT_AT + CUT_THICK {
                        far = far.max(l[0].hypot(l[1]));
                    }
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
                if l[2] >= CUT_AT && l[2] < CUT_AT + CUT_THICK && l[0].hypot(l[1]) <= radius {
                    cut.push(v);
                    gone.set_voxel(v);
                }
            }
        }
        // The cut world: bricks as generated, without the cut.
        struct Cut<'a, 'b>(&'a mut Lazy<'b>, &'a Masks);
        impl Source for Cut<'_, '_> {
            fn mask(&mut self, c: BrickCoord) -> brick_store::VoxelMask {
                let mut m = self.0.mask(c);
                if let Some(g) = self.1.0.get(&c.0) {
                    for z in 0..8 {
                        m[z] &= !g[z];
                    }
                }
                m
            }
        }
        let floor = dot(s.anchor, s.anchor).sqrt() - M;
        let mut results = Vec::new();
        for (conn, wood_only) in [(26u8, false), (6, false), (26, true)] {
            lazy.no_leaves = wood_only;
            let rules = Rules {
                conn,
                floor: Some(floor),
                scale: 1,
                budget: 4 * BUDGET,
            };
            let mut world = Cut(&mut lazy, &gone);
            let seeds = seeds(&mut world, &cut, conn);
            // The tree's own side: the fronts that start above the cut.
            let found = fronts(&mut world, &seeds, rules, ALL);
            let loose = found.loose();
            let state = if loose > 200 {
                1
            } else if found.components.iter().any(|c| c.fate == Fate::Unknown) {
                2
            } else {
                0
            };
            results.push((state, loose, found.visited));
        }
        (results, neighbours(&all, s), lazy.bricks.len(), cut.len())
    });
    println!(
        "{} trees (≤ 30 m) nearest the Spawn, cut at 1 m, {:.0} s with {} threads",
        out.len(),
        start.elapsed().as_secs_f64(),
        machine::threads()
    );
    println!(
        "| rule | free | still held | undecided | median free Voxels | most | over 1M |\n|---|---|---|---|---|---|---|"
    );
    for (k, name) in ["26-neighbour", "6-neighbour", "leaves carry nothing (26)"]
        .iter()
        .enumerate()
    {
        let mut free: Vec<u64> = out
            .iter()
            .filter(|o| o.0[k].0 == 1)
            .map(|o| o.0[k].1)
            .collect();
        free.sort_unstable();
        let held = out.iter().filter(|o| o.0[k].0 == 0).count();
        let unknown = out.iter().filter(|o| o.0[k].0 == 2).count();
        println!(
            "| {name} | {} | {held} | {unknown} | {} | {} | {} |",
            free.len(),
            free.get(free.len() / 2).copied().unwrap_or(0),
            free.last().copied().unwrap_or(0),
            free.iter().filter(|&&v| v > BUDGET).count()
        );
    }
    let mut touching: Vec<usize> = out.iter().map(|o| o.1).collect();
    touching.sort_unstable();
    println!(
        "neighbour crowns in reach, median {}",
        touching[touching.len() / 2]
    );
}

/// An overhang undercut from real ground, a wall built on it, and solid blocks.
fn terrain(planet: &Planet, which: &str) {
    match which {
        "wall" => wall(planet),
        "blocks" => blocks(),
        _ => overhang(planet),
    }
}

/// A place 25 m from the Spawn, on the ground.
fn open_ground(planet: &Planet) -> [f64; 3] {
    let spawn = Frame::new(planet.spawn());
    let p = spawn.point([25.0 * M, 0.0, 0.0]);
    let up = norm(p);
    up.map(|c| c * planet.ground_height(p))
}

fn overhang(planet: &Planet) {
    let at = open_ground(planet);
    // 10 × 5 × 2 m, and 16 × 10 × 3 m.
    for (long, deep, thick) in [(10.0, 5.0, 2.0), (16.0, 10.0, 3.0)] {
        let (l, d, t) = (long * M, deep * M, thick * M);
        let mut world = World::new(planet, at, l, t + 4.0 * M, 3.0 * M);
        println!("\n## overhang {long} × {deep} × {thick} m");
        // Nothing grows on it, so that the slab alone is what moves.
        let plants = world.shape(
            [-l / 2.0 - 40.0, -8.0, 2.0],
            [l / 2.0 + 40.0, d + 40.0, 3.0 * M + 8.0],
        );
        world.remove(&plants);
        let gap = 8.0;
        // The undercut, and the slots on the two ends and the front.
        let mut carve = world.shape([-l / 2.0, 0.0, -t - gap], [l / 2.0, d, -t]);
        carve.extend(world.shape([-l / 2.0 - 4.0, -4.0, -t - gap], [-l / 2.0, d, 2.0]));
        carve.extend(world.shape([l / 2.0, -4.0, -t - gap], [l / 2.0 + 4.0, d, 2.0]));
        carve.extend(world.shape([-l / 2.0, -4.0, -t - gap], [l / 2.0, 0.0, 2.0]));
        world.remove(&carve);
        // The last cut, along the back.
        let cut = world.shape([-l / 2.0 - 4.0, d, -t - gap], [l / 2.0 + 4.0, d + 4.0, 2.0]);
        let there: Vec<_> = cut
            .iter()
            .copied()
            .filter(|&v| world.masks.has(v))
            .collect();
        world.floor = dot(at, at).sqrt() - t - 2.0 * M;
        world.remove(&there);
        let top = world
            .select(|p| {
                p[0].abs() < 8.0 && (p[1] - d / 2.0).abs() < 8.0 && p[2] < -t / 2.0 && p[2] > -t
            })
            .first()
            .copied()
            .expect("the slab");
        println!("cut {} Voxels", there.len());
        searches(&world, &there, top, 26, "the overhang cut free");
        parallel(&world, top, 26);
        // Still held: a 40 cm neck is left at the back.
        let neck = there
            .iter()
            .copied()
            .filter(|&v| world.frame.local(v)[0].abs() < 4.0)
            .collect::<Vec<_>>();
        world.place(&neck, Material(1));
        let cut: Vec<_> = there
            .iter()
            .copied()
            .filter(|v| !neck.contains(v))
            .collect();
        searches(&world, &cut, top, 26, "the overhang held by a 40 cm neck");
    }
}

fn wall(planet: &Planet) {
    let at = open_ground(planet);
    // 10 m long, 3 m high, 25 cm thick, with a foundation 1 m into the ground.
    let (l, h, w) = (10.0 * M, 3.0 * M, 5.0);
    let mut world = World::new(planet, at, l, 4.0 * M, h + 2.0 * M);
    let clear = world.shape(
        [-l / 2.0 - 10.0, -20.0, 2.0],
        [l / 2.0 + 10.0, 20.0, h + 20.0],
    );
    world.remove(&clear);
    let shape = world.shape([-l / 2.0, 0.0, -M], [l / 2.0, w, h]);
    world.place(&shape, Material(1));
    println!("\n## wall 10 × 3 × 0.25 m: {} Voxels placed", shape.len());
    let cut = world.shape([-l / 2.0, -2.0, 10.0], [l / 2.0, w + 2.0, 14.0]);
    let there: Vec<_> = cut
        .iter()
        .copied()
        .filter(|&v| world.masks.has(v))
        .collect();
    world.remove(&there);
    let top = world
        .select(|p| p[0].abs() < 4.0 && p[1] > 0.0 && p[1] < w && p[2] > 30.0 && p[2] < 34.0)[0];
    searches(&world, &there, top, 26, "the wall cut through");
    parallel(&world, top, 26);
    let neck: Vec<_> = there
        .iter()
        .copied()
        .filter(|&v| world.frame.local(v)[0] > l / 2.0 - 8.0)
        .collect();
    world.place(&neck, Material(1));
    let cut: Vec<_> = there
        .iter()
        .copied()
        .filter(|v| !neck.contains(v))
        .collect();
    searches(&world, &cut, top, 26, "the wall held by 40 cm at one end");
}

/// Solid cubes, the best case for bits: how many Voxels fit one tick.
fn blocks() {
    for side in [80i32, 100, 128, 160] {
        let mut masks = Masks::default();
        for x in 0..side {
            for y in 0..side {
                for z in 0..side {
                    masks.set_voxel([x, y, z]);
                }
            }
        }
        let rules = Rules {
            conn: 26,
            floor: None,
            scale: 1,
            budget: u64::MAX >> 1,
        };
        println!("\n## solid cube {side}³ = {}", volume(masks.voxels()));
        let mut seed = EMPTY;
        set(&mut seed, 0);
        let seed = [([0; 3], seed)];
        println!("| search | time | Voxels/ms | Voxels in 16.7 ms |\n|---|---|---|---|");
        let p = |name: &str, n: u64, t: timing::Time| {
            println!(
                "| {name} | {t} | {:.0} | {:.0} |",
                n as f64 / t.mid,
                n as f64 / t.mid * 16.7
            )
        };
        let (f, t) = thrice(|| voxel_flood(&mut masks.clone_ref(), [0; 3], rules));
        p("one Voxel at a time", f.visited, t);
        let (f, t) = thrice(|| fronts(&mut masks.clone_ref(), &seed, rules, NAIVE));
        p("bits by brick", f.visited, t);
        for threads in [1, 8, machine::threads()] {
            let (f, t) = thrice(|| waves(&masks, &seed, rules, threads));
            p(
                &format!("waves, {threads} threads (hash {:016x})", f.hash()),
                f.visited,
                t,
            );
        }
        let (g, t) = thrice(|| graph::Graph::build(&masks, rules, machine::threads()));
        p("build of brick pieces", masks.voxels(), t);
        let (f, t) = thrice(|| g.search(&[0]));
        p("walk of brick pieces", f.visited, t);
    }
}

fn coarser(planet: &Planet, which: &str) {
    let f = felling(planet, which);
    let world = &f.world;
    let before = {
        let mut m = world.masks.clone();
        for &v in &f.cut {
            m.set_voxel(v);
        }
        m
    };
    let fine_rules = Rules {
        conn: 26,
        floor: Some(world.floor),
        scale: 1,
        budget: 64 * BUDGET,
    };
    let s = seeds(&mut Stored(&world.store), &f.cut, 26);
    let (fine_found, t) = thrice(|| fronts(&mut Stored(&world.store), &s, fine_rules, ALL));
    let fine = voxels_of(&fine_found, Fate::Loose);
    println!("5 cm: free {}, search {t}", volume(fine.voxels()));
    // The tree as the generator has it, to count what thins out.
    let tree = again(planet, &f, machine::threads()).kept;
    println!(
        "\n| grid | rule | downsample 1 thread | downsample all threads | search | cells visited | free (written back) | fine Voxels missed | extra | tree Voxels that vanish | of them leaves | region pieces (5 cm has {}) |",
        components(&world.masks, fine_rules)
    );
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|");
    for factor in [2, 4] {
        for (fill, name) in [(coarse::Fill::Any, "any"), (coarse::Fill::Half, "half")] {
            let (_, one) = thrice(|| coarse::downsample(&world.masks, factor, fill, 1));
            let (grid, all) =
                thrice(|| coarse::downsample(&world.masks, factor, fill, machine::threads()));
            let h = |m: &Masks| {
                let mut all: Vec<_> = m.0.iter().map(|(c, m)| (*c, *m)).collect();
                all.sort_unstable();
                hash(&all)
            };
            assert_eq!(
                h(&grid),
                h(&coarse::downsample(&world.masks, factor, fill, 1))
            );
            assert_eq!(
                h(&grid),
                h(&coarse::downsample(&world.masks, factor, fill, 4))
            );
            let rules = Rules {
                scale: factor,
                ..fine_rules
            };
            // The cut's neighbours on the coarse grid.
            let mut cells: Vec<[i32; 3]> = f
                .cut
                .iter()
                .map(|v| v.map(|c| c.div_euclid(factor)))
                .collect();
            cells.sort_unstable();
            cells.dedup();
            cells.retain(|&c| !grid.has(c));
            let seeds = seeds(&mut grid.clone_ref(), &cells, 26);
            let (found, t) = thrice(|| fronts(&mut grid.clone_ref(), &seeds, rules, ALL));
            let loose: Vec<_> = found
                .components
                .iter()
                .filter(|c| c.fate == Fate::Loose)
                .flat_map(|c| c.bricks.iter().copied())
                .collect();
            let mut merged: FastMap<[i32; 3], brick_store::VoxelMask> = FastMap::default();
            for (c, m) in loose {
                let e = merged.entry(c).or_insert(EMPTY);
                for z in 0..8 {
                    e[z] |= m[z];
                }
            }
            let merged: Vec<_> = merged.into_iter().collect();
            let back = coarse::write_back(&world.masks, &merged, factor);
            let every: Vec<_> = grid.0.iter().map(|(c, m)| (*c, *m)).collect();
            let kept = coarse::write_back(&before, &every, factor);
            let vanished = minus(&tree, &kept);
            let vanished_leaves = list(&tree)
                .iter()
                .filter(|&&v| !kept.has(v) && world.material(v).is_some_and(is_leaf))
                .count();
            println!(
                "| {} cm | {name} | {one} | {all} | {t} | {} | {} | {} | {} | {vanished} ({:.1}%) | {vanished_leaves} | {} |",
                factor * 5,
                found.visited,
                back.voxels(),
                minus(&fine, &back),
                minus(&back, &fine),
                vanished as f64 * 100.0 / tree.voxels().max(1) as f64,
                components(&grid, rules)
            );
            println!("|   outcome: {} |", found.summary());
        }
    }
    let leaf = list(&tree)
        .iter()
        .filter(|&&v| world.material(v).is_some_and(is_leaf))
        .count();
    println!("tree: {} Voxels, {leaf} of them leaves", tree.voxels());
}

/// How many joined pieces the whole region has.
fn components(masks: &Masks, rules: Rules) -> usize {
    let g = graph::Graph::build(masks, rules, machine::threads());
    let mut seen = vec![false; g.pieces.len()];
    let mut n = 0;
    for start in 0..g.pieces.len() {
        if seen[start] {
            continue;
        }
        n += 1;
        let mut stack = vec![start];
        seen[start] = true;
        while let Some(p) = stack.pop() {
            for &q in &g.edges[g.edge_start[p] as usize..g.edge_start[p + 1] as usize] {
                if !seen[q as usize] {
                    seen[q as usize] = true;
                    stack.push(q as usize);
                }
            }
        }
    }
    n
}

fn collide(planet: &Planet, which: &str) {
    use rapier3d::prelude::*;
    let mut f = felling(planet, which);
    let kept = again(planet, &f, machine::threads()).kept;
    let voxels = list(&kept);
    let wood: Vec<_> = voxels
        .iter()
        .copied()
        .filter(|&v| f.world.material(v).is_some_and(|m| !is_leaf(m)))
        .collect();
    println!("body: {} Voxels, {} wood", voxels.len(), wood.len());
    f.world.remove(&voxels);
    let frame = f.world.frame;
    let origin = frame.anchor.map(|c| c.floor() as i32);
    let up = frame.up;
    let up = Vector::new(up[0] as f32, up[1] as f32, up[2] as f32);
    let shell = phys::ground_shell(
        &f.world.masks,
        &frame,
        origin,
        f.site.height + M,
        2.0 * M,
        0.5 * M,
    );
    let (ground, t) = thrice(|| phys::voxel_collider(&shell, 1));
    println!("ground: {} Voxels (top layer), built in {t}", shell.len());
    let flat = {
        // A slab whose top is at the anchor.
        let side = f64::from(1u32) * (f.site.height + 2.0 * M) / M;
        let rot = Rotation::from_rotation_arc(Vector::Y, up);
        let a: [f32; 3] =
            std::array::from_fn(|i| ((frame.anchor[i] - f64::from(origin[i])) / M) as f32);
        ColliderBuilder::cuboid(side as f32, 0.5, side as f32)
            .position(Pose::from_parts(
                Vector::new(a[0], a[1], a[2]) - up * 0.5,
                rot,
            ))
            .build()
    };
    let pivot = {
        let p = frame.point([0.0, f.radius, CUT_AT]);
        Vector::new(
            ((p[0] - f64::from(origin[0])) / M) as f32,
            ((p[1] - f64::from(origin[1])) / M) as f32,
            ((p[2] - f64::from(origin[2])) / M) as f32,
        )
    };

    let tree = planet.proto_tree(f.giant, f.site.anchor).expect("tree");
    let limbs: Vec<_> = tree
        .limbs()
        .into_iter()
        .filter(|l| {
            let h = |p: [f64; 3]| {
                let d: [f64; 3] = std::array::from_fn(|i| p[i] - frame.anchor[i]);
                dot(d, frame.up)
            };
            h(l.a).max(h(l.b)) > CUT_AT + CUT_THICK
        })
        .collect();
    let capsules = |least: f64| -> Vec<(Pose, SharedShape)> {
        limbs
            .iter()
            .filter(|l| l.ra.max(l.rb) >= least)
            .map(|l| {
                let above = |p: [f64; 3], q: [f64; 3]| {
                    // The end under the cut is moved up to it.
                    let h = |p: [f64; 3]| {
                        let d: [f64; 3] = std::array::from_fn(|i| p[i] - frame.anchor[i]);
                        dot(d, frame.up)
                    };
                    let floor = CUT_AT + CUT_THICK + l.ra.max(l.rb);
                    let t = if h(p) < floor && (h(q) - h(p)).abs() > 1e-6 {
                        ((floor - h(p)) / (h(q) - h(p))).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let p: [f32; 3] = std::array::from_fn(|i| {
                        ((p[i] + (q[i] - p[i]) * t - f64::from(origin[i])) / M) as f32
                    });
                    Vector::new(p[0], p[1], p[2])
                };
                let r = (((l.ra + l.rb) / 2.0) / M) as f32;
                (
                    Pose::IDENTITY,
                    SharedShape::capsule(above(l.a, l.b), above(l.b, l.a), r.max(0.02)),
                )
            })
            .collect()
    };

    println!("\n| collider | parts | build | ground | step |\n|---|---|---|---|---|");
    let mut bodies: Vec<(String, usize, Box<dyn Fn() -> Collider + '_>)> = Vec::new();
    for (name, set, factor) in [
        ("5 cm Voxels, all", &voxels, 1),
        ("5 cm Voxels, wood only", &wood, 1),
        ("10 cm Voxels, all", &voxels, 2),
        ("10 cm Voxels, wood only", &wood, 2),
        ("20 cm Voxels, all", &voxels, 4),
        ("20 cm Voxels, wood only", &wood, 4),
    ] {
        let c = phys::cells(set, origin, factor);
        bodies.push((
            name.to_string(),
            c.len(),
            Box::new(move || phys::voxel_collider(&c, factor)),
        ));
    }
    for (name, least) in [
        ("capsules, every limb", 0.0),
        ("capsules, limbs ≥ 10 cm radius", 2.0),
        ("capsules, limbs ≥ 20 cm radius", 4.0),
    ] {
        let parts = capsules(least);
        if parts.is_empty() {
            continue;
        }
        bodies.push((
            name.to_string(),
            parts.len(),
            Box::new(move || {
                ColliderBuilder::compound(parts.clone())
                    .density(500.0)
                    .build()
            }),
        ));
    }
    for (name, parts, make) in &bodies {
        let (collider, build) = thrice(|| make());
        for (ground_name, g) in [("voxel ground", &ground), ("flat slab", &flat)] {
            // Voxel ground takes only a Voxel body of its own size well: every body is tried.
            let run = phys::run(
                vec![collider.clone()],
                g.clone(),
                up,
                pivot,
                0.4,
                10.0,
                12.0,
            );
            println!("| {name} | {parts} | {build} | {ground_name} | {run} |");
        }
    }
}

/// Many small pieces at once on voxel ground.
fn many(planet: &Planet) {
    use rapier3d::prelude::*;
    let at = open_ground(planet);
    let world = World::new(planet, at, 12.0 * M, 2.0 * M, 2.0 * M);
    let frame = world.frame;
    let origin = at.map(|c| c.floor() as i32);
    let up = Vector::new(frame.up[0] as f32, frame.up[1] as f32, frame.up[2] as f32);
    let shell = phys::ground_shell(&world.masks, &frame, origin, 12.0 * M, 2.0 * M, 2.0 * M);
    let ground = phys::voxel_collider(&shell, 1);
    println!(
        "\n| pieces | piece | collider | ground | build all | median step | p95 | max |\n|---|---|---|---|---|---|---|---|"
    );
    let cube: Vec<IVector> = (0..512)
        .map(|i| IVector::new(i & 7, i >> 3 & 7, i >> 6))
        .collect();
    for count in [10usize, 100, 300, 1000] {
        for (kind, voxels) in [("8³ Voxels (40 cm)", true), ("one cuboid (40 cm)", false)] {
            for ground_name in ["voxel", "flat"] {
                let flat = {
                    let rot = Rotation::from_rotation_arc(Vector::Y, up);
                    ColliderBuilder::cuboid(20.0, 0.5, 20.0)
                        .position(Pose::from_parts(up * 0.0 - up * 0.5, rot))
                        .build()
                };
                let mut w = PhysicsWorld::new();
                w.gravity = -up * 9.81;
                w.insert_collider(
                    if ground_name == "voxel" {
                        ground.clone()
                    } else {
                        flat
                    },
                    None,
                );
                let t = std::time::Instant::now();
                let side = (count as f64).cbrt().ceil() as usize;
                for i in 0..count {
                    let (x, y, z) = (i % side, i / side % side, i / side / side);
                    let p = frame.point([
                        (x as f64 - side as f64 / 2.0) * 10.0,
                        (y as f64 - side as f64 / 2.0) * 10.0,
                        1.5 * M + z as f64 * 10.0,
                    ]);
                    let p = Vector::new(
                        ((p[0] - f64::from(origin[0])) / M) as f32,
                        ((p[1] - f64::from(origin[1])) / M) as f32,
                        ((p[2] - f64::from(origin[2])) / M) as f32,
                    );
                    let c = if voxels {
                        ColliderBuilder::voxels(Vector::splat(0.05), &cube)
                    } else {
                        ColliderBuilder::cuboid(0.2, 0.2, 0.2)
                    };
                    let h = w.insert_body(RigidBodyBuilder::dynamic().translation(p));
                    w.insert_collider(c.density(500.0), Some(h));
                }
                let build = t.elapsed().as_secs_f64() * 1e3;
                let start = std::time::Instant::now();
                let mut times = Vec::new();
                while times.len() < 180 && start.elapsed().as_secs_f64() < 8.0 {
                    let t = std::time::Instant::now();
                    w.step();
                    times.push(t.elapsed().as_secs_f64() * 1e3);
                }
                let n = times.len();
                times.sort_by(f64::total_cmp);
                println!(
                    "| {count} | {kind} | {} | {ground_name} | {build:.1} ms | {:.2} ms | {:.2} | {:.2} ({n} steps) |",
                    if voxels { "parry Voxels" } else { "cuboid" },
                    times[n / 2],
                    times[n * 95 / 100],
                    times[n - 1]
                );
            }
        }
    }
}

/// What touches the tree's own Voxels above the cut, and whether the tree alone reaches the ground.
fn held(planet: &Planet, which: &str) {
    let f = felling(planet, which);
    let own = again(planet, &f, machine::threads()).kept;
    let mut touch = Masks::default();
    for v in list(&own) {
        for d in 0..27i32 {
            let n = [v[0] + d % 3 - 1, v[1] + d / 3 % 3 - 1, v[2] + d / 9 - 1];
            if !own.has(n) && f.world.masks.has(n) {
                touch.set_voxel(n);
            }
        }
    }
    // Material -> (Voxels, lowest and highest above the anchor, farthest from the trunk axis).
    let mut by: std::collections::BTreeMap<String, (u64, f64, f64, f64)> = Default::default();
    for v in list(&touch) {
        let l = f.world.frame.local(v);
        let name = format!("{:?}", f.world.material(v).expect("solid"));
        let e = by.entry(name).or_insert((0, f64::MAX, f64::MIN, 0.0));
        *e = (
            e.0 + 1,
            e.1.min(l[2] / M),
            e.2.max(l[2] / M),
            e.3.max(l[0].hypot(l[1]) / M),
        );
    }
    println!(
        "\n| touches the tree's own Voxels | Voxels | lowest m | highest m | farthest m |\n|---|---|---|---|---|"
    );
    for (name, (n, low, high, far)) in by {
        println!("| {name} | {n} | {low:.1} | {high:.1} | {far:.1} |");
    }
    let rules = Rules {
        conn: 26,
        floor: Some(f.world.floor),
        scale: 1,
        budget: 64 * BUDGET,
    };
    let s = seeds(&mut own.clone_ref(), &f.cut, 26);
    let found = fronts(&mut own.clone_ref(), &s, rules, DOWN);
    println!(
        "the tree's own Voxels alone, from the cut: {}",
        found.summary()
    );
}
