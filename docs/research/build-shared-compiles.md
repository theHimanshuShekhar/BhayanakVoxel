# How worktrees can safely reuse each other's compiled Rust

Research for #753 (map #750), 2026-12-31. Nothing was built or compiled. Nothing on the machine was changed.

## Answer

- **Keep one target folder per worktree. Share through sccache.** Tell sccache to ignore each worktree's own folder (`SCCACHE_BASEDIRS`).
- **Add one guard** (`SCCACHE_BASEDIRS_VERBATIM_ENV_DEPS`). Without it, a crate that records its own folder could get another worktree's folder.
- **Both settings can live in a committed `.cargo/config.toml`.** No server restart. No machine change.
- **No path remapping is needed** for correct results. Backtraces may name another worktree's files.
- **PR #748 needs a change or the guard** before we turn this on. See "The danger".
- **Not yet proven by a run.** The experiment at the end proves both gain and safety.

## How to read the marks

- **[source]** I read it in the source code.
- **[doc]** A document says it. I did not check it in code.
- **[seen]** I read it from files or settings on the dev box.
- **[inferred]** My conclusion. A run should confirm it.

Versions: sccache tag `v0.22.0` (commit `2a13e445`), Cargo commit `5f94df4` (the installed Cargo 1.99.1). Base links:

- sccache: <https://github.com/mozilla/sccache/blob/v0.22.0/>
- Cargo: <https://github.com/rust-lang/cargo/blob/5f94df4/>

## Why worktrees miss today

sccache puts the folder that rustc runs in, and several values that hold paths, into each cache key. Two worktrees have different paths, so their keys differ. [source: `src/compiler/rust.rs:2066-2385`]

The dev box sets no base folders (`Base directories: (none)`). Since the last server restart it shows 11 hits in 30 cacheable compiles. That is a small sample. [seen: `sccache --show-stats`]

I compared the libraries in six existing worktrees. 252 file names had identical bytes everywhere. 52 differed. [seen]

- The 52 include `wgpu`, `naga`, `winit`, `egui` and `vello`, which are slow to build.
- All of them are our own crates, crates that read `OUT_DIR` (`serde`, `thiserror` and others), or crates that depend on those.
- So one path-bound crate low in the tree makes everything above it miss. [inferred]

The worktrees were not all at the same commit, so this shows a pattern, not a hit rate.

## 1. The sccache settings

All four exist in 0.22.0. None is newer.

| Setting | What it does for Rust | Source |
|---|---|---|
| `SCCACHE_BASEDIRS` | Removes these folder prefixes before hashing. `:` separates them. They must be absolute. **Read from each compile's environment**, where it replaces the server's value. | [doc `docs/Configuration.md:215`] [source `rust.rs:2066-2385`] |
| `SCCACHE_BASEDIRS_GIT_ROOT` | **Nothing.** It only works for C and C++. | [source: used only in `src/compiler/c.rs:505-508`] [doc `Configuration.md:216`] |
| `SCCACHE_BASEDIRS_VERBATIM_ENV_DEPS` | Named `env!` / `option_env!` values are hashed in full. Works only when base folders are set. | [doc `Configuration.md:217`] [source `rust.rs`, `basedirs_verbatim_env_deps`] |
| `SCCACHE_CACHE_PROC_MACROS` | With the exact value `1`, also caches proc-macro crates. | [doc `Configuration.md:213`] [source `rust.rs`, `cache_proc_macros`] |

### What goes into the Rust key

All [source], `src/compiler/rust.rs:2066-2385`:

1. A cache format version (`7`) and digests of the compiler.
2. The rustc arguments. `--extern`, `-L`, `--check-cfg`, `--out-dir` and `--diagnostic-width` are left out. Base folders are removed from the rest.
3. The **contents** of every source file that rustc lists as read. This includes `include_str!` files.
4. The contents of the dependency libraries, static libraries and any target file.
5. Every environment value that the crate read with `env!` or `option_env!`. Base folders are removed, unless the name is on the verbatim list.
6. All `CARGO_*` variables, apart from a few such as `CARGO_TARGET_DIR`. Base folders are removed.
7. The folder rustc runs in. Base folders are removed.

### Is path remapping needed?

No, not for correct results or for hits. [inferred from the points below]

- **Panic messages and `file!()`** in our crates are already relative. Cargo runs rustc at the workspace root and passes relative file paths. [source: Cargo `src/util/workspace.rs`, `path_args`]
- **Crates from the registry** have the same path in every worktree.
- **Debug information** does keep the full folder. A hit returns a library built in the first worktree. So backtraces and debuggers may name that worktree's files. [doc: sccache `README.md`, "Sharing the cache between git worktrees"] [seen: our libraries contain their worktree path]
- **`trim-paths`** is not on stable 1.99.1. [doc: Cargo `doc/book/src/reference/unstable.md`]
- **`--remap-path-prefix`** works on stable, but needs each worktree's absolute path. A Cargo config file cannot fill that into `RUSTFLAGS`. It would need a wrapper change. sccache would still share, because it removes base folders from the flag too. [source: `src/util.rs`, `strip_basedirs_from_arg`]

sccache also runs rustc locally to list the files each crate reads, and writes that list itself. So Cargo in one worktree never tracks another worktree's files through a cache hit. [source: `rust.rs:2430-2465`]

## 2. The danger: a crate that records its own folder

With base folders set, worktree A and worktree B get the same key. If a library stores `env!("CARGO_MANIFEST_DIR")`, B receives A's folder. B's code then reads A's files. sccache's own document warns of this. [doc: `docs/Rust.md`]

### Every such place on `main`

sccache does **not** cache programs (`bin`) or test programs. Each worktree builds those itself. [source: `rust.rs:1894-1927`] So code that exists only in them cannot cross worktrees.

| Place | Built into | Protected by |
|---|---|---|
| `env!("CARGO_MANIFEST_DIR")`: `bins/client/src/bench/crystals.rs:217`, `:491`; `bench/landscape.rs:316`; `bench/lookdev/at.rs:539`, `:654` | `client` program and its tests | not cached |
| `env!("CARGO_MANIFEST_DIR")`: `bins/client/src/bindings.rs:1106`, `:1115`; `showcase/places.rs:126`; `showcase/script.rs:351` | `client` tests | not cached |
| `env!("CARGO_MANIFEST_DIR")`: `crates/render/src/profiler.rs:397`; `crates/render/src/shaders.rs:959`, `:1414` | `render` unit tests (test-only code) | not cached |
| `env!("CARGO_MANIFEST_DIR")`: `crates/render/tests/common/mod.rs:58`, `:65`; `render/tests/golden.rs:218`; `brick-store/tests/one_voxel_size.rs:21` | integration tests | not cached |
| `env!("CARGO_BIN_EXE_client")`: `bins/client/tests/bench.rs:24` | integration test | not cached |
| `option_env!("GITHUB_SHA")`, `env!("CARGO_PKG_VERSION")`: `bench/convergence.rs:779-780`, `bench/mod.rs:489-490` | `client` program | not paths |
| `include_str!`: shaders, TOML tables, one ADR | libraries, programs, tests | file contents are in the key |
| `include_bytes!`, `include!`, `file!()` | none in our code | nothing needed |
| `OUT_DIR`, build scripts | none in our crates (`planet/trees/build.rs` is a normal module) | nothing needed |
| `std::env::current_exe` in two tests | read while the test runs | safe |
| `third_party/` | no `env!` or `include` uses | nothing needed |

**Today no cacheable library of ours records its folder.** Existing dependency lists confirm it: our libraries read only `CLIPPY_*` values. [seen] But **nothing enforces** this. One new line in a library would break it. The guard setting is the safety net.

### Dependencies

- `libsqlite3-sys`, `serde`, `serde_core`, `thiserror`, `unicode-general-category`, `x11-dl` and `zstd-sys` use `OUT_DIR`. All use it only to `include!` generated files, so no path stays as a value. The file contents are in the key. [seen: registry source]
- **Do not put `OUT_DIR` on the verbatim list.** It would stop sharing these and everything above them. [doc: `docs/Rust.md`]
- Registry crates that read `CARGO_MANIFEST_DIR` sit at the same path in every worktree. That is harmless.
- A proc macro that reads a path while it runs is not covered by either setting. [doc: `docs/Rust.md`] I know of none that affects us. [inferred]

### PR #748 adds a real case

PR #748 (open, head `8fe90df8`) adds `crates/planet-gen/build.rs` and `pub mod test_cache`. That module is compiled into the **cacheable** `planet-gen` library. It records:

- `env!("BHAYANAK_TEST_CACHE_ROOT")` (`test_cache.rs:155`): a folder inside `target/`.
- `env!("CARGO_MANIFEST_DIR")` (`:165`): used to ask git for the commit.
- `env!("BHAYANAK_TEST_BUILD_KEY")` (`:203`): not a path.

With base folders and no guard, B's tests would ask **A's** git for the commit and use **A's** cache file. If A has moved to other code, B could store its own data under A's commit. A would then read wrong data. [inferred from source]

Two fixes:

1. **Better:** read both paths while the test runs (`std::env::var("CARGO_MANIFEST_DIR")`, and `std::env::current_exe()` for the cache folder). Nothing is recorded, so `planet-gen` stays shareable.
2. **Quick:** add `BHAYANAK_TEST_CACHE_ROOT` to the verbatim list. Then `planet-gen`, `sim`, `render` and everything above them miss in each new worktree.

## 3. Cargo's own options (stable 1.99.1)

| Option | Stable? | Verdict |
|---|---|---|
| One shared `target-dir` | yes | **Do not use.** It gave us wrong results. |
| Split `build-dir` from `target-dir` | yes, since 1.91 | No gain with `{workspace-path-hash}` (one per worktree). With one fixed folder, same danger as above. |
| Checksum freshness (`-Z checksum-freshness`) | no, nightly | Not available. Build scripts would still use file times. |
| `trim-paths` | no, nightly | Not available. |
| `[env]` in `.cargo/config.toml` | yes | **Use it.** It reaches rustc and so the sccache wrapper. |

Sources: Cargo `doc/book/src/reference/unstable.md` and `config.md` [doc]; `src/compiler/compilation.rs`, `apply_env_config` [source].

### Why the shared target folder went wrong

- A workspace crate gets the same internal name in every worktree. [source: `src/workspace/source_id.rs:553`; `compilation_files.rs`, `compute_metadata`]
- Cargo decides "up to date" by comparing file times, using relative paths. A file that is older than the last build output counts as unchanged. [source: `src/compiler/fingerprint/mod.rs`, `find_stale_file`]
- So if branch B's files are older than A's build, Cargo keeps A's build. [inferred]

## 4. What cannot be cached

sccache caches only `rlib` and `staticlib`, plus proc macros if we ask. [source: `rust.rs:1785-1933`] These are built in every worktree:

- every test program: each library's unit tests and each file in `tests/`;
- programs: `client`, `server`, `prefetch-sim`;
- examples, which `cargo test` builds by default;
- build scripts, and the work they do when they run;
- all linking;
- proc macros, unless `SCCACHE_CACHE_PROC_MACROS=1`;
- documentation tests.

`cargo check` and `clippy` on libraries: the document says they are not cached ("`link` must be present"). The 0.22.0 code accepts them. [doc `docs/Rust.md`] [source `rust.rs:1891`, `:1930`] The experiment can settle this.

A changed crate and everything that depends on it still compiles again.

**I do not know what share of build time remains.** There are no timing reports on the box. The test programs are large (137–178 MiB each), so linking may be a large share. [seen; inferred]

## Recommendation, in order

### 1. Add `.cargo/config.toml` to the repository

```toml
[env]
# The checkout's own folder, whatever it is. sccache removes it from cache keys.
SCCACHE_BASEDIRS = { value = "", relative = true }
# Hash these in full, so a library can never receive another checkout's path.
SCCACHE_BASEDIRS_VERBATIM_ENV_DEPS = "CARGO_MANIFEST_DIR,CARGO_MANIFEST_PATH"
```

- `relative = true` turns the empty value into the folder that holds `.cargo`. [doc: Cargo `config.md`, `[env]`] Using an empty value this way is **[inferred]**. The experiment must check it.
- A variable already set in the shell wins. None is set today. [seen]
- Machines without sccache ignore these.
- The guard costs nothing on `main`, because no cacheable crate of ours reads these values.
- Each worktree gets this only once its branch has the file.

### 2. Settle PR #748

Use fix 1 above. If it merges unchanged, add `BHAYANAK_TEST_CACHE_ROOT` to the verbatim list in the same change.

### 3. Keep the guard honest

Keep the canary test from the experiment, or add a check that fails when `env!("CARGO_MANIFEST_DIR")` appears in library code outside tests.

### 4. Optional, after measuring

- `SCCACHE_CACHE_PROC_MACROS = "1"`: small gain. The proc-macro files are already identical across worktrees, so they cause no misses. [seen]
- Path remapping: only if wrong paths in backtraces cause trouble.

### Do not

Do not share a target or build folder. Do not rely on `SCCACHE_BASEDIRS_GIT_ROOT`.

## The experiment

Run a private sccache server, so the shared one is not touched: set `SCCACHE_DIR` to an empty folder and `SCCACHE_SERVER_UDS` to a new socket. Make two fresh worktrees, A and B, at the same commit.

**Canary** (temporary, in both): in `crates/materials`, add `pub const CANARY: &str = env!("CARGO_MANIFEST_DIR");` and a test **in `tests/`** that asserts it equals `std::env::var("CARGO_MANIFEST_DIR")`.

Run `cargo test --workspace --no-run --timings` in A, then `sccache -z`, then the same in B. Then run the canary test in B. Do this three times, each with an empty cache and empty target folders:

| Round | Settings | Expected in B |
|---|---|---|
| 1 | today's | few hits for the slow crates; canary passes |
| 2 | base folders only | many more hits; **canary fails** |
| 3 | base folders and guard | many hits; canary passes |

Round 2 proves that the danger is real. Round 3 proves that the guard stops it.

**Gain:** compare B's hits, misses, wall time and CPU time between rounds 1 and 3. The timing report shows how much is left in test programs and linking.

**Safety, after round 3, in B:**

1. Change one `.wgsl` file. `render` must miss.
2. Search B's test programs for A's folder. It should appear only in debug information.
3. B's `.d` files must name no file under A.
4. Run the determinism and golden tests. All hashes must match.
5. Run `cargo clippy` in A and B and read the statistics.

## Open doubts

- The empty `relative` value has not been run.
- The hit rate after the change is not known. The library comparison only suggests it.
- The time left in test programs and linking is not measured.
- Code added after this date can record a path. Check again before relying on the table.
