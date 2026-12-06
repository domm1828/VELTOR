//! Snapshot tests for VELTOR's chrome rendering (issue #5 acceptance:
//! "snapshots de UI con `insta`"). They render into a Ratatui `TestBackend`
//! and snapshot the resulting character grid (symbols only, so the snapshots
//! are identical on every platform regardless of color support).

use ratatui::backend::TestBackend;
use ratatui::layout::{Position, Rect};
use ratatui::Terminal;

use veltor_ui::input::InputMode;
use veltor_ui::{CommandPalette, PaletteItem, Theme};

/// Render a closure into a fresh `width`×`height` test terminal and return the
/// buffer as text, one line per row, trailing spaces trimmed.
fn render_to_string<F>(width: u16, height: u16, draw: F) -> String
where
    F: FnOnce(&mut ratatui::Frame),
{
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|frame| draw(frame)).unwrap();
    let buffer = terminal.backend().buffer();
    let area = buffer.area();
    let mut out = String::new();
    for y in area.top()..area.bottom() {
        let mut line = String::new();
        for x in area.left()..area.right() {
            if let Some(cell) = buffer.cell(Position::new(x, y)) {
                line.push_str(cell.symbol());
            }
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

fn sample_palette() -> CommandPalette {
    CommandPalette::new(vec![
        PaletteItem::new("open-palette", "Open Palette"),
        PaletteItem::new("focus-explorer", "Focus Explorer"),
        PaletteItem::new("focus-git", "Focus Git"),
        PaletteItem::new("focus-monitor", "Focus Monitor"),
        PaletteItem::with_keywords("quit", "Quit", "exit close"),
    ])
}

#[test]
fn status_bar_terminal_mode() {
    let rendered = render_to_string(60, 1, |frame| {
        veltor_ui::render_status_bar(
            frame,
            frame.area(),
            InputMode::Terminal,
            Theme::Default,
            "Ctrl+G for commands",
        );
    });
    insta::assert_snapshot!(rendered);
}

#[test]
fn status_bar_command_mode() {
    let rendered = render_to_string(60, 1, |frame| {
        veltor_ui::render_status_bar(
            frame,
            frame.area(),
            InputMode::Command,
            Theme::Default,
            "p palette  q quit  e/g/t/a/m focus  Esc cancel",
        );
    });
    insta::assert_snapshot!(rendered);
}

#[test]
fn palette_unfiltered_lists_every_command() {
    let palette = sample_palette();
    let rendered = render_to_string(40, 8, |frame| {
        let area = Rect::new(0, 0, 40, 8);
        veltor_ui::render_palette(frame, area, &palette, Theme::Default);
    });
    insta::assert_snapshot!(rendered);
}

#[test]
fn tab_bar_marks_the_active_session() {
    let rendered = render_to_string(40, 1, |frame| {
        veltor_ui::render_tabs(
            frame,
            frame.area(),
            &["shell", "logs", "build"],
            1,
            Theme::Default,
        );
    });
    insta::assert_snapshot!(rendered);
}

#[test]
fn palette_filtered_narrows_and_highlights() {
    let mut palette = sample_palette();
    palette.push('f');
    palette.push('g'); // "Focus Git" should rise to the top
    let rendered = render_to_string(40, 8, |frame| {
        let area = Rect::new(0, 0, 40, 8);
        veltor_ui::render_palette(frame, area, &palette, Theme::Default);
    });
    insta::assert_snapshot!(rendered);
}
