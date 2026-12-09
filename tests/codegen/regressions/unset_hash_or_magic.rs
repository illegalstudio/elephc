//! Purpose:
//! Regression tests for `unset($receiver->name)` on a class that keeps undeclared names in a
//! per-instance hash AND declares `__unset`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - php removes a dynamic entry the object holds and asks `__unset` only for a name it does not
//!   hold, whatever expression produced the receiver. The expected output is what `php -n` prints
//!   (its dynamic-property deprecations go to a different stream and are not compared).
//! - The run must be heap-debug clean: the receiver is evaluated once and released.

use crate::support::*;

/// A local, a property chain, a method result, an array element, a static property, a static
/// method result and a call result, each unset twice where an entry exists.
#[test]
fn test_unset_removes_a_dynamic_entry_before_asking_unset_for_every_receiver_shape() {
    let out = compile_and_run_with_heap_debug(
        r####"<?php
class H {
    public $decl = 1;
    public function __unset($n) { echo "magic $n\n"; }
}
class Holder {
    public $h;
    public static $s;
    public $list = [];
    public function get() { return $this->h; }
    public static function st() { return self::$s; }
}
function mk() { echo "mk\n"; $h = new H; $h->dyn = 1; return $h; }
$o = new Holder;
$o->h = mk();
$o->list[0] = mk();
Holder::$s = mk();
unset($o->h->dyn);
unset($o->h->dyn);
unset($o->get()->other);
$o->get()->dyn2 = 5;
unset($o->get()->dyn2);
unset($o->get()->dyn2);
$o->list[0]->dyn3 = 7;
unset($o->list[0]->dyn3);
unset($o->list[0]->dyn3);
Holder::$s->dyn4 = 1;
unset(Holder::$s->dyn4);
unset(Holder::$s->dyn4);
unset(Holder::st()->dyn5);
$x = mk();
$x->dyn6 = 1;
unset($x->dyn6, $x->dyn6);
echo json_encode(get_object_vars($x)), "\n";
unset(mk()->nothing);
"####,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "mk\nmk\nmk\nmagic dyn\nmagic other\nmagic dyn2\nmagic dyn3\nmagic dyn4\nmagic dyn5\nmk\nmagic dyn6\n{\"decl\":1,\"dyn\":1}\nmk\nmagic nothing\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
