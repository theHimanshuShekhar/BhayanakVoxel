//! Glossy Materials in both views (#404): a GGX lobe over each Material's roughness and metalness,
//! held against a CPU twin of the same model, the machine's specular tier, and Primary's sun
//! highlight against the Reference's disc. Needs a Vulkan device (lavapipe in CI).

use brick_store::{BrickStore, Material, VoxelCoord};
use materials::MaterialTable;
use render::sun::DEFAULT_ANGULAR_RADIUS;
use render::{Camera, Offscreen, ReferenceOptions, Resolution, Scene, SpecularTier, Sun};

/// The materials of the test: a glossy dielectric, a half-faded one, a metal, pure diffuse, a very
/// smooth dielectric and a very smooth metal, and a leaf.
const GLOSSY: Material = Material(1);
const ROUGH: Material = Material(2);
const METAL: Material = Material(3);
const MATTE: Material = Material(4);
const POLISHED: Material = Material(5);
const MIRROR: Material = Material(6);
const LEAF: Material = Material(7);

fn entry(id: u32, name: &str, colour: [f32; 3], roughness: f32, metalness: f32) -> String {
    format!(
        "[[material]]\nid = {id}\nname = \"{name}\"\ncategory = \"building\"\ncolour = {colour:?}\n\
         noise_scale = 1.0\nhue_jitter = 0.0\nvalue_jitter = 0.0\nroughness = {roughness}\n\
         metalness = {metalness}\nemissive = [0.0, 0.0, 0.0]\nemissive_intensity = 0.0\n\
         transparency = 0.0\nior = 1.0\nhardness = 1.0\ndensity = 1000.0\nfluid = \"none\"\n\
         walk_through = false\nwaterlogged = false\ntransmission = 0.0\n"
    )
}

fn table() -> MaterialTable {
    let mut text = String::new();
    text.push_str(&entry(1, "glossy", [0.6, 0.5, 0.4], 0.15, 0.0));
    text.push_str(&entry(2, "rough", [0.6, 0.5, 0.4], 0.5, 0.0));
    text.push_str(&entry(3, "metal", [0.8, 0.75, 0.65], 0.25, 1.0));
    text.push_str(&entry(4, "matte", [0.6, 0.5, 0.4], 1.0, 0.0));
    text.push_str(&entry(5, "polished", [0.6, 0.5, 0.4], 0.05, 0.0));
    text.push_str(&entry(6, "mirror", [0.8, 0.75, 0.65], 0.05, 1.0));
    text.push_str(
        &entry(7, "leaf", [0.1, 0.3, 0.05], 1.0, 0.0)
            .replace("transmission = 0.0", "transmission = 0.5"),
    );
    MaterialTable::parse(&text).unwrap()
}

/// The floor's strips, in order along x.
const STRIPS: [Material; 5] = [GLOSSY, ROUGH, METAL, MATTE, POLISHED];

/// A flat floor, y -8..=-1 (its top face at y = 0), of 32 x 32 strips side by side along x: one of
/// each of [`STRIPS`].
fn floor_of_all() -> Scene {
    let mut store = BrickStore::new();
    for (i, material) in STRIPS.into_iter().enumerate() {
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

/// The shader's `specular_dfg` (specular.wgsl), one channel: the fit of the share of a uniform
/// light that the lobe reflects, `f0 * A + f90 * B`.
fn specular_dfg(f0: f64, f90: f64, roughness: f64, ndotv: f64) -> f64 {
    let r = roughness.clamp(0.0, 1.0);
    let mu = ndotv.clamp(0.04, 1.0);
    let t = (-4.0 * mu).exp2();
    let cubic = |k: [f64; 4]| k[0] + k[1] * r + k[2] * r * r + k[3] * r * r * r;
    let total = cubic([0.9609, 0.6648, -1.705, 0.322])
        + t * cubic([0.1681, -1.6976, 0.9044, 1.4691])
        + t * t * cubic([-0.1267, 0.0553, 3.4802, -3.616]);
    let m = 1.0 - mu;
    let edge = cubic([-0.5568, 2.6678, -2.2858, 0.0]) + m * cubic([1.6266, -5.0684, 3.682, 0.0]);
    let b = (m * m * m * edge).max(0.0);
    f0 * (total - b).max(0.0) + f90 * b
}

/// The integral that the fit stands for, `(A, B)`: the lobe's samples of its own normal
/// distribution, over an even grid of the two numbers of a sample.
fn dfg_integral(roughness: f64, mu: f64) -> (f64, f64) {
    const RINGS: u32 = 256;
    const TURNS: u32 = 128;
    let alpha = roughness.max(0.02).powi(2);
    let a2 = alpha * alpha;
    let v = [(1.0 - mu * mu).sqrt(), 0.0, mu];
    let (mut a, mut b) = (0.0, 0.0);
    for i in 0..RINGS {
        let u = (f64::from(i) + 0.5) / f64::from(RINGS);
        let cos = ((1.0 - u) / (1.0 + (a2 - 1.0) * u)).sqrt();
        let sin = (1.0 - cos * cos).max(0.0).sqrt();
        for j in 0..TURNS {
            // Half a turn: the other half mirrors it.
            let phi = std::f64::consts::PI * (f64::from(j) + 0.5) / f64::from(TURNS);
            let h = [sin * phi.cos(), sin * phi.sin(), cos];
            let vh = dot(v, h);
            let lz = 2.0 * vh * h[2] - v[2];
            if vh <= 0.0 || lz <= 0.0 {
                continue;
            }
            let gv = lz * (mu * mu * (1.0 - a2) + a2).sqrt();
            let gl = mu * (lz * lz * (1.0 - a2) + a2).sqrt();
            let weight = 0.5 / (gv + gl) * lz * 4.0 * vh / h[2];
            let schlick = (1.0 - vh).powi(5);
            a += (1.0 - schlick) * weight;
            b += schlick * weight;
        }
    }
    let n = f64::from(RINGS * TURNS);
    (a / n, b / n)
}

#[test]
fn the_dfg_fit_is_close_to_the_lobes_own_integral() {
    let (mut metal, mut dielectric) = (0.0_f64, 0.0_f64);
    for i in 1..=20 {
        for j in 1..=12 {
            let (roughness, mu) = (f64::from(i) / 20.0, f64::from(j) / 12.0);
            let (a, b) = dfg_integral(roughness, mu);
            metal = metal.max((specular_dfg(1.0, 1.0, roughness, mu) - (a + b)).abs());
            // A dielectric has a lobe up to roughness 0.6.
            if roughness <= 0.6 {
                let want = 0.04 * a + b;
                dielectric =
                    dielectric.max((specular_dfg(0.04, 1.0, roughness, mu) / want - 1.0).abs());
            }
        }
    }
    eprintln!("dfg fit: metal off by {metal:.4} at most, dielectric by {dielectric:.3} of it");
    assert!(metal < 0.045, "a metal's share is off by {metal}");
    assert!(
        dielectric < 0.17,
        "a dielectric's share is off by {dielectric} of it"
    );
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
    let dielectric = 1.0 - smoothstep(0.4, 0.6, roughness);
    let fade = dielectric + (1.0 - dielectric) * metalness;
    let alpha = roughness.max(0.02).powi(2);
    let a2 = alpha * alpha;
    let c2 = ndoth.min(1.0).powi(2);
    let denominator = (1.0 - c2).max(0.0) + c2 * a2;
    let d = a2 / (std::f64::consts::PI * denominator * denominator).max(1e-20);
    let gv = ndotl * (ndotv * ndotv * (1.0 - a2) + a2).sqrt();
    let gl = ndotv * (ndotl * ndotl * (1.0 - a2) + a2).sqrt();
    let vis = 0.5 / (gv + gl).max(1e-6);
    let schlick = (1.0 - vdoth).clamp(0.0, 1.0).powi(5);
    let f0s: [f64; 3] = std::array::from_fn(|c| (0.04 + (colour[c] - 0.04) * metalness) * fade);
    let f90 = (f0s.into_iter().fold(0.0, f64::max) * 25.0).clamp(0.0, 1.0);
    std::array::from_fn(|c| {
        let f = f0s[c] + (f90 - f0s[c]) * schlick;
        let brdf = d * vis * f;
        // What the lobe reflects comes out of the diffuse light (`diffuse_kept`).
        let kept = (1.0 - specular_dfg(f0s[c], f90, roughness, ndotv)).max(0.0);
        let diffuse = colour[c] * (1.0 - metalness) * kept;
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
        ("polished", POLISHED),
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
        gpu.set_flat_ambient(false);
        let p = settled_primary(&mut gpu, &camera);
        let r = converged_reference(&mut gpu, &camera);
        gpu.set_flat_ambient(true);
        // Off the mirror direction the representative point's normalisation also scales down the
        // lobe's tail: metal is 29 % dim here (ADR 0005's ledger). The ratio is held from both
        // sides, so a change in either view shows.
        let (ratio, within) = if material == METAL {
            (0.706, 0.02)
        } else {
            (1.0, 0.05)
        };
        eprintln!("{name}: legacy disc Primary {p:?}, Reference {r:?}");
        for c in 0..3 {
            assert!(
                (p[c] / r[c].abs().max(1e-6) - ratio).abs() < within,
                "{name} channel {c}: Primary's sun highlight {p:?}, the Reference's {r:?}, expected \
                 {ratio} of it"
            );
        }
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
    // A mirror-smooth metal floor beside a tall rock block: the ceiling's traced reflection sees the
    // block where the floor's sky-only stand-in sees sky. Both tiers render without error.
    let mut store = BrickStore::new();
    let steel = MIRROR;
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

/// A floor of one `material`, 64 x 64 and 8 deep, its top at y = 0.
fn floor_of(material: Material) -> BrickStore {
    let mut store = BrickStore::new();
    for x in -32..32 {
        for z in -32..32 {
            for y in -8..0 {
                store.set(VoxelCoord([x, y, z]), Some(material));
            }
        }
    }
    store
}

/// A view 45 degrees down onto the floor at the origin, `fov_y` radians tall.
fn oblique(fov_y: f64) -> Camera {
    let mut camera = Camera::looking_at([0.5, 10.0, 10.5], [0.5, 0.0, 0.5]);
    camera.fov_y = fov_y;
    camera
}

/// The direction in which [`oblique`]'s middle ray leaves the floor: a sun there is mirrored into
/// the view.
const MIRRORED: [f32; 3] = [
    0.0,
    std::f32::consts::FRAC_1_SQRT_2,
    -std::f32::consts::FRAC_1_SQRT_2,
];

fn lit(scene: &Scene, table: &MaterialTable, sun: Sun) -> Offscreen {
    let mut gpu = Offscreen::with_materials(Resolution::native(48, 48), scene, table).unwrap();
    gpu.use_legacy_light();
    gpu.set_sun(sun);
    gpu.set_specular_tier(SpecularTier::FLOOR);
    // Bounce light on, as the game draws it.
    gpu.set_flat_ambient(false);
    gpu.set_reference_options(ReferenceOptions {
        flat_colours: true,
        ..Default::default()
    });
    gpu
}

/// Primary's mean once the radiance cache has settled.
fn settled_primary(gpu: &mut Offscreen, camera: &Camera) -> [f64; 3] {
    for _ in 0..40 {
        gpu.render(camera);
    }
    mean_primary(gpu, camera)
}

fn converged_reference(gpu: &mut Offscreen, camera: &Camera) -> [f64; 3] {
    gpu.render_reference(camera, 128);
    let accum = gpu.read_accumulation();
    std::array::from_fn(|c| {
        let pixels = accum.as_chunks::<3>().0;
        pixels.iter().map(|p| f64::from(p[c])).sum::<f64>() / pixels.len() as f64
    })
}

#[test]
fn primarys_sun_highlight_on_the_mirror_direction_matches_the_references_disc() {
    // The game's sun, 0.03 radians, on a floor seen where it mirrors the disc, with bounce light
    // on. The view is wider than the disc, so it holds the highlight and its surroundings.
    let sun = Sun::new(MIRRORED, DEFAULT_ANGULAR_RADIUS).unwrap();
    let camera = oblique(0.12);
    // Primary over Reference, measured (ADR 0005's ledger): the representative point is far off for
    // lobes much narrower than the disc, so each is held from both sides at what it is.
    let mut measured = Vec::new();
    for (name, material, ratio) in [
        ("polished", POLISHED, 1.273),
        ("glossy", GLOSSY, 1.051),
        ("metal", METAL, 0.897),
        ("mirror", MIRROR, 1.282),
        ("matte", MATTE, 1.007),
    ] {
        let scene = Scene::new(&floor_of(material), None);
        let mut gpu = lit(&scene, &table(), sun);
        let primary = settled_primary(&mut gpu, &camera);
        let reference = converged_reference(&mut gpu, &camera);
        let got: [f64; 3] = std::array::from_fn(|c| primary[c] / reference[c].max(1e-6));
        eprintln!("{name}: Primary {primary:?}, Reference {reference:?}, ratio {got:?}");
        measured.push((name, got, ratio));
    }
    for (name, got, ratio) in measured {
        assert!(
            got.iter().all(|g| (g - ratio).abs() < 0.02),
            "{name}: Primary is {got:?} of the Reference, expected {ratio}"
        );
    }
}

#[test]
fn a_dielectric_past_the_fade_renders_as_a_fully_rough_one_in_both_views() {
    // What "not on the shining list" means: at roughness 0.6 there is no lobe, bit for bit.
    let sun = Sun::new(MIRRORED, DEFAULT_ANGULAR_RADIUS).unwrap();
    let camera = oblique(0.8);
    let pictures = [0.6, 1.0].map(|roughness| {
        let table =
            MaterialTable::parse(&entry(1, "dull", [0.6, 0.5, 0.4], roughness, 0.0)).unwrap();
        let scene = Scene::new(&floor_of(Material(1)), None);
        let mut gpu = lit(&scene, &table, sun);
        gpu.set_specular_tier(SpecularTier::CEILING);
        let mut primary = gpu.render(&camera);
        for _ in 1..12 {
            primary = gpu.render(&camera);
        }
        gpu.render_reference(&camera, 4);
        (primary.rgba, gpu.read_accumulation())
    });
    assert!(pictures[0].0 == pictures[1].0, "Primary differs");
    assert!(pictures[0].1 == pictures[1].1, "the Reference differs");
}

#[test]
fn steel_under_a_leaf_canopy_gets_the_suns_full_highlight_from_the_reference() {
    // A shadow ray crosses the leaves and a bounce ray stops at them, so the sun's sample is the
    // only estimator of the light through the canopy and counts in full (#447, blocker 8). With
    // bounce light off the path ends at the steel and there is no weighing at all; with it on, the
    // picture may only gain the bounce light. A wide sun, so that the weight would be far from 1.
    let mut store = floor_of(METAL);
    for x in -32..32 {
        for z in -32..32 {
            store.set(VoxelCoord([x, 20, z]), Some(LEAF));
        }
    }
    let scene = Scene::new(&store, None);
    let camera = oblique(0.12);
    let mut gpu = lit(&scene, &table(), Sun::new(MIRRORED, 0.3).unwrap());
    gpu.set_sun_and_sky_only(true);
    let alone = converged_reference(&mut gpu, &camera);
    gpu.set_sun_and_sky_only(false);
    let with_bounces = converged_reference(&mut gpu, &camera);
    eprintln!("under leaves: sun only {alone:?}, with bounces {with_bounces:?}");
    for c in 0..3 {
        let ratio = with_bounces[c] / alone[c];
        assert!(
            alone[c] > 0.5 && (0.97..1.10).contains(&ratio),
            "channel {c}: {alone:?} alone, {with_bounces:?} with bounces"
        );
    }
}

/// The metals of the rough-wall measurement: iron, steel and copper as `materials.toml` has them,
/// and a gold-like one, over a floor of rock.
const WALL_METALS: [(&str, [f32; 3], f32); 4] = [
    ("iron", [0.545, 0.539, 0.533], 0.45),
    ("steel", [0.685, 0.679, 0.671], 0.3),
    ("copper", [0.94, 0.63, 0.53], 0.3),
    ("gold", [1.0, 0.77, 0.34], 0.3),
];

/// The shaded front face of a metal wall that stands on open rock and mirrors the ground before it
/// (the look-dev sheet's arrangement), under the game's light with the sun `elevation` degrees up
/// behind the wall: a renderer and its camera, which sees nothing but the face.
fn wall(
    colour: [f32; 3],
    roughness: f32,
    elevation: f32,
    tier: SpecularTier,
) -> (Offscreen, Camera) {
    const G: i32 = 1535;
    let table = MaterialTable::parse(&format!(
        "{}{}",
        entry(1, "rock", [0.19, 0.17, 0.15], 0.9, 0.0),
        entry(2, "metal", colour, roughness, 1.0)
    ))
    .unwrap();
    let mut store = BrickStore::new();
    for x in -96..96 {
        for z in -48..128 {
            for y in -4..0 {
                store.set(VoxelCoord([x, G + y, z]), Some(Material(1)));
            }
        }
    }
    for x in -16..16 {
        for y in 0..16 {
            for z in -12..0 {
                store.set(VoxelCoord([x, G + y, z]), Some(Material(2)));
            }
        }
    }
    let scene = Scene::new(&store, None);
    let mut camera = Camera::looking_at(
        [4.0, f64::from(G) + 30.0, 56.0],
        [0.0, f64::from(G) + 8.0, 0.0],
    );
    // Narrow enough that every pixel is on the front face.
    camera.fov_y = 0.14;
    let (s, c) = elevation.to_radians().sin_cos();
    let n = 1.09f32.sqrt();
    let sun = Sun::new([0.3 * c / n, s, -c / n], DEFAULT_ANGULAR_RADIUS).unwrap();
    let mut gpu = Offscreen::with_materials(Resolution::native(48, 48), &scene, &table).unwrap();
    gpu.set_ground_level(f64::from(G));
    gpu.set_sun(sun);
    gpu.set_flat_ambient(false);
    gpu.set_specular_tier(tier);
    (gpu, camera)
}

/// Primary over the Reference on the metal wall (`wall`), per channel.
fn wall_ratio(colour: [f32; 3], roughness: f32, elevation: f32, tier: SpecularTier) -> [f64; 3] {
    let (mut gpu, camera) = wall(colour, roughness, elevation, tier);
    for _ in 0..63 {
        gpu.render(&camera);
    }
    let primary = mean_primary(&mut gpu, &camera);
    let reference = converged_reference(&mut gpu, &camera);
    std::array::from_fn(|c| primary[c] / reference[c].max(1e-9))
}

#[test]
fn the_specular_light_is_the_same_at_two_pre_exposures() {
    // Every image that the lobe's light goes through holds it times the pre-exposure (#488): a
    // rough metal (the cache's surroundings) and a smooth one (on the higher tier, the traced
    // reflection in its half-float image) must come out the same at 0 and at 8 stops.
    for (roughness, tier) in [
        (0.3, SpecularTier::FLOOR),
        (0.05, SpecularTier::FLOOR),
        (0.05, SpecularTier::CEILING),
    ] {
        let seen = |stops: u32| -> Vec<f32> {
            let (mut gpu, camera) = wall([0.685, 0.679, 0.671], roughness, 55.0, tier);
            gpu.pin_pre_exposure(Some(stops));
            for _ in 0..16 {
                gpu.render(&camera);
            }
            let ((_, _, hdr), _) = gpu.read_hdr_and_bloom();
            assert_eq!(gpu.pre_exposure_stops(), stops);
            hdr.iter().flat_map(|p| [p[0], p[1], p[2]]).collect()
        };
        let plain = seen(0);
        let scaled = seen(8);
        let mean = plain.iter().map(|&v| f64::from(v)).sum::<f64>() / plain.len() as f64;
        let off = plain
            .iter()
            .zip(&scaled)
            .map(|(&a, &b)| f64::from((a - b).abs()))
            .sum::<f64>()
            / plain.len() as f64;
        eprintln!("roughness {roughness} {tier:?}: mean {mean:.5}, off by {off:.7}");
        assert!(mean > 0.01, "the wall is lit: {mean}");
        assert!(
            off < 0.002 * mean,
            "roughness {roughness} {tier:?}: {off} of a mean of {mean}"
        );
    }
}

/// What Primary gets of the Reference on a rough metal wall that mirrors the ground before it, at
/// noon (sunlit ground) and at golden hour (the wall's own shadow): the lobe's share of the
/// surroundings along it (`glossy_surroundings`). Held from both sides, so neither view can move
/// unnoticed. Where Primary differs from 1: the radiance cache holds one mean for all the surfaces
/// around a face, not the light from the direction the lobe looks in (ADR 0005's bias ledger). A
/// metal as rough as this never traces a ray, so both tiers draw it the same.
#[test]
fn a_rough_metal_wall_takes_the_light_of_what_it_mirrors() {
    // (Material, sun's elevation, Primary over the Reference in red, green and blue).
    let cases = [
        (WALL_METALS[0], 55.0, [0.995, 0.897, 0.745]),
        (WALL_METALS[0], 10.0, [0.866, 0.621, 0.495]),
        (WALL_METALS[1], 55.0, [0.839, 0.807, 0.748]),
        (WALL_METALS[1], 10.0, [1.286, 0.859, 0.661]),
        (WALL_METALS[2], 55.0, [0.840, 0.807, 0.748]),
        (WALL_METALS[2], 10.0, [1.277, 0.860, 0.661]),
        (WALL_METALS[3], 55.0, [0.840, 0.807, 0.748]),
        (WALL_METALS[3], 10.0, [1.275, 0.859, 0.662]),
        // The widest lobe takes the bounce light, and the fit of the lobe's integral holds there.
        (
            ("fully rough", [0.5, 0.5, 0.5], 1.0),
            55.0,
            [1.078, 1.025, 0.974],
        ),
    ];
    for ((name, colour, roughness), elevation, want) in cases {
        let ratio = wall_ratio(colour, roughness, elevation, SpecularTier::FLOOR);
        eprintln!("{name} at {elevation}: ratio {ratio:.3?}");
        for c in 0..3 {
            assert!(
                (ratio[c] - want[c]).abs() < 0.04,
                "{name} at {elevation} degrees: {ratio:.3?} of the Reference, expected {want:?}"
            );
        }
    }
}
