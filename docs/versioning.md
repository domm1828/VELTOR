# Versioning & Support Policy

VELTOR follows [Semantic Versioning](https://semver.org/). This document states
what the version number promises and how long each release is supported (plan
§9, §17).

## What SemVer covers

The stability surface is the **`veltor` command-line application**: its
documented commands, flags, output contract and config file schema. Breaking
any of those is a major-version change once the project reaches 1.0.

The internal `veltor-*` library crates are **not a public API**. They are part
of one application, versioned together at `0.0.0`, not published to crates.io,
and may change freely between releases. Do not depend on them as libraries;
their stability is not promised.

## Pre-1.0 (0.y.z)

Until 1.0, a **minor** bump (`0.Y`) may contain breaking changes to the CLI
surface, and a **patch** bump (`0.y.Z`) is reserved for backward-compatible
fixes. Every breaking change is called out in `CHANGELOG.md`.

## Post-1.0

Standard SemVer: major for breaking changes, minor for backward-compatible
features, patch for backward-compatible fixes.

## Config and data migrations

The config file carries a schema version. VELTOR migrates older config and
on-disk state forward automatically; it never silently discards data. A
migration that cannot be applied is reported, not ignored.

## Minimum Supported Rust Version (MSRV)

The current MSRV is **1.89** (`rust-version` in `Cargo.toml`). Raising the MSRV
is treated as a minor-version change and noted in `CHANGELOG.md`. Building
VELTOR from source requires at least the MSRV; released binaries have no Rust
requirement.

## Support window

- The **latest release** always receives fixes.
- After 1.0, security fixes are backported to the **most recent minor** series.
- Pre-1.0, users are expected to track the latest release; older `0.y` lines are
  not maintained.

## Deprecation

A feature slated for removal is first marked deprecated in a release (documented
in `CHANGELOG.md`, and warned at runtime where practical) and removed no earlier
than the next major version.

## Releases

How releases are built, signed and published is documented in
[`releasing.md`](releasing.md).
