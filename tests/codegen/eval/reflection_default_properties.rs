//! Purpose:
//! Regression tests for compiled `getDefaultProperties()` on eval-built class reflectors.
//!
//! Called from:
//! - `cargo test --test codegen_tests eval::reflection_default_properties` through Rust's
//!   test harness.
//!
//! Key details:
//! - The compiled getter reads the `__default_properties` slot, which eval never filled, so
//!   every eval-built `ReflectionClass` answered `NULL`. Eval now stores the map (or the
//!   retained default Error the getter throws) when it builds a class reflector.
//! - A property default using `self::CONST` is evaluated in the declaring class's scope, as a
//!   parameter default already was; before, reflection could not evaluate it at all.
//! - Defaults are printed as sorted `name=value` pairs in the tests below because they assert
//!   membership, not order; the listing ORDER (static before instance, own before ancestors,
//!   declaration order) is pinned by `test_eval_built_reflector_properties_list_in_php_order`.
//! - Fixtures run under heap debug inside a function. Expected output is php 8.5's.

use crate::support::*;

/// `getDefaultProperties()` on class and object reflectors built inside eval, for a compiled
/// class and an eval-declared one, lists static and instance defaults like php, including
/// through a member's `getDeclaringClass()`, and throws the retained default Error. The enum
/// reflector's (empty) answer is covered by `reflection_enum_declaring_class`, whose case
/// singletons would keep this fixture's heap from being clean.
#[test]
fn test_eval_built_reflector_default_properties_read_from_compiled_code() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class AotDefaults { public int $value = 7; public static $shared = "st"; public ?string $nullable = null; public $untyped; public int $typedNoDefault; }
class DeferredDefault { const ENABLED = false; public array $items = [self::ENABLED ? 'ok' : parent::A]; }
function sortedDefaults(ReflectionClass $c): string { $pairs = []; foreach ($c->getDefaultProperties() as $name => $value) { $pairs[] = $name . "=" . json_encode($value); } sort($pairs); return implode(",", $pairs); }
function probe(): void {
    $c = eval('return new ReflectionClass("AotDefaults");');
    echo sortedDefaults($c), "\n";
    $p = eval('return new ReflectionProperty("AotDefaults", "value");');
    echo sortedDefaults($p->getDeclaringClass()), "\n";
    $e = eval('class EvalDefaults { const M = 3; public int $a = 5; public $b; public array $c = [1, 2]; public static string $s = "x"; public string $noDefault; public int $fromConst = self::M; } return new ReflectionClass("EvalDefaults");');
    echo sortedDefaults($e), "\n";
    eval('echo (new ReflectionProperty("EvalDefaults", "fromConst"))->getDefaultValue(), "|", json_encode((new ReflectionClass("EvalDefaults"))->getDefaultProperties()["fromConst"]), "\n";');
    $o = eval('class EvalObjectDefaults { public int $a = 5; public $b; public static string $s = "x"; } return new ReflectionObject(new EvalObjectDefaults);');
    echo sortedDefaults($o), "\n";
    $d = eval('return new ReflectionClass("DeferredDefault");');
    try { $d->getDefaultProperties(); } catch (Error $error) { echo get_class($error), ":", $error->getMessage(), "\n"; }
}
probe();
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        concat!(
            "nullable=null,shared=\"st\",untyped=null,value=7\n",
            "nullable=null,shared=\"st\",untyped=null,value=7\n",
            "a=5,b=null,c=[1,2],fromConst=3,s=\"x\"\n",
            "3|3\n",
            "a=5,b=null,s=\"x\"\n",
            "Error:Cannot access \"parent\" when current class scope has no parent\n",
        )
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Eval-built reflectors list default and static properties in php's order (#3255).
///
/// php lists static properties before instance ones, and within each group the reflected
/// class's own properties before its ancestors', in declaration order. The eval paths used to
/// follow the raw name list (ancestors first, instance before static). Covers an AOT class
/// reflected through eval, a class declared inside eval, and an eval class extending an
/// eval-declared parent.
#[test]
fn test_eval_built_reflector_properties_list_in_php_order() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class A { public static $as = "as"; public $ai = "ai"; public static $as2 = 2; }
class B extends A { public static $bs = "bs"; public $bi = "bi"; public $bi2 = 2; }
function keys(ReflectionClass $c): string { return implode(",", array_keys($c->getDefaultProperties())); }
function statics(ReflectionClass $c): string { return implode(",", array_keys($c->getStaticProperties())); }
$b = eval('return new ReflectionClass("B");');
echo keys($b), "\n", statics($b), "\n";
$e = eval('class E { public static $es = "es"; public $ei = "ei"; public static $es2 = 2; } return new ReflectionClass("E");');
echo keys($e), "\n";
$e2 = eval('class A2 { public static $as = "as"; public $ai = "ai"; } class B2 extends A2 { public static $bs = "bs"; public $bi = "bi"; } return new ReflectionClass("B2");');
echo keys($e2), "\n";
"#,
    );
    assert_eq!(
        out.stdout,
        concat!(
            "bs,as,as2,bi,bi2,ai\n",
            "bs,as,as2\n",
            "es,es2,ei\n",
            "bs,as,bi,ai\n",
        ),
        "stderr: {}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
