#!/bin/sh
# End-to-end test suite for install.sh using local fake release archives.
# Uses FOLIO_ARCHIVE, FOLIO_SHA256SUMS, FOLIO_PREFIX, and FOLIO_SKIP_DEPS=1
# inside a temporary HOME so the host environment is never modified.

set -eu

SCRIPT_DIR=$(CDPATH='' cd -- "$(dirname "$0")" && pwd)
REPO_ROOT=$(CDPATH='' cd -- "$SCRIPT_DIR/.." && pwd)
INSTALLER="$REPO_ROOT/install.sh"

ORIG_HOME="${HOME:-}"
WORK_DIR=""
TESTS_RUN=0

cleanup() {
    if [ -n "${WORK_DIR:-}" ] && [ -d "$WORK_DIR" ]; then
        rm -rf "$WORK_DIR"
    fi
}

trap cleanup EXIT
trap 'cleanup; exit 130' INT
trap 'cleanup; exit 143' TERM

fail() {
    printf 'FAIL: %s\n' "$1" >&2
    exit 1
}

pass() {
    TESTS_RUN=$((TESTS_RUN + 1))
    printf 'PASS [%d]: %s\n' "$TESTS_RUN" "$1"
}

assert_eq() {
    _actual="$1"
    _expected="$2"
    _msg="$3"
    if [ "$_actual" != "$_expected" ]; then
        fail "$_msg (expected '$_expected', got '$_actual')"
    fi
}

assert_contains() {
    _haystack="$1"
    _needle="$2"
    _msg="$3"
    case "$_haystack" in
        *"$_needle"*)
            ;;
        *)
            printf -- '--- output ---\n%s\n--------------\n' "$_haystack" >&2
            fail "$_msg (missing substring: '$_needle')"
            ;;
    esac
}

assert_not_contains() {
    _haystack="$1"
    _needle="$2"
    _msg="$3"
    case "$_haystack" in
        *"$_needle"*)
            printf -- '--- output ---\n%s\n--------------\n' "$_haystack" >&2
            fail "$_msg (unexpected substring: '$_needle')"
            ;;
        *)
            ;;
    esac
}

sha256_file() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | awk '{ print $1 }'
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | awk '{ print $1 }'
    else
        fail "Neither sha256sum nor shasum is available"
    fi
}

build_fake_archive() {
    _ver="$1"
    _out_dir="$2"
    _desktop_mode="${3:-new}"
    _stage="$_out_dir/stage-${_ver}"
    _pkg="$_stage/folio-${_ver}"
    _archive="$_out_dir/folio-${_ver}-x86_64-unknown-linux-gnu.tar.gz"

    rm -rf "$_stage"
    mkdir -p "$_pkg/bin" "$_pkg/engine" "$_pkg/share"

    printf '%s\n' "$_ver" > "$_pkg/VERSION"
    cp "$REPO_ROOT/LICENSE" "$_pkg/LICENSE"
    cp "$REPO_ROOT/README.md" "$_pkg/README.md"

    # Dummy CLI matching contract: `folio-pdf --version` prints `folio <version>`
    cat > "$_pkg/bin/folio" <<EOF
#!/bin/sh
if [ "\${1:-}" = "--version" ]; then
    printf 'folio %s\n' "${_ver}"
    exit 0
fi
printf 'folio dummy %s\n' "${_ver}"
EOF
    chmod +x "$_pkg/bin/folio"

    cat > "$_pkg/bin/folio-app" <<EOF
#!/bin/sh
printf 'folio-app dummy %s\n' "${_ver}"
EOF
    chmod +x "$_pkg/bin/folio-app"

    # Real engine copied from python/ (excluding local venv/caches)
    cp "$REPO_ROOT/python/pyproject.toml" "$_pkg/engine/pyproject.toml"
    cp "$REPO_ROOT/python/uv.lock" "$_pkg/engine/uv.lock"
    if [ -f "$REPO_ROOT/python/.python-version" ]; then
        cp "$REPO_ROOT/python/.python-version" "$_pkg/engine/.python-version"
    fi
    cp -R "$REPO_ROOT/python/src" "$_pkg/engine/src"
    find "$_pkg/engine/src" -name '__pycache__' -type d -exec rm -rf {} + 2>/dev/null || true

    # Icon and desktop template with @BIN@ / @ICON@ placeholders
    if [ -f "$REPO_ROOT/app/src-tauri/icons/128x128.png" ]; then
        cp "$REPO_ROOT/app/src-tauri/icons/128x128.png" "$_pkg/share/folio.png"
    else
        printf 'PNG' > "$_pkg/share/folio.png"
    fi

    if [ "$_desktop_mode" = "legacy" ]; then
        _tpl_name="folio.desktop"
    else
        _tpl_name="folio-pdf.desktop"
    fi

    cat > "$_pkg/share/$_tpl_name" <<'EOF'
[Desktop Entry]
Type=Application
Name=Folio
Comment=Convert PDF articles to Obsidian Markdown
Exec=@BIN@
Icon=@ICON@
Terminal=false
Categories=Office;Utility;
EOF

    tar -czf "$_archive" -C "$_stage" "folio-${_ver}"
    rm -rf "$_stage"
}

main() {
    [ -f "$INSTALLER" ] || fail "install.sh not found at $INSTALLER"

    WORK_DIR=$(mktemp -d "${TMPDIR:-/tmp}/folio-test-install.XXXXXX")
    ARCHIVES_DIR="$WORK_DIR/archives"
    TEST_HOME="$WORK_DIR/home"
    PREFIX="$TEST_HOME/folio-prefix"
    XDG_CFG="$TEST_HOME/.config"
    XDG_DAT="$TEST_HOME/.local/share"
    VAULT_DIR="$TEST_HOME/ObsidianVault"

    mkdir -p "$ARCHIVES_DIR" "$TEST_HOME" "$VAULT_DIR"
    printf '# Important note\n' > "$VAULT_DIR/note.md"

    # Preserve uv cache/python installs from real HOME so uv sync stays fast and clean
    if [ -n "$ORIG_HOME" ]; then
        if [ -z "${UV_CACHE_DIR:-}" ] && [ -d "$ORIG_HOME/.cache/uv" ]; then
            UV_CACHE_DIR="$ORIG_HOME/.cache/uv"
            export UV_CACHE_DIR
        fi
        if [ -z "${UV_PYTHON_INSTALL_DIR:-}" ] && [ -d "$ORIG_HOME/.local/share/uv/python" ]; then
            UV_PYTHON_INSTALL_DIR="$ORIG_HOME/.local/share/uv/python"
            export UV_PYTHON_INSTALL_DIR
        fi
    fi

    # Build two fake releases:
    # - 0.2.0 with legacy share/folio.desktop (matches 0.3.0 and older archives)
    # - 0.10.0 with new share/folio-pdf.desktop (tests SemVer vs string compare too)
    build_fake_archive "0.2.0" "$ARCHIVES_DIR" "legacy"
    build_fake_archive "0.10.0" "$ARCHIVES_DIR" "new"

    ARCHIVE_V1="$ARCHIVES_DIR/folio-0.2.0-x86_64-unknown-linux-gnu.tar.gz"
    ARCHIVE_V2="$ARCHIVES_DIR/folio-0.10.0-x86_64-unknown-linux-gnu.tar.gz"
    SUMS_FILE="$ARCHIVES_DIR/SHA256SUMS"
    BAD_SUMS_FILE="$ARCHIVES_DIR/SHA256SUMS.bad"

    _h1=$(sha256_file "$ARCHIVE_V1")
    _h2=$(sha256_file "$ARCHIVE_V2")
    printf '%s  %s\n' "$_h1" "$(basename "$ARCHIVE_V1")" > "$SUMS_FILE"
    printf '%s  %s\n' "$_h2" "$(basename "$ARCHIVE_V2")" >> "$SUMS_FILE"
    printf '0000000000000000000000000000000000000000000000000000000000000000  %s\n' \
        "$(basename "$ARCHIVE_V1")" > "$BAD_SUMS_FILE"

    # Test 1: --help
    _out=$(HOME="$TEST_HOME" sh "$INSTALLER" --help 2>&1)
    assert_contains "$_out" "install" "--help should list install"
    assert_contains "$_out" "update" "--help should list update"
    assert_contains "$_out" "uninstall" "--help should list uninstall"
    assert_contains "$_out" "doctor" "--help should list doctor"
    pass "--help prints usage"

    # Test 2: bad SHA256SUMS fails and leaves prefix untouched
    _rc=0
    _out=$(HOME="$TEST_HOME" XDG_CONFIG_HOME="$XDG_CFG" XDG_DATA_HOME="$XDG_DAT" \
        FOLIO_PREFIX="$PREFIX" FOLIO_ARCHIVE="$ARCHIVE_V1" FOLIO_SHA256SUMS="$BAD_SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" --yes 2>&1) || _rc=$?
    if [ "$_rc" -eq 0 ]; then
        fail "install with bad SHA256SUMS should have failed"
    fi
    assert_contains "$_out" "SHA-256 verification failed" "bad checksum error message"
    [ ! -e "$PREFIX" ] || fail "prefix should not exist after failed checksum"
    pass "bad SHA256SUMS rejected before modifying prefix"

    # Test 3: install v0.2.0 via piped stdin (simulating curl ... | sh -s -- --yes)
    _out=$(HOME="$TEST_HOME" XDG_CONFIG_HOME="$XDG_CFG" XDG_DATA_HOME="$XDG_DAT" \
        FOLIO_PREFIX="$PREFIX" FOLIO_ARCHIVE="$ARCHIVE_V1" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh -s -- --yes < "$INSTALLER" 2>&1)
    assert_contains "$_out" "Verified SHA-256 checksum" "install verified checksum"
    assert_contains "$_out" "is not on your PATH" "install warns when bin dir not on PATH"

    [ -L "$PREFIX/current" ] || fail "current should be a symlink"
    assert_eq "$(readlink "$PREFIX/current")" "versions/0.2.0" "current symlink target"
    assert_eq "$(tr -d '[:space:]' < "$PREFIX/current/VERSION")" "0.2.0" "installed VERSION"
    [ -L "$PREFIX/bin/folio-pdf" ] || fail "bin/folio-pdf symlink missing"
    [ ! -e "$PREFIX/bin/folio" ] && [ ! -L "$PREFIX/bin/folio" ] || fail "bin/folio must not be created"
    [ -L "$PREFIX/bin/folio-app" ] || fail "bin/folio-app symlink missing"
    assert_eq "$("$PREFIX/bin/folio-pdf" --version)" "folio 0.2.0" "folio-pdf --version output"
    [ -f "$PREFIX/current/engine/pyproject.toml" ] || fail "engine/pyproject.toml missing"
    [ -f "$PREFIX/current/engine/uv.lock" ] || fail "engine/uv.lock missing"

    if command -v uv >/dev/null 2>&1; then
        [ -d "$PREFIX/current/engine/.venv" ] || fail "engine/.venv should be synced when uv is present"
    fi

    [ -f "$PREFIX/applications/folio-pdf.desktop" ] || fail "folio-pdf.desktop entry missing"
    [ ! -e "$PREFIX/applications/folio.desktop" ] || fail "legacy folio.desktop must not be created"
    _desktop=$(cat "$PREFIX/applications/folio-pdf.desktop")
    assert_not_contains "$_desktop" "@BIN@" "desktop entry still has @BIN@"
    assert_not_contains "$_desktop" "@ICON@" "desktop entry still has @ICON@"
    assert_contains "$_desktop" "Name=Folio" "desktop Name stays Folio"
    assert_contains "$_desktop" "Exec=$PREFIX/current/bin/folio-app" "desktop Exec path"
    assert_contains "$_desktop" "Icon=$PREFIX/current/share/folio.png" "desktop Icon path"
    pass "piped install v0.2.0 (legacy archive) creates folio-pdf layout, desktop entry and engine venv"

    # Test 4: install same version without --force is a no-op
    _out=$(HOME="$TEST_HOME" XDG_CONFIG_HOME="$XDG_CFG" XDG_DATA_HOME="$XDG_DAT" \
        FOLIO_PREFIX="$PREFIX" FOLIO_ARCHIVE="$ARCHIVE_V1" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" --yes 2>&1)
    assert_contains "$_out" "already installed" "same-version install should say already installed"
    assert_contains "$_out" "--force" "same-version install should mention --force"
    pass "install of same version without --force skips reinstall"

    # Test 5: install same version with --force reinstalls cleanly
    _out=$(HOME="$TEST_HOME" XDG_CONFIG_HOME="$XDG_CFG" XDG_DATA_HOME="$XDG_DAT" \
        FOLIO_PREFIX="$PREFIX" FOLIO_ARCHIVE="$ARCHIVE_V1" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" install --force --yes 2>&1)
    assert_contains "$_out" "Folio 0.2.0 installed" "force reinstall message"
    assert_eq "$(readlink "$PREFIX/current")" "versions/0.2.0" "current symlink after --force"
    _ver_count=$(find "$PREFIX/versions" -mindepth 1 -maxdepth 1 | wc -l | tr -d '[:space:]')
    assert_eq "$_ver_count" "1" "no leftover version/staging dirs after --force"
    pass "install --force reinstalls cleanly with no leftover dirs"

    # Test 6: doctor (with config + vault + bin dir on PATH)
    mkdir -p "$XDG_CFG/folio"
    printf 'vault = "%s"\nfolder = "Articles"\n' "$VAULT_DIR" > "$XDG_CFG/folio/config.toml"
    _out=$(HOME="$TEST_HOME" XDG_CONFIG_HOME="$XDG_CFG" XDG_DATA_HOME="$XDG_DAT" \
        PATH="$PREFIX/bin:$PATH" FOLIO_PREFIX="$PREFIX" FOLIO_SKIP_DEPS=1 \
        sh "$INSTALLER" doctor 2>&1)
    assert_contains "$_out" "Installed version: 0.2.0" "doctor reports installed version"
    assert_contains "$_out" "CLI symlink: $PREFIX/bin/folio-pdf" "doctor reports folio-pdf symlink"
    assert_contains "$_out" "Command on PATH: folio-pdf -> $PREFIX/bin/folio-pdf" "doctor verifies folio-pdf on PATH"
    assert_contains "$_out" "Latest version:" "doctor reports latest version"
    assert_contains "$_out" "uv:" "doctor reports uv"
    assert_contains "$_out" "Engine venv: present" "doctor reports engine venv"
    assert_contains "$_out" "WebKitGTK 4.1:" "doctor reports WebKitGTK"
    assert_contains "$_out" "PATH: $PREFIX/bin is on PATH" "doctor reports PATH status"
    assert_contains "$_out" "vault: $VAULT_DIR" "doctor reports config vault"
    pass "doctor reports all fields and succeeds on healthy install"

    # Test 6b: doctor warns when folio-pdf on PATH is not ours
    _shadow_dir="$WORK_DIR/shadow-bin"
    mkdir -p "$_shadow_dir"
    printf '#!/bin/sh\necho foreign-folio-pdf\n' > "$_shadow_dir/folio-pdf"
    chmod +x "$_shadow_dir/folio-pdf"
    _out=$(HOME="$TEST_HOME" XDG_CONFIG_HOME="$XDG_CFG" XDG_DATA_HOME="$XDG_DAT" \
        PATH="$_shadow_dir:$PREFIX/bin:$PATH" FOLIO_PREFIX="$PREFIX" FOLIO_SKIP_DEPS=1 \
        sh "$INSTALLER" doctor 2>&1)
    assert_contains "$_out" "folio-pdf resolves to $_shadow_dir/folio-pdf, which is not this Folio installation" \
        "doctor should warn when folio-pdf on PATH is not ours"
    pass "doctor warns when folio-pdf on PATH is shadowed by a foreign command"

    # Test 7: update with same version 0.2.0 says already up to date
    _out=$(HOME="$TEST_HOME" XDG_CONFIG_HOME="$XDG_CFG" XDG_DATA_HOME="$XDG_DAT" \
        FOLIO_PREFIX="$PREFIX" FOLIO_ARCHIVE="$ARCHIVE_V1" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" update --yes 2>&1)
    assert_contains "$_out" "already up to date" "update with same version"
    assert_eq "$("$PREFIX/bin/folio-pdf" --version)" "folio 0.2.0" "version unchanged after same-version update"
    pass "update with same version says already up to date"

    # Test 8: update to 0.10.0 (SemVer 0.10.0 > 0.2.0, unlike string compare!)
    _out=$(HOME="$TEST_HOME" XDG_CONFIG_HOME="$XDG_CFG" XDG_DATA_HOME="$XDG_DAT" \
        FOLIO_PREFIX="$PREFIX" FOLIO_ARCHIVE="$ARCHIVE_V2" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh -s -- update --yes < "$INSTALLER" 2>&1)
    assert_contains "$_out" "Updated Folio from 0.2.0 to 0.10.0" "update success message"
    assert_eq "$(readlink "$PREFIX/current")" "versions/0.10.0" "current symlink updated to 0.10.0"
    assert_eq "$("$PREFIX/bin/folio-pdf" --version)" "folio 0.10.0" "folio-pdf --version after update"
    [ ! -e "$PREFIX/bin/folio" ] && [ ! -L "$PREFIX/bin/folio" ] || fail "bin/folio must not be created on update"
    [ -f "$PREFIX/applications/folio-pdf.desktop" ] || fail "folio-pdf.desktop missing after update"
    [ ! -e "$PREFIX/versions/0.2.0" ] || fail "older version 0.2.0 should be pruned after successful update"
    [ -d "$PREFIX/versions/0.10.0" ] || fail "new version 0.10.0 directory missing"
    if command -v uv >/dev/null 2>&1; then
        [ -d "$PREFIX/current/engine/.venv" ] || fail "engine/.venv missing after update"
    fi
    pass "piped update 0.2.0 -> 0.10.0 (SemVer) replaces current and prunes 0.2.0"

    # Test 9: update with older archive 0.2.0 does not downgrade
    _out=$(HOME="$TEST_HOME" XDG_CONFIG_HOME="$XDG_CFG" XDG_DATA_HOME="$XDG_DAT" \
        FOLIO_PREFIX="$PREFIX" FOLIO_ARCHIVE="$ARCHIVE_V1" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" update --yes 2>&1)
    assert_contains "$_out" "already up to date" "older archive should be treated as up to date"
    assert_eq "$("$PREFIX/bin/folio-pdf" --version)" "folio 0.10.0" "version must remain 0.10.0"
    pass "update with older version 0.2.0 does not downgrade 0.10.0"

    # Test 10: FOLIO_ARCHIVE without FOLIO_SHA256SUMS warns and succeeds
    _out=$(HOME="$TEST_HOME" XDG_CONFIG_HOME="$XDG_CFG" XDG_DATA_HOME="$XDG_DAT" \
        FOLIO_PREFIX="$PREFIX" FOLIO_ARCHIVE="$ARCHIVE_V2" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" install --force --yes 2>&1)
    assert_contains "$_out" "skipping checksum verification" "missing FOLIO_SHA256SUMS should warn"
    pass "FOLIO_ARCHIVE without FOLIO_SHA256SUMS warns and installs"

    # Test 11: uninstall (without --purge) removes files, keeps config and vault
    _out=$(HOME="$TEST_HOME" XDG_CONFIG_HOME="$XDG_CFG" XDG_DATA_HOME="$XDG_DAT" \
        FOLIO_PREFIX="$PREFIX" FOLIO_SKIP_DEPS=1 sh "$INSTALLER" uninstall --yes 2>&1)
    assert_contains "$_out" "Folio uninstalled" "uninstall message"
    [ ! -e "$PREFIX" ] || fail "prefix should be removed by uninstall when empty"
    [ ! -L "$PREFIX/bin/folio-pdf" ] || fail "bin/folio-pdf symlink should be removed"
    [ ! -e "$PREFIX/applications/folio-pdf.desktop" ] || fail "desktop entry should be removed"
    [ -f "$XDG_CFG/folio/config.toml" ] || fail "config.toml must be preserved without --purge"
    [ -f "$VAULT_DIR/note.md" ] || fail "vault must never be touched"
    pass "uninstall removes installation while keeping config and vault"

    # Test 12: doctor fails (non-zero) when Folio is not installed
    _rc=0
    _out=$(HOME="$TEST_HOME" XDG_CONFIG_HOME="$XDG_CFG" XDG_DATA_HOME="$XDG_DAT" \
        FOLIO_PREFIX="$PREFIX" FOLIO_SKIP_DEPS=1 sh "$INSTALLER" doctor 2>&1) || _rc=$?
    if [ "$_rc" -eq 0 ]; then
        fail "doctor should exit non-zero when Folio is not installed"
    fi
    assert_contains "$_out" "not installed" "doctor should report not installed"
    pass "doctor exits non-zero when Folio is missing"

    # Test 13: update fails cleanly when Folio is not installed
    _rc=0
    _out=$(HOME="$TEST_HOME" XDG_CONFIG_HOME="$XDG_CFG" XDG_DATA_HOME="$XDG_DAT" \
        FOLIO_PREFIX="$PREFIX" FOLIO_ARCHIVE="$ARCHIVE_V2" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" update --yes 2>&1) || _rc=$?
    if [ "$_rc" -eq 0 ]; then
        fail "update should fail when Folio is not installed"
    fi
    assert_contains "$_out" "not installed" "update when not installed message"
    pass "update exits non-zero with guidance when Folio is not installed"

    # Test 14: reinstall then uninstall --purge removes config.toml and empty dir, still never touches vault
    HOME="$TEST_HOME" XDG_CONFIG_HOME="$XDG_CFG" XDG_DATA_HOME="$XDG_DAT" \
        FOLIO_PREFIX="$PREFIX" FOLIO_ARCHIVE="$ARCHIVE_V2" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" --yes >/dev/null 2>&1
    _out=$(HOME="$TEST_HOME" XDG_CONFIG_HOME="$XDG_CFG" XDG_DATA_HOME="$XDG_DAT" \
        FOLIO_PREFIX="$PREFIX" FOLIO_SKIP_DEPS=1 sh "$INSTALLER" uninstall --purge --yes 2>&1)
    assert_contains "$_out" "Removed config file" "purge should report removing config file"
    assert_contains "$_out" "Removed empty config directory" "purge should remove empty config dir"
    [ ! -e "$PREFIX" ] || fail "prefix should be removed by uninstall --purge"
    [ ! -e "$XDG_CFG/folio" ] || fail "empty config dir should be removed by uninstall --purge"
    [ -f "$VAULT_DIR/note.md" ] || fail "vault must never be touched even with --purge"
    pass "uninstall --purge removes config.toml and empty config dir, never touches vault"

    # Test 15: default XDG layout (without FOLIO_PREFIX) + uninstall preserves bystander files
    mkdir -p "$TEST_HOME/.local/bin"
    printf '#!/bin/sh\necho bystander\n' > "$TEST_HOME/.local/bin/other-tool"
    chmod +x "$TEST_HOME/.local/bin/other-tool"
    HOME="$TEST_HOME" XDG_CONFIG_HOME="$XDG_CFG" XDG_DATA_HOME="$XDG_DAT" \
        FOLIO_ARCHIVE="$ARCHIVE_V1" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" --yes >/dev/null 2>&1
    [ -L "$XDG_DAT/folio/current" ] || fail "default XDG current symlink missing"
    [ -L "$TEST_HOME/.local/bin/folio-pdf" ] || fail "default ~/.local/bin/folio-pdf symlink missing"
    [ ! -e "$TEST_HOME/.local/bin/folio" ] && [ ! -L "$TEST_HOME/.local/bin/folio" ] || fail "default ~/.local/bin/folio must not be created"
    [ -L "$TEST_HOME/.local/bin/folio-app" ] || fail "default ~/.local/bin/folio-app symlink missing"
    [ -f "$XDG_DAT/applications/folio-pdf.desktop" ] || fail "default folio-pdf.desktop missing"
    [ ! -e "$XDG_DAT/applications/folio.desktop" ] || fail "default folio.desktop must not be created"
    HOME="$TEST_HOME" XDG_CONFIG_HOME="$XDG_CFG" XDG_DATA_HOME="$XDG_DAT" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" uninstall --yes >/dev/null 2>&1
    [ ! -e "$XDG_DAT/folio" ] || fail "default XDG folio root should be removed when empty"
    [ ! -L "$TEST_HOME/.local/bin/folio-pdf" ] || fail "default ~/.local/bin/folio-pdf should be removed"
    [ ! -L "$TEST_HOME/.local/bin/folio-app" ] || fail "default ~/.local/bin/folio-app should be removed"
    [ ! -e "$XDG_DAT/applications/folio-pdf.desktop" ] || fail "default folio-pdf.desktop should be removed"
    [ -x "$TEST_HOME/.local/bin/other-tool" ] || fail "bystander file in ~/.local/bin must not be touched"
    pass "default XDG layout installs and uninstalls without touching bystander files"

    # Test 16: update from an old layout removes our legacy folio symlink and folio.desktop
    _mig_home="$WORK_DIR/home-migrate"
    _mig_cfg="$_mig_home/.config"
    _mig_dat="$_mig_home/.local/share"
    mkdir -p "$_mig_home/.local/bin" "$_mig_dat/applications"
    HOME="$_mig_home" XDG_CONFIG_HOME="$_mig_cfg" XDG_DATA_HOME="$_mig_dat" \
        FOLIO_ARCHIVE="$ARCHIVE_V1" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" --yes >/dev/null 2>&1
    # Simulate an older (<= 0.3.0) installed layout
    rm -f "$_mig_home/.local/bin/folio-pdf" "$_mig_dat/applications/folio-pdf.desktop"
    ln -sfn "$_mig_dat/folio/current/bin/folio" "$_mig_home/.local/bin/folio"
    cat > "$_mig_dat/applications/folio.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Folio
Exec=$_mig_dat/folio/current/bin/folio-app
Icon=$_mig_dat/folio/current/share/folio.png
EOF
    _out=$(HOME="$_mig_home" XDG_CONFIG_HOME="$_mig_cfg" XDG_DATA_HOME="$_mig_dat" \
        FOLIO_ARCHIVE="$ARCHIVE_V2" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" update --yes 2>&1)
    assert_contains "$_out" "Removed legacy symlink $_mig_home/.local/bin/folio" "update removes our legacy folio symlink"
    assert_contains "$_out" "Removed legacy desktop entry $_mig_dat/applications/folio.desktop" "update removes our legacy folio.desktop"
    [ ! -e "$_mig_home/.local/bin/folio" ] && [ ! -L "$_mig_home/.local/bin/folio" ] || fail "legacy folio symlink should be gone after update"
    [ ! -e "$_mig_dat/applications/folio.desktop" ] || fail "legacy folio.desktop should be gone after update"
    [ -L "$_mig_home/.local/bin/folio-pdf" ] || fail "folio-pdf symlink should exist after update"
    [ -f "$_mig_dat/applications/folio-pdf.desktop" ] || fail "folio-pdf.desktop should exist after update"
    assert_eq "$("$_mig_home/.local/bin/folio-pdf" --version)" "folio 0.10.0" "updated folio-pdf version"
    pass "update from old layout migrates to folio-pdf and removes our legacy folio entries"

    # Test 16b: direct uninstall from old layout also removes our legacy folio entries
    rm -f "$_mig_home/.local/bin/folio-pdf" "$_mig_dat/applications/folio-pdf.desktop"
    ln -sfn "$_mig_dat/folio/current/bin/folio" "$_mig_home/.local/bin/folio"
    cat > "$_mig_dat/applications/folio.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Folio
Exec=$_mig_dat/folio/current/bin/folio-app
Icon=$_mig_dat/folio/current/share/folio.png
EOF
    HOME="$_mig_home" XDG_CONFIG_HOME="$_mig_cfg" XDG_DATA_HOME="$_mig_dat" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" uninstall --yes >/dev/null 2>&1
    [ ! -e "$_mig_home/.local/bin/folio" ] && [ ! -L "$_mig_home/.local/bin/folio" ] || fail "legacy folio symlink should be removed on direct uninstall"
    [ ! -e "$_mig_dat/applications/folio.desktop" ] || fail "legacy folio.desktop should be removed on direct uninstall"
    [ ! -e "$_mig_dat/folio" ] || fail "empty folio root should be removed on direct uninstall"
    pass "direct uninstall from old layout removes our legacy folio entries"

    # Test 17: foreign folio symlink, foreign folio.desktop, foreign install-root file,
    # and foreign config file survive install, update, doctor and uninstall --purge
    _coex_home="$WORK_DIR/home-coexist-symlink"
    _coex_cfg="$_coex_home/.config"
    _coex_dat="$_coex_home/.local/share"
    _foreign_dir="$WORK_DIR/foreign-fm"
    mkdir -p "$_coex_home/.local/bin" "$_coex_dat/applications" "$_coex_dat/folio" "$_coex_cfg/folio" "$_foreign_dir"

    printf '#!/bin/sh\necho omarchy-folio-file-manager\n' > "$_foreign_dir/folio"
    chmod +x "$_foreign_dir/folio"
    ln -sfn "$_foreign_dir/folio" "$_coex_home/.local/bin/folio"

    cat > "$_coex_dat/applications/folio.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Folio
Exec=$_foreign_dir/folio %u
MimeType=inode/directory;
EOF
    _orig_foreign_desktop=$(cat "$_coex_dat/applications/folio.desktop")
    printf 'theme = "omarchy"\n' > "$_coex_cfg/folio/folio.conf"
    printf 'vault = "%s"\n' "$VAULT_DIR" > "$_coex_cfg/folio/config.toml"
    printf 'foreign-data\n' > "$_coex_dat/folio/fm-state.db"

    # Install v0.2.0
    HOME="$_coex_home" XDG_CONFIG_HOME="$_coex_cfg" XDG_DATA_HOME="$_coex_dat" \
        FOLIO_ARCHIVE="$ARCHIVE_V1" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" --yes >/dev/null 2>&1
    assert_eq "$(readlink "$_coex_home/.local/bin/folio")" "$_foreign_dir/folio" "foreign folio symlink survives install"
    assert_eq "$(cat "$_coex_dat/applications/folio.desktop")" "$_orig_foreign_desktop" "foreign folio.desktop survives install"
    [ -L "$_coex_home/.local/bin/folio-pdf" ] || fail "folio-pdf symlink should be installed alongside foreign folio"
    [ -f "$_coex_dat/applications/folio-pdf.desktop" ] || fail "folio-pdf.desktop should be installed alongside foreign folio.desktop"

    # Update to v0.10.0
    HOME="$_coex_home" XDG_CONFIG_HOME="$_coex_cfg" XDG_DATA_HOME="$_coex_dat" \
        FOLIO_ARCHIVE="$ARCHIVE_V2" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" update --yes >/dev/null 2>&1
    assert_eq "$(readlink "$_coex_home/.local/bin/folio")" "$_foreign_dir/folio" "foreign folio symlink survives update"
    assert_eq "$(cat "$_coex_dat/applications/folio.desktop")" "$_orig_foreign_desktop" "foreign folio.desktop survives update"

    # Doctor
    _out=$(HOME="$_coex_home" XDG_CONFIG_HOME="$_coex_cfg" XDG_DATA_HOME="$_coex_dat" \
        PATH="$_coex_home/.local/bin:$PATH" FOLIO_SKIP_DEPS=1 sh "$INSTALLER" doctor 2>&1)
    assert_contains "$_out" "Command on PATH: folio-pdf -> $_coex_home/.local/bin/folio-pdf" "doctor succeeds alongside foreign folio"

    # Uninstall --purge
    _out=$(HOME="$_coex_home" XDG_CONFIG_HOME="$_coex_cfg" XDG_DATA_HOME="$_coex_dat" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" uninstall --purge --yes 2>&1)
    assert_eq "$(readlink "$_coex_home/.local/bin/folio")" "$_foreign_dir/folio" "foreign folio symlink survives uninstall --purge"
    assert_eq "$(cat "$_coex_dat/applications/folio.desktop")" "$_orig_foreign_desktop" "foreign folio.desktop survives uninstall --purge"
    [ ! -L "$_coex_home/.local/bin/folio-pdf" ] || fail "our folio-pdf symlink should be removed"
    [ ! -e "$_coex_dat/applications/folio-pdf.desktop" ] || fail "our folio-pdf.desktop should be removed"
    [ ! -e "$_coex_dat/folio/current" ] && [ ! -L "$_coex_dat/folio/current" ] || fail "our current symlink should be removed"
    [ ! -e "$_coex_dat/folio/versions" ] || fail "our versions dir should be removed"
    [ -f "$_coex_dat/folio/fm-state.db" ] || fail "foreign file in install root must survive uninstall --purge"
    [ ! -e "$_coex_cfg/folio/config.toml" ] || fail "our config.toml should be removed on --purge"
    [ -f "$_coex_cfg/folio/folio.conf" ] || fail "foreign folio.conf in config folder must survive --purge"
    assert_eq "$(cat "$_coex_cfg/folio/folio.conf")" 'theme = "omarchy"' "foreign folio.conf content preserved"
    pass "foreign folio symlink, folio.desktop, install-root file and folio.conf survive install, update and uninstall --purge"

    # Test 18: foreign folio regular binary survives install, update and uninstall --purge
    _bin_home="$WORK_DIR/home-coexist-binary"
    _bin_cfg="$_bin_home/.config"
    _bin_dat="$_bin_home/.local/share"
    mkdir -p "$_bin_home/.local/bin" "$_bin_dat/applications"
    printf '#!/bin/sh\necho foreign-folio-binary\n' > "$_bin_home/.local/bin/folio"
    chmod +x "$_bin_home/.local/bin/folio"

    HOME="$_bin_home" XDG_CONFIG_HOME="$_bin_cfg" XDG_DATA_HOME="$_bin_dat" \
        FOLIO_ARCHIVE="$ARCHIVE_V1" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" --yes >/dev/null 2>&1
    [ -f "$_bin_home/.local/bin/folio" ] && [ ! -L "$_bin_home/.local/bin/folio" ] || fail "foreign folio binary must survive install"
    assert_eq "$("$_bin_home/.local/bin/folio")" "foreign-folio-binary" "foreign folio binary output after install"

    HOME="$_bin_home" XDG_CONFIG_HOME="$_bin_cfg" XDG_DATA_HOME="$_bin_dat" \
        FOLIO_ARCHIVE="$ARCHIVE_V2" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" update --yes >/dev/null 2>&1
    [ -f "$_bin_home/.local/bin/folio" ] && [ ! -L "$_bin_home/.local/bin/folio" ] || fail "foreign folio binary must survive update"
    assert_eq "$("$_bin_home/.local/bin/folio")" "foreign-folio-binary" "foreign folio binary output after update"

    HOME="$_bin_home" XDG_CONFIG_HOME="$_bin_cfg" XDG_DATA_HOME="$_bin_dat" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" uninstall --purge --yes >/dev/null 2>&1
    [ -f "$_bin_home/.local/bin/folio" ] && [ ! -L "$_bin_home/.local/bin/folio" ] || fail "foreign folio binary must survive uninstall --purge"
    assert_eq "$("$_bin_home/.local/bin/folio")" "foreign-folio-binary" "foreign folio binary output after uninstall --purge"
    pass "foreign folio regular binary survives install, update and uninstall --purge"

    printf '\nAll %d tests passed.\n' "$TESTS_RUN"
}

main "$@"
