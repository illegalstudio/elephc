#!/usr/bin/env python3
"""Trim a nextest config to the binaries a specialized archive actually builds."""

import argparse
from pathlib import Path
import re


# The test binaries each specialized archive builds. Nextest validates every
# `binary(...)`/`binary_id(...)` operand in an override against the built binaries, so an
# override aimed at a binary outside the archive makes the whole config unparseable.
ARCHIVE_BINARIES = {
    "pdo": {"elephc", "elephc_pdo", "codegen_tests_ext"},
    "curl": {
        "elephc",
        "elephc_builtin_contract",
        "elephc_magician",
        "elephc_reference",
        "integration",
    },
    "release-frame": {"elephc"},
    # Historical config used by the focused variant tests; no binary filtering.
    "tools": None,
}

INCLUDE = re.compile(r'^\[\[profile\.ci\.archive\.include\]\]\n.*?(?=^\[|\Z)', re.M | re.S)
OVERRIDE = re.compile(
    r'^\[\[profile\.(?:default|ci)\.overrides\]\]\n.*?(?=^\[|\Z)', re.M | re.S
)
FILTER = re.compile(r"^filter\s*=\s*'([^']*)'\s*$", re.M)
BINARY = re.compile(r"\bbinary\(([^()]*)\)")
BINARY_ID = re.compile(r"\bbinary_id\(([^()]*)\)")


def _operand_matches(operand, allowed):
    """Report whether one binary matcher names a binary the archive contains."""
    operand = operand.strip()
    if operand.startswith("/") and operand.endswith("/"):
        try:
            pattern = re.compile(operand[1:-1])
        except re.error:
            return False
        return any(pattern.search(name) for name in allowed)
    # `binary_id(package::binary)` identifies the binary after the package prefix.
    return operand.rsplit("::", 1)[-1] in allowed


def _override_allowed(block, allowed):
    """Keep overrides whose binary matchers all resolve inside the archive."""
    if allowed is None:
        return True
    match = FILTER.search(block)
    if match is None:
        return True
    operands = BINARY.findall(match.group(1)) + BINARY_ID.findall(match.group(1))
    return all(_operand_matches(operand, allowed) for operand in operands)


def configure(text, variant):
    """Return the nextest config trimmed for one specialized archive."""
    if variant not in ARCHIVE_BINARIES:
        raise ValueError(f"Unknown archive configuration: {variant}")
    if variant == "pdo":
        def keep_include(match):
            block = match[0]
            return "" if 'path = "debug/elephc-oniguruma"' in block else block

        text = INCLUDE.sub(keep_include, text)
    elif variant in ("curl", "release-frame", "tools"):
        text = INCLUDE.sub("", text)
    allowed = ARCHIVE_BINARIES[variant]
    if allowed is not None:
        text = OVERRIDE.sub(
            lambda match: match[0] if _override_allowed(match[0], allowed) else "",
            text,
        )
    return text


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("variant", choices=tuple(ARCHIVE_BINARIES))
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    args.destination.write_text(configure(Path(".config/nextest.toml").read_text(), args.variant))


if __name__ == "__main__":
    main()
