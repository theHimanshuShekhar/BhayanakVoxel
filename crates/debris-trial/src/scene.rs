//! The places measured, all on the pinned seed.

use crate::grid::*;
use brick_store::{BrickCoord, BrickStore, Material, VOXELS_PER_METRE};
use planet_gen::planet::{Planet, PlantSite};
use planet_gen::world_map::{WORLD_RADIUS, cache};
use std::sync::Arc;

pub const SEED: u64 = 3_030_886_828;
pub const M: f64 = VOXELS_PER_METRE;
/// The cut through a trunk: this far above the anchor, this thick, in Voxels.
pub const CUT_AT: f64 = 20.0;
pub const CUT_THICK: f64 = 4.0;

pub fn planet() -> Planet {
    let loaded = cache::load_or_build(
        cache::default_dir().as_deref(),
        SEED,
        4096,
        WORLD_RADIUS,
        machine::threads(),
    );
    println!("world map: {:?}", loaded.outcome);
    Planet::from_shared_map(Arc::new(loaded.map))
}

/// The trees (no bushes) whose anchor is within `half` Voxels of `at` on each axis.
pub fn trees_near(planet: &Planet, at: [f64; 3], half: f64) -> Vec<PlantSite> {
    let mut out = planet.plant_sites(at.map(|c| c - half), at.map(|c| c + half));
    out.retain(|s| s.height >= 5.0 * M);
    out.sort_by(|a, b| {
        a.anchor
            .iter()
            .zip(&b.anchor)
            .map(|(x, y)| x.total_cmp(y))
            .find(|o| o.is_ne())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    out
}

pub fn apart(a: &PlantSite, b: &PlantSite) -> f64 {
    let d: [f64; 3] = std::array::from_fn(|i| a.anchor[i] - b.anchor[i]);
    dot(d, d).sqrt()
}

/// The trees near the Spawn that `sites`, `lone` and `forest` choose from.
pub fn around_spawn(planet: &Planet) -> Vec<PlantSite> {
    trees_near(planet, planet.spawn(), 80.0 * M)
}

/// How many other trees' crowns can reach this one's.
pub fn neighbours(all: &[PlantSite], s: &PlantSite) -> usize {
    all.iter()
        .filter(|o| o.anchor != s.anchor && apart(o, s) < o.width + s.width)
        .count()
}

pub fn pick(planet: &Planet, which: &str) -> (bool, PlantSite) {
    if which == "giant" {
        return (true, largest_giant(planet));
    }
    // A row of the held-tree table (`held695`).
    if let Some(row) = which.strip_prefix("held:") {
        let row: usize = row.parse().expect("a row");
        return (false, crate::held695::trees(planet, 100)[row]);
    }
    let all = around_spawn(planet);
    let inner: Vec<_> = all
        .iter()
        .filter(|s| {
            let d: [f64; 3] = std::array::from_fn(|i| s.anchor[i] - planet.spawn()[i]);
            dot(d, d).sqrt() < 60.0 * M && s.height >= 8.0 * M && s.height <= 25.0 * M
        })
        .collect();
    let found = match which {
        "lone" => inner.iter().min_by_key(|s| neighbours(&all, s)),
        "forest" => inner.iter().max_by_key(|s| neighbours(&all, s)),
        _ => panic!("lone, forest or giant"),
    };
    (false, **found.expect("a tree near the Spawn"))
}

/// The biggest (height × width²) of the giants round the three groves nearest the Spawn.
pub fn largest_giant(planet: &Planet) -> PlantSite {
    let spawn = norm(planet.spawn());
    let mut groves: Vec<_> = planet.groves().to_vec();
    groves.sort_by(|a, b| dot(b.up, spawn).total_cmp(&dot(a.up, spawn)));
    let mut best: Option<PlantSite> = None;
    for g in groves.iter().take(3) {
        // `ground_height` is above sea level.
        let radius = planet.sea_radius() + planet.ground_height(g.up);
        let at = g.up.map(|c| c * radius);
        let half = 60.0 * M;
        for s in planet.giant_sites(at.map(|c| c - half), at.map(|c| c + half)) {
            let size = |s: &PlantSite| s.height * s.width * s.width;
            if best.is_none_or(|b| size(&s) > size(&b)) {
                best = Some(s);
            }
        }
    }
    best.expect("a giant in a grove")
}

/// The generated world round a place, on the real brick store.
pub struct World {
    pub frame: Frame,
    pub store: BrickStore,
    pub coords: Vec<[i32; 3]>,
    pub masks: Masks,
    /// The ground: anything nearer the centre than this holds.
    pub floor: f64,
}

impl World {
    pub fn new(planet: &Planet, anchor: [f64; 3], radius: f64, below: f64, above: f64) -> World {
        let frame = Frame::new(anchor);
        let coords = frame.bricks(radius, below, above);
        let start = std::time::Instant::now();
        let store = generate(planet, &coords, machine::threads());
        let made = start.elapsed().as_secs_f64();
        let start = std::time::Instant::now();
        let masks = masks_of(&store, &coords, machine::threads());
        println!(
            "region: {} bricks asked, {} with Voxels, {} Voxels; generated in {:.1} s, masks in {:.0} ms ({} threads)",
            coords.len(),
            masks.0.len(),
            masks.voxels(),
            made,
            start.elapsed().as_secs_f64() * 1e3,
            machine::threads()
        );
        World {
            frame,
            store,
            coords,
            masks,
            floor: dot(anchor, anchor).sqrt() - M,
        }
    }

    pub fn material(&self, v: [i32; 3]) -> Option<Material> {
        let c = BrickCoord(v.map(|c| c.div_euclid(8)));
        self.store
            .brick(c)
            .and_then(|b| b.get(v.map(|c| c.rem_euclid(8) as u8)))
    }

    /// Removes the Voxels from the store and from the masks.
    pub fn remove(&mut self, voxels: &[[i32; 3]]) {
        for &v in voxels {
            self.store.set(brick_store::VoxelCoord(v), None);
            self.masks.clear_voxel(v);
        }
    }

    /// Puts `material` at the Voxels.
    pub fn place(&mut self, voxels: &[[i32; 3]], material: Material) {
        for &v in voxels {
            let c = BrickCoord(v.map(|c| c.div_euclid(8)));
            if self.store.brick(c).is_none() {
                self.store.insert(c, brick_store::Brick::AIR);
            }
            self.store.set(brick_store::VoxelCoord(v), Some(material));
            self.masks.set_voxel(v);
        }
    }

    /// The structural Voxels that `keep` takes, by their place from the anchor (along the two
    /// sides and up, in Voxels), sorted.
    pub fn select(&self, keep: impl Fn([f64; 3]) -> bool) -> Vec<[i32; 3]> {
        let mut out = Vec::new();
        for c in self.masks.sorted_coords() {
            for i in bits(&self.masks.0[&c]) {
                let v = voxel(c, i);
                if keep(self.frame.local(v)) {
                    out.push(v);
                }
            }
        }
        out
    }

    /// Every Voxel of the boxed shape, solid or not.
    pub fn shape(&self, low: [f64; 3], high: [f64; 3]) -> Vec<[i32; 3]> {
        let mut out = Vec::new();
        let mut corners = Vec::new();
        for i in 0..8 {
            corners.push(self.frame.point(std::array::from_fn(|a| {
                if i >> a & 1 == 0 { low[a] } else { high[a] }
            })));
        }
        let lo: [i32; 3] = std::array::from_fn(|a| {
            corners
                .iter()
                .map(|p| p[a])
                .fold(f64::MAX, f64::min)
                .floor() as i32
        });
        let hi: [i32; 3] = std::array::from_fn(|a| {
            corners.iter().map(|p| p[a]).fold(f64::MIN, f64::max).ceil() as i32
        });
        for x in lo[0]..=hi[0] {
            for y in lo[1]..=hi[1] {
                for z in lo[2]..=hi[2] {
                    let l = self.frame.local([x, y, z]);
                    if (0..3).all(|a| l[a] >= low[a] && l[a] < high[a]) {
                        out.push([x, y, z]);
                    }
                }
            }
        }
        out
    }
}

pub fn voxel(c: [i32; 3], i: usize) -> [i32; 3] {
    [
        c[0] * 8 + (i & 7) as i32,
        c[1] * 8 + (i >> 3 & 7) as i32,
        c[2] * 8 + (i >> 6) as i32,
    ]
}

/// How far from the trunk's axis the tree's wood goes in the height of the cut, in Voxels.
pub fn trunk_radius(planet: &Planet, giant: bool, site: &PlantSite, frame: &Frame) -> f64 {
    let tree = planet.proto_tree(giant, site.anchor).expect("the tree");
    let mut far = 0.0f64;
    let z0 = CUT_AT;
    let half = 10.0 * M;
    // Bricks of the cut's height, within 10 m of the axis.
    for c in frame.bricks(half, -z0 + 8.0, z0 + CUT_THICK + 8.0) {
        for (_, m) in tree.claim(BrickCoord(c), true) {
            for i in bits(&m) {
                let l = frame.local(voxel(c, i));
                if l[2] >= z0 && l[2] < z0 + CUT_THICK {
                    far = far.max(l[0].hypot(l[1]));
                }
            }
        }
    }
    far
}

/// The trunk of a tree cut through. `sliver` leaves the Voxels farther than that along the first
/// side, so that the top is still attached.
pub fn trunk_cut(world: &World, radius: f64, sliver: Option<f64>) -> Vec<[i32; 3]> {
    world.select(|l| {
        l[2] >= CUT_AT
            && l[2] < CUT_AT + CUT_THICK
            && l[0].hypot(l[1]) <= radius
            && sliver.is_none_or(|s| l[0] < s)
    })
}

pub fn tree_world(planet: &Planet, site: &PlantSite) -> World {
    World::new(
        planet,
        site.anchor,
        site.width + 3.0 * M,
        3.0 * M,
        site.height + 2.0 * M,
    )
}
