//! Purpose:
//! Integration tests for flow-sensitive type narrowing on `is_*` / `instanceof` guards.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Fixtures exercise scalar narrowing (functions and methods), negated guards, the early-return
//!   idiom, `instanceof` narrowing with method dispatch on a runtime-Mixed receiver, `if`/`elseif`
//!   chains, and `: never`-function divergence that keeps the complement after an exhaustive chain.
//!   The guarded variables are untyped parameters that are unions at runtime (heterogeneous calls),
//!   so these tests depend on both the union parameter inference and the narrowing. Outputs match PHP.
//! - Receivers typed by an interface or a parent class and narrowed to a class with a method the
//!   declared type lacks dispatch on the runtime class.

use super::*;

/// Null guard spellings join a locally initialized nullable object on both reachable exits.
#[test]
fn test_nullable_object_lazy_local_join_guard_spellings() {
    for guard in ["$service === null", "null === $service", "is_null($service)", "!isset($service)"] {
        let source = format!(r#"<?php
class Service {{ public function value(): int {{ return 7; }} }}
final class SpecializedService extends Service {{}}
function ensure(?Service $service): Service {{
    if ({guard}) {{ $service = new Service(); }}
    return $service;
}}
function ensureSpecialized(?Service $service): Service {{
    if ({guard}) {{ $service = new SpecializedService(); }}
    return $service;
}}
function ensureBoth(?Service $service): Service {{
    if ({guard}) {{ $service = new Service(); }}
    else {{ $service = new Service(); }}
    return $service;
}}
$existing = new Service();
echo ensure(null)->value(), "|", ensure($existing)->value(), "|";
echo ensure($existing) === $existing ? "same" : "different";
echo "|", ensureSpecialized(null)->value(), "|";
echo ensureSpecialized($existing) === $existing ? "same" : "different";
echo "|", ensureBoth(null)->value(), "|", ensureBoth($existing)->value();
"#);
        assert_eq!(compile_and_run(&source), "7|7|same|7|same|7|7", "guard: {guard}");
    }
}

/// Verifies the literal `false` subtype remains callable and uses the normal boolean runtime
/// representation while `int|false` narrows to int after a divergent strict-false guard.
#[test]
fn test_literal_false_type_and_strict_guard_runtime() {
    let out = compile_and_run(
        r#"<?php
        function onlyFalse(false $value): string { return $value === false ? "false" : "bad"; }
        function returnFalse(): false { return false; }
        function requireInt(int|false $value): int {
            if ($value === false) { throw new Exception("false"); }
            return $value;
        }
        echo onlyFalse(returnFalse()), ":", requireInt(9);
        "#,
    );
    assert_eq!(out, "false:9");
}

/// Verifies a builtin `int|false` result keeps the literal-false member precise, allowing the
/// standard divergent guard to leave a plain integer on the fallthrough path.
#[test]
fn test_builtin_false_sentinel_narrows_to_success_type() {
    let out = compile_and_run(
        r#"<?php
        function requirePosition(string $haystack, string $needle): int {
            $position = strpos($haystack, $needle);
            if ($position === false) { throw new Exception("not found"); }
            return $position;
        }
        echo requirePosition("abcdef", "cd");
        "#,
    );
    assert_eq!(out, "2");
}

/// Verifies an unrelated local assignment preserves a stable property narrowing in the same
/// branch; invalidation is scoped to the receiver that was actually rebound.
#[test]
fn test_property_narrowing_survives_unrelated_local_assignment() {
    let out = compile_and_run(
        r#"<?php
        final class NarrowedValue { public function __construct(public string $text) {} }
        final class NarrowedBox {
            public function __construct(public ?NarrowedValue $value) {}
        }
        function readBox(NarrowedBox $box): NarrowedValue {
            if (!$box->value instanceof NarrowedValue) { throw new Exception("missing"); }
            $unrelated = 1;
            return $box->value;
        }
        echo readBox(new NarrowedBox(new NarrowedValue("ok")))->text;
        "#,
    );
    assert_eq!(out, "ok");
}

/// Verifies `is_int` narrowing in a function: the then-branch uses the value as an int and the
/// else-branch as a string, with the parameter being `int|string` across the two call sites.
#[test]
fn test_is_int_narrowing_function_then_else() {
    let out = compile_and_run(
        r#"<?php
        function f($x): void {
            if (is_int($x)) { echo "int:", $x, "\n"; } else { echo "str:", $x, "\n"; }
        }
        f(5);
        f("hi");
        "#,
    );
    assert_eq!(out, "int:5\nstr:hi\n");
}

/// Verifies `is_int` narrowing on an instance-method parameter feeding a typed `int` property:
/// the narrowed value is stored into `int $a`, while non-int calls are ignored.
#[test]
fn test_is_int_narrowing_method_into_typed_property() {
    let out = compile_and_run(
        r#"<?php
        class Bar {
            public int $a = 0;
            public function set($x): void { if (is_int($x)) { $this->a = $x; } }
        }
        $o = new Bar();
        $o->set(7);
        $o->set("ignored");
        echo $o->a;
        "#,
    );
    assert_eq!(out, "7");
}

/// Verifies a negated guard (`!is_int`) narrows the else-path (fallthrough) to int.
#[test]
fn test_negated_is_int_guard_narrows_fallthrough() {
    let out = compile_and_run(
        r#"<?php
        function f($x): string { if (!is_int($x)) { return "notint"; } return "int:" . $x; }
        echo f(5), "|", f("hi");
        "#,
    );
    assert_eq!(out, "int:5|notint");
}

/// Verifies `is_string` narrowing lets the guarded value be used by a string builtin.
#[test]
fn test_is_string_narrowing_allows_strlen() {
    let out = compile_and_run(
        r#"<?php
        function f($x): int { if (is_string($x)) { return strlen($x); } return -1; }
        echo f("abc"), "|", f(5);
        "#,
    );
    assert_eq!(out, "3|-1");
}

/// Verifies the early-return idiom: a guard with no `else` whose body always returns narrows the
/// statements after the `if` to the complement type.
#[test]
fn test_early_return_guard_narrows_remainder() {
    let out = compile_and_run(
        r#"<?php
        function f($x): string { if (!is_string($x)) { return "no"; } return "len" . strlen($x); }
        echo f("abc"), "|", f(5);
        "#,
    );
    assert_eq!(out, "len3|no");
}

/// Verifies `instanceof` narrowing lets a method be called on the narrowed object, dispatched on
/// the runtime class of a value that is `Foo|int` at runtime.
#[test]
fn test_instanceof_narrowing_allows_method_call() {
    let out = compile_and_run(
        r#"<?php
        class Foo { public function ts(): int { return 42; } }
        function g($x): int { if ($x instanceof Foo) { return $x->ts(); } return -1; }
        echo g(new Foo()), "|", g(5);
        "#,
    );
    assert_eq!(out, "42|-1");
}

/// Verifies `instanceof` narrowing picks one class out of a union of two object classes and
/// dispatches its method correctly, with the non-matching class taking the else-path.
#[test]
fn test_instanceof_narrowing_two_object_union() {
    let out = compile_and_run(
        r#"<?php
        class A { public function name(): string { return "A"; } }
        class B { public function name(): string { return "B"; } }
        function pick($x): string { if ($x instanceof A) { return $x->name(); } return "notA"; }
        echo pick(new A()), "|", pick(new B());
        "#,
    );
    assert_eq!(out, "A|notA");
}

/// Verifies a parameter typed by an interface, narrowed by `instanceof` to a class, can call a
/// method only the class declares; the other branch still calls the interface method.
#[test]
fn test_instanceof_narrowed_interface_receiver_calls_class_method() {
    let out = compile_and_run(
        r#"<?php
        interface Shape { public function name(): string; }
        final class Square implements Shape {
            public function name(): string { return "square"; }
            public function side(): int { return 3; }
        }
        final class Circle implements Shape { public function name(): string { return "circle"; } }
        function describe(Shape $shape): string {
            if ($shape instanceof Square) { return $shape->name() . " " . $shape->side(); }
            return $shape->name();
        }
        echo describe(new Square()), "|", describe(new Circle());
        "#,
    );
    assert_eq!(out, "square 3|circle");
}

/// Verifies a parameter typed by a parent class, narrowed by `instanceof` to a subclass, can call
/// a method only the subclass declares.
#[test]
fn test_instanceof_narrowed_parent_receiver_calls_subclass_method() {
    let out = compile_and_run(
        r#"<?php
        class Animal { public function kind(): string { return "animal"; } }
        class Dog extends Animal { public function bark(): string { return "woof"; } }
        function speak(Animal $animal): string {
            if ($animal instanceof Dog) { return $animal->bark(); }
            return $animal->kind();
        }
        echo speak(new Dog()), "|", speak(new Animal());
        "#,
    );
    assert_eq!(out, "woof|animal");
}

/// Verifies the early-return form narrows an interface-typed receiver for the rest of the body.
#[test]
fn test_negated_instanceof_early_return_narrows_interface_receiver() {
    let out = compile_and_run(
        r#"<?php
        interface Shape { public function name(): string; }
        final class Square implements Shape {
            public function name(): string { return "square"; }
            public function side(): int { return 4; }
        }
        final class Circle implements Shape { public function name(): string { return "circle"; } }
        function side(Shape $shape): int {
            if (!$shape instanceof Square) { return 0; }
            return $shape->side();
        }
        echo side(new Square()), "|", side(new Circle());
        "#,
    );
    assert_eq!(out, "4|0");
}

/// Verifies the full overload pattern: an `is_int` guard stores the int into a typed property,
/// while the else-branch calls a method on the narrowed object (dispatched on its runtime class).
#[test]
fn test_overload_pattern_int_or_object() {
    let out = compile_and_run(
        r#"<?php
        class Foo { public function ts(): int { return 42; } }
        class Bar {
            public int $a = 0;
            public int $b = 0;
            public function set($x): void {
                if (is_int($x)) { $this->a = $x; } else { $this->b = $x->ts(); }
            }
        }
        $o = new Bar();
        $o->set(5);
        $o->set(new Foo());
        echo $o->a, "|", $o->b;
        "#,
    );
    assert_eq!(out, "5|42");
}

/// Tests flow-sensitive narrowing across an `if` / `elseif` / `else` chain.
/// Each clause should see the appropriate narrowed (or complement) type.
#[test]
fn test_elseif_narrowing_chain() {
    let out = compile_and_run(
        r#"<?php
        function describe($x): string {
            if (is_int($x)) {
                return "int:" . ($x + 1);
            } elseif (is_string($x)) {
                return "str:" . $x;
            }
            return "other";
        }
        echo describe(41), "|", describe("hi"), "|", describe(3.14);
        "#,
    );
    assert_eq!(out, "int:42|str:hi|other");
}

/// Tests that a branch ending in a `: never` function call lets the code after an
/// if/elseif chain (with no final else) keep the complement type. After the chain `$x`
/// must be narrowed to `int`, which the `: int` return type requires; without `never`
/// detection `$x` would still be `mixed` and `return $x` would be rejected (a `mixed`
/// value does not satisfy an `int` return). The `mixed` parameter avoids the method-call
/// route, which would not distinguish the cases since `mixed` receivers dispatch
/// dynamically.
#[test]
fn test_elseif_chain_with_never_divergence() {
    let out = compile_and_run(
        r#"<?php
        function fail(): never {
            throw new \Exception("boom");
        }

        function classify(mixed $x): int {
            if (is_string($x)) {
                return 0;
            } elseif (!is_int($x)) {
                fail();
            }
            // All clauses diverge and there is no else, so reaching here means every guard
            // was false => $x must be an int.
            return $x;
        }

        echo classify("hi"), "|", classify(41);
        "#,
    );
    assert_eq!(out, "0|41");
}

/// Regression: a non-diverging clause *before* a diverging type guard must not leave the
/// variable narrowed after the `if`. The `$flag` branch reaches the trailing statement
/// without ever evaluating the `instanceof` guard, so `$x` must stay `mixed` (where `+` is
/// allowed) rather than being narrowed to `Box` (where arithmetic is rejected). A rule that
/// kept the complement whenever only the last clause diverged would fail to compile here.
#[test]
fn test_narrowing_not_kept_when_earlier_clause_falls_through() {
    let out = compile_and_run(
        r#"<?php
        class Box {}
        function f(mixed $x, bool $flag): void {
            if ($flag) {
                echo "";
            } elseif (!($x instanceof Box)) {
                return;
            }
            echo $x + 1;
        }
        f(41, true);
        "#,
    );
    assert_eq!(out, "42");
}

/// Regression: when different clauses narrow different variables, every narrowed variable
/// must be restored after the `if`, not only the first. The non-diverging `$x` clause means
/// the trailing statement can run with `$y` unconstrained, so `$y` must stay `mixed` rather
/// than leaking the `Box` narrowing from its diverging clause. A single-slot restore would
/// leave `$y` as `Box` and reject the arithmetic.
#[test]
fn test_narrowing_restores_all_narrowed_variables() {
    let out = compile_and_run(
        r#"<?php
        class Box {}
        function f(mixed $x, mixed $y): void {
            if ($x instanceof Box) {
                echo "";
            } elseif (!($y instanceof Box)) {
                return;
            }
            echo $y + 1;
        }
        f(new Box(), 7);
        "#,
    );
    assert_eq!(out, "8");
}

/// Verifies a null guard whose body returns before unreachable trailing code still narrows the
/// `?array` value to `Array` for the list unpack after the `if` (issue #590 shape 1). The former
/// last-statement-only model saw the dead `echo` instead of the terminal `return` and dropped the
/// narrowing.
#[test]
fn test_narrow_after_terminal_return_before_unreachable_code() {
    let out = compile_and_run(
        r#"<?php
        function consume(?array $entry): string {
            if ($entry === null) {
                return "empty";
                echo "unreachable";
            }
            [$key, $value] = $entry;
            return $key . "=" . $value;
        }
        echo consume(["a", "b"]), "|", consume(null);
        "#,
    );
    assert_eq!(out, "a=b|empty");
}

/// Verifies a null guard whose nested `if` terminates on every branch (return / throw) narrows the
/// `?array` value for the following list unpack (issue #590 shape 2).
#[test]
fn test_narrow_after_nested_if_all_branches_terminate() {
    let out = compile_and_run(
        r#"<?php
        function consume(?array $entry, bool $flag): string {
            if ($entry === null) {
                if ($flag) {
                    return "flag";
                } else {
                    throw new Exception("missing");
                }
            }
            [$key, $value] = $entry;
            return $key . "=" . $value;
        }
        echo consume(["a", "b"], true);
        "#,
    );
    assert_eq!(out, "a=b");
}

/// Verifies `exit()` and `die()` participate in the shared structural traversal when both paths of
/// a nested `if` diverge. The old shallow checker overlay did not inspect the inner branches.
#[test]
fn test_narrow_after_nested_if_exit_and_die_paths() {
    let out = compile_and_run(
        r#"<?php
        function consume(?array $entry, bool $flag): string {
            if ($entry === null) {
                if ($flag) {
                    exit(1);
                } else {
                    die(2);
                }
            }
            [$key, $value] = $entry;
            return $key . "=" . $value;
        }
        echo consume(["a", "b"], true);
        "#,
    );
    assert_eq!(out, "a=b");
}

/// Verifies checker-known `never` calls are threaded through nested structural analysis and can
/// combine with an ordinary terminal branch.
#[test]
fn test_narrow_after_nested_if_never_and_return_paths() {
    let out = compile_and_run(
        r#"<?php
        function fail(string $message): never { throw new Exception($message); }
        function consume(?array $entry, bool $flag): string {
            if ($entry === null) {
                if ($flag) {
                    fail("missing");
                } else {
                    return "empty";
                }
            }
            [$key, $value] = $entry;
            return $key . "=" . $value;
        }
        echo consume(["a", "b"], true);
        "#,
    );
    assert_eq!(out, "a=b");
}

/// Verifies a statically infinite loop without a reachable `break` is non-fallthrough for
/// post-guard narrowing, matching the shared function-exit analysis.
#[test]
fn test_narrow_after_statically_infinite_loop() {
    let out = compile_and_run(
        r#"<?php
        function consume(?array $entry): string {
            if ($entry === null) {
                while (true) {
                    continue;
                }
            }
            [$key, $value] = $entry;
            return $key . "=" . $value;
        }
        echo consume(["a", "b"]);
        "#,
    );
    assert_eq!(out, "a=b");
}

/// Verifies a `do`/`while` whose mandatory first iteration exits through a checker-known `never`
/// call is non-fallthrough even when its condition is false.
#[test]
fn test_narrow_after_do_while_body_never_call() {
    let out = compile_and_run(
        r#"<?php
        function fail(string $message): never { throw new Exception($message); }
        function consume(?array $entry): string {
            if ($entry === null) {
                do {
                    fail("missing");
                } while (false);
            }
            [$key, $value] = $entry;
            return $key . "=" . $value;
        }
        echo consume(["a", "b"]);
        "#,
    );
    assert_eq!(out, "a=b");
}

/// Verifies a null guard whose nested `switch` exits on its single case and its `default` narrows
/// the `?array` value for the following list unpack.
#[test]
fn test_narrow_after_nested_switch_all_paths_terminate() {
    let out = compile_and_run(
        r#"<?php
        function consume(?array $entry, int $mode): string {
            if ($entry === null) {
                switch ($mode) {
                    case 1:
                        return "one";
                    default:
                        throw new Exception("missing");
                }
            }
            [$key, $value] = $entry;
            return $key . "=" . $value;
        }
        echo consume(["a", "b"], 1);
        "#,
    );
    assert_eq!(out, "a=b");
}

/// Verifies a nested exhaustive `switch` combines a checker-known `never` call with shared
/// `exit()` termination and still preserves the post-guard complement.
#[test]
fn test_narrow_after_nested_switch_never_and_exit_paths() {
    let out = compile_and_run(
        r#"<?php
        function fail(string $message): never { throw new Exception($message); }
        function consume(?array $entry, int $mode): string {
            if ($entry === null) {
                switch ($mode) {
                    case 1:
                        fail("missing");
                    default:
                        exit(2);
                }
            }
            [$key, $value] = $entry;
            return $key . "=" . $value;
        }
        echo consume(["a", "b"], 1);
        "#,
    );
    assert_eq!(out, "a=b");
}

/// Verifies a null guard whose nested `try`/`catch` exits on both the try and the catch bodies
/// narrows the `?array` value for the following list unpack.
#[test]
fn test_narrow_after_nested_try_all_paths_terminate() {
    let out = compile_and_run(
        r#"<?php
        function consume(?array $entry): string {
            if ($entry === null) {
                try {
                    throw new Exception("inner");
                } catch (Throwable $e) {
                    return "caught";
                }
            }
            [$key, $value] = $entry;
            return $key . "=" . $value;
        }
        echo consume(["a", "b"]), "|", consume(null);
        "#,
    );
    assert_eq!(out, "a=b|caught");
}

/// Verifies checker-known `never` divergence is propagated through `try` analysis while the catch
/// path uses shared `die()` termination.
#[test]
fn test_narrow_after_nested_try_never_and_die_paths() {
    let out = compile_and_run(
        r#"<?php
        function fail(string $message): never { throw new Exception($message); }
        function consume(?array $entry): string {
            if ($entry === null) {
                try {
                    fail("missing");
                } catch (Throwable $e) {
                    die(2);
                }
            }
            [$key, $value] = $entry;
            return $key . "=" . $value;
        }
        echo consume(["a", "b"]);
        "#,
    );
    assert_eq!(out, "a=b");
}

/// Verifies a null guard ending in `continue` before unreachable trailing code keeps the `?array`
/// narrowing for the list unpack later in the same loop body. `continue` cannot reach the following
/// statement even though it does not exit the function, so the complement is still sound.
#[test]
fn test_narrow_after_continue_before_unreachable_code() {
    let out = compile_and_run(
        r#"<?php
        function row(int $n): ?array {
            if ($n < 0) { return null; }
            return ["k" . $n, "v" . $n];
        }
        $out = "";
        foreach ([1, -1, 2] as $n) {
            $entry = row($n);
            if ($entry === null) {
                continue;
                echo "unreachable";
            }
            [$key, $value] = $entry;
            $out .= $key . "=" . $value . ";";
        }
        echo $out;
        "#,
    );
    assert_eq!(out, "k1=v1;k2=v2;");
}

/// Verifies shared `exit()` termination still fires when the call is not the block's last
/// statement, allowing the structural block scan to ignore unreachable trailing code.
#[test]
fn test_narrow_after_exit_before_unreachable_code() {
    let out = compile_and_run(
        r#"<?php
        function consume(?array $entry): string {
            if ($entry === null) {
                exit(1);
                echo "unreachable";
            }
            [$key, $value] = $entry;
            return $key . "=" . $value;
        }
        echo consume(["a", "b"]);
        "#,
    );
    assert_eq!(out, "a=b");
}

/// Verifies checker-known `never` divergence still fires when the call precedes unreachable
/// trailing code. The checker supplies the function-table lookup to the shared structural model.
#[test]
fn test_narrow_after_never_call_before_unreachable_code() {
    let out = compile_and_run(
        r#"<?php
        function fail(string $m): never { throw new Exception($m); }
        function consume(?array $entry): string {
            if ($entry === null) {
                fail("empty");
                echo "unreachable";
            }
            [$key, $value] = $entry;
            return $key . "=" . $value;
        }
        echo consume(["a", "b"]);
        "#,
    );
    assert_eq!(out, "a=b");
}

/// Verifies the classic singleton: a nullable static property narrowed by an `=== null` guard
/// whose then-branch assigns it is non-null on both merge paths, so the `: S` return checks.
#[test]
fn test_nullable_static_property_singleton_narrows_after_if_assign() {
    let out = compile_and_run(
        r#"<?php
class S {
    private static ?S $inst = null;
    public int $v = 7;
    public static function get(): S {
        if (self::$inst === null) { self::$inst = new S(); }
        return self::$inst;
    }
}
echo S::get()->v, S::get()->v;
"#,
    );
    assert_eq!(out, "77");
}

/// Verifies `!isset(self::$p)` narrows the same way `self::$p === null` does.
#[test]
fn test_nullable_static_property_singleton_narrows_after_isset_guard() {
    let out = compile_and_run(
        r#"<?php
class S {
    private static ?S $inst = null;
    public int $v = 7;
    public static function get(): S {
        if (!isset(self::$inst)) { self::$inst = new S(); }
        return self::$inst;
    }
}
echo S::get()->v;
"#,
    );
    assert_eq!(out, "7");
}

/// Verifies `self::$p ??= new S();` leaves the static property non-null for the following return.
#[test]
fn test_nullable_static_property_narrows_after_null_coalescing_assign() {
    let out = compile_and_run(
        r#"<?php
class S {
    private static ?S $inst = null;
    public int $v = 7;
    public static function get(): S {
        self::$inst ??= new S();
        return self::$inst;
    }
}
echo S::get()->v;
"#,
    );
    assert_eq!(out, "7");
}

/// Verifies the early-return singleton shape: `!== null` narrows the guarded return, and the
/// assignment after the `if` narrows the fall-through return.
#[test]
fn test_nullable_static_property_narrows_after_strict_not_null_early_return() {
    let out = compile_and_run(
        r#"<?php
class S {
    private static ?S $inst = null;
    public int $v = 7;
    public static function get(): S {
        if (self::$inst !== null) { return self::$inst; }
        self::$inst = new S();
        return self::$inst;
    }
}
echo S::get()->v, S::get()->v;
"#,
    );
    assert_eq!(out, "77");
}

/// Verifies the same narrowing on an INSTANCE property, through both the guarded-assign and the
/// `??=` shapes.
///
/// The two shapes live on separate classes on purpose: `$obj->prop ??= <expr>` currently
/// miscompiles when the property is ALREADY set (an unrelated, pre-existing EIR gap that also
/// reproduces without any narrowing), so each `??=` here runs exactly once on a null property.
#[test]
fn test_nullable_instance_property_lazy_initialization_narrows() {
    let out = compile_and_run(
        r#"<?php
class Node { public int $v = 3; }
class Holder {
    private ?Node $n = null;
    public function get(): Node {
        if ($this->n === null) { $this->n = new Node(); }
        return $this->n;
    }
}
class Lazy {
    private ?Node $n = null;
    public function get(): Node {
        $this->n ??= new Node();
        return $this->n;
    }
}
$h = new Holder();
echo $h->get()->v, $h->get()->v;
$l = new Lazy();
echo $l->get()->v;
"#,
    );
    assert_eq!(out, "333");
}

/// Verifies the branch join also fires when both arms assign: the merged fact is the union of the
/// two branch-exit types, not the declared nullable type.
#[test]
fn test_nullable_static_property_join_across_both_branches() {
    let out = compile_and_run(
        r#"<?php
class S {
    private static ?S $inst = null;
    public int $v = 7;
    public static function get(): S {
        if (self::$inst === null) { self::$inst = new S(); } else { self::$inst = new S(); }
        return self::$inst;
    }
}
echo S::get()->v;
"#,
    );
    assert_eq!(out, "7");
}

/// A guard on a `readonly` property of `$this` survives a call: `$this->plugin->name()` inside
/// `if ($this->plugin instanceof Sold)` cannot write `$this->plugin` again, and `$this` cannot
/// be rebound, so a later `$this->plugin->count()` still reads it as `Sold`. Every call used to
/// drop all property narrowings, and the second read failed with "Undefined method:
/// Plugin::count".
#[test]
fn test_readonly_property_narrowing_survives_a_call() {
    let out = compile_and_run(
        r#"<?php
interface Plugin { public function name(): string; }
final readonly class Sold implements Plugin
{
    public function name(): string { return "sold"; }
    public function count(): int { return 7; }
}
final readonly class Other implements Plugin { public function name(): string { return "other"; } }
final readonly class Report
{
    public function __construct(private Plugin $plugin) {}
    public function line(): string
    {
        if ($this->plugin instanceof Sold) {
            return $this->plugin->name() . " " . $this->plugin->count();
        }
        return $this->plugin->name();
    }
}
echo (new Report(new Sold()))->line(), "|", (new Report(new Other()))->line(), "\n";
"#,
    );
    assert_eq!(out, "sold 7|other\n");
}

/// A compound guard whose later operand calls a builtin, a user function or a method keeps the
/// earlier narrowing at runtime: `string|false` and `?string` locals are read as strings after
/// the guard, on the early-return, throwing and `&&` body shapes. The checker used to reject
/// each of these functions.
#[test]
fn test_compound_guard_with_a_calling_operand_narrows_at_runtime() {
    let out = compile_and_run(
        r#"<?php
declare(strict_types=1);
function take(string $path): string { return $path; }
function directory(?string $path): string {
    if ($path === null || !is_dir($path)) { return "no"; }
    return take($path);
}
function resolve(string $path): string {
    $resolved = realpath($path);
    if ($resolved === false || !is_dir($resolved)) { throw new RuntimeException("invalid"); }
    return take($resolved);
}
function configured(bool $set, string $value): string|false { return $set ? $value : false; }
function preference(?string $directory, bool $set, string $value): string {
    if ($directory === null) {
        $configured = configured($set, $value);
        if ($configured !== false && str_starts_with($configured, "/")) {
            $directory = $configured;
        } else {
            $directory = "/fallback";
        }
    }
    return $directory;
}
final class Rule { public function accepts(string $s): bool { return strlen($s) > 2; } }
function ruled(string|false $value, Rule $rule): string {
    if ($value !== false && $rule->accepts($value)) { return strtoupper($value); }
    return "short";
}
echo directory(null), directory("/"), directory("/elephc-missing-directory"), "|";
echo resolve("/"), "|";
try { resolve("/elephc-missing-directory"); } catch (RuntimeException $e) { echo $e->getMessage(), "|"; }
echo preference(null, true, "/configured"), preference(null, true, "relative"), preference(null, false, ""), preference("/explicit", true, "/x"), "|";
echo ruled("abcd", new Rule()), ruled("a", new Rule()), ruled(false, new Rule()), "\n";
"#,
    );
    assert_eq!(out, "no/no|/|invalid|/configured/fallback/fallback/explicit|ABCDshortshort\n");
}

/// Both arms assign the same object: tracking the `Void` entry must not add a null member when
/// every path replaces it, or valid definite-assignment code would be refused (#2696).
#[test]
fn test_null_local_assigned_in_both_if_branches_keeps_the_object() {
    let out = compile_and_run(
        r#"<?php
class BranchConn { public int $n = 0; }

function f(bool $flag): int {
    $c = null;
    if ($flag) {
        $c = new BranchConn();
    } else {
        $c = new BranchConn();
    }
    $c->n = 7;
    return $c->n;
}

echo f(false), " ", f(true), "\n";
"#,
    );
    assert_eq!(out, "7 7\n");
}

/// Verifies an `is_array()` guard narrows a `mixed` value, in the guarded branch and after an
/// early exit, so it can be returned as `array` there.
#[test]
fn test_is_array_narrows_a_mixed_value() {
    let out = compile_and_run(
        r#"<?php
function asList(mixed $v): array
{
    if (is_array($v)) {
        return $v;
    }
    return [];
}
function orFail(mixed $v): array
{
    if (!is_array($v)) {
        throw new Exception("not a list");
    }
    return $v;
}
$data = json_decode('[1,2,3]', true);
echo count(asList($data)), "|", count(asList("x")), "|", count(orFail($data)), "\n";
"#,
    );
    assert_eq!(out, "3|0|3\n");
}

/// Verifies an early exit inside an `if` narrows only the paths through it: after the enclosing
/// `if`, which either returned or never ran the inner guard, `$value` is `mixed` again.
#[test]
fn test_early_exit_narrowing_stays_inside_its_enclosing_if() {
    let out = compile_and_run(
        r#"<?php
final class H { public int $h = 7; }
function f(int $kind, mixed $value): int {
    if ($kind === 3) {
        if (!is_array($value)) { throw new Exception("x"); }
        return count($value);
    }
    return $value->h;
}
function g(int $kind, mixed $value): string {
    if ($kind === 3) {
        if (!is_array($value)) { return "scalar"; }
        echo count($value), ":";
    }
    return is_object($value) ? "object" : "array";
}
echo f(1, new H()), "|", f(3, [1, 2]), "|", g(1, new H()), "|", g(3, [1]), "\n";
"#,
    );
    assert_eq!(out, "7|2|object|1:array\n");
}

/// Verifies an `is_array()` guard narrows a `mixed` value in the arms of a ternary and of a
/// `match`, beside an empty, a list or a map default, so the result can be returned as `array`.
#[test]
fn test_is_array_narrows_a_mixed_value_in_a_ternary() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
function orEmpty(mixed $v): array { return is_array($v) ? $v : []; }
function negated(mixed $v): array { return !is_array($v) ? ['none'] : $v; }
function orMap(mixed $v): array { $r = is_array($v) ? $v : ['k' => 'default']; return $r; }
function wrap(mixed $v): array { return is_array($v) ? $v : [$v]; }
function declared(array $v, bool $b): array { return $b ? $v : []; }
function matched(array $v, int $n): array { return match ($n) { 0 => $v, 1 => [], default => ['n' => $n] }; }
function scalar(mixed $v): mixed { return is_array($v) ? $v : 'scalar'; }
for ($i = 0; $i < 3; $i++) {
    echo json_encode([
        orEmpty([1, $i]), orEmpty(['a' => 'b' . $i]), orEmpty('x'), negated(5), negated([$i]), orMap(1.5),
        orMap([2]), wrap('w' . $i), wrap(['z' => $i]), declared([$i], true), declared([$i], false),
        matched(['m'], $i), scalar([$i]), scalar($i),
    ]), "\n";
}
"#,
    );
    assert!(output.success, "stdout={:?}\nstderr={}", output.stdout, output.stderr);
    let line = |i: u32| {
        let matched = ["[\"m\"]", "[]", "{\"n\":2}"][i as usize];
        format!(
            "[[1,{i}],{{\"a\":\"b{i}\"}},[],[\"none\"],[{i}],{{\"k\":\"default\"}},[2],[\"w{i}\"],\
             {{\"z\":{i}}},[{i}],[],{matched},[{i}],\"scalar\"]\n"
        )
    };
    assert_eq!(output.stdout, format!("{}{}{}", line(0), line(1), line(2)), "{}", output.stderr);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Verifies the labels of a `match (true)` narrow a `mixed` value in the arm they select, and
/// that an arm also knows every earlier label failed.
///
/// Covers a negated label, several labels on one arm, a compound label, class and null guards,
/// a label that is truthy without being `true`, and one that rebinds the value by reference.
#[test]
fn test_match_true_labels_narrow_the_arm_they_select() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
interface Shape {}
class Circle implements Shape { public int $r = 3; }
class Box implements Shape { public string $n = "box"; }
function orWrap(mixed $v): array { return match (true) { is_array($v) => $v, default => [$v] }; }
function negated(mixed $v): array { return match (true) { !is_array($v) => [$v], default => $v }; }
function each(mixed $v): string {
    return match (true) {
        is_array($v) => "a" . count($v),
        is_string($v) => strtoupper($v),
        is_int($v), is_float($v) => "n" . ($v + 1),
        $v === null => "null",
        default => "other",
    };
}
function both(mixed $v, mixed $w): array {
    return match (true) { is_array($v) && is_array($w) => [...$v, ...$w], is_array($v) => $v, is_array($w) => $w, default => [] };
}
function shape(Shape $s): string { return match (true) { $s instanceof Circle => "r" . $s->r, $s instanceof Box => $s->n, default => "?" }; }
function orEmpty(?array $v): array { return match (true) { $v === null => [], default => $v }; }
function strict(mixed $v): string { return match (true) { $v => "true", default => gettype($v) }; }
function change(mixed &$v): bool { $v = "changed"; return false; }
function rebound(mixed $v): string { return match (true) { !is_string($v) && change($v) => "no", is_array($v) => "array", default => gettype($v) }; }
for ($i = 0; $i < 2; $i++) {
    foreach ([[1, 2], "str", 5, 2.5, null, true, ["k" => "v"]] as $v) {
        echo json_encode(orWrap($v)), json_encode(negated($v)), each($v), " ", json_encode(both($v, [9])), json_encode(both([8], $v)), strict($v), " ", rebound($v), "\n";
    }
    echo shape(new Circle), shape(new Box), json_encode(orEmpty(null)), json_encode(orEmpty([4])), "\n";
}
"#,
    );
    assert!(output.success, "stdout={:?}\nstderr={}", output.stdout, output.stderr);
    assert_eq!(output.stdout, MATCH_TRUE_LABELS.repeat(2), "{}", output.stderr);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// One pass of PHP 8.5's output for the `match (true)` program above.
const MATCH_TRUE_LABELS: &str = "\
[1,2][1,2]a2 [1,2,9][8,1,2]array string\n\
[\"str\"][\"str\"]STR [9][8]string string\n\
[5][5]n6 [9][8]integer string\n\
[2.5][2.5]n3.5 [9][8]double string\n\
[null][null]null [9][8]NULL string\n\
[true][true]other [9][8]true string\n\
{\"k\":\"v\"}{\"k\":\"v\"}a1 {\"k\":\"v\",\"0\":9}{\"0\":8,\"k\":\"v\"}array string\n\
r3box[][4]\n\
";

/// Verifies a `while` left only through its condition keeps what the false condition proves, so
/// `while (!is_array($v)) { ... }` leaves an array that can be returned, read and grown.
#[test]
fn test_while_exit_condition_narrows_the_code_after_it() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
function wrap(mixed $v): array { while (!is_array($v)) { $v = [$v]; } return $v; }
function next_value(mixed $v): mixed { return $v === 3 ? [1] : 3; }
function called(mixed $v): array { while (!is_array($v)) { $v = next_value($v); } return $v; }
function skips(mixed $v): array { $n = 0; while (!is_array($v)) { if ($n++ < 2) { continue; } $v = [$n]; } return $v; }
function pairs(mixed $v): string { while (!is_array($v)) { $v = [$v]; } $s = ""; foreach ($v as $k => $x) { $s .= $k . "=" . $x . ","; } return $s; }
function grows(mixed $v): array { while (!is_array($v)) { $v = [$v]; } $v[] = 1; $v["z"] = 2; return $v; }
function text(mixed $v): string { while (!is_string($v)) { $v = "s"; } return $v . strlen($v); }
function filled(?int $n): int { while ($n === null) { $n = 4; } return $n + 1; }
function emptied(?int $n): string { while ($n !== null) { $n = $n > 2 ? null : $n + 1; } $n = 7; return "n" . $n; }
for ($i = 0; $i < 2; $i++) {
    foreach ([5, [1, 2], ["k" => 7]] as $v) {
        echo json_encode([wrap($v), called($v), skips($v), pairs($v), grows($v), text($v), text("abc")]), "\n";
    }
    echo filled(null), filled(8), emptied(1), emptied(null), "\n";
}
"#,
    );
    assert!(output.success, "stdout={:?}\nstderr={}", output.stdout, output.stderr);
    assert_eq!(output.stdout, WHILE_EXITS.repeat(2), "{}", output.stderr);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// One pass of PHP 8.5's output for the `while` program above.
const WHILE_EXITS: &str = "\
[[5],[1],[3],\"0=5,\",{\"0\":5,\"1\":1,\"z\":2},\"s1\",\"abc3\"]\n\
[[1,2],[1,2],[1,2],\"0=1,1=2,\",{\"0\":1,\"1\":2,\"2\":1,\"z\":2},\"s1\",\"abc3\"]\n\
[{\"k\":7},{\"k\":7},{\"k\":7},\"k=7,\",{\"k\":7,\"0\":1,\"z\":2},\"s1\",\"abc3\"]\n\
59n7n7\n\
";

/// Verifies a local that a closure can rewrite keeps its declared type after a `while`, so the
/// value the closure stored can be returned, whether it was captured before or after the loop.
#[test]
fn test_while_exit_condition_does_not_narrow_a_captured_reference() {
    let out = compile_and_run(
        r#"<?php
function before(mixed $v): string { $set = function () use (&$v) { $v = "ok"; }; while (!is_array($v)) { $v = []; } $set(); return $v; }
function after(mixed $v): string { while (!is_array($v)) { $v = []; } $set = function () use (&$v) { $v = "ok"; }; $set(); return $v; }
function change(mixed &$v): void { $v = "ok"; }
function passed(mixed $v): string { while (!is_array($v)) { $v = []; } change($v); return $v; }
function aliased(mixed $v): string { $r = &$v; while (!is_array($v)) { $v = []; } $r = "ok"; return $v; }
echo before(1), after(1), passed(1), aliased(1), "\n";
"#,
    );
    assert_eq!(out, "okokokok\n");
}

/// A nullable property read after an `if` must stay after the branch. Tail-sinking a copy into
/// the arm that did not assign the object lowers `prop_get` on a `Void` receiver and aborts the
/// backend; left after the branch, the read observes the joined `C|null` (#2699).
#[test]
fn test_nullable_property_read_after_if_stays_after_the_branch() {
    let out = compile_and_run(
        r#"<?php
class MaybeProp { public int $n = 1; }

function read_prop(bool $flag): void {
    $c = null;
    if ($flag) {
        $c = new MaybeProp();
    }
    echo $c->n;
}

function read_dynamic(bool $flag, string $property): void {
    $c = null;
    if ($flag) {
        $c = new MaybeProp();
    }
    echo $c->$property;
}

read_prop(true);
echo "|";
read_prop(false);
echo "|";
read_dynamic(true, "n");
echo "|";
read_dynamic(false, "n");
echo "|\n";
"#,
    );
    assert_eq!(out, "1||1||\n");
}

/// The mirror of the #2699 shape: the local STARTS as an object and a branch sets it to `null`.
/// A null store into an object-typed local must widen it to `C|null`; it was absorbed by
/// `merged_assignment_type`, which hid the null from the post-`if` join, so no nullable-read
/// site was recorded and DCE tail-sank the read into the null arm (`prop_get for receiver PHP
/// type Void`). Left after the branch, the read observes the joined `C|null` and matches PHP.
#[test]
fn test_nullable_property_read_after_if_when_a_branch_nulls_the_object() {
    let out = compile_and_run(
        r#"<?php
class MaybeProp { public int $n = 1; }

function read_nulled(bool $flag): void {
    $c = new MaybeProp();
    if ($flag) {
        $c = null;
    }
    var_dump($c->n);
}

function read_nulled_else(bool $flag): void {
    $c = new MaybeProp();
    if ($flag) {
        $c = null;
    } else {
        $c = new MaybeProp();
    }
    var_dump($c->n);
}

function read_nulled_switch(int $k): void {
    $c = new MaybeProp();
    switch ($k) {
        case 0: $c = null; break;
        case 1: $c = new MaybeProp(); break;
    }
    var_dump($c->n);
}

function read_nulled_param(MaybeProp $c, bool $flag): void {
    if ($flag) {
        $c = null;
    }
    var_dump($c->n);
}

read_nulled(true);
read_nulled(false);
read_nulled_else(true);
read_nulled_else(false);
read_nulled_switch(0);
read_nulled_switch(1);
read_nulled_switch(2);
read_nulled_param(new MaybeProp(), true);
read_nulled_param(new MaybeProp(), false);
"#,
    );
    assert_eq!(out, "NULL\nint(1)\nNULL\nint(1)\nNULL\nint(1)\nint(1)\nNULL\nint(1)\n");
}

/// `return $c->n;` after an `if`, on both nullable shapes and with a declared `?int` return.
/// The DCE veto keeps the return after the branch; the joined local is boxed, so the read
/// result arrives as a boxed `Mixed` while the return slot is the inline `TaggedScalar`.
/// `lower_runtime_call` now unboxes it through `coerce_loaded_value_to_tagged_scalar` (the
/// helper the `Return` terminator and every other consumer use) instead of aborting with
/// `runtime_call from PHP type Mixed to PHP type TaggedScalar` (#2699, `return` shape).
#[test]
fn test_nullable_property_read_return_after_if() {
    let out = compile_and_run(
        r#"<?php
class MaybeProp { public int $n = 1; }

function return_prop(bool $flag) {
    $c = null;
    if ($flag) {
        $c = new MaybeProp();
    }
    return $c->n;
}

function return_nulled(bool $flag) {
    $c = new MaybeProp();
    if ($flag) {
        $c = null;
    }
    return $c->n;
}

function return_typed(bool $flag): ?int {
    $c = null;
    if ($flag) {
        $c = new MaybeProp();
    }
    return $c->n;
}

var_dump(return_prop(true));
var_dump(return_prop(false));
var_dump(return_nulled(true));
var_dump(return_nulled(false));
var_dump(return_typed(true));
var_dump(return_typed(false));
"#,
    );
    assert_eq!(out, "int(1)\nNULL\nNULL\nint(1)\nint(1)\nNULL\n");
}

/// Verifies `is_object()` splits a union into its object members and the rest, in an `if`/`else`,
/// a negated guard, a ternary, a compound guard, a `match (true)` and a `while` exit (#1892).
/// A closure is an object, `iterable` splits into its `Traversable` and array halves, and
/// `mixed` keeps its dynamic member access.
#[test]
fn test_is_object_narrows_both_sides_of_a_union() {
    let source = r#"<?php
class A { public int $n = 1; public function a(): string { return "a"; } }
final class Items implements IteratorAggregate { public function getIterator(): Iterator { return new ArrayIterator([7, 8]); } }
function size(array $a): int { return count($a); }
function cls(object $a): string { return get_class($a); }
function items(array|object $d): array { if (is_object($d)) { $i = (array) $d; } else { $i = $d; } return $i; }
function negated(array|A $d): string { if (!is_object($d)) { return "arr" . size($d); } return $d->a() . $d->n; }
function either(string|A|null $d): string { if (is_object($d)) return $d->a(); return $d ?? "null"; }
function called(array|callable $d): string { if (is_object($d)) { return "o" . $d(1); } return is_array($d) ? "a" : "s"; }
function walk(iterable|int $d): string { if (is_object($d)) { $s = "o"; foreach ($d as $x) { $s .= $x; } return $s; } return is_int($d) ? "i" : "a" . size($d); }
function any(mixed $d): string { if (\is_object($d)) { return cls($d) . ($d instanceof A ? $d->a() : ""); } return gettype($d); }
function compound(array|A $d): string { if (is_object($d) && $d->n === 1) { return $d->a(); } if (is_object($d) || count($d) > 1) { return "m"; } return "z" . size($d); }
function matched(array|A $d): array { return match (true) { is_object($d) => [$d->a()], default => $d }; }
function looped(array|A $d): int { while (is_object($d)) { $d = [1, 2, 3]; } return size($d); }
$two = new A;
$two->n = 2;
for ($i = 0; $i < 2; $i++) {
    echo json_encode([items(["a" => 1]), items((object) ["b" => 2])]), "\n";
    echo negated([1, 2]), negated(new A), "|", either(null), either(new A), either("str"), "|";
    echo called([1]), called(fn($x) => $x), called("strlen"), "|", walk([1]), walk(new Items), walk(3), "|";
    echo any([1]), any(new Items), any(new A), any(null), "|", compound(new A), compound($two), compound([1]), compound([1, 2]), "|";
    echo matched(new A)[0], matched([1, 2])[1], looped(new A), looped([1, 2]), "\n";
}
"#;
    let output = compile_and_run_with_heap_debug(source);
    assert!(output.success, "stdout={:?}\nstderr={}", output.stdout, output.stderr);
    let expected = "[{\"a\":1},{\"b\":2}]\narr2a1|nullastr|ao1s|a1o78i|arrayItemsAaNULL|amz1m|a232\n";
    assert_eq!(output.stdout, expected.repeat(2), "{}", output.stderr);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Verifies a local assigned by a later operand of a `&&` chain is readable in the guarded code at
/// the type the assignment left, and that a truthy local or assignment drops `null` and `false`
/// (#2317). The false side keeps every falsy value (`""`, `"0"`, `0`, `[]`).
#[test]
fn test_truthy_guard_narrows_a_local_assigned_in_the_condition() {
    let source = r#"<?php
class A { public int $n = 1; public function a(): string { return "a"; } }
function text(string $p): ?string { return $p === "a" ? "7t" : ($p === "z" ? "0" : null); }
function wrap(string $p): string { return "[$p]"; }
function lists(int $p): array|false { return $p > 1 ? [1, 2] : ($p ? [] : false); }
function size(array $a): int { return count($a); }
function number(int $p): ?int { return $p ? $p - 1 : null; }
function twice(int $x): int { return $x * 2; }
function object(int $n): ?A { return $n ? new A : null; }
function chained(string $f): string { if (strlen($f) > 0 && $t = text($f)) { return wrap($t); } return "none"; }
function single(string $f): string { if ($t = text($f)) { return wrap($t); } return var_export($t, true); }
function early(string $f): string { $t = text($f); if (!$t) { return "n" . var_export($t, true); } return wrap($t); }
function choice(string $f): string { return ($t = text($f)) ? wrap($t) : var_export($t, true); }
function sized(int $f): string { if ($f < 5 && $t = lists($f)) { return "c" . size($t); } return "x"; }
function strict(int $f): string { if ($f < 5 && ($t = lists($f)) !== false) { return "c" . size($t); } return "x"; }
function measured(int $f): string { if ($f < 5 && strlen($t = "v" . $f) > 1) { return "l" . strlen($t); } return "x"; }
function counted(int $n): string { $s = ""; while ($t = number($n--)) { $s .= twice($t) . ","; } return $s . var_export($t, true); }
function member(int $n): string { if ($n < 9 && $o = object($n)) { return $o->a() . $o->n; } return "x"; }
function kept(int $a): string { if (!($a && $t = text("a"))) { return "x"; } return wrap($t); }
function several(int $a): string { if ($a && ($t = text("a")) && $u = text($t === "7t" ? "a" : "b")) { return wrap($t) . wrap($u); } return "n"; }
function falsy(string|int|false|null $t): string { if ($t) { return gettype($t); } return var_export($t, true); }
function retyped(int $a): string { if ($a && $t = text("a")) { $t = (int) $t; } else { $t = 0; } return "" . ($t + 1); }
for ($i = 0; $i < 2; $i++) {
    foreach (["a", "b", "", "z"] as $f) { echo chained($f), single($f), early($f), choice($f), " "; }
    echo "\n";
    foreach ([0, 1, 2, 9] as $n) { echo sized($n), strict($n), counted($n), member($n), " "; }
    echo "\n", measured(9), measured(1), kept(0), kept(1), several(0), several(1), "|";
    foreach (["a", "", "0", 0, 3, false, null] as $v) { echo falsy($v), ","; }
    echo "|", retyped(0), retyped(1), "\n";
}
"#;
    let output = compile_and_run_with_heap_debug(source);
    assert!(output.success, "stdout={:?}\nstderr={}", output.stdout, output.stderr);
    assert_eq!(output.stdout, TRUTHY_GUARDS.repeat(2), "{}", output.stderr);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// One pass of PHP 8.5's output for the truthy-guard program above.
const TRUTHY_GUARDS: &str = "\
[7t][7t][7t][7t] noneNULLnNULLNULL noneNULLnNULLNULL none'0'n'0''0' \n\
xxNULLx xc00a1 c2c22,0a1 xx16,14,12,10,8,6,4,2,0x \n\
xl2x[7t]n[7t][7t]|string,'','0',0,integer,false,NULL,|18\n\
";

/// Verifies a local that only a boolean operand bound may still take another type from a later
/// store or a later chain, as it did before its type was known to the guarded code.
#[test]
fn test_operand_bound_local_takes_another_type_from_a_later_store() {
    let out = compile_and_run(
        r#"<?php
function text(int $a): ?string { return $a ? "7t" : null; }
function after(int $a): string { if ($a && $t = strrev("ab")) { echo strlen($t); } $t = 5; return "" . ($t + 1); }
function parts(int $a): string { if ($a && $t = text($a)) { $t = explode("t", $t); return $t[0]; } return "n"; }
function otherwise(int $a): string { if ($a && $t = text($a)) { return $t; } else { $t = 4; } return "" . ($t + 1); }
function split(int $a): string { if ($a === 1 && $t = strrev("ab")) { return gettype($t); } elseif ($a === 2 && $t = 5) { return gettype($t) . ($t + 1); } return "n"; }
function thrice(int $a): string {
    $out = "";
    if ($a === 1 && $t = text($a)) { $out .= strtoupper($t); } elseif ($a === 2 && $t = strlen("abc")) { $out .= $t + 1; }
    if ($a === 3 && $t = [1, 2]) { $out .= count($t); }
    return $out . ";";
}
echo after(0), after(1), "|", parts(0), parts(1), "|", otherwise(0), otherwise(1), "|";
echo split(0), split(1), split(2), "|", thrice(0), thrice(1), thrice(2), thrice(3), "\n";
"#,
    );
    assert_eq!(out, "626|n7|57t|nstringinteger6|;7T;4;2;\n");
}

/// Verifies a local holding one array layout takes a value declared `array` in a branch or a loop,
/// where the layout is only known at run time, and keeps PHP's copy-on-write through it (#1892).
#[test]
fn test_array_local_takes_a_value_declared_array() {
    let source = r#"<?php
function items(array|object $d): array { if (is_object($d)) { $i = (array) $d; } else { $i = $d; } return $i; }
function cast(object $o, array $a, bool $b): array { $i = (array) $o; if ($b) { $i = $a; $i[] = 5; } $i["z"] = 1; return $i; }
function ints(array $a, bool $b): string { $i = [1, 2]; if ($b) { $i = $a; } $s = ""; foreach ($i as $k => $v) { $s .= $k . $v; } return $s . count($i); }
function loops(array $a, int $n): string { $i = ["s" => "t"]; $o = ""; for ($k = 0; $k < $n; $k++) { $o .= json_encode($i); $i = $a; $i[] = $k; } return $o . json_encode($i) . json_encode($a); }
function shares(array $a, bool $b): string { $i = [[1], [2]]; $c = $i; if ($b) { $i = $a; } $i[0] = "w"; return json_encode($i) . json_encode($c) . json_encode($a); }
function catches(array $a, bool $b): string { $i = ["x"]; try { if ($b) { $i = $a; throw new Exception("e"); } } catch (Exception $e) { return $e->getMessage() . json_encode($i); } return json_encode($i); }
for ($i = 0; $i < 2; $i++) {
    echo json_encode(items(["a" => 1])), json_encode(items([1, 2])), json_encode(items((object) ["b" => 2])), "|";
    echo json_encode(cast((object) ["b" => 2], ["a" => 1], true)), json_encode(cast((object) ["b" => 2], [1], false)), json_encode(cast((object) ["b" => 2], [1], true)), "|";
    echo ints(["k" => "v"], true), ints([7], true), ints([], false), "|", loops(["k" => "v"], 2), loops([4], 1), loops([], 0), "|";
    echo shares(["k" => "v"], true), shares([[3]], true), shares([], false), catches(["k" => "v"], true), catches([], false), "\n";
}
"#;
    let output = compile_and_run_with_heap_debug(source);
    assert!(output.success, "stdout={:?}\nstderr={}", output.stdout, output.stderr);
    assert_eq!(output.stdout, ARRAY_LOCAL_STORES.repeat(2), "{}", output.stderr);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// One pass of PHP 8.5's output for the array-store program above.
const ARRAY_LOCAL_STORES: &str = "\
{\"a\":1}[1,2]{\"b\":2}|{\"a\":1,\"0\":5,\"z\":1}{\"b\":2,\"z\":1}{\"0\":1,\"1\":5,\"z\":1}|kv107101122|{\"s\":\"t\"}{\"k\":\"v\",\"0\":0}{\"k\":\"v\",\"0\":1}{\"k\":\"v\"}{\"s\":\"t\"}[4,0][4]{\"s\":\"t\"}[]|{\"k\":\"v\",\"0\":\"w\"}[[1],[2]]{\"k\":\"v\"}[\"w\"][[1],[2]][[3]][\"w\",[2]][[1],[2]][]e{\"k\":\"v\"}[\"x\"]\n\
";

/// Verifies `A || B` over a `mixed` value reads as the union of both alternatives when each is an
/// array or an object, so a declared return type can accept it (#2315). Every
/// other use keeps the run-time behaviour of the `mixed` value: a call that binds it to `array`,
/// a member only one alternative has, and a copy that later takes another type.
#[test]
fn test_guard_alternatives_of_arrays_and_objects_keep_their_union() {
    let source = r#"<?php
class A { public int $n = 3; public function name(): string { return "A"; } }
class B { public function name(): string { return "B"; } }
function node(mixed $v): array|A|null { return $v instanceof A || \is_array($v) ? $v : null; }
function branch(mixed $v): array|A|null { if (is_array($v) || $v instanceof A) { return $v; } return null; }
function param(array|A $v): string { return is_array($v) ? "a" . count($v) : "o" . $v->n; }
function passes(mixed $v): string { if (is_array($v) || $v instanceof A) { $w = $v; return param($v) . param($w); } return "x"; }
function rest(mixed $v): string { if (!is_array($v) && !$v instanceof A) { return "x"; } return param($v); }
function label(mixed $v): string { return match (true) { is_array($v), $v instanceof A => param($v), default => "x" }; }
function object(mixed $v): A|B|null { return $v instanceof A || $v instanceof B ? $v : null; }
function named(mixed $v): string { if ($v instanceof A || $v instanceof B) { return $v->name(); } return "x"; }
function walk(mixed $v): ?iterable { return is_array($v) || $v instanceof Traversable ? $v : null; }
function each(mixed $v): int { $s = 0; foreach (walk($v) ?? [] as $x) { $s += $x; } return $s; }
function late(mixed $v): array|A { if (!(is_array($v) || $v instanceof A)) { return []; } return $v; }
function picked(mixed $v): array|A|null { return match (true) { is_array($v) || $v instanceof A => $v, default => null }; }
function counts(array $v): int { return count($v); }
function checked(mixed $v): string { if (is_array($v) || $v instanceof A) { try { return "c" . counts($v); } catch (TypeError $e) { return "TE"; } } return "x"; }
function retypes(mixed $v): string { if ($v instanceof A || $v instanceof B) { $w = $v; $w = 3; return ($v->n ?? "q") . $w; } return "x"; }
function sized(mixed $v): int { return is_array($v) || $v instanceof Countable ? count($v) : -1; }
function at(mixed $v): string { if (is_array($v) || $v instanceof ArrayAccess) { $v["z"] = "w"; return ($v["k"] ?? "none") . $v["z"]; } return "x"; }
function over(mixed $v): string { if (is_array($v) || $v instanceof A) { $v = "str"; return strtoupper($v); } return "x"; }
for ($i = 0; $i < 2; $i++) {
    foreach ([[1, 2], new A, new B, new ArrayObject(["k" => 4]), ["k" => 5], "s", 7, null] as $v) {
        echo json_encode(node($v)), json_encode(branch($v)), passes($v), rest($v), label($v), json_encode(object($v)), named($v);
        echo each($v), "|", sized($v), over($v), at($v);
        echo json_encode(late($v)), json_encode(picked($v)), checked($v), retypes($v), "\n";
    }
}
"#;
    let output = compile_and_run_with_heap_debug(source);
    assert!(output.success, "stdout={:?}\nstderr={}", output.stdout, output.stderr);
    assert_eq!(output.stdout, ARRAY_OBJECT_ALTERNATIVES.repeat(2), "{}", output.stderr);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// One pass of PHP 8.5's output for the guard-alternatives program above.
const ARRAY_OBJECT_ALTERNATIVES: &str = "\
[1,2][1,2]a2a2a2a2nullx3|2STRnonew[1,2][1,2]c2x\n\
{\"n\":3}{\"n\":3}o3o3o3o3{\"n\":3}A0|-1STRx{\"n\":3}{\"n\":3}TE33\n\
nullnullxxx{}B0|-1xx[]nullxq3\n\
nullnullxxxnullx4|1x4w[]nullxx\n\
{\"k\":5}{\"k\":5}a1a1a1a1nullx5|1STR5w{\"k\":5}{\"k\":5}c1x\n\
nullnullxxxnullx0|-1xx[]nullxx\n\
nullnullxxxnullx0|-1xx[]nullxx\n\
nullnullxxxnullx0|-1xx[]nullxx\n\
";

/// Verifies a `do`-`while` and a `for` left only through their condition keep what the false
/// condition proves, as a `while` does (#2861): over `continue`, a `for` update, a condition that
/// assigns, a nested loop's `break 2` and a `goto` back to the loop.
#[test]
fn test_do_while_and_for_exit_conditions_narrow_the_code_after_them() {
    let source = r#"<?php
class A { public int $n = 3; }
function lists(int $i): array|false { return $i > 1 ? [1, $i] : false; }
function text(int $i): ?string { return $i > 1 ? "s$i" : null; }
function size(array $a): int { return count($a); }
function wrap(string $s): string { return "<$s>"; }
function plain(): int { $i = 0; do { $v = lists($i++); } while ($v === false); return size($v); }
function truthy(?string $x): string { $i = 0; do { $x = text($i++); } while (!$x); return wrap($x); }
function made(?A $a): int { do { if ($a === null) { $a = new A; } } while (!$a); return $a->n; }
function skips(mixed $v): array { $n = 0; do { if ($n++ < 2) { continue; } $v = [$n]; } while (!is_array($v)); return $v; }
function either(): string { $i = 0; do { $v = text($i++); } while ($v === null || $i < 4); return wrap($v) . $i; }
function updates(): int { for ($i = 0, $v = lists(0); $v === false; $v = lists(++$i)) { if ($i === 0) { continue; } } return size($v); }
function assigns(): int { for ($i = 0; ($v = lists($i)) === false; $i++) { } return size($v); }
function grows(mixed $v): array { for (; !is_array($v); $v = [$v]) { } $v[] = 1; return $v; }
function outer(int $k): string {
    for ($i = 0; $i < 3; $i++) {
        $j = 0;
        do { $v = lists($j++); if ($j === $k) { continue 2; } if ($j === $k + 5) { break 2; } } while ($v === false);
        return "r" . size($v);
    }
    return "e";
}
function jumps(int $k): string { $i = 0; again: $i++; do { $v = text($i++); if ($k-- > 0) { goto again; } } while ($v === null); return wrap($v); }
for ($i = 0; $i < 2; $i++) {
    echo plain(), truthy(null), truthy("x"), made(null), made(new A), json_encode(skips(5)), json_encode(skips([8])), either(), "|";
    echo updates(), assigns(), json_encode(grows(4)), json_encode(grows([5, 6])), outer(1), outer(9), jumps(0), jumps(2), "\n";
}
"#;
    let output = compile_and_run_with_heap_debug(source);
    assert!(output.success, "stdout={:?}\nstderr={}", output.stdout, output.stderr);
    assert_eq!(output.stdout, LOOP_EXITS.repeat(2), "{}", output.stderr);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// One pass of PHP 8.5's output for the loop-exit program above.
const LOOP_EXITS: &str = "\
2<s2><s2>33[3][8]<s3>4|22[4,1][5,6,1]er2<s2><s5>\n\
";

/// Verifies code after a guard keeps every store the unguarded type allows (#2317 follow-up): a
/// copy of a truthy local takes `false`, `null` or the next search result, also in a program
/// where another function needs the narrowed type.
#[test]
fn test_copy_of_a_truthy_local_takes_what_the_local_could_hold() {
    let source = r#"<?php
class A { public int $n = 2; }
function wrap(string $s): string { return "<$s>"; }
function guarded(?string $t): string { if ($t) { return wrap($t); } return "none"; }
function reset_copy(string|false $t, int $c): string|false { if ($t) { $y = $t; if ($c) { $y = false; } return $y; } return false; }
function walk(string $s): int { $p = strpos($s, "c"); $sum = 0; while ($p) { $q = $p; $sum += $q; $q = strpos($s, "c", $p + 1); $p = $q; } return $sum; }
function objects(int|A $t, bool $c): string { if (is_object($t)) { $y = $t; if ($c) { $y = 5; } return gettype($y); } return "n"; }
function branches(string|false $t, bool $c): string|false { if (!$t) { return "e"; } $y = $c ? $t : "d"; if ($c) { $y = false; } return $y; }
function both(string|false $t, bool $c): string { if ($t) { $y = $t; if ($c) { $y = false; } return wrap($t) . var_export($y, true); } return "x"; }
function waits(int $k): string { $n = 0; do { $t = $n > $k ? "v" . $n : false; $n++; } while ($t === false); $y = $t; if ($k) { $y = false; } return wrap($t) . var_export($y, true); }
echo guarded("a"), guarded(null), "|";
var_dump(reset_copy("a", 0), reset_copy("a", 1), reset_copy(false, 1));
echo walk("abcabc"), walk("ab"), "|", objects(new A, false), objects(new A, true), objects(3, true), "|";
var_dump(branches("a", true), branches("a", false), branches(false, true));
echo both("a", false), both("a", true), both(false, true), "|", waits(0), waits(2), "\n";
"#;
    assert_eq!(
        compile_and_run(source),
        "<a>none|string(1) \"a\"\nbool(false)\nbool(false)\n70|objectintegern|bool(false)\nstring(1) \"d\"\nstring(1) \"e\"\n\
         <a>'a'<a>falsex|<v1>'v1'<v3>false\n"
    );
}

/// Verifies a guard nested in an `A || B || C` guard leaves the `mixed` value `mixed`, so an
/// argument still binds it at run time (#2315 follow-up).
#[test]
fn test_nested_guard_keeps_the_alternatives_mixed() {
    let out = compile_and_run(
        r#"<?php
class A {} class B {}
function need(B $b): int { return 1; }
function pick(mixed $v): array|A|null { if (is_array($v) || $v instanceof A) { return $v; } return null; }
function f(mixed $v): int { if (is_array($v) || $v instanceof A || $v instanceof B) { if (is_array($v)) { return 0; } return need($v); } return 2; }
function g(mixed $v): array|A|B|null { if (is_array($v) || $v instanceof A || $v instanceof B) { if (is_array($v)) { return []; } if ($v instanceof A) { return $v; } return need($v) ? $v : null; } return null; }
echo f([1]), f(new B), f(3), count(pick([4])), count(g([1])), get_class(g(new A)), get_class(g(new B)), "\n";
"#,
    );
    assert_eq!(out, "01210AB\n");
}

/// Verifies the first store after `if ($a && $t = f())` starts a new binding, which later stores
/// may retype like any other unconditional one.
#[test]
fn test_first_store_after_a_condition_operand_is_a_new_binding() {
    let out = compile_and_run(
        r#"<?php
function f(int $a): int { if ($a && $t = strrev('ab')) { echo $t; } $t = 'x'; $t = [1]; return count($t); }
function g(int $a): string { if ($a && $t = strrev('ab')) { echo $t; } $t = 'x'; $t = 4; $t = [$t, 'y']; return $t[1]; }
echo f(0), f(1), g(0), g(1), "\n";
"#,
    );
    assert_eq!(out, "1ba1ybay\n");
}

/// A function checked under its guards is walked again when a later call changes the return type of
/// a function it calls; the second walk keeps the same guard facts and the same results.
#[test]
fn test_guard_facts_survive_a_second_walk_of_the_body() {
    let out = compile_and_run(
        r##"<?php
function packs(...$xs) { return $xs; }
function need(string $s): string { return $s; }
function reader(?string $t): string { $p = packs(1); if ($t) { $c = $t; return need($t) . count($p) . $c; } return 'n' . json_encode($p); }
echo reader('a'), reader(null), "\n";
echo json_encode(packs(1, 'x', 2.5)), json_encode(packs('k')), "\n";
echo reader('b'), reader(null), "\n";
"##,
    );
    assert_eq!(out, r##"a1an[1]
[1,"x",2.5]["k"]
b1bn[1]
"##);
}

/// The second walk of a function can start inside a method, and must not lose what the first one
/// was allowed to prove, nor leak one body's guarded types into another with the same local names.
#[test]
fn test_guard_facts_do_not_depend_on_where_a_body_is_walked_from() {
    let out = compile_and_run(
        r##"<?php
function pick(...$xs) { foreach ($xs as $x) { if ($x !== null) { return $x; } } return null; }
function len(string $s): int { return strlen($s); }
class A { public function go(string|false $v): string { if ($v) { $c = $v; $n = len($v); $c = false; return $n . json_encode($c) . json_encode(pick(1)); } return 'no'; } }
function outer(string|false $v): string { $r = pick(5); if ($v) { $c = $v; $n = len($v); $c = false; return $n . json_encode($c) . json_encode($r); } return 'no' . json_encode($r); }
echo (new A)->go('abc'), (new A)->go(false), outer('xy'), outer(false), "\n";
echo json_encode(pick('z', 1)), json_encode(pick(null, [1, 'b'])), outer('q'), "\n";
"##,
    );
    assert_eq!(out, r##"3false1no2false5no5
"z"[1,"b"]1false5
"##);
}
