//! Moving between Home and a World, with a real Planet, server and Save, and no window: nothing
//! here can lose a player's World, which is why the tests are this long (#832).

use std::path::{Path, PathBuf};

use rusqlite::Connection;

use super::*;
use crate::settings::GroundSetting;

/// A data folder of the test's own: a test never touches a player's Saves.
fn data_root(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "bhayanak-client-flow-{}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The game at Home, with no window and no GPU.
fn at_home(root: &Path) -> App {
    let mut app = App::new(None, PlanetConfig::pinned(), None, Screen::Home);
    app.settings = Settings::default();
    app.settings.ground = GroundSetting::of(GroundChoice::Processor);
    app.settings_path = None;
    app.menus.data_root = Some(root.to_path_buf());
    app
}

fn new_world(name: &str) -> Which {
    Which::New(name.into())
}

/// Polls, as the frames of the loading screen do, until the World is there.
fn wait_for_the_world(app: &mut App) {
    let began = Instant::now();
    while app.loading.is_some() {
        app.poll_loading().expect("loading");
        assert!(
            began.elapsed() < Duration::from_secs(600),
            "the World never loaded"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(app.world.is_some(), "{:?}", app.menus.home.message);
}

/// One frame of play.
fn frame(app: &mut App) {
    std::thread::sleep(Duration::from_millis(16));
    app.walk(1.0 / 60.0).expect("walk");
    app.poll_server().expect("the server");
    // As the window's frames do. With no renderer this only brings the ground near into the
    // scene, which is what an Edit aims at.
    app.recentre().expect("the ground near");
}

/// Plays until the character has landed and stands still.
fn stand(app: &mut App) {
    let mut before = [f64::NAN; 3];
    let mut still = 0;
    for _ in 0..900 {
        frame(app);
        let feet = app
            .world
            .as_ref()
            .and_then(World::feet)
            .expect("a character");
        still = if (0..3).all(|a| (feet[a] - before[a]).abs() < 0.01) {
            still + 1
        } else {
            0
        };
        before = feet;
        if still == 30 {
            return;
        }
    }
    panic!("the character never stood still");
}

/// Digs the ground under the character.
fn dig(app: &mut App) {
    app.camera.turn(0.0, -std::f64::consts::PI);
    // The character can stand on ground that the scene does not draw finely yet.
    let began = Instant::now();
    let nothing = |app: &App| {
        let world = app.world.as_ref().expect("a World");
        world.aim(&app.camera, &app.editor.tool).is_none()
    };
    while nothing(app) {
        assert!(
            began.elapsed() < Duration::from_secs(300),
            "nothing to dig at under the character"
        );
        frame(app);
    }
    let made = |app: &App| app.world.as_ref().map(World::edits_made);
    let before = made(app);
    app.edit().expect("the Edit");
    assert_eq!(made(app), before.map(|n| n + 1), "the Dig was refused");
}

/// What is on disk in the Save at `dir`.
fn on_disk(dir: &Path) -> save::LoadedSave {
    let mut opened = save::open(dir).expect("the Save opens");
    opened.save.finish().expect("the Save closes");
    opened.loaded
}

fn the_world_dir(app: &App) -> PathBuf {
    app.menus.world_dir.clone().expect("the World has a Save")
}

#[test]
fn the_game_starts_at_home_unless_it_is_told_which_planet() {
    assert_eq!(start_screen(false, false, false), Screen::Home);
    for (flight, menu_test, named) in [
        (true, false, false),
        (false, true, false),
        (false, false, true),
    ] {
        assert_eq!(start_screen(flight, menu_test, named), Screen::World);
    }
}

#[test]
fn a_game_at_home_loads_no_planet_and_opens_no_save() {
    let root = data_root("home");
    let mut app = at_home(&root);
    app.step_menus(0.016);
    assert!(app.loading.is_none() && app.world.is_none() && app.save.is_none());
    assert!(save::list(&root).unwrap().is_empty());
    // And it closes at once.
    assert!(app.close_requested());
}

#[test]
fn closing_the_window_right_after_an_edit_keeps_the_edit() {
    let root = data_root("close");
    let mut app = at_home(&root);
    app.enter(PlanetConfig::pinned(), new_world("Close"));
    wait_for_the_world(&mut app);
    let dir = the_world_dir(&app);
    stand(&mut app);
    // No frame between the Edit and the close: the server has not had a tick to take it in.
    dig(&mut app);
    assert!(app.close_requested());
    // The window's loop polls once more before it ends (`about_to_wait`): no error comes of it.
    assert!(app.poll_loading().and_then(|()| app.poll_server()).is_ok());
    assert!(app.world.is_none() && app.error.is_none());
    let saved = on_disk(&dir);
    assert_eq!(saved.last_seq, 1);
    assert!(!saved.bricks.is_empty() || !saved.journal.is_empty());
}

#[test]
fn a_world_left_and_opened_again_at_once_has_its_edits_and_goes_on_from_them() {
    let root = data_root("again");
    let mut app = at_home(&root);
    let planet = PlanetConfig::pinned();
    app.enter(planet, new_world("Again"));
    wait_for_the_world(&mut app);
    let dir = the_world_dir(&app);
    stand(&mut app);
    dig(&mut app);
    app.go_home();
    assert_eq!(app.menus.screen, Screen::Home);
    assert!(app.world.is_none() && app.server.is_none() && app.save.is_none());
    assert!(app.menus.unsaved.is_none());

    // Opened, left in the middle of loading, and opened again, without a pause.
    app.enter(planet, Which::World(dir.clone()));
    app.go_home();
    assert!(app.loading.is_none() && app.save.is_none());
    app.enter(planet, Which::World(dir.clone()));
    wait_for_the_world(&mut app);
    assert_eq!(the_world_dir(&app), dir);
    assert_eq!(save::list(&root).unwrap().len(), 1);
    stand(&mut app);
    dig(&mut app);
    app.go_home();
    // The second Edit is numbered after the first: the server started from what the first left.
    assert_eq!(on_disk(&dir).last_seq, 2);
}

#[test]
fn quitting_while_a_new_world_loads_leaves_no_save_behind() {
    let root = data_root("mid-load");
    let mut app = at_home(&root);
    app.enter(PlanetConfig::pinned(), new_world("Never"));
    app.go_home();
    assert_eq!(app.menus.screen, Screen::Home);
    app.loads.join();
    app.poll_loading().unwrap();
    assert!(app.world.is_none() && app.save.is_none());
    assert!(save::list(&root).unwrap().is_empty());
}

#[test]
fn a_loading_that_was_given_up_makes_no_save() {
    let root = data_root("given-up");
    let stop = Stop::default();
    stop.cancel.store(true, Ordering::SeqCst);
    let launch = SaveLaunch {
        data_root: Some(root.clone()),
        settings: String::new(),
        which: new_world("Never"),
    };
    let loaded = load_planet_for(
        None,
        PlanetConfig::pinned(),
        None,
        Some(launch),
        false,
        &stop,
    );
    assert!(loaded.is_err());
    assert!(save::list(&root).unwrap().is_empty());
}

#[test]
fn a_loading_waits_for_the_one_before_it() {
    let mut loads = Loads::default();
    let (started, has_started) = mpsc::channel();
    let (go_on, may_go_on) = mpsc::channel::<()>();
    let first = loads.start(move |stop| {
        started.send(()).unwrap();
        may_go_on.recv().unwrap();
        stop.check()
    });
    has_started.recv().unwrap();
    let second = loads.start(|_| Ok("second"));
    let third = loads.start(|_| Ok("third"));
    std::thread::sleep(Duration::from_millis(100));
    assert!(third.try_recv().is_err(), "it did not wait for the first");
    go_on.send(()).unwrap();
    assert_eq!(third.recv(), Ok(Ok("third")));
    // The first was told to stop, and the second never ran.
    assert!(first.recv().unwrap().is_err());
    assert!(second.recv().is_err());
    loads.end();
}

/// Makes every write of the Journal and of the clock fail, as a full disk would.
fn break_writes(database: &Path) {
    Connection::open(database)
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER broken_journal BEFORE INSERT ON journal \
             BEGIN SELECT RAISE(ABORT, 'no space left'); END; \
             CREATE TRIGGER broken_clock BEFORE INSERT ON clock \
             BEGIN SELECT RAISE(ABORT, 'no space left'); END;",
        )
        .unwrap();
}

/// Mends it in one step, and hands back the connection: closing it takes time, which a test that
/// races the writer's own retry must not spend.
fn mend_writes(database: &Path) -> Connection {
    let connection = Connection::open(database).unwrap();
    connection
        .execute_batch(
            "BEGIN IMMEDIATE; DROP TRIGGER broken_journal; DROP TRIGGER broken_clock; COMMIT;",
        )
        .unwrap();
    connection
}

/// One frame of the menus with `events`, and what was chosen.
fn menu_frame(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> Option<Choice> {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1280.0, 720.0),
        )),
        focused: true,
        events,
        ..Default::default()
    };
    let mut choice = None;
    let mut output = ctx.run_pass(input, |ctx| {
        choice = App::draw_menus(&mut app.menus, ctx, false, app.settings.debug_window)
            .or(choice.take());
    });
    output.textures_delta.clear();
    choice
}

#[test]
fn a_world_that_cannot_be_saved_is_kept_and_the_screen_says_so() {
    let root = data_root("full-disk");
    let mut app = at_home(&root);
    let planet = PlanetConfig::pinned();
    app.enter(planet, new_world("Full"));
    wait_for_the_world(&mut app);
    let dir = the_world_dir(&app);
    stand(&mut app);
    let database = app.save.as_ref().unwrap().database().to_path_buf();
    break_writes(&database);
    dig(&mut app);
    app.go_home();
    assert!(app.menus.unsaved.is_some(), "the Save that failed is kept");

    // Home says so, and its first choice is to try again.
    let ctx = egui::Context::default();
    menu::theme::install_fonts(&ctx);
    for _ in 0..3 {
        menu_frame(&mut app, &ctx, vec![]);
    }
    let enter = egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    assert_eq!(menu_frame(&mut app, &ctx, vec![enter]), Some(Choice::Retry));

    // No other World is opened, and the window does not close.
    app.enter(planet, new_world("Other"));
    assert!(app.loading.is_none());
    assert_eq!(app.menus.screen, Screen::Home);
    assert!(!app.close_requested());
    assert!(!app.retry_unsaved());
    assert_eq!(save::list(&root).unwrap().len(), 1);

    mend_writes(&database);
    assert!(app.close_requested(), "written now, so the game may end");
    assert!(app.menus.unsaved.is_none());
    let saved = on_disk(&dir);
    assert_eq!(saved.last_seq, 1);
    assert_eq!(saved.journal.len(), 1);
}

#[test]
fn losing_the_changes_writes_none_of_them_and_the_world_opens_again() {
    let root = data_root("lose");
    let mut app = at_home(&root);
    let planet = PlanetConfig::pinned();
    app.enter(planet, new_world("Lose"));
    wait_for_the_world(&mut app);
    let dir = the_world_dir(&app);
    stand(&mut app);
    let database = app.save.as_ref().unwrap().database().to_path_buf();
    break_writes(&database);
    dig(&mut app);
    app.go_home();
    assert!(app.menus.unsaved.is_some());
    // The disk is well again before the player chooses: still nothing more is written.
    let mended = mend_writes(&database);
    assert!(!app.choose(Choice::Discard, true));
    drop(mended);
    assert!(app.menus.unsaved.is_none());
    app.enter(planet, Which::World(dir.clone()));
    wait_for_the_world(&mut app);
    app.go_home();
    let saved = on_disk(&dir);
    assert_eq!(saved.last_seq, 0);
    assert!(saved.journal.is_empty() && saved.bricks.is_empty());
}

#[test]
fn a_change_of_planet_whose_save_cannot_be_written_goes_home_and_keeps_it() {
    let root = data_root("change");
    let mut app = at_home(&root);
    let planet = PlanetConfig::pinned();
    app.enter(planet, new_world("Change"));
    wait_for_the_world(&mut app);
    let dir = the_world_dir(&app);
    stand(&mut app);
    let database = app.save.as_ref().unwrap().database().to_path_buf();
    break_writes(&database);
    dig(&mut app);
    app.start_planet(PlanetConfig {
        seed: planet.seed.wrapping_add(1),
        ..planet
    });
    assert_eq!(app.menus.screen, Screen::Home);
    assert!(app.loading.is_none() && app.world.is_none());
    assert!(app.menus.unsaved.is_some());
    assert_eq!(save::list(&root).unwrap().len(), 1, "no Save of the other");
    mend_writes(&database);
    assert!(app.retry_unsaved());
    assert_eq!(on_disk(&dir).last_seq, 1);
}

#[test]
fn a_world_whose_old_writer_has_not_ended_is_busy_until_it_has_and_can_then_be_opened() {
    let root = data_root("busy");
    let planet = PlanetConfig::pinned();
    let bodies = [save::BodyRecord {
        body: net::BodyId::HOME,
        kind: "planet".into(),
        numbers: String::new(),
        radius: planet.radius,
        map_size: 1,
    }];
    let meta = |id: &str| save::Meta::new(id, "Slow", planet.seed, "");
    let mut save = save::create_new(&root, meta, &bodies).expect("a Save");
    let dir = save.database().parent().expect("its folder").to_path_buf();
    // The writer does not end until the test says so, however fast the disk is.
    let release = save.hold_writer_end();
    // A disk that does not take the close, which writes the players and the clock.
    let lock = Connection::open(save.database()).unwrap();
    lock.execute_batch("BEGIN IMMEDIATE").unwrap();
    save.set_close_wait(Duration::from_millis(100));
    assert!(save.finish().is_err(), "the disk is held");

    // While the Save waits to be written, Home does not read the Worlds.
    let mut app = at_home(&root);
    app.menus.unsaved = Some(Unsaved {
        save,
        why: "slow".into(),
    });
    app.step_menus(0.016);
    assert!(app.menus.home.worlds.is_empty());

    // A picture is still being written: only the pictures wait for it, not the list.
    let (written, being_written) = mpsc::channel::<()>();
    app.writing_picture = Some(crate::pictures::Writing::held(std::thread::spawn(
        move || {
            let _ = being_written.recv();
        },
    )));

    // The player gives the changes up: the World is there, busy, and cannot be chosen.
    assert!(!app.choose(Choice::Discard, true));
    for _ in 0..3 {
        app.step_menus(0.016);
    }
    let listed = &app.menus.home.worlds;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name, "Slow");
    assert!(
        matches!(listed[0].problem, Some(save::SaveError::Busy(_))),
        "{:?}",
        listed[0].problem
    );
    assert!(app.menus.home.last().is_none(), "no Continue");

    // The disk answers and the writer ends. The frames of Home alone bring the World back.
    drop(written);
    drop(lock);
    drop(release);
    let began = Instant::now();
    while app.menus.home.last().is_none() {
        assert!(
            began.elapsed() < Duration::from_secs(60),
            "still busy: {:?}",
            app.menus.home.worlds
        );
        std::thread::sleep(Duration::from_millis(10));
        app.step_menus(0.016);
    }
    assert_eq!(app.menus.home.last().map(|world| &world.dir), Some(&dir));
    assert!(save::open(&dir).is_ok());
}

/// A loading that is given up makes or closes its Save on its own thread, and Home may read the
/// Worlds in the middle of that: it reads them once more when the thread has ended (#856).
#[test]
fn home_reads_the_worlds_again_when_a_given_up_loading_has_ended() {
    let root = data_root("given-up-ends");
    let mut app = at_home(&root);
    let (started, has_started) = mpsc::channel();
    let (go_on, may_go_on) = mpsc::channel::<()>();
    let _result = app.loads.start(move |stop| {
        started.send(()).unwrap();
        may_go_on.recv().unwrap();
        stop.check()
    });
    has_started.recv().unwrap();
    app.loads.give_up();
    app.step_menus(0.016);

    // Stands for the Save that the thread had in its hands.
    let meta = |id: &str| save::Meta::new(id, "Late", 7, "");
    save::create_new(&root, meta, &[])
        .expect("a Save")
        .finish()
        .expect("it closes");
    app.step_menus(0.016);
    assert!(app.menus.home.worlds.is_empty(), "not read at every frame");

    go_on.send(()).unwrap();
    let began = Instant::now();
    while app.menus.home.worlds.is_empty() {
        assert!(began.elapsed() < Duration::from_secs(60), "not read again");
        std::thread::sleep(Duration::from_millis(1));
        app.step_menus(0.016);
    }
}

/// Plays until the server has answered every Edit, and so has handed each to the Save's writer.
fn answered(app: &mut App) {
    let began = Instant::now();
    while app.world.as_ref().expect("a World").pending_edits() > 0 {
        assert!(began.elapsed() < Duration::from_secs(60), "no answer");
        frame(app);
    }
}

/// The game is at Home, says that the server stopped, and the Edit is in the Save (#865).
fn assert_closed_after_a_server_panic(app: &App, dir: &Path) {
    assert!(app.world.is_none() && app.server.is_none() && app.save.is_none());
    assert!(app.error.is_none() && app.menus.unsaved.is_none());
    assert_eq!(
        app.menus.home.message,
        Some(server_stopped(true)),
        "Home says what happened"
    );
    let saved = on_disk(dir);
    assert_eq!(saved.last_seq, 1);
    assert!(!saved.bricks.is_empty() || !saved.journal.is_empty());
}

#[test]
fn a_server_thread_that_panics_in_play_goes_home_and_keeps_the_edits() {
    let root = data_root("server-panic");
    let mut app = at_home(&root);
    app.enter(PlanetConfig::pinned(), new_world("Server"));
    wait_for_the_world(&mut app);
    let dir = the_world_dir(&app);
    stand(&mut app);
    dig(&mut app);
    answered(&mut app);
    app.server.as_ref().expect("a server").panic_thread();
    // The next poll hears of it, and the game goes on.
    let error = app.poll_server().expect_err("the server is gone");
    assert!(!app.play_failed(error), "the game does not end");
    assert_eq!(app.menus.screen, Screen::Home);
    assert_closed_after_a_server_panic(&app, &dir);
}

#[test]
fn leaving_a_world_whose_server_thread_panicked_does_not_panic() {
    let root = data_root("server-panic-close");
    let mut app = at_home(&root);
    app.enter(PlanetConfig::pinned(), new_world("Closing"));
    wait_for_the_world(&mut app);
    let dir = the_world_dir(&app);
    stand(&mut app);
    dig(&mut app);
    answered(&mut app);
    app.server.as_ref().expect("a server").panic_thread();
    // Closed before any poll has heard of it.
    assert!(app.close_requested());
    assert!(app.poll_loading().and_then(|()| app.poll_server()).is_ok());
    assert_closed_after_a_server_panic(&app, &dir);
}

#[test]
fn a_save_writer_that_panics_is_warned_of_in_play_and_not_tried_again() {
    let root = data_root("writer-panic");
    let mut app = at_home(&root);
    app.enter(PlanetConfig::pinned(), new_world("Writer"));
    wait_for_the_world(&mut app);
    let dir = the_world_dir(&app);
    stand(&mut app);
    dig(&mut app);
    answered(&mut app);
    let save = app.save.as_ref().expect("a Save");
    save.flush().expect("the Journal is written");
    save.panic_writer();
    assert_eq!(app.menus.world_warning(), None);
    // As the window's loop does, which looks once a second.
    std::thread::sleep(Duration::from_millis(1100));
    app.sync_save(false);
    let warning = app.menus.world_warning().expect("a warning in play");
    assert!(warning.contains("no longer saved"), "{warning}");
    // It stays, and the game goes on.
    frame(&mut app);
    app.sync_save(true);
    app.step_menus(60.0);
    assert_eq!(app.menus.world_warning(), Some(warning));

    app.go_home();
    assert!(app.menus.unsaved.is_some(), "the World was not saved");
    assert_eq!(app.menus.world_warning(), None);
    // Trying again is not offered: the one button that Enter can press gives the World up.
    let ctx = egui::Context::default();
    menu::theme::install_fonts(&ctx);
    for _ in 0..3 {
        menu_frame(&mut app, &ctx, vec![]);
    }
    let enter = egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    assert_eq!(
        menu_frame(&mut app, &ctx, vec![enter]),
        Some(Choice::Discard)
    );
    // Closing the window does not take the choice away from the player, and does not panic.
    assert!(!app.close_requested());
    assert!(app.menus.unsaved.is_some());
    assert!(!app.choose(Choice::Discard, true));
    assert!(app.menus.unsaved.is_none());
    assert!(app.close_requested());
    let saved = on_disk(&dir);
    assert_eq!(saved.last_seq, 1);
    assert_eq!(saved.journal.len(), 1);
}

#[test]
fn the_game_does_not_end_while_a_save_is_being_made() {
    let mut loads = Loads::default();
    let (making, is_making) = mpsc::channel();
    let made = Arc::new(AtomicBool::new(false));
    let done = Arc::clone(&made);
    let _result = loads.start(move |stop| {
        let _gate = stop.gate.lock().unwrap();
        making.send(()).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        done.store(true, Ordering::SeqCst);
        Ok(())
    });
    is_making.recv().unwrap();
    loads.end();
    assert!(made.load(Ordering::SeqCst));
}

#[test]
fn a_world_with_no_folder_to_be_saved_in_says_so_for_as_long_as_it_is_up() {
    let mut app = at_home(&data_root("no-folder"));
    app.menus.data_root = None;
    app.enter(PlanetConfig::pinned(), new_world("Unkept"));
    app.step_menus(60.0);
    let warning = app.menus.world_warning().expect("a warning");
    assert!(warning.contains("not being saved"), "{warning}");
    app.go_home();
    assert_eq!(app.menus.world_warning(), None);
    app.loads.join();
}

/// A figure of this process from `/proc`, such as `VmRSS:` (KiB) or `Threads:`.
#[cfg(target_os = "linux")]
fn of_this_process(name: &str) -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find_map(|line| line.strip_prefix(name));
    let number = line.and_then(|rest| rest.split_whitespace().next());
    number.and_then(|n| n.parse().ok()).expect("a figure")
}

/// Memory and threads after each of many Worlds opened and left. Without a GPU, so the buffers on
/// it are not measured. Run it on its own:
/// `cargo nextest run -p client --run-ignored only many_worlds --no-capture`
#[cfg(target_os = "linux")]
#[test]
#[ignore = "a measurement: loads the Planet many times"]
fn many_worlds_opened_and_left_come_back_to_the_same_memory() {
    const CYCLES: usize = 12;
    let root = data_root("cycles");
    let mut app = at_home(&root);
    let planet = PlanetConfig::pinned();
    let mut which = new_world("Cycles");
    let mut after = Vec::new();
    for cycle in 0..CYCLES {
        app.enter(planet, which);
        wait_for_the_world(&mut app);
        which = Which::World(the_world_dir(&app));
        for _ in 0..60 {
            frame(&mut app);
        }
        app.go_home();
        app.loads.join();
        // The threads that were told to end, end.
        std::thread::sleep(Duration::from_millis(500));
        let now = (of_this_process("VmRSS:"), of_this_process("Threads:"));
        eprintln!("cycle {cycle}: {} MiB, {} threads", now.0 / 1024, now.1);
        after.push(now);
    }
    // The first cycle makes the pools and the allocator's arenas.
    let (early, last) = (after[1], after[CYCLES - 1]);
    assert!(last.1 <= early.1, "threads are left behind: {after:?}");
    assert!(
        last.0 <= early.0 + early.0 / 5,
        "memory grows with each World: {after:?}"
    );
}
