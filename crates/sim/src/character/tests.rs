//! The controller on small synthetic Planets: a sphere of Voxels with boxes on it, so that each
//! test sets up exactly the step, wall or ceiling it is about, in the frame of the spot on the
//! sphere it is run at (the poles, a cube-face edge and a cube corner among them, where the
//! capsule's radial up is farthest from the Voxel grid's axes).

use planet_gen::planet::tangents;

use super::*;

/// The size of `metres`, in Voxels. The scenes below are set up in metres, as the movement is.
fn v(metres: f64) -> f64 {
    metres * VOXELS_PER_METRE
}

/// Radius of the test Planet, in Voxels: 200 m.
const RADIUS: f64 = 200.0 * VOXELS_PER_METRE;

/// Where on the sphere the tests are run: directions from the centre. The first six are the
/// axes (the poles of each); the others are on the edges between cube faces, at a corner, and
/// at no particular place.
const SITES: [[f64; 3]; 11] = [
    [1.0, 0.0, 0.0],
    [-1.0, 0.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, -1.0, 0.0],
    [0.0, 0.0, 1.0],
    [0.0, 0.0, -1.0],
    [1.0, 1.0, 0.0],
    [-1.0, 0.0, 1.0],
    [0.0, 1.0, -1.0],
    [1.0, 1.0, 1.0],
    [-0.3, 0.8, 0.5],
];

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let length = dot(v, v).sqrt();
    v.map(|c| c / length)
}

/// A box of Voxels, in a site's frame: `s` along the way ahead, `t` across, `h` Voxels above
/// the sphere.
#[derive(Clone, Copy)]
struct Block {
    s: (f64, f64),
    t: (f64, f64),
    h: (f64, f64),
    /// What the box is made of. Boxes are laid in the order they were added: a later one covers an
    /// earlier one, and the ground below the sphere's surface.
    kind: Cell,
}

/// A spot on the test Planet, with what is built there. It is the Planet's occupancy: ground
/// below the sphere's surface, the blocks, and optionally space that is not loaded.
struct Site {
    origin: [f64; 3],
    up: [f64; 3],
    ahead: [f64; 3],
    aside: [f64; 3],
    blocks: Vec<Block>,
    /// Voxels at or beyond this `s` are unloaded.
    unloaded_from: Option<f64>,
    /// Voxels below this `h` are unloaded instead of ground.
    unloaded_below: Option<f64>,
    /// Where the ground rises: from `s` at a slope (rise over run), up to a height.
    ramp: Option<(f64, f64, f64)>,
}

const EVERYWHERE: (f64, f64) = (-1e6, 1e6);

impl Site {
    fn at(direction: [f64; 3]) -> Self {
        let up = unit(direction);
        let (ahead, aside) = tangents(up);
        Self {
            origin: up.map(|c| c * RADIUS),
            up,
            ahead,
            aside,
            blocks: Vec::new(),
            unloaded_from: None,
            unloaded_below: None,
            ramp: None,
        }
    }

    fn with(self, s: (f64, f64), t: (f64, f64), h: (f64, f64)) -> Self {
        self.made_of(Cell::Solid, s, t, h)
    }

    /// Water in the box.
    fn water(self, s: (f64, f64), t: (f64, f64), h: (f64, f64)) -> Self {
        self.made_of(Cell::Water, s, t, h)
    }

    fn made_of(mut self, kind: Cell, s: (f64, f64), t: (f64, f64), h: (f64, f64)) -> Self {
        self.blocks.push(Block { s, t, h, kind });
        self
    }

    /// A ramp that rises at `degrees` from the horizontal from `s = from`, for `length` Voxels
    /// along the ground, and is level at its top for as far as there is room.
    // The slope of a test scene, not of the sim: it need not be the same on every machine.
    #[allow(clippy::disallowed_methods)]
    fn ramp(mut self, degrees: f64, from: f64, length: f64) -> Self {
        let slope = degrees.to_radians().tan();
        self.ramp = Some((from, slope, length * slope));
        self
    }

    /// `(s, t, h)` of a point.
    fn frame(&self, p: [f64; 3]) -> [f64; 3] {
        let d = [0, 1, 2].map(|a| p[a] - self.origin[a]);
        [
            dot(d, self.ahead),
            dot(d, self.aside),
            dot(p, p).sqrt() - RADIUS,
        ]
    }

    /// The point `(s, t, h)` of this site.
    fn point(&self, s: f64, t: f64, h: f64) -> [f64; 3] {
        let flat: [f64; 3] =
            std::array::from_fn(|a| self.origin[a] + self.ahead[a] * s + self.aside[a] * t);
        let up = unit(flat);
        // Out along the radial up from the ground at the foot of (s, t).
        up.map(|c| c * (RADIUS + h))
    }

    fn input(&self) -> MoveInput {
        MoveInput {
            heading: self.ahead,
            ..MoveInput::default()
        }
    }

    fn walk(&self) -> MoveInput {
        MoveInput {
            forward: 1,
            ..self.input()
        }
    }
}

impl Occupancy for Site {
    fn cell(&self, voxel: VoxelCoord) -> Cell {
        let centre = voxel.0.map(|c| f64::from(c) + 0.5);
        let [s, t, h] = self.frame(centre);
        if self.unloaded_from.is_some_and(|from| s >= from) {
            return Cell::Unloaded;
        }
        let inside = |v: f64, (lo, hi): (f64, f64)| lo <= v && v <= hi;
        // The last box that holds the Voxel says what it is, before the ground does.
        if let Some(block) = self
            .blocks
            .iter()
            .rev()
            .find(|b| inside(s, b.s) && inside(t, b.t) && inside(h, b.h))
        {
            return block.kind;
        }
        let ground = self.ramp.map_or(0.0, |(from, slope, top)| {
            ((s - from) * slope).clamp(0.0, top)
        });
        if h <= ground {
            return if self.unloaded_below.is_some_and(|below| h < below) {
                Cell::Unloaded
            } else {
                Cell::Solid
            };
        }
        Cell::Air
    }
}

/// A character set down just above the ground at `(s, t)` of the site, settled onto it.
fn standing(site: &Site, s: f64, t: f64) -> Character {
    standing_as(Movement::default(), site, s, t)
}

/// The same, for a character with another `movement`.
fn standing_as(movement: Movement, site: &Site, s: f64, t: f64) -> Character {
    let mut c = Character::spawn(movement, site.point(s, t, v(0.6)), None);
    for _ in 0..120 {
        c.tick(site, &site.input());
    }
    assert!(c.state().grounded, "did not land from 60 cm up");
    c
}

/// A character that cannot take hold of a wall (it never has the stamina to start), for the scenes
/// that are about what stops a walker and not about climbing.
fn no_grip() -> Movement {
    Movement {
        climb_start_stamina: 2.0,
        ..Movement::default()
    }
}

fn feet(c: &Character, site: &Site) -> [f64; 3] {
    site.frame(c.state().position)
}

fn run(c: &mut Character, site: &Site, input: &MoveInput, ticks: usize) {
    for _ in 0..ticks {
        c.tick(site, input);
    }
}

fn speed(c: &Character) -> f64 {
    dot(c.state().velocity, c.state().velocity).sqrt()
}

#[test]
fn a_character_set_down_stands_on_the_ground_and_stays_there() {
    for direction in SITES {
        let site = Site::at(direction);
        let mut c = standing(&site, 0.0, 0.0);
        let before = c.state().position;
        let [_, _, h] = feet(&c, &site);
        // The capsule rests on Voxel tops of a staircase of a surface, within a Voxel of it.
        assert!(
            h.abs() < 1.5,
            "{direction:?}: feet {h} Voxels above the sphere"
        );
        run(&mut c, &site, &site.input(), 180);
        let after = c.state().position;
        let drift = (0..3)
            .map(|a| (after[a] - before[a]) * (after[a] - before[a]))
            .sum::<f64>();
        assert!(
            drift.sqrt() < v(0.005),
            "{direction:?}: drifted {}",
            drift.sqrt()
        );
        assert!(c.state().grounded && speed(&c) < v(0.05), "{direction:?}");
    }
}

#[test]
fn walk_run_and_crouch_go_at_their_speeds_in_metres_per_second() {
    for direction in SITES {
        let site = Site::at(direction);
        for (name, run_key, crouch_key, metres) in [
            ("walk", false, false, 4.5),
            ("run", true, false, 7.0),
            ("crouch", false, true, 2.0),
        ] {
            let mut c = standing(&site, 0.0, 0.0);
            let input = MoveInput {
                run: run_key,
                crouch: crouch_key,
                ..site.walk()
            };
            // Settles into the crouch first, then times one second.
            run(&mut c, &site, &input, 3);
            let start = feet(&c, &site);
            run(&mut c, &site, &input, 60);
            let end = feet(&c, &site);
            let went = end[0] - start[0];
            let wanted = v(metres);
            assert!(
                (wanted * 0.95..=wanted * 1.01).contains(&went),
                "{direction:?} {name}: {went} Voxels in a second, wanted {wanted}"
            );
            assert!(c.state().grounded, "{direction:?} {name}");
        }
    }
}

#[test]
fn it_walks_up_onto_a_40_cm_step() {
    for direction in SITES {
        let site = Site::at(direction).with((v(10.0), 1e6), EVERYWHERE, (0.0, v(0.4)));
        let mut c = standing(&site, 0.0, 0.0);
        run(&mut c, &site, &site.walk(), 360);
        let [s, t, h] = feet(&c, &site);
        assert!(s > v(20.0), "{direction:?}: only got to s = {s}");
        assert!(t.abs() < v(0.1), "{direction:?}: strayed to t = {t}");
        assert!(
            (v(0.3)..=v(0.5)).contains(&h) && c.state().grounded,
            "{direction:?}: standing {h} up"
        );
    }
}

#[test]
fn it_stops_at_a_60_cm_wall() {
    for direction in SITES {
        let site = Site::at(direction).with((v(10.0), v(13.0)), EVERYWHERE, (0.0, v(0.6)));
        let mut c = standing_as(no_grip(), &site, 0.0, 0.0);
        let mut furthest = f64::MIN;
        for _ in 0..480 {
            c.tick(&site, &site.walk());
            furthest = furthest.max(feet(&c, &site)[0]);
        }
        let [s, _, h] = feet(&c, &site);
        // Its axis stops a radius (30 cm) short of the wall.
        assert!(
            (v(9.5)..=v(9.73)).contains(&furthest) && (s - furthest).abs() < v(0.05),
            "{direction:?}: stopped at s = {s} (furthest {furthest}), wall at 10 m"
        );
        assert!(h < v(0.2), "{direction:?}: climbed to {h}");
    }
}

#[test]
fn a_jump_goes_about_1_2_metres_up_and_comes_back_down() {
    for direction in SITES {
        let site = Site::at(direction);
        let mut c = standing(&site, 0.0, 0.0);
        let start = feet(&c, &site)[2];
        let jump = MoveInput {
            jump: true,
            ..site.input()
        };
        c.tick(&site, &jump);
        let mut apex = f64::MIN;
        let mut airborne = 0;
        for _ in 0..120 {
            c.tick(&site, &site.input());
            apex = apex.max(feet(&c, &site)[2] - start);
            airborne += usize::from(!c.state().grounded);
        }
        assert!(
            (v(1.1)..=v(1.3)).contains(&apex),
            "{direction:?}: jumped {apex} Voxels, wanted {}",
            v(1.2)
        );
        // Up and down again is 2 * sqrt(2 * 1.2 / 9.8) = 0.99 s.
        assert!((55..=65).contains(&airborne), "{direction:?}: {airborne}");
        assert!(c.state().grounded);
    }
}

#[test]
fn a_held_jump_does_not_bounce_it_in_the_air() {
    let site = Site::at(SITES[0]);
    let mut c = standing(&site, 0.0, 0.0);
    let start = feet(&c, &site)[2];
    let jump = MoveInput {
        jump: true,
        ..site.input()
    };
    let mut apex = f64::MIN;
    for _ in 0..30 {
        c.tick(&site, &jump);
        apex = apex.max(feet(&c, &site)[2] - start);
    }
    assert!(apex < v(1.3), "{apex}");
}

/// A low ceiling, 1.5 m up, over `s` from 10 m to 30 m: a tunnel with no walls.
fn tunnel(direction: [f64; 3]) -> Site {
    Site::at(direction).with((v(10.0), v(30.0)), EVERYWHERE, (v(1.5), v(4.0)))
}

#[test]
fn standing_it_cannot_go_under_a_1_5_metre_ceiling_and_crouching_it_can() {
    for direction in SITES {
        let site = tunnel(direction);

        let mut c = standing_as(no_grip(), &site, 0.0, 0.0);
        run(&mut c, &site, &site.walk(), 300);
        let [s, ..] = feet(&c, &site);
        assert!(s < v(9.75), "{direction:?}: walked under it, to s = {s}");

        let mut c = standing_as(no_grip(), &site, 0.0, 0.0);
        let crouch = MoveInput {
            crouch: true,
            ..site.walk()
        };
        // 8 s at 2 m/s is 16 m.
        run(&mut c, &site, &crouch, 480);
        let [s, ..] = feet(&c, &site);
        assert!(
            s > v(15.0) && c.state().crouching,
            "{direction:?}: crouched to s = {s}"
        );

        // Letting go of crouch under it does not stand up into the ceiling.
        run(&mut c, &site, &site.input(), 30);
        assert!(c.state().crouching, "{direction:?}: stood up under it");

        // Out of the other end it can (still at the crouch's pace until it has).
        let on = MoveInput {
            crouch: false,
            ..site.walk()
        };
        run(&mut c, &site, &on, 720);
        let [s, ..] = feet(&c, &site);
        assert!(
            s > v(32.0) && !c.state().crouching,
            "{direction:?}: s = {s}"
        );
    }
}

#[test]
fn a_one_voxel_wall_is_never_gone_through_at_run_speed_whatever_the_frame_time() {
    for direction in SITES {
        // The wall is one Voxel thick, whatever a Voxel measures, at 100 Voxels.
        let site = Site::at(direction).with((100.0, 101.0), EVERYWHERE, (0.0, v(4.0)));
        let run_at = MoveInput {
            run: true,
            ..site.walk()
        };
        // The capsule's axis stops a radius short of the wall.
        let stops = 100.0 - Movement::default().radius;
        for dt in [1.0 / 60.0, 0.1, 0.25] {
            let mut c = standing_as(no_grip(), &site, 0.0, 0.0);
            let mut furthest = f64::MIN;
            // 6 s: a run covers 42 m, many times the way to the wall.
            for _ in 0..(6.0 / dt) as usize {
                c.step(&site, &run_at, dt);
                furthest = furthest.max(feet(&c, &site)[0]);
            }
            assert!(
                furthest < stops + v(0.05) && furthest > stops - 3.0,
                "{direction:?} at {dt} s a frame: got to s = {furthest}, wall at 100"
            );
        }
    }
}

#[test]
fn a_thin_floor_stops_a_fall_at_terminal_speed() {
    for direction in SITES {
        // A one-Voxel-thick platform 30 m up, over wide ground that is not solid below it.
        let (top, thick) = (v(30.0), 1.0);
        let site = Site::at(direction).with(EVERYWHERE, EVERYWHERE, (top, top + thick));
        for dt in [1.0 / 60.0, 0.25] {
            let mut c = Character::spawn(Movement::default(), site.point(0.0, 0.0, v(33.0)), None);
            for _ in 0..(3.0 / dt) as usize {
                c.step(&site, &site.input(), dt);
            }
            let [_, _, h] = feet(&c, &site);
            assert!(
                (top + 0.5..=top + 4.0).contains(&h) && c.state().grounded,
                "{direction:?} at {dt} s a frame: at h = {h}"
            );
        }
    }
}

#[test]
fn it_slides_along_a_wall_it_walks_at_slantwise() {
    for direction in SITES {
        let site = Site::at(direction).with((v(10.0), v(13.0)), EVERYWHERE, (0.0, v(3.0)));
        let mut c = standing_as(no_grip(), &site, v(9.0), 0.0);
        let slant = MoveInput {
            right: 1,
            ..site.walk()
        };
        run(&mut c, &site, &slant, 120);
        let [s, t, _] = feet(&c, &site);
        assert!(s < v(9.75), "{direction:?}: through the wall, s = {s}");
        // Two seconds along the wall at the walk's 4.5 m/s, less the part of it into the wall.
        assert!(t > v(4.0), "{direction:?}: slid only to t = {t}");
    }
}

#[test]
fn unloaded_space_is_solid_so_it_stops_at_the_edge_instead_of_falling() {
    for direction in SITES {
        let mut site = Site::at(direction);
        site.unloaded_from = Some(v(10.0));
        let mut c = standing(&site, 0.0, 0.0);
        run(&mut c, &site, &site.walk(), 360);
        let [s, _, h] = feet(&c, &site);
        assert!(
            (v(9.5)..v(9.75)).contains(&s) && h.abs() < 1.5 && c.state().grounded,
            "{direction:?}: s = {s}, h = {h}"
        );
    }
}

#[test]
fn it_stands_on_ground_that_is_not_loaded_instead_of_falling_through() {
    for direction in SITES {
        let mut site = Site::at(direction);
        // All of the ground is missing.
        site.unloaded_below = Some(1e9);
        let c = standing(&site, 0.0, 0.0);
        let [_, _, h] = feet(&c, &site);
        assert!(h.abs() < 1.5, "{direction:?}: at {h}");
    }
}

#[test]
fn a_character_set_down_inside_the_ground_is_lifted_out_of_it() {
    for direction in SITES {
        let site = Site::at(direction);
        let mut c = Character::spawn(Movement::default(), site.point(0.0, 0.0, v(-1.2)), None);
        run(&mut c, &site, &site.input(), 120);
        let [_, _, h] = feet(&c, &site);
        assert!(c.state().grounded && h.abs() < 1.5, "{direction:?}: at {h}");
    }
}

#[test]
fn it_is_stopped_at_the_end_of_its_leash() {
    for direction in SITES {
        let site = Site::at(direction);
        let leash = Leash {
            centre: site.origin,
            radius: v(5.0),
        };
        let mut c = Character::spawn(
            Movement::default(),
            site.point(0.0, 0.0, v(0.6)),
            Some(leash),
        );
        run(&mut c, &site, &site.walk(), 360);
        let [s, t, h] = feet(&c, &site);
        let from_centre = (s * s + t * t + h * h).sqrt();
        // The wall is a ball, so the head, 1.8 m up, meets it before the feet do: the capsule
        // (radius 30 cm) stops where its top sphere, 1.5 m up, is 30 cm inside the ball. The feet
        // are then sqrt(4.7 * 4.7 - 1.5 * 1.5) = 4.45 m from the centre, less the controller's
        // tolerance.
        assert!(
            (v(4.3)..=v(4.46)).contains(&from_centre),
            "{direction:?}: stopped {from_centre} from the centre, leash 5 m"
        );
    }
}

#[test]
fn input_that_is_not_a_direction_moves_nowhere_and_makes_no_nan() {
    let site = Site::at(SITES[3]);
    for heading in [
        [0.0; 3],
        [f64::NAN, 0.0, 1.0],
        [f64::INFINITY, 0.0, 0.0],
        site.up,
    ] {
        let mut c = standing(&site, 0.0, 0.0);
        let before = c.state().position;
        let input = MoveInput {
            forward: 100,
            right: -100,
            heading,
            ..MoveInput::default()
        };
        run(&mut c, &site, &input, 30);
        let after = c.state().position;
        assert!(after.iter().all(|p| p.is_finite()), "{heading:?}");
        let moved = (0..3)
            .map(|a| (after[a] - before[a]) * (after[a] - before[a]))
            .sum::<f64>();
        assert!(moved.sqrt() < 0.1, "{heading:?}: moved {}", moved.sqrt());
    }
}

#[test]
fn the_eyes_are_above_the_feet_along_the_radial_up_standing_and_lower_crouching() {
    for direction in SITES {
        let site = Site::at(direction);
        let mut c = standing(&site, 0.0, 0.0);
        let rise = |c: &Character| dot(c.eye(), site.up) - dot(c.state().position, site.up);
        assert!((rise(&c) - v(1.6)).abs() < 1e-6, "{direction:?}");
        let crouch = MoveInput {
            crouch: true,
            ..site.input()
        };
        run(&mut c, &site, &crouch, 2);
        assert!((rise(&c) - v(1.0)).abs() < 1e-6, "{direction:?}");
    }
}

#[test]
fn the_same_inputs_give_the_same_bits() {
    let site = Site::at(SITES[9]).with((100.0, 130.0), EVERYWHERE, (0.0, 4.0));
    let script = |c: &mut Character| {
        for i in 0..400usize {
            let input = MoveInput {
                forward: 1,
                right: [0, 1, 0, -1][i / 50 % 4],
                jump: i % 97 == 0,
                run: i % 200 > 100,
                crouch: i % 150 > 120,
                ..site.input()
            };
            c.step(&site, &input, if i % 3 == 0 { 0.05 } else { TICK_DT });
        }
    };
    let (mut a, mut b) = (standing(&site, 0.0, 0.0), standing(&site, 0.0, 0.0));
    script(&mut a);
    script(&mut b);
    assert!(a.state().identical(b.state()));
    assert!(!a.state().identical(standing(&site, 0.0, 0.0).state()));
}

#[test]
fn the_sim_path_uses_only_operations_that_are_exact_on_every_machine() {
    // IEEE-754 pins + - * / sqrt, floor, ceil, abs, min and max to one result. Transcendentals
    // and fused multiply-add are left to the platform's maths library or its hardware, so a
    // client and a server on different machines could disagree by a bit.
    const BANNED: [&str; 24] = [
        "sin",
        "cos",
        "tan",
        "asin",
        "acos",
        "atan",
        "atan2",
        "sinh",
        "cosh",
        "tanh",
        "exp",
        "exp2",
        "ln",
        "log",
        "log2",
        "log10",
        "powf",
        "powi",
        "cbrt",
        "hypot",
        "mul_add",
        "to_radians",
        "to_degrees",
        "sin_cos",
    ];
    for (file, source) in [
        ("character.rs", include_str!("../character.rs")),
        ("movement.rs", include_str!("../movement.rs")),
    ] {
        let code = source.split("#[cfg(test)]").next().unwrap();
        for (number, line) in code.lines().enumerate() {
            let line = line.split("//").next().unwrap();
            for banned in BANNED {
                let call = format!(".{banned}(");
                assert!(
                    !line.contains(&call),
                    "{file}:{}: {banned} is not exact across machines",
                    number + 1
                );
            }
        }
    }
}

/// Bricks held by coordinate, as the ground is: what is not held is unloaded.
struct BrickWorld(std::collections::BTreeMap<BrickCoord, brick_store::Brick>);

impl Occupancy for BrickWorld {
    fn cell(&self, voxel: VoxelCoord) -> Cell {
        match self.0.get(&voxel.brick()) {
            None => Cell::Unloaded,
            Some(brick) if brick.get(voxel.local()).is_some() => Cell::Solid,
            Some(_) => Cell::Air,
        }
    }

    fn content(&self, brick: BrickCoord) -> Content<'_> {
        match self.0.get(&brick).map(brick_store::Brick::view) {
            None | Some(brick_store::BrickView::Solid(_)) => Content::Solid,
            Some(brick_store::BrickView::Air) => Content::Air,
            Some(brick_store::BrickView::Mixed { occupancy, .. }) => Content::Mixed(occupancy),
        }
    }
}

/// The deepest contact as the controller found it before it asked for bricks (5b94335): every
/// Voxel of the capsule's bounds, one `cell` at a time, in the same order. Frozen here as the
/// reference that the brick-wise `contact` must equal to the bit.
#[allow(clippy::too_many_arguments)]
fn contact_per_voxel(
    world: &impl Occupancy,
    leash: Option<Leash>,
    r: f64,
    feet: [f64; 3],
    up: [f64; 3],
    height: f64,
    reach: f64,
    any: bool,
) -> Option<Contact> {
    let solid = |voxel: [i32; 3]| {
        if let Some(leash) = &leash {
            let centre = voxel.map(|c| f64::from(c) + 0.5);
            let from_centre = sub(centre, leash.centre);
            if dot(from_centre, from_centre) > leash.radius * leash.radius {
                return true;
            }
        }
        matches!(world.cell(VoxelCoord(voxel)), Cell::Solid | Cell::Unloaded)
    };
    let a = add(feet, scale(up, r));
    let b = add(feet, scale(up, height - r));
    let lo = [0, 1, 2].map(|k| (a[k].min(b[k]) - r).floor() as i32);
    let hi = [0, 1, 2].map(|k| (a[k].max(b[k]) + r).floor() as i32);
    let mut deepest: Option<Contact> = None;
    for x in lo[0]..=hi[0] {
        for y in lo[1]..=hi[1] {
            for z in lo[2]..=hi[2] {
                let voxel = [x, y, z];
                if !solid(voxel) {
                    continue;
                }
                let min = voxel.map(f64::from);
                let max = min.map(|c| c + 1.0);
                let (dist, p) = segment_to_box(a, b, min, max);
                if dist >= reach * reach {
                    continue;
                }
                if any {
                    return Some(Contact {
                        depth: 0.0,
                        normal: up,
                        point: p,
                        voxel,
                    });
                }
                let contact = if dist > 0.0 {
                    let length = dist.sqrt();
                    let point = nearest_in_box(p, min, max);
                    Contact {
                        depth: reach - length,
                        normal: scale(sub(p, point), 1.0 / length),
                        point,
                        voxel,
                    }
                } else {
                    Contact {
                        depth: r + 1.0,
                        normal: up,
                        point: p,
                        voxel,
                    }
                };
                if deepest.as_ref().is_none_or(|d| contact.depth > d.depth) {
                    deepest = Some(contact);
                }
            }
        }
    }
    deepest
}

/// A small deterministic generator (xorshift), so that the run is the same each time.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// In `[0, 1)`.
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn between(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }
}

#[test]
fn the_contact_found_brick_by_brick_is_the_one_found_voxel_by_voxel_to_the_bit() {
    use brick_store::{Brick, Material};

    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    let stone = Material(7);
    let r = Movement::default().radius;
    let mut compared = [0u32; 3];
    for _ in 0..24 {
        // A world of 4 x 4 x 4 bricks: air, solid, mixed at various densities, and some not held.
        let mut bricks = std::collections::BTreeMap::new();
        for x in -2..2 {
            for y in -2..2 {
                for z in -2..2 {
                    let brick = match random.next() % 16 {
                        0 => continue,
                        1..=8 => Brick::AIR,
                        9 => Brick::solid(stone),
                        kind => {
                            let density = [0.02, 0.1, 0.5][kind as usize % 3];
                            let mut brick = Brick::AIR;
                            for i in 0..512u32 {
                                if random.unit() < density {
                                    let local = [(i % 8) as u8, (i / 8 % 8) as u8, (i / 64) as u8];
                                    brick.set(local, Some(stone));
                                }
                            }
                            brick
                        }
                    };
                    bricks.insert(BrickCoord([x, y, z]), brick);
                }
            }
        }
        let world = BrickWorld(bricks);
        for _ in 0..400 {
            let up = [0, 1, 2].map(|_| random.between(-1.0, 1.0));
            let length = dot(up, up).sqrt();
            let up = up.map(|c| c / length);
            let mut feet = [0, 1, 2].map(|_| random.between(-8.0, 8.0));
            let leash = match random.next() % 4 {
                0 | 1 => None,
                // A wall that grazes the capsule: a sphere about a point some way off, whose
                // surface is within a few Voxels of the feet.
                2 => {
                    let away = [0, 1, 2].map(|_| random.between(-1.0, 1.0));
                    let away = away.map(|c| c / dot(away, away).sqrt() * random.between(8.0, 50.0));
                    Some(Leash {
                        centre: add(feet, away),
                        radius: (dot(away, away).sqrt() + random.between(-14.0, 14.0)).max(1.0),
                    })
                }
                // A wall that a Voxel's centre is on, or a hair either side of, with the capsule
                // beside that Voxel: the radius is the square root of a whole number of Voxels'
                // squares, less or more by nothing, 1/100 or 1/2.
                _ => {
                    // The corner of a brick that is farthest from the centre, which is what a
                    // brick is judged by.
                    let far = [0, 1, 2].map(|_| random.next() % 2 == 1);
                    let voxel = far.map(|far| {
                        let brick = (random.next() % 4) as f64 - 2.0;
                        brick * 8.0 + if far { 7.5 } else { 0.5 }
                    });
                    feet = voxel.map(|c| c + random.between(-4.0, 4.0));
                    let mut centre = voxel;
                    for k in 0..3 {
                        let by = (random.next() % 18) as f64 + 2.0;
                        centre[k] += if far[k] { -by } else { by };
                    }
                    let gap = sub(voxel, centre);
                    let offset = [0.0, 0.01, -0.01, 0.5, -0.5][random.next() as usize % 5];
                    Some(Leash {
                        centre,
                        radius: (dot(gap, gap) + offset).max(1.0).sqrt(),
                    })
                }
            };
            let height = [v(1.8), v(1.2)][random.next() as usize % 2];
            let reach = match random.next() % 4 {
                0 => r,
                1 => r - TOLERANCE,
                2 => r - STUCK,
                _ => random.between(0.5, r + 1.0),
            };
            for any in [false, true] {
                let capsule = Capsule {
                    world: &world,
                    leash,
                    radius: r,
                    reached: RefCell::new(Vec::new()),
                };
                let new = capsule.contact(feet, up, height, reach, any);
                let old = contact_per_voxel(&world, leash, r, feet, up, height, reach, any);
                match (&new, &old) {
                    (None, None) => compared[0] += 1,
                    (Some(new), Some(old)) => {
                        compared[1] += 1;
                        assert_eq!(new.depth.to_bits(), old.depth.to_bits());
                        for k in 0..3 {
                            assert_eq!(new.normal[k].to_bits(), old.normal[k].to_bits());
                            assert_eq!(new.point[k].to_bits(), old.point[k].to_bits());
                        }
                    }
                    _ => panic!(
                        "brick by brick {:?}, voxel by voxel {:?} at {feet:?}, up {up:?}, \
                         height {height}, reach {reach}, any {any}, leash {leash:?}",
                        new.as_ref().map(|c| (c.depth, c.normal)),
                        old.as_ref().map(|c| (c.depth, c.normal)),
                    ),
                }
                compared[2] += u32::from(leash.is_some());
            }
        }
    }
    // Both kinds of answer, and the leash, were exercised.
    assert!(
        compared[0] >= 10 && compared[1] > 1000 && compared[2] > 1000,
        "{compared:?}"
    );
}

// ---- Swimming, climbing and flying (#57) ----

fn mode(c: &Character) -> MoveMode {
    c.state().mode
}

/// Up and down, in metres, along the radial up of the character's site.
fn height_m(c: &Character, site: &Site) -> f64 {
    feet(c, site)[2] / VOXELS_PER_METRE
}

/// A pond 3 m deep from 10 m to 40 m ahead, its surface level with the ground.
fn pond(direction: [f64; 3]) -> Site {
    Site::at(direction).water((v(10.0), v(40.0)), EVERYWHERE, (v(-3.0), 0.0))
}

/// The sites that the heavier scenes are run at: two poles, an edge, a corner and an odd place.
const SOME_SITES: [usize; 5] = [0, 3, 6, 9, 10];

#[test]
fn water_does_not_stop_a_character_wading_and_swimming_starts_at_the_swim_depth() {
    for i in SOME_SITES {
        let site = Site::at(SITES[i]).water((v(10.0), v(40.0)), EVERYWHERE, (v(-0.5), 0.0));
        // A pond 50 cm deep over a floor: it is waded at the walking speed.
        let site = site.with((v(10.0), v(40.0)), EVERYWHERE, (v(-3.0), v(-0.5)));
        let mut c = standing(&site, 0.0, 0.0);
        run(&mut c, &site, &site.walk(), 120);
        let start = feet(&c, &site)[0];
        let mut in_water = false;
        for _ in 0..60 {
            c.tick(&site, &site.walk());
            in_water |= feet(&c, &site)[0] > v(10.5);
            assert_eq!(mode(&c), MoveMode::Walk, "site {i}");
        }
        let went = feet(&c, &site)[0] - start;
        // It waded into the pond (past its edge, at 10 m) and kept the walking speed.
        assert!(in_water && went > v(3.5), "site {i}: waded {went}");
        assert!(c.state().grounded, "site {i}");
    }
}

#[test]
fn it_swims_in_deep_water_at_3_m_s_floats_when_the_keys_are_let_go_and_swims_up_and_down() {
    for i in SOME_SITES {
        let site = pond(SITES[i]);
        let mut c = standing(&site, 0.0, 0.0);
        // Walks to the water and in until it is up to the swim depth.
        let mut ticks = 0;
        while mode(&c) != MoveMode::Swim {
            c.tick(&site, &site.walk());
            ticks += 1;
            assert!(
                ticks < 900,
                "site {i}: never swam, at {:?}",
                feet(&c, &site)
            );
        }
        // It enters from the surface, at the spot where the water reaches a metre up the body.
        assert!(!c.state().grounded && !c.state().crouching);
        // Swims forward, level with the view: 3 m/s.
        run(&mut c, &site, &site.walk(), 20);
        let start = feet(&c, &site);
        run(&mut c, &site, &site.walk(), 60);
        let end = feet(&c, &site);
        let went = end[0] - start[0];
        assert!(
            (v(2.85)..=v(3.02)).contains(&went),
            "site {i}: {} m in a second",
            went / VOXELS_PER_METRE
        );
        assert_eq!(mode(&c), MoveMode::Swim);
        // Keys let go: it stops within half a second and stays where it is (no sinking).
        run(&mut c, &site, &site.input(), 30);
        assert!(
            speed(&c) < v(0.01),
            "site {i}: still going at {}",
            speed(&c)
        );
        let at = height_m(&c, &site);
        run(&mut c, &site, &site.input(), 60);
        assert!((height_m(&c, &site) - at).abs() < 0.01, "site {i}: it sank");
        // Down with crouch at 3 m/s, to the floor.
        let down = MoveInput {
            crouch: true,
            ..site.input()
        };
        let before = height_m(&c, &site);
        run(&mut c, &site, &down, 30);
        let sank = before - height_m(&c, &site);
        assert!(
            (1.1..=1.5).contains(&sank),
            "site {i}: sank {sank} m in half a second"
        );
        run(&mut c, &site, &down, 120);
        let floor = height_m(&c, &site);
        assert!((-3.1..=-2.9).contains(&floor), "site {i}: floor at {floor}");
        assert_eq!(mode(&c), MoveMode::Swim, "site {i}");
        // Up with jump, to the surface and no higher than a hop out of it.
        let up_key = MoveInput {
            jump: true,
            ..site.input()
        };
        run(&mut c, &site, &up_key, 60);
        assert!(height_m(&c, &site) > -2.0, "site {i}");
    }
}

#[test]
fn it_leaves_the_water_on_the_far_shore_and_walks() {
    for i in SOME_SITES {
        let site = pond(SITES[i]);
        let mut c = standing(&site, 0.0, 0.0);
        // Straight across at the surface: 40 m of water to cross, then dry ground.
        let across = MoveInput {
            jump: false,
            ..site.walk()
        };
        let mut was_swimming = false;
        for _ in 0..1800 {
            c.tick(&site, &across);
            was_swimming |= mode(&c) == MoveMode::Swim;
        }
        assert!(was_swimming, "site {i}");
        let [s, _, h] = feet(&c, &site);
        assert!(
            s > v(45.0),
            "site {i}: only got to {} m",
            s / VOXELS_PER_METRE
        );
        assert_eq!(mode(&c), MoveMode::Walk, "site {i}");
        assert!(c.state().grounded && h.abs() < 1.5, "site {i}: {h}");
    }
}

#[test]
fn it_falls_into_water_and_is_slowed_to_swimming_speed_before_the_floor() {
    for i in SOME_SITES {
        let site = pond(SITES[i]);
        // Set down 10 m above the pond (a fall of 15 m/s or more).
        let mut c = Character::spawn(Movement::default(), site.point(v(25.0), 0.0, v(10.0)), None);
        let mut fastest = 0.0f64;
        let mut deepest = 0.0f64;
        let mut swum = false;
        for _ in 0..240 {
            c.tick(&site, &site.input());
            if mode(&c) == MoveMode::Swim {
                swum = true;
            } else {
                fastest = fastest.max(speed(&c));
            }
            deepest = deepest.min(height_m(&c, &site));
        }
        assert!(swum && fastest > v(10.0), "site {i}: fell at {fastest}");
        assert_eq!(mode(&c), MoveMode::Swim);
        // The water took the speed off before the floor, 3 m down, and it floats where it is.
        assert!(speed(&c) < v(0.01), "site {i}: {}", speed(&c));
        assert!(
            deepest > -3.0 && deepest < -1.0,
            "site {i}: down to {deepest}"
        );
    }
}

#[test]
fn flying_goes_where_the_view_points_at_10_m_s_and_50_m_s_boosted_and_hovers() {
    for i in SOME_SITES {
        let site = Site::at(SITES[i]);
        let mut c = standing(&site, 0.0, 0.0);
        let fly = MoveInput {
            fly: true,
            jump: true,
            ..site.input()
        };
        run(&mut c, &site, &fly, 90);
        assert_eq!(mode(&c), MoveMode::Fly, "site {i}");
        assert!(height_m(&c, &site) > 10.0, "site {i}");
        // Let go of the keys: it stops and hangs there.
        let hover = MoveInput {
            fly: true,
            ..site.input()
        };
        run(&mut c, &site, &hover, 60);
        let at = height_m(&c, &site);
        run(&mut c, &site, &hover, 120);
        assert!((height_m(&c, &site) - at).abs() < 0.01, "site {i}: drifted");
        assert!(speed(&c) < v(0.01));
        // Forward along the view: 10 m/s, and the boost 50.
        for (run_key, metres) in [(false, 10.0), (true, 50.0)] {
            let input = MoveInput {
                fly: true,
                forward: 1,
                run: run_key,
                ..site.input()
            };
            // Up to speed first: 40 m/s² takes 1.25 s to get to 50.
            run(&mut c, &site, &input, 100);
            let start = c.state().position;
            run(&mut c, &site, &input, 30);
            let end = c.state().position;
            let went = dot(sub(end, start), sub(end, start)).sqrt();
            assert!(
                (v(metres) * 0.5 * 0.97..=v(metres) * 0.5 * 1.01).contains(&went),
                "site {i}: {} m in half a second at {metres}",
                went / VOXELS_PER_METRE
            );
        }
        // Pitched down 45 degrees it goes down as well as ahead (ahead being across the up
        // that it is at by now).
        let heading = {
            let up = c.up();
            let ahead = sub(site.ahead, scale(up, dot(site.ahead, up)));
            let ahead = unit(ahead);
            unit([0, 1, 2].map(|k| ahead[k] - up[k]))
        };
        run(&mut c, &site, &hover, 90);
        let start = height_m(&c, &site);
        let diving = MoveInput {
            fly: true,
            forward: 1,
            heading,
            ..site.input()
        };
        run(&mut c, &site, &diving, 60);
        let dropped = start - height_m(&c, &site);
        assert!(
            (5.0..=7.2).contains(&dropped),
            "site {i}: dropped {dropped} m"
        );
    }
}

#[test]
fn flying_collides_with_a_wall_at_boost_speed_and_with_the_ground() {
    for i in SOME_SITES {
        // A wall one Voxel thick, 40 m ahead and 100 m high.
        let site = Site::at(SITES[i]).with((v(40.0), v(40.0) + 1.0), EVERYWHERE, (0.0, v(100.0)));
        let mut c = standing(&site, 0.0, 0.0);
        let rise = MoveInput {
            fly: true,
            jump: true,
            ..site.input()
        };
        run(&mut c, &site, &rise, 30);
        let boost = MoveInput {
            fly: true,
            forward: 1,
            run: true,
            ..site.input()
        };
        for frame in [TICK_DT, 0.05] {
            for _ in 0..120 {
                c.step(&site, &boost, frame);
            }
            let s = feet(&c, &site)[0];
            assert!(
                s < v(40.0) - c.movement.radius + 0.01,
                "site {i}: through the wall, at {}",
                s / VOXELS_PER_METRE
            );
        }
        assert_eq!(mode(&c), MoveMode::Fly);
        // Down to the ground: it stops on it, and says it is on the ground.
        let down = MoveInput {
            fly: true,
            crouch: true,
            ..site.input()
        };
        run(&mut c, &site, &down, 120);
        let h = feet(&c, &site)[2];
        assert!(h.abs() < 1.5 && c.state().grounded, "site {i}: {h}");
        assert_eq!(mode(&c), MoveMode::Fly);
    }
}

#[test]
fn flight_ending_in_the_air_falls_and_ending_on_the_ground_stands() {
    for i in SOME_SITES {
        let site = Site::at(SITES[i]);
        let mut c = standing(&site, 0.0, 0.0);
        let rise = MoveInput {
            fly: true,
            jump: true,
            ..site.input()
        };
        run(&mut c, &site, &rise, 120);
        let hover = MoveInput {
            fly: true,
            ..site.input()
        };
        run(&mut c, &site, &hover, 60);
        // Off in the air: it falls to the ground with gravity, and lands standing.
        let high = height_m(&c, &site);
        run(&mut c, &site, &site.input(), 10);
        assert_eq!(mode(&c), MoveMode::Walk);
        assert!(height_m(&c, &site) < high && c.state().velocity != [0.0; 3]);
        run(&mut c, &site, &site.input(), 240);
        assert!(
            c.state().grounded && feet(&c, &site)[2].abs() < 1.5,
            "site {i}"
        );
    }
}

#[test]
#[allow(clippy::disallowed_methods)] // The height of a test scene, as above.
fn a_ramp_of_45_or_50_degrees_is_walked_at_full_speed_everywhere_on_the_planet() {
    for degrees in [45.0, 50.0] {
        for direction in SITES {
            let site = Site::at(direction).ramp(degrees, v(5.0), v(6.0));
            let mut c = standing(&site, 0.0, 0.0);
            let mut climbed = false;
            // 5 m of flat to the foot, then up the 6 m ramp, at the walking speed.
            for _ in 0..260 {
                c.tick(&site, &site.walk());
                climbed |= mode(&c) == MoveMode::Climb;
            }
            let [s, _, h] = feet(&c, &site);
            assert!(!climbed, "{degrees} at {direction:?}: it climbed");
            // The top of the ramp is 6 m x tan(degrees) up, and it has walked on over the top.
            let top = 6.0 * f64::tan(degrees.to_radians());
            assert!(
                s > v(11.0) && (h / VOXELS_PER_METRE - top).abs() < 0.2,
                "{degrees} at {direction:?}: s {} h {}",
                s / VOXELS_PER_METRE,
                h / VOXELS_PER_METRE
            );
        }
    }
}

#[test]
fn a_slope_steeper_than_60_degrees_is_climbed_not_walked_at_every_point_of_the_planet() {
    for degrees in [70.0, 80.0] {
        for direction in SITES {
            let site = Site::at(direction).ramp(degrees, v(5.0), v(6.0));
            let mut c = standing(&site, 0.0, 0.0);
            // Walks to the foot of the ramp, then holds forward against it for 2.5 s.
            run(&mut c, &site, &site.walk(), 62);
            let mut climbing = 0;
            let start = height_m(&c, &site);
            for _ in 0..150 {
                c.tick(&site, &site.walk());
                climbing += (mode(&c) == MoveMode::Climb) as u32;
            }
            let rose = height_m(&c, &site) - start;
            assert!(
                climbing > 100,
                "{degrees} at {direction:?}: climbed for {climbing} ticks"
            );
            // At the climbing speed of 1.5 m/s along the surface (a bit under up it, and the
            // grabbing takes a moment), not at the 4.5 of walking it.
            assert!(
                (1.0..=3.8).contains(&rose),
                "{degrees} at {direction:?}: rose {rose} m in 2.5 s"
            );
        }
    }
}

/// A wall 3 m thick that starts 6 m ahead and is `high` metres high, on a site.
fn wall(direction: [f64; 3], high: f64) -> Site {
    Site::at(direction).with((v(6.0), v(9.0)), EVERYWHERE, (0.0, v(high)))
}

#[test]
fn it_climbs_a_wall_at_1_5_m_s_draining_stamina_and_mantles_onto_the_ledge() {
    for i in SOME_SITES {
        let site = wall(SITES[i], 3.0);
        let mut c = standing(&site, 0.0, 0.0);
        let mut ticks = 0;
        while mode(&c) != MoveMode::Climb {
            c.tick(&site, &site.walk());
            ticks += 1;
            assert!(
                ticks < 240,
                "site {i}: never took hold, at {:?}",
                feet(&c, &site)
            );
        }
        assert!(!c.state().grounded, "site {i}");
        let (start, stamina) = (height_m(&c, &site), c.state().stamina);
        run(&mut c, &site, &site.walk(), 60);
        assert_eq!(mode(&c), MoveMode::Climb, "site {i}");
        let rose = height_m(&c, &site) - start;
        assert!(
            (1.40..=1.52).contains(&rose),
            "site {i}: rose {rose} m in a second"
        );
        // A second of climbing costs 1/20 of the stamina.
        let spent = stamina - c.state().stamina;
        assert!((0.049..=0.051).contains(&spent), "site {i}: spent {spent}");
        // Over the top and onto the ledge: standing, 3 m up, on the wall. It lets go of the keys
        // as it gets there, and stays.
        let mut ticks = 0;
        while !(mode(&c) == MoveMode::Walk && c.state().grounded) {
            c.tick(&site, &site.walk());
            ticks += 1;
            assert!(
                ticks < 240,
                "site {i}: never got up, at {:?}",
                feet(&c, &site)
            );
        }
        run(&mut c, &site, &site.input(), 30);
        let [s, _, h] = feet(&c, &site);
        assert_eq!(mode(&c), MoveMode::Walk, "site {i}");
        assert!(c.state().grounded, "site {i}");
        assert!(
            (v(2.9)..=v(3.1)).contains(&h) && (v(5.8)..v(9.0)).contains(&s),
            "site {i}: ended at s {} h {}",
            s / VOXELS_PER_METRE,
            h / VOXELS_PER_METRE
        );
    }
}

#[test]
fn it_climbs_down_and_across_and_stands_when_it_reaches_the_ground() {
    let site = wall(SITES[0], 30.0);
    let mut c = standing(&site, 0.0, 0.0);
    while mode(&c) != MoveMode::Climb {
        c.tick(&site, &site.walk());
    }
    run(&mut c, &site, &site.walk(), 120);
    let high = height_m(&c, &site);
    // Across: A and D shimmy at 1.5 m/s along the wall without gaining height.
    let across = MoveInput {
        right: 1,
        ..site.input()
    };
    let before = feet(&c, &site);
    run(&mut c, &site, &across, 60);
    let after = feet(&c, &site);
    assert_eq!(mode(&c), MoveMode::Climb);
    assert!(
        ((after[1] - before[1]).abs() - v(1.5)).abs() < v(0.1)
            && (after[2] - before[2]).abs() < v(0.05),
        "{before:?} {after:?}"
    );
    // Down: S goes down at 1.5 m/s, and on reaching the ground it stands.
    let down = MoveInput {
        forward: -1,
        ..site.input()
    };
    run(&mut c, &site, &down, 60);
    assert!((high - height_m(&c, &site) - 1.5).abs() < 0.1);
    run(&mut c, &site, &down, 300);
    assert_eq!(mode(&c), MoveMode::Walk);
    assert!(c.state().grounded && height_m(&c, &site).abs() < 0.1);
}

#[test]
fn the_player_lets_go_with_crouch_and_jumps_off_with_jump() {
    let site = wall(SITES[0], 30.0);
    let mut c = standing(&site, 0.0, 0.0);
    while mode(&c) != MoveMode::Climb {
        c.tick(&site, &site.walk());
    }
    run(&mut c, &site, &site.walk(), 120);
    let high = height_m(&c, &site);
    // Crouch (held with forward still down: holding on to nothing) lets go, and it falls.
    let let_go = MoveInput {
        crouch: true,
        ..site.walk()
    };
    run(&mut c, &site, &let_go, 20);
    assert_eq!(mode(&c), MoveMode::Walk);
    assert!(height_m(&c, &site) < high && c.state().velocity != [0.0; 3]);
    // Back on the wall, jump kicks it off with a jump's speed up.
    let mut c = standing(&site, 0.0, 0.0);
    while mode(&c) != MoveMode::Climb {
        c.tick(&site, &site.walk());
    }
    run(&mut c, &site, &site.walk(), 60);
    let jump = MoveInput {
        jump: true,
        ..site.input()
    };
    c.tick(&site, &jump);
    assert_eq!(mode(&c), MoveMode::Walk);
    let up_speed = dot(c.state().velocity, c.up());
    assert!(up_speed > c.movement.jump_speed * 0.95, "{up_speed}");
}

#[test]
fn when_the_stamina_runs_out_it_falls_and_cannot_cling_again_until_it_has_some_back() {
    let site = wall(SITES[0], 60.0);
    let mut c = standing(&site, 0.0, 0.0);
    while mode(&c) != MoveMode::Climb {
        c.tick(&site, &site.walk());
    }
    // A full bar lasts 20 s: 1200 ticks of climbing, 30 m up.
    let mut ticks = 0;
    while mode(&c) == MoveMode::Climb {
        c.tick(&site, &site.walk());
        ticks += 1;
        assert!(ticks < 1300, "it climbed for ever");
    }
    assert!((1190..=1210).contains(&ticks), "{ticks} ticks of climbing");
    assert!(c.state().stamina <= 1e-9 && !c.state().grounded);
    let high = height_m(&c, &site);
    assert!((29.0..=31.5).contains(&high), "{high} m up");
    // Falls: it does not take hold of the wall that it is falling past, however it holds forward.
    for _ in 0..60 {
        c.tick(&site, &site.walk());
        assert_ne!(mode(&c), MoveMode::Climb);
    }
    assert!(height_m(&c, &site) < high - 3.0);
    // On the ground the stamina fills in 5 s, 0.2 a second; it cannot cling before 0.1.
    let mut grabbed_at = None;
    for tick in 0..1200 {
        c.tick(&site, &site.walk());
        if c.state().grounded && grabbed_at.is_none() && mode(&c) == MoveMode::Walk {
            continue;
        }
        if mode(&c) == MoveMode::Climb {
            grabbed_at = Some((tick, c.state().stamina));
            break;
        }
    }
    let (_, stamina) = grabbed_at.expect("never took hold again");
    assert!((0.09..=0.12).contains(&stamina), "took hold at {stamina}");
}

#[test]
fn stamina_fills_on_the_ground_and_not_in_the_air_or_water() {
    let site = pond(SITES[0]);
    let mut c = standing(&site, 0.0, 0.0);
    let mut state = *c.state();
    state.stamina = 0.2;
    c.set_state(state);
    run(&mut c, &site, &site.input(), 120);
    // 2 s at 0.2 a second.
    assert!(
        (0.59..=0.61).contains(&c.state().stamina),
        "{}",
        c.state().stamina
    );
    run(&mut c, &site, &site.input(), 600);
    assert_eq!(c.state().stamina, 1.0);
    // Swimming does not drain it (nor fill it).
    let mut state = *c.state();
    state.stamina = 0.5;
    state.position = site.point(v(25.0), 0.0, v(-1.0));
    c.set_state(state);
    run(&mut c, &site, &site.input(), 120);
    assert_eq!(mode(&c), MoveMode::Swim);
    assert_eq!(c.state().stamina, 0.5);
}

#[test]
fn a_wall_that_is_not_the_planets_is_not_climbed() {
    // Walking into the end of what is loaded is walking into a wall, but not one to cling to.
    let mut site = Site::at(SITES[0]);
    site.unloaded_from = Some(v(10.0));
    let mut c = standing(&site, 0.0, 0.0);
    run(&mut c, &site, &site.walk(), 400);
    assert_eq!(mode(&c), MoveMode::Walk);
    assert!(c.state().grounded);
}

/// A wall 3 m high with a roof `room` metres over the ledge, from the wall's face back.
fn roofed_wall(room: f64) -> Site {
    wall(SITES[0], 3.0).with((v(6.0), v(9.0)), EVERYWHERE, (v(3.0 + room), v(10.0)))
}

/// Runs `ticks` of `input` and returns how many times the mode changed.
fn switches(c: &mut Character, site: &Site, input: &MoveInput, ticks: usize) -> u32 {
    let (mut count, mut last) = (0, mode(c));
    for _ in 0..ticks {
        c.tick(site, input);
        count += u32::from(mode(c) != last);
        last = mode(c);
    }
    count
}

#[test]
fn jumping_off_a_wall_with_forward_held_does_not_take_hold_of_it_again() {
    for i in SOME_SITES {
        let site = wall(SITES[i], 30.0);
        let mut c = standing(&site, 0.0, 0.0);
        while mode(&c) != MoveMode::Climb {
            c.tick(&site, &site.walk());
        }
        let (start, stamina) = (height_m(&c, &site), c.state().stamina);
        // Forward and jump both held: a hop up the wall at the most, not a climb at 3 m/s.
        let both = MoveInput {
            jump: true,
            ..site.walk()
        };
        run(&mut c, &site, &both, 60);
        let rose = height_m(&c, &site) - start;
        assert!(rose < 1.3, "site {i}: rose {rose} m in a second");
        assert!(stamina - c.state().stamina < 0.02, "site {i}");
        // Kicked off the wall, it is in the air and not clinging.
        assert_ne!(mode(&c), MoveMode::Climb, "site {i}");
    }
}

#[test]
fn a_swimmer_gets_out_onto_a_bank_that_is_above_the_water() {
    for i in [0, 6, 10] {
        for bank in [0.5, 1.0, 2.0] {
            let site = pond(SITES[i]).with((v(40.0), 1e6), EVERYWHERE, (0.0, v(bank)));
            let mut c =
                Character::spawn(Movement::default(), site.point(v(36.0), 0.0, v(-1.5)), None);
            let mut ticks = 0;
            while !(mode(&c) == MoveMode::Walk && c.state().grounded) {
                c.tick(&site, &site.walk());
                ticks += 1;
                assert!(
                    ticks < 900,
                    "site {i}, bank {bank} m: stuck at {:?} in {:?}",
                    feet(&c, &site),
                    mode(&c)
                );
            }
            let [s, _, h] = feet(&c, &site);
            assert!(
                s > v(39.5) && (h / VOXELS_PER_METRE - bank).abs() < 0.2,
                "site {i}, bank {bank} m: got out at s {} h {}",
                s / VOXELS_PER_METRE,
                h / VOXELS_PER_METRE
            );
        }
    }
}

#[test]
fn under_a_low_roof_it_goes_over_the_ledge_crouched_or_stays_hanging_without_flicker() {
    // 1.3 m of room is more than the 1.2 m that a crouch takes: it gets over, crouched.
    let site = roofed_wall(1.3);
    let mut c = standing(&site, 0.0, 0.0);
    let (mut changes, mut climbed) = (0, false);
    let mut last = mode(&c);
    let mut ticks = 0;
    while !(climbed && mode(&c) == MoveMode::Walk && c.state().grounded) {
        c.tick(&site, &site.walk());
        climbed |= mode(&c) == MoveMode::Climb;
        changes += u32::from(mode(&c) != last);
        last = mode(&c);
        ticks += 1;
        assert!(ticks < 600, "never got over, at {:?}", feet(&c, &site));
    }
    assert!(changes <= 2, "{changes} changes of mode");
    assert!(c.state().crouching, "it stood up under the roof");
    assert!(height_m(&c, &site) > 2.8);
    // With less room than that it does not get on: it holds on where it is, the mode never
    // changes after it took hold, and the stamina runs down to where it falls.
    for room in [0.4, 1.0] {
        let site = roofed_wall(room);
        let mut c = standing(&site, 0.0, 0.0);
        let changes = switches(&mut c, &site, &site.walk(), 600);
        assert!(changes <= 1, "room {room}: {changes} changes of mode");
        assert_eq!(mode(&c), MoveMode::Climb, "room {room}");
        assert!(height_m(&c, &site) < 3.0, "room {room}");
        // It goes on holding for the 20 s that the stamina lasts (it took hold 1.25 s in, and 10 s have gone), with no
        // letting go and grabbing again.
        let changes = switches(&mut c, &site, &site.walk(), 500);
        assert_eq!(changes, 0, "room {room}: {changes} changes of mode");
        assert_eq!(mode(&c), MoveMode::Climb, "room {room}");
        // Then the stamina is out and it falls.
        let changes = switches(&mut c, &site, &site.walk(), 400);
        assert!((1..=4).contains(&changes), "room {room}: {changes} changes");
    }
}

#[test]
fn slopes_under_60_degrees_are_walked_and_over_it_are_climbed_with_no_flicker_near_it() {
    for degrees in [55.0, 58.0, 60.0, 62.0, 65.0, 68.0] {
        for i in [0, 6, 10] {
            let site = Site::at(SITES[i]).ramp(degrees, v(5.0), v(6.0));
            let mut c = standing(&site, 0.0, 0.0);
            run(&mut c, &site, &site.walk(), 62);
            // 10 s of forward against it.
            let changes = switches(&mut c, &site, &site.walk(), 600);
            if degrees <= 55.0 {
                assert_eq!(changes, 0, "{degrees} at site {i}");
                assert!(
                    height_m(&c, &site) > 8.0,
                    "{degrees} at site {i}: not up it"
                );
            } else {
                // Takes hold once, and goes over the top once.
                assert!(
                    changes <= 3,
                    "{degrees} at site {i}: {changes} changes of mode"
                );
                assert!(
                    height_m(&c, &site) > 8.0,
                    "{degrees} at site {i}: not up it"
                );
            }
        }
    }
}

#[test]
fn stamina_fills_on_the_ground_in_every_mode_including_flying() {
    let site = Site::at(SITES[0]);
    let mut c = standing(&site, 0.0, 0.0);
    let mut state = *c.state();
    state.stamina = 0.2;
    c.set_state(state);
    // Landed in flight: the flier is on the ground, in `Fly`.
    let fly = MoveInput {
        fly: true,
        crouch: true,
        ..site.input()
    };
    run(&mut c, &site, &fly, 30);
    assert!(mode(&c) == MoveMode::Fly && c.state().grounded);
    let before = c.state().stamina;
    run(&mut c, &site, &fly, 120);
    let gained = c.state().stamina - before;
    // 2 s at 0.2 a second.
    assert!((0.39..=0.41).contains(&gained), "gained {gained}");
    // In the air in flight it does not.
    let up = MoveInput {
        fly: true,
        jump: true,
        ..site.input()
    };
    run(&mut c, &site, &up, 30);
    let before = c.state().stamina;
    run(&mut c, &site, &up, 30);
    assert_eq!(c.state().stamina, before);
}
