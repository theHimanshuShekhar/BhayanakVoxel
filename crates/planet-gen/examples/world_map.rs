//! Generates a world map and dumps its layers as PNGs for the dev to eyeball, then prints how
//! long it took and what it covers: the ocean share, the land masses, the greatest summit, the
//! massifs over 6 km, and the shares of the Landform families (the figures #290 reports).
//!
//! `cargo run --release -p planet-gen --example world_map -- [SIZE] [OUT_DIR] [SEED]`
//!
//! SIZE is the texels along a face (default 4096, the real Planet); OUT_DIR defaults to
//! `world-map`. Each layer (elevation, the Landform family, the plates, erosion, biomes, allowances)
//! is drawn as the unfolded cube, with +y (north) on top, in the cross of faces below, at no more
//! than 512 pixels a face. Neighbouring faces meet without a seam, which is how to see that the
//! map has none.
//!
//! ```text
//!        +y
//!   -x   +z   +x   -z
//!        -y
//! ```

use std::path::Path;
use std::time::Instant;

use brick_store::VOXELS_PER_METRE;
use planet_gen::biomes::{self, temperature_celsius};
use planet_gen::formation::crystal_allowance;
use planet_gen::world_map::{self, ErosionMode};
use planet_gen::world_map::{
    ELEVATION_UNITS_PER_METRE, Family, NO_LAKE, NO_RECEIVER, PEAK, SEA_LEVEL, TRENCH, Texel,
    WORLD_RADIUS, WorldMap,
};

const FACE_PIXELS: u32 = 512;

type Rgb = [u8; 3];

/// The cube point of pixel `(s, t)` of a face in the cross, each in `[-1, 1]`, `t` upwards.
fn cube_point(cell: (u32, u32), s: f64, t: f64) -> [f64; 3] {
    match cell {
        (1, 0) => [s, 1.0, -t],
        (0, 1) => [-1.0, t, s],
        (1, 1) => [s, t, 1.0],
        (2, 1) => [1.0, t, -s],
        (3, 1) => [-s, t, -1.0],
        _ => [s, -1.0, t],
    }
}

fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    std::array::from_fn(|k| (f64::from(a[k]) + (f64::from(b[k]) - f64::from(a[k])) * t) as u8)
}

/// Metres in `units` of the map's elevations and erosion ([`ELEVATION_UNITS_PER_METRE`] to the
/// metre).
fn metres(units: i16) -> f64 {
    f64::from(units) / f64::from(ELEVATION_UNITS_PER_METRE)
}

/// The peak and the trench in metres: what the colours are scaled by, so that the images keep
/// their look when the relief changes (#287 made it four times as tall).
fn peak_m() -> f64 {
    f64::from(PEAK) / VOXELS_PER_METRE
}

fn trench_m() -> f64 {
    f64::from(TRENCH) / VOXELS_PER_METRE
}

fn elevation_colour(texel: Texel) -> Rgb {
    let e = metres(texel.elevation);
    // Ocean runs to the trench; land is lowland to a fifth of the peak, then hills up to three
    // fifths, then rock whitening to snow at the peak.
    let high = e / peak_m();
    if texel.is_ocean() {
        mix([70, 130, 210], [8, 16, 70], -e / trench_m())
    } else if high < 0.2 {
        mix([60, 140, 60], [170, 150, 90], high / 0.2)
    } else if high < 0.6 {
        mix([170, 150, 90], [130, 130, 130], (high - 0.2) / 0.4)
    } else {
        mix([130, 130, 130], [255, 255, 255], (high - 0.6) / 0.4)
    }
}

/// Red where erosion took height away, blue where it laid it down: full at a fortieth of the
/// peak (50 m at the old 2 km relief, 200 m at 8 km).
fn erosion_colour(texel: Texel) -> Rgb {
    let e = metres(texel.erosion);
    let strength = e.abs() / (peak_m() / 40.0);
    mix(
        [235, 235, 235],
        if e > 0.0 {
            [200, 20, 20]
        } else {
            [20, 40, 200]
        },
        strength,
    )
}

/// The drainage: the land in grey by height, and the water that drains through a texel in blue
/// from a fortieth of the texels' log to the most (16 per doubling: 96 is 64 texels, 160 about a
/// thousand).
fn drainage_colour(texel: Texel) -> Rgb {
    if texel.is_ocean() {
        return mix(
            [20, 40, 90],
            [8, 16, 50],
            -metres(texel.elevation) / trench_m(),
        );
    }
    let grey = 60.0 + 150.0 * (metres(texel.elevation) / peak_m()).sqrt().min(1.0);
    let land = [grey as u8; 3];
    let d = f64::from(texel.drainage);
    if d < 64.0 {
        land
    } else {
        mix(
            land,
            [30, 120, 255],
            0.35 + 0.65 * ((d - 64.0) / 120.0).min(1.0),
        )
    }
}

/// The dominant receiver: a hue for each of the eight directions, bright where much drains and
/// dark where little does, so that the grain of the routing and its grid bias show.
fn receiver_colour(texel: Texel) -> Rgb {
    if texel.is_ocean() {
        return [15, 25, 60];
    }
    let hues: [Rgb; 8] = [
        [255, 70, 70],
        [70, 255, 255],
        [255, 255, 70],
        [70, 70, 255],
        [255, 150, 60],
        [60, 255, 120],
        [255, 90, 255],
        [140, 200, 90],
    ];
    if texel.receiver == NO_RECEIVER {
        return [255, 255, 255];
    }
    let hue = hues[usize::from(texel.receiver)];
    mix(
        [20, 20, 20],
        hue,
        0.35 + 0.65 * f64::from(texel.drainage) / 255.0,
    )
}

/// The lakes: cyan by the lake's depth over the ground, on land in grey by height.
fn lake_colour(texel: Texel) -> Rgb {
    if texel.is_ocean() {
        return [25, 40, 90];
    }
    let grey = 60.0 + 150.0 * (metres(texel.elevation) / peak_m()).sqrt().min(1.0);
    let land = [grey as u8; 3];
    if texel.lake == NO_LAKE {
        return land;
    }
    let depth = metres(texel.lake - texel.elevation.min(texel.lake));
    mix([140, 240, 255], [0, 60, 220], depth / 60.0)
}

/// The colour of a Biome of the table (#293), by name: greens for the forests and the grass, sand
/// and reds for the dry, whites and blues for the cold, greys for the bare rock of a range.
fn biome_rgb(name: &str) -> Rgb {
    match name {
        "Glacial peaks" => [235, 240, 250],
        "Alpine highlands" => [130, 170, 120],
        "Rocky mountains" => [140, 130, 120],
        "Jungle mountains" => [20, 110, 70],
        "Arid peaks" => [185, 150, 110],
        "Lush valley" => [120, 200, 90],
        "Boreal valley" => [60, 110, 90],
        "Wetlands" => [70, 140, 130],
        "Tundra valley" => [170, 180, 170],
        "Sandstone valley" => [210, 130, 80],
        "Meadow" => [150, 205, 100],
        "Temperate forest" => [40, 130, 50],
        "Jungle" => [0, 170, 60],
        "Savanna" => [200, 180, 80],
        "Desert dunes" => [235, 205, 120],
        "Cold steppe" => [170, 170, 120],
        "Snowy plains" => [250, 252, 255],
        "Sandy beach" => [250, 235, 170],
        "Mangrove coast" => [20, 110, 90],
        "Rocky cliff coast" => [110, 100, 100],
        "Frozen coast" => [200, 225, 235],
        "Warm shelf" => [60, 190, 200],
        "Temperate shelf" => [40, 120, 180],
        "Frozen sea" => [190, 215, 240],
        "Warm deep" => [20, 90, 160],
        "Temperate deep" => [15, 50, 120],
        "Polar deep" => [60, 80, 130],
        _ => [128, 128, 128],
    }
}

fn biome_colour(texel: Texel) -> Rgb {
    biome_rgb(&biomes::table().get(texel.biome).name)
}

/// The temperature of a texel, from violet (-50 °C) through blue, green and yellow to red (50 °C).
fn temperature_colour(texel: Texel) -> Rgb {
    let t = f64::from(texel.temperature) / 255.0;
    let stops: [Rgb; 5] = [
        [120, 40, 200],
        [40, 90, 230],
        [60, 200, 90],
        [250, 220, 50],
        [230, 40, 30],
    ];
    let x = t * 4.0;
    let k = (x as usize).min(3);
    mix(stops[k], stops[k + 1], x - k as f64)
}

/// The moisture of land, from tan (dry) to deep blue (wet); the sea is dark.
fn moisture_colour(texel: Texel) -> Rgb {
    if texel.is_ocean() {
        return [15, 20, 45];
    }
    mix(
        [225, 190, 120],
        [20, 70, 190],
        f64::from(texel.moisture) / 255.0,
    )
}

/// Each Formation allowance adds its own colour to a dark land or ocean (#297): the crystals' (the
/// Biome rows' allowance, else the crystal country that the texel stores).
fn allowance_colour(texel: Texel) -> Rgb {
    let colours: [(f64, Rgb); 1] = [(crystal_allowance(&texel), [255, 0, 255])];
    let mut rgb: Rgb = if texel.is_ocean() {
        [10, 10, 30]
    } else {
        [45, 45, 45]
    };
    for (allowance, colour) in colours {
        if allowance > 0.0 {
            rgb = std::array::from_fn(|k| rgb[k].saturating_add(colour[k] / 2));
        }
    }
    rgb
}

/// The Landform family's colour (the prototype's palette), shaded a little by the height so that
/// the ranges' ridges read.
fn family_colour(texel: Texel) -> Rgb {
    let base: Rgb = match texel.family {
        Family::Range => [150, 80, 60],
        Family::Plateau => [230, 190, 80],
        Family::Canyon => [190, 50, 70],
        Family::Valley => [60, 160, 90],
        Family::Plains => [190, 215, 120],
        Family::Coast => [240, 140, 200],
        Family::Ocean => [30, 55, 110],
    };
    if texel.is_ocean() {
        return mix(base, [8, 16, 50], -metres(texel.elevation) / trench_m());
    }
    mix(
        base,
        [255, 255, 255],
        0.35 * metres(texel.elevation) / peak_m(),
    )
}

/// A colour for a plate: hashed from its number, brighter if it is continental.
fn plate_colour((plate, continental): (u8, bool)) -> Rgb {
    let h = u32::from(plate).wrapping_mul(0x9E37_79B1) >> 8;
    let c: Rgb = [
        (h & 255) as u8,
        ((h >> 8) & 255) as u8,
        ((h >> 16) & 255) as u8,
    ];
    if continental {
        mix(c, [255, 255, 255], 0.35)
    } else {
        mix(c, [0, 0, 40], 0.55)
    }
}

fn dump(map: &WorldMap, path: &Path, colour: fn(Texel) -> Rgb) {
    dump_with(map, path, |_, texel| colour(texel));
}

/// A layer that is not a texel's: `colour(index, texel)` with the texel's index (face by face,
/// row by row).
fn dump_with(map: &WorldMap, path: &Path, colour: impl Fn(usize, Texel) -> Rgb) {
    let face = map.size().min(FACE_PIXELS);
    let (width, height) = (4 * face, 3 * face);
    let mut pixels = vec![0u8; (width * height * 3) as usize];
    for (cx, cy) in [(1, 0), (0, 1), (1, 1), (2, 1), (3, 1), (1, 2)] {
        for py in 0..face {
            for px in 0..face {
                let s = 2.0 * (f64::from(px) + 0.5) / f64::from(face) - 1.0;
                let t = 1.0 - 2.0 * (f64::from(py) + 0.5) / f64::from(face);
                let direction = cube_point((cx, cy), s, t);
                let (which, i, j) = map.locate(direction);
                let index = index_of(map.size(), which, i, j);
                let rgb = colour(index, map.texel(which, i, j));
                let at = (((cy * face + py) * width + cx * face + px) * 3) as usize;
                pixels[at..at + 3].copy_from_slice(&rgb);
            }
        }
    }
    let file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&pixels)
        .unwrap();
}

fn index_of(size: u32, face: usize, i: u32, j: u32) -> usize {
    (face * size as usize + j as usize) * size as usize + i as usize
}

fn split(size: u32, index: usize) -> (usize, u32, u32) {
    let size = size as usize;
    let (face, rest) = (index / (size * size), index % (size * size));
    (face, (rest % size) as u32, (rest / size) as u32)
}

/// Labels the connected texels (four neighbours, across face edges) for which `mask` holds, by
/// union-find with the lower index the root: a label for each texel of the mask (`u32::MAX` for
/// the rest).
fn label(map: &WorldMap, mask: &[bool]) -> Vec<u32> {
    let size = map.size();
    let mut parent: Vec<u32> = (0..mask.len() as u32).collect();
    fn root(parent: &mut [u32], mut k: u32) -> u32 {
        while parent[k as usize] != k {
            parent[k as usize] = parent[parent[k as usize] as usize];
            k = parent[k as usize];
        }
        k
    }
    for index in 0..mask.len() {
        if !mask[index] {
            continue;
        }
        let (face, i, j) = split(size, index);
        for side in [1, 3] {
            let (f, a, b) = map.neighbour(face, i, j, side);
            let other = index_of(size, f, a, b);
            if mask[other] {
                let (x, y) = (
                    root(&mut parent, index as u32),
                    root(&mut parent, other as u32),
                );
                parent[x.max(y) as usize] = x.min(y);
            }
        }
    }
    (0..mask.len())
        .map(|k| {
            if mask[k] {
                root(&mut parent, k as u32)
            } else {
                u32::MAX
            }
        })
        .collect()
}

/// How many steps (of four-neighbour moves, across face edges) each texel is from a texel of
/// `seed`, up to `depth`: `u32::MAX` beyond it.
fn reach_of(map: &WorldMap, seed: &[bool], depth: u32) -> Vec<u32> {
    let size = map.size();
    let mut reach: Vec<u32> = seed.iter().map(|&s| if s { 0 } else { u32::MAX }).collect();
    let mut frontier: Vec<usize> = (0..seed.len()).filter(|&k| seed[k]).collect();
    for d in 1..=depth {
        let mut next = Vec::new();
        for &k in &frontier {
            let (face, i, j) = split(size, k);
            for side in 0..4 {
                let (f, a, b) = map.neighbour(face, i, j, side);
                let other = index_of(size, f, a, b);
                if reach[other] == u32::MAX {
                    reach[other] = d;
                    next.push(other);
                }
            }
        }
        frontier = next;
    }
    reach
}

/// The shares of the Biomes (#293), by area: of the land for the land Biomes and of the sea for the
/// ocean's, and the Climate of the land at 5/25/50/75/95%.
fn biome_report(map: &WorldMap) {
    let size = map.size();
    let table = biomes::table();
    let mut area = vec![0.0f64; table.len()];
    let (mut land, mut sea) = (0.0f64, 0.0f64);
    let (mut temperature, mut moisture) = (Vec::new(), Vec::new());
    for face in 0..6 {
        for j in 0..size {
            for i in 0..size {
                let t = map.texel(face, i, j);
                let w = map.texel_area(i, j);
                area[usize::from(t.biome.0)] += w;
                if t.is_ocean() {
                    sea += w;
                } else {
                    land += w;
                    temperature.push(t.temperature);
                    moisture.push(t.moisture);
                }
            }
        }
    }
    for id in table.ids() {
        let row = table.get(id);
        let ocean = row.family == Family::Ocean;
        let share = 100.0 * area[usize::from(id.0)] / if ocean { sea } else { land };
        println!(
            "biome {:>2} {:<18} {:>5.2}% of the {}",
            id.0,
            row.name,
            share,
            if ocean { "sea" } else { "land" }
        );
    }
    snowline_report(map);
    temperature.sort_unstable();
    moisture.sort_unstable();
    let at = |v: &[u8], q: f64| v[((v.len() - 1) as f64 * q) as usize];
    println!(
        "land temperature (C) at 5/25/50/75/95%: {:.0} {:.0} {:.0} {:.0} {:.0}",
        temperature_celsius(at(&temperature, 0.05)),
        temperature_celsius(at(&temperature, 0.25)),
        temperature_celsius(at(&temperature, 0.5)),
        temperature_celsius(at(&temperature, 0.75)),
        temperature_celsius(at(&temperature, 0.95)),
    );
    println!(
        "land moisture at 5/25/50/75/95%: {:.2} {:.2} {:.2} {:.2} {:.2}",
        biomes::moisture_share(at(&moisture, 0.05)),
        biomes::moisture_share(at(&moisture, 0.25)),
        biomes::moisture_share(at(&moisture, 0.5)),
        biomes::moisture_share(at(&moisture, 0.75)),
        biomes::moisture_share(at(&moisture, 0.95)),
    );
}

/// The snowline's figures (#293's review), by area: how much of the tropical land above 4.6 km, of
/// the land colder than -10 C and of the cold, wet land (colder than 0 C and wetter than 0.6) is
/// a snow Biome, and the commonest Biome of each.
fn snowline_report(map: &WorldMap) {
    let table = biomes::table();
    let size = map.size();
    let cold = biomes::temperature_byte(-10.0);
    let freezing = biomes::temperature_byte(0.0);
    let wet = biomes::moisture_byte(0.6);
    let metres =
        |t: &Texel| f64::from(t.elevation) / f64::from(world_map::ELEVATION_UNITS_PER_METRE);
    type Member<'a> = Box<dyn Fn(&Texel) -> bool + 'a>;
    let sets: [(&str, Member); 4] = [
        (
            "tropical land above 4.6 km (20 C or warmer at the sea)",
            Box::new(move |t| {
                metres(t) > 4600.0
                    && temperature_celsius(t.temperature) + 6.5 * metres(t) / 1000.0 >= 20.0
            }),
        ),
        (
            "land colder than -10 C",
            Box::new(move |t| t.temperature < cold),
        ),
        (
            "land colder than 0 C and wetter than 0.6",
            Box::new(move |t| t.temperature < freezing && t.moisture > wet),
        ),
        (
            "land above the snowline and colder than 0 C",
            Box::new(move |t| metres(t) >= biomes::SNOWLINE_METRES && t.temperature < freezing),
        ),
    ];
    for (name, member) in sets {
        let mut area = vec![0.0f64; table.len()];
        let mut total = 0.0;
        for face in 0..6 {
            for j in 0..size {
                for i in 0..size {
                    let t = map.texel(face, i, j);
                    if !t.is_ocean() && member(&t) {
                        let w = map.texel_area(i, j);
                        area[usize::from(t.biome.0)] += w;
                        total += w;
                    }
                }
            }
        }
        let snow: f64 = table
            .ids()
            .filter(|&id| table.get(id).snowy)
            .map(|id| area[usize::from(id.0)])
            .sum();
        let mut top: Vec<_> = table
            .ids()
            .map(|id| (area[usize::from(id.0)], id))
            .collect();
        top.sort_by(|a, b| b.0.total_cmp(&a.0));
        println!(
            "snowline: {name}: {:.1}% snow Biomes; {}",
            100.0 * snow / total.max(1e-9),
            top.iter()
                .take(3)
                .filter(|(a, _)| *a > 0.0)
                .map(|(a, id)| format!("{} {:.0}%", table.get(*id).name, 100.0 * a / total))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
}

/// What the PR reports of a map (#290).
fn report(map: &WorldMap) {
    let size = map.size();
    let count = 6 * (size as usize).pow(2);
    let radius_km = f64::from(map.radius()) / VOXELS_PER_METRE / 1000.0;
    let weight: Vec<f64> = (0..count)
        .map(|k| {
            let (_, i, j) = split(size, k);
            map.texel_area(i, j)
        })
        .collect();
    let total: f64 = weight.iter().sum();
    let planet_km2 = 4.0 * std::f64::consts::PI * radius_km * radius_km;
    let km2 = |w: f64| w / total * planet_km2;
    let texels: Vec<Texel> = (0..count)
        .map(|k| {
            let (face, i, j) = split(size, k);
            map.texel(face, i, j)
        })
        .collect();
    let share = |pick: &dyn Fn(&Texel) -> bool| {
        (0..count)
            .filter(|&k| pick(&texels[k]))
            .map(|k| weight[k])
            .sum::<f64>()
            / total
    };
    let ocean = share(&|t| t.is_ocean());
    let land: f64 = 1.0 - ocean;
    println!(
        "ocean {:.1}% of the area, land {:.1}%",
        ocean * 100.0,
        land * 100.0
    );
    let top = texels.iter().map(|t| t.elevation).max().unwrap();
    let bottom = texels.iter().map(|t| t.elevation).min().unwrap();
    println!(
        "greatest summit {:.0} m, deepest trench {:.0} m",
        metres(top),
        -metres(bottom)
    );
    // Land masses.
    let is_land: Vec<bool> = texels.iter().map(|t| !t.is_ocean()).collect();
    let labels = label(map, &is_land);
    let mut area = std::collections::BTreeMap::<u32, f64>::new();
    for k in 0..count {
        if labels[k] != u32::MAX {
            *area.entry(labels[k]).or_default() += weight[k];
        }
    }
    let mut masses: Vec<f64> = area.values().map(|&w| km2(w)).collect();
    masses.sort_by(|a, b| b.total_cmp(a));
    let continents = masses.iter().filter(|&&a| a >= 50_000.0).count();
    // The prototype's measure (#246): land masses of 20 000 km2 or more, and the share of the
    // land that the greatest of them is (a supercontinent is a large share).
    let land_km2 = masses.iter().sum::<f64>();
    println!(
        "{} continents of 20 000 km2 or more (the prototype's measure), the largest is {:.1}% of the land",
        masses.iter().filter(|&&a| a >= 20_000.0).count(),
        100.0 * masses.first().copied().unwrap_or(0.0) / land_km2.max(1.0)
    );
    let islands = masses
        .iter()
        .filter(|&&a| (1_000.0..50_000.0).contains(&a))
        .count();
    println!(
        "{continents} continents (land masses of 50 000 km2 or more), {islands} islands of 1 000 to 50 000 km2, {} smaller",
        masses.len() - continents - islands
    );
    // Continents proper: the land with its necks narrower than 30 km cut (eroded 15 km, labelled).
    {
        let texel_km = std::f64::consts::FRAC_PI_2 * radius_km / f64::from(size);
        let depth = (15.0 / texel_km).ceil() as u32;
        let sea: Vec<bool> = is_land.iter().map(|&l| !l).collect();
        let from_sea = reach_of(map, &sea, depth);
        let core: Vec<bool> = from_sea.iter().map(|&r| r == u32::MAX).collect();
        let pieces = label(map, &core);
        let mut area = std::collections::BTreeMap::<u32, f64>::new();
        for k in 0..count {
            if pieces[k] != u32::MAX {
                *area.entry(pieces[k]).or_default() += weight[k];
            }
        }
        let mut big: Vec<f64> = area.values().map(|&w| km2(w)).collect();
        big.sort_by(|a, b| b.total_cmp(a));
        println!(
            "{} continents once the necks under 30 km are cut (cores over 20 000 km2), the cores' km2: {}",
            big.iter().filter(|&&a| a >= 20_000.0).count(),
            big.iter()
                .take(10)
                .map(|a| format!("{a:.0}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    let top_masses: Vec<String> = masses.iter().take(8).map(|a| format!("{a:.0}")).collect();
    println!("the biggest land masses, km2: {}", top_masses.join(", "));
    // Massifs: the texels over 6 km, joined across 40 km.
    let high = 6_000.0 * f64::from(ELEVATION_UNITS_PER_METRE);
    let hot: Vec<usize> = (0..count)
        .filter(|&k| f64::from(texels[k].elevation) > high)
        .collect();
    let texel_km = std::f64::consts::FRAC_PI_2 * radius_km / f64::from(size);
    let depth = (40.0 / texel_km) as u32;
    let mut reach = vec![u32::MAX; count];
    let mut frontier: Vec<usize> = hot.clone();
    for &k in &hot {
        reach[k] = 0;
    }
    for d in 1..=depth {
        let mut next = Vec::new();
        for &k in &frontier {
            let (face, i, j) = split(size, k);
            for side in 0..4 {
                let (f, a, b) = map.neighbour(face, i, j, side);
                let other = index_of(size, f, a, b);
                if reach[other] == u32::MAX {
                    reach[other] = d;
                    next.push(other);
                }
            }
        }
        frontier = next;
    }
    let near: Vec<bool> = reach.iter().map(|&r| r != u32::MAX).collect();
    let massifs = label(map, &near);
    let mut ids: Vec<u32> = hot.iter().map(|&k| massifs[k]).collect();
    ids.sort_unstable();
    ids.dedup();
    println!(
        "{} massifs over 6 km ({} texels over 6 km, {:.4}% of the land)",
        ids.len(),
        hot.len(),
        100.0 * hot.iter().map(|&k| weight[k]).sum::<f64>() / total / land
    );
    println!("land shares of the families:");
    for family in Family::ALL {
        if family == Family::Ocean {
            continue;
        }
        println!(
            "  {family:?} {:.2}% of the land",
            100.0 * share(&|t| t.family == family) / land
        );
    }
    println!(
        "ocean family {:.1}% of the area",
        100.0 * share(&|t| t.family == Family::Ocean)
    );
    let _ = (WORLD_RADIUS, SEA_LEVEL);
}

/// Land within 2 texels of a plate edge: its share of the land and of the texels steeper than 45
/// degrees (a jump across the plates' edges would put steep texels there, #290 review).
fn steep_at_edges(map: &WorldMap, plates: &[(u8, bool)]) {
    let size = map.size();
    let count = 6 * (size as usize).pow(2);
    let edge: Vec<bool> = (0..count)
        .map(|k| {
            let (f, i, j) = split(size, k);
            (0..4).any(|side| {
                let (f2, a, b) = map.neighbour(f, i, j, side);
                plates[index_of(size, f2, a, b)].0 != plates[k].0
            })
        })
        .collect();
    let reach = reach_of(map, &edge, 2);
    // Inland only: the coast's own steps (and a coast is where a continent's plate ends) are not
    // what the plates' edges do.
    let sea: Vec<bool> = (0..count)
        .map(|k| {
            let (f, i, j) = split(size, k);
            map.texel(f, i, j).is_ocean()
        })
        .collect();
    let from_sea = reach_of(map, &sea, 3);
    let units = f64::from(map.radius()) * f64::from(ELEVATION_UNITS_PER_METRE) / VOXELS_PER_METRE;
    let run = units * std::f64::consts::FRAC_PI_2 / f64::from(size);
    let (mut land, mut near_land, mut steep, mut near_steep) = (0.0, 0.0, 0.0, 0.0);
    for k in 0..count {
        let (f, i, j) = split(size, k);
        let t = map.texel(f, i, j);
        if t.is_ocean() || from_sea[k] != u32::MAX {
            continue;
        }
        let w = map.texel_area(i, j);
        // Steps to land only: the coast's drop to the sea floor is not a jump of the fields.
        let rise = (0..4)
            .filter_map(|side| {
                let (f2, a, b) = map.neighbour(f, i, j, side);
                let o = map.texel(f2, a, b);
                (!o.is_ocean()).then(|| (i32::from(t.elevation) - i32::from(o.elevation)).abs())
            })
            .max()
            .unwrap_or(0);
        let is_steep = f64::from(rise) / run > 1.0;
        let near = reach[k] != u32::MAX;
        land += w;
        steep += if is_steep { w } else { 0.0 };
        if near {
            near_land += w;
            near_steep += if is_steep { w } else { 0.0 };
        }
    }
    println!(
        "inland (3+ texels from the sea) land within 2 texels of a plate edge: {:.2}% of it, holding {:.1}% of the texels over 45 degrees (which are {:.2}% of the land)",
        100.0 * near_land / land,
        100.0 * near_steep / steep.max(1e-9),
        100.0 * steep / land
    );
}

/// The slope (rise over run) of 30 degrees.
const TAN_30: f64 = 0.577_350_269_189_625_8;

/// What #383 reports before and after: the land's share (by area) whose steepest step to one of
/// its four neighbours is over 30 and over 45 degrees, the summit, and the land's mean height
/// (by area), on one line to copy into the PR.
fn relief_report(map: &WorldMap) {
    let size = map.size();
    let units = f64::from(map.radius()) * f64::from(ELEVATION_UNITS_PER_METRE) / VOXELS_PER_METRE;
    let run = units * std::f64::consts::FRAC_PI_2 / f64::from(size);
    let (mut land, mut over30, mut over45, mut height, mut summit) = (0.0, 0.0, 0.0, 0.0, 0i16);
    for face in 0..6 {
        for j in 0..size {
            for i in 0..size {
                let t = map.texel(face, i, j);
                if t.is_ocean() {
                    continue;
                }
                let w = map.texel_area(i, j);
                let rise = (0..4)
                    .map(|side| {
                        let (f, a, b) = map.neighbour(face, i, j, side);
                        (i32::from(t.elevation) - i32::from(map.texel(f, a, b).elevation)).abs()
                    })
                    .max()
                    .unwrap_or(0);
                let slope = f64::from(rise) / run;
                land += w;
                height += w * metres(t.elevation);
                over30 += if slope > TAN_30 { w } else { 0.0 };
                over45 += if slope > 1.0 { w } else { 0.0 };
                summit = summit.max(t.elevation);
            }
        }
    }
    println!(
        "relief {}: land over 30 degrees {:.2}%, over 45 degrees {:.2}%, summit {:.0} m, land mean {:.0} m",
        map.drama().name(),
        100.0 * over30 / land,
        100.0 * over45 / land,
        metres(summit),
        height / land
    );
}

/// What the PR reports of the erosion and the routing (#291): how far the land was cut and raised,
/// the lakes, and the river heads and texels at a few thresholds of the drainage.
fn erosion_report(map: &WorldMap) {
    let size = map.size();
    let count = 6 * (size as usize).pow(2);
    let texels: Vec<Texel> = (0..count)
        .map(|k| {
            let (face, i, j) = split(size, k);
            map.texel(face, i, j)
        })
        .collect();
    let mut cut: Vec<i16> = texels
        .iter()
        .filter(|t| !t.is_ocean())
        .map(|t| t.erosion)
        .collect();
    cut.sort_unstable();
    let at = |q: f64| metres(cut[((cut.len() - 1) as f64 * q) as usize]);
    println!(
        "land erosion (m, + cut, - raised) at 0/1/5/25/50/75/95/99/100%: {:.0} {:.0} {:.0} {:.0} {:.0} {:.0} {:.0} {:.0} {:.0}",
        at(0.0),
        at(0.01),
        at(0.05),
        at(0.25),
        at(0.5),
        at(0.75),
        at(0.95),
        at(0.99),
        at(1.0)
    );
    // Lakes: a body of water is the texels under a lake that touch, by a side or a corner, at the
    // same level (the routing's own lakes: a lake that another spills into rises with it and is
    // one body). The pieces of four-connected texels, which are more of them, are given to compare.
    let mask: Vec<bool> = texels.iter().map(|t| t.lake != NO_LAKE).collect();
    let pieces = label(map, &mask)
        .iter()
        .filter(|&&l| l != u32::MAX)
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    let mut parent: Vec<u32> = (0..count as u32).collect();
    fn root(parent: &mut [u32], mut k: u32) -> u32 {
        while parent[k as usize] != k {
            parent[k as usize] = parent[parent[k as usize] as usize];
            k = parent[k as usize];
        }
        k
    }
    for k in (0..count).filter(|&k| mask[k]) {
        let (face, i, j) = split(size, k);
        for slot in 0..8 {
            if let Some((f, a, b)) = map.neighbour8(face, i, j, slot) {
                let other = index_of(size, f, a, b);
                if mask[other] && texels[other].lake == texels[k].lake {
                    let (x, y) = (root(&mut parent, k as u32), root(&mut parent, other as u32));
                    parent[x.max(y) as usize] = x.min(y);
                }
            }
        }
    }
    // Each body's texels and its depth: the water's level over the lowest ground under it.
    let mut bodies = std::collections::BTreeMap::<u32, (usize, i16, i16)>::new();
    for k in (0..count).filter(|&k| mask[k]) {
        let e = bodies
            .entry(root(&mut parent, k as u32))
            .or_insert((0, texels[k].lake, i16::MAX));
        e.0 += 1;
        e.2 = e.2.min(texels[k].elevation);
    }
    let mut sizes: Vec<usize> = bodies.values().map(|b| b.0).collect();
    let mut depths: Vec<f64> = bodies.values().map(|b| metres(b.1 - b.2)).collect();
    sizes.sort_unstable();
    depths.sort_unstable_by(f64::total_cmp);
    let q = |v: &[f64], p: f64| v[((v.len() - 1) as f64 * p) as usize];
    let sizes_f: Vec<f64> = sizes.iter().map(|&n| n as f64).collect();
    println!(
        "lakes: {} bodies of water at one level (8-connected; {pieces} pieces of 4-connected texels), {} texels under a lake, the biggest {:?} texels",
        bodies.len(),
        mask.iter().filter(|&&m| m).count(),
        sizes.iter().rev().take(6).collect::<Vec<_>>()
    );
    println!(
        "  size (texels) at 0/25/50/75/90/99/100%: {:.0} {:.0} {:.0} {:.0} {:.0} {:.0} {:.0}; depth (m) at the same: {:.1} {:.1} {:.1} {:.1} {:.1} {:.1} {:.1}",
        q(&sizes_f, 0.0),
        q(&sizes_f, 0.25),
        q(&sizes_f, 0.5),
        q(&sizes_f, 0.75),
        q(&sizes_f, 0.9),
        q(&sizes_f, 0.99),
        q(&sizes_f, 1.0),
        q(&depths, 0.0),
        q(&depths, 0.25),
        q(&depths, 0.5),
        q(&depths, 0.75),
        q(&depths, 0.9),
        q(&depths, 0.99),
        q(&depths, 1.0),
    );
    for (name, threshold) in [
        ("a river (16 x log2 >= 96, 64 texels)", 96u8),
        ("a big river (>= 160, 1000 texels)", 160),
    ] {
        let river = |t: &Texel| !t.is_ocean() && t.drainage >= threshold;
        let mut heads = 0usize;
        let mut total = 0usize;
        for k in 0..count {
            if !river(&texels[k]) {
                continue;
            }
            total += 1;
            let (face, i, j) = split(size, k);
            // A head has no river texel draining into it: none of its neighbours has it as receiver.
            let fed = (0..8).any(|slot| {
                map.neighbour8(face, i, j, slot).is_some_and(|(f, a, b)| {
                    let other = texels[index_of(size, f, a, b)];
                    river(&other)
                        && other.receiver != NO_RECEIVER
                        && map.neighbour8(f, a, b, usize::from(other.receiver))
                            == Some((face, i, j))
                })
            });
            heads += usize::from(!fed);
        }
        println!("{name}: {total} texels, {heads} heads");
    }
    // The walls of the channels: the rise to both sides at the wall reach, along four axes, for
    // the texels where enough drains (what the family's canyons and valleys are judged by).
    let s = size as usize;
    let r = planet_gen::world_map::wall_reach(map.radius(), map.size());
    let threshold = map.river_threshold();
    for threshold in [threshold.saturating_sub(16), threshold] {
        let mut walls: Vec<i32> = Vec::new();
        for k in 0..count {
            let (_, i, j) = split(size, k);
            let (i, j) = (i as usize, j as usize);
            if texels[k].is_ocean()
                || texels[k].drainage < threshold
                || i < r
                || j < r
                || i + r >= s
                || j + r >= s
            {
                continue;
            }
            let here = i32::from(texels[k].elevation);
            let at = |di: isize, dj: isize| {
                i32::from(texels[(k as isize + dj * s as isize + di) as usize].elevation)
            };
            walls.push(
                [
                    (r as isize, 0),
                    (0, r as isize),
                    (r as isize, r as isize),
                    (r as isize, -(r as isize)),
                ]
                .into_iter()
                .map(|(a, b)| (at(a, b) - here).min(at(-a, -b) - here))
                .max()
                .unwrap(),
            );
        }
        walls.sort_unstable();
        let q = |p: f64| f64::from(walls[((walls.len() - 1) as f64 * p) as usize]) / 4.0;
        println!(
            "walls (m) within {r} texels, drainage >= {threshold}: {} texels, at 25/50/75/90/99/100%: {:.0} {:.0} {:.0} {:.0} {:.0} {:.0}",
            walls.len(),
            q(0.25),
            q(0.5),
            q(0.75),
            q(0.9),
            q(0.99),
            q(1.0)
        );
    }
    let sinks = texels
        .iter()
        .filter(|t| !t.is_ocean() && t.receiver == NO_RECEIVER)
        .count();
    println!("land texels with no receiver: {sinks}");
}

/// A hillshaded crop of one face at the texels' own size, with rivers in blue and lakes in cyan:
/// `CROP=face:x:y:width` (default the face with the most land, its middle).
fn crop(map: &WorldMap, spec: &str, path: &Path) {
    let size = map.size();
    let v: Vec<u32> = spec.split(':').map(|x| x.parse().unwrap()).collect();
    let (face, x0, y0, w) = (v[0] as usize, v[1], v[2], v[3]);
    let run = f64::from(map.radius()) * f64::from(ELEVATION_UNITS_PER_METRE) / VOXELS_PER_METRE
        * std::f64::consts::FRAC_PI_2
        / f64::from(size);
    let at =
        |i: u32, j: u32| f64::from(map.texel(face, i.min(size - 1), j.min(size - 1)).elevation);
    let mut pixels = vec![0u8; (w * w * 3) as usize];
    for y in 0..w {
        for x in 0..w {
            let (i, j) = ((x0 + x).min(size - 2).max(1), (y0 + y).min(size - 2).max(1));
            let t = map.texel(face, i, j);
            let gx = (at(i + 1, j) - at(i - 1, j)) / (2.0 * run);
            let gy = (at(i, j + 1) - at(i, j - 1)) / (2.0 * run);
            let shade =
                ((-gx * 0.6 - gy * 0.6 + 0.6) / (gx * gx + gy * gy + 1.0).sqrt()).clamp(0.0, 1.0);
            let h = (metres(t.elevation) / peak_m()).clamp(0.0, 1.0);
            let base: Rgb = if t.is_ocean() {
                [30, 60, 120]
            } else {
                mix([90, 140, 80], [230, 230, 230], h.sqrt())
            };
            let s = 0.3 + 0.7 * shade;
            let mut rgb: Rgb = base.map(|c| (f64::from(c) * s) as u8);
            if !t.is_ocean() && t.lake != NO_LAKE {
                rgb = [60, 190, 255];
            } else if !t.is_ocean() && t.drainage >= 96 {
                rgb = mix(
                    rgb,
                    [20, 80, 255],
                    0.5 + 0.5 * ((f64::from(t.drainage) - 96.0) / 80.0).min(1.0),
                );
            }
            let k = ((y * w + x) * 3) as usize;
            pixels[k..k + 3].copy_from_slice(&rgb);
        }
    }
    let file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    let mut encoder = png::Encoder::new(file, w, w);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&pixels)
        .unwrap();
}

/// `amplify:20`, `coarse:17:3`, or `coarse:200:3:kdt=0.02:floor=0.4` (a `KDT` and a floor of uplift
/// on all land in metres a step: a candidate steady state, #292).
fn erosion_mode(v: &str) -> ErosionMode {
    let mut n = Vec::new();
    let (mut kdt, mut floor) = (None, None);
    for part in v.split(':').skip(1) {
        if let Some(x) = part.strip_prefix("kdt=") {
            kdt = Some((x.parse::<f64>().unwrap() * 1000.0).round() as u32);
        } else if let Some(x) = part.strip_prefix("floor=") {
            floor = Some((x.parse::<f64>().unwrap() * 1000.0).round() as u32);
        } else {
            n.push(part.parse::<usize>().unwrap());
        }
    }
    if v.starts_with("amplify") {
        ErosionMode::Amplify { steps: n[0] }
    } else if kdt.is_some() || floor.is_some() {
        ErosionMode::Tuned {
            coarse: n[0],
            fine: n[1],
            kdt_milli: kdt.unwrap_or(30),
            floor_mm: floor.unwrap_or(0),
        }
    } else {
        ErosionMode::CoarseToFine {
            coarse: n[0],
            fine: n[1],
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let size: u32 = args.next().map_or(4096, |s| s.parse().expect("SIZE"));
    let out = args.next().unwrap_or_else(|| "world-map".into());
    let seed: u64 = args
        .next()
        .map_or(0xB4A7_A9AC, |s| s.parse().expect("SEED"));
    let radius: i32 = args.next().map_or(WORLD_RADIUS, |s| {
        planet_gen::world_map::scaling::radius_voxels(s.parse().expect("RADIUS_KM"))
    });

    let started = Instant::now();
    // `EROSION=amplify:20` or `EROSION=coarse:60:3` runs the other modes (#291).
    let mode = std::env::var("EROSION").ok().map(|v| erosion_mode(&v));
    let (map, stages) = WorldMap::with_erosion(
        seed,
        size,
        radius,
        machine::threads(),
        mode.unwrap_or(ErosionMode::DEFAULT),
    );
    let mut printed = stages.clone();
    let change = std::mem::take(&mut printed.stream_parts.change);
    println!(
        "{size}^2 x 6 texels in {:.1?}: {printed:.2?}",
        started.elapsed()
    );

    // Where the land is in the erosion: its mean height after the last step, and the mean and
    // greatest change of the last, and of the step 10 before it (0 is a steady state, #292).
    if let (Some(last), Some(before)) = (change.last(), change.get(change.len().saturating_sub(11)))
    {
        println!(
            "land after {} steps: mean height {:.1} m; the last step moved it {:.3} m net, {:.3} m on average and {:.1} m at the most; 10 steps before, {:.3} / {:.3} / {:.1}",
            change.len(),
            last.height,
            last.net,
            last.mean,
            last.greatest,
            before.net,
            before.mean,
            before.greatest
        );
    }
    println!("hash {:#018x}", map.content_hash());
    relief_report(&map);
    report(&map);
    erosion_report(&map);
    biome_report(&map);

    {
        let mut rough: Vec<u8> = Vec::new();
        for face in 0..6 {
            for j in 0..size {
                for i in 0..size {
                    let t = map.texel(face, i, j);
                    if !t.is_ocean() {
                        rough.push(t.rough);
                    }
                }
            }
        }
        rough.sort_unstable();
        let at = |q: f64| rough[((rough.len() - 1) as f64 * q) as usize];
        println!(
            "land rough (of 255) at 5/25/50/75/95/99%: {} {} {} {} {} {}",
            at(0.05),
            at(0.25),
            at(0.5),
            at(0.75),
            at(0.95),
            at(0.99)
        );
    }
    {
        // The steepest of the four steps of a land texel, as a rise over the run (the input of
        // the map's roughness, which is `slope / 0.12` cut to one).
        let units =
            f64::from(map.radius()) * f64::from(ELEVATION_UNITS_PER_METRE) / VOXELS_PER_METRE;
        let run = units * std::f64::consts::FRAC_PI_2 / f64::from(size);
        let mut slopes: Vec<f64> = Vec::new();
        for face in 0..6 {
            for j in 0..size {
                for i in 0..size {
                    let t = map.texel(face, i, j);
                    if t.is_ocean() {
                        continue;
                    }
                    let rise = (0..4)
                        .map(|side| {
                            let (f, a, b) = map.neighbour(face, i, j, side);
                            (i32::from(t.elevation) - i32::from(map.texel(f, a, b).elevation)).abs()
                        })
                        .max()
                        .unwrap();
                    slopes.push(f64::from(rise) / run);
                }
            }
        }
        slopes.sort_by(|a, b| a.total_cmp(b));
        let at = |q: f64| slopes[((slopes.len() - 1) as f64 * q) as usize];
        println!(
            "land slope at 5/25/50/75/90/95/99%: {:.3} {:.3} {:.3} {:.3} {:.3} {:.3} {:.3}",
            at(0.05),
            at(0.25),
            at(0.5),
            at(0.75),
            at(0.9),
            at(0.95),
            at(0.99)
        );
    }
    std::fs::create_dir_all(&out).unwrap();
    if let Ok(spec) = std::env::var("CROP") {
        crop(&map, &spec, &Path::new(&out).join("crop.png"));
    }
    for (name, colour) in [
        ("elevation", elevation_colour as fn(Texel) -> Rgb),
        ("family", family_colour),
        ("erosion", erosion_colour),
        ("drainage", drainage_colour),
        ("receivers", receiver_colour),
        ("lakes", lake_colour),
        ("biomes", biome_colour),
        ("temperature", temperature_colour),
        ("moisture", moisture_colour),
        ("allowances", allowance_colour),
    ] {
        let path = Path::new(&out).join(format!("{name}.png"));
        dump(&map, &path, colour);
        println!("wrote {}", path.display());
    }
    let plates = WorldMap::plate_ids(seed, size, map.radius());
    steep_at_edges(&map, &plates);
    let path = Path::new(&out).join("plates.png");
    dump_with(&map, &path, |index, _| plate_colour(plates[index]));
    println!("wrote {}", path.display());
}
