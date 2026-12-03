"""Run a native install and fail when it rebuilt a package the restored cache already held.

Usage: check_native_reuse.py TARGET -- COMMAND [ARGUMENT...]

The codegen shards do the same around their installs (run_test_shard.py). A job that
restores a native cache outside the shards wraps its install step in this script, so that
a PATH, TMPDIR, TMP or TEMP that differs from the producer's turns a silent rebuild into a
failure naming the package and the shard environment.
"""

import os
import subprocess
import sys

from run_test_shard import artifact_dirs, check_native_reuse, fingerprint_environment_lines


def main(arguments, env):
    """Run the command between two snapshots of the target's artifact directories."""
    if len(arguments) < 3 or arguments[1] != "--":
        print(__doc__.strip().splitlines()[2], file=sys.stderr)
        return 2
    target, command = arguments[0], arguments[2:]
    print(fingerprint_environment_lines(env), flush=True)
    before = artifact_dirs(env, target)
    completed = subprocess.run(command, env=env)
    if completed.returncode:
        return completed.returncode
    try:
        check_native_reuse(before, artifact_dirs(env, target), env)
    except ValueError as error:
        print(error, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:], dict(os.environ)))
