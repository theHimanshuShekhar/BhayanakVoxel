//! The built scenes of the light test set (#828, from the views agreed on #819): rooms, walls and a
//! hall that a player could build, made by code with the game's own Materials and lamps. Each is a
//! small flat world of its own on a meadow, far from nothing: it does not depend on the world
//! generator, so it is the same for every version of it.
//!
//! Places are in **scene metres**: from the middle of the meadow's surface, `x` to the right, `y`
//! up and `z` towards the camera of the still. [`at`] turns them into the renderer's Voxels.

use brick_store::{
    BRICK_SIZE, Brick, BrickCoord, BrickStore, Material, VOXELS_PER_METRE, VoxelCoord,
};
use materials::MaterialTable;
use serde::Deserialize;

/// The Voxel that scene metres count from. It is 100 km up, which is the radius the atmosphere is
/// given, so that the meadow is at sea level and `+y` is up. A multiple of the brick size.
pub(super) const ORIGIN: [i32; 3] = [0, 2_000_000, 0];

/// A lamp's edge, in Voxels: a 20 cm block of `warm light`, as the game ships it.
pub(super) const LAMP: i32 = 4;

/// Half the meadow's edge, in Voxels (60 m).
const MEADOW: i32 = 1200;

/// A built scene.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// A room with a window in its left wall and four lamps.
    WindowRoom,
    /// A red wall in the sun beside a white wall in the shade.
    RedWall,
    /// A sunlit room above a dim closed room with a floor one Voxel thick, and steps in the shade.
    LeakRooms,
    /// A hall with 300 lamps.
    LampHall,
    /// A closed hollow in rock: no light at all until a lamp is put in it.
    DarkCave,
    /// A lit room and a dark room with a wall between.
    SplitRoom,
}

impl Kind {
    #[cfg(test)]
    pub(super) const ALL: [Kind; 6] = [
        Kind::WindowRoom,
        Kind::RedWall,
        Kind::LeakRooms,
        Kind::LampHall,
        Kind::DarkCave,
        Kind::SplitRoom,
    ];

    /// The camera of the scene's still, and the point it looks at, in scene metres.
    pub(super) fn view(self) -> ([f64; 3], [f64; 3]) {
        match self {
            Kind::WindowRoom => ([2.3, 1.6, 2.2], [-1.3, 1.1, -1.2]),
            Kind::RedWall => ([-1.0, 1.6, 4.4], [1.0, 1.0, 0.3]),
            Kind::LeakRooms => ([1.4, 1.5, 1.8], [-1.4, 0.8, -1.0]),
            Kind::LampHall => ([0.0, 1.6, -1.0], [0.0, 1.5, -20.0]),
            Kind::DarkCave => ([1.8, 1.4, 1.7], [-0.4, 0.4, -0.6]),
            Kind::SplitRoom => ([-3.3, 1.5, 1.4], [0.0, 1.1, -0.1]),
        }
    }

    /// How many times the set's samples the Reference takes here. Where most light comes by bounces
    /// or from small lamps, four times, as a cave, still left grain that outweighed the faults of
    /// the picture beside it.
    pub(super) fn spp_factor(self) -> u32 {
        if self == Kind::RedWall { 4 } else { 16 }
    }

    /// The compass direction the noon sun is in, level, in scene axes: through the window of the
    /// room, onto the red wall from just behind the white one, through the upper window of the leak
    /// rooms.
    pub(super) fn sun_toward(self) -> [f64; 3] {
        match self {
            Kind::WindowRoom => [-1.0, 0.0, 0.25],
            Kind::RedWall => [-1.0, 0.0, -0.25],
            Kind::LeakRooms => [-1.0, 0.0, 0.1],
            Kind::LampHall | Kind::DarkCave | Kind::SplitRoom => [-0.6, 0.0, 0.8],
        }
    }
}

/// A scene's bricks and what is in it.
pub(super) struct Built {
    pub store: BrickStore,
    /// How many lamps were put in: what the tests count them against.
    #[cfg_attr(not(test), allow(dead_code))]
    pub lamps: u32,
}

/// The renderer's position, in Voxels, of scene `metres`.
pub(super) fn at(metres: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|a| f64::from(ORIGIN[a]) + metres[a] * VOXELS_PER_METRE)
}

/// The Material of this name in the game's own table.
pub(super) fn material(name: &str) -> Material {
    Material(
        MaterialTable::built_in()
            .by_name(name)
            .unwrap_or_else(|| panic!("the game has a Material {name:?}"))
            .id,
    )
}

/// Writes boxes of Voxels into a store, in Voxels from [`ORIGIN`].
struct Builder {
    store: BrickStore,
    lamps: u32,
}

impl Builder {
    /// Sets every Voxel of `x`, `y`, `z` to `voxel`: whole bricks at once where the box holds
    /// them.
    fn fill(&mut self, x: [i32; 2], y: [i32; 2], z: [i32; 2], voxel: Option<&str>) {
        let voxel = voxel.map(material);
        let size = BRICK_SIZE;
        let box_: [[i32; 2]; 3] = std::array::from_fn(|a| {
            let [low, high] = [x, y, z][a];
            [low + ORIGIN[a], high + ORIGIN[a]]
        });
        let bricks = box_.map(|[low, high]| low.div_euclid(size)..(high - 1).div_euclid(size) + 1);
        for bz in bricks[2].clone() {
            for by in bricks[1].clone() {
                for bx in bricks[0].clone() {
                    let brick = [bx, by, bz];
                    let overlap: [[i32; 2]; 3] = std::array::from_fn(|a| {
                        [
                            box_[a][0].max(brick[a] * size),
                            box_[a][1].min((brick[a] + 1) * size),
                        ]
                    });
                    if overlap.iter().all(|[low, high]| high - low == size) {
                        match voxel {
                            Some(m) => self.store.insert(BrickCoord(brick), Brick::solid(m)),
                            None => {
                                self.store.remove(BrickCoord(brick));
                            }
                        }
                        continue;
                    }
                    for vz in overlap[2][0]..overlap[2][1] {
                        for vy in overlap[1][0]..overlap[1][1] {
                            for vx in overlap[0][0]..overlap[0][1] {
                                self.store.set(VoxelCoord([vx, vy, vz]), voxel);
                            }
                        }
                    }
                }
            }
        }
    }

    fn solid(&mut self, x: [i32; 2], y: [i32; 2], z: [i32; 2], name: &str) {
        self.fill(x, y, z, Some(name));
    }

    fn air(&mut self, x: [i32; 2], y: [i32; 2], z: [i32; 2]) {
        self.fill(x, y, z, None);
    }

    /// A lamp whose lowest corner is at `corner`.
    fn lamp(&mut self, corner: [i32; 3]) {
        let [x, y, z] = corner;
        self.solid([x, x + LAMP], [y, y + LAMP], [z, z + LAMP], "warm light");
        self.lamps += 1;
    }

    /// A closed box of walls `wall` thick about the hollow `x`, `y`, `z`, with a floor and a
    /// ceiling of their own Materials.
    fn room(&mut self, [x, y, z]: [[i32; 2]; 3], wall: i32, [walls, floor, ceiling]: [&str; 3]) {
        let outer = |[low, high]: [i32; 2]| [low - wall, high + wall];
        self.solid(outer(x), y, outer(z), walls);
        self.solid(outer(x), [y[0] - 2, y[0]], outer(z), floor);
        self.solid(outer(x), [y[1], y[1] + wall], outer(z), ceiling);
        self.air(x, y, z);
    }
}

/// The scene of `kind`.
pub(super) fn build(kind: Kind) -> Built {
    let mut b = Builder {
        store: BrickStore::new(),
        lamps: 0,
    };
    b.solid([-MEADOW, MEADOW], [-8, 0], [-MEADOW, MEADOW], "grassy soil");
    match kind {
        Kind::WindowRoom => window_room(&mut b),
        Kind::RedWall => red_wall(&mut b),
        Kind::LeakRooms => leak_rooms(&mut b),
        Kind::LampHall => lamp_hall(&mut b),
        Kind::DarkCave => dark_cave(&mut b),
        Kind::SplitRoom => split_room(&mut b),
    }
    Built {
        store: b.store,
        lamps: b.lamps,
    }
}

/// 6 × 3 × 5 m inside, a 1.5 × 1.2 m window in the left wall, four lamps on the walls, a table,
/// a rug and two blocks.
fn window_room(b: &mut Builder) {
    b.room(
        [[-60, 60], [0, 60], [-50, 50]],
        4,
        ["stone bricks", "planks", "dark planks"],
    );
    // The window, with a wooden cross in it.
    b.air([-64, -60], [20, 44], [-15, 15]);
    b.solid([-63, -61], [20, 44], [-1, 1], "wood");
    b.solid([-63, -61], [31, 33], [-15, 15], "wood");
    // Beams under the ceiling.
    for x in [-32, 0, 32] {
        b.solid([x - 2, x + 2], [57, 60], [-50, 50], "bark");
    }
    for corner in [[-40, 36, -50], [24, 36, -50], [-60, 36, -38], [-60, 36, 30]] {
        b.lamp(corner);
    }
    b.solid([-26, 26], [-2, 0], [-24, 18], "red cloth");
    b.solid([-18, 14], [14, 16], [-14, 6], "wood");
    for (x, z) in [(-17, -13), (11, -13), (-17, 3), (11, 3)] {
        b.solid([x, x + 2], [0, 14], [z, z + 2], "wood");
    }
    b.solid([-8, 0], [16, 22], [-8, 0], "white cloth");
    b.solid([36, 48], [0, 12], [-44, -32], "marble");
    b.solid([-52, -42], [0, 10], [-44, -34], "steel");
    b.solid([-22, 10], [30, 32], [-50, -44], "wood");
}

/// A white wall that faces the camera and a red wall at its right end that faces the white one's
/// ground, on a yard of dark stone. The sun is on the red wall but not on the face of the white
/// wall, where it would drown the red light that bounces there, as a pale yard would.
fn red_wall(b: &mut Builder) {
    b.solid([-70, 46], [-2, 0], [-6, 110], "basalt");
    b.solid([-60, 40], [0, 50], [-6, 0], "white cloth");
    b.solid([40, 46], [0, 50], [-6, 80], "red cloth");
    b.solid([-60, 40], [50, 52], [-7, 1], "stone bricks");
    b.solid([39, 47], [50, 52], [1, 80], "stone bricks");
    // Something white in the corner, that the red has two faces to reach.
    b.solid([20, 32], [0, 12], [10, 22], "white cloth");
    b.solid([-34, -24], [0, 10], [16, 26], "white cloth");
}

/// Two rooms of 5 × 2.4 × 4 m, one on the other, with a floor one Voxel thick between. The upper
/// one has four lamps and a window to the noon sun, whose patch lies on the thin floor above what
/// the camera sees. The lower one is closed: its only light is one lamp low behind the camera, so
/// that the steps in its far left corner and the block throw shadows that only bounces light.
/// Sunlight is far brighter than that lamp, so that any of it that leaks through the floor shows.
fn leak_rooms(b: &mut Builder) {
    b.solid([-54, 54], [0, 101], [-44, 44], "stone bricks");
    b.air([-50, 50], [0, 48], [-40, 40]);
    b.air([-50, 50], [49, 97], [-40, 40]);
    b.solid([-50, 50], [48, 49], [-40, 40], "planks");
    b.solid([-54, 54], [-2, 0], [-44, 44], "planks");
    // Two steps, 25 cm each.
    b.solid([-50, -16], [0, 5], [-40, 12], "concrete");
    b.solid([-50, -30], [5, 10], [-40, -4], "concrete");
    b.solid([6, 16], [0, 10], [-40, -30], "white cloth");
    for (x, z) in [(-50, -40), (46, -40), (-50, 36), (46, 36)] {
        b.lamp([x, 85, z]);
    }
    // The lamp of the dim room, low behind the camera.
    b.lamp([44, 8, 30]);
    // The window upstairs.
    b.air([-54, -50], [62, 84], [-14, 14]);
}

/// 12 × 4 × 30 m, pillars every 5 m, and 300 lamps: 150 under the ceiling and 75 on each side
/// wall.
fn lamp_hall(b: &mut Builder) {
    b.room(
        [[-120, 120], [0, 80], [-600, 0]],
        4,
        ["stone bricks", "planks", "dark planks"],
    );
    for row in 1..6 {
        let z = -row * 100;
        for x in [-66, 58] {
            b.solid([x, x + 8], [0, 80], [z, z + 8], "clay bricks");
        }
    }
    for x in [-94, -48, -2, 44, 90] {
        for i in 0..30 {
            b.lamp([x, 80 - LAMP, -14 - 20 * i]);
        }
    }
    for x in [-120, 120 - LAMP] {
        for y in [14, 34, 54] {
            for i in 0..25 {
                b.lamp([x, y, -16 - 23 * i]);
            }
        }
    }
}

/// A hollow of uneven rock, about 7 × 3 × 7 m, with a flat floor and no way out.
fn dark_cave(b: &mut Builder) {
    b.solid([-96, 96], [-8, 88], [-96, 96], "rock");
    let mut z = -72;
    while z < 72 {
        let mut x = -72;
        while x < 72 {
            // Columns of air, 2 Voxels square, under an uneven vault.
            let (fx, fz) = (f64::from(x + 1), f64::from(z + 1));
            let wobble =
                (fx * 0.17).sin() * (fz * 0.13).sin() + 0.6 * (fx * 0.06 + fz * 0.09).cos();
            let r2 = (fx / 68.0).powi(2) + (fz / 64.0).powi(2) + 0.09 * wobble;
            if r2 < 1.0 {
                let roof = (62.0 * (1.0 - r2).sqrt() + 5.0 * wobble).round() as i32;
                if roof > 0 {
                    b.air([x, x + 2], [0, roof], [z, z + 2]);
                }
            }
            x += 2;
        }
        z += 2;
    }
    // Fallen stones, for a lamp to throw shadows from.
    b.solid([-24, -14], [0, 7], [-30, -20], "rock");
    b.solid([12, 18], [0, 12], [-36, -30], "rock");
    b.solid([-36, -30], [0, 5], [10, 18], "rock");
}

/// 8 × 3 × 5 m in two halves with a wall 20 cm thick between: the right half has four lamps, the
/// left half, where the camera is, has none.
fn split_room(b: &mut Builder) {
    b.room(
        [[-80, 80], [0, 60], [-50, 50]],
        4,
        ["stone bricks", "planks", "dark planks"],
    );
    b.solid([-2, 2], [0, 60], [-50, 50], "clay bricks");
    for corner in [[20, 50, -40], [56, 50, -40], [20, 50, 30], [56, 50, 30]] {
        b.lamp(corner);
    }
    b.solid([-44, -32], [0, 12], [-30, -18], "white cloth");
    b.solid([-26, -16], [0, 10], [18, 28], "marble");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn voxel(store: &BrickStore, v: [i32; 3]) -> Option<Material> {
        let at = VoxelCoord(std::array::from_fn(|a| v[a] + ORIGIN[a]));
        store.brick(at.brick())?.get(at.local())
    }

    fn lamp_voxels(store: &BrickStore) -> u64 {
        let lamp = material("warm light");
        let mut counts = std::collections::BTreeMap::new();
        for coord in store.sorted_coords() {
            let brick = store.brick(coord).expect("a held brick");
            brick.count_materials(&[u64::MAX; 8], &mut counts);
        }
        counts.get(&lamp).copied().unwrap_or(0)
    }

    #[test]
    fn every_scene_has_the_lamps_it_says_and_a_camera_in_air_that_faces_its_subject() {
        for (kind, lamps) in [
            (Kind::WindowRoom, 4),
            (Kind::RedWall, 0),
            (Kind::LeakRooms, 5),
            (Kind::LampHall, 300),
            (Kind::DarkCave, 0),
            (Kind::SplitRoom, 4),
        ] {
            let built = build(kind);
            assert_eq!(built.lamps, lamps, "{kind:?}");
            // Lamps that did not overlap.
            assert_eq!(
                lamp_voxels(&built.store),
                u64::from(lamps) * (LAMP.pow(3) as u64),
                "{kind:?}"
            );
            let (from, to) = kind.view();
            let local = |p: [f64; 3]| p.map(|c| (c * VOXELS_PER_METRE).floor() as i32);
            assert_eq!(voxel(&built.store, local(from)), None, "{kind:?}: camera");
            // The way to the subject is not blocked within the first metre, and ends in
            // something.
            let steps = 2000;
            let mut first = None;
            for i in 1..steps * 2 {
                let t = f64::from(i) / f64::from(steps);
                let p = std::array::from_fn(|a| from[a] + (to[a] - from[a]) * t);
                if voxel(&built.store, local(p)).is_some() {
                    first = Some(t);
                    break;
                }
            }
            let length = (0..3)
                .map(|a| (to[a] - from[a]).powi(2))
                .sum::<f64>()
                .sqrt();
            if let Some(t) = first {
                assert!(t * length > 1.0, "{kind:?}: a wall {} m ahead", t * length);
            } else {
                assert_eq!(kind, Kind::LampHall, "{kind:?}: looks at nothing");
            }
        }
    }

    #[test]
    fn the_window_is_open_and_the_thin_floor_is_one_voxel_thick() {
        let room = build(Kind::WindowRoom);
        for x in -64..-60 {
            assert_eq!(voxel(&room.store, [x, 25, -8]), None, "the window");
            assert!(voxel(&room.store, [x, 25, -30]).is_some(), "the wall");
        }
        let rooms = build(Kind::LeakRooms);
        for (x, z) in [(0, 0), (-40, 20), (40, -30)] {
            assert_eq!(voxel(&rooms.store, [x, 47, z]), None);
            assert!(voxel(&rooms.store, [x, 48, z]).is_some());
            assert_eq!(voxel(&rooms.store, [x, 49, z]), None);
        }
        // The dim room is closed on every side.
        for v in [
            [52, 10, 0],
            [-52, 10, 0],
            [0, 10, 42],
            [0, 10, -42],
            [-36, 10, 42],
        ] {
            assert!(voxel(&rooms.store, v).is_some(), "{v:?}");
        }
        let cave = build(Kind::DarkCave);
        assert_eq!(voxel(&cave.store, [0, 20, 0]), None);
        for v in [[0, 80, 0], [90, 20, 0], [0, 20, 90], [0, -4, 0]] {
            assert!(voxel(&cave.store, v).is_some(), "{v:?}");
        }
    }

    #[test]
    fn a_scene_is_the_same_every_time() {
        for kind in Kind::ALL {
            assert_eq!(
                build(kind).store.content_hash(),
                build(kind).store.content_hash()
            );
        }
    }
}
