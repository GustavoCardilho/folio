# Windows setup program

Status: approved (the owner delegated the decisions). Date: 2026-12-22.

## Why

Installing Folio takes a PowerShell one-liner. People who do not use a terminal
need a file they can download and double-click. The release workflow already
builds the Windows binaries, so it can also produce that file.

## Goals

- `Folio-Setup.exe` on every GitHub Release: per user, no administrator rights,
  English and Brazilian Portuguese, normal entry in "Installed apps".
- Same result as `install.ps1`, and both can update the other's install. The
  script can also remove Folio when the setup program installed it, but leaves the
  "Installed apps" entry; uninstalling from Windows Settings clears it.
- The release is published only if the setup program passes a smoke test.

Not goals: code signing, an offline installer (uv and the image engine are
still downloaded), a Linux package, automatic updates.

## Approaches

1. **Wrapper around `install.ps1` (chosen).** Inno Setup carries the release zip,
   its checksum and `install.ps1`, and runs the script hidden. One implementation
   of the layout, PATH, dependencies and shortcut.
2. Native Inno Setup install. Would duplicate all of that logic, and copying into
   `current\` writes through the junction into an older version's folder.
3. Tauri's NSIS bundle. Installs only the app: no CLI, no engine, other layout.

## Design

- Source: `packaging/windows/folio-setup.iss`; built by
  `scripts/build-setup.ps1 -Archive <zip> -OutDir <dir>`, which finds `ISCC.exe`
  (Inno Setup 6.7.1 is preinstalled on `windows-latest`).
- Output name is always `Folio-Setup.exe`, so
  `https://github.com/GustavoCardilho/folio/releases/latest/download/Folio-Setup.exe`
  is a permanent link. It is listed in `SHA256SUMS`.
- Setup's own files (uninstaller, `install.ps1`) live in
  `%LOCALAPPDATA%\Programs\FolioSetup`, outside the install root, because
  `install.ps1 uninstall` may delete the root while the uninstaller runs.
- Install: extract zip, `SHA256SUMS` and `install.ps1` to `{tmp}`; run Windows
  PowerShell with `FOLIO_ARCHIVE`, `FOLIO_SHA256SUMS` and `install -Yes -Force`.
  Non-zero exit: setup fails, shows the reason and where the log is, and leaves no
  "Installed apps" entry. A missing dependency (offline, for example) is only a
  warning, shown at the end: text conversion works, figures do not yet.
- Uninstall: runs the stored `install.ps1 uninstall -Yes`. Settings and notes stay.
  It also succeeds when Folio was already removed with the script. If the stored
  script is missing and Folio's files remain, it stops and says to run
  `Folio-Setup.exe` again to repair the install, then uninstall.
- "Open Folio" at the end goes through Explorer, so the app gets the refreshed
  PATH and finds a uv installed moments earlier.
- The file is not signed: SmartScreen may warn. The README says so.
