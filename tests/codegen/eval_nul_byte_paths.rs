//! Purpose:
//! Verifies that code run through `eval()` refuses a NUL byte in path and command arguments the
//! way php does, instead of truncating the name or answering `false` where php throws.
//!
//! Called from:
//! - The codegen integration test harness (`tests/codegen_tests_eval.rs`).
//!
//! Key details:
//! - Expected output is the real output of `php` 8.5 for the same program.
//! - The eval source is chosen at run time (`$argc > 0 ? ... : ''`) so the Magician interpreter,
//!   not the ahead-of-time compiler, executes it.
//! - The fragment sticks to constructs the interpreter supports today (closures with `use`
//!   rather than arrow functions, `echo` rather than `var_export`).
//! - The NUL policy (which argument, throw or `false`) is one table in the neutral builtin
//!   contract; the interpreter applies it centrally before any builtin implementation runs.

use crate::support::*;

/// Runs the same builtins as the ahead-of-time suite, from an interpreted fragment.
const EVAL_NUL_PHP: &str = r#"<?php
file_put_contents("real.txt", "data");
$source = $argc > 0 ? '
$z = chr(0);
$bad = "real.txt" . $z . ".png";
$name = "created" . $z . ".safe";
function probe(string $label, callable $call): void {
    try {
        $r = $call();
        echo $label, ": returned ", $r === false ? "false" : gettype($r), "\n";
    } catch (ValueError $e) {
        echo $label, ": ValueError: ", $e->getMessage(), "\n";
    }
}
probe("file_get_contents", function () use ($bad) { return file_get_contents($bad); });
probe("file_put_contents", function () use ($name) { return file_put_contents($name, "x"); });
probe("fopen", function () use ($bad) { return fopen($bad, "r"); });
probe("unlink", function () use ($bad) { return unlink($bad); });
probe("mkdir", function () use ($name) { return mkdir($name); });
probe("rename second", function () use ($name) { return rename("real.txt", $name); });
probe("rename first", function () use ($bad) { return rename($bad, "other.txt"); });
probe("copy", function () use ($name) { return copy("real.txt", $name); });
probe("realpath", function () use ($bad) { return realpath($bad); });
probe("scandir", function () use ($bad) { return scandir($bad); });
probe("glob", function () use ($bad) { return glob($bad); });
probe("file", function () use ($bad) { return file($bad); });
probe("readfile", function () use ($bad) { return readfile($bad); });
probe("file_exists", function () use ($bad) { return file_exists($bad); });
probe("is_file", function () use ($bad) { return is_file($bad); });
probe("is_dir", function () use ($bad) { return is_dir($bad); });
probe("is_readable", function () use ($bad) { return is_readable($bad); });
probe("filesize", function () use ($bad) { return @filesize($bad); });
probe("filemtime", function () use ($bad) { return @filemtime($bad); });
probe("stat", function () use ($bad) { return @stat($bad); });
probe("lstat", function () use ($bad) { return @lstat($bad); });
probe("filetype", function () use ($bad) { return @filetype($bad); });
probe("call_user_func", function () use ($bad) { return call_user_func("file_get_contents", $bad); });
probe("call_user_func is_file", function () use ($bad) { return call_user_func("is_file", $bad); });
probe("string callable", function () use ($bad) { $f = "file_get_contents"; return $f($bad); });
probe("plain is_file", function () { return is_file("real.txt"); });
echo "plain read: ", file_get_contents("real.txt"), "\n";
echo "created: ", file_exists("created") ? "yes" : "no", "\n";
echo "real still there: ", is_file("real.txt") ? "yes" : "no", "\n";
' : '';
eval($source);
"#;

/// Reference output of [`EVAL_NUL_PHP`] under php 8.5.
const EVAL_NUL_EXPECTED: &str = "\
file_get_contents: ValueError: file_get_contents(): Argument #1 ($filename) must not contain any null bytes
file_put_contents: ValueError: file_put_contents(): Argument #1 ($filename) must not contain any null bytes
fopen: ValueError: fopen(): Argument #1 ($filename) must not contain any null bytes
unlink: ValueError: unlink(): Argument #1 ($filename) must not contain any null bytes
mkdir: ValueError: mkdir(): Argument #1 ($directory) must not contain any null bytes
rename second: ValueError: rename(): Argument #2 ($to) must not contain any null bytes
rename first: ValueError: rename(): Argument #1 ($from) must not contain any null bytes
copy: ValueError: copy(): Argument #2 ($to) must not contain any null bytes
realpath: ValueError: realpath(): Argument #1 ($path) must not contain any null bytes
scandir: ValueError: scandir(): Argument #1 ($directory) must not contain any null bytes
glob: ValueError: glob(): Argument #1 ($pattern) must not contain any null bytes
file: ValueError: file(): Argument #1 ($filename) must not contain any null bytes
readfile: ValueError: readfile(): Argument #1 ($filename) must not contain any null bytes
file_exists: returned false
is_file: returned false
is_dir: returned false
is_readable: returned false
filesize: returned false
filemtime: returned false
stat: returned false
lstat: returned false
filetype: returned false
call_user_func: ValueError: file_get_contents(): Argument #1 ($filename) must not contain any null bytes
call_user_func is_file: returned false
string callable: ValueError: file_get_contents(): Argument #1 ($filename) must not contain any null bytes
plain is_file: returned boolean
plain read: data
created: no
real still there: yes
";

/// Interpreted code throws php's `ValueError` or answers `false` per builtin, never truncating.
#[test]
fn test_eval_nul_byte_paths_throw_or_answer_false_like_php() {
    assert_eq!(compile_and_run(EVAL_NUL_PHP), EVAL_NUL_EXPECTED);
}
