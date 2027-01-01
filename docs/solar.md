# Solar system spec: many Planets, their life, and the flight between them

This spec is for M8. It gathers what was decided in the talks of the Solar system map ([#602](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/602)) between 2026-12-27 and 2026-12-30. It changes only by PR.

- **How firm it is:** the decisions are made. The numbers are starting points, and the trials below may change them. Nothing here is built. The trials are filed, and the build has one outline ticket ([#694](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/694)), which is split up after them.
- **When:** the build has two parts (2027-01-01). The first places come before gameplay: the sky and orbits, the Moon, and two or three other Planets with their land and skies, reached with a simple travel command. Rockets, crews and the other kinds come right after multiplayer (M2) and before moving Pieces (M6). See "Order of the work" in [`spec.md`](spec.md).
- **Vocabulary:** [`CONTEXT.md`](../CONTEXT.md). Solar system, Planet, Moon, Save, World clock, Rocket, Weather, Exposure, Pack and Home are defined there.
- **Architecture decisions:** ADR 0003 (clients generate terrain, bit for bit), ADR 0010 (Saves), ADR 0015 (radii) and ADR 0017 (real light and a Grade). "ADRs to write or amend" below lists what M8 changes in them.
- **Detail behind each part:** the ticket named in its heading. Research: [`solar-planet-kinds`](research/solar-planet-kinds.md), [`solar-life`](research/solar-life.md), [`solar-space-rendering`](research/solar-space-rendering.md), [`solar-flight`](research/solar-flight.md) and [`solar-one-planet-audit`](research/solar-one-planet-audit.md) (#614 to #618).
- **Not here:** how animals move and think, how Rockets are built and fuelled, the server for 100 or more players, and the goal chain. Those are the design spike's ([#398](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/398)).

## The first version

M8 builds a first version. The rest arrives with Survival (M7), which follows it.

| | First version (M8) | With Survival (M7) |
|---|---|---|
| **Rockets** | Ready-made, picked in Creative | Built from parts |
| **Fuel and damage** | Free fuel, no damage | Fuel, crash damage, being lost in space |
| **Flying** | Take-off, free flight, autopilot, landing | The same |
| **Planets** | Land, Plants, skies and Weather for the first eight kinds | Animals; Exposure, suits, bases |

Which of the rarer things (rings from inside, gas giants, the belt, comets, twin suns, the black hole) are in the first version is settled when the build tickets are written, after the trials.

## What a Save holds ([#603](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/603))

A Solar system is believable, with about one surprise in each. The seed decides everything, and the same seed with the same options gives the same system.

| Body | How many |
|---|---|
| Sun | One, orange to yellow to white. Two suns in about 1 Save in 20 |
| Planets a player can land on | 4 to 7, no two alike. All but 1 or 2 are living, each with its own life |
| Moons | 2 to 6, on top of the Planets. The home Planet has one |
| Ringed Planet | At least one that a player can land on, never the home Planet |
| Gas giants | 1 or 2, with 1 to 3 Moons each, and rings on about half |
| Belt, comets | One belt, 1 to 3 comets, and shooting stars |
| Black hole | In about 4 Saves of 5, beyond the last Planet. It never replaces the sun, and nothing required depends on it |

- **Every seed promises** a mild home Planet with a Moon, another living Planet, and a harsh one.
- **The create page's advanced options:** the number of Planets, one or two suns, a black hole or not, and the home Planet's size (25 km and up).

## Kinds of Planet ([#604](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/604))

There are 18 kinds. They are dealt like cards: none twice in a Save, all equally likely, each at a distance from the sun that fits it.

- **The first eight:**
  - Temperate, the home Planet only.
  - Desert, with 0 to 15% sea.
  - Ocean, 90% sea or more.
  - Ice, with a sea of 30 to 70%, frozen.
  - Jungle, with 40 to 70% sea.
  - Twilight, where the sun never moves in the sky.
  - Barren rock and Barren ice, both dead.
- **Later, in waves:** Volcanic, Fungal, Crystal, Toxic, Canyon, Storm, Hollow, Floating islands, Ruin world and Metal.
- **Gravity:** 0.8 to 1.2 of the home Planet's on living Planets, 0.3 to 0.5 on dead ones and Moons.
- **Day and tilt:** a day of 20 to 60 minutes, and a tilt of 0 to 35°. A Moon always shows its Planet the same face.
- **Air:** a player breathes freely on every living Planet except Toxic.
- **An exception:** about 1 Planet in 3 has one named place that breaks its own rules.
- **New kinds in an update:** a Planet nobody has landed on may turn into a newly added kind. The home Planet and any landed one never do.

## The home Planet ([#606](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/606))

Every player starts on the home Planet. It is always Temperate and balanced, with about 50 to 60% sea. There is no harder start.

- **Firm rules for the Spawn:** mild country, with trees within about 200 m, and bare stone and fresh water within about 1 km. A good view is a wish and not a rule.
- **A Save begins** just after sunrise. Its first night is clear, with the Moon and one other Planet in the sky.
- **Dying on another Planet:** the player comes back at the first of these that exists: their Home on that Planet, their crew's landed Rocket, their Home elsewhere, the Spawn.

## Sizes ([#605](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/605))

| Body | Radius |
|---|---|
| Home Planet | 100 km, or 25 to 200 km when set |
| Other Planets | 25 to 200 km. Each Save has at least one of 150 km or more and one of 40 km or less |
| Moons | 25 to 60 km, at most half their Planet. The home Planet's is 50 km |
| Gas giants | 600 to 1,000 km, with no ground |
| Rocks and comets | 100 m to 5 km, lumpy, from their own generator |

- Nothing is made between 5 and 25 km.
- A Planet under 50 km has no Moon, except the home Planet.
- The World map is 2048² a face up to 50 km and 4096² above it.

## Orbits, days and flight times ([#612](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/612))

- **Every Planet turns, so sunrise depends on where a player stands.** This replaces the one shared time of day of 2026-12-04 (#329). The home day is 30 minutes and its Year 16 days.
- **One World clock** for the whole Save, in absolute seconds. Every orbit and rotation is worked out from it, so every client agrees. It runs fast only when everyone sleeps.
- **The system is shrunk**, so that flights stay short. A Rocket speeds up for half the way and brakes for the other half, at 260 m/s².

| Flight from the home Planet | Time | Example distance |
|---|---|---|
| Its Moon | 3 min | ~1,700 km |
| The next Planet | 8 min, up to ~20 | home at 45,000 km from the sun, the next at 60,000 km |
| The belt | 12 min | 80,000 km from the sun |
| Far Planets | 16 to 28 min | 105,000 to 135,000 km from the sun |
| The black hole | 28 to 35 min | ~230,000 km from the sun |

- **In the sky:** the sun and the Moon are both 3.4° wide. The Moon goes from full to full in 8 days. There are 1 or 2 eclipses a Year, and a comet about every 10 to 20 hours of play, for 4 to 6 nights. A gas giant is 20 to 30° wide from its nearest Moon.

## Positions, and going from one Planet to the next ([#613](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/613))

- **A frame for each body.** A Planet's Voxels keep whole-number coordinates in the Planet's own frame, where the ground stands still. Moving things use `f64` in the same frame.
- **One frame for the space between,** in `f64`. A position is always a frame and a position in it.
- **The server decides the change-over** from one frame to the next, in one step. The way in and the way out are at different heights, so nothing flips back and forth.
- **What a far body is:** the real Planet in coarse Voxels (its Guard), and a picture of it beyond about 6,700 km. The destination's Guard is made whole when the course is set.
- **Floor and ceiling:** the low-end machine draws a picture of every body. A strong one holds level 13 for all of them.
- **In flight** a player can walk about inside, with the floor as down. They can also step outside and drift: about 10 minutes of air, and what is lost there is lost, with no Grave.
- **Free flight and an autopilot.** The speed limit falls with height, so the detail keeps up.
- **An empty Rocket** brakes and waits where it is. There is no docking and there are no floating stations.
- **The edge** is at about 300,000 km, where a Rocket is turned back.
- **Big builds** can be seen from space. A weak host runs less of the Planet round each player.

The full design is the draft of ADR 0018, on #613. It becomes an ADR once the flight trial has passed.

## How flying feels ([#635](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/635))

- **Two kinds of Rocket.** The **tower** comes first: it lifts straight up, lands on its tail and carries cargo. The **ship** comes later: it hovers and glides ("ship" is a working name).
- **Easy steering,** with real drift as a switch.
- **Take-off** is slow and heavy: about 5 seconds of roar, then about a minute to a black sky. The blast burns Plants within 10 m and never harms builds. There is a landing pad to build.
- **Aboard:** a seat, windows, and a key for the view from outside. A map of the system sets the course.
- **Landing** is by the autopilot or by hand, with a ring on the ground to aim for.
- **On the same Planet** a Rocket can hop from place to place, at a price in fuel.
- **About one small event a flight,** which a Save can turn off. A player in trouble can send a distress call.
- **Calm music of our own,** and muffled sound in space.

## Life ([#607](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/607))

- **Three layers:** families of Plants and animals we make by hand, the kinds of each Planet drawn from them by the seed, then individuals.
- **Each Planet** has one colour set and one or two traits its life shares. About 1 in 3 is bold. The colour table of a Planet is chosen while the game runs, not fixed in the code.
- **The home Planet** keeps the showcase's Plants.
- **Other living Planets** have 6 to 12 large kinds of Plant and 1 to 3 alien families: bulb stalks on Desert, floaters on Ocean, sun plates on Ice, ribbon spirals on Jungle, sails on Twilight, and glow pods anywhere.
- **A Plant moved to another Planet** grows only where the climate suits it, or in a greenhouse.
- **Animals** have four body plans: four legs, six legs (never on the home Planet), swimmers and flyers. They come with Survival.
- **Dead Planets** have no life. About 1 Moon in 6 has small life. The home Planet's Moon is bare.

## Skies and Weather ([#636](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/636))

- **Skies are picked by hand,** each with its own dawn and dusk, and 1 in 3 is bold. There are northern lights.
- **No air:** a black, starry sky by day and muffled sound. **Living Moons** have thin, dark blue air and need a suit.
- **Weather by kind:**

| Kind | Weather |
|---|---|
| Desert | Dust storms |
| Ocean | Hurricanes and squalls |
| Ice | Blowing snow and whiteouts |
| Jungle | Rain every afternoon |
| Twilight | Steady wind and a ring of cloud |
| Barren | None, or geysers |

- **Storms are dangerous away from the home Planet only,** about every 2 hours for 5 to 10 minutes. They are seen coming, and a weather station forecasts about a day ahead.
- **Weather never changes a Voxel.** A storm pushes a Rocket about and never destroys it.

This widens [`clouds.md`](clouds.md), whose Weather is look and feel only. That stays true on the home Planet.

## Harsh Planets and bases ([#637](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/637))

This is Survival's, and none of it applies in Creative.

- **One Exposure bar.** Air never runs out on land. A player lasts 5 minutes bare, 20 in a basic suit, and without limit once the suit has the right part. Storms are harmless then.
- **One suit, with parts.**
- **An air machine** fills a closed room and forgives small gaps. Inside, a player can eat, sleep, heal and grow food.
- **A base needs power.** While nobody is there it sleeps safely.
- **A greenhouse** is any room of glass or lamps with a climate machine in it.
- **A light pull** makes jumps 2 to 3 times as high, and lets a Pack hold about twice the litres.
- **The home Planet stays worth it:** it has one Material of its own and the best food Plants.

## Twin suns ([#608](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/608))

- **A close pair,** at most about 12° apart, circling each other in 1.6 days on a tilted path.
- **In 3 of 4** the second is a small red, orange, white or blue-white sun. In 1 of 4 the two are alike.
- **A third more light.** The home Planet is gently warmer, the Planets are about 15% farther out, and flights take about 7% longer.
- **Two crisp shadows on every machine.** Clouds cast both on the strong ones.

## Rings and gas giants ([#609](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/609))

- **Rings** are on 1 or 2 Planets and about half the gas giants. A player can fly in and mine them. The rocks come back, and nothing is saved.
- **From the ground** the rings are a striped shadow by day and a bright arch by night.
- **Gas giants** come in four families. A Rocket can dive to a limit, gather gas for the best fuel, and late in the game build floating platforms.
- **Their Moons:** one in each Save is special. Nights on the side facing the giant are bright, and at noon the giant covers the sun for 2 to 5 minutes.

## Rocks, comets and meteors ([#610](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/610))

- **Meteor showers:** 1 or 2 a Year.
- **A meteor lands** near a player about every 5 hours of play and leaves a crater of 5 to 15 m, up to 40 m. It never lands near a build, a Claim or a player, nor on a paused Planet.
- **Belt rocks** come in groups, with large ores and 1 or 2 Materials found only there. What is dug stays dug.
- **Players float** on rocks and comets. A station gives a room a floor.
- **Comets** of 1 to 5 km can be visited while they pass. They melt clean, builds included.

## The black hole and other rare sights ([#611](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/611))

- **From home** it is a small, faint, tilted ring in the night sky, which flares once or twice a Year.
- **Up close** its glowing disc is about 13,000 km across, with a dark middle of about 3,000 km. Scorched rocks there hold one rare Material, which nothing requires.
- **The heat keeps visits short.** Too close, and the Rocket and its cargo are gone for good and the player wakes at home.
- **Time runs the same everywhere.**
- **Every Save's sky** has a nebula, a pulsar and another galaxy, and a supernova about every 40 hours of play.

## Names ([#638](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/638))

- **Planets and stars** have invented words that suit their kind. A Moon is its Planet's name and a number.
- **The home Planet is always Terra,** with the Moon and the Sun. Nobody has checked "Terra" for trademarks; that is done before a public release.
- **Life has plain names.**
- **The first player to land** on a body may name it once. An admin can change it.
- **Places:** the 20 to 40 largest on each Planet are named.
- **A Field guide** for each player collects what they have found. It is for fun only.

## Trials

The trials that the first places need run after the home Planet is optimised. The others, such as how flying feels, wait until multiplayer is done (2027-01-01). They are tickets [#683](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/683) to [#692](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/692).

1. **The flight** (#613), in five parts:
   - fly between two Planets with two players aboard and a second client watching;
   - how the hand-over from picture to Guard looks between 500 and 20,000 km;
   - a descent from 420 km to 100 m under the speed limit, with the detail keeping up;
   - three places at once on one server;
   - the scene memory of a full system, within 4 GiB on the 4090 and 512 MiB at the low end.
2. **How flying feels:** take-off, steering and landing.
3. **A sheet of about 20 drawn Planets,** to see whether they really differ.
4. **The alien families** of Plants.
5. **Skies:** none, thin and dusty.
6. **Two suns.**
7. **A ring from inside.**
8. **A gas giant's clouds from close by.**
9. **The black hole.**
10. **Groups of rocks, a comet and a meteor shower.**

## ADRs to write or amend

None is changed yet. Each changes with the ticket that builds it.

- **ADR 0018 (new):** positions, frames and the change-over. The draft is on #613.
- **ADR 0015:** the sizes above replace its 50 to 200 km, and a Moon no longer counts as one of the 4 to 7 Planets.
- **ADR 0013 and [`clouds.md`](clouds.md):** the sun is worked out from the place as well as the time, and other Planets have Weather of their own.

## Not decided yet

- **The land of each kind:** its Biomes, Provinces, Materials and Caves, and what is found only there. Probably one design ticket a wave, with pictures.
- **Dry land and other liquids:** land with no sea, and seas of lava, acid or metal.
- **Animals:** the parts and limits of the four body plans. They wait for the entity model (#398).
- **Two Planets' life in one view:** which colour table a moved Plant, a greenhouse or a Moon seen from close by uses.
- **The cost of a whole system:** World maps, disk, memory and far bodies, at both ends of the hardware.
