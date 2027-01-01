//! Temporary (#562): writes a look-dev shot list of a reef coast and a frozen sea's edge on the
//! client's pinned Planet.
use planet_gen::biomes;
use planet_gen::planet::Planet;
use planet_gen::world_map::{WORLD_MAP_SIZE, cache};

type V = [f64; 3];

fn unit(v: V) -> V {
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    v.map(|c| c / n)
}

fn mix(a: V, b: V, t: f64) -> V {
    unit(std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t))
}

/// The way from `a` to `b` along the ground at `p`.
fn tangent(p: V, a: V, b: V) -> V {
    let d: V = std::array::from_fn(|k| b[k] - a[k]);
    let along: f64 = (0..3).map(|k| d[k] * p[k]).sum();
    unit(std::array::from_fn(|k| d[k] - p[k] * along))
}

fn spot(name: &str, d: V, height: f64) -> String {
    let (lat, lon) = (d[1].asin().to_degrees(), d[2].atan2(d[0]).to_degrees());
    format!("{name} = {{ lat = {lat:.6}, lon = {lon:.6}, height = {height}, from = \"sea\" }}\n")
}

fn main() {
    let out = std::env::args().nth(1).expect("the shot list's path");
    let dir = cache::default_dir();
    let map = cache::load_or_build(
        dir.as_deref(),
        0xB4A7_A9AC,
        WORLD_MAP_SIZE,
        2_000_000,
        machine::threads(),
    )
    .map;
    let planet = Planet::new(map);
    let map = planet.map();
    let sea = planet.sea_radius();
    let size = map.size();
    let m = |metres: f64| metres * 20.0;
    let height = |d: V| planet.ground_height(d.map(|c| c * sea));
    let biome = |d: V| biomes::table().get(planet.biome_at(d.map(|c| c * sea), 1.0));
    let step = |p: V, way: V, metres: f64| -> V {
        unit(std::array::from_fn(|k| p[k] + way[k] * m(metres) / sea))
    };

    // Coast pairs (land texel, sea neighbour), every so often.
    let mut pairs = Vec::new();
    for face in 0..6 {
        for j in (1..size - 1).step_by(7) {
            for i in 1..size - 1 {
                if map.texel(face, i, j).elevation < 0 {
                    continue;
                }
                for (a, b) in [(i - 1, j), (i + 1, j), (i, j - 1), (i, j + 1)] {
                    if map.texel(face, a, b).elevation < 0 {
                        pairs.push((
                            unit(map.texel_direction(face, i, j)),
                            unit(map.texel_direction(face, a, b)),
                        ));
                        break;
                    }
                }
            }
        }
    }
    let every = (pairs.len() / 6000).max(1);
    let coasts = machine::par_map(
        &pairs.into_iter().step_by(every).collect::<Vec<_>>(),
        16,
        machine::threads(),
        |&(land, wet)| {
            // Warm coasts only: ask the map's Biome first, it is cheap.
            if biome(wet).reef_depth == 0 || !(height(land) > 0.0 && height(wet) < 0.0) {
                return None;
            }
            let (mut dry, mut under) = (0.0, 1.0);
            for _ in 0..24 {
                let mid = (dry + under) / 2.0;
                if height(mix(land, wet, mid)) > 0.0 {
                    dry = mid;
                } else {
                    under = mid;
                }
            }
            let shore = mix(land, wet, under);
            let way = tangent(shore, land, wet);
            let reef = f64::from(biome(step(shore, way, 15.0)).reef_depth);
            let depths = [4.0, 8.0, 14.0, 22.0, 32.0].map(|d| -height(step(shore, way, d)));
            if reef == 0.0
                || depths
                    .iter()
                    .any(|&d| !(m(0.4)..reef.min(m(9.0))).contains(&d))
            {
                return None;
            }
            // A low shore with land behind it, so that the camera sees over it.
            let inland = [-4.0, -12.0, -30.0].map(|d| height(step(shore, way, d)));
            if inland.iter().any(|&h| h < 0.0) || inland[2] > m(12.0) {
                return None;
            }
            // Best: deepening gently to about 4 m.
            let score = (depths[2] - m(2.5)).abs() + (depths[4] - m(4.0)).abs();
            Some((score, shore, way, depths))
        },
    );
    let best = coasts
        .into_iter()
        .flatten()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .expect("a reef coast");
    let (_, shore, way, depths) = best;
    let side = unit([
        way[1] * shore[2] - way[2] * shore[1],
        way[2] * shore[0] - way[0] * shore[2],
        way[0] * shore[1] - way[1] * shore[0],
    ]);
    println!(
        "reef coast: {} depths {:?} m",
        biome(step(shore, way, 15.0)).name,
        depths.map(|d| (d / 2.0).round() / 10.0)
    );

    // Sea texels where a freezing Biome meets one that does not.
    let mut sides = Vec::new();
    for face in 0..6 {
        for j in (1..size - 1).step_by(11) {
            for i in 1..size - 2 {
                let (a, b) = (map.texel(face, i, j), map.texel(face, i + 1, j));
                if a.elevation < -40 && b.elevation < -40 {
                    sides.push((
                        unit(map.texel_direction(face, i, j)),
                        unit(map.texel_direction(face, i + 1, j)),
                    ));
                }
            }
        }
    }
    let every = (sides.len() / 400_000).max(1);
    let edges = machine::par_map(
        &sides.into_iter().step_by(every).collect::<Vec<_>>(),
        256,
        machine::threads(),
        |&(a, b)| {
            let (fa, fb) = (biome(a).sea_ice, biome(b).sea_ice);
            (fa != fb).then(|| if fa { (a, b) } else { (b, a) })
        },
    );
    let (ice, open) = edges
        .into_iter()
        .flatten()
        .filter(|&(a, b)| height(a) < -m(6.0) && height(b) < -m(6.0))
        .next()
        .expect("a frozen sea's edge");
    let (mut frozen, mut free) = (0.0, 1.0);
    for _ in 0..24 {
        let mid = (frozen + free) / 2.0;
        if biome(mix(ice, open, mid)).sea_ice {
            frozen = mid;
        } else {
            free = mid;
        }
    }
    let edge = mix(ice, open, free);
    let into_ice = tangent(edge, open, ice);
    println!("frozen edge: {} meets {}", biome(ice).name, biome(open).name);

    let mut text = String::new();
    let mut shot = |name: &str, at: V, high: f64, look: V, low: f64| {
        text += &format!("[[shot]]\nname = \"{name}\"\nsun = 45\n");
        text += &spot("at", at, high);
        text += &spot("look", look, low);
        text += "\n";
    };
    // From over the water, along and towards the shore.
    let at = step(step(shore, way, 24.0), side, 14.0);
    shot("reef coast low", at, 5.0, step(shore, way, 4.0), -2.0);
    let at = step(step(shore, way, 60.0), side, 35.0);
    shot("reef coast wide", at, 30.0, step(shore, way, 5.0), -2.0);
    // From over the open water towards the ice.
    let at = step(edge, into_ice, -20.0);
    shot("frozen edge low", at, 6.0, step(edge, into_ice, 10.0), 0.0);
    let at = step(edge, into_ice, -150.0);
    shot("frozen edge high", at, 90.0, step(edge, into_ice, 60.0), 0.0);
    std::fs::write(&out, &text).expect("write the shot list");
    println!("{text}");
}
