//! Throwaway switches and timers for the region trial (#564). Never merged.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};

/// Threads that pack the regions of one patch; 0 is today's serial path.
pub static THREADS: AtomicUsize = AtomicUsize::new(0);
/// The tree's and LOD's own bookkeeping of arrivals.
pub static SELECT_NS: AtomicU64 = AtomicU64::new(0);
/// Packing bricks into words (wall time of the pass when on many threads).
pub static ENCODE_NS: AtomicU64 = AtomicU64::new(0);
/// Writing a region into the scene's buffers and table.
pub static WRITE_NS: AtomicU64 = AtomicU64::new(0);

/// Grouping the changed bricks into the scene's regions.
pub static GROUP_NS: AtomicU64 = AtomicU64::new(0);

pub fn add(counter: &AtomicU64, began: std::time::Instant) {
    counter.fetch_add(began.elapsed().as_nanos() as u64, Relaxed);
}

/// The counters in seconds, and zero from then on: select, encode, write.
pub fn take() -> [f64; 3] {
    [&SELECT_NS, &ENCODE_NS, &WRITE_NS].map(|c| c.swap(0, Relaxed) as f64 * 1e-9)
}

/// What the scene says, whatever the place of its words (every listed region's mask and each
/// brick's words, by level and key), what its buffers are word for word, and its brick count.
pub fn hashes(scene: &super::Scene) -> (u64, u64, u64) {
    use std::hash::{DefaultHasher, Hash, Hasher};

    use super::{REGION_WORDS, SOLID_FLAG};

    let mut logical = DefaultHasher::new();
    let mut bricks = 0;
    for (l, level) in scene.levels.iter().enumerate() {
        let base = level.table_base as usize;
        let slots = &scene.table[base * 4..(base + level.table_mask as usize + 1) * 4];
        let mut listed: Vec<([u32; 3], usize)> = slots
            .chunks(4)
            .filter(|s| s[3] != 0)
            .map(|s| ([s[0], s[1], s[2]], s[3] as usize - 1))
            .collect();
        listed.sort_unstable();
        for (key, index) in listed {
            (l, key).hash(&mut logical);
            let record = &scene.regions[index * REGION_WORDS..][..REGION_WORDS];
            let (mask, first) = (&record[..16], record[16]);
            mask.hash(&mut logical);
            if first & SOLID_FLAG != 0 {
                first.hash(&mut logical);
                continue;
            }
            let count = mask.iter().map(|w| w.count_ones()).sum::<u32>() as usize;
            bricks += count as u64;
            for &entry in &scene.brick_refs[first as usize..][..count] {
                if entry & SOLID_FLAG != 0 {
                    entry.hash(&mut logical);
                } else {
                    let len = super::mixed_words_in(&scene.bricks, entry as usize);
                    scene.bricks[entry as usize..][..len].hash(&mut logical);
                }
            }
        }
    }
    let mut raw = DefaultHasher::new();
    scene.table.hash(&mut raw);
    scene.regions.hash(&mut raw);
    scene.brick_refs.hash(&mut raw);
    scene.bricks.hash(&mut raw);
    (logical.finish(), raw.finish(), bricks)
}

/// The parts of taking arrivals into the tree: ns in the hole marks, in revisiting a waiting
/// brick, in listing the bricks beside, in looking at them again; and the counts of parents,
/// revisits, bricks beside and rechecks.
pub static PARTS: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];
