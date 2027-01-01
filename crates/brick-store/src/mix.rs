//! Throwaway (#791, option B): Materials that mean two Materials in quarters. A mix is a
//! Material ID of [`BASE`] or more that says which two and how much of the second: the brick
//! format and the shaders do not change, the Material table gets a record for each.
//!
//! A pair is two ground Materials, or a ground Material and a tint (a river's water or a
//! canopy's leaves). Everything here is integer counting, ties to the lowest ID.

use crate::brick::{Brick, BrickView, Material};

/// The first mix ID. The plain Materials of `materials.toml` are far below it.
pub const BASE: u16 = 1024;

/// The first mip level whose Voxels may hold a mix. Level 1 begins past 100 m at any LOD bias of
/// 1.02 or less (103 m at 1.0, 129 m at 0.8), and level 0 never holds a mix.
pub const FROM_LEVEL: usize = 1;

/// The most palette entries of a brick: more would need 8-bit indices.
pub const PALETTE_MOST: usize = 16;

/// Natural ground: what two of may be mixed. No ice, nothing emissive, no plants.
pub const GROUND: [u16; 23] = [
    1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 21, 22, 29, 30, 31, 32, 64, 66, 213,
];

/// What may only tint ground: water (27), then the leaves of the canopy's kinds.
pub const TINTS: [u16; 20] = [
    27, 20, 67, 68, 69, 81, 82, 89, 90, 96, 97, 98, 99, 100, 101, 102, 153, 182, 184, 187,
];

const GROUND_PAIRS: usize = GROUND.len() * (GROUND.len() - 1) / 2;
const PAIRS: usize = GROUND_PAIRS + GROUND.len() * TINTS.len();

/// One past the last mix ID.
pub const END: u16 = BASE + (PAIRS * 3) as u16;

fn ground_at(m: Material) -> Option<usize> {
    GROUND.iter().position(|&id| id == m.0)
}

fn tint_at(m: Material) -> Option<usize> {
    TINTS.iter().position(|&id| id == m.0)
}

/// Whether `m` is a ground Material that a mix may hold.
pub fn is_ground(m: Material) -> bool {
    ground_at(m).is_some()
}

/// The pair's number, and whether it holds `a` second.
fn pair(a: Material, b: Material) -> Option<(usize, bool)> {
    match (ground_at(a), ground_at(b)) {
        (Some(i), Some(j)) if i != j => {
            let (low, high) = (i.min(j), i.max(j));
            let before = low * GROUND.len() - low * (low + 1) / 2;
            Some((before + high - low - 1, i == high))
        }
        (Some(i), None) => tint_at(b).map(|k| (GROUND_PAIRS + i * TINTS.len() + k, false)),
        (None, Some(i)) => tint_at(a).map(|k| (GROUND_PAIRS + i * TINTS.len() + k, true)),
        _ => None,
    }
}

/// The Material of `a` with `quarters` (1 to 3) of `b`, or `None` if they may not be mixed.
pub fn of(a: Material, b: Material, quarters: u8) -> Option<Material> {
    debug_assert!((1..=3).contains(&quarters));
    let (pair, a_second) = pair(a, b)?;
    let second = if a_second { 4 - quarters } else { quarters };
    Some(Material(BASE + (pair * 3) as u16 + u16::from(second) - 1))
}

/// The two Materials of a mix and the quarters (1 to 3) of the second: `None` for a plain one.
pub fn parts(m: Material) -> Option<(Material, Material, u8)> {
    if !(BASE..END).contains(&m.0) {
        return None;
    }
    let at = usize::from(m.0 - BASE);
    let (mut pair, quarters) = (at / 3, (at % 3) as u8 + 1);
    if pair >= GROUND_PAIRS {
        pair -= GROUND_PAIRS;
        let ground = Material(GROUND[pair / TINTS.len()]);
        return Some((ground, Material(TINTS[pair % TINTS.len()]), quarters));
    }
    let mut low = 0;
    while pair >= GROUND.len() - 1 - low {
        pair -= GROUND.len() - 1 - low;
        low += 1;
    }
    let second = Material(GROUND[low + 1 + pair]);
    Some((Material(GROUND[low]), second, quarters))
}

/// The heavier plain Material of a mix (the lower ID of a half and half), and `m` itself if it is
/// plain.
pub fn plain(m: Material) -> Material {
    match parts(m) {
        None => m,
        Some((a, b, q)) if q < 2 || (q == 2 && a.0 < b.0) => a,
        Some((_, b, _)) => b,
    }
}

/// A count of Materials to make one of, which holds up to 16 different ones.
#[derive(Default)]
pub struct Shares {
    /// Each Material, its count, and how much of the count came from a tint or a mix.
    entries: [(u16, u32, u32); 16],
    len: usize,
}

impl Shares {
    fn count(&mut self, m: Material, count: u32, mixed: u32) {
        match self.entries[..self.len].iter_mut().find(|e| e.0 == m.0) {
            Some(e) => {
                e.1 += count;
                e.2 += mixed;
            }
            None => {
                self.entries[self.len] = (m.0, count, mixed);
                self.len += 1;
            }
        }
    }

    /// `units` of `m`, each worth 4 counts: a mix gives its two Materials their quarters.
    pub fn add(&mut self, m: Material, units: u32) {
        match parts(m) {
            Some((a, b, q)) => {
                let q = u32::from(q);
                self.count(a, (4 - q) * units, (4 - q) * units);
                self.count(b, q * units, q * units);
            }
            None => self.count(m, 4 * units, 0),
        }
    }

    /// `counts` of the tint `m`.
    pub fn add_tint(&mut self, m: Material, counts: u32) {
        self.count(m, counts, counts);
    }

    /// The two commonest, their share rounded to quarters (half up). Ice, water, leaves and the
    /// like are never the second unless a tint or a mix put them there.
    ///
    /// # Panics
    /// If nothing was added.
    pub fn winner(&self) -> Material {
        let entries = &self.entries[..self.len];
        let most = |e: &&(u16, u32, u32)| (e.1, std::cmp::Reverse(e.0));
        let &(first, w1, mixed) = entries.iter().max_by_key(most).expect("a count");
        let first = Material(first);
        // A tint is one that no plain Voxel holds.
        let tint = |m: Material, count: u32, mixed: u32| tint_at(m).is_some() && count == mixed;
        if !is_ground(first) && !tint(first, w1, mixed) {
            return first;
        }
        let second = entries
            .iter()
            .filter(|&&(id, count, mixed)| {
                let m = Material(id);
                m != first && (is_ground(m) || (is_ground(first) && tint(m, count, mixed)))
            })
            .max_by_key(most);
        let Some(&(second, w2, _)) = second else {
            return first;
        };
        let q = (8 * w2 + w1 + w2) / (2 * (w1 + w2));
        match q {
            0 => first,
            q => of(first, Material(second), q as u8).unwrap_or(first),
        }
    }
}

/// `ground` with `quarters` of the tint `tint` over it: `ground` for none, `tint` for 4.
pub fn tinted(ground: Material, tint: Material, quarters: u8) -> Material {
    match quarters {
        0 => ground,
        4.. => tint,
        q => {
            let mut shares = Shares::default();
            shares.add(ground, u32::from(4 - q));
            shares.add_tint(tint, 4 * u32::from(q));
            shares.winner()
        }
    }
}

/// Makes a brick of more than [`PALETTE_MOST`] Materials use fewer: the mix that the fewest
/// Voxels hold (the lowest ID of equals) becomes its heavier plain Material, until it fits or no
/// mix is left. The palette is built afresh, without entries that were written over.
pub fn cap_palette(brick: &mut Brick) {
    let BrickView::Mixed { palette, .. } = brick.view() else {
        return;
    };
    let entries = palette.len();
    if entries <= 1 {
        return;
    }
    let mut masks: Vec<(Material, [u64; 8])> = Vec::new();
    for i in 0..512usize {
        let at = [i & 7, i >> 3 & 7, i >> 6].map(|a| a as u8);
        let Some(m) = brick.get(at) else { continue };
        let mask = match masks.iter().position(|e| e.0 == m) {
            Some(k) => &mut masks[k].1,
            None => {
                masks.push((m, [0; 8]));
                &mut masks.last_mut().expect("just pushed").1
            }
        };
        mask[i / 64] |= 1 << (i % 64);
    }
    if entries == masks.len() && masks.len() <= PALETTE_MOST {
        return;
    }
    let voxels = |mask: &[u64; 8]| mask.iter().map(|w| w.count_ones()).sum::<u32>();
    while masks.len() > PALETTE_MOST {
        let rarest = (0..masks.len())
            .filter(|&k| parts(masks[k].0).is_some())
            .min_by_key(|&k| (voxels(&masks[k].1), masks[k].0.0));
        let Some(k) = rarest else { break };
        let (m, mask) = masks.remove(k);
        let into = plain(m);
        match masks.iter_mut().find(|e| e.0 == into) {
            Some(e) => e.1.iter_mut().zip(mask).for_each(|(a, b)| *a |= b),
            None => masks.push((into, mask)),
        }
    }
    *brick = Brick::from_masks(&masks);
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROCK: Material = Material(1);
    const SOIL: Material = Material(2);
    const SAND: Material = Material(6);
    const ICE: Material = Material(15);
    const WATER: Material = Material(27);
    const LEAF: Material = Material(20);

    fn shares(of: &[(Material, u32)]) -> Material {
        let mut s = Shares::default();
        of.iter().for_each(|&(m, n)| s.add(m, n));
        s.winner()
    }

    #[test]
    fn every_mix_reads_back_as_what_made_it() {
        for id in BASE..END {
            let (a, b, q) = parts(Material(id)).expect("a mix");
            assert_eq!(of(a, b, q), Some(Material(id)));
            assert_eq!(of(b, a, 4 - q), Some(Material(id)));
            assert!(is_ground(a), "a mix has ground first");
            assert!(is_ground(b) || TINTS.contains(&b.0));
        }
        assert_eq!(parts(Material(BASE - 1)), None);
        assert_eq!(parts(Material(END)), None);
    }

    #[test]
    fn counts_round_to_quarters() {
        assert_eq!(shares(&[(ROCK, 4)]), ROCK);
        assert_eq!(shares(&[(ROCK, 3), (SOIL, 1)]), of(ROCK, SOIL, 1).unwrap());
        assert_eq!(shares(&[(SOIL, 3), (ROCK, 1)]), of(SOIL, ROCK, 1).unwrap());
        assert_eq!(shares(&[(SOIL, 2), (ROCK, 2)]), of(ROCK, SOIL, 2).unwrap());
        // 7 to 1 is 1/8 and rounds up; 8 to 1 rounds away.
        assert_eq!(shares(&[(ROCK, 7), (SOIL, 1)]), of(ROCK, SOIL, 1).unwrap());
        assert_eq!(shares(&[(ROCK, 8), (SOIL, 1)]), ROCK);
        // Three: the two commonest, ties to the lowest ID.
        assert_eq!(
            shares(&[(SAND, 1), (ROCK, 2), (SOIL, 1)]),
            of(ROCK, SOIL, 1).unwrap()
        );
        // A mix counts as its quarters.
        let half = of(ROCK, SOIL, 2).unwrap();
        assert_eq!(shares(&[(half, 1), (half, 1)]), half);
        assert_eq!(shares(&[(half, 1), (ROCK, 1)]), of(ROCK, SOIL, 1).unwrap());
    }

    #[test]
    fn what_may_not_be_mixed_is_not() {
        assert_eq!(shares(&[(ICE, 3), (ROCK, 1)]), ICE);
        assert_eq!(shares(&[(ROCK, 3), (ICE, 1)]), ROCK);
        assert_eq!(shares(&[(WATER, 5), (ROCK, 3)]), WATER);
        assert_eq!(shares(&[(ROCK, 5), (WATER, 3)]), ROCK);
        assert_eq!(shares(&[(ROCK, 5), (LEAF, 3)]), ROCK);
        assert_eq!(of(ICE, ROCK, 1), None);
        assert_eq!(of(WATER, LEAF, 1), None);
        // A tint does mix, and keeps mixing up the pyramid.
        let river = tinted(ROCK, WATER, 2);
        assert_eq!(parts(river), Some((ROCK, WATER, 2)));
        assert_eq!(
            shares(&[(river, 4), (ROCK, 4)]),
            of(ROCK, WATER, 1).unwrap()
        );
        assert_eq!(tinted(ROCK, WATER, 0), ROCK);
        assert_eq!(tinted(ROCK, WATER, 4), WATER);
    }
}
