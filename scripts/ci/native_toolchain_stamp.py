#!/usr/bin/env python3
"""Stamp the C toolchain inputs that select native artifact bytes.

The Actions cache key includes this stamp so a compiler, archiver, ranlib, or
Apple SDK change is a clean cache miss. The stamp deliberately excludes PATH
and temporary directories. PATH drift between a producer and a shard stays a
hard failure in run_test_shard.check_native_reuse. Temporary directories are
not part of the native toolchain fingerprint
(src/native_deps/toolchain.rs, FINGERPRINT_ENV_VARS).

Version probes follow toolchain.rs: whitespace is collapsed, `--version` is
tried before `-V`, and a tool with no version output contributes its
executable SHA-256.

Called from the native cache steps in ci-build-host.yml, ci.yml,
ios-curl-live.yml, and cache-codegen-native.
"""

import argparse
import hashlib
import os
import shutil
import subprocess
import sys


APPLE_SDK = {
    "macos-aarch64": "macosx",
    "ios-arm64": "iphoneos",
    "ios-sim-arm64": "iphonesimulator",
}


def normalize(text):
    """Collapse whitespace the way toolchain.rs normalized_output does."""
    return " ".join(text.split())


def select_tool(tool, target, env):
    """Apply the production target-specific, then generic, then bare-name precedence."""
    suffix = target.replace("-", "_").upper()
    for name in (f"ELEPHC_NATIVE_{tool}_{suffix}", f"ELEPHC_NATIVE_{tool}"):
        if name not in env:
            continue
        value = env[name]
        if value == "":
            raise ValueError(f"{name} must not be empty")
        return value
    return tool.lower()


def version_text(command, run):
    """Return the normalized version, or the executable hash when neither probe works."""
    for flag in ("--version", "-V"):
        code, text = run([command, flag])
        if code == 0:
            normalized = normalize(text)
            if normalized:
                return normalized
    return "binary-sha256=" + hashlib.sha256(executable_bytes(command)).hexdigest()


def executable_bytes(command):
    """Read the tool the version probe would have executed."""
    path = command if os.path.isabs(command) or os.sep in command else shutil.which(command)
    if not path:
        raise ValueError(f"cannot resolve native tool {command}")
    with open(path, "rb") as stream:
        return stream.read()


def toolchain_stamp(target, env, run):
    """Hash the compiler tuple, tool versions, and Apple SDK for one Elephc target.

    `env` is only consulted for ELEPHC_NATIVE_* overrides. PATH, TMPDIR, TMP,
    and TEMP do not change the stamp.
    """
    cc = select_tool("CC", target, env)
    ar = select_tool("AR", target, env)
    ranlib = select_tool("RANLIB", target, env)
    code, tuple_text = run([cc, "-dumpmachine"])
    if code != 0:
        raise ValueError(f"cannot read the compiler tuple from {cc}")
    sdk = ""
    sdk_name = APPLE_SDK.get(target)
    if sdk_name:
        code, sdk_text = run(["xcrun", "--sdk", sdk_name, "--show-sdk-version"])
        if code != 0:
            raise ValueError(f"cannot read the {sdk_name} SDK version")
        sdk = normalize(sdk_text)
    payload = "\n".join((
        f"tuple={normalize(tuple_text)}",
        f"cc-version={version_text(cc, run)}",
        f"ar-version={version_text(ar, run)}",
        f"ranlib-version={version_text(ranlib, run)}",
        f"sdk={sdk}",
    )) + "\n"
    return hashlib.sha256(payload.encode()).hexdigest()


def process_run(args):
    """Run one probe and return its exit code plus combined output."""
    result = subprocess.run(args, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    return result.returncode, result.stdout


def main(argv=None):
    """Print the stamp. `--github-output` writes a `stamp=` line for GITHUB_OUTPUT."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", required=True)
    parser.add_argument("--github-output", action="store_true")
    args = parser.parse_args(argv)
    stamp = toolchain_stamp(args.target, os.environ, process_run)
    if args.github_output:
        print(f"stamp={stamp}")
    else:
        print(stamp)
    return 0


if __name__ == "__main__":
    sys.exit(main())
