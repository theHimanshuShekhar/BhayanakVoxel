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
        // (The sea of clouds is seen low and from above its top, in pale light: a hundred pixels
        // differ by more than two levels from the clear sky's, and 1 280 of them have cloud.)
        assert!(
            changed > (WIDTH * HEIGHT) as usize / 1000,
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
    // Back to a clear sky, the pass holds nothing; the clouds again, and it is as it was.
    gpu.set_weather(Weather::Clear);
    gpu.render(&sky_view());
    assert_eq!(
        gpu.cloud_bytes(),
        0,
        "clouds -> clear frees the pass's memory"
    );
    gpu.set_weather(override_of(Regime::Cumulus));
    gpu.render(&sky_view());
    assert_eq!(
        gpu.cloud_bytes(),
        bytes,
        "and the clouds come back as they were"
    );
}

/// The counters of the last of `n` frames of `camera` under `tier`.
fn counters_after(gpu: &mut Offscreen, camera: &Camera, n: usize) -> render::clouds::Counters {
    gpu.set_cloud_counters(true);
    frames(gpu, camera, n);
    gpu.read_cloud_counters().expect("counters")
}

/// A still camera keeps a sharp history: the fetch of the history is of the block's centre, which is
/// the texel's centre, and not of the jittered pixel that was marched (which sat up to 1.5 texels
/// off it and blurred by up to 37% of a neighbour a frame).
#[test]
fn a_still_camera_fetches_its_history_at_the_texel_centre() {
    let mut gpu = gpu(WIDTH, HEIGHT);
    gpu.set_weather(override_of(Regime::Cumulus));
    let c = counters_after(&mut gpu, &sky_view(), FRAMES + 4);
    let (valid, off) = (
        c.raw[render::clouds::Counters::HIST_VALID],
        c.raw[render::clouds::Counters::HIST_OFFCENTRE],
    );
    eprintln!("history fetches {valid}, off the texel centre {off}");
    assert!(valid > 0);
    assert!(
        f64::from(off) <= 0.01 * f64::from(valid),
        "{off} of {valid} history fetches of a still camera are off the texel's centre"
    );
}

/// A still camera keeps most of its history at a cloud's edge. An edge's taps with no cloud store -1,
/// which is not a depth to mix into one (the resolve now weighs only the taps that have a front). On
/// this scene that moves the rejections by a few of 2 304 (115 to 111 for the cumulus); most of
/// what is left (3 to 7%) is the silhouettes, whose front really differs between the jitter's rays.
/// So this holds a bound on them and does not by itself tell the fix from its absence.
#[test]
fn a_still_camera_does_not_reject_the_history_at_a_clouds_edge() {
    for regime in Regime::ALL {
        let mut gpu = gpu(WIDTH, HEIGHT);
        gpu.set_weather(override_of(regime));
        let c = counters_after(&mut gpu, &view_of(regime), FRAMES + 4);
        let (valid, rejected) = (
            c.raw[render::clouds::Counters::HIST_VALID],
            c.raw[render::clouds::Counters::HIST_DEPTH_REJECT],
        );
        eprintln!("{regime:?}: {valid} valid, {rejected} rejected by depth");
        assert!(valid > 0);
        assert!(
            f64::from(rejected) <= 0.1 * f64::from(valid),
            "{regime:?}: {rejected} of {valid} rejected by depth with a still camera"
        );
    }
}

/// The ceiling marks a quarter of the pixels (half resolution), the floor a sixteenth, and both are
/// finite.
#[test]
fn the_ceiling_marches_four_times_the_pixels_of_the_floor() {
    let camera = sky_view();
    let mut pixels = Vec::new();
    for tier in [CloudTier::FLOOR, CloudTier::CEILING] {
        let mut gpu = gpu(WIDTH, HEIGHT);
        gpu.set_cloud_tier(tier);
        gpu.set_weather(override_of(Regime::Cumulus));
        let c = counters_after(&mut gpu, &camera, FRAMES);
        assert_eq!(c.raw[render::clouds::Counters::BAD], 0, "{tier:?}");
        assert!(
            c.raw[render::clouds::Counters::CLOUD_PIXELS] > 0,
            "{tier:?}"
        );
        pixels.push(c.raw[render::clouds::Counters::PIXELS]);
    }
    assert_eq!(
        pixels,
        [(WIDTH / 4) * (HEIGHT / 4), (WIDTH / 2) * (HEIGHT / 2)]
    );
}

/// The tier of a context that nobody pinned is the machine's, read from the adapter: a device whose
/// adapter has no ray queries is at the floor whatever the profile's threads, and a backend switch
/// recomputes it and does not carry the old one over.
#[test]
fn an_adapter_without_ray_queries_draws_at_the_floor_unless_a_tier_was_pinned() {
    let profile = machine::profile();
    let no_queries = || {
        Offscreen::without_ray_queries(
            Resolution::native(128, 72),
            &side_floor(),
            RtBackend::Hardware,
        )
        .unwrap()
    };
    let mut gpu = no_queries();
    assert_eq!(gpu.cloud_tier(), CloudTier::FLOOR);
    assert_eq!(
        gpu.cloud_tier(),
        CloudTier::for_machine(&profile, false),
        "the adapter's answer, not the profile's"
    );
    // A switch of the backend keeps it the machine's (not copied from before the switch).
    gpu.set_backend(&side_floor(), RtBackend::Compute).unwrap();
    assert_eq!(gpu.cloud_tier(), CloudTier::FLOOR);
    // A pinned tier is kept through the switch.
    gpu.set_cloud_tier(CloudTier::CEILING);
    gpu.set_backend(&side_floor(), RtBackend::Compute).unwrap();
    assert_eq!(gpu.cloud_tier(), CloudTier::CEILING);
}

/// An adapter that has ray queries, whose player picked the compute backend: the setting is not the
/// GPU, so the tier is the machine's with ray queries (the ceiling on a big machine).
#[test]
fn the_compute_setting_on_an_adapter_with_ray_queries_keeps_the_machines_tier() {
    let profile = machine::profile();
    let gpu = Offscreen::with_backend(
        Resolution::native(128, 72),
        &side_floor(),
        RtBackend::Compute,
    )
    .unwrap();
    if !hardware_runs("the_compute_setting_on_an_adapter_with_ray_queries_keeps_the_machines_tier")
    {
        // No ray queries on this adapter: its tier is the floor, which is the claim's other half.
        assert_eq!(gpu.cloud_tier(), CloudTier::FLOOR);
        return;
    }
    assert_eq!(gpu.cloud_tier(), CloudTier::for_machine(&profile, true));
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
