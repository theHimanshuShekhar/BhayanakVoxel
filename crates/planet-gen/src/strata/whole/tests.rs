use super::*;
use crate::world_map::{TEST_MAP_SIZE, TEST_RADIUS};
use std::sync::OnceLock;

fn world() -> &'static WorldMap {
    static WORLD: OnceLock<WorldMap> = OnceLock::new();
    WORLD.get_or_init(|| WorldMap::with_radius(1, TEST_MAP_SIZE, TEST_RADIUS))
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        crate::fixed::mix(self.0)
    }

    fn within(&mut self, from: i64, to: i64) -> i64 {
        from + (self.next() % (to - from) as u64) as i64
    }
}

/// A point on the sea sphere, in 1/256 lattice point.
fn place(rng: &mut Rng, sea: f64) -> [i32; 3] {
    loop {
        let v: [f64; 3] = std::array::from_fn(|_| rng.within(-1000, 1001) as f64 / 1000.0);
        let l = v.iter().map(|c| c * c).sum::<f64>().sqrt();
        if (0.1..=1.0).contains(&l) {
            return v.map(|c| (c / l * sea * 128.0).round() as i32);
        }
    }
}

#[test]
fn the_step_in_whole_numbers_stays_beside_the_step_in_f64() {
    let map = world();
    let tables = Tables::new(map);
    let beds = tables.beds();
    let mut rng = Rng(7);
    let sea = f64::from(map.radius());
    let points: Vec<[i32; 3]> = (0..4000).map(|_| place(&mut rng, sea)).collect();
    let boxes: Vec<_> = points.iter().map(|&p| Some((p, p))).collect();
    let cells = tables.cells(&boxes);
    let (mut stepped, mut worst, mut total) = (0, 0.0_f64, 0.0);
    for (tile, &fine) in points.iter().enumerate() {
        let height = rng.within(0, 3000 * 20 * 256) as i32;
        let rough = rng.within(GENTLE_FROM.into(), 65_281) as i32;
        let level = rng.within(0, 6) as u32;
        let shift = tables.cell_shift();
        let s = step(&beds, &cells.words, shift, tile, fine, height, rough, level);
        let l = fine
            .iter()
            .map(|&c| f64::from(c) * f64::from(c))
            .sum::<f64>()
            .sqrt();
        let up = fine.map(|c| f64::from(c) / l);
        let rough = f64::from(rough) / 65_280.0;
        let today = tables
            .strata
            .step(
                map,
                up,
                rough,
                f64::from(height) / 256.0,
                f64::from(1_u32 << level),
                &mut crate::strata::Cache::default(),
            )
            .0;
        let apart = (f64::from(s.shift) / 256.0 - today).abs();
        stepped += usize::from(s.shift != 0);
        worst = worst.max(apart);
        total += apart;
    }
    println!(
        "{stepped} of 4000 stepped; apart from f64: mean {:.5}, worst {worst:.4} Voxels",
        total / 4000.0
    );
    assert!(stepped > 1000, "only {stepped} points stepped");
    assert!(worst < 0.25, "worst {worst} Voxels");
}

#[test]
fn a_pair_holds_its_coordinate_at_every_boundary() {
    let (t, key) = (409_600_u32, crate::fixed::mix(12));
    let inverse = ((1_u64 << 40) / u64::from(t)) as u32;
    let mut last = pair(key, t, inverse, -1_000_000);
    for w in -1_000_000..1_000_000 {
        let p = pair(key, t, inverse, w);
        assert!(p.u <= Q24 as u32, "u {} at {w}", p.u);
        assert!(p.index == last.index || p.index == last.index + 1, "at {w}");
        last = p;
    }
}

#[test]
fn the_remap_is_continuous_and_keeps_the_ends() {
    for soft in [SOFT_LEAST_Q24, 6_700_000, 8_388_608] {
        let mut last = 0_i64;
        for u in (0..=Q24 as u32).step_by(97) {
            let moved = i64::from(u) + i64::from(remap_move(u, soft));
            // The hard part's slope is under 7.
            assert!((-8..=97 * 7).contains(&(moved - last)), "soft {soft} u {u}");
            last = moved;
        }
        assert_eq!(remap_move(0, soft), 0);
        assert!(remap_move(Q24 as u32, soft).abs() <= 1);
    }
}

#[test]
fn the_cell_table_is_the_same_on_1_4_and_all_threads() {
    let map = world();
    let tables = Tables::new(map);
    let mut rng = Rng(3);
    let sea = f64::from(map.radius());
    let boxes: Vec<_> = (0..200)
        .map(|_| {
            let p = place(&mut rng, sea);
            Some((p, p.map(|c| c + 300_000)))
        })
        .collect();
    let one = tables.cells_on(&boxes, 1);
    assert!(one.cells > 100);
    for threads in [4, machine::threads()] {
        assert_eq!(tables.cells_on(&boxes, threads).words, one.words);
    }
}

#[test]
fn the_levels_with_a_step_are_the_same_as_in_f64() {
    let tables = Tables::new(world());
    for level in 0..24 {
        assert_eq!(
            tables.stepped_at(level),
            f64::from(1_u32 << level) < tables.strata.none_from,
            "level {level}, no step from {} Voxels",
            tables.strata.none_from
        );
    }
    println!("no step from {} Voxels wide", tables.strata.none_from);
}
