//! The controls that the menus share, and the panel and screen they sit on.
//!
//! Every control works with the mouse and with the keyboard: egui moves the focus with the arrows
//! and Tab, Enter and Space choose, and Esc lets the focus go. A slider and a choice row take the
//! left and right arrows for themselves. The control with the focus has a ring around it
//! ([`theme::focus_ring`]). All movement is [`motion`]'s, so Reduce motion stops it.

use std::fmt::Debug;
use std::hash::Hash;
use std::ops::RangeInclusive;

use egui::epaint::RectShape;
use egui::{
    Align, Color32, CursorIcon, Event, EventFilter, FocusDirection, Id, Key, Layout, PointerButton,
    Pos2, Rect, Response, Role, Sense, Shape, Stroke, StrokeKind, TextureId, Ui, UiBuilder, Vec2,
    WidgetInfo, pos2, vec2,
};

use super::motion::{self, Curve};
use super::theme::{self, Face, corner, space};

/// What a button is for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Plain,
    /// The one thing the screen is for, filled with the accent.
    Primary,
    /// Something that takes away.
    Danger,
}

/// A button.
pub fn button(ui: &mut Ui, text: &str, kind: Kind) -> Response {
    sized_button(ui, text, kind, 42.0, 18.0, 15.0, corner::CONTROL)
}

/// A button for a row or a toast.
pub fn small_button(ui: &mut Ui, text: &str, kind: Kind) -> Response {
    sized_button(ui, text, kind, 32.0, 12.0, 13.0, corner::SMALL)
}

/// The face, size and colour of a button's text.
fn button_text(kind: Kind) -> (Face, Color32) {
    match kind {
        Kind::Plain => (Face::Strong, theme::TEXT),
        Kind::Primary => (Face::Bold, theme::ON_ACCENT),
        Kind::Danger => (Face::Strong, theme::DANGER),
    }
}

fn sized_button(
    ui: &mut Ui,
    text: &str,
    kind: Kind,
    height: f32,
    padding: f32,
    size: f32,
    round: f32,
) -> Response {
    let s = theme::unit(ui.ctx());
    let (face, color) = button_text(kind);
    let galley = theme::galley(ui.painter(), face, size * s, color, text, f32::INFINITY);
    let wanted = vec2(galley.size().x + 2.0 * padding * s, height * s);
    let (rect, response) = ui.allocate_exact_size(wanted, Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, text));
    let response = response.on_hover_cursor(CursorIcon::PointingHand);

    let ctx = ui.ctx();
    let id = response.id;
    let hovered = response.hovered();
    let flag = |on: bool| if on { 1.0 } else { 0.0 };
    let hover = motion::follow(
        ctx,
        id.with("hover"),
        flag(hovered),
        motion::HOVER,
        Curve::Overshoot,
    );
    let press = motion::follow(
        ctx,
        id.with("press"),
        flag(response.is_pointer_button_down_on()),
        0.1,
        Curve::SoftStop,
    );
    let shine = motion::follow(ctx, id.with("shine"), flag(hovered), 0.6, Curve::SoftStop);
    let shown = Rect::from_center_size(
        rect.center() - vec2(0.0, 2.0 * s * hover),
        rect.size() * (1.0 - 0.04 * press),
    );
    let painter = ui.painter();
    let lit = hover.clamp(0.0, 1.0);
    if kind == Kind::Primary {
        painter.add(theme::cast(
            painter.ctx(),
            id.with("glow"),
            shown,
            round,
            s,
            &theme::BUTTON_GLOW,
        ));
        theme::gradient(painter, shown, round * s, theme::ACCENT, theme::ACCENT_DEEP);
        // A band of light crosses once as the pointer arrives.
        if hovered && shine < 1.0 {
            paint_shine(ui, shown.shrink(2.0 * s), shine);
        }
    } else {
        theme::boxed(
            painter,
            shown,
            round,
            theme::GLASS.lerp_to_gamma(theme::GLASS_LIT, lit),
            theme::LINE.lerp_to_gamma(theme::LINE_LIT, lit),
            s,
        );
    }
    ui.painter()
        .galley(shown.center() - galley.size() / 2.0, galley, color);
    if response.has_focus() {
        theme::focus_ring(ui.painter(), shown, round, s);
    }
    response
}

/// A slanted band of light, `at` of the way across `rect`.
fn paint_shine(ui: &Ui, rect: Rect, at: f32) {
    let width = 0.4 * rect.width();
    let left = rect.left() - 0.6 * rect.width() + 1.9 * rect.width() * at;
    let skew = 0.16 * rect.height();
    let mut mesh = egui::Mesh::default();
    for (x, alpha) in [(0.0, 0), (0.5, 120), (1.0, 0)] {
        let color = Color32::from_white_alpha(alpha);
        mesh.colored_vertex(pos2(left + x * width + skew, rect.top()), color);
        mesh.colored_vertex(pos2(left + x * width - skew, rect.bottom()), color);
    }
    for i in [0, 2] {
        mesh.add_triangle(i, i + 1, i + 2);
        mesh.add_triangle(i + 1, i + 3, i + 2);
    }
    ui.painter()
        .with_clip_rect(rect.intersect(ui.clip_rect()))
        .add(Shape::mesh(mesh));
}

/// A line of text that the player types, as wide as there is room for. `hint` is what it shows
/// while it is empty. Enter gives up the focus: `response.lost_focus()` with Enter pressed is
/// "done".
pub fn field(ui: &mut Ui, text: &mut String, hint: &str) -> Response {
    field_in(ui, text, hint, Face::Body)
}

/// A [`field`] for a number or a seed.
pub fn number_field(ui: &mut Ui, text: &mut String, hint: &str) -> Response {
    field_in(ui, text, hint, Face::Number)
}

fn field_in(ui: &mut Ui, text: &mut String, hint: &str, face: Face) -> Response {
    let s = theme::unit(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0 * s), Sense::hover());
    theme::boxed(
        ui.painter(),
        rect,
        corner::CONTROL,
        theme::WELL,
        theme::LINE,
        s,
    );
    let mut inner = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink2(vec2(14.0 * s, 0.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    let visuals = inner.visuals_mut();
    visuals.text_cursor.stroke.color = theme::ACCENT;
    visuals.selection.bg_fill = theme::ACCENT.gamma_multiply(0.35);
    visuals.selection.stroke.color = theme::TEXT;
    let width = inner.available_width();
    let response = inner.add(
        egui::TextEdit::singleline(text)
            .frame(egui::Frame::NONE)
            .margin(0.0)
            .desired_width(width)
            .font(face.font(15.0 * s))
            .text_color(theme::TEXT)
            .hint_text(
                egui::RichText::new(hint)
                    .color(theme::QUIET)
                    .font(face.font(15.0 * s)),
            )
            // Up and down move to the next control; left and right move in the text.
            .event_filter(EventFilter {
                horizontal_arrows: true,
                vertical_arrows: false,
                tab: false,
                escape: false,
            }),
    );
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect,
            theme::radius(corner::CONTROL * s),
            Stroke::new(4.0 * s, theme::ACCENT.gamma_multiply(0.18)),
            StrokeKind::Outside,
        );
        ui.painter().rect_stroke(
            rect,
            theme::radius(corner::CONTROL * s),
            Stroke::new(2.0 * s, theme::ACCENT),
            StrokeKind::Inside,
        );
    }
    response
}

/// A switch. `label` names it to a screen reader; the words beside it are the caller's (see
/// [`row`]).
pub fn switch(ui: &mut Ui, on: &mut bool, label: &str) -> Response {
    let s = theme::unit(ui.ctx());
    let (rect, mut response) = ui.allocate_exact_size(vec2(46.0, 26.0) * s, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::selected(Role::CheckBox, enabled, *on, label));
    let response = response.on_hover_cursor(CursorIcon::PointingHand);

    let ctx = ui.ctx();
    let target = if *on { 1.0 } else { 0.0 };
    let travel = motion::follow(
        ctx,
        response.id.with("knob"),
        target,
        motion::SWITCH,
        Curve::Overshoot,
    );
    // The knob widens while it is held down.
    let held = motion::follow(
        ctx,
        response.id.with("held"),
        if response.is_pointer_button_down_on() {
            1.0
        } else {
            0.0
        },
        0.2,
        Curve::SoftStop,
    );
    let lit = travel.clamp(0.0, 1.0);
    theme::boxed(
        ui.painter(),
        rect,
        13.0,
        theme::WELL.lerp_to_gamma(theme::ACCENT, lit),
        theme::LINE.lerp_to_gamma(theme::ACCENT, lit),
        s,
    );
    let width = (18.0 + 5.0 * held) * s;
    let left = rect.left() + (4.0 + (20.0 - 5.0 * held) * travel) * s;
    let knob = Rect::from_min_size(pos2(left, rect.center().y - 9.0 * s), vec2(width, 18.0 * s));
    ui.painter()
        .rect_filled(knob, theme::radius(9.0 * s), Color32::WHITE);
    if response.has_focus() {
        theme::focus_ring(ui.painter(), rect, 13.0, s);
    }
    response
}

/// Takes the left and right arrows for the control with the focus, and says how far they were
/// pressed to the right (negative: to the left).
fn sideways(ui: &Ui, id: Id) -> i32 {
    ui.memory_mut(|m| {
        m.set_focus_lock_filter(
            id,
            EventFilter {
                horizontal_arrows: true,
                ..EventFilter::default()
            },
        );
    });
    ui.input(|i| {
        i.events
            .iter()
            .map(|event| match event {
                Event::Key {
                    key: Key::ArrowRight,
                    pressed: true,
                    ..
                } => 1,
                Event::Key {
                    key: Key::ArrowLeft,
                    pressed: true,
                    ..
                } => -1,
                _ => 0,
            })
            .sum()
    })
}

/// A slider over `range` in steps of `step`, with the value beside it as `text` writes it.
/// `label` names it to a screen reader.
pub fn slider(
    ui: &mut Ui,
    value: &mut f32,
    range: RangeInclusive<f32>,
    step: f32,
    label: &str,
    text: impl Fn(f32) -> String,
) -> Response {
    let s = theme::unit(ui.ctx());
    let (least, most) = (*range.start(), *range.end());
    let (rect, mut response) =
        ui.allocate_exact_size(vec2(220.0, 26.0) * s, Sense::click_and_drag());
    // The knob is whole within the control at both ends.
    let track = Rect::from_min_size(
        pos2(rect.left() + 9.0 * s, rect.center().y - 3.0 * s),
        vec2(140.0, 6.0) * s,
    );
    let snap = |v: f32| (least + ((v - least) / step).round() * step).clamp(least, most);
    let before = *value;
    if response.is_pointer_button_down_on()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        let share = ((pointer.x - track.left()) / track.width()).clamp(0.0, 1.0);
        *value = snap(least + share * (most - least));
        response.request_focus();
    }
    if response.has_focus() {
        let presses = sideways(ui, response.id);
        if presses != 0 {
            *value = snap(*value + presses as f32 * step);
        }
    }
    if *value != before {
        response.mark_changed();
    }
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::slider(enabled, f64::from(*value), label));
    let response = response.on_hover_cursor(CursorIcon::PointingHand);

    let held = motion::follow(
        ui.ctx(),
        response.id.with("held"),
        if response.is_pointer_button_down_on() {
            1.0
        } else {
            0.0
        },
        0.2,
        Curve::Overshoot,
    );
    let share = ((*value - least) / (most - least)).clamp(0.0, 1.0);
    let knob = pos2(track.left() + share * track.width(), track.center().y);
    let painter = ui.painter();
    painter.rect_filled(track, theme::radius(3.0 * s), theme::WELL);
    painter.rect_filled(
        Rect::from_min_max(track.min, pos2(knob.x, track.max.y)),
        theme::radius(3.0 * s),
        theme::ACCENT,
    );
    let grow = 1.0 + 0.35 * held;
    painter.circle_filled(knob, 13.0 * s * grow, theme::ACCENT.gamma_multiply(0.33));
    painter.circle_filled(knob, 9.0 * s * grow, Color32::WHITE);
    let shown = theme::galley(
        painter,
        Face::Number,
        12.5 * s,
        theme::TEXT,
        &text(*value),
        f32::INFINITY,
    );
    painter.galley(
        pos2(
            rect.right() - shown.size().x,
            rect.center().y - shown.size().y / 2.0,
        ),
        shown,
        theme::TEXT,
    );
    if response.has_focus() {
        theme::focus_ring(ui.painter(), rect, corner::SMALL, s);
    }
    response
}

/// A row of choices of which one is chosen. The left and right arrows choose the one beside it,
/// and Enter the next one round. `label` names it to a screen reader.
pub fn choice(ui: &mut Ui, selected: &mut usize, options: &[&str], label: &str) -> Response {
    let s = theme::unit(ui.ctx());
    let galleys: Vec<_> = options
        .iter()
        .map(|option| {
            // The colour is given when it is painted.
            theme::galley(
                ui.painter(),
                Face::Strong,
                12.5 * s,
                Color32::PLACEHOLDER,
                option,
                f32::INFINITY,
            )
        })
        .collect();
    let widths: Vec<f32> = galleys.iter().map(|g| g.size().x + 20.0 * s).collect();
    let lefts: Vec<f32> = widths
        .iter()
        .scan(0.0, |left, width| {
            let at = *left;
            *left += width;
            Some(at)
        })
        .collect();
    let pad = 3.0 * s;
    let total = widths.iter().sum::<f32>() + 2.0 * pad;
    let (rect, mut response) = ui.allocate_exact_size(vec2(total, 30.0 * s), Sense::click());
    let last = options.len().saturating_sub(1);
    let before = *selected;
    *selected = (*selected).min(last);
    if response.clicked_by(PointerButton::Primary) {
        if let Some(pointer) = response.interact_pointer_pos() {
            let x = pointer.x - rect.left() - pad;
            *selected = lefts.iter().rposition(|left| x >= *left).unwrap_or(0);
        }
        response.request_focus();
    } else if response.clicked() {
        *selected = (*selected + 1) % options.len().max(1);
    }
    if response.has_focus() {
        let presses = sideways(ui, response.id);
        *selected = (*selected as i32 + presses).clamp(0, last as i32) as usize;
    }
    if *selected != before {
        response.mark_changed();
    }
    let enabled = ui.is_enabled();
    let chosen = options.get(*selected).copied().unwrap_or_default();
    response
        .widget_info(|| WidgetInfo::labeled(Role::ComboBox, enabled, format!("{label}: {chosen}")));
    let response = response.on_hover_cursor(CursorIcon::PointingHand);

    let ctx = ui.ctx();
    let at = |list: &[f32]| list.get(*selected).copied().unwrap_or_default();
    let marker_left = motion::follow(
        ctx,
        response.id.with("left"),
        at(&lefts),
        motion::SLIDE,
        Curve::Overshoot,
    );
    let marker_width = motion::follow(
        ctx,
        response.id.with("width"),
        at(&widths),
        motion::SLIDE,
        Curve::Overshoot,
    );
    theme::boxed(ui.painter(), rect, corner::ROW, theme::WELL, theme::LINE, s);
    let marker = Rect::from_min_size(
        rect.min + vec2(pad + marker_left, pad),
        vec2(marker_width, rect.height() - 2.0 * pad),
    );
    ui.painter()
        .rect_filled(marker, theme::radius(7.0 * s), theme::ACCENT);
    for (i, galley) in galleys.into_iter().enumerate() {
        let centre = pos2(
            rect.left() + pad + lefts[i] + widths[i] / 2.0,
            rect.center().y,
        );
        let color = if i == *selected {
            theme::ON_ACCENT
        } else {
            theme::QUIET
        };
        ui.painter()
            .galley(centre - galley.size() / 2.0, galley, color);
    }
    if response.has_focus() {
        theme::focus_ring(ui.painter(), rect, corner::ROW, s);
    }
    response
}

/// A group that folds open and shut: its heading, and what `add` draws under it while it is
/// `open`. The heading shows `count`, how many things the group holds, at its right end: `add` is
/// not run while the group is shut, so the caller says. Returns the heading's response.
pub fn group(
    ui: &mut Ui,
    title: &str,
    count: usize,
    open: &mut bool,
    add: impl FnOnce(&mut Ui),
) -> Response {
    let s = theme::unit(ui.ctx());
    let (rect, mut response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 44.0 * s), Sense::click());
    if response.clicked() {
        *open = !*open;
        response.mark_changed();
    }
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::selected(Role::DisclosureTriangle, enabled, *open, title));
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let id = response.id;
    let target = if *open { 1.0 } else { 0.0 };
    let turn = motion::follow(
        ui.ctx(),
        id.with("turn"),
        target,
        motion::SWITCH,
        Curve::Overshoot,
    );
    let unfolded = motion::follow(
        ui.ctx(),
        id.with("fold"),
        target,
        motion::SLIDE,
        Curve::SoftStop,
    );
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, theme::radius(corner::ROW * s), theme::GLASS);
    }
    // The chevron points right when shut and down when open.
    let centre = pos2(rect.left() + 14.0 * s, rect.center().y);
    let angle = turn * std::f32::consts::FRAC_PI_2;
    let point = |x: f32, y: f32| {
        let (sin, cos) = angle.sin_cos();
        centre + vec2(x * cos - y * sin, x * sin + y * cos) * s
    };
    ui.painter().add(Shape::convex_polygon(
        vec![point(-3.0, -5.0), point(4.0, 0.0), point(-3.0, 5.0)],
        theme::ACCENT,
        Stroke::NONE,
    ));
    let heading = theme::galley(
        ui.painter(),
        Face::Heading,
        14.0 * s,
        theme::TEXT,
        title,
        f32::INFINITY,
    );
    ui.painter().galley(
        pos2(
            rect.left() + 28.0 * s,
            rect.center().y - heading.size().y / 2.0,
        ),
        heading,
        theme::TEXT,
    );
    let number = theme::galley(
        ui.painter(),
        Face::Number,
        11.0 * s,
        theme::QUIET,
        &count.to_string(),
        f32::INFINITY,
    );
    let at = rect.right_center() - vec2(10.0 * s + number.size().x, number.size().y / 2.0);
    ui.painter().galley(at, number, theme::QUIET);
    if response.has_focus() {
        theme::focus_ring(ui.painter(), rect, corner::ROW, s);
    }
    if unfolded > 0.0 {
        let top = ui.cursor().min;
        let room = Rect::from_min_max(top, ui.max_rect().max);
        let height_id = id.with("height");
        let height: f32 = ui.data(|d| d.get_temp(height_id)).unwrap_or(0.0);
        let mut inner = ui.new_child(UiBuilder::new().max_rect(room).id_salt(id));
        if unfolded < 1.0 {
            let seen = Rect::from_min_size(top, vec2(room.width(), height * unfolded));
            inner.shrink_clip_rect(seen);
        }
        if !*open {
            inner.disable();
        }
        add(&mut inner);
        let full = inner.min_rect().height();
        ui.data_mut(|d| d.insert_temp(height_id, full));
        let taken = Rect::from_min_size(top, vec2(room.width(), full * unfolded.min(1.0)));
        ui.advance_cursor_after_rect(taken);
    } else {
        // The body takes two of egui's numbered ids. Take them when there is no body too, or
        // the groups below change ids, and lose their state, as this one opens and shuts.
        ui.skip_ahead_auto_ids(2);
    }
    response
}

/// One dial: its name and a line of help on the left, and the control that `add` draws on the
/// right.
pub fn row(ui: &mut Ui, name: &str, help: &str, add: impl FnOnce(&mut Ui) -> Response) -> Response {
    let s = theme::unit(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0 * s), Sense::hover());
    let back = ui.painter().add(Shape::Noop);
    let mut right = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink2(vec2(10.0 * s, 0.0)))
            .layout(Layout::right_to_left(Align::Center))
            .id_salt(name),
    );
    let response = add(&mut right);
    if ui.rect_contains_pointer(rect) || response.has_focus() {
        ui.painter().set(
            back,
            RectShape::filled(rect, theme::radius(corner::ROW * s), theme::GLASS),
        );
    }
    let room = (response.rect.left() - rect.left() - 22.0 * s).max(0.0);
    let line = |face: Face, size: f32, color, text: &str| {
        let mut job =
            egui::text::LayoutJob::simple_singleline(text.to_string(), face.font(size * s), color);
        job.wrap = egui::text::TextWrapping::truncate_at_width(room);
        ui.painter().layout_job(job)
    };
    let name = line(Face::Strong, 14.0, theme::TEXT, name);
    let help = line(Face::Body, 12.0, theme::QUIET, help);
    let top = rect.center().y - (name.size().y + help.size().y) / 2.0;
    let left = rect.left() + 10.0 * s;
    let under = top + name.size().y;
    ui.painter().galley(pos2(left, top), name, theme::TEXT);
    ui.painter().galley(pos2(left, under), help, theme::QUIET);
    response
}

/// One row of a list.
pub struct ListRow<'a> {
    pub title: &'a str,
    pub detail: &'a str,
    /// A number at the row's right end, such as a radius or a seed.
    pub number: &'a str,
    /// Its picture, drawn 104 x 60.
    pub picture: Option<TextureId>,
    pub selected: bool,
    /// Its place in the list: rows arrive one after another.
    pub place: usize,
}

/// A list row, as wide as there is room for. `key` tells it from the other rows.
pub fn list_row(ui: &mut Ui, key: impl Hash + Debug, row: &ListRow<'_>) -> Response {
    let s = theme::unit(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 78.0 * s), Sense::hover());
    let id = ui.scope_id().with(("menu-list-row", key));
    let response = ui.interact(rect, id, Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| WidgetInfo::selected(Role::Button, enabled, row.selected, row.title));
    let response = response.on_hover_cursor(CursorIcon::PointingHand);

    let ctx = ui.ctx();
    let arrived = motion::arrive(
        ctx,
        id.with("arrive"),
        row.place as f32 * motion::ROW_STAGGER,
        motion::SCREEN_IN,
        Curve::SoftStop,
    );
    let nudge = motion::follow(
        ctx,
        id.with("hover"),
        if response.hovered() { 5.0 } else { 0.0 },
        0.3,
        Curve::Overshoot,
    );
    let shown = rect.translate(vec2((nudge - 28.0 * (1.0 - arrived)) * s, 0.0));
    let mut painter = ui.painter().clone();
    painter.multiply_opacity(arrived);
    let (fill, line) = if row.selected {
        (theme::ACCENT.gamma_multiply(0.13), theme::ACCENT)
    } else if response.hovered() {
        (theme::GLASS_LIT, Color32::TRANSPARENT)
    } else {
        (theme::GLASS, Color32::TRANSPARENT)
    };
    theme::boxed(&painter, shown, corner::LIST_ROW, fill, line, s);
    let picture = Rect::from_min_size(shown.min + Vec2::splat(9.0 * s), vec2(104.0, 60.0) * s);
    let round = theme::radius(corner::SMALL * s);
    match row.picture {
        Some(texture) => {
            let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
            painter
                .add(RectShape::filled(picture, round, Color32::WHITE).with_texture(texture, uv));
        }
        None => {
            painter.rect_filled(picture, round, theme::INK);
        }
    }
    let number = theme::galley(
        &painter,
        Face::Number,
        12.5 * s,
        theme::QUIET,
        row.number,
        f32::INFINITY,
    );
    let left = picture.right() + 14.0 * s;
    let end = shown.right() - 14.0 * s - number.size().x;
    let words = painter.with_clip_rect(
        Rect::from_min_max(pos2(left, shown.top()), pos2(end - 8.0 * s, shown.bottom()))
            .intersect(painter.clip_rect()),
    );
    let title = theme::galley(
        &words,
        Face::Bold,
        16.0 * s,
        theme::TEXT,
        row.title,
        f32::INFINITY,
    );
    let detail = theme::galley(
        &words,
        Face::Body,
        13.0 * s,
        theme::QUIET,
        row.detail,
        f32::INFINITY,
    );
    let top = shown.center().y - (title.size().y + detail.size().y) / 2.0;
    let under = top + title.size().y;
    words.galley(pos2(left, top), title, theme::TEXT);
    words.galley(pos2(left, under), detail, theme::QUIET);
    painter.galley(
        pos2(end, shown.center().y - number.size().y / 2.0),
        number,
        theme::QUIET,
    );
    if response.has_focus() {
        theme::focus_ring(&painter, shown, corner::LIST_ROW, s);
    }
    response
}

struct Toast {
    number: u64,
    message: String,
    action: Option<String>,
    /// When it was first drawn.
    born: Option<f64>,
    acted: bool,
}

/// The short message at the bottom of the screen, such as "World deleted" with Undo. There is one
/// at a time: a new one takes the old one's place. It leaves by itself after
/// [`motion::TOAST_STAYS`] seconds.
#[derive(Default)]
pub struct Toasts {
    shown: Option<Toast>,
    count: u64,
}

impl Toasts {
    /// Whether a message is on the screen, or about to be.
    pub fn is_up(&self) -> bool {
        self.shown.is_some()
    }

    /// Shows `message`, with a button that says `action` if there is one.
    pub fn push(&mut self, message: impl Into<String>, action: Option<&str>) {
        self.count += 1;
        self.shown = Some(Toast {
            number: self.count,
            message: message.into(),
            action: action.map(str::to_string),
            born: None,
            acted: false,
        });
    }

    /// Draws the message over what `ui` has drawn so far, so call it last. True once, when its
    /// button is chosen.
    pub fn show(&mut self, ui: &mut Ui) -> bool {
        let Some(toast) = &mut self.shown else {
            return false;
        };
        let ctx = ui.ctx().clone();
        let s = theme::unit(&ctx);
        let now = ctx.input(|i| i.time);
        let age = (now - *toast.born.get_or_insert(now)) as f32;
        let leaving = toast.acted || age >= motion::TOAST_STAYS;
        let Some(there) = motion::presence(
            &ctx,
            Id::unique(("menu-toast", toast.number)),
            !leaving,
            motion::TOAST_IN,
            motion::SCREEN_OUT,
        ) else {
            self.shown = None;
            return false;
        };
        ctx.request_repaint();
        let message = theme::galley(
            ui.painter(),
            Face::Strong,
            14.0 * s,
            theme::TEXT,
            &toast.message,
            f32::INFINITY,
        );
        let action = toast.action.as_deref().map(|text| {
            let (face, color) = button_text(Kind::Plain);
            let words = theme::galley(ui.painter(), face, 13.0 * s, color, text, f32::INFINITY);
            (text, vec2(words.size().x + 24.0 * s, 32.0 * s))
        });
        let width = 32.0 * s + message.size().x + action.map_or(0.0, |(_, size)| size.x + 14.0 * s);
        let screen = ctx.content_rect();
        let rise = 24.0 * (1.0 - Curve::Overshoot.at(there)) * s;
        let rect = Rect::from_min_size(
            pos2(
                screen.center().x - width / 2.0,
                screen.bottom() - 78.0 * s + rise,
            ),
            vec2(width, 56.0 * s),
        );
        let mut inner = ui.new_child(
            UiBuilder::new()
                .max_rect(rect)
                .id_salt(("menu-toast", toast.number)),
        );
        inner.set_clip_rect(screen);
        inner.multiply_opacity(there);
        theme::glass(inner.painter(), Id::unique("menu-toast-glass"), rect, s);
        let text_top = rect.center().y - message.size().y / 2.0;
        inner
            .painter()
            .galley(pos2(rect.left() + 16.0 * s, text_top), message, theme::TEXT);
        // The time it has left. With Reduce motion the bar stays whole.
        let left = if motion::reduce_motion(&ctx) {
            1.0
        } else {
            (1.0 - age / motion::TOAST_STAYS).clamp(0.0, 1.0)
        };
        inner.painter().rect_filled(
            Rect::from_min_size(
                pos2(rect.left() + 14.0 * s, rect.bottom() - 4.0 * s),
                vec2((rect.width() - 28.0 * s) * left, 3.0 * s),
            ),
            theme::radius(1.5 * s),
            theme::ACCENT,
        );
        let mut chosen = false;
        if let Some((text, size)) = action {
            let place = Rect::from_min_size(
                pos2(
                    rect.right() - 16.0 * s - size.x,
                    rect.center().y - size.y / 2.0,
                ),
                size,
            );
            let mut button_ui = inner.new_child(UiBuilder::new().max_rect(place));
            if leaving {
                button_ui.disable();
            }
            if small_button(&mut button_ui, text, Kind::Plain).clicked() {
                toast.acted = true;
                chosen = true;
            }
        }
        chosen
    }
}

/// What is too tall for its room scrolls. egui brings the control that takes the focus into sight;
/// with Reduce motion it does so at once.
pub fn scroll(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let still = motion::reduce_motion(ui.ctx());
    // The scroll area clips at its top and bottom: the first and the last control keep room there
    // for the whole focus ring.
    let ring = theme::ring_reach(theme::unit(ui.ctx()))
        .ceil()
        .min(f32::from(i8::MAX)) as i8;
    let room = egui::Margin {
        left: 0,
        right: 0,
        top: ring,
        bottom: ring,
    };
    ui.scope(|ui| {
        // A bar that is always the same width: a floating one grows under the pointer.
        ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .animated(!still)
            .content_margin(room)
            .show(ui, add);
    });
}

/// A screen's title under its line of small amber capitals, `over`.
pub fn heading(ui: &mut Ui, over: &str, title: &str) {
    let s = theme::unit(ui.ctx());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0 * s), Sense::hover());
    let painter = ui.painter();
    let small = theme::capitals(painter, over, s);
    let big = theme::galley(
        painter,
        Face::Title,
        30.0 * s,
        theme::TEXT,
        title,
        f32::INFINITY,
    );
    let small_at = pos2(rect.left(), rect.top() + 8.0 * s - small.size().y / 2.0);
    let big_at = pos2(rect.left(), rect.top() + 34.0 * s - big.size().y / 2.0);
    painter.galley(small_at, small, theme::ACCENT);
    painter.galley(big_at, big, theme::TEXT);
}

/// A glass panel that fills `rect`, with its content laid out inside. `key` tells it from the
/// other panels.
pub fn panel<R>(
    ui: &mut Ui,
    rect: Rect,
    key: impl Hash + Debug,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let s = theme::unit(ui.ctx());
    theme::glass(
        ui.painter(),
        ui.scope_id().with(("menu-glass", &key)),
        rect,
        s,
    );
    let mut inner = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink(space::PAD * s))
            .id_salt(key),
    );
    inner.spacing_mut().item_spacing = Vec2::splat(space::GAP * s);
    inner.set_clip_rect(rect.intersect(ui.clip_rect()));
    add(&mut inner)
}

/// A screen, drawn by `add` over all of `ui` while it is `open`: it arrives rising and fading in,
/// and leaves upward. While it leaves, its controls take no input. `key` tells it from the other
/// screens.
pub fn screen(ui: &mut Ui, key: impl Hash + Debug, open: bool, add: impl FnOnce(&mut Ui)) {
    let id = Id::unique(("menu-screen", &key));
    let Some(there) = motion::presence(ui.ctx(), id, open, motion::SCREEN_IN, motion::SCREEN_OUT)
    else {
        return;
    };
    let s = theme::unit(ui.ctx());
    let eased = Curve::SoftStop.at(there);
    let rise = if open { 10.0 } else { -8.0 } * (1.0 - eased) * s;
    let rect = ui.max_rect();
    let mut inner = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.translate(vec2(0.0, rise)))
            .id_salt(key),
    );
    inner.set_clip_rect(rect);
    if !open {
        inner.disable();
    }
    inner.set_opacity(eased);
    add(&mut inner);
}

/// Gives `first` the focus when an arrow is pressed and no control has it, so that a screen can be
/// worked with the keyboard alone. Call it with a screen's first control. (Tab does this by
/// itself.)
pub fn keep_focus(ui: &Ui, first: &Response) {
    let arrow = ui.input(|i| {
        [
            Key::ArrowUp,
            Key::ArrowDown,
            Key::ArrowLeft,
            Key::ArrowRight,
        ]
        .into_iter()
        .any(|key| i.key_pressed(key))
    });
    if arrow && ui.memory(|m| m.focused().is_none()) {
        first.request_focus();
        // The arrow is used up: egui would move the focus on by it at the end of the pass.
        ui.memory_mut(|m| m.move_focus(FocusDirection::None));
    }
}
