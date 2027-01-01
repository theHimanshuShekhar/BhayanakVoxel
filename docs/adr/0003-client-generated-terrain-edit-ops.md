# Clients generate terrain; the server replicates only Edit operations

Status: accepted, 2026-10-28 (#11). Amended by ADR 0007, ADR 0010 the transport decision of 2026-11-11, Shared ground and the Host rule (both 2026-12-31), below.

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

## Amended 2026-12-31: Shared ground

Decided with the user on 2026-12-31. It is built with multiplayer (#693), not before. "The server never streams terrain" above becomes: **no computer needs terrain from the server, but the server and the clients may send each other generated ground that is ready.** Bit-identical generation stays a hard requirement, and Edits are replicated as before.

**Why now.** The 12 Mbit/s that ruled this out was a constant stream of raw terrain. Ground that is sent once and kept in the Ground cache is far smaller. The disk trial (#576) packed the 100 m around the Spawn into 53 MB, and estimates at most 473 MB for the whole view. By calculation, not yet measured on a network, that is 21 s and 190 s at 20 Mbit/s, and 4 s and 38 s at 100 Mbit/s, for one player. Making the same 100 m took one to three minutes on the 4090 PC. If the GPU makes ground (#562), a strong computer may be faster than a home server's connection, so both ways stay.

- **The client uses whichever is faster,** the server's piece or its own. With a slow connection, or a server that has nothing, it makes everything itself.
- **Clients send the pieces the server lacks.** This is on by default, with a setting to turn it off. It uses spare upload speed, starts after the player's own view is finished, and pauses on battery and on metered connections.
- **The server checks samples.** It makes a random part of each delivery itself and compares. After one mismatch it deletes everything that came from that player, takes no more from them, and tells the clients that received those pieces to delete them. A wrong piece outside the sample can slip through; we accept that.
- **The server never plays on a client's piece.** What characters touch, and every check of an Edit, uses ground the server made itself. A wrong piece can look wrong; it cannot move a wall on the server.
- **Moves and Edits go first.** Ground takes only spare upload speed, up to a limit that the host can change and that starts at half of the measured speed. The limit of about 1 Mbit/s for each client is for everything else.
- **Never through a public relay.** A relay that the host runs may carry it.
- **On the server's disk** it is a Ground cache with the same limit as a player's: a tenth of the free space, at most 20 GB until the host raises it, oldest first, the Spawn and built places last. On a client it goes into the client's own Ground cache, within that limit.
- **Only the full version is shared.** A weak machine has fewer walk-through Plants and fewer far trees (#534). It may take full pieces and removes the extra Plants on arrival, and it sends none of its own thinned pieces. **Not checked yet:** whether removing Plants gives exactly what making fewer gives. If not, this point goes back to the user.
- **Always-on servers also make ground in spare time:** the Spawn, Homes, builds and the land around players. A player who hosts from the game shares only what their own computer makes anyway.
- **Edits and Kept ground never travel this way.** They keep the snapshot path. Pieces are shared only between the same `GENERATOR_VERSION`.

For the format of the Ground cache (#563) this means that a piece must be able to be sent, checked and deleted by itself, and that the cache records which player a piece came from.

Rejected: **only the server makes ground** (a slow connection would leave holes); **the server checks every piece** (it would do all the work again); **share a piece only when two clients agree** (small groups would share little).

## Amended 2026-12-31: single-player is multiplayer with one player

Decided with the user on 2026-12-31. It makes the paragraph on single-player above a rule for every feature.

**A player alone is the Host of a server with one player.** Whatever can change goes through messages: Edits, characters, the World clock, joining and saving. The client reads and writes none of it in any other way. The server owns the Save and is the only one that writes to it.

**One thing may be shared in memory: generated ground that nothing has changed.** The server in the game and the client beside it may make it once and hold it once, because the seed always gives the same result. That includes ground made by the GPU of the same computer, if the GPU path is adopted (#562), after its self-test at start and with the CPU spot checks running; a mismatch turns the GPU path off for both. A dedicated server makes ground on the CPU only.

**Differences that stay.** Esc pauses everything while the Host is alone. A Host is an admin without asking.

**Flying through walls and landing anywhere** is a right that the server gives, to the Host and to admins, and that they can give to another player. It is not a property of single-player.

**The proof is a test:** it opens a Save as the game does, lets a second client join, and checks that both have the same ground, Edits, World clock and characters.

**What the code still does otherwise** (checked 2026-12-31 in `bins/client/src/main.rs`; a ticket before #184 removes it): the client keeps the World clock and writes it to the Save; it writes the player's record; the server gives its one client debug rights without a rule; a loaded Save's changed bricks are handed to the client in memory; and the client opens the Save and passes its writer to the server.

Rejected: **no sharing at all** (the same ground made and held twice in one game); **keep the shortcuts until multiplayer** (each new feature could add more).

## Amended 2027-01-01: distant ground can differ between machines (#562)

The plain ground has a fill in whole numbers, which the processor and the GPU both run (#562). Level 0 always uses it. Above level 0 it is used only up to the machine's `plant_levels` (2 to the most there is, from the machine's strength); coarser ground is made the other way, with the canopy's tint. So the Materials of distant ground can differ between machines of different strength. Level 0 cannot: it is what characters touch and what Edits change, so bit-identical generation still holds there. The owner confirmed this exception on 2027-01-02.
