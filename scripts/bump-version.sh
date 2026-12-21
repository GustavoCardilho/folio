#!/usr/bin/env bash
# Set the Folio version everywhere it is declared, then verify they agree.
# Usage: scripts/bump-version.sh 0.2.0      (then commit and tag v0.2.0)
#        scripts/bump-version.sh --check    (exit 1 if versions disagree)
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

current() {
  printf '%s\n' \
    "VERSION=$(tr -d '[:space:]' < VERSION)" \
    "Cargo.toml=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)" \
    "tauri.conf.json=$(sed -n 's/^  "version": "\(.*\)",/\1/p' app/src-tauri/tauri.conf.json)" \
    "package.json=$(sed -n 's/^  "version": "\(.*\)",/\1/p' app/package.json)" \
    "pyproject.toml=$(sed -n 's/^version = "\(.*\)"/\1/p' python/pyproject.toml)"
}

if [[ "${1:-}" == "--check" ]]; then
  versions="$(current)"
  echo "$versions"
  [[ "$(echo "$versions" | cut -d= -f2 | sort -u | wc -l)" == 1 ]] || { echo "versions disagree" >&2; exit 1; }
  exit 0
fi

new="${1:?usage: bump-version.sh <x.y.z> | --check}"
[[ "$new" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ ]] || { echo "not a SemVer version: $new" >&2; exit 1; }

echo "$new" > VERSION
sed -i "/^\[workspace.package\]/,/^\[/s/^version = \".*\"/version = \"$new\"/" Cargo.toml
sed -i "s/^  \"version\": \".*\",/  \"version\": \"$new\",/" app/src-tauri/tauri.conf.json app/package.json
sed -i "s/^version = \".*\"/version = \"$new\"/" python/pyproject.toml
cargo update -q --workspace
(cd python && uv lock -q)
"$0" --check
echo "Now: git commit -am \"chore: release v$new\" && git tag v$new && git push --follow-tags"
