#!/usr/bin/env python3
"""Keep the generated documentation out of Pull Requests.

The builtin reference, the compatibility pages, the two JSON registries and the generated
"Functions" block of each module page are rewritten by the documentation generators. They
used to be committed by every Pull Request that touched a builtin, so two such Pull
Requests always collided on the shared totals and index rows. Now the nightly
`Repository Stats` workflow regenerates them from `main` and commits the result, and a
Pull Request must leave them exactly as its base has them.

Subcommands (run from anywhere inside the repository):

    check   --base REV [--head REV]   fail when REV..head changes generated content
    restore --base REV                put the base's generated content back in the work tree
    patch   --output FILE             write the work tree's generated changes as a Git patch

`check` is the CI gate, `restore` is the one-command fix for a branch that still carries
regenerated files, and `patch` is how the nightly workflow hands its output to the
publisher. `--base` accepts `--merge-base` to compare against the fork point instead,
which is what you want locally: `check --base origin/main --merge-base`.
"""
from __future__ import annotations

import argparse
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from module_pages import BEGIN_MARKER, END_MARKER, MODULE_PAGES  # noqa: E402

REPO_ROOT = Path(__file__).resolve().parents[2]

# Paths the generators own completely. A directory covers everything below it.
GENERATED_PATHS: tuple[str, ...] = (
    "docs/php/builtins.md",
    "docs/php/builtins",
    "docs/internals/builtins",
    "docs/php/compatibility.md",
    "docs/php/compatibility.json",
    "scripts/docs/builtin_registry.json",
    "scripts/docs/symbol_registry.json",
)


def module_pages() -> list[str]:
    """Return the hand-written pages that carry one generated block, as repository paths."""
    return sorted({f"docs/php/{page}" for page in MODULE_PAGES.values()})


def git(repo: Path, *arguments: str, check: bool = True) -> subprocess.CompletedProcess:
    """Run Git in ``repo`` and return the completed process with text output."""
    result = subprocess.run(["git", *arguments], cwd=repo, capture_output=True, text=True)
    if check and result.returncode:
        raise RuntimeError(f"git {' '.join(arguments)} failed: {result.stderr.strip()}")
    return result


def file_at(repo: Path, revision: str, path: str) -> str | None:
    """Return ``path`` as ``revision`` stores it, or ``None`` when it does not exist there."""
    result = git(repo, "show", f"{revision}:{path}", check=False)
    return result.stdout if result.returncode == 0 else None


def generated_block(text: str | None) -> str | None:
    """Return the generated block of a module page, markers included, or ``None`` without one."""
    if text is None or BEGIN_MARKER not in text or END_MARKER not in text:
        return None
    start = text.index(BEGIN_MARKER)
    return text[start : text.index(END_MARKER) + len(END_MARKER)]


def with_block(text: str, block: str | None) -> str:
    """Return ``text`` with its generated block replaced by ``block`` (removed when ``None``)."""
    current = generated_block(text)
    if current == block:
        return text
    if current is None:
        return text.rstrip("\n") + "\n\n" + block + "\n"
    start = text.index(current)
    if block is None:
        return text[:start].rstrip("\n") + "\n" + text[start + len(current) :].lstrip("\n")
    return text[:start] + block + text[start + len(current) :]


def violations(repo: Path, base: str, head: str) -> list[str]:
    """List every generated file or block that differs between ``base`` and ``head``."""
    changed = git(repo, "diff", "--name-status", "--no-renames", base, head, "--", *GENERATED_PATHS)
    found = [line.replace("\t", " ") for line in changed.stdout.splitlines() if line.strip()]
    for page in module_pages():
        head_text = file_at(repo, head, page)
        if head_text is None:
            # A page deleted together with its module mapping takes its block with it.
            continue
        if generated_block(file_at(repo, base, page)) != generated_block(head_text):
            found.append(f"M {page} (generated block between the elephc:generated:symbols markers)")
    return found


def resolve_base(repo: Path, base: str, head: str, merge_base: bool) -> str:
    """Return the revision to compare against, optionally the fork point of ``base`` and ``head``."""
    if not merge_base:
        return base
    return git(repo, "merge-base", base, head).stdout.strip()


def check(repo: Path, base: str, head: str) -> int:
    """Report generated content a change touches; return a process exit status."""
    found = violations(repo, base, head)
    if not found:
        print("Generated documentation is untouched.")
        return 0
    print("This change modifies generated documentation:\n", file=sys.stderr)
    for line in found:
        print(f"  {line}", file=sys.stderr)
    print(
        "\nThese files are regenerated from main by the nightly Repository Stats workflow and\n"
        "must not be committed by a Pull Request: two Pull Requests that both regenerate them\n"
        "always conflict. Put the base's copies back and commit the result:\n\n"
        "  git fetch origin main\n"
        "  python3 scripts/docs/generated_docs.py restore --base origin/main --merge-base\n\n"
        "If you merged main into the branch, the fork point is that merge, so the same\n"
        "command restores main's current copies. The generators still run in this job, so a\n"
        "change that breaks them fails here; see CONTRIBUTING.md, 'Generated documentation'.",
        file=sys.stderr,
    )
    return 1


def restore(repo: Path, base: str) -> int:
    """Rewrite generated content from ``base`` in the work tree and the index.

    Every restored path is staged, module pages included, so a plain ``git commit``
    records the whole restore. Untracked files under a fully generated path, such as the
    pages a local regeneration writes for a new builtin, are deleted. Staging a module
    page also stages any uncommitted hand-written edit to its prose. Returns a process
    exit status.
    """
    for path in GENERATED_PATHS:
        in_base = git(repo, "ls-tree", "-r", "--name-only", base, "--", path).stdout.strip()
        in_tree = git(repo, "ls-files", "--", path).stdout.strip()
        if in_base:
            git(repo, "restore", f"--source={base}", "--staged", "--worktree", "--", path)
        elif in_tree:
            git(repo, "rm", "-r", "--quiet", "--", path)
        # Neither command sees a file that was never added; ignored files stay.
        git(repo, "clean", "--force", "-d", "--quiet", "--", path)
    restored = 0
    for page in module_pages():
        target = repo / page
        if not target.exists():
            continue
        text = target.read_text(encoding="utf-8")
        updated = with_block(text, generated_block(file_at(repo, base, page)))
        if updated != text:
            target.write_text(updated, encoding="utf-8")
            git(repo, "add", "--", page)
            restored += 1
    print(f"Restored the generated documentation of {base} ({restored} module page block(s) rewritten).")
    print("The restore is staged: review `git status`, then commit.")
    return 0


def patch(repo: Path, output: Path) -> int:
    """Write the work tree's changes to generated content as one binary Git patch."""
    paths = [*GENERATED_PATHS, *module_pages()]
    existing = [path for path in paths if (repo / path).exists() or git(repo, "ls-files", "--", path).stdout]
    git(repo, "add", "--all", "--", *existing)
    diff = git(repo, "diff", "--cached", "--binary", "--no-renames", "HEAD", "--", *existing).stdout
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(diff, encoding="utf-8")
    files = git(repo, "diff", "--cached", "--name-only", "HEAD", "--", *existing).stdout.split()
    print(f"Generated documentation differs in {len(files)} file(s); patch written to {output}.")
    return 0


def main(argv: list[str] | None = None) -> int:
    """Parse the command line and run the selected subcommand."""
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--repo", type=Path, default=REPO_ROOT, help=argparse.SUPPRESS)
    commands = parser.add_subparsers(dest="command", required=True)
    for name in ("check", "restore"):
        command = commands.add_parser(name)
        command.add_argument("--base", required=True, help="revision whose generated content is authoritative")
        command.add_argument("--merge-base", action="store_true", help="use the fork point of --base and the head")
        if name == "check":
            command.add_argument("--head", default="HEAD", help="revision to check (default: HEAD)")
    commands.add_parser("patch").add_argument("--output", type=Path, required=True)
    args = parser.parse_args(argv)
    if args.command == "patch":
        return patch(args.repo, args.output)
    head = getattr(args, "head", "HEAD")
    base = resolve_base(args.repo, args.base, head, args.merge_base)
    if args.command == "check":
        return check(args.repo, base, head)
    return restore(args.repo, base)


if __name__ == "__main__":
    raise SystemExit(main())
