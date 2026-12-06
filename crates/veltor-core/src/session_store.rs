//! Persisting and restoring the last session (plan §4.1).
//!
//! The core depends on the [`SessionStore`] trait, not on a concrete database.
//! Phase 1 ships [`JsonFileSessionStore`]; a later phase can provide a
//! SQLite-backed store in `veltor-storage` behind the same trait (issue #7).

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::error::{CoreError, Result};
use crate::state::AppState;

/// Where the core reads and writes the state it restores on restart.
pub trait SessionStore {
    /// Load the persisted state, or `None` if nothing has been saved yet.
    fn load(&self) -> Result<Option<AppState>>;
    /// Persist the current state.
    fn save(&self, state: &AppState) -> Result<()>;
}

/// A [`SessionStore`] backed by a single pretty-printed JSON file.
pub struct JsonFileSessionStore {
    path: PathBuf,
}

impl JsonFileSessionStore {
    /// Use an explicit file path (used by tests and custom locations).
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Use the default per-user state file under the OS data directory.
    pub fn at_default_location() -> Result<Self> {
        Ok(Self::new(Self::default_path()?))
    }

    /// The default per-user state file path (e.g. `%APPDATA%/VELTOR/veltor` on
    /// Windows, `~/.local/share/veltor` on Linux).
    pub fn default_path() -> Result<PathBuf> {
        let dirs = directories::ProjectDirs::from("dev", "VELTOR", "veltor")
            .ok_or(CoreError::NoStateDir)?;
        Ok(dirs.data_dir().join("session-state.json"))
    }

    /// The file path this store reads and writes.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl SessionStore for JsonFileSessionStore {
    fn load(&self) -> Result<Option<AppState>> {
        match std::fs::read(&self.path) {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    fn save(&self, state: &AppState) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_vec_pretty(state)?;
        std::fs::write(&self.path, json)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_loads_as_none() {
        let dir = tempfile::tempdir().unwrap();
        let store = JsonFileSessionStore::new(dir.path().join("nope.json"));
        assert!(store.load().unwrap().is_none());
    }

    #[test]
    fn save_then_load_roundtrips_and_restores() {
        let dir = tempfile::tempdir().unwrap();
        // Nested path exercises create_dir_all.
        let store = JsonFileSessionStore::new(dir.path().join("state").join("s.json"));

        let mut state = AppState::default();
        state.add_workspace("main");
        state.open_session("vim", "/work");

        store.save(&state).unwrap();
        let restored = store.load().unwrap().unwrap();
        assert_eq!(restored, state);
        assert_eq!(restored.active().unwrap().sessions[0].title, "vim");
    }

    #[test]
    fn default_path_is_available() {
        // On supported CI platforms a data dir resolves; just ensure no panic
        // and the filename is ours when it does resolve.
        if let Ok(path) = JsonFileSessionStore::default_path() {
            assert!(path.ends_with("session-state.json"));
        }
    }
}
