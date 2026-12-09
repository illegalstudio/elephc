//! Purpose:
//! Counter test for the inline passing-mode answer of a value typed callable.
//!
//! Called from:
//! - `cargo test --test codegen_tests optimizer::callable_param_mode_fast_path`.
//!
//! Key details:
//! - A place argument handed to a run-time callable asks the callable's passing mode. A descriptor
//!   whose signature record says no parameter is by reference is answered by two loads and a
//!   test; the shared routine `__rt_callable_param_is_by_ref` is called only from the slow label
//!   (null descriptor, no signature, or a by-reference parameter).

use super::*;

/// Emits assembly for `source` on `target` through the CLI and returns it.
fn emit_asm(source: &str, target: &str) -> String {
    let dir = make_cli_test_dir("elephc_param_mode_fast_path");
    let path = dir.join("main.php");
    fs::write(&path, source).unwrap();
    let mut command = elephc_cli_command(&dir);
    command.args(["--emit-asm", "--target", target]);
    if target.starts_with("ios-") {
        command.args(["--emit", "staticlib"]);
    }
    let output = command.arg(&path).output().unwrap();
    assert!(output.status.success(), "{target}: {}", String::from_utf8_lossy(&output.stderr));
    let asm = fs::read_to_string(dir.join("main.s")).expect("assembly output");
    let _ = fs::remove_dir_all(&dir);
    asm
}

/// The only call of the shared routine inside `run` sits after the slow label, and the by-value
/// answer is a branch over it on both architectures.
#[test]
fn test_passing_mode_query_of_a_typed_callable_has_no_call_on_the_common_path() {
    let source = r#"<?php
function run(callable $f, array $a, int $n) {
    $s = 0;
    for ($i = 0; $i < $n; $i++) { $s += $f($a[$i]); }
    return $s;
}
echo run(fn ($v) => $v, [1, 2], 2);
"#;
    for target in ["macos-aarch64", "linux-x86_64"] {
        let asm = emit_asm(source, target);
        let start = asm.find("_fn_run:").or_else(|| asm.find("fn_run:")).expect("run emitted");
        let body = &asm[start..];
        let end = body.find("_fn_run_epilogue").unwrap_or(body.len());
        let body = &body[..end];
        let slow = body.find("param_mode_slow").expect("slow label");
        let call = body.find("__rt_callable_param_is_by_ref").expect("slow path still calls the routine");
        assert!(slow < call, "{target}: the routine is called before the slow label");
        assert_eq!(body.matches("__rt_callable_param_is_by_ref").count(), 1, "{target}: one call site, on the slow path");
    }
}
