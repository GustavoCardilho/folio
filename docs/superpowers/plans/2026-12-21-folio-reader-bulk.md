# Folio reader and bulk conversion: implementation plan

**Goal:** Read notes inside Folio and convert thousands of PDFs safely.
**Architecture:** The conversion library gains a per-batch `Library` index. The app gets a bounded
worker queue with batched events. The reader is a new tool backed by small, path-checked commands.
**Spec:** `docs/superpowers/specs/2026-12-21-folio-reader-bulk-design.md`

## Global constraints

- `CONTRIBUTING.md` applies: one commit per coherent change, English, **no trailers, no
  co-author**. Never push. UI copy in Brazilian Portuguese, in Folio's voice (`docs/brand.md`).
- Follow existing patterns: Animate UI + shadcn components, `useFolio().say` for every notice,
  pure logic in tested `.ts` files, Tauri calls in `app/src/api.ts`.
- Linux and Windows both supported.
- Do not edit `fixtures/*.expected.md` to make a check pass.

## Task 1: safe bulk library

Owns `crates/**`, `scripts/compare-fixtures.sh`.

- `Library::open(dir: &Path) -> anyhow::Result<Library>` scans once; a missing dir is an empty
  library. Read only the frontmatter of each note. `Library` is `Send + Sync`.
- `convert_file_in(pdf, opts, &Library)` does all lookups through it; `convert_file` stays as the
  single-file wrapper. The CLI opens one `Library` per run.
- `RenderOptions` gains `source_id: String`; frontmatter writes `source_id:` after `source:` when
  non-empty. The fixture comparison ignores that line, like `converted_at`.
- Note names and asset folders are reserved under a lock, released if the conversion fails. Names
  compare case-insensitively (Windows); two titles with the same slug get distinct asset folders.
- Notes are written to a temporary file, then renamed. On overwrite, old assets are removed only
  once the new conversion has succeeded.
- `inputs::expand(paths) -> Expansion { pdfs, ignored }`: recursive, sorted, de-duplicated,
  survives symlink cycles, skips unreadable folders. Explicit non-PDF files count as ignored;
  other files inside folders do not. The CLI uses it too.
- Tests: same file name in two folders gives two notes (overwrite on and off); same title
  converted in parallel gives distinct notes and assets; duplicate content in one batch; legacy
  note matched by name; a failed conversion releases its name; symlink cycle; 5,000-note library.

## Task 2: queue and bulk UI

Owns `app/src-tauri/src/converter.rs`, `app/src/state.ts`, `app/src/types.ts`,
`app/src/tools/pdf-to-markdown/**`, and the conversion parts of `lib.rs` and `api.ts`.

- Fixed worker count over a FIFO of jobs, not one task per file. A panic in one job becomes that
  file's error and never kills the queue.
- Commands: `expand_inputs(paths) -> { pdfs, ignored }`, `cancel_conversions(ids: string[] | null)`
  (null = all queued), `default_destination() -> string | null`. New status `cancelled`.
- `conversion-progress` carries an array, flushed about every 100 ms and when the queue drains.
- UI: drop files or folders, "Escolher pasta", cancel one/all, retry all failed, counts per
  status, status filter, virtualized list. Applying a batch of events is O(rows), not
  O(rows x events). "Ler" on finished rows and in the batch message calls `useReader().openNote`.
- Tests: queue bound, FIFO, cancel queued vs running, panic isolation, event batching, state
  reducers with 5,000 rows.

## Task 3: Markdown reader

Owns `app/src-tauri/src/notes.rs`, `app/src/tools/markdown-reader/**`, its registry entry, and the
reader parts of `lib.rs`, `api.ts`, `tauri.conf.json`.

- Commands: `list_notes() -> NoteSummary[]` (destination folder, recursive, newest first),
  `read_note(path) -> NoteDocument`, `read_note_image(notePath, target) -> bytes`,
  `resolve_note_link(notePath, target) -> string | null`, `open_external(url)`.
- `read_note` accepts `.md`/`.markdown` files up to 20 MB. Images: known raster extensions and SVG
  shown via `<img>` only; the canonical path must stay inside the note's folder or the destination.
- Page: note library with filter (virtualized), "Abrir arquivo", document view with metadata,
  outline, comfortable reading width, working internal links and footnotes, copy Markdown,
  "Abrir no Obsidian" only when that integration is on. Drop of a `.md` while the reader is open.
- Tests: frontmatter, embeds, wikilinks, callouts, aligned paragraphs, hostile HTML/links,
  path traversal, invalid UTF-8, missing image.

## Review focus

1. Same file name or same title in one parallel batch: two notes, nothing lost.
2. Cancel or clear while conversions run: the final counts still add up.
3. Dropping a folder with thousands of files, some unreadable: the window stays responsive.
4. A malicious `.md`: no script, no file read outside the allowed folders.
5. An empty, huge or non-UTF-8 note: a clear message, not a blank page.
