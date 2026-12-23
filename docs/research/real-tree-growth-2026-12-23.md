# How real trees grow and differ (#496, 2026-12-23)

Research for map #495. It builds on [voxel-trees-2026-12-16.md](voxel-trees-2026-12-16.md), which covers game techniques, the Weber–Penn recipe, the pipe rule for branch widths, leaf clump sizes and hollow crowns. That is not repeated here.

## Short answer

- A form is read from a few things: **outline** (crown width against height), **where the crown starts**, **which way the limbs point**, **leader or forks**, **trunk base and bark colour**, and **how the leaves clump**.
- **Crowding changes a tree more than its kind does.** The same oak is a short, wide dome in the open and a tall bare pole with a small crown in a forest. So a grower needs light or crowding as an input, not two Plant kinds.
- **Old is not just big.** Old trees stop gaining height first, then keep widening, then lose their tops and limbs and go hollow.
- **The game's engine limits bind the giants.** A Plant may reach 42 m up and 12.5 m sideways ([trees.rs:148–150](../../crates/planet-gen/src/planet/trees.rs)). A giant sequoia is about 76 m tall and 32 m wide.
- **The leaf Material is 3 to 5 times brighter than a measured leaf**, and measured leaf undersides are much paler than the tops.
- **Branch angles by order are the weakest data.** I found model settings, not field measurements. Treat them as starting values to judge by eye.

### What it means for the waiting tickets

| Ticket | What to take from here |
|---|---|
| Which trees grow in each Biome, and how they mix | [Section 8](#8-which-grow-together-and-at-what-spacing): groups per Biome, spacing from crown width. Forms mix in patches, with one or two common and a few rare. |
| How a tree answers its surroundings | [Sections 4](#4-open-grown-against-forest-grown) and [5](#5-light-wind-slope-and-the-tree-line): one crowding value drives crown start, crown width and trunk taper. Lopsided crowns at edges. Flagging by wind strength. A tree line by temperature. |
| Age, damage and dead wood | [Section 7](#7-age-damage-and-dead-wood): age stages, snags under 10% of standing trees, hollows rise with age and girth, tops often broken on old giants. |

### How to read the tags

- **[P]** primary: a paper, a forestry agency record, or source code.
- **[S]** secondary: a review, an extension service, a database or an encyclopaedia.
- **[I]** inferred from sources, not stated by them.
- **[E]** estimated, with the working shown.
- **[NV]** not verified: from a search excerpt or background knowledge.

"Silvics" means Burns and Honkala, *Silvics of North America*, USDA Agriculture Handbook 654 (1990) [P]. The live site is down, so links are web.archive.org copies of `https://www.srs.fs.usda.gov/pubs/misc/ag_654/volume_N/<genus>/<species>.htm`. In this file `Silvics: quercus/alba` means that page.

## 1. The grower's table

One row per form, for a **typical mature tree**. Heights and widths are round values inside the sourced ranges in [section 2](#2-sources-for-size-and-shape). **Crown share** is the part of the height that carries live crown. **Crown start** is the height of the first live limb.

Almost every crown share, crown start and droop number is **[E]**: foresters rarely publish them. They are working values to start from and judge by eye.

### 1a. Size and crown

| Form | Height m, open / forest | Trunk width m | Crown width m, open / forest | Crown share, open / forest | Crown start m, open / forest | Crown outline |
|---|---|---|---|---|---|---|
| Oak | 18 / 28 | 0.8 | 15 / 8 | 0.80 / 0.40 | 3 / 16 | wide dome, rugged |
| Beech | 20 / 28 | 0.7 | 12 / 7 | 0.85 / 0.50 | 2.5 / 14 | broad round head |
| Birch | 14 / 20 | 0.3 | 6 / 3.5 | 0.70 / 0.40 | 3 / 12 | light, narrow oval |
| Maple | 18 / 30 | 0.8 | 16 / 8 | 0.80 / 0.45 | 3 / 16 | dense oval dome |
| Willow (weeping) | 11 / – | 0.7 | 11 / – | 0.90 | 2 | dome with curtains |
| Poplar (column) | 18 / – | 0.6 | 3.5 / – | 0.95 | 1 | thin column |
| Poplar (aspen) | 16 / 22 | 0.3 | 7 / 4 | 0.60 / 0.35 | 6 / 14 | small round top on a pale pole |
| Pine | 20 / 32 | 0.8 | 10 / 6 | 0.70 / 0.35 | 5 / 20 | open, irregular, flat top with age |
| Spruce | 25 / 32 | 0.7 | 8 / 5 | 0.95 / 0.55 | 1 / 14 | sharp narrow cone |
| Fir | 20 / 30 | 0.6 | 7 / 5 | 0.90 / 0.60 | 1.5 / 12 | dense cone, blunt tip |
| Larch | 18 / 28 | 0.5 | 8 / 5 | 0.85 / 0.40 | 2.5 / 17 | airy cone |
| Cypress (column) | 16 / – | 0.5 | 1.5 / – | 0.98 | 0.3 | flame-shaped column |
| Swamp cypress | 25 / 35 | 1.5 | 12 / 7 | 0.70 / 0.35 | 6 / 22 | cone, flat top when old |
| Acacia (umbrella) | 9 / – | 0.4 | 12 / – | 0.30 | 6 | flat umbrella |
| Baobab | 17 / – | 6 | 18 / – | 0.35 | 11 | bottle trunk, stubby crown |
| Rainforest canopy | 30 (forest only) | 0.8 | 14 | 0.35 | 19 | flat-topped dome, high |
| Rainforest emergent | 50 | 1.5 | 24 | 0.35 | 30 | wide cap above the canopy |
| Rainforest understory | 10 | 0.15 | 4 | 0.45 | 5 | small narrow crown |
| Mangrove | 10 / 20 | 0.4 | 8 / 5 | 0.65 / 0.35 | 2.5 / 11 | round top on stilts |
| Palm | 18 | 0.4 | 9 | fronds only | at the top | one tuft of fronds |
| Cherry (ornamental) | 8 / – | 0.4 | 9 / – | 0.80 | 1.5 | low vase, flat spread |
| Giant (sequoia) | 76 | 6 | 25–32 | 0.55 | 35 | column trunk, ragged blunt top |

"–" means the form is mostly seen open-grown, or I have nothing for its forest shape.

**Working [E].** Trunk widths are typical values within the ranges in section 2. For oak, beech, birch and maple (sycamore), the open-grown crown width is read from the fit in [section 3](#3-crown-width-from-trunk-width), rounded. Other crown widths come from section 2 or are estimates. The forest width is about half the open width, a judgement, not a measurement.

### 1b. Branches

**Angle** is from the parent's axis: 0° grows along the trunk, 90° is level, over 90° points down. First-order limbs come off the trunk. Second-order limbs come off those.

| Form | Leader | 1st order: low limbs → high limbs | 2nd order | Droop or lift | Limbs on trunk | Architectural model | Basis of angles |
|---|---|---|---|---|---|---|---|
| Oak | forks early | 75° → 35° ¹ | 45° | tips lift; old low limbs level and crooked | few, heavy | Rauh [S] | [E]; Arbaro `ca_black_oak` 30−30, 45 [P] |
| Beech | often splits | 70° → 35° | 50°, flat sprays | slightly drooping tips [P] | many, slender | Troll [NV] | [E] |
| Birch | one, then fine | 55° → 30° | 50° | fine twigs hang | many, thin | not found | [E] |
| Maple | forks | 70° → 40° | 45° | slight lift | pairs, opposite [NV] | Rauh (sycamore) [NV] | [E] |
| Willow (weeping) | short trunk, forks | 30° → 10° | 30° | whips hang straight down | few | not found | Arbaro `weeping_willow` 20±10, 30±10 [P] |
| Poplar (column) | one | 30° throughout | 30° | all lift | many, short | Rauh [NV] | Arbaro `lombardy_poplar` 30±0, 30±10 [P] |
| Poplar (aspen) | one | 110° → 10° | 45° | top lifts, low droop | few, short | Rauh [NV] | Arbaro `quaking_aspen` 60−50, 45±10 [P] |
| Pine | one, lost in old age | 100° → 55° | 55° | ends turn up [NV] | in whorls | Rauh [S] | [E] |
| Spruce | one, straight | 115° → 50° | 60°, hanging | low limbs sag, tips curl up | dense whorls | Massart or Rauh, sources differ [NV] | [E] |
| Fir | one, straight | 95° → 60° | 75°, flat | level flat plates | regular whorls | Massart [NV] | [E] |
| Larch | one | 110° → 10° | 70° | strong droop of side twigs | scattered, thin | Rauh [S] | Arbaro `european_larch` 60−50, 70±30 [P] |
| Cypress (column) | one or many | 15° throughout | 20° | lift | very dense | not found | [E] |
| Swamp cypress | one | 90° → 50° | 60° | slight | many | not found | [E] |
| Acacia (umbrella) | forks low | 45°, then turns level at the top | 80° | flat top layer | few | not found | [E] |
| Baobab | splits at top | 60°, short and thick | 50° | none | very few | not found | [E] |
| Rainforest canopy | forks high | 60° → 30° | 50° | little | few, high | varies | [E] |
| Mangrove | weak | 60° → 30° | 45° | stilt roots arch down | many | Attims [NV] | [E] |
| Palm | none, one bud | fronds: 10° (new) → 150° (old) | leaflets 50° | old fronds hang | one tuft | Corner [S] | Arbaro `palm` 70−80 [P] |
| Cherry | forks low | 70° → 45° | 45° | arching | few | not found | [E] |
| Giant (sequoia) | one, often dead | 110° → 60° | 60° | low limbs sweep down then up | few, massive, high | not found | [E] |

**On the Arbaro values.** [Arbaro](https://github.com/wdiestel/arbaro) is an open-source implementation of Weber and Penn's tree generator. Its [species files](https://github.com/wdiestel/arbaro/tree/HEAD/trees) are settings tuned to look right. **They are not measurements.**

In these files a negative angle variation means "the angle changes along the trunk". In [StemImpl.java:922–924](https://github.com/wdiestel/arbaro/blob/HEAD/src/net/sourceforge/arbaro/tree/StemImpl.java) the angle runs from about A+|V| at the crown base to A−|V| at the top. So aspen's `60, -50` runs from 110° down to 10°.

¹ Arbaro's oak file runs from 60° to 0°. I set it wider because old oak limbs are near level low down.

**The one rule that holds across many forms [I]:** low limbs are older and longer, so they spread or hang more, and young top limbs point up. The oak, cottonwood, aspen, larch and tamarack files all do this. In cone-shaped trees the low limbs can pass 90°.

**Architectural models** follow Hallé and Oldeman. [Prusinkiewicz and others](https://algorithmicbotany.org/papers/catm.tree2000.pdf) give ash, oak, pine, maple and larch as temperate examples of Rauh [S], and some palms as Corner [S]. The other entries are weaker or missing. A grower does not need the model name if it has: one leader or forks, limbs in whorls or scattered, and lift or droop.

## 2. Sources for size and shape

| Form | What the sources say | Source |
|---|---|---|
| Oak | White oak to 46 m and 244 cm trunk, 600 years. Open-grown: short stocky bole, wide rugged crown. One 69-year tree in Virginia: 63.5 cm, 21 m tall, 145 m² crown. Red oak 20–30 m, 61–91 cm; forest: tall straight column; open: short bole, spreading crown. | [P] Silvics: quercus/alba, quercus/rubra |
| Beech | Usually 18–24 m, max 37 m; record 49 m, 135 cm, crown 32 m. Open-grown: short thick trunk, large low spreading limbs, slender somewhat drooping ends, broad round head. Prunes itself in stands. | [P] Silvics: fagus/grandifolia |
| Birch | Paper birch 21 m, 25–30 cm; best sites over 30 m and 76 cm. | [P] Silvics: betula/papyrifera |
| Maple | Sugar maple 27–37 m, 76–91 cm; record 209 cm, 23.8 m tall, 20.1 m crown (short and fat). | [P] Silvics: acer/saccharum |
| Willow | Weeping willow 9–12 m tall and wide, broad and weeping. Black willow to 43 m; north 9–18 m; open-grown limby; dense stands clear 12 m of bole. | [S] [NC State](https://plants.ces.ncsu.edu/plants/salix-babylonica/); [P] Silvics: salix/nigra |
| Poplar | Lombardy 12–21 m, 3–3.7 m wide. Aspen 20–25 m, 18–30 cm. Cottonwood 24–27 m (to 58), 1.8–2.4 m trunk, clear bole 9 m or more, open crown of massive level limbs. | [S] [NC State](https://plants.ces.ncsu.edu/plants/populus-nigra/); [P] Silvics: populus/tremuloides, populus/deltoides |
| Pine | Ponderosa 27–40 m, 76–127 cm; max 70.7 m. White pine virgin 46 m, 102 cm. Lodgepole 6–12 m, 15–50 cm, crown 25–60% of height. | [P] Silvics: pinus/ponderosa, pinus/strobus, pinus/contorta |
| Spruce | White over 30 m, 60–90 cm. Black 12–20 m good ground, 8–12 m poor, 3–6 m far north. Sitka over 61 m, over 3 m trunk. | [P] Silvics: picea/glauca, picea/mariana, picea/sitchensis |
| Fir | Balsam to 27 m, 75 cm; vigorous trees have 0.7 or more live crown. Noble 40–53 m, record crown only 14.3 m on an 84.7 m tree; short rounded crown in closed stands. | [P] Silvics: abies/balsamea, abies/procera |
| Larch | Tamarack 15–23 m; narrow pyramidal crown over 1/3–1/2 of the stem; lower 1/2–2/3 clear at 25–30 years. Western larch 30–55 m. | [P] Silvics: larix/laricina, larix/occidentalis |
| Cypress | Mediterranean: 12–21 m tall, 0.9–1.8 m wide, blue-green. Bald cypress: 43–46 m, 2–3.7 m trunk, buttressed base, "knees" to 3.7 m; dense stands give clean stem and small crown, open trees are very limby. | [S] [NC State](https://plants.ces.ncsu.edu/plants/cupressus-sempervirens/); [P] Silvics: taxodium/distichum |
| Acacia | *Vachellia tortilis*: large umbrella crown, usually 8–10 m, to 21 m, 1 m shrub on poor ground. In *Acacia karroo*, wet savanna trees are thin unbranched poles and dry-country trees are low, broad, dense cages. | [S] [Tropical Plants Database](https://tropical.theferns.info/viewtropical.php?id=Vachellia+tortilis); [P] [Archibald and Bond 2003](https://doi.org/10.1034/j.1600-0706.2003.12181.x) (abstract only) |
| Baobab | About 20 m, often a very sparse crown; urn-shaped bole up to 10 m across, often wider than the crown. One large individual: 20.5 m tall, 10.8 m trunk, 38 m crown. | [S] [Tropical Plants Database](https://tropical.theferns.info/viewtropical.php?id=Adansonia+digitata); individual from Wikipedia [NV] |
| Rainforest | 54 Bolivian species: crown area at full height 2.4–957 m²; at 10 m height 4–25 m². Species reaching a fixed maximum average 25.9 m, others 16.9 m. Emergents to about 70 m. | [P] [Poorter and others 2006](https://ibifbolivia.org.bo/wp-content/uploads/2022/09/2006-Poorter-et-al.-Architecture-of-54-spp-Ecology.pdf); emergent height [NV] ([source](https://kyoto-seas.org/pdf/23/4/230404.pdf), not opened) |
| Mangrove | Red mangrove 5–20 m (to 30); round top; straight bole clear 9–12 m where well grown; 20–70 cm; arching stilt roots 2–4.5 m in salt water. | [S] [Tropical Plants Database](https://tropical.theferns.info/viewtropical.php?id=Rhizophora+mangle) |
| Palm | Coconut 2–30 m, usually 10–15 m; stem 40 cm, 60 cm at base; fronds 4.5–6 m long, 1.5–2 m wide, 200–250 leaflets. | [S] [Tropical Plants Database](https://tropical.theferns.info/viewtropical.php?id=Cocos+nucifera); [FAO](https://www.fao.org/4/ai387e/AI387E07.htm) |
| Cherry | *Prunus serrulata* 4.6–7.6 m tall and wide, vase-shaped with a level spread. *P. × yedoensis* 9–12 m tall, 6–15 m wide, arching. | [S] [NC State](https://plants.ces.ncsu.edu/plants/prunus-serrulata/), [NC State](https://plants.ces.ncsu.edu/plants/prunus-x-yedoensis/) |
| Giant sequoia | Max 94.5 m; mature about 76 m, 3–6 m trunk; boles clear 30–45 m. General Sherman: 83.8 m, crown spread 32.5 m, first large limb at 39.6 m. | [P] Silvics: sequoia/gigantea; [S] Wikipedia |
| Coast redwood | Often over 61 m, to over 91 m; live crown may be only the upper third. | [P] Silvics: sequoia/sempervirens |

## 3. Crown width from trunk width

Open-grown broadleaves have a near-straight line between trunk width and crown width ([Hemery](https://gabrielhemery.com/how-big-will-this-tree-grow/), from Hemery, Savill and Pryor 2005) [S]. The page warns that forest trees do not follow it.

| Trunk width at 1.3 m → crown width, m | 0.1 | 0.3 | 0.5 | 0.7 |
|---|---|---|---|---|
| Walnut | 4.5 | 8.0 | 11.5 | 15.0 |
| Ash | 2.7 | 6.4 | 10.2 | 14.0 |
| Oak | 2.5 | 6.1 | 9.6 | 13.1 |
| Beech | 2.5 | 5.7 | 8.8 | 12.0 |
| Sycamore | 2.5 | 6.3 | 10.0 | 13.8 |
| Silver birch | 2.6 | 5.8 | 9.1 | 12.3 |
| Poplar | 2.7 | 6.5 | 10.3 | 14.1 |
| Wild cherry | 3.3 | 6.4 | 9.5 | 12.5 |

**A rule a grower can use [E]:** open-grown broadleaf crown width ≈ 1.5 m + 17 × trunk width. Working: the mean of the page's nine species is 3.0 m at a 0.1 m trunk and 13.0 m at 0.7 m, so (13.0 − 3.0) / 0.6 = 16.7 per metre, plus about 1.3 m. It runs up to about 2 m off for single species.

A second route, for any forest: [Jucker and others 2017](https://doi.org/10.1111/gcb.13388) fit `trunk_cm = a × (height × crown_width)^b`, with global a = 0.557 and b = 0.809 (as coded in [itcSegment](https://raw.githubusercontent.com/cran/itcSegment/master/R/dbh.R)) [P]. It uses fractional powers, so under ADR 0003 it belongs in a lookup table, not in generation code.

## 4. Open-grown against forest-grown

Every source that compares the two says the same thing. Crowding makes trees **taller and straighter**, with **a high crown start**, **a narrow crown** and **fewer low limbs** ([P] Silvics: white oak, red oak, beech, bald cypress, black willow, noble fir).

| Measure | Open | Forest | Tag |
|---|---|---|---|
| Height | 0.7–0.8 of forest height | 1 | [E]: no source compares the two at the same age |
| Crown width | 1 | about 0.5 | [E] |
| Crown share | 0.7–0.9 | 0.3–0.5; conifers 0.55 | [E]; vigorous balsam fir ≥ 0.7 [P] |
| Crown start | 0.1–0.2 of height | 0.5–0.65 of height | [E]; tamarack clear for 1/2–2/3 at 25–30 years [P] |
| Trunk | short, thick, strongly tapered, root flare | long, column-like, little taper | [I] |
| Dead stubs | few | many below the crown; white pine dead limbs stay over 25 years [P] | |

**For the grower [I]:** use one number, crowding from 0 to 1, and blend these values. Do not branch on "forest tree" and "field tree".

## 5. Light, wind, slope and the tree line

### Edges and gaps

- Trees on a gap edge grow lopsided toward the light. In one study more than 9 in 10 border trees did, with a mean long-to-short crown ratio of 1.58 against about 1.00 in closed forest ([study](https://www.sciencedirect.com/science/article/abs/pii/S0378112720310586)) [NV, abstract-level]. Another found 1.26 ([study](https://www.researchgate.net/publication/252658792)) [NV].
- **Grower [E]:** at an edge, scale limbs on the open side by 1.25 and on the crowded side by 0.8. That gives a ratio of 1.56. Carry the low limbs lower on the open side.
- I found no number for how far the **stem** leans at edges.

### Wind

The Griggs–Putnam index reads wind strength from tree shape ([NREL guide](https://docs.nlr.gov/docs/fy03osti/34341.pdf)) [S].

| Class | What the tree shows | Mean wind m/s |
|---|---|---|
| 0 | nothing | – |
| I | slight brushing: twigs bend downwind | 3–4 |
| II | slight flagging | 4–5 |
| III | moderate flagging | 5–6 |
| IV | complete flagging: limbs only downwind | 6–7 |
| V | partial throwing: stem leans | 7–8 |
| VI | complete throwing | 8–9 |
| VII | carpeting: a mat on the ground | 10 or more |

**Grower [I]:** this maps straight onto a single exposure value: shorten upwind limbs, then drop them, then bend the stem, then flatten the tree. The game already has wind bands by latitude ([terrain.md](../terrain.md), line 251), so the downwind side can be fixed per place and stay deterministic.

### Slope and snow

- A "pistol-butt" trunk curves out from the slope and then turns up. It comes from soil creep or snow pressure [NV]. I found **no figure** for how common it is.
- Mountain hemlock shows bent boles and drooping leaders; Alaska-cedar's narrow flexible crown survives snow and avalanche tracks ([P] Silvics).
- **Grower [E]:** on slopes past about 0.3, offset the lowest 1–2 m of the trunk downhill and curve it back to vertical.

### The tree line

- The tree line sits where the growing-season root-zone temperature is about **6.7 ± 0.8 °C**: 5–6 °C near the equator, 6–7 °C boreal, 7–8 °C temperate ([Körner and Paulsen 2004](https://doi.org/10.1111/j.1365-2699.2003.01043.x)) [NV: figures from a search summary; I did not open the paper].
- Above good growth, spruce and hemlock become **krummholz**: knee-high shrubby mats that spread by rooting their low limbs ([P] Silvics: picea/glauca, tsuga/mertensiana).
- **Grower [I]:** shrink height smoothly with temperature, then switch to the mat form in the last band. Use temperature, not altitude, so it works on the whole Planet.

## 6. Colours, textures and roots

All colours are **linear RGB**, as `materials.toml` stores them.

### Bark

The "measured" column is computed by me from mean stem-bark reflectance spectra in [Juola and others 2022](https://doi.org/10.1002/ece3.8718) ([data](https://doi.org/10.17632/pwfxgzz5fj.2)) [E from P]. Method: reflectance weighted by a fit of the CIE 1931 colour curves (Wyman, Sloan and Shirley 2013), flat light, converted to linear sRGB, each channel scaled so a white surface is (1, 1, 1).

| Form | Bark colour, linear RGB | Texture at 5 cm | Tag |
|---|---|---|---|
| Oak | 0.19, 0.15, 0.10 | deep vertical ridges, 2 Voxels wide on old trunks | colour measured; texture [NV] |
| Beech | 0.26, 0.23, 0.17 (linden, as a smooth grey stand-in) | smooth, pale grey, no ridges | [E]; beech not in the data |
| Birch (silver) | 0.22, 0.19, 0.14 whole-stem mean; white patches nearer 0.5 | white with black horizontal dashes, dark rough base | mean measured; patch values [E] |
| Maple | 0.15, 0.12, 0.07 | grey-brown plates | colour measured |
| Willow | 0.17, 0.13, 0.09 | grey-brown, furrowed ([NC State](https://plants.ces.ncsu.edu/plants/salix-babylonica/)); young whips yellow to red-brown | colour [E] |
| Aspen | 0.13, 0.10, 0.07 mean | pale grey-green upper stem with dark scars | colour measured; look [NV] |
| Lombardy poplar | 0.10, 0.09, 0.07 | dark grey, furrowed ([NC State](https://plants.ces.ncsu.edu/plants/populus-nigra/)) | [E] |
| Pine | 0.15, 0.12, 0.09; upper stem orange about 0.35, 0.16, 0.06 | thick plates low, flaking orange high | mean measured; orange [E] |
| Spruce | 0.16, 0.12, 0.07 | small round scales | colour measured |
| Fir | 0.20, 0.18, 0.14 | smooth grey when young | [E] |
| Larch | 0.18, 0.11, 0.07 | rough, red-brown | [E] |
| Cypress | 0.16, 0.11, 0.07 | long fibrous strips | [E] |
| Acacia | 0.10, 0.08, 0.06 | dark, fissured | [E] |
| Baobab | 0.25, 0.20, 0.16 | smooth grey, folds, thick and fibrous ([source](https://tropical.theferns.info/viewtropical.php?id=Adansonia+digitata)) | colour [E] |
| Rainforest | 0.22, 0.18, 0.13 | often smooth and pale, patched; buttressed base | [E] |
| Palm | 0.20, 0.16, 0.11 | ring scars every 1–3 Voxels | [E] |
| Cherry | 0.14, 0.06, 0.04 | glossy red-brown with horizontal bands ([NC State](https://plants.ces.ncsu.edu/plants/prunus-serrulata/)) | colour [E] |
| Sequoia | 0.22, 0.09, 0.04 | red-brown, spongy, very deep furrows ([NC State](https://plants.ces.ncsu.edu/plants/sequoiadendron-giganteum/)) | colour [E] |

The game's `bark` is 0.28, 0.19, 0.12. In brightness that is above the measured oak, maple, pine, spruce and aspen means, and below ash, grey alder and linden.

**These computed values disagree with the albedo research.** It gives real bark as 0.09, 0.06, 0.04 (visible range 0.06–0.20), about half of most means here. I have not found why. So use this table for the differences between kinds, and keep the overall level from the albedo research and look.md.

**Fit with the look spec.** [look.md](../look.md) sets each albedo to about 1.35 times the real value. Apply the same factor to these, using the [material albedo research](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/research/material-albedo/docs/research/material-albedo.md) for the generic bark, wood and leaf values. **What matters most is the ratio between kinds [I].**

### Wood (cut or broken)

Computed by me from CIELAB values measured on planed radial surfaces (D65, 10°) in [Wood Research 58(1), 2013](https://www.woodresearch.sk/wr/201301/15.pdf) [E from P].

| Wood | Linear RGB |
|---|---|
| Spruce | 0.82, 0.66, 0.47 |
| Maple | 0.78, 0.62, 0.46 |
| Poplar | 0.78, 0.61, 0.43 |
| Beech | 0.75, 0.57, 0.41 |
| Birch | 0.65, 0.46, 0.33 |
| Pine, sapwood → heartwood | 0.80, 0.57, 0.36 → 0.76, 0.48, 0.27 |
| Larch | 0.74, 0.45, 0.26 |
| Cherry | 0.68, 0.42, 0.26 |
| Oak, sapwood → heartwood | 0.76, 0.58, 0.36 → 0.57, 0.39, 0.25 |

These are fresh planed boards, so they are far brighter than the generic real wood value of 0.32, 0.20, 0.10. Broken and weathered wood in a standing tree is duller [I]. Use this table for **hue and order** (spruce pale, oak heart and cherry dark and warm). Old dead wood turns grey, about 0.25, 0.23, 0.20 [E].

### Leaves

Computed by me the same way from June–August spectra in [Hovi, Raitio and Rautiainen 2017](https://www.silvafennica.fi/article/7753) ([data](https://doi.org/10.17632/nvgjcn5nsx.1)) [E from P].

| Leaf | Upper side | Underside |
|---|---|---|
| Oak | 0.047, 0.072, 0.034 | 0.099, 0.138, 0.059 |
| Silver birch | 0.073, 0.106, 0.044 | 0.154, 0.192, 0.078 |
| Norway maple | 0.042, 0.065, 0.031 | 0.097, 0.129, 0.063 |
| Goat willow | 0.059, 0.088, 0.038 | 0.117, 0.151, 0.084 |
| Aspen | 0.055, 0.085, 0.030 | 0.137, 0.179, 0.071 |
| Balsam poplar | 0.062, 0.090, 0.042 | 0.245, 0.265, 0.153 |
| Bird cherry | 0.051, 0.075, 0.036 | 0.097, 0.129, 0.059 |
| Scots pine | 0.112, 0.152, 0.099 | 0.084, 0.118, 0.065 |
| Norway spruce | 0.076, 0.107, 0.046 | not measured here |
| Balsam fir | 0.060, 0.087, 0.044 | 0.146, 0.193, 0.160 |
| Larches (mean of 3) | 0.065, 0.099, 0.044 | not measured here |

- Conifer needles in this data are **not darker** than broadleaves. The albedo research gives needles as darker (0.03, 0.075, 0.03 against 0.05, 0.13, 0.03). Needles are hard to measure one by one, and a conifer crown shades itself, so keep needles darker in the game [I].
- **Undersides are paler**: fir is silver-grey below, poplar and birch flash pale in wind. A crown seen from below should not use the top colour.
- Game `leaves` is 0.16, 0.38, 0.10. The oak leaf is 0.047, 0.072, 0.034, so the game value is **3 to 5 times brighter** (red 3.4, green 5.3, blue 2.9).

Not measured: tropical, mangrove, palm, acacia and baobab leaves. [E]: mangrove and rainforest dark glossy green near 0.035, 0.10, 0.02 (the game research's "jungle leaves"); acacia and baobab a dusty 0.12, 0.15, 0.04 ("savanna leaves"); cypress blue-green near 0.05, 0.09, 0.06; cherry blossom pale pink near 0.65, 0.42, 0.47.

### Roots and bases

| Form | What shows above ground | Tag |
|---|---|---|
| Oak | broad root flare; taproot gives way to wide laterals; root spread beyond crown (root to crown area 3.4–5.8 : 1) | [P] Silvics: quercus/alba |
| Beech | shallow "heart" roots to 1.5 m; surface roots near the trunk | [P] / surface look [NV] |
| Birch, black cherry, willow, spruce, fir | shallow spreading roots; wind throws them over, leaving a root plate | [P] Silvics |
| Tamarack | shallow plate roots | [P] |
| Bald cypress | swollen buttressed base; knees to 3.7 m | [P] |
| Mangrove | arching stilt roots 2–4.5 m | [S] |
| Rainforest | plank buttresses; on 32% of trees over 10 cm in one 20 ha plot | [S] [study](https://academic.oup.com/jpe/article/6/2/187/921212) |
| Palm | narrow swollen base with a mat of thin roots | [NV] |
| Baobab | trunk meets the ground with almost no flare | [NV] |
| Sequoia | roots run 30 m or more; base much wider than the trunk above | [P] Silvics: sequoia/gigantea |

I found no sourced buttress heights.

## 7. Age, damage and dead wood

### Lifespans

| Form | Typical old age, years (maximum) | Source |
|---|---|---|
| Ornamental cherry | 15–20 | [S] NC State |
| Black willow | 70 (85) | [P] Silvics |
| Birch | 60–70 mature; few pass 140–200 (225) | [P] |
| Cottonwood | vigorous to 80–90 | [P] |
| Aspen | 200 (226) | [P] |
| Tamarack | 150–180 (335) | [P] |
| Balsam fir, black spruce | about 200 | [P] |
| White spruce | 250–300 (about 1,000 in the far north) | [P] |
| White pine | 200 (over 450) | [P] |
| Ponderosa pine, sugar maple | 300–600, 300–400 | [P] |
| Bald cypress | 400–600 | [P] |
| Oak | 600 | [P] |
| Sitka spruce, Alaska-cedar | 700–800 | [P] |
| Coast redwood | about 2,200 | [P] |
| Giant sequoia | height levels off near 76 m at 800–1,500 years | [P] |

### How proportions change with age

Values are fractions of the mature tree. All **[E]**, shaped by these facts: height levels off before girth does; young sequoias keep most of their dead limbs; old giants lose tops; lodgepole and conifer crowns shorten in stands ([P] Silvics).

| Stage | Age, share of typical old age | Height | Trunk width | Crown width | Crown start | Look |
|---|---|---|---|---|---|---|
| Young | 0.05–0.15 | 0.2–0.4 | 0.1 | 0.3 | at the ground | one clear leader, narrow cone even in oaks, smooth bark |
| Pole | 0.15–0.35 | 0.6–0.8 | 0.3 | 0.5 | rising | thin and straight, lowest limbs dying |
| Mature | 0.35–0.8 | 1 | 1 | 1 | as in 1a | the form's own outline |
| Old | 0.8–1.5 | 1.0–1.05 | 1.4–2 | 1.1 | high, plus a few huge low stubs | flat or broken top, dead limbs, hollows, deep bark, wide base |

For scale: coast redwood is 30–46 m at 50 years and 50–67 m at 100 years, against about 90 m at full height [P]. Sequoia at 400 years is 34–73 m [P].

### Dead, broken and hollow

| Fact | Value | Source |
|---|---|---|
| Snags (standing dead) | generally under 10% of standing trees in unmanaged forest | [S] [WSL chapter](https://www.wsl.ch/fileadmin/user_upload/WSL/Mitarbeitende/buetler/InFocus-Integrate-chapterHabitat_trees-final.pdf) |
| Very large habitat trees (over 70 cm) | 10–20 per ha in virgin forest, under 0.5–2 in managed | [S] same, citing Nilsson and others 2002 |
| Large living trees (over 50 cm) | median 72.6 per ha old-growth, 16.3 mature | [P] [Burrascano and others 2013](https://www.uvm.edu/giee/pubpdfs/Burrascano_2013_Forest_Ecology_and_Management.pdf) |
| Fallen and standing dead wood | median 151 m³/ha old-growth, 68 mature | [P] same |
| Hollow oaks by age | under 1% below 100 years; about 50% at 200–300; all past 400 | [S] WSL chapter, citing Ranius and others 2009 (south-east Sweden, mostly pasture oaks) |
| Where cavities are | over 80% in living trees; more likely in thick trunks | [S] same |
| Fire scars | almost all large sequoias; common at ponderosa bases | [P] Silvics |
| Dead tops | common in old sequoias | [P] Silvics |
| Broken tops | often broken at 3–6 m in black spruce | [P] Silvics |
| Hollow and still alive | baobab survives a burnt-out interior; hollows used as rooms | [S] Tropical Plants Database |

**I found no stand-level figure for how many trees have broken tops.**

**Grower defaults [E]** for old forest, to judge by eye:

| Feature | Share of trees |
|---|---|
| Snag (dead, standing) | 1 in 15 (7%) |
| Fallen log | about 1 per snag |
| Broken or dead top | 1 in 3 of old-stage trees |
| Hollow | old-stage broadleaves and cedars 1 in 2; young trees none |
| Fire scar at base | only on thick-barked forms in dry Biomes |

A snag keeps the trunk and the thickest limbs, loses twigs and leaves first, then bark, and greys. A hollow needs a shell at least 2 Voxels thick to read as a tree [I].

## 8. Which grow together, and at what spacing

### Spacing

Real stands run from very dense to very open: 1,080–6,730 white spruce per ha where self-thinning starts; 1,260 cypress plus 258 tupelo per ha in a 63-year stand ([P] Silvics). One lodgepole stand held 247,000 stems per ha at 1.2 m tall [P], an extreme case.

**Working [E].** For a closed canopy, place mature trees about one forest crown width apart. Trees per ha ≈ 10,000 / spacing².

| Group | Spacing m | Trees per ha | Canopy cover |
|---|---|---|---|
| Spruce and fir forest | 4–6 | 280–625 | closed |
| Pine forest | 6–9 | 120–280 | open to closed |
| Temperate broadleaf | 7–10 | 100–200 | closed |
| Old-growth temperate | 10–14, with young ones in gaps | 50–100 large | closed, ragged |
| Rainforest canopy | 9–12, plus 3–5 for the understory | 70–120 large | layered |
| Savanna | 20–60 | 3–25 | open |
| Mangrove | 2–5 | 400–2,500 | closed |

The mature spacing is only for the big trees. Young and pole stages fill between them.

### Groups by climate

| Game Biome ([biomes.toml](../../crates/planet-gen/biomes.toml)) | Common | Some | Rare or special | Basis |
|---|---|---|---|---|
| Temperate forest | oak, beech, maple | birch, cherry, pine | spruce on cool slopes | [P] Silvics associates: beech with sugar maple, red maple, yellow birch, basswood, black cherry, white pine, red spruce; white oak with other oaks and hickories |
| Lush valley | oak, maple, beech | birch, willow by water | cherry | [I] |
| Meadow | lone oaks, birch copses | cherry | – | [I] |
| Boreal valley | spruce, fir | birch, aspen, larch | pine | [P] Silvics: black spruce with white spruce, aspen, balsam fir, birch, tamarack |
| Wetlands | willow, swamp cypress (warm), larch (cold) | poplar | black spruce on peat | [P] Silvics |
| Alpine highlands, Rocky mountains | pine, spruce, fir | larch | krummholz near the tree line | [P] Silvics |
| Rocky cliff coast | pine | spruce (Sitka in wet cool) | giants in wet temperate | [P] Silvics: Sitka with western hemlock, Douglas-fir, redwood |
| Snowy plains, Tundra valley | dwarf spruce | birch, larch | krummholz | [P] Silvics |
| Cold steppe | pine, poplar along water | birch | – | [I] |
| Riverbanks in dry Biomes | poplar, willow | tamarisk-like shrubs | cypress (column) | [I] |
| Savanna | umbrella acacia | baobab (lone) | palm near water | [S] Tropical Plants Database |
| Jungle, Jungle mountains | canopy and understory rainforest forms | emergents (about 1 in 30 [E]) | palms; buttressed trunks | [P] Poorter and others; [E] |
| Sandstone valley, Desert dunes | palm at water | acacia | – | [I] |

Not placed by any current Biome: **mangrove** (needs a warm salt shore) and **giant sequoia** (wet or mild mountains). Sandy beach, frozen coast and oceans have no plants today.

**Mixing [I]:** real forests are patchy. Pick a lead form per patch of some tens of metres, then sprinkle the others. A per-tree random mix reads as noise from far away.

## 9. Engine limits you will hit

| Limit today | Value | What it blocks |
|---|---|---|
| Upward reach | 42 m ([trees.rs:148](../../crates/planet-gen/src/planet/trees.rs)) | sequoia 76 m, redwood, tall emergents |
| Sideways reach | 12.5 m (25 m wide) | General Sherman's 32 m crown, old baobab (38 m), big emergents |
| Kinds | 8 Plant kinds; bark, wood and 5 leaf Materials | per-form bark colour needs new Materials |

Options [I]: raise the reach for giants only, or scale giants to about 40 m and 25 m wide. A 40 m tree with a 4 m trunk and a bare lower 20 m may still read as a giant beside 20–30 m forest trees. That is a choice for you, and it has a cost in the Residency and far-field work.

## 10. The traits that tell forms apart

### At 5 m (you see Voxels)

1. **Bark colour and pattern:** birch white with dashes; sequoia red and furrowed; beech smooth grey; palm ringed; cherry banded.
2. **Base:** flare, buttress, stilt roots, knees, or none.
3. **Leaf clump shape and grain:** needle sprays, flat fir plates, hanging willow whips, fronds, round leaf clumps.
4. **How limbs leave the trunk:** whorls or scattered; level, lifted or hanging.
5. **Leaf colour, including the pale underside** overhead.
6. **Damage detail:** dead stubs, scars, hollows, peeling strips.

### At 50 m (you see one tree)

1. **Outline:** cone, column, dome, umbrella, tuft, bottle.
2. **Width against height:** from 0.1 (column cypress) to over 1 (acacia).
3. **Crown start:** how much bare trunk shows.
4. **Limb direction:** drooping spruce against lifting poplar.
5. **Trunk thickness against height:** baobab and sequoia against birch.
6. **Gaps in the crown:** airy birch, larch and pine against solid beech, maple and fir.

### At 500 m (you see a forest)

1. **Skyline shape:** spikes (spruce, fir), round bumps (broadleaf), flat caps (acacia, old pine), tufts (palm).
2. **Height above neighbours:** emergents and giants break the line.
3. **Canopy tone and brightness:** dark conifer, lighter birch and aspen, dusty savanna.
4. **Spacing and cover:** closed, patchy or scattered.
5. **Patches:** stands of one form against another.
6. **Pale or grey marks:** white birch and aspen stems at edges, grey snags, bare giant tops.

**For the far view [I]:** 500 m is level-of-detail territory (ADR 0002). Outline, height, tone and spacing must survive coarsening. Bark and limb detail need not.

## 11. What I could not find

- **Measured branch angles by order** for any form. The angles here are model settings or estimates.
- How branch angles differ **open-grown against forest-grown**.
- How common **pistol-butt trunks** or **leaning stems** are.
- How common **broken tops** are across a stand.
- How often **baobabs** are hollow.
- **Buttress heights** in rainforest trees.
- **Architectural models** for birch, willow, baobab, acacia, cherry, cypress and sequoia.
- **Measured bark colours** for beech, willow, fir, larch and all tropical forms; **leaf colours** for all tropical forms.
- Sources I could not open: the Weber–Penn paper itself (timed out; I used Arbaro) and one architecture review ([AoB](https://pmc.ncbi.nlm.nih.gov/articles/PMC5710528/)).
