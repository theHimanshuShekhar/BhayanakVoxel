//! WGSL sources. WGSL has no includes, so a module's source is `trace.wgsl` (and, for the
//! kernels that draw, `common.wgsl`) joined with the file that uses it; the upscaler needs
//! neither. Every module is
//! validated by naga in the tests below, with no GPU needed.

use std::borrow::Cow;

/// `trace(ray) -> Hit`, the one entry point the rest of the renderer calls.
#[cfg(test)]
const TRACE: &str = include_str!("shaders/trace.wgsl");

/// The water's animated normal, as a pure function with no binding (#368): the waves, the river's
/// flow-mapped ripple, the Fresnel term. A test runs it alone; `water.wgsl` calls it, and both views
/// are joined with the two.
#[cfg(test)]
pub const WATER_WAVES: &str = include_str!("shaders/water_waves.wgsl");

/// Primary visibility: the compute kernel that casts one ray per pixel and writes the G-buffer.
pub const PRIMARY: &str = concat!(
    include_str!("shaders/trace.wgsl"),
    "\n",
    include_str!("shaders/common.wgsl"),
    "\n",
    include_str!("shaders/primary.wgsl")
);

/// Primary's light: the kernels that compute the smooth normals (#202), cast the sun's shadow rays
/// (#52), find the bounce light and the emitters' and keep the radiance cache (#54), and then shade
/// the lit image from the G-buffer, as linear light. It has the sampling module for the sun's and
/// the bounce's samples, which are the Reference's sequence, and the emitters the Reference samples.
pub const SHADE: &str = concat!(
    include_str!("shaders/trace.wgsl"),
    "\n",
    include_str!("shaders/common.wgsl"),
    "\n",
    include_str!("shaders/sampling.wgsl"),
    "\n",
    include_str!("shaders/specular.wgsl"),
    "\n",
    include_str!("shaders/atmosphere_model.wgsl"),
    "\n",
    include_str!("shaders/sky.wgsl"),
    "\n",
    include_str!("shaders/emitters.wgsl"),
    "\n",
    include_str!("shaders/cache.wgsl"),
    "\n",
    include_str!("shaders/cloud_shadow.wgsl"),
    "\n",
    include_str!("shaders/water_waves.wgsl"),
    "\n",
    include_str!("shaders/water.wgsl"),
    "\n",
    include_str!("shaders/sun.wgsl"),
    "\n",
    include_str!("shaders/shade.wgsl"),
    "\n",
    include_str!("shaders/gi.wgsl")
);

/// The display transform (#202): auto-exposure, bloom and the tone curve, on either view's linear
/// image. It reads no Planet and no light of its own, so it is a module of its own.
pub const POST: &str = include_str!("shaders/post.wgsl");

/// The reference path tracer: the compute kernel that adds one sample per pixel.
pub const PATHTRACE: &str = concat!(
    include_str!("shaders/trace.wgsl"),
    "\n",
    include_str!("shaders/common.wgsl"),
    "\n",
    include_str!("shaders/sampling.wgsl"),
    "\n",
    include_str!("shaders/specular.wgsl"),
    "\n",
    include_str!("shaders/atmosphere_model.wgsl"),
    "\n",
    include_str!("shaders/sky.wgsl"),
    "\n",
    include_str!("shaders/emitters.wgsl"),
    "\n",
    include_str!("shaders/water_waves.wgsl"),
    "\n",
    include_str!("shaders/water.wgsl"),
    "\n",
    include_str!("shaders/sun.wgsl"),
    "\n",
    include_str!("shaders/pathtrace.wgsl")
);

/// The atmosphere's tables (#53): the kernels that fill the transmittance, multi-scattering,
/// sky-view, ground-sky and aerial perspective tables and the sky's cumulative distribution, from
/// the atmosphere's model (which the views read the tables of too: sky.wgsl). It reads no Planet.
pub const ATMOSPHERE: &str = concat!(
    include_str!("shaders/atmosphere_model.wgsl"),
    "\n",
    include_str!("shaders/atmosphere.wgsl")
);

/// The Primary view's clouds (#335): the pass between `shade` and `post`, which marches the cloud
/// layers over the G-buffer's hit distance and composites over the lit image. It has no ray: it
/// reads the G-buffer, the lit image and textures, so it is the same on the hardware and the
/// compute backends. It is joined from the files that `hazed` and the sky's tables need (the
/// Planet's walk is in `trace.wgsl` and no kernel of this module calls it).
pub const CLOUDS: &str = concat!(
    include_str!("shaders/trace.wgsl"),
    "\n",
    include_str!("shaders/common.wgsl"),
    "\n",
    include_str!("shaders/atmosphere_model.wgsl"),
    "\n",
    include_str!("shaders/sky.wgsl"),
    "\n",
    include_str!("shaders/clouds.wgsl")
);

/// Random numbers and the distributions the path tracer samples. It needs nothing else, so tests
/// can compile it alone.
#[cfg(test)]
pub const SAMPLING: &str = include_str!("shaders/sampling.wgsl");

/// Primary's denoiser (#55): temporal accumulation and the variance-guided à-trous filter, on the
/// two noisy signals of its light. It reads no Planet and no source of light of its own, so it is a
/// module of its own, like the upscaler.
pub const DENOISE: &str = include_str!("shaders/denoise.wgsl");

/// The temporal upscaler: the compute kernel that builds the output image from the traced one.
pub const UPSCALE: &str = include_str!("shaders/upscale.wgsl");

/// Sharpens the upscaled image (#489), after the upscaler.
pub const SHARPEN: &str = include_str!("shaders/sharpen.wgsl");

/// Copies the traced image to the window.
pub const BLIT: &str = include_str!("shaders/blit.wgsl");

/// Casts caller-supplied rays through `trace()`.
pub const PROBE: &str = concat!(
    include_str!("shaders/trace.wgsl"),
    "\n",
    include_str!("shaders/probe.wgsl")
);

/// How much of the sky reaches the camera, for its exposure (#486).
pub const SKY_PROBE: &str = concat!(
    include_str!("shaders/trace.wgsl"),
    "\n",
    include_str!("shaders/sky_probe.wgsl")
);

/// The hardware backend of `trace()` (#50): ray queries over the bricks' boxes (`hw.rs`). Joined to
/// a module that has `trace.wgsl` in it by [`hardware`].
const TRACE_HW: &str = include_str!("shaders/trace_hw.wgsl");

/// The pass that makes the hardware backend's boxes on the GPU (`hw::BoxPass`, #236): trace.wgsl's
/// scene buffers and `find_region`, and `box_main`.
#[cfg(test)]
pub fn boxes() -> String {
    boxes_paged(28, 4)
}

/// [`boxes`] for a device's brick paging (#438).
pub fn boxes_paged(page_shift: u32, pages: u32) -> String {
    format!(
        "{}\n{}",
        paged(include_str!("shaders/trace.wgsl"), page_shift, pages),
        include_str!("shaders/hw_boxes.wgsl")
    )
}

/// The way round a crash in lavapipe's driver, llvmpipe (#712), for its kernels only: no other
/// driver is given a changed source. In Mesa 25.2.8 (LLVM 20.1.2, as CI has it) a kernel whose
/// first use of a storage buffer is inside its branches and loops can reach that use through a
/// null descriptor, and the process ends with a segmentation fault. A use of the buffer at the
/// kernel's start, where every lane runs, makes the address before any branch. It changes nothing
/// that the kernel computes.
pub fn llvmpipe<'a>(source: &'a str, entry_point: &str) -> Cow<'a, str> {
    if !CACHE_KERNELS.contains(&entry_point) {
        return Cow::Borrowed(source);
    }
    let name = format!("fn {entry_point}(");
    assert_eq!(source.matches(&name).count(), 1, "{entry_point}");
    let at = source.find(&name).expect("the kernel");
    // The body starts on the line after its brace; a Windows checkout ends lines with CRLF.
    let brace = at + source[at..].find('{').expect("the kernel's body");
    let body = brace + source[brace..].find('\n').expect("the kernel's body") + 1;
    // Never true: the cache has `CACHE_SLOTS` slots. The read of its length is what counts.
    const TOUCH: &str = "    if arrayLength(&gi_cache) == 0u { return; }\n";
    Cow::Owned(format!("{}{TOUCH}{}", &source[..body], &source[body..]))
}

/// The kernels of [`SHADE`] that look the radiance cache up from inside branches and loops.
const CACHE_KERNELS: [&str; 4] = ["gi_trace", "shade_pass", "water_pass", "specular"];

/// `source` with its brick bindings replaced by `pages` separate storage buffers selected by
/// `page_shift` (#438) that the high bits of a brick's word offset pick. Every source that has
/// `trace.wgsl` in it has the block `// BEGIN BRICK PAGES` to `// END BRICK PAGES`.
pub fn paged(source: &str, page_shift: u32, pages: u32) -> String {
    assert!(pages >= 1, "a shader needs at least one brick page");
    assert!((10..=28).contains(&page_shift), "{page_shift} page shift");
    const BEGIN: &str = "// BEGIN BRICK PAGES";
    const END: &str = "// END BRICK PAGES";
    assert_eq!(source.matches(BEGIN).count(), 1, "the brick page block");
    assert_eq!(source.matches(END).count(), 1, "the brick page block");
    let start = source.find(BEGIN).expect("begin marker");
    let stop = source.find(END).expect("end marker") + END.len();
    let mut block = String::from("// BEGIN BRICK PAGES\n");
    for i in 0..pages {
        block.push_str(&format!(
            "@group(0) @binding({}) var<storage, read> bricks_{}: array<u32>;\n",
            4 + i,
            i
        ));
    }
    block.push_str("\nfn brick_word(at: u32) -> u32 {\n");
    if pages == 1 {
        // The low page count is compiled apart: one page needs no shift, mask or compare.
        block.push_str("    return bricks_0[at];\n");
    } else {
        let mask = (1u64 << page_shift) - 1;
        block.push_str(&format!(
            "    let page = at >> {page_shift}u;\n    let index = at & {mask}u;\n"
        ));
        for i in 0..pages {
            block.push_str(&format!(
                "    if page == {i}u {{\n        return bricks_{i}[index];\n    }}\n"
            ));
        }
        block.push_str("    return 0u;\n");
    }
    block.push_str("}\n// END BRICK PAGES");
    format!("{}{}{}", &source[..start], block, &source[stop..])
}

/// `source` (a module with `trace.wgsl` in it) with `trace_within`, the one function that walks the
/// Planet, replaced by the ray-query one: the compute walk is kept as `trace_within_compute`. The
/// shadow rays' `occluded` is the ray-query one (`occluded_any_hit`) with `any_hit_shadows` and
/// else the compute walk's pass-through over the ray-query nearest hit: both cross foliage the
/// same way (#402). The module needs the device's `EXPERIMENTAL_RAY_QUERY` (see [`crate::hw`])
/// and a bind group 2 made by `hw::HwScene`.
pub fn hardware(source: &str, any_hit_shadows: bool) -> String {
    const WALK: &str = "fn trace_within(ray: Ray, reach_t: f32) -> Hit {";
    const OCCLUDED: &str =
        "fn occluded(ray: Ray, reach_t: f32, grass: f32, max_depth: u32) -> f32 {";
    assert_eq!(source.matches(WALK).count(), 1, "trace.wgsl's trace_within");
    assert_eq!(source.matches(OCCLUDED).count(), 1, "trace.wgsl's occluded");
    let occluded = if any_hit_shadows {
        "fn occluded(ray: Ray, reach_t: f32, grass: f32, max_depth: u32) -> f32 { return occluded_any_hit(ray, reach_t, grass, max_depth); }"
    } else {
        "fn occluded(ray: Ray, reach_t: f32, grass: f32, max_depth: u32) -> f32 { return occluded_compute(ray, reach_t, grass, max_depth); }"
    };
    format!(
        "enable wgpu_ray_query;\n{}\n{}\n{occluded}\n",
        source
            .replace(
                WALK,
                "fn trace_within_compute(ray: Ray, reach_t: f32) -> Hit {"
            )
            .replace(
                OCCLUDED,
                "fn occluded_compute(ray: Ray, reach_t: f32, grass: f32, max_depth: u32) -> f32 {"
            ),
        TRACE_HW
    )
}

#[cfg(test)]
mod tests {
    use naga::valid::{Capabilities, ValidationFlags, Validator};

    use super::*;

    /// Parses and validates `source`, returning its entry point names.
    fn entry_points(source: &str) -> Vec<String> {
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        Validator::new(ValidationFlags::all(), Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        module.entry_points.iter().map(|e| e.name.clone()).collect()
    }

    #[test]
    fn llvmpipes_kernels_that_read_the_cache_touch_it_first_and_stay_valid() {
        // A Windows checkout can have the shaders with CRLF line ends.
        let lf = SHADE.replace("\r\n", "\n");
        let crlf = lf.replace('\n', "\r\n");
        for source in [&lf, &crlf] {
            for entry in entry_points(source) {
                let patched = llvmpipe(source, &entry);
                let touched = CACHE_KERNELS.contains(&entry.as_str());
                assert_eq!(matches!(patched, Cow::Owned(_)), touched, "{entry}");
                entry_points(&patched);
            }
        }
    }

    #[test]
    fn the_cloud_kernels_are_valid_wgsl() {
        assert_eq!(
            entry_points(CLOUDS),
            [
                "noise_init",
                "march_pass",
                "resolve_pass",
                "composite_pass",
                "copy_pass",
                "shadow_fill",
                "sky_clouds_pass",
                "sky_mirror_pass",
                "cache_fill"
            ]
        );
    }

    #[test]
    fn the_cloud_kernels_never_walk_the_planet_so_they_are_the_same_on_both_backends() {
        // The pass reads the G-buffer, the lit image and textures: no `trace(` call, no scene
        // binding, no ray query. That is what makes it one pass on the hardware and the compute
        // backends (ADR 0013).
        let clouds = include_str!("shaders/clouds.wgsl");
        for source in [
            "trace(",
            "scene.",
            "bricks[",
            "brick_word(",
            "bricks_",
            "ray_query",
            "rayQuery",
            "frame.sun",
        ] {
            assert!(
                !clouds
                    .lines()
                    .filter(|l| !l.trim_start().starts_with("//"))
                    .any(|l| l.contains(source)),
                "clouds.wgsl uses {source}"
            );
        }
        assert!(!CLOUDS.contains("enable wgpu_ray_query"));
        // One function is a Cloud's light, called from the march, so that the Reference (slice 4)
        // can call the very same one.
        assert_eq!(CLOUDS.matches("fn cloud_light(").count(), 1);
    }

    #[test]
    fn the_primary_kernel_is_valid_wgsl_and_calls_trace() {
        assert_eq!(entry_points(PRIMARY), ["primary"]);
        assert!(PRIMARY.contains("fn trace(ray: Ray) -> Hit"));
        assert!(PRIMARY.contains("trace(ray)"));
    }

    #[test]
    fn the_shade_kernels_are_valid_wgsl_and_cast_their_shadow_rays_from_one_occluded_call_in_one_kernel()
     {
        assert_eq!(
            entry_points(SHADE),
            [
                "gi_resolve",
                "normals",
                "shadows",
                "mist_sun",
                "shade_pass",
                "water_pass",
                "specular",
                "gi_samples",
                "gi_trace"
            ]
        );
        // The smooth normal reads the Planet through `solid_at` of trace.wgsl, and the light is
        // drawn from what primary visibility found: the only rays of `shade.wgsl` are the sun's
        // shadow rays, in `shadows`, one call of sun_seen() (`sun.wgsl`: occluded(), trace()'s
        // question of how much light gets through anything in the way, foliage included, which the
        // hardware backend answers with ray queries) in a loop over `frame.light.w` rays, and
        // nothing else there casts one (the bounce's and the emitters' are `gi.wgsl`'s).
        let kernel = include_str!("shaders/shade.wgsl");
        let calls = |source: &str, call: &str| {
            source
                .lines()
                .filter(|l| !l.trim().starts_with("//") && l.contains(call))
                .count()
        };
        assert_eq!(calls(kernel, "occluded("), 0);
        assert_eq!(calls(kernel, "sun_seen("), 1);
        assert_eq!(calls(include_str!("shaders/sun.wgsl"), "occluded("), 1);
        let shadows = kernel
            .split("fn shadows(")
            .nth(1)
            .and_then(|rest| rest.split("\nfn ").next())
            .expect("a shadows kernel");
        assert!(shadows.contains("sun_seen("));
        assert!(shadows.contains("for (var k = 0u;") && shadows.contains("frame.light.w"));
    }

    #[test]
    fn the_post_module_is_valid_wgsl_and_touches_neither_the_planet_nor_the_accumulation() {
        assert_eq!(
            entry_points(POST),
            [
                "exposure",
                "exposure_adapt",
                "bloom_down",
                "bloom_h",
                "bloom_v",
                "tone"
            ]
        );
        for storage in [
            "trace(",
            "scene.",
            "bricks[",
            "brick_word(",
            "bricks_",
            "accum",
            "frame.",
        ] {
            assert!(!POST.contains(storage), "post.wgsl reads {storage}");
        }
    }

    #[test]
    fn the_reference_kernel_is_valid_wgsl_and_sees_the_planet_only_through_trace() {
        assert_eq!(entry_points(PATHTRACE), ["reference"]);
        let kernel = include_str!("shaders/pathtrace.wgsl");
        // One call for the path's rays and one for the shadow rays.
        assert!(kernel.matches("trace(").count() >= 2);
        // Nothing of how the Planet is stored, so a hardware ray tracing backend can replace
        // trace() without touching the lighting.
        for storage in [
            "scene.",
            "table[",
            "regions[",
            "brick_refs",
            "bricks[",
            "brick_word(",
            "bricks_",
        ] {
            assert!(!kernel.contains(storage), "pathtrace.wgsl reads {storage}");
        }
    }

    #[test]
    fn the_atmosphere_module_is_valid_wgsl_and_sees_neither_the_planet_nor_a_view() {
        assert_eq!(
            entry_points(ATMOSPHERE),
            [
                "transmittance_kernel",
                "multiscatter_kernel",
                "sky_view_kernel",
                "ground_sky_kernel",
                "cdf_kernel",
                "aerial_kernel"
            ]
        );
        for view in [
            "trace(",
            "scene.",
            "bricks[",
            "brick_word(",
            "bricks_",
            "accum[",
            "frame.",
        ] {
            assert!(!ATMOSPHERE.contains(view), "atmosphere.wgsl reads {view}");
        }
    }

    #[test]
    fn the_sampling_module_is_valid_wgsl_on_its_own() {
        // Only helper functions: it validates, and has no entry point.
        assert_eq!(entry_points(SAMPLING), Vec::<String>::new());
    }

    #[test]
    fn the_denoise_kernels_are_valid_wgsl_and_touch_neither_the_planet_nor_a_source_of_light() {
        assert_eq!(
            entry_points(DENOISE),
            ["denoise_temporal", "denoise_atrous"]
        );
        for source in [
            "trace(",
            "scene.",
            "bricks[",
            "brick_word(",
            "bricks_",
            "frame.",
            "sky(",
            "emission(",
            "sun_radiance",
        ] {
            assert!(!DENOISE.contains(source), "denoise.wgsl reads {source}");
        }
    }

    #[test]
    fn the_upscale_kernel_is_valid_wgsl_and_does_not_touch_the_planet() {
        assert_eq!(entry_points(UPSCALE), ["upscale_pass"]);
        assert!(!UPSCALE.contains("trace("));
    }

    #[test]
    fn the_sharpening_kernel_is_valid_wgsl_and_does_not_touch_the_planet() {
        assert_eq!(entry_points(SHARPEN), ["sharpen_pass"]);
        assert!(!SHARPEN.contains("trace("));
    }

    #[test]
    fn the_blit_shader_is_valid_wgsl() {
        assert_eq!(entry_points(BLIT), ["vertex", "fragment"]);
    }

    #[test]
    fn the_probe_kernel_is_valid_wgsl() {
        assert_eq!(entry_points(PROBE), ["probe"]);
    }

    #[test]
    fn the_shader_and_the_scene_agree_on_how_many_levels_there_can_be() {
        let line = format!("const MAX_LEVELS = {};", crate::scene::MAX_LEVELS);
        assert!(TRACE.contains(&line), "trace.wgsl lacks {line:?}");
    }

    // -----------------------------------------------------------------------------------------
    // The contract's table of lighting features (ADR 0005, "Lighting features").
    //
    // How features are listed: the shader says it. A whole-line `// lighting: <feature>` comment,
    // naming a row of the ADR's table, must stand on one of the two lines directly above (a
    // comment at the end of a line does not count; one comment covers the next two lines, so one
    // term to a line) for:
    //   - every read of a source of light, by the identifiers in `READS` (the sun, the sky, a
    //     Material's emission, the Voxel's colour), and that comment must name that source's
    //     feature;
    //   - every call of `trace(`, which is how light is found (the camera ray, a bounce, a shadow
    //     ray, an ambient-occlusion ray all pass through it), with any row;
    //   - every line of `shade()` (Primary's light) but its control flow, so that a constant term, like the flat 0.25
    //     ambient, has its row too, and every line of `radiance()` that changes `light`.
    // It scans the whole source of each view's kernel, `PRIMARY` and `PATHTRACE`: `common.wgsl`,
    // `sampling.wgsl` and any file that is added to either. A binding that is not in `BINDINGS`
    // fails it (a radiance cache, a light buffer): whoever adds one decides there whether it
    // carries light, and gives it a row. And a shader file that no list knows fails it.
    //
    // What it cannot see: a source of light with its own name in a function that is neither
    // `shade` nor `radiance`, and a marked line whose comment is wrong about the feature (a `trace(`
    // may carry any row). Review is what is left for those.

    const ADR: &str = include_str!("../../../docs/adr/0005-reference-view-contract.md");

    /// The lighting features of the ADR's table, lower-cased, with their states.
    fn table_rows() -> Vec<(String, String)> {
        let table = ADR
            .split("### Lighting features")
            .nth(1)
            .expect("the ADR has a lighting features section")
            .split("\n### ")
            .next()
            .unwrap();
        table
            .lines()
            .filter(|l| l.starts_with('|'))
            .skip(2) // the header and its rule
            .map(|l| {
                let cells: Vec<&str> = l.trim_matches('|').split('|').map(str::trim).collect();
                (cells[0].to_lowercase(), cells[1].to_lowercase())
            })
            .collect()
    }

    /// What reads a source of light, and the feature it is: an identifier of the shaders.
    const READS: [(&str, &str); 22] = [
        ("frame.sun", "sun and shadows"),
        // The sun's light at the hit, which `shadows` wrote: the lit image's read of it.
        ("textureLoad(sun_weights", "sun and shadows"),
        // Primary's bounce light: what `gi_trace` wrote for the lit image, and the radiance cache's
        // light (#54).
        ("textureLoad(gi_light", "bounce light"),
        ("cache_incident(", "bounce light"),
        // The denoiser's result as the lit image reads it (#55): the two signals, filtered, which
        // carry the light of their own rows.
        ("denoised_gi(", "bounce light"),
        ("denoised_sun(", "sun and shadows"),
        ("sky(", "sky and atmosphere"),
        // The sun-free table that a ray that has bounced reads, and the air between the camera and
        // its first hit.
        ("escaped_sky(", "sky and atmosphere"),
        ("reflected_sky(", "sky and atmosphere"),
        ("hazed(", "sky and atmosphere"),
        // The Primary's cloud pass (#335): a Cloud's light is one function, `cloud_light`, which the
        // march calls, and the sun-free sky's light at the cloud's height is read from the
        // ground-sky table through `sky_table(`.
        ("cloud_light(", "clouds"),
        // The cloud shadow map (#336): what the clouds over a place take of the key light and of the
        // sky's, read where a place is lit (`shade_pass` and the bounce light's two feeds), after the
        // denoiser. The shadow map's own fill is the clouds pass's.
        ("cloud_shadow_at(", "clouds"),
        ("cloud_sky_dim(", "clouds"),
        ("sky_table(", "sky and atmosphere"),
        // The moon's disc and halo and the stars, which the camera ray sees where it finds no
        // hit (#203). The moon's *light* is the key light, read as `frame.sun`.
        ("night_marks(", "moon and stars"),
        // The stars alone, as a water mirror shows them (the moon's disc is the key light's).
        ("water_night_stars(", "moon and stars"),
        // The water's look (#368): the first hit's surface (the animated normal, Fresnel and foam) and
        // the sky a mirror sees with the sun's disc, one function each for both views.
        ("water_surface(", "water"),
        ("water_see_through(", "water"),
        ("water_sky(", "water"),
        ("emission(", "emissive voxels"),
        ("surface_albedo(", "per-voxel colour variation"),
        ("varied_albedo(", "per-voxel colour variation"),
    ];

    /// The bindings the shaders have, none of which is a source of light that has no row. A new
    /// one fails the check until it is added here with a decision.
    const BINDINGS: [&str; 66] = [
        "scene",
        "table",
        "regions",
        "brick_refs",
        "bricks",
        "bricks_0",
        "bricks_1",
        "bricks_2",
        "bricks_3",
        "camera",
        "output",
        "frame",
        "materials",
        "accum",
        "gbuffer",
        "surface",
        "shading_normals_out",
        "shading_normals",
        // The sun's light at each hit (`shadows` writes it, `shade_pass` reads it): carries
        // "Sun and shadows", whose row it is covered by.
        "sun_weights_out",
        "sun_weights",
        // The falls' feet (`mist_sun` reads them) and the sun's share at each one's mist, which it
        // writes and the cloud pass lights the mist by: "Sun and shadows", marked at its rays.
        "mist_feet",
        "mist_sun_out",
        "probe_rays",
        // The atmosphere's tables (sky.wgsl reads them; atmosphere.wgsl fills them): the sky and the
        // air, covered by the "Sky and atmosphere" row, whose reads (`sky(`, `escaped_sky(`,
        // `hazed(`) are the only ones.
        "atmo",
        "sky_view",
        "aerial_scatter",
        "aerial_transmittance",
        "ground_sky",
        "mirror_sky",
        "sky_cdf",
        "sky_sampler",
        // The emissive Voxels' boxes and their light tree (#54, #405): the data of the lights,
        // covered by the "Emissive Voxels" row. The light itself is read through `emission(`,
        // which is marked wherever it is.
        "emitters",
        // Primary's radiance cache (#54: `gi_cache`, the light on the world's faces, which `gi_trace`
        // fills and reads and `gi_resolve` folds the frame's samples into), and the incident light
        // that `gi_trace` writes for the lit image (`gi_out`, read as `gi_light`): all of them are
        // "Bounce light", whose row they are covered by. The cache's light is read through
        // `cache_incident(`, and the texture through `textureLoad(gi_light`; both are marked.
        "gi_cache",
        "gi_out",
        "gi_light",
        // The frame's samples of the two signals (`gi_samples` writes the incident light and the
        // sun's weight, read from `gi_light` and `sun_weights`, marked there) and what `shade_pass`
        // lights the image with (the denoiser's result of them, or the samples as they are, #55):
        // "Bounce light" and "Sun and shadows", read through `denoised_gi(` and `denoised_sun(`.
        "samples_out",
        "denoised_light",
        // The water's two images (#369): the albedo seen through the water and the traced mirror's
        // light, written by `water_pass` and read by `shade_pass`; the "Water" row's.
        "water_albedo",
        "water_mirror",
        "water_albedo_out",
        "water_mirror_out",
        "glossy_out",
        "glossy",
        // The Primary's cloud pass (#335): its uniform (the key light's direction and radiance are
        // read from it by `cloud_light`'s caller, marked there), the lit image it composites over,
        // its history and the noise that erodes the density. They carry the "Clouds" row's light,
        // read through `cloud_light(` and the composite's store, both marked.
        "cu",
        "lit_in",
        "cur_w",
        "cur_aux_w",
        "hist_r",
        "hist_aux_r",
        "hist_w",
        "hist_aux_w",
        "cur_r",
        "cur_aux_r",
        "noise",
        "nsamp",
        "counters",
        "noise_w",
        // The composite's image, which `copy_pass` writes over the lit image as it is: the light was
        // marked where the composite made it.
        "cloud_out",
        // The cloud shadow map (#336): the fill's output (`shadow_w`), the uniform and the map that
        // the lit image's two feeds read through `cloud_shadow_at(`, marked wherever it is, and the
        // sun-free sky table with and without the clouds (`ground_sky_clear` is read by the march
        // through `sky_table(`; `ground_sky_w` is the clouded copy that the sky pass writes).
        "ground_sky_clear",
        "ground_sky_w",
        "shadow_w",
        "cloud_shadow_u",
        "cloud_shadow_map",
        "ground_sky_clear_out",
        // The density cache (#337): the generation that the light marches and the shadow fill read as the
        // extinction a metre (a stand-in for the density function, which has no light of its own), and the
        // one being filled.
        "cloud_cache",
        "cache_w",
    ];

    /// The shader files, all of them known: a new one is neither of a view nor checked until it is
    /// listed here.
    const FILES: [&str; 27] = [
        "trace.wgsl",
        // The hardware backend's boxes, made on the GPU (#236): lights nothing, joined to trace.wgsl by `boxes`.
        "hw_boxes.wgsl",
        // The hardware backend of trace() (#50): lights nothing, joined to trace.wgsl by `hardware`.
        "trace_hw.wgsl",
        "common.wgsl",
        "sampling.wgsl",
        "specular.wgsl",
        "primary.wgsl",
        "shade.wgsl",
        "post.wgsl",
        "pathtrace.wgsl",
        "probe.wgsl",
        // The camera's sky share (#486): lights nothing.
        "sky_probe.wgsl",
        "upscale.wgsl",
        // RCAS over the upscaled image (#489): lights nothing.
        "sharpen.wgsl",
        "blit.wgsl",
        // The atmosphere's tables: sky.wgsl is read by both views and checked with each; the
        // model and its kernels carry no view's light of their own.
        "sky.wgsl",
        "atmosphere_model.wgsl",
        "atmosphere.wgsl",
        // The emissive Voxels as lights (#54): read by both views, checked with each.
        "emitters.wgsl",
        // Primary's bounce light (#54): the radiance cache and the kernel that finds the light.
        "cache.wgsl",
        "gi.wgsl",
        // Primary's denoiser (#55): a module of its own over the two signals, which reads no source
        // of light.
        "denoise.wgsl",
        // Primary's clouds (#335): a pass of its own, joined as `CLOUDS`, whose Cloud light is the
        // "Clouds" row.
        "clouds.wgsl",
        // The cloud shadow map's reads (#336): joined to the lit image's kernels as `SHADE` is, the
        // "Clouds" row's.
        "cloud_shadow.wgsl",
        // The water's look (#368): the pure normal and the hit's surface, joined to both views, whose
        // light is the "Water" row's.
        "water_waves.wgsl",
        "water.wgsl",
        // The sun's rules that both views share (#806): joined to `SHADE` and `PATHTRACE`, and
        // checked with each.
        "sun.wgsl",
    ];

    /// Whether `line` (trimmed, code) contains `needle` as a call or member, not in `fn needle(`.
    fn reads(line: &str, needle: &str) -> bool {
        !line.starts_with("//")
            && !line.starts_with("fn ")
            && line.match_indices(needle).any(|(at, _)| {
                // not the tail of a longer name: `varied_albedo(` is not a read of `albedo(`.
                !line[..at]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_alphanumeric() || c == '_')
            })
    }

    /// The shader files that `PRIMARY` and `PATHTRACE` are joined from, in order (a test holds
    /// that they are), so that a problem is reported as `file:line` of the file that has it.
    const PRIMARY_FILES: [(&str, &str); 3] = [
        ("trace.wgsl", include_str!("shaders/trace.wgsl")),
        ("common.wgsl", include_str!("shaders/common.wgsl")),
        ("primary.wgsl", include_str!("shaders/primary.wgsl")),
    ];
    const SHADE_FILES: [(&str, &str); 14] = [
        ("trace.wgsl", include_str!("shaders/trace.wgsl")),
        ("common.wgsl", include_str!("shaders/common.wgsl")),
        ("sampling.wgsl", include_str!("shaders/sampling.wgsl")),
        ("specular.wgsl", include_str!("shaders/specular.wgsl")),
        (
            "atmosphere_model.wgsl",
            include_str!("shaders/atmosphere_model.wgsl"),
        ),
        ("sky.wgsl", include_str!("shaders/sky.wgsl")),
        ("emitters.wgsl", include_str!("shaders/emitters.wgsl")),
        ("cache.wgsl", include_str!("shaders/cache.wgsl")),
        (
            "cloud_shadow.wgsl",
            include_str!("shaders/cloud_shadow.wgsl"),
        ),
        ("water_waves.wgsl", include_str!("shaders/water_waves.wgsl")),
        ("water.wgsl", include_str!("shaders/water.wgsl")),
        ("sun.wgsl", include_str!("shaders/sun.wgsl")),
        ("shade.wgsl", include_str!("shaders/shade.wgsl")),
        ("gi.wgsl", include_str!("shaders/gi.wgsl")),
    ];
    const CLOUD_FILES: [(&str, &str); 5] = [
        ("trace.wgsl", include_str!("shaders/trace.wgsl")),
        ("common.wgsl", include_str!("shaders/common.wgsl")),
        (
            "atmosphere_model.wgsl",
            include_str!("shaders/atmosphere_model.wgsl"),
        ),
        ("sky.wgsl", include_str!("shaders/sky.wgsl")),
        ("clouds.wgsl", include_str!("shaders/clouds.wgsl")),
    ];
    const PATHTRACE_FILES: [(&str, &str); 11] = [
        ("trace.wgsl", include_str!("shaders/trace.wgsl")),
        ("common.wgsl", include_str!("shaders/common.wgsl")),
        ("sampling.wgsl", include_str!("shaders/sampling.wgsl")),
        ("specular.wgsl", include_str!("shaders/specular.wgsl")),
        (
            "atmosphere_model.wgsl",
            include_str!("shaders/atmosphere_model.wgsl"),
        ),
        ("sky.wgsl", include_str!("shaders/sky.wgsl")),
        ("emitters.wgsl", include_str!("shaders/emitters.wgsl")),
        ("water_waves.wgsl", include_str!("shaders/water_waves.wgsl")),
        ("water.wgsl", include_str!("shaders/water.wgsl")),
        ("sun.wgsl", include_str!("shaders/sun.wgsl")),
        ("pathtrace.wgsl", include_str!("shaders/pathtrace.wgsl")),
    ];

    /// The problems with the `files` of a kernel against `rows`, each as `file:line: ...`.
    fn lighting_problems(files: &[(&str, &str)], rows: &[(String, String)]) -> Vec<String> {
        files
            .iter()
            .flat_map(|(name, source)| file_problems(name, source, rows))
            .collect()
    }

    /// The problems with one file.
    fn file_problems(file: &str, source: &str, rows: &[(String, String)]) -> Vec<String> {
        let raw: Vec<&str> = source.lines().collect();
        let lines: Vec<&str> = raw.iter().map(|l| l.trim()).collect();
        let mut problems = Vec::new();
        // The features named by whole-line comments on the two lines before line `i`.
        let marks = |i: usize| -> Vec<String> {
            (i.saturating_sub(2)..i)
                .filter_map(|j| lines[j].strip_prefix("// lighting:"))
                .map(|f| f.trim().to_lowercase())
                .collect()
        };
        for (i, line) in lines.iter().enumerate() {
            if let Some(feature) = line.strip_prefix("// lighting:") {
                let feature = feature.trim().to_lowercase();
                if !rows.iter().any(|(row, _)| *row == feature) {
                    problems.push(format!(
                        "{file}:{}: `{feature}` has no row in ADR 0005's table",
                        i + 1
                    ));
                }
            }
        }
        let mut in_function = "";
        for (i, line) in lines.iter().enumerate() {
            if let Some(rest) = line.strip_prefix("fn ") {
                in_function = rest.split('(').next().unwrap();
            } else if raw[i] == "}" {
                in_function = "";
            }
            let code = !line.is_empty() && !line.starts_with("//") && *line != "}";
            for (identifier, feature) in READS {
                if reads(line, identifier) && !marks(i).iter().any(|m| m == feature) {
                    problems.push(format!(
                        "{file}:{}: reads `{identifier}` with no whole-line `// lighting: {feature}` \
                         comment on one of the two lines above: {line}",
                        i + 1
                    ));
                }
            }
            let finds_light = reads(line, "trace(");
            let is_light = code
                && ((in_function == "shade"
                    && !line.starts_with("fn ")
                    && !["if ", "} else", "for ", "while ", "loop"]
                        .iter()
                        .any(|c| line.starts_with(c)))
                    || (in_function == "radiance"
                        && ["light +=", "light -=", "light *=", "light ="]
                            .iter()
                            .any(|c| line.starts_with(c))));
            if (finds_light || is_light) && marks(i).is_empty() {
                problems.push(format!(
                    "{file}:{}: light is found or added with no whole-line `// lighting:` comment on \
                     one of the two lines above: {line}",
                    i + 1
                ));
            }
            if line.starts_with("@group(") {
                let name = line
                    .split("var")
                    .nth(1)
                    .and_then(|v| v.split(':').next())
                    .map(|v| v.rsplit(['>', ' ']).next().unwrap_or(v).trim())
                    .unwrap_or("");
                if !BINDINGS.contains(&name) {
                    problems.push(format!(
                        "{file}:{}: the binding `{name}` is not one the check knows; say whether it \
                         carries light",
                        i + 1
                    ));
                }
            }
        }
        problems
    }

    /// `lighting_problems` of one piece of source.
    fn problems_of(source: &str, rows: &[(String, String)]) -> Vec<String> {
        lighting_problems(&[("source", source)], rows)
    }

    #[test]
    fn the_files_that_are_checked_are_the_ones_the_kernels_are_joined_from() {
        let join =
            |files: &[(&str, &str)]| files.iter().map(|(_, s)| *s).collect::<Vec<_>>().join("\n");
        assert_eq!(join(&PRIMARY_FILES), PRIMARY);
        assert_eq!(join(&SHADE_FILES), SHADE);
        assert_eq!(join(&PATHTRACE_FILES), PATHTRACE);
        assert_eq!(join(&CLOUD_FILES), CLOUDS);
    }

    #[test]
    fn the_adrs_table_has_the_rows_the_views_are_held_to() {
        let rows = table_rows();
        assert!(rows.len() >= 10, "{rows:?}");
        for (_, feature) in READS {
            assert!(
                rows.iter().any(|(row, _)| row == feature),
                "no row for {feature}"
            );
        }
        for (feature, state) in &rows {
            assert!(
                [
                    "exact",
                    "approximate, shared model",
                    "shared",
                    "primary only",
                    "absent"
                ]
                .contains(&state.as_str()),
                "{feature}: state {state:?}"
            );
        }
    }

    #[test]
    fn every_lighting_feature_in_primary_and_the_reference_has_a_row_in_the_adrs_table() {
        let rows = table_rows();
        for (name, files) in [
            ("Primary", &PRIMARY_FILES[..]),
            ("Primary's light", &SHADE_FILES[..]),
            ("Primary's clouds", &CLOUD_FILES[..]),
            ("the Reference", &PATHTRACE_FILES[..]),
        ] {
            let problems = lighting_problems(files, &rows);
            assert!(problems.is_empty(), "{name}: {problems:#?}");
        }
        // And both really name some: the check is not passing on an empty shader. (Primary's sky and
        // haze functions are in sky.wgsl now, where the call sites carry the tags, so it names 3.)
        for source in [PRIMARY, SHADE, PATHTRACE] {
            assert!(source.matches("// lighting:").count() >= 3);
        }
    }

    #[test]
    fn every_shader_file_is_one_the_lighting_check_knows() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/shaders");
        for entry in std::fs::read_dir(dir).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            assert!(
                FILES.contains(&name.as_str()),
                "{name} is a new shader: join it to PRIMARY or PATHTRACE, which the lighting check \
                 reads, or list it in FILES as one that lights nothing"
            );
        }
    }

    #[test]
    fn a_feature_primary_has_is_in_the_reference_unless_the_table_says_otherwise() {
        // The table's rule for how a feature enters: in the same PR, the Reference view gets it, or
        // the table says what it is: shared data, or Primary's alone (a stand-in the Reference does
        // not have, and the views that show it are out of the gate). Absent is for features that
        // neither view has, so Primary may not name one.
        let named = |source: &str| -> Vec<String> {
            source
                .lines()
                .filter_map(|l| l.trim().strip_prefix("// lighting:"))
                .map(|f| f.trim().to_lowercase())
                .collect()
        };
        // The kernels' own files, not `common.wgsl`, which both are joined from: a feature marked
        // there would count for the Reference whichever kernel it was for.
        let reference = named(include_str!("shaders/pathtrace.wgsl"));
        let primary = [
            named(include_str!("shaders/primary.wgsl")),
            named(include_str!("shaders/shade.wgsl")),
            named(include_str!("shaders/gi.wgsl")),
            named(include_str!("shaders/clouds.wgsl")),
        ]
        .concat();
        for feature in primary {
            let state = table_rows()
                .into_iter()
                .find(|(row, _)| *row == feature)
                .map(|(_, state)| state)
                .unwrap_or_else(|| panic!("`{feature}` has no row"));
            assert_ne!(
                state, "absent",
                "Primary has `{feature}`, which the table calls absent"
            );
            assert!(
                state == "shared" || state == "primary only" || reference.contains(&feature),
                "Primary has `{feature}` ({state}) and the Reference view does not"
            );
        }
    }

    #[test]
    fn a_lighting_feature_with_no_row_fails_the_check() {
        let rows = table_rows();
        // A feature that Primary's shader names and the table does not have.
        let ambient = "// lighting: Ambient occlusion\nlet ao = 1.0;";
        assert_eq!(
            problems_of(ambient, &rows),
            ["source:1: `ambient occlusion` has no row in ADR 0005's table"]
        );
        // The same with the name: it passes.
        let marked = "// lighting: Sky and atmosphere\nreturn sky(dir);";
        assert!(problems_of(marked, &rows).is_empty());
    }

    #[test]
    fn a_source_of_light_read_without_its_comment_fails_the_check() {
        let rows = table_rows();
        let has = |source: &str, what: &str| {
            let problems = problems_of(source, &rows);
            assert!(
                problems.iter().any(|p| p.contains(what)),
                "{source:?} gives {problems:?}, not {what}"
            );
        };
        // A read that is not marked.
        has("fn f() {\n    return sky(dir);\n}", "reads `sky(`");
        // A second, unmarked read of a source that the shader names elsewhere: the old check
        // passed it, because the name was in the file.
        has(
            "// lighting: Sky and atmosphere\nlet a = sky(d);\nlet x = 1.0;\nlet y = 2.0;\nlet b = sky(e);",
            "source:5: reads `sky(`",
        );
        // A read marked as another feature.
        has(
            "// lighting: Emissive Voxels\nlet a = sky(d);",
            "reads `sky(`",
        );
        // A new ray: ambient occlusion, a shadow ray of another light.
        has("fn shade() {\n    let ao = trace(r);\n}", "light is found");
        has("let ao = trace(r);", "light is found");
        // A constant term of Primary's light, the flat ambient.
        has(
            "fn shade() {\n    let k = 0.25;\n}",
            "light is found or added",
        );
        // A term of the Reference's light.
        has(
            "fn radiance() {\n    light += vec3<f32>(0.1);\n}",
            "light is found or added",
        );
        // A comment at the end of the line is not a whole-line comment: it does not count.
        has(
            "let a = sky(d); // lighting: Sky and atmosphere",
            "source:1: reads `sky(`",
        );
        // A buffer of light: a radiance cache.
        has(
            "@group(1) @binding(9) var<storage, read_write> radiance_cache: array<vec4<f32>>;",
            "the binding `radiance_cache`",
        );
        // The marked versions pass, and a name that only ends like a source does not count.
        for fine in [
            "// lighting: Ambient term\nlet k = 0.25;",
            "// lighting: Geometry (LOD and what is loaded)\nlet h = trace(r);",
            "let c = base_sky(d);",
            "@group(1) @binding(3) var<storage, read_write> accum: array<vec4<f32>>;",
        ] {
            assert_eq!(problems_of(fine, &rows), Vec::<String>::new(), "{fine}");
        }
        // Inside `shade`, one comment covers a line and the two after it, no more.
        has(
            "fn shade() {\n    // lighting: Ambient term\n    let a = 0.25;\n    let b = 1.0;\n    let c = 2.0;\n    let d = 3.0;\n}",
            "source:6: light is found",
        );
    }

    #[test]
    fn primary_and_the_reference_take_their_water_from_the_one_function() {
        // The animated normal, the Fresnel term, the foam and the mirror's sky are defined once, in
        // the water modules both views are joined with, and each view calls `water_surface` and
        // `water_sky` and has no water look of its own (ADR 0005's "Water" row).
        let water = include_str!("shaders/water.wgsl");
        let waves = include_str!("shaders/water_waves.wgsl");
        for definition in [
            "fn water_surface(",
            "fn water_sky(",
            "fn water_foam(",
            "fn water_see_through(",
            "fn water_straight_on(",
            "fn water_kind(",
            "fn water_lighting_normal(",
        ] {
            assert_eq!(water.matches(definition).count(), 1, "{definition}");
        }
        for definition in [
            "fn water_normal_at(",
            "fn water_fresnel(",
            "fn water_see_through_blend(",
            "fn water_transparency(",
            "fn water_look(",
            "fn water_tint(",
            "fn water_fall_streak(",
        ] {
            assert_eq!(waves.matches(definition).count(), 1, "{definition}");
        }
        for (name, source) in [
            ("shade.wgsl", include_str!("shaders/shade.wgsl")),
            ("pathtrace.wgsl", include_str!("shaders/pathtrace.wgsl")),
        ] {
            assert!(source.contains("water_surface("), "{name} does not call it");
            assert!(source.contains("water_sky("), "{name} has its own mirror");
            assert!(
                source.contains("water_lighting_normal("),
                "{name} does not light the water's body from the shared normal"
            );
            // A water mirror or shadow ray that finds a step of its own staircase traces past it
            // (#386), and a shadow ray from water also passes through foliage (#402), in both
            // views (`occluded_past_stairs` combines the two in water.wgsl).
            assert!(water.contains("fn occluded_past_stairs("));
            if name == "shade.wgsl" {
                assert!(source.contains("trace_past_stairs(start, hit, frame.gi_reach.x)"));
                assert!(source.contains(
                    "occluded_past_stairs(water_sun_ray(ray, hit, to_sun), hit, 3.4e38, frame.gi.w)"
                ));
            } else {
                assert!(source.contains("trace_past_stairs(ray, mirror_origin, 3.4e38)"));
                assert!(source.contains(
                    "occluded_past_stairs(water_sun_ray(ray, hit, to_sun), hit, 3.4e38, frame.gi.w)"
                ));
            }
            // The water's colour is the straight-on ray's, from the one function, in both: Primary's
            // `water_pass` and the Reference's first hit.
            let colour = if name == "shade.wgsl" {
                "water_see_through("
            } else {
                "water_see_through(first, hit"
            };
            assert!(source.contains(colour), "{name} has its own water colour");
            let source = source.replace("fn water_pass(", "");
            for own in [
                "fn water_",
                "water_straight_on(",
                "water_transparency(",
                "water_tint(",
                "water_normal_at(",
                "water_fresnel(",
                "water_foam(",
            ] {
                assert!(!source.contains(own), "{name} has its own water: {own}");
            }
        }
        // Both kernels are joined with both modules.
        for (name, joined) in [("SHADE", SHADE), ("PATHTRACE", PATHTRACE)] {
            assert!(joined.contains(waves) && joined.contains(water), "{name}");
        }
    }

    #[test]
    fn the_water_mirror_sees_the_surfaces_sky_with_the_moon_counted_once() {
        // `water_sky` reads the sky as the water's own surface sees it (`reflected_sky`, the finer table of `escaped_sky`'s sky: the camera's
        // `sky` is the sky from the camera's height and up, and has the moon's disc, which the mirror
        // also gets from the key light's disc), the stars alone from the night's marks, and the one disc.
        let water = include_str!("shaders/water.wgsl").replace("\r\n", "\n");
        let from = water.find("fn water_sky(").expect("water_sky");
        let body = &water[from..];
        let body = &body[..body.find("\n}\n").expect("its end")];
        assert!(body.contains("reflected_sky("), "{body}");
        assert!(body.contains("water_night_stars("), "{body}");
        assert!(body.contains("water_sun_disc("), "{body}");
        for not in [" sky(", "night_marks(", "moon_light("] {
            assert!(!body.contains(not), "the mirror reads `{not}`: {body}");
        }
        // The Reference's mirror takes the direction the one function gave it, with no fold of its own.
        let pathtrace = include_str!("shaders/pathtrace.wgsl");
        assert!(pathtrace.contains("water_leave(ray, hit, water)"));
        assert!(water.contains("leave(ray, left, surface.reflected)"));
        assert!(!pathtrace.contains("var away"));
    }

    #[test]
    fn primary_and_the_reference_shade_their_first_hit_with_the_one_smooth_normal() {
        // The smooth normal is defined once, in the code both views share, and both views reach it
        // through `water_lighting_normal`: the Primary's `normals` pass and the Reference's first
        // hit call the very same function, so a coarse level's slope is shaded alike in both
        // (ADR 0005, #433).
        let common = include_str!("shaders/common.wgsl");
        assert_eq!(common.matches("fn smooth_normal(").count(), 1);
        assert_eq!(common.matches("fn shading_normal(").count(), 1);
        let trace_wgsl = include_str!("shaders/trace.wgsl");
        assert_eq!(trace_wgsl.matches("fn solid_at_drawn(").count(), 1);
        assert_eq!(common.matches("solid_at_drawn(").count(), 1);
        let water = include_str!("shaders/water.wgsl");
        assert_eq!(common.matches("fn water_lighting_normal(").count(), 0);
        assert_eq!(water.matches("fn water_lighting_normal(").count(), 1);
        assert_eq!(water.matches("shading_normal(hit)").count(), 1);
        for (name, source) in [
            ("shade.wgsl", include_str!("shaders/shade.wgsl")),
            ("pathtrace.wgsl", include_str!("shaders/pathtrace.wgsl")),
        ] {
            assert!(
                source.contains("water_lighting_normal("),
                "{name} does not shade its first hit with the shared normal"
            );
            assert!(
                !source.contains("fn water_lighting_normal("),
                "{name} has its own"
            );
            assert!(!source.contains("fn smooth_normal("), "{name} has its own");
        }
    }

    #[test]
    fn primary_and_the_reference_take_their_colours_from_the_one_function() {
        // Neither view has a colour function of its own: both call `surface_albedo`, which is
        // defined once, in the code they share, and which is the only caller of `varied_albedo`.
        let common = include_str!("shaders/common.wgsl");
        assert_eq!(common.matches("fn surface_albedo(").count(), 1);
        assert_eq!(common.matches("fn varied_albedo(").count(), 1);
        for (name, source) in [
            ("primary.wgsl", include_str!("shaders/primary.wgsl")),
            ("shade.wgsl", include_str!("shaders/shade.wgsl")),
            ("pathtrace.wgsl", include_str!("shaders/pathtrace.wgsl")),
        ] {
            assert!(
                source.contains("surface_albedo("),
                "{name} does not call it"
            );
            assert!(
                !source.contains("fn surface_albedo("),
                "{name} defines its own"
            );
            assert!(
                !source.contains("varied_albedo("),
                "{name} has its own colours"
            );
            assert!(
                !source.contains("albedo(hit.material"),
                "{name} reads a base colour"
            );
        }
        assert_eq!(common.matches("varied_albedo(hit.material").count(), 1);
    }

    #[test]
    fn trace_is_defined_exactly_once() {
        assert_eq!(TRACE.matches("fn trace(").count(), 1);
        for other in [
            include_str!("shaders/common.wgsl"),
            include_str!("shaders/sampling.wgsl"),
            include_str!("shaders/pathtrace.wgsl"),
            include_str!("shaders/primary.wgsl"),
            include_str!("shaders/shade.wgsl"),
            include_str!("shaders/gi.wgsl"),
            include_str!("shaders/cache.wgsl"),
            include_str!("shaders/emitters.wgsl"),
            include_str!("shaders/post.wgsl"),
            include_str!("shaders/probe.wgsl"),
            UPSCALE,
            SHARPEN,
            BLIT,
        ] {
            assert_eq!(other.matches("fn trace(").count(), 0);
        }
    }

    #[test]
    fn the_hardware_modules_are_valid_wgsl_with_ray_queries_and_make_spirv_and_the_compute_ones_have_none()
     {
        for (name, source, any_hit) in [
            ("primary", PRIMARY),
            ("shade", SHADE),
            ("pathtrace", PATHTRACE),
            ("probe", PROBE),
        ]
        .into_iter()
        .flat_map(|(name, source)| [(name, source, true), (name, source, false)])
        {
            // The default modules never ask the device for ray queries (lavapipe has none).
            assert!(
                !source.contains("ray_query") && !source.contains("rayQuery"),
                "{name}"
            );
            let hw = hardware(source, any_hit);
            assert_eq!(
                hw.contains("return occluded_any_hit(ray, reach_t, grass, max_depth);"),
                any_hit,
                "{name}"
            );
            assert_eq!(hw.matches("fn occluded(").count(), 1, "{name}");
            assert_eq!(hw.matches("fn trace_within(").count(), 1, "{name}");
            assert_eq!(hw.matches("fn trace_within_compute(").count(), 1, "{name}");
            let module = naga::front::wgsl::parse_str(&hw)
                .unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(&hw)));
            let info = Validator::new(ValidationFlags::all(), Capabilities::RAY_QUERY)
                .validate(&module)
                .unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(&hw)));
            // Without the capability the module is refused, which is why a device without ray
            // queries must never be given one.
            assert!(
                Validator::new(ValidationFlags::all(), Capabilities::empty())
                    .validate(&module)
                    .is_err(),
                "{name}"
            );
            // The SPIR-V backend writes it, as wgpu's Vulkan backend does (a module with pipeline
            // constants is written once they are set, which wgpu does and this does not).
            if module.overrides.is_empty() {
                let options = naga::back::spv::Options::default();
                naga::back::spv::write_vec(&module, &info, &options, None)
                    .unwrap_or_else(|e| panic!("{name}: {e}"));
            }
        }
    }

    #[test]
    fn the_paged_modules_are_valid_for_every_page_count_and_shift() {
        for (shift, pages) in [(10, 2), (20, 8), (27, 4), (28, 1), (25, 32)] {
            for source in [PRIMARY, PATHTRACE, SHADE, PROBE] {
                let paged_source = paged(source, shift, pages);
                entry_points(&paged_source);
                let hw = hardware(&paged_source, false);
                let module = naga::front::wgsl::parse_str(&hw)
                    .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&hw)));
                Validator::new(ValidationFlags::all(), Capabilities::RAY_QUERY)
                    .validate(&module)
                    .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&hw)));
            }
            let boxes = boxes_paged(shift, pages);
            assert_eq!(entry_points(&boxes), vec!["box_main".to_string()]);
        }
        // The default block is the 1 GiB, four-page layout; one page reads directly.
        assert!(PRIMARY.contains("let page = at >> 28u;"));
        assert!(PRIMARY.contains("var<storage, read> bricks_3"));
        let one = paged(PRIMARY, 28, 1);
        assert!(one.contains("return bricks_0[at];"));
        assert!(!one.contains("let page = at"));
        assert!(!one.contains("let index = at"));
    }

    /// A shader for one page has no page branch at all (#460): no shift, mask, compare or
    /// fallback in `brick_word`, and one binding. Several pages have a branch for each.
    #[test]
    fn a_one_page_shader_has_no_page_branch() {
        for source in [PRIMARY, PATHTRACE, SHADE, PROBE] {
            let one = paged(source, 28, 1);
            let start = one.find("// BEGIN BRICK PAGES").unwrap();
            let stop = one.find("// END BRICK PAGES").unwrap();
            let block = &one[start..stop];
            assert!(!block.contains("page"), "{block}");
            assert!(!block.contains(" if "), "{block}");
            assert!(!block.contains(">>"), "{block}");
            assert!(!block.contains("return 0u"), "{block}");
            assert_eq!(block.matches("var<storage, read> bricks_").count(), 1);
            assert!(block.contains("bricks_0[at]"));
            // The same module is the hardware one's too.
            assert!(!hardware(&one, false).contains("let page = at"));
            // Two pages have a branch each.
            let two = paged(source, 28, 2);
            assert_eq!(two.matches("if page == ").count(), 2);
            assert_eq!(two.matches("var<storage, read> bricks_").count(), 2);
        }
    }

    #[test]
    fn other_storage_bindings_is_the_heaviest_shader_reflections_count() {
        let storage = |source: &str| {
            let module = naga::front::wgsl::parse_str(source)
                .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
            module
                .global_variables
                .iter()
                .filter(|(_, v)| {
                    matches!(v.space, naga::AddressSpace::Storage { .. })
                        && v.binding.is_some()
                        && !v
                            .name
                            .as_deref()
                            .is_some_and(|name| name.starts_with("bricks_"))
                })
                .count() as u32
        };
        let mut worst = 0;
        for source in [PRIMARY, SHADE, PATHTRACE, PROBE] {
            worst = worst.max(storage(source));
            worst = worst.max(storage(&hardware(source, false)));
            worst = worst.max(storage(&hardware(source, true)));
        }
        worst = worst.max(storage(&boxes()));
        assert_eq!(worst, crate::paging::OTHER_STORAGE_BINDINGS);
    }

    #[test]
    fn the_box_pass_is_valid_wgsl_that_needs_no_ray_queries_and_has_its_one_entry() {
        let source = boxes();
        assert!(!source.contains("ray_query") && !source.contains("rayQuery"));
        assert_eq!(entry_points(&source), vec!["box_main".to_string()]);
        let module = naga::front::wgsl::parse_str(&source)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
        Validator::new(ValidationFlags::all(), Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
    }
    #[test]
    fn no_shader_names_gi_reach_and_the_sun_reach_equals_the_bounce_ceiling() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/shaders");
        let mut seen = 0usize;
        for entry in std::fs::read_dir(&dir).expect("the shaders folder") {
            let path = entry.expect("a shader entry").path();
            if path.extension().and_then(|e| e.to_str()) != Some("wgsl") {
                continue;
            }
            let source = std::fs::read_to_string(&path).expect("a shader source");
            seen += 1;
            assert!(
                !source.contains("GI_REACH"),
                "{} names GI_REACH; a bounce or mirror ray reads frame.gi_reach.x (#406)",
                path.display()
            );
        }
        assert!(seen >= 20, "only {seen} shader files were read");
        let gi = include_str!("shaders/gi.wgsl");
        let at = gi
            .find("const GI_SUN_REACH =")
            .expect("gi.wgsl's GI_SUN_REACH");
        let rest = gi[at + "const GI_SUN_REACH =".len()..].trim_start();
        let value: f64 = rest
            .split(';')
            .next()
            .expect("GI_SUN_REACH's value")
            .trim()
            .trim_end_matches('f')
            .parse()
            .expect("GI_SUN_REACH is a number");
        assert_eq!(
            value,
            f64::from(crate::GiReach::CEILING.voxels),
            "GI_SUN_REACH must equal the bounce ceiling {} (#406)",
            crate::GiReach::CEILING.voxels
        );
    }

    #[test]
    fn the_frame_struct_and_its_rust_uniform_have_the_same_fields_in_the_same_order() {
        let common = include_str!("shaders/common.wgsl");
        let at = common.find("struct Frame {").expect("common.wgsl's Frame");
        let body = &common[at + "struct Frame {".len()..];
        let end = body.find("\n}").expect("Frame's end");
        let mut wgsl: Vec<(String, usize)> = Vec::new();
        let mut offset = 0usize;
        for line in body[..end].lines() {
            let line = line.split("//").next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let (name, ty) = line.split_once(':').expect("a field of Frame");
            let ty = ty.trim().trim_end_matches(',').trim();
            assert!(
                ty.starts_with("vec4<"),
                "Frame.{} is {ty}; the layout check expects vec4 fields",
                name.trim()
            );
            offset = offset.next_multiple_of(16);
            wgsl.push((name.trim().to_string(), offset));
            offset += 16;
        }
        let wgsl_size = offset.next_multiple_of(16);
        let (rust, rust_size) = crate::tracer::frame_wgsl_layout();
        assert_eq!(
            wgsl.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
            rust.iter().map(|(n, _)| *n).collect::<Vec<_>>(),
            "Frame's field names or order differ from FrameUniform"
        );
        assert_eq!(
            wgsl.iter().map(|(_, o)| *o).collect::<Vec<_>>(),
            rust.iter().map(|(_, o)| *o).collect::<Vec<_>>(),
            "Frame's field offsets differ from FrameUniform"
        );
        assert_eq!(
            wgsl_size, rust_size,
            "Frame's size differs from FrameUniform"
        );
    }
}
