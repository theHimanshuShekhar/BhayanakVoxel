//! What making a region of 8x8x8 bricks costs on one thread (#562), and how much of it is
//! `solid_below`, `air_below`, the bricks and the rest. It asks what the loader's families ask.
//! `cargo run --release -p planet-gen --example below_cost [-- runs]`
//!
//! A region is 64 families. For each: the bricks under the parent, their water, which of the eight
//! are solid or air, and whether the 24 bricks beside them are solid.

use std::cell::Cell;
use std::sync::Arc;
use std::time::Instant;

use brick_store::{
    Brick, BrickCoord, BrickSource, ChildAnswers, Memoized, VOXELS_PER_METRE, WaterEntry,
    children_generated_plants, children_water,
};
use planet_gen::planet::plain::Region;
use planet_gen::planet::{Planet, PlanetSource};
use planet_gen::world_map::{WORLD_MAP_SIZE, WorldMap};

/// Regions for each place and level.
const REGIONS: usize = 4;

#[derive(Default, Clone, Copy)]
struct Part {
    calls: u64,
    yes: u64,
    nanos: u64,
}

/// The source that the families read, with what is asked of it counted and timed.
#[derive(Debug)]
struct Timed<'a> {
    inner: &'a dyn BrickSource,
    solid: Cell<Part>,
    air: Cell<Part>,
    bricks: Cell<Part>,
}

impl std::fmt::Debug for Part {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} calls", self.calls)
    }
}

// The harness is on one thread; `BrickSource` asks for `Sync`.
unsafe impl Sync for Timed<'_> {}

fn timed<T>(cell: &Cell<Part>, yes: impl Fn(&T) -> bool, f: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let out = f();
    let mut part = cell.get();
    part.calls += 1;
    part.yes += u64::from(yes(&out));
    part.nanos += start.elapsed().as_nanos() as u64;
    cell.set(part);
    out
}

impl BrickSource for Timed<'_> {
    fn brick(&self, level: usize, coord: BrickCoord) -> Brick {
        timed(&self.bricks, |_| false, || self.inner.brick(level, coord))
    }
    fn solid_below(&self, level: usize, coord: BrickCoord) -> bool {
        timed(&self.solid, |&v| v, || self.inner.solid_below(level, coord))
    }
    fn air_below(&self, level: usize, coord: BrickCoord) -> bool {
        timed(&self.air, |&v| v, || self.inner.air_below(level, coord))
    }
    fn two_pass(&self, level: usize) -> bool {
        self.inner.two_pass(level)
    }
    fn ground_brick(&self, level: usize, coord: BrickCoord) -> Brick {
        timed(
            &self.bricks,
            |_| false,
            || self.inner.ground_brick(level, coord),
        )
    }
    fn plant_brick(&self, level: usize, coord: BrickCoord) -> Brick {
        self.inner.plant_brick(level, coord)
    }
    fn has_plants(&self, level: usize, coord: BrickCoord, ground: &Brick) -> bool {
        timed(
            &self.bricks,
            |_| false,
            || self.inner.has_plants(level, coord, ground),
        )
    }
    fn clear_water(&self, level: usize, coord: BrickCoord) -> bool {
        self.inner.clear_water(level, coord)
    }
    fn see_through(&self, level: usize, coord: BrickCoord) -> bool {
        self.inner.see_through(level, coord)
    }
    fn builds_to_find_air(&self) -> bool {
        self.inner.builds_to_find_air()
    }
    fn water_in_reach(&self, level: usize, coord: BrickCoord) -> bool {
        self.inner.water_in_reach(level, coord)
    }
    fn water(&self, level: usize, coord: BrickCoord, brick: &Brick) -> Option<WaterEntry> {
        self.inner.water(level, coord, brick)
    }
}

/// The 64 families of `region`, as the loader makes them.
fn make(source: &dyn BrickSource, region: Region) {
    let level = usize::from(region.level);
    let half = region.bricks as i32 / 2;
    for i in 0..half * half * half {
        let at = [i % half, i / half % half, i / half / half];
        let parent = BrickCoord(std::array::from_fn(|a| region.first[a] / 2 + at[a]));
        let (bricks, plants, _) = children_generated_plants(source, level + 1, parent, |_| false);
        std::hint::black_box(children_water(source, level, &bricks));
        std::hint::black_box(ChildAnswers::of(source, level + 1, parent));
        let first = parent.0.map(|c| c * 2);
        for face in 0..6 {
            for n in 0..4 {
                let mut c = first;
                let axis = face / 2;
                c[axis] += if face % 2 == 0 { -1 } else { 2 };
                c[(axis + 1) % 3] += n & 1;
                c[(axis + 2) % 3] += n >> 1;
                std::hint::black_box(source.solid_below(level, BrickCoord(c)));
            }
        }
        std::hint::black_box((bricks, plants));
    }
}

/// The first [`REGIONS`] regions of `level` that the ground runs through, ring by ring out from
/// `at` (Voxels); at level 0 only plain ones.
fn regions(planet: &Planet, at: [f64; 3], level: u8) -> Vec<Region> {
    let width = f64::from(8u32 << level);
    let home = Region::holding(level, BrickCoord(at.map(|c| (c / width).floor() as i32)));
    let side = Region::BRICKS as i32;
    let span = width * f64::from(Region::BRICKS);
    let mut found = Vec::new();
    for ring in 0..40_i32 {
        for z in -ring..=ring {
            for y in -ring..=ring {
                for x in -ring..=ring {
                    if x.abs().max(y.abs()).max(z.abs()) != ring || found.len() >= REGIONS {
                        continue;
                    }
                    let first = std::array::from_fn(|a| home.first[a] + [x, y, z][a] * side);
                    let region = Region { first, ..home };
                    let middle: [f64; 3] =
                        std::array::from_fn(|a| f64::from(first[a]) * width + span / 2.0);
                    let radius = middle.iter().map(|c| c * c).sum::<f64>().sqrt();
                    let sea = planet.sea_radius();
                    let ground = sea + planet.ground_height(middle.map(|c| c * sea / radius));
                    if (ground.max(sea) - radius).abs() > span / 2.0 {
                        continue;
                    }
                    if level == 0 && planet.plain(region).is_err() {
                        continue;
                    }
                    found.push(region);
                }
            }
        }
        if found.len() >= REGIONS {
            break;
        }
    }
    found
}

/// The Spawn and the first coast east of it.
fn places(planet: &Planet) -> [(&'static str, [f64; 3]); 2] {
    let spawn = planet.spawn();
    let sea = planet.sea_radius();
    let length = spawn.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = spawn.map(|c| c / length);
    let flat = (up[0] * up[0] + up[1] * up[1]).sqrt();
    let east = [-up[1] / flat, up[0] / flat, 0.0];
    let coast = (4..8000)
        .find_map(|step| {
            let angle = f64::from(step) * 25.0 * VOXELS_PER_METRE / sea;
            let through: [f64; 3] = std::array::from_fn(|a| up[a] + east[a] * angle);
            let long = through.iter().map(|c| c * c).sum::<f64>().sqrt();
            let at = through.map(|c| c * sea / long);
            let height = planet.ground_height(at);
            (height < 0.0).then(|| at.map(|c| c * (sea + height) / sea))
        })
        .expect("a coast east of the Spawn");
    [("Spawn", spawn), ("coast", coast)]
}

fn main() {
    let runs: usize = std::env::args()
        .nth(1)
        .map_or(3, |a| a.parse().expect("a number of runs"));
    let map = Arc::new(WorldMap::generate(1, WORLD_MAP_SIZE));
    let finder = Planet::from_shared_map(map.clone());
    let places = places(&finder);
    let asked: Vec<(&str, u8, Vec<Region>)> = places
        .iter()
        .flat_map(|&(name, at)| (0..5).map(move |level| (name, at, level)))
        .map(|(name, at, level)| (name, level, regions(&finder, at, level)))
        .collect();
    println!(
        "ms a region, one thread: run, table, place, level, regions, total, solid_below, \
         air_below, bricks, rest; calls a region (true) for solid_below and air_below"
    );
    for run in 1..=runs {
        for shared in [false, true] {
            for (name, level, found) in &asked {
                // Nothing kept from the run before.
                let plain = PlanetSource::new(Planet::from_shared_map(map.clone()));
                let memo;
                let inner: &dyn BrickSource = if shared {
                    memo = Memoized::new(plain);
                    &memo
                } else {
                    &plain
                };
                let source = Timed {
                    inner,
                    solid: Cell::default(),
                    air: Cell::default(),
                    bricks: Cell::default(),
                };
                let start = Instant::now();
                for &region in found {
                    make(&source, region);
                }
                let total = start.elapsed().as_secs_f64() * 1e3;
                let n = found.len().max(1) as f64;
                let ms = |p: Part| p.nanos as f64 / 1e6 / n;
                let (solid, air, bricks) =
                    (source.solid.get(), source.air.get(), source.bricks.get());
                let total = total / n;
                println!(
                    "{run} {} {name} {level} {} {total:.2} {:.2} {:.2} {:.2} {:.2}  {:.0} ({:.0}) {:.0} ({:.0})",
                    if shared { "table" } else { "bare" },
                    found.len(),
                    ms(solid),
                    ms(air),
                    ms(bricks),
                    total - ms(solid) - ms(air) - ms(bricks),
                    solid.calls as f64 / n,
                    solid.yes as f64 / n,
                    air.calls as f64 / n,
                    air.yes as f64 / n,
                );
            }
        }
    }
}
