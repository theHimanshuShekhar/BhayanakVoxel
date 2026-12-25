# Haze look board (#422)

> **Note, 2026-12-22:** the look changed on 2026-12-21. The haze picked here (variant D) is replaced by the clear air and dawn haze of [`docs/look.md`](../../look.md). This board stays as a record.

Rendered on lavapipe (software Vulkan) from the branch's client of the time. The `--haze` flag and
the haze candidates it drew were removed by [The new light](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/486),
so the command no longer runs:

```
client lookdev --out docs/look/haze-422 --haze --size 320x180 --spp 4
```

- `board.png` is the main grid: rows are the Spawn at ground eye height and the greatest range
  from 500 m and from 3 km above the ground, each at noon (60 degrees) and hero light (8 degrees);
  columns are the pre-#422 haze (`00-today`) and candidates A-D.
- `board-dusk-night.png` is the review's dusk/night board: rows are the same three views at dusk
  (0 degrees) and night (-8 degrees); columns are `before` (pre-#422 uniform haze), `d-as-now`
  (D as first landed, blue far chroma at every key) and `d-fixed` (the landed per-key violet/lilac
  far chroma and horizon blend).
- `variants.txt` gives every column and time-of-day key's `haze_per_metre` (derived from the key's
  ground visibility and the Planet's radius), half-fade, visibility, layer height, far cool and
  far chroma. Each cell is also in its folder: `<variant>/<view>-<height>-<sun>.png` for the
  main board and `dusk-night/<column>/<view>-<height>-<sun>.png` for the dusk/night board.

## Pick (2026-12-16)

You picked **variant D**: 18 km ground half-fade at midday, a 1 km exponential layer, and the
far haze 0.75 of the way to the cool colour. It is the default in `HERO_TINT`
(`crates/render/src/atmosphere.rs`), with each time-of-day key storing its ground visibility
(night 24.3 km, dusk 23.4 km, hero 8 degrees 21.6 km, afternoon 19.44 km, midday 18 km) and
`haze_per_metre` derived from the visibility, the 1 km layer height and the Planet's radius (the
same look at every radius, 50 to 320 km).

The main board's `04-d-18km-1km-cool75/` cells are the landed look; `00-today/` is main before
#422. Before/after at hero light (8 degrees):

- ground at the Spawn: `00-today/spawn-ground-ground-hero8.png` ->
  `04-d-18km-1km-cool75/spawn-ground-ground-hero8.png`
- 3 km over the range: `00-today/range-500m-3km-3km-hero8.png` ->
  `04-d-18km-1km-cool75/range-500m-3km-3km-hero8.png`

## Review fix (2026-12-17)

From the review of PR #423:

- the keys now store visibility and derive density from the Planet radius (so #425's 100 km
  Planet keeps the picked 18 km half-fade);
- the far chroma is per time-of-day key: night lilac `[1.05, 0.90, 1.20]`, dusk violet-mauve
  `[1.15, 0.87, 1.18]`, day pale blue-violet `[0.86, 1.0, 1.42]`; `haze_cool` stays 0.75;
- the far colour blends back to the sky within about 4.6 degrees of the horizon
  (`smoothstep(0, 0.08, |mu|)`), so far ground or clouds meet the sky with no cooler line;
- the layer's altitude is measured above sea level (the model's ground sphere), recorded in
  ADR 0005;
- the look-dev tour keeps the game's D extra haze and only thins the thick low Mie layer, with
  no extra haze from orbit.

`dusk-night/d-fixed/` is the final dusk/night look; `dusk-night/d-as-now/` is the look before
that fix and `dusk-night/before/` is main before #422.

## Merge re-render (2026-12-18)

Re-rendered the whole board once after merging `origin/main` (#393 clouds 1d, #416 rivers) at
`2cb86291`, with the same D look (`variants.txt` is unchanged). The cells moved because #416's
generator 23 changes the world map and river-carved terrain under the Spawn and range views;
the haze values themselves are unchanged. The cloud pass is off in clear weather, so #393 does
not change these cells beyond the merged code's shared haze through `hazed()`.
