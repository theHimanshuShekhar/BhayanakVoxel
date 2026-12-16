//! Finds a ground-level view of the highest range on the dev board's map: prints
//! `lat lon bearing pitch` for `client lookdev --at ... --look ...`.
//!
//! `BHAYANAK_TERRAIN_LOOK=A|B|C|D|REF320 RADIUS_KM=100 cargo run --release -p planet-gen --example range_view`

// The board's viewing direction is a development coordinate, not generator output.
#![allow(clippy::disallowed_methods)]

use brick_store::VOXELS_PER_METRE;
use planet_gen::planet::{Planet, tangents};
use planet_gen::world_map::{ELEVATION_UNITS_PER_METRE, cache, scaling};

fn norm(v: [f64; 3]) -> [f64; 3] {
    let l = v.iter().map(|c| c * c).sum::<f64>().sqrt();
    v.map(|c| c / l)
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|k| a[k] * b[k]).sum()
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn main() {
    let km: u32 = std::env::var("RADIUS_KM").map_or(100, |v| v.parse().expect("RADIUS_KM"));
    let radius = scaling::radius_voxels(km);
    let dir = cache::default_dir();
    let loaded = cache::load_or_build(
        dir.as_deref(),
        0xB4A7_A9AC,
        2048,
        radius,
        machine::threads(),
    );
    let map = loaded.map;
    let size = map.size();
    let (mut peak, mut peak_elev) = ([0.0; 3], i16::MIN);
    for f in 0..6 {
        for j in 0..size {
            for i in 0..size {
                let t = map.texel(f, i, j);
                if t.elevation > peak_elev && !t.is_ocean() {
                    peak_elev = t.elevation;
                    peak = map.texel_direction(f, i, j);
                }
            }
        }
    }
    let planet = Planet::new(map);
    let radius_m = f64::from(planet.radius()) / VOXELS_PER_METRE;
    let (ahead, aside) = tangents(peak);
    let mut best: Option<([f64; 3], f64)> = None;
    for k in 0..32 {
        let bearing = f64::from(k) * std::f64::consts::TAU / 32.0;
        let tan: [f64; 3] =
            std::array::from_fn(|a| ahead[a] * bearing.cos() + aside[a] * bearing.sin());
        let angle = 12_000.0 / radius_m;
        let u = norm(std::array::from_fn(|a| {
            peak[a] * angle.cos() + tan[a] * angle.sin()
        }));
        if planet.map().elevation_at(u) < 0.0 {
            continue;
        }
        let h = planet.ground_height(u) / VOXELS_PER_METRE;
        if best.is_none_or(|(_, hh)| h < hh) {
            best = Some((u, h));
        }
    }
    let (u, ground_m) = best.expect("land around the peak");
    // The local north is the component of +y in the tangent plane.
    let nym = [0.0, 1.0, 0.0];
    let north = norm(std::array::from_fn(|a| nym[a] - u[a] * u[1]));
    let east = cross(u, north);
    let toward = norm(std::array::from_fn(|a| peak[a] - u[a] * dot(peak, u)));
    let bearing = dot(toward, east)
        .atan2(dot(toward, north))
        .to_degrees()
        .rem_euclid(360.0);
    let peak_m = f64::from(peak_elev) / f64::from(ELEVATION_UNITS_PER_METRE);
    let pitch = (peak_m - ground_m).atan2(12_000.0).to_degrees() * 0.35;
    let lat = u[1].clamp(-1.0, 1.0).asin().to_degrees();
    let lon = u[2].atan2(u[0]).to_degrees();
    println!("{lat:.6} {lon:.6} {bearing:.2} {pitch:.2}");
}
