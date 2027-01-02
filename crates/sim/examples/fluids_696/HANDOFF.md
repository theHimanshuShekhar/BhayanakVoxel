# Handoff: water trial #696, after step A2 (2027-01-02)

## Done

- Step A (`c9703941`): the new method, the wall rule, river cases, scenes, `run.sh`.
- Step A2 (`3e349720`): squeeze fix, less waking, less work, film and rest switches.
- 9 tests pass. Same hash at 1, 4 and 8 threads on the final code.

## Remaining (step B)

Wait for the message from thread da404fd8. Then:

1. Run `run.sh` (output: `target/fluids_696.txt`). Guess: 1.5 to 2 hours.
2. Take timings under `flock -x /tmp/bvx-timing.lock`, 3 runs each, middle value.
3. Write `docs/research/fluids-pressure-trial-696.md`: answer first, then tables,
   then what was not measured. Plain short sentences.
4. Commit, push, report.

Weir values (use these, not the 210 m3 in the first task):
Q = 1.7 × b × H^1.5, with b = 2 m, starting head H0 = 1.3 m, pond area 160 m2.
Water out: 160 × (1.3 − (1.3^-0.5 + w × t)^-2), with w = 0.5 × 1.7 × 2 / 160.
This gives 138 m3 at 60 s and 173 m3 at 120 s.

## Gotchas

- Cargo: `-j 2`, `-p sim`, shared lock, at most 2 threads. Stop all cargo by 17:45 IST
  on 2027-01-02. Stop if free memory falls under 3 GB.
- The millisecond figures seen so far are rough. Do not report them as timings.
- Keep `--sub 8`. With 4 or 2 sub-steps the boxes do not settle (pressure waves, not
  flow speed, set this limit).
- `--rest 25` and `--film 500` are off by default. A rest of 25 may stop a large lake
  from draining on a gentle slope. This is not tested.
- A set-flow river cannot sleep once something has touched it. The set velocities do
  not balance on the Voxel staircase. A fix needs a flow solve when the river loads.
- Dammed rivers do not sleep (set flow: 60 s run; still water: 25 s run).
- A set-flow river with a dam still holds some squeezed water (6.1 m3 at 5 s, 1.8 m3
  at 60 s; it was 44 m3 at 5 s).
