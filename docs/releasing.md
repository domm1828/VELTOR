# Releasing VELTOR

VELTOR ships reproducible, multi-platform releases (plan §10 Phase 7, §12).
This document describes how a release is cut and what still needs the
maintainer's credentials.

## Cutting a release

1. Update `CHANGELOG.md` (move items from `[Unreleased]` to the new version).
2. Bump the workspace `version` in `Cargo.toml`.
3. Tag and push: `git tag vX.Y.Z && git push origin vX.Y.Z`.

Pushing the tag triggers `.github/workflows/release.yml`. You can also run it
from the Actions tab (`workflow_dispatch`) for a dry run that builds and
uploads artifacts without creating a Release.

## What the pipeline produces today

For each native target
(`x86_64-unknown-linux-gnu`, `x86_64-pc-windows-msvc`,
`x86_64-apple-darwin`, `aarch64-apple-darwin`):

- a compressed archive (`.tar.gz` on Unix, `.zip` on Windows) of the `veltor`
  binary;
- on Linux, a `.deb` (cargo-deb) and an `.rpm` (cargo-generate-rpm);
- a SHA-256 checksum next to every file, aggregated into `SHA256SUMS`;
- a CycloneDX SBOM (`veltor.cdx.json`) for the whole workspace.

All of these are attached to the GitHub Release.

## Configured via cargo-dist

The target and installer matrix lives in `[workspace.metadata.dist]` in
`Cargo.toml`. That is the canonical cargo-dist configuration, so
`dist init` / `dist generate` reproduce and extend this pipeline. Migrating the
workflow to cargo-dist's generator is the intended next step once the
credential-gated pieces below are in place.

## Needs the maintainer's credentials (not yet active)

These are scaffolded but inert until their secrets/accounts exist. The release
never fails for want of them — the signing steps no-op when the secrets are
unset.

### Binary signing and notarization

- **macOS**: codesign the binary with a Developer ID certificate, then notarize
  with `xcrun notarytool` and staple. Secrets: `APPLE_CERT_P12`,
  `APPLE_CERT_PASSWORD`, an App Store Connect API key (`APPLE_NOTARY_KEY`,
  `APPLE_NOTARY_KEY_ID`, `APPLE_NOTARY_ISSUER`).
- **Windows**: sign with `signtool` using an Authenticode certificate. Secret:
  `WINDOWS_CERT_PFX` (+ `WINDOWS_CERT_PASSWORD`).

### ARM cross builds

`aarch64-unknown-linux-gnu` and `aarch64-pc-windows-msvc` are in the cargo-dist
target list but not in the hand-rolled matrix yet; add them via cargo-dist's
cross build or a `cross`-based job.

### Registry publishing

Driven by cargo-dist `publish-jobs` and/or dedicated steps, each needing a
destination and a token:

- **Homebrew tap** — a `homebrew-tap` repo + a token with write access.
- **winget** — a PR to `microsoft/winget-pkgs` (wingetcreate + token).
- **Scoop** — a Scoop bucket repo.
- **AUR** — community-maintained; publish the `PKGBUILD` with an AUR SSH key.

## Update policy

Updates are **opt-in and carry no telemetry**. VELTOR never installs an update
without explicit confirmation (plan §10 Phase 7). The built-in updater is
disabled in the cargo-dist config (`install-updater = false`); users update
through their package manager or by downloading a new release.
