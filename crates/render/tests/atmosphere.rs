//! The atmosphere (#53) on a Vulkan device (lavapipe in CI): both views read the same tables; the
//! sky follows the local up and the sun's height, day and night; the Reference samples the
//! sun-free table in proportion to its brightness and weighs that against its bounce rays, and the
//! weights add up (a twin with the double-counting fault shows the test can fail); the tables
//! agree with their CPU twins.

mod common;

use brick_store::{BrickCoord, BrickStore, Material, VoxelCoord};
use common::{PRIMARY, check_golden};
use materials::MaterialTable;
use planet_gen::generate_region;
use render::atmosphere::{AERIAL_SIZE, Atmosphere, DAWN_HAZE, SKY_VIEW_SIZE, TableId};
use render::sun::DEFAULT_ANGULAR_RADIUS;
use render::{Camera, Fault, Look, Offscreen, ReferenceOptions, Scene, SkyEstimator, Stages, Sun};

const STONE: Material = Material(1);

/// A small floor, so a ray that goes up never meets anything.
fn floor() -> Scene {
    let mut store = BrickStore::new();
    for x in -16..16 {
        for z in -16..16 {
            store.set(VoxelCoord([x, -1, z]), Some(STONE));
        }
    }
    Scene::new(&store, None)
}

/// The linear light of the middle column of a view that looks up at 45 degrees with a field of
/// view of 90, so that its rows run from the horizon (the bottom) to the zenith (the top): the
/// elevation of each of `rows` rows and its colour, from the horizon up.
fn sky_column(
    gpu: &mut Offscreen,
    look: Look,
    azimuth: f32,
    elevation: f32,
    rows: usize,
) -> Vec<(f64, [f32; 3])> {
    gpu.set_look(look);
    gpu.set_sun(Sun::from_angles(azimuth, elevation, DEFAULT_ANGULAR_RADIUS));
    let mut camera = Camera::looking_at([0.5, 40.0, 0.5], [100.0, 40.0 + 100.0, 0.5]);
    camera.fov_y = 90f64.to_radians();
    gpu.render(&camera);
    let ((width, height, hdr), _) = gpu.read_hdr_and_bloom();
    (0..rows)
        .rev()
        .map(|row| {
            let ndc = ((row as f64 + 0.5) / f64::from(height)) * 2.0 - 1.0;
            let elevation = 45.0 + (-ndc).atan().to_degrees();
            (elevation, hdr[row * width as usize + width as usize / 2])
        })
        .collect()
}

fn sky_gpu(rows: u32) -> Offscreen {
    let mut gpu = Offscreen::new(8, rows, &floor()).unwrap();
    gpu.set_stages(Stages::NONE);
    gpu
}

fn luminance(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

#[test]
fn the_sky_is_blue_overhead_and_warm_and_pale_at_the_horizon_by_day() {
    let mut gpu = sky_gpu(16);
    let column = sky_column(
        &mut gpu,
        Look::PHYSICAL,
        270f32.to_radians(),
        40f32.to_radians(),
        16,
    );
    let (_, low) = column[0];
    let (_, top) = column[15];
    assert!(top[2] > top[0] * 1.3, "blue overhead: {top:?}");
    assert!(
        low[0] > top[0] * 2.0 && low[1] > top[1],
        "brighter at the horizon: {low:?} {top:?}"
    );
}

#[test]
fn the_sky_follows_the_local_up_not_world_y() {
    // The same view of the sky from the top of a Planet (up +y) and from its side (up +x, the
    // camera carried 6.4 million Voxels out along it): the camera's frame and the sun, which
    // follows the local up (`set_local_sun`), make the two images the same, though the sky's
    // gradient runs along y in one and along x in the other.
    const GROUND: f64 = 100_000.0 * 20.0;
    let mut top = Camera::looking_at([0.5, 40.0, 0.5], [100.0, 90.0, 0.5]);
    top.fov_y = 80f64.to_radians();
    let mut side = top;
    side.position = [GROUND + 40.0, 0.0, 0.0];
    side.carry_up([1.0, 0.0, 0.0]);
    let render = |camera: &Camera, ground: f64| {
        let mut gpu = Offscreen::new(48, 32, &floor()).unwrap();
        gpu.set_stages(Stages::NONE);
        gpu.set_ground_level(ground);
        gpu.set_local_sun(1.0, 12f32.to_radians(), DEFAULT_ANGULAR_RADIUS);
        gpu.render(camera);
        gpu.read_hdr_and_bloom().0
    };
    let (w, h, a) = render(&top, 0.0);
    let (_, _, b) = render(&side, GROUND);
    let mut worst = 0.0f32;
    let mut sky_pixels = 0;
    for i in 0..(w * h) as usize {
        // Only pixels of the sky: the floor is where the Planet's surface was put, and the side
        // view has none.
        if luminance(a[i]) > 0.0 && luminance(b[i]) > 0.0 {
            sky_pixels += 1;
            worst =
                worst.max((luminance(a[i]) - luminance(b[i])).abs() / luminance(a[i]).max(0.02));
        }
    }
    assert!(sky_pixels > 1000);
    assert!(
        worst < 0.03,
        "the side's sky differs from the top's by {worst}"
    );
    // And that the world's y is not what the sky is a gradient of: in the side view the sky at the
    // top of the image is the zenith's colour, and it is bluer than at the horizon.
    let (top_px, bottom_px) = (
        b[(w * 2 + w / 2) as usize],
        b[(w * (h / 2) + w / 2) as usize],
    );
    assert!(
        top_px[2] / top_px[0] > bottom_px[2] / bottom_px[0],
        "{top_px:?} {bottom_px:?}"
    );
}

/// A table's texels that stand out from the two beside them in their row by more than `limit` of
/// their own light (a second difference), and the greatest such share: what a step between two
/// columns of a sky shows as.
fn column_steps(table: &[[f32; 3]], width: usize, limit: f32) -> (usize, f32) {
    let (mut over, mut greatest) = (0, 0.0f32);
    for row in table.chunks(width) {
        for three in row.windows(3) {
            let [a, b, c] = [three[0], three[1], three[2]].map(luminance);
            // Not the near black, where the night's last bit of light is all noise of the format.
            if b > 2e-3 {
                let step = (a - 2.0 * b + c).abs() / b;
                over += usize::from(step > limit);
                greatest = greatest.max(step);
            }
        }
    }
    (over, greatest)
}

/// Twilight's sky has no bands (#486): the Planet's shadow lies across the air there, and a march
/// that lit each of its steps as a whole, or not at all, moved the shadow's edge by a whole step
/// from one column of a table to the next. The march splits the step the edge crosses. Before that
/// 97 texels of the sky at -2 degrees stood out from their neighbours by over 4% (the worst by
/// 29%), and 4.8% of the aerial perspective volume by over 2% (0.7% now).
#[test]
fn neighbouring_columns_of_a_twilight_sky_change_smoothly() {
    let mut gpu = Offscreen::new(64, 36, &floor()).unwrap();
    gpu.set_stages(Stages::NONE);
    gpu.set_look(Look::PHYSICAL);
    // Level and across the sun's azimuth, so that the columns of the aerial volume run along it.
    let camera = Camera::looking_at([0.5, 40.0, 0.5], [0.5, 60.0, -100.0]);
    let (mut aerial_over, mut aerial_texels) = (0, 0);
    for elevation in [-2.0f32, -6.0, -10.0, -15.0] {
        for azimuth in [0.0f32, 90.0] {
            let sun = Sun::from_angles(
                azimuth.to_radians(),
                elevation.to_radians(),
                DEFAULT_ANGULAR_RADIUS,
            );
            gpu.set_sun(sun);
            gpu.render(&camera);
            let sky = gpu.read_atmosphere_table(TableId::SkyView);
            // The rows of the sky: the ones below the horizon repeat one row for a camera on the
            // ground.
            let width = SKY_VIEW_SIZE.0 as usize;
            let (over, greatest) = column_steps(&sky[..49 * width], width, 0.04);
            // At -2 degrees the shadow's own edge is sharp over a few texels near the horizon
            // away from the sun, as it is with a thousand steps.
            assert!(
                over < 40 && greatest < 0.2,
                "sun at {elevation} degrees: {over} texels of the sky step by over 4%, \
                 the worst by {greatest}"
            );
            let aerial = gpu.read_atmosphere_table(TableId::AerialScatter);
            aerial_over += column_steps(&aerial, AERIAL_SIZE as usize, 0.02).0;
            aerial_texels += aerial.len();
        }
    }
    // The volume's rays are some degrees apart, so more of it curves by 2% than the sky's table.
    let share = aerial_over as f64 / aerial_texels as f64;
    assert!(
        share < 0.02,
        "{aerial_over} of {aerial_texels} texels of the aerial volume step by over 2%"
    );
}

#[test]
fn day_follows_the_sun_and_night_is_dark() {
    let mut gpu = sky_gpu(8);
    let mut at = |elevation_degrees: f32| {
        let column = sky_column(
            &mut gpu,
            Look::PHYSICAL,
            270f32.to_radians(),
            elevation_degrees.to_radians(),
            8,
        );
        column
            .iter()
            .map(|(_, c)| luminance(*c))
            .fold(0.0, f32::max)
    };
    let noon = at(60.0);
    let low = at(8.0);
    let dusk = at(-3.0);
    let night = at(-30.0);
    assert!(
        noon > low && low > dusk && dusk > night,
        "{noon} {low} {dusk} {night}"
    );
    // Under 2 % of noon's: the air is the 100 km Planet's, untinted (#486), and still scatters
    // about 1.4 % of noon's light 30 degrees after sunset. It was under 1 % with the old look's
    // tint on it.
    assert!(night < noon * 0.02, "night is dark: {night} against {noon}");
    // The sun's own light is gone with it.
    let air = Atmosphere::PHYSICAL;
    assert!(air.sun_light_on_ground(0.5)[0] > 1.0);
    assert_eq!(air.sun_light_on_ground(-0.3), [0.0; 3]);
}

#[test]
fn the_sunset_is_redder_at_the_horizon_than_the_noon_sky() {
    let mut gpu = sky_gpu(8);
    let ratio = |gpu: &mut Offscreen, look: Look, elevation: f32, azimuth: f32| {
        // The column looks along +x (azimuth 90): the sun at `azimuth`.
        let column = sky_column(gpu, look, azimuth.to_radians(), elevation.to_radians(), 8);
        let (_, c) = column[0];
        c[0] / c[2]
    };
    // The sun is behind the camera, which looks along +x. The air's own reddening: with the air
    // scaled to the Planet (see `Atmosphere::at_radius`, #397) it is the approved sky's.
    let noon = ratio(&mut gpu, Look::PHYSICAL, 60.0, 270.0);
    let sunset = ratio(&mut gpu, Look::PHYSICAL, 4.0, 270.0);
    assert!(sunset > noon * 1.5, "reddening: {sunset} against {noon}");
}

/// The sun-free table's weights and its distribution, from the table itself.
#[test]
fn the_sun_free_table_has_no_sun_and_its_distribution_is_its_brightness() {
    let mut gpu = sky_gpu(8);
    sky_column(
        &mut gpu,
        Look::PHYSICAL,
        270f32.to_radians(),
        8f32.to_radians(),
        8,
    );
    let table = gpu.read_atmosphere_table(TableId::SunFreeSky);
    let cdf = gpu.read_sky_distribution();
    let (w, h) = (64usize, 32usize);
    assert_eq!(table.len(), w * h);
    // A texel's weight is its luminance (and a little more, so that no direction is never chosen).
    let weight = |i: usize| luminance(table[i]).max(0.0) + 1e-7;
    let total: f32 = (0..w * h).map(weight).sum();
    let reported = cdf[h + h * w];
    assert!(
        (reported - total).abs() / total < 1e-3,
        "{reported} against {total}"
    );
    let mut above = 0.0f32;
    for j in 0..h {
        let row: f32 = (0..w).map(|i| weight(j * w + i)).sum();
        above += row;
        assert!(
            (cdf[j] - above / total).abs() < 2e-4,
            "row {j}: {} against {}",
            cdf[j],
            above / total
        );
        let mut run = 0.0f32;
        for i in 0..w {
            run += weight(j * w + i);
            let got = cdf[h + j * w + i];
            assert!(
                (got - run / row).abs() < 2e-4,
                "texel {i},{j}: {got} against {}",
                run / row
            );
        }
        assert_eq!(cdf[h + j * w + w - 1], 1.0, "row {j} ends at 1");
    }
    assert_eq!(cdf[h - 1], 1.0);
    // No sun in it: the brightest texel is within a small factor of the mean. The sun's disc, which
    // the Reference counts by a shadow ray alone, would be thousands of times that.
    let brightest = (0..w * h).map(|i| luminance(table[i])).fold(0.0, f32::max);
    let mean = total / (w * h) as f32;
    assert!(
        brightest < 8.0 * mean,
        "{brightest} against a mean of {mean}"
    );
}

#[test]
fn the_transmittance_table_is_the_cpu_twin() {
    let mut gpu = sky_gpu(8);
    // A clear day's air and a dawn's: the shader's air is the same air as the CPU's.
    for thickening in [1.0, DAWN_HAZE] {
        transmittance_is_the_cpu_twin(&mut gpu, thickening);
    }
}

fn transmittance_is_the_cpu_twin(gpu: &mut Offscreen, thickening: f32) {
    gpu.set_humid_haze(thickening);
    sky_column(
        gpu,
        Look::PHYSICAL,
        270f32.to_radians(),
        8f32.to_radians(),
        8,
    );
    let table = gpu.read_atmosphere_table(TableId::Transmittance);
    let air = Atmosphere::PHYSICAL.with_haze(thickening);
    let (w, h) = (256usize, 64usize);
    let (bottom, top) = (
        f64::from(air.ground_radius),
        f64::from(air.ground_radius + air.top_height),
    );
    let mut compared = 0;
    for (x, y) in [
        (10, 3),
        (100, 5),
        (200, 20),
        (255, 40),
        (60, 63),
        (30, 2),
        (180, 50),
    ] {
        // Bruneton's mapping, as transmittance_params does.
        let (ux, uy) = (x as f64 / (w - 1) as f64, y as f64 / (h - 1) as f64);
        let hh = ((top - bottom) * (top + bottom)).sqrt();
        let rho = hh * uy;
        let r = (rho * rho + bottom * bottom).sqrt();
        let (d_min, d_max) = (top - r, rho + hh);
        let d = d_min + ux * (d_max - d_min);
        let mu = if d > 0.0 {
            ((hh * hh - rho * rho - d * d) / (2.0 * r * d)).clamp(-1.0, 1.0)
        } else {
            1.0
        };
        // The table goes through the ground for a ray that meets it: only compare the rest.
        let s = (1.0 - mu * mu).sqrt();
        if mu < 0.0 && (bottom - r * s) * (bottom + r * s) >= 0.0 {
            continue;
        }
        let want = air.sun_transmittance((r - bottom) as f32, mu as f32);
        let got = table[y * w + x];
        for c in 0..3 {
            assert!(
                (got[c] - want[c]).abs() < 0.02 + 0.03 * want[c],
                "haze {thickening}, texel {x},{y} (r {r:.0}, mu {mu:.3}) channel {c}: {} against {}",
                got[c],
                want[c]
            );
        }
        compared += 1;
    }
    assert!(compared >= 4, "{compared}");
}

/// The exposure reads the sky's light from a CPU twin of the whole model (the low haze's own phase
/// and the multiple scattering too): it is what the GPU's sun-free table holds.
#[test]
fn the_exposures_sky_light_is_the_shaders_sun_free_sky() {
    let mut gpu = sky_gpu(8);
    for (degrees, haze) in [(60.0f32, 1.0), (8.0, 1.0), (8.0, DAWN_HAZE)] {
        gpu.set_humid_haze(haze);
        sky_column(
            &mut gpu,
            Look::PHYSICAL,
            270f32.to_radians(),
            degrees.to_radians(),
            8,
        );
        let table = gpu.read_atmosphere_table(TableId::SunFreeSky);
        // A texel covers an equal solid angle; its row is the sine of its elevation. Level
        // ground's light divided by pi.
        let (w, h) = (64usize, 32usize);
        let shader: f32 = (0..w * h)
            .map(|i| luminance(table[i]) * ((i / w) as f32 + 0.5) / h as f32)
            .sum::<f32>()
            * 2.0
            / (w * h) as f32;
        let cpu = render::camera_exposure::sky_light(degrees.to_radians().sin(), haze);
        println!("sun at {degrees} degrees, haze {haze}: {cpu:.4} (CPU), {shader:.4} (shader)");
        assert!(
            (cpu - shader).abs() < 0.05 * shader,
            "sun at {degrees} degrees, haze {haze}: {cpu} against {shader}"
        );
    }
}

/// Seen from high up, a ray drops through all of the low haze inside one or two slices of the
/// aerial perspective volume: the march takes more steps there (#792), so that what the air lets
/// through from the ground is still the CPU's and far ground has no rings.
#[test]
fn the_ground_seen_from_high_up_is_dimmed_as_the_cpu_twin_says() {
    let mut gpu = Offscreen::new(64, 36, &floor()).unwrap();
    gpu.set_stages(Stages::NONE);
    gpu.set_look(Look::PHYSICAL);
    gpu.set_sun(Sun::from_angles(
        270f32.to_radians(),
        60f32.to_radians(),
        DEFAULT_ANGULAR_RADIUS,
    ));
    let air = Atmosphere::PHYSICAL;
    let size = AERIAL_SIZE as usize;
    let mut worst = 0.0f32;
    for metres in [5_000.0f64, 10_000.0, 20_000.0, 30_000.0] {
        // The floor's scene: sea level is at y = 0, in Voxels of 5 cm.
        let height = metres * 20.0;
        // Straight down, a little off so that "up" is still up in the image.
        let camera = Camera::looking_at([0.5, height, 0.5], [1.5, height - 1000.0, 0.5]);
        gpu.render(&camera);
        let table = gpu.read_atmosphere_table(TableId::AerialTransmittance);
        // The farthest slice, in the middle of the image: the whole way to the ground.
        let got = table[(size - 1) * size * size + (size / 2) * size + size / 2];
        let to_top = air.sun_transmittance(metres as f32, 1.0);
        let from_ground = air.sun_transmittance(0.0, 1.0);
        for c in 0..3 {
            let want = from_ground[c] / to_top[c];
            let off = (got[c] - want).abs();
            println!(
                "from {metres} m, channel {c}: {:.4} against {want:.4}",
                got[c]
            );
            worst = worst.max(off);
        }
    }
    assert!(worst < 0.002, "{worst}");
}

// ---- Goldens: the sky from the side of the Planet, a sunset from the ground, the rim from orbit.

const WIDTH: u32 = 256;
const HEIGHT: u32 = 144;
/// The Planet's sea level, 100 km home Planet, in Voxels.
const GROUND: f64 = 100_000.0 * 20.0;

/// The view of `camera` as the game draws a still view: the display transform's stages on.
fn shown(gpu: &mut Offscreen, camera: &Camera) -> render::Image {
    gpu.render(camera)
}

/// A patch of floor at the side of the Planet, where "up" is +x: its top face at x = [`GROUND`].
fn side_floor() -> Scene {
    let mut store = BrickStore::new();
    let g = GROUND as i32;
    for x in g - 3..g {
        for y in -96..96 {
            for z in -96..96 {
                store.set(VoxelCoord([x, y, z]), Some(STONE));
            }
        }
    }
    Scene::new(&store, None)
}

#[test]
fn the_sky_from_the_side_of_the_planet_is_a_gradient_along_its_local_up() {
    // The camera is carried to the side of the Planet, where up is +x and world y is a direction
    // along the ground: the sky is still brightest at the horizon and bluest overhead, and the
    // sun is as high above the ground as it is from the top.
    let mut camera = Camera::looking_at([0.5, 40.0, 0.5], [60.0, 52.0, -40.0]);
    camera.position = [GROUND + 40.0, 0.0, 0.0];
    camera.carry_up([1.0, 0.0, 0.0]);
    let mut gpu = Offscreen::new(WIDTH, HEIGHT, &side_floor()).unwrap();
    gpu.set_specular_tier(render::SpecularTier::FLOOR);
    gpu.set_ground_level(GROUND);
    gpu.set_local_sun(1.2, 14f32.to_radians(), DEFAULT_ANGULAR_RADIUS);
    check_golden(
        "atmosphere_side_256x144.png",
        &shown(&mut gpu, &camera),
        &PRIMARY,
    );
}

/// A patch of the test Planet near the +y pole (the same as `golden.rs`'s).
fn planet_patch() -> Scene {
    let store = generate_region(
        0xB4A7_A9AC,
        BrickCoord([-55, 170, -45]),
        BrickCoord([55, 196, 32]),
    );
    Scene::new(&store, None)
}

#[test]
fn a_sunset_from_the_ground_reddens_the_sky_towards_the_sun() {
    let camera = Camera::looking_at([0.0, 1548.0, 250.0], [0.0, 1538.0, -300.0]);
    let mut gpu = Offscreen::new(WIDTH, HEIGHT, &planet_patch()).unwrap();
    gpu.set_specular_tier(render::SpecularTier::FLOOR);
    // The ground there is at y = 1535 Voxels.
    gpu.set_ground_level(1535.0);
    // The sun 2 degrees above the horizon, a quarter turn to the right of the view, a little ahead.
    gpu.set_sun(Sun::from_angles(
        -0.45,
        2.0f32.to_radians(),
        DEFAULT_ANGULAR_RADIUS,
    ));
    let image = shown(&mut gpu, &camera);
    // The sky near the sun is redder than the sky away from it.
    let at = |x: u32, y: u32| {
        let i = ((y * image.width + x) * 4) as usize;
        [image.rgba[i], image.rgba[i + 1], image.rgba[i + 2]].map(f32::from)
    };
    let (near, far) = (at(WIDTH - 24, 20), at(24, 20));
    assert!(
        near[0] / near[2].max(1.0) > far[0] / far[2].max(1.0),
        "{near:?} against {far:?}"
    );
    check_golden("atmosphere_sunset_256x144.png", &image, &PRIMARY);
}

#[test]
fn from_orbit_the_atmosphere_is_a_bright_rim_round_the_planet() {
    // 1.8 Planet radii from the centre, above the lit side, looking down at the limb (the edge of
    // the Planet, 34 degrees from straight down). The scene has no ground in it: what is drawn is
    // the air alone, the sky's light along rays that miss every brick, so a ray that grazes the
    // Planet passes through the most air and is brightest, and a ray that misses the air is black.
    let mut camera = Camera::looking_at([0.0, 0.0, 0.0], [-1.0, 0.0, 0.0]);
    camera.position = [1.8 * GROUND, 0.0, 0.0];
    camera.carry_up([1.0, 0.0, 0.0]);
    camera.pitch = -(90.0f64 - 33.7).to_radians();
    camera.fov_y = 38f64.to_radians();
    let mut gpu = Offscreen::new(WIDTH, HEIGHT, &Scene::default()).unwrap();
    gpu.set_ground_level(GROUND);
    gpu.set_sun(Sun::from_angles(1.0, 0.4, DEFAULT_ANGULAR_RADIUS));
    gpu.set_specular_tier(render::SpecularTier::FLOOR);
    let image = shown(&mut gpu, &camera);
    // The air's glow: some of the image is lit, and some (above the limb, in space) is black.
    let lit = |x: u32, y: u32| {
        let i = ((y * image.width + x) * 4) as usize;
        u32::from(image.rgba[i]) + u32::from(image.rgba[i + 1]) + u32::from(image.rgba[i + 2])
    };
    assert!(
        lit(WIDTH / 2, HEIGHT - 8) > 0,
        "the Planet's side is lit by the air"
    );
    assert_eq!(lit(WIDTH / 2, 4), 0, "space above the air is black");
    check_golden("atmosphere_orbit_256x144.png", &image, &PRIMARY);
}

// ---- The Reference's estimator for the sky.

/// A grey floor with a pillar, flat colours, in the dusk: the sun gives nothing (it is below the
/// horizon), so what a pixel gets is the sky's light, from bounce rays, the sky's own samples, or
/// both.
fn mean_of_the_reference(options: ReferenceOptions, samples: u32) -> [f64; 3] {
    let mut store = BrickStore::new();
    for x in -64..64 {
        for z in -64..64 {
            for y in -4..0 {
                store.set(VoxelCoord([x, y, z]), Some(STONE));
            }
        }
    }
    for x in 6..12 {
        for z in -3..3 {
            for y in 0..24 {
                store.set(VoxelCoord([x, y, z]), Some(STONE));
            }
        }
    }
    let scene = Scene::new(&store, None);
    let mut gpu = Offscreen::new(16, 16, &scene).unwrap();
    gpu.set_stages(Stages::NONE);
    gpu.set_look(Look::PHYSICAL);
    // Twilight: the sky is bright, the sun is not (below the horizon the air lets none of it through).
    gpu.set_sun(Sun::from_angles(
        1.0,
        -2.0f32.to_radians(),
        DEFAULT_ANGULAR_RADIUS,
    ));
    gpu.set_reference_options(options);
    let camera = Camera::looking_at([-4.0, 14.0, 0.0], [4.0, 0.0, 0.0]);
    gpu.render_reference(&camera, samples);
    let accumulation = gpu.read_accumulation();
    let n = accumulation.len() / 3;
    let mut sum = [0.0f64; 3];
    for pixel in accumulation.chunks(3) {
        for c in 0..3 {
            sum[c] += f64::from(pixel[c]);
        }
    }
    sum.map(|v| v / n as f64)
}

fn opts(sky: SkyEstimator, fault: Fault) -> ReferenceOptions {
    ReferenceOptions {
        flat_colours: true,
        sky,
        fault,
        ..ReferenceOptions::default()
    }
}

#[test]
fn the_sky_samples_and_the_bounce_rays_weigh_to_the_same_light_as_either_alone() {
    const SAMPLES: u32 = 192;
    let both = mean_of_the_reference(opts(SkyEstimator::Both, Fault::None), SAMPLES);
    let bounce = mean_of_the_reference(opts(SkyEstimator::BounceOnly, Fault::None), SAMPLES);
    let samples = mean_of_the_reference(opts(SkyEstimator::SkySamplesOnly, Fault::None), SAMPLES);
    let lum = |c: [f64; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    assert!(lum(both) > 0.02, "there is light to count: {both:?}");
    for (name, other) in [
        ("bounce rays only", bounce),
        ("the sky's samples only", samples),
    ] {
        let d = (lum(both) - lum(other)).abs() / lum(both);
        assert!(
            d < 0.03,
            "{name}: {} against {} (both) differ by {d}",
            lum(other),
            lum(both)
        );
    }
}

#[test]
fn counting_the_sky_in_full_twice_is_caught_by_that_test() {
    const SAMPLES: u32 = 192;
    let honest = mean_of_the_reference(opts(SkyEstimator::Both, Fault::None), SAMPLES);
    let doubled = mean_of_the_reference(opts(SkyEstimator::Both, Fault::SkyDoubleCount), SAMPLES);
    let lum = |c: [f64; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    let d = (lum(doubled) - lum(honest)) / lum(honest);
    assert!(
        d > 0.25,
        "the weights add up to 2 and the light is {d} over"
    );
}

// ---- Aerial perspective: the air between the camera and a surface, in both views.

const WALL_ROWS: u32 = 32;
const WALL_COLUMNS: u32 = 8;

/// A wall `distance` Voxels in front of the camera (at -z), stone on the left and grassy soil on the
/// right, filling the lower half of a view of 0.3 degrees: the camera is 2 m up, so the wall's top
/// edge is at the horizon.
fn wall_at(distance: i32) -> Scene {
    let soil = Material(MaterialTable::built_in().by_name("grassy soil").unwrap().id);
    let reach = (f64::from(distance) * 0.15f64.to_radians().tan() * 1.4) as i32 + 4;
    let mut store = BrickStore::new();
    for x in -reach..reach {
        for y in 40 - reach..40 {
            for z in -distance..-distance + 2 {
                store.set(
                    VoxelCoord([x, y, z]),
                    Some(if x < 0 { STONE } else { soil }),
                );
            }
        }
    }
    Scene::new(&store, None)
}

/// The wall's left half's luminance and how different the two halves look (the difference of their
/// luminances), in the view of Primary and of the Reference. Whatever the air adds is the same on
/// both halves, so what is left of the difference is what the air lets through.
fn the_wall(distance: i32, air: Option<render::atmosphere::Atmosphere>) -> [(f32, f32); 2] {
    let mut gpu = Offscreen::new(WALL_COLUMNS, WALL_ROWS, &wall_at(distance)).unwrap();
    gpu.set_look(render::Look {
        atmosphere: air,
        ..render::Look::PHYSICAL
    });
    gpu.set_stages(Stages::NONE);
    gpu.set_sun(Sun::from_angles(0.0, 0.35, DEFAULT_ANGULAR_RADIUS));
    // On the line between the two halves, so that the columns at either side of the middle see one each.
    let mut camera = Camera::looking_at([0.0, 40.0, 0.5], [0.0, 40.0, -1000.0]);
    camera.fov_y = 0.3f64.to_radians();
    let row = WALL_ROWS - 3;
    let at = |column: u32| (row * WALL_COLUMNS + column) as usize;
    gpu.render(&camera);
    let ((_, _, hdr), _) = gpu.read_hdr_and_bloom();
    let (left, right) = (luminance(hdr[at(1)]), luminance(hdr[at(6)]));
    let primary = (left, (left - right).abs());
    gpu.render_reference(&camera, 128);
    let accumulation = gpu.read_accumulation();
    let lum = |column: u32| {
        luminance(
            accumulation[at(column) * 3..at(column) * 3 + 3]
                .try_into()
                .unwrap(),
        )
    };
    [primary, (lum(1), (lum(1) - lum(6)).abs())]
}

#[test]
fn the_air_takes_the_contrast_of_a_distant_wall_and_leaves_the_same_light_in_both_views() {
    // 20 m, 400 m and 6 km. A wall's contrast also falls with its distance in pixels (a pixel is
    // 20 Voxels across at 6 km), so the game's clear air is held to what it adds to that: its
    // contrast against the same wall's with no air, against that at 20 m. It must let through what
    // its own extinction says.
    let air = render::atmosphere::Atmosphere::PHYSICAL;
    let per_metre: f32 = (0..3)
        .map(|c| {
            [0.2126, 0.7152, 0.0722][c]
                * (air.rayleigh[c]
                    + air.mie_scattering[c]
                    + air.mie_absorption[c]
                    + air.low_haze_scattering[c]
                    + air.low_haze_absorption[c])
        })
        .sum();
    let [with, without] =
        [Some(air), None].map(|air| [400, 8_000, 120_000].map(|d| the_wall(d, air)));
    for (view, name) in [(0, "Primary"), (1, "the Reference")] {
        for (i, metres) in [(1, 400.0f32), (2, 6_000.0)] {
            let kept = |i: usize| with[i][view].1 / without[i][view].1;
            let (through, expected) = (kept(i) / kept(0), (-per_metre * metres).exp());
            println!(
                "{name}: clear air lets {through:.4} through {metres} m, {expected:.4} expected"
            );
            assert!(
                (through - expected).abs() < 0.04,
                "{name}: clear air lets {through} through {metres} m, its extinction {expected}"
            );
        }
    }
    // In air thick enough to take a wall 6 km off altogether: a layer along the ground, low enough
    // to leave the sun on the wall.
    let mut thick = air;
    thick.mie_height = 100.0;
    thick.mie_scattering = [1.0e-3; 3];
    thick.mie_absorption = [1.0e-3; 3];
    let walls = [400, 8_000, 120_000].map(|d| the_wall(d, Some(thick)));
    for (view, name) in [(0, "Primary"), (1, "the Reference")] {
        let [near, middle, far] = walls.map(|w| w[view].1);
        println!("{name}: contrast {near:.4} at 20 m, {middle:.4} at 400 m, {far:.6} at 6 km");
        assert!(
            near > 0.05,
            "{name}: a wall 20 m away shows what it is made of: {near}"
        );
        assert!(
            middle < 0.6 * near && far < 0.01 * near,
            "{name}: the air takes it: {near} {middle} {far}"
        );
    }
    // With the wall's own light gone, the light that is left is the air's, and it is the same air in
    // both views (the two views light a wall differently, which is what the contrast of the near wall
    // shows, but not what the air adds).
    let (primary, reference) = (walls[2][0].0, walls[2][1].0);
    assert!(
        (primary - reference).abs() < 0.02 * primary,
        "{primary} (Primary) against {reference} (the Reference)"
    );
}

// ---- Haze on the bounce rays (ADR 0005's bias ledger): leaving it off is worth under 1 %.

/// The linear light of the Reference view of `camera` over the test Planet's patch, 64 samples a
/// pixel, with `bounce_haze` on or off.
fn reference_light(camera: &Camera, sun: Sun, bounce_haze: bool) -> Vec<f32> {
    let mut gpu = Offscreen::new(96, 54, &planet_patch()).unwrap();
    gpu.set_stages(Stages::NONE);
    gpu.set_ground_level(1535.0);
    gpu.set_sun(sun);
    gpu.set_reference_options(ReferenceOptions {
        bounce_haze,
        ..ReferenceOptions::default()
    });
    gpu.render_reference(camera, 64);
    gpu.read_accumulation()
}

/// How much of a pixel's light the air along its bounce rays is worth, by the view: the mean of
/// |with - without| / without over the pixels, the 99th percentile of the same, and the whole
/// image's share.
fn haze_on_bounce_rays(camera: &Camera, sun: Sun) -> (f64, f64, f64) {
    let without = reference_light(camera, sun, false);
    let with = reference_light(camera, sun, true);
    let (mut sum, mut total, mut moved) = (0.0, 0.0, 0.0);
    let mut each = Vec::new();
    for (a, b) in without.chunks(3).zip(with.chunks(3)) {
        let (a, b) = (f64::from(a[0] + a[1] + a[2]), f64::from(b[0] + b[1] + b[2]));
        total += a;
        moved += (b - a).abs();
        if a > 1e-3 {
            each.push((b - a).abs() / a);
            sum += (b - a).abs() / a;
        }
    }
    each.sort_by(f64::total_cmp);
    (
        sum / each.len() as f64,
        each[each.len() * 99 / 100],
        moved / total,
    )
}

#[test]
fn leaving_haze_off_the_bounce_rays_is_worth_under_one_percent_of_a_pixels_light() {
    let views = [
        // The golden's views: low over the ground looking at the horizon, and close to the
        // terraced hillside with the sun low to the side.
        (
            Camera::looking_at([0.0, 1548.0, 250.0], [0.0, 1535.0, -300.0]),
            Sun::from_angles(0.9, 0.14, DEFAULT_ANGULAR_RADIUS),
        ),
        (
            Camera::looking_at([0.0, 1535.0, 120.0], [0.0, 1508.0, 20.0]),
            Sun::from_angles(0.9, 0.25, 0.04),
        ),
        (
            Camera::looking_at([0.0, 1620.0, 300.0], [0.0, 1500.0, -300.0]),
            Sun::from_angles(2.0, 0.14, DEFAULT_ANGULAR_RADIUS),
        ),
        // Midday (a sun 60 degrees up) and dusk (just under the horizon).
        (
            Camera::looking_at([0.0, 1548.0, 250.0], [0.0, 1535.0, -300.0]),
            Sun::from_angles(0.9, 60f32.to_radians(), DEFAULT_ANGULAR_RADIUS),
        ),
        (
            Camera::looking_at([0.0, 1620.0, 300.0], [0.0, 1500.0, -300.0]),
            Sun::from_angles(2.0, -4f32.to_radians(), DEFAULT_ANGULAR_RADIUS),
        ),
    ];
    for (camera, sun) in views {
        let (mean, p99, whole) = haze_on_bounce_rays(&camera, sun);
        println!(
            "haze on bounce rays: pixel mean {mean:.5}, 99th percentile {p99:.5}, whole image {whole:.5}"
        );
        assert!(mean < 0.01, "the mean pixel moves by {mean}");
        assert!(p99 < 0.01, "the 99th percentile pixel moves by {p99}");
        assert!(whole < 0.01, "the image moves by {whole}");
    }
}

// ---- Explorations, not tests (`-- --ignored --nocapture`): they print what the sky does.

#[test]
#[ignore = "exploration"]
fn sunset_ratios() {
    let mut gpu = sky_gpu(8);
    for elevation in [60.0f32, 20.0, 8.0, 4.0, 2.0, 1.0, 0.0] {
        for azimuth in [100.0f32, 180.0, 270.0] {
            let column = sky_column(
                &mut gpu,
                Look::PHYSICAL,
                azimuth.to_radians(),
                elevation.to_radians(),
                8,
            );
            let (_, c) = column[0];
            let (_, z) = column[7];
            println!(
                "sun {elevation:4.0} az {azimuth:3.0}: horizon {:.3} {:.3} {:.3} (R/B {:.2})  zenith {:.3} {:.3} {:.3}",
                c[0],
                c[1],
                c[2],
                c[0] / c[2],
                z[0],
                z[1],
                z[2]
            );
        }
    }
}

#[test]
#[ignore = "exploration"]
fn sky_by_sun_elevation() {
    let mut gpu = sky_gpu(16);
    let away = (90.0f32 + 70.0).to_radians();
    for el in [-12.0f32, -8.0, -4.0, 0.0, 4.0, 8.0, 15.0, 25.0, 40.0, 60.0] {
        let col = sky_column(&mut gpu, Look::PHYSICAL, away, el.to_radians(), 16);
        let (h, m, z) = (col[0].1, col[8].1, col[15].1);
        println!(
            "sun {el:5.0}: horizon {:.3} {:.3} {:.3}  mid {:.3} {:.3} {:.3}  zenith {:.3} {:.3} {:.3}",
            h[0], h[1], h[2], m[0], m[1], m[2], z[0], z[1], z[2]
        );
    }
}

#[test]
#[ignore = "exploration"]
fn horizon_profile() {
    let mut gpu = sky_gpu(96);
    gpu.set_stages(Stages::NONE);
    for el in [-12.0f32, -4.0, 8.0, 60.0] {
        gpu.set_look(Look::PHYSICAL);
        gpu.set_sun(Sun::from_angles(
            (90.0f32 + 70.0).to_radians(),
            el.to_radians(),
            DEFAULT_ANGULAR_RADIUS,
        ));
        // Looking along +x, level, with a 12 degree field: rows cover -6 to +6 degrees.
        let mut camera = Camera::looking_at([0.5, 40.0, 0.5], [100.0, 40.0, 0.5]);
        camera.fov_y = 12f64.to_radians();
        gpu.render(&camera);
        let ((width, height, hdr), _) = gpu.read_hdr_and_bloom();
        println!("sun {el}");
        for row in (0..height as usize).step_by(4) {
            let c = hdr[row * width as usize + width as usize / 2];
            let ndc = ((row as f64 + 0.5) / f64::from(height)) * 2.0 - 1.0;
            let e = (-ndc * (6f64.to_radians().tan())).atan().to_degrees();
            println!("  {e:+6.2} deg  {:.4} {:.4} {:.4}", c[0], c[1], c[2]);
        }
    }
}

/// The limb at the zoom of ADR 0008 (1.8 to 20 Planet radii): the air's glow is brightest at the
/// edge of the Planet, fades into space over the tens of kilometres of the air above it, and the
/// brightness does not step. (The soft horizon of a camera near the ground holds the sky short of
/// the horizon by an angle, which would hold the limb's tens of kilometres at 20 radii if it did
/// not fade out with height.)
#[test]
fn the_limb_is_a_lit_glow_at_long_zoom_too() {
    for (radii, fov, limb) in [(10.0f64, 12.0f64, 5.74f64), (20.0, 6.0, 2.87)] {
        let mut camera = Camera::looking_at([0.0, 0.0, 0.0], [-1.0, 0.0, 0.0]);
        camera.position = [radii * GROUND, 0.0, 0.0];
        camera.carry_up([1.0, 0.0, 0.0]);
        camera.pitch = -(90.0f64 - limb).to_radians();
        camera.fov_y = fov.to_radians();
        let mut gpu = Offscreen::new(WIDTH, HEIGHT, &Scene::default()).unwrap();
        gpu.set_ground_level(GROUND);
        gpu.set_stages(Stages::NONE);
        gpu.set_sun(Sun::from_angles(1.0, 0.4, DEFAULT_ANGULAR_RADIUS));
        gpu.render(&camera);
        let ((w, h, hdr), _) = gpu.read_hdr_and_bloom();
        let column: Vec<f32> = (0..h)
            .map(|y| luminance(hdr[(y * w + w / 2) as usize]))
            .collect();
        let (peak_row, peak) =
            column.iter().enumerate().fold(
                (0, 0.0f32),
                |best, (y, &v)| if v > best.1 { (y, v) } else { best },
            );
        let bottom = column[h as usize - 1];
        assert_eq!(column[0], 0.0, "{radii} radii: space is black");
        assert!(
            peak > 1.8 * bottom,
            "{radii} radii: the limb is brightest: {peak} against {bottom}"
        );
        // Above the peak the glow fades into space over many rows, not a step: a few rows up it is
        // still over half the peak (held short of the horizon, it is a twentieth), and a dozen up it
        // is a fraction.
        let (near, far) = (column[peak_row - 6], column[peak_row - 12]);
        assert!(
            near > 0.45 * peak,
            "{radii} radii: the glow is not a step: {near} against {peak}"
        );
        assert!(
            far > 0.02 * peak && far < 0.4 * peak,
            "{radii} radii: the glow fades into space: {far} against {peak}"
        );
    }
}
