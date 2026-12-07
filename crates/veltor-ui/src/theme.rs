//! Accessible UI themes (plan §3 "Navegación", §6 accesibilidad).
//!
//! Three themes ship: the default colored theme, a **no-color** theme that
//! distinguishes chrome using only text attributes (reverse/bold/underline) so
//! VELTOR stays legible where color is unavailable or unwanted, and a
//! **high-contrast** theme for low vision. A theme only styles VELTOR's own
//! chrome (status bar, command palette); the terminal panel keeps the colors
//! emitted by the program running inside it.

use ratatui::style::{Color, Modifier, Style};
use serde::{Deserialize, Serialize};

/// A selectable user-interface theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Theme {
    /// Colored theme (the default).
    #[default]
    Default,
    /// No color: chrome is distinguished by text attributes only.
    NoColor,
    /// High-contrast black/white theme for low vision.
    HighContrast,
}

impl Theme {
    /// Every theme, in cycle order.
    pub const ALL: [Theme; 3] = [Theme::Default, Theme::NoColor, Theme::HighContrast];

    /// The stable, serialized name of this theme.
    pub fn name(self) -> &'static str {
        match self {
            Theme::Default => "default",
            Theme::NoColor => "no-color",
            Theme::HighContrast => "high-contrast",
        }
    }

    /// Parse a theme from its stable name, as stored in config. Unknown names
    /// yield `None` so the caller can fall back to the default.
    pub fn from_name(name: &str) -> Option<Theme> {
        Theme::ALL.into_iter().find(|t| t.name() == name)
    }

    /// The next theme in cycle order (wraps around).
    pub fn next(self) -> Theme {
        match self {
            Theme::Default => Theme::NoColor,
            Theme::NoColor => Theme::HighContrast,
            Theme::HighContrast => Theme::Default,
        }
    }

    /// The concrete styles this theme uses to paint VELTOR's chrome.
    pub fn styles(self) -> Styles {
        match self {
            Theme::Default => Styles {
                status_bar: Style::default().fg(Color::Black).bg(Color::Cyan),
                mode_terminal: Style::default()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
                mode_command: Style::default()
                    .fg(Color::Black)
                    .bg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
                palette_border: Style::default().fg(Color::Cyan),
                palette_item: Style::default(),
                palette_selected: Style::default()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
                palette_match: Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
                warning: Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
            },
            // Color-free: rely only on reverse/bold/underline so the chrome is
            // still readable on a monochrome terminal or with NO_COLOR set.
            Theme::NoColor => Styles {
                status_bar: Style::default().add_modifier(Modifier::REVERSED),
                mode_terminal: Style::default().add_modifier(Modifier::REVERSED),
                mode_command: Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD),
                palette_border: Style::default(),
                palette_item: Style::default(),
                palette_selected: Style::default().add_modifier(Modifier::REVERSED),
                palette_match: Style::default().add_modifier(Modifier::UNDERLINED | Modifier::BOLD),
                warning: Style::default().add_modifier(Modifier::BOLD),
            },
            Theme::HighContrast => Styles {
                status_bar: Style::default()
                    .fg(Color::Black)
                    .bg(Color::White)
                    .add_modifier(Modifier::BOLD),
                mode_terminal: Style::default()
                    .fg(Color::Black)
                    .bg(Color::White)
                    .add_modifier(Modifier::BOLD),
                mode_command: Style::default()
                    .fg(Color::White)
                    .bg(Color::Black)
                    .add_modifier(Modifier::BOLD),
                palette_border: Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
                palette_item: Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
                palette_selected: Style::default()
                    .fg(Color::Black)
                    .bg(Color::White)
                    .add_modifier(Modifier::BOLD),
                palette_match: Style::default()
                    .fg(Color::Black)
                    .bg(Color::White)
                    .add_modifier(Modifier::UNDERLINED | Modifier::BOLD),
                warning: Style::default()
                    .fg(Color::White)
                    .bg(Color::Black)
                    .add_modifier(Modifier::BOLD),
            },
        }
    }
}

/// The concrete styles a [`Theme`] resolves to, consumed by the chrome
/// rendering helpers (see [`crate::chrome`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Styles {
    /// Base style of the status bar.
    pub status_bar: Style,
    /// Mode indicator when input goes to the terminal.
    pub mode_terminal: Style,
    /// Mode indicator when input drives VELTOR (after the prefix).
    pub mode_command: Style,
    /// Border of the command palette.
    pub palette_border: Style,
    /// A non-selected palette row.
    pub palette_item: Style,
    /// The selected palette row.
    pub palette_selected: Style,
    /// Characters within a palette row matched by the query.
    pub palette_match: Style,
    /// Warning text (e.g. the terminal-too-small notice).
    pub warning: Style,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycles_through_every_theme() {
        let mut seen = Vec::new();
        let mut t = Theme::default();
        for _ in 0..Theme::ALL.len() {
            seen.push(t);
            t = t.next();
        }
        assert_eq!(t, Theme::default(), "cycle must return to the start");
        for theme in Theme::ALL {
            assert!(seen.contains(&theme), "{theme:?} missing from the cycle");
        }
    }

    #[test]
    fn no_color_theme_uses_no_color() {
        let s = Theme::NoColor.styles();
        for style in [
            s.status_bar,
            s.mode_command,
            s.palette_selected,
            s.palette_match,
        ] {
            assert_eq!(style.fg, None, "no-color theme set a foreground color");
            assert_eq!(style.bg, None, "no-color theme set a background color");
        }
    }

    #[test]
    fn theme_names_are_stable() {
        assert_eq!(Theme::Default.name(), "default");
        assert_eq!(Theme::NoColor.name(), "no-color");
        assert_eq!(Theme::HighContrast.name(), "high-contrast");
    }

    #[test]
    fn from_name_round_trips_and_rejects_unknown() {
        for theme in Theme::ALL {
            assert_eq!(Theme::from_name(theme.name()), Some(theme));
        }
        assert_eq!(Theme::from_name("nope"), None);
    }

    #[test]
    fn theme_round_trips_through_serde() {
        for theme in Theme::ALL {
            let json = serde_json::to_string(&theme).unwrap();
            assert_eq!(json, format!("\"{}\"", theme.name()));
            let back: Theme = serde_json::from_str(&json).unwrap();
            assert_eq!(back, theme);
        }
    }
}
