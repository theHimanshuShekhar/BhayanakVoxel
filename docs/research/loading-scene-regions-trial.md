# Trial: packing off the scene thread (#577, second attempt)

Status on 2026-12-31: **handoff note, not a result.** The first worker stopped at the context
limit in its brief.

## Short answer

We do not know yet. The region path is not built. There are no new timings and no profile
numbers. The code added on this branch has **not been compiled or tested**.

Another agent's timed test (`client-e56555456692a5fe.exe`) ran on the PC for the whole
session, so the brief did not allow a build.

## The starting point

Measured by the earlier trial (`loading-ground-gpu-trial-2.md`, quiet 4090 PC), not by this one.
"Floor" means ground generation is free (replayed from a recording).

| Place | Mode | First ring | You can move | 100 m |
|---|---|---|---|---|
| Spawn | today | 4.93 s | 8.48 s | 56.8 s |
| Spawn | floor | 1.33 s | 4.65 s | 38.6 s |
| Coast | today | 6.53 s | 11.93 s | 122.1 s |
| Coast | floor | 3.00 s | 7.70 s | 107.0 s |

Scene thread in the floor runs: Spawn 30.0 s packing and 3.7 s upload (6.3 million bricks);
coast 88.8 s and 10.4 s (43.5 million bricks). That is about 4.8 µs and 2.0 µs of packing per
brick (calculated from those figures).

## Profile: ready to run, not run

`crates/render/src/scene/trial.rs` holds throwaway timers. Set `TRIAL_PROF=1` to turn them on.
`trial_load_floor` then prints a `TRIAL prof:` line, and a `TRIAL frames` line with the number
of frames over 4 ms, the worst frame, peak scene MiB and peak process memory.

| Timer | What it covers |
|---|---|
| `Select` | The whole of `selection.arrived` (includes the three below) |
| `SelectProbe` | `probe_children`: reading children and asking about neighbours |
| `SelectBeside` | Re-checking neighbours and faces (not the loop that gathers the parents) |
| `SelectQueue` | `queue_node` |
| `Group` | Grouping the changes by level and region |
| `Read` | Per brick: is it drawn, and reading it from the store |
| `Encode` | Palette packing (`encode_view`) |
| `Compare` | Dropping bricks that did not change |
| `Write` | `write_region` (includes `Run`) |
| `Run` | Copying a region's mixed bricks into a new run |
| `Patch` | Building the upload patch |

Timers nest, so their sum is more than the real time. `Build` and `Link` are unused; they are
for the region path.

Not timed yet: `hold_ground_children_with_water` (putting bricks in the store). The stream
loop already times it as `hold` in `path.scene_thread`. Check whether the earlier "packing"
figure includes it.

## Design: a proposal, to confirm against the profile

What reading the code showed:

- **A region is written many times.** One arrival is the 8 children of one parent. A region of
  8×8×8 bricks therefore fills from up to 64 arrivals. Each time, `write_run`
  (`scene/rings.rs`) copies *all* of the region's mixed bricks into a new run and uploads it.
  This is a likely large cost. It is not measured.
- **Workers cannot decide what is drawn.** That depends on neighbours, and the selection state
  is one set of maps owned by the scene thread (`scene/select.rs`). If `Select` dominates the
  profile, moving only the packing will gain little.
- **Workers can pack.** `encode_view` needs only the brick and its water.

Proposed split:

1. In `loader.rs` `generate()`, each worker packs its 8 children into words and records each
   brick's offset. Offsets are relative to the block.
2. The scene thread keeps selection. It waits briefly for the arrivals of one scene region
   (PR #579 `intake.rs` has that holding logic; keep near ground unheld).
3. The scene thread appends the blocks to the region's run, builds the mask and at most 512
   refs, adds the base address, links the region and queues one upload.

A block may hold bricks that are not drawn. Only the refs decide what the tracer sees, so this
costs space, not correctness. Count that waste.

## What a GPU or disk region must hand over (proposal, not built)

For one region at one level:

- the level and region coordinate;
- one block of brick records in today's format, with water entries;
- per brick: absent, solid (with its material), or mixed (offset and length in the block);
- whatever selection asks about a brick (the loader sends this as `answers` today), and plants;
- the source version, so that a block made before an edit is thrown away.

A disk file can hold exactly this. A GPU generator must also report the lengths, offsets and
`answers` back to the CPU, unless selection moves to the GPU too.

## Still to do

1. Build. Fix any compile errors in the timers.
2. Run the timings and the profile (commands below). Add the numbers here.
3. Build the region path. Test that the drawn bricks, levels and Voxels equal today's path at
   1, 4 and all worker threads.
4. Time before and after: Spawn twice, coast at least once.
5. If there is room: swaps while walking, and edits.
6. `clippy -D warnings` on `render` and `client`.

## Traps

- **Shared PC.** Before every build or run, check `tasklist` for another `client-*.exe` or
  `ground_gpu_trial*`. Check that `C:\Users\hshekhar\bvx-agent\QUIET` does not exist. Never
  touch Steam, Riot or the user's `Downloads\client.exe`. Use `CARGO_BUILD_JOBS=5`.
- `python` is not installed. Files use CRLF line endings.
- The files `rings.rs`, `select.rs` and `realtime.rs` are very long. Search them.
- Starting points: `Scene::arrive`, `show_diff`, `apply`, `repack_region`, `write_region`,
  `write_run`, `take_words` and `take_patch` in `rings.rs`; `arrived` and `decide` in
  `select.rs`; `stream()` in the client's `scene_worker.rs`.

## Commands

From `bins/client`, in Git Bash. Use a new process for each run.

```sh
CARGO_BUILD_JOBS=5 cargo test --release -p client --bin client --no-run

# today
NEAR_ONLY=1 TRIAL_NEARS=3 ORACLE_PASSES=base <test exe> \
  --ignored --exact bench::realtime::tests::trial_load_floor --nocapture

# floor (ground generation replayed)
NEAR_ONLY=1 TRIAL_NEARS=3 ORACLE_PASSES=record,free,ground <test exe> \
  --ignored --exact bench::realtime::tests::trial_load_floor --nocapture
```

Add `TRIAL_PLACE=coast` for the coast, and `TRIAL_PROF=1` for the profile. Do not take the
before/after timings from a profiled run.
