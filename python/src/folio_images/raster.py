"""Raster figure extraction, filtering, and image serialization."""

from __future__ import annotations

from collections import defaultdict
from pathlib import Path

import pymupdf

from .report import CandidateFigure, Rect, normalize_rect, page_bounds

FULL_PAGE_RATIO = 0.90
MARGIN_LOGO_RATIO = 0.18
MIN_UNCLIPPED_AREA_RATIO = 0.92


def _is_upright_transform(matrix: pymupdf.Matrix) -> bool:
    """Return True when an image placement matrix has no rotation, flip, or skew."""
    a, b, c, d = matrix.a, matrix.b, matrix.c, matrix.d
    if a <= 0.0 or d <= 0.0:
        return False
    return abs(b) <= 1e-2 * max(abs(a), 1.0) and abs(c) <= 1e-2 * max(abs(d), 1.0)


def find_repeated_logo_xrefs(doc: pymupdf.Document) -> set[int]:
    """Identify image xrefs repeated across most pages (headers, footers, logos)."""
    num_pages = len(doc)
    if num_pages <= 1:
        return set()

    xref_pages: dict[int, set[int]] = defaultdict(set)
    xref_rects: dict[int, list[tuple[Rect, Rect]]] = defaultdict(list)

    for page_idx in range(num_pages):
        page = doc[page_idx]
        pbounds = page_bounds(page)
        for img in page.get_images(full=True):
            xref = int(img[0])
            if xref <= 0:
                continue
            xref_pages[xref].add(page_idx)
            if num_pages == 2:
                for raw_rect, _ in page.get_image_rects(xref, transform=True):
                    norm = normalize_rect(raw_rect, page).clamp(pbounds)
                    if not norm.is_empty:
                        xref_rects[xref].append((norm, pbounds))

    repeated: set[int] = set()
    if num_pages >= 3:
        for xref, pages in xref_pages.items():
            if len(pages) > num_pages / 2:
                repeated.add(xref)
    elif num_pages == 2:
        # On a 2-page document, only treat a shared xref as a logo when it sits
        # in the top or bottom margin at virtually the same position on both pages.
        for xref, pages in xref_pages.items():
            if len(pages) != 2:
                continue
            placements = xref_rects.get(xref, [])
            if len(placements) != 2:
                continue
            (r1, b1), (r2, b2) = placements
            same_pos = (
                abs(r1.x0 - r2.x0) <= 12.0
                and abs(r1.y0 - r2.y0) <= 12.0
                and abs(r1.x1 - r2.x1) <= 12.0
                and abs(r1.y1 - r2.y1) <= 12.0
            )
            in_header_or_footer = (
                r1.height <= b1.height * MARGIN_LOGO_RATIO
                and (r1.y1 <= b1.height * MARGIN_LOGO_RATIO or r1.y0 >= b1.height * (1.0 - MARGIN_LOGO_RATIO))
                and r2.height <= b2.height * MARGIN_LOGO_RATIO
            )
            if same_pos and in_header_or_footer:
                repeated.add(xref)

    return repeated


def extract_raster_candidates(
    doc: pymupdf.Document,
    page: pymupdf.Page,
    page_number: int,
    *,
    min_size: float,
    repeated_xrefs: set[int],
    warnings: list[str],
) -> list[CandidateFigure]:
    """Detect non-background, non-logo raster figures on one page."""
    pbounds = page_bounds(page)
    candidates: list[CandidateFigure] = []
    seen_xrefs: set[int] = set()

    for img in page.get_images(full=True):
        xref = int(img[0])
        smask = int(img[1])
        if xref <= 0 or xref in seen_xrefs or xref in repeated_xrefs:
            continue
        seen_xrefs.add(xref)

        try:
            placements = page.get_image_rects(xref, transform=True)
        except Exception as exc:
            warnings.append(f"page {page_number}: failed to locate image xref {xref}: {exc}")
            continue

        for raw_rect, matrix in placements:
            norm = normalize_rect(raw_rect, page)
            bbox = norm.clamp(pbounds)
            if bbox.width < min_size or bbox.height < min_size:
                continue

            # Skip full-page background images.
            if (
                pbounds.width > 0
                and pbounds.height > 0
                and bbox.width >= FULL_PAGE_RATIO * pbounds.width
                and bbox.height >= FULL_PAGE_RATIO * pbounds.height
            ):
                continue

            # Deduplicate identical overlapping placements on the same page.
            if any(existing.bbox.iou(bbox) >= 0.95 for existing in candidates):
                continue

            clipped_heavily = norm.area > 0 and (bbox.area / norm.area) < MIN_UNCLIPPED_AREA_RATIO
            rotated_page = (page.rotation % 360) != 0
            render_from_page = rotated_page or not _is_upright_transform(matrix) or clipped_heavily

            candidates.append(
                CandidateFigure(
                    page=page_number,
                    bbox=bbox,
                    kind="raster",
                    xref=xref,
                    smask=smask,
                    render_from_page=render_from_page,
                )
            )

    return candidates


def _can_keep_raw_jpeg(extracted: dict | None, smask: int) -> bool:
    """Return True when raw embedded JPEG bytes can be saved losslessly as-is."""
    if not extracted or smask > 0 or int(extracted.get("smask", 0)) > 0:
        return False
    if extracted.get("ext") != "jpeg":
        return False
    # Only keep grayscale (1) or RGB (3) JPEGs raw; CMYK (4) must be converted to RGB PNG.
    colorspace = int(extracted.get("colorspace", 0))
    return colorspace in (1, 3) and bool(extracted.get("image"))


def _pixmap_from_xref(
    doc: pymupdf.Document,
    xref: int,
    smask: int,
) -> pymupdf.Pixmap | None:
    """Build an RGB/RGBA/Grayscale PyMuPDF Pixmap from a PDF image xref and optional soft mask."""
    base = pymupdf.Pixmap(doc, xref)
    if smask > 0:
        if base.alpha:
            base = pymupdf.Pixmap(base, 0)
        if base.colorspace != pymupdf.csRGB:
            base = pymupdf.Pixmap(pymupdf.csRGB, base)

        mask = pymupdf.Pixmap(doc, smask)
        if mask.alpha:
            mask = pymupdf.Pixmap(mask, 0)
        if mask.colorspace != pymupdf.csGRAY:
            mask = pymupdf.Pixmap(pymupdf.csGRAY, mask)

        if (mask.width, mask.height) != (base.width, base.height):
            return None
        return pymupdf.Pixmap(base, mask)

    if base.colorspace is None or base.colorspace.n > 3:
        return pymupdf.Pixmap(pymupdf.csRGB, base)
    return base


def write_raster_figure(
    doc: pymupdf.Document,
    page: pymupdf.Page,
    candidate: CandidateFigure,
    out_dir: Path,
    fig_id: str,
    *,
    dpi: int,
    warnings: list[str],
) -> str:
    """Write a raster figure to `out_dir` and return its relative filename."""
    if not candidate.render_from_page and candidate.xref is not None:
        try:
            extracted = doc.extract_image(candidate.xref)
            if _can_keep_raw_jpeg(extracted, candidate.smask):
                filename = f"{fig_id}.jpg"
                (out_dir / filename).write_bytes(extracted["image"])
                return filename

            pix = _pixmap_from_xref(doc, candidate.xref, candidate.smask)
            if pix is not None:
                filename = f"{fig_id}.png"
                pix.save(str(out_dir / filename))
                return filename
        except Exception as exc:
            warnings.append(
                f"page {candidate.page}: direct extraction failed for {fig_id} (xref {candidate.xref}), "
                f"falling back to page render: {exc}"
            )

    filename = f"{fig_id}.png"
    pix = page.get_pixmap(clip=candidate.bbox.to_pymupdf(), dpi=dpi)
    pix.save(str(out_dir / filename))
    return filename
