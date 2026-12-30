//! What the keys and the wheel do to the tool, the Material and the palette, in each state of the
//! mouse: captured for looking around, or released.
//!
//! The controls, which the overlay's help and the README list too, as the default bindings
//! (`bindings.toml`) have them; the editor sees [`Action`]s and never a key (#150):
//! - `B` turns Editing on and off; it starts off, and while it is off the tool keys, the wheel
//!   and the palette do nothing;
//! - `1` to `9` pick the hotbar slot, and the wheel steps along it;
//! - `Alt` and the wheel make the Brush bigger or smaller, as `[` and `]` do;
//! - `-` and `=` step the Material, and `G` switches between local up and the grid;
//! - `Tab` opens the Material palette, which releases the mouse, and closes it, which captures
//!   the mouse again if it was captured. While it is open every key goes to its search box.

use crate::bindings::Action;
use crate::tool::{HOTBAR, Tool};
use brick_store::Material;

/// Something the player did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Input {
    /// An action was done by a press of its input (or a repeat of it; see [`repeats`]).
    Action(Action),
    /// The wheel turned by `lines` (up is positive), for the action (`HotbarScroll` or
    /// `BrushScroll`) that the bindings give it with the modifiers held.
    Scroll { action: Action, lines: f32 },
}

/// What the window is to do with the mouse as a result of an input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grab {
    Release,
    Capture,
}

/// Whether holding the key of `action` repeats it: the ones that size and pick.
pub fn repeats(action: Action) -> bool {
    matches!(
        action,
        Action::BrushSmaller
            | Action::BrushBigger
            | Action::MaterialPrevious
            | Action::MaterialNext
    )
}

/// The slot of the hotbar that `action` picks, if it picks one.
fn slot_of(action: Action) -> Option<usize> {
    action.hotbar_slot().filter(|&i| i < HOTBAR.len())
}

#[derive(Debug, Default)]
pub struct Editor {
    /// Whether Editing is on: the hotbar, the Ghost and the tool inputs work. It starts off each
    /// time the game opens.
    pub editing: bool,
    /// The tool and Material picked. They are kept for the session, palette open or not.
    pub tool: Tool,
    /// The palette is open, and every key is for its search box.
    pub palette_open: bool,
    /// What is typed in the palette's search box.
    pub query: String,
    /// The mouse was captured when the palette was opened, so closing it captures it again.
    restore_capture: bool,
    /// Wheel movement not yet enough for a step, as touchpads send it in small pieces.
    wheel: f32,
}

impl Editor {
    /// Handles `input` while the mouse is `captured` (or not). Returns what to do with the mouse.
    pub fn input(&mut self, input: Input, captured: bool) -> Option<Grab> {
        match input {
            Input::Action(Action::Palette) if self.palette_open => self.toggle_palette(captured),
            Input::Action(Action::FreeMouse) if self.palette_open => self.toggle_palette(captured),
            // Typing in the search box is not for the game.
            _ if self.palette_open => None,
            Input::Action(Action::ToggleEditing) => {
                self.editing = !self.editing;
                None
            }
            // Off, the tool keys and the wheel do nothing, and the palette stays closed.
            _ if !self.editing => None,
            Input::Action(Action::Palette) => self.toggle_palette(captured),
            Input::Action(action) => {
                self.act(action);
                None
            }
            // Released, the wheel is over a panel and is for that.
            Input::Scroll { action, lines } if captured => {
                self.scroll(action, lines);
                None
            }
            Input::Scroll { .. } => None,
        }
    }

    /// Opens the palette, or closes it. The search starts empty each time it is opened.
    fn toggle_palette(&mut self, captured: bool) -> Option<Grab> {
        self.wheel = 0.0;
        self.palette_open = !self.palette_open;
        if self.palette_open {
            self.query.clear();
            self.restore_capture = captured;
            captured.then_some(Grab::Release)
        } else {
            std::mem::take(&mut self.restore_capture).then_some(Grab::Capture)
        }
    }

    fn act(&mut self, action: Action) {
        if let Some(slot) = slot_of(action) {
            self.tool.select(slot);
            return;
        }
        match action {
            Action::BrushSmaller => self.tool.resize(-1),
            Action::BrushBigger => self.tool.resize(1),
            Action::MaterialPrevious => self.tool.step_material(false),
            Action::MaterialNext => self.tool.step_material(true),
            Action::ToggleAlignment => self.tool.toggle_alignment(),
            _ => {}
        }
    }

    fn scroll(&mut self, action: Action, lines: f32) {
        self.wheel += lines;
        let steps = self.wheel.trunc();
        self.wheel -= steps;
        let steps = steps as i32;
        match action {
            Action::BrushScroll => self.tool.resize(steps),
            // Up goes to the slot before.
            Action::HotbarScroll => self.tool.step_slot(-steps),
            _ => {}
        }
    }

    /// Picks a Material, from the palette.
    pub fn pick_material(&mut self, id: u16) {
        self.tool.material = Material(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use materials::MaterialTable;
    use net::{EditMode, Shape};

    const TAB: Input = Input::Action(Action::Palette);
    const ESCAPE: Input = Input::Action(Action::FreeMouse);

    fn act(action: Action) -> Input {
        Input::Action(action)
    }

    fn wheel(lines: f32) -> Input {
        Input::Scroll {
            action: Action::HotbarScroll,
            lines,
        }
    }

    fn alt_wheel(lines: f32) -> Input {
        Input::Scroll {
            action: Action::BrushScroll,
            lines,
        }
    }

    /// An editor with Editing turned on, which the tool tests need.
    fn editing() -> Editor {
        let mut editor = Editor::default();
        assert_eq!(editor.input(act(Action::ToggleEditing), false), None);
        assert!(editor.editing);
        editor
    }

    #[test]
    fn editing_is_off_at_start_and_the_tool_inputs_do_nothing_until_b_turns_it_on() {
        let mut editor = Editor::default();
        assert!(!editor.editing);
        let before = editor.tool;
        for action in [
            Action::Palette,
            Action::Hotbar1,
            Action::Hotbar5,
            Action::Hotbar9,
            Action::BrushSmaller,
            Action::BrushBigger,
            Action::MaterialPrevious,
            Action::MaterialNext,
            Action::ToggleAlignment,
        ] {
            for captured in [true, false] {
                assert_eq!(editor.input(act(action), captured), None, "{action:?}");
            }
        }
        for captured in [true, false] {
            for lines in [-2.0, -1.0, 1.0, 2.0] {
                assert_eq!(editor.input(wheel(lines), captured), None);
                assert_eq!(editor.input(alt_wheel(lines), captured), None);
            }
        }
        assert_eq!(editor.tool, before);
        assert!(!editor.palette_open, "Tab leaves the palette closed");
        assert!(!editor.editing, "none of those turns Editing on");
        assert_eq!(editor.input(act(Action::ToggleEditing), true), None);
        assert!(editor.editing);
        assert_eq!(editor.input(act(Action::ToggleEditing), false), None);
        assert!(!editor.editing);
    }

    #[test]
    fn editing_on_again_keeps_the_tool_size_material_and_alignment_last_used() {
        let mut editor = editing();
        editor.input(act(Action::Hotbar5), true);
        editor.input(act(Action::BrushBigger), true);
        editor.input(act(Action::MaterialNext), true);
        editor.input(act(Action::ToggleAlignment), true);
        let used = editor.tool;
        assert_ne!(used, Tool::default());
        editor.input(act(Action::ToggleEditing), true);
        assert!(!editor.editing);
        editor.input(act(Action::ToggleEditing), true);
        assert!(editor.editing);
        assert_eq!(editor.tool, used);
        editor.input(act(Action::BrushBigger), true);
        assert_eq!(editor.tool.radius, used.radius + 1);
    }

    #[test]
    fn b_in_the_palette_search_box_does_not_toggle_editing() {
        let mut editor = editing();
        editor.input(TAB, true);
        assert!(editor.palette_open);
        for captured in [true, false] {
            assert_eq!(editor.input(act(Action::ToggleEditing), captured), None);
        }
        assert!(editor.editing);
        assert!(editor.palette_open);
    }

    #[test]
    fn number_keys_pick_the_tool_with_the_mouse_captured_or_released() {
        for captured in [true, false] {
            let mut editor = editing();
            for (key, slot) in [
                (Action::Hotbar4, 3),
                (Action::Hotbar1, 0),
                (Action::Hotbar9, 8),
            ] {
                assert_eq!(editor.input(act(key), captured), None);
                assert_eq!(editor.tool.slot(), slot, "captured: {captured}");
            }
            assert_eq!(
                (editor.tool.mode, editor.tool.shape),
                (EditMode::Flatten, Shape::Cylinder)
            );
        }
    }

    #[test]
    fn the_wheel_steps_along_the_hotbar_with_the_mouse_captured() {
        let mut editor = editing();
        editor.input(wheel(-1.0), true);
        assert_eq!(editor.tool.slot(), 1, "down is the next slot");
        editor.input(wheel(-2.0), true);
        assert_eq!(editor.tool.slot(), 3);
        editor.input(wheel(1.0), true);
        assert_eq!(editor.tool.slot(), 2, "up is the one before");
        editor.input(wheel(3.0), true);
        assert_eq!(editor.tool.slot(), 8, "it wraps round");
    }

    #[test]
    fn the_wheel_with_alt_sizes_the_brush_and_leaves_the_slot() {
        let mut editor = editing();
        let radius = editor.tool.radius;
        editor.input(alt_wheel(1.0), true);
        editor.input(alt_wheel(2.0), true);
        assert_eq!(editor.tool.radius, radius + 3);
        editor.input(alt_wheel(-5.0), true);
        assert_eq!(editor.tool.radius, radius - 2);
        assert_eq!(editor.tool.slot(), 0);
        editor.input(alt_wheel(-100.0), true);
        assert_eq!(editor.tool.radius, 0, "a Voxel at the least");
        editor.input(alt_wheel(100.0), true);
        assert_eq!(editor.tool.radius, sim::MAX_BRUSH_RADIUS);
    }

    #[test]
    fn small_pieces_of_wheel_add_up_to_a_step() {
        let mut editor = editing();
        for _ in 0..3 {
            editor.input(wheel(-0.4), true);
        }
        assert_eq!(editor.tool.slot(), 1, "1.2 of a line is a step");
        for _ in 0..2 {
            editor.input(wheel(-0.3), true);
        }
        assert_eq!(editor.tool.slot(), 1, "0.8 so far, with the 0.2 over kept");
        editor.input(wheel(-0.4), true);
        assert_eq!(editor.tool.slot(), 2);
    }

    #[test]
    fn the_wheel_released_is_left_to_the_panel_under_it() {
        let mut editor = editing();
        editor.input(wheel(-1.0), false);
        editor.input(alt_wheel(1.0), false);
        assert_eq!(editor.tool, Tool::default());
    }

    #[test]
    fn the_brackets_and_the_material_keys_still_work_in_both_states() {
        for captured in [true, false] {
            let mut editor = editing();
            let radius = editor.tool.radius;
            editor.input(act(Action::BrushBigger), captured);
            assert_eq!(editor.tool.radius, radius + 1);
            editor.input(act(Action::BrushSmaller), captured);
            assert_eq!(editor.tool.radius, radius);
            let first = editor.tool.material;
            editor.input(act(Action::MaterialNext), captured);
            assert_ne!(editor.tool.material, first);
            editor.input(act(Action::MaterialPrevious), captured);
            assert_eq!(editor.tool.material, first);
            editor.input(act(Action::ToggleAlignment), captured);
            assert_eq!(editor.tool.alignment, net::Alignment::World);
        }
    }

    #[test]
    fn actions_that_are_not_the_editors_are_not_taken() {
        let mut editor = editing();
        for action in [
            Action::Forward,
            Action::Up,
            Action::ToggleNoclip,
            Action::ToggleOverlay,
        ] {
            assert_eq!(editor.input(act(action), true), None);
        }
        assert_eq!(editor.tool, Tool::default());
        assert!(!editor.palette_open);
    }

    #[test]
    fn tab_opens_the_palette_and_releases_the_mouse_and_closing_captures_it_again() {
        let mut editor = editing();
        assert_eq!(editor.input(TAB, true), Some(Grab::Release));
        assert!(editor.palette_open);
        // The mouse is now released.
        assert_eq!(editor.input(TAB, false), Some(Grab::Capture));
        assert!(!editor.palette_open);
    }

    #[test]
    fn closing_the_palette_leaves_the_mouse_free_if_it_was_free_when_it_opened() {
        let mut editor = editing();
        assert_eq!(editor.input(TAB, false), None);
        assert!(editor.palette_open);
        assert_eq!(editor.input(TAB, false), None);
        // And the memory of one opening does not leak into the next.
        assert_eq!(editor.input(TAB, true), Some(Grab::Release));
        assert_eq!(editor.input(ESCAPE, false), Some(Grab::Capture));
        assert_eq!(editor.input(TAB, false), None);
        assert_eq!(editor.input(TAB, false), None);
    }

    #[test]
    fn escape_closes_the_palette_and_only_then() {
        let mut editor = editing();
        // Closed, Escape is the window's (it frees the mouse).
        assert_eq!(editor.input(ESCAPE, true), None);
        assert!(!editor.palette_open);
        editor.input(TAB, true);
        assert_eq!(editor.input(ESCAPE, false), Some(Grab::Capture));
        assert!(!editor.palette_open);
    }

    #[test]
    fn typing_in_the_search_box_changes_neither_the_tool_nor_the_size_nor_the_material() {
        let mut editor = editing();
        editor.input(TAB, true);
        let before = editor.tool;
        for key in [
            Action::Hotbar1,
            Action::Hotbar5,
            Action::Hotbar9,
            Action::BrushSmaller,
            Action::BrushBigger,
            Action::MaterialPrevious,
            Action::MaterialNext,
            Action::ToggleAlignment,
            Action::ToggleEditing,
            Action::ToggleOverlay,
        ] {
            assert_eq!(editor.input(act(key), false), None);
        }
        editor.input(wheel(-3.0), false);
        editor.input(alt_wheel(3.0), false);
        // Even if the mouse were still captured, the box has the keys and the wheel.
        editor.input(act(Action::Hotbar3), true);
        editor.input(wheel(-3.0), true);
        assert_eq!(editor.tool, before);
        assert!(editor.editing, "B is a letter in the search box");
        assert!(editor.palette_open);
    }

    #[test]
    fn the_keys_work_again_once_the_palette_is_closed() {
        let mut editor = editing();
        editor.input(TAB, true);
        editor.input(act(Action::Hotbar5), false);
        editor.input(TAB, false);
        editor.input(act(Action::Hotbar5), true);
        assert_eq!(editor.tool.slot(), 4);
    }

    #[test]
    fn the_picked_material_and_tool_persist_across_openings_of_the_palette() {
        let obsidian = MaterialTable::built_in().by_name("obsidian").unwrap().id;
        let mut editor = editing();
        editor.input(act(Action::Hotbar6), true);
        editor.input(TAB, true);
        editor.pick_material(obsidian);
        editor.input(TAB, false);
        editor.input(TAB, true);
        editor.input(TAB, false);
        assert_eq!(editor.tool.material, Material(obsidian));
        assert_eq!(editor.tool.slot(), 5);
    }

    #[test]
    fn the_search_starts_empty_each_time_the_palette_opens() {
        let mut editor = editing();
        editor.input(TAB, true);
        editor.query = "OBSID".into();
        editor.input(TAB, false);
        editor.input(TAB, true);
        assert_eq!(editor.query, "");
    }

    #[test]
    fn only_the_sizing_and_picking_keys_repeat() {
        assert!(repeats(Action::BrushSmaller) && repeats(Action::MaterialNext));
        assert!(
            !repeats(Action::Palette)
                && !repeats(Action::Hotbar1)
                && !repeats(Action::ToggleAlignment)
                && !repeats(Action::ToggleEditing),
            "a held B toggles once"
        );
    }
}
