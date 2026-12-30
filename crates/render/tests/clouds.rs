//! The Primary view's cloud pass (#335) on a Vulkan device (lavapipe in CI): the clear sky is the
//! frame the renderer drew before there were clouds; each regime of the Weather override draws and
//! is finite; the history stays valid under a swaying camera; the pass is the same on the hardware
//! ray-query backend and on compute (skipped, printing why, on an adapter without ray queries); and
//! goldens of the four regimes at the floor tier.
//!
//! The goldens set a Weather override and pin `CloudTier::FLOOR`, so neither the adaptive quality
//! nor the seeded Weather can move a hash (ADR 0013). They look up from the side of the 100 km
//! Planet (like `atmosphere.rs`'s), where the clouds' sizes in metres are the game's; the look is
//! slice 1d's, and what they hold is that the pass is deterministic and its composite is where it is.

mod common;

use brick_store::{BrickCoord, BrickStore, FallFoot, Material, VoxelCoord};
use common::{PRIMARY, check_golden, hardware_runs};
use render::cloud_shadow::ShadowPlan;
use render::sun::DEFAULT_ANGULAR_RADIUS;
use render::{
    Camera, CloudTier, Denoise, Image, Offscreen, Regime, Resolution, RtBackend, Scene, Weather,
    WeatherOverride,
};

const WIDTH: u32 = 256;
const HEIGHT: u32 = 144;
/// The Planet's sea level, 100 km home Planet, in Voxels: the weather and the clouds' sizes are in metres over
/// a Planet of this size, so a view of the sky is from the side of one (as `atmosphere.rs`'s are).
const GROUND_LEVEL: f64 = 100_000.0 * 20.0;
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
    gpu.set_specular_tier(render::SpecularTier::FLOOR);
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

/// The most steps (samples of the density, the edge refinement's four included) that a ray can take: two
/// segments (the layers a ray crosses), each of at most `min(256, 4 n)` strides of the march, where `n`
/// is the tier's steps on a segment, each a sample and, at a cloud's entry (at most every other stride), four
/// more.
fn steps_bound(tier: CloudTier) -> u32 {
    let strides = (4 * tier.near_steps.max(6)).min(256);
    2 * (strides + 4 * (strides / 2 + 1))
}

#[test]
fn the_seeded_weather_enters_the_cloud_pass_through_the_override_interface() {
    let camera = sky_view();
    let mut gpu = gpu(WIDTH, HEIGHT);
    let sample = planet_gen::weather::WeatherSample {
        cover: 0.8,
        regimes: [0.0, 0.0, 1.0, 0.0],
        precipitation: 0.3,
        precipitation_kind: planet_gen::weather::Precipitation::Rain,
        wind: [7.0, 0.0, 3.5],
        fog: 0.0,
        storm: 0.4,
    };
    let time = planet_gen::weather::WeatherTime::new(3, 0.5);
    let seeded = Weather::seeded(sample, time);
    gpu.set_weather(Weather::Clear);
    let clear = frames(&mut gpu, &camera, 3);
    gpu.set_weather(seeded);
    let seeded_frame = frames(&mut gpu, &camera, FRAMES);
    assert!(
        differing(&seeded_frame, &clear) > (WIDTH * HEIGHT) as usize / 1000,
        "the seeded Weather draws clouds"
    );
    // The pass does not know where its override came from: the conversion is the same values.
    assert_eq!(
        seeded,
        Weather::Override(WeatherOverride::from_seeded(sample, time))
    );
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
            counters.raw[render::clouds::Counters::STEPS_MAX] <= steps_bound(CloudTier::FLOOR),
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

/// The floor marches a sixteenth of the pixels (quarter resolution), half resolution a quarter and
/// the ceiling every one (the full internal resolution), and all are finite.
#[test]
fn the_ceiling_marches_every_pixel_and_the_floor_a_sixteenth() {
    let camera = sky_view();
    let mut pixels = Vec::new();
    let half = CloudTier {
        block: 2,
        ..CloudTier::FLOOR
    };
    for tier in [CloudTier::FLOOR, half, CloudTier::CEILING] {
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
        [
            (WIDTH / 4) * (HEIGHT / 4),
            (WIDTH / 2) * (HEIGHT / 2),
            WIDTH * HEIGHT
        ]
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
    // The machine's ceiling is its tier with ray queries; the controller climbs to it from Medium.
    let mut gpu = gpu;
    assert_eq!(gpu.cloud_ceiling(), CloudTier::for_machine(&profile, true));
    let ladder = cloud_control::ladder_for_machine(&profile, true);
    assert_eq!(*ladder.last().unwrap(), gpu.cloud_ceiling());
    assert_eq!(gpu.cloud_tier(), ladder[CloudQuality::Medium.top(&ladder)]);
}

// ---- Goldens: the four regimes at the floor tier, in the Weather override.

fn golden(regime: Regime, name: &str) {
    let mut gpu = gpu(WIDTH, HEIGHT);
    gpu.set_weather(override_of(regime));
    check_golden(name, &frames(&mut gpu, &view_of(regime), FRAMES), &PRIMARY);
}

/// Re-recorded in the 1d look fix (2026-12-16) on lavapipe: cumulus and towers now have rounder
/// signed-core billows from the smooth b-channel Worley field, a crisp edge with cauliflower wisps
/// near the surface, deterministic midpoint light steps, and the brighter puffs' key and ambient;
/// the deck and the sea keep their paths and their goldens are unchanged.
#[test]
fn broken_cumulus_matches_its_golden() {
    golden(Regime::Cumulus, "clouds_cumulus_256x144.png");
}

/// Re-recorded in round 8 (2026-12-17) on lavapipe: the weather field's value noise dropped its
/// finer octave, which smoothed the deck's shapes (mse 4.87 against the 4 limit, no far-off pixels).
#[test]
fn a_stratocumulus_deck_matches_its_golden() {
    golden(Regime::Deck, "clouds_deck_256x144.png");
}

/// Re-recorded in the 1d look fix on lavapipe with the cumulus golden: the tower's density gained
/// the same signed-core billows, smooth Worley lobes, crisp edge and near-surface wisps, and its
/// light the new deterministic steps and brighter puff shading.
#[test]
fn towers_with_anvils_match_their_golden() {
    golden(Regime::Tower, "clouds_tower_256x144.png");
}

#[test]
fn a_sea_of_clouds_matches_its_golden() {
    golden(Regime::Sea, "clouds_sea_256x144.png");
}

// ---- Cloud shadows and the sky's light (#336, slice 1b).

/// The frames a generation of the floor's map takes, and one more for it to be read.
const SETTLED: usize = 8 + 3;

/// The frames the light measurements run: the map's generation, and the radiance cache's warm-up.
const WARM: usize = SETTLED + 40;

/// The floor tier with no shadow map: the clouds are drawn and the sky table has them in it, and a
/// place is lit as if nothing were over it.
fn no_shadows() -> CloudTier {
    CloudTier {
        shadow: None,
        ..CloudTier::FLOOR
    }
}

/// Standing a metre and a half over the floor, looking down at it: the whole image is ground.
fn ground_view() -> Camera {
    view_at(1.5, -55.0)
}

/// The mean of the lit image's light (linear, before the display transform: the exposure that the
/// display transform meters does not move it) over the whole image, of the last frame.
fn mean_light(gpu: &mut Offscreen) -> f32 {
    let ((_, _, hdr), _) = gpu.read_hdr_and_bloom();
    let sum: f32 = hdr.iter().map(|p| (p[0] + p[1] + p[2]) / 3.0).sum();
    sum / hdr.len() as f32
}

/// The lit image's light at each pixel (linear, before the display transform), of the last frame.
fn pixel_light(gpu: &mut Offscreen) -> Vec<f32> {
    let ((_, _, hdr), _) = gpu.read_hdr_and_bloom();
    hdr.iter().map(|p| (p[0] + p[1] + p[2]) / 3.0).collect()
}

/// How far two frames of the same view differ at their worst pixel, in units of the first's mean:
/// 0 where the clouds changed nothing in it.
fn worst_difference(a: &[f32], b: &[f32]) -> f32 {
    let mean = a.iter().sum::<f32>() / a.len() as f32;
    a.iter()
        .zip(b)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max)
        / mean
}

/// The optical depth of the clouds over the camera's place (the centre texel of the finest cascade,
/// which is the camera's), from the map the lit image reads.
fn od_over_the_camera(gpu: &Offscreen) -> f32 {
    let map = gpu.read_cloud_shadow_map().expect("a generation is live");
    let size = (map[0].len() as f64).sqrt() as usize;
    map[0][(size / 2) * size + size / 2][2]
}

/// A sea of cloud over the camera at its full cover: the sky is closed and thick over it. The
/// Weather is held at a time whose drift puts the 100 km home Planet's weather field's thick part
/// over the test's +x floor (at time 0 the same field has a gap there, as `gap()` has).
fn overcast() -> Weather {
    Weather::Override(
        WeatherOverride::new(Regime::Sea)
            .with_cover(1.0)
            .at_time(3_000.0),
    )
}

/// Broken cumulus at a cover of 0.4, at time 0, where the camera's place is in a gap: there are clouds
/// about and none is over the ground here.
fn gap() -> Weather {
    Weather::Override(WeatherOverride::new(Regime::Cumulus).with_cover(0.4))
}

/// The ground's light under `weather` at `tier`, after the shadow map has been filled, and the
/// optical depth over the camera.
fn ground_under(tier: CloudTier, weather: Weather) -> (f32, f32) {
    let mut gpu = gpu(64, 36);
    // With GI, as the window draws: the flat ambient has no sky in it for the clouds to take.
    gpu.set_flat_ambient(false);
    gpu.set_cloud_tier(tier);
    gpu.set_weather(weather);
    frames(&mut gpu, &ground_view(), WARM);
    let od = if tier.shadow.is_some() {
        od_over_the_camera(&gpu)
    } else {
        f32::NAN
    };
    (mean_light(&mut gpu), od)
}

/// (Measured on lavapipe, with GI as the window draws it: the overcast ground has 0.53 of the gap's
/// light, 0.909 against 1.703: the key light is gone under a thick cloud (the transmittance of an
/// optical depth of 14), and the sky's light is cut by `SKY_DIM`, 0.5.)
#[test]
fn overcast_ground_is_darker_than_a_gap_in_the_clouds() {
    let (dark, thick) = ground_under(CloudTier::FLOOR, overcast());
    let (in_the_gap, thin) = ground_under(CloudTier::FLOOR, gap());
    let (unshadowed, _) = ground_under(no_shadows(), overcast());
    let (gap_unshadowed, _) = ground_under(no_shadows(), gap());
    eprintln!(
        "ground light: overcast {dark:.4} (od {thick:.2}), a gap {in_the_gap:.4} (od {thin:.3}), \
         overcast with no shadow map {unshadowed:.4}, the gap with none {gap_unshadowed:.4}"
    );
    assert!(
        thick > 5.0,
        "the sea of clouds is thick over the camera: {thick}"
    );
    assert!(thin < 0.05, "the gap is a gap: {thin}");
    assert!(
        dark < 0.7 * in_the_gap,
        "overcast {dark} is not darker than the gap {in_the_gap}"
    );
    assert!(
        dark < 0.7 * unshadowed,
        "the map takes {dark} from {unshadowed} under the cloud"
    );
    // Where nothing is over a place the map changes nothing: the gap is the frame with no map.
    assert!(
        (in_the_gap - gap_unshadowed).abs() <= 2e-3 * gap_unshadowed,
        "a gap with the map {in_the_gap}, without {gap_unshadowed}"
    );
}

/// The map is filled a few rows a frame and read from the frame after its last row: never all at
/// once, on the floor's map or on the ceiling's cascades.
#[test]
fn the_shadow_map_is_filled_over_frames_and_read_when_a_generation_is_whole() {
    for tier in [CloudTier::FLOOR, CloudTier::CEILING] {
        let plan = tier.shadow.expect("a plan");
        let mut gpu = gpu(32, 18);
        gpu.set_cloud_tier(tier);
        gpu.set_weather(override_of(Regime::Cumulus));
        let camera = ground_view();
        let mut filled = 0;
        let mut first_live = None;
        for frame in 0..plan.fill_frames as usize + 3 {
            gpu.render(&camera);
            let stats = gpu.cloud_shadow_stats().expect("stats");
            assert_eq!(stats.plan, plan);
            assert!(
                stats.rows > 0 && stats.rows < stats.total_rows,
                "{tier:?} frame {frame}: {} of {} rows: not spread over frames",
                stats.rows,
                stats.total_rows
            );
            if !stats.live && first_live.is_none() {
                filled += stats.rows;
                assert!(
                    filled <= stats.total_rows,
                    "a generation fills each row once"
                );
            }
            if stats.live && first_live.is_none() {
                first_live = Some(frame);
            }
        }
        let first_live = first_live.expect("a generation went live");
        assert_eq!(
            first_live,
            plan.total_rows().div_ceil(plan.rows_per_frame()) as usize,
            "{tier:?}: read from the frame after the last row"
        );
        assert!(gpu.read_cloud_shadow_map().is_some());
    }
}

/// The floor's map is 256² of one cascade; the ceiling's is cascaded and finer; what each holds in
/// GPU memory is what the plan says and well inside the scene's budget (4 GiB on the default
/// profile and 512 MiB on the low-end profile; 704 MiB when this was written).
#[test]
fn the_floor_map_is_256_squared_and_the_ceiling_is_cascaded_and_each_is_the_memory_it_says() {
    let mut bytes = Vec::new();
    for (tier, size, cascades) in [
        (CloudTier::FLOOR, 256usize, 1usize),
        (CloudTier::CEILING, 512, 3),
    ] {
        let mut gpu = gpu(32, 18);
        gpu.set_cloud_tier(tier);
        gpu.set_weather(override_of(Regime::Tower));
        frames(&mut gpu, &ground_view(), SETTLED + 2);
        let map = gpu.read_cloud_shadow_map().expect("live");
        assert_eq!(map.len(), cascades);
        for cascade in &map {
            assert_eq!(cascade.len(), size * size);
            assert!(
                cascade.iter().any(|t| t[3] > 0.5),
                "{tier:?}: a cascade with no cloud in it at all"
            );
            assert!(cascade.iter().flatten().all(|v| v.is_finite()));
        }
        let stats = gpu.cloud_shadow_stats().unwrap();
        // Two generations of every cascade, four floats a texel.
        let want = 2 * (size * size * cascades * 16) as u64;
        assert_eq!(stats.bytes, want);
        let held = gpu.cloud_bytes();
        eprintln!(
            "{tier:?}: shadow map {size}² x {cascades}: {want} bytes ({:.1} MiB); the clouds hold {held} in all",
            want as f64 / 1048576.0
        );
        assert!(held >= want && held < 64 << 20, "{held}");
        bytes.push(want);
    }
    assert!(
        bytes[1] > 8 * bytes[0],
        "the ceiling's maps are much more than the floor's"
    );
}

/// The shadows sweep the ground as the wind carries the clouds over it: over a few minutes the
/// camera's place is in a gap and under a cloud, and the ground's light follows.
#[test]
fn shadows_sweep_the_ground_as_the_clouds_move() {
    let mut series = Vec::new();
    // A strong wind (40 m/s: the clouds cross a kilometre in 25 s), a cover of 0.6 of broken cumulus, a
    // minute a step: the camera's place is in a gap or under a cloud by turns.
    for step in 0..12 {
        let t = f64::from(step) * 60.0;
        let weather = Weather::Override(
            WeatherOverride::new(Regime::Cumulus)
                .with_cover(0.6)
                .with_wind([40.0, 0.0, 20.0])
                .at_time(t),
        );
        let mut gpu = gpu(16, 9);
        gpu.set_weather(weather);
        frames(&mut gpu, &ground_view(), SETTLED + 2);
        let od = od_over_the_camera(&gpu);
        series.push((od, mean_light(&mut gpu)));
    }
    eprintln!("od and ground light by time: {series:?}");
    let (clearest, darkest) = series.iter().fold((f32::MAX, 0.0f32), |(lo, hi), (od, _)| {
        (lo.min(*od), hi.max(*od))
    });
    assert!(clearest < 0.3, "never a gap over the camera: {clearest}");
    assert!(darkest > 2.0, "never a cloud over the camera: {darkest}");
    let light_of = |pick: fn(&(f32, f32), &(f32, f32)) -> bool| {
        series
            .iter()
            .copied()
            .reduce(|a, b| if pick(&a, &b) { a } else { b })
            .unwrap()
            .1
    };
    let in_the_gap = light_of(|a, b| a.0 < b.0);
    let under_cloud = light_of(|a, b| a.0 > b.0);
    assert!(
        under_cloud < 0.8 * in_the_gap,
        "the ground under the thickest cloud ({under_cloud}) is not darker than in the gap ({in_the_gap})"
    );
}

/// A tier's map is a choice of the plan, and the machine's plan is between the floor's and the
/// ceiling's.
#[test]
fn the_machines_tier_has_a_shadow_plan_between_the_floors_and_the_ceilings() {
    let plan = CloudTier::for_machine(&machine::profile(), true)
        .shadow
        .expect("a plan");
    assert!(plan.size >= ShadowPlan::FLOOR.size && plan.size <= ShadowPlan::CEILING.size);
    assert!(
        plan.cascades >= ShadowPlan::FLOOR.cascades
            && plan.cascades <= ShadowPlan::CEILING.cascades
    );
    let low = CloudTier::for_machine(&machine::Profile::LOW_END, true)
        .shadow
        .expect("a plan");
    assert_eq!(low, ShadowPlan::FLOOR);
}

/// The sun-free sky table, as the views read it (`ground_sky`) and as the air made it.
fn sky_tables(gpu: &mut Offscreen) -> (Vec<[f32; 3]>, Vec<[f32; 3]>) {
    use render::atmosphere::TableId;
    (
        gpu.read_atmosphere_table(TableId::SunFreeSky),
        gpu.read_atmosphere_table(TableId::SunFreeSkyClear),
    )
}

/// Clouds over black in the sky table: under a Weather the table the views read has the clouds in
/// it (`clouds + transmittance * clear sky`), the clear copy is as the air made it, and a clear
/// Weather puts the table back, bit for bit.
#[test]
fn the_sky_table_has_the_clouds_in_it_and_a_clear_weather_puts_it_back() {
    let camera = ground_view();
    let mut gpu = gpu(32, 18);
    gpu.render(&camera);
    let (clear_view, clear_copy) = sky_tables(&mut gpu);
    assert_eq!(clear_view, clear_copy, "with no clouds the two are one");
    gpu.set_weather(overcast());
    gpu.render(&camera);
    let (with_clouds, kept_clear) = sky_tables(&mut gpu);
    assert_eq!(
        kept_clear, clear_copy,
        "the clear copy is never written over"
    );
    let changed = with_clouds
        .iter()
        .zip(&clear_copy)
        .filter(|(a, b)| {
            a.iter()
                .zip(*b)
                .any(|(a, b)| (a - b).abs() > 1e-3 * b.max(1e-3))
        })
        .count();
    eprintln!(
        "{changed} of {} texels of the sky table have a cloud in them",
        with_clouds.len()
    );
    assert!(
        changed > with_clouds.len() / 4,
        "only {changed} texels changed"
    );
    assert!(
        with_clouds
            .iter()
            .flatten()
            .all(|v| v.is_finite() && *v >= 0.0)
    );
    // A cloud over black is no brighter than the sun-lit sky above it by more than a sea of cloud's
    // own light: the table is bounded.
    let brightest = |t: &[[f32; 3]]| t.iter().flatten().fold(0.0f32, |a, &b| a.max(b));
    assert!(brightest(&with_clouds) < 20.0 * brightest(&clear_copy));
    // Back to a clear Weather: the next frame has the table as the air made it.
    gpu.set_weather(Weather::Clear);
    gpu.render(&camera);
    let (restored, _) = sky_tables(&mut gpu);
    assert_eq!(restored, clear_copy);
}

/// The Reference has no clouds until slice 4: its frame is what it was with a clear sky, after
/// Primary has drawn clouds into the sky table, and so is the sky's sampling distribution.
#[test]
fn the_reference_view_does_not_see_the_clouds_in_the_sky_table() {
    let camera = ground_view();
    let reference = |weather: Weather| {
        let mut gpu = gpu(32, 18);
        gpu.set_weather(weather);
        // Primary draws first, as the window's frames do.
        frames(&mut gpu, &camera, SETTLED + 2);
        let image = gpu.render_reference(&camera, 4);
        (image, gpu.read_sky_distribution())
    };
    let (clear, clear_cdf) = reference(Weather::Clear);
    let (cloudy, cloudy_cdf) = reference(overcast());
    assert_eq!(
        cloudy.rgba, clear.rgba,
        "the Reference's image has no cloud in it"
    );
    assert_eq!(cloudy_cdf, clear_cdf, "nor has the sky it samples");
}

/// Primary's own sampling of the sky follows the table with the clouds in: the distribution is made
/// again from it, so a bounce ray is sent where the light is.
#[test]
fn the_skys_sampling_distribution_follows_the_table_under_clouds() {
    let camera = ground_view();
    let mut gpu = gpu(32, 18);
    gpu.render(&camera);
    let clear = gpu.read_sky_distribution();
    gpu.set_weather(overcast());
    gpu.render(&camera);
    let cloudy = gpu.read_sky_distribution();
    assert_ne!(clear, cloudy);
    let total = |d: &[f32]| d[d.len() - 1];
    assert!(total(&cloudy).is_finite() && total(&cloudy) > 0.0);
    // Each row's cumulative share ends at 1 on the table as it is.
    assert!((cloudy[31] - 1.0).abs() < 1e-5);
}

/// Where the fill's edge is, in metres along the shadow plane's right axis from the camera, for it to
/// run through the floor under the camera: the camera is 3.5 m over the floor (`view_at` adds 40 Voxels
/// to the height asked for), and the key light (40 degrees up, towards +z) has the plane's right axis
/// at (0.766, 0, -0.643), so the floor under the camera is 3.5 * 0.766 below the camera's own line.
const EDGE_THROUGH_THE_FLOOR_UNDER_THE_CAMERA: f32 = -2.68;

/// The ground with a hard-edged shadow across it (the fill's test pattern: a thick cloud from a line
/// on, `edge` metres from the camera), drawn the way the window draws a still view: upscaled, with
/// the history and `denoise`, `frames` frames.
fn edged_ground(denoise: Denoise, frames: usize) -> Image {
    let mut gpu = gpu(128, 72);
    gpu.set_denoise(denoise);
    gpu.set_weather(override_of(Regime::Cumulus));
    gpu.set_cloud_test_edge(Some((EDGE_THROUGH_THE_FLOOR_UNDER_THE_CAMERA, 8.0)));
    let camera = ground_view();
    let mut image = gpu.render_upscaled(&camera);
    for _ in 1..frames {
        image = gpu.render_upscaled(&camera);
    }
    image
}

/// The steepest step in brightness between neighbouring pixels (the luma of the 8-bit image): how
/// sharp the sharpest edge in it is.
fn steepest_edge(image: &Image) -> f32 {
    let luma = |x: u32, y: u32| {
        let at = ((y * image.width + x) * 4) as usize;
        let p = &image.rgba[at..at + 3];
        0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2])
    };
    let mut steepest = 0.0f32;
    for y in 0..image.height - 1 {
        for x in 0..image.width - 1 {
            steepest = steepest
                .max((luma(x + 1, y) - luma(x, y)).abs())
                .max((luma(x, y + 1) - luma(x, y)).abs());
        }
    }
    steepest
}

/// Re-recorded in the 1d look fix on lavapipe, again in round 8 (2026-12-17), and again in round 9:
/// the synthetic edge's scene is drawn under the cumulus Weather, so the changed cloud density and
/// lighting (one-octave weather, two-scale billows, rounded shoulder, widened light-density edge,
/// and in round 9 the height-varied weather, stronger gated billows and -0.38 soft ramp) moved the
/// background's values; the sharpest edge (asserted above the golden) is unchanged in kind, 45
/// against 44.
#[test]
fn the_denoiser_does_not_smear_a_cloud_shadows_edge() {
    let frames = SETTLED + 24;
    let denoised = edged_ground(Denoise::Full, frames);
    let raw = edged_ground(Denoise::Off, frames);
    let (smooth, sharp) = (steepest_edge(&denoised), steepest_edge(&raw));
    eprintln!("steepest step between pixels: denoised {smooth}, as drawn {sharp}");
    assert!(sharp > 30.0, "no edge in the picture: {sharp}");
    assert_ne!(denoised.rgba, raw.rgba, "the denoiser ran");
    assert!(
        smooth >= 0.75 * sharp,
        "the denoiser took the edge from {sharp} to {smooth}"
    );
    check_golden("clouds_shadow_edge_128x72.png", &denoised, &PRIMARY);
}

// ---- What the clouds take of which light (review of #336).

/// The side floor with a lid and four walls round it, closed, and a warm lamp on the floor under
/// the camera: the inside of `ground_view()`'s world is lit by the lamp and by nothing else (the
/// sun and the sky cannot get in). `lamp_on` false makes the lamp rock, to show what it lights.
fn lamp_room(lamp_on: bool) -> Scene {
    let table = materials::MaterialTable::built_in();
    let rock = Material(table.by_name("rock").unwrap().id);
    let lamp = Material(
        table
            .by_name(if lamp_on { "warm light" } else { "rock" })
            .unwrap()
            .id,
    );
    let mut store = BrickStore::new();
    let g = GROUND_LEVEL as i32;
    let (half, height) = (96, 140);
    for x in g - 3..g + height + 2 {
        for y in -half - 2..half + 2 {
            for z in -half - 2..half + 2 {
                let inside = (g..g + height).contains(&x)
                    && (-half..half).contains(&y)
                    && (-half..half).contains(&z);
                if !inside {
                    store.set(VoxelCoord([x, y, z]), Some(rock));
                }
            }
        }
    }
    for x in g..g + 3 {
        for y in -5..5 {
            for z in -5..5 {
                store.set(VoxelCoord([x, y, z]), Some(lamp));
            }
        }
    }
    Scene::new(&store, None)
}

/// The light at each pixel of `ground_view()` of `scene` under `weather` with `tier`, once the map has
/// been filled, and the optical depth that the map holds over the camera (NaN with no map).
fn light_in(
    scene: &Scene,
    tier: CloudTier,
    weather: Weather,
    sun_elevation_deg: f32,
) -> (Vec<f32>, f32) {
    let mut gpu =
        Offscreen::with_backend(Resolution::native(64, 36), scene, RtBackend::Compute).unwrap();
    gpu.set_ground_level(GROUND_LEVEL);
    gpu.set_local_sun(0.0, sun_elevation_deg.to_radians(), DEFAULT_ANGULAR_RADIUS);
    gpu.set_flat_ambient(false);
    gpu.set_cloud_tier(tier);
    gpu.set_weather(weather);
    frames(&mut gpu, &ground_view(), WARM);
    let od = if tier.shadow.is_some() {
        od_over_the_camera(&gpu)
    } else {
        f32::NAN
    };
    (pixel_light(&mut gpu), od)
}

/// Overcast takes the *sky's* light and the key light, and nothing else: a room that only a lamp
/// lights is as bright under a thick cloud as under a clear sky. (The sky's dimming was once applied
/// to everything the bounce gathers, so it took up to `SKY_DIM` of the lamp's light too, and again
/// from what the cache had been fed.)
#[test]
fn a_room_lit_by_a_lamp_is_as_bright_under_an_overcast_sky_as_with_no_cloud_shadows() {
    let (with_map, thick) = light_in(&lamp_room(true), CloudTier::FLOOR, overcast(), 40.0);
    let (without, _) = light_in(&lamp_room(true), no_shadows(), overcast(), 40.0);
    let (dark, _) = light_in(&lamp_room(false), no_shadows(), overcast(), 40.0);
    let (change, lamp) = (
        worst_difference(&without, &with_map),
        worst_difference(&without, &dark),
    );
    eprintln!(
        "lamp room: the clouds change the image by at most {change:.6} of its mean (od {thick:.2}); \
         the lamp itself changes it by {lamp:.3}"
    );
    assert!(thick > 5.0, "the clouds are thick over the room: {thick}");
    assert!(lamp > 0.05, "the lamp lights the room: {lamp}");
    assert!(
        change <= 1e-3,
        "the clouds took light from a room they cannot be seen from: {change}"
    );
}

/// On a night with no moon the key light falls back to the sun, below the horizon. The map holds
/// the clouds of the far, sunlit hemisphere for a place there, and they are nothing to it: the sky's
/// light is not dimmed by them (and the sun's weight there is 0).
#[test]
fn clouds_on_the_far_side_of_the_planet_do_not_dim_a_place_in_the_night() {
    let (with_map, thick) = light_in(&side_floor(), CloudTier::FLOOR, overcast(), -20.0);
    let (without, _) = light_in(&side_floor(), no_shadows(), overcast(), -20.0);
    let change = worst_difference(&without, &with_map);
    let glow = without.iter().sum::<f32>() / without.len() as f32;
    eprintln!(
        "night ground: the clouds change the image by at most {change:.6} of its mean {glow:.6} (od in the map {thick:.2})"
    );
    assert!(
        thick > 5.0,
        "the map holds the far clouds for the place, which is the fault's precondition: {thick}"
    );
    assert!(glow > 0.0, "the night has a glow: {glow}");
    assert!(
        change <= 1e-3,
        "clouds a Planet away dimmed the night: {change}"
    );
}

/// The real map, quantised, held to a golden: the `shadow_fill` march itself (the other golden's
/// edge is a synthetic one). One texel of each of the three things the lit image reads is a pixel:
/// red is the optical depth over the place (0..4), green is 1 under a cloud, blue the mean
/// extinction (0..0.01 per metre). The Weather is held (an override, at time
/// 0) and the tier pinned, so neither moves it.
///
/// Re-recorded in the 1d look fix on lavapipe (cover 0.45; 34 552 of 65 536 texels under a cloud,
/// 32 047 before), again in round 7 on merged main (34 516 texels, from the two-octave weather
/// field and the size-scaled billow erosion of the puffs), again in round 8 (32 670 texels: the
/// one-octave weather field, the puffs' rounded shoulder and dome, two-scale billows and the
/// widened light-density edge ramp), and again in round 9 (35 967 texels: the cumulus weather's
/// height term, stronger gated billows, -0.38 cumulus soft ramp and the towers' coarser weather
/// weights), and again in round 10 (#452: the cauliflower's erosion saturates, so no pit is deep
/// enough to be a hollow; recorded from the lavapipe run of CI). As the note above says, this map has always differed between lavapipe and
/// the 4090 beyond its tolerance.
#[test]
fn the_shadow_map_that_the_march_fills_matches_its_golden() {
    let mut gpu = gpu(64, 36);
    gpu.set_weather(Weather::Override(
        WeatherOverride::new(Regime::Cumulus).with_cover(0.45),
    ));
    frames(&mut gpu, &sky_view(), SETTLED + 2);
    let map = gpu.read_cloud_shadow_map().expect("a generation is live");
    let size = ShadowPlan::FLOOR.size as usize;
    assert_eq!(map[0].len(), size * size);
    let quantise = |v: f32, full: f32| (v / full * 255.0).round().clamp(0.0, 255.0) as u8;
    let mut rgba = Vec::with_capacity(size * size * 4);
    for texel in &map[0] {
        rgba.extend([
            quantise(texel[2], 4.0),
            quantise(texel[3], 1.0),
            quantise(texel[1], 0.01),
            255,
        ]);
    }
    let image = Image {
        width: size as u32,
        height: size as u32,
        rgba,
    };
    let covered = map[0].iter().filter(|t| t[3] > 0.5).count();
    eprintln!("{covered} of {} texels are under a cloud", size * size);
    assert!(
        covered > size * size / 20 && covered < size * size * 19 / 20,
        "the map has both cloud and gap: {covered}"
    );
    check_golden("clouds_shadow_map_256x256.png", &image, &PRIMARY);
}

// ---- Scaling: the density cache, the octaves, the extras and the controller (#337, slice 1c).

use render::cloud_cache::{self, CachePlan};
use render::cloud_control::{self, CloudQuality};
use render::clouds::{Counters, Extras};

/// A big machine for the controller's tests: its ladder has all thirteen rungs.
fn big_machine() -> machine::Profile {
    machine::Profile {
        threads: 16,
        memory: 32 * machine::GIB,
        video_memory: None,
        ray_queries: true,
    }
}

/// `n` frames of the sky from the same place, each told to the controller as a quarter of a second
/// long and as costing `load_ms`: a synthetic load, so that a minute of the controller's time is a
/// few dozen frames of a small picture.
fn under_load(gpu: &mut Offscreen, n: usize, load_ms: f64) {
    gpu.set_cloud_synthetic(Some(load_ms), Some(0.25));
    for _ in 0..n {
        gpu.render(&sky_view());
    }
}

/// A device whose tier nobody pinned: the controller's.
fn unpinned_gpu(width: u32, height: u32) -> Offscreen {
    let mut gpu = Offscreen::with_backend(
        Resolution::native(width, height),
        &side_floor(),
        RtBackend::Compute,
    )
    .unwrap();
    gpu.set_ground_level(GROUND_LEVEL);
    gpu.set_local_sun(0.0, 40f32.to_radians(), DEFAULT_ANGULAR_RADIUS);
    gpu
}

/// A big machine (whatever this one is), drawing at the controller's tier.
fn adaptive_gpu(width: u32, height: u32) -> Offscreen {
    let mut gpu = unpinned_gpu(width, height);
    gpu.set_cloud_profile(Some(big_machine()));
    gpu.set_weather(override_of(Regime::Cumulus));
    gpu
}

#[test]
fn a_pinned_tier_draws_the_same_frame_whatever_the_load_and_the_cap() {
    let render = |load: Option<f64>, quality: CloudQuality| {
        let mut gpu = gpu(WIDTH / 2, HEIGHT / 2);
        gpu.set_cloud_profile(Some(big_machine()));
        gpu.set_cloud_quality(quality);
        gpu.set_weather(override_of(Regime::Cumulus));
        gpu.set_cloud_synthetic(load, Some(0.25));
        let rung = gpu.cloud_status().rung;
        let image = frames(&mut gpu, &sky_view(), FRAMES);
        // The pin is the floor, and the controller was never asked.
        assert_eq!(gpu.cloud_tier(), CloudTier::FLOOR);
        assert_eq!(
            gpu.cloud_status().rung,
            rung,
            "a pinned tier does not feed the controller"
        );
        image
    };
    let calm = render(None, CloudQuality::Auto);
    // A load that sends an unpinned machine to the floor, and a cap under the pin: the bytes are the same.
    assert_eq!(render(Some(1.0e6), CloudQuality::Auto).rgba, calm.rgba);
    assert_eq!(render(Some(0.0), CloudQuality::Low).rgba, calm.rgba);
}

#[test]
fn a_heavy_synthetic_load_takes_the_unpinned_clouds_to_the_floor_and_they_still_draw() {
    let mut gpu = adaptive_gpu(64, 36);
    gpu.set_cloud_counters(true);
    // Not pinned: the controller's tier, which starts at the Medium rung of a big machine's ladder
    // (half resolution, one octave) and not at its ceiling.
    let ladder = cloud_control::ladder_for_machine(&big_machine(), true);
    let medium = CloudQuality::Medium.top(&ladder);
    assert_eq!(gpu.cloud_tier(), ladder[medium]);
    let status = gpu.cloud_status();
    assert_eq!((status.rung, status.top), (medium, ladder.len() - 1));
    assert!(status.top >= 10, "{}", status.top);
    under_load(&mut gpu, 3 * 4 + 8, 100.0);
    let status = gpu.cloud_status();
    eprintln!("after a heavy load: {status:?}");
    assert_eq!(status.rung, 0, "the floor");
    assert_eq!(gpu.cloud_tier(), CloudTier::FLOOR);
    // And it draws, with nothing not finite, with the memory of the floor.
    gpu.render(&sky_view());
    let c = gpu.read_cloud_counters().expect("counters");
    assert_eq!(c.raw[Counters::BAD], 0);
    assert!(c.raw[Counters::PIXELS] > 0);
    assert!(gpu.cloud_bytes() < 8 << 20, "{}", gpu.cloud_bytes());
    // A load that goes on and on holds it there.
    under_load(&mut gpu, 60, 100.0);
    assert_eq!(gpu.cloud_status().rung, 0);
}

#[test]
fn the_pin_to_the_machine_is_its_ceiling_whatever_the_controller_has_done_under_load() {
    // Look-dev and the showcase's capture pin the machine's tier after frames may have been drawn
    // unpinned: the pin is the ceiling the machine's profile gives, and not the rung the controller had
    // come down to under a load.
    let ceiling = CloudTier::for_machine_at(&big_machine(), true, (64, 36));
    assert_eq!(ceiling, CloudTier::for_machine(&big_machine(), true));
    let pinned_after = |load: Option<f64>| {
        let mut gpu = adaptive_gpu(64, 36);
        if let Some(load) = load {
            under_load(&mut gpu, 3 * 4 + 8, load);
            assert_eq!(gpu.cloud_status().rung, 0, "the load took it to the floor");
        }
        gpu.pin_cloud_tier_to_machine();
        gpu.cloud_tier()
    };
    assert_eq!(pinned_after(None), ceiling);
    assert_eq!(pinned_after(Some(100.0)), ceiling);
    // A tier that was pinned stays.
    let mut gpu = adaptive_gpu(64, 36);
    gpu.set_cloud_tier(CloudTier::FLOOR);
    gpu.pin_cloud_tier_to_machine();
    assert_eq!(gpu.cloud_tier(), CloudTier::FLOOR);
}

#[test]
fn a_view_the_full_resolution_does_not_fit_has_a_ceiling_that_does_and_the_images_are_counted() {
    // A card with 2 GiB gives the march's images 64 MiB (the floor of the budget), 4 GiB gives 128:
    // at 1920 x 1080 the full resolution is 111 MiB, which the second holds and the first does not.
    let card = |gib| machine::Profile {
        video_memory: Some(gib * machine::GIB),
        ..big_machine()
    };
    let ceiling_at = |gib, w, h| {
        let mut gpu = unpinned_gpu(w, h);
        gpu.set_cloud_profile(Some(card(gib)));
        gpu.cloud_ceiling()
    };
    assert_eq!(ceiling_at(4, 1920, 1080).block, 1);
    let half = ceiling_at(2, 1920, 1080);
    assert_eq!(half.block, 2);
    assert_eq!(
        CloudTier { block: 1, ..half }.octaves,
        CloudTier::CEILING.octaves,
        "only the resolution is given up"
    );
    // The images are 56 bytes a pixel at the full resolution, and the pass holds at least them.
    let mut gpu = gpu(WIDTH, HEIGHT);
    gpu.set_cloud_profile(Some(card(4)));
    gpu.set_weather(override_of(Regime::Cumulus));
    gpu.set_cloud_tier(CloudTier {
        block: 1,
        ..CloudTier::FLOOR
    });
    gpu.render(&sky_view());
    let images = render::clouds::march_image_bytes(1, (WIDTH, HEIGHT));
    assert_eq!(images, 56 * u64::from(WIDTH) * u64::from(HEIGHT));
    assert!(
        gpu.cloud_bytes() >= images,
        "{} < {images}",
        gpu.cloud_bytes()
    );
}

#[test]
fn a_light_load_takes_the_clouds_back_up_to_the_machines_ceiling() {
    let mut gpu = adaptive_gpu(64, 36);
    under_load(&mut gpu, 3 * 4 + 8, 100.0);
    assert_eq!(gpu.cloud_status().rung, 0);
    // The load goes: it climbs, and in the end is at the ceiling of the machine whose ladder it is.
    under_load(&mut gpu, 160, 0.01);
    let status = gpu.cloud_status();
    eprintln!("after a light load: {status:?}");
    assert_eq!(status.rung, status.top);
    assert_eq!(
        gpu.cloud_tier(),
        CloudTier::for_machine(&big_machine(), true)
    );
    // The player's cap holds it under that: Medium is half resolution with one octave.
    gpu.set_cloud_quality(CloudQuality::Medium);
    assert_eq!(gpu.cloud_quality(), CloudQuality::Medium);
    let tier = gpu.cloud_tier();
    assert_eq!((tier.block, tier.octaves), (2, 1));
    under_load(&mut gpu, 60, 0.01);
    assert_eq!(
        gpu.cloud_tier(),
        tier,
        "the light load does not take it past the cap"
    );
}

#[test]
fn the_low_end_ladder_is_the_floor_alone_and_never_fails_under_any_load() {
    let mut gpu = unpinned_gpu(WIDTH / 2, HEIGHT / 2);
    gpu.set_cloud_profile(Some(machine::Profile::LOW_END));
    gpu.set_weather(override_of(Regime::Tower));
    gpu.set_cloud_counters(true);
    assert_eq!(gpu.cloud_status().rungs, 1);
    for load in [1.0e6, 0.0, 100.0] {
        under_load(&mut gpu, 20, load);
        assert_eq!(gpu.cloud_tier(), CloudTier::FLOOR, "load {load}");
        let c = gpu.read_cloud_counters().expect("counters");
        assert_eq!(c.raw[Counters::BAD], 0);
    }
    // The floor's memory: no cache, a 256² shadow map (2 MiB), the noise and the images.
    assert!(gpu.cloud_cache_stats().is_none());
    assert!(gpu.cloud_bytes() < 8 << 20, "{}", gpu.cloud_bytes());
}

/// A tier of the floor with `levels` of the density cache.
fn cached(levels: u32) -> CloudTier {
    CloudTier {
        cache_levels: levels,
        ..CloudTier::FLOOR
    }
}

/// The frames a generation of the cache takes, and one more for it to be read.
fn cache_frames(levels: u32) -> usize {
    let plan = CachePlan::of(levels).unwrap();
    plan.total_slabs().div_ceil(plan.slabs_per_frame()) as usize + 3
}

#[test]
fn the_cache_is_filled_over_frames_and_read_when_a_generation_is_whole_and_holds_the_memory_it_says()
 {
    for levels in 1..=3u32 {
        let plan = CachePlan::of(levels).unwrap();
        let mut gpu = gpu(32, 18);
        gpu.set_cloud_tier(cached(levels));
        gpu.set_weather(override_of(Regime::Cumulus));
        let mut first_live = None;
        let mut filled = 0;
        for frame in 0..cache_frames(levels) {
            gpu.render(&sky_view());
            let stats = gpu.cloud_cache_stats().expect("stats");
            assert_eq!(stats.plan, plan);
            assert!(
                stats.slabs > 0 && stats.slabs < stats.total_slabs,
                "{levels} levels, frame {frame}: {} of {} slabs: not spread over frames",
                stats.slabs,
                stats.total_slabs
            );
            if !stats.live && first_live.is_none() {
                filled += stats.slabs;
                assert!(
                    filled <= stats.total_slabs,
                    "a generation fills each slab once"
                );
            }
            if stats.live && first_live.is_none() {
                first_live = Some(frame);
            }
        }
        assert_eq!(
            first_live,
            Some(plan.total_slabs().div_ceil(plan.slabs_per_frame()) as usize),
            "{levels} levels: read from the frame after the last slab"
        );
        let stats = gpu.cloud_cache_stats().unwrap();
        assert_eq!(stats.bytes, plan.bytes());
        assert!(gpu.cloud_bytes() >= plan.bytes() && gpu.cloud_bytes() < 64 << 20);
        // The grid holds what it says: finite extinctions, some cloud and some gap, none past the
        // layer's own.
        let cells = gpu.read_cloud_cache().expect("a generation is live");
        assert_eq!(
            cells.len(),
            (cloud_cache::SIZE_XY * cloud_cache::SIZE_XY * cloud_cache::SIZE_Z * levels) as usize
        );
        assert!(
            cells
                .iter()
                .all(|v| v.is_finite() && (0.0..0.05).contains(v))
        );
        assert!(
            cells.iter().any(|&v| v > 1e-3),
            "{levels} levels: no cloud in the cache"
        );
        assert!(cells.contains(&0.0), "{levels} levels: no gap in the cache");
    }
}

#[test]
fn the_floor_has_no_cache_and_a_camera_far_from_the_clouds_fills_none() {
    let mut gpu = gpu(32, 18);
    gpu.set_weather(override_of(Regime::Cumulus));
    frames(&mut gpu, &sky_view(), 4);
    assert!(gpu.cloud_cache_stats().is_none(), "the floor has no cache");
    // A camera 400 km up is out of reach of every level: the schedule fills nothing, reads nothing.
    gpu.set_cloud_tier(cached(3));
    let high = view_at(400_000.0, -72.0);
    frames(&mut gpu, &high, cache_frames(3));
    let stats = gpu.cloud_cache_stats().expect("a cache plan");
    assert_eq!((stats.slabs, stats.live), (0, false));
    assert!(gpu.read_cloud_cache().is_none());
}

/// The counters of `n` frames of `camera` at `tier`, and the last frame.
fn counted_from(camera: &Camera, tier: CloudTier, n: usize) -> (render::clouds::Counters, Image) {
    let mut gpu = gpu(WIDTH, HEIGHT);
    gpu.set_cloud_tier(tier);
    gpu.set_weather(override_of(Regime::Cumulus));
    gpu.set_cloud_counters(true);
    let image = frames(&mut gpu, camera, n);
    (gpu.read_cloud_counters().expect("counters"), image)
}

/// From the ground, looking at the sky.
fn counted(tier: CloudTier, n: usize) -> (render::clouds::Counters, Image) {
    counted_from(&sky_view(), tier, n)
}

/// From inside the cumulus layer (a kilometre up, level), where the cloud is all about the camera:
/// the case the cache is for (the spike's gain was most, 30 to 41%, there).
fn inside_view() -> Camera {
    view_at(1000.0, 4.0)
}

#[test]
fn the_cache_serves_the_light_march_and_the_picture_is_the_functions_to_a_few_percent() {
    let n = cache_frames(3) + 8;
    let (plain, without) = counted_from(&inside_view(), CloudTier::FLOOR, n);
    let (served, with) = counted_from(&inside_view(), cached(3), n);
    let (hits, misses) = (
        served.raw[Counters::CACHE_HITS],
        served.raw[Counters::CACHE_MISSES],
    );
    eprintln!(
        "cache hits {hits}, misses {misses}; plain {:?}; {} of {} pixels differ by more than two levels",
        &plain.raw[Counters::CACHE_HITS..=Counters::CACHE_MISSES],
        differing(&with, &without),
        WIDTH * HEIGHT
    );
    // The floor has no cache: every sample is a miss. With the cache most are served.
    assert_eq!(plain.raw[Counters::CACHE_HITS], 0);
    assert!(plain.raw[Counters::CACHE_MISSES] > 0);
    assert!(hits > 0, "the cache served no sample");
    assert!(hits > misses / 4, "{hits} hits against {misses} misses");
    assert_eq!(served.raw[Counters::BAD], 0);
    // The cache is the function, blended: the pictures are close. (The mean of the difference, in
    // levels of 255, over the whole image.)
    let mean: f64 = with
        .rgba
        .iter()
        .zip(&without.rgba)
        .map(|(a, b)| f64::from(a.abs_diff(*b)))
        .sum::<f64>()
        / with.rgba.len() as f64;
    eprintln!("mean difference {mean:.3} levels");
    assert!(
        mean < 3.0,
        "the cache moves the picture by {mean} levels on average"
    );
}

fn changed(weather: Weather, change: impl Fn(WeatherOverride) -> WeatherOverride) -> Weather {
    match weather {
        Weather::Override(o) => Weather::Override(change(o)),
        other => other,
    }
}

/// The density cache's cells and the shadow map's finest cascade's optical depths, after `n` frames
/// of `weather` (the view from inside the layer).
fn caches_after(gpu: &mut Offscreen, weather: Weather, n: usize) -> (Vec<f32>, Vec<f32>) {
    gpu.set_weather(weather);
    frames(gpu, &inside_view(), n);
    let cache = gpu.read_cloud_cache().expect("a live cache");
    let shadow = gpu.read_cloud_shadow_map().expect("a live shadow map")[0]
        .iter()
        .map(|t| t[2])
        .collect();
    (cache, shadow)
}

#[test]
fn a_scrub_of_time_a_cycled_wind_or_a_nudged_cover_does_not_read_the_old_clouds_from_the_caches() {
    // The density cache and the shadow map are filled over frames and read for as long as a
    // generation takes: a Weather that changes under them must not be drawn with the old clouds in
    // them. The frame after a change reads no cache (the density function is read), and the caches
    // that are whole again some frames later are the new Weather's, cell for cell, as a run that
    // began with it has.
    let n = cache_frames(3) + 2 * 8 + 4;
    // (At time 0 the drift is nothing whatever the wind: a minute in.)
    let base = changed(override_of(Regime::Cumulus), |o| o.at_time(60.0));
    let changes: [(&str, Weather); 3] = [
        ("a scrub", changed(base, |o| o.at_time(600.0))),
        (
            "the next wind",
            changed(base, |o| o.with_wind([25.0, 0.0, 12.0])),
        ),
        ("a nudged cover", changed(base, |o| o.with_cover(0.7))),
    ];
    let fresh = |weather| {
        let mut gpu = gpu(32, 18);
        gpu.set_cloud_tier(cached(3));
        caches_after(&mut gpu, weather, n)
    };
    let (old_cache, old_shadow) = fresh(base);
    for (name, then) in changes {
        let mut gpu = gpu(32, 18);
        gpu.set_cloud_tier(cached(3));
        caches_after(&mut gpu, base, n);
        gpu.set_weather(then);
        gpu.render(&inside_view());
        let live = gpu.cloud_cache_stats().expect("a cache").live;
        assert!(
            !live,
            "{name}: the frame after the change reads the old cache"
        );
        assert!(
            gpu.read_cloud_shadow_map().is_none(),
            "{name}: the frame after the change reads the old shadow map"
        );
        let (cache, shadow) = caches_after(&mut gpu, then, n);
        let (want_cache, want_shadow) = fresh(then);
        let off = |a: &[f32], b: &[f32]| {
            a.iter()
                .zip(b)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f32::max)
        };
        eprintln!(
            "{name}: the cache differs from a fresh run's by {}, the old sky's by {}",
            off(&cache, &want_cache),
            off(&cache, &old_cache)
        );
        assert!(off(&cache, &want_cache) <= 1e-6, "{name}: the cache");
        assert!(off(&shadow, &want_shadow) <= 1e-3, "{name}: the shadow map");
        assert!(
            off(&cache, &old_cache) > 1e-3 && off(&shadow, &old_shadow) > 1e-3,
            "{name}: the change is no change"
        );
    }
}

/// How far a run with the density cache is from the density function's, under a Weather that has
/// drifted all along: see [`cache_off_in`].
#[derive(Debug)]
struct CacheOff {
    /// The sum of the picture's differences (linear light), as a share of the function's sum.
    picture: f64,
    /// The same of the optical depths of the shadow map's finest cascade.
    shadow_map: f64,
    /// How much lighter (above 0) or darker the cached picture is than the function's, as a whole.
    picture_bias: f64,
}

/// An overcast deck under `wind`, seen from above it, with three levels of cache and with none.
fn cache_off_in(wind: [f32; 3]) -> CacheOff {
    let n = cache_frames(3) + 2 * 8 + 4;
    let view = view_at(1500.0, 3.0);
    // The picture in linear light, and the optical depths of the shadow map's finest cascade.
    let run = |tier: CloudTier| {
        let mut gpu = gpu(WIDTH, HEIGHT);
        gpu.set_cloud_tier(tier);
        for i in 0..n {
            gpu.set_weather(Weather::Override(
                WeatherOverride::new(Regime::Deck)
                    .with_cover(0.9)
                    .with_wind(wind)
                    .at_time(i as f64 * 0.4),
            ));
            gpu.render(&view);
        }
        let light: Vec<f64> = (gpu.read_hdr_and_bloom().0.2.iter())
            .map(|c| f64::from(0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]))
            .collect();
        let depths: Vec<f64> = gpu.read_cloud_shadow_map().expect("live")[0]
            .iter()
            .map(|t| f64::from(t[2]))
            .collect();
        (light, depths)
    };
    let (served, plain) = (run(cached(3)), run(CloudTier::FLOOR));
    let sum = |plain: &[f64]| {
        let total: f64 = plain.iter().sum();
        assert!(total > 100.0, "nothing to compare: {total}");
        total
    };
    // How far the cached run is from the function's, as a share of the function's sum.
    let off = |served: &[f64], plain: &[f64]| {
        served
            .iter()
            .zip(plain)
            .map(|(a, b)| (a - b).abs())
            .sum::<f64>()
            / sum(plain)
    };
    CacheOff {
        picture: off(&served.0, &plain.0),
        shadow_map: off(&served.1, &plain.1),
        picture_bias: served.0.iter().sum::<f64>() / sum(&plain.0) - 1.0,
    }
}

#[test]
fn a_cache_that_is_read_in_a_gale_is_still_the_functions_picture() {
    // 10 m of drift a frame or more, so a generation read 8 to 16 frames after it was filled is
    // well over 80 m behind: several cells of the coarse levels, were the lookup not moved by the
    // drift (`drift_since`, unit-tested in `clouds.rs`). The cache is an approximation of its own,
    // which clear air shows (some 4% of the picture's linear light here, in still air too), so a
    // gale is held to what the same cache does in still air, and not to a count of display levels.
    let still = cache_off_in([0.0; 3]);
    // The camera's up is +x: this gale's x lifts the clouds through their layer as it blows.
    let gale = cache_off_in([25.0, 0.0, 12.0]);
    // Level at the camera, and hard: the shadow map, which reads the cache all along the light's
    // way, shows a lookup that was not moved by the drift (at five times its still-air distance).
    let level = cache_off_in([0.0, 100.0, 48.0]);
    eprintln!("the cache off the function: still {still:?}, gale {gale:?}, level gale {level:?}");
    assert!(
        still.picture > 0.0 && still.shadow_map > 0.0,
        "the cache was not read"
    );
    // By the sign and not the size of the difference: the cache darkens this picture in still air,
    // and a cache read at the wrong height reads thinner cloud, which cancels that and comes out
    // closer in size while it is further off (#492).
    assert!(
        (gale.picture_bias - still.picture_bias).abs() < 0.25 * still.picture_bias.abs(),
        "a gale makes the cached picture {} lighter than the function's, still air {}",
        gale.picture_bias,
        still.picture_bias
    );
    assert!(
        level.shadow_map < 3.0 * still.shadow_map,
        "in a gale the cache moves the optical depths by {} of their sum, in still air by {}",
        level.shadow_map,
        still.shadow_map
    );
}

#[test]
fn a_cache_that_is_read_in_a_wind_that_blows_up_or_down_reads_each_places_own_height() {
    // The drift moves the clouds' noise and not their layers (`layer_ext` takes a place's height
    // from the place itself), so the cache is read at the place's own height, toward where its
    // noise was. Read at the height of where the noise was, a wind that is vertical at the camera
    // reads the cloud above or below (#492). The noise itself moves up or down with such a wind,
    // which a read at the same height cannot follow, so the shadow map is held near a level wind's
    // of the same speed, not at it.
    let still = cache_off_in([0.0; 3]);
    let level = cache_off_in([0.0, 100.0, 48.0]);
    // The camera's up is +x; 111 m/s, as fast as the level wind.
    let up = cache_off_in([111.0, 0.0, 0.0]);
    let down = cache_off_in([-111.0, 0.0, 0.0]);
    eprintln!(
        "the cache off the function: still {still:?}, level {level:?}, up {up:?}, down {down:?}"
    );
    for (name, wind) in [("up", up), ("down", down)] {
        assert!(
            wind.shadow_map < 4.0 * level.shadow_map,
            "a wind {name} moves the optical depths by {} of their sum, a level one by {}",
            wind.shadow_map,
            level.shadow_map
        );
        // (By the sign as well as the size: a cache read at the wrong height makes the picture
        // lighter in one wind and much darker in the other.)
        assert!(
            (wind.picture_bias - still.picture_bias).abs() < 0.5 * still.picture_bias.abs(),
            "a wind {name} makes the cached picture {} lighter than the function's, still air {}",
            wind.picture_bias,
            still.picture_bias
        );
    }
}

/// The optical depths of the shadow map's finest cascade under `tier`, with the cache live well before
/// the generation that is read was begun (so that the fill read it where it holds a place).
fn shadow_depths(tier: CloudTier) -> Vec<f32> {
    let mut gpu = gpu(32, 18);
    gpu.set_cloud_tier(tier);
    gpu.set_weather(override_of(Regime::Cumulus));
    frames(&mut gpu, &inside_view(), cache_frames(3) + 2 * 8 + 4);
    gpu.read_cloud_shadow_map().expect("live")[0]
        .iter()
        .map(|t| t[2])
        .collect()
}

#[test]
fn the_cache_holds_the_density_function_so_the_shadow_map_it_fills_is_the_functions() {
    let plain = shadow_depths(CloudTier::FLOOR);
    let served = shadow_depths(cached(3));
    let total: f64 = plain.iter().map(|&v| f64::from(v)).sum();
    let moved: f64 = plain
        .iter()
        .zip(&served)
        .map(|(a, b)| f64::from((a - b).abs()))
        .sum();
    let differing = plain.iter().zip(&served).filter(|(a, b)| a != b).count();
    eprintln!(
        "shadow map: total optical depth {total:.1}, moved by {moved:.2} ({:.2}%), {differing} of {} texels differ",
        100.0 * moved / total,
        plain.len()
    );
    assert!(total > 100.0, "no cloud in the map: {total}");
    assert!(differing > 0, "the fill did not read the cache");
    assert!(
        moved < 0.05 * total,
        "the cache moves the optical depths by {:.1}% of their sum",
        100.0 * moved / total
    );
}

#[test]
fn octaves_the_extras_and_the_resolution_each_change_the_picture_and_stay_finite() {
    let n = 16;
    let (floor_counters, floor) = counted(CloudTier::FLOOR, n);
    assert_eq!(floor_counters.raw[Counters::BAD], 0);
    let variants = [
        (
            "two octaves",
            CloudTier {
                octaves: 2,
                ..CloudTier::FLOOR
            },
        ),
        (
            "three octaves",
            CloudTier {
                octaves: 3,
                ..CloudTier::FLOOR
            },
        ),
        (
            "ground bounce",
            CloudTier {
                extras: Extras {
                    ground_bounce: true,
                    ..Extras::NONE
                },
                ..CloudTier::FLOOR
            },
        ),
        (
            "half resolution",
            CloudTier {
                block: 2,
                ..CloudTier::FLOOR
            },
        ),
        (
            "full resolution",
            CloudTier {
                block: 1,
                ..CloudTier::FLOOR
            },
        ),
    ];
    for (name, tier) in variants {
        let (c, image) = counted(tier, n);
        assert_eq!(
            c.raw[Counters::BAD],
            0,
            "{name} marched a radiance that was not finite"
        );
        assert!(c.raw[Counters::CLOUD_PIXELS] > 0, "{name}");
        assert_ne!(image.rgba, floor.rgba, "{name} draws the floor's picture");
        eprintln!(
            "{name}: {} of {} pixels differ from the floor's",
            differing(&image, &floor),
            WIDTH * HEIGHT
        );
    }
}

/// A look whose air is thick all the way up (a dense Mie haze over 3 km, far past the game's
/// clear air): the only air in which the cloud's samples are at different transmittances.
fn murky_look() -> render::look::Look {
    let mut air = render::atmosphere::Atmosphere::PHYSICAL;
    air.mie_scattering = [3.0e-4; 3];
    air.mie_absorption = [3.0e-5; 3];
    air.mie_height = 3000.0;
    render::look::Look {
        atmosphere: Some(air),
        ..render::look::Look::PHYSICAL
    }
}

#[test]
fn the_per_step_transmittance_changes_the_picture_where_the_air_is_thick() {
    // In clear air every sample of a cloud kilometres away is at nearly the same transmittance as
    // the cloud's front, so the extra hardly shows. In air that is thick up to the clouds it does.
    let draw = |step_transmittance: bool| {
        let mut gpu = gpu(WIDTH, HEIGHT);
        gpu.set_look(murky_look());
        gpu.set_cloud_tier(CloudTier {
            extras: Extras {
                step_transmittance,
                ..Extras::NONE
            },
            ..CloudTier::FLOOR
        });
        gpu.set_weather(override_of(Regime::Cumulus));
        gpu.set_cloud_counters(true);
        let image = frames(&mut gpu, &inside_view(), 16);
        (gpu.read_cloud_counters().expect("counters"), image)
    };
    let (floor_counters, floor) = draw(false);
    let (counters, image) = draw(true);
    assert_eq!(counters.raw[Counters::BAD], 0, "not finite");
    assert!(counters.raw[Counters::CLOUD_PIXELS] > 0);
    assert_eq!(
        counters.raw[Counters::CLOUD_PIXELS],
        floor_counters.raw[Counters::CLOUD_PIXELS],
        "the extra moves the clouds, not the light"
    );
    assert_ne!(
        image.rgba, floor.rgba,
        "per-step transmittance draws the floor's picture"
    );
    eprintln!(
        "per-step transmittance: {} of {} pixels differ from the floor's by more than two levels",
        differing(&image, &floor),
        WIDTH * HEIGHT
    );
}

#[test]
fn the_third_octave_costs_more_steps_of_detail_not_more_rays() {
    // The octaves are the light's and the density's detail, not the march's: the same rays.
    let (one, _) = counted(CloudTier::FLOOR, 16);
    let (three, _) = counted(
        CloudTier {
            octaves: 3,
            ..CloudTier::FLOOR
        },
        16,
    );
    assert_eq!(one.raw[Counters::PIXELS], three.raw[Counters::PIXELS]);
}

#[test]
fn a_pinned_tier_with_every_feature_is_deterministic() {
    let n = cache_frames(3) + 6;
    let (_, a) = counted(CloudTier::CEILING, n);
    let (_, b) = counted(CloudTier::CEILING, n);
    assert_eq!(
        a.rgba, b.rgba,
        "a pinned ceiling draws the same frames every time"
    );
}

#[test]
fn the_budget_the_controller_holds_is_eight_percent_of_the_frame_at_the_target_rate() {
    let mut gpu = gpu(16, 9);
    gpu.set_weather(override_of(Regime::Cumulus));
    gpu.render(&sky_view());
    let at_60 = gpu.cloud_status().budget_ms;
    assert!((at_60 - 1.333).abs() < 0.01, "{at_60}");
    gpu.set_cloud_target_hz(144.0);
    assert!((gpu.cloud_status().budget_ms - cloud_control::budget_ms(144.0)).abs() < 1e-9);
}

// ---- The look (#338, slice 1d).

/// A camera `height_m` over sea level above the direction `dir` (a unit vector from the Planet's centre),
/// looking nearly straight down (at the layers, the footprint of the view being a few kilometres).
fn looking_down_from(dir: [f64; 3], height_m: f64) -> Camera {
    let mut camera = Camera::looking_at([0.5, 40.0, 0.5], [100.0, 40.0, 0.5]);
    let r = GROUND_LEVEL + height_m * 20.0;
    camera.position = dir.map(|c| c * r);
    camera.carry_up(dir);
    camera.pitch = -80f64.to_radians();
    camera.fov_y = 70f64.to_radians();
    camera
}

/// The share of the ground, seen from above, that a layer's clouds stand over, over places spread over the
/// Planet (a view of a few kilometres sees one cloud's worth of a field whose clouds are that size; the
/// cover is a statistic of many).
fn sky_cover(gpu: &mut Offscreen, regime: Regime, cover: f32, height_m: f64) -> f64 {
    gpu.set_weather(Weather::Override(
        WeatherOverride::new(regime).with_cover(cover),
    ));
    gpu.set_cloud_counters(true);
    let (mut covered, mut seen) = (0u64, 0u64);
    // A spiral of places over a belt of the Planet, tens of kilometres apart.
    for k in 0..192u32 {
        let a = f64::from(k) * 2.399963;
        let lat = (f64::from(k) / 191.0 - 0.5) * 1.2;
        let dir = [lat.cos() * a.cos(), lat.sin(), lat.cos() * a.sin()];
        let camera = looking_down_from(dir, height_m);
        gpu.render(&camera);
        gpu.render(&camera);
        let c = gpu.read_cloud_counters().expect("counters");
        covered += u64::from(c.raw[Counters::CLOUD_PIXELS]);
        seen += u64::from(c.raw[Counters::PIXELS]);
    }
    covered as f64 / seen as f64
}

#[test]
fn cover_is_the_share_of_the_ground_the_clouds_stand_over() {
    // The cover says how much of the sky is cloud: a cumulus field of cover 0.2 is mostly open sky, one of 0.7
    // is mostly cloud (before 1d the field was so stretched that a cover of 0.42 clouded a tenth of a layer).
    // Seen from 4 km, above the cumulus layer, looking down.
    let mut gpu = gpu(WIDTH, HEIGHT);
    let measured: Vec<(f32, f64)> = [0.0f32, 0.2, 0.42, 0.7]
        .iter()
        .map(|&c| (c, sky_cover(&mut gpu, Regime::Cumulus, c, 4000.0)))
        .collect();
    for (cover, share) in &measured {
        eprintln!("cumulus cover {cover}: {:.3} of the ground clouded", share);
    }
    assert_eq!(measured[0].1, 0.0, "a cover of 0 is a clear sky");
    for (cover, share) in &measured {
        assert!(
            (share - f64::from(*cover)).abs() < 0.12,
            "a cover of {cover} clouds {share:.3} of the ground"
        );
    }
    assert!(measured.windows(2).all(|w| w[0].1 < w[1].1), "{measured:?}");
}

#[test]
fn the_share_of_towers_and_decks_rises_with_their_cover_and_is_measured() {
    // The towers (a 6.5 km layer, seen from above it) and the deck (seen between it and its cirrus).
    let mut gpu = gpu(WIDTH, HEIGHT);
    for (regime, height_m) in [(Regime::Tower, 8000.0), (Regime::Deck, 3000.0)] {
        let measured: Vec<(f32, f64)> = [0.0f32, 0.3, 0.6, 0.9]
            .iter()
            .map(|&c| (c, sky_cover(&mut gpu, regime, c, height_m)))
            .collect();
        for (cover, share) in &measured {
            eprintln!("{regime:?} cover {cover}: {share:.3} of the ground clouded");
        }
        // The deck regime's other layer, a cirrus sheet of a fixed cover (0.55), is probably in the view: the floor of
        // 0.26 that its share has at a cover of 0. The towers' shares are over their covers (the anvil's flare is
        // wider than the stem under it): only the cumulus meets the definition (docs/clouds.md).
        if regime == Regime::Tower {
            assert_eq!(measured[0].1, 0.0, "a cover of 0 is a clear sky");
        }
        assert!(
            measured.windows(2).all(|w| w[0].1 < w[1].1),
            "{regime:?}: {measured:?}"
        );
    }
}

#[test]
fn a_ray_along_the_horizon_takes_no_more_steps_than_the_bound() {
    // The worst ray of a cumulus sky is one along the horizon, through tens of kilometres of the layer.
    let mut gpu = gpu(WIDTH, HEIGHT);
    gpu.set_cloud_counters(true);
    gpu.set_weather(override_of(Regime::Cumulus));
    let camera = view_at(0.0, 0.5);
    frames(&mut gpu, &camera, FRAMES);
    let c = gpu.read_cloud_counters().expect("counters");
    let worst = c.raw[Counters::STEPS_MAX];
    eprintln!(
        "cumulus-horizon: {worst} steps in the worst ray, {:?} a ray on the mean",
        c.steps_per_ray()
    );
    assert!(
        worst > 0 && worst <= steps_bound(CloudTier::FLOOR),
        "{worst}"
    );
}

#[test]
fn a_reset_makes_the_next_frame_of_its_own_time_whole_generations_and_all() {
    let camera = sky_view();
    let mut fresh = gpu(32, 18);
    let mut gpu = gpu(64, 36);
    gpu.set_weather(override_of(Regime::Cumulus));
    // Without a reset the first generation of the shadow map is filled over frames, and none is read yet.
    gpu.render(&camera);
    assert!(gpu.read_cloud_shadow_map().is_none(), "filled over frames");
    frames(&mut gpu, &camera, SETTLED + 2);
    let settled = gpu.read_cloud_shadow_map().expect("a generation is live");
    // Frames elsewhere (the generations are of that place), then a reset: the next frame has the whole
    // map of its own place, the one that an undisturbed run had.
    let mut away = view_at(0.0, 14.0);
    away.position[1] += 20_000.0 * 20.0;
    frames(&mut gpu, &away, SETTLED + 2);
    gpu.reset_accumulation();
    gpu.render(&camera);
    let after = gpu
        .read_cloud_shadow_map()
        .expect("the reset frame filled a whole generation and read it");
    assert_eq!(
        after, settled,
        "the map of the frame after a reset is the settled one"
    );
    // The density cache too: its whole generation is filled and read in the reset frame, and it is the
    // one a fresh run fills, not the one of the frames before.
    let tier = cached(3);
    let plan = CachePlan::of(tier.cache_levels).expect("a cache plan");
    fresh.set_cloud_tier(tier);
    fresh.set_weather(override_of(Regime::Cumulus));
    fresh.reset_accumulation();
    fresh.render(&camera);
    let want = fresh.read_cloud_cache().expect("the reset frame's cache");
    let want_stats = fresh.cloud_cache_stats().expect("stats");
    assert!(want_stats.live, "the reset frame reads its cache");
    assert_eq!(want_stats.slabs, plan.total_slabs());
    gpu.set_cloud_tier(tier);
    frames(&mut gpu, &camera, cache_frames(3));
    let before = gpu.read_cloud_cache().expect("a live cache");
    let off = |a: &[f32], b: &[f32]| {
        a.iter()
            .zip(b)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max)
    };
    assert!(off(&before, &want) <= 1e-6, "the cache differs from fresh");
    frames(&mut gpu, &away, cache_frames(3));
    gpu.reset_accumulation();
    gpu.render(&camera);
    let stats = gpu.cloud_cache_stats().expect("stats");
    assert!(stats.live, "the reset frame reads its cache");
    assert_eq!(stats.slabs, plan.total_slabs());
    let after = gpu.read_cloud_cache().expect("the reset frame's cache");
    assert!(
        off(&after, &want) <= 1e-6,
        "the reset frame's cache is not the fresh run's"
    );
}

// ---- The falls' mist (#371, docs/water.md "Falls").

/// A great fall's foot on the floor ahead of `look_at_the_floor`, as the client gathers it: in
/// Voxels in the Planet's frame (the floor's top face is at x = GROUND_LEVEL).
fn foot_ahead() -> FallFoot {
    FallFoot {
        at: [GROUND_LEVEL, 40.0, 0.0],
        coord: BrickCoord([0, 0, 0]),
        size: brick_store::MIST_SIZE,
        drop_m: brick_store::GREAT_FALL_DROP_M as f32,
        fade: 1.0,
    }
}

/// Looking down at the floor from 2 m up, at the place `foot_ahead` is.
fn floor_view() -> Camera {
    view_at(0.0, -45.0)
}

#[test]
fn a_clear_sky_with_no_fall_near_runs_no_pass_and_a_fall_adds_mist() {
    let camera = floor_view();
    let mut gpu = gpu(WIDTH, HEIGHT);
    let clear = frames(&mut gpu, &camera, 4);
    assert_eq!(gpu.weather(), Weather::Clear);
    assert_eq!(
        gpu.cloud_bytes(),
        0,
        "a clear sky with no fall holds no pass"
    );
    assert!(
        gpu.timings().pass("clouds").is_none(),
        "the cloud pass ran with no fall near and a clear sky"
    );
    // A fall at the foot: the pass runs under the clear sky with only the mist in it.
    gpu.set_falls(&[foot_ahead()]);
    gpu.set_cloud_counters(true);
    let mist = frames(&mut gpu, &camera, FRAMES);
    let changed = differing(&mist, &clear);
    let counters = gpu.read_cloud_counters().expect("counters");
    let maxd = mist
        .rgba
        .iter()
        .zip(&clear.rgba)
        .map(|(&a, &b)| a.abs_diff(b))
        .max()
        .unwrap();
    eprintln!(
        "mist under a clear sky: {changed} of {} pixels differ, max {maxd}; counters {:?}",
        WIDTH * HEIGHT,
        counters.raw
    );
    assert!(
        changed > (WIDTH * HEIGHT) as usize / 100,
        "the mist moved only {changed} pixels"
    );
    assert!(counters.raw[render::clouds::Counters::PIXELS] > 0);
    assert_eq!(counters.raw[render::clouds::Counters::BAD], 0);
    assert!(
        gpu.timings().pass("clouds").is_some(),
        "no clouds pass recorded"
    );
    assert!(gpu.cloud_bytes() > 0, "the mist pass holds its images");
    // Away again: the pass does not run and the frame is the clear sky's, bit for bit.
    gpu.set_falls(&[]);
    let after = frames(&mut gpu, &camera, 4);
    assert_eq!(
        after.rgba, clear.rgba,
        "no fall near is the clear sky again"
    );
    assert_eq!(gpu.cloud_bytes(), 0);
}

/// The floor with a roof 12 m over it, wide enough that no sun ray from the mist of a fall 10 m
/// ahead gets past.
fn floor_under_a_roof() -> Scene {
    let mut store = BrickStore::new();
    let g = GROUND_LEVEL as i32;
    for (x, y, z) in [
        (g - 3..g, -96..96, -96..96),
        (g + 240..g + 242, -500..200, -300..300),
    ] {
        for x in x {
            for y in y.clone() {
                for z in z.clone() {
                    store.set(VoxelCoord([x, y, z]), Some(Material(1)));
                }
            }
        }
    }
    Scene::new(&store, None)
}

#[test]
fn the_mist_takes_the_lands_shadow() {
    // A fall 10 m ahead, seen against the sky. The roof in view moves the exposure a few levels, so
    // what is compared is what the mist adds to the sky behind it in each scene: in the sun it
    // brightens the sky, in the land's shadow it can only dim it.
    let camera = view_at(0.0, 0.0);
    let foot = FallFoot {
        at: [GROUND_LEVEL, -200.0, 0.0],
        ..foot_ahead()
    };
    let draw = |scene: &Scene| {
        let mut gpu = gpu(WIDTH, HEIGHT);
        gpu.set_scene(scene).unwrap();
        let clear = frames(&mut gpu, &camera, 4);
        gpu.set_falls(&[foot]);
        (clear, frames(&mut gpu, &camera, FRAMES))
    };
    let (open_clear, open) = draw(&side_floor());
    let (roofed_clear, roofed) = draw(&floor_under_a_roof());
    let light = |p: &[u8]| p[..3].iter().map(|&v| f64::from(v)).sum::<f64>() / 3.0;
    let (mut pixels, mut in_sun, mut in_shade) = (0u32, 0.0, 0.0);
    for i in (0..open.rgba.len()).step_by(4) {
        let p = i..i + 4;
        let behind = light(&open_clear.rgba[p.clone()]);
        let behind_roofed = light(&roofed_clear.rgba[p.clone()]);
        let added = light(&open.rgba[p.clone()]) - behind;
        if (behind - behind_roofed).abs() <= 12.0 && added > 2.0 {
            pixels += 1;
            in_sun += added;
            in_shade += light(&roofed.rgba[p]) - behind_roofed;
        }
    }
    let darker = (in_sun - in_shade) / f64::from(pixels.max(1));
    eprintln!("the mist in the land's shadow: {pixels} pixels, {darker:.1} levels darker");
    assert!(
        pixels > 200,
        "too little mist against the sky: {pixels} pixels"
    );
    assert!(
        darker > 3.0,
        "the mist ignores the land's shadow: {darker:.1} levels"
    );
}

#[test]
fn the_mist_only_pass_is_recorded_on_both_profiles() {
    for (name, profile, tier) in [
        ("low-end", machine::Profile::LOW_END, CloudTier::FLOOR),
        ("big", big_machine(), CloudTier::CEILING),
    ] {
        let mut gpu = gpu(64, 36);
        gpu.set_cloud_profile(Some(profile));
        gpu.set_cloud_tier(tier);
        gpu.set_falls(&[foot_ahead()]);
        gpu.set_cloud_counters(true);
        frames(&mut gpu, &floor_view(), 4);
        let counters = gpu.read_cloud_counters().expect("counters");
        let pass = gpu
            .timings()
            .pass("clouds")
            .unwrap_or_else(|| panic!("{name}: no clouds pass recorded"));
        eprintln!("{name}: clouds pass recorded; counters {:?}", counters.raw);
        assert!(!pass.name.is_empty(), "{name}: an empty pass name");
        assert!(counters.raw[render::clouds::Counters::PIXELS] > 0, "{name}");
        assert_eq!(counters.raw[render::clouds::Counters::BAD], 0, "{name}");
    }
}

#[test]
fn the_mist_is_the_same_at_a_held_water_time_and_moves_with_the_time_and_wind() {
    let camera = floor_view();
    let draw = |water_time: f64, wind: Option<[f32; 3]>| {
        let mut gpu = gpu(96, 54);
        gpu.set_water_time(water_time);
        gpu.set_water_wind(wind);
        gpu.set_falls(&[foot_ahead()]);
        frames(&mut gpu, &camera, 4)
    };
    let a = draw(0.0, None);
    let b = draw(0.0, None);
    assert_eq!(a.rgba, b.rgba, "the same held water time is the same mist");
    let later = draw(5.0, None);
    let windy = draw(5.0, Some([-17.0, 0.0, 11.0]));
    let raw = |x: &Image, y: &Image| {
        x.rgba
            .chunks(4)
            .zip(y.rgba.chunks(4))
            .filter(|(a, b)| a != b)
            .count()
    };
    assert!(
        raw(&a, &later) > 0,
        "the mist does not move with the water time"
    );
    assert!(
        raw(&later, &windy) > 0,
        "the mist does not move with the wind"
    );
}
