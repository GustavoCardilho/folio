"""What the page clips away is not part of a figure."""

from __future__ import annotations

from collections.abc import Callable
from pathlib import Path

import pymupdf

from folio_images import extract_figures

PLOT = pymupdf.Rect(100, 400, 300, 520)


def _chart(page: pymupdf.Page) -> None:
    page.draw_rect(PLOT, width=0.8)
    for i in range(6):
        x = PLOT.x0 + 30 * i
        page.draw_line((x, 500 - 12 * i), (x + 30, 488 - 12 * i), color=(0.8, 0.2, 0.1))


def _spike(doc: pymupdf.Document, page: pymupdf.Page) -> None:
    """A line from far above the plot to far below it, clipped to the plot."""
    height = page.rect.height
    clip = f"{PLOT.x0} {height - PLOT.y1} {PLOT.width} {PLOT.height} re W n"
    line = f"150 {height - 60} m 160 {height - 760} l 1 0 0 RG 1 w S"
    page.wrap_contents()
    xref = doc.get_new_xref()
    doc.update_object(xref, "<<>>")
    doc.update_stream(xref, f"q {clip} {line} Q".encode())
    contents = " ".join(f"{x} 0 R" for x in [*page.get_contents(), xref])
    doc.xref_set_key(page.xref, "Contents", f"[{contents}]")


def _figures(tmp_path: Path, draw: Callable[[pymupdf.Document, pymupdf.Page], None]) -> list[pymupdf.Rect]:
    pdf = tmp_path / "chart.pdf"
    with pymupdf.open() as doc:
        page = doc.new_page(width=595, height=842)
        draw(doc, page)
        doc.save(pdf)
    report = extract_figures(pdf, tmp_path / "out")
    return [pymupdf.Rect(*f.bbox.to_dict().values()) for f in report.figures]


def test_line_beyond_the_axes_does_not_stretch_the_figure(tmp_path: Path) -> None:
    def draw(doc: pymupdf.Document, page: pymupdf.Page) -> None:
        _chart(page)
        _spike(doc, page)

    [figure] = _figures(tmp_path, draw)
    assert figure.y0 > PLOT.y0 - 10
    assert figure.y1 < PLOT.y1 + 10


def test_framed_legend_beside_a_chart_belongs_to_it(tmp_path: Path) -> None:
    def draw(_doc: pymupdf.Document, page: pymupdf.Page) -> None:
        _chart(page)
        page.draw_rect((328, 420, 440, 490), width=0.8)
        for i, name in enumerate(["train", "test", "other"]):
            y = 435 + 20 * i
            page.draw_line((334, y), (358, y), color=(0, 0.3 * i, 1))
            page.insert_text((364, y + 3), name, fontsize=8)

    [figure] = _figures(tmp_path, draw)
    assert figure.x1 >= 439


def test_table_beside_a_chart_stays_text(tmp_path: Path) -> None:
    def draw(_doc: pymupdf.Document, page: pymupdf.Page) -> None:
        _chart(page)
        page.draw_rect((328, 420, 440, 490), width=0.8)
        for i in range(3):
            page.draw_line((328, 435 + 18 * i), (440, 435 + 18 * i))
            page.insert_text((334, 432 + 18 * i), f"row {i}", fontsize=8)

    [figure] = _figures(tmp_path, draw)
    assert figure.x1 < 328
