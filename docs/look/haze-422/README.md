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
