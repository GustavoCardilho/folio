"""Verification tests for Folio end-to-end fixture PDFs and expected Obsidian notes.

Run with:
    uv run --project python pytest fixtures/test_fixtures.py
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

import pymupdf
import pytest

FIXTURES_DIR = Path(__file__).resolve().parent
if str(FIXTURES_DIR) not in sys.path:
    sys.path.insert(0, str(FIXTURES_DIR))

import generate  # noqa: E402

BASE14_NAMES = {
    "Times-Roman",
    "Times-Bold",
    "Times-Italic",
    "Times-BoldItalic",
    "Helvetica",
    "Helvetica-Bold",
    "Helvetica-Oblique",
    "Helvetica-BoldOblique",
    "Courier",
    "Courier-Bold",
    "Courier-Oblique",
    "Courier-BoldOblique",
}


def parse_frontmatter(md_text: str) -> tuple[dict[str, object], str]:
    """Minimal YAML frontmatter parser tailored to fixture expected notes."""
    assert md_text.startswith("---\n"), "Expected YAML frontmatter opening delimiter"
    end = md_text.index("\n---\n", 4)
    fm_lines = md_text[4:end].splitlines()
    body = md_text[end + 5 :]

    data: dict[str, object] = {}
    current_list_key: str | None = None
    for line in fm_lines:
        if line.startswith("  - "):
            assert current_list_key is not None
            lst = data[current_list_key]
            assert isinstance(lst, list)
            lst.append(line[4:].strip().strip('"'))
            continue
        current_list_key = None
        key, _, raw_val = line.partition(":")
        key = key.strip()
        val = raw_val.strip()
        if not val:
            data[key] = []
            current_list_key = key
        elif val.startswith("[") and val.endswith("]"):
            inner = val[1:-1].strip()
            data[key] = [
                item.strip().strip('"') for item in inner.split(",") if item.strip()
            ]
        elif val.startswith('"') and val.endswith('"'):
            data[key] = val[1:-1]
        elif val.isdigit():
            data[key] = int(val)
        else:
            data[key] = val
    return data, body


def all_spans(doc: pymupdf.Document) -> list[tuple[int, dict]]:
    spans: list[tuple[int, dict]] = []
    for pno, page in enumerate(doc, 1):
        for block in page.get_text("dict")["blocks"]:
            for line in block.get("lines", []):
                for span in line.get("spans", []):
                    spans.append((pno, span))
    return spans


@pytest.mark.parametrize("filename,builder", generate.GENERATORS)
def test_pdf_is_deterministic_and_matches_committed_file(
    filename: str, builder
) -> None:
    doc1, meta1 = builder()
    try:
        bytes1 = generate.serialize_deterministic(doc1, meta1)
    finally:
        doc1.close()

    doc2, meta2 = builder()
    try:
        bytes2 = generate.serialize_deterministic(doc2, meta2)
    finally:
        doc2.close()

    assert bytes1 == bytes2, f"{filename} is not deterministic across runs"

    committed = (FIXTURES_DIR / filename).read_bytes()
    assert committed == bytes1, (
        f"Committed {filename} is stale; re-run `uv run --project python python fixtures/generate.py`"
    )


@pytest.mark.parametrize("filename,_", generate.GENERATORS)
def test_pdf_basic_structure_and_expected_frontmatter(filename: str, _) -> None:
    pdf_path = FIXTURES_DIR / filename
    expected_path = FIXTURES_DIR / f"{pdf_path.stem}.expected.md"
    assert expected_path.exists(), f"Missing {expected_path.name}"

    with pymupdf.open(pdf_path) as doc:
        assert 2 <= len(doc) <= 4
        pdf_fonts = sorted({f[3] for page in doc for f in page.get_fonts()})
        assert pdf_fonts, f"{filename} reported no fonts"
        assert set(pdf_fonts).issubset(BASE14_NAMES), f"Non-Base-14 fonts: {pdf_fonts}"

        full_text = "\n".join(page.get_text("text") for page in doc)
        assert "\u00b7" not in full_text, f"Encoding replacement dot found in {filename}"
        page_count = len(doc)

    fm, body = parse_frontmatter(expected_path.read_text(encoding="utf-8"))
    assert "converted_at" not in fm, "expected.md must omit converted_at"
    assert fm["source"] == filename
    assert fm["pages"] == page_count
    assert fm["fonts"] == pdf_fonts
    assert fm["tags"] == ["article"]
    assert fm["lang"] in {"en", "pt"}
    assert isinstance(fm["title"], str) and fm["title"]
    assert isinstance(fm["authors"], list) and len(fm["authors"]) >= 2
    assert isinstance(fm["keywords"], list) and len(fm["keywords"]) >= 3
    assert isinstance(fm["year"], int) and 2020 <= fm["year"] <= 2030

    if fm["lang"] == "en":
        assert "> [!abstract] Abstract\n" in body
    else:
        assert "> [!abstract] Resumo\n" in body


def test_metadata_mix_has_populated_and_empty_pdfs() -> None:
    populated = ["en-two-column.pdf", "en-figures.pdf", "en-centered-math.pdf", "en-tables.pdf"]
    empty = ["pt-one-column.pdf", "pt-figures-two-column.pdf", "pt-tables-two-column.pdf"]

    for name in populated:
        with pymupdf.open(FIXTURES_DIR / name) as doc:
            assert doc.metadata["title"]
            assert doc.metadata["author"]
            assert doc.metadata["keywords"]
            assert doc.metadata["creationDate"].startswith("D:2025")

    for name in empty:
        with pymupdf.open(FIXTURES_DIR / name) as doc:
            assert doc.metadata["title"] == ""
            assert doc.metadata["author"] == ""
            assert doc.metadata["keywords"] == ""
            assert doc.metadata["creationDate"] == ""


def test_en_two_column_features() -> None:
    with pymupdf.open(FIXTURES_DIR / "en-two-column.pdf") as doc:
        p1_text = doc[0].get_text("text")
        p2_text = doc[1].get_text("text")
        assert "10.1234/folio.2025.0042" in p1_text
        assert "Vance et al." in p2_text

        # Verify distinct left and right column spans below the header rule on page 1.
        left_spans = [
            s for _, s in all_spans(doc) if s["bbox"][1] > 270 and s["bbox"][2] < 298
        ]
        right_spans = [
            s for _, s in all_spans(doc) if s["bbox"][1] > 270 and s["bbox"][0] > 314
        ]
        assert len(left_spans) > 15
        assert len(right_spans) > 15

        # Verify inline bold and italic body spans exist.
        flags = {s["flags"] for _, s in all_spans(doc) if abs(s["size"] - 10.0) < 0.1}
        assert any(f & 16 for f in flags), "Missing inline bold body text"
        assert any(f & 2 for f in flags), "Missing inline italic body text"

    md = (FIXTURES_DIR / "en-two-column.expected.md").read_text(encoding="utf-8")
    assert "Vance et al." not in md, "Running header leaked into expected.md"
    assert "- **Mutable Arena:**" in md
    assert "### 2.1 Tiered Segment Buffers" in md
    assert "[5]" in md


def test_pt_one_column_hyphenation_accents_and_footnotes() -> None:
    with pymupdf.open(FIXTURES_DIR / "pt-one-column.pdf") as doc:
        raw_lines = [
            "".join(s["text"] for s in line["spans"]).strip()
            for page in doc
            for block in page.get_text("dict")["blocks"]
            for line in block.get("lines", [])
        ]
        full_text = "\n".join(raw_lines)

        for ch in "áàâãéêíóôõúç":
            assert ch in full_text.lower(), f"Missing Portuguese accented char {ch!r}"

        # Both de-hyphenated words and hyphen-keeping compounds must break at line ends.
        expected_eol = [
            "desen-",
            "informa-",
            "guarda-",
            "institui-",
            "pré-",
            "característi-",
            "pós-",
            "compu-",
            "pesquisa-",
            "armazena-",
            "bem-",
        ]
        for suffix in expected_eol:
            assert any(line.endswith(suffix) for line in raw_lines), (
                f"Expected a PDF line ending with {suffix!r}"
            )

        # Verify superscript footnote markers 1, 2, 3 exist at smaller font size.
        sup_markers = {
            s["text"].strip()
            for _, s in all_spans(doc)
            if s["size"] <= 7.2 and s["text"].strip() in {"1", "2", "3"}
        }
        assert sup_markers == {"1", "2", "3"}

    md = (FIXTURES_DIR / "pt-one-column.expected.md").read_text(encoding="utf-8")
    assert "Rodrigues, Oliveira e Almeida" not in md
    for joined in [
        "desenvolvimento",
        "informação",
        "instituições",
        "características",
        "computacional",
        "pesquisadores",
        "armazenamento",
    ]:
        assert joined in md
    for compound in ["guarda-chuva", "pré-processamento", "pós-graduação", "bem-estar"]:
        assert compound in md
    for n in ("1", "2", "3"):
        assert f"[^{n}]" in md
        assert f"[^{n}]:" in md


def test_en_figures_raster_vector_and_table() -> None:
    with pymupdf.open(FIXTURES_DIR / "en-figures.pdf") as doc:
        assert len(doc[0].get_images()) == 1, "Expected 1 raster image on page 1"
        assert len(doc[1].get_drawings()) >= 15, "Expected vector chart + table rules on page 2"
        p1_text = doc[0].get_text("text")
        p2_text = doc[1].get_text("text")
        assert "Figure 1:" in p1_text
        assert "Figure 2:" in p2_text
        assert "Table 1:" in p2_text
        assert "Query Throughput by Index Configuration (QPS)" in p2_text

    md = (FIXTURES_DIR / "en-figures.expected.md").read_text(encoding="utf-8")
    embeds = re.findall(
        r"!\[\[assets/visualizing-retrieval-trade-offs-in-hybrid-vector-indexes/fig-\d+\.png\]\]",
        md,
    )
    assert embeds == [
        "![[assets/visualizing-retrieval-trade-offs-in-hybrid-vector-indexes/fig-1.png]]",
        "![[assets/visualizing-retrieval-trade-offs-in-hybrid-vector-indexes/fig-2.png]]",
    ]
    assert "Query Throughput by Index Configuration (QPS)" not in md
    assert "Park and Lindqvist" not in md
    assert "Table 1:" in md
    assert "3072" in md and "1740" in md


def test_pt_figures_two_column_and_spanning_figure() -> None:
    with pymupdf.open(FIXTURES_DIR / "pt-figures-two-column.pdf") as doc:
        # Page 1: single-column raster image in right column
        p1_imgs = doc[0].get_image_info(xrefs=True)
        assert len(p1_imgs) == 1
        x0, _, x1, _ = p1_imgs[0]["bbox"]
        assert x0 > doc[0].rect.width * 0.48, "Figure 1 should sit in the right column"
        assert (x1 - x0) < doc[0].rect.width * 0.45

        # Page 2: full-width vector chart spanning both columns
        draw_rects = [d["rect"] for d in doc[1].get_drawings()]
        assert draw_rects
        union = draw_rects[0]
        for r in draw_rects[1:]:
            union = union | r
        assert union.width > doc[1].rect.width * 0.78, "Figure 2 must span both columns"
        assert "Figura 1:" in doc[0].get_text("text")
        assert "Figura 2:" in doc[1].get_text("text")

    md = (FIXTURES_DIR / "pt-figures-two-column.expected.md").read_text(encoding="utf-8")
    embeds = re.findall(
        r"!\[\[assets/monitoramento-hidrologico-com-sensores-de-baixo-custo-na-bacia-do-tiete/fig-\d+\.png\]\]",
        md,
    )
    assert embeds == [
        "![[assets/monitoramento-hidrologico-com-sensores-de-baixo-custo-na-bacia-do-tiete/fig-1.png]]",
        "![[assets/monitoramento-hidrologico-com-sensores-de-baixo-custo-na-bacia-do-tiete/fig-2.png]]",
    ]
    assert "Ferreira, Costa e Nascimento" not in md
    assert "Precipitação Mensal (mm) e Nível Médio do Rio (m) - 2024" not in md


def _gfm_tables(name: str) -> list[list[list[str]]]:
    """The tables of an expected note, without their delimiter rows."""
    tables: list[list[list[str]]] = [[]]
    for line in (FIXTURES_DIR / name).read_text(encoding="utf-8").splitlines():
        if line.startswith("|"):
            tables[-1].append([cell.strip() for cell in line[1:-1].split("|")])
        elif tables[-1]:
            tables.append([])
    return [[table[0], *table[2:]] for table in tables if table]


@pytest.mark.parametrize("name", ["en-tables", "pt-tables-two-column"])
def test_table_fixtures_print_every_expected_cell(name: str) -> None:
    with pymupdf.open(FIXTURES_DIR / f"{name}.pdf") as doc:
        printed = "".join("".join(page.get_text("text") for page in doc).split())
        assert not any(page.get_images() for page in doc)

    tables = _gfm_tables(f"{name}.expected.md")
    assert len(tables) == 2
    for table in tables:
        assert len({len(row) for row in table}) == 1, "every row needs the same number of cells"
        for row in table[1:]:
            for cell in row:
                plain = re.sub(r"</?sup>|\*", "", cell)
                assert "".join(plain.split()) in printed, cell
    assert any("" in row for table in tables for row in table), "the fixture should have empty cells"


def test_table_fixtures_draw_the_intended_rules() -> None:
    def rules(page: pymupdf.Page) -> tuple[int, int]:
        rects = [d["rect"] for d in page.get_drawings()]
        return sum(r.width > r.height for r in rects), sum(r.height > r.width for r in rects)

    with pymupdf.open(FIXTURES_DIR / "en-tables.pdf") as doc:
        assert rules(doc[0]) == (7, 0), "booktabs: horizontal rules only"
        assert rules(doc[1]) == (0, 0), "the second table has no rules at all"
    with pymupdf.open(FIXTURES_DIR / "pt-tables-two-column.pdf") as doc:
        inside = [d["rect"] for d in doc[0].get_drawings()]
        assert len(inside) == 3
        assert all(r.x1 < doc[0].rect.width / 2 for r in inside), "Tabela 1 sits in the left column"
        assert len(doc[1].get_drawings()) == 20, "Tabela 2 draws all the borders of 5 x 4 cells"


def test_en_centered_math_alignment_code_and_scripts() -> None:
    with pymupdf.open(FIXTURES_DIR / "en-centered-math.pdf") as doc:
        # Zero figures (no raster images, no vector drawings)
        assert sum(len(p.get_images()) for p in doc) == 0
        assert sum(len(p.get_drawings()) for p in doc) == 0

        # Centered epigraph on page 1
        mid_x = doc[0].rect.width / 2.0
        epi_lines = [
            line
            for block in doc[0].get_text("dict")["blocks"]
            for line in block.get("lines", [])
            if "bargain between physical fidelity" in "".join(s["text"] for s in line["spans"])
        ]
        assert len(epi_lines) == 1
        lx0, _, lx1, _ = epi_lines[0]["bbox"]
        assert abs(((lx0 + lx1) / 2.0) - mid_x) < 2.0

        # Centered display equation on page 1
        eq_lines = [
            line
            for block in doc[0].get_text("dict")["blocks"]
            for line in block.get("lines", [])
            if "exp(-" in "".join(s["text"] for s in line["spans"])
        ]
        assert len(eq_lines) == 1
        ex0, _, ex1, _ = eq_lines[0]["bbox"]
        assert abs(((ex0 + ex1) / 2.0) - mid_x) < 2.0

        # Monospace Courier code snippet on page 2
        mono_spans = [
            s for pno, s in all_spans(doc) if pno == 2 and s["font"] == "Courier"
        ]
        assert len(mono_spans) >= 10
        assert any("def arrhenius_rate" in s["text"] for s in mono_spans)

        # Baseline-shifted smaller-size superscripts and subscripts on page 1
        small_scripts = [
            s for pno, s in all_spans(doc) if pno == 1 and s["size"] <= 7.6
        ]
        script_texts = {s["text"].strip() for s in small_scripts}
        assert {"2", "3", "-6", "a", "0", "1", "4", "-1"}.issubset(script_texts)

    md = (FIXTURES_DIR / "en-centered-math.expected.md").read_text(encoding="utf-8")
    assert "Kowalski and Lindholm" not in md
    assert "H<sub>2</sub>O" in md
    assert "x<sup>2</sup>" in md
    assert "```python" in md
    assert "def arrhenius_rate" in md
