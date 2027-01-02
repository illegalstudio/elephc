//! Purpose:
//! Name-resolution regression tests: names inside `yield` / `yield from` operands must resolve
//! through the file's namespace and `use` imports exactly like names outside a generator.
//!
//! Called from:
//!  - `cargo test` via the integration test harness; aggregated under
//!    `tests::codegen::generators` in `tests/codegen/generators/mod.rs`.
//!
//! Key details:
//!  - Regresses a bug where `ExprKind::Yield`/`ExprKind::YieldFrom` had no arm in
//!    `name_resolver::expressions::resolve_expr`, so the whole operand subtree fell into the
//!    catch-all clone and every imported name inside a yield escaped resolution
//!    ("Undefined class: Rows" for `yield Rows::concat()` under `use App\Rows;`).
//!  - Each fixture's expected output is cross-checked against the reference PHP interpreter.

use crate::support::*;

/// Verifies an imported static method call resolves identically inside a generator body and
/// outside one: `yield Rows::concat(..)` under `use App\Rows;` must produce the same result as
/// the non-generator `return Rows::concat(..)`.
#[test]
fn test_generator_yield_imported_static_call_matches_non_generator() {
    let out = compile_and_run(
        r#"<?php
namespace App { class Rows { public static function concat(array $a, array $b): array { return array_merge($a, $b); } } }
namespace App\Sub {
    use App\Rows;
    function plain(): array { return Rows::concat([1], [2]); }
    function gen(): \Generator { yield Rows::concat([1], [2]); }
}
namespace {
    use App\Sub;
    echo implode(',', Sub\plain()), "\n";
    $g = iterator_to_array(Sub\gen(), false); echo implode(',', $g[0]), "\n";
}
"#,
    );
    assert_eq!(out, "1,2\n1,2\n");
}

/// Verifies an imported class instantiates inside a `yield` operand: `yield new Rows();` under
/// `use App\Rows;` must resolve the import and produce an `App\Rows` instance.
#[test]
fn test_generator_yield_imported_new() {
    let out = compile_and_run(
        r#"<?php
namespace App { class Rows { public function inst(): string { return 'inst'; } } }
namespace App\Sub {
    use App\Rows;
    function gen(): \Generator { yield new Rows(); }
}
namespace { use App\Sub; $g = iterator_to_array(Sub\gen(), false); echo get_class($g[0]), "\n"; }
"#,
    );
    assert_eq!(out, "App\\Rows\n");
}

/// Verifies an imported function call resolves inside a `yield` operand: `yield helper();`
/// under `use function App\helper;` must resolve the function import.
#[test]
fn test_generator_yield_imported_function_call() {
    let out = compile_and_run(
        r#"<?php
namespace App { function helper(): string { return 'helper'; } }
namespace App\Sub {
    use function App\helper;
    function gen(): \Generator { yield helper(); }
}
namespace { use App\Sub; $g = iterator_to_array(Sub\gen(), false); echo $g[0], "\n"; }
"#,
    );
    assert_eq!(out, "helper\n");
}

/// Verifies names resolve inside a `yield from` operand, including a class type hint nested in
/// an arrow function within the operand (`static fn(BucketRun $run): array => ...`), which
/// previously escaped resolution together with the rest of the `yield from` subtree.
#[test]
fn test_generator_yield_from_resolves_operand_and_nested_type_hint() {
    let out = compile_and_run(
        r#"<?php
namespace App {
    class Rows { public static function concat(array $a, array $b): array { return array_merge($a, $b); } }
    class BucketRun { public function rows(): array { return [7]; } }
}
namespace App\Sub {
    use App\Rows;
    use App\BucketRun;
    function gen(): \Generator {
        yield from [Rows::concat([5], [6])];
    }
    function gen_nested(): \Generator {
        $runs = [new BucketRun()];
        yield from array_map(static fn(BucketRun $run): array => $run->rows(), $runs);
    }
}
namespace {
    use App\Sub;
    $g = iterator_to_array(Sub\gen(), false); echo implode(',', $g[0]), "\n";
    $h = iterator_to_array(Sub\gen_nested(), false); echo implode(',', $h[0]), "\n";
}
"#,
    );
    assert_eq!(out, "5,6\n7\n");
}
