#!/usr/bin/env python3
"""Derive the native runtime's compact UTF-8 case tables from mbstring's Unicode tables.

The compiler emits these tables into programs whose case mapping runs in the native runtime
instead of the mbstring bridge. They are derived data: `generate_unicode.py` owns the source
tables, and this script only repacks them, so run it after regenerating those.
"""

import argparse
from pathlib import Path
import struct
import sys


ROOT = Path(__file__).resolve().parents[2]
SOURCE = ROOT / "crates/elephc-mbstring/src/unicode/data"
OUTPUT = ROOT / "crates/elephc-codegen-support/src/runtime/data/mb_case"
CASE_TABLES = ("upper", "lower", "title", "fold")
PROPERTY_TABLES = ("cased", "case_ignorable")
SPECIAL = 0x80000000


def case_table(raw):
    """Pack 24-byte mbstring case records as 8-byte records plus a side table.

    A record is `source, value`. `value` is the simple mapping, or `SPECIAL | index` when the
    full mapping differs from it; side record `index` is `simple, out0, out1, out2`, where a
    zero output is absent. The table starts with its record count and a zero word.
    """
    records, special = [], []
    for offset in range(0, len(raw), 24):
        code, simple, count, *full = struct.unpack_from("<6I", raw, offset)
        full = full[:count]
        assert 1 <= count <= 3 and all(full) and simple < SPECIAL
        if full == [simple]:
            records.append(struct.pack("<II", code, simple))
        else:
            records.append(struct.pack("<II", code, SPECIAL | len(special)))
            special.append(struct.pack("<4I", simple, *full, *([0] * (3 - count))))
    return struct.pack("<II", len(records), 0) + b"".join(records) + b"".join(special)


def property_table(raw):
    """Prefix mbstring's inclusive `start, end` ranges with their count and a zero word."""
    assert len(raw) % 8 == 0
    return struct.pack("<II", len(raw) // 8, 0) + raw


def tables():
    """Return every runtime table by file name."""
    packed = {name: case_table((SOURCE / f"{name}.bin").read_bytes()) for name in CASE_TABLES}
    packed.update(
        (name, property_table((SOURCE / f"{name}.bin").read_bytes()))
        for name in PROPERTY_TABLES
    )
    return {f"{name}.bin": data for name, data in packed.items()}


def main():
    """Write the tables, or with `--check` report the ones that are out of date."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="fail when a table is stale")
    check = parser.parse_args().check
    stale = []
    OUTPUT.mkdir(parents=True, exist_ok=True)
    for name, data in tables().items():
        path = OUTPUT / name
        if check:
            if not path.exists() or path.read_bytes() != data:
                stale.append(name)
        else:
            path.write_bytes(data)
    if stale:
        sys.exit(f"stale runtime case tables: {', '.join(stale)}; rerun without --check")


if __name__ == "__main__":
    main()
