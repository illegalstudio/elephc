//! Purpose:
//! Regressions for `unserialize` reached only through a callable spelling, never a direct call:
//! the class its payload names must still be a class of the program.
//!
//! Called from:
//! - The `serialize` codegen integration test module.
//!
//! Key details:
//! - The classes kept for hydration by name were decided from the lowered direct calls of the
//!   runtime unserializer, so `array_map('unserialize', ...)` produced `__PHP_Incomplete_Class`
//!   for a class the program declares. The checker's own walk already saw those spellings (it
//!   typed the untyped properties `mixed` for them); both now ask the same predicate
//!   (`types::hydration::expr_names_unserialize`), and the lowered module carries the
//!   checker's answer (`Module::can_hydrate_objects`).
//! - Every expected output was produced by the local `php` binary from the same source.

use crate::support::*;

/// The reproduction: a string callable handed to `array_map`.
#[test]
fn test_array_map_with_the_unserialize_string_finds_the_declared_class() {
    let out = compile_and_run(
        r#"<?php
class P { public $x = 1; }
var_dump(array_map('unserialize', ['O:1:"P":1:{s:1:"x";i:9;}']));
"#,
    );
    assert_eq!(
        out,
        concat!(
            "array(1) {\n",
            "  [0]=>\n",
            "  object(P)#1 (1) {\n",
            "    [\"x\"]=>\n",
            "    int(9)\n",
            "  }\n",
            "}\n",
        )
    );
}

/// A literal concatenation and a leading backslash name the same function.
#[test]
fn test_concatenated_and_namespaced_unserialize_names_find_the_declared_class() {
    let out = compile_and_run(
        r#"<?php
class P { public $x = 1; }
var_dump(array_map('un' . 'serialize', ['O:1:"P":1:{s:1:"x";i:9;}'])[0]->x);
var_dump(array_map('\\unserialize', ['O:1:"P":1:{s:1:"x";i:3;}'])[0]->x);
"#,
    );
    assert_eq!(out, "int(9)\nint(3)\n");
}

/// A first-class callable stored in a variable, `call_user_func`, `call_user_func_array` and a
/// variable holding the name.
#[test]
fn test_first_class_callable_and_call_user_func_find_the_declared_class() {
    let out = compile_and_run(
        r#"<?php
class P { public $x = 1; }
$f = unserialize(...);
var_dump($f('O:1:"P":1:{s:1:"x";i:9;}')->x);
var_dump(call_user_func('unserialize', 'O:1:"P":1:{s:1:"x";i:8;}')->x);
$g = 'unserialize';
var_dump($g('O:1:"P":1:{s:1:"x";i:2;}')->x);
var_dump(call_user_func_array($g, ['O:1:"P":1:{s:1:"x";i:4;}'])->x);
"#,
    );
    assert_eq!(out, "int(9)\nint(8)\nint(2)\nint(4)\n");
}

/// `__wakeup` and `__unserialize` run for an object built through the callable spelling, and a
/// class the program does not declare stays `__PHP_Incomplete_Class`.
#[test]
fn test_magic_hooks_and_incomplete_class_through_the_callable_spelling() {
    let out = compile_and_run(
        r#"<?php
class W { public $x = 1; public function __wakeup() { echo "wakeup\n"; $this->x++; } }
class U { public $x = 1; public function __serialize(): array { return ['x' => $this->x]; } public function __unserialize(array $d): void { echo "unserialize\n"; $this->x = $d['x'] + 100; } }
$a = serialize(new W);
$b = serialize(new U);
foreach (array_map('unserialize', [$a, $b, 'O:8:"Missing1":0:{}']) as $o) {
    echo get_class($o), ($o instanceof W || $o instanceof U) ? " " . $o->x : "", "\n";
}
"#,
    );
    assert_eq!(out, "wakeup\nunserialize\nW 2\nU 101\n__PHP_Incomplete_Class\n");
}

/// A program that never names `unserialize` keeps the class tables it had: the classes it
/// declares are all still there and the output is unchanged.
#[test]
fn test_program_without_unserialize_is_unaffected() {
    let out = compile_and_run(
        r#"<?php
class P { public $x = 1; }
$o = new P;
echo get_class($o), " ", $o->x, "\n";
echo serialize($o), "\n";
"#,
    );
    assert_eq!(out, "P 1\nO:1:\"P\":1:{s:1:\"x\";i:1;}\n");
}
