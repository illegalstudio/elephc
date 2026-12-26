"""Regression cases for Memoir Cargo features, source and linked bridge contents."""
import ast
import re
from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
from math import prod
from pathlib import Path
import unittest
from unittest.mock import call, patch

from scripts.audit_memoir_boundary import (
    Finding,
    MIGRATED_OWNER_FIELDS,
    MIGRATED_SOURCE_CONTRACTS,
    audit_archive_symbols,
    audit_class_name_table_access,
    audit_canonical_value_tags,
    audit_centralized_memory_access,
    audit_coroutine_storage_geometry,
    audit_exception_abi_symbols,
    audit_hosted_c_allocators,
    audit_mutable_storage_declarations,
    audit_metadata,
    audit_memory_assembly_template,
    audit_migrated_owner_fields,
    audit_migrated_source_contract,
    audit_memoir_storage_geometry,
    audit_packed_allocation_geometry,
    audit_protected_callback_geometry,
    audit_raw_ffi_box_ownership,
    audit_raw_ffi_byte_writes,
    audit_raw_ffi_slice_construction,
    audit_raw_pointer_access,
    audit_rust_syntax,
    audit_repeated_calls,
    audit_owner_operands,
    owner_operands,
    concat_exits,
    repeated_call_contracts,
    audit_resumable_exception_ownership,
    audit_raw_runtime_identities,
    audit_semantic_memory_transactions,
    audit_source,
    audit_staged_owner_release,
    discover_centralized_memory_symbols,
    main,
    rust_tokens,
    without_cfg_test_items,
)

ROOT = Path("/workspace")
MEMOIR = ROOT / "crates/elephc-memoir"
MAGICIAN = ROOT / "crates/elephc-magician"


class EagerStringOperandTests(unittest.TestCase):
    """Keep evaluated string arguments under the owner transaction."""

    def test_direct_evaluation_is_rejected(self):
        source = "let operand = eval_expr(expression, context, scope, values)?;"
        location = "crates/elephc-magician/src/interpreter/builtins/string/trim.rs"
        findings = audit_semantic_memory_transactions(location, source)
        self.assertEqual([finding.code for finding in findings], ["string-operand-ownership"])

    def test_scoped_evaluation_and_comments_are_permitted(self):
        source = "// eval_expr(example) would leave the operand unowned.\nwith_eval_operands(...);"
        location = "crates/elephc-magician/src/interpreter/builtins/string/trim.rs"
        self.assertEqual(audit_semantic_memory_transactions(location, source), [])


class HostedCAllocatorTests(unittest.TestCase):
    """Keep native allocator references in Memoir while leaving Zend's own calls available."""

    def test_native_allocators_are_rejected_across_lines_and_as_function_pointers(self):
        source = "void *node = calloc /* size */\n(1, width);\nvoid (*release)(void *) = free;\n"
        findings = audit_hosted_c_allocators("src/phpext/adapter.c", source)
        self.assertEqual(
            [(finding.code, finding.location) for finding in findings],
            [("hosted-c-allocator", "src/phpext/adapter.c:1"),
             ("hosted-c-allocator", "src/phpext/adapter.c:3")],
        )

    def test_comments_literals_and_zend_apis_are_permitted(self):
        source = '/* calloc(1, width) */\n// free(node)\nconst char *name = "malloc";\nzend_object_std_dtor(node);\n'
        self.assertEqual(audit_hosted_c_allocators("src/phpext/adapter.c", source), [])


class ThrowableStorageTests(unittest.TestCase):
    """Keep compact Throwable construction and projection on Memoir's semantic operations."""

    def test_direct_field_offsets_are_rejected(self):
        body = 'abi::emit_store_to_address(e, ptr, object, ThrowableField::MessagePointer.offset());'
        findings = audit_semantic_memory_transactions("src/runtime.rs", body)
        self.assertEqual([finding.code for finding in findings], ["throwable-field-layout"])

    def test_message_publication_is_permitted(self):
        body = 'throwable_storage::emit_message_pair(e, pointer, length);'
        self.assertEqual(audit_semantic_memory_transactions("src/runtime.rs", body), [])

    def test_multi_fragment_concat_requires_memoir_owner_transaction(self):
        unsafe = '''
            emitter.instruction("bl __rt_concat");
            emitter.instruction("bl __rt_concat");
        '''
        findings = audit_semantic_memory_transactions("src/runtime.rs", unsafe)
        self.assertEqual([finding.code for finding in findings], ["transient-concat-owner"])

        delegated = '''
            emitter.instruction("bl __rt_concat");
            concat_owners::emit_replace_temporary_result(emitter, |emitter| {
                emitter.instruction("bl __rt_concat");
            });
        '''
        self.assertEqual(
            audit_semantic_memory_transactions("src/runtime.rs", delegated),
            [],
        )


class RawHeapCallTests(unittest.TestCase):
    """Keep both assembly syntaxes and the portable call adapter on Memoir's buffer API."""

    def test_native_scratch_requires_memoir(self):
        location = "src/codegen_support/runtime/arrays/merge_sort.rs"
        for source in ('a.emitter.bl_c("malloc");', 'e.bl_c("free");',
                       'e.instruction("bl _calloc");', 'e.target.extern_symbol("realloc");'):
            with self.subTest(source=source):
                findings = audit_centralized_memory_access(location, source)
                self.assertEqual([f.code for f in findings], ["native-allocator"])
        self.assertEqual(audit_centralized_memory_access(location, 'e.bl_c("freeaddrinfo");'), [])
        findings = audit_memory_assembly_template("sort.s", "    jmp free\n")
        self.assertEqual([f.code for f in findings], ["native-allocator"])

    def test_direct_allocator_and_retirement_calls_are_rejected(self):
        body = """
            e.instruction("bl __rt_heap_alloc");
            a.call("__rt_heap_free");
            abi::emit_call_label(e, "__rt_heap_alloc");
            emit(r#"mov rax, rbx
                jmp __rt_heap_free"#);
        """
        findings = audit_centralized_memory_access("src/runtime.rs", body)
        self.assertEqual([finding.code for finding in findings], ["raw-heap-call"] * 4)

    def test_raw_release_descriptors_are_rejected_but_test_assembly_is_permitted(self):
        body = """
            frame_owners::emit_release(e, offset, "__rt_heap_free");
            #[cfg(test)]
            mod tests {
                fn check() {
                    a.call("__rt_heap_free");
                    assert!(assembly.contains("bl __rt_heap_alloc"));
                }
            }
        """
        findings = audit_centralized_memory_access("src/runtime.rs", body)
        self.assertEqual([finding.code for finding in findings], ["raw-heap-call"])

    def test_external_test_module_keeps_the_following_constructor_in_the_audit(self):
        source = '\n'.join([
            '#[cfg(test)]',
            'mod tests;',
            'fn box_value(a: &mut Asm) { a.call("__rt_mixed_from_value"); }',
        ])
        findings = audit_centralized_memory_access("src/runtime.rs", source)
        self.assertEqual([(finding.code, finding.location) for finding in findings],
                         [("raw-heap-call", "src/runtime.rs:3")])

    def test_raw_assembly_template_uses_memoir_constructor_fragment(self):
        source = ('\n    call __rt_mixed_from_value\n    jmp __rt_mixed_from_value_done\n'
                  '    bl __rt_concat_reserve\n    jmp __rt_concat_publish\n')
        findings = audit_memory_assembly_template("src/scan.s", source)
        self.assertEqual([(finding.code, finding.location) for finding in findings],
                         [("raw-heap-call", f"src/scan.s:{line}") for line in (2, 4, 5)])
        self.assertEqual(audit_memory_assembly_template("src/scan.s", "{{NULL_BOX}}\n"), [])

    def test_string_reservation_and_publication_use_memoir(self):
        source = '\n'.join([
            'e.instruction("bl __rt_concat_reserve");',
            'abi::emit_jump(e, "__rt_concat_publish");',
            'concat_scratch::emit_reserve(e);',
            'concat_scratch::emit_tail_publish_reservation(e);',
        ])
        findings = audit_centralized_memory_access("src/scan.rs", source)
        self.assertEqual([(finding.code, finding.location) for finding in findings],
                         [("raw-heap-call", f"src/scan.rs:{line}") for line in (1, 2)])


def package(name, directory, dependencies=()):
    """Construct the fields Cargo metadata exposes to the boundary audit."""
    return {"id": name, "name": name, "manifest_path": str(directory / "Cargo.toml"),
            "dependencies": list(dependencies), "links": None, "features": {},
            "targets": [{"kind": ["rlib"], "crate_types": ["rlib"],
                         "src_path": str(directory / "src/lib.rs")}]}


def dependency(name="elephc-memoir", directory=MEMOIR, feature="codegen", **overrides):
    """Keep canonical package name separate from its possible Rust alias."""
    result = {"name": name, "path": str(directory), "kind": None,
              "optional": False, "target": None, "rename": None,
              "uses_default_features": False, "features": [feature]}
    result.update(overrides)
    return result


def metadata():
    """Model a compiler, Memoir and a generated-program bridge in one workspace."""
    libc = dependency("libc", optional=True, path=None, features=[], uses_default_features=True)
    memoir = package("elephc-memoir", MEMOIR, [libc])
    memoir["features"] = {"default": [], "codegen": [], "runtime": ["dep:libc"]}
    packages = [package("elephc", ROOT, [dependency()]), memoir,
                package("bridge", ROOT / "crates/bridge"),
                package("elephc-magician", MAGICIAN, [dependency(feature="runtime")])]
    return {"workspace_root": str(ROOT), "workspace_members": [p["id"] for p in packages],
            "packages": packages}


class MetadataBoundaryTests(unittest.TestCase):
    """Exercise Cargo target kinds and the complete local production-consumer graph."""

    def codes(self, data):
        """Return stable finding categories instead of depending on prose."""
        return {f.code for f in audit_metadata(data, ROOT)}

    def test_isolated_compiler_and_magician_features_pass(self):
        self.assertEqual(self.codes(metadata()), set())

    def test_only_optional_libc_is_admitted(self):
        for kind, target in [(None, None), ("dev", None), ("build", None), (None, "cfg(windows)")]:
            with self.subTest(kind=kind, target=target):
                data = metadata()
                data["packages"][1]["dependencies"] = [dependency("other", ROOT / "other", kind=kind, target=target)]
                self.assertIn("dependency", self.codes(data))
        data = metadata()
        data["packages"][1]["dependencies"][0]["optional"] = False
        self.assertIn("dependency", self.codes(data))

    def test_memoir_features_cannot_enable_each_other_or_be_default(self):
        for name, values in [("default", ["codegen"]), ("codegen", ["runtime"]), ("runtime", ["codegen", "dep:libc"])]:
            with self.subTest(name=name):
                data = metadata()
                data["packages"][1]["features"][name] = values
                self.assertIn("features", self.codes(data))

    def test_consumer_features_cannot_enable_the_other_side(self):
        for index, code in [(0, "compiler-link"), (3, "magician-link")]:
            for change in [{"uses_default_features": True}, {"features": ["codegen", "runtime"]}]:
                with self.subTest(index=index, change=change):
                    data = metadata()
                    data["packages"][index]["dependencies"][0].update(change)
                    self.assertIn(code, self.codes(data))

    def test_magician_requires_a_direct_local_runtime_dependency(self):
        data = metadata()
        data["packages"][3]["dependencies"] = []
        self.assertIn("magician-link", self.codes(data))

    def test_magician_indirect_consumers_are_rejected(self):
        data = metadata()
        data["packages"][2]["dependencies"] = [dependency("elephc-magician", MAGICIAN, rename="eval")]
        self.assertIn("runtime-consumer", self.codes(data))

    def test_native_library_types_are_rejected(self):
        for types in [["staticlib"], ["cdylib"], ["rlib", "staticlib"], ["proc-macro"], ["lib"]]:
            with self.subTest(types=types):
                data = metadata()
                data["packages"][1]["targets"][0]["crate_types"] = types
                self.assertIn("crate-type", self.codes(data))

    def test_native_archive_hidden_in_an_example_target_is_rejected(self):
        data = metadata()
        data["packages"][1]["targets"].append({"kind": ["example"], "crate_types": ["staticlib"],
                                              "src_path": str(MEMOIR / "examples/runtime.rs")})
        self.assertIn("crate-type", self.codes(data))

    def test_build_scripts_and_native_links_are_rejected(self):
        data = metadata()
        data["packages"][1]["links"] = "native_memory"
        data["packages"][1]["targets"].append({"kind": ["custom-build"], "crate_types": ["bin"],
                                              "src_path": str(MEMOIR / "build.rs")})
        self.assertTrue({"native-link", "native-build"} <= self.codes(data))

    def test_optional_target_specific_and_foreign_compiler_dependencies_are_rejected(self):
        for change in [{"optional": True}, {"target": "cfg(unix)"}, {"path": "/elsewhere/memoir"}]:
            with self.subTest(change=change):
                data = metadata()
                data["packages"][0]["dependencies"][0].update(change)
                self.assertIn("compiler-link", self.codes(data))

    def test_missing_compiler_dependency_is_rejected(self):
        data = metadata()
        data["packages"][0]["dependencies"] = []
        self.assertIn("compiler-link", self.codes(data))

    def test_renamed_target_specific_runtime_dependency_is_rejected(self):
        data = metadata()
        data["packages"][2]["dependencies"] = [dependency(rename="storage", target="cfg(target_os = \"ios\")", optional=True)]
        self.assertIn("runtime-consumer", self.codes(data))

    def test_indirect_production_dependency_is_rejected(self):
        data = metadata()
        helper = package("helper", ROOT / "crates/helper", [dependency()])
        data["packages"].append(helper)
        data["workspace_members"].append(helper["id"])
        data["packages"][2]["dependencies"] = [dependency("helper", ROOT / "crates/helper", rename="indirect")]
        failures = [f.location for f in audit_metadata(data, ROOT) if f.code == "runtime-consumer"]
        self.assertEqual(set(failures), {"helper", "bridge"})

    def test_normal_path_through_compiler_is_also_rejected(self):
        data = metadata()
        data["packages"][2]["dependencies"] = [dependency("elephc", ROOT)]
        self.assertIn("runtime-consumer", self.codes(data))

    def test_dev_and_build_consumers_do_not_link_into_generated_programs(self):
        data = metadata()
        data["packages"][2]["dependencies"] = [dependency(kind="dev"), dependency(kind="build")]
        self.assertEqual(self.codes(data), set())

    def test_non_memoir_cycles_terminate_without_false_positives(self):
        data = metadata()
        data["packages"][2]["dependencies"] = [dependency("bridge", ROOT / "crates/bridge")]
        self.assertEqual(self.codes(data), set())

    def test_wrong_workspace_or_missing_local_package_is_rejected(self):
        data = metadata()
        data["workspace_root"] = "/different"
        self.assertEqual(self.codes(data), {"workspace"})
        data = metadata()
        data["packages"][1]["manifest_path"] = "/different/Cargo.toml"
        self.assertIn("package", self.codes(data))

    def test_non_workspace_packages_are_not_production_consumers(self):
        data = metadata()
        data["packages"].append(package("external-test-fixture", ROOT / "external", [dependency()]))
        self.assertEqual(self.codes(data), set())


class SourceBoundaryTests(unittest.TestCase):
    """Ensure lexical trivia cannot hide coupling or create false positives."""

    def codes(self, source, root=False, codegen=False):
        """Audit a helper or the crate root without creating filesystem fixtures."""
        name = "lib.rs" if root else "codegen_root.rs" if codegen else "helper.rs"
        return {f.code for f in audit_source(f"crates/elephc-memoir/src/{name}", source)}

    def test_comments_and_all_string_forms_are_ignored(self):
        source = r'''// use crate::types::PhpType;
/* nested /* #[no_mangle] */ RuntimeFnId */
let a = "escaped \\\" PhpType #[link]";
let b = r###"BuiltinId #[export_name = "x"]"###;
let c = br#"RuntimeFnId"#;
let d = c"PhpType";
let e = cr##"crate::ir::RuntimeFnId"##;
'''
        self.assertEqual(self.codes(source), set())

    def test_lifetimes_do_not_swallow_type_identifiers(self):
        self.assertIn("php-eir", self.codes("fn view<'a>(value: &'a PhpType) {}"))

    def test_characters_are_skipped_and_following_types_are_still_checked(self):
        source = r'''let a = 'x'; let b = '\''; let c = '\u{3b1}'; let d = b'\x41'; let p: PhpType;'''
        self.assertIn("php-eir", self.codes(source))
        tokens = [t.text for t in rust_tokens("let c = '{'; fn view<'a>(value: &'a str) {}")]
        self.assertEqual(tokens.count("{"), 1)  # Only the function body, not the character literal.
        self.assertIn("view", tokens)

    def test_php_and_eir_types_are_rejected(self):
        for name in ["PhpType", "BuiltinId", "RuntimeFnId"]:
            with self.subTest(name=name):
                self.assertIn("php-eir", self.codes(f"use neutral::{name};"))

    def test_compiler_paths_including_raw_identifiers_are_rejected(self):
        for name in ["types", "codegen", "codegen_support", "ir", "ir_lower", "pipeline", "r#types"]:
            with self.subTest(name=name):
                self.assertIn("compiler-module", self.codes(f"use crate::{name}::Value;"))

    def test_native_export_attributes_and_cfg_wrappers_are_rejected(self):
        for attribute in ['#[no_mangle]', '#[unsafe(no_mangle)]', '#[link(name = "c")]',
                          '#[export_name = "entry"]', '#![crate_type = "staticlib"]',
                          '#[cfg_attr(feature = "native", no_mangle)]', '#[proc_macro]']:
            with self.subTest(attribute=attribute):
                self.assertIn("native-export", self.codes(attribute + " fn entry() {}"))

    def test_attribute_literal_text_does_not_create_exports(self):
        self.assertEqual(self.codes('#[doc = "#[link] PhpType"] #[cfg(feature = "no_mangle")] fn f() {}'), set())

    def test_crate_and_codegen_roots_require_unconditional_unsafe_policies(self):
        for scope, policy in [({"root": True}, "deny"), ({"codegen": True}, "forbid")]:
            attribute = f"#![{policy}(unsafe_code)]"
            for source in [f"// {attribute}", f'r#"{attribute}"#;',
                           f'#![cfg_attr(feature = "x", {policy}(unsafe_code))]',
                           f"mod nested {{ {attribute} }}"]:
                with self.subTest(source=source):
                    self.assertIn("unsafe-policy", self.codes(source, **scope))
            self.assertEqual(self.codes(f"# ! [ {policy} ( unsafe_code ) ]\npub struct Value;", **scope), set())

    def test_unterminated_comments_and_strings_fail_closed(self):
        for source in ['/* comment', 'r##"missing terminator', '"missing terminator']:
            with self.subTest(source=source):
                self.assertIn("rust-source", self.codes(source))

    def test_diagnostics_retain_source_line(self):
        findings = audit_source("helper.rs", "// note\n\nuse crate::types::PhpType;")
        self.assertTrue(all(f.location == "helper.rs:3" for f in findings))

    def test_consumers_cannot_construct_physical_value_identities(self):
        """Require compiler and Magician code to select named Memoir identities."""
        for constructor in [
            "ValueTag::new(raw)",
            "ArrayValueType::new(raw)",
            "ValueTag::OBJECT.raw() as u64",
            "u64::from(ValueTag::OBJECT.raw())",
        ]:
            with self.subTest(constructor=constructor):
                findings = audit_canonical_value_tags("src/helper.rs", constructor)
                self.assertEqual({finding.code for finding in findings}, {"value-tag"})

    def test_consumers_cannot_copy_the_physical_null_marker(self):
        """Require every null-sentinel consumer to select Memoir's canonical identity."""
        findings = audit_canonical_value_tags(
            "src/helper.rs",
            "let null = 0x7fff_ffff_ffff_fffe_u64 as i64;",
        )
        self.assertEqual({finding.code for finding in findings}, {"null-sentinel"})

    def test_consumers_materialize_null_through_memoir(self):
        """Reject raw immediate loads even when they reference Memoir's sentinel constant."""
        findings = audit_canonical_value_tags(
            "src/helper.rs",
            "abi::emit_load_int_immediate(emitter, reg, NULL_SENTINEL);",
        )
        self.assertEqual({finding.code for finding in findings}, {"null-sentinel"})

    def test_zero_value_tags_require_typed_memoir_emitters(self):
        """Reject zero-register idioms that reconstruct the integer tag in consumers."""
        for instruction in ('"xor eax, eax"', '"mov x0, xzr"'):
            with self.subTest(instruction=instruction):
                source = f'emitter.instruction({instruction}); // runtime tag 0 = integer'
                findings = audit_raw_runtime_identities("src/helper.rs", source)
                self.assertEqual({finding.code for finding in findings}, {"value-tag"})

    def test_packed_value_tag_decoding_requires_memoir(self):
        """Reject consumer-owned shifts and masks for native value-tag metadata."""
        for instruction in (
            '"lsr x9, x9, #8"',
            '"and x9, x9, #0x7f"',
            '"shr r10, 8"',
        ):
            with self.subTest(instruction=instruction):
                source = f'emitter.instruction({instruction}); // isolate the array value_type tag'
                findings = audit_raw_runtime_identities("src/helper.rs", source)
                self.assertEqual({finding.code for finding in findings}, {"memory-layout"})

    def test_packed_heap_kind_decoding_requires_memoir(self):
        """Reject consumer-owned low-byte masks for managed allocation kinds."""
        source = 'emitter.instruction("and r10, 0xff"); // isolate the heap kind byte'
        findings = audit_raw_runtime_identities("src/helper.rs", source)
        self.assertEqual({finding.code for finding in findings}, {"memory-layout"})

    def test_foreign_result_tag_zero_remains_outside_memoir(self):
        """Keep unrelated bridge result enums out of the canonical PHP tag audit."""
        source = 'emitter.instruction("mov QWORD PTR [r11], 0"); // ElephcResult out.tag = 0'
        self.assertEqual(audit_raw_runtime_identities("src/helper.rs", source), [])

    def test_packed_allocator_width_literals_require_memoir(self):
        """Reject raw word and pair widths immediately feeding the packed allocator."""
        for source in (
            'emitter.instruction("mov x1, #8");\nemitter.instruction("bl __rt_array_new");',
            'emitter.instruction("mov w1, #16");\nemitter.instruction("bl __rt_array_new");',
            'emitter.instruction("mov esi, 8");\nemitter.instruction("call __rt_array_new");',
            'abi::emit_load_int_immediate(emitter, "rsi", 16);\nabi::emit_call_label(emitter, "__rt_array_new");',
            'abi::emit_load_int_immediate(emitter, "esi", 8);\nabi::emit_call_label(emitter, "__rt_array_new");',
        ):
            with self.subTest(source=source):
                findings = audit_packed_allocation_geometry("src/helper.rs", source)
                self.assertEqual({finding.code for finding in findings}, {"packed-slot-width"})

    def test_packed_allocator_typed_width_passes(self):
        """Accept packed allocations whose physical width is selected by Memoir."""
        source = (
            "packed_slots::emit_array_new_slot_width(emitter, PackedSlotWidth::Word);\n"
            'abi::emit_call_label(emitter, "__rt_array_new");'
        )
        self.assertEqual(audit_packed_allocation_geometry("src/helper.rs", source), [])

    def test_packed_allocator_width_variables_require_memoir(self):
        """Reject local geometry constants even when the allocator move uses their name."""
        source = (
            "const INDEXED_ELEMENT_WIDTH: usize = 8;\n"
            'emitter.instruction("mov x1, #INDEXED_ELEMENT_WIDTH");\n'
            'emitter.instruction("bl __rt_array_new");'
        )
        findings = audit_packed_allocation_geometry("src/helper.rs", source)
        self.assertEqual({finding.code for finding in findings}, {"packed-slot-width"})

    def test_direct_packed_payload_access_is_allowlisted(self):
        """Keep payload-base access limited to reviewed bulk and external ABI consumers."""
        source = 'packed_slots::emit_packed_payload_aarch64(emitter, "x9", "x0");'
        findings = audit_packed_allocation_geometry("src/helper.rs", source)
        self.assertEqual({finding.code for finding in findings}, {"packed-payload-layout"})
        self.assertEqual(
            audit_packed_allocation_geometry(
                "src/codegen_support/runtime/arrays/array_sum_int.rs",
                source,
            ),
            [],
        )

    def test_packed_geometry_audit_skips_tests_and_resumes_after_them(self):
        """Keep interspersed test modules from hiding later production allocation geometry."""
        source = '''
#[cfg(test)]
mod tests {
    const EXPECTED: &str = "mov x1, #8; bl __rt_array_new";
}
fn production(emitter: &mut Emitter) {
    emitter.instruction("mov x1, #8");
    emitter.instruction("bl __rt_array_new");
}
'''
        stripped = without_cfg_test_items(source)
        self.assertNotIn("EXPECTED", stripped)
        findings = audit_packed_allocation_geometry("src/helper.rs", source)
        self.assertEqual(len(findings), 1)
        self.assertEqual(findings[0].code, "packed-slot-width")


class MigratedOwnerBoundaryTests(unittest.TestCase):
    """Prevent persistent Magician cells from returning to raw consumer containers."""

    def source(self, replacement=None):
        """Build one minimal context field declaration for every migrated inventory."""
        replacement = replacement or {}
        return "\n".join(
            f"pub(super) {field}: {replacement.get(field, expected)}<usize>,"
            for field, expected in MIGRATED_OWNER_FIELDS.items()
        )

    def test_all_migrated_owner_fields_use_memoir_protocols(self):
        findings = audit_migrated_owner_fields("context/core.rs", self.source())
        self.assertEqual(findings, [])

    def test_raw_owner_container_is_rejected(self):
        findings = audit_migrated_owner_fields(
            "context/core.rs", self.source({"constants": "HashMap"}))
        self.assertEqual({finding.code for finding in findings}, {"owner-container"})

    def test_missing_migrated_inventory_is_rejected(self):
        source = self.source().replace(
            "pub(super) error_handlers: RuntimeOwnerHistory<usize>,", "")
        findings = audit_migrated_owner_fields("context/core.rs", source)
        self.assertEqual({finding.code for finding in findings}, {"owner-field"})


class MigratedSourceContractTests(unittest.TestCase):
    """Keep compiler and Magician consumers on the Memoir APIs they adopted."""

    def test_required_delegation_passes_without_local_policy(self):
        """Accept a consumer that uses every required API and no forbidden primitive."""
        contract = {
            "required": ("memoir::replace_owner(", "memoir::load_header("),
            "forbidden": ("__rt_heap_alloc",),
        }
        source = "memoir::replace_owner(); memoir::load_header();"
        self.assertEqual(audit_migrated_source_contract("consumer.rs", source, contract), [])

    def test_missing_delegation_is_rejected(self):
        """Report each Memoir API that disappears from a migrated consumer."""
        contract = {"required": ("memoir::replace_owner(", "memoir::load_header(")}
        findings = audit_migrated_source_contract(
            "consumer.rs", "memoir::replace_owner();", contract)
        self.assertEqual({finding.code for finding in findings}, {"memoir-delegation"})

    def test_delegation_requires_production_code(self):
        """Neither examples nor test helpers can stand in for the actual call."""
        location = "src/codegen_support/runtime/io/backtrace_variadic.rs"
        contract = MIGRATED_SOURCE_CONTRACTS[location]
        call = "variadic_projection::emit_resolve_value(e, CELL, SCALAR_TAG);"
        for fake in ("// " + call, "/* outer /* nested */ " + call + " */",
                     f'let example = r#"{call}"#;', f'println!("{call}");',
                     "#[test] fn sample() { " + call + " }",
                     "#[cfg(test)] mod example { fn f() { " + call + " } }"):
            with self.subTest(fake=fake):
                findings = audit_migrated_source_contract(location, fake, contract)
                self.assertEqual([f.code for f in findings], ["memoir-delegation"])
        self.assertEqual(audit_migrated_source_contract(location, call, contract), [])

    def test_test_attributes_hide_only_the_exact_item(self):
        """Production operations sharing a line with a test must remain visible."""
        for marker in ("#[test] fn f() {}", "#[cfg(test)] mod tests {}", "#[cfg(test)] mod tests;"):
            with self.subTest(marker=marker):
                call = 'e.call("__rt_heap_alloc");'
                source = call + marker + call
                findings = audit_centralized_memory_access("src/codegen/reader.rs", source)
                self.assertEqual([f.code for f in findings], ["raw-heap-call"] * 2)
                self.assertEqual(len(without_cfg_test_items(source)), len(source))

    def test_raw_heap_alias_and_spacing_are_rejected(self):
        """Indirect names, multiline emitters and copy calls must use typed ownership APIs."""
        for source in ('let allocate = "__rt_heap_alloc"; e.call(allocate);',
                       'const FREE: &str = "__rt_heap_free_safe";',
                       'abi::emit_call_label  (e, "__rt_strcopy");',
                       'e.call\n  (r#"__rt_concat_reserve"#);'):
            with self.subTest(source=source):
                findings = audit_centralized_memory_access("src/codegen/reader.rs", source)
                self.assertEqual([f.code for f in findings], ["raw-heap-call"])

    def test_concat_separator_handles_deep_invalid_nesting(self):
        """Long invalid macro gaps must be rejected without a backtracking search."""
        self.assertIsNone(concat_exits(" )" * 10000))
        self.assertEqual(concat_exits(" , ) } , ] , "), 3)
        self.assertIsNone(concat_exits(", ,"))

    def test_inactive_delegation_cannot_replace_live_cleanup(self):
        """A syntactic match in a non-executing expression cannot discharge ownership."""
        contract = {"required": ("retire(",)}
        for fake in ("if false { retire(p); }", "if cfg!(test) { retire(p); }",
                     "return; retire(p);", "return Ok(()); retire(p);", "if !true { retire(p); }", "let _ = stringify!(retire(p));",
                     "debug_assert!(retire(p));", "#[cfg_attr(all(), cfg(test))] fn fake(){ retire(p); }"):
            with self.subTest(fake=fake):
                self.assertTrue(audit_migrated_source_contract("consumer.rs", "fn f() { " + fake + " }", contract))
        self.assertEqual(audit_migrated_source_contract("consumer.rs",
                         "fn f() { if false { return; } else { retire(p); } }", contract), [])

    def test_owner_arguments_and_branch_changes(self):
        """A call with another slot, register, handle kind or branch is a different transfer."""
        root = Path(__file__).resolve().parents[2]
        for location, before, after in (
            ("io/popen.rs", "RecordOffset::new(64)", "RecordOffset::new(72)"),
            ("io/opendir.rs", "NativeHandleKind::DirectoryStream", "NativeHandleKind::PopenFile"),
            ("io/opendir_glob.rs", "emit_transfer_at(emitter, 80)", "emit_transfer_at(emitter, 88)"),
            ("io/file_get_contents.rs", 'emit_release(emitter, "x0")', 'emit_release(emitter, "x23")'),
            ("io/include_read.rs", "[WORK, BUF]", "[WORK, WORK]"),
            ("io/ob_process.rs", "output::emit_hold_process_exception(emitter);",
             "if enabled { output::emit_hold_process_exception(emitter); }"),
        ):
            path = "src/codegen_support/runtime/" + location
            with self.subTest(path=path):
                source = (root / path).read_text()
                self.assertIn(before, source)
                self.assertEqual(audit_owner_operands(path, source), [])
                self.assertTrue(audit_owner_operands(path, source.replace(before, after, 1)))

    def test_production_registers_and_descriptor_tables(self):
        """Change the register prepared before each transfer and every publication table."""
        root = Path(__file__).resolve().parents[2]
        kinds = set()
        seen = set()
        for path, rows in owner_operands().items():
            source = (root / path).read_text()
            expected = sum(bool(re.search(r'mov (?:x0|rax), [xr]\w+"\); reference_count::|emit_publish_fd_word\(', row))
                           for row in rows)
            pattern = (r'mov (?:x0|rax), (?P<reg>[xr]\w+)"\);\s*(?://[^\n]*)?\s*(?:\}\s*)*'
                       r'(?:elephc_memoir::)?reference_count::|emit_publish_fd_word\([^,]+, FdTable::(?P<table>\w+)')
            matches = list(re.finditer(pattern, without_cfg_test_items(source)))
            self.assertEqual(len(matches), expected, path)
            for match in matches:
                field = "reg" if match["reg"] else "table"
                before = match[field]
                if field == "reg":
                    after = "x14" if before.startswith("x") else "r10"
                    if after == before:
                        after = "x13" if before.startswith("x") else "r11"
                    kinds.add("register")
                else:
                    after = "DirHandles" if before != "DirHandles" else "PopenFiles"
                    kinds.add("table")
                start, end = match.span(field)
                with self.subTest(path=path, offset=start, operand=before):
                    self.assertNotIn((path, start), seen)
                    seen.add((path, start))
                    self.assertEqual(source[start:end], before)
                    self.assertTrue(audit_owner_operands(path, source[:start] + after + source[end:]))
        self.assertEqual(kinds, {"register", "table"})

    def test_ast_mutations_and_legitimate_io(self):
        """Parse complete Rust items. A file read and a mutable reference remain legal."""
        prefix = "crates/elephc-magician/src/ffi/"
        examples = [
            "use elephc_memoir::reference_count as rc; rc::retain(e);",
            "use elephc_memoir::{reference_count::{release as r}}; r(e);",
            "use elephc_memoir::reference_count::retain; retain(e);",
            "unsafe { *slot.add(1) = p; }",
            "std::mem::forget(owner);",
            "if true {} else { output.publish(p, n); }",
            "while false { retire(p); }",
            "for _ in 0..0 { release(p); }",
            "if 1 == 2 { release(p); }",
            "if cfg!(debug_assertions) { cleanup(); }",
            "let _f = || retire(p);",
            "let _ = || retire(p);",
            "drop(|| output.publish(p,n));",
            'let f = || retire(p); log("f"); drop(f);',
            "let _ = false && { release(p); true };",
            "let _ = true || { release(p); false };",
            "if true == false { release(p); }",
            "if true { return; } release(p);",
            "let inc = elephc_memoir::reference_count::retain; inc(e);",
            "(elephc_memoir::reference_count::retain)(e);",
            "std::mem::ManuallyDrop::new(owner);",
            "let discard = std::mem::forget; discard(owner);",
            "v.leak();",
            "unsafe { *slot.offset(1) += 1; }",
            "unsafe { (&mut *slot).clone_from(&x); }",
        ]
        sources = {f"{prefix}bad{i}.rs": "fn f() { " + src + " }" for i, src in enumerate(examples)}
        expected = set(sources)
        good = "unsafe { file.read(&mut buf); let x = &mut n; let b = 1; *x = b; }"
        sources[prefix + "valid.rs"] = "fn f() { *cell.borrow_mut() = x; " + good + " let f = || retire(p); f(); }"
        sources[prefix + "literal.rs"] = 'fn f(){ if false { release_notes(); log("release(owner)"); /* cleanup() */ } }'
        self.assertEqual({f.location for f in audit_rust_syntax(sources)}, expected)
        self.assertEqual(audit_raw_pointer_access(prefix + "valid.rs", good), [])
        io = "fn save(file: &mut std::fs::File) { unsafe { file.write(data); *cell.borrow_mut() = x; } }"
        self.assertEqual(audit_raw_pointer_access(prefix + "valid.rs", io), [])
        self.assertEqual(audit_rust_syntax({prefix + "valid.rs": io}), [])
        for op in ("slot.replace(1)", "slot.swap(other)", "slot.write(&x)", "(*slot) = 0"):
            raw = "fn f(slot: *mut i32) { unsafe { " + op + "; } }"
            self.assertTrue(audit_raw_pointer_access(prefix + "bad.rs", raw), op)

    def test_memoir_internal_mutations(self):
        """Changing a typed helper internally must also break the boundary."""
        root = Path(__file__).resolve().parents[2]
        for file, before, after in (
            ("reference_count", 'emit_call_label("__rt_incref")', 'emit_call_label("__rt_decref_any")'),
            ("reference_count", 'emit_jump("__rt_decref_any")', 'emit_call_label("__rt_decref_any")'),
            ("persistent_text", "a.store_word(t3, t1, 8)", "a.store_word(t3, t1, 0)"),
            ("persistent_text", "count * (1 << ROW_SHIFT)", "count * 8"),
            ("buffers/owned_bytes", "a.store_word(length, record, 8)", "a.store_word(length, record, 0)"),
            ("buffers/owned_bytes", "self.block as u32", "self.guard as u32"),
            ("buffers/native_fd_owner", "FdTable::PopenFiles", "FdTable::DirHandles"),
            ("buffers/native_fd_owner", "table, fd, source, address);", "table, source, fd, address);"),
            ("buffers/native_fd_owner", "source, self.slot.bytes()", "source, 16"),
            ("buffers/native_fd_owner", ' "pclose")', ' "closedir")'),
            ("buffers/fd_tables", "emit_store_to_address(source, address, 0)", "emit_store_to_address(source, address, 8)"),
            ("buffers/owned_bytes", "for slot in buffers {", "for slot in buffers.into_iter().take(1) {"),
            ("buffers/reader_frames", "TAG_BLOCK = 24,", "TAG_BLOCK = 32,"),
            ("buffers/reader_frames", "BUFFER = 72,", "BUFFER = 80,"),
            ("buffers/reader_frames", "BUF = 64,", "BUF = 72,"),
            ("buffers/highlight_owners", "[BUFFER, RESULT]", "[BUFFER, BUFFER]"),
            ("buffers/highlight_owners", "a.load(scan, SCAN)", "a.load(scan, HOLD)"),
            ("buffers/highlight_owners", "a.subi(t1, 1)", "a.addi(t1, 1)"),
            ("buffers/output", 'emit_store_zero_to_symbol("_exc_value", 0)', 'emit_store_zero_to_symbol("_ob_held_exc", 0)'),
            ("persistent_text", "a.mov(ret, t2)", "a.mov(ret, t1)"),
            ("runtime_owner_out", "unsafe { slot.as_ptr().write(std::ptr::null_mut()); }", ""),
            ("runtime_bytes", "*self.pointer = pointer;", "*self.pointer = pointer; *self.pointer = std::ptr::null();"),
            ("reference_count", 'e.emit_call_label("__rt_incref");', 'e.emit_call_label("__rt_incref"); e.emit_call_label("__rt_decref_any");'),
            ("runtime_bytes", "*self.length = length", "*self.length = 0"),
            ("runtime_owner_out", "self.caught |= caught", "self.caught = caught"),
            ("runtime_owner_out", "assert!(owner.is_none_or", "debug_assert!(owner.is_none_or"),
        ):
            path = f"crates/elephc-memoir/src/{file}.rs"
            with self.subTest(path=path, before=before):
                source = (root / path).read_text()
                contract = MIGRATED_SOURCE_CONTRACTS[path]
                self.assertIn(before, source)
                self.assertEqual(audit_migrated_source_contract(path, source, contract), [])
                self.assertTrue(audit_migrated_source_contract(path, source.replace(before, after, 1), contract))

    def test_disguised_production_transfers(self):
        """Rotate inert, duplicated and indirect transfers through real compiler functions."""
        root = Path(__file__).resolve().parents[2]
        variants = (
            "let _ = false && {{ {} true }};",
            "let inc = elephc_memoir::reference_count::retain; inc(emitter); {}",
            "(elephc_memoir::reference_count::retain)(emitter); {}",
            "",
            "for _ in 0..0 {{ {} }}",
            "{} {}",
            "macro_rules! unused {{ () => {{{}}} }}",
            "let f = || {{ {} }}; drop(f);",
        )
        sources = {}
        for path in owner_operands():
            source = (root / path).read_text()
            match = re.search(r"(?m)^[ \t]+(elephc_memoir::reference_count::(?:retain|release)\(emitter\);)", source)
            if match:
                replacement = variants[len(sources) % len(variants)].format(match[1], match[1])
                sources[path] = source[:match.start(1)] + replacement + source[match.end(1):]
        self.assertGreaterEqual(len(sources), len(variants))
        detected = {f.location for f in audit_rust_syntax(sources)}
        for path, changed in sources.items():
            with self.subTest(path=path):
                self.assertTrue(path in detected or audit_owner_operands(path, changed))

    def test_host_transfer_paths(self):
        """Mutate actual host decisions, including both target arms before a shared retain."""
        root = Path(__file__).resolve().parents[2]
        runtime = "src/codegen_support/runtime/"
        for path, before, after in (
            ("src/codegen/eval_argument_helpers.rs", "mov rax, QWORD PTR [rsp + {offset}]", "mov rax, QWORD PTR [rsp + 8]"),
            ("src/codegen/eval_argument_helpers.rs", "ldr x0, [sp, #{offset}]", "ldr x0, [sp, #8]"),
            (runtime + "pdo/pdo_call_agg_step.rs", "ldr x0, [sp, #248]", "ldr x0, [sp, #288]"),
            (runtime + "pdo/pdo_call_agg_step.rs", "mov rax, QWORD PTR [rbp - 16]", "mov rax, QWORD PTR [rbp - 24]"),
            (runtime + "io/popen.rs", "owner.emit_descriptor(emitter)", "emitter.bl_c(\"fileno\")"),
            (runtime + "io/opendir.rs", "owner.emit_descriptor(emitter)", "emitter.bl_c(\"dirfd\")"),
        ):
            with self.subTest(path=path, before=before):
                source = (root / path).read_text()
                self.assertEqual(audit_owner_operands(path, source), [])
                self.assertIn(before, source)
                self.assertTrue(audit_owner_operands(path, source.replace(before, after, 1)))
        for path, before, after in (
            ("src/codegen/web.rs", 'abi::emit_call_label(emitter, "__rt_highlight_release");',
             'if module.web_application { abi::emit_call_label(emitter, "__rt_highlight_release"); }'),
            ("crates/elephc-magician/src/runtime_hooks/release.rs", "RuntimeOwnerInOut::new(pending)",
             "RuntimeOwnerInOut::new(None)"),
            ("crates/elephc-magician/src/runtime_hooks/release.rs", "thrown.record_caught(caught)",
             "thrown.record_caught(!caught)"),
        ):
            source = (root / path).read_text()
            contract = MIGRATED_SOURCE_CONTRACTS[path]
            self.assertEqual(audit_migrated_source_contract(path, source, contract), [])
            self.assertIn(before, source)
            for match in re.finditer(re.escape(before), source):
                with self.subTest(path=path, position=match.start()):
                    changed = source[:match.start()] + after + source[match.end():]
                    self.assertTrue(audit_migrated_source_contract(path, changed, contract))

    def test_formatting_does_not_change_physical_operands(self):
        path = "src/codegen_support/runtime/io/opendir.rs"
        source = (Path(__file__).resolve().parents[2] / path).read_text()
        formatted = source.replace("owner.emit_transfer_at(emitter);", "owner.emit_transfer_at(\n emitter,\n);")
        self.assertEqual(audit_owner_operands(path, formatted), [])
        self.assertTrue(audit_owner_operands(path, source + "\nfn f(){ reference_count :: retain(e); }"))

    def test_dead_code_cannot_hide_local_policy(self):
        """Excluding dead code from required calls must not suppress policy checks."""
        for key in ("forbidden", "forbidden_regex"):
            findings = audit_migrated_source_contract("consumer.rs", "if false { free(x); }", {key: ("free",)})
            self.assertEqual([f.code for f in findings], ["consumer-policy"])

    def test_real_slot_and_register_substitutions(self):
        """Mutate actual host operands independently of the checked-in expected rows."""
        root = Path(__file__).resolve().parents[2]
        operation = re.compile(
            r'\b(?:Native\w*Owner|frame_owners|incref|packed_slots|owned_bytes|native_words)::'
            r'emit_(?:close_at|transfer_at|retire_runtime_slot|retain_staged_pointer|'
            r'release_frame_vector|release_safe|release|retire_spill)\(emitter, (\d+|"[xr]\w+")(?=[,)])'
        )
        kinds = set()
        for path in owner_operands():
            source = (root / path).read_text()
            match = operation.search(without_cfg_test_items(source))
            if not match:
                continue
            with self.subTest(path=path):
                slot = match[1]
                kinds.add("slot" if slot.isdigit() else "register")
                other = str(int(slot) + 8) if slot.isdigit() else ('"x23"' if slot != '"x23"' else '"x24"')
                mutated = source[:match.start(1)] + other + source[match.end(1):]
                self.assertEqual(audit_owner_operands(path, source), [])
                self.assertTrue(audit_owner_operands(path, mutated))
        self.assertEqual(kinds, {"slot", "register"})

    def test_reference_count_handoffs_are_memoir_only(self):
        """The compiler cannot issue either direct or tail reference count calls."""
        path = "src/codegen_support/runtime/io/new.rs"
        for symbol in ("__rt_incref", "__rt_decref_any"):
            for statement in ('abi::emit_call_label(e, "{}");', 'e.instruction("bl {}");',
                              'e.instruction("jmp {}");', 'a.call("{}");'):
                self.assertTrue(audit_centralized_memory_access(path, statement.format(symbol)))
            self.assertTrue(audit_memory_assembly_template("new.S", "call " + symbol))
        self.assertTrue(audit_owner_operands(path, "fn x() { reference_count::release(e); }"))
        self.assertTrue(owner_operands())

    def test_cleanup_policy_and_result_ownership_mutations(self):
        """Exercise actual Magician, Memoir and hosted C sites without editing the checkout."""
        root = Path(__file__).resolve().parents[2]
        for path, before, after in (
            ("crates/elephc-magician/src/ffi/mbstring_array_references.rs", "ReleaseOrder::Reverse", "ReleaseOrder::Forward"),
            ("crates/elephc-magician/src/ffi/dynamic_destructors.rs", "CleanupErrorPolicy::First", "CleanupErrorPolicy::Ignore"),
            ("crates/elephc-memoir/src/runtime_owner_out.rs", "output.publish_optional(cleanup(earlier))", "let _ = cleanup(earlier)"),
            ("src/phpext/objects_host.c", "ep_object_index_discard_empty(&request->wrappers)", "ep_object_index_discard_empty(&request->native)"),
        ):
            with self.subTest(path=path):
                s = (root / path).read_text()
                contract = MIGRATED_SOURCE_CONTRACTS[path]
                self.assertEqual(audit_migrated_source_contract(path, s, contract), [])
                self.assertTrue(audit_migrated_source_contract(path, s.replace(before, after, 1), contract))

    def test_magician_native_ownership_shortcuts(self):
        """Type aliases, leaking conversions and unsafe pointer methods stay behind Memoir."""
        path = "crates/elephc-magician/src/ffi/consumer.rs"
        for code in ("type Owner = Box<u8>; Owner::into_raw(x);", "Box::leak(b);",
                     "Vec::into_raw_parts(v);", "CString::into_raw(c);"):
            self.assertTrue(audit_raw_ffi_box_ownership(path, code))
        for code in ("p.read()", "p.write(x)", "p.write(&x)", "p.copy_to(q,n)", "*slot = p", "System.dealloc(p,l)"):
            self.assertTrue(audit_raw_pointer_access(path, "unsafe { " + code + "; }"))
        binding = "let Value { slot, .. } = &mut value else { return 0; };"
        self.assertEqual(audit_raw_pointer_access(path, "unsafe { " + binding + "*slot = x; }"), [])
        self.assertTrue(audit_raw_pointer_access(path, "unsafe { " + binding + "let slot = p; *slot = x; }"))
        self.assertEqual(audit_raw_pointer_access(path, "file.read(&mut buf);"), [])

    def test_only_live_identifiers_can_satisfy_delegation(self):
        """Compound test predicates and local lookalikes must not stand in for production calls."""
        contract = {"required": ("release(",)}
        for code in ("local_release(x);", "#[cfg(any())] fn f() { release(x); }",
                     "#[cfg(any(test))] fn f() { release(x); }",
                     "#[cfg(all(test, unix))] fn f() { release(x); }",
                     "#[cfg(not(not(test)))] fn f() { release(x); }"):
            with self.subTest(code=code):
                self.assertTrue(audit_migrated_source_contract("consumer.rs", code, contract))
        for predicate in ("any(test, unix)", "all(not(test), unix)", "not(test)"):
            code = "#[cfg(" + predicate + ")] fn f() { release(x); }"
            self.assertEqual(audit_migrated_source_contract("consumer.rs", code, contract), [])

    def test_single_cleanup_deletions_are_detected(self):
        """Delete a real call in each consumer with repeated standalone lifetime operations."""
        root = Path(__file__).resolve().parents[2]
        tested = set()
        for location, functions in repeated_call_contracts().items():
            source = (root / location).read_text()
            self.assertEqual(audit_repeated_calls(location, source), [], location)
            calls = [call for steps in functions.values() for call in steps]
            for name in dict.fromkeys(calls):
                if calls.count(name) < 2 or not re.search("release|retire|acquire|retain|incref|decref|cleanup|destroy|free", name):
                    continue
                lines = list(re.finditer(r"(?m)^[ \t]*" + re.escape(name) + r"\([^;\n]*\);[ \t]*$", source))
                if len(lines) < 2:
                    continue
                for line in (lines[0], lines[-1]):
                    broken = source[:line.start()] + source[line.end():]
                    with self.subTest(location=location, offset=line.start()):
                        self.assertTrue(audit_repeated_calls(location, broken))
                        disabled = source[:line.start()] + "if false { " + line.group() + " }" + source[line.end():]
                        self.assertTrue(audit_repeated_calls(location, disabled))
                tested.add(location)
                break
        self.assertGreaterEqual(len(tested), 29)

    def test_replacing_one_repeated_call_cannot_hide_behind_another_backend(self):
        """Replace one occurrence per inventoried file, including hosted C templates."""
        root = Path(__file__).resolve().parents[2]
        for location, functions in repeated_call_contracts().items():
            source = (root / location).read_text()
            calls = [call for steps in functions.values() for call in steps]
            for call in dict.fromkeys(calls):
                if calls.count(call) < 2:
                    continue
                prefix = "" if call.startswith(".") else r"(?<!\w)"
                match = re.search(prefix + re.escape(call) + r"\s*\(", source)
                with self.subTest(location=location, call=call):
                    self.assertIsNotNone(match)
                    edited = source[:match.start()] + "alternate(" + source[match.end():]
                    self.assertTrue(audit_repeated_calls(location, edited))
                break

    def test_scope_snapshot_cannot_bypass_pending_transaction(self):
        """Other FFI functions in the same file cannot satisfy snapshot release obligations."""
        location = "crates/elephc-magician/src/ffi/scope.rs"
        source = (Path(__file__).resolve().parents[2] / location).read_text()
        contract = MIGRATED_SOURCE_CONTRACTS[location]
        self.assertEqual(audit_migrated_source_contract(location, source, contract), [])
        for call in ("RuntimeOwnerOut::replace_pending(", "release_native_owner_batch("):
            self.assertTrue(audit_migrated_source_contract(location, source.replace(call, "local("), contract))

    def test_raw_transitions_in_production_and_test_named_files(self):
        """File suffixes do not grant exemptions for native ownership transitions."""
        for name in ("contests.rs", "ffi/tests.rs", "ffi/tests/helper.rs", "ffi/consumer.rs"):
            path = "crates/elephc-magician/src/" + name
            for code in ("Box::<Vec<u8>>::from_raw(p)", "use std::boxed::Box as O; O::into_raw(x)"):
                self.assertTrue(audit_raw_ffi_box_ownership(path, code))
            for code in ("std::ptr::read(p)", "core::ptr::copy(a, b, n)", "std::ptr::drop_in_place(p)",
                         "std::alloc::dealloc(p, layout)", "libc::free(p)", "use std::ptr as p; p::write(x, v)",
                         "use std::ptr::{read, write};"):
                with self.subTest(path=path, code=code):
                    self.assertTrue(audit_raw_pointer_access(path, code))
            self.assertTrue(audit_raw_ffi_slice_construction(path, "ptr::slice_from_raw_parts_mut(p,n)"))
            self.assertTrue(audit_raw_ffi_byte_writes(path, "p.copy_to_nonoverlapping(q, n)"))
            self.assertEqual(audit_raw_pointer_access(path, "std::fs::read(path)"), [])

    def test_nested_and_encoded_calls_and_assembly_variants(self):
        """Recognize final symbol spelling, instruction suffixes and local labels."""
        for code in ('let alloc = "malloc"; e.call(alloc);', 'let f = concat!("mal", "loc"); e.call(f);', r'e.call("__rt_heap_\x61lloc");',
                     r'e.call("__rt_heap_\u{61}lloc");', 'e.instruction("callq __rt_heap_alloc");',
                     'e.call(concat!("__rt_",concat!("heap_", "alloc")));',
                     'e.call(concat!(concat!("__rt_", "heap_"), "alloc"));'):
            with self.subTest(code=code):
                self.assertTrue(audit_centralized_memory_access("src/codegen/extra.rs", code))
        for line in ("L1: call malloc@PLT", "callq _free", "1: bl _malloc", "CALL __rt_heap_free",
                     "callq __rt_heap_alloc", "jmpq __rt_heap_free", "call other; call __rt_heap_alloc"):
            with self.subTest(line=line):
                self.assertTrue(audit_memory_assembly_template("helper.S", line))
        self.assertEqual(audit_memory_assembly_template("helper.S", "# call malloc\n/* callq _free */"), [])

    def test_each_backend_must_acquire_its_own_hash_payload(self):
        """Mutate actual consumers, including a complete omission on just one target."""
        for name in ("hash_slice", "hash_spread"):
            location = f"src/codegen_support/runtime/arrays/{name}.rs"
            contract = MIGRATED_SOURCE_CONTRACTS[location]
            source = (Path(__file__).resolve().parents[2] / location).read_text()
            self.assertEqual(audit_migrated_source_contract(location, source, contract), [])
            for line in (line for line in source.splitlines() if ".emit_acquire_for_insert(" in line):
                with self.subTest(name=name, line=line):
                    altered = line.replace("true", "false") if "true" in line else line.replace("false", "true")
                    self.assertTrue(audit_migrated_source_contract(location, source.replace(line, altered), contract))
                    broken = source.replace(line, "// " + line, 1)
                    findings = audit_migrated_source_contract(location, broken, contract)
                    self.assertTrue(any(f.code == "memoir-delegation" for f in findings))

    def test_ownership_steps_cannot_be_borrowed_from_another_function(self):
        """A missing step stays missing across functions and misleading raw-string braces."""
        contract = {"function_sequences": (("read", "adopt(", "release("),)}
        good = 'fn read() { adopt(); let text = r#"}"#; release(); }'
        self.assertEqual(audit_migrated_source_contract("consumer.rs", good, contract), [])
        for bad in ("fn read() { adopt(); } fn other() { release(); }",
                    "fn read() { release(); adopt(); }", "#[test] " + good):
            findings = audit_migrated_source_contract("consumer.rs", bad, contract)
            self.assertEqual([f.code for f in findings], ["memoir-delegation"])

    def test_test_filenames_cannot_hide_actual_emitter_calls(self):
        """Assembly expectations and live calls differ even in a test helper file."""
        for path in ("src/codegen/foo_tests.rs", "src/codegen/tests/helper.rs", "src/tests.rs",
                     "src/codegen_support/runtime/sysv_call_alignment.rs"):
            self.assertEqual(audit_centralized_memory_access(path, 'let expected = "bl __rt_heap_alloc";'), [])
            table = 'const ENTRIES: [(&str, &[&str]); 1] = [("fixture", &["__rt_heap_alloc"])];'
            self.assertEqual(audit_centralized_memory_access(path, table), [])
            for live in ('e.call("__rt_heap_alloc");', 'e.instruction("bl __rt_heap_alloc");',
                         'let alias = "__rt_heap_alloc"; e.call(alias);'):
                with self.subTest(path=path, live=live):
                    findings = audit_centralized_memory_access(path, live)
                    self.assertEqual([f.code for f in findings], ["raw-heap-call"])

    def test_split_literal_and_spaced_storage_access_are_rejected(self):
        """Formatting a call or building its label at compile time must not bypass the audit."""
        for code, expected in (
            ('fn label() -> &\'static str { "__rt_heap_alloc" }', "raw-heap-call"),
            ('e.call(concat!["__rt_", /* split */ "heap_alloc"]);', "raw-heap-call"),
            ('e.call(concat! { "__rt_", "heap_", "free" });', "raw-heap-call"),
            ('e.call(concat!("__rt_", "heap_", "alloc"));', "raw-heap-call"),
            ('abi::emit_symbol_address /* typed? */ (e, "x9", "_heap_off");', "physical-memory-access"),
            ('e.instruction  (r#"ldr x9, [x10, _heap_off]"#);', "physical-memory-access"),
        ):
            with self.subTest(code=code):
                findings = audit_centralized_memory_access("src/codegen/reader.rs", code)
                self.assertEqual([f.code for f in findings], [expected])

    def test_assembly_labels_do_not_hide_heap_calls(self):
        """Templates follow the same allocation, release and copy rules as Rust emitters."""
        for instruction in ("bl __rt_heap_alloc", "jmp __rt_heap_free", "call __rt_strcopy"):
            with self.subTest(instruction=instruction):
                findings = audit_memory_assembly_template("helper.S", "entry: " + instruction)
                self.assertEqual([f.code for f in findings], ["raw-heap-call"])
        self.assertEqual(audit_memory_assembly_template("helper.S", "// example: bl __rt_heap_alloc"), [])

    def test_regex_delegation_requires_production_code(self):
        """A raw diagnostic string cannot satisfy a structural contract."""
        contract = {"required_regex": (r"storage::emit_\w+\(",)}
        sample = 'let example = r#"storage::emit_load();"#;'
        findings = audit_migrated_source_contract("consumer.rs", sample, contract)
        self.assertEqual([f.code for f in findings], ["memoir-delegation"])

    def test_production_order_cannot_be_faked_by_a_comment(self):
        """A missing guard stays missing even when its spelling survives in comments."""
        contract = {"required_before_each": (("guard(", "release("),)}
        for fake in ("/* guard(); */", 'let sample = "guard();";'):
            findings = audit_migrated_source_contract("consumer.rs", fake + "release();", contract)
            self.assertEqual([f.code for f in findings], ["memoir-delegation"])

    def test_reader_and_projection_owners_cover_each_path(self):
        """One valid emitter must not hide a missing guard in the next one."""
        for path in ("io/include_open", "io/include_read", "system/json_encode_object"):
            location = f"src/codegen_support/runtime/{path}.rs"
            contract = MIGRATED_SOURCE_CONTRACTS[location]
            steps = contract["required"]
            safe = "\n".join(steps) + "\n"
            if path == "io/include_read":
                safe = "fn done() { unlink_and_release(a); owned_bytes::emit_reader_result(a, out, buf, size); }\n" + safe
            self.assertEqual(audit_migrated_source_contract(location, safe, contract), [])
            for before, after in contract["required_before_each"]:
                with self.subTest(path=path, before=before):
                    broken = safe + safe.replace(before, "")
                    findings = audit_migrated_source_contract(location, broken, contract)
                    self.assertTrue(any(f.code == "memoir-delegation" for f in findings))

    def test_metadata_guard_surrounds_each_receiver(self):
        """A missing or late argument guard on either architecture must fail."""
        location = "src/codegen_support/runtime/io/user_wrapper_path_op.rs"
        contract = MIGRATED_SOURCE_CONTRACTS[location]
        publish = "METADATA_OWNER.emit_publish("
        receiver = "PATH_OWNER.emit_publish("
        retire = "METADATA_OWNER.emit_retire_boxed("
        prefix = "\n".join(item for item in contract["required"] if item != receiver)
        safe = "\n".join((publish, receiver, retire))
        source = prefix + "\n" + safe + "\n"
        self.assertEqual(audit_migrated_source_contract(location, source + safe, contract), [])
        for broken in ((receiver, retire), (receiver, publish, retire), (publish, receiver)):
            with self.subTest(broken=broken):
                findings = audit_migrated_source_contract(location, source + "\n".join(broken), contract)
                self.assertTrue(any(f.code == "memoir-delegation" for f in findings))

    def test_property_binding_retires_each_reference_read(self):
        """One protected binding cannot mask a later unguarded property write."""
        for kind, binding in (("instance", "context.bind_dynamic_property_alias(identity,"),
                              ("static", "context.bind_static_property_alias(&declaring_class,")):
            location = f"crates/elephc-magician/src/interpreter/statements/{kind}_property_access.rs"
            pairs = MIGRATED_SOURCE_CONTRACTS[location]["required_before_each"]
            contract = {"required_before_each": tuple(pair for pair in pairs if pair[1] == binding)}
            self.assertTrue(contract["required_before_each"])
            safe = "with_consumed_eval_cell(value, " + binding + "\n"
            self.assertEqual(audit_migrated_source_contract(location, safe * 2, contract), [])
            findings = audit_migrated_source_contract(location, safe + binding, contract)
            self.assertEqual([finding.code for finding in findings], ["memoir-delegation"])

    def test_owner_slot_reservation_precedes_every_foreign_attach(self):
        """A session constructor cannot run before its potentially allocating table reservation."""
        contract = {"required_before_each": (("reserve_slot()", "attach_session()"),)}
        safe = "reserve_slot(); attach_session(); reserve_slot(); attach_session();"
        self.assertEqual(audit_migrated_source_contract("consumer.rs", safe, contract), [])
        for unsafe in (
            "attach_session(); reserve_slot();",
            "reserve_slot(); attach_session(); attach_session();",
            "reserve_slot(); reserve_slot(); attach_session(); attach_session();",
        ):
            with self.subTest(source=unsafe):
                findings = audit_migrated_source_contract("consumer.rs", unsafe, contract)
                self.assertEqual([finding.code for finding in findings], ["memoir-delegation"])

    def test_reintroduced_physical_policy_is_rejected(self):
        """Reject direct allocator or runtime-global policy after centralization."""
        contract = {"forbidden": ("__rt_heap_alloc", "_heap_max")}
        findings = audit_migrated_source_contract(
            "consumer.rs", 'emit("__rt_heap_alloc"); emit("_heap_max");', contract)
        self.assertEqual([finding.code for finding in findings],
                         ["consumer-policy", "consumer-policy"])

    def test_production_policy_allows_assembly_assertions_in_tests(self):
        """Ignore test fixtures without hiding production that follows their module."""
        contract = {"production_forbidden": ("__rt_fd_table_clear",)}
        source = '#[cfg(test)]\nmod tests { const LABEL: &str = "__rt_fd_table_clear"; }'
        self.assertEqual(audit_migrated_source_contract("consumer.rs", source, contract), [])

        findings = audit_migrated_source_contract(
            "consumer.rs", 'emit("__rt_fd_table_clear");', contract)
        self.assertEqual([finding.code for finding in findings], ["consumer-policy"])

        interspersed = (
            '#[cfg(test)]\nmod tests { const LABEL: &str = "__rt_fd_table_clear"; }\n'
            'fn production() { emit("__rt_fd_table_clear"); }'
        )
        findings = audit_migrated_source_contract("consumer.rs", interspersed, contract)
        self.assertEqual([finding.code for finding in findings], ["consumer-policy"])

    def test_raw_ffi_box_ownership_is_memoir_only(self):
        """Reject production raw Box transitions while ignoring cfg(test) fixtures."""
        source = "let raw = Box::into_raw(owner); unsafe { Box::from_raw(raw) };"
        findings = audit_raw_ffi_box_ownership("crates/elephc-magician/src/ffi/context.rs", source)
        self.assertEqual(
            [finding.code for finding in findings],
            ["raw-box-owner", "raw-box-owner"],
        )
        fixture = "#[cfg(test)] mod tests { fn raw() { Box::into_raw(Box::new(1)); } }"
        self.assertEqual(
            audit_raw_ffi_box_ownership("crates/elephc-magician/src/context.rs", fixture),
            [],
        )

    def test_staged_owner_release_requires_live_inventory(self):
        """Find a detached cleanup even if comments separate the method calls."""
        path = "crates/elephc-magician/src/interpreter/operands.rs"
        fixture = """
            fn retire() {
                owners.take_all() /* frame becomes empty */ .release(order, errors, release);
                owners.release_with_policy(order, errors, release);
                retire_owner_batch(owners.take_all(), order, errors, release);
            }
            #[cfg(test)]
            fn standalone_inventory() { owners.take_all().release(order, errors, release); }
        """
        findings = audit_staged_owner_release(path, fixture)
        self.assertEqual([finding.code for finding in findings], ["detached-owner-release"])

    def test_raw_ffi_slice_construction_is_memoir_only(self):
        """Reject production raw slices while ignoring tests and compiler-only code."""
        source = "unsafe { std::slice::from_raw_parts(pointer, length) };"
        findings = audit_raw_ffi_slice_construction(
            "crates/elephc-magician/src/ffi/context.rs",
            source,
        )
        self.assertEqual([finding.code for finding in findings], ["raw-slice-borrow"])
        fixture = "#[cfg(test)] mod tests { fn raw() { std::slice::from_raw_parts(p, n); } }"
        self.assertEqual(
            audit_raw_ffi_slice_construction(
                "crates/elephc-magician/src/ffi/context.rs",
                fixture,
            ),
            [],
        )
        self.assertEqual(audit_raw_ffi_slice_construction("src/compiler.rs", source), [])

    def test_raw_ffi_c_string_borrow_is_memoir_only(self):
        """Reject foreign C-string borrows in production Magician code."""
        path = "crates/elephc-magician/src/ffi/context.rs"
        fixture = """
            fn native() { unsafe { std::ffi::CStr::from_ptr(pointer) }; }
            fn central() { unsafe { runtime_bytes::copy_c_string(pointer) }; }
            #[cfg(test)]
            fn fixture() { unsafe { CStr::from_ptr(pointer) }; }
        """
        findings = audit_raw_ffi_slice_construction(path, fixture)
        self.assertEqual([finding.code for finding in findings], ["raw-c-string-borrow"])

    def test_raw_ffi_byte_writes_are_memoir_only(self):
        """Reject production raw pointer copies while ignoring test fixtures."""
        source = "unsafe { std::ptr::copy_nonoverlapping(source, destination, length) };"
        findings = audit_raw_ffi_byte_writes(
            "crates/elephc-magician/src/ffi/callback.rs",
            source,
        )
        self.assertEqual([finding.code for finding in findings], ["raw-byte-write"])
        fixture = "#[cfg(test)] mod tests { fn raw() { std::ptr::write_bytes(p, 0, n); } }"
        self.assertEqual(
            audit_raw_ffi_byte_writes(
                "crates/elephc-magician/src/ffi/callback.rs",
                fixture,
            ),
            [],
        )

    def test_raw_pointer_access_is_memoir_only(self):
        """Reject host and generated raw dereferences while ignoring test fixtures."""
        source = (
            "unsafe { pointer.read_unaligned(); pointer.write_unaligned(value); "
            "pointer.read_volatile(); pointer.write_volatile(value); }"
        )
        findings = audit_raw_pointer_access(
            "crates/elephc-magician/src/interpreter/builtins/raw_memory/ptr_get.rs",
            source,
        )
        self.assertEqual(
            [finding.code for finding in findings],
            [
                "raw-pointer-access", "raw-pointer-access",
                "raw-pointer-access", "raw-pointer-access",
            ],
        )
        fixture = "#[cfg(test)] mod tests { fn raw() { pointer.read_unaligned(); } }"
        self.assertEqual(
            audit_raw_pointer_access(
                "crates/elephc-magician/src/interpreter/builtins/raw_memory/ptr_get.rs",
                fixture,
            ),
            [],
        )
        emitted = 'emitter.instruction("ldr x0, [x0]");'
        findings = audit_raw_pointer_access(
            "src/codegen/lower_inst/builtins/pointers.rs",
            emitted,
        )
        self.assertEqual([finding.code for finding in findings], ["raw-pointer-emission"])

    def test_coroutine_geometry_cannot_escape_memoir(self):
        """Reject physical coroutine constants in compiler and Magician consumers."""
        source = "let field = FIBER_STATE_OFFSET; let size = FIBER_OBJECT_SIZE; let state = FIBER_STATE_RUNNING;"
        findings = audit_coroutine_storage_geometry("src/runtime.rs", source)
        self.assertEqual(
            [finding.code for finding in findings],
            ["coroutine-layout", "coroutine-layout", "coroutine-layout"],
        )

    def test_runtime_storage_geometry_cannot_escape_memoir(self):
        """Reject migrated resource, iterator and callable layout constants in consumers."""
        source = (
            "let iterator = ITER_VALUE_TAG_OFFSET_DELTA; "
            "let callable = CALLABLE_DESC_INVOKER_OFFSET; "
            "let handler = TRY_HANDLER_JMP_BUF_OFFSET; "
            "let trace = TRACE_CURSOR_OFFSET; "
            "let pcntl = PCNTL_CPU_FRAME_BYTES; "
            "let fd_pointer = DESC_PTR;"
        )
        findings = audit_memoir_storage_geometry("src/runtime.rs", source)
        self.assertEqual(
            [finding.code for finding in findings],
            [
                "memoir-layout",
                "memoir-layout",
                "memoir-layout",
                "memoir-layout",
                "memoir-layout",
                "memoir-layout",
            ],
        )
        self.assertEqual(
            audit_memoir_storage_geometry(
                "src/runtime.rs",
                "IteratorField::ValueTag.frame_offset(offset);",
            ),
            [],
        )
        self.assertEqual(
            audit_coroutine_storage_geometry(
                "src/runtime.rs",
                "coroutine_storage::emit_load_state(emitter, state, fiber);",
            ),
            [],
        )
        self.assertEqual(
            audit_memoir_storage_geometry(
                "src/runtime.rs",
                "fd_tables::emit_fd_slot_address(emitter, table, fd, dest, scratch);",
            ),
            [],
        )

    def test_direct_runtime_storage_access_is_rejected(self):
        """Keep physical output and stream symbols behind Memoir's typed facade."""
        source = 'abi::emit_symbol_address(emitter, "x9", "_ob_level");'
        findings = audit_centralized_memory_access("consumer.rs", source)
        self.assertEqual([finding.code for finding in findings],
                         ["physical-memory-access"])

    def test_core_heap_geometry_access_is_rejected(self):
        """Keep the arena extent and object handle index behind Memoir helpers."""
        for symbol in ("_heap_buf", "_heap_off", "_obj_handle_index"):
            with self.subTest(symbol=symbol):
                source = f'abi::emit_symbol_address(emitter, "x9", "{symbol}");'
                findings = audit_centralized_memory_access("consumer.rs", source)
                self.assertEqual([finding.code for finding in findings],
                                 ["physical-memory-access"])

    def test_safe_heap_release_requires_memoir(self):
        """Reject direct safe releases, including calls inside assembly templates."""
        for source in (
            'abi::emit_call_label(emitter, "__rt_heap_free_safe");',
            'a.call("__rt_heap_free_safe");',
            'emitter.instruction("bl __rt_heap_free_safe");',
            'frame_owners::emit_release(emitter, slot, "__rt_heap_free");',
        ):
            with self.subTest(source=source):
                findings = audit_centralized_memory_access("consumer.rs", source)
                self.assertEqual([finding.code for finding in findings], ["raw-heap-call"])
        findings = audit_memory_assembly_template(
            "src/codegen_support/runtime/example.s", "    call __rt_heap_free_safe\n",
        )
        self.assertEqual([finding.code for finding in findings], ["raw-heap-call"])

    def test_array_runtime_requires_memoir_for_calls_and_tail_transfers(self):
        """Catch physical refcount operations even when a leaf returns by tail transfer."""
        location = "src/codegen_support/runtime/arrays/example.rs"
        for source in (
            'emitter.instruction("b __rt_incref");',
            'emitter.instruction("jmp __rt_incref");',
            'abi::emit_call_label(emitter, "__rt_decref_hash");',
            'emitter.emit_call_label("__rt_str_persist");',
        ):
            with self.subTest(source=source):
                findings = audit_centralized_memory_access(location, source)
                self.assertEqual([finding.code for finding in findings], ["raw-heap-call"])
        self.assertEqual(
            audit_centralized_memory_access(
                location, 'incref::emit_tail_retain_pointer(emitter, "x9");',
            ),
            [],
        )
        findings = audit_memory_assembly_template(
            "src/codegen_support/runtime/arrays/example.s",
            "    jmp __rt_incref\n",
        )
        self.assertEqual([finding.code for finding in findings], ["raw-heap-call"])

    def test_new_static_storage_symbols_are_discovered_without_a_gate_list_edit(self):
        """Reject direct access to a symbol derived from a new typed Memoir declaration."""
        memoir = 'pub const SLOT: StaticStorage = StaticStorage { symbol: "_new_owner_slot", bytes: 8 };'
        symbols = discover_centralized_memory_symbols([memoir])
        source = (
            'abi::emit_symbol_address(\n'
            '    emitter,\n'
            '    "x9",\n'
            '    "_new_owner_slot",\n'
            ');'
        )
        findings = audit_centralized_memory_access("consumer.rs", source, symbols)
        self.assertEqual([finding.code for finding in findings],
                         ["physical-memory-access"])

    def test_embedded_assembly_storage_access_is_rejected(self):
        """Reject Memoir symbols embedded in a longer assembly instruction string."""
        source = 'emitter.instruction("mov r10, QWORD PTR [rip + _heap_buf]");'
        findings = audit_centralized_memory_access("consumer.rs", source)
        self.assertEqual([finding.code for finding in findings],
                         ["physical-memory-access"])

    def test_commented_storage_names_are_not_physical_accesses(self):
        """Ignore storage names in line and block comments beside real emitter calls."""
        source = '''
// the result sits in _concat_buf and advances _concat_off
concat_scratch::emit_publish_reservation(emitter);
/* _ftp_resp_buf is reached through its typed facade. */
io_scratch::FTP_RESPONSE.emit_address(emitter, "rsi");
'''
        self.assertEqual(audit_centralized_memory_access("consumer.rs", source), [])

    def test_emitted_diagnostic_comments_are_not_physical_accesses(self):
        """Ignore typed storage names in generated assembly comments."""
        source = '''
emitter.comment("-- output is staged in _concat_buf --");
concat_scratch::emit_publish_reservation(emitter);
'''
        self.assertEqual(audit_centralized_memory_access("consumer.rs", source), [])

    def test_raw_assembly_storage_access_is_rejected(self):
        """Reject physical storage embedded in a Rust raw string literal."""
        source = 'emitter.instruction(r#"ldr x9, [x10, _heap_off]"#);'
        findings = audit_centralized_memory_access("consumer.rs", source)
        self.assertEqual([finding.code for finding in findings],
                         ["physical-memory-access"])

    def test_common_directive_storage_symbols_are_discovered(self):
        """Derive core arena symbols from Memoir's generated common declarations."""
        memoir = 'out.push_str(&target.aligned_common("_new_heap_arena", heap_size, 16));'
        symbols = discover_centralized_memory_symbols([memoir])
        self.assertIn("_new_heap_arena", symbols)

    def test_loop_declared_common_storage_symbols_are_discovered(self):
        """Derive literal and named storage symbols declared by one common loop."""
        memoir = '''
const HEAD: &str = "_registry_head";
for symbol in [
    "_registry_count",
    HEAD,
] {
    out.push_str(&target.common(symbol, 8));
}
'''
        symbols = discover_centralized_memory_symbols([memoir])
        self.assertIn("_registry_count", symbols)
        self.assertIn("_registry_head", symbols)

    def test_static_owner_constant_symbols_are_discovered(self):
        """Follow named string constants used by typed static owner declarations."""
        memoir = (
            'pub const HEAD: &str = "_named_owner_slot";\n'
            'pub const STORAGE: StaticStorage = StaticStorage { symbol: HEAD, bytes: 8 };'
        )
        symbols = discover_centralized_memory_symbols([memoir])
        self.assertIn("_named_owner_slot", symbols)

    def test_static_record_head_symbols_are_discovered(self):
        """Treat borrowed activation heads as centralized physical storage too."""
        memoir = 'pub const HEAD: StaticRecordHead = StaticRecordHead::new("_record_head");'
        symbols = discover_centralized_memory_symbols([memoir])
        self.assertIn("_record_head", symbols)

    def test_builtin_diagnostic_snapshot_words_are_discovered(self):
        """Recognize typed diagnostic snapshot words without treating branch labels as storage."""
        memoir = 'Field::Owner => "_uncaught_internal_frame_owner"'
        symbols = discover_centralized_memory_symbols([memoir])
        source = 'abi::emit_symbol_address(emitter, "x9", "_uncaught_internal_frame_owner");'
        findings = audit_centralized_memory_access("consumer.rs", source, symbols)
        self.assertEqual([finding.code for finding in findings], ["physical-memory-access"])
        self.assertNotIn("__rt_uncaught_internal_frame_none", symbols)

    def test_program_storage_cannot_return_to_raw_common_declarations(self):
        """Require compiler-selected mutable owner storage to use Memoir shapes."""
        source = 'out.push_str(&comm_directive("_gvar_x", 16, target));'
        findings = audit_mutable_storage_declarations(
            "src/codegen_support/runtime/data/user.rs",
            source,
        )
        self.assertEqual([finding.code for finding in findings],
                         ["untyped-memory-storage"])

    def test_stack_sized_owner_storage_cannot_use_add_comm(self):
        """Reject dynamic PHP value slots that bypass DataSection's typed storage methods."""
        source = 'data.add_comm(symbol, ty.codegen_repr().stack_size().max(8));'
        findings = audit_mutable_storage_declarations("src/codegen/helper.rs", source)
        self.assertEqual([finding.code for finding in findings],
                         ["untyped-memory-storage"])

    def test_variable_sized_common_storage_requires_a_memoir_shape(self):
        """Reject non-scalar buffers even when their size is not a PHP stack size."""
        source = 'data.add_comm(storage.symbol.to_owned(), storage.bytes);'
        findings = audit_mutable_storage_declarations("src/codegen/helper.rs", source)
        self.assertEqual([finding.code for finding in findings],
                         ["untyped-memory-storage"])

    def test_scalar_common_storage_remains_allowed(self):
        """Keep ordinary one-word flags outside the shape gate."""
        source = 'data.add_comm("_flag".to_owned(), 8);'
        self.assertEqual(
            audit_mutable_storage_declarations("src/codegen/helper.rs", source),
            [],
        )

    def test_exception_abi_names_are_private_to_memoir(self):
        """Reject even non-primitive raw mentions so tests cannot normalize duplication."""
        for symbol in ("_exc_value", "_exc_handler_top", "_exc_call_frame_top"):
            with self.subTest(symbol=symbol):
                findings = audit_exception_abi_symbols(
                    "src/codegen/helper.rs",
                    f'assert!(assembly.contains("{symbol}"));',
                )
                self.assertEqual([finding.code for finding in findings], ["exception-abi"])

    def test_protected_callback_offsets_are_owned_by_memoir(self):
        """Reject physical protected-frame spill offsets in migrated callback bodies."""
        location = "src/codegen_support/runtime/eval_bridge/output.rs"
        source = 'emitter.instruction("ldr x0, [sp, #224]");'
        findings = audit_protected_callback_geometry(location, source)
        self.assertEqual(
            [finding.code for finding in findings],
            ["protected-callback-layout"],
        )

    def test_protected_callback_geometry_rejects_recomputed_spills(self):
        """Check constants, generic ABI helpers, and additional stack reservations."""
        root = "src/codegen_support/runtime/"
        for path, snippet in [
            ("eval_bridge/spl_storage_write.rs", "let spill = TRY_HANDLER_SLOT_SIZE + 8;"),
            ("objects/native_debug.rs", "abi::emit_load_temporary_stack_slot(emitter, reg, 232);"),
            ("strings/mbstring/array_value/eval_references.rs", 'emitter.instruction("ldr x9, [sp, #344]");'),
            ("new.rs", 'emit_protected(e, "body", body); emitter.instruction("ldr x0, [sp, #224]");'),
        ]:
            with self.subTest(path=path):
                findings = audit_protected_callback_geometry(root + path, snippet)
                self.assertEqual([finding.code for finding in findings], ["protected-callback-layout"])

    def test_resumable_exception_chaining_requires_memoir_transaction(self):
        """Reject a new hand-composed chain call even when the exception slot is typed."""
        path = "src/codegen_support/runtime/arrays/array_reduce_boxed.rs"
        source = 'abi::emit_call_label(emitter, "__rt_exception_chain");'
        findings = audit_resumable_exception_ownership(path, source)
        self.assertEqual([finding.code for finding in findings], ["resumable-exception-owner"])

    def test_protected_callback_test_expectations_may_inspect_assembly(self):
        """Allow target assembly expectations after production geometry has delegated."""
        location = "src/codegen_support/runtime/eval_bridge/output.rs"
        source = '#[cfg(test)]\nmod tests { const EXPECTED: &str = "ldr x0, [sp, #224]"; }'
        self.assertEqual(audit_protected_callback_geometry(location, source), [])

    def test_direct_heap_control_access_is_rejected(self):
        """Keep allocator validation switches behind Memoir's typed controls."""
        for symbol in ("_heap_debug_enabled", "_web_heap_guard_enabled"):
            with self.subTest(symbol=symbol):
                source = f'abi::emit_store_reg_to_symbol(emitter, "r10", "{symbol}", 0);'
                findings = audit_centralized_memory_access("consumer.rs", source)
                self.assertEqual([finding.code for finding in findings],
                                 ["physical-memory-access"])

    def test_runtime_symbol_mentions_without_physical_access_are_allowed(self):
        """Allow assertions and documentation to name the emitted storage contract."""
        source = 'assert!(assembly.contains("_ob_level")); // _ser_stream remains internal'
        self.assertEqual(audit_centralized_memory_access("consumer.rs", source), [])

    def test_rebased_stream_storage_stays_behind_memoir(self):
        """Reject direct access to synthetic stream metadata introduced by a later main."""
        for symbol in (
            "_user_wrappers",
            "_runtime_wrapper_class_buf",
            "_zip_stream_kind",
            "_zip_stream_uri_len",
            "_zip_stream_uri",
            "_zip_stream_mode_len",
            "_zip_stream_mode",
            "_eof_flags",
            "_tls_sessions",
            "_stream_connect_host",
            "_php_wrapper_fds",
            "_fd_slot_sink",
            "_class_identity_name_entries",
            "_class_native_xml",
            "_user_wrapper_vtable_ptrs",
            "_user_wrapper_context_ptrs",
            "_user_filter_vtable_ptrs",
            "_stream_opened",
        ):
            with self.subTest(symbol=symbol):
                source = f'abi::emit_symbol_address(emitter, "x9", "{symbol}");'
                findings = audit_centralized_memory_access("consumer.rs", source)
                self.assertEqual([finding.code for finding in findings],
                                 ["physical-memory-access"])

    def test_class_name_table_base_requires_typed_row_projection(self):
        """Reject consumers that recover the table base but keep its row geometry locally."""
        source = (
            'class_metadata::emit_class_name_table_address(emitter, "r10");\n'
            'emitter.instruction("shl r9, 4");'
        )
        findings = audit_class_name_table_access("consumer.rs", source)
        self.assertEqual([finding.code for finding in findings], ["class-name-layout"])

    def test_class_name_table_base_accepts_typed_row_projection(self):
        """Allow a dense class-name table base immediately projected by Memoir."""
        source = (
            'class_metadata::emit_class_name_table_address(emitter, "r10");\n'
            'class_metadata::emit_class_name_row_address(emitter, "r10", "r10", "r9", "r11");'
        )
        self.assertEqual(audit_class_name_table_access("consumer.rs", source), [])

    def test_runtime_owners_cannot_return_to_consumers(self):
        """Detect physical policy even when the consumer still calls Memoir."""
        for location, raw in (
            ("src/codegen/lower_inst/method_intrinsics.rs", 'abi::emit_call_label(ctx.emitter, "__rt_incref")'),
            ("src/codegen/lower_inst/receiver_place.rs", "ref_cell_state_offset("),
            ("src/codegen_support/runtime/io/stream_select.rs", "FdTable::ReadAhead"),
            ("src/codegen_support/runtime/system/tick_functions.rs", "CallableDescriptorShape::InstanceMethod as i64"),
            ("src/codegen_support/runtime/io/read_ahead.rs", "const RA_DATA:"),
            ("src/codegen_support/runtime/system/getopt.rs", "CALL_FRAME_CHAIN"),
            ("src/codegen_support/runtime/system/tick_functions.rs", "const NODE_"),
            ("src/codegen_support/runtime/system/shutdown_functions.rs", "const NODE_"),
            ("src/codegen_support/runtime/system/assertions.rs", "fn release_callback("),
            ("src/codegen_support/runtime/system/time_limit.rs", "emit_store_reg_to_symbol(a.e, pointer, TIME_LIMIT_WORDS[0]"),
            ("src/codegen_support/runtime/system/last_error.rs", "emit_allocate_bytes_with_spare("),
            ("crates/elephc-magician/src/interpreter/builtins/registry/callable/forward_static_call.rs", "for operand in operands"),
        ):
            with self.subTest(location=location):
                contract = MIGRATED_SOURCE_CONTRACTS[location]
                typed = "\n".join(contract["required"])
                self.assertEqual(audit_migrated_source_contract(location, typed, contract), [])
                findings = audit_migrated_source_contract(location, typed + "\n" + raw, contract)
                self.assertEqual([finding.code for finding in findings], ["consumer-policy"])

    def test_fopen_cannot_reload_retired_receiver_slot(self):
        """Reject the pre-Memoir receiver offsets in either native architecture."""
        location = "src/codegen_support/runtime/io/fopen.rs"
        contract = MIGRATED_SOURCE_CONTRACTS[location]
        typed = "\n".join(contract["required"])
        self.assertEqual(audit_migrated_source_contract(location, typed, contract), [])
        for raw in ('instruction("ldr x0, [sp, #32]")',
                    'instruction("mov rax, QWORD PTR [rsp + 32]")'):
            with self.subTest(raw=raw):
                findings = audit_migrated_source_contract(location, typed + "\n" + raw, contract)
                self.assertEqual([finding.code for finding in findings], ["consumer-policy"])

    def test_repository_contracts_cover_all_eight_migration_groups(self):
        """Guard the owner, descriptor, Throwable, argument, header, symbol, global and tail groups."""
        locations = set(MIGRATED_SOURCE_CONTRACTS)
        witnesses = {
            "crates/elephc-magician/src/scope.rs",
            "src/codegen_support/runtime/callables/closure_copy.rs",
            "src/codegen_support/runtime/exceptions/initialize.rs",
            "src/codegen_support/wrappers/fiber.rs",
            "src/codegen/lower_inst/builtins/isset.rs",
            "src/codegen_support/abi/symbols.rs",
            "src/codegen_support/runtime/strings/bin2hex_len.rs",
            "src/codegen_support/runtime/objects/dump_dynamic_props.rs",
        }
        self.assertTrue(witnesses <= locations)

    def test_repository_contracts_cover_generated_layout_migrations(self):
        """Guard generated metadata, buffer records and foreign ABI projections."""
        locations = set(MIGRATED_SOURCE_CONTRACTS)
        witnesses = {
            "src/codegen_support/runtime/data/user.rs",
            "src/codegen_support/runtime/data/instanceof.rs",
            "src/codegen_support/runtime/callables/function_exists.rs",
            "src/codegen_support/runtime/system/json_encode_object.rs",
            "src/codegen_support/runtime/eval_bridge/aarch64_reflection_members.rs",
            "src/codegen_support/runtime/eval_bridge/x86_64_reflection_names.rs",
            "src/codegen_support/runtime/eval_bridge/reflection_class_flags.rs",
            "src/codegen_support/runtime/objects/new_by_name.rs",
            "src/codegen_support/runtime/exceptions/dynamic_instanceof.rs",
            "src/codegen_support/runtime/strings/str_persist.rs",
            "src/codegen_support/runtime/io/ob_process.rs",
            "src/codegen_support/runtime/io/stream_wrapper_class.rs",
            "src/codegen_support/runtime/io/zip_stream_meta.rs",
            "src/codegen_support/runtime/io/stream_get_meta_data.rs",
            "src/codegen_support/runtime/data/fixed.rs",
            "src/codegen_support/runtime/io/user_filter/attach.rs",
            "src/codegen_support/runtime/callables/is_callable.rs",
            "src/codegen/lower_inst/builtins/output_buffering.rs",
            "src/codegen_support/runtime/arrays/usort_str.rs",
            "src/codegen_support/mbstring_query.rs",
        }
        self.assertTrue(witnesses <= locations)

    def test_repository_contracts_cover_final_exception_and_owner_boundaries(self):
        """Guard exception state, protected callbacks, library diagnostics and runtime outputs."""
        locations = set(MIGRATED_SOURCE_CONTRACTS)
        witnesses = {
            "crates/elephc-memoir/src/exception_state.rs",
            "src/codegen_support/runtime/exceptions/protected.rs",
            "src/codegen_support/runtime/eval_bridge/output.rs",
            "src/codegen_support/cdylib.rs",
            "src/codegen_support/cdylib/lifecycle.rs",
            "crates/elephc-magician/src/ffi/scope.rs",
            "crates/elephc-magician/src/ffi/dynamic_destructors.rs",
            "crates/elephc-magician/src/ffi/ob_handlers.rs",
            "crates/elephc-magician/src/ffi/scope_owners.rs",
            "src/codegen_support/runtime/arrays/hash_sort.rs",
        }
        self.assertTrue(witnesses <= locations)

    def test_owner_publication_and_shutdown_consumers_are_guarded(self):
        """Require both native shutdown routes and Magician's scope cleanup to delegate."""
        for path, helper in {
            "src/codegen/frame.rs": "abi::emit_drain_static_owner(",
            "src/codegen/web.rs": "abi::emit_drain_static_owner(",
            "src/codegen/web/application/shutdown.rs": "abi::emit_drain_static_owner(",
            "src/codegen/lower_inst/objects/property_stores.rs": "symbol_owners::emit_publish_address_owner(",
            "crates/elephc-magician/src/interpreter/scope_cells.rs": "finish_eval_owner_batch(",
            "crates/elephc-magician/src/context/runtime_state.rs": "with_runtime_owners(&records",
            "crates/elephc-magician/src/interpreter/builtins/registry/callable/native_descriptor.rs":
                "with_mutable_runtime_owners(&mut inventory, |(staged, pending)|",
        }.items():
            with self.subTest(path=path):
                self.assertIn(helper, MIGRATED_SOURCE_CONTRACTS[path]["required"])

    def test_cdata_debug_info_keeps_try_record_in_memoir(self):
        """Reject direct try offsets even when the shared helpers are still called."""
        path = "src/codegen_support/runtime/objects/debug_info.rs"
        contract = MIGRATED_SOURCE_CONTRACTS[path]
        source = """
            activation_records::emit_save_frame_try_prefix(emitter, result, HANDLER);
            TryRecord::Frame(FrameOffset::new(HANDLER)).emit_publish_and_address_buffer(emitter);
            activation_records::emit_restore_frame_try_prefix(emitter, result, HANDLER);
        """
        self.assertEqual(audit_migrated_source_contract(path, source, contract), [])
        raw = source + "abi::load_at_offset(emitter, result, HANDLER - TRY_HANDLER_DIAG_DEPTH_OFFSET);"
        self.assertEqual([finding.code for finding in audit_migrated_source_contract(path, raw, contract)],
                         ["consumer-policy"])

    def test_sprintf_allows_assembly_assertions_but_rejects_local_overlap_emission(self):
        """Only Memoir emits the relocation label, and compiler tests can inspect it."""
        for path in (
            "src/codegen_support/runtime/strings/sprintf.rs",
            "src/codegen_support/runtime/strings/sprintf_x86_64.rs",
        ):
            contract = MIGRATED_SOURCE_CONTRACTS[path]
            delegated = "\n".join(contract["required"])
            name = '__rt_sprintf_overlap_backward'
            assertion = f'#[cfg(test)] mod tests {{ fn inspect() {{ assert!(asm.contains("{name}:")); }} }}'
            self.assertEqual(audit_migrated_source_contract(path, delegated + "\n" + assertion, contract), [])
            raw = f'\nfn emit() {{ emitter.label("{name}"); }}'
            self.assertEqual(
                [finding.code for finding in audit_migrated_source_contract(path, delegated + raw, contract)],
                ["consumer-policy"],
            )

    def test_web_stream_state_reset_is_guarded(self):
        """Keep bounded stream-table geometry and clearing inside Memoir."""
        contract = MIGRATED_SOURCE_CONTRACTS["src/codegen/web.rs"]
        self.assertIn("stream_tables::emit_request_state_clear(", contract["required"])
        self.assertIn("fd_tables::emit_clear_all_fd_tables(", contract["required"])
        self.assertIn("emit_zero_symbol_bytes(", contract["production_forbidden"])

    def test_unserialize_registry_storage_is_guarded(self):
        """Keep the unserialize count, capacity and stable-box table inside Memoir."""
        memoir = MIGRATED_SOURCE_CONTRACTS[
            "crates/elephc-memoir/src/values/reference_registry.rs"
        ]["required"]
        for helper in [
            "const UNSERIALIZE_CAPACITY: usize",
            "pub const fn snapshot_storage(",
            "pub fn emit_clear_count(",
            "pub fn emit_reserve_slot(",
            "pub fn emit_branch_if_slot_out_of_range(",
            "pub fn emit_clear_slot(",
            "pub fn emit_store_slot(",
            "pub fn emit_load_count(",
            "pub fn emit_load_slot(",
        ]:
            self.assertIn(helper, memoir)
        self.assertIn(
            "pub const COUNT",
            MIGRATED_SOURCE_CONTRACTS[
                "crates/elephc-memoir/src/values/reference_registry.rs"
            ]["forbidden"],
        )
        self.assertIn(
            "pub const UNSERIALIZE_CAPACITY",
            MIGRATED_SOURCE_CONTRACTS[
                "crates/elephc-memoir/src/values/reference_registry.rs"
            ]["forbidden"],
        )
        snapshot = MIGRATED_SOURCE_CONTRACTS[
            "crates/elephc-memoir/src/values/reference_snapshot.rs"
        ]
        self.assertIn("pub(crate) capacity: usize", snapshot["required"])
        self.assertIn("pub capacity:", snapshot["forbidden"])

        for path in [
            "src/codegen_support/runtime/system/unserialize/context.rs",
            "src/codegen_support/runtime/system/unserialize/decoder_aarch64.rs",
            "src/codegen_support/runtime/system/unserialize/decoder_x86_64.rs",
        ]:
            with self.subTest(path=path):
                forbidden = MIGRATED_SOURCE_CONTRACTS[path]["production_forbidden"]
                self.assertIn('"_unser_count"', forbidden)
                self.assertIn('"_unser_values"', forbidden)

    def test_unserialize_scope_state_is_guarded(self):
        """Keep parser depth, policy and nesting words behind Memoir's typed facade."""
        memoir = MIGRATED_SOURCE_CONTRACTS[
            "crates/elephc-memoir/src/scoped_owners.rs"
        ]["required"]
        for helper in [
            "pub enum UnserializeStateField",
            "pub fn emit_load_unserialize_state(",
            "pub fn emit_store_unserialize_state(",
            "pub fn emit_clear_unserialize_state(",
            "pub fn emit_defer_unserialize_data(",
            "pub fn emit_detach_unserialize_data(",
            "pub fn emit_promote_unserialize_data(",
        ]:
            self.assertIn(helper, memoir)

        for path in [
            "src/codegen_support/runtime/system/unserialize/context.rs",
            "src/codegen_support/runtime/system/unserialize/decoder_aarch64.rs",
            "src/codegen_support/runtime/system/unserialize/decoder_x86_64.rs",
            "src/codegen_support/runtime/system/unserialize/allowed_classes_aarch64.rs",
            "src/codegen_support/runtime/system/unserialize/allowed_classes_x86_64.rs",
            "src/codegen_support/runtime/fibers/api/arm64.rs",
            "src/codegen_support/runtime/fibers/api/x86_64.rs",
        ]:
            with self.subTest(path=path):
                required = MIGRATED_SOURCE_CONTRACTS[path]["required"]
                self.assertTrue(any("unserialize_state" in helper for helper in required))

    def test_wire_reference_state_is_guarded(self):
        """Keep serializer counters, legacy modes and registry geometry inside Memoir."""
        wire = MIGRATED_SOURCE_CONTRACTS[
            "crates/elephc-memoir/src/values/wire_reference_state.rs"
        ]["required"]
        for helper in [
            "pub enum WireReferenceStateField",
            "pub fn append_storage(",
            "pub fn emit_load(",
            "pub fn emit_store(",
            "pub fn emit_clear(",
            "pub fn emit_clear_operation_state(",
            "pub fn emit_increment_serialize_counter(",
            "pub fn emit_decrement_serialize_counter(",
        ]:
            self.assertIn(helper, wire)

        serializer = MIGRATED_SOURCE_CONTRACTS[
            "src/codegen_support/runtime/system/serialize.rs"
        ]
        self.assertIn(
            "wire_reference_state::emit_increment_serialize_counter(",
            serializer["required"],
        )
        self.assertIn('"_ser_value_counter"', serializer["forbidden"])

        context = MIGRATED_SOURCE_CONTRACTS[
            "src/codegen_support/runtime/system/serialize/context.rs"
        ]
        self.assertIn("serialize_registry::stack_snapshot(", context["required"])
        self.assertIn('"_ser_obj_count"', context["production_forbidden"])

        fixed = MIGRATED_SOURCE_CONTRACTS["src/codegen_support/runtime/data/fixed.rs"]
        self.assertIn("wire_reference_state::append_storage(", fixed["required"])
        self.assertIn("serialize_registry::append_data(", fixed["required"])

    def test_eval_inventory_context_slot_is_guarded(self):
        """Keep the catalog transaction's borrowed context slot inside Memoir."""
        memoir = MIGRATED_SOURCE_CONTRACTS[
            "crates/elephc-memoir/src/eval_context_slot.rs"
        ]["required"]
        for helper in [
            "const INVENTORY_CONTEXT: StaticStorage",
            "pub fn append_storage(",
            "pub fn emit_store(",
            "pub fn emit_load(",
        ]:
            self.assertIn(helper, memoir)

        store = MIGRATED_SOURCE_CONTRACTS[
            "src/codegen/lower_inst/builtins/eval/context_registration.rs"
        ]
        self.assertIn("eval_context_slot::emit_store(", store["required"])
        load = MIGRATED_SOURCE_CONTRACTS[
            "src/codegen/lower_inst/builtins/eval/scope_context.rs"
        ]
        self.assertIn("eval_context_slot::emit_load(", load["required"])

        fixed = MIGRATED_SOURCE_CONTRACTS["src/codegen_support/runtime/data/fixed.rs"]
        self.assertIn("eval_context_slot::append_storage(", fixed["required"])
        self.assertIn(
            'comm_directive("_elephc_eval_inventory_context',
            fixed["forbidden"],
        )

    def test_resource_inventory_head_is_guarded(self):
        """Keep weak resource inventory root loads inside Memoir."""
        memoir = MIGRATED_SOURCE_CONTRACTS[
            "crates/elephc-memoir/src/values/resource_weak.rs"
        ]["required"]
        self.assertIn("pub fn emit_load_inventory_head(", memoir)
        consumer = MIGRATED_SOURCE_CONTRACTS["src/codegen_support/runtime/resource_inventory.rs"]
        self.assertIn("resource_weak::emit_load_inventory_head(", consumer["required"])
        self.assertIn("_resource_inventory_head", consumer["production_forbidden"])

    def test_web_validation_pin_and_unserialize_resets_are_guarded(self):
        """Keep request-boundary resets on typed Memoir storage helpers."""
        web = MIGRATED_SOURCE_CONTRACTS["src/codegen/web.rs"]
        self.assertIn("validation_pins::emit_clear_top(", web["required"])
        self.assertIn("hash_write_guard::emit_clear_top(", web["required"])
        self.assertIn("wire_reference_state::emit_clear_operation_state(", web["required"])
        self.assertIn('"_rt_reference_validation_pins_top"', web["production_forbidden"])
        self.assertIn('"_hash_write_guard_top"', web["production_forbidden"])
        self.assertIn('"_unser_count"', web["production_forbidden"])
        application = MIGRATED_SOURCE_CONTRACTS["src/codegen/web/application.rs"]
        self.assertIn(
            "wire_reference_state::emit_clear_operation_state(",
            application["required"],
        )
        self.assertIn('"_unser_count"', application["production_forbidden"])

    def test_hash_write_guard_storage_is_guarded(self):
        """Keep the active write-guard chain head and reset inside Memoir."""
        memoir = MIGRATED_SOURCE_CONTRACTS[
            "crates/elephc-memoir/src/values/hash_write_guard.rs"
        ]["required"]
        self.assertIn("const TOP: StaticStorage", memoir)
        self.assertIn("pub(crate) fn append_storage(", memoir)
        self.assertIn("pub fn emit_clear_top(", memoir)
        data = MIGRATED_SOURCE_CONTRACTS["crates/elephc-memoir/src/data.rs"]
        self.assertIn("hash_write_guard::append_storage(", data["required"])
        self.assertIn(
            'target.common("_hash_write_guard_top"',
            data["forbidden"],
        )

    def test_fd_retirement_protocols_are_guarded(self):
        """Keep per-descriptor owner retirement and reuse-state clearing inside Memoir."""
        for path, helper in {
            "src/codegen/lower_inst/builtins/io/stream_file_ops.rs": "fd_tables::emit_retire_fd_metadata(",
            "src/codegen/lower_inst/builtins/io/stream_filters.rs": "fd_tables::emit_clear_fd_filter_state(",
            "src/codegen_support/runtime/io/pclose.rs": "fd_tables::emit_clear_pclosed_fd_state(",
            "src/codegen_support/runtime/io/user_filter_lifecycle.rs": "fd_tables::emit_clear_closed_fd_state(",
        }.items():
            with self.subTest(path=path):
                self.assertIn(helper, MIGRATED_SOURCE_CONTRACTS[path]["required"])

        memoir = MIGRATED_SOURCE_CONTRACTS["crates/elephc-memoir/src/buffers/fd_tables.rs"]["required"]
        self.assertIn("pub fn emit_retire_fd_metadata(", memoir)
        self.assertIn("pub fn emit_clear_closed_fd_state(", memoir)
        self.assertIn("pub fn emit_take_fd_word(", memoir)
        self.assertIn("pub fn emit_detach_user_filter_instances(", memoir)

    def test_direct_fd_storage_address_access_is_rejected(self):
        """Keep scalar and owner fd storage behind typed Memoir operations."""
        source = (
            "fd_tables::emit_fd_slot_address(\n"
            "    emitter, FdTable::EofFlags, fd, address, scratch,\n"
            ");\n"
            "emitter.instruction(\"ldrb w0, [x9]\");"
        )
        findings = audit_semantic_memory_transactions("src/runtime.rs", source)
        self.assertEqual([finding.code for finding in findings], ["fd-storage-access"])

        delegated_owner = (
            "fd_tables::emit_load_fd_word("
            "emitter, FdTable::TlsSessions, fd, handle, address, scratch);"
        )
        delegated_byte = (
            "fd_tables::emit_load_fd_byte("
            "emitter, FdTable::EofFlags, fd, flag, address, scratch);"
        )
        raw_pair = (
            "fd_tables::emit_user_filter_instance_pair_address("
            "emitter, fd, address, scratch);"
        )
        self.assertEqual(audit_semantic_memory_transactions("src/runtime.rs", delegated_owner), [])
        self.assertEqual(audit_semantic_memory_transactions("src/runtime.rs", delegated_byte), [])
        self.assertEqual(
            [finding.code for finding in audit_semantic_memory_transactions("src/runtime.rs", raw_pair)],
            ["fd-storage-access"],
        )

    def test_mixed_null_boxes_require_memoir_arguments(self):
        """Detect direct null boxing for both ABIs, including a shared continuation."""
        arm = '''
            elephc_memoir::emit_load_value_tag(emitter, "x0", ValueTag::NULL);
            emitter.instruction("mov x1, #0"); // clear the low word
            emitter.instruction("mov x2, xzr");
            emitter.label("shared_box");
            emitter.instruction("bl __rt_mixed_from_value");
        '''
        x86 = '''
            emitter.instruction("xor edi, edi");
            emitter.instruction("xor esi, esi");
            elephc_memoir::emit_load_value_tag(emitter, "eax", ValueTag::NULL);
            emitter.instruction("jmp __rt_mixed_from_value");
        '''
        sentinel = arm.replace(
            'emitter.instruction("mov x1, #0")',
            'scalar_storage::emit_load_null_sentinel(emitter, "x1")',
        )
        for source in (arm, x86, sentinel):
            with self.subTest(source=source):
                findings = audit_semantic_memory_transactions("src/runtime.rs", source)
                self.assertEqual([finding.code for finding in findings], ["mixed-null-box"])
        delegated = '''
            mixed_boxing::emit_null_arguments(emitter);
            emitter.label("shared_box");
            emitter.instruction("bl __rt_mixed_from_value");
        '''
        self.assertEqual(audit_semantic_memory_transactions("src/runtime.rs", delegated), [])

    def test_stacked_mixed_box_retirement_requires_memoir(self):
        """Retiring an input while spilling a result is one Memoir transaction."""
        source = """
            abi::emit_push_reg(ctx.emitter, result);
            abi::emit_load_temporary_stack_slot(ctx.emitter, result, 16);
            abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
            abi::emit_pop_reg(ctx.emitter, result);
            abi::emit_release_temporary_stack(ctx.emitter, 16);
        """
        retained = source.replace(
            "abi::emit_load_temporary_stack_slot",
            'abi::emit_call_label(ctx.emitter, "__rt_incref");\n'
            "            abi::emit_load_temporary_stack_slot",
        )
        typed = source.replace(
            'abi::emit_call_label(ctx.emitter, "__rt_decref_mixed")',
            "abi::emit_decref_if_refcounted(ctx.emitter, &PhpType::Mixed)",
        )
        two_slots = source.replace("stack(ctx.emitter, 16)", "stack(ctx.emitter, 32)")
        for direct in (source, retained, typed, two_slots):
            findings = audit_semantic_memory_transactions("src/runtime.rs", direct)
            self.assertEqual([finding.code for finding in findings], ["stacked-box-retirement"])
        self.assertEqual(audit_semantic_memory_transactions(
            "src/runtime.rs",
            "mixed_transfer::emit_retire_stacked_owned_box_preserving_result(emitter, ResultShape::Word);",
        ), [])

    def test_terminal_and_batch_migrations_are_guarded(self):
        """Keep terminal fixed points, graph cleanup and fallible owner batches centralized."""
        for path, helper in {
            "src/codegen/frame.rs": "terminal_cleanup::emit_fixed_point_pass(",
            "src/codegen/web/application/shutdown.rs": "scope.allow_collection(",
            "src/codegen_support/runtime/emitters/managed.rs": "arrays::emit_published_graph_destructors(",
            "src/codegen/lower_inst/builtins/system.rs": 'instruction("bl __rt_exception_cleanup_frames")',
            "src/codegen_support/runtime/system/pcntl.rs": "pcntl_handlers::emit_take_record(",
            "src/codegen/lower_inst/local_stores.rs": "cleanup_fast_paths::scalar_mixed::emit_local_retirement_gate(",
            "crates/elephc-magician/src/interpreter/builtins/core/runtime_introspection.rs": "StagedRuntimeOwners",
            "crates/elephc-magician/src/interpreter/dynamic_functions/argument_owners.rs": "RuntimeOwnerBatch",
            "crates/elephc-magician/src/interpreter/scope_cells.rs": "RuntimeOwnerBatch",
            "crates/elephc-magician/src/interpreter/statements/property_write_receivers.rs": "StagedRuntimeOwners",
            "crates/elephc-magician/src/interpreter/statements/property_dimension_writes.rs": "take_at(",
            "crates/elephc-magician/src/interpreter/statements/dimension_writes.rs": "with_runtime_owners(",
            "crates/elephc-magician/src/interpreter/statements/property_dimension_unset.rs": "release_receivers(",
            "crates/elephc-magician/src/ffi/mbstring_array_references.rs": "StagedRuntimeOwners",
            "crates/elephc-magician/src/interpreter/expressions/owned.rs": ".release_with_policy(",
            "crates/elephc-magician/src/interpreter/array_references.rs": "owners.stage(",
            "crates/elephc-magician/src/interpreter/statements/instance_property_access.rs": "Option<&StagedRuntimeOwners>",
            "crates/elephc-magician/src/interpreter/statements/static_property_access.rs": "Option<&StagedRuntimeOwners>",
            "crates/elephc-magician/src/interpreter/output_handlers.rs": "RuntimeOwnerBatch",
            "crates/elephc-magician/src/interpreter/runtime_ops/simplexml_properties.rs": "StagedRuntimeOwners",
            "crates/elephc-magician/src/interpreter/statements/local_offset_writes.rs": "StagedRuntimeOwners",
            "crates/elephc-magician/src/interpreter/statements/class_resolution.rs": "release_receivers(",
            "crates/elephc-magician/src/interpreter/builtins/registry/owned_arguments.rs": "finish_eval_owner_batch(",
            "crates/elephc-magician/src/interpreter/builtins/registry/binding.rs": "Option<&StagedRuntimeOwners>",
            "crates/elephc-magician/src/interpreter/dynamic_functions.rs": "owners.take_first(",
            "crates/elephc-magician/src/interpreter/dynamic_functions/builtin_arguments.rs": "StagedRuntimeOwners",
            "crates/elephc-magician/src/interpreter/call_argument_owners.rs": "own_unpacked_call_argument_owners(&mut arguments, owners.take_all())",
            "crates/elephc-magician/src/interpreter/scope_cells.rs": "RuntimeOwnerSlot::for_ownership(",
            "crates/elephc-magician/src/interpreter/expressions/evaluation.rs": "eval_owned_dynamic_class_name(",
        }.items():
            with self.subTest(path=path):
                self.assertIn(helper, MIGRATED_SOURCE_CONTRACTS[path]["required"])

        self.assertIn(
            '.extern_symbol("__elephc_eval_context_drain_owners_v1")',
            MIGRATED_SOURCE_CONTRACTS["src/codegen/frame.rs"]["required"],
        )

    def test_mutable_eval_owner_frames_and_callback_transfers_are_guarded(self):
        """Keep growing inventories, VM roots and source-sensitive calls on Memoir protocols."""
        for path, helper in {
            "crates/elephc-memoir/src/runtime_owner_frame.rs": "with_mutable_owner_frame",
            "crates/elephc-memoir/src/runtime_owners.rs": "pub fn pop(&mut self)",
            "crates/elephc-magician/src/runtime_hooks/owner_frames.rs": "with_mutable_runtime_owners",
            "crates/elephc-magician/src/interpreter/bytecode/vm.rs": "impl RuntimeOwners for Vm",
            "crates/elephc-magician/src/interpreter/control.rs": "impl RuntimeOwners for EvaluatedCallArg",
            "crates/elephc-magician/src/context/reference_metadata.rs": "impl RuntimeOwners for EvalReferenceTarget",
            "crates/elephc-magician/src/interpreter/pcntl_escape.rs": "pending.pop_into(current)",
            "crates/elephc-magician/src/interpreter/builtins/registry/callable/execution.rs": "arguments.finish(",
            "crates/elephc-magician/src/interpreter/return_values.rs": "with_eval_cell_replacement(value,",
            "crates/elephc-magician/src/interpreter/builtins/core/call_user_func.rs": "callback.borrowed()",
            "crates/elephc-magician/src/interpreter/builtins/raw_memory/buffer_free.rs": "RuntimeOwnerSlot",
            "crates/elephc-magician/src/interpreter/statements/loop_statements.rs": "retire_replaced_scope_cells(",
            "crates/elephc-magician/src/interpreter/builtins/symbols/isset.rs": "with_runtime_owners(&result",
            "crates/elephc-magician/src/interpreter/builtins/symbols/empty.rs": "with_runtime_owners(&value",
            "crates/elephc-magician/src/interpreter/statements/constant_evaluation.rs": "consume_eval_truthiness(equal, values)",
            "crates/elephc-magician/src/interpreter/statements/native_static_dispatch.rs": "with_runtime_owners(&(&case, &equal)",
            "crates/elephc-magician/src/interpreter/builtins/array/sort.rs": "with_runtime_owners(&result",
            "crates/elephc-magician/src/interpreter/builtins/math/round.rs": "owners.stage(eval_expr(",
            "crates/elephc-magician/src/interpreter/builtins/array/count.rs": "stage_collection_entry",
            "crates/elephc-magician/src/interpreter/builtins/class_metadata.rs": "with_collection_cells",
            "crates/elephc-magician/src/interpreter/builtins/core/object_inventory.rs": "owners.stage(values.reflection_property_names(",
            "crates/elephc-magician/src/interpreter/builtins/symbols/is_a.rs": "owners.stage(values.array_get(",
            "crates/elephc-magician/src/interpreter/builtins/symbols/get_object_vars.rs": "result.with_values(",
            "crates/elephc-magician/src/interpreter/reflection/member_construction.rs": "owners.stage(values.object_property_iter_key(",
            "crates/elephc-magician/src/interpreter/statements/array_append.rs": "with_collection_result",
            "crates/elephc-magician/src/interpreter/statements/callable_objects.rs": "EvalArrayBuilder",
            "crates/elephc-magician/src/interpreter/runtime_ops/object_operators.rs": "owners.finish(",
            "crates/elephc-magician/src/interpreter/generics/types.rs": "owners.stage(values.array_iter_value(",
            "crates/elephc-magician/src/interpreter/builtins/json/json_decode.rs": "with_collection_result",
            "crates/elephc-magician/src/ffi/execute.rs": "with_runtime_scope_owners",
            "crates/elephc-magician/src/interpreter/include_exec.rs": "with_consumed_eval_cell(source,",
            "crates/elephc-magician/src/interpreter/expressions/control_operators.rs": "with_runtime_owners(&thrown",
            "crates/elephc-magician/src/interpreter/statements/property_dimension_guards.rs": "with_runtime_owners(&current",
            "crates/elephc-magician/src/interpreter/builtins/array/iterator_apply.rs": "with_eval_operands",
            "crates/elephc-magician/src/interpreter/builtins/core/print_r.rs": "values.echo_bytes(",
            "crates/elephc-magician/src/interpreter/builtins/core/var_dump.rs": "values.echo_bytes(",
            "crates/elephc-magician/src/interpreter/runtime_ops.rs": "with_consumed_runtime_cell(",
            "crates/elephc-magician/src/interpreter/statements/property_update_expressions.rs": "finish_runtime_result(",
            "crates/elephc-magician/src/interpreter/builtins/symbols/function_exists.rs": "with_runtime_owners(&(&value, &result)",
            "crates/elephc-magician/src/interpreter/statements/const_declarations.rs": "with_runtime_owners(&value",
            "crates/elephc-magician/src/interpreter/statements/dispatch.rs": "with_runtime_owners(&(&current, &value)",
            "crates/elephc-magician/src/interpreter/statements/core_attributes.rs": "with_runtime_owners(&result",
            "crates/elephc-magician/src/interpreter/reflection/owner_materialization.rs": "with_runtime_owners(&closure",
            "crates/elephc-magician/src/interpreter/statements/reference_writeback.rs": "replace_pointer_at(slot, retained.as_ptr())",
        }.items():
            with self.subTest(path=path):
                self.assertIn(helper, MIGRATED_SOURCE_CONTRACTS[path]["required"])

    def test_scoped_borrows_and_native_ownership_protocols_are_guarded(self):
        """Reject consumer-side copies of scoped borrows, owned copies and hash retirement."""
        for path, helper, local_policy in (
            (
                "crates/elephc-magician/src/interpreter/bytecode/cache.rs",
                "ScopedBorrowedBytes::new(",
                "BorrowedBytesKey",
            ),
            (
                "src/codegen_support/runtime/io/stream_socket_get_name.rs",
                "emit_inline_owned_copy(",
                'emitter.label("__rt_ssgn_unix_copy")',
            ),
            (
                "src/codegen_support/runtime/strings/mbstring/query_remove.rs",
                "hash_unset::emit_pinned_entry_removal(",
                'emit_call_label("__rt_hash_unpin")',
            ),
            (
                "src/codegen_support/runtime/strings/mbstring/capture_hash.rs",
                "hash_write_guard::emit_pinned_entry_store(",
                'emit_call_label("__rt_hash_grow_owned")',
            ),
            (
                "src/codegen_support/runtime/strings/mbstring/query_enter.rs",
                "hash_write_guard::emit_open_nested_cursor(",
                'emit_call_label("__rt_hash_pin")',
            ),
            (
                "src/codegen_support/runtime/strings/mbstring/array.rs",
                "packed_mixed_prefix::emit_from_length_prefixed_bytes(",
                'emit_call_label("__rt_decref_any")',
            ),
        ):
            with self.subTest(path=path):
                contract = MIGRATED_SOURCE_CONTRACTS[path]
                self.assertIn(helper, contract["required"])
                source = "\n".join((*contract["required"], local_policy))
                findings = audit_migrated_source_contract(path, source, contract)
                self.assertEqual([finding.code for finding in findings], ["consumer-policy"])

    def test_migrated_consumer_contracts_do_not_shadow_each_other(self):
        """Check declared and generated keys before Python collapses duplicate paths."""
        script = Path(__file__).resolve().parents[1] / "audit_memoir_boundary.py"
        registry = next(
            statement.value
            for statement in ast.parse(script.read_text()).body
            if isinstance(statement, ast.Assign)
            and any(isinstance(target, ast.Name) and target.id == "MIGRATED_SOURCE_CONTRACTS"
                    for target in statement.targets)
        )
        declared_count = sum(
            1 if key is not None
            else prod(len(ast.literal_eval(generator.iter)) for generator in group.generators)
            for key, group in zip(registry.keys, registry.values, strict=True)
        )
        self.assertEqual(len(MIGRATED_SOURCE_CONTRACTS), declared_count)

        for node in ast.walk(registry):
            if isinstance(node, ast.Dict):
                keys = [key.value for key in node.keys if isinstance(key, ast.Constant)]
                self.assertEqual(len(keys), len(set(keys)), f"duplicate contract field at line {node.lineno}")

    def test_contract_fields_and_production_requirements(self):
        """Reject ignored keys and ensure test-only code cannot satisfy any production contract."""
        positive = {"required", "required_literals", "required_regex", "required_before_each", "function_sequences", "exact_bodies"}
        known = positive | {"forbidden", "production_forbidden", "forbidden_regex"}
        root = Path(__file__).resolve().parents[2]
        for location, contract in MIGRATED_SOURCE_CONTRACTS.items():
            with self.subTest(location=location):
                self.assertTrue(contract)
                self.assertFalse(contract.keys() - known)
                for key, entries in contract.items():
                    self.assertIsInstance(entries, tuple, key)
                    for entry in entries:
                        if key in {"required_before_each", "function_sequences", "exact_bodies"}:
                            self.assertIsInstance(entry, tuple)
                            self.assertGreaterEqual(len(entry), 2)
                            self.assertTrue(all(isinstance(step, str) and step for step in entry))
                        else:
                            self.assertIsInstance(entry, str)
                            self.assertTrue(entry)
                if positive.intersection(contract):
                    source = (root / location).read_text()
                    mutation = "#[cfg(test)] mod regression {\n" + source + "\n}\n"
                    findings = audit_migrated_source_contract(location, mutation, contract)
                    self.assertTrue(any(f.code == "memoir-delegation" for f in findings))

    def test_hash_lifetime_calls_are_private_even_in_new_consumers(self):
        """Catch private hash operations without adding future files to the gate."""
        for source in (
            'emitter.instruction("bl __rt_hash_pin");',
            'emitter.emit_call_label("__rt_hash_write_guard_claim");',
            'emitter.raw("call __rt_hash_unpin");',
            'abi::emit_symbol_address(emitter, "rdi", "__rt_hash_unpin");',
        ):
            with self.subTest(source=source):
                findings = audit_centralized_memory_access("src/new_consumer.rs", source, {"_elsewhere"})
                self.assertEqual([finding.code for finding in findings], ["hash-lifetime-api"])
        self.assertEqual(
            audit_centralized_memory_access(
                "src/new_consumer.rs", 'hash_write_guard::emit_pin_and_publish_cursor(emitter);',
            ),
            [],
        )

    def test_multi_fragment_string_owners_are_guarded(self):
        """Keep transient concat replacement and stacked byte retirement inside Memoir."""
        memoir = MIGRATED_SOURCE_CONTRACTS[
            "crates/elephc-memoir/src/strings/concat_owners.rs"
        ]["required"]
        self.assertIn("pub fn emit_replace_temporary_result", memoir)
        self.assertIn("pub fn emit_append_temporary_fragment", memoir)
        consumers = {
            "src/codegen/lower_inst/literal_parameter_guards.rs":
                "concat_owners::emit_prepend_static(",
            "src/codegen_support/runtime/system/json_last_error_msg.rs":
                "concat_owners::emit_append_temporary_fragment(",
            "src/codegen_support/runtime/system/unserialize/diagnostics.rs":
                "concat_owners::emit_replace_temporary_result(",
            "src/codegen_support/runtime/io/file_get_contents_range.rs":
                "concat_owners::emit_prepend_static(",
            "src/codegen_support/runtime/strings/parse_url.rs":
                "concat_owners::emit_prepend_static(",
            "src/codegen_support/runtime/strings/sprintf_mixed_cast.rs":
                "concat_owners::emit_append_static(",
            "src/codegen/lower_inst/string_write_offsets.rs":
                "concat_owners::emit_append_static(",
            "src/codegen/lower_inst/builtins/strings/strip_tags.rs":
                "owned_handoff::emit_retire_stacked_bytes_preserving_result(",
        }
        for path, helper in consumers.items():
            with self.subTest(path=path):
                self.assertIn(helper, MIGRATED_SOURCE_CONTRACTS[path]["required"])


class ArchiveBoundaryTests(unittest.TestCase):
    """Distinguish linked Rust runtime functions from compiler emitters."""

    runtime = "\n".join(f"00000000 T _ZN13elephc_memoir12eval_buffers{len(name)}{name}17hashE"
                        for name in ("allocate", "resolve", "release"))

    def test_runtime_only_archive_passes(self):
        self.assertEqual(audit_archive_symbols("libelephc_magician.a", self.runtime), [])

    def test_archive_requires_the_memoir_runtime(self):
        self.assertEqual({f.code for f in audit_archive_symbols("libelephc_magician.a", "")}, {"archive-runtime"})

    def test_monomorphized_registry_helpers_do_not_satisfy_public_boundary(self):
        helper = "00000000 T _RINv13elephc_memoir12eval_buffers13with_registry8allocate"
        findings = audit_archive_symbols("libelephc_magician.a", helper)
        self.assertEqual(len(findings), 3)

    def test_archive_rejects_codegen_even_with_the_runtime(self):
        symbols = self.runtime + "\n00000000 T _ZN13elephc_memoir12codegen_root10heap_alloc"
        self.assertEqual({f.code for f in audit_archive_symbols("libelephc_magician.a", symbols)}, {"archive-codegen"})

    def test_archive_only_requires_at_least_one_archive(self):
        with patch("sys.argv", ["audit_memoir_boundary", "--archive-only"]):
            with redirect_stderr(StringIO()) as stderr, self.assertRaises(SystemExit) as exc:
                main()
        self.assertEqual(exc.exception.code, 2)
        self.assertIn("--archive-only requires --magician-archive", stderr.getvalue())

    def test_archive_only_checks_both_variants_and_reports_failures(self):
        args = ["audit_memoir_boundary", "--archive-only", "--magician-archive", "plain.a",
                "--magician-archive", "curl.a"]
        missing = Finding("archive-runtime", "curl.a", "missing runtime symbol")
        with patch("sys.argv", args), redirect_stderr(StringIO()) as stderr:
            with patch("scripts.audit_memoir_boundary.audit_checkout") as checkout:
                with patch("scripts.audit_memoir_boundary.audit_magician_archive",
                           side_effect=[[], [missing]]) as archives:
                    self.assertEqual(main(), 1)
        checkout.assert_not_called()
        self.assertEqual(archives.call_args_list, [call(Path("plain.a")), call(Path("curl.a"))])
        self.assertIn("curl.a: [archive-runtime] missing runtime symbol", stderr.getvalue())

    def test_archive_argument_still_checks_the_checkout_by_default(self):
        args = ["audit_memoir_boundary", "--root", str(ROOT), "--magician-archive", "plain.a"]
        with patch("sys.argv", args), redirect_stdout(StringIO()):
            with patch("scripts.audit_memoir_boundary.audit_checkout", return_value=[]) as checkout:
                with patch("scripts.audit_memoir_boundary.audit_magician_archive",
                           return_value=[]) as archives:
                    self.assertEqual(main(), 0)
        checkout.assert_called_once_with(ROOT.resolve())
        archives.assert_called_once_with(Path("plain.a"))


if __name__ == "__main__":
    unittest.main()
