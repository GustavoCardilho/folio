"""Caption detection (EN and PT), figure-caption pairing, and sub-figure merging."""

from __future__ import annotations

from collections import defaultdict
from collections.abc import Sequence
from dataclasses import dataclass
import re

import pymupdf

from .report import CandidateFigure, Rect, normalize_rect, page_bounds

# Caption keywords in English and Portuguese:
# Figure, Fig., Fig, Figura, Gráfico, Grafico, Imagem, Chart (+ optional plural)
_CAPTION_START_RE = re.compile(
    r"^\s*(?:figures?|figs?\.?|figuras?|gr[aá]ficos?|imagens?|imagem|charts?)"
    r"[\s\u00a0]+(?:[A-Z]?\d+(?:[.\-]\d+)*[a-z]?)"
    r"(?P<delim>\s*[:.\-\u2013\u2014])?"
    r"(?P<rest>.*)$",
    re.IGNORECASE,
)

# Prose verbs that indicate an inline body reference ("Figure 1 shows that...")
# rather than a figure caption when no punctuation delimiter follows the number.
_PROSE_REF_VERBS_RE = re.compile(
    r"^\s+(?:shows?|illustrates?|presents?|depicts?|compares?|displays?|demonstrates?|"
    r"summarizes?|lists?|gives?|contains?|plots?|is|was|are|were|can|may|will|and|to|in|"
    r"mostra[m]?|apresenta[m]?|ilustra[m]?|exibe[m]?|demonstra[m]?|indica[m]?|"
    r"representa[m]?|compara[m]?|cont[eé]m|é|foi|são|foram|pode[m]?|e)\b",
    re.IGNORECASE,
)

_TABLE_CAPTION_RE = re.compile(
    r"^\s*(?:tables?|tab\.?|tabelas?|quadros?)"
    r"[\s\u00a0]+(?:[A-Z]?\d+(?:[.\-]\d+)*[a-z]?)"
    r"(?:\s*[:.\-\u2013\u2014]|\s|$)",
    re.IGNORECASE,
)

_SUBLABEL_RE = re.compile(r"^\s*(?:\([a-zA-Z0-9]{1,2}\)|[a-zA-Z]\))\s*$")

MAX_CAPTION_GAP = 64.0
CAPTION_OVERLAP_TOL = 8.0


def is_caption_text(text: str) -> bool:
    """Return True if `text` starts with a figure caption prefix (EN/PT + number)."""
    cleaned = " ".join(text.split())
    if not cleaned:
        return False
    m = _CAPTION_START_RE.match(cleaned)
    if not m:
        return False
    delim = m.group("delim")
    rest = m.group("rest") or ""
    if delim:
        return True
    if not rest.strip():
        return True
    # Without a punctuation delimiter, reject obvious inline prose sentences
    # like "Figure 1 shows the results..."
    if _PROSE_REF_VERBS_RE.match(rest):
        return False
    return True


def is_table_caption_text(text: str) -> bool:
    """Return True if `text` starts with a table caption prefix (EN/PT + number)."""
    cleaned = " ".join(text.split())
    return bool(cleaned and _TABLE_CAPTION_RE.match(cleaned))


def is_sublabel_text(text: str) -> bool:
    """Return True if `text` is a short sub-figure label like '(a)' or 'b)'."""
    return bool(_SUBLABEL_RE.match(text.strip()))


# How much smaller than a caption the labels of a chart are, in points.
SMALL_PRINT = 1.5


def is_number_text(text: str) -> bool:
    """True for bare numbers, such as the ticks of an axis ("1,6", "-0.2", "2016 2017", "50%")."""
    return any(c.isdigit() for c in text) and all(c.isdigit() or c.isspace() or c in ".,%+-\u2212\u2013" for c in text)


@dataclass(frozen=True)
class TextLine:
    """One normalized text line on a page."""

    text: str
    bbox: Rect
    font_size: float


@dataclass(frozen=True)
class TextBlock:
    """A logical paragraph or caption text block on a page."""

    lines: tuple[TextLine, ...]
    bbox: Rect
    text: str

    @property
    def avg_font_size(self) -> float:
        if not self.lines:
            return 0.0
        return sum(line.font_size for line in self.lines) / len(self.lines)

    @property
    def is_caption(self) -> bool:
        return is_caption_text(self.text)

    @property
    def is_table_caption(self) -> bool:
        return is_table_caption_text(self.text)

    @property
    def is_axis(self) -> bool:
        """The numbers of an axis, maybe with its title and other labels."""
        return _is_axis(self.lines)

    @property
    def is_prose_paragraph(self) -> bool:
        """Heuristic: multi-line body prose block (not a chart label or caption)."""
        if self.is_caption or self.is_table_caption or self.is_axis:
            return False
        if len(self.lines) >= 2 and any(len(line.text) >= 48 for line in self.lines):
            return True
        if len(self.text) >= 75 and len(self.text.split()) >= 10:
            return True
        return False


def _is_axis(lines: Sequence[TextLine]) -> bool:
    numbers = sum(is_number_text(line.text) for line in lines)
    return len(lines) >= 2 and numbers * 2 >= len(lines)


def _join_lines(lines: list[TextLine]) -> str:
    parts: list[str] = []
    for line in lines:
        s = " ".join(line.text.split())
        if not s:
            continue
        if parts and parts[-1].endswith("-") and not parts[-1].endswith(" -") and s[0].islower():
            parts[-1] = parts[-1][:-1] + s
        else:
            parts.append(s)
    return " ".join(parts)


def _make_block(lines: list[TextLine]) -> TextBlock:
    bbox = lines[0].bbox
    for line in lines[1:]:
        bbox = bbox.union(line.bbox)
    return TextBlock(lines=tuple(lines), bbox=bbox, text=_join_lines(lines))


def _is_small_number(line: TextLine, title: TextLine) -> bool:
    return is_number_text(line.text) and title.font_size - line.font_size > SMALL_PRINT


def _split_axes_from_captions(blocks: list[TextBlock]) -> list[TextBlock]:
    """Take the title of an axis out of the caption above a chart.

    Statistical reports print the unit ("% p.a.") in small letters between the title
    of the chart and the top number of the axis, which stands right below its start.
    """
    result: list[TextBlock] = []
    for blk in blocks:
        title, last = blk.lines[0], blk.lines[-1]
        is_unit = (
            blk.is_caption
            and title.font_size - last.font_size > SMALL_PRINT
            and any(
                _is_small_number(line, title)
                and -2.0 <= line.bbox.y0 - last.bbox.y1 <= last.font_size
                and abs(line.bbox.x0 - last.bbox.x0) <= 2 * last.font_size
                for other in blocks
                for line in other.lines
            )
        )
        if is_unit:
            result.append(_make_block(list(blk.lines[:-1])))
            result.append(_make_block([last]))
        else:
            result.append(blk)
    return result


def extract_text_blocks(page: pymupdf.Page) -> list[TextBlock]:
    """Extract normalized logical text blocks from a PDF page."""
    pbounds = page_bounds(page)
    raw_dict = page.get_text("dict")
    blocks: list[TextBlock] = []

    for raw_block in raw_dict.get("blocks", []):
        if raw_block.get("type") != 0:
            continue

        extracted_lines: list[TextLine] = []
        for raw_line in raw_block.get("lines", []):
            spans = raw_line.get("spans", [])
            text = "".join(span.get("text", "") for span in spans).strip()
            if not text:
                continue
            sizes = [float(span.get("size", 10.0)) for span in spans if span.get("text", "").strip()]
            font_size = max(sizes) if sizes else 10.0
            bbox = normalize_rect(raw_line["bbox"], page).clamp(pbounds)
            if bbox.is_empty:
                continue
            extracted_lines.append(TextLine(text=text, bbox=bbox, font_size=font_size))

        if not extracted_lines:
            continue

        # Split raw PyMuPDF blocks at caption boundaries, large vertical gaps,
        # or horizontally disjoint items (e.g. side-by-side labels / columns).
        current: list[TextLine] = [extracted_lines[0]]
        for line in extracted_lines[1:]:
            prev = current[-1]
            v_gap = line.bbox.y0 - prev.bbox.y1
            max_h = max(prev.bbox.height, line.bbox.height, prev.font_size, 8.0)
            starts_new_caption = is_caption_text(line.text) or is_table_caption_text(line.text)
            horizontally_disjoint = (
                prev.bbox.horizontal_overlap(line.bbox) <= 0.0
                and prev.bbox.dx_gap(line.bbox) > 12.0
            )
            # Same-baseline horizontally separated labels (e.g. x-axis ticks)
            same_row_separated = (
                prev.bbox.vertical_overlap(line.bbox) > 0.4 * min(prev.bbox.height, line.bbox.height)
                and prev.bbox.dx_gap(line.bbox) > 8.0
            )
            large_gap = v_gap > max(8.0, 0.9 * max_h) or v_gap < -0.5 * max_h

            starts_axis = is_caption_text(current[0].text) and _is_small_number(line, current[0])

            if starts_new_caption or horizontally_disjoint or same_row_separated or large_gap or starts_axis:
                blocks.append(_make_block(current))
                current = [line]
            else:
                current.append(line)

        blocks.append(_make_block(current))

    blocks = _split_axes_from_captions(blocks)

    # Merge closely following continuation lines into a caption block when
    # PyMuPDF split a multi-line caption into consecutive blocks.
    blocks.sort(key=lambda b: (round(b.bbox.y0, 2), round(b.bbox.x0, 2)))
    merged: list[TextBlock] = []
    used: set[int] = set()

    for i, blk in enumerate(blocks):
        if i in used:
            continue
        if not blk.is_caption:
            merged.append(blk)
            used.add(i)
            continue

        lines = list(blk.lines)
        cur_bbox = blk.bbox
        cur_size = blk.avg_font_size
        used.add(i)

        for j in range(i + 1, len(blocks)):
            if j in used:
                continue
            nxt = blocks[j]
            if nxt.is_caption or nxt.is_table_caption:
                continue
            v_gap = nxt.bbox.y0 - cur_bbox.y1
            if v_gap < -2.0 or _is_small_number(nxt.lines[0], lines[0]):
                continue
            max_line_h = max(lines[-1].bbox.height, cur_size, 8.0)
            if v_gap > max(6.0, 0.65 * max_line_h):
                continue
            min_w = min(cur_bbox.width, nxt.bbox.width)
            if min_w <= 0 or cur_bbox.horizontal_overlap(nxt.bbox) < 0.4 * min_w:
                continue
            if abs(nxt.avg_font_size - cur_size) > SMALL_PRINT:
                continue
            # Do not merge a clearly full-width body paragraph into a narrow caption.
            if nxt.bbox.width > cur_bbox.width * 1.45 and nxt.bbox.width > 180.0:
                continue
            lines.extend(nxt.lines)
            cur_bbox = cur_bbox.union(nxt.bbox)
            used.add(j)

        merged.append(_make_block(lines))

    return merged


def _has_intervening_figure(
    fig_idx: int,
    fig_bbox: Rect,
    cap_bbox: Rect,
    all_candidates: list[CandidateFigure],
) -> bool:
    """Return True if another figure sits vertically between `fig_bbox` and `cap_bbox`."""
    if cap_bbox.y0 >= fig_bbox.y1 - CAPTION_OVERLAP_TOL:
        band_top, band_bot = fig_bbox.y1, cap_bbox.y0
    else:
        band_top, band_bot = cap_bbox.y1, fig_bbox.y0

    if band_bot <= band_top:
        return False

    x_union = Rect(
        min(fig_bbox.x0, cap_bbox.x0),
        band_top,
        max(fig_bbox.x1, cap_bbox.x1),
        band_bot,
    )
    for idx, other in enumerate(all_candidates):
        if idx == fig_idx:
            continue
        ob = other.bbox
        if ob.horizontal_overlap(x_union) <= 0.0:
            continue
        if ob.cy > band_top and ob.cy < band_bot:
            return True
    return False


def _has_intervening_prose(
    fig_bbox: Rect,
    cap_bbox: Rect,
    text_blocks: list[TextBlock],
    cap_block: TextBlock,
) -> bool:
    """Return True if body prose sits directly between a figure and a candidate caption."""
    if cap_bbox.y0 >= fig_bbox.y1 - CAPTION_OVERLAP_TOL:
        band_top, band_bot = fig_bbox.y1, cap_bbox.y0
    else:
        band_top, band_bot = cap_bbox.y1, fig_bbox.y0

    if band_bot <= band_top + 4.0:
        return False

    for blk in text_blocks:
        if blk is cap_block or blk.is_caption or is_sublabel_text(blk.text):
            continue
        if not blk.is_prose_paragraph:
            continue
        if blk.bbox.horizontal_overlap(fig_bbox) <= 0.0:
            continue
        if blk.bbox.y0 >= band_top - 2.0 and blk.bbox.y1 <= band_bot + 2.0:
            return True
    return False


def _horizontal_match(fig_bbox: Rect, cap_bbox: Rect, *, allow_side_by_side_gap: float = 0.0) -> bool:
    """Return True when figure and caption are horizontally compatible (column-safe)."""
    if fig_bbox.horizontal_overlap(cap_bbox) > 0.0:
        return True
    if allow_side_by_side_gap > 0.0 and fig_bbox.dx_gap(cap_bbox) <= allow_side_by_side_gap:
        return True
    return False


def _best_caption_for_figure(
    fig_idx: int,
    fig: CandidateFigure,
    caption_blocks: list[TextBlock],
    all_candidates: list[CandidateFigure],
    text_blocks: list[TextBlock],
    *,
    allow_gap: float = 0.0,
    only_above: bool = False,
) -> int | None:
    """Find the closest matching caption index for a figure (below first, then above)."""
    below_matches: list[tuple[float, int]] = []
    above_matches: list[tuple[float, int]] = []

    for cap_idx, cap in enumerate(caption_blocks):
        if not _horizontal_match(fig.bbox, cap.bbox, allow_side_by_side_gap=allow_gap):
            continue
        if _has_intervening_figure(fig_idx, fig.bbox, cap.bbox, all_candidates):
            continue
        if _has_intervening_prose(fig.bbox, cap.bbox, text_blocks, cap):
            continue

        # Below figure
        if cap.bbox.y0 >= fig.bbox.y1 - CAPTION_OVERLAP_TOL:
            gap = max(0.0, cap.bbox.y0 - fig.bbox.y1)
            if gap <= MAX_CAPTION_GAP:
                below_matches.append((gap, cap_idx))
        # Above figure
        elif fig.bbox.y0 >= cap.bbox.y1 - CAPTION_OVERLAP_TOL:
            gap = max(0.0, fig.bbox.y0 - cap.bbox.y1)
            if gap <= MAX_CAPTION_GAP:
                above_matches.append((gap, cap_idx))

    if below_matches and not only_above:
        below_matches.sort(key=lambda item: item[0])
        return below_matches[0][1]
    if above_matches:
        above_matches.sort(key=lambda item: item[0])
        return above_matches[0][1]
    return None


def _are_side_by_side(a: Rect, b: Rect) -> bool:
    min_h = min(a.height, b.height)
    if min_h <= 0.0:
        return False
    return a.vertical_overlap(b) >= 0.45 * min_h and a.dx_gap(b) <= 80.0


def _merge_subparts(
    parts: list[CandidateFigure],
    cap: TextBlock | None,
    text_blocks: list[TextBlock],
    pbounds: Rect,
) -> CandidateFigure:
    """Merge one or more candidate figures sharing a caption into a single candidate."""
    if len(parts) == 1:
        single = parts[0]
        if cap is not None:
            single.caption = cap.text
            single.caption_bbox = cap.bbox
        return single

    merged_bbox = parts[0].bbox
    for part in parts[1:]:
        merged_bbox = merged_bbox.union(part.bbox)

    # Include short sub-figure labels like "(a)", "(b)" sitting inside or between
    # the merged sub-parts and their shared caption (never the caption itself).
    if cap is not None:
        band = merged_bbox.union(cap.bbox)
        for blk in text_blocks:
            if blk is cap or blk.is_caption or not is_sublabel_text(blk.text):
                continue
            if band.contains(blk.bbox, tol=6.0) and not cap.bbox.overlaps(blk.bbox, tol=1.0):
                merged_bbox = merged_bbox.union(blk.bbox)

    merged_bbox = merged_bbox.clamp(pbounds)
    kind = "vector" if any(p.kind == "vector" for p in parts) else "raster"
    return CandidateFigure(
        page=parts[0].page,
        bbox=merged_bbox,
        kind=kind,
        xref=None,
        smask=0,
        render_from_page=True,
        caption=cap.text if cap is not None else None,
        caption_bbox=cap.bbox if cap is not None else None,
    )


def attach_captions_and_merge(
    candidates: list[CandidateFigure],
    text_blocks: list[TextBlock],
    pbounds: Rect,
) -> list[CandidateFigure]:
    """Attach adjacent EN/PT captions to figures and merge sub-parts sharing one caption."""
    if not candidates:
        return []

    caption_blocks = [blk for blk in text_blocks if blk.is_caption]
    if not caption_blocks:
        return candidates

    # Pass 1: pair each figure with a horizontally overlapping caption.
    fig_to_cap: dict[int, int] = {}
    for idx, fig in enumerate(candidates):
        cap_idx = _best_caption_for_figure(idx, fig, caption_blocks, candidates, text_blocks)
        if cap_idx is not None:
            fig_to_cap[idx] = cap_idx

    # A caption between two figures that each could take it: where captions stand
    # above, the upper figure has its own on top.
    for idx, cap_idx in list(fig_to_cap.items()):
        cap = caption_blocks[cap_idx].bbox
        if candidates[idx].bbox.cy < cap.cy and any(
            other == cap_idx and candidates[i].bbox.cy > cap.cy for i, other in fig_to_cap.items()
        ):
            own = _best_caption_for_figure(
                idx, candidates[idx], caption_blocks, candidates, text_blocks, only_above=True
            )
            if own is not None and own not in fig_to_cap.values():
                fig_to_cap[idx] = own

    # Pass 2: handle narrow centered captions sitting in the horizontal gap
    # between side-by-side sub-figures (e.g. (a) and (b) sharing a short caption).
    for idx, fig in enumerate(candidates):
        if idx in fig_to_cap:
            continue
        # Check if a side-by-side sibling already matched a caption below/above the pair.
        for sibling_idx, sibling in enumerate(candidates):
            if sibling_idx == idx or sibling_idx not in fig_to_cap:
                continue
            if not _are_side_by_side(fig.bbox, sibling.bbox):
                continue
            sib_cap_idx = fig_to_cap[sibling_idx]
            cap = caption_blocks[sib_cap_idx]
            pair_bbox = fig.bbox.union(sibling.bbox)
            if not pair_bbox.horizontal_overlap(cap.bbox):
                continue
            if cap.bbox.y0 >= fig.bbox.y1 - CAPTION_OVERLAP_TOL:
                if max(0.0, cap.bbox.y0 - fig.bbox.y1) <= MAX_CAPTION_GAP:
                    fig_to_cap[idx] = sib_cap_idx
                    break
            elif fig.bbox.y0 >= cap.bbox.y1 - CAPTION_OVERLAP_TOL:
                if max(0.0, fig.bbox.y0 - cap.bbox.y1) <= MAX_CAPTION_GAP:
                    fig_to_cap[idx] = sib_cap_idx
                    break

    # Also handle the case where a short centered caption sits strictly in the gap
    # between TWO uncaptioned side-by-side figures (neither overlapped it directly).
    used_caps = set(fig_to_cap.values())
    for cap_idx, cap in enumerate(caption_blocks):
        if cap_idx in used_caps:
            continue
        matching_pair: list[int] = []
        for idx, fig in enumerate(candidates):
            if idx in fig_to_cap:
                continue
            if fig.bbox.dx_gap(cap.bbox) > 45.0:
                continue
            below_ok = (
                cap.bbox.y0 >= fig.bbox.y1 - CAPTION_OVERLAP_TOL
                and max(0.0, cap.bbox.y0 - fig.bbox.y1) <= MAX_CAPTION_GAP
            )
            above_ok = (
                fig.bbox.y0 >= cap.bbox.y1 - CAPTION_OVERLAP_TOL
                and max(0.0, fig.bbox.y0 - cap.bbox.y1) <= MAX_CAPTION_GAP
            )
            if below_ok or above_ok:
                matching_pair.append(idx)
        if len(matching_pair) >= 2:
            # Verify they are mutually side-by-side and their union brackets the caption.
            union_r = candidates[matching_pair[0]].bbox
            for m_idx in matching_pair[1:]:
                union_r = union_r.union(candidates[m_idx].bbox)
            if union_r.horizontal_overlap(cap.bbox) > 0.0 and all(
                _are_side_by_side(candidates[matching_pair[0]].bbox, candidates[m_idx].bbox)
                for m_idx in matching_pair[1:]
            ):
                for m_idx in matching_pair:
                    fig_to_cap[m_idx] = cap_idx

    # Group figures by shared caption and merge sub-parts.
    cap_groups: dict[int, list[int]] = defaultdict(list)
    uncaptioned: list[CandidateFigure] = []

    for idx, fig in enumerate(candidates):
        if idx in fig_to_cap:
            cap_groups[fig_to_cap[idx]].append(idx)
        else:
            uncaptioned.append(fig)

    result: list[CandidateFigure] = list(uncaptioned)
    for cap_idx, fig_indices in cap_groups.items():
        parts = [candidates[i] for i in fig_indices]
        result.append(_merge_subparts(parts, caption_blocks[cap_idx], text_blocks, pbounds))

    return result
