//! Purpose:
//! End-to-end codegen tests for dynamic method and static calls (`$obj->$method()`,
//! `$cls::method()`), which desugar to `call_user_func([$recv, $name], ...args)`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Covers instance and static receivers, dynamic and literal member names, and arguments.
//! - Regular method/static calls and dynamic property access must remain unaffected.

use super::*;

/// Verifies that `$obj->$method()` dispatches to the named instance method.
#[test]
fn test_dynamic_instance_method_call() {
    let out = compile_and_run(
        "<?php
        class Greeter {
            public function hello(): string { return \"hello\"; }
        }
        $g = new Greeter();
        $m = \"hello\";
        echo $g->$m();
        ",
    );
    assert_eq!(out, "hello");
}

/// Verifies that a dynamic instance method call forwards arguments.
#[test]
fn test_dynamic_instance_method_call_with_args() {
    let out = compile_and_run(
        "<?php
        class Calc {
            public function add(int $a, int $b): int { return $a + $b; }
        }
        $c = new Calc();
        $op = \"add\";
        echo $c->$op(15, 27);
        ",
    );
    assert_eq!(out, "42");
}

/// Verifies that the brace form `$obj->{$expr}()` also dispatches dynamically.
#[test]
fn test_dynamic_instance_method_brace_form() {
    let out = compile_and_run(
        "<?php
        class C { public function run(): string { return \"r\"; } }
        $c = new C();
        $names = [\"run\"];
        echo $c->{$names[0]}();
        ",
    );
    assert_eq!(out, "r");
}

/// Verifies that `$obj?->$method()` dispatches dynamically when non-null and returns null when
/// the receiver is null without evaluating arguments.
#[test]
fn test_nullsafe_dynamic_instance_method_call() {
    let out = compile_and_run(
        "<?php
        class C {
            public function run(string $value): string { return \"run:\" . $value; }
        }
        function skipped_arg(): string { echo \"arg:\"; return \"skip\"; }
        $c = null;
        $method = \"run\";
        echo $c?->$method(skipped_arg()) ?? \"none\";
        echo \"|\";
        $c = new C();
        echo $c?->$method(\"ok\");
        ",
    );
    assert_eq!(out, "none|run:ok");
}

/// Verifies that the brace form `$obj?->{$expr}()` skips the method-name expression and
/// arguments on the null branch, then dispatches dynamically on the non-null branch.
#[test]
fn test_nullsafe_dynamic_instance_method_brace_form_is_lazy() {
    let out = compile_and_run(
        "<?php
        class Greeter {
            public function hello(string $value): string { echo \"method:\"; return $value; }
        }
        function method_name(): string { echo \"name:\"; return \"hello\"; }
        function skipped_arg(): string { echo \"arg:\"; return \"skip\"; }
        $g = null;
        echo $g?->{method_name()}(skipped_arg()) ?? \"none\";
        echo \"|\";
        $g = new Greeter();
        echo $g?->{method_name()}(\"ok\");
        ",
    );
    assert_eq!(out, "none|name:method:ok");
}

/// `$object::class(...)` calls a static method named `class` on the receiver's class.
#[test]
fn test_object_class_name_call_uses_dynamic_dispatch() {
    let out = compile_and_run(
        "<?php
        class A { public static function class(string $s): string { return 'M:' . $s; } }
        $o = new A;
        $cls = 'A';
        echo $o::class('AB'), '|', (new A)::class('CD'), '|', $cls::class('EF'), '|', 'A'::class('GH');
        ",
    );
    assert_eq!(out, "M:AB|M:CD|M:EF|M:GH");
}

/// Verifies that `$cls::method()` dispatches to a static method on the named class.
#[test]
fn test_dynamic_static_call_literal_method() {
    let out = compile_and_run(
        "<?php
        class Factory {
            public static function build(): string { return \"built\"; }
        }
        $cls = \"Factory\";
        echo $cls::build();
        ",
    );
    assert_eq!(out, "built");
}

/// Regression: `$obj::method()` aborted with "callable array did not resolve to an invokable
/// target", because the runtime static-method cases only matched a class-name string receiver.
/// Covers a function-returned object, a direct `new`, and a receiver captured by an arrow function.
#[test]
fn test_dynamic_static_call_on_object_receiver() {
    let out = compile_and_run(
        "<?php
        class P { public static function late(mixed $c): string { return \"late\"; } }
        function mk(): P { return new P; }
        $o = mk(); $c = [1];
        echo $o::late($c), \"\\n\";
        $f = fn() => $o::late($c);
        echo $f(), \"\\n\";
        $direct = new P;
        echo $direct::late(1), \"\\n\";
        ",
    );
    assert_eq!(out, "late\nlate\nlate\n");
}

/// An object receiver selects by its runtime class, not its declared type: a subclass runs its
/// override, and an inherited method keeps the subclass as `static`.
#[test]
fn test_dynamic_static_call_on_object_receiver_uses_runtime_class() {
    let out = compile_and_run(
        "<?php
        class P {
            public static function name(): string { return \"P\"; }
            public static function who(): string { return static::class; }
            public function callHidden(P $o): string { return $o::hidden(); }
            private static function hidden(): string { return \"hidden:\" . static::class; }
        }
        class Q extends P { public static function name(): string { return \"Q\"; } }
        function make(bool $child): P { return $child ? new Q : new P; }
        foreach ([false, true] as $child) {
            $o = make($child);
            $m = \"name\";
            echo $o::name(), \"|\", $o::who(), \"|\", $o::$m(), \"|\", make($child)::name(), \"|\";
            echo call_user_func([$o, \"name\"]), \"|\", (new P)->callHidden($o), \"\\n\";
        }
        ",
    );
    assert_eq!(out, "P|P|P|P|P|hidden:P\nQ|Q|Q|Q|Q|hidden:Q\n");
}

/// The object receiver only selects the static method, so repeated calls release every receiver,
/// callable array, and result exactly once.
#[test]
fn test_dynamic_static_call_on_object_receiver_is_heap_balanced() {
    let out = compile_and_run_with_heap_debug(
        "<?php
        class P { public static function late(mixed $c): string { return \"p\" . $c; } }
        class Q extends P { public static function late(mixed $c): string { return \"q\" . $c; } }
        function mk(int $i): P { return $i % 2 ? new Q : new P; }
        function run(int $n): void {
            for ($i = 0; $i < $n; $i++) {
                $o = mk($i);
                echo $o::late($i), mk($i)::late($i);
            }
        }
        run($argc + 3);
        ",
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "p0p0q1q1p2p2q3q3");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `A::class(...)` calls a static method literally named `class`, not the class-name string.
#[test]
fn test_static_method_named_class() {
    let out = compile_and_run(
        "<?php
        class A { public static function class(string $s): string { return 'M:' . $s; } }
        echo A::class('AB');
        ",
    );
    assert_eq!(out, "M:AB");
}

/// Verifies that `$cls::$method(args)` (both dynamic) dispatches a static method with arguments.
#[test]
fn test_dynamic_static_call_dynamic_method_with_args() {
    let out = compile_and_run(
        "<?php
        class Math {
            public static function triple(int $n): int { return $n * 3; }
        }
        $cls = \"Math\";
        $m = \"triple\";
        echo $cls::$m(14);
        ",
    );
    assert_eq!(out, "42");
}

/// Verifies that ordinary (non-dynamic) method and static calls are unaffected.
#[test]
fn test_static_and_instance_calls_unaffected() {
    let out = compile_and_run(
        "<?php
        class C {
            const TAG = \"T\";
            public function inst(): string { return \"i\"; }
            public static function stat(): string { return \"s\"; }
        }
        echo (new C())->inst() . C::stat() . C::TAG;
        ",
    );
    assert_eq!(out, "isT");
}

/// Compiles and runs the checked-in `examples/dynamic-dispatch/main.php` fixture, covering
/// dynamic instance method dispatch by name, a dynamic static call, and a string-keyed spread
/// bound by name through each of the three dynamic targets (issue #685).
///
/// The expectation is verbatim host PHP 8.5.10 output for the whole example.
#[test]
fn test_example_dynamic_dispatch_compiles_and_runs() {
    let out = compile_and_run(include_str!("../../../examples/dynamic-dispatch/main.php"));
    assert_eq!(
        out,
        concat!(
            "Hello, world\n",
            "LOUD!\n",
            "commands: greet, shout\n",
            "result: effects\n",
            "dynamic new: 80x40\n",
            "dynamic method: 80x40\n",
            "dynamic static: viewport@40\n",
            "mixed keys: 100\n",
        )
    );
}

/// Verifies a dynamic static method call on a literal class name (`C::$method()`), which has a
/// dynamic method name but a statically-named class. Regression test — this form previously
/// failed to parse with "Expected ';'".
#[test]
fn test_dynamic_static_call_on_literal_class() {
    let out = compile_and_run(
        "<?php
        class C { public static function greet(): string { return \"hi\"; } }
        $m = \"greet\";
        echo C::$m();
        ",
    );
    assert_eq!(out, "hi");
}

/// Verifies that a dynamic static call on a literal class name forwards arguments correctly.
#[test]
fn test_dynamic_static_call_on_literal_class_with_args() {
    let out = compile_and_run(
        "<?php
        class Calc { public static function add(int $a, int $b): int { return $a + $b; } }
        $op = \"add\";
        echo Calc::$op(4, 5);
        ",
    );
    assert_eq!(out, "9");
}

/// Regression: a function with *no* return type annotation whose body returns a
/// method call on a `mixed` receiver must infer a `mixed` return type, not `int`.
/// Previously the method-call-on-`mixed` inference fell back to `int`, so the
/// inferred function return type coerced the boxed string result to `0`.
#[test]
fn test_inferred_return_of_mixed_receiver_method_keeps_string() {
    let out = compile_and_run(
        "<?php
        class Foo { public function hi(): string { return \"hi\"; } }
        function call_it(mixed $x) { return $x->hi(); }
        echo \"[\", call_it(new Foo()), \"]\";
        ",
    );
    assert_eq!(out, "[hi]");
}

/// Regression: the same inferred-return path must still carry integer results
/// correctly (the `mixed` widening must not break the scalar case).
#[test]
fn test_inferred_return_of_mixed_receiver_method_keeps_int() {
    let out = compile_and_run(
        "<?php
        class Counter { public function n(): int { return 7; } }
        function get_n(mixed $x) { return $x->n(); }
        echo get_n(new Counter()) + 1;
        ",
    );
    assert_eq!(out, "8");
}

/// Regression: an inferred `mixed` return flowing into string concatenation must
/// materialize the boxed string, not a coerced scalar.
#[test]
fn test_inferred_mixed_receiver_method_in_concat() {
    let out = compile_and_run(
        "<?php
        class Foo { public function name(): string { return \"world\"; } }
        function call_it(mixed $x) { return $x->name(); }
        echo \"hello \" . call_it(new Foo());
        ",
    );
    assert_eq!(out, "hello world");
}
