# Flying between Planets with no loading screen

Research for [#617](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/617), part of the map [#602](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/602). Read on 2026-12-27. Float32 steps, floating origin and camera-relative drawing are already covered in [`spherical-planets.md`](spherical-planets.md) and are not repeated.

Marks used below: **Stated** = a source says it. **Calculated** = our sum, shown. **Inferred** = our reading, not said by any source.

## The answer

**Coordinates.** The games with a source all keep a local frame for what is near and precise numbers for the whole system. They differ in how physics stays near zero: KSP moves the world back onto the ship and moves velocity into a second frame; Outer Wilds pushes every other object instead of the player; Space Engineers cuts the world into 32-bit physics clusters; Star Citizen uses 64-bit positions and nested local grids. What goes wrong is at the seams: phantom forces on ships of many parts (KSP), players left behind when a ship changes world (Starlance).

**Planet or sky.** KSP and Outer Wilds move bodies. Space Engineers keeps Planets still and moves the sun. Star Citizen said it would spin Planets under a fixed sun. In every case the ground stays still for whoever stands on it.

**Distances.** Nobody uses real flight times. The distances are shrunk, or the player gets a speed far above any real one, or time warp. Time warp does not fit one shared World clock.

**Loading.** A far Planet is a cheap whole-Planet stand-in (a small copy, a skin with a height map, a hand-made low model), and detail streams in on approach. The games that cannot do this cover the change (a jump, a separate dimension).

## What it means for us

1. **We already have the frame for each body.** A Planet's Voxels are `i32` round its centre and entities are `f64` ([`camera.rs`](../../crates/render/src/camera.rs)). Never rotate or move that grid. An entity becomes `(Planet id, f64 position)`; between Planets it needs a system frame in `f64` (**inferred**). `f64` is fine at any size here: at 100,000 km one step is about 12 nm (**calculated**, below).
2. **No floating origin on the server.** The camera-relative split already solves drawing. Only an `f32` physics library (M3) would need local origins, as Space Engineers has (**inferred**).
3. **A spinning Planet must be a picture, never physics.** With our 30-minute day a 100 km Planet's equator would move at 349 m/s, seven times the Fly boost (**calculated**). Keep the Planet still in its own frame and turn the sky, as KSP's "inverse rotation" and Space Engineers do.
4. **The sky model has to change for a Solar system.** Today the sun is drawn in the camera's own frame, so it is the same time of day everywhere on the Planet ([`clouds.md`](../clouds.md), "The sun and the sky"). The glossary says every Planet spins. A sun and Planets you can fly to need one place each, seen by all. **This is a decision for you** (section 2).
5. **The Guard can be the stand-in, with no second technique.** At level 13 (409.6 m Voxels) it is at or under a pixel from about 420 km away (**calculated**). At 100 km radius it is 4.5 MiB and 1.3 s to make ([`measurements.md`](../measurements.md), "The Guard and the Zoom at 200 km"). All-Voxel (ADR 0002) holds.
6. **Limit speed by altitude.** Elite lowers the top speed near a body. For us a rule such as speed = altitude / 10 s gives the loader about 7 s for each new level of detail on the way down (**calculated**; needs a measurement).
7. **Change the frame of a Rocket, its crew and its cargo in one step** (already in ADR 0010), and hold people aboard in the Rocket's own frame so speed cannot leave them behind (**inferred** from Starlance and Star Citizen).

## 1. Coordinates and frames

### Kerbal Space Program

All **stated** in the developers' talk, [Unite 2013, "Building a new universe in Kerbal Space Program"](https://www.youtube.com/watch?v=mXTxQko-JH0) (times are into the video; the quotes are from automatic captions):

- 32-bit floats jitter visibly about 20 km from the origin, badly at 100 km (4:31).
- **Floating origin:** past 6 km, everything is moved so the ship is at the origin again (6:04).
- Orbits are computed in their own double-precision types and written to the 32-bit transforms each step (7:07).
- **The Kraken:** on craft of many rigid bodies, 32-bit velocity error gave phantom forces and tore craft apart. The fix ("Krakensbane") is a floating origin for velocity: past a threshold the vessel's velocity is zeroed and held in a double-precision frame that moves everything else (8:40).
- Three layered scenes: local at 1:1, "scaled space" at 1:6000 holding the whole system (also the map view), and ship interiors (10:46).
- Gravity comes from one body at a time, its sphere of influence (17:58). Far craft go "on rails": no physics, position from the orbit (19:01). Back off rails, the velocity comes from the orbit solver.

**Stated** by the planet-mod docs: each body has an [`inverseRotThresholdAltitude`](https://kopernicuswiki.github.io/main/Properties.html), "altitude where the Game switches the reference frame from Surface to Orbit". **Inferred** from the name: below it the body is held still and the universe turns.

### Outer Wilds

**Stated** by the developers in [Noclip's documentary](https://www.youtube.com/watch?v=LbY0mBXKKT0):

- Each planet is a simulated rigid body, and so is everything else (27:19).
- The player must stay near the mathematical origin or things jitter. Instead of reloading at a threshold, every force applied to the player is applied in reverse to every simulating object (31:33). "When you jump ... every planet's jumping out from under you."
- This costs little, because everything is moving already (32:05).

**Inferred:** this works for one viewer only, so it is no use to a server with several players.

### Space Engineers

**Stated** by the [source code](https://github.com/KeenSoftwareHouse/SpaceEngineers):

- [`MyClusterTree.cs`](https://github.com/KeenSoftwareHouse/SpaceEngineers/blob/master/Sources/VRage.Math/Spatial/MyClusterTree.cs): physics runs in separate clusters. Ideal size 20 km, a margin of 2 km from the border, a split is tried past 40 km. An object that leaves its cluster makes the tree reorder; a jump with no overlap is treated as "probably caused by teleport".
- [`MyPhysics.cs`](https://github.com/KeenSoftwareHouse/SpaceEngineers/blob/master/Sources/Sandbox.Game/Engine/Physics/MyPhysics.cs): with `MP_SYNC_CLUSTERTREE` the server sends its cluster boxes to the clients, so both cut the world the same way.

**Stated** by the [community wiki](https://spaceengineers.wiki.gg/wiki/Planetary_system): world positions are 64-bit, the Havok physics is 32-bit.

### Star Citizen

- **Stated** by a CIG developer to [Gamers Nexus](https://gamersnexus.net/gg/2622-star-citizen-sean-tracy-64bit-engine-tech-edge-blending): the engine was changed to "64-bit positioning", for physics and positioning, not for every module.
- **Stated** by the [community wiki](https://starcitizen.tools/Star_Engine) (marked by itself as out of date): local physics grids, a zone system, camera-relative drawing, and "local coordinate frames for things like ships inside ships on planets which are rotating".
- **Stated** in CIG's [June 2017 report](https://robertsspaceindustries.com/en/comm-link/transmission/16000-Monthly-Studio-Report-June-2017): outposts and near-orbit stations were put in a hierarchy so they are "all in the correct planetary grid at all times".

### No Man's Sky

**Stated** in the developer's [GDC 2017 talk](https://www.youtube.com/watch?v=sCRzxEEcO2Y):

- The goal: take off, fly to another planet and back; distance must mean something (9:47).
- A flat world wrapped onto a sphere at take-off was tried and dropped: swimming coordinates, places two players could not share, precision trouble (10:49).
- The shipped design simulates on the sphere in one continuous 3D coordinate system for the solar system; "up" is away from the centre, and that costs work everywhere (14:54).

### Elite Dangerous

**Stated** by a Frontier developer to [80 Level](https://80.lv/articles/generating-the-universe-in-elite-dangerous): 64-bit noise (native, or two 32-bit floats on the GPU) for millimetre precision in terrain; terrain patches subdivide with distance. No Frontier source on frames was found.

### Minecraft mods: Cosmic Horizons and Starlance

**Stated** by [Starlance's page](https://modrinth.com/mod/starlance) and [source](https://github.com/jcm236/Starlance): space is its own Minecraft dimension and so is each planet. A ship that climbs past the atmosphere height is teleported into the space dimension, placed 250 blocks above the planet's model ([`AtmosphericCollision.java`](https://github.com/jcm236/Starlance/blob/HEAD/src/main/java/net/jcm/vsch/spacemods/cosmic/events/AtmosphericCollision.java)). A ship that flies into the model is teleported to a hard-coded (0, 500, 0) on that planet ([`PlanetCollision.java`](https://github.com/jcm236/Starlance/blob/HEAD/src/main/java/net/jcm/vsch/spacemods/cosmic/events/PlanetCollision.java)). Connected and nearby ships and entities are collected and moved together.

Its stated limitation: "When transitioning between planet/space, player may be left behind by ship", more likely at high speed.

**Inferred:** these are loading screens (a dimension change), and where you arrive has nothing to do with where you flew in. It is the model to avoid.

## 2. Does the Planet move, or the sky?

| Game | What moves | On the ground and in flight | Source |
|---|---|---|---|
| KSP | Bodies on orbits computed from one universal time value; spin frame switches with altitude | Surface frame low, orbit frame high | talk at 14:53; Kopernicus |
| Outer Wilds | Planets are simulated rigid bodies | The world moves round the player | Noclip |
| Space Engineers | Planets never move; the sun circles | The same day length on every planet | [wiki](https://spaceengineers.wiki.gg/wiki/Planetary_system), [`MySectorWeatherComponent.cs`](https://github.com/KeenSoftwareHouse/SpaceEngineers/blob/master/Sources/Sandbox.Game/Game/SessionComponents/MySectorWeatherComponent.cs) |
| Star Citizen | The sun is fixed, the planet turns (said in 2016, before release) | | [CIG's director](https://devtest.gamersnexus.net/gg/2617-chris-roberts-character-technology-weather-system-engine-arch) |

Orbits: KSP first integrated them, which drifted and broke under time warp, and changed to a two-body solver where the state is a function of time (talk, 14:53). Outer Wilds does simulate gravity, but a modder reports that planets do not pull on each other and that most gravity falls off as 1/r to keep it stable ([xen-42](https://www.youtube.com/watch?v=dpKUoWgRBSU), a secondary source). A Space Engineers developer [wrote in 2025](https://blog.marekrosa.org/2025/10/mareks-dev-diary-october-2-2025/) that the sequel puts orbits off as very complex and maybe making the game harder.

**In multiplayer.** Our circular orbits from the World clock are KSP's "function of time": every client computes the same sky from one number, and nothing has to be sent (**inferred**). KSP itself has no multiplayer; the [Luna Multiplayer](https://github.com/LunaMultiplayer/LunaMultiplayer) mod lets each player warp time and keeps a list of "subspaces", each with its own time ([`WarpContext.cs`](https://github.com/LunaMultiplayer/LunaMultiplayer/blob/master/Server/Context/WarpContext.cs)). That is what time warp costs with several players; with no warp we need none of it.

**Spin, for us (calculated).** Speed at the equator = 2πR / 1800 s:

| Radius | Equator speed | v²/R | share of our gravity (9.8 m/s²) |
|---|---|---|---|
| 50 km | 175 m/s | 0.61 m/s² | 6% |
| 100 km | 349 m/s | 1.22 m/s² | 12% |
| 200 km | 698 m/s | 2.44 m/s² | 25% |

A frame that spins with the Planet is also useless far out: at 1,000 km from a centre it moves at 3.5 km/s (2π × 1,000 km / 1800 s). So spin is what the sky does, and a flight model, if it keeps velocity across frames, switches frame low down (**inferred**).

**Moving Planets.** A flight also has to match the two Planets' speeds. As an illustration only (no orbit sizes are decided): radius 10,000 km, one orbit a Year of 16 days × 30 min = 28,800 s, gives 2π × 10,000 km / 28,800 s = 2.2 km/s (**calculated**). A Rocket that keeps its speed relative to the Planet it is nearest, blended on the way, hides this; real orbital mechanics does not (**inferred**).

**The open decision.** Today: one time of day for the whole Planet, the sun's path tilted by the latitude under the camera. [`clouds.md`](../clouds.md) records that a spinning Planet with local time by longitude was turned down ("friends 500 km apart would see different times"). The glossary's *Solar system* entry says each Planet spins. With other bodies in the sky these two cannot both be drawn honestly (**inferred**):

- **A. Planets spin, local time by longitude.** One sky for everyone, terminator seen from space, matches *Solar system*. Friends half a Planet apart (π × 100 km = 314 km, 8.7 h at 10 m/s) see day and night swapped.
- **B. Keep one time of day on the ground** and blend to the true fixed geometry on the climb. Shared dusk stays. The sun and the other Planets slide across the sky as you travel or climb.

We would take A. B makes the place of every body depend on who is looking.

## 3. Distances, speeds, flight times

| Game | Scale | Speeds and times | What is there on the way |
|---|---|---|---|
| KSP | Shrunk system | Kerbin to Duna about 180 game days, "a 2½ minute wait" at time warp up to 100,000× ([wiki](https://wiki.kerbalspaceprogram.com/wiki/Time_warp)) | Burns planned in the map |
| Elite | Very large | Supercruise from 30 km/s to 2001 c, lower near bodies ([wiki](https://elite-dangerous.fandom.com/wiki/Supercruise)); glide at 2.5 km/s from 25 km down ([wiki](https://elite-dangerous.fandom.com/wiki/Glide)) | Steering, being pulled out by others |
| Star Citizen | A planet is "thousands of kilometers of area" | About 45 minutes of quantum travel (0.2 c) to cross the first system, with "basically no loading" (planned, [2016](https://gamersnexus.net/gg/2622-star-citizen-sean-tracy-64bit-engine-tech-edge-blending)) | not found |
| Space Engineers | Planets still, system of 10⁹ km radius | Ship speed capped at 115 m/s ([wiki](https://spaceengineers.wiki.gg/wiki/Planetary_system)) | not found |
| Astroneer | Small | No hand flying: pick a planet in the system view and the shuttle goes into its orbit ([wiki](https://astroneer.wiki.gg/wiki/Shuttles)) | nothing |

**Too long.** The known case is Elite's Hutton Orbital, 6,784,404 light-seconds from the arrival star, about an hour and a half at full throttle ([wiki](https://elite-dangerous.fandom.com/wiki/Hutton_Orbital)). It is famous as a joke and a dare. We found no developer's statement on a flight time that players found too short, and no measured flight times for Outer Wilds or No Man's Sky.

**For our sizes (calculated).** Width in the sky = 2 asin(R / D); the real Moon is about 0.5° (general knowledge).

| Seen from D | R = 100 km | at 1 km/s | at 10 km/s |
|---|---|---|---|
| 1,000 km | 11.5° | 17 min | 1.7 min |
| 5,000 km | 2.3° | 83 min | 8 min |
| 20,000 km | 0.6° | 5.6 h | 33 min |

A 50 km Moon at 1,000 km is 5.7° wide. So thousands of kilometres and speeds of 1 to 30 km/s give Planets that show as discs and trips of minutes (**inferred**). The numbers are for the talk and the trial, not from any source.

## 4. Loading the next Planet

**What others show.**

- **KSP:** the 1:6000 scaled-space model, then a cube-sphere quadtree that subdivides from orbit to the ground (talk, 10:46 and 31:04).
- **No Man's Sky:** "we can't generate a whole planet", so terrain is made in the background while moving, in six levels of detail in an octree (GDC talk, about 24:00 to 28:00). Flying fast at a point shows it sharpen, which the developer calls really noticeable (about 48:00 to 51:00).
- **PlanetSmith** ([draw-distance devlog](https://www.youtube.com/watch?v=nq_bgU5cJmM), our experience reference): the farthest level is one skin with a height map over the whole planet, always drawn and sorted by the planets' real places (6:18, 7:20). The coarse levels for a whole planet of 400,000 chunks are made in under a second (14:02). The stated aim is to "fly seamlessly between planets" (0:00); an [earlier video](https://www.youtube.com/watch?v=23L0Sfk1aus) still lists space travel as to come (1:35).
- **Outer Wilds:** all bodies exist at once. A planet you leave becomes a hand-made very low model with collision off. But anything you left there (ship, probe) keeps simulating, because the game promises the world goes on (Noclip, 28:54 to 30:30). The developers name the worst case: player, scout and ship each on a different planet.
- **Elite:** the wiki says the game cannot lazy-load a new system during supercruise; a new system comes with the jump.

**What ours would be** (the numbers are from our docs, the plan is **inferred**):

1. World maps of the other Planets are made in the background, nearest first (ADR 0010). A cold build took 6.8 s on the 4090 PC at #264, with the generator of that time (ADR 0008).
2. A Planet's Guard is its stand-in. Per Planet, from [`measurements.md`](../measurements.md) (12 loaded threads):

| First Guard level | 100 km | 200 km | pixel-exact beyond |
|---|---|---|---|
| 13 (Voxels of 409.6 m) | 4.5 MiB, 1.3 s | 17.7 MiB, 5.2 s | 421 km |
| 14 (819 m) | 1.1 MiB, 0.5 s | 4.2 MiB, 1.1 s | 842 km |

   "Pixel-exact" is 1028 Voxels of distance per Voxel of edge, the `d0` of ADR 0007 (**calculated**: 1028 × 409.6 m = 421 km; it moves with resolution). Six other Planets at level 13 are 27 to 106 MiB of payload (6 × 4.5, 6 × 17.7), handles not counted, against the low end's 512 MiB. Far ones can use level 14, or a disc coloured from the World map.
3. Make the destination's Guard whole when a course is set. ADR 0004 holds a flying camera inside what is made; here the Guard must not be the thing that stops a Rocket.
4. Closer than about 420 km, finer levels stream in as on any flight. Our limit is the generator: at 50 m/s it makes 7 to 8 times less than strict full detail needs (ADR 0009, the spec's risks), so detail already drops with speed. A rocket goes far past 50 m/s, so the rule has to follow **altitude** too. With speed = h / τ the altitude halves every τ ln 2; τ = 10 s is 6.9 s a level, and 420 km down to 100 m is log2(4,200) = 12 halvings, 83 s (**calculated**).
5. Residency of the Planet left behind shrinks to its Guard the same way.

**Code that assumes one Planet.** No Planet id exists yet: `BodyState` and `EditOp` ([`net`](../../crates/net/src/lib.rs)) carry positions only, and the world holds one Guard. The spec already asks for the id in saves and the Edit protocol, so #62 and #182 need it.

## 5. Ours, compared

| | Ours | Note |
|---|---|---|
| Voxel coordinates | `i32` round the Planet's centre: ±2³¹ × 5 cm = ±107,374 km | enough for the camera's cell relative to another Planet out to there |
| Edits | within 2²⁴ Voxels, 839 km ([`brush.rs`](../../crates/sim/src/brush.rs)) | an Edit stays in its own Planet's frame, so this holds |
| Positions | `f64` in Voxels | at 2 × 10⁹ Voxels (100,000 km) the step is 2⁻²² Voxel, about 12 nm |
| Drawing | integer cell plus `f32` offset | already camera-relative; past 2²⁴ use the coarse-unit bounds of ADR 0008 |
| Far view | all Voxels, no mesh (ADR 0002) | the Guard covers the far Planet; no impostor needed beyond 420 km |

**For a spike to prove:** two Planets' brick trees in one scene, each ray taken into each Planet's frame; a frame change at speed with a second client watching; the level-13 Guard seen from 500 to 20,000 km; the descent with the speed limit, counting soft misses.

## What we did not find

- A developer's account of how Elite or Astroneer keep positions exact, or whether Astroneer's planets turn.
- A developer source on whether No Man's Sky's planets turn.
- A primary source for Star Citizen's zone and grid design, or how quantum travel changes frame.
- Anything on how PlanetSmith handles coordinates or a flight between bodies; it is not shipped.
- How any of these games behaves with two players on two planets, beyond the Luna Multiplayer and Space Engineers code above.
- A player or developer account of a flight that was too short.
