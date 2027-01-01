# Handoff: the sea in the ground fill (#562)

Written on 2027-01-01. Delete this file before the PR.

Branch `feat/gpu-sea-562`. The last code commit is `cf23eba0`.

## Done

- The processor fill and the GPU fill make water, sea ice and reefs in whole numbers
  (`fill.rs`, `fill.wgsl`). Reefs were easy, so reef regions are not refused.
- `Planet::plain` accepts regions that reach the sea. `NotPlain::Sea` is gone.
- The client's fill source answers for sea water beside and inside a region.
- Sea plants keep off reefs and a thin rim round them (`Column::near_reef`).
- `GENERATOR_VERSION` is 44 here. **It must become 45.**
- Tool: `cargo run --release -p planet-gen --example sea_measure -- <dir> [time]` writes reef,
  shore and ice maps, prints places as latitude and longitude, and times a coast and an open sea.

## Tests

All passed before the last merge (`26e2f0a6`):

- `planet-gen` `--lib fill`: 14 of 14.
- `render` `--lib fill`: 23 of 23 (GPU and processor bytes equal, levels 0 to 3).
- `client gpu_maker`: 1 of 1.
- Sea plants, reef and mangrove tests: all pass.

After that merge, `planet-gen` `-- fill river_tests reef_voxel mangrove_roots`: 24 pass, **1 fails**.

```
planet::tests::river_tests::the_ground_and_the_water_have_no_cliff_across_the_whole_reach_of_a_river
river_tests.rs:409: worst (5.49775390625, "1 60 226 probe 2 at 11.25 m")
  left: (21, 4, 0, 0)   right: (0, 0, 0, 0)
```

The cause is not checked. Check first whether it also fails on `origin/main`. If it passes there,
suspect the sea work: a river mouth in a region that is now plain.

## Remaining

1. Merge `origin/feat/gpu-vines-562` (`f6e57c49`, 100 commits ahead, under review). A trial merge
   conflicts in `gpu_maker.rs`, `fill.rs`, `lib.rs`, `planet.rs`, `filled.rs` and `plain.rs`.
   Main's version wins where they meet; keep only the sea work. If it is messy, make
   `feat/gpu-sea2-562` from that branch and carry the sea commits over:
   `62369cc7`, the sea parts of `8eec3695` (only the coast loop in `plain_share.rs`), `27ce266e`,
   `32d4c20b`, `965d3145`, `050be3d8` and the `sea_measure.rs` file.
2. Set `GENERATOR_VERSION` to 45 (also in `tests/golden.rs`) and move the sea and reef text.
3. The sea at every level, 0 to 8, most of all 4 to 7: fill, GPU twin, plain check and water
   answers. The client's `reaches_sea` assumes level 0 (brick of 8 Voxels). The render sea test
   and the fill border test stop at levels 3 and 4.
4. Test the GPU path, the fill path and the Voxel-by-Voxel path equal at levels 0 to 8, at 1, 4
   and all threads, and at borders with refused regions.
5. Check seagrass, kelp and mangroves on filled water again after the merge.
6. Measure before and after: processor time (no slower than `origin/main`), time saved at the
   Coast, reef, shore and ice maps. Reef and ice fields must not appear or disappear.
7. List the pinned values that move. Re-bless only after the orchestrator agrees.
8. Pictures if reefs or coasts look clearly different (`client lookdev --at LAT,LON`, same
   camera); if not, say why.

## On icarus

- Run every build, test and measurement through `~/.local/bin/bvx-run` (`--timing` to measure).
  The far-views thread uses its own lock, `/tmp/farview-heavy.lock`: check the load before you
  trust a timing. Start nothing with under 8 GB of memory free.
- `~/.cache/bvx-before-sea` is a detached worktree for "before" builds, still at `26e2f0a6`. Move
  it to `origin/main` first, and copy `sea_measure.rs` into its `examples`.
- `~/.cache/bvx-sea-out/compare_maps.py BEFORE AFTER` compares two map directories.
- Push with
  `git -c credential.helper= -c credential.helper='!gh auth git-credential' push`.
- The machine rebooted once and cleared `/tmp`.
