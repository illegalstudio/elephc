//! Purpose:
//! End-to-end codegen tests for `static::m()` and `static::m(...)` when the called class
//! inherits `m` as an unimplemented abstract static method.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop` through the OOP test module.
//!
//! Key details:
//! - Such a class has an empty static-vtable slot, which used to be called.
//! - php-src throws before the arguments run and names the declaring class or interface with
//!   the method's declared spelling. Expected output is copied from PHP.

use super::*;

/// Verifies the reported program: the concrete child's untyped result reaches the caller
/// through the untyped abstract declaration, and the abstract called class throws a catchable
/// `Error`.
#[test]
fn test_late_static_call_to_abstract_method_throws() {
    let out = compile_and_run(
        r#"<?php
abstract class A { abstract static function s(string $x); static function late() { return static::s("w"); } }
class B extends A { static function s(string $x) { return $x; } }
echo B::late(), "\n";
try { A::late(); } catch (Error $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, "w\nCannot call abstract method A::s()\n");
}

/// Verifies the error for a class, interface, trait and protected declaration, through an
/// inheriting abstract class (`M`) and past a partially implementing one (`M2`), with no
/// argument evaluated when the call throws.
#[test]
fn test_late_static_abstract_error_names_the_declaration_before_arguments() {
    let out = compile_and_run(
        r#"<?php
function arg(string $v): string { echo "[arg]"; return $v; }
function show(string $label, callable $f): void {
    echo $label, " ";
    try { echo $f(), "\n"; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), " @", $e->getLine(), "\n"; }
}
interface I { static function Ifc(string $x): string; }
trait T { abstract static function tr(string $x): string; static function lateTr() { return static::tr(arg("t")); } }
abstract class A implements I {
    use T;
    abstract static function Sm(string $x): string;
    abstract protected static function prot(string $x): string;
    static function late() { return static::sM(arg("w")); }
    static function lateI() { return static::ifc(arg("i")); }
    static function lateP() { return static::prot(arg("p")); }
}
abstract class M extends A { }
abstract class M2 extends A { static function Sm(string $x): string { return "M2$x"; } }
class B extends M {
    static function Sm(string $x): string { return $x; }
    static function ifc(string $x): string { return $x; }
    static function tr(string $x): string { return $x; }
    protected static function prot(string $x): string { return $x; }
}
show("B", fn() => B::late() . B::lateI() . B::lateP() . B::lateTr());
show("A", fn() => A::late());
show("M", fn() => M::late());
show("M2", fn() => M2::late());
show("I", fn() => M2::lateI());
show("P", fn() => M2::lateP());
show("T", fn() => M2::lateTr());
"#,
    );
    assert_eq!(
        out,
        "B [arg][arg][arg][arg]wipt\n\
         A Error: Cannot call abstract method A::Sm() @13\n\
         M Error: Cannot call abstract method A::Sm() @13\n\
         M2 [arg]M2w\n\
         I Error: Cannot call abstract method I::Ifc() @14\n\
         P Error: Cannot call abstract method A::prot() @15\n\
         T Error: Cannot call abstract method A::tr() @8\n"
    );
}

/// Verifies creating `static::m(...)` throws instead of capturing the empty slot, whether the
/// closure is stored, passed to `array_map()` or passed to `call_user_func()`.
#[test]
fn test_late_static_first_class_callable_to_abstract_method_throws() {
    let out = compile_and_run(
        r#"<?php
abstract class A {
    abstract static function s(string $x): string;
    static function fcc() { $f = static::s(...); echo "made "; return $f("f"); }
    static function map() { return implode(",", array_map(static::s(...), ["a", "b"])); }
    static function cuf() { return call_user_func(static::s(...), "u"); }
}
class B extends A { static function s(string $x): string { return "<$x>"; } }
foreach ([0, 1, 2] as $i) {
    echo match ($i) { 0 => B::fcc(), 1 => B::map(), 2 => B::cuf() }, "\n";
    try { echo match ($i) { 0 => A::fcc(), 1 => A::map(), 2 => A::cuf() }, "\n"; }
    catch (Error $e) { echo $e->getMessage(), "\n"; }
}
"#,
    );
    assert_eq!(
        out,
        "made <f>\nCannot call abstract method A::s()\n\
         <a>,<b>\nCannot call abstract method A::s()\n\
         <u>\nCannot call abstract method A::s()\n"
    );
}

/// Verifies the throw releases the live temporaries of the enclosing expression, runs
/// `finally`, and leaves a loop and a generator consistent.
#[test]
fn test_late_static_abstract_error_unwinds_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
abstract class A {
    abstract static function s(string $x): string;
    static function nest(int $n): string { return str_repeat("ab", $n) . static::s(static::s("n") . $n); }
    static function loop(int $n): string {
        $o = [];
        for ($i = 0; $i < $n; $i++) {
            try { $o[] = str_repeat("k", $i) . static::s("i$i"); }
            catch (Error $e) { $o[] = "E$i"; }
            finally { $o[] = "f"; }
        }
        return implode(",", $o);
    }
    static function gen() { yield "g0"; yield static::s("x"); }
}
class B extends A { static function s(string $x): string { return "<$x>"; } }
function run(int $n): void {
    echo B::nest($n), " ", B::loop($n), " ", A::loop($n), "\n";
    try { echo A::nest($n); } catch (Error $e) { echo $e->getMessage(), "\n"; }
    foreach (B::gen() as $v) { echo $v, " "; }
    try { foreach (A::gen() as $v) { echo $v, " "; } } catch (Error $e) { echo $e->getMessage(), "\n"; }
}
run($argc + 1);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "abab<<n>2> <i0>,f,k<i1>,f E0,f,E1,f\n\
         Cannot call abstract method A::s()\n\
         g0 <x> g0 Cannot call abstract method A::s()\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies an eval-declared child, which runs the AOT method with its abstract parent's class
/// id, still reaches its own override, while abstract called classes throw from eval too.
#[test]
fn test_late_static_abstract_check_keeps_eval_declared_overrides() {
    let out = compile_and_run(
        r#"<?php
abstract class A { abstract static function s(string $x): string; static function late(): string { return static::s("w"); } }
class B extends A { static function s(string $x): string { return $x; } }
$code = $argc > 0 ? '
class E extends A { static function s(string $x): string { return "E$x"; } }
abstract class F extends A { }
echo E::late(), "\n", B::late(), "\n";
try { echo F::late(), "\n"; } catch (Error $e) { echo $e->getMessage(), "\n"; }
try { echo A::late(), "\n"; } catch (Error $e) { echo $e->getMessage(), "\n"; }
' : '';
eval($code);
"#,
    );
    assert_eq!(
        out,
        "Ew\nw\nCannot call abstract method A::s()\nCannot call abstract method A::s()\n"
    );
}

/// Verifies every supported target emits the called-class check, for a call and for a callable,
/// and the eval probe that keeps an eval-declared child out of it.
///
/// iOS targets refuse a standalone executable, so they are asked for a static library.
#[test]
fn test_every_supported_target_emits_the_abstract_late_static_check() {
    let dir = make_cli_test_dir("elephc_abstract_late_static_targets");
    std::fs::write(
        dir.join("main.php"),
        r#"<?php
abstract class A {
    abstract static function s(string $x): string;
    static function late(): string { return static::s("w"); }
    static function made(): Closure { return static::s(...); }
}
class B extends A { static function s(string $x): string { return $x; } }
eval($argc > 0 ? 'echo B::late(), (B::made())("m");' : '');
"#,
    )
    .expect("write fixture");
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let mut command = elephc_cli_command(&dir);
        command.args(["--emit-asm", "--target", target]);
        if target.starts_with("ios") {
            command.args(["--emit", "staticlib"]);
        }
        let output = command.arg("main.php").output().expect("failed to run elephc CLI");
        assert!(output.status.success(), "{target}: {}", String::from_utf8_lossy(&output.stderr));
        let assembly = std::fs::read_to_string(dir.join("main.s")).expect("emitted assembly");
        for expected in [
            "A__late_abstract_static_throw",
            "A__made_abstract_static_throw",
            "A__late_called_class_id_eval",
        ] {
            assert!(assembly.contains(expected), "{target}: missing {expected}");
        }
        assert!(assembly.contains("Cannot call abstract method A::s()"), "{target}: missing message");
    }
}
