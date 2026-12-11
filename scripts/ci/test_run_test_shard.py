"""Preserve archived test filters, platform workers and specialized shard helpers."""

import io
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

from run_test_shard import (
    SetupStall, artifact_dirs, check_native_reuse, execute, fingerprint_environment_lines,
    native_cache_root, run)

ROOT = Path(__file__).resolve().parents[2]


class ShardExecution(unittest.TestCase):
    """Inspect real command plans without compiling or launching the Rust suites."""

    def setUp(self):
        """Make an isolated archive-shaped executable directory for helper discovery."""
        tmp = tempfile.TemporaryDirectory(prefix=".shard-execution.", dir=ROOT)
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        deps = self.root / "nextest/target/debug/deps"
        deps.mkdir(parents=True)
        # The eval shard and the bridge shards each own one split codegen binary.
        for name in ("codegen_tests_ext", "codegen_tests_eval"):
            binary = deps / f"{name}-fixture"
            binary.write_text("#!/bin/sh\nexit 0\n")
            binary.chmod(0o755)
        self.calls = []

    def execute(self, family, target, shard="1", count="4"):
        """Capture the exact production argument vectors and per-command environment."""
        with patch("run_test_shard.execute", side_effect=lambda args, env, **kwargs: self.calls.append(
                ([str(arg) for arg in args], dict(env)))), patch("run_test_shard.shutil.which", return_value="/tools/tool"):
            run(family, target, shard, count, self.root, {"RUST_MIN_STACK": "33554432"})

    def test_normal_filters_and_worker_counts_match_each_platform(self):
        for target in ("macos-aarch64", "linux-x86_64", "linux-aarch64"):
            for family, marker, workers in (("non-codegen", "not binary(/^codegen_tests_/)", 3 if target.startswith("macos") else 4),
                                            ("cli", "binary_id(elephc::integration) and test(/^(opcache_", 2),
                                            ("web", "binary_id(elephc::integration) and test(/^(web_tests|web_session_tests)::/)", 1)):
                self.calls.clear()
                self.execute(family, target, "2", "6")
                self.assertEqual(len(self.calls), 1)
                args, env = self.calls[0]
                self.assertIn(marker, args[args.index("-E") + 1])
                self.assertEqual(args[args.index("--partition") + 1], "hash:2/6")
                self.assertEqual(args[args.index("-j") + 1], str(workers))
                self.assertEqual(args[args.index("--archive-file") + 1], str(self.root / "nextest-archive.tar.zst"))
                self.assertEqual(env["RUST_MIN_STACK"], "33554432")
                self.assertEqual(env["ELEPHC_TEST_PREBUILT_BRIDGES"], "1")

    def test_codegen_keeps_native_requirements_and_excludes_separate_families(self):
        for target in ("macos-aarch64", "linux-x86_64", "linux-aarch64"):
            self.calls.clear()
            self.execute("codegen", target, "3", "32")
            self.assertIn("--no-run", self.calls[0][0])
            native = [args for args, _ in self.calls if "--manifest-path" in args]
            self.assertEqual([args[-1] for args in native], [f"examples/{name}/elephc.toml"
                             for name in ("xml", "gmp", "openssl-cipher", "fileinfo", "tidy", "zip", "sodium", "intl")])
            self.assertTrue(all(args[args.index("--target") + 1] == target for args in native))
            args, env = self.calls[-1]
            query = args[args.index("-E") + 1]
            for family in ("eval", "pdo", "curl"):
                self.assertIn(f"not test(~codegen::{family})", query)
            for package in ("XML", "GMP", "FILEINFO", "OPENSSL", "TIDY", "ZIP", "SODIUM", "INTL"):
                self.assertEqual(env[f"ELEPHC_TEST_REQUIRE_{package}_NATIVE"], "1")
            self.assertEqual(env["ELEPHC_TEST_PREBUILT_BRIDGES"], "1")
            self.assertEqual(args[-1], "3" if target.startswith("macos") else "4")

    def test_single_process_helpers_keep_their_archive_and_environment(self):
        for family, count in (("pdo", "4"), ("curl", "4"), ("eval", "16")):
            self.calls.clear()
            self.execute(family, "linux-aarch64", "2", count)
            args, env = self.calls[-1]
            self.assertEqual(args[:2], ["bash", f"scripts/ci/run_{family}_codegen_shard.sh"])
            self.assertEqual(args[-2:], ["2", count])
            self.assertEqual(env["CARGO_NET_OFFLINE"], "true")
            if family == "eval":
                self.assertEqual(env["EVAL_SHARD_NEXTEST_BIN"], str(self.root / "cargo-nextest"))
                self.assertEqual(env["EVAL_SHARD_JUNIT_FILE"], "target/nextest/ci/junit-pass1.xml")
            if family == "curl":
                self.assertEqual(env["ELEPHC_TEST_BINARY_TIMEOUT_SECS"], "120")
                install = next(args for args, _ in self.calls if "--manifest-path" in args)
                self.assertIn("--offline", install)

    def test_failed_setup_or_test_is_propagated_without_retry(self):
        with patch("run_test_shard.execute", side_effect=subprocess.CalledProcessError(7, "test")) as execute:
            with self.assertRaises(subprocess.CalledProcessError):
                run("eval", "linux-x86_64", "1", "16", self.root, os.environ)
        self.assertEqual(execute.call_count, 1)

    def test_missing_native_tools_fail_without_network_provisioning(self):
        """A stale image must fail instead of silently installing during test execution."""
        for tool in ("m4", "gdb"):
            with self.subTest(tool=tool), patch("run_test_shard.execute"), \
                 patch("run_test_shard.shutil.which", side_effect=lambda name: None if name == tool else "/tool"):
                with self.assertRaisesRegex(ValueError, f"missing preinstalled {tool}"):
                    run("codegen", "linux-x86_64", "2", "32", self.root, {})


class NativeArtifactReuse(unittest.TestCase):
    """Detect restored native artifacts that a shard rebuilt under another fingerprint."""

    def setUp(self):
        """Point the native cache at an empty temporary root."""
        tmp = tempfile.TemporaryDirectory(prefix=".native-cache.", dir=ROOT)
        self.addCleanup(tmp.cleanup)
        self.env = {"ELEPHC_NATIVE_CACHE": tmp.name, "PATH": "/guard:/bin", "TMPDIR": "/t"}

    def artifact(self, package, fingerprint, target="linux-x86_64"):
        """Create one fingerprint-level artifact directory and return its path parts."""
        parts = (package, "1.0", "r1", "a" * 64, target, "abi", fingerprint * 64)
        (Path(self.env["ELEPHC_NATIVE_CACHE"]) / "artifacts" / Path(*parts)).mkdir(parents=True)
        return parts

    def check(self, before):
        """Run the production comparison against the cache as it is now."""
        check_native_reuse(before, artifact_dirs(self.env, "linux-x86_64"), self.env)

    def test_restored_and_reused_artifacts_pass(self):
        self.artifact("gmp", "b")
        before = artifact_dirs(self.env, "linux-x86_64")
        self.check(before)

    def test_codegen_prints_the_fingerprint_environment_lines(self):
        env = {"PATH": "/guard:/bin", "TMPDIR": "/t", "RUST_MIN_STACK": "1"}
        with patch("run_test_shard.execute"), patch("run_test_shard.shutil.which", return_value="/t"), \
             patch("builtins.print") as printed, tempfile.TemporaryDirectory(dir=ROOT) as root:
            run("codegen", "linux-x86_64", "1", "4", root, env)
        self.assertIn("PATH=/guard:/bin\nSYSTEMROOT=", [call[0][0] for call in printed.call_args_list])

    def test_fingerprint_lines_omit_temp_directories(self):
        """Image-specific temporary directories must not appear in the compared environment."""
        env = {"PATH": "/bin", "TMPDIR": "/var/folders/h1", "TMP": "/t", "TEMP": "/t"}
        self.assertEqual(fingerprint_environment_lines(env), "PATH=/bin\nSYSTEMROOT=")
        self.assertNotIn("TMPDIR", fingerprint_environment_lines(env))

    def test_restored_and_rebuilt_artifact_fails_naming_the_package(self):
        self.artifact("gmp", "b")
        self.artifact("zlib", "b")
        before = artifact_dirs(self.env, "linux-x86_64")
        self.artifact("gmp", "c")
        with self.assertRaises(ValueError) as caught:
            self.check(before)
        message = str(caught.exception)
        self.assertIn("gmp", message)
        self.assertNotIn("zlib", message)
        self.assertIn("/guard:/bin", message)
        self.assertIn("forbid-consumer-builds", message)

    def test_cold_cache_builds_without_failing(self):
        before = artifact_dirs(self.env, "linux-x86_64")
        self.artifact("gmp", "b")
        with patch("builtins.print") as printed:
            self.check(before)
        self.assertIn("gmp", printed.call_args[0][0])

    def test_other_targets_are_ignored(self):
        self.artifact("gmp", "b", target="linux-aarch64")
        before = artifact_dirs(self.env, "linux-x86_64")
        self.assertEqual(before, set())
        self.artifact("gmp", "c", target="linux-aarch64")
        self.check(before)

    def test_cache_root_follows_the_compiler_precedence(self):
        self.assertEqual(native_cache_root({"XDG_CACHE_HOME": "/x", "HOME": "/h"}), Path("/x/elephc/native"))
        self.assertEqual(native_cache_root({"HOME": "/h"}), Path("/h/.cache/elephc/native"))
        self.assertEqual(native_cache_root({"ELEPHC_NATIVE_CACHE": "/n", "HOME": "/h"}), Path("/n"))
        self.assertIsNone(native_cache_root({}))


class PreTestStalls(unittest.TestCase):
    """A stall before the first test is reported; a started test run is never limited."""

    MARKER = "import sys; sys.stderr.write('\\x1b[32;1m Nextest run\\x1b[0m ID abc\\n'); sys.stderr.flush();"

    def watched(self, code, limit, out=None, err=None):
        """Run a python child through the startup watchdog with injected sinks and limits."""
        execute([sys.executable, "-c", code], os.environ, limit=limit, watch=True, step="nextest startup",
                grace=0.2, out=out or io.BytesIO(), err=err or io.BytesIO())

    def test_setup_command_past_its_limit_is_killed_with_its_grandchild(self):
        with tempfile.TemporaryDirectory() as tmp:
            pidfile = Path(tmp) / "pid"
            command = f"sleep 60 & echo $! > {pidfile}; wait"
            with patch("builtins.print") as printed, self.assertRaises(SetupStall) as caught:
                execute(["sh", "-c", command], os.environ, limit=0.5, step="native install gmp", grace=0.2)
            self.assertEqual(caught.exception.step, "native install gmp")
            self.assertIn("native install gmp", printed.call_args[0][0])
            self.assertIn("sleep 60", printed.call_args[0][0])
            grandchild = int(pidfile.read_text())
            for _ in range(50):
                try:
                    os.kill(grandchild, 0)
                except ProcessLookupError:
                    break
                time.sleep(0.05)
            else:
                self.fail("the grandchild survived the process-group kill")

    def test_a_stall_stops_the_remaining_setup(self):
        calls = []

        def fake(args, env, **kwargs):
            """Stall on the second native install and record every command."""
            calls.append(kwargs.get("step"))
            if kwargs.get("step") == "native install gmp":
                raise SetupStall("native install gmp")

        with tempfile.TemporaryDirectory(dir=ROOT) as root, patch("run_test_shard.execute", side_effect=fake), \
             patch("run_test_shard.shutil.which", return_value="/t"):
            with self.assertRaises(SetupStall):
                run("codegen", "linux-x86_64", "1", "4", root, {})
        self.assertEqual(calls[-1], "native install gmp")
        self.assertNotIn("native install zip", calls)

    def test_run_that_printed_its_header_is_not_stalled_by_later_silence(self):
        self.watched(self.MARKER + "import time; time.sleep(1.6)", limit=1.0)

    def test_run_that_never_prints_its_header_is_stalled(self):
        started = time.monotonic()
        with patch("builtins.print"), self.assertRaises(SetupStall) as caught:
            self.watched("import time; time.sleep(30)", limit=0.3)
        self.assertEqual(caught.exception.step, "nextest startup")
        self.assertLess(time.monotonic() - started, 5)

    def test_forwarded_output_is_byte_identical_and_streams_stay_separate(self):
        out, err = io.BytesIO(), io.BytesIO()
        code = self.MARKER + "sys.stdout.buffer.write(b'a\\x1b[1mb\\r\\n\\xff\\xfe tail'); sys.stdout.flush()"
        self.watched(code, limit=5, out=out, err=err)
        self.assertEqual(out.getvalue(), b"a\x1b[1mb\r\n\xff\xfe tail")
        self.assertEqual(err.getvalue(), b"\x1b[32;1m Nextest run\x1b[0m ID abc\n")

    def test_an_orphan_holding_the_pipes_does_not_hang_the_return(self):
        with tempfile.TemporaryDirectory() as tmp:
            pidfile = Path(tmp) / "pid"
            code = (self.MARKER + "import subprocess, time; sys.stdout.write('before-exit\\n'); sys.stdout.flush();"
                    "p = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(6)'], start_new_session=True);"
                    f"open({str(pidfile)!r}, 'w').write(str(p.pid)); sys.exit(3)")
            out, err = io.BytesIO(), io.BytesIO()
            started = time.monotonic()
            try:
                with self.assertRaises(subprocess.CalledProcessError) as caught:
                    execute([sys.executable, "-c", code], os.environ, limit=5, watch=True,
                            step="nextest startup", out=out, err=err, drain=0.3)
                elapsed = time.monotonic() - started
            finally:
                try:
                    os.kill(int(pidfile.read_text()), signal.SIGKILL)
                except (FileNotFoundError, ValueError, ProcessLookupError):
                    pass
        self.assertEqual(caught.exception.returncode, 3)
        self.assertLess(elapsed, 3)
        self.assertEqual(out.getvalue(), b"before-exit\n")
        self.assertIn(b"Nextest run", err.getvalue())

    def test_a_header_buried_in_one_large_read_is_found(self):
        # Header plus 8 KiB of test lines in a single write: the header is not in the
        # last 512 bytes of the read, and the run stays alive past the limit.
        code = ("import sys, time; sys.stdout.buffer.write(b'\\x1b[32;1m Nextest run\\x1b[0m ID abc\\n' "
                "+ b'PASS some test line\\n' * 400); sys.stdout.buffer.flush(); time.sleep(1.6)")
        self.watched(code, limit=1.0)

    def test_the_header_is_found_when_split_between_two_reads(self):
        code = ("import sys, time; sys.stderr.write('Nextest '); sys.stderr.flush(); time.sleep(0.2);"
                "sys.stderr.write('run ID x\\n'); sys.stderr.flush(); time.sleep(2.0)")
        self.watched(code, limit=1.2)

    def test_cancelling_the_script_terminates_the_child_group(self):
        with tempfile.TemporaryDirectory() as tmp:
            pidfile = Path(tmp) / "pid"
            script = ("import sys, os; sys.path.insert(0, os.path.join(%r, 'scripts/ci'));"
                      "import run_test_shard as r; r.install_cancellation_handlers();"
                      "r.execute(['sh', '-c', 'sleep 30 & echo $! > %s; wait'], os.environ, limit=60, step='x')"
                      % (str(ROOT), pidfile))
            script_process = subprocess.Popen([sys.executable, "-c", script])
            try:
                for _ in range(300):
                    if pidfile.exists() and pidfile.read_text().strip():
                        break
                    time.sleep(0.02)
                grandchild = int(pidfile.read_text())
                started = time.monotonic()
                script_process.send_signal(signal.SIGTERM)
                status = script_process.wait(timeout=10)
            finally:
                if script_process.poll() is None:
                    script_process.kill()
            for _ in range(50):
                try:
                    os.kill(grandchild, 0)
                except ProcessLookupError:
                    break
                time.sleep(0.02)
            else:
                os.kill(grandchild, signal.SIGKILL)
                self.fail("the child group survived the cancellation")
            self.assertEqual(status, 128 + signal.SIGTERM)
            self.assertLess(time.monotonic() - started, 2)

    def test_exit_code_after_the_header_is_propagated(self):
        with self.assertRaises(subprocess.CalledProcessError):
            self.watched(self.MARKER + "sys.exit(3)", limit=5)


if __name__ == "__main__":
    unittest.main()
