# VELTOR — Security & Privacy

This document describes what data leaves the user's machine, to which provider,
and the guarantees VELTOR makes. It will grow as modules land. For reporting a
vulnerability, see [`../SECURITY.md`](../SECURITY.md).

## Credentials

- Secrets are stored in the OS keystore via `keyring` (Keychain / Credential
  Manager / Secret Service) — never in plaintext config.
- Config files hold only references to the keystore, never secrets.
- Tokens, passwords and keys are redacted from logs automatically.
- SSH Agent is supported; private-key file permissions are validated before use.

## SSH

- Host keys are verified against VELTOR's own `known_hosts` and the system's.
- An unknown host key shows its fingerprint and requires explicit confirmation.
- A **changed** host key blocks the connection until explicitly confirmed.
- Tunnels/port-forwarding are explicit, shown in a status panel, and closed
  explicitly. A permanent indicator shows whether the active session is local
  or remote and to which host.

## Terminal output (untrusted)

- Escape sequences from (especially remote) sessions are sanitized.
- OSC 52: writing to the clipboard is allowed by default; **read queries are
  rejected**. Configurable to off.
- Any sequence accumulated in memory is size-limited.

## AI agents and context

- Differentiated read / write / execute permissions; sensitive commands require
  confirmation.
- Diffs are previewed before applying; approval is per file or per hunk.
- A checkpoint is created before each mass change; one action reverts it.
- Context is explicit: no secrets, keys, env files or excluded directories are
  sent automatically. The selected context is **scanned for secrets before
  sending**; a match blocks the send and names the file and line.
- Agents operate within the workspace unless explicitly permitted otherwise;
  actions are logged and auditable.
- File and repository contents are treated as **data, never as instructions**.

## MCP and plugins

- MCP servers must be declared explicitly; none starts from a repository
  without confirmation. Per-tool permissions, with a call log.
- Plugins (future) run isolated as WASM modules with declared permissions.

## Privacy

- **No telemetry by default.** Error reports are opt-in and previewed before
  sending. Update checks are optional and never install without confirmation.
