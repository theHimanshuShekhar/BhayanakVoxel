//! Core Save for BhayanakVoxel (#62): one SQLite `world.db` per Save.

pub mod load;
pub mod paths;
pub mod pictures;
pub mod schema;
pub mod writer;

pub use load::{LoadedSave, Restored, apply_to_store, apply_to_store_collect};
pub use paths::{
    DATA_VAR, data_dir, data_dir_in, database_path, pictures_dir, save_dir, saves_root,
};
pub use pictures::{PICTURES_KEPT, keep_picture, pictures_of};
pub use schema::{BodyRecord, ClockRecord, DivergedBrick, JournalRecord, Meta, SCHEMA_VERSION};
pub use writer::{
    JOURNAL_FLUSH, OpenedSave, Save, SaveError, SaveOpen, SaveSummary, create, create_new,
    find_or_create, is_busy, list, open,
};
