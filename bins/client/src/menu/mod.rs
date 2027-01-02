//! The menus' look: fonts, colours, movement and the controls every screen shares (#830,
//! `docs/menus.md`, "Look").
//!
//! A screen does this:
//!
//! 1. [`theme::install_fonts`] once, when the egui context is made, and [`motion::set_reduce_motion`]
//!    with the player's setting (again when the setting changes).
//! 2. Each frame, [`controls::screen`] with [`controls::panel`]s on it, and the controls on those.
//!    [`controls::keep_focus`] on its first control, and [`controls::Toasts::show`] last.
//!
//! Sizes are as drawn for a 1280×720 window, times [`theme::unit`]. The menus use their own named
//! font families and paint themselves, so egui's style, and with it the F1 panel, stays as it was.
//! Home and the panel in a World are [`home`], with [`backdrop`] behind Home and [`wipe`] between
//! the two (#832). `crate::flow` moves between them.

pub mod backdrop;
pub mod controls;
pub mod home;
pub mod measure;
pub mod motion;
pub mod shots;
pub mod test_page;
pub mod theme;
pub mod wipe;

/// What `client menu-test` shows and does instead of play.
pub struct MenuTest {
    pub page: test_page::TestPage,
    /// Measuring the page's cost (`--frames`).
    pub measure: Option<measure::Measure>,
    /// Taking pictures of the page (`--shots`).
    pub shots: Option<shots::Shots>,
}

impl MenuTest {
    /// `menu-test` with its arguments: nothing, `--frames N` or `--shots <folder>`.
    pub fn parse(mut args: impl Iterator<Item = String>) -> Result<Self, String> {
        let usage = || "usage: client menu-test [--frames N | --shots <folder>]".to_string();
        let (mut measure, mut shots) = (None, None);
        match args.next().as_deref() {
            None => {}
            Some("--frames") => {
                let frames = args.next().and_then(|n| n.parse().ok()).ok_or_else(usage)?;
                measure = Some(measure::Measure::new(frames));
            }
            Some("--shots") => {
                let folder = std::path::PathBuf::from(args.next().ok_or_else(usage)?);
                std::fs::create_dir_all(&folder)
                    .map_err(|e| format!("cannot make {}: {e}", folder.display()))?;
                shots = Some(shots::Shots::new(folder));
            }
            Some(_) => return Err(usage()),
        }
        if args.next().is_some() {
            return Err(usage());
        }
        let mut page = test_page::TestPage::default();
        if measure.is_some() {
            page.open = [true; 3];
        }
        Ok(Self {
            page,
            measure,
            shots,
        })
    }

    /// Draws the page, if this part of the run shows it.
    pub fn show(&mut self, ctx: &egui::Context) {
        if let Some(measure) = &self.measure {
            if !measure.shows_page() {
                return;
            }
            // A full menu has its toast up all the time.
            if !self.page.toasts.is_up() {
                self.page.toasts.push("World deleted", Some("Undo"));
            }
        }
        self.page.show(ctx);
    }
}

#[cfg(test)]
mod tests;
