//! Purpose:
//! An override that appends optional parameters, called through its ancestor or an interface,
//! sees php's defaults, `func_num_args()` and `func_get_args()`.
//!
//! Called from:
//! - `cargo test` through the codegen integration-test harness.
//!
//! Key details:
//! - The retired-slot adapter forwards the caller's own argument count; a count below the
//!   required parameters must not be lowered as a call (the backend refused it as a short ABI).
//! - Oracle: every expected text below is `php -n` output.

use crate::support::*;

const WIDENING: &str = r#"<?php
interface Loader { public function load(mixed $r, ?string $t = null); }
class Base implements Loader {
    public function load(mixed $r, ?string $t = null) { return "Base"; }
}
class Wide extends Base {
    public function load(mixed $r, ?string $t = null, bool $ignore = false, ?string $src = null, $exclude = null): mixed {
        return func_num_args() . json_encode(func_get_args()) . var_export($ignore, true) . var_export($src, true);
    }
}
class Plain extends Base {
    public function load(mixed $r, ?string $t = null, int $n = 7): mixed {
        return "plain" . $n;
    }
}
function viaParent(Base $b, int $k) {
    return $k === 0 ? $b->load(1) : $b->load(1, "x");
}
function viaInterface(Loader $l, int $k) {
    return $k === 0 ? $l->load(2) : $l->load(2, "y");
}
$w = new Wide;
$p = new Plain;
echo viaParent($w, 0), "\n", viaParent($w, $argc), "\n";
echo viaInterface($w, 0), "\n", viaInterface($w, $argc), "\n";
echo viaParent($p, 0), "\n", viaInterface($p, $argc), "\n";
echo $w->load(3), "\n", $w->load(3, "a", true), "\n", $w->load(3, "a", true, "s", [1]), "\n";
echo $p->load(4), "\n", $p->load(4, null, 9), "\n";
"#;

/// An override counting its arguments, reached through the parent type, an interface and its own
/// type, sees the caller's count and list; an override without a counter sees its defaults.
#[test]
fn test_widened_override_defaults_and_argument_counts() {
    let out = compile_and_run(WIDENING);
    assert_eq!(
        out,
        "1[1]falseNULL\n2[1,\"x\"]falseNULL\n1[2]falseNULL\n2[2,\"y\"]falseNULL\n\
         plain7\nplain7\n1[3]falseNULL\n3[3,\"a\",true]trueNULL\n\
         5[3,\"a\",true,\"s\",[1]]true's'\nplain7\nplain9\n"
    );
}

/// A parent with two required parameters ahead of an optional one: the adapter's lower counts
/// are unreachable and must still compile.
#[test]
fn test_widened_override_behind_required_prefix_with_counter() {
    let out = compile_and_run(
        r#"<?php
class A { public function m(int $a, int $b, int $c = 3) { return "A"; } }
class B extends A {
    public function m(int $a, int $b, int $c = 3, int $d = 4, int $e = 5): int {
        return func_num_args() * 1000 + $a + $b + $c + $d + $e;
    }
}
function call(A $x, int $k) { return $k === 0 ? $x->m(1, 2) : $x->m(1, 2, 10); }
echo call(new B, 0), " ", call(new B, $argc), "\n";
"#,
    );
    // php -n: 2 args -> 2000 + 1+2+3+4+5 = 2015; 3 args -> 3000 + 1+2+10+4+5 = 3022
    assert_eq!(out, "2015 3022\n");
}
