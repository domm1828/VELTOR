//! Proposed-diff review with per-file and per-hunk approval (plan §4.8, §9).
//!
//! An agent proposes changes as a unified diff. VELTOR parses it into files and
//! hunks so the user can approve or reject each file — or each hunk — and then
//! reassembles a patch from only what was approved. Pure and unit-tested; the
//! caller applies the resulting patch (e.g. via the external `git apply`) after
//! taking a checkpoint (see [`crate::checkpoint`]).

/// One hunk of a file diff: its `@@` header and body lines, and whether it is
/// approved for applying.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    pub header: String,
    pub lines: Vec<String>,
    pub approved: bool,
}

impl Hunk {
    /// Count of added (`+`) lines in the hunk body.
    pub fn added(&self) -> usize {
        self.lines.iter().filter(|l| l.starts_with('+')).count()
    }

    /// Count of removed (`-`) lines in the hunk body.
    pub fn removed(&self) -> usize {
        self.lines.iter().filter(|l| l.starts_with('-')).count()
    }
}

/// A single file's diff: its header lines (`---`/`+++` and any preceding
/// `diff`/`index` lines) and its hunks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDiff {
    /// The old path (`a/…`), without the `a/` prefix when present.
    pub old_path: String,
    /// The new path (`b/…`), without the `b/` prefix when present.
    pub new_path: String,
    /// Raw header lines emitted before the first hunk, preserved verbatim.
    pub header_lines: Vec<String>,
    pub hunks: Vec<Hunk>,
}

impl FileDiff {
    pub fn approved_hunks(&self) -> usize {
        self.hunks.iter().filter(|h| h.approved).count()
    }
}

/// A reviewable set of proposed file diffs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffReview {
    pub files: Vec<FileDiff>,
}

impl DiffReview {
    /// Parse a unified diff into a review. Everything starts **unapproved**, so
    /// nothing is applied until the user says so.
    pub fn parse(diff: &str) -> DiffReview {
        let mut files: Vec<FileDiff> = Vec::new();
        let mut pending_header: Vec<String> = Vec::new();

        for line in diff.lines() {
            if line.starts_with("diff ") {
                // Start of a new file section; stash the header line.
                pending_header = vec![line.to_owned()];
            } else if let Some(old) = line.strip_prefix("--- ") {
                // Begin a file; `+++` is expected on the next iteration.
                pending_header.push(line.to_owned());
                files.push(FileDiff {
                    old_path: strip_ab(old),
                    new_path: String::new(),
                    header_lines: std::mem::take(&mut pending_header),
                    hunks: Vec::new(),
                });
            } else if let Some(new) = line.strip_prefix("+++ ") {
                if let Some(f) = files.last_mut() {
                    f.new_path = strip_ab(new);
                    f.header_lines.push(line.to_owned());
                }
            } else if line.starts_with("@@") {
                if let Some(f) = files.last_mut() {
                    f.hunks.push(Hunk {
                        header: line.to_owned(),
                        lines: Vec::new(),
                        approved: false,
                    });
                }
            } else if let Some(f) = files.last_mut() {
                if let Some(h) = f.hunks.last_mut() {
                    h.lines.push(line.to_owned());
                } else {
                    // A header line between `diff` and `---` (e.g. `index`).
                    f.header_lines.push(line.to_owned());
                }
            } else {
                pending_header.push(line.to_owned());
            }
        }
        DiffReview { files }
    }

    pub fn approve_all(&mut self) {
        self.set_all(true);
    }

    pub fn reject_all(&mut self) {
        self.set_all(false);
    }

    fn set_all(&mut self, approved: bool) {
        for f in &mut self.files {
            for h in &mut f.hunks {
                h.approved = approved;
            }
        }
    }

    /// Approve or reject every hunk of one file. Returns whether the index was
    /// valid.
    pub fn set_file_approved(&mut self, file_idx: usize, approved: bool) -> bool {
        match self.files.get_mut(file_idx) {
            Some(f) => {
                for h in &mut f.hunks {
                    h.approved = approved;
                }
                true
            }
            None => false,
        }
    }

    /// Approve or reject a single hunk. Returns whether the indices were valid.
    pub fn set_hunk_approved(&mut self, file_idx: usize, hunk_idx: usize, approved: bool) -> bool {
        match self
            .files
            .get_mut(file_idx)
            .and_then(|f| f.hunks.get_mut(hunk_idx))
        {
            Some(h) => {
                h.approved = approved;
                true
            }
            None => false,
        }
    }

    /// Total number of approved hunks across all files.
    pub fn approved_count(&self) -> usize {
        self.files.iter().map(|f| f.approved_hunks()).sum()
    }

    /// Reassemble a unified diff from only the approved hunks. Files with no
    /// approved hunk are omitted entirely. The empty string means nothing was
    /// approved (there is nothing to apply).
    pub fn approved_patch(&self) -> String {
        let mut out = String::new();
        for f in &self.files {
            if f.approved_hunks() == 0 {
                continue;
            }
            for line in &f.header_lines {
                out.push_str(line);
                out.push('\n');
            }
            for h in f.hunks.iter().filter(|h| h.approved) {
                out.push_str(&h.header);
                out.push('\n');
                for line in &h.lines {
                    out.push_str(line);
                    out.push('\n');
                }
            }
        }
        out
    }
}

/// Strip a leading `a/` or `b/` (and a trailing tab-annotation) from a diff path.
fn strip_ab(path: &str) -> String {
    let path = path.split('\t').next().unwrap_or(path).trim();
    path.strip_prefix("a/")
        .or_else(|| path.strip_prefix("b/"))
        .unwrap_or(path)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO_FILE: &str = "\
diff --git a/src/a.rs b/src/a.rs
--- a/src/a.rs
+++ b/src/a.rs
@@ -1,3 +1,3 @@
 fn a() {
-    old();
+    new();
 }
diff --git a/src/b.rs b/src/b.rs
--- a/src/b.rs
+++ b/src/b.rs
@@ -10,2 +10,3 @@
 keep();
+added();
@@ -20,1 +21,1 @@
-gone();
+stays();
";

    #[test]
    fn parses_files_and_hunks() {
        let review = DiffReview::parse(TWO_FILE);
        assert_eq!(review.files.len(), 2);
        assert_eq!(review.files[0].new_path, "src/a.rs");
        assert_eq!(review.files[0].hunks.len(), 1);
        assert_eq!(review.files[1].hunks.len(), 2);
        assert_eq!(review.files[0].hunks[0].added(), 1);
        assert_eq!(review.files[0].hunks[0].removed(), 1);
    }

    #[test]
    fn everything_starts_unapproved() {
        let review = DiffReview::parse(TWO_FILE);
        assert_eq!(review.approved_count(), 0);
        assert_eq!(review.approved_patch(), "");
    }

    #[test]
    fn approve_single_hunk_emits_only_that_hunk() {
        let mut review = DiffReview::parse(TWO_FILE);
        // Approve only the second hunk of the second file.
        assert!(review.set_hunk_approved(1, 1, true));
        assert_eq!(review.approved_count(), 1);
        let patch = review.approved_patch();
        assert!(patch.contains("+++ b/src/b.rs"));
        assert!(patch.contains("-gone();"));
        assert!(patch.contains("+stays();"));
        // The unapproved first hunk's content is excluded.
        assert!(!patch.contains("added();"));
        // The untouched first file is omitted.
        assert!(!patch.contains("src/a.rs"));
    }

    #[test]
    fn approve_by_file() {
        let mut review = DiffReview::parse(TWO_FILE);
        assert!(review.set_file_approved(1, true));
        assert_eq!(review.approved_count(), 2);
        assert!(!review.set_file_approved(9, true)); // bad index
    }

    #[test]
    fn approve_all_then_reject_all() {
        let mut review = DiffReview::parse(TWO_FILE);
        review.approve_all();
        assert_eq!(review.approved_count(), 3);
        assert!(review.approved_patch().contains("src/a.rs"));
        review.reject_all();
        assert_eq!(review.approved_count(), 0);
    }
}
