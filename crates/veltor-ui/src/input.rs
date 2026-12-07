//! Keyboard input model: the prefix key, the terminal/command modes, and a
//! conflict-checked keymap (plan §3 "Modelo de entrada: prefijo y modos").
//!
//! While the terminal panel has focus VELTOR runs in [`InputMode::Terminal`]:
//! every key is forwarded to the shell **except** the prefix key (default
//! `Ctrl+G`). Pressing the prefix enters [`InputMode::Command`] for a single
//! keystroke, which is matched against the [`Keymap`] to fire an [`Action`];
//! `Esc` (or any unbound key) returns to the terminal without doing anything.
//! This keeps VELTOR out of the way of vim, htop and tmux.

use std::collections::HashMap;
use std::fmt;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde::{Deserialize, Serialize};

/// A key, independent of any modifiers.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Key {
    /// A printable character (stored lower-cased; case is not significant).
    Char(char),
    /// The escape key.
    Esc,
    /// The enter/return key.
    Enter,
    /// The tab key.
    Tab,
    /// The space bar.
    Space,
    /// The backspace key.
    Backspace,
    /// Page up.
    PageUp,
    /// Page down.
    PageDown,
    /// A function key F1..=F12.
    F(u8),
}

/// A key combined with its modifiers, e.g. `Ctrl+G` or `p`.
///
/// Serializes to/from a canonical lower-case string such as `"ctrl+g"` so it
/// can live in a config file and be compared for conflicts. Letters are
/// case-insensitive: `Shift` is not recorded for a character key.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Chord {
    /// Whether Control is held.
    pub ctrl: bool,
    /// Whether Alt/Option is held.
    pub alt: bool,
    /// Whether Shift is held (only meaningful for non-character keys).
    pub shift: bool,
    /// The base key.
    pub key: Key,
}

impl Chord {
    /// A bare character chord (no modifiers).
    pub fn plain(c: char) -> Chord {
        Chord {
            ctrl: false,
            alt: false,
            shift: false,
            key: Key::Char(c.to_ascii_lowercase()),
        }
    }

    /// A `Ctrl`+character chord.
    pub fn ctrl(c: char) -> Chord {
        Chord {
            ctrl: true,
            alt: false,
            shift: false,
            key: Key::Char(c.to_ascii_lowercase()),
        }
    }

    /// Translate a crossterm key event into a chord, if it is one we model.
    /// Character keys are folded to lower case and never carry `Shift`.
    pub fn from_key_event(ev: &KeyEvent) -> Option<Chord> {
        let m = ev.modifiers;
        let ctrl = m.contains(KeyModifiers::CONTROL);
        let alt = m.contains(KeyModifiers::ALT);
        let shift = m.contains(KeyModifiers::SHIFT);
        let (key, shift) = match ev.code {
            KeyCode::Char(' ') => (Key::Space, false),
            KeyCode::Char(c) => (Key::Char(c.to_ascii_lowercase()), false),
            KeyCode::Esc => (Key::Esc, shift),
            KeyCode::Enter => (Key::Enter, shift),
            KeyCode::Tab => (Key::Tab, shift),
            KeyCode::Backspace => (Key::Backspace, shift),
            KeyCode::PageUp => (Key::PageUp, shift),
            KeyCode::PageDown => (Key::PageDown, shift),
            KeyCode::F(n) => (Key::F(n), shift),
            _ => return None,
        };
        Some(Chord {
            ctrl,
            alt,
            shift,
            key,
        })
    }
}

impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.ctrl {
            f.write_str("ctrl+")?;
        }
        if self.alt {
            f.write_str("alt+")?;
        }
        if self.shift {
            f.write_str("shift+")?;
        }
        match &self.key {
            Key::Char(c) => write!(f, "{c}"),
            Key::Esc => f.write_str("esc"),
            Key::Enter => f.write_str("enter"),
            Key::Tab => f.write_str("tab"),
            Key::Space => f.write_str("space"),
            Key::Backspace => f.write_str("backspace"),
            Key::PageUp => f.write_str("pageup"),
            Key::PageDown => f.write_str("pagedown"),
            Key::F(n) => write!(f, "f{n}"),
        }
    }
}

impl From<Chord> for String {
    fn from(c: Chord) -> String {
        c.to_string()
    }
}

/// Error returned when a chord string cannot be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseChordError(String);

impl fmt::Display for ParseChordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid key chord: {}", self.0)
    }
}

impl std::error::Error for ParseChordError {}

impl TryFrom<String> for Chord {
    type Error = ParseChordError;

    fn try_from(s: String) -> Result<Chord, ParseChordError> {
        let mut ctrl = false;
        let mut alt = false;
        let mut shift = false;
        let parts: Vec<&str> = s.split('+').collect();
        let Some((last, mods)) = parts.split_last() else {
            return Err(ParseChordError(s));
        };
        for m in mods {
            match m.to_ascii_lowercase().as_str() {
                "ctrl" => ctrl = true,
                "alt" => alt = true,
                "shift" => shift = true,
                _ => return Err(ParseChordError(s)),
            }
        }
        let token = last.to_ascii_lowercase();
        let key = match token.as_str() {
            "esc" => Key::Esc,
            "enter" => Key::Enter,
            "tab" => Key::Tab,
            "space" => Key::Space,
            "backspace" => Key::Backspace,
            "pageup" => Key::PageUp,
            "pagedown" => Key::PageDown,
            other if other.len() == 1 => Key::Char(other.chars().next().unwrap()),
            other if other.starts_with('f') => match other[1..].parse::<u8>() {
                Ok(n @ 1..=12) => Key::F(n),
                _ => return Err(ParseChordError(s)),
            },
            _ => return Err(ParseChordError(s)),
        };
        Some(key)
            .map(|key| Chord {
                ctrl,
                alt,
                shift,
                key,
            })
            .ok_or(ParseChordError(s))
    }
}

/// A VELTOR action triggered from command mode. These mirror the prefix hints
/// in the plan's footer (`? Ayuda  e Explorer  g Git  t Terminal  a Agentes
/// m Monitor`) plus the command palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Action {
    /// Open the command palette.
    OpenPalette,
    /// Show the help overlay.
    Help,
    /// Quit VELTOR.
    Quit,
    /// Focus the file explorer panel.
    FocusExplorer,
    /// Focus the Git panel.
    FocusGit,
    /// Focus the terminal panel.
    FocusTerminal,
    /// Focus the AI agents panel.
    FocusAgents,
    /// Focus the system monitor panel.
    FocusMonitor,
    /// Focus the tasks panel.
    FocusTasks,
    /// Focus the MCP panel.
    FocusMcp,
    /// Open a new terminal session (tab).
    NewSession,
    /// Switch to the next terminal session.
    NextSession,
    /// Switch to the previous terminal session.
    PrevSession,
    /// Close the active terminal session.
    CloseSession,
    /// Scroll the terminal view towards older output.
    ScrollUp,
    /// Scroll the terminal view towards newer output.
    ScrollDown,
}

impl Action {
    /// A short human-readable label for help and hint displays.
    pub fn label(self) -> &'static str {
        match self {
            Action::OpenPalette => "Command palette",
            Action::Help => "Help",
            Action::Quit => "Quit",
            Action::FocusExplorer => "File explorer",
            Action::FocusGit => "Git panel",
            Action::FocusTerminal => "Terminal",
            Action::FocusAgents => "AI agents + approvals",
            Action::FocusMonitor => "System monitor",
            Action::FocusTasks => "Tasks",
            Action::FocusMcp => "MCP servers",
            Action::NewSession => "New tab",
            Action::NextSession => "Next tab",
            Action::PrevSession => "Previous tab",
            Action::CloseSession => "Close tab",
            Action::ScrollUp => "Scroll up",
            Action::ScrollDown => "Scroll down",
        }
    }
}

/// Which keystrokes VELTOR is currently interpreting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InputMode {
    /// Keys go to the terminal session (except the prefix).
    #[default]
    Terminal,
    /// The next key drives VELTOR (entered via the prefix).
    Command,
}

/// The decision [`InputRouter::handle`] made about a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Routed {
    /// Forward this key to the terminal session.
    Forward,
    /// The prefix was pressed; command mode is now active (key consumed).
    EnteredCommand,
    /// A bound action fired (key consumed); mode is back to terminal.
    Fire(Action),
    /// Command mode was left without firing (`Esc` or an unbound key consumed).
    ExitedCommand,
}

/// Error returned when building a [`Keymap`] with a chord bound twice to
/// different actions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeymapError {
    /// The chord bound to two different actions.
    pub chord: Chord,
    /// The action already bound to it.
    pub existing: Action,
    /// The conflicting action.
    pub incoming: Action,
}

impl fmt::Display for KeymapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "key '{}' is bound to both {:?} and {:?}",
            self.chord, self.existing, self.incoming
        )
    }
}

impl std::error::Error for KeymapError {}

/// Command-mode key bindings, validated to be conflict-free.
#[derive(Debug, Clone, Default)]
pub struct Keymap {
    bindings: HashMap<Chord, Action>,
}

impl Keymap {
    /// Build a keymap, rejecting any chord bound to two *different* actions.
    /// The same chord mapped to the same action more than once is allowed, and
    /// several chords mapping to one action is allowed (aliases).
    pub fn from_bindings(
        bindings: impl IntoIterator<Item = (Chord, Action)>,
    ) -> Result<Keymap, KeymapError> {
        let mut map: HashMap<Chord, Action> = HashMap::new();
        for (chord, action) in bindings {
            if let Some(&existing) = map.get(&chord) {
                if existing != action {
                    return Err(KeymapError {
                        chord,
                        existing,
                        incoming: action,
                    });
                }
            }
            map.insert(chord, action);
        }
        Ok(Keymap { bindings: map })
    }

    /// The default command-mode bindings (applied after the prefix).
    pub fn default_bindings() -> Vec<(Chord, Action)> {
        vec![
            (Chord::plain('p'), Action::OpenPalette),
            (Chord::plain(':'), Action::OpenPalette), // alias
            (Chord::plain('?'), Action::Help),
            (Chord::plain('e'), Action::FocusExplorer),
            (Chord::plain('g'), Action::FocusGit),
            (Chord::plain('t'), Action::FocusTerminal),
            (Chord::plain('a'), Action::FocusAgents),
            (Chord::plain('m'), Action::FocusMonitor),
            (Chord::plain('k'), Action::FocusTasks),
            (Chord::plain('i'), Action::FocusMcp),
            (Chord::plain('q'), Action::Quit),
            // Terminal sessions (tabs) and scrollback.
            (Chord::plain('c'), Action::NewSession),
            (Chord::plain('n'), Action::NextSession),
            (Chord::plain('b'), Action::PrevSession),
            (Chord::plain('x'), Action::CloseSession),
            (
                Chord {
                    ctrl: false,
                    alt: false,
                    shift: false,
                    key: Key::PageUp,
                },
                Action::ScrollUp,
            ),
            (
                Chord {
                    ctrl: false,
                    alt: false,
                    shift: false,
                    key: Key::PageDown,
                },
                Action::ScrollDown,
            ),
        ]
    }

    /// The action bound to `chord`, if any.
    pub fn lookup(&self, chord: &Chord) -> Option<Action> {
        self.bindings.get(chord).copied()
    }

    /// A chord bound to `action`, preferring the shortest (for hint display).
    pub fn binding_for(&self, action: Action) -> Option<Chord> {
        self.bindings
            .iter()
            .filter(|(_, &a)| a == action)
            .map(|(c, _)| c.clone())
            .min_by_key(|c| c.to_string().len())
    }

    /// All bindings as `(chord, action)` pairs, ordered by action label then
    /// chord, so the help overlay renders deterministically from the live map.
    pub fn entries(&self) -> Vec<(Chord, Action)> {
        let mut v: Vec<(Chord, Action)> =
            self.bindings.iter().map(|(c, &a)| (c.clone(), a)).collect();
        v.sort_by(|(ca, aa), (cb, ab)| {
            aa.label()
                .cmp(ab.label())
                .then_with(|| ca.to_string().cmp(&cb.to_string()))
        });
        v
    }
}

/// The input state machine: it owns the prefix key, the keymap and the current
/// [`InputMode`], and decides what each key means.
#[derive(Debug, Clone)]
pub struct InputRouter {
    mode: InputMode,
    prefix: Chord,
    keymap: Keymap,
}

impl Default for InputRouter {
    fn default() -> Self {
        InputRouter {
            mode: InputMode::Terminal,
            prefix: Chord::ctrl('g'),
            keymap: Keymap::from_bindings(Keymap::default_bindings())
                .expect("default keymap is conflict-free"),
        }
    }
}

impl InputRouter {
    /// A router with a custom prefix and keymap.
    pub fn new(prefix: Chord, keymap: Keymap) -> Self {
        InputRouter {
            mode: InputMode::Terminal,
            prefix,
            keymap,
        }
    }

    /// The current input mode.
    pub fn mode(&self) -> InputMode {
        self.mode
    }

    /// The prefix key.
    pub fn prefix(&self) -> &Chord {
        &self.prefix
    }

    /// The keymap in effect.
    pub fn keymap(&self) -> &Keymap {
        &self.keymap
    }

    /// Interpret a key event and advance the state machine.
    pub fn handle(&mut self, ev: &KeyEvent) -> Routed {
        match self.mode {
            InputMode::Terminal => {
                if Chord::from_key_event(ev).as_ref() == Some(&self.prefix) {
                    self.mode = InputMode::Command;
                    Routed::EnteredCommand
                } else {
                    Routed::Forward
                }
            }
            InputMode::Command => {
                // Command mode is single-shot: one key, then back to terminal.
                self.mode = InputMode::Terminal;
                if matches!(ev.code, KeyCode::Esc) {
                    return Routed::ExitedCommand;
                }
                match Chord::from_key_event(ev).and_then(|c| self.keymap.lookup(&c)) {
                    Some(action) => Routed::Fire(action),
                    None => Routed::ExitedCommand,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(code: KeyCode, mods: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, mods)
    }

    #[test]
    fn chord_round_trips_through_its_string_form() {
        for s in ["ctrl+g", "p", "esc", "alt+enter", "f5", "ctrl+alt+x"] {
            let chord = Chord::try_from(s.to_owned()).unwrap();
            assert_eq!(chord.to_string(), s);
        }
        assert!(Chord::try_from("ctrl+nope".to_owned()).is_err());
    }

    #[test]
    fn in_terminal_mode_only_the_prefix_is_intercepted() {
        let mut router = InputRouter::default();
        // Ordinary keys are forwarded verbatim.
        for code in [
            KeyCode::Char('a'),
            KeyCode::Char('q'),
            KeyCode::Enter,
            KeyCode::Esc,
        ] {
            assert_eq!(
                router.handle(&press(code, KeyModifiers::NONE)),
                Routed::Forward
            );
            assert_eq!(router.mode(), InputMode::Terminal);
        }
        // Even Ctrl+C (SIGINT) goes to the shell, not VELTOR.
        assert_eq!(
            router.handle(&press(KeyCode::Char('c'), KeyModifiers::CONTROL)),
            Routed::Forward
        );
        // The prefix is the one exception.
        assert_eq!(
            router.handle(&press(KeyCode::Char('g'), KeyModifiers::CONTROL)),
            Routed::EnteredCommand
        );
        assert_eq!(router.mode(), InputMode::Command);
    }

    #[test]
    fn prefix_then_binding_fires_the_action_and_returns_to_terminal() {
        let mut router = InputRouter::default();
        router.handle(&press(KeyCode::Char('g'), KeyModifiers::CONTROL));
        assert_eq!(
            router.handle(&press(KeyCode::Char('p'), KeyModifiers::NONE)),
            Routed::Fire(Action::OpenPalette)
        );
        assert_eq!(router.mode(), InputMode::Terminal);
    }

    #[test]
    fn letter_actions_are_case_insensitive() {
        let mut router = InputRouter::default();
        router.handle(&press(KeyCode::Char('g'), KeyModifiers::CONTROL));
        // Shift+Q arrives as 'Q' with the SHIFT modifier; still Quit.
        assert_eq!(
            router.handle(&press(KeyCode::Char('Q'), KeyModifiers::SHIFT)),
            Routed::Fire(Action::Quit)
        );
    }

    #[test]
    fn esc_leaves_command_mode_without_firing() {
        let mut router = InputRouter::default();
        router.handle(&press(KeyCode::Char('g'), KeyModifiers::CONTROL));
        assert_eq!(
            router.handle(&press(KeyCode::Esc, KeyModifiers::NONE)),
            Routed::ExitedCommand
        );
        assert_eq!(router.mode(), InputMode::Terminal);
    }

    #[test]
    fn unbound_key_in_command_mode_exits_quietly() {
        let mut router = InputRouter::default();
        router.handle(&press(KeyCode::Char('g'), KeyModifiers::CONTROL));
        assert_eq!(
            router.handle(&press(KeyCode::Char('z'), KeyModifiers::NONE)),
            Routed::ExitedCommand
        );
        assert_eq!(router.mode(), InputMode::Terminal);
    }

    #[test]
    fn aliases_are_allowed_but_true_conflicts_are_rejected() {
        // Two chords -> one action (alias) is fine.
        assert!(Keymap::from_bindings(Keymap::default_bindings()).is_ok());

        // One chord -> two actions is a conflict.
        let err = Keymap::from_bindings([
            (Chord::plain('x'), Action::Help),
            (Chord::plain('x'), Action::Quit),
        ])
        .unwrap_err();
        assert_eq!(err.chord, Chord::plain('x'));
    }

    #[test]
    fn binding_for_reports_a_hint_chord() {
        let keymap = Keymap::from_bindings(Keymap::default_bindings()).unwrap();
        assert_eq!(keymap.binding_for(Action::Quit), Some(Chord::plain('q')));
    }
}
