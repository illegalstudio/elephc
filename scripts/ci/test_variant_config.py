"""Specialized archives keep only schedulers that match the binaries they build."""

from pathlib import Path
import tomllib
import unittest

from prepare_variant_config import configure


SYNTHETIC = """
[[profile.default.overrides]]
filter = 'binary(elephc) and test(elephc_case)'
slow-timeout = { period = "60s", terminate-after = 2 }

[[profile.ci.overrides]]
filter = 'binary(codegen_tests_ext) and test(codegen_case)'
slow-timeout = { period = "60s", terminate-after = 2 }

[[profile.ci.overrides]]
filter = 'binary(/^codegen_tests_/) and test(codegen_regex_case)'
slow-timeout = { period = "60s", terminate-after = 2 }

[[profile.ci.overrides]]
filter = 'binary(integration) and test(integration_case)'
slow-timeout = { period = "60s", terminate-after = 2 }

[[profile.ci.overrides]]
filter = 'binary_id(elephc::integration) and test(integration_id_case)'
slow-timeout = { period = "60s", terminate-after = 2 }

[[profile.ci.overrides]]
filter = 'binary(nan_bool_coercion_tests) and test(stale_case)'
slow-timeout = { period = "60s", terminate-after = 2 }

[[profile.ci.overrides]]
filter = 'test(no_binary_case)'
slow-timeout = { period = "60s", terminate-after = 2 }
"""


def filters(text):
    """Return every override filter, preserving file order."""
    result = tomllib.loads(text)
    return [
        override["filter"]
        for profile in result["profile"].values()
        for override in profile.get("overrides", [])
    ]


class VariantConfigurationTests(unittest.TestCase):
    def test_release_frame_keeps_only_the_library_override(self):
        self.assertEqual(
            filters(configure(SYNTHETIC, "release-frame")),
            ["binary(elephc) and test(elephc_case)", "test(no_binary_case)"],
        )

    def test_curl_keeps_the_integration_overrides(self):
        self.assertEqual(
            filters(configure(SYNTHETIC, "curl")),
            [
                "binary(elephc) and test(elephc_case)",
                "binary(integration) and test(integration_case)",
                "binary_id(elephc::integration) and test(integration_id_case)",
                "test(no_binary_case)",
            ],
        )

    def test_pdo_keeps_codegen_tests_ext(self):
        self.assertEqual(
            filters(configure(SYNTHETIC, "pdo")),
            [
                "binary(elephc) and test(elephc_case)",
                "binary(codegen_tests_ext) and test(codegen_case)",
                "binary(/^codegen_tests_/) and test(codegen_regex_case)",
                "test(no_binary_case)",
            ],
        )

    def test_tools_preserves_every_override(self):
        self.assertEqual(len(filters(configure(SYNTHETIC, "tools"))), 7)

    def test_only_archive_inclusions_change_for_tools(self):
        root = Path(__file__).resolve().parents[2]
        source = (root / ".config/nextest.toml").read_text()
        original = tomllib.loads(source)
        original["profile"]["ci"].pop("archive", None)
        result = tomllib.loads(configure(source, "tools"))
        result["profile"]["ci"].pop("archive", None)
        self.assertEqual(result, original)

    def test_pdo_archive_inclusions_keep_every_non_oniguruma_entry(self):
        root = Path(__file__).resolve().parents[2]
        source = (root / ".config/nextest.toml").read_text()
        original = tomllib.loads(source)
        includes = original["profile"]["ci"].pop("archive")["include"]
        result = tomllib.loads(configure(source, "pdo"))
        actual = result["profile"]["ci"].pop("archive", {}).get("include", [])
        self.assertEqual(
            actual,
            [item for item in includes if item["path"] != "debug/elephc-oniguruma"],
        )


if __name__ == "__main__":
    unittest.main()
