//! The two movement curves and the timings (`docs/menus.md`, "Movement").
//!
//! Every movement of a menu goes through this module. It runs on the frame's own time
//! (`input.time`), so it takes as long at any frame rate, and with **Reduce motion** on
//! ([`set_reduce_motion`]) it is over at once: nothing here can move then.

use egui::{Context, Id};

/// How long a hover takes, in seconds.
pub const HOVER: f32 = 0.25;
/// A screen arrives, and leaves.
pub const SCREEN_IN: f32 = 0.55;
pub const SCREEN_OUT: f32 = 0.25;
/// The drawer arrives (the pause drawer, #833).
#[allow(dead_code, reason = "the drawer is #833")]
pub const DRAWER_IN: f32 = 0.6;
/// List rows follow each other this far apart.
pub const ROW_STAGGER: f32 = 0.05;
/// A switch's knob, a choice row's marker, a folding group.
pub const SWITCH: f32 = 0.35;
pub const SLIDE: f32 = 0.4;
/// A toast arrives, and how long it stays.
pub const TOAST_IN: f32 = 0.5;
pub const TOAST_STAYS: f32 = 4.5;
/// Blocks close over the screen and open again between the menu and a World (#832).
#[allow(dead_code, reason = "the block wipe is #832")]
pub const WIPE: f32 = 1.0;
/// A saved picture stays, and fades to the next (#832). The fade stays with Reduce motion.
#[allow(dead_code, reason = "the saved pictures are #832")]
pub const PICTURE_STAYS: f32 = 9.0;
#[allow(dead_code, reason = "the saved pictures are #832")]
pub const PICTURE_FADE: f32 = 1.3;

/// A movement curve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Curve {
    /// A soft stop, for things that arrive.
    SoftStop,
    /// A small overshoot, for things the player moves (the menu marker, switches).
    Overshoot,
}

impl Curve {
    /// The control points of the curve, as CSS writes a cubic Bézier.
    fn points(self) -> [f32; 4] {
        match self {
            Self::SoftStop => [0.16, 1.0, 0.3, 1.0],
            Self::Overshoot => [0.34, 1.45, 0.5, 1.0],
        }
    }

    /// How far along the way a movement is when `t` of its time (0 to 1) has passed.
    pub fn at(self, t: f32) -> f32 {
        if t <= 0.0 {
            return 0.0;
        }
        if t >= 1.0 {
            return 1.0;
        }
        let [x1, y1, x2, y2] = self.points();
        let bezier = |a: f32, b: f32, s: f32| {
            let r = 1.0 - s;
            3.0 * r * r * s * a + 3.0 * r * s * s * b + s * s * s
        };
        // x rises with s for these points, so halving finds the s of this time.
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..20 {
            let middle = 0.5 * (low + high);
            if bezier(x1, x2, middle) < t {
                low = middle;
            } else {
                high = middle;
            }
        }
        bezier(y1, y2, 0.5 * (low + high))
    }
}

fn reduce_id() -> Id {
    Id::unique("menu-reduce-motion")
}

/// Turns Reduce motion on or off for `ctx`.
pub fn set_reduce_motion(ctx: &Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(reduce_id(), on));
}

/// Whether Reduce motion is on.
pub fn reduce_motion(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp(reduce_id())).unwrap_or(false)
}

#[derive(Clone, Copy)]
struct Follow {
    from: f32,
    to: f32,
    since: f64,
}

/// A value that moves to `target` over `seconds` along `curve` whenever the target changes. It
/// starts at its first target, and is always at the target with Reduce motion on.
pub fn follow(ctx: &Context, id: Id, target: f32, seconds: f32, curve: Curve) -> f32 {
    let now = ctx.input(|i| i.time);
    let still = reduce_motion(ctx);
    let state = ctx.data(|d| d.get_temp::<Follow>(id));
    let at = |state: Follow| {
        let t = ((now - state.since) / f64::from(seconds)) as f32;
        (
            state.from + (state.to - state.from) * curve.at(t),
            t < 1.0 && state.from != state.to,
        )
    };
    let state = match state {
        Some(state) if !still && state.to == target => state,
        Some(state) if !still => Follow {
            from: at(state).0,
            to: target,
            since: now,
        },
        _ => Follow {
            from: target,
            to: target,
            since: now,
        },
    };
    ctx.data_mut(|d| d.insert_temp(id, state));
    let (value, moving) = at(state);
    if moving {
        ctx.request_repaint();
    }
    value
}

#[derive(Clone, Copy)]
struct Arrival {
    since: f64,
    pass: u64,
}

/// How far something that arrives has come, 0 to 1: it starts `delay` seconds after it is first
/// drawn and takes `seconds`. Drawn again after a pass without it, it arrives again. With Reduce
/// motion on it has always arrived.
pub fn arrive(ctx: &Context, id: Id, delay: f32, seconds: f32, curve: Curve) -> f32 {
    let now = ctx.input(|i| i.time);
    let pass = ctx.cumulative_pass_nr();
    let since = ctx
        .data(|d| d.get_temp::<Arrival>(id))
        .filter(|a| pass <= a.pass + 1)
        .map_or(now, |a| a.since);
    ctx.data_mut(|d| d.insert_temp(id, Arrival { since, pass }));
    if reduce_motion(ctx) {
        return 1.0;
    }
    let t = ((now - since - f64::from(delay)) / f64::from(seconds)) as f32;
    if t < 1.0 {
        ctx.request_repaint();
    }
    curve.at(t)
}

#[derive(Clone, Copy)]
struct Presence {
    value: f32,
    time: f64,
}

/// Something that comes and goes: `Some` of how far it is there (0 to 1) while it is `open` or
/// still leaving, `None` once it is gone. It takes `enter` seconds to arrive and `leave` to go, and
/// neither with Reduce motion on.
pub fn presence(ctx: &Context, id: Id, open: bool, enter: f32, leave: f32) -> Option<f32> {
    let now = ctx.input(|i| i.time);
    let state = ctx.data(|d| d.get_temp::<Presence>(id));
    let value = if reduce_motion(ctx) {
        if open { 1.0 } else { 0.0 }
    } else {
        let (value, step) = state.map_or((0.0, 0.0), |s| (s.value, (now - s.time) as f32));
        if open {
            (value + step / enter).min(1.0)
        } else {
            (value - step / leave).max(0.0)
        }
    };
    ctx.data_mut(|d| d.insert_temp(id, Presence { value, time: now }));
    if open != (value >= 1.0) && (open || value > 0.0) {
        ctx.request_repaint();
    }
    (open || value > 0.0).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ctx: &Context, time: f64, mut run: impl FnMut(&Context) -> f32) -> f32 {
        let input = egui::RawInput {
            time: Some(time),
            ..egui::RawInput::default()
        };
        let mut value = 0.0;
        let mut output = ctx.run_pass(input, |ctx| value = run(ctx));
        output.textures_delta.clear();
        value
    }

    #[test]
    fn the_soft_stop_arrives_without_passing_and_the_overshoot_passes_a_little() {
        for curve in [Curve::SoftStop, Curve::Overshoot] {
            assert_eq!(curve.at(0.0), 0.0);
            assert_eq!(curve.at(1.0), 1.0);
        }
        let most = |curve: Curve| {
            (0..=100)
                .map(|i| curve.at(i as f32 / 100.0))
                .fold(0.0, f32::max)
        };
        assert!(most(Curve::SoftStop) <= 1.0);
        let over = most(Curve::Overshoot);
        assert!(over > 1.02 && over < 1.2, "{over}");
        // A soft stop is most of the way there early.
        assert!(Curve::SoftStop.at(0.3) > 0.8);
    }

    #[test]
    fn a_value_moves_to_its_new_target_over_its_time_whatever_the_frame_rate() {
        let id = Id::unique("x");
        let value = |ctx: &Context, target| follow(ctx, id, target, 1.0, Curve::SoftStop);
        for frames in [4, 240] {
            let ctx = Context::default();
            assert_eq!(at(&ctx, 0.0, |c| value(c, 0.0)), 0.0);
            assert_eq!(at(&ctx, 1.0, |c| value(c, 10.0)), 0.0, "it starts here");
            let mut middle = 0.0;
            for frame in 1..=frames / 2 {
                let time = 1.0 + f64::from(frame) / f64::from(frames);
                middle = at(&ctx, time, |c| value(c, 10.0));
            }
            assert!((middle - 10.0 * Curve::SoftStop.at(0.5)).abs() < 1e-3);
            assert_eq!(at(&ctx, 2.5, |c| value(c, 10.0)), 10.0);
        }
    }

    #[test]
    fn with_reduce_motion_nothing_takes_time() {
        let ctx = Context::default();
        set_reduce_motion(&ctx, true);
        let id = Id::unique("x");
        at(&ctx, 0.0, |c| follow(c, id, 0.0, 1.0, Curve::Overshoot));
        assert_eq!(
            at(&ctx, 0.01, |c| follow(c, id, 5.0, 1.0, Curve::Overshoot)),
            5.0
        );
        assert_eq!(
            at(&ctx, 0.02, |c| arrive(
                c,
                Id::unique("a"),
                3.0,
                1.0,
                Curve::SoftStop
            )),
            1.0
        );
        let shown =
            |c: &Context, open| presence(c, Id::unique("p"), open, 1.0, 1.0).unwrap_or(-1.0);
        assert_eq!(at(&ctx, 0.03, |c| shown(c, true)), 1.0);
        assert_eq!(at(&ctx, 0.04, |c| shown(c, false)), -1.0, "gone at once");
    }

    #[test]
    fn something_that_leaves_is_there_until_its_leaving_is_over() {
        let ctx = Context::default();
        let shown =
            |c: &Context, open| presence(c, Id::unique("p"), open, 0.5, 0.25).unwrap_or(-1.0);
        assert_eq!(at(&ctx, 0.0, |c| shown(c, true)), 0.0);
        assert!((at(&ctx, 0.25, |c| shown(c, true)) - 0.5).abs() < 1e-3);
        assert_eq!(at(&ctx, 1.0, |c| shown(c, true)), 1.0);
        assert!((at(&ctx, 1.125, |c| shown(c, false)) - 0.5).abs() < 1e-3);
        assert_eq!(at(&ctx, 1.5, |c| shown(c, false)), -1.0);
    }
}
