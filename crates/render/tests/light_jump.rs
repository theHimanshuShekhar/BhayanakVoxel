//! A clock that jumps (#509): noon to midnight on a still view must be the light of a view that
//! started at midnight, at once, and not the noon's light fading out over seconds.

mod common;

use brick_store::{BrickCoord, BrickStore, Material, VoxelCoord};
use planet_gen::generate_region;
use render::daylight::{DaySky, Daylight, JUMP_ANGLE, SHORTEST_DAY_SECONDS};
use render::denoise::Denoise;
use render::sun::DEFAULT_ANGULAR_RADIUS;
use render::{Camera, CloudTier, Offscreen, Regime, Scene, Sun, Weather, WeatherOverride};

const WIDTH: u32 = 96;
const HEIGHT: u32 = 54;

const NOON: f64 = 0.5;
const MIDNIGHT: f64 = 0.0;

/// A patch of the test Planet near the +y pole (the same as `daylight.rs`'s).
fn planet_patch() -> Scene {
    let store = generate_region(
        0xB4A7_A9AC,
        BrickCoord([-55, 170, -45]),
        BrickCoord([55, 196, 32]),
    );
    Scene::new(&store, None)
}

fn camera() -> Camera {
    Camera::looking_at([0.0, 1548.0, 250.0], [0.0, 1538.0, -300.0])
}

fn gpu() -> Offscreen {
    let mut gpu = Offscreen::new(WIDTH, HEIGHT, &planet_patch()).unwrap();
    gpu.set_ground_level(1535.0);
    gpu.set_gi_reach(render::GiReach::FLOOR);
    gpu.set_flat_ambient(false);
    gpu.set_denoise(Denoise::Full);
    gpu
}

/// One frame of a clock held at `time`; `jumped` as the clock's [`render::daylight::Daylight`]
/// would say.
fn frame(gpu: &mut Offscreen, time: f64, jumped: bool) {
    gpu.set_day_sky(DaySky::at(time), jumped);
    gpu.draw_upscaled(&camera());
}

/// The mean luminance of the light the last frame was lit with (the incident light the denoiser
/// hands to `shade`, a multiple of the surface's colour), over the pixels that have any surface.
fn light(gpu: &mut Offscreen) -> f64 {
    let signals = gpu.read_light_signals();
    let lit: Vec<f64> = signals
        .iter()
        .map(|[r, g, b, _]| f64::from(0.2126 * r + 0.7152 * g + 0.0722 * b))
        .collect();
    lit.iter().sum::<f64>() / lit.len() as f64
}

/// What one frame showed.
struct Shown {
    /// [`light`].
    light: f64,
    /// The exposure, in stops.
    exposure: f32,
    /// The mean level of the image on screen, 0 to 255.
    level: f64,
}

fn shown(gpu: &mut Offscreen) -> Shown {
    let image = gpu.primary_image();
    let levels: f64 = image
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| f64::from(p[0]) + f64::from(p[1]) + f64::from(p[2]))
        .sum();
    Shown {
        light: light(gpu),
        exposure: gpu.exposure_stops(false).expect("metered"),
        level: levels / (3.0 * f64::from(image.width * image.height)),
    }
}

/// Each of `frames` frames at midnight, after `before` frames at noon (none: the view starts at
/// midnight).
fn midnight_after(before: u32, frames: u32) -> Vec<Shown> {
    let mut gpu = gpu();
    for i in 0..before {
        frame(&mut gpu, NOON, i == 0);
    }
    (0..frames)
        .map(|i| {
            frame(&mut gpu, MIDNIGHT, i == 0);
            shown(&mut gpu)
        })
        .collect()
}

/// The frames (from the first at midnight) until the jumped view's light is within `within` of
/// the fresh view's and stays there.
fn frames_of_old_light(jumped: &[Shown], fresh: &[Shown], within: f64) -> usize {
    jumped
        .iter()
        .zip(fresh)
        .rposition(|(j, f)| (j.light - f.light).abs() > within * f.light)
        .map_or(0, |last| last + 1)
}

#[test]
fn midnight_after_noon_is_the_midnight_that_started_there() {
    const FRAMES: u32 = 300;
    let fresh = midnight_after(0, FRAMES);
    let jumped = midnight_after(90, FRAMES);
    for i in [
        0, 1, 2, 3, 5, 10, 20, 30, 31, 45, 60, 90, 120, 180, 240, 299,
    ] {
        let (j, f) = (&jumped[i], &fresh[i]);
        println!(
            "frame {i:3}: light {:.3e} fresh {:.3e} ratio {:.2}; exposure {:.2} fresh {:.2}; level {:.1} fresh {:.1}",
            j.light,
            f.light,
            j.light / f.light,
            j.exposure,
            f.exposure,
            j.level,
            f.level
        );
    }
    let stale = frames_of_old_light(&jumped, &fresh, 0.25);
    println!("old light lasts {stale} frames");
    assert!(
        stale <= 2,
        "the noon's light lasts {stale} frames at midnight"
    );
    for (i, (j, f)) in jumped.iter().zip(&fresh).enumerate().take(30) {
        assert!(
            (j.exposure - f.exposure).abs() < 0.25,
            "frame {i}: exposure {} stops, {} from a fresh start",
            j.exposure,
            f.exposure
        );
        assert!(
            (j.level - f.level).abs() < 4.0,
            "frame {i}: the image's level {}, {} from a fresh start",
            j.level,
            f.level
        );
    }
}

/// A floor on a Planet of the clouds' own size (100 km, the same as `clouds.rs`'s), seen from on it.
const FAR_GROUND: f64 = 100_000.0 * 20.0;

/// The cloud shadow map after `before` frames of a sun at `from` degrees up and `frames` of one at
/// `to`.
fn shadow_map_after(before: u32, from: f32, to: f32, frames: u32) -> Vec<Vec<[f32; 4]>> {
    let mut store = BrickStore::new();
    let ground = FAR_GROUND as i32;
    for x in ground - 3..ground {
        for y in -96..96 {
            for z in -96..96 {
                store.set(VoxelCoord([x, y, z]), Some(Material(1)));
            }
        }
    }
    let mut camera = Camera::looking_at([0.5, 40.0, 0.5], [100.0, 65.0, 0.5]);
    camera.position = [FAR_GROUND + 40.0, 0.0, 0.0];
    camera.carry_up([1.0, 0.0, 0.0]);
    let mut gpu = Offscreen::new(WIDTH, HEIGHT, &Scene::new(&store, None)).unwrap();
    gpu.set_ground_level(FAR_GROUND);
    gpu.set_weather(Weather::Override(
        WeatherOverride::new(Regime::Deck).with_cover(0.9),
    ));
    gpu.set_cloud_tier(CloudTier::FLOOR);
    let draw = |gpu: &mut Offscreen, elevation: f32, count: u32| {
        gpu.set_local_sun(0.0, elevation.to_radians(), DEFAULT_ANGULAR_RADIUS);
        for _ in 0..count {
            gpu.draw_upscaled(&camera);
        }
    };
    draw(&mut gpu, from, before);
    draw(&mut gpu, to, frames);
    gpu.read_cloud_shadow_map().expect("a shadow map")
}

#[test]
fn a_jumped_suns_cloud_shadows_are_the_new_suns_at_once() {
    let apart = |a: &[Vec<[f32; 4]>], b: &[Vec<[f32; 4]>]| {
        // Every channel: front, mean extinction, maximum optical depth, under a cloud.
        a.iter()
            .flatten()
            .flatten()
            .zip(b.iter().flatten().flatten())
            .map(|(a, b)| f64::from((a - b).abs()))
            .sum::<f64>()
    };
    // Settled under the low sun, under the high one, and one frame after the jump between them.
    let low = shadow_map_after(0, 0.0, 20.0, 30);
    let high = shadow_map_after(0, 0.0, 60.0, 30);
    let jumped = shadow_map_after(30, 60.0, 20.0, 1);
    for map in [&low, &high] {
        assert!(map[0].iter().any(|t| t[2] > 0.0), "no cloud in the map");
    }
    let (from_new, from_old) = (apart(&jumped, &low), apart(&jumped, &high));
    println!("shadow map: {from_new:.4e} from the new sun's, {from_old:.4e} from the old sun's");
    assert!(
        from_new < 0.02 * from_old,
        "{from_new} from the new sun's, {from_old} from the old sun's"
    );
}

#[test]
fn a_sun_put_just_past_the_jump_angle_drops_the_light_and_just_under_it_keeps_it() {
    // A sun high in the sky, turned about the vertical: the light on the ground hardly changes.
    let sun = |azimuth: f32| {
        let (sin, cos) = azimuth.sin_cos();
        Sun::new([0.6 * cos, 0.8, 0.6 * sin], 0.03).unwrap()
    };
    // The turn about the vertical that moves the sun by `angle`.
    let turn = |angle: f32| 2.0 * ((angle / 2.0).sin() / 0.6).asin();
    let mut gpu = gpu();
    let mut azimuth = 0.0;
    let mut put = |gpu: &mut Offscreen, angle: f32| {
        azimuth += turn(angle);
        gpu.set_sun(sun(azimuth));
        gpu.draw_upscaled(&camera());
        gpu.light_drops()
    };
    assert_eq!(put(&mut gpu, 0.0), 0, "the first frame");
    assert_eq!(put(&mut gpu, 0.99 * JUMP_ANGLE), 0, "just under");
    assert_eq!(put(&mut gpu, 1.01 * JUMP_ANGLE), 1, "just past");
    assert_eq!(put(&mut gpu, 0.0), 1, "once");
}

#[test]
fn a_running_clock_never_drops_the_light() {
    // The fastest day the clock has, at 60 frames a second: all of it, through both twilights and
    // both changes of the key light's hands.
    let mut gpu = gpu();
    let mut daylight = Daylight::new();
    let frames = (SHORTEST_DAY_SECONDS * 60.0).ceil() as u32;
    for i in 0..=frames {
        let drive = daylight.step(f64::from(i) / f64::from(frames), 0);
        assert_eq!(drive.jumped, i == 0, "frame {i}");
        gpu.set_day_sky(drive.sky, drive.jumped);
        gpu.draw_upscaled(&camera());
        assert_eq!(gpu.light_drops(), 0, "frame {i} of {frames}");
    }
}
