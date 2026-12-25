// The glossy lobe both views share: a GGX specular term with Schlick Fresnel over the Material's
// albedo and metalness (#404). Depends on common.wgsl (the Material accessors, roughness and
// metalness) and sampling.wgsl (PI, the basis and the cosine hemisphere). It has no bindings and
// reads no source of light by itself.
//
// The model is metallic-roughness: `diffuse = albedo * (1 - metalness)`, less the share the lobe
// reflects (`diffuse_kept`), and the specular term's F0 is 0.04 for a dielectric and the albedo for
// a metal. Roughness is perceptual (0 mirror-smooth
// to 1 fully diffuse); the GGX alpha is roughness squared. Only polished things shine (#472): a
// dielectric's lobe fades from roughness 0.4 and is gone by 0.6, so a matte Material is pure
// diffuse, and the wet ground of #346 will lower roughness when it lands. Metals keep their lobe at
// every roughness. Both views call these functions, so the Reference's glossy BSDF is exact for
// this model. The DFG fit, the disc highlight and the mirror weight are Primary's shortcuts (the
// bias ledger of ADR 0005).

const DIELECTRIC_F0 = 0.04;
const SPECULAR_MIN_ROUGHNESS = 0.02;

// The share of the specular lobe a surface has: 1 for a metal or a dielectric up to roughness 0.4,
// fading to 0 at roughness 0.6 and above for a dielectric.
fn specular_fade(rough: f32, metal: f32) -> f32 {
    let dielectric = 1.0 - smoothstep(0.4, 0.6, rough);
    return mix(dielectric, 1.0, metal);
}

// Fresnel reflectance at normal incidence: 0.04 for a dielectric, the base colour for a metal.
fn specular_f0(colour: vec3<f32>, metal: f32) -> vec3<f32> {
    return mix(vec3<f32>(DIELECTRIC_F0), colour, metal);
}

// GGX alpha from perceptual roughness: the squares, and never zero.
fn specular_alpha(rough: f32) -> f32 {
    let r = max(rough, SPECULAR_MIN_ROUGHNESS);
    return r * r;
}

// Trowbridge-Reitz (GGX) normal distribution, `alpha` = roughness squared.
fn distribution_ggx(ndoth: f32, alpha: f32) -> f32 {
    let a2 = alpha * alpha;
    let c = min(ndoth, 1.0);
    // `c²(a2 - 1) + 1`, written so a smooth lobe's small value is not lost against the 1. A floor
    // any higher than this one clips the highlight of a smooth surface.
    let d = max(1.0 - c * c, 0.0) + c * c * a2;
    return a2 / max(PI * d * d, 1e-20);
}

// Height-correlated Smith visibility, including 1 / (4 NoL NoV): the BRDF is D * V * F.
fn visibility_ggx(ndotv: f32, ndotl: f32, alpha: f32) -> f32 {
    let a2 = alpha * alpha;
    let gv = ndotl * sqrt(ndotv * ndotv * (1.0 - a2) + a2);
    let gl = ndotv * sqrt(ndotl * ndotl * (1.0 - a2) + a2);
    return 0.5 / max(gv + gl, 1e-6);
}

// Reflectance at grazing incidence: 1 for a surface whose F0 is 0.04 or more, and it goes to 0
// with F0, so a lobe that fades out (the callers scale F0 by the fade) loses its edge too.
fn specular_f90(f0: vec3<f32>) -> f32 {
    return clamp(max(f0.x, max(f0.y, f0.z)) * 25.0, 0.0, 1.0);
}

// Schlick's Fresnel approximation about the half vector.
fn fresnel_schlick(cos_theta: f32, f0: vec3<f32>) -> vec3<f32> {
    let c = clamp(1.0 - cos_theta, 0.0, 1.0);
    let c2 = c * c;
    return f0 + (vec3<f32>(specular_f90(f0)) - f0) * (c2 * c2 * c);
}

// The share of a uniform surrounding light that the lobe reflects towards the view: the split-sum
// DFG term, `f0 * A + f90 * B`, as a least-squares polynomial fit of this lobe's own integral
// (GGX, height-correlated Smith, Schlick, one scattering) over roughness and the view's cosine.
// Within 0.04 of the integral for a metal. A fit of another lobe (Karis's, "Physically Based
// Shading on Mobile", 2014) is 30 % low at roughness 0.45 and 40 % high at roughness 1.
fn specular_dfg(f0: vec3<f32>, rough: f32, ndotv: f32) -> vec3<f32> {
    let r = clamp(rough, 0.0, 1.0);
    let mu = clamp(ndotv, 0.04, 1.0);
    // `A + B`, a cubic in roughness and a square in `exp2(-4 mu)`.
    let t = exp2(-4.0 * mu);
    let powers = vec4<f32>(1.0, r, r * r, r * r * r);
    let total = dot(powers, vec4<f32>(0.9609, 0.6648, -1.705, 0.322))
        + t * dot(powers, vec4<f32>(0.1681, -1.6976, 0.9044, 1.4691))
        + t * t * dot(powers, vec4<f32>(-0.1267, 0.0553, 3.4802, -3.616));
    // `B`, the grazing edge: it goes as `(1 - mu)^3`.
    let m = 1.0 - mu;
    let edge = dot(powers.xyz, vec3<f32>(-0.5568, 2.6678, -2.2858))
        + m * dot(powers.xyz, vec3<f32>(1.6266, -5.0684, 3.682));
    let b = max(m * m * m * edge, 0.0);
    let a = max(total - b, 0.0);
    return f0 * a + vec3<f32>(specular_f90(f0) * b);
}

// The share of its diffuse light a surface keeps: what the lobe reflects towards the view does not
// also scatter from beneath it, so a surface never gives back more than falls on it. 1 exactly where
// there is no lobe (an `f0` of 0, a matte Material's), so matte Materials are unchanged.
fn diffuse_kept(f0: vec3<f32>, rough: f32, ndotv: f32) -> vec3<f32> {
    return max(vec3<f32>(1.0) - specular_dfg(f0, rough, ndotv), vec3<f32>(0.0));
}

// How much of a surface's surrounding light its one mirror ray stands for: all of it at roughness
// 0.05 and below, none from 0.2.
fn mirror_weight(rough: f32) -> f32 {
    return 1.0 - smoothstep(0.05, 0.2, rough);
}

// The specular BRDF, per steradian, without the cosine of the light direction.
fn specular_brdf(f0: vec3<f32>, alpha: f32, n: vec3<f32>, v: vec3<f32>, l: vec3<f32>) -> vec3<f32> {
    let ndotl = max(dot(n, l), 0.0);
    let ndotv = max(dot(n, v), 0.0);
    if ndotl <= 0.0 || ndotv <= 0.0 {
        return vec3<f32>(0.0);
    }
    let sum = v + l;
    if dot(sum, sum) < 1e-12 {
        return vec3<f32>(0.0);
    }
    let h = normalize(sum);
    let ndoth = max(dot(n, h), 0.0);
    if ndoth <= 0.0 {
        return vec3<f32>(0.0);
    }
    let vdoth = max(dot(v, h), 0.0);
    let d = distribution_ggx(ndoth, alpha);
    let vis = visibility_ggx(ndotv, ndotl, alpha);
    let f = fresnel_schlick(vdoth, f0);
    return f * (d * vis);
}

// The lobe's response to a disc light (a direction and the cosine of its angular radius) as one
// sample: the point of the disc nearest the mirror direction, with the lobe widened by the disc's
// size and scaled down to keep its energy (Karis 2013, "representative point").
fn disc_highlight(f0: vec3<f32>, alpha: f32, n: vec3<f32>, v: vec3<f32>, centre: vec3<f32>, cos_radius: f32) -> vec3<f32> {
    let cos_r = clamp(cos_radius, -1.0, 1.0);
    let sin_r = sqrt(max(1.0 - cos_r * cos_r, 0.0));
    var l = reflect(-v, n);
    let along = dot(l, centre);
    if along < cos_r {
        let across = l - centre * along;
        if dot(across, across) > 1e-12 {
            l = centre * cos_r + normalize(across) * sin_r;
        } else {
            l = centre;
        }
    }
    let wide = clamp(alpha + 0.5 * sin_r, 1e-6, 1.0);
    let narrow = min(alpha / wide, 1.0);
    return specular_brdf(f0, alpha, n, v, l) * (narrow * narrow);
}

// The Lambertian part of the BRDF, per steradian, without the cosine.
fn diffuse_brdf(diffuse_colour: vec3<f32>) -> vec3<f32> {
    return diffuse_colour / PI;
}

// One direction's cosine-weighted BSDF response, `f(l) * max(n.l, 0)`.
fn scatter_one(n: vec3<f32>, v: vec3<f32>, diffuse_colour: vec3<f32>, f0: vec3<f32>, alpha: f32, l: vec3<f32>) -> vec3<f32> {
    let cosine = max(dot(n, l), 0.0);
    if cosine <= 0.0 {
        return vec3<f32>(0.0);
    }
    return (diffuse_brdf(diffuse_colour) + specular_brdf(f0, alpha, n, v, l)) * cosine;
}

// The folded BSDF response about the geometric face: the shading normal can tilt a small part of
// its lobe below the face, and both views fold that part back above the face (ADR 0005, "Smooth
// computed normals"). For a Lambertian surface this is exactly diffuse_colour * bounce_pdf.
fn surface_response(normal: vec3<f32>, face: vec3<f32>, v: vec3<f32>, diffuse_colour: vec3<f32>, f0: vec3<f32>, alpha: f32, dir: vec3<f32>) -> vec3<f32> {
    if dot(dir, face) < 0.0 {
        return vec3<f32>(0.0);
    }
    let across = dot(dir, face);
    let mirrored = dir - 2.0 * across * face;
    return scatter_one(normal, v, diffuse_colour, f0, alpha, dir) + scatter_one(normal, v, diffuse_colour, f0, alpha, mirrored);
}

// The probability density of the GGX half-vector sample that gives `l`, on the sphere around `n`
// (before folding about the face), in the same units as bounce_pdf (per steradian).
fn ggx_pdf_origin(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, alpha: f32) -> f32 {
    if dot(n, v) <= 0.0 {
        return 0.0;
    }
    let sum = v + l;
    let sum2 = dot(sum, sum);
    if sum2 < 1e-12 {
        return 0.0;
    }
    let h = sum * inverseSqrt(sum2);
    let ndoth = dot(n, h);
    let vdoth = dot(v, h);
    if ndoth <= 0.0 || vdoth <= 0.0 {
        return 0.0;
    }
    return distribution_ggx(ndoth, alpha) * ndoth / (4.0 * vdoth);
}

// The mixture density of the BSDF sample in `surface_pdf` below, with both preimages under the
// face fold.
fn surface_pdf(normal: vec3<f32>, face: vec3<f32>, v: vec3<f32>, alpha: f32, p_spec: f32, dir: vec3<f32>) -> f32 {
    if dot(dir, face) < 0.0 {
        return 0.0;
    }
    let diffuse_pdf = bounce_pdf(normal, face, dir);
    let across = dot(dir, face);
    let mirrored = dir - 2.0 * across * face;
    let specular_pdf = ggx_pdf_origin(normal, v, dir, alpha) + ggx_pdf_origin(normal, v, mirrored, alpha);
    return (1.0 - p_spec) * diffuse_pdf + p_spec * specular_pdf;
}

// The lobe selection probability for a surface: 0 for a purely diffuse one (a matte
// dielectric), 0.25 for a glossy dielectric, and 1 for a metal (which has no diffuse part).
fn specular_probability(fade: f32, metal: f32) -> f32 {
    if fade <= 0.0 {
        return 0.0;
    }
    return clamp(0.25 + 0.75 * metal, 0.25, 1.0);
}

struct BsdfSample {
    dir: vec3<f32>,
    // False when the sampled half-vector was behind the view: the path takes no light from it.
    valid: bool,
}

// One direction from the mixture of the cosine hemisphere and the GGX lobe, folded above the face.
// `choose_spec` is the lobe coin and `u` the two numbers of the chosen lobe.
fn sample_surface(normal: vec3<f32>, face: vec3<f32>, v: vec3<f32>, alpha: f32, choose_spec: bool, u: vec2<f32>) -> BsdfSample {
    var out: BsdfSample;
    out.valid = true;
    out.dir = vec3<f32>(0.0, 0.0, 1.0);
    var dir: vec3<f32>;
    if choose_spec {
        let a2 = alpha * alpha;
        let cos_theta = sqrt(max((1.0 - u.x) / max(1.0 + (a2 - 1.0) * u.x, 1e-6), 0.0));
        let sin_theta = sqrt(max(1.0 - cos_theta * cos_theta, 0.0));
        let phi = 2.0 * PI * u.y;
        let local = vec3<f32>(sin_theta * cos(phi), sin_theta * sin(phi), cos_theta);
        let h = basis(normal) * local;
        let vdoth = dot(v, h);
        if vdoth <= 0.0 {
            out.valid = false;
            return out;
        }
        dir = 2.0 * vdoth * h - v;
    } else {
        dir = cosine_hemisphere(normal, u);
    }
    let across = dot(dir, face);
    if across < 0.0 {
        dir -= 2.0 * across * face;
    }
    let len = length(dir);
    if len < 1e-6 {
        out.valid = false;
        return out;
    }
    out.dir = dir / len;
    return out;
}
