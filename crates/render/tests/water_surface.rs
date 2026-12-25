//! The water's surface in the Reference view (#368, ADR 0005's "Water" row): a mirror under the sun
//! is counted once, the first-hit rule, and the shore foam. Each has an answer that is worked out
//! from the Material table and the sun's light alone, so none needs a FLIP or an image to compare
//! with.
//!
//! These run on lavapipe in CI. Needs a Vulkan device.

mod common;

use brick_store::{BrickStore, Material, VoxelCoord};
use common::{PRIMARY, REFERENCE, check_golden};
use materials::MaterialTable;
use render::lod::Bands;
use render::scene::Bound;
use render::{Camera, Offscreen, ReferenceOptions, Resolution, Scene, Stages, Sun, WaterTier};

const ROCK: Material = Material(1);
const WATER: Material = Material(27);
const SEAGRASS: Material = Material(83);
/// A Material that is the water's twin in every number but its id, so that nothing treats it as water.
const POND: Material = Material(200);
/// The molten core: a Material that lights (emissive), so that a bank of it is seen in a mirror by its own light.
const LAMP: Material = Material(16);
const SNOW: Material = Material(14);
/// The glint's scale (`WATER_D_GLINT` in `water_waves.wgsl`): the sun's disc in the mirror, at its real strength (#487).
const GLINT: f64 = 1.0;

/// The built-in table plus `POND`, a Material of the water's colour that is not water. It is at
/// roughness 1.0, because a later hit on water is an ordinary diffuse surface (ADR 0005's first-hit
/// rule, #404).
fn table() -> MaterialTable {
    let built_in = MaterialTable::built_in();
    let water = built_in.by_name("water").expect("the water Material");
    let mut source = String::new();
    for d in built_in.defs() {
        source.push_str(&format!(
            "[[material]]\nid = {}\nname = \"{}\"\ncategory = \"natural\"\ncolour = {:?}\nnoise_scale = 1.0\n\
             hue_jitter = 0.0\nvalue_jitter = 0.0\nroughness = {}\nmetalness = 0.0\n\
             emissive = {:?}\nemissive_intensity = {}\ntransparency = {}\ntransmission = {}\nior = {}\n\
             hardness = 1.0\ndensity = 1000.0\nfluid = \"none\"\nwalk_through = {}\nwaterlogged = {}\n",
            d.id,
            d.name,
            d.colour,
            d.roughness,
            d.emissive,
            d.emissive_intensity,
            d.transparency,
            d.transmission,
            d.ior,
            d.walk_through,
            d.waterlogged
        ));
    }
    source.push_str(&format!(
        "[[material]]\nid = {}\nname = \"pond\"\ncategory = \"natural\"\ncolour = {:?}\nnoise_scale = 1.0\n\
         hue_jitter = 0.0\nvalue_jitter = 0.0\nroughness = {}\nmetalness = 0.0\n\
         emissive = [0.0, 0.0, 0.0]\nemissive_intensity = 0.0\ntransparency = {}\ntransmission = 0.0\nior = {}\n\
         hardness = 1.0\ndensity = 1000.0\nfluid = \"none\"\nwalk_through = false\nwaterlogged = false\n",
        POND.0, water.colour, 1.0, water.transparency, water.ior
    ));
    MaterialTable::parse(&source).unwrap()
}

fn offscreen(scene: &Scene, size: u32) -> Offscreen {
    let mut offscreen =
        Offscreen::with_materials(Resolution::native(size, size), scene, &table()).unwrap();
    offscreen.use_legacy_light();
    offscreen.set_reference_options(ReferenceOptions {
        flat_colours: true,
        ..Default::default()
    });
    // Nothing is left to the machine: the floor's tier and a calm sea, so that the surface is the
    // flat one whose answer is worked out.
    offscreen.set_water_tier(WaterTier::FLOOR);
    offscreen.set_specular_tier(render::SpecularTier::FLOOR);
    offscreen.set_water_wind(Some([0.0; 3]));
    offscreen.set_water_time(0.0);
    offscreen
}

/// A slab of `material` over `x` and `z` from `low` to `high`, `y` from 0 to `height`.
fn slab(store: &mut BrickStore, material: Material, low: i32, high: i32, height: i32) {
    for x in low..high {
        for z in low..high {
            for y in 0..height {
                store.set(VoxelCoord([x, y, z]), Some(material));
            }
        }
    }
}

/// The mean of one channel of the accumulation.
fn channel_mean(accumulation: &[f32], channel: usize) -> f64 {
    let pixels = accumulation.as_chunks::<3>().0;
    pixels.iter().map(|p| f64::from(p[channel])).sum::<f64>() / pixels.len() as f64
}

/// A camera `distance` Voxels from `at`, looking at it along `towards` (a unit vector), with a field of
/// view of `fov` radians: the whole image sees only a little round `at`.
fn camera_along(at: [f64; 3], towards: [f64; 3], distance: f64, fov: f64) -> Camera {
    let from = [0, 1, 2].map(|a| at[a] - towards[a] * distance);
    let mut camera = Camera::looking_at(from, at);
    camera.fov_y = fov;
    camera
}

/// Schlick's term, as `water_fresnel` has it, for a ray whose cosine to the normal is `facing`.
fn schlick(facing: f64, ior: f64) -> f64 {
    let f0 = ((ior - 1.0) / (ior + 1.0)).powi(2);
    f0 + (1.0 - f0) * (1.0 - facing).powi(5)
}

#[test]
fn a_mirror_under_the_sun_is_counted_once_in_the_reference() {
    assert!(
        include_str!("../src/shaders/water_waves.wgsl")
            .contains(&format!("const WATER_D_GLINT: f32 = {GLINT:?};")),
        "GLINT is not the shader's"
    );
    // Flat still water and a wall of rock side by side, a sun whose mirror image is in the water's
    // view. The sun's light that the image holds is F times the disc's radiance (the mirror's) plus
    // (1 - F) times the body's diffuse share of the sun: and no more. The rock gives the sun's
    // light as the estimator has it (albedo times cos, exact: ADR 0005), so the answer is found
    // from the images alone: the difference between the sun above the horizon and below it.
    let mut store = BrickStore::new();
    slab(&mut store, WATER, 0, 16, 8);
    // The rock is the same slab, 32 Voxels over, and flat: its top is a floor of albedo `a`.
    for x in 32..48 {
        for z in 0..16 {
            for y in 0..8 {
                store.set(VoxelCoord([x, y, z]), Some(ROCK));
            }
        }
    }
    let scene = Scene::new(&store, None);
    let (azimuth, elevation, radius) = (0.5f32, 0.35f32, 0.2f32);
    let sun = Sun::from_angles(azimuth, elevation, radius);
    let below = Sun::from_angles(azimuth, -0.3, radius);
    let up_of_the_sun = f64::from(elevation.sin());
    // The sun's direction, which the camera sees the mirror image of: the view is the sun's with
    // its height flipped.
    let to_sun = [
        f64::from(azimuth.sin() * elevation.cos()),
        up_of_the_sun,
        f64::from(azimuth.cos() * elevation.cos()),
    ];
    let view = [to_sun[0], -to_sun[1], to_sun[2]];
    let on_water = camera_along([8.0, 8.0, 8.0], view, 20.0, 0.02);
    let on_rock = camera_along([40.0, 8.0, 8.0], view, 20.0, 0.02);

    let mut image = offscreen(&scene, 16);
    let mut mean = |sun: Sun, camera: &Camera| {
        image.set_sun(sun);
        image.reset_accumulation();
        for _ in 0..64 {
            image.reference_sample(camera);
        }
        channel_mean(&image.read_accumulation(), 1)
    };
    let water_with = mean(sun, &on_water);
    let water_without = mean(below, &on_water);
    let rock_with = mean(sun, &on_rock);
    let rock_without = mean(below, &on_rock);

    // The rock's difference is albedo * (the sun's light on a surface facing it) * cos, so what the
    // sun's light is (as the haze lets it through) is that over the albedo and the cosine.
    let table = table();
    let albedo_rock = f64::from(table.by_name("rock").unwrap().colour[1]);
    let albedo_water = f64::from(table.by_name("water").unwrap().colour[1]);
    let ior = f64::from(table.by_name("water").unwrap().ior);
    let light = (rock_with - rock_without) / (albedo_rock * up_of_the_sun);
    assert!(
        light > 0.0,
        "the rock has no sun: {rock_with} {rock_without}"
    );

    let facing = up_of_the_sun;
    let fresnel = schlick(facing, ior);
    // The disc's radiance: the sun's light over twice (1 - cos radius), which is its solid angle over 2 pi.
    let disc = GLINT * light / (2.0 * (1.0 - f64::from(radius).cos()));
    let expected = fresnel * disc + (1.0 - fresnel) * albedo_water * light * up_of_the_sun;
    let measured = water_with - water_without;
    eprintln!(
        "F {fresnel:.4}, the sun's light {light:.4}, disc {disc:.3}: the water gains {measured:.4}, \
         expected {expected:.4}; counted twice would be {:.4}",
        2.0 * fresnel * disc + (1.0 - fresnel) * albedo_water * light * up_of_the_sun
    );
    // The coin that chooses the mirror is the only noise, and it is the same in both images (same
    // seed, same F), so the difference is what the mirror caught, less 4 % of itself at most.
    assert!(
        (measured - expected).abs() < 0.04 * expected,
        "the water gains {measured}, expected {expected}"
    );
    // Counting the disc by both the mirror and a sample of the sun's lobe would gain twice the mirror's share.
    assert!(
        (measured - 2.0 * fresnel * disc).abs() > 0.5 * fresnel * disc,
        "the mirror's sun is counted twice: {measured}"
    );
}

#[test]
fn the_sun_glints_as_much_in_primary_as_in_the_reference_when_it_is_low() {
    // The disc in a mirror shows wherever the sun is not hidden: its cosine to the still surface
    // dims the water's body (and the sun's body-light is Primary's own estimate of that), not the disc.
    // A sun 3 degrees over the sea is the case where the cosine is 0.05: the gain from the sun in
    // Primary's lit image must be the Reference's, the mirror of the disc and the body's small share.
    let mut store = BrickStore::new();
    slab(&mut store, WATER, 0, 16, 8);
    let scene = Scene::new(&store, None);
    let (azimuth, elevation, radius) = (0.5f32, 0.05f32, 0.1f32);
    let sun = Sun::from_angles(azimuth, elevation, radius);
    let below = Sun::from_angles(azimuth, -0.3, radius);
    let to_sun = [
        f64::from(azimuth.sin() * elevation.cos()),
        f64::from(elevation.sin()),
        f64::from(azimuth.cos() * elevation.cos()),
    ];
    let camera = camera_along(
        [8.0, 8.0, 8.0],
        [to_sun[0], -to_sun[1], to_sun[2]],
        20.0,
        0.02,
    );
    let mut image = offscreen(&scene, 16);
    let gain = |image: &mut Offscreen, primary: bool| -> f64 {
        let mut mean = |sun: Sun| {
            image.set_sun(sun);
            if primary {
                image.set_stages(Stages::NONE);
                image.render(&camera);
                let ((_, _, light), _) = image.read_hdr_and_bloom();
                light.iter().map(|p| f64::from(p[1])).sum::<f64>() / light.len() as f64
            } else {
                image.reset_accumulation();
                for _ in 0..64 {
                    image.reference_sample(&camera);
                }
                channel_mean(&image.read_accumulation(), 1)
            }
        };
        mean(sun) - mean(below)
    };
    let (primary, reference) = (gain(&mut image, true), gain(&mut image, false));
    eprintln!("the sun's gain over the sea: Primary {primary:.4}, the Reference {reference:.4}");
    assert!(reference > 0.03, "no glint in the Reference: {reference}");
    // The two weigh the disc and the body in different ways (a hashed coin there, a Fresnel mix
    // here), and Primary's shadow rays are 2 against the Reference's 64 samples: they are within
    // 15 % (10 % is measured). Primary had half the glint when the cosine dimmed it.
    assert!(
        (primary - reference).abs() < 0.15 * reference,
        "Primary's glint is {primary}, the Reference's {reference}"
    );
}

#[test]
fn a_later_hit_on_water_is_diffuse_and_the_first_is_not() {
    // A box of rock, open to the sky, whose floor is water in one image and its twin, a Material of
    // the same numbers that is not water, in the other. The camera looks across it at the far wall, with a
    // field of view too narrow to see the floor: water is only ever a later hit, a bounce's, so
    // that the two images are the same to the last bit. Looking down at the floor, water is the
    // first hit, and it is not the same: the mirror and the foam are there.
    let build = |floor: Material| {
        let mut store = BrickStore::new();
        for x in -2..14 {
            for y in -2..14 {
                for z in -2..14 {
                    let inside = (0..12).contains(&x) && (0..12).contains(&z) && y >= 0;
                    if !inside && y < 12 {
                        store.set(VoxelCoord([x, y, z]), Some(ROCK));
                    }
                }
            }
        }
        for x in 0..12 {
            for z in 0..12 {
                store.set(VoxelCoord([x, 0, z]), Some(floor));
            }
        }
        Scene::new(&store, None)
    };
    let image = |floor: Material, camera: &Camera| {
        let mut offscreen = offscreen(&build(floor), 16);
        offscreen.set_sun(Sun::from_angles(0.5, 0.9, 0.12));
        for _ in 0..16 {
            offscreen.reference_sample(camera);
        }
        offscreen.read_accumulation()
    };
    let mut across = Camera::looking_at([6.0, 6.0, 1.0], [6.0, 6.0, 10.0]);
    across.fov_y = 0.2;
    let (a, b) = (image(WATER, &across), image(POND, &across));
    assert_eq!(a, b, "a later hit on water is not the surface of a pond");

    let mut down = Camera::looking_at([6.0, 6.0, 1.0], [6.0, 0.5, 6.0]);
    down.fov_y = 0.2;
    let (a, b) = (image(WATER, &down), image(POND, &down));
    let apart = a
        .iter()
        .zip(&b)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0f32, f32::max);
    assert!(
        apart > 1e-3,
        "the first hit on water is shaded as a pond's: {apart}"
    );
}

/// How white the foam makes a pixel: the red over the green, which is 0.1 for the water's teal and
/// above 0.9 for the foam's white.
fn whiteness(accumulation: &[f32], pixel: usize) -> f64 {
    let p = &accumulation.as_chunks::<3>().0[pixel];
    f64::from(p[0]) / f64::from(p[1].max(1e-6))
}

#[test]
fn foam_shows_along_a_shore_within_30_m_and_not_in_open_water_or_beyond() {
    // A sea of water over 80 by 80 Voxels with a bank of rock that stands above it on one side: the
    // water's surface Voxels beside the rock are the shore. From a metre above, the shore is
    // white, and the open water is the teal; from 35 m up (700 Voxels), the same shore has no
    // foam in it.
    let mut store = BrickStore::new();
    slab(&mut store, WATER, -40, 40, 8);
    for x in 24..40 {
        for z in -40..40 {
            for y in 0..12 {
                store.set(VoxelCoord([x, y, z]), Some(ROCK));
            }
        }
    }
    let scene = Scene::new(&store, None);
    let size = 64;
    let mut image = offscreen(&scene, size);
    // Straight down; the shore (x = 24) is the middle of a view round (24, 8, 20), and a view round
    // (-10, 8, 20) is all open water.
    let look = |at: [f64; 3], height: f64, fov: f64| {
        let mut camera = Camera::looking_at([at[0], at[1] + height, at[2] + 0.001], at);
        camera.fov_y = fov;
        camera
    };
    let mut render = |camera: &Camera| {
        image.reset_accumulation();
        for _ in 0..16 {
            image.reference_sample(camera);
        }
        image.read_accumulation()
    };
    let size = size as usize;
    let near_shore = render(&look([24.0, 8.0, 20.0], 12.0, 70f64.to_radians()));
    let open = render(&look([-10.0, 8.0, 20.0], 12.0, 70f64.to_radians()));
    // The left half of the row of the image through its middle, which is over the water (the bank is
    // on the right of the shore, and its rock is nearly white as the red over the green goes): the
    // most white of it is the foam's.
    let row_max = |image: &[f32]| {
        (0..size / 2 - 1)
            .map(|x| whiteness(image, size / 2 * size + x))
            .fold(0.0f64, f64::max)
    };
    let (shore, water) = (row_max(&near_shore), row_max(&open));
    eprintln!("whiteness: shore {shore:.3}, open water {water:.3}");
    assert!(shore > 0.5, "no foam along the shore: {shore}");
    assert!(water < 0.4, "foam in open water: {water}");

    // Beyond 30 m: the same shore, from 700 Voxels (35 m) up, through a narrow view of it.
    let far = render(&look([24.0, 8.0, 20.0], 700.0, 0.04));
    let beyond = row_max(&far);
    eprintln!("whiteness beyond 30 m: {beyond:.3}");
    // (The mirror's sky is not teal: open water reads about 0.3 and 0.4 on this measure.)
    assert!(
        beyond < shore - 0.3,
        "foam beyond 30 m: {beyond} against {shore}"
    );
}

/// A lake of 120 by 120 Voxels with a bank of rock that stands above it on one side, seen from the
/// water's level with the sun low behind the bank's far side: waves, glints, the sky in the water and
/// the foam along the shore, at a pinned time, a pinned wind and the floor's tier.
fn the_golden_shore() -> (Scene, Camera) {
    let mut store = BrickStore::new();
    slab(&mut store, WATER, -60, 60, 8);
    for x in 20..60 {
        for z in -60..60 {
            for y in 0..12 {
                store.set(VoxelCoord([x, y, z]), Some(ROCK));
            }
        }
    }
    (
        Scene::new(&store, None),
        Camera::looking_at([4.0, 11.0, 20.0], [14.0, 8.0, -4.0]),
    )
}

#[test]
fn the_waves_the_glints_and_the_foam_are_in_the_approved_golden_images() {
    // One golden for each view, so that a change to either's water is seen: the lit image of Primary,
    // and the Reference's mean of 16 samples (which follows the mirror, so it shows the bank in the
    // water, which Primary's floor does not).
    let (scene, camera) = the_golden_shore();
    let mut gpu = Offscreen::new(192, 108, &scene).unwrap();
    gpu.set_water_tier(WaterTier::FLOOR);
    gpu.set_specular_tier(render::SpecularTier::FLOOR);
    gpu.set_water_wind(Some([9.0, 0.0, 3.0]));
    gpu.set_water_time(137.0);
    gpu.set_sun(Sun::from_angles(2.6, 0.3, 0.04));
    check_golden("water_shore_192x108.png", &gpu.render(&camera), &PRIMARY);
    check_golden(
        "water_shore_reference_192x108_16spp.png",
        &gpu.render_reference(&camera, 16),
        &REFERENCE,
    );
}

/// A pond of `depth` Voxels of water over a bed of rock that is 6 Voxels thick: 64 Voxels square.
fn pond(depth: i32) -> Scene {
    Scene::new(&pond_store(depth, 6), None)
}

fn pond_store(depth: i32, bed: i32) -> BrickStore {
    let mut store = BrickStore::new();
    for x in 0..64 {
        for z in 0..64 {
            for y in -bed..0 {
                store.set(VoxelCoord([x, y, z]), Some(ROCK));
            }
            for y in 0..depth {
                store.set(VoxelCoord([x, y, z]), Some(WATER));
            }
        }
    }
    store
}

/// The mean red of the Reference's view straight down at the pond of `depth` Voxels, at `tier`, and the
/// whole accumulation.
fn pond_seen_from_above(depth: i32, tier: WaterTier) -> (f64, Vec<f32>) {
    let scene = pond(depth);
    let mut image = offscreen(&scene, 16);
    image.set_water_tier(tier);
    image.set_sun(Sun::from_angles(0.5, 0.9, 0.1));
    let camera = camera_along(
        [32.0, f64::from(depth), 32.0],
        [0.04, -1.0, 0.03],
        20.0,
        0.02,
    );
    for _ in 0..16 {
        image.reference_sample(&camera);
    }
    let accumulation = image.read_accumulation();
    (channel_mean(&accumulation, 0), accumulation)
}

#[test]
fn the_bed_shows_through_shallow_water_and_fades_out_over_the_falloff_at_the_tiers_depth() {
    // The look's falloff is 3.5 m (`WATER_D_FALLOFF_M`), and the floor's D of 2 m is the less: water 4
    // Voxels (0.2 m) deep shows the rock bed's red through it (the water's own deep colour has almost
    // none), 30 Voxels (1.5 m) shows less, and 2 m (D at the floor) none: the deep colour.
    let floor = WaterTier::FLOOR;
    let (shallow, _) = pond_seen_from_above(4, floor);
    let (middle, _) = pond_seen_from_above(30, floor);
    let (at_depth, _) = pond_seen_from_above(40, floor);
    let (deeper, _) = pond_seen_from_above(80, floor);
    eprintln!("red: 0.2 m {shallow:.4}, 1.5 m {middle:.4}, 2 m {at_depth:.4}, 4 m {deeper:.4}");
    assert!(
        shallow > 1.5 * deeper,
        "the bed does not show: {shallow} vs {deeper}"
    );
    assert!(
        shallow > middle && middle > deeper + 0.002,
        "the bed does not fade with the depth: {shallow} {middle} {deeper}"
    );
    // T is 0 from D on: a pond as deep as D has the deep colour, the same as one twice as deep.
    assert!(
        (at_depth - deeper).abs() < 1e-5,
        "the water is not opaque at D: {at_depth} {deeper}"
    );

    // The tier's D reaches the renderer: 2.5 m (50 Voxels) of water is deep at the floor (D 2 m) and
    // clear enough at the ceiling (D 8 m, so the falloff's 3.5 m) to show the rock.
    let (at_floor, _) = pond_seen_from_above(50, floor);
    let (at_ceiling, _) = pond_seen_from_above(50, WaterTier::CEILING);
    eprintln!("2.5 m: floor {at_floor:.4}, ceiling {at_ceiling:.4}");
    assert!((at_floor - deeper).abs() < 1e-5, "{at_floor} {deeper}");
    assert!(at_ceiling > at_floor + 0.002, "{at_ceiling} {at_floor}");
    // And past the falloff the ceiling's is as opaque as the floor's: 4 m of water.
    let (deep_ceiling, _) = pond_seen_from_above(80, WaterTier::CEILING);
    assert!(
        (deep_ceiling - deeper).abs() < 1e-5,
        "{deep_ceiling} {deeper}"
    );
}

#[test]
fn distant_shallows_keep_their_bed_at_the_coarse_level_they_are_drawn_at() {
    // The straight-on ray walks the Voxels of the hit's own level. A pond seen from far enough is drawn at a
    // coarse level (level 0 reaches 20 Voxels here), where a walk at level 0 would find no bricks and
    // read the water as the deep sea's: the shallow pond (a metre) must show its bed as the deep one
    // (4 m) does not, at the coarse level as at level 0.
    let red = |depth: i32, coarse: bool| -> f64 {
        // A bed of a whole brick of the coarse levels (64 Voxels), so that it is there at them.
        let mut store = pond_store(depth, 64);
        let camera = camera_along(
            [32.0, f64::from(depth), 32.0],
            [0.04, -1.0, 0.03],
            100.0,
            0.05,
        );
        let scene = if coarse {
            store.build_lod(5);
            let at = [32.0, f64::from(depth) + 100.0, 32.0];
            let ball = Bound {
                centre: [32, 0, 32],
                radius: 4000,
            };
            Scene::rings(&store, at, Bands::with_d0(20.0), ball).unwrap()
        } else {
            Scene::new(&store, None)
        };
        let mut image = offscreen(&scene, 16);
        image.set_flat_ambient(false);
        image.set_water_tier(WaterTier::CEILING);
        image.set_sun(Sun::from_angles(0.5, 0.9, 0.1));
        image.reset_accumulation();
        for _ in 0..32 {
            image.reference_sample(&camera);
        }
        channel_mean(&image.read_accumulation(), 0)
    };
    let (fine_shallow, fine_deep) = (red(20, false), red(80, false));
    let (coarse_shallow, coarse_deep) = (red(20, true), red(80, true));
    eprintln!(
        "red: level 0 {fine_shallow:.4} over {fine_deep:.4}; coarse {coarse_shallow:.4} over {coarse_deep:.4}"
    );
    assert!(fine_shallow > 1.5 * fine_deep, "no bed at level 0");
    assert!(
        coarse_shallow > 1.5 * coarse_deep,
        "the shallows are deep at a coarse level: {coarse_shallow} over {coarse_deep}"
    );
}

#[test]
fn primary_sees_through_the_water_as_the_reference_does() {
    // The straight-on ray is one function; Primary's `water_pass` and the Reference's first hit both
    // call it, so the shallows are the same colour in both (to the estimators' noise).
    for depth in [4, 24] {
        let scene = pond(depth);
        let mut image = offscreen(&scene, 16);
        // Primary with the GI the game has, not the flat ambient the tests start with.
        image.set_flat_ambient(false);
        image.set_water_tier(WaterTier::FLOOR);
        image.set_sun(Sun::from_angles(0.5, 0.9, 0.1));
        let camera = camera_along(
            [32.0, f64::from(depth), 32.0],
            [0.04, -1.0, 0.03],
            20.0,
            0.02,
        );
        image.reset_accumulation();
        for _ in 0..64 {
            image.reference_sample(&camera);
        }
        let reference = channel_mean(&image.read_accumulation(), 0);
        image.set_stages(Stages::NONE);
        for _ in 0..8 {
            image.render(&camera);
        }
        let ((_, _, light), _) = image.read_hdr_and_bloom();
        let primary = light.iter().map(|p| f64::from(p[0])).sum::<f64>() / light.len() as f64;
        eprintln!("{depth} Voxels: Primary {primary:.4}, the Reference {reference:.4}");
        assert!(
            (primary - reference).abs() < 0.12 * reference,
            "Primary sees {primary} through {depth} Voxels, the Reference {reference}"
        );
    }
}

/// A lake, with a tall bank of `bank` on one side if there is one, and a camera on the water's level looking
/// along it so that the bank is only seen in the water's mirror.
fn mirrored_bank(bank: Option<Material>) -> (Scene, Camera) {
    let mut store = BrickStore::new();
    slab(&mut store, WATER, -60, 60, 8);
    if let Some(material) = bank {
        for x in 20..24 {
            for z in -60..60 {
                for y in 0..60 {
                    store.set(VoxelCoord([x, y, z]), Some(material));
                }
            }
        }
    }
    // 1.5 Voxels over the water, looking 8 degrees down: a grazing view, whose mirror is strong.
    let mut camera = Camera::looking_at([0.0, 9.5, 0.0], [10.0, 8.0, 0.0]);
    camera.fov_y = 0.06;
    (Scene::new(&store, None), camera)
}

/// What a bank of `bank` changes in the mean green of the water's picture (with it, less without): in the
/// Reference, in Primary at the ceiling (the traced mirror) and in Primary at the floor (the sky alone),
/// under `sun`. Primary has the game's GI (the radiance cache), not the flat ambient the tests start with,
/// so a mirror's lit hit is read from the cache as it is in the game.
fn what_the_bank_changes(bank: Material, sun: Sun) -> (f64, f64, f64) {
    let measure = |bank: Option<Material>| -> (f64, f64, f64) {
        let (scene, camera) = mirrored_bank(bank);
        let mut image = offscreen(&scene, 32);
        image.set_flat_ambient(false);
        image.set_sun(sun);
        image.reset_accumulation();
        for _ in 0..64 {
            image.reference_sample(&camera);
        }
        let reference = channel_mean(&image.read_accumulation(), 1);
        image.set_stages(Stages::NONE);
        let mut primary = |tier: WaterTier| -> f64 {
            image.set_water_tier(tier);
            // The radiance cache warms up over a few frames.
            for _ in 0..40 {
                image.render(&camera);
            }
            let ((_, _, light), _) = image.read_hdr_and_bloom();
            light.iter().map(|p| f64::from(p[1])).sum::<f64>() / light.len() as f64
        };
        (
            reference,
            primary(WaterTier::CEILING),
            primary(WaterTier::FLOOR),
        )
    };
    let (with, without) = (measure(Some(bank)), measure(None));
    (with.0 - without.0, with.1 - without.1, with.2 - without.2)
}

#[test]
fn the_traced_mirror_shows_a_lamp_bank_in_primary_as_in_the_reference_and_the_floor_shows_the_sky()
{
    // The bank is a lamp (the real table's emission) and the sun is down: the light the mirror shows is the
    // bank's own, which the mirror's hit must add with the Material's emission (`traced_mirror` returning
    // black would change the picture by the sky's amount only). Primary's traced mirror must change the
    // picture as the Reference's does, and its floor tier, which has no ray, by no more than the lamp's
    // bounce light on the water's body.
    let (reference, ceiling, floor) =
        what_the_bank_changes(LAMP, Sun::from_angles(-1.2, -0.3, 0.1));
    eprintln!(
        "a lamp bank changes the water's mirror (mean green): the Reference {reference:.4}, Primary at the \
         ceiling {ceiling:.4}, at the floor {floor:.4}"
    );
    assert!(
        reference.abs() > 0.1,
        "the bank is not in the Reference's mirror: {reference}"
    );
    assert!(
        (ceiling - reference).abs() < 0.25 * reference.abs(),
        "Primary's traced mirror changes the picture by {ceiling} with the bank, the Reference's by {reference}"
    );
    assert!(
        (floor - reference).abs() > 0.5 * reference.abs(),
        "the floor's sky mirror shows the bank: {floor} against {reference}"
    );
}

#[test]
fn the_traced_mirror_lights_a_sunlit_bank_from_the_cache_as_the_reference_does() {
    // A snow bank in the sun: what the mirror shows of it is its colour times the light on it (the sun's and
    // the sky's, from the radiance cache in Primary, from the path in the Reference). The picture changes
    // with the bank as the Reference's does, to the cache's and the estimators' differences. Snow, so that
    // the change is large: with the deep water of #487 a rock bank changes the picture too little to
    // measure.
    let (reference, ceiling, floor) = what_the_bank_changes(SNOW, Sun::from_angles(-1.2, 0.5, 0.1));
    eprintln!(
        "a sunlit snow bank changes the water's mirror (mean green): the Reference {reference:.4}, Primary at \
         the ceiling {ceiling:.4}, at the floor {floor:.4}"
    );
    assert!(
        reference.abs() > 0.02,
        "the bank is not in the Reference's mirror: {reference}"
    );
    assert!(
        (ceiling - reference).abs() < (floor - reference).abs(),
        "the traced mirror is no nearer the Reference than the sky's: {ceiling} {floor} vs {reference}"
    );
    assert!(
        (ceiling - reference).abs() < 0.3 * reference.abs(),
        "Primary's traced mirror changes the picture by {ceiling}, the Reference's by {reference}"
    );
}

/// A near-range sea on a staircase: water fills columns whose top steps up one Voxel every 8
/// Voxels in x and then down again, all within one Voxel of sea level, with the Planet's up the +y
/// axis, seen from 3 Voxels above at a grazing angle. Both the mirror and the sun's shadow ray from
/// a tread can meet the staircase's own steps; the smooth sea's look must not draw them as dark
/// lines (#386).
#[test]
fn a_near_range_sea_staircase_has_no_dark_mirror_or_sun_stripes() {
    const R: i32 = 100_000;
    const STEP: i32 = 8;
    let mut store = BrickStore::new();
    for x in -32i32..257 {
        let top = R + x.div_euclid(STEP).rem_euclid(2);
        for z in -64..64 {
            for y in (top - 8)..=top {
                store.set(VoxelCoord([x, y, z]), Some(WATER));
            }
        }
    }
    let scene = Scene::new(&store, None);
    let (w, h) = (128u32, 72u32);
    let mut gpu = Offscreen::with_materials(Resolution::native(w, h), &scene, &table()).unwrap();
    gpu.use_legacy_light();
    // The water's body normal is the still plane's, which the normals pass writes.
    gpu.set_stages(Stages {
        smooth_normals: true,
        ..Stages::NONE
    });
    gpu.set_ground_level(f64::from(R));
    gpu.set_water_tier(WaterTier::CEILING);
    gpu.set_water_wind(Some([0.0, 0.0, 0.0]));
    gpu.set_water_time(0.0);
    gpu.set_sun(Sun::from_angles(0.5, 0.9, 0.1));
    let mut camera = Camera::looking_at(
        [-20.0, f64::from(R) + 4.0, 0.0],
        [60.0, f64::from(R) + 1.0, 0.0],
    );
    camera.fov_y = 0.04;
    let image = gpu.render(&camera);
    let luma = |x: u32, y: u32| {
        let i = ((y * w + x) * 4) as usize;
        (3.0 * f64::from(image.rgba[i])
            + 6.0 * f64::from(image.rgba[i + 1])
            + f64::from(image.rgba[i + 2]))
            / 10.0
    };
    let mut worst = 0.0f64;
    let mut worst_at = (0, 0);
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let here = luma(x, y);
            let around = 0.25 * (luma(x - 1, y) + luma(x + 1, y) + luma(x, y - 1) + luma(x, y + 1));
            let dip = around - here;
            if dip > worst {
                worst = dip;
                worst_at = (x, y);
            }
        }
    }
    assert!(
        worst < 1.0,
        "a dark stair pixel at {worst_at:?} is {worst:.2} levels below its neighbours"
    );
}

/// The Reference's view of a pond 8 Voxels deep, looking along `towards` at the middle of its
/// surface, with a patch of `plant` `height` Voxels tall on the bed under the view.
fn pond_with_a_patch(plant: Material, height: i32, towards: [f64; 3]) -> [f64; 3] {
    let mut store = pond_store(8, 6);
    for x in 16..48 {
        for z in 16..48 {
            for y in 0..height {
                store.set(VoxelCoord([x, y, z]), Some(plant));
            }
        }
    }
    let scene = Scene::new(&store, None);
    let mut image = offscreen(&scene, 16);
    image.set_sun(Sun::from_angles(0.5, 0.9, 0.1));
    let camera = camera_along([32.0, 8.0, 32.0], towards, 20.0, 0.02);
    for _ in 0..64 {
        image.reference_sample(&camera);
    }
    let accumulation = image.read_accumulation();
    [0, 1, 2].map(|c| channel_mean(&accumulation, c))
}

#[test]
fn a_sea_plant_is_seen_under_water_and_the_surface_over_it_is_unbroken() {
    let apart =
        |a: [f64; 3], b: [f64; 3]| (0..3).map(|c| (a[c] - b[c]).abs()).fold(0.0f64, f64::max);
    // Straight down, and at a graze, where the surface is more of a mirror.
    for towards in [[0.04, -1.0, 0.03], [0.96, -0.28, 0.0]] {
        let open = pond_with_a_patch(SEAGRASS, 0, towards);
        let under = pond_with_a_patch(SEAGRASS, 6, towards);
        let at_the_surface = pond_with_a_patch(SEAGRASS, 8, towards);
        let rock = pond_with_a_patch(ROCK, 8, towards);
        eprintln!(
            "{towards:?}: open {open:?}, under {under:?}, top {at_the_surface:?}, rock {rock:?}"
        );
        assert!(
            apart(under, open) > 0.01,
            "the Plant does not show under water"
        );
        // A Plant that reaches the surface looks as one just under it does: water's surface is over
        // both. Rock that reaches it is no water.
        assert!(
            apart(at_the_surface, under) < 0.25 * apart(rock, under),
            "the surface is broken"
        );
    }
}

#[test]
fn a_sea_plant_that_reaches_the_surface_has_no_foam_round_it() {
    // The view of the foam's test along a bank, which is of rock or of seagrass to the surface.
    let shore = |bank: Material, height: i32| -> f64 {
        let mut store = BrickStore::new();
        slab(&mut store, WATER, -40, 40, 8);
        for x in 24..40 {
            for z in -40..40 {
                for y in 0..height {
                    store.set(VoxelCoord([x, y, z]), Some(bank));
                }
            }
        }
        let scene = Scene::new(&store, None);
        let size = 64;
        let mut image = offscreen(&scene, size);
        let mut camera = Camera::looking_at([24.0, 20.0, 20.001], [24.0, 8.0, 20.0]);
        camera.fov_y = 70f64.to_radians();
        for _ in 0..16 {
            image.reference_sample(&camera);
        }
        let accumulation = image.read_accumulation();
        // The half of the middle row that is over the open water.
        let size = size as usize;
        (0..size / 2 - 1)
            .map(|x| whiteness(&accumulation, size / 2 * size + x))
            .fold(0.0f64, f64::max)
    };
    let (rock, plant) = (shore(ROCK, 12), shore(SEAGRASS, 8));
    eprintln!("whiteness: beside rock {rock:.3}, beside seagrass {plant:.3}");
    assert!(rock > 0.5, "no foam along the rock: {rock}");
    assert!(plant < 0.4, "foam round a sea Plant: {plant}");
}

/// A sea one to three Voxels deep over a bed is not the shore: only a neighbouring column that is
/// dry is. The bed here is the water's twin, so that only foam can make the picture white (#521).
#[test]
fn shallow_water_over_a_bed_has_no_foam() {
    let mut store = BrickStore::new();
    slab(&mut store, WATER, -40, 40, 1);
    for x in -40..40 {
        for z in -40..40 {
            for y in -6..0 {
                store.set(VoxelCoord([x, y, z]), Some(POND));
            }
        }
    }
    let scene = Scene::new(&store, None);
    let size = 64;
    let mut image = offscreen(&scene, size);
    let mut camera = Camera::looking_at([0.0, 13.0, 0.001], [0.0, 1.0, 0.0]);
    camera.fov_y = 70f64.to_radians();
    for _ in 0..16 {
        image.reference_sample(&camera);
    }
    let pixels = image.read_accumulation();
    let size = size as usize;
    let mut all: Vec<f64> = (0..size * size).map(|i| whiteness(&pixels, i)).collect();
    all.sort_by(f64::total_cmp);
    let (median, most) = (all[all.len() / 2], all[all.len() - 1]);
    let white = all.iter().filter(|&&w| w > 0.5).count() as f64 / all.len() as f64;
    eprintln!(
        "whiteness in open shallow water: median {median:.3}, most {most:.3}, white share {white:.3}"
    );
    assert!(median < 0.4, "foam in open shallow water: {median}");
}

/// The sea's staircase over a bright bed: a grazing ray that leaves a tread comes out over a lower
/// step before it reaches the bed, and the bed must still be seen there. Without that, the near
/// sea is striped, bed and deep water by turns (#521).
#[test]
fn a_near_sea_staircase_shows_its_bed_without_stripes() {
    const R: i32 = 100_000;
    const STEP: i32 = 8;
    let mut store = BrickStore::new();
    for x in -32i32..257 {
        let top = R + x.div_euclid(STEP).rem_euclid(2);
        for z in -64..64 {
            for y in (R - 8)..=top {
                let material = if y > R - 3 { WATER } else { SNOW };
                store.set(VoxelCoord([x, y, z]), Some(material));
            }
        }
    }
    let scene = Scene::new(&store, None);
    let (w, h) = (128u32, 72u32);
    let mut gpu = Offscreen::with_materials(Resolution::native(w, h), &scene, &table()).unwrap();
    gpu.use_legacy_light();
    gpu.set_stages(Stages {
        smooth_normals: true,
        ..Stages::NONE
    });
    gpu.set_ground_level(f64::from(R));
    gpu.set_water_tier(WaterTier::CEILING);
    gpu.set_water_wind(Some([0.0, 0.0, 0.0]));
    gpu.set_water_time(0.0);
    gpu.set_sun(Sun::from_angles(0.5, 0.9, 0.1));
    let mut camera =
        Camera::looking_at([-20.0, f64::from(R) + 20.0, 0.0], [60.0, f64::from(R), 0.0]);
    camera.fov_y = 0.1;
    let image = gpu.render(&camera);
    // The mean luma of each row, which is one distance along the staircase.
    let rows: Vec<f64> = (0..h)
        .map(|y| {
            (0..w)
                .map(|x| {
                    let i = ((y * w + x) * 4) as usize;
                    (3.0 * f64::from(image.rgba[i])
                        + 6.0 * f64::from(image.rgba[i + 1])
                        + f64::from(image.rgba[i + 2]))
                        / 10.0
                })
                .sum::<f64>()
                / f64::from(w)
        })
        .collect();
    let jump = rows
        .windows(2)
        .map(|r| (r[1] - r[0]).abs())
        .fold(0.0f64, f64::max);
    eprintln!("greatest step between rows: {jump:.2} levels; rows {rows:.0?}");
    assert!(
        jump < 8.0,
        "the near sea is striped: {jump:.2} levels between rows"
    );
}
