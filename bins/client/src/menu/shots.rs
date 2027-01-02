//! Pictures of the test page taken from the game (`client menu-test --shots <folder>`), for the
//! menus' look to be judged by eye: the whole page, and for each control a strip of it at rest,
//! under the pointer and with the keyboard's focus, at 1280×720 and 1920×1080; and the F1 panel.
//!
//! The script moves the pointer and the focus itself, so the machine's own mouse and keyboard are
//! left out.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use egui::{Context, Event, Id, Key, Modifiers, Pos2, Rect, vec2};
use render::Image;

use super::test_page::TestPage;
use super::theme;

const SIZES: [(u32, u32); 2] = [(1280, 720), (1920, 1080)];
/// Frames for the ground behind the page to fill in, once the Planet is there.
const FIRST_SETTLE: u32 = 900;
/// Frames for the picture to settle after the window changes size.
const SETTLE: u32 = 180;
/// Frames for the controls to finish moving (at 60 frames a second of the script's clock).
const REST: u32 = 75;
/// The same for a toast, whose pictures must all be taken before it leaves by itself.
const TOAST_REST: u32 = 35;

/// How many frames a picture that was asked for may stay away.
const LOST_PICTURE: u32 = 60;

/// The page's controls in the order Tab reaches them, and how far left of each its picture starts
/// (its name stands there). `None` is one that looks like another.
const CONTROLS: [Option<(&str, f32)>; 19] = [
    Some(("button-primary", 14.0)),
    Some(("button-plain", 14.0)),
    Some(("button-danger", 14.0)),
    Some(("field", 14.0)),
    Some(("number-field", 14.0)),
    Some(("switch-off", 320.0)),
    Some(("switch-on", 320.0)),
    Some(("slider", 140.0)),
    Some(("choice-row", 170.0)),
    Some(("folding-group-open", 14.0)),
    None,
    Some(("button-small", 300.0)),
    Some(("folding-group-shut", 14.0)),
    None,
    Some(("list-row-selected", 14.0)),
    Some(("list-row", 14.0)),
    None,
    None,
    None,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Hover,
    Focus,
}

enum Step {
    Size(u32, u32),
    Wait(u32),
    Send(Event),
    /// The whole window.
    Picture(&'static str),
    /// A picture of the window at rest, which the next strips start with.
    RestPicture(&'static str),
    /// Presses Tab until the focus comes round, and plans each control's pictures.
    Walk,
    Reached,
    /// The toast's button is the control that Tab reaches and `Walk` did not.
    FindToast,
    Focus(Id),
    Hover(Id),
    /// A control's picture in a state, for its strip.
    Cut(Id, f32, State),
    Strip(&'static str),
    Page(fn(&mut TestPage)),
    Game(bool),
}

enum Pending {
    Picture(&'static str),
    Rest(&'static str),
    Cut(Rect),
}

/// What the game does for the next frame.
pub struct Order {
    pub events: Vec<Event>,
    /// The size to draw at.
    pub size: (u32, u32),
    /// Take this frame's picture.
    pub capture: bool,
}

/// A run in progress.
pub struct Shots {
    folder: PathBuf,
    steps: VecDeque<Step>,
    size: (u32, u32),
    frame: u64,
    waiting: u32,
    /// The controls Tab reaches, in order.
    reached: Vec<Id>,
    finding_toast: bool,
    pending: Option<Pending>,
    /// Frames the pending picture has been asked for again.
    asked_again: u32,
    rest: Option<Image>,
    strip: Vec<Image>,
    /// The F1 panel's part: the game's own overlay is drawn instead of the page.
    game: bool,
    written: Vec<String>,
}

impl Shots {
    pub fn new(folder: PathBuf) -> Self {
        let mut steps = VecDeque::new();
        for (place, (width, height)) in SIZES.into_iter().enumerate() {
            steps.extend([
                Step::Size(width, height),
                Step::Page(|page| *page = TestPage::default()),
                Step::Wait(if place == 0 { FIRST_SETTLE } else { SETTLE }),
                Step::RestPicture("page-rest"),
                Step::Walk,
            ]);
        }
        Self {
            folder,
            steps,
            size: SIZES[0],
            frame: 0,
            waiting: 0,
            reached: Vec::new(),
            finding_toast: false,
            pending: None,
            asked_again: 0,
            rest: None,
            strip: Vec::new(),
            game: false,
            written: Vec::new(),
        }
    }

    /// Whether the game's own overlay (the F1 panel) is drawn instead of the page.
    pub fn shows_game(&self) -> bool {
        self.game
    }

    /// The script's clock, in seconds: 60 frames a second whatever the real rate.
    pub fn time(&self) -> f64 {
        self.frame as f64 / 60.0
    }

    pub fn done(&self) -> bool {
        self.steps.is_empty() && self.pending.is_none()
    }

    /// The files written so far.
    pub fn written(&self) -> &[String] {
        &self.written
    }

    /// One frame of the run: takes the picture the frame before asked for, puts the script's
    /// events, clock and size in place of the real ones, and sets the renderer's size. `loading`
    /// holds the script while the loading screen is up. True once every picture is written.
    pub fn drive(
        &mut self,
        ctx: &Context,
        page: &mut TestPage,
        renderer: &mut render::Renderer,
        input: &mut egui::RawInput,
        loading: bool,
    ) -> Result<bool, String> {
        if let Some(image) = renderer.take_capture() {
            self.captured(image)?;
        }
        input.events.clear();
        input.focused = true;
        let mut size = SIZES[0];
        let done = !loading && self.done();
        if done {
            eprintln!("menu-test: {} pictures", self.written().len());
        } else if !loading {
            let order = self.next(ctx, page)?;
            input.events = order.events;
            size = order.size;
            renderer.resize_if_changed(size.0, size.1);
            if order.capture {
                renderer.capture_next_frame();
            }
        }
        input.time = Some(self.time());
        input.screen_rect = Some(Rect::from_min_size(
            Pos2::ZERO,
            vec2(size.0 as f32, size.1 as f32),
        ));
        if let Some(viewport) = input.viewports.get_mut(&input.viewport_id) {
            viewport.native_pixels_per_point = Some(1.0);
        }
        Ok(done)
    }

    /// The steps for the next frame. Call it before egui's pass.
    pub fn next(&mut self, ctx: &Context, page: &mut TestPage) -> Result<Order, String> {
        self.frame += 1;
        let mut order = Order {
            events: Vec::new(),
            size: self.size,
            capture: false,
        };
        // A picture that has not come back yet is asked for again.
        if self.pending.is_some() {
            self.asked_again += 1;
            if self.asked_again > LOST_PICTURE {
                return Err("the renderer gives no picture".to_string());
            }
            order.capture = true;
            return Ok(order);
        }
        if self.waiting > 0 {
            self.waiting -= 1;
            return Ok(order);
        }
        while let Some(step) = self.steps.pop_front() {
            match step {
                Step::Size(width, height) => {
                    self.size = (width, height);
                    order.size = self.size;
                    return Ok(order);
                }
                Step::Wait(frames) => {
                    self.waiting = frames;
                    return Ok(order);
                }
                Step::Send(event) => {
                    order.events.push(event);
                    return Ok(order);
                }
                Step::Picture(name) => {
                    self.pending = Some(Pending::Picture(name));
                    order.capture = true;
                    return Ok(order);
                }
                Step::RestPicture(name) => {
                    self.pending = Some(Pending::Rest(name));
                    order.capture = true;
                    return Ok(order);
                }
                Step::Walk => {
                    self.reached.clear();
                    self.finding_toast = false;
                    self.press_tab();
                }
                Step::FindToast => {
                    self.finding_toast = true;
                    self.press_tab();
                }
                Step::Reached => self.after_tab(ctx)?,
                Step::Focus(id) => ctx.memory_mut(|m| m.request_focus(id)),
                Step::Hover(id) => {
                    let rect = rect_of(ctx, id)?;
                    ctx.memory_mut(|m| m.surrender_focus(id));
                    order.events.push(Event::PointerMoved(rect.center()));
                    return Ok(order);
                }
                Step::Cut(id, left, state) => {
                    let s = theme::unit(ctx);
                    let rect = rect_of(ctx, id)?;
                    let crop = Rect::from_min_max(
                        rect.min - vec2(left * s, 14.0 * s),
                        rect.max + vec2(14.0, 14.0) * s,
                    );
                    // The first state of a control starts its strip with the rest picture.
                    if state == State::Focus {
                        let rest = self.rest.as_ref().ok_or("no rest picture")?;
                        self.strip = vec![cut(rest, crop)];
                    }
                    self.pending = Some(Pending::Cut(crop));
                    order.capture = true;
                    return Ok(order);
                }
                Step::Strip(name) => {
                    let image = side_by_side(&self.strip);
                    self.save(name, &image)?;
                }
                Step::Page(change) => change(page),
                Step::Game(game) => self.game = game,
            }
        }
        Ok(order)
    }

    /// Takes the picture that was asked for.
    pub fn captured(&mut self, image: Image) -> Result<(), String> {
        self.asked_again = 0;
        match self.pending.take() {
            Some(Pending::Picture(name)) => self.save(name, &image),
            Some(Pending::Rest(name)) => {
                self.save(name, &image)?;
                self.rest = Some(image);
                Ok(())
            }
            Some(Pending::Cut(crop)) => {
                self.strip.push(cut(&image, crop));
                Ok(())
            }
            None => Ok(()),
        }
    }

    fn press_tab(&mut self) {
        self.steps.push_front(Step::Reached);
        self.steps.push_front(Step::Wait(1));
        self.steps.push_front(Step::Send(Event::Key {
            key: Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }));
    }

    fn after_tab(&mut self, ctx: &Context) -> Result<(), String> {
        let focused = ctx.memory(|m| m.focused()).ok_or("Tab focused nothing")?;
        if self.finding_toast {
            if self.reached.contains(&focused) {
                self.press_tab();
            } else {
                ctx.memory_mut(|m| m.surrender_focus(focused));
                self.plan_after_toast(focused);
            }
        } else if self.reached.contains(&focused) || self.reached.len() > CONTROLS.len() {
            ctx.memory_mut(|m| m.surrender_focus(focused));
            self.plan_controls()?;
        } else {
            self.reached.push(focused);
            self.press_tab();
        }
        Ok(())
    }

    fn plan_controls(&mut self) -> Result<(), String> {
        if self.reached.len() != CONTROLS.len() {
            return Err(format!(
                "Tab reaches {} controls and the script knows {}",
                self.reached.len(),
                CONTROLS.len()
            ));
        }
        let mut plan = Vec::new();
        for (id, control) in self.reached.iter().zip(CONTROLS) {
            if let Some((name, left)) = control {
                plan.extend(strip(*id, name, left, REST));
            }
        }
        plan.extend([
            Step::Send(Event::PointerGone),
            Step::Page(|page| page.open = [true; 3]),
            Step::Wait(REST),
            Step::Picture("page-groups-open"),
            Step::Page(|page| {
                page.open = [true, false, false];
                page.toasts.push("World deleted", Some("Undo"));
            }),
            Step::Wait(TOAST_REST),
            Step::RestPicture("page-toast"),
            Step::FindToast,
        ]);
        self.prepend(plan);
        Ok(())
    }

    /// The toast's button, and the pictures that are left.
    fn plan_after_toast(&mut self, button: Id) {
        let mut plan = Vec::from(strip(button, "toast-action", 280.0, TOAST_REST));
        plan.extend([
            Step::Send(Event::PointerGone),
            Step::Page(|page| {
                *page = TestPage {
                    second: true,
                    ..TestPage::default()
                };
            }),
            Step::Wait(REST),
            Step::Picture("second-screen"),
            Step::Game(true),
            Step::Wait(REST),
            Step::Picture("f1-panel"),
            Step::Game(false),
        ]);
        self.prepend(plan);
    }

    fn prepend(&mut self, plan: Vec<Step>) {
        for step in plan.into_iter().rev() {
            self.steps.push_front(step);
        }
    }

    fn save(&mut self, name: &str, image: &Image) -> Result<(), String> {
        let (width, height) = self.size;
        let file = format!("{name}-{width}x{height}.png");
        write(&self.folder.join(&file), image)?;
        self.written.push(file);
        Ok(())
    }
}

/// The steps for a control's strip: focus, then the pointer, each after `rest` frames.
fn strip(id: Id, name: &'static str, left: f32, rest: u32) -> [Step; 8] {
    [
        Step::Send(Event::PointerGone),
        Step::Focus(id),
        Step::Wait(rest),
        Step::Cut(id, left, State::Focus),
        Step::Hover(id),
        Step::Wait(rest),
        Step::Cut(id, left, State::Hover),
        Step::Strip(name),
    ]
}

fn rect_of(ctx: &Context, id: Id) -> Result<Rect, String> {
    ctx.read_response(id)
        .map(|r| r.rect)
        .ok_or_else(|| "a control is gone".to_string())
}

fn write(path: &Path, image: &Image) -> Result<(), String> {
    crate::bench::write_png(path, image).map_err(|e| e.to_string())
}

/// The part of `image` inside `rect`.
fn cut(image: &Image, rect: Rect) -> Image {
    let window = Rect::from_min_size(Pos2::ZERO, vec2(image.width as f32, image.height as f32));
    let rect = rect.intersect(window);
    let (left, top) = (rect.left().floor() as u32, rect.top().floor() as u32);
    let width = rect.width().max(0.0) as u32;
    let height = rect.height().max(0.0) as u32;
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for row in top..top + height {
        let from = ((row * image.width + left) * 4) as usize;
        rgba.extend_from_slice(&image.rgba[from..from + (width * 4) as usize]);
    }
    Image {
        width,
        height,
        rgba,
    }
}

/// `images` in a row with a white line between them: at rest, focused, under the pointer.
fn side_by_side(images: &[Image]) -> Image {
    const GAP: u32 = 8;
    let width = images
        .iter()
        .map(|i| i.width + GAP)
        .sum::<u32>()
        .saturating_sub(GAP);
    let height = images.iter().map(|i| i.height).max().unwrap_or(0);
    let mut rgba = vec![255; (width * height * 4) as usize];
    let mut left = 0;
    for image in images {
        for row in 0..image.height {
            let to = ((row * width + left) * 4) as usize;
            let from = (row * image.width * 4) as usize;
            let length = (image.width * 4) as usize;
            rgba[to..to + length].copy_from_slice(&image.rgba[from..from + length]);
        }
        left += image.width + GAP;
    }
    Image {
        width,
        height,
        rgba,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The script against the page, with no GPU: every step runs, the controls are the ones it
    /// names, and the files are the ones a reviewer is told of.
    #[test]
    fn the_script_takes_every_picture_of_the_page() {
        let folder = std::env::temp_dir().join(format!("bhayanak-shots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let ctx = Context::default();
        theme::install_fonts(&ctx);
        let mut page = TestPage::default();
        let mut shots = Shots::new(folder.clone());
        for _ in 0..20_000 {
            if shots.done() {
                break;
            }
            let order = shots.next(&ctx, &mut page).unwrap();
            let (width, height) = order.size;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    Pos2::ZERO,
                    vec2(width as f32, height as f32),
                )),
                time: Some(shots.time()),
                focused: true,
                events: order.events,
                ..Default::default()
            };
            let game = shots.shows_game();
            let mut output = ctx.run_pass(input, |ctx| {
                if !game {
                    page.show(ctx);
                }
            });
            output.textures_delta.clear();
            if order.capture {
                shots
                    .captured(Image {
                        width,
                        height,
                        rgba: vec![0; (width * height * 4) as usize],
                    })
                    .unwrap();
            }
        }
        assert!(shots.done());
        for (width, height) in SIZES {
            let size = format!("{width}x{height}");
            let strips = CONTROLS
                .iter()
                .flatten()
                .map(|(name, _)| *name)
                .chain(["toast-action"]);
            let pages = [
                "page-rest",
                "page-groups-open",
                "page-toast",
                "second-screen",
                "f1-panel",
            ];
            for name in strips.chain(pages) {
                let file = format!("{name}-{size}.png");
                assert!(shots.written().contains(&file), "{file}");
                assert!(folder.join(&file).is_file(), "{file}");
            }
        }
        let _ = std::fs::remove_dir_all(&folder);
    }
}
