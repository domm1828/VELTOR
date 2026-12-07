//! The command palette: a fuzzy-searchable list of actions (plan §3
//! "Navegación").
//!
//! The matcher is a small, dependency-free subsequence scorer: a query matches
//! an entry when its characters appear in order, and the score rewards matches
//! at the start of the text, at word boundaries, and in consecutive runs, so
//! `op` ranks `Open Palette` above `Focus Monitor`. The matched character
//! positions are returned so the view can highlight them.

/// One entry in the command palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteItem {
    /// Opaque identifier the application maps back to an effect.
    pub id: String,
    /// The label shown to the user and searched for highlights.
    pub title: String,
    /// Extra, non-highlighted search text (synonyms, category).
    pub keywords: String,
    /// A short, dimmed description shown after the title. Empty hides it.
    pub description: String,
    /// The keyboard shortcut shown right-aligned (e.g. `^G e`). Empty hides it.
    pub shortcut: String,
}

impl PaletteItem {
    /// A palette item with no extra keywords.
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> PaletteItem {
        PaletteItem {
            id: id.into(),
            title: title.into(),
            keywords: String::new(),
            description: String::new(),
            shortcut: String::new(),
        }
    }

    /// A palette item with extra search keywords.
    pub fn with_keywords(
        id: impl Into<String>,
        title: impl Into<String>,
        keywords: impl Into<String>,
    ) -> PaletteItem {
        PaletteItem {
            keywords: keywords.into(),
            ..PaletteItem::new(id, title)
        }
    }

    /// Set the dimmed description (builder style).
    pub fn with_description(mut self, description: impl Into<String>) -> PaletteItem {
        self.description = description.into();
        self
    }

    /// Set the right-aligned shortcut text (builder style).
    pub fn with_shortcut(mut self, shortcut: impl Into<String>) -> PaletteItem {
        self.shortcut = shortcut.into();
        self
    }
}

/// A filtered, scored reference to an item, with the matched title positions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    /// Index into the palette's full item list.
    pub index: usize,
    /// Match score (higher is better).
    pub score: i32,
    /// Character indices in the item's title that the query matched.
    pub positions: Vec<usize>,
}

/// A command palette: a fixed set of items plus the current query and
/// selection. Filtering is recomputed whenever the query changes.
#[derive(Debug, Clone)]
pub struct CommandPalette {
    items: Vec<PaletteItem>,
    query: String,
    matches: Vec<Match>,
    selected: usize,
    /// Ids of recently run commands, most-recent first (capped).
    recent: Vec<String>,
}

/// How many recent commands influence ordering.
const RECENT_CAP: usize = 8;

impl CommandPalette {
    /// Build a palette over `items`, with an empty query (everything matches).
    pub fn new(items: Vec<PaletteItem>) -> CommandPalette {
        let mut palette = CommandPalette {
            items,
            query: String::new(),
            matches: Vec::new(),
            selected: 0,
            recent: Vec::new(),
        };
        palette.recompute();
        palette
    }

    /// Record that the command `id` was run, so it sorts earlier next time.
    pub fn record_use(&mut self, id: &str) {
        self.recent.retain(|r| r != id);
        self.recent.insert(0, id.to_owned());
        self.recent.truncate(RECENT_CAP);
        self.recompute();
    }

    /// The recency bonus for an item id: higher for more-recently-used, 0 if
    /// never used. Kept small so it only breaks ties and nudges the empty-query
    /// list, never overriding a strong fuzzy match.
    fn recency_bonus(&self, id: &str) -> i32 {
        match self.recent.iter().position(|r| r == id) {
            Some(pos) => (RECENT_CAP - pos) as i32 * 2,
            None => 0,
        }
    }

    /// Clear the query and selection (e.g. when reopening the palette).
    pub fn reset(&mut self) {
        self.query.clear();
        self.selected = 0;
        self.recompute();
    }

    /// The current query string.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Append a character to the query.
    pub fn push(&mut self, c: char) {
        self.query.push(c);
        self.recompute();
    }

    /// Remove the last character of the query.
    pub fn backspace(&mut self) {
        self.query.pop();
        self.recompute();
    }

    /// The current matches, best first.
    pub fn matches(&self) -> &[Match] {
        &self.matches
    }

    /// The index of the highlighted match within [`Self::matches`].
    pub fn selected(&self) -> usize {
        self.selected
    }

    /// Move the highlight down one row (saturating at the last match).
    pub fn select_next(&mut self) {
        if !self.matches.is_empty() && self.selected + 1 < self.matches.len() {
            self.selected += 1;
        }
    }

    /// Move the highlight up one row (saturating at the first match).
    pub fn select_prev(&mut self) {
        self.selected = self.selected.saturating_sub(1);
    }

    /// The item the given match refers to.
    pub fn item(&self, m: &Match) -> &PaletteItem {
        &self.items[m.index]
    }

    /// The currently highlighted item, or `None` when nothing matches.
    pub fn selected_item(&self) -> Option<&PaletteItem> {
        self.matches
            .get(self.selected)
            .map(|m| &self.items[m.index])
    }

    fn recompute(&mut self) {
        let mut matches: Vec<Match> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| {
                score_item(&self.query, item).map(|(score, positions)| Match {
                    index,
                    score: score + self.recency_bonus(&item.id),
                    positions,
                })
            })
            .collect();
        // Best score first; ties broken by original order for stable output.
        matches.sort_by(|a, b| b.score.cmp(&a.score).then(a.index.cmp(&b.index)));
        self.matches = matches;
        if self.selected >= self.matches.len() {
            self.selected = self.matches.len().saturating_sub(1);
        }
    }
}

/// Score an item against the query. Matches the title (keeping positions for
/// highlighting); if the title does not match, falls back to the keywords with
/// a penalty and no positions.
fn score_item(query: &str, item: &PaletteItem) -> Option<(i32, Vec<usize>)> {
    if query.is_empty() {
        return Some((0, Vec::new()));
    }
    if let Some((score, positions)) = fuzzy(query, &item.title) {
        return Some((score, positions));
    }
    if !item.keywords.is_empty() {
        if let Some((score, _)) = fuzzy(query, &item.keywords) {
            return Some((score - 50, Vec::new()));
        }
    }
    None
}

/// Subsequence fuzzy match of `query` within `text`, case-insensitive.
/// Returns the score and the matched character positions (indices into
/// `text`'s `char` sequence), or `None` if `query` is not a subsequence.
fn fuzzy(query: &str, text: &str) -> Option<(i32, Vec<usize>)> {
    let q: Vec<char> = query.chars().flat_map(|c| c.to_lowercase()).collect();
    if q.is_empty() {
        return Some((0, Vec::new()));
    }
    let chars: Vec<char> = text.chars().collect();
    let lower: Vec<char> = text.chars().map(|c| c.to_ascii_lowercase()).collect();

    let mut qi = 0;
    let mut score = 0;
    let mut positions = Vec::with_capacity(q.len());
    let mut prev_match: Option<usize> = None;

    for (ti, &tc) in lower.iter().enumerate() {
        if qi >= q.len() || tc != q[qi] {
            continue;
        }
        let mut bonus = 1;
        if ti == 0 {
            bonus += 15; // matches the very start of the text
        } else if !chars[ti - 1].is_alphanumeric() {
            bonus += 10; // matches at a word boundary
        }
        if ti > 0 && prev_match == Some(ti - 1) {
            bonus += 15; // consecutive with the previous match
        }
        score += bonus;
        positions.push(ti);
        prev_match = Some(ti);
        qi += 1;
    }

    (qi == q.len()).then_some((score, positions))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> CommandPalette {
        CommandPalette::new(vec![
            PaletteItem::new("open-palette", "Open Palette"),
            PaletteItem::new("focus-monitor", "Focus Monitor"),
            PaletteItem::new("focus-git", "Focus Git"),
            PaletteItem::with_keywords("quit", "Quit", "exit close"),
        ])
    }

    #[test]
    fn empty_query_matches_everything_in_order() {
        let palette = sample();
        assert_eq!(palette.matches().len(), 4);
        assert_eq!(palette.matches()[0].index, 0);
    }

    #[test]
    fn fuzzy_ranks_prefix_and_consecutive_matches_first() {
        let mut palette = sample();
        palette.push('o');
        palette.push('p');
        // "op" hits the start of "Open Palette" (O...P word boundary) above
        // the scattered match in "Focus mOnitor"/"focus git".
        assert_eq!(palette.selected_item().unwrap().id, "open-palette");
    }

    #[test]
    fn highlight_positions_point_at_matched_chars() {
        let mut palette = sample();
        palette.push('g'); // matches "Focus Git" and "Open palette"? only Git
        let top = &palette.matches()[0];
        let item = palette.item(top);
        assert_eq!(item.id, "focus-git");
        // Position must land on a 'g'/'G' in the title.
        let title: Vec<char> = item.title.chars().collect();
        for &p in &top.positions {
            assert_eq!(title[p].to_ascii_lowercase(), 'g');
        }
    }

    #[test]
    fn keywords_match_when_the_title_does_not() {
        let mut palette = sample();
        palette.push('e');
        palette.push('x');
        palette.push('i');
        palette.push('t'); // "exit" is only in Quit's keywords
        assert!(palette
            .matches()
            .iter()
            .any(|m| palette.item(m).id == "quit"));
    }

    #[test]
    fn non_subsequence_query_filters_everything_out() {
        let mut palette = sample();
        for c in "zzzz".chars() {
            palette.push(c);
        }
        assert!(palette.matches().is_empty());
        assert!(palette.selected_item().is_none());
    }

    #[test]
    fn selection_moves_and_clamps() {
        let mut palette = sample();
        palette.select_prev(); // already at top, stays
        assert_eq!(palette.selected(), 0);
        palette.select_next();
        assert_eq!(palette.selected(), 1);
        for _ in 0..10 {
            palette.select_next();
        }
        assert_eq!(palette.selected(), palette.matches().len() - 1);
    }

    #[test]
    fn recently_used_commands_sort_first_on_empty_query() {
        let mut palette = sample();
        // Baseline: original order (open-palette first).
        assert_eq!(palette.matches()[0].index, 0);
        // Using a later command floats it to the top for the empty query.
        palette.record_use("focus-git");
        assert_eq!(palette.selected_item().unwrap().id, "focus-git");
        // Most recent wins over an earlier recent.
        palette.record_use("quit");
        assert_eq!(palette.selected_item().unwrap().id, "quit");
    }

    #[test]
    fn recency_does_not_override_a_strong_match() {
        let mut palette = sample();
        palette.record_use("quit"); // make Quit recent
        palette.push('o');
        palette.push('p'); // strong prefix match on "Open Palette"
        assert_eq!(palette.selected_item().unwrap().id, "open-palette");
    }

    #[test]
    fn builders_set_description_and_shortcut() {
        let item = PaletteItem::new("focus-git", "Focus Git")
            .with_description("Open the Git panel")
            .with_shortcut("^G g");
        assert_eq!(item.description, "Open the Git panel");
        assert_eq!(item.shortcut, "^G g");
    }

    #[test]
    fn backspace_and_reset_restore_matches() {
        let mut palette = sample();
        palette.push('z');
        assert!(palette.matches().is_empty());
        palette.backspace();
        assert_eq!(palette.matches().len(), 4);
        palette.push('q');
        palette.reset();
        assert_eq!(palette.query(), "");
        assert_eq!(palette.matches().len(), 4);
    }
}
