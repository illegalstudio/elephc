"""Tests for set_workspace_version.py against a miniature workspace and the real one."""

from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import set_workspace_version as tool  # noqa: E402

MANIFEST = """[package]
name = "elephc"
version.workspace = true

[workspace]
members = [".", "crates/elephc-chopper"]

[workspace.package]
version = "1.2.3"
edition = "2021"

[dependencies]
serde = { version = "1" }

[workspace.dependencies]
elephc-chopper = { path = "crates/elephc-chopper", version = "=1.2.3" }
elephc-builtin-contract = { path = "crates/elephc-builtin-contract", version = "=1.2.3" }
elephc-uri = { path = "crates/elephc-uri" }
"""

LOCK = """[[package]]
name = "elephc"
version = "1.2.3"

[[package]]
name = "elephc-builtin-contract"
version = "1.2.3"

[[package]]
name = "elephc-chopper"
version = "1.2.3"

[[package]]
name = "elephc-uri"
version = "0.1.0"

[[package]]
name = "serde"
version = "1.0.200"
"""


class SetWorkspaceVersionTest(unittest.TestCase):
    """The tool rewrites the workspace version, exact requirements and lock entries together."""

    def test_rewrites_every_place_of_the_version(self) -> None:
        """A new version reaches the workspace package, each requirement and each lock entry."""
        with tempfile.TemporaryDirectory() as root:
            Path(root, "Cargo.toml").write_text(MANIFEST)
            Path(root, "Cargo.lock").write_text(LOCK)
            self.assertEqual(tool.main(["1.3.0-nightly.20261210+gabc1234", root]), 0)
            manifest = Path(root, "Cargo.toml").read_text()
            lock = Path(root, "Cargo.lock").read_text()
        self.assertEqual(tool.current_version(manifest), "1.3.0-nightly.20261210+gabc1234")
        self.assertIn('version = "=1.3.0-nightly.20261210+gabc1234" }\nelephc-builtin-contract', manifest)
        self.assertNotIn("=1.2.3", manifest)
        self.assertIn('serde = { version = "1" }', manifest)
        self.assertIn('elephc-uri = { path = "crates/elephc-uri" }', manifest)
        self.assertEqual(lock.count('version = "1.3.0-nightly.20261210+gabc1234"'), 3)
        self.assertIn('name = "elephc-uri"\nversion = "0.1.0"', lock)
        self.assertIn('name = "serde"\nversion = "1.0.200"', lock)

    def test_refuses_a_lock_without_a_published_crate(self) -> None:
        """A published crate missing from the lock stops the tool instead of half-applying."""
        lock = LOCK.replace('name = "elephc-chopper"', 'name = "elephc-renamed"')
        with self.assertRaises(SystemExit):
            tool.set_lock_version(lock, tool.published_crates(MANIFEST), "2.0.0")

    def test_refuses_what_is_not_a_version(self) -> None:
        """A tag that is not a semantic version is a usage error."""
        self.assertEqual(tool.main(["v1.2"]), 2)

    def test_the_checkout_declares_its_published_crates(self) -> None:
        """The real manifest names the compiler and its registered crates at one version."""
        import re

        root = Path(__file__).resolve().parents[2]
        manifest = (root / "Cargo.toml").read_text()
        crates = tool.published_crates(manifest)
        start, end = tool.section(manifest, "workspace.metadata.crates-io")
        registered = re.findall(r'"(elephc[^"]*)"', manifest[start:end])
        self.assertEqual(sorted(crates), sorted(registered), crates)
        version = tool.current_version(manifest)
        lock = (root / "Cargo.lock").read_text()
        for name in crates:
            self.assertIn(f'name = "{name}"\nversion = "{version}"', lock)


if __name__ == "__main__":
    unittest.main()
