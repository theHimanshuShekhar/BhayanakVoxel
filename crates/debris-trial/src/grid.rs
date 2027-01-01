//! The structural Voxels of a piece of the world: one bit for each Voxel that can carry or be
//! carried, in bricks of 8³ (word = z layer, bit = x + 8y).

use brick_store::{
    Brick, BrickCoord, BrickStore, BrickView, Material, VoxelMask, is_small_plant, is_wet,
};
use planet_gen::planet::{LEAF_MATERIALS, Planet};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// A small fast hasher for brick coordinates (no order is read from the maps that use it).
#[derive(Default)]
pub struct Fx(u64);

impl Hasher for Fx {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(u64::from(b));
        }
    }
    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    fn write_i32(&mut self, v: i32) {
        self.write_u64(v as u32 as u64);
    }
    fn write_usize(&mut self, v: usize) {
        self.write_u64(v as u64);
    }
}

pub type FastMap<K, V> = HashMap<K, V, BuildHasherDefault<Fx>>;

pub const EMPTY: VoxelMask = [0; 8];

pub fn count(m: &VoxelMask) -> u64 {
    m.iter().map(|w| u64::from(w.count_ones())).sum()
}
pub fn any(m: &VoxelMask) -> bool {
    m.iter().fold(0, |a, w| a | w) != 0
}
pub fn get(m: &VoxelMask, i: usize) -> bool {
    m[i / 64] >> (i % 64) & 1 != 0
}
pub fn set(m: &mut VoxelMask, i: usize) {
    m[i / 64] |= 1 << (i % 64);
}
/// The set bits of a mask as Voxel indices (x | y << 3 | z << 6).
pub fn bits(m: &VoxelMask) -> impl Iterator<Item = usize> + '_ {
    m.iter().enumerate().flat_map(|(z, &word)| {
        let mut w = word;
        std::iter::from_fn(move || {
            (w != 0).then(|| {
                let b = w.trailing_zeros() as usize;
                w &= w - 1;
                z * 64 + b
            })
        })
    })
}

/// Where a search gets a brick's structural Voxels. Missing bricks are empty.
pub trait Source {
    fn mask(&mut self, coord: BrickCoord) -> VoxelMask;
}

pub fn solid_material(m: Material) -> bool {
    !is_wet(m) && !is_small_plant(m)
}

/// The Voxels of a brick that carry weight: solid, not water and not a small walk-through plant.
pub fn structural(brick: &Brick) -> VoxelMask {
    match brick.view() {
        BrickView::Air => EMPTY,
        BrickView::Solid(m) if solid_material(m) => [u64::MAX; 8],
        BrickView::Solid(_) => EMPTY,
        BrickView::Mixed {
            occupancy, palette, ..
        } => {
            let mut m = *occupancy;
            if !palette.iter().all(|&x| solid_material(x)) {
                keep(brick, &mut m, solid_material);
            }
            m
        }
    }
}

fn keep(brick: &Brick, m: &mut VoxelMask, f: impl Fn(Material) -> bool) {
    for i in bits(&m.clone()) {
        let local = [i as u8 & 7, (i >> 3) as u8 & 7, (i >> 6) as u8];
        if !brick.get(local).is_some_and(&f) {
            m[i / 64] &= !(1 << (i % 64));
        }
    }
}

pub fn is_leaf(m: Material) -> bool {
    LEAF_MATERIALS.contains(&m)
}

/// The leaf Voxels of a brick.
pub fn leaves(brick: &Brick) -> VoxelMask {
    match brick.view() {
        BrickView::Air => EMPTY,
        BrickView::Solid(m) if is_leaf(m) => [u64::MAX; 8],
        BrickView::Solid(_) => EMPTY,
        BrickView::Mixed {
            occupancy, palette, ..
        } => {
            if !palette.iter().any(|&x| is_leaf(x)) {
                return EMPTY;
            }
            let mut m = *occupancy;
            keep(brick, &mut m, is_leaf);
            m
        }
    }
}

/// The structural masks read from a brick store as a search asks, as a server would.
pub struct Stored<'a>(pub &'a BrickStore);

impl Source for Stored<'_> {
    fn mask(&mut self, c: BrickCoord) -> VoxelMask {
        self.0.brick(c).map(structural).unwrap_or(EMPTY)
    }
}

/// Structural masks held in memory: what the searches run over.
#[derive(Clone, Default)]
pub struct Masks(pub FastMap<[i32; 3], VoxelMask>);

impl Source for Masks {
    fn mask(&mut self, c: BrickCoord) -> VoxelMask {
        self.0.get(&c.0).copied().unwrap_or(EMPTY)
    }
}

/// The masks read without a copy of them.
pub struct Borrowed<'a>(pub &'a Masks);

impl Source for Borrowed<'_> {
    fn mask(&mut self, c: BrickCoord) -> VoxelMask {
        self.0.0.get(&c.0).copied().unwrap_or(EMPTY)
    }
}

impl Masks {
    pub fn clone_ref(&self) -> Borrowed<'_> {
        Borrowed(self)
    }
    pub fn voxels(&self) -> u64 {
        self.0.values().map(count).sum()
    }
    pub fn clear_voxel(&mut self, v: [i32; 3]) {
        if let Some(m) = self.0.get_mut(&v.map(|c| c.div_euclid(8))) {
            let l = v.map(|c| c.rem_euclid(8) as usize);
            m[l[2]] &= !(1 << (l[0] + 8 * l[1]));
        }
    }
    pub fn set_voxel(&mut self, v: [i32; 3]) {
        let m = self.0.entry(v.map(|c| c.div_euclid(8))).or_insert(EMPTY);
        let l = v.map(|c| c.rem_euclid(8) as usize);
        m[l[2]] |= 1 << (l[0] + 8 * l[1]);
    }
    pub fn has(&self, v: [i32; 3]) -> bool {
        self.0.get(&v.map(|c| c.div_euclid(8))).is_some_and(|m| {
            let l = v.map(|c| c.rem_euclid(8) as usize);
            m[l[2]] >> (l[0] + 8 * l[1]) & 1 != 0
        })
    }
    pub fn sorted_coords(&self) -> Vec<[i32; 3]> {
        let mut c: Vec<_> = self.0.keys().copied().collect();
        c.sort_unstable();
        c
    }
}

/// Bricks generated from the seed as a search asks for them, and kept.
pub struct Lazy<'a> {
    pub planet: &'a Planet,
    pub bricks: FastMap<[i32; 3], (VoxelMask, VoxelMask)>,
    /// When true, leaves are given as empty: only wood and ground carry.
    pub no_leaves: bool,
}

impl<'a> Lazy<'a> {
    pub fn new(planet: &'a Planet) -> Self {
        Lazy {
            planet,
            bricks: FastMap::default(),
            no_leaves: false,
        }
    }
    pub fn both(&mut self, c: BrickCoord) -> (VoxelMask, VoxelMask) {
        let planet = self.planet;
        *self.bricks.entry(c.0).or_insert_with(|| {
            let b = planet.brick(c);
            (structural(&b), leaves(&b))
        })
    }
}

impl Source for Lazy<'_> {
    fn mask(&mut self, c: BrickCoord) -> VoxelMask {
        let (mut s, l) = self.both(c);
        if self.no_leaves {
            for (a, b) in s.iter_mut().zip(l) {
                *a &= !b;
            }
        }
        s
    }
}

/// The frame of a site: its anchor (Voxels), the way up, and two ways along the ground.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub anchor: [f64; 3],
    pub up: [f64; 3],
    pub side: [[f64; 3]; 2],
}

pub fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn norm(a: [f64; 3]) -> [f64; 3] {
    let l = dot(a, a).sqrt();
    a.map(|c| c / l)
}
pub fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

impl Frame {
    pub fn new(anchor: [f64; 3]) -> Frame {
        let up = norm(anchor);
        let first = if up[0].abs() < 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let a = norm(cross(up, first));
        Frame {
            anchor,
            up,
            side: [a, cross(up, a)],
        }
    }
    /// A Voxel's middle as (along side 0, along side 1, up) from the anchor, in Voxels.
    pub fn local(&self, v: [i32; 3]) -> [f64; 3] {
        let d = std::array::from_fn(|a| f64::from(v[a]) + 0.5 - self.anchor[a]);
        [dot(d, self.side[0]), dot(d, self.side[1]), dot(d, self.up)]
    }
    pub fn point(&self, l: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|a| {
            self.anchor[a] + self.side[0][a] * l[0] + self.side[1][a] * l[1] + self.up[a] * l[2]
        })
    }
    /// Every brick with a part in the box round the axis: `radius` to the side, from `below` to
    /// `above`, in Voxels. Sorted.
    pub fn bricks(&self, radius: f64, below: f64, above: f64) -> Vec<[i32; 3]> {
        let mut low = [f64::MAX; 3];
        let mut high = [f64::MIN; 3];
        for i in 0..8 {
            let p = self.point([
                if i & 1 == 0 { -radius } else { radius },
                if i & 2 == 0 { -radius } else { radius },
                if i & 4 == 0 { -below } else { above },
            ]);
            for a in 0..3 {
                low[a] = low[a].min(p[a]);
                high[a] = high[a].max(p[a]);
            }
        }
        let low = low.map(|c| (c / 8.0).floor() as i32);
        let high = high.map(|c| (c / 8.0).floor() as i32);
        let mut out = Vec::new();
        for x in low[0]..=high[0] {
            for y in low[1]..=high[1] {
                for z in low[2]..=high[2] {
                    let l = self.local([x * 8 + 4, y * 8 + 4, z * 8 + 4]);
                    let slack = 7.0;
                    if l[0].abs() <= radius + slack
                        && l[1].abs() <= radius + slack
                        && l[2] >= -below - slack
                        && l[2] <= above + slack
                    {
                        out.push([x, y, z]);
                    }
                }
            }
        }
        out
    }
}

/// The real bricks of a box, generated on `threads` threads into a brick store.
pub fn generate(planet: &Planet, coords: &[[i32; 3]], threads: usize) -> BrickStore {
    let bricks = machine::par_map(coords, 16, threads, |&c| planet.brick(BrickCoord(c)));
    let mut store = BrickStore::new();
    for (&c, b) in coords.iter().zip(bricks) {
        if !b.is_air() {
            store.insert(BrickCoord(c), b);
        }
    }
    store
}

/// The structural masks of a store's bricks.
pub fn masks_of(store: &BrickStore, coords: &[[i32; 3]], threads: usize) -> Masks {
    let found = machine::par_map(coords, 64, threads, |&c| {
        store.brick(BrickCoord(c)).map(structural).unwrap_or(EMPTY)
    });
    Masks(
        coords
            .iter()
            .copied()
            .zip(found)
            .filter(|(_, m)| any(m))
            .collect(),
    )
}
