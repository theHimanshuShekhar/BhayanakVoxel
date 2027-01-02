//! The GPU's ground for a place that is built all at once ([`caves::fill_with`]): the light test
//! set (#828) makes its ground as the game does now (#562, #846), where the game would. The maker
//! is the game's own ([`crate::loader::gpu_maker`]); only who asks it differs. A family it refuses
//! (a river, a Cave, a far level) is the processor's, as in the game, and a Plant pass is always
//! the processor's.
//!
//! The bricks are the processor's, bit for bit (ADR 0003, and the maker's tests), and they are
//! held in the order the families were wanted in, whatever order the answers come in. At level 0
//! the GPU leaves out more of the bricks that nothing can see, because its fill knows which are
//! full.
//!
//! [`caves::fill_with`]: super::caves::fill_with

use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

use brick_store::{
    BrickCoord, BrickStore, Family, FamilyAsk, MakerPoll, Region, RegionAsk, RegionMaker,
};
use planet_gen::planet::Planet;
use render::overlay::GroundChoice;
use render::{Offscreen, Scene};

use crate::loader::gpu_maker::{self, GpuMaker, Handle, MakerState};

/// Bricks along a region's edge, as a shift: what the loader asks by (#768).
const REGION_SHIFT: u32 = 3;
/// With no answer for this long the maker is given up, and the processor makes the rest.
const STALLED: Duration = Duration::from_secs(60);

/// The maker, started.
pub(crate) struct GpuGround {
    maker: GpuMaker,
    handle: Option<Handle>,
    next: u64,
    /// The families it has made, and the ones of its levels it left to the processor.
    pub made: u64,
    pub left: u64,
}

impl GpuGround {
    /// The maker for `planet`, where the game would make ground on the GPU
    /// ([`gpu_maker::decision`], which `--gpu-regions` and a low-end machine turn off). `None`
    /// where it would not, or where there is no GPU that can.
    pub fn start(planet: &Planet) -> Option<Self> {
        let decision = gpu_maker::decision(GroundChoice::Automatic);
        if !decision.gpu {
            eprintln!("ground: made by the processor ({:?})", decision.why);
            return None;
        }
        match Self::on(planet) {
            Ok(ground) => {
                eprintln!("ground: made by the GPU");
                Some(ground)
            }
            Err(why) => {
                eprintln!("ground: made by the processor, the GPU cannot: {why}");
                None
            }
        }
    }

    /// The maker for `planet` on this machine's GPU, whatever the machine.
    fn on(planet: &Planet) -> Result<Self, String> {
        let gpu = Offscreen::new(64, 36, &Scene::default()).map_err(|e| e.to_string())?;
        let (maker, handle) = gpu_maker::maker();
        handle.start_in_background(gpu.side_device_maker(), planet.clone());
        while handle.state() == MakerState::Starting {
            std::thread::sleep(Duration::from_millis(1));
        }
        let state = handle.state();
        if state != MakerState::Running {
            handle.stop();
            return Err(format!("{state:?}"));
        }
        // Nothing is drawn while a place is built: a loading screen, with no limit on the fill's
        // GPU time.
        handle.frame(0.0, None, true);
        Ok(Self {
            maker,
            handle: Some(handle),
            next: 0,
            made: 0,
            left: 0,
        })
    }

    /// The families of `wanted` (a brick and its level, nearest first) that the GPU makes, by
    /// their brick. The others are the processor's.
    pub fn families(
        &mut self,
        store: &BrickStore,
        wanted: &[(usize, BrickCoord)],
    ) -> HashMap<(usize, BrickCoord), Family> {
        // The asks, in the order their first families were wanted.
        let mut regions: BTreeMap<Region, usize> = BTreeMap::new();
        let mut asks: Vec<RegionAsk> = Vec::new();
        let mut levels: HashMap<u64, usize> = HashMap::new();
        for &(level, parent) in wanted {
            if level == 0 || !self.maker.takes(level - 1) {
                continue;
            }
            let region = Region::of_family(level, parent, REGION_SHIFT);
            let at = *regions.entry(region).or_insert_with(|| {
                let id = self.next;
                self.next += 1;
                levels.insert(id, level);
                asks.push(RegionAsk {
                    id,
                    region,
                    epoch: 0,
                    urgency: id,
                    families: Vec::new(),
                });
                asks.len() - 1
            });
            if asks[at].families.iter().any(|f| f.parent == parent) {
                continue;
            }
            let held = (parent.children().into_iter().enumerate())
                .filter(|(_, child)| store.holds(level - 1, *child))
                .fold(0, |held, (i, _)| held | 1 << i);
            asks[at].families.push(FamilyAsk { parent, held });
        }

        let mut out = HashMap::new();
        let mut asks = asks.into_iter().peekable();
        let mut flying: HashMap<u64, u64> = HashMap::new();
        let mut answered = Instant::now();
        while asks.peek().is_some() || !flying.is_empty() {
            // No more at once than the maker says it wants, as the loader has it.
            let room = (self.maker.wanted_in_flight().max(1)).saturating_sub(flying.len());
            let batch: Vec<RegionAsk> = asks.by_ref().take(room).collect();
            if !batch.is_empty() {
                flying.extend(batch.iter().map(|a| (a.id, a.families.len() as u64)));
                self.maker.ask(batch);
            }
            match self.maker.poll() {
                MakerPoll::Done(done) => {
                    answered = Instant::now();
                    let (Some(asked), Some(level)) =
                        (flying.remove(&done.id), levels.get(&done.id))
                    else {
                        continue;
                    };
                    match done.families {
                        Some(families) => {
                            self.made += asked;
                            out.extend(families.into_iter().map(|f| ((*level, f.parent), f)));
                        }
                        None => self.left += asked,
                    }
                }
                MakerPoll::NotYet if answered.elapsed() < STALLED => {
                    std::thread::sleep(Duration::from_micros(200));
                }
                // The processor makes what is left, here and from now on.
                MakerPoll::NotYet | MakerPoll::Gone => {
                    eprintln!("warning: the GPU stopped making ground");
                    self.stop();
                    break;
                }
            }
        }
        out
    }

    fn stop(&mut self) {
        if let Some(handle) = self.handle.take() {
            handle.stop();
        }
    }
}

impl Drop for GpuGround {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use brick_store::{Brick, VOXELS_PER_METRE};
    use planet_gen::world_map::WorldMap;
    use render::lod::Bands;

    use super::*;
    use crate::bench::caves;

    /// A small place by the Spawn, built with `ground`.
    fn built(planet: &Planet, ground: Option<&mut GpuGround>) -> BrickStore {
        let at = planet.spawn();
        let mut store =
            planet.crust_around(at, 10 * VOXELS_PER_METRE as i32, crate::RING_LEVELS - 1);
        crate::loader::hold_guard(&mut store, planet, crate::loader::GUARD_FIRST + 2);
        let mut scene = crate::planet_scene(&store, at, Bands::with_d0(20.0), planet.max_radius())
            .expect("a scene");
        caves::fill_with(&mut scene, &mut store, at, ground).expect("filled");
        store
    }

    fn full(brick: &Brick) -> bool {
        (0..512u32)
            .map(|i| [i % 8, i / 8 % 8, i / 64].map(|c| c as u8))
            .all(|at| brick.get(at).is_some())
    }

    fn held(store: &BrickStore, level: usize) -> Vec<BrickCoord> {
        let store = store.level(level).expect("a level");
        store.sorted_coords()
    }

    #[test]
    fn the_gpus_ground_of_a_place_is_the_processors() {
        let planet = Planet::new(WorldMap::for_tests(3));
        let cpu = built(&planet, None);
        let mut ground = GpuGround::on(&planet).expect("a GPU");
        let gpu = built(&planet, Some(&mut ground));
        assert!(ground.made > 0, "the GPU made no family");
        // And the same again: nothing hangs on which answer came first.
        let again = built(&planet, Some(&mut ground));
        assert_eq!(cpu.level_count(), gpu.level_count());
        for level in 0..cpu.level_count() {
            assert_eq!(held(&gpu, level), held(&again, level), "level {level}");
            for coord in held(&gpu, level) {
                let brick = gpu.brick_at(level, coord);
                assert!(*brick == *again.brick_at(level, coord), "{level} {coord:?}");
                assert!(cpu.holds(level, coord), "only the GPU: {level} {coord:?}");
                assert!(*brick == *cpu.brick_at(level, coord), "{level} {coord:?}");
            }
            for coord in held(&cpu, level) {
                if !gpu.holds(level, coord) {
                    let brick = cpu.brick_at(level, coord);
                    assert!(level == 0 && full(&brick), "left out: {level} {coord:?}");
                }
            }
        }
        assert_eq!(cpu.water_hash(), gpu.water_hash());
    }
}
