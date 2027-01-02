//! Where Saves live (#62): the game's data folder, apart from the caches, with one folder per
//! Save named by its fixed Save id.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Names the game's data folder for a test or a tool (`BHAYANAK_DATA_DIR`).
pub const DATA_VAR: &str = "BHAYANAK_DATA_DIR";

const DIRECTORY: &str = "BhayanakVoxel";
const SAVES: &str = "saves";
const DATABASE: &str = "world.db";
const PICTURES: &str = "pictures";

/// The game's data folder, given the environment (`var` reads a variable): `BHAYANAK_DATA_DIR`
/// if set, else the per-user data directory. `None` where there is no home to keep data in.
///
/// The caches live elsewhere (`planet_gen::world_map::cache`), so clearing a cache never touches
/// a Save.
pub fn data_dir_in(var: impl Fn(&str) -> Option<OsString>, windows: bool) -> Option<PathBuf> {
    let set = |name: &str| var(name).filter(|v| !v.is_empty());
    if let Some(path) = set(DATA_VAR) {
        return Some(PathBuf::from(path));
    }
    let directory = if windows {
        PathBuf::from(set("LOCALAPPDATA")?)
    } else if let Some(data) = set("XDG_DATA_HOME") {
        PathBuf::from(data)
    } else {
        PathBuf::from(set("HOME")?).join(".local").join("share")
    };
    Some(directory.join(DIRECTORY))
}

/// Where this machine keeps the game's data folder (see [`data_dir_in`]).
pub fn data_dir() -> Option<PathBuf> {
    data_dir_in(|name| std::env::var_os(name), cfg!(windows))
}

/// The folder that holds every Save: `<data>/saves`.
pub fn saves_root(data_dir: &Path) -> PathBuf {
    data_dir.join(SAVES)
}

/// The folder of the Save with `save_id`: `<data>/saves/<id>`. A rename changes only the name in
/// `meta`, never the folder.
pub fn save_dir(data_dir: &Path, save_id: &str) -> PathBuf {
    saves_root(data_dir).join(save_id)
}

/// The folder of the saved pictures of the Save with `save_id`: `<data>/pictures/<id>`, outside the
/// Save, so that no Backup or export of it takes them (see [`crate::pictures`]).
pub fn pictures_dir(data_dir: &Path, save_id: &str) -> PathBuf {
    data_dir.join(PICTURES).join(save_id)
}

/// The SQLite database of a Save: `<save dir>/world.db`.
pub fn database_path(save_dir: &Path) -> PathBuf {
    save_dir.join(DATABASE)
}
