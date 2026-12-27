# An Edit journal for durability, and undo by restored bricks

Status: accepted, 2026-11-10 (the plan review, #165). Amended 2026-12-27, below.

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
