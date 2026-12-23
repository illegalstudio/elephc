//! Purpose:
//! Ownership regressions for short-circuit conditions lowered directly to branches.
//!
//! Called from:
//! - `tests/codegen/runtime_gc.rs` through the codegen test harness.
//!
//! Key details:
//! - Owned string and boxed coalesce operands must be released on each evaluated path.

use crate::support::*;

/// Direct branches consume owned operands on taken and skipped short-circuit paths.
#[test]
fn test_branch_conditions_owned_operands_are_heap_clean() {
    let source = r#"<?php
function fresh(string $value): string { return str_repeat($value, 2); }
for ($i = 0; $i < 10; $i++) {
    $values = [$argc, 0];
    if ((fresh($i % 2 === 0 ? "x" : "") && ($values[0] ?? 0)) || !(fresh("") || ($values[1] ?? 1))) { echo "T"; }
    echo (fresh("") || ($values[0] ?? 0)) ? "Y" : "N";
}
"#;
    for optimized in [true, false] {
        let output = if optimized {
            compile_and_run_with_heap_debug(source)
        } else {
            without_ir_opt(|| compile_and_run_with_heap_debug(source))
        };
        assert!(output.success, "optimized={optimized}: {}", output.stderr);
        assert_eq!(output.stdout, "TYTYTYTYTYTYTYTYTYTY");
        assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"),
            "optimized={optimized}: {}", output.stderr);
    }
}

/// A string a condition operand assigns is copied when the condition reads it from a boxed slot,
/// and a guarded object passed to an object parameter is boxed; both copies are released.
#[test]
fn test_guarded_locals_leave_the_heap_clean() {
    let source = r#"<?php
class Named { public int $p = 1; }
function retyped(int $a): int { if ($a && $t = strrev('ab')) { echo $t; } $t = 'x'; $t = [1]; return count($t); }
function drained(int $a): int { while ($a-- > 0 && $t = strrev('cd')) { echo $t; } $t = [1, 2]; return count($t); }
function show($v) { return 'O' . $v->p; }
function typed(Named $v): string { return 'N' . $v->p; }
function guarded(int $a): string { if ($a > 0) { $t = new Named; } return isset($t) ? show($t) . typed($t) : '-'; }
echo retyped(0), retyped(1), drained(2), guarded(0), guarded(1);
"#;
    for optimized in [true, false] {
        let output = if optimized {
            compile_and_run_with_heap_debug(source)
        } else {
            without_ir_opt(|| compile_and_run_with_heap_debug(source))
        };
        assert!(output.success, "optimized={optimized}: {}", output.stderr);
        assert_eq!(output.stdout, "1ba1dcdc2-O1N1");
        assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"),
            "optimized={optimized}: {}", output.stderr);
    }
}
