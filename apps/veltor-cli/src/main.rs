//! VELTOR command-line entry point.
//!
//! Phase 0 scaffold: this wires the workspace together and exposes `--version`,
//! `--help` and a placeholder `doctor` command. The interactive TUI arrives in
//! Phase 1 (see `docs/roadmap.md`).

use std::env;
use std::process::ExitCode;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const TAGLINE: &str = "Your terminal. Your workspace. Your agents.";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version" | "-V") => {
            println!("veltor {VERSION}");
            ExitCode::SUCCESS
        }
        Some("--help" | "-h") => {
            print_help();
            ExitCode::SUCCESS
        }
        Some("doctor") => doctor(),
        Some(other) => {
            eprintln!("veltor: unknown command '{other}'\n");
            print_help();
            ExitCode::from(2)
        }
        None => {
            banner();
            ExitCode::SUCCESS
        }
    }
}

fn banner() {
    println!("VELTOR {VERSION} — {TAGLINE}");
    println!("Core module: {}", veltor_core::CRATE_NAME);
    println!();
    println!("The interactive TUI is not implemented yet (Phase 1).");
    println!("Run `veltor --help` for available commands.");
}

fn print_help() {
    println!("VELTOR {VERSION} — {TAGLINE}");
    println!();
    println!("USAGE:");
    println!("    veltor [COMMAND]");
    println!();
    println!("COMMANDS:");
    println!("    doctor         Diagnose the environment (placeholder, see issue #4)");
    println!();
    println!("OPTIONS:");
    println!("    -h, --help     Print this help");
    println!("    -V, --version  Print the version");
}

fn doctor() -> ExitCode {
    println!("veltor doctor — environment diagnostics");
    println!();
    println!("  [pending] PTY / ConPTY");
    println!("  [pending] Git");
    println!("  [pending] SSH agent");
    println!("  [pending] keyring");
    println!("  [pending] CLI agents (Claude Code, Codex, Gemini)");
    println!("  [pending] terminal support");
    println!();
    println!("Not implemented yet — tracked by issue #4 (Phase 1).");
    ExitCode::SUCCESS
}
