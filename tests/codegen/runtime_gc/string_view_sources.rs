//! Purpose:
//! Heap-debug regressions for builtins that answer with a view into an owned string operand.
//!
//! Called from:
//! - `tests/codegen/runtime_gc.rs` in the runtime codegen test binary.
//!
//! Key details:
//! - `trim($o->g())` used to leak the string `g()` returned: the view has another base pointer,
//!   so nothing retired the source. The result is now copied before the source is released.
//! - Later allocations reuse freed blocks, so a source released too early prints wrong bytes.
//!   The fixtures allocate between producing a view and printing it for that reason.
//! - Every program runs with and without the EIR optimizer, which can inline the producer or the
//!   consumer of a view.

use crate::support::{compile_and_run_with_heap_debug, without_ir_opt};

/// Producers of fresh strings, plus `clobber()`, which reuses recently freed blocks.
const PRELUDE: &str = r#"<?php
class Source {
    public function g(int $k): string { return " g" . $k . "/x "; }
    public static function s(int $k): string { return " s" . $k . "/x "; }
}
function f(int $k): string { return " f" . $k . "/x "; }
function big(int $k): string { return str_repeat(" ab", 40000 + $k); }
function keep(string $text): string { return $text; }
function clobber(): string { $a = str_repeat('#', 5); $b = str_repeat('#', 6); $c = str_repeat('#', 7); return $a . $b . $c; }
"#;

/// Runs `body` after the shared producers in both optimizer modes and requires a clean heap.
fn assert_clean(body: &str, expected: &str) {
    let source = format!("{PRELUDE}{body}");
    let run = || compile_and_run_with_heap_debug(&source);
    for (mode, out) in [("optimized", run()), ("unoptimized", without_ir_opt(run))] {
        assert!(out.success, "{mode}: stdout={} stderr={}", out.stdout, out.stderr);
        assert_eq!(out.stdout, expected, "{mode}: {}", out.stderr);
        assert!(
            out.stderr.contains("HEAP DEBUG: leak summary: clean"),
            "{mode}: {}",
            out.stderr
        );
    }
}

/// The trim family releases the string a method, static method or function returned.
#[test]
fn test_trim_family_releases_returned_sources() {
    assert_clean(
        r#"
function run(int $k): void {
    $o = new Source();
    echo trim($o->g($k)), "|", ltrim($o->g($k)), "|", rtrim($o->g($k)), "|", chop($o->g($k)), "|";
    echo trim(Source::s($k)), "|", trim(f($k)), "|";
    $kept = trim($o->g($k));
    clobber();
    echo $kept, "|";
    trim($o->g($k));
    echo strlen(trim(big($k))), "\n";
}
for ($i = 0; $i < 3; $i++) { run($i); }
"#,
        "g0/x|g0/x | g0/x| g0/x|s0/x|f0/x|g0/x|119999\n\
         g1/x|g1/x | g1/x| g1/x|s1/x|f1/x|g1/x|120002\n\
         g2/x|g2/x | g2/x| g2/x|s2/x|f2/x|g2/x|120005\n",
    );
}

/// An owned second operand is released too, whether or not the subject is owned.
#[test]
fn test_view_builtins_release_every_owned_operand() {
    assert_clean(
        r#"
function run(int $k): void {
    echo trim(f($k), " x"), "|", trim("xax", f($k)), "|", trim(f($k), Source::s($k)), "|";
    echo trim(characters: " x", string: f($k)), "|", trim(...[f($k)]), "|";
    echo basename("a.php", keep(".php")), "|", basename(f($k), keep(" ")), "\n";
}
for ($i = 0; $i < 3; $i++) { run($i); }
"#,
        "f0/|a|f|f0/|f0/x|a|x\nf1/|a|f|f1/|f1/x|a|x\nf2/|a|f|f2/|f2/x|a|x\n",
    );
}

/// Path views follow the same rule, including the array and boxed forms of `pathinfo()`.
#[test]
fn test_path_views_release_returned_sources() {
    assert_clean(
        r#"
function run(int $k): void {
    echo basename(f($k)), "|", dirname(f($k)), "|", dirname("/a/b" . f($k), 2), "|", dirname(f($k), 1), "|";
    echo pathinfo(f($k), PATHINFO_BASENAME), "|", pathinfo(f($k))["dirname"], "|";
    $dynamic = pathinfo(f($k), $k === 1 ? PATHINFO_ALL : PATHINFO_DIRNAME);
    clobber();
    echo is_array($dynamic) ? count($dynamic) : $dynamic, "|";
    $base = basename(f($k));
    clobber();
    echo $base, "\n";
}
for ($i = 0; $i < 3; $i++) { run($i); }
"#,
        "x | f0|/a| f0|x | f0| f0|x \nx | f1|/a| f1|x | f1|3|x \nx | f2|/a| f2|x | f2| f2|x \n",
    );
}

/// A view of a view, or one handed to a call that returns it, keeps its bytes until it is read.
///
/// The `(string)` forms printed freed bytes: the cast copy was released with the first view.
#[test]
fn test_chained_and_forwarded_views_stay_readable() {
    assert_clean(
        r#"
function run(int $k): void {
    echo "[", rtrim(ltrim((string)f($k))), "]", clobber(), "[", keep(trim((string)f($k))), "]";
    echo "[", rtrim(ltrim(f($k))), "][", keep(trim(f($k))), "][", substr(trim(f($k)), 1), "]";
    $chained = basename(trim((string)f($k)));
    $forwarded = keep(ltrim((string)f($k)));
    clobber();
    echo "[", $chained, "][", $forwarded, "]\n";
}
for ($i = 0; $i < 2; $i++) { run($i); }
"#,
        "[f0/x]##################[f0/x][f0/x][f0/x][0/x][x][f0/x ]\n\
         [f1/x]##################[f1/x][f1/x][f1/x][1/x][x][f1/x ]\n",
    );
}

/// Views of locals, properties, elements and literals never release the storage they borrow.
#[test]
fn test_views_of_borrowed_storage_leave_it_intact() {
    assert_clean(
        r#"
class Holder { public string $text = ""; }
function run(int $k): void {
    $holder = new Holder();
    $holder->text = f($k);
    $local = f($k);
    $list = [f($k), f($k)];
    echo trim($holder->text), "|", trim($local), "|", trim($list[1]), "|", trim(" lit "), "|", trim($local[1]), "|";
    clobber();
    echo $holder->text, "|", $local, "|", $list[1], "|";
    $local = trim($local);
    $holder->text = basename($holder->text);
    clobber();
    echo $local, "|", $holder->text, "\n";
}
for ($i = 0; $i < 2; $i++) { run($i); }
"#,
        "f0/x|f0/x|f0/x|lit|f| f0/x | f0/x | f0/x |f0/x|x \n\
         f1/x|f1/x|f1/x|lit|f| f1/x | f1/x | f1/x |f1/x|x \n",
    );
}

/// `substr_replace()`, `wordwrap()` and `realpath()` build separate results, so owned operands
/// are released even when the bytes do not change. Large results own a heap block of their own.
#[test]
fn test_independent_string_results_release_returned_sources() {
    assert_clean(
        r#"
function run(int $k): void {
    $same = substr_replace(f($k), "", 0, 0);
    $wrapped = wordwrap(f($k), 80, keep("\n"));
    clobber();
    echo $same, "|", $wrapped, "|", substr_replace(f($k), keep("Q"), 1, 1), "|";
    echo strlen(substr_replace(big($k), "x", 0, 0)), "|", strlen(wordwrap(big($k), 1000000)), "|";
    echo realpath(keep("/")), "|", realpath(f($k)) === false ? "none" : "found", "\n";
}
for ($i = 0; $i < 2; $i++) { run($i); }
"#,
        " f0/x | f0/x | Q0/x |120001|120000|/|none\n f1/x | f1/x | Q1/x |120004|120003|/|none\n",
    );
}
