"""Core data structures, coordinate normalization, and JSON report serialization.

Matches the Rust contract in `crates/folio-core/src/figures.rs` and
`crates/folio-core/src/model.rs` (schema version 1).
"""

from __future__ import annotations

from dataclasses import dataclass, field
import json
from typing import Any, Literal

import pymupdf

SCHEMA_VERSION: int = 1

FigureKind = Literal["raster", "vector"]


def _clean_float(value: float) -> float:
    rounded = round(float(value), 2)
    return 0.0 if abs(rounded) < 1e-9 else rounded


@dataclass(frozen=True)
class Rect:
    """Axis-aligned rectangle in PDF points, top-left origin, CropBox-relative."""

    x0: float
    y0: float
    x1: float
    y1: float

    @classmethod
    def from_pymupdf(cls, rect: pymupdf.Rect) -> Rect:
        x0, x1 = (rect.x0, rect.x1) if rect.x0 <= rect.x1 else (rect.x1, rect.x0)
        y0, y1 = (rect.y0, rect.y1) if rect.y0 <= rect.y1 else (rect.y1, rect.y0)
        return cls(float(x0), float(y0), float(x1), float(y1))

    def to_pymupdf(self) -> pymupdf.Rect:
        return pymupdf.Rect(self.x0, self.y0, self.x1, self.y1)

    @property
    def width(self) -> float:
        return max(0.0, self.x1 - self.x0)

    @property
    def height(self) -> float:
        return max(0.0, self.y1 - self.y0)

    @property
    def area(self) -> float:
        return self.width * self.height

    @property
    def cx(self) -> float:
        return (self.x0 + self.x1) * 0.5

    @property
    def cy(self) -> float:
        return (self.y0 + self.y1) * 0.5

    @property
    def is_empty(self) -> bool:
        return self.width <= 0.0 or self.height <= 0.0

    def union(self, other: Rect) -> Rect:
        return Rect(
            min(self.x0, other.x0),
            min(self.y0, other.y0),
            max(self.x1, other.x1),
            max(self.y1, other.y1),
        )

    def intersect(self, other: Rect) -> Rect:
        x0 = max(self.x0, other.x0)
        y0 = max(self.y0, other.y0)
        x1 = min(self.x1, other.x1)
        y1 = min(self.y1, other.y1)
        if x1 <= x0 or y1 <= y0:
            return Rect(0.0, 0.0, 0.0, 0.0)
        return Rect(x0, y0, x1, y1)

    def clamp(self, bounds: Rect) -> Rect:
        return self.intersect(bounds)

    def expand(self, pad: float) -> Rect:
        return Rect(self.x0 - pad, self.y0 - pad, self.x1 + pad, self.y1 + pad)

    def contains(self, other: Rect, tol: float = 0.0) -> bool:
        return (
            other.x0 >= self.x0 - tol
            and other.y0 >= self.y0 - tol
            and other.x1 <= self.x1 + tol
            and other.y1 <= self.y1 + tol
        )

    def horizontal_overlap(self, other: Rect) -> float:
        return max(0.0, min(self.x1, other.x1) - max(self.x0, other.x0))

    def vertical_overlap(self, other: Rect) -> float:
        return max(0.0, min(self.y1, other.y1) - max(self.y0, other.y0))

    def dx_gap(self, other: Rect) -> float:
        return max(0.0, max(self.x0 - other.x1, other.x0 - self.x1))

    def dy_gap(self, other: Rect) -> float:
        return max(0.0, max(self.y0 - other.y1, other.y0 - self.y1))

    def gap_to(self, other: Rect) -> float:
        """Chebyshev distance between two rectangles (0.0 if touching/overlapping)."""
        return max(self.dx_gap(other), self.dy_gap(other))

    def overlaps(self, other: Rect, tol: float = 0.0) -> bool:
        return self.gap_to(other) <= tol

    def iou(self, other: Rect) -> float:
        inter = self.intersect(other).area
        if inter <= 0.0:
            return 0.0
        union_area = self.area + other.area - inter
        return inter / union_area if union_area > 0.0 else 0.0

    def to_dict(self) -> dict[str, float]:
        return {
            "x0": _clean_float(self.x0),
            "y0": _clean_float(self.y0),
            "x1": _clean_float(self.x1),
            "y1": _clean_float(self.y1),
        }


def page_bounds(page: pymupdf.Page) -> Rect:
    """Return the visible, rotation-normalized, CropBox-relative page rectangle."""
    return Rect.from_pymupdf(page.rect)


def normalize_rect(raw: pymupdf.Rect | tuple[float, float, float, float], page: pymupdf.Page) -> Rect:
    """Normalize an unrotated CropBox-relative PyMuPDF rect into visual coordinates.

    PyMuPDF's `get_drawings()`, `get_image_rects()`, and `get_text()` return
    CropBox-relative coordinates *before* page rotation is applied, whereas
    `page.rect` and `page.get_pixmap(clip=...)` operate in rotated visual space.
    Multiplying by `page.rotation_matrix` brings everything into one consistent
    top-left, CropBox-relative, rotation-normalized coordinate frame.
    """
    r = raw if isinstance(raw, pymupdf.Rect) else pymupdf.Rect(raw)
    if page.rotation % 360 != 0:
        r = r * page.rotation_matrix
    return Rect.from_pymupdf(r)


@dataclass
class CandidateFigure:
    """Intermediate figure candidate prior to final ID assignment and file output."""

    page: int
    bbox: Rect
    kind: FigureKind
    xref: int | None = None
    smask: int = 0
    render_from_page: bool = False
    caption: str | None = None
    caption_bbox: Rect | None = None


@dataclass(frozen=True)
class Figure:
    """Final figure entry matching `folio_core::model::Figure`."""

    id: str
    page: int
    bbox: Rect
    kind: FigureKind
    file: str
    caption: str | None = None
    caption_bbox: Rect | None = None

    def to_dict(self) -> dict[str, Any]:
        return {
            "id": self.id,
            "page": self.page,
            "bbox": self.bbox.to_dict(),
            "kind": self.kind,
            "file": self.file,
            "caption": self.caption,
            "caption_bbox": self.caption_bbox.to_dict() if self.caption_bbox is not None else None,
        }


@dataclass
class FigureReport:
    """Top-level JSON report matching `folio_core::figures::FigureReport`."""

    figures: list[Figure] = field(default_factory=list)
    warnings: list[str] = field(default_factory=list)
    schema: int = SCHEMA_VERSION

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema": self.schema,
            "figures": [fig.to_dict() for fig in self.figures],
            "warnings": list(self.warnings),
        }

    def to_json(self) -> str:
        return json.dumps(self.to_dict(), ensure_ascii=False)


def sort_candidates(candidates: list[CandidateFigure]) -> list[CandidateFigure]:
    """Order figures in document order: page, then top-to-bottom, then left-to-right."""
    return sorted(
        candidates,
        key=lambda c: (c.page, _clean_float(c.bbox.y0), _clean_float(c.bbox.x0)),
    )
