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

/// Regression: `require 'vendor/autoload.php'` must be a resolver no-op so composer projects
/// compile. elephc's `crate::autoload` reads composer.json directly and replaces composer's
/// runtime autoloader, so the autoloader entry must NOT be followed into its dynamic
/// `include $x;` machinery (which the strict include resolver would otherwise reject). The fake
/// `vendor/autoload.php` here contains a top-level dynamic `include $x;`; compilation must skip
/// past it entirely rather than hard-erroring on the runtime-dynamic include path.
#[test]
fn test_composer_autoload_entry_is_resolver_noop() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\nrequire __DIR__ . '/vendor/autoload.php';\necho 'after';\n",
            ),
            (
                "vendor/autoload.php",
                "<?php\n$x = 'nope.php';\ninclude $x;\necho 'entry';\n",
            ),
        ],
        "main.php",
    );
    // The autoload entry (and its dynamic include) is skipped, so only the caller's `echo` runs.
    assert_eq!(out, "after");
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
/// The column survives the interned span encoding: a call with a bad argument count at column
/// 70006 is reported there, not at a truncated or wrapped value.
#[test]
fn test_included_line_diagnostic_past_16_bit_columns_reports_the_real_column() {
    let dir = make_cli_test_dir("elephc_wide_column_diagnostic");
    std::fs::write(
        dir.join("row.php"),
        format!("<?php{}strlen();\n", " ".repeat(70_000)),
    )
    .expect("failed to write the wide included line");
    std::fs::write(dir.join("main.php"), "<?php\ninclude __DIR__ . '/row.php';\n")
        .expect("failed to write the including file");

    let output = elephc_cli_command(&dir)
        .arg("main.php")
        .output()
        .expect("failed to run elephc");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "the bad call must be refused: {stderr}");
    assert!(
        stderr.contains(":70006]: strlen() takes exactly 1 argument"),
        "the diagnostic must name column 70006: {stderr}"
    );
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

/// thecodingmachine/safe picks its per-version files with
/// `if (str_starts_with(PHP_VERSION, "8.x.")) { require_once … }`, one `if` per minor version,
/// and every file declares the same functions. Only the compile profile's branch may load: the
/// others used to be included too and reported each function as declared twice. An `elseif`
/// chain on `PHP_VERSION_ID` / `version_compare()` follows php's order. The expectations are
/// computed from the profile itself, so the test holds under every `--php-version`.
#[test]
fn test_profile_dead_version_branches_do_not_load_their_includes() {
    let version_file =
        |prefix: &str| format!("<?php\nfunction picked(): string {{ return '{prefix}'; }}\n");
    let tier_file = |tier: &str| format!("<?php\nfunction tier(): string {{ return '{tier}'; }}\n");
    let (v84, v85, v86) = (version_file("8.4."), version_file("8.5."), version_file("8.6."));
    let (new, mid, old) = (tier_file("new"), tier_file("mid"), tier_file("old"));
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                "<?php\n\
                 if (str_starts_with(PHP_VERSION, \"8.4.\")) { require_once __DIR__ . '/v/84.php'; }\n\
                 if (str_starts_with(PHP_VERSION, \"8.5.\")) { require_once __DIR__ . '/v/85.php'; }\n\
                 if (str_starts_with(\\PHP_VERSION, \"8.6.\")) { require_once __DIR__ . '/v/86.php'; }\n\
                 if (PHP_VERSION_ID >= 80600) { require __DIR__ . '/w/new.php'; }\n\
                 elseif (version_compare(PHP_VERSION, '8.4.0', '>=')) { require __DIR__ . '/w/mid.php'; }\n\
                 else { require __DIR__ . '/w/old.php'; }\n\
                 echo str_starts_with(PHP_VERSION, picked()) ? 'picked-ok' : 'picked-bad', '|';\n\
                 $tier = PHP_VERSION_ID >= 80600 ? 'new' : (PHP_VERSION_ID >= 80400 ? 'mid' : 'old');\n\
                 echo $tier === tier() ? 'tier-ok' : 'tier-bad';\n",
            ),
            ("v/84.php", v84.as_str()),
            ("v/85.php", v85.as_str()),
            ("v/86.php", v86.as_str()),
            ("w/new.php", new.as_str()),
            ("w/mid.php", mid.as_str()),
            ("w/old.php", old.as_str()),
        ],
        "main.php",
    );
    assert_eq!(out, "picked-ok|tier-ok");
}

/// Regression: `self::$prop = include 'file.php';` (StaticPropertyAssign with an
/// IncludeValue) must be expanded by the resolver. Previously only direct
/// `Assign`/`Return` values were handled, so this panicked in downstream passes
/// with `ExprKind::IncludeValue must be expanded by the resolver`.
///
/// This is the exact shape from composer's `InstalledVersions.php`:
/// `self::$installed = include __DIR__ . '/installed.php';`
#[test]
fn test_static_property_assign_with_include_value() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                r#"<?php
                class Config {
                    public static $data = null;
                    public static function load() {
                        self::$data = include 'data.php';
                    }
                }
                Config::load();
                echo Config::$data;
                "#,
            ),
            ("data.php", "<?php\nreturn 'static-include-ok';\n"),
        ],
        "main.php",
    );
    assert_eq!(out, "static-include-ok");
}

/// Regression: `$obj->prop = include 'file.php';` (PropertyAssign with an
/// IncludeValue) must be expanded by the resolver, same as the StaticPropertyAssign
/// case above.
#[test]
fn test_property_assign_with_include_value() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                r#"<?php
                class Holder {
                    public $value = null;
                }
                $h = new Holder();
                $h->value = include 'data.php';
                echo $h->value;
                "#,
            ),
            ("data.php", "<?php\nreturn 'prop-include-ok';\n"),
        ],
        "main.php",
    );
    assert_eq!(out, "prop-include-ok");
}

/// Regression: `include` nested inside a function call argument must be hoisted
/// and expanded by the resolver, not passed through to downstream passes.
#[test]
fn test_include_value_nested_in_call_arg() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                r#"<?php
                function wrap($v) { return "[$v]"; }
                echo wrap(include 'data.php');
                "#,
            ),
            ("data.php", "<?php\nreturn 'nested-arg';\n"),
        ],
        "main.php",
    );
    assert_eq!(out, "[nested-arg]");
}

/// Regression: `include` nested inside a binary operation must be hoisted
/// and expanded by the resolver.
#[test]
fn test_include_value_nested_in_binary_op() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                r#"<?php
                $result = 'prefix-' . include 'data.php' . '-suffix';
                echo $result;
                "#,
            ),
            ("data.php", "<?php\nreturn 'middle';\n"),
        ],
        "main.php",
    );
    assert_eq!(out, "prefix-middle-suffix");
}

/// Regression: `include` nested inside a ternary expression must be hoisted
/// and expanded by the resolver.
#[test]
fn test_include_value_nested_in_ternary() {
    let out = compile_and_run_files(
        &[
            (
                "main.php",
                r#"<?php
                $flag = true;
                $result = $flag ? include 'data.php' : 'fallback';
                echo $result;
                "#,
            ),
            ("data.php", "<?php\nreturn 'ternary-ok';\n"),
        ],
        "main.php",
    );
    assert_eq!(out, "ternary-ok");
}
