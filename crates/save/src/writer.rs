//! The Save writer thread (#62): SQLite lives here, off the server tick and the frame thread.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use brick_store::{BrickCoord, SNAPSHOT_VERSION};
use net::BodyId;
use rusqlite::{Connection, OpenFlags, TransactionBehavior, params};
use sim::persist::{Checkpoint, PlayerRecord, SaveCommand};

use crate::load::LoadedSave;
use crate::paths::{database_path, save_dir, saves_root};
use crate::schema::{
    BodyRecord, ClockRecord, DDL, DivergedBrick, JournalRecord, Meta, SCHEMA_VERSION,
    compress_brick, decompress_brick, player_columns, player_from_columns,
};

/// How often the Journal is flushed, about once a second (ADR 0010, #62).
pub const JOURNAL_FLUSH: Duration = Duration::from_secs(1);

/// Why a Save could not be opened, created or written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveError {
    Missing(PathBuf),
    Exists(PathBuf),
    Io(String),
    Database(String),
    SchemaVersion {
        found: u32,
        expected: u32,
    },
    GeneratorVersion {
        found: u32,
        expected: u32,
    },
    ProtocolVersion {
        found: u16,
        expected: u16,
    },
    Corrupt(String),
    Write(String),
    /// A writer that no [`Save`] holds any more has not ended yet, so its Save is not opened
    /// again, and [`list`] does not read it.
    Busy(PathBuf),
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing(path) => write!(f, "no Save database at {}", path.display()),
            Self::Exists(path) => write!(f, "a Save already exists at {}", path.display()),
            Self::Io(why) => write!(f, "Save I/O: {why}"),
            Self::Database(why) => write!(f, "Save database: {why}"),
            Self::SchemaVersion { found, expected } => write!(
                f,
                "Save schema version {found} is not supported by this build (expected {expected})"
            ),
            Self::GeneratorVersion { found, expected } => write!(
                f,
                "Save was made by generator version {found}, this build is {expected}"
            ),
            Self::ProtocolVersion { found, expected } => write!(
                f,
                "Save Journal protocol version {found} is not supported by this build (expected {expected})"
            ),
            Self::Corrupt(why) => write!(f, "damaged Save: {why}"),
            Self::Write(why) => write!(f, "Save write failed: {why}"),
            Self::Busy(_) => write!(
                f,
                "the disk is still not answering about this World: try again in a moment"
            ),
        }
    }
}

impl std::error::Error for SaveError {}

fn io_error(what: &str, error: impl std::fmt::Display) -> SaveError {
    SaveError::Io(format!("{what}: {error}"))
}

fn db_error(error: rusqlite::Error) -> SaveError {
    SaveError::Database(error.to_string())
}

fn db_string(error: rusqlite::Error) -> String {
    error.to_string()
}

/// What a read-only connection found in `meta`, before the versions are checked.
struct RawMeta {
    schema_version: u32,
    journal_seq: u64,
    meta: Meta,
}

fn read_meta_raw(path: &Path) -> Result<RawMeta, SaveError> {
    // Opened read-write (without CREATE) so a database left with a hot WAL by a crash can still
    // be read; reading `meta` writes nothing, so a Save of another version is never changed.
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(db_error)?;
    conn.busy_timeout(Duration::from_secs(5))
        .map_err(db_error)?;
    let row = conn.query_row(
        "SELECT schema_version, save_id, name, seed, generator_version, protocol_version, settings, \
         journal_seq FROM meta WHERE id = 1",
        [],
        |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Vec<u8>>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, i64>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, i64>(7)?,
            ))
        },
    );
    let (
        schema_version,
        save_id,
        name,
        seed,
        generator_version,
        protocol_version,
        settings,
        journal_seq,
    ) = match row {
        Ok(row) => row,
        Err(rusqlite::Error::QueryReturnedNoRows) => {
            return Err(SaveError::Corrupt("`meta` has no row".into()));
        }
        Err(error) => {
            return Err(SaveError::Corrupt(format!("cannot read `meta`: {error}")));
        }
    };
    let schema_version = u32::try_from(schema_version)
        .map_err(|_| SaveError::Corrupt(format!("bad schema version {schema_version}")))?;
    let generator_version = u32::try_from(generator_version)
        .map_err(|_| SaveError::Corrupt(format!("bad generator version {generator_version}")))?;
    let protocol_version = u16::try_from(protocol_version)
        .map_err(|_| SaveError::Corrupt(format!("bad protocol version {protocol_version}")))?;
    let journal_seq = u64::try_from(journal_seq)
        .map_err(|_| SaveError::Corrupt(format!("bad journal sequence {journal_seq}")))?;
    let seed: [u8; 8] = seed
        .try_into()
        .map_err(|_| SaveError::Corrupt("`meta.seed` is not eight bytes".into()))?;
    Ok(RawMeta {
        schema_version,
        journal_seq,
        meta: Meta {
            save_id,
            name,
            seed: u64::from_le_bytes(seed),
            generator_version,
            protocol_version,
            settings,
        },
    })
}

fn check_versions(raw: &RawMeta) -> Result<(), SaveError> {
    if raw.schema_version != SCHEMA_VERSION {
        return Err(SaveError::SchemaVersion {
            found: raw.schema_version,
            expected: SCHEMA_VERSION,
        });
    }
    if raw.meta.generator_version != planet_gen::GENERATOR_VERSION {
        return Err(SaveError::GeneratorVersion {
            found: raw.meta.generator_version,
            expected: planet_gen::GENERATOR_VERSION,
        });
    }
    if raw.meta.protocol_version != net::PROTOCOL_VERSION {
        return Err(SaveError::ProtocolVersion {
            found: raw.meta.protocol_version,
            expected: net::PROTOCOL_VERSION,
        });
    }
    Ok(())
}

fn open_writable(path: &Path) -> Result<Connection, SaveError> {
    let conn = Connection::open(path).map_err(db_error)?;
    conn.busy_timeout(Duration::from_secs(5))
        .map_err(db_error)?;
    conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL;")
        .map_err(db_error)?;
    Ok(conn)
}

fn seed_blob(seed: u64) -> Vec<u8> {
    seed.to_le_bytes().to_vec()
}

fn body_radius_ro(path: &Path, body: BodyId) -> Result<Option<i32>, SaveError> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(db_error)?;
    conn.busy_timeout(Duration::from_secs(5))
        .map_err(db_error)?;
    match conn.query_row(
        "SELECT radius FROM bodies WHERE body = ?1",
        params![i64::from(body.0)],
        |row| row.get::<_, i32>(0),
    ) {
        Ok(radius) => Ok(Some(radius)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(error) => Err(SaveError::Corrupt(format!("cannot read `bodies`: {error}"))),
    }
}

fn read_players(conn: &Connection) -> Result<Vec<(u8, PlayerRecord)>, SaveError> {
    let mut stmt = conn
        .prepare(
            "SELECT player, body, position, orientation, fly, tool, brush, alignment, material, \
             camera_mode FROM players ORDER BY player",
        )
        .map_err(db_error)?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, Vec<u8>>(2)?,
                row.get::<_, Vec<u8>>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Vec<u8>>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, i64>(8)?,
                row.get::<_, String>(9)?,
            ))
        })
        .map_err(db_error)?;
    let mut players = Vec::new();
    for row in rows {
        let (player, body, position, orientation, fly, tool, brush, alignment, material, mode) =
            row.map_err(db_error)?;
        let player = u8::try_from(player)
            .map_err(|_| SaveError::Corrupt(format!("bad player number {player}")))?;
        let record = player_from_columns(
            body,
            &position,
            &orientation,
            fly,
            &tool,
            &brush,
            &alignment,
            material,
            &mode,
        )
        .map_err(SaveError::Corrupt)?;
        players.push((player, record));
    }
    Ok(players)
}

fn read_clocks(conn: &Connection) -> Result<Vec<ClockRecord>, SaveError> {
    let mut stmt = conn
        .prepare("SELECT body, seconds, day_length FROM clock ORDER BY body")
        .map_err(db_error)?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, f64>(1)?,
                row.get::<_, f64>(2)?,
            ))
        })
        .map_err(db_error)?;
    let mut clocks = Vec::new();
    for row in rows {
        let (body, seconds, day_length) = row.map_err(db_error)?;
        let body =
            u16::try_from(body).map_err(|_| SaveError::Corrupt(format!("bad body id {body}")))?;
        clocks.push(ClockRecord {
            body: BodyId(body),
            seconds,
            day_length,
        });
    }
    Ok(clocks)
}

fn read_bricks(conn: &Connection) -> Result<Vec<DivergedBrick>, SaveError> {
    let mut stmt = conn
        .prepare("SELECT body, x, y, z, brick_version, data FROM bricks ORDER BY body, x, y, z")
        .map_err(db_error)?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i32>(1)?,
                row.get::<_, i32>(2)?,
                row.get::<_, i32>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, Vec<u8>>(5)?,
            ))
        })
        .map_err(db_error)?;
    let mut bricks = Vec::new();
    for row in rows {
        let (body, x, y, z, version, data) = row.map_err(db_error)?;
        let body =
            u16::try_from(body).map_err(|_| SaveError::Corrupt(format!("bad body id {body}")))?;
        let version = u32::try_from(version)
            .map_err(|_| SaveError::Corrupt(format!("bad brick snapshot version {version}")))?;
        if version != SNAPSHOT_VERSION {
            return Err(SaveError::Corrupt(format!(
                "brick at ({x}, {y}, {z}) has snapshot version {version}, expected {SNAPSHOT_VERSION}"
            )));
        }
        let brick = decompress_brick(&data).map_err(SaveError::Corrupt)?;
        bricks.push(DivergedBrick {
            body: BodyId(body),
            coord: BrickCoord([x, y, z]),
            brick,
        });
    }
    Ok(bricks)
}

fn read_journal(conn: &mut Connection) -> Result<(Vec<JournalRecord>, usize), SaveError> {
    let mut stmt = conn
        .prepare("SELECT seq, body, bytes FROM journal ORDER BY seq")
        .map_err(db_error)?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, Vec<u8>>(2)?,
            ))
        })
        .map_err(db_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_error)?;
    drop(stmt);
    let mut valid = Vec::with_capacity(rows.len());
    let mut damaged_at = None;
    for (index, (raw_seq, raw_body, bytes)) in rows.iter().enumerate() {
        let decoded = match (
            u64::try_from(*raw_seq),
            u16::try_from(*raw_body),
            net::decode_journal_entry(bytes),
        ) {
            (Ok(seq), Ok(raw_body), Ok((decoded_seq, op)))
                if decoded_seq == seq && op.body == BodyId(raw_body) =>
            {
                Some((seq, BodyId(raw_body)))
            }
            _ => None,
        };
        let Some((seq, body)) = decoded else {
            damaged_at = Some(index);
            break;
        };
        valid.push(JournalRecord {
            seq,
            body,
            bytes: bytes.clone(),
        });
    }
    let dropped = match damaged_at {
        None => 0,
        Some(index) => {
            let damaged_seq = rows[index].0;
            let tx = conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(db_error)?;
            tx.execute("DELETE FROM journal WHERE seq >= ?1", params![damaged_seq])
                .map_err(db_error)?;
            tx.commit().map_err(db_error)?;
            rows.len() - index
        }
    };
    Ok((valid, dropped))
}

/// How long [`Save::finish`] waits for the writer to answer.
const CLOSE_WAIT: Duration = Duration::from_secs(30);

/// How long [`open`] waits for a writer that was left behind to end.
const LEFT_BEHIND_WAIT: Duration = Duration::from_secs(2);

/// What [`list`] says of a Save whose database it must not read.
#[derive(Clone)]
struct Listed {
    name: String,
    seed: u64,
    radius: i32,
}

/// A writer thread that no [`Save`] holds any more but that has not ended: that of a discarded
/// Save, or of one dropped while its close failed.
struct LeftBehind {
    /// Its database.
    path: PathBuf,
    listed: Listed,
    thread: JoinHandle<()>,
}

static LEFT_BEHIND: Mutex<Vec<LeftBehind>> = Mutex::new(Vec::new());

fn left_behind() -> MutexGuard<'static, Vec<LeftBehind>> {
    LEFT_BEHIND.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The Save of the database at `path`, while a writer that was left behind still has it. Those
/// that have ended are forgotten here. Nothing is read from the disk.
fn left_behind_at(path: &Path) -> Option<Listed> {
    let mut left = left_behind();
    left.retain(|writer| !writer.thread.is_finished());
    left.iter()
        .find(|writer| writer.path == path)
        .map(|writer| writer.listed.clone())
}

/// Whether a writer that was left behind still has the Save in `dir`: [`list`] says
/// [`SaveError::Busy`] of it, and [`open`] does not open it. Cheap enough to ask every frame.
pub fn is_busy(dir: &Path) -> bool {
    left_behind_at(&database_path(dir)).is_some()
}

/// Waits until no writer that was left behind has the database at `path`. One that is still there
/// after a while is an error: a second writer on the same database would mix the two up.
fn wait_for_the_writers_left_behind(path: &Path) -> Result<(), SaveError> {
    let began = Instant::now();
    loop {
        if left_behind_at(path).is_none() {
            return Ok(());
        }
        if began.elapsed() >= LEFT_BEHIND_WAIT {
            return Err(SaveError::Busy(path.to_path_buf()));
        }
        thread::sleep(Duration::from_millis(10));
    }
}

/// What a [`Save`] and its writer thread tell each other besides commands.
#[derive(Default)]
struct Flags {
    /// Set by [`Save::discard`]: the writer commits nothing from then on, and ends.
    given_up: AtomicBool,
    /// Set by the writer thread as it panics: what it held is gone.
    panicked: AtomicBool,
    /// Set by [`Save::panic_writer`].
    #[cfg(any(test, feature = "test-hooks"))]
    panic_asked: AtomicBool,
    /// Set by [`Save::hold_writer_end`].
    #[cfg(any(test, feature = "test-hooks"))]
    end_held: Mutex<Option<Receiver<()>>>,
}

/// Held by the writer thread, to say so when a panic ends it.
struct NotePanic(Arc<Flags>);

impl Drop for NotePanic {
    fn drop(&mut self) {
        if thread::panicking() {
            self.0.panicked.store(true, Ordering::SeqCst);
        }
    }
}

/// A Save's writer thread handle: send it commands (or give a clone to the server), and query the
/// last write error. All disk work happens on the writer thread.
pub struct Save {
    commands: Sender<SaveCommand>,
    errors: Arc<Mutex<Option<String>>>,
    thread: Option<JoinHandle<()>>,
    path: PathBuf,
    /// For the list, if the writer is left behind.
    listed: Listed,
    flags: Arc<Flags>,
    close_wait: Duration,
}

impl Save {
    fn start(
        conn: Connection,
        path: PathBuf,
        listed: Listed,
        players: BTreeMap<u8, PlayerRecord>,
        clocks: BTreeMap<BodyId, (f64, f64)>,
    ) -> Self {
        let (commands, receiver) = mpsc::channel();
        let errors = Arc::new(Mutex::new(None));
        let thread_errors = Arc::clone(&errors);
        let flags = Arc::new(Flags::default());
        let thread_flags = Arc::clone(&flags);
        let thread = thread::Builder::new()
            .name("save-writer".into())
            .spawn(move || {
                let note = NotePanic(thread_flags);
                writer_loop(conn, receiver, thread_errors, players, clocks, &note.0);
                #[cfg(any(test, feature = "test-hooks"))]
                {
                    let held = note.0.end_held.lock().ok().and_then(|mut held| held.take());
                    if let Some(released) = held {
                        let _ = released.recv();
                    }
                }
            })
            .expect("cannot start the Save writer thread");
        Self {
            commands,
            errors,
            thread: Some(thread),
            path,
            listed,
            flags,
            close_wait: CLOSE_WAIT,
        }
    }

    /// A clone of the command sender, for the server to append Journal entries and checkpoints.
    pub fn sender(&self) -> Sender<SaveCommand> {
        self.commands.clone()
    }

    /// The database file this Save writes.
    pub fn database(&self) -> &Path {
        &self.path
    }

    /// Where the saved pictures of this Save are kept ([`crate::pictures_dir`]). `None` for a Save
    /// that is not in a data folder's `saves/<id>` layout.
    pub fn pictures_dir(&self) -> Option<PathBuf> {
        let save = self.path.parent()?;
        let data = save.parent()?.parent()?;
        Some(crate::pictures_dir(data, save.file_name()?.to_str()?))
    }

    fn send(&self, command: SaveCommand) -> Result<(), SaveError> {
        self.commands
            .send(command)
            .map_err(|_| SaveError::Write("the Save writer stopped".into()))
    }

    /// Replaces the persisted record of `player`, written at the next checkpoint.
    pub fn set_player(&self, player: u8, record: PlayerRecord) -> Result<(), SaveError> {
        self.send(SaveCommand::Player { player, record })
    }

    /// Replaces the persisted World clock, written at the next checkpoint.
    pub fn set_clock(&self, body: BodyId, seconds: f64, day_length: f64) -> Result<(), SaveError> {
        self.send(SaveCommand::Clock {
            body,
            seconds,
            day_length,
        })
    }

    /// Flushes pending Journal entries now.
    pub fn flush(&self) -> Result<(), SaveError> {
        let (reply, answer) = mpsc::channel();
        self.send(SaveCommand::Flush(reply))?;
        match answer.recv_timeout(Duration::from_secs(30)) {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err(SaveError::Write(error)),
            Err(_) => Err(SaveError::Write(
                "the Save writer did not answer flush".into(),
            )),
        }
    }

    /// Writes what the writer still holds (the Journal, the players, the clocks) and closes it.
    ///
    /// When this returns an error nothing has been thrown away: the writer keeps running with
    /// what it holds, and another call tries again (#832). The exception is a writer that
    /// panicked ([`Save::writer_panicked`]), whose every later call is an error too. Calling it
    /// after it has succeeded does nothing.
    pub fn finish(&mut self) -> Result<(), SaveError> {
        let Some(thread) = self.thread.take() else {
            return if self.writer_panicked() {
                Err(SaveError::Write("the Save writer panicked".into()))
            } else {
                Ok(())
            };
        };
        let (reply, answer) = mpsc::channel();
        // A send that fails, or a reply that is dropped, means that the writer has ended or is
        // ending by itself: after an earlier close that answered too late, or because it
        // panicked, which the join below tells apart.
        if self.send(SaveCommand::Shutdown(reply)).is_ok() {
            match answer.recv_timeout(self.close_wait) {
                Ok(Ok(())) | Err(RecvTimeoutError::Disconnected) => {}
                Ok(Err(error)) => {
                    self.thread = Some(thread);
                    return Err(SaveError::Write(error));
                }
                Err(RecvTimeoutError::Timeout) => {
                    self.thread = Some(thread);
                    return Err(SaveError::Write(
                        "the Save writer did not answer shutdown".into(),
                    ));
                }
            }
        }
        // The writer only ends, short of a panic, once all that it held is written.
        thread
            .join()
            .map_err(|_| SaveError::Write("the Save writer panicked".into()))
    }

    /// Whether the writer thread ended in a panic. Nothing more of this Save is written, and no
    /// [`Save::finish`] succeeds; what was committed before stays (#865).
    pub fn writer_panicked(&self) -> bool {
        self.flags.panicked.load(Ordering::SeqCst)
    }

    /// For tests: makes the writer thread panic, as a fault of its own would, and waits until it
    /// has ended. What it had not written is lost with it.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn panic_writer(&self) {
        self.flags.panic_asked.store(true, Ordering::SeqCst);
        // Wakes a writer that waits for commands.
        let (reply, _) = mpsc::channel();
        let _ = self.send(SaveCommand::Flush(reply));
        while self
            .thread
            .as_ref()
            .is_some_and(|thread| !thread.is_finished())
        {
            thread::sleep(Duration::from_millis(1));
        }
    }

    /// For tests: the writer thread, once its work is done, does not end until the sender that
    /// this returns is used or dropped. Till then a Save that is discarded stays busy. A
    /// [`Save::finish`] that succeeds waits for the end too.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn hold_writer_end(&self) -> Sender<()> {
        let (release, released) = mpsc::channel();
        *self
            .flags
            .end_held
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(released);
        release
    }

    /// Gives up what the writer still holds: it commits nothing from now on, whatever is queued,
    /// and ends. This does not wait for it. A write that it is in the middle of is rolled back,
    /// unless it is already being committed. [`open`] does not open this Save again until the
    /// writer has ended.
    pub fn discard(mut self) {
        self.flags.given_up.store(true, Ordering::SeqCst);
        // Wakes a writer that waits for commands.
        let (reply, _) = mpsc::channel();
        let _ = self.send(SaveCommand::Shutdown(reply));
        if let Some(thread) = self.thread.take() {
            self.leave_behind(thread);
        }
    }

    /// Records a writer that has not ended, so that nothing reads or opens its Save till then.
    fn leave_behind(&self, thread: JoinHandle<()>) {
        left_behind().push(LeftBehind {
            path: self.path.clone(),
            listed: self.listed.clone(),
            thread,
        });
    }

    /// For tests: how long [`Save::finish`] waits for the writer.
    #[doc(hidden)]
    pub fn set_close_wait(&mut self, wait: Duration) {
        self.close_wait = wait;
    }

    /// Takes the latest write error reported by the writer thread, if one happened since the
    /// last call.
    pub fn take_error(&self) -> Option<String> {
        self.errors.lock().ok().and_then(|mut slot| slot.take())
    }

    /// The latest write error reported, without clearing it.
    pub fn last_error(&self) -> Option<String> {
        self.errors.lock().ok().and_then(|slot| slot.clone())
    }
}

impl Drop for Save {
    fn drop(&mut self) {
        if self.finish().is_err()
            && let Some(thread) = self.thread.take()
        {
            // It writes once more when its channel closes: nothing else opens the Save till then.
            self.leave_behind(thread);
        }
    }
}

/// A Save opened by [`open`], with everything that was in it.
pub struct OpenedSave {
    pub save: Save,
    pub loaded: LoadedSave,
}

fn create_database(
    path: &Path,
    meta: &Meta,
    bodies: &[BodyRecord],
) -> Result<Connection, SaveError> {
    let mut conn = Connection::open(path).map_err(db_error)?;
    conn.busy_timeout(Duration::from_secs(5))
        .map_err(db_error)?;
    conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL;")
        .map_err(db_error)?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(db_error)?;
    tx.execute_batch(DDL).map_err(db_error)?;
    tx.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION};"))
        .map_err(db_error)?;
    tx.execute(
        "INSERT INTO meta(id, schema_version, save_id, name, seed, generator_version, \
         protocol_version, settings, journal_seq) VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, 0)",
        params![
            i64::from(SCHEMA_VERSION),
            meta.save_id,
            meta.name,
            seed_blob(meta.seed),
            i64::from(meta.generator_version),
            i64::from(meta.protocol_version),
            meta.settings,
        ],
    )
    .map_err(db_error)?;
    for body in bodies {
        tx.execute(
            "INSERT INTO bodies(body, kind, numbers, radius, map_size) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                i64::from(body.body.0),
                body.kind,
                body.numbers,
                body.radius,
                i64::from(body.map_size),
            ],
        )
        .map_err(db_error)?;
    }
    tx.commit().map_err(db_error)?;
    Ok(conn)
}

/// The home body's radius in Voxels, 0 without one.
fn home_radius(bodies: &[BodyRecord]) -> i32 {
    bodies
        .iter()
        .find(|body| body.body == BodyId::HOME)
        .map_or(0, |body| body.radius)
}

/// Creates a new Save in `dir` with `meta` and `bodies`; refuses to overwrite an existing one.
pub fn create(dir: &Path, meta: &Meta, bodies: &[BodyRecord]) -> Result<Save, SaveError> {
    let path = database_path(dir);
    if path.exists() {
        return Err(SaveError::Exists(path));
    }
    fs::create_dir_all(dir).map_err(|e| io_error("cannot make the Save folder", e))?;
    match create_database(&path, meta, bodies) {
        Ok(conn) => {
            let listed = Listed {
                name: meta.name.clone(),
                seed: meta.seed,
                radius: home_radius(bodies),
            };
            let (players, clocks) = (BTreeMap::new(), BTreeMap::new());
            Ok(Save::start(conn, path, listed, players, clocks))
        }
        Err(error) => {
            let _ = fs::remove_file(&path);
            let _ = fs::remove_file(path.with_extension("db-wal"));
            let _ = fs::remove_file(path.with_extension("db-shm"));
            Err(error)
        }
    }
}

/// Opens the Save in `dir` and reads its checkpoint and Journal. Checks the schema, generator and
/// protocol versions first, before opening it for writing, so a Save of another version is never
/// touched. A damaged Journal tail is dropped (and deleted from the table).
pub fn open(dir: &Path) -> Result<OpenedSave, SaveError> {
    let path = database_path(dir);
    if !path.exists() {
        return Err(SaveError::Missing(path));
    }
    wait_for_the_writers_left_behind(&path)?;
    let raw = read_meta_raw(&path)?;
    check_versions(&raw)?;
    let mut conn = open_writable(&path)?;
    let bodies = {
        let mut stmt = conn
            .prepare("SELECT body, kind, numbers, radius, map_size FROM bodies ORDER BY body")
            .map_err(db_error)?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i32>(3)?,
                    row.get::<_, i64>(4)?,
                ))
            })
            .map_err(db_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_error)?;
        let mut bodies = Vec::with_capacity(rows.len());
        for (body, kind, numbers, radius, map_size) in rows {
            let body = u16::try_from(body)
                .map_err(|_| SaveError::Corrupt(format!("bad body id {body}")))?;
            let map_size = u32::try_from(map_size)
                .map_err(|_| SaveError::Corrupt(format!("bad map size {map_size}")))?;
            bodies.push(BodyRecord {
                body: BodyId(body),
                kind,
                numbers,
                radius,
                map_size,
            });
        }
        bodies
    };
    let players = read_players(&conn)?;
    let clocks = read_clocks(&conn)?;
    let bricks = read_bricks(&conn)?;
    let (journal, dropped_journal) = read_journal(&mut conn)?;
    let last_seq = raw
        .journal_seq
        .max(journal.last().map_or(0, |entry| entry.seq));
    let clock = clocks
        .iter()
        .find(|clock| clock.body == BodyId::HOME)
        .or_else(|| clocks.first())
        .cloned();
    let listed = Listed {
        name: raw.meta.name.clone(),
        seed: raw.meta.seed,
        radius: home_radius(&bodies),
    };
    let loaded = LoadedSave {
        meta: raw.meta,
        bodies,
        players: players.clone(),
        clock,
        bricks,
        journal,
        dropped_journal,
        last_seq,
    };
    let player_map: BTreeMap<u8, PlayerRecord> = players.into_iter().collect();
    let clock_map: BTreeMap<BodyId, (f64, f64)> = clocks
        .into_iter()
        .map(|clock| (clock.body, (clock.seconds, clock.day_length)))
        .collect();
    let save = Save::start(conn, path, listed, player_map, clock_map);
    Ok(OpenedSave { save, loaded })
}

/// What [`find_or_create`] found or made.
pub struct SaveOpen {
    pub save: Save,
    /// `None` when a new Save was created.
    pub loaded: Option<LoadedSave>,
}

/// Finds the Save for `seed` and the home body `radius` under `data_root/saves`, or creates a new
/// one with a fresh fixed Save id and `make_meta`. A Save already there is never overwritten:
/// version and corruption errors are returned as they are.
pub fn find_or_create(
    data_root: &Path,
    seed: u64,
    radius: i32,
    make_meta: impl FnOnce(&str) -> Meta,
    bodies: &[BodyRecord],
) -> Result<SaveOpen, SaveError> {
    // New World makes more than one Save of a seed and radius: the one played last is taken.
    let mut dirs: Vec<(Option<SystemTime>, PathBuf)> = save_dirs(data_root)?
        .into_iter()
        .map(|dir| (last_written(&database_path(&dir)), dir))
        .collect();
    dirs.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    for (_, dir) in dirs {
        let path = database_path(&dir);
        // A writer that was left behind may have the file locked: its database is not read, and
        // the record says which Planet it is (#856). If it is this one, `open` waits for the
        // writer and then says that the Save is busy: no second Save of it is made.
        if let Some(listed) = left_behind_at(&path) {
            if listed.seed != seed || listed.radius != radius {
                continue;
            }
        } else if read_meta_raw(&path)?.meta.seed != seed
            || body_radius_ro(&path, BodyId::HOME)? != Some(radius)
        {
            continue;
        }
        let opened = open(&dir)?;
        return Ok(SaveOpen {
            save: opened.save,
            loaded: Some(opened.loaded),
        });
    }
    let save = create_new(data_root, make_meta, bodies)?;
    Ok(SaveOpen { save, loaded: None })
}

/// Creates a Save of its own under `data_root/saves`, with a fresh fixed Save id, even when one of
/// the same seed and radius is there already: "New World" on the menu.
pub fn create_new(
    data_root: &Path,
    make_meta: impl FnOnce(&str) -> Meta,
    bodies: &[BodyRecord],
) -> Result<Save, SaveError> {
    let id = loop {
        let id = new_save_id();
        if !save_dir(data_root, &id).exists() {
            break id;
        }
    };
    create(&save_dir(data_root, &id), &make_meta(&id), bodies)
}

/// Every folder under `data_root/saves` that holds a Save database.
fn save_dirs(data_root: &Path) -> Result<Vec<PathBuf>, SaveError> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    match fs::read_dir(saves_root(data_root)) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry.map_err(|e| io_error("cannot read a Save folder entry", e))?;
                let dir = entry.path();
                if database_path(&dir).is_file() {
                    dirs.push(dir);
                }
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(io_error("cannot read the Saves folder", error)),
    }
    Ok(dirs)
}

/// What a list of Saves shows about one of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveSummary {
    /// The Save's folder, for [`open`].
    pub dir: PathBuf,
    /// The fixed Save id, which also names its pictures ([`crate::pictures_of`]).
    pub id: String,
    pub name: String,
    pub seed: u64,
    /// The home body's radius in Voxels; 0 when it cannot be read.
    pub radius: i32,
    /// When the database was last written: the last time it was played.
    pub played: Option<SystemTime>,
    /// Why this build cannot open it, when it cannot.
    pub problem: Option<SaveError>,
}

/// Every Save under `data_root`, the one played last first. A Save that cannot be read or is of
/// another version is listed with its [`SaveSummary::problem`]; nothing is written to it.
///
/// This waits for no writer that was left behind: the database of one is not opened at all, and
/// the Save is listed with [`SaveError::Busy`] until [`is_busy`] says it has ended.
pub fn list(data_root: &Path) -> Result<Vec<SaveSummary>, SaveError> {
    let mut summaries: Vec<SaveSummary> = save_dirs(data_root)?.into_iter().map(summary).collect();
    summaries.sort_by(|a, b| b.played.cmp(&a.played).then_with(|| a.id.cmp(&b.id)));
    Ok(summaries)
}

/// When the database at `path`, or the log beside it, was last written.
fn last_written(path: &Path) -> Option<SystemTime> {
    [path.to_path_buf(), path.with_extension("db-wal")]
        .iter()
        .filter_map(|file| fs::metadata(file).and_then(|data| data.modified()).ok())
        .max()
}

fn summary(dir: PathBuf) -> SaveSummary {
    let path = database_path(&dir);
    // Read before the database is opened, which may fold a left-over log into it.
    let played = last_written(&path);
    let id = dir
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut summary = SaveSummary {
        name: id.clone(),
        id,
        dir,
        seed: 0,
        radius: 0,
        played,
        problem: None,
    };
    // An old writer that closes locks the file: a read would wait for it, on the frame thread,
    // and then call a healthy Save damaged (#856).
    if let Some(listed) = left_behind_at(&path) {
        summary.name = listed.name;
        summary.seed = listed.seed;
        summary.radius = listed.radius;
        summary.problem = Some(SaveError::Busy(path));
        return summary;
    }
    let read = read_meta_raw(&path).and_then(|raw| {
        summary.name = raw.meta.name.clone();
        summary.seed = raw.meta.seed;
        summary.radius = body_radius_ro(&path, BodyId::HOME)?
            .ok_or_else(|| SaveError::Corrupt("the Save has no home body".into()))?;
        check_versions(&raw)
    });
    summary.problem = read.err();
    summary
}

fn new_save_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let counter = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let bytes = nanos
        .to_le_bytes()
        .into_iter()
        .chain(std::process::id().to_le_bytes())
        .chain(counter.to_le_bytes());
    for byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

fn report(errors: &Arc<Mutex<Option<String>>>, message: String) {
    if let Ok(mut slot) = errors.lock() {
        *slot = Some(message);
    }
}

/// Commits `tx`, unless the Save was given up meanwhile: then dropping it rolls it back.
fn commit(tx: rusqlite::Transaction<'_>, given_up: &AtomicBool) -> Result<(), String> {
    if given_up.load(Ordering::SeqCst) {
        return Err("the changes were given up".into());
    }
    tx.commit().map_err(db_string)
}

fn insert_journal(conn: &Connection, seq: u64, body: BodyId, bytes: &[u8]) -> Result<(), String> {
    let seq = i64::try_from(seq).map_err(|_| format!("journal sequence {seq} is too large"))?;
    conn.execute(
        "INSERT INTO journal(seq, body, bytes) VALUES (?1, ?2, ?3)",
        params![seq, i64::from(body.0), bytes],
    )
    .map_err(db_string)?;
    Ok(())
}

fn advance_journal_seq(conn: &Connection, seq: u64) -> Result<(), String> {
    let seq = i64::try_from(seq).map_err(|_| format!("journal sequence {seq} is too large"))?;
    conn.execute(
        "UPDATE meta SET journal_seq = CASE WHEN journal_seq < ?1 THEN ?1 ELSE journal_seq END \
         WHERE id = 1",
        params![seq],
    )
    .map_err(db_string)?;
    Ok(())
}

fn flush_journal(
    conn: &mut Connection,
    journal: &mut Vec<(u64, BodyId, Vec<u8>)>,
    given_up: &AtomicBool,
) -> Result<(), String> {
    if journal.is_empty() {
        return Ok(());
    }
    let last = journal.iter().map(|(seq, _, _)| *seq).max().unwrap_or(0);
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(db_string)?;
    for (seq, body, bytes) in journal.iter() {
        insert_journal(&tx, *seq, *body, bytes)?;
    }
    advance_journal_seq(&tx, last)?;
    commit(tx, given_up)?;
    journal.clear();
    Ok(())
}

fn write_players(
    tx: &rusqlite::Transaction<'_>,
    players: &BTreeMap<u8, PlayerRecord>,
) -> Result<(), String> {
    tx.execute("DELETE FROM players", []).map_err(db_string)?;
    for (player, record) in players {
        let columns = player_columns(record);
        tx.execute(
            "INSERT INTO players(player, body, position, orientation, fly, tool, brush, alignment, \
             material, camera_mode) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                i64::from(*player),
                columns.body,
                columns.position,
                columns.orientation,
                columns.fly,
                columns.tool,
                columns.brush,
                columns.alignment,
                columns.material,
                columns.camera_mode,
            ],
        )
        .map_err(db_string)?;
    }
    Ok(())
}

fn write_clocks(
    tx: &rusqlite::Transaction<'_>,
    clocks: &BTreeMap<BodyId, (f64, f64)>,
) -> Result<(), String> {
    tx.execute("DELETE FROM clock", []).map_err(db_string)?;
    for (body, (seconds, day_length)) in clocks {
        tx.execute(
            "INSERT INTO clock(body, seconds, day_length) VALUES (?1, ?2, ?3)",
            params![i64::from(body.0), seconds, day_length],
        )
        .map_err(db_string)?;
    }
    Ok(())
}

fn write_checkpoint(
    conn: &mut Connection,
    checkpoint: &Checkpoint,
    players: &BTreeMap<u8, PlayerRecord>,
    clocks: &BTreeMap<BodyId, (f64, f64)>,
    given_up: &AtomicBool,
) -> Result<(), String> {
    let mut prepared: Vec<(BrickCoord, Vec<u8>)> = Vec::with_capacity(checkpoint.bricks.len());
    for (coord, brick) in &checkpoint.bricks {
        prepared.push((*coord, compress_brick(brick)?));
    }
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(db_string)?;
    tx.execute("DELETE FROM bricks", []).map_err(db_string)?;
    {
        let mut insert = tx
            .prepare(
                "INSERT INTO bricks(body, x, y, z, brick_version, data) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )
            .map_err(db_string)?;
        for (coord, data) in &prepared {
            insert
                .execute(params![
                    i64::from(BodyId::HOME.0),
                    i64::from(coord.0[0]),
                    i64::from(coord.0[1]),
                    i64::from(coord.0[2]),
                    i64::from(SNAPSHOT_VERSION),
                    data,
                ])
                .map_err(db_string)?;
        }
    }
    write_players(&tx, players)?;
    write_clocks(&tx, clocks)?;
    let through = i64::try_from(checkpoint.through_seq)
        .map_err(|_| format!("journal sequence {} is too large", checkpoint.through_seq))?;
    tx.execute("DELETE FROM journal WHERE seq <= ?1", params![through])
        .map_err(db_string)?;
    advance_journal_seq(&tx, checkpoint.through_seq)?;
    commit(tx, given_up)?;
    Ok(())
}

fn finish_writer(
    conn: &mut Connection,
    journal: &mut Vec<(u64, BodyId, Vec<u8>)>,
    players: &BTreeMap<u8, PlayerRecord>,
    clocks: &BTreeMap<BodyId, (f64, f64)>,
    given_up: &AtomicBool,
) -> Result<(), String> {
    let last = journal.iter().map(|(seq, _, _)| *seq).max();
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(db_string)?;
    for (seq, body, bytes) in journal.iter() {
        insert_journal(&tx, *seq, *body, bytes)?;
    }
    if let Some(last) = last {
        advance_journal_seq(&tx, last)?;
    }
    write_players(&tx, players)?;
    write_clocks(&tx, clocks)?;
    commit(tx, given_up)?;
    journal.clear();
    Ok(())
}

fn writer_loop(
    mut conn: Connection,
    receiver: Receiver<SaveCommand>,
    errors: Arc<Mutex<Option<String>>>,
    mut players: BTreeMap<u8, PlayerRecord>,
    mut clocks: BTreeMap<BodyId, (f64, f64)>,
    flags: &Flags,
) {
    let given_up = &flags.given_up;
    let mut journal: Vec<(u64, BodyId, Vec<u8>)> = Vec::new();
    let mut flush_deadline: Option<Instant> = None;
    let idle = Duration::from_secs(3600);
    loop {
        let timeout = flush_deadline.map_or(idle, |deadline| {
            deadline.saturating_duration_since(Instant::now())
        });
        let received = receiver.recv_timeout(timeout);
        #[cfg(any(test, feature = "test-hooks"))]
        assert!(
            !flags.panic_asked.load(Ordering::SeqCst),
            "a test's panic of the Save writer"
        );
        // Looked at before each command, so that nothing queued behind a discard is written.
        if given_up.load(Ordering::SeqCst) {
            break;
        }
        match received {
            Ok(command) => match command {
                SaveCommand::Append {
                    body,
                    global_seq,
                    bytes,
                } => {
                    journal.push((global_seq, body, bytes));
                    if flush_deadline.is_none() {
                        flush_deadline = Some(Instant::now() + JOURNAL_FLUSH);
                    }
                }
                SaveCommand::Checkpoint(checkpoint) => {
                    match write_checkpoint(&mut conn, &checkpoint, &players, &clocks, given_up) {
                        Ok(()) => {
                            journal.retain(|(seq, _, _)| *seq > checkpoint.through_seq);
                        }
                        Err(error) => report(&errors, format!("checkpoint failed: {error}")),
                    }
                }
                SaveCommand::Player { player, record } => {
                    players.insert(player, record);
                }
                SaveCommand::Clock {
                    body,
                    seconds,
                    day_length,
                } => {
                    clocks.insert(body, (seconds, day_length));
                }
                SaveCommand::Flush(reply) => {
                    let result = flush_journal(&mut conn, &mut journal, given_up);
                    if let Err(error) = &result {
                        report(&errors, format!("journal flush failed: {error}"));
                    }
                    let _ = reply.send(result);
                    flush_deadline = if journal.is_empty() {
                        None
                    } else {
                        Some(Instant::now() + JOURNAL_FLUSH)
                    };
                }
                SaveCommand::Shutdown(reply) => {
                    let result =
                        finish_writer(&mut conn, &mut journal, &players, &clocks, given_up);
                    if let Err(error) = &result {
                        report(&errors, format!("shutdown checkpoint failed: {error}"));
                    }
                    let closed = result.is_ok();
                    let _ = reply.send(result);
                    if closed {
                        break;
                    }
                    // Nothing is thrown away: try again in a while, or when asked again.
                    flush_deadline = (!journal.is_empty()).then(|| Instant::now() + JOURNAL_FLUSH);
                }
            },
            Err(RecvTimeoutError::Timeout) => {
                if flush_deadline.is_some() {
                    if let Err(error) = flush_journal(&mut conn, &mut journal, given_up) {
                        report(&errors, format!("journal flush failed: {error}"));
                    }
                    flush_deadline = if journal.is_empty() {
                        None
                    } else {
                        Some(Instant::now() + JOURNAL_FLUSH)
                    };
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                if let Err(error) =
                    finish_writer(&mut conn, &mut journal, &players, &clocks, given_up)
                {
                    report(&errors, format!("shutdown checkpoint failed: {error}"));
                }
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use brick_store::VoxelCoord;
    use net::EditOp;

    use super::*;

    #[test]
    fn a_writer_that_panicked_is_said_to_have_and_what_it_wrote_stays() {
        let dir =
            std::env::temp_dir().join(format!("bhayanak-save-writer-panic-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let meta = Meta {
            save_id: "panic".into(),
            name: "Panic".into(),
            seed: 1,
            generator_version: planet_gen::GENERATOR_VERSION,
            protocol_version: net::PROTOCOL_VERSION,
            settings: String::new(),
        };
        let mut save = create(&dir, &meta, &[]).expect("a Save");
        let op = EditOp::dig_sphere(VoxelCoord([0, 0, 0]), 1);
        save.sender()
            .send(SaveCommand::Append {
                body: op.body,
                global_seq: 1,
                bytes: net::encode_journal_entry(1, &op).to_vec(),
            })
            .expect("the writer");
        save.flush().expect("the Journal is written");
        assert!(!save.writer_panicked());

        save.panic_writer();
        assert!(save.writer_panicked());
        // Every close says the same, and none says that it is written.
        assert!(save.finish().is_err());
        assert!(save.finish().is_err());
        assert!(save.writer_panicked());
        drop(save);

        let mut opened = open(&dir).expect("the Save opens again");
        assert_eq!(opened.loaded.journal.len(), 1);
        assert_eq!(opened.loaded.last_seq, 1);
        assert!(!opened.save.writer_panicked());
        opened.save.finish().expect("and closes");
        assert!(!opened.save.writer_panicked());
        let _ = fs::remove_dir_all(&dir);
    }

    /// A Save whose old writer has not ended is not read: the list says that it is busy, with what
    /// was recorded of it, and says that it is well once the writer has ended (#856). The writer
    /// here is a thread that ends when the test says so.
    #[test]
    fn a_save_whose_old_writer_has_not_ended_is_listed_as_busy_until_it_has() {
        let root =
            std::env::temp_dir().join(format!("bhayanak-save-writer-busy-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let dir = save_dir(&root, "slow");
        let meta = |id: &str| Meta::new(id, "Slow", 7, "");
        let bodies = [BodyRecord {
            body: BodyId::HOME,
            kind: "planet".into(),
            numbers: String::new(),
            radius: 1000,
            map_size: 4096,
        }];
        let mut save = create(&dir, &meta("slow"), &bodies).expect("a Save");
        assert!(!is_busy(&dir), "a Save that is held is not busy");
        save.finish().expect("it closes");
        assert!(!is_busy(&dir));
        let (release, released) = mpsc::channel::<()>();
        save.leave_behind(thread::spawn(move || {
            let _ = released.recv();
        }));
        assert!(is_busy(&dir));

        // What is in the database now differs from what was recorded, so what follows tells
        // which of the two was read.
        let other = Connection::open(database_path(&dir)).unwrap();
        other
            .execute(
                "UPDATE meta SET name = 'Changed', seed = ?1",
                params![8u64.to_le_bytes().to_vec()],
            )
            .unwrap();
        drop(other);
        let listed = list(&root).unwrap();
        assert_eq!(listed.len(), 1);
        assert!(
            matches!(listed[0].problem, Some(SaveError::Busy(_))),
            "{:?}",
            listed[0].problem
        );
        assert_eq!(listed[0].name, "Slow");
        assert_eq!((listed[0].seed, listed[0].radius), (7, 1000));

        // Its own Planet: busy, and no second Save of it is made.
        let never = |_: &str| -> Meta { unreachable!("a Save was made beside a busy one") };
        assert!(matches!(
            find_or_create(&root, 7, 1000, never, &bodies),
            Err(SaveError::Busy(_))
        ));
        assert_eq!(list(&root).unwrap().len(), 1);
        // Another Planet: the busy Save is passed over, whatever its database says.
        let mut made = find_or_create(&root, 8, 1000, |id| Meta::new(id, "Other", 8, ""), &bodies)
            .expect("a Save of the other Planet");
        assert!(made.loaded.is_none());
        made.save.finish().expect("it closes");

        release.send(()).expect("the writer waits");
        let began = Instant::now();
        while is_busy(&dir) {
            assert!(
                began.elapsed() < Duration::from_secs(60),
                "the writer never ended"
            );
            thread::sleep(Duration::from_millis(1));
        }
        let listed = list(&root).unwrap();
        let slow = listed.iter().find(|one| one.dir == dir).expect("the Save");
        assert_eq!(slow.problem, None);
        assert_eq!((slow.name.as_str(), slow.seed), ("Changed", 8));
        assert!(open(&dir).unwrap().loaded.journal.is_empty());
        let _ = fs::remove_dir_all(&root);
    }
}
