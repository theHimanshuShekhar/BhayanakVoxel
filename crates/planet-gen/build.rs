//! Build settings, the generator source fingerprint and the target folder for the test Planet
//! cache (`test_cache`).
//!
//! The cache is keyed by the build's settings and by the sources the Guard is compiled from, as
//! well as the commit, so a release and a debug build, or another target, optimisation level,
//! toolchain or source edit, never read each other's files. The source fingerprint is hashed
//! into the binary here, at build time, so a binary built from one source tree never writes a
//! file under another tree's key. The cache folder stays inside Cargo's target folder, in the
//! profile's folder, never in a user's cache folder.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

#[allow(dead_code)]
#[path = "src/test_cache/sources.rs"]
mod sources;

fn main() {
    // The settings below are read from the environment Cargo gives a build script.
    const ENV_NAMES: [&str; 15] = [
        "PROFILE",
        "OPT_LEVEL",
        "DEBUG",
        "TARGET",
        "HOST",
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_CFG_TARGET_ARCH",
        "CARGO_CFG_TARGET_OS",
        "CARGO_CFG_TARGET_ENV",
        "CARGO_CFG_TARGET_FAMILY",
        "CARGO_CFG_TARGET_VENDOR",
        "CARGO_CFG_TARGET_POINTER_WIDTH",
        "CARGO_CFG_TARGET_ENDIAN",
        "CARGO_CFG_TARGET_FEATURE",
    ];
    for name in ENV_NAMES {
        println!("cargo:rerun-if-env-changed={name}");
    }
    println!("cargo:rerun-if-env-changed=RUSTC");

    let out = PathBuf::from(env::var("OUT_DIR").expect("Cargo sets OUT_DIR"));
    // OUT_DIR is <target>/<profile>/build/<package>-<hash>/out (with the target triple after
    // <target> when --target is used), so the profile's folder is three ancestors up.
    let root = out
        .ancestors()
        .nth(3)
        .map(PathBuf::from)
        .unwrap_or_default();
    println!(
        "cargo:rustc-env=BHAYANAK_TEST_CACHE_ROOT={}",
        root.display()
    );

    // The files the Guard is compiled from: the workspace manifest and lock file, the sources and
    // manifests of planet-gen and the workspace crates it depends on (brick-store, machine,
    // materials), and every TOML table and build script beside them.
    let manifest =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("Cargo sets CARGO_MANIFEST_DIR"));
    let workspace = manifest
        .ancestors()
        .nth(2)
        .expect("planet-gen is in the workspace's crates folder")
        .to_path_buf();
    let mut entries = vec!["Cargo.toml".to_string(), "Cargo.lock".to_string()];
    for name in ["planet-gen", "brick-store", "machine", "materials"] {
        let relative = format!("crates/{name}");
        entries.push(format!("{relative}/src"));
        let folder = workspace.join(&relative);
        let listing = fs::read_dir(&folder)
            .unwrap_or_else(|e| panic!("cannot read {}: {e}", folder.display()));
        for item in listing {
            let item =
                item.unwrap_or_else(|e| panic!("cannot read folder {}: {e}", folder.display()));
            let path = item.path();
            if !path.is_file() {
                continue;
            }
            let file_name = item
                .file_name()
                .into_string()
                .unwrap_or_else(|_| panic!("{} is not valid UTF-8", path.display()));
            if file_name == "build.rs" || file_name.ends_with(".toml") {
                entries.push(format!("{relative}/{file_name}"));
            }
        }
    }
    entries.sort();
    entries.dedup();
    for entry in &entries {
        println!("cargo:rerun-if-changed={}", workspace.join(entry).display());
    }
    let entry_refs: Vec<&str> = entries.iter().map(String::as_str).collect();
    let source_hash = sources::hash_sources(&workspace, &entry_refs)
        .unwrap_or_else(|e| panic!("cannot hash the generator sources: {e}"));
    println!("cargo:rustc-env=BHAYANAK_TEST_SOURCE_KEY={source_hash:016x}");

    let mut hash = sources::FNV_OFFSET;
    hash = sources::mix_bytes(hash, b"planet-gen-test-cache-settings-v1");
    for name in ENV_NAMES {
        hash = sources::mix_bytes(hash, name.as_bytes());
        hash = sources::mix_bytes(hash, b"=");
        hash = sources::mix_bytes(hash, env::var(name).unwrap_or_default().as_bytes());
        hash = sources::mix_bytes(hash, b"\0");
    }
    // Features are a build setting too: none changes a brick today, but a later one could.
    let mut features: Vec<String> = env::vars()
        .filter(|(key, _)| key.starts_with("CARGO_FEATURE_"))
        .map(|(key, _)| key)
        .collect();
    features.sort();
    for feature in features {
        hash = sources::mix_bytes(hash, feature.as_bytes());
        hash = sources::mix_bytes(hash, b"\0");
    }
    let rustc = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    if let Ok(output) = Command::new(rustc).arg("-vV").output() {
        hash = sources::mix_bytes(hash, &output.stdout);
    }
    println!("cargo:rustc-env=BHAYANAK_TEST_BUILD_KEY={hash:016x}");
}
