//! Leaf translucency (#402): a foliage Material's `transmission` gives a backlit face a diffuse
//! glow, lets a shadow ray pass through thin foliage, and is bounded by the machine's depth in
//! both views. Needs a Vulkan device (lavapipe in CI).

use brick_store::{BrickStore, Material, VoxelCoord};
use materials::MaterialTable;
use render::tracer::{
    LEAF_TRANSMISSION_DEPTH_CEILING, LEAF_TRANSMISSION_DEPTH_FLOOR, LEAF_TRANSMISSION_DEPTH_MID,
    leaf_transmission_depth,
};
use render::{Camera, Image, Look, Offscreen, Resolution, RtBackend, Scene, Sun};

/// A table with an opaque stone, a same-coloured translucent foliage Material, and a warm emitter.
fn emitter_table() -> MaterialTable {
    MaterialTable::parse(
        r#"
[[material]]
id = 1
name = "opaque"
category = "natural"
colour = [0.5, 0.5, 0.5]
noise_scale = 1.0
hue_jitter = 0.0
value_jitter = 0.0
roughness = 1.0
metalness = 0.0
emissive = [0.0, 0.0, 0.0]
emissive_intensity = 0.0
transparency = 0.0
transmission = 0.0
ior = 1.0
hardness = 1.0
density = 1000.0
fluid = "none"
walk_through = false
waterlogged = false

[[material]]
id = 200
name = "leaf"
category = "natural"
colour = [0.5, 0.5, 0.5]
noise_scale = 1.0
hue_jitter = 0.0
value_jitter = 0.0
roughness = 1.0
metalness = 0.0
emissive = [0.0, 0.0, 0.0]
emissive_intensity = 0.0
transparency = 0.0
transmission = 0.3
ior = 1.0
hardness = 1.0
density = 1000.0
fluid = "none"
walk_through = true
waterlogged = false

[[material]]
id = 201
name = "lamp"
category = "light"
colour = [1.0, 0.8, 0.6]
noise_scale = 1.0
hue_jitter = 0.0
value_jitter = 0.0
roughness = 1.0
metalness = 0.0
emissive = [1.0, 0.8, 0.6]
emissive_intensity = 4.0
transparency = 0.0
transmission = 0.0
ior = 1.0
hardness = 1.0
density = 1000.0
fluid = "none"
walk_through = false
waterlogged = false
"#,
    )
    .unwrap()
}

/// A canopy of `material` at y 5..6 above x and z -16..16, with a lamp at y 8..9 above its middle.
fn canopy_with_lamp(material: Material) -> Scene {
    let mut store = BrickStore::new();
    for x in -16..16 {
        for z in -16..16 {
            store.set(VoxelCoord([x, 5, z]), Some(material));
        }
    }
    for x in -2..2 {
        for z in -2..2 {
            for y in 8..9 {
                store.set(VoxelCoord([x, y, z]), Some(Material(201)));
            }
        }
    }
    Scene::new(&store, None)
}

const STONE: Material = Material(1);
const LEAVES: Material = Material(20);
const SIZE: u32 = 16;

/// A stone floor over x and z -40..40, y -8..0, and a canopy of `layers` Voxels of `material`
/// over x and z -40..40 at y 5 to 5 + `layers`.
fn floor_and_canopy(material: Material, layers: i32) -> Scene {
    let mut store = BrickStore::new();
    for x in -40..40 {
        for z in -40..40 {
            for y in -8..0 {
                store.set(VoxelCoord([x, y, z]), Some(STONE));
            }
            for y in 5..5 + layers {
                store.set(VoxelCoord([x, y, z]), Some(material));
            }
        }
    }
    Scene::new(&store, None)
}

fn gpu_of(scene: &Scene) -> Offscreen {
    let mut gpu = Offscreen::new(SIZE, SIZE, scene).unwrap();
    gpu.use_legacy_light();
    gpu.set_look(Look::LEGACY);
    // Only the sun: no ambient, GI, sky on surfaces or emitters, so what is measured is the sun's
    // direct light at the first surface.
    gpu.set_sun_and_sky_only(true);
    gpu
}

fn below_looking_up() -> Camera {
    let mut camera = Camera::looking_at([0.5, 2.0, 0.5], [0.5, 6.0, 0.5]);
    camera.fov_y = 0.2;
    camera
}

fn above_looking_down() -> Camera {
    let mut camera = Camera::looking_at([0.5, 2.0, 0.5], [0.5, 0.0, 0.5]);
    camera.fov_y = 0.2;
    camera
}

fn reference_mean_red(gpu: &mut Offscreen, camera: &Camera, samples: u32) -> f64 {
    gpu.reset_accumulation();
    for _ in 0..samples {
        gpu.reference_sample(camera);
    }
    let accumulation = gpu.read_accumulation();
    let pixels = accumulation.as_chunks::<3>().0;
    pixels.iter().map(|p| f64::from(p[0])).sum::<f64>() / pixels.len() as f64
}

fn primary_mean_red(gpu: &mut Offscreen, camera: &Camera) -> f64 {
    let image: Image = gpu.render(camera);
    image
        .rgba
        .chunks(4)
        .map(|p| f64::from(render::srgb_decode(f32::from(p[0]) / 255.0)))
        .sum::<f64>()
        / (image.width * image.height) as f64
}

#[test]
fn the_depth_bound_is_machine_scaled_and_bounds_the_ledger_error() {
    let most = MaterialTable::built_in()
        .defs()
        .iter()
        .map(|d| d.transmission)
        .fold(0.0f32, f32::max);
    assert!(most <= 0.30, "{most}");
    assert!(
        f64::from(most).powi(LEAF_TRANSMISSION_DEPTH_FLOOR as i32) < 0.01,
        "the floor's bound is over the ledger's 1%"
    );
    assert!(
        f64::from(most).powi(LEAF_TRANSMISSION_DEPTH_CEILING as i32) < 0.01,
        "the ceiling's bound is over the ledger's 1%"
    );
    // The low-end profile, and any machine without ray queries (the compute tracer), at the floor.
    assert_eq!(
        leaf_transmission_depth(&machine::Profile::LOW_END, true),
        LEAF_TRANSMISSION_DEPTH_FLOOR
    );
    let mid = machine::Profile {
        threads: 8,
        memory: 16 * machine::GIB,
        video_memory: None,
        ray_queries: true,
    };
    assert_eq!(
        leaf_transmission_depth(&mid, true),
        LEAF_TRANSMISSION_DEPTH_MID
    );
    let big = machine::Profile {
        threads: 12,
        memory: 24 * machine::GIB,
        video_memory: None,
        ray_queries: true,
    };
    assert_eq!(
        leaf_transmission_depth(&big, true),
        LEAF_TRANSMISSION_DEPTH_CEILING
    );
    assert_eq!(
        leaf_transmission_depth(&big, false),
        LEAF_TRANSMISSION_DEPTH_FLOOR
    );
}

#[test]
fn a_backlit_crown_glows_in_both_views_and_an_opaque_one_does_not() {
    let sun = Sun::new([0.0, 1.0, 0.0], 0.02).unwrap();
    let camera = below_looking_up();

    let mut leaves = gpu_of(&floor_and_canopy(LEAVES, 1));
    leaves.set_sun(sun);
    leaves.set_leaf_transmission_depth(Some(LEAF_TRANSMISSION_DEPTH_FLOOR));
    let leaves_reference = reference_mean_red(&mut leaves, &camera, 32);
    let leaves_primary = primary_mean_red(&mut leaves, &camera);

    let mut stone = gpu_of(&floor_and_canopy(STONE, 1));
    stone.set_sun(sun);
    stone.set_leaf_transmission_depth(Some(LEAF_TRANSMISSION_DEPTH_FLOOR));
    let stone_reference = reference_mean_red(&mut stone, &camera, 32);
    let stone_primary = primary_mean_red(&mut stone, &camera);

    eprintln!(
        "backlit crown: leaves reference {leaves_reference:.4}, primary {leaves_primary:.4}; \
         stone reference {stone_reference:.4}, primary {stone_primary:.4}"
    );
    assert!(
        leaves_reference > 0.01,
        "the backlit crown does not glow: {leaves_reference}"
    );
    assert!(
        stone_reference < 1e-4,
        "the opaque underside glows: {stone_reference}"
    );
    assert!(
        leaves_primary > 0.01,
        "the backlit crown does not glow in Primary: {leaves_primary}"
    );
    assert!(
        stone_primary < 1e-3,
        "the opaque underside glows in Primary: {stone_primary}"
    );
    let agreement = leaves_primary / leaves_reference;
    assert!(
        (agreement - 1.0).abs() < 0.08,
        "Primary and the Reference disagree on the backlit crown: {leaves_primary} vs {leaves_reference} ({agreement:.3})"
    );
}

#[test]
fn the_depth_bound_changes_the_light_through_a_thick_canopy_at_both_depths() {
    // Five leaf Voxels in the sun's way: the floor's shadow ray gets through with the ceiling's
    // depth (8) and is stopped at the floor's bound (4), in both views.
    let scene = floor_and_canopy(LEAVES, 5);
    let sun = Sun::new([0.0, 1.0, 0.0], 0.02).unwrap();
    let camera = above_looking_down();

    let mut floor = gpu_of(&scene);
    floor.set_sun(sun);
    floor.set_leaf_transmission_depth(Some(LEAF_TRANSMISSION_DEPTH_FLOOR));
    let floor_reference = reference_mean_red(&mut floor, &camera, 32);
    let floor_primary = primary_mean_red(&mut floor, &camera);

    let mut ceiling = gpu_of(&scene);
    ceiling.set_sun(sun);
    ceiling.set_leaf_transmission_depth(Some(LEAF_TRANSMISSION_DEPTH_CEILING));
    let ceiling_reference = reference_mean_red(&mut ceiling, &camera, 32);
    let ceiling_primary = primary_mean_red(&mut ceiling, &camera);

    eprintln!(
        "thick canopy: floor depth reference {floor_reference:.6}, primary {floor_primary:.6}; \
         ceiling depth reference {ceiling_reference:.6}, primary {ceiling_primary:.6}"
    );
    assert!(
        floor_reference < 1e-6,
        "the floor still gets sun through five leaves at depth 4: {floor_reference}"
    );
    assert!(
        ceiling_reference > floor_reference + 1e-4,
        "the ceiling depth lets no more light through: {ceiling_reference} vs {floor_reference}"
    );
    assert!(
        floor_primary < 1e-6,
        "Primary still gets sun through five leaves at depth 4: {floor_primary}"
    );
    assert!(
        ceiling_primary > floor_primary + 1e-4,
        "Primary's ceiling depth lets no more light through: {ceiling_primary} vs {floor_primary}"
    );
    assert!(
        ceiling_primary < 0.05 && ceiling_primary < ceiling_reference + 0.02,
        "Primary's ceiling depth is too bright against the Reference: {ceiling_primary} vs {ceiling_reference}"
    );
}

#[test]
fn the_hardware_backend_transmits_through_leaves_the_same_as_compute() {
    let scene = floor_and_canopy(LEAVES, 2);
    let sun = Sun::new([0.0, 1.0, 0.0], 0.02).unwrap();
    let camera = below_looking_up();
    let mut compute = gpu_of(&scene);
    compute.set_sun(sun);
    compute.set_leaf_transmission_depth(Some(LEAF_TRANSMISSION_DEPTH_FLOOR));
    let compute_primary = primary_mean_red(&mut compute, &camera);
    let compute_reference = reference_mean_red(&mut compute, &camera, 16);

    let mut hw =
        Offscreen::with_backend(Resolution::native(SIZE, SIZE), &scene, RtBackend::Hardware)
            .unwrap();
    if hw.rt().active != RtBackend::Hardware {
        eprintln!("skipped: {:?}", hw.rt().fallback);
        return;
    }
    hw.use_legacy_light();
    hw.set_look(Look::LEGACY);
    hw.set_sun_and_sky_only(true);
    hw.set_sun(sun);
    hw.set_leaf_transmission_depth(Some(LEAF_TRANSMISSION_DEPTH_FLOOR));
    let hw_primary = primary_mean_red(&mut hw, &camera);
    let hw_reference = reference_mean_red(&mut hw, &camera, 16);
    eprintln!(
        "hardware vs compute: primary {hw_primary:.4} vs {compute_primary:.4}, \
         reference {hw_reference:.4} vs {compute_reference:.4}"
    );
    assert!((hw_primary / compute_primary - 1.0).abs() < 0.08);
    assert!((hw_reference / compute_reference - 1.0).abs() < 0.08);
}

#[test]
fn an_emitter_behind_a_leaf_lights_its_front_in_the_reference() {
    let camera = below_looking_up();
    // Sun below the horizon: the surface's light is the sky's reflection (the same colour on both
    // canopies) plus the emitter's light, which only the translucent canopy lets through.
    let sun = Sun::new([0.0, -1.0, 0.0], 0.02).unwrap();
    let table = emitter_table();
    let smooth = |material: Material| {
        let scene = canopy_with_lamp(material);
        let mut gpu =
            Offscreen::with_materials(Resolution::native(SIZE, SIZE), &scene, &table).unwrap();
        gpu.use_legacy_light();
        gpu.set_look(Look::LEGACY);
        gpu.set_sun(sun);
        gpu.set_leaf_transmission_depth(Some(LEAF_TRANSMISSION_DEPTH_FLOOR));
        reference_mean_red(&mut gpu, &camera, 16)
    };
    let opaque = smooth(Material(1));
    let leaves = smooth(Material(200));
    eprintln!("emitter behind leaves: opaque {opaque:.5}, leaves {leaves:.5}");
    assert!(
        leaves > opaque + 0.02,
        "the emitter does not shine through the leaf: {leaves} vs {opaque}"
    );
}
