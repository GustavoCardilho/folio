"""Programmatic PyMuPDF fixtures for testing folio-images."""

from __future__ import annotations

from pathlib import Path

import pymupdf
import pytest


def make_rgb_png_bytes(width: int = 120, height: int = 90, color: tuple[int, int, int] = (40, 110, 210)) -> bytes:
    """Create a valid in-memory PNG with a simple two-tone pattern."""
    pix = pymupdf.Pixmap(pymupdf.csRGB, pymupdf.IRect(0, 0, width, height), False)
    pix.set_rect(pix.irect, color)
    pix.set_rect(pymupdf.IRect(width // 4, height // 4, 3 * width // 4, 3 * height // 4), (235, 190, 40))
    return pix.tobytes("png")


def make_rgba_png_bytes(width: int = 100, height: int = 80) -> bytes:
    """Create a valid in-memory PNG with an alpha channel."""
    pix = pymupdf.Pixmap(pymupdf.csRGB, pymupdf.IRect(0, 0, width, height), True)
    pix.set_rect(pix.irect, (30, 160, 90, 200))
    return pix.tobytes("png")


def make_jpeg_bytes(width: int = 140, height: int = 100, color: tuple[int, int, int] = (180, 60, 50)) -> bytes:
    """Create a valid in-memory RGB JPEG."""
    pix = pymupdf.Pixmap(pymupdf.csRGB, pymupdf.IRect(0, 0, width, height), False)
    pix.set_rect(pix.irect, color)
    return pix.tobytes("jpeg")


def make_cmyk_pixmap(width: int = 100, height: int = 80) -> pymupdf.Pixmap:
    """Create a CMYK PyMuPDF Pixmap."""
    pix = pymupdf.Pixmap(pymupdf.csCMYK, pymupdf.IRect(0, 0, width, height), False)
    pix.set_rect(pix.irect, (200, 30, 10, 20))
    return pix


def draw_bar_chart(
    page: pymupdf.Page,
    origin_x: float,
    origin_y: float,
    width: float = 200.0,
    height: float = 120.0,
    *,
    labels: tuple[str, ...] = ("A", "B", "C", "D"),
    values: tuple[float, ...] = (0.35, 0.85, 0.55, 0.72),
    y_title: str | None = None,
    x_title: str | None = None,
) -> pymupdf.Rect:
    """Draw a vector bar chart with axes, filled bars, and tick/axis labels.

    Returns the bounding box of the plotted axes+bars (excluding external labels).
    """
    x0 = origin_x
    y0 = origin_y
    x1 = origin_x + width
    y1 = origin_y + height

    shape = page.new_shape()
    # Y-axis and X-axis
    shape.draw_line((x0, y0), (x0, y1))
    shape.draw_line((x0, y1), (x1, y1))
    shape.finish(color=(0.1, 0.1, 0.1), width=1.2)

    # Bars
    n = len(values)
    slot = (width - 20.0) / n
    bar_w = slot * 0.62
    colors = [(0.2, 0.45, 0.8), (0.85, 0.35, 0.2), (0.2, 0.65, 0.4), (0.65, 0.3, 0.75)]
    for i, val in enumerate(values):
        bx0 = x0 + 12.0 + i * slot
        bx1 = bx0 + bar_w
        by0 = y1 - val * (height - 12.0)
        bar_rect = pymupdf.Rect(bx0, by0, bx1, y1)
        shape.draw_rect(bar_rect)
        shape.finish(color=(0.1, 0.1, 0.1), fill=colors[i % len(colors)], width=0.8)
        if i < len(labels):
            page.insert_text((bx0 + bar_w * 0.3, y1 + 11.0), labels[i], fontsize=8.5)

    # Y tick labels
    for tick_label, frac in (("0", 0.0), ("50", 0.5), ("100", 1.0)):
        ty = y1 - frac * (height - 12.0)
        shape.draw_line((x0 - 3.0, ty), (x0, ty))
        shape.finish(color=(0.1, 0.1, 0.1), width=0.8)
        page.insert_text((x0 - 18.0, ty + 3.0), tick_label, fontsize=8.0)

    shape.commit()

    if x_title:
        page.insert_text((x0 + width * 0.35, y1 + 22.0), x_title, fontsize=9.0)
    if y_title:
        page.insert_text((x0 - 36.0, y0 + height * 0.5), y_title, fontsize=8.5)

    return pymupdf.Rect(x0, y0, x1, y1)


@pytest.fixture
def raster_and_vector_pdf(tmp_path: Path) -> Path:
    """PDF with an embedded PNG (page 1, EN caption) and a vector bar chart (page 2, PT caption)."""
    pdf_path = tmp_path / "raster_and_vector.pdf"
    doc = pymupdf.open()

    # Page 1: intro paragraph + embedded PNG + EN caption
    p1 = doc.new_page(width=595, height=842)
    p1.insert_text(
        (72, 72),
        "Figure 1 shows an overview of the experimental setup used in this work.",
        fontsize=10.5,
    )
    img_rect = pymupdf.Rect(100, 120, 320, 270)
    p1.insert_image(img_rect, stream=make_rgb_png_bytes(220, 150))
    p1.insert_text((100, 286), "Figure 1: Experimental architecture overview.", fontsize=9.5)

    # Page 2: vector bar chart + axis labels + PT caption
    p2 = doc.new_page(width=595, height=842)
    p2.insert_text((72, 68), "Resultados comparativos entre os modelos avaliados.", fontsize=10.5)
    draw_bar_chart(p2, 110, 120, width=240, height=130, x_title="Modelo")
    p2.insert_text((90, 290), "Gráfico 2: Desempenho por modelo avaliado.", fontsize=9.5)

    doc.save(str(pdf_path))
    doc.close()
    return pdf_path


@pytest.fixture
def tables_and_rules_pdf(tmp_path: Path) -> Path:
    """PDF containing tables with rules, page borders, separators, and underlines (zero figures)."""
    pdf_path = tmp_path / "tables_and_rules.pdf"
    doc = pymupdf.open()
    page = doc.new_page(width=595, height=842)
    shape = page.new_shape()

    # 1. Full-page border frame
    shape.draw_rect(pymupdf.Rect(15, 15, 580, 827))
    shape.finish(color=(0.3, 0.3, 0.3), width=1.0)

    # 2. Horizontal section separator + underlined heading
    page.insert_text((72, 60), "1. Introduction", fontsize=14)
    shape.draw_line((72, 64), (180, 64))
    shape.finish(color=(0, 0, 0), width=0.8)
    shape.draw_line((72, 80), (520, 80))
    shape.finish(color=(0.5, 0.5, 0.5), width=0.6)

    # 3. Booktabs table (horizontal rules only)
    page.insert_text((72, 110), "Table 1: Summary of datasets.", fontsize=9.5)
    for y in (120, 138, 198):
        shape.draw_line((72, y), (460, y))
        shape.finish(color=(0, 0, 0), width=1.0)
    page.insert_text((80, 133), "Dataset          Samples        Accuracy", fontsize=9)
    page.insert_text((80, 154), "MNIST            60000          99.2%", fontsize=9)
    page.insert_text((80, 172), "CIFAR-10         50000          94.1%", fontsize=9)
    page.insert_text((80, 190), "ImageNet         1281167        81.4%", fontsize=9)

    # 4. Grid table (horizontal + vertical lines crossing + shaded header row)
    page.insert_text((72, 235), "Tabela 2: Comparação de métodos.", fontsize=9.5)
    shape.draw_rect(pymupdf.Rect(72, 245, 460, 265))
    shape.finish(color=(0, 0, 0), fill=(0.88, 0.88, 0.88), width=0.8)
    for y in (245, 265, 285, 305, 325):
        shape.draw_line((72, y), (460, y))
        shape.finish(color=(0, 0, 0), width=0.7)
    for x in (72, 200, 330, 460):
        shape.draw_line((x, 245), (x, 325))
        shape.finish(color=(0, 0, 0), width=0.7)
    page.insert_text((80, 259), "Método", fontsize=9)
    page.insert_text((210, 259), "Precisão", fontsize=9)
    page.insert_text((340, 259), "Tempo (ms)", fontsize=9)

    # 5. Cell-by-cell stroked rect grid table (3 rows x 3 cols)
    for row in range(3):
        for col in range(3):
            rx0 = 72 + col * 120
            ry0 = 370 + row * 24
            shape.draw_rect(pymupdf.Rect(rx0, ry0, rx0 + 120, ry0 + 24))
            shape.finish(color=(0, 0, 0), width=0.7)
            page.insert_text((rx0 + 8, ry0 + 16), f"R{row}C{col}", fontsize=8.5)

    shape.commit()
    doc.save(str(pdf_path))
    doc.close()
    return pdf_path


@pytest.fixture
def two_column_pdf(tmp_path: Path) -> Path:
    """Two-column page with a raster figure in the left column and a vector chart in the right."""
    pdf_path = tmp_path / "two_column.pdf"
    doc = pymupdf.open()
    page = doc.new_page(width=612, height=792)

    # Left column prose (x: 54..294)
    page.insert_text((54, 72), "Left column introduction text describing the", fontsize=9.5)
    page.insert_text((54, 85), "first experiment and sample input image.", fontsize=9.5)

    # Left column raster figure + PT caption
    left_img = pymupdf.Rect(64, 110, 274, 230)
    page.insert_image(left_img, stream=make_rgb_png_bytes(210, 120, (50, 140, 200)))
    page.insert_text((64, 246), "Figura 1: Amostra de entrada da coluna", fontsize=9.0)
    page.insert_text((64, 258), "esquerda com detalhes visuais.", fontsize=9.0)

    # Right column prose (x: 318..558)
    page.insert_text((318, 72), "Right column text presenting quantitative", fontsize=9.5)
    page.insert_text((318, 85), "results in the adjacent bar chart.", fontsize=9.5)

    # Right column vector bar chart + EN caption
    draw_bar_chart(page, 344, 115, width=196, height=110)
    page.insert_text((326, 250), "Fig. 2: Quantitative results in right column.", fontsize=9.0)

    doc.save(str(pdf_path))
    doc.close()
    return pdf_path
