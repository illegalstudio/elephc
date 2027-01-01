#!/usr/bin/env python3
"""Set the one version of the published crates, or print it.

The compiler and the crates it publishes with share `[workspace.package] version` in the root
Cargo.toml, and depend on each other through `[workspace.dependencies]` entries that require
that exact version (`version = "=X.Y.Z"`). Changing the version therefore means rewriting the
workspace version, every exact requirement, and the matching Cargo.lock entries together:
anything less leaves a workspace Cargo refuses to resolve.

Usage:
    set_workspace_version.py --print            print the current version
    set_workspace_version.py --crates           print the published crates, one per line
    set_workspace_version.py VERSION [ROOT]     set VERSION in ROOT (default: the checkout)
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

VERSION_LINE = re.compile(r'^version = "([^"]+)"$', re.MULTILINE)
SECTION = re.compile(r"^\[([^\]]+)\]\s*$", re.MULTILINE)
EXACT_REQUIREMENT = re.compile(r'^(?P<name>elephc[\w-]*) = \{[^}\n]*version = "=(?P<version>[^"]+)"', re.MULTILINE)


def section(text: str, name: str) -> tuple[int, int]:
    """Return the start and end offsets of the body of `[name]` in a TOML document."""
    for match in SECTION.finditer(text):
        if match.group(1) == name:
            start = match.end()
            following = SECTION.search(text, start)
            return start, following.start() if following else len(text)
    raise SystemExit(f"error: Cargo.toml has no [{name}] section")


def current_version(manifest: str) -> str:
    """The workspace version declared in `[workspace.package]`."""
    start, end = section(manifest, "workspace.package")
    match = VERSION_LINE.search(manifest, start, end)
    if not match:
        raise SystemExit("error: [workspace.package] declares no version")
    return match.group(1)


def published_crates(manifest: str) -> list[str]:
    """The crates that share the workspace version: the compiler and each exact requirement."""
    start, end = section(manifest, "workspace.dependencies")
    names = [match.group("name") for match in EXACT_REQUIREMENT.finditer(manifest, start, end)]
    if not names:
        raise SystemExit("error: [workspace.dependencies] has no exact elephc requirement")
    return ["elephc", *names]


def set_manifest_version(manifest: str, version: str) -> str:
    """Rewrite the workspace version and every exact requirement of a published crate."""
    start, end = section(manifest, "workspace.package")
    body = VERSION_LINE.sub(f'version = "{version}"', manifest[start:end], count=1)
    manifest = manifest[:start] + body + manifest[end:]
    start, end = section(manifest, "workspace.dependencies")
    body = EXACT_REQUIREMENT.sub(
        lambda match: match.group(0).replace(f'"={match.group("version")}"', f'"={version}"'),
        manifest[start:end],
    )
    return manifest[:start] + body + manifest[end:]


def set_lock_version(lock: str, crates: list[str], version: str) -> str:
    """Rewrite the lock entry of every named crate; each must appear exactly once."""
    for name in crates:
        pattern = re.compile(r'(\[\[package\]\]\nname = "' + re.escape(name) + r'"\nversion = ")[^"]+(")')
        lock, count = pattern.subn(rf"\g<1>{version}\2", lock)
        if count != 1:
            raise SystemExit(f"error: Cargo.lock has {count} entries for {name}, expected 1")
    return lock


def main(argv: list[str]) -> int:
    """Run the command line: print the version, or set it."""
    if argv == ["--print"]:
        print(current_version(Path("Cargo.toml").read_text()))
        return 0
    if argv == ["--crates"]:
        print("\n".join(published_crates(Path("Cargo.toml").read_text())))
        return 0
    if len(argv) not in (1, 2) or argv[0].startswith("-"):
        print(__doc__, file=sys.stderr)
        return 2
    version = argv[0]
    if not re.fullmatch(r"\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?", version):
        print(f"error: '{version}' is not a semantic version", file=sys.stderr)
        return 2
    root = Path(argv[1]) if len(argv) == 2 else Path(".")
    manifest_path = root / "Cargo.toml"
    lock_path = root / "Cargo.lock"
    manifest = manifest_path.read_text()
    crates = published_crates(manifest)
    manifest_path.write_text(set_manifest_version(manifest, version))
    lock_path.write_text(set_lock_version(lock_path.read_text(), crates, version))
    print(f"Set {', '.join(crates)} to {version}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
