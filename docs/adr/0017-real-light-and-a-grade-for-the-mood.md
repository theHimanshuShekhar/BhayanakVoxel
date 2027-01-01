# Real light, and a Grade for the mood

Status: accepted, 2026-12-22 (the look map, [#462](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/462)). `docs/look.md` marks what is not built yet. Amends ADR 0005, ADR 0013 and ADR 0014 where they lean on the hero light, its tint, or an exposure measured from the picture. The rest of each stands.

The sun, the sky, the Moon and the emitters have real strengths relative to each other, and the camera sets its exposure from that light. Mood (gold at golden hour, violet at night) comes only from the **Grade**, the last colour step before the screen, which both views share. It replaces hero light B, its haze and night tints, and the pastel setting. The numbers are in `docs/look.md`.

We chose it because the old look glowed. Shade sat at 0.7 to 0.9 of sunlit where ¼ to ⅓ reads as real. Most of that was light bounced off ground about 1.8 times too bright, and an exposure that pinned every picture to mid-grey undid any darkening. Primary matched its own Reference on this ratio under both the old light and the new, so the fault was the light itself and not Primary's shortcuts.

## What it means

- **No fake light.** No light gets a multiplier or a tint to set a mood. If a cloud, a Material or the water looks wrong, its own properties are corrected, never the sun.
- **One deliberate exception:** a small faint glow in the night sky, because real starlight would be black at the camera's night limit.
- **Material brightness is halfway, not real.** Albedos are the geometric mean of the real and the old values. This is a choice about the world that both views share, not a light trick.
- **The Grade is not light.** It never touches what a view accumulates, so ADR 0005's contract holds. Both images go through the same display chain before FLIP compares them, and the limit of 0.05 stays.

## Considered Options

- **Keep hero light B and fix the glow around it.** Rejected: the tint gave everything the same colour and the exposure undid every fix.
- **Real light with nothing on top.** Rejected: golden hour came out cool blue on sunlit rock, and night would lose its violet.
- **Keep a thin warm haze all day.** Rejected: under real light it turned golden hour lilac. Haze belongs to mornings and the Weather. *Amended 2027-01-01 ([#792](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/792)): a clear day now has a light haze low down. It is part of the air model, with no colour painted on: it scatters blue more than red, which keeps the sky as it was and keeps golden hour from turning pink or lilac. Mornings and the Weather still add more.*
- **Exposure measured from the picture alone.** Rejected: it lifts every dark place to mid-grey, night included. A measured trim around the light's own value stays, as the eye's adaptation: up to 5 stops up by day, 3.5 once the sun is down, and 2.5 down. It was 2.5 both ways at first, which left shade under trees near black at noon.
- **Fully real albedos.** Rejected: the forest floor fell to 0.10 of sunlit and the space under the canopy was almost black.
- **AgX as the tone curve.** Rejected for Lottes on the look sheet: AgX greyed the colours out.

## Consequences

- **Every golden image changes once**, when the new light lands, and is approved by eye. Voxels and determinism hashes don't change.
- **Clouds and water look wrong on `main` for a short time**, between the new light and the ticket that retunes them.
- **Weak light needs pre-exposure.** A real Moon is about 7e-6 in our light units, too small for half-float images as they are.
- **ADR 0005's detailed rows** (Sun and shadows, Sky and atmosphere, Moon and stars, Glossy reflections, and the display-chain paragraph) are rewritten by the tickets that build each part.
