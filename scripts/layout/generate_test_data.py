#!/usr/bin/env python3
"""Generate realistic Folio RawDocument JSON fixtures using PyMuPDF.

Creates synthetic academic article PDFs in memory with PyMuPDF, extracts glyph
runs via ``page.get_text("rawdict")``, converts them into ``folio_core::model``
JSON (``RawDocument`` and accompanying ``Vec<Figure>``), and writes them to
``crates/folio-core/tests/data/``.

Run via:
    uv run --project python python scripts/layout/generate_test_data.py
"""

from __future__ import annotations

import json
import os
from pathlib import Path
from typing import Any

import pymupdf

REPO_ROOT = Path(__file__).resolve().parents[2]
OUT_DIR = REPO_ROOT / "crates" / "folio-core" / "tests" / "data"

# Prefer Liberation TTF fonts (full Unicode for bullets/math/PT diacritics) if
# installed, falling back to PDF Base-14 fonts.
FONT_PATHS = {
    "regular": "/usr/share/fonts/liberation/LiberationSerif-Regular.ttf",
    "bold": "/usr/share/fonts/liberation/LiberationSerif-Bold.ttf",
    "italic": "/usr/share/fonts/liberation/LiberationSerif-Italic.ttf",
    "mono": "/usr/share/fonts/liberation/LiberationMono-Regular.ttf",
}
FALLBACK_FONTS = {
    "regular": "tiro",
    "bold": "tibo",
    "italic": "tiit",
    "mono": "cour",
}


def register_fonts(page: pymupdf.Page) -> dict[str, str]:
    """Register Unicode TTF fonts on `page` if available, else Base-14 names."""
    names: dict[str, str] = {}
    for role, path in FONT_PATHS.items():
        if os.path.exists(path):
            alias = f"f_{role}"
            page.insert_font(fontname=alias, fontfile=path)
            names[role] = alias
        else:
            names[role] = FALLBACK_FONTS[role]
    return names


def strip_subset_prefix(font_name: str) -> str:
    if "+" in font_name:
        prefix, rest = font_name.split("+", 1)
        if len(prefix) == 6 and prefix.isupper():
            return rest
    return font_name


def extract_raw_document(doc: pymupdf.Document, info_override: dict[str, Any] | None = None) -> dict[str, Any]:
    """Extract a PyMuPDF document into Folio's ``RawDocument`` JSON structure."""
    pages_out: list[dict[str, Any]] = []

    for page_idx, page in enumerate(doc, start=1):
        raw = page.get_text("rawdict")
        runs: list[dict[str, Any]] = []
        for block in raw.get("blocks", []):
            if block.get("type") != 0:
                continue
            for line in block.get("lines", []):
                for span in line.get("spans", []):
                    chars = span.get("chars", [])
                    text = "".join(c["c"] for c in chars)
                    if not text or text.isspace():
                        continue
                    font = strip_subset_prefix(span.get("font", ""))
                    flags = int(span.get("flags", 0))
                    fl = font.lower()
                    bold = bool(flags & 16) or ("bold" in fl)
                    italic = bool(flags & 2) or ("italic" in fl) or ("oblique" in fl)
                    monospace = bool(flags & 8) or ("mono" in fl) or ("courier" in fl)
                    x0, y0, x1, y1 = span["bbox"]
                    baseline = float(span["origin"][1])
                    runs.append(
                        {
                            "text": text,
                            "font": font,
                            "size": round(float(span["size"]), 2),
                            "bold": bold,
                            "italic": italic,
                            "monospace": monospace,
                            "color": int(span.get("color", 0)) & 0xFFFFFF,
                            "bbox": {
                                "x0": round(float(x0), 2),
                                "y0": round(float(y0), 2),
                                "x1": round(float(x1), 2),
                                "y1": round(float(y1), 2),
                            },
                            "baseline": round(baseline, 2),
                        }
                    )

        pages_out.append(
            {
                "number": page_idx,
                "width": round(float(page.rect.width), 2),
                "height": round(float(page.rect.height), 2),
                "runs": runs,
            }
        )

    meta = doc.metadata or {}
    info = {
        "title": meta.get("title") or None,
        "author": meta.get("author") or None,
        "subject": meta.get("subject") or None,
        "keywords": meta.get("keywords") or None,
        "creator": meta.get("creator") or None,
        "producer": meta.get("producer") or None,
        "creation_date": meta.get("creationDate") or None,
    }
    if info_override:
        info.update(info_override)

    return {"pages": pages_out, "info": info}


def insert_centered(page: pymupdf.Page, y: float, text: str, fontname: str, fontsize: float, x0: float = 54.0, x1: float = 558.0) -> None:
    font_obj = pymupdf.Font("tiro")
    if fontname.startswith("f_"):
        role = fontname[2:]
        font_obj = pymupdf.Font(fontfile=FONT_PATHS[role])
    w = font_obj.text_length(text, fontsize=fontsize)
    x = x0 + max(0.0, (x1 - x0 - w) / 2.0)
    page.insert_text((x, y), text, fontname=fontname, fontsize=fontsize)


def insert_line_fragments(
    page: pymupdf.Page,
    x: float,
    y: float,
    fragments: list[tuple[str, str, float, float]],
) -> None:
    """Insert inline styled fragments: list of ``(text, fontname, fontsize, dy_offset)``."""
    cur_x = x
    for text, fontname, fontsize, dy in fragments:
        if fontname.startswith("f_"):
            font_obj = pymupdf.Font(fontfile=FONT_PATHS[fontname[2:]])
        else:
            font_obj = pymupdf.Font(fontname)
        page.insert_text((cur_x, y + dy), text, fontname=fontname, fontsize=fontsize)
        cur_x += font_obj.text_length(text, fontsize=fontsize)


def build_en_two_column() -> tuple[dict[str, Any], list[dict[str, Any]]]:
    """3-page two-column English article with full-width title/abstract, figures,
    running headers/footers, lists, display math, table, and references."""
    doc = pymupdf.open()
    doc.set_metadata({"title": "Structured Layout Recovery for Academic PDFs", "creator": "Folio Test Generator"})

    W, H = 612.0, 792.0
    L_X0, L_X1 = 54.0, 294.0
    R_X0, R_X1 = 318.0, 558.0

    # ---- Page 1 ----
    p1 = doc.new_page(width=W, height=H)
    f = register_fonts(p1)

    # Running header + footer (page 1)
    p1.insert_text((54, 34), "Smith et al.   Journal of Layout Research", fontname=f["italic"], fontsize=8.5)
    p1.insert_text((540, 34), "1", fontname=f["regular"], fontsize=8.5)
    insert_centered(p1, 764, "- 1 -", f["regular"], 8.5)

    # Full-width Title, Authors, Affiliation, Copyright/DOI
    insert_centered(p1, 76, "Structured Layout Recovery for Academic PDFs", f["bold"], 16.0)
    insert_centered(p1, 98, "Alice Smith1*, Bob Jones2 and Carol Lee1", f["regular"], 10.5)
    insert_centered(p1, 113, "1 Department of Computer Science, University of Example, USA", f["italic"], 9.0)
    insert_centered(p1, 125, "2 Institute of Digital Publishing, Canada  alice@example.edu", f["italic"], 9.0)
    insert_centered(p1, 138, "© 2024 ACM. DOI: https://doi.org/10.1145/3600001.3600042.", f["regular"], 8.5)

    # Full-width Abstract + Keywords
    p1.insert_text((54, 162), "Abstract", fontname=f["bold"], fontsize=11.0)
    abs_lines = [
        "Digital academic articles are widely distributed as PDF files, yet editing and linking them inside",
        "personal knowledge bases remains difficult. We present a modular layout analysis pipeline that",
        "recovers reading order, headings, inline emphasis, and figures from born-digital PDFs with high",
        "accuracy across both English and Portuguese publications.",
    ]
    y = 178.0
    for ln in abs_lines:
        p1.insert_text((54, y), ln, fontname=f["regular"], fontsize=10.0)
        y += 12.5

    p1.insert_text(
        (54, y + 6.0),
        "Keywords: layout analysis, document understanding, two-column PDF, Obsidian.",
        fontname=f["italic"],
        fontsize=9.5,
    )

    # Two-column body on Page 1
    col_y0 = 258.0
    # Left column
    ly = col_y0
    p1.insert_text((L_X0, ly), "1 Introduction", fontname=f["bold"], fontsize=12.0)
    ly += 18.0
    left_p1 = [
        "Academic publishing relies heavily on multi-col-",
        "umn layouts that optimize print density. When",
        "extracting text naively, lines from the left and",
        "right columns interleave and destroy informa-",
        "tion flow. A well-",
        "known failure mode is broken words at margins.",
    ]
    for ln in left_p1:
        p1.insert_text((L_X0, ly), ln, fontname=f["regular"], fontsize=10.0)
        ly += 12.5

    ly += 10.0
    p1.insert_text((L_X0, ly), "1.1 Motivation", fontname=f["bold"], fontsize=11.0)
    ly += 16.0
    # Line with inline bold, italic, monospace, superscript, subscript
    insert_line_fragments(
        p1,
        L_X0,
        ly,
        [
            ("Our tool preserves ", f["regular"], 10.0, 0.0),
            ("bold", f["bold"], 10.0, 0.0),
            (", ", f["regular"], 10.0, 0.0),
            ("italic", f["italic"], 10.0, 0.0),
            (", and ", f["regular"], 10.0, 0.0),
            ("code", f["mono"], 9.5, 0.0),
            (" spans.", f["regular"], 10.0, 0.0),
        ],
    )
    ly += 12.5
    insert_line_fragments(
        p1,
        L_X0,
        ly,
        [
            ("Chemical formulas like H", f["regular"], 10.0, 0.0),
            ("2", f["regular"], 6.5, 2.5),
            ("O and x", f["regular"], 10.0, 0.0),
            ("2", f["regular"], 6.5, -3.8),
            (" stay intact.", f["regular"], 10.0, 0.0),
        ],
    )
    ly += 12.5
    p1.insert_text((L_X0, ly), "Key design goals include:", fontname=f["regular"], fontsize=10.0)
    ly += 16.0
    bullets = [
        "• Clean Obsidian Markdown without HTML soup.",
        "• Accurate column detection and reading order.",
        "• Real-time de-hyphenation across EN and PT.",
    ]
    for b in bullets:
        p1.insert_text((L_X0 + 8.0, ly), b, fontname=f["regular"], fontsize=10.0)
        ly += 13.0

    ly += 10.0
    p1.insert_text((L_X0, ly), "1.1.1 Reading Order", fontname=f["bold"], fontsize=10.0)
    ly += 15.0
    left_cont = [
        "Every column is processed from top to bottom",
        "before advancing to the next column. This",
        "sentence intentionally continues across the",
    ]
    for ln in left_cont:
        p1.insert_text((L_X0, ly), ln, fontname=f["regular"], fontsize=10.0)
        ly += 12.5

    # Right column on Page 1 (continues left column sentence!)
    ry = col_y0
    right_p1 = [
        "column boundary into the top of the right",
        "column so we verify seamless continuation.",
    ]
    for ln in right_p1:
        p1.insert_text((R_X0, ry), ln, fontname=f["regular"], fontsize=10.0)
        ry += 12.5

    ry += 12.0
    p1.insert_text((R_X0, ry), "2 Methodology", fontname=f["bold"], fontsize=12.0)
    ry += 18.0
    meth_lines = [
        "Our algorithm executes three ordered steps:",
    ]
    for ln in meth_lines:
        p1.insert_text((R_X0, ry), ln, fontname=f["regular"], fontsize=10.0)
        ry += 13.0
    ry += 4.0
    ordered_items = [
        "1. Filter text runs inside figure regions.",
        "2. Strip running headers and page numbers.",
        "3. Detect gutters and assemble blocks.",
    ]
    for item in ordered_items:
        p1.insert_text((R_X0 + 8.0, ry), item, fontname=f["regular"], fontsize=10.0)
        ry += 13.0

    ry += 14.0
    p1.insert_text((R_X0, ry), "The objective energy is minimized as:", fontname=f["regular"], fontsize=10.0)
    ry += 18.0
    # Display math equation with equation number
    p1.insert_text((R_X0 + 34.0, ry), "E = ∑ α · x + β", fontname=f["regular"], fontsize=10.0)
    p1.insert_text((R_X1 - 14.0, ry), "(1)", fontname=f["regular"], fontsize=10.0)
    ry += 20.0
    p1.insert_text((R_X0, ry), "Notice how real-", fontname=f["regular"], fontsize=10.0)
    ry += 12.5
    p1.insert_text((R_X0, ry), "time execution scales linearly with page count.", fontname=f["regular"], fontsize=10.0)

    # ---- Page 2 ----
    p2 = doc.new_page(width=W, height=H)
    f2 = register_fonts(p2)
    p2.insert_text((54, 34), "Smith et al.   Journal of Layout Research", fontname=f2["italic"], fontsize=8.5)
    p2.insert_text((540, 34), "2", fontname=f2["regular"], fontsize=8.5)
    insert_centered(p2, 764, "- 2 -", f2["regular"], 8.5)

    # Left column Page 2: Section 3 Results + Table (Preformatted)
    ly = 80.0
    p2.insert_text((L_X0, ly), "3 Results", fontname=f2["bold"], fontsize=12.0)
    ly += 18.0
    res_lines = [
        "We evaluated our pipeline on a diverse corpus",
        "of born-digital academic articles. Table 1 lists",
        "the precision and recall across all benchmarks.",
    ]
    for ln in res_lines:
        p2.insert_text((L_X0, ly), ln, fontname=f2["regular"], fontsize=10.0)
        ly += 12.5

    ly += 14.0
    # Aligned 3-column table inside Left Column -> Block::Preformatted
    table_rows = [
        ("Method", "Prec", "Rec"),
        ("Naive", "0.62", "0.58"),
        ("Heuristic", "0.84", "0.81"),
        ("Folio", "0.96", "0.95"),
    ]
    for c0, c1, c2 in table_rows:
        p2.insert_text((L_X0, ly), c0, fontname=f2["regular"], fontsize=9.5)
        p2.insert_text((L_X0 + 110.0, ly), c1, fontname=f2["regular"], fontsize=9.5)
        p2.insert_text((L_X0 + 175.0, ly), c2, fontname=f2["regular"], fontsize=9.5)
        ly += 12.0

    ly += 14.0
    for ln in [
        "These numbers confirm that gutter detection",
        "combined with semantic heading classification",
        "outperforms flat extraction baselines by wide",
        "margins on two-column conference papers.",
    ]:
        p2.insert_text((L_X0, ly), ln, fontname=f2["regular"], fontsize=10.0)
        ly += 12.5

    # Right column Page 2: paragraph before figure, vector figure + axis labels + caption, paragraph after figure
    ry = 80.0
    for ln in [
        "Figure 1 illustrates convergence across",
        "training epochs on the validation split.",
    ]:
        p2.insert_text((R_X0, ry), ln, fontname=f2["regular"], fontsize=10.0)
        ry += 12.5

    # Figure region in Right Column: bbox = (318, 120, 558, 250), caption_bbox = (318, 254, 558, 272)
    fig_bbox = pymupdf.Rect(318.0, 120.0, 558.0, 250.0)
    p2.draw_rect(fig_bbox, color=(0.2, 0.2, 0.2), width=0.8)
    # Axis labels INSIDE fig_bbox (must be dropped by layout analysis!)
    p2.insert_text((326.0, 145.0), "1.0", fontname=f2["regular"], fontsize=8.0)
    p2.insert_text((326.0, 190.0), "0.5", fontname=f2["regular"], fontsize=8.0)
    p2.insert_text((326.0, 235.0), "0.0", fontname=f2["regular"], fontsize=8.0)
    p2.insert_text((415.0, 244.0), "Epoch", fontname=f2["regular"], fontsize=8.0)
    # Caption inside caption_bbox (must also be dropped to avoid duplication!)
    p2.insert_text((318.0, 266.0), "Figure 1: Accuracy per epoch across baselines.", fontname=f2["italic"], fontsize=9.0)

    ry = 294.0
    for ln in [
        "As shown above, accuracy saturates rapidly",
        "after twenty iterations without overfitting.",
    ]:
        p2.insert_text((R_X0, ry), ln, fontname=f2["regular"], fontsize=10.0)
        ry += 12.5

    ry += 14.0
    p2.insert_text((R_X0, ry), "4 Conclusion", fontname=f2["bold"], fontsize=12.0)
    ry += 18.0
    for ln in [
        "We demonstrated a deterministic Rust layout",
        "analyzer capable of handling multi-column",
        "articles cleanly without heavy dependencies.",
    ]:
        p2.insert_text((R_X0, ry), ln, fontname=f2["regular"], fontsize=10.0)
        ry += 12.5

    # ---- Page 3: References ----
    p3 = doc.new_page(width=W, height=H)
    f3 = register_fonts(p3)
    p3.insert_text((54, 34), "Smith et al.   Journal of Layout Research", fontname=f3["italic"], fontsize=8.5)
    p3.insert_text((540, 34), "3", fontname=f3["regular"], fontsize=8.5)
    insert_centered(p3, 764, "- 3 -", f3["regular"], 8.5)

    ly = 80.0
    p3.insert_text((L_X0, ly), "References", fontname=f3["bold"], fontsize=12.0)
    ly += 18.0
    refs_left = [
        "[1] A. Author and B. Writer. Document Layout",
        "Analysis in Practice. In Proc. ICDAR, 2022.",
        "[2] C. Researcher. Column Detection via X-Cut",
        "Projections. Journal of Imaging, 14(2), 2023.",
    ]
    for ln in refs_left:
        p3.insert_text((L_X0, ly), ln, fontname=f3["regular"], fontsize=9.5)
        ly += 12.0

    ry = 80.0
    refs_right = [
        "[3] D. Scholar. De-hyphenation Heuristics for",
        "Multilingual Corpora. ACL Workshop, 2024.",
        "[4] E. Engineer. Born-Digital PDF Conversion",
        "to Editable Knowledge Graphs. ACM DocEng, 2024.",
    ]
    for ln in refs_right:
        p3.insert_text((R_X0, ry), ln, fontname=f3["regular"], fontsize=9.5)
        ry += 12.0

    figures = [
        {
            "id": "fig-1",
            "page": 2,
            "bbox": {"x0": 318.0, "y0": 120.0, "x1": 558.0, "y1": 250.0},
            "kind": "vector",
            "file": "fig-1.png",
            "caption": "Figure 1: Accuracy per epoch across baselines.",
            "caption_bbox": {"x0": 318.0, "y0": 254.0, "x1": 558.0, "y1": 272.0},
        }
    ]
    return extract_raw_document(doc), figures


def build_pt_one_column() -> tuple[dict[str, Any], list[dict[str, Any]]]:
    """2-page one-column Portuguese article with footnotes, PT hyphenation &
    clitics, implausible PdfInfo title, hanging-indent ABNT references, and a figure."""
    doc = pymupdf.open()
    doc.set_metadata({"title": "Microsoft Word - artigo_final.docx", "creator": "Word"})

    W, H = 595.0, 842.0  # A4
    X0, X1 = 72.0, 523.0

    # ---- Page 1 ----
    p1 = doc.new_page(width=W, height=H)
    f = register_fonts(p1)

    # Running header + footer
    p1.insert_text((X0, 36), "Silva, Pereira e Costa — Revista Brasileira de Computação", fontname=f["italic"], fontsize=8.5)
    insert_centered(p1, 812, "Página 1 de 2", f["regular"], 8.5, X0, X1)

    # Title (largest text on page 1 -> should beat implausible Info title)
    insert_centered(p1, 84, "Análise Estrutural de Artigos Acadêmicos Digitais", f["bold"], 16.0, X0, X1)
    insert_centered(p1, 108, "Maria da Silva1, João Pereira2 e Ana Costa1", f["regular"], 10.5, X0, X1)
    insert_centered(p1, 124, "1 Universidade de São Paulo, Brasil — maria@usp.br", f["italic"], 9.0, X0, X1)
    insert_centered(p1, 136, "2 Instituto de Computação, Campinas, Brasil", f["italic"], 9.0, X0, X1)
    insert_centered(p1, 150, "Publicado em 2024 • DOI: 10.1590/0102-311x00123424", f["regular"], 8.5, X0, X1)

    # Resumo + Palavras-chave
    p1.insert_text((X0, 180), "Resumo", fontname=f["bold"], fontsize=12.0)
    y = 198.0
    for ln in [
        "Neste artigo, apresentamos uma abordagem para a análise estrutural de artigos acadêmicos",
        "digitais em língua portuguesa. O método identifica títulos, seções, notas de rodapé e",
        "referências bibliográficas com alta precisão para edição posterior no Obsidian.",
    ]:
        p1.insert_text((X0, y), ln, fontname=f["regular"], fontsize=10.5)
        y += 14.0

    p1.insert_text(
        (X0, y + 6.0),
        "Palavras-chave: análise de layout; artigos científicos; notas de rodapé; Markdown.",
        fontname=f["italic"],
        fontsize=10.0,
    )

    # Section 1: Introdução with PT hyphenation, compounds, clitics, and footnote markers 1 and 2
    y = 282.0
    p1.insert_text((X0, y), "1. Introdução", fontname=f["bold"], fontsize=12.5)
    y += 20.0
    p1.insert_text((X0, y), "A área de compu-", fontname=f["regular"], fontsize=10.5)
    y += 14.0
    insert_line_fragments(
        p1,
        X0,
        y,
        [
            ("tação científica exige ferramentas confiáveis para o desen-", f["regular"], 10.5, 0.0),
        ],
    )
    y += 14.0
    insert_line_fragments(
        p1,
        X0,
        y,
        [
            ("volvimento de repositórios digitais", f["regular"], 10.5, 0.0),
            ("1", f["regular"], 6.8, -4.0),
            (". Na segunda-", f["regular"], 10.5, 0.0),
        ],
    )
    y += 14.0
    p1.insert_text((X0, y), "feira passada, decidimos fazê-", fontname=f["regular"], fontsize=10.5)
    y += 14.0
    p1.insert_text((X0, y), "lo de forma reprodutível, como disse-", fontname=f["regular"], fontsize=10.5)
    y += 14.0
    insert_line_fragments(
        p1,
        X0,
        y,
        [
            ("me o orientador sob o guarda-", f["regular"], 10.5, 0.0),
        ],
    )
    y += 14.0
    insert_line_fragments(
        p1,
        X0,
        y,
        [
            ("chuva do laboratório", f["regular"], 10.5, 0.0),
            ("2", f["regular"], 6.8, -4.0),
            (".", f["regular"], 10.5, 0.0),
        ],
    )

    # Section 2: Metodologia
    y += 26.0
    p1.insert_text((X0, y), "2. Metodologia", fontname=f["bold"], fontsize=12.5)
    y += 20.0
    p1.insert_text((X0, y), "2.1. Pré-processamento", fontname=f["bold"], fontsize=11.0)
    y += 18.0
    for ln in [
        "Os documentos são analisados diretamente a partir das coordenadas dos glifos extraídos.",
        "Cabeçalhos repetidos e números de página são removidos automaticamente antes da",
        "segmentação em blocos semânticos e detecção de alinhamento.",
    ]:
        p1.insert_text((X0, y), ln, fontname=f["regular"], fontsize=10.5)
        y += 14.0

    # Footnotes at bottom of Page 1 (small 8pt font, y > 62% of H)
    p1.draw_line((X0, 710), (240, 710), color=(0.3, 0.3, 0.3), width=0.5)
    insert_line_fragments(
        p1,
        X0,
        724.0,
        [
            ("1", f["regular"], 6.0, -2.5),
            (" Este trabalho foi financiado pela FAPESP sob o processo 2024/0001.", f["regular"], 8.0, 0.0),
        ],
    )
    insert_line_fragments(
        p1,
        X0,
        738.0,
        [
            ("2", f["regular"], 6.0, -2.5),
            (" O código-fonte completo encontra-se disponível em repositório aberto.", f["regular"], 8.0, 0.0),
        ],
    )

    # ---- Page 2 ----
    p2 = doc.new_page(width=W, height=H)
    f2 = register_fonts(p2)
    p2.insert_text((X0, 36), "Silva, Pereira e Costa — Revista Brasileira de Computação", fontname=f2["italic"], fontsize=8.5)
    insert_centered(p2, 812, "Página 2 de 2", f2["regular"], 8.5, X0, X1)

    y = 84.0
    p2.insert_text((X0, y), "3. Resultados", fontname=f2["bold"], fontsize=12.5)
    y += 20.0
    for ln in [
        "Os experimentos demonstram que a heurística de deshifenização preserva compostos",
        "e pronomes enclíticos do português enquanto recompõe palavras quebradas na margem.",
    ]:
        p2.insert_text((X0, y), ln, fontname=f2["regular"], fontsize=10.5)
        y += 14.0

    # Figure on Page 2
    fig_rect = pymupdf.Rect(120.0, 150.0, 475.0, 290.0)
    p2.draw_rect(fig_rect, color=(0.2, 0.2, 0.2), width=0.8)
    p2.insert_text((170.0, 215.0), "Extração -> Layout -> Markdown", fontname=f2["regular"], fontsize=9.0)
    p2.insert_text((150.0, 306.0), "Figura 1: Arquitetura do sistema proposto.", fontname=f2["italic"], fontsize=9.5)

    y = 336.0
    p2.insert_text((X0, y), "A Figura 1 resume o fluxo completo de conversão.", fontname=f2["regular"], fontsize=10.5)

    # Referências with hanging indent (ABNT style)
    y += 30.0
    p2.insert_text((X0, y), "Referências", fontname=f2["bold"], fontsize=12.5)
    y += 20.0
    # Entry 1 (hanging indent)
    p2.insert_text((X0, y), "SILVA, M. Processamento de Documentos Digitais em Português.", fontname=f2["regular"], fontsize=10.0)
    y += 13.0
    p2.insert_text((X0 + 18.0, y), "São Paulo: Editora Universitária, 2022.", fontname=f2["regular"], fontsize=10.0)
    y += 13.5
    # Entry 2 (hanging indent)
    p2.insert_text((X0, y), "PEREIRA, J.; COSTA, A. Análise de Layout para Artigos Científicos.", fontname=f2["regular"], fontsize=10.0)
    y += 13.0
    p2.insert_text((X0 + 18.0, y), "Revista Brasileira de Computação, v. 18, n. 2, p. 45-60, 2023.", fontname=f2["regular"], fontsize=10.0)

    figures = [
        {
            "id": "fig-1",
            "page": 2,
            "bbox": {"x0": 120.0, "y0": 150.0, "x1": 475.0, "y1": 290.0},
            "kind": "vector",
            "file": "fig-1.png",
            "caption": "Figura 1: Arquitetura do sistema proposto.",
            "caption_bbox": {"x0": 120.0, "y0": 294.0, "x1": 475.0, "y1": 314.0},
        }
    ]
    return extract_raw_document(doc), figures


def build_three_column_and_headers() -> tuple[dict[str, Any], list[dict[str, Any]]]:
    """2-page three-column newsletter/article testing 3-column reading order,
    alternating/repeated headers, and alignment classification."""
    doc = pymupdf.open()
    doc.set_metadata({"title": "Three Column Layout Benchmark"})

    W, H = 612.0, 792.0
    cols = [(36.0, 196.0), (218.0, 378.0), (400.0, 576.0)]

    for pnum in (1, 2):
        page = doc.new_page(width=W, height=H)
        f = register_fonts(page)
        page.insert_text((36.0, 32.0), f"Quarterly Review — Issue 9   Page {pnum}", fontname=f["italic"], fontsize=8.5)
        insert_centered(page, 764.0, f"{pnum} / 2", f["regular"], 8.5, 36.0, 576.0)

        y_start = 82.0
        if pnum == 1:
            insert_centered(page, 74.0, "Three Column Layout Benchmark", f["bold"], 15.0, 36.0, 576.0)
            y_start = 112.0

        for c_idx, (cx0, _cx1) in enumerate(cols):
            y = y_start
            if pnum == 1:
                page.insert_text((cx0, y), f"{c_idx + 1} Column {c_idx + 1}", fontname=f["bold"], fontsize=11.0)
                y += 16.0
            for ln_idx in range(10):
                page.insert_text(
                    (cx0, y),
                    f"P{pnum} C{c_idx + 1} line {ln_idx} sample prose text.",
                    fontname=f["regular"],
                    fontsize=9.5,
                )
                y += 12.5

    return extract_raw_document(doc), []


def main() -> None:
    OUT_DIR.mkdir(parents=True, exist_ok=True)

    datasets = [
        ("layout_en_two_column", build_en_two_column()),
        ("layout_pt_one_column", build_pt_one_column()),
        ("layout_three_column", build_three_column_and_headers()),
    ]

    for name, (raw_doc, figs) in datasets:
        raw_path = OUT_DIR / f"{name}.json"
        raw_path.write_text(json.dumps(raw_doc, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
        print(f"Wrote {raw_path.relative_to(REPO_ROOT)} ({len(raw_doc['pages'])} pages)")
        if figs:
            fig_path = OUT_DIR / f"{name}_figures.json"
            fig_path.write_text(json.dumps(figs, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
            print(f"Wrote {fig_path.relative_to(REPO_ROOT)} ({len(figs)} figures)")


if __name__ == "__main__":
    main()
