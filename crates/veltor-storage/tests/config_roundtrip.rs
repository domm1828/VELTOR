//! Integration coverage for the config file: serialize → parse → equal, a real
//! save/load through a temp file, and that malformed input errors rather than
//! panics (plan §11, issue #26).

use veltor_storage::Config;

#[test]
fn default_config_round_trips_through_toml() {
    let config = Config::default();
    let toml = config.to_toml_string().expect("serialize");
    let parsed = Config::from_toml_str(&toml).expect("parse");
    assert_eq!(config, parsed);
}

#[test]
fn save_then_load_from_disk() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");

    let config = Config::default();
    config.save(&path).expect("save");
    assert!(path.exists(), "save should write the file");

    let loaded = Config::load(&path).expect("load");
    assert_eq!(config, loaded);
}

#[test]
fn malformed_toml_is_an_error_not_a_panic() {
    assert!(Config::from_toml_str("= = = not valid toml = = =").is_err());
}
