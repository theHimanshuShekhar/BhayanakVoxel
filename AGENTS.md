## Responses

Always respond in ISO 24495-1:2023 plain language: write for the reader, keep sentences short, use common words and active voice, and explain or avoid jargon.

## Agent skills

### Issue tracker

Issues are tracked in GitHub Issues on theHimanshuShekhar/bhayanakvoxel, using the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Triage labels

Uses the default label names: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: one `CONTEXT.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.

### CI

CI is switched off (owner, 2027-01-01): run the tests of the code a change touches on one of our own machines, and merge only if nothing fails beyond the known failures listed in #673. The full test set runs once a week. Also there: which jobs gate when CI is on, and how to bump the pinned Rust and runner images. See `docs/agents/ci.md`.

### Benchmarking

**World and visuals first, with loose gates** (owner, 2027-01-01): until the home Planet's optimisation (#661) ends, no PR waits for the 4090. These block a merge: it does not build, a test of the code it touches fails, one version of the game makes different worlds from one seed (on another machine, operating system or number of threads), an open review fault that can crash the game, leave a hole or damage a Save, or a wildly different look that the user has not approved (minor differences do not block; owner, 2027-01-02). Speed, memory and FLIP are recorded on #661. PRs that can change GPU timings (shaders, passes, the tracer, GPU uploads) still get the `needs-benchmark` label, and PRs that touch the loader, prefetch or eviction get `needs-stream-bench`: the labels say what the next group run must look at. The orchestrating agent runs the 4090 once per group of 3 to 4 merged tickets (`client bench` and the quick run), and the full run once a week. A hole, crash, hang or running out of memory found there is fixed or reverted before the next Sunday build. Low-end runs are paused until #230. From the end of #661 on, the limits on the 4090 block merges again, unless the user allows an exception. The order of the work is in `docs/spec.md`. See `docs/agents/benchmarking.md`.

## Use the whole machine

The game and its tools use the machine's CPU, GPU and memory to the full, sized from the machine they run on and not from constants, for the best performance and quality at any time (owner, 2026-11-27, #264): "any modern game or engine should be utilizing the system resources in the best possible way." "Low end pc should be able to run the game as best as possible but high end pc should be able to utilize their hardware to the maximum potential too." Every ticket's brief and review checks this.

- **A serial hot path is a defect**, and so is a **fixed thread cap** or a **fixed CPU, GPU or memory budget**. Profile with per-thread CPU samples (`/proc/PID/task/*/stat`, or a profiler) before and after, not by guessing, and put the numbers in the PR.
- **It scales both ways.** Every budget derived from the machine has a **floor** (a low-end machine degrades quality and reach gracefully and never fails, stalls or runs out of memory) and a **ceiling** (a big one is used, up to what the work can use). The low-end reference is 4 threads, 8 GB RAM (about 5 GiB free), 4 GB VRAM and no ray queries (the compute tracer: GTX 1650 / RX 570 class), which `--profile low-end` (or `BHAYANAK_PROFILE=low-end`) runs on any machine, the process pinned to 4 logical processors; the 4090 PC is the high end. The floor is still written and unit-tested, but no low-end run is made and none blocks a merge until the overall optimisation (#230; owner, 2027-01-01).
- **Read the machine in one place, the `machine` crate.** Threads are `machine::threads()`, `bulk_threads()` (all but one, for work the frame thread must not wait behind) and `loader_workers()`; do not call `available_parallelism` anywhere else. A new budget takes `machine::profile()`, has a floor and a ceiling, and is tested at both.
- **Parallel code is deterministic** (ADR 0003): one version of the game makes the same world from a seed on any hardware and operating system, at any number of threads. The one exception: the Materials of distant ground, above level 0, may differ between machines of different strength (owner, 2027-01-02). Another version may make another world (owner, 2027-01-01): a change to the ground raises `GENERATOR_VERSION` and remakes its hashes.
  - Cut work into pieces of a **fixed size**, never one piece per thread (`machine::par_pieces`, `par_map`, `par_fill`, `par_chunks`: the next free thread takes the next piece, so an uneven piece leaves no one idle at the tail).
  - Reduce in **piece order**. Only fold per thread (`par_fold`) with integer sums, least and greatest, never float sums.
  - No shared RNG, no atomic counters handing out ids, no `HashMap` iteration order in output.
  - Test it: the same hash at 1, 4 and all threads (see `world_map`'s `the_map_is_the_same_at_1_4_and_all_threads...`).
- **What is not cheap goes on a follow-up list** in the PR for the owner, with its measured cost. `docs/perf/resource-audit.md` is the audit; add to it.
