# Plant kinds: the approved numbers

The numbers behind the shapes picked in #502, for the build tickets of [`docs/plants.md`](../plants.md). They are **starting values**: the picked look counts, and a build ticket may tune a number to reach it.

- **Drawn** is what the prototype drew, one seed each. "#496" is the research on real trees, much of it estimated.
- "open / forest" is crowding 0 and crowding 1. Crown width is the furthest leaf from the trunk, doubled.
- Clump size and wind stiffness are guesses, accepted by eye on the sheets. Where this file and `docs/plants.md` differ, `docs/plants.md` wins.
- The sheets named here (`21-settings.png` and so on) are look boards. They stay local and are not in the repo.
- The prototype's code is on the branch `proto/tree-shapes-502`, and the bark's on `proto/bark-503`. Neither is for merging.

## 1. Size by age

Height × crown width in metres, open / forest, drawn.

| kind | young | grown | very old | #496 height (grown) | #496 crown width | trunk m: drawn open | #496 trunk |
|---|---|---|---|---|---|---|---|
| oak | 6×4 / 8×4 | 19×22 / 27×12 | 19×26 / 28×14 | 18 / 28 | 15 / 8 | 1.00 | 0.8 |
| maple | 5×4 / 8×4 | 18×18 / 28×11 | 19×22 / 29×13 | 18 / 30 | 16 / 8 | 0.84 | 0.8 |
| birch | 4×3 / 6×2 | 14×8 / 21×6 | 15×10 / 22×7 | 14 / 20 | 6 / 3.5 | 0.34 | 0.3 |
| willow | 5×4 / 5×4 | 11×15 / 15×10 | 12×19 / 16×12 | 11 / – | 11 / – | 0.89 | 0.7 |
| poplar | 6×2 / 7×1 | 21×4 / 24×3 | 21×4 / 25×3 | 18 / – | 3.5 / – | 0.63 | 0.6 |
| cherry | 4×3 / 5×3 | 8×12 / 11×8 | 8×14 / 12×9 | 8 / – | 9 / – | 0.44 | 0.4 |
| pine | 6×4 / 9×3 | 20×10 / 30×9 | 21×12 / 31×10 | 20 / 32 | 10 / 6 | 0.79 | 0.8 |
| spruce | 7×3 / 9×2 | 24×9 / 31×8 | 25×10 / 32×7 | 25 / 32 | 8 / 5 | 0.73 | 0.7 |
| larch | 6×4 / 8×2 | 19×10 / 28×6 | 20×12 / 29×7 | 18 / 28 | 8 / 5 | 0.55 | 0.5 |
| swamp cypress | 8×5 / 10×3 | 25×13 / 34×8 | 26×16 / 34×12 | 25 / 35 | 12 / 7 | 1.47 | 1.5 |
| redwood | 19×10 / 24×8 | 63×27 / 81×20 | 64×33 / 82×24 | 76 | 25–32 | 5.78 | 6 |
| umbrella acacia | 4×6 / 5×4 | 9×14 / 11×10 | 9×15 / 11×11 | 9 / – | 12 / – | 0.47 | 0.4 |
| baobab | 7×6 / 8×5 | 24×22 / 27×17 | 22×21 / 25×15 | 17 / – | 18 / – | 3.2 | 6 |
| jungle tree | 7×6 / 10×6 | 25×21 / 31×18 | 25×21 / 32×21 | 30 (forest) | 14 | 0.95 | 0.8 |
| jungle giant | 15×10 / 17×12 | 50×41 / 58×30 | 52×49 / 60×39 | 50 | 24 | 2.52 | 1.5 |
| palm | 3×6 / 4×6 | 16×11 / 20×10 | 17×12 / 20×10 | 18 | 9 | 0.44 | 0.4 |
| fir | 6×3 / 9×2 | 20×9 / 30×7 | 21×10 / 31×7 | 20 / 30 | 7 / 5 | 0.68 | 0.6 |
| beech | 6×5 / 9×4 | 20×17 / 29×11 | 21×21 / 30×13 | 20 / 28 | 12 / 7 | 0.76 | 0.7 |
| column cypress | 5×1 / 6×1 | 17×2 / 19×2 | 17×2 / 19×2 | 16 / – | 1.5 / – | 0.53 | 0.5 |
| small jungle tree | 4×2 / 5×2 | 9×8 / 11×6 | 9×9 / 12×8 | 10 | 4 | 0.21 | 0.15 |
| mangrove | 4×3 / 4×3 | 9×11 / 14×8 | 10×13 / 15×9 | 10 / 20 | 8 / 5 | 0.44 | 0.4 |


Most baobabs are drawn slimmer and taller than the #496 figures (#524, the user's feedback: the
bottle trunk made savanna trees look stubby): about 3.4 m of trunk when grown. The old ones, one
tree in ten, thicken evenly with age up to a very old giant about 7 m through, a little shorter and
fuller in the belly, so only a few in a hundred are giants.

## 2. Shape

Angles are from the trunk (0° up along it, 90° level). "Bare" is the share of the height under the crown in a grown forest tree (a willow's whips hang down past it).

| kind | crown outline | bare in forest: drawn | #496 | branch angle: drawn | #496 | leaf clump radius m (guess) |
|---|---|---|---|---|---|---|
| oak | wide rugged dome | 57% | 60% | 85° low → 40° top | 75→35 | 0.85–1.3 |
| maple | dense oval dome | 55% | 55% | 70° low → 40° top | 70→40 | 0.7–0.95 |
| birch | light narrow oval | 60% | 60% | 55° low → 30° top | 55→30 | 0.35–0.55 |
| willow | dome with curtains | 44% | no forest figure (10% open) | 45° low → 25° top | 30→10, whips hang | 0.45–0.7 |
| poplar | thin column | 18% | no forest figure (5% open) | 25° low → 15° top | 30 throughout | 0.4–0.62 |
| cherry | low vase, flat spread | 49% | no forest figure (20% open) | 65° low → 40° top | 70→45 | 0.45–0.75 |
| pine | open irregular, flat top with age | 67% | 65% | 95° low → 45° top | 100→55 | 0.65–0.95 |
| spruce | sharp narrow cone | 42% | 45% | 110° low → 55° top | 115→50 | 0.42–0.6 |
| larch | airy cone | 58% | 60% | 95° low → 55° top | 110→10 | 0.28–0.42 |
| swamp cypress | cone, flat top when old | 62% | 65% | 90° low → 55° top | 90→50 | 0.45–0.7 |
| redwood | column trunk, ragged blunt top | 57% | no forest figure (45% open) | 100° low → 50° top | 110→60 | 1.2–1.7 |
| umbrella acacia | flat umbrella | 76% | no forest figure (70% open) | forks low ~30°, then level | 45, then level | 0.65–1.0 |
| baobab | tall tapering trunk, wide flat crown | 69% | no forest figure (65% open) | 55° low → 15° top | 60, splits at top | 0.45–0.8 |
| jungle tree | flat-topped dome, high | 66% | no forest figure (65% open) | 60° low → 30° top | 60→30 | 0.9–1.4 |
| jungle giant | wide cap above the canopy | 69% | no forest figure (65% open) | 70° low → 35° top | 60→30 | 1.6–2.4 |
| palm | one tuft of fronds | 79% | all but the tuft | fronds up → hanging | 10 → 150 | fronds, not clumps |
| fir | dense cone, blunt tip | 40% | 40% | 90° low → 65° top | 95→60 | 0.42–0.55 |
| beech | broad round head | 50% | 50% | 65° low → 35° top | 70→35 | 0.65–1.0 |
| column cypress | flame-shaped column | 15% | no forest figure (2% open) | 15° low → 10° top | 15 throughout | 0.24–0.32 |
| small jungle tree | small narrow crown | 58% | no forest figure (55% open) | 65° low → 35° top | (as canopy) | 0.5–0.8 |
| mangrove | round top on stilts | 58% | 65% | 60° low → 35° top | 60→30 | 0.55–0.85 |


## 3. Look, wind, autumn, Biomes

Wind stiffness: 0 moves freely, 1 hardly moves (#152 does the moving). Autumn colour is shading only (`docs/clouds.md`), never Voxels.

| kind | leaf Material | bark Material | wind stiffness | autumn | Biomes |
|---|---|---|---|---|---|
| oak | oak leaf, mid dark green | dark brown | .80 | russet brown | Temperate forest (leads), Lush valley, Meadow (lone), water in Arid peaks, Sandstone valley and Desert dunes |
| maple | maple leaf, fresh mid green | grey brown (share with oak) | .65 | red to orange | Temperate forest, Lush valley |
| birch | birch leaf, light yellow green | white with dark dashes | .25 | yellow | Temperate forest cool side, Lush valley water, Meadow copses, Boreal, Tundra, Snowy plains, Cold steppe |
| willow | willow leaf, grey yellow green | brown | .10 | pale yellow | Lush valley, Meadow, Cold steppe, Savanna, Arid peaks, Sandstone valley, Desert dunes (all by water), Wetlands |
| poplar | poplar leaf, mid green | grey green brown | .35 | bright yellow | Meadow, Cold steppe, Arid peaks (all by water) |
| cherry | blossom, pale pink | red brown | .55 | none: pink all year | Lush valley (rare), Meadow (warm) |
| pine | pine needle, dull blue green | orange upper trunk, dark foot | .70 | none | Temperate cool side, Boreal (rare), Alpine, Rocky mountains, Cold steppe (lone), Arid peaks, Sandy beach (cool), Rocky cliff coast |
| spruce | spruce needle, very dark green | dark brown (share with oak) | .65 | none | Boreal (leads), Alpine, Rocky mountains, Tundra, Snowy plains, Rocky cliff coast |
| larch | larch needle, light yellow green | red brown | .40 | gold | Boreal, Alpine, Rocky mountains, Tundra, Snowy plains |
| swamp cypress | swamp cypress needle, soft green | brown (share with oak) | .60 | rust orange | Wetlands |
| redwood | redwood needle, deep green | red | .95 | none | A few coastal groves only: Temperate forest and wet Rocky cliff coast by the sea (`docs/plants.md`) |
| umbrella acacia | acacia leaf, olive | dark grey brown | .70 | none | Savanna, desert and sandstone waterside (with palm) |
| baobab | baobab leaf, yellow olive | smooth pink grey | .98 | none | Savanna (lone) |
| jungle tree | jungle leaf, saturated dark green | pale tan | .65 | none | Jungle, jungle mountains |
| jungle giant | jungle leaf (shared) | pale tan (shared) | .85 | none | Jungle, jungle mountains (lone) |
| palm | palm leaf, bright green | ringed tan | .20 | none | Wetlands, Jungle, water in Savanna and deserts, Sandy beach (warm), Mangrove coast (dry side) |
| fir | fir needle, blue silver | smooth grey | .70 | none | Temperate cool side, Boreal, Alpine, Rocky mountains |
| beech | beech leaf, light fresh green | smooth pale grey | .60 | copper | Temperate forest (leads), Lush valley water |
| column cypress | cypress, near-black green | dark brown | .40 | none | Meadow (warm), Arid peaks, Rocky cliff coast (warm) |
| small jungle tree | jungle leaf (shared) | pale tan (shared) | .35 | none | Jungle, jungle mountains |
| mangrove | mangrove leaf, glossy dark green | brown | .75 | none | Mangrove coast (new) |


## 4. What tells it apart

| kind | at 5 m | at 50 m | at 500 m |
|---|---|---|---|
| oak | few heavy crooked limbs, root flare | widest dome on a short bole (open) | big lumpy crown, wider than tall |
| maple | denser, finer clumps than oak, limbs rise more | rounder, taller oval | closed round dome |
| birch | white bark with black dashes | thin white poles, airy crown | pale marks in the stand, light canopy |
| willow | hanging strings of leaves to near the ground | curtain dome | low soft pale dome |
| poplar | all limbs sweep up from near the ground | tall thin column | a row of spikes above the others |
| cherry | pink blossom, low fork | low wide pink vase | a pink spot |
| pine | orange bark high up, pads of needles at branch ends | bare pole with a broken-up head | ragged flat tops with gaps |
| spruce | branches hang, tips turn up, clumps droop | sharp dark cone to the ground | dark saw-tooth skyline |
| larch | thin drooping branches, small tufts, sky through | light see-through cone | pale cone among dark ones |
| swamp cypress | buttressed foot and knees | wide foot, thin flat sprays | tall open cones over wet ground |
| redwood | a wall of red fibrous trunk | giant columns, crown high up | stands far above the forest |
| umbrella acacia | low fork, thin flat leaf layer | flat table on a forked stem | flat discs, well spaced |
| baobab | smooth grey wall of a trunk | thick tapering trunk, root-like crown | thick pale posts |
| jungle tree | buttress roots, smooth pale bark | high dome on a clean pole | the closed canopy itself |
| jungle giant | huge plank buttresses | wide layered cap | single domes above the canopy |
| palm | ringed curved trunk, leaflets | single tuft on a bent pole | stars on sticks |
| fir | flat level plates of needles | layered blue cone | blue grey among dark spruce |
| beech | smooth grey bark, flat sprays | many slender limbs, layered | broad round head, lighter than oak |
| column cypress | dense upright sprays to the ground | dark narrow flame | dark exclamation marks |
| small jungle tree | thin stem, small crown | fills the space under the canopy | not seen |
| mangrove | arching stilt roots | green mass on a tangle of legs | low dense fringe along the water |


## 5. Special settings (`21-settings.png`)

One each, on a kind that suits it. Each is the same tree as on its sheet, bent or cut by a setting; the ground around the anchor picks the setting.

| setting | drawn on | what changes | when the world uses it |
|---|---|---|---|
| leaning over water | willow | the trunk goes out low over the bank and turns up again | anchor within a few metres of fresh water, on the water side |
| bent by wind | pine | the crown is swept to one side, the windward side is bare | Rocky cliff coast, Alpine, Cold steppe; one wind direction per place |
| tree line, stunted | spruce | short, twisted, dead spikes | the last band under the tree line |
| tree line, krummholz | spruce | a mat of crawling limbs, knee to chest high | above the stunted band |
| on a slope | oak | the butt leaves the ground sideways and turns upright | slope over about 25° |
| at a cliff edge | beech | leans out, roots hang down the face | anchor within a crown radius of a drop |

## 6. Dead wood (`22-deadwood.png`)

Dead standing trunk (spruce), broken top with the top lying by it (oak), great limbs broken off (old oak), fallen tree with its root plate and moss (beech), broken stump (oak), a hollow with a room a person stands in (redwood butt, shown whole and cut open), a fire scar (pine).

**How often:** in a forest, 1 tree in 20 is dead or fallen (snag, fallen, stump by equal shares); broken tops and limbs only on very old trees; hollows only in very old trunks over 2.5 m across; fire scars only where the Biome burns (Savanna, pine stands).

## 7. Vines, moss, kelp, seagrass (`23-vines.png`, `24-sea.png`)

- **Vines, three ways:** hanging free from a leaning cliff (Jungle mountains), clinging to a sheer face, lying on a 30° slope. All three are walks over the surface or curtains from the lip, so they need the ground's shape and nothing else.
- **Moss:** low lumps on the upper side of fallen wood and round stumps. A ground Material, not a Plant.
- **Kelp:** from the bed to the surface, 2–12 m, with the top trailing along the surface. **Seagrass:** knee-high tufts in the shallows. `24-sea.png` shows both from above with the bed visible to 2 m and to 8 m, and in section from the side.
- **Wind and water movement (#152):** vine curtains move freely (stiffness .05), clinging and lying vines not at all (1.0), kelp and seagrass sway with the water (.10).

## 8. What one Plant costs

A record of the prototype, not a gate. Level-0 Voxels (5 cm) and 8³ bricks holding at least one Voxel, one tree alone. New kinds: mean of 3 seeds. Today's: mean of 12.

### Today's four kinds

| kind | height m | Voxels | bricks |
|---|---|---|---|
| broadleaf | 14 | 448,424 | 2,860 |
| conifer | 20 | 530,552 | 3,017 |
| jungle | 32 | 1,843,325 | 10,550 |
| savanna | 9 | 275,164 | 2,084 |


### The prototype's kinds

"× today" compares bricks, open, with the nearest of today's kinds.

| kind | height m open / forest | Voxels open | Voxels forest | bricks open | bricks forest | × today (bricks) |
|---|---|---|---|---|---|---|
| oak | 18 / 28 | 1,620,921 | 1,042,835 | 9,912 | 5,457 | 3.5× broadleaf |
| maple | 18 / 28 | 983,350 | 609,728 | 7,022 | 3,896 | 2.5× broadleaf |
| birch | 14 / 21 | 128,973 | 99,558 | 1,287 | 876 | 0.5× broadleaf |
| willow | 11 / 15 | 441,252 | 269,459 | 6,024 | 3,526 | 2.1× broadleaf |
| poplar | 20 / 24 | 136,522 | 129,443 | 1,018 | 917 | 0.4× broadleaf |
| cherry | 8 / 11 | 201,931 | 150,992 | 1,933 | 1,241 | 0.7× broadleaf |
| pine | 20 / 30 | 231,426 | 131,142 | 2,137 | 1,177 | 0.7× conifer |
| spruce | 24 / 31 | 626,367 | 300,420 | 5,036 | 2,280 | 1.7× conifer |
| larch | 19 / 28 | 187,686 | 92,002 | 2,272 | 1,065 | 0.8× conifer |
| swamp cypress | 25 / 34 | 684,805 | 389,943 | 5,841 | 3,088 | 1.9× conifer |
| redwood | 63 / 81 | 15,628,527 | 11,046,226 | 65,988 | 43,820 | 21.9× conifer |
| umbrella acacia | 9 / 11 | 211,248 | 127,101 | 1,512 | 910 | 0.7× savanna |
| baobab | 16 / 19 | 2,902,439 | 2,162,665 | 9,223 | 7,186 | 3.2× broadleaf |
| jungle tree | 24 / 31 | 1,434,660 | 1,196,531 | 9,059 | 7,167 | 0.9× jungle |
| jungle giant | 50 / 58 | 7,073,573 | 6,069,410 | 37,031 | 29,799 | 3.5× jungle |
| palm | 16 / 20 | 55,512 | 58,208 | 1,389 | 1,395 | 0.5× broadleaf |
| fir | 20 / 30 | 255,854 | 165,584 | 2,811 | 1,787 | 0.9× conifer |
| beech | 20 / 29 | 640,814 | 477,406 | 5,947 | 3,674 | 2.1× broadleaf |
| column cypress | 16 / 18 | 52,316 | 54,991 | 314 | 334 | 0.1× broadleaf |
| small jungle tree | 9 / 11 | 118,605 | 87,585 | 888 | 601 | 0.1× jungle |
| mangrove | 9 / 14 | 286,055 | 209,509 | 2,292 | 1,530 | 0.8× broadleaf |


### Settings, dead wood and small plants

One of each as drawn (kelp and seagrass: the mean of those in the sea picture). Ground not counted.

| what | Voxels | bricks |
|---|---|---|
| leaning over water (willow) | 349,160 | 4,452 |
| bent by wind (pine) | 102,171 | 930 |
| tree line, stunted (spruce) | 95,938 | 878 |
| tree line, krummholz (spruce) | 103,134 | 759 |
| on a slope (oak) | 1,281,535 | 7,593 |
| at a cliff edge (beech) | 532,497 | 4,296 |
| dead standing trunk (spruce) | 22,127 | 263 |
| broken top (oak) | 559,156 | 3,887 |
| broken limbs (old oak) | 1,423,988 | 9,068 |
| fallen tree (beech) | 52,561 | 676 |
| stump (oak) | 13,810 | 104 |
| hollow redwood, lowest 7 m | 1,442,746 | 3,579 |
| fire-scarred pine, lowest 9 m | 20,987 | 136 |
| vine curtain, 11 m wide | 89,659 | 1,211 |
| vines clinging to a face | 60,054 | 782 |
| vines on a slope | 42,410 | 801 |
| kelp strand, mean of 88 | 2,287 | 69 |
| seagrass tuft, mean of 133 | 170 | 13 |

Kelp and seagrass are cheap in Voxels and dear in bricks: a brick holds 2% to 7% of its Voxels. A dense bed is a brick cost, so beds are sparse and thin out with distance.
