//! Glossy Materials in both views (#404): a GGX lobe over each Material's roughness and metalness,
//! held against a CPU twin of the same model, and the machine's specular tier. Needs a Vulkan
//! device (lavapipe in CI).

use brick_store::{BrickStore, Material, VoxelCoord};
use materials::MaterialTable;
use render::{Camera, Offscreen, ReferenceOptions, Scene, SpecularTier, Sun};

/// The materials of the test: a glossy dielectric, a rough dielectric, a metal and pure diffuse.
const GLOSSY: Material = Material(1);
const ROUGH: Material = Material(2);
const METAL: Material = Material(3);
const MATTE: Material = Material(4);

fn entry(id: u32, name: &str, colour: [f32; 3], roughness: f32, metalness: f32) -> String {
    format!(
        "[[material]]\nid = {id}\nname = \"{name}\"\ncategory = \"building\"\ncolour = {colour:?}\n\
         noise_scale = 1.0\nhue_jitter = 0.0\nvalue_jitter = 0.0\nroughness = {roughness}\n\
         metalness = {metalness}\nemissive = [0.0, 0.0, 0.0]\nemissive_intensity = 0.0\n\
         transparency = 0.0\nior = 1.0\nhardness = 1.0\ndensity = 1000.0\nfluid = \"none\"\n\
         walk_through = false\ntransmission = 0.0\n"
    )
}

fn table() -> MaterialTable {
    let mut text = String::new();
    text.push_str(&entry(1, "glossy", [0.6, 0.5, 0.4], 0.15, 0.0));
    text.push_str(&entry(2, "rough", [0.6, 0.5, 0.4], 0.7, 0.0));
    text.push_str(&entry(3, "metal", [0.8, 0.75, 0.65], 0.25, 1.0));
    text.push_str(&entry(4, "matte", [0.6, 0.5, 0.4], 1.0, 0.0));
    MaterialTable::parse(&text).unwrap()
}

/// A flat floor, y -8..=-1 (its top face at y = 0), of four 32 x 32 strips side by side along x:
/// each of the four test Materials.
fn floor_of_all() -> Scene {
    let mut store = BrickStore::new();
    for (i, material) in [GLOSSY, ROUGH, METAL, MATTE].into_iter().enumerate() {
        for x in i as i32 * 32..(i as i32 + 1) * 32 {
            for z in -32..32 {
                for y in -8..0 {
                    store.set(VoxelCoord([x, y, z]), Some(material));
                }
            }
        }
    }
    Scene::new(&store, None)
}

fn overhead_at(x: f64) -> Camera {
    // A very narrow view, so every pixel's view direction is the same (+y) and the flat floor has
    // one value that the CPU twin can work out at one direction.
    let mut camera = Camera::looking_at([x, 20.0, 0.5], [x, 0.0, 0.5]);
    camera.fov_y = 1e-4;
    camera
}

/// The TEST sun: a point sun straight overhead, so the floor's mirror catches its lobe at the peak,
/// the sun's disc is one direction, and the CPU twin needs no cone quadrature.
fn sun() -> Sun {
    Sun::new([0.0, 1.0, 0.0], 0.0).unwrap()
}

const SUN_RADIANCE: [f64; 3] = [1.6, 1.5, 1.35];

fn smoothstep(edge0: f64, edge1: f64, x: f64) -> f64 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The CPU twin of `specular.wgsl`: the outgoing radiance of a flat floor facing +y under the
/// point sun, in linear light, for the Material's colour, roughness and metalness.
fn cpu_twin(colour: [f64; 3], roughness: f64, metalness: f64) -> [f64; 3] {
    let n = [0.0, 1.0, 0.0];
    let v = [0.0, 1.0, 0.0];
    let l = [0.0, 1.0, 0.0];
    let h = [0.0, 1.0, 0.0]; // normalize(v + l) for v = l = +y
    let ndotl = dot(n, l).max(0.0);
    let ndotv = dot(n, v).max(0.0);
    let ndoth = dot(n, h).max(0.0);
    let vdoth = dot(v, h).max(0.0);
    let fade = if metalness > 0.0 {
        1.0
    } else {
        1.0 - smoothstep(0.88, 1.0, roughness)
    };
    let alpha = roughness.max(0.02).powi(2);
    let a2 = alpha * alpha;
    let d = a2 / (std::f64::consts::PI * ((ndoth * ndoth * (a2 - 1.0) + 1.0).max(1e-7)).powi(2));
    let gv = ndotl * (ndotv * ndotv * (1.0 - a2) + a2).sqrt();
    let gl = ndotv * (ndotl * ndotl * (1.0 - a2) + a2).sqrt();
    let vis = 0.5 / (gv + gl).max(1e-6);
    let schlick = (1.0 - vdoth).clamp(0.0, 1.0).powi(5);
    std::array::from_fn(|c| {
        let f0 = (0.04 + (colour[c] - 0.04) * metalness) * fade;
        let f = f0 + (1.0 - f0) * schlick;
        let brdf = d * vis * f;
        let diffuse = colour[c] * (1.0 - metalness);
        SUN_RADIANCE[c] * ndotl * (diffuse + std::f64::consts::PI * brdf)
    })
}

fn offscreen() -> Offscreen {
    let mut gpu = Offscreen::with_materials(
        render::Resolution::native(32, 32),
        &floor_of_all(),
        &table(),
    )
    .unwrap();
    gpu.use_legacy_light();
    gpu.set_sun(sun());
    gpu.set_sun_and_sky_only(true);
    gpu.set_reference_options(ReferenceOptions {
        flat_colours: true,
        ..Default::default()
    });
    gpu
}

fn mean_primary(gpu: &mut Offscreen, camera: &Camera) -> [f64; 3] {
    gpu.render(camera);
    let ((_, _, hdr), _) = gpu.read_hdr_and_bloom();
    std::array::from_fn(|c| hdr.iter().map(|p| f64::from(p[c])).sum::<f64>() / hdr.len() as f64)
}

fn mean_reference(gpu: &mut Offscreen, camera: &Camera) -> [f64; 3] {
    gpu.render_reference(camera, 1);
    let accum = gpu.read_accumulation();
    std::array::from_fn(|c| {
        accum
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| f64::from(p[c]))
            .sum::<f64>()
            / (accum.len() / 3) as f64
    })
}

#[test]
fn glossy_rough_metal_and_matte_materials_match_the_cpu_twin_in_both_views() {
    let table = table();
    let cases = [
        ("glossy", GLOSSY),
        ("rough", ROUGH),
        ("metal", METAL),
        ("matte", MATTE),
    ];
    let mut seen = Vec::new();
    let mut gpu = offscreen();
    for (i, (name, material)) in cases.into_iter().enumerate() {
        let def = table.get(material).unwrap();
        let want = cpu_twin(
            def.colour.map(f64::from),
            f64::from(def.roughness),
            f64::from(def.metalness),
        );
        let camera = overhead_at(i as f64 * 32.0 + 16.5);
        gpu.set_sun(sun());
        let primary = mean_primary(&mut gpu, &camera);
        let reference = mean_reference(&mut gpu, &camera);
        eprintln!("{name}: cpu {want:?}, primary {primary:?}, reference {reference:?}");
        for (view, got) in [("Primary", primary), ("Reference", reference)] {
            for c in 0..3 {
                let tolerance = 0.003 * want[c].abs().max(1.0);
                assert!(
                    (got[c] - want[c]).abs() <= tolerance,
                    "{name} {view} channel {c}: {got:?} vs CPU twin {want:?}"
                );
            }
        }
        seen.push((name, primary[1]));

        // The legacy sun is a disc 0.04 radians wide, not a point: the Reference integrates it
        // (next-event sampling and the BSDF's own lobe, multiple importance sampling) and Primary
        // uses its centre with the denoised visibility. They agree in the mean.
        gpu.set_sun(Sun::legacy());
        let p = mean_primary(&mut gpu, &camera);
        let r = mean_reference(&mut gpu, &camera);
        let error = (0..3)
            .map(|c| (p[c] - r[c]).abs() / r[c].abs().max(1e-6))
            .fold(0.0, f64::max);
        eprintln!(
            "{name}: legacy disc Primary {p:?}, Reference {r:?}, worst {:.2} %",
            error * 100.0
        );
        assert!(
            error < 0.05,
            "{name}: Primary's sun highlight {p:?} and the Reference's {r:?} differ by {:.1} %",
            error * 100.0
        );
    }
    // Glossy, rough and metal really do differ from pure diffuse and from each other.
    assert!(
        (seen[0].1 - seen[3].1).abs() > 0.02 * seen[3].1,
        "glossy {seen:?} is not different from matte"
    );
    assert!(
        (seen[1].1 - seen[3].1).abs() < (seen[0].1 - seen[3].1).abs(),
        "rough {seen:?} is not between matte and glossy"
    );
    assert!(
        (seen[2].1 - seen[3].1).abs() > 0.1 * seen[3].1,
        "metal {seen:?} is not different from matte"
    );
}

#[test]
fn the_floor_tier_without_traced_rays_renders_and_the_ceiling_traces_a_reflection() {
    // A polished metal floor beside a tall rock block: the ceiling's traced reflection sees the
    // block where the floor's sky-only stand-in sees sky. Both tiers render without error.
    let mut store = BrickStore::new();
    let steel = Material(3);
    let rock = Material(1);
    for x in -32..32 {
        for z in -32..32 {
            for y in -8..0 {
                store.set(VoxelCoord([x, y, z]), Some(steel));
            }
        }
    }
    for x in -24..-8 {
        for z in -28..-12 {
            for y in 0..20 {
                store.set(VoxelCoord([x, y, z]), Some(rock));
            }
        }
    }
    let scene = Scene::new(&store, None);
    let camera = Camera::looking_at([8.0, 10.0, 12.0], [-4.0, 0.0, -4.0]);
    let mut gpu =
        Offscreen::with_materials(render::Resolution::native(48, 27), &scene, &table()).unwrap();
    gpu.use_legacy_light();
    gpu.set_specular_tier(SpecularTier::FLOOR);
    let floor = gpu.render(&camera);
    gpu.set_specular_tier(SpecularTier::CEILING);
    let ceiling = gpu.render(&camera);
    let mse = |a: &render::Image, b: &render::Image| -> f64 {
        let sum: u64 = a
            .rgba
            .chunks(4)
            .zip(b.rgba.chunks(4))
            .flat_map(|(p, q)| (0..3).map(move |c| u64::from(p[c].abs_diff(q[c])).pow(2)))
            .sum();
        sum as f64 / (3 * a.width * a.height) as f64
    };
    let difference = mse(&floor, &ceiling);
    eprintln!("floor against ceiling specular tier: mse {difference:.2}");
    assert!(
        difference > 1.0,
        "a traced reflection over a metal floor did not differ from the sky-only floor: {difference}"
    );
    // The floor tier is deterministic and the same machine tier as the low-end profile.
    gpu.set_specular_tier(SpecularTier::FLOOR);
    assert_eq!(floor.rgba, gpu.render(&camera).rgba);
    assert_eq!(
        SpecularTier::for_machine(&machine::Profile::LOW_END, false),
        SpecularTier::FLOOR
    );
}
