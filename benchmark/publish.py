#!/usr/bin/env python3
"""Publish nightly generated outputs from an isolated checkout of current main.

Repository statistics and benchmark reports are merged into whatever main holds at push
time; the regenerated documentation, when the workflow hands one over, is applied as a
patch and committed ahead of them so a single push carries both.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import tempfile
from pathlib import Path

from common import REPO, SUITES, atomic_json
from history import load_history, merge
from report import generate

STATS = ("clones.json", "clones-badge.svg", "star-history-light.svg", "star-history-dark.svg")
STATS_MESSAGE = "chore: update repository stats and benchmarks [skip ci]"
DOCS_MESSAGE = "docs: regenerate builtin reference and compatibility pages [skip ci]"


def git(cwd: Path, *arguments: str, check: bool = True) -> subprocess.CompletedProcess:
    """Keep Git authentication configuration out of diagnostic output."""
    result = subprocess.run(["git", *arguments], cwd=cwd, capture_output=True, text=True, timeout=180)
    if check and result.returncode:
        raise RuntimeError(f"Git operation failed ({arguments[0]}): {result.stderr}")
    return result


def commit_generated_docs(work: Path, docs_patch: Path) -> bool:
    """Commit the regenerated documentation when its patch applies to this main.

    The patch was produced from the commit the workflow started on. `git apply` is atomic,
    so when main has since changed one of those files the checkout stays untouched and the
    documentation waits for the next run instead of overwriting a newer edit.
    """
    applied = git(work, "apply", "--index", "--whitespace=nowarn", str(docs_patch), check=False)
    if applied.returncode:
        print("Generated documentation no longer applies to main; leaving it for the next run.", flush=True)
        return False
    if git(work, "diff", "--cached", "--quiet", check=False).returncode == 0:
        return False
    git(work, "commit", "--quiet", "-m", DOCS_MESSAGE)
    return True


def publish(source: Path, attempts: int = 3, docs_patch: Path | None = None) -> bool:
    """Re-merge history against fresh main on every normal, non-forced push attempt.

    With ``docs_patch``, the regenerated documentation is committed first and both commits
    travel in the same push: every push to main restarts the merge queue, so one a night
    is the budget.
    """
    incoming = {suite: load_history(source / "benchmark" / "data" / f"{suite}.json", suite) for suite in SUITES}
    manifest_path = source / "benchmark" / "data" / "imports.json"
    incoming_imports = json.loads(manifest_path.read_text())
    remote = git(source, "remote", "get-url", "origin").stdout.strip()
    identity = {key: git(source, "config", "--get", key).stdout.strip() for key in ("user.name", "user.email")}
    # Current actions/checkout keeps credentials in an included config file.
    # Resolve includes in the source checkout and copy only its authentication headers.
    auth = git(source, "config", "--local", "--includes", "--get-regexp", r"^http\..*\.extraheader$", check=False)
    with tempfile.TemporaryDirectory(prefix="elephc-benchmark-publish-") as temporary:
        work = Path(temporary)
        git(work, "init", "--quiet")
        git(work, "remote", "add", "origin", remote)
        for key, value in identity.items():
            git(work, "config", "--local", key, value)
        for line in auth.stdout.splitlines():
            key, value = line.split(" ", 1)
            git(work, "config", "--local", "--add", key, value)
        for attempt in range(1, attempts + 1):
            git(work, "fetch", "--quiet", "--depth=1", "origin", "main")
            git(work, "checkout", "--quiet", "--detach", "FETCH_HEAD")
            docs = docs_patch is not None and commit_generated_docs(work, docs_patch)
            data_dir = work / "benchmark" / "data"
            for suite, history in incoming.items():
                current = load_history(data_dir / f"{suite}.json", suite)
                combined = merge(current, history["series"])
                # Preserve provenance from migrated history on the first publication.
                if "legacy_source" in history:
                    combined.setdefault("legacy_source", history["legacy_source"])
                atomic_json(data_dir / f"{suite}.json", combined)
            current_imports = data_dir / "imports.json"
            imports = json.loads(current_imports.read_text()) if current_imports.exists() else {}
            atomic_json(current_imports, {**imports, **incoming_imports})
            generate(data_dir, work / "benchmark" / "assets")
            for filename in STATS:
                path = source / ".github" / "traffic" / filename
                if path.exists():
                    destination = work / ".github" / "traffic" / filename
                    destination.parent.mkdir(parents=True, exist_ok=True)
                    shutil.copy2(path, destination)
            git(work, "add", "--", "benchmark/data", "benchmark/assets", ".github/traffic")
            stats = git(work, "diff", "--cached", "--quiet", check=False).returncode != 0
            if stats:
                git(work, "commit", "--quiet", "-m", STATS_MESSAGE)
            if not stats and not docs:
                print("Generated repository statistics and documentation are already current.")
                return False
            push = git(work, "push", "origin", "HEAD:refs/heads/main", check=False)
            if push.returncode == 0:
                published = [name for name, done in (("documentation", docs), ("repository statistics", stats)) if done]
                print(f"Published refreshed {' and '.join(published)}.")
                return True
            print(f"Publication attempt {attempt} did not push; retrying against current main.", flush=True)
    raise RuntimeError("could not publish generated statistics after refreshing main; no force push was attempted")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source-dir", type=Path, default=REPO)
    parser.add_argument(
        "--docs-patch",
        type=Path,
        help="patch from scripts/docs/generated_docs.py; a missing or empty file publishes statistics only",
    )
    args = parser.parse_args()
    if os.environ.get("GITHUB_ACTIONS") != "true":
        raise SystemExit("publish.py is a CI-only publisher; commit local refreshes through the normal PR workflow")
    docs_patch = args.docs_patch
    if docs_patch is not None and not (docs_patch.is_file() and docs_patch.stat().st_size):
        print("No regenerated documentation to publish.")
        docs_patch = None
    publish(args.source_dir, docs_patch=docs_patch.resolve() if docs_patch else None)


if __name__ == "__main__":
    main()
