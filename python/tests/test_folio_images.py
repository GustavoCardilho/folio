"""Test suite for the folio-images Python extraction engine."""

from __future__ import annotations

import json
from pathlib import Path
import subprocess
import sys

import pymupdf
import pytest

from folio_images import SCHEMA_VERSION, extract_figures
from folio_images.captions import is_caption_text
from folio_images.cli import main

from conftest import (
    draw_bar_chart,
    make_cmyk_pixmap,
    make_jpeg_bytes,
    make_rgb_png_bytes,
    make_rgba_png_bytes,
)


def _assert_rect_close(actual, expected: tuple[float, float, float, float], tol: float = 12.0) -> None:
    assert abs(actual.x0 - expected[0]) <= tol, f"x0 {actual.x0} vs {expected[0]}"
    assert abs(actual.y0 - expected[1]) <= tol, f"y0 {actual.y0} vs {expected[1]}"
    assert abs(actual.x1 - expected[2]) <= tol, f"x1 {actual.x1} vs {expected[2]}"
    assert abs(actual.y1 - expected[3]) <= tol, f"y1 {actual.y1} vs {expected[3]}"


def test_raster_and_vector_extraction_with_en_and_pt_captions(
    raster_and_vector_pdf: Path,
    tmp_path: Path,
) -> None:
    out_dir = tmp_path / "assets"
    report = extract_figures(raster_and_vector_pdf, out_dir, min_size=48.0, dpi=150)

    assert report.schema == SCHEMA_VERSION
    assert len(report.figures) == 2

    fig1, fig2 = report.figures

    # Page 1: embedded PNG + EN caption (inline prose "Figure 1 shows..." must NOT steal caption)
    assert fig1.id == "fig-1"
    assert fig1.page == 1
    assert fig1.kind == "raster"
    assert fig1.file == "fig-1.png"
    assert (out_dir / fig1.file).is_file()
    _assert_rect_close(fig1.bbox, (100, 120, 320, 270), tol=3.0)
    assert fig1.caption is not None
    assert fig1.caption.startswith("Figure 1:")
    assert "Experimental architecture overview" in fig1.caption
    assert fig1.caption_bbox is not None
    assert fig1.caption_bbox.y0 >= fig1.bbox.y1 - 2.0

    # Page 2: vector bar chart + axis labels + PT caption ("Gráfico 2:")
    assert fig2.id == "fig-2"
    assert fig2.page == 2
    assert fig2.kind == "vector"
    assert fig2.file == "fig-2.png"
    assert (out_dir / fig2.file).is_file()
    # Bbox should include y-axis tick labels (to the left of x=110) and x-axis labels (below y=250)
    assert fig2.bbox.x0 < 105.0
    assert fig2.bbox.x1 >= 345.0
    assert fig2.bbox.y0 <= 122.0
    assert fig2.bbox.y1 > 255.0
    # Must NOT swallow the caption into the figure bbox
    assert fig2.caption is not None
    assert fig2.caption.startswith("Gráfico 2:")
    assert fig2.caption_bbox is not None
    assert fig2.bbox.y1 <= fig2.caption_bbox.y0 + 2.0

    # Rendered vector PNG should match dpi scaling (~150/72 = 2.08x points)
    pix = pymupdf.Pixmap(str(out_dir / fig2.file))
    expected_w = fig2.bbox.width * (150.0 / 72.0)
    assert abs(pix.width - expected_w) <= 15.0


def test_tables_rules_borders_and_underlines_are_ignored(
    tables_and_rules_pdf: Path,
    tmp_path: Path,
) -> None:
    out_dir = tmp_path / "assets_tables"
    report = extract_figures(tables_and_rules_pdf, out_dir)
    assert report.figures == []
    assert out_dir.is_dir()


def test_two_column_page_separates_figures_and_captions(
    two_column_pdf: Path,
    tmp_path: Path,
) -> None:
    out_dir = tmp_path / "assets_two_col"
    report = extract_figures(two_column_pdf, out_dir)

    assert len(report.figures) == 2
    f1, f2 = report.figures
    assert [f.id for f in report.figures] == ["fig-1", "fig-2"]

    # Left column figure (y0=110) comes before right column chart (y0=115)
    assert f1.kind == "raster"
    assert f1.bbox.x1 < 300.0
    assert f1.caption is not None
    assert f1.caption.startswith("Figura 1:")
    assert "detalhes visuais" in f1.caption  # multi-line wrapped caption joined

    assert f2.kind == "vector"
    assert f2.bbox.x0 > 305.0
    assert f2.caption is not None
    assert f2.caption.startswith("Fig. 2:")
    assert "right column" in f2.caption


def test_skip_tiny_images_repeated_logos_and_full_page_background(tmp_path: Path) -> None:
    pdf_path = tmp_path / "filtering.pdf"
    doc = pymupdf.open()

    logo_bytes = make_rgb_png_bytes(80, 60, (120, 120, 120))
    tiny_bytes = make_rgb_png_bytes(30, 30, (200, 50, 50))
    bg_bytes = make_rgb_png_bytes(300, 400, (240, 240, 245))
    real_fig_bytes = make_rgb_png_bytes(180, 120, (20, 90, 180))

    # Insert logo once to get a shared xref, then reuse across pages via pixmap/stream?
    # Note: PyMuPDF deduplicates identical streams or we can reuse xref explicitly via insert_image(xref=...).
    logo_xref = 0
    for page_idx in range(4):
        page = doc.new_page(width=595, height=842)
        if page_idx == 0:
            logo_xref = page.insert_image(pymupdf.Rect(500, 20, 560, 75), stream=logo_bytes)
        else:
            page.insert_image(pymupdf.Rect(500, 20, 560, 75), xref=logo_xref)

        if page_idx == 0:
            # Tiny icon (< 48pt)
            page.insert_image(pymupdf.Rect(72, 100, 102, 130), stream=tiny_bytes)
            # Full-page background
            page.insert_image(pymupdf.Rect(0, 0, 595, 842), stream=bg_bytes)
        elif page_idx == 1:
            # One real figure on page 2
            page.insert_image(pymupdf.Rect(100, 200, 280, 320), stream=real_fig_bytes)
            page.insert_text((100, 336), "Imagem 1: Figura real no artigo.", fontsize=9.5)

    doc.save(str(pdf_path))
    doc.close()

    out_dir = tmp_path / "assets_filtered"
    report = extract_figures(pdf_path, out_dir, min_size=48.0)

    assert len(report.figures) == 1
    fig = report.figures[0]
    assert fig.id == "fig-1"
    assert fig.page == 2
    assert fig.caption is not None and fig.caption.startswith("Imagem 1:")
    _assert_rect_close(fig.bbox, (100, 200, 280, 320), tol=3.0)


def test_cmyk_rgba_and_jpeg_raster_formats(tmp_path: Path) -> None:
    pdf_path = tmp_path / "formats.pdf"
    doc = pymupdf.open()
    page = doc.new_page(width=595, height=842)

    # 1. CMYK image -> must be converted to RGB PNG
    page.insert_image(pymupdf.Rect(72, 80, 192, 170), pixmap=make_cmyk_pixmap(100, 80))
    page.insert_text((72, 184), "Figure 1: CMYK raster figure.", fontsize=9.5)

    # 2. RGBA image with alpha/smask -> valid PNG
    page.insert_image(pymupdf.Rect(72, 230, 192, 320), stream=make_rgba_png_bytes(100, 80))
    page.insert_text((72, 334), "Figure 2: Transparent PNG figure.", fontsize=9.5)

    # 3. Embedded RGB JPEG -> may stay lossless JPEG
    page.insert_image(pymupdf.Rect(72, 380, 212, 480), stream=make_jpeg_bytes(140, 100))
    page.insert_text((72, 494), "Chart 3: Embedded JPEG photograph.", fontsize=9.5)

    doc.save(str(pdf_path))
    doc.close()

    out_dir = tmp_path / "assets_formats"
    report = extract_figures(pdf_path, out_dir)

    assert len(report.figures) == 3
    f1, f2, f3 = report.figures

    assert f1.file == "fig-1.png"
    pix1 = pymupdf.Pixmap(str(out_dir / f1.file))
    assert pix1.colorspace is not None and pix1.colorspace.n == 3  # RGB, not CMYK

    assert f2.file == "fig-2.png"
    pix2 = pymupdf.Pixmap(str(out_dir / f2.file))
    assert pix2.width == 100 and pix2.height == 80

    assert f3.file == "fig-3.jpg"
    jpeg_bytes = (out_dir / f3.file).read_bytes()
    assert jpeg_bytes[:2] == b"\xff\xd8"  # JPEG SOI marker


def test_merge_subfigures_sharing_one_caption(tmp_path: Path) -> None:
    pdf_path = tmp_path / "subfigures.pdf"
    doc = pymupdf.open()
    page = doc.new_page(width=595, height=842)

    page.insert_image(pymupdf.Rect(72, 100, 232, 210), stream=make_rgb_png_bytes(160, 110, (40, 120, 200)))
    page.insert_image(pymupdf.Rect(272, 100, 432, 210), stream=make_rgb_png_bytes(160, 110, (200, 90, 40)))
    page.insert_text((144, 224), "(a)", fontsize=9.0)
    page.insert_text((344, 224), "(b)", fontsize=9.0)
    page.insert_text(
        (90, 242),
        "Figure 1: Side-by-side comparison of (a) baseline and (b) improved output.",
        fontsize=9.5,
    )

    doc.save(str(pdf_path))
    doc.close()

    out_dir = tmp_path / "assets_sub"
    report = extract_figures(pdf_path, out_dir)

    assert len(report.figures) == 1
    fig = report.figures[0]
    assert fig.id == "fig-1"
    assert fig.file == "fig-1.png"
    assert (out_dir / fig.file).is_file()
    # Union bbox spans from left of (a) to right of (b)
    assert fig.bbox.x0 <= 74.0
    assert fig.bbox.x1 >= 430.0
    assert fig.bbox.y0 <= 102.0
    assert fig.bbox.y1 >= 210.0
    assert fig.caption is not None and fig.caption.startswith("Figure 1:")


def test_caption_above_fallback_and_below_priority(tmp_path: Path) -> None:
    pdf_path = tmp_path / "caption_above.pdf"
    doc = pymupdf.open()
    page = doc.new_page(width=595, height=842)

    # Caption above a single figure (no caption below)
    page.insert_text((100, 95), "FIGURA 1: Legenda posicionada acima da imagem.", fontsize=9.5)
    page.insert_image(pymupdf.Rect(100, 110, 300, 230), stream=make_rgb_png_bytes(200, 120))

    # Figure with both an above caption and a below caption -> below wins
    page.insert_text((100, 330), "Figure 2: Above caption should lose.", fontsize=9.5)
    page.insert_image(pymupdf.Rect(100, 345, 300, 465), stream=make_rgb_png_bytes(200, 120))
    page.insert_text((100, 480), "Figure 3: Below caption should win.", fontsize=9.5)

    doc.save(str(pdf_path))
    doc.close()

    out_dir = tmp_path / "assets_cap_pos"
    report = extract_figures(pdf_path, out_dir)

    assert len(report.figures) == 2
    assert report.figures[0].caption is not None
    assert report.figures[0].caption.startswith("FIGURA 1:")
    assert report.figures[1].caption is not None
    assert report.figures[1].caption.startswith("Figure 3:")


def test_cropbox_and_rotation_normalized_coordinates(tmp_path: Path) -> None:
    pdf_path = tmp_path / "rotated_cropbox.pdf"
    doc = pymupdf.open()
    page = doc.new_page(width=600, height=800)

    # Draw a distinct red vector chart at (150, 200, 350, 320) in unrotated MediaBox coords
    draw_bar_chart(page, 150, 200, width=200, height=120)
    # Apply CropBox offset (50, 50, 550, 750) -> 500x700 visual unrotated
    page.set_cropbox(pymupdf.Rect(50, 50, 550, 750))
    # Rotate 90 degrees clockwise -> visual page is 700x500
    page.set_rotation(90)

    doc.save(str(pdf_path))
    doc.close()

    out_dir = tmp_path / "assets_rot"
    report = extract_figures(pdf_path, out_dir, dpi=100)

    assert len(report.figures) == 1
    fig = report.figures[0]
    # Unrotated CropBox rect of chart is roughly x=[100..300], y=[150..270] in 500x700.
    # Under 90 deg CW rotation (x' = 700 - y, y' = x):
    # x' ~ [430..550], y' ~ [100..300] inside 700x500!
    assert 0.0 <= fig.bbox.x0 < fig.bbox.x1 <= 700.0
    assert 0.0 <= fig.bbox.y0 < fig.bbox.y1 <= 500.0
    assert fig.bbox.x0 >= 380.0 and fig.bbox.x1 <= 600.0
    assert fig.bbox.y0 >= 60.0 and fig.bbox.y1 <= 340.0

    # Rendered PNG must contain non-white pixels (proving clip used visual rotated coords!)
    pix = pymupdf.Pixmap(str(out_dir / fig.file))
    non_white = 0
    for y in range(0, pix.height, 4):
        for x in range(0, pix.width, 4):
            r, g, b = pix.pixel(x, y)[:3]
            if r < 245 or g < 245 or b < 245:
                non_white += 1
    assert non_white > 50


def test_vector_line_chart_and_flowchart_detected(tmp_path: Path) -> None:
    pdf_path = tmp_path / "vector_variety.pdf"
    doc = pymupdf.open()
    page = doc.new_page(width=595, height=842)
    shape = page.new_shape()

    # 1. Line plot (axes + diagonal polyline)
    shape.draw_line((80, 100), (80, 210))
    shape.draw_line((80, 210), (260, 210))
    shape.finish(color=(0, 0, 0), width=1.0)
    pts = [(90, 195), (130, 165), (170, 140), (210, 125), (250, 112)]
    for p1, p2 in zip(pts, pts[1:]):
        shape.draw_line(p1, p2)
    shape.finish(color=(0.1, 0.4, 0.8), width=1.5)
    page.insert_text((80, 226), "Figure 1: Training loss curve.", fontsize=9.5)

    # 2. Flowchart with 3 separated stroked boxes (>= 48pt tall) + connecting arrows
    boxes = [
        pymupdf.Rect(80, 320, 160, 376),
        pymupdf.Rect(210, 320, 290, 376),
        pymupdf.Rect(340, 320, 420, 376),
    ]
    for box in boxes:
        shape.draw_rect(box)
        shape.finish(color=(0.1, 0.1, 0.1), width=1.0)
    shape.draw_line((160, 348), (210, 348))
    shape.draw_line((290, 348), (340, 348))
    shape.finish(color=(0.1, 0.1, 0.1), width=1.0)
    shape.commit()

    page.insert_text((95, 352), "Input", fontsize=9.0)
    page.insert_text((225, 352), "Process", fontsize=9.0)
    page.insert_text((355, 352), "Output", fontsize=9.0)
    page.insert_text((80, 396), "Figure 2: Pipeline flowchart.", fontsize=9.5)

    doc.save(str(pdf_path))
    doc.close()

    out_dir = tmp_path / "assets_variety"
    report = extract_figures(pdf_path, out_dir)
    assert len(report.figures) == 2
    assert all(f.kind == "vector" for f in report.figures)
    assert report.figures[0].caption and report.figures[0].caption.startswith("Figure 1:")
    assert report.figures[1].caption and report.figures[1].caption.startswith("Figure 2:")


def test_cli_stdout_json_and_unreadable_pdf_exit_code(
    raster_and_vector_pdf: Path,
    tmp_path: Path,
) -> None:
    out_dir = tmp_path / "cli_out"
    proc = subprocess.run(
        [sys.executable, "-m", "folio_images.cli", str(raster_and_vector_pdf), "--out", str(out_dir)],
        capture_output=True,
        text=True,
        check=False,
    )
    assert proc.returncode == 0, proc.stderr
    assert proc.stderr == ""
    data = json.loads(proc.stdout)
    assert data["schema"] == 1
    assert isinstance(data["warnings"], list)
    assert len(data["figures"]) == 2
    for fig in data["figures"]:
        assert set(fig.keys()) == {"id", "page", "bbox", "kind", "file", "caption", "caption_bbox"}
        assert set(fig["bbox"].keys()) == {"x0", "y0", "x1", "y1"}
        assert (out_dir / fig["file"]).is_file()

    # Unreadable / missing PDF -> non-zero exit, empty stdout, message on stderr
    bad_pdf = tmp_path / "corrupt.pdf"
    bad_pdf.write_bytes(b"not a pdf at all")
    proc_bad = subprocess.run(
        [sys.executable, "-m", "folio_images.cli", str(bad_pdf), "--out", str(tmp_path / "bad_out")],
        capture_output=True,
        text=True,
        check=False,
    )
    assert proc_bad.returncode != 0
    assert proc_bad.stdout == ""
    assert proc_bad.stderr.strip() != ""


def test_cli_missing_file_returns_nonzero(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    code = main([str(tmp_path / "does_not_exist.pdf"), "--out", str(tmp_path / "out")])
    captured = capsys.readouterr()
    assert code != 0
    assert captured.out == ""
    assert "not found" in captured.err.lower()


def test_encrypted_pdf_returns_nonzero(tmp_path: Path, capsys: pytest.CaptureFixture[str]) -> None:
    pdf_path = tmp_path / "encrypted.pdf"
    doc = pymupdf.open()
    page = doc.new_page()
    page.insert_text((72, 72), "Secret content", fontsize=11)
    doc.save(
        str(pdf_path),
        encryption=pymupdf.PDF_ENCRYPT_AES_256,
        user_pw="secret",
        owner_pw="owner",
    )
    doc.close()

    code = main([str(pdf_path), "--out", str(tmp_path / "out_enc")])
    captured = capsys.readouterr()
    assert code != 0
    assert captured.out == ""
    assert "encrypted" in captured.err.lower()


def test_document_order_and_framed_raster_dedup(tmp_path: Path) -> None:
    pdf_path = tmp_path / "order_and_frame.pdf"
    doc = pymupdf.open()

    # Page 1: top-right inserted before top-left, plus bottom figure, plus a vector border around top-left
    p1 = doc.new_page(width=612, height=792)
    p1.insert_image(pymupdf.Rect(330, 100, 510, 210), stream=make_rgb_png_bytes(180, 110, (200, 80, 50)))
    p1.insert_image(pymupdf.Rect(72, 100, 252, 210), stream=make_rgb_png_bytes(180, 110, (50, 110, 200)))
    # Frame around top-left raster must not produce a duplicate vector figure
    p1.draw_rect(pymupdf.Rect(71, 99, 253, 211), color=(0, 0, 0), width=1.0)
    p1.insert_image(pymupdf.Rect(72, 360, 252, 470), stream=make_rgb_png_bytes(180, 110, (40, 160, 90)))

    # Page 2: one figure at top
    p2 = doc.new_page(width=612, height=792)
    p2.insert_image(pymupdf.Rect(72, 80, 252, 190), stream=make_rgb_png_bytes(180, 110, (140, 60, 180)))

    doc.save(str(pdf_path))
    doc.close()

    out_dir = tmp_path / "assets_order"
    report = extract_figures(pdf_path, out_dir)

    assert [f.id for f in report.figures] == ["fig-1", "fig-2", "fig-3", "fig-4"]
    assert [(f.page, round(f.bbox.y0), round(f.bbox.x0)) for f in report.figures] == [
        (1, 100, 72),
        (1, 100, 330),
        (1, 360, 72),
        (2, 80, 72),
    ]


def test_thin_filled_table_rules_and_rotated_raster(tmp_path: Path) -> None:
    pdf_path = tmp_path / "filled_rules_and_rot_raster.pdf"
    doc = pymupdf.open()

    # Page 1: table drawn with thin filled black rectangles (as LaTeX booktabs produces)
    # alongside a real bar chart
    p1 = doc.new_page(width=595, height=842)
    for y in (90, 108, 168):
        p1.draw_rect(pymupdf.Rect(72, y, 480, y + 1.0), color=None, fill=(0, 0, 0))
    p1.insert_text((80, 103), "Col A      Col B      Col C", fontsize=9)
    p1.insert_text((80, 128), "10         20         30", fontsize=9)
    draw_bar_chart(p1, 100, 260, width=220, height=120)
    p1.insert_text((100, 410), "Figure 1: Bar chart below filled-rule table.", fontsize=9.5)

    # Page 2: rotated raster image with CropBox offset
    p2 = doc.new_page(width=600, height=800)
    p2.insert_image(pymupdf.Rect(150, 200, 330, 320), stream=make_rgb_png_bytes(180, 120, (220, 40, 40)))
    p2.set_cropbox(pymupdf.Rect(50, 50, 550, 750))
    p2.set_rotation(270)

    doc.save(str(pdf_path))
    doc.close()

    out_dir = tmp_path / "assets_mixed"
    report = extract_figures(pdf_path, out_dir, dpi=120)

    assert len(report.figures) == 2
    assert report.figures[0].page == 1
    assert report.figures[0].kind == "vector"
    assert report.figures[0].caption and report.figures[0].caption.startswith("Figure 1:")

    rot_fig = report.figures[1]
    assert rot_fig.page == 2
    assert rot_fig.kind == "raster"
    assert rot_fig.file == "fig-2.png"
    assert 0.0 <= rot_fig.bbox.x0 < rot_fig.bbox.x1 <= 700.0
    assert 0.0 <= rot_fig.bbox.y0 < rot_fig.bbox.y1 <= 500.0
    pix = pymupdf.Pixmap(str(out_dir / rot_fig.file))
    # Verify rendered rotated image actually contains the red pixels
    red_pixels = sum(
        1
        for y in range(0, pix.height, 4)
        for x in range(0, pix.width, 4)
        if pix.pixel(x, y)[0] > 180 and pix.pixel(x, y)[1] < 80
    )
    assert red_pixels > 50


@pytest.mark.parametrize(
    ("text", "expected"),
    [
        ("Figure 1: Accuracy per epoch.", True),
        ("Fig. 2. Loss curve", True),
        ("fig 3 - System diagram", True),
        ("FIGURA 4: Arquitetura proposta.", True),
        ("Gráfico 1 — Evolução anual", True),
        ("Grafico 2: Resultados", True),
        ("Imagem 5: Exemplo", True),
        ("Chart 10. Revenue", True),
        ("Figure 1", True),
        ("Figure 1 shows the accuracy across datasets.", False),
        ("Figura 2 mostra a evolução dos dados.", False),
        ("Table 1: Dataset statistics.", False),
        ("Just a regular paragraph.", False),
    ],
)
def test_caption_matcher_en_and_pt(text: str, expected: bool) -> None:
    assert is_caption_text(text) is expected
