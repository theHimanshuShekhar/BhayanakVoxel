//! The Save's schema (#62): tables, versions and the small encodings of their columns.

use brick_store::{Brick, BrickCoord, Material};
use net::{Alignment, BodyId, EditMode, Shape};
use sim::persist::{CameraMode, PlayerRecord};

/// The schema version of `world.db` this build writes and reads.
pub const SCHEMA_VERSION: u32 = 1;

/// The tables of a Save, created together in one transaction.
pub const DDL: &str = "
CREATE TABLE meta (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    schema_version INTEGER NOT NULL,
    save_id TEXT NOT NULL,
    name TEXT NOT NULL,
    seed BLOB NOT NULL,
    generator_version INTEGER NOT NULL,
    protocol_version INTEGER NOT NULL,
    settings TEXT NOT NULL,
    journal_seq INTEGER NOT NULL
);
CREATE TABLE bodies (
    body INTEGER PRIMARY KEY,
    kind TEXT NOT NULL,
    numbers TEXT NOT NULL,
    radius INTEGER NOT NULL,
    map_size INTEGER NOT NULL
);
CREATE TABLE players (
    player INTEGER PRIMARY KEY,
    body INTEGER NOT NULL,
    position BLOB NOT NULL,
    orientation BLOB NOT NULL,
    fly INTEGER NOT NULL,
    tool TEXT NOT NULL,
    brush BLOB NOT NULL,
    alignment TEXT NOT NULL,
    material INTEGER NOT NULL,
    camera_mode TEXT NOT NULL
);
CREATE TABLE clock (
    body INTEGER PRIMARY KEY,
    seconds REAL NOT NULL,
    day_length REAL NOT NULL
);
CREATE TABLE bricks (
    body INTEGER NOT NULL,
    x INTEGER NOT NULL,
    y INTEGER NOT NULL,
    z INTEGER NOT NULL,
    brick_version INTEGER NOT NULL,
    data BLOB NOT NULL,
    PRIMARY KEY (body, x, y, z)
);
CREATE TABLE journal (
    seq INTEGER PRIMARY KEY,
    body INTEGER NOT NULL,
    bytes BLOB NOT NULL
);
";

/// The Save's metadata: its fixed id, name, seed, the versions it was made with and its settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Meta {
    pub save_id: String,
    pub name: String,
    pub seed: u64,
    pub generator_version: u32,
    pub protocol_version: u16,
    pub settings: String,
}

impl Meta {
    /// A Save's metadata for `seed`, with this build's generator and protocol versions.
    pub fn new(
        save_id: impl Into<String>,
        name: impl Into<String>,
        seed: u64,
        settings: impl Into<String>,
    ) -> Self {
        Self {
            save_id: save_id.into(),
            name: name.into(),
            seed,
            generator_version: planet_gen::GENERATOR_VERSION,
            protocol_version: net::PROTOCOL_VERSION,
            settings: settings.into(),
        }
    }
}

/// A body of the Solar system that a place belongs to (#613). One body exists today, the home
/// Planet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BodyRecord {
    pub body: BodyId,
    pub kind: String,
    pub numbers: String,
    pub radius: i32,
    pub map_size: u32,
}

/// A diverged brick snapshot read from or written to a Save, with the body it belongs to.
#[derive(Clone, Debug, PartialEq)]
pub struct DivergedBrick {
    pub body: BodyId,
    pub coord: BrickCoord,
    pub brick: Brick,
}

/// One Journal entry: its sequence number, the body its Edit changed and the wire codec's bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JournalRecord {
    pub seq: u64,
    pub body: BodyId,
    pub bytes: Vec<u8>,
}

/// The World clock in absolute seconds, with the day's length to turn it back into a
/// [`sim::WorldClock`].
#[derive(Clone, Debug, PartialEq)]
pub struct ClockRecord {
    pub body: BodyId,
    pub seconds: f64,
    pub day_length: f64,
}

pub(crate) fn edit_mode_name(mode: EditMode) -> &'static str {
    match mode {
        EditMode::Dig => "dig",
        EditMode::Place => "place",
        EditMode::Smooth => "smooth",
        EditMode::Flatten => "flatten",
    }
}

pub(crate) fn edit_mode_from(name: &str) -> Result<EditMode, String> {
    match name {
        "dig" => Ok(EditMode::Dig),
        "place" => Ok(EditMode::Place),
        "smooth" => Ok(EditMode::Smooth),
        "flatten" => Ok(EditMode::Flatten),
        other => Err(format!("unknown tool {other:?}")),
    }
}

fn shape_id(shape: Shape) -> u8 {
    match shape {
        Shape::Sphere => 0,
        Shape::Cube => 1,
        Shape::Cylinder => 2,
    }
}

fn shape_from_id(id: u8) -> Result<Shape, String> {
    match id {
        0 => Ok(Shape::Sphere),
        1 => Ok(Shape::Cube),
        2 => Ok(Shape::Cylinder),
        other => Err(format!("unknown brush shape {other}")),
    }
}

pub(crate) fn alignment_name(alignment: Alignment) -> &'static str {
    match alignment {
        Alignment::Local => "local",
        Alignment::World => "world",
    }
}

pub(crate) fn alignment_from(name: &str) -> Result<Alignment, String> {
    match name {
        "local" => Ok(Alignment::Local),
        "world" => Ok(Alignment::World),
        other => Err(format!("unknown alignment {other:?}")),
    }
}

pub(crate) fn camera_mode_name(mode: CameraMode) -> &'static str {
    match mode {
        CameraMode::Walking => "walking",
        CameraMode::Noclip => "noclip",
    }
}

pub(crate) fn camera_mode_from(name: &str) -> Result<CameraMode, String> {
    match name {
        "walking" => Ok(CameraMode::Walking),
        "noclip" => Ok(CameraMode::Noclip),
        other => Err(format!("unknown camera mode {other:?}")),
    }
}

pub(crate) fn encode_f64s(values: &[f64]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len() * 8);
    for value in values {
        out.extend_from_slice(&value.to_bits().to_le_bytes());
    }
    out
}

pub(crate) fn decode_f64s(bytes: &[u8], count: usize, what: &str) -> Result<Vec<f64>, String> {
    if bytes.len() != count * 8 {
        return Err(format!(
            "{what} is {} bytes, not {}",
            bytes.len(),
            count * 8
        ));
    }
    Ok(bytes
        .chunks_exact(8)
        .map(|chunk| f64::from_bits(u64::from_le_bytes(chunk.try_into().expect("eight bytes"))))
        .collect())
}

/// The Brush column: shape, then radius little-endian.
pub(crate) fn encode_brush(shape: Shape, radius: u16) -> Vec<u8> {
    let [lo, hi] = radius.to_le_bytes();
    vec![shape_id(shape), lo, hi]
}

pub(crate) fn decode_brush(bytes: &[u8]) -> Result<(Shape, u16), String> {
    if bytes.len() != 3 {
        return Err(format!("brush is {} bytes, not 3", bytes.len()));
    }
    Ok((
        shape_from_id(bytes[0])?,
        u16::from_le_bytes([bytes[1], bytes[2]]),
    ))
}

/// A player's columns as SQLite stores them, in column order after `player`: body, position,
/// orientation, fly, tool, brush, alignment, material, camera mode.
pub(crate) struct PlayerColumns {
    pub body: i64,
    pub position: Vec<u8>,
    pub orientation: Vec<u8>,
    pub fly: i64,
    pub tool: &'static str,
    pub brush: Vec<u8>,
    pub alignment: &'static str,
    pub material: i64,
    pub camera_mode: &'static str,
}

pub(crate) fn player_columns(record: &PlayerRecord) -> PlayerColumns {
    PlayerColumns {
        body: i64::from(record.body.0),
        position: encode_f64s(&record.position),
        orientation: encode_f64s(&[record.yaw, record.pitch, record.roll]),
        fly: i64::from(record.fly),
        tool: edit_mode_name(record.tool),
        brush: encode_brush(record.shape, record.radius),
        alignment: alignment_name(record.alignment),
        material: i64::from(record.material.0),
        camera_mode: camera_mode_name(record.camera_mode),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn player_from_columns(
    body: i64,
    position: &[u8],
    orientation: &[u8],
    fly: i64,
    tool: &str,
    brush: &[u8],
    alignment: &str,
    material: i64,
    camera_mode: &str,
) -> Result<PlayerRecord, String> {
    let body = u16::try_from(body).map_err(|_| format!("body id {body} does not fit"))?;
    let position_f = decode_f64s(position, 3, "player position")?;
    let orientation_f = decode_f64s(orientation, 3, "player orientation")?;
    let (shape, radius) = decode_brush(brush)?;
    let material =
        u16::try_from(material).map_err(|_| format!("material {material} does not fit"))?;
    Ok(PlayerRecord {
        body: BodyId(body),
        position: [position_f[0], position_f[1], position_f[2]],
        yaw: orientation_f[0],
        pitch: orientation_f[1],
        roll: orientation_f[2],
        fly: fly != 0,
        tool: edit_mode_from(tool)?,
        shape,
        radius,
        alignment: alignment_from(alignment)?,
        material: Material(material),
        camera_mode: camera_mode_from(camera_mode)?,
    })
}

/// The zstd snapshot of a brick: `Brick::encode` at snapshot version [`SNAPSHOT_VERSION`],
/// compressed.
pub(crate) fn compress_brick(brick: &Brick) -> Result<Vec<u8>, String> {
    let raw = brick.encode();
    zstd::bulk::compress(&raw, 3).map_err(|e| format!("zstd compress: {e}"))
}

/// Undoes [`compress_brick`].
pub(crate) fn decompress_brick(bytes: &[u8]) -> Result<Brick, String> {
    // The largest raw brick snapshot: 1 tag + 64 occupancy + 2 palette length + at most 65535
    // palette entries (the table has about 65, but the column can say more) + 1 bits + indices.
    let raw =
        zstd::bulk::decompress(bytes, 1 << 20).map_err(|e| format!("zstd decompress: {e}"))?;
    Brick::decode(&raw).map_err(|e| format!("brick snapshot: {e}"))
}
