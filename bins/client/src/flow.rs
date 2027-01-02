//! Moving between Home and a World (#832).
//!
//! **What a World has** is made when its loading starts and dropped by [`App::drop_world`] alone:
//! the loading thread, the Planet and its loader and scene threads, the server, the Save writer,
//! the GPU maker, the GPU's scene and the player's state.
//!
//! **Closing** is [`App::leave_save`] and nothing else. It stops the server (which first takes the
//! messages still on their way), then closes the Save's writer and waits for it. So when it
//! returns, the World is on disk, or it is in [`Unsaved`] with nothing lost and the screen says
//! so: no World is opened, and the window does not close, until it is written or given up.
//!
//! **Opening** is a thread of its own ([`Loads`]). Each one first waits for the one before it, so
//! that only one of them ever has a Save in its hands, and one that was given up says nothing:
//! its result has nowhere to go.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use super::*;
use crate::menu::backdrop::Backdrop;
use crate::menu::home::{self, Choice, Home, Page};
use crate::menu::wipe::Wipe;

/// How long a write that failed in a World stays on the screen after the last time it failed.
const WARNING_STAYS: Duration = Duration::from_secs(5);

/// Said over a World whose Save writer has panicked (#865).
const WRITER_STOPPED: &str = "Your changes are no longer saved: saving stopped because of a \
    fault. Leave this World and open it again to go on. The newest changes will be lost.";

/// Which screen the game is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Screen {
    Home,
    /// A World, loading or in play.
    World,
}

/// The game starts at Home. A flythrough, the menus' test page, and a launch that names its
/// Planet (`--seed`, `--radius-km`) go straight to it. The tools (bench, look-dev, map-build)
/// never get as far as the window.
pub(crate) fn start_screen(flight: bool, menu_test: bool, named_planet: bool) -> Screen {
    if flight || menu_test || named_planet {
        Screen::World
    } else {
        Screen::Home
    }
}

/// Which Save a launch opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Which {
    /// The one of this Planet's seed and radius, made if there is none (the F1 panel, `--seed`).
    Planet,
    /// The one in this folder.
    World(PathBuf),
    /// A new one with this name, whatever Saves there are.
    New(String),
}

/// What is done while the blocks cover the screen.
#[derive(Debug)]
pub(crate) enum Go {
    Enter(PlanetConfig, Which),
    Home,
}

/// What Home says after a World whose server thread panicked (#865). `saved`: the World has a
/// Save, and it closed with nothing left to write.
pub(crate) fn server_stopped(saved: bool) -> String {
    let mut said = String::from("Your World was closed: its server stopped because of a fault.");
    if saved {
        said.push_str(" Your changes up to the fault are saved.");
    }
    said
}

/// A Save that could not be written, kept until it is, or until the player gives it up.
pub(crate) struct Unsaved {
    pub save: save::Save,
    pub why: String,
}

/// What the menus keep between frames.
pub(crate) struct Menus {
    pub screen: Screen,
    pub home: Home,
    backdrop: Backdrop,
    /// Home's Worlds and pictures are to be read again.
    stale: bool,
    /// Home's pictures are to be read again, once none is still being written.
    backdrop_stale: bool,
    wipe: Wipe<Go>,
    /// The panel that Esc opens in a World.
    pub panel: bool,
    pub unsaved: Option<Unsaved>,
    /// The folder the Saves are in.
    pub data_root: Option<PathBuf>,
    /// The folder of the World that is loaded.
    pub world_dir: Option<PathBuf>,
    /// A write that failed in play, and when it last did.
    pub warning: Option<(String, Instant)>,
    /// The World has no Save at all, for want of a folder to keep it in.
    pub not_kept: bool,
    /// The World's Save writer has panicked: nothing more of it is written.
    pub writer_stopped: bool,
}

impl Menus {
    pub fn new(screen: Screen, data_root: Option<PathBuf>) -> Self {
        let mut home = Home::default();
        home.turn_to(Page::Rail);
        Self {
            screen,
            home,
            backdrop: Backdrop::default(),
            stale: screen == Screen::Home,
            backdrop_stale: false,
            wipe: Wipe::default(),
            panel: false,
            unsaved: None,
            data_root,
            world_dir: None,
            warning: None,
            not_kept: false,
            writer_stopped: false,
        }
    }

    /// What is wrong with the saving of the World, said over it: for as long as the World has no
    /// Save or its writer is gone, and for a while after a write that failed.
    pub fn world_warning(&self) -> Option<String> {
        if self.not_kept {
            return Some(
                "This World is not being saved: there is no folder for Worlds on this machine."
                    .into(),
            );
        }
        if self.writer_stopped {
            return Some(WRITER_STOPPED.into());
        }
        self.warning
            .as_ref()
            .map(|(why, _)| format!("Your World could not be saved: {why}"))
    }

    /// Whether the menus have the mouse and the keys, and the World does not.
    pub fn have_input(&self) -> bool {
        self.screen == Screen::Home || self.panel || self.wipe.is_up() || self.unsaved.is_some()
    }
}

/// The word to stop that a loading thread is given, and the gate it holds while it opens or
/// makes a Save, so that the game does not end in the middle of that.
#[derive(Clone, Default)]
pub(crate) struct Stop {
    pub cancel: Arc<AtomicBool>,
    pub gate: Arc<Mutex<()>>,
}

impl Stop {
    pub fn check(&self) -> Result<(), String> {
        if self.cancel.load(Ordering::SeqCst) {
            Err("the loading was given up".into())
        } else {
            Ok(())
        }
    }
}

/// The loading threads, one after another.
#[derive(Default)]
pub(crate) struct Loads {
    current: Stop,
    thread: Option<JoinHandle<()>>,
}

impl Loads {
    /// Starts `load` once the thread before it has ended. Its result comes on the receiver.
    pub fn start<T: Send + 'static>(
        &mut self,
        load: impl FnOnce(&Stop) -> Result<T, String> + Send + 'static,
    ) -> Receiver<Result<T, String>> {
        self.give_up();
        let stop = Stop {
            cancel: Arc::default(),
            gate: Arc::clone(&self.current.gate),
        };
        self.current = stop.clone();
        let before = self.thread.take();
        let (sender, receiver) = mpsc::channel();
        self.thread = Some(std::thread::spawn(move || {
            if let Some(before) = before {
                // Its panic was its own World's.
                let _ = before.join();
            }
            if stop.check().is_err() {
                return;
            }
            // The window may be gone before the World is ready; that is fine.
            let _ = sender.send(load(&stop));
        }));
        receiver
    }

    /// Tells the thread that is loading, if any, to give up. Does not wait for it.
    pub fn give_up(&self) {
        self.current.cancel.store(true, Ordering::SeqCst);
    }

    /// Whether a thread that was told to give up has ended. Says so once.
    pub fn given_up_ended(&mut self) -> bool {
        let ended = self.current.cancel.load(Ordering::SeqCst)
            && self.thread.as_ref().is_some_and(JoinHandle::is_finished);
        if ended {
            self.thread = None;
        }
        ended
    }

    /// Before the game ends: gives up, and waits until no Save is being made.
    pub fn end(&self) {
        self.give_up();
        drop(
            self.current
                .gate
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
    }

    /// Waits for the thread to end, for the tests.
    #[cfg(test)]
    pub fn join(&mut self) {
        if let Some(thread) = self.thread.take() {
            thread.join().expect("the loading thread");
        }
    }
}

/// A seed for a New World: any number, from the clock.
fn fresh_seed() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64 % 1_000_000_000)
}

impl App {
    /// A Planet's clock before it has a Save: day 3 after the Spawn hemisphere's spring equinox
    /// (late spring), at the morning's golden hour of the Spawn (the evening's, where hero light B
    /// is, would be a minute from sunset at the default pace). The fit moves to the Spawn's own
    /// latitude when the Planet arrives ([`App::poll_loading`]).
    pub(crate) fn new_day_clock() -> DayClock<(Camera, f32, u64, (u32, u32))> {
        let fit = sky_fit(None);
        DayClock::new(
            WorldClock::new(fit.start_time(), DEFAULT_DAY_LENGTH_SECONDS),
            fit,
        )
    }

    /// Makes `planet` the Planet and starts loading it, with the Save `which`.
    pub(crate) fn begin_loading(&mut self, planet: PlanetConfig, which: Which) {
        self.planet = planet;
        self.planet_panel = PlanetPanel::of(planet);
        self.ground = loader::gpu_maker::decision(self.settings.ground.choice());
        let gpu = self.ground.gpu;
        // Neither a flythrough nor the menus' test page touches a player's Save.
        let launch = save_launch_for(
            self.flight_run.is_some() || self.menu_test.is_some(),
            self.menus.data_root.clone(),
            &self.settings.to_text(),
        )
        .map(|launch| SaveLaunch { which, ..launch });
        self.menus.not_kept =
            launch.is_none() && self.flight_run.is_none() && self.menu_test.is_none();
        let script = self.flight_run.as_ref().map(|run| run.script.clone());
        let loading_progress: ProgressHandle = Arc::new(Mutex::new(LoadProgress::new()));
        let progress = loading_progress.clone();
        self.loading_progress = loading_progress;
        self.loading =
            Some(self.loads.start(move |stop| {
                load_planet_for(script, planet, Some(progress), launch, gpu, stop)
            }));
        self.menus.screen = Screen::World;
    }

    /// Opens a World from Home. Not while a Save still waits to be written.
    pub(crate) fn enter(&mut self, planet: PlanetConfig, which: Which) {
        if self.menus.unsaved.is_some() {
            return;
        }
        self.menus.home.message = None;
        // The pictures' textures go while a World is up.
        self.menus.backdrop = Backdrop::default();
        self.begin_loading(planet, which);
    }

    /// Drops everything the World had, after its Save is closed ([`App::leave_save`]).
    pub(crate) fn drop_world(&mut self) {
        self.loads.give_up();
        self.loading = None;
        // The loader goes with the World, and the GPU maker after it.
        self.world = None;
        self.stop_gpu_maker();
        self.gpu_device = None;
        self.flying = None;
        self.flight_run = None;
        self.finished = false;
        self.camera = spawn_camera([0.0, 0.0, f64::from(self.planet.radius)], [1.0, 0.0, 0.0]);
        self.fly = Fly::default();
        self.walking = true;
        self.clock = FixedTimestep::new(Duration::from_secs(1) / TICK_RATE_HZ, MAX_TICKS_PER_FRAME);
        self.spawn = None;
        self.mist_falls = Vec::new();
        self.eyes = None;
        self.editor = Editor::default();
        self.digging = false;
        self.dig = Dig::default();
        self.dig_seconds = 0.0;
        self.day = Self::new_day_clock();
        self.still = Stillness::default();
        self.filling_since = None;
        self.growth = GrowthWatch::default();
        self.save_costs = SaveFrameCosts::default();
        self.menus.world_dir = None;
        self.menus.warning = None;
        self.menus.not_kept = false;
        self.menus.writer_stopped = false;
        self.menus.panel = false;
    }

    /// Leaves the World, or its loading, for Home: the Save is closed with a saved picture, and
    /// everything the World had is dropped.
    pub(crate) fn go_home(&mut self) {
        self.grab(false);
        self.leave_save();
        self.drop_world();
        // Lets go of the World's buffers on the GPU.
        if let Some(renderer) = &mut self.renderer
            && let Err(error) = renderer.set_scene(&Scene::default())
        {
            eprintln!("warning: cannot empty the scene: {error}");
        }
        self.menus.screen = Screen::Home;
        self.menus.home.turn_to(Page::Rail);
        self.menus.stale = true;
    }

    /// Writes the Save that could not be written. Whether nothing is left to write.
    pub(crate) fn retry_unsaved(&mut self) -> bool {
        if let Some(unsaved) = &mut self.menus.unsaved {
            match unsaved.save.finish() {
                Ok(()) => {
                    self.menus.unsaved = None;
                    self.menus.stale = true;
                }
                Err(error) => {
                    eprintln!("Save: {error}");
                    unsaved.why = error.to_string();
                }
            }
        }
        self.menus.unsaved.is_none()
    }

    /// The window's close button. Whether the game may end: not while a World cannot be saved.
    pub(crate) fn close_requested(&mut self) -> bool {
        if self.menus.unsaved.is_some() {
            return self.retry_unsaved();
        }
        // A run that never saves ends as it did.
        if self.menus.screen != Screen::World || self.save.is_none() {
            return true;
        }
        self.leave_save();
        if self.menus.unsaved.is_none() {
            // The server is gone: a World left here would be polled once more before the window
            // ends, and that is an error.
            self.drop_world();
            return true;
        }
        // The World is closed all but for the write: Home says so.
        self.go_home();
        false
    }

    /// An error that the World cannot go on from. A server that has stopped (its thread
    /// panicked, #865) closes the World in order and goes Home, which says so
    /// ([`App::close_save`]); any other error ends the game. Whether the game is to end.
    pub(crate) fn play_failed(&mut self, error: Box<dyn Error>) -> bool {
        if self.is_play()
            && error.downcast_ref::<crate::world::Stopped>()
                == Some(&crate::world::Stopped::Disconnected)
        {
            eprintln!("{error}");
            self.go_home();
            return false;
        }
        self.error = Some(error);
        true
    }

    /// An error while a World loads: a game started at Home goes back there and says it.
    pub(crate) fn loading_failed(&mut self, message: String) -> Result<(), Box<dyn Error>> {
        if self.flight_run.is_some() || self.menu_test.is_some() {
            return Err(message.into());
        }
        eprintln!("{message}");
        self.go_home();
        self.menus.home.message = Some(message);
        Ok(())
    }

    /// Reads Home's Worlds again if they may have changed, and its pictures once none is still
    /// being written.
    fn refresh_home(&mut self) {
        // A World listed as busy is read again once its old writer has ended (#856).
        let freed = self.menus.home.worlds.iter().any(|world| {
            matches!(world.problem, Some(save::SaveError::Busy(_))) && !save::is_busy(&world.dir)
        });
        // A loading that was given up makes or closes its Save on its own thread. A read in the
        // middle of that can call the Save damaged, so read once more when it has ended (#856).
        let ended = self.loads.given_up_ended();
        if self.menus.stale || freed || ended {
            let before = self.menus.home.last().map(|world| world.dir.clone());
            self.read_worlds();
            self.menus.backdrop_stale |= std::mem::take(&mut self.menus.stale)
                || before.as_ref() != self.menus.home.last().map(|world| &world.dir);
        }
        // Only the pictures wait for the one that is being written: the list must not (#856).
        if !self.menus.backdrop_stale
            || self
                .writing_picture
                .as_ref()
                .is_some_and(|writing| !writing.is_finished())
        {
            return;
        }
        self.menus.backdrop_stale = false;
        let Some(root) = &self.menus.data_root else {
            return;
        };
        let pictures = self
            .menus
            .home
            .last()
            .map_or_else(Vec::new, |world| save::pictures_of(root, &world.id));
        let most = self
            .gui
            .as_ref()
            .map_or(2048, |gui| gui.ctx.input(|i| i.max_texture_side));
        self.menus.backdrop = Backdrop::load(pictures, most);
    }

    /// Reads Home's list of Worlds.
    fn read_worlds(&mut self) {
        let Some(root) = &self.menus.data_root else {
            self.menus.home.message = Some("There is no folder for Worlds on this machine.".into());
            return;
        };
        // While a Save waits to be written, its writer may be closing the database, which a read
        // would wait for. Home shows no Worlds then, and reads them after (#856).
        if self.menus.unsaved.is_some() {
            return;
        }
        match save::list(root) {
            Ok(worlds) => self.menus.home.worlds = worlds,
            Err(error) => {
                self.menus.home.worlds = Vec::new();
                self.menus.home.message = Some(format!("Cannot read the Worlds: {error}"));
            }
        }
    }

    /// Does what the player chose. Whether the game is to end.
    pub(crate) fn choose(&mut self, choice: Choice, still: bool) -> bool {
        match choice {
            Choice::Open(world) => {
                let planet = PlanetConfig {
                    seed: world.seed,
                    radius: world.radius,
                };
                self.wipe_to(Go::Enter(planet, Which::World(world.dir)), still);
            }
            Choice::Create {
                name,
                seed,
                radius_km,
            } => {
                let seed = seed::seed_from_text(&seed).unwrap_or_else(fresh_seed);
                let planet = PlanetConfig::from_km(seed, radius_km);
                self.wipe_to(Go::Enter(planet, Which::New(name)), still);
            }
            Choice::SaveAndQuit => self.wipe_to(Go::Home, still),
            Choice::CancelLoading => self.go_home(),
            Choice::Resume => {
                self.menus.panel = false;
                self.grab(true);
            }
            Choice::ReduceMotion(on) => self.set_reduce_motion(on),
            Choice::DebugWindow(on) => self.set_debug_window(on),
            Choice::Retry => {
                self.retry_unsaved();
            }
            Choice::Discard => {
                // Not a drop, which would try to write it all once more.
                if let Some(unsaved) = self.menus.unsaved.take() {
                    unsaved.save.discard();
                }
                self.menus.stale = true;
            }
            Choice::Quit => return true,
        }
        false
    }

    fn wipe_to(&mut self, go: Go, still: bool) {
        if let Some(go) = self.menus.wipe.start(go, still) {
            self.go(go);
        }
    }

    fn go(&mut self, go: Go) {
        match go {
            Go::Enter(planet, which) => self.enter(planet, which),
            Go::Home => self.go_home(),
        }
    }

    fn set_reduce_motion(&mut self, on: bool) {
        self.settings.reduce_motion = on;
        if let Some(gui) = &self.gui {
            menu::motion::set_reduce_motion(&gui.ctx, on);
        }
        self.save_settings();
    }

    fn set_debug_window(&mut self, on: bool) {
        self.settings.debug_window = on;
        self.save_settings();
    }

    fn save_settings(&self) {
        if let Some(path) = &self.settings_path
            && let Err(e) = self.settings.save(path)
        {
            eprintln!("warning: cannot save {}: {e}", path.display());
        }
    }

    /// Whether the game is being played: not a flythrough, and not the menus' test page.
    pub(crate) fn is_play(&self) -> bool {
        self.flight_run.is_none() && self.menu_test.is_none()
    }

    /// What F1 does. In play it changes the Debug window setting, which is kept; elsewhere it
    /// shows and hides for this run only.
    pub(crate) fn toggle_overlay(&mut self) {
        if let Some(flying) = &mut self.flying {
            // A flythrough's UI is all of it or none (the hotbar too).
            flying.hide_ui = !flying.hide_ui;
        } else if !self.is_play() {
            if let Some(gui) = &mut self.gui {
                gui.visible = !gui.visible;
            }
        } else if self.menus.screen == Screen::World {
            self.set_debug_window(!self.settings.debug_window);
        }
    }

    /// Opens the panel in a World, which lets the mouse go.
    pub(crate) fn open_panel(&mut self) {
        self.grab(false);
        // Keys that are down are let go: their release may go to the panel.
        self.fly = self.fly.released();
        // The panel must not take the same Esc as its own.
        if let Some(gui) = &mut self.gui {
            gui.state.egui_input_mut().events.retain(|event| {
                !matches!(
                    event,
                    egui::Event::Key {
                        key: egui::Key::Escape,
                        ..
                    }
                )
            });
        }
        self.menus.panel = true;
        self.request_save_checkpoint();
    }

    /// What the menus do before a frame is drawn: the wipe moves on, `seconds` after the last
    /// frame, and Home reads what it has to.
    pub(crate) fn step_menus(&mut self, seconds: f32) {
        if let Some(go) = self.menus.wipe.step(seconds) {
            self.go(go);
        }
        if self.menus.screen == Screen::Home {
            self.refresh_home();
        }
        if self
            .menus
            .warning
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() > WARNING_STAYS)
        {
            self.menus.warning = None;
        }
    }

    /// Draws the menus in this frame's egui pass, and gives the choice made.
    pub(crate) fn draw_menus(
        menus: &mut Menus,
        ctx: &egui::Context,
        loading: bool,
        debug_window: bool,
    ) -> Option<Choice> {
        let wiping = menus.wipe.is_up();
        let mut choice = None;
        let window = ctx.content_rect();
        if menus.screen == Screen::Home {
            egui::Area::new(egui::Id::unique("home"))
                .order(egui::Order::Middle)
                .fixed_pos(window.min)
                .fade_in(false)
                .show(ctx, |ui| {
                    ui.set_min_size(window.size());
                    menus.backdrop.show(ui);
                    let view = home::View {
                        debug_window,
                        now: SystemTime::now(),
                        reduce_motion: menu::motion::reduce_motion(ui.ctx()),
                        picture: menus.backdrop.newest(),
                        fresh_seed: fresh_seed(),
                        unsaved: menus.unsaved.as_ref().map(|unsaved| unsaved.why.as_str()),
                        // A writer that panicked took what it held with it: trying again could
                        // only fail the same way (#865).
                        can_retry: menus
                            .unsaved
                            .as_ref()
                            .is_some_and(|unsaved| !unsaved.save.writer_panicked()),
                    };
                    choice = menus.home.show(ui, &view);
                });
        } else if loading {
            // A flythrough's and the test page's loading has no way back: they never get here.
            egui::Area::new(egui::Id::unique("leave-loading"))
                .order(egui::Order::Foreground)
                .fixed_pos(window.min)
                .fade_in(false)
                .show(ctx, |ui| {
                    ui.set_min_size(window.size());
                    choice = home::leave_loading(ui);
                });
        } else if menus.panel {
            // The dimming lies under the F1 panel, which stays clickable.
            ctx.layer_painter(egui::LayerId::background()).rect_filled(
                window,
                0.0,
                egui::Color32::from_black_alpha(110),
            );
            let size = home::IN_WORLD * menu::theme::unit(ctx);
            egui::Area::new(egui::Id::unique("in-world"))
                .order(egui::Order::Middle)
                .fixed_pos(window.center() - size / 2.0)
                .fade_in(false)
                .show(ctx, |ui| {
                    ui.set_min_size(size);
                    choice = home::in_world(ui);
                });
        }
        if let (Screen::World, Some(warning)) = (menus.screen, menus.world_warning()) {
            let s = menu::theme::unit(ctx);
            egui::Area::new(egui::Id::unique("save-warning"))
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_TOP, [0.0, 16.0 * s])
                .interactable(false)
                .show(ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.colored_label(menu::theme::DANGER, warning);
                    });
                });
        }
        menus.wipe.paint(ctx);
        // Nothing is chosen under the blocks.
        choice.filter(|_| !wiping)
    }
}

#[cfg(test)]
mod tests;
