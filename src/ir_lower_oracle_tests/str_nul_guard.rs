//! Purpose:
//! EIR and assembly shape coverage for the NUL-byte guard on filesystem and process builtins.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Each declared path argument gets one `StrNulGuard`, in argument order, with no new basic
//!   block, and its message is built from the neutral contract's function and parameter names.
//! - Builtins that do not declare path arguments, and non-string operands, emit no guard.
//! - Every supported target keeps the byte scan inline and the refusal in the cold section; a
//!   literal path without a NUL folds the scan away, while a literal with one keeps it.

use crate::ir::{Immediate, Op};

/// Returns the `ValueError` message of every throwing guard in `name`, in order.
fn guard_messages(module: &crate::ir::Module, name: &str) -> Vec<String> {
    let function = module
        .functions
        .iter()
        .find(|function| function.name == name)
        .unwrap_or_else(|| panic!("missing function {name}"));
    function
        .instructions
        .iter()
        .filter(|inst| inst.op == Op::StrNulGuard)
        .map(|inst| match inst.immediate {
            Some(Immediate::Data(data)) => module.data.strings[data.as_raw() as usize].clone(),
            ref other => panic!("guard without a message immediate: {other:?}"),
        })
        .collect()
}

/// Counts the non-throwing `StrNulToEmpty` guards in `name`.
fn false_guards(module: &crate::ir::Module, name: &str) -> usize {
    module
        .functions
        .iter()
        .find(|function| function.name == name)
        .unwrap_or_else(|| panic!("missing function {name}"))
        .instructions
        .iter()
        .filter(|inst| inst.op == Op::StrNulToEmpty)
        .count()
}

/// Verifies guards follow the declarations: count, order, mode, message, and no extra block.
#[test]
fn path_arguments_are_guarded_in_declaration_order_without_a_new_block() {
    let module = super::lower_source(
        r#"<?php
function read(string $p): mixed { return file_get_contents($p); }
function move(string $from, string $to): bool { return rename($from, $to); }
function probe(string $p): bool { return is_file($p); }
function size(string $p): mixed { return filesize($p); }
function length(string $p): int { return strlen($p); }
echo read("a"), move("a", "b"), probe("a"), size("a"), length("a");
"#,
    );
    assert_eq!(
        guard_messages(&module, "read"),
        vec!["file_get_contents(): Argument #1 ($filename) must not contain any null bytes"],
    );
    assert_eq!(
        guard_messages(&module, "move"),
        vec![
            "rename(): Argument #1 ($from) must not contain any null bytes",
            "rename(): Argument #2 ($to) must not contain any null bytes",
        ],
    );
    assert_eq!(false_guards(&module, "probe"), 1);
    assert!(guard_messages(&module, "probe").is_empty(), "is_file answers false, it never throws");
    assert_eq!(false_guards(&module, "size"), 1);
    assert!(guard_messages(&module, "length").is_empty(), "strlen declares no path argument");
    assert_eq!(false_guards(&module, "length"), 0);
    let read = module.functions.iter().find(|function| function.name == "read").unwrap();
    assert_eq!(read.blocks.len(), 1, "the guard must not split the caller's block");
}

/// Verifies `hash_file()` names the parameter php names: `$algo` up to 8.5, `$filename` from 8.6.
#[test]
fn hash_file_error_names_the_parameter_of_the_active_profile() {
    let source = r#"<?php
function h(string $p): mixed { return hash_file("md5", $p); }
echo h("a");
"#;
    let module = super::lower_source(source);
    assert_eq!(
        guard_messages(&module, "h"),
        vec!["hash_file(): Argument #1 ($algo) must not contain any null bytes"],
    );
}

/// Generates assembly for `source` on `target`.
fn asm_for(source: &str, target: &str) -> String {
    let module = super::lower_source_at_for_target(
        source,
        std::path::Path::new("main.php"),
        std::path::Path::new("."),
        crate::codegen::platform::Target::parse(target).unwrap(),
    );
    crate::codegen::generate_user_asm_from_ir(&module, false, false)
        .unwrap_or_else(|error| panic!("{target}: {error:?}"))
}

/// Verifies every target scans inline, refuses out of line, and folds clean literals away.
#[test]
fn nul_guard_scan_is_inline_refusal_is_cold_and_clean_literals_fold_on_every_target() {
    let runtime = r#"<?php
function read(string $p): mixed { return file_get_contents($p); }
echo read($argv[0]);
"#;
    let clean_literal = r#"<?php
function read(): mixed { return file_get_contents("real.txt"); }
echo read();
"#;
    let nul_literal = "<?php\nfunction read(): mixed { return file_get_contents(\"real.txt\\0.png\"); }\necho read();\n";
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let asm = asm_for(runtime, target);
        let lines: Vec<&str> = asm.lines().collect();
        let branch = lines
            .iter()
            .position(|line| line.contains("str_nul_guard_cold") && !line.trim_end().ends_with(':'))
            .unwrap_or_else(|| panic!("{target}: the scan branches to the cold label"));
        let label = lines
            .iter()
            .position(|line| line.contains("str_nul_guard_cold") && line.trim_end().ends_with(':'))
            .unwrap_or_else(|| panic!("{target}: the cold label is defined"));
        assert!(label > branch, "{target}: the refusal must follow the hot branch");
        assert!(
            asm.contains("must not contain any null bytes")
                || asm.contains("must not contain any null byte"),
            "{target}: the ValueError text must be embedded"
        );
        assert!(
            !asm_for(clean_literal, target).contains("str_nul_guard_cold"),
            "{target}: a literal without a NUL byte needs no scan"
        );
        assert!(
            asm_for(nul_literal, target).contains("str_nul_guard_cold"),
            "{target}: a literal with a NUL byte keeps the runtime refusal"
        );
    }
}
