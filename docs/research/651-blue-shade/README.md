# #651: options for the blue shaded rock (temporary, delete once one is picked)

The cause is on issue #651: rock in shade, lit by a clean Rayleigh sky and a little bounce, with no white balance at noon.
It is as designed (docs/look.md, ADR 0017), so nothing is changed by default. Each patch stands alone; apply one.

| patch | what it does | costs | shaded limestone at tall1200 (200,300), CPU model |
|---|---|---|---|
| none | | | (95,117,144); the game draws (88,118,148) |
| `a-warmer-rock.patch` | warmer limestone and granite (data only) | sunlit rock turns creamier too | (97,117,138) |
| `b-calmer-shade.patch` | the Grade takes 35% of the saturation off dim blue, by day | sunlit whites, tans and the bright sky stay; very dark water moves by a few units | (112,127,144) |
| `b2-calmer-shade-60.patch` | B at 60% instead of 35%; apply it in place of B | as B, more so; shaded snow greys too | not modelled; rendered, see below |
| `c-noon-balance.patch` | white balance (1.05, 1, 0.92) at noon | lit whites turn warm, against "Noon: whites stay white" | (98,118,139) |
| `d-calmer-sky-on-land.patch` | **the pick**: by day the light a surface takes from the sky is mixed 65% toward its own luminance | see below; no image golden fails from it | not modelled; rendered |

## B against base on software Vulkan (960x540)

B takes shaded rock from a saturation of about 0.40 to 0.30 ((200,300) of tall1200: (88,116,144) to (102,122,144)).
Sunlit rock and the sky stay within a few units. The patches still read as blue-grey patches with the same outlines,
so 35% is on the weak side.

## The 4090 pictures (1280x720, --spp 1, --d0-shift 1)

Shaded rock on tall1200, mean sRGB of a 9x9 square:

| point | main | A | B2 | D | D+A |
|---|---|---|---|---|---|
| (200,100) granite | 74,102,140 | 78,103,135 | 112,124,140 | 96,103,125 | 100,103,121 |
| (200,330) limestone | 93,126,155 | 96,126,150 | 122,139,155 | 116,125,137 | 119,125,132 |
| (640,20) sky | 75,124,171 | 75,124,171 | 82,127,171 | 74,123,170 | 74,123,170 |

- A: barely visible; the patches still read as water.
- B2: greys the patches but looks milky (it takes the haze with it) and greys the sky in the snow view
  (52,92,139 to 105,120,139).
- D: the patches read as grey-slate rock and tan stays tan. Shaded snow is still a little blue (47,69,104 to 63,70,84).
  Sky and river water unchanged; sunset (sun 4 degrees) is the same as main. The Reference moves the same way.
- D+A: a touch browner than D; not worth changing the materials for.

D's cost: a dot product and a mix for each ray that reads the sky from a surface, in the uniform slot `night.w`,
with no new memory or binding (the Reference also reads the sky table a second time on glossy surfaces).
Not measured. `calm_sky` fades it in from a 10 degree sun to all of it at 30 degrees.
The strength is `CALM_SKY` in post.rs; 45% still left the big patches blue-grey.

Tests with D on the 4090 PC: it moves no failing golden's numbers and breaks no other golden. Several render tests
fail there with and without it. The pictures' Reference cell was drawn before the Reference gloss also took the
calmer light on rough surfaces (needed for `a_rough_metal_wall_takes_the_light_of_what_it_mirrors`); Primary is
unaffected.

## To draw them again (Windows, in your own worktree)

```bat
git fetch origin && git checkout -B fix/blue-patches-651 origin/fix/blue-patches-651
set OUT=C:\Users\hshekhar\bvx-look\651
set CARGO_TARGET_DIR=%OUT%\target
set BHAYANAK_CACHE_DIR=%OUT%\cache
set O=docs\research\651-blue-shade

cargo build --release -p client && copy /y %CARGO_TARGET_DIR%\release\client.exe %OUT%\client-base.exe
for %p in (a-warmer-rock b-calmer-shade b2-calmer-shade-60 c-noon-balance) do (git apply %O%\%p.patch && cargo build --release -p client && copy /y %CARGO_TARGET_DIR%\release\client.exe %OUT%\client-%p.exe && git checkout -- crates)

for %p in (base a-warmer-rock b-calmer-shade b2-calmer-shade-60 c-noon-balance) do %OUT%\client-%p.exe lookdev --out %OUT%\out\%p --shots %O%\shots.toml --size 1280x720 --spp 1 --d0-shift 1
```

In a `.bat` file, write `%%p` for `%p`. Run the renders behind the usual gate (`bvx-look\370\m\run.sh`), one at a time.
Each shot is `out\<option>\NN-<name>\primary-settled.png`. Also look at the snow shot (and a Glacier close up) before merging
B, B2 or C: snow in shade is dim blue too, so B calms it and C warms it.
