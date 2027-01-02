//! Purpose:
//! End-to-end regressions for the compiled `preg_quote()` runtime against PHP 8.5:
//! the php-src metacharacter set, the first-byte delimiter rule, NUL bytes rendered as
//! `\000`, multibyte passthrough, and eval (Magician) parity.
//!
//! Called from:
//! - `cargo test --test codegen_tests_ext preg_quote::` through the PCRE test module.
//!
//! Key details:
//! - Every expected string is PHP 8.5.10's output for the same program, verified with the
//!   `php` CLI on the build machine.
//! - php-src performs NO delimiter validation: an alphanumeric, backslash, NUL, empty, or
//!   multi-byte delimiter is accepted, and only its first byte is escaped. These tests pin
//!   that behavior so a future "validation" cannot silently diverge from php-cli.

use crate::support::*;

/// Wraps a fixture body in an `eval()` whose source is only known at runtime, so it runs
/// through Magician rather than being compiled inline.
fn opaque_eval(body: &str) -> String {
    let quoted = body.replace('\\', "\\\\").replace('\'', "\\'");
    format!("<?php\neval('{quoted}' . ' // ' . $argc);\n")
}

/// The php-src switch set is escaped verbatim, each byte with one backslash prefix.
#[test]
fn test_preg_quote_escapes_php_src_metacharacter_set() {
    let out = compile_and_run(
        r##"<?php
echo preg_quote(".\/+*?[^]$(){}=!<>|:-#"), "\n";
echo preg_quote(".\/+*?[^]$(){}=!<>|:-#", "/"), "\n";
"##,
    );
    assert_eq!(out, "\\.\\\\/\\+\\*\\?\\[\\^\\]\\$\\(\\)\\{\\}\\=\\!\\<\\>\\|\\:\\-\\#\n\\.\\\\\\/\\+\\*\\?\\[\\^\\]\\$\\(\\)\\{\\}\\=\\!\\<\\>\\|\\:\\-\\#\n");
}

/// Any delimiter byte is accepted and only its FIRST byte is escaped, like php-src.
#[test]
fn test_preg_quote_delimiter_first_byte_rule() {
    let out = compile_and_run(
        r##"<?php
echo preg_quote("a/b/c", "/"), "\n";
echo preg_quote("a#b#c", "#"), "\n";
echo preg_quote("a~b~c", "~"), "\n";
echo preg_quote("abc", "a"), "\n";
echo preg_quote("abc", "ab"), "\n";
echo preg_quote("xy", "xyz"), "\n";
echo preg_quote("aaa", "a"), "\n";
"##,
    );
    assert_eq!(out, "a\\/b\\/c\na\\#b\\#c\na\\~b\\~c\n\\abc\n\\abc\n\\xy\n\\a\\a\\a\n");
}

/// An absent, `null`, or empty delimiter escapes nothing extra, like php-src.
#[test]
fn test_preg_quote_absent_null_and_empty_delimiter() {
    let out = compile_and_run(
        r##"<?php
echo preg_quote("a.b"), "\n";
echo preg_quote("a.b", null), "\n";
echo preg_quote("a.b", ""), "\n";
$d = null;
echo preg_quote("a.b", $d), "\n";
$e = "";
echo preg_quote("a.b", $e), "\n";
"##,
    );
    assert_eq!(out, "a\\.b\na\\.b\na\\.b\na\\.b\na\\.b\n");
}

/// NUL input bytes become the four bytes `\000`; a NUL delimiter changes nothing.
#[test]
fn test_preg_quote_nul_bytes_become_octal_escape() {
    let out = compile_and_run(
        r##"<?php
echo preg_quote("a\0b\0"), "\n";
echo preg_quote("\0\0\0"), "\n";
echo preg_quote("a\0b", "\0"), "\n";
echo bin2hex(preg_quote("\0")), "\n";
"##,
    );
    assert_eq!(out, "a\\000b\\000\n\\000\\000\\000\na\\000b\n5c303030\n");
}

/// A delimiter that is itself a metacharacter or backslash never double-escapes.
#[test]
fn test_preg_quote_delimiter_already_in_the_meta_set() {
    let out = compile_and_run(
        r##"<?php
echo preg_quote("a.b", "."), "\n";
echo preg_quote("a\\b", "\\"), "\n";
echo preg_quote("a-b", "-"), "\n";
"##,
    );
    assert_eq!(out, "a\\.b\na\\\\b\na\\-b\n");
}

/// Multibyte UTF-8 and high bytes pass through; only ASCII meta bytes are escaped.
#[test]
fn test_preg_quote_multibyte_and_high_bytes_pass_through() {
    let out = compile_and_run(
        r##"<?php
echo preg_quote("héllo.wörld"), "\n";
echo preg_quote("日本語.テスト", "/"), "\n";
echo bin2hex(preg_quote("\x01\x7f\x80\xff")), "\n";
echo bin2hex(preg_quote("\xc3\xa9.", "/")), "\n";
"##,
    );
    assert_eq!(out, "h\u{e9}llo\\.w\u{f6}rld\n\u{65e5}\u{672c}\u{8a9e}\\.\u{30c6}\u{30b9}\u{30c8}\n017f80ff\nc3a95c2e\n");
}

/// Empty and plain inputs come back unchanged, unless the delimiter byte appears.
#[test]
fn test_preg_quote_empty_and_plain_input() {
    let out = compile_and_run(
        r##"<?php
echo preg_quote(""), "\n";
echo preg_quote("", "/"), "\n";
echo preg_quote("plain string 123"), "\n";
echo preg_quote("plain", "p"), "\n";
"##,
    );
    assert_eq!(out, "\n\nplain string 123\n\\plain\n");
}

/// The call is case-insensitive and accepts named arguments in any order.
#[test]
fn test_preg_quote_case_insensitive_and_named_arguments() {
    let out = compile_and_run(
        r##"<?php
echo PREG_QUOTE("a.b"), "\n";
echo Preg_Quote("a.b", "/"), "\n";
echo preg_quote(str: "a.b", delimiter: "/"), "\n";
echo preg_quote(delimiter: "#", str: "a#b"), "\n";
"##,
    );
    assert_eq!(out, "a\\.b\na\\.b\na\\.b\na\\#b\n");
}

/// The result is a fresh string that composes with other calls and comparisons.
#[test]
fn test_preg_quote_result_composes() {
    let out = compile_and_run(
        r##"<?php
echo strlen(preg_quote("a.b/c", "/")), "\n";
echo preg_quote("a.b") === "a\\.b" ? "eq" : "ne", "\n";
$acc = "";
for ($i = 0; $i < 50; $i++) { $acc .= preg_quote("a.b", "/"); }
echo strlen($acc), " ", $acc === str_repeat("a\\.b", 50) ? "same" : "diff", "\n";
"##,
    );
    assert_eq!(out, "7\neq\n200 same\n");
}

/// Eval (Magician) dispatch agrees with the compiled runtime, delimiter rules included.
#[test]
fn test_preg_quote_eval_parity() {
    let body = r##"echo preg_quote("a.b/c", "/"), "\n";
echo preg_quote("abc", "ab"), "\n";
echo preg_quote("a\0b"), "\n";
echo preg_quote("a.b", ""), "\n";
echo preg_quote("x", null), "\n";
echo PREG_QUOTE("a.b"), "\n";
"##;
    let expected = "a\\.b\\/c\n\\abc\na\\000b\na\\.b\nx\na\\.b\n";
    assert_eq!(compile_and_run_with_regex(&opaque_eval(body)), expected);
    assert_eq!(compile_and_run(&format!("<?php\n{body}")), expected);
}

/// Generates the runtime assembly for one target and returns the `__rt_preg_quote` body.
fn preg_quote_runtime_body(target_name: &str) -> String {
    let target = elephc::codegen::platform::Target::parse(target_name).expect("valid target");
    let runtime_asm = elephc::codegen::generate_runtime_with_features(
        8_388_608,
        target,
        elephc::codegen::RuntimeFeatures::none(),
    );
    let start = runtime_asm
        .find("__rt_preg_quote:")
        .unwrap_or_else(|| panic!("__rt_preg_quote missing on {target_name}"));
    let rest = &runtime_asm[start..];
    // Every runtime helper section opens with a `--- runtime: <name> ---` comment, so the
    // body ends at the NEXT section marker whatever comment character the target uses.
    let end = rest
        .find("--- runtime:")
        .unwrap_or(rest.len());
    rest[..end].to_string()
}

/// Asserts every needle appears in the helper body, in order.
fn assert_body_contains_ordered(body: &str, needles: &[&str], target_name: &str) {
    let mut cursor = 0;
    for needle in needles {
        let found = body[cursor..].find(needle).unwrap_or_else(|| {
            panic!("needle {needle:?} missing on {target_name}:\n{body}")
        });
        cursor += found + needle.len();
    }
}

/// Pins the `__rt_preg_quote` helper on EVERY supported target.
///
/// The host runs the aarch64 body end-to-end; the x86_64 body cannot be assembled on an
/// aarch64 host, so its coverage is the generated text: the two escape bitmaps, the
/// backslash and octal-digit stores, the first-byte delimiter load and compare, and the
/// reserve/publish/overflow calls must all be present on every target.
#[test]
fn test_preg_quote_runtime_helper_exists_on_every_target() {
    for target_name in [
        "macos-aarch64",
        "linux-aarch64",
        "ios-arm64",
        "ios-sim-arm64",
    ] {
        let body = preg_quote_runtime_body(target_name);
        assert_body_contains_ordered(
            &body,
            &[
                "bl __rt_concat_reserve",
                "ldrb w17, [x3]",
                "movz x15, #0x378d",
                "movk x15, #0x7a00, lsl #16",
                "movz x16, #0xf",
                "movk x16, #0x7, lsl #32",
                "mov w13, #92",
                "mov w13, #48",
                "cmp w12, w17",
                "bl __rt_concat_publish",
                "b __rt_alloc_overflow",
            ],
            target_name,
        );
    }
    let body = preg_quote_runtime_body("linux-x86_64");
    assert_body_contains_ordered(
        &body,
        &[
            "call __rt_concat_reserve",
            "movzx edi, BYTE PTR [rdi]",
            "mov r11, 0x7a00378d",
            "mov rsi, 0x70000000f",
            "bt r11, rdx",
            "bt rsi, rdx",
            "mov BYTE PTR [r9], 92",
            "mov BYTE PTR [r9], 48",
            "cmp al, dil",
            "call __rt_concat_publish",
            "jmp __rt_alloc_overflow",
        ],
        "linux-x86_64",
    );
}
