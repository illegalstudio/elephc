//! Purpose:
//! Checks that the synthesized `__call` argument array is released after the call when classes
//! with different `__call` signatures take part in the runtime dispatch.
//!
//! Called from:
//! - The runtime GC codegen tests.
//!
//! Key details:
//! - A dynamic `new $class` keeps the builtin classes in the program, `FFI::__call` included,
//!   so the boxed receiver has no signature that every candidate shares.

use crate::support::compile_and_run_with_heap_debug;

/// Compiles and runs `source`, asserting its stdout and a clean heap-debug leak summary.
fn assert_clean_heap(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A magic call and a dynamic construction in one program release the argument array.
#[test]
fn test_magic_call_with_dynamic_new_releases_argument_array() {
    assert_clean_heap(
        r#"<?php
class C0 {
    function __call($n, $a) { echo $n, count($a); }
    function __construct($x) { echo $x; }
}
$c = new C0(1);
$c->zip("a");
$cl = C0::class;
new $cl("dyn");
"#,
        "1zip1dyn",
    );
}

/// An unrelated class whose `__call` result cannot be analyzed does not suppress the release.
/// No dynamic construction is involved.
#[test]
fn test_magic_call_with_unanalyzable_sibling_releases_argument_array() {
    assert_clean_heap(
        r#"<?php
function same($x) { return $x; }
class Forwarder {
    function __call(string $n, array $a): mixed { $f = "same"; return $f($a); }
}
class Printer {
    function __call($n, $a) { echo $n, count($a); }
}
$forwarder = new Forwarder();
echo count($forwarder->first("z"));
$printer = new Printer();
$printer->second("a", "b");
"#,
        "1second2",
    );
}

/// A hook that returns its argument array keeps the result alive after the caller's release,
/// with the hook declared by the receiver class or only by a descendant.
#[test]
fn test_magic_call_returning_its_arguments_keeps_the_result() {
    assert_clean_heap(
        r#"<?php
class Base {}
class Echoing extends Base { function __call($n, $a) { return $a; } }
function relay(Base $b, string $value) { return $b->any($value, "tail"); }
$name = Echoing::class;
$object = new $name();
for ($i = 0; $i < 3; $i++) {
    $first = $object->direct("d" . $i);
    $second = relay($object, "r" . $i);
    echo $first[0], $second[0], $second[1], "|";
}
"#,
        "d0r0tail|d1r1tail|d2r2tail|",
    );
}
