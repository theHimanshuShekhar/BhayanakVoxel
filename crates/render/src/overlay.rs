//! The debug overlay: an egui panel with the GPU time of every pass, the render settings, and a
//! switch for the debug views. This only lays the panel out; the window integration (input,
//! painting) is in the client and in [`Renderer::render`](crate::Renderer::render).

use egui::{Align2, Button, Color32, Context, Grid, Key, RichText, Sense, Slider, Window, vec2};
use materials::MaterialTable;

use crate::RtBackend;
use crate::cpu::{CpuBreakdown, Row};
use crate::debug_view::DebugView;
use crate::post::Stages;
use crate::timing::{Series, Timings};
use crate::window::Mode;

/// The render settings the overlay edits. Whoever owns the real state fills this in before
/// [`show`] and applies what changed after it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Controls {
    pub mode: Mode,
    pub debug_view: DebugView,
    /// The world clock (#203), which moves the sun and the moon.
    pub day: DayControls,
    /// Which stages of the art direction are on (see [`Stages`]).
    pub stages: Stages,
    /// The LOD bias: output pixels one Voxel may cover (see [`Bands`](crate::lod::Bands)). It
    /// changes when the slider is let go, not while it is dragged, since selecting the bricks
    /// again takes a moment.
    pub bias: f32,
    /// How rays find the Planet, as the player's setting has it (#50): [`RtBackend::Hardware`] is
    /// the default, [`RtBackend::Compute`] the fallback for a GPU that ray queries do not suit. The
    /// panel's checkbox edits it; on an adapter without ray queries it is greyed out, and compute
    /// runs whatever this says ([`Info::rt_active`]).
    pub backend: RtBackend,
    /// What makes the ground, as the player's setting has it (#562). The panel's radio buttons
    /// edit it; [`GroundChoice::Gpu`] is greyed out while [`Info::gpu_ground_unavailable`] says
    /// why.
    pub ground: GroundChoice,
}

/// What the player has chosen to make the ground (#562).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GroundChoice {
    /// What suits this machine.
    #[default]
    Automatic,
    /// The GPU, for the plain regions of ground; the processor makes the rest.
    Gpu,
    /// The processor, for all of it.
    Processor,
}

impl GroundChoice {
    pub const ALL: [GroundChoice; 3] = [Self::Automatic, Self::Gpu, Self::Processor];

    pub fn name(self) -> &'static str {
        match self {
            Self::Automatic => "Automatic",
            Self::Gpu => "GPU",
            Self::Processor => "Processor",
        }
    }
}

/// The world clock as the panel edits it: the time of day in hours (0 is midnight, 6 sunrise, 12
/// noon, 18 sunset), the date in the Year (0 to 15, counted from the spring equinox: #339), the
/// day's length in minutes, and whether it is stopped. Whoever owns the clock fills it in each frame
/// and applies what changed ([`DayControls::HOURS`] is a day).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DayControls {
    pub hours: f32,
    pub day_minutes: f32,
    pub paused: bool,
    /// The day's place in the Year, `0..`[`crate::daylight::YEAR_DAYS`].
    pub date: u32,
}

impl DayControls {
    /// Hours in a day, which the time's slider runs over.
    pub const HOURS: f32 = 24.0;
    /// The shortest and longest day length the slider offers, in minutes: the shortest is
    /// [`SHORTEST_DAY_SECONDS`](crate::daylight::SHORTEST_DAY_SECONDS), below which the sun would
    /// jump on a frame.
    pub const MINUTES: std::ops::RangeInclusive<f32> =
        (crate::daylight::SHORTEST_DAY_SECONDS / 60.0) as f32..=240.0;
}

/// The season of the northern hemisphere on `date` of the Year (four days each, from the spring
/// equinox): the panel's name for the date. The southern hemisphere has the opposite.
fn season_name(date: u32) -> &'static str {
    match date / (crate::daylight::YEAR_DAYS / 4) {
        0 => "spring",
        1 => "summer",
        2 => "autumn",
        _ => "winter",
    }
}

/// What the bands have selected, for the panel.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LodInfo {
    /// Distance in metres at which level 0 ends and level 1 starts: twice `d0`.
    pub switch_m: f64,
    /// Bricks drawn at each level, finest first.
    pub bricks: Vec<usize>,
}

/// How much GPU memory the Planet's bricks take, in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SceneMemory {
    /// Of the buffers, what holds something (see [`Scene::used_bytes`](crate::Scene)).
    pub used: u64,
    /// The size of the buffers: what the GPU has been asked for.
    pub allocated: u64,
}

/// What the overlay reports and does not edit.
pub struct Info<'a> {
    pub timings: &'a Timings,
    /// Where the CPU time of a frame goes.
    pub cpu: &'a CpuBreakdown,
    /// How the window presents frames: with some modes the surface calls wait for vertical sync.
    pub present_mode: wgpu::PresentMode,
    /// Whether the device can time passes (see [`Profiler::supported`](crate::Profiler)).
    pub timers_supported: bool,
    /// Samples in the reference image so far.
    pub samples: u32,
    /// Samples that the last frame added to it (the batch): 0 where the frame showed Primary.
    pub samples_per_frame: u32,
    /// Whether bricks that are being generated are kept out of the scene (while the reference
    /// image accumulates) and some wait.
    pub loading_paused: bool,
    pub scene_memory: SceneMemory,
    /// What the LOD bands selected, once there is a Planet.
    pub lod: Option<LodInfo>,
    /// The ray backend that runs (see [`Renderer::rt`](crate::Renderer::rt)).
    pub rt_active: RtBackend,
    /// Why this adapter cannot run ray queries, if it cannot: then the compute backend is the only
    /// one, the setting is greyed out, and the panel says why.
    pub rt_unavailable: Option<&'a str>,
    /// What the device's ray-query features are against the setting, if they are not what it asks
    /// for ([`Renderer::rt_note`](crate::Renderer::rt_note), #260): a restart is needed, the next
    /// launch makes the device without them, or the device could not be made with them.
    pub rt_note: Option<&'a str>,
    /// How many GPU errors the device has had that nothing handled (#271): wgpu would have panicked,
    /// the game logs the first few and counts the rest. Shown only when it is not 0.
    pub gpu_errors: u64,
    /// What really makes the ground now, and why if it is not what was chosen.
    pub ground_in_use: &'a str,
    /// Why the GPU cannot be chosen, if it cannot: its button is then greyed out.
    pub gpu_ground_unavailable: Option<&'a str>,
}

/// A time for the panel: milliseconds, or "n/a" where there is none.
fn ms(time: Option<f64>) -> String {
    time.map_or_else(|| "n/a".to_string(), |t| format!("{t:.3}"))
}

/// Megabytes (2^20 bytes) for the panel, to a tenth.
fn mib(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / (1024.0 * 1024.0))
}

/// Frames per second for a series of frame times in milliseconds.
fn fps(frame_times: &Series) -> String {
    frame_times
        .average()
        .filter(|&t| t > 0.0)
        .map_or_else(|| "n/a".to_string(), |t| format!("{:.0}", 1e3 / t))
}

fn timer_row(ui: &mut egui::Ui, name: &str, series: &Series, active: bool) {
    let label = RichText::new(name).monospace();
    ui.label(if active { label } else { label.weak() });
    ui.monospace(ms(series.average()));
    ui.monospace(ms(series.max()));
    ui.end_row();
}

/// The parts of the frame's CPU time, with the same average and maximum as the rows above.
fn cpu_rows(ui: &mut egui::Ui, cpu: &CpuBreakdown, present_mode: wgpu::PresentMode) {
    ui.label(format!("present mode: {present_mode:?}"));
    Grid::new("cpu parts").num_columns(3).show(ui, |ui| {
        ui.label("CPU parts");
        ui.label("avg");
        ui.label("max");
        ui.end_row();
        for row in Row::ALL {
            let series = cpu.series(row);
            ui.label(RichText::new(row.name()).monospace());
            for value in [series.average(), series.max()] {
                ui.monospace(value.map_or_else(|| "n/a".to_string(), |v| row.format(v)));
            }
            ui.end_row();
        }
    });
}

/// Which ray backend runs, and the setting that switches it (#50).
fn rt_rows(ui: &mut egui::Ui, info: &Info, controls: &mut Controls) {
    let (name, why) = match (info.rt_active, info.rt_unavailable) {
        (RtBackend::Compute, Some(_)) => ("compute", "ray queries are not available"),
        (RtBackend::Compute, None) if controls.backend.is_hardware() => {
            ("compute", "the device has no ray queries")
        }
        (RtBackend::Compute, None) => ("compute", "the setting"),
        (RtBackend::Hardware, _) => ("hardware", "ray queries"),
        (RtBackend::HardwareNearest, _) => ("hardware", "ray queries, nearest-hit shadows"),
    };
    ui.label(format!("ray tracing: {name} ({why})"));
    let mut hardware = controls.backend.is_hardware();
    let changed = ui
        .add_enabled(
            info.rt_unavailable.is_none(),
            egui::Checkbox::new(&mut hardware, "Hardware ray tracing (setting)"),
        )
        .changed();
    if changed {
        controls.backend = if hardware {
            RtBackend::Hardware
        } else {
            RtBackend::Compute
        };
    }
    if let Some(reason) = info.rt_unavailable {
        ui.weak(format!("compute only: {reason}"));
    }
    if let Some(note) = info.rt_note {
        ui.weak(note);
    }
    if info.gpu_errors > 0 {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            format!(
                "GPU errors: {} (the log has the first {})",
                info.gpu_errors,
                crate::fallback::LOGGED_ERRORS
            ),
        );
    }
}

/// What makes the ground (#562): the setting, and what is really in use.
fn ground_rows(ui: &mut egui::Ui, info: &Info, controls: &mut Controls) {
    ui.horizontal(|ui| {
        ui.label("Ground made by:");
        for choice in GroundChoice::ALL {
            let ready = choice != GroundChoice::Gpu || info.gpu_ground_unavailable.is_none();
            ui.add_enabled_ui(ready, |ui| {
                ui.radio_value(&mut controls.ground, choice, choice.name());
            });
        }
    });
    if let Some(reason) = info.gpu_ground_unavailable {
        ui.weak(format!("GPU: {reason}"));
    }
    ui.label(format!("in use: {}", info.ground_in_use));
}

/// The bias slider and what the bands made of it. The slider keeps its own value while it is
/// dragged, and `controls.bias` takes it when it is let go (or typed): selecting the bricks again
/// is not something to do for every pixel of a drag.
fn lod_rows(ui: &mut egui::Ui, lod: Option<&LodInfo>, controls: &mut Controls) {
    let id = ui.make_persistent_id("lod bias");
    let mut shown: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(controls.bias);
    let response = ui.add(
        Slider::new(&mut shown, 0.25..=4.0)
            .logarithmic(true)
            .text("LOD bias (px per Voxel)"),
    );
    ui.data_mut(|d| d.insert_temp(id, shown));
    if response.drag_stopped() || (response.changed() && !response.dragged()) {
        controls.bias = shown;
    }
    if !response.dragged() && !response.has_focus() {
        // Follow the value when it was changed from elsewhere (the command line).
        ui.data_mut(|d| d.insert_temp(id, controls.bias));
    }
    if let Some(lod) = lod {
        ui.label(format!("level 0 to 1 at {:.0} m", lod.switch_m));
        let bricks: Vec<String> = lod
            .bricks
            .iter()
            .enumerate()
            .filter(|(_, n)| **n > 0)
            .map(|(level, n)| format!("L{level} {n}"))
            .collect();
        ui.label(format!("bricks: {}", bricks.join("  ")));
    }
}

/// The editing controls, as the help line says them (the README's table has the same).
pub const TOOL_HELP: &str = "B: Editing on / off, Click: apply the Brush (hold to dig), \
     1-9 or wheel: tool, Alt+wheel or [ ]: size, Tab: Material palette, - =: step the Material, \
     G: local up / grid";

/// What the editing HUD shows: the hotbar, the dig in progress, and the Material palette.
pub struct Hud<'a> {
    /// Whether Editing is on: the hotbar, the Dig bar and the palette are drawn only then.
    /// The stamina bar does not depend on it.
    pub editing: bool,
    /// The label of each hotbar slot.
    pub slots: &'a [String],
    pub selected: usize,
    /// What the selected tool is: its mode, shape, size and Material.
    pub status: &'a str,
    /// The id of the Material that is picked.
    pub material: u16,
    /// How far the Dig being held has got, 0 to 1.
    pub dig: Option<f32>,
    /// What is left of the stamina, 0 to 1, while the character is climbing (and `None` when it
    /// is not, so there is no bar).
    pub stamina: Option<f32>,
    /// The palette's search text, while the palette is open.
    pub palette: Option<&'a mut String>,
}

/// What the player did on the HUD with the mouse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HudEvent {
    /// Picked a hotbar slot.
    Slot(usize),
    /// Made the Brush this many radii bigger (smaller if negative).
    Size(i32),
    /// Picked a Material, by id.
    Material(u16),
}

/// A colour of the Material table (linear RGB) as the screen shows it.
pub fn swatch(linear: [f32; 3]) -> Color32 {
    let [r, g, b] = linear.map(|c| (crate::srgb_encode(c.clamp(0.0, 1.0)) * 255.0).round() as u8);
    Color32::from_rgb(r, g, b)
}

/// Lays out the HUD on `ctx`, which is shown whether the debug panel is or not: while Editing
/// is on, the hotbar along the bottom, a bar for the Dig being held, and the palette when it is
/// open; the stamina bar whenever there is one. The search box of the palette edits
/// `hud.palette`. Returns what the mouse did.
pub fn hud(ctx: &Context, hud: Hud) -> Vec<HudEvent> {
    let mut events = Vec::new();
    if hud.editing {
        egui::Area::new(egui::Id::unique("hotbar"))
            .anchor(Align2::CENTER_BOTTOM, [0.0, -12.0])
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.vertical_centered(|ui| ui.label(hud.status));
                    ui.horizontal(|ui| {
                        for (slot, label) in hud.slots.iter().enumerate() {
                            let button = Button::new(label.as_str())
                                .selected(slot == hud.selected)
                                .min_size(vec2(60.0, 44.0));
                            if ui.add(button).clicked() {
                                events.push(HudEvent::Slot(slot));
                            }
                        }
                    });
                });
            });
        if let Some(progress) = hud.dig {
            egui::Area::new(egui::Id::unique("dig progress"))
                .anchor(Align2::CENTER_CENTER, [0.0, 56.0])
                .interactable(false)
                .show(ctx, |ui| {
                    ui.add(egui::ProgressBar::new(progress).desired_width(120.0));
                });
        }
    }
    if let Some(stamina) = hud.stamina {
        egui::Area::new(egui::Id::unique("stamina"))
            .anchor(Align2::CENTER_CENTER, [0.0, 84.0])
            .interactable(false)
            .show(ctx, |ui| {
                ui.add(
                    egui::ProgressBar::new(stamina.clamp(0.0, 1.0))
                        .desired_width(120.0)
                        .fill(Color32::from_rgb(214, 166, 52)),
                );
            });
    }
    if hud.editing
        && let Some(query) = hud.palette
    {
        palette(ctx, query, hud.material, hud.status, &mut events);
    }
    events
}

/// The Material palette: a search box, the Brush size, and the Materials that match. Enter
/// picks the first one.
fn palette(
    ctx: &Context,
    query: &mut String,
    picked: u16,
    status: &str,
    events: &mut Vec<HudEvent>,
) {
    Window::new("Materials (Tab to close)")
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .resizable(false)
        .collapsible(false)
        .show(ctx, |ui| {
            let table = MaterialTable::built_in();
            let search = ui.add(
                egui::TextEdit::singleline(query)
                    .hint_text("search by name")
                    .desired_width(240.0),
            );
            // Typing starts as the palette opens, and keeps going after a click on a row.
            search.request_focus();
            let found = table.search(query);
            if ui.input(|i| i.key_pressed(Key::Enter))
                && let Some(first) = found.first()
            {
                events.push(HudEvent::Material(first.id));
            }
            ui.horizontal(|ui| {
                if ui.button("-").clicked() {
                    events.push(HudEvent::Size(-1));
                }
                ui.label("Brush size");
                if ui.button("+").clicked() {
                    events.push(HudEvent::Size(1));
                }
                ui.weak(status);
            });
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(280.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    if found.is_empty() {
                        ui.weak("no Material matches");
                    }
                    for def in found {
                        ui.horizontal(|ui| {
                            let (rect, _) =
                                ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                            ui.painter().rect_filled(rect, 2.0, swatch(def.colour));
                            let text = format!("{} (hardness {})", def.name, def.hardness);
                            if ui.selectable_label(def.id == picked, text).clicked() {
                                events.push(HudEvent::Material(def.id));
                            }
                        });
                    }
                });
        });
}

/// Lays out the panel on `ctx`, and writes the user's changes to the settings in `controls`.
pub fn show(ctx: &Context, info: &Info, controls: &mut Controls) {
    Window::new("Debug")
        .anchor(Align2::LEFT_TOP, [8.0, 8.0])
        .resizable(false)
        .collapsible(false)
        .show(ctx, |ui| {
            if !info.timers_supported {
                ui.label("GPU timers: not supported by this device");
            }
            Grid::new("pass timers").num_columns(3).show(ui, |ui| {
                ui.label("");
                ui.label("avg ms");
                ui.label("max ms");
                ui.end_row();
                for pass in info.timings.passes() {
                    timer_row(ui, &pass.name, &pass.times, pass.active);
                }
                timer_row(ui, "GPU total", info.timings.total(), true);
                timer_row(ui, "frame (CPU)", info.timings.wall(), true);
                ui.end_row();
            });
            ui.label(format!("fps: {}", fps(info.timings.wall())));
            ui.separator();
            cpu_rows(ui, info.cpu, info.present_mode);
            ui.separator();
            ui.label(format!(
                "planet memory: {} of {} MiB",
                mib(info.scene_memory.used),
                mib(info.scene_memory.allocated)
            ));
            ui.separator();
            rt_rows(ui, info, controls);
            ui.separator();
            ground_rows(ui, info, controls);
            ui.separator();
            lod_rows(ui, info.lod.as_ref(), controls);
            ui.separator();

            let mut reference = controls.mode == Mode::Reference;
            if ui.checkbox(&mut reference, "Reference mode (R)").changed() {
                controls.mode = if reference {
                    Mode::Reference
                } else {
                    Mode::Primary
                };
            }
            if controls.mode == Mode::Reference {
                ui.label(format!("samples: {}", info.samples));
                ui.label(format!("samples a frame: {}", info.samples_per_frame));
                if info.loading_paused {
                    ui.label("loading paused");
                }
            }

            egui::ComboBox::from_label("View (V)")
                .selected_text(controls.debug_view.name())
                .show_ui(ui, |ui| {
                    for view in DebugView::ALL {
                        ui.selectable_value(&mut controls.debug_view, view, view.name());
                    }
                });

            // Edited in hours and minutes; what is stored is only touched when the user drags, so
            // that converting back and forth cannot set the clock (which moves the sun, and
            // restarts the reference image) every frame.
            ui.add(
                Slider::new(&mut controls.day.hours, 0.0..=DayControls::HOURS)
                    .text("time of day (h)"),
            );
            ui.add(
                Slider::new(&mut controls.day.day_minutes, DayControls::MINUTES)
                    .logarithmic(true)
                    .text("day length (min)"),
            );
            let season = season_name(controls.day.date);
            ui.add(
                Slider::new(&mut controls.day.date, 0..=crate::daylight::YEAR_DAYS - 1)
                    .text(format!("date ({season})")),
            );
            ui.checkbox(&mut controls.day.paused, "pause the clock (P)");
            ui.label("Art direction");
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut controls.stages.tone, "tone curve");
                ui.checkbox(&mut controls.stages.exposure, "exposure");
                ui.checkbox(&mut controls.stages.bloom, "bloom");
                ui.checkbox(&mut controls.stages.smooth_normals, "smooth normals");
            });
            ui.weak("N: walk / noclip, F: fly, arrows: time of day, P: pause the clock, V: view, F1: hide, Esc: free the mouse");
            ui.weak(TOOL_HELP);
        });
}

#[cfg(test)]
mod tests {
    use egui::{RawInput, Shape};

    use super::*;
    use crate::timing::FrameTimes;

    /// All the text the context drew, in one string.
    fn text_of(shapes: &[egui::epaint::ClippedShape]) -> String {
        fn collect(shape: &Shape, out: &mut String) {
            match shape {
                Shape::Text(text) => {
                    out.push_str(text.galley.text());
                    out.push('\n');
                }
                Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, out)),
                _ => {}
            }
        }
        let mut out = String::new();
        for clipped in shapes {
            collect(&clipped.shape, &mut out);
        }
        out
    }

    fn controls() -> Controls {
        Controls {
            mode: Mode::Primary,
            debug_view: DebugView::Lit,
            day: DayControls {
                hours: 19.0,
                day_minutes: 30.0,
                paused: false,
                date: 3,
            },
            stages: Stages::default(),
            bias: 1.0,
            backend: RtBackend::Hardware,
            ground: GroundChoice::Automatic,
        }
    }

    fn draw(info: &Info, controls: &mut Controls) -> String {
        let ctx = Context::default();
        // A window is laid out invisibly on its first frame, to learn its size.
        for _ in 0..2 {
            ctx.run_pass(RawInput::default(), |ctx| show(ctx, info, controls))
                .drop_without_applying_deltas();
        }
        let output = ctx.run_pass(RawInput::default(), |ctx| show(ctx, info, controls));
        let text = text_of(&output.shapes);
        output.drop_without_applying_deltas();
        text
    }

    #[test]
    fn the_overlay_has_a_font_to_draw_with() {
        // Without egui's `default_fonts` feature every glyph renders as a box.
        assert!(!egui::FontDefinitions::default().font_data.is_empty());
    }

    fn info_with<'a>(
        timings: &'a Timings,
        cpu: &'a CpuBreakdown,
        rt_active: RtBackend,
        rt_unavailable: Option<&'a str>,
    ) -> Info<'a> {
        Info {
            timings,
            cpu,
            present_mode: wgpu::PresentMode::Fifo,
            timers_supported: true,
            samples: 0,
            samples_per_frame: 0,
            loading_paused: false,
            scene_memory: SceneMemory::default(),
            lod: None,
            rt_active,
            rt_unavailable,
            rt_note: None,
            gpu_errors: 0,
            ground_in_use: "Processor",
            gpu_ground_unavailable: None,
        }
    }

    #[test]
    fn the_panel_says_when_the_devices_ray_query_features_wait_for_a_restart() {
        let (timings, cpu) = (Timings::default(), CpuBreakdown::default());
        let mut info = info_with(&timings, &cpu, RtBackend::Compute, None);
        info.rt_note = Some("restart needed: this device was made without ray queries");
        let text = draw(&info, &mut controls());
        assert!(
            text.contains("ray tracing: compute (the device has no ray queries)"),
            "{text}"
        );
        assert!(text.contains("restart needed"), "{text}");
        // The setting stays enabled: it is saved for the next launch.
        info.rt_note = Some("the device keeps its ray-query features until the next launch");
        let mut setting = controls();
        setting.backend = RtBackend::Compute;
        info.rt_active = RtBackend::Hardware;
        let text = draw(&info, &mut setting);
        assert!(text.contains("until the next launch"), "{text}");
    }

    #[test]
    fn the_panel_shows_the_count_of_gpu_errors_only_when_there_are_some() {
        let (timings, cpu) = (Timings::default(), CpuBreakdown::default());
        let mut info = info_with(&timings, &cpu, RtBackend::Hardware, None);
        assert!(!draw(&info, &mut controls()).contains("GPU errors"));
        info.gpu_errors = 12;
        let text = draw(&info, &mut controls());
        assert!(text.contains("GPU errors: 12"), "{text}");
    }

    #[test]
    fn the_panel_says_which_ray_backend_is_active_and_why() {
        let (timings, cpu) = (Timings::default(), CpuBreakdown::default());
        let text = draw(
            &info_with(&timings, &cpu, RtBackend::Hardware, None),
            &mut controls(),
        );
        assert!(
            text.contains("ray tracing: hardware (ray queries)"),
            "{text}"
        );
        assert!(text.contains("Hardware ray tracing (setting)"), "{text}");

        // The player's setting for compute.
        let mut setting = controls();
        setting.backend = RtBackend::Compute;
        let text = draw(
            &info_with(&timings, &cpu, RtBackend::Compute, None),
            &mut setting,
        );
        assert!(
            text.contains("ray tracing: compute (the setting)"),
            "{text}"
        );

        // An adapter without ray queries: compute, whatever the setting says, and the reason.
        let text = draw(
            &info_with(
                &timings,
                &cpu,
                RtBackend::Compute,
                Some("the adapter has no ray queries (EXPERIMENTAL_RAY_QUERY)"),
            ),
            &mut controls(),
        );
        assert!(
            text.contains("ray tracing: compute (ray queries are not available)"),
            "{text}"
        );
        assert!(
            text.contains("compute only: the adapter has no ray queries"),
            "{text}"
        );
    }

    #[test]
    fn the_panel_says_what_makes_the_ground_and_why_the_gpu_cannot_be_chosen() {
        let (timings, cpu) = (Timings::default(), CpuBreakdown::default());
        let mut info = info_with(&timings, &cpu, RtBackend::Hardware, None);
        info.ground_in_use = "GPU, 3,120 regions; processor, 410";
        let text = draw(&info, &mut controls());
        for part in [
            "Ground made by:",
            "Automatic",
            "GPU",
            "Processor",
            "in use: GPU, 3,120 regions; processor, 410",
        ] {
            assert!(text.contains(part), "{part} in {text}");
        }
        assert!(!text.contains("GPU: not ready"), "{text}");
        info.gpu_ground_unavailable = Some("not ready yet");
        info.ground_in_use = "Processor";
        let mut setting = controls();
        setting.ground = GroundChoice::Processor;
        let text = draw(&info, &mut setting);
        assert!(text.contains("GPU: not ready yet"), "{text}");
        assert_eq!(
            setting.ground,
            GroundChoice::Processor,
            "no click, no change"
        );
    }

    #[test]
    fn the_help_line_names_the_noclip_key() {
        let timings = Timings::default();
        let info = Info {
            timings: &timings,
            cpu: &CpuBreakdown::default(),
            present_mode: wgpu::PresentMode::Fifo,
            timers_supported: true,
            samples: 0,
            samples_per_frame: 0,
            loading_paused: false,
            scene_memory: SceneMemory::default(),
            lod: None,
            rt_active: RtBackend::Hardware,
            rt_unavailable: None,
            rt_note: None,
            gpu_errors: 0,
            ground_in_use: "Processor",
            gpu_ground_unavailable: None,
        };
        let text = draw(&info, &mut controls());
        assert!(text.contains("N: walk / noclip"), "{text}");
    }

    #[test]
    fn the_help_lines_name_the_brush_keys() {
        let timings = Timings::default();
        let info = Info {
            timings: &timings,
            cpu: &CpuBreakdown::default(),
            present_mode: wgpu::PresentMode::Fifo,
            timers_supported: true,
            samples: 0,
            samples_per_frame: 0,
            loading_paused: false,
            scene_memory: SceneMemory::default(),
            lod: None,
            rt_active: RtBackend::Hardware,
            rt_unavailable: None,
            rt_note: None,
            gpu_errors: 0,
            ground_in_use: "Processor",
            gpu_ground_unavailable: None,
        };
        let text = draw(&info, &mut controls());
        for key in [
            "B: Editing on / off",
            "hold to dig",
            "1-9 or wheel: tool",
            "Alt+wheel or [ ]: size",
            "Tab: Material palette",
            "- =: step the Material",
            "G: local up / grid",
        ] {
            assert!(text.contains(key), "{key} in {text}");
        }
    }

    #[test]
    fn the_panel_lists_the_parts_of_the_cpu_frame_with_their_average_and_maximum() {
        use std::time::{Duration, Instant};

        let base = Instant::now();
        let mut cpu = CpuBreakdown::default();
        cpu.end_frame(base);
        for (i, ticks) in [2.125, 6.375].into_iter().enumerate() {
            cpu.add(Row::SimTicks, ticks);
            cpu.add(Row::SceneBytes, 11.5 * 1024.0);
            cpu.end_frame(base + Duration::from_millis(20 * (i as u64 + 1)));
        }
        let timings = Timings::default();
        let info = Info {
            timings: &timings,
            cpu: &cpu,
            present_mode: wgpu::PresentMode::Mailbox,
            timers_supported: true,
            samples: 0,
            samples_per_frame: 0,
            loading_paused: false,
            scene_memory: SceneMemory::default(),
            lod: None,
            rt_active: RtBackend::Hardware,
            rt_unavailable: None,
            rt_note: None,
            gpu_errors: 0,
            ground_in_use: "Processor",
            gpu_ground_unavailable: None,
        };
        let text = draw(&info, &mut controls());
        for row in Row::ALL {
            assert!(text.contains(row.name().trim()), "{row:?} in {text}");
        }
        // Values that nothing else in the panel can read as: the ticks average 4.25 and peak at
        // 6.375 ms, 11.5 KiB are written each frame, the frames are 20 ms and what the ticks
        // leave of them is 15.75 ms on average and at most 17.875.
        for expected in [
            "4.250", "6.375", "11.5", "20.000", "15.750", "17.875", "Mailbox",
        ] {
            assert!(text.contains(expected), "{expected} in {text}");
        }
    }

    #[test]
    fn times_without_data_read_na() {
        assert_eq!(ms(None), "n/a");
        assert_eq!(ms(Some(1.23456)), "1.235");
        assert_eq!(fps(Timings::default().wall()), "n/a");
    }

    #[test]
    fn the_panel_lists_every_pass_with_its_time_and_the_totals() {
        let mut timings = Timings::default();
        let primary = timings.register("primary");
        let blit = timings.register("blit");
        timings.register("never ran");
        timings.record_frame(&FrameTimes {
            passes: vec![(primary, 2.5), (blit, 0.25)],
            total: Some(3.0),
        });
        let info = Info {
            timings: &timings,
            cpu: &CpuBreakdown::default(),
            present_mode: wgpu::PresentMode::Fifo,
            timers_supported: true,
            samples: 7,
            samples_per_frame: 3,
            loading_paused: false,
            scene_memory: SceneMemory {
                used: 5 * 1024 * 1024 + 512 * 1024,
                allocated: 64 * 1024 * 1024,
            },
            lod: Some(LodInfo {
                switch_m: 205.6,
                bricks: vec![1200, 0, 340],
            }),
            rt_active: RtBackend::Hardware,
            rt_unavailable: None,
            rt_note: None,
            gpu_errors: 0,
            ground_in_use: "Processor",
            gpu_ground_unavailable: None,
        };
        let text = draw(&info, &mut controls());
        for expected in [
            "primary",
            "2.500",
            "blit",
            "0.250",
            "never ran",
            "n/a",
            "GPU total",
            "3.000",
            "frame (CPU)",
            "planet memory: 5.5 of 64.0 MiB",
            "LOD bias",
            "level 0 to 1 at 206 m",
            "bricks: L0 1200  L2 340",
        ] {
            assert!(text.contains(expected), "no {expected:?} in:\n{text}");
        }
        assert!(!text.contains("not supported"));
        // Not in reference mode, so no sample count yet.
        assert!(!text.contains("samples: 7"));
        assert!(!text.contains("samples a frame"));
    }

    #[test]
    fn unsupported_timers_say_so_and_every_time_is_na() {
        let mut timings = Timings::default();
        timings.register("primary");
        let info = Info {
            timings: &timings,
            cpu: &CpuBreakdown::default(),
            present_mode: wgpu::PresentMode::Fifo,
            timers_supported: false,
            samples: 0,
            samples_per_frame: 0,
            loading_paused: false,
            scene_memory: SceneMemory::default(),
            lod: None,
            rt_active: RtBackend::Hardware,
            rt_unavailable: None,
            rt_note: None,
            gpu_errors: 0,
            ground_in_use: "Processor",
            gpu_ground_unavailable: None,
        };
        let text = draw(&info, &mut controls());
        assert!(text.contains("GPU timers: not supported"), "{text}");
        assert!(text.contains("primary") && text.contains("n/a"), "{text}");
    }

    #[test]
    fn reference_mode_shows_the_sample_count_and_the_settings_stay_as_they_were() {
        let timings = Timings::default();
        let info = Info {
            timings: &timings,
            cpu: &CpuBreakdown::default(),
            present_mode: wgpu::PresentMode::Fifo,
            timers_supported: true,
            samples: 42,
            samples_per_frame: 5,
            loading_paused: true,
            scene_memory: SceneMemory::default(),
            lod: None,
            rt_active: RtBackend::Hardware,
            rt_unavailable: None,
            rt_note: None,
            gpu_errors: 0,
            ground_in_use: "Processor",
            gpu_ground_unavailable: None,
        };
        let mut controls = Controls {
            mode: Mode::Reference,
            debug_view: DebugView::Depth,
            day: DayControls {
                hours: 19.0,
                day_minutes: 30.0,
                paused: false,
                date: 3,
            },
            stages: Stages::default(),
            bias: 1.0,
            backend: RtBackend::Hardware,
            ground: GroundChoice::Automatic,
        };
        let before = controls;
        let text = draw(&info, &mut controls);
        assert!(text.contains("samples: 42"), "{text}");
        assert!(text.contains("samples a frame: 5"), "{text}");
        assert!(text.contains("loading paused"), "{text}");
        assert!(text.contains("Depth"), "{text}");
        // Showing the panel is not an edit.
        assert_eq!(controls, before);
    }

    #[test]
    fn the_day_length_slider_does_not_go_below_a_day_that_drifts() {
        let seconds = f64::from(*DayControls::MINUTES.start()) * 60.0;
        assert!(
            seconds >= crate::daylight::SHORTEST_DAY_SECONDS - 1e-6,
            "{seconds}"
        );
        // And not so far above it that the 4 seconds' day is out of reach.
        assert!(seconds < crate::daylight::SHORTEST_DAY_SECONDS + 0.01);
    }

    fn hud_text(
        editing: bool,
        slots: &[String],
        dig: Option<f32>,
        query: Option<&mut String>,
    ) -> String {
        let ctx = Context::default();
        let mut query = query;
        let mut run = |ctx: &Context| {
            let palette = query.as_deref_mut();
            hud(
                ctx,
                Hud {
                    editing,
                    slots,
                    selected: 1,
                    status: "dig cube 210 cm",
                    material: 0,
                    dig,
                    stamina: None,
                    palette,
                },
            );
        };
        for _ in 0..2 {
            ctx.run_pass(RawInput::default(), &mut run)
                .drop_without_applying_deltas();
        }
        let output = ctx.run_pass(RawInput::default(), &mut run);
        let text = text_of(&output.shapes);
        output.drop_without_applying_deltas();
        text
    }

    /// How many shapes the HUD draws with this Editing and stamina.
    fn hud_shapes(editing: bool, stamina: Option<f32>) -> usize {
        let ctx = Context::default();
        let mut run = |ctx: &Context| {
            hud(
                ctx,
                Hud {
                    editing,
                    slots: &[],
                    selected: 0,
                    status: "",
                    material: 0,
                    dig: None,
                    stamina,
                    palette: None,
                },
            );
        };
        for _ in 0..2 {
            ctx.run_pass(RawInput::default(), &mut run)
                .drop_without_applying_deltas();
        }
        let output = ctx.run_pass(RawInput::default(), &mut run);
        let count = output.shapes.len();
        output.drop_without_applying_deltas();
        count
    }

    #[test]
    fn the_stamina_bar_is_drawn_only_when_there_is_stamina_to_show() {
        for editing in [true, false] {
            let none = hud_shapes(editing, None);
            assert!(hud_shapes(editing, Some(0.5)) > none);
            assert!(hud_shapes(editing, Some(0.0)) > none);
            assert_eq!(hud_shapes(editing, None), none);
        }
    }

    #[test]
    fn the_hotbar_is_laid_out_only_while_editing_and_the_stamina_bar_even_when_off() {
        // Off, no hotbar is laid out and there is nothing else to draw.
        assert_eq!(hud_shapes(false, None), 0);
        // The stamina bar is not Editing's: it is drawn while off too.
        assert!(hud_shapes(false, Some(0.5)) > hud_shapes(false, None));
        // On, the hotbar is laid out even without stamina.
        assert!(hud_shapes(true, None) > hud_shapes(false, None));
    }

    fn slots() -> Vec<String> {
        vec!["1\ndig\nsphere".into(), "2\ndig\ncube".into()]
    }

    #[test]
    fn the_hotbar_is_drawn_only_while_editing_and_the_palette_only_when_open() {
        let text = hud_text(true, &slots(), None, None);
        assert!(text.contains("dig cube 210 cm"), "{text}");
        assert!(
            text.contains("1\ndig\nsphere") && text.contains("2\ndig\ncube"),
            "{text}"
        );
        assert!(!text.contains("Materials"), "{text}");
        // Off, neither the hotbar nor the palette is drawn, even with a palette query.
        let mut query = String::new();
        let text = hud_text(false, &slots(), None, Some(&mut query));
        assert!(!text.contains("dig cube 210 cm"), "{text}");
        assert!(!text.contains("1\ndig\nsphere"), "{text}");
        assert!(!text.contains("Materials"), "{text}");
    }

    #[test]
    fn the_palette_lists_the_materials_that_match_the_search() {
        let mut all = String::new();
        let text = hud_text(true, &slots(), None, Some(&mut all));
        assert!(text.contains("Materials (Tab to close)"), "{text}");
        assert!(text.contains("rock (hardness 6)"), "{text}");
        let mut query = "OBSID".to_string();
        let text = hud_text(true, &slots(), None, Some(&mut query));
        assert!(text.contains("obsidian (hardness 8)"), "{text}");
        assert!(!text.contains("rock (hardness"), "{text}");
        let mut query = "zzz".to_string();
        let text = hud_text(true, &slots(), None, Some(&mut query));
        assert!(text.contains("no Material matches"), "{text}");
    }

    #[test]
    fn the_palette_picks_a_material_on_enter_and_the_hud_without_input_changes_nothing() {
        let ctx = Context::default();
        let mut query = "sand".to_string();
        let mut run = |input: RawInput| {
            let mut events = Vec::new();
            ctx.run_pass(input, |ctx| {
                events = hud(
                    ctx,
                    Hud {
                        editing: true,
                        slots: &[],
                        selected: 0,
                        status: "",
                        material: 0,
                        dig: Some(0.5),
                        stamina: None,
                        palette: Some(&mut query),
                    },
                );
            })
            .drop_without_applying_deltas();
            events
        };
        run(RawInput::default());
        assert!(run(RawInput::default()).is_empty());
        let enter = egui::Event::Key {
            key: Key::Enter,
            physical_key: Some(Key::Enter),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let events = run(RawInput {
            events: vec![enter],
            ..RawInput::default()
        });
        let sand = MaterialTable::built_in().by_name("sand").unwrap().id;
        assert_eq!(events, [HudEvent::Material(sand)]);
    }
}
