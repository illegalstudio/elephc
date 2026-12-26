//! Purpose:
//! End-to-end tests for the process streams and the streams interpreted code shares with the program.
//!
//! Called from:
//! - `cargo test --test codegen_tests_eval` through Rust's test harness.
//!
//! Key details:
//! - Every fragment depends on `$argc`, so the interpreter runs it instead of the compiler.
//! - Cases follow php-src: `php_fd_wrapper_01` and `php_fd_wrapper_02`.

use super::eval_fragment_programs::*;
use crate::support::*;

/// `STDIN`, `STDOUT`, `STDERR`, every `php://` name of them, and a stream opened by compiled code.
#[test]
fn test_eval_uses_the_process_streams() {
    let out = evaluated_with_input(r##"fwrite(STDOUT, "constant\n");
$f = fopen("php://stdout", "w");
var_dump(fwrite($f, "opened\n"), fclose($f));
$f = fopen("php://fd/1", "wb");
fwrite($f, "hi!\n");
$f = fopen("php://fd/1", "rkkk");
fwrite($f, "mode is ignored\n");
$f = fopen("PHP://output", "w");
fwrite($f, "output\n");
ob_start();
fwrite($f, "buffered");
fwrite(STDOUT, "direct\n");
echo strtoupper(ob_get_clean()), "\n";
var_dump(is_resource(STDIN), feof(STDIN), get_resource_type(STDERR), stream_get_meta_data(STDOUT)["mode"]);
var_dump(fgets(STDIN), fgets(STDIN), stream_get_contents(STDIN));
fwrite($shared, "from eval\n");
fflush($shared);
rewind($shared);
var_dump(fgets($shared), ftell($shared));
$opened = fopen("php://temp", "w+");
fwrite($opened, "stays in eval");
rewind($opened);
echo fread($opened, 5), "\n";
fclose($shared);
try {
    fwrite($shared, "x");
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
"##, "one\ntwo\nthree\n");
    assert_eq!(out, r##"constant
opened
int(7)
bool(true)
hi!
mode is ignored
output
direct
BUFFERED
bool(true)
bool(false)
string(6) "stream"
string(2) "wb"
string(4) "one
"
string(4) "two
"
string(6) "three
"
string(10) "from eval
"
int(10)
stays
fwrite(): supplied resource is not a valid stream resource
"##);
}

/// Text written to standard error stays out of the program's output, whichever name opened it.
#[test]
fn test_eval_writes_to_standard_error() {
    let output = compile_and_run_capture(&program(r#"
var_dump(fwrite(STDERR, "constant\n"));
$error = fopen("php://stderr", "w");
var_dump(fwrite($error, "opened\n"), fclose($error));
file_put_contents("php://stderr", "whole\n");
var_dump(fputs(STDERR, "last\n"));
"#));
    assert!(output.success, "{}{}", output.stdout, output.stderr);
    assert_eq!(output.stdout, "int(9)\nint(7)\nbool(true)\nint(5)\n");
    assert_eq!(output.stderr, "constant\nopened\nwhole\nlast\n");
}

/// A size lookup refuses a process stream and leaves its bytes; a bounded read takes only its window.
#[test]
fn test_eval_process_stream_sizes_and_bounded_reads() {
    let out = evaluated_with_input(r##"var_dump(filesize("php://stdin"));
var_dump(file_get_contents("php://stdin", false, null, 0, 3));
var_dump(@file_get_contents("php://stdin", false, null, 2, 3));
var_dump(fread(fopen("PHP://FD/0", "r"), 10));
"##, "one two");
    // The harness's error handler reports even a warning silenced with `@`, as PHP does.
    assert_eq!(out, r##"bool(false)
string(3) "one"
file_get_contents(): Stream does not support seeking @ MAIN(17) : eval()'d code:3
file_get_contents(): Failed to seek to position 2 in the stream @ MAIN(17) : eval()'d code:3
bool(false)
string(4) " two"
"##);
}
