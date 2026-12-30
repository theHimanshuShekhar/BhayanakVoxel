//! Build settings and the target folder for the test Planet cache (`test_cache`).
//!
//! The cache is keyed by the build's settings as well as the commit, so a release and a debug
//! build, or another target, optimisation level or toolchain, never read each other's files. It
//! is kept inside Cargo's target folder, in the profile's folder, never in a user's cache folder.

use std::env;
use std::path::PathBuf;
use std::process::Command;

fn mix(mut hash: u64, bytes: &[u8]) -> u64 {
    for &byte in bytes {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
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

    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    hash = mix(hash, b"planet-gen-test-cache-settings-v1");
    for name in ENV_NAMES {
        hash = mix(hash, name.as_bytes());
        hash = mix(hash, b"=");
        hash = mix(hash, env::var(name).unwrap_or_default().as_bytes());
        hash = mix(hash, b"\0");
    }
    // Features are a build setting too: none changes a brick today, but a later one could.
    let mut features: Vec<String> = env::vars()
        .filter(|(key, _)| key.starts_with("CARGO_FEATURE_"))
        .map(|(key, _)| key)
        .collect();
    features.sort();
    for feature in features {
        hash = mix(hash, feature.as_bytes());
        hash = mix(hash, b"\0");
    }
    let rustc = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    if let Ok(output) = Command::new(rustc).arg("-vV").output() {
        hash = mix(hash, &output.stdout);
    }
    println!("cargo:rustc-env=BHAYANAK_TEST_BUILD_KEY={hash:016x}");
}
