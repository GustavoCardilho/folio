# Folio

Convert digital PDF articles (English and Portuguese) into clean, editable
[Obsidian](https://obsidian.md) Markdown notes, keeping structure, emphasis,
figures and metadata.

- **Rust** reads the text: fonts, sizes, styles and positions, then rebuilds
  the article's structure (columns, headings, paragraphs, footnotes).
- **Python** (PyMuPDF) reads the images: embedded pictures and vector figures,
  paired with their captions.

> Status: early development. See `docs/superpowers/specs/` for the design.

## Usage

```sh
folio convert article.pdf --vault ~/Obsidian --folder Articles
folio convert ./papers/ --vault ~/Obsidian --jobs 4
folio inspect article.pdf   # dump raw text runs as JSON
```

Requires Rust and [uv](https://docs.astral.sh/uv/) (the image engine runs via
`uv run`). The default vault and folder can be set in
`~/.config/folio/config.toml`:

```toml
vault = "/home/me/Obsidian"
folder = "Articles"
```

Existing notes are never replaced unless `--overwrite` is given; `--crossref`
fills missing metadata from CrossRef using only the DOI.

### Desktop app

```sh
cd app && bun install && bun run tauri dev
```

## Development

```sh
cargo test                       # Rust workspace
cd python && uv run pytest       # image engine
scripts/compare-fixtures.sh      # diff converted fixtures vs expected notes
```

## License

AGPL-3.0-only. See [LICENSE](LICENSE).
