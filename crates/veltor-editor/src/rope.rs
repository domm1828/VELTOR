//! Rope-backed text buffers (plan §4.5, advanced editor).
//!
//! The MVP editor (issue #11) used a `Vec<String>`; for the full editor
//! (issue #12) the text structure is a [`ropey::Rope`], which makes edits and
//! line lookups in large files cheap and makes undo/redo snapshots nearly free
//! (a `Rope` clone shares its structure). Several [`RopeBuffer`]s can be open at
//! once — the composition root keeps one per open file (a tab).
//!
//! Columns and rows are in *characters*. There is always at least one line
//! (an empty buffer is one empty line), matching how `ropey` counts lines.

use ropey::Rope;

/// A cursor position, in character coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Cursor {
    pub row: usize,
    pub col: usize,
}

#[derive(Debug, Clone)]
struct Snapshot {
    rope: Rope,
    cursor: Cursor,
}

/// An editable, rope-backed text buffer with undo/redo and simple search.
#[derive(Debug, Clone)]
pub struct RopeBuffer {
    rope: Rope,
    cursor: Cursor,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    dirty: bool,
}

impl RopeBuffer {
    /// Build a buffer from text.
    // Not the `FromStr` trait: construction is infallible and takes a `&str`.
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(text: &str) -> RopeBuffer {
        RopeBuffer {
            rope: Rope::from_str(text),
            cursor: Cursor::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            dirty: false,
        }
    }

    /// The full text.
    pub fn text(&self) -> String {
        self.rope.to_string()
    }

    /// The number of lines (always at least 1).
    pub fn line_count(&self) -> usize {
        self.rope.len_lines()
    }

    /// The byte offset at which line `row` starts, into the text returned by
    /// [`RopeBuffer::text`]. Used to map whole-document highlight spans to lines.
    pub fn line_start_byte(&self, row: usize) -> usize {
        self.rope.line_to_byte(row)
    }

    /// The text of line `row`, without its trailing line break.
    pub fn line_text(&self, row: usize) -> String {
        let len = self.line_len(row);
        let start = self.rope.line_to_char(row);
        self.rope.slice(start..start + len).to_string()
    }

    /// Length in characters of line `row`, excluding any trailing `\n`/`\r\n`.
    fn line_len(&self, row: usize) -> usize {
        let line = self.rope.line(row);
        let mut len = line.len_chars();
        if len > 0 && line.char(len - 1) == '\n' {
            len -= 1;
            if len > 0 && line.char(len - 1) == '\r' {
                len -= 1;
            }
        }
        len
    }

    fn char_idx(&self) -> usize {
        self.rope.line_to_char(self.cursor.row) + self.cursor.col
    }

    pub fn cursor(&self) -> Cursor {
        self.cursor
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn mark_saved(&mut self) {
        self.dirty = false;
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            rope: self.rope.clone(),
            cursor: self.cursor,
        }
    }

    fn restore(&mut self, snap: Snapshot) {
        self.rope = snap.rope;
        self.cursor = snap.cursor;
        self.dirty = true;
    }

    fn checkpoint(&mut self) {
        self.undo.push(self.snapshot());
        self.redo.clear();
        self.dirty = true;
    }

    pub fn insert_char(&mut self, c: char) {
        self.checkpoint();
        let idx = self.char_idx();
        self.rope.insert_char(idx, c);
        self.cursor.col += 1;
    }

    pub fn insert_newline(&mut self) {
        self.checkpoint();
        let idx = self.char_idx();
        self.rope.insert_char(idx, '\n');
        self.cursor.row += 1;
        self.cursor.col = 0;
    }

    pub fn backspace(&mut self) {
        if self.cursor.col > 0 {
            self.checkpoint();
            let idx = self.char_idx();
            self.rope.remove(idx - 1..idx);
            self.cursor.col -= 1;
        } else if self.cursor.row > 0 {
            self.checkpoint();
            let prev_len = self.line_len(self.cursor.row - 1);
            let idx = self.rope.line_to_char(self.cursor.row);
            self.rope.remove(idx - 1..idx); // the line break before this line
            self.cursor.row -= 1;
            self.cursor.col = prev_len;
        }
    }

    pub fn delete_forward(&mut self) {
        let len = self.line_len(self.cursor.row);
        if self.cursor.col < len {
            self.checkpoint();
            let idx = self.char_idx();
            self.rope.remove(idx..idx + 1);
        } else if self.cursor.row + 1 < self.rope.len_lines() {
            self.checkpoint();
            let idx = self.char_idx();
            self.rope.remove(idx..idx + 1); // the trailing line break
        }
    }

    pub fn move_left(&mut self) {
        if self.cursor.col > 0 {
            self.cursor.col -= 1;
        } else if self.cursor.row > 0 {
            self.cursor.row -= 1;
            self.cursor.col = self.line_len(self.cursor.row);
        }
    }

    pub fn move_right(&mut self) {
        if self.cursor.col < self.line_len(self.cursor.row) {
            self.cursor.col += 1;
        } else if self.cursor.row + 1 < self.rope.len_lines() {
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
        if self.cursor.row + 1 < self.rope.len_lines() {
            self.cursor.row += 1;
            self.clamp_col();
        }
    }

    pub fn move_home(&mut self) {
        self.cursor.col = 0;
    }

    pub fn move_end(&mut self) {
        self.cursor.col = self.line_len(self.cursor.row);
    }

    fn clamp_col(&mut self) {
        self.cursor.col = self.cursor.col.min(self.line_len(self.cursor.row));
    }

    pub fn undo(&mut self) -> bool {
        if let Some(prev) = self.undo.pop() {
            self.redo.push(self.snapshot());
            self.restore(prev);
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self) -> bool {
        if let Some(next) = self.redo.pop() {
            self.undo.push(self.snapshot());
            self.restore(next);
            true
        } else {
            false
        }
    }

    /// Move the cursor to the next occurrence of `query` strictly after the
    /// current position, wrapping to the top. Returns whether a match was found.
    pub fn search_next(&mut self, query: &str) -> bool {
        if query.is_empty() {
            return false;
        }
        let rows = self.line_count();
        for step in 0..=rows {
            let row = (self.cursor.row + step) % rows;
            let from_col = if step == 0 { self.cursor.col + 1 } else { 0 };
            let line = self.line_text(row);
            let line_chars = line.chars().count();
            let start_byte = line
                .char_indices()
                .nth(from_col.min(line_chars))
                .map(|(i, _)| i)
                .unwrap_or(line.len());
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

    fn typed(text: &str) -> RopeBuffer {
        let mut b = RopeBuffer::from_str("");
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
    fn round_trips_text() {
        assert_eq!(RopeBuffer::from_str("a\nb\n").text(), "a\nb\n");
        assert_eq!(RopeBuffer::from_str("").text(), "");
        assert_eq!(RopeBuffer::from_str("one").text(), "one");
    }

    #[test]
    fn typing_inserts_and_splits_lines_with_multibyte() {
        let b = typed("hi\nté");
        assert_eq!(b.text(), "hi\nté");
        assert_eq!(b.cursor(), Cursor { row: 1, col: 2 });
        assert_eq!(b.line_count(), 2);
        assert_eq!(b.line_text(1), "té");
    }

    #[test]
    fn backspace_joins_lines() {
        let mut b = RopeBuffer::from_str("ab\ncd");
        b.cursor = Cursor { row: 1, col: 0 };
        b.backspace();
        assert_eq!(b.text(), "abcd");
        assert_eq!(b.cursor(), Cursor { row: 0, col: 2 });
    }

    #[test]
    fn delete_forward_joins_next_line() {
        let mut b = RopeBuffer::from_str("ab\ncd");
        b.cursor = Cursor { row: 0, col: 2 };
        b.delete_forward();
        assert_eq!(b.text(), "abcd");
    }

    #[test]
    fn undo_and_redo() {
        let mut b = RopeBuffer::from_str("x");
        b.move_end();
        b.insert_char('y');
        b.insert_char('z');
        assert_eq!(b.text(), "xyz");
        assert!(b.undo());
        assert_eq!(b.text(), "xy");
        assert!(b.undo());
        assert_eq!(b.text(), "x");
        assert!(!b.undo());
        assert!(b.redo());
        assert_eq!(b.text(), "xy");
    }

    #[test]
    fn search_wraps() {
        let mut b = RopeBuffer::from_str("foo\nbar\nfoo");
        assert!(b.search_next("foo"));
        assert_eq!(b.cursor(), Cursor { row: 2, col: 0 });
        assert!(b.search_next("foo"));
        assert_eq!(b.cursor(), Cursor { row: 0, col: 0 });
        assert!(!b.search_next("zzz"));
    }

    #[test]
    fn multiple_buffers_are_independent() {
        // Criterion: several buffers open at once, each with its own Ropey text.
        let mut a = RopeBuffer::from_str("alpha");
        let b = RopeBuffer::from_str("beta");
        a.move_end();
        a.insert_char('!');
        assert_eq!(a.text(), "alpha!");
        assert_eq!(b.text(), "beta"); // untouched
        assert!(a.is_dirty());
        assert!(!b.is_dirty());
    }
}
