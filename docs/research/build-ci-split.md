# One CI build and an even split of the tests (#754)

Research for #754, part of #750. Written 2026-12-31. Nothing was compiled or run in CI.
Marks: **[M]** measured (run [52783148205][run], a repository file or the GitHub API), **[D]** a
document or source code says it, **[I]** my inference or model.

## Answer

1. **No way of dividing the tests reaches 30 minutes today.** One test alone ran for 63 minutes [M].
   After the later merges it is still about 56 minutes [I].
2. **First bring every test under 20 minutes.** Seven tests are over [I]. A 15-minute limit (12
   tests are over) gains less than 1 more minute. Also get the real-thread job (34 minutes [M]) under 30.
3. **Then divide by recorded time, start long tests first, and use 16 Linux test jobs.** That is about
   21 to 22 minutes of tests, plus about 4 minutes of setup and build [I].
4. **Keep one build in each job, with a current cache.** A single handed-over build saves about 6 to
   10 % of machine time, but each run finishes about 2 minutes later [I].
5. **Save caches on `main` only.** The cache is over its 10 GB limit, and 3.7 GB of it belongs to
   pull requests [M].

16 test jobs fit in the 20-job limit only if the other seven pull-request jobs become three (below).
One pull request then takes 19 of the 20 places. A second one waits.

## Where the time goes

| Fact | Value |
|---|---|
| Linux test jobs, test time [M] | 1,030 to 3,777 s; 2,864 tests; 103,924 test-seconds; 4 at once |
| Linux build in each job, stale cache [M] | 232 to 339 s (187 crates) |
| Linux build, current cache [M] | 147 s and 220 s (16 crates; two jobs on 2026-12-26) |
| Job setup before the build (checkout, cache, nextest, Mesa) [M] | about 50 s |
| Real-thread Linux job [M] | 34 min; its `client` tests alone 1,595 s |
| Test jobs' start after the run was created [M] | 8 to 39 min later |

The cause of the late starts (the 20-job limit or the `tests-main` group) is not separated. A pull
request starts 17 jobs: 10 test jobs, `linux`, `real-thread-tests`, `windows-client` and 4
`determinism` jobs [M]. The free plan runs 20 at once [D: [limits]].

## 1. One handed-over build, or one build in each job

`cargo nextest archive` builds once and packs the test programs; other jobs run them [D: [archiving]].

### Limits of an archive

| Item | What happens here |
|---|---|
| Source files | Not in the archive [D: [archiving]]. Each test job still checks out the same commit. |
| `env!("CARGO_MANIFEST_DIR")` | Fixed at build time [D]. Golden images, `showcase.toml`, `lookdev-sites.toml` and shader sources are read this way [M]. All GitHub jobs check out to the same path, so it works [I]. |
| `env!("CARGO_BIN_EXE_client")` | Also fixed at build time (`bins/client/tests/bench.rs:24`) [M]. Extract with `--extract-to "$GITHUB_WORKSPACE"`: files then land in `target/` as at build time [D: [unarchiver]] [I]. The default is a temporary folder [D], which would break this test. |
| `--workspace-remap` | Needed only for another checkout path. It changes runtime values, not `env!` ones [D: [archiving]]. |
| `std::env::current_exe()` | Used by two tests and, since #748 on `main`, by the test Planet cache [M]. Still works [I]. |
| Build options | The `--config …opt-level=2` options go to `archive` only. Do not pass them again [D: [archiving]]. |
| `OUT_DIR`, `build.rs` | No `OUT_DIR`. #748 adds `planet-gen/build.rs`, which only sets compile-time values [M]. They travel inside the programs [I]. |
| Doctests | Nextest does not run them [D]. The `linux` job does; every crate has 0 [M]. |

### Size and transfer

Nothing could be built. 59 Windows test programs on the development PC are 612 MB, or 187 MB packed
with zstd [M]. For Linux expect about 1 to 3 GB, or 0.3 to 0.8 GB packed [I]. **Measure it.** Cache
downloads ran at 71 to 187 MB/s [M], so a download should take under 15 s [I]. Upload with
`compression-level: 0` and `retention-days: 1` [D: [upload-artifact]]. The 500 MB artifact allowance
is described for private repositories, and standard runners are free for public ones [D: [billing]],
so it should not block this public repository [I]. A runner has 16 GB of memory and 14 GB of disk
[D: [runners]]; the archive fits [I].

### Finish time and machine time (16 test jobs, T = slowest job's tests)

| | A build in each job | One archive |
|---|---|---|
| Before the tests of the last job | 0.8 min setup + 2.5 to 3.7 min build | build job 4 to 5 min, then about 1.3 min |
| Finish | 3.3 to 4.5 min + T | 5.3 to 6.5 min + T |
| Machine minutes besides tests | 53 to 72 | about 26 |

The setup and build times are measured; the packing and unpacking times are guesses [I]. Test time is
about 380 machine minutes, so the archive saves about 30 to 45 of about 450 [I].

**Recommendation:** keep a build in each job. The goal is finish time, and it has little room. Look
again if jobs often wait for a free place, or if Windows test jobs join pull requests (their build
takes 6 to 7 minutes even with a current cache [M]).

## 2. Dividing by time

### What nextest offers

The repository pins 0.9.152 [M: `.github/actions/setup-nextest`].

| Way | How it divides [D: [partition.rs], [partitioning]] |
|---|---|
| `hash:M/N` (today) | XXH64 of the **test name only**, modulo N |
| `count:M/N` | Deals tests in turn inside each test program; the docs prefer `slice:` |
| `slice:M/N` | Deals tests in turn across all programs |

None uses recorded time. The notes of 0.9.153 to 0.9.155 add no such way [D: [releases]].
`docs/agents/ci.md` and the partitioning page say `hash:` uses the binary and the name. The source
uses the name only. The simulation confirms it: all 2,862 readable names are in the job that the name
alone predicts [M].

### The script: [`assign.py`](build-ci-split/assign.py)

It reads a times file (seconds, binary, test) and packs tests, longest first, into N jobs. It counts
the `heavy-bench` limit from `.config/nextest.toml`, and keeps 3 minutes free in job N for unknown tests.

```bash
python3 docs/research/build-ci-split/assign.py .config/test-times.tsv .config/nextest.toml \
    "$SHARD" "$OF" > args.txt
mapfile -t args < args.txt
cargo nextest run --workspace … -E "not ($filterset)" -- "${args[@]}"
```

**Every test runs exactly once, by construction:**

- Jobs 1 to N−1 get `--exact name …`. Job N gets `--exact --skip name …` for all those names.
  Nextest matches both on the exact name [D: [filter.rs], [test_filter.rs]]. `-E` and these names must
  both match [D: [filtersets]].
- A new or renamed test is in no list, so job N runs it. A removed name matches nothing.
- The unit is the name. Two tests with one name in two programs go together.
- The script stops if a job would get no names, because `--exact` alone would run everything.
- `-E 'binary_id(…)'` lists would be worse: an unknown binary id is an error [D: [errors.rs]].

Job N's argument list would be about 223 KB with 14 jobs [I]. Linux allows about 2 MB in total and
128 KB for one argument [D: [execve]]. **Not tested with a real nextest run.**

### Where to keep the times

- **In the repository**, as `.config/test-times.tsv`. All jobs of a run then read the same file, and a
  re-run divides the same way. A cache could change between two jobs, and tests could be lost.
- Refresh it from a `main` run by pull request, when the slowest job drifts, or monthly [I].
- Take the times from nextest's JUnit report, not the log [D: [junit]]. GitHub masked parts of two
  test names in this log with `***` [M]. `simulate.py --write-times` can make the first file.
- From the same times, give long tests a nextest `priority`, so they start first [I]. The config
  already uses `priority` [M].

## 3. Simulation

[`simulate.py`](build-ci-split/simulate.py) uses only the Python standard library and runs in under a
minute. It models 4 tests at once, the `heavy-bench` limit of 2, and nextest's start order.

```bash
gh run view 52783148205 --log > run.log
git show f12d48e64404:.config/nextest.toml > run-nextest.toml
python3 -I docs/research/build-ci-split/simulate.py run.log run-nextest.toml .config/nextest.toml
```

**Check:** with today's `hash:` division, the model gives all 10 job times within 1 s [M]. This checks
the scheduling rules. It does not show how long a test takes beside other neighbours.

### Longest job, test minutes, with the run's times [I]

| Way | 10 jobs | 12 | 13 | 14 |
|---|---|---|---|---|
| `hash:` (10 jobs is the real run) | 63.0 | 63.0 | 80.5 | 63.0 |
| `count:` | 74.4 | 65.5 | 79.6 | 63.0 |
| `slice:` | 63.0 | 65.7 | 78.8 | 63.0 |
| by time | 63.0 | 63.0 | 63.0 | 63.0 |
| lower bound | 63.0 | 63.0 | 63.0 | 63.0 |

### What the later merges change [I]

The issues #709, #713, #714 and others merged as #728, #734, #740 and #746 (#718 was already in the
run). I scaled or joined the run's times by each pull request's figures, often CPU seconds from another
machine. Total work falls about 12 %, from 103,924 to 91,865 test-seconds. The longest test falls from
63 to 56 minutes, **still far over 30.** Tests added since the run are not counted.

#748 (issue #715) merged later and is **not in these figures**. It builds the test Planet's largest part
once per machine, saving about 90 to 500 CPU seconds in each test that reuses it [D: its pull request].
So totals should fall further. At most about 9 CPU minutes per build will not bring the longest tests
under 30 minutes [I].

### Tests that set the floor

| Run, min [M] | Now, min [I] | Test (`render` = `render::streaming`) |
|---|---|---|
| 63.0 | 55.8 | `render` `walking_on_a_glacier_while_the_loader_keeps_up_leaves_no_hole` |
| 55.0 | 55.0 | `render` `a_settled_scene_misses_only_thin_parts_of_the_plants…` |
| 53.0 | 53.0 | `client` `flying_away_and_back_keeps_the_store_within_its_budget…` |
| 44.4 | 44.4 | `client` `the_landscape_from_the_ground_500_m_and_20_km…` |
| 25.3 | 44.2 | `client` `the_checks_of_the_shared_run` (now holds four tests) |
| 23.9 | 23.9 | `client` `beside_a_river_the_drawn_set…` |
| 21.5 | 21.5 | `client` `flying_with_margins_evicts_the_trail…` |

Five more take 15 to 20 minutes [I]: `a_cluster_on_a_sunlit_slope…`,
`every_world_view_has_its_camera_in_air…`, `beside_the_sea_the_drawn_set…`,
`the_flights_over_one_test_planet`, `the_stills_are_timed_and_photographed`.

### If no test took more than 15 minutes (hypothetical) [I]

A longer test is simply set to 15 minutes; nothing else changes.

| Way | 10 jobs | 12 | 13 | 14 | 16 |
|---|---|---|---|---|---|
| `hash:` | 55.8 | 41.8 | 40.5 | 35.5 | 37.6 |
| by time, today's start order | 41.0 | 35.7 | 33.7 | 29.5 | 29.6 |
| by time, long tests first | 33.4 | 27.8 | 25.7 | 23.9 | **20.9** |
| long first, each time off by up to ±20 % (worst of 10) | 35.2 | 29.5 | 27.4 | 25.6 | 22.4 |
| long first, 1 % of tests not in the file (worst of 10) | 39.1 | 33.7 | 31.6 | 29.8 | 26.9 |
| long first, 5 % of tests not in the file (worst of 10) | 55.6 | 50.5 | 48.5 | 46.8 | 44.1 |

- **Start order matters as much as the division.**
- With a 20-minute limit, the "long tests first" row is at most 1.2 minutes higher.
- **A stale times file is the main risk.** With 1 % of tests unknown (about 28), the worst case at 16
  jobs is about 31 minutes with setup and build. Refresh before that.
- 13 jobs need no change to other jobs, but 25.7 + 4 minutes leaves no margin.
- For 25 minutes of tests, the current work needs 16 jobs. 14 jobs need 9 % less work, 13 need 15 %.

### Making room for 16 jobs [I]

| New job | Holds | Run time [M] |
|---|---|---|
| Linux checks | `linux` + both Ubuntu `determinism` | 4.1 + 7.1 + 1.9, about 13 min |
| Windows checks | `windows-client` + both Windows `determinism` | 3.4 + 9.4 + 3.9, about 17 min |
| Real-thread | unchanged; must get under 30 min | 34 min |

With all jobs counted, each run costs about 500 machine minutes, or 25 minutes of all 20 places [I].
So free machines carry at most one such pull request every 25 minutes, however the tests are divided.

## 4. Caches

The repository holds 10.64 GB; the limit is 10 GB [M] [D: [dependency-caching]]. Over the limit,
GitHub removes the least recently used entries, and it removes entries unused for 7 days [D]. A pull
request can use its own entries and those of its base, not those of other pull requests [D].

| Job's cache [M] | Entries | All, MB | Of these from pull requests, MB | Newest one copy, about MB |
|---|---|---|---|---|
| real-thread Windows | 8 | 2,067 | 1,554 | 260 |
| `linux` | 4 | 1,863 | 466 | 466 |
| real-thread Linux | 4 | 1,795 | 448 | 448 |
| Windows tests | 5 | 1,355 | 272 | 272 |
| `linux-tests` | 3 | 1,034 | 344 | 344 |
| `windows-client` | 4 | 934 | 233 | 233 |
| `determinism` (4 jobs) | 18 | 1,591 | 354 | 350 |
| **Total** | 46 | 10,639 | 3,671 | about 2,380 |

The run's `linux-tests` cache was stale. Today no entry matches the current lock file [M]; #749 now
saves the cache from failed jobs too [M].

**Do this:**

1. Save on `main` only: `save-if: ${{ github.ref == 'refs/heads/main' }}` in `setup-rust` [D:
   [rust-cache]]. One copy of everything is about 2.4 GB, so several lock-file versions fit [I].
   Cost: a pull request that changes the lock file builds the changed crates in every job [I].
2. Perhaps give `linux-tests` and real-thread Linux one `shared-key`, saving about 450 MB [D] [I].
   Their dependency features may differ; check the build log first.
3. Keep `determinism`: it is small.

## 5. Windows

`windows-tests` does not run on pull requests [M: `tests.yml`], so it does not affect the 30 minutes.

| Fact | Value |
|---|---|
| Build with a current cache [M] | 352 to 409 s |
| Test time today [M] | 1,951 to 6,913 s in 4 jobs; 1,851 tests; 64,876 test-seconds |
| By time, 4 / 6 / 8 jobs [I] | 73 / 55 / 46 min (lower bounds 68 / 45 / 37) |

- Dividing by time would cut the slowest job from 115 to about 73 minutes [I].
- `assign.py` cannot be used as is: a Windows command line is limited to 32,767 characters [D:
  [CreateProcessW]]. Keep `hash:` there, or find another way to pass the names (not researched).
- An archive is one for each operating system. It would save three to four Windows builds [I].

## Limits of this work

- A test's time depends on its neighbours, because tests use several threads. The model ignores this.
- Failed tests (4 to 11 in most jobs) may take longer when they pass.
- One run only, and GitHub machines differ in speed.
- `assign.py` and the archive steps have not been run with nextest.

[run]: https://github.com/theHimanshuShekhar/bhayanakvoxel/actions/runs/52783148205
[limits]: https://docs.github.com/en/actions/reference/limits
[dependency-caching]: https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching
[billing]: https://docs.github.com/en/billing/concepts/product-billing/github-actions
[runners]: https://docs.github.com/en/actions/reference/runners/github-hosted-runners
[rust-cache]: https://github.com/Swatinem/rust-cache
[upload-artifact]: https://github.com/actions/upload-artifact
[archiving]: https://github.com/nextest-rs/nextest/blob/cargo-nextest-0.9.152/site/src/docs/ci-features/archiving.md
[partitioning]: https://github.com/nextest-rs/nextest/blob/cargo-nextest-0.9.152/site/src/docs/ci-features/partitioning.md
[partition.rs]: https://github.com/nextest-rs/nextest/blob/cargo-nextest-0.9.152/nextest-runner/src/partition.rs
[unarchiver]: https://github.com/nextest-rs/nextest/blob/cargo-nextest-0.9.152/nextest-runner/src/reuse_build/unarchiver.rs
[filter.rs]: https://github.com/nextest-rs/nextest/blob/cargo-nextest-0.9.152/cargo-nextest/src/dispatch/core/filter.rs
[test_filter.rs]: https://github.com/nextest-rs/nextest/blob/cargo-nextest-0.9.152/nextest-runner/src/test_filter.rs
[errors.rs]: https://github.com/nextest-rs/nextest/blob/cargo-nextest-0.9.152/nextest-filtering/src/errors.rs
[filtersets]: https://github.com/nextest-rs/nextest/blob/cargo-nextest-0.9.152/site/src/docs/filtersets/index.md
[junit]: https://github.com/nextest-rs/nextest/blob/cargo-nextest-0.9.152/site/src/docs/machine-readable/junit.md
[releases]: https://github.com/nextest-rs/nextest/releases
[execve]: https://man7.org/linux/man-pages/man2/execve.2.html
[CreateProcessW]: https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-createprocessw
