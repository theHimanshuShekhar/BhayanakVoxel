//! Throwaway (#787): the timer of `planet_gen::parts` counts nothing while it is off and changes
//! no brick when it is on. A test binary of its own, because the switch is the whole process's.

use brick_store::{Brick, BrickCoord, BrickSource};
use planet_gen::parts::{self, PARTS};
use planet_gen::planet::{Planet, PlanetSource};
use planet_gen::world_map::WorldMap;

/// The bricks at and next to the ground under a few directions, at every level up to 9.
fn bricks(planet: &Planet) -> Vec<(bool, Brick)> {
    let source = PlanetSource::new(planet.clone());
    let sea = planet.sea_radius();
    let mut made = Vec::new();
    for d in [
        [1.0, 0.0, 0.0],
        [0.48, 0.6, 0.64],
        [-0.36, 0.48, -0.8],
        [0.0, -0.6, 0.8],
    ] {
        let radius = sea + planet.ground_height(d.map(|c| c * sea)).max(0.0);
        for level in 0..10 {
            let width = f64::from(8u32 << level);
            for step in [-1.0, 0.0, 1.0] {
                let coord = BrickCoord(
                    d.map(|c: f64| (c * (radius + step * width) / width).floor() as i32),
                );
                made.push((source.air_below(level, coord), source.brick(level, coord)));
            }
        }
    }
    made
}

#[test]
fn the_timer_counts_nothing_while_off_and_changes_no_brick() {
    let planet = Planet::new(WorldMap::for_tests(0xB4A7_A9AC));
    parts::take();
    let off = bricks(&planet);
    assert_eq!(parts::take(), [0; PARTS], "the timer counted while off");

    parts::enable();
    let on = bricks(&planet);
    assert!(
        parts::take().iter().sum::<u64>() > 0,
        "the timer counted nothing while on"
    );
    assert!(off == on, "a brick differs with the timer on");
}
