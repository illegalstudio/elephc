"""Preserve archived test filters, platform workers and specialized shard helpers."""

import io
import os
from pathlib import Path
import re
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

import run_test_shard
from run_test_shard import (
    HELPER_START_LIMIT_SECS, SetupStall, artifact_dirs, check_native_reuse, execute,
    fingerprint_environment_lines, main, native_cache_root, run)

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


class SilenceAfterTheHeader(unittest.TestCase):
    """A nextest run that goes silent is handed over unless its output already shows a failure."""

    HEADER = "import sys, time; sys.stderr.write('\\x1b[32;1m Nextest run\\x1b[0m ID abc\\n'); sys.stderr.flush();"

    def silent(self, code, silence=0.6, out=None, grace=0.2):
        """Run a python child under the header and silence watch with short limits."""
        execute([sys.executable, "-c", code], os.environ, limit=5, watch=True, step="nextest startup",
                silence=silence, grace=grace, out=out or io.BytesIO(), err=io.BytesIO())

    def test_silence_with_clean_output_is_handed_over(self):
        started = time.monotonic()
        with patch("builtins.print") as printed, self.assertRaises(SetupStall) as caught:
            self.silent(self.HEADER + "time.sleep(30)")
        self.assertEqual(caught.exception.step, "nextest silent")
        self.assertIn("handing the shard to the recovery runner", printed.call_args[0][0])
        self.assertLess(time.monotonic() - started, 5)

    def test_a_passing_test_whose_name_contains_fail_is_not_failure_evidence(self):
        code = (self.HEADER + "sys.stdout.write('\\x1b[32;1m        PASS\\x1b[0m [   0.123s] "
                "elephc::codegen test_fail_closed\\n'); sys.stdout.flush(); time.sleep(30)")
        with patch("builtins.print"), self.assertRaises(SetupStall) as caught:
            self.silent(code)
        self.assertEqual(caught.exception.step, "nextest silent")

    def test_a_real_failure_line_means_the_shard_fails_and_is_not_handed_over(self):
        for line in ("\\x1b[31;1m        FAIL\\x1b[0m [   0.4s] bin test_one", "        FAIL [   0.4s] bin test_one",
                     "     TRY 1 FAIL [   0.4s] bin test_one", "     TIMEOUT [ 180.0s] bin test_one"):
            with self.subTest(line=line):
                code = self.HEADER + f"sys.stdout.write('{line}\\n'); sys.stdout.flush(); time.sleep(30)"
                with patch("builtins.print") as printed, self.assertRaises(subprocess.CalledProcessError):
                    self.silent(code)
                self.assertIn("not handing it to the recovery runner", printed.call_args[0][0])

    def test_the_cancellation_line_nextest_prints_on_our_sigterm_is_not_failure_evidence(self):
        """A real nextest answers the watchdog's SIGTERM with `Cancelling due to signal`; a silent
        run with only a clean PASS before it must still be handed over, not failed."""
        code = (self.HEADER + "import signal; sys.stdout.write('        PASS [   0.1s] bin test_ok\\n');"
                "sys.stdout.flush()\n"
                "def term(n, f):\n"
                "    sys.stdout.write('        Cancelling due to signal: terminated\\n'); sys.stdout.flush(); sys.exit(1)\n"
                "signal.signal(signal.SIGTERM, term); time.sleep(30)")
        with patch("builtins.print") as printed, self.assertRaises(SetupStall) as caught:
            self.silent(code, silence=0.8, grace=3)
        self.assertEqual(caught.exception.step, "nextest silent")
        self.assertIn("handing the shard to the recovery runner", printed.call_args[0][0])

    def test_a_runner_that_keeps_printing_slow_lines_is_not_silent(self):
        code = (self.HEADER + "[ (sys.stdout.write('        SLOW [> 60.000s] bin test_slow\\n'), sys.stdout.flush(),"
                " time.sleep(0.2)) for _ in range(8) ]")
        self.silent(code, silence=0.7)

    def test_a_header_split_across_writes_then_silence_is_handed_over(self):
        code = ("import sys, time; sys.stderr.write('Nextest '); sys.stderr.flush(); time.sleep(0.2);"
                "sys.stderr.write('run ID x\\n'); sys.stderr.flush(); time.sleep(30)")
        with patch("builtins.print"), self.assertRaises(SetupStall) as caught:
            self.silent(code)
        self.assertEqual(caught.exception.step, "nextest silent")

    def test_a_failure_line_split_across_writes_still_counts(self):
        code = (self.HEADER + "sys.stdout.write('   FA'); sys.stdout.flush(); time.sleep(0.1);"
                "sys.stdout.write('IL [ 0.4s] bin t\\n'); sys.stdout.flush(); time.sleep(30)")
        with patch("builtins.print"), self.assertRaises(subprocess.CalledProcessError):
            self.silent(code)

    def test_cancelling_during_the_silence_wait_terminates_the_child_group(self):
        with tempfile.TemporaryDirectory() as tmp:
            pidfile = Path(tmp) / "pid"
            inner = ("import sys, time; sys.stderr.write('Nextest run ID x\\\\n'); sys.stderr.flush();"
                     "import subprocess; p = subprocess.Popen(['sleep', '30']);"
                     f"open({str(pidfile)!r}, 'w').write(str(p.pid)); time.sleep(30)")
            script = ("import sys, os; sys.path.insert(0, os.path.join(%r, 'scripts/ci'));"
                      "import run_test_shard as r; r.install_cancellation_handlers();"
                      "r.execute([sys.executable, '-c', %r], os.environ, limit=60, watch=True, silence=60)"
                      % (str(ROOT), inner))
            process = subprocess.Popen([sys.executable, "-c", script])
            try:
                for _ in range(300):
                    if pidfile.exists() and pidfile.read_text().strip():
                        break
                    time.sleep(0.02)
                grandchild = int(pidfile.read_text())
                process.send_signal(signal.SIGTERM)
                status = process.wait(timeout=10)
            finally:
                if process.poll() is None:
                    process.kill()
            for _ in range(100):
                try:
                    os.kill(grandchild, 0)
                except ProcessLookupError:
                    break
                time.sleep(0.05)
            else:
                os.kill(grandchild, signal.SIGKILL)
                self.fail("the child group survived the cancellation")
            self.assertEqual(status, 128 + signal.SIGTERM)

    def test_failure_evidence_matches_whole_status_tokens_only(self):
        for line in (b"        FAIL [   0.4s] bin test", b"\x1b[31;1m     TRY 2 FAIL\x1b[0m [   0.4s] bin test",
                     b"   LEAK-FAIL [   0.4s] bin test", b"     SIGSEGV [   0.4s] bin test",
                     b"     SIGABRT [   0.4s] bin test", b"       FLAKY 2/2 [   0.4s] bin test",
                     b"     TIMEOUT [ 180.0s] bin test", b"        Cancelling due to test failure: 1 test still running"):
            with self.subTest(line=line):
                self.assertTrue(run_test_shard.FAILURE_STATUS.search(run_test_shard.ANSI.sub(b"", line)))
        for line in (b"        PASS [   0.4s] bin test_fail_closed", b"        PASS [   0.4s] bin timeout_test",
                     b"        SLOW [> 60.000s] bin test_fail", b"        LEAK [   0.4s] bin test",
                     b"     TRY 2 PASS [   0.4s] bin test", b"error: test failed, FAIL in text",
                     b"test result: FAILED. 0 passed"):
            with self.subTest(line=line):
                self.assertIsNone(run_test_shard.FAILURE_STATUS.search(run_test_shard.ANSI.sub(b"", line)))

    def test_every_nextest_family_is_run_with_pass_lines_and_the_silence_watch_but_the_helpers_are_not(self):
        with tempfile.TemporaryDirectory(dir=ROOT) as root:
            for family in ("non-codegen", "cli", "web", "codegen"):
                seen = []
                with self.subTest(family=family), patch("run_test_shard.shutil.which", return_value="/t"), \
                     patch("run_test_shard.execute", side_effect=lambda a, e, **k: seen.append(([str(x) for x in a], k))):
                    run(family, "linux-x86_64", "1", "4", root, {})
                args, kwargs = seen[-1]
                self.assertEqual(args[args.index("--status-level") + 1], "pass")
                self.assertEqual(kwargs["silence"], run_test_shard.SILENCE_LIMIT_SECS)
            for family in ("pdo", "curl", "eval"):
                deps = Path(root, "nextest/target/debug/deps")
                deps.mkdir(parents=True, exist_ok=True)
                binary = deps / ("codegen_tests_eval-x" if family == "eval" else "codegen_tests_ext-x")
                binary.write_text("#!/bin/sh\n")
                binary.chmod(0o755)
                seen = []
                with self.subTest(family=family), patch("run_test_shard.execute", side_effect=lambda a, e, **k: seen.append(k)):
                    run(family, "linux-x86_64", "1", "4", root, {})
                self.assertNotIn("silence", seen[-1])

    def test_nextest_periods_stay_within_the_silence_limit(self):
        """The limit assumes no slow-timeout period beyond MAX_SLOW_PERIOD_SECS and no status level hiding SLOW."""
        text = (ROOT / ".config/nextest.toml").read_text()
        periods = [int(value) for value in re.findall(r'period\s*=\s*"(\d+)s"', text)]
        self.assertTrue(periods)
        self.assertLessEqual(max(periods), run_test_shard.MAX_SLOW_PERIOD_SECS)
        self.assertEqual(run_test_shard.SILENCE_LIMIT_SECS, 2 * run_test_shard.MAX_SLOW_PERIOD_SECS)
        levels = re.findall(r'^\s*(?:final-)?status-level\s*=\s*"(\w+)"', text, re.M)
        self.assertTrue(set(levels) <= {"slow", "leak", "pass", "skip", "all"}, levels)

    def test_a_silence_stall_reaches_github_output_and_the_script_exits_normally(self):
        with tempfile.TemporaryDirectory(dir=ROOT) as tmp:
            output = Path(tmp) / "github-output"
            real = execute

            def selective(args, env, **kwargs):
                """Replace the nextest run with a fake that prints its header and goes silent."""
                if kwargs.get("watch"):
                    code = self.HEADER + "time.sleep(30)"
                    return real([sys.executable, "-c", code], env, grace=0.2, **{**kwargs, "silence": 0.5})

            environment = {"FAMILY": "web", "TARGET": "linux-x86_64", "SHARD": "1", "SHARDS": "4",
                           "RUNNER_TEMP": tmp, "GITHUB_OUTPUT": str(output)}
            with patch.dict(os.environ, environment), patch("run_test_shard.execute", side_effect=selective), \
                 patch("run_test_shard.install_cancellation_handlers"), patch("builtins.print"):
                main()
            self.assertEqual(output.read_text(), "stalled=nextest silent\n")


class SingleShardUnderBash32(unittest.TestCase):
    """With one shard nothing is skipped; an empty `"${skipped[@]}"` is unbound under bash 3.2 and `set -u`."""

    def fake_libtest(self, family, tmp):
        """A stand-in test binary that lists two tests of the family and records how it is run."""
        binary = Path(tmp) / "libtest"
        log = Path(tmp) / "args"
        binary.write_text(
            "#!/bin/sh\n"
            f"if [ \"$1\" = --list ]; then echo 'codegen::{family}::a: test'; echo 'codegen::{family}::b: test'; exit 0; fi\n"
            f"echo \"$@\" >> '{log}'\n"
            "echo 'running 2 tests'\n"
            f"echo 'test codegen::{family}::a ... ok'; echo 'test codegen::{family}::b ... ok'\n")
        binary.chmod(0o755)
        return binary, log

    def test_helpers_accept_a_single_shard_under_the_system_bash(self):
        for family in ("pdo", "curl", "eval"):
            with self.subTest(family=family), tempfile.TemporaryDirectory() as tmp:
                binary, log = self.fake_libtest(family, tmp)
                done = subprocess.run(["/bin/bash", str(ROOT / f"scripts/ci/run_{family}_codegen_shard.sh"),
                                       str(binary), "1", "1"], capture_output=True, text=True, timeout=60)
                self.assertEqual(done.returncode, 0, done.stderr)
                self.assertNotIn("unbound variable", done.stderr)
                self.assertIn("Running 2 ", done.stdout)
                self.assertNotIn("--skip", log.read_text())

    def test_two_shards_still_skip_the_other_shards_tests(self):
        """The portable expansion must still pass `--skip` for tests of the other shards."""
        with tempfile.TemporaryDirectory() as tmp:
            binary, log = self.fake_libtest("pdo", tmp)
            done = subprocess.run(["/bin/bash", str(ROOT / "scripts/ci/run_pdo_codegen_shard.sh"),
                                   str(binary), "1", "2"], capture_output=True, text=True, timeout=60)
            self.assertEqual(done.returncode, 0, done.stderr)
            self.assertEqual(log.read_text().count("--skip"), 1)


class HelperStartupWatch(unittest.TestCase):
    """The pdo, curl and eval helpers are watched for their first test like the nextest families."""

    # What each helper prints when its tests are about to run: libtest's first line for pdo
    # and curl (their output reaches the parent unchanged), the helper's own line for eval.
    STARTED = {"pdo": "running 3 tests", "curl": "running 3 tests",
               "eval": "eval shard 1/4: single-process pass started"}

    def setUp(self):
        """A working directory holding fake helpers and an archive-shaped root."""
        tmp = tempfile.TemporaryDirectory(prefix=".helper-watch.", dir=ROOT)
        self.addCleanup(tmp.cleanup)
        self.work = Path(tmp.name)
        (self.work / "scripts/ci").mkdir(parents=True)
        deps = self.work / "root/nextest/target/debug/deps"
        deps.mkdir(parents=True)
        for name in ("codegen_tests_ext", "codegen_tests_eval"):
            binary = deps / f"{name}-fixture"
            binary.write_text("#!/bin/sh\nexit 0\n")
            binary.chmod(0o755)
        previous = os.getcwd()
        os.chdir(self.work)
        self.addCleanup(os.chdir, previous)

    def helper(self, family, body):
        """Install a fake helper script for the family."""
        (self.work / f"scripts/ci/run_{family}_codegen_shard.sh").write_text("#!/usr/bin/env bash\n" + body)

    def run_family(self, family, limit, out=None):
        """Run the family through the production `run`, with real helper execution and a short limit."""
        real = execute

        def selective(args, env, **kwargs):
            """Only the watched helper run is real; extraction and installs are not under test."""
            if kwargs.get("watch"):
                return real(args, env, out=out or io.BytesIO(), err=io.BytesIO(), grace=0.2, **kwargs)

        with patch("run_test_shard.execute", side_effect=selective), patch.object(run_test_shard, "HELPER_START_LIMIT_SECS", limit):
            run(family, "linux-x86_64", "1", "4", self.work / "root", dict(os.environ))

    def test_the_limit_is_a_justified_constant(self):
        self.assertEqual(HELPER_START_LIMIT_SECS, 300)

    def test_helpers_are_run_under_the_startup_watch_with_their_own_step_names(self):
        for family in ("pdo", "curl", "eval"):
            seen = []
            with self.subTest(family=family), patch("run_test_shard.execute", side_effect=lambda a, e, **k: seen.append(k)):
                run(family, "linux-x86_64", "1", "4", self.work / "root", {})
            self.assertEqual(seen[-1], {"limit": HELPER_START_LIMIT_SECS, "watch": True, "step": f"{family} test startup"})

    def test_a_helper_that_prints_its_first_line_in_time_is_not_stalled_by_later_silence(self):
        for family, line in self.STARTED.items():
            with self.subTest(family=family):
                self.helper(family, f"echo 'Running 3 tests in shard 1/4'\nsleep 0.2\necho '{line}'\nsleep 1.6\n")
                out = io.BytesIO()
                self.run_family(family, 1.0, out)
                self.assertIn(line.encode(), out.getvalue())

    def test_a_helper_that_never_prints_its_first_line_is_a_stall(self):
        for family in ("pdo", "curl", "eval"):
            with self.subTest(family=family):
                self.helper(family, "echo 'Running 3 tests in shard 1/4'\nsleep 30\n")
                started = time.monotonic()
                with patch("builtins.print"), self.assertRaises(SetupStall) as caught:
                    self.run_family(family, 0.4)
                self.assertEqual(caught.exception.step, f"{family} test startup")
                self.assertLess(time.monotonic() - started, 5)

    def test_a_first_line_split_between_two_writes_is_found(self):
        self.helper("pdo", "printf 'run'\nsleep 0.2\nprintf 'ning 3 tests\\n'\nsleep 2\n")
        self.run_family("pdo", 1.2)

    def test_capitalised_helper_banner_is_not_a_first_line(self):
        """`Running N PDO tests` is the helper's own banner, printed before libtest starts."""
        self.helper("pdo", "echo 'Running 3 PDO tests in shard 1/4'\nsleep 30\n")
        with patch("builtins.print"), self.assertRaises(SetupStall):
            self.run_family("pdo", 0.4)

    def test_the_stall_reaches_github_output_and_the_script_exits_normally(self):
        self.helper("pdo", "sleep 30\n")
        output = self.work / "github-output"
        environment = {"FAMILY": "pdo", "TARGET": "linux-x86_64", "SHARD": "1", "SHARDS": "4",
                       "RUNNER_TEMP": str(self.work / "root"), "GITHUB_OUTPUT": str(output)}
        real = execute

        def selective(args, env, **kwargs):
            if kwargs.get("watch"):
                return real(args, env, grace=0.2, **kwargs)

        with patch.dict(os.environ, environment), patch("run_test_shard.execute", side_effect=selective), \
             patch.object(run_test_shard, "HELPER_START_LIMIT_SECS", 0.4), \
             patch("run_test_shard.install_cancellation_handlers"), patch("builtins.print"):
            main()
        self.assertEqual(output.read_text(), "stalled=pdo test startup\n")

    def test_a_helper_failure_after_its_first_line_is_propagated(self):
        self.helper("curl", "echo 'running 3 tests'\nexit 1\n")
        with self.assertRaises(subprocess.CalledProcessError) as caught:
            self.run_family("curl", 5)
        self.assertEqual(caught.exception.returncode, 1)

    def test_the_real_pdo_helper_output_carries_libtest_first_line(self):
        """The shipped helper execs libtest, so its `running N tests` reaches the watch unchanged."""
        binary = self.work / "libtest"
        # Two shards, so the helper skips one test: its `${skipped[@]}` is unbound under
        # bash 3.2 when nothing is skipped, which CI never does (it runs four shards).
        binary.write_text("#!/bin/sh\n[ \"$1\" = --list ] && { echo 'codegen::pdo::a: test'; "
                          "echo 'codegen::pdo::b: test'; exit 0; }\n"
                          "echo 'running 1 test'; echo 'test codegen::pdo::b ... ok'; sleep 1.6\n")
        binary.chmod(0o755)
        out = io.BytesIO()
        execute(["bash", str(ROOT / "scripts/ci/run_pdo_codegen_shard.sh"), binary, "1", "2"], os.environ,
                limit=1.0, watch=True, step="pdo test startup", out=out, err=io.BytesIO(), grace=0.2)
        self.assertIn(b"running 1 test\n", out.getvalue())

    def test_the_real_eval_helper_announces_its_single_process_pass(self):
        """Pass-1 output goes to a log, so the helper itself says once that libtest started."""
        binary = self.work / "libtest"
        binary.write_text("#!/bin/sh\n[ \"$1\" = --list ] && { echo 'codegen::eval::a: test'; exit 0; }\n"
                          "echo 'running 1 test'; sleep 6; echo 'test codegen::eval::a ... ok'\n")
        binary.chmod(0o755)
        out = io.BytesIO()
        execute(["bash", str(ROOT / "scripts/ci/run_eval_codegen_shard.sh"), binary, "1", "1"], os.environ,
                limit=60, watch=True, step="eval test startup", out=out, err=io.BytesIO(), grace=0.2)
        self.assertEqual(out.getvalue().count(b"eval shard 1/1: single-process pass started\n"), 1)

    def test_the_real_eval_helper_is_a_stall_when_libtest_never_starts(self):
        binary = self.work / "libtest"
        binary.write_text("#!/bin/sh\n[ \"$1\" = --list ] && { echo 'codegen::eval::a: test'; exit 0; }\nsleep 60\n")
        binary.chmod(0o755)
        with patch("builtins.print"), self.assertRaises(SetupStall) as caught:
            execute(["bash", str(ROOT / "scripts/ci/run_eval_codegen_shard.sh"), binary, "1", "1"], os.environ,
                    limit=7, watch=True, step="eval test startup", out=io.BytesIO(), err=io.BytesIO(), grace=0.2)
        self.assertEqual(caught.exception.step, "eval test startup")


if __name__ == "__main__":
    unittest.main()
