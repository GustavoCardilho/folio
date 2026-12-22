"""Vector figure detection (charts, diagrams), table/rule rejection, and PNG rendering."""

from __future__ import annotations

import math
from bisect import bisect_left, bisect_right
from collections import defaultdict
from dataclasses import dataclass
from pathlib import Path
from typing import Any

import pymupdf

from .captions import TextBlock, TextLine, is_caption_text, is_number_text, is_table_caption_text
from .report import CandidateFigure, Rect, normalize_rect, page_bounds

THIN_RULE_MAX = 3.0
CLUSTER_GAP = 14.0
# Widest space between a chart and the framed legend at its side.
LEGEND_GAP = 40.0
SECONDARY_ABSORB_GAP = 18.0
FULL_PAGE_RATIO = 0.88
FULL_CLUSTER_BORDER_RATIO = 0.90
ROW_STRIPE_WIDTH_RATIO = 0.85
ROW_STRIPE_MAX_HEIGHT = 32.0
TABLE_CAPTION_GAP = 28.0
CELL_EDGE_TOLERANCE = 2.0
MAX_SHADED_CELLS = 2_000
RENDER_PAD = 1.5
# Tallest label written sideways under an axis: a long category name.
SIDEWAYS_LABEL_MAX = 90.0
# How far a label must reach into a figure to be cut by its edge.
CUT_TOLERANCE = 1.0
# Text this many times larger than most of the page is a title, not a label.
TITLE_SIZE_RATIO = 1.6


def _is_near_white(color: tuple[float, ...] | list[float] | None) -> bool:
    if not color:
        return False
    return all(float(c) >= 0.98 for c in color)


@dataclass(frozen=True)
class _DrawingItem:
    bbox: Rect
    is_thin_rule: bool
    is_filled_shape: bool
    is_stroked_box: bool
    n_curves: int
    n_diag_lines: int
    n_hv_lines: int
    item_count: int
    fill: tuple[float, ...] | None = None


def _separate_rectangles(raw: dict[str, Any]) -> list[dict[str, Any]]:
    """Split one filled path made only of rectangles into one drawing for each.

    Layout programs paint all the shaded rows of a table as a single path, and
    charts all the bars of a series. Only their rectangles tell which one it is.
    """
    items = raw.get("items") or []
    if len(items) < 2 or raw.get("fill") is None or any(item[0] != "re" for item in items):
        return [raw]
    return [{**raw, "items": [item], "rect": item[1]} for item in items]


def _visible_drawings(page: pymupdf.Page) -> list[dict[str, Any]]:
    """The drawings of `page`, each with the area it is clipped to in `visible`.

    The line of a chart often runs far beyond its axes, and only the clip keeps
    it from being painted over the rest of the page.
    """
    drawings: list[dict[str, Any]] = []
    clips: list[tuple[int, pymupdf.Rect]] = []
    for raw in page.get_drawings(extended=True):
        level = raw.get("level") or 0
        while clips and clips[-1][0] >= level:
            clips.pop()
        if raw.get("type") == "clip":
            area = raw.get("scissor")
            if area is not None:
                clips.append((level, area))
        elif raw.get("type") != "group":
            drawings.append({**raw, "visible": clips[-1][1] if clips else None})
    return drawings


def _visible_rect(raw: dict[str, Any]) -> pymupdf.Rect | None:
    """The part of a drawing's box inside its clip. A line has no area, so an
    empty box is only out of sight if its sides are the wrong way round."""
    rect, area = raw.get("rect"), raw.get("visible")
    if rect is None or area is None:
        return rect
    x0, y0 = max(rect[0], area[0]), max(rect[1], area[1])
    x1, y1 = min(rect[2], area[2]), min(rect[3], area[3])
    return pymupdf.Rect(x0, y0, x1, y1) if x0 <= x1 and y0 <= y1 else None


def _analyze_drawing(raw: dict[str, Any], page: pymupdf.Page, pbounds: Rect) -> _DrawingItem | None:
    raw_rect = _visible_rect(raw)
    if raw_rect is None:
        return None
    norm = normalize_rect(raw_rect, page)
    if norm.width < 0.5 and norm.height < 0.5:
        return None

    stroke_color = raw.get("color")
    fill_color = raw.get("fill")
    stroke_opacity = raw.get("stroke_opacity")
    fill_opacity = raw.get("fill_opacity")

    has_stroke = stroke_color is not None and (stroke_opacity is None or float(stroke_opacity) > 0.0)
    has_fill = (
        fill_color is not None
        and (fill_opacity is None or float(fill_opacity) > 0.0)
        and not _is_near_white(fill_color)
    )

    if not has_stroke and not has_fill:
        return None

    # Purely horizontal or vertical stroked lines have 0 height or 0 width in PyMuPDF;
    # inflate the zero-thickness axis by half the stroke width before clamping.
    if norm.width < 0.5 or norm.height < 0.5:
        stroke_w = float(raw.get("width") or 0.5)
        half = max(stroke_w * 0.5, 0.5)
        x0, y0, x1, y1 = norm.x0, norm.y0, norm.x1, norm.y1
        if norm.width < 0.5:
            x0 -= half
            x1 += half
        if norm.height < 0.5:
            y0 -= half
            y1 += half
        norm = Rect(x0, y0, x1, y1)

    bbox = norm.clamp(pbounds)
    if bbox.is_empty:
        return None

    # Ignore full-page frames or background fills.
    if (
        pbounds.width > 0
        and pbounds.height > 0
        and bbox.width >= FULL_PAGE_RATIO * pbounds.width
        and bbox.height >= FULL_PAGE_RATIO * pbounds.height
    ):
        return None

    is_thin_rule = min(bbox.width, bbox.height) <= THIN_RULE_MAX

    n_curves = 0
    n_diag_lines = 0
    n_hv_lines = 0
    items = raw.get("items") or []

    if is_thin_rule:
        n_hv_lines = max(1, len(items))
    else:
        for item in items:
            if not item:
                continue
            op = item[0]
            if op == "c":
                n_curves += 1
            elif op == "l" and len(item) >= 3:
                p1, p2 = item[1], item[2]
                dx = abs(float(p1.x) - float(p2.x))
                dy = abs(float(p1.y) - float(p2.y))
                if dx > 1.5 and dy > 1.5:
                    n_diag_lines += 1
                else:
                    n_hv_lines += 1
            elif op == "qu" and len(item) >= 2:
                q = item[1]
                # Check if quad edges are axis-aligned
                xs = {round(float(p.x), 1) for p in (q.ul, q.ur, q.ll, q.lr)}
                ys = {round(float(p.y), 1) for p in (q.ul, q.ur, q.ll, q.lr)}
                if len(xs) > 2 or len(ys) > 2:
                    n_diag_lines += 1
                else:
                    n_hv_lines += 1

    is_filled_shape = not is_thin_rule and has_fill and bbox.area >= 16.0
    is_stroked_box = not is_thin_rule and has_stroke and not is_filled_shape and bbox.area >= 16.0

    return _DrawingItem(
        bbox=bbox,
        is_thin_rule=is_thin_rule,
        is_filled_shape=is_filled_shape,
        is_stroked_box=is_stroked_box,
        n_curves=n_curves,
        n_diag_lines=n_diag_lines,
        n_hv_lines=n_hv_lines,
        item_count=len(items),
        fill=tuple(round(float(c), 2) for c in fill_color) if has_fill else None,
    )


class _UnionFind:
    def __init__(self, n: int) -> None:
        self.parent = list(range(n))

    def find(self, x: int) -> int:
        while self.parent[x] != x:
            self.parent[x] = self.parent[self.parent[x]]
            x = self.parent[x]
        return x

    def union(self, a: int, b: int) -> None:
        ra, rb = self.find(a), self.find(b)
        if ra != rb:
            self.parent[rb] = ra


def _cluster_drawings(items: list[_DrawingItem], gap: float = CLUSTER_GAP) -> list[list[_DrawingItem]]:
    """Group drawings whose Chebyshev distance is at most `gap` (single linkage).

    Drawings are bucketed in cells of side `gap`: two that touch the same cell
    are always close enough, so only pairs from neighboring cells that are not
    linked yet need measuring. A plot with tens of thousands of points would
    take many minutes if every pair were compared.
    """
    uf = _UnionFind(len(items))
    cells: dict[tuple[int, int], list[int]] = defaultdict(list)
    for idx, item in enumerate(items):
        b = item.bbox
        for cx in range(math.floor(b.x0 / gap), math.floor(b.x1 / gap) + 1):
            for cy in range(math.floor(b.y0 / gap), math.floor(b.y1 / gap) + 1):
                members = cells[(cx, cy)]
                if members:
                    uf.union(members[0], idx)
                members.append(idx)

    for (cx, cy), members in cells.items():
        for neighbor in ((cx + 1, cy - 1), (cx + 1, cy), (cx + 1, cy + 1), (cx, cy + 1)):
            others = cells.get(neighbor)
            if not others or uf.find(members[0]) == uf.find(others[0]):
                continue
            if any(items[i].bbox.gap_to(items[j].bbox) <= gap for i in members for j in others):
                uf.union(members[0], others[0])

    groups: dict[int, list[_DrawingItem]] = defaultdict(list)
    for idx, item in enumerate(items):
        groups[uf.find(idx)].append(item)
    return list(groups.values())


def _cluster_bbox(cluster: list[_DrawingItem]) -> Rect:
    bbox = cluster[0].bbox
    for item in cluster[1:]:
        bbox = bbox.union(item.bbox)
    return bbox


def _filter_non_stripe_filled(filled: list[Rect], c_bbox: Rect) -> list[Rect]:
    """Exclude full-width table row bands and uniform tiled header cell strips."""
    if not filled or c_bbox.width <= 0:
        return []

    # Group filled rects that share nearly identical top and bottom y coordinates
    # (as in cell-by-cell shaded table header rows).
    row_groups: dict[tuple[int, int], list[int]] = defaultdict(list)
    for idx, r in enumerate(filled):
        row_groups[(round(r.y0 / 3.0), round(r.y1 / 3.0))].append(idx)

    stripe_indices: set[int] = set()
    for idx, r in enumerate(filled):
        if r.width >= ROW_STRIPE_WIDTH_RATIO * c_bbox.width and r.height <= ROW_STRIPE_MAX_HEIGHT:
            stripe_indices.add(idx)

    for indices in row_groups.values():
        if len(indices) < 2:
            continue
        rects = [filled[i] for i in indices]
        max_h = max(r.height for r in rects)
        if max_h > ROW_STRIPE_MAX_HEIGHT:
            continue
        span_x0 = min(r.x0 for r in rects)
        span_x1 = max(r.x1 for r in rects)
        span_w = span_x1 - span_x0
        if span_w < ROW_STRIPE_WIDTH_RATIO * c_bbox.width:
            continue
        total_w = sum(r.width for r in rects)
        # Touching header cells cover >= 85% of their span; separated chart bars do not.
        if total_w / span_w >= 0.85:
            stripe_indices.update(indices)

    return [r for idx, r in enumerate(filled) if idx not in stripe_indices]


def _has_adjacent_table_caption(c_bbox: Rect, text_blocks: list[TextBlock]) -> bool:
    for blk in text_blocks:
        if not blk.is_table_caption:
            continue
        if blk.bbox.horizontal_overlap(c_bbox) <= 0.0:
            continue
        above_gap = c_bbox.y0 - blk.bbox.y1
        below_gap = blk.bbox.y0 - c_bbox.y1
        if -6.0 <= above_gap <= TABLE_CAPTION_GAP or -6.0 <= below_gap <= TABLE_CAPTION_GAP:
            return True
    return False


Edge = tuple[float, float, float]
"""Position of a line across, and where it starts and ends along."""


def _edges(cluster: list[_DrawingItem], *, horizontal: bool) -> list[Edge]:
    """Every horizontal (or vertical) line, including the sides of boxes, in order."""
    edges: list[Edge] = []
    for item in cluster:
        b = item.bbox
        x0, y0, x1, y1 = (b.x0, b.y0, b.x1, b.y1) if horizontal else (b.y0, b.x0, b.y1, b.x1)
        if item.is_thin_rule and x1 - x0 >= y1 - y0:
            edges.append(((y0 + y1) / 2, x0, x1))
        elif item.is_stroked_box:
            edges.extend(((y0, x0, x1), (y1, x0, x1)))
    edges.sort()
    return edges


def _covers(edges: list[Edge], y: float, x0: float, x1: float) -> bool:
    """True when lines at height `y` run along (nearly) all of `x0..x1`.

    Borders drawn cell by cell count as one line.
    """
    start = bisect_left(edges, (y - CELL_EDGE_TOLERANCE,))
    end = bisect_left(edges, (y + CELL_EDGE_TOLERANCE, float("inf")))
    covered, reach = 0.0, x0
    for _, e0, e1 in sorted(edges[start:end], key=lambda e: e[1]):
        covered += max(0.0, min(e1, x1) - max(e0, reach))
        reach = max(reach, min(e1, x1))
    return covered >= ROW_STRIPE_WIDTH_RATIO * (x1 - x0)


def _tiles(cluster: list[_DrawingItem], c_bbox: Rect, filled: list[_DrawingItem]) -> bool:
    """True when the filled boxes fit together as the cells of a grid.

    Every side of every box meets a line, the opposite side of another box, or the
    border of the whole. Bars, even stacked ones, have empty space beside them.
    """
    if len(filled) < 4:
        return False
    for horizontal in (True, False):
        def spans_of(items: list[_DrawingItem]) -> list[tuple[float, float, float, float]]:
            boxes = [d.bbox for d in items]
            if horizontal:  # noqa: B023 - called right away
                return [(b.y0, b.y1, b.x0, b.x1) for b in boxes]
            return [(b.x0, b.x1, b.y0, b.y1) for b in boxes]

        spans = spans_of(filled)
        neighbors = spans_of([d for d in cluster if d.is_filled_shape])
        low, high = (c_bbox.y0, c_bbox.y1) if horizontal else (c_bbox.x0, c_bbox.x1)
        lines = _edges(cluster, horizontal=horizontal)
        ends = sorted(lines + [(end, x0, x1) for _, end, x0, x1 in neighbors])
        starts = sorted(lines + [(start, x0, x1) for start, _, x0, x1 in neighbors])
        for start, end, x0, x1 in spans:
            if start - low > CELL_EDGE_TOLERANCE and not _covers(ends, start, x0, x1):
                return False
            if high - end > CELL_EDGE_TOLERANCE and not _covers(starts, end, x0, x1):
                return False
    return True


def _is_shaded_table(
    cluster: list[_DrawingItem],
    c_bbox: Rect,
    filled: list[_DrawingItem],
    text_blocks: list[TextBlock],
) -> bool:
    """True when the filled shapes are shaded cells of a table, not bars or boxes.

    Shaded cells hold text, and one of these is true:

    - They fit together as the cells of a grid.
    - Each reaches exactly from one rule to another. The rules only have to be as wide
      as the cell: next to merged cells they do not cross the whole table.
    - They touch each other in one or two flat colors (a highlighted column).
    - A table caption is right next to them.

    Bars end anywhere between grid lines, and boxes of a diagram stand apart.
    """
    lines = [line.bbox for blk in text_blocks if not blk.is_table_caption for line in blk.lines]
    lines.sort(key=lambda b: b.cy)
    heights = [b.cy for b in lines]

    def lines_inside(box: Rect) -> int:
        near = lines[bisect_left(heights, box.y0) : bisect_right(heights, box.y1)]
        return sum(box.x0 <= b.cx <= box.x1 for b in near)

    # One rectangle each: a path with many holds the bars or areas of a chart.
    if any(d.n_curves or d.n_diag_lines or d.item_count > 4 for d in filled):
        return False
    counts = [lines_inside(d.bbox) for d in filled]
    with_text = sum(count > 0 for count in counts)
    if with_text * 2 < len(filled):
        return False

    # Word processors paint the background of the text again inside its cell.
    holders = [
        d
        for d in filled
        if not any(o is not d and o.fill == d.fill and o.bbox != d.bbox and o.bbox.contains(d.bbox) for o in filled)
    ] if len(filled) <= MAX_SHADED_CELLS else filled
    if _tiles(cluster, c_bbox, holders):
        return True

    edges = _edges(cluster, horizontal=True)
    levels = sorted({round(y) for y, _, _ in edges if _covers(edges, y, c_bbox.x0, c_bbox.x1)})
    distinct = sum(b - a > 2 * CELL_EDGE_TOLERANCE for a, b in zip(levels, levels[1:])) + 1
    if (
        distinct >= 3
        and all(_covers(edges, y, d.bbox.x0, d.bbox.x1) for d in filled for y in (d.bbox.y0, d.bbox.y1))
    ):
        return True

    # Rows are as tall as their lines of text; a labelled bar is much taller.
    if any(d.bbox.height > ROW_STRIPE_MAX_HEIGHT * max(count, 1) for d, count in zip(filled, counts)):
        return False
    block = _cluster_bbox(filled)
    flat = len({d.fill for d in filled}) <= 2
    if flat and sum(d.bbox.area for d in filled) >= 0.95 * block.area:
        return True
    return flat and with_text == len(filled) and _has_adjacent_table_caption(c_bbox, text_blocks)


def _is_figure_cluster(
    cluster: list[_DrawingItem],
    c_bbox: Rect,
    pbounds: Rect,
    min_size: float,
    text_blocks: list[TextBlock],
    fields: list[Rect] | None = None,
) -> bool:
    """Return True when a drawing cluster represents a chart/diagram rather than table/rules/borders."""
    if c_bbox.width < min_size or c_bbox.height < min_size:
        return False

    if (
        pbounds.width > 0
        and pbounds.height > 0
        and c_bbox.width >= FULL_CLUSTER_BORDER_RATIO * pbounds.width
        and c_bbox.height >= FULL_CLUSTER_BORDER_RATIO * pbounds.height
    ):
        return False

    n_curves = sum(d.n_curves for d in cluster)
    n_diag_lines = sum(d.n_diag_lines for d in cluster)
    n_hv_lines = sum(d.n_hv_lines for d in cluster)
    filled_rects = [d.bbox for d in cluster if d.is_filled_shape]
    stroked_boxes = [d.bbox for d in cluster if d.is_stroked_box]
    non_stripe_filled = _filter_non_stripe_filled(filled_rects, c_bbox)

    # Strong guard: axis-aligned rules/boxes adjacent to a "Table N" / "Tabela N" caption.
    if n_curves == 0 and n_diag_lines == 0 and len(non_stripe_filled) == 0:
        if _has_adjacent_table_caption(c_bbox, text_blocks):
            return False

    # Curves or diagonal segments strongly indicate a plot, chart, or diagram.
    if n_curves >= 1:
        return True
    if n_diag_lines >= 2:
        return True
    if n_diag_lines == 1 and (len(non_stripe_filled) >= 1 or len(stroked_boxes) >= 1 or n_hv_lines >= 2):
        return True

    # Boxes with fields to fill in are a paper form: as a picture it keeps its sense.
    is_form = sum(c_bbox.expand(2.0).contains(f) for f in fields or []) >= 3
    if non_stripe_filled and not is_form:
        boxes = set(non_stripe_filled)
        shaded = [d for d in cluster if d.is_filled_shape and d.bbox in boxes]
        if _is_shaded_table(cluster, c_bbox, shaded, text_blocks):
            return False

    # Multiple non-stripe filled shapes (e.g. bar chart, stacked bars, colored diagram).
    if len(non_stripe_filled) >= 2:
        return True

    # Single non-stripe filled shape: accept only when accompanied by axes/boxes/complex path
    # (rejects standalone text highlight or shaded callout rectangle).
    if len(non_stripe_filled) == 1:
        single_item = next(d for d in cluster if d.is_filled_shape and d.bbox == non_stripe_filled[0])
        if n_hv_lines >= 2 or len(stroked_boxes) >= 1 or single_item.item_count >= 3:
            return True
        return False

    # No curves, no diagonals, no non-stripe filled shapes:
    # Thin lines / row stripes alone are never figures (booktabs, grid rules, separators, underlines).
    if len(stroked_boxes) == 0:
        return False

    # A single stroked box framing the cluster (callout box, boxed table, page border).
    if len(stroked_boxes) == 1:
        b = stroked_boxes[0]
        if b.width >= 0.85 * c_bbox.width and b.height >= 0.85 * c_bbox.height:
            return False
        # One inner stroked box with axes/connectors.
        return n_hv_lines >= 2

    # Multiple stroked boxes: reject stacked full-width table rows or tightly tiled grid cells.
    if all(b.width >= ROW_STRIPE_WIDTH_RATIO * c_bbox.width for b in stroked_boxes):
        return False

    inner_boxes = [
        b
        for b in stroked_boxes
        if not (b.width >= 0.90 * c_bbox.width and b.height >= 0.90 * c_bbox.height)
    ]
    if not inner_boxes:
        return False

    tiled_ratio = sum(b.area for b in inner_boxes) / max(c_bbox.area, 1.0)
    if tiled_ratio >= 0.80:
        return False

    # Separated boxes (flowchart / block diagram / hollow bar chart).
    return True


def _is_label_candidate(line: TextLine, parent: TextBlock) -> bool:
    if parent.is_caption or parent.is_table_caption or parent.is_prose_paragraph:
        return False
    text = line.text.strip()
    # The ticks of an axis often come as one long line without spaces.
    if not text or (len(text) > 48 and not is_number_text(text)):
        return False
    if is_caption_text(text) or is_table_caption_text(text):
        return False
    words = text.split()
    if len(words) >= 6 and text.endswith("."):
        return False
    return True


def _usual_font_size(text_blocks: list[TextBlock]) -> float:
    """The size of the letter in the middle, when all of the page are put in order of size."""
    sizes = sorted((line.font_size, len(line.text)) for blk in text_blocks for line in blk.lines)
    half = sum(count for _, count in sizes) / 2
    for size, count in sizes:
        half -= count
        if half <= 0:
            return size
    return 0.0


def _is_cut(label: TextLine, figure: Rect, title_size: float) -> bool:
    """Whether the edge of `figure` runs through `label`. Titles are not labels."""
    inside = label.bbox.intersect(figure)
    return (
        label.font_size < title_size
        and min(inside.width, inside.height) > CUT_TOLERANCE
        and not figure.contains(label.bbox)
    )


def _expand_with_labels(
    fig_bbox: Rect,
    text_blocks: list[TextBlock],
    pbounds: Rect,
) -> Rect:
    """Expand a vector figure bbox to include internal text and adjacent axis/tick/legend labels."""
    title_size = TITLE_SIZE_RATIO * _usual_font_size(text_blocks)
    line_pairs: list[tuple[TextLine, TextBlock]] = [
        (line, blk)
        for blk in text_blocks
        for line in blk.lines
        if _is_label_candidate(line, blk)
    ]
    if not line_pairs:
        return fig_bbox

    expanded = fig_bbox
    included: set[int] = set()

    # Pass 0: text centered inside the drawing region.
    for idx, (line, _blk) in enumerate(line_pairs):
        lb = line.bbox
        if expanded.expand(2.0).contains(Rect(lb.cx, lb.cy, lb.cx, lb.cy)):
            expanded = expanded.union(lb)
            included.add(idx)

    # Passes 1 & 2: pick up tick labels right next to axes, then axis titles next to ticks.
    for _ in range(2):
        changed = False
        base = expanded
        for idx, (line, blk) in enumerate(line_pairs):
            if idx in included:
                continue
            lb = line.bbox
            is_vertical = lb.height > lb.width * 1.4

            # Left of y-axis (y tick labels or rotated y-axis title)
            left_ok = (
                lb.vertical_overlap(base.expand(4.0)) > 0.0
                and -4.0 <= (base.x0 - lb.x1) <= 22.0
                and (lb.width <= 90.0 or is_vertical)
            )
            # Below x-axis (x tick labels or x-axis title)
            below_ok = (
                lb.x0 >= base.x0 - 20.0
                and lb.x1 <= base.x1 + 20.0
                and lb.horizontal_overlap(base.expand(12.0)) > 0.0
                and -4.0 <= (lb.y0 - base.y1) <= 16.0
                and (lb.height <= 22.0 or (is_vertical and lb.height <= SIDEWAYS_LABEL_MAX))
            )
            # Right of plot (legend items or secondary y-axis ticks)
            right_ok = (
                lb.vertical_overlap(base.expand(4.0)) > 0.0
                and -4.0 <= (lb.x0 - base.x1) <= 18.0
                and (lb.width <= 90.0 or is_vertical)
            )
            # Above plot (bar value labels or single-line short chart title)
            above_ok = (
                (len(blk.lines) == 1 or blk.is_axis)
                and len(line.text.strip()) <= 42
                and lb.x0 >= base.x0 - 10.0
                and lb.x1 <= base.x1 + 10.0
                and lb.horizontal_overlap(base) > 0.0
                and -4.0 <= (base.y0 - lb.y1) <= 14.0
                and lb.height <= 22.0
            )

            if left_ok or below_ok or right_ok or above_ok or _is_cut(line, base, title_size):
                expanded = expanded.union(lb)
                included.add(idx)
                changed = True

        if not changed:
            break

    # The labels taken last may have moved an edge into others.
    for idx, (line, _blk) in enumerate(line_pairs):
        if idx not in included and _is_cut(line, expanded, title_size):
            expanded = expanded.union(line.bbox)

    return expanded.clamp(pbounds)


def _merge_nearby_figure_bboxes(bboxes: list[Rect], gap: float = CLUSTER_GAP) -> list[Rect]:
    n = len(bboxes)
    if n <= 1:
        return bboxes
    uf = _UnionFind(n)
    for i in range(n):
        for j in range(i + 1, n):
            if bboxes[i].gap_to(bboxes[j]) <= gap:
                uf.union(i, j)
    groups: dict[int, list[Rect]] = defaultdict(list)
    for idx, r in enumerate(bboxes):
        groups[uf.find(idx)].append(r)
    merged: list[Rect] = []
    for rects in groups.values():
        u = rects[0]
        for r in rects[1:]:
            u = u.union(r)
        merged.append(u)
    return merged


def _is_legend(cluster: list[_DrawingItem], c_bbox: Rect) -> bool:
    """One frame around short samples of lines. The rules of a table go across it."""
    frames = [d for d in cluster if d.is_stroked_box and d.bbox.width >= c_bbox.width * 0.9]
    samples = [d for d in cluster if d not in frames]
    return (
        len(frames) == 1
        and len(samples) >= 2
        and all(d.bbox.width <= c_bbox.width * 0.4 and d.bbox.height <= 12.0 for d in samples)
    )


def _is_beside(legend: Rect, chart: Rect) -> bool:
    """Whether `legend` stands at the left or right of `chart`, near and level with it."""
    level = legend.y0 >= chart.y0 - 2.0 and legend.y1 <= chart.y1 + 2.0
    return level and legend.width < chart.width and chart.gap_to(legend) <= LEGEND_GAP


def extract_vector_candidates(
    page: pymupdf.Page,
    page_number: int,
    *,
    min_size: float,
    text_blocks: list[TextBlock],
    raster_candidates: list[CandidateFigure],
    warnings: list[str],
) -> tuple[list[CandidateFigure], list[CandidateFigure]]:
    """Detect vector figures on a page and reconcile overlaps with raster candidates.

    Returns `(vector_candidates, remaining_raster_candidates)`.
    """
    pbounds = page_bounds(page)
    try:
        raw_drawings = _visible_drawings(page)
    except Exception as exc:
        warnings.append(f"page {page_number}: failed to read vector drawings: {exc}")
        return [], raster_candidates

    items: list[_DrawingItem] = []
    for raw in (part for drawing in raw_drawings for part in _separate_rectangles(drawing)):
        analyzed = _analyze_drawing(raw, page, pbounds)
        if analyzed is not None:
            items.append(analyzed)

    if not items:
        return [], raster_candidates

    try:
        fields = [normalize_rect(w.rect, page) for w in page.widgets()]
    except Exception:  # a damaged form is still a page
        fields = []
    raw_clusters = _cluster_drawings(items, gap=CLUSTER_GAP)

    valid_bboxes: list[Rect] = []
    small_clusters: list[Rect] = []
    legends: list[Rect] = []

    for cluster in raw_clusters:
        c_bbox = _cluster_bbox(cluster)
        if _is_figure_cluster(cluster, c_bbox, pbounds, min_size, text_blocks, fields):
            valid_bboxes.append(c_bbox)
        elif c_bbox.width < min_size or c_bbox.height < min_size:
            # Small nearby legend markers / tick marks that may belong to an adjacent chart.
            if any(d.is_filled_shape or d.n_curves > 0 or d.n_diag_lines > 0 for d in cluster):
                small_clusters.append(c_bbox)
        elif _is_legend(cluster, c_bbox):
            legends.append(c_bbox)

    if not valid_bboxes:
        return [], raster_candidates

    # Absorb small nearby graphic sub-clusters (e.g. legend swatches) into their chart.
    for idx, v_bbox in enumerate(valid_bboxes):
        updated = v_bbox
        for small in small_clusters:
            if updated.gap_to(small) <= SECONDARY_ABSORB_GAP:
                updated = updated.union(small)
        for legend in legends:
            if _is_beside(legend, updated):
                updated = updated.union(legend)
        valid_bboxes[idx] = updated

    valid_bboxes = _merge_nearby_figure_bboxes(valid_bboxes, gap=CLUSTER_GAP)

    # Expand each vector region with its internal/axis text labels.
    expanded_bboxes = [_expand_with_labels(b, text_blocks, pbounds) for b in valid_bboxes]
    expanded_bboxes = _merge_nearby_figure_bboxes(expanded_bboxes, gap=4.0)

    # Reconcile overlaps with raster figures so the same figure is not emitted twice.
    kept_rasters = list(raster_candidates)
    vector_candidates: list[CandidateFigure] = []

    for v_bbox in expanded_bboxes:
        covered_by_raster = False
        rasters_to_absorb: list[int] = []
        for r_idx, r_cand in enumerate(kept_rasters):
            inter = v_bbox.intersect(r_cand.bbox).area
            if inter <= 0.0:
                continue
            if inter / max(v_bbox.area, 1.0) >= 0.80:
                covered_by_raster = True
                break
            if inter / max(r_cand.bbox.area, 1.0) >= 0.80 and v_bbox.area > 1.25 * r_cand.bbox.area:
                rasters_to_absorb.append(r_idx)

        if covered_by_raster:
            continue

        if rasters_to_absorb:
            for r_idx in reversed(rasters_to_absorb):
                v_bbox = v_bbox.union(kept_rasters[r_idx].bbox).clamp(pbounds)
                kept_rasters.pop(r_idx)

        vector_candidates.append(
            CandidateFigure(
                page=page_number,
                bbox=v_bbox,
                kind="vector",
                render_from_page=True,
            )
        )

    return vector_candidates, kept_rasters


def write_vector_figure(
    page: pymupdf.Page,
    candidate: CandidateFigure,
    out_dir: Path,
    fig_id: str,
    *,
    dpi: int,
) -> str:
    """Render a vector figure region at `dpi` to PNG and return its relative filename."""
    pbounds = page_bounds(page)
    clip = candidate.bbox.expand(RENDER_PAD).clamp(pbounds)

    # Avoid clipping into the caption text when rendering.
    if candidate.caption_bbox is not None and clip.overlaps(candidate.caption_bbox):
        cap = candidate.caption_bbox
        if cap.y0 >= candidate.bbox.y1 - 2.0:
            clip = Rect(clip.x0, clip.y0, clip.x1, min(clip.y1, cap.y0))
        elif candidate.bbox.y0 >= cap.y1 - 2.0:
            clip = Rect(clip.x0, max(clip.y0, cap.y1), clip.x1, clip.y1)
        if clip.is_empty:
            clip = candidate.bbox

    filename = f"{fig_id}.png"
    pix = page.get_pixmap(clip=clip.to_pymupdf(), dpi=dpi)
    pix.save(str(out_dir / filename))
    return filename
