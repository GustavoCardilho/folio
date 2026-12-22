"""Tables with shaded cells are text, not figures; charts and heatmaps still are."""

from __future__ import annotations

from collections.abc import Callable
from pathlib import Path

import pymupdf
import pytest

from folio_images import extract_figures

ROWS = [
    ["Model", "Acc", "F1", "Time"],
    ["Alpha", "81.2", "79.0", "12"],
    ["Beta", "83.5", "80.1", "15"],
    ["Gamma", "84.9", "82.2", "31"],
    ["Delta", "85.0", "82.9", "44"],
]
X0, Y0, W, H = 72.0, 152.0, 80.0, 20.0
YELLOW = (1.0, 0.95, 0.6)

Fills = dict[tuple[int, int], tuple[float, float, float]]


def _lines(page: pymupdf.Page) -> None:
    for r in range(len(ROWS) + 1):
        page.draw_line((X0, Y0 + r * H), (X0 + 4 * W, Y0 + r * H), width=0.5)
    for c in range(5):
        page.draw_line((X0 + c * W, Y0), (X0 + c * W, Y0 + len(ROWS) * H), width=0.5)


def _cell_borders(page: pymupdf.Page) -> None:
    for r in range(len(ROWS)):
        for c in range(4):
            page.draw_rect((X0 + c * W, Y0 + r * H, X0 + (c + 1) * W, Y0 + (r + 1) * H), width=0.5)


def _booktabs(page: pymupdf.Page) -> None:
    for r in (0, 1, len(ROWS)):
        page.draw_line((X0, Y0 + r * H), (X0 + 4 * W, Y0 + r * H), width=0.7)


def _draw(fills: Fills, rules: Callable[[pymupdf.Page], None], *, text: bool = True) -> pymupdf.Document:
    doc = pymupdf.open()
    page = doc.new_page()
    for (r, c), color in fills.items():
        page.draw_rect((X0 + c * W, Y0 + r * H, X0 + (c + 1) * W, Y0 + (r + 1) * H), color=None, fill=color)
    rules(page)
    for r, row in enumerate(ROWS if text else []):
        for c, value in enumerate(row):
            page.insert_text((X0 + c * W + 5, Y0 + r * H + 13.5), value, fontsize=9)
    return doc


def _count(doc: pymupdf.Document, tmp_path: Path) -> int:
    pdf = tmp_path / "in.pdf"
    doc.save(str(pdf))
    doc.close()
    return len(extract_figures(pdf, tmp_path / "out").figures)


HEAT: Fills = {(r, c): (1.0, 1 - 0.12 * r, 1 - 0.12 * c) for r in range(1, 5) for c in range(1, 4)}


@pytest.mark.parametrize("rules", [_lines, _cell_borders])
@pytest.mark.parametrize(
    "fills",
    [
        {(2, 1): YELLOW, (4, 2): YELLOW},
        {(r, 0): YELLOW for r in range(5)},
        HEAT,
    ],
    ids=["highlighted cells", "shaded column", "shaded by value"],
)
def test_shaded_cells_of_a_grid_are_not_a_figure(
    fills: Fills, rules: Callable[[pymupdf.Page], None], tmp_path: Path
) -> None:
    assert _count(_draw(fills, rules), tmp_path) == 0


def test_highlighted_column_without_grid_is_not_a_figure(tmp_path: Path) -> None:
    assert _count(_draw({(r, 2): YELLOW for r in range(5)}, _booktabs), tmp_path) == 0


def test_heatmap_with_grid_lines_is_still_a_figure(tmp_path: Path) -> None:
    assert _count(_draw(HEAT, _lines, text=False), tmp_path) == 1


def test_bar_chart_with_grid_lines_and_values_is_still_a_figure(tmp_path: Path) -> None:
    doc = pymupdf.open()
    page = doc.new_page()
    for r in range(6):
        page.draw_line((X0, Y0 + r * H), (X0 + 4 * W, Y0 + r * H), width=0.5)
    for c, top in enumerate((0.7, 1.4, 2.0, 3.3)):
        bar = pymupdf.Rect(X0 + c * W + 15, Y0 + top * H, X0 + c * W + 60, Y0 + 5 * H)
        page.draw_rect(bar, color=None, fill=(0.3, 0.5, 0.8))
        page.insert_text((bar.x0 + 10, (bar.y0 + bar.y1) / 2 + 3), f"{100 - 10 * top:.0f}", fontsize=8)
    assert _count(doc, tmp_path) == 1


def _table(
    page: pymupdf.Page, rows: list[tuple[float, float]], *, shaded: list[tuple[float, float, float, float]]
) -> None:
    """Borders around the `(y0, y1)` rows, merged where a shaded box covers two of them."""
    for box in shaded:
        page.draw_rect(box, color=None, fill=(0.85, 0.85, 0.85))
    right = X0 + 4 * W
    for y0, y1 in rows:
        page.draw_line((X0, y1), (right, y1), width=0.5)
        for c in range(4):
            page.insert_text((X0 + c * W + 5, (y0 + y1) / 2 + 3), "12.5", fontsize=9)
    page.draw_line((X0, rows[0][0]), (right, rows[0][0]), width=0.5)
    for c in range(5):
        page.draw_line((X0 + c * W, rows[0][0]), (X0 + c * W, rows[-1][1]), width=0.5)


def test_merged_header_and_tall_bands_are_not_a_figure(tmp_path: Path) -> None:
    doc = pymupdf.open()
    page = doc.new_page()
    rows = [(150.0, 190.0), (190.0, 250.0), (250.0, 310.0), (310.0, 370.0)]
    right = X0 + 4 * W
    shaded = [
        (X0, 150, X0 + W, 190),  # over both lines of the header
        *((X0 + c * W, y, X0 + (c + 1) * W, y + 20) for c in (1, 2, 3) for y in (150, 170)),
        *((X0 + c * W, 250, X0 + (c + 1) * W, 310) for c in range(4)),
    ]
    _table(page, rows, shaded=shaded)
    page.draw_line((X0 + W, 170), (right, 170), width=0.5)
    for c in (1, 2, 3):
        page.insert_text((X0 + c * W + 5, 163), "Group", fontsize=9)
        page.insert_text((X0 + c * W + 5, 183), "Label", fontsize=9)
    assert _count(doc, tmp_path) == 0


def test_bars_drawn_as_one_path_are_a_figure(tmp_path: Path) -> None:
    doc = pymupdf.open()
    page = doc.new_page()
    page.draw_rect((X0, Y0, X0 + 320, Y0 + 200), width=0.5)
    for color, shift in (((0.7, 0.7, 1.0), 0), ((1.0, 0.7, 0.7), 14)):
        shape = page.new_shape()
        for i, top in enumerate((20, 60, 35, 90, 50)):
            x = X0 + 20 + i * 60 + shift
            shape.draw_rect((x, Y0 + top, x + 14, Y0 + 200))
        shape.finish(color=(0, 0, 0), fill=color, width=0.5)
        shape.commit()
    for i in range(12):
        page.insert_text((X0 + 22 + (i % 5) * 60, Y0 + 110 + i * 7), "Pass", fontsize=6)
    assert _count(doc, tmp_path) == 1


def test_paper_form_stays_a_figure(tmp_path: Path) -> None:
    doc = pymupdf.open()
    page = doc.new_page()
    fills = {(0, 0): (0.1, 0.1, 0.1), (3, 0): (0.1, 0.1, 0.1)}
    for (r, c), color in fills.items():
        page.draw_rect((X0 + c * W, Y0 + r * H, X0 + (c + 1) * W, Y0 + (r + 1) * H), color=None, fill=color)
    _lines(page)
    for r in range(5):
        page.insert_text((X0 + 5, Y0 + r * H + 13.5), f"Part {r}", fontsize=9)
        field = pymupdf.Widget()
        field.field_name = f"field{r}"
        field.field_type = pymupdf.PDF_WIDGET_TYPE_TEXT
        field.rect = pymupdf.Rect(X0 + W + 2, Y0 + r * H + 2, X0 + 4 * W - 2, Y0 + (r + 1) * H - 2)
        page.add_widget(field)
    assert _count(doc, tmp_path) == 1


def test_stripes_drawn_as_one_path_are_not_a_figure(tmp_path: Path) -> None:
    doc = pymupdf.open()
    page = doc.new_page()
    for rows, fill in (((0,), (0.1, 0.2, 0.5)), ((1, 2, 3, 4), (0.9, 0.9, 0.95))):
        shape = page.new_shape()
        for r in rows:
            for c in range(4):
                shape.draw_rect((X0 + c * W, Y0 + r * H, X0 + (c + 1) * W, Y0 + (r + 1) * H))
        shape.finish(color=None, fill=fill)
        shape.commit()
    for r in range(5):
        for c in range(4):
            page.insert_text((X0 + c * W + 5, Y0 + r * H + 13.5), "12.5", fontsize=9)
    assert _count(doc, tmp_path) == 0
