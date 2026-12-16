// The glossy lobe both views share: a GGX specular term with Schlick Fresnel over the Material's
// albedo and metalness (#404). Depends on common.wgsl (the Material accessors, roughness and
// metalness) and sampling.wgsl (PI, the basis and the cosine hemisphere). It has no bindings and
// reads no source of light by itself.
//
// The model is metallic-roughness: `diffuse = albedo * (1 - metalness)`, and the specular term's
// F0 is 0.04 for a dielectric and the albedo for a metal. Roughness is perceptual (0 mirror-smooth
// to 1 fully diffuse); the GGX alpha is roughness squared. A dielectric's lobe fades out over the
// last tenth of roughness, so a Material at roughness 1.0 is pure diffuse: our look is hazy and
// matte by default, and the wet ground of #346 will lower roughness when it lands. Metals keep
// their lobe at every roughness. Both views call these functions, so the Reference's glossy BSDF
// is exact for this model.

const DIELECTRIC_F0 = 0.04;
const SPECULAR_MIN_ROUGHNESS = 0.02;

// The share of the specular lobe a surface has: 1 for a metal or a dielectric below roughness 0.88,
// fading to 0 at roughness 1.0 for a dielectric.
fn specular_fade(rough: f32, metal: f32) -> f32 {
    let dielectric = 1.0 - smoothstep(0.88, 1.0, rough);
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
    let d = ndoth * ndoth * (a2 - 1.0) + 1.0;
    return a2 / max(PI * d * d, 1e-7);
}

// Height-correlated Smith visibility, including 1 / (4 NoL NoV): the BRDF is D * V * F.
fn visibility_ggx(ndotv: f32, ndotl: f32, alpha: f32) -> f32 {
    let a2 = alpha * alpha;
    let gv = ndotl * sqrt(ndotv * ndotv * (1.0 - a2) + a2);
    let gl = ndotv * sqrt(ndotl * ndotl * (1.0 - a2) + a2);
    return 0.5 / max(gv + gl, 1e-6);
}

// Schlick's Fresnel approximation about the half vector.
fn fresnel_schlick(cos_theta: f32, f0: vec3<f32>) -> vec3<f32> {
    let c = clamp(1.0 - cos_theta, 0.0, 1.0);
    let c2 = c * c;
    return f0 + (vec3<f32>(1.0) - f0) * (c2 * c2 * c);
}

// Schlick's Fresnel with the roughness floor that keeps rough grazing reflections from going
// white (the standard split-sum approximation).
fn fresnel_schlick_roughness(cos_theta: f32, f0: vec3<f32>, roughness: f32) -> vec3<f32> {
    let c = clamp(1.0 - cos_theta, 0.0, 1.0);
    let c2 = c * c;
    let floor_f0 = max(vec3<f32>(1.0 - roughness), f0);
    return f0 + (floor_f0 - f0) * (c2 * c2 * c);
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

// The lobe selection probability for a surface: 0 for a purely diffuse one (roughness 1.0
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
