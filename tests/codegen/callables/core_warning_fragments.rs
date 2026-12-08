//! Purpose:
//! Covers explicit diagnostic boundaries for fragmented runtime warnings.
//!
//! Called from:
//! - The codegen integration harness through the callables module.
//!
//! Key details:
//! - Newlines inside dynamic keys must not complete a warning or invoke a second callback.

use crate::support::*;

/// Embedded and terminal newlines inside missing keys remain part of one callback message.
#[test]
fn test_core_warning_fragments_newline_keys() {
    let source = r#"<?php
function byteWarning(int $level, string $message): bool { echo $message, ':'; return true; }
set_error_handler('byteWarning');
$array = ['present' => 7];
$newline = 'missing' . $argc . "\n";
$middle = "mid\n" . $argc . "\n";
$first = $array[$newline];
$second = $array[$middle];
echo 'done';
"#;
    let expected = "Undefined array key \"missing1\n\":Undefined array key \"mid\n1\n\":done";
    assert_eq!(compile_and_run(source), expected);
    assert_eq!(compile_and_run_tagged(source), expected);
}

/// Native fragmented warnings cross the eval callback bridge only when their suffix arrives.
#[test]
fn test_core_warning_fragments_newline_key_eval_handler() {
    let out = compile_and_run(r#"<?php
$source = 'function evalByteWarning($level, $message) { echo $message, ":"; return true; }
set_error_handler("evalByteWarning");' . ' // ' . $argc;
eval($source);
$array = ['present' => 7];
$key = 'missing' . $argc . "\n";
$value = $array[$key];
echo 'done';
"#);
    assert_eq!(out, "Undefined array key \"missing1\n\":done");
}

/// Without a handler, framing leaves the full default diagnostic byte sequence intact.
#[test]
fn test_core_warning_fragments_newline_key_default_output() {
    // The default display copy is ONE warning whose message itself contains a newline,
    // followed by php's ` in FILE on line N` suffix. Assert the raw display surface: splitting
    // it line-by-line would move only the message head and leave the suffix on stdout.
    let output = compile_and_run_capture_raw(r#"<?php
$array = ['present' => 7];
$key = 'missing' . $argc . "\n";
$value = $array[$key];
echo 'done';
"#);
    assert!(output.success);
    assert!(
        output
            .stdout
            .contains("Warning: Undefined array key \"missing1\n\" in ")
    );
    assert!(output.stdout.contains(" on line 4\n"));
    assert!(output.stdout.ends_with("done"));
}
