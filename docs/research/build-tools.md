# Faster linkers and compiler options for dev and test builds

Issue: [#752](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/752), part of map [#750](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/750). Researched 2026-12-31. Pinned Rust: 1.99.1.

## Short answer

- **No linker change is a big win on Linux.** Rust 1.99.1 already links with `rust-lld` there.
- **The cheap stable things to try** are: `rust-lld` on Windows, no debug information for dependencies, incremental builds in agent worktrees, and one test binary for `render`.
- **Skip Cranelift.** It needs nightly Rust, and it could change what tests see.
- **Wait for the parallel front end.** It needs nightly Rust today.
- Nothing here was built or timed. Every gain below comes from someone else's project. [#751](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/751) should set the order of experiments.

Labels: **[checked]** I read it in the source, this repository or an installed toolchain. **[doc]** a document or post says so. **[inference]** my reasoning. **[unverified]** I could not confirm it.

## Verdicts

| Option | Stable on 1.99.1? | Who installs what | Could results change? | Verdict |
|---|---|---|---|---|
| `rust-lld`, Windows | Setting is stable; not the default | Nothing: it is in the toolchain | Not expected | **Try** |
| No debug info for dependencies | Yes | Nothing | No | **Try** |
| Incremental + sccache `cache` mode | Yes | Nothing on the dev box | Not expected | **Try** (agent worktrees) |
| One test binary per crate | Yes (code change) | Nothing | Test sharing can change | **Try** (`render` first) |
| `mold`, Linux | Yes, through `link-arg` | You: `apt install mold` | Not expected | Later |
| `wild`, Linux | Yes, through `link-arg` | You: binary from GitHub | Not expected | Later |
| `mold`, Windows | Very new | A separate program | Unknown | Skip |
| Parallel front end | No (nightly) | Nightly toolchain | Diagnostics order can vary | Later |
| Cranelift | No (nightly) | Nightly and a component | Yes, possibly | Skip |
| `debug = "none"` for our crates | Yes | Nothing | No | Skip |
| `split-debuginfo` | Yes on Linux | Nothing | No | Skip |

## 1. Linkers

### What 1.99.1 uses by default

- **Linux (`x86_64-unknown-linux-gnu`): the bundled `rust-lld`, since Rust 1.90.0** (2025-09-18). [doc: [release notes](https://github.com/rust-lang/rust/blob/1.99.1/RELEASES.md), [PR 140525](https://github.com/rust-lang/rust/pull/140525), [blog](https://blog.rust-lang.org/2025/09/01/rust-lld-on-1.90.0-stable/)]
  - `rustc` still calls `gcc`, and passes `-fuse-ld=lld`. It drops that if the C compiler is too old. [doc: [codegen options](https://doc.rust-lang.org/rustc/codegen-options/index.html#linker-features)]
  - So the dev box's GNU ld 2.44 does **not** link our Rust binaries, although no `lld` is installed there. [checked by a run on 2026-12-31: a small program's `.comment` section names `LLD 23.1.1`]
  - To go back: `-C linker-features=-lld`. [doc: same page]
- **Windows (`x86_64-pc-windows-msvc`): Microsoft's `link.exe`.** Making `rust-lld` the default is still an open task. [doc: [rust#71520](https://github.com/rust-lang/rust/issues/71520), open on 2026-12-31]

### `rust-lld` on Windows

- **Needs:** nothing new. `rust-lld.exe` is already in the 1.99.1 toolchain on the Windows PC. [checked] The Visual Studio build tools are still needed for the C runtime libraries. [doc: comments on rust#71520]
- **Turn on:** `linker = "rust-lld"` for the target ([rust#71520](https://github.com/rust-lang/rust/issues/71520)). `rustc` reads the linker's kind from its file name. [checked: [link.rs](https://github.com/rust-lang/rust/blob/1.99.1/compiler/rustc_codegen_ssa/src/back/link.rs)]
- **Gain:** modest. One user's timing (Rust 1.96.0, ripgrep, one-line rebuild): 1.71 s to 1.50 s; the link step 1.02 s to 0.71 s. A hello-world build was 13 ms slower. [doc: latest comment on rust#71520, 2026-11-06; not repeated by me]
- **Risk:** a known failure with duplicate symbols in MSVC test builds that use `libz-sys` ([rust#139821](https://github.com/rust-lang/rust/issues/139821), open). Our `Cargo.lock` has no `libz-sys`. [checked]
- `rustc` asks the MSVC-style linker for a PDB either way (`/DEBUG`). [checked: [linker.rs](https://github.com/rust-lang/rust/blob/1.99.1/compiler/rustc_codegen_ssa/src/back/linker.rs)]

### `mold` and `wild`

- **`mold`** (3.1.0, 2026-12-24). Its own August 2026 tests on large C++ programs: 4.9 times faster than `lld`, 1.9 times faster than `wild`, on a 64-core machine. [doc: [README](https://github.com/rui314/mold)]
  - On Rust the saving is far smaller. One blog measured the link alone: `rust-lld` to `mold` saved 25 ms on ripgrep and about 90 ms on cargo (release builds). [doc: [third party](https://efraingaray.com/en/blog/wild-vs-mold-rust/), one machine]
  - **Needs:** Debian 13 packages 2.37.1 ([Debian sources](https://sources.debian.org/src/mold/)). GCC 12.1 or later accepts `-fuse-ld=mold`, so no `clang` is needed. [doc: mold README]
  - **Turn on:** `rustflags = ["-C", "link-arg=-fuse-ld=mold"]`. [doc: mold README] Check which linker really ran: `rustc` still adds its own `lld` path first, which can win over some other ways of choosing a linker. [doc: blog above]
  - **Windows:** `mold` 3.x has a new `link.exe` replacement ([coff/README](https://github.com/rui314/mold/blob/main/coff/README.md)). Too new.
- **`wild`** (0.11.0). Linux only, and no incremental linking yet. With GCC older than 16 it needs `clang`, or a `-B` directory holding a link named `ld`. [doc: [README](https://github.com/wild-linker/wild), [usage](https://github.com/wild-linker/wild/blob/main/USAGE.md)] Because of the point above, the `-B` way may silently keep `lld`. [inference]
- The [Rust Performance Book](https://nnethercote.github.io/perf-book/build-configuration.html#linking) says `mold` is often faster than `lld`, and `wild` may be faster still but is less mature. [doc] Cargo's [build guide](https://doc.rust-lang.org/cargo/guide/build-performance.html) says the Linux default is already fairly fast. [doc]

### "Dev and test only"

- Linker settings belong to a **target**, not to a profile. Per-profile `rustflags` is nightly only. [doc: [unstable features](https://doc.rust-lang.org/cargo/reference/unstable.html#profile-rustflags-option)]
- So do **not** commit these settings in `.cargo/config.toml`: release builds and CI checks would use them too. [inference]
- Instead, set them in the worker's shell, or pass `--config file.toml` on dev commands. [inference]
  - Windows: `CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER=rust-lld`
  - Linux: `CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS="-C link-arg=-fuse-ld=mold"`
- `RUSTFLAGS`, when set, replaces the target's flags; they do not add up. [doc: [config](https://doc.rust-lang.org/cargo/reference/config.html#buildrustflags)]
- The Windows PC also builds release benchmarks. Do not set a user-wide variable there. [inference]

## 2. One integration test binary per crate

- Each file in `tests/` is its own binary, so each one links again. `render` has 37, `sim` 8, `planet-gen` 4. [checked] `prefetch-sim` already uses one `suite` binary. [checked]
- **Published gain:** in Cargo itself, merging made the test suite compile 3 times faster and use a fifth of the disk. [doc: [matklad](https://matklad.github.io/2021/02/27/delete-cargo-integration-tests.html)] Our gain depends on how much of our build is linking. [unverified]
- **nextest filters change.** A binary ID is `crate::file` ([glossary](https://nexte.st/docs/glossary/#binary-id)). `binary_id(render::rings)` would become `binary_id(render::suite) & test(/^rings::/)`. [inference]
- **Also to update** [checked]:
  - `--test golden` and `--test hw_process_diagnosis` in CI, docs and code comments.
  - Keep `hw_process_diagnosis` and `hw_process_grouping` as separate binaries. They set things once per process.
  - `mod common;` moves to the top file. The CI shards (`hash:N/10`) will split the tests differently.
  - `streaming`, `rings` and `following` hold shared worlds. Under `cargo test`, one binary would run them together and use more memory. nextest is not affected: it runs each test in its own process.
- **Cost:** editing one test file recompiles the whole merged test crate. With incremental off, that could make a test edit slower. [inference] Measure both kinds of edit.

## 3. Cranelift and the parallel front end

### Cranelift

- **Nightly only.** It is a `rustup` component plus `-Zcodegen-backend`. [doc: [Readme](https://github.com/rust-lang/rustc_codegen_cranelift), Cargo [build guide](https://doc.rust-lang.org/cargo/guide/build-performance.html)]
- The code runs slower, so tests can take longer. [doc: build guide] Our slow part is running tests (see #750).
- On Windows, a panic cannot unwind, so builds use `panic=abort`. [doc: Readme, [issue 1567](https://github.com/rust-lang/rustc_codegen_cranelift/issues/1567)] Our code has about 30 uses of `should_panic` or `catch_unwind`. [checked]
- **Floating point could differ.**
  - It calls the system math library for `sin`, `powf` and others. [checked: [intrinsics](https://github.com/rust-lang/rust/blob/1.99.1/compiler/rustc_codegen_cranelift/src/intrinsics/mod.rs)] LLVM can also work some of these out while compiling, so the two could disagree. [inference]
  - It turns `fmuladd` ("fuse if it is faster") into a fused `fma`. LLVM on plain x86-64 would not fuse. [checked, same file; the second half is inference]
  - Rust does not promise the precision of these functions. [doc: [f64](https://doc.rust-lang.org/std/primitive.f64.html#method.sin)]
  - `planet-gen`, `sim` and `brick-store` ban them in `clippy.toml` and use `libm`. [checked] That lowers the risk for hashes. `render` and `client` have no such ban. [checked]
- A golden check built by another compiler than the released one proves less. [inference]

### Parallel front end

- **Not on stable 1.99.1.** `-Zthreads` is nightly. [doc: [goal page](https://goals.rust-lang.org/2026/parallel-front-end.html)]
- Nightly turned it on by default, with 2 threads, on 2026-11-14. [doc: [blog](https://blog.rust-lang.org/2026/11/16/enabling-parallel-frontend-on-nightly/)]
- The blog's figures for one crate from scratch with 8 threads: check 44% faster, debug build 36% faster. With 2 threads, debug 14% faster. **Incremental rebuilds only 3 to 5%.** It uses more memory, and the order of warnings can vary. [doc: same]
- It does not change code generation, so float results should not change. [inference] Wait until it is stable.

## 4. Less debug information

We already use `debug = "line-tables-only"` with no per-package override, so dependencies have line tables too. [checked: `Cargo.toml`]

- **Dependencies to `debug = false` (try).** Cargo's [build guide](https://doc.rust-lang.org/cargo/guide/build-performance.html) suggests exactly this, for faster code generation and linking and a smaller `target`. [doc]
  - **Lose:** file and line for dependency frames (`wgpu` and others) in a panic backtrace. Function names should stay. Our own frames keep lines. [inference]
  - **Gain:** no published figure for line tables to none on dependencies. [unverified] The known figures compare **full** debug information with none: up to 30 to 40% faster. [doc: [Kobzol](https://kobzol.github.io/rust/rustc/2025/05/20/disable-debuginfo-to-improve-rust-compile-times.html), [perf book](https://nnethercote.github.io/perf-book/compile-times.html)] Expect much less here. [inference]
- **None for our crates (skip).** Backtraces would lose file and line. We have no crash reporting of our own, so the panic backtrace is the report. [checked]
- **`split-debuginfo` (skip).** On Linux all values are stable and `off` is the default. MSVC already writes a separate PDB, and supports only that. [doc: [codegen options](https://doc.rust-lang.org/rustc/codegen-options/index.html#split-debuginfo)] With line tables only, there is little to split. [inference]

CI's list of crashed tests reads nextest output, not debug information. [checked: `.github/scripts/list-crashes.sh`]

## 5. Incremental builds, sccache and `codegen-units`

- We set `incremental = false`, and the dev box also sets `CARGO_INCREMENTAL=0`. So one edit in a big crate recompiles that whole crate. [checked for the setting; inference for the effect]
- sccache cannot cache anything that runs the linker, so **every test binary is built again** in any mode. [doc: [sccache Rust notes](https://github.com/mozilla/sccache/blob/v0.22.0/docs/Rust.md)]
- sccache 0.22.0 has `SCCACHE_ALLOW_INCREMENTAL` ([same notes](https://github.com/mozilla/sccache/blob/v0.22.0/docs/Rust.md), [source](https://github.com/mozilla/sccache/blob/v0.22.0/src/compiler/rust.rs)) [checked]:
  - `1`: incremental crates are built locally and not cached. Others are still cached.
  - `cache`: incremental crates are cached too. After a cache hit, the next rebuild can be slower.
  - Without it, sccache stops with an error when `CARGO_INCREMENTAL=1`.
- Registry dependencies are never incremental, so they stay cached. [doc: [profiles](https://doc.rust-lang.org/cargo/reference/profiles.html#incremental)]
- **Try**, on dev commands only: `CARGO_INCREMENTAL=1 SCCACHE_ALLOW_INCREMENTAL=cache cargo nextest run ...`
  - `CARGO_INCREMENTAL` overrides **every** profile, release too. Never export it for the whole session. [doc for the override; inference for the advice]
  - **Cost:** more disk and memory. **Gain:** no figure for our size. [unverified]
  - Incremental uses 256 code units instead of 16. [checked: compiler's `session.rs`] Tests of `planet-gen` may run slower. [inference]
  - Float results should not change. The determinism jobs and release builds stay as they are. [inference]
- **`codegen-units`:** already 16 for our non-incremental builds. [doc: [profiles](https://doc.rust-lang.org/cargo/reference/profiles.html#codegen-units)] A higher number may shorten code generation of a big crate and slow its tests. [inference] Not worth a separate trial before #751.
- **Not stable in 1.99.1:**
  - `-Zembed-metadata`: saves disk, not mainly time. Its compiler flag became stable in 1.101.0. [doc: [cargo unstable](https://doc.rust-lang.org/cargo/reference/unstable.html), [release notes](https://github.com/rust-lang/rust/blob/master/RELEASES.md)]
  - `hint-mostly-unused`: needs `-Zprofile-hint-mostly-unused`. [doc: [unstable features](https://doc.rust-lang.org/cargo/reference/unstable.html#profile-hint-mostly-unused-option)]

## Ranked list, with the cheapest experiment for each "try"

Run #751 first. Then, for each trial: a quiet machine, a **separate target directory** (changing these settings rebuilds a lot), and three runs each way.

1. **Dependencies without debug information** (both systems).
   Run `cargo nextest run --workspace --no-run` from empty, with and without `--config 'profile.dev.package."*".debug=false'`. Set `RUSTC_WRAPPER` to empty so sccache does not hide the difference. Compare time and `target` size.
2. **Incremental in an agent worktree** (dev box).
   Change one line in `planet-gen`, then in `render`. Time `cargo nextest run -p <crate>` with and without the two variables. Note run time and disk too.
3. **`rust-lld`** (Windows PC, when the user is not using it).
   Build the `render` tests, change one line, time the rebuild with and without the linker variable. Then run the golden tests once with it.
4. **One binary for `render` tests** (throwaway branch).
   First get the link share from #751, or `cargo build --timings`. If it is large, merge and time two edits: one in `src/`, one in one test file.
5. **`mold`** (dev box), only if #751 shows linking is a large cost.
   You install it. Time the same one-line rebuild with and without the variable, and confirm which linker ran with `readelf -p .comment <binary>`.

## Open doubts

- How much of our rebuild is linking is unknown until #751. It decides items 3, 4 and 5.
- #750 says that in CI, running tests (17 to 115 minutes a job) costs far more than building (4 to 7). These options shorten the build only. Local waits may differ.
- The dev box was described as 12 threads and 16 GB. Older notes say 14 and 23.6 GB. Checked on 2026-12-31: 12 threads and 16 GB.
