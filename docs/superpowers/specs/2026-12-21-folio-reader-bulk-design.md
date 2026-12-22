# Folio reader and bulk conversion

## Intent

Folio must be useful on its own: convert PDFs, then read the result without Obsidian, which is
only an optional integration. Its focus is volume: people add as many files as they want.

## Goals

- **Markdown reader** (read-only tool): open any `.md` from disk, list the notes in the
  destination folder, render everything Folio writes (frontmatter, callouts, footnotes, tables,
  wiki image embeds, aligned paragraphs). A finished queue row offers "Ler".
- **Bulk**: files and folders (recursive), no fixed limit. 5,000 files must keep the window
  responsive. A real bounded queue with cancel, cancel all and retry all failed.
- **Safety**: two different PDFs never end up in the same note.

## Non-goals

Editing notes, full-text search, queue persistence across restarts, OCR.

## Anti-goals

- Overwriting or skipping a note because an unrelated PDF has the same file name.
- Running scripts or loading remote content from a note.

## Approaches

1. **`react-markdown` in the app** (chosen by the owner's approval): renders to React components
   with the existing theme, no `innerHTML`, raw HTML ignored by default.
2. HTML generated in Rust: faster on huge notes, but needs sanitizing and complicates interaction.

## Decisions (made by the builder, delegated by the owner)

- A PDF is identified by content: frontmatter gains `source_id` (hex SHA-256 of the file).
  Notes from older versions have no `source_id`: they still match by file name (`source`).
- Destination is indexed once per batch, not once per PDF. Note names are reserved under a lock.
- Two copies of the same PDF in one batch: one note is written, the other is reported as skipped,
  even with overwrite on.
- App parallelism: half the logical CPUs, clamped to 2..=6 (each job also runs a Python process).
- Cancelling removes queued files. A file already converting finishes, so no half-written note.
- Progress events are delivered in arrays, at most about every 100 ms.
- Without a configured destination, the app offers `Documents/Folio` in one click.
- Remote images are not loaded (CSP); links open in the system browser, http/https/mailto only.
