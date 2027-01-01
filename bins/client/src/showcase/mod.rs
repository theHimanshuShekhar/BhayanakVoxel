//! The showcase tooling (#364): a scripted camera that flies the Planet on its own, for a video of it.
//!
//! - [`script`]: the TOML a flight is written in, and [`flight`] and [`spline`]: the camera's path
//!   through it, a pure function of the time (deterministic, ADR 0003).
//! - `client flythrough PATH.toml`: in the window in real time ([`crate::App`]), or offline as
//!   numbered PNG frames ([`offline`]).
//!
//! `docs/showcase.md` says how to record a video.

pub mod farview;
mod farview_probe;
pub mod flight;
pub mod offline;
pub mod places;
pub mod script;
pub mod spline;
pub mod window;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

const USAGE: &str = "usage: client flythrough PATH.toml [options]\n  \
In the window, in real time (for a screen recording):\n  \
  --warm        first fly the path fast, waiting for the streaming at every half second, and log where it is slow\n  \
  --hide-ui     start with the overlay hidden (F1 shows and hides it)\n  \
Offline, numbered PNG frames at a fixed rate and size, each settled (no window, no real time):\n  \
  --offline --out DIR\n  \
  --warm        a pass along the path first that wakes the streaming and logs where it is slow\n  \
  --from S --to S   only the seconds of the flight from S to S; --stride N   every Nth frame\n  \
  --size WxH --fps N   in place of the script's [flight] size and fps\n  \
  --view-only   a frame is settled when what is in view is full (#786)\n  \
  --wait-budget S  the longest the whole run waits; then frames are drawn as they are (#786)\n  \
  --stall-cap S    the longest to wait for the streaming to catch up to a frame, and to the start (default 600)\n  \
  --warm-cap S     the longest the warm pass waits at a point (default 30)\n  \
  --max-unsettled N   stop after N frames (or warm points) in a row that the streaming did not catch up to (default 8)\n  \
  --hole-every N   frames between looks for holes (default 1: every frame; more is a sample, and the log says so)\n  \
  --short          a smoke test: the test Planet, 64x36, three frames\n  \
The exit status is 2 if an offline frame was drawn before the streaming caught up, with a hole, or with the camera in the ground.\n  \
See docs/showcase.md.";

/// What `client flythrough` was asked to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Offline(offline::Run),
    Window(WindowRun),
}

/// The window's flythrough.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowRun {
    pub script: PathBuf,
    pub warm: bool,
    pub hide_ui: bool,
}

pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Command, String> {
    let mut script = None;
    let (mut offline_mode, mut out, mut warm, mut hide_ui, mut short) =
        (false, None, false, false, false);
    let (mut from, mut to, mut stride, mut size, mut fps) = (None, None, 1u32, None, None);
    let (mut stall_cap, mut warm_cap, mut hole_every) = (600.0f64, offline::WARM_CAP_S, 1u32);
    let mut max_unsettled = offline::MAX_UNSETTLED;
    let (mut view_only, mut wait_budget) = (false, None);
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = |what: &str| args.next().ok_or(format!("{arg} needs {what}\n{USAGE}"));
        let bad = |what: &str| format!("{arg} is {what}\n{USAGE}");
        match arg.as_str() {
            "--offline" => offline_mode = true,
            "--out" => out = Some(PathBuf::from(value("a directory")?)),
            "--warm" => warm = true,
            "--hide-ui" => hide_ui = true,
            "--short" => short = true,
            "--view-only" => view_only = true,
            "--wait-budget" => {
                wait_budget = Some(Duration::from_secs_f64(
                    value("seconds")?
                        .parse()
                        .ok()
                        .filter(|&s: &f64| s >= 0.0 && s.is_finite())
                        .ok_or_else(|| bad("seconds"))?,
                ))
            }
            "--from" => {
                from = Some(
                    value("seconds")?
                        .parse::<f64>()
                        .map_err(|_| bad("seconds"))?,
                )
            }
            "--to" => {
                to = Some(
                    value("seconds")?
                        .parse::<f64>()
                        .map_err(|_| bad("seconds"))?,
                )
            }
            "--stride" => {
                stride = value("a count")?
                    .parse()
                    .ok()
                    .filter(|&n| n > 0)
                    .ok_or_else(|| bad("a count above 0"))?
            }
            "--fps" => {
                fps = Some(
                    value("a rate")?
                        .parse::<u32>()
                        .ok()
                        .filter(|&n| n > 0)
                        .ok_or_else(|| bad("a rate above 0"))?,
                )
            }
            "--size" => {
                let v = value("WxH")?;
                let (w, h) = v.split_once('x').ok_or_else(|| bad("WxH"))?;
                let (w, h) = (
                    w.parse::<u32>().map_err(|_| bad("WxH"))?,
                    h.parse::<u32>().map_err(|_| bad("WxH"))?,
                );
                if w == 0 || h == 0 {
                    return Err(bad("WxH, not zero"));
                }
                size = Some((w, h));
            }
            "--stall-cap" => {
                stall_cap = value("seconds")?
                    .parse()
                    .ok()
                    .filter(|&s: &f64| s > 0.0)
                    .ok_or_else(|| bad("seconds above 0"))?
            }
            "--warm-cap" => {
                warm_cap = value("seconds")?
                    .parse()
                    .ok()
                    .filter(|&s: &f64| s > 0.0)
                    .ok_or_else(|| bad("seconds above 0"))?
            }
            "--max-unsettled" => {
                max_unsettled = value("a count")?
                    .parse()
                    .ok()
                    .filter(|&n| n > 0)
                    .ok_or_else(|| bad("a count above 0"))?
            }
            "--hole-every" => {
                hole_every = value("a count")?
                    .parse()
                    .ok()
                    .filter(|&n| n > 0)
                    .ok_or_else(|| bad("a count above 0"))?
            }
            "--help" | "-h" => return Err(USAGE.to_string()),
            other if other.starts_with("--") => {
                return Err(format!("unknown argument {other}\n{USAGE}"));
            }
            path => {
                if script.replace(PathBuf::from(path)).is_some() {
                    return Err(format!("one script, not two\n{USAGE}"));
                }
            }
        }
    }
    let script = script.ok_or(format!("a script is needed\n{USAGE}"))?;
    if offline_mode || out.is_some() {
        let out = out.ok_or(format!("--offline needs --out DIR\n{USAGE}"))?;
        return Ok(Command::Offline(offline::Run {
            script,
            out,
            from,
            to,
            stride,
            warm,
            stall_cap: Duration::from_secs_f64(stall_cap),
            warm_cap: Duration::from_secs_f64(warm_cap),
            max_unsettled,
            hole_every,
            short,
            size,
            fps,
            view_only,
            wait_budget,
        }));
    }
    if from.is_some() || to.is_some() || stride != 1 || size.is_some() || fps.is_some() || short {
        return Err(format!(
            "--from, --to, --stride, --size, --fps and --short are the offline mode's: add --offline --out DIR\n{USAGE}"
        ));
    }
    Ok(Command::Window(WindowRun {
        script,
        warm,
        hide_ui,
    }))
}

/// Runs the offline mode (`client flythrough --offline`).
pub fn main_offline(run: &offline::Run) -> ExitCode {
    match offline::run(run) {
        Ok(0) => ExitCode::SUCCESS,
        Ok(status) => ExitCode::from(status),
        Err(e) => {
            eprintln!("flythrough: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Command, String> {
        super::parse(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn a_script_alone_is_the_window_run() {
        assert_eq!(
            parse(&["a.toml", "--warm", "--hide-ui"]).unwrap(),
            Command::Window(WindowRun {
                script: "a.toml".into(),
                warm: true,
                hide_ui: true
            })
        );
    }

    #[test]
    fn out_makes_it_offline_with_the_options() {
        let Command::Offline(run) = parse(&[
            "a.toml", "--out", "d", "--from", "2", "--to", "5", "--stride", "6", "--size",
            "640x360",
        ])
        .unwrap() else {
            panic!()
        };
        assert_eq!(
            (run.from, run.to, run.stride, run.size),
            (Some(2.0), Some(5.0), 6, Some((640, 360)))
        );
        // Every frame is looked at for holes unless a sample is asked for, and a stuck warm pass
        // gives up at 30 s a point where a frame waits up to 600 s.
        assert_eq!(run.hole_every, 1);
        assert_eq!(run.stall_cap, Duration::from_secs(600));
        assert_eq!(run.warm_cap, Duration::from_secs(30));
        assert_eq!(run.max_unsettled, 8);
    }

    #[test]
    fn mistakes_are_refused_with_the_usage() {
        for args in [
            &[][..],
            &["a.toml", "b.toml"],
            &["a.toml", "--offline"],
            &["a.toml", "--stride", "0", "--out", "d"],
            &["a.toml", "--max-unsettled", "0", "--out", "d"],
            &["a.toml", "--warm-cap", "0", "--out", "d"],
            &["a.toml", "--size", "0x10", "--out", "d"],
            &["a.toml", "--fps", "x", "--out", "d"],
            &["a.toml", "--from", "2"],
            &["a.toml", "--nope"],
        ] {
            assert!(parse(args).unwrap_err().contains("usage"), "{args:?}");
        }
    }
}
