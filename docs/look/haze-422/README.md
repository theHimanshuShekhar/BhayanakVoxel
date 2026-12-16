# Haze look board (#422)

Rendered on lavapipe (software Vulkan) from the board commit's client:

```
client lookdev --out docs/look/haze-422 --haze --size 320x180 --spp 4
```

`board.png` is the grid: rows are the Spawn at ground eye height, and the greatest range from
500 m and from 3 km above the ground, each at noon (60 degrees) and hero light (8 degrees);
columns are today's extra haze and four candidate looks. `variants.txt` gives every variant's
`haze_per_metre`, ground half-fade distance, layer scale height and far-cool value at each
time-of-day key. Each cell is also in its variant folder as
`<view>-<height>-<sun>.png`.

## Pick (2026-12-16)

The owner picked **variant D**: 18 km ground half-fade at midday, a 1 km exponential layer, and
the far haze 0.75 of the way to the pale blue-violet. It is now the default in `HERO_TINT`
(`crates/render/src/atmosphere.rs`), with the time-of-day keys' ground half-fade scaled from
midday's (night x1.35, dusk x1.30, hero 8 degrees x1.20, afternoon x1.08, midday x1.00; the
densities are in `variants.txt`).

The board's `04-d-18km-1km-cool75/` cells are the landed look; `00-today/` is main before #422.
Before/after at hero light (8 degrees):

- ground at the Spawn: `00-today/spawn-ground-ground-hero8.png` ->
  `04-d-18km-1km-cool75/spawn-ground-ground-hero8.png`
- 3 km over the range: `00-today/range-500m-3km-3km-hero8.png` ->
  `04-d-18km-1km-cool75/range-500m-3km-3km-hero8.png`
