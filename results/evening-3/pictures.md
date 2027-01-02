# Evening sun, third round (#806): pictures

Left: before (A2, `1b340669`). Middle: first version (B2, `24c5a388`). Right: repaired (B3).
Compute tracer, 2560x1440 at 0.5 scale, `--gpu-regions off`, 45 s of loading. No view finished loading.

| file | what it shows |
|---|---|
| `summary.jpg` | the five cases that matter most, on one page |
| `sheet-forest-hills.jpg` | forest hills from 80 m, sun 66, 28 and 11 degrees |
| `sheet-sand.jpg` | sand and lake, sun 28 and 14 degrees |
| `sheet-near-ground.jpg` | grass in a forest and a meadow at eye height |
| `crop-forest-hills-foreground.jpg` | hills, foreground, full size |
| `crop-meadow-middle.jpg` | meadow, middle distance, full size |

## What I saw in B3

- **Hills at 11 degrees.** The wavy contour lines are gone. The light and the long tree shadows of B2 stay.
- **Hills, level border.** One thin dashed line with small dark patches stays where two levels of detail meet. B2 shows faint patches there too. I did not prove its cause.
- **Hills at 28 degrees.** As B2, a little lighter and more even. The stripes that A2 has at the right are gone in B2 and B3.
- **Hills, brightness.** The mean linear brightness of the lit ground is 5.6% (28 degrees) and 5.4% (11 degrees) over B2. Of the ground that is dark in B2, 99% is still dark.
- **Meadow, high sun.** The blades keep their shading in the middle distance. B2's smooth light front near the viewer is gone. Far out the ground is still smooth and light, as in B2.
- **Meadow at 11 degrees: only partly repaired.** Near and middle grass looks like A2. Farther out the dark streaks of B2 are still there, and they start at a visible front. The front seems to be where the ground falls away behind a rise, so the distance jumps.
- **Cause of the streaks.** They are in the sun ray, not in the normal: B2 and B3 use different normals and show the same streaks. They run along the sun's direction. I did not prove what casts them: trees, ground relief or grass on higher ground.
- **Grass in the forest.** The three are nearly the same.
- **Hardware rays.** I looked at B3 only, hills and meadow at sun 11. I saw no difference from the compute tracer.
- **Sand view: B3 has a clear fault.** The relief of the far tan ground is gone. A2 and B2 show long dune-like ridges with dark sides, and B3 shows a flat surface. The bands on the far grass hill are gone too. This is worse than B2.
- **Why, as far as I know.** The last change (`5bd32401`) keeps the old normal on `sand` and `red sand`. It works in its test, and the rule is in the B3 program. It changes nothing in this picture. So this ground is probably another loose material, which takes the wide plane. I did not check which one.
- **Dark bands on sand.** I saw no new dark bands in B3 in this view.
