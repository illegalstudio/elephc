//! Purpose:
//! Verifies that calls through a parent-typed receiver, and callables bound to one, read and
//! select the override of the receiver's runtime class on every supported target.
//!
//! Called from:
//! - The AST-to-EIR unit suite, with one independently scheduled case per target.
//!
//! Key details:
//! - The checker's widened return must reach the EIR signature and the call result.
//! - An overridden method is entered through the vtable; one without overrides keeps its direct
//!   call.

use crate::ir::Op;
use crate::types::PhpType;

/// Lowers and emits overridden and never-overridden callers for one target.
fn check_bound_method_override_target(target: &str) {
    let source = r#"<?php
class BoundParent { function m($x, $y = 0) { return 1; } }
class BoundChild extends BoundParent { function m($x, $y = 0) { return "s$x"; } }
class BoundAlone { function m($x) { return 1; } }
function direct(BoundParent $o) { return $o->m(4); }
function forwarded(BoundParent $o) { return direct($o); }
function variableCall(BoundParent $o) { $c = $o->m(...); return $c(3, 0); }
function expressionCall(BoundParent $o) { return ($o->m(...))(5, 0); }
function mapped(BoundParent $o) { return array_map($o->m(...), [7]); }
function invoked(BoundParent $o) { return call_user_func($o->m(...), 8); }
function sorted(BoundParent $o) { $v = [2, 1]; usort($v, $o->m(...)); return $v; }
function alone(BoundAlone $o) { $c = $o->m(...); return $c(3); }
foreach ([1, 2] as $k) {
    $o = $k == 1 ? new BoundParent() : new BoundChild();
    var_dump(forwarded($o), variableCall($o), expressionCall($o), mapped($o), invoked($o), sorted($o));
}
var_dump(alone(new BoundAlone()));
"#;
    let module = super::lower_source_at_for_target(
        source, std::path::Path::new("main.php"), std::path::Path::new("."),
        crate::codegen::platform::Target::parse(target).unwrap(),
    );
    for name in ["direct", "forwarded", "variableCall", "expressionCall"] {
        let function = module.functions.iter().find(|function| function.name == name).unwrap();
        assert_eq!(function.return_php_type, PhpType::Mixed, "{target}: {name} returns the widened type");
        for call in function.instructions.iter().filter(|inst| {
            matches!(inst.op, Op::MethodCall | Op::ClosureCall | Op::ExprCall | Op::Call)
        }) {
            let result = function.value(call.result.unwrap()).unwrap();
            assert_eq!(result.php_type, PhpType::Mixed, "{target}: {name} reads a boxed result");
        }
    }
    let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
    let call = if module.target.arch == crate::codegen::platform::Arch::AArch64 { "bl" } else { "call" };
    let body = |name: &str| {
        let symbol = crate::names::function_symbol(name);
        let body = assembly.split_once(&format!("{symbol}:\n")).unwrap().1;
        body.split("\n.globl ").next().unwrap()
    };
    let calls_directly = |name: &str, class: &str| {
        body(name).contains(&format!("{call} {}", crate::names::method_symbol(class, "m")))
    };
    for name in ["direct", "variableCall", "expressionCall", "mapped", "invoked", "sorted"] {
        assert!(body(name).contains("_class_source_vtable_ptrs"), "{target}: {name} dispatches on the receiver");
        assert!(!calls_directly(name, "BoundParent"), "{target}: {name} must not bind the static class");
    }
    assert!(calls_directly("alone", "BoundAlone"), "{target}: a method without overrides stays direct");
    assert!(!body("alone").contains("_class_source_vtable_ptrs"), "{target}: no needless dispatch");
}

/// Schedules one target separately to preserve the ordinary unit-test timeout.
macro_rules! bound_method_override_target_test {
    ($name:ident, $target:literal) => {
        /// Checks the widened return and the late-bound dispatch on this supported target.
        #[test]
        fn $name() {
            check_bound_method_override_target($target);
        }
    };
}

bound_method_override_target_test!(bound_method_override_macos, "macos-aarch64");
bound_method_override_target_test!(bound_method_override_ios, "ios-arm64");
bound_method_override_target_test!(bound_method_override_ios_sim, "ios-sim-arm64");
bound_method_override_target_test!(bound_method_override_linux_arm, "linux-aarch64");
bound_method_override_target_test!(bound_method_override_linux_x86, "linux-x86_64");
