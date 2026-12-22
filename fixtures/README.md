# Folio End-to-End Fixtures

This directory contains redistributable, synthetic academic PDFs and their
hand-written ideal Obsidian Markdown notes (`*.expected.md`), used as golden
targets across the text extraction, image/figure extraction, layout analysis,
and Markdown writer workstreams.

## Regenerating the PDFs

All fixture PDFs are generated deterministically from `fixtures/generate.py`
using PyMuPDF and standard PDF Base-14 fonts (Times, Helvetica, Courier):

```sh
uv run --project python python fixtures/generate.py
```

Running the script repeatedly produces byte-for-byte identical PDFs (fixed
metadata timestamps, deterministic `/ImN` image XObject names, and deterministic
PDF trailer `/ID` digests).

## Running fixture self-tests

```sh
uv run --project python pytest fixtures/test_fixtures.py
```

The test suite verifies byte-for-byte determinism, PDF Info metadata presence
and absence, embedded images and vector drawings, end-of-line hyphenation
breaks, superscript/subscript geometry, and structural consistency between each
PDF and its `*.expected.md` golden note.

## Fixture catalog

| Fixture | Lang | Pages | Page Size | Info Metadata | What it exercises |
| --- | --- | --- | --- | --- | --- |
| `en-two-column.pdf` | `en` | 2 | US Letter | Full (`title`, `author`, `keywords`, fixed dates) | Full-width title/authors/affiliations/abstract/keywords over two-column body, numbered H2 (`1.`) and H3 (`2.1`) headings, inline **bold** and *italic*, bulleted list, running header on page 2 and centered page numbers (must be stripped), DOI on page 1, numbered references `[1]..[5]`. |
| `pt-one-column.pdf` | `pt` | 3 | A4 | Empty (tests first-page heuristics) | Single-column Portuguese prose, `Resumo` callout (`> [!abstract] Resumo`), `Palavras-chave`, rich Portuguese accents (`áàâãéêíóôõúç`), superscript footnote markers (`1`, `2`, `3`) paired with bottom-of-page footnotes under a separator rule (`[^1]`..`[^3]`), justified end-of-line hyphenation requiring de-hyphenation (`desen-`/`volvimento`, `informa-`/`ção`, `institui-`/`ções`, `característi-`/`cas`, `compu-`/`tacional`, `pesquisa-`/`dores`, `armazena-`/`mento`) alongside compound words that must **keep** their hyphen (`guarda-`/`chuva`, `pré-`/`processamento`, `pós-`/`graduação`, `bem-`/`estar`), running header and right-aligned page numbers, `Referências`. |
| `en-figures.pdf` | `en` | 3 | US Letter | Full (`title`, `author`, `keywords`, fixed dates) | Sans-serif Base-14 family (`Helvetica`), DOI on page 1, embedded deterministic raster PNG (`Figure 1` recall heatmap), vector bar chart drawn with rects/lines and internal axis labels (`Figure 2`, whose internal axis/bar labels must be dropped from prose), and a ruled data table (`Table 1`, drawn with horizontal and vertical rules) that must **not** be detected as a figure. |
| `pt-figures-two-column.pdf` | `pt` | 2 | A4 | Empty (tests first-page heuristics) | Two-column Portuguese article with `Resumo` / `Palavras-chave` / `Referências`, `Figura N` captions, a single-column embedded raster map (`Figura 1` in page 1 right column), and a full-width vector combo chart (`Figura 2` spanning both columns at the top of page 2 with internal axis/legend labels that must be dropped from prose), running headers and centered page numbers. |
| `en-centered-math.pdf` | `en` | 2 | US Letter | Full (`title`, `author`, `keywords`, fixed dates) | Centered title and centered non-heading epigraph (plain paragraphs by default; `<p align="center">` under `--keep-alignment`), centered display equation blocks, inline monospace identifiers and a multi-line indented monospace `Courier` code snippet, and baseline-shifted smaller-size inline superscripts and subscripts (`H<sub>2</sub>O`, `CO<sub>2</sub>`, `H<sub>2</sub>CO<sub>3</sub>`, `O(h<sup>2</sup>)`, `x<sup>2</sup>`, `k<sub>1</sub>`, `E<sub>a</sub>`, `T<sub>0</sub>`, `10<sup>-6</sup>`, `10<sup>4</sup>`, `s<sup>-1</sup>`, `10<sup>-8</sup>`). Zero figures. |
| `en-tables.pdf` | `en` | 2 | US Letter | Full (`title`, `author`, `keywords`, fixed dates) | `Table 1` with horizontal rules only (booktabs): a header over pairs of columns with partial rules, empty cells, bold values, and powers of ten with superscripts; `Table 2` without any rule, only right-aligned columns under a caption. Zero figures. |
| `pt-tables-two-column.pdf` | `pt` | 2 | A4 | Empty (tests first-page heuristics) | `Tabela 1` inside the left column, level with prose in the right one that must stay intact, with its caption below; `Tabela 2` across both columns at the top of page 2 as a full grid with a shaded header, Portuguese cells that wrap over several lines, and an empty cell. Zero figures: the grid must not become an image. |

## Notes on `*.expected.md` conventions

- YAML frontmatter follows the writer's exact field order and scalar style
  (`title`, `authors`, `year`, `doi`, `keywords`, `lang`, `pages`, `fonts`,
  `source`, `tags: [article]`), omitting `converted_at` (ignored by
  `scripts/compare-fixtures.sh`).
- Optional frontmatter fields (`doi`) are omitted when the source article has no DOI.
- Keywords / Palavras-chave appear only in frontmatter `keywords`, not in the note body.
- Figures use `![[assets/<title-slug>/fig-N.png]]` (lowercase ASCII, accents folded,
  dashes) followed by the caption in italics.
- References render as a tight bullet list (`- [1] ...`) under `## References` or
  `## Referências`.
- Headings use `#` for title, `##` for numbered sections, and `###` for subsections,
  with no `**` inside headings.
- Abstracts use Obsidian callouts: `> [!abstract] Abstract` (EN) or `> [!abstract] Resumo` (PT).
- Footnotes use Obsidian syntax (`[^n]` inline and `[^n]: ...` definitions).
- Centered non-heading blocks (e.g. the epigraph in `en-centered-math.expected.md`) are shown with default options (`--keep-alignment` off).
- Tables are GFM tables. Header rows are joined into one, repeating a label over several columns in front of each (`BLEU EN-DE`, `BLEU EN-FR`), and lose bold that covers the whole header. Numeric columns keep the alignment they are printed with (`---:`, `:---:`). Captions stay paragraphs, above or below the table as printed.
