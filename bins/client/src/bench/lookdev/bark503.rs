//! A throwaway prototype for #503 (bark, roots, leaf and wood colours up close), not to be
//! merged: `client lookdev bark503 --out DIR [--only A,B] [--frames N] [--list]`.
//!
//! Every picture is a small hand-built scene of 5 cm Voxels (no world map, so it builds in under a
//! second), drawn by the game's Primary with its look, its sun and its GI, after a still camera.
//! `bark503/sheets.py` puts the pictures into the lettered option sheets.

mod bark;
mod palette;
mod scenes;

use std::error::Error;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use render::sun::DEFAULT_ANGULAR_RADIUS;
use render::{Camera, Look, Offscreen, Resolution, Scene, Stages, Sun};

use crate::bench::path::{CameraPath, Keyframe};
use crate::bench::write_png;
use scenes::{Canvas, Light, ORIGIN, Shot};

const USAGE: &str =
    "usage: client lookdev bark503 --out DIR [--only NAME,NAME] [--frames N] [--list]";

struct Options {
    out: PathBuf,
    only: Vec<String>,
    frames: u32,
    list: bool,
}

fn parse(args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut options = Options {
        out: PathBuf::new(),
        only: Vec::new(),
        frames: 48,
        list: false,
    };
    let mut args = args;
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value\n{USAGE}"));
        match arg.as_str() {
            "--out" => options.out = value()?.into(),
            "--only" => options.only = value()?.split(',').map(str::to_owned).collect(),
            "--frames" => options.frames = value()?.parse().map_err(|e| format!("{e}"))?,
            "--list" => options.list = true,
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
    }
    if options.out.as_os_str().is_empty() && !options.list {
        return Err(USAGE.to_owned());
    }
    Ok(options)
}

pub fn main(args: impl Iterator<Item = String>) -> ExitCode {
    match parse(args).map_err(Into::into).and_then(|o| run(&o)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("lookdev bark503: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The sun of a picture: `azimuth` degrees from the camera's forward towards its left, so over 90
/// is over the camera's left shoulder and lights the faces it sees.
fn sun(camera: &Camera, light: Light) -> Sun {
    let (elevation, azimuth): (f64, f64) = match light {
        Light::Noon => (52.0, 128.0),
        Light::Golden => (11.0, 122.0),
    };
    let up = camera.horizon_up;
    let forward = camera.forward();
    let tilt: f64 = (0..3).map(|a| forward[a] * up[a]).sum();
    let level: [f64; 3] = std::array::from_fn(|a| forward[a] - up[a] * tilt);
    let length = level.iter().map(|c| c * c).sum::<f64>().sqrt();
    let level = level.map(|c| c / length);
    let left = [
        up[1] * level[2] - up[2] * level[1],
        up[2] * level[0] - up[0] * level[2],
        up[0] * level[1] - up[1] * level[0],
    ];
    let (el, az) = (elevation.to_radians(), azimuth.to_radians());
    let direction: [f32; 3] = std::array::from_fn(|a| {
        (up[a] * el.sin() + (level[a] * az.cos() + left[a] * az.sin()) * el.cos()) as f32
    });
    Sun::new(direction, DEFAULT_ANGULAR_RADIUS).expect("a camera has a direction")
}

fn camera(shot: &Shot) -> Camera {
    let at = |p: [f64; 3]| std::array::from_fn(|a| ORIGIN[a] as f64 + p[a]);
    let key = Keyframe {
        position: at(shot.eye),
        target: at(shot.target),
    };
    let mut camera = CameraPath::new(vec![key, key]).radial().camera_at(0, 1);
    camera.fov_y = shot.fov.to_radians();
    camera
}

fn run(options: &Options) -> Result<(), Box<dyn Error>> {
    let table = palette::table();
    let shots: Vec<Shot> = scenes::shots()
        .into_iter()
        .filter(|s| options.only.is_empty() || options.only.iter().any(|o| s.name.starts_with(o)))
        .collect();
    if options.list {
        for shot in &shots {
            println!("{}", shot.name);
        }
        return Ok(());
    }
    std::fs::create_dir_all(&options.out)?;
    let count = shots.len();
    for (n, shot) in shots.iter().enumerate() {
        let began = Instant::now();
        let mut canvas = Canvas::new(&table);
        (shot.build)(&mut canvas);
        let scene = Scene::new(&canvas.store, None);
        let (w, h) = shot.size;
        // A new renderer for each scene: `set_scene` would put the shipped Material table back.
        let mut gpu = Offscreen::with_materials(Resolution::native(w, h), &scene, &table)?;
        gpu.set_flat_ambient(false);
        gpu.set_denoise(render::Denoise::Full);
        gpu.set_planet_radius(f64::from(ORIGIN[1]) - 100.0);
        gpu.pin_cloud_tier_to_machine();
        gpu.set_look(Look::PHYSICAL);
        gpu.set_stages(Stages::default());
        let camera = camera(shot);
        for &light in shot.lights {
            gpu.set_sun(sun(&camera, light));
            gpu.reset_accumulation();
            for _ in 1..options.frames {
                gpu.render_upscaled(&camera);
            }
            let image = gpu.render_upscaled_first(&camera);
            write_png(
                &options
                    .out
                    .join(format!("{}-{}.png", shot.name, light.name())),
                &image,
            )?;
        }
        eprintln!(
            "[{}/{count}] {} in {:.1} s",
            n + 1,
            shot.name,
            began.elapsed().as_secs_f64()
        );
    }
    Ok(())
}
