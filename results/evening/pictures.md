# Before and after pictures of the evening sun fix (issue #806)

A is `98ea9e88`, before the fix. B is `c72e6a0f`, with the fix.

## Start here

![Forest hills before and after](sheet-before-after.jpg)

Full size pictures (2560x1440): [stills/A](stills/A) and [stills/B](stills/B).

## What I saw

- **The fix works in the forest hills view.** At low sun, A's grass is dark and flat, and the trees cast almost no shadow on it. In B the grass is lit and the trees cast long shadows. At noon the two look nearly the same.
- **A new fault with the fix: hard stepped edges on sand at a 15° sun.** The sunlit ground changes brightness along sharp, blocky lines across the middle and far ground. It is in all three B runs and in none of the A runs. I saw no such edge at 28°, 35° or noon. I did not look for the cause. This picture comes from the timing runs (second view, sand and a lake).

![The edge, close up](crop-sand-15-degrees.jpg)

- **Dark ring or dome around the player:** none in B. In A the dark grass covers all the grass ground, not a ring.
- **Thin lines on the ground:** A has bright dashed lines at time 0.70, low left and low right. B has faint wavy lines in the foreground and at the right edge at times 0.70 and 0.73. They are much weaker than A's.
- **A curved edge in the foreground** of the forest hills view, where fine grass meets smoother grass, shows at noon in both A and B. It is much weaker or gone in the third picture, by which time more of the ground had loaded.
- **Holes:** the tool reports none, in A or B.

## What these pictures cannot show

- **The band 8 to 26 m from the camera**, where the fix hands over between near and far grass. The camera is 80 m up, so no ground is that close.
- **A fully loaded view.** Loading never caught up: each picture was drawn after 240 s more of waiting, with about 1 million blocks of ground still queued. A and B had about the same amount loaded.

## Views

- The forest hills view uses [flight.toml](flight.toml). Builds A and B do not know the name "forest hills", so I gave its position as numbers.
- The sand view is in [timing-views.toml](timing-views.toml). See [sheet-sand.jpg](sheet-sand.jpg) for all four sun heights.
- The picture runs used the unchanged builds `a.exe` and `b.exe`. The sand pictures used the timing builds.
