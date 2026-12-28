//! Makes and checks the blue-noise tile of `shaders/blue_noise.wgsl` (#489): a void-and-cluster
//! pattern (Ulichney, "The void-and-cluster method for dither array generation", 1993), made here
//! and not taken from anywhere. `BHAYANAK_WRITE_BLUE_NOISE=1` writes the file anew.

const SIDE: usize = 64;
const TEXELS: usize = SIDE * SIDE;

/// The weight a set texel puts on one `(dx, dy)` from it on the tile (which wraps): a Gaussian of
/// 1.9 texels, as a whole number so that every platform's sums are the same.
fn weights() -> Vec<i64> {
    let wrapped = |d: usize| d.min(SIDE - d) as f64;
    (0..TEXELS)
        .map(|i| {
            let (x, y) = (wrapped(i % SIDE), wrapped(i / SIDE));
            ((-(x * x + y * y) / (2.0 * 1.9 * 1.9)).exp() * 1_000_000.0).round() as i64
        })
        .collect()
}

#[derive(Clone)]
struct Pattern {
    set: Vec<bool>,
    energy: Vec<i64>,
}

impl Pattern {
    fn put(&mut self, weights: &[i64], at: usize, on: bool) {
        self.set[at] = on;
        let sign = if on { 1 } else { -1 };
        for (i, energy) in self.energy.iter_mut().enumerate() {
            let dx = (i % SIDE + SIDE - at % SIDE) % SIDE;
            let dy = (i / SIDE + SIDE - at / SIDE) % SIDE;
            *energy += sign * weights[dy * SIDE + dx];
        }
    }

    /// The set texel with the most round it, the first of them.
    fn tightest_cluster(&self) -> usize {
        (0..TEXELS)
            .filter(|&i| self.set[i])
            .max_by_key(|&i| (self.energy[i], std::cmp::Reverse(i)))
            .unwrap()
    }

    /// The clear texel with the least round it, the first of them.
    fn largest_void(&self) -> usize {
        (0..TEXELS)
            .filter(|&i| !self.set[i])
            .min_by_key(|&i| (self.energy[i], i))
            .unwrap()
    }
}

/// Every texel's rank, 0 to `TEXELS - 1`: thresholding the ranks at any level gives points that
/// keep their distance from each other.
fn void_and_cluster(seed: u64) -> Vec<usize> {
    let weights = weights();
    let mut state = seed;
    let mut pattern = Pattern {
        set: vec![false; TEXELS],
        energy: vec![0; TEXELS],
    };
    let ones = TEXELS / 10;
    let mut placed = 0;
    while placed < ones {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let at = (state >> 32) as usize % TEXELS;
        if !pattern.set[at] {
            pattern.put(&weights, at, true);
            placed += 1;
        }
    }
    // Move the tightest cluster to the largest void until it is the void it left.
    loop {
        let from = pattern.tightest_cluster();
        pattern.put(&weights, from, false);
        let to = pattern.largest_void();
        pattern.put(&weights, to, true);
        if to == from {
            break;
        }
    }
    let mut rank = vec![0; TEXELS];
    let mut down = pattern.clone();
    for r in (0..ones).rev() {
        let at = down.tightest_cluster();
        down.put(&weights, at, false);
        rank[at] = r;
    }
    for r in ones..TEXELS {
        let at = pattern.largest_void();
        pattern.put(&weights, at, true);
        rank[at] = r;
    }
    rank
}

/// The two channels' bytes, texel by texel.
fn tile() -> Vec<[u8; 2]> {
    let channel = |seed| {
        void_and_cluster(seed)
            .into_iter()
            .map(|rank| (rank * 256 / TEXELS) as u8)
            .collect::<Vec<u8>>()
    };
    let (a, b) = (
        channel(0x9e37_79b9_7f4a_7c15),
        channel(0x2545_f491_4f6c_dd1d),
    );
    a.into_iter().zip(b).map(|(a, b)| [a, b]).collect()
}

/// `shaders/blue_noise.wgsl` as it has to be.
fn source(tile: &[[u8; 2]]) -> String {
    let words: Vec<String> = tile
        .chunks(2)
        .map(|pair| {
            let word = u32::from_le_bytes([pair[0][0], pair[0][1], pair[1][0], pair[1][1]]);
            format!("0x{word:08x}u")
        })
        .collect();
    let rows: String = words
        .chunks(8)
        .map(|row| format!("    {},\n", row.join(", ")))
        .collect();
    format!(
        "// Made by `blue_noise_tests.rs`, which checks it; do not edit. A {SIDE} x {SIDE} tile of two\n\
         // blue-noise channels (void-and-cluster), two texels a word, a byte a channel.\n\
         //\n\
         // Primary's first sun and bounce samples are one sequence for every pixel, turned by these\n\
         // (#489): neighbouring pixels then take samples that differ the most, so what noise is left\n\
         // is fine grain, which the denoiser's 3 x 3 and the eye average, and not clumps. The\n\
         // Reference does not read this.\n\
         const BLUE_NOISE = array<u32, {}>(\n{rows});\n\
         \n\
         // The two numbers in 0..1 of the tile at `texel`, which wraps.\n\
         fn blue_noise(texel: vec2<u32>) -> vec2<f32> {{\n    \
             let i = (texel.y % {SIDE}u) * {SIDE}u + (texel.x % {SIDE}u);\n    \
             let pair = BLUE_NOISE[i / 2u] >> ((i % 2u) * 16u);\n    \
             return (vec2<f32>(vec2<u32>(pair & 255u, (pair >> 8u) & 255u)) + 0.5) / 256.0;\n\
         }}\n",
        words.len(),
    )
}

/// The variance of the means of the tile's 3 x 3 boxes (wrapping), as a share of white noise's (a
/// ninth of the values' own).
fn box_variance(values: &[f64]) -> f64 {
    let variance = |v: &[f64]| {
        let mean = v.iter().sum::<f64>() / v.len() as f64;
        v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / v.len() as f64
    };
    let boxes: Vec<f64> = (0..TEXELS)
        .map(|i| {
            let mut sum = 0.0;
            for dy in [SIDE - 1, 0, 1] {
                for dx in [SIDE - 1, 0, 1] {
                    sum += values[(i / SIDE + dy) % SIDE * SIDE + (i % SIDE + dx) % SIDE];
                }
            }
            sum / 9.0
        })
        .collect();
    variance(&boxes) / (variance(values) / 9.0)
}

#[test]
fn the_tile_is_the_one_the_generator_makes_and_it_is_blue() {
    let tile = tile();
    for channel in 0..2 {
        // Every byte is used by the same number of texels: the values are uniform.
        let mut uses = [0; 256];
        for texel in &tile {
            uses[texel[channel] as usize] += 1;
        }
        assert!(uses.iter().all(|&n| n == TEXELS / 256), "not uniform");
        // What a 3 x 3 average keeps of the noise: a third or less of white noise's (measured
        // 0.21). This is what the tile is for.
        let values: Vec<f64> = tile.iter().map(|t| f64::from(t[channel])).collect();
        let kept = box_variance(&values);
        println!("channel {channel}: {kept} of white noise's variance after a 3 x 3");
        assert!(kept < 0.33, "channel {channel} is not blue: {kept}");
    }
    let made = source(&tile);
    if std::env::var_os("BHAYANAK_WRITE_BLUE_NOISE").is_some() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/shaders/blue_noise.wgsl");
        std::fs::write(path, &made).unwrap();
        return;
    }
    let file = include_str!("shaders/blue_noise.wgsl").replace("\r\n", "\n");
    assert!(
        file == made,
        "blue_noise.wgsl is not what the generator makes: run this test with \
         BHAYANAK_WRITE_BLUE_NOISE=1"
    );
}
