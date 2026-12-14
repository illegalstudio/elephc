"""Focused tests for shared-contract builtin documentation generation."""

from __future__ import annotations

import json
import sys
import tempfile
import unittest
from collections import Counter
from pathlib import Path
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
sys.path.insert(0, str(HERE))

import extract  # noqa: E402
import render  # noqa: E402

sys.path.insert(0, str(HERE.parent))
import audit_builtins  # noqa: E402


class ContractPipelineTests(unittest.TestCase):
    """Exercise exceptional support routes and presentation validation."""

    @classmethod
    def setUpClass(cls) -> None:
        """Load the prebuilt exporter once for all contract assertions."""
        cls.records = extract.run_gen_builtins(REPO)
        cls.by_name = {record["name"]: record for record in cls.records}
        registry = json.loads(
            (REPO / "scripts" / "docs" / "builtin_registry.json").read_text(
                encoding="utf-8"
            )
        )
        cls.render_by_name = {record["name"]: record for record in registry}

    def test_all_non_registry_contract_routes_are_exported(self) -> None:
        """Keep constructs, preludes, compiler transforms, and rewrites explicit."""
        routes = Counter(
            (record.get("aot") or {}).get("kind")
            for record in self.records
            if (record.get("aot") or {}).get("kind") != "registry"
        )
        self.assertEqual(
            routes,
            Counter(
                {
                    "language-construct": 5,
                    "dedicated-syntax": 1,
                    # The seventeen ext/hash functions of the hash prelude, the
                    # thirty-five PHP-visible curl_* contracts the
                    # canonical `--features curl` docs configuration publishes (see
                    # extract.run_gen_builtins), the fifty-four xml_* / xmlwriter_*
                    # functions of the XML prelude, the SimpleXML, tokenizer and
                    # random and fileinfo surfaces, the twenty-four tidy_* functions
                    # of the tidy prelude, the full mysqli procedural surface, `preg_grep`,
                    # the filter surface, `pack`, the ten deprecated procedural zip functions,
                    # the eight by-reference sodium mutators, the five password
                    # functions, the thirty-six ftp_* functions, the thirteen readline*
                    # functions, the Intl prelude, the 19 System V IPC functions,
                    # the 123 PostgreSQL functions, the version prelude's `uniqid`,
                    # `get_debug_type` and `socket_set_timeout`, the ini prelude's
                    # `ini_alter`, and the remaining injected preludes.
                    # The twenty branch-added gz/zlib prelude routes: nineteen
                    # gz_*/zlib_* functions and `dir`.
                    "prelude": 547 + 20 + 123 + 137 + 19,
                    # Calls rewritten from their enclosing lexical function frame.
                    "compiler-transform": 3,
                    # The date/calendar procedural families rewritten by the name resolver.
                    "name-resolver-rewrite": 54,
                }
            ),
        )

    def test_pg_socket_preserves_undeclared_return_type(self) -> None:
        """A PHP resource-returning function may omit its return declaration."""
        socket = self.render_by_name["pg_socket"]
        self.assertEqual(render._signature_line(socket), r"function pg_socket(PgSql\Connection $connection)")
        self.assertIn("undeclared", render._return_section(socket))

    def test_pgsql_sources_follow_the_implementation(self) -> None:
        for name, file in {
            "pg_query": "build.rs",
            "pg_field_type_oid": "metadata.rs",
            "pg_copy_from": "advanced_copy.php",
            "pg_lo_read": "advanced_lob.php",
            "pg_socket_poll": "advanced_async.php",
            "pg_escape_literal": "relational.rs",
            "pg_delete": "relational_dml.rs",
            "pg_fetch_object": "fetch_object.php",
        }.items():
            entry = self.render_by_name[name]
            self.assertEqual(entry["area"], "Database")
            self.assertEqual(entry["lowering"]["codegen_file"], f"src/pgsql_prelude/{file}")
            self.assertTrue(entry["lowering"]["sig_file"].endswith("/catalog_pgsql.rs"))
        alias = self.render_by_name["pg_loread"]["lowering"]
        self.assertEqual(alias["codegen_function"], "add_aliases")
        query = self.render_by_name["pg_query"]
        self.assertEqual(query["aot"]["signature_override_reason"], "internal-overload")
        self.assertIn("pg_query($connection, string $query = UNKNOWN)", render._signature_line(query))

    def test_capture_contracts_publish_shared_reference_support(self) -> None:
        """Keep shared capture passing modes distinct from the pending AOT callable wrapper policy."""
        for name in ["mb_ereg", "mb_eregi"]:
            record = self.by_name[name]
            self.assertFalse(record["eval_only"])
            self.assertTrue(record["aot"]["supported"])
            self.assertEqual(record["aot"]["kind"], "registry")
            self.assertTrue(record["aot"]["params"][2]["by_ref"])
            self.assertTrue(record["eval"]["supported"])
            self.assertEqual(record["eval"]["kind"], "registry")
            self.assertTrue(record["eval"]["params"][2]["by_ref"])
            rendered = self.render_by_name[name]
            self.assertFalse(rendered["eval_only"])
            self.assertEqual(rendered["lowering"]["sig_file"], f"src/builtins/string/{name}.rs")
            self.assertEqual(rendered["semantics"]["callable"]["kind"], "static_only")
            page = render.render_internals(rendered, REPO)
            self.assertIn(f"runtime.{name}", page)
            self.assertNotIn("No compiled lowering is available", page)
            self.assertNotIn("intentionally eval-only", page)
            self.assertNotIn("](\u0029", page)
        errors = []
        audit_builtins._check_backend_contracts(list(self.render_by_name.values()), errors, {})
        self.assertEqual(errors, [])
        inconsistent = [dict(record, eval_only=True) if record["name"] == "mb_ereg" else record
                        for record in self.render_by_name.values()]
        audit_builtins._check_backend_contracts(inconsistent, errors, {})
        self.assertIn("mb_ereg has an inconsistent eval_only flag", errors)

    def test_query_contract_publishes_shared_reference_support(self) -> None:
        """Publish the shared query implementation while retaining its explicit callable restriction."""
        record = self.by_name["mb_parse_str"]
        for backend in ["aot", "eval"]:
            self.assertTrue(record[backend]["supported"])
            self.assertEqual(record[backend]["kind"], "registry")
        self.assertTrue(record["params"][1]["by_ref"])
        self.assertEqual([param["name"] for param in record["params"]], ["string", "result"])
        page = render.render_internals(self.render_by_name["mb_parse_str"], REPO)
        self.assertIn("runtime.mb_parse_str", page)
        self.assertNotIn("No compiled lowering is available", page)
        self.assertEqual(self.render_by_name["mb_parse_str"]["semantics"]["callable"]["kind"], "static_only")
        self.assertIn("What the type checker enforces", page)

    def test_hash_init_and_exit_use_backend_contract_signatures(self) -> None:
        """Pin the hash prelude signatures and the construct default that previously drifted."""
        hash_init = self.by_name["hash_init"]
        self.assertTrue(hash_init["aot"]["supported"])
        self.assertEqual(hash_init["aot"]["kind"], "prelude")
        self.assertIsNone(hash_init["aot"].get("signature_override_reason"))
        self.assertEqual(
            [param["name"] for param in hash_init["aot"]["params"]],
            ["algo", "flags", "key", "options"],
        )
        hash_one_shot = self.by_name["hash"]
        self.assertEqual(
            hash_one_shot["aot"]["signature_override_reason"], "prelude-routed-parameters"
        )
        self.assertEqual(
            [param["name"] for param in hash_one_shot["aot"]["params"]],
            ["algo", "data", "binary"],
        )
        self.assertEqual(
            [param["name"] for param in hash_one_shot["params"]],
            ["algo", "data", "binary", "options"],
        )
        self.assertEqual(self.by_name["exit"]["params"][0]["default"], 0)

    def test_error_all_default_renders_as_a_php_constant(self) -> None:
        """Keep the profile-aware error mask symbolic in generated signatures."""
        default = self.render_by_name["set_error_handler"]["sig"]["params"][1]["default"]
        self.assertEqual(default, "E_ALL")

    def test_getenv_user_signature_preserves_checked_union(self) -> None:
        """Render the PHP union instead of contract-level `mixed`."""
        self.assertEqual(
            self.render_by_name["getenv"]["sig"]["return_type"],
            "string|array|false",
        )

    def test_unknown_presentation_override_is_rejected(self) -> None:
        """Prevent dormant override keys from accumulating silently again."""
        with patch.dict(extract.AREA_BY_NAME, {"__unknown_contract": ("Misc", "Misc")}):
            with self.assertRaisesRegex(ValueError, "unknown contracts"):
                extract.validate_presentation_overrides(REPO, self.records)

    def test_availability_is_a_two_backend_table(self) -> None:
        """Render one Available/Not available yet cell per backend and no source links."""
        rendered = render._availability_section(self.render_by_name["array_pad"])
        self.assertIn(
            "| Compiled (AOT) | Magician (eval) |\n|---|---|\n| Available | Available |",
            rendered,
        )
        self.assertNotIn("github.com", rendered)
        self.assertNotIn("\n- ", rendered)  # no caveats for a plain builtin

    def test_availability_marks_a_missing_backend_not_available_yet(self) -> None:
        """A backend without the builtin reads "Not available yet" in its own column."""
        aot_only = next(
            b for b in self.render_by_name.values()
            if (b.get("aot") or {}).get("supported") and not (b.get("eval") or {}).get("supported")
        )
        self.assertIn(
            "| Available | Not available yet |", render._availability_section(aot_only)
        )
        eval_only = {**aot_only, "aot": {"supported": False}, "eval": {"supported": True}}
        self.assertIn(
            "| Not available yet | Available |", render._availability_section(eval_only)
        )

    def test_prelude_routed_parameters_are_named_in_the_availability_note(self) -> None:
        """Name the parameters a prelude helper serves, without marking the page eval-only."""
        rendered = render._availability_section(self.render_by_name["hash"])
        self.assertIn("| Available | Available |", rendered)
        self.assertIn("A compiled call that passes `$options` is served by", rendered)
        self.assertIn("which does not take `$options`.", rendered)

    def test_hash_init_documents_one_signature_for_both_backends(self) -> None:
        """A prelude function with the canonical signature needs no backend note."""
        rendered = render._availability_section(self.render_by_name["hash_init"])
        self.assertIn("| Available | Available |", rendered)
        self.assertNotIn("eval() accepts the broader", rendered)

    def test_runtime_arity_validation_documents_the_php_signature(self) -> None:
        """Document PHP's signature, not the prelude's arity-tolerating shim."""
        random_bytes = self.render_by_name["random_bytes"]
        self.assertEqual(
            random_bytes["aot"]["signature_override_reason"], "runtime-arity-validation"
        )
        self.assertEqual([param["name"] for param in random_bytes["sig"]["params"]], ["length"])
        self.assertIsNone(random_bytes["sig"]["variadic"])
        rendered = render._availability_section(random_bytes)
        self.assertIn("accepts any argument count", rendered)
        self.assertIn("ArgumentCountError", rendered)
        self.assertNotIn("broader", rendered)

    def test_host_only_process_availability_keeps_eval_independent(self) -> None:
        """Label iOS AOT refusal without implying the Magician path is target-gated."""
        rendered = render._availability_section(self.render_by_name["system"])
        self.assertIn("| Available | Available |", rendered)
        self.assertIn("three executable/release hosts", rendered)
        self.assertIn("refused at compile time for iOS library targets", rendered)

    def test_prelude_route_is_named_on_the_internals_page(self) -> None:
        """The declaring prelude moved from the user page to the internals lowering notes."""
        for name, prelude in (("curl_init", "curl"), ("zend_version", "version")):
            builtin = self.render_by_name[name]
            self.assertNotIn("prelude", render._availability_section(builtin))
            self.assertIn(
                f"compiler-injected {prelude} prelude",
                render.render_internals(builtin, REPO),
            )

    def test_pages_carry_no_shifting_line_numbers_or_sidebar_order(self) -> None:
        """Keep unrelated source edits and new builtins from rewriting other pages."""
        for name in ("strlen", "hash_init", "array_pad"):
            builtin = self.render_by_name[name]
            for page in (render.render_user(builtin, REPO), render.render_internals(builtin, REPO)):
                self.assertNotRegex(page, r"#L\d+")
                self.assertNotRegex(page, r"`:\d+\]")
                self.assertNotIn("sidebar:", page.split("\n---\n", 1)[0])
        self.assertNotIn("codegen_line", self.render_by_name["strlen"]["lowering"])

    def test_user_renderer_owns_section_spacing_once(self) -> None:
        """Join empty optional sections without accumulating blank-line runs."""
        builtin = {
            **self.render_by_name["strlen"],
            "examples": [],
            "notes": [],
            "see_also": [],
        }
        rendered = render.render_user(builtin, REPO)
        self.assertNotRegex(rendered, r"\n(?:[ \t]*\n){2,}")
        self.assertIn("usage patterns._\n\n## Internals", rendered)

    def test_docs_audit_rejects_excessive_blank_lines(self) -> None:
        """Keep the generated-tree audit sensitive to whitespace regressions."""
        with tempfile.TemporaryDirectory(dir=REPO) as tmp:
            page = Path(tmp) / "builtin.md"
            page.write_text("first\n\n\nsecond\n", encoding="utf-8")
            errors: list[str] = []
            audit_builtins._check_page_whitespace(page, errors)
        self.assertEqual(len(errors), 1)
        self.assertIn("excessive blank lines", errors[0])


if __name__ == "__main__":
    unittest.main()
