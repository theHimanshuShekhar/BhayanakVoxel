//! Water with pressure and momentum on 10 cm cells, a throwaway trial (#696):
//! `cargo run --release -p sim --example fluids_696 -- <pond|dam|fall|upipe|box|gaps|river|bench|hash>`.
//! `run.sh` runs the whole measuring set.

#[path = "../fluids_172/ca.rs"]
#[allow(dead_code, clippy::all)]
mod ca;
mod flow;
mod method;
mod old;
mod scenes;
#[cfg(test)]
mod tests;
mod world;

use method::Water;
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

#[derive(Clone, Copy, PartialEq)]
pub enum Method {
    /// The cellular automaton of #172.
    Old,
    /// Pressure and momentum.
    New,
}

pub struct Opts {
    pub method: Method,
    pub threads: usize,
    pub substeps: u32,
    pub stiff: i64,
    pub damp: i64,
    pub column: bool,
    /// Ticks to run, where a scene's own limit is not wanted.
    pub steps: Option<u32>,
}

impl Opts {
    pub fn new(method: Method, threads: usize) -> Opts {
        let cfg = flow::Cfg::new(scenes::ALIGNED, threads);
        Opts {
            method,
            threads,
            substeps: cfg.substeps,
            stiff: cfg.stiff,
            damp: cfg.damp,
            column: cfg.column,
            steps: None,
        }
    }

    pub fn grid(&self, up: [f64; 3]) -> Box<dyn Water> {
        match self.method {
            Method::Old => Box::new(old::Old::new(up, self.threads)),
            Method::New => Box::new(flow::Grid::new(flow::Cfg {
                up,
                substeps: self.substeps,
                stiff: self.stiff,
                damp: self.damp,
                column: self.column,
                threads: self.threads,
            })),
        }
    }

    pub fn name(&self) -> String {
        match self.method {
            Method::Old => "old".to_string(),
            Method::New => format!(
                "new(sub {} stiff {} damp {}{})",
                self.substeps,
                self.stiff,
                self.damp,
                if self.column { "" } else { " no column" }
            ),
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .map(|i| args[i + 1].parse::<u32>().expect("a number"))
    };
    let has = |name: &str| args.iter().any(|a| a == name);
    let method = if has("--old") {
        Method::Old
    } else {
        Method::New
    };
    let mut opts = Opts::new(
        method,
        get("--threads").map_or_else(machine::threads, |n| n as usize),
    );
    opts.substeps = get("--sub").unwrap_or(opts.substeps);
    opts.stiff = get("--stiff").map_or(opts.stiff, i64::from);
    opts.damp = get("--damp").map_or(opts.damp, i64::from);
    opts.column = !has("--no-column");
    opts.steps = get("--steps");
    let what = args.get(1).map_or("", String::as_str);
    match args.first().map(String::as_str) {
        Some("pond") => scenes::pond(&opts),
        Some("dam") => scenes::dam(&opts),
        Some("fall") => scenes::fall(&opts),
        Some("upipe") => scenes::upipe(&opts),
        Some("box") => scenes::rest(&opts),
        Some("gaps") => scenes::gaps(&opts),
        Some("river") => scenes::rivers(&opts),
        Some("bench") => scenes::bench(what, &opts, get("--cells").unwrap_or(50_000)),
        Some("hash") => scenes::hash(&opts),
        _ => eprintln!(
            "pond | dam | fall | upipe | box | gaps | river | bench <surface|falling> [--cells n] | hash; --old, --threads, --sub, --stiff, --damp, --no-column, --steps"
        ),
    }
}
