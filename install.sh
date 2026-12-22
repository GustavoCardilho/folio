#!/bin/sh
# Folio Linux installer (x86_64)
# Implements docs/release.md: install, update, uninstall, doctor.
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/GustavoCardilho/folio/main/install.sh | sh
#   curl -fsSL https://raw.githubusercontent.com/GustavoCardilho/folio/main/install.sh | sh -s -- update

set -eu

REPO="GustavoCardilho/folio"
TARGET="x86_64-unknown-linux-gnu"
API_LATEST_URL="https://api.github.com/repos/${REPO}/releases/latest"
WEB_LATEST_URL="https://github.com/${REPO}/releases/latest"
DOWNLOAD_BASE_URL="https://github.com/${REPO}/releases/download"
UV_INSTALL_URL="https://astral.sh/uv/install.sh"
REPO_URL="https://github.com/${REPO}"

# Global state
CMD="install"
REQ_VERSION=""
ASSUME_YES=0
FORCE=0
PURGE=0
TMP_DIR=""
STAGE_DIR=""
DESKTOP_TMP=""
FORCE_RESTORE_VER=""
HTTP_CLIENT=""
UV_BIN=""

# Colors (enabled only when stdout is a TTY and NO_COLOR is unset)
C_RESET=""
C_BOLD=""
C_RED=""
C_GREEN=""
C_YELLOW=""
C_CYAN=""
C_DIM=""

init_colors() {
    if [ -t 1 ] && [ -z "${NO_COLOR:-}" ]; then
        C_RESET=$(printf '\033[0m')
        C_BOLD=$(printf '\033[1m')
        C_RED=$(printf '\033[31m')
        C_GREEN=$(printf '\033[32m')
        C_YELLOW=$(printf '\033[33m')
        C_CYAN=$(printf '\033[36m')
        C_DIM=$(printf '\033[2m')
    fi
}

info() {
    printf '%s==>%s %s\n' "$C_CYAN$C_BOLD" "$C_RESET" "$1"
}

ok() {
    printf '%s  ok%s %s\n' "$C_GREEN$C_BOLD" "$C_RESET" "$1"
}

note() {
    printf '%s  --%s %s\n' "$C_DIM" "$C_RESET" "$1"
}

warn() {
    printf '%swarn:%s %s\n' "$C_YELLOW$C_BOLD" "$C_RESET" "$1" >&2
}

err() {
    printf '%serror:%s %s\n' "$C_RED$C_BOLD" "$C_RESET" "$1" >&2
}

die() {
    err "$1"
    if [ -n "${2:-}" ]; then
        printf '%snext:%s %s\n' "$C_BOLD" "$C_RESET" "$2" >&2
    fi
    exit 1
}

cleanup() {
    if [ -n "${FORCE_RESTORE_VER:-}" ] && [ -n "${VERSIONS_DIR:-}" ] && [ -d "${VERSIONS_DIR}/${FORCE_RESTORE_VER}" ]; then
        switch_current_symlink "versions/${FORCE_RESTORE_VER}" >/dev/null 2>&1 || true
    fi
    if [ -n "${DESKTOP_TMP:-}" ] && [ -e "$DESKTOP_TMP" ]; then
        rm -f "$DESKTOP_TMP"
    fi
    if [ -n "${STAGE_DIR:-}" ] && [ -d "$STAGE_DIR" ]; then
        rm -rf "$STAGE_DIR"
    fi
    if [ -n "${TMP_DIR:-}" ] && [ -d "$TMP_DIR" ]; then
        rm -rf "$TMP_DIR"
    fi
}

setup_traps() {
    trap cleanup EXIT
    trap 'cleanup; exit 130' INT
    trap 'cleanup; exit 143' TERM
    trap 'cleanup; exit 129' HUP
}

ensure_tmp_dir() {
    if [ -n "$TMP_DIR" ] && [ -d "$TMP_DIR" ]; then
        return 0
    fi
    if command -v mktemp >/dev/null 2>&1; then
        TMP_DIR=$(mktemp -d "${TMPDIR:-/tmp}/folio-install.XXXXXX")
    else
        TMP_DIR="${TMPDIR:-/tmp}/folio-install.$$"
        mkdir -p "$TMP_DIR"
        chmod 700 "$TMP_DIR"
    fi
}

usage() {
    cat <<'EOF'
Folio installer for Linux (x86_64)

Usage:
  install.sh [install] [--version V] [--force] [--yes]
  install.sh update [--yes]
  install.sh uninstall [--purge] [--yes]
  install.sh doctor
  install.sh --help

Subcommands:
  install              Install the latest release, or version V (default)
  update               Install the latest release if newer than installed
  uninstall            Remove installed files, symlinks and desktop entry
  doctor               Check installation, dependencies, PATH and config

Options:
  --version V          Install a specific SemVer version (e.g. 0.1.0)
  --force, -f          Reinstall even if the same version is already installed
  --purge              With uninstall, also remove Folio's config.toml (and its folder if empty)
  --yes, -y            Do not prompt (assume yes)
  --help, -h           Show this help message

Environment hooks (testing/CI):
  FOLIO_ARCHIVE        Local .tar.gz release archive to install/update from
  FOLIO_SHA256SUMS     Local SHA256SUMS file to verify FOLIO_ARCHIVE against
  FOLIO_PREFIX         Override install root (uses <prefix>/bin and <prefix>/applications)
  FOLIO_SKIP_DEPS=1    Skip installing uv and system packages (report only)
EOF
}

normalize_dir_path() {
    _p="$1"
    while [ "$_p" != "/" ]; do
        case "$_p" in
            */) _p="${_p%/}" ;;
            *) break ;;
        esac
    done
    printf '%s\n' "$_p"
}

init_paths() {
    if [ -z "${HOME:-}" ]; then
        die "HOME is not set." "Export HOME and re-run the installer."
    fi

    if [ -n "${FOLIO_PREFIX:-}" ]; then
        INSTALL_ROOT=$(normalize_dir_path "$FOLIO_PREFIX")
        BIN_DIR="$INSTALL_ROOT/bin"
        APPS_DIR="$INSTALL_ROOT/applications"
    else
        _xdg_data=$(normalize_dir_path "${XDG_DATA_HOME:-$HOME/.local/share}")
        INSTALL_ROOT="$_xdg_data/folio"
        BIN_DIR="$HOME/.local/bin"
        APPS_DIR="$_xdg_data/applications"
    fi

    _xdg_config=$(normalize_dir_path "${XDG_CONFIG_HOME:-$HOME/.config}")
    CONFIG_DIR="$_xdg_config/folio"
    CONFIG_FILE="$CONFIG_DIR/config.toml"
    CURRENT_LINK="$INSTALL_ROOT/current"
    VERSIONS_DIR="$INSTALL_ROOT/versions"
    CLI_LINK="$BIN_DIR/folio-pdf"
    LEGACY_CLI_LINK="$BIN_DIR/folio"
    APP_LINK="$BIN_DIR/folio-app"
    DESKTOP_FILE="$APPS_DIR/folio-pdf.desktop"
    LEGACY_DESKTOP_FILE="$APPS_DIR/folio.desktop"
}

# Returns 0 only if $1 is an absolute path equal to <root>/$2 (raw or canonical <root>).
# Relative paths are never treated as ours.
path_equals_our_target() {
    _candidate="$1"
    _rel_suffix="$2"
    [ -n "$_candidate" ] && [ -n "$_rel_suffix" ] || return 1
    case "$_candidate" in
        /*) ;;
        *) return 1 ;;
    esac

    _root_raw=$(normalize_dir_path "$INSTALL_ROOT")
    if [ "$_candidate" = "${_root_raw}/${_rel_suffix}" ]; then
        return 0
    fi

    _root_real=""
    if [ -d "$_root_raw" ]; then
        _root_real=$(CDPATH='' cd -P -- "$_root_raw" 2>/dev/null && pwd -P || true)
        if [ -n "$_root_real" ]; then
            _root_real=$(normalize_dir_path "$_root_real")
            if [ "$_candidate" = "${_root_real}/${_rel_suffix}" ]; then
                return 0
            fi
        fi
    fi

    case "$_candidate" in
        *"/${_rel_suffix}")
            _cand_root="${_candidate%/"${_rel_suffix}"}"
            [ -n "$_cand_root" ] || _cand_root="/"
            if [ -n "$_root_real" ] && [ -d "$_cand_root" ]; then
                _cand_root_real=$(CDPATH='' cd -P -- "$_cand_root" 2>/dev/null && pwd -P || true)
                if [ -n "$_cand_root_real" ]; then
                    _cand_root_real=$(normalize_dir_path "$_cand_root_real")
                    if [ "$_cand_root_real" = "$_root_real" ]; then
                        return 0
                    fi
                fi
            fi
            ;;
    esac

    return 1
}

# Returns 0 only if $1 is a symlink pointing to <root>/current/bin/folio.
is_our_cli_symlink() {
    _link="$1"
    [ -L "$_link" ] || return 1
    _target=$(readlink "$_link" 2>/dev/null || true)
    path_equals_our_target "$_target" "current/bin/folio"
}

# Returns 0 only if $1 is a symlink pointing to <root>/current/bin/folio-app.
is_our_app_symlink() {
    _link="$1"
    [ -L "$_link" ] || return 1
    _target=$(readlink "$_link" 2>/dev/null || true)
    path_equals_our_target "$_target" "current/bin/folio-app"
}

# Extract the Exec= value from [Desktop Entry] (line 1: first token, line 2: raw value).
desktop_entry_exec_values() {
    _desktop="$1"
    [ -f "$_desktop" ] && [ ! -L "$_desktop" ] || return 1
    awk '
    function unescape_desktop_string(s,    i, ch, out, esc) {
        out = ""
        esc = 0
        for (i = 1; i <= length(s); i++) {
            ch = substr(s, i, 1)
            if (esc) {
                if (ch == "s") out = out " "
                else if (ch == "t") out = out "\t"
                else if (ch == "n") out = out "\n"
                else if (ch == "r") out = out "\r"
                else if (ch == "\\") out = out "\\"
                else out = out "\\" ch
                esc = 0
            } else if (ch == "\\") {
                esc = 1
            } else {
                out = out ch
            }
        }
        if (esc) out = out "\\"
        return out
    }
    function unescape_exec_percent(s,    idx, out) {
        out = ""
        while ((idx = index(s, "%%")) > 0) {
            out = out substr(s, 1, idx - 1) "%"
            s = substr(s, idx + 2)
        }
        return out s
    }
    BEGIN { in_entry = 0 }
    {
        line = $0
        sub(/\r$/, "", line)
    }
    line ~ /^[[:space:]]*\[/ {
        if (line ~ /^[[:space:]]*\[Desktop Entry\][[:space:]]*$/) {
            in_entry = 1
        } else {
            in_entry = 0
        }
        next
    }
    in_entry && line ~ /^[[:space:]]*Exec[[:space:]]*=/ {
        raw = line
        sub(/^[[:space:]]*Exec[[:space:]]*=[[:space:]]*/, "", raw)
        sub(/[[:space:]]+$/, "", raw)
        raw = unescape_desktop_string(raw)
        tok = raw
        wrapper = "/bin/sh -c \"exec \\\"\\$0\\\"\" "
        if (substr(tok, 1, length(wrapper)) == wrapper) {
            tok = substr(tok, length(wrapper) + 1)
            sub(/^[[:space:]]+/, "", tok)
            raw = tok
        }
        if (substr(tok, 1, 1) == "\"") {
            tok = substr(tok, 2)
            out = ""
            esc = 0
            for (i = 1; i <= length(tok); i++) {
                ch = substr(tok, i, 1)
                if (esc) {
                    out = out ch
                    esc = 0
                } else if (ch == "\\") {
                    esc = 1
                } else if (ch == "\"") {
                    break
                } else {
                    out = out ch
                }
            }
            first = out
        } else {
            first = tok
            sub(/[[:space:]].*$/, "", first)
        }
        print unescape_exec_percent(first)
        print unescape_exec_percent(raw)
        exit 0
    }
    ' "$_desktop"
}

# Returns 0 only if $1 is a regular .desktop file whose Exec= is <root>/current/bin/folio-app.
is_our_desktop_entry() {
    _desktop="$1"
    [ -f "$_desktop" ] && [ ! -L "$_desktop" ] || return 1
    _exec_vals=$(desktop_entry_exec_values "$_desktop" || true)
    [ -n "$_exec_vals" ] || return 1
    _exec_first=$(printf '%s\n' "$_exec_vals" | sed -n '1p')
    _exec_raw=$(printf '%s\n' "$_exec_vals" | sed -n '2p')
    if path_equals_our_target "$_exec_first" "current/bin/folio-app" \
        || path_equals_our_target "$_exec_raw" "current/bin/folio-app"; then
        return 0
    fi
    return 1
}

# Returns 0 only if $1 is a Folio-owned entry inside $VERSIONS_DIR.
is_our_version_entry() {
    _entry="$1"
    [ -d "$_entry" ] && [ ! -L "$_entry" ] || return 1
    _base=$(basename "$_entry")
    case "$_base" in
        .staging-*|.old-*)
            return 0
            ;;
    esac
    if validate_version "$_base" && [ -f "$_entry/VERSION" ] && [ -f "$_entry/bin/folio" ]; then
        return 0
    fi
    return 1
}

has_our_version_entries() {
    [ -d "$VERSIONS_DIR" ] || return 1
    for _entry in "$VERSIONS_DIR"/* "$VERSIONS_DIR"/.*; do
        [ -e "$_entry" ] || [ -L "$_entry" ] || continue
        _base=$(basename "$_entry")
        case "$_base" in
            .|..) continue ;;
        esac
        if is_our_version_entry "$_entry"; then
            return 0
        fi
    done
    return 1
}

# Rename a version directory to .old-<name>-<pid> before deleting so a cut-short
# removal still looks like ours on retry instead of becoming a permanent leftover.
remove_our_version_entry() {
    _entry="$1"
    _base=$(basename "$_entry")
    case "$_base" in
        .staging-*|.old-*)
            rm -rf "$_entry"
            return $?
            ;;
    esac

    _tombstone="$VERSIONS_DIR/.old-${_base}-$$"
    _seq=0
    while [ -e "$_tombstone" ] || [ -L "$_tombstone" ]; do
        _seq=$((_seq + 1))
        _tombstone="$VERSIONS_DIR/.old-${_base}-$$-${_seq}"
    done

    mv "$_entry" "$_tombstone" || return 1
    rm -rf "$_tombstone"
}

remove_dir_if_empty() {
    _dir="$1"
    _label="$2"
    if [ -L "$_dir" ]; then
        note "Kept $_label $_dir (is a symlink)."
        return 0
    fi
    if [ -d "$_dir" ]; then
        if rmdir "$_dir" 2>/dev/null; then
            ok "Removed empty $_label $_dir"
        else
            note "Kept $_label $_dir (contains other files)."
        fi
    fi
}

# Remove legacy folio symlink and folio.desktop only when provably ours.
cleanup_legacy_entries() {
    if is_our_cli_symlink "$LEGACY_CLI_LINK"; then
        rm -f "$LEGACY_CLI_LINK"
        ok "Removed legacy symlink $LEGACY_CLI_LINK (replaced by $CLI_LINK)"
    fi

    if is_our_desktop_entry "$LEGACY_DESKTOP_FILE"; then
        rm -f "$LEGACY_DESKTOP_FILE"
        ok "Removed legacy desktop entry $LEGACY_DESKTOP_FILE (replaced by $DESKTOP_FILE)"
        if [ -z "${FOLIO_PREFIX:-}" ] && command -v update-desktop-database >/dev/null 2>&1 && [ -d "$APPS_DIR" ]; then
            update-desktop-database "$APPS_DIR" >/dev/null 2>&1 || true
        fi
    fi
}

check_platform() {
    _os=$(uname -s 2>/dev/null || printf 'unknown')
    _arch=$(uname -m 2>/dev/null || printf 'unknown')

    if [ "$_os" != "Linux" ]; then
        case "$_os" in
            MINGW*|MSYS*|CYGWIN*)
                die "This installer is for Linux x86_64 (detected: ${_os}/${_arch})." \
                    "On Windows, use install.ps1 instead: irm https://raw.githubusercontent.com/${REPO}/main/install.ps1 | iex"
                ;;
            *)
                die "Prebuilt Linux binaries are only available for Linux x86_64 (detected: ${_os}/${_arch})." \
                    "Build Folio from source instead: ${REPO_URL}"
                ;;
        esac
    fi

    case "$_arch" in
        x86_64|amd64)
            ;;
        *)
            die "Prebuilt Linux binaries are only available for Linux x86_64 (detected: ${_os}/${_arch})." \
                "Build Folio from source instead: ${REPO_URL}"
            ;;
    esac
}

validate_version() {
    _v="$1"
    if [ -z "$_v" ]; then
        return 1
    fi
    case "$_v" in
        */*|*..*|*[[:space:]]*)
            return 1
            ;;
    esac
    printf '%s\n' "$_v" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$'
}

parse_args() {
    _cmd_set=0
    while [ "$#" -gt 0 ]; do
        case "$1" in
            install|update|uninstall|doctor)
                if [ "$_cmd_set" -eq 1 ]; then
                    die "Unexpected argument: $1 (command already set to '$CMD')." \
                        "Run with --help to see valid usage."
                fi
                CMD="$1"
                _cmd_set=1
                ;;
            --version)
                shift
                if [ "$#" -eq 0 ]; then
                    die "Option --version requires a value." \
                        "Example: install --version 0.1.0"
                fi
                REQ_VERSION="${1#v}"
                ;;
            --version=*)
                REQ_VERSION="${1#--version=}"
                REQ_VERSION="${REQ_VERSION#v}"
                ;;
            --yes|-y)
                ASSUME_YES=1
                ;;
            --force|-f)
                FORCE=1
                ;;
            --purge)
                PURGE=1
                ;;
            --help|-h)
                usage
                exit 0
                ;;
            --)
                shift
                if [ "$#" -gt 0 ]; then
                    die "Unexpected argument: $1" "Run with --help to see valid usage."
                fi
                break
                ;;
            *)
                die "Unknown option or command: $1" "Run with --help to see valid usage."
                ;;
        esac
        shift
    done

    if [ -n "$REQ_VERSION" ]; then
        if [ "$CMD" != "install" ]; then
            die "Option --version is only valid with the 'install' command." \
                "Use: install.sh install --version $REQ_VERSION"
        fi
        if ! validate_version "$REQ_VERSION"; then
            die "Invalid SemVer version: $REQ_VERSION" \
                "Use a version like 0.1.0 or 0.2.0-rc.1."
        fi
    fi

    if [ "$PURGE" -eq 1 ] && [ "$CMD" != "uninstall" ]; then
        die "Option --purge is only valid with the 'uninstall' command." \
            "Use: install.sh uninstall --purge"
    fi

    if [ "$FORCE" -eq 1 ] && [ "$CMD" != "install" ]; then
        die "Option --force is only valid with the 'install' command." \
            "Use: install.sh install --force"
    fi
}

# Interactive prompt helpers
tty_available() {
    ( : </dev/tty ) 2>/dev/null
}

is_interactive() {
    if [ -t 0 ] || tty_available; then
        return 0
    fi
    return 1
}

read_prompt_line() {
    _prompt="$1"
    _reply=""
    if [ -t 0 ]; then
        printf '%s' "$_prompt" >&2
        read -r _reply || _reply=""
    elif tty_available; then
        printf '%s' "$_prompt" >/dev/tty 2>/dev/null || printf '%s' "$_prompt" >&2
        read -r _reply </dev/tty || _reply=""
    else
        return 1
    fi
    PROMPT_REPLY="$_reply"
    return 0
}

# ask_yes_no <question> <default: y|n>
ask_yes_no() {
    _q="$1"
    _def="$2"

    if [ "$ASSUME_YES" -eq 1 ]; then
        return 0
    fi

    if [ "$_def" = "y" ]; then
        _hint="[Y/n]"
    else
        _hint="[y/N]"
    fi

    if ! read_prompt_line "${_q} ${_hint} "; then
        if [ "$_def" = "y" ]; then
            note "Non-interactive shell; assuming default (yes) for: $_q"
            return 0
        else
            note "Non-interactive shell; assuming default (no) for: $_q"
            return 1
        fi
    fi

    case "$PROMPT_REPLY" in
        [Yy]|[Yy][Ee][Ss])
            return 0
            ;;
        [Nn]|[Nn][Oo])
            return 1
            ;;
        "")
            [ "$_def" = "y" ]
            return $?
            ;;
        *)
            [ "$_def" = "y" ]
            return $?
            ;;
    esac
}

# HTTP helpers (curl or wget)
detect_http_client() {
    if [ -n "$HTTP_CLIENT" ]; then
        return 0
    fi
    if command -v curl >/dev/null 2>&1; then
        HTTP_CLIENT="curl"
    elif command -v wget >/dev/null 2>&1; then
        HTTP_CLIENT="wget"
    else
        return 1
    fi
}

require_http_client() {
    if ! detect_http_client; then
        die "Neither curl nor wget was found." \
            "Install curl or wget with your package manager and re-run."
    fi
}

http_get_file() {
    _url="$1"
    _dest="$2"
    require_http_client
    if [ "$HTTP_CLIENT" = "curl" ]; then
        curl -fsSL --retry 2 --connect-timeout 15 -o "$_dest" "$_url"
    else
        wget -qO "$_dest" --timeout=15 "$_url"
    fi
}

http_get_api() {
    _url="$1"
    _timeout="${2:-15}"
    if ! detect_http_client; then
        return 1
    fi
    if [ "$HTTP_CLIENT" = "curl" ]; then
        curl -fsSL --connect-timeout "$_timeout" --max-time "$_timeout" \
            -H "Accept: application/vnd.github+json" "$_url" 2>/dev/null
    else
        wget -qO- --timeout="$_timeout" --tries=1 \
            --header="Accept: application/vnd.github+json" "$_url" 2>/dev/null
    fi
}

http_redirect_url() {
    _url="$1"
    _timeout="${2:-15}"
    if ! detect_http_client; then
        return 1
    fi
    if [ "$HTTP_CLIENT" = "curl" ]; then
        curl -fsSLI -o /dev/null -w '%{url_effective}' \
            --connect-timeout "$_timeout" --max-time "$_timeout" "$_url" 2>/dev/null
    else
        wget --spider -S --max-redirect=5 --timeout="$_timeout" --tries=1 "$_url" 2>&1 \
            | awk '/^[[:space:]]*[Ll]ocation:/ { loc = $2 } END { gsub(/\r/, "", loc); print loc }'
    fi
}

# Fetch latest version via GitHub API, falling back to releases/latest redirect
fetch_latest_version() {
    _timeout="${1:-15}"
    _tag=""

    if _body=$(http_get_api "$API_LATEST_URL" "$_timeout"); then
        _tag=$(printf '%s\n' "$_body" \
            | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' \
            | head -n 1)
    fi

    if [ -z "$_tag" ]; then
        if _eff=$(http_redirect_url "$WEB_LATEST_URL" "$_timeout"); then
            case "$_eff" in
                */releases/tag/*)
                    _tag="${_eff##*/releases/tag/}"
                    _tag="${_tag%%\?*}"
                    _tag="${_tag%%#*}"
                    ;;
            esac
        fi
    fi

    _ver="${_tag#v}"
    if ! validate_version "$_ver"; then
        return 1
    fi
    printf '%s\n' "$_ver"
}

# SemVer 2.0.0 comparator: prints -1 if a < b, 0 if a == b, 1 if a > b
semver_compare() {
    FOLIO_SV_A="${1#v}" FOLIO_SV_B="${2#v}" awk '
    function cmp_num(x, y) {
        x = x + 0
        y = y + 0
        if (x < y) return -1
        if (x > y) return 1
        return 0
    }
    function is_digits(s) {
        return (s ~ /^[0-9]+$/)
    }
    function split_ver(v, parts,    idx, core, pre, n, c) {
        sub(/\+.*$/, "", v)
        idx = index(v, "-")
        if (idx > 0) {
            core = substr(v, 1, idx - 1)
            pre = substr(v, idx + 1)
        } else {
            core = v
            pre = ""
        }
        n = split(core, c, ".")
        parts["maj"] = (n >= 1) ? c[1] : 0
        parts["min"] = (n >= 2) ? c[2] : 0
        parts["pat"] = (n >= 3) ? c[3] : 0
        parts["pre"] = pre
    }
    BEGIN {
        split_ver(ENVIRON["FOLIO_SV_A"], a)
        split_ver(ENVIRON["FOLIO_SV_B"], b)

        r = cmp_num(a["maj"], b["maj"])
        if (r != 0) { print r; exit 0 }
        r = cmp_num(a["min"], b["min"])
        if (r != 0) { print r; exit 0 }
        r = cmp_num(a["pat"], b["pat"])
        if (r != 0) { print r; exit 0 }

        if (a["pre"] == "" && b["pre"] == "") { print 0; exit 0 }
        if (a["pre"] == "" && b["pre"] != "") { print 1; exit 0 }
        if (a["pre"] != "" && b["pre"] == "") { print -1; exit 0 }

        na = split(a["pre"], pa, ".")
        nb = split(b["pre"], pb, ".")
        lim = (na < nb) ? na : nb
        for (i = 1; i <= lim; i++) {
            da = is_digits(pa[i])
            db = is_digits(pb[i])
            if (da && db) {
                r = cmp_num(pa[i], pb[i])
                if (r != 0) { print r; exit 0 }
            } else if (da && !db) {
                print -1; exit 0
            } else if (!da && db) {
                print 1; exit 0
            } else {
                if (pa[i] < pb[i]) { print -1; exit 0 }
                if (pa[i] > pb[i]) { print 1; exit 0 }
            }
        }
        if (na < nb) { print -1; exit 0 }
        if (na > nb) { print 1; exit 0 }
        print 0
    }'
}

installed_version() {
    if [ -f "$CURRENT_LINK/VERSION" ]; then
        tr -d '[:space:]' < "$CURRENT_LINK/VERSION"
        return 0
    fi
    return 1
}

# SHA-256 verification
verify_checksum() {
    _archive="$1"
    _sums="$2"
    _name=$(basename "$_archive")

    if [ ! -f "$_sums" ]; then
        die "Checksum file not found: $_sums" \
            "Verify the path in FOLIO_SHA256SUMS or re-run without it to download from GitHub."
    fi

    _expected=$(FOLIO_SUM_TARGET="$_name" awk '
    BEGIN { target = ENVIRON["FOLIO_SUM_TARGET"] }
    {
        sub(/\r$/, "")
        if (NF < 2) next
        h = $1
        f = $0
        sub(/^[[:space:]]*[^[:space:]]+[[:space:]]+/, "", f)
        sub(/^\*/, "", f)
        sub(/^\.\//, "", f)
        if (f == target) {
            print tolower(h)
            found = 1
            exit 0
        }
    }
    END { if (!found) exit 1 }
    ' "$_sums") || die "No checksum entry for '$_name' in $_sums." \
        "Ensure SHA256SUMS matches the downloaded archive."

    if ! printf '%s\n' "$_expected" | grep -Eq '^[0-9a-f]{64}$'; then
        die "Malformed SHA-256 checksum for '$_name': $_expected" \
            "Check SHA256SUMS or try downloading the release again."
    fi

    if command -v sha256sum >/dev/null 2>&1; then
        _actual=$(sha256sum "$_archive" | awk '{ print tolower($1) }')
    elif command -v shasum >/dev/null 2>&1; then
        _actual=$(shasum -a 256 "$_archive" | awk '{ print tolower($1) }')
    else
        die "Neither sha256sum nor shasum was found." \
            "Install coreutils (sha256sum) or shasum and re-run."
    fi

    if [ "$_actual" != "$_expected" ]; then
        err "SHA-256 verification failed for $_name."
        err "  expected: $_expected"
        err "  actual:   $_actual"
        die "Aborting without modifying your installation." \
            "Re-run the installer or check the release checksums at ${REPO_URL}/releases."
    fi

    ok "Verified SHA-256 checksum for $_name"
}

# Extract archive and validate layout; sets EXTRACTED_DIR and EXTRACTED_VERSION
extract_and_validate() {
    _archive="$1"
    _expected_ver="${2:-}"

    if ! command -v tar >/dev/null 2>&1; then
        die "tar is required to extract the release archive." \
            "Install tar with your package manager and re-run."
    fi

    ensure_tmp_dir
    _extract_root="$TMP_DIR/extract"
    rm -rf "$_extract_root"
    mkdir -p "$_extract_root"

    if ! tar -xzf "$_archive" -C "$_extract_root"; then
        die "Failed to extract archive: $_archive" \
            "The archive may be corrupt; re-run to download it again."
    fi

    _top_dir=""
    _count=0
    for _entry in "$_extract_root"/*; do
        [ -e "$_entry" ] || continue
        if [ -d "$_entry" ]; then
            _top_dir="$_entry"
            _count=$((_count + 1))
        fi
    done

    if [ "$_count" -ne 1 ] || [ -z "$_top_dir" ]; then
        die "Unexpected archive layout in $_archive (expected a single top-level folio-V/ folder)." \
            "Check the release archive against docs/release.md."
    fi

    if [ ! -f "$_top_dir/VERSION" ]; then
        die "Archive is missing VERSION file in $(basename "$_top_dir")." \
            "Check the release archive against docs/release.md."
    fi

    _ver=$(tr -d '[:space:]' < "$_top_dir/VERSION")
    if ! validate_version "$_ver"; then
        die "Invalid VERSION inside archive: '$_ver'" \
            "Check the release archive against docs/release.md."
    fi

    if [ "$(basename "$_top_dir")" != "folio-${_ver}" ]; then
        die "Archive top-level folder '$(basename "$_top_dir")' does not match VERSION '${_ver}'." \
            "Expected folder name 'folio-${_ver}'."
    fi

    if [ -n "$_expected_ver" ] && [ "$_ver" != "$_expected_ver" ]; then
        die "Archive VERSION '$_ver' does not match requested version '$_expected_ver'." \
            "Check the archive or pass --version $_ver."
    fi

    if [ ! -f "$_top_dir/bin/folio" ]; then
        die "Archive is missing bin/folio." \
            "Check the release archive against docs/release.md."
    fi

    if [ ! -f "$_top_dir/engine/pyproject.toml" ]; then
        die "Archive is missing engine/pyproject.toml." \
            "Check the release archive against docs/release.md."
    fi

    EXTRACTED_DIR="$_top_dir"
    EXTRACTED_VERSION="$_ver"
}

# Atomically-ish switch $CURRENT_LINK -> $1
switch_current_symlink() {
    _rel_target="$1"
    _tmp_link="$INSTALL_ROOT/.current.tmp.$$"
    rm -f "$_tmp_link"
    ln -s "$_rel_target" "$_tmp_link"

    if [ -d "$CURRENT_LINK" ] && [ ! -L "$CURRENT_LINK" ]; then
        rm -f "$_tmp_link"
        die "$CURRENT_LINK is a real directory, not a symlink." \
            "Back up or remove $CURRENT_LINK and re-run."
    fi

    if ! mv -Tf "$_tmp_link" "$CURRENT_LINK" 2>/dev/null; then
        rm -f "$_tmp_link"
        ln -sfn "$_rel_target" "$CURRENT_LINK"
    fi
}

# Quote and escape an Exec executable path per the XDG Desktop Entry Spec.
# When the path contains '%', wrap via /bin/sh -c so GLib (gio launch) expands
# '%%' in an argument rather than failing its pre-expansion argv[0] lookup.
format_desktop_exec() {
    FOLIO_EXEC_BIN="$1" awk 'BEGIN {
        s = ENVIRON["FOLIO_EXEC_BIN"]
        has_pct = (index(s, "%") > 0)
        needs_quote = (has_pct || s ~ /[[:space:]"'\''\\><~|&;$*?#()`]/)
        out = needs_quote ? "\"" : ""
        for (i = 1; i <= length(s); i++) {
            ch = substr(s, i, 1)
            if (ch == "%") {
                out = out "%%"
            } else if (needs_quote && ch == "\\") {
                out = out "\\\\\\\\"
            } else if (needs_quote && (ch == "\"" || ch == "$" || ch == "`")) {
                out = out "\\\\" ch
            } else {
                out = out ch
            }
        }
        if (needs_quote) {
            out = out "\""
        }
        if (has_pct) {
            print "/bin/sh -c \"exec \\\\\"\\\\$0\\\\\"\" " out
        } else {
            print out
        }
    }'
}

# Substitute @BIN@ and @ICON@ literally (no regex or backslash escape pitfalls)
render_desktop_entry() {
    _src="$1"
    _dst="$2"
    _bin="$3"
    _icon="$4"

    FOLIO_REP_BIN="$_bin" FOLIO_REP_ICON="$_icon" awk '
    function replace_all(str, pat, rep,    idx, out, plen) {
        out = ""
        plen = length(pat)
        while ((idx = index(str, pat)) > 0) {
            out = out substr(str, 1, idx - 1) rep
            str = substr(str, idx + plen)
        }
        return out str
    }
    BEGIN {
        bin = ENVIRON["FOLIO_REP_BIN"]
        icon = ENVIRON["FOLIO_REP_ICON"]
    }
    {
        line = replace_all($0, "@BIN@", bin)
        line = replace_all(line, "@ICON@", icon)
        print line
    }
    ' "$_src" > "$_dst"
}

check_cli_destination() {
    if [ -e "$CLI_LINK" ] || [ -L "$CLI_LINK" ]; then
        if ! is_our_cli_symlink "$CLI_LINK"; then
            die "Refusing to overwrite foreign $CLI_LINK (it does not point to $CURRENT_LINK/bin/folio)." \
                "Move or remove $CLI_LINK, or choose another FOLIO_PREFIX, and re-run."
        fi
    fi
}

cleanup_stale_desktop_temps() {
    [ -d "$APPS_DIR" ] || return 0
    for _tmp_d in "$APPS_DIR"/.folio-pdf.desktop.tmp.*; do
        [ -e "$_tmp_d" ] || [ -L "$_tmp_d" ] || continue
        rm -f "$_tmp_d"
    done
}

# Repeatable setup/repair for symlinks, desktop launcher, and legacy cleanup.
sync_links_and_launcher() {
    check_cli_destination

    mkdir -p "$BIN_DIR"

    # Symlinks on PATH (never create a `folio` symlink on Linux; use `folio-pdf`)
    ln -sfn "$CURRENT_LINK/bin/folio" "$CLI_LINK"
    ok "Linked $CLI_LINK -> $CURRENT_LINK/bin/folio"

    if [ -f "$CURRENT_LINK/bin/folio-app" ]; then
        if { [ -e "$APP_LINK" ] || [ -L "$APP_LINK" ]; } && ! is_our_app_symlink "$APP_LINK"; then
            warn "Skipping $APP_LINK (existing entry does not belong to this Folio installation)."
        else
            ln -sfn "$CURRENT_LINK/bin/folio-app" "$APP_LINK"
            ok "Linked $APP_LINK -> $CURRENT_LINK/bin/folio-app"
        fi
    else
        warn "folio-app binary was not found in the archive; skipping folio-app symlink."
    fi

    # Desktop entry (accepts share/folio-pdf.desktop and legacy share/folio.desktop)
    _desktop_tpl=""
    if [ -f "$CURRENT_LINK/share/folio-pdf.desktop" ]; then
        _desktop_tpl="$CURRENT_LINK/share/folio-pdf.desktop"
    elif [ -f "$CURRENT_LINK/share/folio.desktop" ]; then
        _desktop_tpl="$CURRENT_LINK/share/folio.desktop"
    fi

    if [ -n "$_desktop_tpl" ]; then
        if { [ -e "$DESKTOP_FILE" ] || [ -L "$DESKTOP_FILE" ]; } && ! is_our_desktop_entry "$DESKTOP_FILE"; then
            warn "Skipping $DESKTOP_FILE (existing entry does not belong to this Folio installation)."
        else
            mkdir -p "$APPS_DIR"
            cleanup_stale_desktop_temps
            _tmp_desktop="$APPS_DIR/.folio-pdf.desktop.tmp.$$"
            DESKTOP_TMP="$_tmp_desktop"
            render_desktop_entry \
                "$_desktop_tpl" \
                "$_tmp_desktop" \
                "$(format_desktop_exec "$CURRENT_LINK/bin/folio-app")" \
                "$CURRENT_LINK/share/folio.png"
            mv -f "$_tmp_desktop" "$DESKTOP_FILE"
            DESKTOP_TMP=""
            ok "Installed desktop entry at $DESKTOP_FILE"
            if [ -z "${FOLIO_PREFIX:-}" ] && command -v update-desktop-database >/dev/null 2>&1; then
                update-desktop-database "$APPS_DIR" >/dev/null 2>&1 || true
            fi
        fi
    else
        warn "Desktop entry template not found in archive; skipping desktop entry."
    fi

    cleanup_legacy_entries
}

# Place extracted version into <root>/versions/<V>, switch current symlink,
# install symlinks & desktop entry, then prune older Folio-owned versions.
install_extracted_release() {
    _src_dir="$1"
    _ver="$2"

    # Refuse before touching anything if a foreign folio-pdf occupies the destination
    check_cli_destination

    mkdir -p "$VERSIONS_DIR" "$BIN_DIR"

    _stage_dir="$VERSIONS_DIR/.staging-${_ver}-$$"
    _final_dir="$VERSIONS_DIR/${_ver}"
    _old_same_dir="$VERSIONS_DIR/.old-${_ver}-$$"

    rm -rf "$_stage_dir" "$_old_same_dir"
    STAGE_DIR="$_stage_dir"
    cp -R "$_src_dir" "$_stage_dir"

    chmod +x "$_stage_dir/bin/folio"
    if [ -f "$_stage_dir/bin/folio-app" ]; then
        chmod +x "$_stage_dir/bin/folio-app"
    fi

    if [ -e "$_final_dir" ]; then
        # Same version reinstall (--force): keep a working copy live throughout the swap.
        # Clear STAGE_DIR before current points to it so cleanup() cannot delete the live target.
        STAGE_DIR=""
        switch_current_symlink "versions/$(basename "$_stage_dir")"
        mv "$_final_dir" "$_old_same_dir"
        FORCE_RESTORE_VER="${_ver}"
        mv "$_stage_dir" "$_final_dir"
        switch_current_symlink "versions/${_ver}"
        FORCE_RESTORE_VER=""
    else
        mv "$_stage_dir" "$_final_dir"
        STAGE_DIR=""
        switch_current_symlink "versions/${_ver}"
    fi

    sync_links_and_launcher

    # Clean up only Folio-owned older versions and staging/old leftovers after success
    for _entry in "$VERSIONS_DIR"/* "$VERSIONS_DIR"/.*; do
        [ -e "$_entry" ] || [ -L "$_entry" ] || continue
        _base=$(basename "$_entry")
        case "$_base" in
            .|..|"$_ver")
                continue
                ;;
        esac
        if is_our_version_entry "$_entry"; then
            if ! remove_our_version_entry "$_entry"; then
                warn "Could not remove old version directory $_entry; re-run update or uninstall to clean it up."
            fi
        fi
    done
}

# Dependency checks & setup
find_uv() {
    if command -v uv >/dev/null 2>&1; then
        UV_BIN=$(command -v uv)
        return 0
    fi
    if [ -x "$HOME/.local/bin/uv" ]; then
        PATH="$HOME/.local/bin:$PATH"
        export PATH
        UV_BIN="$HOME/.local/bin/uv"
        return 0
    fi
    if [ -x "$HOME/.cargo/bin/uv" ]; then
        PATH="$HOME/.cargo/bin:$PATH"
        export PATH
        UV_BIN="$HOME/.cargo/bin/uv"
        return 0
    fi
    UV_BIN=""
    return 1
}

setup_uv_and_engine() {
    if ! find_uv; then
        if [ "${FOLIO_SKIP_DEPS:-0}" = "1" ]; then
            warn "uv is not installed (FOLIO_SKIP_DEPS=1; skipping installation and engine sync)."
            return 0
        fi

        warn "uv was not found (required by Folio's Python image engine)."
        if ask_yes_no "Install uv using Astral's official installer (${UV_INSTALL_URL})?" "y"; then
            info "Installing uv..."
            ensure_tmp_dir
            _uv_script="$TMP_DIR/uv-install.sh"
            if http_get_file "$UV_INSTALL_URL" "$_uv_script" && sh "$_uv_script"; then
                if find_uv; then
                    ok "Installed $("$UV_BIN" --version 2>/dev/null || printf 'uv')"
                else
                    warn "uv installer finished, but uv was not found in PATH or ~/.local/bin."
                    note "Install uv manually (${UV_INSTALL_URL}), then run: uv sync --project \"$CURRENT_LINK/engine\" --frozen --no-dev"
                    return 0
                fi
            else
                warn "Failed to install uv."
                note "Install manually: curl -LsSf ${UV_INSTALL_URL} | sh"
                note "Then run: uv sync --project \"$CURRENT_LINK/engine\" --frozen --no-dev"
                return 0
            fi
        else
            note "Skipping uv installation. Folio CLI works with --no-images, or install uv later:"
            note "  curl -LsSf ${UV_INSTALL_URL} | sh"
            note "  uv sync --project \"$CURRENT_LINK/engine\" --frozen --no-dev"
            return 0
        fi
    else
        ok "Found $("$UV_BIN" --version 2>/dev/null || printf 'uv') ($UV_BIN)"
    fi

    info "Syncing Python image engine (PyMuPDF)..."
    if "$UV_BIN" sync --project "$CURRENT_LINK/engine" --frozen --no-dev; then
        ok "Image engine environment ready ($CURRENT_LINK/engine/.venv)"
    else
        warn "Failed to sync the image engine environment."
        note "Retry with: uv sync --project \"$CURRENT_LINK/engine\" --frozen --no-dev"
    fi
}

check_webkitgtk() {
    _ldconfig=""
    if command -v ldconfig >/dev/null 2>&1; then
        _ldconfig="ldconfig"
    elif [ -x /sbin/ldconfig ]; then
        _ldconfig="/sbin/ldconfig"
    elif [ -x /usr/sbin/ldconfig ]; then
        _ldconfig="/usr/sbin/ldconfig"
    fi

    if [ -n "$_ldconfig" ]; then
        if "$_ldconfig" -p 2>/dev/null | grep -q 'libwebkit2gtk-4\.1'; then
            return 0
        fi
    fi

    if command -v ldd >/dev/null 2>&1 && [ -x "$CURRENT_LINK/bin/folio-app" ]; then
        _ldd_out=$(ldd "$CURRENT_LINK/bin/folio-app" 2>/dev/null || true)
        if printf '%s\n' "$_ldd_out" | grep -q 'libwebkit2gtk-4\.1' \
            && ! printf '%s\n' "$_ldd_out" | grep -q 'libwebkit2gtk-4\.1.*not found'; then
            return 0
        fi
    fi

    for _lib in \
        /usr/lib/libwebkit2gtk-4.1.so* \
        /usr/lib64/libwebkit2gtk-4.1.so* \
        /usr/lib/x86_64-linux-gnu/libwebkit2gtk-4.1.so*; do
        if [ -e "$_lib" ]; then
            return 0
        fi
    done

    return 1
}

# Sets PKG_MGR
detect_webkit_pkg_cmd() {
    PKG_MGR=""
    if command -v pacman >/dev/null 2>&1; then
        PKG_MGR="pacman"
    elif command -v apt-get >/dev/null 2>&1; then
        PKG_MGR="apt"
    elif command -v dnf >/dev/null 2>&1; then
        PKG_MGR="dnf"
    elif command -v zypper >/dev/null 2>&1; then
        PKG_MGR="zypper"
    fi
}

format_webkit_cmd() {
    _use_sudo="$1"
    if [ "$_use_sudo" -eq 1 ]; then
        case "$PKG_MGR" in
            pacman) printf 'sudo pacman -S --needed webkit2gtk-4.1' ;;
            apt)    printf 'sudo apt-get update && sudo apt-get install -y libwebkit2gtk-4.1-0' ;;
            dnf)    printf 'sudo dnf install -y webkit2gtk4.1' ;;
            zypper) printf 'sudo zypper install -y libwebkit2gtk-4_1-0' ;;
        esac
    else
        case "$PKG_MGR" in
            pacman) printf 'pacman -S --needed webkit2gtk-4.1' ;;
            apt)    printf 'apt-get update && apt-get install -y libwebkit2gtk-4.1-0' ;;
            dnf)    printf 'dnf install -y webkit2gtk4.1' ;;
            zypper) printf 'zypper install -y libwebkit2gtk-4_1-0' ;;
        esac
    fi
}

setup_webkitgtk() {
    if check_webkitgtk; then
        ok "WebKitGTK 4.1 runtime found"
        return 0
    fi

    detect_webkit_pkg_cmd
    warn "WebKitGTK 4.1 (libwebkit2gtk-4.1) was not found. The desktop app (folio-app) needs it; the CLI (folio-pdf) works without it."

    if [ -z "$PKG_MGR" ]; then
        note "Install WebKitGTK 4.1 with your distribution's package manager to use folio-app."
        return 0
    fi

    if [ "${FOLIO_SKIP_DEPS:-0}" = "1" ]; then
        note "FOLIO_SKIP_DEPS=1; skipping system package installation. To install manually, run:"
        note "  $(format_webkit_cmd 1)"
        return 0
    fi

    if [ "$(id -u)" -eq 0 ]; then
        _full_cmd=$(format_webkit_cmd 0)
    elif command -v sudo >/dev/null 2>&1; then
        _full_cmd=$(format_webkit_cmd 1)
    else
        note "sudo not found. Run as root to install WebKitGTK 4.1:"
        note "  $(format_webkit_cmd 0)"
        return 0
    fi

    if ask_yes_no "Install WebKitGTK 4.1 now with '${_full_cmd}'?" "n"; then
        info "Running ${_full_cmd}..."
        _rc=0
        if [ "$(id -u)" -eq 0 ]; then
            case "$PKG_MGR" in
                pacman) pacman -S --needed webkit2gtk-4.1 || _rc=$? ;;
                apt) apt-get update && apt-get install -y libwebkit2gtk-4.1-0 || _rc=$? ;;
                dnf) dnf install -y webkit2gtk4.1 || _rc=$? ;;
                zypper) zypper install -y libwebkit2gtk-4_1-0 || _rc=$? ;;
            esac
        else
            case "$PKG_MGR" in
                pacman) sudo pacman -S --needed webkit2gtk-4.1 || _rc=$? ;;
                apt) sudo apt-get update && sudo apt-get install -y libwebkit2gtk-4.1-0 || _rc=$? ;;
                dnf) sudo dnf install -y webkit2gtk4.1 || _rc=$? ;;
                zypper) sudo zypper install -y libwebkit2gtk-4_1-0 || _rc=$? ;;
            esac
        fi

        if [ "$_rc" -eq 0 ] && check_webkitgtk; then
            ok "Installed WebKitGTK 4.1"
        else
            warn "WebKitGTK 4.1 installation did not complete. Folio CLI is still installed and ready."
            note "To install WebKitGTK 4.1 later, run: ${_full_cmd}"
        fi
    else
        note "Skipped WebKitGTK 4.1. Folio CLI is still installed; to enable folio-app later, run:"
        note "  ${_full_cmd}"
    fi
}

# PATH check & shell-appropriate hint
bin_dir_on_path() {
    case ":${PATH:-}:" in
        *":${BIN_DIR}:"*|*":${BIN_DIR}/:"*)
            return 0
            ;;
        *)
            return 1
            ;;
    esac
}

path_hint_line() {
    _display_bin="$BIN_DIR"
    if [ -z "${FOLIO_PREFIX:-}" ]; then
        _display_bin="\$HOME/.local/bin"
    fi

    _sh_name=$(basename "${SHELL:-sh}")
    case "$_sh_name" in
        fish)
            if [ -z "${FOLIO_PREFIX:-}" ]; then
                printf 'fish_add_path "%s"\n' "\$HOME/.local/bin"
            else
                printf 'fish_add_path "%s"\n' "$BIN_DIR"
            fi
            ;;
        *)
            printf 'export PATH="%s:%s"\n' "$_display_bin" "\$PATH"
            ;;
    esac
}

path_rc_file() {
    _sh_name=$(basename "${SHELL:-sh}")
    case "$_sh_name" in
        bash) printf '%s/.bashrc' '~' ;;
        zsh)  printf '%s/.zshrc' '~' ;;
        fish) printf '%s/.config/fish/config.fish' '~' ;;
        *)    printf '%s/.profile' '~' ;;
    esac
}

warn_if_not_on_path() {
    if ! bin_dir_on_path; then
        warn "$BIN_DIR is not on your PATH."
        note "Add this line to $(path_rc_file) and restart your shell:"
        note "  $(path_hint_line)"
    fi
}

# TOML helpers for config.toml
toml_escape() {
    FOLIO_ESC="$1" awk 'BEGIN {
        s = ENVIRON["FOLIO_ESC"]
        gsub(/\\/, "\\\\", s)
        gsub(/"/, "\\\"", s)
        print s
    }'
}

read_config_vault() {
    [ -f "$CONFIG_FILE" ] || return 1
    awk '
    /^[[:space:]]*vault[[:space:]]*=/ {
        line = $0
        sub(/^[[:space:]]*vault[[:space:]]*=[[:space:]]*/, "", line)
        sub(/\r$/, "", line)
        if (substr(line, 1, 1) == "\"") {
            line = substr(line, 2)
            out = ""
            esc = 0
            for (i = 1; i <= length(line); i++) {
                ch = substr(line, i, 1)
                if (esc) {
                    out = out ch
                    esc = 0
                } else if (ch == "\\") {
                    esc = 1
                } else if (ch == "\"") {
                    print out
                    exit 0
                } else {
                    out = out ch
                }
            }
        } else if (substr(line, 1, 1) == "\047") {
            line = substr(line, 2)
            idx = index(line, "\047")
            if (idx > 0) {
                print substr(line, 1, idx - 1)
                exit 0
            }
        }
    }' "$CONFIG_FILE"
}

offer_config_setup() {
    if [ -f "$CONFIG_FILE" ]; then
        note "Existing config preserved at $CONFIG_FILE"
        return 0
    fi

    if [ "$ASSUME_YES" -eq 1 ] || ! is_interactive; then
        note "Skipping config setup (non-interactive). Create $CONFIG_FILE with: vault = \"/path/to/Obsidian\""
        return 0
    fi

    if ! read_prompt_line "Obsidian vault path for $CONFIG_FILE (leave empty to skip): "; then
        return 0
    fi

    _vault=$(printf '%s' "$PROMPT_REPLY" | sed 's/^[[:space:]]*//; s/[[:space:]]*$//')
    if [ -z "$_vault" ]; then
        note "Skipped config creation. You can create $CONFIG_FILE or configure it in folio-app later."
        return 0
    fi

    case "$_vault" in
        "~")
            _vault="$HOME"
            ;;
        \~/*)
            _vault="${HOME}/${_vault#\~/}"
            ;;
    esac

    if [ ! -d "$_vault" ]; then
        warn "Directory does not exist yet: $_vault (saving it to config anyway)."
    fi

    _escaped=$(toml_escape "$_vault")
    mkdir -p "$CONFIG_DIR"
    printf 'vault = "%s"\nfolder = "Articles"\n' "$_escaped" > "$CONFIG_FILE"
    ok "Created $CONFIG_FILE"
}

# Download release archive + SHA256SUMS for version $1 into $TMP_DIR and verify
download_and_extract_release() {
    _ver="$1"
    _asset="folio-${_ver}-${TARGET}.tar.gz"
    _archive_url="${DOWNLOAD_BASE_URL}/v${_ver}/${_asset}"
    _sums_url="${DOWNLOAD_BASE_URL}/v${_ver}/SHA256SUMS"

    ensure_tmp_dir
    _archive_path="$TMP_DIR/$_asset"
    _sums_path="$TMP_DIR/SHA256SUMS"

    info "Downloading Folio ${_ver} (${TARGET})..."
    if ! http_get_file "$_archive_url" "$_archive_path"; then
        die "Failed to download ${_archive_url}." \
            "Check your internet connection and verify release v${_ver} exists at ${REPO_URL}/releases."
    fi

    if ! http_get_file "$_sums_url" "$_sums_path"; then
        die "Failed to download ${_sums_url}." \
            "Check your internet connection and verify release v${_ver} includes SHA256SUMS."
    fi

    verify_checksum "$_archive_path" "$_sums_path"
    extract_and_validate "$_archive_path" "$_ver"
}

# Prepare archive from FOLIO_ARCHIVE (verify if FOLIO_SHA256SUMS set, extract, read VERSION)
prepare_local_archive() {
    _local_archive="$FOLIO_ARCHIVE"
    if [ ! -f "$_local_archive" ]; then
        die "FOLIO_ARCHIVE does not exist: $_local_archive" \
            "Check the path set in FOLIO_ARCHIVE."
    fi

    if [ -n "${FOLIO_SHA256SUMS:-}" ]; then
        verify_checksum "$_local_archive" "$FOLIO_SHA256SUMS"
    else
        warn "FOLIO_SHA256SUMS is unset; skipping checksum verification for local archive."
    fi

    extract_and_validate "$_local_archive" "$REQ_VERSION"
}

# Subcommands
cmd_install() {
    _existing=""
    if _existing=$(installed_version); then
        :
    else
        _existing=""
    fi

    if [ -n "${FOLIO_ARCHIVE:-}" ]; then
        prepare_local_archive
        _target_ver="$EXTRACTED_VERSION"

        if [ -n "$_existing" ] && [ "$_existing" = "$_target_ver" ] && [ "$FORCE" -eq 0 ]; then
            sync_links_and_launcher
            info "Folio ${_target_ver} is already installed at $CURRENT_LINK."
            note "Pass --force to reinstall."
            return 0
        fi
    else
        if [ -n "$REQ_VERSION" ]; then
            _target_ver="$REQ_VERSION"
        else
            info "Checking latest Folio release..."
            if ! _target_ver=$(fetch_latest_version 15); then
                die "Could not determine the latest Folio release from GitHub." \
                    "Check your internet connection, pass --version V explicitly, or see ${REPO_URL}/releases."
            fi
        fi

        if [ -n "$_existing" ] && [ "$_existing" = "$_target_ver" ] && [ "$FORCE" -eq 0 ]; then
            sync_links_and_launcher
            info "Folio ${_target_ver} is already installed at $CURRENT_LINK."
            note "Pass --force to reinstall."
            return 0
        fi

        download_and_extract_release "$_target_ver"
    fi

    info "Installing Folio ${_target_ver} to $INSTALL_ROOT..."
    install_extracted_release "$EXTRACTED_DIR" "$_target_ver"

    setup_uv_and_engine
    setup_webkitgtk
    offer_config_setup
    warn_if_not_on_path

    if [ -n "$_existing" ] && [ "$_existing" != "$_target_ver" ]; then
        ok "Folio ${_target_ver} installed (replaced ${_existing})."
    else
        ok "Folio ${_target_ver} installed."
    fi
}

cmd_update() {
    if ! _existing=$(installed_version); then
        die "Folio is not installed at $INSTALL_ROOT." \
            "Run the installer with 'install' (or no subcommand) to install Folio first."
    fi

    if [ -n "${FOLIO_ARCHIVE:-}" ]; then
        prepare_local_archive
        _latest="$EXTRACTED_VERSION"
    else
        info "Checking latest Folio release..."
        if ! _latest=$(fetch_latest_version 15); then
            die "Could not determine the latest Folio release from GitHub." \
                "Check your internet connection or try again later (${REPO_URL}/releases)."
        fi
    fi

    _cmp=$(semver_compare "$_existing" "$_latest")
    if [ "$_cmp" -eq 0 ]; then
        sync_links_and_launcher
        ok "Folio ${_existing} is already up to date."
        return 0
    elif [ "$_cmp" -eq 1 ]; then
        sync_links_and_launcher
        ok "Folio ${_existing} is already up to date (newer than ${_latest})."
        return 0
    fi

    info "Updating Folio from ${_existing} to ${_latest}..."
    if [ -z "${FOLIO_ARCHIVE:-}" ]; then
        download_and_extract_release "$_latest"
    fi

    install_extracted_release "$EXTRACTED_DIR" "$_latest"
    setup_uv_and_engine
    setup_webkitgtk
    warn_if_not_on_path

    ok "Updated Folio from ${_existing} to ${_latest}."
}

cmd_uninstall() {
    _found=0
    if [ -L "$CURRENT_LINK" ] || has_our_version_entries \
        || is_our_cli_symlink "$CLI_LINK" || is_our_app_symlink "$APP_LINK" \
        || is_our_cli_symlink "$LEGACY_CLI_LINK" \
        || is_our_desktop_entry "$DESKTOP_FILE" \
        || is_our_desktop_entry "$LEGACY_DESKTOP_FILE"; then
        _found=1
    fi

    if [ "$_found" -eq 0 ] && { [ "$PURGE" -eq 0 ] || { [ ! -e "$CONFIG_FILE" ] && [ ! -L "$CONFIG_FILE" ]; }; }; then
        info "Folio does not appear to be installed at $INSTALL_ROOT."
        return 0
    fi

    _prompt_msg="Uninstall Folio from $INSTALL_ROOT"
    if [ "$PURGE" -eq 1 ]; then
        _prompt_msg="${_prompt_msg} and remove config $CONFIG_FILE"
    fi
    _prompt_msg="${_prompt_msg}?"

    if ! ask_yes_no "$_prompt_msg" "y"; then
        note "Uninstall cancelled."
        return 0
    fi

    info "Uninstalling Folio..."

    if is_our_cli_symlink "$CLI_LINK"; then
        rm -f "$CLI_LINK"
        ok "Removed symlink $CLI_LINK"
    elif [ -e "$CLI_LINK" ] || [ -L "$CLI_LINK" ]; then
        warn "Skipping $CLI_LINK (does not point to $CURRENT_LINK/bin/folio)."
    fi

    if is_our_app_symlink "$APP_LINK"; then
        rm -f "$APP_LINK"
        ok "Removed symlink $APP_LINK"
    elif [ -e "$APP_LINK" ] || [ -L "$APP_LINK" ]; then
        warn "Skipping $APP_LINK (does not point to $CURRENT_LINK/bin/folio-app)."
    fi

    if is_our_cli_symlink "$LEGACY_CLI_LINK"; then
        rm -f "$LEGACY_CLI_LINK"
        ok "Removed legacy symlink $LEGACY_CLI_LINK"
    fi

    _updated_desktop_db=0
    if is_our_desktop_entry "$DESKTOP_FILE"; then
        rm -f "$DESKTOP_FILE"
        ok "Removed desktop entry $DESKTOP_FILE"
        _updated_desktop_db=1
    elif [ -e "$DESKTOP_FILE" ] || [ -L "$DESKTOP_FILE" ]; then
        warn "Skipping $DESKTOP_FILE (Exec does not point to $CURRENT_LINK/bin/folio-app)."
    fi

    if is_our_desktop_entry "$LEGACY_DESKTOP_FILE"; then
        rm -f "$LEGACY_DESKTOP_FILE"
        ok "Removed legacy desktop entry $LEGACY_DESKTOP_FILE"
        _updated_desktop_db=1
    fi

    cleanup_stale_desktop_temps

    if [ "$_updated_desktop_db" -eq 1 ] && [ -z "${FOLIO_PREFIX:-}" ] && command -v update-desktop-database >/dev/null 2>&1 && [ -d "$APPS_DIR" ]; then
        update-desktop-database "$APPS_DIR" >/dev/null 2>&1 || true
    fi

    if [ -z "$INSTALL_ROOT" ] || [ "$INSTALL_ROOT" = "/" ] || [ "$INSTALL_ROOT" = "$HOME" ]; then
        die "Refusing to remove unsafe install root: '$INSTALL_ROOT'" \
            "Check FOLIO_PREFIX / XDG_DATA_HOME."
    fi

    if [ -L "$CURRENT_LINK" ]; then
        rm -f "$CURRENT_LINK"
        ok "Removed $CURRENT_LINK"
    elif [ -e "$CURRENT_LINK" ]; then
        warn "Skipping $CURRENT_LINK (not a symlink)."
    fi

    for _tmp_cur in "$INSTALL_ROOT"/.current.tmp.*; do
        [ -e "$_tmp_cur" ] || [ -L "$_tmp_cur" ] || continue
        rm -f "$_tmp_cur"
    done

    if [ -d "$VERSIONS_DIR" ]; then
        for _entry in "$VERSIONS_DIR"/* "$VERSIONS_DIR"/.*; do
            [ -e "$_entry" ] || [ -L "$_entry" ] || continue
            _base=$(basename "$_entry")
            case "$_base" in
                .|..) continue ;;
            esac
            if is_our_version_entry "$_entry"; then
                if ! remove_our_version_entry "$_entry"; then
                    die "Failed to remove Folio version directory '$_entry'." \
                        "Close any running Folio processes or fix permissions and re-run uninstall."
                fi
            fi
        done
        remove_dir_if_empty "$VERSIONS_DIR" "versions directory"
    fi

    if [ -n "${FOLIO_PREFIX:-}" ]; then
        if [ -d "$BIN_DIR" ] && [ ! -L "$BIN_DIR" ]; then
            rmdir "$BIN_DIR" 2>/dev/null || true
        fi
        if [ -d "$APPS_DIR" ] && [ ! -L "$APPS_DIR" ]; then
            _has_desktop=0
            for _dentry in "$APPS_DIR"/*.desktop; do
                if [ -e "$_dentry" ] || [ -L "$_dentry" ]; then
                    _has_desktop=1
                    break
                fi
            done
            if [ "$_has_desktop" -eq 0 ] && [ -f "$APPS_DIR/mimeinfo.cache" ]; then
                rm -f "$APPS_DIR/mimeinfo.cache"
            fi
            rmdir "$APPS_DIR" 2>/dev/null || true
        fi
    fi

    if [ -d "$INSTALL_ROOT" ] || [ -L "$INSTALL_ROOT" ]; then
        remove_dir_if_empty "$INSTALL_ROOT" "install directory"
    fi

    if [ "$PURGE" -eq 1 ]; then
        if [ -z "$CONFIG_DIR" ] || [ "$CONFIG_DIR" = "/" ] || [ "$CONFIG_DIR" = "$HOME" ]; then
            die "Refusing to remove unsafe config dir: '$CONFIG_DIR'" \
                "Check XDG_CONFIG_HOME."
        fi
        if [ -e "$CONFIG_FILE" ] || [ -L "$CONFIG_FILE" ]; then
            rm -f "$CONFIG_FILE"
            ok "Removed config file $CONFIG_FILE"
        else
            note "Config file $CONFIG_FILE did not exist."
        fi
        if [ -d "$CONFIG_DIR" ] || [ -L "$CONFIG_DIR" ]; then
            remove_dir_if_empty "$CONFIG_DIR" "config directory"
        fi
    elif [ -f "$CONFIG_FILE" ]; then
        note "Kept config at $CONFIG_FILE (pass --purge to remove it)."
    fi

    note "Your Obsidian vault was not touched."
    ok "Folio uninstalled."
}

cmd_doctor() {
    _missing_required=0
    info "Folio doctor"

    # 1. Installed version & binary
    _inst=""
    if _inst=$(installed_version) && [ -x "$CURRENT_LINK/bin/folio" ]; then
        ok "Installed version: ${_inst} ($CURRENT_LINK)"
    else
        err "Installed version: not installed ($CURRENT_LINK)"
        _missing_required=1
    fi

    if is_our_cli_symlink "$CLI_LINK" && [ -x "$CLI_LINK" ]; then
        ok "CLI symlink: $CLI_LINK"
    elif [ -e "$CLI_LINK" ] || [ -L "$CLI_LINK" ]; then
        err "CLI symlink: $CLI_LINK does not point to this Folio installation"
        _missing_required=1
    else
        err "CLI symlink: missing ($CLI_LINK)"
        note "Fix: re-run install.sh install (or install.sh update) to create $CLI_LINK"
        _missing_required=1
    fi

    # 2. Latest version (informational; offline / unreleased does not fail doctor)
    if _latest=$(fetch_latest_version 5); then
        if [ -n "$_inst" ]; then
            _cmp=$(semver_compare "$_inst" "$_latest")
            if [ "$_cmp" -lt 0 ]; then
                warn "Latest version: ${_latest} (update available; run install.sh update)"
            else
                ok "Latest version: ${_latest} (up to date)"
            fi
        else
            note "Latest version: ${_latest}"
        fi
    else
        note "Latest version: unavailable (offline or no release published)"
    fi

    # 3. uv
    if find_uv; then
        _uv_ver=$("$UV_BIN" --version 2>/dev/null || printf 'uv')
        ok "uv: ${_uv_ver} ($UV_BIN)"
    else
        err "uv: missing (install: curl -LsSf ${UV_INSTALL_URL} | sh)"
        _missing_required=1
    fi

    # 4. Engine venv
    if [ -d "$CURRENT_LINK/engine/.venv" ]; then
        ok "Engine venv: present ($CURRENT_LINK/engine/.venv)"
    else
        err "Engine venv: missing ($CURRENT_LINK/engine/.venv)"
        if [ -f "$CURRENT_LINK/engine/pyproject.toml" ]; then
            note "Fix: uv sync --project \"$CURRENT_LINK/engine\" --frozen --no-dev"
        fi
        _missing_required=1
    fi

    # 5. WebKitGTK 4.1 (optional for CLI, required for folio-app)
    if check_webkitgtk; then
        ok "WebKitGTK 4.1: present"
    else
        detect_webkit_pkg_cmd
        if [ -n "$PKG_MGR" ]; then
            warn "WebKitGTK 4.1: missing (needed for folio-app; CLI works without it; install: $(format_webkit_cmd 1))"
        else
            warn "WebKitGTK 4.1: missing (needed for folio-app; CLI works without it)"
        fi
    fi

    # 6. PATH status & resolved folio-pdf command
    if bin_dir_on_path; then
        ok "PATH: $BIN_DIR is on PATH"
    else
        warn "PATH: $BIN_DIR is not on PATH (add to $(path_rc_file): $(path_hint_line))"
    fi

    _path_cmd=$(command -v folio-pdf 2>/dev/null || true)
    if [ -n "$_path_cmd" ]; then
        _path_cmd_is_ours=0
        if is_our_cli_symlink "$_path_cmd" || path_equals_our_target "$_path_cmd" "current/bin/folio"; then
            _path_cmd_is_ours=1
        elif command -v readlink >/dev/null 2>&1 && [ -e "$CURRENT_LINK/bin/folio" ]; then
            _cmd_real=$(readlink -f "$_path_cmd" 2>/dev/null || true)
            _our_real=$(readlink -f "$CURRENT_LINK/bin/folio" 2>/dev/null || true)
            if [ -n "$_cmd_real" ] && [ -n "$_our_real" ] && [ "$_cmd_real" = "$_our_real" ]; then
                _path_cmd_is_ours=1
            fi
        fi
        if [ "$_path_cmd_is_ours" -eq 1 ]; then
            ok "Command on PATH: folio-pdf -> $_path_cmd"
        else
            warn "PATH: folio-pdf resolves to $_path_cmd, which is not this Folio installation ($CLI_LINK)"
        fi
    fi

    # 7. Config & vault
    if [ -f "$CONFIG_FILE" ]; then
        _vault=$(read_config_vault || true)
        if [ -n "$_vault" ]; then
            if [ -d "$_vault" ]; then
                ok "Config: $CONFIG_FILE (vault: $_vault)"
            else
                warn "Config: $CONFIG_FILE (vault path does not exist: $_vault)"
            fi
        else
            note "Config: $CONFIG_FILE (vault not set)"
        fi
    else
        note "Config: $CONFIG_FILE (not created)"
    fi

    if [ "$_missing_required" -ne 0 ]; then
        die "One or more required components are missing." \
            "Review the errors above and re-run the installer if needed."
    fi

    ok "All required checks passed."
}

main() {
    init_colors
    setup_traps
    parse_args "$@"
    check_platform
    init_paths

    case "$CMD" in
        install)   cmd_install ;;
        update)    cmd_update ;;
        uninstall) cmd_uninstall ;;
        doctor)    cmd_doctor ;;
    esac
}

main "$@"
