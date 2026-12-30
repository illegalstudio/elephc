//! Purpose:
//! End-to-end coverage for callable arrays naming private and protected methods from inside a
//! class: PHP checks and resolves a callable from the calling scope.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expectation is the PHP 8.5 output of the same fixture.
//! - Covers the declared-`callable` entry check, `is_callable()`, `call_user_func()`,
//!   `call_user_func_array()` and invoking the bound value, inside and outside the class, and
//!   the builtins that normalize a callable array they receive (`preg_replace_callback()`,
//!   `new Fiber()`, `array_map()`).

use crate::support::*;

/// Verifies `[$this, 'private']`, `[$this, 'protected']` and `[self::class, 'privateStatic']` are
/// accepted by a `callable` parameter of a closure and of a method, reported by `is_callable()`
/// and resolved by `call_user_func()` / `call_user_func_array()` inside the class, while
/// `is_callable()` outside the class still says false (issue 2477).
#[test]
fn test_scope_private_and_protected_method_arrays_are_callable_inside_their_class() {
    let out = compile_and_run(
        r#"<?php
class K {
    private function p(int $x): int { return $x + 1; }
    protected function q(int $x): int { return $x + 2; }
    private static function ps(int $x): int { return $x + 3; }
    public function viaMethod(callable $f, int $x): int { return $f($x); }
    public function run(): void {
        $apply = function (callable $f, int $x): int { return $f($x); };
        echo $apply([$this, 'p'], 1), " ", $apply([$this, 'q'], 1), "\n";
        echo $this->viaMethod([$this, 'p'], 10), " ", $this->viaMethod([$this, 'q'], 10), " ",
            $this->viaMethod([self::class, 'ps'], 10), "\n";
        echo var_export(is_callable([$this, 'p']), true), " ", var_export(is_callable([$this, 'q']), true), " ",
            var_export(is_callable([self::class, 'ps']), true), " ", var_export(is_callable([$this, 'nope']), true), "\n";
        echo call_user_func([$this, 'p'], 1), " ", call_user_func([$this, 'q'], 1), " ",
            call_user_func_array([$this, 'p'], [5]), " ", call_user_func([self::class, 'ps'], 1), "\n";
    }
}
(new K())->run();
echo var_export(is_callable([new K(), 'p']), true), " ", var_export(is_callable([new K(), 'q']), true), " ",
    var_export(is_callable(['K', 'ps']), true), "\n";
"#,
    );
    assert_eq!(out, "2 3\n11 12 13\ntrue true true false\n2 3 6 4\nfalse false false\n");
}

/// Verifies the scope rules across a hierarchy: a subclass may call an inherited protected
/// method (instance and static) but not its parent's private one, a parent scope may call its
/// own private method on a child receiver, and a `callable` parameter is checked from the scope
/// of the function that declares it, so a child's private method is refused by a parent's method.
#[test]
fn test_scope_method_callables_follow_inheritance_and_the_checking_scope() {
    let out = compile_and_run(
        r#"<?php
class A {
    private function priv(int $x): int { return $x + 1; }
    protected function prot(int $x): int { return $x + 2; }
    protected static function qs(int $x): int { return $x + 4; }
    public function viaA(callable $f, int $x): int { return $f($x); }
    public function checks(mixed $v): string { return var_export(is_callable($v), true); }
    public function fromA(): void {
        echo var_export(is_callable([$this, 'priv']), true), " ", call_user_func([$this, 'priv'], 1), " ",
            call_user_func([static::class, 'qs'], 1), "\n";
    }
}
class B extends A {
    private function own(int $x): int { return $x * 10; }
    public function run(): void {
        echo var_export(is_callable([$this, 'prot']), true), " ", var_export(is_callable([$this, 'priv']), true), " ",
            var_export(is_callable([self::class, 'qs']), true), "\n";
        echo call_user_func([$this, 'prot'], 1), " ", $this->viaA([$this, 'prot'], 1), " ",
            call_user_func([parent::class, 'qs'], 1), "\n";
        try { echo $this->viaA([$this, 'own'], 2), "\n"; } catch (TypeError $e) { echo "TypeError\n"; }
        echo $this->checks([$this, 'own']), " ", $this->checks([$this, 'priv']), " ", $this->checks([1, 'x']), " ",
            $this->checks([$this]), "\n";
    }
}
(new B())->run();
(new B())->fromA();
"#,
    );
    assert_eq!(out, "true false true\n3 3 5\nTypeError\nfalse true false false\ntrue 2 5\n");
}

/// Verifies a callable array whose method name is only known at run time resolves private,
/// protected and public methods from inside the class through every call form, that a private
/// comparator works as a `usort()` callback, and that a `mixed` callback relayed through
/// `call_user_func_array()` inside the class reaches private and protected methods.
#[test]
fn test_scope_method_callables_with_runtime_method_names() {
    let out = compile_and_run(
        r#"<?php
class A {
    private function priv(int $x): int { return $x + 1; }
    protected function prot(int $x): int { return $x + 2; }
    public function pub(int $x): int { return $x + 3; }
    private function cmp(int $a, int $b): int { return $b <=> $a; }
    public function a(string $m): void {
        $f = [$this, $m];
        echo $f(1), " ", call_user_func($f, 1), " ", call_user_func_array($f, [1]), " ",
            var_export(is_callable($f), true), "\n";
    }
    public function relay(mixed $cb, array $args): mixed { return call_user_func_array($cb, $args); }
    public function relayed(): string { return $this->relay([$this, 'priv'], [1]) . " " . $this->relay([$this, 'prot'], [1]); }
    public function sorted(): string { $xs = [3, 1, 2]; usort($xs, [$this, 'cmp']); return implode(",", $xs); }
}
$a = new A();
foreach (['priv', 'prot', 'pub'] as $m) { $a->a($m); }
echo $a->sorted(), " ", $a->relayed(), "\n";
echo var_export(is_callable([$a, 'pub']), true), " ", var_export(is_callable([$a, 'priv']), true), "\n";
"#,
    );
    assert_eq!(out, "2 2 2 true\n3 3 3 true\n4 4 4 true\n3,2,1 2 3\ntrue false\n");
}

/// Verifies a private method of the calling class wins over a same-named public method of a
/// child receiver, as PHP binds the scope's private declaration, while code outside the class
/// still reaches the child's public method.
#[test]
fn test_scope_private_method_shadows_child_public_method_in_callable_arrays() {
    let out = compile_and_run(
        r#"<?php
class A {
    private function m(int $x): string { return "A::m $x"; }
    public function test(A $o): void {
        echo call_user_func([$o, 'm'], 1), " | ", call_user_func_array([$o, 'm'], [2]), " | ", var_export(is_callable([$o, 'm']), true), "\n";
    }
}
class B extends A { public function m(int $x): string { return "B::m $x"; } }
(new A())->test(new B());
(new A())->test(new A());
function outer(A $o) { echo call_user_func([$o, 'm'], 3), "\n"; }
outer(new B());
"#,
    );
    assert_eq!(out, "A::m 1 | A::m 2 | true\nA::m 1 | A::m 2 | true\nB::m 3\n");
}

/// Verifies the calling class's private static method is callable through a subclass name
/// written as a literal (`['Child', 'p']`, `[Child::class, 'p']`), as it already was through a
/// runtime name, while an unrelated class name and code outside the class still answer false.
#[test]
fn test_scope_private_static_method_through_a_subclass_name() {
    let out = compile_and_run(
        r#"<?php
class A {
    private static function p(int $x): int { return $x + 1; }
    public function t(): void {
        $n = 'B';
        echo var_export(is_callable(['B', 'p']), true), " ", var_export(is_callable([B::class, 'p']), true), " ",
            var_export(is_callable([$n, 'p']), true), " ", call_user_func(['B', 'p'], 1), " ", call_user_func([$n, 'p'], 2), "\n";
        echo var_export(is_callable(['C', 'p']), true), " ", var_export(is_callable(['B', 'nope']), true), " ",
            var_export(is_callable(['D', 'p']), true), "\n";
    }
}
class B extends A {}
class D {}
class C extends A { public static function p(int $x): int { return $x + 10; } }
(new A())->t();
echo var_export(is_callable(['B', 'p']), true), "\n";
"#,
    );
    assert_eq!(out, "true true true 2 3\ntrue false false\nfalse\n");
}

/// Verifies that builtins normalizing a callable-array value resolve it in the calling scope, so
/// a private method named from inside its class is found (PHP 8.6 output).
#[test]
fn test_scope_private_callable_array_values_resolve_in_builtins() {
    let out = compile_and_run(
        r#"<?php
class Worker {
    public function run(): void {
        $cb = [$this, 'upper'];
        echo preg_replace_callback('/[a-c]/', $cb, "abcd"), "\n";
        $fiber = new Fiber([$this, 'body']);
        $fiber->start("fiber arg");
        $pair = [$this, 'double'];
        echo implode(",", array_map($pair, [1, 2])), "\n";
    }
    private function upper(array $m): string { return strtoupper($m[0]); }
    private function body(string $v): void { echo "fiber: {$v}\n"; }
    private function double(int $v): int { return $v * 2; }
}
(new Worker())->run();
"#,
    );
    assert_eq!(out, "ABCd\nfiber: fiber arg\n2,4\n");
}

/// Verifies a static method reached only through a callable descriptor (`[Class, 'm']` at top
/// level, `Class::m(...)`) still reads its class name for `static::class`: the class named by
/// the callable instruction is registered for runtime class metadata (PHP 8.6 output).
#[test]
fn test_scope_static_method_callable_registers_its_class_name() {
    let out = compile_and_run(
        r#"<?php
class Other { public static function who() { echo "other ", static::class, "\n"; } }
call_user_func(["Other", "who"]);
$f = Other::who(...);
$f();
"#,
    );
    assert_eq!(out, "other Other\nother Other\n");
}

/// Verifies `is_callable([$object, 'm'])` and a `callable` parameter accept a static method named
/// through an object by PHP's visibility rules: any of them inside the declaring class, public and
/// protected ones from a subclass, only public ones from an unrelated class or a function. Method
/// names match case-insensitively and `static::class` is the object's class.
#[test]
fn test_scope_static_methods_named_through_an_object_follow_visibility() {
    let out = compile_and_run(
        r#"<?php
class P {
    public static function pub(): string { return "pub/" . static::class; }
    protected static function prot(): string { return "prot/" . static::class; }
    protected function inst(): string { return "inst/" . static::class; }
    private static function priv(): string { return "priv/" . static::class; }
    public static function enter(callable $f): string { return $f(); }
    public function probe(mixed $o): void {
        foreach (['pub', 'prot', 'inst', 'priv', 'PRIV', 'nope'] as $m) {
            echo $m, "=", var_export(is_callable([$o, $m]), true), ":";
            try { echo self::enter([$o, $m]), " "; } catch (TypeError $e) { echo "TypeError "; }
        }
        echo var_export(is_callable([$this, 'priv']), true), "\n";
    }
}
class Q extends P {
    private static function own(): string { return "own"; }
    public function fromChild(mixed $o): void {
        foreach (['pub', 'prot', 'inst', 'priv', 'own'] as $m) { echo $m, "=", var_export(is_callable([$o, $m]), true), " "; }
        echo "\n";
    }
}
class Other {
    public function fromOther(mixed $o): void {
        foreach (['pub', 'prot', 'priv'] as $m) { echo $m, "=", var_export(is_callable([$o, $m]), true), " "; }
        echo "\n";
    }
}
function enter(callable $f): string { return $f(); }
function outside(mixed $o): void {
    foreach (['pub', 'prot', 'priv'] as $m) {
        echo $m, "=", var_export(is_callable([$o, $m]), true), ":";
        try { echo enter([$o, $m]), " "; } catch (TypeError $e) { echo "TypeError "; }
    }
    echo "\n";
}
(new P)->probe(new P);
(new P)->probe(new Q);
(new Q)->fromChild(new Q);
(new Q)->fromChild(new P);
(new Other)->fromOther(new P);
outside(new Q);
"#,
    );
    assert_eq!(
        out,
        "pub=true:pub/P prot=true:prot/P inst=true:inst/P priv=true:priv/P PRIV=true:priv/P nope=false:TypeError true\n\
         pub=true:pub/Q prot=true:prot/Q inst=true:inst/Q priv=true:priv/Q PRIV=true:priv/Q nope=false:TypeError true\n\
         pub=true prot=true inst=true priv=false own=true \n\
         pub=true prot=true inst=true priv=false own=false \n\
         pub=true prot=false priv=false \n\
         pub=true:pub/Q prot=false:TypeError priv=false:TypeError \n"
    );
}

/// Verifies a static method named through an object runs through every call form that accepts a
/// callable array: direct invocation, `call_user_func()`, `call_user_func_array()`,
/// `Closure::fromCallable()`, `array_map()` and `preg_replace_callback()`.
#[test]
fn test_scope_static_methods_named_through_an_object_are_invocable() {
    let out = compile_and_run(
        r#"<?php
class A {
    public static function pub(int $x): string { return "pub$x/" . static::class; }
    private static function priv(int $x): string { return "priv$x/" . static::class; }
    private static function up(array $m): string { return strtoupper($m[0]); }
    public function literal(): void {
        $f = [$this, 'priv'];
        echo call_user_func([$this, 'pub'], 1), " ", call_user_func([$this, 'priv'], 2), " ", $f(3), " ",
            implode(",", array_map([$this, 'priv'], [4, 5])), "\n";
        echo preg_replace_callback('/[a-c]/', [$this, 'up'], "abcd"), "\n";
    }
    public function dynamic(mixed $o, string $m): void {
        $f = [$o, $m];
        echo call_user_func($f, 1), " ", call_user_func_array($f, [2]), " ", $f(3), " ",
            Closure::fromCallable($f)(4), " ", implode(",", array_map($f, [5])), "\n";
    }
}
class B extends A {}
(new B)->literal();
(new A)->dynamic(new B, 'pub');
(new A)->dynamic(new B, 'priv');
$o = new B;
echo call_user_func([$o, 'pub'], 6), "\n";
"#,
    );
    assert_eq!(
        out,
        "pub1/B priv2/B priv3/B priv4/B,priv5/B\nABCd\n\
         pub1/B pub2/B pub3/B pub4/B pub5/B\npriv1/B priv2/B priv3/B priv4/B priv5/B\npub6/B\n"
    );
}

/// Verifies the calling class's private method hides the one a child class declares under the
/// same name when the callable array holds an object, whichever of the two is static. A
/// class-name string selects the child's own method, as in PHP.
#[test]
fn test_scope_private_method_hides_child_method_named_through_an_object() {
    let out = compile_and_run(
        r#"<?php
class A {
    private static function sh(): string { return "A.sh/" . static::class; }
    private static function mix(): string { return "A.mix/" . static::class; }
    private function rev(): string { return "A.rev/" . static::class; }
    public function t(mixed $o, string $c): void {
        foreach (['sh', 'mix', 'rev'] as $m) {
            $f = [$o, $m];
            echo var_export(is_callable($f), true), " ", call_user_func($f), " ";
        }
        echo call_user_func([$c, 'sh']), "\n";
    }
}
class B extends A {
    public static function sh(): string { return "B.sh/" . static::class; }
    protected function mix(): string { return "B.mix/" . static::class; }
    public static function rev(): string { return "B.rev/" . static::class; }
}
class C extends B {}
(new A)->t(new A, 'A');
(new A)->t(new B, 'B');
(new A)->t(new C, 'C');
echo call_user_func([new C, 'sh']), "\n";
"#,
    );
    assert_eq!(
        out,
        "true A.sh/A true A.mix/A true A.rev/A A.sh/A\n\
         true A.sh/B true A.mix/B true A.rev/B B.sh/B\n\
         true A.sh/C true A.mix/C true A.rev/C B.sh/C\nB.sh/C\n"
    );
}

/// Verifies a static method named through an object binds to a `callable` parameter when the
/// array is written in the call or first stored in a local: the receiver's runtime class selects
/// the override and `static::class`, and the receiver is evaluated once (issue 3352).
#[test]
fn test_object_static_method_arrays_bind_to_callable_parameters() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class P { public static function who(string $x): string { return static::class . $x; } }
class Q extends P {}
class R extends P { public static function who(string $x): string { return "over:" . static::class . $x; } }
class Box {
    public function __construct(callable $c) { echo $c("ctor"), "\n"; }
    public function run(callable $c): string { return $c("method"); }
    public static function make(?callable $c): string { return $c("static"); }
}
function pick(int $i): P { echo "pick "; return $i === 0 ? new P : ($i === 1 ? new Q : new R); }
function call(callable $c): string { return $c("fn"); }
function named(int $i, callable $c): string { return $c((string) $i); }
function each(callable ...$cs): void { foreach ($cs as $c) { echo $c("tail"), "\n"; } }
for ($i = 0; $i < $argc + 2; $i++) {
    echo call([pick($i), "who"]), "\n";
    $o = pick($i);
    $pair = [$o, "WHO"];
    echo call($pair), "\n";
    $box = new Box([$o, "who"]);
    echo $box->run([$o, "who"]), "\n", Box::make([$o, "who"]), "\n";
    echo named(c: [$o, "who"], i: 7), "\n";
    each([$o, "who"], "strrev");
    $f = function (callable $c): string { return $c("closure"); };
    echo $f([$o, "who"]), "\n";
}
"#,
    );
    assert!(out.success, "{}", out.stderr);
    let expected = ["P", "Q", "over:R"]
        .map(|who| {
            format!(
                "pick {who}fn\npick {who}fn\n{who}ctor\n{who}method\n{who}static\n{who}7\n{who}tail\nliat\n{who}closure\n"
            )
        })
        .concat();
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies the callback keeps the selected override's own return type and variadic tail when
/// they differ from the method of the class the receiver is declared with.
#[test]
fn test_object_static_method_arrays_keep_the_override_signature() {
    let out = compile_and_run(
        r#"<?php
class N { public static function n() { return 5; } public static function v(...$r) { return "N"; } }
class S extends N {
    public static function n() { return "five"; }
    public static function v(...$r) { return count($r) . key($r) . implode("|", $r); }
}
abstract class A { abstract public static function f(string $x): string; }
class B extends A { public static function f(string $x): string { return "B" . $x; } }
enum E { case One; public static function f(string $x): string { return "E" . $x; } }
function pick(int $i): N { return $i > 0 ? new S : new N; }
function get(callable $c) { return $c(); }
function tail(callable $c) { return $c(1, 2, z: 3); }
function one(callable $c): string { return $c("x"); }
function abs_of(A $a): string { return one([$a, "f"]); }
var_dump(get([pick($argc), "n"]), get([pick($argc - 1), "n"]));
echo tail([pick($argc), "v"]), tail([pick($argc - 1), "v"]), abs_of(new B), one([E::One, "f"]), "\n";
"#,
    );
    assert_eq!(out, "string(4) \"five\"\nint(5)\n301|2|3NBxEx\n");
}
