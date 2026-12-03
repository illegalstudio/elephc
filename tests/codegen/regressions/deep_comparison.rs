//! Purpose:
//! Regression tests for `==` and `===` over deeply nested and cyclic values. `==` used to
//! answer "not equal" for two equal arrays nested more than 256 levels, and `===` overflowed
//! the native stack near 50k levels.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Expected stdout is real `php` 8.5 output for the same fixtures, including the two
//!   `Error` messages, which php raises as ordinary catchable errors.
//! - The comparisons run inside closures invoked through a helper so the operands stay
//!   runtime values; a folded comparison would not reach the runtime walkers.
//! - The deep fixtures nest 200k levels, beyond what an 8 MiB stack can compare, so the
//!   `Error` is certain rather than timing-dependent.

use crate::support::compile_and_run_capture_with_heap_size;

/// Heap large enough to hold three 200k-level arrays at once.
const DEEP_HEAP_BYTES: usize = 512 * 1024 * 1024;

/// Shared fixture: builds three nested arrays (two equal, one different) and a pair of
/// self-referencing objects, then reports each comparison or the `Error` it raised.
const FIXTURE: &str = r#"
class Box { public $self = null; public int $v = 1; }

$a = [1]; $b = [1]; $c = [2];
for ($i = 0; $i < $depth; $i++) { $a = [$a]; $b = [$b]; $c = [$c]; }

function report(string $label, callable $compare): void
{
    try {
        $value = $compare();
        echo $label, "=", var_export($value, true), "\n";
    } catch (Error $e) {
        echo $label, " threw ", get_class($e), ": ", $e->getMessage(), "\n";
    }
}

report("loose equal", fn() => $a == $b);
report("loose different", fn() => $a == $c);
report("strict equal", fn() => $a === $b);
report("strict different", fn() => $a === $c);
report("not equal", fn() => $a != $c);

$x = new Box(); $x->self = $x;
$y = new Box(); $y->self = $y;
report("cyclic objects", fn() => $x == $y);
report("after the errors", fn() => [1, [2]] == [1, [2]]);
echo "done\n";
"#;

/// Compiles the shared fixture at `depth` and returns its stdout, failing with the
/// program's stderr and exit status when it did not succeed.
fn compare_at(depth: usize) -> String {
    let source = format!("<?php\n$depth = $argc > 5 ? 1 : {depth};\n{FIXTURE}");
    let out = compile_and_run_capture_with_heap_size(&source, DEEP_HEAP_BYTES);
    assert!(out.success, "status: {:?}\nstderr: {}", out.status, out.stderr);
    out.stdout
}

/// Verifies that arrays nested 5000 levels compare by value: beyond the old 256-level
/// cap, where `==` reported two equal arrays as different.
#[test]
fn test_arrays_nested_past_the_old_cap_compare_by_value() {
    assert_eq!(
        compare_at(5000),
        "loose equal=true\n\
         loose different=false\n\
         strict equal=true\n\
         strict different=false\n\
         not equal=true\n\
         cyclic objects threw Error: Nesting level too deep - recursive dependency?\n\
         after the errors=true\n\
         done\n"
    );
}

/// Verifies that comparisons too deep for the native stack raise PHP's catchable
/// comparison `Error` for `==`, `===`, and `!=` instead of crashing or answering wrongly,
/// and that the runtime keeps comparing correctly afterwards.
#[test]
fn test_comparisons_beyond_the_stack_raise_the_php_error() {
    let stack = "Error: Maximum call stack size reached during comparison";
    assert_eq!(
        compare_at(200_000),
        format!(
            "loose equal threw {stack}\n\
             loose different threw {stack}\n\
             strict equal threw {stack}\n\
             strict different threw {stack}\n\
             not equal threw {stack}\n\
             cyclic objects threw Error: Nesting level too deep - recursive dependency?\n\
             after the errors=true\n\
             done\n"
        )
    );
}

/// Verifies the cycle test on longer cycles and on shared, non-cyclic graphs: a ring of
/// several objects is a cycle, while the same object reached twice through different
/// properties is not.
#[test]
fn test_cycle_detection_spans_long_rings_and_ignores_shared_children() {
    let source = r#"<?php
class Link { public $next = null; public $other = null; public int $v = 1; }

function ring(int $n): Link
{
    $first = new Link(); $cur = $first;
    for ($i = 1; $i < $n; $i++) { $nx = new Link(); $cur->next = $nx; $cur = $nx; }
    $cur->next = $first;
    return $first;
}

function report(string $label, callable $compare): void
{
    try {
        $value = $compare();
        echo $label, "=", var_export($value, true), "\n";
    } catch (Error $e) {
        echo $label, " threw ", $e->getMessage(), "\n";
    }
}

foreach ([2, 7, 100] as $n) {
    $p = ring($n); $q = ring($n);
    report("ring of $n", fn() => $p == $q);
}

$shared = new Link();
$l = new Link(); $l->next = $shared; $l->other = $shared;
$r = new Link(); $r->next = new Link(); $r->other = new Link();
report("shared child", fn() => $l == $r);

$chainA = null; $chainB = null;
for ($i = 0; $i < 3000; $i++) {
    $na = new Link(); $na->next = $chainA; $chainA = $na;
    $nb = new Link(); $nb->next = $chainB; $chainB = $nb;
}
report("long chains", fn() => $chainA == $chainB);
"#;
    let out = compile_and_run_capture_with_heap_size(source, DEEP_HEAP_BYTES);
    assert!(out.success, "status: {:?}\nstderr: {}", out.status, out.stderr);
    let nesting = "Nesting level too deep - recursive dependency?";
    assert_eq!(
        out.stdout,
        format!(
            "ring of 2 threw {nesting}\n\
             ring of 7 threw {nesting}\n\
             ring of 100 threw {nesting}\n\
             shared child=true\n\
             long chains=true\n"
        )
    );
}
