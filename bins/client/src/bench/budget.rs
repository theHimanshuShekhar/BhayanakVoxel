//! Per-pass time budgets, read from a TOML file, and what a measurement means against one.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The default budgets, which are in the executable so that the bench needs no files beside it.
pub const EMBEDDED: &str = include_str!("../../bench-budgets.toml");

/// Exit status of a bench run in which some pass is over its budget. (1 is an error, such as a
/// missing GPU or an unreadable budgets file.)
pub const EXIT_OVER_BUDGET: u8 = 2;

/// The ways of drawing that the bench runs, which `gpu_total` has budgets for.
const MODES: [&str; 2] = ["primary", "reference"];

/// Budgets in milliseconds of GPU time per frame, compared with the mean over the run.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Budgets {
    /// By pass name, wherever the pass runs.
    #[serde(default)]
    pub passes: BTreeMap<String, f64>,
    /// For the GPU total of one profiler frame, by mode (`primary`, `reference`). In reference
    /// mode that is one sample.
    #[serde(default)]
    pub gpu_total: BTreeMap<String, f64>,
    /// The gates of the real-time streaming mode (`--streaming --real-time`, #162). Every key is
    /// required when the table is there, so that a missing one does not turn a gate off.
    #[serde(default)]
    pub streaming: Option<StreamingBudgets>,
    /// The gates of the cloud cases (`--clouds`, #335). Every key is required when the table is
    /// there, and `--clouds` refuses a budgets file without it.
    #[serde(default)]
    pub clouds: Option<CloudBudgets>,
}

/// What the cloud cases are held to (`docs/clouds.md`, "The gates"; ADR 0013): the `clouds` pass's
/// mean over each case, and each case's frame p99.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloudBudgets {
    /// The pass's mean GPU time over a case, on the default profile, in milliseconds: 2.0, at the
    /// ceiling of the tiers (the 4090).
    pub mean_ms: f64,
    /// The same under the low-end profile ([`machine::Profile::is_low_end`]), where the pass runs at
    /// the floor: 0.25 ms of floor work (about 3 ms on a GTX 1650, estimated).
    pub low_end_mean_ms: f64,
    /// A case's frame time, p99, in milliseconds: a 60 Hz frame, the real-time mode's limit.
    pub frame_p99_ms: f64,
}

/// What the real-time streaming mode is held to: the worst of its runs must be within each.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StreamingBudgets {
    /// Frame time, p99 over the frames of each path: milliseconds (a 60 Hz frame).
    pub frame_time_p99_ms: f64,
    /// CPU time of the frame thread, p99: milliseconds.
    pub frame_cpu_p99_ms: f64,
    /// Holes found by the scene thread's looks, summed: none.
    pub holes: u64,
    /// The scene the client draws from, at its most: MiB of its buffers in use. The scene cannot
    /// actually grow past about 2 GiB today: wgpu caps a storage buffer binding at 2 GiB - 1, so
    /// the bricks buffer has to be split into pages first (a ticket for that is being filed).
    pub scene_mib: f64,
    /// The same for a run on the low-end profile ([`machine::Profile::is_low_end`]): 512 MiB, held
    /// to instead of [`StreamingBudgets::scene_mib`]. The low-end run holds about 216 MiB today
    /// (hardware research, PR #428), so 512 MiB catches a regression; its 4 GB VRAM also cannot
    /// hold a 4 GiB scene beside its framebuffers.
    pub low_end_scene_mib: f64,
    /// Soft misses under the camera (ADR 0009, #168): the frames, summed over the flight at 2 m,
    /// the flight at 50 m, the vertical take-off and the 180 degree turn, in which the ground
    /// straight below **the frame's camera** is drawn coarser than the speed-scaled bands ask at
    /// its distance: none. (The scene thread's own count, against the scene's lagging camera, is
    /// reported and not gated.)
    pub camera_soft_miss_frames: u64,
    /// How far behind the camera the scene that is drawn is, in `d0`, at the most over the four
    /// flights. **The limit is main's** (7.81 `d0` on the 4090 at 50 m) plus a margin, for now: it
    /// is to tighten to about 2 once the follow fixes land (see `docs/agents/benchmarking.md`).
    pub scene_lag_d0_max: f64,
    /// The spawn ring: seconds to make the 20 m of full detail round the Spawn (#168: 2 s), which
    /// is where the player has control (ADR 0009).
    pub spawn_ring_s: f64,
    /// Time to control as the player sees it: seconds from the world map being ready to the window
    /// opening, which is the spawn ring, the part of the Guard that a camera within 2 km of the
    /// Spawn could see (so that nothing visible past the ring is sky) and the first scene: 5 s
    /// (owner, 2026-11-28, #247; 2 s from #220 until then), which makes the rest of the Guard in the
    /// background.
    pub time_to_control_s: f64,
    /// The time to control that a run on the low-end profile ([`machine::Profile::is_low_end`]) is
    /// held to instead: 15 s (owner, 2026-11-28, #247). The generator is the same on every machine
    /// (ADR 0003), so a low-end PC pays for the terrain with time, and must never fail, stall or run
    /// out of memory.
    pub low_end_time_to_control_s: f64,
    /// The spawn ring's limit for a run on the low-end profile, held to instead of
    /// [`StreamingBudgets::spawn_ring_s`]: 13.5 s (owner, 2026-11-29, #287). The ring is part of the
    /// time to control, so on the low end the 15 s of that gate is the binding one, as the 5 s of it
    /// is on the 4090, and the ring's own limit is the share of it that leaves the Guard's visible
    /// part and the first scene (1.5 s) their time.
    pub low_end_spawn_ring_s: f64,
    /// Settle time: seconds from the camera stopping after a flight of 50 m/s to a scene that is
    /// at the camera, has no soft miss and nothing left to look at again for the bands: main's
    /// 47.8 s on the 4090 plus 15%.
    pub settle_s: f64,
    /// Primary's `gi` pass in the real-time run (#54), on the full-size Planet where the GPU bench's
    /// small one cannot show it: the mean GPU milliseconds of the worst path (the pass's own
    /// budget, 1.5 ms, which the stepped bench holds on its small flight) ...
    pub gi_mean_ms: f64,
    /// ... and its 99th percentile in the worst path, **well under 3 ms**: the bursts of the cache's
    /// misses are what make a frame long, and a mean cannot see them.
    pub gi_p99_ms: f64,
}

impl Budgets {
    pub fn parse(text: &str) -> Result<Self, String> {
        let budgets: Self = toml::from_str(text).map_err(|e| e.to_string())?;
        if let Some(s) = &budgets.streaming {
            for (name, value) in [
                ("frame_time_p99_ms", s.frame_time_p99_ms),
                ("frame_cpu_p99_ms", s.frame_cpu_p99_ms),
                ("scene_mib", s.scene_mib),
                ("low_end_scene_mib", s.low_end_scene_mib),
                ("scene_lag_d0_max", s.scene_lag_d0_max),
                ("spawn_ring_s", s.spawn_ring_s),
                ("time_to_control_s", s.time_to_control_s),
                ("low_end_time_to_control_s", s.low_end_time_to_control_s),
                ("low_end_spawn_ring_s", s.low_end_spawn_ring_s),
                ("settle_s", s.settle_s),
                ("gi_mean_ms", s.gi_mean_ms),
                ("gi_p99_ms", s.gi_p99_ms),
            ] {
                if !(value.is_finite() && value > 0.0) {
                    return Err(format!(
                        "the budget `streaming.{name}` is {value}, which is not a positive number"
                    ));
                }
            }
        }
        if let Some(c) = &budgets.clouds {
            for (name, value) in [
                ("mean_ms", c.mean_ms),
                ("low_end_mean_ms", c.low_end_mean_ms),
                ("frame_p99_ms", c.frame_p99_ms),
            ] {
                if !(value.is_finite() && value > 0.0) {
                    return Err(format!(
                        "the budget `clouds.{name}` is {value}, which is not a positive number"
                    ));
                }
            }
        }
        if let Some(mode) = budgets
            .gpu_total
            .keys()
            .find(|m| !MODES.contains(&m.as_str()))
        {
            return Err(format!(
                "`gpu_total.{mode}` is not a mode; the modes are {}",
                MODES.join(" and ")
            ));
        }
        for (name, ms) in budgets.passes.iter().chain(&budgets.gpu_total) {
            if !(ms.is_finite() && *ms > 0.0) {
                return Err(format!(
                    "the budget of `{name}` is {ms}, which is not a positive number of milliseconds"
                ));
            }
        }
        Ok(budgets)
    }
}

/// Where a measurement stands against its budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    Within,
    Over,
    /// Nothing declares a budget for it.
    NoBudget,
    /// There is a budget but the pass has no times to hold it to: the GPU cannot time passes.
    NoData,
}

impl Status {
    /// Whether this fails the run: a pass over budget, or one that could not be checked, which
    /// must not pass the merge gate by default.
    pub fn fails(self) -> bool {
        matches!(self, Status::Over | Status::NoData)
    }
}

/// A budget is met when the mean is at most the budget.
pub fn status(budget: Option<f64>, mean_ms: Option<f64>) -> Status {
    match (budget, mean_ms) {
        (None, _) => Status::NoBudget,
        (Some(_), None) => Status::NoData,
        (Some(budget), Some(mean)) if mean <= budget => Status::Within,
        (Some(_), Some(_)) => Status::Over,
    }
}

/// The exit status of a run: non-zero if any of `statuses` fails, unless `no_fail`.
pub fn exit_code(statuses: &[Status], no_fail: bool) -> u8 {
    if !no_fail && statuses.iter().any(|s| s.fails()) {
        EXIT_OVER_BUDGET
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_low_ends_gpu_memory_budgets_fit_under_the_gpu_memory_cap() {
        let budgets = Budgets::parse(EMBEDDED).unwrap();
        let streaming = budgets.streaming.expect("the budgets have [streaming]");
        let profile = machine::Profile::LOW_END;
        let cap = profile
            .gpu_memory_cap()
            .expect("the low end knows its video memory");
        let mib = |bytes: u64| bytes as f64 / machine::MIB as f64;
        // The cloud march's images are sized from the same 4 GiB: 128 MiB.
        let images = render::clouds::march_image_budget(&profile);
        assert_eq!(mib(images), 128.0);
        assert_eq!(mib(cap), 4096.0);
        // With the low-end streaming scene's gate (512 MiB in the budgets file), the two are under
        // a quarter of the 4 GiB the client may allocate.
        assert!(streaming.low_end_scene_mib > 0.0);
        assert!(
            streaming.low_end_scene_mib + mib(images) < mib(cap) / 4.0,
            "low-end scene gate {} MiB + images {} MiB against cap {} MiB",
            streaming.low_end_scene_mib,
            mib(images),
            mib(cap)
        );
    }

    #[test]
    fn a_mean_up_to_the_budget_is_within_and_above_it_is_over() {
        assert_eq!(status(Some(1.0), Some(0.4)), Status::Within);
        assert_eq!(status(Some(1.0), Some(1.0)), Status::Within);
        assert_eq!(status(Some(1.0), Some(1.0001)), Status::Over);
    }

    #[test]
    fn a_pass_without_a_budget_is_never_over() {
        assert_eq!(status(None, Some(1000.0)), Status::NoBudget);
        assert_eq!(status(None, None), Status::NoBudget);
    }

    #[test]
    fn a_budget_with_nothing_measured_is_no_data_rather_than_a_pass() {
        assert_eq!(status(Some(1.0), None), Status::NoData);
    }

    #[test]
    fn over_budget_fails_the_run_unless_told_not_to() {
        use Status::*;
        let ok = [Within, NoBudget, Within];
        let over = [Within, Over, NoBudget];
        assert_eq!(exit_code(&ok, false), 0);
        assert_eq!(exit_code(&[], false), 0);
        assert_eq!(exit_code(&over, false), EXIT_OVER_BUDGET);
        assert_ne!(EXIT_OVER_BUDGET, 0);
        assert_eq!(exit_code(&over, true), 0);
        assert_eq!(exit_code(&ok, true), 0);
    }

    #[test]
    fn a_budget_that_could_not_be_checked_fails_the_run_too() {
        assert_eq!(exit_code(&[Status::NoData], false), EXIT_OVER_BUDGET);
        assert_eq!(exit_code(&[Status::NoData], true), 0);
    }

    #[test]
    fn a_budgets_file_is_per_pass_and_per_mode_totals() {
        let budgets = Budgets::parse(
            "# comment\n[passes]\nprimary = 1.0\nreference = 25\n[gpu_total]\nprimary = 8.6\n",
        )
        .unwrap();
        assert_eq!(budgets.passes["primary"], 1.0);
        assert_eq!(budgets.passes["reference"], 25.0);
        assert_eq!(budgets.gpu_total["primary"], 8.6);
        assert_eq!(Budgets::parse("").unwrap(), Budgets::default());
    }

    #[test]
    fn bad_budgets_files_are_errors_not_silently_ignored() {
        // A misspelt table would otherwise declare no budgets at all.
        assert!(Budgets::parse("[pass]\nprimary = 1.0").is_err());
        assert!(Budgets::parse("[passes]\nprimary = 'fast'").is_err());
        assert!(Budgets::parse("[passes]\nprimary = 0").is_err());
        assert!(Budgets::parse("[passes]\nprimary = -1.0").is_err());
        assert!(Budgets::parse("[passes]\nprimary = nan").is_err());
        assert!(Budgets::parse("[gpu_total]\nprimry = 8.6").is_err());
        assert!(Budgets::parse("not toml").is_err());
    }

    #[test]
    fn the_embedded_budgets_parse_and_hold_the_passes_that_exist() {
        let budgets = Budgets::parse(EMBEDDED).unwrap();
        assert_eq!(budgets.passes["primary"], 1.0, "Primary visibility, #10");
        assert_eq!(budgets.passes["upscale"], 0.5, "Upscale, #10");
        assert!(budgets.passes.contains_key("reference"));
        // A mean over all the frames lets an Edit hitch hide; the longest Edit does not (#156).
        assert_eq!(budgets.passes["edits"], 1.0);
        assert_eq!(budgets.passes["edit_frame_thread"], 4.0);
        assert!(budgets.gpu_total.contains_key("primary"));
        // The gates of the real-time streaming mode (#162; #168 added the last three, the settle's
        // limit proposed).
        assert_eq!(
            budgets.streaming,
            Some(StreamingBudgets {
                frame_time_p99_ms: 16.7,
                frame_cpu_p99_ms: 8.0,
                holes: 0,
                scene_mib: 4096.0,
                low_end_scene_mib: 512.0,
                camera_soft_miss_frames: 0,
                scene_lag_d0_max: 8.0,
                spawn_ring_s: 4.5,
                time_to_control_s: 5.0,
                low_end_time_to_control_s: 15.0,
                low_end_spawn_ring_s: 13.5,
                settle_s: 55.0,
                gi_mean_ms: 1.5,
                gi_p99_ms: 3.0,
            })
        );
    }

    #[test]
    fn the_clouds_table_is_the_cases_gates_and_needs_every_key_and_positive_numbers() {
        let embedded = Budgets::parse(EMBEDDED).unwrap();
        assert_eq!(
            embedded.clouds,
            Some(CloudBudgets {
                mean_ms: 2.0,
                low_end_mean_ms: 0.25,
                frame_p99_ms: 16.7
            })
        );
        assert_eq!(Budgets::parse("").unwrap().clouds, None);
        for bad in [
            "[clouds]\nmean_ms = 2\nlow_end_mean_ms = 0.25\n",
            "[clouds]\nmean_ms = 0\nlow_end_mean_ms = 0.25\nframe_p99_ms = 16.7\n",
            "[clouds]\nmean_ms = 2\nlow_end_mean_ms = 0.25\nframe_p99_ms = 16.7\nextra = 1\n",
        ] {
            assert!(Budgets::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_streaming_table_needs_every_key_and_positive_numbers_and_is_optional() {
        let table = |body: &str| format!("[streaming]\n{body}");
        let all = "frame_time_p99_ms = 16.7\nframe_cpu_p99_ms = 8\nholes = 0\nscene_mib = 512\nlow_end_scene_mib = 384\ncamera_soft_miss_frames = 0\nscene_lag_d0_max = 8\nspawn_ring_s = 2\ntime_to_control_s = 10\nlow_end_time_to_control_s = 20\nlow_end_spawn_ring_s = 18\nsettle_s = 30\ngi_mean_ms = 1.5\ngi_p99_ms = 3\n";
        let parsed = Budgets::parse(&table(all)).unwrap().streaming.unwrap();
        assert_eq!((parsed.frame_cpu_p99_ms, parsed.holes), (8.0, 0));
        // Without the table there is no gate to hold, which the real-time mode refuses to run on.
        assert_eq!(Budgets::parse("").unwrap().streaming, None);
        // A key that is missing would turn its gate off: it is an error, as a misspelt one is.
        for key in [
            "frame_time_p99_ms",
            "frame_cpu_p99_ms",
            "holes",
            "scene_mib",
            "low_end_scene_mib",
            "camera_soft_miss_frames",
            "scene_lag_d0_max",
            "spawn_ring_s",
            "time_to_control_s",
            "low_end_time_to_control_s",
            "low_end_spawn_ring_s",
            "settle_s",
            "gi_mean_ms",
            "gi_p99_ms",
        ] {
            let without: String = all
                .lines()
                .filter(|l| !l.starts_with(key))
                .map(|l| format!("{l}\n"))
                .collect();
            assert!(Budgets::parse(&table(&without)).is_err(), "without {key}");
        }
        assert!(Budgets::parse(&table(&format!("{all}extra = 1"))).is_err());
        for bad in [
            "frame_time_p99_ms = 0",
            "frame_cpu_p99_ms = -1",
            "scene_mib = nan",
            "low_end_scene_mib = nan",
            "holes = -1",
            "holes = 0.5",
        ] {
            let key = bad.split(' ').next().unwrap();
            let replaced: String = all
                .lines()
                .map(|l| {
                    if l.starts_with(key) {
                        bad.to_string()
                    } else {
                        l.to_string()
                    }
                })
                .map(|l| format!("{l}\n"))
                .collect();
            assert!(Budgets::parse(&table(&replaced)).is_err(), "{bad}");
        }
    }
}
