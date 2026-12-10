"""Check bounded retries for digest-pinned CI image pulls."""

import subprocess
import unittest

from pull_ci_image import ATTEMPTS, BASE_DELAY_SECONDS, MAX_DELAY_SECONDS, pull_image

IMAGE = "ghcr.io/illegalstudio/elephc-ci@sha256:" + "ab" * 32


class PullCiImage(unittest.TestCase):
    """Exercise the pull helper without a registry or a Docker daemon."""

    def test_rejects_a_moving_tag_before_docker_runs(self):
        """A tag, a foreign image, or a short digest never reaches docker pull."""
        calls = []

        def run():
            calls.append(1)

        for image in (
            "ghcr.io/illegalstudio/elephc-ci:latest",
            "ghcr.io/illegalstudio/elephc-ci@sha256:" + "a" * 63,
            "example.invalid/elephc-ci@sha256:" + "a" * 64,
            "",
        ):
            with self.subTest(image=image):
                with self.assertRaises(ValueError):
                    pull_image(image, run=run, pause=lambda _delay: None)
        self.assertEqual(calls, [])

    def test_retries_with_exponential_backoff_then_succeeds(self):
        """Two registry failures wait 5s and 10s, and the third pull is kept."""
        calls = []
        delays = []

        def run():
            calls.append(len(calls) + 1)
            if len(calls) < 3:
                raise subprocess.CalledProcessError(1, ["docker", "pull", IMAGE])

        pull_image(IMAGE, run=run, pause=delays.append)
        self.assertEqual(calls, [1, 2, 3])
        self.assertEqual(delays, [5, 10])

    def test_stops_after_five_attempts_and_caps_the_delay_at_eighty_seconds(self):
        """The fifth failure is returned. A longer budget still cannot wait past 80s."""
        delays = []

        def fail():
            raise subprocess.CalledProcessError(1, ["docker", "pull", IMAGE])

        with self.assertRaises(subprocess.CalledProcessError) as raised:
            pull_image(IMAGE, run=fail, pause=delays.append)
        self.assertEqual(raised.exception.returncode, 1)
        self.assertEqual(delays, [5, 10, 20, 40])
        self.assertEqual(ATTEMPTS, 5)
        self.assertEqual(BASE_DELAY_SECONDS, 5)
        self.assertEqual(MAX_DELAY_SECONDS, 80)

        longer = []
        with self.assertRaises(subprocess.CalledProcessError):
            pull_image(IMAGE, run=fail, pause=longer.append, attempts=7)
        self.assertEqual(longer, [5, 10, 20, 40, 80, 80])


if __name__ == "__main__":
    unittest.main()
