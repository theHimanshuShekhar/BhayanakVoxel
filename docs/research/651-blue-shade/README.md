# #651: options for the blue shaded rock (temporary, delete once one is picked)

The cause is on issue #651: rock in shade, lit by a clean Rayleigh sky and a little bounce, with no white balance at noon.
It is as designed (docs/look.md, ADR 0017), so nothing is changed by default. Each patch stands alone; apply one.

| patch | what it does | costs | shaded limestone at tall1200 (200,300), CPU model |
|---|---|---|---|
| none | | | (95,117,144); the game draws (88,118,148) |
| `a-warmer-rock.patch` | warmer limestone and granite (data only) | sunlit rock turns creamier too | (97,117,138) |
| `b-calmer-shade.patch` | the Grade takes 35% of the saturation off dim blue, by day | sunlit whites, tans and the bright sky stay; very dark water moves by a few units | (112,127,144) |
| `b2-calmer-shade-60.patch` | B at 60% instead of 35%; apply it in place of B | as B, more so; shaded snow greys too | not modelled, not rendered |
| `c-noon-balance.patch` | white balance (1.05, 1, 0.92) at noon | lit whites turn warm, against "Noon: whites stay white" | (98,118,139) |

## B against base on software Vulkan (960x540)

B takes shaded rock from a saturation of about 0.40 to 0.30 ((200,300) of tall1200: (88,116,144) to (102,122,144)).
Sunlit rock and the sky stay within a few units. The patches still read as blue-grey patches with the same outlines,
so 35% is on the weak side: picture B2 beside it. A, C and the snow view are not rendered yet.

## Pictures on the 4090 (Windows, in your own worktree)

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
