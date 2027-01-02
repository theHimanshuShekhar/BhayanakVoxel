//! The Home screen's rail and pages, and the small panel in a World (#832, `docs/menus.md`,
//! "Screens"). On screen a Save is a "World".
//!
//! This only draws and says what the player chose ([`Choice`]); `flow` does it. Every choice
//! works with the mouse and with the keyboard: the arrows move, Enter chooses, Esc goes back, and
//! the focus is always marked.

use std::time::SystemTime;

use egui::{
    Align2, Color32, Id, Key, Modifiers, Pos2, Rect, Response, Role, Sense, Shape, TextureId, Ui,
    UiBuilder, WidgetInfo, pos2, vec2,
};

use super::controls::{self, Kind, ListRow};
use super::motion::{self, Curve};
use super::theme::{self, Face};

/// The radii the New World form offers, in km (`docs/menus.md`; #835 draws them on a globe).
pub const RADIUS_KM: std::ops::RangeInclusive<f32> = 25.0..=200.0;
const RADIUS_STEP: f32 = 5.0;
const DEFAULT_RADIUS_KM: f32 = 100.0;
const DEFAULT_NAME: &str = "New World";
const NAME_CHARS: usize = 32;

/// What the player chose.
#[derive(Clone, Debug, PartialEq)]
pub enum Choice {
    /// Continue, or a World of the list.
    Open(Box<save::SaveSummary>),
    Create {
        name: String,
        seed: String,
        radius_km: u32,
    },
    ReduceMotion(bool),
    DebugWindow(bool),
    Quit,
    /// Write the Save that could not be written.
    Retry,
    /// Give up what could not be written.
    Discard,
    /// Give up the World that is loading.
    CancelLoading,
    /// The panel in a World.
    Resume,
    SaveAndQuit,
}

/// Which part of Home is up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Rail,
    Worlds,
    NewWorld,
    Settings,
}

/// What Home shows that it does not keep itself.
pub struct View<'a> {
    /// The Debug window setting, as it is kept.
    pub debug_window: bool,
    pub now: SystemTime,
    pub reduce_motion: bool,
    /// The newest saved picture of the Continue World, and its width over its height.
    pub picture: Option<(TextureId, f32)>,
    /// A seed for a New World that has none yet.
    pub fresh_seed: u64,
    /// Why the last World could not be saved, while it is not.
    pub unsaved: Option<&'a str>,
    /// Whether trying again can save it: not once its writer has panicked.
    pub can_retry: bool,
}

/// Home's state between frames.
#[derive(Default)]
pub struct Home {
    pub page: Page,
    /// The Worlds, last played first ([`save::list`]).
    pub worlds: Vec<save::SaveSummary>,
    /// What went wrong last, said until the player moves on.
    pub message: Option<String>,
    name: String,
    seed: String,
    radius: f32,
    selected: usize,
    /// The next frame gives the focus to the page's first control.
    focus_first: bool,
}

impl Home {
    /// The World that Continue opens: the last played that can be opened.
    pub fn last(&self) -> Option<&save::SaveSummary> {
        self.worlds.iter().find(|world| world.problem.is_none())
    }

    /// Goes to `page`, with the focus on its first control.
    pub fn turn_to(&mut self, page: Page) {
        if page == Page::NewWorld {
            self.name = DEFAULT_NAME.into();
            self.seed.clear();
            self.radius = DEFAULT_RADIUS_KM;
        }
        self.page = page;
        self.focus_first = true;
        self.selected = 0;
    }

    /// Draws Home over the whole window, and gives the choice made this frame.
    pub fn show(&mut self, ui: &mut Ui, view: &View<'_>) -> Option<Choice> {
        shade(ui);
        if let Some(why) = view.unsaved {
            return unsaved(ui, why, view.can_retry);
        }
        // Esc goes back. Read before the controls, so that a text field cannot keep it.
        if self.page != Page::Rail && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.turn_to(Page::Rail);
        }
        let choice = match self.page {
            Page::Rail => self.rail(ui, view),
            Page::Worlds => self.worlds(ui, view),
            Page::NewWorld => self.new_world(ui, view),
            Page::Settings => self.settings(ui, view),
        };
        self.foot(ui);
        choice
    }

    fn foot(&self, ui: &Ui) {
        let s = theme::unit(ui.ctx());
        let window = ui.max_rect();
        let painter = ui.painter();
        painter.text(
            window.left_bottom() + vec2(58.0, -28.0) * s,
            Align2::LEFT_CENTER,
            "↑↓ move   Enter choose   Esc back",
            Face::Body.font(13.0 * s),
            theme::QUIET,
        );
        if let Some(message) = &self.message {
            let galley = painter.layout(
                message.clone(),
                Face::Strong.font(15.0 * s),
                theme::DANGER,
                window.width() * 0.5,
            );
            let at = window.right_bottom() - galley.size() - vec2(40.0, 40.0) * s;
            let back = Rect::from_min_size(at, galley.size()).expand(12.0 * s);
            theme::boxed(
                painter,
                back,
                theme::corner::CONTROL * s,
                theme::INK,
                theme::LINE,
                s,
            );
            painter.galley(at, galley, theme::DANGER);
        }
    }

    fn rail(&mut self, ui: &mut Ui, view: &View<'_>) -> Option<Choice> {
        let s = theme::unit(ui.ctx());
        let window = ui.max_rect();
        let last = self.last().cloned();
        let detail = last
            .as_ref()
            .map(|world| format!("{} · {}", world.name, ago(world.played, view.now)));
        let mut items = Vec::new();
        if last.is_some() {
            items.push("Continue");
        }
        items.extend(["Worlds", "New World", "Settings", "Quit"]);

        painter_title(ui, window.min + vec2(58.0, 110.0) * s, s);
        let back = ui.painter().add(Shape::Noop);
        let mut at = window.min + vec2(58.0, 176.0) * s;
        let mut rects = Vec::new();
        let mut responses = Vec::new();
        for &item in &items {
            let height = if item == "Continue" { 76.0 } else { 52.0 };
            let rect = Rect::from_min_size(at, vec2(348.0, height) * s);
            let response = ui.interact(rect, Id::unique(("menu-rail", item)), Sense::click());
            response.widget_info(|| WidgetInfo::labeled(Role::Button, true, item));
            rects.push(rect);
            responses.push(response);
            at.y = rect.bottom() + 6.0 * s;
        }
        let selected = self.select(ui, &responses);
        let choice = items
            .iter()
            .zip(&responses)
            .find(|(_, response)| response.clicked())
            .map(|(&item, _)| item);

        // The amber marker slides to the chosen line.
        let slide = |what: &str, to: f32| {
            motion::follow(
                ui.ctx(),
                Id::unique(("menu-rail-marker", what)),
                to,
                motion::SLIDE,
                Curve::Overshoot,
            )
        };
        let marker = rects[selected];
        let marker = Rect::from_min_size(
            pos2(marker.left(), slide("y", marker.top())),
            vec2(marker.width(), slide("h", marker.height())),
        );
        ui.painter().set(
            back,
            Shape::rect_filled(marker, theme::radius(16.0 * s), theme::ACCENT),
        );
        for (place, (&item, &rect)) in items.iter().zip(&rects).enumerate() {
            let (text, quiet) = if place == selected {
                (theme::ON_ACCENT, theme::ON_ACCENT)
            } else {
                (theme::TEXT, theme::QUIET)
            };
            let painter = ui.painter();
            let left = rect.left() + 18.0 * s;
            if item == "Continue" {
                painter.text(
                    pos2(left, rect.top() + 25.0 * s),
                    Align2::LEFT_CENTER,
                    item,
                    Face::Bold.font(21.0 * s),
                    text,
                );
                let space =
                    Rect::from_min_max(rect.min, pos2(rect.right() - 126.0 * s, rect.bottom()));
                painter.with_clip_rect(space).text(
                    pos2(left, rect.top() + 53.0 * s),
                    Align2::LEFT_CENTER,
                    detail.as_deref().unwrap_or_default(),
                    Face::Body.font(13.0 * s),
                    quiet,
                );
                if let Some((picture, aspect)) = view.picture {
                    let frame = Rect::from_min_size(
                        pos2(rect.right() - 116.0 * s, rect.center().y - 30.0 * s),
                        vec2(104.0, 60.0) * s,
                    );
                    let uv = cover(aspect, frame.aspect_ratio());
                    egui::Image::new((picture, frame.size()))
                        .uv(uv)
                        .corner_radius(theme::radius(theme::corner::SMALL * s))
                        .paint_at(ui, frame);
                }
            } else {
                painter.text(
                    pos2(left, rect.center().y),
                    Align2::LEFT_CENTER,
                    item,
                    Face::Bold.font(21.0 * s),
                    text,
                );
            }
        }
        if responses[selected].has_focus() {
            theme::focus_ring(ui.painter(), rects[selected], 16.0 * s, s);
        }

        match choice? {
            "Continue" => last.map(|world| Choice::Open(Box::new(world))),
            "Worlds" => {
                self.turn_to(Page::Worlds);
                None
            }
            "New World" => {
                self.turn_to(Page::NewWorld);
                None
            }
            "Settings" => {
                self.turn_to(Page::Settings);
                None
            }
            _ => Some(Choice::Quit),
        }
    }

    /// Which of a list of lines is chosen: the one with the focus, which the mouse takes with it
    /// when it moves onto a line. There always is one.
    fn select(&mut self, ui: &Ui, responses: &[Response]) -> usize {
        self.selected = self.selected.min(responses.len().saturating_sub(1));
        let moved = ui.input(|i| i.pointer.is_moving());
        if let Some(over) = responses.iter().position(|r| moved && r.hovered()) {
            responses[over].request_focus();
            self.selected = over;
        } else if let Some(focused) = responses.iter().position(Response::has_focus) {
            self.selected = focused;
        } else if (self.focus_first || ui.memory(|m| m.focused().is_none()))
            && let Some(response) = responses.get(self.selected)
        {
            response.request_focus();
        }
        self.focus_first = false;
        self.selected
    }

    /// A page's panel on the left, with its heading.
    fn page(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
        let s = theme::unit(ui.ctx());
        let window = ui.max_rect();
        let rect = Rect::from_min_max(
            window.min + vec2(40.0, 40.0) * s,
            pos2(window.left() + 560.0 * s, window.bottom() - 60.0 * s),
        );
        controls::panel(ui, rect, title, |ui| {
            let (line, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 44.0 * s), Sense::hover());
            ui.painter().text(
                line.left_center(),
                Align2::LEFT_CENTER,
                title,
                Face::Heading.font(30.0 * s),
                theme::TEXT,
            );
            ui.add_space(theme::space::GAP * s);
            add(ui);
        });
    }

    /// The plain list of Worlds. #63 builds the full screen.
    fn worlds(&mut self, ui: &mut Ui, view: &View<'_>) -> Option<Choice> {
        let (mut choice, mut back) = (None, false);
        let first = std::mem::take(&mut self.focus_first);
        let worlds = &self.worlds;
        Self::page(ui, "Worlds", |ui| {
            let s = theme::unit(ui.ctx());
            let way_back = controls::button(ui, "Back", Kind::Plain);
            back = way_back.clicked();
            // With no World to open, Back has the focus: there always is one.
            if first && worlds.iter().all(|world| world.problem.is_some()) {
                way_back.request_focus();
            }
            ui.add_space(theme::space::GAP * s);
            if worlds.is_empty() {
                label(
                    ui,
                    "There is no World yet. Make one with New World.",
                    theme::QUIET,
                );
            }
            controls::scroll(ui, |ui| {
                let mut focused = false;
                for (place, world) in worlds.iter().enumerate() {
                    let detail = match &world.problem {
                        Some(save::SaveError::Busy(_)) => {
                            "Busy: the disk has not finished with it yet".into()
                        }
                        Some(problem) => problem.to_string(),
                        None => format!(
                            "{} km · played {}",
                            radius_km(world),
                            ago(world.played, view.now)
                        ),
                    };
                    let response = controls::list_row(
                        ui,
                        &world.dir,
                        &ListRow {
                            title: &world.name,
                            detail: &detail,
                            number: "",
                            picture: None,
                            selected: false,
                            place,
                        },
                    );
                    if first && !focused && world.problem.is_none() {
                        response.request_focus();
                        focused = true;
                    }
                    if response.has_focus() {
                        response.scroll_to_me(None);
                    }
                    if response.clicked() && world.problem.is_none() {
                        choice = Some(Choice::Open(Box::new(world.clone())));
                    }
                }
            });
        });
        if back {
            self.turn_to(Page::Rail);
        }
        keep_a_focus(ui);
        choice
    }

    /// Name, seed and radius. #835 adds the globe.
    fn new_world(&mut self, ui: &mut Ui, view: &View<'_>) -> Option<Choice> {
        if self.seed.is_empty() && self.focus_first {
            self.seed = view.fresh_seed.to_string();
        }
        let first = std::mem::take(&mut self.focus_first);
        let (mut create, mut back) = (false, false);
        let Self {
            name, seed, radius, ..
        } = self;
        Self::page(ui, "New World", |ui| {
            let s = theme::unit(ui.ctx());
            label(ui, "Name", theme::QUIET);
            let name_field = controls::field(ui, name, DEFAULT_NAME);
            if first {
                name_field.request_focus();
            }
            if let Some((at, _)) = name.char_indices().nth(NAME_CHARS) {
                name.truncate(at);
            }
            ui.add_space(theme::space::GAP * s);
            label(ui, "Seed (a number or any text)", theme::QUIET);
            let seed_field = controls::number_field(ui, seed, "a number or any text");
            // Enter in either field makes the World: both are filled in already.
            create = (name_field.lost_focus() || seed_field.lost_focus())
                && ui.input(|i| i.key_pressed(Key::Enter));
            if controls::small_button(ui, "Reroll", Kind::Plain).clicked() {
                *seed = view.fresh_seed.to_string();
            }
            ui.add_space(theme::space::GAP * s);
            controls::slider(ui, radius, RADIUS_KM, RADIUS_STEP, "Planet radius", |km| {
                format!("{km:.0} km")
            });
            ui.add_space(theme::space::PAD * s);
            ui.horizontal(|ui| {
                back = controls::button(ui, "Back", Kind::Plain).clicked();
                create |= controls::button(ui, "Create World", Kind::Primary).clicked();
            });
        });
        keep_a_focus(ui);
        if back {
            self.turn_to(Page::Rail);
            return None;
        }
        create.then(|| Choice::Create {
            name: match self.name.trim() {
                "" => DEFAULT_NAME.into(),
                name => name.into(),
            },
            seed: self.seed.clone(),
            radius_km: self.radius.round() as u32,
        })
    }

    /// Only Reduce motion, Debug window and Back. #833 builds the drawer.
    fn settings(&mut self, ui: &mut Ui, view: &View<'_>) -> Option<Choice> {
        let first = std::mem::take(&mut self.focus_first);
        let mut on = view.reduce_motion;
        let (mut choice, mut back) = (None, false);
        Self::page(ui, "Settings", |ui| {
            let s = theme::unit(ui.ctx());
            let response = controls::row(ui, "Reduce motion", "Menus stay still", |ui| {
                controls::switch(ui, &mut on, "Reduce motion")
            });
            if first {
                response.request_focus();
            }
            if response.changed() {
                choice = Some(Choice::ReduceMotion(on));
            }
            let mut debug_window = view.debug_window;
            let response = controls::row(ui, "Debug window", "F1 in play", |ui| {
                controls::switch(ui, &mut debug_window, "Debug window")
            });
            if response.changed() {
                choice = Some(Choice::DebugWindow(debug_window));
            }
            ui.add_space(theme::space::PAD * s);
            back = controls::button(ui, "Back", Kind::Plain).clicked();
        });
        keep_a_focus(ui);
        if back {
            self.turn_to(Page::Rail);
        }
        choice
    }
}

/// The radius of `world`, in whole km.
fn radius_km(world: &save::SaveSummary) -> u32 {
    crate::PlanetConfig {
        seed: world.seed,
        radius: world.radius,
    }
    .radius_km()
}

/// When nothing has the focus (a click on the background), the next arrow gives it back.
fn keep_a_focus(ui: &Ui) {
    let lost = ui.memory(|m| m.focused().is_none());
    let arrow = ui.input(|i| i.key_pressed(Key::ArrowDown) || i.key_pressed(Key::ArrowUp));
    if lost && arrow {
        ui.memory_mut(|m| m.move_focus(egui::FocusDirection::Next));
    }
}

/// One line of text in the menus' font.
fn label(ui: &mut Ui, text: &str, color: Color32) {
    let s = theme::unit(ui.ctx());
    let galley = ui.painter().layout(
        text.to_string(),
        Face::Body.font(14.0 * s),
        color,
        ui.available_width(),
    );
    let (rect, _) = ui.allocate_exact_size(
        vec2(ui.available_width(), galley.size().y + 4.0 * s),
        Sense::hover(),
    );
    ui.painter().galley(rect.min, galley, color);
}

fn painter_title(ui: &Ui, at: Pos2, s: f32) {
    ui.painter().text(
        at,
        Align2::LEFT_CENTER,
        crate::TITLE,
        Face::Title.font(44.0 * s),
        theme::TEXT,
    );
}

/// Darkens the picture behind the rail, from the left and from below, so that text reads.
fn shade(ui: &Ui) {
    let window = ui.max_rect();
    let ink = |alpha| Color32::from_rgba_unmultiplied(0x09, 0x0a, 0x13, alpha);
    let band = |rect: Rect, colors: [Color32; 4]| {
        let mut mesh = egui::Mesh::default();
        for (corner, color) in [
            rect.left_top(),
            rect.right_top(),
            rect.right_bottom(),
            rect.left_bottom(),
        ]
        .into_iter()
        .zip(colors)
        {
            mesh.colored_vertex(corner, color);
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        ui.painter().add(Shape::mesh(mesh));
    };
    let x = |part: f32| window.left() + window.width() * part;
    let side = |from: f32, to: f32| {
        Rect::from_min_max(pos2(x(from), window.top()), pos2(x(to), window.bottom()))
    };
    band(
        side(0.0, 0.26),
        [ink(0xee), ink(0xb8), ink(0xb8), ink(0xee)],
    );
    band(side(0.26, 0.56), [ink(0xb8), ink(0), ink(0), ink(0xb8)]);
    let low = Rect::from_min_max(
        pos2(window.left(), window.top() + window.height() * 0.7),
        window.max,
    );
    band(low, [ink(0), ink(0), ink(0x88), ink(0x88)]);
}

/// A panel in the middle of the window.
fn middle(ui: &mut Ui, key: &str, size: egui::Vec2, add: impl FnOnce(&mut Ui)) {
    let s = theme::unit(ui.ctx());
    let rect = Rect::from_center_size(ui.max_rect().center(), size * s);
    let mut child = ui.new_child(UiBuilder::new().max_rect(ui.max_rect()));
    controls::panel(&mut child, rect, key, add);
}

/// The Save that could not be written. While it can be tried again, nothing is lost while this
/// is up; a writer that panicked cannot be, and only giving up is offered (#865).
fn unsaved(ui: &mut Ui, why: &str, can_retry: bool) -> Option<Choice> {
    let mut choice = None;
    middle(ui, "unsaved", vec2(520.0, 300.0), |ui| {
        let (title, what_now) = if can_retry {
            (
                "Your World is not saved yet.",
                "Nothing is lost while the game is open. Free some room, or fix what is wrong, \
                 and try again.",
            )
        } else {
            (
                "Your World is not saved.",
                "Saving cannot be started again, so the newest changes are lost. What was saved \
                 before is still there.",
            )
        };
        label(ui, title, theme::DANGER);
        label(ui, why, theme::TEXT);
        label(ui, what_now, theme::QUIET);
        let s = theme::unit(ui.ctx());
        ui.add_space(theme::space::PAD * s);
        if can_retry {
            let retry = controls::button(ui, "Try again", Kind::Primary);
            if ui.memory(|m| m.focused().is_none()) {
                retry.request_focus();
            }
            if retry.clicked() {
                choice = Some(Choice::Retry);
            }
        }
        let discard = controls::button(ui, "Lose the changes that are not saved", Kind::Danger);
        if !can_retry && ui.memory(|m| m.focused().is_none()) {
            discard.request_focus();
        }
        if discard.clicked() {
            choice = Some(Choice::Discard);
        }
    });
    choice
}

/// The size of the panel in a World, as drawn for 1280×720.
pub const IN_WORLD: egui::Vec2 = vec2(300.0, 160.0);

/// The small panel that Esc opens in a World (#833 replaces it with the pause drawer), at the
/// top left of `ui`. The World does not stop.
pub fn in_world(ui: &mut Ui) -> Option<Choice> {
    let mut choice = None;
    let escape = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
    let rect = Rect::from_min_size(ui.max_rect().min, IN_WORLD * theme::unit(ui.ctx()));
    controls::panel(ui, rect, "in-world", |ui| {
        let resume = controls::button(ui, "Resume", Kind::Primary);
        let quit = controls::button(ui, "Save and quit", Kind::Plain);
        if ui.memory(|m| m.focused().is_none()) {
            resume.request_focus();
        }
        if resume.clicked() {
            choice = Some(Choice::Resume);
        }
        if quit.clicked() {
            choice = Some(Choice::SaveAndQuit);
        }
    });
    if escape {
        choice = Some(Choice::Resume);
    }
    choice
}

/// The loading screen's way back. Gives the choice when the button or Esc is pressed.
pub fn leave_loading(ui: &mut Ui) -> Option<Choice> {
    let s = theme::unit(ui.ctx());
    let window = ui.max_rect();
    let rect = Rect::from_min_size(
        window.left_bottom() + vec2(40.0, -82.0) * s,
        vec2(180.0, 42.0) * s,
    );
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect));
    let button = controls::button(&mut child, "Back to Home", Kind::Plain);
    if ui.memory(|m| m.focused().is_none()) {
        button.request_focus();
    }
    let escape = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
    (button.clicked() || escape).then_some(Choice::CancelLoading)
}

/// The part of a picture of width over height `picture` that fills a frame of `frame`, cut
/// evenly from both sides.
pub fn cover(picture: f32, frame: f32) -> Rect {
    let size = if picture > frame {
        vec2(frame / picture, 1.0)
    } else {
        vec2(1.0, picture / frame)
    };
    Rect::from_center_size(pos2(0.5, 0.5), size)
}

/// How long ago `then` was, as a player would say it.
pub fn ago(then: Option<SystemTime>, now: SystemTime) -> String {
    let Some(then) = then else {
        return "some time ago".into();
    };
    // A clock that was set back gives "just now".
    let seconds = now.duration_since(then).map_or(0, |d| d.as_secs());
    let some = |n: u64, what: &str| format!("{n} {what}{} ago", if n == 1 { "" } else { "s" });
    match seconds {
        0..60 => "just now".into(),
        60..3600 => some(seconds / 60, "minute"),
        3600..86_400 => some(seconds / 3600, "hour"),
        _ => some(seconds / 86_400, "day"),
    }
}
