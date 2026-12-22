# Folio: merge PDFs

## Intent

Second PDF tool of the toolbox ("Mesclar PDFs", so far "soon"): join several PDFs into one, in the
order the user wants, without losing what makes them useful (links, bookmarks, forms) and without
ever touching the originals.

## Goals

- **App**: add files or folders, put them in order, choose where to save, get one PDF.
- **CLI**: `folio merge <inputs>... --output <file.pdf> [--force]`.
- **Fidelity**: page boxes, rotation, links between pages, annotations and form fields survive.
  Each file becomes a top-level bookmark, with its own bookmarks nested below.
- **Volume**: no fixed limit. A list of 5,000 files stays responsive; shared fonts and images are
  stored once per source file.
- **Safety**: inputs are never modified. The output appears complete or not at all.

## Non-goals

Choosing pages within a file (that is the split tool), passwords, OCR, compression, page previews.

## Approaches

1. **MuPDF from Rust, copying objects ourselves** (chosen): works in the CLI and the app with no
   Python, and keeps everything a page refers to.
2. `PdfDocument::insert_pdf` from the `mupdf` crate: one call, but it copies page content only
   (links, annotations, forms and bookmarks are lost) and duplicates shared fonts on every page.
3. PyMuPDF in the Python engine: good fidelity, but merging would then depend on `uv`.

MuPDF's own `pdf_graft_mapped_object` is recursive and nests one `fz_try` per level; the exception
stack is small and fixed, so a document whose pages link to each other in a chain can fail. The
copy is therefore iterative (a work queue over object numbers).

## Decisions (made by the builder, delegated by the owner)

- Order is the user's. A newly added group is appended, sorted by path in natural order
  ("cap 2" before "cap 10"). The CLI keeps argument order and sorts only inside folders.
- The same file may appear twice. Identity in the list is the row, not the path.
- A file that needs a password or cannot be read is marked in the list and left out only if the
  user removes it: the merge button explains what is blocking. The merge never skips silently.
- PDFs that open without a password are accepted, and the result is not encrypted.
- The output may not be one of the inputs. Elsewhere, the save dialog asks before replacing; the
  CLI refuses unless `--force`.
- Digital signatures cannot survive a merge: the user is told when an input was signed.
- One merge at a time, cancellable, with progress.
- Known limit: the result is assembled in memory, so memory use is about the sum of the inputs.
