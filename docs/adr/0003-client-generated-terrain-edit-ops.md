# Clients generate terrain; the server replicates only Edit operations

Status: accepted, 2026-10-28 (#11). Amended by ADR 0007, ADR 0010 and the transport decision of 2026-11-11, below.

Every client generates the Planet itself from `(seed, GENERATOR_VERSION)` with the same deterministic `planet-gen` crate the server uses. The authoritative dedicated server never streams terrain. It validates each Edit, gives it a global sequence number, and sends it to every client Planet-wide as a small operation of about 24 bytes ("dig sphere r at x,y,z"). Clients receive compressed snapshots of edited bricks only when they join or when a brick fingerprint doesn't match.

We chose this because streaming terrain at 10 cm with a huge render distance would cost about 12 Mbit/s per walking player, while the operation stream costs about 61 kbit/s even for 64 busy players. Sending Edits Planet-wide keeps far LOD and the orbital Zoom accurate. The cost is a hard requirement for bit-identical generation and Edit application everywhere. That requirement is enforced by cross-platform hash tests in CI, a fingerprint check when a client joins, and fingerprint checks on bricks near Edits.

Even single-player runs the real server simulation in-process, behind the same message protocol over an in-memory loopback. This exercises the protocol, prediction and acks from M1 onward, so multiplayer later means replacing the loopback with renet rather than retrofitting a network layer.

## Considered Options

- **Server-streamed terrain:** the simplest correctness model, but impossible on bandwidth.
- **Per-Voxel deltas:** about 520 Voxels per 1 m crater, far larger than one operation.
- **Interest-limited Edits with catch-up snapshots:** rejected because the Zoom would show stale terrain far away.
- **Direct calls in M1, network added later:** faster to start, but the riskiest retrofit.

## Amendments

- The figures above were worked out at 10 cm Voxels. At 5 cm (ADR 0007) a 1 m crater is about 4,200 Voxels and streamed terrain would cost several times the 12 Mbit/s, so the choice is stronger, not weaker. The operation is the same size.
- ADR 0010 (2026-11-10) adds an Edit journal for durability, and undo, which restores bricks through the snapshot path.
- The transport is open again (2026-11-11). "Replacing the loopback with renet" above becomes: with iroh, if a prototype shows its latency and jitter at 60 Hz are acceptable both direct and through a relay, and that home networks usually connect directly; with renet and a direct address otherwise. Iroh is preferred because friends-only servers are hosted from home, where renet needs port forwarding, and because an iroh endpoint's key can be the player's identity. Nothing else here changes: the message protocol, its two kinds of traffic (reliable-ordered and unreliable) and the in-process loopback stand, and the `net` crate keeps the transport behind them.
- Decided 2026-12-25 (#504), built with #534: small Plants that a character walks through (grass, ferns, flowers) may be fewer on a weak machine, so they are left out of the brick fingerprints. Trees, and everything else that blocks a character, are the same on every machine and stay in. See [`docs/plants.md`](../plants.md), section 9.
