use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use brick_store::{Brick, BrickCoord, BrickStore, Material, VoxelCoord};
use net::{Alignment, BodyId, Brush, ClientEnd, ClientMessage, EditMode, EditOp, Shape};
use rusqlite::Connection;
use save::{BodyRecord, Meta, Save, SaveError, apply_to_store, apply_to_store_collect};
use sim::persist::{CameraMode, PlayerRecord};
use sim::{Server, WorldClock};

const STONE: Material = Material(7);

fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "bhayanak-save-{}-{}-{}",
        std::process::id(),
        name,
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A small solid world of stone bricks around the origin, the fixture the server tests use.
fn stone_world() -> BrickStore {
    let mut store = BrickStore::new();
    for x in -3..=2 {
        for y in -3..=2 {
            for z in -3..=2 {
                store.insert(BrickCoord([x, y, z]), Brick::solid(STONE));
            }
        }
    }
    store
}

fn test_meta(id: &str) -> Meta {
    Meta::new(id, "Test Save", 0xB4A7_A9AC, "settings")
}

fn test_bodies() -> Vec<BodyRecord> {
    vec![BodyRecord {
        body: BodyId::HOME,
        kind: "planet".to_string(),
        numbers: String::new(),
        radius: 1000,
        map_size: 4096,
    }]
}

fn test_player() -> PlayerRecord {
    PlayerRecord {
        body: BodyId::HOME,
        position: [1.0, 2.0, 3.0],
        yaw: 0.5,
        pitch: -0.25,
        roll: 0.125,
        fly: true,
        tool: EditMode::Place,
        shape: Shape::Cylinder,
        radius: 7,
        alignment: Alignment::World,
        material: Material(7),
        camera_mode: CameraMode::Noclip,
    }
}

fn stand() -> ClientMessage {
    ClientMessage::Spawn {
        spawn: 1,
        position: [0.0; 3],
    }
}

fn dig_sphere(centre: [i32; 3], radius: u16) -> ClientMessage {
    ClientMessage::Edit {
        client_seq: 0,
        op: EditOp::dig_sphere(VoxelCoord(centre), radius),
    }
}

fn place_sphere(centre: [i32; 3], radius: u16) -> ClientMessage {
    ClientMessage::Edit {
        client_seq: 0,
        op: EditOp {
            body: BodyId::HOME,
            mode: EditMode::Place,
            brush: Brush {
                shape: Shape::Sphere,
                radius,
            },
            centre: VoxelCoord(centre),
            material: STONE,
            alignment: Alignment::Local,
            rotation: 0,
        },
    }
}

fn dig_cube(centre: [i32; 3], radius: u16) -> ClientMessage {
    ClientMessage::Edit {
        client_seq: 0,
        op: EditOp {
            body: BodyId::HOME,
            mode: EditMode::Dig,
            brush: Brush {
                shape: Shape::Cube,
                radius,
            },
            centre: VoxelCoord(centre),
            material: Material(0),
            alignment: Alignment::Local,
            rotation: 0,
        },
    }
}

struct Live {
    server: Server,
    client: ClientEnd,
    end: net::ServerEnd,
}

impl Live {
    fn start(store: BrickStore, save: &Save, global_seq: u64, diverged: Vec<BrickCoord>) -> Self {
        Self::start_with_checkpoint_ticks(store, save, global_seq, diverged, None)
    }

    fn start_with_checkpoint_ticks(
        store: BrickStore,
        save: &Save,
        global_seq: u64,
        diverged: Vec<BrickCoord>,
        checkpoint_ticks: Option<u64>,
    ) -> Self {
        let (client, end) = net::loopback();
        let mut server = Server::new(store, [0.0; 3])
            .without_dig_timing()
            .with_save(save.sender())
            .with_global_seq(global_seq)
            .with_diverged(diverged);
        if let Some(ticks) = checkpoint_ticks {
            server = server.with_checkpoint_ticks(ticks);
        }
        client.send(stand()).unwrap();
        server.tick(std::slice::from_ref(&end));
        Self {
            server,
            client,
            end,
        }
    }

    fn send(&mut self, message: ClientMessage) {
        self.client.send(message).unwrap();
        self.server.tick(std::slice::from_ref(&self.end));
        while self.client.try_recv().is_ok() {}
    }

    fn checkpoint(&mut self) {
        self.server.request_checkpoint();
        let mut guard = 0;
        while self.server.checkpoint_pending() {
            self.server.tick(std::slice::from_ref(&self.end));
            guard += 1;
            assert!(guard < 10_000, "checkpoint did not finish");
        }
    }
}

#[test]
fn edits_persist_across_restart_and_journal_replays_to_the_same_fingerprint() {
    let root = scratch("restart");
    let dir = root.join("save");
    let save = save::create(&dir, &test_meta("test"), &test_bodies()).unwrap();
    let base = stone_world();
    let mut live = Live::start(base.clone(), &save, 0, Vec::new());
    live.send(dig_sphere([3, 3, 3], 2));
    assert!(live.server.store().get(VoxelCoord([3, 3, 3])).is_none());
    let first_hash = live.server.store().content_hash();
    save.flush().unwrap();
    let mut save = save;
    save.finish().unwrap();
    drop(live);

    // Restart from the Journal alone: no checkpoint bricks yet, one Journal entry.
    let opened = save::open(&dir).unwrap();
    assert_eq!(opened.loaded.journal.len(), 1);
    assert!(opened.loaded.bricks.is_empty());
    assert_eq!(opened.loaded.last_seq, 1);
    let mut replayed = base.clone();
    let diverged = apply_to_store_collect(&opened.loaded, &mut replayed).unwrap();
    assert_eq!(replayed.content_hash(), first_hash);
    assert!(!diverged.is_empty());

    // A second session edits after the reloaded Edit, continues the sequence, checkpoints, and
    // restarts from the checkpoint alone.
    let mut save = opened.save;
    let mut live = Live::start(replayed, &save, opened.loaded.last_seq, diverged);
    live.send(place_sphere([3, 3, 3], 2));
    assert!(live.server.store().get(VoxelCoord([3, 3, 3])).is_some());
    let second_hash = live.server.store().content_hash();
    live.checkpoint();
    save.flush().unwrap();
    save.finish().unwrap();
    drop(live);

    let opened = save::open(&dir).unwrap();
    assert!(
        opened.loaded.journal.is_empty(),
        "the checkpoint truncates the Journal"
    );
    assert!(!opened.loaded.bricks.is_empty());
    assert_eq!(opened.loaded.last_seq, 2);
    assert_eq!(
        opened.loaded.journal.len(),
        0,
        "all Edits are in the checkpoint's diverged bricks"
    );
    let mut from_checkpoint = base.clone();
    apply_to_store(&opened.loaded, &mut from_checkpoint).unwrap();
    assert_eq!(from_checkpoint.content_hash(), second_hash);

    // Replaying the same Save again gives the same fingerprint (determinism).
    let mut again = base;
    apply_to_store(&opened.loaded, &mut again).unwrap();
    assert_eq!(again.content_hash(), from_checkpoint.content_hash());
    drop(opened.save);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_journal_bytes_are_the_wire_codecs() {
    let root = scratch("codec");
    let dir = root.join("save");
    let save = save::create(&dir, &test_meta("test"), &test_bodies()).unwrap();
    let op = EditOp::dig_sphere(VoxelCoord([3, 3, 3]), 2);
    let mut live = Live::start(stone_world(), &save, 0, Vec::new());
    live.send(ClientMessage::Edit { client_seq: 0, op });
    save.flush().unwrap();
    let mut save = save;
    save.finish().unwrap();
    drop(live);

    let opened = save::open(&dir).unwrap();
    let entry = &opened.loaded.journal[0];
    assert_eq!(entry.seq, 1);
    assert_eq!(entry.body, BodyId::HOME);
    assert_eq!(entry.bytes, net::encode_journal_entry(1, &op).to_vec());
    assert_eq!(
        net::decode_journal_entry(&entry.bytes).unwrap(),
        (1, op),
        "net's decoder reads the stored Journal bytes"
    );
    drop(opened.save);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_server_checkpoints_automatically_on_its_tick_interval() {
    let root = scratch("auto");
    let dir = root.join("save");
    let save = save::create(&dir, &test_meta("test"), &test_bodies()).unwrap();
    let base = stone_world();
    let mut live = Live::start_with_checkpoint_ticks(base.clone(), &save, 0, Vec::new(), Some(2));
    let expected = {
        live.send(dig_sphere([3, 3, 3], 2));
        live.server.store().content_hash()
    };
    // The Edit was tick 2, when the server checkpoints by itself; the writer gets the checkpoint
    // as it handles the Flush behind it.
    save.flush().unwrap();
    let mut save = save;
    save.finish().unwrap();
    drop(live);

    let opened = save::open(&dir).unwrap();
    assert!(
        opened.loaded.journal.is_empty(),
        "the automatic checkpoint truncated the Journal"
    );
    assert!(!opened.loaded.bricks.is_empty());
    assert_eq!(opened.loaded.last_seq, 1);
    let mut store = base;
    apply_to_store(&opened.loaded, &mut store).unwrap();
    assert_eq!(store.content_hash(), expected);
    drop(opened.save);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_shutdown_checkpoint_writes_every_brick_through_the_last_edit_without_a_tick() {
    let root = scratch("shutdown");
    let dir = root.join("save");
    let save = save::create(&dir, &test_meta("test"), &test_bodies()).unwrap();
    let base = stone_world();
    let mut live = Live::start(base.clone(), &save, 0, Vec::new());
    live.send(dig_sphere([3, 3, 3], 2));
    live.send(place_sphere([3, 3, 3], 1));
    let expected = live.server.store().content_hash();
    live.server.checkpoint_now();
    let mut save = save;
    save.finish().unwrap();
    drop(live);

    let opened = save::open(&dir).unwrap();
    assert!(opened.loaded.journal.is_empty());
    assert_eq!(opened.loaded.last_seq, 2);
    let mut store = base;
    apply_to_store(&opened.loaded, &mut store).unwrap();
    assert_eq!(store.content_hash(), expected);
    drop(opened.save);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn every_edit_brick_and_player_record_carries_its_body_id() {
    let root = scratch("body");
    let dir = root.join("save");
    let save = save::create(&dir, &test_meta("test"), &test_bodies()).unwrap();
    let player = test_player();
    save.set_player(0, player).unwrap();
    save.set_clock(BodyId::HOME, 1234.5, 1800.0).unwrap();
    let mut live = Live::start(stone_world(), &save, 0, Vec::new());
    live.send(dig_sphere([3, 3, 3], 2));
    live.checkpoint();
    live.send(dig_sphere([1, 1, 1], 1));
    save.flush().unwrap();
    let mut save = save;
    save.finish().unwrap();
    drop(live);

    let opened = save::open(&dir).unwrap();
    let loaded = &opened.loaded;
    assert!(!loaded.bricks.is_empty());
    for brick in &loaded.bricks {
        assert_eq!(brick.body, BodyId::HOME);
    }
    assert_eq!(loaded.journal.len(), 1);
    assert_eq!(loaded.journal[0].seq, 2);
    assert_eq!(loaded.journal[0].body, BodyId::HOME);
    let (_, op) = net::decode_journal_entry(&loaded.journal[0].bytes).unwrap();
    assert_eq!(op.body, BodyId::HOME);
    assert_eq!(loaded.players, vec![(0u8, player)]);
    assert_eq!(loaded.players[0].1.body, BodyId::HOME);
    let clock = loaded.clock.as_ref().unwrap();
    assert_eq!(clock.body, BodyId::HOME);
    assert_eq!(clock.seconds, 1234.5);
    drop(opened.save);

    let conn = Connection::open(save::database_path(&dir)).unwrap();
    let bodies: Vec<i64> = conn
        .prepare("SELECT DISTINCT body FROM bricks ORDER BY body")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(bodies, vec![i64::from(BodyId::HOME.0)]);
    for table in ["journal", "players", "clock"] {
        let found: Vec<i64> = conn
            .prepare(&format!("SELECT DISTINCT body FROM {table}"))
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(found, vec![i64::from(BodyId::HOME.0)], "{table}");
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_world_clock_reads_the_same_after_a_stretch_with_nobody_playing() {
    let root = scratch("clock");
    let dir = root.join("save");
    let save = save::create(&dir, &test_meta("test"), &test_bodies()).unwrap();
    let clock = WorldClock::new(0.25, 1800.0).on_day(5);
    save.set_clock(
        BodyId::HOME,
        clock.absolute_seconds(),
        clock.day_length_seconds(),
    )
    .unwrap();
    save.set_player(0, test_player()).unwrap();
    let mut save = save;
    save.finish().unwrap();

    let opened = save::open(&dir).unwrap();
    let stored = opened.loaded.clock.clone().unwrap();
    assert_eq!(stored.body, BodyId::HOME);
    assert_eq!(stored.seconds, clock.absolute_seconds());
    let back = WorldClock::from_absolute_seconds(stored.seconds, stored.day_length);
    assert_eq!(back.day(), clock.day());
    assert!((back.time_of_day() - clock.time_of_day()).abs() < 1e-12);

    // Nobody is connected: the server ticks for two seconds and checkpoints. The clock does not
    // move, because the Save stores it and nothing advances it while nobody plays.
    let mut save = opened.save;
    let mut server = Server::new(stone_world(), [0.0; 3])
        .with_save(save.sender())
        .with_global_seq(opened.loaded.last_seq);
    for _ in 0..120 {
        server.tick(&[]);
    }
    server.request_checkpoint();
    while server.checkpoint_pending() {
        server.tick(&[]);
    }
    save.flush().unwrap();
    save.finish().unwrap();
    drop(server);

    let opened = save::open(&dir).unwrap();
    let after = opened.loaded.clock.clone().unwrap();
    assert_eq!(after.seconds, stored.seconds);
    assert_eq!(after.day_length, stored.day_length);
    assert_eq!(opened.loaded.players, vec![(0u8, test_player())]);
    drop(opened.save);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn damaged_journal_tail_drops_only_the_damaged_tail() {
    let root = scratch("damaged");
    let dir = root.join("save");
    let save = save::create(&dir, &test_meta("test"), &test_bodies()).unwrap();
    let mut live = Live::start(stone_world(), &save, 0, Vec::new());
    live.send(dig_sphere([3, 3, 3], 2));
    save.flush().unwrap();
    live.send(dig_sphere([1, 1, 1], 1));
    save.flush().unwrap();
    let mut save = save;
    save.finish().unwrap();
    drop(live);

    let conn = Connection::open(save::database_path(&dir)).unwrap();
    conn.execute("UPDATE journal SET bytes = x'00' WHERE seq = 2", [])
        .unwrap();
    drop(conn);

    let opened = save::open(&dir).unwrap();
    assert_eq!(opened.loaded.journal.len(), 1);
    assert_eq!(opened.loaded.journal[0].seq, 1);
    assert_eq!(opened.loaded.dropped_journal, 1);
    assert_eq!(opened.loaded.last_seq, 2, "the sequence does not go back");
    net::decode_journal_entry(&opened.loaded.journal[0].bytes).unwrap();
    drop(opened.save);

    let opened = save::open(&dir).unwrap();
    assert_eq!(opened.loaded.journal.len(), 1);
    assert_eq!(
        opened.loaded.dropped_journal, 0,
        "the damaged row was deleted"
    );
    drop(opened.save);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn wrong_schema_or_generator_version_is_a_clear_error_and_never_overwrites_the_file() {
    let wrong_generator = planet_gen::GENERATOR_VERSION + 1;
    let wrong_protocol = net::PROTOCOL_VERSION + 1;
    let cases = [
        (
            "schema_version",
            "99".to_string(),
            SaveError::SchemaVersion {
                found: 99,
                expected: save::SCHEMA_VERSION,
            },
        ),
        (
            "generator_version",
            wrong_generator.to_string(),
            SaveError::GeneratorVersion {
                found: wrong_generator,
                expected: planet_gen::GENERATOR_VERSION,
            },
        ),
        (
            "protocol_version",
            wrong_protocol.to_string(),
            SaveError::ProtocolVersion {
                found: wrong_protocol,
                expected: net::PROTOCOL_VERSION,
            },
        ),
    ];
    for (column, value, expected) in cases {
        let root = scratch(column);
        let dir = save::save_dir(&root, "test");
        let save = save::create(&dir, &test_meta("test"), &test_bodies()).unwrap();
        let mut save = save;
        save.finish().unwrap();
        let conn = Connection::open(save::database_path(&dir)).unwrap();
        conn.execute(
            &format!("UPDATE meta SET {column} = {value} WHERE id = 1"),
            [],
        )
        .unwrap();
        drop(conn);
        let before = fs::read(save::database_path(&dir)).unwrap();
        let error = match save::open(&dir) {
            Ok(_) => panic!("a wrong {column} must not open"),
            Err(error) => error,
        };
        assert_eq!(error, expected);
        let after = fs::read(save::database_path(&dir)).unwrap();
        assert_eq!(
            before, after,
            "the file is not touched for a wrong {column}"
        );
        // The game finds a Save by seed and radius; a matching Save of another version is an
        // error, not replaced by a new one.
        let found = match save::find_or_create(
            &root,
            0xB4A7_A9AC,
            1000,
            |id| Meta::new(id, "New", 0xB4A7_A9AC, "settings"),
            &test_bodies(),
        ) {
            Ok(_) => panic!("a wrong {column} must not be reused or replaced"),
            Err(error) => error,
        };
        assert_eq!(found, expected.clone());
        let folders: Vec<_> = fs::read_dir(save::saves_root(&root))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(folders, vec![std::ffi::OsString::from("test")]);
        assert_eq!(
            fs::read(save::database_path(&dir)).unwrap(),
            before,
            "finding the Save of a wrong {column} never overwrites it"
        );
        let _ = fs::remove_dir_all(&root);
    }
}

#[test]
fn a_failed_write_is_reported_and_the_earlier_save_survives() {
    let root = scratch("failed");
    let dir = root.join("save");
    let save = save::create(&dir, &test_meta("test"), &test_bodies()).unwrap();
    save.set_player(0, test_player()).unwrap();
    let mut live = Live::start(stone_world(), &save, 0, Vec::new());
    live.send(dig_sphere([3, 3, 3], 2));
    live.checkpoint();
    save.flush().unwrap();

    // A failed Journal flush is reported and the writer keeps the batch to retry.
    let conn = Connection::open(save::database_path(&dir)).unwrap();
    conn.execute(
        "CREATE TRIGGER no_journal BEFORE INSERT ON journal BEGIN SELECT RAISE(ABORT, 'full'); END",
        [],
    )
    .unwrap();
    live.send(dig_sphere([1, 1, 1], 1));
    assert!(save.flush().is_err());
    assert!(
        save.take_error()
            .unwrap_or_default()
            .contains("journal flush failed")
    );
    conn.execute("DROP TRIGGER no_journal", []).unwrap();
    save.flush().unwrap();

    // A failed checkpoint is reported too; the earlier checkpoint and the Journal survive.
    conn.execute(
        "CREATE TRIGGER no_bricks BEFORE INSERT ON bricks BEGIN SELECT RAISE(ABORT, 'full'); END",
        [],
    )
    .unwrap();
    live.checkpoint();
    save.flush().unwrap();
    assert!(
        save.take_error()
            .unwrap_or_default()
            .contains("checkpoint failed")
    );
    let expected_hash = live.server.store().content_hash();
    conn.execute("DROP TRIGGER no_bricks", []).unwrap();
    drop(conn);
    let mut save = save;
    save.finish().unwrap();
    drop(live);

    let opened = save::open(&dir).unwrap();
    let mut store = stone_world();
    apply_to_store(&opened.loaded, &mut store).unwrap();
    assert_eq!(store.content_hash(), expected_hash);
    assert_eq!(opened.loaded.players, vec![(0u8, test_player())]);
    drop(opened.save);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn checkpoint_steps_fit_the_tick_budget_and_costs_are_reported() {
    let root = scratch("cost");
    let dir = root.join("save");
    let save = save::create(&dir, &test_meta("test"), &test_bodies()).unwrap();
    let mut live = Live::start(stone_world(), &save, 0, Vec::new());
    live.send(dig_cube([0, 0, 0], 20));
    let costs = live.server.save_costs().clone();
    assert_eq!(costs.journal_appends, 1);
    let append_avg_us = costs.journal_append_nanos as f64 / 1000.0;
    let append_max_us = costs.journal_append_max_nanos as f64 / 1000.0;
    eprintln!(
        "SAVE REPORT server tick journal append: 1 call, {append_avg_us:.2} us, max {append_max_us:.2} us"
    );

    live.server.request_checkpoint();
    let budget = Duration::from_secs_f64(1.0 / f64::from(sim::TICK_RATE_HZ));
    let mut max_tick = Duration::ZERO;
    let mut ticks = 0u32;
    while live.server.checkpoint_pending() {
        let started = Instant::now();
        live.server.tick(std::slice::from_ref(&live.end));
        max_tick = max_tick.max(started.elapsed());
        ticks += 1;
        assert!(ticks < 100);
        while live.client.try_recv().is_ok() {}
    }
    let costs = live.server.save_costs().clone();
    assert!(
        costs.checkpoint_tick_max_nanos < budget.as_nanos() as u64,
        "a checkpoint tick's saving work took {} us, past the {:.2} ms tick budget",
        costs.checkpoint_tick_max_nanos as f64 / 1000.0,
        budget.as_secs_f64() * 1000.0
    );
    assert!(
        !live.server.checkpoint_pending() && ticks > 1,
        "the checkpoint should span several bounded ticks"
    );
    let checkpoint_avg_us =
        costs.checkpoint_tick_nanos as f64 / costs.checkpoint_ticks.max(1) as f64 / 1000.0;
    eprintln!(
        "SAVE REPORT server tick checkpoint: {} bricks over {} ticks, avg {:.2} us/tick, max {:.2} us (tick budget {:.2} ms), whole-tick max {:.2} us",
        costs.checkpoint_bricks,
        costs.checkpoint_ticks,
        checkpoint_avg_us,
        costs.checkpoint_tick_max_nanos as f64 / 1000.0,
        budget.as_secs_f64() * 1000.0,
        max_tick.as_secs_f64() * 1e6,
    );
    assert!(live.server.store().content_hash() != stone_world().content_hash());

    // The frame-thread side of saving: sending the player and clock records to the writer, and
    // requesting a checkpoint, are small channel/atomic operations (measured here on one thread).
    let started = Instant::now();
    for _ in 0..100 {
        save.set_player(0, test_player()).unwrap();
        save.set_clock(BodyId::HOME, 123.0, 1800.0).unwrap();
    }
    let frame_avg_us = started.elapsed().as_secs_f64() * 1e6 / 100.0;
    eprintln!("SAVE REPORT frame thread metadata sync: {frame_avg_us:.2} us/call");
    assert!(frame_avg_us < 1000.0);
    save.flush().unwrap();
    let mut save = save;
    save.finish().unwrap();
    drop(live);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn find_or_create_uses_a_folder_named_by_the_fixed_save_id_and_reuses_it() {
    let root = scratch("paths");
    let seed = 0xB4A7_A9ACu64;
    let opened = save::find_or_create(
        &root,
        seed,
        1000,
        |id| Meta::new(id, "Home", seed, "settings"),
        &test_bodies(),
    )
    .unwrap();
    assert!(opened.loaded.is_none());
    let db = opened.save.database().to_path_buf();
    let folder = db.parent().unwrap().to_path_buf();
    let conn = Connection::open(&db).unwrap();
    let id: String = conn
        .query_row("SELECT save_id FROM meta WHERE id = 1", [], |r| r.get(0))
        .unwrap();
    assert_eq!(folder.file_name().unwrap().to_string_lossy(), id);
    assert_eq!(
        folder,
        save::save_dir(&root, &id),
        "the Save folder is under the data folder's saves, named by its id"
    );
    drop(conn);
    let mut first = opened.save;
    first.finish().unwrap();

    let reopened = save::find_or_create(
        &root,
        seed,
        1000,
        |id| Meta::new(id, "Another", seed, "settings"),
        &test_bodies(),
    )
    .unwrap();
    assert!(reopened.loaded.is_some());
    assert_eq!(reopened.loaded.as_ref().unwrap().meta.save_id, id);
    assert_eq!(reopened.save.database(), db.as_path());
    let mut reopened_save = reopened.save;
    reopened_save.finish().unwrap();
    let _ = fs::remove_dir_all(&root);
}

/// Makes every write of the Journal and of the clocks fail, as a full or broken disk would, until
/// [`mend_writes`].
fn break_writes(save: &Save) {
    Connection::open(save.database())
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER broken_journal BEFORE INSERT ON journal \
             BEGIN SELECT RAISE(ABORT, 'no space left'); END; \
             CREATE TRIGGER broken_clock BEFORE INSERT ON clock \
             BEGIN SELECT RAISE(ABORT, 'no space left'); END;",
        )
        .unwrap();
}

fn mend_writes(save: &Save) {
    Connection::open(save.database())
        .unwrap()
        .execute_batch("DROP TRIGGER broken_journal; DROP TRIGGER broken_clock;")
        .unwrap();
}

/// A close that cannot write says so and keeps what it holds, so that it can be tried again (#832).
#[test]
fn a_failed_close_keeps_the_edits_and_a_second_close_writes_them() {
    let dir = scratch("failed-close").join("save");
    let mut save = save::create(&dir, &test_meta("closing"), &test_bodies()).unwrap();
    break_writes(&save);
    let op = EditOp::dig_sphere(VoxelCoord([1, 2, 3]), 2);
    save.sender()
        .send(sim::persist::SaveCommand::Append {
            body: BodyId::HOME,
            global_seq: 1,
            bytes: net::encode_journal_entry(1, &op).to_vec(),
        })
        .unwrap();
    save.set_clock(BodyId::HOME, 42.0, 1200.0).unwrap();
    save.set_player(0, test_player()).unwrap();

    let failed = save.finish().unwrap_err();
    assert!(failed.to_string().contains("no space left"), "{failed}");
    assert!(save.take_error().is_some(), "the failure is reported");
    assert!(save.finish().is_err(), "it still cannot write");

    mend_writes(&save);
    save.finish().unwrap();
    save.finish().unwrap();
    let loaded = save::open(&dir).unwrap().loaded;
    assert_eq!(loaded.journal.len(), 1, "the Edit was kept");
    assert_eq!(loaded.players, vec![(0, test_player())]);
    assert_eq!(loaded.clock.unwrap().seconds, 42.0);
}

/// Holds the database's write lock, so that the writer waits as on a disk that does not answer.
fn hold_the_disk(database: &Path) -> Connection {
    let lock = Connection::open(database).unwrap();
    lock.execute_batch("BEGIN IMMEDIATE").unwrap();
    lock
}

/// A Save with one Edit that its writer has not written yet.
fn with_an_unwritten_edit(dir: &Path) -> Save {
    let save = save::create(dir, &test_meta("slow"), &test_bodies()).unwrap();
    let op = EditOp::dig_sphere(VoxelCoord([1, 2, 3]), 2);
    save.sender()
        .send(sim::persist::SaveCommand::Append {
            body: BodyId::HOME,
            global_seq: 1,
            bytes: net::encode_journal_entry(1, &op).to_vec(),
        })
        .unwrap();
    save.set_clock(BodyId::HOME, 42.0, 1200.0).unwrap();
    save
}

/// A close that took too long and succeeded afterwards is not a failure when it is asked again
/// (#832).
#[test]
fn a_close_that_timed_out_and_then_went_through_succeeds_when_tried_again() {
    let dir = scratch("slow-close").join("save");
    let mut save = with_an_unwritten_edit(&dir);
    let lock = hold_the_disk(save.database());
    save.set_close_wait(Duration::from_millis(200));
    assert!(save.finish().is_err(), "the disk is held");
    save.set_close_wait(Duration::from_secs(30));
    let freed = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        drop(lock);
    });
    // Asked while the first close is still at it.
    save.finish().unwrap();
    save.finish().unwrap();
    freed.join().unwrap();
    assert_eq!(save::open(&dir).unwrap().loaded.journal.len(), 1);
}

/// A discarded Save writes nothing that was queued or half done, and is not opened again while its
/// writer is still there (#832).
#[test]
fn a_discarded_save_writes_nothing_and_is_not_opened_while_its_writer_is_stuck() {
    let dir = scratch("discard").join("save");
    let mut save = with_an_unwritten_edit(&dir);
    let lock = hold_the_disk(save.database());
    save.set_close_wait(Duration::from_millis(100));
    // One close in the writer's hands and another queued behind it.
    assert!(save.finish().is_err());
    assert!(save.finish().is_err());
    let began = Instant::now();
    save.discard();
    assert!(began.elapsed() < Duration::from_secs(1), "discard waited");
    assert!(
        matches!(save::open(&dir), Err(SaveError::Busy(_))),
        "the old writer still has the database"
    );
    // The disk answers, late: what the writer was writing is rolled back.
    drop(lock);
    let loaded = save::open(&dir).unwrap().loaded;
    assert!(loaded.journal.is_empty());
    assert_eq!(loaded.clock, None);
    assert_eq!(loaded.last_seq, 0);
}

/// The list does not read a Save whose old writer is still there: it says that it is busy, and
/// says that it is well once the writer has ended (#856).
#[test]
fn a_save_whose_old_writer_has_not_ended_is_listed_as_busy_until_it_has() {
    let root = scratch("busy-list");
    let dir = save::save_dir(&root, "slow");
    let mut save = with_an_unwritten_edit(&dir);
    assert!(!save::is_busy(&dir), "a Save that is held is not busy");
    let lock = hold_the_disk(save.database());
    save.set_close_wait(Duration::from_millis(100));
    assert!(save.finish().is_err(), "the disk is held");
    save.discard();

    assert!(save::is_busy(&dir));
    // This lock stops no reader, so only a list that does not read the database calls it busy.
    let list = save::list(&root).unwrap();
    assert_eq!(list.len(), 1);
    assert!(
        matches!(list[0].problem, Some(SaveError::Busy(_))),
        "{:?}",
        list[0].problem
    );
    assert_eq!(list[0].name, "Test Save");
    assert_eq!(
        (list[0].seed, list[0].radius),
        (0xB4A7_A9AC, test_bodies()[0].radius)
    );

    // The disk answers, and the writer ends by itself.
    drop(lock);
    let began = Instant::now();
    while save::is_busy(&dir) {
        assert!(
            began.elapsed() < Duration::from_secs(60),
            "the writer never ended"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let list = save::list(&root).unwrap();
    assert_eq!(list[0].problem, None);
    assert_eq!(list[0].name, "Test Save");
    assert!(save::open(&dir).unwrap().loaded.journal.is_empty());
}

/// New World makes Saves of one seed and radius: the Planet's control takes the one played last.
#[test]
fn of_two_saves_of_a_planet_the_one_played_last_is_found() {
    let root = scratch("newest");
    let radius = test_bodies()[0].radius;
    let mut databases: Vec<PathBuf> = (0..2)
        .map(|_| {
            let mut save = save::create_new(
                &root,
                |id| Meta::new(id, "Twin", 7, "settings"),
                &test_bodies(),
            )
            .unwrap();
            save.finish().unwrap();
            save.database().to_path_buf()
        })
        .collect();
    databases.sort();
    // The one that sorts first by folder was played longer ago.
    for (database, seconds) in databases.iter().zip([1000, 2000]) {
        fs::File::options()
            .write(true)
            .open(database)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(seconds))
            .unwrap();
    }
    let found = save::find_or_create(
        &root,
        7,
        radius,
        |id| Meta::new(id, "Third", 7, "settings"),
        &test_bodies(),
    )
    .unwrap();
    assert!(found.loaded.is_some());
    assert_eq!(found.save.database(), databases[1]);
}

#[test]
fn a_new_world_is_a_save_of_its_own_and_the_list_puts_the_last_played_first() {
    let root = scratch("list");
    assert!(save::list(&root).unwrap().is_empty());
    let make = |name: &'static str| {
        let mut save = save::create_new(
            &root,
            |id| Meta::new(id, name, 7, "settings"),
            &test_bodies(),
        )
        .unwrap();
        save.finish().unwrap();
        save.database().to_path_buf()
    };
    let first = make("First");
    let second = make("Second");
    assert_ne!(first, second, "the same seed and radius make another Save");

    let played_at = |path: &Path, seconds: u64| {
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(seconds))
            .unwrap();
    };
    played_at(&first, 2000);
    played_at(&second, 1000);
    let names = |list: &[save::SaveSummary]| -> Vec<String> {
        list.iter().map(|save| save.name.clone()).collect()
    };
    let list = save::list(&root).unwrap();
    assert_eq!(names(&list), ["First", "Second"]);
    assert_eq!((list[0].seed, list[0].radius), (7, 1000));
    assert!(list.iter().all(|save| save.problem.is_none()));

    // A Save of another version and a damaged one are listed with why, and left as they are.
    Connection::open(&second)
        .unwrap()
        .execute("UPDATE meta SET generator_version = 1", [])
        .unwrap();
    let damaged = save::saves_root(&root).join("damaged");
    fs::create_dir_all(&damaged).unwrap();
    fs::write(save::database_path(&damaged), b"not a database").unwrap();
    let list = save::list(&root).unwrap();
    assert_eq!(list.len(), 3);
    let problem = |name: &str| list.iter().find(|save| save.name == name).unwrap();
    assert!(problem("First").problem.is_none());
    assert!(matches!(
        problem("Second").problem,
        Some(SaveError::GeneratorVersion { found: 1, .. })
    ));
    assert!(problem("damaged").problem.is_some());
    assert_eq!(
        fs::read(save::database_path(&damaged)).unwrap(),
        b"not a database"
    );
}

#[test]
fn paths_keep_saves_in_the_data_folder_apart_from_caches() {
    use std::ffi::OsString;
    let var = |pairs: &[(&str, &str)]| {
        let pairs: Vec<(String, String)> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        move |name: &str| {
            pairs
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| OsString::from(v.clone()))
        }
    };
    assert_eq!(
        save::data_dir_in(var(&[("BHAYANAK_DATA_DIR", "/d")]), false),
        Some(PathBuf::from("/d"))
    );
    assert_eq!(
        save::data_dir_in(var(&[("XDG_DATA_HOME", "/x"), ("HOME", "/h")]), false),
        Some(PathBuf::from("/x/BhayanakVoxel"))
    );
    assert_eq!(
        save::data_dir_in(var(&[("HOME", "/h")]), false),
        Some(PathBuf::from("/h/.local/share/BhayanakVoxel"))
    );
    assert_eq!(
        save::data_dir_in(var(&[("LOCALAPPDATA", "C:/L")]), true),
        Some(PathBuf::from("C:/L/BhayanakVoxel"))
    );
    let data = Path::new("/data");
    assert_eq!(save::save_dir(data, "abc"), Path::new("/data/saves/abc"));
    assert_eq!(
        save::database_path(Path::new("/data/saves/abc")),
        Path::new("/data/saves/abc/world.db")
    );
}

fn run_child(test: &str, env: &[(&str, &str)]) -> std::process::Child {
    let exe = std::env::current_exe().unwrap();
    let mut command = Command::new(exe);
    command
        .args([
            "--exact",
            test,
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for (key, value) in env {
        command.env(key, value);
    }
    command.spawn().unwrap()
}

fn wait_for_line(child: &mut std::process::Child, needle: &str) {
    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).unwrap();
        assert!(n > 0, "child exited before printing {needle}");
        if line.contains(needle) {
            break;
        }
    }
}

#[test]
fn killed_child_process_loses_at_most_about_one_second_of_edits() {
    let root = scratch("kill");
    let mut child = run_child(
        "child_edits_flushes_and_waits",
        &[("BHAYANAK_SAVE_KILL_ROOT", root.to_str().unwrap())],
    );
    wait_for_line(&mut child, "SECOND_EDITED");
    child.kill().unwrap();
    let status = child.wait().unwrap();
    assert!(!status.success(), "the child was killed");

    let dir = save::save_dir(&root, "child");
    let opened = save::open(&dir).unwrap();
    let seqs: Vec<u64> = opened.loaded.journal.iter().map(|e| e.seq).collect();
    assert!(
        seqs.contains(&1),
        "the first Edit (flushed within about a second) survived; journal seqs {seqs:?}"
    );
    assert!(seqs.iter().all(|seq| *seq == 1 || *seq == 2));
    let mut store = stone_world();
    apply_to_store(&opened.loaded, &mut store).unwrap();
    assert!(
        store.get(VoxelCoord([3, 3, 3])).is_none(),
        "first Edit is in the world"
    );
    eprintln!(
        "SAVE REPORT killed child: {} of 2 Edits recovered (seqs {seqs:?})",
        seqs.len()
    );
    drop(opened.save);
    let _ = fs::remove_dir_all(&root);
}

#[test]
#[ignore = "spawned by killed_child_process_loses_at_most_about_one_second_of_edits"]
fn child_edits_flushes_and_waits() {
    let Ok(root) = std::env::var("BHAYANAK_SAVE_KILL_ROOT") else {
        return;
    };
    let dir = save::save_dir(Path::new(&root), "child");
    let save = save::create(&dir, &test_meta("child"), &test_bodies()).unwrap();
    let mut live = Live::start(stone_world(), &save, 0, Vec::new());
    let started = Instant::now();
    live.send(dig_sphere([3, 3, 3], 2));
    // Wait for the writer's own flush timer (about a second) to put the first Edit on disk, so a
    // loaded machine cannot make the wait flaky.
    let db = save.database().to_path_buf();
    let reader = Connection::open(&db).unwrap();
    loop {
        let flushed = reader
            .query_row("SELECT count(*) FROM journal WHERE seq = 1", [], |row| {
                row.get::<_, i64>(0)
            })
            .is_ok_and(|count| count == 1);
        if flushed {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the first Edit was not flushed by the writer's timer"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(reader);
    eprintln!("first edit flushed after {:.2?}", started.elapsed());
    // The second Edit is made just before the kill, between flushes: the Journal may lose it.
    live.send(dig_sphere([1, 1, 1], 1));
    println!("SECOND_EDITED");
    let _ = std::io::stdout().flush();
    loop {
        std::thread::sleep(Duration::from_secs(1));
    }
}

#[test]
fn an_interrupted_checkpoint_leaves_every_edit_up_to_the_last_flush() {
    let root = scratch("interrupt");
    let dir = root.join("save");
    let base = stone_world();
    let save = save::create(&dir, &test_meta("test"), &test_bodies()).unwrap();
    let mut live = Live::start(base.clone(), &save, 0, Vec::new());
    live.send(dig_sphere([3, 3, 3], 2));
    live.checkpoint();
    save.flush().unwrap();
    let mut save = save;
    save.finish().unwrap();
    drop(live);

    let opened = save::open(&dir).unwrap();
    let mut replayed = base.clone();
    let diverged = apply_to_store_collect(&opened.loaded, &mut replayed).unwrap();
    let save = opened.save;
    let mut live = Live::start(replayed, &save, opened.loaded.last_seq, diverged);
    live.send(dig_sphere([1, 1, 1], 1));
    save.flush().unwrap();
    let expected_hash = live.server.store().content_hash();
    let mut save = save;
    save.finish().unwrap();
    drop(live);

    // A child process starts a checkpoint transaction, writes part of it, and dies before commit.
    let mut child = run_child(
        "child_aborts_mid_checkpoint",
        &[("BHAYANAK_SAVE_CHILD_DIR", dir.to_str().unwrap())],
    );
    wait_for_line(&mut child, "MID_CHECKPOINT");
    let status = child.wait().unwrap();
    assert!(
        !status.success(),
        "the child aborted inside the transaction"
    );

    let opened = save::open(&dir).unwrap();
    assert_eq!(opened.loaded.journal.len(), 1);
    let mut store = base;
    apply_to_store(&opened.loaded, &mut store).unwrap();
    assert_eq!(store.content_hash(), expected_hash);
    drop(opened.save);
    let _ = fs::remove_dir_all(&root);
}

#[test]
#[ignore = "spawned by an_interrupted_checkpoint_leaves_every_edit_up_to_the_last_flush"]
fn child_aborts_mid_checkpoint() {
    let Ok(dir) = std::env::var("BHAYANAK_SAVE_CHILD_DIR") else {
        return;
    };
    let conn = Connection::open(save::database_path(Path::new(&dir))).unwrap();
    conn.execute_batch("BEGIN IMMEDIATE; DELETE FROM bricks; DELETE FROM journal;")
        .unwrap();
    conn.execute(
        "INSERT INTO bricks(body, x, y, z, brick_version, data) VALUES (0, 0, 0, 0, 1, x'00')",
        [],
    )
    .unwrap();
    println!("MID_CHECKPOINT");
    let _ = std::io::stdout().flush();
    std::process::abort();
}
