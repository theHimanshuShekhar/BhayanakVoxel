//! Blocks close over the screen and open again between the menu and a World (#832,
//! `docs/menus.md`, "Movement"). With Reduce motion there is no wipe.

use egui::{Color32, Context, Id, LayerId, Order, Rect, Stroke, StrokeKind, pos2, vec2};

use super::motion::{self, Curve};
use super::theme;

/// Blocks across and down, as drawn for 1280×720.
const ACROSS: u32 = 20;
const DOWN: u32 = 12;
/// The most one frame moves the wipe on, in seconds: a frame that hitches (a World closing) does
/// not jump over the blocks opening.
const MOST: f32 = 1.0 / 20.0;

/// What is to happen while the blocks are closed, and how far the wipe has come.
#[derive(Debug)]
pub struct Wipe<T> {
    at: f32,
    then: Option<T>,
    up: bool,
}

impl<T> Default for Wipe<T> {
    fn default() -> Self {
        Self {
            at: 0.0,
            then: None,
            up: false,
        }
    }
}

impl<T> Wipe<T> {
    /// Whether the blocks are on the screen. Nothing else takes input then.
    pub fn is_up(&self) -> bool {
        self.up
    }

    /// Starts a wipe, with `then` to be done when the screen is covered. With `still` (Reduce
    /// motion) there is none, and `then` comes straight back to be done now. While a wipe is up,
    /// a second one is not taken.
    pub fn start(&mut self, then: T, still: bool) -> Option<T> {
        if still {
            return Some(then);
        }
        if !self.up {
            self.up = true;
            self.at = 0.0;
            self.then = Some(then);
        }
        None
    }

    /// Moves the wipe on by `seconds`, and gives what is to be done once the screen is covered.
    pub fn step(&mut self, seconds: f32) -> Option<T> {
        if !self.up {
            return None;
        }
        let before = self.at;
        self.at += seconds.clamp(0.0, MOST) / motion::WIPE;
        if self.at >= 1.0 {
            self.up = false;
        }
        // The frame that reaches the middle draws the screen covered before the work is done.
        if before >= 0.5 {
            self.then.take()
        } else {
            None
        }
    }

    /// Draws the blocks over everything.
    pub fn paint(&self, ctx: &Context) {
        if !self.up {
            return;
        }
        ctx.request_repaint();
        let window = ctx.content_rect();
        let painter = ctx.layer_painter(LayerId::new(Order::Foreground, Id::unique("menu-wipe")));
        let s = theme::unit(ctx);
        let size = vec2(
            window.width() / ACROSS as f32,
            window.height() / DOWN as f32,
        );
        for row in 0..DOWN {
            for column in 0..ACROSS {
                let full = block(column, row, self.at);
                if full <= 0.0 {
                    continue;
                }
                let noise = noise(column, row);
                let centre =
                    window.min + vec2((column as f32 + 0.5) * size.x, (row as f32 + 0.5) * size.y);
                // A little over, so that closed blocks leave no seam.
                let rect = Rect::from_center_size(
                    pos2(centre.x, centre.y),
                    (size + vec2(1.0, 1.0)) * full,
                );
                let shade = 10 + (noise * 14.0) as u8;
                let fill = Color32::from_rgb(shade, shade - 2, shade + 8);
                painter.rect_filled(rect, 0.0, fill);
                if full < 0.9 {
                    painter.rect_stroke(
                        rect,
                        0.0,
                        Stroke::new(s, theme::ACCENT.gamma_multiply((1.0 - full) * 0.8)),
                        StrokeKind::Inside,
                    );
                }
            }
        }
    }
}

/// How large the block at `column`, `row` is (0 to 1) when `at` of the wipe has passed: they
/// close from the top left, are all closed at the middle, and open the same way.
fn block(column: u32, row: u32, at: f32) -> f32 {
    let delay = (column as f32 / ACROSS as f32 + row as f32 / DOWN as f32) / 2.0 * 0.22
        + noise(column, row) * 0.06;
    let ease = |t: f32| Curve::SoftStop.at(t);
    if at < 0.5 {
        ease((at - delay) / 0.2)
    } else {
        1.0 - ease((at - 0.55 - delay) / 0.24)
    }
}

/// A number from 0 to 1 that is the same for a block every time.
fn noise(column: u32, row: u32) -> f32 {
    let mixed = (column.wrapping_mul(73_856_093) ^ row.wrapping_mul(19_349_663)) >> 3;
    (mixed % 1000) as f32 / 999.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_work_is_done_once_and_only_while_every_block_is_closed() {
        let mut wipe = Wipe::default();
        assert_eq!(wipe.start(7, false), None);
        assert_eq!(wipe.start(8, false), None, "a second wipe is not taken");
        let mut done = Vec::new();
        while wipe.is_up() {
            // A frame of any length, a hitch too.
            if let Some(then) = wipe.step(3.0) {
                for row in 0..DOWN {
                    for column in 0..ACROSS {
                        assert!(block(column, row, 0.5) > 0.99);
                    }
                }
                done.push(then);
            }
        }
        assert_eq!(done, [7]);
        for row in 0..DOWN {
            for column in 0..ACROSS {
                assert!(block(column, row, 0.0) <= 0.0);
                assert!(block(column, row, 1.0) < 0.02);
            }
        }
    }

    #[test]
    fn with_reduce_motion_the_work_is_done_at_once() {
        let mut wipe = Wipe::default();
        assert_eq!(wipe.start(7, true), Some(7));
        assert!(!wipe.is_up());
    }
}
