//! Bark patterns on a trunk's unrolled surface (#503): for a point `u` Voxels round the trunk and
//! `v` Voxels up it, how far the surface stands out from the plain cylinder and which Material it
//! is. Pure functions of the place, so a render is the same every run.

/// What a pattern says at a place on the trunk.
#[derive(Clone, Copy, Debug)]
pub struct Skin {
    /// Voxels out from the plain cylinder (negative is in).
    pub relief: f32,
    pub colour: &'static str,
}

fn skin(relief: f32, colour: &'static str) -> Skin {
    Skin { relief, colour }
}

pub fn hash(a: i32, b: i32, salt: u32) -> f32 {
    let mut h = (a as u32).wrapping_mul(0x8da6_b343)
        ^ (b as u32).wrapping_mul(0xd816_3841)
        ^ salt.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^= h >> 15;
    (h >> 8) as f32 / (1u32 << 24) as f32
}

/// The unrolled trunk: `u` wraps after `around` Voxels.
#[derive(Clone, Copy)]
pub struct Wrap {
    pub around: f32,
}

impl Wrap {
    /// The number of cells of about `size` Voxels round the trunk, and their real width.
    fn cells(self, size: f32) -> (i32, f32) {
        let n = (self.around / size).round().max(1.0) as i32;
        (n, self.around / n as f32)
    }

    /// Value noise in 0..1 with cells of `su` by `sv` Voxels, seamless round the trunk.
    pub fn noise(self, u: f32, v: f32, su: f32, sv: f32, salt: u32) -> f32 {
        let (n, w) = self.cells(su);
        let (x, y) = (u.rem_euclid(self.around) / w, v / sv);
        let (xi, yi) = (x.floor() as i32, y.floor() as i32);
        let smooth = |t: f32| t * t * (3.0 - 2.0 * t);
        let (fx, fy) = (smooth(x - xi as f32), smooth(y - yi as f32));
        let at = |i: i32, j: i32| hash(i.rem_euclid(n), j, salt);
        let low = at(xi, yi) * (1.0 - fx) + at(xi + 1, yi) * fx;
        let high = at(xi, yi + 1) * (1.0 - fx) + at(xi + 1, yi + 1) * fx;
        low * (1.0 - fy) + high * fy
    }

    /// The nearest two of one jittered point a cell of `su` by `sv`: their distances, in cells
    /// scaled back to `su` Voxels, and the nearest point's own number.
    fn voronoi(self, u: f32, v: f32, su: f32, sv: f32, salt: u32) -> (f32, f32, f32) {
        let (n, w) = self.cells(su);
        let (x, y) = (u.rem_euclid(self.around) / w, v / sv);
        let (xi, yi) = (x.floor() as i32, y.floor() as i32);
        let (mut best, mut second, mut own) = (f32::MAX, f32::MAX, 0.0);
        for i in xi - 2..=xi + 2 {
            for j in yi - 2..=yi + 2 {
                let k = i.rem_euclid(n);
                let px = i as f32 + 0.15 + 0.7 * hash(k, j, salt);
                let py = j as f32 + 0.15 + 0.7 * hash(k, j, salt + 1);
                let d = ((x - px).powi(2) + (y - py).powi(2)).sqrt() * w;
                if d < best {
                    second = best;
                    best = d;
                    own = hash(k, j, salt + 2);
                } else if d < second {
                    second = d;
                }
            }
        }
        (best, second, own)
    }

    /// The distance round the trunk from `u` to the nearest of `n` wandering vertical lines, the
    /// line's number and the signed distance.
    fn furrow(self, u: f32, v: f32, spacing: f32, wander: f32, salt: u32) -> (f32, i32) {
        let (n, w) = self.cells(spacing);
        let mut best = (f32::MAX, 0);
        for i in 0..n {
            let phase = hash(i, 0, salt) * 7.0;
            let along = (v + phase * 5.0) / 11.0;
            let step = along.floor() as i32;
            let t = along - step as f32;
            let a = hash(i, step, salt + 1);
            let b = hash(i, step + 1, salt + 1);
            let line = i as f32 * w + (a * (1.0 - t) + b * t - 0.5) * 2.0 * wander;
            let mut d = (u - line).rem_euclid(self.around);
            if d > self.around / 2.0 {
                d = self.around - d;
            }
            if d < best.0 {
                best = (d, i);
            }
        }
        best
    }
}

/// The bark options, one body plan after another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bark {
    BirchDashes,
    BirchScars,
    BeechSmooth,
    OakFurrows,
    OakNet,
    OakBlocks,
    PinePlates,
    SpruceScales,
    RedwoodFibre,
    PlanePatches,
    GumStrips,
    CherryBands,
    PalmRings,
    PalmSteps,
    PalmDiamonds,
    JunglePatched,
    JungleFlakes,
    JungleVines,
}

impl Bark {
    /// The one Material of the shape-only picture: the pattern's main colour.
    pub fn base(self) -> &'static str {
        match self {
            Bark::BirchDashes | Bark::BirchScars => "p birch white",
            Bark::BeechSmooth => "p beech grey",
            Bark::OakFurrows | Bark::OakNet | Bark::OakBlocks => "p oak bark",
            Bark::PinePlates => "p pine plate",
            Bark::SpruceScales => "p spruce bark",
            Bark::RedwoodFibre => "p redwood bark",
            Bark::PlanePatches => "p plane cream",
            Bark::GumStrips => "p gum pale",
            Bark::CherryBands => "p cherry bark",
            Bark::PalmRings | Bark::PalmSteps | Bark::PalmDiamonds => "p palm bark",
            Bark::JunglePatched | Bark::JungleFlakes | Bark::JungleVines => "p rain bark",
        }
    }

    pub fn at(self, w: Wrap, u: f32, v: f32) -> Skin {
        match self {
            Bark::BirchDashes => birch_dashes(w, u, v),
            Bark::BirchScars => birch_scars(w, u, v),
            Bark::BeechSmooth => beech(w, u, v),
            Bark::OakFurrows => oak_furrows(w, u, v, false),
            Bark::OakNet => oak_net(w, u, v),
            Bark::OakBlocks => oak_furrows(w, u, v, true),
            Bark::PinePlates => pine_plates(w, u, v),
            Bark::SpruceScales => spruce_scales(w, u, v),
            Bark::RedwoodFibre => redwood(w, u, v),
            Bark::PlanePatches => plane(w, u, v),
            Bark::GumStrips => gum(w, u, v),
            Bark::CherryBands => cherry(w, u, v),
            Bark::PalmRings => palm_rings(w, u, v),
            Bark::PalmSteps => palm_steps(w, u, v),
            Bark::PalmDiamonds => palm_diamonds(w, u, v),
            Bark::JunglePatched => jungle_patched(w, u, v),
            Bark::JungleFlakes => jungle_flakes(w, u, v),
            Bark::JungleVines => jungle_vines(w, u, v),
        }
    }
}

/// A horizontal dash of 2 to 5 Voxels in some cells of 6 by 3.
fn dash(w: Wrap, u: f32, v: f32, share: f32, salt: u32) -> bool {
    let row = (v / 3.0).floor() as i32;
    let shifted = u + hash(row, 0, salt) * 6.0;
    let (n, cw) = w.cells(6.0);
    let x = shifted.rem_euclid(w.around) / cw;
    let col = x.floor() as i32 % n;
    let length = 2.0 + hash(col, row, salt + 1) * 3.0;
    hash(col, row, salt + 2) < share
        && v.rem_euclid(3.0) < 1.0
        && ((x - x.floor()) * cw) < length.min(cw - 1.0)
}

/// The dark, broken foot of an old birch.
fn birch_foot(w: Wrap, u: f32, v: f32) -> Option<Skin> {
    let edge = 2.0 + 9.0 * w.noise(u, 0.0, 4.0, 1.0, 11);
    if v >= edge {
        return None;
    }
    let ridge = w.noise(u, v, 2.0, 5.0, 12);
    Some(if ridge > 0.55 {
        skin(0.6, "p birch black")
    } else if ridge > 0.3 {
        skin(0.0, "p birch black")
    } else {
        skin(-0.4, "p birch cream")
    })
}

fn birch_dashes(w: Wrap, u: f32, v: f32) -> Skin {
    if let Some(foot) = birch_foot(w, u, v) {
        return foot;
    }
    if dash(w, u, v, 0.45, 21) {
        return skin(-0.9, "p birch black");
    }
    if w.noise(u, v, 5.0, 9.0, 22) > 0.68 {
        return skin(0.0, "p birch cream");
    }
    skin(0.0, "p birch white")
}

fn birch_scars(w: Wrap, u: f32, v: f32) -> Skin {
    if let Some(foot) = birch_foot(w, u, v) {
        return foot;
    }
    // A branch scar: a dark eye under a raised brow that droops to each side. One in every band
    // of 9 Voxels, turned by the golden angle from the one below, so every side shows some.
    let row = ((v - 6.0) / 9.0).floor() as i32;
    for r in row - 1..=row + 1 {
        let middle = w.around * (0.5 + r as f32 * 0.381966 + 0.12 * (hash(r, 1, 31) - 0.5));
        let mut du = (u - middle).rem_euclid(w.around);
        if du > w.around / 2.0 {
            du -= w.around;
        }
        let dv = v - (9.0 + r as f32 * 9.0 + 3.0 * hash(r, 2, 33));
        let brow = dv - (2.4 - du.abs() * 0.7);
        if du.abs() < 5.0 && (0.0..1.4).contains(&brow) {
            return skin(0.9, "p birch black");
        }
        if du.abs() / 2.6 + dv.abs() / 1.9 < 1.0 {
            return skin(-0.6, "p birch black");
        }
    }
    if dash(w, u, v, 0.14, 34) {
        return skin(-0.5, "p birch black");
    }
    if w.noise(u, v, 6.0, 10.0, 35) > 0.62 {
        return skin(0.0, "p birch cream");
    }
    skin(0.0, "p birch white")
}

fn beech(w: Wrap, u: f32, v: f32) -> Skin {
    // Soft horizontal wrinkles and a few swellings.
    let wrinkle = w.noise(u, v, 11.0, 1.3, 41);
    let swell = w.noise(u, v, 9.0, 14.0, 42) - 0.5;
    let fold = wrinkle < 0.17;
    let relief = swell * 1.4 + if fold { -0.45 } else { 0.0 };
    let patch = w.noise(u, v, 5.0, 6.0, 43);
    let colour = if patch > 0.72 {
        "p lichen"
    } else if fold || w.noise(u, v, 4.0, 12.0, 44) > 0.68 {
        "p beech dark"
    } else {
        "p beech grey"
    };
    skin(relief, colour)
}

fn oak_furrows(w: Wrap, u: f32, v: f32, blocks: bool) -> Skin {
    let (d, line) = w.furrow(u, v, 4.6, 1.9, 51);
    // Where a furrow closes, the two ridges beside it are one.
    let closed = w.noise(line as f32 * 3.0, v, 1.0, 7.0, 52) > 0.74;
    if d < 0.75 && !closed {
        return skin(-1.3, "p oak furrow");
    }
    if blocks {
        // Cracks across each ridge every few Voxels, at its own heights.
        let col = ((u + 0.5 * d) / 4.6).floor() as i32;
        let pitch = 6.0 + (hash(col, 0, 53) * 4.0).floor();
        let y = (v + hash(col, 1, 53) * pitch).rem_euclid(pitch);
        if y < 1.0 {
            return skin(-1.0, "p oak furrow");
        }
        if d > 1.4 {
            return skin(0.7, "p oak ridge");
        }
        return skin(0.0, "p oak bark");
    }
    if d > 1.55 {
        let top = w.noise(u, v, 2.0, 5.0, 54);
        return skin(
            0.6 + (top - 0.5) * 0.6,
            if top > 0.4 {
                "p oak ridge"
            } else {
                "p oak bark"
            },
        );
    }
    skin(-0.1, "p oak bark")
}

fn oak_net(w: Wrap, u: f32, v: f32) -> Skin {
    // Two families of slanting furrows that cross: a net of diamond ridges.
    let (_, period) = w.cells(9.0);
    let jitter = (w.noise(u, v, 4.0, 6.0, 61) - 0.5) * 2.4;
    let line = |slant: f32| {
        let x = (u + slant * v + jitter).rem_euclid(period);
        x.min(period - x)
    };
    let d = line(0.42).min(line(-0.42));
    if d < 0.8 {
        skin(-1.7, "p oak furrow")
    } else if d < 1.7 {
        skin(-0.3, "p oak bark")
    } else {
        skin(0.8, "p oak ridge")
    }
}

fn pine_plates(w: Wrap, u: f32, v: f32) -> Skin {
    // Plates taller than wide.
    let (d1, d2, own) = w.voronoi(u, v, 6.5, 12.0, 71);
    let edge = d2 - d1 + (w.noise(u, v, 2.0, 2.0, 72) - 0.5) * 0.8;
    if edge < 1.0 {
        return skin(-1.3, "p pine groove");
    }
    let colour = if own < 0.45 {
        "p pine plate"
    } else if own < 0.75 {
        "p pine grey"
    } else {
        "p pine orange"
    };
    // Flakes: thin layers stepped up inside a plate.
    let flake = w.noise(u, v, 3.0, 2.0, 73);
    let relief = if edge < 2.0 { 0.0 } else { 0.5 } + if flake > 0.7 { 0.5 } else { 0.0 };
    skin(relief, colour)
}

fn spruce_scales(w: Wrap, u: f32, v: f32) -> Skin {
    // Scales about 3 Voxels wide and 4 high in offset rows, each lifted at its foot only in the
    // middle, so that a row does not read as a ledge round the trunk.
    let (n, cw) = w.cells(3.4);
    let x = (u + (w.noise(u, v, 4.0, 4.0, 83) - 0.5) * 1.6).rem_euclid(w.around) / cw;
    let col = x.floor() as i32 % n;
    let y = v + col.rem_euclid(2) as f32 * 2.0 + hash(col, 0, 84) * 1.5;
    let row = (y / 4.0).floor() as i32;
    let t = y.rem_euclid(4.0);
    let du = (x - x.floor() - 0.5).abs() * cw;
    if du > 1.25 || t > 3.0 {
        return skin(
            -0.55,
            if t > 3.0 {
                "p oak furrow"
            } else {
                "p spruce bark"
            },
        );
    }
    let lift = if t < 1.5 { 0.55 } else { 0.0 };
    let colour = if hash(col, row, 81) > 0.7 || (t < 1.0 && hash(col, row, 82) > 0.55) {
        "p spruce light"
    } else {
        "p spruce bark"
    };
    skin(lift, colour)
}

fn redwood(w: Wrap, u: f32, v: f32) -> Skin {
    let (d, _) = w.furrow(u, v, 7.5, 1.6, 91);
    let fibre = w.noise(u, v, 1.0, 9.0, 92);
    if d < 0.9 {
        return skin(-2.2, "p redwood dark");
    }
    if d < 1.8 {
        return skin(-0.9, "p redwood dark");
    }
    let colour = if fibre > 0.62 {
        "p redwood light"
    } else if fibre < 0.3 {
        "p redwood dark"
    } else {
        "p redwood bark"
    };
    skin((fibre - 0.5) * 1.4 + 0.3, colour)
}

fn plane(w: Wrap, u: f32, v: f32) -> Skin {
    let wobble = (w.noise(u, v, 3.0, 3.0, 101) - 0.5) * 0.25;
    let old = w.noise(u, v, 7.0, 10.0, 102) + wobble;
    let green = w.noise(u, v, 6.0, 8.0, 103) + wobble;
    if old > 0.6 {
        skin(0.7, "p plane brown")
    } else if green > 0.55 {
        skin(0.0, "p plane green")
    } else {
        skin(-0.3, "p plane cream")
    }
}

fn gum(w: Wrap, u: f32, v: f32) -> Skin {
    // Strips that still hang on above a curled end, over smooth pale bark.
    let (n, cw) = w.cells(4.5);
    let x = (u + (w.noise(u, v, 8.0, 8.0, 111) - 0.5) * 3.0).rem_euclid(w.around) / cw;
    let col = x.floor() as i32 % n;
    let period = 34.0;
    let y = (v + hash(col, 0, 112) * period).rem_euclid(period);
    let length = 8.0 + 18.0 * hash(col, 1, 112);
    if hash(col, 2, 112) < 0.7 && y < length {
        return if y < 1.5 {
            skin(1.5, "p gum strip")
        } else {
            skin(0.6, "p gum strip")
        };
    }
    let tone = w.noise(u, v, 4.0, 12.0, 113);
    skin(
        0.0,
        if tone > 0.66 {
            "p plane green"
        } else {
            "p gum pale"
        },
    )
}

fn cherry(w: Wrap, u: f32, v: f32) -> Skin {
    // Peeled curls: a short band that has lifted and shows tan.
    let curl = w.noise(u, v, 7.0, 3.0, 121);
    if curl > 0.74 {
        return skin(1.1, "p cherry curl");
    }
    let row = (v / 4.0).floor() as i32;
    let y = v - row as f32 * 4.0;
    let broken = w.noise(u, v, 5.0, 4.0, 122);
    if y < 1.0 && broken > 0.35 {
        return skin(0.6, "p cherry band");
    }
    if dash(w, u, v + 1.0, 0.25, 123) {
        return skin(-0.4, "p cherry band");
    }
    skin(0.0, "p cherry bark")
}

fn palm_rings(w: Wrap, u: f32, v: f32) -> Skin {
    let y = (v + (w.noise(u, v, 5.0, 3.0, 131) - 0.5) * 1.2).rem_euclid(3.0);
    if y < 1.0 {
        skin(-0.8, "p palm scar")
    } else {
        skin(0.1, "p palm bark")
    }
}

fn palm_steps(w: Wrap, u: f32, v: f32) -> Skin {
    // Each segment flares towards its top, over a scar.
    let y = (v + (w.noise(u, v, 6.0, 3.0, 132) - 0.5) * 1.0).rem_euclid(6.0);
    if y < 1.0 {
        return skin(-0.9, "p palm scar");
    }
    let flare = (y - 1.0) / 5.0 * 1.5 - 0.3;
    let fibre = w.noise(u, v, 1.0, 4.0, 133);
    skin(
        flare,
        if fibre > 0.6 {
            "p palm fibre"
        } else {
            "p palm bark"
        },
    )
}

fn palm_diamonds(w: Wrap, u: f32, v: f32) -> Skin {
    // The stubs of old fronds: diamonds in offset rows, standing out at their tops.
    let (_, cw) = w.cells(6.0);
    let height = 8.0;
    let mut best = (f32::MAX, 0.0f32);
    for half in [0.0f32, 1.0] {
        let x = (u + half * cw / 2.0).rem_euclid(cw) - cw / 2.0;
        let y = (v + half * height / 2.0).rem_euclid(height) - height / 2.0;
        let d = x.abs() / (cw / 2.0) + y.abs() / (height / 2.0);
        if d < best.0 {
            best = (d, y);
        }
    }
    let (d, y) = best;
    if d > 0.82 {
        return skin(-0.6, "p palm scar");
    }
    let up = (y / (height / 2.0) + 1.0) / 2.0;
    let colour = if up > 0.6 {
        "p palm fibre"
    } else {
        "p palm bark"
    };
    skin(up * 1.8, colour)
}

fn jungle_patched(w: Wrap, u: f32, v: f32) -> Skin {
    let a = w.noise(u, v, 6.0, 8.0, 141) + (w.noise(u, v, 2.0, 2.0, 142) - 0.5) * 0.25;
    let b = w.noise(u, v, 4.0, 14.0, 143);
    let colour = if a > 0.66 {
        "p lichen"
    } else if b > 0.64 {
        "p rain dark"
    } else {
        "p rain bark"
    };
    skin((w.noise(u, v, 8.0, 12.0, 144) - 0.5) * 1.0, colour)
}

fn jungle_flakes(w: Wrap, u: f32, v: f32) -> Skin {
    let (d1, d2, own) = w.voronoi(u, v, 4.5, 6.0, 151);
    let edge = d2 - d1;
    let colour = if own < 0.2 {
        "p rain orange"
    } else if own < 0.38 {
        "p plane green"
    } else if edge < 0.6 {
        "p rain dark"
    } else {
        "p rain bark"
    };
    let relief = if edge < 0.6 {
        -0.5
    } else if own < 0.38 {
        -0.3
    } else {
        0.3
    };
    skin(relief, colour)
}

fn jungle_vines(w: Wrap, u: f32, v: f32) -> Skin {
    // Thin strangler vines that wind up the trunk, and moss where water sits.
    for (slant, offset, salt) in [(0.45, 13.0, 161u32), (-0.3, 34.0, 162), (0.1, 30.0, 163)] {
        let wave = (w.noise(u * 0.0, v, 1.0, 9.0, salt) - 0.5) * 8.0;
        let mut d = (u - offset - slant * v - wave).rem_euclid(w.around);
        if d > w.around / 2.0 {
            d = w.around - d;
        }
        if d < 1.1 {
            return skin(1.3, "p vine");
        }
    }
    let moss = w.noise(u, v, 8.0, 9.0, 164) + (w.noise(u, v, 2.0, 2.0, 165) - 0.5) * 0.3;
    if moss > 0.66 {
        return skin(0.6, if moss > 0.76 { "moss" } else { "p moss dark" });
    }
    let patch = w.noise(u, v, 5.0, 11.0, 166);
    skin(
        0.0,
        if patch > 0.66 {
            "p lichen"
        } else {
            "p rain bark"
        },
    )
}

/// Moss over another bark, for the moss sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moss {
    None,
    /// A skirt round the foot.
    Foot,
    /// Cushions up one side, with pale lichen above.
    Side,
}

impl Moss {
    /// `side` is 1 on the mossy side of the trunk and -1 on the dry one.
    pub fn over(self, w: Wrap, u: f32, v: f32, side: f32, under: Skin) -> Skin {
        let speckle = w.noise(u, v, 2.0, 2.0, 171);
        let clump = w.noise(u, v, 6.0, 7.0, 172);
        let moss = |relief: f32| {
            let colour = if speckle > 0.66 {
                "p moss light"
            } else if speckle < 0.34 {
                "p moss dark"
            } else {
                "moss"
            };
            Skin {
                relief: relief + if speckle > 0.55 { 0.4 } else { 0.0 },
                colour,
            }
        };
        match self {
            Moss::None => under,
            Moss::Foot => {
                let height = 4.0 + 16.0 * clump;
                if v + 5.0 * (speckle - 0.5) < height {
                    moss(under.relief.max(-0.5) + 0.4)
                } else {
                    under
                }
            }
            Moss::Side => {
                let amount =
                    clump + 0.28 * side + 0.25 * (1.0 - v / 40.0).max(0.0) + 0.2 * (speckle - 0.5);
                if amount > 0.95 {
                    moss(under.relief.max(-0.3) + 0.35)
                } else if w.noise(u, v, 3.0, 3.0, 173) > 0.74 && under.relief > 0.0 {
                    Skin {
                        relief: under.relief,
                        colour: "p lichen",
                    }
                } else {
                    under
                }
            }
        }
    }
}
