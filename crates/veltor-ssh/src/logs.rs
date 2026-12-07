//! Remote log viewing with filters (plan §4.13).
//!
//! VELTOR reads logs from the server with a **read-only** command (`tail` or
//! `journalctl`) over the existing SSH session — nothing is installed and
//! nothing is left running — and filters the lines locally. The command
//! building and the filter are pure and unit-tested (mirroring the remote
//! monitor); streaming the lines over a [`crate::Session`] is the live part.

/// Where to read logs from on the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogSource {
    /// A log file, read with `tail`.
    File(String),
    /// A systemd unit, read with `journalctl`.
    Journal(String),
}

/// Build the **read-only** command that reads `source`: the last `lines` lines,
/// optionally following (`-F`/`-f`) for a live tail. Installs nothing.
pub fn log_command(source: &LogSource, lines: usize, follow: bool) -> String {
    match source {
        LogSource::File(path) => {
            // `tail -F` follows across rotation; quote the path defensively.
            let follow_flag = if follow { "-F" } else { "" };
            format!("tail -n {lines} {follow_flag} '{path}'")
                .trim_end()
                .to_owned()
        }
        LogSource::Journal(unit) => {
            let follow_flag = if follow { "-f" } else { "" };
            format!("journalctl -u '{unit}' -n {lines} --no-pager {follow_flag}")
                .trim_end()
                .to_owned()
        }
    }
}

/// A coarse severity parsed from a log line, for level filtering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

impl LogLevel {
    /// Guess a line's level from common markers, defaulting to `Info`.
    pub fn of_line(line: &str) -> LogLevel {
        let upper = line.to_ascii_uppercase();
        if upper.contains("ERROR") || upper.contains("ERR ") || upper.contains("FATAL") {
            LogLevel::Error
        } else if upper.contains("WARN") {
            LogLevel::Warn
        } else if upper.contains("DEBUG") || upper.contains("TRACE") {
            LogLevel::Debug
        } else {
            LogLevel::Info
        }
    }
}

/// A filter over log lines: a minimum level and/or a substring match.
#[derive(Debug, Clone, Default)]
pub struct LogFilter {
    /// Keep only lines at or above this level, when set.
    pub min_level: Option<LogLevel>,
    /// Keep only lines containing this text (case-insensitive), when set.
    pub contains: Option<String>,
}

impl LogFilter {
    pub fn new() -> LogFilter {
        LogFilter::default()
    }

    pub fn min_level(mut self, level: LogLevel) -> LogFilter {
        self.min_level = Some(level);
        self
    }

    pub fn containing(mut self, text: impl Into<String>) -> LogFilter {
        self.contains = Some(text.into());
        self
    }

    /// Whether `line` passes the filter.
    pub fn matches(&self, line: &str) -> bool {
        if let Some(min) = self.min_level {
            if LogLevel::of_line(line) < min {
                return false;
            }
        }
        if let Some(needle) = &self.contains {
            if !line
                .to_ascii_lowercase()
                .contains(&needle.to_ascii_lowercase())
            {
                return false;
            }
        }
        true
    }
}

/// Apply `filter` to `lines`, returning those that pass, in order.
pub fn filter_lines<'a>(lines: &'a [&'a str], filter: &LogFilter) -> Vec<&'a str> {
    lines
        .iter()
        .copied()
        .filter(|l| filter.matches(l))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_command_is_read_only() {
        let cmd = log_command(&LogSource::File("/var/log/app.log".into()), 100, true);
        assert!(cmd.starts_with("tail -n 100"));
        assert!(cmd.contains("-F"));
        assert!(cmd.contains("'/var/log/app.log'"));
        for forbidden in ["rm ", ">", "install", "truncate"] {
            assert!(!cmd.contains(forbidden), "not read-only: {cmd}");
        }
    }

    #[test]
    fn journal_command_without_follow() {
        let cmd = log_command(&LogSource::Journal("nginx".into()), 50, false);
        assert_eq!(cmd, "journalctl -u 'nginx' -n 50 --no-pager");
    }

    #[test]
    fn level_detection() {
        assert_eq!(LogLevel::of_line("2024 ERROR boom"), LogLevel::Error);
        assert_eq!(LogLevel::of_line("warn: disk low"), LogLevel::Warn);
        assert_eq!(LogLevel::of_line("just a line"), LogLevel::Info);
        assert_eq!(LogLevel::of_line("DEBUG trace here"), LogLevel::Debug);
    }

    #[test]
    fn filter_by_min_level_keeps_at_or_above() {
        let lines = ["DEBUG a", "INFO b", "WARN c", "ERROR d"];
        let filter = LogFilter::new().min_level(LogLevel::Warn);
        let kept = filter_lines(&lines, &filter);
        assert_eq!(kept, vec!["WARN c", "ERROR d"]);
    }

    #[test]
    fn filter_by_substring_is_case_insensitive() {
        let lines = ["connection from Alice", "unrelated", "ALICE logged out"];
        let filter = LogFilter::new().containing("alice");
        let kept = filter_lines(&lines, &filter);
        assert_eq!(kept.len(), 2);
    }

    #[test]
    fn combined_filter_requires_both() {
        let lines = ["INFO alice", "ERROR bob", "ERROR alice"];
        let filter = LogFilter::new()
            .min_level(LogLevel::Error)
            .containing("alice");
        let kept = filter_lines(&lines, &filter);
        assert_eq!(kept, vec!["ERROR alice"]);
    }

    #[test]
    fn empty_filter_keeps_everything() {
        let lines = ["a", "b", "c"];
        assert_eq!(filter_lines(&lines, &LogFilter::new()).len(), 3);
    }
}
