#!/usr/bin/env python3
"""Pull one digest-pinned elephc CI image, retrying transient registry failures."""

import re
import subprocess
import sys
import time

IMAGE_PATTERN = re.compile(r"^ghcr\.io/illegalstudio/elephc-ci@sha256:[0-9a-f]{64}$")
ATTEMPTS = 5
BASE_DELAY_SECONDS = 5
MAX_DELAY_SECONDS = 80


def pull_image(image, run=None, pause=time.sleep, attempts=ATTEMPTS,
               base_delay=BASE_DELAY_SECONDS, max_delay=MAX_DELAY_SECONDS):
    """Pull `image` up to five times. Waits between failures are 5s, 10s, 20s, and 40s.

    The delay doubles and is capped at 80s. The image must be
    `ghcr.io/illegalstudio/elephc-ci@sha256:<64 hex>`. A tag or foreign registry is
    rejected before Docker runs. Only a non-zero `docker pull` is retried; the last
    failure is re-raised.
    """
    if not IMAGE_PATTERN.fullmatch(image):
        raise ValueError("Expected an immutable repository CI image digest")
    if run is None:
        def run():
            subprocess.run(["docker", "pull", image], check=True)
    delay = base_delay
    last_error = None
    for attempt in range(1, attempts + 1):
        try:
            run()
            return
        except subprocess.CalledProcessError as error:
            last_error = error
            if attempt == attempts:
                break
            print(
                f"docker pull attempt {attempt} failed for {image}; retrying in {delay}s",
                file=sys.stderr,
            )
            pause(delay)
            delay = min(delay * 2, max_delay)
    raise last_error


def main(argv):
    """Pull the single image named on the command line."""
    if len(argv) != 2:
        print("usage: pull_ci_image.py IMAGE", file=sys.stderr)
        return 2
    try:
        pull_image(argv[1])
    except ValueError as error:
        print(error, file=sys.stderr)
        return 2
    except subprocess.CalledProcessError as error:
        return error.returncode or 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
