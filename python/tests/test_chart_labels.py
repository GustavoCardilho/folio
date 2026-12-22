"""The text of a chart is part of its picture; titles, captions and prose are not."""

from __future__ import annotations

from collections.abc import Callable
from pathlib import Path

import pymupdf

from folio_images import extract_figures
from folio_images.report import Figure

PLOT = pymupdf.Rect(150, 300, 350, 420)
PROSE = "This is a paragraph of the article, written in lines as long as the whole page."


def _plot(page: pymupdf.Page, box: pymupdf.Rect = PLOT) -> None:
    page.draw_rect(box, width=0.8)
    for i in range(6):
        x = box.x0 + 30 * i
        page.draw_line((x, box.y1 - 20 - 12 * i), (x + 30, box.y1 - 32 - 12 * i), color=(0.8, 0.2, 0.1))


def _prose(page: pymupdf.Page) -> None:
    for i in range(6):
        page.insert_text((72, 90 + 13 * i), PROSE, fontsize=10)


def _figures(tmp_path: Path, draw: Callable[[pymupdf.Page], None]) -> list[Figure]:
    pdf = tmp_path / "chart.pdf"
    with pymupdf.open() as doc:
        page = doc.new_page(width=595, height=842)
        _prose(page)
        draw(page)
        doc.save(pdf)
    return extract_figures(pdf, tmp_path / "out").figures


def test_long_names_written_sideways_under_the_axis_are_kept(tmp_path: Path) -> None:
    def draw(page: pymupdf.Page) -> None:
        _plot(page)
        for i in range(5):
            page.insert_text((170 + 40 * i, 465), "Category", fontsize=9, rotate=90)

    [figure] = _figures(tmp_path, draw)
    assert figure.bbox.y1 >= 464


def test_ticks_in_one_long_line_are_kept(tmp_path: Path) -> None:
    def draw(page: pymupdf.Page) -> None:
        _plot(page)
        page.insert_text((150, 432), "".join(str(year) for year in range(1993, 2007)), fontsize=6)

    [figure] = _figures(tmp_path, draw)
    assert figure.bbox.y1 >= 431


def test_label_across_the_edge_is_kept_whole(tmp_path: Path) -> None:
    def draw(page: pymupdf.Page) -> None:
        _plot(page)
        page.insert_text((108, 330), "stage ratio", fontsize=8)
        page.insert_text((90, 360), "Bottleneck", fontsize=8)

    [figure] = _figures(tmp_path, draw)
    assert figure.bbox.x0 <= 91


def test_title_across_the_edge_is_not_a_label(tmp_path: Path) -> None:
    def draw(page: pymupdf.Page) -> None:
        _plot(page)
        page.insert_text((150, 431), "note", fontsize=8)
        page.insert_text((150, 450), "A title of the article", fontsize=22)

    [figure] = _figures(tmp_path, draw)
    assert figure.bbox.y1 < 440


def _titled_chart(page: pymupdf.Page, x: float, y: float, number: int) -> None:
    page.insert_text((x, y), f"Gráfico {number}. Evolução do índice", fontsize=8)
    page.insert_text((x, y + 9), "Var %, a.s.", fontsize=6)
    for i in range(6):
        page.insert_text((x, y + 18 + 8 * i), f"{6 - i},0", fontsize=6)
    _plot(page, pymupdf.Rect(x + 14, y + 14, x + 200, y + 110))


def test_axis_right_below_the_title_belongs_to_the_chart(tmp_path: Path) -> None:
    [figure] = _figures(tmp_path, lambda page: _titled_chart(page, 100, 300, 1))
    assert figure.caption == "Gráfico 1. Evolução do índice"
    assert figure.bbox.x0 <= 101
    assert 300 < figure.bbox.y0 <= 305


def test_stacked_charts_keep_the_title_above_each(tmp_path: Path) -> None:
    def draw(page: pymupdf.Page) -> None:
        _titled_chart(page, 100, 300, 1)
        _titled_chart(page, 100, 430, 2)

    figures = _figures(tmp_path, draw)
    assert [f.caption for f in figures] == [
        "Gráfico 1. Evolução do índice",
        "Gráfico 2. Evolução do índice",
    ]
