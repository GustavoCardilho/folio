# Folio: real tables

## Problem

Folio has no notion of a table. Table text goes through the same column and line detection as prose,
and at best ends in a `text` block that "looks like a grid". Empty cells vanish, values change
column, headers are split, and the table can break the column detection of the whole page.

## Goal

A table in the PDF becomes a Markdown (GFM) table with every value in its right row and column.
Applies to academic tables (horizontal rules only), full grids (Word) and, with enough evidence,
tables without rules. English and Portuguese.

## Approach

1. `folio-text` also reads the ruling lines (thin horizontal and vertical strokes and filled
   rectangles) from MuPDF: `Page.rules`, optional in serialized data.
2. A new layout step finds table regions **before** column detection, takes their runs out of the
   flow, and puts the finished table back by position, as figures are.
3. Rows and columns come from rules and from the whitespace shared by the rows.
4. New `Block::Table`; the writer emits GFM, with inline styles kept and `|` escaped.

Alternatives: tuning today's heuristic (the damage happens before it runs), and PyMuPDF's
`find_tables` (needs vertical lines to work well, and would make text depend on the Python engine).

## Decisions (made by the builder, delegated by the owner)

- Several header rows become one: a header that spans columns is joined to each one below it
  ("BLEU EN-DE", "BLEU EN-FR").
- A cell spanning columns goes in its first column. A cell spanning rows goes in its first row.
- Lines of a wrapped cell are joined with a space. No HTML: the reader does not render it.
- Text is never lost: everything inside a table region is in the output. If the grid is not
  convincing, the block stays preformatted as today. Prose must never become a table.
- Captions stay paragraphs next to the table.
- Out of scope: joining a table that continues on the next page, nested tables, scanned pages.
