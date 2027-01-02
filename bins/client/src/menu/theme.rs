//! The menus' fonts, colours, corner sizes and spacing (`docs/menus.md`, "Look").
//!
//! The menu fonts are in egui families of their own, so nothing else that egui draws (the F1 panel,
//! the hotbar, the loading screen) changes: egui's `Proportional` and `Monospace` families and its
//! global style are as egui made them. Each menu family falls back to egui's own fonts for the
//! letters its font does not have.
//!
//! Sizes are in points of a 1280 x 720 screen: multiply by [`unit`].

use egui::epaint::Shadow;
use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, Context, FontData, FontDefinitions, FontFamily, FontId, Painter, Pos2, Rect};
use egui::{CornerRadius, Galley, Shape, Stroke, StrokeKind, Vec2};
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

/// The mark around the control that the keyboard is on.
pub fn focus_ring(painter: &Painter, rect: Rect, corner: f32, unit: f32) {
    painter.rect_stroke(
        rect.expand(3.0 * unit),
        radius((corner + 3.0) * unit),
        Stroke::new(2.0 * unit, FOCUS),
        StrokeKind::Outside,
    );
}

/// The shadow under a panel or a toast.
pub fn shadow(rect: Rect, corner: f32, unit: f32) -> Shape {
    Shadow {
        offset: [0, (14.0 * unit).round().clamp(0.0, 127.0) as i8],
        blur: (44.0 * unit).round().clamp(0.0, 255.0) as u8,
        spread: 0,
        color: Color32::from_black_alpha(110),
    }
    .as_shape(rect, radius(corner * unit))
    .into()
}

/// A rounded box filled from `from` to `to`, top left to bottom right.
pub fn gradient(painter: &Painter, rect: Rect, corner: f32, from: Color32, to: Color32) {
    /// Points along each corner's quarter circle.
    const STEPS: usize = 6;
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
        for step in 0..=STEPS {
            let turn = start + 0.25 * step as f32 / STEPS as f32;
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
