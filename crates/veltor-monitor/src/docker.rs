//! Optional Docker integration (plan §6, §10).
//!
//! Docker is **never assumed to be installed**. VELTOR detects the `docker` CLI
//! on `PATH`; if it is absent the feature is simply unavailable (the UI hides or
//! says so, never crashes). When present, running containers are listed with a
//! read-only `docker ps`. Detection and the `docker ps` parser are pure and
//! unit-tested; running the command is the live part, exercised only where
//! Docker is installed.

use std::path::PathBuf;

/// Whether the `docker` CLI resolves on `PATH` (honouring `.exe` on Windows).
pub fn docker_available() -> bool {
    docker_path().is_some()
}

/// The resolved `docker` program path, if any.
pub fn docker_path() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    let exts: &[&str] = if cfg!(windows) {
        &["", ".exe", ".cmd"]
    } else {
        &[""]
    };
    for dir in std::env::split_paths(&path) {
        for ext in exts {
            let candidate = if ext.is_empty() {
                dir.join("docker")
            } else {
                dir.join(format!("docker{ext}"))
            };
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// The read-only command that lists running containers, as (program, args). The
/// tab-separated format is consumed by [`parse_ps`].
pub fn ps_command() -> (&'static str, Vec<&'static str>) {
    (
        "docker",
        vec![
            "ps",
            "--no-trunc",
            "--format",
            "{{.ID}}\t{{.Image}}\t{{.Names}}\t{{.Status}}",
        ],
    )
}

/// One running container from `docker ps`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Container {
    pub id: String,
    pub image: String,
    pub name: String,
    pub status: String,
}

/// Parse the tab-separated output of [`ps_command`] into containers. Malformed
/// lines are skipped rather than guessed.
pub fn parse_ps(output: &str) -> Vec<Container> {
    output
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() {
                return None;
            }
            let mut fields = line.split('\t');
            let id = fields.next()?.trim();
            let image = fields.next()?.trim();
            let name = fields.next()?.trim();
            let status = fields.next()?.trim();
            if id.is_empty() {
                return None;
            }
            Some(Container {
                id: id.to_owned(),
                image: image.to_owned(),
                name: name.to_owned(),
                status: status.to_owned(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ps_command_is_read_only() {
        let (program, args) = ps_command();
        assert_eq!(program, "docker");
        assert_eq!(args[0], "ps");
        // No create/run/rm/stop — listing only.
        for forbidden in ["run", "rm", "stop", "kill", "exec", "build"] {
            assert!(
                !args.contains(&forbidden),
                "ps must be read-only, found {forbidden}"
            );
        }
    }

    #[test]
    fn parses_tab_separated_containers() {
        let output = "abc123\tnginx:latest\tweb\tUp 3 hours\n\
                      def456\tpostgres:16\tdb\tUp 2 days (healthy)\n";
        let containers = parse_ps(output);
        assert_eq!(containers.len(), 2);
        assert_eq!(containers[0].name, "web");
        assert_eq!(containers[0].image, "nginx:latest");
        assert_eq!(containers[1].status, "Up 2 days (healthy)");
    }

    #[test]
    fn empty_output_means_no_containers() {
        assert!(parse_ps("").is_empty());
        assert!(parse_ps("\n  \n").is_empty());
    }

    #[test]
    fn malformed_lines_are_skipped() {
        let output = "only-one-field\nabc\tnginx\tweb\tUp\n";
        let containers = parse_ps(output);
        assert_eq!(containers.len(), 1);
        assert_eq!(containers[0].id, "abc");
    }
}
