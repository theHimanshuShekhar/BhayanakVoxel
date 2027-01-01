//! The GPU time that background work (the brick fill and the tile heights, #562) may take: one
//! budget for both. No GPU in it.
//!
//! Behind a loading screen there is no limit. In play a frame's share is the larger of 4 ms and
//! a tenth of the frame's GPU time, and never so much that the frame gets more than a tenth
//! longer. A service claims each batch, says what it takes it to cost when it sends it, and then
//! what it really took; what goes over a frame's share is paid back by the frames after it.
//!
//! What is still in flight when a loading screen goes is charged to the frames after it. A caller
//! that wants none left calls [`Share::wind_down`] before it takes the screen down.
//! The game window does not: it has no GPU maker behind its loading screen, and starts one when
//! play begins.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// The least share of a frame in play, in ms, where the frame has room for it.
const FLOOR_MS: f64 = 4.0;
/// The part of a frame's GPU time that may be taken, and by which a frame may get longer.
const PART: f64 = 0.1;
/// The GPU time of one batch behind a loading screen, in ms.
const LOADING_BATCH_MS: f64 = 40.0;
/// The most that is owed: a batch mismeasured by much does not stop the work for long.
const MOST_DEBT_MS: f64 = 100.0;
/// With no frame for this long the renderer is taken to be stopped.
pub(crate) const NO_FRAME: Duration = Duration::from_millis(250);

/// One budget of GPU time. Its clones are the same budget: the services that are to share one
/// are given the same.
#[derive(Debug, Clone, Default)]
pub struct Share(Arc<Mutex<Budget>>);

#[derive(Debug)]
struct Budget {
    /// When the last frame was told.
    told: Option<Instant>,
    /// What it said of a loading screen; one is up before the first frame.
    loading: bool,
    /// The share of the last frame in play.
    share_ms: f64,
    /// What is left of it; below 0, what is owed.
    credit_ms: f64,
    /// What has been charged since the last frame.
    ours_ms: f64,
    /// The batches claimed and not back yet, and what they are taken to cost.
    flying: usize,
    flying_ms: f64,
    /// A loading screen is about to go: it gets no new batch.
    winding_down: bool,
}

impl Default for Budget {
    fn default() -> Budget {
        Budget {
            told: None,
            loading: true,
            share_ms: FLOOR_MS,
            credit_ms: 0.0,
            ours_ms: 0.0,
            flying: 0,
            flying_ms: 0.0,
            winding_down: false,
        }
    }
}

/// One batch of a service: in flight from its claim until it is dropped.
#[derive(Debug)]
pub(crate) struct Claim {
    share: Share,
    /// What it is taken to cost, once sent.
    ms: f64,
}

impl Claim {
    /// The batch is sent, and is taken to cost `ms`.
    pub fn send(&mut self, ms: f64) {
        self.ms += ms;
        self.share.lock().flying_ms += ms;
        self.share.charge(ms);
    }

    /// What it was taken to cost.
    pub fn ms(&self) -> f64 {
        self.ms
    }

    /// The batch is back and took `gpu_ms`.
    pub fn ran(self, gpu_ms: f64) {
        self.share.charge(gpu_ms - self.ms);
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        let mut budget = self.share.lock();
        budget.flying -= 1;
        budget.flying_ms = (budget.flying_ms - self.ms).max(0.0);
    }
}

/// What a service may send now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Allowance {
    /// The GPU time of the next batch, in ms.
    pub ms: f64,
    /// Nothing of this share is taken yet: one piece of work may go even if it takes more, or
    /// none that takes more than a frame's share would ever go.
    pub whole: bool,
    /// Behind a loading screen: `ms` sizes a batch and limits nothing.
    pub loading: bool,
}

/// The share of a frame in play that took `frame_ms`, `ours_ms` of it our work, and `gpu_ms` of
/// GPU time without it. With no GPU time known, the GPU is taken to be busy all frame.
fn frame_share(frame_ms: f64, gpu_ms: Option<f64>, ours_ms: f64) -> f64 {
    let without = (frame_ms - ours_ms).max(0.0);
    let gpu = gpu_ms.map_or(without, |gpu| gpu.max(0.0).min(without));
    let idle = without - gpu;
    FLOOR_MS.max(PART * gpu).min(idle + PART * without)
}

impl Share {
    fn lock(&self) -> MutexGuard<'_, Budget> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A frame has passed: it took `frame_ms`, its own passes `gpu_ms` of the GPU if known, and
    /// `loading` says a loading screen is up.
    pub(crate) fn frame(&self, frame_ms: f64, gpu_ms: Option<f64>, loading: bool) {
        let mut budget = self.lock();
        budget.told = Some(Instant::now());
        let leaving = budget.loading && !loading;
        budget.loading = loading;
        if loading {
            budget.credit_ms = 0.0;
            budget.ours_ms = 0.0;
            return;
        }
        budget.winding_down = false;
        budget.share_ms = frame_share(frame_ms, gpu_ms, budget.ours_ms);
        // Unused time is not saved.
        budget.credit_ms = budget.share_ms + budget.credit_ms.min(0.0);
        budget.ours_ms = 0.0;
        if leaving {
            // What the loading screen left in flight runs in the frames of play.
            budget.ours_ms = budget.flying_ms;
            budget.credit_ms = (budget.credit_ms - budget.flying_ms).max(-MOST_DEBT_MS);
        }
    }

    /// Call it before taking a loading screen down, once a frame, until it says `true`: no
    /// service of this budget starts another batch behind the screen (in play it changes
    /// nothing), and it says whether no batch is in flight. The next frame in play ends it.
    pub fn wind_down(&self) -> bool {
        let mut budget = self.lock();
        budget.winding_down = budget.loading;
        budget.flying == 0
    }

    /// What may be sent now by a service with nothing in flight (`idle`) or with something;
    /// `None` if nothing may. A renderer stopped in play raises nothing: one batch of a frame's
    /// share at a time.
    pub(crate) fn allow(&self, idle: bool) -> Option<Allowance> {
        let budget = self.lock();
        if budget.loading {
            if budget.winding_down {
                return None;
            }
            return Some(Allowance {
                ms: LOADING_BATCH_MS,
                whole: true,
                loading: true,
            });
        }
        let stopped = budget.told.is_none_or(|told| told.elapsed() >= NO_FRAME);
        let (ms, whole) = match stopped {
            true if idle => (budget.share_ms, true),
            true => return None,
            false if budget.credit_ms > 0.0 => {
                (budget.credit_ms, budget.credit_ms >= budget.share_ms)
            }
            false => return None,
        };
        Some(Allowance {
            ms,
            whole,
            loading: false,
        })
    }

    /// A batch to be put together under `allow`; `None` if that was of a loading screen that
    /// has since gone or is going.
    pub(crate) fn claim(&self, allow: Allowance) -> Option<Claim> {
        let mut budget = self.lock();
        if allow.loading && (!budget.loading || budget.winding_down) {
            return None;
        }
        budget.flying += 1;
        Some(Claim {
            share: self.clone(),
            ms: 0.0,
        })
    }

    /// Takes `ms` of the budget, or gives back what was taken and not used: never more than a
    /// frame's share is there to take.
    fn charge(&self, ms: f64) {
        let mut budget = self.lock();
        if !budget.loading {
            budget.ours_ms = (budget.ours_ms + ms).max(0.0);
            budget.credit_ms = (budget.credit_ms - ms)
                .max(-MOST_DEBT_MS)
                .min(budget.share_ms);
        }
    }

    /// The GPU time a frame has for this work, or a batch behind a loading screen.
    pub(crate) fn per_frame_ms(&self) -> f64 {
        let budget = self.lock();
        if budget.loading {
            LOADING_BATCH_MS
        } else {
            budget.share_ms
        }
    }
}

/// How long the oldest batch in flight has been waited for, in running time: a machine that
/// slept, or stalled for long, counts as one step of it, and the GPU is not given up for that.
#[derive(Debug, Default)]
pub(crate) struct Patience {
    looked: Option<Instant>,
    waited: Duration,
}

/// The most one look adds.
const STEP: Duration = Duration::from_millis(100);

impl Patience {
    /// Looks once more: whether it has now been waited for longer than `give_up`.
    pub fn over(&mut self, give_up: Duration) -> bool {
        self.over_at(Instant::now(), give_up)
    }

    fn over_at(&mut self, now: Instant, give_up: Duration) -> bool {
        if let Some(looked) = self.looked.replace(now) {
            self.waited += now.saturating_duration_since(looked).min(STEP);
        }
        self.waited > give_up
    }

    /// A batch has come back: the next one is waited for from now.
    pub fn start_again(&mut self) {
        *self = Patience::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(share: &Share) -> Option<(f64, bool)> {
        share.allow(true).map(|a| (a.ms, a.whole))
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn a_frame_share_is_4_ms_or_a_tenth_and_lengthens_no_frame_by_more_than_a_tenth() {
        // An idle GPU: 4 ms. A busy one: a tenth of the frame.
        assert!(near(frame_share(16.0, Some(5.0), 0.0), 4.0));
        assert!(near(frame_share(16.0, Some(16.0), 0.0), 1.6));
        assert!(near(frame_share(16.0, Some(13.0), 0.0), 4.0));
        assert!(near(frame_share(16.0, Some(14.0), 0.0), 3.6));
        assert!(near(frame_share(360.0, Some(350.0), 0.0), 35.0));
        // Our own work is not counted as the frame's.
        assert!(near(frame_share(20.0, Some(16.0), 4.0), 1.6));
        // With no GPU time known, it is taken to be busy.
        assert!(near(frame_share(8.0, None, 0.0), 0.8));
        assert!(near(frame_share(360.0, None, 0.0), 36.0));
    }

    #[test]
    fn going_over_is_paid_back_and_unused_time_is_not_saved() {
        let share = Share::default();
        share.frame(16.0, Some(5.0), false);
        assert_eq!(play(&share), Some((4.0, true)));
        share.charge(10.0);
        assert_eq!(play(&share), None);
        // The next frame's own work was 5 ms; ours, 10, is not the frame's.
        share.frame(26.0, Some(5.0), false);
        assert_eq!(play(&share), None);
        share.frame(16.0, Some(5.0), false);
        assert_eq!(play(&share), Some((2.0, false)));
        share.frame(16.0, Some(5.0), false);
        assert_eq!(play(&share), Some((4.0, true)));
        share.charge(1e9);
        // The first has none of its own to share: all of it was ours.
        for _ in 0..(MOST_DEBT_MS / FLOOR_MS) as usize + 2 {
            share.frame(16.0, Some(5.0), false);
        }
        assert_eq!(play(&share), Some((4.0, true)));
    }

    #[test]
    fn clones_are_one_budget_and_loading_has_no_limit() {
        let share = Share::default();
        let other = share.clone();
        // Before the first frame, a loading screen.
        assert!(other.allow(false).is_some_and(|a| a.loading));
        share.charge(1000.0);
        assert!(other.allow(false).is_some_and(|a| a.loading));
        share.frame(16.0, Some(5.0), false);
        other.charge(3.0);
        assert_eq!(play(&share), Some((1.0, false)));
        other.charge(30.0);
        // Loading clears what is owed.
        share.frame(16.0, None, true);
        share.frame(16.0, Some(5.0), false);
        assert_eq!(play(&other), Some((4.0, true)));
    }

    fn send(share: &Share, ms: f64) -> Claim {
        let allow = share.allow(true).expect("an allowance");
        let mut claim = share.claim(allow).expect("a claim");
        claim.send(ms);
        claim
    }

    #[test]
    fn leaving_a_loading_screen_charges_what_is_in_flight() {
        let share = Share::default();
        share.frame(16.0, None, true);
        let claims: Vec<Claim> = (0..3).map(|_| send(&share, 20.0)).collect();
        share.frame(16.0, Some(5.0), false);
        // 60 ms are out: nothing more until the frames have paid them.
        assert_eq!(play(&share), None);
        let mut frames = 1;
        while play(&share).is_none() {
            share.frame(16.0, Some(5.0), false);
            frames += 1;
        }
        assert!((12..=20).contains(&frames), "{frames} frames of 4 ms");
        // Cheaper than taken: no more than a frame's share comes back.
        for claim in claims {
            claim.ran(1.0);
        }
        assert_eq!(play(&share), Some((4.0, true)));
        assert!(share.wind_down());
    }

    #[test]
    fn winding_down_stops_new_batches_until_play_and_says_when_none_is_out() {
        let share = Share::default();
        share.frame(16.0, None, true);
        let claim = send(&share, 40.0);
        let allow = share.allow(true).expect("an allowance");
        assert!(!share.wind_down());
        assert_eq!(share.allow(true), None);
        // An allowance from before is worth nothing.
        assert!(share.claim(allow).is_none());
        // Frames of the loading screen change nothing.
        share.frame(16.0, None, true);
        assert_eq!(share.allow(true), None);
        claim.ran(40.0);
        assert!(share.wind_down());
        share.frame(16.0, Some(5.0), false);
        assert_eq!(play(&share), Some((4.0, true)));
        // In play it stops nothing.
        share.wind_down();
        assert_eq!(play(&share), Some((4.0, true)));
        // Nor does a claim of play that is given up hold anything.
        drop(share.claim(share.allow(true).expect("an allowance")));
        assert!(share.wind_down());
    }

    #[test]
    fn a_stopped_renderer_in_play_gets_one_batch_at_a_time() {
        let share = Share::default();
        share.frame(16.0, Some(5.0), false);
        share.lock().told = Instant::now().checked_sub(NO_FRAME);
        share.charge(50.0);
        assert_eq!(play(&share), Some((4.0, true)));
        assert_eq!(share.allow(false), None);
    }

    #[test]
    fn a_sleep_counts_as_one_step_of_waiting() {
        let start = Instant::now();
        let give_up = Duration::from_secs(5);
        let mut patience = Patience::default();
        assert!(!patience.over_at(start, give_up));
        assert!(!patience.over_at(start + Duration::from_secs(3600), give_up));
        let later = start + Duration::from_secs(3600);
        // 49 more steps make 5 s; the next is over.
        for n in 1..=49 {
            assert!(!patience.over_at(later + STEP * n, give_up), "{n}");
        }
        assert!(patience.over_at(later + STEP * 50, give_up));
        patience.start_again();
        assert!(!patience.over_at(later + STEP * 51, give_up));
    }
}
