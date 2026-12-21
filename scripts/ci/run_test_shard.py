"""Run the existing shard families identically on original and recovery runners."""

import json
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import threading
import time

INTEGRATION_SUITES = (r"(web_tests|web_session_tests|opcache_\w+|eval_\w+|php_profile_\w+"
                      r"|extension_loaded_tests|php_version_surface_tests)")
CLI_SUITES = (r"(opcache_\w+|eval_\w+|php_profile_\w+|extension_loaded_tests"
              r"|php_version_surface_tests)")

FILTERS = {
    "non-codegen": f"not binary(/^codegen_tests_/) and not (binary_id(elephc::integration) and test(/^{INTEGRATION_SUITES}::/))",
    "cli": f"binary_id(elephc::integration) and test(/^{CLI_SUITES}::/)",
    "web": "binary_id(elephc::integration) and test(/^(web_tests|web_session_tests)::/)",
    "codegen": "binary(/^codegen_tests_/) and not test(~codegen::eval) and not test(~codegen::pdo) and not test(~codegen::curl)",
}


# Wall-clock limits for the commands that run before the first test. A stall here is
# infrastructure, not a test result, so the shard hands over to the recovery runner.
# Measured normal durations: an archive extraction takes 6 to 33 s; a native install
# takes about 1 s on a warm cache, and on a cold cache the whole set of installs takes
# 341 to 530 s per shard (the libzip chain alone 112 s on Linux). Wall-clock, not
# output silence, because a cold native build prints nothing for minutes.
EXTRACT_LIMIT_SECS = 300
INSTALL_LIMIT_SECS = 900
# nextest prints its run header within seconds of the extraction; a test run that has
# not printed it after this long is stalled before its first test. After the header
# nextest's own slow-timeout covers a hung test; only silence (SILENCE_LIMIT_SECS below)
# is limited, and only when the output holds no failure.
START_LIMIT_SECS = 300
# The pdo, curl and eval families run their tests through bash helpers that call the
# libtest binary directly, not nextest, so there is no nextest header to wait for. What the
# helpers do first: list the binary's tests and assign them to shards, then start libtest.
# Measured in CI (run 46958652725), archive extracted to libtest's `running N tests`: pdo
# 1 s on Linux and 2 s on macOS, curl 3 s on Linux and 5 s on macOS (jobs 143757689420,
# 143799688982, 143765950426, 143808396713). The eval helper compares every test name with
# every other (quadratic) and does not forward libtest's output: 8 s on Linux and 14 s on
# macOS until its "Running N eval tests" line (jobs 143763049084, 143799693373), and about
# 190 s for 1500 tests under bash 3.2 on a local Mac. 300 s is twenty times the slowest
# start seen in CI, above that local worst case, and the limit of the nextest families.
HELPER_START_LIMIT_SECS = 300
TERMINATE_GRACE_SECS = 5
# Three spellings of "the first test is about to run": nextest's run header, libtest's
# first line (`running N tests`, printed by the pdo and curl helpers' binary), and the line
# the eval helper prints itself once its single-process libtest pass has printed that
# header into a log the helper keeps (the eval helper does not forward that output).
START_MARKER = re.compile(rb"Nextest run ID|Starting \d+ tests?|^running \d+ tests?\s*$"
                          rb"|^eval shard \S+: single-process pass started", re.M)
ANSI = re.compile(rb"\x1b\[[0-9;]*m")
# After the header, the families that run nextest directly are watched for silence, run
# with `--status-level pass` so that every finished test prints its status line. nextest
# prints a SLOW line when a running test reaches the end of each of its slow-timeout
# periods, and kills it after terminate-after periods, so a run cannot be silent for longer
# than the longest period of any test it runs: a test that finishes earlier prints its
# status line, a test that does not prints SLOW at the period. The longest period in
# .config/nextest.toml (every profile and override CI can select) is 600 s, the SimpleXML
# GMP operator bundle that runs alone; the file sets
# no status level that hides SLOW lines (`ci` uses "slow", and the flag raises it to
# "pass"). test_nextest_periods_stay_within_the_silence_limit fails if a longer period is
# added. Twice that period, 1200 s, tolerates a loaded runner; a hung test still prints.
# Silence that long is the runner or nextest, not a test. The libtest helpers (pdo, curl,
# eval) print nothing while a test runs, so they get no silence watch.
MAX_SLOW_PERIOD_SECS = 600
SILENCE_LIMIT_SECS = 2 * MAX_SLOW_PERIOD_SECS
SILENT_STEP = "nextest silent"
# A nextest status line names its status first, then the time in brackets: `PASS [ 0.1s]`,
# `TRY 1 FAIL [ 2.0s]`, `FLAKY 2/2 [ 3.0s]`, `SIGSEGV [ 0.4s]`. Failure evidence is a
# whole status token at the start of the line (colour and indentation aside), never a
# substring: `PASS [ 0.1s] bin test_fail_closed` is not evidence.
FAILURE_STATUS = re.compile(
    rb"^\s*(?:TRY \d+ )?(?:FAIL|TIMEOUT|TMT|LEAK-FAIL|EXECFAIL|ABORT|FLAKY(?: \d+/\d+)?|SIG[A-Z0-9]+)"
    rb"\s+\[\s*[\d.]+s\]"
    rb"|^\s*Cancelling due to ")
MAX_LINE_BYTES = 8192


class Activity:
    """What the output watchers share: when anything last arrived, and whether it showed a failure."""

    def __init__(self):
        """Start the silence clock now, with no failure seen."""
        self.last = time.monotonic()
        self.failure = threading.Event()


class SetupStall(Exception):
    """A pre-test command exceeded its wall-clock limit and was killed."""

    def __init__(self, step):
        """Carry the step name that the workflow reads from the stall output."""
        super().__init__(step)
        self.step = step


# The child that execute() is running, so the cancellation handler knows what to kill.
CURRENT_CHILD = None


def signal_group(process, number):
    """Signal the child's process group; a vanished group is not an error."""
    # macOS answers EPERM, not ESRCH, for a group whose members are all zombies.
    try:
        os.killpg(process.pid, number)
    except (ProcessLookupError, PermissionError):
        pass


def wait_exit(process, seconds):
    """Poll for the child's exit. poll() never blocks on the waitpid lock, so this is
    safe to call from a signal handler that interrupted another wait on the same child."""
    end = time.monotonic() + seconds
    while process.poll() is None and time.monotonic() < end:
        time.sleep(0.01)


def terminate(process, grace=TERMINATE_GRACE_SECS):
    """End the child's whole process group: SIGTERM, a short grace, then SIGKILL."""
    signal_group(process, signal.SIGTERM)
    wait_exit(process, grace)
    signal_group(process, signal.SIGKILL)
    wait_exit(process, 5)


def cancel(number, _frame):
    """Forward a cancellation to the running child's group, then exit 128 + signal."""
    child = CURRENT_CHILD
    if child is not None:
        terminate(child)
    sys.exit(128 + number)


def install_cancellation_handlers():
    """Children run in their own session, so SIGTERM and SIGINT must be forwarded."""
    for number in (signal.SIGTERM, signal.SIGINT):
        signal.signal(number, cancel)


def stall(process, step, arguments, limit, grace):
    """Kill a stalled child, report the step on one line and raise the dedicated stall."""
    terminate(process, grace)
    print(f"Shard setup stalled: step '{step}' ({' '.join(str(arg) for arg in arguments)}) "
          f"exceeded {limit} s; handing the shard to the recovery runner", flush=True)
    raise SetupStall(step)


def go_silent(process, arguments, silence, activity, grace):
    """The run printed nothing for `silence` seconds after its header: hand it over or fail it.

    Handed over (a SetupStall named SILENT_STEP) only when the output so far holds no failure
    evidence. With evidence the run may be a real failure that the recovery runner would
    retry into a pass, so it is killed and fails like any failed run.

    The decision is made on a snapshot of the failure state taken before any signal is
    sent. nextest answers our SIGTERM with a `Cancelling due to signal` line, which the
    reader matches as failure evidence; reading the flag after terminate() would turn every
    silent run into a failure. A real failure line that arrived before the snapshot is
    counted (the run was silent for the whole limit, so the reader has long drained the
    pipe); anything written after it is a reaction to our own stop and is ignored.
    """
    failed = activity.failure.is_set()
    terminate(process, grace)
    command = " ".join(str(arg) for arg in arguments)
    if failed:
        print(f"Shard run silent for {silence} s ({command}), but its output already shows a "
              f"failure (FAIL, TIMEOUT, signal, LEAK-FAIL, FLAKY or a cancellation); not handing "
              f"it to the recovery runner", flush=True)
        raise subprocess.CalledProcessError(1, arguments)
    print(f"Shard run silent for {silence} s after its first test started ({command}); no "
          f"failure in the output, handing the shard to the recovery runner", flush=True)
    raise SetupStall(SILENT_STEP)


def note_failures(pending, chunk, activity):
    """Scan the complete lines of a stream for failure evidence; return the unfinished line."""
    lines = (pending + chunk).split(b"\n")
    for line in lines[:-1]:
        if FAILURE_STATUS.search(ANSI.sub(b"", line)):
            activity.failure.set()
    return lines[-1][-MAX_LINE_BYTES:]


def forward(descriptor, sink, started, activity=None):
    """Copy one child stream chunk by chunk, unchanged, and signal the nextest run header.

    Reads the raw descriptor, with no Python buffer or lock, so a reader that stays blocked
    because an orphan holds the pipe open never blocks anyone else. The marker is searched
    in a sliding window, so a header split between two reads is still found. With an
    activity, every read restarts the silence clock and every complete line is checked for
    failure evidence.
    """
    window = b""
    pending = b""
    while True:
        chunk = os.read(descriptor, 65536)
        if not chunk:
            return
        sink.write(chunk)
        sink.flush()
        if activity is not None:
            activity.last = time.monotonic()
            pending = note_failures(pending, chunk, activity)
        if not started.is_set():
            # Search the previous tail plus the whole new chunk, then keep a tail long
            # enough for a header or colour sequence split between two reads.
            data = window + chunk
            if START_MARKER.search(ANSI.sub(b"", data)):
                started.set()
            window = data[-512:]


def execute(arguments, env, limit=None, watch=False, step=None, grace=TERMINATE_GRACE_SECS,
            out=None, err=None, drain=2.0, silence=None):
    """Run one command in its own process group; limit bounds a setup command's duration.

    With watch, the limit is a startup watchdog only: the child's output is forwarded and
    the run is a stall if nextest's run header has not appeared within limit seconds. With
    silence, a run that then prints nothing for that many seconds is handed over, or failed
    when its output already shows a failure (go_silent).
    """
    arguments = [str(arg) for arg in arguments]
    step = step or arguments[0]
    if limit is None and not watch:
        subprocess.run(arguments, env=env, check=True)
        return
    global CURRENT_CHILD
    if not watch:
        process = CURRENT_CHILD = subprocess.Popen(arguments, env=env, start_new_session=True)
        try:
            code = process.wait(timeout=limit)
        except subprocess.TimeoutExpired:
            stall(process, step, arguments, limit, grace)
        finally:
            CURRENT_CHILD = None
        if code:
            raise subprocess.CalledProcessError(code, arguments)
        return
    out = out or sys.stdout.buffer
    err = err or sys.stderr.buffer
    process = CURRENT_CHILD = subprocess.Popen(arguments, env=env, start_new_session=True,
                                               stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    started = threading.Event()
    activity = Activity() if silence else None
    readers = [threading.Thread(target=forward, args=(stream.fileno(), sink, started, activity), daemon=True)
               for stream, sink in ((process.stdout, out), (process.stderr, err))]
    for reader in readers:
        reader.start()
    deadline = time.monotonic() + limit
    try:
        while not started.is_set() and process.poll() is None:
            if time.monotonic() >= deadline:
                stall(process, step, arguments, limit, grace)
            started.wait(0.02)
        # Poll rather than block in wait(): a cancellation handler must be able to reap too.
        while process.poll() is None:
            if activity is not None and time.monotonic() - activity.last >= silence:
                go_silent(process, arguments, silence, activity, grace)
            time.sleep(0.05)
        code = process.returncode
    finally:
        CURRENT_CHILD = None
        # An orphan that inherited a pipe can keep it open after nextest exited. Give the
        # readers a short time to drain what was written, then leave a still-blocked daemon
        # reader and its stream alone: closing a stream another thread reads would hang.
        for reader, stream in zip(readers, (process.stdout, process.stderr)):
            reader.join(timeout=drain)
            if not reader.is_alive():
                stream.close()
    if code:
        raise subprocess.CalledProcessError(code, arguments)


def native_cache_root(env):
    """Resolve the native cache root with the precedence of CacheLayout::from_values."""
    native = env.get("ELEPHC_NATIVE_CACHE")
    if native is not None:
        selected = Path(native) if native else None
    elif env.get("XDG_CACHE_HOME"):
        selected = Path(env["XDG_CACHE_HOME"]) / "elephc/native"
    elif env.get("HOME"):
        selected = Path(env["HOME"]) / ".cache/elephc/native"
    else:
        selected = None
    if selected is None:
        return None
    return selected if selected.is_absolute() else Path.cwd() / selected


def artifact_dirs(env, target):
    """List the fingerprint-level artifact directories of one target as path-part tuples.

    The layout is package/version/r<recipe>/<source sha256>/<target>/<abi>/<fingerprint>.
    """
    root = native_cache_root(env)
    if root is None:
        return set()
    found = set()
    for path in (root / "artifacts").glob("*/*/r*/*/*/*/*"):
        parts = path.relative_to(root / "artifacts").parts
        if parts[4] == target and re.fullmatch(r"[0-9a-f]{64}", parts[6]) and path.is_dir():
            found.add(parts)
    return found


def rebuilt_packages(before, after):
    """Name the packages whose cached artifact was present before but got a second fingerprint."""
    known = {parts[:6] for parts in before}
    return sorted({parts[0] for parts in after - before if parts[:6] in known})


def fingerprint_environment_lines(env):
    """Format the environment values the native toolchain fingerprint hashes, one per line.

    Temporary directories are not included. They vary per GitHub-hosted macOS image
    and do not change the retained static archives (native_deps::toolchain).
    """
    return "\n".join(f"{name}={env.get(name, '')}" for name in ("PATH", "SYSTEMROOT"))


def check_native_reuse(before, after, env):
    """Fail when restored native artifacts were rebuilt under another toolchain fingerprint.

    A compiler or Apple SDK change is a different Actions cache key
    (native_toolchain_stamp.py), so this job would not have restored the other
    toolchain's artifacts. A second fingerprint under the same key means PATH or
    SYSTEMROOT diverged from the producer.
    """
    rebuilt = rebuilt_packages(before, after)
    if rebuilt:
        values = fingerprint_environment_lines(env)
        raise ValueError(
            f"Managed native packages restored from the cache were rebuilt in this shard: "
            f"{', '.join(rebuilt)}. The producer's toolchain fingerprint differs from the "
            f"shard's, so the restored artifacts cannot be used. The fingerprint covers the "
            f"C compiler, archiver, ranlib, Apple SDK, PATH and SYSTEMROOT. Temporary "
            f"directories are not included, and the cache key stamps the compiler and SDK, "
            f"so this failure means PATH or SYSTEMROOT diverged. Compare the producer's "
            f"environment (ci-build-host.yml, the steps before 'Materialize managed native "
            f"...') with the shard's, including the directory added by forbid-consumer-builds "
            f"and, on macOS, the install-action directory published by the producer's "
            f"cargo-nextest step (see test-shard-attempt).\nShard environment:\n{values}")
    cold = sorted({parts[0] for parts in after - before})
    if cold:
        print(f"Managed native packages without a cached artifact were built in this shard: {', '.join(cold)}")
    else:
        print("Managed native packages were reused from the restored cache.")


def run(family, target, shard, count, root, env):
    """Preserve filters, worker limits, native setup and the single-process helpers."""
    root = Path(root)
    extracted = root / "nextest"
    extracted.mkdir(parents=True, exist_ok=True)
    common = [root / "cargo-nextest", "nextest", "run", "--profile", "ci",
              "--archive-file", root / "nextest-archive.tar.zst", "--workspace-remap", ".",
              "--extract-to", extracted, "--extract-overwrite"]
    env = dict(env)
    env["ELEPHC_TEST_PREBUILT_BRIDGES"] = "1"
    macos = target == "macos-aarch64"
    if family == "pdo":
        env.update(CARGO_NET_OFFLINE="true", ELEPHC_TEST_PREBUILT_BRIDGES="1")
    if family == "curl":
        cache = root / "elephc-native"
        cache.mkdir(parents=True, exist_ok=True)
        execute(["tar", "-xzf", root / f"managed-native-curl-{target}.tar.gz",
                 "-C", cache, "--strip-components=1"], env,
                limit=EXTRACT_LIMIT_SECS, step="curl native cache extraction")
    if family in {"codegen", "pdo", "curl", "eval"}:
        execute(common + ["--no-run", "-E", "binary(/^codegen_tests_/)"], env,
                limit=EXTRACT_LIMIT_SECS, step="test archive extraction")
    compiler = extracted / "target/debug/elephc"
    if family == "codegen":
        print(fingerprint_environment_lines(env))
        native_before = artifact_dirs(env, target)
        execute([compiler, "native", "install", "--locked", "--target", target,
                 "--manifest-path", "examples/xml/elephc.toml"], env,
                limit=INSTALL_LIMIT_SECS, step="native install xml")
        if not macos:
            for tool in ("m4", "gdb"):
                if not shutil.which(tool):
                    raise ValueError(f"CI image is missing preinstalled {tool}")
        for example in ("gmp", "openssl-cipher", "fileinfo", "tidy", "zip", "sodium", "intl"):
            execute([compiler, "native", "install", "--locked", "--target", target,
                     "--manifest-path", f"examples/{example}/elephc.toml"], env,
                    limit=INSTALL_LIMIT_SECS, step=f"native install {example}")
        check_native_reuse(native_before, artifact_dirs(env, target), env)
        env.update({f"ELEPHC_TEST_REQUIRE_{package}_NATIVE": "1"
                    for package in ("XML", "GMP", "FILEINFO", "OPENSSL", "TIDY", "ZIP", "SODIUM", "INTL")})
        phases = json.loads(Path("scripts/ci/shard_fixture_phases.json").read_text())
        env["ELEPHC_FIXTURE_PHASE_TIMING"] = phases["macos" if macos else "linux"]
    if family == "curl":
        env["ELEPHC_NATIVE_CACHE"] = str(cache)
        execute([compiler, "native", "install", "--locked", "--offline", "--target", target,
                 "--manifest-path", "examples/curl-get/elephc.toml"], env,
                limit=INSTALL_LIMIT_SECS, step="native install curl-get")
        env["ELEPHC_TEST_BINARY_TIMEOUT_SECS"] = "120"
    if family in {"codegen", "pdo", "curl", "eval"}:
        env.update(CARGO_NET_OFFLINE="true", ELEPHC_TEST_PREBUILT_BRIDGES="1")
    if family in {"pdo", "curl", "eval"}:
        # The codegen suite is split by domain: eval owns its own binary, and every
        # database/cURL bridge module lives in the extension binary.
        owner = "codegen_tests_eval" if family == "eval" else "codegen_tests_ext"
        binaries = [path for path in (extracted / "target/debug/deps").glob(f"{owner}-*")
                    if path.is_file() and os.access(path, os.X_OK)]
        if len(binaries) != 1:
            raise ValueError(f"Expected one archived {owner} executable, found {len(binaries)}")
        if family == "eval":
            env.update(EVAL_SHARD_NEXTEST_BIN=str(root / "cargo-nextest"),
                       EVAL_SHARD_NEXTEST_ARCHIVE=str(root / "nextest-archive.tar.zst"),
                       EVAL_SHARD_NEXTEST_EXTRACT_DIR=str(extracted),
                       EVAL_SHARD_JUNIT_FILE="target/nextest/ci/junit-pass1.xml")
            if macos:
                # The heaviest `codegen::eval*` cases lower the catalog for 324-430s here.
                # Let the single-process pass finish them instead of forcing a duplicate
                # nextest pass that hits the same per-test budget.
                env.setdefault("EVAL_SHARD_STALL_TIMEOUT", "720")
        # Watched for libtest's first line like the nextest families are for theirs: a
        # helper that never gets its tests started is a stall, not a test result.
        execute(["bash", f"scripts/ci/run_{family}_codegen_shard.sh", binaries[0], shard, count], env,
                limit=HELPER_START_LIMIT_SECS, watch=True, step=f"{family} test startup")
        return
    workers = {"non-codegen": 3 if macos else 4, "cli": 2, "web": 1,
               "codegen": 3 if macos else 4}[family]
    arguments = common + ["-E", FILTERS[family], "--partition", f"hash:{shard}/{count}"]
    # Every family prints one status line per finished test, which is what bounds the
    # silence of a healthy run (SILENCE_LIMIT_SECS).
    arguments += ["--status-level", "pass"]
    execute(arguments + ["--no-fail-fast", "--retries", "1", "--flaky-result", "pass", "-j", workers], env,
            limit=START_LIMIT_SECS, watch=True, step="nextest startup", silence=SILENCE_LIMIT_SECS)


def main():
    """Run the shard; a pre-test stall is reported through GITHUB_OUTPUT and exits 0.

    Exit 0 keeps the job green so the recovery runner is allowed to start. The result
    step reads the `stalled` output and can never report such a shard as passed.
    """
    # Block-buffered prints reached the log after the nextest summary; keep the log in
    # execution order.
    sys.stdout.reconfigure(line_buffering=True)
    sys.stderr.reconfigure(line_buffering=True)
    install_cancellation_handlers()
    try:
        run(os.environ["FAMILY"], os.environ["TARGET"], os.environ["SHARD"],
            os.environ["SHARDS"], os.environ["RUNNER_TEMP"], os.environ)
    except SetupStall as stalled:
        with open(os.environ["GITHUB_OUTPUT"], "a") as stream:
            stream.write(f"stalled={stalled.step}\n")


if __name__ == "__main__":
    main()
