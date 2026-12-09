//! Purpose:
//! `class_alias('Orig', 'Alias')` makes the alias the SAME class as the original, not a subclass.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop class_alias_identity` through Rust's test harness.
//!
//! Key details:
//! - The expected output below is the output of `php -n` for the same script, line for line.
//! - Every identity probe names the original class (get_class, ::class, static::class,
//!   getName), `instanceof` holds both ways, statics are shared, and `Alias::class` is the one
//!   place the alias spelling survives.

use crate::support::compile_and_run;

/// Every identity and sharing probe of an aliased class matches `php -n`.
#[test]
fn test_class_alias_is_the_same_class_as_the_original() {
    let out = compile_and_run(r####"<?php
class Orig {
    public static int $s = 1;
    const C = 'c';
    public function who() { return static::class . '|' . self::class . '|' . get_class($this) . '|' . get_called_class(); }
    public static function make() { return new static; }
    public static function make2() { return new self; }
}
class_alias('Orig', 'Alias');
$o = new Alias;
echo get_class($o), "\n";
echo $o::class, "\n";
echo $o->who(), "\n";
echo Alias::make()::class, "|", Alias::make2()::class, "|", Orig::make()::class, "\n";
echo (new ReflectionClass('Alias'))->getName(), "\n";
echo (new ReflectionObject($o))->getName(), "\n";
var_dump($o instanceof Alias, $o instanceof Orig, (new Orig) instanceof Alias);
var_dump(get_class(new Alias) === get_class(new Orig));
class Kid extends Alias {}
var_dump(get_parent_class(new Kid), get_parent_class('Kid'), new Kid instanceof Orig, new Kid instanceof Alias, is_subclass_of('Kid', 'Alias'));
var_dump(get_parent_class($o), get_parent_class('Alias'), get_parent_class('Orig'));
var_dump(class_exists('Alias'), class_exists('alias'));
Alias::$s = 5; echo Orig::$s, "\n";
Orig::$s = 7; echo Alias::$s, "\n";
echo Alias::C, Alias::class, "\n";
$n = 'Alias'; $p = new $n; echo get_class($p), "\n";
var_dump(is_a($o, 'Alias'), is_subclass_of($o, 'Orig'), is_a(new Orig, 'Alias'));
var_dump($o == new Orig, new Alias == new Orig);
var_dump(method_exists('Alias', 'who'));
var_dump($o);
function f(Alias $a) { return get_class($a); }
echo f(new Orig), "\n";
function g(Orig $a) { return get_class($a); }
echo g(new Alias), "\n";
echo implode(',', class_parents($o)), "|", implode(',', class_implements($o)), "\n";
echo serialize($o), "\n";
var_dump(in_array('Alias', get_declared_classes()), in_array('Orig', get_declared_classes()));

"####);
    assert_eq!(out, r####"Orig
Orig
Orig|Orig|Orig|Orig
Orig|Orig|Orig
Orig
Orig
bool(true)
bool(true)
bool(true)
bool(true)
string(4) "Orig"
string(4) "Orig"
bool(true)
bool(true)
bool(true)
bool(false)
bool(false)
bool(false)
bool(true)
bool(true)
5
7
cAlias
Orig
bool(true)
bool(false)
bool(true)
bool(true)
bool(true)
bool(true)
object(Orig)#1 (0) {
}
Orig
Orig
|
O:4:"Orig":0:{}
bool(false)
bool(true)
"####);
}
