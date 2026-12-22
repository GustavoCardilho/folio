<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/folio-logo-dark.png">
    <img src="docs/assets/folio-logo-light.png" alt="Folio" width="166">
  </picture>
</p>

# Folio

A Swiss-army knife for PDFs that runs on your computer. Turn digital articles
(English and Portuguese) into clean, editable Markdown notes; read, merge,
split, organize, rotate, number, watermark, protect and unlock PDFs; and ask
for any of it in a chat, using the AI agent you already have.
[Obsidian](https://obsidian.md) is an optional integration, not a requirement.

| | |
|---|---|
| **Convert** | PDF articles to Markdown, with headings, tables, figures, footnotes, references and metadata, as many files as you want at once |
| **Read** | PDFs (search, zoom, copy text, password) and Markdown notes, on their own or beside what you are doing |
| **Organize** | Merge, split, extract, reorder, duplicate, delete and rotate pages |
| **Edit** | Watermarks (text or image) and page numbers, with a live preview |
| **Secure** | Add a password (AES-256), or remove one you know |
| **Ask Folio** | A chat run by Claude Code, Codex or Antigravity with your own login |
| **Automate** | Rules ("when a note is ready, summarize it") and visual flows with AI steps |

Your originals are never changed: every tool writes a new file.

```
article.pdf  ──►  folio-pdf  ──►  Notes/Articles/Article Title.md
                                  Notes/Articles/assets/article-title/fig-1.png
```

- **Rust** reads the text: fonts, sizes, styles and positions, then rebuilds
  the article's structure (columns, reading order, headings, paragraphs,
  tables, footnotes, references).
- **Python** (PyMuPDF) reads the images: embedded pictures and vector
  charts, each paired with its caption.
- Works on **Linux** and **Windows**, from the **command line** or a small
  **desktop app**. Everything runs locally, except what you send to an AI agent.

> Folio is for PDFs that contain real text (exported from Word, LaTeX, a
> journal site...). Scanned PDFs, where pages are photos, are not supported yet.

## Install

One command, or on Windows a setup program you double-click. Either way you get
the latest release and what Folio needs to run, `folio-pdf` goes on your PATH and
Folio is added to your app menu.

**Linux** (x86_64):

```sh
curl -fsSL https://raw.githubusercontent.com/GustavoCardilho/folio/main/install.sh | sh
```

**Windows** (x86_64, no admin needed):

Download [Folio-Setup.exe](https://github.com/GustavoCardilho/folio/releases/latest/download/Folio-Setup.exe)
and double-click it to install. The installer is not signed yet, so Windows
SmartScreen may show a warning (**More info** > **Run anyway**); you can
check the file against `SHA256SUMS` on the release page, and an internet
connection is needed during setup for the image engine.

Or, from PowerShell:

```powershell
irm https://raw.githubusercontent.com/GustavoCardilho/folio/main/install.ps1 | iex
```

Open a new terminal afterwards and check:

```sh
folio-pdf --version
```

What the installer takes care of:

| | Linux | Windows |
|---|---|---|
| Folio CLI + desktop app | `~/.local/share/folio`, commands in `~/.local/bin` | `%LOCALAPPDATA%\Programs\Folio`, added to your user PATH |
| [uv](https://docs.astral.sh/uv/) (runs the image engine; brings its own Python) | installed if missing | installed if missing |
| Desktop app runtime | WebKitGTK 4.1 (offers the right package for pacman/apt/dnf/zypper) | WebView2 (already on Windows 10/11) |
| Launcher | app menu entry | Start Menu shortcut |
| Download check | SHA-256 verified | SHA-256 verified |

## Update, check, uninstall

Folio uses [semantic versions](https://semver.org) (`MAJOR.MINOR.PATCH`). The
same script updates it: it compares your version with the latest release and
only downloads when there is a newer one.

**Linux:**

```sh
curl -fsSL https://raw.githubusercontent.com/GustavoCardilho/folio/main/install.sh | sh -s -- update
curl -fsSL https://raw.githubusercontent.com/GustavoCardilho/folio/main/install.sh | sh -s -- doctor
curl -fsSL https://raw.githubusercontent.com/GustavoCardilho/folio/main/install.sh | sh -s -- install --version 0.1.0
curl -fsSL https://raw.githubusercontent.com/GustavoCardilho/folio/main/install.sh | sh -s -- uninstall
```

**Windows:**

Run a newer [Folio-Setup.exe](https://github.com/GustavoCardilho/folio/releases/latest/download/Folio-Setup.exe)
to update, or uninstall from **Windows Settings > Apps** (your settings and
notes are kept). If you installed with `Folio-Setup.exe`, uninstall from Windows
Settings; if you used the script to uninstall instead, remove the leftover
**Folio** entry there too.

Or from PowerShell:

```powershell
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/GustavoCardilho/folio/main/install.ps1))) update
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/GustavoCardilho/folio/main/install.ps1))) doctor
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/GustavoCardilho/folio/main/install.ps1))) install -Version 0.1.0
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/GustavoCardilho/folio/main/install.ps1))) uninstall
```

| Command | What it does |
|---|---|
| `install` | Install the latest version (or `--version` / `-Version`). Default. |
| `update` | Install the latest release if it is newer than yours. |
| `doctor` | Show installed and latest versions and check every dependency. Changes nothing. |
| `uninstall` | Remove Folio. Add `--purge` / `-Purge` to also delete its settings. Your vault is never touched. |

## Use it, step by step

### 1. Tell Folio where to keep your notes (once)

The install command offers to do this for you. If you used `Folio-Setup.exe`, the
desktop app asks the first time you open it. To do it by hand, create the config
file:

- Linux: `~/.config/folio/config.toml`
- Windows: `%APPDATA%\folio\config.toml`

```toml
vault = "/home/you/Documents/Folio"  # any folder, or an Obsidian vault
folder = "Articles"                  # subfolder for converted notes
```

You can also skip this and pass `--vault` on every command. The desktop app
asks for the folder the first time (one click picks `Documents/Folio`) and saves
it in the same file.

### 2a. Convert with the desktop app

1. Open **Folio** from the app menu / Start Menu (or run `folio-app`).
2. Pick where to keep your notes the first time.
3. Drag PDFs onto the window (or click **Escolher arquivos**).
4. Click **Ler** next to a finished file to read the note in Folio, or
   **Abrir no Obsidian** if that integration is on.

There is no limit on the number of files: drop whole folders, subfolders
included. Folio queues them and converts 2 to 6 at a time, depending on your
machine. You can cancel what is still waiting and retry everything that failed.

The **Leitor de Markdown** tool lists the notes in your destination folder and
opens any `.md` file from your computer. It is read-only, and never runs
scripts or loads remote content from a note.

### 2b. Convert from the command line

```sh
# one article
folio-pdf convert ~/Downloads/paper.pdf

# a whole folder (subfolders included), 4 at a time
folio-pdf convert ~/Downloads/papers/ --jobs 4

# another vault or folder
folio-pdf convert paper.pdf --vault ~/Obsidian --folder "Reading/Papers"
```

Each PDF becomes `<vault>/<folder>/<Article title>.md`, and its figures go to
`<vault>/<folder>/assets/<article-title>/`.

### Merge PDFs

In the app, open **Mesclar PDFs**, drop files or folders, put them in order
(drag, or use the arrows) and click **Mesclar**. From the command line, the
order of the arguments is the order of the result:

```sh
folio-pdf merge cover.pdf chapters/ appendix.pdf --output book.pdf
```

The originals are never changed. Links, annotations, form fields and bookmarks
are kept, and each file becomes a bookmark. `--force` replaces an existing
output, but never one of the inputs.

Not kept: attachments, page labels, accessibility tags, XFA forms and document
scripts. Digital signatures stop being valid, and Folio tells you when that
happens. Unlock PDFs that need a password before merging them. The result is
built in memory, so merging many gigabytes needs about as much RAM.

### Other PDF tools

Each one is a page in the app and a command. Page ranges look like `1-3, 5, 8-`.

```sh
folio-pdf split report.pdf --ranges "1-3, 4-10" --output parts/   # or --every 10, --each-page, --extract "2, 5-7"
folio-pdf organize report.pdf --pages "3, 1, 2:right, 5-" --output new.pdf
folio-pdf rotate scan.pdf --turn right --pages "2-4" --output upright.pdf
folio-pdf watermark report.pdf --text "DRAFT" --output draft.pdf
folio-pdf number report.pdf --template "{n} of {total}" --pages "2-" --output numbered.pdf
folio-pdf protect report.pdf --output locked.pdf                  # asks for the password
folio-pdf unlock locked.pdf --output open.pdf
folio-pdf info report.pdf
folio-pdf text report.pdf --pages 1-2
```

Passwords are typed, or read with `--password-stdin` or `--password-file`, never
passed as arguments. A PDF opened with a password keeps it in every result; only
`unlock` removes it, and it needs the right one. Every command takes `--json`.

### Ask Folio

Click the mascot, or press `Ctrl+J`. Folio uses an agent that is already
installed and signed in on your computer, so there is no API key to set up:

| Agent | Linux | Windows |
|---|---|---|
| [Claude Code](https://claude.com/claude-code) | yes | yes |
| [Codex](https://developers.openai.com/codex) | yes | not yet |
| [Antigravity](https://antigravity.google) | yes | not yet |

The agent works through `folio-pdf`, following
[a skill](skills/folio/SKILL.md) that Folio gives it, and the app shows each step
as it happens. It can read the files and folders in the conversation, create new
files and notes, and open results for you. It cannot delete or replace files, or
run other programs, and passwords never go through the chat. What you write, and
what the agent reads, is sent to its provider under your account.

### Rules and flows

In **Agentes de IA > Gatilhos**, a rule is one sentence: when something happens,
ask the AI for something. In **Fluxos**, draw longer sequences: a PDF arrives in a
folder, the AI decides what it is, articles become notes with a summary, invoices
are numbered and filed. Flows can wait for your approval, and ask for passwords
when they run instead of storing them. They run while Folio is open.

You can also describe a flow in the chat. What the AI creates arrives turned off,
for you to review. Terminal users have `folio-pdf workflow`.

### 3. Open the note

You get a note like this, ready to edit:

```markdown
---
title: Adaptive Indexing for Low-Latency Document Streams
authors:
  - Elena Vance
  - Marcus Chen
year: 2025
doi: 10.1234/folio.2025.0042
keywords:
  - document indexing
lang: en
source: paper.pdf
source_id: 9f2c…            # SHA-256 of the PDF, so Folio recognizes it later
tags: [article]
---

# Adaptive Indexing for Low-Latency Document Streams

> [!abstract] Abstract
> Continuous document ingestion pipelines must serve ...

## 1. Introduction

Users expect newly published material to become searchable in *near-real-time* ...[^1]

![[assets/adaptive-indexing-for-low-latency-document-streams/fig-1.png]]
*Figure 1: Visibility latency per workload.*

## References

- [1] P. O'Neil et al. The log-structured merge-tree. *Acta Informatica*, 1996.

[^1]: Measured on commodity hardware.
```

### Options

| Option | Effect |
|---|---|
| `--vault <dir>` | Vault root (overrides the config file). |
| `--folder <name>` | Folder inside the vault (default `Articles`). |
| `--overwrite` | Replace a note converted earlier from the same PDF, recognized by its content and not by its file name. **Without it, Folio never overwrites a note**, so your edits are safe. If several notes come from the same PDF (a copy you annotated, for example), none is touched. |
| `--no-images` | Text only, no figure extraction. |
| `--keep-alignment` | Keep centered/right-aligned paragraphs as HTML (`<p align="center">`). Off by default to keep notes easy to edit. |
| `--crossref` | Fill missing title/authors/year from [CrossRef](https://www.crossref.org). Sends **only the DOI**; nothing else leaves your machine. |
| `--jobs <n>` | Files converted in parallel. |

`folio-pdf inspect paper.pdf` prints every text fragment Folio read (font, size,
style, position) as JSON, which helps explain an odd conversion.

## Troubleshooting

- **A table came out wrong**: tables become Markdown tables, with merged
  headers repeated over each column. When Folio is not sure of the rows and
  columns, it keeps the text as it is. Sideways tables are not rebuilt, and a
  table that continues on the next page becomes two.
- **Notes have no figures**: run `doctor`; the image engine needs `uv`. Folio
  still converts the text and prints a warning.
- **`folio-pdf: command not found`**: open a new terminal. On Linux, make sure
  `~/.local/bin` is on your PATH (`doctor` tells you the exact line to add).
- **The desktop app does not start on Linux**: WebKitGTK 4.1 is missing; run
  `doctor` and install the package it names.
- **"note already exists"**: you converted that PDF before. Use `--overwrite`
  to replace it, or delete the old note.

## Build from source

Requires Rust (stable), [uv](https://docs.astral.sh/uv/) and, for the
desktop app, [bun](https://bun.sh) plus the
[Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your OS.
Building on Windows also needs the Visual Studio Build Tools and LLVM (MuPDF is
compiled from source).

```sh
git clone https://github.com/GustavoCardilho/folio
cd folio
cargo build --release -p folio-cli          # CLI at target/release/folio
cd app && bun install && bun run tauri dev  # desktop app
```

When run from a source checkout, the CLI finds the image engine in `python/`
automatically.

## Development

```sh
cargo test --workspace            # Rust: text engine, layout, writer, CLI, app
cd app && bun test                # app interface
cd python && uv run pytest        # Python image engine
scripts/compare-fixtures.sh       # convert fixtures/*.pdf and diff with the expected notes
```

Architecture and decisions: [`docs/superpowers/specs/`](docs/superpowers/specs/).
Release and installer contract: [`docs/release.md`](docs/release.md).
Commit conventions: [`CONTRIBUTING.md`](CONTRIBUTING.md).

## Releasing

```sh
scripts/bump-version.sh 0.2.0     # updates VERSION, Cargo, Tauri, package.json, pyproject
git commit -am "chore: release v0.2.0"
git tag v0.2.0
git push --follow-tags
```

The tag starts the release workflow: it builds Linux and Windows packages,
tests both installers against them, and only then publishes the GitHub Release
with `SHA256SUMS`. Users get it with the installer's `update` command.

## License

[AGPL-3.0-only](LICENSE).
