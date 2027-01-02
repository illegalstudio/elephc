//! Purpose:
//! Pins runtime method selection for `$object->method(...)` on every target.
//!
//! Called from:
//! - The AST-to-EIR unit test module.
//!
//! Key details:
//! - The backend emits one branch per overriding method, and none when nothing overrides it.

/// Generates the assembly of `source` for `target`.
fn target_asm(source: &str, target: &str) -> String {
    let module = super::lower_source_at_for_target(
        source,
        std::path::Path::new("main.php"),
        std::path::Path::new("."),
        crate::codegen::platform::Target::parse(target).unwrap(),
    );
    crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap()
}

/// Counts the labels that build the descriptor of one selected override.
fn override_branches(asm: &str) -> usize {
    asm.lines()
        .filter(|line| line.trim_end().ends_with(':'))
        .filter(|line| line.contains("callable_override"))
        .filter(|line| !line.contains("override_none") && !line.contains("override_selected"))
        .count()
}

/// An inherited override shares the branch of the class that declares it.
#[test]
fn callables_select_overrides_by_runtime_class_on_every_target() {
    let overridden = r#"<?php
class Base { public function m(int $a): string { return "b$a"; } }
class Child extends Base { public function m(int $a): string { return "c$a"; } }
class Inheriting extends Child {}
class Last extends Inheriting { public function m(int $a): string { return "l$a"; } }
function bind(Base $x): Closure { return $x->m(...); }
echo bind(new Base)(1), bind(new Child)(1), bind(new Inheriting)(1), bind(new Last)(1);
"#;
    let single = r#"<?php
class Base { private function p(): string { return "p"; } public function m(int $a): string { return "b$a"; }
    public function own(): Closure { return $this->p(...); } }
class Child extends Base { public function p(): string { return "c"; } }
function bind(Base $x): Closure { return $x->m(...); }
echo bind(new Child)(1), (new Child)->own()();
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        assert_eq!(override_branches(&target_asm(overridden, target)), 2, "{target}");
        assert_eq!(override_branches(&target_asm(single, target)), 0, "{target}");
    }
}
