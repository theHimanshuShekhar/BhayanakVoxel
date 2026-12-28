//! What the forest of a place is made of (#523, `docs/plants.md` §2): the patches that one kind
//! leads, the mix that follows the Climate, the old forest, the riverside trees, the small groves
//! and the plantings of one tree, a pair or a row. All of it is a function of the place alone, so
//! the same Plant is made at every level and in any order (ADR 0003).

use super::place::Spot;
use super::*;
use crate::biomes::{Biome, Plant};

/// The patches that one kind leads are the cells of a jittered grid of points this many Voxels
/// apart (102 m): 50 to 150 m across on the ground.
pub(super) const LEAD_SPACING: f64 = 2048.0;
/// The part of the leading kinds' chance that a patch gives its own.
pub(super) const LEAD_SHARE: f64 = 0.8;
/// A patch's edge is moved by a noise this many Voxels wide (25.6 m) by up to [`EDGE_WARP`]
/// (30 m), and each tree by up to [`EDGE_DITHER`] (10 m): no edge is straight or sharp.
const EDGE_CELL: i32 = 512;
const EDGE_WARP: f64 = 600.0;
const EDGE_DITHER: f64 = 200.0;
/// Old forest: this share of the cells of a grid 205 m apart, 100 to 300 m across.
pub(super) const OLD_SPACING: f64 = 4096.0;
pub(super) const OLD_CELLS: f64 = 0.05;
/// A small grove is round the point of a cell of a grid 51 m apart, within [`GROVE_RADIUS`]
/// (16 m), and its own kind takes [`GROVE_TAKES`] of the trees there.
const GROVE_SPACING: f64 = 1024.0;
const GROVE_RADIUS: f64 = 320.0;
const GROVE_TAKES: f64 = 0.85;
/// A planting is in a cell 51 m wide: a tree alone, a pair (8 m) or a row (30 m), its trees within
/// [`ROW_HALF_WIDTH`] (2 m) of the line.
const ROW_CELL: f64 = 1024.0;
const ROW_HALF_WIDTH: f64 = 40.0;
const PAIR_HALF: f64 = 80.0;
const ROW_HALF: f64 = 300.0;
/// How much colder (degrees) and drier (share of moisture) than its Biome's own Climate a place is
/// for a kind's `cool` and `dry` to count in full, and the least its chance is multiplied by.
const TEMPERATURE_SPAN: f64 = 5.0;
const MOISTURE_SPAN: f64 = 0.2;
const CLIMATE_LEAST: f64 = 0.15;
/// The chance of a log in old forest, to that of one outside.
const OLD_LOGS: f64 = 2.0;

const EDGE_SALT: u64 = 0x1f83_d9ab_fb41_bd6b;
const LEAD_SALT: u64 = 0x9b05_688c_2b3e_6c1f;
const OLD_SALT: u64 = 0x510e_527f_ade6_82d1;
const GROVE_SALT: u64 = 0xa54f_f53a_5f1d_36f1;
const ROW_SALT: u64 = 0x3c6e_f372_fe94_f82b;
/// What tells the draw of a cell from the place of its point.
const DRAW: u64 = 0xbb67_ae85_84ca_a73b;

/// What the forest is where a tree grows.
#[derive(Clone, Copy)]
pub(super) struct Forest {
    /// Whether it is an old-forest patch.
    pub(super) old: bool,
    /// The tree's place with the patches' edges moved, in Voxels.
    at: [f64; 3],
}

/// A number from 0 to 1 from 21 bits of a hash.
fn share_of(hash: u64) -> f64 {
    (hash & 0x001f_ffff) as f64 / f64::from(1u32 << 21)
}

/// The point of the cell `cell` of a grid `spacing` apart, anywhere in it.
fn point_of(seed: u64, cell: [i32; 3], spacing: f64) -> [f64; 3] {
    let hash = crate::hash(seed, cell);
    std::array::from_fn(|a| (f64::from(cell[a]) + share_of(hash >> (21 * a))) * spacing)
}

/// The cell whose point is nearest `at`, its distance, and the cell's draw.
pub(super) fn nearest(seed: u64, at: [f64; 3], spacing: f64) -> ([i32; 3], f64, f64) {
    let home = at.map(|c| (c / spacing).floor() as i32);
    let mut best = (home, f64::INFINITY);
    for i in 0..27 {
        let cell = [
            home[0] + i % 3 - 1,
            home[1] + i / 3 % 3 - 1,
            home[2] + i / 9 - 1,
        ];
        let off = minus(point_of(seed, cell, spacing), at);
        let d = dot(off, off);
        if d < best.1 {
            best = (cell, d);
        }
    }
    let draw = share_of(crate::hash(seed ^ DRAW, best.0));
    (best.0, best.1.sqrt(), draw)
}

/// How much colder and drier than its Biome's Climate the place is, from -1 to 1 each.
fn climate_of(row: &Biome, spot: &Spot) -> (f64, f64) {
    let cool = biomes::temperature_celsius(row.temperature) - spot.temperature;
    let dry = biomes::moisture_share(row.moisture) - spot.moisture;
    (
        (cool / TEMPERATURE_SPAN).clamp(-1.0, 1.0),
        (dry / MOISTURE_SPAN).clamp(-1.0, 1.0),
    )
}

fn climate_factor(plant: &Plant, (cool, dry): (f64, f64)) -> f64 {
    1.0 + plant.cool * cool + plant.dry * dry
}

/// The `row`'s entries of a `mode`, in the order of its list.
fn of_mode(row: &Biome, mode: Mode) -> impl Iterator<Item = (Kind, &Plant)> {
    row.plants.iter().filter_map(move |p| {
        Kind::parse(&p.kind)
            .filter(|(_, m)| *m == mode)
            .map(|(kind, _)| (kind, p))
    })
}

/// The kind of `entries` whose share holds `draw`, the shares laid end to end.
fn drawn<'a>(entries: impl Iterator<Item = (Kind, &'a Plant)>, draw: f64) -> Option<Kind> {
    let mut left = draw;
    for (kind, plant) in entries {
        if left < plant.density {
            return Some(kind);
        }
        left -= plant.density;
    }
    None
}

/// Moves the chances of the trees that stand anywhere, and of those by water: each by how the
/// place's Climate differs from the Biome's, and then towards the leading kind that the patch's
/// draw `patch` names. The chances of each of the two add up to what they did, so a patch has as
/// many trees as any other place, and over many patches each kind has its own chance.
pub(super) fn mix(
    plants: &[Plant],
    entries: &mut [(Kind, Mode, f64)],
    climate: (f64, f64),
    patch: f64,
) {
    for mode in [Mode::Anywhere, Mode::Riparian] {
        let of = |e: &(Kind, Mode, f64)| e.1 == mode && e.0.leaf().is_some();
        let before: f64 = entries.iter().filter(|e| of(e)).map(|e| e.2).sum();
        for (e, plant) in entries.iter_mut().zip(plants).filter(|(e, _)| of(e)) {
            e.2 *= climate_factor(plant, climate).max(CLIMATE_LEAST);
        }
        let after: f64 = entries.iter().filter(|e| of(e)).map(|e| e.2).sum();
        if after <= 0.0 {
            continue;
        }
        let scale = before / after;
        for e in entries.iter_mut().filter(|e| of(e)) {
            e.2 *= scale;
        }
        let led: f64 = entries
            .iter()
            .zip(plants)
            .filter(|(e, p)| of(e) && p.lead)
            .map(|(e, _)| e.2)
            .sum();
        let mut left = patch * led;
        let mut found = false;
        for (e, _) in entries
            .iter_mut()
            .zip(plants)
            .filter(|(e, p)| of(e) && p.lead)
        {
            let chance = e.2;
            let mine = !found && left < chance;
            found |= mine;
            left -= chance;
            e.2 = (1.0 - LEAD_SHARE) * chance + if mine { LEAD_SHARE * led } else { 0.0 };
        }
    }
}

/// The most that the chances of a `row`'s Plants of a `layer` add up to, anywhere in it.
pub(super) fn most_of(layer: Layer, row: &Biome) -> f64 {
    // The middle storey's shares are the row's own and not entries.
    if layer == Layer::Middle {
        return row.young + row.bushes;
    }
    layer_entries(layer, row)
        .map(|(kind, mode, density)| match mode {
            Mode::Bank | Mode::Grove | Mode::Row => 0.0,
            _ if kind == Kind::Log => density * kind.pack() * OLD_LOGS,
            _ => density * kind.pack(),
        })
        .sum()
}

pub(super) fn has_row(row: &Biome) -> bool {
    of_mode(row, Mode::Row).next().is_some()
}

/// The kind that a planting of draw `draw` has at `spot`: only where the place is at least as warm
/// and dry as the entry's `cool` and `dry` ask, on the Biome's own ground.
pub(super) fn row_kind(row: &Biome, spot: &Spot, draw: f64) -> Option<Kind> {
    if !spot.own || spot.snowy {
        return None;
    }
    let climate = climate_of(row, spot);
    drawn(
        of_mode(row, Mode::Row).filter(|(_, p)| climate_factor(p, climate) >= 1.0),
        draw,
    )
}

impl Planet {
    /// The place with the patches' edges moved: by a noise, so that they wind, and each tree by
    /// its own draw, so that they mingle.
    pub(super) fn patch_place(&self, anchor: [f64; 3], dither: [f64; 3]) -> [f64; 3] {
        let at = anchor.map(|c| c.round() as i32);
        std::array::from_fn(|a| {
            let seed = self.map.seed() ^ EDGE_SALT.rotate_left(a as u32 * 21);
            anchor[a]
                + crate::value_noise(seed, at, EDGE_CELL, &mut None) * EDGE_WARP
                + (dither[a] - 0.5) * 2.0 * EDGE_DITHER
        })
    }

    /// The draw of the patch at `at`, and whether it is old forest.
    pub(super) fn patch_of(&self, at: [f64; 3]) -> (f64, bool) {
        let (_, _, lead) = nearest(self.map.seed() ^ LEAD_SALT, at, LEAD_SPACING);
        let (_, _, old) = nearest(self.map.seed() ^ OLD_SALT, at, OLD_SPACING);
        (lead, old < OLD_CELLS)
    }

    /// Makes `entries`, the chances of the `row`'s trees at `spot`, those of its patch.
    pub(super) fn forest(
        &self,
        row: &Biome,
        spot: &Spot,
        entries: &mut [(Kind, Mode, f64)],
        dice: &mut Dice,
    ) -> Forest {
        let at = self.patch_place(spot.anchor, std::array::from_fn(|_| dice.next()));
        let (patch, old) = self.patch_of(at);
        mix(&row.plants, entries, climate_of(row, spot), patch);
        if old {
            for e in entries.iter_mut().filter(|e| e.0 == Kind::Log) {
                e.2 *= OLD_LOGS;
            }
        }
        Forest { old, at }
    }

    /// The tree that grows where one of `kind` was drawn: a small grove's kind, or a riverside
    /// one, or `kind` itself. Neither adds a tree.
    pub(super) fn substitute(
        &self,
        row: &Biome,
        spot: &Spot,
        kind: Kind,
        forest: &Forest,
        dice: &mut Dice,
    ) -> Kind {
        let fits = |k: &Kind| spot.slope <= k.max_slope();
        let climate = climate_of(row, spot);
        let groves =
            || of_mode(row, Mode::Grove).filter(|(_, p)| climate_factor(p, climate) >= 1.0);
        if groves().next().is_some() {
            let (_, away, draw) = nearest(self.map.seed() ^ GROVE_SALT, forest.at, GROVE_SPACING);
            if away < GROVE_RADIUS
                && let Some(grove) = drawn(groves(), draw).filter(fits)
                && dice.next() < GROVE_TAKES
            {
                return grove;
            }
        }
        let bank: f64 = of_mode(row, Mode::Bank).map(|(_, p)| p.density).sum();
        if bank > 0.0 {
            let draw = dice.next();
            if draw < bank
                && self.by_water(spot.up)
                && let Some(riverside) = drawn(of_mode(row, Mode::Bank), draw).filter(fits)
            {
                return riverside;
            }
        }
        kind
    }

    /// The draw of the planting whose ground `up` is, if it is one's.
    pub(super) fn planting(&self, up: [f64; 3]) -> Option<f64> {
        // On the sphere of the sea, so that it is known before the ground's height is.
        let at = up.map(|c| c * self.shape.sea);
        let cell = at.map(|c| (c / ROW_CELL).floor() as i32);
        let seed = self.map.seed() ^ ROW_SALT;
        let (draw, shape) = (crate::hash(seed ^ DRAW, cell), crate::hash(seed, cell));
        // Its middle is far enough inside the cell for the whole row to be.
        let centre: [f64; 3] = std::array::from_fn(|a| {
            (f64::from(cell[a]) + 0.35 + 0.3 * share_of(shape >> (21 * a))) * ROW_CELL
        });
        let off = minus(at, centre);
        let off = plus(off, up, -dot(off, up));
        let way: [f64; 3] = std::array::from_fn(|a| share_of(draw >> (21 * a)) - 0.5);
        let way = unit(plus(way, up, -dot(way, up)))?;
        let half = match share_of(crate::hash(seed ^ DRAW ^ 1, cell)) {
            kind if kind < 0.5 => 0.0,
            kind if kind < 0.7 => PAIR_HALF,
            _ => ROW_HALF,
        };
        let along = dot(off, way).clamp(-half, half);
        let aside = plus(off, way, -along);
        (dot(aside, aside) < ROW_HALF_WIDTH * ROW_HALF_WIDTH)
            .then(|| share_of(crate::hash(seed ^ DRAW ^ 2, cell)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::planet::tests::planet;
    use crate::planet::trees::tests::texels_of;

    fn row(name: &str) -> &'static Biome {
        let table = biomes::table();
        table.get(table.find(name).expect(name))
    }

    fn chances(row: &Biome) -> Vec<(Kind, Mode, f64)> {
        layer_entries(Layer::Trees, row)
            .map(|(kind, mode, density)| (kind, mode, density * kind.pack()))
            .collect()
    }

    #[test]
    fn a_patch_has_a_leading_kind_and_as_many_trees_as_any_other() {
        let row = row("Temperate forest");
        let plain = chances(row);
        let total: f64 = plain.iter().map(|e| e.2).sum();
        let mut mean = vec![0.0; plain.len()];
        let draws = 2000;
        for i in 0..draws {
            let mut entries = plain.clone();
            mix(
                &row.plants,
                &mut entries,
                (0.0, 0.0),
                (f64::from(i) + 0.5) / f64::from(draws),
            );
            assert!((entries.iter().map(|e| e.2).sum::<f64>() - total).abs() < 1e-9);
            let (led, most) = entries
                .iter()
                .zip(&row.plants)
                .filter(|(_, p)| p.lead)
                .fold((0.0, 0.0f64), |(sum, most), (e, _)| {
                    (sum + e.2, most.max(e.2))
                });
            assert!(most >= LEAD_SHARE * led, "patch {i}: {most} of {led}");
            for (mean, e) in mean.iter_mut().zip(&entries) {
                *mean += e.2 / f64::from(draws);
            }
        }
        for (mean, e) in mean.iter().zip(&plain) {
            assert!((mean - e.2).abs() < 1e-3, "{:?}: {mean} for {}", e.0, e.2);
        }
    }

    #[test]
    fn a_colder_place_has_more_fir_and_pine_and_no_more_trees() {
        let row = row("Temperate forest");
        let of = |climate: (f64, f64)| {
            let mut entries = chances(row);
            // A draw per thousand, so that the patches average out.
            let mut mean = vec![0.0; entries.len()];
            for i in 0..1000 {
                entries = chances(row);
                mix(
                    &row.plants,
                    &mut entries,
                    climate,
                    (f64::from(i) + 0.5) / 1000.0,
                );
                for (mean, e) in mean.iter_mut().zip(&entries) {
                    *mean += e.2 / 1000.0;
                }
            }
            let share = |kind: Kind| -> f64 {
                entries
                    .iter()
                    .zip(&mean)
                    .filter(|(e, _)| e.0 == kind && e.1 == Mode::Anywhere)
                    .map(|(_, mean)| *mean)
                    .sum()
            };
            (
                share(Kind::Fir) + share(Kind::Pine),
                mean.iter().sum::<f64>(),
            )
        };
        let (mild, total) = of((0.0, 0.0));
        let (cold, same) = of((1.0, 0.0));
        assert!(cold > 1.4 * mild, "{mild} and {cold}");
        assert!((same - total).abs() < 1e-3, "{total} and {same}");
        // Smoothly: a tenth of the way is about a tenth of the difference.
        let (near, _) = of((0.1, 0.0));
        assert!(near > mild && near - mild < 0.2 * (cold - mild));
    }

    /// Along lines over the ground a patch is some tens of metres to cross, and old forest is
    /// about one step in twenty.
    #[test]
    fn the_patches_are_50_to_150_m_across_and_old_forest_is_about_a_twentieth() {
        let planet = planet();
        let radius = planet.sea_radius();
        let lead = planet.map().seed() ^ LEAD_SALT;
        let step = 3.0 * M;
        let (mut patches, mut steps, mut old) = (0usize, 0usize, 0usize);
        for (line, up) in texels_of("Temperate forest", 48).into_iter().enumerate() {
            let (ahead, aside) = tangents(up);
            let way = if line % 2 == 0 { ahead } else { aside };
            let mut last = None;
            for i in 0..2000 {
                let anchor = plus(up.map(|c| c * radius), way, f64::from(i) * step);
                let at = planet.patch_place(anchor, [0.5; 3]);
                let (cell, _, _) = nearest(lead, at, LEAD_SPACING);
                patches += usize::from(last != Some(cell));
                last = Some(cell);
                old += usize::from(planet.patch_of(at).1);
                steps += 1;
            }
        }
        // A line crosses a patch off its middle: its mean way through is under its width.
        let across = steps as f64 * step / M / patches as f64;
        let old = old as f64 / steps as f64;
        eprintln!("a patch is {across:.0} m to cross; old forest is {old:.3} of the ground");
        assert!((35.0..=120.0).contains(&across), "{across}");
        assert!((0.025..=0.085).contains(&old), "{old}");
    }

    /// Lush valley: the willow is what stands by the water.
    #[test]
    fn a_riverside_has_its_own_trees() {
        let planet = planet();
        let share = |wet: bool| {
            let (mut willow, mut all) = (0usize, 0usize);
            let places = texels_of("Lush valley", 3000)
                .into_iter()
                .filter(|&up| planet.by_water(up) == wet)
                .step_by(if wet { 4 } else { 1 })
                .take(120);
            for up in places {
                let (low, high) = crate::planet::trees::tests::box_at(up, 240.0);
                for site in planet.plant_sites(low, high) {
                    if planet.by_water(unit(site.anchor).expect("off the centre")) != wet {
                        continue;
                    }
                    willow += usize::from(site.kind == Kind::Willow);
                    all += 1;
                }
            }
            assert!(all > 100, "{all} trees, by water: {wet}");
            willow as f64 / all as f64
        };
        let (bank, away) = (share(true), share(false));
        eprintln!("willow by water {bank:.2}, away {away:.2}");
        assert!(bank > 2.0 * away && bank > away + 0.15, "{bank} and {away}");
    }

    #[test]
    fn a_planting_is_a_small_part_of_the_ground() {
        let planet = planet();
        let up = texels_of("Meadow", 1)[0];
        let (ahead, aside) = tangents(up);
        let at = up.map(|c| c * planet.sea_radius());
        let n = 600;
        let planted = (0..n * n)
            .filter(|&k| {
                let p = plus(
                    plus(at, ahead, f64::from(k % n) * 2.0 * M),
                    aside,
                    f64::from(k / n) * 2.0 * M,
                );
                planet.planting(unit(p).expect("off the centre")).is_some()
            })
            .count();
        let share = planted as f64 / f64::from(n * n);
        assert!((0.002..=0.05).contains(&share), "{share}");
    }
}
