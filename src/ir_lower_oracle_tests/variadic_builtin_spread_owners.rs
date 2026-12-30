//! Purpose:
//! Structural coverage for the owner records of run-time argument binding.
//!
//! Called from:
//! - The AST-to-EIR unit suite.
//!
//! Key details:
//! - The backend pops the innermost record whichever slot is named, so an unpacked call into a
//!   variadic builtin or a hidden surplus collector must retire its records in LIFO order.

use crate::ir_lower_oracle_tests::class_introspection_owners::assert_published_owners_are_retired;
use crate::codegen::platform::Target;
use std::path::Path;

/// Unpacked builtin and surplus-collecting user calls retire their owners innermost first.
#[test]
fn runtime_argument_binding_retires_owners_in_lifo_order_on_every_target() {
    let source = r#"<?php
function values(array $a): array { return $a; }
function surplus(mixed $first): int { return $first === null ? 0 : count(func_get_args()); }
$a = values(["%s", "x"]);
$b = values(["y"]);
var_dump(...$a, ...$b);
debug_zval_dump(1, ...$b);
echo sprintf(...$a, ...$b);
printf("%s", ...$b);
fprintf(STDOUT, ...$a);
echo surplus(...$a, ...$b);
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source,
            Path::new("main.php"),
            Path::new("."),
            Target::parse(target).unwrap(),
        );
        let main = module
            .functions
            .iter()
            .find(|function| function.flags.is_main)
            .unwrap_or_else(|| panic!("{target}: main is lowered"));
        assert_published_owners_are_retired(main, target);
        crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{target}: {error:?}"));
    }
}
