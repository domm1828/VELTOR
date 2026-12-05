//! Ratatui views, layout, command palette and input modes.
//!
//! Part of the VELTOR workspace. See `docs/architecture.md`.
//!
//! Phase 0 spike (issue #2): a panic hook that restores the terminal, and a
//! renderer that draws a [`vt100::Screen`] into a Ratatui frame. This crate
//! depends on `ratatui` and `vt100` (external) but not on `veltor-terminal`:
//! the screen is passed in by the composition root (see ADR 0004).

use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::Frame;

/// Crate name, exposed for diagnostics and smoke tests.
pub const CRATE_NAME: &str = "veltor-ui";

/// Install a panic hook that restores the terminal (leaves raw mode and the
/// alternate screen, shows the cursor) before the default hook prints the
/// panic. A crash must never leave the user's terminal broken (plan §4.12).
///
/// Chains the previous hook, so it composes with `ratatui::init`'s own hook.
pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // Best-effort restore; ignore errors since we are already panicking.
        ratatui::restore();
        previous(info);
    }));
}

/// Draw `screen` into `area` of `frame`, cell by cell, preserving colors and
/// text attributes, and place the cursor if the screen shows one.
pub fn render_screen(frame: &mut Frame, area: Rect, screen: &vt100::Screen) {
    let (rows, cols) = screen.size();
    // vt100 reports the size as NonZero<u16>.
    let rows = rows.get();
    let cols = cols.get();
    {
        let buf = frame.buffer_mut();
        for y in 0..area.height.min(rows) {
            for x in 0..area.width.min(cols) {
                let Some(src) = screen.cell(y, x) else {
                    continue;
                };
                let pos = Position::new(area.x + x, area.y + y);
                let Some(dst) = buf.cell_mut(pos) else {
                    continue;
                };
                let contents = src.contents();
                if contents.is_empty() {
                    dst.set_symbol(" ");
                } else {
                    dst.set_symbol(contents);
                }
                let mut style = Style::default()
                    .fg(convert_color(src.fgcolor()))
                    .bg(convert_color(src.bgcolor()));
                if src.bold() {
                    style = style.add_modifier(Modifier::BOLD);
                }
                if src.italic() {
                    style = style.add_modifier(Modifier::ITALIC);
                }
                if src.underline() {
                    style = style.add_modifier(Modifier::UNDERLINED);
                }
                if src.inverse() {
                    style = style.add_modifier(Modifier::REVERSED);
                }
                dst.set_style(style);
            }
        }
    }

    if !screen.hide_cursor() {
        let (cy, cx) = screen.cursor_position();
        if cy < area.height && cx < area.width {
            frame.set_cursor_position(Position::new(area.x + cx, area.y + cy));
        }
    }
}

/// Map a `vt100` color to a Ratatui color.
fn convert_color(color: vt100::Color) -> Color {
    match color {
        vt100::Color::Default => Color::Reset,
        vt100::Color::Idx(i) => Color::Indexed(i),
        vt100::Color::Rgb(r, g, b) => Color::Rgb(r, g, b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_is_set() {
        assert_eq!(CRATE_NAME, "veltor-ui");
    }

    #[test]
    fn converts_colors() {
        assert_eq!(convert_color(vt100::Color::Default), Color::Reset);
        assert_eq!(convert_color(vt100::Color::Idx(5)), Color::Indexed(5));
        assert_eq!(
            convert_color(vt100::Color::Rgb(1, 2, 3)),
            Color::Rgb(1, 2, 3)
        );
    }
}
