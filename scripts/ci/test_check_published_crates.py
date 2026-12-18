"""Unit tests for scripts/ci/check_published_crates.py."""

from __future__ import annotations

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import check_published_crates as tool  # noqa: E402


def package(name: str, *dependencies: tuple[str, str | None, bool]) -> dict:
    """A `cargo metadata` package entry; each dependency is (name, kind, is a path dependency)."""
    return {
        "name": name,
        "dependencies": [
            {"name": dep, "kind": kind, "path": f"/repo/crates/{dep}" if local else None}
            for dep, kind, local in dependencies
        ],
    }


METADATA = {
    "packages": [
        package(
            "elephc",
            ("elephc-chopper", None, True),
            ("elephc-zendgen", "build", True),
            ("elephc-tls", "dev", True),
            ("libc", None, False),
        ),
        package("elephc-chopper", ("elephc-span", None, True)),
        package("elephc-span"),
        package("elephc-zendgen"),
        package("elephc-tls", ("elephc-chopper", None, True)),
    ],
    "metadata": {"crates-io": {"registered": ["elephc", "elephc-chopper"]}},
}


class ClosureTests(unittest.TestCase):
    """What the compiler builds with, from the workspace graph."""

    def test_follows_normal_and_build_dependencies_but_not_dev(self) -> None:
        """Transitive normal and build path dependencies count; dev-dependencies and registry crates do not."""
        self.assertEqual(
            tool.build_closure(METADATA),
            {"elephc", "elephc-chopper", "elephc-span", "elephc-zendgen"},
        )

    def test_registered_list_is_read_from_workspace_metadata(self) -> None:
        """The list comes from [workspace.metadata.crates-io], and its absence is an error."""
        self.assertEqual(tool.registered_crates(METADATA), {"elephc", "elephc-chopper"})
        with self.assertRaises(SystemExit):
            tool.registered_crates({"packages": [], "metadata": None})


class ProblemTests(unittest.TestCase):
    """Disagreements between the closure, the published set and the registered list."""

    def test_agreement_reports_nothing(self) -> None:
        """A closure that is published and registered passes."""
        crates = {"elephc", "elephc-chopper"}
        self.assertEqual(tool.problems(crates, crates, crates, "1.2.3"), [])

    def test_new_dependency_asks_for_publishing_and_a_maintainer(self) -> None:
        """A new workspace dependency must be published, and registering it is left to a maintainer."""
        found = tool.problems(
            {"elephc", "elephc-chopper", "elephc-span"},
            {"elephc", "elephc-chopper"},
            {"elephc", "elephc-chopper"},
            "1.2.3",
        )
        self.assertEqual(len(found), 2)
        self.assertIn('elephc-span is a dependency of the published compiler', found[0])
        self.assertIn('version = "=1.2.3"', found[0])
        self.assertIn("elephc-span is not registered on crates.io", found[1])
        self.assertIn("ask one in the pull request", found[1])

    def test_published_but_unregistered_crate_needs_a_maintainer(self) -> None:
        """A crate declared for publishing but never registered would fail the release."""
        found = tool.problems(
            {"elephc", "elephc-span"}, {"elephc", "elephc-span"}, {"elephc"}, "1.2.3"
        )
        self.assertEqual(len(found), 1)
        self.assertIn("elephc-span is not registered on crates.io", found[0])

    def test_unneeded_and_stale_entries_are_reported(self) -> None:
        """Publishing a crate the compiler does not use, or listing one it dropped, is reported."""
        found = tool.problems(
            {"elephc"}, {"elephc", "elephc-span"}, {"elephc", "elephc-span", "elephc-old"}, "1.2.3"
        )
        self.assertEqual(len(found), 2)
        self.assertIn("elephc-span has an exact requirement", found[0])
        self.assertIn("elephc-old is listed as registered", found[1])


class RegistryTests(unittest.TestCase):
    """The release's crates.io existence check."""

    def test_missing_crates_are_reported(self) -> None:
        """A 404 names the crate and asks for a maintainer; existing crates pass."""
        answers = {"elephc": 200, "elephc-span": 404}
        found = tool.missing_on_registry(["elephc", "elephc-span"], answers.__getitem__, pause=0)
        self.assertEqual(len(found), 1)
        self.assertIn("elephc-span does not exist on crates.io", found[0])

    def test_other_answers_stop_the_check(self) -> None:
        """An unexpected HTTP status is an error, not a verdict on the crate."""
        with self.assertRaises(SystemExit):
            tool.missing_on_registry(["elephc"], lambda _name: 503, pause=0)


if __name__ == "__main__":
    unittest.main()
