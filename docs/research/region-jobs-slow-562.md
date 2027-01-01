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

## The order now (order A)

Within a class of job:

1. the near bubble
2. in view to 200 m
3. out of view within 50 m
4. more than 2 levels too coarse, coarsest first
5. the rest, in view first, then by distance

## What was measured

Dev box, Spawn, GPU off, `bench --load-near spawn --look`, 6 GiB, two rounds
(first / second), machine load 8 to 11. Seconds from the start of the load.

- **main**: before the change.
- **B**: as A, with "in view to 400 m" and "behind to 100 m" early.
- **C**: near bubble; in view to 200 m; too coarse in view; behind to 50 m; in
  view to 400 m; behind to 100 m; the rest.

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
26 m), so its numbers will differ.

## Why A and not C

C sharpens the far ground as soon as `main` does, and completes the view to
400 m much sooner. But the ground behind the player to 50 m waits until 63 s,
not the 48 s we expected. The likely reason: C's "too coarse" step goes on
until nothing is more than 2 levels too coarse, long after every block is at 16
pixels. A higher limit for that step might fix this. It is not built or measured.

C is on the branch `varc/near-before-far-562`. The bench cannot walk or fly, so
C's tests move the camera instead.
