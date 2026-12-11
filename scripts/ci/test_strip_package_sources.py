"""Tests for strip_package_sources.py on literals, comments and miniature module trees."""

from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import strip_package_sources as tool  # noqa: E402


def write_tree(root: Path, files: dict[str, str]) -> None:
    """Write `files` (relative path -> text) under `root`."""
    for path, text in files.items():
        target = root / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text)


class StripTests(unittest.TestCase):
    """Comment removal leaves literals, code and line numbers alone."""

    def test_literals_that_look_like_comments_survive(self) -> None:
        source = (
            'let a = "x // y /* z */"; // gone\n'
            'let b = r#"q "// still" here"#; /* gone */\n'
            "let c = ['\"', '\\'', '/', '*']; let d: &'static str = \"\\\"//\";\n"
            "let e = b\"//\"; let f = br\"/*\"; let g = 1/2/3;\n"
        )
        self.assertEqual(
            tool.strip(source, keep_docs=False),
            'let a = "x // y /* z */";\n'
            'let b = r#"q "// still" here"#;\n'
            "let c = ['\"', '\\'', '/', '*']; let d: &'static str = \"\\\"//\";\n"
            "let e = b\"//\"; let f = br\"/*\"; let g = 1/2/3;\n",
        )

    def test_nested_block_comments_keep_their_line_breaks(self) -> None:
        source = "a /* one /* two\n */ still\n */ b\nc/**/d\n"
        stripped = tool.strip(source, keep_docs=False)
        self.assertEqual(stripped, "a\n\n b\nc d\n")
        self.assertEqual(stripped.count("\n"), source.count("\n"))

    def test_doc_comments_follow_rusts_rules(self) -> None:
        self.assertTrue(tool.is_doc_comment("/// docs"))
        self.assertTrue(tool.is_doc_comment("//! module docs"))
        self.assertTrue(tool.is_doc_comment("/** docs */"))
        self.assertFalse(tool.is_doc_comment("//// banner"))
        self.assertFalse(tool.is_doc_comment("/*** banner */"))
        self.assertFalse(tool.is_doc_comment("/**/"))

    def test_public_api_files_keep_their_doc_comments(self) -> None:
        source = "//! Module.\n/// Item.\npub fn f() {} // note\n"
        self.assertEqual(tool.strip(source, keep_docs=True), "//! Module.\n/// Item.\npub fn f() {}\n")
        self.assertEqual(tool.strip(source, keep_docs=False), "\n\npub fn f() {}\n")
        self.assertTrue(tool.keeps_docs("src/lib.rs"))
        self.assertTrue(tool.keeps_docs("src/api/compile.rs"))
        self.assertFalse(tool.keeps_docs("src/library.rs"))

    def test_test_modules_are_cut_out_with_their_doc_comments(self) -> None:
        source = (
            "pub fn f() {}\n"
            "/// Unit tests.\n"
            "#[cfg(test)]\n"
            "#[allow(unused)]\n"
            "mod tests {\n"
            "    fn t() { let s = \"}\"; }\n"
            "}\n"
            "#[cfg(test)] pub(crate) mod helpers;\n"
            "#[cfg(not(test))] mod real;\n"
            "#[cfg(all(test, unix))] mod mixed;\n"
        )
        self.assertEqual(
            tool.strip(source, keep_docs=True),
            "pub fn f() {}\n\n\n\n\n\n\n\n#[cfg(not(test))] mod real;\n#[cfg(all(test, unix))] mod mixed;\n",
        )

    def test_raw_identifiers_and_lifetimes_are_not_modules_or_chars(self) -> None:
        source = "fn r#mod<'a>(x: &'a u8) -> char { 'x' } // c\n"
        self.assertEqual(tool.strip(source, keep_docs=False), "fn r#mod<'a>(x: &'a u8) -> char { 'x' }\n")


class ModuleTreeTests(unittest.TestCase):
    """Test-only files are found the way rustc resolves modules."""

    def test_test_modules_and_their_submodules_are_test_only(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            write_tree(
                root,
                {
                    "src/lib.rs": "mod a;\nmod b;\n#[cfg(test)]\nmod tests;\n",
                    "src/main.rs": "fn main() {}\n",
                    "src/tests.rs": "mod nested;\n",
                    "src/tests/nested.rs": "",
                    # A `#[path]` file owns its directory, like mod.rs.
                    "src/a.rs": '#[cfg(test)]\n#[path = "a_tests.rs"]\nmod tests;\nmod inner { #[cfg(test)] mod t; }\n',
                    "src/a_tests.rs": "mod helpers;\n",
                    "src/helpers.rs": "",
                    "src/a/inner/t.rs": "",
                    "src/b/mod.rs": "pub mod c;\n#[cfg(test)]\nmod tests {\n    mod fixtures;\n}\n",
                    "src/b/c.rs": "",
                    "src/b/tests/fixtures.rs": "",
                },
            )
            normal, test = tool.module_files(root)
        self.assertEqual(normal, {"src/lib.rs", "src/main.rs", "src/a.rs", "src/b/mod.rs", "src/b/c.rs"})
        self.assertEqual(
            test,
            {
                "src/tests.rs",
                "src/tests/nested.rs",
                "src/a_tests.rs",
                "src/helpers.rs",
                "src/a/inner/t.rs",
                "src/b/tests/fixtures.rs",
            },
        )

    def test_in_place_run_deletes_test_files_and_strips_the_rest(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            write_tree(
                root,
                {
                    "build.rs": "// build\nfn main() {}\n",
                    "src/lib.rs": "//! Crate.\nmod x; // x\n#[cfg(test)]\nmod tests;\n",
                    "src/x.rs": "/// X.\npub fn x() {}\n",
                    "src/tests.rs": "fn t() {}\n",
                },
            )
            self.assertEqual(tool.main(["--root", str(root)]), 0)
            self.assertFalse((root / "src/tests.rs").exists())
            self.assertEqual((root / "build.rs").read_text(), "\nfn main() {}\n")
            self.assertEqual((root / "src/lib.rs").read_text(), "//! Crate.\nmod x;\n\n\n")
            self.assertEqual((root / "src/x.rs").read_text(), "\npub fn x() {}\n")


if __name__ == "__main__":
    unittest.main()
