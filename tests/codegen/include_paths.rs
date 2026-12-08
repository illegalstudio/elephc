//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of include paths, including include with dunder dir concat, include with const ref, and include with define ref.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Multi-file fixtures exercise include/require resolution, temporary project layout, and native binary output.

use crate::support::*;

// `require __DIR__ . '/...';` is the most common idiomatic include pattern
// in PHP. After magic-constant substitution, __DIR__ becomes a string literal
// and the resolver's path folder concatenates it with the trailing literal.

/// Verifies `require __DIR__ . '/lib/inner.php'` works after magic-constant
/// substitution. `__DIR__` is lowered to a string literal by the magic-constants
/// pass; the resolver then concatenates it with the trailing literal to produce
/// the resolved include path.
#[test]
fn test_include_with_dunder_dir_concat() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nrequire __DIR__ . '/lib/inner.php';\necho 'after';\n",
            ),
            (
                "lib/inner.php",
                "<?php\necho 'inner';\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "innerafter");
}

/// Verifies `require LIB . '/inner.php'` where `LIB` is a top-level `const`
/// defined before the require. The resolver resolves the const reference to
/// the string `'lib'` before path resolution.
#[test]
fn test_include_with_const_ref() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nconst LIB = 'lib';\nrequire LIB . '/inner.php';\necho 'after';\n",
            ),
            (
                "lib/inner.php",
                "<?php\necho 'inner';\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "innerafter");
}

/// Verifies `require LIB . '/inner.php'` where `LIB` is a top-level `define()`
/// evaluated before the require. The resolver tracks defines incrementally as
/// files are inlined, allowing the require to reference a define set earlier.
#[test]
fn test_include_with_define_ref() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\ndefine('LIB', 'lib');\nrequire LIB . '/inner.php';\necho 'after';\n",
            ),
            (
                "lib/inner.php",
                "<?php\necho 'inner';\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "innerafter");
}

/// Verifies `require LIB . '/inner.php'` where `LIB` is set via the fully
/// qualified `\define()` call. The backslash prefix is canonical and the
/// define still feeds the include path resolution.
#[test]
fn test_include_with_fully_qualified_define_ref() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\n\\define('LIB', 'lib');\nrequire LIB . '/inner.php';\necho 'after';\n",
            ),
            (
                "lib/inner.php",
                "<?php\necho 'inner';\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "innerafter");
}

/// Verifies `require __DIR__ . '/' . 'lib' . '/' . 'inner.php'` with multiple
/// chained concatenations. The resolver must correctly evaluate all BinaryOp
/// nodes in the path expression before resolving the include path.
#[test]
fn test_include_with_nested_concat() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nrequire __DIR__ . '/' . 'lib' . '/' . 'inner.php';\necho 'after';\n",
            ),
            (
                "lib/inner.php",
                "<?php\necho 'inner';\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "innerafter");
}

/// Verifies a constant defined in an included bootstrap file can be used in a
/// subsequent require within the main file. The resolver tracks constants
/// incrementally as files are inlined in order, so this cross-file forward
/// reference works.
#[test]
fn test_include_with_const_defined_in_included_file() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nrequire 'bootstrap.php';\nrequire SUBDIR . '/inner.php';\necho 'after';\n",
            ),
            (
                "bootstrap.php",
                "<?php\nconst SUBDIR = 'lib';\n",
            ),
            (
                "lib/inner.php",
                "<?php\necho 'inner';\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "innerafter");
}

/// Verifies `const BASE = __DIR__ . '/lib'; require BASE . '/inner.php'`
/// works. `__DIR__` is lowered to a string literal by the magic-constants pass
/// before the resolver runs, so the path folder sees a plain
/// `BinaryOp(StringLiteral, Concat, StringLiteral)`.
#[test]
fn test_include_with_dunder_file_dir_const() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nconst BASE = __DIR__ . '/lib';\nrequire BASE . '/inner.php';\necho 'after';\n",
            ),
            (
                "lib/inner.php",
                "<?php\necho 'inner';\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "innerafter");
}

/// Verifies `require LIB . '/inner.php'` where `LIB` is declared inside a
/// namespace (`namespace App; const LIB = 'lib';`). The name resolver applies
/// the namespace scope, so the const reference resolves correctly.
#[test]
fn test_include_with_namespaced_const_ref() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nnamespace App;\nconst LIB = 'lib';\nrequire LIB . '/inner.php';\necho 'after';\n",
            ),
            (
                "lib/inner.php",
                "<?php\necho 'inner';\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "innerafter");
}

/// Verifies `require LIB . '/inner.php'` where `LIB` is imported via
/// `use const Config\LIB` from an included config file. The `use const`
/// directive makes the const available in the importing file's scope for
/// path resolution.
#[test]
fn test_include_with_const_import_ref() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nnamespace App;\nuse const Config\\LIB;\nrequire 'config.php';\nrequire LIB . '/inner.php';\necho 'after';\n",
            ),
            (
                "config.php",
                "<?php\nnamespace Config;\nconst LIB = 'lib';\n",
            ),
            (
                "lib/inner.php",
                "<?php\necho 'inner';\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "innerafter");
}

/// Verifies that a const declared in one namespace is not accessible from
/// another namespace when used in an include path. The require must fail
/// because `LIB` in namespace `B` refers to a non-existent const in that scope.
#[test]
fn test_include_does_not_use_const_from_other_namespace() {
    assert!(compile_files_fails(
        &[
            (
                "main.php",
                "<?php\nnamespace A;\nconst LIB = 'lib';\nnamespace B;\nrequire LIB . '/inner.php';\n",
            ),
            (
                "lib/inner.php",
                "<?php\necho 'inner';\n",
            ),
        ],
        "main.php",
    ));
}

/// A namespaced `sprintf()` is not the global builtin and must not be folded.
///
/// The folder used to match only the last name segment, so `App\sprintf(...)` — even when
/// the program declares its own `App\sprintf` with side effects — was replaced by the
/// literal format expansion and the resolver included a file php would never load.
#[test]
fn test_include_does_not_fold_a_namespaced_sprintf() {
    assert!(compile_files_fails(
        &[
            (
                "main.php",
                "<?php\nnamespace App;\nfunction sprintf($format, $value) { return __DIR__ . '/other.php'; }\nrequire sprintf('%s/inc.php', 'lib');\n",
            ),
            ("lib/inc.php", "<?php\necho 'wrong';\n"),
            ("other.php", "<?php\necho 'other';\n"),
        ],
        "main.php",
    ));
}

/// A fully qualified `\sprintf()` is unmistakably the global builtin and still folds.
#[test]
fn test_include_folds_a_fully_qualified_global_sprintf() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nnamespace App;\nrequire_once \\sprintf('%s/lib/inc.php', __DIR__);\necho inc_value();\n",
            ),
            ("lib/inc.php", "<?php\nfunction inc_value() { return 'folded'; }\n"),
        ],
        "main.php",
    );
    assert_eq!(out, "folded");
}

/// A call may rewrite a tracked include path through `global`, so the resolver must not keep
/// folding the value it saw before the call.
///
/// `$path = a.php; change_path(); require $path;` used to compile `a.php` even when
/// `change_path()` assigned `b.php` through `global $path`. A dynamic path is now refused
/// loudly instead of selecting the wrong file.
#[test]
fn test_include_after_a_call_that_changes_a_global_is_refused() {
    assert!(compile_files_fails(
        &[
            (
                "main.php",
                "<?php\n$path = __DIR__ . '/a.php';\nfunction change_path() { global $path; $path = __DIR__ . '/b.php'; }\nchange_path();\nrequire $path;\n",
            ),
            ("a.php", "<?php\necho 'a';"),
            ("b.php", "<?php\necho 'b';"),
        ],
        "main.php",
    ));
}

/// Verifies that a `define()` call inside a function does not feed a
/// top-level require. Constants defined inside a function have local scope
/// and cannot be referenced by statements outside that function.
#[test]
fn test_define_inside_function_does_not_feed_top_level_include() {
    assert!(compile_files_fails(
        &[
            (
                "main.php",
                "<?php\nfunction boot() {\n    define('LIB', 'lib');\n}\nrequire LIB . '/inner.php';\n",
            ),
            (
                "lib/inner.php",
                "<?php\necho 'inner';\n",
            ),
        ],
        "main.php",
    ));
}

/// Verifies that a namespaced `Config\define()` call does not feed a require
/// that references `LIB` at the top level. The callable `Config\define` is not
/// the global `define`, so the const is not set and the require fails.
#[test]
fn test_qualified_define_call_does_not_feed_include() {
    assert!(compile_files_fails(
        &[
            (
                "main.php",
                "<?php\nnamespace App;\nConfig\\define('LIB', 'lib');\nrequire LIB . '/inner.php';\n",
            ),
            (
                "lib/inner.php",
                "<?php\necho 'inner';\n",
            ),
        ],
        "main.php",
    ));
}

/// Verifies that a `define()` inside a function can feed a `require` that is
/// also inside the same function. Function-local defines are in scope for
/// statements within that function body.
#[test]
fn test_define_inside_function_can_feed_include_in_same_function() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nfunction boot() {\n    define('LIB', 'lib');\n    require LIB . '/inner.php';\n}\nboot();\necho 'after';\n",
            ),
            (
                "lib/inner.php",
                "<?php\necho 'inner';\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "innerafter");
}

/// Verifies that when an included file defines a function with an untyped
/// parameter, calling it with a specialized array from `load_items()` produces
/// a specialized variant. The `append_item` function is called with array
/// type info, so its `count($items) > 0` guard is not folded away.
#[test]
fn test_include_function_variant_specializes_untyped_array_param_from_call() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nrequire 'lib.php';\n$items = load_items();\n$items = append_item($items, \"c\");\necho count($items) . ':' . $items[2];\n",
            ),
            (
                "lib.php",
                "<?php\nfunction load_items() {\n    return [\"a\", \"b\"];\n}\n\nfunction append_item($items, $value) {\n    if (count($items) > 0) {\n        $items[] = $value;\n    }\n    return $items;\n}\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "3:c");
}

/// Verifies that when an included file defines a function with an untyped
/// parameter, calling it with a specialized string from `trim()` produces a
/// specialized variant. The `describe_text` function is called with string type
/// info, enabling inlining and DCE of the strlen branch.
#[test]
fn test_include_function_variant_specializes_untyped_string_param_from_call() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nrequire 'lib.php';\necho describe_text(trim(\" hello \"));\n",
            ),
            (
                "lib.php",
                "<?php\nfunction describe_text($input) {\n    if (strlen($input) === 0) {\n        return \"empty\";\n    }\n    return \"len=\" . strlen($input);\n}\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "len=5");
}

/// Verifies that when an included file defines a function with an untyped
/// parameter, calling it with an array (which cannot be passed to strlen)
/// produces a compile error. The specialized variant is not available for that
/// type, and no valid fallback exists.
#[test]
fn test_include_function_variant_keeps_error_when_call_does_not_respecialize() {
    assert!(compile_files_fails(
        &[
            (
                "main.php",
                "<?php\nrequire 'lib.php';\necho describe_text([1, 2]);\n",
            ),
            (
                "lib.php",
                "<?php\nfunction describe_text($input) {\n    return strlen($input);\n}\n",
            ),
        ],
        "main.php",
    ));
}

/// Issue #476 review follow-up: an include inside a CLOSURE in a `for` clause is DEFERRED, so
/// the clause's include restriction must not reach it.
///
/// `include`/`require` cannot run as the clause itself — the resolver expands a value-include
/// by rewriting the surrounding statement LIST, which a clause is not — and the parser rejects
/// those two shapes with a named diagnostic. A closure body is different: its include runs when
/// the closure is CALLED, after the loop. The first version of the guard reused the resolver's
/// `has_includes`, which descends into closure bodies, and rejected a program PHP accepts.
///
/// The ordering in the expected output is the proof: the loop body and `compiled` print first,
/// and the included file's own output appears only at the call. Measured on PHP 8.5.10.
#[test]
fn test_for_clause_allows_a_deferred_include_inside_a_closure() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nfor ($f = function () { include 'inner.php'; }, $i = 0; $i < 1; $i++) {\n\
                 echo 'body ', $i, \"\\n\";\n}\necho \"compiled\\n\";\n$f();\necho \"|called\\n\";\n",
            ),
            ("inner.php", "<?php\necho 'inc';\n"),
        ],
        "main.php",
    );
    assert_eq!(out, "body 0\ncompiled\ninc|called\n");
}


/// An include-variant declaration is not "never called" just because its generated symbol is not
/// the name the call site wrote.
///
/// A function declared in an included file is registered under
/// `__elephc_include_variant_{hash}_{local}`, while the call site names it as the source wrote
/// it. `widen_dynamic_only_passthrough_returns` compares those two, so a variant whose body
/// returns one of its parameters looked like a function no caller had ever touched — its return
/// was widened to `mixed` while the caller still expected the specialized type, and
/// `count($items)` printed a raw pointer instead of `3`.
///
/// `append_item` is the shape that matters: an untyped parameter returned straight back, with a
/// real call site that passes it an array. `load_items` sits beside it as the control — it takes
/// no parameters at all, so the rule must not reach it for a different reason.
///
/// Every expectation is the host PHP 8.5.10 output for the same fixture.
#[test]
fn test_include_variant_returning_its_parameter_keeps_the_call_site_type() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nrequire 'lib.php';\n$items = load_items();\n$items = append_item($items, \"c\");\necho count($items) . ':' . $items[2];\n",
            ),
            (
                "lib.php",
                "<?php\nfunction load_items() {\n    return [\"a\", \"b\"];\n}\n\nfunction append_item($items, $value) {\n    if (count($items) > 0) {\n        $items[] = $value;\n    }\n    return $items;\n}\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "3:c");
}

/// An included file whose one line runs past column 65535 must compile (#1292).
///
/// Included spans pack their source identity into the end column's high bits, which left 16 bits
/// for the column, and a wider column aborted the compiler. Including the file twice gives two
/// source identities past that column, so both copies take the interned encoding. The output
/// only proves that the program compiles and runs correctly; that the two copies stay distinct
/// map keys is pinned by the unit tests in `src/span.rs`. Expected output is the host PHP 8.5.10
/// output for the same fixture.
#[test]
fn test_included_line_wider_than_16_bit_columns_compiles() {
    let row = format!(
        "<?php{}$rows[] = [strlen($word), str_repeat($word, 2)];\n",
        " ".repeat(70_000)
    );
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\n$rows = [];\n$word = 'ab';\ninclude __DIR__ . '/row.php';\n$word = 'xyz';\ninclude __DIR__ . '/row.php';\nforeach ($rows as $r) { echo $r[0], ' ', $r[1], \"\\n\"; }\n",
            ),
            ("row.php", row.as_str()),
        ],
        "main.php",
    );
    assert_eq!(out, "2 abab\n3 xyzxyz\n");
}

/// A diagnostic reported past column 65535 of an included line names the real column (#1292).
///
/// The column survives the interned span encoding: an undefined call that starts at column
/// 70006 is reported there, not at a truncated or wrapped value.
#[test]
fn test_included_line_diagnostic_past_16_bit_columns_reports_the_real_column() {
    let dir = make_cli_test_dir("elephc_wide_column_diagnostic");
    std::fs::write(
        dir.join("row.php"),
        format!("<?php{}undefined_wide_fn();\n", " ".repeat(70_000)),
    )
    .expect("failed to write the wide included line");
    std::fs::write(dir.join("main.php"), "<?php\ninclude __DIR__ . '/row.php';\n")
        .expect("failed to write the including file");

    let output = elephc_cli_command(&dir)
        .arg("main.php")
        .output()
        .expect("failed to run elephc");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "the undefined call must be refused: {stderr}");
    assert!(
        stderr.contains(":70006]: Undefined function: undefined_wide_fn"),
        "the diagnostic must name column 70006: {stderr}"
    );
}

/// Verifies a top-level string variable folds into an include path, as php-src's tests use it.
///
/// `$file_path = __DIR__; include($file_path."/file.inc");` and its interpolated spelling are how
/// hundreds of php-src PHPTs reach their helpers; `dirname(__FILE__)` and a `%s`-only
/// `sprintf()` are the other two spellings they use. All of them are constant strings by the
/// time the include runs.
#[test]
fn test_include_with_top_level_string_variables() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\n$file_path = __DIR__ . '/lib';\ninclude($file_path . '/a.inc');\n\
                 require \"$file_path/b.inc\";\ninclude_once sprintf('%s/lib/c.inc', __DIR__);\n\
                 include_once dirname(__FILE__) . '/lib/d.inc';\necho a(), b(), c(), d();\n",
            ),
            ("lib/a.inc", "<?php\nfunction a() { return 'a'; }\n"),
            ("lib/b.inc", "<?php\nfunction b() { return 'b'; }\n"),
            ("lib/c.inc", "<?php\nfunction c() { return 'c'; }\n"),
            ("lib/d.inc", "<?php\nfunction d() { return 'd'; }\n"),
        ],
        "main.php",
    );
    assert_eq!(out, "abcd");
}

/// A checker error inside an included file names that file (issue #1445).
///
/// The checker reports only a span, and `error[3:12]` alone read as a position in the entry
/// file. The span's source identity now resolves to the included file's path.
#[test]
fn test_checker_error_in_an_included_file_names_the_file() {
    let dir = make_cli_test_dir("elephc_included_file_diagnostic");
    fs::write(
        dir.join("lib.php"),
        "<?php\nfunction lib_run(): int {\n    return undefined_lib_fn();\n}\n",
    )
    .expect("failed to write the included file");
    fs::write(dir.join("main.php"), "<?php\nrequire __DIR__ . '/lib.php';\necho lib_run();\n")
        .expect("failed to write the including file");

    let output = elephc_cli_command(&dir)
        .arg("--check")
        .arg("main.php")
        .output()
        .expect("failed to run elephc");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let _ = fs::remove_dir_all(&dir);
    assert!(!output.status.success(), "the undefined call must be refused: {stderr}");
    assert!(
        stderr.contains("lib.php:3:12]: Undefined function: undefined_lib_fn"),
        "the diagnostic must name the included file: {stderr}"
    );
}

/// A lowering refusal inside an included file names that file, not the entry file (#1445).
///
/// The pipeline tags every lowering refusal with the entry filename, which printed the included
/// file's line and column as `error[main.php:6:5]`. `--emit-ir` lowers the program without
/// assembling it, which is enough to reach the refusal.
#[test]
fn test_lowering_error_in_an_included_file_names_the_file() {
    let dir = make_cli_test_dir("elephc_included_file_lowering_diagnostic");
    fs::write(
        dir.join("lib.php"),
        "<?php\nclass ValueOnlyHolder { public array $items = [1]; }\nfunction valueOnlySource(ValueOnlyHolder $holder): array { return $holder->items; }\nfunction bindValueOnly(): void {\n    $holder = new ValueOnlyHolder();\n    $alias = &valueOnlySource($holder);\n    echo count($alias);\n}\n",
    )
    .expect("failed to write the included file");
    fs::write(dir.join("main.php"), "<?php\nrequire __DIR__ . '/lib.php';\nbindValueOnly();\n")
        .expect("failed to write the including file");

    let output = elephc_cli_command(&dir)
        .arg("--emit-ir")
        .arg("main.php")
        .output()
        .expect("failed to run elephc");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let _ = fs::remove_dir_all(&dir);
    assert!(!output.status.success(), "the reference assignment must be refused: {stderr}");
    assert!(
        stderr.contains("lib.php:6:5]: Unsupported reference assignment"),
        "the refusal must name the included file: {stderr}"
    );
    assert!(!stderr.contains("main.php:6:5]"), "the refusal must not name the entry file: {stderr}");
}

/// Verifies an anonymous class declared in an included file. The resolver parses the file once to
/// discover its declarations and again to inline its body; both parses must give the class one
/// name, or the `new` in the inlined body refers to a class discovery never declared.
#[test]
fn test_anonymous_class_in_included_file() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nrequire __DIR__ . '/lib/sink.php';\n$sink->write('main');\n",
            ),
            (
                "lib/sink.php",
                "<?php\ninterface Sink { public function write(string $s): void; }\n$sink = new class () implements Sink { public function write(string $s): void { echo '[', $s, ']'; } };\n$sink->write('included');\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "[included][main]");
}

/// Verifies a file with an anonymous class required twice: each require runs the body and
/// constructs an object, where the two parses' identical declarations collided as duplicates.
#[test]
fn test_anonymous_class_in_file_required_twice() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\n$objects = [];\nrequire __DIR__ . '/lib/make.php';\nrequire __DIR__ . '/lib/make.php';\necho count($objects), ':', $objects[0]->n() + $objects[1]->n();\n",
            ),
            (
                "lib/make.php",
                "<?php\n$objects[] = new class () { public function n(): int { return 7; } };\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "2:14");
}

/// Verifies an anonymous class in a file required under two spellings of its path. Discovery
/// merges the two by canonical path, so both must name the class alike, or the branch that
/// spells the path differently constructs a class that was never declared.
#[test]
fn test_anonymous_class_in_file_required_under_two_path_spellings() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nif ($argc > 1) {\n    require __DIR__ . '/lib/sink.php';\n} else {\n    require __DIR__ . '/lib/../lib/sink.php';\n}\n$sink->write('main');\n",
            ),
            (
                "lib/sink.php",
                "<?php\n$sink = new class () { public function write(string $s): void { echo '[', $s, ']'; } };\n$sink->write('included');\n",
            ),
        ],
        "main.php",
    );
    assert_eq!(out, "[included][main]");
}
