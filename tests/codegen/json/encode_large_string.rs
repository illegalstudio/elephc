//! Purpose:
//! Provides JSON string-encoding reservation tests for large inputs.
//! Exercises the JSON implementation through end-to-end PHP compilation and execution.
//!
//! Called from:
//! - `cargo test --test codegen_tests_ext` through the JSON codegen test module.
//!
//! Key details:
//! - The string encoder sizes its output in a first pass: plain printable bytes cost one byte, and
//!   only escapable or non-ASCII bytes are budgeted at the six-byte `\u00XX` worst case.

use super::*;

/// Verifies a long plain string encodes on a heap that holds the input and its encoding but not
/// six times the input: the old up-front `6 * len + 2` reservation exhausted the 8 MB test heap
/// for a 1.3 MB string, where PHP succeeds.
#[test]
fn test_json_encode_large_plain_string_reserves_only_what_it_needs() {
    let out = compile_and_run(
        r#"<?php
$s = json_encode(str_repeat("a", 1300000 + $argc - 1));
echo strlen($s), ":", substr($s, 0, 3), ":", substr($s, -3);
"#,
    );
    assert_eq!(out, "1300002:\"aa:aa\"");
}

/// Verifies the sizing pass still budgets every escapable byte: a string made only of bytes that
/// expand under the active flags encodes completely and byte-for-byte.
#[test]
fn test_json_encode_large_escaped_string_keeps_every_escape() {
    let out = compile_and_run(
        r#"<?php
$s = json_encode(str_repeat("\"/<&'" . chr(1) . "\u{e9}", 20000 + $argc - 1), JSON_HEX_TAG | JSON_HEX_AMP | JSON_HEX_APOS | JSON_HEX_QUOT);
echo strlen($s), ":", substr($s, 0, 45);
"#,
    );
    assert_eq!(
        out,
        "760002:\"\\u0022\\/\\u003C\\u0026\\u0027\\u0001\\u00e9\\u0022"
    );
}

/// Issue #3273 (AArch64): when the concat scratch buffer is nearly full, `json_encode` must grow
/// the output onto the heap WITHOUT losing the bytes already written. `__rt_strbuf_ensure`'s grow
/// path loaded the buffer start into x9 and then loaded `_heap_max` through `emit_load_symbol_to_reg`,
/// which borrows x9 as its adrp scratch — `__rt_concat_grow` then copied from `_heap_max` instead of
/// the buffer. The sprintf pad below occupies the scratch so the JSON text has to grow onto the heap.
#[test]
fn test_json_encode_growing_onto_heap_keeps_the_first_bytes() {
    let source = r#"<?php
class Report {
    public function __construct(private array $a) {}
    public function __toString(): string {
        $json = json_encode($this->a);
        echo strlen($json), " ", bin2hex(substr($json, 0, 12)), "\n";
        return "";
    }
}
$big = str_repeat("a", 400000 + $argc);
echo strlen(sprintf("%'f8100000d%s", $argc, new Report(["key", $big]))), "\n";
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "400011 5b226b6579222c2261616161\n8100000\n");

    // The AArch64 `__rt_strbuf_ensure` grow path must load `_heap_max` BEFORE the buffer start
    // into x9 (`emit_load_symbol_to_reg` clobbers x9 with the adrp scratch).
    if !cfg!(target_arch = "aarch64") {
        return;
    }
    let dir = make_cli_test_dir("elephc_json_strbuf_grow_order");
    let (_user_asm, runtime_asm, _required_libraries) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    let ensure = runtime_asm
        .split("__rt_strbuf_ensure:")
        .nth(1)
        .and_then(|rest| rest.split("__rt_strbuf_sync:").next())
        .unwrap_or_else(|| panic!("__rt_strbuf_ensure missing from asm"));
    let heap_max = ensure
        .find("_heap_max")
        .unwrap_or_else(|| panic!("_heap_max load missing from __rt_strbuf_ensure:\n{ensure}"));
    let buffer_start = ensure
        .find("ldr x9, [x0, #0]")
        .unwrap_or_else(|| panic!("buffer-start load into x9 missing from __rt_strbuf_ensure:\n{ensure}"));
    assert!(
        heap_max < buffer_start,
        "_heap_max must be loaded before the buffer start lands in x9:\n{ensure}"
    );
}
