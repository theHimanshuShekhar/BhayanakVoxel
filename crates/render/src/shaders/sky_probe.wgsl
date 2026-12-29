// The sky share (#486): how much of the hemisphere over the camera's local up reaches the sky, which
// the camera's exposure (`camera_exposure`) reads as how far indoors it is. Joined to trace.wgsl
// (`SKY_PROBE` in shaders.rs).
//
// One workgroup of fixed, cosine-weighted directions, the same every frame, so the share is a
// function of where the camera is and of nothing else: no noise, no history, the same frame for the
// same time and place. It moves in steps of 1 / RAYS as the camera walks, and the exposure's
// adaptation smooths them. The result stays on the GPU, in the buffer the display pass reads.
//
// Foliage and water count as sky: a forest's canopy and the surface over a swimmer are not a cave.
// The share that ends in foliage is kept too: how far under a canopy the camera is (#621).

struct SkyProbeView {
    // The camera's local up, then one unused.
    up: vec4<f32>,
}

// The head of the camera's uniform (common.wgsl's `Camera`).
struct SkyProbeCamera {
    cell: vec4<i32>,
    origin: vec4<f32>,
}

@group(1) @binding(0) var<uniform> probe_camera: SkyProbeCamera;
@group(1) @binding(1) var<uniform> probe_view: SkyProbeView;
// The sky share in [0], the foliage share in [1].
@group(1) @binding(2) var<storage, read_write> sky_share: array<f32>;

const RAYS = 256u;
// water.wgsl's WATER_MATERIAL, which is not part of this module.
const PROBE_WATER = 27u;
const GOLDEN_ANGLE = 2.3999632;

var<workgroup> open_rays: atomic<u32>;
var<workgroup> leaf_rays: atomic<u32>;

fn sky_direction(k: u32, up: vec3<f32>) -> vec3<f32> {
    let u = (f32(k) + 0.5) / f32(RAYS);
    let around = f32(k) * GOLDEN_ANGLE;
    // Cosine-weighted about up: the disc's radius, then the height over it.
    let radius = sqrt(u);
    let height = sqrt(1.0 - u);
    // A frame about up that turns smoothly as up does (Duff et al. 2017, "Building an orthonormal
    // basis, revisited").
    let s = select(-1.0, 1.0, up.z >= 0.0);
    let a = -1.0 / (s + up.z);
    let b = up.x * up.y * a;
    let east = vec3<f32>(1.0 + s * up.x * up.x * a, s * b, -s * up.x);
    let north = vec3<f32>(b, s + up.y * up.y * a, -up.y);
    return normalize(radius * (cos(around) * east + sin(around) * north) + height * up);
}

@compute @workgroup_size(256)
fn sky_probe(@builtin(local_invocation_index) k: u32) {
    var ray: Ray;
    ray.cell = probe_camera.cell.xyz;
    ray.origin = probe_camera.origin.xyz;
    ray.dir = sky_direction(k, normalize(probe_view.up.xyz));
    let hit = trace(ray);
    let water = hit.hit && (hit.material == PROBE_WATER || is_waterlogged(hit.material));
    let leaves = hit.hit && !water && transmission(hit.material) > 0.0;
    if !hit.hit || water || leaves {
        atomicAdd(&open_rays, 1u);
    }
    if leaves {
        atomicAdd(&leaf_rays, 1u);
    }
    workgroupBarrier();
    if k == 0u {
        sky_share[0] = f32(atomicLoad(&open_rays)) / f32(RAYS);
        sky_share[1] = f32(atomicLoad(&leaf_rays)) / f32(RAYS);
    }
}
