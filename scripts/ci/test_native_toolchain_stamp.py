"""The native cache stamp ignores temp directories and is wired into every artifact key."""

import hashlib
import os
from pathlib import Path
import unittest

import native_toolchain_stamp as stamp


ROOT = Path(__file__).resolve().parents[2]
WORKFLOWS = ROOT / ".github"


class StampPayload(unittest.TestCase):
    """Probe the same compiler inputs the Rust fingerprint hashes, and nothing volatile."""

    def run_of(self, responses):
        """Answer probes from a table of argument tuples."""
        def run(args):
            """Return the canned exit code and text for one probe."""
            key = tuple(args)
            if key not in responses:
                raise AssertionError(f"unexpected probe {args}")
            return responses[key]
        return run

    def test_temp_directories_and_path_do_not_change_the_stamp(self):
        """Two macOS images with the same Xcode and different TMPDIR share a stamp."""
        responses = {
            ("cc", "-dumpmachine"): (0, "arm64-apple-darwin24.6.0\n"),
            ("cc", "--version"): (0, "Apple clang version 17.0.0\n  Target: arm64\n"),
            ("ar", "--version"): (1, ""),
            ("ar", "-V"): (0, "Apple LLVM version 17.0.0\n"),
            ("ranlib", "--version"): (0, "Apple ranlib\n"),
            ("xcrun", "--sdk", "macosx", "--show-sdk-version"): (0, "15.5\n"),
        }
        base = {"PATH": "/usr/bin", "TMPDIR": "/var/folders/9d/x/T/", "TMP": "", "TEMP": ""}
        other = {"PATH": "/opt/other:/usr/bin", "TMPDIR": "/var/folders/h1/y/T/", "TMP": "/tmp", "TEMP": "/tmp"}
        self.assertEqual(
            stamp.toolchain_stamp("macos-aarch64", base, self.run_of(responses)),
            stamp.toolchain_stamp("macos-aarch64", other, self.run_of(responses)))

    def test_a_compiler_or_sdk_change_changes_the_stamp(self):
        """Those are the image-rollout inputs that must miss the Actions cache."""
        def responses(cc_version, sdk):
            """Build one probe table for a compiler and SDK pair."""
            return {
                ("cc", "-dumpmachine"): (0, "arm64-apple-darwin24.6.0"),
                ("cc", "--version"): (0, cc_version),
                ("ar", "--version"): (0, "ar 1"),
                ("ranlib", "--version"): (0, "ranlib 1"),
                ("xcrun", "--sdk", "macosx", "--show-sdk-version"): (0, sdk),
            }
        old = stamp.toolchain_stamp("macos-aarch64", {}, self.run_of(responses("clang 17", "15.5")))
        new_cc = stamp.toolchain_stamp("macos-aarch64", {}, self.run_of(responses("clang 18", "15.5")))
        new_sdk = stamp.toolchain_stamp("macos-aarch64", {}, self.run_of(responses("clang 17", "16.0")))
        self.assertNotEqual(old, new_cc)
        self.assertNotEqual(old, new_sdk)

    def test_linux_does_not_query_an_apple_sdk(self):
        """A Linux stamp is the compiler and archive tools only."""
        responses = {
            ("cc", "-dumpmachine"): (0, "x86_64-linux-gnu"),
            ("cc", "--version"): (0, "gcc 13"),
            ("ar", "--version"): (0, "GNU ar 2.42"),
            ("ranlib", "--version"): (0, "GNU ranlib 2.42"),
        }
        stamp.toolchain_stamp("linux-x86_64", {"TMPDIR": "/tmp"}, self.run_of(responses))

    def test_ios_queries_the_target_sdk(self):
        """Device and simulator SDKs are different stamp inputs, matching apple_sdk_name."""
        seen = []

        def run(args):
            """Record xcrun and answer every probe."""
            seen.append(tuple(args))
            if args[:2] == ["xcrun", "--sdk"]:
                return 0, "18.5\n"
            if args[-1] == "-dumpmachine":
                return 0, "arm64-apple-ios13.0-simulator\n"
            return 0, "clang\n"

        stamp.toolchain_stamp("ios-sim-arm64", {}, run)
        self.assertIn(("xcrun", "--sdk", "iphonesimulator", "--show-sdk-version"), seen)
        self.assertNotIn(("xcrun", "--sdk", "macosx", "--show-sdk-version"), seen)

    def test_version_falls_back_to_dash_v_then_the_executable_hash(self):
        """Match toolchain.rs when --version fails or is empty."""
        binary = ROOT / "scripts/ci/native_toolchain_stamp.py"
        responses = {
            ("cc", "-dumpmachine"): (0, "tuple"),
            ("cc", "--version"): (0, "clang"),
            ("ar", "--version"): (0, "   \n"),
            ("ar", "-V"): (0, "bsd ar"),
            (str(binary), "--version"): (1, "no"),
            (str(binary), "-V"): (1, "no"),
        }
        env = {"ELEPHC_NATIVE_RANLIB": str(binary)}
        digest = stamp.toolchain_stamp("linux-aarch64", env, self.run_of(responses))
        payload_prefix = "binary-sha256=" + hashlib.sha256(binary.read_bytes()).hexdigest()
        # The hash covers the payload, so recompute it the same way to lock the fallback in.
        payload = "\n".join((
            "tuple=tuple",
            "cc-version=clang",
            "ar-version=bsd ar",
            f"ranlib-version={payload_prefix}",
            "sdk=",
        )) + "\n"
        self.assertEqual(digest, hashlib.sha256(payload.encode()).hexdigest())

    def test_an_empty_override_is_rejected(self):
        """An empty ELEPHC_NATIVE_CC must not fall through to the bare tool."""
        with self.assertRaises(ValueError):
            stamp.toolchain_stamp("linux-x86_64", {"ELEPHC_NATIVE_CC": ""}, self.run_of({}))

    def test_whitespace_normalization_matches_split_join(self):
        """Rust normalized_output joins split_whitespace with a single space."""
        self.assertEqual(stamp.normalize("Apple  clang\n\tversion   17\n"), "Apple clang version 17")


class CacheKeys(unittest.TestCase):
    """Every restored native artifact key must miss when the compiler or SDK changes."""

    def keys(self, path):
        """Return cache key lines and restore-key prefix lines from one workflow file."""
        lines = path.read_text().splitlines()
        found = []
        restoring = False
        for line in lines:
            stripped = line.strip()
            if stripped.startswith("key:") and "-native-" in stripped:
                found.append(("key", stripped))
                restoring = False
            elif stripped == "restore-keys: |":
                restoring = True
            elif restoring and stripped and not stripped.startswith("#"):
                if stripped.startswith("-") or ":" in stripped.split()[0]:
                    restoring = False
                elif "native-" in stripped:
                    found.append(("restore", stripped))
            else:
                if stripped.startswith("- name:") or stripped.startswith("uses:"):
                    restoring = False
        return found

    def test_artifact_keys_stamp_the_toolchain_except_release_probes(self):
        """Release probes check out an older SHA, so their keys stay a static bust."""
        offenders = []
        for path in WORKFLOWS.rglob("*.yml"):
            if path.name in ("nightly.yml", "release.yml"):
                continue
            for kind, line in self.keys(path):
                if "verify-native-" in line or "native-sources-" in line:
                    continue
                if "outputs.stamp" not in line or "-fp2-" not in line:
                    offenders.append(f"{path.relative_to(ROOT)}: {line}")
        self.assertEqual(offenders, [])

    def test_shared_producer_and_consumer_keys_evaluate_equal(self):
        """The archive job and its consumers must restore the same object."""
        host = (WORKFLOWS / "workflows/ci-build-host.yml").read_text()
        shard = (WORKFLOWS / "actions/cache-codegen-native/action.yml").read_text()
        corpus = (WORKFLOWS / "workflows/ci.yml").read_text()

        def normalize(text, target):
            """Erase the step id and the target expression."""
            return (text
                    .replace("${{ steps.native-toolchain.outputs.stamp }}", "STAMP")
                    .replace("${{ steps.stamp.outputs.stamp }}", "STAMP")
                    .replace("${{ inputs.target }}", target)
                    .replace("${{ hashFiles(", "HASH("))

        def key_line(text, prefix):
            """Return the single cache key line that starts with prefix."""
            matches = [line.strip() for line in text.splitlines()
                       if line.strip().startswith("key:") and prefix in line]
            self.assertEqual(len(matches), 1, prefix)
            return matches[0]

        for target in ("macos-aarch64", "linux-x86_64", "linux-aarch64"):
            for package in ("libxml2-native-v2", "libtidy-native-v2", "libzip-native-v3",
                            "libsodium-native-v2", "gmp-native-v2", "openssl-crypto-native-v2",
                            "icu-native"):
                producer = key_line(host, f"key: {package}-{target}-")
                consumer = key_line(shard, f"key: {package}-${{{{ inputs.target }}}}-")
                self.assertEqual(normalize(producer, target), normalize(consumer, target), package)
        for package in ("gmp-native-v2-linux-x86_64-", "libsodium-native-v2-linux-x86_64-"):
            self.assertEqual(
                normalize(key_line(host, f"key: {package}"), "linux-x86_64"),
                normalize(key_line(corpus, f"key: {package}"), "linux-x86_64"))


if __name__ == "__main__":
    unittest.main()
