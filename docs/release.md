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
Folio-Setup.exe       # Windows setup program (Inno Setup), fixed name
SHA256SUMS            # "<sha256>  <file name>" lines, one per release asset
```

`Folio-Setup.exe` keeps the same fixed name on every release so
`https://github.com/GustavoCardilho/folio/releases/latest/download/Folio-Setup.exe`
is a permanent link, and its hash is listed in `SHA256SUMS`.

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
| Setup program files | — | `%LOCALAPPDATA%\Programs\FolioSetup` (uninstaller and stored `install.ps1`) |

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

## Windows setup program

`Folio-Setup.exe` is an Inno Setup per-user wrapper around `install.ps1`
(no administrator rights; English and Brazilian Portuguese), built from
`packaging/windows/folio-setup.iss` by `scripts/build-setup.ps1`.

- **Install**: bundles the Windows release `.zip`, `SHA256SUMS` and
  `install.ps1`, extracts them to a temporary directory, and runs
  `install.ps1 install -Yes -Force` with `FOLIO_ARCHIVE` and
  `FOLIO_SHA256SUMS` pointing at the extracted files. Layout, `PATH`,
  runtime dependencies and the Start Menu shortcut stay implemented in one
  place. A non-zero exit fails setup and leaves no Installed apps entry;
  a missing runtime dependency (such as an offline install) is shown as a
  warning at the end.
- **Setup folder**: the uninstaller and a copy of `install.ps1` live in
  `%LOCALAPPDATA%\Programs\FolioSetup`, outside the install root so
  uninstall can remove `%LOCALAPPDATA%\Programs\Folio` cleanly.
- **Uninstall**: removing Folio from **Windows Settings > Apps** runs the
  stored `install.ps1 uninstall -Yes`. Settings (`%APPDATA%\folio\config.toml`)
  and notes are kept, and uninstall still succeeds if Folio was already
  removed with the PowerShell script. If the stored script is missing while
  `current\` or `versions\` remains, uninstall fails and tells the user to run
  `Folio-Setup.exe` again to repair the install, then uninstall.
- **Leftover entry**: `install.ps1 uninstall` removes Folio but not the setup
  folder or the Installed apps entry. Someone who installed with
  `Folio-Setup.exe` should uninstall from Windows Settings; after using the
  script, they remove the leftover entry there too.
- **Updating**: running a newer `Folio-Setup.exe` updates Folio and its
  Installed apps entry. Updating through `install.ps1` updates Folio in
  place, but does not refresh the version shown in Windows Installed apps.
- **Release gate**: the release workflow runs a smoke test against
  `Folio-Setup.exe` and only publishes the GitHub Release if it passes.
  `scripts/test-setup-user.ps1` repeats it as a Windows user without
  administrator rights, updating from the published release, and opens the app:
  the build machine runs as an administrator, which hid that 0.4.0 to 0.5.0
  could not be installed by ordinary users and that 0.5.0 did not open.
