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
        // CLI help (`veltor --help`).
        ("help.usage_h", "USAGE:"),
        ("help.usage", "    veltor [COMMAND]"),
        ("help.commands_h", "COMMANDS:"),
        ("help.cmd.tui", "    tui            Launch the interactive terminal (default)"),
        ("help.cmd.doctor", "    doctor         Diagnose the environment (PTY, Git, keyring, SSH, agents)"),
        ("help.cmd.agents", "    agents         List supported CLI agents and whether each is installed"),
        ("help.cmd.agent_run", "    agent run <id> Launch a CLI agent (claude-code | codex | gemini) and interact"),
        ("help.cmd.ai_providers", "    ai providers   List model API providers and whether a key is stored"),
        ("help.cmd.ai_login", "    ai login <p>   Store a provider's API key in the OS keyring (from VELTOR_AI_KEY)"),
        ("help.cmd.ai_ask", "    ai ask <p> <model> <prompt>  Stream a completion from a provider"),
        ("help.cmd.context", "    context preview <files...>   Preview AI context (tokens) and scan for secrets"),
        ("help.cmd.mcp", "    mcp tools <command> [args...]  Start a declared MCP server and list its tools"),
        ("help.cmd.monitor", "    monitor [--sort cpu|mem] [--top N]  Show local CPU/RAM/swap/disk/net/processes"),
        ("help.cmd.docker", "    docker         List running containers (only if Docker is installed)"),
        ("help.options_h", "OPTIONS:"),
        ("help.opt.help", "    -h, --help     Print this help"),
        ("help.opt.version", "    -V, --version  Print the version"),
        (
            "help.tui",
            "In the TUI, press Ctrl+G for commands: 'p' palette, 'e' file explorer,\n'g' git, 'c' new tab, 'n'/'b' next/prev tab, 'x' close tab,\nPgUp/PgDn scroll, 'q' quit. Every other key goes to the shell.",
        ),
        // TUI chrome.
        ("hint.default", "Ctrl+G for commands"),
        (
            "hint.prefix",
            "Ctrl+G then: p palette · e explorer · g git · c/n/b/x tabs · PgUp/PgDn scroll · q quit",
        ),
        (
            "hint.command",
            "p palette · e explorer · g git · c/n/b/x tabs · PgUp/PgDn scroll · q quit · Esc",
        ),
        (
            "hint.palette",
            "Type to filter · Enter to run · Esc to close",
        ),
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
        ("help.usage_h", "USO:"),
        ("help.usage", "    veltor [COMANDO]"),
        ("help.commands_h", "COMANDOS:"),
        ("help.cmd.tui", "    tui            Abre la terminal interactiva (por defecto)"),
        ("help.cmd.doctor", "    doctor         Diagnostica el entorno (PTY, Git, keyring, SSH, agentes)"),
        ("help.cmd.agents", "    agents         Lista los agentes CLI soportados y si cada uno está instalado"),
        ("help.cmd.agent_run", "    agent run <id> Lanza un agente CLI (claude-code | codex | gemini) e interactúa"),
        ("help.cmd.ai_providers", "    ai providers   Lista los proveedores de API de modelos y si hay una clave guardada"),
        ("help.cmd.ai_login", "    ai login <p>   Guarda la clave de API de un proveedor en el keyring del SO (desde VELTOR_AI_KEY)"),
        ("help.cmd.ai_ask", "    ai ask <p> <model> <prompt>  Transmite una respuesta de un proveedor"),
        ("help.cmd.context", "    context preview <files...>   Previsualiza el contexto de IA (tokens) y busca secretos"),
        ("help.cmd.mcp", "    mcp tools <command> [args...]  Inicia un servidor MCP declarado y lista sus herramientas"),
        ("help.cmd.monitor", "    monitor [--sort cpu|mem] [--top N]  Muestra CPU/RAM/swap/disco/red/procesos locales"),
        ("help.cmd.docker", "    docker         Lista los contenedores en ejecución (solo si Docker está instalado)"),
        ("help.options_h", "OPCIONES:"),
        ("help.opt.help", "    -h, --help     Muestra esta ayuda"),
        ("help.opt.version", "    -V, --version  Muestra la versión"),
        (
            "help.tui",
            "En la TUI, pulsa Ctrl+G para comandos: 'p' paleta, 'e' explorador de archivos,\n'g' git, 'c' pestaña nueva, 'n'/'b' pestaña siguiente/anterior, 'x' cerrar pestaña,\nRePág/AvPág desplazar, 'q' salir. Cualquier otra tecla va al shell.",
        ),
        ("hint.default", "Ctrl+G para comandos"),
        (
            "hint.prefix",
            "Ctrl+G luego: p paleta · e explorador · g git · c/n/b/x pestañas · RePág/AvPág desplazar · q salir",
        ),
        (
            "hint.command",
            "p paleta · e explorador · g git · c/n/b/x pestañas · RePág/AvPág desplazar · q salir · Esc",
        ),
        (
            "hint.palette",
            "Escribe para filtrar · Enter para ejecutar · Esc para cerrar",
        ),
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
    fn ui_keys_are_actually_translated_to_spanish() {
        let en = I18n::new(Lang::En);
        let es = I18n::new(Lang::Es);
        // Every user-facing UI key must have a distinct Spanish value (not an
        // English fallback), so the interface is translated, not half-English.
        for key in [
            "help.usage_h",
            "help.commands_h",
            "help.options_h",
            "help.cmd.tui",
            "help.cmd.docker",
            "help.opt.help",
            "help.tui",
            "hint.default",
            "hint.prefix",
            "hint.command",
            "hint.palette",
        ] {
            assert_ne!(es.t(key), en.t(key), "{key} is not translated to Spanish");
        }
        assert_eq!(es.t("help.usage_h"), "USO:");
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
