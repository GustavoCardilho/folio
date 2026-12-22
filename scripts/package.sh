#!/usr/bin/env bash
# Build and package a Folio release archive for <target-triple> into <out-dir>.
# Usage: scripts/package.sh <target-triple> <out-dir>
#
# Produces:
#   <out-dir>/folio-<version>-x86_64-unknown-linux-gnu.tar.gz   (Linux)
#   <out-dir>/folio-<version>-x86_64-pc-windows-msvc.zip        (Windows)
#
# Layout matches docs/release.md.
set -euo pipefail

usage() {
  echo "usage: $0 <target-triple> <out-dir>" >&2
  exit 2
}

[[ $# -eq 2 ]] || usage
target="$1"
out_dir="$2"

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

version="$(tr -d '[:space:]' < "$root/VERSION")"
[[ -n "$version" ]] || { echo "error: VERSION is empty" >&2; exit 1; }

case "$target" in
  *-linux-*)
    os="linux"
    exe_ext=""
    archive_ext="tar.gz"
    ;;
  *-windows-*)
    os="windows"
    exe_ext=".exe"
    archive_ext="zip"
    ;;
  *)
    echo "error: unsupported target triple: $target" >&2
    exit 1
    ;;
esac

mkdir -p "$out_dir"
out_dir="$(cd "$out_dir" && pwd)"

echo "Building folio CLI ($target, v$version)..."
cargo build --release --locked --target "$target" -p folio-cli

echo "Building folio-app desktop binary ($target, v$version)..."
(
  cd "$root/app"
  bun install --frozen-lockfile
  bun run tauri build --target "$target" --no-bundle --ci -- --locked
)

target_dir="${CARGO_TARGET_DIR:-$root/target}"
bin_dir="$target_dir/$target/release"
cli_bin="$bin_dir/folio${exe_ext}"
app_bin="$bin_dir/folio-app${exe_ext}"

[[ -f "$cli_bin" ]] || { echo "error: missing built CLI binary: $cli_bin" >&2; exit 1; }
[[ -f "$app_bin" ]] || { echo "error: missing built desktop binary: $app_bin" >&2; exit 1; }

tmp_dir="$(mktemp -d)"
trap 'rm -rf "$tmp_dir"' EXIT

pkg_name="folio-${version}"
stage="$tmp_dir/$pkg_name"
mkdir -p "$stage/bin" "$stage/engine" "$stage/share"

printf '%s\n' "$version" > "$stage/VERSION"
cp "$root/LICENSE" "$stage/LICENSE"
cp "$root/README.md" "$stage/README.md"

cp "$cli_bin" "$stage/bin/folio${exe_ext}"
cp "$app_bin" "$stage/bin/folio-app${exe_ext}"
if [[ "$os" == "linux" ]]; then
  chmod 755 "$stage/bin/folio" "$stage/bin/folio-app"
else
  printf '@echo off\r\nsetlocal\r\nset "FOLIO_BIN_NAME=folio-pdf"\r\n"%%~dp0folio.exe" %%*\r\nset "RC=%%ERRORLEVEL%%"\r\nendlocal & exit /b %%RC%%\r\n' \
    > "$stage/bin/folio-pdf.cmd"
fi

cp "$root/python/pyproject.toml" "$stage/engine/pyproject.toml"
cp "$root/python/uv.lock" "$stage/engine/uv.lock"
cp "$root/python/.python-version" "$stage/engine/.python-version"
cp -R "$root/python/src" "$stage/engine/src"
find "$stage/engine/src" -type d -name '__pycache__' -exec rm -rf {} +
find "$stage/engine/src" -type f \( -name '*.pyc' -o -name '*.pyo' \) -delete

cp "$root/app/src-tauri/icons/128x128.png" "$stage/share/folio.png"

if [[ "$os" == "linux" ]]; then
  cat > "$stage/share/folio-pdf.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Folio
Comment=Convert digital PDF articles into Obsidian Markdown notes
Exec=@BIN@
Icon=@ICON@
Terminal=false
Categories=Office;Utility;
StartupWMClass=folio-app
EOF
fi

win_path() {
  if command -v cygpath >/dev/null 2>&1; then
    cygpath -w "$1"
  else
    printf '%s\n' "$1"
  fi
}

archive="$out_dir/folio-${version}-${target}.${archive_ext}"
rm -f "$archive"

echo "Creating $archive..."
if [[ "$archive_ext" == "tar.gz" ]]; then
  tar -czf "$archive" -C "$tmp_dir" "$pkg_name"
else
  if command -v 7z >/dev/null 2>&1; then
    (cd "$tmp_dir" && 7z a -tzip -bso0 -bsp0 "$(win_path "$archive")" "$pkg_name")
  elif command -v powershell.exe >/dev/null 2>&1; then
    powershell.exe -NoProfile -NonInteractive -Command \
      "Compress-Archive -LiteralPath '$(win_path "$stage")' -DestinationPath '$(win_path "$archive")' -Force"
  elif command -v zip >/dev/null 2>&1; then
    (cd "$tmp_dir" && zip -rq "$archive" "$pkg_name")
  else
    echo "error: need 7z, powershell.exe, or zip to create .zip archive" >&2
    exit 1
  fi
fi

echo "Packaged: $archive"
