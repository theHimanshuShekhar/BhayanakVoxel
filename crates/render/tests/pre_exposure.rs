//! Pre-exposure (#488): the half-float images hold light times a power of two, so that moonlight
//! keeps its detail. Nothing that is seen may depend on the power: these hold the same frames at
//! different ones side by side (`Offscreen::pin_pre_exposure`; 0 stops is how the light was stored
//! before). Needs a Vulkan device (lavapipe in CI).

mod common;

use brick_store::{BrickStore, Material, VoxelCoord};
use materials::MaterialTable;
use render::atmosphere::{Atmosphere, NightFloor};
use render::camera_exposure::PRE_EXPOSURE_MAX_STOPS;
use render::sun::DEFAULT_ANGULAR_RADIUS;
use render::{
    Camera, CloudTier, DaySky, Denoise, GiReach, Image, Look, Offscreen, Regime, Resolution, Scene,
    Weather, WeatherOverride,
};

const SIZE: (u32, u32) = (160, 90);

/// The night with no Moon and no sun: what light there is, is the night sky's floor and what
/// glows.
fn night() -> DaySky {
    DaySky {
        time_of_day: 0.0,
        sun: [0.0, -1.0, 0.0],
        moon: [0.0, -1.0, 0.0],
        night: 1.0,
        stars: 0.0,
        moon_visible: 0.0,
        turn: 0.0,
        axis: [0.0, 0.0, 1.0],
    }
}

fn rock() -> Material {
    Material(MaterialTable::built_in().by_name("rock").unwrap().id)
}

fn luminance(p: &[f32; 3]) -> f32 {
    0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]
}

/// A flat floor under an open sky.
fn floor() -> Scene {
    let mut store = BrickStore::new();
    for x in -96..96 {
        for z in -96..96 {
            for y in -2..0 {
                store.set(VoxelCoord([x, y, z]), Some(rock()));
            }
        }
    }
    Scene::new(&store, None)
}

/// The linear light of a night whose sky is the Moon's strength (about 7e-6, fading to a tenth
/// of that overhead) times `brightness`, on the floor and in the sky above it, with the
/// pre-exposure held at `pin`; and the stops it was drawn at.
fn moonlit(brightness: f32, pin: Option<u32>) -> (Vec<f32>, u32) {
    let mut gpu = Offscreen::new(SIZE.0, SIZE.1, &floor()).unwrap();
    let level = 7e-6 * brightness;
    gpu.set_look(Look {
        atmosphere: Some(Atmosphere {
            // No light from below the horizon scattered into the night: the sky is the floor.
            sun_light: [0.0; 3],
            night_floor: NightFloor {
                horizon: [level; 3],
                zenith: [level / 10.0; 3],
            },
            ..Atmosphere::PHYSICAL
        }),
        ..Look::PHYSICAL
    });
    gpu.set_day_sky(night(), true);
    gpu.set_flat_ambient(false);
    gpu.set_gi_reach(GiReach::FLOOR);
    // The denoiser has absolute floors, which are not this ticket's and would not scale.
    gpu.set_denoise(Denoise::Off);
    gpu.pin_pre_exposure(pin);
    let camera = Camera::looking_at([0.0, 12.0, 60.0], [0.0, 16.0, -20.0]);
    for _ in 0..4 {
        gpu.render(&camera);
    }
    let ((_, _, hdr), _) = gpu.read_hdr_and_bloom();
    (
        hdr.iter().map(luminance).collect(),
        gpu.pre_exposure_stops(),
    )
}

/// `floor` with a roof over its middle, so that what is under it is lit mostly by light that has
/// bounced, which comes through the radiance cache.
fn roofed_floor() -> Scene {
    let mut store = BrickStore::new();
    for x in -96..96 {
        for z in -96..96 {
            for y in -2..0 {
                store.set(VoxelCoord([x, y, z]), Some(rock()));
            }
        }
    }
    for x in -48..48 {
        for z in -32..16 {
            store.set(VoxelCoord([x, 28, z]), Some(rock()));
        }
    }
    Scene::new(&store, None)
}

/// The linear light under [`roofed_floor`] of the night of `moonlit`, `brightness` times as
/// bright, through the radiance cache and the denoiser.
fn bounced_moonlight(brightness: f32, pin: Option<u32>) -> Vec<f32> {
    let mut gpu = Offscreen::new(SIZE.0, SIZE.1, &roofed_floor()).unwrap();
    let level = 7e-6 * brightness;
    gpu.set_look(Look {
        atmosphere: Some(Atmosphere {
            sun_light: [0.0; 3],
            night_floor: NightFloor {
                horizon: [level; 3],
                zenith: [level; 3],
            },
            ..Atmosphere::PHYSICAL
        }),
        ..Look::PHYSICAL
    });
    gpu.set_day_sky(night(), true);
    gpu.set_flat_ambient(false);
    gpu.set_gi_reach(GiReach::FLOOR);
    gpu.set_denoise(Denoise::Full);
    gpu.pin_pre_exposure(pin);
    let camera = Camera::looking_at([0.0, 12.0, 60.0], [0.0, 8.0, -20.0]);
    for _ in 0..16 {
        gpu.render(&camera);
    }
    let ((_, _, hdr), _) = gpu.read_hdr_and_bloom();
    hdr.iter().map(luminance).collect()
}

#[test]
fn bounced_moonlight_is_the_light_of_a_bright_night_scaled_down() {
    // The cache's step, the denoiser's floors and the half floats at two scales of light: the
    // night 2^20 times as bright is in the day's precision, the moonlit one in the night's.
    const UP: f32 = (1u32 << 20) as f32;
    let reference: Vec<f32> = bounced_moonlight(UP, Some(0))
        .iter()
        .map(|v| v / UP)
        .collect();
    let light = bounced_moonlight(1.0, None);
    let (mean, worst, brightness) = errors(&light, &reference);
    println!("bounced: error mean {mean:.5} worst {worst:.5} brightness {brightness:.5}");
    assert!(mean < 0.005, "the pixels are off by {mean} on the mean");
    assert!((brightness - 1.0).abs() < 0.005, "brightness {brightness}");
}

/// The mean and the greatest of the pixels' relative errors against `reference`, and the ratio
/// of the mean light to the reference's, over the pixels that the reference lights.
fn errors(light: &[f32], reference: &[f32]) -> (f32, f32, f32) {
    let (mut sum, mut worst, mut count) = (0.0_f64, 0.0_f32, 0u32);
    let (mut total, mut exact) = (0.0_f64, 0.0_f64);
    for (&a, &r) in light.iter().zip(reference) {
        if r <= 0.0 {
            continue;
        }
        let error = (a - r).abs() / r;
        sum += f64::from(error);
        worst = worst.max(error);
        count += 1;
        total += f64::from(a);
        exact += f64::from(r);
    }
    assert!(count > SIZE.0 * SIZE.1 / 2, "the night is lit: {count}");
    (
        (sum / f64::from(count)) as f32,
        worst,
        (total / exact) as f32,
    )
}

#[test]
fn moonlight_keeps_its_gradients_and_its_brightness() {
    // The reference: the same night 2^20 times as bright, which half floats hold to the last of
    // their 11 bits with no pre-exposure, taken back down in 32 bits.
    const UP: f32 = (1u32 << 20) as f32;
    let (bright, _) = moonlit(UP, Some(0));
    let reference: Vec<f32> = bright.iter().map(|v| v / UP).collect();

    let (light, stops) = moonlit(1.0, None);
    assert_eq!(
        stops, PRE_EXPOSURE_MAX_STOPS,
        "the night opens the camera all the way"
    );
    let (before, _) = moonlit(1.0, Some(0));

    let (mean, worst, brightness) = errors(&light, &reference);
    let (before_mean, before_worst, _) = errors(&before, &reference);
    println!(
        "pre-exposed: error mean {mean:.5} worst {worst:.5} brightness {brightness:.5}; \
         not: error mean {before_mean:.5} worst {before_worst:.5}"
    );
    assert!(worst < 0.004, "a pixel is off by {worst}");
    assert!((brightness - 1.0).abs() < 0.001, "brightness {brightness}");
    // The same checks on the light as it was stored before: it fails them.
    assert!(before_worst > 0.004, "not pre-exposed: {before_worst}");
    assert!(before_mean > 0.01, "not pre-exposed: {before_mean}");
}

/// The sea level of the cloud tests: the side of a 100 km Planet, where "up" is +x.
/// The clouds are sized in metres, and a smaller Planet has none.
const GROUND_LEVEL: f64 = 100_000.0 * 20.0;

/// Outdoors by day under cumulus: the sky's tables, the clouds and their history, the denoiser
/// and the upscaler all at work on a still view.
fn outdoors(pin: u32) -> (Offscreen, Camera) {
    let mut store = BrickStore::new();
    let g = GROUND_LEVEL as i32;
    for x in g - 3..g {
        for y in -96..96 {
            for z in -96..96 {
                store.set(VoxelCoord([x, y, z]), Some(rock()));
            }
        }
    }
    // A block in the sun's way, for a shadow and its bounce light.
    for x in g..g + 24 {
        for y in -8..8 {
            for z in 40..48 {
                store.set(VoxelCoord([x, y, z]), Some(rock()));
            }
        }
    }
    let resolution = Resolution {
        internal: (SIZE.0 / 2, SIZE.1 / 2),
        output: SIZE,
    };
    let mut gpu = Offscreen::with_resolution(resolution, &Scene::new(&store, None)).unwrap();
    gpu.set_ground_level(GROUND_LEVEL);
    gpu.set_local_sun(
        std::f32::consts::PI,
        40f32.to_radians(),
        DEFAULT_ANGULAR_RADIUS,
    );
    gpu.set_flat_ambient(false);
    gpu.set_gi_reach(GiReach::FLOOR);
    gpu.set_denoise(Denoise::Full);
    gpu.set_cloud_tier(CloudTier::FLOOR);
    gpu.set_weather(Weather::Override(
        WeatherOverride::new(Regime::Cumulus).with_cover(0.8),
    ));
    gpu.pin_pre_exposure(Some(pin));
    let mut camera = Camera::looking_at(
        [0.5, 40.0, 0.5],
        [0.5, 40.0 + 100.0 * 14f64.to_radians().tan(), 100.0],
    );
    camera.position = [GROUND_LEVEL + 40.0, 0.0, 0.0];
    camera.carry_up([1.0, 0.0, 0.0]);
    (gpu, camera)
}

/// The greatest difference of two images' channels, and the mean over all of them.
fn difference(a: &Image, b: &Image) -> (u8, f64) {
    let each = a.rgba.iter().zip(&b.rgba).map(|(a, b)| a.abs_diff(*b));
    let worst = each.clone().max().unwrap();
    let sum: u64 = each.map(u64::from).sum();
    (worst, sum as f64 / a.rgba.len() as f64)
}

#[test]
fn a_step_of_the_pre_exposure_on_a_still_view_neither_flashes_nor_loses_history() {
    let (mut held, camera) = outdoors(0);
    let (mut stepped, _) = outdoors(0);
    // Up 8 stops at frame 16, and down again at frame 24.
    for frame in 0..32 {
        stepped.pin_pre_exposure(Some(if (16..24).contains(&frame) { 8 } else { 0 }));
        let want = held.render_upscaled(&camera);
        let got = stepped.render_upscaled(&camera);
        let (worst, mean) = difference(&want, &got);
        if frame < 16 {
            assert_eq!(worst, 0, "the same frames, frame {frame}");
        } else {
            println!("frame {frame}: worst {worst} mean {mean:.4}");
            // What a finer or coarser half float rounds differently, and no more.
            assert!(worst <= 3 && mean < 0.1, "frame {frame}: {worst} {mean}");
        }
    }
    // The light itself, after the denoiser.
    let (want, got) = (held.read_light_signals(), stepped.read_light_signals());
    for (a, b) in want.iter().zip(&got) {
        for c in 0..4 {
            assert!(
                (a[c] - b[c]).abs() <= 2e-3 * a[c].abs() + 1e-4,
                "{a:?} {b:?}"
            );
        }
    }
}

/// A rock and two lamps of one table: `rock` and `warm light` as they are built in, and a lamp far
/// past what a half float holds once the camera is open.
fn lamps() -> (MaterialTable, Material, Material, Material) {
    let entry = |id: u32, name: &str, emission: f32| {
        format!(
            r#"
[[material]]
id = {id}
name = "{name}"
category = "natural"
colour = [0.5, 0.5, 0.5]
noise_scale = 1.0
hue_jitter = 0.0
value_jitter = 0.0
roughness = 1.0
metalness = 0.0
emissive = [1.0, 1.0, 1.0]
emissive_intensity = {emission}
transparency = 0.0
transmission = 0.0
ior = 1.0
hardness = 1.0
density = 1000.0
fluid = "none"
walk_through = false
"#
        )
    };
    let text = entry(1, "wall", 0.0) + &entry(2, "lamp", 10.0) + &entry(3, "flare", 1000.0);
    let table = MaterialTable::parse(&text).unwrap();
    (table, Material(1), Material(2), Material(3))
}

#[test]
fn a_bright_emitter_in_the_night_gives_no_infinity_and_no_nan() {
    let (table, wall, lamp, flare) = lamps();
    let mut store = BrickStore::new();
    for x in -24..24 {
        for z in -24..24 {
            store.set(VoxelCoord([x, -1, z]), Some(wall));
        }
    }
    for y in 0..6 {
        for d in 0..4 {
            store.set(VoxelCoord([-8 + d, y, 0]), Some(lamp));
            store.set(VoxelCoord([6 + d, y, 0]), Some(flare));
        }
    }
    let scene = Scene::new(&store, None);
    let camera = Camera::looking_at([0.0, 8.0, 30.0], [0.0, 2.0, 0.0]);
    let resolution = Resolution::native(SIZE.0, SIZE.1);
    let mut gpu = Offscreen::with_materials(resolution, &scene, &table).unwrap();
    // A night with nothing in the sky: the camera opens to EV100 -1 (the stopgap night's bright
    // floor would hold it back).
    gpu.set_look(Look {
        atmosphere: Some(Atmosphere {
            night_floor: NightFloor::NONE,
            ..Atmosphere::PHYSICAL
        }),
        ..Look::PHYSICAL
    });
    gpu.set_day_sky(night(), true);
    gpu.set_flat_ambient(false);
    gpu.set_gi_reach(GiReach::FLOOR);
    gpu.set_denoise(Denoise::Full);
    for _ in 0..12 {
        gpu.render_upscaled(&camera);
    }
    assert_eq!(gpu.pre_exposure_stops(), PRE_EXPOSURE_MAX_STOPS);
    let ((_, _, hdr), (_, _, bloom)) = gpu.read_hdr_and_bloom();
    let signals = gpu.read_light_signals();
    for v in hdr.iter().chain(&bloom).flatten() {
        assert!(v.is_finite() && *v >= 0.0, "{v}");
    }
    for v in signals.iter().flatten() {
        assert!(v.is_finite() && *v >= 0.0, "{v}");
    }
    // The warm light's kind (10 U) is shown as it is; what is past a half float's most (64 U with
    // the camera fully open) is held at it.
    let most = hdr.iter().flatten().copied().fold(0.0, f32::max);
    let held = 65_504.0 / (1u32 << PRE_EXPOSURE_MAX_STOPS) as f32;
    assert!((most - held).abs() < 0.1, "{most} {held}");
    assert!(
        hdr.iter().any(|p| (luminance(p) - 10.0).abs() < 0.1),
        "the lamp's own light is not clipped"
    );
    // The Reference takes the same pre-exposure.
    gpu.render_reference(&camera, 8);
    for v in gpu.read_accumulation() {
        assert!(v.is_finite() && v >= 0.0, "{v}");
    }
}
