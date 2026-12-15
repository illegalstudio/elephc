"""Keep the CMake directory out of the PATH the native toolchain fingerprint hashes."""

from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[2]
# Every step that publishes the pinned CMake to the managed libzip build. The producers
# and the codegen shards must compute the same fingerprint, which hashes the literal PATH.
FILES = (".github/workflows/ci-build-host.yml", ".github/actions/test-shard-attempt/action.yml")
PATH_TO_ENV = re.compile(r"""echo\s+["']?PATH=.*>>\s*["']?\$GITHUB_ENV""")


class NativeFingerprintEnvironmentTests(unittest.TestCase):
    def test_cmake_steps_do_not_write_path_to_github_env(self):
        """A PATH line in GITHUB_ENV would shift every Linux fingerprint the day it applies."""
        for name in FILES:
            for number, line in enumerate((ROOT / name).read_text().splitlines(), 1):
                with self.subTest(file=name, line=number):
                    self.assertIsNone(PATH_TO_ENV.search(line), f"{name}:{number}: {line.strip()}")

    def test_cmake_steps_still_export_the_pinned_binary(self):
        """ELEPHC_CMAKE is the only way the recipe finds the pinned CMake without PATH."""
        for name in FILES:
            with self.subTest(file=name):
                self.assertIn('echo "ELEPHC_CMAKE=$cmake_bin/cmake" >> "$GITHUB_ENV"',
                              (ROOT / name).read_text())


if __name__ == "__main__":
    unittest.main()
