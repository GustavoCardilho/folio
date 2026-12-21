#!/usr/bin/env bash
# Convert every fixture and diff the result against its hand-written
# expected note (ignoring `converted_at`). Usage: scripts/compare-fixtures.sh [name]
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
vault="$(mktemp -d)"
trap 'rm -rf "$vault"' EXIT
cargo run -q --manifest-path "$root/Cargo.toml" -p folio-cli -- \
  convert "$root/fixtures" --vault "$vault" --folder out >/dev/null
status=0
for expected in "$root"/fixtures/*.expected.md; do
  name="$(basename "$expected" .expected.md)"
  [[ $# -gt 0 && "$1" != "$name" ]] && continue
  actual="$(grep -l "^source: \"\?$name.pdf" "$vault"/out/*.md | head -1)"
  echo "=== $name"
  if ! diff -u --label expected --label actual \
      <(grep -v '^converted_at:' "$expected") <(grep -v '^converted_at:' "$actual"); then
    status=1
  fi
done
exit $status
