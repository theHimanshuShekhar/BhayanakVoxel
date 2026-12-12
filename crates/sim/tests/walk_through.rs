//! A character walks through leaves and stands on wood (#205): collision reads the Material's
//! `walk_through` property (`materials.toml`), on the server as on the client, since both read the
//! ground through [`Footing`]. A leaf Voxel is drawn and dug like any other, and does not stop a
//! character; a log, a branch and the ground do.

use brick_store::{
    BRICK_SIZE, Brick, BrickCoord, BrickStore, Material, VOXELS_PER_METRE, VoxelCoord,
};
use materials::MaterialTable;
use net::MoveInput;
use sim::{Cell, Character, Content, Footing, Ground, Movement, Occupancy};

const RADIUS: f64 = 80.0 * VOXELS_PER_METRE;

fn material(name: &str) -> Material {
    Material(MaterialTable::built_in().by_name(name).unwrap().id)
}

/// How high a Voxel is above the test Planet's surface, in Voxels.
fn height(voxel: [i32; 3]) -> f64 {
    let c = voxel.map(|c| f64::from(c) + 0.5);
    (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt() - RADIUS
}

/// A box in the frame of the site at the top of the Planet (`+y` is up): `x` and `z` along the
/// ground and `h` above it, in Voxels.
#[derive(Clone, Copy)]
struct Block {
    x: (f64, f64),
    z: (f64, f64),
    h: (f64, f64),
    material: Material,
}

/// The Planet at its top: rock below the surface and what is built on it, as bricks of a store,
/// from 12 m behind the origin to 16 m ahead of it and 6 m to each side.
fn site(blocks: &[Block]) -> BrickStore {
    let rock = material("rock");
    let top = blocks.iter().map(|b| b.h.1).fold(0.0, f64::max);
    let voxel = |v: [i32; 3]| -> Option<Material> {
        let h = height(v);
        let inside = |a: f64, (lo, hi): (f64, f64)| lo <= a && a < hi;
        let (x, z) = (f64::from(v[0]) + 0.5, f64::from(v[2]) + 0.5);
        blocks
            .iter()
            .rev()
            .find(|b| inside(x, b.x) && inside(z, b.z) && inside(h, b.h))
            .map(|b| b.material)
            .or((h < 0.0).then_some(rock))
    };
    let mut store = BrickStore::new();
    let metres = |m: f64| (m * VOXELS_PER_METRE) as i32 / BRICK_SIZE;
    let ground = RADIUS as i32 / BRICK_SIZE;
    for bx in metres(-12.0)..=metres(16.0) {
        for bz in metres(-6.0)..=metres(6.0) {
            for by in (ground - metres(4.0))..=(ground + metres(8.0)) {
                let coord = BrickCoord([bx, by, bz]);
                let origin = coord.origin().0;
                let centre = height(origin.map(|c| c + BRICK_SIZE / 2));
                // The brick's Voxels are within 7 of its centre.
                let brick = if centre + 7.0 < 0.0 {
                    Brick::solid(rock)
                } else if centre - 7.0 > top {
                    Brick::AIR
                } else {
                    let mut brick = Brick::AIR;
                    for i in 0..512u32 {
                        let local = [(i & 7) as u8, (i >> 3 & 7) as u8, (i >> 6) as u8];
                        let v = [0, 1, 2].map(|a| origin[a] + i32::from(local[a]));
                        brick.set(local, voxel(v));
                    }
                    brick
                };
                store.insert(coord, brick);
            }
        }
    }
    store
}

fn standing_height(character: &Character) -> f64 {
    let p = character.state().position;
    (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt() - RADIUS
}

fn run(character: &mut Character, footing: &Footing<'_>, input: &MoveInput, ticks: usize) {
    for _ in 0..ticks {
        character.tick(footing, input);
    }
}

fn dropped_at(x: f64, h: f64) -> Character {
    let y = (RADIUS * RADIUS - x * x).sqrt() + h;
    Character::spawn(Movement::default(), [x, y, 0.0], None)
}

#[test]
fn a_leaf_voxel_is_air_to_a_character_and_wood_and_rock_are_solid() {
    let (leaves, wood) = (material("leaves"), material("wood"));
    let store = site(&[
        Block {
            x: (0.0, 8.0),
            z: (0.0, 8.0),
            h: (4.0, 8.0),
            material: leaves,
        },
        Block {
            x: (16.0, 24.0),
            z: (0.0, 8.0),
            h: (4.0, 8.0),
            material: wood,
        },
    ]);
    let ground = Ground::new(None);
    let footing = Footing::new(&store, &ground);
    let y = RADIUS as i32;
    let at =
        |x: i32, dy: i32| VoxelCoord([x, y - ((x * x) as f64 / (2.0 * RADIUS)) as i32 + dy, 1]);
    assert_eq!(footing.cell(at(3, 5)), Cell::Air, "a leaf Voxel");
    assert_eq!(footing.cell(at(19, 5)), Cell::Solid, "a wood Voxel");
    assert_eq!(footing.cell(at(3, -5)), Cell::Solid, "rock");
    // Whole bricks and masks say what the Voxels do.
    let bricks = [[0, y / 8, 0], [2, y / 8, 0], [0, y / 8 - 3, 0]];
    for coord in bricks.map(BrickCoord) {
        let origin = coord.origin().0;
        for local in 0..512usize {
            let voxel = VoxelCoord([
                origin[0] + (local & 7) as i32,
                origin[1] + (local >> 3 & 7) as i32,
                origin[2] + (local >> 6) as i32,
            ]);
            let solid = matches!(footing.cell(voxel), Cell::Solid | Cell::Unloaded);
            let said = match footing.content(coord) {
                Content::Air => false,
                Content::Solid => true,
                Content::Mixed(words) => words[local / 64] >> (local % 64) & 1 == 1,
                Content::Wet { solid, .. } => solid[local / 64] >> (local % 64) & 1 == 1,
                Content::Water => false,
                Content::PerVoxel => solid,
            };
            assert_eq!(said, solid, "{voxel:?} of {coord:?}");
        }
    }
}

#[test]
fn a_brick_of_leaves_alone_is_air_to_a_character() {
    let mut store = BrickStore::new();
    store.insert(BrickCoord([0; 3]), Brick::solid(material("leaves")));
    store.insert(BrickCoord([1, 0, 0]), Brick::solid(material("wood")));
    let ground = Ground::new(None);
    let footing = Footing::new(&store, &ground);
    assert!(matches!(footing.content(BrickCoord([0; 3])), Content::Air));
    assert!(matches!(
        footing.content(BrickCoord([1, 0, 0])),
        Content::Solid
    ));
    assert_eq!(footing.cell(VoxelCoord([3, 3, 3])), Cell::Air);
    assert_eq!(footing.cell(VoxelCoord([11, 3, 3])), Cell::Solid);
}

#[test]
fn a_character_walks_through_a_leaf_clump_and_is_stopped_by_a_log() {
    // A clump of leaves 6 m across and 4 m high from 3 m ahead, and after it a log: a wall of
    // wood 1 m high and 8 m across.
    let (leaves, wood) = (material("leaves"), material("wood"));
    let metre = VOXELS_PER_METRE;
    let store = site(&[
        Block {
            x: (3.0 * metre, 9.0 * metre),
            z: (-3.0 * metre, 3.0 * metre),
            h: (0.0, 4.0 * metre),
            material: leaves,
        },
        Block {
            x: (11.0 * metre, 12.0 * metre),
            z: (-4.0 * metre, 4.0 * metre),
            h: (0.0, metre),
            material: wood,
        },
    ]);
    let ground = Ground::new(None);
    let footing = Footing::new(&store, &ground);
    let mut character = dropped_at(0.0, 0.3 * metre);
    run(&mut character, &footing, &MoveInput::default(), 90);
    let walk = MoveInput {
        forward: 1,
        heading: [1.0, 0.0, 0.0],
        ..MoveInput::default()
    };
    run(&mut character, &footing, &walk, 90);
    // 1.5 s at walking speed is a few metres: in the clump, the character is still on the ground.
    assert!(
        character.state().position[0] > 3.5 * metre,
        "it is in the clump: {:?}",
        character.state().position
    );
    assert!(standing_height(&character) < 0.2 * metre, "on the ground");
    run(&mut character, &footing, &walk, 600);
    // It went all the way through the clump (6 m of it) and stopped at the 1 m log, a wall
    // that a walking character cannot step onto.
    let x = character.state().position[0];
    assert!(x > 9.0 * metre, "through the clump: {x}");
    assert!(x < 11.0 * metre, "stopped by the log: {x}");
}

#[test]
fn a_character_stands_on_a_log_and_on_a_branch_and_falls_through_leaves() {
    let (leaves, wood) = (material("leaves"), material("wood"));
    let metre = VOXELS_PER_METRE;
    let store = site(&[
        // A log, 40 cm through, on the ground.
        Block {
            x: (-8.0 * metre, -4.0 * metre),
            z: (-metre, metre),
            h: (0.0, 0.4 * metre),
            material: wood,
        },
        // A branch, 15 cm thick, 2 m up.
        Block {
            x: (-metre, 3.0 * metre),
            z: (-metre, metre),
            h: (2.0 * metre, 2.15 * metre),
            material: wood,
        },
        // A clump of leaves, a metre thick, 2 m up.
        Block {
            x: (6.0 * metre, 10.0 * metre),
            z: (-2.0 * metre, 2.0 * metre),
            h: (2.0 * metre, 3.0 * metre),
            material: leaves,
        },
    ]);
    let ground = Ground::new(None);
    let footing = Footing::new(&store, &ground);
    let settle = |x: f64, h: f64| {
        let mut character = dropped_at(x, h);
        run(&mut character, &footing, &MoveInput::default(), 180);
        standing_height(&character)
    };
    let on_log = settle(-6.0 * metre, metre);
    assert!(
        (on_log - 0.4 * metre).abs() < 0.1 * metre,
        "on the log: {on_log}"
    );
    let on_branch = settle(metre, 2.6 * metre);
    assert!(
        (on_branch - 2.15 * metre).abs() < 0.1 * metre,
        "on the branch: {on_branch}"
    );
    let through_leaves = settle(8.0 * metre, 4.0 * metre);
    assert!(
        through_leaves.abs() < 0.1 * metre,
        "to the ground: {through_leaves}"
    );
}
