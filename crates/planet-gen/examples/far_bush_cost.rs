//! Temporary (not committed): counts the bricks of levels 3, 4 and 5 in one forest area, and the
//! CPU time to make them all on one thread.
use brick_store::BrickCoord;
use planet_gen::planet::Planet;
use planet_gen::planet::levers::Levers;
use planet_gen::world_map::cache;
use planet_gen::world_map::{NO_LAKE, SEA_LEVEL, WORLD_RADIUS, WorldMap};

fn cpu() -> f64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
    t.tv_sec as f64 + t.tv_nsec as f64 * 1e-9
}

fn middle_of(map: &WorldMap, name: &str) -> (usize, u32, u32) {
    let id = planet_gen::biomes::table().find(name).expect("biome");
    let size = map.size();
    let mut found = Vec::new();
    for face in 0..6 {
        for j in 0..size {
            for i in 0..size {
                let t = map.texel(face, i, j);
                if t.biome == id
                    && t.elevation >= SEA_LEVEL
                    && t.drainage < 100
                    && t.lake == NO_LAKE
                {
                    found.push((face, i, j));
                }
            }
        }
    }
    found[found.len() / 2]
}

fn main() {
    let rounds: usize = std::env::args()
        .nth(1)
        .map_or(3, |v| v.parse().expect("rounds"));
    let dir = cache::default_dir();
    let map = cache::load_or_build(
        dir.as_deref(),
        0xB4A7_A9AC,
        2048,
        WORLD_RADIUS,
        machine::threads(),
    )
    .map;
    let profile = machine::profile();
    let levers = Levers::for_profile(&profile);
    println!("{levers:?}");
    let planet = Planet::new(map).with_levers(levers);
    let (face, i, j) = middle_of(planet.map(), "Temperate forest");
    let direction = planet.map().texel_direction(face, i, j);
    let length = direction.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = direction.map(|d| d / length);
    let at = up.map(|u| u * (planet.sea_radius() + planet.ground_height(up)));
    println!("level bricks not_air mixed solid_voxels cpu_ms_median");
    for level in 3..=5usize {
        let width = 8.0 * f64::from(1u32 << level);
        let centre = at.map(|c| (c / width).floor() as i32);
        // 40 m each way, 80 m each way at level 5.
        let half: i32 = match level {
            3 => 12,
            4 => 6,
            _ => 6,
        };
        let mut coords = Vec::new();
        for z in -half..=half {
            for y in -half..=half {
                for x in -half..=half {
                    coords.push(BrickCoord([centre[0] + x, centre[1] + y, centre[2] + z]));
                }
            }
        }
        let (mut not_air, mut mixed, mut solid) = (0usize, 0usize, 0u64);
        let mut times = Vec::new();
        for round in 0..rounds {
            let start = cpu();
            for &c in &coords {
                let brick = std::hint::black_box(planet.coarse_brick(level, c));
                if round == 0 {
                    not_air += usize::from(!brick.is_air());
                    mixed += usize::from(!brick.is_uniform());
                    solid += brick
                        .solid_mask()
                        .iter()
                        .map(|w| u64::from(w.count_ones()))
                        .sum::<u64>();
                }
            }
            times.push((cpu() - start) * 1000.0);
        }
        times.sort_by(f64::total_cmp);
        println!(
            "{level} {} {not_air} {mixed} {solid} {:.1}",
            coords.len(),
            times[times.len() / 2]
        );
    }
}
