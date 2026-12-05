//! The Primary view's cloud pass (#335) on a Vulkan device (lavapipe in CI): the clear sky is the
//! frame the renderer drew before there were clouds; each regime of the Weather override draws and
//! is finite; the history stays valid under a swaying camera; the pass is the same on the hardware
//! ray-query backend and on compute (skipped, printing why, on an adapter without ray queries); and
//! goldens of the four regimes at the floor tier.
//!
//! The goldens set a Weather override and pin `CloudTier::FLOOR`, so neither the adaptive quality
//! nor the seeded Weather can move a hash (ADR 0013). They look up from the side of the 320 km
//! Planet (like `atmosphere.rs`'s), where the clouds' sizes in metres are the game's; the look is
//! slice 1d's, and what they hold is that the pass is deterministic and its composite is where it is.

mod common;

use brick_store::{BrickStore, Material, VoxelCoord};
use common::{PRIMARY, check_golden, hardware_runs};
use render::sun::DEFAULT_ANGULAR_RADIUS;
use render::{
    Camera, CloudTier, Image, Offscreen, Regime, Resolution, RtBackend, Scene, Weather,
    WeatherOverride,
};

const WIDTH: u32 = 256;
const HEIGHT: u32 = 144;
/// The Planet's sea level, 320 km, in Voxels: the weather and the clouds' sizes are in metres over
/// a Planet of this size, so a view of the sky is from the side of one (as `atmosphere.rs`'s are).
const GROUND_LEVEL: f64 = 320_000.0 * 20.0;
/// The frames each golden is of: the history has been fed for a whole period of the march's
/// jitter (a 4 x 4 block).
const FRAMES: usize = 16;

/// A patch of floor at the side of the Planet, where "up" is +x: its top face at x = ground level.
fn side_floor() -> Scene {
    let mut store = BrickStore::new();
    let g = GROUND_LEVEL as i32;
    for x in g - 3..g {
        for y in -96..96 {
            for z in -96..96 {
                store.set(VoxelCoord([x, y, z]), Some(Material(1)));
            }
        }
    }
    Scene::new(&store, None)
}

/// The view: `height_m` above the floor, looking along the ground and `pitch_deg` up, with a field
/// of view of 50 degrees.
fn view_at(height_m: f64, pitch_deg: f64) -> Camera {
    let mut camera = Camera::looking_at(
        [0.5, 40.0, 0.5],
        [100.0, 40.0 + 100.0 * pitch_deg.to_radians().tan(), 0.5],
    );
    camera.position = [GROUND_LEVEL + 40.0 + height_m * 20.0, 0.0, 0.0];
    camera.carry_up([1.0, 0.0, 0.0]);
    camera.fov_y = 50f64.to_radians();
    camera
}

/// Standing on the floor, looking 14 degrees up: the layers' bases are a kilometre or more up, so
/// they are seen low, towards the horizon.
fn sky_view() -> Camera {
    view_at(0.0, 14.0)
}

fn gpu_on(backend: RtBackend, width: u32, height: u32) -> Offscreen {
    let mut gpu =
        Offscreen::with_backend(Resolution::native(width, height), &side_floor(), backend).unwrap();
    gpu.set_ground_level(GROUND_LEVEL);
    // The sun 40 degrees up.
    gpu.set_local_sun(0.0, 40f32.to_radians(), DEFAULT_ANGULAR_RADIUS);
    gpu.set_cloud_tier(CloudTier::FLOOR);
    gpu
}

fn gpu(width: u32, height: u32) -> Offscreen {
    gpu_on(RtBackend::Compute, width, height)
}

/// `frames` frames of `camera` (the history gathers), the last one read back.
fn frames(gpu: &mut Offscreen, camera: &Camera, frames: usize) -> Image {
    let mut image = gpu.render(camera);
    for _ in 1..frames {
        image = gpu.render(camera);
    }
    image
}

/// Pixels of `a` that differ from `b`'s by more than two levels in any channel.
fn differing(a: &Image, b: &Image) -> usize {
    a.rgba
        .chunks(4)
        .zip(b.rgba.chunks(4))
        .filter(|(a, b)| a.iter().zip(*b).any(|(&a, &b)| a.abs_diff(b) > 2))
        .count()
}

/// The Weather override the tests and goldens set: the regime at a heavy cover (the fixed weather
/// field is mostly clear over a point of the Planet at the regimes' own covers), a light breeze, and
/// the Weather's time held at 0.
fn override_of(regime: Regime) -> Weather {
    Weather::Override(WeatherOverride::new(regime).with_cover(0.8))
}

/// Where each regime is looked at from: the layers of the others are a kilometre or more up, seen
/// low from the ground; the sea of clouds is seen from above its top.
fn view_of(regime: Regime) -> Camera {
    match regime {
        Regime::Sea => view_at(1100.0, -6.0),
        _ => sky_view(),
    }
}

#[test]
fn the_clear_sky_is_the_frame_there_was_before_the_clouds() {
    let camera = sky_view();
    let mut gpu = gpu(WIDTH, HEIGHT);
    assert_eq!(gpu.weather(), Weather::Clear, "clear is the default");
    let before = frames(&mut gpu, &camera, 3);
    // Clouds on, then off again: the frame is the one it was, bit for bit, and no pass ran.
    gpu.set_weather(override_of(Regime::Cumulus));
    let with = frames(&mut gpu, &camera, 3);
    assert_ne!(with.rgba, before.rgba, "the clouds draw something");
    gpu.set_weather(Weather::Clear);
    let after = frames(&mut gpu, &camera, 3);
    assert_eq!(after.rgba, before.rgba, "clear sky is unchanged");
}

#[test]
fn every_regime_draws_and_the_pass_yields_finite_light() {
    let mut gpu = gpu(WIDTH, HEIGHT);
    gpu.set_cloud_counters(true);
    for regime in Regime::ALL {
        let camera = view_of(regime);
        gpu.set_weather(Weather::Clear);
        let clear = frames(&mut gpu, &camera, 2);
        gpu.set_weather(override_of(regime));
        let image = frames(&mut gpu, &camera, FRAMES);
        let changed = differing(&image, &clear);
        let counters = gpu
            .read_cloud_counters()
            .unwrap_or_else(|| panic!("{regime:?}: no counters"));
        eprintln!(
            "{regime:?}: {changed} of {} pixels differ from the clear sky; {:?}",
            WIDTH * HEIGHT,
            counters.raw
        );
        assert!(
            changed > (WIDTH * HEIGHT) as usize / 200,
            "{regime:?}: only {changed} pixels changed"
        );
        assert_eq!(
            counters.raw[render::clouds::Counters::BAD],
            0,
            "{regime:?} marched a radiance that was not finite"
        );
        assert!(counters.raw[render::clouds::Counters::PIXELS] > 0);
        assert!(counters.raw[render::clouds::Counters::CLOUD_PIXELS] > 0);
        // The steps of a ray are bounded by the tier.
        assert!(
            counters.raw[render::clouds::Counters::STEPS_MAX]
                <= 2 * (CloudTier::FLOOR.near_steps + 8),
            "{regime:?}: {} steps in a ray",
            counters.raw[render::clouds::Counters::STEPS_MAX]
        );
    }
}

#[test]
fn the_history_stays_valid_under_a_swaying_camera() {
    let mut camera = sky_view();
    let mut gpu = gpu(WIDTH, HEIGHT);
    gpu.set_weather(override_of(Regime::Cumulus));
    gpu.set_cloud_counters(true);
    // Settle, then sway a fraction of a degree a frame: most pixels of the history are valid.
    for i in 0..24 {
        camera.turn(if i % 2 == 0 { 0.002 } else { -0.002 }, 0.0);
        gpu.render(&camera);
    }
    let c = gpu.read_cloud_counters().unwrap();
    let (valid, pixels) = (
        c.raw[render::clouds::Counters::HIST_VALID],
        c.raw[render::clouds::Counters::PIXELS],
    );
    eprintln!(
        "history valid {valid} of {pixels} marched pixels; {:?}",
        c.raw
    );
    assert!(pixels > 0);
    assert!(
        f64::from(valid) > 0.5 * f64::from(pixels),
        "{valid} of {pixels}: the history is thrown away by a sway"
    );
}

#[test]
fn a_held_weather_time_draws_the_same_frame_every_time() {
    let camera = sky_view();
    let a = frames(
        &mut {
            let mut g = gpu(WIDTH, HEIGHT);
            g.set_weather(override_of(Regime::Deck));
            g
        },
        &camera,
        FRAMES,
    );
    let b = frames(
        &mut {
            let mut g = gpu(WIDTH, HEIGHT);
            g.set_weather(override_of(Regime::Deck));
            g
        },
        &camera,
        FRAMES,
    );
    assert_eq!(a.rgba, b.rgba);
}

/// The pass reads the G-buffer, the lit image and textures: it has no ray, so the hardware backend
/// and the compute one give the same cloud image.
#[test]
fn the_hardware_and_the_compute_backends_give_the_same_cloud_image() {
    let camera = sky_view();
    let weather = override_of(Regime::Cumulus);
    let mut compute = gpu_on(RtBackend::Compute, 128, 72);
    compute.set_weather(weather);
    let want = frames(&mut compute, &camera, FRAMES);
    if !hardware_runs("the_hardware_and_the_compute_backends_give_the_same_cloud_image") {
        // No ray queries here (lavapipe without them): the same claim, as far as this adapter can
        // make it, is the device made without the feature, which runs compute and draws the clouds.
        let mut gpu = Offscreen::without_ray_queries(
            Resolution::native(128, 72),
            &side_floor(),
            RtBackend::Hardware,
        )
        .unwrap();
        assert_eq!(gpu.rt().active, RtBackend::Compute);
        gpu.set_ground_level(GROUND_LEVEL);
        gpu.set_local_sun(0.0, 40f32.to_radians(), DEFAULT_ANGULAR_RADIUS);
        gpu.set_cloud_tier(CloudTier::FLOOR);
        gpu.set_weather(weather);
        let got = frames(&mut gpu, &camera, FRAMES);
        assert_eq!(
            got.rgba, want.rgba,
            "a device with no ray queries draws the clouds as the default does"
        );
        return;
    }
    let mut hardware = gpu_on(RtBackend::Hardware, 128, 72);
    hardware.set_weather(weather);
    assert_eq!(hardware.rt().active, RtBackend::Hardware);
    let got = frames(&mut hardware, &camera, FRAMES);
    // Where the sky is, the clouds are; the surface may differ where a ray grazes a box edge, so a
    // few pixels may, but not the cloud light.
    let n = differing(&got, &want);
    assert!(
        n <= 128 * 72 / 100,
        "{n} of {} pixels differ between the backends",
        128 * 72
    );
}

/// The player's setting switches the backend at run time: the Weather and the tier are kept and the
/// clouds are drawn again by the new tracer.
#[test]
fn a_backend_switch_keeps_the_weather_and_the_clouds_still_draw() {
    let camera = sky_view();
    let mut gpu = gpu(128, 72);
    gpu.set_weather(override_of(Regime::Tower));
    let before = frames(&mut gpu, &camera, FRAMES);
    gpu.set_backend(&side_floor(), RtBackend::Hardware).unwrap();
    assert_eq!(gpu.weather(), override_of(Regime::Tower));
    let after = frames(&mut gpu, &camera, FRAMES);
    assert!(
        differing(&after, &before) <= 128 * 72 / 100,
        "the clouds after the switch are not the clouds before it"
    );
}

#[test]
fn the_pass_holds_a_bounded_amount_of_memory() {
    let mut gpu = gpu(WIDTH, HEIGHT);
    assert_eq!(
        gpu.cloud_bytes(),
        0,
        "no pass, no memory, under a clear sky"
    );
    gpu.set_weather(override_of(Regime::Cumulus));
    gpu.render(&sky_view());
    let bytes = gpu.cloud_bytes();
    eprintln!("cloud memory at {WIDTH} x {HEIGHT}: {bytes} bytes");
    // The noise (64^3 x 4 bytes = 1 MiB) and a few images of a sixteenth of the pixels.
    assert!(bytes > 1 << 20 && bytes < 8 << 20, "{bytes}");
}

// ---- Goldens: the four regimes at the floor tier, in the Weather override.

fn golden(regime: Regime, name: &str) {
    let mut gpu = gpu(WIDTH, HEIGHT);
    gpu.set_weather(override_of(regime));
    check_golden(name, &frames(&mut gpu, &view_of(regime), FRAMES), &PRIMARY);
}

#[test]
fn broken_cumulus_matches_its_golden() {
    golden(Regime::Cumulus, "clouds_cumulus_256x144.png");
}

#[test]
fn a_stratocumulus_deck_matches_its_golden() {
    golden(Regime::Deck, "clouds_deck_256x144.png");
}

#[test]
fn towers_with_anvils_match_their_golden() {
    golden(Regime::Tower, "clouds_tower_256x144.png");
}

#[test]
fn a_sea_of_clouds_matches_its_golden() {
    golden(Regime::Sea, "clouds_sea_256x144.png");
}
