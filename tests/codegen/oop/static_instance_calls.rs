//! Purpose:
//! Regressions for `static::m()` naming an instance method (issue #2532).
//!
//! Called from:
//! - The OOP codegen integration test module.
//!
//! Key details:
//! - From a method with `$this`, PHP calls the late-bound class's `m` on `$this`.
//! - A private `m` of the scope runs unless the called class redeclares it; a private
//!   redeclaration throws the private-call `Error`.

use crate::support::*;

/// Verifies the issue's program: `static::m($v)` runs `A::m` on `$this` and coerces the
/// `mixed` argument to the declared `int` parameter.
#[test]
fn test_static_call_to_instance_method_runs_on_this() {
    let out = compile_and_run(
        r#"<?php
class A {
    public function m(int $x) { echo "A::m $x\n"; }
    public function run(mixed $v) { static::m($v); }
}
(new A)->run("5");
"#,
    );
    assert_eq!(out, "A::m 5\n");
}

/// Verifies `static::m()` selects the called class's override, also from a closure, and that a
/// private `m` of the scope runs unless the called class redeclares it.
#[test]
fn test_static_call_to_instance_method_late_bound() {
    let source = r#"<?php
class A {
    public string $tag = "a";
    private function m(): string { return "A::m"; }
    protected function p(string $s): string { return "A::p $s " . $this->tag; }
    public function run(): void {
        try { echo static::class, ": ", static::m(), " ", static::p("x"), "\n"; }
        catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
        $f = function () { return static::p("closure"); };
        echo $f(), "\n";
    }
}
class B extends A {}
class C extends A {
    public function m(): string { return "C::m " . static::class; }
    protected function p(string $s): string { return "C::p $s " . $this->tag; }
}
class D extends A { private function m(): string { return "D::m"; } }
class E extends C { public string $tag = "e"; }
(new A)->run();
(new B)->run();
(new C)->run();
(new D)->run();
(new E)->run();
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "A: A::m A::p x a\nA::p closure a\n\
         B: A::m A::p x a\nA::p closure a\n\
         C: C::m C C::p x a\nC::p closure a\n\
         D: Error: Call to private method D::m() from scope A\nA::p closure a\n\
         E: C::m E C::p x e\nC::p closure e\n",
        "{}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Runs the late-bound regression without EIR optimization passes.
#[test]
fn test_static_call_to_instance_method_late_bound_no_ir_opt() {
    without_ir_opt(test_static_call_to_instance_method_late_bound);
}
