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

/// Verifies the lazy-initialization idiom on a local that is exactly `null` before the guard:
/// the `=== null` test holds, the branch assigns the object (or the int), and the path where
/// the local is not null cannot happen — so after the `if` the local is the assigned type, in a
/// function body and at top level. The last case is the control: a branch that assigns nothing
/// leaves the local `null`. Every expectation is the host PHP 8.5 output (elephc-vp4a).
#[test]
fn test_exactly_null_local_initialized_on_its_null_arm_narrows() {
    let out = compile_and_run(
        r#"<?php
class Conn { public int $n = 0; }

function conn(): Conn {
    $c = null;
    if ($c === null) {
        $c = new Conn();
    }
    $c->n++;
    return $c;
}

function counter(): int {
    $n = null;
    if ($n === null) { $n = 40; }
    return $n + 2;
}

function reversed(): int {
    $c = null;
    if (null === $c) { $c = new Conn(); }
    $c->n += 3;
    return $c->n;
}

$top = null;
if ($top === null) { $top = new Conn(); }
$top->n = 5;

$untouched = null;
if ($untouched === null) { echo "n"; }

echo conn()->n, " ", counter(), " ", reversed(), " ", $top->n, " ";
var_dump($untouched);
"#,
    );
    assert_eq!(out, "n1 42 3 5 NULL\n");
}

/// Verifies the exactly-null lazy-initialization idiom also narrows through the guard spellings
/// whose true branch is the null arm: `is_null($x)` and `!isset($x)`. The complement of the
/// null fact is empty for an exactly-null local, so the branch's assignment is the only type
/// that can reach the read after the `if`. Every expectation is the host PHP 8.5 output
/// (elephc-vp4a).
#[test]
fn test_exactly_null_local_initialized_on_its_null_arm_narrows_through_null_arm_guards() {
    let out = compile_and_run(
        r#"<?php
class GuardedConn { public int $n = 0; }

function by_is_null(): int {
    $c = null;
    if (is_null($c)) { $c = new GuardedConn(); }
    $c->n += 3;
    return $c->n;
}

function by_not_isset(): int {
    $c = null;
    if (!isset($c)) { $c = new GuardedConn(); }
    $c->n += 4;
    return $c->n;
}

function nullFromCall(): null { return null; }

function by_returned_null(): int {
    $c = nullFromCall();
    if (is_null($c)) { $c = new GuardedConn(); }
    $c->n += 5;
    return $c->n;
}

echo by_is_null(), " ", by_not_isset(), " ", by_returned_null(), "\n";
"#,
    );
    assert_eq!(out, "3 4 5\n");
}

/// Verifies the lazy-initialization idiom on a `static` local: `static $c = null;` initialized on
/// its null arm is a `C` after the `if` on both paths, because every write the function makes to
/// it is `new C`. A later call takes the `else` path with the object of the first, and a call
/// re-entering the function between the guard and the read can only store another `C`.
/// Namespaced, fully qualified and differently cased spellings name the same class, and a static
/// method's static local works the same. Every expectation is the host PHP 8.5 output
/// (elephc-vp4a).
#[test]
fn test_null_static_local_initialized_on_its_null_arm_narrows() {
    let out = compile_and_run(
        r#"<?php
namespace App\Db;

class Conn { public int $n = 0; }

function conn(int $depth): Conn {
    static $c = null;
    if ($c === null) {
        $c = new Conn();
    }
    if ($depth > 0) {
        conn($depth - 1);
    }
    $c->n++;
    return $c;
}

function other(): Conn {
    static $o = null;
    if ($o === null) {
        $o = new \App\Db\conn();
    }
    $o->n += 10;
    return $o;
}

class Registry {
    public int $hits = 0;
    public static function shared(): Registry {
        static $r = null;
        if ($r === null) {
            $r = new Registry();
        }
        $r->hits++;
        return $r;
    }
}

echo conn(2)->n, " ", conn(0)->n, " ", other()->n, " ", other()->n, " ";
echo Registry::shared()->hits, " ", Registry::shared()->hits, "\n";
"#,
    );
    assert_eq!(out, "3 4 10 20 1 2\n");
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

/// The `is_null`/`!isset` null-arm guards work on a `static` local too, and the constructor runs
/// once across calls. The optimizer must not fold the static declaration's `null` initializer
/// into a constant condition that re-runs the then arm (elephc-vp4a).
#[test]
fn test_null_static_local_initialized_on_its_null_arm_narrows_through_null_arm_guards() {
    let out = compile_and_run(
        r#"<?php
class Counted {
    public static int $made = 0;
    public int $n = 0;
    public function __construct() { self::$made++; }
}

function by_is_null(): int {
    static $c = null;
    if (is_null($c)) { $c = new Counted(); }
    $c->n++;
    return Counted::$made;
}

function by_not_isset(): int {
    static $o = null;
    if (!isset($o)) { $o = new Counted(); }
    $o->n++;
    return Counted::$made;
}

echo by_is_null(), " ", by_is_null(), " ", by_not_isset(), " ", by_not_isset(), " ", Counted::$made, "\n";
"#,
    );
    assert_eq!(out, "1 1 2 2 2\n");
}

/// A pruned null guard whose then body returns still leaves a home block for the statements
/// after the `if`; the later `return` must be lowered as unreachable, not appended to a
/// terminated block (elephc-vp4a).
#[test]
fn test_pruned_null_guard_keeps_the_terminated_body() {
    let out = compile_and_run(
        r#"<?php
function f(): int {
    $c = null;
    if (is_null($c)) { return 1; }
    return 2;
}
echo f(), "\n";
"#,
    );
    assert_eq!(out, "1\n");
}

/// The false direction of the null guard drops the then arm and keeps the else: `!is_null($x)`
/// and `isset($x)` are false for an exactly-null local (elephc-vp4a).
#[test]
fn test_false_null_guard_prunes_the_then_arm() {
    let out = compile_and_run(
        r#"<?php
function by_not_is_null(): string {
    $c = null;
    if (!is_null($c)) { return "then"; } else { return "else"; }
}

function by_isset(): string {
    $c = null;
    if (isset($c)) { return "then"; } else { return "else"; }
}

echo by_not_is_null(), " ", by_isset(), "\n";
"#,
    );
    assert_eq!(out, "else else\n");
}

/// A nullable parameter is not exactly `Void`, so the EIR prune must stay off and the runtime
/// null guard must still select the correct arm (elephc-vp4a).
#[test]
fn test_null_guard_on_nullable_parameter_is_not_pruned() {
    let out = compile_and_run(
        r#"<?php
class MaybeC { public int $n = 1; }

function f(?MaybeC $c): string {
    if (is_null($c)) { return "null"; }
    return "object";
}

echo f(null), " ", f(new MaybeC()), "\n";
"#,
    );
    assert_eq!(out, "null object\n");
}
