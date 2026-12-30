//! Simulation logic shared by the server and the in-process single-player server.

mod brush;
mod character;
mod edit;
mod ground;
mod movement;
pub mod persist;
mod prediction;
mod server;
mod world_clock;

use std::time::Duration;

pub use brush::{
    BrickCache, BrickChange, CACHE_BRICKS, Change, MAX_COORD, Plan, Reads, axes, examined,
    examined_box, plan, plan_bricks, plan_bricks_from, plan_from,
};
pub use character::{Cell, Character, Content, Occupancy, TICK_DT};
pub use edit::{
    EDIT_REACH, EditBudget, EditReport, MAX_BRUSH_RADIUS, MAX_SMOOTH_RADIUS, MIN_DIG_SECONDS,
    OPS_PER_SECOND, SECONDS_PER_HARDNESS, SMOOTH_WEIGHT, Undo, VOXEL_BURST, VOXELS_PER_SECOND,
    WORK_BURST, WORK_PER_SECOND, apply, apply_plan, apply_plan_from, dig_seconds, dig_ticks,
    target_hardness, validate, within_reach, work, write_plan_from,
};
pub use ground::{Footing, Ground};
pub use movement::{ConfigError, Movement, MovementConfig};
pub use prediction::{Predictor, SharedStore, same_tool};
pub use server::{Outcome, SaveCosts, Server, ServerHandle, TICK_RATE_HZ, spawn};
pub use world_clock::{
    DAYS_PER_SEASON, DEFAULT_DAY_LENGTH_SECONDS, NEW_PLANET_DAY, WorldClock, YEAR_DAYS,
};

/// Fixed-timestep accumulator: turns elapsed wall-clock time into a whole number of ticks.
pub struct FixedTimestep {
    step: Duration,
    max_ticks_per_advance: u32,
    accumulator: Duration,
}

impl FixedTimestep {
    /// `max_ticks_per_advance` bounds the catch-up after a stall (spiral of death).
    pub fn new(step: Duration, max_ticks_per_advance: u32) -> Self {
        Self {
            step,
            max_ticks_per_advance,
            accumulator: Duration::ZERO,
        }
    }

    /// Adds `elapsed` and returns how many ticks to run now.
    pub fn advance(&mut self, elapsed: Duration) -> u32 {
        self.accumulator += elapsed;
        let mut ticks = 0;
        while self.accumulator >= self.step {
            self.accumulator -= self.step;
            ticks += 1;
            if ticks == self.max_ticks_per_advance {
                self.accumulator = Duration::ZERO;
                break;
            }
        }
        ticks
    }

    /// Time left until the next tick is due.
    pub fn until_next_tick(&self) -> Duration {
        self.step - self.accumulator
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: Duration = Duration::from_micros(16_667);

    #[test]
    fn one_step_elapsed_runs_one_tick() {
        let mut clock = FixedTimestep::new(STEP, 5);
        assert_eq!(clock.advance(STEP), 1);
    }

    #[test]
    fn partial_steps_accumulate_across_advances() {
        let mut clock = FixedTimestep::new(STEP, 5);
        let half = STEP / 2;
        assert_eq!(clock.advance(half), 0);
        assert_eq!(clock.advance(half), 1);
        assert_eq!(clock.advance(half), 0);
    }

    #[test]
    fn a_long_stall_is_clamped_and_the_backlog_dropped() {
        let mut clock = FixedTimestep::new(STEP, 5);
        assert_eq!(clock.advance(STEP * 100), 5);
        assert_eq!(clock.advance(Duration::ZERO), 0);
    }

    #[test]
    fn until_next_tick_counts_down_the_remaining_step() {
        let mut clock = FixedTimestep::new(Duration::from_millis(10), 5);
        assert_eq!(clock.until_next_tick(), Duration::from_millis(10));
        clock.advance(Duration::from_millis(4));
        assert_eq!(clock.until_next_tick(), Duration::from_millis(6));
    }
}
