"""Command-line entry point. Prints one JSON report (schema 1) to stdout.

Non-fatal issues are recorded in `warnings`; only an unreadable PDF exits
non-zero (with a message on stderr).
"""

from __future__ import annotations

import argparse
import sys

from . import UnreadablePdfError, extract_figures


def _build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="folio-images")
    parser.add_argument("pdf", help="path to input PDF file")
    parser.add_argument("--out", required=True, help="assets directory to write images into")
    parser.add_argument(
        "--min-size",
        type=float,
        default=48.0,
        help="ignore figures smaller than this on either side (points)",
    )
    parser.add_argument(
        "--dpi",
        type=int,
        default=200,
        help="render resolution for vector figures",
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = _build_parser()
    args = parser.parse_args(argv)

    if args.min_size < 0:
        print("folio-images: --min-size must be non-negative", file=sys.stderr)
        return 2
    if args.dpi <= 0:
        print("folio-images: --dpi must be positive", file=sys.stderr)
        return 2

    try:
        report = extract_figures(args.pdf, args.out, min_size=args.min_size, dpi=args.dpi)
    except UnreadablePdfError as exc:
        print(f"folio-images: {exc}", file=sys.stderr)
        return 1
    except Exception as exc:
        print(f"folio-images: unexpected error: {exc}", file=sys.stderr)
        return 1

    sys.stdout.write(report.to_json() + "\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
