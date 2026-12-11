//! Purpose:
//! Integration coverage for deferred `ReleaseLocalSlot` pruning and ref-cell boundaries.
//! Compares optimized and unoptimized EIR plus native heap-debug behavior.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core optimizer::release_local_slot`.
//!
//! Key details:
//! - A promotion after a loop preserves owner replacement in that loop.
//! - Scalar and already-ref-bound slots must not retain unnecessary raw-slot releases.

use super::*;

/// Emits textual EIR for one source fixture with the requested IR optimizer mode.
fn emit_release_ir(source: &str, ir_opt: bool) -> String {
    let dir = make_cli_test_dir("elephc_release_local_slot_emit_ir");
    let php_path = dir.join("main.php");
    fs::write(&php_path, source).expect("failed to write PHP fixture");
    let mode = if ir_opt { "--ir-opt=on" } else { "--ir-opt=off" };
    let output = elephc_cli_command(&dir)
        .arg("--emit-ir")
        .arg(mode)
        .arg(&php_path)
        .output()
        .expect("failed to run elephc build --emit-ir");
    assert!(
        output.status.success(),
        "elephc build --emit-ir failed: stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).expect("EIR output should be UTF-8");
    let _ = fs::remove_dir_all(&dir);
    text
}

/// Compiles and runs one heap-debug fixture through the CLI in a fixed optimizer mode.
fn run_release_fixture(source: &str, ir_opt: bool) -> (String, String) {
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "elephc_release_local_slot_runtime_{}_{}",
        std::process::id(),
        id
    ));
    fs::create_dir_all(&dir).expect("failed to create CLI fixture directory");
    let php_path = dir.join("main.php");
    fs::write(&php_path, source).expect("failed to write PHP fixture");
    let mode = if ir_opt { "--ir-opt=on" } else { "--ir-opt=off" };
    let compile = elephc_cli_command(&dir)
        .arg("--heap-debug")
        .arg(mode)
        .arg(&php_path)
        .output()
        .expect("failed to compile ReleaseLocalSlot fixture");
    assert!(
        compile.status.success(),
        "fixture compilation failed: {}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let output = Command::new(dir.join("main"))
        .output()
        .expect("failed to run ReleaseLocalSlot fixture");
    assert!(
        output.status.success(),
        "fixture execution failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("stdout should be UTF-8");
    let stderr = String::from_utf8(output.stderr).expect("stderr should be UTF-8");
    let _ = fs::remove_dir_all(&dir);
    (stdout, stderr)
}

/// Verifies loop stores still retire the prior owner before late reference promotion.
#[test]
fn test_loop_store_retires_owner_before_late_ref_promotion_in_both_modes() {
    let source = r#"<?php
$x = 0;
for ($i = 0; $i < 100; $i++) {
    $x = 0;
    $x++;
}
$alias =& $x;
echo $alias;
"#;

    for ir_opt in [false, true] {
        let ir = emit_release_ir(source, ir_opt);
        let (before_promotion, promotion) = ir
            .split_once("promote_local_ref_cell slots[")
            .unwrap_or_else(|| panic!("missing ref-cell promotion with ir_opt={ir_opt}:\n{ir}"));
        let (slot, _) = promotion.split_once(',').expect("promotion has two slots");
        let slot = format!(" slot[{slot}] ");
        let (_, loop_body) = before_promotion
            .split_once("for.body:\n")
            .unwrap_or_else(|| panic!("missing loop body with ir_opt={ir_opt}:\n{ir}"));
        assert!(
            loop_body.lines().any(|line| {
                line.trim_start().starts_with("store_local ")
                    && line.contains(&slot)
                    && line.contains("refcount_op")
            }),
            "loop store must retire the previous owner of the promoted slot with ir_opt={ir_opt}:\n{ir}"
        );

        let (stdout, stderr) = run_release_fixture(source, ir_opt);
        assert_eq!(stdout, "1");
        assert!(
            stderr.contains("HEAP DEBUG: leak summary: clean"),
            "expected clean heap with ir_opt={ir_opt}, got: {stderr}"
        );
    }
}

/// Verifies deferred releases are pruned when the loop-carried slot stays scalar.
#[test]
fn test_release_local_slot_is_pruned_for_scalar_loop_slot_in_both_modes() {
    // Keep the unrelated counter scalar even without optimization. A checked `i++`
    // now legitimately retires its temporary Mixed owner before the next store.
    let source = r#"<?php
for ($i = 0; $i < $argc; $i = (int)($i + 1)) {
    $value = 7;
    echo $value;
}
"#;
    for ir_opt in [false, true] {
        let ir = emit_release_ir(source, ir_opt);
        assert!(
            !ir.contains("release_local_slot"),
            "scalar slot should not retain deferred release with ir_opt={ir_opt}:\n{ir}"
        );
    }
}

/// Verifies a slot promoted before the loop uses ref-cell stores without raw-slot releases.
#[test]
fn test_release_local_slot_is_excluded_for_already_ref_bound_slot() {
    // Isolate the promoted value from the unoptimized counter's boxed arithmetic.
    let source = r#"<?php
$value = 0;
$alias =& $value;
for ($i = 0; $i < $argc; $i = (int)($i + 1)) {
    $value = 0;
    $value++;
}
echo $alias;
"#;
    for ir_opt in [false, true] {
        let ir = emit_release_ir(source, ir_opt);
        assert!(ir.contains("promote_local_ref_cell"));
        assert!(ir.contains("store_ref_cell"));
        assert!(
            !ir.contains("release_local_slot"),
            "ref-bound slot should not use raw release with ir_opt={ir_opt}:\n{ir}"
        );
    }
}

/// Verifies issue #538 releases boxed COW generations with EIR optimization on and off.
#[test]
fn test_regression_538_hash_promotion_is_heap_clean_in_both_modes() {
    let source = r#"<?php
function buildSet(int $count): array {
    $set = [];
    for ($i = 0; $i < $count; $i++) {
        $key = 'k' . $i;
        $set[$key] = true;
    }
    return $set;
}

$set = buildSet(75);
echo count($set);
"#;

    for ir_opt in [false, true] {
        let (stdout, stderr) = run_release_fixture(source, ir_opt);
        assert_eq!(stdout, "75");
        assert!(
            stderr.contains("HEAP DEBUG: leak summary: clean"),
            "expected issue #538 to leave a clean heap with ir_opt={ir_opt}, got: {stderr}"
        );
    }
}

/// Verifies an in-loop unset retires the final boxed local representation.
#[test]
fn test_unset_loop_retype_cleanup_uses_final_mixed_slot_type_in_both_modes() {
    let source = r#"<?php
function identity(mixed $value): mixed { return $value; }
$descriptor = identity(...);
for ($i = 0; $i < 8; $i++) {
    $string = "borrowed";
    $result = $descriptor($string);
    unset($result, $string);
}
echo "ok";
"#;

    for ir_opt in [false, true] {
        let ir = emit_release_ir(source, ir_opt);
        let replacement = ir.lines().find(|line| {
            line.contains("store_local")
                && line.contains("slot[2]")
                && line.contains("refcount_op")
                && line.contains("span: 5:5")
        });
        assert!(
            replacement.is_some(),
            "assignment must atomically replace the local owner with ir_opt={ir_opt}:\n{ir}"
        );
        assert!(
            ir.lines().any(|line| line.contains("php=mixed own=owned = invoker_ref_arg slot[2]")),
            "the live local must be widened to Mixed before the call with ir_opt={ir_opt}:\n{ir}"
        );

        let (stdout, stderr) = run_release_fixture(source, ir_opt);
        assert_eq!(stdout, "ok");
        assert!(
            stderr.contains("HEAP DEBUG: leak summary: clean"),
            "expected unset/retype loop to leave a clean heap with ir_opt={ir_opt}, got: {stderr}"
        );
    }
}
