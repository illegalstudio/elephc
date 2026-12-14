"""Unit tests for generated_docs.py. Run from the repo root:

    python3 -m unittest discover -s scripts/docs -p "test_*.py" -v
"""
from __future__ import annotations

import contextlib
import io
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import generated_docs as docs
from module_pages import BEGIN_MARKER, END_MARKER


def block(body: str) -> str:
    """Return a generated module-page block holding ``body``."""
    return f"{BEGIN_MARKER}\n\n{body}\n\n{END_MARKER}"


class GeneratedDocsTests(unittest.TestCase):
    """Drive check, restore and patch against a scratch repository."""

    def setUp(self) -> None:
        """Create a repository whose base commit holds generated and hand-written docs."""
        self.temporary = tempfile.TemporaryDirectory(prefix="elephc-generated-docs-test-")
        self.addCleanup(self.temporary.cleanup)
        self.repo = Path(self.temporary.name)
        # A developer's global commit signing must not reach the scratch commits: a signing
        # agent that waits for approval would stall the suite.
        unsigned = {"GIT_CONFIG_COUNT": "1", "GIT_CONFIG_KEY_0": "commit.gpgsign", "GIT_CONFIG_VALUE_0": "false"}
        environment = patch.dict(os.environ, unsigned)
        environment.start()
        self.addCleanup(environment.stop)
        self.git("init", "--quiet", "--initial-branch=main")
        self.git("config", "user.name", "Generated Docs Test")
        self.git("config", "user.email", "generated-docs-test@example.invalid")
        self.write("docs/php/builtins.md", "index\n")
        self.write("docs/php/builtins/string/strlen.md", "strlen\n")
        self.write("docs/internals/builtins/string/strlen.md", "strlen internals\n")
        self.write("docs/php/compatibility.json", '{"functions": 1}\n')
        self.write("scripts/docs/builtin_registry.json", "[]\n")
        self.write("docs/php/mysqli.md", f"Hand-written intro.\n\n{block('one function')}\n")
        self.write("docs/php/strings.md", "Hand-written only.\n")
        self.write("src/lib.rs", "// code\n")
        self.base = self.commit("base")

    def git(self, *arguments: str) -> str:
        """Run Git in the scratch repository and return its standard output."""
        return docs.git(self.repo, *arguments).stdout

    def write(self, path: str, text: str) -> None:
        """Write ``text`` to ``path`` inside the scratch repository."""
        target = self.repo / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text, encoding="utf-8")

    def commit(self, message: str) -> str:
        """Commit every change in the scratch repository and return the new revision."""
        self.git("add", "--all")
        self.git("commit", "--quiet", "-m", message)
        return self.git("rev-parse", "HEAD").strip()

    def run_check(self, base: str, head: str = "HEAD") -> tuple[int, str]:
        """Run the check and return its exit status with the captured diagnostics."""
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr), contextlib.redirect_stdout(io.StringIO()):
            status = docs.check(self.repo, base, head)
        return status, stderr.getvalue()

    def test_code_and_hand_written_prose_pass(self) -> None:
        """A change to code, a hand-written page and the prose around a block is allowed."""
        self.write("src/lib.rs", "// more code\n")
        self.write("docs/php/strings.md", "Hand-written, now longer.\n")
        self.write("docs/php/mysqli.md", f"A rewritten intro.\n\n{block('one function')}\n\nA new footer.\n")
        self.commit("feature")
        self.assertEqual(self.run_check(self.base), (0, ""))

    def test_each_generated_path_is_reported(self) -> None:
        """Modified, added and deleted generated files are all named in the failure."""
        self.write("docs/php/builtins.md", "index with a new row\n")
        self.write("docs/php/builtins/string/str_rot13.md", "new page\n")
        (self.repo / "docs/internals/builtins/string/strlen.md").unlink()
        self.write("docs/php/compatibility.json", '{"functions": 2}\n')
        self.write("scripts/docs/builtin_registry.json", '[{"name": "str_rot13"}]\n')
        self.commit("regenerated docs in a Pull Request")
        status, report = self.run_check(self.base)
        self.assertEqual(status, 1)
        for expected in (
            "M docs/php/builtins.md",
            "A docs/php/builtins/string/str_rot13.md",
            "D docs/internals/builtins/string/strlen.md",
            "M docs/php/compatibility.json",
            "M scripts/docs/builtin_registry.json",
        ):
            self.assertIn(expected, report)
        self.assertIn("generated_docs.py restore", report)

    def test_generated_block_change_is_reported(self) -> None:
        """Editing, adding or dropping a module page's generated block fails the check."""
        self.write("docs/php/mysqli.md", f"Hand-written intro.\n\n{block('two functions')}\n")
        self.write("docs/php/pdo.md", f"New page.\n\n{block('pdo functions')}\n")
        self.commit("regenerated blocks")
        status, report = self.run_check(self.base)
        self.assertEqual(status, 1)
        self.assertIn("M docs/php/mysqli.md (generated block", report)
        self.assertIn("M docs/php/pdo.md (generated block", report)

    def test_new_and_deleted_module_pages_without_a_block_pass(self) -> None:
        """A page added without a block, or deleted outright, does not touch generated content."""
        self.write("docs/php/pdo.md", "New hand-written page; the nightly run adds its block.\n")
        (self.repo / "docs/php/mysqli.md").unlink()
        self.commit("page shuffle")
        self.assertEqual(self.run_check(self.base)[0], 0)

    def test_merge_base_ignores_generated_changes_made_on_main(self) -> None:
        """A branch behind a nightly regeneration passes against its fork point."""
        self.git("checkout", "--quiet", "-b", "feature")
        self.write("src/lib.rs", "// feature\n")
        feature = self.commit("feature")
        self.git("checkout", "--quiet", "main")
        self.write("docs/php/builtins.md", "nightly index\n")
        self.commit("docs: nightly regeneration")
        self.assertEqual(self.run_check("main", feature)[0], 1)
        self.assertEqual(docs.resolve_base(self.repo, "main", feature, True), self.base)
        self.assertEqual(self.run_check(self.base, feature)[0], 0)

    def test_restore_puts_the_base_content_back(self) -> None:
        """Restore undoes regenerated files and blocks while keeping hand-written edits."""
        self.write("docs/php/builtins.md", "index with a new row\n")
        self.write("docs/php/builtins/string/str_rot13.md", "new page\n")
        (self.repo / "docs/internals/builtins/string/strlen.md").unlink()
        self.write("docs/php/mysqli.md", f"A rewritten intro.\n\n{block('two functions')}\n")
        self.write("docs/php/pdo.md", f"New page.\n\n{block('pdo functions')}\n")
        self.write("src/lib.rs", "// feature\n")
        self.commit("feature with regenerated docs")
        self.assertEqual(self.run_check(self.base)[0], 1)
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(docs.restore(self.repo, self.base), 0)
        # The restore must be staged in full, module pages included, so a plain commit
        # (no `git add`) carries all of it.
        self.assertEqual(self.git("diff", "--name-only"), "")
        staged = self.git("diff", "--cached", "--name-only").split()
        self.assertIn("docs/php/mysqli.md", staged)
        self.assertIn("docs/php/pdo.md", staged)
        self.git("commit", "--quiet", "-m", "restore generated docs")
        self.assertEqual(self.run_check(self.base), (0, ""))
        self.assertFalse((self.repo / "docs/php/builtins/string/str_rot13.md").exists())
        self.assertTrue((self.repo / "docs/internals/builtins/string/strlen.md").exists())
        self.assertEqual(
            (self.repo / "docs/php/mysqli.md").read_text(encoding="utf-8"),
            f"A rewritten intro.\n\n{block('one function')}\n",
        )
        self.assertEqual((self.repo / "docs/php/pdo.md").read_text(encoding="utf-8"), "New page.\n")
        self.assertEqual((self.repo / "src/lib.rs").read_text(encoding="utf-8"), "// feature\n")

    def test_restore_deletes_pages_a_local_regeneration_created(self) -> None:
        """Restore removes never-added generated pages so `git add --all` cannot pick them up."""
        self.write("docs/php/builtins/string/strpbrk.md", "new page\n")
        self.write("docs/internals/builtins/string/strpbrk.md", "new internals\n")
        self.write("docs/php/builtins/index-extra.md", "new index\n")
        self.write("src/lib.rs", "// feature\n")
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(docs.restore(self.repo, self.base), 0)
        self.assertFalse((self.repo / "docs/php/builtins/string/strpbrk.md").exists())
        self.assertFalse((self.repo / "docs/internals/builtins/string/strpbrk.md").exists())
        self.assertFalse((self.repo / "docs/php/builtins/index-extra.md").exists())
        self.assertTrue((self.repo / "docs/php/builtins/string/strlen.md").exists())
        self.assertEqual((self.repo / "src/lib.rs").read_text(encoding="utf-8"), "// feature\n")
        self.commit("feature after a local regeneration")
        self.assertEqual(self.run_check(self.base), (0, ""))

    def test_patch_carries_exactly_the_generated_changes(self) -> None:
        """The patch applies to a clean checkout and leaves unrelated edits behind."""
        self.write("docs/php/builtins.md", "nightly index\n")
        self.write("docs/php/builtins/string/str_rot13.md", "new page\n")
        (self.repo / "docs/php/builtins/string/strlen.md").unlink()
        self.write("docs/php/mysqli.md", f"Hand-written intro.\n\n{block('two functions')}\n")
        self.write("src/lib.rs", "// a build by-product that must not be published\n")
        output = self.repo / "out" / "generated-docs.patch"
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(docs.patch(self.repo, output), 0)
        clone = Path(self.temporary.name + "-clone")
        self.addCleanup(lambda: subprocess.run(["rm", "-rf", str(clone)], check=False))
        subprocess.run(["git", "clone", "--quiet", str(self.repo), str(clone)], check=True)
        docs.git(clone, "apply", "--index", str(output))
        changed = sorted(docs.git(clone, "diff", "--cached", "--name-only").stdout.split())
        self.assertEqual(
            changed,
            [
                "docs/php/builtins.md",
                "docs/php/builtins/string/str_rot13.md",
                "docs/php/builtins/string/strlen.md",
                "docs/php/mysqli.md",
            ],
        )

    def test_patch_is_empty_when_nothing_changed(self) -> None:
        """An up-to-date tree produces an empty patch, which the publisher skips."""
        output = self.repo / "out" / "generated-docs.patch"
        with contextlib.redirect_stdout(io.StringIO()):
            docs.patch(self.repo, output)
        self.assertEqual(output.read_text(encoding="utf-8"), "")


if __name__ == "__main__":
    unittest.main()
