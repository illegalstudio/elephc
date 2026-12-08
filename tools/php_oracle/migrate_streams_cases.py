#!/usr/bin/env python3
"""Generate the Rust php-src stream corpus from a differential PHPT run.

The input is the JSON written by ``scratchpad/phpt/run2.py`` (or ``run3.py``) and the
frozen php-src checkout. For every case whose status is selected, the ``--FILE--``
source and its ``--EXPECT--``/``--EXPECTF--`` section become one Rust test in
``tests/codegen/streams_php_src_cases.rs``. Files the fixture references are copied
next to the generated ``test.php`` under ``tests/php_src/streams/<case>/``.

Usage:
  python3 tools/php_oracle/migrate_streams_cases.py \
      --corpus scratchpad/php-8.5.6/php-src-php-8.5.6 \
      --results scratchpad/phpt/r_streams.json \
      --status SAME \
      ext/standard/tests/streams ext/standard/tests/filters
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import pathlib
import re
import shutil
import sys

SECTION = re.compile(r"^--([A-Z_]+)--$", re.M)
UNSUPPORTED = ("ARGS", "STDIN", "POST", "POST_RAW", "GET", "COOKIE", "CGI", "ENV",
               "PHPDBG", "FILE_EXTERNAL", "REDIRECTTEST", "CAPTURE_STDIO")
# Cases whose output depends on the machine php-src CI ran them on. The differential runner
# compared only the two LOCAL sides (which agree with each other whatever the host), so these
# pass there but can never replay against the frozen corpus expectation elsewhere. They stay
# out of the committed corpus and the manifest records why.
ENV_DEPENDENT_CASES = {
    "ext/standard/tests/file/001.phpt": "readdir() order follows the host directory layout",
    "ext/standard/tests/file/bug24482.phpt": "glob() lists the host filesystem itself",
    "ext/standard/tests/file/bug43248.phpt": "realpath() reaches the corpus sibling directory the temp fixture tree cannot recreate",
    "ext/standard/tests/file/bug74357.phpt": "lchown() to uid 1000 needs root; CI ran as root",
    "ext/standard/tests/file/copy_variation5.phpt": (
        "case-variant copy()/unlink() names collide on a case-insensitive filesystem (macOS APFS)"
    ),
    "ext/standard/tests/file/proc_open01.phpt": (
        "spawns the php interpreter named by TEST_PHP_EXECUTABLE_ESCAPED, which a compiled binary does not provide"
    ),
}
REFERENCED = re.compile(
    r"""(?:__DIR__|dirname\(\s*__FILE__\s*\)|\$file_path)\s*\.\s*["']/?([^"']+)["']"""
)
LITERAL_FILE = re.compile(r"""["']([A-Za-z0-9_.\-/]+\.(?:inc|dat|txt|bin|gz|bz2|zip|phar|png|jpg|gif|xml|csv))["']""")


def sections(text: str) -> dict[str, str]:
    """Split a PHPT file into its named sections."""
    out: dict[str, str] = {}
    marks = list(SECTION.finditer(text))
    for index, mark in enumerate(marks):
        end = marks[index + 1].start() if index + 1 < len(marks) else len(text)
        out[mark.group(1)] = text[mark.end():end].lstrip("\n")
    return out


def raw_literal(text: str) -> str:
    """Return a Rust raw string literal that safely carries ``text``."""
    hashes = 1
    while f'"{"#" * hashes}' in text:
        hashes += 1
    marker = "#" * hashes
    return f'r{marker}"{text}"{marker}'


def test_name(area: str, path: pathlib.Path) -> str:
    """Build a unique, readable test function name for one PHPT.

    The generated test functions are compiled Rust, so the name is lowercased:
    PHPT stems such as `DirectoryClass_cannot_serialize` otherwise trip
    `non_snake_case` warnings in the generated suite.
    """
    area_part = re.sub(r"[^A-Za-z0-9]+", "_", area).strip("_").lower()
    name_part = re.sub(r"[^A-Za-z0-9]+", "_", path.stem).strip("_").lower()
    return f"test_php_src_streams_{area_part}_{name_part}"


def case_slug(area: str, path: pathlib.Path) -> str:
    """Build the corpus asset directory name for one PHPT."""
    digest = hashlib.sha256(str(path).encode()).hexdigest()[:8]
    area_part = re.sub(r"[^A-Za-z0-9]+", "_", area).strip("_")
    return f"{area_part}__{path.stem}__{digest}"


def expected_section(parts: dict[str, str]) -> tuple[str, str] | None:
    """Return the expectation text and its kind (``exact`` or ``format``)."""
    if "EXPECTF" in parts:
        return parts["EXPECTF"], "format"
    if "EXPECT" in parts:
        return parts["EXPECT"], "exact"
    return None


def ini_pairs(parts: dict[str, str]) -> list[tuple[str, str]]:
    """Return the PHPT ``--INI--`` directives with PHP's quote stripping."""
    pairs: list[tuple[str, str]] = []
    for raw in parts.get("INI", "").splitlines():
        line = raw.strip()
        if not line or line.startswith(";") or "=" not in line:
            continue
        name, value = line.split("=", 1)
        value = value.strip()
        if len(value) >= 2 and value[0] == value[-1] and value[0] in "\"'":
            value = value[1:-1]
        pairs.append((name.strip(), value))
    return pairs


def ini_slice(pairs: list[tuple[str, str]]) -> str:
    """Render one Rust slice of PHPT INI overrides."""
    inner = ", ".join(
        f"({raw_literal(name)}, {raw_literal(value)})" for name, value in pairs
    )
    return f"&[{inner}]"


def referenced_assets(source: str, directory: pathlib.Path) -> list[str]:
    """Return the files of ``directory`` the fixture names, in first-seen order."""
    names: list[str] = []
    for match in REFERENCED.finditer(source):
        names.append(match.group(1))
    for match in LITERAL_FILE.finditer(source):
        names.append(match.group(1))
    ordered: list[str] = []
    for name in names:
        name = name.lstrip("/")
        candidate = directory / name
        try:
            is_file = candidate.is_file()
        except OSError:
            # A string literal can be longer than the filesystem's name limit; it cannot
            # name a fixture asset, so it is not one.
            continue
        if is_file and name not in ordered:
            ordered.append(name)
    return ordered


def copy_assets(files: list[str], directory: pathlib.Path, target: pathlib.Path) -> None:
    """Copy each referenced asset, following references made by included helpers."""
    pending = list(files)
    copied: set[str] = set()
    while pending:
        name = pending.pop()
        if name in copied:
            continue
        copied.add(name)
        source = directory / name
        if not name or source.is_dir() or not source.is_file():
            continue
        destination = target / name
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, destination)
        if source.suffix in (".inc", ".php"):
            text = source.read_text(errors="replace")
            for match in REFERENCED.finditer(text):
                pending.append(match.group(1).lstrip("/"))
            for match in LITERAL_FILE.finditer(text):
                pending.append(match.group(1).lstrip("/"))


def copy_asset_file(
    directory: pathlib.Path, source: pathlib.Path, relative: str, target: pathlib.Path
) -> None:
    """Copies one fixture asset under its repo-relative name, chasing include chains.

    The relative name keeps subdirectory structure (`data/test.txt.gz` reaches the fixture
    through `__DIR__ . '/data/test.txt.gz'`), and `.inc`/`.php` assets pull in the files
    they themselves reference so corpus fixtures never miss a payload.
    """
    relative_posix = relative.replace(os.sep, "/")
    if source.suffix == ".phpt":
        # The fixture's own PHP source is embedded in the generated test; sibling PHPT
        # files are measurement inputs, never runtime assets, so they stay out of the
        # committed corpus.
        return
    destination = target / relative_posix
    if destination.exists():
        return
    destination.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(source, destination)
    if source.suffix in (".inc", ".php"):
        text = source.read_text(errors="replace")
        for match in REFERENCED.finditer(text):
            name = match.group(1).lstrip("/")
            nested = directory / name
            if nested.is_file():
                copy_asset_file(directory, nested, name, target)
        for match in LITERAL_FILE.finditer(text):
            name = match.group(1)
            nested = directory / name
            if nested.is_file():
                copy_asset_file(directory, nested, name, target)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--corpus", required=True, type=pathlib.Path)
    parser.add_argument("--results", required=True, type=pathlib.Path)
    parser.add_argument("--status", default="SAME")
    parser.add_argument("--cases", type=pathlib.Path,
                        default=pathlib.Path("tests/codegen/streams_php_src_cases.rs"))
    parser.add_argument("--assets", type=pathlib.Path,
                        default=pathlib.Path("tests/php_src/streams"))
    parser.add_argument("--manifest", type=pathlib.Path,
                        default=pathlib.Path("tests/php_src/streams/manifest.json"))
    parser.add_argument("--limit", type=int, default=None)
    parser.add_argument("dirs", nargs="+")
    args = parser.parse_args()

    results = json.loads(args.results.read_text())["results"]
    selected: list[tuple[str, pathlib.Path, dict[str, str]]] = []
    skipped: list[dict[str, str]] = []
    for relative in sorted(results):
        if not any(relative.startswith(directory + "/") for directory in args.dirs):
            continue
        record = results[relative]
        if record["status"] != args.status:
            continue
        environment_reason = ENV_DEPENDENT_CASES.get(relative)
        if environment_reason is not None:
            skipped.append({"case": relative, "reason": f"environment-dependent output ({environment_reason})"})
            continue
        path = args.corpus / relative
        parts = sections(path.read_text(errors="replace"))
        area = relative.rsplit("/", 1)[0]
        if "FILE" not in parts:
            skipped.append({"case": relative, "reason": "no --FILE--"})
            continue
        unsupported = next((section for section in UNSUPPORTED if section in parts), None)
        if unsupported is not None:
            skipped.append({"case": relative, "reason": f"--{unsupported}--"})
            continue
        if any(pattern in parts["FILE"] for pattern in ("opendir(__DIR__", "scandir(__DIR__", "glob(__DIR__")):
            skipped.append({"case": relative, "reason": "lists __DIR__ (harness artifacts change the listing)"})
            continue
        expected = expected_section(parts)
        if expected is None:
            skipped.append({"case": relative, "reason": "no EXPECT/EXPECTF"})
            continue
        selected.append((relative, path, parts))
    if args.limit is not None:
        selected = selected[: args.limit]

    args.assets.mkdir(parents=True, exist_ok=True)
    cases = [
        "//! Purpose:",
        "//! Inline Rust tests ported from the PHP 8.5.6 stream-related php-src PHPT corpus.",
        "//!",
        "//! Called from:",
        "//! - `cargo test` through `tests/codegen/streams_php_src.rs`.",
        "//!",
        "//! Key details:",
        "//! - Each test carries its PHP source, expected output, and --INI-- overrides inline; these cases are canonical.",
        "//! - Regenerate with `tools/php_oracle/migrate_streams_cases.py` after fixing a case.",
        "",
        "use super::{assert_exact, assert_fatal_format, assert_format, run_case, run_case_with_ini, run_fatal_case};",
        "",
    ]
    manifest: list[dict[str, object]] = []
    used_names: set[str] = set()
    seen_assets: set[str] = set()
    for relative, path, parts in selected:
        area = relative.rsplit("/", 1)[0]
        name = test_name(area, path)
        suffix = 2
        base = name
        while name in used_names:
            name = f"{base}_{suffix}"
            suffix += 1
        used_names.add(name)
        slug = case_slug(area, path)
        if slug not in seen_assets:
            # Copy every sibling asset like the differential runner does, not just the
            # references parsed out of the fixture: unquoted `include file.inc` forms,
            # `data/` payload directories and extra corpus files that shape behavior (dir
            # listings, gz fixtures) only surface through the runner's whole-directory copy.
            for entry in path.parent.iterdir():
                if entry.name == path.name or not entry.is_dir() and entry.suffix == ".phpt":
                    continue
                if entry.is_file() and entry.suffix != ".phpt" and entry.stat().st_size < 1 << 20:
                    copy_asset_file(path.parent, entry, entry.name, args.assets / slug)
                elif entry.is_dir():
                    for sub in entry.rglob("*"):
                        if sub.is_file() and sub.suffix != ".phpt" and sub.stat().st_size < 1 << 20:
                            copy_asset_file(path.parent, sub, str(sub.relative_to(path.parent)), args.assets / slug)
            seen_assets.add(slug)
        expected, kind = expected_section(parts)
        fatal = expected.lstrip().startswith("Fatal error:") or "\nFatal error: Uncaught" in expected
        ini = ini_pairs(parts)
        cases.append(f"/// Replays the php-src `{relative}` case.")
        cases.append("#[test]")
        cases.append(f"fn {name}() {{")
        if fatal:
            run_fn = "run_fatal_case_with_ini" if ini else "run_fatal_case"
        else:
            run_fn = "run_case_with_ini" if ini else "run_case"
        call = (
            f"{run_fn}({raw_literal(slug)}, {raw_literal(path.stem + '.php')}, "
            f"{raw_literal(parts['FILE'])}, {ini_slice(ini)})"
            if ini
            else f"{run_fn}({raw_literal(slug)}, {raw_literal(path.stem + '.php')}, {raw_literal(parts['FILE'])})"
        )
        cases.append(f"    let out = {call};")
        if fatal:
            cases.append(f"    assert_fatal_format(&out, {raw_literal(expected)});")
        elif kind == "format":
            cases.append(f"    assert_format(&out, {raw_literal(expected)});")
        else:
            cases.append(f"    assert_exact(&out, {raw_literal(expected)});")
        cases.append("}")
        cases.append("")
        manifest.append({
            "case": relative,
            "test": name,
            "assets": slug,
            "expectation": kind,
            "fatal": fatal,
            "status": args.status,
        })

    args.cases.write_text("\n".join(cases) + "\n")
    args.manifest.write_text(json.dumps({
        "generator": "tools/php_oracle/migrate_streams_cases.py",
        "corpus": str(args.corpus),
        "status": args.status,
        "cases": manifest,
        "skipped": skipped,
    }, indent=1, sort_keys=True) + "\n")
    print(f"wrote {len(manifest)} cases to {args.cases}")
    print(f"wrote {len(skipped)} skip records to {args.manifest}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
