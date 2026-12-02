//! Purpose:
//! EIR shape coverage for binding a method call's arguments with the signature of the override
//! the receiver's runtime class selects (#2467).
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Only an override that binds its arguments differently gets an `InstanceOf` arm, deepest
//!   class first; calls whose overrides bind alike keep one `MethodCall` and no extra block.

use crate::ir::{Immediate, Module, Op};

/// Returns the `InstanceOf` class names (in emission order) and the `MethodCall` count of one
/// lowered function.
fn shape(module: &Module, name: &str) -> (Vec<String>, usize) {
    let function = module.functions.iter().find(|function| function.name == name)
        .unwrap_or_else(|| panic!("missing function {name}"));
    let tests = function.instructions.iter().filter(|inst| inst.op == Op::InstanceOf)
        .filter_map(|inst| match inst.immediate {
            Some(Immediate::Data(id)) => module.data.class_names.get(id.as_raw() as usize)
                .or_else(|| module.data.strings.get(id.as_raw() as usize)).cloned(),
            _ => None,
        })
        .collect();
    let calls = function.instructions.iter().filter(|inst| inst.op == Op::MethodCall).count();
    (tests, calls)
}

/// A wider override gets its own arm, deepest first; an override that only renames its
/// parameter and a final class keep the ordinary call. (`lower_source` keeps free functions
/// only; private methods are covered end to end in `mixed_scalar_param_guards`.)
#[test]
fn only_overrides_that_bind_differently_get_an_arm() {
    let module = super::lower_source(
        r#"<?php
class L0 { function m(string $s) { return $s; } private function p(string $s) { return $s; } function callP(mixed $v) { return $this->p($v); } }
class L1 extends L0 { function m(?string $s) { return (string) $s; } private function p(mixed $s) { return "x"; } }
class L2 extends L1 { function m(mixed $s) { return "x"; } }
class R0 { function m(string $s) { return $s; } }
class R1 extends R0 { function m(string $renamed) { return $renamed; } }
final class F { function m(string $s) { return $s; } }
class P1 extends L1 { function m(mixed $s) { return parent::m($s); } }
function wider(L0 $o, mixed $v) { return $o->m($v); }
function renamed(R0 $o, mixed $v) { return $o->m($v); }
function fin(F $o, mixed $v) { return $o->m($v); }
echo wider(new L2, 1), renamed(new R1, "a"), fin(new F, "b"), (new L1)->callP("c"), (new P1)->m("d");
"#,
    );
    let (tests, calls) = shape(&module, "wider");
    // `L1` (`?string`), and below it `L2` and `P1` (`mixed`), each bind differently from the
    // method enclosing them.
    assert_eq!(calls, 4, "one call per arm plus the named method's");
    // String binding inside an arm tests `Stringable` too; only class arms matter here.
    let tests = tests.iter().map(|name| name.to_ascii_lowercase())
        .filter(|name| name != "stringable").collect::<Vec<_>>();
    assert_eq!(tests.len(), 3, "{tests:?}");
    let mut deepest = tests[..2].to_vec();
    deepest.sort();
    assert_eq!(deepest, ["l2", "p1"], "deepest first: {tests:?}");
    assert_eq!(tests[2], "l1", "deepest first: {tests:?}");
    for name in ["renamed", "fin"] {
        let (tests, calls) = shape(&module, name);
        assert!(!tests.iter().any(|test| !test.eq_ignore_ascii_case("Stringable")), "{name}: {tests:?}");
        assert_eq!(calls, 1, "{name}");
    }
    for function in &module.functions {
        crate::ir::validate_function(function).unwrap_or_else(|error| panic!("{}: {error:?}", function.name));
    }
}

/// Arguments are evaluated once before the arms, so a call nested in another's argument list
/// adds its own ladder once instead of once per arm of the enclosing call (which grew as
/// (arms + 1)^depth).
#[test]
fn nested_calls_do_not_repeat_their_ladder_per_arm() {
    let module = super::lower_source(
        r#"<?php
class A { function f(string $s) { return $s . "a"; } }
class B extends A { function f(?string $s) { return $s . "b"; } }
class C extends A { function f(mixed $s) { return $s . "c"; } }
function g(A $o) { return $o->f($o->f($o->f($o->f($o->f($o->f("x")))))); }
echo g(new B), g(new C), g(new A);
"#,
    );
    let (tests, calls) = shape(&module, "g");
    let arms = tests.iter().filter(|name| !name.eq_ignore_ascii_case("Stringable")).count();
    assert_eq!(arms, 6 * 2, "two arms per call: {tests:?}");
    assert_eq!(calls, 6 * 3, "each call lowered once per arm plus its fallback");
}
