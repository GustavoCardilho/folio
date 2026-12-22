#!/usr/bin/env python3
"""Deterministic generator for Folio end-to-end fixture PDFs.

Run from the repository root with:
    uv run --project python python fixtures/generate.py

All generated PDFs use only standard PDF Base-14 fonts (Times, Helvetica,
Courier), synthetic original academic prose in English and Portuguese,
in-memory PNG images, and vector drawings. Output is byte-for-byte
deterministic across runs.
"""

from __future__ import annotations

import hashlib
import math
import re
import struct
import zlib
from dataclasses import dataclass
from pathlib import Path
from typing import Sequence

import pymupdf

FIXTURES_DIR = Path(__file__).resolve().parent

LETTER_W, LETTER_H = 612.0, 792.0
A4_W, A4_H = 595.0, 842.0

BLACK = (0.0, 0.0, 0.0)
DARK_GRAY = (0.25, 0.25, 0.25)
MID_GRAY = (0.55, 0.55, 0.55)
LIGHT_GRAY = (0.82, 0.82, 0.82)


# ---------------------------------------------------------------------------
# Deterministic PDF serialization
# ---------------------------------------------------------------------------


def _normalize_image_names(doc: pymupdf.Document) -> None:
    """Replace PyMuPDF's randomized `/fzImg-...` XObject names with deterministic `/ImN`."""
    pattern = re.compile(rb"/fzImg-[A-Za-z0-9_-]+")
    for page in doc:
        page.clean_contents()
        contents = page.read_contents()
        found = list(dict.fromkeys(pattern.findall(contents)))
        if not found:
            continue
        mapping = {old: f"/Im{idx}".encode("ascii") for idx, old in enumerate(found, 1)}

        def repl(m: re.Match[bytes]) -> bytes:
            return mapping[m.group(0)]

        new_contents = pattern.sub(repl, contents)
        for cxref in page.get_contents():
            doc.update_stream(cxref, new_contents)
            break

        # Update the page's /Resources/XObject dictionary keys to match.
        page_obj = doc.xref_object(page.xref, compressed=False).encode("latin-1")
        new_page_obj = pattern.sub(repl, page_obj).decode("latin-1")
        doc.update_object(page.xref, new_page_obj)


_PDF_STRING = rb"(?:<[0-9A-Fa-f]{32}>|\((?:\\.|[^\\()])*\))"
TRAILER_ID = re.compile(rb"/ID\[" + _PDF_STRING + rb"\s*" + _PDF_STRING + rb"\]", re.DOTALL)


def serialize_deterministic(
    doc: pymupdf.Document, metadata: dict[str, str] | None
) -> bytes:
    """Serialize a PyMuPDF document with fixed metadata and deterministic trailer ID."""
    _normalize_image_names(doc)
    if metadata is None:
        doc.set_metadata({})
    else:
        doc.set_metadata(metadata)
    doc.del_xml_metadata()
    raw = doc.tobytes(garbage=4, deflate=True, clean=True)

    # PyMuPDF stamps a random /ID in the trailer, as two hex strings <...> or,
    # when that is shorter, literal strings (...) with escapes. The trailer comes
    # after xref, so replacing them keeps every byte offset valid while making
    # the output 100% byte-for-byte deterministic.
    match = TRAILER_ID.search(raw, raw.rindex(b"trailer"))
    if match is not None:
        body = raw[: match.start()] + raw[match.end() :]
        digest = hashlib.md5(body).hexdigest().upper().encode("ascii")
        raw = (
            raw[: match.start()]
            + b"/ID[<"
            + digest
            + b"><"
            + digest
            + b">]"
            + raw[match.end() :]
        )
    return raw


def write_pdf(
    doc: pymupdf.Document, filename: str, metadata: dict[str, str] | None
) -> tuple[Path, int, str]:
    """Write a deterministic PDF to FIXTURES_DIR and return (path, bytes, sha256)."""
    data = serialize_deterministic(doc, metadata)
    out_path = FIXTURES_DIR / filename
    out_path.write_bytes(data)
    return out_path, len(data), hashlib.sha256(data).hexdigest()


# ---------------------------------------------------------------------------
# Pure-Python deterministic PNG helpers (no Pillow dependency)
# ---------------------------------------------------------------------------


def encode_rgb_png(width: int, height: int, rows: Sequence[bytes]) -> bytes:
    """Encode raw 8-bit RGB scanlines into a deterministic PNG byte string."""
    assert len(rows) == height
    raw = bytearray()
    for row in rows:
        assert len(row) == width * 3
        raw.append(0)  # Filter type 0 (None)
        raw.extend(row)

    def chunk(tag: bytes, payload: bytes) -> bytes:
        crc = zlib.crc32(tag + payload) & 0xFFFFFFFF
        return struct.pack(">I", len(payload)) + tag + payload + struct.pack(">I", crc)

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    idat = zlib.compress(bytes(raw), level=9)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", ihdr)
        + chunk(b"IDAT", idat)
        + chunk(b"IEND", b"")
    )


def _lerp_rgb(
    c0: tuple[int, int, int], c1: tuple[int, int, int], t: float
) -> tuple[int, int, int]:
    t = max(0.0, min(1.0, t))
    return (
        int(round(c0[0] + (c1[0] - c0[0]) * t)),
        int(round(c0[1] + (c1[1] - c0[1]) * t)),
        int(round(c0[2] + (c1[2] - c0[2]) * t)),
    )


def _viridis_like(t: float) -> tuple[int, int, int]:
    """Smooth perceptually distinct color ramp (navy -> teal -> green -> amber)."""
    stops = [
        (0.00, (32, 42, 92)),
        (0.35, (36, 118, 142)),
        (0.70, (74, 178, 112)),
        (1.00, (240, 212, 68)),
    ]
    t = max(0.0, min(1.0, t))
    for i in range(len(stops) - 1):
        t0, c0 = stops[i]
        t1, c1 = stops[i + 1]
        if t <= t1:
            return _lerp_rgb(c0, c1, (t - t0) / (t1 - t0))
    return stops[-1][1]


def make_heatmap_png(width: int = 360, height: int = 200) -> bytes:
    """Synthetic 2D recall heatmap with crisp grid cells and right-side colorbar."""
    cols, n_rows = 8, 5
    grid_x0, grid_y0 = 16, 14
    grid_w, grid_h = 280, 172
    bar_x0, bar_w = 314, 24

    cell_w = grid_w / cols
    cell_h = grid_h / n_rows
    # Recall increases monotonically with probes (col) and bit-width (row).
    values = [
        [
            min(1.0, 0.24 + 0.08 * c + 0.11 * (n_rows - 1 - r) - 0.015 * ((c + r) % 2))
            for c in range(cols)
        ]
        for r in range(n_rows)
    ]

    scanlines: list[bytes] = []
    for y in range(height):
        row = bytearray(width * 3)
        for x in range(width):
            rgb = (248, 249, 251)
            if grid_x0 <= x < grid_x0 + grid_w and grid_y0 <= y < grid_y0 + grid_h:
                gx = x - grid_x0
                gy = y - grid_y0
                col = min(cols - 1, int(gx / cell_w))
                r_idx = min(n_rows - 1, int(gy / cell_h))
                on_border = (
                    gx == 0
                    or gy == 0
                    or gx == grid_w - 1
                    or gy == grid_h - 1
                    or abs(gx - round(gx / cell_w) * cell_w) < 0.9
                    or abs(gy - round(gy / cell_h) * cell_h) < 0.9
                )
                rgb = (255, 255, 255) if on_border else _viridis_like(values[r_idx][col])
            elif bar_x0 <= x < bar_x0 + bar_w and grid_y0 <= y < grid_y0 + grid_h:
                if (
                    x == bar_x0
                    or x == bar_x0 + bar_w - 1
                    or y == grid_y0
                    or y == grid_y0 + grid_h - 1
                ):
                    rgb = (60, 65, 75)
                else:
                    t = 1.0 - (y - grid_y0) / max(1, grid_h - 1)
                    rgb = _viridis_like(t)
            idx = x * 3
            row[idx : idx + 3] = bytes(rgb)
        scanlines.append(bytes(row))
    return encode_rgb_png(width, height, scanlines)


def make_basin_map_png(width: int = 320, height: int = 185) -> bytes:
    """Synthetic river basin elevation map with meandering channel and 5 stations."""
    stations = [
        (58, 128),
        (112, 102),
        (168, 96),
        (224, 72),
        (274, 54),
    ]

    def river_y(x: float) -> float:
        return 146.0 - 0.34 * x + 16.0 * math.sin(x / 38.0)

    scanlines: list[bytes] = []
    for y in range(height):
        row = bytearray(width * 3)
        for x in range(width):
            if x < 2 or x >= width - 2 or y < 2 or y >= height - 2:
                rgb = (70, 80, 92)
            else:
                ry = river_y(float(x))
                dist_river = abs(y - ry)
                # Elevation rises away from the river valley with smooth contour bands.
                elev = min(1.0, (dist_river / 95.0) + 0.12 * math.cos(x / 52.0))
                band = int(elev * 6) / 6.0
                if dist_river <= 4.2:
                    rgb = (38, 112, 196)
                elif dist_river <= 6.2:
                    rgb = (104, 166, 224)
                else:
                    rgb = _lerp_rgb((222, 238, 212), (176, 158, 122), band)

                # Tributary stream joining near x = 168.
                if 92 <= x <= 168:
                    ty = 34.0 + (x - 92) * (96.0 - 34.0) / (168.0 - 92.0)
                    if abs(y - ty) <= 2.3:
                        rgb = (56, 130, 206)

                # Telemetry station markers (red circle with white ring).
                for sx, sy in stations:
                    d2 = (x - sx) ** 2 + (y - sy) ** 2
                    if d2 <= 20:
                        rgb = (206, 48, 42)
                    elif d2 <= 38:
                        rgb = (255, 255, 255)
                    elif d2 <= 48:
                        rgb = (40, 40, 40)

            idx = x * 3
            row[idx : idx + 3] = bytes(rgb)
        scanlines.append(bytes(row))
    return encode_rgb_png(width, height, scanlines)


# ---------------------------------------------------------------------------
# Typography & layout primitives (Base-14 Latin-1 safe)
# ---------------------------------------------------------------------------


_FONT_CACHE: dict[str, pymupdf.Font] = {}


def _text_width(text: str, font: str, size: float) -> float:
    """Measure exact Base-14 text width (including Latin-1 accented glyphs)."""
    f = _FONT_CACHE.get(font)
    if f is None:
        f = pymupdf.Font(font)
        _FONT_CACHE[font] = f
    return f.text_length(text, fontsize=size)


@dataclass(frozen=True)
class Run:
    """One styled inline text fragment."""

    text: str
    font: str = "tiro"
    size: float = 10.0
    dy: float = 0.0  # Baseline offset: negative = superscript, positive = subscript
    color: tuple[float, float, float] = BLACK

    def __post_init__(self) -> None:
        # Enforce strict Latin-1 so Base-14 insert_text never emits replacement dots.
        try:
            self.text.encode("latin-1")
        except UnicodeEncodeError as exc:
            raise ValueError(
                f"Non-Latin-1 character in Base-14 run {self.text!r}"
            ) from exc

    @property
    def width(self) -> float:
        return _text_width(self.text, self.font, self.size)


def sup(text: str, font: str = "tiro", size: float = 7.0) -> Run:
    return Run(text=text, font=font, size=size, dy=-3.4)


def sub(text: str, font: str = "tiro", size: float = 7.0) -> Run:
    return Run(text=text, font=font, size=size, dy=2.3)


def _tokenize_runs(runs: Sequence[Run]) -> list[list[Run]]:
    """Split a sequence of inline runs into whitespace-separated word atoms.

    Each word atom is a list of Run fragments that must stay together (e.g.
    `H` + sub(`2`) + `O` or `word` + sup(`1`) + `.`).
    """
    words: list[list[Run]] = []
    current: list[Run] = []
    for run in runs:
        parts = run.text.split(" ")
        for idx, part in enumerate(parts):
            if idx > 0:
                if current:
                    words.append(current)
                    current = []
            if part:
                current.append(
                    Run(
                        text=part,
                        font=run.font,
                        size=run.size,
                        dy=run.dy,
                        color=run.color,
                    )
                )
    if current:
        words.append(current)
    return words


def _word_width(word: Sequence[Run]) -> float:
    return sum(r.width for r in word)


def _space_width(font: str, size: float) -> float:
    return _text_width(" ", font, size)


def wrap_runs(
    runs: Sequence[Run],
    max_width: float,
    space_font: str = "tiro",
    space_size: float = 10.0,
) -> list[list[list[Run]]]:
    """Greedy word-wrapper returning lines of word atoms."""
    words = _tokenize_runs(runs)
    sw = _space_width(space_font, space_size)
    lines: list[list[list[Run]]] = []
    line: list[list[Run]] = []
    line_w = 0.0

    for word in words:
        w = _word_width(word)
        if not line:
            line.append(word)
            line_w = w
        elif line_w + sw + w <= max_width + 0.01:
            line.append(word)
            line_w += sw + w
        else:
            lines.append(line)
            line = [word]
            line_w = w
    if line:
        lines.append(line)
    return lines


def draw_word_line(
    page: pymupdf.Page,
    words: Sequence[Sequence[Run]],
    x0: float,
    y: float,
    width: float,
    align: str = "left",
    space_font: str = "tiro",
    space_size: float = 10.0,
) -> None:
    """Render one line of word atoms with exact alignment and merged adjacent runs."""
    if not words:
        return
    base_sw = _space_width(space_font, space_size)
    words_w = sum(_word_width(w) for w in words)
    gaps = len(words) - 1

    if align == "center":
        total_w = words_w + base_sw * gaps
        x = x0 + (width - total_w) / 2.0
        gap_w = base_sw
    elif align == "right":
        total_w = words_w + base_sw * gaps
        x = x0 + (width - total_w)
        gap_w = base_sw
    elif align == "justify" and gaps > 0:
        extra = width - words_w
        # Only stretch spaces if the gap remains visually natural.
        gap_w = extra / gaps if extra <= base_sw * gaps * 3.5 else base_sw
        x = x0
    else:
        x = x0
        gap_w = base_sw

    # Merge contiguous runs that share style when using standard spacing, so the
    # text engine gets clean word/phrase runs instead of fragmented glyphs.
    if abs(gap_w - base_sw) < 0.05:
        flat: list[Run] = []
        for idx, word in enumerate(words):
            if idx > 0 and flat:
                prev = flat[-1]
                # Attach space to previous run if it sits on the normal baseline.
                if prev.dy == 0.0:
                    flat[-1] = Run(
                        text=prev.text + " ",
                        font=prev.font,
                        size=prev.size,
                        dy=prev.dy,
                        color=prev.color,
                    )
                else:
                    flat.append(
                        Run(text=" ", font=space_font, size=space_size, dy=0.0, color=prev.color)
                    )
            for run in word:
                if (
                    flat
                    and flat[-1].font == run.font
                    and flat[-1].size == run.size
                    and flat[-1].dy == run.dy
                    and flat[-1].color == run.color
                ):
                    flat[-1] = Run(
                        text=flat[-1].text + run.text,
                        font=run.font,
                        size=run.size,
                        dy=run.dy,
                        color=run.color,
                    )
                else:
                    flat.append(run)
        cursor = x
        for run in flat:
            page.insert_text(
                (cursor, y + run.dy),
                run.text,
                fontname=run.font,
                fontsize=run.size,
                color=run.color,
            )
            cursor += run.width
    else:
        cursor = x
        for idx, word in enumerate(words):
            if idx > 0:
                cursor += gap_w
            for run in word:
                page.insert_text(
                    (cursor, y + run.dy),
                    run.text,
                    fontname=run.font,
                    fontsize=run.size,
                    color=run.color,
                )
                cursor += run.width


def draw_paragraph(
    page: pymupdf.Page,
    runs: Sequence[Run],
    x0: float,
    y: float,
    width: float,
    leading: float,
    align: str = "justify",
    space_font: str = "tiro",
    space_size: float = 10.0,
    after: float = 7.0,
) -> float:
    """Wrap and render a styled paragraph; returns the next baseline y."""
    lines = wrap_runs(runs, width, space_font=space_font, space_size=space_size)
    for idx, line in enumerate(lines):
        line_align = "left" if (align == "justify" and idx == len(lines) - 1) else align
        draw_word_line(
            page,
            line,
            x0=x0,
            y=y,
            width=width,
            align=line_align,
            space_font=space_font,
            space_size=space_size,
        )
        y += leading
    return y + after


def draw_explicit_lines(
    page: pymupdf.Page,
    lines_runs: Sequence[Sequence[Run]],
    x0: float,
    y: float,
    width: float,
    leading: float,
    align: str = "justify",
    space_font: str = "tiro",
    space_size: float = 10.0,
    after: float = 7.0,
) -> float:
    """Render pre-broken lines (used for deterministic end-of-line hyphenation)."""
    for idx, runs in enumerate(lines_runs):
        words = _tokenize_runs(runs)
        line_align = "left" if (align == "justify" and idx == len(lines_runs) - 1) else align
        draw_word_line(
            page,
            words,
            x0=x0,
            y=y,
            width=width,
            align=line_align,
            space_font=space_font,
            space_size=space_size,
        )
        y += leading
    return y + after


def draw_running_chrome(
    page: pymupdf.Page,
    page_num: int,
    left_header: str = "",
    right_header: str = "",
    margin_x: float = 54.0,
    font_header: str = "tiit",
    font_num: str = "tiro",
    page_num_align: str = "center",
    show_header: bool = True,
) -> None:
    """Draw consistent running header (pages >= 2) and page number footer."""
    pw, ph = page.rect.width, page.rect.height
    if show_header and page_num >= 2:
        hy = 38.0
        if left_header:
            page.insert_text(
                (margin_x, hy),
                left_header,
                fontname=font_header,
                fontsize=8.5,
                color=DARK_GRAY,
            )
        if right_header:
            rw = _text_width(right_header, font_header, 8.5)
            page.insert_text(
                (pw - margin_x - rw, hy),
                right_header,
                fontname=font_header,
                fontsize=8.5,
                color=DARK_GRAY,
            )
    num_text = str(page_num)
    nw = _text_width(num_text, font_num, 9.0)
    ny = ph - 34.0
    if page_num_align == "right":
        nx = pw - margin_x - nw
    else:
        nx = (pw - nw) / 2.0
    page.insert_text((nx, ny), num_text, fontname=font_num, fontsize=9.0, color=DARK_GRAY)


def draw_bullet_list(
    page: pymupdf.Page,
    items: Sequence[Sequence[Run]],
    x0: float,
    y: float,
    width: float,
    leading: float = 13.0,
    bullet_font: str = "tiro",
    bullet_size: float = 10.0,
    indent: float = 12.0,
    after: float = 6.0,
) -> float:
    """Render a hanging-indent bulleted list using ASCII hyphen bullets."""
    for item_runs in items:
        page.insert_text(
            (x0, y), "-", fontname=bullet_font, fontsize=bullet_size, color=BLACK
        )
        lines = wrap_runs(
            item_runs, width - indent, space_font=bullet_font, space_size=bullet_size
        )
        for line in lines:
            draw_word_line(
                page,
                line,
                x0=x0 + indent,
                y=y,
                width=width - indent,
                align="left",
                space_font=bullet_font,
                space_size=bullet_size,
            )
            y += leading
        y += 2.5
    return y + after


def draw_references(
    page: pymupdf.Page,
    entries: Sequence[tuple[str, Sequence[Run]]],
    x0: float,
    y: float,
    width: float,
    leading: float = 12.0,
    font: str = "tiro",
    size: float = 9.0,
    indent: float = 20.0,
) -> float:
    """Render numbered `[n]` bibliography entries with hanging indent."""
    for marker, entry_runs in entries:
        page.insert_text((x0, y), marker, fontname=font, fontsize=size, color=BLACK)
        lines = wrap_runs(entry_runs, width - indent, space_font=font, space_size=size)
        for line in lines:
            draw_word_line(
                page,
                line,
                x0=x0 + indent,
                y=y,
                width=width - indent,
                align="left",
                space_font=font,
                space_size=size,
            )
            y += leading
        y += 3.0
    return y


def draw_footnote_block(
    page: pymupdf.Page,
    notes: Sequence[tuple[str, Sequence[Run]]],
    x0: float,
    width: float,
    bottom_y: float,
    leading: float = 11.0,
    font: str = "tiro",
    size: float = 8.5,
) -> float:
    """Draw page footnotes above `bottom_y` with a short top separator rule.

    Returns the y coordinate of the separator rule (so callers can verify body
    content never collides with footnotes).
    """
    wrapped: list[tuple[str, list[list[list[Run]]]]] = []
    total_lines = 0
    for marker, runs in notes:
        lines = wrap_runs(runs, width - 10.0, space_font=font, space_size=size)
        wrapped.append((marker, lines))
        total_lines += len(lines)

    block_h = total_lines * leading + max(0, len(notes) - 1) * 3.0
    rule_y = bottom_y - block_h - 10.0
    page.draw_line((x0, rule_y), (x0 + 140.0, rule_y), color=DARK_GRAY, width=0.6)

    y = rule_y + 12.0
    for marker, lines in wrapped:
        page.insert_text((x0, y - 2.6), marker, fontname=font, fontsize=6.5, color=BLACK)
        for line in lines:
            draw_word_line(
                page,
                line,
                x0=x0 + 9.0,
                y=y,
                width=width - 9.0,
                align="left",
                space_font=font,
                space_size=size,
            )
            y += leading
        y += 3.0
    return rule_y


# ---------------------------------------------------------------------------
# Fixture 1: en-two-column.pdf
# ---------------------------------------------------------------------------


def build_en_two_column() -> tuple[pymupdf.Document, dict[str, str]]:
    doc = pymupdf.open()
    margin_x = 54.0
    gutter = 24.0
    full_w = LETTER_W - 2 * margin_x
    col_w = (full_w - gutter) / 2.0
    col_x = [margin_x, margin_x + col_w + gutter]
    top_y = 66.0

    header_l = "Vance et al."
    header_r = "Adaptive Indexing for Low-Latency Document Streams"

    # --- Page 1 ---
    p1 = doc.new_page(width=LETTER_W, height=LETTER_H)
    draw_running_chrome(p1, 1, header_l, header_r, margin_x=margin_x, show_header=False)

    y = 74.0
    y = draw_paragraph(
        p1,
        [Run("Adaptive Indexing for Low-Latency Document Streams", font="tibo", size=17.0)],
        x0=margin_x,
        y=y,
        width=full_w,
        leading=21.0,
        align="center",
        space_font="tibo",
        space_size=17.0,
        after=4.0,
    )
    y = draw_paragraph(
        p1,
        [Run("Elena Vance, Marcus Chen, Priya Subramanian", font="tiro", size=10.5)],
        x0=margin_x,
        y=y,
        width=full_w,
        leading=13.5,
        align="center",
        space_size=10.5,
        after=2.0,
    )
    y = draw_paragraph(
        p1,
        [
            Run(
                "Department of Computer Science, Northbridge University, Seattle, WA, USA",
                font="tiit",
                size=9.0,
            )
        ],
        x0=margin_x,
        y=y,
        width=full_w,
        leading=12.0,
        align="center",
        space_font="tiit",
        space_size=9.0,
        after=2.0,
    )
    y = draw_paragraph(
        p1,
        [Run("Published: March 2025 | DOI: 10.1234/folio.2025.0042", font="tiro", size=8.5, color=DARK_GRAY)],
        x0=margin_x,
        y=y,
        width=full_w,
        leading=11.0,
        align="center",
        space_size=8.5,
        after=10.0,
    )

    # Full-width Abstract & Keywords
    abs_x = margin_x + 24.0
    abs_w = full_w - 48.0
    y = draw_paragraph(
        p1,
        [Run("Abstract", font="tibo", size=11.0)],
        x0=abs_x,
        y=y,
        width=abs_w,
        leading=13.0,
        align="center",
        space_font="tibo",
        space_size=11.0,
        after=2.0,
    )
    y = draw_paragraph(
        p1,
        [
            Run(
                "Continuous document ingestion pipelines must serve keyword and phrase queries "
                "within milliseconds of publication while keeping memory overhead predictable. "
                "Traditional inverted indexes batch updates into immutable segments, forcing "
                "operators to trade query throughput against index freshness. We present ",
                font="tiro",
                size=9.5,
            ),
            Run("StreamTier", font="tiit", size=9.5),
            Run(
                ", an adaptive indexing architecture that combines a lock-free mutable front "
                "buffer with size-tiered background compaction. Across three synthetic news and "
                "scholarly workloads, StreamTier cuts 99th-percentile visibility latency by 62% "
                "while sustaining over 14,000 queries per second on commodity hardware.",
                font="tiro",
                size=9.5,
            ),
        ],
        x0=abs_x,
        y=y,
        width=abs_w,
        leading=12.5,
        align="justify",
        space_size=9.5,
        after=4.0,
    )
    y = draw_paragraph(
        p1,
        [
            Run("Keywords: ", font="tibo", size=9.0),
            Run("document indexing, streaming retrieval, inverted index, latency", font="tiit", size=9.0),
        ],
        x0=abs_x,
        y=y,
        width=abs_w,
        leading=12.0,
        align="left",
        space_size=9.0,
        after=8.0,
    )
    p1.draw_line((margin_x, y - 4.0), (LETTER_W - margin_x, y - 4.0), color=MID_GRAY, width=0.6)
    col_start_p1 = y + 14.0

    # Page 1 - Left column
    yl = col_start_p1
    yl = draw_paragraph(
        p1,
        [Run("1. Introduction", font="tibo", size=13.0)],
        x0=col_x[0],
        y=yl,
        width=col_w,
        leading=16.0,
        align="left",
        space_font="tibo",
        space_size=13.0,
        after=4.0,
    )
    yl = draw_paragraph(
        p1,
        [
            Run(
                "Modern digital libraries and collaborative knowledge bases ingest thousands of "
                "revised records every minute. Users expect newly published material to become "
                "searchable in ",
                font="tiro",
                size=10.0,
            ),
            Run("near-real-time", font="tiit", size=10.0),
            Run(
                " without degrading tail latency for analytical readers. This tension is known as "
                "the ",
                font="tiro",
                size=10.0,
            ),
            Run("freshness-latency trade-off", font="tibo", size=10.0),
            Run(
                ", and it remains a central design challenge in full-text search engines.",
                font="tiro",
                size=10.0,
            ),
        ],
        x0=col_x[0],
        y=yl,
        width=col_w,
        leading=13.0,
        align="justify",
        after=6.0,
    )
    yl = draw_paragraph(
        p1,
        [
            Run(
                "Log-structured merge (LSM) engines mitigate random disk writes by buffering "
                "incoming postings in memory and flushing sorted immutable runs. However, frequent "
                "flushes proliferate small segments, inflating query fan-out and cache misses. "
                "Conversely, aggressive background merges compete with foreground readers for I/O "
                "bandwidth and CPU cycles, causing periodic latency spikes during bursty arrivals.",
                font="tiro",
                size=10.0,
            )
        ],
        x0=col_x[0],
        y=yl,
        width=col_w,
        leading=13.0,
        align="justify",
        after=6.0,
    )
    yl = draw_paragraph(
        p1,
        [
            Run(
                "In this paper we analyze how dynamic segment sizing and query-aware compaction "
                "pacing resolve this conflict ",
                font="tiro",
                size=10.0,
            ),
            Run("in situ", font="tiit", size=10.0),
            Run(
                ". Rather than relying on static flush intervals, our scheduler tracks active "
                "reader concurrency and posting-list skew to decide when to seal a mutable buffer "
                "and how aggressively to merge cold tiers.",
                font="tiro",
                size=10.0,
            ),
        ],
        x0=col_x[0],
        y=yl,
        width=col_w,
        leading=12.6,
        align="justify",
        after=9.0,
    )
    yl = draw_paragraph(
        p1,
        [Run("2. System Architecture", font="tibo", size=13.0)],
        x0=col_x[0],
        y=yl,
        width=col_w,
        leading=15.5,
        align="left",
        space_font="tibo",
        space_size=13.0,
        after=4.0,
    )
    yl = draw_paragraph(
        p1,
        [
            Run(
                "StreamTier organizes an index partition into three cooperative stages that "
                "decouple ingestion from long-term storage layout:",
                font="tiro",
                size=10.0,
            )
        ],
        x0=col_x[0],
        y=yl,
        width=col_w,
        leading=12.6,
        align="justify",
        after=4.0,
    )
    yl = draw_bullet_list(
        p1,
        [
            [
                Run("Mutable Arena: ", font="tibo", size=10.0),
                Run("an append-only memory region accepting tokenized documents with wait-free readers.", font="tiro", size=10.0),
            ],
            [
                Run("Warm Tier: ", font="tibo", size=10.0),
                Run("compressed in-memory segments holding the most recent 15 minutes of updates.", font="tiro", size=10.0),
            ],
            [
                Run("Cold Tier: ", font="tibo", size=10.0),
                Run("memory-mapped disk segments compacted asynchronously under an I/O budget.", font="tiro", size=10.0),
            ],
        ],
        x0=col_x[0],
        y=yl,
        width=col_w,
        leading=12.4,
        after=4.0,
    )
    assert yl < LETTER_H - 54.0, f"p1 left overflow: {yl}"

    # Page 1 - Right column
    yr = col_start_p1
    yr = draw_paragraph(
        p1,
        [Run("2.1 Tiered Segment Buffers", font="tibo", size=11.5)],
        x0=col_x[1],
        y=yr,
        width=col_w,
        leading=14.5,
        align="left",
        space_font="tibo",
        space_size=11.5,
        after=4.0,
    )
    yr = draw_paragraph(
        p1,
        [
            Run(
                "Incoming documents are parsed by stateless worker threads and appended to the "
                "active arena using atomic bump-pointer allocation. Each term points to a linked "
                "chunk list whose block size doubles from 16 to 256 posting entries. Readers "
                "capture an epoch snapshot before traversing a list, guaranteeing ",
                font="tiro",
                size=10.0,
            ),
            Run("snapshot isolation", font="tibo", size=10.0),
            Run(" without acquiring per-term locks.", font="tiro", size=10.0),
        ],
        x0=col_x[1],
        y=yr,
        width=col_w,
        leading=13.0,
        align="justify",
        after=6.0,
    )
    yr = draw_paragraph(
        p1,
        [
            Run(
                "Once an arena crosses its adaptive byte threshold, the coordinator seals it "
                "instantly and installs a fresh arena for subsequent writers. Sealing takes less "
                "than 80 microseconds because no postings are copied on the critical path; encoding "
                "into delta-compressed warm segments runs on dedicated background threads.",
                font="tiro",
                size=10.0,
            )
        ],
        x0=col_x[1],
        y=yr,
        width=col_w,
        leading=13.0,
        align="justify",
        after=10.0,
    )
    yr = draw_paragraph(
        p1,
        [Run("2.2 Background Compaction Policy", font="tibo", size=11.5)],
        x0=col_x[1],
        y=yr,
        width=col_w,
        leading=14.5,
        align="left",
        space_font="tibo",
        space_size=11.5,
        after=4.0,
    )
    yr = draw_paragraph(
        p1,
        [
            Run(
                "Merging segments strictly by size ignores query load. When read traffic peaks, "
                "even modest compaction throughput can evict hot dictionary blocks from the page "
                "cache. StreamTier therefore couples a token-bucket rate limiter to a sliding "
                "window of query latency percentiles.",
                font="tiro",
                size=10.0,
            )
        ],
        x0=col_x[1],
        y=yr,
        width=col_w,
        leading=13.0,
        align="justify",
        after=6.0,
    )
    yr = draw_paragraph(
        p1,
        [
            Run(
                "When 99th-percentile query latency stays below 8 ms, compaction runs at full "
                "configured bandwidth (120 MB/s). If latency exceeds the service target, the "
                "scheduler halves the merge rate every 500 ms until headroom recovers, while "
                "prioritizing ",
                font="tiro",
                size=10.0,
            ),
            Run("deletion-heavy", font="tiit", size=10.0),
            Run(
                " segments whose tombstones inflate scan cost.",
                font="tiro",
                size=10.0,
            ),
        ],
        x0=col_x[1],
        y=yr,
        width=col_w,
        leading=13.0,
        align="justify",
        after=6.0,
    )
    assert yr < LETTER_H - 58.0, f"p1 right overflow: {yr}"

    # --- Page 2 ---
    p2 = doc.new_page(width=LETTER_W, height=LETTER_H)
    draw_running_chrome(p2, 2, header_l, header_r, margin_x=margin_x, show_header=True)

    yl = top_y
    yl = draw_paragraph(
        p2,
        [Run("3. Experimental Evaluation", font="tibo", size=13.0)],
        x0=col_x[0],
        y=yl,
        width=col_w,
        leading=16.0,
        align="left",
        space_font="tibo",
        space_size=13.0,
        after=4.0,
    )
    yl = draw_paragraph(
        p2,
        [
            Run(
                "We evaluated StreamTier on a single 16-core server equipped with 64 GB of RAM "
                "and NVMe storage. Three benchmark suites were replayed at 2,500 documents per "
                "second alongside concurrent multi-term BM25 queries: ",
                font="tiro",
                size=10.0,
            ),
            Run("NewsWire", font="tiit", size=10.0),
            Run(" (short breaking articles), ", font="tiro", size=10.0),
            Run("ScholarFeed", font="tiit", size=10.0),
            Run(" (full-length academic papers), and ", font="tiro", size=10.0),
            Run("WikiDelta", font="tiit", size=10.0),
            Run(" (frequent edits with high tombstone ratios).", font="tiro", size=10.0),
        ],
        x0=col_x[0],
        y=yl,
        width=col_w,
        leading=13.0,
        align="justify",
        after=6.0,
    )
    yl = draw_paragraph(
        p2,
        [
            Run(
                "Against a baseline static-flush engine configured with a 1-second refresh "
                "interval, StreamTier reduced median visibility latency from 510 ms to 18 ms and "
                "99th-percentile visibility latency from 1,420 ms to 540 ms. Crucially, read "
                "throughput remained stable at 14,300 queries/s during ingestion spikes, whereas "
                "the baseline dropped by 28% whenever major merges coincided with peak reads.",
                font="tiro",
                size=10.0,
            )
        ],
        x0=col_x[0],
        y=yl,
        width=col_w,
        leading=13.0,
        align="justify",
        after=6.0,
    )
    yl = draw_paragraph(
        p2,
        [
            Run(
                "Memory overhead stayed within 11% of the raw posting footprint. Inspecting "
                "per-tier cache hit rates confirmed that keeping warm segments compressed in "
                "memory avoided 84% of random NVMe reads on recently updated terms. On WikiDelta, "
                "tombstone-prioritized merging reclaimed deleted postings twice as fast as pure "
                "size-tiered compaction.",
                font="tiro",
                size=10.0,
            )
        ],
        x0=col_x[0],
        y=yl,
        width=col_w,
        leading=13.0,
        align="justify",
        after=10.0,
    )
    yl = draw_paragraph(
        p2,
        [Run("4. Conclusion", font="tibo", size=13.0)],
        x0=col_x[0],
        y=yl,
        width=col_w,
        leading=16.0,
        align="left",
        space_font="tibo",
        space_size=13.0,
        after=4.0,
    )
    yl = draw_paragraph(
        p2,
        [
            Run(
                "Low-latency retrieval over streaming document collections does not require "
                "sacrificing query stability. By separating wait-free ingestion from paced "
                "background compaction, StreamTier delivers fresh search results with bounded "
                "tail latency. Future work will extend the scheduler to distributed shard "
                "replicas and hybrid dense-sparse retrieval.",
                font="tiro",
                size=10.0,
            )
        ],
        x0=col_x[0],
        y=yl,
        width=col_w,
        leading=13.0,
        align="justify",
        after=6.0,
    )
    assert yl < LETTER_H - 58.0, f"p2 left overflow: {yl}"

    # Page 2 - Right column: References
    yr = top_y
    yr = draw_paragraph(
        p2,
        [Run("References", font="tibo", size=13.0)],
        x0=col_x[1],
        y=yr,
        width=col_w,
        leading=16.0,
        align="left",
        space_font="tibo",
        space_size=13.0,
        after=5.0,
    )
    yr = draw_references(
        p2,
        [
            (
                "[1]",
                [
                    Run("J. Zobel and A. Moffat. Inverted files for text search engines. ", font="tiro", size=9.0),
                    Run("ACM Computing Surveys", font="tiit", size=9.0),
                    Run(", 38(2):1-56, 2006.", font="tiro", size=9.0),
                ],
            ),
            (
                "[2]",
                [
                    Run("M. Busch, K. Gade, B. Larson, P. Lok, S. Luckenbill, and J. Lin. Earlybird: Real-time search at Twitter. In ", font="tiro", size=9.0),
                    Run("Proc. IEEE ICDE", font="tiit", size=9.0),
                    Run(", pages 1360-1369, 2012.", font="tiro", size=9.0),
                ],
            ),
            (
                "[3]",
                [
                    Run("C. Luo and M. J. Carey. LSM-based storage techniques: A survey. ", font="tiro", size=9.0),
                    Run("The VLDB Journal", font="tiit", size=9.0),
                    Run(", 29(1):393-418, 2020.", font="tiro", size=9.0),
                ],
            ),
            (
                "[4]",
                [
                    Run("S. Robertson and H. Zaragoza. The probabilistic relevance framework: BM25 and beyond. ", font="tiro", size=9.0),
                    Run("Foundations and Trends in Information Retrieval", font="tiit", size=9.0),
                    Run(", 3(4):333-389, 2009.", font="tiro", size=9.0),
                ],
            ),
            (
                "[5]",
                [
                    Run("H. Patel and R. Nair. Latency-aware compaction scheduling for streaming search clusters. ", font="tiro", size=9.0),
                    Run("Journal of Systems Architecture", font="tiit", size=9.0),
                    Run(", 142:102944, 2024.", font="tiro", size=9.0),
                ],
            ),
        ],
        x0=col_x[1],
        y=yr,
        width=col_w,
        leading=12.0,
        size=9.0,
    )
    assert yr < LETTER_H - 58.0, f"p2 right overflow: {yr}"

    metadata = {
        "title": "Adaptive Indexing for Low-Latency Document Streams",
        "author": "Elena Vance, Marcus Chen, Priya Subramanian",
        "subject": "Streaming full-text indexing and compaction scheduling",
        "keywords": "document indexing, streaming retrieval, inverted index, latency",
        "creator": "Folio Fixture Generator",
        "producer": "PyMuPDF",
        "creationDate": "D:20250314103000Z",
        "modDate": "D:20250314103000Z",
    }
    return doc, metadata


# ---------------------------------------------------------------------------
# Fixture 2: pt-one-column.pdf (empty PDF Info metadata)
# ---------------------------------------------------------------------------


def build_pt_one_column() -> tuple[pymupdf.Document, None]:
    doc = pymupdf.open()
    margin_x = 72.0
    body_w = A4_W - 2 * margin_x
    top_y = 68.0
    header_r = "Rodrigues, Oliveira e Almeida - Preservação Digital em Acervos Acadêmicos"

    # --- Page 1 ---
    p1 = doc.new_page(width=A4_W, height=A4_H)
    draw_running_chrome(
        p1,
        1,
        right_header=header_r,
        margin_x=margin_x,
        page_num_align="right",
        show_header=False,
    )

    y = 78.0
    y = draw_paragraph(
        p1,
        [
            Run(
                "Arquiteturas de Preservação Digital para Acervos Acadêmicos Brasileiros",
                font="tibo",
                size=16.5,
            )
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=21.0,
        align="center",
        space_font="tibo",
        space_size=16.5,
        after=5.0,
    )
    y = draw_paragraph(
        p1,
        [Run("Camila Rodrigues, Rafael Oliveira, Beatriz Almeida", font="tiro", size=10.5)],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=13.5,
        align="center",
        space_size=10.5,
        after=2.0,
    )
    y = draw_paragraph(
        p1,
        [
            Run(
                "Instituto de Ciência da Informação, Universidade Federal do Planalto, 2024",
                font="tiit",
                size=9.5,
            )
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=12.5,
        align="center",
        space_font="tiit",
        space_size=9.5,
        after=12.0,
    )

    # Resumo & Palavras-chave
    abs_x = margin_x + 18.0
    abs_w = body_w - 36.0
    y = draw_paragraph(
        p1,
        [Run("Resumo", font="tibo", size=11.0)],
        x0=abs_x,
        y=y,
        width=abs_w,
        leading=14.0,
        align="left",
        space_font="tibo",
        space_size=11.0,
        after=3.0,
    )
    y = draw_paragraph(
        p1,
        [
            Run(
                "A preservação de longo prazo da produção científica em repositórios públicos "
                "exige fluxos confiáveis de validação, descrição e migração de formatos. Este "
                "artigo propõe uma arquitetura modular voltada a instituições brasileiras de ensino "
                "e pesquisa, combinando verificação periódica de integridade, metadados "
                "interoperáveis e políticas claras de curadoria. Os resultados obtidos em um "
                "projeto piloto demonstram redução de falhas silenciosas e maior acessibilidade "
                "para acervos de acesso aberto.",
                font="tiro",
                size=9.5,
            )
        ],
        x0=abs_x,
        y=y,
        width=abs_w,
        leading=13.0,
        align="justify",
        space_size=9.5,
        after=4.0,
    )
    y = draw_paragraph(
        p1,
        [
            Run("Palavras-chave: ", font="tibo", size=9.0),
            Run(
                "preservação digital; repositórios institucionais; metadados; ciência aberta.",
                font="tiit",
                size=9.0,
            ),
        ],
        x0=abs_x,
        y=y,
        width=abs_w,
        leading=12.5,
        align="left",
        space_size=9.0,
        after=14.0,
    )

    # Section 1 with guaranteed end-of-line hyphenation (both join & keep-hyphen) and footnote 1
    y = draw_paragraph(
        p1,
        [Run("1. Introdução", font="tibo", size=13.0)],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=16.5,
        align="left",
        space_font="tibo",
        space_size=13.0,
        after=5.0,
    )
    y = draw_explicit_lines(
        p1,
        [
            [
                Run(
                    "Nas últimas duas décadas, universidades públicas e centros de pesquisa brasileiros consolidaram o desen-",
                    font="tiro",
                    size=10.0,
                )
            ],
            [
                Run(
                    "volvimento de repositórios digitais voltados à disseminação aberta da produção científica nacional.",
                    font="tiro",
                    size=10.0,
                ),
                sup("1"),
                Run(" Contudo,", font="tiro", size=10.0),
            ],
            [
                Run(
                    "a disponibilidade imediata de arquivos em servidores web não assegura a preservação duradoura da informa-",
                    font="tiro",
                    size=10.0,
                )
            ],
            [
                Run(
                    "ção ao longo de décadas, pois formatos obsoletos e corrupção silenciosa em mídia comprometem coleções",
                    font="tiro",
                    size=10.0,
                )
            ],
            [
                Run(
                    "inteiras quando inexistem rotinas sistemáticas e automatizadas de auditoria.",
                    font="tiro",
                    size=10.0,
                )
            ],
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=14.0,
        align="justify",
        after=7.0,
    )
    y = draw_explicit_lines(
        p1,
        [
            [
                Run(
                    "Para enfrentar esse desafio técnico e institucional, redes nacionais adotam diretrizes sob um guarda-",
                    font="tiro",
                    size=10.0,
                )
            ],
            [
                Run(
                    "chuva normativo inspirado no modelo de referência OAIS, articulando bibliotecas universitárias, núcleos de",
                    font="tiro",
                    size=10.0,
                )
            ],
            [
                Run(
                    "tecnologia da informação, arquivos centrais e comitês editoriais. Ainda assim, pequenas e médias institui-",
                    font="tiro",
                    size=10.0,
                )
            ],
            [
                Run(
                    "ções enfrentam restrições orçamentárias que dificultam a adoção integral dessas recomendações sem",
                    font="tiro",
                    size=10.0,
                )
            ],
            [
                Run(
                    "ferramentas automatizadas, código aberto e documentação acessível em língua portuguesa.",
                    font="tiro",
                    size=10.0,
                )
            ],
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=14.0,
        align="justify",
        after=12.0,
    )

    y = draw_paragraph(
        p1,
        [Run("2. Metodologia e Fluxo de Curadoria", font="tibo", size=13.0)],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=16.5,
        align="left",
        space_font="tibo",
        space_size=13.0,
        after=5.0,
    )
    y = draw_explicit_lines(
        p1,
        [
            [
                Run(
                    "O fluxo de curadoria proposto organiza a ingestão de documentos científicos em etapas auditáveis de pré-",
                    font="tiro",
                    size=10.0,
                )
            ],
            [
                Run(
                    "processamento, validação estrutural e empacotamento para arquivamento de longo prazo. Cada objeto digital",
                    font="tiro",
                    size=10.0,
                )
            ],
            [
                Run(
                    "recebe somas de verificação SHA-256 registradas em um catálogo imutável, permitindo identificar alterações",
                    font="tiro",
                    size=10.0,
                )
            ],
            [
                Run(
                    "indevidas antes que se propaguem para as cópias de segurança distribuídas geograficamente.",
                    font="tiro",
                    size=10.0,
                )
            ],
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=14.0,
        align="justify",
        after=7.0,
    )

    fn1_rule_y = draw_footnote_block(
        p1,
        [
            (
                "1",
                [
                    Run(
                        "No Brasil, a rede coordenada pelo IBICT reúne mais de cem repositórios "
                        "institucionais de acesso aberto mantidos por universidades públicas e privadas.",
                        font="tiro",
                        size=8.5,
                    )
                ],
            )
        ],
        x0=margin_x,
        width=body_w,
        bottom_y=A4_H - 52.0,
    )
    assert y < fn1_rule_y - 10.0, f"p1 body collided with footnote: {y} vs {fn1_rule_y}"

    # --- Page 2 ---
    p2 = doc.new_page(width=A4_W, height=A4_H)
    draw_running_chrome(
        p2,
        2,
        right_header=header_r,
        margin_x=margin_x,
        page_num_align="right",
        show_header=True,
    )

    y = top_y
    y = draw_paragraph(
        p2,
        [Run("2.1 Padronização de Metadados", font="tibo", size=11.5)],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=15.0,
        align="left",
        space_font="tibo",
        space_size=11.5,
        after=4.0,
    )
    y = draw_explicit_lines(
        p2,
        [
            [
                Run(
                    "A descrição consistente dos objetos digitais arquivados depende do mapeamento rigoroso de característi-",
                    font="tiro",
                    size=10.0,
                )
            ],
            [
                Run(
                    "cas técnicas e administrativas segundo o dicionário de metadados PREMIS.",
                    font="tiro",
                    size=10.0,
                ),
                sup("2"),
                Run(" Em programas de pós-", font="tiro", size=10.0),
            ],
            [
                Run(
                    "graduação com grande volume anual de dissertações e teses, a extração automática de identificadores",
                    font="tiro",
                    size=10.0,
                )
            ],
            [
                Run(
                    "persistentes reduz drasticamente o retrabalho manual da equipe de bibliotecários e eleva a taxa de",
                    font="tiro",
                    size=10.0,
                )
            ],
            [
                Run(
                    "descoberta por indexadores internacionais de literatura científica.",
                    font="tiro",
                    size=10.0,
                )
            ],
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=14.0,
        align="justify",
        after=7.0,
    )
    y = draw_explicit_lines(
        p2,
        [
            [
                Run(
                    "Além dos metadados descritivos tradicionais, o sistema registra eventos completos de proveniência compu-",
                    font="tiro",
                    size=10.0,
                )
            ],
            [
                Run(
                    "tacional que documentam cada conversão de formato, a versão de software aplicada e o responsável técnico",
                    font="tiro",
                    size=10.0,
                )
            ],
            [
                Run(
                    "pela aprovação final do pacote de preservação digital. Dessa maneira, futuros grupos de pesquisa-",
                    font="tiro",
                    size=10.0,
                )
            ],
            [
                Run(
                    "dores conseguem auditar se eventuais variações visuais decorrem de migrações técnicas automatizadas ou",
                    font="tiro",
                    size=10.0,
                )
            ],
            [
                Run("de revisões editoriais originais produzidas pelo próprio autor.", font="tiro", size=10.0)
            ],
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=14.0,
        align="justify",
        after=12.0,
    )

    y = draw_paragraph(
        p2,
        [Run("3. Resultados e Discussão", font="tibo", size=13.0)],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=16.5,
        align="left",
        space_font="tibo",
        space_size=13.0,
        after=5.0,
    )
    y = draw_explicit_lines(
        p2,
        [
            [
                Run(
                    "O estudo piloto foi conduzido durante doze meses consecutivos sobre um acervo de 18.400 documentos em",
                    font="tiro",
                    size=10.0,
                )
            ],
            [
                Run(
                    "formato PDF/A validado em produção, totalizando 412 GB de capacidade líquida de armazena-",
                    font="tiro",
                    size=10.0,
                )
            ],
            [
                Run(
                    "mento replicado em três nós independentes.",
                    font="tiro",
                    size=10.0,
                ),
                sup("3"),
                Run(" As auditorias trimestrais detectaram quatro arquivos com", font="tiro", size=10.0),
            ],
            [
                Run(
                    "setores corrompidos em disco, todos restaurados automaticamente a partir das réplicas íntegras sem",
                    font="tiro",
                    size=10.0,
                )
            ],
            [
                Run(
                    "nenhuma interrupção perceptível no portal público de consulta.",
                    font="tiro",
                    size=10.0,
                )
            ],
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=14.0,
        align="justify",
        after=7.0,
    )
    y = draw_explicit_lines(
        p2,
        [
            [
                Run(
                    "Os relatos qualitativos colhidos junto à equipe técnica apontaram impacto expressivo no bem-",
                    font="tiro",
                    size=10.0,
                )
            ],
            [
                Run(
                    "estar operacional do setor de curadoria, uma vez que alertas objetivos substituíram conferências manuais",
                    font="tiro",
                    size=10.0,
                )
            ],
            [
                Run(
                    "exaustivas em planilhas dispersas. Como resultado, o tempo médio de catalogação técnica caiu de 14",
                    font="tiro",
                    size=10.0,
                )
            ],
            [
                Run(
                    "minutos para menos de 90 segundos por documento submetido.",
                    font="tiro",
                    size=10.0,
                )
            ],
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=14.0,
        align="justify",
        after=12.0,
    )

    y = draw_paragraph(
        p2,
        [Run("4. Considerações Finais", font="tibo", size=13.0)],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=16.5,
        align="left",
        space_font="tibo",
        space_size=13.0,
        after=5.0,
    )
    y = draw_paragraph(
        p2,
        [
            Run(
                "A combinação de pacotes padronizados, verificação criptográfica recorrente e "
                "metadados de proveniência viabiliza políticas sustentáveis de preservação digital "
                "no âmbito institucional, mesmo em equipes reduzidas. Trabalhos futuros contemplam "
                "a integração de redes federadas de replicação entre universidades regionais e a "
                "validação autônoma de conjuntos de dados de pesquisa.",
                font="tiro",
                size=10.0,
            )
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=14.0,
        align="justify",
        after=10.0,
    )

    fn2_rule_y = draw_footnote_block(
        p2,
        [
            (
                "2",
                [
                    Run(
                        "PREMIS (Preservation Metadata: Implementation Strategies) é mantido pela "
                        "Biblioteca do Congresso dos Estados Unidos em versão 3.0.",
                        font="tiro",
                        size=8.5,
                    )
                ],
            ),
            (
                "3",
                [
                    Run(
                        "Os nós de replicação foram hospedados em campi distintos ligados pela "
                        "rede acadêmica nacional RNP.",
                        font="tiro",
                        size=8.5,
                    )
                ],
            ),
        ],
        x0=margin_x,
        width=body_w,
        bottom_y=A4_H - 52.0,
    )
    assert y < fn2_rule_y - 10.0, f"p2 body collided with footnotes: {y} vs {fn2_rule_y}"

    # --- Page 3: Referências ---
    p3 = doc.new_page(width=A4_W, height=A4_H)
    draw_running_chrome(
        p3,
        3,
        right_header=header_r,
        margin_x=margin_x,
        page_num_align="right",
        show_header=True,
    )
    y = top_y
    y = draw_paragraph(
        p3,
        [Run("Referências", font="tibo", size=13.0)],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=16.5,
        align="left",
        space_font="tibo",
        space_size=13.0,
        after=6.0,
    )
    y = draw_references(
        p3,
        [
            (
                "[1]",
                [
                    Run("M. Arellano. Preservação de documentos digitais. ", font="tiro", size=9.5),
                    Run("Ciência da Informação", font="tiit", size=9.5),
                    Run(", 33(2):15-27, 2004.", font="tiro", size=9.5),
                ],
            ),
            (
                "[2]",
                [
                    Run("CCSDS. Reference Model for an Open Archival Information System (OAIS). ", font="tiro", size=9.5),
                    Run("ISO 14721:2012", font="tiit", size=9.5),
                    Run(", Magenta Book, 2012.", font="tiro", size=9.5),
                ],
            ),
            (
                "[3]",
                [
                    Run("L. Sayão. Repositórios digitais confiáveis para a preservação de periódicos eletrônicos científicos. ", font="tiro", size=9.5),
                    Run("Ponto de Acesso", font="tiit", size=9.5),
                    Run(", 4(3):68-94, 2010.", font="tiro", size=9.5),
                ],
            ),
            (
                "[4]",
                [
                    Run("H. Innarelli. Preservação digital: a influência da gestão dos documentos digitais na preservação da informação e da cultura. ", font="tiro", size=9.5),
                    Run("Revista Digital de Biblioteconomia e Ciência da Informação", font="tiit", size=9.5),
                    Run(", 8(2):72-87, 2011.", font="tiro", size=9.5),
                ],
            ),
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=13.0,
        size=9.5,
        indent=22.0,
    )
    assert y < A4_H - 60.0
    return doc, None


# ---------------------------------------------------------------------------
# Fixture 3: en-figures.pdf (raster PNG + vector bar chart + ruled table)
# ---------------------------------------------------------------------------


def _draw_vector_bar_chart(page: pymupdf.Page, rect: pymupdf.Rect) -> None:
    """Draw a clean vector bar chart with axes, gridlines, bars, and inside labels."""
    # Chart frame background and border
    page.draw_rect(rect, color=(0.75, 0.78, 0.82), fill=(0.985, 0.988, 0.992), width=0.7)

    plot_x0 = rect.x0 + 54.0
    plot_x1 = rect.x1 - 20.0
    plot_y0 = rect.y0 + 24.0
    plot_y1 = rect.y1 - 30.0
    plot_w = plot_x1 - plot_x0
    plot_h = plot_y1 - plot_y0

    # Chart title inside the figure box
    title = "Query Throughput by Index Configuration (QPS)"
    tw = _text_width(title, "hebo", 8.5)
    page.insert_text(
        (rect.x0 + (rect.width - tw) / 2.0, rect.y0 + 14.0),
        title,
        fontname="hebo",
        fontsize=8.5,
        color=BLACK,
    )

    # Horizontal gridlines & Y ticks
    max_val = 800.0
    for val in (0, 200, 400, 600, 800):
        gy = plot_y1 - (val / max_val) * plot_h
        page.draw_line((plot_x0, gy), (plot_x1, gy), color=LIGHT_GRAY, width=0.5)
        lbl = str(val)
        lw = _text_width(lbl, "helv", 7.5)
        page.insert_text((plot_x0 - lw - 5.0, gy + 2.5), lbl, fontname="helv", fontsize=7.5, color=DARK_GRAY)

    # Y-axis label (compact horizontal label inside top-left of chart)
    page.insert_text((rect.x0 + 8.0, plot_y0 + 4.0), "QPS", fontname="hebo", fontsize=7.5, color=DARK_GRAY)

    # Axes
    page.draw_line((plot_x0, plot_y0), (plot_x0, plot_y1), color=BLACK, width=1.0)
    page.draw_line((plot_x0, plot_y1), (plot_x1, plot_y1), color=BLACK, width=1.0)

    bars = [
        ("Flat", 145.0, (0.36, 0.49, 0.68)),
        ("IVF-PQ", 490.0, (0.24, 0.63, 0.56)),
        ("HNSW", 640.0, (0.85, 0.55, 0.22)),
        ("Hybrid", 745.0, (0.22, 0.44, 0.72)),
    ]
    slot_w = plot_w / len(bars)
    bar_w = slot_w * 0.52

    for idx, (label, val, fill_rgb) in enumerate(bars):
        bx0 = plot_x0 + idx * slot_w + (slot_w - bar_w) / 2.0
        bx1 = bx0 + bar_w
        by0 = plot_y1 - (val / max_val) * plot_h
        page.draw_rect(
            pymupdf.Rect(bx0, by0, bx1, plot_y1),
            color=(0.15, 0.18, 0.22),
            fill=fill_rgb,
            width=0.7,
        )
        val_txt = str(int(val))
        vw = _text_width(val_txt, "hebo", 7.5)
        page.insert_text(
            (bx0 + (bar_w - vw) / 2.0, by0 - 3.5),
            val_txt,
            fontname="hebo",
            fontsize=7.5,
            color=BLACK,
        )
        lw = _text_width(label, "helv", 8.0)
        page.insert_text(
            (bx0 + (bar_w - lw) / 2.0, plot_y1 + 13.0),
            label,
            fontname="helv",
            fontsize=8.0,
            color=BLACK,
        )


def _draw_ruled_table(
    page: pymupdf.Page,
    x0: float,
    y0: float,
    width: float,
    headers: Sequence[str],
    rows: Sequence[Sequence[str]],
) -> float:
    """Draw an academic data table with horizontal and vertical rules."""
    col_fracs = [0.28, 0.24, 0.26, 0.22]
    col_xs = [x0]
    for frac in col_fracs:
        col_xs.append(col_xs[-1] + width * frac)

    row_h = 20.0
    total_h = row_h * (1 + len(rows))
    y_bottom = y0 + total_h

    # Top and bottom heavy rules + header separator
    page.draw_line((x0, y0), (x0 + width, y0), color=BLACK, width=1.1)
    page.draw_line((x0, y0 + row_h), (x0 + width, y0 + row_h), color=BLACK, width=0.8)
    page.draw_line((x0, y_bottom), (x0 + width, y_bottom), color=BLACK, width=1.1)

    # Interior horizontal row rules
    for r_idx in range(1, len(rows)):
        ry = y0 + row_h * (r_idx + 1)
        page.draw_line((x0, ry), (x0 + width, ry), color=LIGHT_GRAY, width=0.5)

    # Vertical column borders
    for cx in col_xs:
        page.draw_line((cx, y0), (cx, y_bottom), color=MID_GRAY, width=0.5)

    # Header text
    hy = y0 + 13.5
    for c_idx, text in enumerate(headers):
        cx = col_xs[c_idx]
        cw = col_xs[c_idx + 1] - cx
        if c_idx == 0:
            tx = cx + 6.0
        else:
            tw = _text_width(text, "hebo", 8.5)
            tx = cx + cw - tw - 6.0
        page.insert_text((tx, hy), text, fontname="hebo", fontsize=8.5, color=BLACK)

    # Data rows
    for r_idx, row in enumerate(rows):
        ry = y0 + row_h * (r_idx + 1) + 13.5
        for c_idx, text in enumerate(row):
            cx = col_xs[c_idx]
            cw = col_xs[c_idx + 1] - cx
            if c_idx == 0:
                tx = cx + 6.0
            else:
                tw = _text_width(text, "helv", 8.5)
                tx = cx + cw - tw - 6.0
            page.insert_text((tx, ry), text, fontname="helv", fontsize=8.5, color=BLACK)

    return y_bottom


def build_en_figures() -> tuple[pymupdf.Document, dict[str, str]]:
    doc = pymupdf.open()
    margin_x = 72.0
    body_w = LETTER_W - 2 * margin_x
    top_y = 66.0
    header_l = "Park and Lindqvist"
    header_r = "Visualizing Retrieval Trade-offs in Hybrid Vector Indexes"

    # --- Page 1 ---
    p1 = doc.new_page(width=LETTER_W, height=LETTER_H)
    draw_running_chrome(
        p1,
        1,
        header_l,
        header_r,
        margin_x=margin_x,
        font_header="heit",
        font_num="helv",
        show_header=False,
    )

    y = 74.0
    y = draw_paragraph(
        p1,
        [Run("Visualizing Retrieval Trade-offs in Hybrid Vector Indexes", font="hebo", size=16.5)],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=21.0,
        align="center",
        space_font="hebo",
        space_size=16.5,
        after=4.0,
    )
    y = draw_paragraph(
        p1,
        [Run("David Park, Hannah Lindqvist", font="helv", size=10.5)],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=13.5,
        align="center",
        space_font="helv",
        space_size=10.5,
        after=2.0,
    )
    y = draw_paragraph(
        p1,
        [
            Run(
                "Systems and Information Retrieval Lab, Pacific Institute of Technology | 2025 | DOI: 10.1234/folio.2025.0118",
                font="heit",
                size=8.5,
                color=DARK_GRAY,
            )
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=11.5,
        align="center",
        space_font="heit",
        space_size=8.5,
        after=12.0,
    )

    # Abstract
    abs_x = margin_x + 16.0
    abs_w = body_w - 32.0
    y = draw_paragraph(
        p1,
        [Run("Abstract", font="hebo", size=11.0)],
        x0=abs_x,
        y=y,
        width=abs_w,
        leading=13.5,
        align="left",
        space_font="hebo",
        space_size=11.0,
        after=2.0,
    )
    y = draw_paragraph(
        p1,
        [
            Run(
                "Hybrid vector search engines combine dense embedding graphs with quantized "
                "inverted lists to balance recall, latency, and RAM consumption. Choosing "
                "operating parameters across these three axes is difficult without clear visual "
                "diagnostics. We present a compact evaluation suite that pairs parameter-space "
                "heatmaps, throughput profiles, and tabular resource summaries over a one-million "
                "passage corpus.",
                font="helv",
                size=9.5,
            )
        ],
        x0=abs_x,
        y=y,
        width=abs_w,
        leading=13.0,
        align="justify",
        space_font="helv",
        space_size=9.5,
        after=4.0,
    )
    y = draw_paragraph(
        p1,
        [
            Run("Keywords: ", font="hebo", size=9.0),
            Run("vector search, hybrid indexing, benchmark, visualization", font="heit", size=9.0),
        ],
        x0=abs_x,
        y=y,
        width=abs_w,
        leading=12.0,
        align="left",
        space_font="helv",
        space_size=9.0,
        after=14.0,
    )

    y = draw_paragraph(
        p1,
        [Run("1. Introduction", font="hebo", size=13.0)],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=16.5,
        align="left",
        space_font="hebo",
        space_size=13.0,
        after=4.0,
    )
    y = draw_paragraph(
        p1,
        [
            Run(
                "Approximate nearest-neighbor indexes power semantic search across scientific "
                "archives and enterprise repositories. While hierarchical navigable small-world "
                "(HNSW) graphs achieve strong recall at low latency, their memory footprint scales "
                "rapidly with embedding dimensionality. Product quantization reduces storage by an "
                "order of magnitude at the cost of coarse distance approximations that require "
                "additional candidate probes.",
                font="helv",
                size=10.0,
            )
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=14.0,
        align="justify",
        space_font="helv",
        space_size=10.0,
        after=10.0,
    )

    y = draw_paragraph(
        p1,
        [Run("2. Spatial Density Heatmap", font="hebo", size=13.0)],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=16.5,
        align="left",
        space_font="hebo",
        space_size=13.0,
        after=4.0,
    )
    y = draw_paragraph(
        p1,
        [
            Run(
                "To expose sensitivity to quantization precision, we sweep probe counts from 4 "
                "to 32 alongside quantization bit-widths from 4 to 8 bits per subvector. Figure 1 "
                "renders the resulting recall@10 surface as a raster heatmap; brighter cells "
                "correspond to higher recall approaching 0.98.",
                font="helv",
                size=10.0,
            )
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=14.0,
        align="justify",
        space_font="helv",
        space_size=10.0,
        after=10.0,
    )

    # Figure 1: Embedded raster PNG
    fig1_w, fig1_h = 340.0, 189.0
    fig1_x0 = margin_x + (body_w - fig1_w) / 2.0
    fig1_rect = pymupdf.Rect(fig1_x0, y, fig1_x0 + fig1_w, y + fig1_h)
    p1.insert_image(fig1_rect, stream=make_heatmap_png(360, 200))
    y = fig1_rect.y1 + 14.0
    y = draw_paragraph(
        p1,
        [
            Run(
                "Figure 1: Recall@10 heatmap across probe count (horizontal) and quantization bit-width (vertical).",
                font="heit",
                size=9.0,
            )
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=12.0,
        align="center",
        space_font="heit",
        space_size=9.0,
        after=6.0,
    )
    assert y < LETTER_H - 54.0, f"en-figures p1 overflow: {y}"

    # --- Page 2 ---
    p2 = doc.new_page(width=LETTER_W, height=LETTER_H)
    draw_running_chrome(
        p2,
        2,
        header_l,
        header_r,
        margin_x=margin_x,
        font_header="heit",
        font_num="helv",
        show_header=True,
    )

    y = top_y
    y = draw_paragraph(
        p2,
        [Run("3. Throughput Comparison", font="hebo", size=13.0)],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=16.5,
        align="left",
        space_font="hebo",
        space_size=13.0,
        after=4.0,
    )
    y = draw_paragraph(
        p2,
        [
            Run(
                "All four index families were tuned to achieve at least 0.94 recall@10 before "
                "measuring steady-state throughput under 16 concurrent reader threads. Figure 2 "
                "plots the sustained queries per second (QPS). The hybrid index combines an HNSW "
                "coarse quantizer with compressed residual lists, achieving 745 QPS.",
                font="helv",
                size=10.0,
            )
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=14.0,
        align="justify",
        space_font="helv",
        space_size=10.0,
        after=12.0,
    )

    # Figure 2: Vector bar chart
    fig2_w, fig2_h = 370.0, 185.0
    fig2_x0 = margin_x + (body_w - fig2_w) / 2.0
    fig2_rect = pymupdf.Rect(fig2_x0, y, fig2_x0 + fig2_w, y + fig2_h)
    _draw_vector_bar_chart(p2, fig2_rect)
    y = fig2_rect.y1 + 14.0
    y = draw_paragraph(
        p2,
        [
            Run(
                "Figure 2: Sustained query throughput in queries per second for four index configurations at 0.94 recall.",
                font="heit",
                size=9.0,
            )
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=12.0,
        align="center",
        space_font="heit",
        space_size=9.0,
        after=14.0,
    )

    y = draw_paragraph(
        p2,
        [Run("4. Quantitative Summary", font="hebo", size=13.0)],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=16.5,
        align="left",
        space_font="hebo",
        space_size=13.0,
        after=4.0,
    )
    y = draw_paragraph(
        p2,
        [
            Run(
                "Table 1 summarizes offline index build time, median single-query latency, and "
                "resident memory usage for the same four configurations on the one-million passage "
                "benchmark. Notice that Hybrid cuts memory by 58% relative to HNSW while matching "
                "its median latency.",
                font="helv",
                size=10.0,
            )
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=14.0,
        align="justify",
        space_font="helv",
        space_size=10.0,
        after=10.0,
    )

    # Table 1 (drawn with rules -- must NOT be detected as a figure)
    y = draw_paragraph(
        p2,
        [
            Run(
                "Table 1: Build time, median query latency, and resident memory across index configurations.",
                font="heit",
                size=9.0,
            )
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=12.0,
        align="center",
        space_font="heit",
        space_size=9.0,
        after=4.0,
    )
    table_bottom = _draw_ruled_table(
        p2,
        x0=margin_x + 14.0,
        y0=y - 4.0,
        width=body_w - 28.0,
        headers=["Index Type", "Build Time (s)", "Median Latency (ms)", "Memory (MB)"],
        rows=[
            ["Flat", "4.2", "38.6", "3072"],
            ["IVF-PQ", "62.5", "6.4", "480"],
            ["HNSW", "184.0", "2.9", "4120"],
            ["Hybrid", "96.8", "3.1", "1740"],
        ],
    )
    y = table_bottom + 18.0

    y = draw_paragraph(
        p2,
        [Run("5. Conclusion", font="hebo", size=13.0)],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=16.5,
        align="left",
        space_font="hebo",
        space_size=13.0,
        after=4.0,
    )
    y = draw_paragraph(
        p2,
        [
            Run(
                "Pairing recall heatmaps with throughput charts and resource tables reveals "
                "operating points that single-metric benchmarks conceal. Hybrid quantized graphs "
                "provide a balanced default for teams migrating from exhaustive search to "
                "sub-5 ms interactive retrieval.",
                font="helv",
                size=10.0,
            )
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=14.0,
        align="justify",
        space_font="helv",
        space_size=10.0,
        after=10.0,
    )
    assert y < LETTER_H - 54.0, f"en-figures p2 overflow: {y}"

    # --- Page 3: References ---
    p3 = doc.new_page(width=LETTER_W, height=LETTER_H)
    draw_running_chrome(
        p3,
        3,
        header_l,
        header_r,
        margin_x=margin_x,
        font_header="heit",
        font_num="helv",
        show_header=True,
    )
    y = top_y
    y = draw_paragraph(
        p3,
        [Run("References", font="hebo", size=13.0)],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=16.5,
        align="left",
        space_font="hebo",
        space_size=13.0,
        after=6.0,
    )
    y = draw_references(
        p3,
        [
            (
                "[1]",
                [
                    Run("Y. A. Malkov and D. A. Yashunin. Efficient and robust approximate nearest neighbor search using HNSW graphs. ", font="helv", size=9.0),
                    Run("IEEE TPAMI", font="heit", size=9.0),
                    Run(", 42(4):824-836, 2020.", font="helv", size=9.0),
                ],
            ),
            (
                "[2]",
                [
                    Run("H. Jegou, M. Douze, and C. Schmid. Product quantization for nearest neighbor search. ", font="helv", size=9.0),
                    Run("IEEE TPAMI", font="heit", size=9.0),
                    Run(", 33(1):117-128, 2011.", font="helv", size=9.0),
                ],
            ),
            (
                "[3]",
                [
                    Run("M. Aumuller, E. Bernhardsson, and A. Faithfull. ANN-Benchmarks: A benchmarking tool for approximate nearest neighbor algorithms. ", font="helv", size=9.0),
                    Run("Information Systems", font="heit", size=9.0),
                    Run(", 87:101374, 2020.", font="helv", size=9.0),
                ],
            ),
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=12.5,
        font="helv",
        size=9.0,
        indent=22.0,
    )
    assert y < LETTER_H - 54.0

    metadata = {
        "title": "Visualizing Retrieval Trade-offs in Hybrid Vector Indexes",
        "author": "David Park, Hannah Lindqvist",
        "subject": "Visual benchmarks for hybrid vector search",
        "keywords": "vector search, hybrid indexing, benchmark, visualization",
        "creator": "Folio Fixture Generator",
        "producer": "PyMuPDF",
        "creationDate": "D:20250602090000Z",
        "modDate": "D:20250602090000Z",
    }
    return doc, metadata


# ---------------------------------------------------------------------------
# Fixture 4: pt-figures-two-column.pdf (PT 2-col, Figura N, spanning figure)
# ---------------------------------------------------------------------------


def _draw_spanning_hydro_chart(page: pymupdf.Page, rect: pymupdf.Rect) -> None:
    """Full-width vector combo chart: monthly rainfall bars + river stage line."""
    page.draw_rect(rect, color=(0.72, 0.76, 0.80), fill=(0.985, 0.99, 0.995), width=0.7)

    plot_x0 = rect.x0 + 52.0
    plot_x1 = rect.x1 - 46.0
    plot_y0 = rect.y0 + 24.0
    plot_y1 = rect.y1 - 28.0
    plot_w = plot_x1 - plot_x0
    plot_h = plot_y1 - plot_y0

    title = "Precipitação Mensal (mm) e Nível Médio do Rio (m) - 2024"
    tw = _text_width(title, "tibo", 9.0)
    page.insert_text(
        (rect.x0 + (rect.width - tw) / 2.0, rect.y0 + 14.0),
        title,
        fontname="tibo",
        fontsize=9.0,
        color=BLACK,
    )

    # Gridlines and left/right axis ticks
    max_rain = 250.0
    max_level = 5.0
    for i in range(6):
        frac = i / 5.0
        gy = plot_y1 - frac * plot_h
        page.draw_line((plot_x0, gy), (plot_x1, gy), color=LIGHT_GRAY, width=0.5)
        r_lbl = str(int(frac * max_rain))
        rw = _text_width(r_lbl, "tiro", 7.5)
        page.insert_text((plot_x0 - rw - 5.0, gy + 2.5), r_lbl, fontname="tiro", fontsize=7.5, color=DARK_GRAY)
        l_lbl = f"{frac * max_level:.1f}"
        page.insert_text((plot_x1 + 5.0, gy + 2.5), l_lbl, fontname="tiro", fontsize=7.5, color=(0.72, 0.22, 0.18))

    page.insert_text((rect.x0 + 6.0, plot_y0 + 4.0), "mm", fontname="tibo", fontsize=7.5, color=(0.18, 0.42, 0.68))
    page.insert_text((plot_x1 + 24.0, plot_y0 + 4.0), "m", fontname="tibo", fontsize=7.5, color=(0.72, 0.22, 0.18))

    # Axes
    page.draw_line((plot_x0, plot_y0), (plot_x0, plot_y1), color=BLACK, width=0.9)
    page.draw_line((plot_x1, plot_y0), (plot_x1, plot_y1), color=BLACK, width=0.9)
    page.draw_line((plot_x0, plot_y1), (plot_x1, plot_y1), color=BLACK, width=0.9)

    months = ["Jan", "Fev", "Mar", "Abr", "Mai", "Jun", "Jul", "Ago", "Set", "Out", "Nov", "Dez"]
    rain = [235, 210, 175, 92, 68, 45, 38, 42, 78, 134, 168, 224]
    level = [4.3, 4.1, 3.6, 2.7, 2.1, 1.8, 1.6, 1.5, 2.0, 2.8, 3.4, 4.2]

    slot_w = plot_w / len(months)
    bar_w = slot_w * 0.54
    line_pts: list[tuple[float, float]] = []

    for idx, (m, r_val, l_val) in enumerate(zip(months, rain, level)):
        cx = plot_x0 + (idx + 0.5) * slot_w
        bx0 = cx - bar_w / 2.0
        bx1 = cx + bar_w / 2.0
        by0 = plot_y1 - (r_val / max_rain) * plot_h
        page.draw_rect(
            pymupdf.Rect(bx0, by0, bx1, plot_y1),
            color=(0.18, 0.36, 0.58),
            fill=(0.45, 0.69, 0.89),
            width=0.6,
        )
        mw = _text_width(m, "tiro", 7.5)
        page.insert_text((cx - mw / 2.0, plot_y1 + 11.0), m, fontname="tiro", fontsize=7.5, color=BLACK)
        ly = plot_y1 - (l_val / max_level) * plot_h
        line_pts.append((cx, ly))

    # Polyline + circular markers for river level
    for a, b in zip(line_pts, line_pts[1:]):
        page.draw_line(a, b, color=(0.76, 0.20, 0.16), width=1.6)
    for pt in line_pts:
        page.draw_circle(pt, 2.8, color=(0.76, 0.20, 0.16), fill=(1.0, 1.0, 1.0), width=1.2)

    # Compact legend inside upper-center
    leg_x = plot_x0 + plot_w * 0.36
    leg_y = plot_y0 + 6.0
    page.draw_rect(pymupdf.Rect(leg_x, leg_y, leg_x + 10.0, leg_y + 7.0), color=(0.18, 0.36, 0.58), fill=(0.45, 0.69, 0.89), width=0.6)
    page.insert_text((leg_x + 14.0, leg_y + 6.5), "Precipitação", fontname="tiro", fontsize=7.5, color=BLACK)
    leg_x2 = leg_x + 76.0
    page.draw_line((leg_x2, leg_y + 3.5), (leg_x2 + 12.0, leg_y + 3.5), color=(0.76, 0.20, 0.16), width=1.6)
    page.insert_text((leg_x2 + 16.0, leg_y + 6.5), "Nível do rio", fontname="tiro", fontsize=7.5, color=BLACK)


def build_pt_figures_two_column() -> tuple[pymupdf.Document, None]:
    doc = pymupdf.open()
    margin_x = 52.0
    gutter = 23.0
    full_w = A4_W - 2 * margin_x
    col_w = (full_w - gutter) / 2.0
    col_x = [margin_x, margin_x + col_w + gutter]
    top_y = 64.0
    header_l = "Ferreira, Costa e Nascimento"
    header_r = "Monitoramento Hidrológico na Bacia do Tietê"

    # --- Page 1 ---
    p1 = doc.new_page(width=A4_W, height=A4_H)
    draw_running_chrome(p1, 1, header_l, header_r, margin_x=margin_x, show_header=False)

    y = 72.0
    y = draw_paragraph(
        p1,
        [
            Run(
                "Monitoramento Hidrológico com Sensores de Baixo Custo na Bacia do Tietê",
                font="tibo",
                size=16.5,
            )
        ],
        x0=margin_x,
        y=y,
        width=full_w,
        leading=20.5,
        align="center",
        space_font="tibo",
        space_size=16.5,
        after=4.0,
    )
    y = draw_paragraph(
        p1,
        [Run("Lucas Ferreira, Mariana Costa, Thiago Nascimento", font="tiro", size=10.5)],
        x0=margin_x,
        y=y,
        width=full_w,
        leading=13.5,
        align="center",
        space_size=10.5,
        after=2.0,
    )
    y = draw_paragraph(
        p1,
        [
            Run(
                "Laboratório de Engenharia Ambiental, Universidade Estadual Paulista, 2025",
                font="tiit",
                size=9.0,
            )
        ],
        x0=margin_x,
        y=y,
        width=full_w,
        leading=12.0,
        align="center",
        space_font="tiit",
        space_size=9.0,
        after=10.0,
    )

    abs_x = margin_x + 22.0
    abs_w = full_w - 44.0
    y = draw_paragraph(
        p1,
        [Run("Resumo", font="tibo", size=11.0)],
        x0=abs_x,
        y=y,
        width=abs_w,
        leading=13.5,
        align="center",
        space_font="tibo",
        space_size=11.0,
        after=2.0,
    )
    y = draw_paragraph(
        p1,
        [
            Run(
                "Eventos extremos de precipitação exigem redes telemétricas densas capazes de "
                "emitir alertas antecipados de cheia em bacias urbanas. Este trabalho avalia uma "
                "malha de cinco estações ultrassônicas de baixo custo instaladas ao longo de um "
                "trecho médio da bacia do Tietê durante doze meses contínuos. Os dados coletados "
                "apresentaram correlação superior a 0,96 em relação às réguas limnimétricas oficiais.",
                font="tiro",
                size=9.5,
            )
        ],
        x0=abs_x,
        y=y,
        width=abs_w,
        leading=12.5,
        align="justify",
        space_size=9.5,
        after=4.0,
    )
    y = draw_paragraph(
        p1,
        [
            Run("Palavras-chave: ", font="tibo", size=9.0),
            Run("hidrologia; sensores IoT; monitoramento ambiental; séries temporais.", font="tiit", size=9.0),
        ],
        x0=abs_x,
        y=y,
        width=abs_w,
        leading=12.0,
        align="left",
        space_size=9.0,
        after=8.0,
    )
    p1.draw_line((margin_x, y - 4.0), (A4_W - margin_x, y - 4.0), color=MID_GRAY, width=0.6)
    col_start_p1 = y + 14.0

    # Page 1 - Left column
    yl = col_start_p1
    yl = draw_paragraph(
        p1,
        [Run("1. Introdução", font="tibo", size=13.0)],
        x0=col_x[0],
        y=yl,
        width=col_w,
        leading=16.0,
        align="left",
        space_font="tibo",
        space_size=13.0,
        after=4.0,
    )
    yl = draw_paragraph(
        p1,
        [
            Run(
                "O adensamento urbano nas margens da bacia do Tietê intensificou o escoamento "
                "superficial e encurtou o tempo de concentração das cheias. Estações fluviométricas "
                "convencionais oferecem elevada precisão, porém seu custo de implantação restringe "
                "a cobertura espacial em tributários secundários.",
                font="tiro",
                size=10.0,
            )
        ],
        x0=col_x[0],
        y=yl,
        width=col_w,
        leading=13.2,
        align="justify",
        after=6.0,
    )
    yl = draw_paragraph(
        p1,
        [
            Run(
                "Sensores ultrassônicos acoplados a microcontroladores de baixo consumo permitem "
                "ampliar a densidade de observações com transmissão via rádio LoRaWAN. Contudo, "
                "interferências térmicas, vegetação flutuante e falhas de energia exigem rotinas "
                "robustas de calibração e filtragem antes da assimilação em modelos hidrológicos.",
                font="tiro",
                size=10.0,
            )
        ],
        x0=col_x[0],
        y=yl,
        width=col_w,
        leading=13.2,
        align="justify",
        after=10.0,
    )
    yl = draw_paragraph(
        p1,
        [Run("2. Rede de Sensores e Coleta", font="tibo", size=13.0)],
        x0=col_x[0],
        y=yl,
        width=col_w,
        leading=16.0,
        align="left",
        space_font="tibo",
        space_size=13.0,
        after=4.0,
    )
    yl = draw_paragraph(
        p1,
        [
            Run(
                "Cinco pontos estratégicos foram instrumentados ao longo de 42 km de calha "
                "principal e um afluente urbano. Cada nó registra a distância até a lâmina d'água "
                "a cada cinco minutos, envia pacotes compactados ao concentrador local e mantém "
                "armazenamento redundante em cartão microSD por até trinta dias.",
                font="tiro",
                size=10.0,
            )
        ],
        x0=col_x[0],
        y=yl,
        width=col_w,
        leading=13.2,
        align="justify",
        after=6.0,
    )
    assert yl < A4_H - 58.0, f"pt-fig p1 left overflow: {yl}"

    # Page 1 - Right column: single-column raster Figure 1 + text
    yr = col_start_p1
    fig1_w = col_w - 4.0
    fig1_h = fig1_w * (185.0 / 320.0)
    fig1_rect = pymupdf.Rect(col_x[1] + 2.0, yr, col_x[1] + 2.0 + fig1_w, yr + fig1_h)
    p1.insert_image(fig1_rect, stream=make_basin_map_png(320, 185))
    yr = fig1_rect.y1 + 13.0
    yr = draw_paragraph(
        p1,
        [
            Run(
                "Figura 1: Distribuição espacial das cinco estações telemétricas instaladas no trecho monitorado da bacia.",
                font="tiit",
                size=9.0,
            )
        ],
        x0=col_x[1],
        y=yr,
        width=col_w,
        leading=11.5,
        align="left",
        space_font="tiit",
        space_size=9.0,
        after=10.0,
    )
    yr = draw_paragraph(
        p1,
        [
            Run(
                "A Figura 1 ilustra a disposição das estações em relação ao relevo local e à "
                "confluência do afluente norte. A alimentação fotovoltaica com baterias de fosfato "
                "de ferro-lítio manteve autonomia integral mesmo durante sequências de seis dias "
                "nublados consecutivos no outono.",
                font="tiro",
                size=10.0,
            )
        ],
        x0=col_x[1],
        y=yr,
        width=col_w,
        leading=13.2,
        align="justify",
        after=6.0,
    )
    yr = draw_paragraph(
        p1,
        [
            Run(
                "Todas as leituras brutas são compensadas pela temperatura ambiente medida no "
                "mesmo invólucro, corrigindo a variação da velocidade do som no ar entre madrugadas "
                "frias e tardes de verão.",
                font="tiro",
                size=10.0,
            )
        ],
        x0=col_x[1],
        y=yr,
        width=col_w,
        leading=13.2,
        align="justify",
        after=6.0,
    )
    assert yr < A4_H - 58.0, f"pt-fig p1 right overflow: {yr}"

    # --- Page 2: Full-width spanning Figure 2 at top, then two-column body ---
    p2 = doc.new_page(width=A4_W, height=A4_H)
    draw_running_chrome(p2, 2, header_l, header_r, margin_x=margin_x, show_header=True)

    fig2_rect = pymupdf.Rect(margin_x, top_y - 6.0, A4_W - margin_x, top_y - 6.0 + 185.0)
    _draw_spanning_hydro_chart(p2, fig2_rect)
    y_after_fig2 = fig2_rect.y1 + 14.0
    y_after_fig2 = draw_paragraph(
        p2,
        [
            Run(
                "Figura 2: Série temporal comparativa entre precipitação mensal acumulada (barras) e nível médio do rio (linha) ao longo de 2024.",
                font="tiit",
                size=9.0,
            )
        ],
        x0=margin_x,
        y=y_after_fig2,
        width=full_w,
        leading=12.0,
        align="center",
        space_font="tiit",
        space_size=9.0,
        after=14.0,
    )

    # Page 2 - Left column below spanning figure
    yl = y_after_fig2
    yl = draw_paragraph(
        p2,
        [Run("3. Análise das Séries Temporais", font="tibo", size=13.0)],
        x0=col_x[0],
        y=yl,
        width=col_w,
        leading=16.0,
        align="left",
        space_font="tibo",
        space_size=13.0,
        after=4.0,
    )
    yl = draw_paragraph(
        p2,
        [
            Run(
                "A Figura 2 evidencia a forte sazonalidade hidrológica da bacia ao longo do ciclo "
                "anual. Entre janeiro e março, acumulados mensais acima de 175 mm elevaram o nível "
                "médio do canal para além de 3,6 m, enquanto o período seco entre junho e agosto "
                "manteve cotas estáveis abaixo de 1,8 m.",
                font="tiro",
                size=10.0,
            )
        ],
        x0=col_x[0],
        y=yl,
        width=col_w,
        leading=13.2,
        align="justify",
        after=8.0,
    )
    yl = draw_paragraph(
        p2,
        [Run("3.1 Calibração em Campo", font="tibo", size=11.5)],
        x0=col_x[0],
        y=yl,
        width=col_w,
        leading=14.5,
        align="left",
        space_font="tibo",
        space_size=11.5,
        after=4.0,
    )
    yl = draw_paragraph(
        p2,
        [
            Run(
                "Campanhas mensais de validação compararam as leituras dos sensores com réguas "
                "topográficas niveladas. O erro médio absoluto permaneceu em 1,4 cm, valor "
                "plenamente compatível com aplicações de alerta municipal e calibração de modelos "
                "chuva-vazão.",
                font="tiro",
                size=10.0,
            )
        ],
        x0=col_x[0],
        y=yl,
        width=col_w,
        leading=13.2,
        align="justify",
        after=8.0,
    )
    yl = draw_paragraph(
        p2,
        [Run("3.2 Detecção de Anomalias", font="tibo", size=11.5)],
        x0=col_x[0],
        y=yl,
        width=col_w,
        leading=14.5,
        align="left",
        space_font="tibo",
        space_size=11.5,
        after=4.0,
    )
    yl = draw_paragraph(
        p2,
        [
            Run(
                "Um filtro de mediana móvel com janela de quinze minutos descartou 99,2% dos "
                "ecos espúrios provocados por folhas e detritos sob os sensores, preservando a "
                "inclinação real das ondas de cheia durante chuvas convectivas intensas.",
                font="tiro",
                size=10.0,
            )
        ],
        x0=col_x[0],
        y=yl,
        width=col_w,
        leading=13.2,
        align="justify",
        after=6.0,
    )
    assert yl < A4_H - 58.0, f"pt-fig p2 left overflow: {yl}"

    # Page 2 - Right column below spanning figure
    yr = y_after_fig2
    yr = draw_paragraph(
        p2,
        [Run("4. Conclusão", font="tibo", size=13.0)],
        x0=col_x[1],
        y=yr,
        width=col_w,
        leading=16.0,
        align="left",
        space_font="tibo",
        space_size=13.0,
        after=4.0,
    )
    yr = draw_paragraph(
        p2,
        [
            Run(
                "Redes de sensores de baixo custo demonstram maturidade técnica para complementar "
                "estações hidrológicas tradicionais em bacias urbanizadas. A disponibilização "
                "aberta das séries temporais e dos esquemas eletrônicos favorece a replicação em "
                "outros municípios brasileiros sujeitos a alagamentos recorrentes.",
                font="tiro",
                size=10.0,
            )
        ],
        x0=col_x[1],
        y=yr,
        width=col_w,
        leading=13.2,
        align="justify",
        after=12.0,
    )
    yr = draw_paragraph(
        p2,
        [Run("Referências", font="tibo", size=13.0)],
        x0=col_x[1],
        y=yr,
        width=col_w,
        leading=16.0,
        align="left",
        space_font="tibo",
        space_size=13.0,
        after=5.0,
    )
    yr = draw_references(
        p2,
        [
            (
                "[1]",
                [
                    Run("C. E. M. Tucci. Gestão de águas pluviais urbanas. ", font="tiro", size=9.0),
                    Run("Ministério das Cidades", font="tiit", size=9.0),
                    Run(", Brasília, 2005.", font="tiro", size=9.0),
                ],
            ),
            (
                "[2]",
                [
                    Run("A. R. Santos, P. Mendes e F. Lima. Telemetria LoRaWAN aplicada ao monitoramento de córregos urbanos. ", font="tiro", size=9.0),
                    Run("Revista Brasileira de Recursos Hídricos", font="tiit", size=9.0),
                    Run(", 28:e14, 2023.", font="tiro", size=9.0),
                ],
            ),
            (
                "[3]",
                [
                    Run("J. Collischonn e R. Tassi. ", font="tiro", size=9.0),
                    Run("Introduzindo Hidrologia", font="tiit", size=9.0),
                    Run(". IPH/UFRGS, Porto Alegre, 2010.", font="tiro", size=9.0),
                ],
            ),
            (
                "[4]",
                [
                    Run("M. Oliveira e D. Braga. Calibração térmica de transdutores ultrassônicos em campo. ", font="tiro", size=9.0),
                    Run("Anais do Simpósio Brasileiro de Recursos Hídricos", font="tiit", size=9.0),
                    Run(", 2024.", font="tiro", size=9.0),
                ],
            ),
        ],
        x0=col_x[1],
        y=yr,
        width=col_w,
        leading=12.0,
        size=9.0,
    )
    assert yr < A4_H - 58.0, f"pt-fig p2 right overflow: {yr}"
    return doc, None


# ---------------------------------------------------------------------------
# Fixture 5: en-centered-math.pdf (centered epigraph, display math, code, sub/sup)
# ---------------------------------------------------------------------------


def build_en_centered_math() -> tuple[pymupdf.Document, dict[str, str]]:
    doc = pymupdf.open()
    margin_x = 72.0
    body_w = LETTER_W - 2 * margin_x
    top_y = 66.0
    header_l = "Kowalski and Lindholm"
    header_r = "Numerical Stability in Aqueous Reaction Kinetics Solvers"

    # --- Page 1 ---
    p1 = doc.new_page(width=LETTER_W, height=LETTER_H)
    draw_running_chrome(p1, 1, header_l, header_r, margin_x=margin_x, show_header=False)

    y = 74.0
    y = draw_paragraph(
        p1,
        [Run("Numerical Stability in Aqueous Reaction Kinetics Solvers", font="tibo", size=17.0)],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=21.0,
        align="center",
        space_font="tibo",
        space_size=17.0,
        after=4.0,
    )
    y = draw_paragraph(
        p1,
        [Run("Nadia Kowalski, Thomas Lindholm", font="tiro", size=10.5)],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=13.5,
        align="center",
        space_size=10.5,
        after=2.0,
    )
    y = draw_paragraph(
        p1,
        [Run("Institute for Computational Chemistry, Uppsala, Sweden, 2025", font="tiit", size=9.0)],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=12.0,
        align="center",
        space_font="tiit",
        space_size=9.0,
        after=14.0,
    )

    # Centered non-heading epigraph
    epi_w = body_w - 84.0
    epi_x = margin_x + 42.0
    y = draw_paragraph(
        p1,
        [
            Run(
                "\"Every numerical model is a bargain between physical fidelity and finite precision.\"",
                font="tiit",
                size=9.5,
            )
        ],
        x0=epi_x,
        y=y,
        width=epi_w,
        leading=13.0,
        align="center",
        space_font="tiit",
        space_size=9.5,
        after=2.0,
    )
    y = draw_paragraph(
        p1,
        [Run("-- H. Lindholm, Lecture Notes on Stiff Systems", font="tiro", size=8.5, color=DARK_GRAY)],
        x0=epi_x,
        y=y,
        width=epi_w,
        leading=11.5,
        align="center",
        space_size=8.5,
        after=14.0,
    )

    # Abstract
    abs_x = margin_x + 18.0
    abs_w = body_w - 36.0
    y = draw_paragraph(
        p1,
        [Run("Abstract", font="tibo", size=11.0)],
        x0=abs_x,
        y=y,
        width=abs_w,
        leading=13.5,
        align="center",
        space_font="tibo",
        space_size=11.0,
        after=3.0,
    )
    y = draw_paragraph(
        p1,
        [
            Run("Simulating carbonate equilibria in ", font="tiro", size=9.5),
            Run("H", font="tiro", size=9.5),
            sub("2", size=6.8),
            Run("O", font="tiro", size=9.5),
            Run(" with dissolved ", font="tiro", size=9.5),
            Run("CO", font="tiro", size=9.5),
            sub("2", size=6.8),
            Run(
                " couples fast proton transfers with slow hydration steps spanning six orders of "
                "magnitude. We compare explicit midpoint stepping against damped implicit updates "
                "and verify second-order O(h",
                font="tiro",
                size=9.5,
            ),
            sup("2", size=6.8),
            Run(
                ") convergence down to tolerances of 10",
                font="tiro",
                size=9.5,
            ),
            sup("-6", size=6.8),
            Run(" mol/L.", font="tiro", size=9.5),
        ],
        x0=abs_x,
        y=y,
        width=abs_w,
        leading=13.0,
        align="justify",
        space_size=9.5,
        after=4.0,
    )
    y = draw_paragraph(
        p1,
        [
            Run("Keywords: ", font="tibo", size=9.0),
            Run("reaction kinetics, numerical integration, Arrhenius equation, stability", font="tiit", size=9.0),
        ],
        x0=abs_x,
        y=y,
        width=abs_w,
        leading=12.0,
        align="left",
        space_size=9.0,
        after=14.0,
    )

    # Section 1 with superscripts/subscripts & centered display equations
    y = draw_paragraph(
        p1,
        [Run("1. Problem Formulation", font="tibo", size=13.0)],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=16.5,
        align="left",
        space_font="tibo",
        space_size=13.0,
        after=5.0,
    )
    y = draw_paragraph(
        p1,
        [
            Run("Consider the reversible hydration of dissolved carbon dioxide in pure ", font="tiro", size=10.0),
            Run("H", font="tiro", size=10.0),
            sub("2"),
            Run("O", font="tiro", size=10.0),
            Run(" forming carbonic acid ", font="tiro", size=10.0),
            Run("H", font="tiro", size=10.0),
            sub("2"),
            Run("CO", font="tiro", size=10.0),
            sub("3"),
            Run(
                ". The temperature dependence of the forward rate coefficient k",
                font="tiro",
                size=10.0,
            ),
            sub("1"),
            Run(
                " follows the classical Arrhenius relation governed by activation energy E",
                font="tiro",
                size=10.0,
            ),
            sub("a"),
            Run(" and reference temperature T", font="tiro", size=10.0),
            sub("0"),
            Run(":", font="tiro", size=10.0),
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=14.0,
        align="justify",
        after=10.0,
    )

    # Centered display equation block 1
    y = draw_paragraph(
        p1,
        [
            Run("k", font="tiit", size=11.0),
            Run("(T) = ", font="tiro", size=11.0),
            Run("A", font="tiit", size=11.0),
            Run(" * exp(-", font="tiro", size=11.0),
            Run("E", font="tiit", size=11.0),
            sub("a", font="tiit", size=7.5),
            Run(" / (", font="tiro", size=11.0),
            Run("R", font="tiit", size=11.0),
            Run(" * ", font="tiro", size=11.0),
            Run("T", font="tiit", size=11.0),
            Run("))", font="tiro", size=11.0),
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=16.0,
        align="center",
        space_size=11.0,
        after=10.0,
    )

    y = draw_paragraph(
        p1,
        [
            Run(
                "where R = 8.314 J/(mol*K) is the universal gas constant and A is the "
                "pre-exponential frequency factor. Under mass-action kinetics, the net "
                "concentration rate and local truncation bound for step size h satisfy:",
                font="tiro",
                size=10.0,
            )
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=14.0,
        align="justify",
        after=10.0,
    )

    # Centered display equation block 2 (two aligned equation lines)
    y = draw_paragraph(
        p1,
        [
            Run("d[H", font="tiro", size=10.5),
            sub("2", size=7.2),
            Run("CO", font="tiro", size=10.5),
            sub("3", size=7.2),
            Run("]/dt = k", font="tiro", size=10.5),
            sub("1", size=7.2),
            Run(" * [CO", font="tiro", size=10.5),
            sub("2", size=7.2),
            Run("] * [H", font="tiro", size=10.5),
            sub("2", size=7.2),
            Run("O] - k", font="tiro", size=10.5),
            sub("2", size=7.2),
            Run(" * [H", font="tiro", size=10.5),
            sub("2", size=7.2),
            Run("CO", font="tiro", size=10.5),
            sub("3", size=7.2),
            Run("]", font="tiro", size=10.5),
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=15.0,
        align="center",
        space_size=10.5,
        after=3.0,
    )
    y = draw_paragraph(
        p1,
        [
            Run("e", font="tiit", size=10.5),
            sub("n", font="tiit", size=7.2),
            Run(" = |y(t", font="tiro", size=10.5),
            sub("n", font="tiit", size=7.2),
            Run(") - y", font="tiro", size=10.5),
            sub("n", font="tiit", size=7.2),
            Run("| <= C * h", font="tiro", size=10.5),
            sup("2", size=7.2),
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=15.0,
        align="center",
        space_size=10.5,
        after=10.0,
    )

    y = draw_paragraph(
        p1,
        [
            Run(
                "For stiff regimes where the Jacobian eigenvalue exceeds 10",
                font="tiro",
                size=10.0,
            ),
            sup("4", size=7.0),
            Run(
                " s",
                font="tiro",
                size=10.0,
            ),
            sup("-1", size=7.0),
            Run(
                ", explicit schemes exhibit quadratic error amplification proportional to x",
                font="tiro",
                size=10.0,
            ),
            sup("2", size=7.0),
            Run(
                " whenever the dimensionless stability product x = h * k",
                font="tiro",
                size=10.0,
            ),
            sub("1"),
            Run(" surpasses 2.0.", font="tiro", size=10.0),
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=14.0,
        align="justify",
        after=8.0,
    )
    assert y < LETTER_H - 54.0, f"en-centered-math p1 overflow: {y}"

    # --- Page 2 ---
    p2 = doc.new_page(width=LETTER_W, height=LETTER_H)
    draw_running_chrome(p2, 2, header_l, header_r, margin_x=margin_x, show_header=True)

    y = top_y
    y = draw_paragraph(
        p2,
        [Run("2. Adaptive Step-Size Algorithm", font="tibo", size=13.0)],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=16.5,
        align="left",
        space_font="tibo",
        space_size=13.0,
        after=5.0,
    )
    y = draw_paragraph(
        p2,
        [
            Run("The reference solver exposes two pure routines, ", font="tiro", size=10.0),
            Run("arrhenius_rate", font="cour", size=9.5),
            Run(" and ", font="tiro", size=10.0),
            Run("step_midpoint", font="cour", size=9.5),
            Run(
                ", guarded by a minimum step floor ",
                font="tiro",
                size=10.0,
            ),
            Run("dt_min = 1e-6", font="cour", size=9.5),
            Run(
                ". Listing 1 shows the core implementation used in our convergence benchmarks:",
                font="tiro",
                size=10.0,
            ),
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=14.0,
        align="justify",
        after=10.0,
    )

    # Monospace code snippet block (indented Courier, no drawn box so no false figure)
    code_lines = [
        "def arrhenius_rate(a_pre: float, e_act: float, temp: float) -> float:",
        "    r_gas = 8.314462618",
        "    return a_pre * math.exp(-e_act / (r_gas * temp))",
        "",
        "def step_midpoint(c0: float, k_fwd: float, h: float) -> float:",
        "    k1 = -k_fwd * c0",
        "    c_mid = c0 + 0.5 * h * k1",
        "    k2 = -k_fwd * c_mid",
        "    return c0 + h * k2",
    ]
    code_x = margin_x + 20.0
    for line in code_lines:
        if line:
            p2.insert_text((code_x, y), line, fontname="cour", fontsize=8.8, color=BLACK)
        y += 12.2
    y += 10.0

    y = draw_paragraph(
        p2,
        [Run("3. Error Analysis and Discussion", font="tibo", size=13.0)],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=16.5,
        align="left",
        space_font="tibo",
        space_size=13.0,
        after=5.0,
    )
    y = draw_paragraph(
        p2,
        [
            Run(
                "Halving the step size h reduced the maximum concentration residual by a factor "
                "of 3.98 across the smooth domain, confirming O(h",
                font="tiro",
                size=10.0,
            ),
            sup("2"),
            Run(
                ") global accuracy. Near the rapid ",
                font="tiro",
                size=10.0,
            ),
            Run("CO", font="tiro", size=10.0),
            sub("2"),
            Run(
                " absorption transient, automatic step rejection kept mass balance error below "
                "10",
                font="tiro",
                size=10.0,
            ),
            sup("-8"),
            Run(
                " mol/L while calling ",
                font="tiro",
                size=10.0,
            ),
            Run("step_midpoint", font="cour", size=9.5),
            Run(" 44% fewer times than fixed-step integration.", font="tiro", size=10.0),
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=14.0,
        align="justify",
        after=12.0,
    )

    y = draw_paragraph(
        p2,
        [Run("4. Conclusion", font="tibo", size=13.0)],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=16.5,
        align="left",
        space_font="tibo",
        space_size=13.0,
        after=5.0,
    )
    y = draw_paragraph(
        p2,
        [
            Run(
                "Combining Arrhenius rate evaluation with adaptive midpoint stepping offers a "
                "transparent, reproducible baseline for aqueous kinetics benchmarks. When "
                "stiffness grows further, switching seamlessly to a singly diagonally implicit "
                "Runge-Kutta step preserves positivity without sacrificing O(h",
                font="tiro",
                size=10.0,
            ),
            sup("2"),
            Run(") accuracy.", font="tiro", size=10.0),
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=14.0,
        align="justify",
        after=14.0,
    )

    y = draw_paragraph(
        p2,
        [Run("References", font="tibo", size=13.0)],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=16.5,
        align="left",
        space_font="tibo",
        space_size=13.0,
        after=5.0,
    )
    y = draw_references(
        p2,
        [
            (
                "[1]",
                [
                    Run("E. Hairer and G. Wanner. ", font="tiro", size=9.0),
                    Run("Solving Ordinary Differential Equations II: Stiff and Differential-Algebraic Problems", font="tiit", size=9.0),
                    Run(". Springer, 2nd edition, 1996.", font="tiro", size=9.0),
                ],
            ),
            (
                "[2]",
                [
                    Run("W. Stumm and J. J. Morgan. ", font="tiro", size=9.0),
                    Run("Aquatic Chemistry: Chemical Equilibria and Rates in Natural Waters", font="tiit", size=9.0),
                    Run(". Wiley, 3rd edition, 1996.", font="tiro", size=9.0),
                ],
            ),
            (
                "[3]",
                [
                    Run("L. F. Shampine and M. W. Reichelt. The MATLAB ODE suite. ", font="tiro", size=9.0),
                    Run("SIAM Journal on Scientific Computing", font="tiit", size=9.0),
                    Run(", 18(1):1-22, 1997.", font="tiro", size=9.0),
                ],
            ),
        ],
        x0=margin_x,
        y=y,
        width=body_w,
        leading=12.5,
        size=9.0,
        indent=22.0,
    )
    assert y < LETTER_H - 54.0, f"en-centered-math p2 overflow: {y}"

    metadata = {
        "title": "Numerical Stability in Aqueous Reaction Kinetics Solvers",
        "author": "Nadia Kowalski, Thomas Lindholm",
        "subject": "Numerical integration of aqueous carbonate kinetics",
        "keywords": "reaction kinetics, numerical integration, Arrhenius equation, stability",
        "creator": "Folio Fixture Generator",
        "producer": "PyMuPDF",
        "creationDate": "D:20250910141500Z",
        "modDate": "D:20250910141500Z",
    }
    return doc, metadata


# ---------------------------------------------------------------------------
# 6 and 7. Tables: booktabs, no rules, inside a column, full grid
# ---------------------------------------------------------------------------


@dataclass
class _Column:
    """A text column that grows downwards; `y` is the next baseline."""

    page: pymupdf.Page
    x0: float
    y: float
    width: float

    def text(
        self,
        runs: str | Sequence[Run],
        *,
        font: str = "tiro",
        size: float = 10.0,
        leading: float = 13.2,
        align: str = "justify",
        after: float = 7.0,
    ) -> None:
        if isinstance(runs, str):
            runs = [Run(runs, font=font, size=size)]
        self.y = draw_paragraph(
            self.page,
            runs,
            x0=self.x0,
            y=self.y,
            width=self.width,
            leading=leading,
            align=align,
            space_font=font,
            space_size=size,
            after=after,
        )

    def heading(self, text: str) -> None:
        self.y += 3.0
        self.text(text, font="tibo", size=13.0, leading=16.0, align="left", after=4.0)

    def caption(self, text: str, after: float = 8.0) -> None:
        self.text(text, font="tiit", size=9.0, leading=11.5, align="left", after=after)


def _draw_cell(
    page: pymupdf.Page, runs: str | Sequence[Run], x0: float, x1: float, y: float, align: str, size: float = 9.0
) -> None:
    """Draw one line of a table cell between `x0` and `x1`."""
    if isinstance(runs, str):
        runs = [Run(runs, size=size)]
    draw_word_line(page, _tokenize_runs(runs), x0=x0, y=y, width=x1 - x0, align=align, space_size=size)


def _rule(page: pymupdf.Page, x0: float, x1: float, y: float, width: float = 0.5) -> None:
    page.draw_line((x0, y), (x1, y), color=BLACK, width=width)


def _bold(text: str, size: float = 9.0) -> list[Run]:
    return [Run(text, font="tibo", size=size)]


def _power(factor: str, exponent: str, font: str = "tiro") -> list[Run]:
    return [Run(f"{factor} \u00d7 10", font=font, size=9.0), sup(exponent, font=font, size=6.5)]


def _draw_booktabs_table(page: pymupdf.Page, x0: float, y0: float) -> float:
    """Horizontal rules only, a header over pairs of columns, and empty cells."""
    xs = [x0, x0 + 150, x0 + 200, x0 + 250, x0 + 325, x0 + 400]
    right = xs[-1]
    step = 13.0
    _rule(page, x0, right, y0, 0.9)
    _draw_cell(page, "BLEU", xs[1], xs[3], y0 + 11, "center")
    _draw_cell(page, "Training cost (FLOPs)", xs[3], xs[5], y0 + 11, "center")
    _rule(page, xs[1] + 6, xs[3] - 6, y0 + 15, 0.4)
    _rule(page, xs[3] + 6, xs[5] - 6, y0 + 15, 0.4)
    _draw_cell(page, "System", xs[0] + 6, xs[1], y0 + 26, "left")
    for i, label in enumerate(("EN-DE", "EN-FR", "EN-DE", "EN-FR"), start=1):
        _draw_cell(page, label, xs[i], xs[i + 1], y0 + 26, "center")
    _rule(page, x0, right, y0 + 31)

    rows: list[list[str | list[Run]]] = [
        ["ByteWave [1]", "23.8", "", "", ""],
        ["Deep Memory [2]", "", "39.2", "", _power("1.0", "20")],
        ["Recurrent + RL [3]", "24.6", "39.9", _power("2.3", "19"), _power("1.4", "20")],
        ["Deep Memory Ensemble [2]", "", "40.4", "", _power("8.0", "20")],
        ["Folio (base)", "27.3", "38.1", _power("3.3", "18", "tibo"), _power("4.1", "18", "tibo")],
        ["Folio (large)", _bold("28.4"), _bold("41.8"), _power("2.3", "19"), ""],
    ]
    y = y0 + 31
    for r, row in enumerate(rows):
        if r in (3, 4):
            y += 4
            _rule(page, x0, right, y)
        y += step
        _draw_cell(page, row[0], xs[0] + 6, xs[1], y - 2, "left")
        for c in range(1, 5):
            if row[c]:
                _draw_cell(page, row[c], xs[c], xs[c + 1], y - 2, "center")
    y += 4
    _rule(page, x0, right, y, 0.9)
    return y


def build_en_tables() -> tuple[pymupdf.Document, dict[str, str]]:
    doc = pymupdf.open()
    margin = 72.0
    body_w = LETTER_W - 2 * margin
    header = ("Moreau and Tanaka", "Reading Tables Without Guesswork")

    # --- Page 1 ---
    p1 = doc.new_page(width=LETTER_W, height=LETTER_H)
    draw_running_chrome(p1, 1, *header, margin_x=margin, show_header=False)
    col = _Column(p1, margin, 76.0, body_w)
    col.text("Reading Tables Without Guesswork", font="tibo", size=17.0, leading=21.0, align="center", after=5.0)
    col.text("Claire Moreau, Kenji Tanaka", size=10.5, align="center", after=2.0)
    col.text("Document Analysis Group, Lakeside University, 2025", font="tiit", size=9.0, align="center", after=14.0)
    inner = _Column(p1, margin + 20, col.y, body_w - 40)
    inner.text("Abstract", font="tibo", size=11.0, align="left", after=2.0)
    inner.text(
        "Tables in scientific articles rarely draw every line of their grid. We study how much of the "
        "structure can be recovered from the few rules that are drawn and from the white space shared "
        "by all rows, and report results on two typical layouts.",
        size=9.5,
        leading=12.5,
        after=4.0,
    )
    inner.text(
        [
            Run("Keywords: ", font="tibo", size=9.0),
            Run("table recognition, document layout, translation", font="tiit", size=9.0),
        ],
        size=9.0,
        align="left",
        after=14.0,
    )
    col.y = inner.y
    col.heading("1. Introduction")
    col.text(
        "Readers follow the columns of a table without effort, even when only three horizontal lines are "
        "printed. Programs that read the same page often lose the empty cells, and every value after them "
        "moves to the wrong column."
    )
    col.heading("2. Translation Quality")
    col.text(
        "Table 1 compares translation systems by quality and training cost. Several articles report a "
        "single language pair, so many cells are empty. The header groups the columns in pairs."
    )
    col.y += 4.0
    col.caption("Table 1: Translation quality and training cost. Empty cells were not reported.")
    col.y = _draw_booktabs_table(p1, margin + 34, col.y) + 24.0
    col.text(
        "The large model improves the best published result on both pairs. The base model needs an order of "
        "magnitude fewer operations than any recurrent system."
    )
    assert col.y < LETTER_H - 60.0, f"en-tables p1 overflow: {col.y}"

    # --- Page 2 ---
    p2 = doc.new_page(width=LETTER_W, height=LETTER_H)
    draw_running_chrome(p2, 2, *header, margin_x=margin, show_header=True)
    col = _Column(p2, margin, 72.0, body_w)
    col.heading("3. Size of the Model")
    col.text(
        "Table 2 shows the effect of the number of layers. It is printed without a single line, and only the "
        "alignment of the numbers tells the columns apart."
    )
    col.y += 4.0
    col.caption("Table 2: Accuracy, memory, and time per page for models of different sizes.", after=10.0)
    x = [margin + 60, margin + 150, margin + 230, margin + 310, margin + 390]
    rows = [
        ("Layers", "Accuracy", "Memory (MB)", "Time (ms)"),
        ("2", "81.4", "96", "3.1"),
        ("4", "86.0", "188", "5.8"),
        ("8", "88.7", "371", "11.2"),
        ("16", "88.9", "740", "22.5"),
    ]
    for r, row in enumerate(rows):
        for c, value in enumerate(row):
            _draw_cell(p2, value, x[c], x[c + 1] - 14, col.y, "right")
        col.y += 13.5
    col.y += 12.0
    col.text("Accuracy stops growing after eight layers, while memory and time keep doubling.")
    col.heading("4. Conclusion")
    col.text(
        "Rules and white space together are enough to rebuild both layouts. Neither table needs vertical "
        "lines, and no value has to be guessed."
    )
    col.heading("References")
    draw_references(
        p2,
        [
            ("[1]", [Run("N. Kalb and L. Espeholt. Translation in linear time. 2016.", size=9.0)]),
            ("[2]", [Run("J. Zhou and Y. Cao. Deep recurrent models with fast connections. 2016.", size=9.0)]),
            ("[3]", [Run("Y. Wu and M. Schuster. Bridging human and machine translation. 2016.", size=9.0)]),
        ],
        x0=margin,
        y=col.y,
        width=body_w,
    )

    metadata = {
        "title": "Reading Tables Without Guesswork",
        "author": "Claire Moreau; Kenji Tanaka",
        "subject": "Table recognition",
        "keywords": "table recognition, document layout, translation",
        "creator": "Folio Fixture Generator",
        "producer": "Folio Fixture Generator",
        "creationDate": "D:20250610090000Z",
        "modDate": "D:20250610090000Z",
    }
    return doc, metadata


def _draw_grid_table(
    page: pymupdf.Page, x0: float, y0: float, widths: Sequence[float], rows: Sequence[Sequence[str]]
) -> float:
    """Every border drawn, shaded header, and cells that wrap (as from a word processor)."""
    xs = [x0]
    for w in widths:
        xs.append(xs[-1] + w)
    leading, pad = 11.5, 5.0
    y = y0
    for r, row in enumerate(rows):
        font = "tibo" if r == 0 else "tiro"
        wrapped = [
            wrap_runs([Run(cell, font=font, size=9.0)], widths[c] - 2 * pad, space_font=font, space_size=9.0)
            for c, cell in enumerate(row)
        ]
        height = max(len(lines) for lines in wrapped) * leading + 7.0
        for c, lines in enumerate(wrapped):
            box = pymupdf.Rect(xs[c], y, xs[c + 1], y + height)
            page.draw_rect(box, color=BLACK, fill=LIGHT_GRAY if r == 0 else None, width=0.5)
            for i, line in enumerate(lines):
                draw_word_line(
                    page,
                    line,
                    x0=xs[c] + pad,
                    y=y + 11.5 + i * leading,
                    width=widths[c] - 2 * pad,
                    align="left",
                    space_font=font,
                    space_size=9.0,
                )
        y += height
    return y


def build_pt_tables_two_column() -> tuple[pymupdf.Document, None]:
    doc = pymupdf.open()
    margin = 52.0
    gutter = 23.0
    full_w = A4_W - 2 * margin
    col_w = (full_w - gutter) / 2.0
    right_x = margin + col_w + gutter
    header = ("Almeida e Duarte", "Práticas de Revisão de Código em Equipes Pequenas")

    # --- Page 1: a table with horizontal rules inside the left column ---
    p1 = doc.new_page(width=A4_W, height=A4_H)
    draw_running_chrome(p1, 1, *header, margin_x=margin, show_header=False)
    top = _Column(p1, margin, 74.0, full_w)
    top.text(
        "Práticas de Revisão de Código em Equipes Pequenas",
        font="tibo", size=17.0, leading=21.0, align="center", after=5.0,
    )
    top.text("Beatriz Almeida, Rafael Duarte", size=10.5, align="center", after=2.0)
    top.text(
        "Departamento de Computação, Universidade Federal do Vale, 2025",
        font="tiit", size=9.0, align="center", after=12.0,
    )
    inner = _Column(p1, margin + 22, top.y, full_w - 44)
    inner.text("Resumo", font="tibo", size=11.0, align="center", after=2.0)
    inner.text(
        "A revisão de código é comum em empresas grandes, mas pouco se sabe sobre equipes com menos de dez "
        "pessoas. Este trabalho acompanhou três equipes durante seis meses e descreve como elas revisam, "
        "quanto tempo gastam e quais defeitos encontram.",
        size=9.5, leading=12.5, after=4.0,
    )
    inner.text(
        [
            Run("Palavras-chave: ", font="tibo", size=9.0),
            Run("revisão de código; engenharia de software; equipes pequenas.", font="tiit", size=9.0),
        ],
        size=9.0, align="left", after=20.0,
    )

    left = _Column(p1, margin, inner.y, col_w)
    left.heading("1. Introdução")
    left.text(
        "Revisar o código de colegas ajuda a encontrar defeitos e a espalhar o conhecimento sobre o sistema. "
        "Em equipes pequenas, porém, cada revisão ocupa uma parte maior do tempo disponível."
    )
    left.text(
        "A Tabela 1 resume as três equipes acompanhadas. Todas usam o mesmo serviço de hospedagem e registram "
        "as revisões na própria ferramenta."
    )
    left.y += 6.0
    xs = [margin + 14, margin + 86, margin + 146, margin + 214]
    _rule(p1, xs[0], xs[3], left.y, 0.9)
    for c, label in enumerate(("Equipe", "Pessoas", "Revisões")):
        _draw_cell(p1, label, xs[c] + (5 if c == 0 else 0), xs[c + 1], left.y + 11, "left" if c == 0 else "center")
    _rule(p1, xs[0], xs[3], left.y + 16)
    left.y += 16.0
    for row in (("Azul", "4", "212"), ("Verde", "7", "538"), ("Laranja", "9", "")):
        left.y += 13.0
        for c, value in enumerate(row):
            if value:
                _draw_cell(p1, value, xs[c] + (5 if c == 0 else 0), xs[c + 1], left.y - 2, "left" if c == 0 else "center")
    left.y += 4.0
    _rule(p1, xs[0], xs[3], left.y, 0.9)
    left.y += 14.0
    left.caption("Tabela 1: Equipes acompanhadas. A equipe Laranja não registrou o total.", after=12.0)
    left.text(
        "As entrevistas foram gravadas com autorização e transcritas pelos autores. Nenhum nome de pessoa ou "
        "de empresa aparece nos dados publicados."
    )

    right = _Column(p1, right_x, inner.y, col_w)
    right.heading("2. Método")
    right.text(
        "O estudo combinou a leitura dos registros com entrevistas curtas. Primeiro foram reunidas todas as "
        "revisões abertas no período, com o autor, o revisor e a duração de cada uma."
    )
    right.text(
        "Depois, duas pessoas classificaram os comentários de forma independente. As divergências foram "
        "resolvidas em reuniões semanais, até que as duas classificações fossem iguais."
    )
    right.text(
        "Por fim, cada equipe recebeu um relatório com os próprios números e comentou os resultados. Esses "
        "comentários ajudaram a explicar as diferenças entre as equipes."
    )
    right.text(
        "O período de seis meses incluiu ao menos duas entregas de cada equipe, o que permitiu comparar "
        "semanas tranquilas com semanas de maior pressão."
    )

    # --- Page 2: a full grid across both columns ---
    p2 = doc.new_page(width=A4_W, height=A4_H)
    draw_running_chrome(p2, 2, *header, margin_x=margin, show_header=True)
    top = _Column(p2, margin, 72.0, full_w)
    top.caption("Tabela 2: Etapas da revisão observadas nas equipes.", after=0.0)
    end = _draw_grid_table(
        p2,
        margin,
        top.y - 3.0,
        (86.0, 236.0, 64.0, full_w - 386.0),
        [
            ("Etapa", "Descrição", "Duração", "Responsável"),
            (
                "Preparação",
                "O autor divide a alteração em partes pequenas, escreve um resumo do objetivo e confere se os "
                "testes automáticos passaram.",
                "15 min",
                "Autor",
            ),
            (
                "Leitura",
                "O revisor lê a alteração inteira antes de comentar e anota as dúvidas que não consegue "
                "resolver sozinho.",
                "40 min",
                "Revisor convidado",
            ),
            ("Discussão", "Autor e revisor conversam sobre os comentários.", "", "Autor e revisor"),
            (
                "Integração",
                "A alteração é incorporada ao sistema depois de aprovada.",
                "5 min",
                "Autor",
            ),
        ],
    )
    left = _Column(p2, margin, end + 26.0, col_w)
    left.heading("3. Resultados")
    left.text(
        "A Tabela 2 descreve as etapas comuns às três equipes. A leitura ocupa a maior parte do tempo, e a "
        "discussão varia tanto que nenhuma equipe conseguiu estimar a sua duração."
    )
    left.text(
        "Alterações com menos de cem linhas foram revisadas no mesmo dia em quase todos os casos. As maiores "
        "esperaram, em média, três dias por um revisor."
    )
    left.heading("4. Conclusão")
    left.text(
        "Equipes pequenas revisam com frequência e sem processos pesados. Dividir as alterações foi a prática "
        "que mais reduziu o tempo de espera."
    )
    right = _Column(p2, right_x, end + 26.0, col_w)
    right.text(
        "Os defeitos mais citados foram casos extremos sem tratamento e nomes pouco claros. Problemas de "
        "desempenho quase não apareceram nos comentários."
    )
    right.text(
        "As pessoas entrevistadas valorizam mais o aprendizado do que os defeitos encontrados, sobretudo as "
        "que entraram na equipe há menos de um ano."
    )
    right.heading("Referências")
    draw_references(
        p2,
        [
            ("[1]", [Run("A. Bacchelli e C. Bird. Expectativas e resultados da revisão de código. 2013.", size=9.0)]),
            ("[2]", [Run("P. Rigby e M. Storey. Revisão aberta em projetos de software livre. 2011.", size=9.0)]),
        ],
        x0=right_x,
        y=right.y,
        width=col_w,
    )
    return doc, None


# ---------------------------------------------------------------------------
# Entrypoint
# ---------------------------------------------------------------------------


GENERATORS = [
    ("en-two-column.pdf", build_en_two_column),
    ("pt-one-column.pdf", build_pt_one_column),
    ("en-figures.pdf", build_en_figures),
    ("pt-figures-two-column.pdf", build_pt_figures_two_column),
    ("en-centered-math.pdf", build_en_centered_math),
    ("en-tables.pdf", build_en_tables),
    ("pt-tables-two-column.pdf", build_pt_tables_two_column),
]


def generate_all() -> list[tuple[Path, int, str]]:
    results = []
    for filename, builder in GENERATORS:
        doc, metadata = builder()
        try:
            results.append(write_pdf(doc, filename, metadata))
        finally:
            doc.close()
    return results


def main() -> None:
    for path, nbytes, digest in generate_all():
        with pymupdf.open(path) as doc:
            pages = len(doc)
        print(f"{path.name:28s}  {pages}p  {nbytes:6d} B  sha256={digest[:12]}")


if __name__ == "__main__":
    main()
