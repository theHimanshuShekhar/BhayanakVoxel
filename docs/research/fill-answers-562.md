# Can the fill answer the loader's brick questions? (#562)

Date: 2027-01-01. Machine: the dev box (12 threads, AMD graphics). Other workers were busy on it,
so read shares and ratios, not exact times.

All counts and times are from `feat/gpu-vines-562` at `f6e57c49`. Review fixes to that branch came
later, among them changes to the GPU's maker. We merged them and ran the tests again, but did not
measure again. So the "GPU on" figures may be a little different now.

The change then went to main on its own, before that branch. Main has no vine regions of the fill
yet, so there the new answer covers plain regions and regions with a Cave.

## Result

**Yes, for one question.** `solid_below` at level 0 now reads the same ground as the fill. It was
the largest question: 21% to 57% of the processor's time for brick making. The change works on the
GPU path and on the processor path. No Voxel changed.

## Before and after, in the real loader

"Near ground" is the time from the start of the load until the ground is complete to 50 m. "Loader
time" is the processor time of the loader's threads in the run. The box had a load of 10 to 24, so
we ran before and after in turn.

Spawn, middle value of four pairs:

| GPU ground | near ground, before | after | loader time, before | after |
| --- | --- | --- | --- | --- |
| off | 45 s | 34 s | 340 s | 238 s |
| on | 59 s | 33 s | 477 s | 241 s |

Grove and forest, the range of two pairs:

| place, GPU ground | near ground, before | after | loader time, before | after |
| --- | --- | --- | --- | --- |
| grove, off | 72 to 93 s | 38 s | 634 to 804 s | 280 to 285 s |
| grove, on | 73 to 91 s | 39 to 56 s | 615 to 761 s | 290 to 438 s |
| forest, off | 39 to 52 s | 28 to 32 s | 314 to 415 s | 203 to 206 s |
| forest, on | 38 s | 29 to 30 s | 210 to 218 s | 207 to 220 s |

At Spawn the loader also kept about 15% fewer bricks, because it now sees that more of them are
buried.

We also timed the question alone, on one thread, for 127,633 level 0 bricks near a test Spawn:
2.73 s before and 0.24 to 0.28 s after.

## What the questions cost

The loader asks the Planet about a brick before it makes it. The main questions are:

- `solid_below`: are all the Voxels under this brick solid?
- `air_below`: are they all air?
- the water questions: is there water in or near the brick?

We counted the questions in the real loader, with throwaway counters. The figures are shares of the
processor's time for brick making. Spawn was counted to 100 m, the grove and the forest to 50 m.

| GPU ground | on | on | on | off | off | off |
| --- | --- | --- | --- | --- | --- | --- |
| place | Spawn | grove | forest | Spawn | grove | forest |
| all questions | 46% | 71% | 51% | 60% | 77% | 59% |
| `solid_below`, level 0 | 30% | 48% | 21% | 35% | 57% | 39% |
| `solid_below`, levels 1 to 8 | 4% | 4% | 9% | 5% | 2% | 4% |
| `air_below`, level 1 | 9% | 16% | 15% | 12% | 12% | 9% |
| `air_below`, levels 2 to 8 | 2% | 3% | 4% | 3% | 3% | 3% |
| water questions | under 0.2% | under 0.2% | under 0.2% | under 0.2% | under 0.2% | under 0.2% |

Who asks (GPU on): the step that picks which bricks of a family to make asks most (33% to 59%).
The burial check is next (9% to 10%). The GPU's maker asks 5% to 25% itself. It does not use the
loader's shared memory of answers, so much of that is asked a second time.

How much the fill could answer (GPU on):

- All regions that the fill can make: 46% to 70% of brick-making time. This is the most that
  answers from the fill could save.
- Only regions that the fill did make: 10% to 34%.

The step's limit was 5%, so we went on.

## What changed

`Planet::solid_below` at level 0 first asks the fill's ground (`Planet::filled_solid_below`):

- It works in the regions that are plain, also with vines or a Cave. There the ground is the
  fill's, with no sea, river, Glacier or added Formation.
- A brick that reaches over the highest ground under it is not solid below.
- A brick wholly under the lowest ground is solid below, unless a Cave may carve the region.
- Everything else goes to the old bounds.

It does not wait for the GPU. It reads the ground on the processor, so the answer is ready before
any region is made. It is also not the GPU's result: it needs no read-back and no new shader.

It tells **more** bricks solid below than the old bounds did (438 of 7,168 test bricks). Each of
them is solid in every Voxel. So the loader holds fewer buried bricks (1,429 in place of 1,840 in
the test), and reads the same ground from the store.

### Pinned hashes that moved

Three level 0 hashes in `pinned_bricks.rs` take in the `solid_below` answer, so they moved. We took
the answer out of the hash and ran the tests before and after: the hashes were the same. So no
Voxel and no other answer changed. The generator version did not change.

## Tests

- Every brick that is newly told solid below is solid in all its Voxels. Bricks are at Spawn, in a
  grove and on Biome borders, with refused regions, Caves and Plants.
- The answers are the same at 1, 4 and all threads.
- A store reads the same ground with the new answers and without them.
- We broke the rule on purpose, in both directions. The first test failed each time.

`the_proofs_from_one_height_are_the_ones_from_the_boxs_bounds` compared `solid_below` with the
bounds alone. It now compares the bounds path, and checks that `solid_below` never tells less.

Three tests failed on `feat/gpu-vines-562` itself at `f6e57c49`, with the same numbers with and without this
change:

- `an_exposed_voxel_is_what_the_pyramid_makes_of_its_eight_finer_voxels_but_for_a_few` (level 3:
  2.02% of exposed Voxels differ).
- `the_rock_bands_follow_the_steps_on_a_canyon_wall_and_a_badlands_slope` (no canyon wall sample
  checked the step).
- `golden_the_client_and_the_server_agree_on_every_bit_of_a_run_through_every_mode` in `sim` (hash
  `0x085c82e9f3763a56`).

We did not run all of `planet-gen`'s tests to the end with this change: a time limit stopped that
run. The fill, plain, vine and `solid_below` tests and the integration tests passed, and so did the
client loader tests.

## Still open

1. **`air_below` at level 1** (9% to 16%). Its "yes" and "no" answers depend on how far Plants
   reach. The fill does not know that. It needs another way in, for example from the Plant list of
   the region.
2. **`solid_below` at levels 1 to 8** (2% to 9%). The same rule could work there. A brick at an
   edge of the Planet's cube can lie on two faces, so it needs more care.
3. **The GPU's maker asks again** what the loader already asked (2% to 7% of brick-making time is
   asked twice in all). Sharing the loader's memory of answers with the maker would save that.
4. Levels 13 and up are asked at some cost (about 2% to 5%). The fill does not make them.
