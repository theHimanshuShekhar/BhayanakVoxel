//! The menus' fonts, colours, corner sizes and spacing (`docs/menus.md`, "Look").
//!
//! The menu fonts are in egui families of their own, so nothing else that egui draws (the F1 panel,
//! the hotbar, the loading screen) changes: egui's `Proportional` and `Monospace` families and its
//! global style are as egui made them. Each menu family falls back to egui's own fonts for the
//! letters its font does not have.
//!
//! Sizes are in points of a 1280 x 720 screen: multiply by [`unit`].

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, Context, FontData, FontDefinitions, FontFamily, FontId, Painter, Pos2, Rect};
use egui::{CornerRadius, Galley, Id, Mesh, Shape, Stroke, StrokeKind, Vec2, vec2};
use std::sync::Arc;

/// The background.
pub const INK: Color32 = Color32::from_rgb(0x0b, 0x0c, 0x14);
/// A panel's fill: `#11121f` at 62 %.
pub const PANEL: Color32 = Color32::from_rgba_unmultiplied_const(0x11, 0x12, 0x1f, 158);
/// The fill of a control on a panel, and of the row under the pointer.
pub const GLASS: Color32 = Color32::from_rgba_unmultiplied_const(255, 255, 255, 17);
/// The same under the pointer.
pub const GLASS_LIT: Color32 = Color32::from_rgba_unmultiplied_const(255, 255, 255, 28);
/// A hairline border.
pub const LINE: Color32 = Color32::from_rgba_unmultiplied_const(255, 255, 255, 28);
/// A hairline border under the pointer.
pub const LINE_LIT: Color32 = Color32::from_rgba_unmultiplied_const(255, 255, 255, 51);
/// The dark well behind a field, a switch or a choice row.
pub const WELL: Color32 = Color32::from_black_alpha(102);
pub const TEXT: Color32 = Color32::from_rgb(0xf7, 0xf2, 0xe9);
pub const QUIET: Color32 = Color32::from_rgb(0xb7, 0xb2, 0xc6);
/// The accent runs from [`ACCENT`] to [`ACCENT_DEEP`].
pub const ACCENT: Color32 = Color32::from_rgb(0xff, 0xb5, 0x47);
pub const ACCENT_DEEP: Color32 = Color32::from_rgb(0xf3, 0x9a, 0x32);
/// The focus ring.
pub const FOCUS: Color32 = Color32::from_rgb(0xff, 0xd7, 0x8a);
/// Text on the accent.
pub const ON_ACCENT: Color32 = Color32::from_rgb(0x25, 0x15, 0x00);
/// Progress bars (the opening line of #832 and the New World page of #835).
#[allow(dead_code, reason = "the screens of #832 and #835 draw progress")]
pub const PROGRESS: Color32 = Color32::from_rgb(0x5a, 0xd6, 0xc8);
pub const DANGER: Color32 = Color32::from_rgb(0xff, 0x8f, 0x85);

/// Corner sizes, in points at 1280 x 720.
pub mod corner {
    pub const PANEL: f32 = 18.0;
    pub const CONTROL: f32 = 12.0;
    pub const SMALL: f32 = 9.0;
    pub const ROW: f32 = 10.0;
    pub const LIST_ROW: f32 = 14.0;
}

/// Spacing, in points at 1280 x 720.
pub mod space {
    /// Between two controls.
    pub const GAP: f32 = 10.0;
    /// Between a panel's edge and its content.
    pub const PAD: f32 = 20.0;
}

/// The least a point of the menus is, so that a small window stays readable.
const LEAST_UNIT: f32 = 0.6;

/// How many egui points one point of the 1280 x 720 drawing is in this window: the menus are drawn
/// for 1280 x 720 and scale with the screen. A wider or taller window than 16:9 scales by the
/// tighter side.
pub fn unit(ctx: &Context) -> f32 {
    let size = ctx.content_rect().size();
    (size.x / 1280.0).min(size.y / 720.0).max(LEAST_UNIT)
}

/// A font of the menus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    /// Bricolage Grotesque ExtraBold: a screen's title and the game's name.
    Title,
    /// Bricolage Grotesque SemiBold: headings.
    Heading,
    /// Figtree Regular: text.
    Body,
    /// Figtree SemiBold: controls and dial names.
    Strong,
    /// Figtree Bold: the primary button.
    Bold,
    /// JetBrains Mono: numbers and seeds.
    Number,
}

/// Each face's name in egui, and its file.
const FACES: [(Face, &str, &[u8]); 6] = [
    (
        Face::Title,
        "menu-title",
        include_bytes!(
            "../../../../assets/fonts/bricolage-grotesque/BricolageGrotesque-ExtraBold.ttf"
        ),
    ),
    (
        Face::Heading,
        "menu-heading",
        include_bytes!(
            "../../../../assets/fonts/bricolage-grotesque/BricolageGrotesque-SemiBold.ttf"
        ),
    ),
    (
        Face::Body,
        "menu-body",
        include_bytes!("../../../../assets/fonts/figtree/Figtree-Regular.ttf"),
    ),
    (
        Face::Strong,
        "menu-strong",
        include_bytes!("../../../../assets/fonts/figtree/Figtree-SemiBold.ttf"),
    ),
    (
        Face::Bold,
        "menu-bold",
        include_bytes!("../../../../assets/fonts/figtree/Figtree-Bold.ttf"),
    ),
    (
        Face::Number,
        "menu-number",
        include_bytes!("../../../../assets/fonts/jetbrains-mono/JetBrainsMono-Regular.ttf"),
    ),
];

/// The fonts' licences, which go with the font files and are in the program with them.
pub const LICENCES: [(&str, &str); 3] = [
    (
        "Bricolage Grotesque",
        include_str!("../../../../assets/fonts/bricolage-grotesque/OFL.txt"),
    ),
    (
        "Figtree",
        include_str!("../../../../assets/fonts/figtree/OFL.txt"),
    ),
    (
        "JetBrains Mono",
        include_str!("../../../../assets/fonts/jetbrains-mono/OFL.txt"),
    ),
];

impl Face {
    fn name(self) -> &'static str {
        FACES
            .iter()
            .find(|(face, ..)| *face == self)
            .map_or("menu-body", |(_, name, _)| name)
    }

    /// The face at `size` points (already scaled by [`unit`]).
    pub fn font(self, size: f32) -> FontId {
        FontId::new(size, FontFamily::Name(self.name().into()))
    }

    /// The headings are set a little tight, by this share of their size.
    fn tracking(self) -> f32 {
        match self {
            Self::Title | Self::Heading => -0.02,
            _ => 0.0,
        }
    }
}

/// egui's fonts with the menus' families added to them.
pub fn font_definitions() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    for (face, name, bytes) in FACES {
        fonts
            .font_data
            .insert(name.to_string(), Arc::new(FontData::from_static(bytes)));
        let fallback = match face {
            Face::Number => FontFamily::Monospace,
            _ => FontFamily::Proportional,
        };
        let mut family = vec![name.to_string()];
        family.extend(fonts.families.get(&fallback).into_iter().flatten().cloned());
        fonts.families.insert(FontFamily::Name(name.into()), family);
    }
    fonts
}

/// Gives `ctx` the menus' fonts. Call it once, before the context's first pass: a menu control
/// cannot be drawn without them.
pub fn install_fonts(ctx: &Context) {
    ctx.set_fonts(font_definitions());
}

/// `text` laid out in `face` at `size` points (already scaled), on one line, or wrapped at `wrap`.
pub fn galley(
    painter: &Painter,
    face: Face,
    size: f32,
    color: Color32,
    text: &str,
    wrap: f32,
) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap;
    job.append(
        text,
        0.0,
        TextFormat {
            font_id: face.font(size),
            extra_letter_spacing: face.tracking() * size,
            color,
            ..TextFormat::default()
        },
    );
    painter.layout_job(job)
}

/// A corner radius of `radius` points.
pub fn radius(radius: f32) -> CornerRadius {
    CornerRadius::same(radius.round().clamp(0.0, 255.0) as u8)
}

/// The fill and hairline border of a rounded box.
pub fn boxed(painter: &Painter, rect: Rect, corner: f32, fill: Color32, line: Color32, unit: f32) {
    painter.rect(
        rect,
        radius(corner * unit),
        fill,
        Stroke::new(unit, line),
        StrokeKind::Inside,
    );
}

/// The focus ring stands this far out from its control, and is this wide, in points at 1280 x 720.
const RING_GAP: f32 = 3.0;
const RING_WIDTH: f32 = 2.0;

/// How far the focus ring reaches past its control: what clips a control must leave this much room.
pub fn ring_reach(unit: f32) -> f32 {
    (RING_GAP + RING_WIDTH) * unit
}

/// The mark around the control that the keyboard is on.
pub fn focus_ring(painter: &Painter, rect: Rect, corner: f32, unit: f32) {
    painter.rect_stroke(
        rect.expand(RING_GAP * unit),
        radius((corner + RING_GAP) * unit),
        Stroke::new(RING_WIDTH * unit, FOCUS),
        StrokeKind::Outside,
    );
}

/// A soft shadow or glow round the outside of a box, as CSS writes it:
/// `box-shadow: 0 <down> <blur> -<shrink> <color>`, in points at 1280 x 720.
///
/// egui's own `Shadow` also paints under its box. That would darken a glass panel, which lets what
/// is behind it through, so these are drawn outside the box only.
#[derive(Debug)]
pub struct Cast {
    down: f32,
    blur: f32,
    shrink: f32,
    color: Color32,
}

/// Under a glass panel.
const PANEL_SHADOW: Cast = Cast {
    down: 24.0,
    blur: 70.0,
    shrink: 24.0,
    color: Color32::from_black_alpha(0xcc),
};

/// Under the primary button.
pub const BUTTON_GLOW: Cast = Cast {
    down: 10.0,
    blur: 30.0,
    shrink: 10.0,
    color: Color32::from_rgba_unmultiplied_const(0xff, 0x9d, 0x2e, 0x99),
};

/// Under the amber marker of Home's rail.
pub const MARKER_GLOW: Cast = Cast {
    down: 16.0,
    blur: 40.0,
    shrink: 14.0,
    color: Color32::from_rgba_unmultiplied_const(0xff, 0x9d, 0x2e, 0xbb),
};

/// The light line inside a glass panel's top edge.
pub const LIT_EDGE: Color32 = Color32::from_rgba_unmultiplied_const(255, 255, 255, 0x14);

/// A mesh kept from frame to frame, with what it was made for.
#[derive(Clone)]
struct Kept {
    rect: Rect,
    corner: f32,
    unit: f32,
    mesh: Arc<Mesh>,
}

/// The mesh that `make` gives for this box. It is made again only when the box changes, so a still
/// menu makes none. `id` is the box's own.
fn kept(
    ctx: &Context,
    id: Id,
    rect: Rect,
    corner: f32,
    unit: f32,
    make: impl FnOnce() -> Mesh,
) -> Shape {
    let old = ctx
        .data(|d| d.get_temp::<Kept>(id))
        .filter(|k| k.rect == rect && k.corner == corner && k.unit == unit);
    let mesh = match old {
        Some(old) => old.mesh,
        None => {
            let mesh = Arc::new(make());
            let new = Kept {
                rect,
                corner,
                unit,
                mesh: mesh.clone(),
            };
            ctx.data_mut(|d| d.insert_temp(id, new));
            mesh
        }
    };
    Shape::mesh(mesh)
}

/// Points along each corner's quarter circle.
const ARC_STEPS: usize = 6;

/// Points round a rounded box of corner radius `corner` (in egui points), clockwise, at most
/// `spacing` apart along its sides. Each is an anchor and the way out from it: the box's outline is
/// at `anchor + out * corner`.
fn outline(rect: Rect, corner: f32, spacing: f32) -> Vec<(Pos2, Vec2)> {
    // Each corner's centre and the angle its arc starts at, clockwise from the right-hand side.
    let corners = [
        (Pos2::new(rect.max.x - corner, rect.max.y - corner), 0.0),
        (Pos2::new(rect.min.x + corner, rect.max.y - corner), 0.25),
        (Pos2::new(rect.min.x + corner, rect.min.y + corner), 0.5),
        (Pos2::new(rect.max.x - corner, rect.min.y + corner), 0.75),
    ];
    let out = |turn: f32| Vec2::angled(turn * std::f32::consts::TAU);
    let mut points = Vec::new();
    for (place, &(centre, start)) in corners.iter().enumerate() {
        for step in 0..=ARC_STEPS {
            points.push((centre, out(start + 0.25 * step as f32 / ARC_STEPS as f32)));
        }
        // The straight side to the next corner.
        let (next, _) = corners[(place + 1) % corners.len()];
        let parts = ((next - centre).length() / spacing).ceil().max(1.0) as usize;
        for part in 1..parts {
            let anchor = centre + (next - centre) * (part as f32 / parts as f32);
            points.push((anchor, out(start + 0.25)));
        }
    }
    points
}

/// How much of a Gaussian lies below `z` standard deviations (Abramowitz and Stegun, 7.1.27).
fn below(z: f32) -> f32 {
    let x = z.abs() / std::f32::consts::SQRT_2;
    let q = 1.0 + x * (0.278_393 + x * (0.230_389 + x * (0.000_972 + x * 0.078_108)));
    0.5 + 0.5 * (1.0 - 1.0 / (q * q * q * q)).copysign(z)
}

/// The rings of `cast` round the box, from its outline outwards.
fn cast_mesh(rect: Rect, corner: f32, unit: f32, cast: &Cast) -> Mesh {
    /// Rings out from the box.
    const RINGS: usize = 8;
    // As in CSS, the blur is two standard deviations of the Gaussian.
    let sigma = cast.blur * unit / 2.0;
    let caster = rect
        .shrink(cast.shrink * unit)
        .translate(vec2(0.0, cast.down * unit));
    let share = |at: f32, from: f32, to: f32| {
        (below((at - from) / sigma) - below((at - to) / sigma)).max(0.0)
    };
    let reach = (cast.down - cast.shrink + 1.2 * cast.blur) * unit;
    let corner = corner.min(rect.width() / 2.0).min(rect.height() / 2.0);
    let points = outline(rect, corner, 0.75 * sigma);
    let mut mesh = Mesh::default();
    for ring in 0..=RINGS {
        // The first starts just inside the box, so that no seam shows along its edge.
        let out = if ring == 0 {
            -0.5 * unit
        } else {
            reach * ring as f32 / RINGS as f32
        };
        for &(anchor, normal) in &points {
            let at = anchor + normal * (corner + out);
            let color = if ring == RINGS {
                Color32::TRANSPARENT
            } else {
                let cover = share(at.x, caster.left(), caster.right())
                    * share(at.y, caster.top(), caster.bottom());
                cast.color.gamma_multiply(cover.min(1.0))
            };
            mesh.colored_vertex(at, color);
        }
    }
    let round = points.len() as u32;
    for ring in 0..RINGS as u32 {
        for i in 0..round {
            let next = (i + 1) % round;
            let (a, b) = (ring * round + i, ring * round + next);
            let (c, d) = (a + round, b + round);
            mesh.add_triangle(a, c, d);
            mesh.add_triangle(a, d, b);
        }
    }
    mesh
}

/// `cast` round the box `rect` of corner size `corner`, to be painted before the box. `id` is the
/// box's own.
pub fn cast(ctx: &Context, id: Id, rect: Rect, corner: f32, unit: f32, cast: &Cast) -> Shape {
    let round = f32::from(radius(corner * unit).nw);
    kept(ctx, id, rect, round, unit, || {
        cast_mesh(rect, round, unit, cast)
    })
}

/// The light along the inside of a box's top edge, as CSS writes `inset 0 1px 0`: one point wide
/// along the top, and thinning to nothing round the two corners.
fn lit_edge_mesh(rect: Rect, corner: f32, unit: f32) -> Mesh {
    // Inside the border.
    let inner = rect.shrink(unit);
    let corner = (corner - unit).max(0.0);
    let mut mesh = Mesh::default();
    let arcs = [
        (Pos2::new(inner.min.x + corner, inner.min.y + corner), 0.5),
        (Pos2::new(inner.max.x - corner, inner.min.y + corner), 0.75),
    ];
    for (centre, start) in arcs {
        for step in 0..=ARC_STEPS {
            let turn = start + 0.25 * step as f32 / ARC_STEPS as f32;
            let normal = Vec2::angled(turn * std::f32::consts::TAU);
            let outer = centre + normal * corner;
            let width = unit * (-normal.y).max(0.0);
            mesh.colored_vertex(outer, LIT_EDGE);
            mesh.colored_vertex(outer - normal * width, LIT_EDGE);
        }
    }
    let pairs = mesh.vertices.len() as u32 / 2;
    for i in 0..pairs - 1 {
        let (outer, under) = (2 * i, 2 * i + 1);
        mesh.add_triangle(outer, under, under + 2);
        mesh.add_triangle(outer, under + 2, outer + 2);
    }
    mesh
}

/// A glass panel's back, all of it: the large shadow under it, its fill and hairline border, and
/// the light top edge. `id` is the panel's own.
pub fn glass(painter: &Painter, id: Id, rect: Rect, unit: f32) {
    let ctx = painter.ctx();
    let shadow = id.with("shadow");
    painter.add(cast(ctx, shadow, rect, corner::PANEL, unit, &PANEL_SHADOW));
    boxed(painter, rect, corner::PANEL, PANEL, LINE, unit);
    let round = f32::from(radius(corner::PANEL * unit).nw);
    painter.add(kept(ctx, id.with("edge"), rect, round, unit, || {
        lit_edge_mesh(rect, round, unit)
    }));
}

/// Small capitals in the accent, set wide: the line over a title.
pub fn capitals(painter: &Painter, text: &str, unit: f32) -> Arc<Galley> {
    let size = 11.0 * unit;
    let format = TextFormat {
        font_id: Face::Bold.font(size),
        extra_letter_spacing: 0.2 * size,
        color: ACCENT,
        ..TextFormat::default()
    };
    let mut job = LayoutJob::default();
    job.append(&text.to_uppercase(), 0.0, format);
    painter.layout_job(job)
}

/// A rounded box filled from `from` to `to`, top left to bottom right.
pub fn gradient(painter: &Painter, rect: Rect, corner: f32, from: Color32, to: Color32) {
    let corner = corner.min(rect.width() / 2.0).min(rect.height() / 2.0);
    let feather = 1.0 / painter.pixels_per_point();
    let axis = Vec2::new(0.35, 0.94);
    let low = rect.min.to_vec2().dot(axis);
    let span = (rect.max.to_vec2().dot(axis) - low).max(1.0);
    let color =
        |p: Pos2| from.lerp_to_gamma(to, ((p.to_vec2().dot(axis) - low) / span).clamp(0.0, 1.0));
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.center(), color(rect.center()));
    // Each corner's centre and the angle its arc starts at, clockwise from the right-hand side.
    let corners = [
        (Pos2::new(rect.max.x - corner, rect.max.y - corner), 0.0),
        (Pos2::new(rect.min.x + corner, rect.max.y - corner), 0.25),
        (Pos2::new(rect.min.x + corner, rect.min.y + corner), 0.5),
        (Pos2::new(rect.max.x - corner, rect.min.y + corner), 0.75),
    ];
    for (centre, start) in corners {
        for step in 0..=ARC_STEPS {
            let turn = start + 0.25 * step as f32 / ARC_STEPS as f32;
            let normal = Vec2::angled(turn * std::f32::consts::TAU);
            let inner = centre + normal * (corner - feather / 2.0).max(0.0);
            let outer = centre + normal * (corner + feather / 2.0);
            mesh.colored_vertex(inner, color(inner));
            mesh.colored_vertex(outer, Color32::TRANSPARENT);
        }
    }
    let points = (mesh.vertices.len() as u32 - 1) / 2;
    for i in 0..points {
        let next = (i + 1) % points;
        let (inner, outer) = (1 + 2 * i, 2 + 2 * i);
        let (inner_next, outer_next) = (1 + 2 * next, 2 + 2 * next);
        mesh.add_triangle(0, inner, inner_next);
        mesh.add_triangle(inner, outer, outer_next);
        mesh.add_triangle(inner, outer_next, inner_next);
    }
    painter.add(Shape::mesh(mesh));
}
