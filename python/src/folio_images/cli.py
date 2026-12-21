"""Command-line entry point. Prints one JSON report (schema 1) to stdout."""

import argparse
import json
import sys

from . import SCHEMA_VERSION


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="folio-images")
    parser.add_argument("pdf")
    parser.add_argument("--out", required=True, help="assets directory to write images into")
    parser.add_argument("--min-size", type=float, default=48.0, help="ignore figures smaller than this (points)")
    parser.add_argument("--dpi", type=int, default=200, help="render resolution for vector figures")
    args = parser.parse_args(argv)
    # TODO(images workstream): real extraction.
    json.dump({"schema": SCHEMA_VERSION, "figures": [], "warnings": []}, sys.stdout)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
