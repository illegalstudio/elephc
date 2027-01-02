//! Purpose:
//! Regression tests for name resolution of variadic parameter type hints on top-level
//! function declarations and closures. A variadic type hint (`Rows ...$rows`) names a class
//! and must resolve through the file's namespace and `use` imports exactly like any other
//! parameter or return type hint.
//!
//! Called from:
//! - `cargo test` through Rust's test harness; aggregated under `tests::codegen::regressions`.
//!
//! Key details:
//!  - Regresses a bug where `name_resolver::declarations::resolve_decl_stmt` (top-level
//!    `FunctionDecl`) and `name_resolver::expressions::resolve_expr` (`ExprKind::Closure`)
//!    cloned `variadic_type` without resolving it, while class methods already resolved
//!    theirs. The checker then reported `Unknown type: Rows` for `function f(Rows ...$rs)`
//!    under `use App\Rows;` although the class exists — php-src resolves the hint lazily
//!    through the same import table and accepts the program.
//!  - Each fixture's expected output is cross-checked against the reference PHP interpreter
//!    (opt-in via `ELEPHC_PHP_CHECK=1`, as every `compile_and_run` fixture).
//!  - The negative probe (a genuinely-undefined variadic type must still error) lives in
//!    `tests/error_tests/misc/functions.rs` beside the other `Unknown type` diagnostics.

use crate::support::*;

/// Verifies a top-level function's variadic type hint resolves through the `use` import
/// table: `function from_rows(Rows ...$rows)` under `use App\Rows;` must compile and pass
/// each argument as an `App\Rows`, matching the reference interpreter. Before the fix the
/// checker reported `Unknown type: Rows` at the declaration.
#[test]
fn test_function_variadic_type_hint_resolves_imported_class() {
    let out = compile_and_run(
        r#"<?php
namespace App {
    class Rows {
        public function __construct(public array $data = []) {}
    }
    class RowsExtractor {
        public array $seen = [];
        public function __construct(Rows ...$rows) {
            foreach ($rows as $row) { $this->seen[] = $row->data; }
        }
    }
}
namespace App\Dsl {
    use App\Rows;
    use App\RowsExtractor;
    function from_rows(Rows ...$rows): RowsExtractor {
        return new RowsExtractor(...$rows);
    }
}
namespace {
    use App\Dsl;
    $extractor = Dsl\from_rows(new \App\Rows(['a' => 1]), new \App\Rows(['b' => 2]));
    echo json_encode($extractor->seen), "\n";
}
"#,
    );
    assert_eq!(out, "[{\"a\":1},{\"b\":2}]\n");
}

/// Verifies a closure's variadic type hint resolves through the namespace and imports:
/// `static function (Step $step, Step ...$rest)` inside `namespace App` must accept
/// `App\Step` arguments. Before the fix the checker reported `Unknown type: Step`.
#[test]
fn test_closure_variadic_type_hint_resolves_namespaced_class() {
    let out = compile_and_run(
        r#"<?php
namespace App;
class Step {
    public function __construct(public string $name) {}
}
$collect = static function (Step $first, Step ...$rest): array {
    $names = [$first->name];
    foreach ($rest as $step) { $names[] = $step->name; }
    return $names;
};
echo implode(',', $collect(new Step('a'), new Step('b'), new Step('c'))), "\n";
"#,
    );
    assert_eq!(out, "a,b,c\n");
}

/// Verifies a union variadic type hint resolves each member through the imports:
/// `function refs(string|Reference ...$columns)` under `use App\Reference;` must accept
/// both strings and `App\Reference` instances. Before the fix the checker reported
/// `Unknown type: Reference` for the unresolved union member.
#[test]
fn test_function_union_variadic_type_hint_resolves_each_member() {
    let out = compile_and_run(
        r#"<?php
namespace App {
    class Reference {
        public function __construct(public string $column) {}
    }
}
namespace App\Dsl {
    use App\Reference;
    function refs(string|Reference ...$columns): array {
        $out = [];
        foreach ($columns as $column) {
            $out[] = $column instanceof Reference ? $column->column : $column;
        }
        return $out;
    }
}
namespace {
    $result = \App\Dsl\refs('plain', new \App\Reference('ref_col'), 'tail');
    echo implode(',', $result), "\n";
}
"#,
    );
    assert_eq!(out, "plain,ref_col,tail\n");
}

/// Verifies a variadic type hint on a function declared in the global namespace (no
/// namespace block) still resolves a fully-qualified reference, guarding against the fix
/// over-qualifying names that are already canonical.
#[test]
fn test_function_variadic_type_hint_fully_qualified_in_global_namespace() {
    let out = compile_and_run(
        r#"<?php
class Tag {
    public function __construct(public string $label) {}
}
function tags(\Tag ...$items): array {
    $labels = [];
    foreach ($items as $item) { $labels[] = $item->label; }
    return $labels;
}
echo implode('|', tags(new \Tag('x'), new \Tag('y'))), "\n";
"#,
    );
    assert_eq!(out, "x|y\n");
}
