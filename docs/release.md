# Releases and installation contract

This is the contract shared by the release workflow (`.github/workflows/release.yml`)
and the installers (`install.sh`, `install.ps1`). Change it here first.

## Versioning

- One SemVer version for everything, stored in `VERSION` and mirrored in
  `Cargo.toml`, `app/src-tauri/tauri.conf.json`, `app/package.json` and
  `python/pyproject.toml`. `scripts/bump-version.sh <x.y.z>` updates all of
  them; `scripts/bump-version.sh --check` verifies they agree.
- A release is a git tag `v<version>` on `main`. Pushing the tag triggers the
  release workflow, which fails if the tag does not equal `VERSION`.
- `folio-pdf --version` (and `folio --version` on Windows) prints `folio <version>`.
  The underlying binary stays `bin/folio` so installers and smoke tests keep a
  stable version contract; usage and help output reflect the command name invoked.

## Targets

| Target triple | Runner | Archive |
|---|---|---|
| `x86_64-unknown-linux-gnu` | `ubuntu-22.04` (glibc 2.35 baseline) | `.tar.gz` |
| `x86_64-pc-windows-msvc` | `windows-latest` | `.zip` |

## Release assets

For version `V` (no leading `v`):

```
folio-V-x86_64-unknown-linux-gnu.tar.gz
folio-V-x86_64-pc-windows-msvc.zip
SHA256SUMS            # "<sha256>  <file name>" lines, one per archive
```

Each archive contains a single top-level folder `folio-V/`:

```
folio-V/
  VERSION                 # "V\n"
  LICENSE
  README.md
  bin/
    folio[.exe]           # CLI binary
    folio-app[.exe]       # desktop app (Tauri, frontend embedded)
  engine/                 # Python image engine, a uv project
    pyproject.toml
    uv.lock
    .python-version       # pins the Python uv provisions (wheels must exist for it)
    src/folio_images/...
  share/
    folio.png             # 128x128 app icon
    folio-pdf.desktop     # Linux only; visible Name=Folio; Exec/Icon placeholders
                          # @BIN@ and @ICON@ the installer substitutes
```

The CLI finds the engine at `<bin>/../engine` (see `crates/folio-cli/src/engine.rs`),
so the folder layout must be kept intact after extraction. Because the binary
inside the archive stays `bin/folio[.exe]`, current installers also install
`0.3.0` and older archives (`install.sh` accepts legacy `share/folio.desktop` as
a fallback template; `install.ps1` creates `bin\folio-pdf.exe` as a hard link
to `bin\folio.exe`, falling back to a copy, for every archive).

## Installed layout

| | Linux | Windows |
|---|---|---|
| Install root | `${XDG_DATA_HOME:-~/.local/share}/folio` | `%LOCALAPPDATA%\Programs\Folio` |
| Release files | `<root>/current/` (replaced on update) | `<root>\current\` |
| Commands on PATH | symlinks `~/.local/bin/folio-pdf` (`-> <root>/current/bin/folio`), `~/.local/bin/folio-app` (no `folio` symlink) | `<root>\current\bin` added to the user `PATH` (`folio-pdf.exe` hard-linked or copied from `folio.exe`, plus `folio.exe` and `folio-app.exe`) |
| Launcher | `~/.local/share/applications/folio-pdf.desktop` (visible name `Folio`) | Start Menu shortcut `Folio.lnk` |
| Installed version | `<root>/current/VERSION` | `<root>\current\VERSION` |
| Config (shared CLI/app) | `${XDG_CONFIG_HOME:-~/.config}/folio/config.toml` | `%APPDATA%\folio\config.toml` |

Coexistence and safe cleanup rules:

- On Linux, an entry is provably ours only when its target is exactly
  `<root>/current/bin/folio` (for CLI symlinks) or `<root>/current/bin/folio-app`
  (for `folio-app` and desktop `Exec=`), matching either the configured or
  canonicalized `<root>`. Relative `Exec=` targets (such as `Exec=folio %U`) are
  never ours.
- Before switching `current`, `install.sh` checks destinations: a foreign
  `folio-pdf` (file, link, or directory) aborts the install without modifying
  anything; a foreign `folio-app` or `folio-pdf.desktop` is skipped with a
  warning. Updating or re-running `install`/`update` on the same version repairs
  links/launcher and removes legacy `~/.local/bin/folio` and
  `~/.local/share/applications/folio.desktop` only when they are provably ours.
- `uninstall` removes only entries owned by Folio (`current`, valid Folio
  version folders plus `.staging-*`/`.old-*` inside `versions`, and our
  symlinks/launcher), removing `versions` and `<root>` only if empty (keeping
  symlinks untouched).
- `uninstall --purge` removes only `config.toml` and removes the config folder
  (`${XDG_CONFIG_HOME:-~/.config}/folio` or `%APPDATA%\folio`) only if empty,
  so files from other applications in that folder are preserved.
- `doctor` checks `folio-pdf` and warns if `folio-pdf` on `PATH` does not
  resolve to this installation.

## Runtime dependencies

- `uv` (runs the image engine; it provisions Python itself). Installers install
  it with Astral's official installer when missing, then run
  `uv sync --project <root>/current/engine --frozen --no-dev` so PyMuPDF is downloaded at
  install time instead of on first conversion.
- Desktop app: WebKitGTK 4.1 on Linux (`libwebkit2gtk-4.1`), WebView2 runtime
  on Windows (preinstalled on Windows 10/11; installers check and offer the
  Evergreen bootstrapper otherwise).
- The CLI works without the desktop runtime.

## Installer commands

Both installers accept the same subcommands and options:

```
install   [--version V]   default; installs latest or V
update                    install the latest release if newer than installed
uninstall [--purge]       remove files, PATH entry, launcher; --purge also config
doctor                    report versions, dependencies and PATH; no changes
--yes                     do not prompt (assume yes)
```

One-liners (the script is downloaded from `main`, the binaries from Releases):

```sh
curl -fsSL https://raw.githubusercontent.com/GustavoCardilho/folio/main/install.sh | sh
curl -fsSL https://raw.githubusercontent.com/GustavoCardilho/folio/main/install.sh | sh -s -- update
```

```powershell
irm https://raw.githubusercontent.com/GustavoCardilho/folio/main/install.ps1 | iex
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/GustavoCardilho/folio/main/install.ps1))) update
```

Latest version lookup: `https://api.github.com/repos/GustavoCardilho/folio/releases/latest`
(`tag_name`), falling back to following the redirect of
`https://github.com/GustavoCardilho/folio/releases/latest` when rate-limited.
Downloads: `https://github.com/GustavoCardilho/folio/releases/download/vV/<asset>`.
Every archive is verified against `SHA256SUMS` before anything is replaced.
