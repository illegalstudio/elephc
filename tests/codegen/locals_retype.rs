//! Purpose:
//! End-to-end coverage for local binding kill (`unset`) and retype-to-fresh-slot lowering.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every fixture derives its value from `$argc` so constant folding cannot erase the
//!   construct under test before lowering sees it.
//! - The mixed-storage fixtures take their PHP sources from `locals_retype_fixtures`, which the
//!   checker-side marking meta-test iterates too, and the branch-divergent ones run the same
//!   binary once per argument vector so every arm the harness can reach executes (issue #787).

use crate::locals_retype_fixtures as fixtures;
use crate::support::*;

/// unset kills the int binding; the string reassignment gets a fresh heap-typed slot.
#[test]
fn test_unset_then_retype_int_to_string() {
    let out = compile_and_run("<?php $a = $argc; unset($a); $a = \"ciao\"; echo $a;");
    assert_eq!(out, "ciao");
}

/// unset releases the owned heap string before the int rebind (no leak, no UAF).
#[test]
fn test_unset_then_retype_string_to_int() {
    let out = compile_and_run("<?php $a = \"ciao\" . $argc; unset($a); $a = 7; echo $a;");
    assert_eq!(out, "7");
}

/// unset without a following reassignment still compiles and runs.
#[test]
fn test_unset_without_reassignment() {
    let out = compile_and_run("<?php $a = $argc; unset($a); echo \"ok\";");
    assert_eq!(out, "ok");
}

/// PHP still allows `isset`/`empty`/`??` on the unbound name, and they must answer "not set"
/// instead of reading the abandoned slot.
///
/// Those probes lower as an ordinary variable load. When the kill dropped the name's type fact
/// outright, that load minted a `Mixed` slot and read uninitialized frame storage as a pointer:
/// this fixture (and `array_basics::test_unset_multiple_variables`) segfaulted. The kill now
/// leaves the name typed `Void`, which is the state a never-assigned name already has.
#[test]
fn test_probes_after_unset_see_an_unbound_name() {
    let out = compile_and_run(
        r#"<?php
$a = "s" . $argc;
$b = $argc;
unset($a, $b);
echo isset($a) ? "set" : "unset";
echo empty($b) ? "|empty" : "|full";
echo "|", $a ?? "dflt";"#,
    );
    assert_eq!(out, "unset|empty|dflt");
}

/// Two kills of the same name in one body each abandon their own slot.
#[test]
fn test_repeated_kill_and_rebind_leaves_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(
        "<?php $a = \"x\" . $argc; unset($a); $a = \"y\" . $argc; unset($a); $a = 3; echo $a;",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "3");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The heap value the retyped binding allocates is owned by the FRESH slot alone.
///
/// Before the kill was lowered, `unset` null-stored into the existing `Int` slot and the
/// following string store widened that slot to `Mixed`. Every later store/release then went
/// through boxed storage the entry-typed slot never released, leaking three blocks per run
/// (`HEAP DEBUG: live_blocks=3`) while still printing the right answer — a silent leak, not a
/// wrong result, which is why the plain fixtures above pass either way.
#[test]
fn test_unset_then_retype_int_to_string_leaves_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(
        "<?php $a = $argc; unset($a); $a = \"ciao\" . $argc; echo strlen($a), \"|\", $a;",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "5|ciao1");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The owned heap string is released AT the kill, not leaked past the int rebind.
#[test]
fn test_unset_then_retype_string_to_int_leaves_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(
        "<?php $a = \"ciao\" . $argc; unset($a); $a = 7; echo $a;",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "7");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// An array binding killed by `unset` releases its table before the string rebind.
#[test]
fn test_unset_then_retype_array_to_string_leaves_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(
        "<?php $a = [1, $argc]; unset($a); $a = \"str\" . $argc; echo $a;",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "str1");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// A `string`-typed READ above the kill still answers correctly.
///
/// Ending a binding leaves the abandoned slot at its OWN storage type and zeroes it in place
/// (`Op::ZeroLocalSlot`), so a `Str` load lowered ABOVE the kill still reads `Str` storage. When
/// the kill nulled through the ordinary overwrite path at `PhpType::Void` instead, the slot
/// widened to `Mixed` frame-wide and every such read became an unreleased
/// `__rt_mixed_cast_string` detach — one leaked block per EXECUTED read.
#[test]
fn test_string_read_above_a_kill_still_answers_correctly() {
    let out = compile_and_run("<?php $a = \"n\" . $argc; $b = strlen($a); unset($a); $a = 5; echo $b, $a;");
    assert_eq!(out, "25");
}

/// Every `string` read ABOVE a retype is leak-free, however many of them execute.
///
/// The leak this pins was LINEAR in executed reads: three reads left three detached copies of
/// the string behind (`live_blocks=3`), because the abandon widened the slot to `Mixed` while
/// each read kept its `Str` IR type.
#[test]
fn test_string_reads_above_a_retype_leave_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function probe(int $n): int {
    $a = "x" . $n;
    $t = strlen($a) + strlen($a) + strlen($a);
    $a = 5;
    return $t + $a;
}
echo probe($argc);"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "11");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The same for the `unset` kill, which is where the widening arrived.
#[test]
fn test_string_reads_above_a_kill_leave_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function probe(int $n): int {
    $a = "x" . $n;
    $t = strlen($a) + strlen($a) + strlen($a);
    unset($a);
    $a = 5;
    return $t + $a;
}
echo probe($argc);"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "11");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// A LOOP of reads above a retype finishes instead of exhausting the heap.
///
/// One leaked copy per executed read makes the leak unbounded in a loop: this shape printed
/// `Fatal error: heap memory exhausted` where PHP prints the sum.
#[test]
fn test_a_loop_of_string_reads_above_a_retype_finishes() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function probe(int $n): int {
    $a = "x" . $n;
    $t = 0;
    for ($i = 0; $i < 200000; $i++) { $t += strlen($a); }
    $a = 5;
    return $t + $a;
}
echo probe($argc);"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "400005");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The same loop shape at TOP LEVEL, where the frame is `main`'s.
#[test]
fn test_a_loop_of_string_reads_above_a_top_level_retype_finishes() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$a = "x" . $argc;
$t = 0;
for ($i = 0; $i < 200000; $i++) { $t += strlen($a); }
$a = 5;
echo $t + $a;"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "400005");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// A 100KB string read above a retype leaks no COPY of it.
///
/// The leaked block was a full detached duplicate, not a 48-byte box: this shape leaked
/// 131,088 bytes on top of the string itself.
#[test]
fn test_a_large_string_read_above_a_retype_leaks_no_copy() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function probe(int $n): int {
    $a = str_repeat("x", 40000 + $n);
    $t = strlen($a);
    $a = 5;
    return $t + $a;
}
echo probe($argc);"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "40006");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The copy taken out of a local BEFORE it is retyped stays valid afterwards.
///
/// Direct pin for the use-after-free above: `$r` holds the same buffer as `$q`, and the retype's
/// release must not be an unconditional free.
#[test]
fn test_copy_taken_before_a_retype_survives_it() {
    let out = compile_and_run(
        r#"<?php
function probe(int $n): string {
    $q = "a" . $n;
    $r = $q;
    $q = 1;
    return $r . "|" . $q;
}
echo probe($argc);"#,
    );
    assert_eq!(out, "a1|1");
}

/// The same for the `unset` kill.
#[test]
fn test_copy_taken_before_a_kill_survives_it() {
    let out = compile_and_run(
        r#"<?php
function probe(int $n): string {
    $q = "a" . $n;
    $r = $q;
    unset($q);
    $q = 1;
    return $r . "|" . $q;
}
echo probe($argc);"#,
    );
    assert_eq!(out, "a1|1");
}

/// Killing a by-value PARAMETER binding does not over-release the caller's value.
///
/// The abandon releases the slot's occupant, so the frame has to OWN that occupant — which for a
/// parameter means the prologue's retain, and the prologue emits it only for a parameter slot the
/// frame writes. When the abandon stopped writing the slot through `StoreLocal`, that retain
/// disappeared while the release stayed: the caller's box was freed early, the allocator handed
/// the block straight back for the returned string, and the caller's own free poisoned it
/// (`grown3` came back as `\xa5` bytes under heap debug).
#[test]
fn test_kill_of_a_by_value_parameter_does_not_over_release_the_argument() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function probe($a, int $n): string {
    unset($a);
    $a = "grown" . $n;
    return $a;
}
echo probe(1, $argc);"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "grown1");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The same for the retype form, whose abandon is the same operation.
#[test]
fn test_retype_of_a_by_value_parameter_does_not_over_release_the_argument() {
    let out = compile_and_run_with_heap_debug(fixtures::RETYPE_BY_VALUE_PARAMETER);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "grown1");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The same kill/rebind inside a function body, where the frame is torn down on return.
#[test]
fn test_unset_then_retype_in_function_body_leaves_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function probe(int $n): string {
    $a = $n;
    unset($a);
    $a = "ciao" . $n;
    return $a;
}
echo probe($argc);"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "ciao1");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

// ---------------------------------------------------------------------------
// Implicit retype: an incompatible depth-0 reassignment re-binds the name to a
// FRESH slot, with no intervening `unset`.
// ---------------------------------------------------------------------------

/// Implicit retype: int local re-binds to a fresh string slot.
#[test]
fn test_implicit_retype_int_to_string() {
    let out = compile_and_run(fixtures::RETYPE_INT_TO_STRING);
    assert_eq!(out, "ciao");
}

/// Implicit retype: heap string local re-binds to a fresh int slot (old value released).
#[test]
fn test_implicit_retype_string_to_int() {
    let out = compile_and_run(fixtures::RETYPE_STRING_TO_INT);
    assert_eq!(out, "7");
}

/// The RHS of a retype assignment reads the OLD binding.
#[test]
fn test_retype_rhs_reads_old_value() {
    let out = compile_and_run(fixtures::RETYPE_RHS_READS_OLD_VALUE);
    assert_eq!(out, "n=1");
}

/// Retype after a loop that WROTE the old binding.
///
/// The accumulator is a string on purpose. An integer one (`$a = 0; … $a += $i;`)
/// no longer reaches the retype path: PHP integer arithmetic can promote to float, so
/// the compound assignment widens the slot and the later `"done"` store lands as an
/// ordinary compatible write instead of an incompatible one. The loop is not what does
/// it — probed without one, `$a = 0; $a += $argc; $a = "done";` is equally vacuous,
/// while `$a = "x"; $a .= "y"; $a = 7;` still retypes, concatenation having no
/// promotion to carry. The integer form still compiled and still printed the right
/// answer, which is precisely the vacuity that
/// `test_every_lowering_fixture_takes_the_retype_path` exists to catch; that guard is
/// what flagged this fixture, and it holds the same source string.
#[test]
fn test_retype_after_loop() {
    let out = compile_and_run(fixtures::RETYPE_AFTER_LOOP);
    assert_eq!(out, "7");
}

/// A by-value closure capture keeps the old value across a later retype.
#[test]
fn test_closure_capture_before_retype() {
    let out = compile_and_run(fixtures::RETYPE_CAPTURE_BEFORE_RETYPE);
    assert_eq!(out, "1x");
}

/// Fully-constant retype (AST folding may pre-resolve it — output must match either way).
#[test]
fn test_constant_retype() {
    let out = compile_and_run(fixtures::RETYPE_CONSTANT_RETYPE);
    assert_eq!(out, "ciao");
}

/// Conditional unset then depth-0 retype: the fresh slot is written on both paths and
/// the old heap value is released exactly once whichever path ran (release must be
/// null-tolerant — the unset path may have nulled the old slot already).
#[test]
fn test_retype_after_conditional_unset_of_heap_local() {
    let argvs: &[&[&str]] = &[&[], &["unset"]];
    let outputs = compile_and_run_with_heap_debug_per_argv(
        fixtures::RETYPE_AFTER_CONDITIONAL_UNSET,
        argvs,
    );
    for (out, args) in outputs.into_iter().zip(argvs) {
        assert!(out.success, "program failed for {args:?}: {}", out.stderr);
        assert_eq!(out.stdout, "7", "arguments: {args:?}");
        assert!(
            out.stderr.contains("HEAP DEBUG: leak summary: clean"),
            "expected a clean heap for {args:?}, got: {}", out.stderr,
        );
    }
}

/// The compound-assignment shape (`$x .= "a"`), which the parser lowers into
/// `StmtKind::Assign { value: BinaryOp }` and which is therefore retype-eligible.
///
/// This is the shape where "lower the RHS BEFORE abandoning the old slot" is not an
/// optimization but the whole meaning of the statement: the concatenation's left operand IS
/// the old binding.
#[test]
fn test_compound_assign_retype_reads_the_old_binding() {
    let out = compile_and_run(fixtures::RETYPE_COMPOUND_ASSIGN_RETYPE);
    assert_eq!(out, "1a");
}

/// The same compound shape with heap accounting: the concatenation's result is owned by the
/// fresh string slot, and the abandoned int slot holds nothing to free.
#[test]
fn test_compound_assign_retype_leaves_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(fixtures::RETYPE_COMPOUND_ASSIGN_RETYPE);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1a");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// A `string` local that is a `++` target, retyped to `int`, then incremented again.
///
/// `CheckResult::string_incdec_locals` is keyed by (scope, name) with no binding identity, so
/// the entry the FIRST binding needs is still present at the retyped one. This pins that the
/// int binding increments as an int (`5` -> `6`) while the string binding still increments as
/// PHP's string increment (`"a1"` -> `"a2"`).
#[test]
fn test_string_incdec_local_retyped_to_int_still_increments_as_int() {
    let out = compile_and_run("<?php $s = \"a\" . $argc; $s++; echo $s; $s = 5; $s++; echo $s;");
    assert_eq!(out, "a26");
}

/// The same shape with heap accounting: the boxed string-incdec storage of the first binding is
/// released at the retype, not carried into (or leaked past) the fresh int slot.
#[test]
fn test_string_incdec_local_retyped_to_int_leaves_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(
        "<?php $s = \"a\" . $argc; $s++; echo $s; $s = 5; $s++; echo $s;",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "a26");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The retyped-away heap string is released at the retype, not leaked past the int rebind.
#[test]
fn test_implicit_retype_string_to_int_leaves_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(fixtures::RETYPE_STRING_TO_INT);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "7");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The heap string the retyped binding allocates is owned by the FRESH slot alone.
#[test]
fn test_implicit_retype_int_to_string_leaves_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(fixtures::RETYPE_INT_TO_HEAP_STRING);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "5|ciao1");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// A retyped ARRAY binding releases its table before the string rebind.
#[test]
fn test_implicit_retype_array_to_string_leaves_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(fixtures::RETYPE_ARRAY_TO_STRING);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "str1");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The RHS reads the old heap binding and the retype still answers correctly.
///
/// This fixture asserts the value; heap cleanliness for the same read-before-retype shape
/// is covered by `pinned_fixed_issues::test_issue_789_retype_reading_the_old_string_leaves_a_clean_heap`.
#[test]
fn test_retype_rhs_reads_the_old_heap_value() {
    let out = compile_and_run(fixtures::RETYPE_RHS_READS_OLD_HEAP_VALUE);
    assert_eq!(out, "2");
}

/// The retype's NEW value still holds the OLD value: the release must not free storage the
/// fresh binding now owns.
///
/// `$a = [$a]` retypes `string` to `array<string>` while the array element is the very string the
/// old slot holds. A release ordered before the array literal takes its own reference would be a
/// use-after-free. This fixture asserts the value; the corresponding clean-heap regression is
/// `pinned_fixed_issues::test_issue_789_retype_wrapping_the_old_string_leaves_a_clean_heap`.
#[test]
fn test_retype_whose_new_value_contains_the_old_one() {
    let out = compile_and_run(fixtures::RETYPE_NEW_VALUE_CONTAINS_OLD);
    assert_eq!(out, "s1");
}

/// Retyping an OBJECT-typed binding releases the instance (and runs its destructor) instead of
/// stranding it in the abandoned slot.
#[test]
fn test_implicit_retype_object_to_string_leaves_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(fixtures::RETYPE_OBJECT_TO_STRING);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1|bye|gone1");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The same retype inside a function body, where the frame is torn down on return.
#[test]
fn test_implicit_retype_in_function_body_leaves_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(fixtures::RETYPE_IN_FUNCTION_BODY);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "ciao1");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// Abandoned OBJECT and ARRAY slots inside a function body, where the frame epilogue — not
/// program exit — is what cleans the frame up.
///
/// The nulled slot keeps its concrete `Box` / `array<int>` storage type, so the epilogue emits
/// refcounted cleanup for it and reads back whatever the retype stored. Both retypes also have to
/// release exactly once: the destructor prints, and it prints BEFORE the new value is echoed.
#[test]
fn test_retyped_object_and_array_slots_survive_the_frame_epilogue() {
    let out = compile_and_run_with_heap_debug(fixtures::RETYPE_OBJECT_AND_ARRAY_EPILOGUE);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1|1|bye|s1t1");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

// ---------------------------------------------------------------------------
// The retype TYPE MATRIX: shapes beyond the int/string pair the earlier fixtures
// cover. Probed individually before pinning (see the doc comment on each).
// ---------------------------------------------------------------------------

/// `float` and `int` are NOT an incompatible retype pair: probed via `--check`, both directions
/// compile with no warning at all, in EITHER mode (`merged_assignment_type` puts `Int`, `Bool`,
/// `False` and `Float` in one merge-compatible cluster, so `merge_local_assignment_type` never
/// even reaches the "changes type" branch for them). The slot still takes the SECOND assignment's
/// concrete representation, not a boxed union of both.
#[test]
fn test_float_and_int_retype_merges_without_a_warning() {
    let float_then_int = "<?php $a = 1.5 + $argc; $a = $argc; var_dump($a);";
    let warnings = check_files_diagnostics(&[("main.php", float_then_int)], "main.php", false)
        .expect("float-then-int must type-check");
    assert_eq!(warnings, Vec::<String>::new(), "no retype warning for a float-to-int merge");
    let out = compile_and_run(float_then_int);
    assert_eq!(out, "int(1)\n");

    let int_then_float = "<?php $a = $argc; $a = 1.5 + $argc; var_dump($a);";
    let warnings = check_files_diagnostics(&[("main.php", int_then_float)], "main.php", false)
        .expect("int-then-float must type-check");
    assert_eq!(warnings, Vec::<String>::new(), "no retype warning for an int-to-float merge");
    let out = compile_and_run(int_then_float);
    assert_eq!(out, "float(2.5)\n");
}

/// `bool` merges into the same cluster as `int`/`float`: neither direction warns, matching
/// `test_float_and_int_retype_merges_without_a_warning` above.
#[test]
fn test_bool_and_int_retype_merges_without_a_warning() {
    let int_then_bool = "<?php $a = $argc; $a = $argc > 0; var_dump($a);";
    let warnings = check_files_diagnostics(&[("main.php", int_then_bool)], "main.php", false)
        .expect("int-then-bool must type-check");
    assert_eq!(warnings, Vec::<String>::new(), "no retype warning for an int-to-bool merge");
    let out = compile_and_run(int_then_bool);
    assert_eq!(out, "bool(true)\n");

    let bool_then_int = "<?php $a = $argc > 0; $a = $argc; var_dump($a);";
    let warnings = check_files_diagnostics(&[("main.php", bool_then_int)], "main.php", false)
        .expect("bool-then-int must type-check");
    assert_eq!(warnings, Vec::<String>::new(), "no retype warning for a bool-to-int merge");
    let out = compile_and_run(bool_then_int);
    assert_eq!(out, "int(1)\n");
}

/// A `null`-typed binding is a WIDENING merge too, not the incompatible-retype shape, in both
/// directions, but not by merging "into whatever the other side is" symmetrically.
/// `merged_assignment_type` has two distinct `Void` arms: when the EXISTING binding is `null` (a
/// bare `null`'s inferred `Void`), the merge takes the NEW value's type, so `$a = null; $a =
/// $argc;` leaves `$a` checked as `int` going forward. When the value being ASSIGNED is `null`
/// instead, the merge keeps the EXISTING type: `$c = $argc; $c = null;` leaves `$c` checked as
/// `int` still; only the RUNTIME value is null, which is why the fixture below asserts
/// `is_null($c)` rather than a type. Either way no warning fires and the checker accepts it
/// mode-independently (probed under `--strict-locals` too).
///
/// The middle case (`null` then a heap string) asserts value and checker behavior here.
/// The old boxed-detach leak is fixed; repeated reads with a clean heap are covered by
/// `pinned_fixed_issues::test_issue_789_null_then_string_reads_leave_a_clean_heap`.
#[test]
fn test_null_involved_retype_is_a_widening_merge_not_a_retype() {
    let null_then_int = "<?php $a = null; $a = $argc; echo $a;";
    let warnings = check_files_diagnostics(&[("main.php", null_then_int)], "main.php", false)
        .expect("null-then-int must type-check");
    assert_eq!(warnings, Vec::<String>::new(), "no retype warning for a null-to-int merge");
    assert_eq!(compile_and_run(null_then_int), "1");

    let null_then_string = "<?php $b = null; $b = \"s\" . $argc; echo $b;";
    let warnings = check_files_diagnostics(&[("main.php", null_then_string)], "main.php", false)
        .expect("null-then-string must type-check");
    assert_eq!(warnings, Vec::<String>::new(), "no retype warning for a null-to-string merge");
    assert_eq!(compile_and_run(null_then_string), "s1");

    let int_then_null = "<?php $c = $argc; $c = null; echo is_null($c) ? \"null\" : \"not-null\";";
    let warnings = check_files_diagnostics(&[("main.php", int_then_null)], "main.php", false)
        .expect("int-then-null must type-check");
    assert_eq!(warnings, Vec::<String>::new(), "no retype warning for an int-to-null merge");
    assert_eq!(compile_and_run(int_then_null), "null");
}

/// The fresh-slot-refcounted DIRECTION of the object retype: a scalar binding retyped to an
/// object allocates a fresh instance rather than releasing one (the mirror of
/// `test_implicit_retype_object_to_string_leaves_a_clean_heap`, which retypes AWAY from an
/// object). Warns like any other incompatible retype and is `--strict-locals`-rejected.
#[test]
fn test_scalar_to_object_retype_allocates_a_fresh_instance() {
    const SOURCE: &str = fixtures::RETYPE_SCALAR_TO_OBJECT;

    let warnings = check_files_diagnostics(&[("main.php", SOURCE)], "main.php", false)
        .expect("the scalar-to-object fixture must type-check");
    assert_eq!(
        warnings,
        vec![
            "$x changes type from int to Box; the previous value is discarded (compile with --strict-locals to make this an error)".to_string(),
        ],
    );
    let error = check_files_diagnostics(&[("main.php", SOURCE)], "main.php", true)
        .expect_err("--strict-locals must reject the scalar-to-object retype");
    assert!(
        error.contains("cannot reassign $x from int to Box"),
        "expected the strict rejection, got: {error}"
    );

    let out = compile_and_run_with_heap_debug(SOURCE);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1|1bye|");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// A post-unset rebind to an ARRAY: the kill path (not the retype path), so no warning — and the
/// fresh array is owned once.
#[test]
fn test_unset_then_rebind_to_array_leaves_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(
        "<?php $x = $argc; unset($x); $x = [1, $argc]; echo $x[0], \"|\", $x[1];",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1|1");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// A post-unset rebind to an OBJECT: same kill path, and the fresh instance is released exactly
/// once (the destructor fires) with no warning.
#[test]
fn test_unset_then_rebind_to_object_leaves_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Box {
    public int $v;
    public function __construct(int $v) { $this->v = $v; }
    public function __destruct() { echo "bye|"; }
}
$x = $argc;
unset($x);
$x = new Box($argc);
echo $x->v, "|";"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1|bye|");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

// ---------------------------------------------------------------------------
// `--ir-opt=off` runs of the core shapes, through the real CLI
// (`compile_cli_file_and_run_with_flags`). The EIR optimizer never runs above
// the checker, so these are not expected to catch a NEW class of bug — they
// pin that the unoptimized lowering path answers the same as the optimized one
// the fixtures above already cover.
// ---------------------------------------------------------------------------

/// The `unset` kill, unoptimized.
#[test]
fn test_unset_then_retype_int_to_string_with_ir_opt_off() {
    let out = compile_cli_file_and_run_with_flags(
        "<?php $a = $argc; unset($a); $a = \"ciao\"; echo $a;",
        &["--ir-opt=off"],
    );
    assert_eq!(out, "ciao");
}

/// The straight-line retype, unoptimized.
#[test]
fn test_implicit_retype_int_to_string_with_ir_opt_off() {
    let out = compile_cli_file_and_run_with_flags(
        fixtures::RETYPE_INT_TO_STRING,
        &["--ir-opt=off"],
    );
    assert_eq!(out, "ciao");
}

/// Both branch-divergent mixed-storage arms execute with EIR optimization disabled.
#[test]
fn test_marked_local_across_branches_with_ir_opt_off() {
    let out = compile_cli_file_and_run_with_flags_per_argv(
        "<?php if ($argc > 5) { $a = 1; } else { $a = \"s\" . $argc; } echo $a;",
        &["--ir-opt=off"],
        &[&[], &["a", "b", "c", "d", "e"]],
    );
    assert_eq!(out, ["s1", "1"]);
}

// ---------------------------------------------------------------------------
// Tail-sinking duplicates the straight-line tail of an `if`/`switch`/`try` into
// EVERY branch (`optimize::control::dce`, which runs AFTER type checking). The
// copies share their spans, so one checker decision is consumed once per copy.
// The decision must stay attached to ONE syntactic site.
// ---------------------------------------------------------------------------

/// A retype below an `if` survives the tail being sunk into both branches.
///
/// Measured before the fix: `EIR backend error: unsupported EIR backend feature: local load from
/// PHP type Int as Str`. The `if.then` copy of the tail re-bound `$q` to a fresh slot, and because
/// the abandon mutates the binding maps permanently, the `if.else` copy lowered its `echo $q` —
/// which is ABOVE the retype in source — against that fresh slot.
#[test]
fn test_retype_below_an_if_survives_tail_sinking() {
    let out = compile_and_run(fixtures::RETYPE_IF_TAIL_SINKING);
    assert_eq!(out, "a1|1");
}

/// The same shape with TWO retypes, which compiled but printed the wrong answer.
///
/// Measured before the fix: `|s` instead of `a1|s` — the `echo $q` above the retypes read a slot
/// no copy had written yet, so the old binding's value vanished silently.
#[test]
fn test_two_retypes_below_an_if_survive_tail_sinking() {
    let out = compile_and_run(fixtures::RETYPE_TWO_RETYPE_TAIL_SINKING);
    assert_eq!(out, "a1|s");
}

/// The `unset` kill has the same shape, so the hazard predates the retype hook.
#[test]
fn test_unset_kill_below_an_if_survives_tail_sinking() {
    let out = compile_and_run(
        "<?php $q = \"a\" . $argc; if ($argc > 5) { echo \"x\"; } echo $q; unset($q); $q = 5; echo \"|\", $q;",
    );
    assert_eq!(out, "a1|5");
}

/// An `if`/`else` sinks the tail into both written arms.
#[test]
fn test_retype_below_an_if_else_survives_tail_sinking() {
    let out = compile_and_run(fixtures::RETYPE_IF_ELSE_TAIL_SINKING);
    assert_eq!(out, "ya1|1");
}

/// `switch` is tail-sunk too, into every case body.
#[test]
fn test_retype_below_a_switch_survives_tail_sinking() {
    let out = compile_and_run(fixtures::RETYPE_SWITCH_TAIL_SINKING);
    assert_eq!(out, "ya1|1");
}

/// `try` is in the same tail-sinking set.
#[test]
fn test_retype_below_a_try_survives_tail_sinking() {
    let out = compile_and_run(fixtures::RETYPE_TRY_TAIL_SINKING);
    assert_eq!(out, "ta1|1");
}

/// A boxed-MIXED local (branch-divergent int/string) stays live across a `try` that actually
/// throws and is caught, and reads correctly after the `catch`.
///
/// Nothing about unwinding is special-cased for mixed storage — the box is just a heap cell the
/// local's slot points at, and unwinding through the `try` neither touches it nor needs to. The
/// heap-debug run is the load-bearing half: it proves the box's ownership survives the unwind path
/// with no leak and no double free, which stdout alone cannot show.
#[test]
fn test_mixed_local_survives_a_thrown_and_caught_exception() {
    const SOURCE: &str = "<?php if ($argc > 5) { $a = 1; } else { $a = \"s\" . $argc; } try { throw new Exception(\"boom\"); } catch (Exception $e) { echo \"c|\"; } echo $a;";

    let warnings = check_files_diagnostics(&[("main.php", SOURCE)], "main.php", false)
        .expect("the mixed-through-try fixture must type-check");
    assert_eq!(
        warnings,
        vec![
            "$a is assigned incompatible types (int and string); it is compiled as boxed mixed storage (compile with --strict-locals to make this an error)".to_string(),
        ],
    );

    let out = compile_and_run_with_heap_debug(SOURCE);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "c|s1");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The straight-line-retype counterpart of the fixture above: a heap value PENDING
/// retype-release is live in a CALLEE frame when the RHS of the retype itself throws, and the
/// unwind crosses into the caller's `try`.
///
/// `error_tests::type_system::test_retype_inside_try_with_throwing_rhs_stays_the_depth_gated_error`
/// pins the shape the brief asked for literally (`try { $s = throws(); }`) as a rejection, because
/// `try` raises conditional depth and the retype there never reaches lowering. But putting the
/// depth-0 retype in a CALLEE and the `try` in the CALLER reaches a shape that DOES compile: the
/// unwind crosses a frame whose slot still owns the pre-retype `"heap" . $n` string when the RHS
/// call throws, before the retype's release/store pair ever runs. That is exactly the ownership
/// risk item 3 exists to cover, so it is pinned here rather than left to the rejection alone.
#[test]
fn test_retype_whose_throwing_rhs_unwinds_out_of_the_callee_frame() {
    const SOURCE: &str = "<?php\nfunction mightThrow(int $n): int { if ($n === 1) { throw new Exception(\"boom\"); } return $n; }\nfunction inner(int $n): int {\n    $s = \"heap\" . $n;\n    $s = mightThrow($n);\n    return $s;\n}\ntry { echo inner($argc); } catch (Exception $e) { echo \"caught|\"; }\necho \"done\";";

    let warnings = check_files_diagnostics(&[("main.php", SOURCE)], "main.php", false)
        .expect("the callee-retype/caller-catch fixture must type-check");
    assert_eq!(
        warnings,
        vec![
            "$s changes type from string to int; the previous value is discarded (compile with --strict-locals to make this an error)".to_string(),
        ],
    );

    let out = compile_and_run_with_heap_debug(SOURCE);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "caught|done");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The heap shape: the string the RE-BOUND binding allocates is owned once, however many copies
/// of the retype the optimizer made.
///
/// The local read above the retype is an `int` to isolate ownership of the new string.
/// String reads above a retype are also leak-free, as pinned separately by
/// `test_string_reads_above_a_retype_leave_a_clean_heap`.
#[test]
fn test_retype_below_an_if_leaves_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(fixtures::RETYPE_SCALAR_TAIL_SINKING);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1|s1");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The `unset` kill variant, likewise allocated and freed exactly once.
#[test]
fn test_unset_kill_below_an_if_leaves_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(
        "<?php $n = $argc; if ($argc > 5) { echo \"x\"; } echo $n; unset($n); $n = \"s\" . $argc; echo \"|\", $n;",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1|s1");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// A heap binding retyped below an `if` with NO read above it: nothing masks the accounting, so
/// the abandoned string is released exactly once whatever the optimizer duplicated.
#[test]
fn test_retype_of_a_heap_local_below_an_if_leaves_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(fixtures::RETYPE_WITHOUT_PRIOR_READ);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "|1");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The same shape inside a function body, where the frame epilogue also has to agree, and where
/// a COPY of the string outlives the retype.
#[test]
fn test_retype_below_an_if_in_a_function_answers_correctly() {
    let out = compile_and_run(fixtures::RETYPE_COPY_ACROSS_TAIL_SINKING);
    assert_eq!(out, "a1|1");
}

/// Equal coordinates in different physical files keep their local-binding decisions separate.
/// The local names differ here as well, so this guards the basic cross-file case.
#[test]
fn test_retype_does_not_reach_a_same_position_assignment_in_another_file() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nrequire 'lib.php';\n$x = 1;\n$x = \"s\";\necho \"|\", $x;\n",
            ),
            (
                "lib.php",
                "<?php\n$w = \"a\" . $argc;\nif ($argc > 5) {\n$w = \"b\" . $argc;\n}\necho $w;\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "a1|s");
}

/// Equal local names and coordinates in separate files use separate source identities.
#[test]
fn test_same_name_same_position_in_different_files_keeps_bindings_distinct() {
    let out = compile_and_run_files(
        &[
            ("main.php", "<?php\nrequire 'lib.php';\necho \"|\";\n$q = 5;\necho $q;\n"),
            ("lib.php", "<?php\n$q = \"a\" . $argc;\nif ($argc > 5) {\n$q = \"b\" . $argc;\n}\necho $q;\n"),
        ],
        "main.php",
    );
    assert_eq!(out, "a1|5");
}

/// Reference-detach decisions remain local to their physical source file.
#[test]
fn test_reference_detach_same_name_same_position_in_different_files_keeps_bindings_distinct() {
    let out = compile_and_run_files(
        &[
            ("main.php", "<?php\nrequire 'lib.php';\n$text = 'main' . $argc;\n$read = function() use (&$text): string { return $text; };\nunset($text);\necho $read();\n"),
            ("lib.php", "<?php\n$text = 'lib' . $argc;\n$read = function() use (&$text): string { return $text; };\necho $read();\nunset($text);\n"),
        ],
        "main.php",
    );
    assert_eq!(out, "lib1main1");
}

/// A later include's function-local detach does not collide with a root-file closure binding.
#[test]
fn test_reference_detach_in_included_function_keeps_its_source_identity() {
    let error = compile_files_error_message(
        &[
            ("main.php", "<?php\nrequire 'lib.php';\n$text = 'main' . $argc;\n$read = function() use (&$text): string { return $text; };\nunset($text);\nprobeDetachCollision($argc);\necho $read();\n"),
            ("lib.php", "<?php\nfunction probeDetachCollision(int $seed): void {\nstring $text = 'lib' . $seed;\n$read = function() use (&$text): string { return $text; };\nunset($text);\necho $read();\n}\n"),
        ],
        "main.php",
    );
    assert!(error.is_none(), "different physical sources must not share a detach key: {error:?}");
}

/// Same-name mixed-storage decisions at equal coordinates in different files remain independent.
#[test]
fn test_mixed_storage_decisions_in_different_files_are_not_stripped() {
    let outputs = compile_and_run_files_per_argv(
        &[
            ("main.php", "<?php\nrequire 'lib.php';\n\n$a = 42;\necho \"|\";\n$a = 99;\necho $a;\n"),
            ("lib.php", "<?php\nfunction f($n) {\n    if ($n > 1) {\n$a = 42;\n    } else {\n$a = \"hello\";\n    }\n    echo strlen($a), \"|\";\n}\nf($argc);\n"),
        ],
        "main.php",
        &[&[], &["int"]],
    );
    assert_eq!(outputs, ["5||99", "2||99"]);
}

/// A partial same-coordinate match across files cannot retire another source's mixed-storage key.
#[test]
fn test_partial_mixed_storage_decisions_in_different_files_stay_independent() {
    let outputs = compile_and_run_files_per_argv(
        &[
            ("main.php", "<?php\nrequire 'lib.php';\n\n$a = 5;\necho $a, \"|\";\n"),
            ("lib.php", "<?php\nfunction f($n) {\n    $q = 2;\n$a = 123456789;\n    for ($i = 1; $i < $n; $i++) {\n$a = \"s\";\n    }\n    var_dump($a);\n    return $q;\n}\nf($argc);\n"),
        ],
        "main.php",
        &[&[], &["loop"]],
    );
    assert_eq!(outputs, ["int(123456789)\n5|", "string(1) \"s\"\n5|"]);
}

/// Compatible rebinds in two source files keep their own binding decisions and still compile.
#[test]
fn test_stripped_retype_decision_still_compiles_and_runs() {
    let out = compile_and_run_files(
        &[
            ("main.php", "<?php\nrequire 'lib.php';\n$q = 2;\necho \"|\", $q;\n"),
            ("lib.php", "<?php\n$q = \"a\" . $argc;\n$q = 5;\necho $q;\n"),
        ],
        "main.php",
    );
    assert_eq!(out, "5|2");
}

/// Equal coordinates in the root file and an included trait remain distinct source locations.
/// A span now carries the physical source identity, so the trait method's `$q` must not be
/// mistaken for a second node at the top-level assignment's span.
#[test]
fn test_same_coordinates_included_trait_body_do_not_collide_with_main() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nrequire 'lib.php';\n$q = \"a\" . $argc;\n$q = 5;\necho \"|\", $q;\n",
            ),
            (
                "lib.php",
                "<?php\ntrait T {\npublic function go(int $n): string {\n$q = \"b\" . $n;\nreturn $q;\n}\n}\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "|5");
}

/// Equal coordinates in an included enum method and the root file stay distinct.
#[test]
fn test_same_coordinates_included_enum_method_do_not_collide_with_main() {
    let out = compile_and_run_files(
        &[
            ("main.php", "<?php\nrequire 'lib.php';\n$q = \"a\" . $argc;\n$q = 5;\necho \"|\", $q;\n"),
            ("lib.php", "<?php\nenum E: int {\npublic function go(int $n): string {\n$q = \"b\" . $n;\nreturn $q;\n}\ncase A = 1;\n}\n"),
        ],
        "main.php",
    );
    assert_eq!(out, "|5");
}

/// Repeated inclusion instances receive distinct source identities and retain both executions.
#[test]
fn test_double_require_of_a_retyping_file_keeps_each_instance_distinct() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nrequire 'lib.php';\nrequire 'lib.php';\n",
            ),
            (
                "lib.php",
                "<?php\n$q = \"a\" . $argc;\n$q = 5;\necho \"|\", $q;\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "|5|5");
}

/// A single require executes the same retyping file once and retains its output.
#[test]
fn test_single_require_of_a_retyping_file_still_compiles() {
    let out = compile_and_run_files(
        &[
            ("main.php", "<?php\nrequire 'lib.php';\n"),
            (
                "lib.php",
                "<?php\n$q = \"a\" . $argc;\n$q = 5;\necho \"|\", $q;\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "|5");
}

/// Control: the SAME two files with the library's assignment moved one column right compile and
/// run correctly, so the test above pins the ambiguity and not the two-file shape itself.
#[test]
fn test_same_name_different_column_across_files_still_compiles() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nrequire 'lib.php';\necho \"|\";\n$q = 5;\necho $q;\n",
            ),
            (
                "lib.php",
                "<?php\n$q = \"a\" . $argc;\nif ($argc > 5) {\n    $q = \"b\" . $argc;\n}\necho $q;\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "a1|5");
}

/// Control: the same position but a DIFFERENT local name is unambiguous and compiles.
#[test]
fn test_different_name_same_position_across_files_still_compiles() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nrequire 'lib.php';\necho \"|\";\n$q = 5;\necho $q;\n",
            ),
            (
                "lib.php",
                "<?php\n$w = \"a\" . $argc;\nif ($argc > 5) {\n$w = \"b\" . $argc;\n}\necho $w;\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "a1|5");
}

/// `unset` must not end a TOP-LEVEL binding whose storage another body reaches with `global`.
///
/// PHP 8.4 prints `5`: the `unset` drops `$GLOBALS['a']`, `w()`'s `global $a` recreates it and
/// stores 5, and the top-level `echo` reads it back. `Checker::active_globals` is per-body and
/// EMPTY at top level, so the kill was accepted and the `echo` became `Undefined variable: $a` —
/// a program that compiled before this feature existed. The checker now consults the same
/// program-wide `global` set lowering already used to refuse abandoning the slot.
#[test]
fn test_unset_of_a_program_wide_global_name_keeps_the_binding() {
    let out = compile_and_run(
        "<?php function w() { global $a; $a = 5; } $a = 1; unset($a); w(); echo $a;",
    );
    assert_eq!(out, "5");
}

/// Control: the RETYPE of the same program-global name keeps working, printing PHP's `5`. Lowering
/// refuses to abandon the slot, so the site falls back to the widening path it used before retypes
/// were lowered — which is why the veto covers the kill alone.
#[test]
fn test_retype_of_a_program_wide_global_name_still_runs() {
    let out = compile_and_run(fixtures::RETYPE_GLOBAL_AFTER_RETYPE);
    assert_eq!(out, "5");
}

/// A marked local assigned inside a branch a type guard narrowed still lowers through its one boxed
/// slot, and prints what PHP prints.
///
/// The mark is what makes the local's frame storage boxed `Mixed`; flow narrowing used to pull the
/// name back out of `Mixed` in the guarded branch, and the assignment there became a hard
/// `cannot reassign $a from int to string` in BOTH modes. With the mark authoritative on every
/// assignment path, the guarded store is boxed like every other store of the name.
/// The bare run leaves the string unchanged; one argument executes the guarded string store.
#[test]
fn test_marked_local_assigned_inside_a_type_guarded_branch() {
    let out = compile_and_run_per_argv(
        "<?php if ($argc > 1) { $a = 1; } else { $a = \"s\"; } if (is_int($a)) { $a = \"z\"; } echo $a;",
        &[&[], &["x"]],
    );
    assert_eq!(out, ["s", "z"]);
}

/// READING a marked local inside a type-guarded branch answers correctly on both arms.
///
/// The checker narrows the marked name to `Str`/`Int` inside the guard while its slot is boxed
/// `Mixed`. Nothing misloads, and the reason is structural: `load_local` types every read from the
/// LOWERING's own `local_types` — which every marked store set to `Mixed` — and no lowering path
/// narrows on a type guard, so the guard's narrowing becomes an unbox APPLIED TO THE LOADED VALUE
/// rather than a differently-shaped load. This fixture pins the answers on both sides of the guard
/// and through a checked builtin that would reject a mis-typed operand.
#[test]
fn test_narrowed_reads_of_a_marked_local_answer_on_both_arms() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function probe(int $n): void {
    if ($n > 1) { $a = "hi" . $n; } else { $a = 42; }
    if (is_string($a)) { echo "s:", strlen($a), ":", strtoupper($a), "|"; }
    if (is_int($a)) { echo "i:", $a + 1, "|"; }
    var_dump($a);
}
probe($argc);
probe($argc + 1);"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "i:43|int(42)\ns:3:HI2|string(3) \"hi2\"\n"
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The same fixture must not leak: the guarded store goes through the boxed slot the mark declared,
/// not through a fresh one. Both the guarded store and the untouched string arm execute.
#[test]
fn test_marked_local_assigned_inside_a_type_guarded_branch_leaves_a_clean_heap() {
    let runs = compile_and_run_with_heap_debug_per_argv(
        "<?php if ($argc > 1) { $a = 1; } else { $a = \"s\" . $argc; } if (is_int($a)) { $a = \"z\"; } echo $a;",
        &[&[], &["x"]],
    );
    assert_eq!(runs.len(), 2);
    for (out, expected) in runs.iter().zip(["s1", "z"]) {
        assert!(out.success, "program failed: {}", out.stderr);
        assert_eq!(out.stdout, expected);
        assert!(
            out.stderr.contains("HEAP DEBUG: leak summary: clean"),
            "expected a clean heap, got: {}",
            out.stderr
        );
    }
}

/// The three by-VALUE capture shapes the replay used to get wrong, each printing what PHP prints.
///
/// A pre-bound name is replayed from the type it ARRIVES with and never through the depth-0 retype
/// arm, because a capture has no binding depth this body recorded and `local_binding_is_killable`
/// refuses it. `$m = 1; $m = "s";` (two depth-0 stores) and `$m = null;` first (an unseeded replay
/// starts at `Void`, which absorbs the later `string`) both went unmarked and hard-errored in
/// PERMISSIVE mode. The guarded one is the opposite error: a region over a pre-bound name's FIRST
/// in-body store IS transparent — the guard has a binding to narrow — so the seeded replay clears
/// it and no WARNING is emitted. It is still MARKED: the unseeded replay finds its own conflict and
/// the capture slot gets its boxed storage (the closure body carries the marked pattern, a
/// `Heap(Mixed)` load and release before each store). Silent, not unmarked — the two are different
/// answers, and only the diagnostic is withheld.
#[test]
fn test_capture_replay_shapes_run_php_identically() {
    assert_eq!(
        compile_and_run(
            "<?php\n$m = 1;\n$f = function (int $n) use ($m) { $m = 1; $m = \"s\"; return $m; };\nvar_dump($f(2));"
        ),
        "string(1) \"s\"\n"
    );
    assert_eq!(
        compile_and_run(
            "<?php\n$m = 1;\n$f = function (int $n) use ($m) { $m = null; if ($n > 1) { $m = \"s\"; } return $m; };\nvar_dump($f(2));"
        ),
        "string(1) \"s\"\n"
    );
    assert_eq!(
        compile_and_run(
            "<?php\n$m = 1;\n$f = function (int $n) use ($m) { if (is_string($m)) { $m = \"x\"; } if ($n > 1) { $m = 2; } return $m; };\nvar_dump($f(2));"
        ),
        "int(2)\n"
    );
}

/// The seeded replay's marks box real storage, so the capture slot still releases cleanly.
///
/// The capture arrives holding an owned heap string and the body stores `null` and then an `int`
/// through it — a conflict only the SEEDED replay sees, since an unseeded one starts at `Void` and
/// absorbs both. PHP 8.4 prints `int(7)`.
#[test]
fn test_a_seeded_capture_mark_leaves_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(
        "<?php\n$m = \"k\" . $argc;\n$f = function (int $n) use ($m) { $m = null; if ($n > 1) { $m = 7; } return $m; };\nvar_dump($f(2));",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "int(7)\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// A capture whose INCOMING type rejects the body's stores is marked OUT LOUD, and the boxed slot
/// it gets still releases cleanly.
///
/// The enclosing `$m` is `int` here, so `--strict-locals` really does reject the closure body and
/// the warning's advice is true. What must not change is the storage: the mark and its store sites
/// are recorded whether or not the warning is emitted, so the capture slot is boxed and its
/// previous occupant released exactly as in the silent case. PHP 8.4 prints `string(1) "s"`.
#[test]
fn test_a_warned_capture_mark_still_boxes_and_releases() {
    let out = compile_and_run_with_heap_debug(
        "<?php\n$m = \"k\" . $argc;\n$f = function (int $n) use ($m) { $m = \"j\" . $n; if ($n > 1) { $m = 7; } return $m; };\nvar_dump($f(2));",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "int(7)\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The three guarded-region shapes the marking used to miss, each printing PHP 8.4's `1`.
///
/// All three hard-errored in PERMISSIVE mode before the guard model followed the checker: the
/// innermost guard governs its branch (narrowings compose), and a guarded region is only invisible
/// to the marking when replaying ALL of its assignments from the guard target merges every time
/// (the checker carries an in-branch assignment forward to the next statement of the same branch,
/// including across the arms of a nested non-guard `if`).
#[test]
fn test_guarded_region_shapes_run_php_identically() {
    assert_eq!(
        compile_and_run(
            "<?php $a = 1; if (is_string($a)) { if (is_float($a)) { $a = \"x\"; } } echo $a;"
        ),
        "1"
    );
    assert_eq!(
        compile_and_run("<?php $a = 1; if (is_string($a)) { $a = \"x\"; $a = 2; } echo $a;"),
        "1"
    );
    assert_eq!(
        compile_and_run(
            "<?php $a = 1; if (is_string($a)) { if ($argc > 1) { $a = \"x\"; } else { $a = 2; } } echo $a;"
        ),
        "1"
    );
    assert_eq!(
        compile_and_run(
            "<?php $a = 1; if (is_string($a)) { $a = \"p\"; if (is_float($a)) { $a = \"x\"; } $a = \"q\"; } echo $a;"
        ),
        "1"
    );
}

/// Two DIFFERENT marked names at one shared position keep BOTH of their mixed-storage decisions.
///
/// `main.php` marks `$a` with store sites at lines 5 and 7, column 1; `lib.php`'s function marks
/// `$b` at the very same positions. The decision map used to be keyed by `Span` ALONE, so the
/// second body's inserts silently EVICTED the first body's — with no retirement, because the
/// retire loop only matches a recorded decision that carries the same NAME. The evicted name then
/// left `mixed_storage_local_names()` while the checker still typed the local `Mixed`, and
/// lowering never boxed its slot: the compiler PANICKED with
/// `strlen cannot lower checked operand type Int` on valid PHP (an unconditional `panic!`, so
/// release builds died too). Keying the map by `(span, name)` lets both decisions coexist.
#[test]
fn test_two_marked_names_at_one_shared_position_both_compile() {
    let out = compile_and_run_files_per_argv(
        &[
            (
                "main.php",
                "<?php\nrequire 'lib.php';\n\nif ($argc > 1) {\n$a = 42;\n} else {\n$a = \"hello\";\n}\necho strlen($a), \"|\";\n",
            ),
            (
                "lib.php",
                "<?php\nfunction f($n) {\n\nif ($n > 1) {\n$b = 42;\n} else {\n$b = \"world\";\n}\necho strlen($b), \"|\";\n}\nf($argc);\n",
            ),
        ],
        "main.php",
        &[&[], &["x"]],
    );
    assert_eq!(out, ["5|5|", "2|2|"]);
}

/// A retype inside an array-representation fixed point region: the statement that retypes is
/// also the statement that could convert an array local's storage.
///
/// The fixed-point pass discovers conversions by lowering the statement speculatively and then
/// hoisting them to the region ENTRY. A conversion recorded for a name the region RE-BINDS
/// belongs to the fresh slot, not the entry one, so hoisting it would convert the old binding's
/// storage — which at region entry is a plain `int`.
#[test]
fn test_retype_inside_a_conversion_hiding_region() {
    let out = compile_and_run_with_heap_debug(fixtures::RETYPE_RETYPE_AND_ARRAY_ELEMENT);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "yes|s|1");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

// ---------------------------------------------------------------------------
// Branch-divergent locals compiled as boxed `mixed` frame storage.
//
// The checker's pre-scan (`types::checker::mixed_storage_scan`) marks the name and records
// every one of its assignment spans; lowering declares the slot `Mixed` before the first of
// them and stores every recorded assignment AT `Mixed`, so both dynamic outcomes live in one
// boxed slot and every read of the name is a boxed read. Every fixture below is verified to
// actually GO THROUGH that path by a sibling assertion in `error_tests::type_system` that the
// program warns "compiled as boxed mixed storage" — a fixture that silently fell back to the
// error path would otherwise look like a pass here. Both sides read the same sources from
// `locals_retype_fixtures`, and each fixture whose outcome depends on `$argc` also runs with
// arguments, so the arm a bare run never takes executes too.
// ---------------------------------------------------------------------------

/// Pins the argument-vector runner the branch-divergent fixtures below rely on: each run of the
/// one compiled binary sees `$argc` and `$argv` for its own argument vector, so a fixture's second
/// run really executes the other arm. Reference PHP 8.5 prints `1|` and `3|a,b`.
#[test]
fn test_per_argv_runner_hands_each_run_its_arguments() {
    let out = compile_and_run_per_argv(
        "<?php echo $argc, \"|\", implode(\",\", array_slice($argv, 1));",
        &[&[], &["a", "b"]],
    );
    assert_eq!(out, ["1|", "3|a,b"]);
}

/// Branch-divergent local: the else arm runs (argc == 1) and prints the string, and one argument
/// takes the int arm, whose boxed int prints as `0`.
#[test]
fn test_branch_divergent_local_runs_either_arm() {
    let out = compile_and_run_per_argv(fixtures::BRANCH_DIVERGENT_LOCAL, &[&[], &["x"]]);
    assert_eq!(out, ["ciao", "0"]);
}

/// Single-branch retype, branch taken: the Mixed slot holds the string.
///
/// Only this arm can run: `$argc` is at least 1 for any program started from the command line,
/// so the not-taken outcome is `test_single_branch_retype_not_taken`'s job.
#[test]
fn test_single_branch_retype_taken() {
    let out = compile_and_run(fixtures::SINGLE_BRANCH_RETYPE_TAKEN);
    assert_eq!(out, "ciao");
}

/// Single-branch retype, branch NOT taken: the Mixed slot still holds the boxed int.
/// This is the load-bearing test: both dynamic outcomes flow through one slot, and five
/// arguments take the branch, so the string outcome runs through the same binary too.
#[test]
fn test_single_branch_retype_not_taken() {
    let out = compile_and_run_per_argv(
        fixtures::SINGLE_BRANCH_RETYPE_NOT_TAKEN,
        &[&[], &["1", "2", "3", "4", "5"]],
    );
    assert_eq!(out, ["41", "ciao"]);
}

/// Heterogeneous loop-carried local: each iteration re-boxes; previous value released.
///
/// The RHS is a CONCATENATION rather than a literal on purpose: it allocates a fresh heap
/// string per iteration, which is the release-pressure shape the boxed store path has to get
/// right (see the heap-debug fixture below).
#[test]
fn test_loop_carried_heterogeneous_local() {
    let out = compile_and_run_per_argv(fixtures::LOOP_CARRIED_HETEROGENEOUS_LOCAL, &[&[], &["x"]]);
    assert_eq!(out, ["s0", "s1"]);
}

/// A marked local reaching a CHECKED builtin, whose lowering demands one concrete operand
/// representation.
///
/// Measured before the hook: the compiler PANICKED outright — "checked builtin strlen failed
/// backend-neutral EIR lowering at 1:63: strlen cannot lower checked operand type Int". DCE
/// tail-sinking copies the `echo` into BOTH arms, and the copy in the `int` arm was lowered
/// while the local's logical type was still `Int`, which `strlen`'s checked fast path has no
/// lowering for. Storing every recorded assignment at `Mixed` — not just declaring the slot
/// that way — is what hands the builtin an operand it can lower on either path.
#[test]
fn test_branch_divergent_local_reaches_a_checked_builtin() {
    // One argument takes the `int` arm, which reaches `strlen` as a boxed int: `strlen(42)`.
    let out = compile_and_run_per_argv(
        fixtures::BRANCH_DIVERGENT_LOCAL_INTO_A_CHECKED_BUILTIN,
        &[&[], &["x"]],
    );
    assert_eq!(out, ["5", "2"]);
}

/// The same shape through more builtin/inspection surfaces, so the boxed operand is not a
/// one-builtin accident.
#[test]
fn test_branch_divergent_local_through_several_builtins() {
    let out = compile_and_run_per_argv(
        fixtures::BRANCH_DIVERGENT_LOCAL_THROUGH_SEVERAL_BUILTINS,
        &[&[], &["x"]],
    );
    assert_eq!(
        out,
        ["5|HELLO|string|bool(true)\n", "2|42|integer|bool(false)\n"]
    );
}

/// A loop whose body never runs must leave the entry binding's VALUE AND TYPE intact.
///
/// Measured before the pre-declare hook: `var_dump` printed `string(9) "123456789"` — the
/// entry store wrote a raw `int` into an `Int` slot that the loop body's string store later
/// widened, so the surviving int payload was read back through the widened string view. With
/// the slot declared `Mixed` up front the int is boxed at the entry store and reads back as
/// one.
#[test]
fn test_zero_trip_loop_keeps_the_entry_binding_type() {
    // One argument runs the loop body once, so the string store replaces the boxed int.
    let out = compile_and_run_per_argv(
        fixtures::ZERO_TRIP_LOOP_KEEPS_THE_ENTRY_BINDING,
        &[&[], &["x"]],
    );
    assert_eq!(out, ["int(123456789)\n", "string(1) \"s\"\n"]);
}

/// A marked TOP-LEVEL local that another body writes through `global $a`.
///
/// The per-body pre-scan cannot see `q()`'s `global $a` while scanning the top level, so the
/// name is marked there. The invariant that makes it sound is NOT that lowering sees every
/// `global` — it does not, see `test_marked_and_unmarked_agree_on_a_closure_declared_global`
/// below — it is that MARKING CHANGES NOTHING for a `global`-aliased name. Where
/// `collect_global_var_names` does see the declaration (a NAMED function's body, as here),
/// `LoweringContext::uses_global_storage` puts the top-level name in program-global storage that
/// `global_alias_type` already types `Mixed`, so `store_local` overrides the marked `Mixed` with
/// the identical type and writes the shared symbol; where it does not, the marked and unmarked
/// programs are wrong in exactly the same pre-existing way. Either way the marked program behaves
/// like the unmarked one.
#[test]
fn test_marked_top_level_local_written_through_a_global_alias() {
    let out = compile_and_run_per_argv(
        fixtures::WRITTEN_THROUGH_A_FUNCTION_GLOBAL_ALIAS,
        &[&[], &["x"]],
    );
    assert_eq!(out, ["hello|42|int(42)\n", "0|42|int(42)\n"]);
}

/// The same cross-body write from a METHOD, which `collect_global_var_names` also walks.
#[test]
fn test_marked_top_level_local_written_through_a_method_global_alias() {
    let out = compile_and_run_per_argv(
        fixtures::WRITTEN_THROUGH_A_METHOD_GLOBAL_ALIAS,
        &[&[], &["x"]],
    );
    assert_eq!(out, ["hello|42|int(42)\n", "0|42|int(42)\n"]);
}

/// The other direction: MAIN writes the marked `global`-aliased name and the callee READS it,
/// both before and after a re-store that changes the runtime type.
///
/// The callee's `global $a` reads the shared symbol, so it has to observe the boxed value main
/// put there — the string on the first call and the int on the second. Reading through a
/// concrete view on either side would print the other type's payload.
///
/// Heap: when this fixture was written the boxed occupant of `_eir_global_a` was not released at
/// program exit (48 bytes), in an unmarked program just the same, so the heap side is pinned by
/// `test_marked_and_unmarked_global_alias_reads_leak_alike`, which compares the two programs arm
/// by arm. Output correctness is what this fixture pins.
#[test]
fn test_marked_top_level_local_read_back_through_a_global_alias() {
    let out = compile_and_run_per_argv(fixtures::READ_BACK_THROUGH_A_GLOBAL_ALIAS, &[&[], &["x"]]);
    assert_eq!(out, ["string(5) \"hello\"\nint(42)\n", "int(0)\nint(42)\n"]);
}

/// Control for the leak note above: a `global`-aliased read with NO marking anywhere leaks the
/// same way, so the leak belongs to program-global storage rather than to boxed locals.
///
/// Asserted as an EQUIVALENCE rather than a byte count. When it was written both programs put one
/// boxed string in `_eir_global_a` and neither released it at exit (measured:
/// `live_blocks=1 live_bytes=48` for each). Whoever changes that changes both, and this test keeps
/// passing; what it refuses is one of them leaking while the other does not. Both arms of the
/// marked program run, and each is compared with an unmarked program holding the SAME kind of
/// value in the global: a string on the bare run, and on the one-argument run an int, since a
/// boxed string also owns its payload and could leak more than a boxed int for reasons unrelated
/// to the marking.
#[test]
fn test_marked_and_unmarked_global_alias_reads_leak_alike() {
    let marked = compile_and_run_with_heap_debug_per_argv(
        r#"<?php
function q() { global $a; var_dump($a); }
if ($argc > 1) { $a = 0; } else { $a = "hello"; }
q();"#,
        &[&[], &["x"]],
    );
    let unmarked_string = compile_and_run_with_heap_debug(
        r#"<?php
function q() { global $a; var_dump($a); }
$a = "hello" . $argc;
q();"#,
    );
    let unmarked_int = compile_and_run_with_heap_debug_per_argv(
        r#"<?php
function q() { global $a; var_dump($a); }
$a = $argc - 2;
q();"#,
        &[&["x"]],
    );
    let arms = [
        (&marked[0], &unmarked_string, "string(5) \"hello\"\n", "string(6) \"hello1\"\n"),
        (&marked[1], &unmarked_int[0], "int(0)\n", "int(0)\n"),
    ];
    for (marked, unmarked, marked_out, unmarked_out) in arms {
        assert!(marked.success, "marked program failed: {}", marked.stderr);
        assert!(unmarked.success, "unmarked program failed: {}", unmarked.stderr);
        assert_eq!(marked.stdout, marked_out);
        assert_eq!(unmarked.stdout, unmarked_out);
        assert_eq!(
            leak_summary(&marked.stderr),
            leak_summary(&unmarked.stderr),
            "marking must not change what a global-aliased local leaks"
        );
    }

    /// Extracts the `leak summary: …` line so the two runs can be compared directly.
    fn leak_summary(stderr: &str) -> &str {
        stderr
            .lines()
            .find(|line| line.contains("HEAP DEBUG: leak summary:"))
            .unwrap_or("<no leak summary>")
    }
}

/// A `global $a` written inside a CLOSURE literal does NOT reach main's binding, and marking
/// changes nothing about that.
///
/// The one `collect_global_var_names` walk both sides read covers statement bodies only, so this
/// declaration is invisible to lowering AND to the checker's `unset`-kill veto: main keeps `$a` in
/// a frame slot instead of the shared symbol and the closure's write never reaches it — both
/// programs print `hello|hello|` where PHP prints `hello|42|`. That is the PRE-EXISTING
/// global-in-closure write loss (tracked upstream), deliberately preserved: the one change that
/// closed it moved such names into `_eir_global_*` program storage, which types them `Mixed` and
/// drove the array builtins into their pre-existing `Mixed`-array backend gaps
/// (`test_closure_declared_global_leaves_a_top_level_array_alone` pins the repro).
///
/// What this fixture asserts either way is the EQUIVALENCE: whatever the hole does, marking must
/// not change it. If the hole is ever closed, both sides move together or this test says so.
#[test]
fn test_marked_and_unmarked_agree_on_a_closure_declared_global() {
    let [marked, marked_int_arm] = <[String; 2]>::try_from(compile_and_run_per_argv(
        fixtures::CLOSURE_DECLARED_GLOBAL,
        &[&[], &["x"]],
    ))
    .expect("one output per argument vector");
    let unmarked = compile_and_run(
        r#"<?php
$w = function () { global $a; $a = 42; };
$a = "hello";
echo $a, "|";
$w();
echo $a, "|";"#,
    );
    assert_eq!(
        marked, unmarked,
        "marking must not change what a closure-declared `global` does to a top-level local"
    );
    // The closure's write reaches main's storage now that the shared walk sees closure bodies:
    // both programs print PHP's answer.
    assert_eq!(marked, "hello|42|");
    // The marked program's other arm: the boxed int is replaced by the closure's write.
    assert_eq!(marked_int_arm, "0|42|");
}

/// A loop-carried marked local whose every iteration allocates a fresh heap string: the
/// previous boxed occupant must be released before the slot is overwritten, and the last one
/// at frame teardown.
#[test]
fn test_loop_carried_heterogeneous_local_leaves_a_clean_heap() {
    let runs = compile_and_run_with_heap_debug_per_argv(
        fixtures::LOOP_CARRIED_HEAP_STRINGS,
        &[&[], &["x"]],
    );
    for (out, expected) in runs.iter().zip(["s3", "s4"]) {
        assert!(out.success, "program failed: {}", out.stderr);
        assert_eq!(out.stdout, expected);
        assert!(
            out.stderr.contains("HEAP DEBUG: leak summary: clean"),
            "expected a clean heap, got: {}",
            out.stderr
        );
    }
}

/// The branch-divergent shape holds a heap string on one path and a raw int on the other, so
/// the frame teardown has to release exactly one of them.
#[test]
fn test_branch_divergent_local_leaves_a_clean_heap() {
    // Both arms: the heap string on the else arm, and with one argument the raw int.
    let runs = compile_and_run_with_heap_debug_per_argv(
        fixtures::BRANCH_DIVERGENT_HEAP_STRING,
        &[&[], &["x"]],
    );
    for (out, expected) in runs.iter().zip(["hello1", "42"]) {
        assert!(out.success, "program failed: {}", out.stderr);
        assert_eq!(out.stdout, expected);
        assert!(
            out.stderr.contains("HEAP DEBUG: leak summary: clean"),
            "expected a clean heap, got: {}",
            out.stderr
        );
    }
}

/// A marked local captured BY VALUE by a closure that overwrites it, with the enclosing frame
/// reading the same name through a SECOND capture afterwards.
///
/// This is the one shape where a marked name is already bound when its first recorded store is
/// lowered: the capture arrives as a parameter, so the pre-declare finds a slot and only the
/// `Mixed` store type applies. Both frames' `$m` are marked here (the outer `if`/`else` and the
/// closure's), and the closure's store releases the previous occupant of the capture slot, so the
/// enclosing box has to survive for the second capture to read.
///
/// Measured on the parent commit (built from `cacee00c3` in a side worktree): the same program
/// ran to completion but leaked two blocks, 96 bytes.
#[test]
fn test_marked_local_captured_by_value_and_overwritten_in_a_closure() {
    // One argument takes the int arm in BOTH frames: the outer `$m` and the closure's own copy.
    let runs = compile_and_run_with_heap_debug_per_argv(
        fixtures::CAPTURED_BY_VALUE_AND_OVERWRITTEN_IN_A_CLOSURE,
        &[&[], &["x"]],
    );
    let expected = [
        "string(1) \"s\"\nstring(1) \"z\"\n",
        "int(0)\nint(1)\n",
    ];
    for (out, expected) in runs.iter().zip(expected) {
        assert!(out.success, "program failed: {}", out.stderr);
        assert_eq!(out.stdout, expected);
        assert!(
            out.stderr.contains("HEAP DEBUG: leak summary: clean"),
            "expected a clean heap, got: {}",
            out.stderr
        );
    }
}

/// A marked local re-assigned to a LITERAL after the divergent branch, then read by a checked
/// builtin.
///
/// The literal makes the read a constant-propagation target. `PostTypecheckOptimizer::propagate`
/// runs after the checker and knows nothing about the type it bound, so it substituted `99` for
/// the read of `$a` — handing lowering a concrete `Int` where the checker said `mixed`, and
/// `strlen`'s checked fast path PANICKED the compiler ("strlen cannot lower checked operand type
/// Int"). Measured identically on the parent commit: this shape was already broken by Task 6's
/// marking. The pass is now told which names the checker boxed and records no fact for them.
#[test]
fn test_marked_local_reassigned_to_a_literal_reaches_a_checked_builtin() {
    // Both arms store before the literal overwrites them, so the output is the same.
    let out = compile_and_run_per_argv(
        fixtures::REASSIGNED_TO_A_LITERAL_INTO_A_CHECKED_BUILTIN,
        &[&[], &["x"]],
    );
    assert_eq!(out, ["2", "2"]);
}

/// The same shape through the builtins whose lowering failed in OTHER ways: `strtoupper` failed
/// EIR validation with an `OperandTypeMismatch { expected: "Str", actual: I64 }` rather than
/// panicking, and `str_repeat` failed in the backend.
#[test]
fn test_marked_local_reassigned_to_a_literal_through_several_builtins() {
    let out = compile_and_run_per_argv(
        fixtures::REASSIGNED_TO_A_LITERAL_THROUGH_SEVERAL_BUILTINS,
        &[&[], &["x"]],
    );
    assert_eq!(out, ["9999|2|99|integer|int(99)\n"; 2]);
}

/// The same shape inside a FUNCTION body, and read by the non-builtin consumers a propagated
/// literal would also have narrowed: a `switch` subject, a comparison and an arithmetic operand.
#[test]
fn test_marked_local_reassigned_to_a_literal_inside_a_function_body() {
    let out = compile_and_run_per_argv(
        fixtures::REASSIGNED_TO_A_LITERAL_INSIDE_A_FUNCTION_BODY,
        &[&[], &["x"]],
    );
    assert_eq!(out, ["1|7|integer\nthree|eq|4|int(3)\n"; 2]);
}

/// The concat-widened form of the same shape.
///
/// This one is on THIS change's account rather than Task 6's: before string concatenation became
/// exact marking evidence the program was a clean `cannot reassign $a from int to string` error,
/// so widening the whitelist is what admitted it into the crash family in the first place.
#[test]
fn test_concat_marked_local_reassigned_to_a_literal_reaches_a_checked_builtin() {
    let out = compile_and_run_per_argv(
        fixtures::CONCAT_MARKED_REASSIGNED_TO_A_LITERAL,
        &[&[], &["x"]],
    );
    assert_eq!(out, ["1|5|int(5)\n"; 2]);
}

/// Only the CLOSURE's `$m` is marked here; the enclosing one is `mixed` by ordinary inference.
/// Measured on the parent commit: one leaked block, 48 bytes.
///
/// One argument takes the int arm on both sides: the capture holds `1` and the closure stores `0`.
#[test]
fn test_marked_local_in_a_closure_over_an_unmarked_mixed_capture() {
    let runs = compile_and_run_with_heap_debug_per_argv(
        fixtures::SILENT_MIXED_CAPTURE,
        &[&[], &["x"]],
    );
    let expected = [
        "string(1) \"s\"\nstring(1) \"z\"\n",
        "int(0)\nint(1)\n",
    ];
    for (out, expected) in runs.iter().zip(expected) {
        assert!(out.success, "program failed: {}", out.stderr);
        assert_eq!(out.stdout, expected);
        assert!(
            out.stderr.contains("HEAP DEBUG: leak summary: clean"),
            "expected a clean heap, got: {}",
            out.stderr
        );
    }
}

/// eval'd code retypes locals dynamically; permissive AOT now matches it.
///
/// Observed BEFORE this plan's permissive retyping shipped for ordinary locals: this exact
/// program already compiled clean (no warning) and printed `ciao`. A literal `eval(...)`
/// fragment is lowered by `src/eval_aot.rs` into its own EIR scope function that reads/writes
/// `$a` through the dynamic `__elephc_eval_scope_set`/`get` scope map rather than through a
/// normal typed local slot, so it was never subject to the old strict "cannot reassign" local
/// check in the first place — the eval scope was always dynamically typed. `--strict-locals`
/// does not gate it either (verified separately; the flag only tightens the AOT local-slot
/// checker, which this construct never goes through). This test pins that parity as a
/// regression: it is not a case Task 1-7's mechanism newly admits, but the two paths (ordinary
/// permissive AOT locals and eval's scope map) now agree on the observable result.
#[test]
fn test_eval_local_retype_matches_aot() {
    let out = compile_and_run("<?php eval('$a = 1; $a = \"ciao\"; echo $a;');");
    assert_eq!(out, "ciao");
}

/// An `unset` in a body that calls `eval()` keeps the binding, so the fragment's write lands
/// where the later read looks.
///
/// The eval scope addresses caller locals BY NAME; the kill drops the name's frame slot and mints
/// a fresh one at the next store. Measured with the kill still firing here, this program printed
/// NOTHING (PHP prints `5`), and it printed nothing SILENTLY — no warning, no error. The gate
/// that fixes it is body-scoped rather than point-in-time, because the `eval` below the `unset`
/// has not raised any barrier yet at the moment the kill is judged.
#[test]
fn test_unset_in_an_eval_body_keeps_the_binding() {
    let out = compile_and_run("<?php $a = 1; unset($a); eval('$a = 5;'); echo $a;");
    assert_eq!(out, "5");
}

/// The eval fragment still sees a local the body assigned before it, with the kill gated out of
/// the way: `unset` degrades to the plain null-store it did before kills were lowered.
#[test]
fn test_unset_in_an_eval_body_still_nulls_the_local() {
    let out = compile_and_run(
        "<?php $a = \"s\" . $argc; unset($a); eval('echo isset($a) ? \"set\" : \"unset\";');",
    );
    assert_eq!(out, "unset");
}

/// Control: the branch-divergent shape is NOT gated by the eval rule and keeps working, because
/// boxed `Mixed` storage is what the eval scope wants in the first place. Both arms run: the
/// fragment reads the boxed string, and with one argument the boxed int.
#[test]
fn test_branch_divergent_local_survives_an_eval_body() {
    let out = compile_and_run_per_argv(
        "<?php if ($argc > 1) { $b = 1; } else { $b = \"z\"; } eval('echo $b; $b = \"w\";'); echo \"|\", $b;",
        &[&[], &["x"]],
    );
    assert_eq!(out, ["z|w", "1|w"]);
}

// ---------------------------------------------------------------------------
// Eval-AOT fragments are OUTSIDE the decision maps.
// ---------------------------------------------------------------------------

/// An eval-AOT fragment must never consult the OUTER program's binding decisions.
///
/// A fragment is parsed from a string literal, so its spans live in an independent span space
/// that starts at line 1 of that string and that nothing in the ambiguity tally can see. A match
/// against a decision the checker recorded for the main file is therefore always an ACCIDENT of
/// two unrelated nodes landing on the same line and column — and it is observable: the main file's
/// marked `$b` records a store site at 2:1, the fragment's own unrelated `$b = 9;` sits at 2:1 of
/// the eval string, and the mixed pre-declare fired on the fragment's local, giving it boxed
/// storage the checker never asked for.
///
/// Both eval-AOT lowerers now receive EMPTY maps, so the fragment's `$b` keeps the unboxed `Int`
/// storage its own value implies.
#[test]
fn test_eval_aot_fragment_ignores_a_colliding_outer_decision() {
    let dir = make_cli_test_dir("elephc_eval_aot_maps");
    let php_path = dir.join("main.php");
    std::fs::write(
        &php_path,
        "<?php\n$b = \"s\";\nif ($argc > 1) { $b = 1; }\necho $b;\necho eval(\"\\n\\$b = 9;\\nreturn \\$b;\");\n",
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--emit-ir")
        .arg(&php_path)
        .output()
        .expect("failed to run elephc CLI with --emit-ir");
    assert!(
        output.status.success(),
        "elephc build --emit-ir failed: stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let fragment = eval_aot_fragment_body(&stdout);
    assert!(
        fragment.contains("const_i64 9"),
        "expected the fragment's own literal, got: {fragment}"
    );
    assert!(
        !fragment.contains("php=mixed own=maybe_owned = load_local"),
        "the fragment local was boxed by the outer program's decision: {fragment}"
    );
    assert!(
        fragment.contains("mixed_box"),
        "an unboxed fragment local must be boxed at the eval return: {fragment}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// Returns the body of the single eval-AOT fragment function in an `--emit-ir` dump.
fn eval_aot_fragment_body(module_text: &str) -> String {
    let mut lines = module_text.lines().skip_while(|line| {
        !line.trim_start().starts_with("function __eir@evalaot")
    });
    let header = lines.next().expect("no eval-AOT fragment function in the IR dump");
    let mut body = String::from(header);
    for line in lines {
        body.push('\n');
        body.push_str(line);
        if line == "  }" {
            break;
        }
    }
    body
}

/// Both outer storage types survive a colliding eval fragment's local decision.
#[test]
fn test_eval_aot_fragment_with_a_colliding_outer_decision_runs() {
    let outputs = compile_and_run_per_argv(
        "<?php\n$b = \"s\";\nif ($argc > 1) { $b = 1; }\necho $b;\necho eval(\"\\n\\$b = 9;\\nreturn \\$b;\");\n",
        &[&[], &["int"]],
    );
    assert_eq!(outputs, ["s9", "19"]);
}

/// Two DIFFERENT locals killed at one (line, column) both keep their decision.
///
/// A `Span` carries line/column and nothing about which file they name, so `unset($w);` at line 4
/// column 1 of `lib.php` and `unset($m);` at line 4 column 1 of `main.php` file their kills under
/// the SAME key. With one name per span the later insert silently evicted the earlier one, and
/// the evicted site fell back to the pre-feature null store — which widens the `Str` slot to
/// boxed `Mixed` while every read already lowered above it keeps its `Str` IR type, leaking one
/// detached copy per executed read. Measured before the maps carried a SET of names: `Fatal
/// error: heap memory exhausted` where PHP prints `400005|s`.
#[test]
fn test_two_different_names_killed_at_one_position_both_take_effect() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nrequire 'lib.php';\n$m = 1;\nunset($m);\n$m = \"s\";\necho \"|\", $m;\n",
            ),
            (
                "lib.php",
                "<?php\n$w = \"x\" . $argc; $t = 0;\nfor ($i = 0; $i < 200000; $i++) { $t += strlen($w); }\nunset($w);\n$w = 5;\necho $t + $w;\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "400005|s");
}

/// The RETYPE twin of the fixture above: two different locals re-bound at one (line, column).
///
/// `$w = 5;` (lib, line 4 column 1) re-binds a `string` to `int` under a loop of reads, and
/// `$m = "s";` (main, line 4 column 1) re-binds an `int` to `string`. The same eviction left the
/// library's retype on the slot-widening path and exhausted the heap.
#[test]
fn test_two_different_names_retyped_at_one_position_both_take_effect() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nrequire 'lib.php';\n$m = 1;\n$m = \"s\";\necho \"|\", $m;\n",
            ),
            (
                "lib.php",
                "<?php\n$w = \"x\" . $argc; $t = 0;\nfor ($i = 0; $i < 200000; $i++) { $t += strlen($w); }\n$w = 5;\necho $t + $w;\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "400005|s");
}

/// Equal names and source coordinates in separate files stay independent even after another
/// same-position retype decision has been recorded for a different local.
#[test]
fn test_same_name_multi_name_spans_across_files_keep_bindings_distinct() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nrequire 'lib.php';\necho \"|\";\n$q = 5;\necho $q;\n",
            ),
            (
                "lib.php",
                "<?php\n$q = \"a\" . $argc;\nif ($argc > 5) {\n$q = \"b\" . $argc;\n}\necho $q;\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "a1|5");
}

/// `unset` then READ, where the only `global` naming the local sits in a CLOSURE body: an honest
/// compile error, deliberately, until the global-in-closure write loss is fixed.
///
/// `test_unset_of_a_program_wide_global_name_keeps_the_binding` pins the NAMED-function twin,
/// which the shared `collect_global_var_names` walk does see: there the veto keeps the binding,
/// lowering keeps the shared symbol, and the program prints PHP's `5`. A closure body is invisible
/// to that walk on BOTH sides, so the kill fires and the read below is `Undefined variable: $a`
/// where PHP prints `5`.
///
/// Vetoing the kill here was tried and reverted. It did not make the program print `5` — the
/// closure's write still went to program storage main no longer reads — it only converted this
/// error into SILENT EMPTY output, while also withholding the kill from every unrelated program
/// that merely mentions the name in a nested body (see
/// `test_nested_body_global_does_not_veto_an_unrelated_kill`, which it regressed under
/// `--strict-locals`). A compile error beats a silent wrong answer, so this shape stays an error
/// until the global-in-closure write loss (tracked upstream) is closed — at which point the
/// program should print `5` and this fixture should say so.
///
/// That hole is closed: the shared walk now descends into closure bodies and enum methods, so
/// the veto keeps the binding, lowering keeps the shared symbol, and the program prints PHP's
/// `5` exactly like the statement-body fixtures above.
#[test]
fn test_unset_then_read_of_a_closure_declared_global_prints_php_answer() {
    assert_eq!(
        compile_and_run(
            "<?php $a = 1; unset($a); $f = function() { global $a; $a = 5; }; $f(); echo $a;",
        ),
        "5"
    );
}

/// The same for an ENUM method body, the other declaration the shared walk now descends into.
#[test]
fn test_unset_then_read_of_an_enum_declared_global_prints_php_answer() {
    assert_eq!(
        compile_and_run(
            r#"<?php
enum E: int {
    case A = 1;
    public function go(): int { global $a; $a = 5; return 1; }
}
$a = 1;
unset($a);
E::A->go();
echo $a;"#,
        ),
        "5"
    );
}

/// The two files a `require_once` fixture shares: a top-level pair of incompatible assignments
/// AND a function whose body does the same thing.
const REQUIRE_ONCE_LIB: &str = "<?php\n$q = \"a\" . $argc;\n$q = 5;\necho \"|\", $q;\nfunction g(int $n): string {\n    $r = \"b\" . $n;\n    $r = 7;\n    return \"|\" . $r;\n}\n";

/// `require_once` puts every TOP-LEVEL statement of the included file at conditional depth ≥ 1,
/// while a FUNCTION declared in the same file starts its own body at depth 0.
///
/// The include-once guard lowers to a runtime branch, so the top-level `$q = "a" . $argc; $q = 5;`
/// pair is not eligible for the straight-line retype (shape 2) — the pre-scan's branch-divergent
/// marking (shape 3, which is depth-gated by nothing) picks it up instead and gives `$q` boxed
/// `Mixed` storage. `g()`'s body is a separate frame whose depth counter
/// `enter_local_binding_scope` resets, so `$r` takes the ordinary retype with its warning. Both
/// print PHP's answer.
#[test]
fn test_require_once_scopes_the_depth_rule_to_top_level_statements() {
    let warnings = check_files_diagnostics(
        &[
            ("main.php", "<?php\nrequire_once 'lib.php';\necho g($argc);\n"),
            ("lib.php", REQUIRE_ONCE_LIB),
        ],
        "main.php",
        false,
    )
    .expect("the require_once fixture must type-check");
    assert_eq!(
        warnings,
        vec![
            "$q is assigned incompatible types (string and int); it is compiled as boxed mixed storage (compile with --strict-locals to make this an error)".to_string(),
            "$r changes type from string to int; the previous value is discarded (compile with --strict-locals to make this an error)".to_string(),
        ],
        "the guarded top level must take the MIXED shape and the function body the RETYPE shape"
    );

    let out = compile_and_run_files(
        &[
            ("main.php", "<?php\nrequire_once 'lib.php';\necho g($argc);\n"),
            ("lib.php", REQUIRE_ONCE_LIB),
        ],
        "main.php",
    );
    assert_eq!(out, "|5|7");
}

/// The plain-`require` contrast: no include guard, so the included file's top-level statements are
/// inline code at depth 0 and the SAME pair takes the straight-line retype instead of the mixed
/// marking. The function body is unaffected either way.
#[test]
fn test_plain_require_leaves_the_included_top_level_retype_eligible() {
    let warnings = check_files_diagnostics(
        &[
            ("main.php", "<?php\nrequire 'lib.php';\necho g($argc);\n"),
            ("lib.php", REQUIRE_ONCE_LIB),
        ],
        "main.php",
        false,
    )
    .expect("the require fixture must type-check");
    assert_eq!(
        warnings,
        vec![
            "$q changes type from string to int; the previous value is discarded (compile with --strict-locals to make this an error)".to_string(),
            "$r changes type from string to int; the previous value is discarded (compile with --strict-locals to make this an error)".to_string(),
        ],
        "an unguarded include leaves its top-level statements on the retype path"
    );

    let out = compile_and_run_files(
        &[
            ("main.php", "<?php\nrequire 'lib.php';\necho g($argc);\n"),
            ("lib.php", REQUIRE_ONCE_LIB),
        ],
        "main.php",
    );
    assert_eq!(out, "|5|7");
}

/// `--strict-locals` turns BOTH shapes back into the hard error, whichever include form was used —
/// the mixed marking and the straight-line retype are the two shapes the flag governs.
#[test]
fn test_strict_locals_rejects_both_include_forms() {
    for main in [
        "<?php\nrequire_once 'lib.php';\necho g($argc);\n",
        "<?php\nrequire 'lib.php';\necho g($argc);\n",
    ] {
        let error = check_files_diagnostics(
            &[("main.php", main), ("lib.php", REQUIRE_ONCE_LIB)],
            "main.php",
            true,
        )
        .expect_err("--strict-locals must reject the retyping include");
        assert!(
            error.contains("cannot reassign $q from string to int"),
            "expected the strict retype error, got: {error}"
        );
    }
}

/// The `unset` KILL is the shape `require_once` genuinely takes away: it is depth-gated, and the
/// guarded include raises the depth of every statement it wraps.
///
/// What the guard no longer changes is whether the program COMPILES. The store that follows the
/// ineligible kill is picked up by the depth-independent widening arm, so both include forms run
/// and print what `php -n` prints (`|s`); the difference is confined to the decision, which is
/// asserted directly — a plain `require` records a re-bind for `$q`, a `require_once` records
/// none and warns about a widening instead.
#[test]
fn test_require_once_makes_a_top_level_unset_kill_ineligible() {
    const KILL_LIB: &str = "<?php\n$q = 1;\nunset($q);\n$q = \"s\";\necho \"|\", $q;\n";
    let warnings = check_files_diagnostics(
        &[
            ("main.php", "<?php\nrequire_once 'lib.php';\n"),
            ("lib.php", KILL_LIB),
        ],
        "main.php",
        false,
    )
    .expect("the guarded include must still type-check");
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains("$q changes type from int to string")),
        "a guarded top-level unset is not kill-eligible, so the store widens: {warnings:?}"
    );

    for form in ["require_once", "require"] {
        let main = format!("<?php\n{form} 'lib.php';\n");
        let out = compile_and_run_files(
            &[("main.php", main.as_str()), ("lib.php", KILL_LIB)],
            "main.php",
        );
        assert_eq!(out, "|s", "{form} must run like php -n");
    }
}

/// A `switch` arm is a conditional branch like an `if` arm, so a local assigned incompatible
/// types across arms is MARKED (shape 3) rather than rejected.
///
/// The pre-scan's divergence rule is about branching, not about which statement introduces it —
/// this pins the `switch` shape alongside the `if`/`else` one the feature is usually shown with.
/// The mark is depth-gated by nothing, which is exactly why it reaches inside the arms.
/// Bare and one-argument runs exercise both the integer and string stores.
#[test]
fn test_marked_local_assigned_across_switch_arms() {
    let out = compile_and_run_per_argv(
        "<?php switch ($argc) { case 1: $a = 0; break; default: $a = \"ciao\"; } echo $a, \"|\"; var_dump($a);",
        &[&[], &["x"]],
    );
    assert_eq!(out, ["0|int(0)\n", "ciao|string(4) \"ciao\"\n"]);
}

/// The mixed-storage WARNING the `switch` shape produces, and its `--strict-locals` rejection.
#[test]
fn test_marked_local_across_switch_arms_warns_and_is_strict_rejected() {
    for initial in ["", "$a = null;"] {
        let source = format!("<?php {initial} switch ($argc) {{ case 1: $a = 0; break; default: $a = \"ciao\"; }} echo $a;");
        let warnings = check_files_diagnostics(&[("main.php", &source)], "main.php", false)
            .expect("the switch fixture must type-check");
        assert_eq!(warnings, vec![
            "$a is assigned incompatible types (int and string); it is compiled as boxed mixed storage (compile with --strict-locals to make this an error)".to_string(),
        ]);
        let error = check_files_diagnostics(&[("main.php", &source)], "main.php", true)
            .expect_err("--strict-locals must reject the marked switch local");
        assert!(error.contains("cannot reassign $a"), "expected the strict rejection, got: {error}");
    }
    let guarded = "<?php function guarded(mixed $value, int $key): void { switch ($key) { case 1: if (!is_int($value)) { return; } break; default: if (!is_string($value)) { return; } } } guarded($argc, $argc);";
    assert!(check_files_diagnostics(&[("main.php", guarded)], "main.php", true)
        .expect("guard-only views must not become strict assignment conflicts").is_empty());
}

/// A marked store inside the `default` arm of a single-case `switch` on a runtime subject, which
/// is the shape the optimizer's switch rewrite would otherwise CLONE.
///
/// `prune_switch_stmt` turns a single-case switch on a non-scalar subject into an `if`, and
/// `materialize_switch_execution` writes the default body into BOTH branches when the case falls
/// through (no `break` here, so it does). A clone carries the original's span and the checker's
/// mixed-storage store sites are keyed BY SPAN, so the rewrite would have left one decision naming
/// two statements — after `checker::binding_decision_ambiguity` certified it names exactly one.
/// The rewrite now vetoes itself on this shape
/// (`optimize::control::switch::single_case_rewrite_would_clone_a_decision`), and this fixture is
/// the end-to-end pin that the veto costs the program nothing: it still compiles with the
/// mixed-storage warning and still prints PHP's answer.
#[test]
fn test_marked_local_stored_in_a_fallthrough_switch_default() {
    const SOURCE: &str = fixtures::STORED_IN_A_FALLTHROUGH_SWITCH_DEFAULT;

    let warnings = check_files_diagnostics(&[("main.php", SOURCE)], "main.php", false)
        .expect("the fallthrough switch fixture must type-check");
    assert_eq!(
        warnings,
        vec![
            "$a is assigned incompatible types (int and string); it is compiled as boxed mixed storage (compile with --strict-locals to make this an error)".to_string(),
        ],
    );

    // One argument skips the `case 1` echo and lands straight in the `default` store.
    let runs = compile_and_run_with_heap_debug_per_argv(SOURCE, &[&[], &["x"]]);
    let expected = [
        "one|ciao1|string(5) \"ciao1\"\n",
        "ciao2|string(5) \"ciao2\"\n",
    ];
    for (out, expected) in runs.iter().zip(expected) {
        assert!(out.success, "program failed: {}", out.stderr);
        assert_eq!(out.stdout, expected);
        assert!(
            out.stderr.contains("HEAP DEBUG: leak summary: clean"),
            "expected a clean heap, got: {}",
            out.stderr
        );
    }
}

/// The veto above really fires, measured on the SAME source with the CHECKER's own spans.
///
/// The end-to-end fixture cannot tell a vetoed rewrite from a rewrite that never applied — both
/// print `one|ciao1|`. This runs the optimizer over that program twice, changing nothing but the
/// decision set: with the checker's spans installed the `switch` survives untouched, and with an
/// empty set it collapses into the `if` whose two branches each carry a copy of the default body's
/// store site. The second half is the anti-vacuity proof that this shape is the cloning one.
#[test]
fn test_the_single_case_switch_rewrite_vetoes_itself_on_a_marked_default() {
    const SOURCE: &str = fixtures::STORED_IN_A_FALLTHROUGH_SWITCH_DEFAULT;

    /// Runs the pipeline's post-typecheck AST phases, optionally handing them the decision spans.
    fn optimize(with_decisions: bool) -> Vec<elephc::parser::ast::Stmt> {
        let tokens = elephc::lexer::tokenize(SOURCE).expect("tokenize failed");
        let ast = elephc::parser::parse(&tokens).expect("parse failed");
        let ast = elephc::name_resolver::resolve(ast).expect("name resolve failed");
        let ast = elephc::optimize::fold_constants(ast);
        let check_result = elephc::types::check(&ast).expect("type check failed");
        assert!(
            !check_result.mixed_storage_store_sites.is_empty(),
            "the fixture must reach the mixed-storage marking"
        );
        let spans = if with_decisions {
            check_result.local_binding_decision_spans()
        } else {
            elephc::fast_hash::FastSet::default()
        };
        let ast =
            elephc::optimize::propagate_constants(ast, check_result.mixed_storage_local_names(), check_result.buffer_read_sites.clone());
        let ast = elephc::optimize::prune_constant_control_flow(ast, spans.clone());
        elephc::optimize::normalize_control_flow(ast, spans)
    }

    let guarded = optimize(true);
    assert!(
        guarded
            .iter()
            .any(|stmt| matches!(stmt.kind, elephc::parser::ast::StmtKind::Switch { .. })),
        "the marked switch must survive the optimizer: {guarded:#?}"
    );

    let unguarded = optimize(false);
    assert!(
        unguarded
            .iter()
            .all(|stmt| !matches!(stmt.kind, elephc::parser::ast::StmtKind::Switch { .. })),
        "without the decision spans the switch must still be rewritten: {unguarded:#?}"
    );
}

/// `--strict-locals` and eval-AOT compose: a literal `eval` fragment still retypes its own locals
/// and still writes the caller's, because the fragment goes through the dynamic scope map rather
/// than the AOT local-slot checker the flag tightens.
///
/// Structural, not incidental: the eval-AOT lowerers are handed EMPTY decision maps
/// (`ir_lower::function::eval_aot_decision_maps`), so no binding decision — and no strict-mode
/// refusal of one — can reach a fragment. Run through the real CLI so the flag under test is the
/// one users pass.
#[test]
fn test_eval_fragment_composes_with_strict_locals() {
    let own_local = compile_cli_file_and_run_with_flags(
        "<?php\n$a = \"s\";\necho $a, \"|\";\neval('$b = 1; $b = \"ciao\"; echo $b;');\n",
        &["--strict-locals"],
    );
    assert_eq!(own_local, "s|ciao");

    let caller_local = compile_cli_file_and_run_with_flags(
        "<?php\n$a = 1;\neval('$a = \"z\";');\necho $a;\n",
        &["--strict-locals"],
    );
    assert_eq!(caller_local, "z");
}

/// The REJECTION counterpart to `test_eval_fragment_composes_with_strict_locals`: drives the real
/// `elephc` CLI (not a library-level `CheckOptions` replica) with `--strict-locals` on an
/// incompatible depth-0 reassignment and asserts compilation fails with the hard reassign error.
/// If `src/pipeline.rs` ever regressed to building `CheckOptions::default()` instead of threading
/// the CLI flag, this is the only test in the suite that would catch it.
#[test]
fn test_strict_locals_rejects_via_real_cli() {
    let stderr = compile_cli_file_with_flags_expect_failure(
        "<?php\n$a = 1;\n$a = \"s\";\n",
        &["--strict-locals"],
    );
    assert!(
        stderr.contains("cannot reassign $a from int to string"),
        "expected the strict reassign error, got: {stderr}"
    );
}

/// A top-level ARRAY whose name some closure declares `global` must keep working.
///
/// Widening `collect_global_var_names` to closure bodies moved such a name into `_eir_global_*`
/// program storage, whose element type is `Mixed` — and the array builtins have pre-existing
/// backend gaps for `Mixed` arrays. `implode` went SILENT (this fixture printed nothing where PHP
/// prints `3,1,2`) and `array_sum`/`sort`/`in_array`/`array_map`/`array_keys`/`array_reverse`
/// became hard `unsupported EIR backend feature: … for PHP type Mixed`. The walk therefore stays
/// statement-only, and it stays ONE walk: the checker's `unset`-kill veto reads exactly the set
/// lowering reads, so neither side can approve what the other refuses. This pin guards that shared
/// set from the storage-class side — the name must keep its frame slot.
#[test]
fn test_closure_declared_global_leaves_a_top_level_array_alone() {
    let out = compile_and_run(
        "<?php $d = function () { global $a; echo \"x\"; }; $a = [3, 1, 2]; echo implode(\",\", $a);",
    );
    assert_eq!(out, "3,1,2");
}

/// The hard-error half of the same blast radius: an array builtin with no `Mixed` backend arm.
///
/// `array_sum` is the representative; `sort`, `usort`, `in_array`, `array_map`, `array_keys` and
/// `array_reverse` fail identically. The program must BUILD, not just run.
#[test]
fn test_closure_declared_global_leaves_array_builtins_lowerable() {
    let out = compile_and_run(
        "<?php $d = function () { global $a; echo \"x\"; }; $a = [3, 1, 2]; echo array_sum($a), \"|\"; sort($a); echo implode(\",\", $a), \"|\", (int) in_array(2, $a);",
    );
    assert_eq!(out, "6|1,2,3|1");
}

/// The same for the other nested position a widened walk would have reached, an ASSIGNMENT
/// PRELUDE: a closure literal nested in an assignment's synthesized prelude must not move a
/// top-level array either. Invisible to the shared statement-only walk like the plain closure
/// body above, and for the same reason.
#[test]
fn test_closure_in_an_assignment_expression_leaves_a_top_level_array_alone() {
    let out = compile_and_run(
        "<?php $a = [3, 1, 2]; $n = ($d = function () { global $a; echo \"x\"; }) ? 1 : 0; echo implode(\",\", $a), \"|\", $n;",
    );
    assert_eq!(out, "3,1,2|1");
}

/// An `unset` followed by a reassignment is vetoed when the only `global` naming that local sits
/// in a NESTED body — a closure literal or an enum method — exactly as it is for a function body.
///
/// The counter-pin to the two `keeps_the_binding` fixtures above, and the consistency pin for the
/// shared walk: `$a` never leaves the environment, so `$a = "s"` is an incompatible reassignment —
/// a permissive `changes type from` warning, and a hard `cannot reassign $a from int to string`
/// under `--strict-locals` — the same diagnostics `$a = $argc; function f() { global $a; }
/// unset($a); $a = "s";` gets. The permissive program still builds and prints PHP's `s`.
#[test]
fn test_nested_body_global_vetoes_a_kill_like_a_function_body_global() {
    const CLOSURE: &str =
        "<?php $a = $argc; unset($a); $f = function () { global $a; }; $a = \"s\"; echo $a;";
    const ENUM: &str = r#"<?php
enum E: int {
    case A = 1;
    public function go(): int { global $a; return 1; }
}
$a = $argc;
unset($a);
$a = "s";
echo $a;"#;
    const FUNCTION: &str =
        "<?php $a = $argc; function f() { global $a; } unset($a); $a = \"s\"; echo $a;";

    for source in [CLOSURE, ENUM, FUNCTION] {
        let strict = check_files_diagnostics(&[("main.php", source)], "main.php", true)
            .expect_err("the vetoed kill leaves an incompatible reassignment under --strict-locals");
        assert!(
            strict.contains("cannot reassign $a from int to string"),
            "source: {source}, got: {strict}"
        );
        let permissive = check_files_diagnostics(&[("main.php", source)], "main.php", false)
            .expect("the same program must type-check permissively");
        assert!(
            permissive
                .iter()
                .any(|warning| warning.contains("$a changes type from int to string")),
            "a vetoed kill retypes with a warning, source: {source}, got: {permissive:?}"
        );
    }

    assert_eq!(compile_and_run(CLOSURE), "s");
    assert_eq!(compile_and_run(ENUM), "s");
    assert_eq!(compile_and_run(FUNCTION), "s");
}

/// A branch-divergent local piped into a known BY-VALUE target is MARKED, lowers, and runs — the
/// pipe spelling and the plain call spelling are the same program.
///
/// The pre-scan's `Pipe` arm used to disqualify the piped value for every target, so this fixture
/// failed to compile with `cannot reassign $a from int to string` while `echo strval($a);` — the
/// identical operation — was boxed and ran. The arm now asks
/// `callee_may_bind_arguments_by_ref` about a resolvable target exactly as the ordinary call arm
/// does, so both spellings warn identically, are rejected identically under `--strict-locals`, and
/// print PHP's answer for both arms (`ciao` bare and `0` with one argument, verified on PHP
/// 8.5.10 for both spellings). The heap-debug run is the part the checker could not promise: the
/// boxed value crosses a synthesized single-argument call, and a missing release there would be a
/// leak rather than a diagnostic, so it runs for the string arm and for the int arm alike.
#[test]
fn test_marked_local_piped_into_a_known_by_value_target() {
    const PIPED: &str =
        "<?php if ($argc > 1) { $a = 0; } else { $a = \"ciao\"; } echo $a |> strval(...);";
    const PLAIN: &str = "<?php if ($argc > 1) { $a = 0; } else { $a = \"ciao\"; } echo strval($a);";
    const WARNING: &str = "$a is assigned incompatible types (int and string); it is compiled as boxed mixed storage (compile with --strict-locals to make this an error)";

    for source in [PIPED, PLAIN] {
        let warnings = check_files_diagnostics(&[("main.php", source)], "main.php", false)
            .expect("the piped fixture must type-check");
        assert_eq!(warnings, vec![WARNING.to_string()], "source: {source}");

        let error = check_files_diagnostics(&[("main.php", source)], "main.php", true)
            .expect_err("--strict-locals must reject the marked local either way");
        assert!(
            error.contains("cannot reassign $a"),
            "expected the strict rejection for {source}, got: {error}"
        );

        let runs = compile_and_run_with_heap_debug_per_argv(source, &[&[], &["x"]]);
        for (out, expected) in runs.iter().zip(["ciao", "0"]) {
            assert!(out.success, "program failed for {source}: {}", out.stderr);
            assert_eq!(out.stdout, expected, "source: {source}");
            assert!(
                out.stderr.contains("HEAP DEBUG: leak summary: clean"),
                "expected a clean heap for {source}, got: {}",
                out.stderr
            );
        }
    }
}

/// A by-VALUE `foreach` copies each element into its value variable, so a pre-bound name keeps
/// the permissive retype and the fresh slot really carries the new type at runtime.
///
/// The control for the by-reference exclusion added alongside it: `foreach ($arr as &$v)` marks
/// `$v` reference-aliased and the same program is then the hard `cannot reassign` (pinned in
/// `error_tests::type_system::test_by_ref_foreach_value_var_retype_still_errors`). Nothing is
/// aliased here, so this shape must keep running — and the heap-debug arm is what proves the
/// re-bind releases the array the loop left behind rather than leaking it.
#[test]
fn test_by_value_foreach_value_var_retypes_after_the_loop() {
    let out = compile_and_run_with_heap_debug(fixtures::RETYPE_FOREACH_TARGET_RETYPE);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "ciao1");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The kill half of the same control: with no alias in sight, `unset` really ends the by-value
/// value variable's binding and the incompatible rebind gets a fresh slot.
///
/// Heap-debug is load-bearing here rather than decorative: kill-then-rebind is the one shape that
/// RELEASES the previous occupant and then ABANDONS the slot mapping
/// (`release_and_abandon_local_binding`), so a release the loop's last stored element never got —
/// or one it got twice — shows up as a leak or a double free rather than as wrong output.
#[test]
fn test_by_value_foreach_value_var_unset_then_retype() {
    let out = compile_and_run_with_heap_debug(
        "<?php $v = $argc; $arr = [1, 2, 3]; foreach ($arr as $v) { } unset($v); $v = \"ciao\"; echo $v;",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "ciao");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The standard PHP by-reference `foreach` idiom keeps working with `$v` marked aliased.
///
/// `foreach (… as &$v) { … } unset($v);` is how PHP code breaks the dangling reference, and the
/// marking makes that `unset` record no kill site. That costs the idiom nothing, because a
/// ref-bound name never took the killing path in the first place: `unset_local` routes it to its
/// REF-CELL arm (`crate::ir_lower::context`), which unsets the slot, releases the cell owner and
/// calls `unmark_ref_bound_local` — breaking the alias WITHOUT writing through it. (The plain null
/// store is the other, non-ref-bound arm; the abandoning one is refused for a ref-bound name by
/// `local_binding_slot_is_abandonable`.) So the decision the checker no longer records was never
/// the one this shape depended on.
///
/// The reads after the `unset` are what prove it: `$arr[2]` still holds the doubled `6`, so
/// nothing wrote through the broken alias, and the same-type reuse `$v = 7` still compiles and
/// prints — matching PHP, which also leaves the name free to rebind once the reference is gone.
/// A rebind at a DIFFERENT type is the hard error again, which is the pre-branch behavior this
/// fix restores (pinned in `error_tests::type_system::test_by_ref_foreach_value_var_not_killable`).
#[test]
fn test_by_ref_foreach_still_writes_through_and_unsets() {
    let out = compile_and_run_with_heap_debug(
        "<?php $arr = [$argc, 2, 3]; foreach ($arr as &$v) { $v = $v * 2; } unset($v); $v = 7; echo $arr[1], \"|\", $arr[2], \"|\", $v;",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "4|6|7");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// A TYPE-HINTED parameter reassigned to an incompatible type at depth 0 keeps its frame slot and
/// widens it, and the program prints what `php -n` prints.
///
/// A parameter's type hint is a CALL-BOUNDARY contract: it says what the caller may pass, not what
/// the body's slot may hold for the rest of the call. `Checker::local_binding_is_killable` refuses
/// the precise re-bind here — a declared type is a contract it will not abandon a slot for — so
/// before `Checker::local_binding_is_widenable` existed the whole program was rejected with
/// `cannot reassign $n from int to string`. `php -n` prints `s|3`.
#[test]
fn test_typed_param_retype_widens_its_own_slot() {
    let out = compile_and_run(
        "<?php function f(int $n, string $s): string { $n = \"s\"; $s = \\strlen($s); return $n . \"|\" . $s; } echo f($argc, \"abc\");",
    );
    assert_eq!(out, "s|3");
}

/// The same for a name a conditional group INTRODUCED without ever assigning it: a `foreach` value
/// target has no binding depth recorded at all, which the kill reads as "not a binding this body
/// created" and refuses. Widening asks the question it actually needs — is this slot this frame's
/// own storage — and a `foreach` value variable's is. `php -n` prints `done1`.
#[test]
fn test_foreach_target_retype_widens_after_the_loop() {
    let out =
        compile_and_run("<?php foreach ([1, 2, $argc] as $v) {} $v = \"done\" . $argc; echo $v;");
    assert_eq!(out, "done1");
}

/// A widening store must not corrupt a read of the OLD binding written above it.
///
/// The re-bind path releases the previous occupant and abandons the slot; the widening path does
/// neither, so a value a read above already captured stays valid and the slot simply joins its
/// storage type. Both halves of the answer are heap strings, so a stale pointer would print
/// garbage rather than a merely wrong integer. `php -n` prints `ab1!/3`.
#[test]
fn test_reads_above_a_widening_store_still_answer() {
    let out = compile_and_run(
        "<?php function f(string $s): string { $kept = $s . \"!\"; $s = \\strlen($s); return $kept . \"/\" . $s; } echo f(\"ab\" . $argc);",
    );
    assert_eq!(out, "ab1!/3");
}

// ---------------------------------------------------------------------------
// A store inside a BRANCH: the depth-independent widening arm, end to end.
//
// Every fixture below is byte-verified against `php -n` (argc == 1, which is what the harness
// runs the compiled binary with). They exist because the checker's acceptance is only half the
// answer: the store widens the local's frame slot to boxed storage, and a read below the branch
// that still assumed the pre-branch representation printed `0` for a string. `store_local`'s
// whole-frame boxed contract for a widened slot, `join_arm_types` and the `while` exit's
// re-assertion are what these pin.
// ---------------------------------------------------------------------------

/// The two shapes `error_tests::type_system::test_a_store_inside_a_branch_is_widened` accepts,
/// run for their VALUES.
///
/// `f(1)` takes the branch and returns the string; `f(0)` does not and returns the parameter's
/// own `int`, so one fixture covers both edges of the merge. The second source is the one that
/// printed `I:0` before the join was fixed — the trailing `$j` is what stops the tail below the
/// branch from being duplicated into the arms, which is the only reason the miscompile ever
/// looked order-dependent.
#[test]
fn test_store_inside_a_branch_answers_like_php() {
    let out = compile_and_run(
        "<?php function f(int $n): string { if ($n > 0) { $n = \"s\"; } return (string) $n; } echo f(1), \"|\", f(0);",
    );
    assert_eq!(out, "s|0");

    let out = compile_and_run(
        "<?php $i = \\strlen(\"ab\"); if ($argc > 0) { $i = \"si\"; } echo $i; $j = 1; echo $j;",
    );
    assert_eq!(out, "si1");
}

/// The same store in the `else` arm, where the merge's stale fact came from the THEN arm instead.
#[test]
fn test_store_inside_an_else_arm_answers() {
    let out = compile_and_run(
        "<?php $e = \\strlen(\"ab\"); if ($argc > 5) { echo \"never\"; } else { $e = \"se\"; } echo $e, \"|\", \\gettype($e);",
    );
    assert_eq!(out, "se|string");
}

/// Nested branches: the inner merge widens, the outer one must not narrow the fact back.
#[test]
fn test_store_inside_a_nested_if_answers() {
    let out = compile_and_run(
        "<?php $n = \\strlen(\"abc\"); if ($argc > 0) { if ($argc < 5) { $n = \"sn\"; } } echo $n, \"|\", \\gettype($n);",
    );
    assert_eq!(out, "sn|string");
}

/// A `foreach` body, which has no type join of its own: the fact the widening store installs is
/// what the read below the loop has to keep.
#[test]
fn test_store_inside_a_foreach_body_answers() {
    let out = compile_and_run(
        "<?php $f = \\strlen(\"abcd\"); foreach ([1, 2] as $x) { $f = \"sf\" . $x; } echo $f, \"|\", \\gettype($f);",
    );
    assert_eq!(out, "sf2|string");
}

/// A `while` body, whose exit deliberately restores the types as of the CONDITION — and so used
/// to undo the widening the body performed, reading the boxed slot as `int` and printing `0`.
#[test]
fn test_store_inside_a_while_body_answers() {
    let out = compile_and_run(
        "<?php $b = \\strlen(\"ab\"); $k = 0; while ($k < 2) { $b = \"sb\" . $k; ++$k; } echo $b, \"|\", \\gettype($b);",
    );
    assert_eq!(out, "sb1|string");
}

/// The other edge of every loop: a body that never runs must leave the pre-loop value readable
/// at its own type, not at the type the body would have stored.
#[test]
fn test_zero_trip_loops_keep_the_pre_loop_value() {
    for (source, expected) in [
        (
            "<?php $a = \\strlen(\"ab\"); while ($argc > 5) { $a = \"sa\"; } echo $a, \"|\", \\gettype($a);",
            "2|integer",
        ),
        (
            "<?php $c = \\strlen(\"ab\"); for ($i = 0; $i < $argc - 5; ++$i) { $c = \"sc\"; } echo $c, \"|\", \\gettype($c);",
            "2|integer",
        ),
        (
            "<?php $e = \\strlen(\"ab\"); foreach ([] as $v) { $e = \"se\"; } echo $e, \"|\", \\gettype($e);",
            "2|integer",
        ),
    ] {
        assert_eq!(compile_and_run(source), expected, "for: {source}");
    }
}

/// A `try` body and a `catch` body are branches too, and neither has a type join of its own.
#[test]
fn test_store_inside_a_try_or_catch_answers() {
    let out = compile_and_run(
        "<?php $t = \\strlen(\"ab\"); try { $t = \"st\"; } finally { echo \"f|\"; } echo $t, \"|\", \\gettype($t);",
    );
    assert_eq!(out, "f|st|string");

    let out = compile_and_run(
        "<?php $c = \\strlen(\"ab\"); try { throw new Exception(\"x\"); } catch (Throwable $e) { $c = \"sc\"; } echo $c, \"|\", \\gettype($c);",
    );
    assert_eq!(out, "sc|string");
}

/// A widening whose RHS THROWS: the store never runs, so the slot still holds the old value and
/// the `catch` must read it back at the type it actually has.
///
/// This is the shape the depth gate used to refuse outright. A re-bind would have released the
/// old value before the RHS ran; a widening releases nothing, and `store_local` is reached only
/// after the RHS is fully lowered — so the unwind leaves `heap1` intact, exactly as `php -n`
/// prints it.
#[test]
fn test_widening_inside_a_try_whose_rhs_throws_keeps_the_old_value() {
    let out = compile_and_run(
        "<?php function mightThrow(int $n): int { if ($n === 2) { throw new Exception(\"boom\"); } return $n; } $t = \"heap\" . $argc; try { $t = mightThrow($argc + 1); } catch (Exception $e) { echo \"caught|\"; } echo $t, \"|\", \\gettype($t);",
    );
    assert_eq!(out, "caught|heap1|string");

    let out = compile_and_run(
        "<?php function mightThrow(int $n): int { if ($n === 2) { throw new Exception(\"boom\"); } return $n; } $s = \"heap\" . $argc; try { $s = mightThrow($argc); } catch (Exception $e) { echo \"caught|\"; } echo $s, \"|\", \\gettype($s);",
    );
    assert_eq!(out, "1|integer");
}

/// A `switch` arm, whose join already went through the frame storage contract — the fixture is
/// here so the whole family is covered by one file.
#[test]
fn test_store_inside_a_switch_arm_answers() {
    let out = compile_and_run(
        "<?php $s = \\strlen(\"ab\"); switch ($argc) { case 1: $s = \"ss\"; break; default: break; } echo $s, \"|\", \\gettype($s);",
    );
    assert_eq!(out, "ss|string");
}

/// A ternary arm and a short-circuit arm: expression-level branches, which have no local-type
/// join at all, so the widening store's own fact is what carries past them.
#[test]
fn test_store_inside_an_expression_branch_answers() {
    let out = compile_and_run(
        "<?php $g = \\strlen(\"ab\"); $h = $argc > 5 ? ($g = \"sg\") : \"other\"; echo $g, \"|\", \\gettype($g), \"|\", $h;",
    );
    assert_eq!(out, "2|integer|other");

    let out = compile_and_run(
        "<?php $p = \\strlen(\"ab\"); $q = ($argc > 5) && ($p = \"sp\"); echo $p, \"|\", \\gettype($p);",
    );
    assert_eq!(out, "2|integer");
}

/// The order-dependent pair, in BOTH orders.
///
/// `w6` (a widening with a second one below it) printed `I:0` while `w9` — the same two widenings
/// swapped — printed both correctly, which is what made the bug look like an ordering problem.
/// It was not: the second construct merely stopped the tail below the first branch from being
/// duplicated into its arms, where each copy carried its own arm's type. Both orders now answer.
#[test]
fn test_the_order_dependent_widening_pair_answers_in_both_orders() {
    let out = compile_and_run(
        "<?php $i = \\strlen(\"ab\"); if ($argc > 0) { $i = \"si\"; } echo \"I:\", $i; $j = \"j\" . $argc; if ($argc > 0) { $j = \\strlen($j); } echo \"|J:\", $j;",
    );
    assert_eq!(out, "I:si|J:2");

    let out = compile_and_run(
        "<?php $j = \"j\" . $argc; if ($argc > 0) { $j = \\strlen($j); } echo \"J:\", $j; $i = \\strlen(\"ab\"); if ($argc > 0) { $i = \"si\"; } echo \"|I:\", $i;",
    );
    assert_eq!(out, "J:2|I:si");
}

/// The shape this whole change exists for: Symfony's `Filesystem\Path::getExtension`, verbatim
/// in structure — a guard that retypes its own subject from `string` to `array`, followed by a
/// read of the widened local.
///
/// Both call sites matter. `ext("php")` takes the branch and counts the wrapped array;
/// `ext(["a", "b"])` does not and counts the argument it was given, so the same `count($x)` is
/// reached with a boxed string-turned-array on one path and a plain array on the other.
#[test]
fn test_is_string_guard_wrapping_its_own_subject_answers() {
    let out = compile_and_run(
        "<?php function ext($x): int { if (\\is_string($x)) { $x = [$x]; } return \\count($x); } echo ext(\"php\"), \"|\", ext([\"a\", \"b\"]);",
    );
    assert_eq!(out, "1|2");
}

/// The negated guard spelling of the same shape: `php -n` prints `1|2`.
#[test]
fn test_not_is_array_guard_wrapping_its_own_subject_answers() {
    let out = compile_and_run(
        "<?php function ext($x): int { if (!is_array($x)) { $x = [$x]; } return count($x); } echo ext(\"php\"), \"|\", ext([\"a\", \"b\"]);",
    );
    assert_eq!(out, "1|2");
}

/// An `unset` inside a `try` records no kill, so the binding survives and the store inside the
/// branch below it is a widening. Pins the value half of
/// `error_tests::type_system::test_unset_inside_try_leaves_the_pre_feature_error`, whose own
/// fixture leaves the branch untaken.
#[test]
fn test_store_inside_a_branch_after_a_try_unset_answers() {
    let out = compile_and_run(
        "<?php $a = 1; try { unset($a); } finally { echo \"f|\"; } if ($argc > 0) { $a = \"s\"; } echo $a, \"|\", \\gettype($a);",
    );
    assert_eq!(out, "f|s|string");
}

/// A local whose reference was LENT to a by-reference parameter still widens, and the widened
/// slot answers like `php -n` on both sides of the lend.
///
/// The checker used to refuse these outright, so the value was never measurable. Each fixture
/// reads the container BEFORE the widening store (so the load is a concrete array from a slot
/// the store later boxes) and the scalar after it. `array_shift`'s and `array_pop`'s receivers
/// are the `Command::setName` / `UndefinedFunctionErrorEnhancer` shapes verbatim in structure.
#[test]
fn test_widening_after_a_by_reference_builtin_argument_answers() {
    let out = compile_and_run(
        "<?php $c = [\"bb\", \"a\" . $argc]; \\sort($c); $c = \"/\" . \\implode(\"/\", $c); echo $c, \"|\", \\gettype($c);",
    );
    assert_eq!(out, "/a1/bb|string");

    let out = compile_and_run(
        "<?php $d = [\"yy\", \"x\" . $argc]; \\sort($d); $last = \\array_pop($d); $d = \\implode(\",\", $d) . \">\" . $last; echo $d;",
    );
    assert_eq!(out, "x1>yy");

    let out = compile_and_run(
        "<?php $e = \\explode(\"|\", \"a|b|c\"); $head = \\array_shift($e); $e = \\array_unique([...$e, \"b\"]); echo $head, \"|\", \\count($e);",
    );
    assert_eq!(out, "a|2");
}

/// `array_splice`'s receiver, published into a frame slot a LATER store widens to boxed `Mixed`.
///
/// The splice's write-back went through the ordinary local store, whose boxing path TRANSFERS
/// the SSA value's reference into the new cell while that same value stays live for the splice
/// call and is released again by the cleanup — so the cell pointed at freed storage. The first
/// fixture is `DebugClassLoader::checkCase` in structure; the second needs no retype at all and
/// was wrong on `a61b5de243` too (`$c = null` widens the slot without ever consulting the
/// widening rule), which is what proves the defect is the splice's and not the widening's.
#[test]
fn test_array_splice_receiver_survives_a_later_widening_of_its_slot() {
    let out = compile_and_run(
        "<?php $tail = [\"aa\", \"bb\", \"c\" . $argc]; \\array_splice($tail, 0, 1); $tail = \"/\" . \\implode(\"/\", $tail); echo \\strlen($tail), \"|\", $tail;",
    );
    assert_eq!(out, "6|/bb/c1");

    let out = compile_and_run(
        "<?php $c = [\"bb\", \"a\" . $argc]; \\array_splice($c, 0, 1); echo \\count($c), \"|\", $c[0]; $c = null; \\var_dump($c);",
    );
    assert_eq!(out, "1|a1NULL\n");
}

/// The same splice receiver with a heap-tracked element type, so a transferred owner would show
/// up as a leak rather than only as a wrong value.
#[test]
fn test_array_splice_into_a_widened_slot_leaves_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(
        "<?php $t = [\"aa\" . $argc, \"bb\" . $argc]; \\array_splice($t, 0, 1); echo $t[0]; $t = \\count($t); echo \"|\", $t;",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "bb1|1");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "the splice receiver's owner must not be transferred into the boxed slot: {}",
        out.stderr
    );
}

/// The value half of `error_tests::type_system::test_a_straight_line_store_narrows_a_union_binding`:
/// the local really does hold what the straight-line store put there, on both call paths of the
/// union-returning callee.
#[test]
fn test_a_straight_line_store_into_a_union_local_answers() {
    let out = compile_and_run(
        "<?php function pick(int $n): array|string|int { return $n > 0 ? \"abc\" : 5; } \
         function run(int $n): string { $file = pick($n); $file = \"q\" . $n; return $file; } \
         echo run($argc), \"|\", \\gettype(run(0));",
    );
    assert_eq!(out, "q1|string");
}

/// A widening in a body that also calls `eval()`.
///
/// The eval body refused every widening because the KILL refuses one: a kill drops the name's
/// frame slot and mints a fresh one, while the eval scope addresses caller locals BY NAME, so the
/// fragment then reads a slot the rest of the body no longer uses. All three shapes the gate was
/// measured on printed NOTHING that way. A widening abandons nothing — it keeps the slot and lets
/// `store_local` box it, which is the representation the eval scope wants, and is exactly why the
/// branch-divergent `Mixed`-storage marking was never gated either.
///
/// Every position matters and each is a separate edge: the widening BEFORE the eval (both with
/// and without a refused `unset` in between), the eval before it, a fragment that WRITES the name
/// before the widening, and a fragment that writes it after a widening in a branch. The kill and
/// the re-bind are still refused — `error_tests::type_system::test_retype_in_an_eval_body_is_an_error`
/// asserts that half.
#[test]
fn test_widening_beside_an_eval_answers() {
    let out = compile_and_run("<?php $a = \"old\" . $argc; $a = 7; eval('echo $a;');");
    assert_eq!(out, "7");

    let out = compile_and_run("<?php $a = \"old\" . $argc; unset($a); $a = 7; eval('echo $a;');");
    assert_eq!(out, "7");

    let out = compile_and_run(
        "<?php $a = \\strlen(\"ab\"); eval('echo $a;'); $a = \"si\"; echo \"|\", $a, \"|\", \\gettype($a);",
    );
    assert_eq!(out, "2|si|string");

    let out = compile_and_run(
        "<?php $a = \\strlen(\"ab\"); eval('$a = 9;'); echo $a; $a = \"si\"; echo \"|\", $a, \"|\", \\gettype($a);",
    );
    assert_eq!(out, "9|si|string");

    let out = compile_and_run(
        "<?php $a = \\strlen(\"ab\"); if ($argc > 0) { $a = \"si\"; } eval('echo $a; $a = \"w\";'); echo \"|\", $a, \"|\", \\gettype($a);",
    );
    assert_eq!(out, "si|w|string");
}

/// A `++` after the branch, which disqualifies the mixed-storage marking and so leaves the store
/// on the widening arm — both when the branch is skipped and when it is taken.
///
/// The taken half is the one that reads the boxed slot back as a string and increments it as PHP
/// does (`"y"` -> `"z"`). `php -n` also emits `Deprecated: Increment on non-numeric string` there,
/// which this compiler does not yet raise; that diagnostic gap is unrelated to the local's storage
/// and the VALUE is what this fixture pins.
#[test]
fn test_incdec_after_a_widening_branch_answers() {
    let out =
        compile_and_run("<?php $a = 0; if ($argc > 1) { $a = \"x\"; } $a++; echo $a, \"|\", \\gettype($a);");
    assert_eq!(out, "1|integer");

    let out =
        compile_and_run("<?php $b = 0; if ($argc > 0) { $b = \"y\"; } $b++; echo $b, \"|\", \\gettype($b);");
    assert_eq!(out, "z|string");
}

/// A by-REFERENCE `foreach` whose body stores an OBJECT into the value variable really rewrites
/// the iterated array's elements.
///
/// `foreach ($chunks as &$chunk) { $chunk = new C($chunk); }` is `Symfony\Component\String\
/// ByteString::split` and its `CodePointString` twin, and it was the hard
/// `cannot reassign $chunk from string to CodePointString`. The value variable is a CELL INTO the
/// array, so the store is an element write: the array's payload has to be boxed `array<mixed>`
/// from the loop PREHEADER on, which is exactly what the loop-storage contract already emits for
/// `$chunks[$k] = new C(…)`. Nothing else could see that — the assignment is syntactically a plain
/// local store, so `collect_array_writes` never looked at it.
///
/// Read back through a SECOND pass over the array rather than through `$chunk`, because the point
/// is that the write reached `$chunks` and not merely the cell. Heap-debug is load-bearing: the
/// preheader conversion boxes every element slot and the stores replace them, so an unpaired
/// retain or release shows up here rather than as wrong output.
#[test]
fn test_by_ref_foreach_value_var_takes_an_object_into_the_array() {
    let out = compile_and_run_with_heap_debug(
        "<?php class Chunk { public string $s = \"\"; }
         $chunks = \\explode(\",\", \"aa,bb,cc\");
         foreach ($chunks as &$chunk) { $w = new Chunk(); $w->s = $chunk; $chunk = $w; }
         unset($chunk);
         foreach ($chunks as $c) { echo $c->s, \"|\"; }
         echo \\count($chunks);",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "aa|bb|cc|3");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The same rewrite on an ASSOCIATIVE source, which must keep its keys.
///
/// The element write is filed with NO index, so it joins the payload type without claiming
/// anything about the keys — a by-reference `foreach` visits the keys the array already has and
/// can never turn a packed array into a hash, nor a hash into a packed one. This asserts the keys
/// as well as the values, so a contract that reached for `ArrayToHash` instead of `ArrayToMixed`
/// would fail here rather than silently renumbering.
#[test]
fn test_by_ref_foreach_object_retype_keeps_associative_keys() {
    let out = compile_and_run_with_heap_debug(
        "<?php class Wrap { public string $s = \"\"; }
         $map = [\"a\" => \"one\", \"b\" => \"two\"];
         foreach ($map as $k => &$v) { $w = new Wrap(); $w->s = $k . \":\" . $v; $v = $w; }
         unset($v);
         foreach ($map as $k => $v) { echo $k, \"=\", $v->s, \"|\"; }
         echo \\count($map);",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "a=a:one|b=b:two|2");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The scalar half of the same rule: `string` elements replaced by `int`s through the reference.
///
/// A scalar-to-scalar change needs the identical preheader conversion — the slots still stop being
/// raw `Str` pairs and start being boxed cells — so this is not a weaker case of the object shape
/// but the same one with a payload that would fit in a register.
///
/// The heap is clean. It used to be pinned at a 48-byte residual that belonged to the boxed loop
/// array, not to this rule; the ownership fixes to boxed element writes removed it.
#[test]
fn test_by_ref_foreach_value_var_takes_an_int_into_a_string_array() {
    let out = compile_and_run_with_heap_debug(
        "<?php $parts = \\explode(\",\", \"aa,bbb,cccc\");
         foreach ($parts as &$part) { $part = \\strlen($part); }
         unset($part);
         foreach ($parts as $p) { echo $p, \"|\"; }
         echo \\gettype($parts[0]);",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "2|3|4|integer");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// Control: a by-reference `foreach` that keeps the element type must NOT be boxed.
///
/// `$n = 7` over an `array<int>` joins `int` with `int`, `representation_contract` answers `None`,
/// and the loop keeps its raw element slots. Both representations now end with a clean heap and
/// print the same thing, so the representation is read from the allocation count: the twin
/// stores an `int|string` value through the reference, which boxes every element (one cell per
/// element more than the raw array needs). This is what fails if the rule ever degrades to "a
/// by-reference foreach boxes its source".
///
/// `$n = $n * 10` is deliberately NOT the control: `infer_type` answers `Mixed` for `int * int`
/// (PHP's arithmetic overflows to float), so that shape really does box — and it boxes for the
/// same reason, and with the same 48-byte residual, as `$nums[$i] = $nums[$i] * 10` written out by
/// hand, which reaches `apply_array_write_evidence` without any reference in sight. The second arm
/// pins that agreement, so a future narrowing of arithmetic inference has to move both together.
#[test]
fn test_by_ref_foreach_without_a_retype_keeps_its_element_type() {
    let out = compile_and_run_with_heap_debug(
        "<?php $nums = [1, 2, 3];
         foreach ($nums as &$n) { $n = 7; }
         unset($n);
         foreach ($nums as $x) { echo $x, \"|\"; }
         echo \\gettype($nums[0]);",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "7|7|7|integer");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
    let boxed = compile_and_run_with_heap_debug(
        "<?php $nums = [1, 2, 3];
         foreach ($nums as &$n) { $n = $argc > 5 ? \"x\" : 7; }
         unset($n);
         foreach ($nums as $x) { echo $x, \"|\"; }
         echo \\gettype($nums[0]);",
    );
    assert!(boxed.success, "program failed: {}", boxed.stderr);
    assert_eq!(boxed.stdout, out.stdout);
    assert!(
        heap_debug_allocs(&out.stderr) + 3 <= heap_debug_allocs(&boxed.stderr),
        "expected the raw array to allocate no cell per element: raw {} vs boxed {}",
        out.stderr,
        boxed.stderr
    );

    let through_reference = compile_and_run_with_heap_debug(
        "<?php $nums = [1, 2, 3];
         foreach ($nums as &$n) { $n = $n * 10; }
         unset($n);
         foreach ($nums as $x) { echo $x, \"|\"; }
         echo \\gettype($nums[0]);",
    );
    let by_hand = compile_and_run_with_heap_debug(
        "<?php $nums = [1, 2, 3];
         for ($i = 0; $i < 3; $i++) { $nums[$i] = $nums[$i] * 10; }
         foreach ($nums as $x) { echo $x, \"|\"; }
         echo \\gettype($nums[0]);",
    );
    assert!(
        through_reference.success,
        "program failed: {}",
        through_reference.stderr
    );
    assert!(by_hand.success, "program failed: {}", by_hand.stderr);
    assert_eq!(through_reference.stdout, "10|20|30|integer");
    assert_eq!(by_hand.stdout, through_reference.stdout);
}

/// The VALUE half of `error_tests::type_system::test_by_ref_foreach_value_var_retype_inside_the_body_type_checks`,
/// on the very same program.
///
/// That fixture asserts only that the checker accepts the shape, and accepting a program says
/// nothing about whether it answers what PHP answers. `php -n` prints `2CC` here — the array still
/// has two elements and both are `C` instances — and this is the assertion that would catch a
/// preheader conversion that boxed the slots but left the stores writing raw string pairs into
/// them.
///
/// The program has no `unset($chunk)`, so the value variable is still bound to the last element
/// at teardown; the heap must be clean anyway, as the `unset` form above is. It used to pin a
/// four-block residual that the teardown did not release.
#[test]
fn test_by_ref_foreach_object_retype_reads_back_as_php_does() {
    let out = compile_and_run_with_heap_debug(
        "<?php class C { public string $s = \"\"; }
         $chunks = \\explode(\",\", \"a,b\");
         foreach ($chunks as &$chunk) { $chunk = new C(); }
         echo \\count($chunks), \\get_class($chunks[0]), \\get_class($chunks[1]);",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "2CC");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// A DECLARED by-reference parameter whose own body stores a value the declaration cannot hold
/// writes that value all the way back to the caller.
///
/// PHP's reference cell is untyped: `int &$i` gates what may be BOUND to it at the call and says
/// nothing about what the body may later store through it, so `php -n` runs
/// `function adv(string $s, int &$i) { $i = \strpos($s, ":", $i); }` and prints `int(2)` then
/// `bool(false)` — the second call's `false` reaches the caller's variable.
/// `Symfony\Component\Yaml\Inline::parseMapping` is that exact shape.
///
/// elephc's cell IS the caller's frame slot, so this only works if BOTH sides use a boxed one, and
/// neither side can discover that alone — the checker's walk order does not guarantee a callee is
/// reached before its callers. `Checker::scan_widened_ref_params` decides it once over every body
/// before any is walked. Both call paths are asserted, and the `\gettype` on each is what
/// separates a correct `false` from a boxed pointer read back as an integer, which is what this
/// printed before.
#[test]
fn test_by_ref_param_widened_by_its_own_body_reaches_the_caller() {
    let out = compile_and_run_with_heap_debug(
        "<?php function adv(string $s, int &$i): void { $i = \\strpos($s, \":\", $i); }
         $p = 0; adv(\"ab:cd\", $p); echo \\var_export($p, true), \"|\", \\gettype($p), \"|\";
         $q = 0; adv(\"abcd\", $q); echo \\var_export($q, true), \"|\", \\gettype($q);",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "2|integer|false|boolean");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The same rule on a declared UNION cell, which is `ProxyHelper::exportParameters`.
///
/// `?string &$args` is already boxed, so nothing about the ABI changes here — what changes is the
/// body's BINDING, which refused `$args = \explode(", ", $args, 2)` with
/// `cannot reassign $args from string|null to array<string>` on a program `php -n` runs. Both
/// branches are exercised because they leave the parameter holding different TYPES, and the caller
/// reads each back: a string on one path, an array on the other.
#[test]
fn test_by_ref_param_widened_from_a_nullable_union_reaches_the_caller() {
    let out = compile_and_run_with_heap_debug(
        "<?php
         function build(int $n, ?string &$args = null): string {
             $args = \"\";
             for ($k = 0; $k < $n; $k++) { $args .= \"p\" . $k . \", \"; }
             if (0 === $n) { $args = \"none\"; } else { $args = \\explode(\", \", $args, 2); }
             return \"sig\" . $n;
         }
         $a = null; echo build(0, $a), \"=\", \\gettype($a), \":\", $a, \"|\";
         $b = null; echo build(2, $b), \"=\", \\gettype($b), \":\", \\count($b), \":\", $b[0];",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "sig0=string:none|sig2=array:2:p0");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// A widened by-reference parameter LENT on to another by-reference parameter keeps its own cell.
///
/// `Inline::parseMapping` hands `$i` to `parseScalar(…, int &$i)` and then stores `strpos`'s
/// `int|false` into it. Binding `$i` to the callee's declared `int` after that call — which is
/// what the by-reference argument effect does for an ordinary local, and rightly, since the
/// adapter writes a concrete value back — typed every read below the call against a
/// representation the slot does not have, and made the store eleven lines later
/// `cannot reassign $i from int to int|false` again.
///
/// The `mixed &$i` twin is the same program with the decision spelled out by hand, and it is
/// asserted to agree BYTE FOR BYTE, output and heap alike. That is the control the widening needs:
/// it claims to reproduce a declaration PHP already lets you write, so the two must be
/// indistinguishable, and both now end with a clean heap: the by-reference cell the caller's `$i`
/// kept (8 blocks / 384 bytes once pinned here as the boxed-cell path's residual) is released.
#[test]
fn test_widened_by_ref_param_lent_to_another_matches_its_hand_written_twin() {
    let program = |declared: &str| {
        format!(
            "<?php
             class Inline {{
                 private static function parseScalar(string $m, int &$i = 0): string {{
                     $start = $i;
                     while ($i < \\strlen($m) && \":\" !== $m[$i]) {{ ++$i; }}
                     return \\substr($m, $start, $i - $start);
                 }}
                 public static function parseMapping(string $m, {declared} &$i = 0): array {{
                     $out = [];
                     $len = \\strlen($m);
                     while ($i < $len) {{
                         $key = self::parseScalar($m, $i);
                         if (false === $i = \\strpos($m, \":\", $i)) {{ break; }}
                         $out[] = $key;
                         ++$i;
                     }}
                     return $out;
                 }}
             }}
             $i = 0;
             echo \\implode(\",\", Inline::parseMapping(\"aa:bb:cc\", $i)), \"|\", \\var_export($i, true), \"|\", \\gettype($i);"
        )
    };
    let widened = compile_and_run_with_heap_debug(&program("int"));
    let hand_written = compile_and_run_with_heap_debug(&program("mixed"));
    assert!(widened.success, "program failed: {}", widened.stderr);
    assert!(
        hand_written.success,
        "program failed: {}",
        hand_written.stderr
    );
    assert_eq!(widened.stdout, "aa,bb|false|boolean");
    assert_eq!(hand_written.stdout, widened.stdout);
    assert!(
        widened
            .stderr
            .contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        widened.stderr
    );
    assert!(
        hand_written
            .stderr
            .contains("HEAP DEBUG: leak summary: clean"),
        "the hand-written twin must end as clean, got: {}",
        hand_written.stderr
    );
}

/// Every reader a CALLER can apply to an array a retyped local filled agrees with `php -n`.
///
/// `$out = []; $e = $this; while ($e = $e->getP()) { $out[] = $e; }` is
/// `Symfony\Component\ErrorHandler\Exception\FlattenException::getAllPrevious()` verbatim. The
/// loop header retypes `$e` from `N` to `N|null`, which boxes its frame slot; the checker then
/// narrows `$e` back to `N` for the loop body, which is right as a PHP type and wrong as a
/// REPRESENTATION. Typing the pushed element from the narrowed view left the method returning
/// `array<mixed>` — EIR lowering runs `__rt_array_to_mixed` on `$out`, and reading the emitted IR
/// is how that was confirmed — while the inferred return type every CALLER compiles against still
/// said `array<N>`.
///
/// The fixture is every reader, not one, because that is what decided the level of the fix.
/// Measured against `php -n` on the tree before it, with the per-reader `foreach` dispatch that
/// preceded it already in place: `foreach` (value and key/value), `count`, `$r[0]->label`,
/// `array_search`, `end`/`reset`, `array_reverse`, `json_encode`, `print_r`, an `array`-typed
/// parameter and an `array` property were already right, and SEVEN were not — a by-reference
/// `foreach`, `array_pop`, `array_shift`, `array_map`, `array_filter`, `array_merge` and an
/// append-then-read all read raw object pointers out of an array of cells. Six of the seven
/// printed empty labels, `array_filter` answered `2` where PHP answers `1`, and none of them
/// crashed: the class of failure was SILENT. Seven readers is what says the fix belongs at the
/// return boundary rather than in each reader.
///
/// `array_merge([$this], $r)` is `FlattenException::toArray()`'s exact shape and the one this
/// fixture would most easily lose: `2c662c5e0c` had just made that call COMPILE, which turned a
/// refusal into a silently empty label.
///
/// Heap: clean. It was 1 block / 48 bytes -- the returned array, never released at exit -- and
/// before that 8 blocks / 416 bytes: passing `$a`/`$b` into the `?N $p`
/// constructor parameter boxes each for the Mixed ABI and runs the nullable nominal guard over
/// that box, which FORWARDS the same cell; the post-call cleanup asked only about the argument
/// itself and released nothing, so all 3 chain links leaked their boxed guard cell (7 blocks / 368
/// bytes even with no accessor call at all). Fixed by releasing the argument expression's own box
/// when the guard forwards it (`LoweringContext::owning_box_behind_borrowed_nominal_guard`).
#[test]
fn test_a_retyped_locals_boxed_slot_is_visible_in_the_arrays_it_fills() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class N {
    public string $label;
    public ?N $p;
    public function __construct(string $label, ?N $p) { $this->label = $label; $this->p = $p; }
    public function getP(): ?N { return $this->p; }
    public function getAllPrevious(): array {
        $out = [];
        $e = $this;
        while ($e = $e->getP()) { $out[] = $e; }
        return $out;
    }
}
$a = new N("a" . $argc, null);
$b = new N("b", $a);
$c = new N("c", $b);
$r = $c->getAllPrevious();
$parts = [];
foreach ($r as $n) { $parts[] = $n->label; }
echo "foreach=", implode(",", $parts), "\n";
foreach ($r as $k => $n) { echo "kv=", $k, ":", $n->label, "\n"; }
echo "count=", count($r), "\n";
echo "index=", $r[0]->label, ",", $r[1]->label, "\n";
echo "search=", var_export(array_search($a, $r, true), true), "\n";
$labels = array_map(function (N $x): string { return $x->label; }, $r);
echo "map=", implode(",", $labels), "\n";
$kept = array_filter($r, function (N $x): bool { return $x->label !== "b"; });
echo "filter=", count($kept), ":", implode(",", array_map(function (N $x): string { return $x->label; }, $kept)), "\n";
$all = array_merge([$c], $r);
$m = [];
foreach ($all as $x) { $m[] = $x->label; }
echo "merge=", implode(",", $m), "\n";
$rev = array_reverse($r);
$rv = [];
foreach ($rev as $x) { $rv[] = $x->label; }
echo "reverse=", implode(",", $rv), "\n";
echo "json=", json_encode($r), "\n";
$copy = $r;
$popped = array_pop($copy);
echo "pop=", $popped->label, ":", count($copy), "\n";
$copy2 = $r;
$shifted = array_shift($copy2);
echo "shift=", $shifted->label, ":", count($copy2), "\n";
$last = end($r);
$first = reset($r);
echo "ends=", $last->label, ",", $first->label, "\n";
$appended = $r;
$appended[] = $c;
$ap = [];
foreach ($appended as $x) { $ap[] = $x->label; }
echo "append=", implode(",", $ap), "\n";
foreach ($r as &$n) { echo "byref=", $n->label, "\n"; }
unset($n);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "foreach=b,a1\n\
         kv=0:b\n\
         kv=1:a1\n\
         count=2\n\
         index=b,a1\n\
         search=1\n\
         map=b,a1\n\
         filter=1:a1\n\
         merge=c,b,a1\n\
         reverse=a1,b\n\
         json=[{\"label\":\"b\",\"p\":{\"label\":\"a1\",\"p\":null}},{\"label\":\"a1\",\"p\":null}]\n\
         pop=a1:1\n\
         shift=b:1\n\
         ends=a1,b\n\
         append=b,a1,c\n\
         byref=b\n\
         byref=a1\n"
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap (the chain-building leak is fixed), got: {}",
        out.stderr
    );
}

/// The same rule for an INDEXED element write, which is the other statement form that stores a
/// value into a local array.
///
/// `$out[$i] = $e` reaches a different checker entry point from `$out[] = $e`
/// (`check_array_assign` rather than `check_array_push`) and had to be corrected there too, or the
/// FlattenException shape written with an explicit cursor would keep the old, silent answer. The
/// readers here are the two that failed most loudly in the append form: a closure typed `N` and
/// `array_pop`.
#[test]
fn test_an_indexed_element_write_from_a_retyped_local_boxes_the_array_too() {
    let out = compile_and_run(
        r#"<?php
class N {
    public string $label;
    public ?N $p;
    public function __construct(string $label, ?N $p) { $this->label = $label; $this->p = $p; }
    public function getP(): ?N { return $this->p; }
    public function indexedPrevious(): array {
        $out = [];
        $i = 0;
        $e = $this;
        while ($e = $e->getP()) { $out[$i] = $e; $i = $i + 1; }
        return $out;
    }
}
$a = new N("a" . $argc, null);
$b = new N("b", $a);
$c = new N("c", $b);
$r = $c->indexedPrevious();
echo "count=", count($r), "\n";
$labels = array_map(function (N $x): string { return $x->label; }, $r);
echo "map=", implode(",", $labels), "\n";
$popped = array_pop($r);
echo "pop=", $popped->label, "\n";
"#,
    );
    assert_eq!(out, "count=2\nmap=b,a1\npop=a1\n");
}

/// Control: a loop local that keeps ONE representation leaves its array packed.
///
/// This is what fails if the rule ever degrades to "a value stored into an array is boxed". `$i`
/// is an `int` on every path, so nothing retypes it and the array stays `array<int>`. Both
/// spellings now end with a clean heap, so the representation is read from the allocation count:
/// the twin below stores an `int|string` element, which boxes every element -- one more
/// allocation per element than the packed array needs -- while printing the same thing. Five
/// elements, because the twin's counter feeds a `%` and no longer boxes since b6bdd9292d: its
/// remaining margin over the packed array is the elements alone.
#[test]
fn test_a_loop_local_that_keeps_its_type_leaves_its_array_packed() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function evens(int $n): array {
    $out = [];
    $i = 0;
    while ($i < $n) { $out[] = $i * 2; $i = $i + 1; }
    return $out;
}
$r = evens($argc + 4);
echo implode(",", $r), "|", count($r), "|", gettype($r[0]);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "0,2,4,6,8|5|integer");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap: {}",
        out.stderr
    );
    let boxed = compile_and_run_with_heap_debug(
        r#"<?php
function evens(int $n): array {
    $out = [];
    $i = 0;
    while ($i < $n) { $out[] = $i % 2 === 0 ? $i * 2 : (string) ($i * 2); $i = $i + 1; }
    return $out;
}
$r = evens($argc + 4);
echo implode(",", $r), "|", count($r), "|", gettype($r[0]);
"#,
    );
    assert!(boxed.success, "program failed: {}", boxed.stderr);
    assert_eq!(boxed.stdout, "0,2,4,6,8|5|integer");
    let allocs = |stderr: &str| -> usize {
        stderr
            .split("allocs=")
            .nth(1)
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|count| count.parse().ok())
            .expect("heap-debug allocation count")
    };
    assert!(
        allocs(&out.stderr) + 3 <= allocs(&boxed.stderr),
        "expected the packed array to allocate no cell per element: packed {} vs boxed {}",
        out.stderr,
        boxed.stderr
    );
}

/// Control: a by-reference parameter whose body keeps the declaration's representation is NOT
/// widened, and a caller that never sees a wider value keeps reading it concretely.
///
/// `$i = \strlen($s)` stores an `int` into an `int` cell, so `merged_assignment_type` keeps `Int`
/// and the pre-pass records nothing — this fixture is what fails if the rule ever degrades to
/// "any assignment to a by-reference parameter boxes it". Both representations now end with a
/// clean heap, so the representation is read from the allocation count: the twin stores an
/// `int|false` value, which widens the cell to a boxed `Mixed` and allocates for it while printing
/// the same thing.
#[test]
fn test_by_ref_param_that_keeps_its_type_is_not_widened() {
    let out = compile_and_run_with_heap_debug(
        "<?php function measure(string $s, int &$i): void { $i = \\strlen($s); }
         $n = 0; measure(\"abcd\", $n); echo $n, \"|\", \\gettype($n);",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "4|integer");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
    let widened = compile_and_run_with_heap_debug(
        "<?php function measure(string $s, int &$i): void { $i = \\strlen($s) > 99 ? false : \\strlen($s); }
         $n = 0; measure(\"abcd\", $n); echo $n, \"|\", \\gettype($n);",
    );
    assert!(widened.success, "program failed: {}", widened.stderr);
    assert_eq!(widened.stdout, out.stdout);
    assert!(
        heap_debug_allocs(&out.stderr) < heap_debug_allocs(&widened.stderr),
        "expected the unwidened cell to allocate no box: unwidened {} vs widened {}",
        out.stderr,
        widened.stderr
    );
}

/// Reads the `allocs=` count from a heap-debug summary on stderr.
fn heap_debug_allocs(stderr: &str) -> usize {
    stderr
        .split("allocs=")
        .nth(1)
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|count| count.parse().ok())
        .expect("heap-debug allocation count")
}

/// Verifies a local that holds `false` on one path and an `int` on another keeps both types.
///
/// Regression: the frame slot widened `bool` into `int` (same I64 storage), so below a branch that
/// something kept from being duplicated into its arms, `var_dump($p)` printed `int(0)` for php's
/// `bool(false)` and `$p === false` answered false. The second branch is what keeps the tail
/// shared. Expected output is php 8.5's.
#[test]
fn test_bool_and_int_on_different_paths_keep_their_types() {
    let out = compile_and_run(
        r#"<?php
$p = false;
if ($argc > 5) {
    $p = 3;
}
var_dump($p, $p === false);
$t = true;
if ($argc > 5) {
    $t = 5;
}
var_dump($t);
$q = 1;
if ($argc > 6) {
    $q = 2;
}
echo $q;
"#,
    );
    assert_eq!(out, "bool(false)\nbool(true)\nbool(true)\n1");
}

/// Issue #857: a PHP parameter TYPE HINT constrains the incoming argument, not the local. A
/// typed parameter reassigned to another PHP type takes the ordinary retype-to-fresh-slot
/// path, exactly as an untyped local does; it used to be rejected outright with
/// `cannot reassign $value from float to string`.
#[test]
fn test_typed_param_retypes_to_a_fresh_slot() {
    let out = compile_and_run(
        "<?php function format(float $value): string { $value = (string) $value; return $value; } echo format($argc + 0.5);",
    );
    assert_eq!(out, "1.5");
}

/// The retyped parameter's fresh slot owns its heap value alone: the entry-typed slot must be
/// abandoned rather than widened, or the string allocation leaks once per call.
#[test]
fn test_typed_param_retype_leaves_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(
        "<?php function label(int $n): string { $n = \"n=\" . $n; return $n; } echo label($argc);",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "n=1");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// The retype runs in the other direction too: an owned heap parameter released at the rebind,
/// not leaked past the int store.
#[test]
fn test_typed_string_param_retyped_to_int_leaves_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(
        "<?php function len(string $s): int { $s = strlen($s); return $s; } echo len(\"ciao\" . $argc);",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "5");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// `unset()` of a typed parameter followed by a rebind at another type behaves like any other
/// killable local, and the abandoned entry slot is released.
#[test]
fn test_typed_param_unset_then_rebind_leaves_a_clean_heap() {
    let out = compile_and_run_with_heap_debug(
        "<?php function f(string $a): string { unset($a); $a = 7; return \"v\" . $a; } echo f(\"x\" . $argc);",
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "v7");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// Unsetting an incoming reference detaches only the callee's name before a fresh local rebind.
#[test]
fn test_unset_detaches_incoming_reference_parameters_and_captures() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function rebind_untyped(&$value): string {
    unset($value);
    $value = "local";
    return $value;
}
function rebind_typed(string &$value): int {
    unset($value);
    $value = 7;
    return $value;
}
$untyped = "caller" . $argc;
$typed = "typed" . $argc;
$captured = "outer" . $argc;
$callback = function () use (&$captured): string {
    unset($captured);
    $captured = "inner";
    return $captured;
};
echo rebind_untyped($untyped), "|", $untyped, "|";
echo rebind_typed($typed), "|", $typed, "|";
echo $callback(), "|", $captured;
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "local|caller1|7|typed1|inner|outer1");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// A conditional unset selects raw local storage only on the path that detached the caller cell.
#[test]
fn test_conditional_unset_of_incoming_reference_uses_runtime_binding_state() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function maybe_rebind(string &$value, bool $detach): void {
    if ($detach) {
        unset($value);
    }
    $value = "local";
}
$detached = "detached" . $argc;
$attached = "attached" . $argc;
maybe_rebind($detached, true);
maybe_rebind($attached, false);
echo $detached, "|", $attached;
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "detached1|local");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// A typed parameter of a METHOD takes the same path — `method_pass` seeds its own binding
/// scope, so the parameter exclusion had to be lifted there too.
#[test]
fn test_typed_method_param_retypes() {
    let out = compile_and_run(
        "<?php class F { public function run(float $v): string { $v = (string) $v; return $v; } } echo (new F())->run($argc + 0.5);",
    );
    assert_eq!(out, "1.5");
}

/// A typed CLOSURE parameter likewise: closure bodies seed their scope through a third site.
#[test]
fn test_typed_closure_param_retypes() {
    let out = compile_and_run(
        "<?php $f = function (float $v): string { $v = (string) $v; return $v; }; echo $f($argc + 0.5);",
    );
    assert_eq!(out, "1.5");
}

/// A promoted constructor property is a parameter AND a property. Retyping the local must not
/// disturb the property, which promotion assigned from the incoming argument on entry.
#[test]
fn test_promoted_param_retype_leaves_the_property_alone() {
    let out = compile_and_run(
        "<?php class B { public function __construct(public int $n) { $n = \"s\" . $n; } } echo (new B($argc))->n;",
    );
    assert_eq!(out, "1");
}

/// A `global`-declared local takes a value of another type and the top level sees it.
///
/// The global's shared cell is boxed, so the retype is an ordinary store through that cell rather
/// than a widening of storage this frame does not own. php prints `x|string` then `string(1) "x"`.
#[test]
fn test_global_bound_local_retype_reaches_the_global() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php $g = 1; function f() { global $g; $g = "x"; } f(); echo $g, "|", gettype($g), "\n"; $g = 7; f(); var_dump($g);"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "x|string\nstring(1) \"x\"\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected a clean heap, got: {}",
        out.stderr
    );
}

/// Normalized method lookup preserves null reference storage for instance, inherited and static calls.
#[test]
fn test_mixed_storage_method_candidate_lookup_case_insensitive() {
    let out = compile_and_run(r#"<?php
class StorageInstanceTarget {
    public function MuTaTe(&$value) { $value = 'instance'; }
}
class StorageInheritedTarget extends StorageInstanceTarget {}
class StorageStaticTarget {
    public static function MuTaTe(&$value) { $value = 'static'; }
}
function scan_instance_storage($receiver) {
    $value = null;
    $receiver->mUtAtE($value);
    return $value;
}
function scan_static_storage() {
    $value = null;
    StorageStaticTarget::mUtAtE($value);
    return $value;
}
echo scan_instance_storage(new StorageInheritedTarget()), '|', scan_static_storage();
"#);
    assert_eq!(out, "instance|static");
}
