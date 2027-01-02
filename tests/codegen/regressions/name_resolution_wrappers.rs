//! Purpose:
//! Regression tests for name resolution inside expression wrappers that wrap a sub-expression:
//! `clone <expr>` and `new $cls(<args>)`. Imported names inside these operands must resolve
//! through the file's `use` imports exactly like names in ordinary expression position.
//!
//! Called from:
//! - `cargo test` through Rust's test harness; aggregated under `tests::codegen::regressions`.
//!
//! Key details:
//!  - Regresses a bug where `ExprKind::Clone` and `ExprKind::NewDynamic` had no arm in
//!    `name_resolver::expressions::resolve_expr`, so their operand subtrees fell into the
//!    catch-all clone and every imported name inside escaped resolution ("Undefined class: Rows"
//!    for `clone Rows::factory()` / `new $cls(Rows::concat())` under `use App\Rows;`).
//!  - Each fixture's expected output is cross-checked against the reference PHP interpreter.
//!  - Sibling wrappers that intentionally do NOT get arms (Reference inner is restricted to a
//!    variable at parse time; IncludeValue is expanded before name resolution; Runtime is a
//!    runtime-fragment-only transient; NewDynamicObject is compiler-internal) are covered by
//!    their own existing suites and are deliberately absent here.

use crate::support::*;

/// Verifies `clone <expr>` resolves an imported class named by a static call in the operand:
/// `clone Rows::factory()` under `use App\Rows;` must produce an `App\Rows` instance, matching
/// the reference interpreter.
#[test]
fn test_clone_resolves_imported_class_in_operand() {
    let out = compile_and_run(
        r#"<?php
namespace App {
    class Rows {
        public static function factory(): Rows { return new Rows(); }
        public function __construct(public array $data = []) {}
    }
}
namespace App\Sub {
    use App\Rows;
    function make_clone(): Rows { return clone Rows::factory(); }
}
namespace {
    use App\Sub;
    echo get_class(Sub\make_clone()), "\n";
}
"#,
    );
    assert_eq!(out, "App\\Rows\n");
}

/// Verifies `new $cls(<args>)` resolves imported names inside the argument expressions:
/// `new $cls(Rows::concat())` under `use App\Rows;` must pass the resolved static-call result
/// to the constructor, matching the reference interpreter. The runtime class name (`$cls`) is a
/// plain variable and is unaffected.
#[test]
fn test_new_dynamic_resolves_imported_names_in_args() {
    let out = compile_and_run(
        r#"<?php
namespace App {
    class Rows {
        public static function concat(): array { return [1, 2]; }
        public function __construct(public array $data = []) {}
    }
}
namespace App\Sub {
    use App\Rows;
    function make_dynamic(string $cls): object { return new $cls(Rows::concat()); }
}
namespace {
    use App\Sub;
    $d = Sub\make_dynamic(App\Rows::class);
    echo get_class($d), ':', implode(',', $d->data), "\n";
}
"#,
    );
    assert_eq!(out, "App\\Rows:1,2\n");
}
