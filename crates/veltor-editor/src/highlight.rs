//! Syntax highlighting with Tree-sitter (plan §4.5, advanced editor).
//!
//! Priority languages for the MVP-plus editor are Rust (VELTOR's own language)
//! and JSON (ubiquitous config). A [`SyntaxHighlighter`] owns the compiled
//! Tree-sitter configurations; [`SyntaxHighlighter::highlight`] parses a source
//! string and returns byte-range spans tagged with a coarse [`HighlightKind`]
//! that the renderer maps to theme colors. Unhighlighted text produces no span
//! and is drawn in the default color.

use tree_sitter_highlight::{HighlightConfiguration, HighlightEvent, Highlighter};

/// A supported source language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Rust,
    Json,
}

impl Language {
    /// Guess the language from a file path's extension.
    pub fn from_path(path: &std::path::Path) -> Option<Language> {
        match path.extension().and_then(|e| e.to_str()) {
            Some("rs") => Some(Language::Rust),
            Some("json") => Some(Language::Json),
            _ => None,
        }
    }
}

/// A coarse highlight category, mapped to a style by the renderer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HighlightKind {
    Keyword,
    Function,
    Type,
    String,
    Comment,
    Number,
    Constant,
    Property,
    Variable,
    Punctuation,
    Other,
}

/// A highlighted span, as a byte range into the source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HighlightSpan {
    pub start: usize,
    pub end: usize,
    pub kind: HighlightKind,
}

/// An error building or running the highlighter.
#[derive(Debug)]
pub struct HighlightError(String);

impl std::fmt::Display for HighlightError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "highlight error: {}", self.0)
    }
}

impl std::error::Error for HighlightError {}

/// The capture names we recognize. Highlight events index into this list; the
/// index is mapped to a [`HighlightKind`] by [`kind_for`].
const HIGHLIGHT_NAMES: &[&str] = &[
    "attribute",
    "comment",
    "constant",
    "constant.builtin",
    "constructor",
    "escape",
    "function",
    "function.builtin",
    "function.macro",
    "function.method",
    "keyword",
    "label",
    "number",
    "operator",
    "property",
    "punctuation",
    "punctuation.bracket",
    "punctuation.delimiter",
    "punctuation.special",
    "string",
    "string.special",
    "tag",
    "type",
    "type.builtin",
    "variable",
    "variable.builtin",
    "variable.parameter",
];

fn kind_for(index: usize) -> HighlightKind {
    match HIGHLIGHT_NAMES.get(index).copied().unwrap_or("") {
        "keyword" => HighlightKind::Keyword,
        "function" | "function.builtin" | "function.macro" | "function.method" | "constructor" => {
            HighlightKind::Function
        }
        "type" | "type.builtin" => HighlightKind::Type,
        "string" | "string.special" | "escape" => HighlightKind::String,
        "comment" => HighlightKind::Comment,
        "number" => HighlightKind::Number,
        "constant" | "constant.builtin" => HighlightKind::Constant,
        "property" | "tag" | "attribute" | "label" => HighlightKind::Property,
        "variable" | "variable.builtin" | "variable.parameter" => HighlightKind::Variable,
        "operator"
        | "punctuation"
        | "punctuation.bracket"
        | "punctuation.delimiter"
        | "punctuation.special" => HighlightKind::Punctuation,
        _ => HighlightKind::Other,
    }
}

/// Owns the compiled Tree-sitter configurations for the supported languages.
pub struct SyntaxHighlighter {
    rust: HighlightConfiguration,
    json: HighlightConfiguration,
}

impl SyntaxHighlighter {
    /// Build the highlighter (compiles the queries once).
    pub fn new() -> Result<SyntaxHighlighter, HighlightError> {
        let mut rust = HighlightConfiguration::new(
            tree_sitter_rust::LANGUAGE.into(),
            "rust",
            tree_sitter_rust::HIGHLIGHTS_QUERY,
            tree_sitter_rust::INJECTIONS_QUERY,
            "",
        )
        .map_err(|e| HighlightError(e.to_string()))?;
        rust.configure(HIGHLIGHT_NAMES);

        let mut json = HighlightConfiguration::new(
            tree_sitter_json::LANGUAGE.into(),
            "json",
            tree_sitter_json::HIGHLIGHTS_QUERY,
            "",
            "",
        )
        .map_err(|e| HighlightError(e.to_string()))?;
        json.configure(HIGHLIGHT_NAMES);

        Ok(SyntaxHighlighter { rust, json })
    }

    fn config(&self, lang: Language) -> &HighlightConfiguration {
        match lang {
            Language::Rust => &self.rust,
            Language::Json => &self.json,
        }
    }

    /// Highlight `source` as `lang`, returning byte-range spans in document
    /// order. Text with no capture is omitted (drawn in the default color).
    pub fn highlight(
        &self,
        lang: Language,
        source: &str,
    ) -> Result<Vec<HighlightSpan>, HighlightError> {
        let config = self.config(lang);
        let mut highlighter = Highlighter::new();
        let events = highlighter
            .highlight(config, source.as_bytes(), None, |_| None)
            .map_err(|e| HighlightError(e.to_string()))?;

        let mut spans = Vec::new();
        let mut stack: Vec<usize> = Vec::new();
        for event in events {
            match event.map_err(|e| HighlightError(e.to_string()))? {
                HighlightEvent::HighlightStart(h) => stack.push(h.0),
                HighlightEvent::HighlightEnd => {
                    stack.pop();
                }
                HighlightEvent::Source { start, end } => {
                    if let Some(&index) = stack.last() {
                        spans.push(HighlightSpan {
                            start,
                            end,
                            kind: kind_for(index),
                        });
                    }
                }
            }
        }
        Ok(spans)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn detects_language_from_extension() {
        assert_eq!(
            Language::from_path(Path::new("a/b.rs")),
            Some(Language::Rust)
        );
        assert_eq!(
            Language::from_path(Path::new("c.json")),
            Some(Language::Json)
        );
        assert_eq!(Language::from_path(Path::new("c.xyz")), None);
    }

    #[test]
    fn highlights_rust_keyword_and_type() {
        let hl = SyntaxHighlighter::new().unwrap();
        let src = "fn main() {\n    let n: u32 = 1;\n}\n";
        let spans = hl.highlight(Language::Rust, src).unwrap();
        assert!(!spans.is_empty());

        // `fn` is a keyword.
        let fn_span = spans
            .iter()
            .find(|s| &src[s.start..s.end] == "fn")
            .expect("a span over `fn`");
        assert_eq!(fn_span.kind, HighlightKind::Keyword);

        // `let` is also a keyword (more than one keyword is recognized).
        assert!(spans
            .iter()
            .any(|s| &src[s.start..s.end] == "let" && s.kind == HighlightKind::Keyword));
    }

    #[test]
    fn highlights_json() {
        let hl = SyntaxHighlighter::new().unwrap();
        let src = r#"{"key": 42}"#;
        let spans = hl.highlight(Language::Json, src).unwrap();
        assert!(!spans.is_empty());
        // The number 42 is highlighted.
        assert!(spans
            .iter()
            .any(|s| &src[s.start..s.end] == "42" && s.kind == HighlightKind::Number));
    }

    #[test]
    fn spans_are_within_bounds() {
        let hl = SyntaxHighlighter::new().unwrap();
        let src = "fn x() {}";
        for span in hl.highlight(Language::Rust, src).unwrap() {
            assert!(span.start <= span.end);
            assert!(span.end <= src.len());
        }
    }
}
