//! Name and content search over the workspace (plan §4.4, §11).
//!
//! Two searches, both honoring the same ignore rules as the tree:
//! - [`name_search`]: fuzzy match on file names (in-house subsequence scorer,
//!   no `nucleo` dependency — same reasoning as the command palette).
//! - [`content_search`]: substring match on text file contents, skipping binary
//!   files and capping per-file and total hits.
//!
//! Both have a **streaming, cancellable** wrapper ([`spawn_name_search`] /
//! [`spawn_content_search`]) that runs the walk on a background thread and sends
//! hits over a channel, so a search across a large repository never blocks the
//! UI thread and can be abandoned the moment the query changes.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

use ignore::WalkBuilder;

use crate::safety::Workspace;
use crate::tree::TreeConfig;

/// Upper bound on a single text file scanned by content search; larger files are
/// skipped (they are almost always generated or binary).
pub const DEFAULT_MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// A file-name match, scored by [`fuzzy`]. Higher score is a better match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameHit {
    pub path: PathBuf,
    pub name: String,
    pub score: i64,
}

/// A content match: one line in one file that contains the query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentHit {
    pub path: PathBuf,
    /// 1-based line number.
    pub line: usize,
    /// The matching line, trimmed of trailing newline, capped in length.
    pub text: String,
}

/// Options for content search.
#[derive(Debug, Clone)]
pub struct ContentOptions {
    pub case_sensitive: bool,
    pub max_file_bytes: u64,
    /// Stop after this many total hits.
    pub max_hits: usize,
    /// Stop after this many hits in a single file.
    pub max_hits_per_file: usize,
}

impl Default for ContentOptions {
    fn default() -> Self {
        ContentOptions {
            case_sensitive: false,
            max_file_bytes: DEFAULT_MAX_FILE_BYTES,
            max_hits: 1000,
            max_hits_per_file: 50,
        }
    }
}

fn walker(ws: &Workspace, cfg: &TreeConfig) -> WalkBuilder {
    let excludes = cfg.clone();
    let mut builder = WalkBuilder::new(ws.root());
    builder
        .hidden(!cfg.show_hidden)
        .git_ignore(cfg.respect_gitignore)
        .git_global(cfg.respect_gitignore)
        .git_exclude(cfg.respect_gitignore)
        .parents(cfg.respect_gitignore)
        .require_git(false)
        .follow_links(false)
        .filter_entry(move |e| {
            e.depth() == 0 || !excludes.is_excluded_name(&e.file_name().to_string_lossy())
        });
    builder
}

/// Fuzzy-match every file name under the workspace against `query`, returning
/// the hits sorted best-first and capped at `limit`. An empty query matches
/// nothing (the caller should show the tree instead).
pub fn name_search(ws: &Workspace, cfg: &TreeConfig, query: &str, limit: usize) -> Vec<NameHit> {
    let cancel = Arc::new(AtomicBool::new(false));
    let mut hits = collect_name_hits(ws, cfg, query, &cancel);
    hits.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.name.cmp(&b.name)));
    hits.truncate(limit);
    hits
}

fn collect_name_hits(
    ws: &Workspace,
    cfg: &TreeConfig,
    query: &str,
    cancel: &Arc<AtomicBool>,
) -> Vec<NameHit> {
    let mut hits = Vec::new();
    if query.is_empty() {
        return hits;
    }
    for result in walker(ws, cfg).build() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Ok(dent) = result else { continue };
        if dent.depth() == 0 {
            continue;
        }
        let name = dent.file_name().to_string_lossy();
        if let Some(score) = fuzzy(query, &name) {
            hits.push(NameHit {
                path: dent.path().to_path_buf(),
                name: name.into_owned(),
                score,
            });
        }
    }
    hits
}

/// Search file *contents* for `query`, returning matching lines. Binary files
/// and files larger than `opts.max_file_bytes` are skipped.
pub fn content_search(
    ws: &Workspace,
    cfg: &TreeConfig,
    query: &str,
    opts: &ContentOptions,
) -> Vec<ContentHit> {
    let cancel = Arc::new(AtomicBool::new(false));
    collect_content_hits(ws, cfg, query, opts, &cancel)
}

fn collect_content_hits(
    ws: &Workspace,
    cfg: &TreeConfig,
    query: &str,
    opts: &ContentOptions,
    cancel: &Arc<AtomicBool>,
) -> Vec<ContentHit> {
    let mut hits = Vec::new();
    if query.is_empty() {
        return hits;
    }
    let needle = if opts.case_sensitive {
        query.to_string()
    } else {
        query.to_lowercase()
    };

    for result in walker(ws, cfg).build() {
        if cancel.load(Ordering::Relaxed) || hits.len() >= opts.max_hits {
            break;
        }
        let Ok(dent) = result else { continue };
        if dent.file_type().is_none_or(|t| !t.is_file()) {
            continue;
        }
        let path = dent.path();
        match std::fs::metadata(path) {
            Ok(m) if m.len() > opts.max_file_bytes => continue,
            Ok(_) => {}
            Err(_) => continue,
        }
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        if is_binary(&bytes) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        let mut per_file = 0;
        for (i, raw) in text.lines().enumerate() {
            if hits.len() >= opts.max_hits || per_file >= opts.max_hits_per_file {
                break;
            }
            let hay = if opts.case_sensitive {
                raw.to_string()
            } else {
                raw.to_lowercase()
            };
            if hay.contains(&needle) {
                hits.push(ContentHit {
                    path: path.to_path_buf(),
                    line: i + 1,
                    text: cap_len(raw, 300),
                });
                per_file += 1;
            }
        }
    }
    hits
}

/// A running search on a background thread. Pull results from [`Self::results`];
/// drop the handle or call [`Self::cancel`] to stop the walk early.
pub struct SearchHandle<T> {
    rx: Receiver<T>,
    cancel: Arc<AtomicBool>,
}

impl<T> SearchHandle<T> {
    /// The receiving end of the result stream.
    pub fn results(&self) -> &Receiver<T> {
        &self.rx
    }

    /// Request the background walk to stop as soon as it checks the flag.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Collect everything the search produced (blocks until it finishes). Mainly
    /// for tests and simple callers.
    pub fn collect(&self) -> Vec<T> {
        self.rx.iter().collect()
    }
}

impl<T> Drop for SearchHandle<T> {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Run [`name_search`] on a background thread, streaming hits as they are found.
pub fn spawn_name_search(ws: &Workspace, cfg: &TreeConfig, query: &str) -> SearchHandle<NameHit> {
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let (ws, cfg, query, flag) = (ws.clone(), cfg.clone(), query.to_string(), cancel.clone());
    std::thread::spawn(move || {
        for hit in collect_name_hits(&ws, &cfg, &query, &flag) {
            if tx.send(hit).is_err() {
                break;
            }
        }
    });
    SearchHandle { rx, cancel }
}

/// Run [`content_search`] on a background thread, streaming hits as they are found.
pub fn spawn_content_search(
    ws: &Workspace,
    cfg: &TreeConfig,
    query: &str,
    opts: ContentOptions,
) -> SearchHandle<ContentHit> {
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let (ws, cfg, query, flag) = (ws.clone(), cfg.clone(), query.to_string(), cancel.clone());
    std::thread::spawn(move || {
        for hit in collect_content_hits(&ws, &cfg, &query, &opts, &flag) {
            if tx.send(hit).is_err() {
                break;
            }
        }
    });
    SearchHandle { rx, cancel }
}

/// A file is treated as binary if its first chunk contains a NUL byte.
fn is_binary(bytes: &[u8]) -> bool {
    let window = &bytes[..bytes.len().min(8192)];
    window.contains(&0)
}

fn cap_len(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max).collect()
    }
}

/// Case-insensitive fuzzy subsequence scorer. Returns `None` when `query` is not
/// a subsequence of `candidate`; otherwise a score that rewards matches at the
/// start, after a separator (word boundary), and in consecutive runs.
fn fuzzy(query: &str, candidate: &str) -> Option<i64> {
    if query.is_empty() {
        return None;
    }
    let q: Vec<char> = query.to_lowercase().chars().collect();
    let c: Vec<char> = candidate.to_lowercase().chars().collect();

    let mut qi = 0;
    let mut score: i64 = 0;
    let mut prev_match: Option<usize> = None;

    for (ci, &ch) in c.iter().enumerate() {
        if qi >= q.len() {
            break;
        }
        if ch == q[qi] {
            score += 1;
            if ci == 0 {
                score += 15; // match at the very start
            } else if is_boundary(c[ci - 1]) {
                score += 10; // match right after a separator
            }
            if ci > 0 && prev_match == Some(ci - 1) {
                score += 15; // consecutive run
            }
            prev_match = Some(ci);
            qi += 1;
        }
    }

    if qi == q.len() {
        // Prefer shorter candidates when scores are otherwise close.
        Some(score - (c.len() as i64) / 8)
    } else {
        None
    }
}

fn is_boundary(c: char) -> bool {
    c == '/' || c == '\\' || c == '_' || c == '-' || c == '.' || c == ' '
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;
    use tempfile::tempdir;

    fn write(path: &Path, body: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, body).unwrap();
    }

    fn sample_repo() -> tempfile::TempDir {
        let dir = tempdir().unwrap();
        let root = dir.path();
        write(&root.join("src/main.rs"), b"fn main() {\n    greet();\n}\n");
        write(
            &root.join("src/greeter.rs"),
            b"pub fn greet() { println!(\"hi\"); }\n",
        );
        write(&root.join("README.md"), b"# Project\nhello world\n");
        write(&root.join("node_modules/dep/index.js"), b"hello from dep\n");
        write(&root.join("assets/logo.png"), &[0u8, 1, 2, 3, 0, 9]);
        fs::write(root.join(".gitignore"), b"node_modules/\n").unwrap();
        dir
    }

    #[test]
    fn name_search_is_fuzzy_and_skips_ignored_dirs() {
        let dir = sample_repo();
        let ws = Workspace::new(dir.path()).unwrap();
        let hits = name_search(&ws, &TreeConfig::default(), "greet", 10);
        assert!(hits.iter().any(|h| h.name == "greeter.rs"));
        // The ignored node_modules tree never shows up.
        assert!(hits
            .iter()
            .all(|h| !h.path.to_string_lossy().contains("node_modules")));
    }

    #[test]
    fn content_search_finds_lines_and_skips_binary() {
        let dir = sample_repo();
        let ws = Workspace::new(dir.path()).unwrap();
        let hits = content_search(
            &ws,
            &TreeConfig::default(),
            "hello",
            &ContentOptions::default(),
        );
        // "hello world" in README matches; the PNG and node_modules do not.
        assert!(hits
            .iter()
            .any(|h| h.path.ends_with("README.md") && h.line == 2));
        assert!(hits
            .iter()
            .all(|h| !h.path.to_string_lossy().contains("logo.png")));
        assert!(hits
            .iter()
            .all(|h| !h.path.to_string_lossy().contains("node_modules")));
    }

    #[test]
    fn streaming_handle_returns_the_same_hits() {
        let dir = sample_repo();
        let ws = Workspace::new(dir.path()).unwrap();
        let handle = spawn_name_search(&ws, &TreeConfig::default(), "rs");
        let streamed = handle.collect();
        assert!(streamed.iter().any(|h| h.name == "main.rs"));
    }

    #[test]
    fn cancel_stops_a_search_handle() {
        let dir = sample_repo();
        let ws = Workspace::new(dir.path()).unwrap();
        let handle = spawn_content_search(
            &ws,
            &TreeConfig::default(),
            "hello",
            ContentOptions::default(),
        );
        handle.cancel();
        // Draining never hangs; cancellation is best-effort, so we only assert
        // the stream terminates cleanly.
        let _ = handle.collect();
    }

    #[test]
    fn empty_query_matches_nothing() {
        let dir = sample_repo();
        let ws = Workspace::new(dir.path()).unwrap();
        assert!(name_search(&ws, &TreeConfig::default(), "", 10).is_empty());
        assert!(
            content_search(&ws, &TreeConfig::default(), "", &ContentOptions::default()).is_empty()
        );
    }

    #[test]
    fn fuzzy_prefers_boundary_and_consecutive_matches() {
        let boundary = fuzzy("gr", "greeter.rs").unwrap();
        let scattered = fuzzy("gr", "gxrxxxx").unwrap();
        assert!(boundary > scattered);
        assert!(fuzzy("zzz", "greeter.rs").is_none());
    }
}
