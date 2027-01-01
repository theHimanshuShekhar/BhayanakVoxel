# Plants: the plan

How every large Plant looks, grows and stands in the world. It joins the decisions of the realistic-trees map ([#495](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/495), tickets #496 to #506), made on 2026-12-23 to 2026-12-25. All of it is built before the visual showcase.

- The numbers per kind (sizes, angles, clump radii, wind, autumn, bricks) are in [`docs/plants/kinds.md`](plants/kinds.md).
- What is built today is in [`docs/terrain.md`](terrain.md) (Plants) and in `planet/trees.rs`. Ground cover (#273) stays as it is there.
- Where this file and an older text differ, this file wins. #274 is replaced by the build tickets below.

**The aim.** Real growth, our own look: a kind is known at 5 m by its bark and leaves, at 50 m by its outline and at 500 m by its colour and place in the skyline. No two trees are the same.

## 1. The kinds

21 kinds, as data: a row per kind in a table, not code per kind.

- **Broadleaf:** oak, beech, maple, birch, willow, poplar, cherry.
- **Conifers:** pine, spruce, fir, larch, swamp cypress, column cypress, redwood.
- **Warm lands:** umbrella acacia, baobab, jungle tree, small jungle tree, jungle giant, palm, mangrove.

The cactus stays as it is. `Kind::Log` and the flat stump go away (section 5).

If time runs short, these stand-ins are allowed, and the ticket says so: spruce for fir, oak for beech, pine for column cypress, jungle tree for small jungle tree. A mangrove coast then stays a Sandy beach.

## 2. Where each kind grows

| Biome | leads | mixed in | rare or special |
|---|---|---|---|
| Temperate forest | oak, beech, maple | birch, pine; fir on the cool side; spires of spruce and fir, a few in a hundred | redwood groves |
| Lush valley | oak, maple | beech, birch; willow by water | cherry groves |
| Meadow | lone oaks, birch copses | poplar and willow by water | cherry; column cypress on the warm dry side |
| Boreal valley | spruce | fir, larch, birch | pine |
| Alpine highlands | spruce, fir | larch | pine |
| Rocky mountains | pine | fir, larch, spruce | |
| Tundra valley, Snowy plains | small spruce, larch | birch | |
| Cold steppe | poplar and willow by water | birch | lone pine |
| Wetlands | swamp cypress | willow | palm |
| Jungle, Jungle mountains | jungle tree | small jungle tree, palm | lone jungle giants |
| Savanna | umbrella acacia | palm, willow and acacia by water | lone baobabs |
| Arid peaks | column cypress | willow, oak and poplar by water | pine |
| Sandstone valley, Desert dunes | palm by water | willow, oak and acacia by water | cactus, as today |
| Sandy beach | palm where warm | pine where cool | |
| Rocky cliff coast | pine | spruce | redwood where wet, column cypress where warm |
| Mangrove coast (new) | mangrove | palm on the dry side | |
| Glacial peaks, Frozen coast | none | | |

- **Rivers of the dry Biomes stay green ribbons.** Willow, oak and acacia are mixed in by the water with the palms and poplars, so the band within 40 m of it has trees at a forest's density. Away from water these Biomes are as they were.
- **Counts stay as today.** The crown cover per Biome doesn't change; only the kinds do.
- **Boreal valleys are denser** (2026-12-28). With the whole tree train their canopy cover was 0.47, under the 0.50 floor, so spruce is 0.65 in their row (0.389 before): about 9% more trees, as many as the row can hold (every candidate spot takes one), and spruce 84% of them (76% before). Fir, larch, birch and pine are each about a third rarer there. Cover is 0.51.
- **Patches.** Each patch of 50 to 150 m has one lead kind, with the others mixed in.
- **The mix follows the Climate** inside a Biome, so a cool Temperate forest has more fir and pine than a warm one. No hard line between Biomes.
- **Old-forest patches:** 1 patch in 20, 100 to 300 m across, where very old trees and dead wood are common.
- **Column cypress** stands alone, in pairs or in rows.
- **Cherry and palm** are small groves until #304 brings the Cherry valley and the Desert oasis.
- **Mangrove coast** is a new Biome on warm, wet, gentle shores. It is built after seagrass. Its mud is bare only near the water; behind it low grass, shrubs, bushes, ferns and flowers grow among the palms (`terrain.md`).

### Redwood groves

3 to 6 groves in a world, picked once with the world map. Candidates are cells of about 1 km in a Temperate forest or a wet Rocky cliff coast, within 3 km of the sea and below 500 m. They are ranked by hash, and the best 3 to 6 are taken. A world with fewer candidates has fewer groves. A grove has a radius of 80 to 200 m.

## 3. How a tree grows

- **One grower per body plan**, with a table row per kind. About three new growers: fronds, a hanging strand and a water strand.
- **Crowns are porous, and not all alike.** Beech has the densest, closed and layered; oak and maple are fuller than birch, which stays the airiest.
- **A Temperate forest's leaf share is 6.5%** of the space from 1 to 25 m above the ground: the mean of 96 squares of 16 m (the squares spread 2 points round it). The test holds it between 5.85 and 7.15%.
- **A tree is in one piece.** Its trunk has no gaps and every leaf clump hangs on a branch, at every Voxel size.
- **Three ages:** young, grown and very old. 1 tree in 10 is very old, more in old-forest patches.
- **A middle storey** (#435): in a forest, young trees of 2 to 5 m in its gaps and at its edges, and bushes by the trunks. The young trees are the young age of the kinds, at that size. What is built is in [`terrain.md`](terrain.md).
- **Colour in autumn and movement in wind** are fields of the kind that shading reads (#152 does the moving). They never change Voxels.
- **Every kind has level bands and a shape budget**, as `plant_level_cost` measures today. A kind that has no budget fails a test.
- **A tree reads its neighbours' sites, never their shapes.** That keeps a brick's answer the same at any level and in any order (ADR 0003).
- **Side reach.** A very old open oak is 13 m to the side and `SIDE_REACH` is 12.5 m. The ticket raises the reach to 14 to 14.5 m if the cost allows, or caps the crown.

### Its place shapes it

The seed picks the tree; the ground and the neighbours then shape it. The shape is worked out once from the generated world, so an Edit nearby doesn't change it. Each kind has a strength per reaction.

| what | what the tree does |
|---|---|
| crowding, 0 to 1 | open ground: low wide crown, 20 to 30% lower. Forest: bare for half its height, crown half as wide. Canopy cover stays as today |
| the edge of a forest | crowding counts per side, so the open side has leaves to the ground |
| fresh water within a few metres | leans over it: willow most, pine hardly at all |
| the dry or cold end of its range | 60 to 80% of its height |
| wind (`weather::band_wind`, plus exposure from height) | on exposed coasts and ridges the tree is swept, one direction per place: trunk and top bend downwind, the windward side is shorter and thinner, the lee side longer |
| a slope | the butt leaves the ground sideways and turns upright over 1 to 2 m |
| the tree line | shorter and more twisted over 100 to 200 m of height, then a crawling mat; set by temperature |
| rock beside it | grows on its free side; at a cliff edge it leans out |

"Rock beside it" needs probes of the density. Measure them early. If they cost too much, bring the choice back as a question.

## 4. Bark, roots, leaves and wood

- **Bark by kind.** Birch, smooth and white with dashes; beech, smooth and pale; oak, ridged and a warmer brown; pine, spruce and redwood, plated, each in its own way; cherry, peeling; palm, ringed, with old frond stubs on the oasis ones; jungle tree, smooth and pale, some with vines and moss.
- **Moss** in wet and shady places, thicker in old temperate forest.
- **Roots** flare with age and widen on open ground, and run over rock. Jungle trees have buttresses by size, and redwoods and jungle giants stand on thin blade roots; the mangrove has stilts; the swamp cypress has a wide foot and knees.
- **Leaves:** lighter on top in the kind's own hue (a larch's top is gold), deep inside the crown. The oak, the maple and the beech are a little apart in green, so a patch of one shows from far.
- **Cut wood** has 5 common tones (pale, wood, red, dark, grey) and 6 for builders (white, amber, rose, ebony, olive, silver).
- **Dead wood** is .213 .196 .171.

At most 255 Materials fit, because a test keeps four entries per Material within 1,023. Today there are about 80; this adds about 39.

The bark's relief must be measured for memory and tracing cost, and the coarse levels must show its mean colour, so a trunk doesn't change colour with distance.

**How it is built** (`planet/trees/bark.rs`, #525):

- A part of a trunk has one **mean** bark Material, the average colour of its pattern (a test keeps the two equal). Levels 0 and 1 paint the pattern over it; level 2 and above show the mean. A trunk shows its pattern from 1.2 Voxels in radius and other wood from 3; the dark foot of a birch has its own mean.
- Relief (ridges, plates, frond stubs) is on level 0 only, on standing trunk wood at least 4 Voxels thick in radius. It stands out at most 1.9 Voxels and is full depth from a radius of 7; on thinner trunks it is shallower, so they do not read as twisted rope. Cut wood shows where a level-0 trunk is cut more than 3 Voxels deep.
- Moss is a skirt round the foot in wet or shaded places (in patches on the roots), or cushions up one side of old temperate trees. Trunk moss is its own Material (not ground moss).
- Roots: young trees flare evenly, old ones spread wider, and one open-grown tree in four has snaking roots. Roots that run over rock are not built yet (the tree does not know where the boulders are).
- Jungle trees have buttresses sized by height. New kinds call `Builder::buttresses` and `Builder::shade_crown`.

## 5. Age and death

- **Dead wood is 1 forest tree in 20:** standing dead, fallen or a broken stump, in equal shares. It is twice that in old forest and Wetlands, and rare at the tree line, in dry lands and on beaches. In the Jungle fewer stand and more lie, and mossier.
- **Very old trees only:** broken tops, lost limbs and hollows.
- **Hollow rooms** need a trunk over 2.5 m across, with walls of at least 2 Voxels. The generator can list them, so gameplay can use them later.
- **Fire scars** only in the Savanna and in pine stands.
- **Storm gaps** are small, with the trunks lying along the wind.
- **Fallen giants** lie in pieces of up to about 30 m.
- **A flat stump means a player was there.** The generator makes only broken ones. Felling comes later (#275, #172).
- **Nothing dead in a great foot:** no dead tree stands or lies within 9 m of a redwood's trunk, 6.5 m of a jungle giant's or 4 m of a mangrove's (`in_a_foot`, `trees/dead.rs`); a tree there lives. Giants and mangroves do not die and are not harmed by age. A giant's dead are its fallen pieces.
- **A dead trunk is weathered, not smooth:** grey wood with furrows and cracks along it, patches of the kind's own bark left on it, and moss along the top of one that lies in a damp place. It tapers, and its broken ends are splintered.
- **A hollow's opening is ragged,** narrower at the top, with a worn lip.

## 6. Giants

Redwoods and jungle giants are up to about 82 m high and 27 m to the side. A reach that big for every tree would cost 2 to 7 times the cubes, so giants have their own `Layer`: 25.6 m cubes with their own reach (about 90 m up, 28 m to the side) and their own cache. The research measured 3 to 20% more cubes for it.

Their far levels and Far trees are built **before** they are planted, since a redwood is seen from kilometres away.

**How it is built** (`planet/trees/giants.rs`, #528; `docs/terrain.md` has the rest):

- A redwood keeps a budget of 1,100 shapes and a jungle giant 800. Their shapes are in levels 0 to 6, as every tree's are. At levels 7 and 8 the canopy draws them (#793, approved to build on 2027-01-01, final approval on a clip). There is no level 9.
- A grove's redwoods are 62 to 76 m high by the table (a very old one is shorter and fuller), and jungle giants 50 to 58 m. A trunk is at most 9 m through, so that its roots stay within the reach down.
- A jungle giant's crown is about 50 m wide on thick limbs, so it stands over the canopy.
- A fallen giant has no leaves, tapers, has ridged bark and ends in snapped, splintered wood; its wood is drawn only while it is wide enough for the level: every piece is there up to voxels of 3.2 m, and only the thickest beyond.

## 7. Vines, cliffs and hanging Plants

In this order:

1. **On trees:** vines in the Jungle and Jungle mountains, thinly in the Wetlands, 2 to 8 m and at most 15 m. Beards in the Wetlands to 3 m, and short pale ones in cool wet forests. Woody ropes, within one tree. All are one curtain shape that belongs to its host tree.
    - **As built (#529):** one shape, cords of walk-through leaf capsules that hang from a tree's own leaf clusters and boughs (`trees/curtains.rs`). A vine or a beard is a thin core with clumps of leaves of 20 cm that reach out unevenly, up to 20 cm (vine) or 18 cm (beard) from it; a rope is smooth. Vines on the jungle trees whose bark has a painted vine (one in three), none of them nearer the trunk than 1 m from the axis to hang from; a few vines and up to three ropes on one more jungle tree in three; short vines on two small jungle trees in three. Wetlands: beards on two swamp cypresses in three, thin vines on one in six. A cypress has about 19 beards of 0.8 to 2.6 m, one in ten of 2.6 to 3 m, leaning to the lowest limbs of its crown, on clusters 0.9 m or more apart so that the trees behind show between them. Each is one or two narrow ragged strands, 0.3 m or more apart, that reach 15 cm, their clumps mostly short with a long tuft here and there, on a core 10 cm across at level 0; one in four is fuller, always of two strands, which reach 18 cm (a young cypress has them down to head height; you walk through them). Temperate forest and Alpine highlands: short pale beards on one conifer or broadleaf of 8 m or more in four. They are cords to level 1; vines are one column of 35 cm radius a curtain at levels 2 and 3, and beards and ropes end at level 1; beyond that there are none. The low end keeps 35% of the curtains (`Planet::with_curtain_density`), each chosen by its own draw, so what it keeps is what every other machine has. Materials: "beard moss" (215), "liana" (216), "vine leaves" (217).
2. **On cliffs:** a clinging skin on steep faces, then curtains from the lips of Formations, reaching about 15 m down. The Jungle mountains get leaning cliffs with this ticket.
    - **As built (#530, `vines.rs`, `formation/cliff/curtains.rs`, `planet/cliff_vines.rs`):** a Biome row's `vines` (0 to 1) says how much: Jungle mountains 1.0, Jungle 0.8, Wetlands 0.3, every other row none. **The skin** ("cliff vine", 247, solid) is the outer 15 to 75 cm of steep ground, where the map's slope times the steepening of its steps is at least 0.6, and the outer 20 cm of a leaning cliff's face below its top soil, in patches with gaps that are stretched down the face, more under a lip. A vined leaning cliff is bedrock under its top soil, with the Biome's moss on its ledges, not soil and clay. **Curtains** are cords of walk-through "cliff vine leaves" (248) on a "liana" stem, 1 to 15 m, in bunches with gaps, from the lip's outer edge and from the crest; each stops at the first rock of its cliff. They are cords to level 1, one column of 35 cm radius a bunch at levels 2 and 3, and none beyond. They are laid out with their cliff, not in the Plants' cube cache. Not built: curtains on relief cliffs that are no Formation, and at cave mouths (#298).
3. **At cave mouths:** after #298.

## 8. Plants in water

- **Seagrass** first: warm sand, 1 to 5 m deep. Measure its memory. **Kelp** next: cool rocky coasts, 3 to 8 m deep, with its tops on the surface.
- Beds are sparse and thin out with distance.
- **Seagrass as built (#531):** strands of 4 to 12 Voxels, in beds, on sand in water of 18 °C or more, 1 to 5 m deep. They are Voxels to level 2. To level 6 the sand and subsoil under a bed take the green "seagrass bed" Material (209); beyond that the bed is bare.
- **Kelp as built (#532):** clumps of two olive-brown strands from the bed to the surface, with blades 8 to 14 Voxels long and three wide, trailing with the current at the top, on rock, gravel and stone in water of 2 to 16 °C, 3 to 8 m deep, in patchy beds. They are Voxels to level 2, fewer at levels 1 and 2 on a machine with less video memory. Under the beds' thickest parts the water is the brown-gold "kelp water" Material (212) at the surface and below it, to level 6. A sea Plant at the water's surface (a kelp blade, a seagrass tip, the kelp water) is seen through no water, so it shows its own colour with none of the body's shallows in it (`water_see_through`). Under the surface it is seen through the body's deep colour, not the shallows', so it reads dark.
- Both stop being shapes after level 2. Then they are colour: a green tint, and a brown-gold "kelp water" Material.
- **Estimates to check:** kelp at worst about 175 MB on the 4090 and 75 MB on the low end; seagrass at most 70 MB; vines 15 to 100 MB. The caps come from `machine::profile()`.
- #301 (reefs) places them again.

**A Voxel of a sea Plant is under water.** That is new, and the first sea ticket builds it:

- a waterlogged flag in `materials.toml`;
- the uniform-water shortcuts in `planet.rs`, and `clear_water` in `water.rs`, must know such a brick isn't plain water;
- the burial rule in `brick-store/lod.rs` and `render/scene/select.rs` asks two questions, not one: can you see through this neighbour, and is it only water;
- `sim/ground.rs` reads it as water, so you swim through it;
- Dig leaves the water, and a cut sea Plant leaves water behind (`sim/brush.rs`);
- the foam in `water.wgsl` skips it.

**Open:** what fills a hole dug under water. It is air today, and stays so until Fluids (M4).

## 9. Weak and strong machines

**Every machine has the same trees**, in the same places, because you can walk into them and climb them. Small Plants that you walk through may differ, so they are left out of the fingerprints of [ADR 0003](adr/0003-client-generated-terrain-edit-ops.md).

A weak machine gives up, in this order, each step only if the one before was not enough:

1. simpler far trees;
2. fine leaves closer to the camera only;
3. fewer small walk-through Plants;
4. thinner far forests;
5. single trees visible less far.

A strong machine draws fine detail farther out and has every small Plant. It gets no extra trees.

**As built (#534).** `planet-gen`'s `planet::levers` has one function from the machine's profile to every value. The machine's strength runs from 0 (4 threads, 4 GiB of video memory or 5 GiB of free memory) to 1 (12 threads, 6 GiB and 11 GiB), the weakest of the three; each lever has one fifth of that range, the first at the top, so a later one moves only when those before are at their floor.

| lever | floor | full |
|---|---|---|
| 1 crowns as one mass a limb from mip level | 5 | 6 |
| 2 holes in leaves in Voxels up to | 10 cm | 20 cm |
| 3 share of walk-through cover, grass, curtains (kelp's far strands) | 0.35 (0.43) | 1 |
| 4 share of trees at level 4 and up (half way at 3) | 0.7 | 1 |
| 5 last level with tree shapes | 2 | 8 |

Bushes and shrubs are on every machine: their twigs are solid. A walk-through Plant never takes a Voxel from a tree's or a bush's wood or leaves. `Brick::fingerprint` leaves the walk-through Plants out. A machine with 16 threads and 16 GiB of video memory draws its bands 1.25 times farther (LOD bias 0.8). Where the video memory is not known it does not. Since #646 it is read from a discrete card (integrated and software GPUs stay not known), so a card under 6 GiB is thinned, a 4 GiB one to the floor. A video memory that is not known holds nothing back: the threads and the free memory set the strength.

The limits stay: a scene of 512 MiB on the low end and 4 GiB on the high end; playable in about 15 s and 5 s.

## 10. Build order

A ticket that changes what is generated takes the next `GENERATOR_VERSION` when it merges.

| # | ticket | after |
|---|---|---|
| 1 | [Trees 1: kind table, growers for the eight common kinds, ages and crowding](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/522) (#522) | - |
| 2 | [Trees 2: where each kind grows (Biome table, patches, Climate mix, old forest)](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/523) (#523) | #522 |
| 3 | [Trees 3: willow, poplar, cherry, cypresses, acacia, baobab, jungle trees and palm](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/524) (#524) | #522 |
| 4 | [Trees 4: bark, roots, leaves and wood Materials](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/525) (#525) | #522 |
| 5 | [Trees 5: a tree answers its place (crowding, water, wind, slope, tree line, rock)](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/526) (#526) | #523 |
| 6 | [Trees 6: very old trees, dead wood, hollows and traces of storm and fire](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/527) (#527) | #525, #526 |
| 7 | [Trees 7: giants (redwood groves and jungle giants) with their own layer and far levels](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/528) (#528) | #522, #525 |
| 8 | [Trees 8: vines, beards and woody ropes on trees](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/529) (#529) | #524 |
| 9 | [Trees 9: vines on cliffs, and leaning cliffs in the Jungle mountains](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/530) (#530) | #529 |
| 10 | [Sea Plants 1: water with a Plant in it, and seagrass](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/531) (#531) | #522 |
| 11 | [Sea Plants 2: kelp](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/532) (#532) | #531 |
| 12 | [Mangrove coast: a new Biome with mangroves](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/533) (#533) | #524, #531 |
| 13 | [Trees on weak and strong machines: levers, fingerprints and far trees](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/534) (#534) | #523, #524 |

- #435 (young trees) follows #522 and #523. #434 (grass) can go at any time. #436 (ground tint) and #437 (leaf litter) come after the showcase.
- The terrain wave (#418 to #420) and these tickets change the generator separately. Whichever merges second takes the next version.
- What #274 held and this plan doesn't: curtains at cave mouths are with #298, sea Plants on reefs with #301, trees on sky islands (they use their Biome's kinds) with #303, and the Plants of the wave-2 Biomes, the Cherry valley and the Desert oasis with #304.
