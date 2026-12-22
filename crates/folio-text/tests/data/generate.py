#!/usr/bin/env python3
"""Generate deterministic test PDF fixtures for `folio-text`.

Run from the repository root with:
    uv run --project python python crates/folio-text/tests/data/generate.py
"""

from __future__ import annotations

from pathlib import Path
import pymupdf

OUT_DIR = Path(__file__).resolve().parent

LIBERATION_DIR = Path("/usr/share/fonts/liberation")


def find_font(filename: str) -> str | None:
    path = LIBERATION_DIR / filename
    return str(path) if path.is_file() else None


def build_styles_and_unicode(out_path: Path) -> None:
    doc = pymupdf.open()
    doc.set_metadata(
        {
            "title": "Ação e Análise: Folio Test Article",
            "author": "João Silva; Maria Conceição",
            "subject": "Text extraction & typography",
            "keywords": "PDF, Rust, acadêmico, tipografia",
            "creator": "folio-text test generator",
            "producer": "PyMuPDF",
            "creationDate": "D:20261221103000-03'00'",
        }
    )

    # Page 1: Letter (612 x 792)
    p1 = doc.new_page(width=612, height=792)

    serif_reg = find_font("LiberationSerif-Regular.ttf")
    serif_bold = find_font("LiberationSerif-Bold.ttf")
    serif_ital = find_font("LiberationSerif-Italic.ttf")
    mono_reg = find_font("LiberationMono-Regular.ttf")

    # Heading (18pt bold, dark navy #1A2B3C)
    p1.insert_text(
        (72, 90),
        "Article Heading",
        fontsize=18,
        fontname="hebo",
        color=(0x1A / 255.0, 0x2B / 255.0, 0x3C / 255.0),
    )

    # Mixed styles on one baseline (y = 130)
    y = 130
    x = 72
    segments = [
        ("Normal ", "helv", 11, (0, 0, 0)),
        ("BoldWord ", "hebo", 11, (0, 0, 0)),
        ("ItalicWord ", "heit", 11, (0, 0, 0)),
        ("BoldItalic ", "hebi", 11, (0, 0, 0)),
        ("mono_code", "cour", 11, (0.1, 0.1, 0.1)),
    ]
    for text, fname, fsize, col in segments:
        p1.insert_text((x, y), text, fontsize=fsize, fontname=fname, color=col)
        x += pymupdf.get_text_length(text, fontname=fname, fontsize=fsize)

    # Distinct colors on one line (y = 160)
    p1.insert_text((72, 160), "RedText", fontsize=12, fontname="helv", color=(0.8, 0.0, 0.0))
    p1.insert_text((140, 160), "GreenText", fontsize=12, fontname="helv", color=(0.0, 0.5, 0.25))

    # Superscript footnote marker on same visual line (y = 195 vs y = 191, smaller size)
    p1.insert_text((72, 195), "Claim", fontsize=11, fontname="tiro", color=(0, 0, 0))
    claim_w = pymupdf.get_text_length("Claim", fontname="tiro", fontsize=11)
    p1.insert_text((72 + claim_w + 1, 191), "1", fontsize=7, fontname="tiro", color=(0, 0, 0))

    # Two-column text on the same baseline with a wide gutter (y = 230)
    p1.insert_text((72, 230), "Left column text", fontsize=11, fontname="tiro", color=(0, 0, 0))
    p1.insert_text((320, 230), "Right column text", fontsize=11, fontname="tiro", color=(0, 0, 0))

    # Embedded TrueType fonts (subsetted -> ABCDEF+FontName) for Unicode accents & ligatures
    if serif_reg and serif_bold and serif_ital and mono_reg:
        p1.insert_font(fontname="LSerif", fontfile=serif_reg)
        p1.insert_font(fontname="LSerifB", fontfile=serif_bold)
        p1.insert_font(fontname="LSerifI", fontfile=serif_ital)
        p1.insert_font(fontname="LMono", fontfile=mono_reg)

        p1.insert_text(
            (72, 270),
            "Atenção: não é possível usar ônibus, café, coração, áéíóú, âêô, ãõ, ç.",
            fontsize=11,
            fontname="LSerif",
            color=(0, 0, 0),
        )
        p1.insert_text(
            (72, 300),
            "Negrito Português",
            fontsize=12,
            fontname="LSerifB",
            color=(0, 0, 0),
        )
        p1.insert_text(
            (72, 330),
            "Itálico Científico",
            fontsize=12,
            fontname="LSerifI",
            color=(0, 0, 0),
        )
        p1.insert_text(
            (72, 360),
            "fn main() -> u32",
            fontsize=10,
            fontname="LMono",
            color=(0, 0, 0),
        )
        # Explicit Unicode presentation ligatures: U+FB01 (fi), U+FB02 (fl)
        p1.insert_text(
            (72, 390),
            "\ufb01gure \ufb02ow pro\ufb01le re\ufb02ect",
            fontsize=12,
            fontname="LSerif",
            color=(0, 0, 0),
        )
    else:
        raise RuntimeError(f"Expected Liberation fonts under {LIBERATION_DIR}")

    # Page 2: A4 (595 x 842)
    p2 = doc.new_page(width=595, height=842)
    p2.insert_text((72, 100), "Second Page Title", fontsize=16, fontname="tibo", color=(0, 0, 0))
    p2.insert_text((72, 130), "Body on page two.", fontsize=11, fontname="tiro", color=(0, 0, 0))

    doc.subset_fonts()
    doc.save(out_path, deflate=True, garbage=3)
    doc.close()


def build_crop_and_rotate(out_path: Path) -> None:
    doc = pymupdf.open()

    # Page 1: CropBox offset (50, 100, 550, 700) on 612 x 792 MediaBox -> 500 x 600
    p1 = doc.new_page(width=612, height=792)
    p1.insert_text((100, 200), "InsideCrop", fontsize=12, fontname="helv")
    p1.insert_text((10, 20), "OutsideCrop", fontsize=12, fontname="helv")
    p1.set_cropbox(pymupdf.Rect(50, 100, 550, 700))

    # Page 2: 90-degree clockwise page rotation on 612 x 792 -> normalized 792 x 612.
    # Text is drawn rotated 90° CCW in unrotated space so it reads upright left-to-right
    # once the page's /Rotate 90 is normalized (as in LaTeX `pdflscape` pages).
    # Unrotated (x=180, y=672) maps under /Rotate 90 to visual (x=792-672=120, y=180).
    p2 = doc.new_page(width=612, height=792)
    p2.insert_text((180, 672), "Rotated90", fontsize=14, fontname="helv", rotate=90)
    p2.set_rotation(90)

    # Page 3: 180-degree page rotation on 612 x 792 -> normalized 612 x 792.
    # Unrotated (x=532, y=642) maps under /Rotate 180 to visual (x=612-532=80, y=792-642=150).
    p3 = doc.new_page(width=612, height=792)
    p3.insert_text((532, 642), "Rotated180", fontsize=14, fontname="helv", rotate=180)
    p3.set_rotation(180)

    # Page 4: 270-degree page rotation on 612 x 792 -> normalized 792 x 612.
    # Unrotated (x=432, y=120) maps under /Rotate 270 to visual (x=120, y=612-432=180).
    p4 = doc.new_page(width=612, height=792)
    p4.insert_text((432, 120), "Rotated270", fontsize=14, fontname="helv", rotate=270)
    p4.set_rotation(270)

    doc.save(out_path, deflate=True, garbage=3)
    doc.close()


def build_rules(out_path: Path) -> None:
    """The same underlined word and box on a cropped page in every rotation."""
    doc = pymupdf.open()
    for rotation in (0, 90, 180, 270):
        page = doc.new_page(width=612, height=792)
        page.insert_text((120, 180), "12.5 0.7", fontsize=10, fontname="helv")
        width = pymupdf.get_text_length("12.5 0.7", fontname="helv", fontsize=10)
        # Underline, drawn in three touching pieces.
        for i in range(3):
            x = 120 + width * i / 3
            page.draw_line((x, 183), (x + width / 3, 183), width=0.5)
        # Filled hairline to its right, as LaTeX draws table rules.
        page.draw_rect((200, 170, 200.4, 190), color=None, fill=(0, 0, 0))
        # None of these is a ruling line.
        page.draw_line((300, 170), (400, 190), width=0.5)
        page.draw_line((300, 200), (400, 200), width=0.5, color=(1, 1, 1))
        page.draw_line((300, 220), (302, 220), width=0.5)
        page.draw_line((300, 240), (400, 240), width=12)
        page.draw_rect((300, 260, 400, 300), color=None, fill=(0.9, 0.9, 0.9))
        page.set_cropbox(pymupdf.Rect(50, 100, 550, 700))
        page.set_rotation(rotation)
    doc.save(str(out_path), garbage=4, deflate=True, no_new_id=True)
    doc.close()


def build_mask_rules(out_path: Path) -> None:
    """Rules as Ghostscript writes them for dvips: stretched 1x1 image masks."""
    doc = pymupdf.open()
    page = doc.new_page(width=612, height=792)
    page.insert_text((120, 180), "12.5 0.7", fontsize=10, fontname="helv")
    mask = b"BI /W 1 /H 1 /BPC 1 /IM true /D [1 0] ID \x80 EI Q\n"
    contents = b"q 0 g 200 0 0 0.6 100 600 cm " + mask + b"q 0 g 0.6 0 0 40 150 560 cm " + mask
    # A solid block is not a line.
    contents += b"q 0 g 50 0 0 50 400 400 cm " + mask
    xref = page.get_contents()[0]
    doc.update_stream(xref, doc.xref_stream(xref) + b"\n" + contents)
    doc.save(str(out_path), garbage=4, no_new_id=True)
    doc.close()


def build_clipped_rules(out_path: Path) -> None:
    """Lines that are partly or wholly hidden, stretched pens, and one-pixel images."""
    doc = pymupdf.open()
    page = doc.new_page(width=612, height=792)
    page.insert_text((60, 60), "Clipped", fontsize=10, fontname="helv")
    pixel = lambda gray: b"BI /W 1 /H 1 /BPC 8 /CS /G ID " + gray + b" EI Q\n"  # noqa: E731
    contents = b"0 G 0 g 0.5 w\n"
    # Visible from x = 50 to 100 only.
    contents += b"q 50 650 50 100 re W n 50 700 m 550 700 l S Q\n"
    # Outside its clip.
    contents += b"q 50 650 50 100 re W n 200 700 m 550 700 l S Q\n"
    # After the clips are gone, whole again.
    contents += b"50 600 m 350 600 l S\n"
    # A pen 100 points tall and hardly any wide.
    contents += b"q 100 0 0 0.01 50 500 cm 1 w 0 0 m 0 1 l S 1 w 0 0 m 3 0 l S Q\n"
    # A black line and an invisible white one, both one pixel stretched.
    contents += b"q 200 0 0 0.6 50 450 cm " + pixel(b"\x01")
    contents += b"q 200 0 0 0.6 50 430 cm " + pixel(b"\xff")
    xref = page.get_contents()[0]
    doc.update_stream(xref, doc.xref_stream(xref) + b"\n" + contents)
    doc.save(str(out_path), garbage=4, no_new_id=True)
    doc.close()


def build_colored_table(out_path: Path) -> None:
    """White lines over colors, and colors that end where a row does."""
    doc = pymupdf.open()
    page = doc.new_page(width=612, height=792)
    # A dark header and pale rows, the way layout programs color a table.
    page.draw_rect((100, 100, 400, 130), color=None, fill=(0.1, 0.2, 0.5))
    page.draw_rect((100, 130, 400, 190), color=None, fill=(0.9, 0.9, 0.95))
    for x in (200, 300):
        page.draw_line((x, 100), (x, 190), width=0.5, color=(1, 1, 1))
    page.draw_line((100, 160), (400, 160), width=0.5, color=(1, 1, 1))
    # White on white, and the edges of a colored box without columns.
    page.draw_line((100, 300), (400, 300), width=0.5, color=(1, 1, 1))
    page.draw_rect((100, 400, 400, 450), color=None, fill=(0.8, 0.9, 0.8))
    # Only the soft hyphen at the end of a line means something.
    # The built-in fonts write it as an ordinary one.
    page.insert_font(fontname="LSerif", fontfile=find_font("LiberationSerif-Regular.ttf"))
    page.insert_text((100, 500), "auto\xadmatic informa\xad", fontsize=10, fontname="LSerif")
    doc.subset_fonts()
    doc.save(str(out_path), garbage=4, deflate=True, no_new_id=True)
    doc.close()


def build_font_descriptor_flags(out_path: Path) -> None:
    """Build a minimal PDF whose font names carry no style hints so only
    the PDF FontDescriptor (/Flags and /FontWeight) determines style."""
    objects: list[bytes] = []

    def add_obj(body: bytes) -> int:
        objects.append(body)
        return len(objects)

    # 1: Catalog, 2: Pages, 3: Page (placeholders patched below)
    # 4..7: FontDescriptors, 8..11: Font dicts, 12: Content stream
    fd_weight_bold = add_obj(
        b"<< /Type /FontDescriptor /FontName /CustomAlpha /Flags 32 /FontWeight 700 "
        b"/FontBBox [0 -200 1000 900] /ItalicAngle 0 /Ascent 800 /Descent -200 /CapHeight 700 /StemV 120 >>"
    )
    fd_force_bold = add_obj(
        b"<< /Type /FontDescriptor /FontName /CustomBeta /Flags 262176 /FontWeight 400 "
        b"/FontBBox [0 -200 1000 900] /ItalicAngle 0 /Ascent 800 /Descent -200 /CapHeight 700 /StemV 120 >>"
    )
    fd_italic = add_obj(
        b"<< /Type /FontDescriptor /FontName /CustomGamma /Flags 96 /FontWeight 400 "
        b"/FontBBox [0 -200 1000 900] /ItalicAngle -12 /Ascent 800 /Descent -200 /CapHeight 700 /StemV 80 >>"
    )
    fd_mono = add_obj(
        b"<< /Type /FontDescriptor /FontName /CustomDelta /Flags 33 /FontWeight 400 "
        b"/FontBBox [0 -200 1000 900] /ItalicAngle 0 /Ascent 800 /Descent -200 /CapHeight 700 /StemV 80 >>"
    )

    f1 = add_obj(
        f"<< /Type /Font /Subtype /Type1 /BaseFont /CustomAlpha /FontDescriptor {fd_weight_bold} 0 R >>".encode()
    )
    f2 = add_obj(
        f"<< /Type /Font /Subtype /Type1 /BaseFont /CustomBeta /FontDescriptor {fd_force_bold} 0 R >>".encode()
    )
    f3 = add_obj(
        f"<< /Type /Font /Subtype /Type1 /BaseFont /CustomGamma /FontDescriptor {fd_italic} 0 R >>".encode()
    )
    f4 = add_obj(
        f"<< /Type /Font /Subtype /Type1 /BaseFont /CustomDelta /FontDescriptor {fd_mono} 0 R >>".encode()
    )

    stream = (
        b"BT\n"
        b"/F1 12 Tf 72 700 Td (WeightBold) Tj\n"
        b"/F2 12 Tf 0 -24 Td (ForceBold) Tj\n"
        b"/F3 12 Tf 0 -24 Td (FlagItalic) Tj\n"
        b"/F4 12 Tf 0 -24 Td (FlagMono) Tj\n"
        b"ET\n"
        b"BT\n"
        b"2 0 0 2 72 580 Tm /F1 10 Tf (Scaled20pt) Tj\n"
        b"ET\n"
    )
    content = add_obj(
        f"<< /Length {len(stream)} >>\nstream\n".encode() + stream + b"endstream"
    )

    # Reserve page, pages, catalog at the end
    page_num = len(objects) + 1
    pages_num = len(objects) + 2
    catalog_num = len(objects) + 3

    add_obj(
        f"<< /Type /Page /Parent {pages_num} 0 R /MediaBox [0 0 612 792] "
        f"/Resources << /Font << /F1 {f1} 0 R /F2 {f2} 0 R /F3 {f3} 0 R /F4 {f4} 0 R >> >> "
        f"/Contents {content} 0 R >>".encode()
    )
    add_obj(f"<< /Type /Pages /Kids [{page_num} 0 R] /Count 1 >>".encode())
    add_obj(f"<< /Type /Catalog /Pages {pages_num} 0 R >>".encode())

    buf = bytearray(b"%PDF-1.4\n")
    offsets = [0]
    for idx, body in enumerate(objects, start=1):
        offsets.append(len(buf))
        buf.extend(f"{idx} 0 obj\n".encode())
        buf.extend(body)
        buf.extend(b"\nendobj\n")

    xref_pos = len(buf)
    buf.extend(f"xref\n0 {len(objects) + 1}\n".encode())
    buf.extend(b"0000000000 65535 f \n")
    for off in offsets[1:]:
        buf.extend(f"{off:010d} 00000 n \n".encode())
    buf.extend(
        f"trailer\n<< /Size {len(objects) + 1} /Root {catalog_num} 0 R >>\n"
        f"startxref\n{xref_pos}\n%%EOF\n".encode()
    )
    out_path.write_bytes(buf)


def build_encrypted_pdfs(empty_user_path: Path, locked_path: Path) -> None:
    # Owner-password-only (empty user password): must open cleanly
    doc = pymupdf.open()
    page = doc.new_page(width=400, height=200)
    page.insert_text((40, 80), "Readable with empty user password", fontsize=12, fontname="helv")
    doc.save(
        empty_user_path,
        encryption=pymupdf.PDF_ENCRYPT_AES_256,
        owner_pw="owner-secret",
        user_pw="",
        permissions=pymupdf.PDF_PERM_ACCESSIBILITY,
    )
    doc.close()

    # Non-empty user password: must return TextError::Encrypted
    doc = pymupdf.open()
    page = doc.new_page(width=400, height=200)
    page.insert_text((40, 80), "Secret content", fontsize=12, fontname="helv")
    doc.save(
        locked_path,
        encryption=pymupdf.PDF_ENCRYPT_AES_256,
        owner_pw="owner-secret",
        user_pw="user-secret",
    )
    doc.close()


def build_malformed(malformed_path: Path, damaged_path: Path) -> None:
    malformed_path.write_bytes(b"not a pdf at all \x00\xff\xfe\x89PNG\r\n")
    damaged_path.write_bytes(
        b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog /Pages 999 0 R >>\nendobj\n"
        b"corrupted xref and truncated stream\x00\xff\xfe"
    )


def main() -> None:
    build_styles_and_unicode(OUT_DIR / "styles_and_unicode.pdf")
    build_crop_and_rotate(OUT_DIR / "crop_and_rotate.pdf")
    build_rules(OUT_DIR / "rules.pdf")
    build_mask_rules(OUT_DIR / "mask_rules.pdf")
    build_clipped_rules(OUT_DIR / "clipped_rules.pdf")
    build_colored_table(OUT_DIR / "colored_table.pdf")
    build_font_descriptor_flags(OUT_DIR / "font_descriptor_flags.pdf")
    build_encrypted_pdfs(
        OUT_DIR / "encrypted_empty_user.pdf",
        OUT_DIR / "encrypted_locked.pdf",
    )
    build_malformed(OUT_DIR / "malformed.pdf", OUT_DIR / "damaged_xref.pdf")
    print("Generated test fixtures in", OUT_DIR)


if __name__ == "__main__":
    main()
