//! The Formation interface, without a Planet (#297): a shape's bound over a box against sampling,
//! the tubes' own field against the slope they declare, the lattice and the per-thread cache of its
//! cubes with the size that the machine gives it. The Planet's rules (carving wins, the sea rule,
//! the reach in the shortcuts) are in `planet/tests/formation_tests.rs`.

use super::testing::Ball;
use super::*;
use crate::caves::{Dice, Tube};

fn dice(seed: u64) -> Dice {
    Dice {
        seed,
        cube: [0; 3],
        drawn: 0,
    }
}

fn random_point(dice: &mut Dice, size: f64) -> [f64; 3] {
    [0; 3].map(|_| dice.between((-size, size)))
}

fn random_ball(dice: &mut Dice) -> Ball {
    Ball {
        centre: random_point(dice, 200.0),
        radius: dice.between((5.0, 120.0)),
    }
}

#[test]
fn a_boxs_bound_is_the_value_at_its_middle_plus_or_minus_the_slope_times_its_half_diagonal() {
    let mut dice = dice(3);
    let (mut inside, mut outside) = (0, 0);
    for _ in 0..4000 {
        let ball = random_ball(&mut dice);
        let low = random_point(&mut dice, 250.0);
        let high = low.map(|c| c + dice.between((0.0, 150.0)));
        let margin = dice.between((0.0, 3.0));
        let (least, greatest) = ball.bound_over(low, high, margin);
        let (middle, half) = middle_and_half_diagonal(low, high);
        assert_eq!(least, ball.value(middle) - ball.slope() * (half + margin));
        assert_eq!(
            greatest,
            ball.value(middle) + ball.slope() * (half + margin)
        );
        // Every point of the box, and every one within the margin of it, has a value in the bound.
        let mut covered = false;
        for _ in 0..40 {
            let p: [f64; 3] = std::array::from_fn(|k| {
                low[k] - margin + dice.next() * (high[k] - low[k] + 2.0 * margin)
            });
            let inside_grown = (0..3).all(|k| p[k] >= low[k] - margin && p[k] <= high[k] + margin);
            if !inside_grown {
                continue;
            }
            let value = ball.value(p);
            assert!(least <= value && value <= greatest, "{ball:?} {p:?}");
            covered |= value > 0.0;
        }
        // A box the bound says cannot be reached holds no point of the shape; one that holds a
        // point of it is reached.
        if !ball.reaches(low, high, margin) {
            assert!(!covered, "{ball:?} {low:?} {high:?}");
            outside += 1;
        } else if covered {
            inside += 1;
        }
    }
    assert!(inside > 100 && outside > 300, "{inside} {outside}");
}

#[test]
fn a_carved_voxel_is_a_ball_of_a_share_of_its_half_inside_the_shape() {
    let ball = Ball {
        centre: [0.0; 3],
        radius: 50.0,
    };
    let mut cache = None;
    // Added, a Voxel is in if its middle is: carved, if a ball of `CARVE_BALL` of `half` fits.
    for half in [0.0, 10.0, 31.0, 40.0] {
        for off in [0.0, 10.0, 25.0, 49.0, 55.0] {
            let point = [off, 0.0, 0.0];
            assert_eq!(
                ball.covers(0, point, Effect::Add.shrink(half), &mut cache),
                off < 50.0
            );
            assert_eq!(
                ball.covers(0, point, Effect::Carve.shrink(half), &mut cache),
                off + half * CARVE_BALL < 50.0
            );
        }
    }
}

#[test]
fn the_tubes_value_is_an_upper_bound_with_the_slope_it_declares() {
    // The caves' shapes are Formation shapes: a tube that carves a Voxel has a value above the
    // Voxel's shrink, and the value changes by at most the slope for each Voxel of distance.
    let mut dice = dice(5);
    let seed = 0x7b3;
    let (mut carved, mut checked) = (0, 0);
    for _ in 0..3000 {
        let tube = Tube {
            a: random_point(&mut dice, 300.0),
            b: random_point(&mut dice, 300.0),
            ra: dice.between((1.0, 20.0)),
            rb: dice.between((1.0, 40.0)),
            system: 0,
        };
        let slope = tube.slope();
        assert!(slope >= 1.0, "{slope}");
        let along = dice.next();
        let on: [f64; 3] = std::array::from_fn(|k| tube.a[k] + (tube.b[k] - tube.a[k]) * along);
        let p = on.map(|c| c + dice.between((-50.0, 50.0)));
        let q = p.map(|c| c + dice.between((-6.0, 6.0)));
        let apart = distance(std::array::from_fn(|k| p[k] - q[k]));
        assert!(
            (tube.value(p) - tube.value(q)).abs() <= slope * apart + 1e-9,
            "{tube:?} {p:?} {q:?}"
        );
        checked += 1;
        for half in [0.0, 4.0, 16.0] {
            let shrink = Effect::Carve.shrink(half);
            if tube.covers(seed, p, shrink, &mut None) {
                assert!(tube.value(p) > shrink, "{tube:?} {p:?}");
                carved += 1;
            }
        }
    }
    assert!(checked == 3000 && carved > 300, "{carved}");
}

#[test]
fn the_cubes_of_a_lattice_are_the_ones_that_the_grown_box_touches_in_order() {
    let lattice = Lattice {
        edge: 100,
        overhang: 30.0,
    };
    let cells: Vec<[i32; 3]> = lattice
        .cells([95.0, 0.0, -1.0], [110.0, 5.0, 1.0], 10.0)
        .collect();
    // From 95 - 40 to 110 + 40 along x: cubes 0 and 1; along y -40 to 45: -1 and 0; along z: -1, 0.
    assert_eq!(
        cells,
        [
            [0, -1, -1],
            [1, -1, -1],
            [0, 0, -1],
            [1, 0, -1],
            [0, -1, 0],
            [1, -1, 0],
            [0, 0, 0],
            [1, 0, 0],
        ]
    );
    assert_eq!(lattice.index(-0.5), -1);
    assert_eq!(lattice.middle([0, -1, 2]), [50.0, -50.0, 250.0]);
}

fn profile(memory: u64, threads: usize) -> machine::Profile {
    machine::Profile {
        memory,
        threads,
        ..machine::Profile::LOW_END
    }
}

#[test]
fn the_cache_of_cubes_is_sized_from_the_machine_between_a_floor_and_a_ceiling() {
    let low_end = cache_cells(&machine::Profile::LOW_END);
    // The low-end reference's 4 threads and 5 GiB: 160 cubes a thread, 2.5 MiB.
    assert!(
        (CACHE_CELLS.0..=CACHE_CELLS.1).contains(&low_end) && low_end == 160,
        "{low_end}"
    );
    // Next to no memory: the floor, which is the 48 cubes that the caves always kept.
    assert_eq!(cache_cells(&profile(1, 4)), CACHE_CELLS.0);
    assert_eq!(cache_cells(&profile(0, 1)), CACHE_CELLS.0);
    assert_eq!(CACHE_CELLS.0, 48);
    // More memory or fewer threads to share it: more, up to the ceiling and no further.
    let mid = cache_cells(&profile(16 * machine::GIB, 8));
    let big = cache_cells(&profile(64 * machine::GIB, 16));
    let huge = cache_cells(&profile(1024 * machine::GIB, 2));
    assert!(low_end < mid && mid <= big, "{low_end} {mid} {big}");
    assert_eq!(huge, CACHE_CELLS.1, "the ceiling");
    assert_eq!(big, CACHE_CELLS.1, "a 4090's PC: 64 GiB and 16 threads");
    // A thread's share of the memory is the cache's bytes, within the budget.
    for p in [
        machine::Profile::LOW_END,
        profile(16 * machine::GIB, 8),
        profile(64 * machine::GIB, 32),
    ] {
        let bytes = cache_cells(&p) as u64 * CELL_BYTES;
        assert!(
            bytes <= (p.memory / 512 / p.threads as u64).max(CACHE_CELLS.0 as u64 * CELL_BYTES)
                || cache_cells(&p) == CACHE_CELLS.1
        );
    }
    // The cache this machine's threads keep is one of those.
    assert!((CACHE_CELLS.0..=CACHE_CELLS.1).contains(&capacity()));
}

#[test]
fn a_cube_of_tubes_holds_what_the_cache_counts_it_for() {
    // The most that a cube of the test Planet's tubes holds, as the cache sees it (the `Arc`s and
    // the tubes), is under `CELL_BYTES`.
    let planet = crate::planet::Planet::new(crate::world_map::WorldMap::with_radius(
        0xB4A7_A9AC,
        crate::world_map::TEST_MAP_SIZE,
        crate::world_map::TEST_RADIUS,
    ));
    let r = (crate::world_map::TEST_RADIUS + crate::planet::max_radius(0)) as f64;
    let mut most = 0;
    let cell = f64::from(crate::caves::CELL);
    let n = (r / cell).ceil() as i32;
    for x in -n..n {
        for y in -n..n {
            for z in -n..n {
                let middle = [x, y, z].map(|c| (f64::from(c) + 0.5) * cell);
                most = most.max(planet.cave_tubes(middle, middle).len());
            }
        }
    }
    assert!(most > 20, "{most} tubes in the busiest cube");
    // A tube and the `Arc` round it (a count and the tube), and the pointer to it.
    let each = std::mem::size_of::<Tube>() + 2 * std::mem::size_of::<usize>() + 8;
    assert!(
        most as u64 * each as u64 <= CELL_BYTES,
        "{most} tubes of {each} bytes"
    );
}

/// A cube's content for the cache's tests, apart from the others' so that nothing else keeps any.
#[derive(Debug, PartialEq)]
struct Marker([i32; 3]);

#[test]
fn a_thread_keeps_no_more_cubes_than_the_cache_holds_and_a_cube_is_the_same_either_way() {
    let capacity = capacity();
    let made = std::cell::Cell::new(0usize);
    let ask = |cell: [i32; 3]| {
        cached(7, 0, cell, || {
            made.set(made.get() + 1);
            Marker(cell)
        })
    };
    let cells: Vec<[i32; 3]> = (0..capacity as i32 + 40).map(|x| [x, 2, -3]).collect();
    for &cell in &cells {
        assert_eq!(*ask(cell), Marker(cell));
    }
    assert_eq!(made.get(), cells.len());
    assert_eq!(kept_now(), capacity);
    // The last ones are kept: asked again, they are not made again.
    for &cell in &cells[cells.len() - capacity..] {
        let before = made.get();
        assert_eq!(*ask(cell), Marker(cell));
        assert_eq!(made.get(), before, "{cell:?}");
    }
    // A cube thrown out is made again, the same.
    assert_eq!(*ask(cells[0]), Marker(cells[0]));
    assert_eq!(made.get(), cells.len() + 1);
    assert_eq!(kept_now(), capacity);
    // Another Planet's, or another kind's, cube of the same place is another cube.
    let other = cached(8, 0, cells[0], || Marker([9; 3]));
    let kind = cached(8, 1, cells[0], || Marker([8; 3]));
    assert_eq!((&*other, &*kind), (&Marker([9; 3]), &Marker([8; 3])));
}

#[test]
fn a_biome_rows_density_is_what_the_kind_reads_and_crystals_stand_in_the_crystal_country() {
    let table = crate::biomes::table();
    let map = crate::world_map::WorldMap::with_radius(
        0xB4A7_A9AC,
        crate::world_map::TEST_MAP_SIZE,
        crate::world_map::TEST_RADIUS,
    );
    let (mut country, mut elsewhere) = (0, 0);
    for face in 0..6 {
        for j in (0..map.size()).step_by(3) {
            for i in (0..map.size()).step_by(3) {
                let texel = map.texel(face, i, j);
                // No Biome row lists crystals or tubes yet (the rows that list a kind list the
                // standing ones of #302): the allowance is the stand-in's, which is the crystal
                // country as the map marks it, and the tubes' is all of it.
                assert!(
                    (table.get(texel.biome).formations.iter())
                        .all(|a| a.kind != CRYSTALS && a.kind != TUBES)
                );
                let stand_in = texel.extra.contains(crate::world_map::Extra::CRYSTALS);
                assert_eq!(crystal_allowance(&texel), if stand_in { 1.0 } else { 0.0 });
                let direction = map.texel_direction(face, i, j);
                let ground = Ground::new(&map, TUBES, direction);
                assert_eq!(ground.density, None);
                assert_eq!(ground.texel, map.warped_texel(direction));
                country += usize::from(stand_in);
                elsewhere += usize::from(!stand_in);
            }
        }
    }
    assert!(country > 100 && elsewhere > 100, "{country} {elsewhere}");
}

/// A second type of cube, as a kind that keeps something other than the tubes' would.
#[derive(Debug, PartialEq)]
struct Other([i32; 3]);

#[test]
fn the_budget_is_one_for_every_type_of_cube_and_not_one_for_each() {
    let capacity = capacity();
    // Twice the budget of each type, asked in turn: a budget for each type would keep `2 *
    // capacity`; one for the thread keeps `capacity`.
    for x in 0..2 * capacity as i32 {
        let cell = [x, 5, 5];
        assert_eq!(*cached(21, 0, cell, || Marker(cell)), Marker(cell));
        assert_eq!(*cached(21, 1, cell, || Other(cell)), Other(cell));
        assert!(kept_now() <= capacity, "{} kept at {x}", kept_now());
    }
    assert_eq!(kept_now(), capacity);
    // The same place of two types is two cubes, each the one that was made for its type.
    let cell = [-9, 9, 9];
    let marker = cached(22, 0, cell, || Marker(cell));
    let other = cached(22, 0, cell, || Other(cell));
    assert_eq!((&*marker, &*other), (&Marker(cell), &Other(cell)));
    assert_eq!(*cached(22, 0, cell, || Marker([0; 3])), Marker(cell));
    assert_eq!(*cached(22, 0, cell, || Other([0; 3])), Other(cell));
}

#[test]
fn the_one_budget_holds_at_the_floor_and_at_the_ceiling() {
    // The ring's size is `capacity()` of the machine's profile; its two ends are what
    // `cache_cells` gives a machine with next to no memory and one with the most.
    let floor = cache_cells(&profile(0, 1));
    let ceiling = cache_cells(&profile(1024 * machine::GIB, 1));
    assert_eq!((floor, ceiling), CACHE_CELLS);
    for budget in [floor, ceiling] {
        let mut kept = Kept {
            next: 0,
            entries: Vec::new(),
            hints: [0; HINTS],
        };
        for x in 0..3 * budget as i32 {
            kept.keep(budget, 1, 0, [x, 0, 0], Arc::new(Marker([x, 0, 0])));
            kept.keep(budget, 1, 1, [x, 0, 0], Arc::new(Other([x, 0, 0])));
            assert!(kept.entries.len() <= budget);
        }
        assert_eq!(kept.entries.len(), budget);
    }
}

/// The plain lookup the hints stand in for: the whole ring, read from the front.
fn searched<T: Send + Sync + 'static>(
    kept: &Kept,
    planet: u64,
    kind: u8,
    cell: [i32; 3],
) -> Option<Arc<T>> {
    let id = TypeId::of::<T>();
    let found =
        (kept.entries.iter()).find(|e| e.0 == planet && e.1 == kind && e.2 == cell && e.3 == id)?;
    found.4.clone().downcast::<T>().ok()
}

/// A hint may be of another cube, another type or a place since taken by another: a lookup finds
/// what the plain search finds, through a ring that is full and replacing from the first.
#[test]
fn a_cube_looked_up_by_its_hint_is_the_one_the_search_finds() {
    fn ask<T: Send + Sync + PartialEq + std::fmt::Debug + 'static>(
        kept: &mut Kept,
        planet: u64,
        kind: u8,
        cell: [i32; 3],
        made: T,
    ) -> bool {
        let plain = searched::<T>(kept, planet, kind, cell);
        match (kept.find::<T>(planet, kind, cell), plain) {
            (Some(found), Some(plain)) => {
                assert!(Arc::ptr_eq(&found, &plain));
                assert_eq!(*found, made);
                true
            }
            (None, None) => {
                kept.keep(48, planet, kind, cell, Arc::new(made));
                false
            }
            (found, plain) => panic!("{found:?} by the hint, {plain:?} by the search"),
        }
    }
    let mut kept = Kept {
        next: 0,
        entries: Vec::new(),
        hints: [0; HINTS],
    };
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let mut next = |below: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % below
    };
    let (mut found, mut made, mut shared) = (0, 0, 0);
    let mut slots = std::collections::BTreeMap::new();
    for ask_number in 0..200_000 {
        // Mostly a few cubes over and over, sometimes one of very many.
        let span = if ask_number % 7 == 0 { 40 } else { 2 };
        let cell = [(); 3].map(|()| next(span) as i32 - (span / 2) as i32);
        let (planet, kind) = (next(2), next(3) as u8);
        let value = [cell[0], cell[1], cell[2], planet as i32, i32::from(kind)];
        let other = slots
            .entry(hint_of(planet, kind, cell))
            .or_insert((planet, kind, cell));
        shared += usize::from(*other != (planet, kind, cell));
        // Two types under one cube share its hint.
        let had = if next(4) == 0 {
            ask(&mut kept, planet, kind, cell, value.to_vec())
        } else {
            ask(&mut kept, planet, kind, cell, value)
        };
        found += usize::from(had);
        made += usize::from(!had);
    }
    assert!(
        found > 10_000 && made > 10_000,
        "{found} found, {made} made"
    );
    assert!(shared > 1_000, "{shared} asks met another cube's hint");
}

/// The plain scan ([`texel_allows`], every texel asked for its allowance) says of every texel what
/// the bits made in one pass with the Biome rows asked first say (#417): of the standing kinds and
/// of kinds with another rule, over several maps and at any thread count.
#[test]
fn the_allowed_bits_are_what_each_texels_allowance_says() {
    fn everywhere(_: &Ground<'_>, _: &'static str) -> f64 {
        1.0
    }
    let mut kinds = standing_kinds();
    kinds.retain(|k| k.effect() == Effect::Add);
    // With a rule of their own they are asked of every texel, whatever its row says.
    kinds.push(Arc::new(spire::Spires::land().with_rule(everywhere)));
    kinds.push(Arc::new(cliff::LeaningCliffs::new().with_rule(everywhere)));
    let kinds: Vec<&dyn Kind> = kinds.iter().map(|k| k.as_ref()).collect();
    let mut counts = vec![0; kinds.len()];
    for seed in [1, 7, 0xB4A7_A9AC] {
        let map = WorldMap::with_radius(seed, 192, 2_000_000);
        let size = map.size();
        let want: Vec<Vec<bool>> = (kinds.iter())
            .map(|&kind| {
                (0..6)
                    .flat_map(|face| (0..size).map(move |j| (face, j)))
                    .flat_map(|(face, j)| (0..size).map(move |i| (face, i, j)))
                    .map(|(face, i, j)| texel_allows(kind, &map, face, i, j))
                    .collect()
            })
            .collect();
        for threads in machine::thread_counts([1, 4, machine::threads()]) {
            let made = Allowed::of_each(&kinds, &map, threads);
            assert_eq!(made.len(), kinds.len());
            for ((allowed, want), count) in made.iter().zip(&want).zip(&mut counts) {
                let got: Vec<bool> = (0..6)
                    .flat_map(|face| (0..size).map(move |j| (face, j)))
                    .flat_map(|(face, j)| (0..size).map(move |i| (face, i, j)))
                    .map(|(face, i, j)| allowed.get(face, i, j))
                    .collect();
                assert!(got == *want, "seed {seed}, {threads} threads");
                assert!(allowed.made());
                assert_eq!(allowed.anywhere(), want.contains(&true));
                *count += allowed.count();
            }
        }
    }
    // Kinds that a row lists are allowed somewhere, and so are the two with their own rule.
    let [
        _,
        stacks,
        arches,
        cliffs,
        spires_everywhere,
        cliffs_everywhere,
    ] = counts[..]
    else {
        panic!("six kinds: {counts:?}");
    };
    assert!(
        stacks > 0 && arches > 0 && cliffs > 0 && spires_everywhere > 0,
        "{counts:?}"
    );
    assert!(cliffs_everywhere > cliffs, "{counts:?}");
}
