"""A wrapped native install fails when it rebuilt a package the restored cache already held."""

import contextlib
import io
from pathlib import Path
import sys
import tempfile
import unittest

from check_native_reuse import main

TARGET = "linux-x86_64"
IDENTITY = ("gmp", "6.3.0", "r1", "a" * 64, TARGET, "x86_64-unknown-linux-gnu")
OLD, NEW = "1" * 64, "2" * 64


def artifact(cache, fingerprint):
    """Path of one artifact directory of the gmp identity under the given fingerprint."""
    return Path(cache, "artifacts", *IDENTITY, fingerprint)


class NativeReuseWrapper(unittest.TestCase):
    def setUp(self):
        """An isolated native cache that already holds the gmp artifact of the producer."""
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.cache = tmp.name
        artifact(self.cache, OLD).mkdir(parents=True)
        self.env = {"ELEPHC_NATIVE_CACHE": self.cache, "PATH": "/guard:/image"}

    def wrap(self, *command):
        """Run the wrapper; return its exit code and the text it wrote to stdout and stderr."""
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = main([TARGET, "--", *command], self.env)
        return code, out.getvalue(), err.getvalue()

    def python(self, source):
        """A command that runs the given Python source in place of `elephc native install`."""
        return (sys.executable, "-c", source)

    def test_reuse_passes_and_prints_the_environment(self):
        code, out, err = self.wrap(*self.python("pass"))
        self.assertEqual(code, 0, err)
        self.assertIn("PATH=/guard:/image", out)
        self.assertIn("Managed native packages were reused from the restored cache.", out)

    def test_a_second_fingerprint_for_a_restored_package_fails_and_names_it(self):
        code, _, err = self.wrap(*self.python(f"import pathlib; pathlib.Path({str(artifact(self.cache, NEW))!r}).mkdir(parents=True)"))
        self.assertEqual(code, 1)
        self.assertIn("were rebuilt in this shard: gmp", err)
        self.assertIn("PATH=/guard:/image", err)

    def test_a_package_without_a_restored_artifact_is_a_cold_build_not_a_failure(self):
        other = ("zlib", "1.3", "r1", "b" * 64, TARGET, "x86_64-unknown-linux-gnu", OLD)
        code, out, err = self.wrap(*self.python(f"import pathlib; pathlib.Path({str(Path(self.cache, 'artifacts', *other))!r}).mkdir(parents=True)"))
        self.assertEqual(code, 0, err)
        self.assertIn("without a cached artifact were built in this shard: zlib", out)

    def test_a_failing_install_keeps_its_exit_code(self):
        code, _, _ = self.wrap(*self.python("raise SystemExit(7)"))
        self.assertEqual(code, 7)

    def test_usage_error(self):
        self.assertEqual(main([TARGET, "gmp"], self.env), 2)


if __name__ == "__main__":
    unittest.main()
