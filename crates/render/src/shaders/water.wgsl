// The water's look at a hit, which both views take from here (#368, docs/water.md, ADR 0014, ADR 0005's
// "Water" row): the animated normal (water_waves.wgsl: the waves, the river's flow, the Fresnel
// term), the shore foam, and the light of a mirror that escapes to the sky. Primary's `shade_pass` and
// the Reference's `radiance` call `water_surface` for the first hit of a camera path and nothing else:
// a later hit on water is an ordinary diffuse surface in both (the first-hit rule, ADR 0005's ledger).
//
// And the water's colour (#369): the straight-on ray under the surface finds the bed, and the water's
// albedo is the bed's where the water is clear and the body's tint where it is not
// (`water_see_through`, with the pure blend in water_waves.wgsl). Primary's `water_pass` and the
// Reference's `radiance` both call it, for the first hit of a camera path.
//
// Every read of a source of light needs a whole-line `// lighting:` comment (shaders.rs): the sun
// (`frame.sun`) is "Sun and shadows", the sky "Sky and atmosphere", the rest here "Water".

// The id of the water Material (materials.toml, scene.rs's tests): a hit on it is a water surface.
const WATER_MATERIAL = 27u;
// How far from a Voxel of water the foam's test looks for a solid one that is not water, in Voxels
// along the four directions of the surface's plane, and the reach of the foam from a shore in Voxels
// (about 20 cm).
const FOAM_REACH = 4;
// Foam is drawn out to FOAM_END_M metres from the camera, and fades out over the last FOAM_FADE_M of
// it (the smooth normal's 24 to 30 m).
const FOAM_END_M = 30.0;
const FOAM_FADE_M = 6.0;
// A crisp white that sits with the hazy pastel sky.
const FOAM_WHITE = vec3<f32>(0.95, 0.97, 0.98);
// A fall's streaks are whiter than flat water (this share of FOAM_WHITE) and brighter (this much
// added to the body's colour); a falling face is 0 on flat water, so it changes nothing there (#370).
const FALL_WHITE = 0.85;
const FALL_BRIGHTEN = 0.55;
// The chosen look and its per-body leans live in water_waves.wgsl (`water_look`, #386): the body's
// colours, falloff, foam, glint and transparency are one shared look both views call.

// What the first hit on water is shaded with.
struct WaterSurface {
    // The animated normal (the face's where the surface is not an up face).
    normal: vec3<f32>,
    // The mirrored direction of the view about it, kept above the surface and on `face`'s side, so
    // that it is the direction a ray can leave that face along (`water_leave`) in either view.
    reflected: vec3<f32>,
    // The plane's own mirror: kept above the surface only, not turned to `face`'s side, which on the
    // tilted grid is off the plane. The Moon's path lies in it (#621).
    plane: vec3<f32>,
    // The ripples that break the Moon's path: their tilt in the plane, and in w the spread of those
    // too small for the pixel (`water_glitter_tilt`).
    glitter: vec4<f32>,
    // The face the mirror leaves by: the hit's own, or the tread over a side face of the staircase
    // (`water_tread`).
    face: vec3<f32>,
    // The share of the light that the surface mirrors, less the foam's (the foam is a diffuse white).
    fresnel: f32,
    // How much of the surface is foam, 0 to 1 (the shore's foam and a fall's foot).
    foam: f32,
    // How much the face is a fall's streaked curtain, 0 to 1 (0 on flat water and other faces, #370).
    streak: f32,
    // Whether the face is a side face of a wall of water (water over its Voxel, `face` more than 60
    // degrees from the surface's up): its mirror is the sky's alone, in both views. A fall's curtain
    // face is a real vertical surface and keeps its ray.
    riser: bool,
    // The body's glint scale (the look's, water_waves.wgsl), which scales the sun's disc in the mirror.
    glint: f32,
}

// Whether a hit on `material` is a hit on water: water, or a Voxel that stands in it (#531), so the
// surface is unbroken over a sea Plant that reaches it.
fn is_water(material: u32) -> bool {
    return material == WATER_MATERIAL || is_waterlogged(material);
}

// Whether what `material_at` found is a solid that is not water: no brick listed, air and water are not.
fn is_bed_material(material: u32) -> bool {
    return material != NO_MATERIAL && material != AIR_MATERIAL && material != WATER_MATERIAL;
}

// Whether it is a shore: a solid that reaches out of the water, not one that stands in it (#531).
fn is_shore_material(material: u32) -> bool {
    return is_bed_material(material) && !is_waterlogged(material);
}

// The Planet's up at the hit's Voxel: away from the centre, which is the origin. Where there is no
// Planet (a flat test scene: no sea radius) it is the face's normal.
fn water_surface_up(hit: Hit) -> vec3<f32> {
    if frame.water_wind.w <= 0.0 {
        return hit.normal;
    }
    let from_centre = vec3<f32>(hit.voxel) + vec3<f32>(0.5);
    return from_centre / max(length(from_centre), 1.0);
}

// How many metres the Voxel is above the sea, for the entry of a water face that has none (`water_read`).
fn water_metres_over_sea(hit: Hit) -> f32 {
    if frame.water_wind.w <= 0.0 {
        return 1.0e6;
    }
    let from_centre = vec3<f32>(hit.voxel) + vec3<f32>(0.5);
    return (length(from_centre) - frame.water_wind.w) / WATER_VOXELS_PER_M;
}

// The level of the Voxels the hit is in: the finest level whose bricks hold the hit's Voxel (a coarse
// hit is a Voxel 2^L wide; a level's region is 64 of its Voxels across), or `scene.level_count` for none.
fn water_hit_level(hit: Hit) -> u32 {
    for (var level = 0u; level < scene.level_count; level++) {
        if find_region(level, hit.voxel >> vec3<u32>(level + 6u)) >= 0 {
            return level;
        }
    }
    return scene.level_count;
}

// Which body's look the water face has (#386): its entry's flags say whether it is a fall, a river
// or a lake; a face with no entry is the sea within its widened band at the hit's level, and still
// water otherwise. The look's lean is chosen from this.
fn water_kind(hit: Hit, word: u32, level: u32) -> u32 {
    return water_kind_of(
        hit.water,
        word,
        water_metres_over_sea(hit),
        level,
    );
}

// The body style of a water hit: its entry word, kind and look, read once per pixel and passed to
// both `water_surface` and `water_see_through`.
struct WaterStyle {
    word: u32,
    kind: u32,
    look: WaterLook,
}

fn water_style(hit: Hit) -> WaterStyle {
    let word = water_read(hit.water, water_metres_over_sea(hit));
    // The lookup is written out here rather than calling `water_hit_level`: llvmpipe (Mesa 25.2,
    // LLVM 20.1) segfaults on that call inside this struct-returning helper, while the same loop
    // in `water_straight_on` is fine (#409 CI).
    var level = scene.level_count;
    for (var l = 0u; l < scene.level_count; l++) {
        if find_region(l, hit.voxel >> vec3<u32>(l + 6u)) >= 0 {
            level = l;
            break;
        }
    }
    let kind = water_kind(hit, word, level);
    return WaterStyle(word, kind, water_look(kind));
}

// The normal the water's body is lit with at a camera path's first hit: the surface's still plane
// (the Planet's up, no waves) for water on a Planet, so a staircase's treads and risers take the
// same sun and GI cosine (#386; a riser lit with its side face's cosine banded the sea with dark
// arcs). A flat scene with no Planet (water_wind.w <= 0) keeps the collected shading normal.
fn water_lighting_normal(hit: Hit) -> vec3<f32> {
    if is_water(hit.material) && frame.water_wind.w > 0.0 {
        let up = water_surface_up(hit);
        // Falling water is white spray, not a still plane: a steep face of a fall that looks more
        // at the sun than the sky does takes the sun on its slope, so a low sun tints it instead of
        // leaving it dark. Never less light than the still plane's.
        if ((water_style(hit).word >> 24u) & WATER_ENTRY_FALL) != 0u {
            let slope = smooth_normal(hit.voxel >> vec3<u32>(hit.level), hit.normal, hit.level, 1.0);
            // lighting: Sun and shadows
            let sun = normalize(frame.sun.xyz);
            if dot(slope, up) < WATER_FALL_STEEP && dot(slope, sun) > dot(up, sun) {
                return slope;
            }
        }
        return up;
    }
    return shading_normal(hit);
}

// The shore foam at the water Voxel of `hit`, 0 to 1: how near a solid Voxel that is not water is, in
// the four directions of the surface's plane, at the surface's own level or just under it. The nearest
// one counts, by `FOAM_REACH`, and the foam's edge is broken by the noise, which drifts with the water
// time. Nothing beyond FOAM_END_M, and a fade over the last FOAM_FADE_M. `offset` is the hit's place
// inside its Voxel and `size` the waves' (0 to 1: they widen the foam and swing its swash).
fn water_foam(hit: Hit, up: vec3<f32>, offset: vec3<f32>, size: f32, time: f32, strength: f32) -> f32 {
    let dist_m = hit.t / WATER_VOXELS_PER_M;
    if dist_m >= FOAM_END_M {
        return 0.0;
    }
    let a = water_axis(up);
    let b = (a + 1u) % 3u;
    let c = (a + 2u) % 3u;
    // The Voxel under the surface one: along the axis of the up, the side up points away from.
    var down = vec3<i32>(0);
    down[a] = select(1, -1, up[a] > 0.0);
    // The edge's distance in Voxels (FOAM_REACH + 1: none found).
    // The neighbours follow the surface's plane, not the grid's: on the Planet the grid's plane leaves
    // the surface by whole Voxels within the reach, and would find the bed under open shallow water.
    var nearest = FOAM_REACH + 1;
    var cache = new_brick_cache();
    for (var k = 1; k <= FOAM_REACH && nearest > FOAM_REACH; k++) {
        for (var side = 0u; side < 4u; side++) {
            var step = vec3<i32>(0);
            let t = select(c, b, side < 2u);
            step[t] = select(k, -k, (side & 1u) == 0u);
            step[a] = -i32(round(f32(step[t]) * up[t] / up[a]));
            let beside = hit.voxel + step;
            // Dry: the neighbouring column is solid at the surface, with no water over it. A bed
            // under water is not a shore: in water a Voxel or two deep, whether it is "just under"
            // changes with every step of the surface's staircase, and the foam came in stripes.
            let at = material_at(beside, &cache);
            var dry = false;
            if is_shore_material(at) {
                dry = !is_water(material_at(beside - down, &cache));
            } else if !is_water(at) {
                dry = is_shore_material(material_at(beside + down, &cache));
            }
            if dry {
                nearest = k;
                break;
            }
        }
    }
    if nearest > FOAM_REACH {
        return 0.0;
    }
    // 1 at the edge, down to 0 at the reach, broken up by the noise, which drifts, and widened and
    // narrowed by the swash, which swings with the waves' `size`. Across a switch of the frame's axis the
    // pattern is the mix of the two frames'.
    let edge = 1.0 - f32(nearest - 1) / f32(FOAM_REACH);
    let frames = water_frames(up);
    let p = water_tile_point(hit.voxel, offset, frames.a);
    var noise = water_foam_noise(p, time);
    var scale = water_foam_scale(size, p, time);
    if frames.weight < 1.0 {
        let q = water_tile_point(hit.voxel, offset, frames.a2);
        noise = mix(water_foam_noise(q, time), noise, frames.weight);
        scale = mix(water_foam_scale(size, q, time), scale, frames.weight);
    }
    let line = smoothstep(0.25, 0.6, edge * scale * (0.55 + 0.9 * noise));
    return strength * line * (1.0 - smoothstep(FOAM_END_M - FOAM_FADE_M, FOAM_END_M, dist_m));
}

// The face a water mirror leaves by. On the Planet the surface is the plane and its Voxels a
// staircase: a side face of a step (no water and nothing else over its Voxel) mirrors as the tread
// over it does, so the steps show the plane's one mirror. A side face with a Voxel over it is a wall
// (of water beside a dug hole, of a fall) and keeps its own.
fn water_tread(hit: Hit, up: vec3<f32>) -> vec3<f32> {
    let a = water_axis(up);
    var tread = vec3<i32>(0);
    tread[a] = select(-1, 1, up[a] > 0.0);
    let face = vec3<f32>(tread);
    let level = water_hit_level(hit);
    if all(hit.normal == face) || level >= scene.level_count {
        return hit.normal;
    }
    var cache = new_brick_cache();
    cache_at_level(&cache, level);
    let above = material_at((hit.voxel >> vec3<u32>(level)) + tread, &cache);
    if above != AIR_MATERIAL && above != NO_MATERIAL {
        return hit.normal;
    }
    return face;
}

// The ray that leaves the water hit `hit` along the mirror of `surface`, the one both views trace.
fn water_leave(ray: Ray, hit: Hit, surface: WaterSurface) -> Ray {
    var left = hit;
    left.normal = surface.face;
    return leave(ray, left, surface.reflected);
}

// The sun ray of a first water hit, the one both views shoot. The surface is lit as the Planet's
// plane, so the sun may be above the plane and behind the hit's face on the tilted grid: the ray would
// go back down through the water and find the bed, and the staircase's treads came out shadowed
// beside lit risers. On the Planet it starts over the staircase instead, which lies within 1.75
// Voxels (of the hit's level) over the hit's own.
fn water_sun_ray(ray: Ray, hit: Hit, to_sun: vec3<f32>) -> Ray {
    // `water_hit_level` written out, as in `water_style`, and not to be folded back into a call:
    // with the call here llvmpipe's compiled shader reads through a null descriptor and segfaults
    // (seen with Mesa 25.2.8 and LLVM 20.1, CI's; not with Mesa 25.0 and LLVM 19).
    var level = scene.level_count;
    for (var l = 0u; l < scene.level_count; l++) {
        if find_region(l, hit.voxel >> vec3<u32>(l + 6u)) >= 0 {
            level = l;
            break;
        }
    }
    if frame.water_wind.w <= 0.0 || level >= scene.level_count {
        return leave(ray, hit, to_sun);
    }
    let up = water_surface_up(hit);
    let size = f32(1u << level);
    let corner = (hit.voxel >> vec3<u32>(level)) << vec3<u32>(level);
    let over = dot(hit.position - vec3<f32>(corner - ray.cell) - vec3<f32>(0.5 * size), up);
    let start = hit.position + up * max(1.75 * size - over, 0.0);
    let whole = floor(start);
    var out: Ray;
    out.cell = ray.cell + vec3<i32>(whole);
    out.origin = start - whole;
    out.dir = to_sun;
    return out;
}

// The first hit on water, the one function both views take it from: the animated normal (the waves and
// the river's flow at the water time, the wind and the tier's layers), the Fresnel term with the Material's
// index of refraction, the mirrored direction and the foam. `ray` is the ray that found `hit`, whose
// `position` is set, and `pixel` the angle between two pixels' rays. A face that looks down keeps its
// normal and gets no foam.
fn water_surface(ray: Ray, hit: Hit, style: WaterStyle, pixel: f32) -> WaterSurface {
    var surface: WaterSurface;
    surface.normal = hit.normal;
    surface.foam = 0.0;
    surface.streak = 0.0;
    surface.riser = false;
    let up = water_surface_up(hit);
    let word = style.word;
    let look = style.look;
    surface.glint = look.glint;
    // The surface is the Planet's, not the Voxels': a sea on a sphere is a staircase whose risers are
    // side faces, and a riser that kept its face's normal would be a band of another colour. Only a
    // face that looks down (the water seen from under it) keeps the face's.
    let tilt_ok = dot(hit.normal, up) > -0.2;
    surface.face = hit.normal;
    if tilt_ok && frame.water_wind.w > 0.0 {
        surface.face = water_tread(hit, up);
    }
    let time = frame.water.x;
    // Whether the hit is on a fall's curtain (#370): it keeps its own face and its ray.
    var curtain = false;
    if tilt_ok {
        let offset = clamp(hit.position - vec3<f32>(hit.voxel - ray.cell), vec3<f32>(0.0), vec3<f32>(1.0));
        let wind = frame.water_wind.xyz;
        // The fall's streaks (#370): the steep water of a fall brick takes its own smooth normal
        // with the detail scrolled downward and stretched along the fall, and its flat water the
        // foot's foam; every other water face keeps the waves' and the river's detail. Steep is the
        // surface's, not the face's (the grid lies at any angle to the up), so a fall brick's hit
        // takes the smooth normal.
        let dist_m = hit.t / WATER_VOXELS_PER_M;
        var slope = hit.normal;
        if (((word >> 24u) & WATER_ENTRY_FALL) != 0u) {
            slope = smooth_normal(hit.voxel >> vec3<u32>(hit.level), hit.normal, hit.level, 1.0);
        }
        let fall = water_fall_streak(hit.voxel, offset, up, slope, word, time, dist_m);
        curtain = fall.face > 0.5;
        if curtain {
            surface.face = hit.normal;
            surface.normal = normalize(slope + fall.tilt);
        } else {
            surface.normal = water_normal_at(
                hit.voxel, offset, up, word, time, wind, frame.water_tier.x, dist_m,
            );
        }
        surface.streak = fall.streak;
        // The wave size is that of the wind on the surface's plane, so it is the same on every arc.
        let size = water_wave_size(length(wind - up * dot(wind, up)), water_calm(word));
        surface.foam = max(water_foam(hit, up, offset, size, time, look.foam), fall.foam);
        // Only the Moon's mirror reads it. A pixel covers more of the surface the flatter it looks.
        // lighting: Moon and stars
        if frame.moon.w <= 1.0 {
            let footprint = pixel * hit.t / WATER_VOXELS_PER_M / max(abs(dot(ray.dir, up)), 0.1);
            surface.glitter = water_glitter_tilt(hit.voxel, offset, up, time, footprint);
        }
    } else if ((word >> 24u) & WATER_ENTRY_FALL) != 0u && frame.water_wind.w > 0.0 {
        // The underside of a step of falling water, seen from below (a coarse level's steps are
        // large, and a low camera looks up at them): the same white water as the curtain, not the
        // dark mirror of what lies under it. Without this a fall was a ladder of dark bars.
        let offset = clamp(hit.position - vec3<f32>(hit.voxel - ray.cell), vec3<f32>(0.0), vec3<f32>(1.0));
        let smooth_face = smooth_normal(hit.voxel >> vec3<u32>(hit.level), hit.normal, hit.level, 1.0);
        // The curtain's outward side: the level part of the surface's normal, or of the way back to
        // the camera where the surface is nearly level.
        var outward = smooth_face - up * dot(smooth_face, up);
        if length(outward) < 0.2 {
            outward = up * dot(ray.dir, up) - ray.dir;
        }
        surface.streak = water_fall_streak(
            hit.voxel, offset, up, normalize(outward + up * 1e-4), word, time,
            hit.t / WATER_VOXELS_PER_M,
        ).streak;
    }
    // A sea Plant's surface is the water's, not its own.
    let ior = materials[WATER_MATERIAL * RECORD_VEC4S + 3u].y;
    var reflected = reflect(ray.dir, surface.normal);
    // The tilted normal can send the mirror below the surface: keep it to the surface's side (the
    // Planet's up, not the face's), and then to the side of the face it leaves by, which a ray that
    // leaves a face must be on (`leave`): the one fold both views take.
    let below = dot(reflected, up);
    if below < 0.0 {
        reflected -= 2.0 * below * up;
    }
    surface.plane = reflected;
    // A side face looks at the camera and its mirror goes away from it: folded to that face's side the
    // mirror would be turned back at the camera, and a staircase's treads and risers would show two
    // skies, in stripes. That is why a step's face is the tread's (`water_tread`); a wall's mirror
    // stays on the plane, unfolded, and is the sky's alone (`riser`): no ray leaves it in either view.
    // A fall's curtain face is a real vertical surface, not a tread of the sea's staircase.
    surface.riser = tilt_ok && dot(surface.face, up) < 0.5 && !curtain;
    let into = dot(reflected, surface.face);
    if into < 0.0 && !surface.riser {
        reflected -= 2.0 * into * surface.face;
    }
    surface.reflected = reflected;
    // The white of foam and of a fall's streaks is no mirror: at a grazing look a falling face showed
    // the dark wall across from it, in stripes on a chute's steps.
    surface.fresnel = water_fresnel(ray.dir, surface.normal, ior) * (1.0 - surface.foam)
        * (1.0 - FALL_WHITE * surface.streak);
    return surface;
}

// The body of the water's colour at the surface, with the foam over it: the Material's colour at the
// Voxel, and the foam's white where there is foam. A fall's streaked face is brighter and whiter than
// flat water (#370); on flat water `streak` is 0 and this is exactly the old mix.
fn water_body(colour: vec3<f32>, surface: WaterSurface) -> vec3<f32> {
    let bright = colour * (1.0 + FALL_BRIGHTEN * surface.streak);
    let white = clamp(surface.foam + FALL_WHITE * surface.streak * (1.0 - surface.foam), 0.0, 1.0);
    return mix(bright, FOAM_WHITE, white);
}

// The sun's disc as a mirror shows it, for the direction `dir`: its radiance where `dir` is inside
// the sun's cone, and zero outside. The disc's own radiance is the sun's light on a surface facing it
// (`sun_radiance`, albedo times it by the cosine) over the solid angle of the disc's cosine mean, so
// that a mirror of the sun and the sun's next-event sample for a diffuse surface add up to the same light.
fn water_sun_disc(dir: vec3<f32>, plane: vec3<f32>, glitter: vec4<f32>, glint: f32) -> vec3<f32> {
    // By night the key light is the Moon, and the mirror shows its path (`water_moon_path`) instead.
    // lighting: Sun and shadows
    // lighting: Moon and stars
    if frame.moon.w <= 1.0 && dot(normalize(frame.sun.xyz), frame.moon.xyz) > 0.99999 {
        // lighting: Moon and stars
        return water_moon_path(plane, glitter, frame.moon.xyz) * glint;
    }
    // lighting: Sun and shadows
    let inside = dot(dir, normalize(frame.sun.xyz)) >= frame.sun.w;
    // lighting: Sun and shadows
    let radiance = frame.sun_radiance.xyz / (2.0 * max(1.0 - frame.sun.w, 1e-6));
    return select(vec3<f32>(0.0), radiance * glint, inside);
}

// The root mean square slope of the waves too small to draw at any distance: along the line to the
// Moon, and across it (narrower, so the path is long and thin, #621).
const MOON_SPREAD = vec2<f32>(0.045, 0.028);
// What the ripples' tilts count for in those two directions.
const MOON_RIPPLE = vec2<f32>(1.4, 0.85);
// The path's brightness, as a share of the mirrored disc's: under 1, so that it is not a solid core.
const MOON_GLITTER: f32 = 0.18;

// The Moon as the water mirrors it along `dir` (#621): the disc's light over the directions that the
// small waves turn a mirrored ray to, as the disc alone falls between the pixels. `glitter` is the
// ripples drawn here (`WaterSurface.glitter`): they move where the mirror finds the Moon, so the path
// is flecks, thick under the Moon and loose at its ends. A slope turns the ray by twice it up and down,
// and by that times the sine of the Moon's height sideways, so the path is long towards the camera.
fn water_moon_path(dir: vec3<f32>, glitter: vec4<f32>, moon: vec3<f32>) -> vec3<f32> {
    let up = select(vec3<f32>(0.0, 1.0, 0.0), normalize(atmo.up.xyz), atmosphere_on());
    let height = dot(moon, up);
    if height <= 0.0 || dot(dir, moon) <= 0.0 {
        return vec3<f32>(0.0);
    }
    let rise = normalize(up - moon * height);
    let across = cross(moon, rise);
    let toward = normalize(moon - up * height + rise * 1e-6);
    let steep = max(height, 0.05);
    var slope = vec2<f32>(dot(dir, rise) / 2.0, dot(dir, across) / (2.0 * steep));
    slope += MOON_RIPPLE * vec2<f32>(-dot(glitter.xyz, toward), dot(glitter.xyz, across));
    let spread = MOON_SPREAD * MOON_SPREAD + 2.0 * glitter.w * MOON_RIPPLE * MOON_RIPPLE;
    let off = dot(slope * slope, 1.0 / spread);
    // The key light by night, which is the Moon.
    // lighting: Sun and shadows
    return frame.sun_radiance.xyz * (MOON_GLITTER * exp(-off) / (4.0 * sqrt(spread.x * spread.y) * steep));
}

// What a mirror that finds no surface sees along `dir`: the sky as the water's own surface sees it
// (`reflected_sky`, of the table that a bounce ray escaping from the ground reads: the camera's `sky` is the
// sky from the camera's height and up, which are not the mirror's), the stars, and the sun's disc,
// which next-event estimation cannot sample in a mirror's lobe, so the mirror carries it (scaled by
// the body's glint, the look's: the sun's glint at its real strength). The key
// light's disc is the sun's by day and the moon's by night, so the moon's own disc is not added: it
// would be counted twice. `sun_seen` is how much of the disc shows (0 to 1: Primary, which casts no
// ray along the mirror, takes the sun's visibility at the surface for it; the Reference, which
// traced the ray, passes 1). `plane` is the plane's mirror (`WaterSurface.plane`), for the Moon's
// path, and `glitter` its ripples. `glint` is the body's glint scale (`WaterSurface.glint`).
fn water_sky(dir: vec3<f32>, plane: vec3<f32>, glitter: vec4<f32>, sun_seen: f32, glint: f32) -> vec3<f32> {
    // lighting: Sky and atmosphere
    let sky_light = night_violet(reflected_sky(dir));
    // lighting: Moon and stars
    let stars = water_night_stars(dir, sky_light);
    return sky_light + stars + water_sun_disc(dir, plane, glitter, glint) * sun_seen;
}

// What the straight-on ray under a water hit found.
struct WaterBed {
    // Whether a bed was found within the see-through depth.
    found: bool,
    // The distance in water before it, in metres (the depth where there is none).
    d: f32,
    // The bed's albedo.
    albedo: vec3<f32>,
    // Whether the bed is a sea Plant standing in the water (#531), not the sea floor.
    plant: bool,
}

// The tier's see-through depth D in metres (the frame carries it as the bits of an f32): how far the
// bed under the water is made and drawn.
fn water_depth_m() -> f32 {
    return bitcast<f32>(frame.water_tier.z);
}

// How far under the surface the colour sees: the body look's falloff, and no more than the tier's D,
// past which no bed is drawn. T is 0 from here on, so the straight-on ray reads no further either.
fn water_see_through_m(falloff_m: f32) -> f32 {
    return min(water_depth_m(), falloff_m);
}

// The straight-on ray of the water hit `hit` (whose `position` is set), the one function both views
// take it from: the view ray, continued in the same direction with no refraction, through the Voxels of
// the hit's own level (a Voxel at a coarse level is 2^L wide, so the walk is 2^L times shorter in steps and
// distant shallows keep their bed; where that level lists nothing, a bed one level coarser counts)
// until the first one that is not water, which is the bed, or the see-through depth, which is none. The Voxels of water that are buried under the surface are not in the
// scene's bricks (an all-water brick under the surface is not listed): nothing found where it should be
// water is water, so a ray goes through them. Air ends it: the ray has left the water (a Voxel that is air in
// a listed brick, further below the hit than a step of the surface's staircase). A ray that finds neither
// within the depth is the deep sea's. The walk is the Voxel
// traversal of Amanatides and Woo, `1.8` steps a Voxel of depth at most (the diagonal's 1.74), and nothing
// past the depth is read, whatever the sea's depth. A hit in a region no level lists has no bed. `flat`
// is the flat-colours view's (the Reference's option).
fn water_straight_on(ray: Ray, hit: Hit, up: vec3<f32>, flat: bool, falloff_m: f32) -> WaterBed {
    var bed: WaterBed;
    let depth_m = clamp(water_see_through_m(falloff_m), 0.0, 64.0);
    bed.found = false;
    bed.d = depth_m;
    bed.albedo = vec3<f32>(0.0);
    // A ray that goes up (the water seen from under it) and a tier with no depth see no bed.
    if depth_m <= 0.0 || dot(ray.dir, up) >= 0.0 {
        return bed;
    }
    let level = water_hit_level(hit);
    if level >= scene.level_count {
        return bed;
    }
    // Everything below is in the Voxels of `level`: `size` of level 0 across.
    let size = f32(1u << level);
    let limit = depth_m * WATER_VOXELS_PER_M / size;
    let dir = ray.dir;
    let first = hit.voxel >> vec3<u32>(level);
    let inside0 = clamp(hit.position - vec3<f32>(hit.voxel - ray.cell), vec3<f32>(0.0), vec3<f32>(1.0));
    let inside = (vec3<f32>(hit.voxel - (first << vec3<u32>(level))) + inside0) / size;
    let forward = dir >= vec3<f32>(0.0);
    let step = select(vec3<i32>(-1), vec3<i32>(1), forward);
    let delta = vec3<f32>(1.0) / max(abs(dir), vec3<f32>(1e-9));
    var next = select(inside, vec3<f32>(1.0) - inside, forward) * delta;
    var voxel = first;
    var cache = new_brick_cache();
    cache_at_level(&cache, level);
    var above = new_brick_cache();
    cache_at_level(&above, level + 1u);
    let steps = u32(limit * 1.8) + 4u;
    for (var k = 0u; k < steps; k++) {
        // The axis whose face the ray crosses first, and how far along the ray that is.
        var axis = 0u;
        if next.y < next.x {
            axis = 1u;
        }
        if next.z < next[axis] {
            axis = 2u;
        }
        let t = next[axis];
        if t >= limit {
            break;
        }
        voxel[axis] += step[axis];
        next[axis] += delta[axis];
        var material = material_at(voxel, &cache);
        // Where two levels meet, the bed is listed one level coarser than the surface over it,
        // being farther from the camera (#584): where this level lists nothing, a bed there counts.
        var coarser = 0u;
        if material == NO_MATERIAL && level + 1u < scene.level_count {
            let wider = material_at(voxel >> vec3<u32>(1u), &above);
            if is_bed_material(wider) {
                material = wider;
                coarser = 1u;
            }
        }
        if material == AIR_MATERIAL {
            // On the Planet the surface is a staircase, and a grazing ray comes out over a lower
            // step while still under the plane: air within a Voxel below the hit's own (along `up`)
            // is that step, not the end of the water.
            if frame.water_wind.w <= 0.0 || dot(vec3<f32>(voxel - first), up) <= -1.0 {
                break;
            }
            continue;
        }
        if is_bed_material(material) {
            var found: Hit;
            found.voxel = (voxel >> vec3<u32>(coarser)) << vec3<u32>(level + coarser);
            found.material = material;
            bed.found = true;
            bed.d = t * size / WATER_VOXELS_PER_M;
            // lighting: Per-Voxel colour variation
            bed.albedo = surface_albedo(found, flat);
            bed.plant = is_waterlogged(material);
            return bed;
        }
    }
    return bed;
}

// The albedo of the water at `hit` as the camera sees it: the bed seen through it, or the body's
// deep colour where the straight-on ray finds none within the depth, blended by how clear the water
// is over the distance it went (docs/water.md, "See-through and colour"). The body's style comes from
// the caller (once per pixel, #386); `deep_material` is the hit Voxel's varied albedo, kept relative
// to D so the body's per-Voxel hue and value jitter stay.
fn water_see_through(ray: Ray, hit: Hit, deep_material: vec3<f32>, flat: bool, style: WaterStyle) -> vec3<f32> {
    // A sea Plant at the surface (#531, #532: kelp's tops, and the kelp water) is seen through no
    // water: the colour is its own, with none of the body's shallows in it (which would wash
    // brown kelp out to a pale green).
    if is_waterlogged(hit.material) {
        // lighting: Per-Voxel colour variation
        return surface_albedo(hit, flat);
    }
    let up = water_surface_up(hit);
    let look = style.look;
    let deep = look.deep * (deep_material / WATER_D_DEEP);
    let bed = water_straight_on(ray, hit, up, flat, look.falloff_m);
    // The shallows' colour is light off a sea floor close below: a Plant in open water has none
    // under it, so it is seen through the deep colour and stays dark (#532). It is fully clear at
    // the surface, so one just under it looks as one that reaches it does (above).
    var shown = look;
    if bed.plant {
        shown.shallow = deep;
        shown.transparency = 1.0;
    }
    return water_see_through_blend(bed.albedo, deep, shown, bed.d, water_see_through_m(look.falloff_m));
}

// Whether water hit `other` is a step of the same water body's Voxel staircase as water hit
// `origin`: the same body kind, the same level, and a height over the sea within about one Voxel of
// that level. Anything else is a real surface (a fall into a pool, a river above a lake).
fn water_is_staircase(origin: Hit, other: Hit) -> bool {
    if !is_water(other.material) {
        return false;
    }
    let origin_word = water_read(origin.water, water_metres_over_sea(origin));
    let other_word = water_read(other.water, water_metres_over_sea(other));
    let origin_level = water_hit_level(origin);
    let other_level = water_hit_level(other);
    if water_kind(origin, origin_word, origin_level) != water_kind(other, other_word, other_level) || origin_level != other_level {
        return false;
    }
    let level = min(origin_level, 24u);
    let voxel_m = f32(1u << level) / WATER_VOXELS_PER_M;
    return abs(water_metres_over_sea(other) - water_metres_over_sea(origin)) <= 1.5 * voxel_m;
}

// A water hit with the ray that found it and the distance already skipped past staircase steps
// before that ray's origin, in Voxels.
struct WaterTrace {
    hit: Hit,
    ray: Ray,
    skipped: f32,
}

// The ray at `t` Voxels further along `ray`.
fn water_ray_at(ray: Ray, t: f32) -> Ray {
    let local = ray.origin + ray.dir * t;
    let whole = floor(local);
    var out: Ray;
    out.cell = ray.cell + vec3<i32>(whole);
    out.origin = local - whole;
    out.dir = ray.dir;
    return out;
}

// The transmittance of a shadow ray from a first water hit, through its own staircase steps and
// any foliage it meets (#386 and #402): the water's steps are skipped (as a mirror skips them) and
// a foliage Voxel loses `transmission^(2^L)` and counts 2^L toward the cap, as `occluded` has it.
// The nearest-hit walk is used so a leaf behind a step is found and a leaf in front of the water is
// not counted as an occluder of its own step.
fn occluded_past_stairs(ray: Ray, origin: Hit, reach_t: f32, max_depth: u32) -> f32 {
    var r = ray;
    var remaining = reach_t;
    var trans = 1.0;
    var passed = 0u;
    loop {
        let traced = trace_past_stairs(r, origin, remaining);
        if !traced.hit.hit {
            return trans;
        }
        let h = traced.hit;
        let share = transmission(h.material);
        let voxels = 1u << h.level;
        if share <= 0.0 || passed + voxels > max_depth {
            return 0.0;
        }
        trans *= pow(share, f32(voxels));
        passed += voxels;
        let advance = traced.skipped + hit_exit_t(traced.ray, h) + TRANSMISSION_NUDGE;
        if advance >= remaining {
            return trans;
        }
        remaining -= advance;
        r = advance_ray(r, advance);
    }
    return 0.0;
}

// How far along `ray` to start just past the water Voxel that `landed` hit: its entry distance,
// the distance across its Voxel at its level, and a hair.
fn water_past_step(ray: Ray, landed: Hit) -> f32 {
    let level = min(water_hit_level(landed), 24u);
    let size = f32(1u << level);
    let voxel = landed.voxel >> vec3<u32>(level);
    let lo = vec3<f32>(voxel) * size;
    let hi = lo + vec3<f32>(size);
    let pos = vec3<f32>(ray.cell) + landed.position;
    var exit_t = 1.0e30;
    for (var axis = 0u; axis < 3u; axis++) {
        let d = ray.dir[axis];
        if abs(d) > 1e-9 {
            let bound = select(lo[axis], hi[axis], d > 0.0);
            exit_t = min(exit_t, (bound - pos[axis]) / d);
        }
    }
    return landed.t + max(exit_t, 0.0) + 1e-3;
}

// Trace `ray`, skipping any hits that are steps of `origin`'s own staircase, so a mirror or a shadow
// ray sees what lies behind a step, and only a stripe pixel pays the extra rays. The returned `ray`
// is the one that found `hit` (or the last one tried) and `skipped` is the distance already travelled
// before its origin.
fn trace_past_stairs(ray: Ray, origin: Hit, reach: f32) -> WaterTrace {
    var out: WaterTrace;
    out.hit = miss();
    out.ray = ray;
    out.skipped = 0.0;
    var left = reach;
    for (var k = 0u; k < 8u; k++) {
        // lighting: Water
        let h = trace_within(out.ray, left);
        if !h.hit {
            return out;
        }
        if !water_is_staircase(origin, h) {
            out.hit = h;
            return out;
        }
        let advance = water_past_step(out.ray, h);
        if advance >= left {
            return out;
        }
        out.skipped += advance;
        left -= advance;
        out.ray = water_ray_at(out.ray, advance);
    }
    return out;
}
