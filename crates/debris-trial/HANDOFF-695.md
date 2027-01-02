# Handoff: the #695 trial (falling giants), state on 2027-01-02

## Done (step A)
- `src/fast.rs`: the faster generator method (visit only bricks near a limb or leaf cluster).
- `src/job.rs`: the felling job over ticks and threads, and the rule for edits during the job.
- `src/shapes.rs`, `src/fall.rs`, `src/picture.rs`: collision shapes, the fall in rapier3d, side views.
- `src/held695.rs`: the held trees of the earlier sample, asked again.
- `src/tests695.rs`: same Voxels as the old method, same result at 1, 2 and 4 workers, mass equals
  the Voxel sum, edit during the job, limbs behind a neighbour's places. 10 tests pass.
- `run-695.sh`: the whole set. Results go to `target/debris_695.txt`, pictures to `target/debris_695/`.
- Shipped crate changed: `planet-gen` (`planet/trees/proto.rs` extended, one re-export in `planet.rs`).
  The trial needs the tree's shapes to visit only the near bricks.

## Remaining (step B, only after a message)
- Run `flock -x /tmp/bvx-timing.lock crates/debris-trial/run-695.sh` on a quiet machine.
  Estimate: under 10 minutes (a whole run on the busy machine took about 5).
- Write `docs/research/debris-trees-trial-695.md`: answers, numbers, method, not tested, advice.

## Gotchas
- A private copy of the world map is in `target/trial-cache`; the script uses it when it is there.
- Small runs under `taskset -c 0,1` report 2 threads. One whole script run reported 5; the load
  governor may have changed the affinity (not checked).
- The flood must pass through places that a neighbour took (above the cut only), or limbs are cut
  off: 574,456 Voxels left over in 64 trees without the rule, 21,461 with it.
- A fixed least limb thickness fails for thin trees (the birch). Keep all limbs (`capsules r0`).
- 20 cm cells are over the 8 ms budget on the redwood; 40 cm cells are close to it.
- Limb boxes on the redwood overlap the ground by up to 1.14 m at one step. Not looked into.
- Not measured: Voxels of the same material that two trees both claim.
