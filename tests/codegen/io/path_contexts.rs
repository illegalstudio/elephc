//! Purpose:
//! End-to-end tests of the `$context` of `copy()`, `mkdir()`, `rename()`, `rmdir()` and
//! `unlink()`, compiled and inside `eval()`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness (mounted by `tests/codegen/io.rs`).
//!
//! Key details:
//! - Every expectation is the output of PHP 8.5.10.
//! - A value that is no resource is refused before the operation. A resource of another kind is
//!   refused after it, so the file is gone although the call threw. A user wrapper is not called.

use super::*;

/// Accepted contexts, both refusals of each function, a closed resource, named arguments, and
/// the callable forms.
const CONTEXTS: &str = r###"function refused(callable $call): void { try { var_dump($call()); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; } }
$c = stream_context_create();
var_dump(mkdir("pc", 0700, false, $c), file_put_contents("pc/a", "x"), copy("pc/a", "pc/b", $c), rename("pc/b", "pc/c", $c), unlink("pc/c", $c));
var_dump(mkdir("pc/d/e", 0755, true, null), rmdir("pc/d/e", $c), rmdir("pc/d", null), copy("pc/a", "pc/b", null), rename("pc/b", "pc/c", null), unlink("pc/c", null));
var_dump(MKDIR(directory: "pc/n", context: $c), \rmdir(context: $c, directory: "pc/n"));
$five = json_decode("5");
refused(function () use ($five) { return unlink("pc/a", $five); });
refused(function () use ($five) { return copy("pc/a", "pc/b", $five); });
refused(function () use ($five) { return rename("pc/a", "pc/b", $five); });
refused(function () use ($five) { return mkdir("pc/m", 0777, false, $five); });
refused(function () use ($five) { return rmdir("pc", $five); });
var_dump(scandir("pc", 1)[0]);
$file = fopen("pc/a", "r");
refused(function () use ($file) { return copy("pc/a", "pc/b", $file); });
refused(function () use ($file) { return rename("pc/b", "pc/r", $file); });
refused(function () use ($file) { return mkdir("pc/m", 0777, false, $file); });
echo implode("|", scandir("pc")), "\n";
refused(function () use ($file) { return rmdir("pc/m", $file); });
refused(function () use ($file) { return unlink("pc/r", $file); });
fclose($file);
refused(function () use ($file) { return unlink("pc/a", $file); });
echo implode("|", scandir("pc")), "\n";
$remove = rmdir(...); var_dump($remove("pc", $c), call_user_func("mkdir", "pc"), call_user_func_array("rmdir", ["pc", null]));
"###;

/// What [`CONTEXTS`] prints.
const CONTEXTS_EXPECTED: &str = "bool(true)\n\
int(1)\n\
bool(true)\n\
bool(true)\n\
bool(true)\n\
bool(true)\n\
bool(true)\n\
bool(true)\n\
bool(true)\n\
bool(true)\n\
bool(true)\n\
bool(true)\n\
bool(true)\n\
TypeError: unlink(): Argument #2 ($context) must be of type resource or null, int given\n\
TypeError: copy(): Argument #3 ($context) must be of type resource or null, int given\n\
TypeError: rename(): Argument #3 ($context) must be of type resource or null, int given\n\
TypeError: mkdir(): Argument #4 ($context) must be of type resource or null, int given\n\
TypeError: rmdir(): Argument #2 ($context) must be of type resource or null, int given\n\
string(1) \"a\"\n\
TypeError: copy(): supplied resource is not a valid Stream-Context resource\n\
TypeError: rename(): supplied resource is not a valid Stream-Context resource\n\
TypeError: mkdir(): supplied resource is not a valid Stream-Context resource\n\
.|..|a|m|r\n\
TypeError: rmdir(): supplied resource is not a valid Stream-Context resource\n\
TypeError: unlink(): supplied resource is not a valid Stream-Context resource\n\
TypeError: unlink(): supplied resource is not a valid Stream-Context resource\n\
.|..\n\
bool(true)\n\
bool(true)\n\
bool(true)\n";

/// Verifies the contexts in compiled code.
#[test]
fn test_path_builtins_context() {
    assert_eq!(compile_and_run(&format!("<?php\n{CONTEXTS}")), CONTEXTS_EXPECTED);
}

/// Verifies the contexts inside `eval()`, where nothing may stay allocated.
#[test]
fn test_path_builtins_context_inside_eval() {
    let output = compile_and_run_with_heap_debug(&format!("<?php\neval(<<<'CODE'\n{CONTEXTS}CODE);\n"));
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, CONTEXTS_EXPECTED);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Verifies that both refusals release paths built at run time, and the result of an operation
/// that ran before the second one. `copy()` is left out: it leaks what it reads (#3426).
#[test]
fn test_path_builtins_context_refusals_leave_nothing() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
$five = json_decode("5");
foreach ([$five, STDIN] as $context) {
    $n = 0;
    try { mkdir("d" . $argc, 0777, false, $context); } catch (TypeError $e) { $n++; }
    try { rename("d" . $argc, "e" . $argc, $context); } catch (TypeError $e) { $n++; }
    try { rmdir("e" . $argc, $context); } catch (TypeError $e) { $n++; }
    try { unlink("f" . $argc, $context); } catch (TypeError $e) { $n++; }
    echo $n;
}
"#,
    );
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "44");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Verifies that a user stream wrapper still receives the operation when a context is passed.
#[test]
fn test_path_builtins_context_with_a_user_wrapper() {
    let out = compile_and_run(
        r#"<?php
class Logged {
    public $context;
    public function unlink(string $path) { echo "unlink $path\n"; return true; }
    public function rename(string $from, string $to) { echo "rename $from $to\n"; return true; }
    public function mkdir(string $path, int $mode, int $options) { echo "mkdir $path $mode $options\n"; return true; }
    public function rmdir(string $path, int $options) { echo "rmdir $path\n"; return false; }
}
stream_wrapper_register("logged", "Logged");
$context = stream_context_create();
var_dump(unlink("logged://a", $context));
var_dump(rename("logged://a", "logged://b", $context));
var_dump(mkdir("logged://a", 0700, true, $context));
var_dump(rmdir("logged://a", $context));
"#,
    );
    assert_eq!(
        out,
        "unlink logged://a\nbool(true)\nrename logged://a logged://b\nbool(true)\n\
mkdir logged://a 448 9\nbool(true)\nrmdir logged://a\nbool(false)\n"
    );
}

/// A resource that is no stream context, passed for a path of a user stream wrapper.
const REFUSED_WRAPPER: &str = r###"class Refused {
    public $context;
    public function unlink(string $path): bool { echo "called\n"; return true; }
    public function rename(string $from, string $to): bool { echo "called\n"; return true; }
    public function mkdir(string $path, int $mode, int $options): bool { echo "called\n"; return true; }
    public function rmdir(string $path, int $options): bool { echo "called\n"; return true; }
}
stream_wrapper_register("refused", "Refused");
touch("plain");
$file = fopen("plain", "r");
function refused(callable $call): void { try { var_dump($call()); } catch (Error $e) { echo $e->getMessage(), "\n"; } }
refused(function () use ($file) { return unlink("refused://a", $file); });
refused(function () use ($file) { return rename("refused://a", "refused://b", $file); });
refused(function () use ($file) { return mkdir("refused://a", 0700, true, $file); });
refused(function () use ($file) { return rmdir("refused://a", $file); });
refused(function () { return unlink("refused://a", null); });
refused(function () { return mkdir("refused://a", context: null); });
"###;

/// What [`REFUSED_WRAPPER`] prints: the wrapper is called only without the refused resource.
const REFUSED_WRAPPER_EXPECTED: &str = "unlink(): supplied resource is not a valid Stream-Context resource\n\
rename(): supplied resource is not a valid Stream-Context resource\n\
mkdir(): supplied resource is not a valid Stream-Context resource\n\
rmdir(): supplied resource is not a valid Stream-Context resource\n\
called\n\
bool(true)\n\
called\n\
bool(true)\n";

/// Verifies that a user wrapper is not called when its context is refused, unlike the native
/// operations.
#[test]
fn test_path_builtins_context_refused_before_a_user_wrapper() {
    assert_eq!(compile_and_run(&format!("<?php\n{REFUSED_WRAPPER}")), REFUSED_WRAPPER_EXPECTED);
}

/// Verifies the same inside `eval()`.
#[test]
fn test_path_builtins_context_refused_before_a_user_wrapper_inside_eval() {
    let out = compile_and_run(&format!("<?php\neval(<<<'CODE'\n{REFUSED_WRAPPER}CODE);\n"));
    assert_eq!(out, REFUSED_WRAPPER_EXPECTED);
}
