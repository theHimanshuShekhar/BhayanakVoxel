# Handoff: the #695 trial (falling giants), state on 2027-01-02

## Done (steps A and A2)
- `src/fast.rs`: the faster generator method (visit only bricks near a limb or leaf cluster).
- `src/job.rs`: the felling job over ticks and threads, and the rule for edits during the job.
- `src/shapes.rs`, `src/fall.rs`, `src/picture.rs`: collision shapes, the fall in rapier3d, pictures.
- `src/held695.rs`: the held trees of the earlier sample, asked again.
- `src/used.rs`: prints the threads that each run really used.
- `src/tests695.rs`: same Voxels as the old method, same result at 1, 2 and 4 workers, mass equals
  the Voxel sum, edit during the job, limbs behind a neighbour's places, and no limb at rest more
  than 20 cm under the ground. 11 tests pass.
- `run-695.sh`: the whole set. Results go to `target/debris_695.txt`, pictures to `target/debris_695/`.
- Shipped crate changed: `planet-gen` (`planet/trees/proto.rs` extended, one re-export in `planet.rs`).
  The trial needs the tree's shapes to visit only the near bricks. The real build needs this too.

## What A2 found
- Capsules do not go through the ground. At rest, no capsule of the lone oak, the birch or the
  redwood is under the ground straight below it. The old picture was flat: it drew the ground at one
  depth, and the land falls away from it.
- The trunk's capsules leave the redwood's root flare uncovered (up to 3 m inside the ground).
  "capsules r0 with butt" fixes it (0.0 % wood in ground) and is the recommended shape.
- The 1.14 m box overlap is there before the push: the trunk box starts inside the uphill slope.
  No box is under the ground at rest. The boxes are not fixed; the butt's "only above ground" rule
  would fix them.
- Same-material Voxels that two trees claim: 1,664 wood and 198,627 leaf of 19,559,231 (1.02 %),
  over 100 ordinary trees; worst tree 6.5 %. Giants not checked. The effect on the neighbour's
  connectivity is not measured.

## Step B (done)
- Measured on 2027-01-02. Report: `docs/research/debris-trees-trial-695.md`, pictures beside it.
- The felling job now builds the recommended shape (all limbs and the butt). `JOBS=1` runs only the
  job rows.
- Nothing remains for this trial. The report lists the costs to fix and what was not tested.

## Gotchas
- A private copy of the world map is in `target/trial-cache`; the script uses it when it is there.
- The dev box's load governor overrides `taskset`. Use `BHAYANAK_THREADS=N` to limit a run.
- The flood must pass through places that a neighbour took (above the cut only), or limbs are cut
  off: 574,456 Voxels left over in 64 trees without the rule, 21,461 with it.
- A fixed least limb thickness fails for thin trees (the birch). Keep all limbs (`capsules r0`).
- 20 cm cells are over the 8 ms budget on the redwood; 40 cm cells are close to it.
