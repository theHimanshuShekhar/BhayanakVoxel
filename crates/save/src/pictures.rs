//! The saved pictures of a Save (#831, `docs/menus.md` "Saved pictures"): the player's view when
//! they last left it, at most [`PICTURES_KEPT`] of them, newest first.
//!
//! They are the player's view and not part of the Save, so they live beside the Saves
//! (`<data>/pictures/<save id>/`) and not inside one: a Backup or an export of a Save's folder
//! takes none of them. A picture is a PNG file named by its number, which only grows, so the
//! newest is the highest whatever the machine's clock says. The bytes are the caller's: this
//! crate does not encode images.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// How many pictures of one Save are kept. Keeping another removes the oldest.
pub const PICTURES_KEPT: usize = 3;

const EXTENSION: &str = "png";
/// A picture that is being written: never listed, and removed by the next write.
const PART: &str = "part";

/// The pictures of the Save with `save_id`, newest first: at most [`PICTURES_KEPT`] PNG files.
/// Empty where the Save has none, as one does that no player has left yet. Home shows all of
/// them for the last Save played, the list of Worlds the first.
pub fn pictures_of(data_dir: &Path, save_id: &str) -> Vec<PathBuf> {
    let mut found = numbered(&crate::pictures_dir(data_dir, save_id));
    found.truncate(PICTURES_KEPT);
    found.into_iter().map(|(_, path)| path).collect()
}

/// Keeps `bytes`, a PNG file, as the newest picture in `folder` and removes all but the newest
/// [`PICTURES_KEPT`].
///
/// The picture is written beside the others, flushed to disk and then renamed into place, and
/// nothing is removed until it is there: a write that fails, or a process that ends part way,
/// leaves the older pictures as they were.
pub fn keep_picture(folder: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    keep_with(folder, |file| file.write_all(bytes))
}

/// [`keep_picture`], with the write of the file's bytes given, so that a test can fail it.
fn keep_with(
    folder: &Path,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<PathBuf> {
    fs::create_dir_all(folder)?;
    // What a process that was ended part way left behind.
    remove_parts(folder);
    let number = numbered(folder)
        .first()
        .map_or(1, |&(newest, _)| newest + 1);
    let path = folder.join(format!("{number:08}.{EXTENSION}"));
    let part = folder.join(format!("{number:08}.{}.{PART}", std::process::id()));
    let written = File::create_new(&part)
        .and_then(|mut file| {
            write(&mut file)?;
            // A full disk may only be said here, where the bytes are given their place.
            file.sync_all()
        })
        .and_then(|()| fs::rename(&part, &path));
    if let Err(error) = written {
        let _ = fs::remove_file(&part);
        return Err(error);
    }
    // The rename is on disk once the folder is. Windows cannot open a folder for this.
    if let Ok(folder) = File::open(folder) {
        let _ = folder.sync_all();
    }
    for (_, old) in numbered(folder).into_iter().skip(PICTURES_KEPT) {
        if let Err(error) = fs::remove_file(&old) {
            eprintln!("cannot remove the old picture {}: {error}", old.display());
        }
    }
    Ok(path)
}

/// Every picture file in `folder` with its number, newest first.
fn numbered(folder: &Path) -> Vec<(u64, PathBuf)> {
    let mut found: Vec<(u64, PathBuf)> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension()? != EXTENSION {
                return None;
            }
            let number = path.file_stem()?.to_str()?.parse().ok()?;
            Some((number, path))
        })
        .collect();
    found.sort_by_key(|&(number, _)| std::cmp::Reverse(number));
    found
}

fn remove_parts(folder: &Path) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|extension| extension == PART) {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Meta, create, database_path, open, pictures_dir, save_dir};

    fn test_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("bhayanak-pictures-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Every file under `folder` with its bytes, in path order.
    fn contents(folder: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let mut found: Vec<_> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| {
                let path = entry.unwrap().path();
                let bytes = fs::read(&path).unwrap();
                (path, bytes)
            })
            .collect();
        found.sort();
        found
    }

    fn bytes_of(pictures: &[PathBuf]) -> Vec<Vec<u8>> {
        pictures
            .iter()
            .map(|path| fs::read(path).unwrap())
            .collect()
    }

    #[test]
    fn a_fourth_picture_removes_the_oldest() {
        let data = test_dir("fourth");
        let folder = pictures_dir(&data, "a");
        assert!(
            pictures_of(&data, "a").is_empty(),
            "no picture before the first"
        );
        for name in [b"one", b"two"] {
            keep_picture(&folder, name).unwrap();
        }
        assert_eq!(bytes_of(&pictures_of(&data, "a")), [b"two", b"one"]);
        keep_picture(&folder, b"three").unwrap();
        keep_picture(&folder, b"four").unwrap();
        assert_eq!(
            bytes_of(&pictures_of(&data, "a")),
            [&b"four"[..], b"three", b"two"]
        );
        assert_eq!(contents(&folder).len(), PICTURES_KEPT);
        // Another Save's pictures are its own.
        assert!(pictures_of(&data, "b").is_empty());
        let _ = fs::remove_dir_all(data);
    }

    #[test]
    fn a_picture_is_kept_outside_the_save() {
        let data = test_dir("outside");
        assert!(!pictures_dir(&data, "a").starts_with(save_dir(&data, "a")));
        assert!(!pictures_dir(&data, "a").starts_with(crate::saves_root(&data)));
        let _ = fs::remove_dir_all(data);
    }

    #[test]
    fn a_write_that_fails_leaves_the_older_pictures_and_the_save_as_they_were() {
        let data = test_dir("full-disk");
        let folder = save_dir(&data, "a");
        let meta = Meta::new("a", "A", 7, "settings");
        let mut save = create(&folder, &meta, &[]).unwrap();
        save.finish().unwrap();
        let pictures = save.pictures_dir().expect("a Save in the data folder");
        assert_eq!(pictures, pictures_dir(&data, "a"));
        for name in [b"one", b"two", b"six"] {
            keep_picture(&pictures, name).unwrap();
        }
        let before = (contents(&pictures), contents(&folder));

        // The disk fills after part of the picture is written.
        let error = keep_with(&pictures, |file| {
            file.write_all(b"half of a pic")?;
            Err(io::Error::from(io::ErrorKind::StorageFull))
        })
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::StorageFull);
        assert_eq!(
            (contents(&pictures), contents(&folder)),
            before,
            "nothing changed, and no half of a picture is left"
        );
        assert!(open(&folder).is_ok(), "the Save still opens");
        assert!(database_path(&folder).exists());
        let _ = fs::remove_dir_all(data);
    }

    #[test]
    fn the_half_of_a_picture_that_an_ended_process_left_is_not_listed_and_is_removed() {
        let data = test_dir("ended");
        let folder = pictures_dir(&data, "a");
        keep_picture(&folder, b"one").unwrap();
        let left = folder.join("00000002.1.part");
        fs::write(&left, b"half").unwrap();
        assert_eq!(bytes_of(&pictures_of(&data, "a")), [b"one"]);
        keep_picture(&folder, b"two").unwrap();
        assert!(!left.exists());
        assert_eq!(bytes_of(&pictures_of(&data, "a")), [b"two", b"one"]);
        let _ = fs::remove_dir_all(data);
    }
}
