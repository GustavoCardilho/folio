# Folio merge PDFs: implementation plan

**Spec:** `docs/superpowers/specs/2026-12-21-folio-merge-pdf-design.md`
**Architecture:** a new crate `folio-pdf` (PDF in, PDF out) used by the CLI and the app; a new tool
folder in the app.

## Global constraints

- `CONTRIBUTING.md` applies: one commit per coherent change, Conventional Commits in English, **no
  trailers of any kind, no co-author**. Never push.
- UI copy in Brazilian Portuguese, in Folio's voice (`docs/brand.md`). Notices only through
  `useFolio().say`. Existing components, icons and motion patterns; no new dependencies.
- Linux and Windows. Existing tests keep passing.

## Contract between backend and UI

Tauri commands (JS argument names in camelCase, as usual):

```ts
type PdfProblem = "encrypted" | "unreadable" | "missing";
interface PdfSummary { path: string; pages: number | null; bytes: number; problem: PdfProblem | null }

interface MergeReport {
  output: string; files: number; pages: number; bytes: number;
  signedInputs: string[];   // inputs whose digital signature no longer holds
}
interface MergeError {
  code: "no_inputs" | "missing" | "encrypted" | "unreadable" | "output_is_input"
      | "write_failed" | "cancelled" | "busy" | "internal";
  path: string | null;      // the file at fault, when there is one
  detail: string | null;    // technical detail, English
}

inspect_pdfs({ paths: string[] }): PdfSummary[]          // same order and length as paths
merge_pdfs({ inputs: string[], output: string }): MergeReport   // rejects with MergeError
cancel_merge(): void
open_pdf({ path: string }): void                          // system PDF viewer
reveal_file({ path: string }): void                       // file manager

// event "merge-progress", at most about every 100 ms
interface MergeProgress { phase: "reading" | "saving"; done: number; total: number }
```

`expand_inputs` already exists and is reused. The save dialog is `save` from
`@tauri-apps/plugin-dialog` (capability `dialog:allow-save`).

## Task 1: engine, CLI and commands

Owns `crates/**`, root `Cargo.*`, `app/src-tauri/**`.

- `folio_pdf::inspect(path)` and `folio_pdf::merge(inputs, output, on_progress, cancel)`.
- Copy each source with one object map: register all its pages first, then copy what they reach
  through a work queue. Skip `/Parent` of pages, write inherited attributes on the page. Broken
  references become null instead of failing the merge.
- Links: explicit destinations keep pointing at the copied page; named destinations are made
  explicit, because names clash between files. Bookmarks as in the spec, non-ASCII titles included.
- Forms: fields of all files work; clashing field names do not become one field.
- Write to a temporary file next to the output, then rename; remove it on failure or cancel.
- Tests, including: a link chain through 2,000 pages, shared font stored once, equal named
  destinations and equal field names in two files, inherited MediaBox/Rotate, encrypted and broken
  input, output equal to an input (also through a symlink), cancel leaves nothing behind,
  500 small files.

## Task 2: the tool in the app

Owns `app/src/**`.

- `src/tools/merge-pdf/`: page, provider above the pages (list and running merge survive
  navigation), `copy.ts`, pure list logic in tested `.ts` files. Registry entry becomes `ready`.
- Empty state: drop zone. With files: ordered, virtualized list (position, name, folder, pages,
  size), reorder by drag and by keyboard, remove, clear, sort by name, invert; totals; one primary
  button "Mesclar"; progress and cancel.
- Drops: the merge page takes every non-note path; elsewhere, two or more PDFs also offer
  "Juntar em um só" next to "Converter".
- Finished: Folio says so, with "Abrir" and "Mostrar na pasta". A signed input gets a warning.

## Task 3: cross review, then release

Each worker reviews the other's branch. The coordinator merges, tests the real app, updates the
README and releases.
