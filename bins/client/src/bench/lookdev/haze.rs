//! The haze look board (#422): `client lookdev --haze --out DIR`. Renders the candidate looks
//! (their ground visibility, layer scale height and far colour) beside the pre-#422 haze from the
//! ground at the Spawn, from 500 m and from 3 km over a range, under noon and hero light (8°), and
//! a dusk/night board showing the pick before the review's per-key violet fix, as it was landed
//! first, and the fixed look. It is a look-dev sheet only: nothing in it is timed or gated.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::time::Instant;

use planet_gen::planet::Planet;
use render::atmosphere::{HAZE_FAR_BLUE_VIOLET, haze_layer_integral};
use render::lod::Bands;
use render::{Camera, Look, Offscreen, Resolution, Stages};

use super::run::{RING, sun_at};
use super::tour::sheet::draw_text;
use super::tour::{Found, Spot, Sun, World, haze_range};
use crate::bench::caves;
use crate::bench::path::{CameraPath, Keyframe};
use crate::bench::write_png;

/// A candidate extra-haze look: the ground visibility at midday (metres at which a horizontal ray
/// at the ground is half faded), the scale height of the layer, how far the far colour turns, and
/// the far chroma (None keeps the landed per-key chroma; Some is the day blue-violet used by the
/// pre-pick candidates).
#[derive(Clone, Copy)]
struct Variant {
    slug: &'static str,
    label: &'static str,
    visibility_m: Option<f64>,
    height_m: f32,
    cool: f32,
    far: Option<[f32; 3]>,
}

/// The five columns of the main board: the pre-#422 main and four candidates around the issue's
/// picks.
const VARIANTS: [Variant; 5] = [
    Variant {
        slug: "00-today",
        label: "today: 1/160 m uniform at noon, fades to sky",
        visibility_m: None,
        height_m: 0.0,
        cool: 0.0,
        far: None,
    },
    Variant {
        slug: "01-a-15km-1km-cool45",
        label: "A: 15 km, layer 1 km, far cool 0.45",
        visibility_m: Some(15_000.0),
        height_m: 1_000.0,
        cool: 0.45,
        far: Some(HAZE_FAR_BLUE_VIOLET),
    },
    Variant {
        slug: "02-b-15km-05km-cool75",
        label: "B: 15 km, layer 0.5 km, far cool 0.75",
        visibility_m: Some(15_000.0),
        height_m: 500.0,
        cool: 0.75,
        far: Some(HAZE_FAR_BLUE_VIOLET),
    },
    Variant {
        slug: "03-c-12km-2km-cool35",
        label: "C: 12 km, layer 2 km, far cool 0.35",
        visibility_m: Some(12_000.0),
        height_m: 2_000.0,
        cool: 0.35,
        far: Some(HAZE_FAR_BLUE_VIOLET),
    },
    Variant {
        slug: "04-d-18km-1km-cool75",
        label: "D: 18 km, layer 1 km, far cool 0.75",
        visibility_m: Some(18_000.0),
        height_m: 1_000.0,
        cool: 0.75,
        far: None,
    },
];

/// The sun elevations of the main board, in degrees: noon and hero light B's 8 degrees.
const SUNS: [(&str, f64); 2] = [("noon", 60.0), ("hero8", 8.0)];

/// The three columns of the dusk/night board (#422 review): the pre-#422 haze, D as it landed
/// with the blue far chroma at every key, and D fixed with violet/lilac far chromas at dusk and
/// night.
#[derive(Clone, Copy)]
enum NightColumn {
    Before,
    DAsNow,
    DFixed,
}

const NIGHT_COLUMNS: [(&str, &str, NightColumn); 3] = [
    (
        "before",
        "before: pre-#422 uniform haze",
        NightColumn::Before,
    ),
    (
        "d-as-now",
        "D as now: blue far chroma at every key",
        NightColumn::DAsNow,
    ),
    (
        "d-fixed",
        "D fixed: violet/lilac far at night and dusk",
        NightColumn::DFixed,
    ),
];

/// The sun elevations of the dusk/night board, in degrees: the dusk and night keys.
const NIGHT_SUNS: [(&str, f64); 2] = [("dusk", 0.0), ("night", -8.0)];

/// The time-of-day keys' ground visibility as multiples of noon's: night and dusk are clearest
/// and midday is haziest, as the old uniform haze's ratios had it (1/300 at night to 1/160 at
/// noon), kept inside the reach of the finite exponential layer so every key still half-fades.
const KEY_VISIBILITY: [f64; 5] = [1.35, 1.30, 1.20, 1.08, 1.0];

/// The pre-#422 uniform extra-haze look: 1/300 per metre at night to 1/160 at midday, fading to
/// the sky in the ray's direction (uniform with height, cool 0).
fn before_look() -> Look {
    let base = Look::HERO_B;
    let mut air = base.atmosphere.expect("hero light B has an atmosphere");
    let visibilities = [
        std::f64::consts::LN_2 * 300.0,
        std::f64::consts::LN_2 * 290.0,
        std::f64::consts::LN_2 * 270.0,
        std::f64::consts::LN_2 * 200.0,
        std::f64::consts::LN_2 * 160.0,
    ];
    for (key, visibility) in air.tint.keys.iter_mut().zip(visibilities) {
        key.haze_visibility = visibility as f32;
        key.haze_height = 0.0;
        key.haze_cool = 0.0;
        key.haze_far = [1.0; 3];
    }
    Look {
        atmosphere: Some(air),
        ..base
    }
}

/// D as it landed on 2026-12-16: the blue far chroma at every key, before the review's per-key
/// violet/lilac fix.
fn d_as_now_look() -> Look {
    let base = Look::HERO_B;
    let mut air = base.atmosphere.expect("hero light B has an atmosphere");
    for key in &mut air.tint.keys {
        key.haze_far = HAZE_FAR_BLUE_VIOLET;
    }
    Look {
        atmosphere: Some(air),
        ..base
    }
}

/// The extra-haze look for `variant`, with each time-of-day key's ground visibility scaled from
/// noon's by [`KEY_VISIBILITY`]. The `today` column keeps the pre-#422 uniform haze of 1/300 to
/// 1/160 per metre even after D became the default, so the board can still be rendered beside it.
fn look_for(variant: Variant) -> Look {
    let Some(visibility) = variant.visibility_m else {
        return before_look();
    };
    let base = Look::HERO_B;
    let mut air = base.atmosphere.expect("hero light B has an atmosphere");
    for (key, scale) in air.tint.keys.iter_mut().zip(KEY_VISIBILITY) {
        key.haze_visibility = (visibility * scale) as f32;
        key.haze_height = variant.height_m;
        key.haze_cool = variant.cool;
        if let Some(far) = variant.far {
            key.haze_far = far;
        }
    }
    Look {
        atmosphere: Some(air),
        ..base
    }
}

/// The look of one column of the dusk/night board.
fn night_look(column: NightColumn) -> Look {
    match column {
        NightColumn::Before => before_look(),
        NightColumn::DAsNow => d_as_now_look(),
        NightColumn::DFixed => Look::HERO_B,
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

/// One cell of a board, drawn under `look` at `elevation`.
fn render_one(
    gpu: &mut Offscreen,
    camera: &Camera,
    look: Look,
    elevation: f64,
    settle: u32,
) -> render::Image {
    gpu.set_look(look);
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

/// Writes a board grid from its column headers and rows of `(row label, image per column)`.
fn board_grid(
    path: &Path,
    title: &str,
    columns: &[&str],
    rows: &[(String, Vec<render::Image>)],
) -> Result<(), Box<dyn Error>> {
    let cell_w = rows[0].1[0].width;
    let cell_h = rows[0].1[0].height;
    let label_w = (title.chars().count() as u32 * 12 + 16).max(
        rows.iter()
            .map(|(label, _)| label.chars().count() as u32 * 12 + 16)
            .max()
            .unwrap_or(0),
    );
    let header_h = 34u32;
    let board_w = label_w + cell_w * columns.len() as u32;
    let board_h = header_h + cell_h * rows.len() as u32;
    let mut board = render::Image {
        width: board_w,
        height: board_h,
        rgba: vec![24; (board_w * board_h * 4) as usize],
    };
    for (c, name) in columns.iter().enumerate() {
        let x = label_w + c as u32 * cell_w + 4;
        draw_text(&mut board, x as usize, 4, 2, name, [240, 240, 240, 255]);
    }
    for (r, (label, images)) in rows.iter().enumerate() {
        let y = header_h + r as u32 * cell_h;
        draw_text(
            &mut board,
            8,
            (y + 8) as usize,
            2,
            label,
            [220, 220, 220, 255],
        );
        for (c, image) in images.iter().enumerate() {
            paste(&mut board, image, label_w + c as u32 * cell_w, y);
        }
    }
    write_png(path, &board)?;
    Ok(())
}

/// Renders both boards: the main noon/hero board (`board.png`) and the dusk/night board with
/// before, D as now and D fixed (`board-dusk-night.png`), their cells, and `variants.txt`.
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
    let mut main_cells: Vec<(&str, &str, &str, &str, render::Image)> = Vec::new();
    let mut night_cells: Vec<(&str, &str, &str, &str, render::Image)> = Vec::new();
    for (view_name, primary_found) in [("spawn-ground", &spawn), ("range-500m-3km", &range500)] {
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
        for (height_name, camera) in &cameras {
            for (sun_name, elevation) in SUNS {
                for variant in VARIANTS {
                    let cell_t = Instant::now();
                    let image = render_one(&mut gpu, camera, look_for(variant), elevation, settle);
                    let dir = out.join(variant.slug);
                    std::fs::create_dir_all(&dir)?;
                    let file = format!("{view_name}-{height_name}-{sun_name}.png");
                    write_png(&dir.join(&file), &image)?;
                    eprintln!(
                        "  {view_name} {height_name} {sun_name} {}: {:.1} s",
                        variant.slug,
                        cell_t.elapsed().as_secs_f64()
                    );
                    main_cells.push((view_name, height_name, sun_name, variant.slug, image));
                }
            }
            for (sun_name, elevation) in NIGHT_SUNS {
                for (column_slug, _, column) in NIGHT_COLUMNS {
                    let cell_t = Instant::now();
                    let image = render_one(&mut gpu, camera, night_look(column), elevation, settle);
                    let dir = out.join("dusk-night").join(column_slug);
                    std::fs::create_dir_all(&dir)?;
                    let file = format!("{view_name}-{height_name}-{sun_name}.png");
                    write_png(&dir.join(&file), &image)?;
                    eprintln!(
                        "  dusk-night {view_name} {height_name} {sun_name} {column_slug}: {:.1} s",
                        cell_t.elapsed().as_secs_f64()
                    );
                    night_cells.push((view_name, height_name, sun_name, column_slug, image));
                }
            }
        }
    }
    // The main board: six view rows by five variant columns.
    let main_rows: Vec<(String, Vec<render::Image>)> = [
        ("spawn-ground", "ground", "noon"),
        ("spawn-ground", "ground", "hero8"),
        ("range-500m-3km", "500m", "noon"),
        ("range-500m-3km", "500m", "hero8"),
        ("range-500m-3km", "3km", "noon"),
        ("range-500m-3km", "3km", "hero8"),
    ]
    .into_iter()
    .map(|(view, height, sun)| {
        let images = VARIANTS
            .iter()
            .map(|variant| {
                main_cells
                    .iter()
                    .find(|(v, h, s, slug, _)| {
                        *v == view && *h == height && *s == sun && *slug == variant.slug
                    })
                    .map(|(_, _, _, _, img)| img.clone())
                    .unwrap_or_else(|| {
                        panic!("missing main cell {view} {height} {sun} {}", variant.slug)
                    })
            })
            .collect();
        (format!("{height} {sun}"), images)
    })
    .collect();
    let board_path = out.join("board.png");
    let column_names: Vec<&str> = VARIANTS.iter().map(|v| v.slug).collect();
    board_grid(&board_path, "Haze board (#422)", &column_names, &main_rows)?;

    // The dusk/night board: six view rows by three columns (before, D as now, D fixed).
    let night_rows: Vec<(String, Vec<render::Image>)> = [
        ("spawn-ground", "ground", "dusk"),
        ("spawn-ground", "ground", "night"),
        ("range-500m-3km", "500m", "dusk"),
        ("range-500m-3km", "500m", "night"),
        ("range-500m-3km", "3km", "dusk"),
        ("range-500m-3km", "3km", "night"),
    ]
    .into_iter()
    .map(|(view, height, sun)| {
        let images = NIGHT_COLUMNS
            .iter()
            .map(|(slug, _, _)| {
                night_cells
                    .iter()
                    .find(|(v, h, s, c, _)| *v == view && *h == height && *s == sun && *c == *slug)
                    .map(|(_, _, _, _, img)| img.clone())
                    .unwrap_or_else(|| panic!("missing night cell {view} {height} {sun} {slug}"))
            })
            .collect();
        (format!("{height} {sun}"), images)
    })
    .collect();
    let night_board_path = out.join("board-dusk-night.png");
    let night_columns: Vec<&str> = NIGHT_COLUMNS.iter().map(|(s, _, _)| *s).collect();
    board_grid(
        &night_board_path,
        "Haze dusk/night board (#422 review)",
        &night_columns,
        &night_rows,
    )?;

    // The values, per column and per time-of-day key.
    let mut values = String::new();
    values.push_str("# Haze board (#422) values\n");
    values.push_str("# `ground half-fade` is the distance along a horizontal ray at the ground at which the extra haze has optical depth ln 2.\n");
    let labels = ["night -8", "dusk 0", "hero 8", "afternoon 28", "midday 60"];
    let elevations = [-8.0f32, 0.0, 8.0, 28.0, 60.0];
    let write_look = |values: &mut String, name: &str, label: &str, look: Look| {
        values.push_str(&format!("\n[{name}] {label}\n"));
        let air = look.atmosphere.expect("hero light B has an atmosphere");
        let ground = f64::from(air.ground_radius);
        for (label, elev) in labels.iter().zip(elevations) {
            let key = air.tint.at(elev.to_radians().sin());
            let density = key.haze_per_metre(air.ground_radius);
            let vis = half_fade_distance(f64::from(density), f64::from(key.haze_height), ground);
            values.push_str(&format!(
                "  {label:>12}: haze_per_metre {:.6e}, half-fade {:.1} m, visibility {:.1} m, layer height {:.0} m, far cool {:.2}, far chroma [{:.2}, {:.2}, {:.2}]\n",
                density, vis, key.haze_visibility, key.haze_height, key.haze_cool,
                key.haze_far[0], key.haze_far[1], key.haze_far[2]
            ));
        }
    };
    for variant in VARIANTS {
        write_look(&mut values, variant.slug, variant.label, look_for(variant));
    }
    for (slug, label, column) in NIGHT_COLUMNS {
        write_look(
            &mut values,
            &format!("dusk-night/{slug}"),
            label,
            night_look(column),
        );
    }
    std::fs::write(out.join("variants.txt"), &values)?;
    eprintln!(
        "wrote {} and {} ({} + {} cells, {:.0} s)\n{}",
        board_path.display(),
        night_board_path.display(),
        main_cells.len(),
        night_cells.len(),
        began.elapsed().as_secs_f64(),
        values
    );
    Ok(board_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use render::atmosphere::{Atmosphere, haze_ground_density};

    #[test]
    fn variant_d_is_the_landed_hero_tint_and_matches_the_board_formula() {
        let d = VARIANTS
            .iter()
            .copied()
            .find(|v| v.slug.starts_with("04-d"))
            .unwrap();
        let board = look_for(d);
        let landed = Look::HERO_B;
        assert_eq!(board, landed);
        let air = landed.atmosphere.unwrap();
        let ground = f64::from(air.ground_radius);
        for (i, scale) in KEY_VISIBILITY.into_iter().enumerate() {
            let key = air.tint.keys[i];
            let want_visibility = 18_000.0 * scale;
            assert!(
                (f64::from(key.haze_visibility) - want_visibility).abs() < 1.0,
                "key {i}: visibility {} against {want_visibility}",
                key.haze_visibility
            );
            assert_eq!(key.haze_height, d.height_m);
            assert_eq!(key.haze_cool, d.cool);
            let want = haze_ground_density(want_visibility, d.height_m as f64, ground);
            let got = f64::from(key.haze_per_metre(air.ground_radius));
            assert!(
                (got / want - 1.0).abs() < 1e-5,
                "key {i}: density {got} against {want}"
            );
        }
        assert_ne!(
            Atmosphere::HERO.tint,
            Atmosphere::PHYSICAL.tint,
            "the landed look has the haze tint"
        );
    }

    #[test]
    fn d_as_now_differs_from_d_fixed_only_in_the_violet_dusk_and_night_keys() {
        let now = d_as_now_look();
        let fixed = Look::HERO_B;
        let (now, fixed) = (now.atmosphere.unwrap().tint, fixed.atmosphere.unwrap().tint);
        for i in 0..5 {
            assert_eq!(
                now.keys[i].haze_visibility, fixed.keys[i].haze_visibility,
                "key {i}"
            );
            assert_eq!(now.keys[i].haze_height, fixed.keys[i].haze_height);
            assert_eq!(now.keys[i].haze_cool, fixed.keys[i].haze_cool);
            assert_eq!(now.keys[i].sky_horizon, fixed.keys[i].sky_horizon);
            if i < 2 {
                assert_ne!(now.keys[i].haze_far, fixed.keys[i].haze_far, "key {i}");
                assert!(
                    fixed.keys[i].haze_far[0] > fixed.keys[i].haze_far[1],
                    "key {i} is not violet: {:?}",
                    fixed.keys[i].haze_far
                );
            } else {
                assert_eq!(now.keys[i].haze_far, fixed.keys[i].haze_far, "key {i}");
            }
        }
    }
}
