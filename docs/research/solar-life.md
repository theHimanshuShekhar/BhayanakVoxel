# Plants and animals that differ per Planet

Research for #615 (map #602), 2026-12-27.

Tags: **[S]** a source says it, **[C]** calculated here (the sum is shown), **[I]** inferred here. Code facts are read from `main` at `582c654d`. No build or test was run.

## Short answer

The projects read here that get variety and still look natural do not draw life from nothing. They draw it in three layers [I, from the evidence below]:

| Layer | Who makes it | Plants, for us | Animals, for us |
|---|---|---|---|
| **Family** | authored | a grower (body plan), its parts, the Material classes, and the range each number may take | a skeleton and rig, a part library, the ranges |
| **A Planet's kinds** | drawn once per Planet from the seed | a few rows drawn inside the family's ranges, one palette, one or two traits shared by everything on the Planet | the same |
| **One individual** | drawn per plant or animal | what `Tree::new` already does | size, coat, markings |

What makes the result believable [I]:

- The rules come before the randomness. Hello Games' art director: without rules "you just end up with this ugly mess" [S].
- Numbers move together, not one by one (size with trunk, leaf shade with climate and ground).
- No random colours: curated palettes with a set amount of hue variation [S].
- The silhouette says what the thing is [S].
- Placement is clumped, not scattered by noise [S].
- A Planet looks related when one trait or palette is shared by everything on it [S].

**What it means for us**

1. **Today a Planet cannot have its own kinds.** The 18 tree kinds are one compiled `static FORMS: [Form; 18]` ([species.rs](../../crates/planet-gen/src/planet/trees/species.rs)). The seed varies each tree and where it stands, never the kind itself.
2. **Most of a `Form`'s numbers could be drawn per Planet**, inside narrow ranges that we author and test. Family (`plan`) and placement numbers should stay authored (table below).
3. **A seed cannot make a new colour today.** Materials are compiled in (`materials.toml`, 194 of them). A palette per Planet needs a colour table built at run time [I]. This is the one change that decides how different Planets can look.
4. **A new body plan is new code; a new kind in an existing plan is mostly a table row** plus tuning.
5. **Animals** fit the same scheme: a few skeletons, drawn proportions, parts, coats and one Planet-wide trait. They need the entity model from #398 first.

**To decide:** how different life should be. "The same families in a different dress" (colour and numbers) is cheap. "New body plans on each kind of Planet" costs a grower or a rig each. I recommend the first as the floor, plus a few alien-only families added one at a time.

## 1. No Man's Sky

Main source: Grant Duncan, art director, GDC 2015, [How I Learned to Love Procedural Art](https://www.youtube.com/watch?v=vcEA41eBOGs). I read YouTube's automatic subtitles, so quotes may carry transcription errors. It is a talk from before release and describes intent and tools, not the shipped game.

**Authored against drawn** [S]:

- A "blueprint system" (templates) covers everything except terrain: an artist makes a base template, the system scales bones, swaps layered materials, adds accessories by climate, picks skin and markings [13:06].
- Trees use the same system: a shared trunk, picked branches and leaves, materials, bone scaling and poses, from libraries of "hundreds of kinds of bark textures" and moss [14:06].
- Creatures share rigs because the art team was four people [14:06, 5:02]. "A lot of creatures, they have pretty much the same skeleton"; moving and lengthening bones with good IK gives "hundreds of different kinds of creatures just based on one rig" [15:06]. One shark rig also makes dolphins, whales and alien swimmers [16:07].

**Believable or broken** [S]:

- Unrestricted variation was "just a big ugly mess … There's no consistency" [19:09].
- A bad template gives "hundreds of thousands of [word missing in the subtitles] looking creatures" [17:07].
- Learn the rules of Earth creatures first, then "bend those rules" for alien ones [18:08].
- Noise scatter is "never particularly pleasing". Objects place smaller, similar objects near them, to make clumps [21:10–22:11].
- "There's no random colors in the game." Each material type (skin, fur, scales, rock, wood) has custom palettes [22:11].
- Artists painted over generated scenes, then turned what they painted (for example, growth at a tree's foot) into rules [20:09].

**One Planet looking related** [S]:

- A Planet picks its climate and ecosystem first. A swamp gets amphibians with damp skin and hanging swamp trees; the leaves' red is added to creatures as camouflage, or a complementary colour makes one stand out [20:09–21:10].
- Props and creatures carry tags ("glowy", "blobby") so a Planet's population "feels like it belongs" [26:18].

Game Informer quotes the same director: ["it's quite surprising how few different types of skeletons there are"](https://gameinformer.com/b/features/archive/2014/12/24/a-look-at-no-mans-skys-creature-features) [S].

**Cost:** the talk gives no hours per family. It also warns that changing a rule changes every planet [27:18] [S].

## 2. Spore

Hecker et al., [Real-time Motion Retargeting to Highly Varied User-Created Morphologies](https://www.chrishecker.com/images/c/cb/Sporeanim-siggraph08.pdf), SIGGRAPH 2008 (read from the [Wayback copy](https://web.archive.org/web/2025id_/https://www.chrishecker.com/images/c/cb/Sporeanim-siggraph08.pdf); the site was down).

Motion is the spike's subject (#398). For variety and cost [S]:

- Animators author motion by meaning (which parts, which aspect matters), independent of the body; the game fits it to each body, with generated gaits and IK.
- One animation takes hours, but "it takes weeks to build up an intuition about which kinds of motions generalize".
- Over several hundred creatures and about a thousand animations the "current pass rate is ~90%".
- The system has no sense of a body's volume and ignores self-collision, which the authors call a flaw.

So: the freer the body, the more motion breaks [I]. We generate bodies from our own templates, so we can stay far inside what our motion handles [I].

## 3. Elite Dangerous

**I found no account by Frontier of how the plants are made.** What follows is from community wikis, not the developer.

- Life has three levels: genus, species and variant. The [Genetic Sampler page](https://elite-dangerous.fandom.com/wiki/Genetic_Sampler) describes them.
- A variant's colour follows the parent star for some genera ([Cactoida](https://elite-dangerous.fandom.com/wiki/Cactoida), [Frutexa](https://elite-dangerous.fandom.com/wiki/Frutexa)) and surface materials for some [Bacterium](https://elite-dangerous.fandom.com/wiki/Bacterium) species [S, wiki].
- Where a species lives depends on atmosphere and gravity (for example, Cactoida lapis: thin ammonia, at most 0.27 g) [S, wiki].

The useful idea: **colour is a function of the world (star, ground), and shape is the species** [I]. A player can read a Planet from its life.

## 4. Avatar and alien design

- The animals share a plan: six limbs, extra eyes, antennae, and bioluminescence in plants and animals ([Wikipedia, which cites later interviews and articles](https://en.wikipedia.org/wiki/Fictional_universe_of_Avatar)) [S, secondary]. Banshees and direhorses also share breathing openings on the chest ([Tetrapod Zoology](https://scienceblogs.com/tetrapodzoology/2010/01/14/creatures-of-avatar)) [S, secondary].
- Neville Page, creature designer, on Cameron's brief: "superslick and aerodynamic, and be like a race car with racing stripes"; on the first designs: "it isn't organic yet" ([Gizmodo](https://gizmodo.com/pandoras-creatures-were-partly-based-on-cars-5422677)) [S]. The chest openings came to read to Page as air intakes: a strange feature with a visible job.
- Wayne Barlowe on one animal: "it does fit perfectly into the overall aesthetic of the world" (same article) [S].
- The criticism is instructive: commenters on Tetrapod Zoology found limbs with no visible shoulder or hip girdle, pairs moving as one, and organs with no purpose [S, reader comments]. A six-legged body that moves as a four-legged one looks like a costume [I].

**Not found:** a readable primary source on how Pandora's plants were designed (the pages on the scientific adviser, Jodie Holt, refused or returned no text).

For us [I]: two or three **Planet-wide traits** (leg pairs, eye pairs, glow, a hue, a leaf form) do more for "alien but of one world" than many unrelated oddities.

## 5. Academic work

### Plants

- **Stochastic L-systems** ([Prusinkiewicz and Lindenmayer, The Algorithmic Beauty of Plants, ch. 1](http://algorithmicbotany.org/papers/abop/abop-ch1.pdf), §1.7): rules chosen with probabilities give structures that "look like different specimens of the same (albeit fictitious) plant species" [S]. This is the split we want: grammar = family, parameters = a Planet's kind, dice = the individual [I].
- **Space colonization** ([Runions et al. 2007](http://algorithmicbotany.org/papers/colonization.egwnp2007.large.pdf)): form follows a crown envelope and three numbers (attraction points, kill distance, radius of influence), which "correspond to visually relevant tree characteristics" [S].
- **Self-organising trees** ([Pałubicki et al. 2009](http://algorithmicbotany.org/papers/selforg.sig2009.small.pdf)): buds compete for light or space. One dial, apical control, turns a spreading crown into a single-stemmed one, and the trees respond to their surroundings [S]. Their slow cases took 21–82 s per tree on a 2.4 GHz Pentium 4 (225k–700k segments) [S].
- **Weber–Penn and Veloren's trees** are already covered in [voxel-trees-2026-12-16.md](voxel-trees-2026-12-16.md), which keeps space colonization "for later". Nothing here changes that: our growers already take per-kind numbers, and #526 already makes a tree answer its place.

### Animals

- **Evolved bodies** ([Sims 1994](https://www.karlsims.com/papers/siggraph94.pdf)): a body is a graph of parts that can repeat or recurse, evolved with its control. Each run gives different creatures, many of them simple; users can steer by preferring some results [S]. It needs selection by simulation, which we cannot run at load [I].
- **Templates** ([Infinigen, CVPR 2023](https://arxiv.org/abs/2306.09310), appendix G.6): five genome templates (carnivore, herbivore, bird, beetle, fish). A genome is a tree of parts; the tree's shape is mostly fixed per template, with leg count, horns and fins drawn; part-wise interpolation gives in-between creatures. The authors modelled 30 example heads and bodies to tune the random ranges [S]. It is an offline renderer (16M polygons an average scene), so take the structure, not the meshes [S, I].
- **A solo developer's account** ([runevision, 2025](https://blog.runevision.com/2025/01/procedural-creature-progress-2021-2024.html)): 503 low-level numbers, driven by 106 meaningful ones; random values mostly did not meet the author's standard; fitting parameters automatically did not give controls a human could use; the last push was three months on models and three on animation [S].

The lesson for both [I]: **draw a few meaningful numbers, never the raw ones.**

## 6. Licences

Ideas only, under #602's rule. Checked through GitHub's licence API on 2026-12-27:

| Code | Licence |
|---|---|
| [Infinigen](https://github.com/princeton-vl/infinigen) | BSD-3-Clause |
| [ez-tree](https://github.com/dgreenheck/ez-tree) | MIT |
| [threejs-procedural-animals](https://github.com/majidmanzarpour/threejs-procedural-animals) (found by search, not read) | MIT |
| [Veloren](https://github.com/veloren/veloren) | GPL-3.0 |

## 7. Our plants: what a seed could vary

**Varied per tree today** [S, code]: age; size 0.86–1.1; leaf shade from the row's `shades`; yellowing in a dry Climate; trunk lean and straightness; limb placement, reach and heading; clump size; roots. Place also shapes it (#526). **Varied per Planet: nothing** but placement.

**Which `Form` numbers a seed could draw per Planet** [I]:

| Numbers | Verdict | Why |
|---|---|---|
| `shades`, `bark`, `autumn`, `yellows` | **Yes, first** | No change of shape, so little or no cost. Only existing Materials until there is a colour table. |
| `height`, `trunk`, `width`, `share`, `outline` | Yes, in ranges, drawn together | They make the silhouette. Must stay inside `SIDE_REACH` 12.5 m and `UP_REACH` 42 m ([trees.rs](../../crates/planet-gen/src/planet/trees.rs)); the grower clips what goes past, which would look cut off. |
| `limbs`, `angle`, `leader`, `droop`, `gap`, `sag`, `bare`, `strands`, `foot` | Yes, in ranges | Character: upright, weeping, tiered, buttressed. |
| `clump`, `flat`, `fill`, `mass` | With care | They set leaf density: cost, and the gaps in crowns that a test holds. |
| `budget` | Derived, not drawn | A test holds each kind to it ([tests.rs](../../crates/planet-gen/src/planet/trees/tests.rs)). |
| `pack`, `crown_area`, `max_slope`, `reacts` | Keep authored | They set how dense a forest is, so how much the machine must hold. |
| `kind`, `plan` | No | The family. `kind` is part of the Plants' hash. |

Conditions [I]:

- **Determinism (ADR 0003).** A Planet's rows must be a pure function of its seed, using `+ − × ÷ sqrt` only, so trees match on every machine. A new draw means a new generator version.
- **Tests.** Today they check 18 fixed rows. Drawn rows need them run on the corners of every range and on a sample of seeds. A range that passes only in the middle is a broken range.
- **Cost.** A table of a few dozen rows is tiny on both the floor and the ceiling machine. What costs is tree count, detail per tree and the tallest kind's reach, not the number of kinds (#497).

**Colour.** At most 255 Materials fit: a test holds `materials × 4 ≤ 1023` ([scene.rs](../../crates/render/src/scene.rs)) [S]. There are 194 (the figure of about 80 in [plants.md](../plants.md) is out of date), so 255 − 194 = **61 left** [C]. A leaf and a bark Material for each of 18 kinds on each Planet would be 18 × 2 × 4 = 144 to 18 × 2 × 7 = 252 [C]. So per-Planet palettes should not be new Material ids; they should be **the same ids with a colour table per Planet** [I]. Open: what draws the table when two Planets' life is in view (flight, no loading screen).

**Ground cover, vines and kelp** have their own growers ([cover.rs](../../crates/planet-gen/src/planet/trees/cover.rs), [kelp.rs](../../crates/planet-gen/src/planet/trees/kelp.rs)) with numeric ranges; the same scheme applies [I].

## 8. What one new family costs

**No outside source gives a number per family.** Our own record, merged PRs (lines include shared work and tests, so they are rough):

| PR | What | Lines |
|---|---|---|
| #574 | eight species, three ages, level bands, budgets | +1929 −241 |
| #585 | ten new tree kinds | +1493 −369 |
| #580 | bark, moss, roots, buttresses, leaf shading, cut wood | +3426 −110 |

For #585, 1493 ÷ 10 ≈ 150 added lines a kind [C]. Each kind also needed tuning fixes (git history).

| New thing | Work [I] |
|---|---|
| A kind in an existing plan, authored | a row, names, Materials if new, a Biome list entry, budget and gap checks, tuning by eye |
| A kind drawn per Planet | none per kind, after a one-time job: ranges, a draw function, range tests, a colour table |
| A new plant body plan (for example a giant cap, a bulb stalk, a crystal) | a new grower, its levels of detail, its numbers: a ticket or more |
| A new animal family | skeleton, parts, rig, gaits, coats: the most costly by far; cannot be estimated before #398 |

## 9. A first design to test (a proposal)

For the trials after the showcase (#602), all [I]:

1. A **Planet style**, drawn once: a palette (from curated ones, by star and Planet kind), one or two shared traits (for example: flat crowns, hanging strands, glow, blue leaves), and a few style numbers (tall or squat, dense or open).
2. Each **family row** drawn from the family's ranges **through** the style, so all kinds lean the same way.
3. The Planet lists a **few** kinds (the map leaves the number open), not all of them.
4. Glow uses Materials' emissive value, which exists already [S, `gpu_materials.rs`].
5. **Trial:** draw 20 Planets from seeds and look at a sheet of them, as Hello Games did with a GIF per planet [S, 24:15]. Reject ranges that make ugly ones. This answers "does it look good" more cheaply than any paper.
6. **Animals** later: two or three skeletons (four legs, six legs, swimmer), drawn proportions and parts, the same palette and traits as the plants.

## Not found

- A Frontier account of Elite Dangerous's flora.
- A primary account of Pandora's plant design.
- Hours per family from any studio.
- A published measure of what makes generated life "believable"; everything here is practitioners' judgement.
- Spore's creature-texturing paper (not retrieved, so not used).
