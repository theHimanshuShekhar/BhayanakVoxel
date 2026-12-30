//! The action-binding layer (#150, decided in #137): which physical input does which action.
//!
//! Gameplay and the window name **actions** ([`Action`]) and never a key. This module is the only
//! place in the workspace that names a `KeyCode`, a mouse button or the wheel: a test
//! (`no_key_is_named_outside_the_binding_layer`) reads the sources and fails if another file does.
//! A gamepad or a Steam Deck path is then one more kind of [`Input`] here, and nothing else changes.
//!
//! The defaults are `bindings.toml` beside this crate's `Cargo.toml`, compiled in; it lists every
//! action and says how an input is written. A player's own `bindings.toml` in the per-user config
//! directory, beside `settings.toml` (or the file the `BHAYANAK_BINDINGS` variable names), replaces
//! the actions it lists, each with the list of inputs it gives, and leaves the others as they were.
//! A file that is not valid TOML, names an action or an input that does not exist, or gives one
//! input to two actions is refused whole: the game starts with the defaults and says why on stderr.
//! There is no rebinding screen yet; editing the file is enough.
//!
//! [`Bindings::display`] is the other direction, from an action to the name of its input as a
//! player reads it (`W`, `Ctrl`, `Alt + Mouse Wheel`), for the key hints of the Edit HUD (#151).

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use winit::event::MouseButton;
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};

use crate::settings;

/// The default bindings, compiled in so that a game without the file beside it still has them.
const BUILT_IN: &str = include_str!("../bindings.toml");

/// The file's name, in the config directory.
pub const FILE_NAME: &str = "bindings.toml";
/// The environment variable that names the player's bindings file.
pub const PATH_VARIABLE: &str = "BHAYANAK_BINDINGS";

/// Defines [`Action`] with, for each, the name the data file knows it by.
macro_rules! actions {
    ($($(#[$doc:meta])* $variant:ident = $name:literal,)*) => {
        /// Something the player can do, whatever input does it.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum Action {
            $($(#[$doc])* $variant,)*
        }

        impl Action {
            /// Every action, in the order the data file lists them.
            pub const ALL: &'static [Action] = &[$(Action::$variant,)*];
            /// How many there are.
            pub const COUNT: usize = Self::ALL.len();

            /// The name the data file has for the action.
            pub fn name(self) -> &'static str {
                match self {
                    $(Action::$variant => $name,)*
                }
            }
        }
    };
}

actions! {
    // Moving. The free camera flies by them, the walking character takes the same ones.
    Forward = "forward",
    Back = "back",
    Left = "left",
    Right = "right",
    /// Fly up, swim up, jump, or jump off a wall.
    Up = "up",
    /// Fly down, swim down, crouch, or let go of a wall.
    Down = "down",
    /// Fly faster, or run.
    Fast = "fast",
    /// Lean the free camera (debug noclip only; the character does not roll).
    RollLeft = "roll_left",
    RollRight = "roll_right",
    /// Level the free camera after a roll.
    LevelRoll = "level_roll",
    // The window.
    ToggleOverlay = "toggle_overlay",
    /// Free the mouse; with the palette open, close the palette.
    FreeMouse = "free_mouse",
    /// Switch between walking and the debug noclip camera.
    ToggleNoclip = "toggle_noclip",
    /// Turn the character's flight on or off (it flies, and collides, until it is off).
    ToggleFly = "toggle_fly",
    CycleDebugView = "cycle_debug_view",
    /// Switch between the Primary view and the Reference path tracer.
    ToggleReference = "toggle_reference",
    TimeBack = "time_back",
    TimeForward = "time_forward",
    PauseClock = "pause_clock",
    // The Weather's debug controls (#335): the clouds' stand-in until the seeded Weather.
    /// Switch the clouds off and on: the clear-sky override.
    ToggleClouds = "toggle_clouds",
    /// Step the regime of the Weather override: cumulus, deck, tower, sea.
    CycleRegime = "cycle_regime",
    CoverLess = "cover_less",
    CoverMore = "cover_more",
    /// Step the wind through its presets.
    CycleWind = "cycle_wind",
    WeatherTimeBack = "weather_time_back",
    WeatherTimeForward = "weather_time_forward",
    /// Hold the Weather's time, or let it run.
    PauseWeather = "pause_weather",
    /// Step the clouds' quality cap (#337): Auto, Low, Medium, High. The window keeps it.
    CycleCloudQuality = "cycle_cloud_quality",
    // The water's debug controls (#368): the wind its waves read, and its tier.
    /// Step the water's wind: the Weather's own, then the presets the Weather's wind keys use.
    CycleWaterWind = "cycle_water_wind",
    /// Step the water's tier: the machine's own, the floor, the ceiling.
    CycleWaterTier = "cycle_water_tier",
    // The editor.
    /// Turn Editing on or off; it starts off each time the game opens.
    ToggleEditing = "toggle_editing",
    /// Capture the mouse; captured, make the Edit (hold, for a Dig), while Editing is on.
    UseTool = "use_tool",
    Palette = "palette",
    BrushSmaller = "brush_smaller",
    BrushBigger = "brush_bigger",
    MaterialPrevious = "material_previous",
    MaterialNext = "material_next",
    ToggleAlignment = "toggle_alignment",
    Hotbar1 = "hotbar_1",
    Hotbar2 = "hotbar_2",
    Hotbar3 = "hotbar_3",
    Hotbar4 = "hotbar_4",
    Hotbar5 = "hotbar_5",
    Hotbar6 = "hotbar_6",
    Hotbar7 = "hotbar_7",
    Hotbar8 = "hotbar_8",
    Hotbar9 = "hotbar_9",
    /// The wheel steps along the hotbar.
    HotbarScroll = "hotbar_scroll",
    /// The wheel sizes the Brush.
    BrushScroll = "brush_scroll",
}

impl Action {
    /// Whether the action is held down while it does its work, as moving is, and not a press.
    pub fn is_held(self) -> bool {
        matches!(
            self,
            Self::Forward
                | Self::Back
                | Self::Left
                | Self::Right
                | Self::Up
                | Self::Down
                | Self::Fast
                | Self::RollLeft
                | Self::RollRight
        )
    }

    /// The hotbar slot (from 0) that the action picks.
    pub fn hotbar_slot(self) -> Option<usize> {
        Some(match self {
            Self::Hotbar1 => 0,
            Self::Hotbar2 => 1,
            Self::Hotbar3 => 2,
            Self::Hotbar4 => 3,
            Self::Hotbar5 => 4,
            Self::Hotbar6 => 5,
            Self::Hotbar7 => 6,
            Self::Hotbar8 => 7,
            Self::Hotbar9 => 8,
            _ => return None,
        })
    }

    /// The kind of input the window routes to the action: the mouse button is the tool's alone,
    /// the wheel is the two scroll actions', and every other action is done by a key. An input of
    /// another kind would load and do nothing, so the file that gives one is refused.
    pub fn accepts(self) -> Kind {
        match self {
            Self::UseTool => Kind::Button,
            Self::HotbarScroll | Self::BrushScroll => Kind::Wheel,
            _ => Kind::Key,
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|a| a.name() == name)
    }
}

/// What sort of input something is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Key,
    Button,
    Wheel,
}

impl Kind {
    fn article_name(self) -> &'static str {
        match self {
            Self::Key => "a key",
            Self::Button => "a mouse button",
            Self::Wheel => "the wheel",
        }
    }
}

/// The modifier keys that go with the wheel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Mods {
    pub const NONE: Self = Self {
        ctrl: false,
        shift: false,
        alt: false,
    };

    fn count(self) -> usize {
        usize::from(self.ctrl) + usize::from(self.shift) + usize::from(self.alt)
    }

    /// Whether every modifier of `other` is held in `self`.
    fn holds(self, other: Self) -> bool {
        (self.ctrl || !other.ctrl) && (self.shift || !other.shift) && (self.alt || !other.alt)
    }

    /// `Ctrl+Shift+Alt+`, for the modifiers there are.
    fn prefix(self, glue: &str) -> String {
        let mut text = String::new();
        for (held, name) in [
            (self.ctrl, "Ctrl"),
            (self.shift, "Shift"),
            (self.alt, "Alt"),
        ] {
            if held {
                text.push_str(name);
                text.push_str(glue);
            }
        }
        text
    }
}

impl From<ModifiersState> for Mods {
    fn from(state: ModifiersState) -> Self {
        Self {
            ctrl: state.control_key(),
            shift: state.shift_key(),
            alt: state.alt_key(),
        }
    }
}

/// A physical input that an action can be bound to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Input {
    /// A key, by its place on the keyboard and not by what it types.
    Key(KeyCode),
    Mouse(MouseButton),
    /// The wheel, with these modifiers held (and perhaps others: see [`Bindings::scroll`]).
    Wheel(Mods),
}

impl Input {
    /// Whether it is a key, a mouse button or the wheel.
    pub fn kind(self) -> Kind {
        match self {
            Self::Key(_) => Kind::Key,
            Self::Mouse(_) => Kind::Button,
            Self::Wheel(_) => Kind::Wheel,
        }
    }

    /// The key of a keyboard event, unless the platform did not say which.
    pub fn of_key(key: PhysicalKey) -> Option<Self> {
        match key {
            PhysicalKey::Code(code) => Some(Self::Key(code)),
            PhysicalKey::Unidentified(_) => None,
        }
    }

    /// A mouse button, unless it is one of the extra buttons that have no name here.
    pub fn button(button: MouseButton) -> Option<Self> {
        mouse_name(button).map(|_| Self::Mouse(button))
    }

    /// The input as the data file writes it: `KeyW`, `MouseLeft`, `Alt+Wheel`.
    pub fn name(self) -> String {
        match self {
            Self::Key(code) => key_entry(code).map_or_else(|| format!("{code:?}"), |k| k.0.into()),
            Self::Mouse(button) => mouse_name(button).unwrap_or("MouseOther").into(),
            Self::Wheel(mods) => format!("{}Wheel", mods.prefix("+")),
        }
    }

    /// The input as a player reads it: `W`, `Left Click`, `Alt + Mouse Wheel`.
    pub fn display(self) -> String {
        match self {
            Self::Key(code) => key_entry(code).map_or_else(|| format!("{code:?}"), |k| k.1.into()),
            Self::Mouse(button) => match button {
                MouseButton::Left => "Left Click".into(),
                MouseButton::Right => "Right Click".into(),
                MouseButton::Middle => "Middle Click".into(),
                MouseButton::Back => "Mouse 4".into(),
                MouseButton::Forward => "Mouse 5".into(),
                MouseButton::Other(n) => format!("Mouse {n}"),
            },
            Self::Wheel(mods) => format!("{}Mouse Wheel", mods.prefix(" + ")),
        }
    }

    /// Reads an input as the data file writes it, or says what is wrong with it.
    fn parse(text: &str) -> Result<Self, String> {
        let mut parts: Vec<&str> = text.split('+').collect();
        let last = parts.pop().unwrap_or_default();
        let mut mods = Mods::NONE;
        for part in parts {
            let flag = match part {
                "Ctrl" => &mut mods.ctrl,
                "Shift" => &mut mods.shift,
                "Alt" => &mut mods.alt,
                _ => {
                    return Err(format!(
                        "`{part}` is not a modifier (Ctrl, Shift and Alt go before `Wheel`)"
                    ));
                }
            };
            if std::mem::replace(flag, true) {
                return Err(format!("`{part}` is given twice"));
            }
        }
        if last == "Wheel" {
            return Ok(Self::Wheel(mods));
        }
        if mods != Mods::NONE {
            return Err("modifiers go with the wheel only (`Alt+Wheel`)".into());
        }
        if let Some(button) = MOUSE_BUTTONS.iter().find(|(name, _)| *name == last) {
            return Ok(Self::Mouse(button.1));
        }
        KEYS.iter()
            .find(|k| k.0 == last)
            .map(|k| Self::Key(k.2))
            .ok_or_else(|| format!("`{last}` is not a key, a mouse button or the wheel"))
    }
}

fn key_entry(code: KeyCode) -> Option<&'static (&'static str, &'static str, KeyCode)> {
    KEYS.iter().find(|k| k.2 == code)
}

const MOUSE_BUTTONS: [(&str, MouseButton); 5] = [
    ("MouseLeft", MouseButton::Left),
    ("MouseRight", MouseButton::Right),
    ("MouseMiddle", MouseButton::Middle),
    ("MouseBack", MouseButton::Back),
    ("MouseForward", MouseButton::Forward),
];

fn mouse_name(button: MouseButton) -> Option<&'static str> {
    MOUSE_BUTTONS
        .iter()
        .find(|(_, b)| *b == button)
        .map(|(name, _)| *name)
}

/// The keys a file can name: winit's `KeyCode` name, how a player reads it, and the code.
macro_rules! keys {
    ($($code:ident $display:literal,)*) => {
        const KEYS: &[(&str, &str, KeyCode)] = &[
            $((stringify!($code), $display, KeyCode::$code),)*
        ];
    };
}

keys! {
    KeyA "A", KeyB "B", KeyC "C", KeyD "D", KeyE "E", KeyF "F", KeyG "G", KeyH "H", KeyI "I",
    KeyJ "J", KeyK "K", KeyL "L", KeyM "M", KeyN "N", KeyO "O", KeyP "P", KeyQ "Q", KeyR "R",
    KeyS "S", KeyT "T", KeyU "U", KeyV "V", KeyW "W", KeyX "X", KeyY "Y", KeyZ "Z",
    Digit0 "0", Digit1 "1", Digit2 "2", Digit3 "3", Digit4 "4", Digit5 "5", Digit6 "6",
    Digit7 "7", Digit8 "8", Digit9 "9",
    F1 "F1", F2 "F2", F3 "F3", F4 "F4", F5 "F5", F6 "F6", F7 "F7", F8 "F8", F9 "F9", F10 "F10",
    F11 "F11", F12 "F12",
    ArrowLeft "Left", ArrowRight "Right", ArrowUp "Up", ArrowDown "Down",
    Space "Space", Tab "Tab", Escape "Esc", Enter "Enter", Backspace "Backspace",
    Insert "Insert", Delete "Delete", Home "Home", End "End", PageUp "Page Up",
    PageDown "Page Down",
    ShiftLeft "Left Shift", ShiftRight "Right Shift", ControlLeft "Ctrl",
    ControlRight "Right Ctrl", AltLeft "Left Alt", AltRight "Right Alt", CapsLock "Caps Lock",
    Backquote "`", Backslash "\\", BracketLeft "[", BracketRight "]", Comma ",", Equal "=",
    Minus "-", Period ".", Quote "'", Semicolon ";", Slash "/", IntlBackslash "\\",
    Numpad0 "Num 0", Numpad1 "Num 1", Numpad2 "Num 2", Numpad3 "Num 3", Numpad4 "Num 4",
    Numpad5 "Num 5", Numpad6 "Num 6", Numpad7 "Num 7", Numpad8 "Num 8", Numpad9 "Num 9",
    NumpadAdd "Num +", NumpadSubtract "Num -", NumpadMultiply "Num *", NumpadDivide "Num /",
    NumpadDecimal "Num .", NumpadEnter "Num Enter",
}

/// Why a bindings file is refused.
#[derive(Debug)]
pub enum BindingsError {
    /// Not valid TOML, or not the shape the file has.
    Malformed(toml::de::Error),
    /// A name in the file that is not an action.
    UnknownAction(String),
    /// An action's input that cannot be read.
    UnknownInput {
        action: Action,
        input: String,
        why: String,
    },
    /// An input of a kind the window does not route to the action (a key for the wheel, a mouse
    /// button for walking): it would load and do nothing.
    WrongKind { action: Action, input: Input },
    /// One input given to two actions.
    Conflict {
        input: Input,
        first: Action,
        second: Action,
    },
    /// The defaults do not list an action (a test rules this out).
    Unlisted(Action),
}

impl fmt::Display for BindingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed(e) => write!(f, "malformed: {e}"),
            Self::UnknownAction(name) => {
                write!(f, "`{name}` is not an action; the actions are ")?;
                for (i, action) in Action::ALL.iter().enumerate() {
                    write!(f, "{}{}", if i == 0 { "" } else { ", " }, action.name())?;
                }
                Ok(())
            }
            Self::UnknownInput { action, input, why } => {
                write!(
                    f,
                    "{}: cannot read the input \"{input}\": {why}",
                    action.name()
                )
            }
            Self::WrongKind { action, input } => write!(
                f,
                "{}: {} is {}, and this action takes {} only",
                action.name(),
                input.name(),
                input.kind().article_name(),
                action.accepts().article_name()
            ),
            Self::Conflict {
                input,
                first,
                second,
            } => write!(
                f,
                "{} is bound to both {} and {}; give it to one of them",
                input.name(),
                first.name(),
                second.name()
            ),
            Self::Unlisted(action) => write!(f, "no inputs are listed for {}", action.name()),
        }
    }
}

impl std::error::Error for BindingsError {}

/// A file as written: each action's list of inputs, by name.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    #[serde(default)]
    bindings: BTreeMap<String, Vec<String>>,
}

impl Raw {
    /// The actions of the file, by name checked, with the inputs still as text.
    fn parse(text: &str) -> Result<BTreeMap<Action, Vec<String>>, BindingsError> {
        let raw: Raw = toml::from_str(text).map_err(BindingsError::Malformed)?;
        raw.bindings
            .into_iter()
            .map(|(name, inputs)| {
                Action::from_name(&name)
                    .map(|action| (action, inputs))
                    .ok_or(BindingsError::UnknownAction(name))
            })
            .collect()
    }
}

/// Which input does which action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bindings {
    /// The inputs of each action, in the order the file gives them (the first is the one shown).
    inputs: Vec<Vec<Input>>,
    /// The action of each input.
    actions: HashMap<Input, Action>,
}

impl Default for Bindings {
    fn default() -> Self {
        Self::built_in()
    }
}

impl Bindings {
    /// The defaults the game ships with.
    ///
    /// # Panics
    /// If `bindings.toml` is invalid, which a test rules out.
    pub fn built_in() -> Self {
        Self::from_lists(&Self::defaults().expect("bindings.toml is valid"))
            .expect("bindings.toml is valid")
    }

    fn defaults() -> Result<BTreeMap<Action, Vec<String>>, BindingsError> {
        let lists = Raw::parse(BUILT_IN)?;
        match Action::ALL.iter().find(|a| !lists.contains_key(a)) {
            Some(&action) => Err(BindingsError::Unlisted(action)),
            None => Ok(lists),
        }
    }

    /// The defaults with the actions that `text` lists replaced.
    pub fn with_overrides(text: &str) -> Result<Self, BindingsError> {
        let mut lists = Self::defaults()?;
        lists.extend(Raw::parse(text)?);
        Self::from_lists(&lists)
    }

    fn from_lists(lists: &BTreeMap<Action, Vec<String>>) -> Result<Self, BindingsError> {
        let mut inputs = vec![Vec::new(); Action::COUNT];
        let mut actions: HashMap<Input, Action> = HashMap::new();
        for (&action, names) in lists {
            for name in names {
                let input = Input::parse(name).map_err(|why| BindingsError::UnknownInput {
                    action,
                    input: name.clone(),
                    why,
                })?;
                if input.kind() != action.accepts() {
                    return Err(BindingsError::WrongKind { action, input });
                }
                match actions.insert(input, action) {
                    Some(first) if first != action => {
                        return Err(BindingsError::Conflict {
                            input,
                            first,
                            second: action,
                        });
                    }
                    // Listed twice for the one action: harmless, and shown once.
                    Some(_) => {}
                    None => inputs[action as usize].push(input),
                }
            }
        }
        Ok(Self { inputs, actions })
    }

    /// The bindings for a player: the defaults, with the file at `path` laid over them. No file
    /// is the defaults and nothing to say; a file that cannot be read or is refused is the
    /// defaults and a warning.
    pub fn load(path: Option<&Path>) -> (Self, Option<String>) {
        let Some(path) = path else {
            return (Self::built_in(), None);
        };
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return (Self::built_in(), None),
            Err(e) => {
                return (
                    Self::built_in(),
                    Some(format!("cannot read {}: {e}", path.display())),
                );
            }
        };
        match Self::with_overrides(&text) {
            Ok(bindings) => (bindings, None),
            Err(e) => (Self::built_in(), Some(format!("{}: {e}", path.display()))),
        }
    }

    /// The action that `input` does, if it is bound.
    pub fn action_for(&self, input: Input) -> Option<Action> {
        self.actions.get(&input).copied()
    }

    /// The action of the wheel while `held` modifiers are down: the binding that asks for the
    /// most of them, so that `Alt+Wheel` wins over `Wheel` with Alt held. Modifiers a binding does
    /// not ask for do not stop it.
    pub fn scroll(&self, held: Mods) -> Option<Action> {
        self.actions
            .iter()
            .filter_map(|(input, &action)| match *input {
                Input::Wheel(mods) if held.holds(mods) => Some((mods.count(), action)),
                _ => None,
            })
            // The most modifiers, and the earlier action if two ask for as many.
            .max_by_key(|&(count, action)| (count, std::cmp::Reverse(action)))
            .map(|(_, action)| action)
    }

    /// The inputs bound to `action`, the first being its main one.
    pub fn inputs(&self, action: Action) -> &[Input] {
        &self.inputs[action as usize]
    }

    /// The name of the main input of `action` as a player reads it, for a key hint; `None` if it
    /// is unbound.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the Edit HUD's key hints (#151) read it")
    )]
    pub fn display(&self, action: Action) -> Option<String> {
        self.inputs(action).first().map(|input| input.display())
    }
}

/// Where the player's bindings file is, given the environment (`var` reads a variable): the
/// variable's own path if it is set, else beside the settings file. `None` where there is no home
/// to keep a file in.
pub fn path_in(var: impl Fn(&str) -> Option<OsString>, windows: bool) -> Option<PathBuf> {
    if let Some(path) = var(PATH_VARIABLE).filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(path));
    }
    settings::path_in(var, windows).map(|settings| settings.with_file_name(FILE_NAME))
}

/// Where this machine keeps the bindings file (see [`path_in`]).
pub fn path() -> Option<PathBuf> {
    path_in(|name| std::env::var_os(name), cfg!(windows))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    const NO_MODS: Mods = Mods::NONE;
    const ALT: Mods = Mods {
        alt: true,
        ..Mods::NONE
    };

    fn key(code: KeyCode) -> Input {
        Input::Key(code)
    }

    /// What the game did before the bindings were data: each action and its inputs, written out
    /// here and not read from the file, so that the file is held to it.
    fn shipped() -> Vec<(Action, Vec<Input>)> {
        use Action::*;
        use KeyCode::*;
        let digits = [
            (Hotbar1, Digit1),
            (Hotbar2, Digit2),
            (Hotbar3, Digit3),
            (Hotbar4, Digit4),
            (Hotbar5, Digit5),
            (Hotbar6, Digit6),
            (Hotbar7, Digit7),
            (Hotbar8, Digit8),
            (Hotbar9, Digit9),
        ];
        let mut all = vec![
            (Forward, vec![key(KeyW)]),
            (Back, vec![key(KeyS)]),
            (Left, vec![key(KeyA)]),
            (Right, vec![key(KeyD)]),
            (Up, vec![key(Space)]),
            (Down, vec![key(ControlLeft), key(KeyC)]),
            (Fast, vec![key(ShiftLeft), key(ShiftRight)]),
            (RollLeft, vec![key(KeyQ)]),
            (RollRight, vec![key(KeyE)]),
            (LevelRoll, vec![key(KeyX)]),
            (ToggleOverlay, vec![key(F1)]),
            (FreeMouse, vec![key(Escape)]),
            (ToggleNoclip, vec![key(KeyN)]),
            (ToggleFly, vec![key(KeyF)]),
            (CycleDebugView, vec![key(KeyV)]),
            (ToggleReference, vec![key(KeyR)]),
            (TimeBack, vec![key(ArrowLeft), key(ArrowDown)]),
            (TimeForward, vec![key(ArrowRight), key(ArrowUp)]),
            (PauseClock, vec![key(KeyP)]),
            (ToggleClouds, vec![key(KeyK)]),
            (CycleRegime, vec![key(KeyJ)]),
            (CoverLess, vec![key(Comma)]),
            (CoverMore, vec![key(Period)]),
            (CycleWind, vec![key(KeyM)]),
            (WeatherTimeBack, vec![key(Semicolon)]),
            (WeatherTimeForward, vec![key(Quote)]),
            (PauseWeather, vec![key(KeyL)]),
            (CycleCloudQuality, vec![key(KeyO)]),
            (CycleWaterWind, vec![key(KeyU)]),
            (CycleWaterTier, vec![key(KeyI)]),
            (ToggleEditing, vec![key(KeyB)]),
            (UseTool, vec![Input::Mouse(MouseButton::Left)]),
            (Palette, vec![key(Tab)]),
            (BrushSmaller, vec![key(BracketLeft)]),
            (BrushBigger, vec![key(BracketRight)]),
            (MaterialPrevious, vec![key(Minus)]),
            (MaterialNext, vec![key(Equal)]),
            (ToggleAlignment, vec![key(KeyG)]),
            (HotbarScroll, vec![Input::Wheel(NO_MODS)]),
            (BrushScroll, vec![Input::Wheel(ALT)]),
        ];
        all.extend(digits.map(|(action, code)| (action, vec![key(code)])));
        all
    }

    #[test]
    fn the_defaults_are_what_the_game_shipped_with() {
        let bindings = Bindings::built_in();
        let shipped = shipped();
        for (action, inputs) in &shipped {
            assert_eq!(bindings.inputs(*action), inputs.as_slice(), "{action:?}");
            for input in inputs {
                assert_eq!(bindings.action_for(*input), Some(*action), "{input:?}");
            }
        }
        // Every action is in that list, and no input is bound that it does not have.
        let listed: HashSet<_> = shipped.iter().map(|(a, _)| *a).collect();
        assert_eq!(listed.len(), Action::COUNT);
        assert!(Action::ALL.iter().all(|a| listed.contains(a)));
        let inputs: usize = shipped.iter().map(|(_, i)| i.len()).sum();
        assert_eq!(bindings.actions.len(), inputs);
    }

    #[test]
    fn the_defaults_file_lists_every_action_and_nothing_else() {
        let lists = Bindings::defaults().unwrap();
        assert_eq!(lists.len(), Action::COUNT);
        // The names are unique, and the file knows each by its own.
        let names: HashSet<_> = Action::ALL.iter().map(|a| a.name()).collect();
        assert_eq!(names.len(), Action::COUNT);
        for action in Action::ALL {
            assert_eq!(Action::from_name(action.name()), Some(*action));
        }
    }

    #[test]
    fn the_wheel_picks_the_binding_that_asks_for_the_most_modifiers_held() {
        let bindings = Bindings::built_in();
        assert_eq!(bindings.scroll(NO_MODS), Some(Action::HotbarScroll));
        assert_eq!(bindings.scroll(ALT), Some(Action::BrushScroll));
        // Alt with Ctrl or Shift still sizes the Brush; Ctrl or Shift alone still steps the hotbar.
        let all = Mods {
            ctrl: true,
            shift: true,
            alt: true,
        };
        assert_eq!(bindings.scroll(all), Some(Action::BrushScroll));
        let ctrl = Mods {
            ctrl: true,
            ..NO_MODS
        };
        assert_eq!(bindings.scroll(ctrl), Some(Action::HotbarScroll));
    }

    #[test]
    fn an_override_rebinds_an_action_and_leaves_the_rest() {
        let bindings = Bindings::with_overrides(
            r#"
            [bindings]
            forward = ["ArrowUp"]
            time_forward = ["ArrowRight"]
            time_back = ["ArrowLeft", "ArrowDown"]
            brush_scroll = ["Ctrl+Wheel"]
            pause_clock = []
            "#,
        )
        .unwrap();
        assert_eq!(
            bindings.action_for(key(KeyCode::ArrowUp)),
            Some(Action::Forward)
        );
        assert_eq!(
            bindings.action_for(key(KeyCode::KeyW)),
            None,
            "W is free now"
        );
        assert_eq!(bindings.inputs(Action::Forward), [key(KeyCode::ArrowUp)]);
        assert_eq!(
            bindings.action_for(key(KeyCode::ArrowRight)),
            Some(Action::TimeForward)
        );
        assert_eq!(bindings.action_for(key(KeyCode::KeyP)), None);
        assert!(bindings.inputs(Action::PauseClock).is_empty());
        assert_eq!(bindings.display(Action::PauseClock), None);
        assert_eq!(bindings.scroll(ALT), Some(Action::HotbarScroll));
        let ctrl = Mods {
            ctrl: true,
            ..NO_MODS
        };
        assert_eq!(bindings.scroll(ctrl), Some(Action::BrushScroll));
        // What it did not list is as it was.
        let defaults = Bindings::built_in();
        assert_eq!(bindings.inputs(Action::Down), defaults.inputs(Action::Down));
        assert_eq!(
            bindings.action_for(key(KeyCode::Digit5)),
            Some(Action::Hotbar5)
        );
    }

    #[test]
    fn keys_can_swap_between_actions() {
        let bindings =
            Bindings::with_overrides("[bindings]\nforward = [\"KeyS\"]\nback = [\"KeyW\"]\n")
                .unwrap();
        assert_eq!(
            bindings.action_for(key(KeyCode::KeyS)),
            Some(Action::Forward)
        );
        assert_eq!(bindings.action_for(key(KeyCode::KeyW)), Some(Action::Back));
    }

    #[test]
    fn an_empty_override_is_the_defaults() {
        assert_eq!(Bindings::with_overrides("").unwrap(), Bindings::built_in());
        assert_eq!(
            Bindings::with_overrides("[bindings]\n").unwrap(),
            Bindings::built_in()
        );
    }

    fn error_of(text: &str) -> String {
        Bindings::with_overrides(text).unwrap_err().to_string()
    }

    #[test]
    fn a_conflict_names_the_input_and_both_actions() {
        // N is the noclip toggle's.
        let message = error_of("[bindings]\nforward = [\"KeyN\"]\n");
        assert!(
            message.contains("KeyN")
                && message.contains("forward")
                && message.contains("toggle_noclip"),
            "{message}"
        );
        // Two actions the file itself gives the one input.
        let message = error_of("[bindings]\nforward = [\"KeyZ\"]\nback = [\"KeyZ\"]\n");
        assert!(
            message.contains("KeyZ") && message.contains("both"),
            "{message}"
        );
        // The wheel conflicts with itself.
        let message = error_of("[bindings]\nbrush_scroll = [\"Wheel\"]\n");
        assert!(
            message.contains("Wheel") && message.contains("hotbar_scroll"),
            "{message}"
        );
    }

    #[test]
    fn an_unknown_action_input_or_a_malformed_file_is_an_error_that_says_what() {
        let message = error_of("[bindings]\nfwd = [\"KeyW\"]\n");
        assert!(
            message.contains("`fwd` is not an action") && message.contains("forward"),
            "{message}"
        );
        let message = error_of("[bindings]\nforward = [\"KeyWW\"]\n");
        assert!(
            message.contains("forward") && message.contains("KeyWW"),
            "{message}"
        );
        let message = error_of("[bindings]\nforward = [\"Alt+KeyW\"]\n");
        assert!(message.contains("wheel only"), "{message}");
        let message = error_of("[bindings]\nforward = [\"Hyper+Wheel\"]\n");
        assert!(message.contains("not a modifier"), "{message}");
        let message = error_of("[bindings]\nforward = [\"Alt+Alt+Wheel\"]\n");
        assert!(message.contains("twice"), "{message}");
        // Not TOML, a value of the wrong type, and a table that is not the file's.
        assert!(error_of("[bindings\n").contains("malformed"));
        assert!(error_of("[bindings]\nforward = \"KeyW\"\n").contains("malformed"));
        assert!(error_of("[binding]\nforward = [\"KeyW\"]\n").contains("malformed"));
    }

    #[test]
    fn an_input_of_a_kind_the_action_does_not_take_is_refused_naming_both() {
        for (action, input, takes) in [
            ("use_tool", "KeyF", "a mouse button"),
            ("use_tool", "Wheel", "a mouse button"),
            ("palette", "MouseRight", "a key"),
            ("forward", "MouseForward", "a key"),
            ("forward", "Wheel", "a key"),
            ("forward", "Alt+Wheel", "a key"),
            ("hotbar_scroll", "KeyZ", "the wheel"),
            ("brush_scroll", "MouseLeft", "the wheel"),
        ] {
            let message = error_of(&format!("[bindings]\n{action} = [\"{input}\"]\n"));
            assert!(
                message.contains(action)
                    && message.contains(input)
                    && message.contains(&format!("takes {takes} only")),
                "{message}"
            );
        }
        // One wrong input among right ones refuses the file too, and the fallback is the defaults.
        let scratch = Scratch::new("kind");
        let path = scratch.0.join(FILE_NAME);
        fs::write(&path, "[bindings]\nuse_tool = [\"MouseLeft\", \"KeyF\"]\n").unwrap();
        let (bindings, warning) = Bindings::load(Some(&path));
        assert_eq!(bindings, Bindings::built_in());
        assert!(warning.unwrap().contains("use_tool"));
    }

    #[test]
    fn each_kind_binds_to_the_actions_that_take_it() {
        let bindings = Bindings::with_overrides(
            "[bindings]\nuse_tool = [\"MouseRight\"]\nhotbar_scroll = [\"Shift+Wheel\"]\n\
             brush_scroll = [\"Wheel\"]\n",
        )
        .unwrap();
        assert_eq!(
            bindings.action_for(Input::Mouse(MouseButton::Right)),
            Some(Action::UseTool)
        );
        let shift = Mods {
            shift: true,
            ..NO_MODS
        };
        assert_eq!(bindings.scroll(shift), Some(Action::HotbarScroll));
        assert_eq!(bindings.scroll(NO_MODS), Some(Action::BrushScroll));
        // Every default is of the kind its action takes.
        for action in Action::ALL {
            for input in Bindings::built_in().inputs(*action) {
                assert_eq!(input.kind(), action.accepts(), "{action:?}");
            }
        }
    }

    /// A folder of the test's own in the system's temporary one, which is gone when it is dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("bhayanak-bindings-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn loading_falls_back_to_the_defaults_and_says_why() {
        let scratch = Scratch::new("load");
        let path = scratch.0.join(FILE_NAME);
        // No path and no file: the defaults, and nothing to say.
        assert_eq!(Bindings::load(None), (Bindings::built_in(), None));
        assert_eq!(Bindings::load(Some(&path)), (Bindings::built_in(), None));
        // A file that rebinds.
        fs::write(&path, "[bindings]\nforward = [\"KeyZ\"]\n").unwrap();
        let (bindings, warning) = Bindings::load(Some(&path));
        assert_eq!(warning, None);
        assert_eq!(
            bindings.action_for(key(KeyCode::KeyZ)),
            Some(Action::Forward)
        );
        // A conflicting one, and a malformed one: the defaults, and the file and the cause.
        for text in ["[bindings]\nforward = [\"KeyN\"]\n", "this is not toml"] {
            fs::write(&path, text).unwrap();
            let (bindings, warning) = Bindings::load(Some(&path));
            assert_eq!(bindings, Bindings::built_in(), "{text}");
            let warning = warning.expect("a warning");
            assert!(warning.contains(FILE_NAME), "{warning}");
        }
        // One that cannot be read (a folder where the file should be).
        let folder = scratch.0.join("folder");
        fs::create_dir(&folder).unwrap();
        let (bindings, warning) = Bindings::load(Some(&folder));
        assert_eq!(bindings, Bindings::built_in());
        assert!(warning.unwrap().contains("cannot read"));
    }

    #[test]
    fn the_bindings_file_is_beside_the_settings_file_unless_a_variable_names_it() {
        let vars = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(k, _)| *k == name)
                    .map(|(_, v)| OsString::from(v))
            }
        };
        assert_eq!(
            path_in(vars(&[("HOME", "/home/p")]), false),
            Some(
                PathBuf::from("/home/p")
                    .join(".config")
                    .join("BhayanakVoxel")
                    .join(FILE_NAME)
            )
        );
        assert_eq!(
            path_in(vars(&[("LOCALAPPDATA", "C:\\L")]), true),
            Some(
                PathBuf::from("C:\\L")
                    .join("BhayanakVoxel")
                    .join("bindings.toml")
            )
        );
        assert_eq!(
            path_in(vars(&[("BHAYANAK_SETTINGS", "/x/s.toml")]), false),
            Some(PathBuf::from("/x").join(FILE_NAME))
        );
        assert_eq!(
            path_in(
                vars(&[("BHAYANAK_BINDINGS", "/y/b.toml"), ("HOME", "/h")]),
                false
            ),
            Some(PathBuf::from("/y/b.toml"))
        );
        assert_eq!(path_in(vars(&[]), false), None);
    }

    #[test]
    fn an_action_shows_its_main_input_as_a_player_reads_it() {
        let bindings = Bindings::built_in();
        let shown = |action| bindings.display(action);
        assert_eq!(shown(Action::Forward).as_deref(), Some("W"));
        assert_eq!(
            shown(Action::Down).as_deref(),
            Some("Ctrl"),
            "the first of two"
        );
        assert_eq!(shown(Action::Fast).as_deref(), Some("Left Shift"));
        assert_eq!(shown(Action::FreeMouse).as_deref(), Some("Esc"));
        assert_eq!(shown(Action::Palette).as_deref(), Some("Tab"));
        assert_eq!(shown(Action::BrushBigger).as_deref(), Some("]"));
        assert_eq!(shown(Action::MaterialNext).as_deref(), Some("="));
        assert_eq!(shown(Action::Hotbar7).as_deref(), Some("7"));
        assert_eq!(shown(Action::TimeBack).as_deref(), Some("Left"));
        assert_eq!(shown(Action::ToggleEditing).as_deref(), Some("B"));
        assert_eq!(shown(Action::UseTool).as_deref(), Some("Left Click"));
        assert_eq!(shown(Action::HotbarScroll).as_deref(), Some("Mouse Wheel"));
        assert_eq!(
            shown(Action::BrushScroll).as_deref(),
            Some("Alt + Mouse Wheel")
        );
        // After a rebinding it follows the file.
        let moved = Bindings::with_overrides(
            "[bindings]\nforward = [\"ArrowUp\", \"KeyW\"]\ntime_forward = [\"ArrowRight\"]\n",
        )
        .unwrap();
        assert_eq!(moved.display(Action::Forward).as_deref(), Some("Up"));
        let combo = Input::Wheel(Mods {
            ctrl: true,
            shift: true,
            alt: false,
        });
        assert_eq!(combo.display(), "Ctrl + Shift + Mouse Wheel");
        assert_eq!(combo.name(), "Ctrl+Shift+Wheel");
    }

    #[test]
    fn every_key_name_reads_back_to_its_key_and_is_listed_once() {
        let mut names = HashSet::new();
        let mut codes = HashSet::new();
        for (name, _, code) in KEYS {
            assert!(names.insert(*name) && codes.insert(*code), "{name} twice");
            assert_eq!(Input::parse(name), Ok(Input::Key(*code)));
            assert_eq!(Input::Key(*code).name(), *name);
        }
        for (name, button) in MOUSE_BUTTONS {
            assert_eq!(Input::parse(name), Ok(Input::Mouse(button)));
            assert_eq!(Input::button(button), Some(Input::Mouse(button)));
        }
        assert_eq!(Input::button(MouseButton::Other(7)), None);
        for text in ["Wheel", "Alt+Wheel", "Ctrl+Shift+Alt+Wheel"] {
            assert_eq!(Input::parse(text).unwrap().name(), text);
        }
    }

    /// Every Rust source under `dir`.
    fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                if path.file_name().is_some_and(|n| n != "target") {
                    sources(&path, found);
                }
            } else if path.extension().is_some_and(|e| e == "rs") {
                found.push(path);
            }
        }
    }

    /// The grep gate of #150: the physical inputs are named here and nowhere else, so that a new
    /// key is a line of `bindings.toml` and a gamepad is one more kind of [`Input`].
    #[test]
    fn no_key_is_named_outside_the_binding_layer() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut files = Vec::new();
        for dir in ["bins", "crates"] {
            sources(&root.join(dir), &mut files);
        }
        assert!(
            files.len() > 50,
            "the sources were not found under {root:?}"
        );
        let this = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/bindings.rs")
            .canonicalize()
            .unwrap();
        // Written in two pieces so that this list is not a use of what it forbids.
        let forbidden = [
            concat!("Key", "Code"),
            concat!("Physical", "Key"),
            concat!("Mouse", "Button"),
            concat!("winit::", "keyboard"),
        ];
        let mut offences = Vec::new();
        for file in &files {
            if file.canonicalize().unwrap() == this {
                continue;
            }
            let text = fs::read_to_string(file).unwrap();
            for (n, line) in text.lines().enumerate() {
                if let Some(word) = forbidden.iter().find(|w| line.contains(**w)) {
                    offences.push(format!("{}:{}: {word}", file.display(), n + 1));
                }
            }
        }
        assert!(
            offences.is_empty(),
            "name an action in `bindings.toml` instead of a key:\n{}",
            offences.join("\n")
        );
    }
}
