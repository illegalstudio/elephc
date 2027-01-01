//! Purpose:
//! Verifies `self::`, `parent::` and `static::` inside closures created in static methods.
//!
//! Called from:
//! - The runtime GC codegen integration suite.
//!
//! Key details:
//! - Such a closure has no `$this` and its symbol does not name the class, so the class comes
//!   from the closure's recorded lexical scope.

use crate::support::*;

/// Asserts the output of a program and that it releases every heap block.
fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected, "wrong output for: {source}");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "leaked for: {source}\n{}",
        out.stderr
    );
}

/// Static members, private ones included, resolve against the class that contains the closure.
#[test]
fn test_closures_in_static_methods_resolve_self_and_parent() {
    assert_clean(
        r#"<?php
class Base {
    const K = 4; private static $m = [1.5]; public static $c = 0;
    static function name() { return "base"; } private static function twice($x) { return $x * 2; }
    static function reader() { return fn($k) => [self::$m[$k], self::K, self::name(), ++self::$c]; }
    static function nested() { return function () { return fn() => self::name(); }; }
    static function doubled(array $v) { return array_map(fn($x) => self::twice($x), $v); }
}
class Child extends Base {
    static function name() { return "child"; }
    static function both() { return fn() => parent::name() . "/" . self::name() . "/" . static::name(); }
}
class Last extends Child { static function name() { return "last"; } }
echo json_encode([(Base::reader())(0), (Child::reader())(0), ((Base::nested())())(), Base::doubled([1, 2]), (Child::both())(), (Last::both())()]), "\n";
"#,
        r#"[[1.5,4,"base",1],[1.5,4,"base",2],"base",[2,4],"base\/child\/child","base\/child\/last"]
"#,
    );
}
