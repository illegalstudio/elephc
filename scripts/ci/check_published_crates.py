#!/usr/bin/env python3
"""Check that every crate the published compiler builds with is registered on crates.io.

The compiler is published together with the workspace crates it builds with. crates.io accepts
a release of a crate only once a maintainer has registered it: reserved its name with a first
version, and set this repository's release workflow as its trusted publisher. Only a maintainer
can do that, so the root Cargo.toml records the crates already registered, in
`[workspace.metadata.crates-io] registered`, and this script compares that list with what the
compiler actually builds with:

- every workspace crate the compiler depends on (normal, build, optional or target-specific
  dependencies, followed transitively; dev-dependencies are not published) must be published
  with it, through an exact requirement in `[workspace.dependencies]`;
- every published crate must be registered;
- a registered crate the compiler no longer builds with is a stale entry.

Usage:
    check_published_crates.py               check the workspace (runs `cargo metadata`)
    check_published_crates.py --registry    also check that each published crate exists on
                                            crates.io (network; run by the release)
"""

from __future__ import annotations

import json
import subprocess
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Callable

sys.path.insert(0, str(Path(__file__).resolve().parent))

from set_workspace_version import current_version, published_crates  # noqa: E402

COMPILER = "elephc"
REGISTRY_API = "https://crates.io/api/v1/crates/"
USER_AGENT = "elephc-release-check (https://github.com/illegalstudio/elephc)"
ASK_MAINTAINER = (
    "Registering a crate on crates.io needs a maintainer: ask one in the pull request to register "
    "it (reserve the name and set this repository's release.yml as its trusted publisher). The "
    "maintainer then adds it to `registered` in [workspace.metadata.crates-io] of the root "
    "Cargo.toml."
)


def build_closure(metadata: dict) -> set[str]:
    """The workspace crates the compiler builds with, itself included, from `cargo metadata`."""
    packages = {package["name"]: package for package in metadata["packages"]}
    if COMPILER not in packages:
        raise SystemExit(f"error: cargo metadata lists no {COMPILER} package")
    closure: set[str] = set()
    pending = [COMPILER]
    while pending:
        name = pending.pop()
        if name in closure:
            continue
        closure.add(name)
        for dependency in packages[name]["dependencies"]:
            if dependency.get("kind") == "dev":
                continue
            if dependency.get("path") is not None and dependency["name"] in packages:
                pending.append(dependency["name"])
    return closure


def registered_crates(metadata: dict) -> set[str]:
    """The crates the root Cargo.toml records as registered on crates.io."""
    workspace = metadata.get("metadata") or {}
    names = (workspace.get("crates-io") or {}).get("registered")
    if not isinstance(names, list) or not all(isinstance(name, str) for name in names):
        raise SystemExit("error: Cargo.toml has no [workspace.metadata.crates-io] registered list")
    return set(names)


def problems(closure: set[str], published: set[str], registered: set[str], version: str) -> list[str]:
    """Describe every disagreement between what the compiler builds with, publishes and registered."""
    found = []
    for name in sorted(closure - published):
        found.append(
            f"{name} is a dependency of the published compiler but is not published with it. "
            f'Declare it in [workspace.dependencies] of the root Cargo.toml with version = "={version}", '
            "and give its own Cargo.toml `version.workspace = true` and no `publish = false`."
        )
    for name in sorted(published - closure):
        found.append(
            f"{name} has an exact requirement in [workspace.dependencies], so the release would "
            "publish it, but the compiler does not build with it. Drop the exact version from its entry."
        )
    for name in sorted((closure | published) - registered):
        found.append(f"{name} is not registered on crates.io yet, so the release could not publish it. {ASK_MAINTAINER}")
    for name in sorted(registered - closure - published):
        found.append(
            f"{name} is listed as registered on crates.io but the compiler no longer builds with it. "
            "Remove it from `registered` in [workspace.metadata.crates-io]."
        )
    return found


def registry_status(name: str) -> int:
    """The HTTP status crates.io answers for one crate: 200 when it exists, 404 when it does not."""
    request = urllib.request.Request(REGISTRY_API + name, headers={"User-Agent": USER_AGENT})
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            return response.status
    except urllib.error.HTTPError as error:
        return error.code


def missing_on_registry(names: list[str], status: Callable[[str], int], pause: float = 1.0) -> list[str]:
    """Ask crates.io about each crate, one request a second, and describe the ones it lacks."""
    found = []
    for index, name in enumerate(names):
        if index and pause:
            time.sleep(pause)
        code = status(name)
        if code == 404:
            found.append(f"{name} does not exist on crates.io. {ASK_MAINTAINER}")
        elif code != 200:
            raise SystemExit(f"error: crates.io answered HTTP {code} for {name}; retry the job")
    return found


def cargo_metadata() -> dict:
    """Run `cargo metadata` on the workspace, without resolving registry dependencies."""
    output = subprocess.run(
        ["cargo", "metadata", "--no-deps", "--format-version", "1"],
        check=True,
        capture_output=True,
        text=True,
    ).stdout
    return json.loads(output)


def main(argv: list[str]) -> int:
    """Run the command line: check the workspace, and with --registry crates.io as well."""
    if argv not in ([], ["--registry"]):
        print(__doc__, file=sys.stderr)
        return 2
    manifest = Path("Cargo.toml").read_text()
    published = published_crates(manifest)
    metadata = cargo_metadata()
    found = problems(build_closure(metadata), set(published), registered_crates(metadata), current_version(manifest))
    if not found and argv == ["--registry"]:
        found = missing_on_registry(published, registry_status)
    for problem in found:
        print(f"::error::{problem}")
    if found:
        return 1
    print(f"The {len(published)} published crates are registered on crates.io: {', '.join(published)}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
