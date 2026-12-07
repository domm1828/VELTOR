//! Versioned TOML configuration with forward migrations (plan §5, §9).
//!
//! The config file never contains secrets. A credential is stored in the OS
//! keyring (see `veltor-security`) and the config only keeps a [`SecretRef`] —
//! the keyring entry name — so the plaintext file is safe to sync or inspect.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Result, StorageError};

/// The config schema version this build writes and migrates up to.
pub const CURRENT_SCHEMA_VERSION: u32 = 4;

/// A reference to a secret held in the OS keyring. It deliberately has no field
/// that can hold the secret value itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretRef {
    /// The keyring entry name where the real secret lives.
    pub keyring_key: String,
}

/// Git-related settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GitConfig {
    /// External Git tool to delegate advanced operations to (e.g. `lazygit`,
    /// `gitui`). Empty means auto-detect from a built-in candidate list.
    pub external_tool: String,
}

/// A declared MCP server, as persisted in config. Storage stays independent of
/// `veltor-mcp`; the CLI converts this into the runtime server configuration.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpServerConfig {
    /// A short name for the server.
    pub name: String,
    /// The program to launch (a stdio MCP server).
    pub command: String,
    /// Arguments passed to the program.
    pub args: Vec<String>,
    /// Trust source: `user`, `workspace` or `repository`. A repository-sourced
    /// server needs explicit confirmation before it starts. Unknown values are
    /// treated as the most restrictive (`repository`) by the CLI.
    pub source: String,
}

/// MCP settings: the declared servers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpConfig {
    pub servers: Vec<McpServerConfig>,
}

/// Optional themed shell-prompt integration (opt-in). Empty `tool` means off;
/// a value is the program name of a detected prompt tool (e.g. `starship`).
/// VELTOR only marks the sessions it launches with it; it never installs the
/// tool nor edits the user's shell config.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PromptConfig {
    pub tool: String,
}

/// The persisted application configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    /// Schema version of this file; used to drive migrations.
    pub schema_version: u32,
    /// UI language code (e.g. `en`, `es`).
    pub language: String,
    /// UI theme name.
    pub theme: String,
    /// Named references to secrets in the OS keyring (never the secrets).
    #[serde(default)]
    pub secrets: BTreeMap<String, SecretRef>,
    /// Git settings, including the optional external tool for delegation.
    #[serde(default)]
    pub git: GitConfig,
    /// Declared MCP servers.
    #[serde(default)]
    pub mcp: McpConfig,
    /// Optional opt-in themed shell-prompt integration.
    #[serde(default)]
    pub prompt: PromptConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            language: "en".to_owned(),
            theme: "default".to_owned(),
            secrets: BTreeMap::new(),
            git: GitConfig::default(),
            mcp: McpConfig::default(),
            prompt: PromptConfig::default(),
        }
    }
}

impl Config {
    /// Parse a config from a TOML string, migrating it to the current schema.
    pub fn from_toml_str(s: &str) -> Result<Config> {
        let mut value: toml::Value = toml::from_str(s)?;
        let from = value
            .get("schema_version")
            .and_then(toml::Value::as_integer)
            .unwrap_or(1) as u32;
        migrate(&mut value, from)?;
        Ok(value.try_into()?)
    }

    /// Serialize this config to a pretty TOML string.
    pub fn to_toml_string(&self) -> Result<String> {
        Ok(toml::to_string_pretty(self)?)
    }

    /// Load the config from `path`, migrating it in memory if it is older.
    pub fn load(path: &Path) -> Result<Config> {
        let text = std::fs::read_to_string(path)?;
        Config::from_toml_str(&text)
    }

    /// Save the config to `path`, creating parent directories and tightening
    /// permissions to owner-only on Unix.
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, self.to_toml_string()?)?;
        set_owner_only(path)?;
        Ok(())
    }

    /// The default per-user config file path (under the OS config directory).
    pub fn default_path() -> Result<PathBuf> {
        let dirs =
            directories::ProjectDirs::from("dev", "VELTOR", "veltor").ok_or(StorageError::NoDir)?;
        Ok(dirs.config_dir().join("config.toml"))
    }
}

/// Migrate a raw config table from schema version `from` up to
/// [`CURRENT_SCHEMA_VERSION`], step by step.
fn migrate(value: &mut toml::Value, from: u32) -> Result<()> {
    let table = value.as_table_mut().ok_or(StorageError::NotATable)?;

    // v1 -> v2: `lang` was renamed to `language`, and `theme` was added.
    if from < 2 {
        if let Some(lang) = table.remove("lang") {
            table.entry("language").or_insert(lang);
        }
        table
            .entry("theme")
            .or_insert_with(|| toml::Value::String("default".to_owned()));
        table.insert("schema_version".to_owned(), toml::Value::Integer(2));
    }

    // v2 -> v3: added the `[git]` section. Nothing to move; a missing section
    // defaults to `GitConfig::default()` on deserialization.
    if from < 3 {
        table.insert("schema_version".to_owned(), toml::Value::Integer(3));
    }

    // v3 -> v4: added the `[mcp]` section. A missing section defaults to
    // `McpConfig::default()` (no servers) on deserialization.
    if from < 4 {
        table.insert("schema_version".to_owned(), toml::Value::Integer(4));
    }

    Ok(())
}

#[cfg(unix)]
fn set_owner_only(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[cfg(not(unix))]
fn set_owner_only(_path: &Path) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_v1_without_losing_data() {
        // A v1 file: no schema_version, `lang` instead of `language`, no theme.
        let v1 = r#"
            lang = "es"
        "#;
        let config = Config::from_toml_str(v1).unwrap();
        assert_eq!(config.schema_version, CURRENT_SCHEMA_VERSION);
        assert_eq!(config.language, "es"); // data preserved through rename
        assert_eq!(config.theme, "default"); // new field defaulted
    }

    #[test]
    fn current_config_round_trips() {
        let mut config = Config {
            language: "es".into(),
            ..Config::default()
        };
        config.secrets.insert(
            "github".into(),
            SecretRef {
                keyring_key: "veltor/github-token".into(),
            },
        );

        let toml = config.to_toml_string().unwrap();
        let parsed = Config::from_toml_str(&toml).unwrap();
        assert_eq!(parsed, config);
    }

    #[test]
    fn secrets_are_references_not_values() {
        let mut config = Config::default();
        config.secrets.insert(
            "github".into(),
            SecretRef {
                keyring_key: "veltor/github-token".into(),
            },
        );
        let toml = config.to_toml_string().unwrap();

        // The reference (keyring entry name) is present...
        assert!(toml.contains("veltor/github-token"), "{toml}");
        assert!(toml.contains("keyring_key"), "{toml}");
        // ...and there is no place for a raw secret value. SecretRef has no such
        // field, so a plaintext token can never be serialized here.
        assert!(!toml.contains("password"), "{toml}");
    }

    #[test]
    fn git_external_tool_defaults_and_persists() {
        // A v2 file (no [git] section) migrates to v3 with an empty tool.
        let v2 = r#"
            schema_version = 2
            language = "en"
            theme = "default"
        "#;
        let config = Config::from_toml_str(v2).unwrap();
        assert_eq!(config.schema_version, CURRENT_SCHEMA_VERSION);
        assert_eq!(config.git.external_tool, "");

        // Setting it round-trips through TOML.
        let mut config = Config::default();
        config.git.external_tool = "lazygit".to_owned();
        let parsed = Config::from_toml_str(&config.to_toml_string().unwrap()).unwrap();
        assert_eq!(parsed.git.external_tool, "lazygit");
    }

    #[test]
    fn mcp_servers_default_and_persist() {
        // A v3 file (no [mcp] section) migrates to v4 with no servers.
        let v3 = r#"
            schema_version = 3
            language = "en"
            theme = "default"
        "#;
        let config = Config::from_toml_str(v3).unwrap();
        assert_eq!(config.schema_version, CURRENT_SCHEMA_VERSION);
        assert!(config.mcp.servers.is_empty());

        // A declared server round-trips through TOML.
        let mut config = Config::default();
        config.mcp.servers.push(McpServerConfig {
            name: "fs".to_owned(),
            command: "mcp-fs".to_owned(),
            args: vec!["--ro".to_owned()],
            source: "repository".to_owned(),
        });
        let parsed = Config::from_toml_str(&config.to_toml_string().unwrap()).unwrap();
        assert_eq!(parsed.mcp.servers, config.mcp.servers);
    }

    #[test]
    fn prompt_tool_defaults_off_and_persists() {
        // A v4 file without a [prompt] section defaults to off.
        let v4 = r#"
            schema_version = 4
            language = "en"
            theme = "default"
        "#;
        let config = Config::from_toml_str(v4).unwrap();
        assert_eq!(config.prompt.tool, "");

        // Opting into a tool round-trips through TOML.
        let mut config = Config::default();
        config.prompt.tool = "starship".to_owned();
        let parsed = Config::from_toml_str(&config.to_toml_string().unwrap()).unwrap();
        assert_eq!(parsed.prompt.tool, "starship");
    }

    #[test]
    fn save_and_load_from_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("config.toml");
        let config = Config::default();
        config.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), config);
    }
}
