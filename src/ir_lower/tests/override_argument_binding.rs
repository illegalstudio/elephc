//! Purpose:
//! Pins which virtual calls dispatch their argument binding on the runtime class, and which
//! shape is refused because no arm can bind it.
//!
//! Called from:
//! - The AST-to-EIR unit suite.
//!
//! Key details:
//! - A call every override binds alike must keep the plain virtual call, with no class test.
//! - Every supported target lowers the dispatch to the same structure.

use crate::codegen::platform::Target;
use crate::ir_lower::LoweringError;
use std::path::Path;

/// The five first-class targets the dispatch must agree on.
const TARGETS: [&str; 5] =
    ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"];

/// Lowers `source` for `target`.
fn lower(source: &str, target: &str) -> Result<crate::ir::Module, LoweringError> {
    super::try_lower_source_at_for_target(
        source, Path::new("main.php"), Path::new("."), Target::parse(target).unwrap(),
    )
}

/// Counts the arms and ordinary-call blocks the dispatch emitted in `function`.
fn dispatch_blocks(module: &crate::ir::Module, function: &str) -> (usize, usize) {
    let function = module.functions.iter().find(|candidate| candidate.name == function)
        .unwrap_or_else(|| panic!("missing function {function}"));
    let count = |prefix: &str| function.blocks.iter()
        .filter(|block| block.name.starts_with(prefix)).count();
    (count("override.arm"), count("override.ordinary"))
}

/// Only an override that binds the call differently gets an arm, on every target.
#[test]
fn only_differing_overrides_get_an_arm_on_every_target() {
    let source = r#"<?php
class P { public function f(int $a = 1, int $b = 2): int { return $a; } }
class Same extends P { public function f(int $a = 1, int $b = 2): int { return $b; } }
class Swapped extends P { public function f(int $b = 1, int $a = 2): int { return $a; } }
function named(P $o): int { return $o->f(a: 9); }
function positional(P $o): int { return $o->f(1, 2); }
echo named(new Same()), named(new Swapped()), positional(new P());
"#;
    for target in TARGETS {
        let module = lower(source, target).unwrap_or_else(|error| panic!("{target}: {error:?}"));
        assert_eq!(dispatch_blocks(&module, "named"), (1, 1), "{target}");
        assert_eq!(dispatch_blocks(&module, "positional"), (0, 0), "{target}");
    }
}

/// An argument that an override takes by reference through its name is refused, because the
/// caller's variable was analyzed as unchanged.
#[test]
fn argument_an_override_takes_by_reference_is_refused_on_every_target() {
    let source = r#"<?php
class P { public function m(&$x, $y = 1) { $x = "P"; } }
class C extends P { public function m(&$y, $x = 5) { $y = "C"; } }
function run(P $o): void { $a = 1; $b = 2; $o->m(x: $a, y: $b); echo $a, $b; }
run(new P()); run(new C());
"#;
    for target in TARGETS {
        match lower(source, target) {
            Err(LoweringError::Unsupported(error)) => {
                assert!(error.message.contains(
                    "Unsupported virtual call: C::m() takes argument $y by reference"
                ), "{target}: {}", error.message);
                assert!(error.span.line > 0, "{target}: the refusal names a source position");
            }
            other => panic!("{target}: expected a refusal, got {other:?}"),
        }
    }
}
