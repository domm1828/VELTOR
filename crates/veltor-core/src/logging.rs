//! File logging with rotation and secret redaction (plan §4.12, §9).
//!
//! Every line written to the log is passed through [`veltor_security::redact`]
//! first, so a secret that slips into a log message is masked on disk no matter
//! which module emitted it.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use tracing_appender::non_blocking::{NonBlocking, WorkerGuard};
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::EnvFilter;

use crate::error::{CoreError, Result};

/// Initialise tracing to a daily-rotated log file under `dir`, redacting
/// secrets from every line. Returns a [`WorkerGuard`] that must be kept alive
/// for the duration of the program, otherwise buffered logs are not flushed.
///
/// The log level is read from the `VELTOR_LOG` environment variable (e.g.
/// `VELTOR_LOG=debug`), defaulting to `info`. Installs the process-global
/// subscriber, so call it once at startup.
pub fn init_file_logging(dir: impl AsRef<Path>) -> Result<WorkerGuard> {
    let appender = tracing_appender::rolling::daily(dir.as_ref(), "veltor.log");
    let (non_blocking, guard) = tracing_appender::non_blocking(appender);

    let filter = EnvFilter::try_from_env("VELTOR_LOG").unwrap_or_else(|_| EnvFilter::new("info"));

    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .with_writer(RedactingMakeWriter {
            inner: non_blocking,
        })
        .try_init()
        .map_err(|err| CoreError::Logging(err.to_string()))?;

    Ok(guard)
}

/// The default directory for VELTOR's log files (under the OS data-local dir).
pub fn default_log_dir() -> Result<PathBuf> {
    let dirs =
        directories::ProjectDirs::from("dev", "VELTOR", "veltor").ok_or(CoreError::NoStateDir)?;
    Ok(dirs.data_local_dir().join("logs"))
}

/// A [`MakeWriter`] that wraps each writer in a [`RedactWriter`].
#[derive(Clone)]
struct RedactingMakeWriter {
    inner: NonBlocking,
}

impl<'a> MakeWriter<'a> for RedactingMakeWriter {
    type Writer = RedactWriter;

    fn make_writer(&'a self) -> Self::Writer {
        RedactWriter {
            inner: self.inner.clone(),
            buf: Vec::new(),
        }
    }
}

/// Buffers bytes until a full line is available, then redacts and forwards it.
struct RedactWriter {
    inner: NonBlocking,
    buf: Vec<u8>,
}

impl RedactWriter {
    fn emit(&mut self, line: &[u8]) -> io::Result<()> {
        let text = String::from_utf8_lossy(line);
        let redacted = veltor_security::redact(&text);
        self.inner.write_all(redacted.as_bytes())
    }
}

impl Write for RedactWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(data);
        while let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=pos).collect();
            self.emit(&line)?;
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl Drop for RedactWriter {
    fn drop(&mut self) {
        if !self.buf.is_empty() {
            let leftover = std::mem::take(&mut self.buf);
            let _ = self.emit(&leftover);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_file_redacts_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let appender = tracing_appender::rolling::never(dir.path(), "test.log");
        let (non_blocking, guard) = tracing_appender::non_blocking(appender);

        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_max_level(tracing::Level::TRACE)
            .with_writer(RedactingMakeWriter {
                inner: non_blocking,
            })
            .finish();

        tracing::subscriber::with_default(subscriber, || {
            tracing::info!("connecting with password=hunter2 to host");
        });

        // Dropping the guard flushes the background writer.
        drop(guard);

        let contents = std::fs::read_to_string(dir.path().join("test.log")).unwrap();
        assert!(
            !contents.contains("hunter2"),
            "secret leaked into log: {contents}"
        );
        assert!(
            contents.contains("***REDACTED***"),
            "expected a redaction marker: {contents}"
        );
    }
}
