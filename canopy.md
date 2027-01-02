# Handoff: #793, far forests as domes (far canopy), 2027-01-02

icarus is being shut down. **This note holds what you need. The rest is in git.**
Files under `/home/hshekhar/` are lost when icarus is off. Copy this `handoff/` folder first.

Repo: `theHimanshuShekhar/bhayanakvoxel`. Read `AGENTS.md` and issue #793.

## Goal

Levels 7 and 8 (far forests) draw each living tree as a dome, not as a grown tree.
The look is approved and the code is reviewed: **do not redesign or retune it**
(`DOME_RADIUS = 0.55`). No PR is open.

## Branches (pushed, no force push)

| Branch | Head | What it is |
|---|---|---|
| `feat/far-canopy` | `224011af` | The change to merge |
| `proto/far-canopy-clip` | `6464bb88` | Throwaway: flight clip across the canopy line. **Never compiled** |

Commits on `feat/far-canopy`, newest first:

- `224011af` **WIP, never built or tested** (only `cargo fmt --check` passed): `canopy_reaches`
  stops at the first dome.
- `f08df8c5` new level 7 and 8 brick hashes.
- `a047df12` fixes a test: the point query is compared with bricks below the canopy only.
  That test also failed before the hole fix: `plant_at` grows trees, canopy bricks hold domes.
- `a2c2dd1a` the hole fix.
- `4d918f0d`, `76248217` and older: the canopy itself, and the merge of `feat/far-voxel-size`
  at `000a15bf`.

## The hole fault: fixed

`air_below` at levels 7 to 13 asked only the domes. Domes are smaller than trees, so a box with
a near tree could be called air, and the loader would skip it. Now `plant_reach`
(`trees/place.rs`) returns the layer's reach if a dome reaches, and else asks the grown trees.

New test in `trees/canopy_tests.rs`:
`no_ancestor_of_a_brick_with_a_trees_voxel_is_called_air_over_a_canopy`.

- Before the fix: **failed**: "far_forest 0: 5 bricks with a tree's Voxel are called air
  (0 of dead trees), first (JungleTree, false, BrickCoord([-96513, -18256, -22160]), [7])".
- After the fix: **passed** (12.35 s).
- It fails before the fix only at `far_forest` 0. No failure was found at 0.7 (the floor) or 1.0.
  So the hole was not reproduced at a setting that players can have.
- The changed level 10 pinned hash is back to its old value, without editing it. That box held
  no tree: the canopy had a narrower proof margin there, not a proven hole.

## Open fault: the dome question is slow

`canopy_reaches` built the list of **all** domes in the box to ask if there is one.
Measured once each, cold, on icarus, **before** `224011af` (which should fix it; not measured):

| Box level (width) | Domes | Grown trees |
|---|---|---|
| 7 (51 m) | 51.9 ms | 12.1 ms |
| 8 (102 m) | 256.8 ms | 6.8 ms |
| 9 (205 m) | 275.9 ms | 12.5 ms |
| 10 (410 m) | 1.4 s | 34.9 ms |
| 11 (819 m) | 6.2 s | 91.9 ms |
| 12 (1638 m) | 21.8 s | 324 ms |

The loader asks this question, so check it before merge. With the early stop, a box that
**has** a dome should be quick. A box with **no** dome still visits every cube, then asks the
grown trees too. If such a box is slow, a fix is needed (for example: ask the grown trees
first, and the domes only at levels 7 and 8; not designed, not tested).

To measure it again, add this at the end of `trees/canopy_tests.rs`, run it, then remove it:

```rust
#[test]
fn diag_ask_cost() {
    use std::time::Instant;
    let planet = planet();
    let places = texels_of("Temperate forest", 64);
    for level in 7..=12 {
        let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
        for lift in [0, 1] {
            let boxed = |k: usize| {
                let up = places[k];
                let radius = planet.sea_radius() + planet.ground_height(up);
                let mut coord = brick_at(up.map(|c| c * radius), level).0;
                let axis = (0..3)
                    .max_by(|&a, &b| up[a].abs().total_cmp(&up[b].abs()))
                    .unwrap();
                coord[axis] += if up[axis] > 0.0 { lift } else { -lift };
                let low = coord.map(|c| f64::from(c) * width);
                (low, low.map(|l| l + width))
            };
            let first = level * 4 + lift as usize * 2;
            let (low, high) = boxed(first % 64);
            let start = Instant::now();
            let dome = planet.canopy_reaches(Layer::Trees, 8, low, high);
            let domes_ms = start.elapsed().as_secs_f64() * 1e3;
            let (low, high) = boxed((first + 1) % 64);
            let size = f64::from(1u32 << 8);
            let (lo, hi) = Planet::plant_box(Layer::Trees, low, high, size);
            let start = Instant::now();
            let tree = planet.layer_may_reach(Layer::Trees, low, high, size)
                && planet.any_plant_in_box(Layer::Trees, lo, hi, |t| t.reaches(low, high, size));
            let trees_ms = start.elapsed().as_secs_f64() * 1e3;
            eprintln!(
                "DIAG level {level} lift {lift}: domes {dome} {domes_ms:.1} ms, grown {tree} {trees_ms:.1} ms"
            );
        }
    }
}
```

```powershell
cargo test --release -p planet-gen --lib diag_ask_cost -- --nocapture
```

The table is the `lift 0` lines as printed (the saved log did not print the lift).
Every box in it had a dome and a grown tree, so **a box with no dome was never timed**.

## Check results

**Final** (run on the code of `a2c2dd1a`, with the `a047df12` test fix):

- New hole test: passed. The point query test: passed.
- `--lib -- canopy planet::trees::tests planet::trees::giants_tests planet::trees::levers_tests`:
  62 passed, 1 failed, 3 ignored (652 s). The failure was the point query test, fixed after.
  The run includes the "same bytes at 1, 4 and all threads" test.
- `golden`: 18 passed, 1 failed, 3 ignored. `pinned_bricks`: 2 passed, 2 failed. All three
  failures were expected, at levels 7 and 8 only.

**Not run:**

- `golden` and `pinned_bricks` **after** the new values were pasted in (`f08df8c5`).
- Anything on `224011af` (build, test).
- clippy. The full planet-gen tests. Render, client and brick-store tests.
- Saved pictures (render goldens): none were run, so I cannot list any that fail.
- The timing comparison. The job was cancelled before it started.
- The clip, the stills, any 4090 run.

## Remaining, in order

1. Build and test `224011af`. Check the slow question above.
2. After step 1 (#790) is in `main`: merge `origin/main`, remake the hashes as **47**.
3. fmt, clippy, planet-gen tests (orchestrator: no full render or client suites).
4. Timing and the cache decision.
5. Clip and stills (if the lead still wants them from this task).
6. Report and PR text.

## Commands (PowerShell on Windows)

None need Linux. Leave out `farview-submit` and `-j 8`: those were icarus limits.

```powershell
git fetch origin
git worktree add ..\far-canopy feat/far-canopy
cd ..\far-canopy
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --release -p planet-gen --lib canopy
cargo test --release -p planet-gen --lib planet::trees
cargo test --release -p planet-gen --no-fail-fast
```

### Remake the hashes as 47

Do this only when step 1 is in `main`. A trial merge with `feat/far-voxel-size` (`1b97aebd`)
conflicts in three files: `planet-gen/src/lib.rs`, `tests/golden.rs`, `tests/pinned_bricks.rs`.
Step 1 takes 46 there, and its hashes are not remade yet (see `step1.md`).

1. `git merge origin/main`.
2. Set `GENERATOR_VERSION` to 47 in `crates/planet-gen/src/lib.rs`. Keep step 1's note for 46
   and change the canopy's note to 47.
3. Set the assert in `golden_generator_version` (`tests/golden.rs`) to 47.
4. In the history comments of `golden.rs` and `pinned_bricks.rs`, change
   "far canopy (#793, generator 46)" to 47.
5. Run, copy the "actual" values from the failures, and run again until it passes:

```powershell
Remove-Item Env:\BHAYANAK_FAR_BRICKS -ErrorAction SilentlyContinue
cargo test --release -p planet-gen --no-fail-fast --test golden --test pinned_bricks 2>&1 | Tee-Object hashes47.log
```

Expect changes **only at levels 7 and 8, in lists with Plants**, against step 1's values.
Name any other change in the report: a level 9 to 13 change would mean `air_below` differs.

At generator 46 on this branch, the canopy changed:

- `golden_plant_brick_hashes`: the six level 7 entries (hash and Plant count).
- `PINNED_PLANTS`: the level 8 value.
- `PINNED_EVERYWHERE`: indexes 7 and 8. Index 10 must equal `main`'s value.

### Timing comparison

Compare the base (`000a15bf`), the new code, and the new code without the crown cache.
For the last one, add this **temporary** code in `crowns_of` (`trees/canopy.rs`), just before
`cache.of(id, cube, make)`. Never commit it.

```rust
        static NO_CACHE: std::sync::LazyLock<bool> =
            std::sync::LazyLock::new(|| std::env::var_os("CANOPY_NO_CACHE").is_some());
        if *NO_CACHE {
            return make();
        }
```

```powershell
git worktree add ..\canopy-base 000a15bf
cd ..\canopy-base
cargo build --release -p planet-gen --example plant_level_cost
Copy-Item target\release\examples\plant_level_cost.exe ..\plant_level_cost.base.exe
cd ..\far-canopy     # with the temporary switch in place
cargo build --release -p planet-gen --example plant_level_cost
Copy-Item target\release\examples\plant_level_cost.exe ..\plant_level_cost.new.exe

$a = "--runs","1","--half","2","--levels","7..8","--biomes","Temperate forest,Jungle"
1..3 | ForEach-Object {
  Remove-Item Env:\CANOPY_NO_CACHE -ErrorAction SilentlyContinue
  "== base";     & ..\plant_level_cost.base.exe @a
  "== new";      & ..\plant_level_cost.new.exe @a
  $env:CANOPY_NO_CACHE = "1"
  "== no cache"; & ..\plant_level_cost.new.exe @a
}
Remove-Item Env:\CANOPY_NO_CACHE
```

- Keep the crown cache only if it saves 10% or more. It is still in the code; **not decided**.
- Put the numbers in `docs/perf/resource-audit.md`, after
  "### Far trees: levels 8 and 9 (`MAX_LEVEL`)". Nothing is written there yet.
- Say that levels 7 and 8 have no GPU path (the GPU fill is level 0 only).

### Clip and stills

Not part of my task, never started. From the earlier worker's notes:

- Start a branch `proto/far-view-session-3` from `origin/proto/far-step1-shots` (`d1899fa5`,
  which has the `BHAYANAK_FAR_BRICKS` switch). Merge `feat/far-canopy`.
  (The older note saying that branch was at `955e5b09` with an uncommitted merge is out of date.)
- Gate `canopy_at` with the switch (`brick-store/src/far.rs`). With the switch off, the hashes
  must match today's. A trial merge showed conflicts in `planet.rs`, `planet/trees.rs`,
  `trees/blades.rs`, `trees/canopy.rs`, `trees/place.rs`, `trees/tree.rs`. Take the new canopy
  code; drop the trial's.
- Port from `6464bb88`: runs `line-trees` and `line-canopy` and `path_clip()` in
  `bins/client/src/showcase/farview.rs`, the place "forest line end" in `places.rs`, and
  `far-view/line.toml`.
- Newer wishes: move forward and back, noon and low sun, setting `step-1`, time limit 3 times
  the guess. Check the level 7 line, 3.29 km away at `two-2`, also at `step-1`.

```powershell
$env:BHAYANAK_FAR_BRICKS = "canopy"   # remove the variable for line-trees
$soft = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds() + 1800
client far-view run --run line-canopy --shots far-view --out <dir> --width 320 --settings two-2 --quick --soft-end $soft --hard-end ($soft + 600)
powershell -ExecutionPolicy Bypass -File scripts\far-view-4090.ps1 -BuildOnly   # then -Runs line-trees,line-canopy (not tested)
```

`client` above means `cargo run --release -p client --`. `--coarser N` moves the line to 3.29/N km.

- Stills: at least 1280x720, both sides of the line, noon and low sun, one labelled sheet.

## For the report and the PR

Draft PR text:

> Far forests (levels 7 and 8) now draw each living tree as a dome with its own place, size,
> outline and leaf colour. Dead trees, logs, stumps and cacti stay as thin poles. Levels 0 to 6
> do not change. `GENERATOR_VERSION` 47. Add the timing table and test results here.

Say these too:

- Look against level 6 (measured by the earlier worker, nine forests, three places each), mean /
  worst: cover +0.070 / +0.140, height -0.26 m / 3.4 m, colour 0.009 / 0.020.
- No tree of 2,796 vanishes at levels 7 and 8. Some keep only ground on their own axis:
  8 (0.3%) at level 7 and 30 (1.1%) at level 8. The test allows 2%.
- Level 8 cover is high (about 0.98 temperate forest, 0.99 jungle, 0.39 boreal). The single
  trees were almost the same, so this is not new.
- Follow-up: the grown leaf masses for levels 7 and 8 are no longer used for living trees.
- Unproven guess: the slow coast view is not caused by far tree bricks, because levels 3 to 6
  hold most of its bricks.

## Files outside git (on icarus only)

You need none of them: the useful parts are above.

| Path under `/home/hshekhar/.cache/farview/` | What it is |
|---|---|
| `canopy-prod/HANDOFF.md`, `HANDOFF2.md`, `HANDOFF3.md` | Older notes. This note replaces them |
| `canopy-prod/*.log` | Logs of the results above (`red`, `green`, `canopy-after`, `hashes2`, `timing-build`) |
| `canopy-prod/canopy_tests.with-probe` | Test file with the probe (the probe is copied above) |
| `canopy-prod/*.sh`, `canopy-prod/bin/` | Linux job scripts and programs. No use on Windows |
| `canopy-prod/base`, `canopy-prod/clip` | Worktrees of `000a15bf` and the clip branch (both in git) |
