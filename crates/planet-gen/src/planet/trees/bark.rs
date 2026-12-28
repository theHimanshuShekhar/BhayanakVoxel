//! Bark, moss and cut wood (#525): how a trunk is painted and how far its bark stands out.
//!
//! A shape keeps one Material, the **mean** of its bark: it is what a coarse level shows, and what
//! names the bark's [`Style`]. The two finest levels paint the style's pattern over it, in tones
//! whose average over the trunk is that mean, so a trunk has no colour step between levels (a test
//! holds each pattern to it). Level 0 also moves the surface in and out by the pattern's relief,
//! and has the cut wood inside.
//!
//! A pattern is a pure function of a place on the unrolled trunk: `u` Voxels round it and `v`
//! Voxels up it (the arithmetic is `+ - * /`, `sqrt` and comparisons, ADR 0003). The patterns are
//! the prototype's picks of #503.

use super::*;

// ---- The Materials (ids 120 up of `materials.toml`) ---------------------------------------

pub(super) const BIRCH_WHITE: Material = Material(120);
pub(super) const BIRCH_BLACK: Material = Material(121);
pub(super) const BEECH_DARK: Material = Material(122);
pub(super) const LICHEN: Material = Material(123);
pub(super) const OAK_RIDGE: Material = Material(124);
pub(super) const OAK_FURROW: Material = Material(125);
/// The dark, plated foot of a pine, under its orange upper trunk.
pub(super) const PINE_FOOT_BARK: Material = Material(126);
pub(super) const PINE_PLATE: Material = Material(127);
pub(super) const PINE_GROOVE: Material = Material(128);
pub(super) const SPRUCE_BARK: Material = Material(129);
pub(super) const SPRUCE_SCALE: Material = Material(130);
pub(super) const REDWOOD_BARK: Material = Material(131);
pub(super) const REDWOOD_LIGHT: Material = Material(132);
pub(super) const REDWOOD_DARK: Material = Material(133);
pub(super) const CHERRY_BAND: Material = Material(135);
pub(super) const CHERRY_CURL: Material = Material(136);
pub(super) const PALM_SCAR: Material = Material(138);
pub(super) const PALM_FIBRE: Material = Material(139);
pub(super) const JUNGLE_DARK: Material = Material(141);
/// A jungle trunk with vines and moss on it.
pub(super) const VINED_BARK: Material = Material(142);
pub(super) const VINE: Material = Material(143);
pub(super) const DARK_MOSS: Material = Material(144);
pub(super) const LIGHT_MOSS: Material = Material(145);
/// The palm of the oases, with the stubs of its old fronds.
pub(super) const DATE_PALM_BARK: Material = Material(149);
pub(super) const OLIVE_LEAVES: Material = Material(150);
pub(super) const GOLD_LEAVES: Material = Material(151);
pub(super) const LIGHT_NEEDLES: Material = Material(152);
pub(super) const DEEP_NEEDLES: Material = Material(153);
// Cut wood: the tones besides `WOOD`, the middle one. The six after `GREY_WOOD` are for builders.
pub(super) const PALE_WOOD: Material = Material(154);
pub(super) const RED_WOOD: Material = Material(155);
pub(super) const DARK_WOOD: Material = Material(156);
/// Grey wood: dead wood, the logs and the stumps.
pub(super) const GREY_WOOD: Material = Material(157);
/// The mean of the moss on a trunk: its own, not the ground's moss, so that what a trunk is
/// made of can be told from the ground (158 to 163 are the builders' woods).
pub(super) const MOSS: Material = Material(164);
// The tones that a pattern has for its plain bark where the mean of the whole is another colour.
pub(super) const PINE_ORANGE: Material = Material(165);
pub(super) const PINE_GREY: Material = Material(166);
pub(super) const REDWOOD_RED: Material = Material(167);
pub(super) const CHERRY_RED: Material = Material(168);
pub(super) const BIRCH_CREAM: Material = Material(169);
/// The mean of the dark foot of a birch, below [`BIRCH_FOOT_HIGH`] Voxels.
pub(super) const BIRCH_FOOT: Material = Material(181);
/// The average height of that foot.
pub(super) const BIRCH_FOOT_HIGH: f64 = 6.5;
pub(super) const OAK_PLAIN: Material = Material(170);
pub(super) const POPLAR_PLAIN: Material = Material(171);
pub(super) const ACACIA_PLAIN: Material = Material(172);
pub(super) const BEECH_PLAIN: Material = Material(173);
pub(super) const FIR_PLAIN: Material = Material(174);
pub(super) const BAOBAB_PLAIN: Material = Material(175);
pub(super) const LARCH_PLAIN: Material = Material(176);
pub(super) const SPRUCE_PLAIN: Material = Material(177);
pub(super) const PALM_PLAIN: Material = Material(178);
pub(super) const DATE_PALM_PLAIN: Material = Material(179);
pub(super) const JUNGLE_PLAIN: Material = Material(180);

// The leaves of the three broad-leaved kinds that fill the mixed forest, a little apart in
// green so a patch of one is told from the others far away, and the leaf of each kind's sunlit
// top: the same hue, lighter.
pub(super) const OAK_LEAVES: Material = Material(182);
pub(super) const LIGHT_OAK: Material = Material(183);
pub(super) const MAPLE_LEAVES: Material = Material(184);
pub(super) const LIGHT_MAPLE: Material = Material(185);
pub(super) const DEEP_MAPLE: Material = Material(186);
pub(super) const BEECH_LEAVES: Material = Material(187);
pub(super) const LIGHT_BEECH: Material = Material(188);
pub(super) const DEEP_BEECH: Material = Material(189);
pub(super) const LIGHT_LEAVES: Material = Material(190);
pub(super) const LIGHT_DEEP: Material = Material(191);
pub(super) const LIGHT_PALE: Material = Material(192);
pub(super) const LIGHT_BRIGHT: Material = Material(193);
pub(super) const LIGHT_JUNGLE: Material = Material(194);
pub(super) const LIGHT_SAVANNA: Material = Material(195);
pub(super) const LIGHT_BLUE_NEEDLES: Material = Material(196);
pub(super) const LIGHT_FIR_NEEDLES: Material = Material(197);

// The kinds of #524: the plain tones of the two barks that have none above, and the sunlit
// leaf of each. Their bark means are `species`' (ids 103 to 110); the swamp cypress keeps `BARK`.
pub(super) const WILLOW_PLAIN: Material = Material(198);
pub(super) const CYPRESS_PLAIN: Material = Material(199);
pub(super) const LIGHT_WILLOW: Material = Material(202);
pub(super) const LIGHT_POPLAR: Material = Material(203);
pub(super) const LIGHT_SWAMP_CYPRESS: Material = Material(205);
pub(super) const LIGHT_PALM: Material = Material(206);
pub(super) const LIGHT_CYPRESS: Material = Material(207);
pub(super) const LIGHT_BAOBAB: Material = Material(208);

// ---- The styles ---------------------------------------------------------------------------

/// The patterns, one a kind of bark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pattern {
    /// White with dark dashes and a broken dark foot.
    Birch,
    /// Smooth, with soft folds and lichen.
    Smooth,
    /// Deep furrows between ridges.
    Furrowed,
    /// Plates taller than wide, grooved between.
    Plated,
    /// Small scales in offset rows.
    Scales,
    /// Long red fibres and deep furrows.
    Fibre,
    /// Bands and peeled curls.
    Peeling,
    /// Segments that flare over a scar.
    PalmSteps,
    /// The stubs of old fronds.
    PalmStubs,
    /// Pale patches and dark ones.
    Patched,
    /// Vines and moss over pale bark.
    Vines,
}

/// A bark's pattern and its tones: the plain bark first, then the two others in the order the
/// pattern reads them.
#[derive(Clone, Copy, Debug)]
pub(super) struct Style {
    pub(super) pattern: Pattern,
    pub(super) tones: [Material; 3],
    /// The cut wood inside a trunk of this bark.
    pub(super) wood: Material,
}

fn style_of(pattern: Pattern, tones: [Material; 3], wood: Material) -> Style {
    Style {
        pattern,
        tones,
        wood,
    }
}

/// The style whose mean is `mean`, if `mean` is a bark.
pub(super) fn style(mean: Material) -> Option<Style> {
    use Pattern::*;
    Some(match mean {
        BARK => style_of(Furrowed, [OAK_PLAIN, OAK_RIDGE, OAK_FURROW], WOOD),
        species::POPLAR_BARK => style_of(Furrowed, [POPLAR_PLAIN, LICHEN, OAK_FURROW], PALE_WOOD),
        species::ACACIA_BARK => {
            style_of(Furrowed, [ACACIA_PLAIN, BEECH_DARK, OAK_FURROW], DARK_WOOD)
        }
        species::WILLOW_BARK => style_of(Furrowed, [WILLOW_PLAIN, OAK_RIDGE, OAK_FURROW], WOOD),
        species::CYPRESS_BARK => {
            style_of(Fibre, [CYPRESS_PLAIN, SPRUCE_SCALE, PINE_GROOVE], RED_WOOD)
        }
        species::BIRCH_BARK => style_of(Birch, [BIRCH_CREAM, BIRCH_WHITE, BIRCH_BLACK], PALE_WOOD),
        species::BEECH_BARK => style_of(Smooth, [BEECH_PLAIN, BEECH_DARK, LICHEN], PALE_WOOD),
        species::FIR_BARK => style_of(Smooth, [FIR_PLAIN, BEECH_DARK, LICHEN], PALE_WOOD),
        species::BAOBAB_BARK => style_of(Smooth, [BAOBAB_PLAIN, BEECH_DARK, LICHEN], PALE_WOOD),
        species::PINE_BARK => style_of(Plated, [PINE_ORANGE, PINE_PLATE, PINE_GROOVE], WOOD),
        PINE_FOOT_BARK => style_of(Plated, [PINE_GREY, PINE_PLATE, PINE_GROOVE], WOOD),
        species::LARCH_BARK => style_of(Plated, [LARCH_PLAIN, PINE_PLATE, PINE_GROOVE], RED_WOOD),
        SPRUCE_BARK => style_of(Scales, [SPRUCE_PLAIN, SPRUCE_SCALE, OAK_FURROW], PALE_WOOD),
        REDWOOD_BARK => style_of(Fibre, [REDWOOD_RED, REDWOOD_LIGHT, REDWOOD_DARK], RED_WOOD),
        species::CHERRY_BARK => style_of(Peeling, [CHERRY_RED, CHERRY_BAND, CHERRY_CURL], RED_WOOD),
        species::PALM_BARK => style_of(PalmSteps, [PALM_PLAIN, PALM_FIBRE, PALM_SCAR], PALE_WOOD),
        DATE_PALM_BARK => style_of(
            PalmStubs,
            [DATE_PALM_PLAIN, PALM_FIBRE, PALM_SCAR],
            PALE_WOOD,
        ),
        species::JUNGLE_BARK => style_of(Patched, [JUNGLE_PLAIN, LICHEN, JUNGLE_DARK], DARK_WOOD),
        VINED_BARK => Style {
            pattern: Vines,
            tones: [JUNGLE_PLAIN, VINE, DARK_MOSS],
            wood: DARK_WOOD,
        },
        _ => return None,
    })
}

/// Every mean that [`style`] knows.
#[cfg(test)]
pub(super) const MEANS: [Material; 19] = [
    species::WILLOW_BARK,
    species::CYPRESS_BARK,
    BARK,
    species::POPLAR_BARK,
    species::ACACIA_BARK,
    species::BIRCH_BARK,
    species::BEECH_BARK,
    species::FIR_BARK,
    species::BAOBAB_BARK,
    species::PINE_BARK,
    PINE_FOOT_BARK,
    species::LARCH_BARK,
    SPRUCE_BARK,
    REDWOOD_BARK,
    species::CHERRY_BARK,
    species::PALM_BARK,
    DATE_PALM_BARK,
    species::JUNGLE_BARK,
    VINED_BARK,
];

// ---- The unrolled trunk -------------------------------------------------------------------

fn hash(a: i64, b: i64, salt: u32) -> f64 {
    let mut h = (a as u32).wrapping_mul(0x8da6_b343)
        ^ (b as u32).wrapping_mul(0xd816_3841)
        ^ salt.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^= h >> 15;
    f64::from(h >> 8) / f64::from(1u32 << 24)
}

/// The angle of the direction `(x, y)` in turns from 0 to 1, to about 0.001 of a turn.
pub(super) fn turns(x: f64, y: f64) -> f64 {
    let (ax, ay) = (x.abs(), y.abs());
    let big = ax.max(ay);
    if big <= 0.0 {
        return 0.0;
    }
    let m = ax.min(ay) / big;
    let mut a = m * 0.125 + 0.043_45 * m * (1.0 - m);
    if ay > ax {
        a = 0.25 - a;
    }
    if x < 0.0 {
        a = 0.5 - a;
    }
    if y < 0.0 {
        a = 1.0 - a;
    }
    a
}

/// The unrolled trunk: `u` wraps after `around` Voxels.
#[derive(Clone, Copy, Debug)]
pub(super) struct Wrap {
    pub(super) around: f64,
}

impl Wrap {
    /// The number of cells of about `size` Voxels round the trunk, and their real width.
    fn cells(self, size: f64) -> (i64, f64) {
        let n = (self.around / size + 0.5).floor().max(1.0);
        (n as i64, self.around / n)
    }

    /// `u` brought into `0..around`.
    fn wrap(self, u: f64) -> f64 {
        u - (u / self.around).floor() * self.around
    }

    /// The distance round the trunk from 0 to `u`, with its sign.
    fn signed(self, u: f64) -> f64 {
        let d = self.wrap(u);
        if d > self.around * 0.5 {
            d - self.around
        } else {
            d
        }
    }

    /// Value noise in 0..1 with cells of `su` by `sv` Voxels, seamless round the trunk.
    pub(super) fn noise(self, u: f64, v: f64, su: f64, sv: f64, salt: u32) -> f64 {
        let (n, w) = self.cells(su);
        let (x, y) = (self.wrap(u) / w, v / sv);
        let (xi, yi) = (x.floor(), y.floor());
        let smooth = |t: f64| t * t * (3.0 - 2.0 * t);
        let (fx, fy) = (smooth(x - xi), smooth(y - yi));
        let (xi, yi) = (xi as i64, yi as i64);
        let at = |i: i64, j: i64| hash(i.rem_euclid(n), j, salt);
        let low = at(xi, yi) * (1.0 - fx) + at(xi + 1, yi) * fx;
        let high = at(xi, yi + 1) * (1.0 - fx) + at(xi + 1, yi + 1) * fx;
        low * (1.0 - fy) + high * fy
    }

    /// The distances to the nearest two of one jittered point a cell of `su` by `sv` (in cells
    /// scaled back to `su` Voxels) and the nearest point's own number.
    fn voronoi(self, u: f64, v: f64, su: f64, sv: f64, salt: u32) -> (f64, f64, f64) {
        let (n, w) = self.cells(su);
        let (x, y) = (self.wrap(u) / w, v / sv);
        let (xi, yi) = (x.floor() as i64, y.floor() as i64);
        let (mut best, mut second, mut own) = (f64::MAX, f64::MAX, 0.0);
        for i in xi - 1..=xi + 1 {
            for j in yi - 1..=yi + 1 {
                let k = i.rem_euclid(n);
                let dx = x - (i as f64 + 0.15 + 0.7 * hash(k, j, salt));
                let dy = y - (j as f64 + 0.15 + 0.7 * hash(k, j, salt + 1));
                let d = dx * dx + dy * dy;
                if d < best {
                    second = best;
                    best = d;
                    own = hash(k, j, salt + 2);
                } else if d < second {
                    second = d;
                }
            }
        }
        (best.sqrt() * w, second.sqrt() * w, own)
    }

    /// The distance round the trunk from `u` to the nearest of the wandering vertical lines
    /// `spacing` apart, and that line's number.
    fn furrow(self, u: f64, v: f64, spacing: f64, wander: f64, salt: u32) -> (f64, i64) {
        let (n, w) = self.cells(spacing);
        let near = (self.wrap(u) / w).floor() as i64;
        let mut best = (f64::MAX, 0);
        for i in near - 1..=near + 1 {
            let k = i.rem_euclid(n);
            let along = (v + hash(k, 0, salt) * 35.0) / 11.0;
            let step = along.floor();
            let t = along - step;
            let step = step as i64;
            let a = hash(k, step, salt + 1);
            let b = hash(k, step + 1, salt + 1);
            let line = k as f64 * w + (a * (1.0 - t) + b * t - 0.5) * 2.0 * wander;
            let d = self.signed(u - line).abs();
            if d < best.0 {
                best = (d, k);
            }
        }
        best
    }

    /// A horizontal dash of 2 to 5 Voxels in some cells of 6 by 3.
    fn dash(self, u: f64, v: f64, share: f64, salt: u32) -> bool {
        let row = (v / 3.0).floor();
        let (n, w) = self.cells(6.0);
        let x = self.wrap(u + hash(row as i64, 0, salt) * 6.0) / w;
        let col = x.floor();
        let length = 2.0 + hash(col as i64 % n, row as i64, salt + 1) * 3.0;
        v - row * 3.0 < 1.0
            && (x - col) * w < length.min(w - 1.0)
            && hash(col as i64 % n, row as i64, salt + 2) < share
    }
}

// ---- The patterns -------------------------------------------------------------------------

/// What a pattern says at a place: how far out from the plain trunk in Voxels (negative is in)
/// and which Material.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Skin {
    pub(super) relief: f64,
    pub(super) material: Material,
}

fn skin(relief: f64, material: Material) -> Skin {
    Skin { relief, material }
}

/// The farthest that a relief goes in or out, in Voxels.
pub(super) const RELIEF_REACH: f64 = 2.3;

/// `style`'s pattern, `u` Voxels round the trunk, `v` up it in the
/// pattern's own count and `h` Voxels above the ground.
pub(super) fn pattern(style: Style, w: Wrap, u: f64, v: f64, h: f64) -> Skin {
    let [mean, a, b] = style.tones;
    match style.pattern {
        Pattern::Birch => birch(mean, a, b, w, u, v, h),
        Pattern::Smooth => smooth(mean, a, b, w, u, v),
        Pattern::Furrowed => furrowed(mean, a, b, w, u, v),
        Pattern::Plated => plated(mean, a, b, w, u, v),
        Pattern::Scales => scales(mean, a, b, w, u, v),
        Pattern::Fibre => fibre(mean, a, b, w, u, v),
        Pattern::Peeling => peeling(mean, a, b, w, u, v),
        Pattern::PalmSteps => palm_steps(mean, a, b, w, u, v),
        Pattern::PalmStubs => palm_stubs(mean, a, b, w, u, v),
        Pattern::Patched => patched(mean, a, b, w, u, v),
        Pattern::Vines => vines(a, b, mean, w, u, v),
    }
}

fn birch(
    mean: Material,
    white: Material,
    black: Material,
    w: Wrap,
    u: f64,
    v: f64,
    h: f64,
) -> Skin {
    // The dark, broken foot of an old birch.
    let edge = 2.0 + 9.0 * w.noise(u, 0.5, 4.0, 1.0, 11);
    if h < edge {
        let ridge = w.noise(u, v, 2.0, 5.0, 12);
        return if ridge > 0.55 {
            skin(0.6, black)
        } else if ridge > 0.3 {
            skin(0.0, black)
        } else {
            skin(-0.4, mean)
        };
    }
    if w.dash(u, v, 0.45, 21) {
        skin(-0.9, black)
    } else if w.noise(u, v, 5.0, 9.0, 22) > 0.68 {
        skin(0.0, mean)
    } else {
        skin(0.0, white)
    }
}

fn smooth(mean: Material, dark: Material, lichen: Material, w: Wrap, u: f64, v: f64) -> Skin {
    let fold = w.noise(u, v, 11.0, 1.3, 41) < 0.17;
    let swell = w.noise(u, v, 9.0, 14.0, 42) - 0.5;
    let relief = swell * 1.4 + if fold { -0.45 } else { 0.0 };
    let material = if w.noise(u, v, 5.0, 6.0, 43) > 0.72 {
        lichen
    } else if fold || w.noise(u, v, 4.0, 12.0, 44) > 0.68 {
        dark
    } else {
        mean
    };
    skin(relief, material)
}

fn furrowed(mean: Material, ridge: Material, furrow: Material, w: Wrap, u: f64, v: f64) -> Skin {
    let (d, line) = w.furrow(u, v, 4.6, 1.9, 51);
    // Where a furrow closes, the two ridges beside it are one.
    if d < 0.75 && w.noise(line as f64 * 3.0, v, 1.0, 7.0, 52) <= 0.74 {
        return skin(-1.3, furrow);
    }
    if d > 1.55 {
        let top = w.noise(u, v, 2.0, 5.0, 54);
        return skin(
            0.6 + (top - 0.5) * 0.6,
            if top > 0.4 { ridge } else { mean },
        );
    }
    skin(-0.1, mean)
}

fn plated(mean: Material, plate: Material, groove: Material, w: Wrap, u: f64, v: f64) -> Skin {
    let (d1, d2, own) = w.voronoi(u, v, 6.5, 12.0, 71);
    let edge = d2 - d1 + (w.noise(u, v, 2.0, 2.0, 72) - 0.5) * 0.8;
    if edge < 1.0 {
        return skin(-1.3, groove);
    }
    // Flakes: thin layers stepped up inside a plate.
    let flake = w.noise(u, v, 3.0, 2.0, 73);
    let relief = if edge < 2.0 { 0.0 } else { 0.5 } + if flake > 0.7 { 0.5 } else { 0.0 };
    skin(relief, if own < 0.6 { mean } else { plate })
}

fn scales(mean: Material, light: Material, groove: Material, w: Wrap, u: f64, v: f64) -> Skin {
    // Scales about 3 Voxels wide and 4 high in offset rows, each lifted at its foot only in the
    // middle, so that a row does not read as a ledge round the trunk.
    let (n, cw) = w.cells(3.4);
    let x = w.wrap(u + (w.noise(u, v, 4.0, 4.0, 83) - 0.5) * 1.6) / cw;
    let col = x.floor();
    let across = (x - col - 0.5).abs() * cw;
    let col = col as i64 % n;
    let y = v + (col % 2) as f64 * 2.0 + hash(col, 0, 84) * 1.5;
    let row = (y / 4.0).floor();
    let t = y - row * 4.0;
    if across > 1.25 || t > 3.0 {
        return skin(-0.55, if t > 3.0 { groove } else { mean });
    }
    let lift = if t < 1.5 { 0.55 } else { 0.0 };
    let row = row as i64;
    let pale = hash(col, row, 81) > 0.7 || (t < 1.0 && hash(col, row, 82) > 0.55);
    skin(lift, if pale { light } else { mean })
}

fn fibre(mean: Material, light: Material, dark: Material, w: Wrap, u: f64, v: f64) -> Skin {
    let (d, _) = w.furrow(u, v, 7.5, 1.6, 91);
    if d < 0.9 {
        return skin(-2.2, dark);
    }
    if d < 1.8 {
        return skin(-0.9, dark);
    }
    let fibre = w.noise(u, v, 1.0, 9.0, 92);
    let material = if fibre > 0.62 {
        light
    } else if fibre < 0.3 {
        dark
    } else {
        mean
    };
    skin((fibre - 0.5) * 1.4 + 0.3, material)
}

fn peeling(mean: Material, band: Material, curl: Material, w: Wrap, u: f64, v: f64) -> Skin {
    // Peeled curls: a short band that has lifted and shows tan.
    if w.noise(u, v, 7.0, 3.0, 121) > 0.74 {
        return skin(1.1, curl);
    }
    let y = v - (v / 4.0).floor() * 4.0;
    if y < 1.0 && w.noise(u, v, 5.0, 4.0, 122) > 0.35 {
        return skin(0.6, band);
    }
    if w.dash(u, v + 1.0, 0.25, 123) {
        return skin(-0.4, band);
    }
    skin(0.0, mean)
}

fn palm_steps(mean: Material, strand: Material, scar: Material, w: Wrap, u: f64, v: f64) -> Skin {
    // Each segment flares towards its top, over a scar, every 30 cm.
    let y = v + (w.noise(u, v, 6.0, 3.0, 132) - 0.5);
    let y = y - (y / 6.0).floor() * 6.0;
    if y < 1.0 {
        return skin(-0.9, scar);
    }
    let flare = (y - 1.0) / 5.0 * 1.5 - 0.3;
    let fibre = w.noise(u, v, 1.0, 4.0, 133);
    skin(flare, if fibre > 0.6 { strand } else { mean })
}

fn palm_stubs(mean: Material, strand: Material, scar: Material, w: Wrap, u: f64, v: f64) -> Skin {
    // The stubs of old fronds: diamonds in offset rows, standing out at their tops.
    let (_, cw) = w.cells(6.0);
    let mut best = (f64::MAX, 0.0);
    for half in [0.0, 1.0] {
        let x = u + half * cw * 0.5;
        let x = x - (x / cw).floor() * cw - cw * 0.5;
        let y = v + half * 4.0;
        let y = y - (y / 8.0).floor() * 8.0 - 4.0;
        let d = x.abs() / (cw * 0.5) + y.abs() / 4.0;
        if d < best.0 {
            best = (d, y);
        }
    }
    let (d, y) = best;
    if d > 0.82 {
        return skin(-0.6, scar);
    }
    let up = (y / 4.0 + 1.0) * 0.5;
    skin(up * 1.8, if up > 0.6 { strand } else { mean })
}

fn patched(mean: Material, lichen: Material, dark: Material, w: Wrap, u: f64, v: f64) -> Skin {
    let a = w.noise(u, v, 6.0, 8.0, 141) + (w.noise(u, v, 2.0, 2.0, 142) - 0.5) * 0.25;
    let material = if a > 0.66 {
        lichen
    } else if w.noise(u, v, 4.0, 14.0, 143) > 0.64 {
        dark
    } else {
        mean
    };
    skin(w.noise(u, v, 8.0, 12.0, 144) - 0.5, material)
}

fn vines(vine: Material, moss: Material, under: Material, w: Wrap, u: f64, v: f64) -> Skin {
    // Thin strangler vines that wind up the trunk, and moss where water sits.
    for (slant, offset, salt) in [(0.45, 13.0, 161), (-0.3, 34.0, 162), (0.1, 30.0, 163)] {
        let wave = (w.noise(0.0, v, 1.0, 9.0, salt) - 0.5) * 8.0;
        if w.signed(u - offset - slant * v - wave).abs() < 1.1 {
            return skin(1.3, vine);
        }
    }
    let damp = w.noise(u, v, 8.0, 9.0, 164) + (w.noise(u, v, 2.0, 2.0, 165) - 0.5) * 0.3;
    if damp > 0.66 {
        return skin(0.6, if damp > 0.76 { MOSS } else { moss });
    }
    let patch = w.noise(u, v, 5.0, 11.0, 166);
    skin(0.0, if patch > 0.66 { LICHEN } else { under })
}

// ---- Moss ---------------------------------------------------------------------------------

/// The moss on a trunk.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Moss {
    #[default]
    None,
    /// A skirt round the foot, in wet and shady places.
    Skirt,
    /// Cushions up one side with lichen above, on old temperate trees.
    Cushions,
    /// Along the top of a trunk that lies, in a damp place.
    Top,
}

/// `under` with `moss` over it, `side` being 1 on the mossy side of the trunk and -1 on the dry
/// one. `fine` is whether the Voxel is small enough for the moss's speckle.
pub(super) fn mossed(
    moss: Moss,
    w: Wrap,
    (u, v, h): (f64, f64, f64),
    side: f64,
    under: Skin,
    fine: bool,
) -> Skin {
    if moss == Moss::None {
        return under;
    }
    let speckle = w.noise(u, v, 2.0, 2.0, 171);
    let clump = w.noise(u, v, 6.0, 7.0, 172);
    let grown = |relief: f64| {
        let material = match () {
            _ if !fine => MOSS,
            _ if speckle > 0.66 => LIGHT_MOSS,
            _ if speckle < 0.34 => DARK_MOSS,
            _ => MOSS,
        };
        skin(relief + if speckle > 0.55 { 0.4 } else { 0.0 }, material)
    };
    match moss {
        Moss::None => under,
        // `side` is how far up the trunk's side the place is.
        Moss::Top => {
            if side + 0.9 * (clump - 0.5) + 0.3 * (speckle - 0.5) > 0.66 {
                grown(under.relief.max(-0.5) + 0.4)
            } else {
                under
            }
        }
        Moss::Skirt => {
            if h + 5.0 * (speckle - 0.5) < 4.0 + 16.0 * clump {
                grown(under.relief.max(-0.5) + 0.4)
            } else {
                under
            }
        }
        Moss::Cushions => {
            let amount =
                clump + 0.28 * side + 0.25 * (1.0 - h / 40.0).max(0.0) + 0.2 * (speckle - 0.5);
            if amount > 0.95 {
                grown(under.relief.max(-0.3) + 0.35)
            } else if fine && under.relief > 0.0 && w.noise(u, v, 3.0, 3.0, 173) > 0.74 {
                skin(under.relief, LICHEN)
            } else {
                under
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn colour(m: Material) -> [f64; 3] {
        let table = materials::MaterialTable::built_in();
        table.get(m).expect("a material").colour.map(f64::from)
    }

    /// The mean colour of `skins`, seen from outside.
    fn average(skins: impl Iterator<Item = Material>) -> [f64; 3] {
        let (mut sum, mut n) = ([0.0; 3], 0.0);
        for m in skins {
            let c = colour(m);
            sum = std::array::from_fn(|a| sum[a] + c[a]);
            n += 1.0;
        }
        sum.map(|c| c / n)
    }

    /// The places of the pattern on trunks of three thicknesses, above a birch's dark foot.
    fn places() -> impl Iterator<Item = (Wrap, f64, f64, f64)> {
        [30.0, 57.0, 101.0].into_iter().flat_map(|around| {
            let wrap = Wrap { around };
            (0..around as u32).flat_map(move |u| {
                (0..600u32).map(move |v| (wrap, f64::from(u), f64::from(v), f64::from(v) + 14.0))
            })
        })
    }

    /// Coarse levels show the bark's mean colour, so the pattern's tones average to it: a trunk
    /// has no colour step between levels.
    #[test]
    fn every_bark_pattern_averages_to_its_mean_colour() {
        let mut off = Vec::new();
        for mean in MEANS {
            let style = style(mean).expect("a bark");
            let got = average(places().map(|(w, u, v, h)| pattern(style, w, u, v, h).material));
            let want = colour(mean);
            eprintln!(
                "{:?} {:?}: pattern {got:.3?}, mean {want:.3?}",
                mean.0, style.pattern
            );
            // A step that the eye does not see: within 6% of the colour, or 0.006 where it is dark.
            if (0..3).any(|a| (got[a] - want[a]).abs() > (0.06 * want[a]).max(0.006)) {
                off.push((mean.0, got));
            }
        }
        // The dark foot of a birch has a mean of its own.
        let birch = style(species::BIRCH_BARK).expect("a bark");
        let got = average(places().map(|(w, u, v, _)| pattern(birch, w, u, v, 0.5).material));
        let want = colour(BIRCH_FOOT);
        eprintln!("birch foot: pattern {got:.3?}, mean {want:.3?}");
        if (0..3).any(|a| (got[a] - want[a]).abs() > (0.06 * want[a]).max(0.006)) {
            off.push((BIRCH_FOOT.0, got));
        }
        assert!(
            off.is_empty(),
            "patterns that are not their mean: {off:.3?}"
        );
    }

    /// The moss's speckle averages to the moss that a coarse level shows.
    #[test]
    fn the_moss_averages_to_its_mean_colour() {
        let under = Skin {
            relief: 0.0,
            material: BARK,
        };
        let got = average(places().filter_map(|(w, u, v, _)| {
            let skin = mossed(Moss::Skirt, w, (u, v % 40.0, 0.0), 1.0, under, true);
            (skin.material != BARK).then_some(skin.material)
        }));
        let want = colour(MOSS);
        eprintln!("moss: speckle {got:.3?}, mean {want:.3?}");
        assert!((0..3).all(|a| (got[a] - want[a]).abs() <= (0.06 * want[a]).max(0.006)));
    }

    /// The angle in turns that the bark is unrolled by goes once round.
    #[test]
    fn turns_goes_once_round() {
        for (x, y, t) in [
            (1.0, 0.0, 0.0),
            (1.0, 1.0, 0.125),
            (0.0, 1.0, 0.25),
            (-1.0, 0.0, 0.5),
            (0.0, -1.0, 0.75),
        ] {
            assert!((turns(x, y) - t).abs() < 1e-3, "{x} {y}: {}", turns(x, y));
        }
    }
}
