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
