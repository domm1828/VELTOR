#!/usr/bin/env bash
# Enforce the crate dependency graph from docs/decisions/0004-crate-dependency-graph.md.
# Fails if any crate declares an internal (veltor-*) dependency not in its allowed set.
# Cargo already rejects cycles at build time; this guards the *allowed edges* rule.
set -euo pipefail

declare -A ALLOWED=(
  [veltor-events]=""
  [veltor-platform]=""
  [veltor-storage]=""
  [veltor-security]=""
  [veltor-i18n]=""
  [veltor-core]="veltor-events veltor-storage veltor-security veltor-i18n"
  [veltor-ui]="veltor-core veltor-events"
  [veltor-files]="veltor-core veltor-events"
  [veltor-git]="veltor-core veltor-events"
  [veltor-terminal]="veltor-core veltor-events veltor-platform"
  [veltor-monitor]="veltor-core veltor-events veltor-platform"
  [veltor-editor]="veltor-core veltor-events veltor-files"
  [veltor-ssh]="veltor-core veltor-events veltor-security veltor-files"
  [veltor-context]="veltor-core veltor-git veltor-files veltor-security"
  [veltor-mcp]="veltor-core veltor-events veltor-security"
  [veltor-ai]="veltor-core veltor-events veltor-security veltor-context"
)

# The binary is the composition root: it may depend on any veltor crate it
# wires together. Only the library crates in crates/ are subject to the
# allowed-edge rule. See ADR 0004.

fail=0

check_manifest () {
  local manifest="$1"
  local name
  name=$(grep -m1 '^name = ' "$manifest" | sed -E 's/^name = "(.*)"/\1/')
  if [[ -z "${ALLOWED[$name]+x}" ]]; then
    echo "::error file=$manifest::unknown crate '$name' (not in the allowed graph; add it to ADR 0004 and this script)"
    fail=1
    return
  fi
  local allowed=" ${ALLOWED[$name]} "
  # Internal deps: lines like `veltor-foo.workspace = true` or `veltor-foo = ...`.
  local dep
  while IFS= read -r dep; do
    [[ -z "$dep" ]] && continue
    if [[ "$allowed" != *" $dep "* ]]; then
      echo "::error file=$manifest::'$name' depends on '$dep', which is not allowed by ADR 0004"
      fail=1
    fi
  done < <(grep -oE '^veltor-[a-z0-9]+' "$manifest" | sort -u)
}

shopt -s nullglob
for manifest in crates/*/Cargo.toml; do
  check_manifest "$manifest"
done

if [[ "$fail" -ne 0 ]]; then
  echo "Crate dependency graph check FAILED."
  exit 1
fi
echo "Crate dependency graph OK."
