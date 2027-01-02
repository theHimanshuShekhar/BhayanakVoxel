//! The menus' controls, driven with made-up mouse and keyboard events.

use egui::epaint::ClippedShape;
use egui::{
    Color32, Event, FullOutput, Key, Modifiers, PointerButton, Pos2, Rect, Shape, Ui, pos2, vec2,
};

use super::controls::{self, Kind, ListRow, Toasts};
use super::home::{self, Choice, Home, Page, View};
use super::test_page::TestPage;
use super::{motion, theme};

const FAMILIES: [theme::Face; 6] = [
    theme::Face::Title,
    theme::Face::Heading,
    theme::Face::Body,
    theme::Face::Strong,
    theme::Face::Bold,
    theme::Face::Number,
];

/// An egui context with the menus' fonts, in a window, on a clock of the test's own.
struct Rig {
    ctx: egui::Context,
    size: egui::Vec2,
    time: f64,
}

impl Rig {
    fn new() -> Self {
        Self::sized(1280.0, 720.0)
    }

    fn sized(width: f32, height: f32) -> Self {
        let ctx = egui::Context::default();
        theme::install_fonts(&ctx);
        Self {
            ctx,
            size: vec2(width, height),
            time: 0.0,
        }
    }

    fn input(&mut self, events: Vec<Event>) -> egui::RawInput {
        self.time += 1.0 / 60.0;
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.time),
            focused: true,
            events,
            ..Default::default()
        }
    }

    /// One frame of `ui` with `events`.
    fn pass(&mut self, events: Vec<Event>, mut ui: impl FnMut(&mut Ui)) -> FullOutput {
        let input = self.input(events);
        let mut output = self.ctx.run_ui(input, |root| ui(root));
        output.textures_delta.clear();
        output
    }

    /// One frame of the test page.
    fn page(&mut self, events: Vec<Event>, page: &mut TestPage) -> FullOutput {
        let input = self.input(events);
        let mut output = self.ctx.run_pass(input, |ctx| page.show(ctx));
        output.textures_delta.clear();
        output
    }

    /// A press and a release at `at`.
    fn click(&mut self, at: Pos2, mut ui: impl FnMut(&mut Ui)) {
        self.pass(vec![Event::PointerMoved(at), button(at, true)], &mut ui);
        self.pass(vec![button(at, false)], &mut ui);
        self.pass(vec![], &mut ui);
    }

    /// `key` pressed, and a frame after it.
    fn key(&mut self, key: Key, mut ui: impl FnMut(&mut Ui)) {
        self.pass(vec![press(key)], &mut ui);
        self.pass(vec![], &mut ui);
    }
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

fn press(key: Key) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

fn shapes(shape: &Shape, found: &mut impl FnMut(&Shape)) {
    match shape {
        Shape::Vec(list) => list.iter().for_each(|s| shapes(s, found)),
        other => found(other),
    }
}

/// Whether something has an outline of `color`: how a control with the focus is marked.
fn outlined(output: &FullOutput, color: Color32) -> bool {
    let mut seen = false;
    for clipped in &output.shapes {
        shapes(&clipped.shape, &mut |shape| {
            if let Shape::Rect(rect) = shape {
                seen |= rect.stroke.color == color && rect.stroke.width > 0.0;
            }
        });
    }
    seen
}

/// Where everything drawn is, to see whether anything moved.
fn places(output: &FullOutput) -> Vec<Rect> {
    output
        .shapes
        .iter()
        .map(
            |ClippedShape {
                 shape, clip_rect, ..
             }| shape.visual_bounding_rect().intersect(*clip_rect),
        )
        .filter(|rect| rect.is_positive())
        .collect()
}

#[test]
fn the_menu_fonts_are_in_families_of_their_own_with_eguis_behind_them() {
    let ctx = egui::Context::default();
    let plain = egui::FontDefinitions::default();
    let style = ctx.global_style();
    let mut rig = Rig {
        ctx: ctx.clone(),
        size: vec2(1280.0, 720.0),
        time: 0.0,
    };
    theme::install_fonts(&ctx);
    rig.pass(vec![], |_| {});
    let fonts = ctx.fonts(|f| f.definitions().clone());
    // The F1 panel draws with these two and the style: none of it changed.
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        assert_eq!(fonts.families[&family], plain.families[&family]);
    }
    assert_eq!(*ctx.global_style(), *style);
    for face in FAMILIES {
        let id = face.font(16.0);
        let family = &fonts.families[&id.family];
        assert!(
            !plain.font_data.contains_key(&family[0]),
            "{face:?}: its own font first"
        );
        // Behind it, egui's own for the letters it does not have.
        let fallback = match face {
            theme::Face::Number => egui::FontFamily::Monospace,
            _ => egui::FontFamily::Proportional,
        };
        assert_eq!(family[1..], plain.families[&fallback], "{face:?}");
        assert!(ctx.fonts_mut(|f| f.has_glyphs(&id, "Aaé0123")), "{face:?}");
    }
    assert!(
        theme::LICENCES
            .iter()
            .all(|(_, text)| text.contains("SIL OPEN FONT LICENSE"))
    );
}

#[test]
fn the_menu_fonts_are_still_there_after_a_device_replacement() {
    let mut rig = Rig::new();
    rig.pass(vec![], |_| {});
    let families = |ctx: &egui::Context| ctx.fonts(|f| f.definitions().families.clone());
    let before = families(&rig.ctx);
    for generation in 1..=2 {
        render::resend_egui_textures(&rig.ctx, generation);
        let output = rig.pass(vec![], |ui| {
            ui.label(egui::RichText::new("Title").font(theme::Face::Title.font(30.0)));
        });
        assert_eq!(families(&rig.ctx), before);
        assert!(!output.shapes.is_empty());
    }
}

#[test]
fn a_button_works_with_the_mouse_and_the_keyboard_and_shows_the_focus() {
    let mut rig = Rig::new();
    let (mut first, mut second, mut rect) = (0, 0, Rect::NOTHING);
    let mut ui = |ui: &mut Ui| {
        let a = controls::button(ui, "First", Kind::Primary);
        let b = controls::small_button(ui, "Second", Kind::Danger);
        controls::keep_focus(ui, &a);
        rect = a.rect;
        first += i32::from(a.clicked());
        second += i32::from(b.clicked());
    };
    let output = rig.pass(vec![], &mut ui);
    assert!(
        !outlined(&output, theme::FOCUS),
        "nothing has the focus yet"
    );
    let centre = Rect::from_min_size(pos2(8.0, 8.0), vec2(20.0, 42.0)).center();
    rig.click(centre, &mut ui);
    // An arrow gives the first control the focus, and the arrows then move it.
    rig.key(Key::Escape, &mut ui);
    rig.key(Key::ArrowDown, &mut ui);
    let output = rig.pass(vec![], &mut ui);
    assert!(outlined(&output, theme::FOCUS));
    rig.key(Key::Enter, &mut ui);
    rig.key(Key::ArrowDown, &mut ui);
    rig.key(Key::Enter, &mut ui);
    rig.key(Key::Space, &mut ui);
    assert!(rect.contains(centre));
    assert_eq!((first, second), (2, 2));
}

#[test]
fn a_field_takes_typing_and_up_and_down_leave_it() {
    for number in [false, true] {
        let mut rig = Rig::new();
        let mut text = String::new();
        let (mut rect, mut on_button) = (Rect::NOTHING, false);
        let mut ui = |ui: &mut Ui| {
            let field = if number {
                controls::number_field(ui, &mut text, "Seed")
            } else {
                controls::field(ui, &mut text, "Name")
            };
            let under = controls::button(ui, "Under", Kind::Plain);
            rect = field.rect;
            on_button = under.has_focus();
        };
        rig.pass(vec![], &mut ui);
        // The mouse.
        rig.click(pos2(100.0, 30.0), &mut ui);
        rig.pass(vec![Event::Text("ab".into())], &mut ui);
        // The keyboard: away with Esc, back with Tab.
        rig.key(Key::Escape, &mut ui);
        rig.key(Key::Tab, &mut ui);
        let output = rig.pass(vec![press(Key::End), Event::Text("c".into())], &mut ui);
        assert!(
            outlined(&output, theme::ACCENT),
            "the field with the focus is marked"
        );
        rig.key(Key::ArrowDown, &mut ui);
        assert!(rect.contains(pos2(100.0, 30.0)));
        assert!(on_button, "down leaves the field");
        assert_eq!(text, "abc");
    }
}

#[test]
fn a_switch_works_with_the_mouse_and_the_keyboard() {
    let mut rig = Rig::new();
    let mut on = false;
    let mut centre = Pos2::ZERO;
    rig.pass(vec![], |ui| {
        centre = controls::switch(ui, &mut on, "x").rect.center()
    });
    rig.click(centre, |ui| {
        controls::switch(ui, &mut on, "x");
    });
    assert!(on, "a click");
    let mut ui = |ui: &mut Ui| {
        controls::switch(ui, &mut on, "x");
    };
    rig.key(Key::Escape, &mut ui);
    rig.key(Key::Tab, &mut ui);
    assert!(outlined(&rig.pass(vec![], &mut ui), theme::FOCUS));
    rig.key(Key::Enter, &mut ui);
    assert!(!on, "Enter");
}

#[test]
fn a_slider_works_with_the_mouse_and_the_keyboard() {
    let mut rig = Rig::new();
    let mut value = 5.0;
    let mut rect = Rect::NOTHING;
    fn draw(ui: &mut Ui, value: &mut f32) -> Rect {
        controls::slider(ui, value, 0.0..=10.0, 1.0, "x", |v| format!("{v:.0}")).rect
    }
    rig.pass(vec![], |ui| rect = draw(ui, &mut value));
    // A click past the track's end is the most.
    let end = pos2(rect.left() + 160.0, rect.center().y);
    rig.click(end, |ui| {
        draw(ui, &mut value);
    });
    assert_eq!(value, 10.0);
    let mut ui = |ui: &mut Ui| {
        draw(ui, &mut value);
    };
    rig.key(Key::ArrowLeft, &mut ui);
    rig.key(Key::ArrowLeft, &mut ui);
    assert!(outlined(&rig.pass(vec![], &mut ui), theme::FOCUS));
    assert_eq!(value, 8.0, "the arrows step it");
    rig.key(Key::ArrowRight, |ui| {
        draw(ui, &mut value);
    });
    assert_eq!(value, 9.0);
    // By the keyboard alone, from nothing.
    let mut ui = |ui: &mut Ui| {
        draw(ui, &mut value);
    };
    rig.key(Key::Escape, &mut ui);
    rig.key(Key::Tab, &mut ui);
    rig.key(Key::ArrowLeft, &mut ui);
    assert_eq!(value, 8.0);
}

#[test]
fn a_choice_row_works_with_the_mouse_and_the_keyboard() {
    let mut rig = Rig::new();
    let mut chosen = 0;
    let mut rect = Rect::NOTHING;
    fn draw(ui: &mut Ui, chosen: &mut usize) -> Rect {
        controls::choice(ui, chosen, &["Low", "Medium", "High"], "x").rect
    }
    rig.pass(vec![], |ui| rect = draw(ui, &mut chosen));
    rig.click(pos2(rect.right() - 8.0, rect.center().y), |ui| {
        draw(ui, &mut chosen);
    });
    assert_eq!(chosen, 2);
    let mut seen = Vec::new();
    for key in [
        Key::ArrowLeft,
        Key::ArrowLeft,
        Key::ArrowLeft,
        Key::ArrowRight,
        Key::Enter,
        Key::Enter,
    ] {
        rig.key(key, |ui| {
            draw(ui, &mut chosen);
        });
        seen.push(chosen);
    }
    assert_eq!(
        seen,
        [1, 0, 0, 1, 2, 0],
        "the arrows stop at the ends; Enter goes round"
    );
    assert!(outlined(
        &rig.pass(vec![], |ui| {
            draw(ui, &mut chosen);
        }),
        theme::FOCUS
    ));
}

#[test]
fn a_folding_group_works_with_the_mouse_and_the_keyboard() {
    let mut rig = Rig::new();
    let mut open = false;
    let (mut head, mut inside) = (Rect::NOTHING, false);
    let mut ui = |ui: &mut Ui| {
        inside = false;
        head = controls::group(ui, "Group", 1, &mut open, |ui| {
            ui.label("within");
            inside = true;
        })
        .rect;
    };
    rig.pass(vec![], &mut ui);
    rig.click(pos2(50.0, 30.0), &mut ui);
    for _ in 0..60 {
        rig.pass(vec![], &mut ui);
    }
    rig.key(Key::Escape, &mut ui);
    rig.key(Key::Tab, &mut ui);
    assert!(outlined(&rig.pass(vec![], &mut ui), theme::FOCUS));
    assert!(head.contains(pos2(50.0, 30.0)));
    assert!(open && inside, "a click opened it");
    rig.key(Key::Enter, |ui| {
        controls::group(ui, "Group", 1, &mut open, |_| {});
    });
    assert!(!open, "Enter shut it");
}

/// A group keeps its state under its heading's id, so shutting the group above must not change it.
#[test]
fn a_folding_group_keeps_its_id_when_the_group_above_it_shuts() {
    let mut rig = Rig::new();
    let mut open = [true, false];
    let below = |rig: &mut Rig, open: &mut [bool; 2]| {
        let mut id = None;
        rig.pass(vec![], |ui| {
            let [above, under] = open;
            controls::group(ui, "Above", 1, above, |ui| {
                ui.label("within");
            });
            id = Some(controls::group(ui, "Below", 0, under, |_| {}).id);
        });
        id
    };
    let before = below(&mut rig, &mut open);
    open[0] = false;
    for _ in 0..60 {
        below(&mut rig, &mut open);
    }
    assert_eq!(below(&mut rig, &mut open), before);
}

#[test]
fn a_list_row_works_with_the_mouse_and_the_keyboard() {
    let mut rig = Rig::new();
    let mut chosen = 0;
    let mut ui = |ui: &mut Ui| {
        let row = ListRow {
            title: "Home hills",
            detail: "Played today",
            number: "100 km",
            picture: None,
            selected: false,
            place: 0,
        };
        chosen += i32::from(controls::list_row(ui, 0, &row).clicked());
    };
    // The row has arrived, so its ring is not faded.
    for _ in 0..60 {
        rig.pass(vec![], &mut ui);
    }
    rig.click(pos2(200.0, 40.0), &mut ui);
    rig.key(Key::Escape, &mut ui);
    rig.key(Key::Tab, &mut ui);
    assert!(outlined(&rig.pass(vec![], &mut ui), theme::FOCUS));
    rig.key(Key::Enter, &mut ui);
    assert_eq!(chosen, 2);
}

#[test]
fn a_toast_offers_its_action_once_and_leaves_by_itself() {
    let mut rig = Rig::new();
    let mut toasts = Toasts::default();
    let mut chosen = 0;
    for by_mouse in [true, false] {
        toasts.push("World deleted", Some("Undo"));
        let mut ui = |ui: &mut Ui| chosen += i32::from(toasts.show(ui));
        for _ in 0..60 {
            rig.pass(vec![], &mut ui);
        }
        if by_mouse {
            // The button is at the toast's right end.
            let output = rig.pass(vec![], &mut ui);
            let toast = places(&output)
                .into_iter()
                .fold(Rect::NOTHING, |all, r| all.union(r));
            let at = pos2(640.0 + 70.0, 720.0 - 50.0);
            assert!(toast.contains(at), "{toast:?}");
            rig.click(at, &mut ui);
        } else {
            rig.key(Key::Tab, &mut ui);
            rig.key(Key::Enter, &mut ui);
        }
        for _ in 0..60 {
            rig.pass(vec![], &mut ui);
        }
        assert!(!toasts.is_up(), "gone once chosen");
    }
    assert_eq!(chosen, 2);
    toasts.push("World saved", None);
    let seconds = motion::TOAST_STAYS + 1.0;
    for _ in 0..(seconds * 60.0) as u32 {
        rig.pass(vec![], |ui| {
            toasts.show(ui);
        });
    }
    assert!(!toasts.is_up(), "gone after its time");
}

/// Draws `ui` until it rests, gives it `events` (the change), and says whether anything drawn
/// moved after the first frame that shows the change.
fn moves_after(reduce: bool, events: Vec<Vec<Event>>, mut ui: impl FnMut(&mut Ui, usize)) -> bool {
    let mut rig = Rig::new();
    motion::set_reduce_motion(&rig.ctx, reduce);
    for _ in 0..90 {
        rig.pass(vec![], |root| ui(root, 0));
    }
    let mut first = Vec::new();
    for (step, events) in events.into_iter().enumerate() {
        first = places(&rig.pass(events, |root| ui(root, step + 1)));
    }
    let step = usize::MAX;
    (0..90).any(|_| places(&rig.pass(vec![], |root| ui(root, step))) != first)
}

#[test]
fn with_reduce_motion_no_control_moves() {
    let at = |x: f32, y: f32| pos2(x, y);
    let hover = |p: Pos2| vec![vec![Event::PointerMoved(p)]];
    let click = |p: Pos2| {
        vec![
            vec![Event::PointerMoved(p), button(p, true)],
            vec![button(p, false)],
        ]
    };
    // Each control, with a change that sets it moving when motion is on.
    type Case = (
        &'static str,
        Vec<Vec<Event>>,
        Box<dyn FnMut(&mut Ui, usize)>,
    );
    let cases = || -> Vec<Case> {
        let mut on = false;
        let mut value = 0.0;
        let mut chosen = 0;
        let mut open = false;
        let mut toasts = Toasts::default();
        vec![
            (
                "button",
                hover(at(30.0, 30.0)),
                Box::new(|ui: &mut Ui, _| {
                    controls::button(ui, "Button", Kind::Primary);
                }),
            ),
            (
                "switch",
                click(at(20.0, 20.0)),
                Box::new(move |ui: &mut Ui, _| {
                    controls::switch(ui, &mut on, "x");
                }),
            ),
            (
                "slider",
                click(at(120.0, 20.0)),
                Box::new(move |ui: &mut Ui, _| {
                    controls::slider(ui, &mut value, 0.0..=10.0, 1.0, "x", |_| String::new());
                }),
            ),
            (
                "choice row",
                click(at(150.0, 22.0)),
                Box::new(move |ui: &mut Ui, _| {
                    controls::choice(ui, &mut chosen, &["Low", "Medium", "High"], "x");
                }),
            ),
            (
                "folding group",
                click(at(50.0, 30.0)),
                Box::new(move |ui: &mut Ui, _| {
                    controls::group(ui, "Group", 1, &mut open, |ui| {
                        controls::button(ui, "Within", Kind::Plain);
                    });
                    controls::button(ui, "Under", Kind::Plain);
                }),
            ),
            (
                "list row",
                vec![vec![]],
                Box::new(|ui: &mut Ui, step| {
                    // The row arrives as the change.
                    if step > 0 {
                        let row = ListRow {
                            title: "Home hills",
                            detail: "Played today",
                            number: "100 km",
                            picture: None,
                            selected: false,
                            place: 2,
                        };
                        controls::list_row(ui, 0, &row);
                    }
                }),
            ),
            (
                "toast",
                vec![vec![]],
                Box::new(move |ui: &mut Ui, step| {
                    if step == 1 {
                        toasts.push("World deleted", Some("Undo"));
                    }
                    toasts.show(ui);
                }),
            ),
            (
                "screen",
                vec![vec![]],
                Box::new(|ui: &mut Ui, step| {
                    controls::screen(ui, "s", step > 0, |ui| {
                        controls::button(ui, "On it", Kind::Plain);
                    });
                }),
            ),
        ]
    };
    for (name, events, ui) in cases() {
        assert!(
            !moves_after(true, events, ui),
            "{name} moved with Reduce motion on"
        );
    }
    for (name, events, ui) in cases() {
        assert!(
            moves_after(false, events, ui),
            "{name} should move with it off, or the check is blind"
        );
    }
}

#[test]
fn the_test_page_shows_every_control_and_the_keyboard_reaches_them() {
    let mut rig = Rig::new();
    let mut page = TestPage::default();
    for _ in 0..90 {
        rig.page(vec![], &mut page);
    }
    let mut reached = std::collections::HashSet::new();
    for _ in 0..40 {
        rig.page(vec![press(Key::Tab)], &mut page);
        rig.page(vec![], &mut page);
        reached.extend(rig.ctx.memory(|m| m.focused()));
    }
    // Three buttons, two fields, two switches, a slider, a choice row, three groups, what is in
    // the open one (a switch and a button), three list rows and two buttons under them.
    assert!(reached.len() >= 19, "{}", reached.len());
}

#[test]
fn escape_goes_back_from_the_test_pages_second_screen() {
    let mut rig = Rig::new();
    let mut page = TestPage {
        second: true,
        ..TestPage::default()
    };
    rig.page(vec![], &mut page);
    rig.page(vec![press(Key::Escape)], &mut page);
    assert!(!page.second);
}

#[test]
fn the_test_page_stays_inside_windows_from_16_10_to_21_9() {
    for (width, height) in [
        (1280.0, 720.0),
        (1280.0, 800.0),
        (3440.0, 1440.0),
        (960.0, 600.0),
    ] {
        let mut rig = Rig::sized(width, height);
        let mut page = TestPage::default();
        for _ in 0..90 {
            rig.page(vec![], &mut page);
        }
        let output = rig.page(vec![], &mut page);
        let window = Rect::from_min_size(Pos2::ZERO, vec2(width, height));
        for clipped in &output.shapes {
            shapes(&clipped.shape, &mut |shape| {
                // An empty field draws a text with nothing in it, which is nowhere.
                if let Shape::Text(text) = shape
                    && !text.galley.job.text.is_empty()
                {
                    let rect = text.visual_bounding_rect();
                    assert!(
                        window.expand(1.0).contains_rect(rect),
                        "{:?} at {rect:?} in {width}x{height}",
                        text.galley.job.text
                    );
                }
            });
        }
    }
}

#[test]
fn a_measure_reports_the_frames_with_no_menu_and_then_with_the_full_one() {
    let mut test = super::MenuTest::parse(["--frames", "3"].map(String::from).into_iter()).unwrap();
    assert_eq!(test.page.open, [true; 3], "a full menu has its groups open");
    let measure = test.measure.as_mut().unwrap();
    let frame = super::measure::Frame {
        egui: 0.5,
        ..Default::default()
    };
    let mut report = None;
    let mut with_page = 0;
    for _ in 0..10_000 {
        with_page += u32::from(measure.shows_page());
        report = measure.record(frame);
        if report.is_some() {
            break;
        }
    }
    let report = report.unwrap();
    assert!(report.contains("no menu, 3 frames"), "{report}");
    assert!(report.contains("full menu, 3 frames"), "{report}");
    assert!(report.contains("not measured"), "no GPU timers: {report}");
    assert!(with_page > 0);
    assert!(super::MenuTest::parse(["--frames", "x"].map(String::from).into_iter()).is_err());
    assert!(super::MenuTest::parse(["more"].map(String::from).into_iter()).is_err());
    assert!(
        super::MenuTest::parse(std::iter::empty())
            .unwrap()
            .measure
            .is_none()
    );
}

fn home_view<'a>(unsaved: Option<&'a str>) -> View<'a> {
    View {
        now: std::time::SystemTime::UNIX_EPOCH,
        reduce_motion: false,
        picture: None,
        fresh_seed: 7,
        unsaved,
    }
}

/// One frame of Home with `events`, and what was chosen.
fn home_frame(
    rig: &mut Rig,
    home: &mut Home,
    unsaved: Option<&str>,
    events: Vec<Event>,
) -> Option<Choice> {
    let mut choice = None;
    rig.pass(events, |ui| {
        choice = home.show(ui, &home_view(unsaved)).or(choice.take());
    });
    choice
}

/// `keys` pressed one after another on Home, and what was chosen.
fn home_keys(rig: &mut Rig, home: &mut Home, keys: &[Key]) -> Option<Choice> {
    let mut choice = None;
    for &key in keys {
        choice = home_frame(rig, home, None, vec![press(key)]).or(choice);
        choice = home_frame(rig, home, None, vec![]).or(choice);
    }
    choice
}

/// Home on its rail, drawn twice so that it has its focus.
fn home_up(worlds: Vec<save::SaveSummary>) -> (Rig, Home) {
    let (mut rig, mut home) = (Rig::new(), Home::default());
    home.worlds = worlds;
    home.turn_to(Page::Rail);
    home_frame(&mut rig, &mut home, None, vec![]);
    home_frame(&mut rig, &mut home, None, vec![]);
    (rig, home)
}

fn a_world() -> save::SaveSummary {
    save::SaveSummary {
        dir: "/nowhere".into(),
        id: "one".into(),
        name: "One".into(),
        seed: 1,
        radius: 1000,
        played: None,
        problem: None,
    }
}

#[test]
fn the_keys_reach_every_line_of_home_and_come_back() {
    // With no World there is no Continue: the first line is Worlds.
    let (mut rig, mut home) = home_up(Vec::new());
    assert_eq!(home_keys(&mut rig, &mut home, &[Key::Enter]), None);
    assert_eq!(home.page, Page::Worlds);
    home_keys(&mut rig, &mut home, &[Key::Escape]);
    assert_eq!(home.page, Page::Rail);
    home_keys(&mut rig, &mut home, &[Key::ArrowDown, Key::Enter]);
    assert_eq!(home.page, Page::NewWorld);
    home_keys(&mut rig, &mut home, &[Key::Escape]);
    home_keys(
        &mut rig,
        &mut home,
        &[Key::ArrowDown, Key::ArrowDown, Key::Enter],
    );
    assert_eq!(home.page, Page::Settings);
    home_keys(&mut rig, &mut home, &[Key::Escape]);
    let down = [Key::ArrowDown; 3];
    home_keys(&mut rig, &mut home, &down);
    assert_eq!(
        home_keys(&mut rig, &mut home, &[Key::Enter]),
        Some(Choice::Quit)
    );

    let (mut rig, mut home) = home_up(vec![a_world()]);
    assert_eq!(
        home_keys(&mut rig, &mut home, &[Key::Enter]),
        Some(Choice::Open(Box::new(a_world())))
    );
}

#[test]
fn a_new_world_is_filled_in_and_three_key_presses_make_it() {
    let (mut rig, mut home) = home_up(Vec::new());
    let keys = [Key::ArrowDown, Key::Enter, Key::Enter];
    let Some(Choice::Create { name, seed, .. }) = home_keys(&mut rig, &mut home, &keys) else {
        panic!("no World was asked for");
    };
    assert!(!name.is_empty());
    assert_eq!(seed, "7", "the fresh seed");
}

#[test]
fn a_click_chooses_a_line_of_home() {
    let (mut rig, mut home) = home_up(Vec::new());
    // The first line of the rail, as drawn for 1280×720.
    let at = pos2(200.0, 200.0);
    home_frame(&mut rig, &mut home, None, vec![Event::PointerMoved(at)]);
    home_frame(
        &mut rig,
        &mut home,
        None,
        vec![Event::PointerMoved(at), button(at, true)],
    );
    home_frame(&mut rig, &mut home, None, vec![button(at, false)]);
    assert_eq!(home.page, Page::Worlds);
}

#[test]
fn a_save_that_was_not_written_takes_over_home_and_is_not_given_up_by_accident() {
    let (mut rig, mut home) = home_up(vec![a_world()]);
    home_frame(&mut rig, &mut home, Some("no space left"), vec![]);
    home_frame(&mut rig, &mut home, Some("no space left"), vec![]);
    let chosen = home_frame(
        &mut rig,
        &mut home,
        Some("no space left"),
        vec![press(Key::Enter)],
    );
    assert_eq!(chosen, Some(Choice::Retry));
}

#[test]
fn the_panel_in_a_world_is_worked_with_the_keys() {
    let mut rig = Rig::new();
    let chosen = |rig: &mut Rig, events: Vec<Event>| {
        let mut choice = None;
        rig.pass(events, |ui| {
            choice = home::in_world(ui).or(choice.take());
        });
        choice
    };
    chosen(&mut rig, vec![]);
    chosen(&mut rig, vec![]);
    assert_eq!(
        chosen(&mut rig, vec![press(Key::Enter)]),
        Some(Choice::Resume)
    );
    assert_eq!(
        chosen(&mut rig, vec![press(Key::Escape)]),
        Some(Choice::Resume)
    );
    chosen(&mut rig, vec![]);
    chosen(&mut rig, vec![press(Key::ArrowDown)]);
    chosen(&mut rig, vec![]);
    assert_eq!(
        chosen(&mut rig, vec![press(Key::Enter)]),
        Some(Choice::SaveAndQuit)
    );
}

/// The texts drawn, each with where it is and its colour.
fn words_drawn(output: &FullOutput) -> Vec<(String, Rect, Color32)> {
    let mut found = Vec::new();
    for clipped in &output.shapes {
        shapes(&clipped.shape, &mut |shape| {
            if let Shape::Text(text) = shape {
                let color = text.galley.job.sections.first().map(|s| s.format.color);
                found.push((
                    text.galley.job.text.clone(),
                    shape.visual_bounding_rect(),
                    color.unwrap_or_default(),
                ));
            }
        });
    }
    found
}

/// The meshes drawn that are not the ground of a text.
fn meshes(output: &FullOutput) -> Vec<std::sync::Arc<egui::Mesh>> {
    let mut found = Vec::new();
    for clipped in &output.shapes {
        shapes(&clipped.shape, &mut |shape| {
            if let Shape::Mesh(mesh) = shape {
                found.push(mesh.clone());
            }
        });
    }
    found
}

#[test]
fn the_focus_ring_of_the_first_group_in_a_scrolling_column_is_whole() {
    for (width, height) in [(1280.0, 720.0), (1920.0, 1080.0)] {
        let mut rig = Rig::sized(width, height);
        let mut open = false;
        let mut ui = |ui: &mut Ui| {
            let column = Rect::from_min_size(pos2(100.0, 100.0), vec2(400.0, 500.0));
            controls::panel(ui, column, "column", |ui| {
                controls::scroll(ui, |ui| {
                    controls::group(ui, "First", 1, &mut open, |_| {});
                });
            });
        };
        rig.pass(vec![], &mut ui);
        rig.key(Key::Tab, &mut ui);
        let output = rig.pass(vec![], &mut ui);
        let mut rings = 0;
        for clipped in &output.shapes {
            shapes(&clipped.shape, &mut |shape| {
                if let Shape::Rect(ring) = shape
                    && ring.stroke.color == theme::FOCUS
                {
                    rings += 1;
                    let whole = ring.rect.expand(ring.stroke.width);
                    assert!(
                        clipped.clip_rect.contains_rect(whole),
                        "{whole:?} is cut by {:?}",
                        clipped.clip_rect
                    );
                }
            });
        }
        assert_eq!(rings, 1);
    }
}

#[test]
fn a_folding_group_heading_shows_its_count_on_the_right_open_or_shut() {
    for mut open in [false, true] {
        let mut rig = Rig::new();
        let mut head = Rect::NOTHING;
        let output = rig.pass(vec![], |ui| {
            head = controls::group(ui, "Group", 7, &mut open, |_| {}).rect;
        });
        let words = words_drawn(&output);
        let (_, count, _) = words
            .iter()
            .find(|(text, ..)| text == "7")
            .expect("the count is drawn");
        assert!(head.contains_rect(*count), "{count:?} in {head:?}");
        assert!(
            head.right() - count.right() < 16.0,
            "at the right end: {count:?} in {head:?}"
        );
    }
}

#[test]
fn a_page_of_home_has_small_amber_capitals_over_its_title() {
    for (page, over, title) in [
        (Page::Worlds, "YOUR PLACES", "Worlds"),
        (Page::NewWorld, "A FRESH START", "New World"),
        (Page::Settings, "SETTINGS", "Settings"),
    ] {
        let (mut rig, mut home) = (Rig::new(), Home::default());
        home.turn_to(page);
        let output = rig.pass(vec![], |ui| {
            home.show(ui, &home_view(None));
        });
        let words = words_drawn(&output);
        let find = |wanted: &str| {
            words
                .iter()
                .find(|(text, ..)| text == wanted)
                .unwrap_or_else(|| panic!("{wanted} is not drawn"))
        };
        let (_, small, color) = find(over);
        let (_, big, _) = find(title);
        assert_eq!(*color, theme::ACCENT);
        assert!(small.center().y < big.center().y);
        assert!(small.height() < big.height());
    }
}

#[test]
fn a_panel_has_its_shadow_outside_it_and_its_lit_edge_and_makes_them_once() {
    let mut rig = Rig::new();
    let rect = Rect::from_min_size(pos2(200.0, 100.0), vec2(400.0, 300.0));
    let mut ui = |ui: &mut Ui| controls::panel(ui, rect, "p", |_| {});
    let first = meshes(&rig.pass(vec![], &mut ui));
    let again = meshes(&rig.pass(vec![], &mut ui));
    assert_eq!(first.len(), 2, "the shadow and the lit edge");
    assert!(
        first
            .iter()
            .zip(&again)
            .all(|(a, b)| std::sync::Arc::ptr_eq(a, b)),
        "a still panel makes no new mesh"
    );
    let (shadow, edge) = (&first[0], &first[1]);
    assert!(shadow.is_valid() && edge.is_valid());
    // Large under the panel, and none of it inside, where it would darken the glass.
    assert!(shadow.calc_bounds().bottom() > rect.bottom() + 60.0);
    // Inside, here: the panel less its border and its rounded corners.
    let inside = |p: Pos2| {
        let round = theme::corner::PANEL;
        rect.shrink2(vec2(round, 1.0)).contains(p) || rect.shrink2(vec2(1.0, round)).contains(p)
    };
    assert!(shadow.vertices.iter().all(|v| !inside(v.pos)));
    let lit = edge.calc_bounds();
    assert!(rect.contains_rect(lit));
    assert!(lit.bottom() < rect.top() + theme::corner::PANEL + 1.0);
    assert!(edge.vertices.iter().all(|v| v.color == theme::LIT_EDGE));
}

#[test]
fn only_the_primary_button_glows_orange_round_itself() {
    for kind in [Kind::Primary, Kind::Plain, Kind::Danger] {
        let mut rig = Rig::new();
        let mut rect = Rect::NOTHING;
        let output = rig.pass(vec![], |ui| {
            ui.add_space(100.0);
            rect = controls::button(ui, "Go", kind).rect;
        });
        // The glow is the only mesh that reaches well under the button.
        let glows: Vec<_> = meshes(&output)
            .into_iter()
            .filter(|mesh| mesh.calc_bounds().bottom() > rect.bottom() + 20.0)
            .collect();
        assert_eq!(glows.len(), usize::from(kind == Kind::Primary), "{kind:?}");
        for glow in glows {
            let orange = |v: &egui::epaint::Vertex| v.color.r() >= v.color.g();
            assert!(glow.vertices.iter().all(orange));
            assert!(glow.vertices.iter().any(|v| v.color.r() > v.color.b()));
        }
    }
}
