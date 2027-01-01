# Why the evening sun lights no ground in the far-view stills (2027-01-01)

Diagnosis only. No production code changed. Branch `diag/evening-sun`, from `proto/far-view-shots`
(`14afaf16`).

## Answer

High ground does not block the sun. The sun's direction is right. The shadow rays are not at fault.

**The renderer casts no sun ray from a cube face that is turned away from the sun**
(`crates/render/src/shaders/shade.wgsl:188`, `dot(hit.normal, to_sun) > 0.0`). In these views,
every ground face that the camera can see is turned away from the evening sun. The sun falls on the
other faces of the same cube steps, which the camera cannot see.

The same pixel is shaded with a **smooth** normal (#202, ADR 0005), and that smooth ground does face
the sun. So the two rules disagree: the ground is drawn as a smooth slope, but its sunlight is
decided by the cube face. The whole ground then gets sky light and bounce light only.

The far-view tool is not the cause. The game draws with the same shader.

## Why it depends on the place and the clock

Cube faces point along the Planet's x, y and z axes, not along the local up. At the forest camera,
up is (-0.68, +0.73, -0.07), so flat ground is a staircase of -x, +y and a few -z faces. The camera
sees the +y, +x and +z faces (85.0 %, 6.6 %, 8.4 % of ground pixels) and no -x face.

A +y face gets sun only while the sun's world y is above 0. In the evening that ends between
43 degrees (y = +0.045) and 35 degrees (y = -0.040) over the horizon. So the ground goes dark all at
once, although the sun is still high.

## Evidence

### 1. The ground does not block the sun (CPU only)

`client far-view probe far-view/forest.toml` (`bins/client/src/showcase/farview_probe.rs`) walks
from 18 ground points in the picture toward the sun, out to 60 km, on the curved Planet.

- With the sun 20 degrees or higher, the ray clears the ground from all 18 points.
- The highest ground toward the evening sun is about 16 degrees (a near slope, far points only).
- The Voxels near each point are tree crowns. No arch or sky island is in the way.

### 2. The sun's direction is right

The sun's height over the local horizon, as the renderer gets it (`Offscreen::key_light`), is the
one asked for in every still: 20, 27, 30, 35 and 43 degrees. The key light is the sun, never the
moon, with radiance about (4.4, 3.9, 2.9).

### 3. The pictures

Share of ground pixels whose face is turned to the sun (so that a sun ray is cast at all):

| Sun | forest | forest picture | mountains | mountains picture |
| --- | --- | --- | --- | --- |
| morning 20 | 100.0 % | lit | 99.9 % | lit |
| morning 27 | 100.0 % | lit | 99.9 % | lit |
| morning 43 | 93.4 % | lit | 99.9 % | lit |
| evening 20 | 0.0 % | no sun | 0.1 % | no sun |
| evening 27 | 0.0 % | no sun | 0.1 % | no sun |
| evening 30 | 0.0 % | no sun | 0.1 % | no sun |
| evening 35 | 0.0 % | no sun | 96.4 % | lit |
| evening 43 | 85.0 % | lit | 98.7 % | lit |

The pictures match the share in every case. The compute and hardware ray backends give the same
pictures (at most 39 of about 691,000 pixels differ at a 2 % tolerance).

### 4. The same ground from the other side: the fault swaps to the morning

`BHAYANAK_PROBE_FLIP=1` looks at the same spot from the far side (600 m past it, 250 m up). The
camera now sees mostly -x and -z faces.

| Sun | ground pixels with a face turned to the sun | picture |
| --- | --- | --- |
| morning 20 and 27 | 3.0 % | **no sun** |
| evening 20, 27 and 35 | 97.0 % | lit, with tree shadows |

So the fault is not about evening. It is about where the camera is in relation to the sun and the
cube faces.

### 5. Test of the cause: allow the sun on those faces

For one drawing only (not committed), `shadows` also cast a ray where the face is turned away but
the smooth normal is not:

```wgsl
} else if facing > 0.0 {
    var lifted = leave(ray, hit, hit.normal);
    lifted.dir = normal;
    lifted = advance_ray(lifted, f32(2u << hit.level)); // 2 Voxels out along the smooth normal
    lifted.dir = to_sun;
    let seen = occluded(lifted, 3.4e38, frame.gi.w);
    lit += facing * seen;
    through += seen;
}
```

The forest ground at 27 and 35 degrees is then lit, and the trees cast shadows on it. The
mountains picture at 27 degrees lights up too. The mountains picture at 35 degrees does not change,
as its faces were already turned to the sun. So nothing else was keeping the sun off the ground.

This test is not the fix: it has no fade with distance, and it does not touch bounce light or the
Reference.

## Who sees it

- **Every player**, in the game as well as in the tools. `origin/main` has the same line, and the
  Reference view has the same rule (`leaf_lobe` returns 0 below the face for opaque Materials).
- **Since the first sun shadows** (#52, commit `9c818b79`).
- **Where:** ground whose local up is well away from the x, y and z axes, seen from the side away
  from the sun, with a sun that is not high. Near the axes the ground has one main face and the
  fault is weak. It can appear up to a sun height of about 55 degrees (the largest angle between
  local up and the nearest axis).
- **How common:** for random places and random sun headings, the largest ground face is turned
  from the sun in 26 % of cases at 20 degrees, 18 % at 27 degrees and 10 % at 35 degrees. This is
  geometry only, not a count of pictures.
- Bounce light uses the same test (`gi.wgsl:158`), so bounce rays that land on such a face find no
  sun there either.
- The README's note for the far-view stills ("evening 27 or lower") also covers 35 degrees at the
  forest.

## Is it a fault, or true of cubes?

Real cubes would behave this way: the faces turned away from the sun are in shade. But the game does
not draw far ground as cubes. It draws a smooth slope (#202), because the steps are too small to
matter. So this is a fault in the lighting model. Only the sunlight still follows the cube face.

## Proposed fix

Where the smooth normal faces the sun but the cube face does not, still cast the sun ray, from a
little way out along the smooth normal, so that the ray does not start inside the ground's own
steps. Do it in `shade.wgsl`, `gi.wgsl` and the Reference (`pathtrace.wgsl`) together, and fade it
in with distance so that near Voxels keep their crisp shaded sides. This changes goldens and ADR
0005, so it needs the owner's choice.

## Ruled out

- High ground, Formations and trees between the ground and the sun.
- A wrong sun direction, sunset test or moon swap.
- Stale or coarse bricks in the shadow ray, and a ray that starts inside one: no ray is cast.
- The compute or hardware backend.
- The limb, the atmosphere and any far-shadow shortcut: the sun's radiance is full.
- Picture-only loading, clouds (earlier tests) and the branch's own far looks: they are off in
  these stills, and `main` has the same line.

## How to run it again

```sh
cargo build --release -j 8 -p client
target/release/client far-view probe far-view/forest.toml
now=$(date +%s)
BHAYANAK_PROBE_SUNS=m20,m27,m43,e20,e27,e30,e35,e43 target/release/client far-view run \
  --run forest --shots far-view --out far-view-out/suns --soft-end $((now+1500)) \
  --hard-end $((now+1800)) --width 480 --coarser 3 --settings two-2 --quick --no-clips
```

It writes `sun-<sun>.png` and `faces-<sun>.png` (green: face turned to the sun; red: turned away).
`BHAYANAK_RT_BACKEND=hw` uses the hardware rays. `--run mountains` is the second place.
