//! Purpose:
//! End-to-end coverage of php's null-byte-injection refusal for filesystem and process builtins:
//! a path or command holding a NUL byte must never reach libc truncated.
//!
//! Called from:
//! - `cargo test` through Rust's test harness (mounted by `tests/codegen/io.rs`).
//!
//! Key details:
//! - Expected output is the real output of `php` 8.5 for the same program (the throwing family's
//!   `ValueError` texts, the `false` family, first-class callables, `call_user_func` and string
//!   callables), so a divergence is a defect here rather than a stale expectation.
//! - Paths are built with `chr(0)` so constant folding cannot hollow the runtime check; one test
//!   spells the NUL as a literal `"\0"` in the source instead.
//! - The `real.txt` file stands for the file an `. ".png"`-style suffix check is meant to protect:
//!   it exists, and the truncated name would have reached it.

use super::*;

/// The `ValueError` family: message text, argument number and parameter name per function.
const THROW_FAMILY_PHP: &str = r#"<?php
$z = chr(0);
file_put_contents("real.txt", "data");
$bad = "real.txt" . $z . ".png";
$name = "created" . $z . ".safe";
function probe(string $label, callable $call): void {
    try {
        $r = $call();
        echo $label, ": returned ", is_bool($r) ? var_export($r, true) : gettype($r), "\n";
    } catch (ValueError $e) {
        echo $label, ": ValueError: ", $e->getMessage(), "\n";
    }
}
probe('file_get_contents', fn() => file_get_contents($bad));
probe('file_put_contents', fn() => file_put_contents($name, "x"));
probe('fopen', fn() => fopen($bad, "r"));
probe('unlink', fn() => unlink($bad));
probe('mkdir', fn() => mkdir($name));
probe('rename second', fn() => rename("real.txt", $name));
probe('rename first', fn() => rename($bad, "other.txt"));
probe('copy', fn() => copy("real.txt", $name));
probe('chmod', fn() => chmod($bad, 0644));
probe('realpath', fn() => realpath($bad));
probe('scandir', fn() => scandir($bad));
probe('glob', fn() => glob($bad));
probe('exec', fn() => exec("echo hi" . $z . "x"));
probe('file_exists', fn() => file_exists($bad));
probe('is_file', fn() => is_file($bad));
probe('is_dir', fn() => is_dir($bad));
probe('filesize', fn() => @filesize($bad));
probe('stat', fn() => @stat($bad));
probe('plain is_file', fn() => is_file("real.txt"));
echo "plain read: ", file_get_contents("real.txt"), "\n";
echo "created: ", var_export(file_exists("created"), true), "\n";
echo "real still there: ", var_export(is_file("real.txt"), true), "\n";
"#;

/// Reference output of [`THROW_FAMILY_PHP`] under php 8.5.
const THROW_FAMILY_EXPECTED: &str = "\
file_get_contents: ValueError: file_get_contents(): Argument #1 ($filename) must not contain any null bytes
file_put_contents: ValueError: file_put_contents(): Argument #1 ($filename) must not contain any null bytes
fopen: ValueError: fopen(): Argument #1 ($filename) must not contain any null bytes
unlink: ValueError: unlink(): Argument #1 ($filename) must not contain any null bytes
mkdir: ValueError: mkdir(): Argument #1 ($directory) must not contain any null bytes
rename second: ValueError: rename(): Argument #2 ($to) must not contain any null bytes
rename first: ValueError: rename(): Argument #1 ($from) must not contain any null bytes
copy: ValueError: copy(): Argument #2 ($to) must not contain any null bytes
chmod: ValueError: chmod(): Argument #1 ($filename) must not contain any null bytes
realpath: ValueError: realpath(): Argument #1 ($path) must not contain any null bytes
scandir: ValueError: scandir(): Argument #1 ($directory) must not contain any null bytes
glob: ValueError: glob(): Argument #1 ($pattern) must not contain any null bytes
exec: ValueError: exec(): Argument #1 ($command) must not contain any null bytes
file_exists: returned false
is_file: returned false
is_dir: returned false
filesize: returned false
stat: returned false
plain is_file: returned true
plain read: data
created: false
real still there: true
";

/// Verifies the throwing and false families against php, and that nothing was created on disk.
#[test]
fn test_nul_byte_paths_throw_or_answer_false_like_php() {
    assert_eq!(compile_and_run(THROW_FAMILY_PHP), THROW_FAMILY_EXPECTED);
}

/// Verifies the refusal also applies through first-class callables, `call_user_func`, string
/// callables and `array_map`, and that the false family answers per element there.
#[test]
fn test_nul_byte_paths_are_refused_through_every_callable_route() {
    let out = compile_and_run(
        r#"<?php
file_put_contents("real.txt", "data");
$bad = "real.txt" . chr(0) . ".png";
$fcc = unlink(...);
try { $fcc($bad); echo "no throw\n"; } catch (ValueError $e) { echo "fcc: ", $e->getMessage(), "\n"; }
try { call_user_func('copy', "real.txt", $bad); echo "no throw\n"; } catch (ValueError $e) { echo "cuf: ", $e->getMessage(), "\n"; }
$fn = 'unlink';
try { $fn($bad); echo "no throw\n"; } catch (ValueError $e) { echo "string callable: ", $e->getMessage(), "\n"; }
try { array_map('mkdir', [$bad]); echo "no throw\n"; } catch (ValueError $e) { echo "array_map: ", $e->getMessage(), "\n"; }
$rn = rename(...);
try { $rn("real.txt", $bad); echo "no throw\n"; } catch (ValueError $e) { echo "rename fcc: ", $e->getMessage(), "\n"; }
echo json_encode(array_map('is_file', [$bad, "real.txt"])), "\n";
echo json_encode(array_map(is_dir(...), [$bad, "."])), "\n";
var_dump(call_user_func('file_exists', $bad));
echo "plain: ", var_export(call_user_func('is_file', "real.txt"), true), "\n";
"#,
    );
    assert_eq!(
        out,
        "\
fcc: unlink(): Argument #1 ($filename) must not contain any null bytes
cuf: copy(): Argument #2 ($to) must not contain any null bytes
string callable: unlink(): Argument #1 ($filename) must not contain any null bytes
array_map: mkdir(): Argument #1 ($directory) must not contain any null bytes
rename fcc: rename(): Argument #2 ($to) must not contain any null bytes
[false,true]
[false,true]
bool(false)
plain: true
"
    );
}

/// Verifies a literal `"\0"` in the source, a try block holding only the throwing call, and
/// non-string arguments (`int`, empty string) behave as in php.
#[test]
fn test_nul_byte_literal_only_call_in_try_and_non_string_arguments() {
    let out = compile_and_run(
        r#"<?php
file_put_contents("real.txt", "data");
try { file_get_contents("real.txt\0.png"); echo "no throw\n"; } catch (ValueError $e) { echo "literal: ", $e->getMessage(), "\n"; }
var_dump(is_file("real.txt\0.png"), is_file("real.txt"));
$bad = "real.txt" . chr(0) . "x";
try {
    file_put_contents($bad, "x");
} catch (ValueError $e) {
    echo "caught: ", $e->getMessage(), "\n";
}
var_dump(file_exists(123));
var_dump(is_file(""));
try { copy("real.txt", "copy.txt"); echo file_get_contents("copy.txt"), "\n"; copy($bad, "copy2.txt"); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
var_dump(file_exists("copy2.txt"));
"#,
    );
    assert_eq!(
        out,
        "\
literal: file_get_contents(): Argument #1 ($filename) must not contain any null bytes
bool(false)
bool(true)
caught: file_put_contents(): Argument #1 ($filename) must not contain any null bytes
bool(false)
bool(false)
data
copy(): Argument #1 ($from) must not contain any null bytes
bool(false)
"
    );
}

/// Verifies an uncaught refusal ends the program with php's fatal report and exit status 255.
#[test]
fn test_nul_byte_path_uncaught_value_error_is_fatal() {
    let output = compile_and_run_capture(
        r#"<?php
$bad = "real.txt" . chr(0) . ".png";
echo "before\n";
file_get_contents($bad);
echo "after\n";
"#,
    );
    assert!(!output.success, "expected a fatal exit");
    assert_eq!(output.status.code(), Some(255), "php exits 255 on an uncaught throwable");
    assert!(output.stdout.starts_with("before\n"), "got: {}", output.stdout);
    // The capture helper moves php's display diagnostics onto the diagnostic stream.
    assert!(
        output.stderr.contains(
            "Fatal error: Uncaught ValueError: file_get_contents(): Argument #1 ($filename) must not contain any null bytes"
        ),
        "got: {}",
        output.stderr
    );
    assert!(!output.stdout.contains("after"), "got: {}", output.stdout);
}

/// Verifies a command string with a NUL byte is refused before a shell is spawned.
#[test]
fn test_nul_byte_command_is_refused_before_spawning() {
    let out = compile_and_run(
        r#"<?php
$cmd = "touch spawned.txt" . chr(0) . "x";
try { exec($cmd); echo "exec: no throw\n"; } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
try { shell_exec($cmd); echo "shell_exec: no throw\n"; } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
try { system($cmd); echo "system: no throw\n"; } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
try { passthru($cmd); echo "passthru: no throw\n"; } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
try { popen($cmd, "r"); echo "popen: no throw\n"; } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
echo "spawned: ", var_export(file_exists("spawned.txt"), true), "\n";
"#,
    );
    assert_eq!(
        out,
        "\
exec(): Argument #1 ($command) must not contain any null bytes
shell_exec(): Argument #1 ($command) must not contain any null bytes
system(): Argument #1 ($command) must not contain any null bytes
passthru(): Argument #1 ($command) must not contain any null bytes
popen(): Argument #1 ($command) must not contain any null bytes
spawned: false
"
    );
}

/// Verifies a non-literal `zip://` path with a `$context` still compiles behind the NUL guard and
/// still throws php's `ValueError` when the path holds a NUL byte (output from php 8.5.10).
///
/// The guard wraps every non-literal path operand, so the `zip://` prefix proof that lets
/// `file_get_contents()` accept a context has to look through it.
#[test]
fn test_nul_guard_is_transparent_to_wrapper_prefix_context() {
    let out = compile_and_run(
        r#"<?php
$file = "/tmp/ctx" . chr(0) . "x.zip";
$ctx = stream_context_create(['zip' => ['password' => 'secret']]);
try { var_dump(file_get_contents('zip://' . $file . '#bar.txt', false, $ctx)); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
$missing = __DIR__ . '/missing.zip';
var_dump(@file_get_contents('zip://' . $missing . '#bar.txt', false, $ctx));
"#,
    );
    assert_eq!(
        out,
        "file_get_contents(): Argument #1 ($filename) must not contain any null bytes\nbool(false)\n"
    );
}
