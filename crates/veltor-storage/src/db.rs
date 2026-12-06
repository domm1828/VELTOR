//! SQLite persistence for profiles, preferences and history (plan §5).
//!
//! Uses bundled SQLite (compiled from source), so there is no system library
//! dependency on any platform. State survives across runs.

use std::path::Path;

use rusqlite::Connection;

use crate::error::Result;

/// A connection profile (e.g. an SSH target), persisted by name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    /// Unique profile name.
    pub name: String,
    /// Host to connect to.
    pub host: String,
    /// Username to connect as.
    pub username: String,
}

/// A handle to the on-disk (or in-memory) SQLite database.
pub struct Db {
    conn: Connection,
}

impl Db {
    /// Open (creating if needed) the database at `path` and apply migrations.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let db = Self {
            conn: Connection::open(path)?,
        };
        db.migrate()?;
        Ok(db)
    }

    /// Open an ephemeral in-memory database (for tests).
    pub fn open_in_memory() -> Result<Self> {
        let db = Self {
            conn: Connection::open_in_memory()?,
        };
        db.migrate()?;
        Ok(db)
    }

    fn migrate(&self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS profiles (
                 name     TEXT PRIMARY KEY,
                 host     TEXT NOT NULL,
                 username TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS preferences (
                 key   TEXT PRIMARY KEY,
                 value TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS history (
                 id      INTEGER PRIMARY KEY AUTOINCREMENT,
                 command TEXT NOT NULL,
                 at      INTEGER NOT NULL
             );",
        )?;
        Ok(())
    }

    /// Insert or update a profile by name.
    pub fn upsert_profile(&self, profile: &Profile) -> Result<()> {
        self.conn.execute(
            "INSERT INTO profiles (name, host, username) VALUES (?1, ?2, ?3)
             ON CONFLICT(name) DO UPDATE SET host = ?2, username = ?3",
            (&profile.name, &profile.host, &profile.username),
        )?;
        Ok(())
    }

    /// Fetch a profile by name.
    pub fn get_profile(&self, name: &str) -> Result<Option<Profile>> {
        let mut stmt = self
            .conn
            .prepare("SELECT name, host, username FROM profiles WHERE name = ?1")?;
        let mut rows = stmt.query([name])?;
        match rows.next()? {
            Some(row) => Ok(Some(Profile {
                name: row.get(0)?,
                host: row.get(1)?,
                username: row.get(2)?,
            })),
            None => Ok(None),
        }
    }

    /// Set a preference value by key.
    pub fn set_preference(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO preferences (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = ?2",
            (key, value),
        )?;
        Ok(())
    }

    /// Get a preference value by key.
    pub fn get_preference(&self, key: &str) -> Result<Option<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT value FROM preferences WHERE key = ?1")?;
        let mut rows = stmt.query([key])?;
        match rows.next()? {
            Some(row) => Ok(Some(row.get(0)?)),
            None => Ok(None),
        }
    }

    /// Append a command to history with a timestamp, returning its row id.
    pub fn add_history(&self, command: &str, at: i64) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO history (command, at) VALUES (?1, ?2)",
            (command, at),
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Most recent history commands, newest first, up to `limit`.
    pub fn recent_history(&self, limit: usize) -> Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT command FROM history ORDER BY id DESC LIMIT ?1")?;
        let rows = stmt.query_map([limit as i64], |row| row.get::<_, String>(0))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_and_profiles_persist_across_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("veltor.db");

        {
            let db = Db::open(&path).unwrap();
            db.upsert_profile(&Profile {
                name: "prod".into(),
                host: "example.com".into(),
                username: "deploy".into(),
            })
            .unwrap();
            db.set_preference("theme", "dark").unwrap();
        } // connection dropped — simulates closing the app

        // Reopen: a new session reads back what the previous one wrote.
        let db = Db::open(&path).unwrap();
        let profile = db.get_profile("prod").unwrap().unwrap();
        assert_eq!(profile.host, "example.com");
        assert_eq!(profile.username, "deploy");
        assert_eq!(db.get_preference("theme").unwrap().as_deref(), Some("dark"));
    }

    #[test]
    fn upsert_profile_updates_in_place() {
        let db = Db::open_in_memory().unwrap();
        let mut p = Profile {
            name: "p".into(),
            host: "a".into(),
            username: "u".into(),
        };
        db.upsert_profile(&p).unwrap();
        p.host = "b".into();
        db.upsert_profile(&p).unwrap();
        assert_eq!(db.get_profile("p").unwrap().unwrap().host, "b");
    }

    #[test]
    fn history_returns_newest_first() {
        let db = Db::open_in_memory().unwrap();
        db.add_history("first", 1).unwrap();
        db.add_history("second", 2).unwrap();
        db.add_history("third", 3).unwrap();
        assert_eq!(db.recent_history(2).unwrap(), vec!["third", "second"]);
    }

    #[test]
    fn missing_lookups_are_none() {
        let db = Db::open_in_memory().unwrap();
        assert!(db.get_profile("nope").unwrap().is_none());
        assert!(db.get_preference("nope").unwrap().is_none());
    }
}
