//! Fluids at 5 cm, a throwaway trial (#172):
//! `cargo run --release -p sim --example fluids_172 -- <check|scene|speed|bench|hash|scout>`.

mod ca;
mod scenes;
mod world;

use ca::Cfg;
use planet_gen::planet::Planet;
use planet_gen::world_map::{WORLD_MAP_SIZE, WORLD_RADIUS, cache};

const SEED: u64 = 0xB4A7_A9AC;

pub fn planet() -> Planet {
    let dir = cache::default_dir();
    let loaded = cache::load_or_build(
        dir.as_deref(),
        SEED,
        WORLD_MAP_SIZE,
        WORLD_RADIUS,
        machine::threads(),
    );
    eprintln!("world map in {:.1?}", loaded.took);
    Planet::new(loaded.map)
}

pub struct Opts {
    pub n: i32,
    pub substeps: u32,
    pub reach: i32,
    pub threads: usize,
    pub merge: bool,
    pub all26: bool,
    pub steps: u32,
    pub bytes: bool,
}

impl Opts {
    pub fn cfg(&self, up: [f64; 3]) -> Cfg {
        Cfg {
            n: self.n,
            up,
            all26: self.all26,
            reach: self.reach,
            merge: self.merge,
            threads: self.threads,
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |name: &str, default: u32| {
        args.iter()
            .position(|a| a == name)
            .map_or(default, |i| args[i + 1].parse().expect("a number"))
    };
    let has = |name: &str| args.iter().any(|a| a == name);
    let opts = Opts {
        n: get("--n", 1) as i32,
        substeps: get("--sub", 1),
        reach: get("--reach", 1) as i32,
        threads: get("--threads", machine::threads() as u32) as usize,
        merge: !has("--colour"),
        all26: !has("--faces"),
        steps: get("--steps", 6000),
        bytes: !has("--no-bytes"),
    };
    let what = args.get(1).map_or("", String::as_str);
    match args.first().map(String::as_str) {
        Some("check") => scenes::check(&opts),
        Some("scene") => scenes::scene(what, &opts),
        Some("speed") => scenes::speed(what, &opts),
        Some("bench") => scenes::bench(what, &opts),
        Some("hash") => scenes::hash(what, &opts),
        _ => eprintln!(
            "check | scene <breach|sand|river> | speed <dam|fall> | bench <rain|calm|breach> | hash <scene>"
        ),
    }
}
