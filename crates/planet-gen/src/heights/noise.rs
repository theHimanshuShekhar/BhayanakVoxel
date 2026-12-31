//! The seven detail octaves in whole numbers: gradient noise on the lattice (2 Voxels).

const F_ONE: u32 = 1 << 14;
const F_HALF: u32 = 1 << 13;
/// Steps of 1/256 Voxel in a Voxel.
const UNIT: i32 = 256;

const CELLS: [i32; 7] = [2048, 1024, 512, 256, 128, 64, 32];
const SHIFTS: [u32; 7] = [11, 10, 9, 8, 7, 6, 5];
const FACTORS: [i32; 7] = [44948, 22474, 11237, 5619, 2809, 1405, 702];

const GRAD_I: [[i32; 3]; 16] = [
    [1, 1, 0],
    [-1, 1, 0],
    [1, -1, 0],
    [-1, -1, 0],
    [1, 0, 1],
    [-1, 0, 1],
    [1, 0, -1],
    [-1, 0, -1],
    [0, 1, 1],
    [0, -1, 1],
    [0, 1, -1],
    [0, -1, -1],
    [1, 1, 0],
    [0, -1, 1],
    [-1, 1, 0],
    [0, -1, -1],
];

const PRIME_X: u64 = 0x5205_402B_9270_C86F;
const PRIME_Y: u64 = 0x598C_D327_0038_17B5;
const PRIME_Z: u64 = 0x5BCC_226E_9FA0_BACB;
const HASH_MULTIPLIER: u64 = 0x53A3_F72D_EEC5_46F5;

pub(super) fn detail_salts(planet_seed: u64) -> [u64; 7] {
    let seed = planet_seed ^ 0x6a09_e667_f3bc_c908;
    std::array::from_fn(|k| seed ^ ((k as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15)))
}

fn fade_fixed(t: u32) -> u32 {
    let t2 = (t * t + F_HALF) >> 14;
    let t3 = (t2 * t + F_HALF) >> 14;
    let poly = 6 * t2 + 10 * F_ONE - 15 * t;
    (t3 * poly + F_HALF) >> 14
}

fn lerp_fixed(t: i32, a: i32, b: i32) -> i32 {
    a + (((b - a) * t + F_HALF as i32) >> 14)
}

/// The gradients at the eight corners of the cell `lat` of one octave.
fn cell_gradients(seed: u64, lat: [i32; 3]) -> [[i32; 3]; 8] {
    let base_x = (lat[0] as i64 as u64).wrapping_mul(PRIME_X);
    let base_y = (lat[1] as i64 as u64).wrapping_mul(PRIME_Y);
    let base_z = (lat[2] as i64 as u64).wrapping_mul(PRIME_Z);
    std::array::from_fn(|i| {
        let cx = if i & 1 != 0 {
            base_x.wrapping_add(PRIME_X)
        } else {
            base_x
        };
        let cy = if i & 2 != 0 {
            base_y.wrapping_add(PRIME_Y)
        } else {
            base_y
        };
        let cz = if i & 4 != 0 {
            base_z.wrapping_add(PRIME_Z)
        } else {
            base_z
        };
        let h = (seed ^ cx ^ cy ^ cz).wrapping_mul(HASH_MULTIPLIER);
        GRAD_I[((h >> 60) & 15) as usize]
    })
}

fn fixed_noise(corners: &[[i32; 3]; 8], at: [i32; 3], k: usize) -> i32 {
    let cell = CELLS[k];
    let shift = SHIFTS[k];
    let t: [u32; 3] = std::array::from_fn(|a| ((at[a] & (cell - 1)) as u32) << (14 - shift));
    let u = t.map(fade_fixed);
    let mut a = [0_i32; 8];
    for (i, (slot, g)) in a.iter_mut().zip(corners).enumerate() {
        let dx = t[0] as i32 - ((i & 1) as i32) * F_ONE as i32;
        let dy = t[1] as i32 - (((i >> 1) & 1) as i32) * F_ONE as i32;
        let dz = t[2] as i32 - (((i >> 2) & 1) as i32) * F_ONE as i32;
        *slot = g[0] * dx + g[1] * dy + g[2] * dz;
    }
    let ui = u.map(|v| v as i32);
    let x0 = lerp_fixed(ui[0], a[0], a[1]);
    let x1 = lerp_fixed(ui[0], a[2], a[3]);
    let x2 = lerp_fixed(ui[0], a[4], a[5]);
    let x3 = lerp_fixed(ui[0], a[6], a[7]);
    let y0 = lerp_fixed(ui[1], x0, x1);
    let y1 = lerp_fixed(ui[1], x2, x3);
    lerp_fixed(ui[2], y0, y1)
}

fn round_div10(x: i32) -> i32 {
    if x >= 0 { (x + 5) / 10 } else { (x - 5) / 10 }
}

/// The cell each octave was last read in, and its gradients: a cache, so it changes no result.
/// A lattice cell and its eight corner gradients.
type GradientCell = ([i32; 3], [[i32; 3]; 8]);

#[derive(Default)]
pub(super) struct NoiseCells([Option<GradientCell>; 7]);

/// The whole-number detail sum at the lattice point `at`, in 1/256 Voxel above sea level, with
/// the last cells kept in `cells`.
pub(super) fn height(salts: &[u64; 7], at: [i32; 3], level: u32, cells: &mut NoiseCells) -> i32 {
    let min_cell = 2_i32 << level;
    let mut sum = 0_i32;
    for (k, cell) in CELLS.into_iter().enumerate() {
        if cell < min_cell {
            continue;
        }
        let lat = at.map(|p| p >> SHIFTS[k]);
        if !matches!(&cells.0[k], Some((kept, _)) if *kept == lat) {
            cells.0[k] = Some((lat, cell_gradients(salts[k], lat)));
        }
        let Some((_, corners)) = &cells.0[k] else {
            unreachable!("just made")
        };
        let n = fixed_noise(corners, at, k);
        let mag = (n.abs() * FACTORS[k] + 512) >> 10;
        let contrib = if k < 3 {
            2 * mag - cell * UNIT
        } else if n < 0 {
            -mag
        } else {
            mag
        };
        sum += contrib;
    }
    round_div10(sum)
}
