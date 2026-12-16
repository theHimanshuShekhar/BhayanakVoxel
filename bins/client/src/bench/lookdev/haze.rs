//! The haze look board (#422): `client lookdev --haze --out DIR`. Renders today's extra haze
//! beside four candidate looks (their ground visibility, layer scale height and how far the far
//! colour turns cooler) from the ground at the Spawn, from 500 m and from 3 km over a range,
//! under the noon and hero-light (8 degree) suns. It is a look-dev sheet only: nothing in it is
//! timed or gated, and the default look is untouched.

use std::error::Error;
use std::path::PathBuf;
use std::time::Instant;

use planet_gen::planet::Planet;
use render::atmosphere::{haze_ground_density, haze_layer_integral};
use render::lod::Bands;
use render::{Camera, Look, Offscreen, Resolution, Stages};

use super::run::{RING, sun_at};
use super::tour::sheet::draw_text;
use super::tour::{Found, Spot, Sun, World, haze_range};
use crate::bench::caves;
use crate::bench::path::{CameraPath, Keyframe};
use crate::bench::write_png;

/// A candidate extra-haze look: the ground visibility at midday (metres at which a horizontal ray
/// at the ground is half faded), the scale height of the layer, how far the far colour turns to
/// pale blue-violet, and whether it is today's uniform haze.
#[derive(Clone, Copy)]
struct Variant {
    slug: &'static str,
    label: &'static str,
    visibility_m: Option<f64>,
    height_m: f32,
    cool: f32,
}

/// The five columns of the board: today's main and four candidates around the issue's picks.
const VARIANTS: [Variant; 5] = [
    Variant {
        slug: "00-today",
        label: "today: 1/160 m uniform at noon, fades to sky",
        visibility_m: None,
        height_m: 0.0,
        cool: 0.0,
    },
    Variant {
        slug: "01-a-15km-1km-cool45",
        label: "A: 15 km, layer 1 km, far cool 0.45",
        visibility_m: Some(15_000.0),
        height_m: 1_000.0,
        cool: 0.45,
    },
    Variant {
        slug: "02-b-15km-05km-cool75",
        label: "B: 15 km, layer 0.5 km, far cool 0.75",
        visibility_m: Some(15_000.0),
        height_m: 500.0,
        cool: 0.75,
    },
    Variant {
        slug: "03-c-12km-2km-cool35",
        label: "C: 12 km, layer 2 km, far cool 0.35",
        visibility_m: Some(12_000.0),
        height_m: 2_000.0,
        cool: 0.35,
    },
    Variant {
        slug: "04-d-18km-1km-cool75",
        label: "D: 18 km, layer 1 km, far cool 0.75",
        visibility_m: Some(18_000.0),
        height_m: 1_000.0,
        cool: 0.75,
    },
];

/// The sun elevations of the board, in degrees: noon and hero light B's 8 degrees.
const SUNS: [(&str, f64); 2] = [("noon", 60.0), ("hero8", 8.0)];

/// The time-of-day keys' ground visibility as multiples of noon's: night and dusk are clearest
/// and midday is haziest, as the old uniform haze's ratios had it (1/300 at night to 1/160 at
/// noon), kept inside the reach of the finite exponential layer so every key still half-fades.
const KEY_VISIBILITY: [f64; 5] = [1.35, 1.30, 1.20, 1.08, 1.0];

/// The extra-haze look for `variant`, with each time-of-day key's ground visibility scaled from
/// noon's by [`KEY_VISIBILITY`]. The `today` column keeps the pre-#422 uniform haze of 1/300 to
/// 1/160 per metre even after D became the default, so the board can still be rendered beside it.
fn look_for(variant: Variant) -> Look {
    let base = Look::HERO_B;
    let mut air = base.atmosphere.expect("hero light B has an atmosphere");
    let Some(visibility) = variant.visibility_m else {
        for (key, density) in air.tint.keys.iter_mut().zip([
            1.0 / 300.0,
            1.0 / 290.0,
            1.0 / 270.0,
            1.0 / 200.0,
            1.0 / 160.0,
        ]) {
            key.haze_per_metre = density;
            key.haze_height = 0.0;
            key.haze_cool = 0.0;
        }
        return Look {
            atmosphere: Some(air),
            ..base
        };
    };
    let ground = f64::from(air.ground_radius);
    let height = f64::from(variant.height_m);
    for (key, scale) in air.tint.keys.iter_mut().zip(KEY_VISIBILITY) {
        key.haze_per_metre = haze_ground_density(visibility * scale, height, ground) as f32;
        key.haze_height = variant.height_m;
        key.haze_cool = variant.cool;
    }
    Look {
        atmosphere: Some(air),
        ..base
    }
}

/// The half-fade distance at the ground for `density` and `height`, by bisection of the closed
/// form (for the values printed on the board).
fn half_fade_distance(density: f64, height: f64, ground_radius: f64) -> f64 {
    if height <= 0.0 {
        return std::f64::consts::LN_2 / density;
    }
    let (mut lo, mut hi) = (1.0, 400_000.0);
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        let tau =
            density * haze_layer_integral(ground_radius, ground_radius, 0.0, 0.0, mid, height);
        if tau < std::f64::consts::LN_2 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

/// The Spawn seen from 2 m over its ground, looking along the most open of 24 bearings (the one
/// whose ground, 1 to 20 km away, is lowest relative to the eye).
fn spawn_view(planet: &Planet, world: &World) -> Found {
    let ground = planet.spawn(crate::SPAWN_REACH);
    let length = ground.iter().map(|c| c * c).sum::<f64>().sqrt();
    let dir: [f64; 3] = std::array::from_fn(|a| ground[a] / length);
    let eye_height = world.height(dir) + 2.0;
    let mut best = (0.0, f64::MAX);
    for bearing in World::headings(24) {
        let mut worst = f64::MIN;
        for km in [1.0, 2.0, 4.0, 8.0, 12.0, 20.0] {
            let h = world.height(world.walk(dir, bearing, km));
            worst = worst.max((h - eye_height) / (km * 1000.0));
        }
        if worst < best.1 {
            best = (bearing, worst);
        }
    }
    let target_dir = world.walk(dir, best.0, 20.0);
    Found {
        note: format!(
            "the Spawn's ground at eye height (2 m), looking along its most open bearing {:.0} degrees",
            best.0.to_degrees()
        ),
        camera: Spot::Eye(dir, 2.0),
        target: Spot::Eye(target_dir, 2.0),
        site: Spot::Eye(dir, 0.0),
        sun: Sun::Elevation(60.0),
        haze: None,
        cave: false,
    }
}

/// A board place built at the board's resolution: the level 0 ring, the Guard, the bands and the
/// caves filled, with the game's Primary settings.
fn place(
    planet: &Planet,
    world: &World,
    found: &Found,
    size: (u32, u32),
) -> Result<(Offscreen, Camera), Box<dyn Error>> {
    let (w, h) = size;
    let site = found.site.resolve(world);
    let mut store = planet.crust_around(site, RING, crate::RING_LEVELS - 1);
    crate::loader::hold_guard(&mut store, planet, crate::loader::GUARD_FIRST);
    let d0 = f64::from(h) / (2.0 * 35f64.to_radians().tan());
    let mut scene = crate::planet_scene(&store, site, Bands::with_d0(d0), planet.max_radius())?;
    caves::fill(&mut scene, &mut store, site)?;
    let mut gpu = Offscreen::with_resolution(Resolution::native(w, h), &scene)?;
    gpu.set_flat_ambient(false);
    gpu.set_denoise(render::Denoise::Full);
    gpu.set_ground_level(planet.sea_radius());
    gpu.pin_cloud_tier_to_machine();
    gpu.set_weather(render::Weather::Clear);
    gpu.set_stages(Stages::default());
    let (position, target) = (found.camera.resolve(world), found.target.resolve(world));
    let camera = camera_at(position, target);
    Ok((gpu, camera))
}

/// A cell of the board, and the images that make the sheet.
fn render_one(
    gpu: &mut Offscreen,
    camera: &Camera,
    variant: Variant,
    elevation: f64,
    settle: u32,
) -> render::Image {
    gpu.set_look(look_for(variant));
    gpu.set_sun(sun_at(camera, elevation));
    gpu.set_stages(Stages::default());
    gpu.reset_accumulation();
    let mut image = gpu.render_upscaled_first(camera);
    for _ in 1..settle {
        image = gpu.render_upscaled(camera);
    }
    image
}

fn camera_at(position: [f64; 3], target: [f64; 3]) -> Camera {
    let key = Keyframe { position, target };
    CameraPath::new(vec![key, key]).radial().camera_at(0, 1)
}

fn paste(board: &mut render::Image, image: &render::Image, x: u32, y: u32) {
    for row in 0..image.height {
        for col in 0..image.width {
            let src = ((row * image.width + col) * 4) as usize;
            let dst = (((y + row) * board.width + (x + col)) * 4) as usize;
            if src + 4 <= image.rgba.len() && dst + 4 <= board.rgba.len() {
                board.rgba[dst..dst + 4].copy_from_slice(&image.rgba[src..src + 4]);
            }
        }
    }
}

/// Renders the board, writes one PNG a cell (`<variant>/<view>-<sun>.png`), a `board.png` with the
/// labels, `variants.txt` with every value, and returns the board's path.
pub fn run(options: &super::run::Options) -> Result<PathBuf, Box<dyn Error>> {
    let began = Instant::now();
    let out = &options.out;
    std::fs::create_dir_all(out)?;
    eprintln!("making the 320 km world map (about 25 s cold, from the cache after)...");
    let planet = crate::planet_of(crate::world_map().0);
    let world = World::new(&planet, machine::bulk_threads());
    let settle = if options.short { 2 } else { 12 };
    let spawn = spawn_view(&planet, &world);
    let range500 = haze_range(&world, 60.0, 500.0)?;
    let range3k = haze_range(&world, 60.0, 3_000.0)?;
    let views: [(&str, &Found, &Found); 2] = [
        ("spawn-ground", &spawn, &spawn),
        ("range-500m-3km", &range500, &range3k),
    ];
    let (w, h) = options.size;
    let mut cells: Vec<(&str, &str, Variant, render::Image)> = Vec::new();
    for (view_name, primary_found, _) in views {
        let t = Instant::now();
        let (mut gpu, main_camera) = place(&planet, &world, primary_found, options.size)?;
        eprintln!(
            "{view_name}: place ready in {:.0} s ({})",
            t.elapsed().as_secs_f64(),
            gpu.gpu_info().name
        );
        let cameras: Vec<(&str, Camera)> = match view_name {
            "spawn-ground" => vec![("ground", main_camera)],
            _ => {
                let (p500, t500) = (
                    range500.camera.resolve(&world),
                    range500.target.resolve(&world),
                );
                let (p3k, t3k) = (
                    range3k.camera.resolve(&world),
                    range3k.target.resolve(&world),
                );
                vec![
                    ("500m", camera_at(p500, t500)),
                    ("3km", camera_at(p3k, t3k)),
                ]
            }
        };
        for (height_name, camera) in cameras {
            for (sun_name, elevation) in SUNS {
                for variant in VARIANTS {
                    let cell_t = Instant::now();
                    let image = render_one(&mut gpu, &camera, variant, elevation, settle);
                    let dir = out.join(variant.slug);
                    std::fs::create_dir_all(&dir)?;
                    let file = format!("{view_name}-{height_name}-{sun_name}.png");
                    write_png(&dir.join(&file), &image)?;
                    eprintln!(
                        "  {view_name} {height_name} {sun_name} {}: {:.1} s",
                        variant.slug,
                        cell_t.elapsed().as_secs_f64()
                    );
                    cells.push((view_name, height_name, variant, image));
                }
            }
        }
    }
    // The board PNG: six view rows by five variant columns, with the sun and height labelled.
    let cell_w = w;
    let cell_h = h;
    let label_w = 340u32;
    let header_h = 34u32;
    let board_w = label_w + cell_w * VARIANTS.len() as u32;
    let board_h = header_h + cell_h * 6;
    let mut board = render::Image {
        width: board_w,
        height: board_h,
        rgba: vec![24; (board_w * board_h * 4) as usize],
    };
    for (c, v) in VARIANTS.iter().enumerate() {
        let x = label_w + c as u32 * cell_w + 4;
        draw_text(&mut board, x as usize, 4, 2, v.slug, [240, 240, 240, 255]);
    }
    let mut row_names: Vec<(&str, &str, &str)> = Vec::new();
    for (view, height, sun) in [
        ("spawn-ground", "ground", "noon"),
        ("spawn-ground", "ground", "hero8"),
        ("range-500m-3km", "500m", "noon"),
        ("range-500m-3km", "500m", "hero8"),
        ("range-500m-3km", "3km", "noon"),
        ("range-500m-3km", "3km", "hero8"),
    ] {
        row_names.push((view, height, sun));
    }
    for (r, (view, height, sun)) in row_names.iter().enumerate() {
        let y = header_h + r as u32 * cell_h;
        let text = format!("{height} {sun}");
        draw_text(
            &mut board,
            8,
            (y + 8) as usize,
            1,
            &text,
            [220, 220, 220, 255],
        );
        for (c, variant) in VARIANTS.iter().enumerate() {
            if let Some((_, _, _, image)) = cells
                .iter()
                .find(|(v, h, var, _)| v == view && h == height && var.slug == variant.slug)
            {
                paste(&mut board, image, label_w + c as u32 * cell_w, y);
            }
        }
    }
    let board_path = out.join("board.png");
    write_png(&board_path, &board)?;

    // The values, per variant and per time-of-day key.
    let mut values = String::new();
    values.push_str("# Haze board (#422) values\n");
    values.push_str("# `ground half-fade` is the distance along a horizontal ray at the ground at which the extra haze has optical depth ln 2.\n");
    for variant in VARIANTS {
        values.push_str(&format!("\n[{}] {}\n", variant.slug, variant.label));
        let look = look_for(variant);
        let air = look.atmosphere.expect("hero light B has an atmosphere");
        let ground = f64::from(air.ground_radius);
        let labels = ["night -8", "dusk 0", "hero 8", "afternoon 28", "midday 60"];
        let elevation = [-8.0f32, 0.0, 8.0, 28.0, 60.0];
        for (label, elev) in labels.iter().zip(elevation) {
            let key = air.tint.at(elev.to_radians().sin());
            let vis = half_fade_distance(
                f64::from(key.haze_per_metre),
                f64::from(key.haze_height),
                ground,
            );
            values.push_str(&format!(
                "  {label:>12}: haze_per_metre {:.6e}, half-fade {:.1} m, layer height {:.0} m, far cool {:.2}\n",
                key.haze_per_metre, vis, key.haze_height, key.haze_cool
            ));
        }
    }
    std::fs::write(out.join("variants.txt"), &values)?;
    eprintln!(
        "wrote {} ({} cells, {:.0} s)\n{}",
        board_path.display(),
        cells.len(),
        began.elapsed().as_secs_f64(),
        values
    );
    Ok(board_path)
}
