"""Run the existing shard families identically on original and recovery runners."""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess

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


def execute(arguments, env):
    """Propagate every setup or test failure without retrying tests here."""
    subprocess.run([str(arg) for arg in arguments], env=env, check=True)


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
    """Format the environment values the native toolchain fingerprint hashes, one per line."""
    return "\n".join(f"{name}={env.get(name, '')}" for name in ("PATH", "TMPDIR", "TMP", "TEMP"))


def check_native_reuse(before, after, env):
    """Fail when restored native artifacts were rebuilt under another toolchain fingerprint."""
    rebuilt = rebuilt_packages(before, after)
    if rebuilt:
        values = fingerprint_environment_lines(env)
        raise ValueError(
            f"Managed native packages restored from the cache were rebuilt in this shard: "
            f"{', '.join(rebuilt)}. The producer's toolchain fingerprint differs from the "
            f"shard's, so the restored artifacts cannot be used. The fingerprint covers PATH, "
            f"TMPDIR, TMP and TEMP; compare the producer's environment (ci-build-host.yml, "
            f"the steps before 'Materialize managed native ...') with the shard's, including "
            f"the directory added by forbid-consumer-builds and, on macOS, the install-action "
            f"directory published by the producer's cargo-nextest step "
            f"(see test-shard-attempt).\nShard environment:\n{values}")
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
    macos = target == "macos-aarch64"
    if family == "pdo":
        env.update(CARGO_NET_OFFLINE="true", ELEPHC_TEST_PREBUILT_BRIDGES="1")
    if family == "curl":
        cache = root / "elephc-native"
        cache.mkdir(parents=True, exist_ok=True)
        execute(["tar", "-xzf", root / f"managed-native-curl-{target}.tar.gz",
                 "-C", cache, "--strip-components=1"], env)
    if family in {"codegen", "pdo", "curl", "eval"}:
        execute(common + ["--no-run", "-E", "binary(/^codegen_tests_/)"], env)
    compiler = extracted / "target/debug/elephc"
    if family == "codegen":
        print(fingerprint_environment_lines(env))
        native_before = artifact_dirs(env, target)
        execute([compiler, "native", "install", "--locked", "--target", target,
                 "--manifest-path", "examples/xml/elephc.toml"], env)
        if not macos:
            for tool in ("m4", "gdb"):
                if not shutil.which(tool):
                    raise ValueError(f"CI image is missing preinstalled {tool}")
        for example in ("gmp", "openssl-cipher", "fileinfo", "tidy", "zip", "sodium"):
            execute([compiler, "native", "install", "--locked", "--target", target,
                     "--manifest-path", f"examples/{example}/elephc.toml"], env)
        check_native_reuse(native_before, artifact_dirs(env, target), env)
        env.update({f"ELEPHC_TEST_REQUIRE_{package}_NATIVE": "1"
                    for package in ("XML", "GMP", "FILEINFO", "OPENSSL", "TIDY", "ZIP", "SODIUM")})
        phases = json.loads(Path("scripts/ci/shard_fixture_phases.json").read_text())
        env["ELEPHC_FIXTURE_PHASE_TIMING"] = phases["macos" if macos else "linux"]
    if family == "curl":
        env["ELEPHC_NATIVE_CACHE"] = str(cache)
        execute([compiler, "native", "install", "--locked", "--offline", "--target", target,
                 "--manifest-path", "examples/curl-get/elephc.toml"], env)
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
        execute(["bash", f"scripts/ci/run_{family}_codegen_shard.sh", binaries[0], shard, count], env)
        return
    workers = {"non-codegen": 3 if macos else 4, "cli": 2, "web": 1,
               "codegen": 3 if macos else 4}[family]
    arguments = common + ["-E", FILTERS[family], "--partition", f"hash:{shard}/{count}"]
    if family in {"non-codegen", "cli"}:
        arguments += ["--status-level", "pass"]
    execute(arguments + ["--no-fail-fast", "--retries", "1", "--flaky-result", "pass", "-j", workers], env)


if __name__ == "__main__":
    run(os.environ["FAMILY"], os.environ["TARGET"], os.environ["SHARD"],
        os.environ["SHARDS"], os.environ["RUNNER_TEMP"], os.environ)
