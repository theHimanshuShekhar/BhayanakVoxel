//! A page that shows every shared control, to try them with the mouse and the keyboard:
//! `client menu-test`. It is not part of play, and what it changes is not kept.

use egui::{Id, Key, Order, Rect, Ui, vec2};

use super::controls::{self, Kind, ListRow, Toasts};
use super::motion;
use super::theme::{self, Face, space};

const QUALITY: [&str; 3] = ["Low", "Medium", "High"];
const WORLDS: [(&str, &str, &str); 3] = [
    ("Home hills", "Played today", "100 km"),
    ("Salt coast", "Played 3 days ago", "40 km"),
    ("The long valley", "Played last week", "320 km"),
];

/// What the page's controls hold.
pub struct TestPage {
    pub name: String,
    pub seed: String,
    pub hints: bool,
    pub distance: f32,
    pub quality: usize,
    /// Which of the three folding groups are open.
    pub open: [bool; 3],
    pub sound: f32,
    pub world: usize,
    /// The second screen, which shows how a screen arrives and leaves.
    pub second: bool,
    pub toasts: Toasts,
    /// What was chosen last, shown at the top so that a choice is seen.
    pub last: String,
}

impl Default for TestPage {
    fn default() -> Self {
        Self {
            name: String::new(),
            seed: "0xb4a7a9ac".to_string(),
            hints: true,
            distance: 8.0,
            quality: 1,
            open: [true, false, false],
            sound: 80.0,
            world: 0,
            second: false,
            toasts: Toasts::default(),
            last: "Nothing chosen yet".to_string(),
        }
    }
}

impl TestPage {
    /// Draws the page over the whole window.
    pub fn show(&mut self, ctx: &egui::Context) {
        let window = ctx.content_rect();
        egui::Area::new(Id::unique("menu-test-page"))
            .order(Order::Background)
            .fixed_pos(window.min)
            .fade_in(false)
            .show(ctx, |ui| {
                ui.set_min_size(window.size());
                // The picture behind stays in sight, dimmed.
                ui.painter()
                    .rect_filled(window, 0.0, theme::INK.gamma_multiply(0.55));
                if self.second && ui.input(|i| i.key_pressed(Key::Escape)) {
                    self.second = false;
                }
                let first = !self.second;
                controls::screen(ui, "first", first, |ui| self.first_screen(ui, window));
                controls::screen(ui, "second", self.second, |ui| {
                    self.second_screen(ui, window);
                });
                if self.toasts.show(ui) {
                    self.last = "Undo".to_string();
                }
            });
    }

    fn first_screen(&mut self, ui: &mut Ui, window: Rect) {
        let s = theme::unit(ui.ctx());
        let margin = 24.0 * s;
        let gap = 16.0 * s;
        let inside = window.shrink(margin);
        let width = (inside.width() - 2.0 * gap) / 3.0;
        let column = |place: f32| {
            Rect::from_min_size(
                inside.min + vec2(place * (width + gap), 0.0),
                vec2(width, inside.height()),
            )
        };
        controls::panel(ui, column(0.0), "controls", |ui| self.controls_column(ui));
        controls::panel(ui, column(1.0), "groups", |ui| self.groups_column(ui));
        controls::panel(ui, column(2.0), "list", |ui| self.list_column(ui));
    }

    fn controls_column(&mut self, ui: &mut Ui) {
        let s = theme::unit(ui.ctx());
        controls::heading(ui, "Menu test", "Controls");
        words(ui, &self.last);
        ui.horizontal_wrapped(|ui| {
            let play = controls::button(ui, "Play", Kind::Primary);
            if self.is_front() {
                controls::keep_focus(ui, &play);
            }
            let settings = controls::button(ui, "Settings", Kind::Plain);
            let delete = controls::button(ui, "Delete", Kind::Danger);
            for (response, name) in [(play, "Play"), (settings, "Settings"), (delete, "Delete")] {
                if response.clicked() {
                    self.last = name.to_string();
                }
            }
        });
        controls::field(ui, &mut self.name, "World name");
        controls::number_field(ui, &mut self.seed, "Seed");
        ui.spacing_mut().item_spacing.y = 2.0 * s;
        let mut still = motion::reduce_motion(ui.ctx());
        if controls::row(ui, "Reduce motion", "For this run only", |ui| {
            controls::switch(ui, &mut still, "Reduce motion")
        })
        .changed()
        {
            motion::set_reduce_motion(ui.ctx(), still);
        }
        controls::row(ui, "Hints", "A switch", |ui| {
            controls::switch(ui, &mut self.hints, "Hints")
        });
        controls::row(ui, "Distance", "A slider", |ui| {
            controls::slider(ui, &mut self.distance, 1.0..=32.0, 1.0, "Distance", |v| {
                format!("{v:.0} km")
            })
        });
        controls::row(ui, "Quality", "A choice", |ui| {
            controls::choice(ui, &mut self.quality, &QUALITY, "Quality")
        });
    }

    fn groups_column(&mut self, ui: &mut Ui) {
        title(ui, "Folding groups", 19.0);
        controls::scroll(ui, |ui| {
            let [graphics, sound, licences] = &mut self.open;
            let (hints, volume) = (&mut self.hints, &mut self.sound);
            controls::group(ui, "Graphics", 2, graphics, |ui| {
                controls::row(ui, "Hints", "The same switch", |ui| {
                    controls::switch(ui, hints, "Hints again")
                });
                controls::row(ui, "More", "A small button", |ui| {
                    controls::small_button(ui, "Reset", Kind::Plain)
                });
            });
            controls::group(ui, "Sound", 1, sound, |ui| {
                controls::row(ui, "Volume", "A slider", |ui| {
                    controls::slider(ui, volume, 0.0..=100.0, 5.0, "Volume", |v| {
                        format!("{v:.0}%")
                    })
                });
            });
            let count = theme::LICENCES.len();
            controls::group(ui, "Font licences", count, licences, |ui| {
                let s = theme::unit(ui.ctx());
                for (name, text) in theme::LICENCES {
                    title(ui, name, 13.0);
                    ui.add(egui::Label::new(
                        egui::RichText::new(text)
                            .font(Face::Body.font(11.0 * s))
                            .color(theme::QUIET),
                    ));
                }
            });
        });
    }

    fn list_column(&mut self, ui: &mut Ui) {
        title(ui, "List rows", 19.0);
        for (place, (name, detail, number)) in WORLDS.into_iter().enumerate() {
            let row = ListRow {
                title: name,
                detail,
                number,
                picture: None,
                selected: place == self.world,
                place,
            };
            if controls::list_row(ui, place, &row).clicked() {
                self.world = place;
                self.last = name.to_string();
            }
        }
        if controls::button(ui, "Show a toast", Kind::Plain).clicked() {
            self.toasts.push("World deleted", Some("Undo"));
        }
        if controls::button(ui, "Next screen", Kind::Plain).clicked() {
            self.second = true;
        }
    }

    fn second_screen(&mut self, ui: &mut Ui, window: Rect) {
        let s = theme::unit(ui.ctx());
        let rect = Rect::from_center_size(window.center(), vec2(520.0, 240.0) * s);
        controls::panel(ui, rect, "second-panel", |ui| {
            controls::heading(ui, "Screens", "Another screen");
            words(ui, "Esc or Back returns to the controls.");
            ui.add_space(space::GAP * s);
            let back = controls::button(ui, "Back", Kind::Primary);
            if self.second {
                controls::keep_focus(ui, &back);
            }
            if back.clicked() {
                self.second = false;
            }
        });
    }

    fn is_front(&self) -> bool {
        !self.second
    }
}

fn title(ui: &mut Ui, text: &str, size: f32) {
    let s = theme::unit(ui.ctx());
    ui.label(
        egui::RichText::new(text)
            .font(Face::Heading.font(size * s))
            .color(theme::TEXT),
    );
}

fn words(ui: &mut Ui, text: &str) {
    let s = theme::unit(ui.ctx());
    ui.label(
        egui::RichText::new(text)
            .font(Face::Body.font(14.0 * s))
            .color(theme::QUIET),
    );
}
