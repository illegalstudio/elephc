#!/usr/bin/env python3
"""Differential gate: the same PHP file under php-cli and under elephc, byte-exact.

For every FILE given, the gate:

1. runs FILE under php-cli, capturing stdout bytes and the exit code;
2. compiles FILE with elephc into a scratch directory and runs the produced binary,
   capturing stdout bytes and the exit code;
3. reports PASS only when BOTH the stdout bytes and the exit code match.

A file php-cli runs but elephc refuses to compile is a FAIL (checker regression).
A file that compiles but crashes (signal) or prints different bytes is a FAIL
(miscompile). stderr of both runs is captured and printed on FAIL for diagnosis.

Usage:
    scripts/diff-gate.py FILE... [--elephc BIN] [--php BIN] [--keep] [--verbose]

Each FILE is compiled and run with the working directory set to the file's own
directory, so relative includes and composer autoloads resolve the way they do
when the file is built by hand from its project root. The scratch directory is
removed unless --keep is given.
"""

from __future__ import annotations

import argparse
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path


def run(command: list[str], cwd: Path) -> subprocess.CompletedProcess[bytes]:
    """Runs ``command`` in ``cwd``, capturing stdout, stderr and the exit code."""
    return subprocess.run(command, cwd=cwd, capture_output=True, timeout=300)


def describe(result: subprocess.CompletedProcess[bytes]) -> str:
    """One-line description of a run: exit code, or the signal that killed it."""
    if result.returncode < 0:
        return f"signal {-result.returncode}"
    return f"exit {result.returncode}"


def gate_file(file: Path, elephc: str, php: str, scratch: Path, verbose: bool) -> bool:
    """Gates one file; returns True when elephc matches php-cli byte-exactly."""
    work = scratch / file.stem
    work.mkdir(parents=True, exist_ok=True)
    binary = work / file.stem

    php_run = run([php, file.name], cwd=file.parent)
    build = run([elephc, "build", file.name, "-o", str(binary)], cwd=file.parent)
    if build.returncode != 0:
        print(f"FAIL {file}: elephc refused to compile (exit {build.returncode})")
        diagnostic = build.stdout.decode(errors="replace") + build.stderr.decode(errors="replace")
        for line in diagnostic.splitlines()[:25]:
            print(f"       {line}")
        return False

    elephc_run = run([str(binary)], cwd=file.parent)
    stdout_match = elephc_run.stdout == php_run.stdout
    code_match = elephc_run.returncode == php_run.returncode
    if stdout_match and code_match:
        print(f"PASS {file} ({describe(php_run)}, {len(php_run.stdout)} stdout bytes)")
        if verbose:
            diagnostic = build.stdout.decode(errors="replace") + build.stderr.decode(errors="replace")
            for line in diagnostic.splitlines()[:25]:
                print(f"       {line}")
        return True

    print(f"FAIL {file}")
    print(f"       php-cli:  {describe(php_run)}, {len(php_run.stdout)} stdout bytes")
    print(f"       elephc:   {describe(elephc_run)}, {len(elephc_run.stdout)} stdout bytes")
    if not stdout_match:
        print(f"       php-cli stdout:  {php_run.stdout!r}")
        print(f"       elephc stdout:   {elephc_run.stdout!r}")
    if not code_match:
        php_err = php_run.stderr.decode(errors="replace").splitlines()
        elephc_err = elephc_run.stderr.decode(errors="replace").splitlines()
        for line in php_err[:10]:
            print(f"       php-cli stderr:  {line}")
        for line in elephc_err[:10]:
            print(f"       elephc stderr:   {line}")
    return False


def main() -> int:
    """Parses arguments, gates every file, returns 0 when all pass, 1 otherwise."""
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("files", type=Path, nargs="+", help="PHP files to gate")
    parser.add_argument("--elephc", default="elephc", help="the elephc binary (default: from PATH)")
    parser.add_argument("--php", default="/opt/homebrew/bin/php", help="the php-cli binary")
    parser.add_argument("--keep", action="store_true", help="keep the scratch directory")
    parser.add_argument("--verbose", action="store_true", help="print compiler output even on PASS")
    args = parser.parse_args()

    # Each file builds and runs with the working directory set to the file's own
    # directory, so tool paths given relative to the caller must be made absolute here.
    elephc = str(Path(args.elephc).resolve()) if os.sep in args.elephc else args.elephc
    php = str(Path(args.php).resolve()) if os.sep in args.php else args.php

    failures = 0
    scratch = Path(tempfile.mkdtemp(prefix="diff-gate-"))
    try:
        for file in args.files:
            file = file.resolve()
            if not file.is_file():
                print(f"FAIL {file}: no such file")
                failures += 1
                continue
            if not gate_file(file, elephc, php, scratch, args.verbose):
                failures += 1
    finally:
        if args.keep:
            print(f"scratch kept at {scratch}")
        else:
            shutil.rmtree(scratch, ignore_errors=True)

    total = len(args.files)
    print(f"\n{total - failures}/{total} passed")
    return 0 if failures == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
