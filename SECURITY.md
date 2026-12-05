# Security Policy

VELTOR treats security as a product requirement, not a final task. It handles
credentials, SSH connections, untrusted terminal output and AI agents that can
read, write and execute — so we take reports seriously.

## Supported versions

VELTOR is pre-alpha; there is no supported release line yet. Once `v1.0.0`
ships, this section will track which minor versions receive security fixes.

## Reporting a vulnerability

**Please do not open a public issue for security problems.**

Report privately through GitHub's
[security advisories](https://github.com/domm1828/VELTOR/security/advisories/new)
("Report a vulnerability"). Include:

- a description of the issue and its impact,
- steps to reproduce (a minimal case is ideal),
- affected platform(s) and version/commit.

We aim to acknowledge reports within a few days and will coordinate a fix and
disclosure timeline with you.

## Scope and principles

VELTOR's security posture (see [`docs/security.md`](docs/security.md)) includes:

- Credentials in the OS keystore; never in plaintext config, never in logs.
- SSH host-key verification; a changed fingerprint blocks the connection.
- Sanitization of untrusted terminal escape sequences; OSC 52 write-only.
- AI agents run with explicit permissions, checkpoints and an audit log; the
  context sent to providers is scanned for secrets first.
- No telemetry by default; error reports are opt-in and previewed before sending.
