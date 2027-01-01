//! What a full menu costs in a frame (`client menu-test --frames N`): N frames with nothing on the
//! screen, then N with the whole test page, its folding groups open and a toast up.

use std::fmt::Write;

/// Frames left out at the start of each part: the ground fills in, the page arrives, and the GPU's
/// timers answer a few frames late.
const SETTLE: usize = 600;

/// One frame's times in ms. The GPU's are `None` until its timers answer.
#[derive(Clone, Copy, Debug, Default)]
pub struct Frame {
    /// Laying the page out, in egui.
    pub egui: f64,
    /// Making its triangles.
    pub tessellate: f64,
    /// The GPU's pass that paints over the picture.
    pub overlay_gpu: Option<f64>,
    pub gpu: Option<f64>,
    /// From one frame to the next.
    pub wall: Option<f64>,
}

/// A run in progress.
pub struct Measure {
    frames: usize,
    drawn: usize,
    menu: bool,
    samples: Vec<Frame>,
    report: String,
}

impl Measure {
    pub fn new(frames: usize) -> Self {
        Self {
            frames: frames.max(1),
            drawn: 0,
            menu: false,
            samples: Vec::new(),
            report: String::new(),
        }
    }

    /// Whether the page is drawn in this part.
    pub fn shows_page(&self) -> bool {
        self.menu
    }

    /// Takes one frame's times. The report, once both parts are done.
    pub fn record(&mut self, frame: Frame) -> Option<String> {
        self.drawn += 1;
        if self.drawn <= SETTLE {
            return None;
        }
        self.samples.push(frame);
        if self.samples.len() < self.frames {
            return None;
        }
        let part = if self.menu { "full menu" } else { "no menu" };
        let _ = writeln!(self.report, "{part}, {} frames (ms):", self.samples.len());
        type Pick = fn(&Frame) -> Option<f64>;
        let rows: [(&str, Pick); 5] = [
            ("egui (CPU)", |f| Some(f.egui)),
            ("tessellate (CPU)", |f| Some(f.tessellate)),
            ("overlay pass (GPU)", |f| f.overlay_gpu),
            ("all passes (GPU)", |f| f.gpu),
            ("frame to frame", |f| f.wall),
        ];
        for (name, pick) in rows {
            let mut values: Vec<f64> = self.samples.iter().filter_map(pick).collect();
            values.sort_by(f64::total_cmp);
            let at = |share: f64| {
                values.get(
                    ((values.len() as f64 * share) as usize).min(values.len().saturating_sub(1)),
                )
            };
            match (at(0.5), at(0.95), at(1.0)) {
                (Some(median), Some(high), Some(most)) => {
                    let _ = writeln!(
                        self.report,
                        "  {name:<20} median {median:7.3}  p95 {high:7.3}  max {most:7.3}"
                    );
                }
                _ => {
                    let _ = writeln!(self.report, "  {name:<20} not measured");
                }
            }
        }
        if self.menu {
            return Some(std::mem::take(&mut self.report));
        }
        self.menu = true;
        self.drawn = 0;
        self.samples.clear();
        None
    }
}
