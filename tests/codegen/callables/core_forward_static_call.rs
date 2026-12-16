//! Purpose:
//! End-to-end tests for `forward_static_call()` and `forward_static_call_array()`: a static
//! method callback runs with the caller's called class when that class is the callback's
//! class or one of its descendants.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core test_core_forward_static_call_`.
//!
//! Key details:
//! - Expected output was taken from PHP 8.6.0.
//! - The forwarding applies to a static method callback known at compile time, named through
//!   its class or through an object; any other callback is called as `call_user_func*()`
//!   calls it.

use crate::support::*;

/// Verifies namespaced `forward_static_call()` and `forward_static_call_array()` functions
/// declared in an included file take a `func_*()` string like the same-file declarations do
/// (PHP 8.5 output).
#[test]
fn test_core_user_forward_static_call_functions_from_an_included_file_take_func_args_names() {
    let out = compile_and_run_files(
        &[
            (
                "lib.php",
                r#"<?php
namespace Foo;
function forward_static_call($c) { echo "user:$c\n"; }
function forward_static_call_array($c, $a) { echo "user-array:$c\n"; }
"#,
            ),
            (
                "main.php",
                r#"<?php
namespace Foo {
    require_once 'lib.php';
    class A {
        public static function m() {
            forward_static_call('func_num_args');
            forward_static_call_array('func_get_args', []);
        }
    }
}
namespace { Foo\A::m(); }
"#,
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "user:func_num_args\nuser-array:func_get_args\n");
}

/// Verifies a `forward_static_call_array()` declared under a false condition of an included
/// file is never bound, so the builtin still refuses a `func_*()` callback, as PHP 8.5 throws.
#[test]
fn test_core_forward_static_call_func_args_callback_beside_an_included_conditional_forwarder() {
    let message = compile_files_error_message(
        &[
            (
                "cond.php",
                r#"<?php
if (false) { function forward_static_call_array($callback, $args) {} }
"#,
            ),
            (
                "main.php",
                r#"<?php
include_once 'cond.php';
forward_static_call_array('func_get_args', []);
"#,
            ),
        ],
        "main.php",
    )
    .expect("the func_get_args callback must be refused");
    assert!(message.contains("Cannot call func_get_args() dynamically"), "{message}");
}

/// Verifies a namespaced user function named `forward_static_call()` or
/// `forward_static_call_array()` is called with a `func_*()` string like any other argument
/// (PHP 8.5 output).
#[test]
fn test_core_user_forward_static_call_functions_take_func_args_names() {
    let out = compile_and_run(
        r#"<?php
namespace Foo {
    function forward_static_call($c) { echo "user:$c\n"; }
    function forward_static_call_array($c, $a) { echo "user-array:$c\n"; }
    class A {
        public static function m() {
            forward_static_call('func_num_args');
            forward_static_call_array('func_get_args', []);
        }
    }
}
namespace { Foo\A::m(); }
"#,
    );
    assert_eq!(out, "user:func_num_args\nuser-array:func_get_args\n");
}

/// Verifies a `func_*()` callback outside a class meets `forward_static_call()`'s class-scope
/// check first, in a function or at top level, whatever its spelling, as in PHP 8.5.
#[test]
fn test_core_forward_static_call_func_args_callback_outside_a_class_throws_the_scope_error() {
    let out = compile_and_run(
        r##"<?php
function side($tag) { echo "side ", $tag, "\n"; return 1; }
function plain() {
    try { forward_static_call('func_num_args', side(1)); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
plain();
try { forward_static_call('\func_get_arg'); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { forward_static_call(callback: 'FUNC_GET_ARGS'); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
"##,
    );
    assert_eq!(
        out,
        "side 1\nError: Cannot call forward_static_call() when no class scope is active\n\
         Error: Cannot call forward_static_call() when no class scope is active\n\
         Error: Cannot call forward_static_call() when no class scope is active\n"
    );
}

/// Verifies a forwarded call or a `static::`/`parent::` first-class callable reaching a
/// static method declared in the class, imported from a trait or inherited hands back its
/// string without leaking it or freeing it twice (PHP 8.5 output).
#[test]
fn test_core_forward_static_call_owns_strings_of_trait_and_inherited_methods() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
trait T { public static function tname(string $p) { return strtoupper($p . static::class); } }
class A {
    use T;
    public static function aname(string $p) { return implode(",", [$p, static::class]); }
    public static function lit() { return "lit"; }
}
class B extends A {
    public static function run() {
        for ($i = 0; $i < 2; $i++) {
            echo forward_static_call(["A", "tname"], "t"), " ";
            echo forward_static_call_array(["A", "aname"], ["a"]), " ";
            echo forward_static_call(["A", "lit"]), " ";
            $f = static::tname(...);
            echo $f("u"), " ";
            $g = static::aname(...);
            echo $g("v"), " ";
            $h = parent::lit(...);
            echo $h(), "\n";
        }
    }
}
B::run();
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "TB a,B lit UB v,B lit\nTB a,B lit UB v,B lit\n", "stderr={}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies a forwarded call hands back the string its method returns without leaking it: an
/// owned result (`implode()`, `strtoupper()`) is taken over, a borrowed one is copied once.
#[test]
fn test_core_forward_static_call_releases_returned_strings() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class A {
    public static function cat1(string $p) { return implode(",", [$p, static::class]); }
    public static function upper(string $p) { return strtoupper($p . static::class); }
    public static function same(string $p) { return $p; }
}
class B extends A {
    public static function run() {
        for ($i = 0; $i < 3; $i++) {
            echo forward_static_call(["A", "cat1"], "a"), " ";
            echo forward_static_call_array(["A", "upper"], ["b"]), " ";
            echo forward_static_call(A::same(...), str_repeat("c", 2)), "\n";
        }
    }
}
B::run();
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "a,B BB cc\na,B BB cc\na,B BB cc\n", "stderr={}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies a `[static::class, 'm']` callback, written out or held in a local, names the frame's
/// called class at run time: the subclass's override runs, through `forward_static_call*()` and
/// a direct call alike, while `[self::class, 'm']` keeps the lexical class (PHP 8.5 output).
#[test]
fn test_core_forward_static_call_resolves_a_static_class_callback_at_run_time() {
    let out = compile_and_run(
        r##"<?php
class A {
    public static function who() { echo "Awho ", static::class, "\n"; }
    private static function hidden() { echo "hidden ", static::class, "\n"; }
    public static function run() {
        forward_static_call([static::class, 'who']);
        forward_static_call_array([static::class, 'who'], []);
        $cb = [static::class, 'who'];
        forward_static_call($cb);
        call_user_func([static::class, 'who']);
        ([static::class, 'who'])();
        $cb();
        forward_static_call([self::class, 'who']);
        forward_static_call([self::class, 'hidden']);
        call_user_func([self::class, 'hidden']);
    }
}
class B extends A {
    public static function who() { echo "Bwho ", static::class, "\n"; }
}
class C extends B {}
B::run();
echo "--\n";
C::run();
"##,
    );
    assert_eq!(
        out,
        "Bwho B\nBwho B\nBwho B\nBwho B\nBwho B\nBwho B\nAwho B\nhidden B\nhidden A\n--\n\
         Bwho C\nBwho C\nBwho C\nBwho C\nBwho C\nBwho C\nAwho C\nhidden C\nhidden A\n"
    );
}

/// Verifies the caller's called class reaches the method through every compile-time callback
/// form (array literal, first-class callable, `self::class`), from a static method, a closure
/// and an instance method, while `call_user_func()` keeps the callback's class, a builtin or
/// closure callback runs unchanged and the name is case-insensitive.
#[test]
fn test_core_forward_static_call_forwards_the_called_class() {
    let out = compile_and_run(
        r##"<?php
class A {
    public static function who(...$args) {
        echo static::class, " ", implode(",", $args), "\n";
        return static::class;
    }
}
class B extends A {
    public static function viaForward() {
        forward_static_call(['A', 'who'], 1, 2);
        forward_static_call(A::who(...), 3);
        forward_static_call([self::class, 'who']);
        forward_static_call_array(['A', 'who'], [4, 5]);
        forward_static_call_array(A::who(...), [6]);
        FORWARD_STATIC_CALL(['A', 'who'], 7);
        call_user_func(['A', 'who'], 8);
        var_dump(forward_static_call(['A', 'who']));
        var_dump(forward_static_call('strtoupper', 'x'));
        forward_static_call(function () { echo "closure ", static::class, "\n"; });
        forward_static_call(fn() => print("arrow " . static::class . "\n"));
        $later = function () { forward_static_call(['A', 'who'], 9); };
        $later();
    }
    public function inst() {
        forward_static_call(['A', 'who'], 10);
    }
}
class C extends B {}
B::viaForward();
C::viaForward();
(new C)->inst();
"##,
    );
    assert_eq!(
        out,
        r##"B 1,2
B 3
B 
B 4,5
B 6
B 7
A 8
B 
string(1) "B"
string(1) "X"
closure B
arrow B
B 9
C 1,2
C 3
C 
C 4,5
C 6
C 7
A 8
C 
string(1) "C"
string(1) "X"
closure C
arrow C
C 9
C 10
"##
    );
}

/// Verifies a callback class that extends the lexical class forwards only the called classes
/// that descend from it, and an unrelated callback class never forwards, from a namespace with
/// a fully qualified call.
#[test]
fn test_core_forward_static_call_forwards_only_descendants_of_the_callback_class() {
    let out = compile_and_run(
        r##"<?php
namespace App;

class A {
    public static function who() { echo static::class, "\n"; }
    public static function viaDescendant() { \forward_static_call([B::class, 'who']); }
}
class B extends A {}
class C extends B {}
class D extends A {}
class Other {
    public static function who() { echo "other ", static::class, "\n"; }
}
class E extends A {
    public static function viaUnrelated() { forward_static_call([Other::class, 'who']); }
}
// Other is also called directly: issue 2792 leaves the name of a class reached only
// through a runtime callable array empty.
Other::who();
A::viaDescendant();
B::viaDescendant();
C::viaDescendant();
D::viaDescendant();
E::viaUnrelated();
"##,
    );
    assert_eq!(
        out,
        r##"other App\Other
App\B
App\B
App\C
App\B
other App\Other
"##
    );
}

/// Verifies `forward_static_call()` evaluates its arguments, then throws PHP's `Error` outside
/// a class scope (top level, a function, a closure created there), while
/// `forward_static_call_array()` calls the method as `call_user_func_array()` does. The
/// arguments live until the `Error` is thrown and are released first to last, so their
/// destructors run after the last one and before the `catch`, and a throwing one chains the
/// `Error` as its previous exception (PHP with `zend.exception_ignore_args=1`, the
/// trace-argument oracle the runtime documents).
#[test]
fn test_core_forward_static_call_needs_a_class_scope() {
    let out = compile_and_run(
        r##"<?php
function side($v) { echo "arg $v\n"; return $v; }
class A {
    public static function who() { echo "who ", static::class, "\n"; }
}
try {
    forward_static_call(['A', 'who'], side(1), side(2));
} catch (Error $e) {
    echo get_class($e), ": ", $e->getMessage(), "\n";
}
forward_static_call_array(['A', 'who'], [side(3)]);
function f() {
    try {
        forward_static_call(['A', 'who']);
    } catch (Error $e) {
        echo get_class($e), ": ", $e->getMessage(), "\n";
    }
}
f();
$c = function () {
    try {
        forward_static_call(['A', 'who']);
    } catch (Error $e) {
        echo get_class($e), ": ", $e->getMessage(), "\n";
    }
};
$c();
class D {
    public function __construct(public string $n) {}
    public function __destruct() { echo "destruct {$this->n}\n"; }
}
try {
    forward_static_call(['A', 'who'], new D('a'), side(4), [new D('b')]);
} catch (Error $e) {
    echo get_class($e), ": ", $e->getMessage(), "\n";
}
class E {
    public function __construct(public string $n) {}
    public function __destruct() {
        echo "destruct {$this->n}\n";
        if ($this->n === 'c') { throw new Exception("from c"); }
    }
}
try {
    forward_static_call(['A', 'who'], new E('c'), new E('d'));
} catch (Exception $e) {
    echo get_class($e), ": ", $e->getMessage(), ", previous ", get_class($e->getPrevious()), "\n";
}
"##,
    );
    assert_eq!(
        out,
        r##"arg 1
arg 2
Error: Cannot call forward_static_call() when no class scope is active
arg 3
who A
Error: Cannot call forward_static_call() when no class scope is active
Error: Cannot call forward_static_call() when no class scope is active
arg 4
destruct a
destruct b
Error: Cannot call forward_static_call() when no class scope is active
destruct c
destruct d
Exception: from c, previous Error
"##
    );
}

/// Verifies an unused `forward_static_call()` whose callback is pure (an arrow function, a
/// builtin's first-class callable) still throws the class-scope `Error` outside a class: the
/// optimizer must not delete the call. The array form has no such check (PHP 8.5 output).
#[test]
fn test_core_forward_static_call_with_a_pure_callback_still_needs_a_class_scope() {
    let out = compile_and_run(
        r##"<?php
try {
    forward_static_call(fn() => 1);
    echo "alive\n";
} catch (Error $e) {
    echo get_class($e), ": ", $e->getMessage(), "\n";
}
try {
    forward_static_call(strtoupper(...), "a");
    echo "alive\n";
} catch (Error $e) {
    echo get_class($e), ": ", $e->getMessage(), "\n";
}
forward_static_call_array(fn() => 1, []);
echo "done\n";
"##,
    );
    assert_eq!(
        out,
        "Error: Cannot call forward_static_call() when no class scope is active\n\
         Error: Cannot call forward_static_call() when no class scope is active\n\
         done\n"
    );
}

/// Verifies an object callback whose object may be `null` (a nullable parameter, a function
/// returning `?A`) throws php-src's invalid-callback `TypeError` once the arguments are
/// evaluated, for both wrappers, and still forwards the called class when the object is set
/// (PHP 8.5 output).
#[test]
fn test_core_forward_static_call_refuses_a_null_object_callback() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
function side() { echo "side\n"; return str_repeat("s", 2); }
function maybe(): ?A { return null; }
class A { public static function who() { echo "ran ", static::class, "\n"; } }
class B extends A {
    public static function run(?A $o): void {
        try { forward_static_call([$o, "who"], side()); echo "no throw\n"; } catch (TypeError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
        try { forward_static_call_array([$o, "who"], [side()]); echo "no throw\n"; } catch (TypeError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
        try { forward_static_call([maybe(), "who"]); echo "no throw\n"; } catch (TypeError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    }
}
B::run(null);
B::run(new A);
"##,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    let refused = "TypeError: forward_static_call(): Argument #1 ($callback) must be a valid callback, first array member is not a valid class name or object\n";
    let refused_array = "TypeError: forward_static_call_array(): Argument #1 ($callback) must be a valid callback, first array member is not a valid class name or object\n";
    assert_eq!(
        out.stdout,
        format!(
            "side\n{refused}side\n{refused_array}{refused}side\nran B\nno throw\nside\nran B\nno throw\n{refused}"
        ),
        "stderr={}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies an object callback frees the object and then the arguments first to last, as
/// php-src does, whether the call returns, throws for a null object or goes through the array
/// form.
#[test]
fn test_core_forward_static_call_releases_an_object_callback_like_php() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class D { public function __construct(public string $n) {} public function __destruct() { echo "d{$this->n}\n"; } }
class A {
    public function __construct(public string $n = "") {}
    public function __destruct() { echo "obj {$this->n}\n"; }
    public static function who() { echo "who\n"; }
}
class B extends A {
    public static function run(?A $o): void {
        try { forward_static_call([$o, "who"], new D("1"), new D("2")); } catch (TypeError $e) { echo "caught\n"; }
        echo "--\n";
    }
    public static function plain(): void {
        forward_static_call([new A("v"), "who"], new D("1"), new D("2"));
        echo "--\n";
        forward_static_call_array([new A("w"), "who"], [new D("3"), new D("4")]);
        echo "--\n";
    }
}
B::run(null);
B::run(new A("p"));
B::plain();
"##,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "d1\nd2\ncaught\n--\nwho\nd1\nd2\n--\nobj p\nwho\nobj v\nd1\nd2\n--\nwho\nobj w\nd3\nd4\n--\n",
        "stderr={}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies an argument that throws frees the object callback and the arguments evaluated
/// before it first to last, as php-src does, and that an argument array literal releases the
/// items it already built, in and out of a class scope.
#[test]
fn test_core_forward_static_call_releases_its_operands_like_php_when_an_argument_throws() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class D { public function __construct(public string $n) {} public function __destruct() { echo "d{$this->n}\n"; } }
class A {
    public function __construct(public string $n = "") {}
    public function __destruct() { echo "obj {$this->n}\n"; }
    public static function who() { echo "who\n"; }
}
function boom() { throw new Exception("boom"); }
class B extends A {
    public static function run(): void {
        try { forward_static_call([new A("x"), "who"], new D("5"), new D("6"), boom()); } catch (Exception $e) { echo "caught 1\n"; }
        try { forward_static_call_array([new A("a"), "who"], [new D("3"), boom()]); } catch (Exception $e) { echo "caught 2\n"; }
        try { forward_static_call_array([new A("b"), "who"], ["k" => new D("4"), "j" => boom()]); } catch (Exception $e) { echo "caught 3\n"; }
        try { forward_static_call_array(args: [new D("7"), boom()], callback: [new A("c"), "who"]); } catch (Exception $e) { echo "caught 4\n"; }
    }
}
B::run();
try { forward_static_call(["A", "who"], new D("1"), new D("2"), boom()); } catch (Error $e) { echo "caught 5\n"; } catch (Exception $e) { echo "caught 6\n"; }
"##,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "obj x\nd5\nd6\ncaught 1\nobj a\nd3\ncaught 2\nobj b\nd4\ncaught 3\nd7\ncaught 4\nd1\nd2\ncaught 6\n",
        "stderr={}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies an object callback naming a static method forwards against the object's runtime
/// class (a descendant object keeps its own class when the frame is not one of its
/// descendants), while an instance method keeps its object's class.
#[test]
fn test_core_forward_static_call_forwards_object_callbacks() {
    let out = compile_and_run(
        r##"<?php
class A {
    public static function who() { return static::class; }
    public function inst() { return static::class; }
}
class B extends A {
    public static function viaObject(A $a) {
        echo forward_static_call([$a, 'who']), " ";
        echo forward_static_call_array([$a, 'who'], []), " ";
        echo forward_static_call([$a, 'inst']), " ";
        echo forward_static_call([new B, 'who']), "\n";
    }
}
class C extends B {}
B::viaObject(new A);
C::viaObject(new A);
B::viaObject(new C);
C::viaObject(new B);
"##,
    );
    assert_eq!(out, "B B A B\nC C A C\nC C C B\nC C B C\n");
}

/// Verifies named `callback:` and `args:` arguments forward like positional ones, in either
/// order, and still reach a builtin callback.
#[test]
fn test_core_forward_static_call_accepts_named_arguments() {
    let out = compile_and_run(
        r##"<?php
class A { public static function who() { return static::class; } }
class B extends A {
    public static function named() {
        echo forward_static_call_array([A::class, 'who'], args: []), " ";
        echo forward_static_call_array(args: [], callback: [A::class, 'who']), " ";
        echo forward_static_call(callback: [A::class, 'who']), " ";
        echo forward_static_call_array(callback: 'strtoupper', args: ['x']), "\n";
    }
}
class C extends B {}
B::named();
C::named();
"##,
    );
    assert_eq!(out, "B B B X\nC C C X\n");
}

/// Verifies an `args:` written before `callback:` is evaluated first: a callback reading a
/// variable the arguments replace sees the new value, whether it forwards or not.
#[test]
fn test_core_forward_static_call_evaluates_named_arguments_in_written_order() {
    let out = compile_and_run(
        r##"<?php
class A { public static function who() { return static::class; } }
class B extends A {}
class C extends A {
    public static function run() {
        $obj = new A;
        echo forward_static_call_array(args: [$obj = new B], callback: [$obj, 'who']), " ";
        $cb = 'strtoupper';
        echo forward_static_call_array(args: swap($cb), callback: $cb), " ";
        $arr = ['x'];
        echo forward_static_call_array(args: $arr, callback: 'strtoupper'), "\n";
    }
}
function swap(&$c) { $c = 'strrev'; return ['abc']; }
C::run();
"##,
    );
    assert_eq!(out, "B cba X\n");
}

/// Verifies an argument array evaluated before its callback keeps its `&$x` entries, so the
/// callee binds the caller's variables as `call_user_func_array()` does, both through a
/// forwarded static method and through a closure.
#[test]
fn test_core_forward_static_call_keeps_references_of_arguments_evaluated_first() {
    let out = compile_and_run(
        r##"<?php
class A {
    public static function grow(&$s, &$list) { $s .= "!"; $list[] = static::class; }
}
class C extends A {
    public static function run() {
        $obj = new A;
        $s = "hi";
        $list = [];
        forward_static_call_array(args: [&$s, &$list], callback: [$obj, 'grow']);
        $n = 1;
        forward_static_call_array(args: [&$n], callback: function (&$x) { $x = 42; });
        echo $s, " ", implode(",", $list), " ", $n, "\n";
    }
}
C::run();
"##,
    );
    assert_eq!(out, "hi! C 42\n");
}

/// Verifies the object of a `[$object, 'm']` callback lives until the call returns, as
/// php-src's callback array keeps it: its destructor runs after the arguments and the method,
/// before a `catch` when the arguments throw, and after a reassignment of its variable.
#[test]
fn test_core_forward_static_call_keeps_the_callback_object_alive() {
    let out = compile_and_run(
        r##"<?php
class A {
    public function __construct(public string $n) {}
    public static function who() { echo "who "; return static::class; }
    public function __destruct() { echo "destruct {$this->n} "; }
}
function side() { echo "side "; return 1; }
function boom() { echo "boom "; throw new Exception("x"); }
class C extends A {
    public static function run() {
        echo forward_static_call([new A('a'), 'who'], side()), "\n";
        try {
            forward_static_call([new A('b'), 'who'], boom());
        } catch (Exception $e) {
            echo "caught\n";
        }
        $o = new A('c');
        echo forward_static_call([$o, 'who'], $o = null), "\n";
        echo forward_static_call_array([new A('d'), 'who'], [side()]), "\n";
    }
}
C::run();
echo "end\n";
"##,
    );
    assert_eq!(
        out,
        "side who destruct a C\nboom destruct b caught\nwho destruct c C\nside who destruct d C\nend\n"
    );
}

/// Verifies the arguments bind as `call_user_func*()` binds them: a by-reference parameter
/// gets a copy and PHP's warning, a reference element of the array form is written through,
/// named entries reach a builtin, and a private method is reachable from its own class.
#[test]
fn test_core_forward_static_call_binds_arguments_like_call_user_func() {
    let out = compile_and_run_capture(
        r##"<?php
class A {
    public static function byRef(&$x) { $x++; }
    private static function hidden() { echo "hidden ", static::class, "\n"; }
    public static function callHidden() { forward_static_call(['A', 'hidden']); }
}
class B extends A {
    public static function bind() {
        $n = 1;
        forward_static_call(['A', 'byRef'], $n);
        echo "n=$n\n";
        $m = 1;
        forward_static_call_array(['A', 'byRef'], [&$m]);
        echo "m=$m\n";
        echo forward_static_call('str_repeat', 'ab', 2), "\n";
        echo forward_static_call_array('str_repeat', ['times' => 3, 'string' => 'c']), "\n";
    }
}
class C extends B {}
C::callHidden();
C::bind();
"##,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "hidden C\nn=1\nm=2\nabab\nccc\n");
    assert!(
        out.stderr.contains(
            "Warning: A::byRef(): Argument #1 ($x) must be passed by reference, value given in "
        ),
        "{}",
        out.stderr
    );
}

/// Verifies a file that declared `strict_types=1` binds the callback coercively, as php-src does
/// from the internal function's frame: a literal `true` is accepted at compile time and a
/// `mixed` string at run time, for every callback form and both wrappers, a named entry of the
/// array form and a builtin. `call_user_func()` keeps the file's strict binding, and the
/// arguments are still evaluated strictly (PHP 8.5 output).
#[test]
fn test_core_forward_static_call_binds_its_callback_coercively_in_strict_files() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
declare(strict_types=1);
function take(int $n): string { return "take " . $n; }
function strict_arg(int $n): int { return $n; }
class A {
    public static function m(int $n): string { return static::class . " m " . $n; }
}
class B extends A {
    public static function run(mixed $v): void {
        echo forward_static_call('take', true), "\n";
        echo forward_static_call('take', $v), "\n";
        echo forward_static_call([A::class, 'm'], $v), "\n";
        echo forward_static_call(function (int $n) { return "closure " . $n; }, $v), "\n";
        echo forward_static_call(A::m(...), $v), "\n";
        echo forward_static_call_array('take', [$v]), "\n";
        echo forward_static_call_array([self::class, 'm'], ['n' => $v]), "\n";
        echo forward_static_call_array([self::class, 'm'], [true]), "\n";
        echo forward_static_call('strlen', 12345), "\n";
        $name = 'take';
        echo forward_static_call($name, $v), "\n";
        try { call_user_func('take', $v); } catch (TypeError $e) { echo "call_user_func: ", explode(',', $e->getMessage())[0], "\n"; }
        try { forward_static_call('take', strict_arg($v)); } catch (TypeError $e) { echo "argument: ", explode(',', $e->getMessage())[0], "\n"; }
    }
}
B::run(json_decode('"8"'));
"##,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "take 1\ntake 8\nB m 8\nclosure 8\nB m 8\ntake 8\nB m 8\nB m 1\n5\ntake 8\n\
         call_user_func: take(): Argument #1 ($n) must be of type int\n\
         argument: strict_arg(): Argument #1 ($n) must be of type int\n",
        "stderr={}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
