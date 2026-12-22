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

    # Test 6c (Review 2 #4): doctor does NOT warn when a PATH symlink resolves to ours
    _alias_dir="$WORK_DIR/alias-bin"
    mkdir -p "$_alias_dir"
    ln -sfn "$PREFIX/bin/folio-pdf" "$_alias_dir/folio-pdf"
    _out=$(HOME="$TEST_HOME" XDG_CONFIG_HOME="$XDG_CFG" XDG_DATA_HOME="$XDG_DAT" \
        PATH="$_alias_dir:$PREFIX/bin:$PATH" FOLIO_PREFIX="$PREFIX" FOLIO_SKIP_DEPS=1 \
        sh "$INSTALLER" doctor 2>&1)
    assert_contains "$_out" "Command on PATH: folio-pdf -> $_alias_dir/folio-pdf" \
        "doctor recognizes symlink on PATH that resolves to ours"
    assert_not_contains "$_out" "is not this Folio installation" \
        "doctor must not falsely warn when PATH symlink resolves to ours"
    pass "doctor accepts a PATH folio-pdf symlink that resolves to our installation"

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

    # Test 19 (Finding 1): foreign folio-pdf (file, symlink, directory) refuses install with nothing modified
    for _kind in file symlink dir; do
        _f1_home="$WORK_DIR/home-f1-cli-${_kind}"
        _f1_cfg="$_f1_home/.config"
        _f1_dat="$_f1_home/.local/share"
        mkdir -p "$_f1_home/.local/bin" "$_f1_dat/applications"
        case "$_kind" in
            file)
                printf '#!/bin/sh\necho foreign-cli\n' > "$_f1_home/.local/bin/folio-pdf"
                chmod +x "$_f1_home/.local/bin/folio-pdf"
                ;;
            symlink)
                ln -sfn "/bin/true" "$_f1_home/.local/bin/folio-pdf"
                ;;
            dir)
                mkdir -p "$_f1_home/.local/bin/folio-pdf"
                printf 'keep\n' > "$_f1_home/.local/bin/folio-pdf/keep.txt"
                ;;
        esac
        _rc=0
        _out=$(HOME="$_f1_home" XDG_CONFIG_HOME="$_f1_cfg" XDG_DATA_HOME="$_f1_dat" \
            FOLIO_ARCHIVE="$ARCHIVE_V2" FOLIO_SHA256SUMS="$SUMS_FILE" \
            FOLIO_SKIP_DEPS=1 sh "$INSTALLER" --yes 2>&1) || _rc=$?
        if [ "$_rc" -eq 0 ]; then
            fail "install should refuse foreign folio-pdf ($_kind)"
        fi
        assert_contains "$_out" "Refusing to overwrite foreign" "refusal message for foreign folio-pdf ($_kind)"
        [ ! -e "$_f1_dat/folio/current" ] && [ ! -L "$_f1_dat/folio/current" ] || fail "current must not be created on refusal ($_kind)"
        [ ! -e "$_f1_dat/folio/versions" ] || fail "versions must not be created on refusal ($_kind)"
        [ ! -e "$_f1_home/.local/bin/folio-app" ] || fail "folio-app must not be created on refusal ($_kind)"
        [ ! -e "$_f1_dat/applications/folio-pdf.desktop" ] || fail "folio-pdf.desktop must not be created on refusal ($_kind)"
        case "$_kind" in
            file)    assert_eq "$("$_f1_home/.local/bin/folio-pdf")" "foreign-cli" "foreign folio-pdf file untouched" ;;
            symlink) assert_eq "$(readlink "$_f1_home/.local/bin/folio-pdf")" "/bin/true" "foreign folio-pdf symlink untouched" ;;
            dir)     [ -f "$_f1_home/.local/bin/folio-pdf/keep.txt" ] && [ ! -e "$_f1_home/.local/bin/folio-pdf/folio" ] || fail "foreign folio-pdf dir untouched" ;;
        esac
    done
    pass "foreign folio-pdf (file, symlink, dir) refuses install without modifying anything"

    # Test 20 (Finding 1): foreign folio-app and folio-pdf.desktop (file, symlink, dir) are skipped with warning
    for _kind in file symlink dir; do
        _f1a_home="$WORK_DIR/home-f1-app-${_kind}"
        _f1a_cfg="$_f1a_home/.config"
        _f1a_dat="$_f1a_home/.local/share"
        mkdir -p "$_f1a_home/.local/bin" "$_f1a_dat/applications"
        case "$_kind" in
            file)
                printf '#!/bin/sh\necho foreign-app\n' > "$_f1a_home/.local/bin/folio-app"
                chmod +x "$_f1a_home/.local/bin/folio-app"
                printf '[Desktop Entry]\nName=Other\nExec=/opt/other %%f\n' > "$_f1a_dat/applications/folio-pdf.desktop"
                ;;
            symlink)
                ln -sfn "/bin/true" "$_f1a_home/.local/bin/folio-app"
                ln -sfn "/dev/null" "$_f1a_dat/applications/folio-pdf.desktop"
                ;;
            dir)
                mkdir -p "$_f1a_home/.local/bin/folio-app" "$_f1a_dat/applications/folio-pdf.desktop"
                printf 'keep\n' > "$_f1a_home/.local/bin/folio-app/keep.txt"
                printf 'keep\n' > "$_f1a_dat/applications/folio-pdf.desktop/keep.txt"
                ;;
        esac
        _out=$(HOME="$_f1a_home" XDG_CONFIG_HOME="$_f1a_cfg" XDG_DATA_HOME="$_f1a_dat" \
            FOLIO_ARCHIVE="$ARCHIVE_V2" FOLIO_SHA256SUMS="$SUMS_FILE" \
            FOLIO_SKIP_DEPS=1 sh "$INSTALLER" --yes 2>&1)
        assert_contains "$_out" "Skipping $_f1a_home/.local/bin/folio-app" "foreign folio-app warned and skipped ($_kind)"
        assert_contains "$_out" "Skipping $_f1a_dat/applications/folio-pdf.desktop" "foreign folio-pdf.desktop warned and skipped ($_kind)"
        [ -L "$_f1a_home/.local/bin/folio-pdf" ] || fail "folio-pdf should still be installed ($_kind)"
        HOME="$_f1a_home" XDG_CONFIG_HOME="$_f1a_cfg" XDG_DATA_HOME="$_f1a_dat" \
            FOLIO_SKIP_DEPS=1 sh "$INSTALLER" uninstall --yes >/dev/null 2>&1
        case "$_kind" in
            file)
                assert_eq "$("$_f1a_home/.local/bin/folio-app")" "foreign-app" "foreign folio-app file survives install+uninstall"
                assert_contains "$(cat "$_f1a_dat/applications/folio-pdf.desktop")" "Exec=/opt/other" "foreign desktop file survives install+uninstall"
                ;;
            symlink)
                assert_eq "$(readlink "$_f1a_home/.local/bin/folio-app")" "/bin/true" "foreign folio-app symlink survives"
                assert_eq "$(readlink "$_f1a_dat/applications/folio-pdf.desktop")" "/dev/null" "foreign desktop symlink survives"
                ;;
            dir)
                [ -f "$_f1a_home/.local/bin/folio-app/keep.txt" ] && [ ! -e "$_f1a_home/.local/bin/folio-app/folio-app" ] || fail "foreign folio-app dir untouched"
                [ -f "$_f1a_dat/applications/folio-pdf.desktop/keep.txt" ] || fail "foreign desktop dir untouched"
                ;;
        esac
    done
    pass "foreign folio-app and folio-pdf.desktop (file, symlink, dir) are skipped on install and preserved on uninstall"

    # Test 21 (Finding 2): strict ownership rejects relative Exec= and non-Folio targets under shared root
    _f2_home="$WORK_DIR/home-f2-strict"
    _f2_cfg="$_f2_home/.config"
    _f2_dat="$_f2_home/.local/share"
    mkdir -p "$_f2_home/.local/bin" "$_f2_dat/applications" "$_f2_dat/folio/bin"
    printf '#!/bin/sh\necho other-in-shared-root\n' > "$_f2_dat/folio/bin/folio"
    chmod +x "$_f2_dat/folio/bin/folio"
    ln -sfn "$_f2_dat/folio/bin/folio" "$_f2_home/.local/bin/folio"
    cat > "$_f2_dat/applications/folio.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Folio
Exec=folio %U
EOF
    HOME="$_f2_home" XDG_CONFIG_HOME="$_f2_cfg" XDG_DATA_HOME="$_f2_dat" \
        FOLIO_ARCHIVE="$ARCHIVE_V1" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" --yes >/dev/null 2>&1
    # Run update from inside $INSTALL_ROOT and uninstall from inside $INSTALL_ROOT/current/bin!
    (cd "$_f2_dat/folio" && HOME="$_f2_home" XDG_CONFIG_HOME="$_f2_cfg" XDG_DATA_HOME="$_f2_dat" \
        FOLIO_ARCHIVE="$ARCHIVE_V2" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" update --yes >/dev/null 2>&1)
    assert_eq "$(readlink "$_f2_home/.local/bin/folio")" "$_f2_dat/folio/bin/folio" "foreign link under shared root survives update"
    [ -f "$_f2_dat/applications/folio.desktop" ] || fail "relative Exec=folio desktop entry must survive update from inside install root"
    (cd "$_f2_dat/folio/current/bin" && HOME="$_f2_home" XDG_CONFIG_HOME="$_f2_cfg" XDG_DATA_HOME="$_f2_dat" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" uninstall --yes >/dev/null 2>&1)
    assert_eq "$(readlink "$_f2_home/.local/bin/folio")" "$_f2_dat/folio/bin/folio" "foreign link under shared root survives uninstall"
    [ -f "$_f2_dat/applications/folio.desktop" ] || fail "relative Exec=folio desktop entry must survive uninstall from current/bin"
    pass "strict ownership preserves relative Exec=folio and foreign targets under shared root"

    # Test 22 (Finding 3): same-version install and update migrate 0.3.0 layout and repair interrupted updates
    _f3_home="$WORK_DIR/home-f3-samever"
    _f3_cfg="$_f3_home/.config"
    _f3_dat="$_f3_home/.local/share"
    mkdir -p "$_f3_home/.local/bin" "$_f3_dat/applications"
    HOME="$_f3_home" XDG_CONFIG_HOME="$_f3_cfg" XDG_DATA_HOME="$_f3_dat" \
        FOLIO_ARCHIVE="$ARCHIVE_V1" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" --yes >/dev/null 2>&1
    # Simulate old layout (0.3.0): legacy folio + folio.desktop, no folio-pdf or folio-pdf.desktop
    rm -f "$_f3_home/.local/bin/folio-pdf" "$_f3_dat/applications/folio-pdf.desktop"
    ln -sfn "$_f3_dat/folio/current/bin/folio" "$_f3_home/.local/bin/folio"
    cat > "$_f3_dat/applications/folio.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Folio
Exec=$_f3_dat/folio/current/bin/folio-app
Icon=$_f3_dat/folio/current/share/folio.png
EOF
    # Doctor should print a Fix hint when CLI symlink is missing
    _rc=0
    _out=$(HOME="$_f3_home" XDG_CONFIG_HOME="$_f3_cfg" XDG_DATA_HOME="$_f3_dat" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" doctor 2>&1) || _rc=$?
    [ "$_rc" -ne 0 ] || fail "doctor should fail when folio-pdf symlink is missing"
    assert_contains "$_out" "Fix: re-run install.sh install" "doctor prints fix hint for missing CLI symlink"

    # Same-version `install` migrates old layout without needing --force
    HOME="$_f3_home" XDG_CONFIG_HOME="$_f3_cfg" XDG_DATA_HOME="$_f3_dat" \
        FOLIO_ARCHIVE="$ARCHIVE_V1" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" --yes >/dev/null 2>&1
    [ -L "$_f3_home/.local/bin/folio-pdf" ] || fail "same-version install should create folio-pdf"
    [ -f "$_f3_dat/applications/folio-pdf.desktop" ] || fail "same-version install should create folio-pdf.desktop"
    [ ! -L "$_f3_home/.local/bin/folio" ] || fail "same-version install should remove legacy folio symlink"
    [ ! -e "$_f3_dat/applications/folio.desktop" ] || fail "same-version install should remove legacy folio.desktop"

    # Simulate interrupted update (current already switched, links/launcher missing, legacy still present)
    rm -f "$_f3_home/.local/bin/folio-pdf" "$_f3_dat/applications/folio-pdf.desktop"
    ln -sfn "$_f3_dat/folio/current/bin/folio" "$_f3_home/.local/bin/folio"
    HOME="$_f3_home" XDG_CONFIG_HOME="$_f3_cfg" XDG_DATA_HOME="$_f3_dat" \
        FOLIO_ARCHIVE="$ARCHIVE_V1" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" update --yes >/dev/null 2>&1
    [ -L "$_f3_home/.local/bin/folio-pdf" ] || fail "same-version update should repair folio-pdf"
    [ -f "$_f3_dat/applications/folio-pdf.desktop" ] || fail "same-version update should repair folio-pdf.desktop"
    [ ! -L "$_f3_home/.local/bin/folio" ] || fail "same-version update should remove legacy folio symlink"
    pass "same-version install and update migrate old layout and repair interrupted updates"

    # Test 23 (Finding 5): foreign files inside <root>/versions survive install, update, and uninstall
    _f5_home="$WORK_DIR/home-f5-versions"
    _f5_cfg="$_f5_home/.config"
    _f5_dat="$_f5_home/.local/share"
    mkdir -p "$_f5_dat/folio/versions/mine"
    printf 'foreign-ver-file\n' > "$_f5_dat/folio/versions/mine/f"
    printf 'foreign-note\n' > "$_f5_dat/folio/versions/note.txt"
    # Uninstall with ONLY foreign files in versions/ must not treat it as an installation
    _out=$(HOME="$_f5_home" XDG_CONFIG_HOME="$_f5_cfg" XDG_DATA_HOME="$_f5_dat" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" uninstall --yes 2>&1)
    assert_contains "$_out" "does not appear to be installed" "bare foreign versions/ is not a Folio install"
    [ -f "$_f5_dat/folio/versions/mine/f" ] && [ -f "$_f5_dat/folio/versions/note.txt" ] || fail "foreign versions/ files survived uninstall before install"
    # Fresh install + update + uninstall must all preserve foreign files in versions/
    HOME="$_f5_home" XDG_CONFIG_HOME="$_f5_cfg" XDG_DATA_HOME="$_f5_dat" \
        FOLIO_ARCHIVE="$ARCHIVE_V1" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" --yes >/dev/null 2>&1
    [ -f "$_f5_dat/folio/versions/mine/f" ] && [ -f "$_f5_dat/folio/versions/note.txt" ] || fail "foreign versions/ files must survive install"
    HOME="$_f5_home" XDG_CONFIG_HOME="$_f5_cfg" XDG_DATA_HOME="$_f5_dat" \
        FOLIO_ARCHIVE="$ARCHIVE_V2" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" update --yes >/dev/null 2>&1
    [ -f "$_f5_dat/folio/versions/mine/f" ] && [ -f "$_f5_dat/folio/versions/note.txt" ] || fail "foreign versions/ files must survive update"
    [ ! -e "$_f5_dat/folio/versions/0.2.0" ] || fail "old Folio version 0.2.0 should still be pruned"
    HOME="$_f5_home" XDG_CONFIG_HOME="$_f5_cfg" XDG_DATA_HOME="$_f5_dat" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" uninstall --yes >/dev/null 2>&1
    [ -f "$_f5_dat/folio/versions/mine/f" ] && [ -f "$_f5_dat/folio/versions/note.txt" ] || fail "foreign versions/ files must survive uninstall"
    [ ! -e "$_f5_dat/folio/versions/0.10.0" ] || fail "our version 0.10.0 should be removed on uninstall"
    pass "foreign files inside <root>/versions survive install, update and uninstall"

    # Test 24 (Finding 7): stale .folio-pdf.desktop.tmp.* files are cleaned up
    _f7_home="$WORK_DIR/home-f7-tmp"
    _f7_cfg="$_f7_home/.config"
    _f7_dat="$_f7_home/.local/share"
    mkdir -p "$_f7_dat/applications"
    printf 'stale\n' > "$_f7_dat/applications/.folio-pdf.desktop.tmp.99999"
    HOME="$_f7_home" XDG_CONFIG_HOME="$_f7_cfg" XDG_DATA_HOME="$_f7_dat" \
        FOLIO_ARCHIVE="$ARCHIVE_V2" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" --yes >/dev/null 2>&1
    [ ! -e "$_f7_dat/applications/.folio-pdf.desktop.tmp.99999" ] || fail "stale desktop temp file should be cleaned on install"
    printf 'stale2\n' > "$_f7_dat/applications/.folio-pdf.desktop.tmp.88888"
    HOME="$_f7_home" XDG_CONFIG_HOME="$_f7_cfg" XDG_DATA_HOME="$_f7_dat" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" uninstall --yes >/dev/null 2>&1
    [ ! -e "$_f7_dat/applications/.folio-pdf.desktop.tmp.88888" ] || fail "stale desktop temp file should be cleaned on uninstall"
    pass "stale .folio-pdf.desktop.tmp.* files are cleaned up on install and uninstall"

    # Test 25 (Finding 8): symlinked empty install/config directories report "(is a symlink)"
    _f8_home="$WORK_DIR/home-f8-symlink"
    _f8_cfg="$_f8_home/.config"
    _f8_dat="$_f8_home/.local/share"
    _f8_real_root="$WORK_DIR/f8-real-root"
    _f8_real_cfg="$WORK_DIR/f8-real-cfg"
    mkdir -p "$_f8_cfg" "$_f8_dat" "$_f8_real_root" "$_f8_real_cfg"
    ln -sfn "$_f8_real_root" "$_f8_dat/folio"
    ln -sfn "$_f8_real_cfg" "$_f8_cfg/folio"
    printf 'vault = "%s"\n' "$VAULT_DIR" > "$_f8_cfg/folio/config.toml"
    HOME="$_f8_home" XDG_CONFIG_HOME="$_f8_cfg" XDG_DATA_HOME="$_f8_dat" \
        FOLIO_ARCHIVE="$ARCHIVE_V2" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" --yes >/dev/null 2>&1
    _out=$(HOME="$_f8_home" XDG_CONFIG_HOME="$_f8_cfg" XDG_DATA_HOME="$_f8_dat" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" uninstall --purge --yes 2>&1)
    [ -L "$_f8_dat/folio" ] || fail "symlinked install root should be kept"
    [ -L "$_f8_cfg/folio" ] || fail "symlinked config dir should be kept"
    assert_contains "$_out" "Kept install directory $_f8_dat/folio (is a symlink)." "install dir symlink message"
    assert_contains "$_out" "Kept config directory $_f8_cfg/folio (is a symlink)." "config dir symlink message"
    assert_not_contains "$_out" "contains other files" "symlinked empty folders should not say contains other files"
    pass "symlinked empty install/config dirs are kept with accurate symlink message"

    # Test 26 (Finding 9): desktop entry Exec= is properly quoted when path contains a space
    _f9_home="$WORK_DIR/my home"
    _f9_cfg="$_f9_home/.config"
    _f9_dat="$_f9_home/.local/share"
    mkdir -p "$_f9_home"
    HOME="$_f9_home" XDG_CONFIG_HOME="$_f9_cfg" XDG_DATA_HOME="$_f9_dat" \
        FOLIO_ARCHIVE="$ARCHIVE_V2" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" --yes >/dev/null 2>&1
    _space_desktop=$(cat "$_f9_dat/applications/folio-pdf.desktop")
    assert_contains "$_space_desktop" "Exec=\"$_f9_dat/folio/current/bin/folio-app\"" "Exec= with space must be quoted"
    if command -v desktop-file-validate >/dev/null 2>&1; then
        desktop-file-validate "$_f9_dat/applications/folio-pdf.desktop" || fail "desktop-file-validate rejected spaced Exec="
    fi
    if command -v gio >/dev/null 2>&1; then
        gio launch "$_f9_dat/applications/folio-pdf.desktop" >/dev/null 2>&1 || fail "gio launch failed on spaced Exec="
    fi
    HOME="$_f9_home" XDG_CONFIG_HOME="$_f9_cfg" XDG_DATA_HOME="$_f9_dat" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" uninstall --yes >/dev/null 2>&1
    [ ! -e "$_f9_dat/applications/folio-pdf.desktop" ] || fail "spaced quoted folio-pdf.desktop should be recognized and removed on uninstall"
    pass "desktop entry quotes Exec= with spaces, validates cleanly, and uninstalls cleanly"

    # Test 27 (Finding 10): SIGTERM mid --force reinstall keeps Folio working
    _f10_home="$WORK_DIR/home-f10-term"
    _f10_cfg="$_f10_home/.config"
    _f10_dat="$_f10_home/.local/share"
    _trap_bin="$WORK_DIR/trap-bin"
    _real_mv=$(command -v mv)
    mkdir -p "$_f10_home" "$_trap_bin"
    HOME="$_f10_home" XDG_CONFIG_HOME="$_f10_cfg" XDG_DATA_HOME="$_f10_dat" \
        FOLIO_ARCHIVE="$ARCHIVE_V1" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" --yes >/dev/null 2>&1
    cat > "$_trap_bin/mv" <<EOF
#!/bin/sh
case "\${1:-}|\${2:-}" in
    */versions/0.2.0|*/versions/.old-0.2.0-*)
        kill -TERM "\$PPID"
        exit 143
        ;;
esac
exec "$_real_mv" "\$@"
EOF
    chmod +x "$_trap_bin/mv"
    _rc=0
    HOME="$_f10_home" XDG_CONFIG_HOME="$_f10_cfg" XDG_DATA_HOME="$_f10_dat" \
        PATH="$_trap_bin:$PATH" FOLIO_ARCHIVE="$ARCHIVE_V1" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" install --force --yes >/dev/null 2>&1 || _rc=$?
    [ "$_rc" -ne 0 ] || fail "interrupted --force reinstall should exit non-zero"
    assert_eq "$("$_f10_home/.local/bin/folio-pdf" --version)" "folio 0.2.0" "folio-pdf must still work after interrupted --force reinstall"
    # Re-running install --force cleans up leftover staging dir
    HOME="$_f10_home" XDG_CONFIG_HOME="$_f10_cfg" XDG_DATA_HOME="$_f10_dat" \
        FOLIO_ARCHIVE="$ARCHIVE_V1" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" install --force --yes >/dev/null 2>&1
    assert_eq "$(readlink "$_f10_dat/folio/current")" "versions/0.2.0" "current restored to versions/0.2.0"
    _f10_count=$(find "$_f10_dat/folio/versions" -mindepth 1 -maxdepth 1 | wc -l | tr -d '[:space:]')
    assert_eq "$_f10_count" "1" "leftover staging dir pruned after re-running --force"
    pass "interrupted --force reinstall leaves Folio working and recovers cleanly"

    # Test 28 (Review 2 #1): half-removed version folder (renamed to .old-* before delete) is
    # cleaned by subsequent update/uninstall, and uninstall fails if removal fails
    _r2_1_home="$WORK_DIR/home-r2-half-removed"
    _r2_1_cfg="$_r2_1_home/.config"
    _r2_1_dat="$_r2_1_home/.local/share"
    _r2_1_trap="$WORK_DIR/trap-rm-r2"
    _real_rm=$(command -v rm)
    mkdir -p "$_r2_1_home" "$_r2_1_trap"
    HOME="$_r2_1_home" XDG_CONFIG_HOME="$_r2_1_cfg" XDG_DATA_HOME="$_r2_1_dat" \
        FOLIO_ARCHIVE="$ARCHIVE_V1" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" --yes >/dev/null 2>&1
    # Intercept rm -rf on .old-0.2.0-*: delete VERSION and bin/ then fail, simulating cut-short delete
    cat > "$_r2_1_trap/rm" <<EOF
#!/bin/sh
for _a in "\$@"; do
    case "\$_a" in
        */versions/.old-0.2.0-*)
            "$_real_rm" -rf "\$_a/VERSION" "\$_a/bin"
            exit 1
            ;;
    esac
done
exec "$_real_rm" "\$@"
EOF
    chmod +x "$_r2_1_trap/rm"
    # Update 0.2.0 -> 0.10.0 hits cut-short removal of 0.2.0 (now .old-0.2.0-*, missing VERSION and bin/)
    _out=$(HOME="$_r2_1_home" XDG_CONFIG_HOME="$_r2_1_cfg" XDG_DATA_HOME="$_r2_1_dat" \
        PATH="$_r2_1_trap:$PATH" FOLIO_ARCHIVE="$ARCHIVE_V2" FOLIO_SHA256SUMS="$SUMS_FILE" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" update --yes 2>&1)
    assert_contains "$_out" "Could not remove old version directory" "update warns when old version cleanup fails"
    [ ! -e "$_r2_1_dat/folio/versions/0.2.0" ] || fail "old 0.2.0 should have been renamed to .old-* before deleting"
    _old_leftovers=$(find "$_r2_1_dat/folio/versions" -mindepth 1 -maxdepth 1 -name '.old-0.2.0-*' | wc -l | tr -d '[:space:]')
    assert_eq "$_old_leftovers" "1" "cut-short removal leaves a .old-0.2.0-* dir"
    # Uninstall with the failing rm trap must exit non-zero and NOT report success
    _rc=0
    _out=$(HOME="$_r2_1_home" XDG_CONFIG_HOME="$_r2_1_cfg" XDG_DATA_HOME="$_r2_1_dat" \
        PATH="$_r2_1_trap:$PATH" FOLIO_SKIP_DEPS=1 sh "$INSTALLER" uninstall --yes 2>&1) || _rc=$?
    [ "$_rc" -ne 0 ] || fail "uninstall must fail when removing a Folio version directory fails"
    assert_contains "$_out" "Failed to remove Folio version directory" "uninstall reports removal failure"
    assert_not_contains "$_out" "Folio uninstalled" "uninstall must not report success when removal failed"
    # Retrying uninstall with normal rm cleans up the half-removed .old-0.2.0-* and empty root
    HOME="$_r2_1_home" XDG_CONFIG_HOME="$_r2_1_cfg" XDG_DATA_HOME="$_r2_1_dat" \
        FOLIO_SKIP_DEPS=1 sh "$INSTALLER" uninstall --yes >/dev/null 2>&1
    [ ! -e "$_r2_1_dat/folio" ] || fail "retry uninstall should clean half-removed .old-* dir and empty root"
    pass "cut-short version removal stays recognizable as ours and uninstall fails if removal fails"

    # Test 29 (Review 2 #3): % in path (a%b, a%fb, and space + %) is doubled in Exec=, validates, launches, and uninstalls
    for _pct_name in 'a%b' 'a%fb' 'my a%fb home'; do
        _pct_home="$WORK_DIR/$_pct_name"
        _pct_cfg="$_pct_home/.config"
        _pct_dat="$_pct_home/.local/share"
        mkdir -p "$_pct_home"
        HOME="$_pct_home" XDG_CONFIG_HOME="$_pct_cfg" XDG_DATA_HOME="$_pct_dat" \
            FOLIO_ARCHIVE="$ARCHIVE_V2" FOLIO_SHA256SUMS="$SUMS_FILE" \
            FOLIO_SKIP_DEPS=1 sh "$INSTALLER" --yes >/dev/null 2>&1
        _pct_desktop=$(cat "$_pct_dat/applications/folio-pdf.desktop")
        assert_contains "$_pct_desktop" "%%" "Exec= must escape % as %% ($_pct_name)"
        if command -v desktop-file-validate >/dev/null 2>&1; then
            desktop-file-validate "$_pct_dat/applications/folio-pdf.desktop" || fail "desktop-file-validate rejected % path ($_pct_name)"
        fi
        if command -v gio >/dev/null 2>&1; then
            gio launch "$_pct_dat/applications/folio-pdf.desktop" >/dev/null 2>&1 || fail "gio launch failed on % path ($_pct_name)"
        fi
        HOME="$_pct_home" XDG_CONFIG_HOME="$_pct_cfg" XDG_DATA_HOME="$_pct_dat" \
            FOLIO_SKIP_DEPS=1 sh "$INSTALLER" uninstall --yes >/dev/null 2>&1
        [ ! -e "$_pct_dat/applications/folio-pdf.desktop" ] || fail "folio-pdf.desktop with % should be recognized and removed ($_pct_name)"
    done
    pass "desktop entry escapes % as %% in Exec=, validates, launches via gio, and uninstalls cleanly"

    printf '\nAll %d tests passed.\n' "$TESTS_RUN"
}

main "$@"
