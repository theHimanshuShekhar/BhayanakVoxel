// Trial #562, not for main: pack filled bricks in the spirit of ADR 0002.
//
// One invocation packs one brick: a 512-bit mask of the Voxels that are not air, a palette of at
// most 16 Materials and a 4-bit palette index for each Voxel. A brick with more Materials sets a
// flag word so that the CPU can make it instead. The CPU twin is `pack_cpu`.

struct Unit {
    // The first brick this dispatch writes in `packed`.
    first: u32,
    // How many bricks it packs.
    count: u32,
    pad0: u32,
    pad1: u32,
}

@group(0) @binding(0) var<storage, read> voxels: array<i32>;
@group(0) @binding(1) var<storage, read_write> packed: array<u32>;
@group(0) @binding(2) var<uniform> unit: Unit;

// count, 16 mask words, 4 palette words, 64 index words.
const WORDS: u32 = 85u;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let brick = id.x;
    if (brick >= unit.count) {
        return;
    }
    var mask: array<u32, 16>;
    var palette: array<i32, 16>;
    var indices: array<u32, 64>;
    var used = 0u;
    var over = 0u;
    let from = brick * 512u;
    for (var v = 0u; v < 512u; v = v + 1u) {
        let material = voxels[from + v];
        if (material < 0) {
            continue;
        }
        mask[v >> 5u] |= 1u << (v & 31u);
        var at = 0u;
        loop {
            if (at >= used || palette[at] == material) {
                break;
            }
            at = at + 1u;
        }
        if (at == used) {
            if (used == 16u) {
                over = 1u;
                continue;
            }
            palette[at] = material;
            used = used + 1u;
        }
        indices[v >> 3u] |= at << ((v & 7u) * 4u);
    }
    let out = (unit.first + brick) * WORDS;
    packed[out] = used | (over << 31u);
    for (var k = 0u; k < 16u; k = k + 1u) {
        packed[out + 1u + k] = mask[k];
    }
    for (var k = 0u; k < 4u; k = k + 1u) {
        var word = 0u;
        for (var b = 0u; b < 4u; b = b + 1u) {
            word |= (u32(palette[k * 4u + b]) & 255u) << (b * 8u);
        }
        packed[out + 17u + k] = word;
    }
    for (var k = 0u; k < 64u; k = k + 1u) {
        packed[out + 21u + k] = indices[k];
    }
}
