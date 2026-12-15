# Pieces are stamped Voxels, not objects

Status: accepted, 2026-11-11 (#170). Amended 2026-11-28, below.

Building is done with **Pieces** (`CONTEXT.md`): ready-made Voxel models one metre across, such as a brick wall, a log or a stair, placed whole in one Edit. It was decided in the game-direction review of 2026-11-11. A placed Piece is ordinary Voxels. The Planet does not remember that it was a Piece: it can be carved by any Brush, it shows at every LOD, and it will fall as Debris, with no storage, replication or rendering of its own.

We chose it because 5 cm Voxels make free-hand architecture impractical (a small house is thousands of careful Edits), while a remembered object would be a second representation of matter, which ADR 0002 rejects.

- **A Piece is data**: a shape and a Material pattern, in a data file like the Materials. The pattern is a function of position in the Piece's own space, so mortar lines and tree rings stay straight whatever way the Piece is turned.
- **A Piece is an Edit operation of the usual size** (ADR 0003): which Piece, where, which way. Every client stamps the same Voxels.
- **A Piece lines up with the Piece it is placed against.** The first Piece of a build stands on the Planet's local up and faces the way the camera looks; later ones take their frame from their neighbour, so a build has one straight grid of its own. Two builds begun apart do not line up.
- **Snapping (owner, 2026-11-28; details revisited with the Pieces ticket):**
  - A new Piece snaps to any face of its neighbour: sides, top, and underside (lintels, ceilings).
  - Along that face it may sit at half and quarter steps of its length, so walls can be staggered like brickwork.
  - Within a build it turns only in 90° steps, so corners stay square.
  - With nothing to snap to (open ground, or a face too damaged to read), it is the first Piece of a new build, and the Ghost shows that it is not snapped. Placing never fails.
  - Sizes are set by the Pieces ticket's catalogue. A building brick is a "brick Piece", because "brick" is the storage unit (ADR 0002).
- **Containers are the exception (owner, 2026-11-28, #282).** A Container (a chest or crate) is drawn as ordinary Voxels, plus a small record at its anchor holding a Ledger of Materials. It is saved and replicated like a player's Ledger. Digging any of its Voxels breaks it: the record goes, and its contents spill as heaps of Voxels. Containers hold matter and stacks of crafted Pieces, counted by Piece type and Material; broken, they spill the Pieces as their Material. Every other placed thing stays forgotten Voxels. In Survival every Piece is crafted from bare Materials and costs exactly the litres it stamps; digging it is an ordinary dig that returns those litres, not the Piece (owner, 2026-11-28, #283), so Pieces need no record.
- **Voxels are on one lattice for the whole Planet**, so a build that is tilted against it has faces stepped at 5 cm, as a cube Brush has today. Accepted.
- **Pieces are static.** A doorway is a gap. Pieces that move (doors, hatches) come after the Vertical slice, built on Debris's moving bodies.

## Considered Options

- **Pieces as remembered objects** (Minecraft's blocks): they break whole and can be picked up, which survival would like. A second store beside the bricks, with its own saves, replication and LOD, and rules for a Piece half dug away.
- **Stamped, with a record of which Piece it was:** lets survival give a whole Piece back later. A record per placed Piece in every save, for a rule not yet designed; it can be added when survival is.
- **A Planet-wide building grid:** every build lines up, but builds lean against local up away from a few places, and seams meet where the grids do.
- **Builds stored in their own turned frame:** crisp faces everywhere; a second representation again.
- **Construction Brushes only** (line, box, wall): no ready-made detail, so every wall is a flat slab of one Material.

## Consequences

- A one-metre Piece is 8,000 Voxels, an eighth of a second of the Edit rate (ADR 0007): about eight Pieces a second at the most.
- A Piece cannot be taken back whole; it is dug like anything else. Undo (ADR 0010) covers a mistake.
- A long build drifts from the ground's curve: its grid is flat and the Planet is not. At 320 km that is about 1.5 cm in 100 m.
- Snapping must find the neighbouring build's frame from Voxels that do not remember it: the client keeps the frame of the build it is working on, and a build picked up again later is matched from its faces. How well that works is the main risk, and the Piece ticket must show it.
- Pieces need glass and emissive Materials to look right (panes, lamps): they are opaque or plain until M1b.
- **Amended 2026-11-28 (#205): Plants are forgotten Voxels too.** A Plant (`CONTEXT.md`: a tree, shrub, grass tuft, flower, fern, vine or fallen log) is generated from the seed as ordinary Voxels, and the Planet does not remember which Voxels belong to which Plant, so digging cuts it like anything else and it needs no record, as a Piece does not (the spec's M7 says the Planet keeps forgetting Pieces and Plants).
- **Amended 2026-12-15 (modpack features): Graves and Waystones are remembered too.** Each is a small record at an anchor, like a Container's. A Grave is the Container a death leaves, with an owner and a time after which anyone may open it; a Waystone records who has activated it and whether it is shared. A Container can be picked up whole, record and all, and set down elsewhere. Every other placed thing stays forgotten Voxels.
