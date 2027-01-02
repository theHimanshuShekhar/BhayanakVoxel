//! Small checks with known answers.

use crate::flow::largest_group;
use crate::scenes::{ALIGNED, TILTED, Wall, arms, channel, dam_river, half_box, through, u_pipe};
use crate::{Method, Opts};

fn opts(threads: usize) -> Opts {
    Opts::new(Method::New, threads)
}

#[test]
fn a_cell_keeps_its_largest_group_of_open_voxels() {
    assert_eq!(largest_group(0xff), 0xff);
    assert_eq!(largest_group(0), 0);
    // A wall that cuts the cell from edge to edge leaves two groups of two: one of them.
    assert_eq!(largest_group(0b1001_1001), 0b0001_0001);
    // Two Voxels that touch only by an edge are two groups.
    assert_eq!(largest_group(0b0000_0110), 0b0000_0010);
}

#[test]
fn no_water_is_lost_while_it_moves() {
    for up in [ALIGNED, TILTED] {
        let mut w = half_box(&opts(2), up);
        for _ in 0..40 {
            w.tick();
            assert_eq!(w.error(), 0);
        }
        assert!(w.cells_where(|[x, _, _]| x > 0.8).len() > 100, "it ran");
    }
}

#[test]
fn a_box_comes_to_rest_and_sleeps_level_and_tilted() {
    for up in [ALIGNED, TILTED] {
        let mut w = half_box(&opts(2), up);
        for _ in 0..900 {
            w.tick();
        }
        assert!(w.grid.asleep());
        assert_eq!(w.error(), 0);
        // Resting water is not squeezed: under 1 part in 100 is held over full.
        assert!(
            w.grid.hidden() < w.grid.volume() / 100,
            "{}",
            w.grid.hidden()
        );
    }
}

#[test]
fn an_edit_moves_water_up_without_squeezing_it() {
    let mut w = half_box(&opts(2), ALIGNED);
    w.edit(&|[x, _, h], old| {
        if x < -1.0 && h < 0.5 {
            Some(crate::world::SOLID)
        } else {
            old
        }
    });
    assert!(w.grid.hidden() < 8_000, "{}", w.grid.hidden());
    assert_eq!(w.error(), 0);
}

#[test]
fn a_5_cm_wall_holds_at_every_offset() {
    let mut o = opts(2);
    o.steps = Some(60);
    for (kind, offsets) in [
        (Wall::Straight, &[0.0, 1.0][..]),
        (Wall::Diagonal, &[0.0, 0.5, 1.0, 1.5][..]),
        (Wall::Tilted, &[0.0, 1.0][..]),
    ] {
        for &at in offsets {
            assert_eq!(through(&o, kind, at, 1, 0, 0).0, 0, "offset {at}");
        }
    }
}

#[test]
fn a_5_cm_slit_passes() {
    let mut o = opts(2);
    o.steps = Some(100);
    for at in [0.0, 1.0] {
        for slit_at in [0, 1] {
            assert!(through(&o, Wall::Straight, at, 4, 1, slit_at).0 > 100);
        }
    }
}

#[test]
fn a_u_pipe_comes_level() {
    let mut w = u_pipe(&opts(2), ALIGNED);
    let (a, b) = arms(&w);
    assert!((a - 1.4).abs() < 0.05 && (b - 0.2).abs() < 0.05, "{a} {b}");
    for _ in 0..600 {
        w.tick();
    }
    let (a, b) = arms(&w);
    assert!((a - 0.8).abs() < 0.08 && (b - 0.8).abs() < 0.08, "{a} {b}");
    assert_eq!(w.error(), 0);
}

#[test]
fn the_same_water_at_1_and_4_threads() {
    let run = |threads| {
        let mut w = half_box(&opts(threads), TILTED);
        for _ in 0..30 {
            w.tick();
        }
        w.hash()
    };
    assert_eq!(run(1), run(4));
}

#[test]
fn a_dam_in_a_set_flow_does_not_squeeze_water() {
    let mut w = channel(&opts(2), true);
    dam_river(&mut w);
    for _ in 0..60 {
        w.tick();
        for &id in w.grid.sorted() {
            for i in 0..512 {
                let (m, cap) = (w.grid.mass(id, i), w.grid.capacity(id, i));
                assert!(m <= cap + cap / 2, "{m} in a cell of {cap}");
            }
        }
        assert_eq!(w.error(), 0);
    }
}
