"""Folio image engine: extracts raster and vector figures from PDFs.

Output contract: see crates/folio-core/src/figures.rs (schema 1).
"""

from __future__ import annotations

from pathlib import Path

import pymupdf

from .captions import attach_captions_and_merge, extract_text_blocks
from .raster import extract_raster_candidates, find_repeated_logo_xrefs, write_raster_figure
from .report import (
    SCHEMA_VERSION,
    CandidateFigure,
    Figure,
    FigureKind,
    FigureReport,
    Rect,
    page_bounds,
    sort_candidates,
)
from .vector import extract_vector_candidates, write_vector_figure

__all__ = [
    "SCHEMA_VERSION",
    "Figure",
    "FigureKind",
    "FigureReport",
    "Rect",
    "UnreadablePdfError",
    "extract_figures",
]


class UnreadablePdfError(RuntimeError):
    """Raised when the input PDF cannot be opened or read."""


def _configure_mupdf_quiet() -> None:
    """Prevent MuPDF from writing warnings/errors directly to stdout/stderr."""
    if hasattr(pymupdf.TOOLS, "mupdf_display_errors"):
        pymupdf.TOOLS.mupdf_display_errors(False)
    if hasattr(pymupdf.TOOLS, "mupdf_display_warnings"):
        pymupdf.TOOLS.mupdf_display_warnings(False)
    if hasattr(pymupdf.TOOLS, "reset_mupdf_warnings"):
        pymupdf.TOOLS.reset_mupdf_warnings()


def extract_figures(
    pdf_path: str | Path,
    out_dir: str | Path,
    *,
    min_size: float = 48.0,
    dpi: int = 200,
) -> FigureReport:
    """Extract raster and vector figures from `pdf_path` and write images to `out_dir`."""
    _configure_mupdf_quiet()

    pdf = Path(pdf_path)
    if not pdf.is_file():
        raise UnreadablePdfError(f"PDF file not found: {pdf}")

    try:
        doc = pymupdf.open(str(pdf))
    except Exception as exc:
        raise UnreadablePdfError(f"failed to open PDF '{pdf}': {exc}") from exc

    try:
        if doc.is_encrypted and doc.needs_pass:
            raise UnreadablePdfError(f"PDF is encrypted and requires a password: {pdf}")
        if not doc.is_pdf:
            raise UnreadablePdfError(f"input file is not a valid PDF: {pdf}")

        assets_dir = Path(out_dir)
        assets_dir.mkdir(parents=True, exist_ok=True)

        warnings: list[str] = []
        repeated_xrefs = find_repeated_logo_xrefs(doc)
        all_candidates: list[CandidateFigure] = []

        for page_idx in range(len(doc)):
            page_number = page_idx + 1
            try:
                page = doc[page_idx]
                pbounds = page_bounds(page)
                text_blocks = extract_text_blocks(page)

                raster_cands = extract_raster_candidates(
                    doc,
                    page,
                    page_number,
                    min_size=min_size,
                    repeated_xrefs=repeated_xrefs,
                    warnings=warnings,
                )
                vector_cands, raster_cands = extract_vector_candidates(
                    page,
                    page_number,
                    min_size=min_size,
                    text_blocks=text_blocks,
                    raster_candidates=raster_cands,
                    warnings=warnings,
                )

                page_cands = attach_captions_and_merge(
                    raster_cands + vector_cands,
                    text_blocks,
                    pbounds,
                )
                all_candidates.extend(page_cands)
            except Exception as exc:
                warnings.append(f"page {page_number}: skipped due to error: {exc}")

        ordered = sort_candidates(all_candidates)
        figures: list[Figure] = []
        fig_counter = 0

        for cand in ordered:
            fig_counter += 1
            fig_id = f"fig-{fig_counter}"
            page = doc[cand.page - 1]
            try:
                if cand.kind == "vector" or cand.render_from_page:
                    filename = write_vector_figure(page, cand, assets_dir, fig_id, dpi=dpi)
                else:
                    filename = write_raster_figure(
                        doc,
                        page,
                        cand,
                        assets_dir,
                        fig_id,
                        dpi=dpi,
                        warnings=warnings,
                    )
            except Exception as exc:
                fig_counter -= 1
                warnings.append(f"page {cand.page}: failed to write figure at {cand.bbox.to_dict()}: {exc}")
                continue

            figures.append(
                Figure(
                    id=fig_id,
                    page=cand.page,
                    bbox=cand.bbox,
                    kind=cand.kind,
                    file=filename,
                    caption=cand.caption,
                    caption_bbox=cand.caption_bbox,
                )
            )

        if hasattr(pymupdf.TOOLS, "mupdf_warnings"):
            mupdf_warn = pymupdf.TOOLS.mupdf_warnings().strip()
            if mupdf_warn:
                for line in mupdf_warn.splitlines():
                    line = line.strip()
                    if line:
                        warnings.append(f"mupdf: {line}")

        return FigureReport(figures=figures, warnings=warnings)
    finally:
        doc.close()
