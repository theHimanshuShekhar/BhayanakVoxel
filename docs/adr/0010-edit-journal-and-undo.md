# An Edit journal for durability, and undo by restored bricks

Status: accepted, 2026-11-10 (the plan review, #165). Amended 2026-12-27, 2026-12-30, 2027-01-01 and 2027-01-02, below; the one of 2026-12-30 puts off Kept ground and migrations until 1.0.

Decided in the plan review of 2026-11-10. Both parts amend ADR 0003, which stands otherwise: clients generate terrain and the server replicates Edit operations.

**The journal.** The server appends every accepted Edit, with its sequence number, to a journal in the world's `world.db` as it applies it, and flushes about once a second. The autosave of about every minute becomes a checkpoint: it writes the diverged bricks and then truncates the journal up to the sequence number it covers. Loading a world reads the last checkpoint and replays the journal after it. A crash loses about a second of Edits at the most, not a minute.

We chose it because an Edit is already a small, ordered, deterministic operation (about 24 bytes, ADR 0003), so logging it is nearly free, and replaying it is the code path every client already runs. It also settles the order of the streaming work: saves (#62) come before Edit epochs (#144), which need to know what a persisted brick is.

**Undo.** A player can undo their own last Edits (about 32 a player, kept for the session and not persisted, as #138 decided). The server keeps, for each of those Edits, the bricks it overwrote. An undo is a small operation from the client; the server restores the bricks and sends them to every client through the snapshot path that edited bricks already use on a join or a fingerprint mismatch. Voxels that another player, Debris or a Fluid has changed since are left alone (#138's clip rule).

This replaces #138's transport, which made undo a new kind of Edit operation that every client applied. Restoring bricks needs no inverse of each Brush (a Smooth has none that is exact) and no second deterministic code path to keep bit-identical.

## Considered Options

- **Autosave only:** the spec's first design. A crash loses up to a minute of building.
- **Write diverged bricks as they change:** one 2 m Edit touches thousands of bricks; the journal entry is 24 bytes.
- **Journal only, never checkpoint:** load time grows with the world's whole history.
- **Undo as an inverse Edit operation** (#138): small on the wire, but each Brush needs an exact inverse, applied identically everywhere.
- **Undo on the client only:** the server is authoritative; a client cannot put matter back.

## Consequences

- The journal and the checkpoint are one transaction boundary: a checkpoint that truncates must be atomic with the bricks it wrote.
- Replaying needs the same `GENERATOR_VERSION`; the save migration framework (#62) covers a version change by checkpointing before it.
- Undo history costs server memory: bricks overwritten by up to 32 Edits a player. Its bound is set when M1b-1 is ticketed, and the bot soak reports memory per player.
- An undo is bigger on the wire than an Edit (compressed bricks, not 24 bytes). It is rare, and rate-limited like an Edit.
- Undo is in M1b-1; the spec no longer lists it as out of scope.

## Amended 2026-12-27: Kept ground, and a Save that stops when nobody plays

Decided in a grilling session on 2026-12-27. Nothing here is built before the visual showcase.

**Kept ground.** The Save also stores the generated land within about 16 m of every Edit, dug or placed. A game update that changes the generator then leaves the ground round a build or a mine as it was, with a seam where the new land begins. Without it, "regenerate unedited terrain, keep my Edits" (#184) would leave a house in the air or fill the hill over a mine.

- It is written **while the version that generated it is running**, at the checkpoint that covers the Edit. Old generators are not kept (#17), so an updated game cannot make it any more.
- After such an update Kept ground differs from what the generator makes, so it is **Diverged**: clients cannot generate it, and the server sends it as it sends edited bricks.
- Digging counts as much as building, so a long tunnel keeps a tube of ground about 32 m across. We accept the larger Save. **Its size is not measured**; #62 measures it, on a build and on a long tunnel, before the schema is fixed.

**Places with no player are paused, then catch up.** Nothing is simulated where nobody is. When a player returns, a furnace and the like work out what they would have finished, limited by their fuel and contents. Creatures and Fluids carry on from where they stopped.

**The World clock stops while nobody is playing in the Save**, on a dedicated server as in single-player. Catching up therefore only counts time in which somebody was playing, and the Planets stand still in between.

**Flights between Planets.** A Rocket whose whole crew is offline waits at its place on the route, stored relative to the two Planets it flies between, since they move on while others play. A player who logs off while others fly stays aboard and wakes up wherever the Rocket is; if it was destroyed they wake at their Home, or at the Spawn without one. A Rocket, its crew and its cargo change Planets in one transaction.

**Backups** are about an hour, a day and a week old in real time, plus one before every update that changes the generator. This replaces "3 backups, rotated" (#17, #184).

**World maps are not in the Save** or its backups; the seed makes them again. The home Planet's is made first, then the others in the background on spare processor time, nearest first. A disk limit removes the maps of the Saves not played for longest.

Options we did not take:

- **Keep only the edited bricks** through an update: the smallest Save, but builds float or are buried.
- **Kept ground round builds only:** much smaller for miners, but an update could fill or cut open a mine.
- **Keep every old generator:** no seam and nothing stored, but every version's code, with its dependencies, has to be carried and kept exact for good.
- **Simulate every place that has a machine or a creature:** the cost grows with everything ever built.
- **Let the World clock run on an empty server:** players come back to a different season, and a week away finishes every furnace.

## Amended 2026-12-30: Saves are disposable until 1.0

Decided in a grilling session on 2026-12-30. Built after the visual showcase. It puts off parts of the amendment above; it does not undo them.

**No Save outlives a change of land or file format before 1.0.** Many land changes are still to come (gullies, canyons, volcanoes, caves, the ocean floor, Ores, and what faster loading needs), and a Save carried through all of them would collect a seam from each. So until 1.0:

- An update that changes `GENERATOR_VERSION` or the save schema **moves the Saves made before it to "Deleted worlds" for 30 days**, marked with the version that made them. The new version does not open them; the version that made them still does. Other updates leave Saves alone.
- Backups and imported files follow the same rule.
- **A dedicated server never throws a Save away by itself.** It stops with a message until its admin starts a new one.
- **Kept ground, migrations and "regenerate unedited terrain, keep my Edits" are not built until just before 1.0.** Kept ground must be written by the version that generated the land, so all three have to be in 1.0 itself.
- **The user says when 1.0 is.** No date or feature decides it.

**The core Save does not wait for the design spike (#398) or the Piece prototype (#183).** It holds the seed, the Edits (Journal and checkpoints) and the players, all keyed by body id (#613). What comes later adds tables, and since Saves are disposable, a wrong guess costs a schema bump and not a migration.

**Backups** are kept about an hour, a day and a week old from the start, since a bug or a damaged file can happen in any version. The one before a generator change comes with 1.0; until then the old Save itself is kept for 30 days. Going back to a Backup makes a new Save beside the current one.

**A damaged `world.db`** is never overwritten: the game offers the newest good Backup, says how old it is, and keeps the damaged file.

**A full disk.** The game first deletes what the seed makes again: the Ground cache, and the World maps of Saves not played lately. If that is not enough it pauses until there is space or the player quits. With other players in the Save it runs on and refuses Edits, so that none is accepted that the Journal cannot hold.

**Deleting a Save** keeps it for 30 days as well. Its World maps and its Ground cache go at once. Saves live in the game's data folder, apart from the caches, so that clearing a cache never touches one.

Options we did not take:

- **Saves that last from the first version:** builds stay whole, but every land change leaves a seam, and Kept ground and migrations have to be built and tested before the land is settled.
- **Opening an old Save on the new land, after a copy:** cheap, since edited bricks are stored whole, but builds hang in the air or are buried.
- **Waiting for the spike before saving anything:** the format is designed once, but nothing is kept for weeks.

## Amended 2027-01-01: the ground may change between versions until 1.0

Decided with the user on 2027-01-01. Saves are disposable until 1.0 (above), so nothing needs the ground of an older version. We use that to make ground faster (#562).

- **No version has to match the one before it.** Each ground change raises `GENERATOR_VERSION`, brings its own new goldens and hashes, and merges when it is ready. This replaces the plan of 2026-12-31 to put the first changes for #562 into one world change.
- **Features may be redesigned for the GPU:** rivers, lakes, Glaciers, Caves, Formations and trees. The world keeps the same kinds of places, at about the same size and number, but not in the same spots.
- **The GPU makes the ground by default. The CPU is only the fallback**, and what a dedicated server uses. We expect most players to have at least an integrated GPU like the development box's (AMD), so the GPU path must work well there and not only on the 4090. **For low-end PCs the default is still open:** we choose between the CPU and a weak GPU later, from measurements. Until then a low-end PC (`machine::Profile::is_low_end`, 4 threads or fewer) uses the CPU by default, since nobody has measured the GPU there; the player can still choose the GPU. **Off by default for now (2027-01-02):** on the 4090 a fast low flight had coarse ground under the camera in two frames of three with the GPU's ground, against one in a hundred on the CPU. It goes on again when that flight is as sharp.
- **Each feature keeps a CPU version** for those two uses. It gives exactly the same ground as the GPU version (ADR 0003) and is no slower than the method it replaces.
- **Coarser levels may be made more simply than level 0**, if they differ from it by at most one Voxel of their own level. No hill, river or Cave mouth may appear or disappear as the player comes closer. Two earlier exceptions stay: small Craters fade with distance, and some far mountain tips are missing (#673).
- **The user approves pictures, before and after, of a clear change and of every redesigned feature.** Small differences merge after tests and review.

**Inside one version nothing is relaxed:** the same ground on every machine, at any number of threads, on the CPU and the GPU, and no holes.

Options we did not take:

- **Copy today's methods to the GPU exactly:** every river stays where it is, but it is the most work, and some methods may not suit a GPU.
- **Drop costly small details:** faster still, but a poorer world.
- **Merge first and show pictures later:** a rejected change could already have other work built on it.

## Amended 2027-01-02: falling pieces are saved

Decided with the user on 2027-01-02, for Debris (#695).

**The fall goes on.** The Save keeps each falling piece with its Voxels, its place and its speed. When the World opens again, the piece falls on from there. Where no player is near, it is paused like everything else (the rule of 2026-12-27) and carries on when one returns.

- A piece is stored **in the same transaction as the ground it was cut from**, so that nothing is ever in both places or in neither.
- **After a crash** the fall may start again from the cut, and the piece may land somewhere else.
- **A giant makes the Save larger until it has landed,** by up to about 30 million Voxels. Neither that size nor the time to save and close with a giant in the air is measured yet; #860 measures both.
