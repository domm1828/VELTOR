//! A small, dependency-free text buffer for the MVP editor (plan §4.5).
//!
//! `tui-textarea` (the widget the plan suggests) is pinned to an older
//! `ratatui`/`crossterm` than VELTOR uses, and a widget cannot render into a
//! `Frame` from a different `ratatui` version, so the editing model lives here
//! instead — pure logic, rendered by the composition root with VELTOR's own
//! `ratatui`. Keeping it here also makes editing, undo/redo and search
//! unit-testable without a terminal.
//!
//! Columns and rows are counted in *characters* (not bytes), so multi-byte
//! UTF-8 is handled correctly. There is always at least one line.

/// A cursor position, in character coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Cursor {
    pub row: usize,
    pub col: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Snapshot {
    lines: Vec<String>,
    cursor: Cursor,
}

/// An editable, multi-line text buffer with undo/redo and simple search.
#[derive(Debug, Clone)]
pub struct EditBuffer {
    lines: Vec<String>,
    cursor: Cursor,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    dirty: bool,
}

impl EditBuffer {
    /// Build a buffer from text. Lines are split on `\n`; a trailing newline
    /// yields a final empty line (so the text round-trips through [`text`]).
    // Not the `FromStr` trait: construction is infallible and takes a `&str`.
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(text: &str) -> EditBuffer {
        let lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
        EditBuffer {
            lines: if lines.is_empty() {
                vec![String::new()]
            } else {
                lines
            },
            cursor: Cursor::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            dirty: false,
        }
    }

    /// The full text, lines joined with `\n`.
    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    /// The lines, for rendering.
    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    /// The current cursor position.
    pub fn cursor(&self) -> Cursor {
        self.cursor
    }

    /// Whether there are unsaved edits.
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Mark the buffer as matching what is on disk (called after a save/reload).
    pub fn mark_saved(&mut self) {
        self.dirty = false;
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            lines: self.lines.clone(),
            cursor: self.cursor,
        }
    }

    fn restore(&mut self, snap: Snapshot) {
        self.lines = snap.lines;
        self.cursor = snap.cursor;
        self.dirty = true;
    }

    /// Record the pre-edit state so the edit can be undone, and drop the redo
    /// stack (a fresh edit forks history).
    fn checkpoint(&mut self) {
        self.undo.push(self.snapshot());
        self.redo.clear();
        self.dirty = true;
    }

    fn line_chars(&self, row: usize) -> usize {
        self.lines[row].chars().count()
    }

    fn byte_at(line: &str, col: usize) -> usize {
        line.char_indices()
            .nth(col)
            .map(|(i, _)| i)
            .unwrap_or(line.len())
    }

    /// Insert a character at the cursor.
    pub fn insert_char(&mut self, c: char) {
        self.checkpoint();
        let byte = Self::byte_at(&self.lines[self.cursor.row], self.cursor.col);
        self.lines[self.cursor.row].insert(byte, c);
        self.cursor.col += 1;
    }

    /// Split the current line at the cursor (press Enter).
    pub fn insert_newline(&mut self) {
        self.checkpoint();
        let byte = Self::byte_at(&self.lines[self.cursor.row], self.cursor.col);
        let rest = self.lines[self.cursor.row].split_off(byte);
        self.lines.insert(self.cursor.row + 1, rest);
        self.cursor.row += 1;
        self.cursor.col = 0;
    }

    /// Delete the character before the cursor, joining lines at column 0.
    pub fn backspace(&mut self) {
        if self.cursor.col > 0 {
            self.checkpoint();
            let line = &mut self.lines[self.cursor.row];
            let start = Self::byte_at(line, self.cursor.col - 1);
            let end = Self::byte_at(line, self.cursor.col);
            line.replace_range(start..end, "");
            self.cursor.col -= 1;
        } else if self.cursor.row > 0 {
            self.checkpoint();
            let current = self.lines.remove(self.cursor.row);
            self.cursor.row -= 1;
            self.cursor.col = self.line_chars(self.cursor.row);
            self.lines[self.cursor.row].push_str(&current);
        }
    }

    /// Delete the character at the cursor (forward delete).
    pub fn delete_forward(&mut self) {
        let len = self.line_chars(self.cursor.row);
        if self.cursor.col < len {
            self.checkpoint();
            let line = &mut self.lines[self.cursor.row];
            let start = Self::byte_at(line, self.cursor.col);
            let end = Self::byte_at(line, self.cursor.col + 1);
            line.replace_range(start..end, "");
        } else if self.cursor.row + 1 < self.lines.len() {
            self.checkpoint();
            let next = self.lines.remove(self.cursor.row + 1);
            self.lines[self.cursor.row].push_str(&next);
        }
    }

    pub fn move_left(&mut self) {
        if self.cursor.col > 0 {
            self.cursor.col -= 1;
        } else if self.cursor.row > 0 {
            self.cursor.row -= 1;
            self.cursor.col = self.line_chars(self.cursor.row);
        }
    }

    pub fn move_right(&mut self) {
        if self.cursor.col < self.line_chars(self.cursor.row) {
            self.cursor.col += 1;
        } else if self.cursor.row + 1 < self.lines.len() {
            self.cursor.row += 1;
            self.cursor.col = 0;
        }
    }

    pub fn move_up(&mut self) {
        if self.cursor.row > 0 {
            self.cursor.row -= 1;
            self.clamp_col();
        }
    }

    pub fn move_down(&mut self) {
        if self.cursor.row + 1 < self.lines.len() {
            self.cursor.row += 1;
            self.clamp_col();
        }
    }

    pub fn move_home(&mut self) {
        self.cursor.col = 0;
    }

    pub fn move_end(&mut self) {
        self.cursor.col = self.line_chars(self.cursor.row);
    }

    fn clamp_col(&mut self) {
        self.cursor.col = self.cursor.col.min(self.line_chars(self.cursor.row));
    }

    /// Undo the last edit, if any. Returns whether anything changed.
    pub fn undo(&mut self) -> bool {
        if let Some(prev) = self.undo.pop() {
            self.redo.push(self.snapshot());
            self.restore(prev);
            true
        } else {
            false
        }
    }

    /// Redo the last undone edit, if any. Returns whether anything changed.
    pub fn redo(&mut self) -> bool {
        if let Some(next) = self.redo.pop() {
            self.undo.push(self.snapshot());
            self.restore(next);
            true
        } else {
            false
        }
    }

    /// Move the cursor to the next occurrence of `query` at or after the current
    /// position, wrapping to the top. Returns whether a match was found.
    pub fn search_next(&mut self, query: &str) -> bool {
        if query.is_empty() {
            return false;
        }
        let rows = self.lines.len();
        // Start just after the cursor so repeated searches advance.
        for step in 0..=rows {
            let row = (self.cursor.row + step) % rows;
            let from_col = if step == 0 { self.cursor.col + 1 } else { 0 };
            let line = &self.lines[row];
            let start_byte = Self::byte_at(line, from_col.min(line.chars().count()));
            if let Some(rel) = line[start_byte..].find(query) {
                let byte_pos = start_byte + rel;
                let col = line[..byte_pos].chars().count();
                self.cursor = Cursor { row, col };
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(text: &str) -> EditBuffer {
        let mut b = EditBuffer::from_str("");
        for c in text.chars() {
            if c == '\n' {
                b.insert_newline();
            } else {
                b.insert_char(c);
            }
        }
        b
    }

    #[test]
    fn round_trips_text_including_trailing_newline() {
        assert_eq!(EditBuffer::from_str("a\nb\n").text(), "a\nb\n");
        assert_eq!(EditBuffer::from_str("").text(), "");
        assert_eq!(EditBuffer::from_str("one line").text(), "one line");
    }

    #[test]
    fn typing_inserts_and_splits_lines() {
        let b = typed("hi\nté"); // multi-byte char handled
        assert_eq!(b.text(), "hi\nté");
        assert_eq!(b.cursor(), Cursor { row: 1, col: 2 });
    }

    #[test]
    fn backspace_joins_lines() {
        let mut b = EditBuffer::from_str("ab\ncd");
        b.cursor = Cursor { row: 1, col: 0 };
        b.backspace();
        assert_eq!(b.text(), "abcd");
        assert_eq!(b.cursor(), Cursor { row: 0, col: 2 });
    }

    #[test]
    fn undo_and_redo_restore_content_and_cursor() {
        let mut b = EditBuffer::from_str("x");
        b.move_end();
        b.insert_char('y'); // "xy"
        b.insert_char('z'); // "xyz"
        assert_eq!(b.text(), "xyz");

        assert!(b.undo());
        assert_eq!(b.text(), "xy");
        assert!(b.undo());
        assert_eq!(b.text(), "x");
        assert!(!b.undo()); // nothing left

        assert!(b.redo());
        assert_eq!(b.text(), "xy");
        assert!(b.redo());
        assert_eq!(b.text(), "xyz");
        assert!(!b.redo());
    }

    #[test]
    fn a_new_edit_forks_the_redo_history() {
        let mut b = EditBuffer::from_str("");
        b.insert_char('a');
        b.insert_char('b');
        b.undo(); // "a", redo has "ab"
        b.insert_char('c'); // forks: "ac"
        assert_eq!(b.text(), "ac");
        assert!(!b.redo()); // the old "ab" redo was dropped
    }

    #[test]
    fn dirty_flag_tracks_edits_and_saves() {
        let mut b = EditBuffer::from_str("hello");
        assert!(!b.is_dirty());
        b.move_end();
        b.insert_char('!');
        assert!(b.is_dirty());
        b.mark_saved();
        assert!(!b.is_dirty());
    }

    #[test]
    fn search_finds_next_after_the_cursor_and_wraps() {
        let mut b = EditBuffer::from_str("foo\nbar\nfoo");
        // search_next moves to the next match strictly after the cursor, so from
        // (0,0) — already sitting on the row-0 match — it advances to row 2.
        assert!(b.search_next("foo"));
        assert_eq!(b.cursor(), Cursor { row: 2, col: 0 });
        // Then it wraps back to the row-0 match.
        assert!(b.search_next("foo"));
        assert_eq!(b.cursor(), Cursor { row: 0, col: 0 });
        // And advances again, cycling through all matches.
        assert!(b.search_next("foo"));
        assert_eq!(b.cursor(), Cursor { row: 2, col: 0 });
        assert!(!b.search_next("zzz"));
    }

    #[test]
    fn search_finds_a_match_within_a_line() {
        let mut b = EditBuffer::from_str("a needle here");
        assert!(b.search_next("needle"));
        assert_eq!(b.cursor(), Cursor { row: 0, col: 2 });
    }
}
