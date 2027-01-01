#!/usr/bin/env python3
"""Strip comments and test modules from the compiler sources before they are packaged.

crates.io accepts packages of at most 10 MiB compressed. The compiler's sources carry a comment
on almost every line and hundreds of unit-test modules; the published crate needs neither, so
the release removes them from its throwaway checkout right before `cargo publish`:

  * every comment in `build.rs` and in the Rust files under `src/`, doc comments included,
    except the doc comments of the public API (`src/lib.rs` and `src/api/`), which docs.rs shows;
  * every `#[cfg(test)]` module: an inline module is cut out of its file, and the file of an
    out-of-line module is deleted together with the files of its own submodules.

A removed span is replaced by its line breaks, so every remaining line keeps its number and a
panic location reported by the published compiler points at the same line of the tagged sources.
`tests/package_strip_tests.rs` checks that the token stream of every file is unchanged apart
from those removals.

Usage:
    strip_package_sources.py [--root DIR]               rewrite DIR in place
    strip_package_sources.py [--root DIR] --output OUT  write the stripped files under OUT
"""

from __future__ import annotations

import argparse
import bisect
import re
import sys
from dataclasses import dataclass, field
from pathlib import Path, PurePosixPath

# Files whose doc comments are published on docs.rs; everything else is `#[doc(hidden)]`.
DOC_ROOTS = ("src/lib.rs", "src/api/")
# The crate roots: the library and the `elephc` binary.
CRATE_ROOTS = ("src/lib.rs", "src/main.rs")

TOKEN = re.compile(
    r"""
    (?P<ws>\s+)
  | (?P<line>//[^\n]*)
  | (?P<block>/\*)
  | (?P<raw>(?:br|cr|r)(?P<hashes>\#*)")
  | (?P<str>[bc]?"(?:[^"\\]|\\.)*")
  | (?P<char>b?'(?:[^'\\\n]|\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F_]*\}|.))')
  | (?P<rawident>r\#\w+)
  | (?P<lifetime>'\w+)
  | (?P<ident>\w+)
  | (?P<punct>.)
    """,
    re.VERBOSE | re.DOTALL,
)


@dataclass
class Token:
    """One lexical token: `kind` is a TOKEN group name, `text` its source text."""

    kind: str
    start: int
    end: int
    text: str


@dataclass
class Comment:
    """A comment span; `doc` marks `///`, `//!`, `/** */` and `/*! */` comments."""

    start: int
    end: int
    doc: bool


@dataclass
class ModDecl:
    """An out-of-line `mod name;` declaration found in a file."""

    name: str
    path: str | None
    inline: list[str]
    test: bool


@dataclass
class Scan:
    """What one file contains: its comments, its module declarations and its test modules."""

    comments: list[Comment] = field(default_factory=list)
    decls: list[ModDecl] = field(default_factory=list)
    test_spans: list[tuple[int, int]] = field(default_factory=list)


def is_doc_comment(text: str) -> bool:
    """Whether a comment is a doc comment by Rust's rules (`////` and `/***` are not)."""
    if text.startswith("//"):
        return text.startswith("//!") or (text.startswith("///") and not text.startswith("////"))
    return text.startswith("/*!") or (text.startswith("/**") and not text.startswith("/***") and text != "/**/")


def block_comment_end(src: str, start: int) -> int:
    """The end of the nested block comment that opens at `start`."""
    depth, i = 1, start + 2
    while depth:
        close = src.find("*/", i)
        if close < 0:
            raise ValueError(f"unterminated block comment at offset {start}")
        open_ = src.find("/*", i, close)
        if open_ >= 0:
            depth += 1
            i = open_ + 2
        else:
            depth -= 1
            i = close + 2
    return i


def tokenize(src: str) -> tuple[list[Token], list[Comment]]:
    """Split `src` into significant tokens and comments, skipping whitespace."""
    tokens: list[Token] = []
    comments: list[Comment] = []
    i, n = 0, len(src)
    while i < n:
        match = TOKEN.match(src, i)
        kind = match.lastgroup
        if kind == "block":
            end = block_comment_end(src, i)
            comments.append(Comment(i, end, is_doc_comment(src[i:end])))
        elif kind == "raw":
            close = src.find('"' + match.group("hashes"), match.end())
            if close < 0:
                raise ValueError(f"unterminated raw string at offset {i}")
            end = close + 1 + len(match.group("hashes"))
            tokens.append(Token("str", i, end, src[i:end]))
        elif kind == "hashes":
            raise AssertionError("unreachable")
        else:
            end = match.end()
            if kind == "line":
                comments.append(Comment(i, end, is_doc_comment(match.group())))
            elif kind != "ws":
                tokens.append(Token(kind, i, end, match.group()))
        i = end
    return tokens, comments


def closing(tokens: list[Token], index: int) -> int:
    """The index of the delimiter that closes the one at `index`."""
    pairs = {"(": ")", "[": "]", "{": "}"}
    opener, depth = tokens[index].text, 0
    for j in range(index, len(tokens)):
        text = tokens[j].text
        if tokens[j].kind != "punct":
            continue
        if text == opener:
            depth += 1
        elif text == pairs[opener]:
            depth -= 1
            if depth == 0:
                return j
    raise ValueError(f"unbalanced '{opener}' at offset {tokens[index].start}")


def outer_attribute(tokens: list[Token], i: int) -> int | None:
    """The index past the outer attribute `#[...]` starting at `i`, or None."""
    if i + 1 < len(tokens) and tokens[i].text == "#" and tokens[i + 1].text == "[" and tokens[i + 1].kind == "punct":
        return closing(tokens, i + 1) + 1
    return None


def literal_value(token: Token) -> str:
    """The value of a plain or raw string literal token."""
    text = token.text
    if text.startswith("r"):
        hashes = len(text) - len(text.lstrip("r#")) - 1
        return text[2 + hashes : -1 - hashes]
    return text[1:-1].encode().decode("unicode_escape")


def scan(src: str) -> Scan:
    """Find the comments, the out-of-line module declarations and the test modules of a file."""
    tokens, comments = tokenize(src)
    result = Scan(comments=comments)
    comment_starts = [comment.start for comment in comments]
    # Brace stack: (inline module name, or None for any other block; inside a test module).
    stack: list[tuple[str | None, bool]] = []
    i, n = 0, len(tokens)
    while i < n:
        start = i
        attrs: list[tuple[int, int]] = []
        while (end := outer_attribute(tokens, i)) is not None:
            attrs.append((i + 2, end - 1))
            i = end
        j = i
        if j < n and tokens[j].text == "pub":
            j += 1
            if j < n and tokens[j].text == "(":
                j = closing(tokens, j) + 1
        is_mod = (
            j + 2 < n
            and tokens[j].kind == "ident"
            and tokens[j].text == "mod"
            and tokens[j + 1].kind in ("ident", "rawident")
            and tokens[j + 2].text in (";", "{")
        )
        if not is_mod:
            if i == start:
                if tokens[i].kind == "punct" and tokens[i].text == "{":
                    stack.append((None, bool(stack) and stack[-1][1]))
                elif tokens[i].kind == "punct" and tokens[i].text == "}" and stack:
                    stack.pop()
                i += 1
            continue
        name = tokens[j + 1].text.removeprefix("r#")
        test = any([t.text for t in tokens[a:b]] == ["cfg", "(", "test", ")"] for a, b in attrs)
        in_test = bool(stack) and stack[-1][1]
        path = None
        for a, b in attrs:
            body = tokens[a:b]
            if len(body) == 3 and body[0].text == "path" and body[1].text == "=" and body[2].kind == "str":
                path = literal_value(body[2])
        inline = [entry for entry, _ in stack if entry is not None]
        body_open = tokens[j + 2].text == "{"
        if not body_open:
            result.decls.append(ModDecl(name, path, inline, test or in_test))
        if test and not in_test:
            last = closing(tokens, j + 2) if body_open else j + 2
            span_start = tokens[start].start
            # The outer doc comments right before the attributes document this module too.
            previous_end = tokens[start - 1].end if start else 0
            k = bisect.bisect_left(comment_starts, previous_end)
            while k < len(comments) and comments[k].start < span_start:
                text = src[comments[k].start : comments[k].start + 3]
                if comments[k].doc and text in ("///", "/**"):
                    span_start = min(span_start, comments[k].start)
                k += 1
            result.test_spans.append((span_start, tokens[last].end))
        if body_open:
            stack.append((name, test or in_test))
        i = j + 3
    return result


def resolve(declaring: PurePosixPath, mod_rs: bool, decl: ModDecl) -> list[tuple[PurePosixPath, bool]]:
    """The candidate files of `decl`, each with whether it resolves children like a mod.rs file.

    A `#[path]` file and a `mod.rs` file own their directory; any other file owns the directory
    named after its stem. Inline modules add their names as directories.
    """
    base = declaring.parent
    if decl.path is not None:
        if decl.inline:
            if not mod_rs:
                base = base / declaring.stem
            base = base.joinpath(*decl.inline)
        return [(base / decl.path, True)]
    if not mod_rs:
        base = base / declaring.stem
    base = base.joinpath(*decl.inline)
    return [(base / f"{decl.name}.rs", False), (base / decl.name / "mod.rs", True)]


def read(path: Path) -> str:
    """The text of a source file, byte for byte (no newline translation)."""
    return path.read_bytes().decode("utf-8")


def module_files(root: Path, scans: dict[str, Scan] | None = None) -> tuple[set[str], set[str]]:
    """Walk the module trees of the crate roots: the files compiled normally, and the files
    reached only through a `#[cfg(test)]` module. Every scanned file is cached in `scans`."""
    scans = {} if scans is None else scans
    normal: set[str] = set()
    test: set[str] = set()
    pending = [(PurePosixPath(path), True, False) for path in CRATE_ROOTS if (root / path).is_file()]
    seen: set[tuple[str, bool]] = set()
    while pending:
        path, mod_rs, under_test = pending.pop()
        if (str(path), under_test) in seen:
            continue
        seen.add((str(path), under_test))
        (test if under_test else normal).add(str(path))
        if str(path) not in scans:
            scans[str(path)] = scan(read(root / path))
        for decl in scans[str(path)].decls:
            for candidate, child_mod_rs in resolve(path, mod_rs, decl):
                if (root / candidate).is_file():
                    pending.append((candidate, child_mod_rs, under_test or decl.test))
                    break
            else:
                print(f"warning: no file for `mod {decl.name};` in {path}", file=sys.stderr)
    return normal, test - normal


def keeps_docs(path: str) -> bool:
    """Whether the doc comments of `path` are published."""
    return any(path == root or (root.endswith("/") and path.startswith(root)) for root in DOC_ROOTS)


def strip(src: str, keep_docs: bool, found: Scan | None = None) -> str:
    """Remove the comments and test modules of one file, keeping every line break."""
    found = scan(src) if found is None else found
    spans = [(c.start, c.end, "comment") for c in found.comments if not (c.doc and keep_docs)]
    spans += [(start, end, "test") for start, end in found.test_spans]
    # Longest first among spans that start together, so a test module swallows its doc comment.
    spans.sort(key=lambda span: (span[0], -span[1]))
    out: list[str] = []
    last = 0
    for start, end, _ in spans:
        if start < last:
            # A comment inside a test module that was already removed.
            continue
        before = src[last:start]
        breaks = src.count("\n", start, end)
        if breaks or end == len(src) or src[end] == "\n":
            # The span ends its line: drop the whitespace between it and the code before it.
            before = before.rstrip(" \t")
        out.append(before)
        if breaks:
            out.append("\n" * breaks)
        elif before and not before[-1].isspace() and end < len(src) and not src[end].isspace():
            # Keep the tokens on both sides apart, as the removed span did.
            out.append(" ")
        last = end
    out.append(src[last:])
    return "".join(out)


def package_sources(root: Path) -> list[str]:
    """The Rust files this script rewrites: `build.rs` and everything under `src/`."""
    files = ["build.rs"] if (root / "build.rs").is_file() else []
    files += sorted(str(p.relative_to(root).as_posix()) for p in (root / "src").rglob("*.rs"))
    return files


def main(argv: list[str] | None = None) -> int:
    """Strip the package sources in place, or into `--output`."""
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", type=Path, default=Path.cwd(), help="the compiler checkout")
    parser.add_argument("--output", type=Path, help="write the stripped files here instead")
    args = parser.parse_args(argv)
    root = args.root.resolve()

    scans: dict[str, Scan] = {}
    _, test_files = module_files(root, scans)
    before = after = 0
    kept = 0
    for path in package_sources(root):
        source = read(root / path)
        before += len(source.encode())
        if path in test_files:
            if args.output is None:
                (root / path).unlink()
            continue
        stripped = strip(source, keeps_docs(path), scans.get(path))
        after += len(stripped.encode())
        kept += 1
        destination = (args.output or root) / path
        destination.parent.mkdir(parents=True, exist_ok=True)
        if args.output is not None or stripped != source:
            destination.write_bytes(stripped.encode("utf-8"))
    print(
        f"stripped {kept} files and removed {len(test_files)} test files: "
        f"{before / 1048576:.1f} MiB -> {after / 1048576:.1f} MiB of Rust source"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
