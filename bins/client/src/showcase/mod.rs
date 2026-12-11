//! The showcase tooling (#364): a scripted camera that flies the Planet on its own, for a video of it.
//!
//! - [`script`]: the TOML a flight is written in, and [`flight`] and [`spline`]: the camera's path
//!   through it, a pure function of the time (deterministic, ADR 0003).
//! - `client flythrough PATH.toml`: in the window in real time ([`crate::App`]), or offline as
//!   numbered PNG frames ([`offline`]).
//!
//! `docs/showcase.md` says how to record a video.

pub mod flight;
pub mod script;
pub mod spline;
