//! Purpose:
//! Regression tests for the final release of a hash-typed local that a renumbering builtin
//! (`usort`, `array_splice`) replaced with a packed list.
//!
//! Called from:
//! - `tests/codegen/runtime_gc.rs` through the native codegen harness.
//!
//! Key details:
//! - The local starts as a function's inferred `array<int, mixed>` hash, so its frame slot keeps
//!   the hash type while its storage becomes an indexed array.
//! - `__rt_decref_hash` must then release that storage with the indexed-array walker. Reading it
//!   as a hash leaked its boxed cells, freed them twice, or crashed.

use crate::support::*;

/// Runs a fixture under heap debug and requires its output, exit status, and a clean heap.
fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// A sparse hash without references releases every boxed cell of the sorted list.
#[test]
fn test_usort_inferred_hash_result_releases_list_cells() {
    assert_clean(
        r#"<?php function f() { $a = [5 => 1, 7 => "b", 9 => 30]; return $a; }
$k = f(); usort($k, fn($a, $b) => 1); echo count($k), "\n";"#,
        "3\n",
    );
}

/// A reference entry's cell is released once after the sorted list is popped.
#[test]
fn test_usort_inferred_reference_hash_then_pop() {
    assert_clean(
        r#"<?php function f() { $x = 1; $a = [10, &$x, 30]; return $a; }
$k = f(); usort($k, fn($a, $b) => $b <=> $a);
echo implode(",", $k), "\n"; echo array_pop($k), "\n";"#,
        "30,10,1\n1\n",
    );
}

/// Popping the hash before the sort leaves the list just as releasable.
#[test]
fn test_pop_then_usort_inferred_reference_hash() {
    assert_clean(
        r#"<?php function f() { $x = 1; $a = [10, &$x, 30]; return $a; }
$k = f(); echo array_pop($k); usort($k, fn($a, $b) => $b <=> $a);
echo implode(",", $k), "\n"; echo array_pop($k), "\n";"#,
        "3010,1\n1\n",
    );
}

/// `array_splice` publishes a list through the same hash-typed slot.
#[test]
fn test_array_splice_inferred_hash_result_releases_list_cells() {
    assert_clean(
        r#"<?php function f() { $a = [5 => 1, 7 => "b", 9 => 30]; return $a; }
$k = f(); array_splice($k, 1, 1); echo implode(",", $k), "\n";"#,
        "1,30\n",
    );
}

/// Reassignment, unset, and a throwing comparator release the list on their own paths, and a
/// copy taken before the sort keeps the original hash.
#[test]
fn test_usort_inferred_hash_replacement_copy_and_throw_paths() {
    assert_clean(
        r#"<?php function f() { $x = 1; $a = [10, &$x, 30]; return $a; }
for ($i = 0; $i < 3; $i++) { $k = f(); usort($k, fn($a, $b) => $b <=> $a); echo implode(",", $k), "|"; }
$k = f(); $copy = $k; usort($k, fn($a, $b) => $b <=> $a); unset($k); echo implode(",", $copy), "|";
$t = f();
try { usort($t, function($a, $b) { throw new Exception("stop"); }); }
catch (Exception $e) { echo $e->getMessage(), "|"; unset($e); }
echo implode(",", $t);"#,
        "30,10,1|30,10,1|30,10,1|10,1,30|stop|10,1,30",
    );
}

/// Every target forwards packed storage to `__rt_decref_array` before it touches the refcount.
///
/// Mach-O has no relocation for a conditional branch to another global symbol, so the AArch64
/// form must leave the helper through an unconditional branch.
#[test]
fn test_decref_hash_forwards_packed_storage_on_every_target() {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = elephc::codegen::platform::Target::parse(name).expect("supported target");
        let asm = elephc::codegen::generate_runtime(8_388_608, target);
        let start = asm.find("__rt_decref_hash:").expect("decref_hash label");
        let end = start + asm[start..].find("__rt_decref_hash_free:").expect("free label");
        let body = &asm[start..end];
        let (forward, decrement) = if name == "linux-x86_64" {
            ("je __rt_decref_array", "sub r10d, 1")
        } else {
            ("b __rt_decref_array", "subs w9, w9, #1")
        };
        let forward = body.lines().position(|line| line.trim_start().starts_with(forward));
        let decrement = body.lines().position(|line| line.trim_start().starts_with(decrement));
        assert!(forward.is_some() && forward < decrement, "{name}\n{body}");
    }
}
