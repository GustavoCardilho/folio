# Folio — PDF articles to editable Obsidian notes

Date: 2026-12-21
Status: awaiting owner approval

## Intent

Editing PDFs is painful. The owner wants to bring **digital (born-digital, not
scanned) academic articles** into an **Obsidian vault** as clean, editable
Markdown notes, rebuilt from the PDF's text and images, keeping as much of the
original structure and formatting as Markdown can honestly carry (headings,
emphasis, alignment, figures, metadata).

Success: drop an article PDF in, get a note that reads like the article, with
its figures next to the right paragraphs, that the owner can edit freely in
Obsidian without fighting HTML soup.

## Goals

- Convert one or many digital PDF articles into Obsidian Markdown notes.
- Preserve structure: title, authors, abstract, section headings (with levels),
  paragraphs in correct reading order (including two-column layouts), lists,
  footnotes, references section.
- Preserve inline formatting: bold, italic, superscript/subscript where
  detectable, monospace.
- Preserve alignment *as meaning*: centered blocks (title, captions, equations)
  are recognized; only rendered with HTML when there is no Markdown equivalent.
- Extract figures: embedded raster images **and** vector figures (charts,
  diagrams) by rendering their region; attach each to its caption.
- Carry PDF metadata into YAML frontmatter (title, authors, year, DOI,
  keywords, page count, fonts used, source file).
- Usable from a CLI and from a simple desktop UI.

## Non-goals

- Scanned PDFs / OCR (owner's PDFs are digital). May come later as an optional
  backend; the architecture must not prevent it.
- Pixel-perfect visual reproduction of the PDF.
- Converting Markdown back to PDF.
- Perfect table and math reconstruction in v1 (see "Left to the builder").

## Anti-goals (would be a failure even if it "works")

- Notes full of `<span style=...>` / `<div>` wrappers: unreadable and hard to
  edit in Obsidian. HTML is the last resort, not the default.
- Running headers/footers and page numbers leaking into the body text.
- Two-column articles coming out with lines interleaved across columns.
- Hyphenated line breaks left in the text ("informa- tion").

## Constraints

- **Rust reads text, Python reads images.** This split is the owner's decision.
- Runs locally; no PDF content leaves the machine.
- Toolchain available: Rust 1.100 (cargo), Python 3.14, `uv`.
- Git: one commit per change, messages in English, **no co-author trailers**,
  author is the owner only.
- Implementation work is delegated to Antigravity agents orchestrated with
  Orca; Claude coordinates and reviews.

## Approaches considered

| Option | What | Trade-off |
|---|---|---|
| **A. Rust text + Python images (chosen)** | Rust extracts characters with font/size/flags/position and does layout analysis; Python extracts raster + vector figures and captions | Each language on what it does best; two runtimes to package |
| B. All Python (PyMuPDF / pymupdf4llm) | Mostly off-the-shelf | Fastest to build; Rust becomes decorative |
| C. All Rust (mupdf crate) | Single binary | Vector-figure cropping and caption pairing are much harder |

Owner picked **A**.

## Architecture

```
            folio CLI / desktop app (Rust)
                     │
         ┌───────────┴────────────┐
         ▼                        ▼
  text engine (Rust)       image engine (Python, via `uv run`)
  pdfium/mupdf chars        PyMuPDF: embedded images,
  + font, size, flags,      vector figure regions rendered,
  + bbox per glyph run      caption pairing
         │                        │ JSON on stdout
         ▼                        ▼
      layout analysis  ◄──── figure blocks (page, bbox, file, caption)
   (columns, reading order,
    heading levels, headers/
    footers, hyphenation)
         │
         ▼
   Document model (blocks)
         │
         ▼
   Obsidian Markdown writer
   note.md + assets/ + frontmatter
```

### Repository layout (proposal)

```
folio/
  Cargo.toml                 # workspace
  crates/
    folio-core/              # document model, layout analysis, md writer
    folio-text/              # PDF text extraction (Rust)
    folio-cli/               # `folio` binary
  python/
    folio_images/            # uv project: image engine, JSON contract
  app/                       # desktop UI (Tauri), phase 2
  docs/
```

### Rust ↔ Python contract

- Rust spawns `uv run --project python folio-images <pdf> --out <assets_dir>`.
- Python prints one JSON document to stdout: a list of figures
  `{id, page, bbox:[x0,y0,x1,y1], kind:"raster"|"vector", file, caption?, caption_bbox?}`.
- Coordinates in PDF points, origin top-left, same convention both sides.
- Versioned (`"schema": 1`); Rust validates and fails with a clear error.
- If Python/uv is missing, the CLI still produces text-only notes and warns.

### Text engine and layout (Rust)

- Extract glyph runs with font name, size, bold/italic flags (from font flags
  and font-name heuristics such as `-Bold`, `-Italic`), color, bbox.
- Group runs → lines → blocks.
- Detect columns per page (x-gap histogram) and order blocks column by column.
- Heading levels: rank distinct font sizes larger than body size; the most
  frequent size is body text.
- Remove repeated headers/footers (same text at same position across pages) and
  page numbers.
- Join hyphenated line breaks; merge lines into paragraphs.
- Alignment: classify each block left/center/right/justified from its bbox vs.
  the column bounds.
- Place figure blocks from the Python engine into the reading order by page and
  vertical position; drop text that lies inside a figure's bbox (axis labels).

### Markdown output (Obsidian)

- `<vault>/<folder>/<Title>.md` and `<vault>/<folder>/assets/<slug>/fig-N.png`.
- Frontmatter: `title, authors, year, doi, keywords, pages, fonts, source,
  converted_at, tags: [article]`.
- Headings `#..######`, `**bold**`, `*italic*`, `` `mono` ``, lists.
- Figures: `![[assets/<slug>/fig-3.png]]` followed by the caption in italics.
- Centered non-heading blocks: rendered as plain paragraphs by default;
  `--keep-alignment` wraps them in `<p align="center">`.
- Footnotes → Obsidian footnotes `[^n]` when the marker can be matched.
- Abstract → `> [!abstract]` callout.

### CLI

```
folio convert <file.pdf|dir> [--vault PATH] [--folder Articles]
              [--keep-alignment] [--no-images] [--overwrite] [--jobs N]
folio inspect <file.pdf>      # dumps detected fonts/blocks for debugging
```

Batch mode processes PDFs in parallel.

### Desktop UI (phase 2)

Tauri app: pick the vault once, drag PDFs in, see progress and a preview of the
note, open it in Obsidian (`obsidian://open?path=...`). Calls the same
`folio-core` code as the CLI.

## Phases

1. Workspace skeleton, CLI, text extraction → plain paragraphs.
2. Layout: columns, reading order, headings, emphasis, header/footer removal.
3. Python image engine + JSON contract + figure placement.
4. Frontmatter/metadata, footnotes, abstract callout, alignment option.
5. Batch + `inspect`.
6. Desktop UI.

Tests: golden-file tests on a small set of sample articles (one-column,
two-column, with vector charts) committed under `tests/fixtures/`.

## Decided by the owner

- Target: digital academic articles → Obsidian.
- Rust for text, Python for images.
- CLI required; UI choice delegated to Claude.
- English commits, no co-authors, a commit per change; Antigravity via Orca.

## Claude's calls (correctable)

- Project name `folio`, at `~/projetos/pessoal/folio`.
- Subprocess + JSON instead of PyO3.
- Tauri for the desktop UI, after the CLI.
- Formatting mapped to Markdown structure; HTML only behind a flag.
- Docs and code comments in English (public GitHub repo).
- Platform: Linux first (owner runs Arch/Omarchy). Install via `cargo install`
  for the binary; the Python engine location is resolved from config
  (`~/.config/folio/config.toml`) or `FOLIO_PY_ENGINE`, falling back to the
  repo checkout. No relative-path assumptions.
- Metadata: offline only by default (PDF info dict + first-page heuristics for
  title/authors/abstract/DOI/year). Optional `--crossref` flag sends only the
  DOI to CrossRef to fill gaps; off by default.
- Re-conversion: never destroys an edited note. Default is to skip existing
  notes with a warning; `--overwrite` replaces; title collisions get a
  ` (2)` suffix; undetected title falls back to the PDF filename. No merging
  of edits across re-runs (out of scope).
- Fixtures: owner's real articles live in a git-ignored `samples/` folder for
  local tuning; committed golden fixtures are generated from small LaTeX and
  Word-style sources (one-column, two-column, vector chart, footnotes) so they
  can be redistributed.

## Decided after review

- License: **AGPL-3.0**; AGPL dependencies (PyMuPDF, mupdf) are accepted.
- Article languages: **English and Portuguese**. De-hyphenation and section
  cues (Abstract/Resumo, References/Referências, Keywords/Palavras-chave,
  Introduction/Introdução, Figure/Figura, Table/Tabela) must handle both;
  language is detected per document and recorded in frontmatter (`lang`).

## Left to the builder

- Rotated pages, CropBox/MediaBox normalization, caption de-duplication between
  engines, default vault/config location details.

- Choice between `pdfium-render` and `mupdf` crates for text (pick by quality of
  font flags and licensing; pdfium needs the shared lib available).
- Tables: v1 may emit them as plain text blocks; a Markdown table detector is a
  later improvement.
- Math: v1 keeps equations as text (or as a rendered image of the region if
  clearly an equation block); LaTeX reconstruction is out of scope for v1.
- Exact heuristics thresholds; must be tunable and covered by fixtures.
