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

## Data sent to AI providers

VELTOR talks to AI providers only when you invoke an agent or a model, and only
sends what you chose. Nothing is sent in the background.

| Provider | Endpoint | What leaves the machine |
|---|---|---|
| OpenAI (and OpenAI-compatible) | `api.openai.com` (or the base URL you set) | Your prompt and the context you selected |
| Anthropic | `api.anthropic.com` | Your prompt and the context you selected |
| Google Gemini | `generativelanguage.googleapis.com` | Your prompt and the context you selected |
| Local / self-hosted | the base URL you set (e.g. `localhost`) | Stays on the host you point to |
| CLI agents (Claude Code, Codex, Gemini CLI) | the agent's own provider | Whatever that agent sends; VELTOR launches it, it talks to its own backend |

- The **selected context is scanned for secrets before sending**; a match blocks
  the send and names the file and line. Env files, keys and excluded
  directories are never gathered automatically.
- API keys are read from the OS keyring at call time and sent only to that
  provider's endpoint, over TLS. They are never written to config or logs.
- A **local** provider keeps everything on the host you choose — nothing goes to
  a third party.
- The permanent location indicator and the per-call permissions make it visible
  when a request is about to reach a remote provider.

## MCP and plugins

- MCP servers must be declared explicitly; none starts from a repository
  without confirmation. Per-tool permissions, with a call log.
- Plugins (future) run isolated as WASM modules with declared permissions.

## Privacy

- **No telemetry by default.** Error reports are opt-in and previewed before
  sending. Update checks are optional and never install without confirmation.

## Supply chain & audits

Automated, on every pull request and weekly on a schedule (`security.yml`):

- **`cargo-audit`** — RUSTSEC advisories against the lockfile.
- **`cargo-deny`** — license allow-list, advisory and source policy
  (`deny.toml`); license exceptions are recorded as ADRs.
- **Crate dependency graph** — the acyclic internal graph is enforced
  (`scripts/check-crate-deps.sh`, plan §7, ADR 0004).

Dependencies are kept permissive-licensed (MIT / Apache-2.0 and compatible);
each release ships a CycloneDX **SBOM** and SHA-256 checksums (see
[`releasing.md`](releasing.md)).

**External audit status:** an independent external security audit is an exit
criterion for the first stable (1.0) release and has **not yet been performed**.
The measures above, plus the credential, SSH, terminal-sanitization, AI-context
and MCP protections documented in this file, are VELTOR's current posture.
There are no known critical issues open; report a vulnerability via
[`../SECURITY.md`](../SECURITY.md).
