//! Hashing shared by `build.rs` and `test_cache` (`#[path]` included in both).
//!
//! The build script hashes the generator's sources into the cache key. Tests call the same
//! functions to check the commit lookup and the source hash.

use std::fs;
use std::path::{Component, Path};
use std::process::Command;

/// The offset of the FNV-1a hash used for keys.
pub const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;

/// Mixes a word into an FNV-1a hash.
pub fn mix(mut hash: u64, word: u64) -> u64 {
    for byte in word.to_le_bytes() {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Mixes bytes into an FNV-1a hash.
pub fn mix_bytes(mut hash: u64, bytes: &[u8]) -> u64 {
    for &byte in bytes {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// The commit of the repository at `dir`, or `None` if `dir` is not a git repository or git
/// cannot be run. It ignores untracked files and edits: only the commit name is returned.
pub fn commit_of(dir: &Path) -> Option<String> {
    let output = Command::new("git")
        .args(["--no-optional-locks", "-C"])
        .arg(dir)
        .args(["rev-parse", "--verify", "--quiet", "HEAD"])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let oid = String::from_utf8(output.stdout).ok()?;
    let oid = oid.trim();
    (!oid.is_empty()).then(|| oid.to_string())
}

/// The sorted relative paths (`/` separators) of every file under `entries`, which are relative
/// to `root`. An entry is a file or a folder. Fails if an entry is missing or cannot be read.
pub fn files_under(root: &Path, entries: &[&str]) -> Result<Vec<String>, String> {
    let mut files = Vec::new();
    for entry in entries {
        collect(root, &root.join(entry), &mut files)?;
    }
    files.sort();
    files.dedup();
    Ok(files)
}

fn collect(root: &Path, path: &Path, files: &mut Vec<String>) -> Result<(), String> {
    let meta = fs::metadata(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if meta.is_dir() {
        let listing = fs::read_dir(path)
            .map_err(|e| format!("cannot read folder {}: {e}", path.display()))?;
        for item in listing {
            let item = item.map_err(|e| format!("cannot read folder {}: {e}", path.display()))?;
            collect(root, &item.path(), files)?;
        }
    } else if meta.is_file() {
        let relative = path
            .strip_prefix(root)
            .map_err(|e| format!("{} is not under {}: {e}", path.display(), root.display()))?;
        let mut parts = Vec::new();
        for part in relative.components() {
            match part {
                Component::Normal(part) => {
                    let part = part
                        .to_str()
                        .ok_or_else(|| format!("{} is not valid UTF-8", path.display()))?;
                    parts.push(part);
                }
                _ => {
                    return Err(format!(
                        "{} is not a plain path under {}",
                        path.display(),
                        root.display()
                    ));
                }
            }
        }
        files.push(parts.join("/"));
    } else {
        return Err(format!("{} is neither a file nor a folder", path.display()));
    }
    Ok(())
}

/// A hash of the relative paths (`/` separators, sorted) and contents of every file under
/// `entries`, which are relative to `root`. Fails if an entry or file cannot be read.
pub fn hash_sources(root: &Path, entries: &[&str]) -> Result<u64, String> {
    let files = files_under(root, entries)?;
    let mut hash = mix_bytes(FNV_OFFSET, b"planet-gen-sources-v1");
    hash = mix(hash, files.len() as u64);
    for relative in &files {
        let path = root.join(relative);
        let bytes = fs::read(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        hash = mix(hash, relative.len() as u64);
        hash = mix_bytes(hash, relative.as_bytes());
        hash = mix(hash, bytes.len() as u64);
        hash = mix_bytes(hash, &bytes);
    }
    Ok(hash)
}
