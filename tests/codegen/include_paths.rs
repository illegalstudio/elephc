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

/// Writes the gzip and bzip2 fixtures the stream-URL include tests read, in a fresh directory
/// outside the compiled project, and returns that directory.
fn compressed_include_fixtures(test: &str) -> std::path::PathBuf {
    use std::io::Write;
    let dir = std::env::temp_dir().join(format!("elephc_url_includes_{}_{}", std::process::id(), test));
    std::fs::create_dir_all(&dir).unwrap();
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(b"<?php echo \"gzip \", basename(__FILE__), \" \", basename(__DIR__), \"\\n\"; return 7;\n")
        .unwrap();
    std::fs::write(dir.join("gz.php.gz"), gz.finish().unwrap()).unwrap();
    // `bzip2 -c` of: <?php echo "bzip2 ", basename(__FILE__), "\n"; return "bz";
    let bz = "425a6839314159265359ecc3944700000adf8000105064100c83240004ba63de102000545026984c4c00681146479431a9a6d4327a131114e8cfb52fc5994fb83f6cc1e6832416824a1e9881ab6d65e91745dea000ce251cfc5d177245385090ecc39447";
    let bytes: Vec<u8> = (0..bz.len()).step_by(2).map(|i| u8::from_str_radix(&bz[i..i + 2], 16).unwrap()).collect();
    std::fs::write(dir.join("bz.php.bz2"), bytes).unwrap();
    std::fs::write(dir.join("plain.php"), "<?php echo \"plain\\n\";\n").unwrap();
    dir
}

/// `include` of `compress.zlib://`, `compress.bzip2://` and `file://` URLs over a local file
/// inlines that file, with its own `__FILE__` / `__DIR__` and `include_once` key, as PHP does;
/// scheme names match without regard to case (#2905). A missing file yields `false` without
/// PHP's warnings, as a missing plain include already does in elephc.
#[test]
fn test_include_of_local_stream_urls_reads_the_inner_file() {
    let dir = compressed_include_fixtures("local");
    let d = dir.display();
    let main = format!(
        r#"<?php
$x = include "compress.zlib://{d}/gz.php.gz";
var_dump($x);
include_once "COMPRESS.ZLIB://{d}/gz.php.gz";
$y = require "compress.bzip2://{d}/bz.php.bz2";
var_dump($y);
include "compress.zlib://{d}/plain.php";
include_once "{d}/plain.php";
include_once "file://{d}/plain.php";
require "File://localhost{d}/plain.php";
$z = include "compress.zlib://{d}/missing.gz";
var_dump($z);
"#
    );
    let out = compile_and_run_files(&[("main.php", main.as_str())], "main.php");
    std::fs::remove_dir_all(&dir).ok();
    let dir_name = dir.file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(
        out,
        format!("gzip gz.php.gz {dir_name}\nint(7)\nbzip2 bz.php.bz2\nstring(2) \"bz\"\nplain\nplain\nbool(false)\n")
    );
}

/// `include` of a URL PHP refuses under `allow_url_include=0` (`data:`, `http(s)://`,
/// `ftp(s)://`, `file://` on another host, multibyte host names included) warns PHP's three warnings when it runs and yields
/// `false`, instead of being skipped in silence (#2905).
#[test]
fn test_include_of_refused_urls_warns_like_php() {
    let out = compile_and_run_files(
        &[(
            "main.php",
            r#"<?php
set_error_handler(function (int $l, string $m): bool {
    echo "[$l] ", str_replace("include_path='" . get_include_path() . "'", "include_path=IP", $m), "\n";
    return true;
});
$z = include "data://text/plain;base64,PD9waHAgZWNobyAiZGF0YVxuIjs=";
var_dump($z);
include "data:text/plain,abc";
include "HTTPS://127.0.0.1:1/x.php";
include_once "file://otherhost/x.php";
include "compress.zlib://data:text/plain,abc";
include_once "file://aéééééé/x.php";
echo "end\n";
"#,
        )],
        "main.php",
    );
    assert_eq!(
        out,
        r#"[2] include(): data:// wrapper is disabled in the server configuration by allow_url_include=0
[2] include(): Failed to open stream: no suitable wrapper could be found
[2] include(): Failed opening 'data://text/plain;base64,PD9waHAgZWNobyAiZGF0YVxuIjs=' for inclusion (include_path=IP)
bool(false)
[2] include(): data:// wrapper is disabled in the server configuration by allow_url_include=0
[2] include(): Failed to open stream: no suitable wrapper could be found
[2] include(): Failed opening 'data:text/plain,abc' for inclusion (include_path=IP)
[2] include(): HTTPS:// wrapper is disabled in the server configuration by allow_url_include=0
[2] include(): Failed to open stream: no suitable wrapper could be found
[2] include(): Failed opening 'HTTPS://127.0.0.1:1/x.php' for inclusion (include_path=IP)
[2] include_once(): Remote host file access not supported, file://otherhost/x.php
[2] include_once(): Failed to open stream: no suitable wrapper could be found
[2] include_once(): Failed opening 'file://otherhost/x.php' for inclusion (include_path=IP)
[2] include(): Failed to open stream: operation failed
[2] include(): Failed opening 'compress.zlib://data:text/plain,abc' for inclusion (include_path=IP)
[2] include_once(): Remote host file access not supported, file://aéééééé/x.php
[2] include_once(): Failed to open stream: no suitable wrapper could be found
[2] include_once(): Failed opening 'file://aéééééé/x.php' for inclusion (include_path=IP)
end
"#
    );
}

/// A compress wrapper whose decoder fails before its first byte fails the include as PHP's
/// open does: bzip2 over plain, empty, truncated or corrupt input, and zlib over a gzip data
/// error, warn "Failed opening" and yield `false`; input without a gzip header still includes
/// its raw bytes. The streams that decode to an empty body (a valid empty bzip2 stream, a lone
/// gzip header) are covered by the resolver's unit test: elephc refuses an included file
/// without `<?php`, empty or not.
#[test]
fn test_include_of_compressed_stream_that_fails_to_decode_warns_like_php() {
    let dir = compressed_include_fixtures("undecodable");
    let bz = std::fs::read(dir.join("bz.php.bz2")).unwrap();
    std::fs::write(dir.join("empty.bz2"), b"").unwrap();
    std::fs::write(dir.join("trunc.bz2"), &bz[..20]).unwrap();
    std::fs::write(dir.join("bad.gz"), [0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3, 0xff, 0xff, 0xff, 0xff]).unwrap();
    let d = dir.display();
    let main = format!(
        r#"<?php
set_error_handler(function (int $l, string $m): bool {{
    echo "[$l] ", str_replace("include_path='" . get_include_path() . "'", "IP", str_replace("{d}/", "", $m)), "\n";
    return true;
}});
$r = include "compress.bzip2://{d}/plain.php";
var_dump($r);
$r = include "compress.bzip2://{d}/empty.bz2";
var_dump($r);
$r = include "compress.bzip2://{d}/trunc.bz2";
var_dump($r);
$r = include "compress.zlib://{d}/bad.gz";
var_dump($r);
$r = include "compress.zlib://{d}/plain.php";
var_dump($r);
"#
    );
    let out = compile_and_run_files(&[("main.php", main.as_str())], "main.php");
    let error = compile_files_error_message(
        &[("main.php", format!("<?php\nrequire 'compress.bzip2://{d}/trunc.bz2';\n").as_str())],
        "main.php",
    );
    std::fs::remove_dir_all(&dir).ok();
    assert_eq!(
        out,
        r#"[2] include(): Failed opening 'compress.bzip2://plain.php' for inclusion (IP)
bool(false)
[2] include(): Failed opening 'compress.bzip2://empty.bz2' for inclusion (IP)
bool(false)
[2] include(): Failed opening 'compress.bzip2://trunc.bz2' for inclusion (IP)
bool(false)
[2] include(): Failed opening 'compress.zlib://bad.gz' for inclusion (IP)
bool(false)
plain
int(1)
"#
    );
    let error = error.expect("require of an undecodable bzip2 stream must not compile");
    assert!(error.contains("require(): Failed opening required 'compress.bzip2://"), "{error}");
}

/// `require` of a refused URL, and any include of a wrapper that cannot be read at compile time
/// (`php://filter`, `phar://`), is a compile error rather than a silent skip (#2905).
#[test]
fn test_include_of_unreadable_stream_urls_is_a_compile_error() {
    let cases = [
        ("<?php\nrequire 'http://example.com/a.php';\n", "require(): http:// wrapper is disabled"),
        ("<?php\nrequire_once 'data:text/plain,x';\n", "Failed opening required 'data:text/plain,x'"),
        ("<?php\ninclude 'php://filter/read=string.toupper/resource=a.php';\n", "is not supported"),
        ("<?php\ninclude 'PHAR:///tmp/a.phar/b.php';\n", "is not supported"),
        ("<?php\nrequire 'compress.zlib://http://example.com/a.gz';\n", "operation failed; Failed opening required"),
    ];
    for (source, expected) in cases {
        let error = compile_files_error_message(&[("main.php", source)], "main.php")
            .unwrap_or_else(|| panic!("expected a compile error for {source:?}"));
        assert!(error.contains(expected), "{source:?}: {error}");
    }
}
