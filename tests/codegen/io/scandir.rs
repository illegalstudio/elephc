//! Purpose:
//! End-to-end tests of `scandir()`: the sorting orders, the context, the diagnostics, and user
//! stream wrappers, each compiled and inside `eval()`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness (mounted by `tests/codegen/io.rs`).
//!
//! Key details:
//! - Every expectation is the output of PHP 8.5.10, except that compiled code answers an empty
//!   array where PHP answers `false` for a directory that does not open.
//! - The `LC_COLLATE` order is not tested, because the CI images hold no other locale.

use super::*;

/// Runs `source` under the heap checker, requires success and no leak, and returns its output.
fn run_clean(source: &str) -> String {
    let output = compile_and_run_with_heap_debug(source);
    assert!(output.success, "{}", output.stderr);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
    output.stdout
}

/// Wraps `body` in a program that runs it through `eval()`.
fn inside_eval(body: &str) -> String {
    format!("<?php\neval(<<<'CODE'\n{body}CODE);\n")
}

/// Every order, both spellings of the arguments, and the refused ones.
const ORDERS: &str = r###"mkdir("sdir");
mkdir("sdir/sub");
foreach (["b", "a", "C", "10", "9", "é", ".h"] as $n) { touch("sdir/$n"); }
function show(array $r): void { echo implode("|", $r), "\n"; }
function refused(callable $call): void { try { $call(); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; } }
show(scandir("sdir"));
show(ScanDir("sdir", SCANDIR_SORT_ASCENDING));
show(scandir("sdir", SCANDIR_SORT_DESCENDING));
show(scandir("sdir", 3));
show(scandir("sdir", -1));
$own = scandir("sdir", SCANDIR_SORT_NONE);
echo count($own), count(array_diff(scandir("sdir"), $own)), "\n";
show(scandir(sorting_order: SCANDIR_SORT_DESCENDING, directory: "sdir/sub"));
show(scandir("sdir/sub", 0, null));
show(scandir("sdir/sub", context: stream_context_create()));
show(array_diff(scandir("sdir/sub"), [".", ".."]));
refused(function () { scandir(""); });
refused(function () { scandir("sdir/sub", 0, json_decode("5")); });
refused(function () { scandir("", 0, json_decode("5")); });
$file = fopen("sdir/a", "r");
refused(function () use ($file) { scandir("sdir/sub", 0, $file); });
refused(function () use ($file) { scandir("", 0, $file); });
fclose($file);
refused(function () use ($file) { scandir("sdir/sub", 0, $file); });
"###;

/// What [`ORDERS`] prints.
const ORDERS_EXPECTED: &str = ".|..|.h|10|9|C|a|b|sub|é\n\
.|..|.h|10|9|C|a|b|sub|é\n\
é|sub|b|a|C|9|10|.h|..|.\n\
é|sub|b|a|C|9|10|.h|..|.\n\
é|sub|b|a|C|9|10|.h|..|.\n\
100\n\
..|.\n\
.|..\n\
.|..\n\
\n\
ValueError: scandir(): Argument #1 ($directory) must not be empty\n\
TypeError: scandir(): Argument #3 ($context) must be of type resource or null, int given\n\
TypeError: scandir(): Argument #3 ($context) must be of type resource or null, int given\n\
TypeError: scandir(): supplied resource is not a valid Stream-Context resource\n\
ValueError: scandir(): Argument #1 ($directory) must not be empty\n\
TypeError: scandir(): supplied resource is not a valid Stream-Context resource\n";

/// Verifies the orders and the arguments in compiled code.
#[test]
fn test_scandir_orders() {
    assert_eq!(run_clean(&format!("<?php\n{ORDERS}")), ORDERS_EXPECTED);
}

/// Verifies the orders and the arguments inside `eval()`.
#[test]
fn test_scandir_orders_inside_eval() {
    let output = compile_and_run_capture(&inside_eval(ORDERS));
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, ORDERS_EXPECTED);
}

/// A wrapper that lists four names, and one whose `dir_readdir()` throws more often than there
/// are wrapper handles.
const WRAPPERS: &str = r###"class Listed {
    public $context;
    private $i = 0;
    public function dir_opendir($path, $options) { return true; }
    public function dir_readdir() { $l = ["z", "y", "10", "x"]; return $l[$this->i++] ?? false; }
    public function dir_closedir() { echo "closed "; return true; }
}
class Broken {
    public $context;
    private $i = 0;
    public function dir_opendir($path, $options) { return true; }
    public function dir_readdir() { if ($this->i++ === 1) { throw new Exception("stop"); } return "z"; }
    public function dir_closedir() { echo "closed "; return true; }
}
stream_wrapper_register("listed", "Listed");
stream_wrapper_register("broken", "Broken");
echo implode("|", scandir("listed://a")), "\n";
echo implode("|", scandir("listed://a", 1)), "\n";
echo implode("|", scandir("listed://a", 2)), "\n";
for ($i = 0; $i < 300; $i++) {
    try { scandir("broken://a"); } catch (Exception $e) { if ($i === 299) { echo $e->getMessage(), "\n"; } }
}
"###;

/// What [`WRAPPERS`] prints. PHP does not close a directory whose reading threw.
const WRAPPERS_EXPECTED: &str = "closed 10|x|y|z\n\
closed z|y|x|10\n\
closed z|y|10|x\n\
stop\n";

/// Verifies user stream wrappers in compiled code.
#[test]
fn test_scandir_user_wrappers() {
    let output = compile_and_run_capture(&format!("<?php\n{WRAPPERS}"));
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, WRAPPERS_EXPECTED);
}

/// Verifies user stream wrappers inside `eval()`.
#[test]
fn test_scandir_user_wrappers_inside_eval() {
    let output = compile_and_run_capture(&inside_eval(WRAPPERS));
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, WRAPPERS_EXPECTED);
}

/// Arguments whose types are only known at run time, and a warning handler that changes `errno`.
const BINDINGS: &str = r###"class Path { public function __construct(private string $text) {} public function __toString(): string { echo "cast\n"; return $this->text; } }
function bind(mixed $directory, mixed $order = 0, mixed $context = null): void {
    try { echo count(scandir($directory, $order, $context)) > 1 ? "listed\n" : "empty\n"; }
    catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
touch("plain");
bind(new Path("."));
bind(new Path("."), 0, json_decode("5"));
bind(new Path("a\0b"));
bind(new Path("a\0b"), json_decode("[]"), 5);
bind(new Path(""));
bind(new Path(""), json_decode("[]"));
bind(json_decode("[]"));
bind(new stdClass());
bind(".", json_decode("[]"));
bind(".", json_decode("[]"), json_decode("5"));
bind(".", "1");
bind(".", "x", 5);
bind(".", 1.0);
bind(".", true);
bind(".", new Path("1"));
set_error_handler(function ($n, $m) { echo "[$n] $m\n"; return true; });
bind(".", null);
bind(".", 1.5);
bind(null);
restore_error_handler();
set_error_handler(function ($n, $m) { echo "[$n] $m\n"; @opendir("plain"); return true; });
scandir("missing");
restore_error_handler();
"###;

/// What [`BINDINGS`] prints.
const BINDINGS_EXPECTED: &str = "cast\n\
listed\n\
cast\n\
TypeError: scandir(): Argument #3 ($context) must be of type resource or null, int given\n\
cast\n\
ValueError: scandir(): Argument #1 ($directory) must not contain any null bytes\n\
cast\n\
ValueError: scandir(): Argument #1 ($directory) must not contain any null bytes\n\
cast\n\
ValueError: scandir(): Argument #1 ($directory) must not be empty\n\
cast\n\
TypeError: scandir(): Argument #2 ($sorting_order) must be of type int, array given\n\
TypeError: scandir(): Argument #1 ($directory) must be of type string, array given\n\
TypeError: scandir(): Argument #1 ($directory) must be of type string, stdClass given\n\
TypeError: scandir(): Argument #2 ($sorting_order) must be of type int, array given\n\
TypeError: scandir(): Argument #2 ($sorting_order) must be of type int, array given\n\
listed\n\
TypeError: scandir(): Argument #2 ($sorting_order) must be of type int, string given\n\
listed\n\
listed\n\
TypeError: scandir(): Argument #2 ($sorting_order) must be of type int, Path given\n\
[8192] scandir(): Passing null to parameter #2 ($sorting_order) of type int is deprecated\n\
listed\n\
[8192] Implicit conversion from float 1.5 to int loses precision\n\
listed\n\
[8192] scandir(): Passing null to parameter #1 ($directory) of type string is deprecated\n\
ValueError: scandir(): Argument #1 ($directory) must not be empty\n\
[2] scandir(missing): Failed to open directory: No such file or directory\n\
[2] scandir(): (errno 20): Not a directory\n";

/// Verifies that `scandir()` binds its arguments left to right by PHP's rules, before its own
/// checks, and that the second warning reads `errno` after the first one's handler ran.
#[test]
fn test_scandir_binds_its_arguments_like_php() {
    assert_eq!(run_clean(&format!("<?php\n{BINDINGS}")), BINDINGS_EXPECTED);
}

/// Verifies the same inside `eval()`.
#[test]
fn test_scandir_binds_its_arguments_like_php_inside_eval() {
    assert_eq!(compile_and_run(&inside_eval(BINDINGS)), BINDINGS_EXPECTED);
}

/// Verifies that only a string and an int bind under `strict_types=1`.
#[test]
fn test_scandir_binds_strictly() {
    let out = compile_and_run(
        r#"<?php
declare(strict_types=1);
function bind(mixed $directory, mixed $order = 0): void {
    try { echo count(scandir($directory, $order)) > 1 ? "listed\n" : "empty\n"; }
    catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
bind(".");
bind(".", "1");
bind(".", 1.0);
bind(5);
bind(null);
"#,
    );
    assert_eq!(
        out,
        "listed\n\
scandir(): Argument #2 ($sorting_order) must be of type int, string given\n\
scandir(): Argument #2 ($sorting_order) must be of type int, float given\n\
scandir(): Argument #1 ($directory) must be of type string, int given\n\
scandir(): Argument #1 ($directory) must be of type string, null given\n"
    );
}

/// Verifies both warnings and the empty array of a directory that does not open, and that a
/// handler may throw from the first one.
#[test]
fn test_scandir_that_does_not_open() {
    let out = compile_and_run(
        r#"<?php
touch("plain");
set_error_handler(function ($n, $m) { echo "[$n] $m\n"; return true; });
echo count(scandir("missing")), "\n";
echo count(scandir("plain", 1)), "\n";
restore_error_handler();
set_error_handler(function ($n, $m) { throw new Exception($m); });
try { scandir("missing"); } catch (Exception $e) { echo $e->getMessage(); }
"#,
    );
    assert_eq!(
        out,
        "[2] scandir(missing): Failed to open directory: No such file or directory\n\
[2] scandir(): (errno 2): No such file or directory\n\
0\n\
[2] scandir(plain): Failed to open directory: Not a directory\n\
[2] scandir(): (errno 20): Not a directory\n\
0\n\
scandir(missing): Failed to open directory: No such file or directory"
    );
}

/// Verifies both warnings and the `false` of the same inside `eval()`, and that listing leaves
/// nothing behind there.
#[test]
fn test_scandir_inside_eval_answers_false_and_leaves_nothing() {
    let output = compile_and_run_with_heap_debug(&inside_eval(
        r#"echo implode("|", scandir(".", 1)), "\n";
var_dump(scandir("missing"));
"#,
    ));
    assert!(output.success, "{}", output.stderr);
    assert!(output.stdout.contains("..|."), "{}", output.stdout);
    assert!(output.stdout.ends_with("bool(false)\n"), "{}", output.stdout);
    let shown = format!("{}{}", output.stdout, output.stderr);
    for warning in [
        "scandir(missing): Failed to open directory: No such file or directory",
        "scandir(): (errno 2): No such file or directory",
    ] {
        assert!(shown.contains(warning), "{shown}");
    }
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Verifies the callable forms, and that the directory iterators stay silent for a directory
/// they cannot read.
#[test]
fn test_scandir_callables_and_iterators() {
    let out = compile_and_run(
        r#"<?php
mkdir("sdir");
touch("sdir/a");
$list = scandir(...);
echo implode("|", $list("sdir", 1)), implode("|", call_user_func("scandir", "sdir")), "\n";
$names = [];
foreach (new DirectoryIterator("sdir") as $file) { $names[] = $file->getFilename(); }
sort($names);
echo implode("|", $names), "\n";
foreach (new DirectoryIterator("missing") as $file) { echo "never"; }
"#,
    );
    assert_eq!(out, "a|..|..|..|a\n.|..|a\n");
}
