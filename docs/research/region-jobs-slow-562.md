# Which ground loads first (#562)

## Why ground near the player never loaded

The game tells the loader where the player looks, every frame. A brick out of
view and outside the near bubble (about 16 m here) then waited behind every
brick in view, and behind every brick that was far too coarse. The far ground
never runs out of such work, so these bricks were never made. On `main`, the
ground all round within 50 m was still not complete after 420 s.

**A correction.** I first said that the late near bricks were behind the camera,
from counts taken with `bench --load-near`. Those counts could not show that:
`--load-near` sets no view, so nothing there is out of view. `--look` sets one,
and all numbers below use it.

## The order now (order C)

Within a class of job:

1. the near bubble
2. in view to 200 m, nearest first
3. in view and more than 4 levels too coarse, coarsest first
4. out of view within 50 m
5. in view to 400 m, nearest first
6. out of view within 100 m
7. the rest: too coarse first, then in view, then by distance

## Measured on the dev box, with a limit of 2 levels in step 3

Dev box, Spawn, GPU off, `bench --load-near spawn --look`, 6 GiB, two rounds
(first / second), machine load 8 to 11. Seconds from the start of the load.

- **main**: before the change.
- **A**: near bubble; in view to 200 m; behind to 50 m; too coarse, coarsest
  first; the rest.
- **B**: as A, with "in view to 400 m" and "behind to 100 m" early.
- **C**: the order above.

| Complete                 | main      | A         | B         | C         |
| ------------------------ | --------- | --------- | --------- | --------- |
| In view, 50 m            | 13 / 15   | 14 / 14   | 15 / 15   | 15 / 15   |
| In view, 100 m           | 22 / 23   | 22 / 25   | 24 / 23   | 24 / 23   |
| In view, 200 m           | 30 / 32   | 31 / 33   | 32 / 33   | 32 / 33   |
| In view, 400 m           | 115 / 123 | 121 / 130 | 46 / 45   | 70 / 71   |
| In view, 800 m           | 121 / 128 | 127 / 136 | 148 / 147 | 148 / 151 |
| All round, 50 m          | never     | 35 / 38   | 37 / 37   | 63 / 64   |
| All round, 100 m         | never     | never     | 59 / 59   | 83 / 84   |

Largest block on a 1440p screen, by distance: seconds until it stays at 16
pixels or less. 16 pixels is about the size of the ground at your feet. All
orders reach this within 100 m at about 28 s.

| Distance       | main    | A       | B       | C       |
| -------------- | ------- | ------- | ------- | ------- |
| 100 to 400 m   | 38 / 39 | 48 / 48 | 49 / 49 | 38 / 39 |
| 400 to 1600 m  | 38 / 39 | 48 / 48 | 69 / 69 | 38 / 39 |
| Beyond 1600 m  | 38 / 49 | 48 / 48 | 69 / 69 | 38 / 39 |

The player turns 180 degrees. Seconds from the turn until the ground then in
view is complete to 25 / 50 / 100 m:

| Turn                                  | A                                | C                                 |
| ------------------------------------- | -------------------------------- | --------------------------------- |
| When the view to 200 m is complete    | 1.2/3.7/10.4 and 1.2/3.8/10.9    | 1.1/3.6/10.2 and 1.1/3.6/10.2     |
| 60 s after the start (`--turn-at 60`) | 1.2/2.0/6.7 and 1.2/2.4/7.2      | 1.2/2.1/7.9 and 1.2/3.4/10.2      |

The ground was made on the CPU. The 4090 PC has a larger near bubble (about
26 m), so its numbers differ: see below.

## Why C

- Huge blocks past 100 m go as soon as on `main`, 10 s sooner than with A.
- The view to 400 m is complete about 50 s sooner than on `main` or with A.
- All ground within 100 m is made while the world fills. With A, only that
  within 50 m is.

The price: the ground behind to 50 m is made at about 63 s, not 37 s, and the
view to 800 m is complete 20 to 25 s later than on `main`. The first shows only
when the player turns, and then that ground goes to the front of the queue: a
turn 60 s after the start took at most 1 s longer to 50 m and 3 s longer to
100 m than with A.

The ground behind waits because step 3 goes on until nothing in view is more
coarse than its limit, long after every block is at 16 pixels. So the limit was
tried next.

## The limit in step 3: 4 levels, not 2

4090 PC, Spawn, GPU off, `bench --load-near spawn --look`. Seconds from the
start of the load. "never" means not within the run: 240 s, or 90 s where
marked *.

| Complete         | main         | limit 2     | limit 3 | limit 4       |
| ---------------- | ------------ | ----------- | ------- | ------------- |
| Runs             | 2 (one *)    | 2           | 1       | 2 (one *)     |
| In view, 25 m    | 6.5 / 10.5   | 9.8 / 10.1  | 10.2    | 10.5 / 10.2   |
| In view, 50 m    | 10.7 / 14.1  | 13.3 / 14.1 | 13.7    | 14.2 / 13.8   |
| In view, 100 m   | 21.2 / 23.6  | 23.4 / 24.2 | 23.7    | 24.8 / 23.6   |
| In view, 200 m   | 42.8 / 43.9  | 44.8 / 45.1 | 44.6    | 47.1 / 44.5   |
| In view, 400 m   | never        | never       | 101.7   | 85.3 / 80.1   |
| In view, 800 m   | never        | never       | 203.9   | 144.9 / never* |
| All round, 50 m  | never        | 224 / never | 75.8    | 58.1 / 53.9   |
| All round, 100 m | never        | never       | 123.4   | 107.5 / never* |

Blocks past 100 m are at 16 pixels or less after about 57 s with every order.
With limit 4 they stay at 12.8 pixels for the rest of the run. With limit 3 they
reach 6.4 pixels after 67 s, and the view to 400 m comes about 20 s later.

One of the two runs of `main` was 3.5 s faster up to 50 m. The other was not,
and the cause is not known.

The bench cannot walk or fly, so two tests move the camera instead:
`a_walking_camera_does_not_keep_the_ground_close_behind_waiting` and
`walking_asks_for_nothing_far_too_coarse`. Fast flight is not measured.
