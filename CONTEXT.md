# BhayanakVoxel

A detailed voxel game set on a spherical planet, where players reshape a finely voxelized world and can zoom continuously from their character out to orbit.

## Language

### World

**Planet**:
A spherical world the game takes place on; voxel all the way through and editable at every point. A Save has 4 to 7 besides their Moons, each 25 to 200 km in radius and of a different kind, generated procedurally from the Save's seed; the home Planet, where the Spawn is, is 100 km unless a player sets it. A Moon is made as a Planet is, but is not counted among them.
_Avoid_: World, map, level

**World map**:
A Planet's coarse description, made once from the seed: its continents, Climate, Biomes and large rivers, one texel to about 77 m on a 100 km Planet (the texel follows the radius). Everything finer is made when a brick is generated.
_Avoid_: Map (alone)

**Voxel**:
The smallest unit of matter on the Planet, 5 cm across (ADR 0007), much smaller than a Minecraft block. Sizes in the game are in metres; the Voxel is the unit of the Planet's coordinates.
_Avoid_: Block, cube

**Exposed**:
Said of a solid Voxel with air against one of its faces. The Planet's surface is made of its exposed Voxels.
_Avoid_: Visible, surface Voxel

**Material**:
The kind of matter a Voxel is made of (e.g. rock, sand, water, glass), carrying properties like hardness, emissiveness, or whether a character can walk through it (leaves and grass can).
_Avoid_: Block type, voxel type

**Spawn**:
The one place on the home Planet where every character starts: the best spot the seed offers.
_Avoid_: Spawn point, start position

**Home**:
The place a player comes back to after dying, set with a bed or by choosing a Waystone they have activated. A player has one; without it, they come back at the Spawn.
_Avoid_: Respawn point, bed spawn

**Debris**:
A group of Voxels detached from the Planet by Edits that moves as a physical rigid body.
_Avoid_: Fragment, chunk (reserved for storage, if used at all)

**Fluid**:
A Material whose Voxels flow and settle over time (water, sand, lava).
_Avoid_: Liquid (sand is a Fluid too)

### Terrain

**Cave**:
Air that the generator carves under the Planet's land, in tunnels, chambers and ravines, some of which open to the surface as cave mouths. Each Cave has its Cave Biome. A part of the Planet's generated terrain, not an Edit.
_Avoid_: Dungeon, hole (a hole is dug)

**Climate**:
The yearly average conditions at a point on the Planet: its temperature and its moisture. It chooses the Biome. The Weather is what is happening there now.
_Avoid_: Weather, environment

**Landform**:
The kind of shape the land takes at a place, such as a range, plateau, canyon, valley, plains, coast, volcanic land or ocean.
_Avoid_: Terrain type, relief

**Province**:
A large area of the Planet with one geological character, such as alpine, fjordland, canyon country or karst: how hard its rock is, how its land was lifted, how far apart its valleys are and how far a past ice age carved it. It shapes how the land was made; the Landform says what shape the land takes at a place, and the Climate chooses the Biome.
_Avoid_: Region (retired), blueprint (a saved build), zone, terrain preset

**Province kind**:
One of the named characters a Province can have, such as alpine, fjordland, canyon country, rolling lowland, karst towers, coastal ranges, badlands or highland moor. A Province takes the kind that fits how its plates meet.
_Avoid_: Archetype, blueprint, preset

**Glacier**:
A body of ice lying on the Relief where today's Climate is cold enough to keep it, filling cirques and valleys and ending in a tongue, a lake or the sea. It does not move. The valleys a past ice age carved stay even where no Glacier is left.
_Avoid_: Ice sheet (the far sea's ice), snow (a surface layer)

**Past ice age**:
A colder time before the game, when ice reached much lower than today. It carved U-shaped valleys, cirques and lake basins, which remain wherever it reached, with or without a Glacier in them now. It is part of how the land was made; nobody can visit it.
_Avoid_: Ice age (alone, it could mean now), Season

**Fjord**:
A valley carved by the past ice age and flooded by the sea, long, narrow and steep-walled, deepest inland and shallower at its mouth. It need not hold a Glacier today.
_Avoid_: Inlet, bay (not carved by ice), canyon (carved by a river)

**Biome**:
A named kind of land with its own surface and life, chosen by the Climate from those its Landform allows (a canyon in a hot, dry Climate is badlands), or, for a Cave Biome, by the land above it and its depth.
_Avoid_: Zone, region

**Cave Biome**:
The Biome of a Cave, chosen by the surface Biome's moisture and rock above it and by its depth, such as lush caves under wet land or dripstone in limestone. The surface above keeps its own Biome.
_Avoid_: Cave type, underground biome

**Relief**:
The height of the Planet's solid surface at each place, the sea floor included: one height per place, so it has no overhangs. Most of the terrain is the Relief alone. It follows the Planet's radius (ADR 0015): the chosen look at 100 km is variant C, `clamp(u^0.75, 0.60, 1.15) * sqrt(r / 320 km)`, with median slope 0.099 and peaks about 4.1 km on the pinned seed (`docs/terrain.md`).
_Avoid_: Heightfield, ground (the Ground is what is generated around a character), elevation (the world map's coarse share of it)

**Formation**:
A 3D shape the generator adds to the Relief or carves from it, only where a Biome or a Landmark asks for one: a leaning cliff, a spire, an arch, a sky island. A place is solid when it is under the Relief or inside an added Formation, and not inside a carved one; carving wins. Caves are carved Formations. Part of the generated terrain, not an Edit.
_Avoid_: Overhang (one kind), stamp, 3D layer

**Allowance**:
How much of a Formation kind the world map lets a place have, from none to all: the density that the place's Biome row gives the kind, read with the Landform family, the steepness and the dryness of the ground. A brick widens its bounds by a kind's reach only where the kind is allowed.
_Avoid_: Region (retired), zone, spawn rate

**Landmark**:
One of the few giant one-off Formations placed across the Planet from the seed, such as a 500 m arch or a sky archipelago, each where its Biome allows its kind. The everyday spires and arches are just Formations.
_Avoid_: POI, wonder, structure (structures are buildings and villages)

**Ore**:
A Material dug to be turned into metal, fuel or gems, such as iron ore, coal or Skyrite. Ore lies in the ground as ordinary Voxels.
_Avoid_: Resource (too broad), mineral

**Vein**:
One body of an Ore in the ground, whatever its shape: a seam along the strata, a winding streak, a pocket, or flecks in sand. Part of the generated terrain, not an Edit.
_Avoid_: Deposit, node, lode

**Plant**:
One generated growth of Voxels that a Biome places: a tree, shrub, grass tuft, flower, fern, vine, kelp strand or fallen tree, each grown differently from the seed. Its Voxels are ordinary Voxels, so digging cuts it like anything else, and the Planet does not remember which Voxels belong to which Plant. Part of the generated terrain, not an Edit.
Ground cover and undergrowth (grass tufts, flowers, ferns, bushes, shrubs and mushrooms, #273) are grown in clumps: a clump of tufts or stems is one Plant, of one kind of a Biome's `cover` list, and what stands on open ground leaves the grassy Materials as they are.
_Avoid_: Species, foliage, flora, vegetation (the informal name for Plants together)

**Plant kind**:
A template that grows Plants, such as an oak, a spruce, kelp or a fern, with its shape and Materials. Each Biome lists the Plant kinds it grows and how densely.
_Avoid_: Species, tree type

**Canopy**:
How the trees of a far forest look (levels 7 and 8): one bumpy, coloured surface in the place of single grown trees, with a dome for each tree that would stand there (#793).
_Avoid_: Billboard, impostor

**Old forest**:
A patch of a forest, 100 to 300 m across, where very old trees and dead wood are common. Part of its Biome, not a Biome of its own.
_Avoid_: Ancient forest, old growth

**Crystal cluster**:
A few radiating hexagonal prisms with pointed tips, of one of eight emissive crystal Materials, that the generator grows from a sunlit slope or the wall of a Cave, along the surface's normal. Part of the generated terrain (it fills air only), not an Edit. Each Cave has a dominant hue.
_Avoid_: Crystal (the Material of one prism), geode

**Ruin**:
An abandoned site the generator places from the seed, of many kinds: a tower, a camp, a cave shrine, a village with no one in it, an alien site on another Planet. Ruins are common, and each kind belongs to certain Biomes and Planets. Like a Plant, it is ordinary Voxels that the Planet does not remember; only its loot Containers and its Waystone keep a record. It holds progress on the chain of goals (Recipe book unlocks, rare Materials), often a Waystone, and modest loot. A player sees it in the Zoom from the start, but it is marked and named only once they or their Guild have been near it.
_Avoid_: Structure, dungeon, point of interest, POI

**Ruin kind**:
A template that a Ruin is made from and fitted to the ground, varied by the seed, as a Plant kind is for Plants.
_Avoid_: Structure type, schematic (a Blueprint is a player's)

**Placement rule**:
A test of a place that depends on the seed alone (the world map and the Caves' density, never the order bricks are made in), so that every brick, at any level, and the server agree on what is there: sunlit (slope, aspect, open sky), Cave wall (the density's gradient) and room (the local density). Content is placed by them.

### Weather

**Weather**:
The sky's changing conditions at a place and moment: its Clouds, rain or snow, fog and wind. It is set by the seed, the Climate and the World clock, so every player sees the same sky at the same moment. It never changes a Voxel. On the home Planet it is look and feel only; on other Planets a storm can harm a player in Survival.
_Avoid_: Climate, which is the yearly average conditions that choose the Biome

**Cloud**:
A soft volume of droplets or ice in the sky, part of the Weather. It isn't made of Voxels, and nobody can dig it or stand on it.
_Avoid_: Cloud block, cloud Voxel

**Weather system**:
One travelling front, low or storm cell that arrives, lives and leaves.
_Avoid_: Storm, for the general case

**Climate grid**:
The Climate at a coarser step than the world map, at most 2 km a cell (1.23 km at the 100 km home radius), made when the world map is built, with what the Weather is worked out from. A different thing from the world map's texels.
_Avoid_: World map (alone), climate map

**Weather map**:
The Weather's fields (cover, kinds of Cloud, rain or snow, wind, fog) over the places near the camera at the moment shown, worked out from the Climate grid and the World clock; a coarser one covers the whole Planet for orbit. Not the world map.
_Avoid_: World map, cloud map

**Season**:
The part of the Year a place is in, set by the axial tilt. It shifts the place's Weather and the shading of its ground, never its Climate or its Biome.

**Year**:
16 days of the World clock, which is 8 real hours at the default day length. It is counted from the spring equinox of the Spawn's hemisphere, so a southern Spawn's day 0 is the north's autumn equinox.

**Weather override**:
A fixed Weather (its kind of Clouds, how much cover, the wind, and a held time) that a test, a golden image or a look-dev shot sets in place of the seeded Weather, as it can set the World clock.

### Building and playing

**Edit**:
A player-caused change to the Planet's Voxels: digging (removing) or placing.
_Avoid_: Modification, build

**Body id**:
The number that says which body of the Solar system something is in: a Planet, a Moon, a rock, or the space between them. Every Edit carries one. Today there is only the home Planet's. The character's state that the server reports (`BodyState`) is another thing.
_Avoid_: Planet id

**Wire codec**:
The one binary format of every message between client and server and of every Journal entry (`net::codec`).
_Avoid_: Serialisation, packet format

**Protocol version**:
The number of the wire codec's format. Any change to the bytes takes a new one. Each end of a connection says it first and refuses any other, and each Journal entry is written with it.
_Avoid_: Network version, save version (a Save also has its schema's)

**Editing**:
Whether a Creative player's clicks make Edits, which the player switches on and off. While it is off there is no Ghost and no hotbar, and a click changes nothing. Survival has no such switch: what the character holds decides.
_Avoid_: Build mode, edit mode

**Brush**:
The shape and size an Edit applies to the Planet (e.g. a 1 m sphere).
_Avoid_: Tool size (a Tool is what a character holds), cursor

**Action binding**:
The table from a physical input (a key, a mouse button, the wheel with modifiers) to a named action such as forward or brush bigger. Gameplay and the window ask for actions and never name a key; the defaults are `bins/client/bindings.toml` and a player's own file replaces individual actions (#150).
_Avoid_: Keymap, hotkey

**Piece**:
A ready-made Voxel model, such as a brick Piece or a log, about a metre across, that a player places whole in a single Edit. Once placed it is ordinary Voxels and the Planet does not remember it. A Piece snaps to any face of the Piece it is placed against, in line or staggered, and turned square to it; with nothing to snap to it starts a new build.
_Avoid_: Block, prefab, tile, brick (a brick is the 8×8×8 Voxel storage unit; say "brick Piece")

**Tool**:
What a character holds to dig in Survival: an axe, a shovel or a pickaxe, each of a tier. Every Material names the Tool that digs it. A wrong Tool or bare hands dig it far more slowly but never not at all, and a better tier digs faster. A Tool decides which Brushes its holder can dig with. Placing needs no Tool. Not in Creative.
_Avoid_: Item, weapon

**Yield**:
What a dig gives a player in Survival: the volume of each Material it removed, shown in litres.
_Avoid_: Drop, loot, resources

**Ledger**:
The litres of each Material that a player or a Container holds in Survival. Yield fills it; crafting spends from it, and so does pouring loose ground with a shovel.
_Avoid_: Pack (the thing that sets its size), inventory (informal: a player's Ledger plus slots of Tools and crafted Pieces)

**Pack**:
The bag a player wears in Survival. It sets how many litres their Ledger can hold in all, whatever the Materials, and how many slots they have for Tools and crafted Pieces. A player starts with a small one and crafts better ones.
_Avoid_: Backpack, bag, inventory

**Container**:
A placed chest or crate that holds a Ledger and stacks of crafted Pieces: one of the few placed things the Planet remembers, with Graves and Waystones. Digging into it breaks it and spills what it held as Materials. A player can pick it up whole, with what it holds, and set it down elsewhere, moving slower and with no Tool in hand while they carry it.
_Avoid_: Storage block, inventory

**Grave**:
What a player leaves where they die in Survival: everything their Ledger and slots held, at the nearest safe open spot, marked by a Pin. Their Pack stays on them. It lasts until it is emptied. At first only its owner and their Guild can open it; after a while, anyone can.
_Avoid_: Corpse, death chest, tombstone

**Exposure**:
The harm a Survival player takes from cold, heat or a lack of air where they stand. It comes from the Climate, the Biome and the Planet, and clothing, suits and shelter keep it off. It matters only in harsh places: snow and peaks, deserts, and hostile Planets.
_Avoid_: Temperature (the Climate's), environment meter, oxygen, Camera exposure (the camera's brightness)


**Clipboard**:
The region of Voxels a player has copied in Creative and not saved, ready to Paste.
_Avoid_: Selection (what is outlined before it is copied), buffer

**Blueprint**:
A saved region of Voxels in a player's library, kept by the server and exportable as a file. In Creative it is Pasted; in Survival it shows as a Ghost that the player builds into with Pieces.
_Avoid_: Prefab, schematic, design

**Paste**:
The Edit that stamps a Clipboard or Blueprint onto the Planet at a position, turned in 90° steps. Afterwards it is ordinary Voxels.
_Avoid_: Clone, place (placing is one Piece)

**Creative**:
The way to play with every Brush and Material free and no Tools, as in the Vertical slice.
_Avoid_: Sandbox mode, build mode

**Survival**:
The way to play where a character gathers, carries an inventory, has health, and digs with Tools.
_Avoid_: Adventure mode

**Ghost**:
The preview of a Brush where the next click would apply it, showing exactly the Voxels the Edit would change. In Survival a Blueprint also shows as a Ghost, marking the Voxels still missing.
_Avoid_: Cursor, outline

**Recipe book**:
The searchable list of how each Piece and Material is made, at which station, and what a Material is used in. In Survival it shows the recipes a player has unlocked and the locked ones as hints of what unlocks them, and, once a Material has been in the player's Ledger, where it is found and which Tool digs it. In Creative it shows everything.
_Avoid_: Crafting guide, codex, JEI

**Journal**:
The durable, ordered record of the Edits the server has accepted since the last checkpoint of the diverged bricks. Replaying it on top of that checkpoint gives the Planet as it was (ADR 0010).
_Avoid_: Edit log, write-ahead log, history (the undo history is another thing)

**Kept ground**:
The generated land within about 16 m of an Edit, stored in the Save as it was when the Edit was made. A game update that changes how land is generated leaves it alone, with a seam where the new land begins. Saves have it from 1.0 on.
_Avoid_: Saved chunks, protected area (a Claim is another thing), Ground cache (that one can be deleted)

**Ground cache**:
Generated ground that a player's computer keeps only so that it loads faster: places they have been, and places built ahead for them. It is not part of the Save, never holds an Edit or Kept ground, and can be deleted at any time, because the seed makes the same ground again. A server has one too, and in multiplayer the two fill each other with Shared ground.
_Avoid_: Stored ground, prebuilt ground, disk store, Kept ground

**Shared ground**:
Generated ground that a server and its players' computers send each other, so that not everyone has to make it. It is a help and never needed: a computer can always make the same ground from the seed. It never holds an Edit or Kept ground.
_Avoid_: Streamed terrain, server terrain, chunk sharing, Kept ground

### The solar system

**Solar system**:
What a Save's seed makes: its sun (rarely two), 4 to 7 Planets with their Moons, and the smaller bodies between them. Each turns and follows its orbit on rails set by the World clock, so every client agrees where they are.
_Avoid_: Star system, galaxy, universe

**Moon**:
A body that orbits a Planet, made by the same generator and rules as a Planet, 25 to 60 km in radius and at most half its Planet. It comes on top of a Save's 4 to 7 Planets. The home Planet has one that a Rocket can reach. Seen from the ground it is the night's Moon light: a dim, cool directional light and a soft disc in the sky at night, opposite the sun. It is the one shadowed **key light** when it is stronger than the sun at the camera, and each light fades to nothing before the other takes over, so the shadows turn while there is no key light. Its light has real strength. Its disc is larger than life until its orbit sets the size, and the violet of the night comes from the Grade. A faint glow in the night sky is the one light that is not real (ADR 0017).
_Avoid_: Satellite

**Save**:
One Solar system: its seed, every Planet's Edits and their Kept ground, kept by one server (the one inside the game, or a dedicated one) and shared by every player on it. **On screen the game calls it a World** ("Create World", "Deleted worlds"); in the docs, the tickets and the code it is a Save.
_Avoid_: World (in the docs: the Planet is what the game takes place on), map

**Host**:
The player whose game runs the server of a Save. A player alone is the Host of their own Save: single-player is a multiplayer game with one player in it. The Host is an admin.
_Avoid_: Owner, single-player client, local player

**Backup**:
An earlier state of a Save that the game kept by itself, from about an hour, a day or a week ago. Going back to one makes a new Save beside the current one, and never overwrites it.
_Avoid_: Snapshot, restore point, checkpoint (that one is part of the Save)

**1.0**:
The version from which a Save lasts through every later update. Before it, an update that changes the land or the save file ends the Saves made before it. The user says when it is; no date or feature decides it.
_Avoid_: Release, launch

### Travel

**Waystone**:
A stone, found on a Planet or built, that a player activates for themselves by visiting it, and can mark shared. It teleports a player to another Waystone on the same Planet that they have activated or that is shared with them; Rockets go between Planets. In Survival a teleport has a cost; in Creative it is free. The only teleport.
_Avoid_: Teleporter, warp, portal

**Boat**:
A vehicle that floats on water and carries players.
_Avoid_: Ship, raft

**Rocket**:
A vehicle that players fly from one Planet to another, or between two places on one Planet, in one seamless flight with no loading screen. In Creative it is ready-made; in Survival players build it.
_Avoid_: Spaceship, shuttle

**Pin**:
A named place a player marks on a Planet. It is shown in the Zoom and as a direction and a distance on the player's screen. A Pin is the player's own unless they share it with their Guild. The game drops one where a player dies.
_Avoid_: Waypoint, marker (a marker shows another player), beacon

### Guilds and Claims

**Guild**:
A named group of players that shares Containers, placed stations (a furnace and the like) and Waystones, and can own Claims.
_Avoid_: Clan, faction, team, party

**Claim**:
An area of a Planet that a Guild or a lone player owns. Inside it only members may Edit and open locked doors and Containers, and destructive actions by anyone else are blocked.
_Avoid_: Plot, land claim, protection, zone

### Experience

**Zoom**:
The continuous camera transition from a player's first/third-person view out to an orbital view of the whole Planet and back. It moves the camera, never the character. It is the game's map: the whole Planet shows in it, visited or not, with Pins, Waystones and players marked.
_Avoid_: Map view, space view

**Primary view**:
The view of the Planet, drawn every frame, that a player plays in.
_Avoid_: Real-time view, game view

**Reference view**:
The unbiased view of the same Planet that the Primary view is measured against. It is shown when the view is Still and the scene has caught up with the camera (or the catch-up cap has passed, ADR 0005), and gets cleaner the longer it stays so.
_Avoid_: Ground truth, path-traced mode, reference mode

**Camera exposure**:
How bright the camera shows a scene. It is set from the light of the sun and sky, or in a cave from the light that reaches it, and shifts a little as the eye adapts. It has a night limit, so night stays dark (`docs/look.md`).
_Avoid_: Exposure (the Survival harm), auto-exposure

**Grade**:
The last colour step before the screen, the same in the Primary view and the Reference view. It gives a time of day its mood, gold when the sun is low and violet at night, and changes only how the image is shown, never the light in the world (ADR 0017).
_Avoid_: Tint, filter, hero light

**Golden hour**:
The time when the sun is less than about 10° up and the Grade turns warm. There is one after sunrise and one before sunset; look-dev and golden images pin the evening's, in late spring.
_Avoid_: Hero light, hero time

**World clock**:
The time of the Save: a day count and a fraction of the day, how long the day is (30 minutes by default) and whether it is paused. The day count gives the date in the Year, counted from the spring equinox of the Spawn's hemisphere. Until the Solar system is built (M8) there is one time of day for the whole Planet, while the sun's path is tilted by the date and the latitude of the point under the camera. From then on every Planet turns, and the time of day depends on the place. It moves the sun and the Moon and sets the Weather, and in M2 the server holds it and sends it. It stops while nobody is playing in the Save. Otherwise it runs whatever the camera does; what is shown is held only while the Reference view is accumulating a Still view, and catches up with the clock when the view moves again.
_Avoid_: Game time, sun position

**Still**:
The camera, the sun and the window have not changed for 2 frames and no Edit has happened. The Reference view is shown only while the view is Still, and after a flight only once the scene has caught up with the camera; any change cuts to the Primary view at once and the Reference view starts again from sample 0.
_Avoid_: Idle, paused

### Walking

**Ground**:
The part of the Planet around a character that has been generated for it, which the character stands on and touches. It follows the character. The server makes a ball of it in advance, and its Leash is inside that ball; the client makes in advance none of it, and only the bricks that a tick touches and the loader does not hold (#544).
_Avoid_: Terrain cache, collision set

**Leash**:
The region a character is confined to. The server keeps it within the Ground and moves it as the character walks; beyond it the character is blocked. A fast character (above 12 m/s: the flight's 50 m/s boost) is given a smaller region that leads it along its heading, made by a ground that is sized from its speed and the machine's threads (#355).
_Avoid_: Tether, bounds

### Visibility and streaming

**Visible set**:
The bricks that could contribute a pixel this frame: inside the camera frustum, inside the horizon cap, and not provably occluded. A property of the camera, not of what is loaded.
_Avoid_: Render set, draw list

**Resident set**:
The bricks the client actually holds at their selected LOD. It must contain the visible set, and is normally a complete 360° shell around the camera.
_Avoid_: Loaded set, cache

**Shell**:
The complete 360° resident set around the camera, made of one ring per LOD.
_Avoid_: Ring set, sphere

**Ring**:
One level's part of the shell.
_Avoid_: LOD level (the level is the data; the ring is the residency)

**Guard**:
The always-resident coarse copy of the whole Planet, kept so a late fine brick is a coarser frame rather than a hole. Never the target LOD. At the start only the part that a camera near the Spawn could see is made before play begins, and the rest follows in the background; until it is whole a flying camera is held near the Spawn.
_Avoid_: Fallback LOD, backup

**Soft miss**:
A frame where a brick inside the resident set is drawn at a coarser level than the LOD band asks for at the camera's speed. A coarser level that the band itself selects for a fast camera is not a soft miss. The cold fill is not exempt: ground near the camera drawn too coarse while the world fills is still a soft miss. Not a hole, but a visible pop; a soft miss inside the resident set is a bug.
_Avoid_: LOD miss, pop

**Levels too coarse**:
How many levels coarser a drawn brick is than the level its band wants at its distance; 0 if it is not coarser.

**Stand-in**:
A brick drawn at a coarser level than its LOD band asks while its finer brick is not resident: the Guard when no finer brick is held, or a ring brick still catching up during loading. A soft miss is how a stand-in shows; it is a hole only where it shows sky where the Planet is solid.
_Avoid_: Fallback LOD, placeholder (the store's own record for a brick it does not hold)

**Diverged brick**:
A brick whose content differs from what the generator would produce for its coordinate — an Edit, settled Fluid, or merged Debris. The only bricks that must be persisted, besides Kept ground, and the only ones eviction never drops (with the units over them and beside them).
_Avoid_: Dirty brick, edited brick

**Unit**:
A brick together with its eight children: the store keeps the children of a brick resident, or evicts them, together. Eviction takes whole Units, and never one that is the Guard's, wanted this frame, or is over or beside a diverged brick.
_Avoid_: Chunk, node (the selection's nodes are the bricks drawn and split)

**Prefetch**:
Work issued early because the camera is predicted to need it. It hides latency; it is not what makes residency correct.
_Avoid_: Speculative loading, preload

**Horizon cap**:
The spherical cap of the Planet visible from a camera at height h, with half-angle arccos(R/(R+h)). The exact global occluder.
_Avoid_: Horizon cull, planet cull

**LOD band**:
The distance interval that selects one level: from 2^L·d0 to 2^(L+1)·d0, where d0 is the distance at which a level-0 Voxel covers one output pixel while the camera is slow, and shrinks as the camera moves faster, so a fast camera selects coarser levels.
_Avoid_: Ring (the ring is the residency; the band is the selection rule)

**Far view**:
Everything a player sees more than 100 m from the camera. The distance is the same on every computer and at every detail setting, whichever level is drawn there.
_Avoid_: Far LOD, background

### Planning

**Vertical slice**:
The first playable build that proves the engine's hardest claims; specified as ordered Milestones.
_Avoid_: MVP, demo

**Milestone**:
One ordered stage of the plan in `docs/spec.md`: M0 to M5 make the Vertical slice (the skeleton; Planet + Edits + path-traced lighting + Zoom; multiplayer; Debris; Fluids; mid-range GPUs), and M6 to M8 go past it. The numbers are names, not the order of building, which the spec gives.
_Avoid_: Phase, sprint
