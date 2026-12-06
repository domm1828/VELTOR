//! Translation catalog and locale handling (plan §6, §13).
//!
//! Part of the VELTOR workspace. See `docs/architecture.md`.
//!
//! Internationalization starts on day one: English is the default and Spanish
//! is available. The UI resolves every user-facing string through [`I18n::t`],
//! which falls back to English and then to the key itself, so a missing
//! translation degrades gracefully instead of panicking. This crate has no
//! internal dependencies (ADR 0004).

use std::collections::HashMap;
use std::sync::OnceLock;

/// Crate name, exposed for diagnostics and smoke tests.
pub const CRATE_NAME: &str = "veltor-i18n";

/// A supported user-interface language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    /// English (the default and fallback).
    #[default]
    En,
    /// Spanish.
    Es,
}

impl Lang {
    /// Parse a language from a code such as `en`, `es`, or `es-MX` (only the
    /// first two letters matter). Unknown codes map to [`Lang::En`].
    pub fn from_code(code: &str) -> Lang {
        let prefix: String = code
            .chars()
            .take(2)
            .collect::<String>()
            .to_ascii_lowercase();
        match prefix.as_str() {
            "es" => Lang::Es,
            _ => Lang::En,
        }
    }

    /// The two-letter code for this language.
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Es => "es",
        }
    }
}

/// A translator bound to a chosen language.
#[derive(Debug, Clone)]
pub struct I18n {
    lang: Lang,
}

impl I18n {
    /// Create a translator for `lang`.
    pub fn new(lang: Lang) -> Self {
        Self { lang }
    }

    /// The active language.
    pub fn lang(&self) -> Lang {
        self.lang
    }

    /// Change the active language.
    pub fn set_lang(&mut self, lang: Lang) {
        self.lang = lang;
    }

    /// Translate `key`. Falls back to English, then to the key itself (so an
    /// untranslated key still renders as something readable).
    pub fn t<'a>(&self, key: &'a str) -> &'a str {
        lookup(self.lang, key)
            .or_else(|| lookup(Lang::En, key))
            .unwrap_or(key)
    }
}

impl Default for I18n {
    fn default() -> Self {
        Self::new(Lang::default())
    }
}

fn lookup(lang: Lang, key: &str) -> Option<&'static str> {
    catalog(lang).get(key).copied()
}

fn catalog(lang: Lang) -> &'static HashMap<&'static str, &'static str> {
    static EN: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    static ES: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    match lang {
        Lang::En => EN.get_or_init(en_catalog),
        Lang::Es => ES.get_or_init(es_catalog),
    }
}

fn en_catalog() -> HashMap<&'static str, &'static str> {
    [
        ("app.tagline", "Your terminal. Your workspace. Your agents."),
        ("menu.quit", "Quit"),
        ("doctor.title", "environment diagnostics"),
        ("doctor.all_passed", "All checks passed."),
        ("doctor.warnings", "Completed with warnings."),
        ("doctor.failed", "Some checks failed."),
    ]
    .into_iter()
    .collect()
}

fn es_catalog() -> HashMap<&'static str, &'static str> {
    // Note: `menu.quit` is intentionally omitted to exercise English fallback.
    [
        (
            "app.tagline",
            "Tu terminal. Tu espacio de trabajo. Tus agentes.",
        ),
        ("doctor.title", "diagnóstico del entorno"),
        ("doctor.all_passed", "Todas las comprobaciones pasaron."),
        ("doctor.warnings", "Completado con advertencias."),
        ("doctor.failed", "Algunas comprobaciones fallaron."),
    ]
    .into_iter()
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_is_set() {
        assert_eq!(CRATE_NAME, "veltor-i18n");
    }

    #[test]
    fn default_language_is_english() {
        assert_eq!(I18n::default().lang(), Lang::En);
    }

    #[test]
    fn translates_per_language() {
        let en = I18n::new(Lang::En);
        let es = I18n::new(Lang::Es);
        assert_eq!(en.t("doctor.all_passed"), "All checks passed.");
        assert_eq!(
            es.t("doctor.all_passed"),
            "Todas las comprobaciones pasaron."
        );
    }

    #[test]
    fn falls_back_to_english_then_key() {
        let es = I18n::new(Lang::Es);
        // Missing in Spanish -> English value.
        assert_eq!(es.t("menu.quit"), "Quit");
        // Missing everywhere -> the key itself.
        assert_eq!(es.t("nonexistent.key"), "nonexistent.key");
    }

    #[test]
    fn language_codes_round_trip() {
        assert_eq!(Lang::from_code("es-MX"), Lang::Es);
        assert_eq!(Lang::from_code("EN"), Lang::En);
        assert_eq!(Lang::from_code("fr"), Lang::En); // unknown -> default
        assert_eq!(Lang::Es.code(), "es");
    }
}
