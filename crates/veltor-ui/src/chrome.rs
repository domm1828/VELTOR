//! Rendering of VELTOR's own chrome: the status bar, the command palette
//! overlay, and the "terminal too small" notice. These draw on top of the
//! panels and are themed via [`crate::Theme`].

use ratatui::layout::{Alignment, Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph};
use ratatui::Frame;

use crate::input::InputMode;
use crate::palette::CommandPalette;
use crate::theme::Theme;

/// The smallest terminal VELTOR will lay panels out in. Below this it shows a
/// notice instead (plan §3: "Tamaño mínimo de terminal definido").
pub const MIN_COLS: u16 = 60;
/// The smallest terminal height VELTOR will lay panels out in.
pub const MIN_ROWS: u16 = 16;

/// Whether `area` is at least the minimum usable size.
pub fn fits_minimum(area: Rect) -> bool {
    area.width >= MIN_COLS && area.height >= MIN_ROWS
}

/// A `Rect` of at most `width`×`height`, centered within `area`.
pub fn centered_rect(area: Rect, width: u16, height: u16) -> Rect {
    let w = width.min(area.width);
    let h = height.min(area.height);
    let x = area.x + (area.width.saturating_sub(w)) / 2;
    let y = area.y + (area.height.saturating_sub(h)) / 2;
    Rect {
        x,
        y,
        width: w,
        height: h,
    }
}

/// Draw the standard overlay frame into `area`: clear the region, draw a themed
/// border with `title` along the top and a key-hint `footer` along the bottom,
/// and return the inner [`Rect`] the caller should render its body into. This
/// gives every overlay the same border, title placement and footer (issue #79).
pub fn render_overlay(
    frame: &mut Frame,
    area: Rect,
    theme: Theme,
    title: &str,
    footer: &str,
) -> Rect {
    let styles = theme.styles();
    frame.render_widget(Clear, area);
    let mut block = Block::default()
        .borders(Borders::ALL)
        .border_style(styles.palette_border)
        .title_top(Line::from(Span::styled(
            format!(" {title} "),
            styles.palette_match,
        )));
    if !footer.is_empty() {
        block = block.title_bottom(
            Line::from(Span::styled(format!(" {footer} "), styles.palette_item)).right_aligned(),
        );
    }
    let inner = block.inner(area);
    frame.render_widget(block, area);
    inner
}

/// Draw a dimmed, centered empty-state `message` into `area`, for an overlay
/// whose panel currently has no data (issue #79).
pub fn render_empty_state(frame: &mut Frame, area: Rect, theme: Theme, message: &str) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let styles = theme.styles();
    let row = Rect {
        x: area.x,
        y: area.y + area.height / 2,
        width: area.width,
        height: 1,
    };
    frame.render_widget(
        Paragraph::new(message)
            .style(styles.palette_item.add_modifier(Modifier::DIM))
            .alignment(Alignment::Center),
        row,
    );
}

/// A themed dashboard panel frame: a rounded border with a dimmed section
/// `title`, accented when `focused`. Render it, then draw into its `inner`.
pub fn panel_block(theme: Theme, title: &str, focused: bool) -> Block<'static> {
    let styles = theme.styles();
    let border = if focused {
        styles.palette_match
    } else {
        styles.palette_border
    };
    let title_style = if focused {
        styles.palette_match.add_modifier(Modifier::BOLD)
    } else {
        styles.palette_item.add_modifier(Modifier::DIM)
    };
    Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(border)
        .title_top(Line::from(Span::styled(format!(" {title} "), title_style)))
}

/// Draw a labeled horizontal bar (gauge) on a single-row `area`:
/// `LABEL ███████░░░░ 42%`. `fill` styles the filled portion; the track is
/// dimmed. `percent` is clamped to 0..=100.
pub fn render_hgauge(
    frame: &mut Frame,
    area: Rect,
    theme: Theme,
    label: &str,
    percent: u16,
    fill: Style,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let styles = theme.styles();
    let pct = percent.min(100);
    let label_w = (label.chars().count() as u16 + 1).min(area.width);
    let pct_w = 5u16.min(area.width.saturating_sub(label_w));
    let bar_w = area.width.saturating_sub(label_w + pct_w);
    let filled = (bar_w as u32 * pct as u32 / 100) as u16;

    let mut spans = vec![Span::styled(
        format!("{label} "),
        styles.palette_item.add_modifier(Modifier::DIM),
    )];
    if bar_w > 0 {
        spans.push(Span::styled("█".repeat(filled as usize), fill));
        spans.push(Span::styled(
            "░".repeat((bar_w - filled) as usize),
            styles.palette_border.add_modifier(Modifier::DIM),
        ));
    }
    spans.push(Span::styled(format!("{pct:>3}% "), styles.palette_item));
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// Draw the status bar: a mode indicator (`TERMINAL` or `COMMAND`) followed by
/// a hint line, themed for the active [`Theme`].
pub fn render_status_bar(frame: &mut Frame, area: Rect, mode: InputMode, theme: Theme, hint: &str) {
    let styles = theme.styles();
    let (label, mode_style) = match mode {
        InputMode::Terminal => (" TERMINAL ", styles.mode_terminal),
        InputMode::Command => (" COMMAND ", styles.mode_command),
    };
    let line = Line::from(vec![
        Span::styled(label, mode_style),
        Span::styled(format!(" {hint}"), styles.status_bar),
    ]);
    frame.render_widget(Paragraph::new(line).style(styles.status_bar), area);
}

/// Draw the tab bar: one chip per terminal session, the active one highlighted.
pub fn render_tabs(frame: &mut Frame, area: Rect, labels: &[&str], active: usize, theme: Theme) {
    let styles = theme.styles();
    let mut spans = Vec::with_capacity(labels.len());
    for (i, label) in labels.iter().enumerate() {
        let style = if i == active {
            styles.palette_selected
        } else {
            styles.status_bar
        };
        spans.push(Span::styled(format!(" {}:{} ", i + 1, label), style));
    }
    // A visible affordance for opening another tab.
    spans.push(Span::styled(" + ", styles.palette_item));
    frame.render_widget(
        Paragraph::new(Line::from(spans)).style(styles.status_bar),
        area,
    );
}

/// Draw the command palette overlay inside `area`, clearing what is behind it.
/// `area` should already be the (centered) rectangle the palette occupies.
/// Returns the rows area where the matches are drawn (item `i` of the visible
/// window at row `area.y + i`), so a caller can map a mouse click to a match.
pub fn render_palette(
    frame: &mut Frame,
    area: Rect,
    palette: &CommandPalette,
    theme: Theme,
) -> Rect {
    let styles = theme.styles();
    frame.render_widget(Clear, area);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(styles.palette_border)
        .title(" Command Palette ")
        .title_style(styles.palette_border);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let empty = Rect { height: 0, ..inner };
    if inner.height == 0 {
        return empty;
    }

    // First inner row: the query prompt.
    let query_area = Rect { height: 1, ..inner };
    frame.render_widget(
        Paragraph::new(Line::from(format!("> {}", palette.query()))).style(styles.palette_item),
        query_area,
    );

    // Remaining rows: the matches, scrolled to keep the selection visible.
    let rows = inner.height.saturating_sub(1) as usize;
    if rows == 0 {
        return empty;
    }
    let matches = palette.matches();
    let selected = palette.selected();
    let offset = selected.saturating_sub(rows - 1);

    let lines: Vec<Line> = matches
        .iter()
        .enumerate()
        .skip(offset)
        .take(rows)
        .map(|(i, m)| {
            let item = palette.item(m);
            let base = if i == selected {
                styles.palette_selected
            } else {
                styles.palette_item
            };
            let marker = if i == selected { "› " } else { "  " };
            let mut spans = vec![Span::styled(marker, base)];
            let mut used = marker.chars().count();
            for (ci, ch) in item.title.chars().enumerate() {
                let style = if m.positions.contains(&ci) {
                    styles.palette_match
                } else {
                    base
                };
                spans.push(Span::styled(ch.to_string(), style));
                used += 1;
            }
            // Dimmed description after the title.
            if !item.description.is_empty() {
                let desc = format!("  {}", item.description);
                used += desc.chars().count();
                spans.push(Span::styled(desc, base.add_modifier(Modifier::DIM)));
            }
            // Right-aligned shortcut.
            if !item.shortcut.is_empty() {
                let width = inner.width as usize;
                let sc_len = item.shortcut.chars().count();
                let pad = width.saturating_sub(used + sc_len);
                if pad > 0 {
                    spans.push(Span::styled(" ".repeat(pad), base));
                }
                spans.push(Span::styled(
                    item.shortcut.clone(),
                    base.add_modifier(Modifier::BOLD),
                ));
            }
            Line::from(spans)
        })
        .collect();

    let list_area = Rect {
        y: inner.y + 1,
        height: inner.height - 1,
        ..inner
    };
    frame.render_widget(Paragraph::new(lines).style(styles.palette_item), list_area);
    list_area
}

/// Draw the "terminal too small" notice centered in `area`.
pub fn render_too_small(frame: &mut Frame, area: Rect, theme: Theme) {
    let styles = theme.styles();
    frame.render_widget(Clear, area);
    let text = vec![
        Line::from("Terminal too small"),
        Line::from(format!("Need at least {MIN_COLS}x{MIN_ROWS}")),
    ];
    let box_area = centered_rect(area, MIN_COLS.min(area.width), 2);
    frame.render_widget(Paragraph::new(text).style(styles.warning), box_area);
    // Keep the cursor out of the way.
    frame.set_cursor_position(Position::new(area.x, area.y));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimum_size_gate() {
        let small = Rect::new(0, 0, 40, 10);
        let big = Rect::new(0, 0, 120, 40);
        assert!(!fits_minimum(small));
        assert!(fits_minimum(big));
    }

    #[test]
    fn centered_rect_is_centered_and_clamped() {
        let area = Rect::new(0, 0, 100, 50);
        let r = centered_rect(area, 40, 20);
        assert_eq!((r.width, r.height), (40, 20));
        assert_eq!((r.x, r.y), (30, 15));
        // Clamps to the area when asked for more than exists.
        let r2 = centered_rect(area, 200, 200);
        assert_eq!((r2.width, r2.height), (100, 50));
    }
}
