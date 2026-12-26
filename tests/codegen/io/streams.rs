//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of I/O streams, including stdin constant, stdout constant, and stderr constant.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use super::*;

/// Verifies STDIN constant evaluates to the expected resource display string.
#[test]
fn test_stdin_constant() {
    let out = compile_and_run("<?php echo STDIN;");
    assert_eq!(out, "Resource id #1");
}

/// Verifies STDOUT constant evaluates to the expected resource display string.
#[test]
fn test_stdout_constant() {
    let out = compile_and_run("<?php echo STDOUT;");
    assert_eq!(out, "Resource id #2");
}

/// Verifies STDERR constant evaluates to the expected resource display string.
#[test]
fn test_stderr_constant() {
    let out = compile_and_run("<?php echo STDERR;");
    assert_eq!(out, "Resource id #3");
}

/// Verifies all three standard stream constants are typed as resources via gettype().
#[test]
fn test_standard_stream_constants_are_resources() {
    let out = compile_and_run(
        r#"<?php
echo gettype(STDIN) . "|";
echo gettype(STDOUT) . "|";
echo gettype(STDERR);
"#,
    );
    assert_eq!(out, "resource|resource|resource");
}

/// Verifies standard stream constants are resolved from the global scope inside a namespace block.
#[test]
fn test_standard_stream_constants_resolve_from_namespace() {
    let out = compile_and_run(
        r#"<?php
namespace App;
echo gettype(STDOUT) . "|";
echo STDOUT;
"#,
    );
    assert_eq!(out, "resource|Resource id #2");
}

/// Verifies fopen() returns a stream resource and that resource-to-string coercion produces the PHP display string.
#[test]
fn test_fopen_returns_stream_resource() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
$f = fopen("resource.txt", "w");
echo gettype($f) . "|";
echo $f;
fclose($f);
unlink("resource.txt");
"#,
    );
    assert!(out.starts_with("resource|Resource id #"), "unexpected output: {out}");
}

/// Exclusive read/write creation must refuse a second open without truncating the file.
#[test]
fn test_fopen_exclusive_creation_preserves_contents() {
    let out = compile_and_run(
        r#"<?php
$file = fopen("exclusive.txt", "x+");
fwrite($file, "original");
rewind($file);
echo fread($file, 8), "|";
fclose($file);
echo @fopen("exclusive.txt", "x") === false ? "refused" : "replaced";
echo "|", file_get_contents("exclusive.txt");
unlink("exclusive.txt");
"#,
    );
    assert_eq!(out, "original|refused|original");
}

/// A plus anywhere among the mode modifiers enables reading back the written bytes.
#[test]
fn test_fopen_binary_update_modes_round_trip() {
    let out = compile_and_run(
        r#"<?php
foreach (["xb+", "x+b", "xbe+", "wb+", "ab+"] as $mode) {
    $file = fopen("binary.txt", $mode);
    fwrite($file, "ok");
    rewind($file);
    echo $mode, "=", fread($file, 2), "|";
    fclose($file);
    unlink("binary.txt");
}
"#,
    );
    assert_eq!(out, "xb+=ok|x+b=ok|xbe+=ok|wb+=ok|ab+=ok|");
}

/// Check the O_CREAT and O_EXCL bits in the native open flags for each target.
#[test]
fn test_fopen_exclusive_creation_target_flags() {
    for (name, flags) in [
        ("linux-x86_64", "mov esi, 0xC1"),
        ("linux-aarch64", "mov x1, #0xC1"),
        ("macos-aarch64", "mov x1, #0xA01"),
        ("ios-arm64", "mov x1, #0xA01"),
        ("ios-sim-arm64", "mov x1, #0xA01"),
    ] {
        let runtime = elephc::codegen::generate_runtime(8_388_608, Target::parse(name).unwrap());
        let (_, exclusive) = runtime.split_once("__rt_fopen_check_x").expect("exclusive mode");
        let (body, _) = exclusive.split_once("__rt_fopen_do_open").expect("open path");
        assert!(body.contains(flags), "{name} missing {flags}");
    }
}

/// A dynamic PHAR open without the URL bridge must fail before acquiring fallback state.
#[test]
fn test_phar_dynamic_open_requires_the_url_bridge() {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let runtime = elephc::codegen::generate_runtime(8_388_608, Target::parse(name).unwrap());
        let (suffix, failure) = if name == "linux-x86_64" { ("_x86", "mov rax, -1") } else { ("", "mov x0, #-1") };
        let label = format!("__rt_phar_write_open_url_asm{suffix}:");
        let fallback = runtime.split_once(&label).unwrap().1.trim_start();
        assert!(fallback.starts_with(failure), "{name} must reject the open");
        assert!(!runtime.contains("_phar_write_url_"), "{name} still stores a URL");
    }
}

/// Both ARM64 helpers use an extra spill slot and must unwind the entire extended frame.
#[test]
fn test_arm64_realpath_failure_and_url_decode_restore_their_frames() {
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64"] {
        let runtime = elephc::codegen::generate_runtime(8_388_608, Target::parse(name).unwrap());
        for label in ["__rt_realpath_fail:", "__rt_urldecode_entry:"] {
            let body = runtime.split_once(label).unwrap().1.split_once("\n    ret").unwrap().0;
            assert!(body.contains("ldp x29, x30, [sp, #32]"), "{name} {label}");
            assert!(body.contains("add sp, sp, #48"), "{name} {label}");
        }
    }
}

/// Keeps an inferred resource return typed when storing it in an object property.
#[test]
fn test_inferred_resource_return_stores_in_property() {
    let out = compile_and_run(
        r#"<?php
class StreamHolder { public $stream; }
function openStream() {
    $stream = fopen('php://memory', 'w+');
    if (!is_resource($stream)) {
        throw new Exception('could not open stream');
    }
    return $stream;
}
$holder = new StreamHolder;
$holder->stream = openStream();
var_dump(is_resource($holder->stream));
echo get_resource_type($holder->stream), "\n";
var_dump(fclose($holder->stream));
"#,
    );
    assert_eq!(out, "bool(true)\nstream\nbool(true)\n");
}

/// Verifies fopen() returns false with a warning when opening a non-existent file for reading.
#[test]
fn test_fopen_missing_returns_false_and_warns() {
    let out = compile_and_run_capture(
        r#"<?php
$f = fopen("no_such_file.txt", "r");
echo $f === false ? "false" : "resource";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "false");
    assert!(
        out.stderr.contains("Warning: fopen()"),
        "expected fopen warning, got stderr={}",
        out.stderr
    );
}

/// Verifies @-suppression prevents the fopen() warning when opening a non-existent file.
#[test]
fn test_error_control_suppresses_fopen_missing_warning() {
    let out = compile_and_run_capture(
        r#"<?php
$f = @fopen("no_such_file.txt", "r");
echo gettype($f) . "|";
echo $f === false ? "false" : "resource";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "boolean|false");
    assert_eq!(out.stderr, "");
}

/// Verifies fopen() returns false for invalid or empty mode strings without emitting a warning.
#[test]
fn test_fopen_invalid_modes_return_false() {
    let out = compile_and_run_capture(
        r#"<?php
$bad = @fopen("bad_mode.txt", "z");
$empty = @fopen("empty_mode.txt", "");
echo ($bad === false ? "z" : "!");
echo ($empty === false ? "e" : "!");
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "ze");
    assert_eq!(out.stderr, "");
}

/// Verifies a stream resource passed through a mixed-type parameter preserves its resource type.
#[test]
fn test_mixed_file_handle_preserves_resource_type() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
function identity(mixed $value): mixed {
    return $value;
}
$f = fopen("mixed-resource.txt", "w");
$m = identity($f);
echo gettype($m) . "|";
echo $m;
fclose($f);
unlink("mixed-resource.txt");
"#,
    );
    assert!(out.starts_with("resource|Resource id #"), "unexpected output: {out}");
}

/// Verifies stream resources use PHP's resource display string ("Resource id #N") in string concatenation.
#[test]
fn test_resource_concatenation_uses_php_display_string() {
    let out = compile_and_run("<?php echo \"stream=\" . STDOUT;");
    assert_eq!(out, "stream=Resource id #2");
}

/// Verifies stream resources are truthy and not empty according to PHP semantics, not raw file descriptor zero.
/// STDIN is always truthy even though its underlying fd is 0; regression for raw descriptor-based truthiness.
#[test]
fn test_resource_truthiness_does_not_use_raw_descriptor_zero() {
    let out = compile_and_run(
        r#"<?php
echo (bool)STDIN ? "truthy" : "falsy";
echo "|";
echo empty(STDIN) ? "empty" : "not-empty";
"#,
    );
    assert_eq!(out, "truthy|not-empty");
}

/// Verifies var_dump() emits the correct resource shape: "resource(N) of type (stream)".
#[test]
fn test_var_dump_resource_uses_stream_shape() {
    let out = compile_and_run("<?php var_dump(STDOUT);");
    assert_eq!(out, "resource(2) of type (stream)\n");
}

/// Verifies a standard stream stored in a `mixed` array slot (an indexed or string-keyed
/// literal next to other values, or an append) keeps its resource tag instead of reading back
/// as the `int(0)` descriptor it wraps (#2887).
#[test]
fn test_standard_stream_in_mixed_array_slot_stays_a_resource() {
    let out = compile_and_run(
        r#"<?php
$c = [[STDIN, 0]];
var_dump($c[0][0]);
$e = [["x", STDIN]];
var_dump($e[0][1]);
$g = [[null, 1], [STDIN, 2]];
var_dump($g[1][0]);
$h = [STDIN, 0];
var_dump($h[0]);
$m = ["a" => STDIN, "b" => 0];
var_dump($m["a"]);
$l = [];
$l[] = STDOUT;
$l[] = "x";
var_dump($l[0]);
$n = ["x" => 1];
$n["s"] = STDERR;
var_dump($n["s"]);
"#,
    );
    assert_eq!(
        out,
        "resource(1) of type (stream)\n\
         resource(1) of type (stream)\n\
         resource(1) of type (stream)\n\
         resource(1) of type (stream)\n\
         resource(1) of type (stream)\n\
         resource(2) of type (stream)\n\
         resource(3) of type (stream)\n"
    );
}

/// Verifies fopen/fwrite/fclose/fread round-trip: write "test data" to a file and read it back.
#[test]
fn test_fopen_fwrite_fclose_fread() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
$f = fopen("rw.txt", "w");
fwrite($f, "test data");
fclose($f);
$f = fopen("rw.txt", "r");
$content = fread($f, 9);
fclose($f);
echo $content;
unlink("rw.txt");
"#,
    );
    assert_eq!(out, "test data");
}

/// Verifies fgets() reads one line from STDIN when piped input is provided.
#[test]
fn test_fgets_returns_false_at_eof() {
    // Regression: fgets() used to return PhpType::Str unconditionally,
    // so `while (($l = fgets($f)) !== false)` looped forever — the
    // !== false comparison always saw a string. fgets() now boxes its
    // result as Mixed: string on success, PHP false on zero-byte read
    // (EOF with no bytes accumulated).
    let out = compile_and_run(
        r#"<?php
$f = fopen("php://memory", "r+");
fwrite($f, "line1\nline2\nline3\n");
rewind($f);
$count = 0;
while (($l = fgets($f)) !== false) {
    echo $l;
    $count++;
    if ($count > 10) { echo "OVERRUN"; break; }
}
echo "count=$count";
"#,
    );
    assert_eq!(out, "line1\nline2\nline3\ncount=3");
}

/// Verifies compiled PHP output for fgets stdin.
#[test]
fn test_fgets_stdin() {
    let out = compile_and_run_with_stdin(
        r#"<?php
$line = fgets(STDIN);
echo "got: " . $line;
"#,
        "hello\n",
    );
    assert_eq!(out, "got: hello\n");
}

/// Verifies fgets() raises a TypeError when passed false (e.g., from a failed fopen).
#[test]
fn test_fopen_false_stream_use_is_type_error() {
    let out = compile_and_run_capture(
        r#"<?php
 $f = @fopen("no_such_file.txt", "r");
$line = fgets($f);
echo "done";
"#,
    );
    assert!(!out.success, "program unexpectedly succeeded");
    assert!(
        out.stderr.contains("TypeError: fgets()") && out.stderr.contains("false given"),
        "expected fgets TypeError, got stderr={}",
        out.stderr
    );
}

/// Verifies fgets() TypeError reports the actual runtime type when a non-stream is passed.
#[test]
fn test_stream_type_error_reports_runtime_string_type() {
    let out = compile_and_run_capture(
        r#"<?php
function identity(mixed $value): mixed {
    return $value;
}
fgets(identity("not a stream"));
"#,
    );
    assert!(!out.success, "program unexpectedly succeeded");
    assert!(
        out.stderr.contains("TypeError: fgets()") && out.stderr.contains("string given"),
        "expected string TypeError, got stderr={}",
        out.stderr
    );
}

/// Verifies fopen() result can be guarded with a false check before reading from it.
#[test]
fn test_fopen_guarded_resource_path_can_read() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
file_put_contents("guarded.txt", "safe");
$f = fopen("guarded.txt", "r");
if ($f === false) {
    echo "fail";
} else {
    echo fread($f, 4);
    fclose($f);
}
unlink("guarded.txt");
"#,
    );
    assert_eq!(out, "safe");
}

/// Verifies feof() is not incorrectly set stale when a file descriptor is closed and reopened.
#[test]
fn test_fopen_clears_stale_eof_for_reused_descriptor() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
file_put_contents("first.txt", "x");
file_put_contents("second.txt", "y");
$f = fopen("first.txt", "r");
fread($f, 1);
fread($f, 1);
fclose($f);
$g = fopen("second.txt", "r");
echo feof($g) ? "eof" : "not-eof";
fclose($g);
unlink("first.txt");
unlink("second.txt");
"#,
    );
    assert_eq!(out, "not-eof");
}

/// Verifies fseek() positions and ftell() reports the correct offset; fread reads from the seek position.
#[test]
fn test_fseek_ftell() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
file_put_contents("seek.txt", "abcdefghij");
$f = fopen("seek.txt", "r");
$result = fseek($f, 5);
echo $result;
echo ftell($f);
$data = fread($f, 5);
echo $data;
fclose($f);
unlink("seek.txt");
"#,
    );
    assert_eq!(out, "05fghij");
}

/// Verifies fseek() returns 0 on success and SEEK_SET/SEEK_CUR/SEEK_END constant modes work correctly.
#[test]
fn test_fseek_return_value() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
file_put_contents("seek2.txt", "hello world");
$f = fopen("seek2.txt", "r");
$r1 = fseek($f, 0);
echo $r1;
$r2 = fseek($f, 3, 0);
echo $r2;
$r3 = fseek($f, 2, 1);
echo $r3;
echo ftell($f);
fclose($f);
unlink("seek2.txt");
"#,
    );
    assert_eq!(out, "0005");
}

/// Verifies fseek() clears the EOF flag after reading past end-of-file.
#[test]
fn test_fseek_clears_eof_after_successful_seek() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
file_put_contents("seek-eof.txt", "x");
$f = fopen("seek-eof.txt", "r");
fread($f, 1);
fread($f, 1);
echo feof($f) ? "eof" : "not-eof";
fseek($f, 0);
echo "|" . (feof($f) ? "eof" : "not-eof");
fclose($f);
unlink("seek-eof.txt");
"#,
    );
    assert_eq!(out, "eof|not-eof");
}

/// Verifies fgetcsv() parses a single CSV row and access to the first field.
#[test]
fn test_fgetcsv() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
file_put_contents("data.csv", "alice,30,NY\n");
$f = fopen("data.csv", "r");
$row = fgetcsv($f, escape: "\\");
echo $row[0];
fclose($f);
unlink("data.csv");
"#,
    );
    assert_eq!(out, "alice");
}

/// Verifies the PHP manual's own `fgetcsv()` read loop terminates and yields every row.
///
/// `while (($row = fgetcsv($h, escape: "\\")) !== false)` ran forever: `fgetcsv()` was declared to return
/// `array<string>` and answered an empty array at end of file, which is never `!== false`.
/// Three things had to agree for the idiom to work — the runtime signalling EOF distinctly,
/// the declared type carrying a `false` arm (as `False`, not `Bool`, so the guard can strip
/// it), and the guard narrowing seeing through the assignment inside the condition. The
/// `count($row)` in the body is the part that fails when the narrowing does not apply, and
/// the empty third line is the part that fails if EOF is confused with an empty row.
#[test]
fn test_fgetcsv_manual_read_loop_terminates_and_narrows() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
file_put_contents("rows.csv", "a,b,c\n1,2,3\n\nx,y,z\n");
$h = fopen("rows.csv", "r");
$n = 0;
while (($row = fgetcsv($h, escape: "\\")) !== false) {
    $n += 1;
    echo "[", count($row), ":", $row[0], "]";
}
fclose($h);
echo "|rows=", $n;
unlink("rows.csv");
"#,
    );
    assert_eq!(out, "[3:a][3:1][1:][3:x]|rows=4");
}

/// Verifies the `while` guard narrowing does not outlive its loop.
///
/// The narrowing added for the read-loop idiom applies to every `while` in the language, so
/// the interesting cases are the ones where the loop is left with the guard still TRUE. After
/// a normal exit the guarded variable holds `false` and must read back as such — a narrowing
/// that leaked would have codegen treat that `false` as an array. After a `break` it holds an
/// array, which the conservative restore has to keep working too.
#[test]
fn test_while_guard_narrowing_does_not_outlive_the_loop() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
file_put_contents("w.csv", "a,b\nc,d\n");
$h = fopen("w.csv", "r");
$seen = 0;
while (($row = fgetcsv($h, escape: "\\")) !== false) {
    $seen += count($row);
}
fclose($h);
echo "seen=", $seen, " after=", var_export($row, true), "|";
$h = fopen("w.csv", "r");
while (($r2 = fgetcsv($h, escape: "\\")) !== false) {
    break;
}
fclose($h);
echo "broke=", ($r2 === false) ? "false" : "array";
unlink("w.csv");
"#,
    );
    assert_eq!(out, "seen=4 after=false|broke=array");
}

/// Verifies fputcsv() writes a valid CSV line and file_get_contents() reads it back.
#[test]
fn test_fputcsv() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
$f = fopen("out.csv", "w");
$data = ["hello", "world"];
fputcsv($f, $data, escape: "\\");
fclose($f);
$content = file_get_contents("out.csv");
echo trim($content);
unlink("out.csv");
"#,
    );
    assert_eq!(out, "hello,world");
}

/// Verifies rewind() resets the read position to the start and data can be re-read.
#[test]
fn test_rewind() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
file_put_contents("rw.txt", "abcdef");
$f = fopen("rw.txt", "r");
$first = fread($f, 3);
rewind($f);
$again = fread($f, 3);
fclose($f);
echo $first . "|" . $again;
unlink("rw.txt");
"#,
    );
    assert_eq!(out, "abc|abc");
}

/// Verifies rewind() clears the EOF flag after reading past end-of-file.
#[test]
fn test_rewind_clears_eof_after_successful_seek() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
file_put_contents("rewind-eof.txt", "x");
$f = fopen("rewind-eof.txt", "r");
fread($f, 1);
fread($f, 1);
echo feof($f) ? "eof" : "not-eof";
rewind($f);
echo "|" . (feof($f) ? "eof" : "not-eof");
fclose($f);
unlink("rewind-eof.txt");
"#,
    );
    assert_eq!(out, "eof|not-eof");
}

/// Verifies feof() returns true only after reading past the end of a file.
#[test]
fn test_feof() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
file_put_contents("eof.txt", "hi");
$f = fopen("eof.txt", "r");
$data = fread($f, 2);
$data = fread($f, 1);
if (feof($f)) { echo "eof"; }
fclose($f);
unlink("eof.txt");
"#,
    );
    assert_eq!(out, "eof");
}

// --- resource & stream introspection (streams/sockets phase 1) ---

/// Verifies compiled PHP output for is resource true for stream.
#[test]
fn test_is_resource_true_for_stream() {
    let out = compile_and_run("<?php var_dump(is_resource(STDIN));");
    assert_eq!(out, "bool(true)\n");
}

/// A catch can see null, an open stream or false. Only the live stream needs cleanup.
#[test]
fn test_is_resource_narrows_fopen_in_catch() {
    let out = compile_and_run(
        r#"<?php
function cleanup(bool $open): void {
    $file = null;
    try {
        if (!$open) {
            throw new RuntimeException("before open");
        }
        $file = @fopen("catch.txt", "x");
        throw new RuntimeException("after open");
    } catch (\Throwable $error) {
        if (is_resource($file)) {
            echo fclose($file) ? "closed" : "failed";
        } else {
            echo $file === null ? "null" : "refused";
        }
    }
}
cleanup(false);
echo "|";
cleanup(true);
echo "|";
cleanup(true);
unlink("catch.txt");
"#,
    );
    assert_eq!(out, "null|closed|refused");
}

/// Verifies compiled PHP output for is resource false for non resource.
#[test]
fn test_is_resource_false_for_non_resource() {
    let out = compile_and_run(
        r#"<?php
echo is_resource(42) ? "y" : "n";
echo is_resource("s") ? "y" : "n";
echo is_resource(null) ? "y" : "n";
"#,
    );
    assert_eq!(out, "nnn");
}

/// Verifies compiled PHP output for get resource type returns stream.
#[test]
fn test_get_resource_type_returns_stream() {
    let out = compile_and_run("<?php echo get_resource_type(STDOUT);");
    assert_eq!(out, "stream");
}

/// Verifies compiled PHP keeps stream and stream-filter resources distinct.
#[test]
fn test_get_resource_type_returns_stream_filter() {
    let out = compile_and_run(
        r#"<?php
$stream = fopen("php://memory", "r+");
$filter = stream_filter_append($stream, "string.rot13", STREAM_FILTER_READ);
echo get_resource_type($stream), "|", get_resource_type($filter), "|";
var_dump($filter);
"#,
    );
    assert_eq!(out, "stream|stream filter|resource(6) of type (stream filter)\n");
}

/// Verifies compiled PHP output for get resource id matches display marker.
#[test]
fn test_get_resource_id_matches_display_marker() {
    let out = compile_and_run(
        r#"<?php echo get_resource_id(STDIN) . "|" . get_resource_id(STDOUT) . "|" . get_resource_id(STDERR);"#,
    );
    assert_eq!(out, "1|2|3");
}

/// Verifies compiled PHP output for resource introspection is case insensitive.
#[test]
fn test_resource_introspection_is_case_insensitive() {
    let out = compile_and_run(
        r#"<?php echo IS_RESOURCE(STDIN) ? "y" : "n"; echo Get_Resource_Type(STDIN);"#,
    );
    assert_eq!(out, "ystream");
}

/// Verifies compiled PHP output for stream isatty false for regular file.
#[test]
fn test_stream_isatty_false_for_regular_file() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
$f = fopen("tty_probe.txt", "w");
var_dump(stream_isatty($f));
fclose($f);
unlink("tty_probe.txt");
"#,
    );
    assert_eq!(out, "bool(false)\n");
}

/// Verifies compiled PHP output for stream is local and supports lock are true.
#[test]
fn test_stream_is_local_and_supports_lock_are_true() {
    let out = compile_and_run(
        r#"<?php echo stream_is_local(STDIN) ? "L" : "l"; echo stream_supports_lock(STDIN) ? "S" : "s";"#,
    );
    assert_eq!(out, "LS");
}

/// Verifies compiled PHP output for stream get wrappers lists known wrappers.
#[test]
fn test_stream_get_wrappers_lists_known_wrappers() {
    // Full PHP-published wrapper list (Phase D: surface 100%). ftps,
    // compress.*, phar, glob are accepted at runtime but currently
    // return false from fopen — the listing is the PHP-spec surface.
    let out = compile_and_run(
        r#"<?php $w = stream_get_wrappers(); echo count($w) . ":" . $w[0] . "," . $w[3] . "," . $w[5];"#,
    );
    assert_eq!(out, "11:file,ftp,https");
}

/// Verifies compiled PHP output for stream get transports and filters.
#[test]
fn test_stream_get_transports_and_filters() {
    // Full PHP-published transport and filter lists. tlsv1.0/1.1/1.2/1.3
    // + sslv2/3 route through the same enable_crypto path; the extended
    // filter list registers base64-* / qp-* / dechunk as
    // passthrough stubs so stream_filter_append succeeds.
    let out = compile_and_run(
        r#"<?php echo count(stream_get_transports()) . "," . count(stream_get_filters());"#,
    );
    assert_eq!(out, "12,13");
}

/// Verifies compiled PHP output for stream filter rot13 on read.
#[test]
fn test_stream_filter_rot13_on_read() {
    // A read-direction filter transforms bytes as they leave the stream.
    let out = compile_and_run(
        r#"<?php
$m = fopen("php://memory", "r+");
fwrite($m, "Hello World");
rewind($m);
stream_filter_append($m, "string.rot13", STREAM_FILTER_READ);
echo fread($m, 32);
fclose($m);
"#,
    );
    assert_eq!(out, "Uryyb Jbeyq");
}

/// Verifies compiled PHP output for stream filter toupper on write.
#[test]
fn test_stream_filter_toupper_on_write() {
    // A write-direction filter transforms bytes as they enter the stream.
    let out = compile_and_run(
        r#"<?php
$m = fopen("php://memory", "r+");
stream_filter_append($m, "string.toupper", STREAM_FILTER_WRITE);
fwrite($m, "written lower");
rewind($m);
echo fread($m, 32);
fclose($m);
"#,
    );
    assert_eq!(out, "WRITTEN LOWER");
}

/// Verifies compiled PHP output for php filter read toupper over temp.
#[test]
fn test_php_filter_read_toupper_over_temp() {
    // php://filter/read=F/resource=R opens R and attaches F to the read side.
    let out = compile_and_run(
        r#"<?php
$f = fopen("php://filter/read=string.toupper/resource=php://temp", "r+");
fwrite($f, "hello temp");
rewind($f);
echo fread($f, 64);
fclose($f);
"#,
    );
    assert_eq!(out, "HELLO TEMP");
}

/// Verifies compiled PHP output for php filter write rot13 over temp.
#[test]
fn test_php_filter_write_rot13_over_temp() {
    // php://filter/write=F transforms bytes as they enter the stream; reading
    // back raw (no filter) shows the rot13-encoded payload.
    let out = compile_and_run(
        r#"<?php
$f = fopen("php://filter/write=string.rot13/resource=php://temp", "r+");
fwrite($f, "hello");
rewind($f);
echo fread($f, 64);
fclose($f);
"#,
    );
    assert_eq!(out, "uryyb");
}

/// Verifies compiled PHP output for php filter bare filter applies to read.
#[test]
fn test_php_filter_bare_filter_applies_to_read() {
    // A bare filter (no read=/write=) is STREAM_FILTER_ALL, so it applies on read.
    let out = compile_and_run(
        r#"<?php
$f = fopen("php://filter/string.toupper/resource=php://temp", "r+");
fwrite($f, "both ways");
rewind($f);
echo fread($f, 64);
fclose($f);
"#,
    );
    assert_eq!(out, "BOTH WAYS");
}

/// Verifies compiled PHP output for php filter unknown filter returns unfiltered stream.
#[test]
fn test_php_filter_unknown_filter_returns_unfiltered_stream() {
    // PHP emits a warning but still returns the unfiltered stream for an unknown
    // filter (not false); reads pass through untransformed.
    let out = compile_and_run(
        r#"<?php
$f = fopen("php://filter/read=nope.bad/resource=php://temp", "r+");
echo ($f === false) ? "false" : "resource";
fwrite($f, "raw bytes");
rewind($f);
echo "|" . fread($f, 64);
fclose($f);
"#,
    );
    assert_eq!(out, "resource|raw bytes");
}

/// Verifies compiled PHP output for fprintf formats and writes to stream.
#[test]
fn test_fprintf_formats_and_writes_to_stream() {
    // fprintf = sprintf + fwrite: it formats the arguments and writes the result
    // to the stream, returning the byte count.
    let out = compile_and_run(
        r#"<?php
$f = fopen("php://temp", "r+");
$n = fprintf($f, "%s=%d (%.2f)", "x", 42, 3.14159);
rewind($f);
echo "n=$n|[" . stream_get_contents($f) . "]";
fclose($f);
"#,
    );
    assert_eq!(out, "n=11|[x=42 (3.14)]");
}

/// Verifies compiled PHP output for fscanf float via shared sscanf engine.
#[test]
fn test_fscanf_float_via_shared_sscanf_engine() {
    // fscanf shares __rt_sscanf, so the new %f branch must work through it too.
    let out = compile_and_run(
        r#"<?php
$g = fopen("php://temp", "r+");
fwrite($g, "9.99\n");
rewind($g);
$row = fscanf($g, "%f");
echo $row[0];
fclose($g);
"#,
    );
    assert_eq!(out, "9.99");
}

/// Verifies compiled PHP output for fscanf reads and parses line by line.
#[test]
fn test_fscanf_reads_and_parses_line_by_line() {
    // fscanf reads one line per call and parses it with the sscanf engine,
    // returning the matched fields as an array (2-argument form).
    let out = compile_and_run(
        r#"<?php
$g = fopen("php://temp", "r+");
fwrite($g, "alice 30\nbob 25\n");
rewind($g);
$r1 = fscanf($g, "%s %d");
echo $r1[0] . "=" . $r1[1] . "|";
$r2 = fscanf($g, "%s %d");
echo $r2[0] . "=" . $r2[1];
fclose($g);
"#,
    );
    assert_eq!(out, "alice=30|bob=25");
}

/// Verifies compiled PHP output for fprintf inside function returns int.
#[test]
fn test_fprintf_inside_function_returns_int() {
    // Exercises local-type inference: the fprintf result assigned to a local
    // inside a function must be an 8-byte Int slot (not a 16-byte str slot).
    let out = compile_and_run(
        r#"<?php
function emit($f): int { $n = fprintf($f, "[%d]", 7); return $n; }
$f = fopen("php://temp", "r+");
$c = emit($f);
rewind($f);
echo $c . ":" . stream_get_contents($f);
fclose($f);
"#,
    );
    assert_eq!(out, "3:[7]");
}

/// Verifies compiled PHP output for stream filter prepend and remove.
#[test]
fn test_stream_filter_prepend_and_remove() {
    // stream_filter_prepend attaches a filter; stream_filter_remove drops it.
    let out = compile_and_run(
        r#"<?php
$m = fopen("php://memory", "r+");
stream_filter_prepend($m, "string.tolower", STREAM_FILTER_READ);
fwrite($m, "FIRST PASS");
rewind($m);
echo fread($m, 32);
echo "|";
$f = stream_filter_append($m, "string.rot13", STREAM_FILTER_READ);
stream_filter_remove($f);
rewind($m);
echo fread($m, 32);
fclose($m);
"#,
    );
    assert_eq!(out, "first pass|FIRST PASS");
}

/// Verifies compiled PHP output for stream filter zlib deflate compresses.
#[test]
fn test_stream_filter_zlib_deflate_compresses() {
    // The zlib.deflate write filter deflate-compresses data into the stream;
    // the compressed output is non-empty and shorter than the input.
    let out = compile_and_run(
        r#"<?php
$w = fopen("zlib_filter_out.bin", "w");
stream_filter_append($w, "zlib.deflate", STREAM_FILTER_WRITE);
$data = str_repeat("stream filter compression test ", 30);
fwrite($w, $data);
fclose($w);
$packed = file_get_contents("zlib_filter_out.bin");
echo (strlen($packed) > 0 && strlen($packed) < strlen($data)) ? "compressed" : "FAIL";
"#,
    );
    assert_eq!(out, "compressed");
}

/// Verifies compiled PHP output for compress zlib wrapper reads gzip and passes raw deflate through.
#[test]
fn test_compress_zlib_wrapper_reads_gzip_and_passes_raw_deflate_through() {
    // compress.zlib:// reads through gzread(): a gzip file decodes, while the raw deflate
    // stream the zlib.deflate filter writes has no gzip header and reads back unchanged,
    // as in PHP.
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
$payload = "elephc compress.zlib round-trip payload";
$gzip = "\x1f\x8b\x08\x00\x00\x00\x00\x00\x00\x03" . gzdeflate($payload) . pack("V", crc32($payload)) . pack("V", strlen($payload));
file_put_contents("czlib_rt.gz", $gzip);
$r = fopen("compress.zlib://czlib_rt.gz", "r");
echo stream_get_contents($r);
fclose($r);
$w = fopen("czlib_raw.bin", "w");
stream_filter_append($w, "zlib.deflate", STREAM_FILTER_WRITE);
fwrite($w, $payload);
fclose($w);
echo "|", file_get_contents("compress.zlib://czlib_raw.bin") === file_get_contents("czlib_raw.bin") ? "raw" : "decoded";
"#,
    );
    assert_eq!(out, "elephc compress.zlib round-trip payload|raw");
}

/// Verifies compiled PHP output for compress bzip2 wrapper decompresses file.
#[test]
fn test_compress_bzip2_wrapper_decompresses_file() {
    // compress.bzip2:// slurps the underlying file and runs libbz2's
    // BZ2_bzBuffToBuffDecompress over it before exposing the bytes through
    // the file descriptor. The hex payload below is `bzip2 -c < "elephc
    // bzip2 round-trip"` captured at fixture-generation time.
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
$raw = hex2bin("425a6839314159265359814f1ef10000039980400210001e65d610200031434d300050f440c9ea7a8c1e5b5022c8cab9a05c297c5dc914e14242053c7bc4");
file_put_contents("cbz2_rt.bin", $raw);
$f = fopen("compress.bzip2://cbz2_rt.bin", "r");
echo stream_get_contents($f);
fclose($f);
"#,
    );
    assert_eq!(out, "elephc bzip2 round-trip");
}

/// Verifies compiled PHP output for stream filter bzip2 compress then decompress roundtrip.
#[test]
fn test_stream_filter_bzip2_compress_then_decompress_roundtrip() {
    // bzip2.compress (write) streams the payload through libbz2's BZ2_bzCompress
    // and flushes the tail at fclose; bzip2.decompress (read) one-shot
    // decompresses it back. The compressed file must be smaller and the restored
    // bytes must match the original exactly.
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
$payload = str_repeat("bzip2 stream filter round-trip. ", 12);
$w = fopen("bz2rt.bin", "w");
stream_filter_append($w, "bzip2.compress", STREAM_FILTER_WRITE);
fwrite($w, $payload);
fclose($w);
$comp = filesize("bz2rt.bin");
$r = fopen("bz2rt.bin", "r");
stream_filter_append($r, "bzip2.decompress", STREAM_FILTER_READ);
$restored = stream_get_contents($r);
fclose($r);
echo (($comp < strlen($payload)) ? "smaller" : "NOTSMALLER");
echo ($restored === $payload) ? "|match" : "|MISMATCH";
"#,
    );
    assert_eq!(out, "smaller|match");
}

/// Verifies compiled PHP output for stream filter params compression level round trips.
#[test]
fn test_stream_filter_params_compression_level_round_trips() {
    // The 4th stream_filter_append $params arg sets the compression level
    // (zlib.deflate) / blockSize (bzip2.compress). A bare int literal is honored
    // at codegen; both filters must still produce a valid stream that the matching
    // decompressor restores exactly. zlib uses level 9, bzip2 blockSize 1.
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
$payload = str_repeat("stream filter params round-trip. ", 16);

$zw = fopen("zp.bin", "w");
stream_filter_append($zw, "zlib.deflate", STREAM_FILTER_WRITE, 9);
fwrite($zw, $payload);
fclose($zw);
$zr = fopen("zp.bin", "r");
stream_filter_append($zr, "zlib.inflate", STREAM_FILTER_READ);
$zrestored = stream_get_contents($zr);
fclose($zr);

$bw = fopen("bp.bin", "w");
stream_filter_append($bw, "bzip2.compress", STREAM_FILTER_WRITE, 1);
fwrite($bw, $payload);
fclose($bw);
$br = fopen("bp.bin", "r");
stream_filter_append($br, "bzip2.decompress", STREAM_FILTER_READ);
$brestored = stream_get_contents($br);
fclose($br);

echo ($zrestored === $payload) ? "zok" : "zBAD";
echo ($brestored === $payload) ? "|bok" : "|bBAD";
"#,
    );
    assert_eq!(out, "zok|bok");
}

/// Verifies compiled PHP output for stream filter params array form round trips.
#[test]
fn test_stream_filter_params_array_form_round_trips() {
    // PHP's canonical $params shape is an associative array, not a bare int:
    // zlib.deflate reads ['level' => N] and bzip2.compress reads
    // ['blocks' => N, 'work' => N]. Both array forms must be honored at codegen
    // and still produce a stream the matching decompressor restores exactly.
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
$payload = str_repeat("array-form stream filter params round-trip. ", 16);

$zw = fopen("zp.bin", "w");
stream_filter_append($zw, "zlib.deflate", STREAM_FILTER_WRITE, ['level' => 9]);
fwrite($zw, $payload);
fclose($zw);
$zr = fopen("zp.bin", "r");
stream_filter_append($zr, "zlib.inflate", STREAM_FILTER_READ);
$zrestored = stream_get_contents($zr);
fclose($zr);

$bw = fopen("bp.bin", "w");
stream_filter_append($bw, "bzip2.compress", STREAM_FILTER_WRITE, ['blocks' => 1, 'work' => 30]);
fwrite($bw, $payload);
fclose($bw);
$br = fopen("bp.bin", "r");
stream_filter_append($br, "bzip2.decompress", STREAM_FILTER_READ);
$brestored = stream_get_contents($br);
fclose($br);

echo ($zrestored === $payload) ? "zok" : "zBAD";
echo ($brestored === $payload) ? "|bok" : "|bBAD";
"#,
    );
    assert_eq!(out, "zok|bok");
}

/// Verifies compiled PHP output for stream filter bzip2 decompress reads real bzip2.
#[test]
fn test_stream_filter_bzip2_decompress_reads_real_bzip2() {
    // bzip2.decompress (the FILTER path, distinct from the compress.bzip2://
    // wrapper) must decode a genuine bzip2 stream. The hex payload is
    // `bzip2 -c < "elephc bzip2 round-trip"` captured at fixture-generation time.
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
$raw = hex2bin("425a6839314159265359814f1ef10000039980400210001e65d610200031434d300050f440c9ea7a8c1e5b5022c8cab9a05c297c5dc914e14242053c7bc4");
file_put_contents("bz2fix.bin", $raw);
$f = fopen("bz2fix.bin", "r");
stream_filter_append($f, "bzip2.decompress", STREAM_FILTER_READ);
echo stream_get_contents($f);
fclose($f);
"#,
    );
    assert_eq!(out, "elephc bzip2 round-trip");
}

/// Verifies compiled PHP output for compress bzip2 wrapper missing file returns false.
#[test]
fn test_compress_bzip2_wrapper_missing_file_returns_false() {
    // compress.bzip2:// surfaces a missing-file failure as PHP false,
    // mirroring the compress.zlib:// fallback path.
    let out = compile_and_run(
        r#"<?php
$r = @fopen("compress.bzip2:///nonexistent/elephc/file.bz2", "r");
echo ($r === false) ? "FALSE" : "OTHER";
"#,
    );
    assert_eq!(out, "FALSE");
}

/// Verifies compiled PHP output for compress zlib wrapper missing file returns false.
#[test]
fn test_compress_zlib_wrapper_missing_file_returns_false() {
    // compress.zlib:// must surface a missing-file failure as PHP `false`,
    // not as a half-attached inflate stream.
    let out = compile_and_run(
        r#"<?php
$r = @fopen("compress.zlib:///nonexistent/elephc/file.bin", "r");
echo ($r === false) ? "FALSE" : "OTHER";
"#,
    );
    assert_eq!(out, "FALSE");
}

/// Verifies compiled PHP output for stream filter zlib inflate decompresses.
#[test]
fn test_stream_filter_zlib_inflate_decompresses() {
    // The zlib.inflate read filter decompresses a zlib.deflate-compressed
    // stream; the two filters round-trip a payload through a file.
    let out = compile_and_run(
        r#"<?php
$data = str_repeat("zlib stream filter round-trip ", 24);
$w = fopen("zlib_rt.bin", "w");
stream_filter_append($w, "zlib.deflate", STREAM_FILTER_WRITE);
fwrite($w, $data);
fclose($w);
$r = fopen("zlib_rt.bin", "r");
stream_filter_append($r, "zlib.inflate", STREAM_FILTER_READ);
$got = stream_get_contents($r);
fclose($r);
echo ($got === $data) ? "roundtrip-ok" : "FAIL";
"#,
    );
    assert_eq!(out, "roundtrip-ok");
}

/// Verifies compiled PHP output for stream filter iconv utf8 to utf16le.
#[test]
fn test_stream_filter_iconv_utf8_to_utf16le() {
    // convert.iconv.UTF-8/UTF-16LE transcodes the stream at attach time via
    // libc iconv. "Hi" → 4 bytes UTF-16LE: 'H',0,'i',0. UTF-8↔UTF-16LE is in
    // the charset set even musl's limited iconv supports.
    let out = compile_and_run(
        r#"<?php
$m = fopen("php://memory", "r+");
fwrite($m, "Hi");
rewind($m);
stream_filter_append($m, "convert.iconv.UTF-8/UTF-16LE", STREAM_FILTER_READ);
$u = fread($m, 64);
echo strlen($u) . ":" . ord($u[0]) . "," . ord($u[1]) . "," . ord($u[2]) . "," . ord($u[3]);
fclose($m);
"#,
    );
    assert_eq!(out, "4:72,0,105,0");
}

/// Verifies compiled PHP output for stream filter iconv utf16le to utf8 roundtrips.
#[test]
fn test_stream_filter_iconv_utf16le_to_utf8_roundtrips() {
    // The reverse direction: UTF-16LE bytes decode back to the UTF-8 source.
    // The UTF-16LE input is built with chr() since elephc's lexer does not
    // process \xHH escapes.
    let out = compile_and_run(
        r#"<?php
$m = fopen("php://memory", "r+");
fwrite($m, chr(72) . chr(0) . chr(105) . chr(0) . chr(33) . chr(0));
rewind($m);
stream_filter_append($m, "convert.iconv.UTF-16LE/UTF-8", STREAM_FILTER_READ);
echo fread($m, 64);
fclose($m);
"#,
    );
    assert_eq!(out, "Hi!");
}

/// Verifies compiled PHP output for stream filter iconv write transcodes on fwrite.
#[test]
fn test_stream_filter_iconv_write_transcodes_on_fwrite() {
    // STREAM_FILTER_WRITE installs a streaming per-fwrite transcoder: "Hi"
    // written as UTF-8 lands in the stream as UTF-16LE (48 00 69 00).
    // stream_get_contents reads the raw stored bytes (it bypasses read filters),
    // so it returns the transcoded UTF-16LE form.
    let out = compile_and_run(
        r#"<?php
$f = fopen("php://temp", "r+");
stream_filter_append($f, "convert.iconv.UTF-8/UTF-16LE", STREAM_FILTER_WRITE);
fwrite($f, "Hi");
rewind($f);
echo bin2hex(stream_get_contents($f));
fclose($f);
"#,
    );
    assert_eq!(out, "48006900");
}

/// Verifies compiled PHP output for stream filter iconv write then read roundtrips.
#[test]
fn test_stream_filter_iconv_write_then_read_roundtrips() {
    // Write through the UTF-8->UTF-16LE write filter, then read back through the
    // UTF-16LE->UTF-8 read filter: the original text is recovered.
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
$w = fopen("ic.bin", "w");
stream_filter_append($w, "convert.iconv.UTF-8/UTF-16LE", STREAM_FILTER_WRITE);
fwrite($w, "Hello");
fclose($w);
$r = fopen("ic.bin", "r");
stream_filter_append($r, "convert.iconv.UTF-16LE/UTF-8", STREAM_FILTER_READ);
echo fread($r, 64);
fclose($r);
"#,
    );
    assert_eq!(out, "Hello");
}

/// Verifies compiled PHP output for stream filter iconv read still default on all mode.
#[test]
fn test_stream_filter_iconv_read_still_default_on_all_mode() {
    // Regression for the new mode dispatch: a bare append (no 3rd arg = ALL)
    // must keep the attach-time READ transform, not switch to write.
    let out = compile_and_run(
        r#"<?php
$m = fopen("php://memory", "r+");
fwrite($m, "Hi");
rewind($m);
stream_filter_append($m, "convert.iconv.UTF-8/UTF-16LE");
echo strlen(fread($m, 64));
fclose($m);
"#,
    );
    assert_eq!(out, "4");
}

/// Verifies a `convert.iconv` write filter keeps its own `//TRANSLIT` choice while the iconv
/// bridge converts the same charset pair between its writes.
///
/// Apple's iconv (Citrus-based since macOS 14) keeps the transliterate and discard options on
/// the converter it shares between every descriptor of one charset pair, and each
/// `iconv_open()` or option change rewrites them. The write filter keeps its descriptor open
/// across writes, so a bridge `iconv()` call in between used to decide how the filter's next
/// write converted: a plain filter started transliterating after an `ASCII//TRANSLIT` call, and
/// a `//TRANSLIT` filter stopped after a plain one. The first half checks that a plain filter
/// never approximates `é` (PHP rejects the write, elephc writes the prefix, and neither
/// transliterates); the second that a `//TRANSLIT` filter approximates it on both writes.
///
/// glibc keeps the options on each descriptor, so this passes on Linux before and after the
/// fix and can only fail on macOS. glibc's `//TRANSLIT` needs a UTF-8 `LC_CTYPE`, which the
/// program has from its first statement: it starts in PHP's `C.UTF-8`. The approximation is
/// the platform iconv's: `e` under glibc, `'e` under Apple's.
#[test]
fn test_stream_filter_iconv_write_keeps_its_options_across_bridge_conversions() {
    let out = compile_and_run(
        r#"<?php
$plain = fopen("php://temp", "r+");
stream_filter_append($plain, "convert.iconv.UTF-8/ASCII", STREAM_FILTER_WRITE);
echo iconv("UTF-8", "ASCII//TRANSLIT", "caf\u{e9}"), "|";
@fwrite($plain, "d\u{e9}j\u{e0}");
rewind($plain);
echo str_contains(stream_get_contents($plain), "e") ? "transliterated" : "plain", "|";
fclose($plain);
$translit = fopen("php://temp", "r+");
stream_filter_append($translit, "convert.iconv.UTF-8/ASCII//TRANSLIT", STREAM_FILTER_WRITE);
fwrite($translit, "caf\u{e9}|");
echo iconv("UTF-8", "ASCII", "plain"), "|";
fwrite($translit, "caf\u{e9}");
rewind($translit);
echo stream_get_contents($translit);
fclose($translit);
"#,
    );
    let cafe = if cfg!(any(target_os = "macos", target_os = "ios")) { "caf'e" } else { "cafe" };
    assert_eq!(out, format!("{cafe}|plain|plain|{cafe}|{cafe}"));
}

/// Length-growing read filters return every staged byte, even for a single input byte.
#[test]
fn test_stream_read_expanding_filter_publishes_full_result() {
    let out = compile_and_run(r#"<?php
$f = tmpfile();
fwrite($f, "f");
rewind($f);
stream_filter_append($f, "convert.base64-encode", STREAM_FILTER_READ);
echo fread($f, 8), "|";
fclose($f);
$f = tmpfile();
fwrite($f, "=");
rewind($f);
stream_filter_append($f, "convert.quoted-printable-encode", STREAM_FILTER_READ);
echo fread($f, 8);
fclose($f);
"#);
    assert_eq!(out, "Zg==|=3D");
}

/// Verifies compiled PHP output for stream filter base64 encode pads correctly.
#[test]
fn test_stream_filter_base64_encode_pads_correctly() {
    // The convert.base64-encode write filter encodes 3-byte groups into 4
    // base64 chars and pads the tail with '=' bytes. Tests all three
    // remainder cases (0/1/2 bytes leftover).
    let out = compile_and_run(
        r#"<?php
$m1 = fopen("php://memory", "r+");
stream_filter_append($m1, "convert.base64-encode", STREAM_FILTER_WRITE);
fwrite($m1, "Hello World");
rewind($m1);
echo fread($m1, 64);
fclose($m1);
echo "|";
$m2 = fopen("php://memory", "r+");
stream_filter_append($m2, "convert.base64-encode", STREAM_FILTER_WRITE);
fwrite($m2, "ab");
rewind($m2);
echo fread($m2, 64);
fclose($m2);
echo "|";
$m3 = fopen("php://memory", "r+");
stream_filter_append($m3, "convert.base64-encode", STREAM_FILTER_WRITE);
fwrite($m3, "a");
rewind($m3);
echo fread($m3, 64);
fclose($m3);
"#,
    );
    assert_eq!(out, "SGVsbG8gV29ybGQ=|YWI=|YQ==");
}

/// Verifies compiled PHP output for stream filter qp encode escapes non printables.
#[test]
fn test_stream_filter_qp_encode_escapes_non_printables() {
    // The convert.quoted-printable-encode write filter escapes bytes outside
    // ASCII 33..126 (and '=') as '=XX' hex escapes. Pass-through ASCII is
    // copied verbatim.
    let out = compile_and_run(
        r#"<?php
$s = "abc" . chr(195) . chr(169) . chr(10) . "=";
$m = fopen("php://memory", "r+");
stream_filter_append($m, "convert.quoted-printable-encode", STREAM_FILTER_WRITE);
fwrite($m, $s);
rewind($m);
echo fread($m, 64);
fclose($m);
"#,
    );
    assert_eq!(out, "abc=C3=A9=0A=3D");
}

/// A chunk-final space or tab is escaped as =20/=09 without reading past the chunk.
#[test]
fn test_quoted_printable_encode_chunk_boundary_space_and_tab() {
    let out = compile_and_run(
        r#"<?php
foreach ([" " => " \n", "\t" => "\t\n"] as $tail => $line_break) {
    $m = fopen("php://memory", "r+");
    fwrite($m, str_repeat("A", 15) . $tail);
    rewind($m);
    stream_set_chunk_size($m, 16);
    stream_filter_append($m, "convert.quoted-printable-encode", STREAM_FILTER_READ, [
        "line-break-chars" => $line_break,
        "line-length" => 100000000,
    ]);
    $data = stream_get_contents($m);
    echo strlen($data), "|", bin2hex($data), "\n";
    fclose($m);
}
"#,
    );
    assert_eq!(
        out,
        "18|4141414141414141414141414141413d3230\n18|4141414141414141414141414141413d3039\n"
    );
}

/// Verifies compiled PHP output for stream filter base64 decode decompacts.
#[test]
fn test_stream_filter_base64_decode_decompacts() {
    // The convert.base64-decode read filter decodes 4-byte base64 quads
    // into 3 raw bytes. The runtime overwrites the buffer in place and
    // returns the shrunk byte count.
    let out = compile_and_run(
        r#"<?php
$m = fopen("php://memory", "r+");
fwrite($m, "SGVsbG8gV29ybGQ=");
rewind($m);
stream_filter_append($m, "convert.base64-decode", STREAM_FILTER_READ);
$s = fread($m, 64);
fclose($m);
echo "'" . $s . "' len=" . strlen($s);
"#,
    );
    assert_eq!(out, "'Hello World' len=11");
}

/// Verifies compiled PHP output for stream filter qp decode handles escapes and soft breaks.
#[test]
fn test_stream_filter_qp_decode_handles_escapes_and_soft_breaks() {
    // The convert.quoted-printable-decode read filter expands "=XX" hex
    // escapes into raw bytes and drops "=\r\n" / "=\n" soft line breaks.
    let out = compile_and_run(
        r#"<?php
$m = fopen("php://memory", "r+");
fwrite($m, "Caf=C3=A9 br=\n=C3=BBl=C3=A9");
rewind($m);
stream_filter_append($m, "convert.quoted-printable-decode", STREAM_FILTER_READ);
$s = fread($m, 64);
fclose($m);
echo "'" . $s . "' len=" . strlen($s);
"#,
    );
    assert_eq!(out, "'Café brûlé' len=13");
}

/// Verifies `string.strip_tags`, removed in PHP 8.0, is not a built-in stream filter.
#[test]
fn test_stream_filter_strip_tags_is_not_builtin() {
    let out = compile_and_run(
        r#"<?php
$m = fopen("php://memory", "r+");
fwrite($m, "<p>Hello <b>World</b></p>");
rewind($m);
var_dump(@stream_filter_append($m, "string.strip_tags", STREAM_FILTER_READ));
echo fread($m, 64), "\n";
fclose($m);
$name = "string.strip_tags";
$m = fopen("php://memory", "r+");
fwrite($m, "<i>x</i>");
rewind($m);
var_dump(@stream_filter_prepend($m, $name, STREAM_FILTER_READ));
echo fread($m, 64), "\n";
fclose($m);
$f = @fopen("php://filter/read=string.strip_tags/resource=php://temp", "r+");
fwrite($f, "<u>y</u>");
rewind($f);
echo fread($f, 64), "\n";
fclose($f);
var_dump(in_array("string.strip_tags", stream_get_filters()));
"#,
    );
    assert_eq!(
        out,
        "bool(false)\n<p>Hello <b>World</b></p>\nbool(false)\n<i>x</i>\n<u>y</u>\nbool(false)\n"
    );
}

/// Verifies compiled PHP output for stream filter dechunk parses chunked encoding.
#[test]
fn test_stream_filter_dechunk_parses_chunked_encoding() {
    // The dechunk read filter parses HTTP/1.1 chunked-transfer encoding:
    // hex size line, CRLF, payload, CRLF, then a zero chunk terminator.
    let out = compile_and_run(
        r#"<?php
$m = fopen("php://memory", "r+");
fwrite($m, "5\r\nHello\r\n6\r\n World\r\n0\r\n\r\n");
rewind($m);
stream_filter_append($m, "dechunk", STREAM_FILTER_READ);
echo fread($m, 64);
fclose($m);
"#,
    );
    assert_eq!(out, "Hello World");
}

/// Verifies compiled PHP output for stream get contents reads whole stream.
#[test]
fn test_stream_get_contents_reads_whole_stream() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
file_put_contents("sgc.txt", "elephc stream contents");
$f = fopen("sgc.txt", "r");
echo stream_get_contents($f);
fclose($f);
unlink("sgc.txt");
"#,
    );
    assert_eq!(out, "elephc stream contents");
}

/// Verifies compiled PHP output for stream get contents reads from current position.
#[test]
fn test_stream_get_contents_reads_from_current_position() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
file_put_contents("sgc_pos.txt", "HEADERbody");
$f = fopen("sgc_pos.txt", "r");
fread($f, 6);
echo stream_get_contents($f);
fclose($f);
unlink("sgc_pos.txt");
"#,
    );
    assert_eq!(out, "body");
}

/// Verifies compiled PHP output for stream get contents empty at eof.
#[test]
fn test_stream_get_contents_empty_at_eof() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
file_put_contents("sgc_eof.txt", "x");
$f = fopen("sgc_eof.txt", "r");
fread($f, 10);
$rest = stream_get_contents($f);
echo "[" . $rest . "]" . strlen($rest);
fclose($f);
unlink("sgc_eof.txt");
"#,
    );
    assert_eq!(out, "[]0");
}

/// Verifies the optional `$length` and `$offset` arguments of
/// `stream_get_contents()`: a finite `$length` caps the read (`Hello`); an
/// `$offset >= 0` seeks before reading (`World` for length 5 from offset 7,
/// `World!` for read-all from offset 7); a negative/omitted `$length` reads to
/// EOF; and a capped read honors the current position after a prior `fread`
/// (`llo`). Output matches PHP 8.5 byte-for-byte (verified via `php -r`).
#[test]
fn test_stream_get_contents_length_and_offset() {
    let out = compile_and_run(
        r#"<?php
$m = fopen("php://memory", "r+");
fwrite($m, "Hello, World!");
rewind($m);
echo "[" . stream_get_contents($m, 5) . "]";
rewind($m);
echo "[" . stream_get_contents($m, 5, 7) . "]";
rewind($m);
echo "[" . stream_get_contents($m, -1, 7) . "]";
rewind($m);
echo "[" . stream_get_contents($m) . "]";
rewind($m);
fread($m, 2);
echo "[" . stream_get_contents($m, 3) . "]";
fclose($m);
"#,
    );
    assert_eq!(out, "[Hello][World][World!][Hello, World!][llo]");
}

/// Verifies `stream_get_contents()` returns `false` when a positive offset
/// fails through a user wrapper's `stream_seek`, matching PHP's failure result.
#[test]
fn test_stream_get_contents_offset_seek_failure_is_false() {
    let out = compile_and_run(
        r#"<?php
class NoSeekGetW {
    public function stream_open($p, $m, $o, &$op): bool { return true; }
    public function stream_seek(int $offset, int $whence): bool { return false; }
    public function stream_read(int $n): string { return "abc"; }
    public function stream_eof(): bool { return true; }
}
stream_wrapper_register("noseekget", "NoSeekGetW");
$f = fopen("noseekget://x", "r");
$r = stream_get_contents($f, null, 1);
echo $r === false ? "false" : "got";
"#,
    );
    assert_eq!(out, "false");
}

/// Verifies finite `stream_get_contents()` on a user wrapper keeps reading
/// smaller chunks until the requested length is filled without draining the
/// rest of the wrapper stream.
#[test]
fn test_stream_get_contents_bounded_wrapper_read_fills_length() {
    let out = compile_and_run(
        r#"<?php
class SlowW {
    public $data; public $pos;
    public function stream_open($p,$m,$o,&$op): bool { $this->data="abcdefghi"; $this->pos=0; return true; }
    public function stream_read($n): string { $c=substr($this->data,$this->pos,min(2,$n)); $this->pos+=strlen($c); return $c; }
    public function stream_eof(): bool { return $this->pos>=strlen($this->data); }
    public function stream_close(): void {}
}
stream_wrapper_register("slow","SlowW");
$f=fopen("slow://x","r");
echo stream_get_contents($f,5);
echo "|" . stream_get_contents($f);
fclose($f);
"#,
    );
    assert_eq!(out, "abcde|fghi");
}

/// Verifies a runtime-computed negative length follows PHP's read-all contract
/// instead of being treated as a finite negative cap.
#[test]
fn test_stream_get_contents_runtime_negative_length_reads_all() {
    let out = compile_and_run(
        r#"<?php
function neg_one(): int { return -1; }
$m = fopen("php://memory", "r+");
fwrite($m, "runtime-all");
rewind($m);
echo stream_get_contents($m, neg_one());
fclose($m);
"#,
    );
    assert_eq!(out, "runtime-all");
}

/// Verifies compiled PHP output for stream copy to stream copies all bytes.
#[test]
fn test_stream_copy_to_stream_copies_all_bytes() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
file_put_contents("scts_src.txt", "copy me through a stream");
$from = fopen("scts_src.txt", "r");
$to = fopen("scts_dst.txt", "w");
$n = stream_copy_to_stream($from, $to);
fclose($from);
fclose($to);
echo $n . ":" . file_get_contents("scts_dst.txt");
unlink("scts_src.txt");
unlink("scts_dst.txt");
"#,
    );
    assert_eq!(out, "24:copy me through a stream");
}

/// Verifies compiled PHP output for stream copy to stream resumes from position.
#[test]
fn test_stream_copy_to_stream_resumes_from_position() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
file_put_contents("scts_p_src.txt", "SKIPkeep");
$from = fopen("scts_p_src.txt", "r");
fread($from, 4);
$to = fopen("scts_p_dst.txt", "w");
$n = stream_copy_to_stream($from, $to);
fclose($from);
fclose($to);
echo $n . ":" . file_get_contents("scts_p_dst.txt");
unlink("scts_p_src.txt");
unlink("scts_p_dst.txt");
"#,
    );
    assert_eq!(out, "4:keep");
}

/// Verifies compiled PHP output for stream copy to stream empty source.
#[test]
fn test_stream_copy_to_stream_empty_source() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
file_put_contents("scts_e_src.txt", "");
$from = fopen("scts_e_src.txt", "r");
$to = fopen("scts_e_dst.txt", "w");
echo stream_copy_to_stream($from, $to);
fclose($from);
fclose($to);
unlink("scts_e_src.txt");
unlink("scts_e_dst.txt");
"#,
    );
    assert_eq!(out, "0");
}

/// Verifies the optional `$length` and `$offset` arguments of
/// `stream_copy_to_stream()`: a finite `$length` caps the copy (`Hello`, 5
/// bytes); an `$offset >= 0` seeks the source first (`World` for length 5 from
/// offset 7); and a negative `$length` from an offset copies to EOF (`World!`,
/// 6 bytes). Byte counts and contents match PHP 8.5 (verified via `php -r`).
#[test]
fn test_stream_copy_to_stream_length_and_offset() {
    let out = compile_and_run(
        r#"<?php
$s = fopen("php://memory", "r+"); fwrite($s, "Hello, World!"); rewind($s);
$d = fopen("php://memory", "r+");
$n = stream_copy_to_stream($s, $d, 5);
rewind($d);
echo "[" . $n . ":" . stream_get_contents($d) . "]";

$s2 = fopen("php://memory", "r+"); fwrite($s2, "Hello, World!"); rewind($s2);
$d2 = fopen("php://memory", "r+");
$n2 = stream_copy_to_stream($s2, $d2, 5, 7);
rewind($d2);
echo "[" . $n2 . ":" . stream_get_contents($d2) . "]";

$s3 = fopen("php://memory", "r+"); fwrite($s3, "Hello, World!"); rewind($s3);
$d3 = fopen("php://memory", "r+");
$n3 = stream_copy_to_stream($s3, $d3, -1, 7);
rewind($d3);
echo "[" . $n3 . ":" . stream_get_contents($d3) . "]";
"#,
    );
    assert_eq!(out, "[5:Hello][5:World][6:World!]");
}

/// Verifies `stream_copy_to_stream()` returns `false` when a positive offset
/// fails through a user wrapper's `stream_seek`, matching PHP's failure result.
#[test]
fn test_stream_copy_to_stream_offset_seek_failure_is_false() {
    let out = compile_and_run(
        r#"<?php
class NoSeekCopyW {
    public function stream_open($p, $m, $o, &$op): bool { return true; }
    public function stream_seek(int $offset, int $whence): bool { return false; }
    public function stream_read(int $n): string { return "abc"; }
    public function stream_eof(): bool { return true; }
}
stream_wrapper_register("noseekcopy", "NoSeekCopyW");
$src = fopen("noseekcopy://x", "r");
$dst = fopen("php://memory", "r+");
$n = stream_copy_to_stream($src, $dst, null, 1);
echo $n === false ? "false" : "got";
"#,
    );
    assert_eq!(out, "false");
}

/// Verifies a runtime-computed negative length copies to EOF, matching PHP's
/// default `-1` length semantics.
#[test]
fn test_stream_copy_to_stream_runtime_negative_length_copies_all() {
    let out = compile_and_run(
        r#"<?php
function neg_one(): int { return -1; }
$s = fopen("php://memory", "r+");
$d = fopen("php://memory", "r+");
fwrite($s, "copy-runtime-all");
rewind($s);
$n = stream_copy_to_stream($s, $d, neg_one());
rewind($d);
echo $n . ":" . stream_get_contents($d);
fclose($s);
fclose($d);
"#,
    );
    assert_eq!(out, "16:copy-runtime-all");
}

/// Verifies finite `stream_copy_to_stream()` copies from a wrapper source that
/// returns smaller chunks than requested.
#[test]
fn test_stream_copy_to_stream_bounded_wrapper_read_fills_length() {
    let out = compile_and_run(
        r#"<?php
class SlowCopyW {
    public $data; public $pos;
    public function stream_open($p,$m,$o,&$op): bool { $this->data="abcdefghi"; $this->pos=0; return true; }
    public function stream_read($n): string { $c=substr($this->data,$this->pos,2); $this->pos+=strlen($c); return $c; }
    public function stream_eof(): bool { return $this->pos>=strlen($this->data); }
    public function stream_close(): void {}
}
stream_wrapper_register("slowcopy","SlowCopyW");
$src=fopen("slowcopy://x","r");
$dst=fopen("php://memory","r+");
$n=stream_copy_to_stream($src,$dst,5);
rewind($dst);
echo $n . ":" . stream_get_contents($dst);
fclose($src);
fclose($dst);
"#,
    );
    assert_eq!(out, "5:abcde");
}

/// Verifies compiled PHP output for fopen php stdout writes to stdout.
#[test]
fn test_fopen_php_stdout_writes_to_stdout() {
    let out =
        compile_and_run(r#"<?php $h = fopen("php://stdout", "w"); fwrite($h, "via php-wrapper");"#);
    assert_eq!(out, "via php-wrapper");
}

/// Verifies compiled PHP output for fopen php output is stdout alias.
#[test]
fn test_fopen_php_output_is_stdout_alias() {
    let out = compile_and_run(r#"<?php $h = fopen("php://output", "w"); fwrite($h, "aliased");"#);
    assert_eq!(out, "aliased");
}

/// Verifies compiled PHP output for fopen php stream yields resource.
#[test]
fn test_fopen_php_stream_yields_resource() {
    let out = compile_and_run(
        r#"<?php $h = fopen("php://stderr", "w"); echo is_resource($h) ? "y" : "n"; echo get_resource_type($h);"#,
    );
    assert_eq!(out, "ystream");
}

/// Verifies compiled PHP output for fopen php memory round trip.
#[test]
fn test_fopen_php_memory_round_trip() {
    // php://memory is a writable, seekable in-memory stream.
    let out = compile_and_run(
        r#"<?php
$m = fopen("php://memory", "r+");
fwrite($m, "memory contents");
rewind($m);
echo fread($m, 64);
fclose($m);
"#,
    );
    assert_eq!(out, "memory contents");
}

/// Verifies compiled PHP output for fopen php temp seek and tell.
#[test]
fn test_fopen_php_temp_seek_and_tell() {
    // php://temp behaves like php://memory; fseek/ftell work on it.
    let out = compile_and_run(
        r#"<?php
$t = fopen("php://temp", "w+");
fwrite($t, "0123456789");
fseek($t, 4);
echo fread($t, 3);
echo "|";
echo ftell($t);
fclose($t);
"#,
    );
    assert_eq!(out, "456|7");
}

/// Verifies `fopen()` opens `php://` URLs whose text is only known at run time.
///
/// Expected stdout is PHP 8.5's verbatim output for this program. The `php://` dispatch
/// used to exist only in the compile-time literal lowering, so every URL taken from an
/// array went to `open("php://memory")` and returned false with a warning. Covers
/// php-src's ASCII case-insensitive names, the `temp/maxmemory:N` prefix, the owned
/// standard-stream duplicates, and the malformed names that must still fail.
#[test]
fn test_fopen_dynamic_php_urls_open_like_php() {
    let out = compile_and_run(
        r#"<?php
$urls = ['php://memory', 'php://temp', 'php://temp/maxmemory:1024', 'PHP://MEMORY', 'php://Temp',
    'php://stdout', 'php://output', 'PHP://STDOUT', 'php://fd/1', 'php://nope', 'php://fd/abc'];
foreach ($urls as $u) {
    $m = @fopen($u, 'w+');
    echo $u, ' ';
    var_dump($m !== false);
    if ($m === false) {
        continue;
    }
    if (stripos($u, 'mem') !== false || stripos($u, 'temp') !== false) {
        fwrite($m, "hello");
        rewind($m);
        var_dump(fread($m, 10));
    } else {
        fwrite($m, "[$u]\n");
    }
    fclose($m);
}
$e = fopen('php://stderr', 'w');
fclose($e);
echo "stdout still open\n";
"#,
    );
    assert_eq!(
        out,
        "php://memory bool(true)\nstring(5) \"hello\"\nphp://temp bool(true)\nstring(5) \"hello\"\n\
         php://temp/maxmemory:1024 bool(true)\nstring(5) \"hello\"\nPHP://MEMORY bool(true)\n\
         string(5) \"hello\"\nphp://Temp bool(true)\nstring(5) \"hello\"\nphp://stdout bool(true)\n\
         [php://stdout]\nphp://output bool(true)\n[php://output]\nPHP://STDOUT bool(true)\n\
         [PHP://STDOUT]\nphp://fd/1 bool(true)\n[php://fd/1]\nphp://nope bool(false)\n\
         php://fd/abc bool(false)\nstdout still open\n"
    );
}

/// A runtime `php://` URL reaches a user wrapper registered for `php`, as in PHP, instead of
/// the built-in streams: the built-in dispatch must not run ahead of the wrapper table.
#[test]
fn test_fopen_dynamic_php_url_prefers_a_registered_php_wrapper() {
    let out = compile_and_run(
        r#"<?php
class PhpOverride {
    public $context;
    public function stream_open($path, $mode, $options, &$opened) { echo "user wrapper\n"; return true; }
    public function stream_read($n) { return ""; }
    public function stream_eof() { return true; }
    public function stream_stat() { return []; }
}
stream_wrapper_unregister('php');
stream_wrapper_register('php', 'PhpOverride');
$name = $argc > 5 ? "temp" : "memory";
var_dump(fopen("php://" . $name, "r") !== false);
"#,
    );
    assert_eq!(out, "user wrapper\nbool(true)\n");
}

/// A directory handle given to fclose() releases its directory state, so a file that reuses
/// the descriptor number is not reported as a directory by stream_get_meta_data().
#[test]
fn test_fclose_of_a_directory_handle_does_not_leak_dir_metadata() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
$d = opendir('.');
@fclose($d);
$f = fopen('next.txt', 'w');
$m = stream_get_meta_data($f);
echo $m['stream_type'], " ", $m['mode'], "\n";
fclose($f);
unlink('next.txt');
"#,
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(out, "STDIO w\n");
}

/// Verifies an unknown runtime `php://` name warns like php-src and returns false.
///
/// PHP 8.5 prints `Warning: fopen(): Invalid php:// URL specified` followed by the
/// generic open failure; elephc's generic failure line is its usual shortened form.
#[test]
fn test_fopen_dynamic_invalid_php_url_warns() {
    let out = compile_and_run_capture(
        r#"<?php
$u = $argc > 0 ? 'php://nope' : 'php://memory';
var_dump(fopen($u, 'r'));
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "bool(false)\n");
    let invalid = out
        .stderr
        .find("Warning: fopen(): Invalid php:// URL specified")
        .expect(&out.stderr);
    let failed = out.stderr.find("Warning: fopen(): Failed to open stream").expect(&out.stderr);
    assert!(invalid < failed, "{}", out.stderr);
}

/// Verifies compiled PHP output for fopen data uri base64.
#[test]
fn test_fopen_data_uri_base64() {
    // data:// with ;base64 decodes the payload at compile time.
    let out = compile_and_run(
        r#"<?php
$d = fopen("data://text/plain;base64,SGVsbG8gd29ybGQ=", "r");
echo fread($d, 64);
fclose($d);
"#,
    );
    assert_eq!(out, "Hello world");
}

/// Verifies compiled PHP output for fopen data uri percent encoded.
#[test]
fn test_fopen_data_uri_percent_encoded() {
    // A non-base64 data:// payload is percent-decoded (%HH and + → space).
    let out = compile_and_run(
        r#"<?php
$d = fopen("data://text/plain,Hello%20raw%2Bworld", "r");
echo fread($d, 64);
fclose($d);
"#,
    );
    assert_eq!(out, "Hello raw+world");
}

/// Verifies compiled PHP output for fopen data uri invalid returns false.
#[test]
fn test_fopen_data_uri_invalid_returns_false() {
    // A data:// URI without the mandatory comma fails like any bad fopen().
    let out = compile_and_run(
        r#"<?php $d = fopen("data://no-comma-here", "r"); echo is_bool($d) ? "false" : "resource";"#,
    );
    assert_eq!(out, "false");
}

/// `file_get_contents("data://…")` decodes the URI at compile time, exactly like the `fopen`
/// path, for a base64 payload, a percent-encoded payload, and an empty media type.
#[test]
fn test_file_get_contents_data_uri_decodes_at_compile_time() {
    let out = compile_and_run(
        r#"<?php
echo file_get_contents("data://text/plain;base64,SGVsbG8gd29ybGQ="), "|";
echo file_get_contents("data://text/plain,Hello%20raw%2Bworld"), "|";
echo file_get_contents("data://,plain");
"#,
    );
    assert_eq!(out, "Hello world|Hello raw+world|plain");
}

/// One PHAR entry for the test builder: archive name, recorded uncompressed
/// size, the bytes as stored in the data section, and the entry flag word.
struct TestPharEntry<'a> {
    name: &'a str,
    uncompressed_size: u32,
    stored: &'a [u8],
    flags: u32,
}

// Precomputed bzip2 blob for `"bzip2-compressed phar entry. "` repeated eight
// times. bzip2-rs is decode-only, so tests keep this stable fixture inline.
const BZIP2_PHAR_BLOB: &[u8] = &[
    0x42, 0x5a, 0x68, 0x39, 0x31, 0x41, 0x59, 0x26, 0x53, 0x59, 0x61, 0x39,
    0xa6, 0xe8, 0x00, 0x00, 0x1f, 0x99, 0x80, 0x40, 0x03, 0x10, 0x00, 0x3e,
    0x63, 0xdc, 0x30, 0x20, 0x00, 0x70, 0x53, 0x09, 0xa6, 0x80, 0xd3, 0x10,
    0x2a, 0xa8, 0x0c, 0x43, 0x46, 0x1a, 0x9b, 0x0b, 0x0a, 0x0e, 0x46, 0x45,
    0xc5, 0x44, 0xc5, 0x05, 0x46, 0x06, 0xe3, 0xa1, 0x21, 0x03, 0x22, 0x42,
    0xc2, 0xe2, 0x63, 0x02, 0xe2, 0x82, 0x07, 0x82, 0x82, 0x05, 0x44, 0x0f,
    0xc5, 0xdc, 0x91, 0x4e, 0x14, 0x24, 0x18, 0x4e, 0x69, 0xba, 0x00,
];

/// Builds a native-format PHAR (PHP stub + manifest + data section) from
/// explicit per-entry stored bytes and flags, matching the byte layout PHP's
/// `Phar` class produces, without a signature. An uncompressed entry carries the
/// CRC-32 of its bytes, which php (and the reader) checks on an unsigned archive's
/// first read; a compressed entry carries none, so a fixture holding one must be
/// signed ([`write_signed_phar_fixture`]), as php skips the check then. Lets the
/// `phar://` codegen tests exercise uncompressed and gzip (raw-DEFLATE) entries as
/// deterministic, php-free fixtures.
fn build_phar(entries: &[TestPharEntry]) -> Vec<u8> {
    let mut manifest = Vec::new();
    manifest.extend_from_slice(&(entries.len() as u32).to_le_bytes()); // num_files
    manifest.extend_from_slice(&[0x11, 0x00]); // api version (1.1.0)
    manifest.extend_from_slice(&0u32.to_le_bytes()); // global bitmapped flags
    manifest.extend_from_slice(&0u32.to_le_bytes()); // alias length (none)
    manifest.extend_from_slice(&0u32.to_le_bytes()); // manifest metadata length (none)
    for e in entries {
        manifest.extend_from_slice(&(e.name.len() as u32).to_le_bytes());
        manifest.extend_from_slice(e.name.as_bytes());
        manifest.extend_from_slice(&e.uncompressed_size.to_le_bytes());
        manifest.extend_from_slice(&0u32.to_le_bytes()); // timestamp
        manifest.extend_from_slice(&(e.stored.len() as u32).to_le_bytes()); // compressed size
        let crc = if e.flags & 0x0000_f000 == 0 {
            let mut crc = flate2::Crc::new();
            crc.update(e.stored);
            crc.sum()
        } else {
            0
        };
        manifest.extend_from_slice(&crc.to_le_bytes()); // crc32 of an uncompressed entry
        manifest.extend_from_slice(&e.flags.to_le_bytes());
        manifest.extend_from_slice(&0u32.to_le_bytes()); // entry metadata length (none)
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"<?php __HALT_COMPILER(); ?>\r\n");
    out.extend_from_slice(&(manifest.len() as u32).to_le_bytes()); // manifest length
    out.extend_from_slice(&manifest);
    for e in entries {
        out.extend_from_slice(e.stored); // data section: entries in manifest order
    }
    out
}

/// Convenience over [`build_phar`] for plain uncompressed entries (mode 0644).
pub(crate) fn build_minimal_phar(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let raw: Vec<TestPharEntry> = entries
        .iter()
        .map(|(name, content)| TestPharEntry {
            name,
            uncompressed_size: content.len() as u32,
            stored: content,
            flags: 0x0000_01a4,
        })
        .collect();
    build_phar(&raw)
}

/// Writes a native PHAR fixture and signs it with SHA-1, matching the signature a
/// PHP-created phar carries. The default `phar.require_hash=1` policy rejects an
/// unsigned native phar, so prebuilt byte fixtures must be signed before a
/// `phar://` read.
pub(crate) fn write_signed_phar_fixture(path: &std::path::Path, bytes: &[u8]) {
    std::fs::write(path, bytes).unwrap();
    let path_bytes = path.to_string_lossy();
    let signed = unsafe {
        elephc_phar::elephc_phar_sign_hash(path_bytes.as_ptr(), path_bytes.len(), 2)
    };
    assert_eq!(signed, 1, "sign native phar fixture");
}

/// Builds a minimal POSIX tar archive with regular-file entries.
fn build_tar_phar_container(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, content) in entries {
        let mut header = [0u8; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        let size = format!("{:011o}\0", content.len());
        header[124..124 + size.len()].copy_from_slice(size.as_bytes());
        header[156] = b'0';
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        for byte in &mut header[148..156] {
            *byte = b' ';
        }
        let checksum: u32 = header.iter().map(|&b| b as u32).sum();
        let checksum = format!("{:06o}\0 ", checksum);
        header[148..156].copy_from_slice(checksum.as_bytes());
        out.extend_from_slice(&header);
        out.extend_from_slice(content);
        let padded_len = ((content.len() + 511) / 512) * 512;
        out.resize(out.len() + padded_len - content.len(), 0);
    }
    out.extend_from_slice(&[0u8; 1024]);
    out
}

/// Emits one ustar record: a 512-byte header of type `typeflag` (linking to `link` when it
/// is not empty) plus its payload padded to a whole block.
fn tar_record(name: &str, payload: &[u8], typeflag: u8, link: &str) -> Vec<u8> {
    let mut header = [0u8; 512];
    header[..name.len()].copy_from_slice(name.as_bytes());
    let size = format!("{:011o}\0", payload.len());
    header[124..124 + size.len()].copy_from_slice(size.as_bytes());
    header[156] = typeflag;
    header[157..157 + link.len()].copy_from_slice(link.as_bytes());
    header[257..263].copy_from_slice(b"ustar\0");
    header[263..265].copy_from_slice(b"00");
    for byte in &mut header[148..156] {
        *byte = b' ';
    }
    let checksum: u32 = header.iter().map(|&b| b as u32).sum();
    let checksum = format!("{:06o}\0 ", checksum);
    header[148..156].copy_from_slice(checksum.as_bytes());
    let mut out = Vec::from(header);
    out.extend_from_slice(payload);
    let padded_len = ((payload.len() + 511) / 512) * 512;
    out.resize(out.len() + padded_len - payload.len(), 0);
    out
}

/// Builds a POSIX tar archive with both a regular file and typeflag-2 symlink entries.
///
/// Mirrors the PHP-PrettyHorriblePatches E31 fixture: a full-path and a relative
/// symlink point at the regular entry, so a reader that follows links must not
/// rewrite or truncate the link entry name while resolving them.
fn build_tar_phar_symlink_fixture() -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(tar_record("a/b/c/target", b"PAYLOAD", b'0', ""));
    out.extend(tar_record("a/b/c/link", b"", b'2', "a/b/c/target"));
    out.extend(tar_record("a/b/c/relative", b"", b'2', "target"));
    out.extend_from_slice(&[0u8; 1024]);
    out
}

/// Builds a ZIP archive with ordinary store/deflate entries and a central directory. Both
/// records carry each entry's CRC-32, which php (and the reader) checks when the entry opens.
fn build_zip_phar_container(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, content, deflate) in entries {
        let local_offset = out.len() as u32;
        let mut crc = flate2::Crc::new();
        crc.update(content);
        let crc = crc.sum();
        let stored = if *deflate {
            let mut encoder =
                flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
            std::io::Write::write_all(&mut encoder, content).unwrap();
            encoder.finish().unwrap()
        } else {
            content.to_vec()
        };
        let method = if *deflate { 8u16 } else { 0u16 };
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(stored.len() as u32).to_le_bytes());
        out.extend_from_slice(&(content.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&stored);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&method.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&(stored.len() as u32).to_le_bytes());
        central.extend_from_slice(&(content.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&local_offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let central_offset = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&central_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// Verifies compiled PHP output for fopen phar reads uncompressed entry.
#[test]
fn test_fopen_phar_reads_uncompressed_entry() {
    // fopen("phar://archive/entry") reads the named uncompressed entry out of the
    // archive at compile time and serves it as a readable stream. Covers a
    // top-level entry, a nested entry (exercising the cumulative data-offset
    // walk), and a missing entry lowering to false. The archive path must be a
    // literal, so the fixture is written to an absolute temp path embedded below.
    let phar = build_minimal_phar(&[
        ("hello.txt", b"Hello from phar!\n"),
        ("dir/inner.txt", b"inner content here"),
    ]);
    let path = std::env::temp_dir().join(format!("elephc_phar_m1_read_{}.phar", std::process::id()));
    write_signed_phar_fixture(&path, &phar);
    let src = format!(
        r#"<?php
$f = fopen("phar://{p}/hello.txt", "r");
echo fread($f, 100);
fclose($f);
$g = fopen("phar://{p}/dir/inner.txt", "r");
echo "[" . fread($g, 100) . "]";
fclose($g);
$m = @fopen("phar://{p}/nope.txt", "r");
echo "|" . ($m === false ? "false" : "open");
"#,
        p = path.display()
    );
    let out = compile_and_run(&src);
    std::fs::remove_file(&path).ok();
    assert_eq!(out, "Hello from phar!\n[inner content here]|false");
}

/// Verifies a literal `phar://` `file_get_contents()` honors PHP's `$offset`/`$length` window.
///
/// The entry bytes are extracted at COMPILE time and served from read-only `.data`, so the
/// windowing path — which trims its input in place and frees a failed read — must copy them into
/// an owned string first. Without that copy the trim would move and free a rodata pointer.
#[test]
fn test_file_get_contents_literal_phar_entry_honors_offset_and_length() {
    let phar = build_minimal_phar(&[("hello.txt", b"Hello from phar!\n")]);
    let path =
        std::env::temp_dir().join(format!("elephc_phar_fgc_range_{}.phar", std::process::id()));
    write_signed_phar_fixture(&path, &phar);
    let src = format!(
        r#"<?php
var_dump(file_get_contents("phar://{p}/hello.txt"));
var_dump(file_get_contents("phar://{p}/hello.txt", false, null, 6, 4));
var_dump(file_get_contents("phar://{p}/hello.txt", false, null, -6, 5));
var_dump(@file_get_contents("phar://{p}/hello.txt", false, null, -99));
"#,
        p = path.display()
    );
    let out = compile_and_run(&src);
    std::fs::remove_file(&path).ok();
    assert_eq!(
        out,
        "string(17) \"Hello from phar!\n\"\nstring(4) \"from\"\nstring(5) \"phar!\"\nbool(false)\n"
    );
}

/// Runtime phar:// read: when the archive path arrives via a variable (not a
/// compile-time literal), `fopen` routes through `__rt_fopen_maybe_phar` →
/// `__rt_phar_read_entry`, which reads and parses the archive at run time and
/// materializes the entry as a readable stream. Reads the nested (2nd) entry to
/// validate the cumulative data-offset walk, and a missing entry → false.
#[test]
fn test_fopen_phar_runtime_path_reads_entry() {
    let phar = build_minimal_phar(&[
        ("hello.txt", b"Hello from phar!\n"),
        ("dir/inner.txt", b"inner content here"),
    ]);
    let path = std::env::temp_dir().join(format!("elephc_phar_m2_rt_{}.phar", std::process::id()));
    write_signed_phar_fixture(&path, &phar);
    let src = format!(
        r#"<?php
$p = "{p}";
$f = fopen("phar://" . $p . "/dir/inner.txt", "r");
echo fread($f, 100);
fclose($f);
$m = @fopen("phar://" . $p . "/nope.txt", "r");
echo "|" . ($m === false ? "false" : "open");
"#,
        p = path.display()
    );
    let out = compile_and_run(&src);
    std::fs::remove_file(&path).ok();
    assert_eq!(out, "inner content here|false");
}

/// phar:// write Milestone 1: `fopen("phar://...","w")` + `fwrite` + `fclose`
/// assembles a valid single-entry uncompressed phar that sets the
/// PHAR_HDR_SIGNATURE (0x10000) global flag and appends a SHA-256 signature
/// trailer (`raw-sha256 ++ LE32(0x0003) ++ "GBMB"`), so real PHP — which
/// requires a hash by default — accepts the archive. elephc's own phar reader is
/// compile-time (it reads the archive during compilation), so a runtime-written
/// archive can't be read back in the same program; this test verifies the
/// on-disk bytes directly. (Manually confirmed that real PHP's `new Phar(...)`
/// reads the entry back.)
#[test]
fn test_fopen_phar_write_signs_single_entry() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
$f = fopen("phar://out.phar/hello.txt", "w");
$n = fwrite($f, "payload-data");
echo (fclose($f) ? "ok" : "fail") . $n;
"#,
    );
    assert_eq!(out, "ok12");
    let bytes = fs::read(dir.join("out.phar")).expect("phar archive written");
    // Global manifest flags carry PHAR_HDR_SIGNATURE (0x00010000) at offset 39
    // (29-byte stub + manifest_len(4) + num_files(4) + api_version(2)).
    assert_eq!(
        &bytes[39..43],
        &[0x00, 0x00, 0x01, 0x00],
        "PHAR_HDR_SIGNATURE flag not set"
    );
    // Signature trailer: <32 raw SHA-256 bytes> ++ LE32(0x0003 = Phar::SHA256) ++ "GBMB".
    let tail = &bytes[bytes.len() - 8..];
    assert_eq!(&tail[0..4], &[0x03, 0x00, 0x00, 0x00], "signature type not SHA-256");
    assert_eq!(&tail[4..8], b"GBMB", "phar magic missing");
}

/// `file_put_contents("phar://archive/entry", $data)` writes a signed
/// single-entry phar in one call (reusing the fopen-write runtime), returning
/// the byte count. Verifies the returned count and the on-disk signature bytes.
/// (Manually confirmed real PHP reads the entry back.)
#[test]
fn test_file_put_contents_phar_writes_signed_entry() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
echo file_put_contents("phar://out.phar/note.txt", "via fpc");
"#,
    );
    assert_eq!(out, "7"); // strlen("via fpc")
    let bytes = fs::read(dir.join("out.phar")).expect("phar archive written");
    assert_eq!(
        &bytes[39..43],
        &[0x00, 0x00, 0x01, 0x00],
        "PHAR_HDR_SIGNATURE flag not set"
    );
    let tail = &bytes[bytes.len() - 8..];
    assert_eq!(&tail[0..4], &[0x03, 0x00, 0x00, 0x00], "signature type not SHA-256");
    assert_eq!(&tail[4..8], b"GBMB", "phar magic missing");
}

/// EIR phar:// write streams seed the runtime PHAR writer instead of falling
/// through to a literal filesystem path named `phar://...`.
#[test]
fn test_fopen_phar_write_runtime_readback() {
    let out = compile_and_run(
        r#"<?php
$f = fopen("phar://streamed.phar/hello.txt", "w");
echo fwrite($f, "streamed") . "|";
echo (fclose($f) ? "closed" : "failed") . "|";
$archive = "streamed.phar";
echo file_get_contents("phar://" . $archive . "/hello.txt");
"#,
    );
    assert_eq!(out, "8|closed|streamed");
}

/// EIR one-shot phar:// writes use the same signed archive runtime as
/// `fopen()` + `fwrite()` + `fclose()` and are readable through a runtime URL.
#[test]
fn test_file_put_contents_phar_runtime_readback() {
    let out = compile_and_run(
        r#"<?php
echo file_put_contents("phar://single.phar/note.txt", "via fpc") . "|";
$archive = "single.phar";
echo file_get_contents("phar://" . $archive . "/note.txt");
"#,
    );
    assert_eq!(out, "7|via fpc");
}

/// A literal `phar://` write stores the entry name php stores, folded and checked as runtime
/// write URLs and reads are: `./n.txt`, `q.txt/`, `a.ini?x`, `//x.txt` and `sub/../f.txt` store
/// `n.txt`, `q.txt`, `a.ini`, `x.txt` and `f.txt`, and `s*t.txt` is refused, so runtime reads
/// of php's names find them (the literal write used to store the name as written). The output
/// is php 8.5.10's with `phar.readonly=0`, except the refused `file_put_contents()`, which php
/// answers `false` and elephc `-1`, as it does for every failed write (#3006).
#[test]
fn test_literal_phar_writes_store_php_entry_names() {
    let out = compile_and_run(
        r#"<?php
var_dump(file_put_contents("phar://out.phar/./n.txt", "N"));
var_dump(file_put_contents("phar://out.phar/q.txt/", "Q"));
var_dump(file_put_contents("phar://out.phar/a.ini?x", "A"));
var_dump(file_put_contents("phar://out.phar//x.txt", "X"));
var_dump(@file_put_contents("phar://out.phar/s*t.txt", "S"));
$f = fopen("phar://out.phar/sub/../f.txt", "w");
fwrite($f, "F");
fclose($f);
var_dump(@fopen("phar://out.phar/s*t.txt", "w"));
$base = "phar://out" . ".phar/";
foreach (["n.txt", "q.txt", "a.ini", "x.txt", "f.txt", "./n.txt", "s*t.txt"] as $entry) {
    echo $entry, " = ", var_export(@file_get_contents($base . $entry), true), "\n";
}
$names = [];
foreach (new Phar("out.phar") as $file) {
    $names[] = $file->getFilename();
}
sort($names);
echo implode(",", $names), "\n";
"#,
    );
    assert_eq!(
        out,
        "int(1)\nint(1)\nint(1)\nint(1)\nint(-1)\nbool(false)\nn.txt = 'N'\nq.txt = 'Q'\n\
         a.ini = 'A'\nx.txt = 'X'\nf.txt = 'F'\n./n.txt = 'N'\ns*t.txt = false\n\
         a.ini,f.txt,n.txt,q.txt,x.txt\n"
    );
}

/// Repeated phar:// file_put_contents() calls update a native PHAR in place,
/// preserving previously written entries instead of rewriting a single-entry archive.
#[test]
fn test_file_put_contents_phar_preserves_existing_entries() {
    let out = compile_and_run(
        r#"<?php
echo file_put_contents("phar://multi.phar/one.txt", "alpha") . "|";
echo file_put_contents("phar://multi.phar/dir/two.txt", "bravo") . "|";
echo file_put_contents("phar://multi.phar/one.txt", "updated") . "|";
$archive = "multi.phar";
echo file_get_contents("phar://" . $archive . "/one.txt") . "|";
echo file_get_contents("phar://" . $archive . "/dir/two.txt");
"#,
    );
    assert_eq!(out, "5|5|7|updated|bravo");
}

/// fopen()+fwrite()+fclose() phar:// writes also use the native PHAR
/// read-modify-write bridge, so stream writes preserve earlier entries.
#[test]
fn test_fopen_phar_write_preserves_existing_entries() {
    let out = compile_and_run(
        r#"<?php
echo file_put_contents("phar://stream_multi.phar/one.txt", "alpha") . "|";
$f = fopen("phar://stream_multi.phar/two.txt", "w");
echo fwrite($f, "stream") . "|";
echo (fclose($f) ? "closed" : "failed") . "|";
$archive = "stream_multi.phar";
echo file_get_contents("phar://" . $archive . "/one.txt") . "|";
echo file_get_contents("phar://" . $archive . "/two.txt");
"#,
    );
    assert_eq!(out, "5|6|closed|alpha|stream");
}

/// Runtime-built phar:// URLs passed to file_put_contents() route through the
/// native PHAR URL bridge instead of writing a literal filesystem path.
#[test]
fn test_file_put_contents_dynamic_phar_url_preserves_existing_entries() {
    let out = compile_and_run(
        r#"<?php
$archive = "dynamic_multi.phar";
echo file_put_contents("phar://" . $archive . "/one.txt", "alpha") . "|";
echo file_put_contents("phar://" . $archive . "/dir/two.txt", "bravo") . "|";
echo file_get_contents("phar://" . $archive . "/one.txt") . "|";
echo file_get_contents("phar://" . $archive . "/dir/two.txt");
"#,
    );
    assert_eq!(out, "5|5|alpha|bravo");
}

/// Runtime-built phar:// URLs passed to write-mode fopen() preserve the full URL
/// until fclose(), then update the native PHAR through the URL bridge.
#[test]
fn test_fopen_dynamic_phar_write_preserves_existing_entries() {
    let out = compile_and_run(
        r#"<?php
$archive = "dynamic_stream.phar";
echo file_put_contents("phar://" . $archive . "/one.txt", "alpha") . "|";
$f = fopen("phar://" . $archive . "/dir/two.txt", "w");
echo fwrite($f, "stream") . "|";
echo (fclose($f) ? "closed" : "failed") . "|";
echo file_get_contents("phar://" . $archive . "/one.txt") . "|";
echo file_get_contents("phar://" . $archive . "/dir/two.txt");
"#,
    );
    assert_eq!(out, "5|6|closed|alpha|stream");
}

/// Concurrent phar:// write streams keep independent payload buffers and
/// finalize through their own descriptors, including mixed literal/dynamic URLs.
#[test]
fn test_fopen_concurrent_phar_write_streams_preserve_entries() {
    let out = compile_and_run(
        r#"<?php
$archive = "concurrent_streams.phar";
$one = fopen("phar://concurrent_streams.phar/one.txt", "w");
$two = fopen("phar://" . $archive . "/two.txt", "w");
echo fwrite($two, "bravo") . "|";
echo fwrite($one, "alpha") . "|";
echo (fclose($one) ? "one" : "fail-one") . "|";
echo (fclose($two) ? "two" : "fail-two") . "|";
echo file_get_contents("phar://" . $archive . "/one.txt") . "|";
echo file_get_contents("phar://" . $archive . "/two.txt");
"#,
    );
    assert_eq!(out, "5|5|one|two|alpha|bravo");
}

/// `phar://` writes to a `.tar` archive create/update a tar container through
/// the Rust bridge, and the runtime reader can read both entries back.
#[test]
fn test_file_put_contents_phar_tar_archive_runtime_readback() {
    let out = compile_and_run(
        r#"<?php
echo file_put_contents("phar://out.tar/one.txt", "alpha") . "|";
echo file_put_contents("phar://out.tar/dir/two.txt", "bravo") . "|";
$archive = "out.tar";
echo file_get_contents("phar://" . $archive . "/one.txt") . "|";
echo file_get_contents("phar://" . $archive . "/dir/two.txt");
"#,
    );
    assert_eq!(out, "5|5|alpha|bravo");
}

/// `phar://` writes to a `.zip` archive create/update a ZIP container through
/// the Rust bridge, and the runtime reader can read both entries back.
#[test]
fn test_file_put_contents_phar_zip_archive_runtime_readback() {
    let out = compile_and_run(
        r#"<?php
echo file_put_contents("phar://out.zip/one.txt", "alpha") . "|";
echo file_put_contents("phar://out.zip/dir/two.txt", "bravo") . "|";
$archive = "out.zip";
echo file_get_contents("phar://" . $archive . "/one.txt") . "|";
echo file_get_contents("phar://" . $archive . "/dir/two.txt");
"#,
    );
    assert_eq!(out, "5|5|alpha|bravo");
}

/// `unlink("phar://...")` removes one archive entry while preserving sibling
/// entries across native PHAR, tar, and ZIP containers.
#[test]
fn test_unlink_phar_entries_preserves_siblings() {
    let out = compile_and_run(
        r#"<?php
file_put_contents("phar://delete.phar/one.txt", "alpha");
file_put_contents("phar://delete.phar/two.txt", "bravo");
echo (unlink("phar://delete.phar/one.txt") ? "u|" : "bad|");
$phar = "delete.phar";
echo (file_get_contents("phar://" . $phar . "/one.txt") === false ? "missing|" : "bad|");
echo file_get_contents("phar://" . $phar . "/two.txt") . "|";
file_put_contents("phar://delete.tar/one.txt", "tar-one");
file_put_contents("phar://delete.tar/two.txt", "tar-two");
echo (unlink("phar://delete.tar/one.txt") ? "u|" : "bad|");
$tar = "delete.tar";
echo file_get_contents("phar://" . $tar . "/two.txt") . "|";
file_put_contents("phar://delete.zip/one.txt", "zip-one");
file_put_contents("phar://delete.zip/two.txt", "zip-two");
echo (unlink("phar://delete.zip/one.txt") ? "u|" : "bad|");
$zip = "delete.zip";
echo file_get_contents("phar://" . $zip . "/two.txt") . "|";
echo (unlink("phar://delete.zip/missing.txt") ? "bad" : "missing");
"#,
    );
    assert_eq!(
        out,
        "u|missing|bravo|u|tar-two|u|zip-two|missing"
    );
}

/// `Phar` and `PharData` expose a minimal OOP ArrayAccess surface that maps bracket
/// reads/writes/isset to the archive. As in php 8.5.10, a `PharFileInfo` names the archive by
/// its absolute path and reading a missing entry throws `BadMethodCallException`.
#[test]
fn test_phar_oop_array_access_read_write() {
    let out = compile_and_run(
        r#"<?php
$p = new Phar("oop.phar");
$p["one.txt"] = "alpha";
$p["dir/two.txt"] = "bravo";
echo class_exists("phar") ? "class|" : "missing|";
echo class_exists("pharfileinfo") ? "info-class|" : "missing-info|";
echo ($p instanceof ArrayAccess) ? "aa|" : "no-aa|";
$info = $p["one.txt"];
echo ($info instanceof SplFileInfo) ? "spl-info|" : "bad-info|";
echo get_class($info) . "|";
echo $info->getContent() . "|";
echo $info->getFilename() . "|";
echo $info->getPathname() === "phar://" . __DIR__ . "/oop.phar/one.txt" ? "abs-path|" : "bad-path|";
echo $p["dir/two.txt"]->getContent() . "|";
try {
    $p["missing.txt"];
    echo "bad|";
} catch (BadMethodCallException $e) {
    echo $e->getMessage() . "|";
}
echo (isset($p["one.txt"]) ? "yes|" : "no|");
echo (isset($p["missing.txt"]) ? "bad|" : "no|");
$pd = new PharData("oop.tar");
$pd["note.txt"] = "tar";
echo $pd["note.txt"]->getContent() . "|";
echo Phar::GZ . "|" . PharData::TAR;
"#,
    );
    assert_eq!(
        out,
        "class|info-class|aa|spl-info|PharFileInfo|alpha|one.txt|abs-path|bravo|Entry missing.txt does not exist|yes|no|tar|4096|2"
    );
}

/// Tar symlink entries are entries, as php 8.5.10 and 8.6 keep them: `isset()` finds both the
/// absolute and the relative link and a read of the link reads its target, without rewriting
/// the link name or crashing a later read.
#[test]
fn test_phar_tar_symlink_entries_do_not_mutate_names_or_crash() {
    let tar = build_tar_phar_symlink_fixture();
    let path_buf = std::env::temp_dir().join(format!(
        "elephc_phar_tar_symlink_{}.tar",
        std::process::id()
    ));
    std::fs::write(&path_buf, &tar).unwrap();
    let path = path_buf.to_string_lossy();
    let out = compile_and_run(&format!(
        r#"<?php
$p = new PharData("{path}");
echo $p["a/b/c/target"]->getContent() === "PAYLOAD" ? "target|" : "bad-target|";
echo isset($p["a/b/c/link"]) ? "link|" : "absent|";
echo isset($p["a/b/c/relative"]) ? "relative|" : "absent|";
echo @file_get_contents("phar://{path}/a/b/c/link") === false ? "missing|" : "read|";
echo $p["a/b/c/target"]->getContent() === "PAYLOAD" ? "stable|" : "mutated|";
echo @file_get_contents("phar://{path}/a/b/c/target") === "PAYLOAD" ? "read-target" : "bad-read";
"#
    ));
    std::fs::remove_file(&path_buf).ok();
    assert_eq!(out, "target|link|relative|read|stable|read-target");
}

/// `isset()` on a `PharData` asks `offsetExists()`, which finds a name as php 8.5.10 does: as
/// the manifest keys it (a directory record, a link and `.pharx` included) but never a magic
/// name under `.phar/` or `.phar\`, or as a virtual directory (`sub`, `.phar`), with none of
/// the `phar://` folding of a trailing `/`, a `./` or a leading `/`.
#[test]
fn test_phar_offset_exists_finds_names_as_php_does() {
    let mut tar = Vec::new();
    tar.extend(tar_record("a.ini", b"a=1\n", b'0', ""));
    tar.extend(tar_record("sub/d.ini", b"d=1\n", b'0', ""));
    tar.extend(tar_record("empty/", b"", b'5', ""));
    tar.extend(tar_record(".phar/x.ini", b"x=1\n", b'0', ""));
    tar.extend(tar_record(".pharx", b"X", b'0', ""));
    tar.extend(tar_record(".phar\\y.ini", b"Y", b'0', ""));
    tar.extend(tar_record("l.ini", b"", b'2', "a.ini"));
    tar.extend_from_slice(&[0u8; 1024]);
    let path_buf = std::env::temp_dir().join(format!(
        "elephc_phar_offset_exists_{}.tar",
        std::process::id()
    ));
    std::fs::write(&path_buf, &tar).unwrap();
    let path = path_buf.to_string_lossy();
    let out = compile_and_run(&format!(
        r#"<?php
$p = new PharData("{path}");
foreach (["a.ini", "a.ini/", "./a.ini", "sub", "sub/", "empty", "empty/", ".phar/x.ini", ".phar", ".pharx", "l.ini", "missing", "", "/a.ini", "sub/d.ini", ".phar\\y.ini"] as $n) {{
    echo $n, ":", isset($p[$n]) ? "yes" : "no", "|";
}}
"#
    ));
    std::fs::remove_file(&path_buf).ok();
    assert_eq!(
        out,
        "a.ini:yes|a.ini/:no|./a.ini:no|sub:yes|sub/:no|empty:yes|empty/:no|.phar/x.ini:no|.phar:yes|.pharx:yes|l.ini:yes|missing:no|:no|/a.ini:no|sub/d.ini:yes|.phar\\y.ini:no|"
    );
}

/// The `Phar` ArrayAccess methods, `addFromString()` and `delete()` take the entry name as php
/// 8.5.10's do, as written and never folded as a `phar://` URL is: `offsetGet()` finds
/// `a.ini/` but not `./a.ini`, refuses `sub/../a.ini` and `/a.ini` with php's exceptions and
/// the `.phar` names with php's refusals; writes store `./w.ini` as written, `/b.ini` as
/// `b.ini` and `q.ini/` as `q.ini`, and refuse the stub, the alias, magic, empty, starred and
/// directory names; `offsetUnset()` and `delete()` take only an exact name, and a NUL byte in
/// the name is php's `ValueError`.
#[test]
fn test_phar_oop_entry_names_follow_php() {
    let mut tar = Vec::new();
    tar.extend(tar_record(".phar/stub.php", b"<?php __HALT_COMPILER(); ?>", b'0', ""));
    tar.extend(tar_record("a.ini", b"a=1\n", b'0', ""));
    tar.extend(tar_record("sub/d.ini", b"d=1\n", b'0', ""));
    tar.extend(tar_record(".pharx", b"X", b'0', ""));
    tar.extend(tar_record("empty/", b"", b'5', ""));
    tar.extend_from_slice(&[0u8; 1024]);
    let path_buf = std::env::temp_dir().join(format!(
        "elephc_phar_oop_entry_names_{}.phar.tar",
        std::process::id()
    ));
    std::fs::write(&path_buf, &tar).unwrap();
    let f = path_buf.to_string_lossy().into_owned();
    let source = r#"<?php
function op(Phar $p, string $op, string $n): string {
    try {
        if ($op === "get") {
            return "ok:" . $p[$n]->getPathname();
        }
        if ($op === "read") {
            return "ok:" . trim($p[$n]->getContent());
        }
        if ($op === "set") {
            $p[$n] = "V";
            return "ok";
        }
        if ($op === "add") {
            $p->addFromString($n, "V");
            return "ok";
        }
        if ($op === "unset") {
            unset($p[$n]);
            return "ok";
        }
        if ($op === "isset") {
            return isset($p[$n]) ? "yes" : "no";
        }
        return $p->delete($n) ? "ok:true" : "ok:false";
    } catch (Throwable $e) {
        return get_class($e) . ":" . $e->getMessage();
    }
}
$p = new Phar("@PATH@");
$cases = [
    ["read", "a.ini/"], ["get", "a.ini/"], ["get", "./a.ini"], ["get", "/a.ini"], ["get", "sub/../a.ini"],
    ["get", "sub"], ["get", "missing"], ["get", ".phar/stub.php"], ["get", ".phar"], ["get", "a\0b"],
    ["set", ".phar/stub.php"], ["set", ".phar/alias.txt"], ["set", ".phar/x"], ["set", ""], ["set", "s*t"],
    ["set", "empty"], ["set", "./w.ini"], ["set", "/b.ini"], ["set", "q.ini/"], ["add", ".phar/x"], ["add", "./z.ini"],
    ["isset", "./w.ini"], ["isset", "w.ini"], ["isset", "b.ini"], ["isset", "q.ini"], ["isset", "./z.ini"],
    ["unset", "a.ini/"], ["unset", "./a.ini"], ["isset", "a.ini"], ["delete", "nope"], ["delete", "a.ini/"],
    ["delete", "sub/d.ini"], ["isset", "sub/d.ini"], ["unset", "a.ini"], ["isset", "a.ini"], ["unset", "a\0b"],
];
foreach ($cases as $c) {
    echo $c[0], " ", str_replace("\0", "<NUL>", $c[1]), " => ", op($p, $c[0], $c[1]), "\n";
}
"#
    .replace("@PATH@", &f);
    // php ran it with `phar.require_hash=0`, which an unsigned tar phar needs.
    let out = compile_and_run_with_env(
        &source,
        &[("ELEPHC_PHAR_REQUIRE_HASH", std::ffi::OsStr::new("0"))],
    );
    std::fs::remove_file(&path_buf).ok();
    let expected = format!(
        r#"read a.ini/ => ok:a=1
get a.ini/ => ok:phar://{f}/a.ini
get ./a.ini => BadMethodCallException:Entry ./a.ini does not exist
get /a.ini => RuntimeException:Cannot access phar file entry '//a.ini' in archive '{f}', phar error: invalid path "//a.ini" contains double slash
get sub/../a.ini => BadMethodCallException:Entry sub/../a.ini does not exist, phar error: invalid path "sub/../a.ini" contains upper directory reference
get sub => ok:phar://{f}/sub
get missing => BadMethodCallException:Entry missing does not exist
get .phar/stub.php => BadMethodCallException:Cannot get stub ".phar/stub.php" directly in phar "{f}", use getStub
get .phar => BadMethodCallException:Cannot directly get any files or directories in magic ".phar" directory
get a<NUL>b => ValueError:Phar::offsetGet(): Argument #1 ($localName) must not contain any null bytes
set .phar/stub.php => BadMethodCallException:Cannot set stub ".phar/stub.php" directly in phar "{f}", use setStub
set .phar/alias.txt => BadMethodCallException:Cannot set alias ".phar/alias.txt" directly in phar "{f}", use setAlias
set .phar/x => BadMethodCallException:Cannot set any files or directories in magic ".phar" directory
set  => BadMethodCallException:Entry  does not exist and cannot be created: phar error: file "" in phar "{f}" must not be empty
set s*t => BadMethodCallException:Entry s*t does not exist and cannot be created: phar error: invalid path "s*t" contains star
set empty => BadMethodCallException:Entry empty does not exist and cannot be created: phar error: unable to add new entry "empty" to phar "{f}"
set ./w.ini => ok
set /b.ini => ok
set q.ini/ => ok
add .phar/x => BadMethodCallException:Cannot create any files in magic ".phar" directory
add ./z.ini => ok
isset ./w.ini => yes
isset w.ini => no
isset b.ini => yes
isset q.ini => yes
isset ./z.ini => yes
unset a.ini/ => ok
unset ./a.ini => ok
isset a.ini => yes
delete nope => BadMethodCallException:Entry nope does not exist and cannot be deleted
delete a.ini/ => BadMethodCallException:Entry a.ini/ does not exist and cannot be deleted
delete sub/d.ini => ok:true
isset sub/d.ini => no
unset a.ini => ok
isset a.ini => no
unset a<NUL>b => ValueError:Phar::offsetUnset(): Argument #1 ($localName) must not contain any null bytes
"#
    );
    assert_eq!(out, expected);
}

/// `new PharData()` refuses what php 8.5.10's loader refuses, with the generic message where
/// php names the loader's error (#2942): a tar whose first checksum fails, named `.tar` or
/// `.tar.gz` (php's `phar_is_tar()` takes it for a tar by its name, then fails it), the same
/// bytes named `.bin` (a native PHAR with a truncated manifest), a later checksum failure and
/// an empty ZIP. A sound data tar opens.
#[test]
fn test_phar_data_constructor_refuses_archives_php_refuses() {
    let stub = tar_record(".phar/stub.php", b"<?php __HALT_COMPILER(); ?>\n", b'0', "");
    let ini = tar_record("a.ini", b"a=1\n", b'0', "");
    let corrupt = |record: &[u8]| {
        let mut record = record.to_vec();
        record[150] = if record[150] == b'7' { b'6' } else { record[150] + 1 };
        record
    };
    let tar = |records: &[&[u8]]| {
        let mut out = records.concat();
        out.extend_from_slice(&[0u8; 1024]);
        out
    };
    let first_bad = tar(&[&corrupt(&stub), &ini]);
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut gzip, &first_bad).unwrap();
    let mut empty_zip = b"PK\x05\x06".to_vec();
    empty_zip.resize(22, 0);
    let dir = std::env::temp_dir().join(format!("elephc_phar_data_refusals_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, bytes) in [
        ("broken.tar", first_bad.clone()),
        ("broken.tar.gz", gzip.finish().unwrap()),
        ("broken.bin", first_bad),
        ("second.tar", tar(&[&stub, &corrupt(&ini)])),
        ("empty.zip", empty_zip),
        ("good.tar", tar(&[&ini])),
    ] {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    let source = r#"<?php
function probe(string $dir, string $n): void {
    try {
        $p = new PharData($dir . "/" . $n);
        echo "$n: opened, count ", count($p), "\n";
    } catch (Throwable $e) {
        echo "$n: ", get_class($e), ": ", str_replace($dir, "D", $e->getMessage()), "\n";
    }
}
foreach (["broken.tar", "broken.tar.gz", "broken.bin", "second.tar", "empty.zip", "good.tar"] as $n) {
    probe("@DIR@", $n);
}
"#
    .replace("@DIR@", &dir.to_string_lossy());
    let out = compile_and_run(&source);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        out,
        "broken.tar: UnexpectedValueException: phar \"D/broken.tar\" is not a valid phar archive\n\
         broken.tar.gz: UnexpectedValueException: phar \"D/broken.tar.gz\" is not a valid phar archive\n\
         broken.bin: UnexpectedValueException: phar \"D/broken.bin\" is not a valid phar archive\n\
         second.tar: UnexpectedValueException: phar \"D/second.tar\" is not a valid phar archive\n\
         empty.zip: UnexpectedValueException: phar \"D/empty.zip\" is not a valid phar archive\n\
         good.tar: opened, count 1\n"
    );
}

/// php 8.5.10 lists an entry whose payload does not read and keeps the stub: a signed native
/// phar whose last entry runs past the end of the file (that entry then reads up to that end),
/// one whose entry is flagged gzip over bytes that are not, and a zip whose last payload is
/// written short all count two entries, and only the bad entry's read fails. A native phar
/// that repeats a name keeps its first record. elephc's listing decoded every payload, so the
/// first three opened with no entries and the default stub, and the last listed the name
/// twice. The archives are written by the program; the output is php 8.5.10's.
#[test]
fn test_phar_listing_keeps_entries_whose_payload_does_not_read() {
    let out = compile_and_run(
        r#"<?php
// a SHA-1 signed native phar of `$records` ([name, stored bytes, declared size, flags]), `$cut`
// bytes cut from its end before the signature
function native_phar(array $records, int $cut): string {
    $manifest = "";
    $data = "";
    foreach ($records as $record) {
        $manifest .= pack("V", strlen($record[0])) . $record[0]
            . pack("VVVVVV", $record[2], 0, strlen($record[1]), crc32($record[1]), $record[3], 0);
        $data .= $record[1];
    }
    $manifest = pack("V", count($records)) . "\x11\x10" . pack("VVV", 0x10000, 0, 0) . $manifest;
    $phar = "<?php __HALT_COMPILER(); ?>\r\n" . pack("V", strlen($manifest)) . $manifest . $data;
    $phar = substr($phar, 0, strlen($phar) - $cut);
    return $phar . sha1($phar, true) . pack("V", 2) . "GBMB";
}
// a zip of stored `$entries` (name => contents) whose last payload is written `$short` bytes short
function zip_archive(array $entries, int $short): string {
    $local = "";
    $central = "";
    $last = count($entries) - 1;
    $i = 0;
    foreach ($entries as $name => $contents) {
        $name = (string) $name;
        $head = pack("vvvvvVVVvv", 20, 0, 0, 0, 0, crc32($contents), strlen($contents), strlen($contents), strlen($name), 0);
        $central .= "PK\x01\x02" . pack("v", 20) . $head . pack("vvvVV", 0, 0, 0, 0, strlen($local)) . $name;
        $written = $i == $last ? substr($contents, 0, strlen($contents) - $short) : $contents;
        $local .= "PK\x03\x04" . $head . $name . $written;
        $i++;
    }
    return $local . $central . "PK\x05\x06" . pack("vvvvVVv", 0, 0, count($entries), count($entries), strlen($central), strlen($local), 0);
}
// the entry reads of `$file`
function reads(string $file): void {
    echo ", a ", json_encode(@file_get_contents("phar://$file/a.ini"));
    $b = @file_get_contents("phar://$file/b.ini");
    echo ", b ", $b === false ? "false" : bin2hex($b), "\n";
}
$a = ["a.ini", "k=from-phar\n", 12, 0x1a4];
$natives = [
    "cut.phar" => native_phar([$a, ["b.ini", str_repeat("j", 40), 40, 0x1a4]], 35),
    "notgzip.phar" => native_phar([$a, ["b.ini", "notgzip", 7, 0x1a4 | 0x1000]], 0),
    "twice.phar" => native_phar([["a.ini", "first\n", 6, 0x1a4], ["a.ini", "second\n", 7, 0x1a4]], 0),
];
foreach ($natives as $file => $bytes) {
    file_put_contents($file, $bytes);
    $p = new Phar($file);
    echo $file, ": count ", count($p), ",";
    foreach ($p as $name => $info) {
        echo " ", basename($name);
    }
    echo ", stub ", json_encode($p->getStub());
    reads($file);
    unlink($file);
}
file_put_contents("short.zip", zip_archive(["a.ini" => "k=from-zip\n", "b.ini" => "j=2\n"], 2));
$d = new PharData("short.zip");
echo "short.zip: count ", count($d), ",";
foreach ($d as $name => $info) {
    echo " ", basename($name);
}
reads("short.zip");
unlink("short.zip");
"#,
    );
    assert_eq!(
        out,
        "cut.phar: count 2, a.ini b.ini, stub \"<?php __HALT_COMPILER(); ?>\\r\\n\", a \"k=from-phar\\n\", b 6a6a6a6a6a2a53ac39164618a95b0301eaa27193744b97718f0200000047424d42\n\
         notgzip.phar: count 2, a.ini b.ini, stub \"<?php __HALT_COMPILER(); ?>\\r\\n\", a \"k=from-phar\\n\", b false\n\
         twice.phar: count 1, a.ini, stub \"<?php __HALT_COMPILER(); ?>\\r\\n\", a \"first\\n\", b false\n\
         short.zip: count 2, a.ini b.ini, a \"k=from-zip\\n\", b false\n"
    );
}

/// php 8.5.10 keys a native or zip directory record without its `/`: `delete("dir")` and
/// `unset($p["dir"])` remove it, and a `phar://` write onto it, named with or without the `/`,
/// fails and leaves it. elephc answered the delete and the unset without removing the stored
/// `dir/`, and added a file beside the directory on a write. The archives are written by the
/// program; the output is php 8.5.10's, with a refused write compared to 0 (#3006).
#[test]
fn test_phar_directory_records_delete_and_refuse_writes_as_php_does() {
    let out = compile_and_run(
        r#"<?php
// a SHA-1 signed native phar (API 1.1.1) of `$names` (name => contents; a name ending in `/`
// is a directory)
function native_phar(array $names): string {
    $manifest = "";
    $data = "";
    foreach ($names as $name => $contents) {
        $name = (string) $name;
        $manifest .= pack("V", strlen($name)) . $name
            . pack("VVVVVV", strlen($contents), 0, strlen($contents), crc32($contents), 0x1a4, 0);
        $data .= $contents;
    }
    $manifest = pack("V", count($names)) . "\x11\x10" . pack("VVV", 0x10000, 0, 0) . $manifest;
    $phar = "<?php __HALT_COMPILER(); ?>\r\n" . pack("V", strlen($manifest)) . $manifest . $data;
    return $phar . sha1($phar, true) . pack("V", 2) . "GBMB";
}
// a stored zip of `$names` (name => contents)
function zip_archive(array $names): string {
    $local = "";
    $central = "";
    foreach ($names as $name => $contents) {
        $name = (string) $name;
        $head = pack("vvvvvVVVvv", 20, 0, 0, 0, 0, crc32($contents), strlen($contents), strlen($contents), strlen($name), 0);
        $central .= "PK\x01\x02" . pack("v", 20) . $head . pack("vvvVV", 0, 0, 0, 0, strlen($local)) . $name;
        $local .= "PK\x03\x04" . $head . $name . $contents;
    }
    return $local . $central . "PK\x05\x06" . pack("vvvvVVv", 0, 0, count($names), count($names), strlen($central), strlen($local), 0);
}
function phar_state(string $file): string {
    $p = new Phar($file);
    return count($p) . (isset($p["dir"]) ? " dir" : " no dir");
}
function data_state(string $file): string {
    $p = new PharData($file);
    return count($p) . (isset($p["empty"]) ? " empty" : " no empty");
}
function written(string $url): string {
    return @file_put_contents($url, "X") > 0 ? "written" : "refused";
}
$native = native_phar(["a.ini" => "k=1\n", "dir/" => ""]);
file_put_contents("d.phar", $native);
$p = new Phar("d.phar");
echo "delete ", var_export($p->delete("dir"), true), ": ", phar_state("d.phar"), "\n";
file_put_contents("u.phar", $native);
$p = new Phar("u.phar");
unset($p["dir"]);
echo "unset: ", phar_state("u.phar"), "\n";
file_put_contents("w.phar", $native);
echo "native ", written("phar://w.phar/dir"), " ", written("phar://w.phar/dir/"), ": ", phar_state("w.phar"), "\n";
file_put_contents("w.zip", zip_archive(["a.ini" => "k=1\n", "empty/" => ""]));
echo "zip ", written("phar://w.zip/empty"), " ", written("phar://w.zip/empty/"), ": ", data_state("w.zip"), "\n";
foreach (["d.phar", "u.phar", "w.phar", "w.zip"] as $file) {
    unlink($file);
}
"#,
    );
    assert_eq!(
        out,
        "delete true: 1 no dir\n\
         unset: 1 no dir\n\
         native refused refused: 2 dir\n\
         zip refused refused: 2 empty\n"
    );
}

/// php 8.5.10 refuses a literal `phar://` write onto a native, zip or tar directory record,
/// named with or without its `/`: `file_put_contents()` and a write-mode `fopen()` fail and
/// the directory stays, while a file beside it is still written. elephc's literal
/// `file_put_contents()` returned the byte count after the refused archive write, a
/// write-mode `fopen()` opened a stream that failed only at `fclose()`, and a tar directory,
/// which the parsed entry list leaves out, became a file. The directories are checked with
/// `offsetExists()`, as `is_dir()` does not answer `phar://` paths yet (#2964) and a tar
/// listing leaves directories out (#3002). The output is
/// php 8.5.10's, with a refused write compared to 0 (#3006).
#[test]
fn test_literal_phar_writes_onto_directories_fail_as_php_does() {
    let out = compile_and_run(
        r#"<?php
// a SHA-1 signed native phar (API 1.1.1) of `$names` (name => contents; a name ending in `/`
// is a directory)
function native_phar(array $names): string {
    $manifest = "";
    $data = "";
    foreach ($names as $name => $contents) {
        $name = (string) $name;
        $manifest .= pack("V", strlen($name)) . $name
            . pack("VVVVVV", strlen($contents), 0, strlen($contents), crc32($contents), 0x1a4, 0);
        $data .= $contents;
    }
    $manifest = pack("V", count($names)) . "\x11\x10" . pack("VVV", 0x10000, 0, 0) . $manifest;
    $phar = "<?php __HALT_COMPILER(); ?>\r\n" . pack("V", strlen($manifest)) . $manifest . $data;
    return $phar . sha1($phar, true) . pack("V", 2) . "GBMB";
}
// a stored zip of `$names` (name => contents)
function zip_archive(array $names): string {
    $local = "";
    $central = "";
    foreach ($names as $name => $contents) {
        $name = (string) $name;
        $head = pack("vvvvvVVVvv", 20, 0, 0, 0, 0, crc32($contents), strlen($contents), strlen($contents), strlen($name), 0);
        $central .= "PK\x01\x02" . pack("v", 20) . $head . pack("vvvVV", 0, 0, 0, 0, strlen($local)) . $name;
        $local .= "PK\x03\x04" . $head . $name . $contents;
    }
    return $local . $central . "PK\x05\x06" . pack("vvvvVVv", 0, 0, count($names), count($names), strlen($central), strlen($local), 0);
}
// one ustar record of type `$type` ("0" a file, "5" a directory)
function tar_record(string $name, string $type, string $contents): string {
    $header = str_pad($name, 100, "\0") . str_pad("0000644", 8, "\0") . str_repeat("\0", 16)
        . sprintf("%011o", strlen($contents)) . "\0" . str_repeat("\0", 12) . "        " . $type
        . str_repeat("\0", 100) . "ustar\0" . "00" . str_repeat("\0", 247);
    $sum = 0;
    for ($i = 0; $i < 512; $i++) {
        $sum += ord($header[$i]);
    }
    $header = substr_replace($header, sprintf("%06o", $sum) . "\0 ", 148, 8);
    $padding = (512 - strlen($contents) % 512) % 512;
    return $header . $contents . str_repeat("\0", $padding);
}
function written(int $result): string {
    return $result > 0 ? "written" : "refused";
}
function opened($stream): string {
    return $stream === false ? "refused" : "opened";
}
file_put_contents("w.phar", native_phar(["a.ini" => "k=1\n", "dir/" => ""]));
file_put_contents("w.zip", zip_archive(["a.ini" => "k=1\n", "empty/" => ""]));
file_put_contents("w.tar", tar_record("a.ini", "0", "k=1\n") . tar_record("empty/", "5", "") . str_repeat("\0", 1024));
echo "native ", written(@file_put_contents("phar://w.phar/dir", "X")), " ",
    written(@file_put_contents("phar://w.phar/dir/", "X")), " ",
    opened(@fopen("phar://w.phar/dir", "w")), " ",
    written(file_put_contents("phar://w.phar/b.ini", "b=1\n")), "\n";
echo "zip ", written(@file_put_contents("phar://w.zip/empty", "X")), " ",
    written(@file_put_contents("phar://w.zip/empty/", "X")), " ",
    opened(@fopen("phar://w.zip/empty/", "w")), "\n";
echo "tar ", written(@file_put_contents("phar://w.tar/empty", "X")), " ",
    written(@file_put_contents("phar://w.tar/empty/", "X")), " ",
    opened(@fopen("phar://w.tar/empty", "w")), "\n";
$p = new Phar("w.phar");
$z = new PharData("w.zip");
$t = new PharData("w.tar");
echo "dirs ", var_export(isset($p["dir"]), true), " ", var_export(isset($z["empty"]), true), " ",
    var_export(isset($t["empty"]), true), "\n";
$native = "w" . ".phar";
echo "b.ini ", file_get_contents("phar://" . $native . "/b.ini");
foreach (["w.phar", "w.zip", "w.tar"] as $file) {
    unlink($file);
}
"#,
    );
    assert_eq!(
        out,
        "native refused refused refused written\n\
         zip refused refused refused\n\
         tar refused refused refused\n\
         dirs true true true\n\
         b.ini b=1\n"
    );
}

/// php 8.5.10's `PharFileInfo` for a zip or native directory record keeps its metadata under
/// the key, and refuses directories: `getContent()` of a directory record or a temporary
/// directory throws `BadMethodCallException`, and `setMetadata()` / `delMetadata()` of a
/// temporary directory throw. A runtime write-mode `fopen()` of a name php refuses fails at
/// the open. elephc read and wrote nothing for a directory's metadata, returned `false` from
/// `getContent()`, wrote a temporary directory's metadata into nothing, and opened the stream.
/// The archives are written by the program; the output is php 8.5.10's, with the working
/// directory masked in messages.
#[test]
fn test_phar_file_info_on_directories_follows_php() {
    let out = compile_and_run(
        r#"<?php
// a SHA-1 signed native phar (API 1.1.1) of `$names` (name => contents; a name ending in `/`
// is a directory)
function native_phar(array $names): string {
    $manifest = "";
    $data = "";
    foreach ($names as $name => $contents) {
        $name = (string) $name;
        $manifest .= pack("V", strlen($name)) . $name
            . pack("VVVVVV", strlen($contents), 0, strlen($contents), crc32($contents), 0x1a4, 0);
        $data .= $contents;
    }
    $manifest = pack("V", count($names)) . "\x11\x10" . pack("VVV", 0x10000, 0, 0) . $manifest;
    $phar = "<?php __HALT_COMPILER(); ?>\r\n" . pack("V", strlen($manifest)) . $manifest . $data;
    return $phar . sha1($phar, true) . pack("V", 2) . "GBMB";
}
// a stored zip of `$names` (name => contents)
function zip_archive(array $names): string {
    $local = "";
    $central = "";
    foreach ($names as $name => $contents) {
        $name = (string) $name;
        $head = pack("vvvvvVVVvv", 20, 0, 0, 0, 0, crc32($contents), strlen($contents), strlen($contents), strlen($name), 0);
        $central .= "PK\x01\x02" . pack("v", 20) . $head . pack("vvvVV", 0, 0, 0, 0, strlen($local)) . $name;
        $local .= "PK\x03\x04" . $head . $name . $contents;
    }
    return $local . $central . "PK\x05\x06" . pack("vvvvVVv", 0, 0, count($names), count($names), strlen($central), strlen($local), 0);
}
function attempt(string $label, callable $call): void {
    try {
        $result = var_export($call(), true);
    } catch (BadMethodCallException $e) {
        $result = str_replace(getcwd(), "CWD", $e->getMessage());
    }
    echo $label, ": ", $result, "\n";
}
// the checks on `$archive` and on `$again`, a second object opened on the same file
function check(string $file, string $dir, ArrayAccess $archive, ArrayAccess $again): void {
    $info = $archive[$dir];
    attempt("$file has", fn() => $info->hasMetadata());
    attempt("$file set", fn() => $info->setMetadata("m1"));
    $reread = $again[$dir];
    attempt("$file get", fn() => $reread->getMetadata());
    attempt("$file still a dir", fn() => isset($again[$dir]));
    attempt("$file del", fn() => $reread->delMetadata());
    attempt("$file has after del", fn() => $reread->hasMetadata());
    attempt("$file content", fn() => $reread->getContent());
    $virtual = $again["sub"];
    attempt("$file virtual get", fn() => $virtual->getMetadata());
    attempt("$file virtual set", fn() => $virtual->setMetadata(1));
    attempt("$file virtual del", fn() => $virtual->delMetadata());
    attempt("$file virtual content", fn() => $virtual->getContent());
    attempt("$file file content", fn() => $again["a.ini"]->getContent());
}
file_put_contents("i.phar", native_phar(["a.ini" => "k=1\n", "dir/" => "", "sub/d.ini" => "d=1\n"]));
file_put_contents("i.zip", zip_archive(["a.ini" => "k=1\n", "empty/" => "", "sub/d.ini" => "d=1\n"]));
check("i.phar", "dir", new Phar("i.phar"), new Phar("i.phar"));
check("i.zip", "empty", new PharData("i.zip"), new PharData("i.zip"));
$name = "s*t" . ".txt";
attempt("runtime fopen", fn() => @fopen("phar://i.phar/" . $name, "w"));
unlink("i.phar");
unlink("i.zip");
"#,
    );
    assert_eq!(
        out,
        "i.phar has: false\n\
         i.phar set: NULL\n\
         i.phar get: 'm1'\n\
         i.phar still a dir: true\n\
         i.phar del: true\n\
         i.phar has after del: false\n\
         i.phar content: phar error: Cannot retrieve contents, \"dir\" in phar \"CWD/i.phar\" is a directory\n\
         i.phar virtual get: NULL\n\
         i.phar virtual set: Phar entry is a temporary directory (not an actual entry in the archive), cannot set metadata\n\
         i.phar virtual del: Phar entry is a temporary directory (not an actual entry in the archive), cannot delete metadata\n\
         i.phar virtual content: phar error: Cannot retrieve contents, \"sub\" in phar \"CWD/i.phar\" is a directory\n\
         i.phar file content: 'k=1\n'\n\
         i.zip has: false\n\
         i.zip set: NULL\n\
         i.zip get: 'm1'\n\
         i.zip still a dir: true\n\
         i.zip del: true\n\
         i.zip has after del: false\n\
         i.zip content: phar error: Cannot retrieve contents, \"empty\" in phar \"CWD/i.zip\" is a directory\n\
         i.zip virtual get: NULL\n\
         i.zip virtual set: Phar entry is a temporary directory (not an actual entry in the archive), cannot set metadata\n\
         i.zip virtual del: Phar entry is a temporary directory (not an actual entry in the archive), cannot delete metadata\n\
         i.zip virtual content: phar error: Cannot retrieve contents, \"sub\" in phar \"CWD/i.zip\" is a directory\n\
         i.zip file content: 'k=1\n'\n\
         runtime fopen: false\n"
    );
}

/// `Phar::addFromString()` and `PharData::addFromString()` use the same runtime
/// writer as ArrayAccess assignment for native PHAR and tar containers.
#[test]
fn test_phar_oop_add_from_string_writes_entries() {
    let out = compile_and_run(
        r#"<?php
$p = new Phar("add.phar");
$p->addFromString("one.txt", "alpha");
$p->addFromString("dir/two.txt", "bravo");
echo $p["one.txt"]->getContent() . "|";
echo $p["dir/two.txt"]->getContent() . "|";
$pd = new PharData("add.tar");
$pd->addFromString("note.txt", "tar");
echo $pd["note.txt"]->getContent();
"#,
    );
    assert_eq!(out, "alpha|bravo|tar");
}

/// `Phar` and `PharData` expose object-level metadata, stub, and path helpers.
#[test]
fn test_phar_oop_metadata_stub_and_path_helpers() {
    let out = compile_and_run(
        r#"<?php
$p = new Phar("meta.phar");
echo ($p->hasMetadata() ? "bad|" : "no-meta|");
echo ($p->getMetadata() === null ? "null|" : "bad|");
$p->setMetadata("app:3");
echo ($p->hasMetadata() ? "has-meta|" : "bad|");
echo $p->getMetadata() . "|";
$p->setMetadata(["kind" => "app", "version" => 3]);
$meta = $p->getMetadata();
echo $meta["kind"] . ":" . $meta["version"] . "|";
$p->setMetadata(42);
echo $p->getMetadata() . "|";
$p->setMetadata(null);
echo ($p->hasMetadata() ? "has-null|" : "bad|");
echo ($p->getMetadata() === null ? "null-meta|" : "bad|");
echo ($p->delMetadata() ? "cleared|" : "bad|");
echo ($p->hasMetadata() ? "bad|" : "no-meta|");
$p->setStub("<?php echo 'stub'; __HALT_COMPILER(); ?>");
echo $p->getStub() . "|";
echo $p->getPath() . "|" . $p->getPathname() . "|" . $p->getFilename() . "|";
$pd = new PharData("meta.tar");
$pd->setMetadata("tar-meta");
echo $pd->getMetadata() . "|" . $pd->__toString();
"#,
    );
    assert_eq!(
        out,
        "no-meta|null|has-meta|app:3|app:3|42|has-null|null-meta|cleared|no-meta|<?php echo 'stub'; __HALT_COMPILER(); ?>|meta.phar|meta.phar|meta.phar|tar-meta|meta.tar"
    );
}

/// Global metadata persists into the archive and is read back by a fresh
/// `Phar`/`PharData` object across all three families (native, tar, zip), while a
/// `PharData` rejects `setStub()` and reports no stub, like PHP.
#[test]
fn test_phar_oop_metadata_stub_persist_across_objects() {
    let out = compile_and_run(
        r#"<?php
$p = new Phar("persist.phar");
$p->addFromString("a.txt", "alpha");
$p->setMetadata(["v" => "1.0", "n" => 5]);
$q = new Phar("persist.phar");
$m = $q->getMetadata();
echo $m["v"], ":", $m["n"], ":", ($q->hasMetadata() ? "y" : "n"), "|";
$t = new PharData("persist.tar");
$t->addFromString("b.txt", "bravo");
$t->setMetadata("tar-meta");
try {
    $t->setStub("<?php __HALT_COMPILER(); ?>");
    echo "accepted|";
} catch (UnexpectedValueException $error) {
    echo "rejected|";
}
$t2 = new PharData("persist.tar");
echo $t2->getMetadata(), ":", ($t2->getStub() === "" ? "empty" : "bad"), "|";
echo $t2->count(), "|";
$z = new PharData("persist.zip");
$z->addFromString("c.txt", "charlie");
$z->setMetadata(["zip" => 1]);
$z2 = new PharData("persist.zip");
$zm = $z2->getMetadata();
echo $zm["zip"];
"#,
    );
    assert_eq!(
        out,
        "1.0:5:y|rejected|tar-meta:empty|1|1"
    );
}

/// `PharFileInfo::setMetadata()`/`getMetadata()`/`hasMetadata()`/`delMetadata()`
/// persist per-file metadata into the archive and round-trip across fresh objects,
/// for native PHAR, tar, and zip, including a nested entry path and scalar metadata.
#[test]
fn test_phar_oop_per_file_metadata_persist() {
    let out = compile_and_run(
        r#"<?php
$p = new Phar("perfile.phar");
$p->addFromString("a.txt", "alpha");
$p->addFromString("dir/b.txt", "bravo");
$p["a.txt"]->setMetadata(["role" => "first", "n" => 3]);
$p["dir/b.txt"]->setMetadata("nested");
$q = new Phar("perfile.phar");
$am = $q["a.txt"]->getMetadata();
echo $am["role"], ":", $am["n"], "|";
echo $q["dir/b.txt"]->getMetadata(), "|";
echo ($q["a.txt"]->hasMetadata() ? "y" : "n"), ($q["dir/b.txt"]->hasMetadata() ? "y" : "n"), "|";
$t = new PharData("perfile.tar");
$t->addFromString("c.txt", "charlie");
$t->addFromString("d.txt", "delta");
$t["c.txt"]->setMetadata(["t" => 9]);
$t2 = new PharData("perfile.tar");
$tm = $t2["c.txt"]->getMetadata();
echo $tm["t"], ":", ($t2["c.txt"]->hasMetadata() ? "y" : "n"), ($t2["d.txt"]->hasMetadata() ? "y" : "n"), "|";
$z = new PharData("perfile.zip");
$z->addFromString("e.txt", "echo");
$z["e.txt"]->setMetadata(["z" => "v"]);
$z["e.txt"]->delMetadata();
$z2 = new PharData("perfile.zip");
echo ($z2["e.txt"]->hasMetadata() ? "y" : "n");
unlink("perfile.phar");
unlink("perfile.tar");
unlink("perfile.zip");
"#,
    );
    assert_eq!(out, "first:3|nested|yy|9:yn|n");
}

/// Verifies persisted archive metadata cannot instantiate application classes
/// or run wakeup hooks while a fresh Phar object loads an untrusted archive.
#[test]
fn test_phar_persisted_metadata_blocks_class_hydration() {
    let out = compile_and_run(
        r#"<?php
class ArchiveMetadata {
    public static int $wakeups = 0;
    public function __wakeup(): void {
        self::$wakeups = self::$wakeups + 1;
    }
}
$p = new Phar("metadata-policy.phar");
$p->addFromString("entry.txt", "payload");
$p->setMetadata(new ArchiveMetadata());
$p["entry.txt"]->setMetadata(new ArchiveMetadata());

$q = new Phar("metadata-policy.phar");
echo get_class($q->getMetadata()), "|";
echo get_class($q["entry.txt"]->getMetadata()), "|";
echo ArchiveMetadata::$wakeups;
unlink("metadata-policy.phar");
"#,
    );
    assert_eq!(
        out,
        "__PHP_Incomplete_Class|__PHP_Incomplete_Class|0",
        "archive metadata must deserialize with allowed_classes=false"
    );
}

/// `PharData::compress()` produces a whole-archive `.tar.gz`/`.tar.bz2` that is read
/// back transparently, and `decompress()` reverses it — entries (including a nested
/// path) survive each step.
#[test]
fn test_phar_oop_tar_whole_archive_compression() {
    let out = compile_and_run(
        r#"<?php
$p = new PharData("wac.tar");
$p->addFromString("a.txt", "alpha");
$p->addFromString("dir/b.txt", "bravo");
$gz = $p->compress(Phar::GZ);
echo $gz->count(), ":", $gz["a.txt"]->getContent(), ":", $gz["dir/b.txt"]->getContent(), "|";
$bz = $p->compress(Phar::BZ2);
echo $bz->count(), ":", $bz["a.txt"]->getContent(), "|";
$back = $gz->decompress();
echo $back->count(), ":", $back["dir/b.txt"]->getContent();
unlink("wac.tar");
unlink("wac.tar.gz");
unlink("wac.tar.bz2");
"#,
    );
    assert_eq!(out, "2:alpha:bravo|2:alpha|2:bravo");
}

/// `Phar::setSignatureAlgorithm(Phar::OPENSSL, $key)` signs the archive with RSA-SHA1
/// and `getSignature()` reads it back as an OpenSSL signature; a hash algorithm
/// (`Phar::SHA256`) rewrites the trailer and reads back as SHA-256.
#[test]
fn test_phar_oop_signature_algorithms() {
    let out = compile_and_run(
        r#"<?php
$key = <<<'KEYEOF'
-----BEGIN PRIVATE KEY-----
MIICdgIBADANBgkqhkiG9w0BAQEFAASCAmAwggJcAgEAAoGBAOuAP7xZaVfhwn9l
BaMgxKPU1ODBpuT7Ybu6Fav03TJp1BKc1wUMiXnUPraUUI2R2JxoattDe7R/LcGk
jVoPiBGGPoxxTaByd5LJZJk6MJAiGBhzQT7bkK3OMDHLQqhziefqDFfnDLt/TN7+
umuMCPtLmuF6UUXiebMzyH21x7jvAgMBAAECgYBBhL+2rgVxzrxm5vsnhEFQ9zB2
i0ncYNey+7V1zr0PfoPi3cGwhOlmfJcqAp9ak534/c/kyqSK9esL+bTdvn5zIQqC
Swt2znffaW9nC6lM/pkZcvGLETt2m0L71n6pZVkMewsGBm9YrBQFA1krC7BV674U
mlOmmYpM3LPgzmRLwQJBAPm/G7O4Stmzu5xV5qtvYX1dNZ2gydkVyfK/AwCYpfbK
8ZXntKeWCt1BER1hNBSMPacHKb0LotK3j3LNNteLHCECQQDxZdNsXNLTHylWKA/X
dyM3SH9mM6ESZP07cU7Ifq6t9zJdTfGdiyxsAjaaXxDmShL+bAjU16iwaTAGcYTB
NrMPAkEAoUGwVV7Nlbvji5I7mr4UKKoikGDdc/oJp1+GRMBLiQqI6s3ta7gJ08rL
jjjRM+NJe6u4W4RD4eL8EJhIrOv5gQJAK4Tm+8c0PtmEU0L/sCGLWMEaLquqIy3P
tXK0+FJWXYiOLOILaBKaHJK9k1EGM+4wxGtnoC+M+tjLzq2SeF7LIwJAPdLUn2Qq
eGMK12chOVcx41RxYctqsOlEKCIt011yGsV2/Mdm9ljTXeyXvNXCVOVcnHaf1v5w
rNiobfy8sSb6iw==
-----END PRIVATE KEY-----
KEYEOF;
$p = new Phar("signed.phar");
$p->addFromString("a.txt", "alpha");
$p->setSignatureAlgorithm(Phar::OPENSSL, $key);
$archive = "signed.phar";
echo (file_get_contents("phar://" . $archive . "/a.txt") === false ? "closed:" : "open:");
echo ($p->getSignature() === false ? "closed|" : "metadata|");
$publicKey = <<<'KEYEOF'
-----BEGIN PUBLIC KEY-----
MIGfMA0GCSqGSIb3DQEBAQUAA4GNADCBiQKBgQDrgD+8WWlX4cJ/ZQWjIMSj1NTg
wabk+2G7uhWr9N0yadQSnNcFDIl51D62lFCNkdicaGrbQ3u0fy3BpI1aD4gRhj6M
cU2gcneSyWSZOjCQIhgYc0E+25CtzjAxy0Koc4nn6gxX5wy7f0ze/rprjAj7S5rh
elFF4nmzM8h9tce47wIDAQAB
-----END PUBLIC KEY-----
KEYEOF;
file_put_contents("signed.phar.pubkey", $publicKey);
$s = $p->getSignature();
echo $s["hash_type"], ":", strlen($s["hash"]), ":";
echo file_get_contents("phar://" . $archive . "/a.txt"), "|";
$p->setSignatureAlgorithm(Phar::SHA256);
unlink("signed.phar.pubkey");
$s2 = $p->getSignature();
echo $s2["hash_type"], ":", strlen($s2["hash"]);
unlink("signed.phar");
unlink("signed.phar.pubkey");
"#,
    );
    // 1024-bit RSA signature = 128 bytes = 256 uppercase-hex chars; SHA-256 = 32 bytes = 64 hex.
    assert_eq!(out, "closed:closed|OpenSSL:256:alpha|SHA-256:64");
}

/// The legacy two-operand `__elephc_phar_sign_openssl(path, key)` bridge still signs
/// with RSA-SHA1 and produces a verifiable OpenSSL signature.
#[test]
fn test_phar_legacy_sign_openssl_bridge() {
    let out = compile_and_run(
        r#"<?php
$key = <<<'KEYEOF'
-----BEGIN PRIVATE KEY-----
MIICdgIBADANBgkqhkiG9w0BAQEFAASCAmAwggJcAgEAAoGBAOuAP7xZaVfhwn9l
BaMgxKPU1ODBpuT7Ybu6Fav03TJp1BKc1wUMiXnUPraUUI2R2JxoattDe7R/LcGk
jVoPiBGGPoxxTaByd5LJZJk6MJAiGBhzQT7bkK3OMDHLQqhziefqDFfnDLt/TN7+
umuMCPtLmuF6UUXiebMzyH21x7jvAgMBAAECgYBBhL+2rgVxzrxm5vsnhEFQ9zB2
i0ncYNey+7V1zr0PfoPi3cGwhOlmfJcqAp9ak534/c/kyqSK9esL+bTdvn5zIQqC
Swt2znffaW9nC6lM/pkZcvGLETt2m0L71n6pZVkMewsGBm9YrBQFA1krC7BV674U
mlOmmYpM3LPgzmRLwQJBAPm/G7O4Stmzu5xV5qtvYX1dNZ2gydkVyfK/AwCYpfbK
8ZXntKeWCt1BER1hNBSMPacHKb0LotK3j3LNNteLHCECQQDxZdNsXNLTHylWKA/X
dyM3SH9mM6ESZP07cU7Ifq6t9zJdTfGdiyxsAjaaXxDmShL+bAjU16iwaTAGcYTB
NrMPAkEAoUGwVV7Nlbvji5I7mr4UKKoikGDdc/oJp1+GRMBLiQqI6s3ta7gJ08rL
jjjRM+NJe6u4W4RD4eL8EJhIrOv5gQJAK4Tm+8c0PtmEU0L/sCGLWMEaLquqIy3P
tXK0+FJWXYiOLOILaBKaHJK9k1EGM+4wxGtnoC+M+tjLzq2SeF7LIwJAPdLUn2Qq
eGMK12chOVcx41RxYctqsOlEKCIt011yGsV2/Mdm9ljTXeyXvNXCVOVcnHaf1v5w
rNiobfy8sSb6iw==
-----END PRIVATE KEY-----
KEYEOF;
$publicKey = <<<'KEYEOF'
-----BEGIN PUBLIC KEY-----
MIGfMA0GCSqGSIb3DQEBAQUAA4GNADCBiQKBgQDrgD+8WWlX4cJ/ZQWjIMSj1NTg
wabk+2G7uhWr9N0yadQSnNcFDIl51D62lFCNkdicaGrbQ3u0fy3BpI1aD4gRhj6M
cU2gcneSyWSZOjCQIhgYc0E+25CtzjAxy0Koc4nn6gxX5wy7f0ze/rprjAj7S5rh
elFF4nmzM8h9tce47wIDAQAB
-----END PUBLIC KEY-----
KEYEOF;
$p = new Phar("legacy.phar");
$p->addFromString("a.txt", "alpha");
echo __elephc_phar_sign_openssl("legacy.phar", $key) ? "signed|" : "failed|";
file_put_contents("legacy.phar.pubkey", $publicKey);
$s = $p->getSignature();
echo $s["hash_type"], ":", strlen($s["hash"]), ":", $p["a.txt"]->getContent();
unlink("legacy.phar");
unlink("legacy.phar.pubkey");
"#,
    );
    assert_eq!(out, "signed|OpenSSL:256:alpha");
}

/// `PharData::setStub()` is rejected like PHP instead of converting a data archive.
#[test]
fn test_phardata_set_stub_is_rejected() {
    let out = compile_and_run(
        r#"<?php
$d = new PharData("stub.tar");
try {
    $d->setStub("<?php __HALT_COMPILER(); ?>");
    echo 'accepted';
} catch (UnexpectedValueException $error) {
    echo 'rejected';
}
"#,
    );
    assert_eq!(out, "rejected");
}

/// Tar and zip executable archives report php-src's missing-signature wording.
#[test]
fn test_phar_oop_reports_missing_signature_for_tar_and_zip() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let tar = std::env::temp_dir().join(format!("elephc_missing_{unique}.tar"));
    let zip = std::env::temp_dir().join(format!("elephc_missing_{unique}.zip"));
    std::fs::write(
        &tar,
        build_tar_phar_container(&[
            (".phar/stub.php", b"<?php __HALT_COMPILER();"),
            ("a.txt", b"alpha"),
        ]),
    )
    .unwrap();
    std::fs::write(
        &zip,
        build_zip_phar_container(&[
            (".phar/stub.php", b"<?php __HALT_COMPILER();", false),
            ("a.txt", b"alpha", false),
        ]),
    )
    .unwrap();
    let out = compile_and_run(&format!(
        r#"<?php
foreach (["{}", "{}"] as $path) {{
    try {{
        new Phar($path);
        echo "opened\n";
    }} catch (UnexpectedValueException $error) {{
        echo $error->getMessage(), "\n";
    }}
}}
"#,
        tar.display(),
        zip.display()
    ));
    std::fs::remove_file(&tar).ok();
    std::fs::remove_file(&zip).ok();
    assert_eq!(
        out,
        format!(
            "tar-based phar \"{}\" does not have a signature\nphar error: signature is missing in zip-based phar \"{}\"\n",
            tar.display(),
            zip.display()
        )
    );
}

/// Ports the native expectation of `ghsa-68fq-fh7h-f8gr.phpt`: a keyless
/// SHA-256 signature downgraded under a trusted `.pubkey` is named by the exception.
#[test]
fn test_phar_oop_reports_openssl_downgrade_message() {
    use sha2::{Digest, Sha256};

    const PRIVATE_KEY: &str = "-----BEGIN PRIVATE KEY-----
MIICdgIBADANBgkqhkiG9w0BAQEFAASCAmAwggJcAgEAAoGBAOuAP7xZaVfhwn9l
BaMgxKPU1ODBpuT7Ybu6Fav03TJp1BKc1wUMiXnUPraUUI2R2JxoattDe7R/LcGk
jVoPiBGGPoxxTaByd5LJZJk6MJAiGBhzQT7bkK3OMDHLQqhziefqDFfnDLt/TN7+
umuMCPtLmuF6UUXiebMzyH21x7jvAgMBAAECgYBBhL+2rgVxzrxm5vsnhEFQ9zB2
i0ncYNey+7V1zr0PfoPi3cGwhOlmfJcqAp9ak534/c/kyqSK9esL+bTdvn5zIQqC
Swt2znffaW9nC6lM/pkZcvGLETt2m0L71n6pZVkMewsGBm9YrBQFA1krC7BV674U
mlOmmYpM3LPgzmRLwQJBAPm/G7O4Stmzu5xV5qtvYX1dNZ2gydkVyfK/AwCYpfbK
8ZXntKeWCt1BER1hNBSMPacHKb0LotK3j3LNNteLHCECQQDxZdNsXNLTHylWKA/X
dyM3SH9mM6ESZP07cU7Ifq6t9zJdTfGdiyxsAjaaXxDmShL+bAjU16iwaTAGcYTB
NrMPAkEAoUGwVV7Nlbvji5I7mr4UKKoikGDdc/oJp1+GRMBLiQqI6s3ta7gJ08rL
jjjRM+NJe6u4W4RD4eL8EJhIrOv5gQJAK4Tm+8c0PtmEU0L/sCGLWMEaLquqIy3P
tXK0+FJWXYiOLOILaBKaHJK9k1EGM+4wxGtnoC+M+tjLzq2SeF7LIwJAPdLUn2Qq
eGMK12chOVcx41RxYctqsOlEKCIt011yGsV2/Mdm9ljTXeyXvNXCVOVcnHaf1v5w
rNiobfy8sSb6iw==
-----END PRIVATE KEY-----";
    const PUBLIC_KEY: &str = "-----BEGIN PUBLIC KEY-----
MIGfMA0GCSqGSIb3DQEBAQUAA4GNADCBiQKBgQDrgD+8WWlX4cJ/ZQWjIMSj1NTg
wabk+2G7uhWr9N0yadQSnNcFDIl51D62lFCNkdicaGrbQ3u0fy3BpI1aD4gRhj6M
cU2gcneSyWSZOjCQIhgYc0E+25CtzjAxy0Koc4nn6gxX5wy7f0ze/rprjAj7S5rh
elFF4nmzM8h9tce47wIDAQAB
-----END PUBLIC KEY-----";

    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("elephc_downgrade_{unique}.phar"));
    std::fs::write(&path, build_minimal_phar(&[("main.php", b"<?php echo 'GENUINE';")]))
        .unwrap();
    let path_bytes = path.to_string_lossy();
    let signed = unsafe {
        elephc_phar::elephc_phar_sign_openssl_algo(
            path_bytes.as_bytes().as_ptr(),
            path_bytes.len(),
            PRIVATE_KEY.as_bytes().as_ptr(),
            PRIVATE_KEY.len(),
            0x10,
        )
    };
    assert_eq!(signed, 1, "OpenSSL signing must succeed");

    let archive = std::fs::read(&path).unwrap();
    let trailer = archive.len();
    let signature_len =
        u32::from_le_bytes(archive[trailer - 12..trailer - 8].try_into().unwrap()) as usize;
    let message_len = trailer - 12 - signature_len;
    let mut downgraded = archive[..message_len].to_vec();
    downgraded.extend_from_slice(&Sha256::digest(&archive[..message_len]));
    downgraded.extend_from_slice(&3u32.to_le_bytes());
    downgraded.extend_from_slice(b"GBMB");
    std::fs::write(&path, downgraded).unwrap();
    std::fs::write(format!("{path_bytes}.pubkey"), PUBLIC_KEY).unwrap();

    let out = compile_and_run(&format!(
        r#"<?php
try {{
    new Phar("{}");
    echo "opened";
}} catch (UnexpectedValueException $error) {{
    echo $error->getMessage();
}}
"#,
        path_bytes
    ));
    std::fs::remove_file(&path).ok();
    std::fs::remove_file(format!("{path_bytes}.pubkey")).ok();
    assert_eq!(
        out,
        format!(
            "phar \"{path_bytes}\" SHA256 signature could not be verified: openssl public key found, but the signature does not use openssl"
        )
    );
}

/// `ELEPHC_PHAR_REQUIRE_HASH=0` relaxes the runtime constructor policy.
#[test]
fn test_phar_require_hash_env_relaxes_runtime_construction() {
    let phar = build_minimal_phar(&[("a.txt", b"alpha")]);
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("elephc_require_hash_{unique}.phar"));
    std::fs::write(&path, &phar).unwrap();
    let source = format!(
        r#"<?php
$p = new Phar("{}");
echo $p["a.txt"]->getContent();
"#,
        path.display()
    );

    let strict = compile_and_run_capture(&source);
    let relaxed = compile_and_run_capture_with_env(
        &source,
        &[("ELEPHC_PHAR_REQUIRE_HASH", std::ffi::OsStr::new("0"))],
    );
    std::fs::remove_file(&path).ok();

    assert!(
        !strict.success && strict.stderr.contains("UnexpectedValueException"),
        "default policy must reject the unsigned archive: status={:?} stdout={:?} stderr={:?}",
        strict.status,
        strict.stdout,
        strict.stderr
    );
    assert!(
        relaxed.success,
        "relaxed policy must open the archive: {:?}",
        relaxed.stderr
    );
    assert_eq!(relaxed.stdout, "alpha");
}

/// An unsigned native archive is rejected loudly by the OOP constructor.
#[test]
fn test_phar_oop_rejects_unsigned_archive_under_require_hash() {
    let phar = build_minimal_phar(&[("a.txt", b"alpha")]);
    let path = std::env::temp_dir().join(format!(
        "elephc_unsigned_phar_{}.phar",
        std::process::id()
    ));
    std::fs::write(&path, &phar).unwrap();
    let out = compile_and_run(&format!(
        r#"<?php
try {{
    $p = new Phar("{}");
    echo 'opened:', count($p);
}} catch (UnexpectedValueException $error) {{
    echo $error->getMessage();
}}
"#,
        path.display()
    ));
    std::fs::remove_file(&path).ok();
    assert_eq!(
        out,
        format!("phar \"{}\" does not have a signature", path.display())
    );
}

/// `PharData` containers stay unsigned until asked, while a new executable `Phar`
/// keeps PHP's SHA-256 default signature.
#[test]
fn test_phardata_default_is_unsigned_and_executable_phar_is_sha256() {
    let out = compile_and_run(
        r#"<?php
$d = new PharData("data.tar");
$d->addFromString("x.txt", "x");
echo ($d->getSignature() === false ? "unsigned" : "signed"), "|";
$raw = file_get_contents("data.tar");
echo str_contains($raw, ".phar/signature.bin") ? "sig-entry" : "no-sig", "|";
$d["y.txt"] = "y";
echo ($d->getSignature() === false ? "unsigned" : "signed"), "|";
$d->setSignatureAlgorithm(Phar::SHA256);
echo $d->getSignature()["hash_type"], "|";
$d["z.txt"] = "z";
echo $d->getSignature()["hash_type"], "|";
$z = new PharData("data.zip");
$z["x.txt"] = "x";
echo ($z->getSignature() === false ? "unsigned" : "signed"), "|";
echo $z["x.txt"]->getContent(), "|";
$p = new Phar("exec.phar");
$p["a.txt"] = "a";
echo $p->getSignature()["hash_type"], "|";
echo $p["a.txt"]->getContent();
unlink("data.tar");
unlink("data.zip");
unlink("exec.phar");
"#,
    );
    assert_eq!(
        out,
        "unsigned|no-sig|unsigned|SHA-256|SHA-256|unsigned|x|SHA-256|a"
    );
}

/// `Phar::OPENSSL_SHA256` and `Phar::OPENSSL_SHA512` select the RSA digest and read
/// back through `getSignature()` while the signed archive stays readable.
#[test]
fn test_phar_oop_openssl_sha256_and_sha512_signatures() {
    let out = compile_and_run(
        r#"<?php
$key = <<<'KEYEOF'
-----BEGIN PRIVATE KEY-----
MIICdgIBADANBgkqhkiG9w0BAQEFAASCAmAwggJcAgEAAoGBAOuAP7xZaVfhwn9l
BaMgxKPU1ODBpuT7Ybu6Fav03TJp1BKc1wUMiXnUPraUUI2R2JxoattDe7R/LcGk
jVoPiBGGPoxxTaByd5LJZJk6MJAiGBhzQT7bkK3OMDHLQqhziefqDFfnDLt/TN7+
umuMCPtLmuF6UUXiebMzyH21x7jvAgMBAAECgYBBhL+2rgVxzrxm5vsnhEFQ9zB2
i0ncYNey+7V1zr0PfoPi3cGwhOlmfJcqAp9ak534/c/kyqSK9esL+bTdvn5zIQqC
Swt2znffaW9nC6lM/pkZcvGLETt2m0L71n6pZVkMewsGBm9YrBQFA1krC7BV674U
mlOmmYpM3LPgzmRLwQJBAPm/G7O4Stmzu5xV5qtvYX1dNZ2gydkVyfK/AwCYpfbK
8ZXntKeWCt1BER1hNBSMPacHKb0LotK3j3LNNteLHCECQQDxZdNsXNLTHylWKA/X
dyM3SH9mM6ESZP07cU7Ifq6t9zJdTfGdiyxsAjaaXxDmShL+bAjU16iwaTAGcYTB
NrMPAkEAoUGwVV7Nlbvji5I7mr4UKKoikGDdc/oJp1+GRMBLiQqI6s3ta7gJ08rL
jjjRM+NJe6u4W4RD4eL8EJhIrOv5gQJAK4Tm+8c0PtmEU0L/sCGLWMEaLquqIy3P
tXK0+FJWXYiOLOILaBKaHJK9k1EGM+4wxGtnoC+M+tjLzq2SeF7LIwJAPdLUn2Qq
eGMK12chOVcx41RxYctqsOlEKCIt011yGsV2/Mdm9ljTXeyXvNXCVOVcnHaf1v5w
rNiobfy8sSb6iw==
-----END PRIVATE KEY-----
KEYEOF;
$p = new Phar("signed2.phar");
$p->addFromString("a.txt", "alpha");
$p->setSignatureAlgorithm(Phar::OPENSSL_SHA256, $key);
$publicKey = <<<'KEYEOF'
-----BEGIN PUBLIC KEY-----
MIGfMA0GCSqGSIb3DQEBAQUAA4GNADCBiQKBgQDrgD+8WWlX4cJ/ZQWjIMSj1NTg
wabk+2G7uhWr9N0yadQSnNcFDIl51D62lFCNkdicaGrbQ3u0fy3BpI1aD4gRhj6M
cU2gcneSyWSZOjCQIhgYc0E+25CtzjAxy0Koc4nn6gxX5wy7f0ze/rprjAj7S5rh
elFF4nmzM8h9tce47wIDAQAB
-----END PUBLIC KEY-----
KEYEOF;
file_put_contents("signed2.phar.pubkey", $publicKey);
$s = $p->getSignature();
echo $s["hash_type"], ":", strlen($s["hash"]), ":";
$archive = "signed2.phar";
echo file_get_contents("phar://" . $archive . "/a.txt"), "|";
$p->setSignatureAlgorithm(Phar::OPENSSL_SHA512, $key);
$s2 = $p->getSignature();
echo $s2["hash_type"], ":", strlen($s2["hash"]), ":";
echo file_get_contents("phar://" . $archive . "/a.txt");
unlink("signed2.phar");
unlink("signed2.phar.pubkey");
"#,
    );
    assert_eq!(
        out,
        "OpenSSL_SHA256:256:alpha|OpenSSL_SHA512:256:alpha"
    );
}

/// Tar and zip phars carry their signature in a `.phar/signature.bin` entry rather
/// than a trailer. `PharData::setSignatureAlgorithm()` signs both families (hash and
/// OpenSSL), `getSignature()` reads them back, and the signed archive still reads.
#[test]
fn test_phar_oop_tar_zip_signatures() {
    let out = compile_and_run(
        r#"<?php
$key = <<<'KEYEOF'
-----BEGIN PRIVATE KEY-----
MIICdgIBADANBgkqhkiG9w0BAQEFAASCAmAwggJcAgEAAoGBAOuAP7xZaVfhwn9l
BaMgxKPU1ODBpuT7Ybu6Fav03TJp1BKc1wUMiXnUPraUUI2R2JxoattDe7R/LcGk
jVoPiBGGPoxxTaByd5LJZJk6MJAiGBhzQT7bkK3OMDHLQqhziefqDFfnDLt/TN7+
umuMCPtLmuF6UUXiebMzyH21x7jvAgMBAAECgYBBhL+2rgVxzrxm5vsnhEFQ9zB2
i0ncYNey+7V1zr0PfoPi3cGwhOlmfJcqAp9ak534/c/kyqSK9esL+bTdvn5zIQqC
Swt2znffaW9nC6lM/pkZcvGLETt2m0L71n6pZVkMewsGBm9YrBQFA1krC7BV674U
mlOmmYpM3LPgzmRLwQJBAPm/G7O4Stmzu5xV5qtvYX1dNZ2gydkVyfK/AwCYpfbK
8ZXntKeWCt1BER1hNBSMPacHKb0LotK3j3LNNteLHCECQQDxZdNsXNLTHylWKA/X
dyM3SH9mM6ESZP07cU7Ifq6t9zJdTfGdiyxsAjaaXxDmShL+bAjU16iwaTAGcYTB
NrMPAkEAoUGwVV7Nlbvji5I7mr4UKKoikGDdc/oJp1+GRMBLiQqI6s3ta7gJ08rL
jjjRM+NJe6u4W4RD4eL8EJhIrOv5gQJAK4Tm+8c0PtmEU0L/sCGLWMEaLquqIy3P
tXK0+FJWXYiOLOILaBKaHJK9k1EGM+4wxGtnoC+M+tjLzq2SeF7LIwJAPdLUn2Qq
eGMK12chOVcx41RxYctqsOlEKCIt011yGsV2/Mdm9ljTXeyXvNXCVOVcnHaf1v5w
rNiobfy8sSb6iw==
-----END PRIVATE KEY-----
KEYEOF;
$tar = new PharData("sig.tar");
$tar->addFromString("doc.txt", "tarbody");
$tar->setSignatureAlgorithm(Phar::SHA256);
$ts = $tar->getSignature();
echo $ts["hash_type"], ":", strlen($ts["hash"]), "|";
$zip = new PharData("sig.zip");
$zip->addFromString("doc.txt", "zipbody");
$zip->setSignatureAlgorithm(Phar::OPENSSL, $key);
$publicKey = <<<'KEYEOF'
-----BEGIN PUBLIC KEY-----
MIGfMA0GCSqGSIb3DQEBAQUAA4GNADCBiQKBgQDrgD+8WWlX4cJ/ZQWjIMSj1NTg
wabk+2G7uhWr9N0yadQSnNcFDIl51D62lFCNkdicaGrbQ3u0fy3BpI1aD4gRhj6M
cU2gcneSyWSZOjCQIhgYc0E+25CtzjAxy0Koc4nn6gxX5wy7f0ze/rprjAj7S5rh
elFF4nmzM8h9tce47wIDAQAB
-----END PUBLIC KEY-----
KEYEOF;
file_put_contents("sig.zip.pubkey", $publicKey);
$zs = $zip->getSignature();
echo $zs["hash_type"], ":", strlen($zs["hash"]), "|";
echo $tar["doc.txt"]->getContent(), ":", $zip["doc.txt"]->getContent();
unlink("sig.tar");
unlink("sig.zip");
unlink("sig.zip.pubkey");
"#,
    );
    // SHA-256 digest = 32 bytes = 64 hex; OpenSSL 1024-bit RSA = 128 bytes = 256 hex.
    assert_eq!(out, "SHA-256:64|OpenSSL:256|tarbody:zipbody");
}

/// `PharData::setZipPassword()` decrypts traditional-PKWARE (ZipCrypto) encrypted
/// ZIP entries (a compiler extension). The embedded fixture was produced by the
/// `zip --encrypt` CLI; the correct password reads the payload, a wrong one yields
/// nothing.
#[test]
fn test_phar_oop_zipcrypto_password() {
    // A real `zip --encrypt -P hunter2` archive of "secret zipcrypto payload\n".
    let out = compile_and_run(
        r#"<?php
$zip = base64_decode("UEsDBAoACQAAACWR1Fy68T/DJQAAABkAAAAMABwAemNfcGxhaW4udHh0VVQJAAMluzZqJbs2anV4CwABBPUBAAAEAAAAAIX9cegIcalT/zcAGsBrKLo1vP/AI2DJ71z0w4OcxvSzLXaea0tQSwcIuvE/wyUAAAAZAAAAUEsBAh4DCgAJAAAAJZHUXLrxP8MlAAAAGQAAAAwAGAAAAAAAAQAAAKSBAAAAAHpjX3BsYWluLnR4dFVUBQADJbs2anV4CwABBPUBAAAEAAAAAFBLBQYAAAAAAQABAFIAAAB7AAAAAAA=");
file_put_contents("enc.zip", $zip);
$p = new PharData("enc.zip");
$p->setZipPassword("hunter2");
echo $p["zc_plain.txt"]->getContent();
$wrong = new PharData("enc.zip");
$wrong->setZipPassword("nope");
echo "|len=", strlen($wrong["zc_plain.txt"]->getContent());
unlink("enc.zip");
"#,
    );
    assert_eq!(out, "secret zipcrypto payload\n|len=0");
}

/// `PharData::setZipPassword()` also encrypts on write (a compiler extension): with a
/// password set before `addFromString`, the entry is ZipCrypto-encrypted on disk and
/// round-trips back through a fresh object with the correct password, while a fresh
/// object with a wrong password cannot decrypt it.
#[test]
fn test_phar_oop_zipcrypto_write_roundtrip() {
    let out = compile_and_run(
        r#"<?php
$p = new PharData("encw.zip");
$p->setZipPassword("hunter2");
$p->addFromString("a.txt", "secret payload");
// A fresh object with the correct password decrypts the written entry.
$ok = new PharData("encw.zip");
$ok->setZipPassword("hunter2");
echo $ok["a.txt"]->getContent();
// A fresh object with a wrong password cannot decrypt it.
$bad = new PharData("encw.zip");
$bad->setZipPassword("nope");
echo "|len=", strlen($bad["a.txt"]->getContent());
unlink("encw.zip");
"#,
    );
    assert_eq!(out, "secret payload|len=0");
}

/// `Phar` and `PharData` iterate over entries written through the OOP surface.
#[test]
fn test_phar_oop_iteration_tracks_written_entries() {
    let out = compile_and_run(
        r#"<?php
$p = new Phar("iter.phar");
$p->addFromString("one.txt", "alpha");
$p["two.txt"] = "bravo";
$p->addFromString("one.txt", "alpha2");
echo ($p instanceof Iterator) ? "iter|" : "no-iter|";
echo ($p instanceof Countable) ? "countable|" : "no-count|";
echo $p->count() . "|";
foreach ($p as $name => $info) {
    echo $name . "=" . $info->getContent() . "|";
}
$p->rewind();
echo get_class($p->current()) . "|";
unset($p["two.txt"]);
echo $p->count() . "|";
foreach ($p as $name => $info) {
    echo $name . "=" . $info->getContent() . "|";
}
$pd = new PharData("iter.tar");
$pd->addFromString("tar.txt", "tar");
foreach ($pd as $name => $info) {
    echo $name . "=" . $info->getContent();
}
unlink("iter.phar");
unlink("iter.tar");
"#,
    );
    assert_eq!(
        out,
        "iter|countable|2|one.txt=alpha2|two.txt=bravo|PharFileInfo|1|one.txt=alpha2|tar.txt=tar"
    );
}

/// `Phar` and `PharData` seed iteration from archives that already exist.
#[test]
fn test_phar_oop_iteration_scans_existing_archives() {
    let out = compile_and_run(
        r#"<?php
file_put_contents("phar://scan.phar/one.txt", "alpha");
file_put_contents("phar://scan.phar/two.txt", "bravo");
$p = new Phar("scan.phar");
echo $p->count() . "|";
foreach ($p as $name => $info) {
    echo $name . "=" . $info->getContent() . "|";
}
file_put_contents("phar://scan.tar/tar.txt", "tar");
$tar = new PharData("scan.tar");
echo $tar->count() . "|";
foreach ($tar as $name => $info) {
    echo $name . "=" . $info->getContent() . "|";
}
file_put_contents("phar://scan.zip/zip.txt", "zip");
$zip = new PharData("scan.zip");
echo $zip->count() . "|";
foreach ($zip as $name => $info) {
    echo $name . "=" . $info->getContent();
}
unlink("scan.phar");
unlink("scan.tar");
unlink("scan.zip");
"#,
    );
    assert_eq!(
        out,
        "2|one.txt=alpha|two.txt=bravo|1|tar.txt=tar|1|zip.txt=zip"
    );
}

/// `Phar::compressFiles()` and `decompressFiles()` rewrite native PHAR entry
/// compression while preserving readable payloads.
#[test]
fn test_phar_oop_compress_and_decompress_files() {
    let out = compile_and_run(
        r#"<?php
$p = new Phar("compress.phar");
$p->addFromString("one.txt", "alpha alpha alpha");
$p->addFromString("two.txt", "bravo bravo bravo");
$p->compressFiles(Phar::GZ);
echo $p["one.txt"]->getContent() . "|";
echo ($p->decompressFiles() ? "plain|" : "bad|");
echo $p["two.txt"]->getContent() . "|";
$zip = new PharData("compress.zip");
$zip->addFromString("zip.txt", "zip zip zip");
$zip->compressFiles(Phar::GZ);
echo $zip["zip.txt"]->getContent() . "|";
echo ($zip->decompressFiles() ? "zip-plain|" : "zip-bad|");
echo $zip["zip.txt"]->getContent() . "|";
echo (function_exists("__elephc_phar_set_compression") ? "visible" : "hidden");
"#,
    );
    assert_eq!(
        out,
        "alpha alpha alpha|plain|bravo bravo bravo|zip zip zip|zip-plain|zip zip zip|hidden"
    );
}

/// `Phar::delete()` and `PharData::delete()` remove archive entries through the
/// same PHAR-aware unlink path as ArrayAccess unset.
#[test]
fn test_phar_oop_delete_method_removes_entries() {
    let out = compile_and_run(
        r#"<?php
$p = new Phar("delete-method.phar");
$p->addFromString("one.txt", "alpha");
$p->addFromString("two.txt", "bravo");
echo ($p->delete("one.txt") ? "deleted|" : "bad|");
echo (isset($p["one.txt"]) ? "bad|" : "missing|");
echo $p["two.txt"]->getContent() . "|";
$pd = new PharData("delete-method.tar");
$pd->addFromString("one.txt", "tar-one");
$pd->addFromString("two.txt", "tar-two");
echo ($pd->delete("one.txt") ? "deleted|" : "bad|");
echo $pd["two.txt"]->getContent();
"#,
    );
    assert_eq!(out, "deleted|missing|bravo|deleted|tar-two");
}

/// ArrayAccess `unset()` on `Phar` and `PharData` deletes the archive entry and
/// leaves other entries readable.
#[test]
fn test_phar_oop_array_access_unset_deletes_entry() {
    let out = compile_and_run(
        r#"<?php
$p = new Phar("unset.phar");
$p["one.txt"] = "alpha";
$p["two.txt"] = "bravo";
unset($p["one.txt"]);
echo (isset($p["one.txt"]) ? "bad|" : "missing|");
echo $p["two.txt"]->getContent() . "|";
$pd = new PharData("unset.tar");
$pd["one.txt"] = "tar-one";
$pd["two.txt"] = "tar-two";
unset($pd["one.txt"]);
echo (isset($pd["one.txt"]) ? "bad|" : "missing|");
echo $pd["two.txt"]->getContent();
"#,
    );
    assert_eq!(out, "missing|bravo|missing|tar-two");
}

/// `file_get_contents()` of a literal `phar://` URL decodes the entry at compile
/// time (like the fopen read fast path) and returns its bytes as a string; a
/// missing entry returns `false`.
#[test]
fn test_file_get_contents_phar_literal_entry() {
    let phar = build_minimal_phar(&[
        ("hello.txt", b"Hello from phar!\n"),
        ("dir/inner.txt", b"inner content here"),
    ]);
    let path = std::env::temp_dir().join(format!("elephc_phar_fgc_{}.phar", std::process::id()));
    write_signed_phar_fixture(&path, &phar);
    let src = format!(
        r#"<?php
echo file_get_contents("phar://{p}/dir/inner.txt");
echo "|" . (file_get_contents("phar://{p}/nope.txt") === false ? "false" : "open");
"#,
        p = path.display()
    );
    let out = compile_and_run(&src);
    std::fs::remove_file(&path).ok();
    assert_eq!(out, "inner content here|false");
}

/// `file_get_contents()` of a NON-literal `phar://` URL reads the entry at run
/// time (via the `__rt_file_get_contents_maybe_phar` gate → runtime reader →
/// `stream_get_contents`): write a phar literally, then read it back through a
/// runtime path; a missing entry returns `false`.
#[test]
fn test_file_get_contents_phar_runtime_path() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
$f = fopen("phar://fg.phar/data.txt", "w");
fwrite($f, "runtime fgc");
fclose($f);
$p = "fg.phar";
echo file_get_contents("phar://" . $p . "/data.txt");
echo "|" . (file_get_contents("phar://" . $p . "/missing.txt") === false ? "false" : "open");
"#,
    );
    assert_eq!(out, "runtime fgc|false");
}

/// Verifies compiled PHP output for fopen phar missing archive returns false.
#[test]
fn test_fopen_phar_missing_archive_returns_false() {
    // A phar:// URL whose archive file does not exist lowers to PHP false,
    // matching a failed fopen().
    let out = compile_and_run(
        r#"<?php $f = @fopen("phar:///nonexistent/elephc-missing.phar/x.txt", "r"); echo $f === false ? "false" : "open";"#,
    );
    assert_eq!(out, "false");
}

/// Verifies compiled PHP output for fopen phar reads gzip entry.
#[test]
fn test_fopen_phar_reads_gzip_entry() {
    // PHP stores gzip-compressed phar entries as raw DEFLATE; the compiler
    // inflates them at compile time. The fixture is compressed with the same
    // flate2 encoder the compiler decodes, so the round-trip is version-stable.
    let content = b"gzip-compressed phar entry payload, repeated for ratio. ".repeat(8);
    let mut encoder =
        flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut encoder, &content).unwrap();
    let stored = encoder.finish().unwrap();
    assert!(stored.len() < content.len(), "fixture should actually compress");
    let phar = build_phar(&[TestPharEntry {
        name: "z.txt",
        uncompressed_size: content.len() as u32,
        stored: &stored,
        flags: 0x0000_11a4, // gzip (0x1000) | 0644
    }]);
    let path = std::env::temp_dir().join(format!("elephc_phar_m2_gz_{}.phar", std::process::id()));
    write_signed_phar_fixture(&path, &phar);
    let src = format!(
        r#"<?php $f = fopen("phar://{p}/z.txt", "r"); $s = fread($f, 8192); fclose($f); echo strlen($s) . "|" . substr($s, 0, 4);"#,
        p = path.display()
    );
    let out = compile_and_run(&src);
    std::fs::remove_file(&path).ok();
    assert_eq!(out, format!("{}|gzip", content.len()));
}

/// Verifies compiled PHP output for dynamic fopen phar reads gzip entry.
#[test]
fn test_fopen_phar_runtime_path_reads_gzip_entry() {
    // The runtime phar reader must inflate gzip entries when the archive path
    // arrives through string concatenation instead of the compile-time literal
    // fast path.
    let content = b"gzip-compressed phar entry payload, repeated for ratio. ".repeat(8);
    let mut encoder =
        flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut encoder, &content).unwrap();
    let stored = encoder.finish().unwrap();
    assert!(stored.len() < content.len(), "fixture should actually compress");
    let phar = build_phar(&[TestPharEntry {
        name: "z.txt",
        uncompressed_size: content.len() as u32,
        stored: &stored,
        flags: 0x0000_11a4, // gzip (0x1000) | 0644
    }]);
    let path = std::env::temp_dir().join(format!("elephc_phar_rt_gz_{}.phar", std::process::id()));
    write_signed_phar_fixture(&path, &phar);
    let src = format!(
        r#"<?php $p = "{p}"; $f = fopen("phar://" . $p . "/z.txt", "r"); $s = fread($f, 8192); fclose($f); echo strlen($s) . "|" . substr($s, 0, 4);"#,
        p = path.display()
    );
    let out = compile_and_run(&src);
    std::fs::remove_file(&path).ok();
    assert_eq!(out, format!("{}|gzip", content.len()));
}

/// Verifies compiled PHP output for fopen phar reads bzip2 entry.
#[test]
fn test_fopen_phar_reads_bzip2_entry() {
    // PHP stores bzip2 phar entries as a standard bzip2 stream ("BZh..."); the
    // compiler decompresses them at compile time via the pure-Rust bzip2-rs. A
    // pure-Rust decoder can't compress, so the fixture is a precomputed bzip2
    // blob of a known 232-byte string (`"bzip2-compressed phar entry. "` x8).
    const BZIP2_BLOB: &[u8] = &[
        0x42, 0x5a, 0x68, 0x39, 0x31, 0x41, 0x59, 0x26, 0x53, 0x59, 0x61, 0x39,
        0xa6, 0xe8, 0x00, 0x00, 0x1f, 0x99, 0x80, 0x40, 0x03, 0x10, 0x00, 0x3e,
        0x63, 0xdc, 0x30, 0x20, 0x00, 0x70, 0x53, 0x09, 0xa6, 0x80, 0xd3, 0x10,
        0x2a, 0xa8, 0x0c, 0x43, 0x46, 0x1a, 0x9b, 0x0b, 0x0a, 0x0e, 0x46, 0x45,
        0xc5, 0x44, 0xc5, 0x05, 0x46, 0x06, 0xe3, 0xa1, 0x21, 0x03, 0x22, 0x42,
        0xc2, 0xe2, 0x63, 0x02, 0xe2, 0x82, 0x07, 0x82, 0x82, 0x05, 0x44, 0x0f,
        0xc5, 0xdc, 0x91, 0x4e, 0x14, 0x24, 0x18, 0x4e, 0x69, 0xba, 0x00,
    ];
    let phar = build_phar(&[TestPharEntry {
        name: "b.txt",
        uncompressed_size: 232,
        stored: BZIP2_BLOB,
        flags: 0x0000_21a4, // bzip2 (0x2000) | 0644
    }]);
    let path = std::env::temp_dir().join(format!("elephc_phar_m2_bz_{}.phar", std::process::id()));
    write_signed_phar_fixture(&path, &phar);
    let src = format!(
        r#"<?php $f = fopen("phar://{p}/b.txt", "r"); $s = fread($f, 4096); fclose($f); echo strlen($s) . "|" . substr($s, 0, 26);"#,
        p = path.display()
    );
    let out = compile_and_run(&src);
    std::fs::remove_file(&path).ok();
    assert_eq!(out, "232|bzip2-compressed phar entr");
}

/// Verifies compiled PHP output for dynamic file_get_contents phar reads bzip2 entry.
#[test]
fn test_file_get_contents_phar_runtime_path_reads_bzip2_entry() {
    // Dynamic file_get_contents() routes through the runtime phar reader, so it
    // must publish libbz2 and decompress bzip2-compressed entry payloads there.
    let phar = build_phar(&[TestPharEntry {
        name: "b.txt",
        uncompressed_size: 232,
        stored: BZIP2_PHAR_BLOB,
        flags: 0x0000_21a4, // bzip2 (0x2000) | 0644
    }]);
    let path = std::env::temp_dir().join(format!("elephc_phar_rt_bz_{}.phar", std::process::id()));
    write_signed_phar_fixture(&path, &phar);
    let src = format!(
        r#"<?php $p = "{p}"; $s = file_get_contents("phar://" . $p . "/b.txt"); echo strlen($s) . "|" . substr($s, 0, 26);"#,
        p = path.display()
    );
    let out = compile_and_run(&src);
    std::fs::remove_file(&path).ok();
    assert_eq!(out, "232|bzip2-compressed phar entr");
}

/// Verifies a literal `fopen("phar://...")` URL can read a tar-based PHAR container.
#[test]
fn test_fopen_phar_literal_tar_entry() {
    let archive = build_tar_phar_container(&[
        ("plain.txt", b"plain"),
        ("dir/tar.txt", b"tar payload"),
    ]);
    let path = std::env::temp_dir().join(format!("elephc_phar_tar_lit_{}.tar", std::process::id()));
    std::fs::write(&path, &archive).unwrap();
    let src = format!(
        r#"<?php $f = fopen("phar://{p}/dir/tar.txt", "r"); echo fread($f, 64); fclose($f);"#,
        p = path.display()
    );
    let out = compile_and_run(&src);
    std::fs::remove_file(&path).ok();
    assert_eq!(out, "tar payload");
}

/// Verifies a literal `file_get_contents("phar://...")` URL can read a deflated ZIP PHAR entry.
#[test]
fn test_file_get_contents_phar_literal_zip_deflate_entry() {
    let archive = build_zip_phar_container(&[
        ("plain.txt", b"stored", false),
        ("deflated.txt", b"deflated zip payload", true),
    ]);
    let path = std::env::temp_dir().join(format!("elephc_phar_zip_lit_{}.zip", std::process::id()));
    std::fs::write(&path, &archive).unwrap();
    let src = format!(
        r#"<?php echo file_get_contents("phar://{p}/deflated.txt");"#,
        p = path.display()
    );
    let out = compile_and_run(&src);
    std::fs::remove_file(&path).ok();
    assert_eq!(out, "deflated zip payload");
}

/// Verifies a dynamic `file_get_contents()` PHAR URL uses the runtime bridge for tar containers.
#[test]
fn test_file_get_contents_phar_runtime_tar_entry() {
    let archive = build_tar_phar_container(&[
        ("plain.txt", b"plain"),
        ("dir/runtime.txt", b"runtime tar payload"),
    ]);
    let path = std::env::temp_dir().join(format!("elephc_phar_tar_rt_{}.tar", std::process::id()));
    std::fs::write(&path, &archive).unwrap();
    let src = format!(
        r#"<?php $p = "{p}"; echo file_get_contents("phar://" . $p . "/dir/runtime.txt");"#,
        p = path.display()
    );
    let out = compile_and_run(&src);
    std::fs::remove_file(&path).ok();
    assert_eq!(out, "runtime tar payload");
}

/// Verifies a dynamic `fopen()` PHAR URL uses the runtime bridge for deflated ZIP entries.
#[test]
fn test_fopen_phar_runtime_zip_deflate_entry() {
    let archive = build_zip_phar_container(&[
        ("plain.txt", b"stored", false),
        ("dir/deflated.txt", b"runtime zip payload", true),
    ]);
    let path = std::env::temp_dir().join(format!("elephc_phar_zip_rt_{}.zip", std::process::id()));
    std::fs::write(&path, &archive).unwrap();
    let src = format!(
        r#"<?php $p = "{p}"; $f = fopen("phar://" . $p . "/dir/deflated.txt", "r"); echo fread($f, 64); fclose($f);"#,
        p = path.display()
    );
    let out = compile_and_run(&src);
    std::fs::remove_file(&path).ok();
    assert_eq!(out, "runtime zip payload");
}

/// Verifies compiled PHP output for stream socket server creates listening socket.
#[test]
fn test_stream_socket_server_creates_listening_socket() {
    let out = compile_and_run(
        r#"<?php
$srv = stream_socket_server("tcp://127.0.0.1:0");
echo is_resource($srv) ? "r" : "x";
echo get_resource_type($srv);
"#,
    );
    assert_eq!(out, "rstream");
}

/// Verifies compiled PHP output for stream socket client tcp nodelay does not crash.
#[test]
fn test_stream_socket_client_tcp_nodelay_does_not_crash() {
    // socket.tcp_nodelay = 1 triggers __rt_apply_socket_client_opts after
    // connect, which sets TCP_NODELAY via setsockopt. The setsockopt result
    // isn't observable from PHP (best-effort) but the helper must not blow
    // up the connection sequence.
    let out = compile_and_run(
        r#"<?php
$srv = stream_socket_server("tcp://127.0.0.1:0");
$addr = stream_socket_get_name($srv, false);
stream_context_set_option(stream_context_get_default(), "socket", "tcp_nodelay", 1);
$client = stream_socket_client("tcp://" . $addr);
echo is_resource($client) ? "ok" : "fail";
if ($client) { fclose($client); }
fclose($srv);
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies compiled PHP output for stream socket client so broadcast does not crash.
#[test]
fn test_stream_socket_client_so_broadcast_does_not_crash() {
    // socket.so_broadcast = 1 triggers __rt_apply_socket_client_opts, which sets
    // SO_BROADCAST on the UDP socket via setsockopt. Not observable from PHP
    // (best-effort) but the option must be accepted without breaking the socket.
    let out = compile_and_run(
        r#"<?php
$srv = stream_socket_server("udp://127.0.0.1:0");
$addr = stream_socket_get_name($srv, false);
stream_context_set_option(stream_context_get_default(), "socket", "so_broadcast", 1);
$client = stream_socket_client("udp://" . $addr);
echo is_resource($client) ? "ok" : "fail";
if ($client) { fclose($client); }
fclose($srv);
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies compiled PHP output for stream socket client bindto binds local address.
#[test]
fn test_stream_socket_client_bindto_binds_local_address() {
    // socket.bindto = "127.0.0.1:0" routes through __rt_apply_socket_bindto
    // before connect(). After connect, the local end of the client socket
    // must report 127.0.0.1 as its address. The :0 lets the kernel pick
    // any free local port — we only assert on the host prefix.
    let out = compile_and_run(
        r#"<?php
$srv = stream_socket_server("tcp://127.0.0.1:0");
$addr = stream_socket_get_name($srv, false);
stream_context_set_option(stream_context_get_default(), "socket", "bindto", "127.0.0.1:0");
$client = stream_socket_client("tcp://" . $addr);
$local = stream_socket_get_name($client, false);
echo strpos($local, "127.0.0.1:") === 0 ? "ok" : "bad";
fclose($client);
fclose($srv);
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies compiled PHP output for stream socket server ipv6 v6only does not crash.
#[test]
fn test_stream_socket_server_ipv6_v6only_does_not_crash() {
    // socket.ipv6_v6only = 1 is best-effort: the option only matters for
    // IPv6 sockets, and setsockopt fails silently on a v4 socket (EINVAL).
    // The bind/listen should still succeed.
    let out = compile_and_run(
        r#"<?php
stream_context_set_option(stream_context_get_default(), "socket", "ipv6_v6only", 1);
$srv = stream_socket_server("tcp://127.0.0.1:0");
echo is_resource($srv) ? "ok" : "fail";
if ($srv) { fclose($srv); }
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies compiled PHP output for stream socket server so reuseport does not crash.
#[test]
fn test_stream_socket_server_so_reuseport_does_not_crash() {
    // socket.so_reuseport = 1 triggers __rt_apply_socket_server_opts after
    // the socket() call but before bind(). The setsockopt call is best-
    // effort; this test only verifies the server still binds successfully.
    let out = compile_and_run(
        r#"<?php
stream_context_set_option(stream_context_get_default(), "socket", "so_reuseport", 1);
$srv = stream_socket_server("tcp://127.0.0.1:0");
echo is_resource($srv) ? "ok" : "fail";
if ($srv) { fclose($srv); }
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies compiled PHP output for stream socket server backlog accepts connection.
#[test]
fn test_stream_socket_server_backlog_accepts_connection() {
    // socket.backlog (read as a string, like ftp.resume_pos) feeds the listen()
    // backlog via __rt_socket_backlog instead of the hardcoded 128. A small
    // backlog must still bind, listen, and accept at least one connection.
    let out = compile_and_run(
        r#"<?php
stream_context_set_option(stream_context_get_default(), "socket", "backlog", "5");
$srv = stream_socket_server("tcp://127.0.0.1:0");
$addr = stream_socket_get_name($srv, false);
$client = stream_socket_client("tcp://" . $addr);
$conn = stream_socket_accept($srv);
echo is_resource($conn) ? "accepted" : "fail";
if ($conn) { fclose($conn); }
fclose($client);
fclose($srv);
"#,
    );
    assert_eq!(out, "accepted");
}

/// Verifies compiled PHP output for stream socket server backlog default when unset.
#[test]
fn test_stream_socket_server_backlog_default_when_unset() {
    // No backlog option set: __rt_socket_backlog falls back to the default 128
    // and the server still binds (regression for the miss path).
    let out = compile_and_run(
        r#"<?php
$srv = stream_socket_server("tcp://127.0.0.1:0");
echo is_resource($srv) ? "ok" : "fail";
if ($srv) { fclose($srv); }
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies compiled PHP output for unix socket server backlog does not crash.
#[test]
fn test_unix_socket_server_backlog_does_not_crash() {
    // Exercises the unix_socket_server backlog site (whose ARM64 path is a leaf
    // that now spills x30 around the __rt_socket_backlog call).
    let out = compile_and_run(
        r#"<?php
$path = "/tmp/elephc_backlog_test.sock";
@unlink($path);
stream_context_set_option(stream_context_get_default(), "socket", "backlog", "3");
$srv = stream_socket_server("unix://" . $path);
echo is_resource($srv) ? "ok" : "fail";
if ($srv) { fclose($srv); }
@unlink($path);
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies compiled PHP output for stream socket server rejects bad address.
#[test]
fn test_stream_socket_server_rejects_bad_address() {
    let out = compile_and_run(
        r#"<?php
echo stream_socket_server("garbage") === false ? "a" : "A";
echo stream_socket_server("tcp://999.1.2.3:80") === false ? "b" : "B";
"#,
    );
    assert_eq!(out, "ab");
}

/// `stream_socket_server()`'s by-reference `$errno`/`$errstr` outputs are write-only and
/// undefined before the call, so the auto-vivify pass declares them like a declared function's
/// by-reference output. Reading them afterwards must not be an "Undefined variable".
#[test]
fn test_stream_socket_server_by_ref_error_outputs_are_declared() {
    let out = compile_and_run(
        r#"<?php
$server = stream_socket_server("tcp://127.0.0.1:0", $errno, $errstr);
echo is_resource($server) ? "ok" : "fail";
echo ":", $errno === null && $errstr === null ? "unset" : "set";
"#,
    );
    assert_eq!(out, "ok:unset");
}

/// Verifies compiled PHP output for stream socket client connects to server.
#[test]
fn test_stream_socket_client_connects_to_server() {
    let out = compile_and_run(
        r#"<?php
$srv = stream_socket_server("tcp://127.0.0.1:54731");
$cli = stream_socket_client("tcp://127.0.0.1:54731");
echo is_resource($cli) ? "connected" : "failed";
"#,
    );
    assert_eq!(out, "connected");
}

/// Mechanism guard for the enable_crypto SNI auto-default (#84): stream_socket_client
/// now records the transport host per fd via __rt_stash_connect_host before boxing
/// the result. This must not disturb the normal connect path — verify a full
/// client→server→client round-trip still works over a named-loopback address, and
/// that a failed connect (fd = -1, stash passthrough) still returns false.
#[test]
fn test_stream_socket_client_host_stash_does_not_break_connect() {
    let out = compile_and_run(
        r#"<?php
$srv = stream_socket_server("tcp://127.0.0.1:54838");
$cli = stream_socket_client("tcp://127.0.0.1:54838");
$conn = stream_socket_accept($srv);
fwrite($cli, "ping");
echo fread($conn, 4);
echo is_resource($cli) ? ":ok" : ":no";
$bad = stream_socket_client("tcp://127.0.0.1:1");
echo ($bad === false) ? ":closed" : ":open";
"#,
    );
    assert_eq!(out, "ping:ok:closed");
}

/// Verifies compiled PHP output for stream socket client rejects closed port.
#[test]
fn test_stream_socket_client_rejects_closed_port() {
    let out =
        compile_and_run(r#"<?php var_dump(stream_socket_client("tcp://127.0.0.1:1") === false);"#);
    assert_eq!(out, "bool(true)\n");
}

/// Verifies compiled PHP output for stream socket accept exchanges data.
#[test]
fn test_stream_socket_accept_exchanges_data() {
    let out = compile_and_run(
        r#"<?php
$srv = stream_socket_server("tcp://127.0.0.1:54732");
$cli = stream_socket_client("tcp://127.0.0.1:54732");
$conn = stream_socket_accept($srv);
echo is_resource($conn) ? "a" : "x";
fwrite($cli, "ping");
echo fread($conn, 16);
"#,
    );
    assert_eq!(out, "aping");
}

/// Verifies compiled PHP output for stream socket accept timeout returns false.
#[test]
fn test_stream_socket_accept_timeout_returns_false() {
    // With no client connecting, stream_socket_accept() must respect the
    // timeout and return false instead of blocking forever. 0 seconds
    // (poll) is the strictest test of the select() gate.
    let out = compile_and_run(
        r#"<?php
$srv = stream_socket_server("tcp://127.0.0.1:54933");
$conn = stream_socket_accept($srv, 0);
echo is_bool($conn) ? "timeout" : "got_conn";
"#,
    );
    assert_eq!(out, "timeout");
}

/// Verifies compiled PHP output for stream socket accept peer name inet.
#[test]
fn test_stream_socket_accept_peer_name_inet() {
    // The optional 3rd argument receives the peer A.B.C.D:port string for
    // IPv4 connections. The client's source port is ephemeral but the
    // host part is deterministic, so check the prefix.
    let out = compile_and_run(
        r#"<?php
$srv = stream_socket_server("tcp://127.0.0.1:54934");
$cli = stream_socket_client("tcp://127.0.0.1:54934");
$peer = "";
$conn = stream_socket_accept($srv, -1, $peer);
echo is_resource($conn) ? "ok|" : "fail|";
echo substr($peer, 0, 10);
"#,
    );
    assert_eq!(out, "ok|127.0.0.1:");
}

/// Verifies compiled PHP output for stream socket accept peer name unix.
#[test]
fn test_stream_socket_accept_peer_name_unix() {
    // Unix-domain peers are anonymous unless the client bound a name first,
    // which stream_socket_client() does not do — so the peer_name slot ends
    // up as an empty string (matching PHP for unnamed Unix peers).
    let out = compile_and_run(
        r#"<?php
$path = "/tmp/elephc_accept_peer_test.sock";
unlink($path);
$srv = stream_socket_server("unix://" . $path);
$cli = stream_socket_client("unix://" . $path);
$peer = "preseed";
$conn = stream_socket_accept($srv, -1, $peer);
echo is_resource($conn) ? "ok|" : "fail|";
echo strlen($peer);
unlink($path);
"#,
    );
    assert_eq!(out, "ok|0");
}

/// Verifies compiled PHP output for stream get line splits on delimiter.
#[test]
fn test_stream_get_line_splits_on_delimiter() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
file_put_contents("sgl.txt", "alpha\nbeta\ngamma");
$f = fopen("sgl.txt", "r");
echo stream_get_line($f, 100, "\n") . "|";
echo stream_get_line($f, 100, "\n") . "|";
echo stream_get_line($f, 100, "\n");
fclose($f);
unlink("sgl.txt");
"#,
    );
    assert_eq!(out, "alpha|beta|gamma");
}

/// Verifies compiled PHP output for stream get line respects length cap.
#[test]
fn test_stream_get_line_respects_length_cap() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
file_put_contents("sgl_cap.txt", "0123456789");
$f = fopen("sgl_cap.txt", "r");
echo stream_get_line($f, 4, "\n");
fclose($f);
unlink("sgl_cap.txt");
"#,
    );
    assert_eq!(out, "0123");
}

/// Verifies compiled PHP output for stream get line loop terminates at eof.
#[test]
fn test_stream_get_line_loop_terminates_at_eof() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
file_put_contents("sgl_eof.txt", "x\ny\n");
$f = fopen("sgl_eof.txt", "r");
$count = 0;
while (!feof($f)) {
    $line = stream_get_line($f, 100, "\n");
    if ($line !== "") { $count = $count + 1; }
}
echo $count;
fclose($f);
unlink("sgl_eof.txt");
"#,
    );
    assert_eq!(out, "2");
}

/// Verifies compiled PHP output for stream set blocking toggles mode.
#[test]
fn test_stream_set_blocking_toggles_mode() {
    let out = compile_and_run(
        r#"<?php
echo stream_set_blocking(STDIN, false) ? "n" : "N";
echo stream_set_blocking(STDIN, true) ? "b" : "B";
"#,
    );
    assert_eq!(out, "nb");
}

/// Verifies nonblocking fread/fgets misses do not mark the stream EOF.
#[test]
fn test_nonblocking_socket_reads_do_not_mark_eof() {
    let out = compile_and_run(
        r#"<?php
$pair = stream_socket_pair(STREAM_PF_UNIX, STREAM_SOCK_STREAM, 0);
stream_set_blocking($pair[0], false);
$first = fread($pair[0], 5);
echo $first === "" ? "empty" : "data";
echo "|";
echo feof($pair[0]) ? "eof" : "open";
echo "|";
$line = fgets($pair[0]);
echo $line === false ? "false" : "line";
echo "|";
echo feof($pair[0]) ? "eof" : "open";
echo "|";
$char = fgetc($pair[0]);
echo $char === false ? "false" : "char";
echo "|";
echo feof($pair[0]) ? "eof" : "open";
echo "|";
fwrite($pair[1], "hi\n");
echo fgets($pair[0]);
echo feof($pair[0]) ? "eof" : "open";
"#,
    );
    assert_eq!(out, "empty|open|false|open|false|open|hi\nopen");
}

/// Verifies `stream_get_line()` treats a nonblocking miss as transient instead of EOF.
#[test]
fn test_nonblocking_stream_get_line_does_not_mark_eof() {
    let out = compile_and_run(
        r#"<?php
$pair = stream_socket_pair(STREAM_PF_UNIX, STREAM_SOCK_STREAM, 0);
stream_set_blocking($pair[0], false);
$miss = stream_get_line($pair[0], 8);
echo $miss === "" ? "empty" : "data";
echo "|";
echo feof($pair[0]) ? "eof" : "open";
echo "|";
fwrite($pair[1], "ready\n");
echo stream_get_line($pair[0], 8, "\n");
"#,
    );
    assert_eq!(out, "empty|open|ready");
}

/// Verifies compiled PHP output for stream socket shutdown on connection.
#[test]
fn test_stream_socket_shutdown_on_connection() {
    let out = compile_and_run(
        r#"<?php
$srv = stream_socket_server("tcp://127.0.0.1:54733");
$cli = stream_socket_client("tcp://127.0.0.1:54733");
$conn = stream_socket_accept($srv);
echo stream_socket_shutdown($conn, 2) ? "down" : "fail";
"#,
    );
    assert_eq!(out, "down");
}

/// Verifies compiled PHP output for gethostname returns nonempty string.
#[test]
fn test_gethostname_returns_nonempty_string() {
    let out = compile_and_run(r#"<?php echo strlen(gethostname()) > 0 ? "named" : "empty";"#);
    assert_eq!(out, "named");
}

/// Verifies compiled PHP output for gethostbyname resolves localhost.
#[test]
fn test_gethostbyname_resolves_localhost() {
    // gethostbyname() resolves a host name to its IPv4 address; a numeric
    // address resolves to itself.
    let out = compile_and_run(
        r#"<?php echo gethostbyname("localhost"); echo "|"; echo gethostbyname("127.0.0.1");"#,
    );
    assert_eq!(out, "127.0.0.1|127.0.0.1");
}

/// Verifies compiled PHP output for gethostbyname unresolved returns input.
#[test]
fn test_gethostbyname_unresolved_returns_input() {
    // PHP returns the host name unchanged when it cannot be resolved.
    let out = compile_and_run(r#"<?php echo gethostbyname("no-such-host.invalid");"#);
    assert_eq!(out, "no-such-host.invalid");
}

/// Verifies compiled PHP output for gethostbyaddr resolves valid address.
#[test]
fn test_gethostbyaddr_resolves_valid_address() {
    // gethostbyaddr() reverse-resolves a valid IPv4 address to a host name,
    // or returns the address unchanged when no record exists.
    let out = compile_and_run(
        r#"<?php echo strlen(gethostbyaddr("127.0.0.1")) > 0 ? "named" : "empty";"#,
    );
    assert_eq!(out, "named");
}

/// Verifies compiled PHP output for gethostbyaddr malformed address is false.
#[test]
fn test_gethostbyaddr_malformed_address_is_false() {
    // A malformed address yields PHP false.
    let out = compile_and_run(
        r#"<?php echo gethostbyaddr("not-an-ip-address") === false ? "false" : "?";"#,
    );
    assert_eq!(out, "false");
}

/// Verifies compiled PHP output for getprotobyname known protocols.
#[test]
fn test_getprotobyname_known_protocols() {
    let out = compile_and_run(
        r#"<?php
echo getprotobyname("tcp");
echo "|";
echo getprotobyname("udp");
echo "|";
echo getprotobyname("icmp");
"#,
    );
    assert_eq!(out, "6|17|1");
}

/// Verifies compiled PHP output for getprotobyname alias and missing.
#[test]
fn test_getprotobyname_alias_and_missing() {
    let out = compile_and_run(
        r#"<?php
echo getprotobyname("TCP");
echo "|";
echo getprotobyname("no_such_protocol") === false ? "false" : "?";
"#,
    );
    assert_eq!(out, "6|false");
}

/// Verifies compiled PHP output for getprotobynumber known numbers.
#[test]
fn test_getprotobynumber_known_numbers() {
    let out = compile_and_run(
        r#"<?php
echo getprotobynumber(6);
echo "|";
echo getprotobynumber(17);
echo "|";
echo getprotobynumber(1);
"#,
    );
    assert_eq!(out, "tcp|udp|icmp");
}

/// Verifies protocol zero and its host-defined name resolve in both directions.
#[test]
fn test_protocol_zero_host_name_round_trip() {
    // Protocol zero is named "ip" on some systems and "hopopt" on others.
    let out = compile_and_run(
        r#"<?php
$name = getprotobynumber(0);
echo $name . "|" . getprotobyname($name);
"#,
    );
    let (name, number) = out
        .split_once('|')
        .expect("expected protocol zero output in name|number format");
    assert!(!name.is_empty(), "expected a non-empty protocol name");
    assert_eq!(number, "0", "expected protocol name to round-trip to zero");
}

/// Verifies compiled PHP output for getprotobynumber persists across calls.
#[test]
fn test_getprotobynumber_persists_across_calls() {
    let out = compile_and_run(
        r#"<?php
$n = getprotobynumber(6);
$m = getprotobynumber(17);
echo $n . "/" . $m;
echo "|";
echo getprotobynumber(999) === false ? "false" : "?";
"#,
    );
    assert_eq!(out, "tcp/udp|false");
}

/// Verifies compiled PHP output for getservbyname known services.
#[test]
fn test_getservbyname_known_services() {
    let out = compile_and_run(
        r#"<?php
echo getservbyname("http", "tcp");
echo "|";
echo getservbyname("https", "tcp");
echo "|";
echo getservbyname("domain", "udp");
"#,
    );
    assert_eq!(out, "80|443|53");
}

/// Verifies compiled PHP output for getservbyname alias and missing.
#[test]
fn test_getservbyname_alias_and_missing() {
    let out = compile_and_run(
        r#"<?php
echo getservbyname("www", "tcp");
echo "|";
echo getservbyname("no_such_service", "tcp") === false ? "false" : "?";
"#,
    );
    assert_eq!(out, "80|false");
}

/// Verifies compiled PHP output for getservbyport known ports.
#[test]
fn test_getservbyport_known_ports() {
    let out = compile_and_run(
        r#"<?php
echo getservbyport(80, "tcp");
echo "|";
echo getservbyport(443, "tcp");
echo "|";
echo getservbyport(53, "udp");
"#,
    );
    assert_eq!(out, "http|https|domain");
}

/// Verifies compiled PHP output for getservbyport persists and missing.
#[test]
fn test_getservbyport_persists_and_missing() {
    let out = compile_and_run(
        r#"<?php
$a = getservbyport(80, "tcp");
$b = getservbyport(22, "tcp");
echo $a . "/" . $b;
echo "|";
echo getservbyport(80, "no_such_proto") === false ? "false" : "?";
"#,
    );
    assert_eq!(out, "http/ssh|false");
}

/// Verifies compiled PHP output for stream set timeout on socket.
#[test]
fn test_stream_set_timeout_on_socket() {
    // A short receive timeout makes the no-data fread() return instead of
    // blocking forever — the test completing at all proves it took effect.
    let out = compile_and_run(
        r#"<?php
$srv = stream_socket_server("tcp://127.0.0.1:54734");
$cli = stream_socket_client("tcp://127.0.0.1:54734");
$conn = stream_socket_accept($srv);
echo stream_set_timeout($conn, 0, 50000) ? "set" : "fail";
echo "|";
$data = fread($conn, 10);
echo "done";
"#,
    );
    assert_eq!(out, "set|done");
}

/// Verifies compiled PHP output for stream socket sendto connected.
#[test]
fn test_stream_socket_sendto_connected() {
    let out = compile_and_run(
        r#"<?php
$srv = stream_socket_server("tcp://127.0.0.1:54736");
$cli = stream_socket_client("tcp://127.0.0.1:54736");
$conn = stream_socket_accept($srv);
echo stream_socket_sendto($cli, "ping");
echo "|";
echo fread($conn, 16);
"#,
    );
    assert_eq!(out, "4|ping");
}

/// Verifies compiled PHP output for stream socket recvfrom connected.
#[test]
fn test_stream_socket_recvfrom_connected() {
    let out = compile_and_run(
        r#"<?php
$srv = stream_socket_server("tcp://127.0.0.1:54738");
$cli = stream_socket_client("tcp://127.0.0.1:54738");
$conn = stream_socket_accept($srv);
stream_socket_sendto($cli, "first");
$a = stream_socket_recvfrom($conn, 32);
stream_socket_sendto($cli, "second");
$b = stream_socket_recvfrom($conn, 32);
echo $a . "/" . $b;
"#,
    );
    assert_eq!(out, "first/second");
}

/// Verifies compiled PHP output for stream socket recvfrom address out param.
#[test]
fn test_stream_socket_recvfrom_address_out_param() {
    // The optional 4th argument receives the sender address by reference.
    let out = compile_and_run(
        r#"<?php
$srv = stream_socket_server("udp://127.0.0.1:54745");
$cli = stream_socket_client("udp://127.0.0.1:54745");
fwrite($cli, "hello");
$addr = "";
$data = stream_socket_recvfrom($srv, 32, 0, $addr);
echo $data . "|" . substr($addr, 0, 10);
"#,
    );
    assert_eq!(out, "hello|127.0.0.1:");
}

/// Verifies compiled PHP output for stream socket recvfrom address overwrites slot.
#[test]
fn test_stream_socket_recvfrom_address_overwrites_slot() {
    // Regression: the address write-back must overwrite the variable's
    // string slot fully — pointer and length — so a pre-seeded value of a
    // different length cannot leak into the result.
    //
    // A `socketpair`-created Unix-domain socket has no bound name, so the
    // PHP-compatible sender address is the empty string. The pre-seeded
    // "PRESEED" length still has to be reset to 0 by the writeback.
    let out = compile_and_run(
        r#"<?php
$pair = stream_socket_pair(STREAM_PF_UNIX, STREAM_SOCK_STREAM, 0);
fwrite($pair[0], "hi");
$addr = "PRESEED";
$data = stream_socket_recvfrom($pair[1], 8, 0, $addr);
echo $data . "|" . $addr . "|" . strlen($addr);
"#,
    );
    assert_eq!(out, "hi||0");
}

/// Verifies compiled PHP output for udp socket round trip.
#[test]
fn test_udp_socket_round_trip() {
    let out = compile_and_run(
        r#"<?php
$srv = stream_socket_server("udp://127.0.0.1:54740");
$cli = stream_socket_client("udp://127.0.0.1:54740");
fwrite($cli, "udp datagram");
echo fread($srv, 32);
"#,
    );
    assert_eq!(out, "udp datagram");
}

/// Verifies compiled PHP output for stream socket sendto to udp address.
#[test]
fn test_stream_socket_sendto_to_udp_address() {
    let out = compile_and_run(
        r#"<?php
$a = stream_socket_server("udp://127.0.0.1:54741");
$b = stream_socket_server("udp://127.0.0.1:54742");
echo stream_socket_sendto($b, "abc", 0, "udp://127.0.0.1:54741");
echo "|";
echo fread($a, 16);
"#,
    );
    assert_eq!(out, "3|abc");
}

/// Verifies compiled PHP output for unix socket round trip.
#[test]
fn test_unix_socket_round_trip() {
    let out = compile_and_run(
        r#"<?php
$path = "/tmp/elephc_unix_codegen_test.sock";
unlink($path);
$srv = stream_socket_server("unix://" . $path);
$cli = stream_socket_client("unix://" . $path);
$conn = stream_socket_accept($srv);
fwrite($cli, "unix payload");
echo fread($conn, 32);
unlink($path);
"#,
    );
    assert_eq!(out, "unix payload");
}

/// Verifies compiled PHP output for udg socket round trip.
#[test]
fn test_udg_socket_round_trip() {
    // udg:// is the Unix-domain datagram transport: the server binds (no
    // listen/accept, since datagrams are connectionless), and the client's
    // connect() sets the default destination so fwrite can send a datagram.
    let out = compile_and_run(
        r#"<?php
$path = "/tmp/elephc_udg_codegen_test.sock";
unlink($path);
$srv = stream_socket_server("udg://" . $path);
$cli = stream_socket_client("udg://" . $path);
fwrite($cli, "udg datagram");
echo fread($srv, 32);
unlink($path);
"#,
    );
    assert_eq!(out, "udg datagram");
}

/// Verifies compiled PHP output for stream socket sendto to udg address.
#[test]
fn test_stream_socket_sendto_to_udg_address() {
    // stream_socket_sendto() accepts a udg:// target: the sender must be a
    // bound Unix-domain datagram socket, but it doesn't have to be connected
    // to the receiver. The kernel routes the datagram by sockaddr_un path.
    let out = compile_and_run(
        r#"<?php
$srv_path = "/tmp/elephc_udg_sendto_srv.sock";
$cli_path = "/tmp/elephc_udg_sendto_cli.sock";
unlink($srv_path);
unlink($cli_path);
$srv = stream_socket_server("udg://" . $srv_path);
$cli = stream_socket_server("udg://" . $cli_path);
$n = stream_socket_sendto($cli, "udg-via-sendto", 0, "udg://" . $srv_path);
echo $n . "|" . fread($srv, 32);
unlink($srv_path);
unlink($cli_path);
"#,
    );
    assert_eq!(out, "14|udg-via-sendto");
}

/// Verifies compiled PHP output for stream socket sendto to unix address.
#[test]
fn test_stream_socket_sendto_to_unix_address() {
    // stream_socket_sendto() can also target a unix:// (SOCK_STREAM) listener
    // for connectionless writes from a separately-opened socket. The kernel
    // requires the sender's socket type and the target's type to be
    // compatible, so this exercises the Unix-domain sockaddr_un build through
    // the existing socketpair (SOCK_STREAM) sender.
    let out = compile_and_run(
        r#"<?php
$path = "/tmp/elephc_unix_sendto_test.sock";
unlink($path);
$srv = stream_socket_server("unix://" . $path);
$cli = stream_socket_client("unix://" . $path);
$conn = stream_socket_accept($srv);
$n = stream_socket_sendto($cli, "unix-via-sendto", 0, "");
echo $n . "|" . fread($conn, 32);
unlink($path);
"#,
    );
    assert_eq!(out, "15|unix-via-sendto");
}

/// Minimal one-shot passive-mode FTP server for the `ftp://` codegen test.
/// Binds the control port immediately, then serves one client on a thread by
/// dispatching on each command verb (so any login command order is accepted).
fn spawn_ftp_server(port: u16, content: &'static [u8]) -> std::thread::JoinHandle<()> {
    use std::io::{Read, Write};
    let listener =
        std::net::TcpListener::bind(("127.0.0.1", port)).expect("ftp test: bind control port");
    std::thread::spawn(move || {
        let (mut ctrl, _) = listener.accept().expect("ftp test: accept control");
        let read_line = |s: &mut std::net::TcpStream| {
            let mut buf = Vec::new();
            let mut byte = [0u8; 1];
            while s.read(&mut byte).unwrap_or(0) == 1 {
                buf.push(byte[0]);
                if buf.ends_with(b"\r\n") {
                    break;
                }
            }
            buf
        };
        ctrl.write_all(b"220 ready\r\n").unwrap();
        let mut data_listener: Option<std::net::TcpListener> = None;
        loop {
            let cmd = read_line(&mut ctrl);
            if cmd.is_empty() {
                break;
            }
            let verb = cmd
                .split(|&b| b == b' ' || b == b'\r')
                .next()
                .unwrap_or(b"")
                .to_ascii_uppercase();
            match verb.as_slice() {
                b"USER" => ctrl.write_all(b"331 need password\r\n").unwrap(),
                b"PASS" => ctrl.write_all(b"230 logged in\r\n").unwrap(),
                b"TYPE" => ctrl.write_all(b"200 type set\r\n").unwrap(),
                b"PASV" => {
                    let dl = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
                    let dport = dl.local_addr().unwrap().port();
                    ctrl.write_all(
                        format!(
                            "227 Entering Passive Mode (127,0,0,1,{},{})\r\n",
                            dport >> 8,
                            dport & 0xff
                        )
                        .as_bytes(),
                    )
                    .unwrap();
                    data_listener = Some(dl);
                }
                b"RETR" => {
                    let dl = data_listener.take().expect("ftp test: RETR before PASV");
                    let (mut data, _) = dl.accept().unwrap();
                    ctrl.write_all(b"150 opening data connection\r\n").unwrap();
                    data.write_all(content).unwrap();
                    drop(data);
                    ctrl.write_all(b"226 transfer complete\r\n").unwrap();
                }
                b"QUIT" => {
                    ctrl.write_all(b"221 bye\r\n").unwrap();
                    break;
                }
                _ => ctrl.write_all(b"200 ok\r\n").unwrap(),
            }
        }
    })
}

/// FTP server variant that captures every control-channel command and
/// returns the captured-command log as the data-channel body so tests
/// can assert that specific commands (REST, etc.) were sent.
fn spawn_ftp_command_echo_server(port: u16) -> std::thread::JoinHandle<()> {
    use std::io::{Read, Write};
    let listener =
        std::net::TcpListener::bind(("127.0.0.1", port)).expect("ftp test: bind control port");
    std::thread::spawn(move || {
        let (mut ctrl, _) = listener.accept().expect("ftp test: accept control");
        let read_line = |s: &mut std::net::TcpStream| {
            let mut buf = Vec::new();
            let mut byte = [0u8; 1];
            while s.read(&mut byte).unwrap_or(0) == 1 {
                buf.push(byte[0]);
                if buf.ends_with(b"\r\n") {
                    break;
                }
            }
            buf
        };
        ctrl.write_all(b"220 ready\r\n").unwrap();
        let mut data_listener: Option<std::net::TcpListener> = None;
        let mut commands: Vec<u8> = Vec::new();
        loop {
            let cmd = read_line(&mut ctrl);
            if cmd.is_empty() {
                break;
            }
            commands.extend_from_slice(&cmd);
            let verb = cmd
                .split(|&b| b == b' ' || b == b'\r')
                .next()
                .unwrap_or(b"")
                .to_ascii_uppercase();
            match verb.as_slice() {
                b"USER" => ctrl.write_all(b"331 need password\r\n").unwrap(),
                b"PASS" => ctrl.write_all(b"230 logged in\r\n").unwrap(),
                b"TYPE" => ctrl.write_all(b"200 type set\r\n").unwrap(),
                b"PASV" => {
                    let dl = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
                    let dport = dl.local_addr().unwrap().port();
                    ctrl.write_all(
                        format!(
                            "227 Entering Passive Mode (127,0,0,1,{},{})\r\n",
                            dport >> 8,
                            dport & 0xff
                        )
                        .as_bytes(),
                    )
                    .unwrap();
                    data_listener = Some(dl);
                }
                b"REST" => ctrl.write_all(b"350 restarting\r\n").unwrap(),
                b"RETR" => {
                    let dl = data_listener.take().expect("ftp test: RETR before PASV");
                    let (mut data, _) = dl.accept().unwrap();
                    ctrl.write_all(b"150 opening data connection\r\n").unwrap();
                    data.write_all(&commands).unwrap();
                    drop(data);
                    ctrl.write_all(b"226 transfer complete\r\n").unwrap();
                }
                b"QUIT" => {
                    ctrl.write_all(b"221 bye\r\n").unwrap();
                    break;
                }
                _ => ctrl.write_all(b"200 ok\r\n").unwrap(),
            }
        }
    })
}

/// Verifies compiled PHP output for fopen ftp resume pos sends rest command.
#[test]
fn test_fopen_ftp_resume_pos_sends_rest_command() {
    // Phase 11 B2: stream_context_create(['ftp' => ['resume_pos' => '1024']])
    // makes __rt_ftp_open send "REST 1024\r\n" between PASV and RETR.
    // The echo server captures every command and returns the log as
    // the data-channel body, so the test sees REST in the response.
    let _server = spawn_ftp_command_echo_server(54994);
    let out = compile_and_run(
        r#"<?php
stream_context_set_option(stream_context_get_default(), "ftp", "resume_pos", "1024");
$f = fopen("ftp://127.0.0.1:54994/pub/file.txt", "r");
$log = stream_get_contents($f);
fclose($f);
echo strpos($log, "REST 1024\r\n") !== false ? "has-rest" : "no-rest";
"#,
    );
    assert_eq!(out, "has-rest");
}

/// Verifies compiled PHP output for fopen ftp no resume pos skips rest.
#[test]
fn test_fopen_ftp_no_resume_pos_skips_rest() {
    // With no resume_pos in context, the runtime must NOT send REST.
    // (Sending REST 0 would still work but pollutes the protocol — the
    // builder skips the call entirely on a missed context lookup.)
    let _server = spawn_ftp_command_echo_server(54993);
    let out = compile_and_run(
        r#"<?php
$f = fopen("ftp://127.0.0.1:54993/pub/file.txt", "r");
$log = stream_get_contents($f);
fclose($f);
echo strpos($log, "REST") !== false ? "has-rest" : "no-rest";
"#,
    );
    assert_eq!(out, "no-rest");
}

/// Verifies compiled PHP output for fopen ftp retrieves file.
#[test]
fn test_fopen_ftp_retrieves_file() {
    // fopen("ftp://...") performs the anonymous passive-mode handshake and
    // returns the data connection as a readable stream.
    let _server = spawn_ftp_server(54965, b"contents fetched over ftp");
    let out = compile_and_run(
        r#"<?php
$f = fopen("ftp://127.0.0.1:54965/pub/file.txt", "r");
echo fread($f, 64);
fclose($f);
"#,
    );
    assert_eq!(out, "contents fetched over ftp");
}

/// `file_get_contents($url)` routes a runtime `ftp://` URL through the FTP
/// wrapper open path, then slurps the returned data connection.
#[test]
fn test_file_get_contents_dynamic_ftp_url() {
    let _server = spawn_ftp_server(54966, b"dynamic contents fetched over ftp");
    let out = compile_and_run(
        r#"<?php
$url = "ftp://127.0.0.1:54966/pub/file.txt";
echo file_get_contents($url);
"#,
    );
    assert_eq!(out, "dynamic contents fetched over ftp");
}

/// `file_get_contents($url)` routes a runtime `ftps://` URL through the FTP
/// TLS path; an unreachable control port deterministically returns PHP false
/// while still exercising TLS linkage and dynamic scheme dispatch.
#[test]
fn test_file_get_contents_dynamic_ftps_unreachable_is_false() {
    let out = compile_and_run(
        r#"<?php
$url = "ftps://127.0.0.1:1/pub/file.txt";
$r = @file_get_contents($url);
echo $r === false ? "false" : "got";
"#,
    );
    assert_eq!(out, "false");
}

/// Verifies compiled PHP output for fopen ftp invalid url is false.
#[test]
fn test_fopen_ftp_invalid_url_is_false() {
    // An ftp:// URL without a path component fails like any bad fopen().
    let out = compile_and_run(
        r#"<?php $f = fopen("ftp://host-without-path", "r"); echo is_bool($f) ? "false" : "resource";"#,
    );
    assert_eq!(out, "false");
}

/// Minimal one-shot HTTP/1.0 server for the `http://` codegen test. Binds an
/// ephemeral port immediately (returned alongside the handle, so parallel and
/// orphaned test processes can never collide), then serves one client on a
/// thread: it drains the request headers and writes a close-framed response
/// whose body is `content`.
fn spawn_http_server(content: &'static [u8]) -> (std::thread::JoinHandle<()>, u16) {
    use std::io::{Read, Write};
    let listener =
        std::net::TcpListener::bind(("127.0.0.1", 0)).expect("http test: bind port");
    let port = listener.local_addr().expect("http test: local addr").port();
    let handle = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("http test: accept");
        // Drain the request up to the blank line that ends the headers.
        let mut req = Vec::new();
        let mut byte = [0u8; 1];
        while sock.read(&mut byte).unwrap_or(0) == 1 {
            req.push(byte[0]);
            if req.ends_with(b"\r\n\r\n") {
                break;
            }
        }
        let header = format!(
            "HTTP/1.0 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n",
            content.len()
        );
        sock.write_all(header.as_bytes()).unwrap();
        sock.write_all(content).unwrap();
        // Dropping the socket closes the connection so the client sees EOF.
    });
    (handle, port)
}

/// Same shape as `spawn_http_server` but echoes the received request bytes
/// back as the response body so tests can assert on the exact wire format
/// (method, path, headers, AND body) the elephc-built request produced.
fn spawn_http_echo_server() -> (std::thread::JoinHandle<()>, u16) {
    use std::io::{Read, Write};
    let listener =
        std::net::TcpListener::bind(("127.0.0.1", 0)).expect("http test: bind port");
    let port = listener.local_addr().expect("http test: local addr").port();
    let handle = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("http test: accept");
        let mut req = Vec::new();
        let mut byte = [0u8; 1];
        while sock.read(&mut byte).unwrap_or(0) == 1 {
            req.push(byte[0]);
            if req.ends_with(b"\r\n\r\n") {
                break;
            }
        }
        // If a Content-Length header is present, also drain that many body
        // bytes — otherwise POST-style requests would never have their body
        // bytes echoed back, masking real propagation bugs in the client.
        if let Some(idx) = twoway_find(&req, b"\r\nContent-Length: ") {
            let start = idx + b"\r\nContent-Length: ".len();
            let end = req[start..]
                .iter()
                .position(|&b| b == b'\r')
                .map(|p| start + p)
                .unwrap_or(req.len());
            if let Ok(n) = std::str::from_utf8(&req[start..end])
                .unwrap_or("0")
                .trim()
                .parse::<usize>()
            {
                let mut body = vec![0u8; n];
                let _ = sock.read_exact(&mut body);
                req.extend_from_slice(&body);
            }
        }
        let header = format!(
            "HTTP/1.0 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n",
            req.len()
        );
        sock.write_all(header.as_bytes()).unwrap();
        sock.write_all(&req).unwrap();
    });
    (handle, port)
}

/// Serves two HTTP responses on the same port: the first is a 302 with a
/// `Location:` header pointing to `final_path` on the same `127.0.0.1:port`,
/// the second is a 200 with `body`. Used to exercise the follow_location
/// path through both relative and absolute Location values.
fn spawn_http_redirect_server(
    location: &str,
    final_path: &'static str,
    body: &'static [u8],
) -> (std::thread::JoinHandle<()>, u16) {
    use std::io::{Read, Write};
    let listener =
        std::net::TcpListener::bind(("127.0.0.1", 0)).expect("http redirect: bind port");
    let port = listener.local_addr().expect("http redirect: local addr").port();
    // the absolute-URL fixture needs the ephemeral port inside the Location header
    let location = location.replace("{PORT}", &port.to_string());
    let handle = std::thread::spawn(move || {
        let read_until_double_crlf = |sock: &mut std::net::TcpStream| {
            let mut req = Vec::new();
            let mut byte = [0u8; 1];
            while sock.read(&mut byte).unwrap_or(0) == 1 {
                req.push(byte[0]);
                if req.ends_with(b"\r\n\r\n") {
                    break;
                }
            }
            req
        };
        // Hop 1: respond 302 redirecting to `location`.
        let (mut s1, _) = listener.accept().expect("http redirect: accept hop 1");
        let _ = read_until_double_crlf(&mut s1);
        let r1 = format!(
            "HTTP/1.0 302 Found\r\nLocation: {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            location
        );
        let _ = s1.write_all(r1.as_bytes());
        drop(s1);
        // Hop 2: serve the final body. Reject any unexpected path so the
        // assertion below pinpoints redirect-target bugs.
        let (mut s2, _) = listener.accept().expect("http redirect: accept hop 2");
        let req = read_until_double_crlf(&mut s2);
        let expected = format!("GET {} HTTP/1.0", final_path);
        if !req.starts_with(expected.as_bytes()) {
            let r2 = b"HTTP/1.0 400 Bad Request\r\nContent-Length: 0\r\n\r\n";
            let _ = s2.write_all(r2);
            return;
        }
        let r2 = format!(
            "HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        let _ = s2.write_all(r2.as_bytes());
        let _ = s2.write_all(body);
    });
    (handle, port)
}

/// Naive bytes-substring search — avoids pulling in extra crates for the
/// http test fixture.
fn twoway_find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    (0..=haystack.len() - needle.len()).find(|&i| &haystack[i..i + needle.len()] == needle)
}

/// The self-signed certificate every local-HTTPS fixture presents, kept in
/// `tests/fixtures/tls/` so the bridge-bundle transport tests (`src/bundles/transport.rs`) serve
/// it too. `pub(crate)` so `tests/codegen/curl/tls_fixture.rs` can serve the SAME material
/// rather than minting a second one: one certificate, one expiry, one place to renew it.
pub(crate) const TEST_HTTPS_CERT_PEM: &str = include_str!("../../fixtures/tls/elephc-test.crt");

/// The private key for [`TEST_HTTPS_CERT_PEM`]. `pub(crate)` for the same reason.
pub(crate) const TEST_HTTPS_KEY_PEM: &str = include_str!("../../fixtures/tls/elephc-test.key");

/// Minimal one-shot HTTPS server for deterministic `https://` wrapper tests.
/// Binds an ephemeral port and returns it alongside the handle.
pub(crate) fn spawn_https_server(content: &'static [u8]) -> (std::thread::JoinHandle<()>, u16) {
    use std::io::{Read, Write};
    use std::sync::Arc;

    let listener =
        std::net::TcpListener::bind(("127.0.0.1", 0)).expect("https test: bind port");
    let port = listener.local_addr().expect("https test: local addr").port();
    let handle = std::thread::spawn(move || {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let mut cert_reader = TEST_HTTPS_CERT_PEM.as_bytes();
        let certs = rustls_pemfile::certs(&mut cert_reader)
            .collect::<Result<Vec<_>, _>>()
            .expect("https test: parse cert");
        let mut key_reader = TEST_HTTPS_KEY_PEM.as_bytes();
        let key = rustls_pemfile::private_key(&mut key_reader)
            .expect("https test: parse private key")
            .expect("https test: private key present");
        let config = rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .expect("https test: build server config");

        let (tcp, _) = listener.accept().expect("https test: accept");
        tcp.set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .expect("https test: set read timeout");
        let conn =
            rustls::ServerConnection::new(Arc::new(config)).expect("https test: new connection");
        let mut tls = rustls::StreamOwned::new(conn, tcp);
        let mut request = [0u8; 1024];
        let _ = tls.read(&mut request);
        let headers = format!("HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n", content.len());
        tls.write_all(headers.as_bytes()).expect("https test: write headers");
        tls.write_all(content).expect("https test: write body");
        tls.flush().expect("https test: flush response");
    });
    (handle, port)
}

/// Verifies compiled PHP output for fopen http method default is get.
#[test]
fn test_fopen_http_method_default_is_get() {
    // Without a stream context, the request method falls back to "GET".
    // The echo server reflects the request bytes; the response body must
    // start with "GET /path HTTP/1.0\r\n".
    let (_server, port) = spawn_http_echo_server();
    let out = compile_and_run(
        &r#"<?php
$f = fopen("http://127.0.0.1:PHP_TEST_PORT/echo", "r");
$req = stream_get_contents($f);
fclose($f);
echo substr($req, 0, 19);
"#
        .replace("PHP_TEST_PORT", &port.to_string()),
    );
    assert_eq!(out, "GET /echo HTTP/1.0\r");
}

/// Verifies compiled PHP output for fopen http method overrides via context.
#[test]
fn test_fopen_http_method_overrides_via_context() {
    // Phase 11 B2: stream_context_create(['http' => ['method' => 'POST']])
    // propagates through __rt_http_build_request → the request line
    // starts with "POST" instead of the default "GET".
    let (_server, port) = spawn_http_echo_server();
    let out = compile_and_run(
        &r#"<?php
stream_context_set_option(stream_context_get_default(), "http", "method", "POST");
$f = fopen("http://127.0.0.1:PHP_TEST_PORT/api", "r");
$req = stream_get_contents($f);
fclose($f);
echo substr($req, 0, 21);
"#
        .replace("PHP_TEST_PORT", &port.to_string()),
    );
    assert_eq!(out, "POST /api HTTP/1.0\r\nH");
}

/// Verifies compiled PHP output for fopen http header inserted via context.
#[test]
fn test_fopen_http_header_inserted_via_context() {
    // Phase 11 B2: stream_context_create(['http' => ['header' => ...]])
    // propagates through __rt_http_build_request — the supplied header
    // line lands between the Host: line and the Connection: close line.
    let (_server, port) = spawn_http_echo_server();
    let out = compile_and_run(
        &r#"<?php
stream_context_set_option(stream_context_get_default(), "http", "header", "X-Trace: abc");
$f = fopen("http://127.0.0.1:PHP_TEST_PORT/path", "r");
$req = stream_get_contents($f);
fclose($f);
echo strpos($req, "\r\nX-Trace: abc\r\n") !== false ? "has-header" : "no-header";
"#
        .replace("PHP_TEST_PORT", &port.to_string()),
    );
    assert_eq!(out, "has-header");
}

/// Verifies compiled PHP output for fopen http content only emits body.
#[test]
fn test_fopen_http_content_only_emits_body() {
    // Reduced repro of the POST + content gap: set only ['http']['content']
    // without 'method'. If this passes, the bug is in set_option_4's two-call
    // sub-hash merge; if this fails, it's in the content lookup or emission.
    let (_server, port) = spawn_http_echo_server();
    let out = compile_and_run(
        &r#"<?php
stream_context_set_option(stream_context_get_default(), "http", "content", "x=y");
$f = fopen("http://127.0.0.1:PHP_TEST_PORT/p", "r");
$req = stream_get_contents($f);
fclose($f);
$has_clen = strpos($req, "\r\nContent-Length: 3\r\n") !== false;
$has_body = strpos($req, "\r\n\r\nx=y") !== false;
echo ($has_clen ? "clen-ok" : "clen-MISSING") . "|" . ($has_body ? "body-ok" : "body-MISSING");
"#
        .replace("PHP_TEST_PORT", &port.to_string()),
    );
    assert_eq!(out, "clen-ok|body-ok");
}

/// Verifies compiled PHP output for fopen http content post body with content length.
#[test]
fn test_fopen_http_content_post_body_with_content_length() {
    // Phase 11 B2 + post-deliverable: setting ['http']['content'] alongside
    // ['method' => 'POST'] propagates a Content-Length: N header and writes
    // the body bytes after the blank line. The echo server reflects the
    // raw request bytes so we can grep for both the header and the body.
    let (_server, port) = spawn_http_echo_server();
    let out = compile_and_run(
        &r#"<?php
stream_context_set_option(stream_context_get_default(), "http", "method", "POST");
stream_context_set_option(stream_context_get_default(), "http", "content", "foo=bar&baz=qux");
$f = fopen("http://127.0.0.1:PHP_TEST_PORT/submit", "r");
$req = stream_get_contents($f);
fclose($f);
$has_clen = strpos($req, "\r\nContent-Length: 15\r\n") !== false;
$has_body = strpos($req, "\r\n\r\nfoo=bar&baz=qux") !== false;
echo ($has_clen ? "clen-ok" : "clen-MISSING") . "|" . ($has_body ? "body-ok" : "body-MISSING");
"#
        .replace("PHP_TEST_PORT", &port.to_string()),
    );
    assert_eq!(out, "clen-ok|body-ok");
}

/// Verifies compiled PHP output for fopen http retrieves body.
#[test]
fn test_fopen_http_retrieves_body() {
    // fopen("http://...") issues an HTTP GET and exposes the response body
    // with the headers stripped as a readable stream.
    let (_server, port) = spawn_http_server(b"body delivered over http");
    let out = compile_and_run(&format!(
        r#"<?php
$f = fopen("http://127.0.0.1:{port}/page.txt", "r");
echo stream_get_contents($f);
fclose($f);
"#
    ));
    assert_eq!(out, "body delivered over http");
}

/// `file_get_contents("http://...")` opens the `http://` wrapper, slurps the
/// whole response body (headers stripped) into an owned string, and returns it
/// — equivalent to `fopen()` + `stream_get_contents()` + `fclose()` on the URL.
/// The owned-heap copy (via `__rt_str_persist`) survives the concat below.
#[test]
fn test_file_get_contents_over_http() {
    let (_server, port) = spawn_http_server(b"fgc over http body");
    let out = compile_and_run(&format!(
        r#"<?php
echo "[" . file_get_contents("http://127.0.0.1:{port}/page.txt") . "]";
"#
    ));
    assert_eq!(out, "[fgc over http body]");
}

/// `file_get_contents($url)` routes a runtime string beginning with `http://`
/// through the HTTP wrapper instead of the plain filesystem reader.
#[test]
fn test_file_get_contents_dynamic_http_url() {
    let (_server, port) = spawn_http_server(b"dynamic fgc over http");
    let out = compile_and_run(&format!(
        r#"<?php
$url = "http://127.0.0.1:{port}/page.txt";
echo "[" . file_get_contents($url) . "]";
"#
    ));
    assert_eq!(out, "[dynamic fgc over http]");
}

/// `file_get_contents("https://...")` succeeds against a local TLS server,
/// proving the literal HTTPS wrapper path returns an owned response body.
#[test]
fn test_file_get_contents_over_https_local_server() {
    let (_server, port) = spawn_https_server(b"fgc over local https");
    let out = compile_and_run(&format!(
        r#"<?php
stream_context_set_option(stream_context_get_default(), "ssl", "verify_peer", "0");
stream_context_set_option(stream_context_get_default(), "ssl", "verify_peer_name", "0");
echo "[" . file_get_contents("https://127.0.0.1:{port}/page.txt") . "]";
"#
    ));
    assert_eq!(out, "[fgc over local https]");
}

/// `file_get_contents($url)` also succeeds when the runtime string uses
/// `https://`, covering the non-literal dynamic URL dispatcher.
#[test]
fn test_file_get_contents_dynamic_https_local_server() {
    let (_server, port) = spawn_https_server(b"dynamic fgc over local https");
    let out = compile_and_run(&format!(
        r#"<?php
stream_context_set_option(stream_context_get_default(), "ssl", "verify_peer", "0");
stream_context_set_option(stream_context_get_default(), "ssl", "verify_peer_name", "0");
$url = "https://127.0.0.1:{port}/page.txt";
echo "[" . file_get_contents($url) . "]";
"#
    ));
    assert_eq!(out, "[dynamic fgc over local https]");
}

/// `file_get_contents($url)` routes a runtime `https://` URL through the HTTPS
/// wrapper dispatcher. A bad cafile fails before network I/O, making the TLS
/// path deterministic while still covering dynamic HTTPS linkage and parsing.
#[test]
fn test_file_get_contents_dynamic_https_cafile_bad_path_is_false() {
    let out = compile_and_run(
        r#"<?php
stream_context_set_option(stream_context_get_default(), "ssl", "cafile", "/nonexistent/elephc/ca.pem");
$url = "https://127.0.0.1:9/";
$r = @file_get_contents($url);
echo $r === false ? "false" : "got";
"#,
    );
    assert_eq!(out, "false");
}

/// `file_get_contents()` of an unreachable `http://` URL returns PHP `false`
/// (the wrapper open fails, so the result boxes bool false).
#[test]
fn test_file_get_contents_over_http_failure_is_false() {
    let out = compile_and_run(
        r#"<?php
$r = file_get_contents("http://127.0.0.1:1/nope");
echo $r === false ? "false" : "got";
"#,
    );
    assert_eq!(out, "false");
}

/// Verifies compiled PHP output for fopen http follow location relative path.
#[test]
fn test_fopen_http_follow_location_relative_path() {
    // 302 with a Location: /new redirects to the same host. The redirect
    // loop in __rt_http_open re-issues GET /new and serves the second body.
    let (_server, port) = spawn_http_redirect_server("/new", "/new", b"after-relative-redirect");
    let out = compile_and_run(&format!(
        r#"<?php
stream_context_set_option(stream_context_get_default(), "http", "follow_location", "1");
stream_context_set_option(stream_context_get_default(), "http", "max_redirects", "5");
$f = fopen("http://127.0.0.1:{port}/start", "r");
echo stream_get_contents($f);
fclose($f);
"#
    ));
    assert_eq!(out, "after-relative-redirect");
}

/// Verifies compiled PHP output for fopen http follow location absolute same host.
#[test]
fn test_fopen_http_follow_location_absolute_same_host() {
    // 302 with a Location: http://127.0.0.1:53902/final — same-host absolute
    // URLs are rewritten to /final and followed exactly like a relative
    // redirect. The fixture rejects any path other than /final, so this
    // test fails if the host:port parsing leaves stray prefix bytes in the
    // redirect path buffer.
    let (_server, port) = spawn_http_redirect_server(
        "http://127.0.0.1:{PORT}/final",
        "/final",
        b"after-absolute-redirect",
    );
    let out = compile_and_run(&format!(
        r#"<?php
stream_context_set_option(stream_context_get_default(), "http", "follow_location", "1");
stream_context_set_option(stream_context_get_default(), "http", "max_redirects", "5");
$f = fopen("http://127.0.0.1:{port}/start", "r");
echo stream_get_contents($f);
fclose($f);
"#
    ));
    assert_eq!(out, "after-absolute-redirect");
}

/// Verifies compiled PHP output for fopen http follow location cross host is not followed.
#[test]
fn test_fopen_http_follow_location_cross_host_is_not_followed() {
    // 302 with a Location: pointing to a different host:port is NOT followed
    // (cross-host redirect requires reconnecting, deferred for v1). The
    // initial 302 response is surfaced as-is; the body is empty because the
    // redirect response itself has Content-Length: 0.
    let (_server, port) = spawn_http_redirect_server(
        "http://other-host.invalid:80/whatever",
        "/never-reached",
        b"unreachable",
    );
    let out = compile_and_run(&format!(
        r#"<?php
stream_context_set_option(stream_context_get_default(), "http", "follow_location", "1");
stream_context_set_option(stream_context_get_default(), "http", "max_redirects", "5");
stream_context_set_option(stream_context_get_default(), "http", "ignore_errors", "1");
$f = fopen("http://127.0.0.1:{port}/start", "r");
echo strlen(stream_get_contents($f));
fclose($f);
"#
    ));
    assert_eq!(out, "0");
}

/// Verifies compiled PHP output for fopen ftps invalid url is false.
#[test]
fn test_fopen_ftps_invalid_url_is_false() {
    // An ftps:// URL with no authority fails at compile-time URL parsing,
    // mirroring the existing https:// invalid-URL test. The binary still
    // links elephc-tls, so a passing test exercises the whole linkage path
    // (TLS function-pointer slots, the runtime helper, and the runner's
    // -L target/debug wiring) before any real network IO.
    let out = compile_and_run(
        r#"<?php $f = fopen("ftps://", "r"); echo is_bool($f) ? "false" : "resource";"#,
    );
    assert_eq!(out, "false");
}

/// Verifies compiled PHP output for fopen ftps unreachable host is false.
#[test]
fn test_fopen_ftps_unreachable_host_is_false() {
    // ftps://127.0.0.1:1/foo — port 1 is unbound so __rt_stream_socket_client
    // returns -1 and __rt_ftp_open falls into the fail path. Returns false
    // without exploding the AUTH TLS dance.
    let out = compile_and_run(
        r#"<?php $f = @fopen("ftps://127.0.0.1:1/x", "r"); echo is_bool($f) ? "false" : "resource";"#,
    );
    assert_eq!(out, "false");
}

/// `file_get_contents("ftps://...")` reuses the ftps:// wrapper open plus the
/// shared slurp path; an unreachable host fails the open so the result is PHP
/// false. Also exercises the elephc-tls linkage the checker requires for ftps.
#[test]
fn test_file_get_contents_over_ftps_unreachable_is_false() {
    let out = compile_and_run(
        r#"<?php $r = @file_get_contents("ftps://127.0.0.1:1/x"); echo $r === false ? "false" : "got";"#,
    );
    assert_eq!(out, "false");
}

/// `file_get_contents("ftp://...")` over an unreachable host returns PHP false
/// (the ftp:// wrapper open fails), completing the URL-scheme coverage next to
/// the http:// success test.
#[test]
fn test_file_get_contents_over_ftp_unreachable_is_false() {
    let out = compile_and_run(
        r#"<?php $r = @file_get_contents("ftp://127.0.0.1:1/x"); echo $r === false ? "false" : "got";"#,
    );
    assert_eq!(out, "false");
}

/// Verifies compiled PHP output for fopen http invalid url is false.
#[test]
fn test_fopen_http_invalid_url_is_false() {
    // An http:// URL with no authority fails like any bad fopen().
    let out = compile_and_run(
        r#"<?php $f = fopen("http://", "r"); echo is_bool($f) ? "false" : "resource";"#,
    );
    assert_eq!(out, "false");
}

/// Verifies compiled PHP output for fopen https invalid url is false.
#[test]
fn test_fopen_https_invalid_url_is_false() {
    // An https:// URL with no authority fails at compile-time URL parsing.
    // The binary still links against the elephc-tls staticlib, so a passing
    // test here verifies the whole linkage path (TLS function pointer slots,
    // the runtime helper, the runner's -L target/debug wiring) before any
    // real network IO is involved.
    let out = compile_and_run(
        r#"<?php $f = fopen("https://", "r"); echo is_bool($f) ? "false" : "resource";"#,
    );
    assert_eq!(out, "false");
}

/// Verifies compiled PHP output for fopen https cafile bad path is false.
#[test]
fn test_fopen_https_cafile_bad_path_is_false() {
    // ssl.cafile routes the connect through elephc_tls_connect_cafile, which
    // loads the CA bundle BEFORE any TCP connect. A nonexistent cafile fails to
    // load → the connect returns -1 → fopen() returns false. This exercises the
    // cafile dispatch branch + the elephc-tls linkage deterministically (no
    // network), since the failure happens during cafile load.
    let out = compile_and_run(
        r#"<?php
stream_context_set_option(stream_context_get_default(), "ssl", "cafile", "/nonexistent/elephc/ca.pem");
$f = @fopen("https://127.0.0.1:9/", "r");
echo ($f === false) ? "false" : "open";
"#,
    );
    assert_eq!(out, "false");
}

/// Verifies compiled PHP output for fopen https capath bad path is false.
#[test]
fn test_fopen_https_capath_bad_path_is_false() {
    // OOS Phase C: ssl.capath routes the connect through elephc_tls_connect_capath,
    // which scans the directory for CA certs BEFORE any TCP connect. A nonexistent
    // directory yields no certs → the connect returns -1 → fopen() returns false.
    // Exercises the capath dispatch branch + linkage deterministically (no network).
    let out = compile_and_run(
        r#"<?php
stream_context_set_option(stream_context_get_default(), "ssl", "capath", "/nonexistent/elephc/cadir");
$f = @fopen("https://127.0.0.1:9/", "r");
echo ($f === false) ? "false" : "open";
"#,
    );
    assert_eq!(out, "false");
}

/// Verifies compiled PHP output for fopen https peer name and relaxed options fail closed.
#[test]
fn test_fopen_https_peer_name_and_relaxed_options_fail_closed() {
    // OOS Phase C: ssl.peer_name routes through elephc_tls_connect_peer_name
    // (verify the cert for a different name), and ssl.allow_self_signed /
    // ssl.verify_peer_name = "0" route through the relaxed (insecure) verifier.
    // Each connects to an unreachable port, so the connect fails and fopen()
    // returns false — this exercises the new dispatch branches + the elephc-tls
    // linkage deterministically (no live TLS server needed).
    let out = compile_and_run(
        r#"<?php
$d = stream_context_get_default();
stream_context_set_option($d, "ssl", "peer_name", "example.com");
echo (@fopen("https://127.0.0.1:9/", "r") === false) ? "P" : "p";
stream_context_set_option($d, "ssl", "peer_name", "");
stream_context_set_option($d, "ssl", "allow_self_signed", "1");
echo (@fopen("https://127.0.0.1:9/", "r") === false) ? "S" : "s";
stream_context_set_option($d, "ssl", "allow_self_signed", "");
stream_context_set_option($d, "ssl", "verify_peer_name", "0");
echo (@fopen("https://127.0.0.1:9/", "r") === false) ? "V" : "v";
"#,
    );
    assert_eq!(out, "PSV");
}

/// End-to-end smoke against a real HTTPS host pinned to a custom CA bundle via
/// `ssl.cafile`. Requires outbound network plus a CA file on disk that signs
/// the host's chain, so it is `#[ignore]`d; it documents the manual
/// verification path for the cafile connect variant.
#[test]
#[ignore]
fn test_fopen_https_cafile_custom_bundle() {
    let out = compile_and_run(
        r#"<?php
stream_context_set_option(stream_context_get_default(), "ssl", "cafile", "/etc/ssl/cert.pem");
$f = fopen("https://example.com/", "r");
echo substr(stream_get_contents($f), 0, 15);
fclose($f);
"#,
    );
    assert_eq!(out, "<!doctype html>");
}

/// End-to-end smoke against a real HTTPS host with `ssl.verify_peer = false`.
/// example.com obviously has a valid cert, so this just exercises the
/// dispatcher: with verify_peer disabled the runtime must pick the insecure
/// connect path and still return a usable body. `#[ignore]` because it
/// requires outbound network access.
#[test]
#[ignore]
fn test_fopen_https_real_example_com_with_verify_peer_disabled() {
    let out = compile_and_run(
        r#"<?php
stream_context_set_option(stream_context_get_default(), "ssl", "verify_peer", "0");
$f = fopen("https://example.com/", "r");
$body = stream_get_contents($f);
fclose($f);
echo substr($body, 0, 15);
"#,
    );
    assert_eq!(out, "<!doctype html>");
}

/// End-to-end smoke against a real HTTPS host. The test is `#[ignore]`d
/// because it needs outbound network access, just like the rustls-level test
/// in `crates/elephc-tls`; run with `cargo test -- --ignored` to exercise it.
#[test]
#[ignore]
fn test_fopen_https_real_example_com() {
    let out = compile_and_run(
        r#"<?php
$f = fopen("https://example.com/", "r");
$body = stream_get_contents($f);
fclose($f);
echo substr($body, 0, 15);
"#,
    );
    assert_eq!(out, "<!doctype html>");
}

/// End-to-end smoke for `file_get_contents("https://...")` against a real
/// HTTPS host. Ignored because it needs outbound network access and a currently
/// trusted public certificate chain.
#[test]
#[ignore]
fn test_file_get_contents_https_real_example_com() {
    let out = compile_and_run(
        r#"<?php
$body = file_get_contents("https://example.com/");
echo substr($body, 0, 15);
"#,
    );
    assert_eq!(out, "<!doctype html>");
}

/// End-to-end smoke for dynamic `file_get_contents($url)` over HTTPS. Ignored
/// for the same outbound-network reason as the fopen HTTPS smoke tests.
#[test]
#[ignore]
fn test_file_get_contents_dynamic_https_real_example_com() {
    let out = compile_and_run(
        r#"<?php
$url = "https://example.com/";
$body = file_get_contents($url);
echo substr($body, 0, 15);
"#,
    );
    assert_eq!(out, "<!doctype html>");
}

/// End-to-end real-TLS handshake through `stream_socket_enable_crypto`: open a
/// plain TCP socket to a real HTTPS host, promote it to TLS in place (SNI /
/// cert-name taken from the `ssl.peer_name` context), then exchange an encrypted
/// HTTP request/response over the upgraded fd. Proves the rustls
/// `elephc_tls_attach_fd` path and the fread/fwrite TLS routing actually work,
/// not just the return-shape mechanism the non-ignored tests pin. `#[ignore]`d
/// because it needs outbound network access; run with `cargo test -- --ignored`.
#[test]
#[ignore]
fn test_stream_socket_enable_crypto_real_tls_handshake() {
    let out = compile_and_run(
        r#"<?php
stream_context_create(["ssl" => ["peer_name" => "example.com"]]);
$fp = stream_socket_client("tcp://example.com:443");
$ok = stream_socket_enable_crypto($fp, true, STREAM_CRYPTO_METHOD_TLS_CLIENT);
fwrite($fp, "GET / HTTP/1.0\r\nHost: example.com\r\nConnection: close\r\n\r\n");
$status = substr(fread($fp, 64), 0, 12);
fclose($fp);
echo ($ok ? "1" : "0") . "|" . $status;
"#,
    );
    assert_eq!(out, "1|HTTP/1.1 200");
}

/// End-to-end real-TLS teardown through `stream_socket_enable_crypto(false)`.
/// It upgrades a TCP socket to TLS, proves encrypted I/O works, then disables
/// crypto and closes the descriptor. Ignored because it needs outbound network.
#[test]
#[ignore]
fn test_stream_socket_enable_crypto_real_tls_disable_teardown() {
    let out = compile_and_run(
        r#"<?php
stream_context_create(["ssl" => ["peer_name" => "example.com"]]);
$fp = stream_socket_client("tcp://example.com:443");
$enabled = stream_socket_enable_crypto($fp, true, STREAM_CRYPTO_METHOD_TLS_CLIENT);
fwrite($fp, "GET / HTTP/1.0\r\nHost: example.com\r\nConnection: close\r\n\r\n");
$status = substr(fread($fp, 64), 0, 12);
$disabled = stream_socket_enable_crypto($fp, false);
fclose($fp);
echo ($enabled ? "1" : "0") . "|" . $status . "|" . ($disabled ? "1" : "0");
"#,
    );
    assert_eq!(out, "1|HTTP/1.1 200|1");
}

/// Minimal one-shot TCP server for the `fsockopen` codegen test. Binds the
/// port immediately, then serves one client on a thread by writing `content`
/// and closing the connection.
fn spawn_tcp_server(port: u16, content: &'static [u8]) -> std::thread::JoinHandle<()> {
    use std::io::Write;
    let listener =
        std::net::TcpListener::bind(("127.0.0.1", port)).expect("tcp test: bind port");
    std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("tcp test: accept");
        sock.write_all(content).unwrap();
        // Dropping the socket closes the connection so the client sees EOF.
    })
}

/// Minimal TCP server that writes two payload fragments with a pause between
/// them, forcing clients that request more bytes than the first fragment to
/// observe a short read before the rest of the payload arrives.
fn spawn_chunked_tcp_server(
    port: u16,
    first: &'static [u8],
    second: &'static [u8],
) -> std::thread::JoinHandle<()> {
    use std::io::Write;
    let listener =
        std::net::TcpListener::bind(("127.0.0.1", port)).expect("tcp test: bind port");
    std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("tcp test: accept");
        sock.write_all(first).unwrap();
        sock.flush().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(150));
        sock.write_all(second).unwrap();
    })
}

/// Verifies finite `stream_get_contents()` loops across short socket reads
/// until the requested length is filled, then leaves the remaining socket bytes
/// available for the next read.
#[test]
fn test_stream_get_contents_bounded_socket_read_fills_length() {
    let _server = spawn_chunked_tcp_server(54989, b"ab", b"cdefghi");
    let out = compile_and_run(
        r#"<?php
$s = stream_socket_client("tcp://127.0.0.1:54989");
echo stream_get_contents($s, 5);
echo "|" . stream_get_contents($s);
fclose($s);
"#,
    );
    assert_eq!(out, "abcde|fghi");
}

/// Verifies compiled PHP output for fsockopen connects and reads.
#[test]
fn test_fsockopen_connects_and_reads() {
    // fsockopen() connects a TCP socket; on success the error outputs are
    // cleared and the connected stream is readable.
    let _server = spawn_tcp_server(54990, b"data over fsockopen");
    let out = compile_and_run(
        r#"<?php
$errno = -1;
$errstr = "unset";
$s = fsockopen("127.0.0.1", 54990, $errno, $errstr);
echo ($s === false) ? "FAIL" : "ok";
echo "|errno=" . $errno;
echo "|errstr=[" . $errstr . "]";
echo "|" . stream_get_contents($s);
fclose($s);
"#,
    );
    assert_eq!(out, "ok|errno=0|errstr=[]|data over fsockopen");
}

/// Verifies compiled PHP output for fsockopen refused sets error.
#[test]
fn test_fsockopen_refused_sets_error() {
    // A refused connection returns false and fills the by-reference error
    // outputs; the error code is non-zero and the message is set.
    let out = compile_and_run(
        r#"<?php
$errno = 0;
$errstr = "";
$s = fsockopen("127.0.0.1", 54991, $errno, $errstr);
echo ($s === false) ? "false" : "resource";
echo "|" . ($errno !== 0 ? "errno-set" : "errno-zero");
echo "|" . $errstr;
"#,
    );
    assert_eq!(out, "false|errno-set|Connection refused");
}

/// Verifies compiled PHP output for pfsockopen connects and reads.
#[test]
fn test_pfsockopen_connects_and_reads() {
    // pfsockopen() is an alias of fsockopen() — persistence is meaningless in a
    // standalone compiled binary, so it connects, reads, and clears the
    // by-reference error outputs identically to fsockopen().
    let _server = spawn_tcp_server(54992, b"data over pfsockopen");
    let out = compile_and_run(
        r#"<?php
$errno = -1;
$errstr = "unset";
$s = pfsockopen("127.0.0.1", 54992, $errno, $errstr);
echo ($s === false) ? "FAIL" : "ok";
echo "|errno=" . $errno;
echo "|errstr=[" . $errstr . "]";
echo "|" . stream_get_contents($s);
fclose($s);
"#,
    );
    assert_eq!(out, "ok|errno=0|errstr=[]|data over pfsockopen");
}

/// Verifies compiled PHP output for stream wrapper register records class.
#[test]
fn test_stream_wrapper_register_records_class() {
    // stream_wrapper_register() stores the user wrapper registration. v1
    // accepts up to 16 entries and returns true; the wrapper class is not
    // yet invoked by fopen.
    let out = compile_and_run(
        r#"<?php
class CustomWrapper {}
echo stream_wrapper_register("custom", "CustomWrapper") ? "true" : "false";
echo "|";
echo stream_wrapper_register("alt", "CustomWrapper", 0) ? "true" : "false";
"#,
    );
    assert_eq!(out, "true|true");
}

/// Verifies a registration keeps its own copy of the scheme and class name.
///
/// The registry stored the caller's pointers verbatim, and a registration outlives the call:
/// reassigning the variable afterwards rewrote what had been registered. Measured before the
/// fix as `aa=0 bb=1 zz=1` where reference PHP answers `aa=1 bb=1 zz=0` — the first scheme
/// became unroutable and `zz://`, never registered by anyone, dispatched into the wrapper.
/// Every existing test passed a literal, which lives in rodata and never moves, so the whole
/// suite pinned the one case that could not fail.
#[test]
fn test_wrapper_registration_owns_its_scheme_after_the_caller_reassigns_it() {
    let out = compile_and_run(
        r#"<?php
class W {
    public function url_stat(string $path, int $flags) {
        return ['dev'=>0,'ino'=>0,'mode'=>33188,'nlink'=>1,'uid'=>0,'gid'=>0,
                'rdev'=>0,'size'=>7,'atime'=>0,'mtime'=>0,'ctime'=>0,
                'blksize'=>4096,'blocks'=>1];
    }
}
$s = "aa";
stream_wrapper_register($s, "W");
$s = "bb";
stream_wrapper_register($s, "W");
$s = "zz";
echo file_exists("aa://p") ? 1 : 0;
echo file_exists("bb://p") ? 1 : 0;
echo file_exists("zz://p") ? 1 : 0;
"#,
    );
    assert_eq!(out, "110");
}

/// Verifies which schemes `stream_wrapper_register()` accepts, and which ever dispatch.
///
/// Two separate rules, both read off reference PHP rather than inferred. Registration
/// refuses a protocol holding anything outside `[A-Za-z0-9+.-]`, and refuses one that is
/// already registered. Dispatch additionally ignores a ONE-LETTER scheme — PHP's
/// `php_stream_locate_url_wrapper` requires `n > 1`, because `f:` is a Windows drive
/// letter — so `f` registers successfully and still never routes anywhere.
///
/// Before this, every one of these was accepted: `x_y` and `x y` registered, a protocol
/// could be registered twice, and `f://` reached the wrapper.
#[test]
fn test_wrapper_scheme_acceptance_matches_php() {
    let out = compile_and_run_capture(
        r#"<?php
class W {
    public function url_stat(string $path, int $flags) {
        return ['dev'=>0,'ino'=>0,'mode'=>33188,'nlink'=>1,'uid'=>0,'gid'=>0,
                'rdev'=>0,'size'=>7,'atime'=>0,'mtime'=>0,'ctime'=>0,
                'blksize'=>4096,'blocks'=>1];
    }
}
foreach (["f", "fo", "x+y", "x-y", "x.y", "x_y", "x y"] as $scheme) {
    echo @stream_wrapper_register($scheme, "W") ? "1" : "0";
    echo @file_exists("$scheme://p") ? "1" : "0";
    echo " ";
}
echo "|", @stream_wrapper_register("fo", "W") ? "1" : "0";
"#,
    );
    // f registers but never dispatches; fo/x+y/x-y/x.y do both; x_y and x y do neither;
    // re-registering fo is refused.
    assert_eq!(out.stdout, "10 11 11 11 11 00 00 |0");
}

/// Verifies the minimum scheme length reaches EVERY dispatch path, not just one.
///
/// The rule is enforced by starting each wrapper-dispatch scan at index 2, and there are twelve
/// such scans across `fopen`, `url_stat`, the directory helpers, and the path-op family. A test
/// that only exercised `file_exists()` would pass with eleven of them still starting at zero,
/// so this drives one builtin per scan and pins both answers: a one-letter scheme reaches
/// nothing, a two-letter one reaches everything. Both rows are reference PHP's own output.
#[test]
fn test_minimum_scheme_length_applies_to_every_dispatch_path() {
    let out = compile_and_run_capture(
        r#"<?php
class W {
    public $context;
    public function stream_open($path, $mode, $options, &$opened): bool { return true; }
    public function stream_read($count): string { return "DATA"; }
    public function stream_eof(): bool { return true; }
    public function stream_close(): void {}
    public function url_stat($path, $flags) { return ['dev'=>0,'ino'=>0,'mode'=>33188,'nlink'=>1,
        'uid'=>0,'gid'=>0,'rdev'=>0,'size'=>99,'atime'=>0,'mtime'=>0,'ctime'=>0,
        'blksize'=>4096,'blocks'=>1]; }
    public function dir_opendir($path, $options): bool { return true; }
    public function dir_readdir() { return false; }
    public function dir_closedir(): void {}
    public function unlink($path): bool { return true; }
    public function mkdir($path, $mode, $options): bool { return true; }
    public function rmdir($path, $options): bool { return true; }
    public function rename($from, $to): bool { return true; }
}
stream_wrapper_register("q", "W");
stream_wrapper_register("qq", "W");
foreach (["q", "qq"] as $s) {
    echo @fopen("$s://x", "r") === false ? 0 : 1;
    echo @filesize("$s://x") === 99 ? 1 : 0;
    echo @opendir("$s://d") === false ? 0 : 1;
    echo @unlink("$s://a") ? 1 : 0;
    echo @mkdir("$s://d") ? 1 : 0;
    echo @rmdir("$s://d") ? 1 : 0;
    echo @rename("$s://a", "$s://b") ? 1 : 0;
    echo "|";
}
"#,
    );
    assert_eq!(out.stdout, "0000000|1111111|");
}

/// Verifies `stream_open`, `dir_opendir` and the path ops unbox an undeclared boolean result.
///
/// A boxed `false` is a NON-NULL pointer, so a helper that reads the result register raw turns
/// every refusal into a success. When these slots were wired in I could not build a wrapper
/// whose body made them infer `Mixed`, and said so rather than claim a fix I had not shown:
/// `return false;` infers `bool`, and returning an INITIALISED property infers that property's
/// type. The shape that does it is a property with NO initialiser assigned two different types,
/// which is what widens it — the same thing that made `stream_tell()` return a pointer.
///
/// Removing those slots from the boxed-result mask flips all six answers from 0 to 1.
#[test]
fn test_undeclared_boolean_refusals_are_unboxed_on_every_wrapper_path() {
    let out = compile_and_run_capture(
        r#"<?php
class Deny {
    public $context;
    private $state;
    public function seed(int $n) { $this->state = $n > 0 ? "no" : false; }
    public function stream_open($path, $mode, $options, &$opened) { $this->seed(0); return $this->state; }
    public function dir_opendir($path, $options) { $this->seed(0); return $this->state; }
    public function unlink($path) { $this->seed(0); return $this->state; }
    public function mkdir($path, $mode, $options) { $this->seed(0); return $this->state; }
    public function rmdir($path, $options) { $this->seed(0); return $this->state; }
    public function rename($from, $to) { $this->seed(0); return $this->state; }
}
stream_wrapper_register("wd", "Deny");
echo @fopen("wd://x", "r") === false ? 0 : 1;
echo @opendir("wd://d") === false ? 0 : 1;
echo @unlink("wd://a") ? 1 : 0;
echo @mkdir("wd://d") ? 1 : 0;
echo @rmdir("wd://d") ? 1 : 0;
echo @rename("wd://a", "wd://b") ? 1 : 0;
"#,
    );
    assert_eq!(out.stdout, "000000");
}

/// Verifies compiled PHP output for stream wrapper unregister round trip.
#[test]
fn test_stream_wrapper_unregister_round_trip() {
    // unregister removes a previously-registered protocol, then a fresh
    // register of the same protocol succeeds; unregistering an unknown
    // protocol returns false.
    let out = compile_and_run(
        r#"<?php
class W {}
stream_wrapper_register("foo", "W");
echo stream_wrapper_unregister("foo") ? "true" : "false";
echo "|";
echo stream_wrapper_unregister("foo") ? "true" : "false";
echo "|";
echo stream_wrapper_register("foo", "W") ? "true" : "false";
"#,
    );
    assert_eq!(out, "true|false|true");
}

/// Verifies compiled PHP output for stream wrapper restore always true.
#[test]
fn test_stream_wrapper_restore_always_true() {
    // v1 cannot unregister built-in wrappers, so stream_wrapper_restore()
    // is effectively a no-op that reports success.
    let out = compile_and_run(
        r#"<?php echo stream_wrapper_restore("file") ? "true" : "false";"#,
    );
    assert_eq!(out, "true");
}

/// Verifies compiled PHP output for stream socket enable crypto reads peer name from context.
#[test]
fn test_stream_socket_enable_crypto_reads_peer_name_from_context() {
    // Phase 11 B3 follow-up: enable_crypto navigates
    // _stream_context_options["ssl"]["peer_name"] for the SNI hint via
    // __rt_get_ssl_peer_name. We can't reach a real TLS server in tests
    // (the rustls handshake needs a live remote), so the contract pinned
    // here is "this code path doesn't crash and still returns a bool" —
    // exercising the helper's two nested hash_get's plus its hit branch
    // (peer_name is in context). Also asserts the options round-trip
    // through stream_context_get_options.
    let out = compile_and_run(
        r#"<?php
$ctx = stream_context_create(["ssl" => ["peer_name" => "example.com"]]);
$m = fopen("php://memory", "r+");
$r = stream_socket_enable_crypto($m, true);
echo is_bool($r) ? "bool|" : "non-bool|";
echo count(stream_context_get_options($ctx));
fclose($m);
"#,
    );
    assert_eq!(out, "bool|1");
}

/// Verifies compiled PHP output for stream socket enable crypto returns bool.
#[test]
fn test_stream_socket_enable_crypto_returns_bool() {
    // Phase 11 B3: stream_socket_enable_crypto invokes elephc_tls_attach_fd
    // on the fd. The rustls ClientConnection::new completes synchronously
    // (no I/O yet), so attach reports success even on degenerate fds like
    // php://memory; the failure surfaces on the first fread/fwrite when the
    // handshake actually runs. The shape of the return is the contract this
    // test pins — production code should also verify by attempting a read.
    let out = compile_and_run(
        r#"<?php
$m = fopen("php://memory", "r+");
$r = stream_socket_enable_crypto($m, true);
echo is_bool($r) ? "bool" : "non-bool";
fclose($m);
"#,
    );
    assert_eq!(out, "bool");
}

/// `stream_socket_enable_crypto($s, false)` unwinds a live TLS session: the
/// disable path reloads the fd and runs the shared `emit_tls_session_teardown`,
/// which (because the prior enable installed a non-zero `_tls_sessions[fd]`
/// handle) calls `_elephc_tls_close_fn` to send `close_notify` and zeroes the
/// slot, then reports `true`. The contract pinned here is that the enable→disable
/// sequence runs the real teardown branch without crashing and returns a `bool`
/// `true`; a plain-stream read-back is intentionally not asserted because the
/// `close_notify` record pollutes a degenerate `php://memory` backing buffer.
#[test]
fn test_stream_socket_enable_crypto_disable_tears_down_session() {
    let out = compile_and_run(
        r#"<?php
$m = fopen("php://memory", "r+");
$a = stream_socket_enable_crypto($m, true);
$b = stream_socket_enable_crypto($m, false);
echo (is_bool($a) && is_bool($b) && $b === true) ? "ok" : "bad";
fclose($m);
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies that the shared signature accepts the fourth named `session_stream` arg.
#[test]
fn test_stream_socket_enable_crypto_accepts_named_session_stream() {
    let out = compile_and_run(
        r#"<?php
function session_arg($stream) {
    echo "S";
    return $stream;
}
$m = fopen("php://memory", "r+");
$r = stream_socket_enable_crypto(stream: $m, enable: false, session_stream: session_arg($m));
echo $r ? "T" : "F";
fclose($m);
"#,
    );
    assert_eq!(out, "ST");
}

/// `ssl.local_cert` + `ssl.local_pk` select the mutual-TLS (client-certificate)
/// attach variant. A bogus cert/key path fails the client-auth config load
/// before any network I/O, so enable_crypto returns `false` — unlike the plain
/// server-auth attach, which reports `true` synchronously (see
/// `test_stream_socket_enable_crypto_returns_bool`). This pins that the
/// client-cert path is selected from the context and fails gracefully. A
/// successful client-cert handshake needs a client-auth-requiring server, so it
/// is covered by the `elephc-tls` crate unit tests instead.
#[test]
fn test_stream_socket_enable_crypto_client_cert_bad_path_fails() {
    let out = compile_and_run(
        r#"<?php
$ctx = stream_context_create(['ssl' => ['local_cert' => '/nonexistent/elephc-cc.pem', 'local_pk' => '/nonexistent/elephc-cc-key.pem']]);
$m = fopen("php://memory", "r+");
$r = stream_socket_enable_crypto($m, true);
echo $r === false ? "no" : "yes";
fclose($m);
"#,
    );
    assert_eq!(out, "no");
}

/// Verifies compiled PHP output for stream context create returns resource.
#[test]
fn test_stream_context_create_returns_resource() {
    // The first ternary introduces a join before the default context is tested.
    // Integer storage must preserve the context's logical resource type there.
    let source = r#"<?php
$c = stream_context_create(["http" => ["method" => "POST"]]);
$d = stream_context_get_default();
echo is_resource($c) ? "ok" : "FAIL";
echo "|";
echo is_resource($d) ? "ok" : "FAIL";
echo "|";
echo stream_context_set_option($c, "http", "method", "GET") ? "set-ok" : "FAIL";
"#;
    for out in [compile_and_run(source), without_ir_opt(|| compile_and_run(source))] {
        assert_eq!(out, "ok|ok|set-ok");
    }
}

/// Verifies compiled PHP output for stream context get options returns array.
#[test]
fn test_stream_context_get_options_returns_array() {
    // stream_context_get_options now returns the hash that was passed to
    // stream_context_create (Phase 11 B2 — single global context slot in v1).
    // stream_context_get_params is still an empty-array stub.
    let out = compile_and_run(
        r#"<?php
$c = stream_context_create(["http" => ["method" => "POST"]]);
echo gettype(stream_context_get_options($c));
echo "|" . count(stream_context_get_options($c));
echo "|";
echo gettype(stream_context_get_params($c));
"#,
    );
    assert_eq!(out, "array|1|array");
}

/// Verifies compiled PHP output for fopen accepts 4 arg form with context.
#[test]
fn test_fopen_accepts_4_arg_form_with_context() {
    // Phase 11 B2: fopen($file, $mode, $use_include_path, $context) compiles
    // and runs. The 3rd and 4th args are evaluated for their side effects
    // (so e.g. dynamic-context PHP code typechecks) but the open path still
    // uses the global _stream_context_options slot for any consumer logic.
    let out = compile_and_run(
        r#"<?php
$ctx = stream_context_create(["http" => ["method" => "GET"]]);
$m = fopen("php://memory", "r+", false, $ctx);
echo is_resource($m) ? "ok" : "fail";
fclose($m);
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies that fopen() exposes its optional PHP parameter names to call planning.
#[test]
fn test_fopen_accepts_named_optional_args() {
    let out = compile_and_run(
        r#"<?php
$ctx = stream_context_create(["http" => ["method" => "GET"]]);
$m = fopen(filename: "php://memory", mode: "r+", use_include_path: false, context: $ctx);
echo is_resource($m) ? "ok" : "fail";
fclose($m);
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies that literal fopen wrappers evaluate ignored optional args before opening.
#[test]
fn test_fopen_literal_wrapper_evaluates_optional_args_in_source_order() {
    let out = compile_and_run(
        r#"<?php
function mode_arg(): string { echo "M"; return "r+"; }
function use_include_path_arg(): bool { echo "U"; return false; }
function context_arg($ctx) { echo "C"; return $ctx; }
$ctx = stream_context_create();
$m = fopen("php://memory", mode_arg(), use_include_path_arg(), context_arg($ctx));
echo is_resource($m) ? "R" : "F";
fclose($m);
"#,
    );
    assert_eq!(out, "MUCR");
}

/// Verifies that non-literal fopen paths evaluate optional args before the open side effect.
#[test]
fn test_fopen_dynamic_path_evaluates_optional_args_before_open() {
    let out = compile_and_run(
        r#"<?php
function create_before_open(string $path): bool {
    echo "O";
    file_put_contents($path, "x");
    return false;
}
$path = tempnam(sys_get_temp_dir(), "elephc_fopen_order_");
unlink($path);
$f = fopen($path, "r", create_before_open($path));
echo is_resource($f) ? "R" : "F";
if ($f !== false) { fclose($f); }
unlink($path);
"#,
    );
    assert_eq!(out, "OR");
}

/// Verifies compiled PHP output for stream context set option four arg per option updates.
#[test]
fn test_stream_context_set_option_four_arg_per_option_updates() {
    // Phase 11 B2: the 4-arg form
    // stream_context_set_option(ctx, wrapper, opt, val) mutates the
    // persisted options[wrapper][opt] = val structure. Multiple calls
    // for the same wrapper accumulate options on the same sub-hash;
    // distinct wrappers grow the top-level hash.
    let out = compile_and_run(
        r#"<?php
$ctx = stream_context_create();
stream_context_set_option($ctx, "http", "method", "POST");
stream_context_set_option($ctx, "http", "header", "X-Trace: 1");
stream_context_set_option($ctx, "ssl", "peer_name", "example.com");
$opts = stream_context_get_options($ctx);
$out = "wrappers:" . count($opts);
foreach ($opts as $w => $sub) {
    $out .= "|" . $w . ":" . count($sub);
}
echo $out;
"#,
    );
    assert_eq!(out, "wrappers:2|http:2|ssl:1");
}

/// Verifies compiled PHP output for TLS cipher/security-level options accepted as no-ops.
#[test]
fn test_stream_context_ssl_cipher_options_are_accepted_noops() {
    let out = compile_and_run(
        r#"<?php
$ctx = stream_context_create();
$a = stream_context_set_option($ctx, "ssl", "ciphers", "DEFAULT@SECLEVEL=1");
$b = stream_context_set_option($ctx, "ssl", "security_level", "1");
$count = 0;
foreach (stream_context_get_options($ctx) as $wrapper => $sub) {
    if ($wrapper === "ssl") {
        $count = count($sub);
    }
}
echo ($a && $b ? "ok" : "FAIL") . "|" . $count;
"#,
    );
    assert_eq!(out, "ok|2");
}

/// Verifies compiled PHP output for stream context set option two arg replaces options.
#[test]
fn test_stream_context_set_option_two_arg_replaces_options() {
    // Phase 11 B2: the 2-arg form
    // stream_context_set_option(ctx, options_array) overwrites the
    // global persisted options hash, so a subsequent get_options sees
    // the new wrapper set.
    let out = compile_and_run(
        r#"<?php
$ctx = stream_context_create(["http" => ["method" => "POST"]]);
echo count(stream_context_get_options($ctx)) . "|";
stream_context_set_option($ctx, ["ssl" => ["verify_peer" => false], "http" => ["method" => "GET"]]);
echo count(stream_context_get_options($ctx));
"#,
    );
    assert_eq!(out, "1|2");
}

/// Verifies compiled PHP output for stream context get options empty when no create.
#[test]
fn test_stream_context_get_options_empty_when_no_create() {
    // Before any stream_context_create, the persisted-options slot is
    // null; stream_context_get_options falls back to an empty hash.
    let out = compile_and_run(
        r#"<?php
$d = stream_context_get_default();
echo count(stream_context_get_options($d));
"#,
    );
    assert_eq!(out, "0");
}

/// Verifies compiled PHP output for stream set buffer stubs.
#[test]
fn test_stream_set_buffer_stubs() {
    // stream_set_chunk_size returns the previous chunk size (8192 default on the
    // first call); the read/write buffer setters return 0 ("success" — elephc
    // streams are unbuffered, so the size has no effect).
    let out = compile_and_run(
        r#"<?php
$m = fopen("php://memory", "r+");
echo stream_set_chunk_size($m, 4096);
echo "|";
echo stream_set_read_buffer($m, 0);
echo "|";
echo stream_set_write_buffer($m, 0);
fclose($m);
"#,
    );
    assert_eq!(out, "8192|0|0");
}

/// `stream_set_chunk_size` returns the PREVIOUS per-fd chunk size (PHP's
/// observable contract): the first call reports the 8192 default, and each
/// subsequent call reports the value set by the previous call.
#[test]
fn test_stream_set_chunk_size_returns_previous() {
    let out = compile_and_run(
        r#"<?php
$m = fopen("php://memory", "r+");
echo stream_set_chunk_size($m, 4096);
echo "|";
echo stream_set_chunk_size($m, 2048);
echo "|";
echo stream_set_chunk_size($m, 1024);
fclose($m);
"#,
    );
    assert_eq!(out, "8192|4096|2048");
}

/// Verifies compiled PHP output for user stream filter write transforms payload.
#[test]
fn test_user_stream_filter_write_transforms_payload() {
    // Phase 10 tier 3: a user-registered filter class attached in write
    // direction transforms fwrite payloads. The filter's filter() method
    // receives the raw bytes and returns the bytes that actually hit the
    // underlying stream — so reading them back yields the transformed
    // payload.
    let out = compile_and_run(
        r#"<?php
class UpperFilter {
    public function filter(string $data): string {
        return strtoupper($data);
    }
}
stream_filter_register("user.upper", "UpperFilter");
$f = fopen("php://memory", "r+");
stream_filter_append($f, "user.upper", STREAM_FILTER_WRITE);
fwrite($f, "hello world");
rewind($f);
echo fread($f, 64);
"#,
    );
    assert_eq!(out, "HELLO WORLD");
}

/// Verifies compiled PHP output for user stream filter registered class is case insensitive.
#[test]
fn test_user_stream_filter_registered_class_is_case_insensitive() {
    let out = compile_and_run(
        r#"<?php
class CaseFilter {
    public function filter(string $data): string {
        return strtoupper($data);
    }
}
stream_filter_register("case.upper", "casefilter");
$f = fopen("php://memory", "r+");
stream_filter_append($f, "case.upper", STREAM_FILTER_WRITE);
fwrite($f, "hello");
rewind($f);
echo fread($f, 64);
"#,
    );
    assert_eq!(out, "HELLO");
}

/// Verifies compiled PHP output for user stream filter read transforms payload.
#[test]
fn test_user_stream_filter_read_transforms_payload() {
    // Phase 10 tier 3: a user-registered filter class attached in read
    // direction transforms bytes returned by fread. The raw on-stream
    // bytes are unchanged; only the read path sees the filtered result.
    let out = compile_and_run(
        r#"<?php
class LowerFilter {
    public function filter(string $data): string {
        return strtolower($data);
    }
}
stream_filter_register("user.lower", "LowerFilter");
$f = fopen("php://memory", "r+");
fwrite($f, "HELLO WORLD");
rewind($f);
stream_filter_append($f, "user.lower", STREAM_FILTER_READ);
echo fread($f, 64);
"#,
    );
    assert_eq!(out, "hello world");
}

/// Keeps a large read filter's input live while another filter reenters fread().
#[test]
fn test_user_stream_filter_large_nested_read_preserves_input() {
    let out = compile_and_run(
        r#"<?php
class NestedReadFilter {
    public function filter(string $data): string {
        return strtoupper($data);
    }
}
class LargeReadFilter {
    public function filter(string $data): string {
        global $nestedFilterStream;
        $inner = fread($nestedFilterStream, 8);
        return substr($data, 0, 3) . ':' . $inner . ':' . strlen($data) . ':' . substr($data, -3);
    }
}
stream_filter_register("nested.read", "NestedReadFilter");
stream_filter_register("large.read", "LargeReadFilter");
$nestedFilterStream = fopen("php://memory", "r+");
fwrite($nestedFilterStream, "inner");
rewind($nestedFilterStream);
stream_filter_append($nestedFilterStream, "nested.read", STREAM_FILTER_READ);
$large = fopen("php://memory", "r+");
fwrite($large, "beg" . str_repeat("a", 70000) . "end");
rewind($large);
// Deliver the whole input in one callback, beyond the 64 KiB scratch buffer.
stream_set_chunk_size($large, 80000);
stream_filter_append($large, "large.read", STREAM_FILTER_READ);
echo fread($large, 80000);
fclose($large);
fclose($nestedFilterStream);
"#,
    );
    assert_eq!(out, "beg:INNER:70006:end");
}

/// A caught filter exception releases each stabilized read buffer under the same heap limit.
#[test]
fn test_user_stream_filter_large_nested_read_releases_input_on_throw() {
    let out = compile_and_run_with_heap_size(
        r#"<?php
class ThrowingReadFilter {
    public function filter(string $data): string {
        throw new RuntimeException("filter " . strlen($data));
    }
}
stream_filter_register("throws.read", "ThrowingReadFilter");
$file = fopen("php://memory", "r+");
fwrite($file, str_repeat("X", 70000));
// Exercise the large allocation on every throw even with chunked read-ahead.
stream_set_chunk_size($file, 80000);
stream_filter_append($file, "throws.read", STREAM_FILTER_READ);
for ($index = 0; $index < 16; $index++) {
    rewind($file);
    try {
        fread($file, 80000);
    } catch (RuntimeException $error) {
        echo $error->getMessage(), "\n";
        unset($error);
    }
}
fclose($file);
"#,
        512 * 1024,
    );
    assert_eq!(out.trim_end().lines().collect::<Vec<_>>(), vec!["filter 70000"; 16]);
}

/// Verifies compiled PHP output for user stream filter params exposed on `$this`.
#[test]
fn test_user_stream_filter_params_are_exposed_on_this() {
    let out = compile_and_run(
        r#"<?php
class ParamFilter extends php_user_filter {
    public function onCreate(): bool {
        echo $this->params["prefix"];
        return true;
    }

    public function filter(string $data): string {
        return $data . $this->params["suffix"];
    }
}
stream_filter_register("user.params", "ParamFilter");
$f = fopen("php://memory", "r+");
stream_filter_append($f, "user.params", STREAM_FILTER_WRITE, ["prefix" => "<", "suffix" => ">"]);
fwrite($f, "hello");
rewind($f);
echo "|" . fread($f, 64);
"#,
    );
    assert_eq!(out, "<|hello>");
}

/// Verifies compiled PHP output for user stream filter unknown name returns false.
#[test]
fn test_user_stream_filter_unknown_name_returns_false() {
    // stream_filter_append on an unknown user-filter name resolves the
    // ID to 0 through the registry scan; the helper short-circuits and
    // the builtin emitter boxes PHP false. No state mutation happens.
    let out = compile_and_run(
        r#"<?php
$f = fopen("php://memory", "r+");
$r = stream_filter_append($f, "this.does.not.exist");
echo $r === false ? "false" : "open";
"#,
    );
    assert_eq!(out, "false");
}

/// Verifies compiled PHP output for stream filter user onclose fires on remove.
#[test]
fn test_stream_filter_user_onclose_fires_on_remove() {
    // Phase 11 B4 (partial): stream_filter_remove() now shares the same
    // onClose-then-clear teardown as fclose(). Removing a filter that
    // declared onClose fires the hook before subsequent fwrites bypass
    // the (now-detached) filter.
    let out = compile_and_run(
        r#"<?php
class TraceFilter {
    public function filter(string $data): string {
        return strtoupper($data);
    }
    public function onClose(): void {
        echo "|closed";
    }
}
stream_filter_register("trace.upper", "TraceFilter");
$m = fopen("php://memory", "r+");
$f = stream_filter_append($m, "trace.upper", STREAM_FILTER_WRITE);
fwrite($m, "a");
stream_filter_remove($f);
fwrite($m, "b");
rewind($m);
echo stream_get_contents($m);
fclose($m);
"#,
    );
    // Filtered "a" → "A", then onClose fires before the second write
    // bypasses the filter, so the final memory holds "Ab" and the
    // closed-marker lands between them in the output.
    assert_eq!(out, "|closedAb");
}

/// Verifies compiled PHP output for stream bucket new returns object with data and datalen.
#[test]
fn test_stream_bucket_new_returns_object_with_data_and_datalen() {
    // Phase 11 B4 (API-surface delivery): stream_bucket_new($stream, $data)
    // returns a real PHP object (stdClass-backed) with public `data` and
    // `datalen` properties, matching PHP's documented bucket shape. The
    // bucket is decoupled from the filter dispatch — it's a stand-alone
    // primitive that filter() implementations using the PHP-standard
    // 4-arg signature can call (the dispatch refactor itself is the
    // separate increment).
    let out = compile_and_run(
        r#"<?php
$m = fopen("php://memory", "r+");
$b = stream_bucket_new($m, "hello world");
echo gettype($b) . "|" . $b->data . "|" . $b->datalen;
fclose($m);
"#,
    );
    assert_eq!(out, "object|hello world|11");
}

/// Verifies compiled PHP output for stream bucket make writeable returns null for empty brigade.
#[test]
fn test_stream_bucket_make_writeable_returns_null_for_empty_brigade() {
    // Phase 11 B4: stream_bucket_make_writeable on an empty brigade
    // returns null per PHP's documented behaviour. v1 always returns
    // null since the filter dispatch hasn't been wired to seed brigade
    // state yet.
    let out = compile_and_run(
        r#"<?php
$brigade = new stdClass();
$b = stream_bucket_make_writeable($brigade);
echo is_null($b) ? "null" : "non-null";
"#,
    );
    assert_eq!(out, "null");
}

/// Verifies compiled PHP output for stream filter user oncreate refusal blocks attach.
#[test]
fn test_stream_filter_user_oncreate_refusal_blocks_attach() {
    // Phase 11 B4 (partial): if a user-filter class's onCreate() returns
    // false, the filter is refused and stream_filter_append returns false.
    // No filter is recorded against the fd, so subsequent fwrites pass
    // through unchanged.
    let out = compile_and_run(
        r#"<?php
class RefuseFilter {
    public function onCreate(): bool {
        return false;
    }
    public function filter(string $data): string {
        return "should not run";
    }
}
stream_filter_register("trace.refuse", "RefuseFilter");
$m = fopen("php://memory", "r+");
$r = stream_filter_append($m, "trace.refuse", STREAM_FILTER_WRITE);
echo "attach=" . ($r === false ? "false" : "ok") . "|";
fwrite($m, "hi");
rewind($m);
echo stream_get_contents($m);
fclose($m);
"#,
    );
    assert_eq!(out, "attach=false|hi");
}

/// Verifies compiled PHP output for stream filter user oncreate and onclose fire.
#[test]
fn test_stream_filter_user_oncreate_and_onclose_fire() {
    // Phase 11 B4 (partial): onCreate() runs at attach time (so its
    // side effect of pre-loading state is visible to the first filter()
    // call), and onClose() runs at fclose() time (so cleanup like a
    // final flush can happen). When the method is absent in the class,
    // the attach / close still works — only the implemented hooks
    // fire.
    let out = compile_and_run(
        r#"<?php
class CountingFilter {
    public string $prefix = "";
    public function onCreate(): bool {
        $this->prefix = ">>";
        return true;
    }
    public function filter(string $data): string {
        return $this->prefix . $data;
    }
    public function onClose(): void {
        echo "|closed";
    }
}
stream_filter_register("count.upper", "CountingFilter");
$m = fopen("php://memory", "r+");
stream_filter_append($m, "count.upper", STREAM_FILTER_WRITE);
fwrite($m, "x");
rewind($m);
echo stream_get_contents($m);
fclose($m);
"#,
    );
    assert_eq!(out, ">>x|closed");
}

/// Verifies compiled PHP output for stream filter register accepts registration.
#[test]
fn test_stream_filter_register_accepts_registration() {
    // v1 stub: stream_filter_register() accepts the registration and reports
    // true. The user-defined filter class is not yet invoked on read/write.
    let out = compile_and_run(
        r#"<?php
class CustomFilter {}
echo stream_filter_register("custom.filter", "CustomFilter") ? "true" : "false";
"#,
    );
    assert_eq!(out, "true");
}

/// Verifies a filter registration keeps its own copy of the name — the twin of the wrapper case.
///
/// `_user_filter_registry` stored the caller's pointer, so reassigning the variable rewrote the
/// registered name. Measured before the fix as both registrations resolving to the variable's
/// LAST value: `aa` and `bb` were unusable and `zz`, never registered, filtered.
#[test]
fn test_filter_registration_owns_its_name_after_the_caller_reassigns_it() {
    let out = compile_and_run(
        r#"<?php
class Up extends php_user_filter {
    public function filter($in, $out, &$consumed, bool $closing): int {
        while ($bucket = stream_bucket_make_writeable($in)) {
            $bucket->data = strtoupper($bucket->data);
            $consumed += $bucket->datalen;
            stream_bucket_append($out, $bucket);
        }
        return PSFS_PASS_ON;
    }
}
$n = "aa";
stream_filter_register($n, "Up");
$n = "bb";
stream_filter_register($n, "Up");
$n = "zz";
foreach (["aa", "bb", "zz"] as $name) {
    $f = fopen("php://memory", "w+");
    stream_filter_append($f, $name, STREAM_FILTER_WRITE);
    fwrite($f, "x");
    rewind($f);
    echo fread($f, 4);
    fclose($f);
}
"#,
    );
    assert_eq!(out, "XXx");
}

/// Verifies a wrapper whose scalar methods carry NO return type behaves like one that does.
///
/// A method with no declared return type has codegen representation `Mixed`, so it hands back
/// a boxed cell where the helper reads a raw integer or boolean — and leaving the return type
/// off is how ordinary wrapper code is written, so the broken shape was the common one.
/// Measured before the fix: `ftell()` answered 4329450168, a pointer, where PHP answers 5.
///
/// The expectation is the output of the SAME wrapper with every return type declared, which is
/// the property that matters: the declaration must not change the answer. `ftell()` reporting
/// the wrapper's own position rather than PHP's write-advanced one is a separate, pre-existing
/// divergence — it shows identically in both forms, which is how it was told apart from this.
#[test]
fn test_undeclared_scalar_returns_behave_like_declared_ones() {
    let source = r#"<?php
class S {
    public $context;
    private $buf = "abcdefghij";
    private $pos = 0;
    public function stream_open($path, $mode, $options, &$opened): bool { $this->pos = 0; return true; }
    public function stream_read($count): string { $c = substr($this->buf, $this->pos, $count); $this->pos += strlen($c); return $c; }
    public function stream_write(string $data)RET_INT { $this->buf .= $data; return strlen($data); }
    public function stream_eof()RET_BOOL { return $this->pos >= strlen($this->buf); }
    public function stream_tell()RET_INT { return $this->pos; }
    public function stream_seek($offset, $whence)RET_BOOL { $this->pos = $offset; return true; }
    public function stream_flush()RET_BOOL { return true; }
    public function stream_lock($op)RET_BOOL { return true; }
    public function stream_truncate($size)RET_BOOL { $this->buf = substr($this->buf, 0, $size); return true; }
    public function stream_close() {}
}
stream_wrapper_register("slots", "S");
$f = fopen("slots://x", "r+");
echo "w", fwrite($f, "XY");
echo "s", fseek($f, 3);
echo "t", ftell($f);
echo "r", fread($f, 4);
echo "f", fflush($f) ? 1 : 0;
echo "l", flock($f, LOCK_EX) ? 1 : 0;
echo "u", ftruncate($f, 4) ? 1 : 0;
echo "e", feof($f) ? 1 : 0;
fclose($f);
"#;
    let declared = compile_and_run(&source.replace("RET_INT", ": int").replace("RET_BOOL", ": bool"));
    let undeclared = compile_and_run(&source.replace("RET_INT", "").replace("RET_BOOL", ""));
    assert_eq!(
        undeclared, declared,
        "omitting the return type must not change what the wrapper reports"
    );
    assert_eq!(declared, "w2s0t3rdefgf1l1u1e1");
}

/// Verifies compiled PHP output for fopen silent fail for registered user wrapper.
#[test]
fn test_fopen_silent_fail_for_registered_user_wrapper() {
    // Phase 10 dispatch v1: __rt_fopen recognises paths whose scheme matches
    // a registered user wrapper. When the wrapper class does not implement
    // `stream_open`, the runtime fails silently (no "Failed to open stream"
    // warning) instead of attempting to open the literal path.
    let out = compile_and_run_capture(
        r#"<?php
class CustomWrapper {}
stream_wrapper_register("custom", "CustomWrapper");
$f = fopen("custom://anywhere", "r");
echo $f === false ? "false" : "open";
"#,
    );
    assert_eq!(out.stdout, "false");
    assert!(
        !out.stderr.contains("Failed to open"),
        "registered user wrapper should not produce the failed-to-open warning, got stderr: {:?}",
        out.stderr,
    );
}

/// Verifies compiled PHP output for fopen user wrapper stream open true returns resource.
#[test]
fn test_fopen_user_wrapper_stream_open_true_returns_resource() {
    // Phase 10 step 3: when the wrapper class implements `stream_open` and
    // returns true, fopen() returns a resource backed by a synthetic
    // descriptor stored in `_user_wrapper_handles`. The wrapper object
    // itself is retained for later fread/fwrite/fclose dispatch.
    let out = compile_and_run(
        r#"<?php
class MyW {
    public function stream_open($path, $mode, $options, &$opened): bool {
        return true;
    }
}
stream_wrapper_register("my", "MyW");
$f = fopen("my://anywhere", "r");
echo is_resource($f) ? "ok" : "fail";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies compiled PHP output for fopen user wrapper registered class is case insensitive.
#[test]
fn test_fopen_user_wrapper_registered_class_is_case_insensitive() {
    let out = compile_and_run(
        r#"<?php
class CaseWrapper {
    public function stream_open($path, $mode, $options, &$opened): bool {
        return true;
    }
}
stream_wrapper_register("casew", "casewrapper");
$f = fopen("casew://anywhere", "r");
echo is_resource($f) ? "ok" : "fail";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies compiled PHP output for fopen user wrapper round trip read write close.
#[test]
fn test_fopen_user_wrapper_round_trip_read_write_close() {
    // Phase 10 step 4: fread/fwrite/fclose dispatch into the wrapper class's
    // stream_read/stream_write/stream_close on a synthetic fd. The method
    // contracts are: stream_read returns string, stream_write returns int,
    // stream_close returns void, stream_eof returns bool.
    let out = compile_and_run(
        r#"<?php
class MyW {
    public function stream_open($p, $m, $o, &$op): bool { return true; }
    public function stream_read(int $count): string { return "hello"; }
    public function stream_write(string $data): int { return strlen($data); }
    public function stream_close(): void {}
    public function stream_eof(): bool { return false; }
}
stream_wrapper_register("my", "MyW");
$f = fopen("my://x", "r");
echo fread($f, 100);
echo "|";
echo fwrite($f, "abc");
echo "|";
echo feof($f) ? "1" : "0";
echo "|";
echo fclose($f) ? "1" : "0";
"#,
    );
    assert_eq!(out, "hello|3|0|1");
}

/// Verifies compiled PHP output for fopen user wrapper fputcsv routes through stream write.
#[test]
fn test_fopen_user_wrapper_fputcsv_routes_through_stream_write() {
    // fputcsv() on a userspace-wrapper resource must route each formatted record
    // into the wrapper's stream_write (via __rt_fd_write's synthetic-fd dispatch)
    // instead of a raw write to a real fd. The wrapper echoes each chunk, so stdout
    // reconstructs the exact CSV bytes: a plain row, then a row whose first field
    // embeds a comma and is therefore CSV-quoted.
    let out = compile_and_run(
        r#"<?php
class CsvW {
    public function stream_open($p, $m, $o, &$op): bool { return true; }
    public function stream_write(string $data): int { echo $data; return strlen($data); }
    public function stream_close(): void {}
}
stream_wrapper_register("csv", "CsvW");
$f = fopen("csv://x", "w");
fputcsv($f, ["a", "b", "c"], escape: "\\");
fputcsv($f, ["x,y", "z"], escape: "\\");
fclose($f);
"#,
    );
    assert_eq!(out, "a,b,c\n\"x,y\",z\n");
}

/// A user wrapper's negative `stream_write()` result is the runtime failure
/// sentinel and must surface from PHP `fwrite()` as boolean false, never integer
/// `-1`; successful writes remain integer byte counts.
#[test]
fn test_fwrite_user_wrapper_negative_result_is_false() {
    let out = compile_and_run(
        r#"<?php
class FailWriteWrapper {
    public function stream_open($path, $mode, $options, &$opened): bool { return true; }
    public function stream_write(string $data): int { return -1; }
}
stream_wrapper_register("failwrite", "FailWriteWrapper");
$stream = fopen("failwrite://x", "r+");
$result = fwrite($stream, "x");
echo ($result === false) ? "false" : gettype($result) . ":" . $result;
"#,
    );
    assert_eq!(out, "false");
}

/// Verifies compiled PHP output for fopen user wrapper fgetc and rewind dispatch.
#[test]
fn test_fopen_user_wrapper_fgetc_and_rewind_dispatch() {
    // fgetc() reads a single byte via the wrapper's stream_read; rewind()
    // dispatches stream_seek(0, SEEK_SET) so a subsequent read restarts from
    // the beginning. (rewind previously lseek'd the synthetic fd and no-op'd.)
    let out = compile_and_run(
        r#"<?php
class W {
    public $data; public $pos;
    public function stream_open($p,$m,$o,&$op): bool { $this->data="ABCDE"; $this->pos=0; return true; }
    public function stream_read($n): string { $c=substr($this->data,$this->pos,$n); $this->pos+=strlen($c); return $c; }
    public function stream_seek($o,$w): bool { $this->pos=$o; return true; }
    public function stream_eof(): bool { return $this->pos>=strlen($this->data); }
    public function stream_close(): void {}
}
stream_wrapper_register("ww","W");
$f=fopen("ww://x","r");
echo fgetc($f) . fgetc($f);
rewind($f);
echo fgetc($f);
fclose($f);
"#,
    );
    assert_eq!(out, "ABA");
}

/// Verifies compiled PHP output for fopen user wrapper applies property defaults.
#[test]
fn test_fopen_user_wrapper_applies_property_defaults() {
    // A registered wrapper instantiated by __rt_new_by_name now receives its
    // declared property defaults (via the _class_propinit_<id> thunk), so a
    // stream_open that relies on a default without assigning it works.
    let out = compile_and_run(
        r#"<?php
class W {
    public string $prefix = "PFX:";
    public string $data;
    public int $pos;
    public function stream_open($p, $m, $o, &$op): bool { $this->data = $this->prefix . "body"; $this->pos = 0; return true; }
    public function stream_read($n): string { $c = substr($this->data, $this->pos, $n); $this->pos += strlen($c); return $c; }
    public function stream_eof(): bool { return $this->pos >= strlen($this->data); }
    public function stream_close(): void {}
}
stream_wrapper_register("ww", "W");
$h = fopen("ww://x", "r");
echo fread($h, 100);
fclose($h);
"#,
    );
    assert_eq!(out, "PFX:body");
}

/// Verifies compiled PHP output for fopen user wrapper stream get contents drains.
#[test]
fn test_fopen_user_wrapper_stream_get_contents_drains() {
    // stream_get_contents() on a synthetic wrapper fd drains via a compiled,
    // feof-gated fread loop: it checks the wrapper's stream_eof before each
    // read, so it never makes the EOF read whose empty substr result freed the
    // caller's resource cell. The result is assigned and the stream closed —
    // the exact pattern that previously SIGSEGV'd / corrupted $f.
    let out = compile_and_run(
        r#"<?php
class W {
    public $data; public $pos;
    public function stream_open($p,$m,$o,&$op): bool { $this->data="hello, world!"; $this->pos=0; return true; }
    public function stream_read($n): string { $c=substr($this->data,$this->pos,$n); $this->pos+=strlen($c); return $c; }
    public function stream_eof(): bool { return $this->pos>=strlen($this->data); }
    public function stream_close(): void {}
}
stream_wrapper_register("ww","W");
$f=fopen("ww://x","r");
$x = stream_get_contents($f);
echo "[$x]";
echo "|open=" . gettype($f);
fclose($f);
echo "|t=" . gettype($f);
"#,
    );
    assert_eq!(out, "[hello, world!]|open=resource|t=resource (closed)");
}

/// Verifies compiled PHP output for fopen user wrapper fpassthru writes and counts.
#[test]
fn test_fopen_user_wrapper_fpassthru_writes_and_counts() {
    // fpassthru() on a wrapper fd uses the same feof-gated loop: it streams each
    // chunk to stdout, returns the byte count, and leaves the resource intact so
    // a following fclose() still sees a resource (not a freed/int cell).
    let out = compile_and_run(
        r#"<?php
class W {
    public $data; public $pos;
    public function stream_open($p,$m,$o,&$op): bool { $this->data="Hello, world!"; $this->pos=0; return true; }
    public function stream_read($n): string { $c=substr($this->data,$this->pos,$n); $this->pos+=strlen($c); return $c; }
    public function stream_eof(): bool { return $this->pos>=strlen($this->data); }
    public function stream_close(): void {}
}
stream_wrapper_register("ww","W");
$f=fopen("ww://x","r");
$n=fpassthru($f);
echo "|n=$n";
echo "|open=" . gettype($f);
fclose($f);
echo "|t=" . gettype($f);
"#,
    );
    assert_eq!(out, "Hello, world!|n=13|open=resource|t=resource (closed)");
}

/// Verifies compiled PHP output for fopen user wrapper fgets reads lines.
#[test]
fn test_fopen_user_wrapper_fgets_reads_lines() {
    // fgets() on a wrapper fd reads one line at a time through a feof-gated
    // 1-byte loop, keeping the trailing newline and stopping at EOF. The
    // `!== false` loop must terminate cleanly and leave the resource intact.
    let out = compile_and_run(
        r#"<?php
class W {
    public $data; public $pos;
    public function stream_open($p,$m,$o,&$op): bool { $this->data="line1\nline2\nlast"; $this->pos=0; return true; }
    public function stream_read($n): string { $c=substr($this->data,$this->pos,$n); $this->pos+=strlen($c); return $c; }
    public function stream_eof(): bool { return $this->pos>=strlen($this->data); }
    public function stream_close(): void {}
}
stream_wrapper_register("ww","W");
$f=fopen("ww://x","r");
while (($l = fgets($f)) !== false) { echo "[" . rtrim($l, "\n") . "]"; }
echo "|open=" . gettype($f);
fclose($f);
echo "|t=" . gettype($f);
"#,
    );
    assert_eq!(out, "[line1][line2][last]|open=resource|t=resource (closed)");
}

/// Verifies compiled PHP output for fopen user wrapper fscanf reads through stream read.
#[test]
fn test_fopen_user_wrapper_fscanf_reads_through_stream_read() {
    // fscanf() reads its line via __rt_fgets, which gained a wrapper-fd branch in
    // the userspace-wrapper coverage work, so fscanf() transparently parses a line
    // drained from the wrapper's stream_read. The conformant wrapper honors $count.
    let out = compile_and_run(
        r#"<?php
class W {
    public $data; public $pos;
    public function stream_open($p,$m,$o,&$op): bool { $this->data="42 3.14 hi\n"; $this->pos=0; return true; }
    public function stream_read($n): string { $c=substr($this->data,$this->pos,$n); $this->pos+=strlen($c); return $c; }
    public function stream_eof(): bool { return $this->pos>=strlen($this->data); }
    public function stream_close(): void {}
}
stream_wrapper_register("ww","W");
$f=fopen("ww://x","r");
$r = fscanf($f, "%d %f %s");
echo $r[0] . "|" . $r[1] . "|" . $r[2];
fclose($f);
"#,
    );
    assert_eq!(out, "42|3.14|hi");
}

/// Verifies compiled PHP output for fopen user wrapper stream copy to stream drains.
#[test]
fn test_fopen_user_wrapper_stream_copy_to_stream_drains() {
    // stream_copy_to_stream() with a wrapper source uses the feof-gated loop:
    // each chunk is read via __rt_fread and written to the destination via
    // __rt_fwrite (here a real php://temp fd). The source resource must survive.
    let out = compile_and_run(
        r#"<?php
class W {
    public $data; public $pos;
    public function stream_open($p,$m,$o,&$op): bool { $this->data="copy-me-over!"; $this->pos=0; return true; }
    public function stream_read($n): string { $c=substr($this->data,$this->pos,$n); $this->pos+=strlen($c); return $c; }
    public function stream_eof(): bool { return $this->pos>=strlen($this->data); }
    public function stream_close(): void {}
}
stream_wrapper_register("ww","W");
$src=fopen("ww://x","r");
$dst=fopen("php://temp","r+");
$n=stream_copy_to_stream($src,$dst);
rewind($dst);
echo "n=$n|got=[" . stream_get_contents($dst) . "]";
echo "|open=" . gettype($src);
fclose($src); fclose($dst);
echo "|st=" . gettype($src);
"#,
    );
    assert_eq!(out, "n=13|got=[copy-me-over!]|open=resource|st=resource (closed)");
}

/// Verifies compiled PHP output for fopen user wrapper ftell dispatches to stream tell.
#[test]
fn test_fopen_user_wrapper_ftell_dispatches_to_stream_tell() {
    // Phase 10 follow-up: ftell() dispatches into the wrapper's stream_tell
    // and returns the int it reports. Without stream_tell, the helper falls
    // through to -1 (PHP's ftell failure sentinel).
    let out = compile_and_run(
        r#"<?php
class TellW {
    public function stream_open($p, $m, $o, &$op): bool { return true; }
    public function stream_tell(): int { return 42; }
}
class NoTellW {
    public function stream_open($p, $m, $o, &$op): bool { return true; }
}
stream_wrapper_register("tellw", "TellW");
stream_wrapper_register("notell", "NoTellW");
$f = fopen("tellw://x", "r");
echo ftell($f);
echo "|";
$g = fopen("notell://x", "r");
echo ftell($g);
"#,
    );
    assert_eq!(out, "42|-1");
}

/// Verifies compiled PHP output for fopen user wrapper fstat dispatches to stream stat.
#[test]
fn test_fopen_user_wrapper_fstat_dispatches_to_stream_stat() {
    // OOS Phase E: fstat() on a synthetic wrapper fd dispatches into the
    // wrapper's stream_stat() (vtable slot 8) and returns the associative stat
    // array it builds, so fstat($f)['size'] / ['mode'] read through the boxed
    // Mixed cell. The stat method is declared WITHOUT a return type so its
    // assoc array round-trips as a Mixed (a `: array` return would be
    // integer-keyed and reject the string keys). A wrapper without stream_stat
    // falls through to boxed false, matching PHP's fstat() failure.
    let out = compile_and_run(
        r#"<?php
class StatW {
    public function stream_open($p, $m, $o, &$op): bool { return true; }
    public function stream_read($c): string { return ""; }
    public function stream_eof(): bool { return true; }
    public function stream_stat() {
        return ['dev'=>0,'ino'=>0,'mode'=>33188,'nlink'=>1,'uid'=>0,'gid'=>0,
                'rdev'=>0,'size'=>5,'atime'=>0,'mtime'=>0,'ctime'=>0,
                'blksize'=>4096,'blocks'=>1];
    }
}
class NoStatW {
    public function stream_open($p, $m, $o, &$op): bool { return true; }
    public function stream_read($c): string { return ""; }
    public function stream_eof(): bool { return true; }
}
stream_wrapper_register("statw", "StatW");
stream_wrapper_register("nostatw", "NoStatW");
$f = fopen("statw://x", "r");
$s = fstat($f);
echo gettype($s) . ":" . $s['size'] . ":" . $s['mode'];
fclose($f);
echo "|";
$g = fopen("nostatw://y", "r");
$r = fstat($g);
echo ($r === false) ? "false" : "arr";
fclose($g);
"#,
    );
    assert_eq!(out, "array:5:33188|false");
}

/// Verifies compiled PHP output for file exists dispatches to wrapper url stat.
#[test]
fn test_file_exists_dispatches_to_wrapper_url_stat() {
    // OOS Phase E: file_exists("scheme://...") on a registered userspace wrapper
    // routes through __rt_user_wrapper_url_stat, instantiates the class, and
    // calls url_stat(string $path, int $flags). The path exists iff url_stat
    // returns a stat array (not false). A non-wrapper path falls back to the
    // real filesystem stat. url_stat must declare `string $path` (PHP's actual
    // signature) — an untyped param infers as Mixed and rejects string ops.
    let out = compile_and_run(
        r#"<?php
class SW {
    public function url_stat(string $path, int $flags) {
        if (strpos($path, "yes") !== false) {
            return ['dev'=>0,'ino'=>0,'mode'=>33188,'nlink'=>1,'uid'=>0,'gid'=>0,
                    'rdev'=>0,'size'=>10,'atime'=>0,'mtime'=>0,'ctime'=>0,
                    'blksize'=>4096,'blocks'=>1];
        }
        return false;
    }
}
stream_wrapper_register("sw", "SW");
file_put_contents("probe.txt", "x");
echo file_exists("sw://yes") ? "Y" : "N";
echo file_exists("sw://no") ? "Y" : "N";
echo file_exists("probe.txt") ? "Y" : "N";
echo file_exists("no_such_elephc_probe.txt") ? "Y" : "N";
"#,
    );
    assert_eq!(out, "YNYN");
}

/// A throwing stat callback retires its temporary wrapper before the PHP catch runs.
#[test]
fn test_user_wrapper_url_stat_retires_receiver_on_throw() {
    let out = compile_and_run(
        r#"<?php
class ThrowingStatWrapper {
    public function __destruct() {
        echo "retired|";
    }

    public function url_stat(string $path, int $flags) {
        throw new RuntimeException("stat failed");
    }
}
stream_wrapper_register("throwingstat", "ThrowingStatWrapper");
try {
    file_exists("throwingstat://entry");
} catch (RuntimeException $error) {
    echo $error->getMessage();
}
"#,
    );
    assert_eq!(out, "retired|stat failed");
}

/// Verifies `stat()` and `lstat()` reach a registered wrapper's `url_stat()`, with the flags
/// PHP hands them, and still fall back to the filesystem for an ordinary path.
///
/// `stat()` was the one member of the stat family that never consulted a wrapper — the others
/// all probed `url_stat()` first — so `stat("scheme://x")` returned the filesystem's answer for
/// a path that only exists inside the wrapper. The flag values are read off reference PHP with
/// a wrapper that echoes its `$flags`, not inferred from the two documented
/// `STREAM_URL_STAT_*` constants: PHP also sets an internal no-cache bit, so `stat()` arrives
/// as 4 and `lstat()` as 4|1. A wrapper that branches on the link bit needs that exact value.
#[test]
fn test_stat_and_lstat_dispatch_to_wrapper_url_stat() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
class StatW {
    public function url_stat(string $path, int $flags) {
        echo "[", $flags, "]";
        return ['dev'=>0,'ino'=>0,'mode'=>33188,'nlink'=>1,'uid'=>0,'gid'=>0,
                'rdev'=>0,'size'=>77,'atime'=>0,'mtime'=>5,'ctime'=>0,
                'blksize'=>4096,'blocks'=>1];
    }
}
stream_wrapper_register("statw", "StatW");
file_put_contents("statw_probe.txt", "abcd");
$a = stat("statw://x");
echo $a["size"], ":", $a["mtime"], "|";
$b = lstat("statw://y");
echo $b["size"], "|";
$c = stat("statw_probe.txt");
echo $c["size"];
unlink("statw_probe.txt");
"#,
    );
    assert_eq!(out, "[4]77:5|[5]77|4");
}

/// Verifies every stat-family builtin that consults a wrapper hands it the flags PHP hands it.
///
/// The values are not derivable from the two documented `STREAM_URL_STAT_*` constants: PHP also
/// sets an internal no-cache bit, so the observed table is `stat 4 · lstat 5 · filesize 4 ·
/// file_exists 6 · is_file 6` — NOCACHE everywhere, plus LINK for `lstat` and QUIET for the
/// existence predicates. All five passed 0 or nothing at all before, so a wrapper deciding from
/// the quiet bit whether to emit its own warning never saw it.
///
/// The one echo per builtin also pins the call COUNT: PHP invokes `url_stat()` exactly once per
/// builtin, so the permission predicates — which need `mode`, `uid` and `gid` together — have to
/// read all three out of a single result rather than one field per call.
#[test]
fn test_stat_family_hands_the_wrapper_the_flags_php_hands_it() {
    let out = compile_and_run(
        r#"<?php
class FlagW {
    public function url_stat(string $path, int $flags) {
        echo substr($path, 8), "=", $flags, " ";
        return ['dev'=>0,'ino'=>0,'mode'=>33188,'nlink'=>1,'uid'=>0,'gid'=>0,
                'rdev'=>0,'size'=>7,'atime'=>0,'mtime'=>0,'ctime'=>0,
                'blksize'=>4096,'blocks'=>1];
    }
}
stream_wrapper_register("flagw", "FlagW");
stat("flagw://stat");
lstat("flagw://lstat");
file_exists("flagw://exists");
filesize("flagw://size");
is_file("flagw://isfile");
is_readable("flagw://readable");
is_writable("flagw://writable");
is_executable("flagw://executable");
"#,
    );
    assert_eq!(
        out,
        "stat=4 lstat=5 exists=6 size=4 isfile=6 readable=6 writable=6 executable=6 "
    );
}

/// Verifies the permission predicates apply PHP's triad-selection rule to a wrapper's stat.
///
/// PHP does not mask the mode against `S_IRUSR|S_IRGRP|S_IROTH`: it picks ONE triad — owner when
/// the reported uid is the process uid, group when the reported gid is the process gid or one of
/// its supplementary groups, world otherwise — and then ignores the other two. Measured against
/// reference PHP, which answers `is_readable() === false` for a `mode 0700` file owned by someone
/// else even though the owner read bit is set.
///
/// The uid/gid here are values no process can hold, so the world triad is selected on every host
/// and the expectation does not depend on who runs the suite. Before this dispatch existed the
/// three predicates ran a real `access()` on the literal `perm://…` path and answered false for
/// all six cases, including the ones PHP answers true for.
#[test]
fn test_permission_predicates_apply_the_php_triad_rule_to_wrapper_stat() {
    let out = compile_and_run(
        r#"<?php
class PermW {
    public function url_stat(string $path, int $flags) {
        $mode = (int) substr($path, 7);
        return ['dev'=>0,'ino'=>0,'mode'=>$mode,'nlink'=>1,
                'uid'=>2000000001,'gid'=>2000000002,
                'rdev'=>0,'size'=>1,'atime'=>0,'mtime'=>0,'ctime'=>0,
                'blksize'=>4096,'blocks'=>1];
    }
}
stream_wrapper_register("perm", "PermW");
foreach ([0644, 0700, 0007, 0002, 0070] as $mode) {
    echo is_readable("perm://$mode") ? "r" : "-";
    echo is_writable("perm://$mode") ? "w" : "-";
    echo is_executable("perm://$mode") ? "x" : "-";
    echo " ";
}
"#,
    );
    assert_eq!(out, "r-- --- rwx -w- --- ");
}

/// Verifies `is_dir()` and `filemtime()` reach a registered wrapper's `url_stat()`.
///
/// `is_dir()` had no wrapper dispatch at all while its twin `is_file()` did — the two differ
/// only in the `S_IFMT` value they compare against, and writing them as separate code paths is
/// how one came to be wired and the other not. `filemtime()` needed a third field selector in
/// the shared runtime helper, which until now could extract only `size` and `mode`.
#[test]
fn test_is_dir_and_filemtime_dispatch_to_wrapper_url_stat() {
    let out = compile_and_run(
        r#"<?php
class TypeW {
    public function url_stat(string $path, int $flags) {
        $mode = strpos($path, "dir") !== false ? 16877 : 33188;
        return ['dev'=>0,'ino'=>0,'mode'=>$mode,'nlink'=>1,'uid'=>0,'gid'=>0,
                'rdev'=>0,'size'=>3,'atime'=>0,'mtime'=>4321,'ctime'=>0,
                'blksize'=>4096,'blocks'=>1];
    }
}
stream_wrapper_register("typew", "TypeW");
echo is_dir("typew://dir") ? "D" : "-";
echo is_dir("typew://file") ? "D" : "-";
echo is_file("typew://file") ? "F" : "-";
echo is_file("typew://dir") ? "F" : "-";
echo "|", filemtime("typew://file");
"#,
    );
    assert_eq!(out, "D-F-|4321");
}

/// Verifies every integer stat getter reaches a registered wrapper's `url_stat()` (issue #724).
///
/// `fileatime()`, `filectime()`, `fileperms()`, `fileowner()`, `filegroup()` and `fileinode()`
/// lowered straight to native `stat()` on the literal `scheme://...` path, so the wrapper was
/// never asked and each call answered `false`, while `filesize()` and `filemtime()` already
/// dispatched. PHP asks `url_stat()` once per call with the no-cache flag (4), answers `false`
/// when the wrapper reports the path absent, and still stats real files natively. Every call
/// uses its own path so the output does not depend on PHP's last-path stat cache.
#[test]
fn test_scalar_stat_getters_dispatch_to_wrapper_url_stat() {
    let out = compile_and_run(
        r#"<?php
class GetterW {
    public $context;
    public function url_stat(string $path, int $flags) {
        echo substr($path, 10), "=", $flags, " ";
        if (strpos($path, "gone") !== false) { return false; }
        return ['dev'=>1,'ino'=>4242,'mode'=>33188,'nlink'=>1,'uid'=>501,'gid'=>20,
                'rdev'=>0,'size'=>7,'atime'=>1111,'mtime'=>2222,'ctime'=>3333,
                'blksize'=>4096,'blocks'=>1];
    }
}
stream_wrapper_register("getterw", "GetterW");
echo fileatime("getterw://a"), "|";
echo filectime("getterw://c"), "|";
echo fileperms("getterw://p"), "|";
echo fileowner("getterw://o"), "|";
echo filegroup("getterw://g"), "|";
echo fileinode("getterw://i"), "|";
echo filemtime("getterw://m"), "|";
echo filesize("getterw://s"), "\n";
$gone = [
    @fileatime("getterw://gone-a"),
    @filectime("getterw://gone-c"),
    @fileperms("getterw://gone-p"),
    @fileowner("getterw://gone-o"),
    @filegroup("getterw://gone-g"),
    @fileinode("getterw://gone-i"),
];
echo "\n";
foreach ($gone as $g) { echo $g === false ? "F" : "?"; }
echo "\n";
file_put_contents("getter_real.txt", "x");
$st = stat("getter_real.txt");
echo fileperms("getter_real.txt") === $st["mode"] ? "p" : "!";
echo fileinode("getter_real.txt") === $st["ino"] ? "i" : "!";
echo fileowner("getter_real.txt") === $st["uid"] ? "o" : "!";
echo filegroup("getter_real.txt") === $st["gid"] ? "g" : "!";
echo fileatime("getter_real.txt") === $st["atime"] ? "a" : "!";
echo filectime("getter_real.txt") === $st["ctime"] ? "c" : "!";
unlink("getter_real.txt");
"#,
    );
    assert_eq!(
        out,
        "a=4 1111|c=4 3333|p=4 33188|o=4 501|g=4 20|i=4 4242|m=4 2222|s=4 7\n\
         gone-a=4 gone-c=4 gone-p=4 gone-o=4 gone-g=4 gone-i=4 \n\
         FFFFFF\n\
         piogac"
    );
}

/// Verifies compiled PHP output for filesize and is file dispatch to wrapper url stat.
#[test]
fn test_filesize_and_is_file_dispatch_to_wrapper_url_stat() {
    // OOS Phase E: filesize()/is_file() on a registered wrapper route through
    // __rt_user_wrapper_url_stat_field, which calls url_stat(string $path, int
    // $flags) and extracts the int 'size' (filesize) or 'mode' (is_file, then a
    // S_IFMT==S_IFREG check). Non-wrapper paths fall back to the real
    // filesystem. The url_stat result is a Mixed array; ['size']/['mode'] are
    // read via __rt_mixed_array_get and the boxes are released.
    let out = compile_and_run(
        r#"<?php
class SW {
    public function url_stat(string $path, int $flags) {
        if (strpos($path, "file") !== false) { return ['size'=>123, 'mode'=>33188]; }
        if (strpos($path, "dir")  !== false) { return ['size'=>0,   'mode'=>16877]; }
        return false;
    }
}
stream_wrapper_register("sw", "SW");
file_put_contents("real.txt", "abcde");
echo filesize("sw://file");
echo ":" . filesize("real.txt");
echo ":" . (is_file("sw://file") ? "Y" : "N");
echo ":" . (is_file("sw://dir") ? "Y" : "N");
echo ":" . (is_file("sw://nope") ? "Y" : "N");
echo ":" . (is_file("real.txt") ? "Y" : "N");
echo ":" . (is_file("no_such_elephc_probe") ? "Y" : "N");
"#,
    );
    assert_eq!(out, "123:5:Y:N:N:Y:N");
}

/// Verifies compiled PHP output for readfile dispatches to wrapper.
#[test]
fn test_readfile_dispatches_to_wrapper() {
    // OOS Phase E: readfile("scheme://...") on a registered wrapper routes
    // through __rt_readfile_wrapper (fopen + feof-gated fread drain to stdout +
    // close), echoing the wrapper's contents and returning the byte count. A
    // non-wrapper path falls back to __rt_readfile (raw open + stream), which
    // preserves the directory read-error semantics.
    let out = compile_and_run(
        r#"<?php
class RW {
    public $pos = 0;
    public function stream_open(string $p, string $m, int $o, &$op): bool { return true; }
    public function stream_read(int $count): string { if ($this->pos >= 5) { return ""; } $this->pos = 5; return "HELLO"; }
    public function stream_eof(): bool { return $this->pos >= 5; }
}
stream_wrapper_register("rw", "RW");
file_put_contents("rfr.txt", "abc");
$n = readfile("rw://x");
echo "|" . $n . "|";
$m = readfile("rfr.txt");
echo "|" . $m;
"#,
    );
    assert_eq!(out, "HELLO|5|abc|3");
}

/// A throwing read or output retires temporary owners and keeps a caller's borrowed stream open.
#[test]
fn test_wrapper_output_drain_retires_owners_across_throwing_callbacks() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ThrowSinkSource {
    public $context;
    public static int $closed = 0;
    public static int $destroyed = 0;
    public int $pos = 0;
    public string $path = "";
    public function stream_open(string $path, string $_m, int $_o, &$opened): bool { $this->path = $path; return true; }
    public function stream_read(int $_count): string {
        if ($this->path === "throwsink://read") { throw new RuntimeException("read"); }
        if ($this->pos > 0) { return ""; }
        $this->pos = 64;
        return str_repeat("q", 64);
    }
    public function stream_eof(): bool {
        if ($this->path === "throwsink://eof") { throw new RuntimeException("eof"); }
        return $this->pos > 0;
    }
    public function stream_stat(): array { return []; }
    public function stream_close(): void { self::$closed++; }
    public function __destruct() { self::$destroyed++; }
}
function throwFromReadfileOutput(string $_text, int $_phase): string {
    throw new RuntimeException("sink");
}
stream_wrapper_register("throwsink", ThrowSinkSource::class);
ob_start(throwFromReadfileOutput(...), 1);
try { readfile("throwsink://sink"); }
catch (RuntimeException $error) { ob_end_clean(); echo $error->getMessage(), "|"; unset($error); }
echo ThrowSinkSource::$closed, ":", ThrowSinkSource::$destroyed, "|";
try { readfile("throwsink://read"); }
catch (RuntimeException $error) { echo $error->getMessage(), "|"; unset($error); }
echo ThrowSinkSource::$closed, ":", ThrowSinkSource::$destroyed, "|";
try { readfile("throwsink://eof"); }
catch (RuntimeException $error) { echo $error->getMessage(), "|"; unset($error); }
echo ThrowSinkSource::$closed, ":", ThrowSinkSource::$destroyed, "|";
echo readfile("throwsink://normal"), "|";
echo ThrowSinkSource::$closed, ":", ThrowSinkSource::$destroyed, "|";
$stream = fopen("throwsink://normal", "r");
ob_start(throwFromReadfileOutput(...), 1);
try { fpassthru($stream); }
catch (RuntimeException $error) { ob_end_clean(); echo $error->getMessage(), "|"; unset($error); }
echo ThrowSinkSource::$closed, ":", ThrowSinkSource::$destroyed, ":", (int) feof($stream), "|";
fclose($stream);
echo ThrowSinkSource::$closed, ":", ThrowSinkSource::$destroyed, "|";
"#);
    assert!(out.success, "{}\n{}", out.stdout, out.stderr);
    let chunk = "q".repeat(64);
    assert_eq!(out.stdout, format!("{chunk}sink|0:1|read|0:2|eof|0:3|{chunk}64|1:4|{chunk}sink|1:4:1|2:5|"));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies compiled PHP output for fgetcsv and stream get line on wrapper.
#[test]
fn test_fgetcsv_and_stream_get_line_on_wrapper() {
    // OOS Phase E: fgetcsv() and stream_get_line() read from a wrapper fd.
    // fgetcsv goes through __rt_fgetcsv -> __rt_fgets, and stream_get_line
    // through __rt_stream_get_line; both gained a feof-gated, 1-byte __rt_fread
    // loop that accumulates into _user_wrapper_drain_buf (NOT _concat_buf, which
    // each __rt_fread result may occupy). The wrapper's stream_read honors
    // $count (returns a substr), matching PHP's stream_read contract.
    let out = compile_and_run(
        r#"<?php
class LW {
    public $data = "a,b,c\n1,2,3\n";
    public $pos = 0;
    public function stream_open(string $p, string $m, int $o, &$op): bool { $this->pos = 0; return true; }
    public function stream_read(int $count): string {
        $chunk = substr($this->data, $this->pos, $count);
        $this->pos = $this->pos + strlen($chunk);
        return $chunk;
    }
    public function stream_eof(): bool { return $this->pos >= strlen($this->data); }
}
stream_wrapper_register("lw", "LW");
$g = fopen("lw://x", "r");
$r1 = fgetcsv($g, escape: "\\");
$r2 = fgetcsv($g, escape: "\\");
echo implode("|", $r1) . ":" . implode("|", $r2);
fclose($g);
echo "/";
$h = fopen("lw://y", "r");
echo trim(stream_get_line($h, 100, "\n"));
echo ",";
echo trim(stream_get_line($h, 100, "\n"));
fclose($h);
"#,
    );
    assert_eq!(out, "a|b|c:1|2|3/a,b,c,1,2,3");
}

/// Verifies compiled PHP output for fopen user wrapper fflush dispatches to stream flush.
#[test]
fn test_fopen_user_wrapper_fflush_dispatches_to_stream_flush() {
    // Phase 10 follow-up: fflush() dispatches into the wrapper's stream_flush
    // and returns its bool result. Without stream_flush, the helper reports
    // success — "nothing to flush" is a benign default.
    let out = compile_and_run(
        r#"<?php
class FlushW {
    public function stream_open($p, $m, $o, &$op): bool { return true; }
    public function stream_flush(): bool { return true; }
}
class NoFlushW {
    public function stream_open($p, $m, $o, &$op): bool { return true; }
}
stream_wrapper_register("flushw", "FlushW");
stream_wrapper_register("noflush", "NoFlushW");
$f = fopen("flushw://x", "r");
echo fflush($f) ? "1" : "0";
echo "|";
$g = fopen("noflush://x", "r");
echo fflush($g) ? "1" : "0";
"#,
    );
    assert_eq!(out, "1|1");
}

/// Verifies compiled PHP output for fopen user wrapper fseek dispatches to stream seek.
#[test]
fn test_fopen_user_wrapper_fseek_dispatches_to_stream_seek() {
    // Phase 10 step 4: fseek dispatches into the wrapper's stream_seek and
    // maps a `true` return to 0, anything else (including a missing method)
    // to -1 — matching PHP's int fseek() result.
    let out = compile_and_run(
        r#"<?php
class SeekW {
    public function stream_open($p, $m, $o, &$op): bool { return true; }
    public function stream_seek(int $offset, int $whence): bool { return true; }
}
stream_wrapper_register("seek", "SeekW");
$f = fopen("seek://x", "r");
echo fseek($f, 10);
echo "|";
echo fseek($f, 0, 2);
"#,
    );
    assert_eq!(out, "0|0");
}

/// Verifies compiled PHP output for fopen user wrapper fseek missing method returns minus one.
#[test]
fn test_fopen_user_wrapper_fseek_missing_method_returns_minus_one() {
    // Phase 10 step 4: when the wrapper class does not implement stream_seek,
    // the user-wrapper helper falls through to the PHP -1 failure sentinel.
    let out = compile_and_run(
        r#"<?php
class NoSeekW {
    public function stream_open($p, $m, $o, &$op): bool { return true; }
}
stream_wrapper_register("noseek", "NoSeekW");
$f = fopen("noseek://x", "r");
echo fseek($f, 10);
"#,
    );
    assert_eq!(out, "-1");
}

/// Verifies stream_set_blocking() and stream_set_timeout() on a registered
/// userspace-wrapper stream dispatch into the wrapper's stream_set_option(),
/// threading the option code and value; a wrapper without stream_set_option
/// returns false.
#[test]
fn test_stream_set_option_wrapper_dispatch() {
    // G1: stream_set_blocking($fp, $mode) → stream_set_option(STREAM_OPTION_BLOCKING=1,
    // mode?1:0, 0); stream_set_timeout($fp, $sec) → stream_set_option(
    // STREAM_OPTION_READ_TIMEOUT=4, sec, 0) — both via vtable slot 13 on a
    // synthetic wrapper fd. A wrapper missing stream_set_option yields false.
    let out = compile_and_run(
        r#"<?php
class OptW {
    public function stream_open($p, $m, $o, &$op): bool { return true; }
    public function stream_set_option(int $option, int $arg1, int $arg2): bool {
        if ($option === STREAM_OPTION_BLOCKING)     return $arg1 === 0;
        if ($option === STREAM_OPTION_READ_TIMEOUT) return $arg1 === 7;
        return false;
    }
}
class NoOptW {
    public function stream_open($p, $m, $o, &$op): bool { return true; }
}
stream_wrapper_register("opt", "OptW");
stream_wrapper_register("noopt", "NoOptW");
$f = fopen("opt://x", "r");
echo stream_set_blocking($f, false) ? "1" : "0";
echo stream_set_blocking($f, true)  ? "1" : "0";
echo stream_set_timeout($f, 7)      ? "1" : "0";
echo stream_set_timeout($f, 3)      ? "1" : "0";
echo "|";
$g = fopen("noopt://x", "r");
echo stream_set_blocking($g, false) ? "1" : "0";
"#,
    );
    assert_eq!(out, "1010|0");
}

/// Verifies chmod() on a registered userspace-wrapper scheme dispatches into the
/// wrapper's stream_metadata($path, STREAM_META_ACCESS, $mode), threading the
/// option and mode through; a wrapper without stream_metadata returns false.
#[test]
fn test_chmod_wrapper_dispatches_to_stream_metadata() {
    // G1: chmod("scheme://path", $mode) on a registered wrapper routes to
    // stream_metadata (vtable slot 14) with option STREAM_META_ACCESS (6) and
    // value = $mode. A non-wrapper path keeps the libc chmod; a wrapper missing
    // stream_metadata yields false.
    let out = compile_and_run(
        r#"<?php
class MetaW {
    public function stream_metadata(string $path, int $option, mixed $value): bool {
        return $path === "mw://f" && $option === STREAM_META_ACCESS && $value === 0644;
    }
}
class NoMetaW {}
stream_wrapper_register("mw", "MetaW");
stream_wrapper_register("nm", "NoMetaW");
echo chmod("mw://f", 0644) ? "1" : "0";
echo chmod("mw://f", 0700) ? "1" : "0";
echo chmod("nm://f", 0644) ? "1" : "0";
"#,
    );
    assert_eq!(out, "100");
}

/// Verifies unlink()/mkdir()/rmdir() on a registered userspace-wrapper scheme
/// dispatch into the wrapper's matching path method, and that a wrapper without
/// the method (or a non-wrapper path) does not take the wrapper branch.
#[test]
fn test_user_wrapper_path_ops_dispatch() {
    // G1: unlink/mkdir/rmdir on a "scheme://" path matching a registered wrapper
    // route to the wrapper's unlink()/mkdir()/rmdir() (vtable slots 15/17/18),
    // returning their bool result; a wrapper missing the method yields false.
    let out = compile_and_run(
        r#"<?php
class PathW {
    public function unlink(string $path): bool { return $path === "pw://gone"; }
    public function mkdir(string $path): bool { return $path === "pw://newdir"; }
    public function rmdir(string $path): bool { return $path === "pw://olddir"; }
}
class BareW {}
stream_wrapper_register("pw", "PathW");
stream_wrapper_register("bare", "BareW");
echo unlink("pw://gone") ? "1" : "0";
echo mkdir("pw://newdir") ? "1" : "0";
echo rmdir("pw://olddir") ? "1" : "0";
echo "|";
echo unlink("pw://other") ? "1" : "0";
echo unlink("bare://x") ? "1" : "0";
"#,
    );
    assert_eq!(out, "111|00");
}

/// Verifies rename() on a registered userspace-wrapper source scheme dispatches
/// into the wrapper's rename(), threading both the source and destination URLs,
/// and that a wrapper without rename() returns false.
#[test]
fn test_user_wrapper_rename_dispatch() {
    // G1: rename($from, $to) where $from is a registered "scheme://" path routes
    // to the wrapper's rename() (vtable slot 16), passing both full URLs.
    let out = compile_and_run(
        r#"<?php
class MoveW {
    public function rename(string $from, string $to): bool {
        return $from === "mw://a" && $to === "mw://b";
    }
}
class NoMoveW {}
stream_wrapper_register("mw", "MoveW");
stream_wrapper_register("nm", "NoMoveW");
echo rename("mw://a", "mw://b") ? "1" : "0";
echo rename("mw://a", "mw://wrong") ? "1" : "0";
echo rename("nm://a", "nm://b") ? "1" : "0";
"#,
    );
    assert_eq!(out, "100");
}

/// Retires each temporary wrapper before returning from a successful path operation.
#[test]
fn test_stream_wrapper_path_callbacks_retire_receiver_on_return() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class RetiredPathWrapper {
    public $context;
    public function unlink(string $path): bool { return $path === "memoirpath://unlink"; }
    public function rename(string $from, string $to): bool { return $from !== $to; }
    public function __destruct() { echo "destroy|"; }
}
stream_wrapper_register("memoirpath", RetiredPathWrapper::class);
var_dump(unlink("memoirpath://unlink"));
var_dump(rename("memoirpath://first", "memoirpath://second"));
echo "finished|";
"#);
    assert!(out.success, "{}\n{}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "destroy|bool(true)\ndestroy|bool(true)\nfinished|");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Keeps each temporary wrapper alive through its callback and retires it during a throw.
#[test]
fn test_stream_wrapper_path_callbacks_retire_receiver_on_throw() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class MemoirThrowingPathWrapper {
    public function unlink(string $path): bool {
        gc_collect_cycles();
        throw new RuntimeException("unlink");
    }
    public function rename(string $from, string $to): bool {
        gc_collect_cycles();
        throw new RuntimeException("rename");
    }
    public function __destruct() {
        echo "retired|";
    }
}
stream_wrapper_register("memoir", MemoirThrowingPathWrapper::class);
try { unlink("memoir://old"); } catch (RuntimeException $error) {
    echo $error->getMessage(), "|";
    unset($error);
}
try { rename("memoir://old", "memoir://new"); } catch (RuntimeException $error) {
    echo $error->getMessage(), "|";
    unset($error);
}
stream_wrapper_unregister("memoir");
echo "done";
"#);
    assert_eq!(out.stdout, "retired|unlink|retired|rename|done");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Every metadata payload must unwind with its wrapper, including boxed timestamp arrays.
#[test]
fn test_stream_metadata_arguments_retire_on_throw() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ThrowingMetadata {
    public function stream_metadata(string $path, int $option, mixed $value): bool {
        throw new RuntimeException("metadata");
    }
}
stream_wrapper_register("mw", ThrowingMetadata::class);
try { chmod("mw://f", 0644); } catch (RuntimeException $e) { echo "x"; unset($e); }
try { chown("mw://f", 1); } catch (RuntimeException $e) { echo "x"; unset($e); }
try { chown("mw://f", "test"); } catch (RuntimeException $e) { echo "x"; unset($e); }
try { chgrp("mw://f", 1); } catch (RuntimeException $e) { echo "x"; unset($e); }
try { chgrp("mw://f", "test"); } catch (RuntimeException $e) { echo "x"; unset($e); }
try { touch("mw://f"); } catch (RuntimeException $e) { echo "x"; unset($e); }
stream_wrapper_unregister("mw");
gc_collect_cycles();
"#);
    assert_eq!(out.stdout, "xxxxxx");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies flock() on a userspace-wrapper stream dispatches into the wrapper's
/// stream_lock(), threading the lock operation through, and returns its bool
/// result; a wrapper that does not implement stream_lock yields false.
#[test]
fn test_fopen_user_wrapper_flock_dispatches_to_stream_lock() {
    // G1: flock($fp, $op) on a synthetic wrapper fd routes to stream_lock($op).
    // The wrapper reports whether it received LOCK_EX, proving the operation is
    // threaded through; a wrapper missing stream_lock falls through to false.
    let out = compile_and_run(
        r#"<?php
class LockW {
    public function stream_open($p, $m, $o, &$op): bool { return true; }
    public function stream_lock(int $operation): bool { return $operation === LOCK_EX; }
}
class NoLockW {
    public function stream_open($p, $m, $o, &$op): bool { return true; }
}
stream_wrapper_register("lockw", "LockW");
stream_wrapper_register("nolock", "NoLockW");
$f = fopen("lockw://x", "r");
echo flock($f, LOCK_EX) ? "1" : "0";
echo "|";
echo flock($f, LOCK_SH) ? "1" : "0";
echo "|";
$g = fopen("nolock://x", "r");
echo flock($g, LOCK_EX) ? "1" : "0";
"#,
    );
    assert_eq!(out, "1|0|0");
}

/// Verifies ftruncate() on a userspace-wrapper stream dispatches into the
/// wrapper's stream_truncate(), threading the new size through, and returns its
/// bool result; a wrapper that does not implement stream_truncate yields false.
#[test]
fn test_fopen_user_wrapper_ftruncate_dispatches_to_stream_truncate() {
    // G1: ftruncate($fp, $size) on a synthetic wrapper fd routes to
    // stream_truncate($new_size). The wrapper reports whether it received 42,
    // proving the size is threaded; a wrapper missing stream_truncate is false.
    let out = compile_and_run(
        r#"<?php
class TruncW {
    public function stream_open($p, $m, $o, &$op): bool { return true; }
    public function stream_truncate(int $new_size): bool { return $new_size === 42; }
}
class NoTruncW {
    public function stream_open($p, $m, $o, &$op): bool { return true; }
}
stream_wrapper_register("truncw", "TruncW");
stream_wrapper_register("notrunc", "NoTruncW");
$f = fopen("truncw://x", "w");
echo ftruncate($f, 42) ? "1" : "0";
echo "|";
echo ftruncate($f, 7) ? "1" : "0";
echo "|";
$g = fopen("notrunc://x", "w");
echo ftruncate($g, 42) ? "1" : "0";
"#,
    );
    assert_eq!(out, "1|0|0");
}

/// Verifies compiled PHP output for fopen user wrapper stream open receives opened path arg.
#[test]
fn test_fopen_user_wrapper_stream_open_receives_opened_path_arg() {
    // Phase 10 follow-up: stream_open is now called with the 5th
    // `?string &$opened_path` argument (a writable scratch slot). Wrappers
    // that declare the PHP-faithful 5-arg signature must dispatch
    // correctly. The value the wrapper writes back is not surfaced to the
    // caller (v1 limitation), but the wrapper must be able to write
    // without crashing.
    let out = compile_and_run(
        r#"<?php
class OpenedW {
    public bool $touched_opened_path = false;
    public function stream_open(string $path, string $mode, int $options, ?string &$opened_path): bool {
        $opened_path = "/resolved/" . $path;
        $this->touched_opened_path = true;
        return true;
    }
    public function stream_eof(): bool { return false; }
}
stream_wrapper_register("opened", "OpenedW");
$f = fopen("opened://x", "r");
echo is_resource($f) ? "ok" : "fail";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies compiled PHP output for fopen user wrapper handles above old cap.
#[test]
fn test_fopen_user_wrapper_handles_above_old_cap() {
    // Phase 10 follow-up: bumped USER_WRAPPER_HANDLES_CAP from 64 to 256.
    // Opens 100 concurrent wrapper handles, each backed by a no-op stream_open
    // that returns true. Used to overflow the 64-slot table; now succeeds.
    let out = compile_and_run(
        r#"<?php
class CapW {
    public function stream_open($p, $m, $o, &$op): bool { return true; }
}
stream_wrapper_register("cap", "CapW");
$handles = [];
for ($i = 0; $i < 100; $i++) {
    $h = fopen("cap://x", "r");
    if (!is_resource($h)) { echo "fail@" . $i; return; }
    $handles[] = $h;
}
echo "ok-" . count($handles);
"#,
    );
    assert_eq!(out, "ok-100");
}

/// Verifies compiled PHP output for fopen user wrapper failure does not leak.
#[test]
fn test_fopen_user_wrapper_failure_does_not_leak() {
    // Phase 10 follow-up: after stream_open returns false, the runtime
    // helper releases the wrapper object via __rt_object_free_deep so
    // long-running programs that probe many failing wrappers do not
    // accumulate one heap object per attempt. Loops 256 fopen calls and
    // checks the loop completes (a stress signal — the leak path itself
    // is verified by the deep-free call being on the path).
    let out = compile_and_run(
        r#"<?php
class MyW {
    public function stream_open($p, $m, $o, &$op): bool { return false; }
}
stream_wrapper_register("leak", "MyW");
for ($i = 0; $i < 256; $i++) {
    $f = fopen("leak://x", "r");
    if ($f !== false) {
        echo "leaked"; return;
    }
}
echo "ok";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies compiled PHP output for fopen user wrapper stream open false returns false.
#[test]
fn test_fopen_user_wrapper_stream_open_false_returns_false() {
    // Phase 10 step 3: when the wrapper class's stream_open returns false,
    // fopen() reports failure (PHP `false`) without emitting the standard
    // "Failed to open stream" warning.
    let out = compile_and_run_capture(
        r#"<?php
class MyW {
    public function stream_open($path, $mode, $options, &$opened): bool {
        return false;
    }
}
stream_wrapper_register("my", "MyW");
$f = fopen("my://anywhere", "r");
echo $f === false ? "false" : "open";
"#,
    );
    assert_eq!(out.stdout, "false");
    assert!(
        !out.stderr.contains("Failed to open"),
        "wrapper stream_open returning false should not emit the failed-to-open warning, got stderr: {:?}",
        out.stderr,
    );
}

/// Verifies compiled PHP output for stream socket get name.
#[test]
fn test_stream_socket_get_name() {
    let out = compile_and_run(
        r#"<?php
$srv = stream_socket_server("tcp://127.0.0.1:54743");
echo stream_socket_get_name($srv, false);
echo "|";
$cli = stream_socket_client("tcp://127.0.0.1:54743");
echo stream_socket_get_name($cli, true);
"#,
    );
    assert_eq!(out, "127.0.0.1:54743|127.0.0.1:54743");
}

/// Verifies compiled PHP output for stream socket client resolves hostname.
#[test]
fn test_stream_socket_client_resolves_hostname() {
    // A non-numeric host in a socket address is resolved through gethostbyname.
    let out = compile_and_run(
        r#"<?php
$srv = stream_socket_server("tcp://127.0.0.1:54920");
$cli = stream_socket_client("tcp://localhost:54920");
$conn = stream_socket_accept($srv);
fwrite($cli, "resolved");
echo fread($conn, 16);
"#,
    );
    assert_eq!(out, "resolved");
}

/// Verifies compiled PHP output for stream socket server resolves hostname.
#[test]
fn test_stream_socket_server_resolves_hostname() {
    // Host-name resolution applies to the server bind address too.
    let out = compile_and_run(
        r#"<?php
$srv = stream_socket_server("tcp://localhost:54921");
$cli = stream_socket_client("tcp://127.0.0.1:54921");
$conn = stream_socket_accept($srv);
fwrite($cli, "bound by name");
echo fread($conn, 32);
"#,
    );
    assert_eq!(out, "bound by name");
}

/// Verifies compiled PHP output for stream socket client ipv6 hostname via dns.
#[test]
fn test_stream_socket_client_ipv6_hostname_via_dns() {
    // Phase 11 B1: tcp://[hostname]:port now resolves the bracketed token
    // through getaddrinfo with AF_INET6 hint when inet_pton rejects the
    // literal. `localhost` resolves to ::1 on every supported system, so
    // a server bound to [::1] accepts the client built from
    // [localhost]:port end-to-end without any literal-IPv6 input.
    let out = compile_and_run(
        r#"<?php
$srv = stream_socket_server("tcp://[::1]:55821");
echo is_resource($srv) ? "srv|" : "srv_fail|";
$cli = stream_socket_client("tcp://[localhost]:55821");
echo is_resource($cli) ? "cli|" : "cli_fail|";
$conn = stream_socket_accept($srv);
fwrite($cli, "v6-dns");
echo fread($conn, 16);
fclose($conn); fclose($cli); fclose($srv);
"#,
    );
    assert_eq!(out, "srv|cli|v6-dns");
}

/// Verifies compiled PHP output for stream socket server ipv6 literal roundtrip.
#[test]
fn test_stream_socket_server_ipv6_literal_roundtrip() {
    // Full PHP-side IPv6 round-trip: stream_socket_server binds [::1]:port,
    // stream_socket_client connects, fwrite/fread carry the payload. This
    // exercises both __rt_stream_socket_server_v6 and the client's IPv6
    // dispatch in the same binary.
    let out = compile_and_run(
        r#"<?php
$srv = stream_socket_server("tcp://[::1]:54937");
echo is_resource($srv) ? "srv|" : "srv_fail|";
$cli = stream_socket_client("tcp://[::1]:54937");
echo is_resource($cli) ? "cli|" : "cli_fail|";
$conn = stream_socket_accept($srv);
fwrite($cli, "v6-ping");
echo fread($conn, 16);
"#,
    );
    assert_eq!(out, "srv|cli|v6-ping");
}

/// Verifies compiled PHP output for udp ipv6 round trip.
#[test]
fn test_udp_ipv6_round_trip() {
    // UDP over IPv6: stream_socket_server binds [::1]:port with SOCK_DGRAM
    // (no listen), stream_socket_client connects (sets default target),
    // fwrite/fread carry one datagram each way. This exercises the
    // udp:// scheme detection in both v6 dispatchers.
    let out = compile_and_run(
        r#"<?php
$srv = stream_socket_server("udp://[::1]:54939");
echo is_resource($srv) ? "srv|" : "srv_fail|";
$cli = stream_socket_client("udp://[::1]:54939");
echo is_resource($cli) ? "cli|" : "cli_fail|";
fwrite($cli, "v6-udp");
echo fread($srv, 16);
"#,
    );
    assert_eq!(out, "srv|cli|v6-udp");
}

/// Verifies compiled PHP output for stream socket get name ipv6.
#[test]
fn test_stream_socket_get_name_ipv6() {
    // stream_socket_get_name on an AF_INET6 socket should surface the peer
    // as `[ipv6]:port`. The local server's bound port is deterministic; the
    // client's source port is ephemeral, so check that the result starts
    // with the bracketed IPv6 prefix.
    let out = compile_and_run(
        r#"<?php
$srv = stream_socket_server("tcp://[::1]:54938");
echo stream_socket_get_name($srv, false) . "\n";
$cli = stream_socket_client("tcp://[::1]:54938");
echo stream_socket_get_name($cli, true) . "\n";
echo substr(stream_socket_get_name($cli, false), 0, 5);
"#,
    );
    assert_eq!(out, "[::1]:54938\n[::1]:54938\n[::1]");
}

/// Verifies compiled PHP output for stream socket client ipv6 literal roundtrip.
#[test]
fn test_stream_socket_client_ipv6_literal_roundtrip() {
    // tcp://[::1]:port routes through the IPv6 dispatch: __rt_inet6_pton
    // parses the bracketed literal, the helper builds a sockaddr_in6, and
    // connects via AF_INET6. The Rust-side listener binds to ::1 so we
    // exercise the full IPv6 socket stack without any DNS dependency.
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("[::1]:54936")
        .expect("ipv6 test: bind [::1]:54936");
    let handle = std::thread::spawn(move || {
        let (mut sock, _) = listener.accept().expect("ipv6 test: accept");
        let mut buf = [0u8; 4];
        sock.read_exact(&mut buf).expect("ipv6 test: read");
        sock.write_all(b"PONG").expect("ipv6 test: write");
        buf
    });
    let out = compile_and_run(
        r#"<?php
$cli = stream_socket_client("tcp://[::1]:54936");
echo is_resource($cli) ? "ok|" : "fail|";
fwrite($cli, "PING");
echo fread($cli, 4);
"#,
    );
    let read_buf = handle.join().expect("ipv6 test: join");
    assert_eq!(&read_buf, b"PING");
    assert_eq!(out, "ok|PONG");
}

/// Verifies compiled PHP output for stream socket client unresolvable host is false.
#[test]
fn test_stream_socket_client_unresolvable_host_is_false() {
    // An unresolvable host fails the connection like any bad address.
    let out = compile_and_run(
        r#"<?php $c = stream_socket_client("tcp://no-such-host.invalid:1234"); echo is_bool($c) ? "false" : "resource";"#,
    );
    assert_eq!(out, "false");
}

/// Verifies compiled PHP output for stream socket pair unsupported domain is false.
#[test]
fn test_stream_socket_pair_unsupported_domain_is_false() {
    // socketpair() refuses STREAM_PF_INET on every platform we target.
    // PHP's contract is `array|false`, so the return must be strictly
    // false (not an empty array) for === comparisons to work.
    let out = compile_and_run(
        r#"<?php
$pair = stream_socket_pair(STREAM_PF_INET, STREAM_SOCK_STREAM, 0);
echo gettype($pair);
echo "|";
echo ($pair === false) ? "strict_false" : "not_false";
"#,
    );
    assert_eq!(out, "boolean|strict_false");
}

/// Verifies compiled PHP output for stream socket pair round trip.
#[test]
fn test_stream_socket_pair_round_trip() {
    // Also a regression test for indexed reads of an array<resource>:
    // $pair[0] / $pair[1] must yield the stored descriptors, not the index.
    let out = compile_and_run(
        r#"<?php
$pair = stream_socket_pair(STREAM_PF_UNIX, STREAM_SOCK_STREAM, 0);
echo count($pair);
echo "|";
fwrite($pair[0], "ping");
echo fread($pair[1], 16);
echo "|";
fwrite($pair[1], "pong");
echo fread($pair[0], 16);
"#,
    );
    assert_eq!(out, "2|ping|pong");
}

/// Verifies compiled PHP output for stream socket get name udp.
#[test]
fn test_stream_socket_get_name_udp() {
    // Phase 5 audit: stream_socket_get_name on a UDP socket must format the
    // bound address as A.B.C.D:port, just like the TCP case. Both the local
    // (server) and peer (client) sides should report the bound port.
    let out = compile_and_run(
        r#"<?php
$srv = stream_socket_server("udp://127.0.0.1:54928");
echo stream_socket_get_name($srv, false);
echo "|";
$cli = stream_socket_client("udp://127.0.0.1:54928");
echo stream_socket_get_name($cli, true);
"#,
    );
    assert_eq!(out, "127.0.0.1:54928|127.0.0.1:54928");
}

/// Verifies compiled PHP output for stream socket get name unix.
#[test]
fn test_stream_socket_get_name_unix() {
    // Phase 5 audit: stream_socket_get_name on a Unix-domain socket must
    // surface the filesystem path, not garbage parsed out of a sockaddr_in.
    // Use a process-unique path so parallel tests do not collide.
    let out = compile_and_run(
        r#"<?php
$path = "/tmp/elephc_unix_getname_test.sock";
unlink($path);
$srv = stream_socket_server("unix://" . $path);
echo stream_socket_get_name($srv, false);
unlink($path);
"#,
    );
    assert_eq!(out, "/tmp/elephc_unix_getname_test.sock");
}

/// Verifies compiled PHP output for popen read mode.
#[test]
fn test_popen_read_mode() {
    let out = compile_and_run(
        r#"<?php
$p = popen("printf abc", "r");
echo fread($p, 16);
echo "|";
echo pclose($p);
"#,
    );
    assert_eq!(out, "abc|0");
}

/// Verifies compiled PHP output for opendir readdir iterates directory.
#[test]
fn test_opendir_readdir_iterates_directory() {
    let out = compile_and_run(
        r#"<?php
mkdir("sub");
file_put_contents("sub/alpha.txt", "a");
$d = opendir("sub");
$count = 0;
$found = 0;
while (($e = readdir($d)) !== false) {
    $count = $count + 1;
    if ($e === "alpha.txt") { $found = 1; }
}
closedir($d);
echo $count . ":" . $found;
"#,
    );
    assert_eq!(out, "3:1");
}

/// Verifies compiled PHP output for opendir invalid path returns false.
#[test]
fn test_opendir_invalid_path_returns_false() {
    let out = compile_and_run(
        r#"<?php
var_dump(opendir("/nonexistent/path/elephc-xyz") === false);
"#,
    );
    assert_eq!(out, "bool(true)\n");
}

/// Verifies compiled PHP output for readdir returns false at end of directory.
#[test]
fn test_readdir_returns_false_at_end_of_directory() {
    let out = compile_and_run(
        r#"<?php
mkdir("ed");
$d = opendir("ed");
$a = readdir($d);
$b = readdir($d);
$x = readdir($d);
closedir($d);
echo (is_string($a) ? "s" : "?");
echo (is_string($b) ? "s" : "?");
echo ($x === false ? "F" : "?");
"#,
    );
    assert_eq!(out, "ssF");
}

/// Verifies compiled PHP output for rewinddir restarts iteration.
#[test]
fn test_rewinddir_restarts_iteration() {
    let out = compile_and_run(
        r#"<?php
mkdir("rd");
$d = opendir("rd");
$first = readdir($d);
readdir($d);
$end = readdir($d);
rewinddir($d);
$again = readdir($d);
closedir($d);
echo ($end === false ? "1" : "0");
echo ($again === $first ? "1" : "0");
"#,
    );
    assert_eq!(out, "11");
}

/// Verifies compiled PHP output for closedir allows directory handle reuse.
///
/// Like PHP, a closed directory handle no longer satisfies `is_resource()`;
/// the reuse assertion is that a freshly opened handle still reads entries.
#[test]
fn test_closedir_allows_directory_handle_reuse() {
    let out = compile_and_run(
        r#"<?php
mkdir("cd");
$d1 = opendir("cd");
closedir($d1);
$d2 = opendir("cd");
$e = readdir($d2);
echo (is_resource($d2) ? "open|" : "?|");
closedir($d2);
echo (is_resource($d2) ? "?|" : "closed|");
echo (is_string($e) ? "ok" : "no");
"#,
    );
    assert_eq!(out, "open|closed|ok");
}

/// Verifies compiled PHP output for array literal of resources round trips.
#[test]
fn test_array_literal_of_resources_round_trips() {
    let out = compile_and_run(
        r#"<?php
$arr = [STDIN, STDOUT, STDERR];
echo $arr[0] . "|" . $arr[1] . "|" . $arr[2];
"#,
    );
    assert_eq!(out, "Resource id #1|Resource id #2|Resource id #3");
}

/// Verifies associative array literals preserve resource value metadata.
#[test]
fn test_assoc_array_literal_of_resources_round_trips() {
    let out = compile_and_run(
        r#"<?php
$arr = ["in" => STDIN, "out" => STDOUT, "err" => STDERR];
echo $arr["in"] . "|" . $arr["out"] . "|" . $arr["err"];
"#,
    );
    assert_eq!(out, "Resource id #1|Resource id #2|Resource id #3");
}

/// Verifies compiled PHP output for stream get meta data describes file stream.
#[test]
fn test_stream_get_meta_data_describes_file_stream() {
    let out = compile_and_run(
        r#"<?php
$f = fopen("meta.txt", "w");
$m = stream_get_meta_data($f);
echo "mode=" . $m["mode"];
echo " seekable=" . ($m["seekable"] ? "1" : "0");
echo " eof=" . ($m["eof"] ? "1" : "0");
echo " type=" . $m["stream_type"];
echo " wrap=" . $m["wrapper_type"];
echo " blocked=" . ($m["blocked"] ? "1" : "0");
echo " unread=" . $m["unread_bytes"];
echo " timed_out=" . ($m["timed_out"] ? "1" : "0");
fclose($f);
"#,
    );
    assert_eq!(
        out,
        "mode=w seekable=1 eof=0 type=STDIO wrap=plainfile blocked=1 unread=0 timed_out=0"
    );
}

/// Verifies `stream_get_meta_data()` reports php-src's shapes for php:// and dir streams.
///
/// Expected stdout is PHP 8.5's verbatim output for this program. elephc used to report
/// every seekable descriptor as a `plainfile`/`STDIO` stream, so `php://memory`,
/// `php://temp` (literal or runtime URL) and `opendir()` handles showed the wrong
/// `wrapper_type`, `stream_type`, `mode`, `uri` and key set, in a non-PHP key order. The
/// trailing `tmpfile()` reuses the closed temp stream's descriptor and must not inherit
/// its php:// origin.
#[test]
fn test_stream_get_meta_data_reports_php_memory_temp_and_dir_streams() {
    let out = compile_and_run(
        r#"<?php
$m = fopen('php://memory', 'w+');
var_dump(stream_get_meta_data($m));
fclose($m);
$u = $argc > 0 ? 'php://temp' : 'php://memory';
$t = fopen($u, 'r');
var_dump(stream_get_meta_data($t));
fclose($t);
$a = fopen('php://temp/maxmemory:64', 'a');
$am = stream_get_meta_data($a);
echo $am['stream_type'], '|', $am['mode'], "\n";
fclose($a);
$d = opendir('.');
var_dump(stream_get_meta_data($d));
closedir($d);
$f = tmpfile();
$fm = stream_get_meta_data($f);
echo $fm['wrapper_type'], '|', $fm['stream_type'], '|', implode(',', array_keys($fm)), "\n";
fclose($f);
"#,
    );
    assert_eq!(
        out,
        "array(9) {\n  [\"timed_out\"]=>\n  bool(false)\n  [\"blocked\"]=>\n  bool(true)\n  [\"eof\"]=>\n  bool(false)\n  \
         [\"wrapper_type\"]=>\n  string(3) \"PHP\"\n  [\"stream_type\"]=>\n  string(6) \"MEMORY\"\n  [\"mode\"]=>\n  \
         string(3) \"w+b\"\n  [\"unread_bytes\"]=>\n  int(0)\n  [\"seekable\"]=>\n  bool(true)\n  [\"uri\"]=>\n  \
         string(12) \"php://memory\"\n}\n\
         array(6) {\n  [\"wrapper_type\"]=>\n  string(3) \"PHP\"\n  [\"stream_type\"]=>\n  string(4) \"TEMP\"\n  \
         [\"mode\"]=>\n  string(2) \"rb\"\n  [\"unread_bytes\"]=>\n  int(0)\n  [\"seekable\"]=>\n  bool(true)\n  \
         [\"uri\"]=>\n  string(10) \"php://temp\"\n}\n\
         TEMP|a+b\n\
         array(8) {\n  [\"timed_out\"]=>\n  bool(false)\n  [\"blocked\"]=>\n  bool(true)\n  [\"eof\"]=>\n  bool(false)\n  \
         [\"wrapper_type\"]=>\n  string(9) \"plainfile\"\n  [\"stream_type\"]=>\n  string(3) \"dir\"\n  [\"mode\"]=>\n  \
         string(1) \"r\"\n  [\"unread_bytes\"]=>\n  int(0)\n  [\"seekable\"]=>\n  bool(true)\n}\n\
         plainfile|STDIO|timed_out,blocked,eof,wrapper_type,stream_type,mode,unread_bytes,seekable,uri\n"
    );
}

/// Verifies `fclose()` of a php://memory/temp stream forgets its origin in a CLI build.
///
/// Expected stdout is PHP 8.5's verbatim output for this program. The `_stream_origin`
/// stamp was only retired by the web-application close path, so in an ordinary build the
/// next descriptor to reuse the closed number (a `php://stdin` duplicate, a socket pair)
/// reported `MEMORY` / `TEMP` from `stream_get_meta_data()`.
#[test]
fn test_fclose_php_memory_does_not_leak_origin_to_reused_descriptor() {
    let out = compile_and_run(
        r#"<?php
$m = fopen('php://memory', 'w+');
fclose($m);
$in = fopen('php://stdin', 'r');
var_dump(stream_get_meta_data($in)['stream_type'] !== 'MEMORY');
fclose($in);
fclose(fopen('php://temp', 'r'));
$p = stream_socket_pair(STREAM_PF_UNIX, STREAM_SOCK_STREAM, STREAM_IPPROTO_IP);
var_dump(stream_get_meta_data($p[0])['stream_type'] !== 'TEMP');
"#,
    );
    assert_eq!(out, "bool(true)\nbool(true)\n");
}

/// Verifies `php://fd/N` failures return false with php-src's warning text.
///
/// The warning prefixes are PHP 8.5's verbatim text; the range limit printed after
/// "smaller than" is `getdtablesize()` and the unopened descriptor is the first closed
/// one at or above 3, so both vary by host and only their stable parts are asserted.
/// N = 4294967297 used to be truncated to `dup(1)` and succeed, and an unopened N used
/// to fail silently. Both the runtime and the literal spellings are covered.
#[test]
fn test_fopen_php_fd_out_of_range_and_unopened_warn_like_php() {
    let out = compile_and_run_capture(
        r#"<?php
for ($n = 3; $n < 20; $n++) {
    $h = @fopen("php://fd/$n", 'r');
    if ($h === false) {
        break;
    }
    fclose($h);
}
var_dump($n < 20);
var_dump(fopen("php://fd/$n", 'r'));
$big = $argc > 0 ? 'php://fd/4294967297' : 'x';
var_dump(fopen($big, 'w'));
var_dump(fopen('php://fd/4294967297', 'w'));
var_dump(@fopen("php://fd/$n", 'r'));
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "bool(true)\nbool(false)\nbool(false)\nbool(false)\nbool(false)\n");
    let range = "Warning: fopen(php://fd/4294967297): Failed to open stream: The file descriptors must be non-negative numbers smaller than ";
    assert_eq!(out.stderr.matches(range).count(), 2, "{}", out.stderr);
    let dup = "): Failed to open stream: Error duping file descriptor ";
    let errno = "; possibly it doesn't exist: [9]: Bad file descriptor";
    assert_eq!(out.stderr.matches(dup).count(), 1, "{}", out.stderr);
    assert_eq!(out.stderr.matches(errno).count(), 1, "{}", out.stderr);
}

/// Verifies `php://fd/N` parses N like php-src's `ZEND_STRTOL`, for runtime and literal URLs.
///
/// Expected stdout is PHP 8.5's verbatim output for this program, and the warning lines
/// are its verbatim text up to the host-dependent descriptor limit. php-src accepts
/// leading whitespace, a sign and leading zeros; a negative or overflowing N gets the
/// range warning, and a suffix that is not entirely a number gets the "must be specified
/// in the form" warning. The digit-only parser rejected `+1`, ` 1` and `-0`, sent 19+
/// digits to the generic warning, and the literal `php://fd/+1` stopped opening fd 1.
#[test]
fn test_fopen_php_fd_parses_like_strtol() {
    let out = compile_and_run_capture(
        r#"<?php
$urls = ['php://fd/+1', 'php://fd/ 1', "php://fd/\t+1", 'php://fd/0000000000000000000001', 'php://fd/-0',
    'php://fd/-1', 'php://fd/12345678901234567890123', 'php://fd/+', 'php://fd/ ', 'php://fd/1x'];
foreach ($urls as $i => $u) {
    $mode = $u === 'php://fd/-0' ? 'r' : 'w';
    $h = fopen($u, $mode);
    echo $i, ' ';
    var_dump($h !== false);
    if ($h !== false) {
        if ($mode === 'w') {
            fwrite($h, "[$i]\n");
        }
        fclose($h);
    }
}
var_dump(fopen('php://fd/+1', 'w') !== false);
var_dump(fopen('php://fd/-1', 'w'));
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "0 bool(true)\n[0]\n1 bool(true)\n[1]\n2 bool(true)\n[2]\n3 bool(true)\n[3]\n4 bool(true)\n\
         5 bool(false)\n6 bool(false)\n7 bool(false)\n8 bool(false)\n9 bool(false)\nbool(true)\nbool(false)\n"
    );
    let range = "): Failed to open stream: The file descriptors must be non-negative numbers smaller than ";
    assert_eq!(out.stderr.matches("Warning: fopen(php://fd/-1").count(), 2, "{}", out.stderr);
    assert_eq!(out.stderr.matches(range).count(), 3, "{}", out.stderr);
    for url in ["php://fd/+", "php://fd/ ", "php://fd/1x"] {
        let form = format!(
            "Warning: fopen({url}): Failed to open stream: php://fd/ stream must be specified in the form php://fd/<orig fd>"
        );
        assert_eq!(out.stderr.matches(&form).count(), 1, "{url}: {}", out.stderr);
    }
}

/// Verifies a throwing wrapper read closes its hidden file_get_contents() handle.
///
/// Without exceptional cleanup, repeated caught failures fill all 256 wrapper handle
/// slots, so the final plain wrapper open fails even though each throw was handled.
#[test]
fn test_file_get_contents_wrapper_read_throw_releases_handle() {
    let out = compile_and_run(
        r#"<?php
class ThrowReadW {
    public function stream_open($p, $m, $o, &$op): bool { return true; }
    public function stream_read($n): string { throw new RuntimeException("boom"); }
    public function stream_eof(): bool { return false; }
    public function stream_close(): void {}
}
stream_wrapper_register("throwread", "ThrowReadW");
$caught = 0;
for ($i = 0; $i < 260; $i++) {
    try { file_get_contents("throwread://x"); } catch (Throwable $e) { $caught++; }
}
class GoodReadW {
    public function stream_open($p, $m, $o, &$op): bool { return true; }
    public function stream_read($n): string { return "ok"; }
    public function stream_eof(): bool { return true; }
    public function stream_close(): void {}
}
stream_wrapper_register("goodread", "GoodReadW");
$stream = fopen("goodread://x", "r");
var_dump(is_resource($stream));
var_dump($caught);
if (is_resource($stream)) { fclose($stream); }
"#,
    );
    assert_eq!(out.trim_end(), "bool(true)\nint(260)");
}

/// A throwing close retires the accumulated bytes the wrapper read can no longer return.
#[test]
fn test_file_get_contents_wrapper_close_throw_retires_output() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ThrowClosingWrapper {
    private bool $done = false;
    public function stream_open($path, $mode, $options, &$opened): bool { return true; }
    public function stream_read(int $count): string { $this->done = true; return 'wrapper-content'; }
    public function stream_eof(): bool { return $this->done; }
    public function stream_close(): void { throw new RuntimeException('close'); }
}
stream_wrapper_register('throwclosing', 'ThrowClosingWrapper');
for ($i = 0; $i < 9; $i++) {
    try { file_get_contents('throwclosing://x'); }
    catch (RuntimeException $error) { echo $error->getMessage(), '|'; }
}
stream_wrapper_unregister('throwclosing');
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "close|".repeat(9));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Both read modes retire the grown accumulation when a later wrapper read throws.
#[test]
fn test_stream_get_contents_late_wrapper_throw_retires_grown_buffer() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ThrowLateRead {
    private int $reads = 0;
    public function stream_open($path, $mode, $options, &$opened): bool { return true; }
    public function stream_read(int $count): string {
        if (++$this->reads === 21) { throw new RuntimeException('read'); }
        return str_repeat('x', $count);
    }
    public function stream_eof(): bool { return false; }
    public function stream_close(): void {}
}
stream_wrapper_register('throwlateread', 'ThrowLateRead');
try { file_get_contents('throwlateread://x'); }
catch (RuntimeException $error) { echo $error->getMessage(), '|'; }
$stream = fopen('throwlateread://x', 'r');
try { stream_get_contents($stream, 100000); }
catch (RuntimeException $error) { echo $error->getMessage(), '|'; }
finally { fclose($stream); }
stream_wrapper_unregister('throwlateread');
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "read|read|");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies wrapper metadata keeps its saved URI and the actual fopen mode.
///
/// The wrapper metadata buffers are per handle slot, so a saved array must not alias
/// them when the slot is reused, and a writable wrapper must not report "rb".
#[test]
fn test_stream_get_meta_data_wrapper_keeps_uri_and_mode() {
    let out = compile_and_run(
        r#"<?php
class MetaW {
    public function stream_open($p, $m, $o, &$op): bool { return true; }
    public function stream_read($n): string { return ""; }
    public function stream_eof(): bool { return true; }
    public function stream_close(): void {}
}
stream_wrapper_register("metaw", "MetaW");
$first = fopen("metaw://first", "w");
$saved = stream_get_meta_data($first);
fclose($first);
$second = fopen("metaw://second", "a+");
$current = stream_get_meta_data($second);
echo $saved["uri"], "|", $saved["mode"], "|", $current["uri"], "|", $current["mode"];
fclose($second);
"#,
    );
    assert_eq!(out, "metaw://first|w|metaw://second|a+");
}

/// Verifies compiled PHP output for stream get meta data reports eof consistently with feof.
#[test]
fn test_stream_get_meta_data_reports_eof_consistently_with_feof() {
    let out = compile_and_run(
        r#"<?php
file_put_contents("meta2.txt", "ab");
$f = fopen("meta2.txt", "r");
fread($f, 10);
fread($f, 10);
$m = stream_get_meta_data($f);
echo ($m["eof"] ? "eof" : "no");
echo ":";
echo ($m["eof"] === feof($f) ? "consistent" : "differ");
fclose($f);
"#,
    );
    assert_eq!(out, "eof:consistent");
}

/// Verifies compiled PHP output for readdir loop collects results into array.
#[test]
fn test_readdir_loop_collects_results_into_array() {
    // Regression: appending a string|false value to an array inside a loop
    // re-ran the indexed-to-mixed conversion every iteration, corrupting the
    // already-boxed earlier elements.
    let out = compile_and_run(
        r#"<?php
mkdir("collectdir");
file_put_contents("collectdir/x.txt", "1");
$d = opendir("collectdir");
$names = [];
while (($e = readdir($d)) !== false) { $names[] = $e; }
closedir($d);
echo count($names);
echo is_string($names[0]) ? "s" : "?";
echo is_string($names[1]) ? "s" : "?";
echo is_string($names[2]) ? "s" : "?";
"#,
    );
    assert_eq!(out, "3sss");
}

/// Verifies compiled PHP output for stream select detects ready socket.
#[test]
fn test_stream_select_detects_ready_socket() {
    let out = compile_and_run(
        r#"<?php
$pair = stream_socket_pair(1, 1, 0);
$a = $pair[0];
$b = $pair[1];
fwrite($a, "ping");
$r1 = [$b]; $w1 = []; $e1 = [];
$n1 = stream_select($r1, $w1, $e1, 0, 0);
$r2 = [$a]; $w2 = []; $e2 = [];
$n2 = stream_select($r2, $w2, $e2, 0, 0);
echo "n1=" . $n1 . " r1=" . count($r1) . " n2=" . $n2 . " r2=" . count($r2);
"#,
    );
    assert_eq!(out, "n1=1 r1=1 n2=0 r2=0");
}

/// Verifies compiled PHP output for stream select compacts to ready subset.
#[test]
fn test_stream_select_compacts_to_ready_subset() {
    let out = compile_and_run(
        r#"<?php
$p1 = stream_socket_pair(1, 1, 0);
$p2 = stream_socket_pair(1, 1, 0);
fwrite($p1[0], "x");
$r = [$p1[1], $p2[1]];
$w = [];
$e = [];
$n = stream_select($r, $w, $e, 0, 0);
echo $n . ":" . count($r);
"#,
    );
    assert_eq!(out, "1:1");
}

/// Verifies `stream_select()` accepts `null` for a descriptor set, PHP's usual idiom for the
/// write and except sets, and a `?array` set that holds `null` or an array at run time. A null
/// set reached the runtime as the null sentinel, which was read as an array header: exit 139.
#[test]
fn test_stream_select_accepts_null_descriptor_sets() {
    let out = compile_and_run(
        r#"<?php
$p = stream_socket_pair(1, 1, 0);
fwrite($p[0], "x");
$r = [$p[1]]; $w = null; $e = null;
$n1 = stream_select($r, $w, $e, 0, 0);
$r2 = null; $w2 = [$p[0]]; $e2 = null;
$n2 = stream_select($r2, $w2, $e2, 0, 0);
$w3 = $argc > 5 ? [$p[0]] : null;
$r3 = [$p[1]]; $e3 = null;
$n3 = stream_select($r3, $w3, $e3, 0, 0);
$w4 = $argc > 0 ? [$p[0]] : null;
$r4 = [$p[1]]; $e4 = null;
$n4 = stream_select($r4, $w4, $e4, 0, 0);
echo $n1, ":", count($r), ":", $w === null ? "null" : "set", " ", $n2, ":", count($w2), ":", $r2 === null ? "null" : "set",
    " ", $n3, ":", count($r3), ":", $w3 === null ? "null" : "set", " ", $n4, ":", count($r4), ":", count($w4), "\n";
"#,
    );
    assert_eq!(out, "1:1:null 1:1:null 1:1:null 2:1:1\n");
}

/// Verifies compiled PHP output for stream bucket append then pop in order.
#[test]
fn test_stream_bucket_append_then_pop_in_order() {
    // Phase 11 B4 v2: stream_bucket_append actually appends to the
    // brigade's _buckets indexed-array property; stream_bucket_make_writeable
    // actually pops the head. With three appends and three pops in a row
    // we should observe FIFO order matching what PHP's bucket brigade
    // semantics guarantee.
    let out = compile_and_run(
        r#"<?php
$m = fopen("php://memory", "r+");
$brigade = new stdClass();
stream_bucket_append($brigade, stream_bucket_new($m, "alpha"));
stream_bucket_append($brigade, stream_bucket_new($m, "beta"));
stream_bucket_append($brigade, stream_bucket_new($m, "gamma"));
while (true) {
    $b = stream_bucket_make_writeable($brigade);
    if (is_null($b)) break;
    echo "[" . $b->data . "]";
}
echo "|done";
fclose($m);
"#,
    );
    assert_eq!(out, "[alpha][beta][gamma]|done");
}

/// Verifies prepend order and brigade growth beyond the initial bucket-array capacity.
#[test]
fn test_stream_bucket_prepend_then_pop_in_reverse_insertion_order() {
    let out = compile_and_run(
        r#"<?php
$m = fopen("php://memory", "r+");
$brigade = new stdClass();
stream_bucket_prepend($brigade, stream_bucket_new($m, "alpha"));
stream_bucket_prepend($brigade, stream_bucket_new($m, "beta"));
stream_bucket_prepend($brigade, stream_bucket_new($m, "gamma"));
stream_bucket_prepend($brigade, stream_bucket_new($m, "delta"));
stream_bucket_prepend($brigade, stream_bucket_new($m, "epsilon"));
stream_bucket_prepend($brigade, stream_bucket_new($m, "zeta"));
while (true) {
    $b = stream_bucket_make_writeable($brigade);
    if (is_null($b)) break;
    echo "[" . $b->data . "]";
}
echo "|done";
fclose($m);
"#,
    );
    assert_eq!(out, "[zeta][epsilon][delta][gamma][beta][alpha]|done");
}

/// Verifies compiled PHP output for user filter 4arg brigade dispatch.
#[test]
fn test_user_filter_4arg_brigade_dispatch() {
    // Phase 11 B4 v2: when a user filter class's filter() method has 4
    // parameters, the runtime dispatcher seeds an input brigade with one
    // bucket (the just-read stream bytes), calls
    // `filter($in, $out, &$consumed, $closing)`, then walks the output
    // brigade's `_buckets` indexed-array and concatenates each
    // `$bucket->data` string into the post-filter buffer.
    //
    // Simplest end-to-end check: a "pass-through" filter that pops the
    // input bucket and appends it to the output brigade. The fread()
    // result is the original file bytes routed through the brigade
    // pipeline.
    let out = compile_and_run(
        r#"<?php
class PassThrough {
    public function filter($in, $out, $consumed, $closing): int {
        $b = stream_bucket_make_writeable($in);
        stream_bucket_append($out, $b);
        return 2;  // PSFS_PASS_ON
    }
}
stream_filter_register("pass.test", "PassThrough");
$path = tempnam(sys_get_temp_dir(), "elephc_brigade_e2e_");
file_put_contents($path, "hello brigade");
$f = fopen($path, "r");
stream_filter_append($f, "pass.test");
$content = fread($f, 64);
echo $content;
fclose($f);
unlink($path);
"#,
    );
    assert_eq!(out, "hello brigade");
}

/// Verifies compiled PHP output for user filter 4arg brigade transforms via while loop.
#[test]
fn test_user_filter_4arg_brigade_transforms_via_while_loop() {
    // Regression for two pre-existing Mixed bugs that blocked the canonical
    // PHP brigade-filter idiom (both fixed alongside this test):
    //   1. `while ($b = stream_bucket_make_writeable($in))` — the loop
    //      condition evaluates a Mixed(object) for truthiness;
    //      __rt_mixed_cast_bool used to treat tag-6 (object) as falsy, so the
    //      loop body never ran.
    //   2. `strtoupper($b->data)` — strtoupper/strtolower read a Mixed operand
    //      via a bare emit_expr and left a boxed cell in x0 with stale string
    //      registers, yielding an empty result; they now route through
    //      emit_string_arg (coerce_to_string → __rt_mixed_cast_string).
    // Together they make a transforming 4-arg brigade filter round-trip.
    let out = compile_and_run(
        r#"<?php
class UpBrigade {
    public $context;
    public function filter($in, $out, &$consumed, $closing): int {
        while ($b = stream_bucket_make_writeable($in)) {
            $b->data = strtoupper($b->data);
            $consumed += $b->datalen;
            stream_bucket_append($out, $b);
        }
        return PSFS_PASS_ON;
    }
}
stream_filter_register("up.brigade", "UpBrigade");
$w = fopen("php://temp", "w+");
stream_filter_append($w, "up.brigade", STREAM_FILTER_WRITE);
fwrite($w, "hello brigade");
rewind($w);
echo fread($w, 64);
"#,
    );
    assert_eq!(out, "HELLO BRIGADE");
}

/// Verifies compiled PHP output for mixed object is truthy.
#[test]
fn test_mixed_object_is_truthy() {
    // Regression: a Mixed cell holding an object (tag 6) must be truthy in a
    // boolean context, matching PHP. __rt_mixed_cast_bool previously fell
    // through to the falsy default for tag 6 (only int/string/float/bool/
    // array/resource were handled). A Mixed(null) stays falsy.
    let out = compile_and_run(
        r#"<?php
class C { public $x = 1; }
function mk(): mixed { return new C(); }
function nope(): mixed { return null; }
$o = mk();
echo ($o ? "obj-truthy" : "obj-falsy");
$n = nope();
echo ($n ? "|null-truthy" : "|null-falsy");
"#,
    );
    assert_eq!(out, "obj-truthy|null-falsy");
}

/// Verifies compiled PHP output for fopen http content emits content length header.
#[test]
#[ignore = "test is reliable standalone but flakes in parallel sweep (port-binding race); the underlying Content-Length emission is verified by ad-hoc Ruby + standalone elephc runs — see the http_build_request.rs commit body for the reproduction"]
fn test_fopen_http_content_emits_content_length_header() {
    // Phase 11 B2 polish: when $ctx['http']['content'] is set, the request
    // line carries a `Content-Length: <N>\r\n` header so the receiving
    // server knows how many body bytes to read. (The earlier B2 commit
    // landed the body append but left the Content-Length emission stubbed
    // with a TEMPORARILY-DISABLED branch on ARM64; this verifies the
    // re-enabled path puts the right bytes on the wire.)
    let (_server, port) = spawn_http_echo_server();
    let out = compile_and_run(
        &r#"<?php
stream_context_set_option(stream_context_get_default(), "http", "method", "POST");
stream_context_set_option(stream_context_get_default(), "http", "content", "hello body");
$f = fopen("http://127.0.0.1:PHP_TEST_PORT/", "r");
$req = stream_get_contents($f);
fclose($f);
// The echo server replays the request headers (bytes up to the blank
// line) as the response body. Substr-based search instead of strpos
// to dodge any `!== false` quirks on Mixed return values.
$found = false;
$needle = "Content-Length: 10";
$nlen = strlen($needle);
for ($i = 0; $i + $nlen <= strlen($req); $i++) {
    if (substr($req, $i, $nlen) === $needle) { $found = true; break; }
}
echo $found ? "ok" : "MISS:" . strlen($req);
"#
        .replace("PHP_TEST_PORT", &port.to_string()),
    );
    assert_eq!(out, "ok");
}

/// Verifies compiled PHP output for stream context set default returns resource.
#[test]
fn test_stream_context_set_default_returns_resource() {
    let out = compile_and_run(
        r#"<?php
$r = stream_context_set_default(["http" => ["method" => "POST"]]);
echo is_resource($r) ? "resource" : "no";
"#,
    );
    assert_eq!(out, "resource");
}

/// Verifies compiled PHP output for stream context set params returns true.
#[test]
fn test_stream_context_set_params_returns_true() {
    let out = compile_and_run(
        r#"<?php
$ctx = stream_context_create();
echo stream_context_set_params($ctx, []) ? "ok" : "FAIL";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies compiled PHP output for stream resolve include path existing and missing.
#[test]
fn test_stream_resolve_include_path_existing_and_missing() {
    let out = compile_and_run(
        r#"<?php
$r = stream_resolve_include_path("/tmp");
$miss = stream_resolve_include_path("/non/existent/xyz");
echo (is_string($r) ? "s" : "n") . "|" . ($miss === false ? "f" : "x");
"#,
    );
    assert_eq!(out, "s|f");
}

/// Verifies compiled PHP output for fopen http user agent in request.
#[test]
fn test_fopen_http_user_agent_in_request() {
    let (_server, port) = spawn_http_echo_server();
    let out = compile_and_run(
        &r#"<?php
stream_context_set_option(stream_context_get_default(), "http", "user_agent", "MyApp/2.0");
$f = fopen("http://127.0.0.1:PHP_TEST_PORT/", "r");
$req = stream_get_contents($f);
fclose($f);
$needle = "User-Agent: MyApp/2.0";
$nlen = strlen($needle);
$found = false;
for ($i = 0; $i + $nlen <= strlen($req); $i++) {
    if (substr($req, $i, $nlen) === $needle) { $found = true; break; }
}
echo $found ? "ok" : "MISS";
"#
        .replace("PHP_TEST_PORT", &port.to_string()),
    );
    assert_eq!(out, "ok");
}

/// Verifies compiled PHP output for fopen http protocol version 1 1.
#[test]
fn test_fopen_http_protocol_version_1_1() {
    let (_server, port) = spawn_http_echo_server();
    let out = compile_and_run(
        &r#"<?php
stream_context_set_option(stream_context_get_default(), "http", "protocol_version", "1.1");
$f = fopen("http://127.0.0.1:PHP_TEST_PORT/", "r");
$req = stream_get_contents($f);
fclose($f);
$needle = "HTTP/1.1";
$nlen = strlen($needle);
$found = false;
for ($i = 0; $i + $nlen <= strlen($req); $i++) {
    if (substr($req, $i, $nlen) === $needle) { $found = true; break; }
}
echo $found ? "ok" : "MISS";
"#
        .replace("PHP_TEST_PORT", &port.to_string()),
    );
    assert_eq!(out, "ok");
}

/// Verifies compiled PHP output for fopen php fd n writes to descriptor.
#[test]
fn test_fopen_php_fd_n_writes_to_descriptor() {
    let out = compile_and_run(
        r#"<?php
$f = fopen("php://fd/1", "w");
fwrite($f, "fd-route");
fclose($f);
"#,
    );
    assert_eq!(out, "fd-route");
}

/// Verifies compiled PHP output for fopen http request fulluri in request line.
#[test]
fn test_fopen_http_request_fulluri_in_request_line() {
    let (_server, port) = spawn_http_echo_server();
    let out = compile_and_run(
        &r#"<?php
stream_context_set_option(stream_context_get_default(), "http", "request_fulluri", "1");
$f = fopen("http://127.0.0.1:PHP_TEST_PORT/path", "r");
$req = stream_get_contents($f);
fclose($f);
$needle = "GET http://127.0.0.1:PHP_TEST_PORT/path HTTP/1.0";
$nlen = strlen($needle);
$found = false;
for ($i = 0; $i + $nlen <= strlen($req); $i++) {
    if (substr($req, $i, $nlen) === $needle) { $found = true; break; }
}
echo $found ? "ok" : "MISS";
"#
        .replace("PHP_TEST_PORT", &port.to_string()),
    );
    assert_eq!(out, "ok");
}

/// Verifies opendir()/readdir()/rewinddir()/closedir() on a registered userspace
/// wrapper dispatch to dir_opendir/dir_readdir/dir_rewinddir/dir_closedir (vtable
/// slots 19-22) through a synthetic handle fd, with object state (the read
/// cursor) persisting across the readdir() calls and surviving a rewinddir().
#[test]
fn test_opendir_readdir_wrapper_dispatch() {
    let out = compile_and_run(
        r#"<?php
class MyDir {
    public $context;
    public $pos = 0;
    public function dir_opendir($path, $options): bool {
        $this->pos = 0;
        return true;
    }
    public function dir_readdir(): string {
        $names = ["a.txt", "b.txt"];
        if ($this->pos >= 2) {
            return "";
        }
        $n = $names[$this->pos];
        $this->pos = $this->pos + 1;
        return $n;
    }
    public function dir_rewinddir(): bool {
        $this->pos = 0;
        return true;
    }
    public function dir_closedir(): bool {
        echo "closed\n";
        return true;
    }
}
stream_wrapper_register("mydir", "MyDir");
$dh = opendir("mydir://x");
while (($f = readdir($dh)) !== false) {
    echo "$f\n";
}
rewinddir($dh);
$g = readdir($dh);
echo "rewound:$g\n";
closedir($dh);
echo "done\n";
"#,
    );
    assert_eq!(out, "a.txt\nb.txt\nrewound:a.txt\nclosed\ndone\n");
}

/// A registered wrapper that does not implement dir_opendir makes opendir()
/// return false (the matched-but-failed path) rather than a directory handle.
#[test]
fn test_opendir_wrapper_without_dir_opendir_returns_false() {
    let out = compile_and_run(
        r#"<?php
class NoDir {
    public $context;
    public function stream_open($path, $mode, $options, &$opened): bool {
        return true;
    }
}
stream_wrapper_register("ndir", "NoDir");
$dh = opendir("ndir://x");
if ($dh === false) {
    echo "false\n";
} else {
    echo "opened\n";
}
"#,
    );
    assert_eq!(out, "false\n");
}

/// chown()/chgrp() with an integer uid/gid on a registered userspace wrapper
/// dispatch to the wrapper's stream_metadata($path, STREAM_META_OWNER/GROUP,
/// $value) (vtable slot 14) instead of libc chown(2).
#[test]
fn test_chown_chgrp_int_wrapper_dispatch() {
    let out = compile_and_run(
        r#"<?php
class MetaWrapper {
    public $context;
    public function stream_metadata(string $path, int $option, mixed $value): bool {
        echo "meta:" . $option . ":" . $value . "\n";
        return true;
    }
}
stream_wrapper_register("metaw", "MetaWrapper");
$a = chown("metaw://x", 1000);
$b = chgrp("metaw://y", 2000);
echo ($a ? "ok" : "no") . "\n";
echo ($b ? "ok" : "no") . "\n";
"#,
    );
    assert_eq!(out, "meta:3:1000\nmeta:5:2000\nok\nok\n");
}

/// chown()/chgrp() with a STRING user/group name on a registered userspace wrapper
/// dispatch to stream_metadata($path, STREAM_META_OWNER_NAME/GROUP_NAME, $value)
/// (vtable slot 14) with the name boxed as a mixed value, instead of libc
/// getpwnam/getgrnam. A non-wrapper path keeps the libc name-resolving helpers.
#[test]
fn test_chown_chgrp_name_wrapper_dispatch() {
    let out = compile_and_run(
        r#"<?php
class NameWrapper {
    public $context;
    public function stream_metadata(string $path, int $option, mixed $value): bool {
        echo "meta:" . $option . ":" . $value . "\n";
        return true;
    }
}
stream_wrapper_register("namew", "NameWrapper");
$a = chown("namew://x", "www-data");
$b = chgrp("namew://y", "staff");
echo ($a ? "ok" : "no") . "\n";
echo ($b ? "ok" : "no") . "\n";
"#,
    );
    assert_eq!(out, "meta:2:www-data\nmeta:4:staff\nok\nok\n");
}

/// touch() on a registered userspace wrapper dispatches to
/// stream_metadata($path, STREAM_META_TOUCH, [mtime, atime]); the value is a
/// 2-element int array. A non-wrapper path keeps libc touch.
#[test]
fn test_touch_wrapper_dispatch() {
    let out = compile_and_run(
        r#"<?php
class TouchW {
    public $context;
    public function stream_metadata(string $path, int $option, mixed $value): bool {
        echo "opt=" . $option . " n=" . count($value) . " m=" . $value[0] . " a=" . $value[1] . "\n";
        return true;
    }
}
stream_wrapper_register("touchw", "TouchW");
$r = touch("touchw://f", 100, 200);
echo ($r ? "ok" : "no") . "\n";
"#,
    );
    assert_eq!(out, "opt=1 n=2 m=100 a=200\nok\n");
}

/// Regression: two `stream_context_create` calls in one program must
/// assemble. The no-options clear path previously used a fixed
/// `scc_store_zero` label that was defined twice (once per call), so any
/// program creating more than one context failed to assemble.
#[test]
fn test_stream_context_create_twice_assembles() {
    let out = compile_and_run(
        r#"<?php
$a = stream_context_create([]);
$b = stream_context_create([]);
echo "ok";
"#,
    );
    assert_eq!(out, "ok");
}

/// A stream-context `notification` closure must fire STREAM_NOTIFY_FAILURE
/// (code 9) when an `http://` connection is refused. Connecting to
/// 127.0.0.1:1 (a closed port) is refused immediately, so `__rt_http_open`
/// reaches its failure path and invokes the captured callback through its
/// descriptor invoker (the offset-56 invoker contract). This is the
/// deterministic, network-free end-to-end test for the whole capture →
/// global → fire-shim → invoker → closure-body path. CONNECT (2) and
/// COMPLETED (8) are validated against a live server during development; they
/// share the same shim and differ only by the milestone code immediate.
#[test]
fn test_stream_notification_callback_fires_failure_on_refused_connection() {
    let out = compile_and_run(
        r#"<?php
$ctx = stream_context_create([], ['notification' => function($code, $sev, $msg, $mc, $bt, $bm) {
    echo "N" . $code . ";";
}]);
$f = fopen('http://127.0.0.1:1/', 'r');
echo $f === false ? "closed" : "open";
"#,
    );
    assert_eq!(out, "N9;closed");
}

/// v1 captures only a literal closure / first-class-callable `notification`
/// value. A string function-name callback is not a callable descriptor (no
/// invoker at offset 56), so it is not fired and the global is cleared
/// instead; the refused open must still complete without crashing.
#[test]
fn test_stream_notification_string_callback_not_fired_in_v1() {
    let out = compile_and_run(
        r#"<?php
function my_notify($code) { echo "S" . $code; }
$ctx = stream_context_create([], ['notification' => 'my_notify']);
$f = fopen('http://127.0.0.1:1/', 'r');
echo $f === false ? "ok" : "bad";
"#,
    );
    assert_eq!(out, "ok");
}

/// A later `stream_context_create` whose params array lacks `notification`
/// clears the global callback, so a subsequent failed `http://` open fires
/// nothing (single-global context model). Verifies the clear-on-no-callback
/// path in `capture_notification_callback`.
#[test]
fn test_stream_notification_callback_cleared_by_later_context() {
    let out = compile_and_run(
        r#"<?php
$a = stream_context_create([], ['notification' => function($code) { echo "A" . $code; }]);
$b = stream_context_create([], ['other' => 1]);
$f = fopen('http://127.0.0.1:1/', 'r');
echo $f === false ? "ok" : "bad";
"#,
    );
    assert_eq!(out, "ok");
}

/// Replacing and clearing ambient options and captured descriptors retires each former owner.
#[test]
fn test_stream_context_ambient_replacement_retires_options_and_callbacks() {
    let out = compile_and_run_with_heap_debug(r#"<?php
for ($i = 0; $i < 9; $i++) {
    $context = stream_context_create([], ['notification' => function($code) use ($i) { echo $i; }]);
    stream_context_set_params($context, ['other' => 1]);
    unset($context);
}
stream_context_create(null, ['other' => 1]);
echo 'done';
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "done");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A callback can clear its ambient registration while it still uses captured state.
#[test]
fn test_stream_notification_keeps_captures_after_clearing_itself() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class NotificationCapture {
    public string $word = 'callback';
    public function __destruct() { echo 'retired|'; }
}
function installNotification(): void {
    $capture = new NotificationCapture();
    stream_context_create(null, ['notification' => function($code) use ($capture) {
        stream_context_create(null, ['other' => 1]);
        echo $capture->word, '|';
    }]);
}
installNotification();
$file = fopen('http://127.0.0.1:1/', 'r');
echo $file === false ? 'closed' : 'open';
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "callback|retired|closed");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `stream_context_set_params` must also capture a `notification` closure into
/// the global so a later refused `http://` open fires STREAM_NOTIFY_FAILURE.
#[test]
fn test_stream_notification_callback_via_set_params() {
    let out = compile_and_run(
        r#"<?php
$ctx = stream_context_create([]);
stream_context_set_params($ctx, ['notification' => function($code) { echo "P" . $code . ";"; }]);
$f = fopen('http://127.0.0.1:1/', 'r');
echo $f === false ? "closed" : "open";
"#,
    );
    assert_eq!(out, "P9;closed");
}

/// Named source order evaluates and roots the params hash before the context expression.
/// Callback discovery must follow the staged ownership values back to that literal hash.
#[test]
fn test_stream_notification_callback_survives_wrapped_named_params() {
    let out = compile_and_run(
        r#"<?php
$ctx = stream_context_set_params(
    params: ['notification' => function($code) { echo "W" . $code . ";"; }],
    context: stream_context_create()
);
$f = fopen('http://127.0.0.1:1/', 'r');
echo $f === false ? "closed" : "open";
"#,
    );
    assert_eq!(out, "W9;closed");
}

/// A userspace wrapper whose `stream_cast()` (vtable slot 10) returns a real
/// underlying socket fd becomes select()-able: `stream_select` resolves the
/// synthetic wrapper fd to that real fd (STREAM_CAST_FOR_SELECT) and reports it
/// ready once data arrives. The wrapper connects to a same-process server
/// inside `stream_open`, and the server side writes to make it readable.
#[test]
fn test_stream_select_wrapper_stream_cast_detects_ready() {
    let out = compile_and_run(
        r#"<?php
class SockW {
    public $context;
    public $inner;
    public function stream_open($path, $mode, $options, &$opened): bool {
        $this->inner = stream_socket_client("tcp://127.0.0.1:55050");
        return $this->inner !== false;
    }
    public function stream_cast($cast_as) { return $this->inner; }
    public function stream_eof(): bool { return false; }
    public function stream_read(int $n): string { return ""; }
}
stream_wrapper_register("sockw", "SockW");
$srv = stream_socket_server("tcp://127.0.0.1:55050");
$w = fopen("sockw://x", "r");
$conn = stream_socket_accept($srv);
fwrite($conn, "ping");
$r = [$w]; $wr = []; $e = [];
$n = stream_select($r, $wr, $e, 1, 0);
echo "n=" . $n . " kept=" . count($r);
"#,
    );
    assert_eq!(out, "n=1 kept=1");
}

/// Rejected wrapper casts and compacted Mixed slots are released while a ready stream stays live.
#[test]
fn test_stream_select_retires_cast_results_and_dropped_slots() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class SelectDiscardMixed {
    public $context;
    public function stream_open($path, $mode, $options, &$opened): bool { return true; }
    public function stream_cast(int $mode): mixed { return str_repeat("mixed", 100 + $mode); }
}
class SelectDiscardString extends SelectDiscardMixed {
    public function stream_cast(int $mode): string { return str_repeat("raw", 100 + $mode); }
}
stream_wrapper_register("discardmixed", "SelectDiscardMixed");
stream_wrapper_register("discardstring", "SelectDiscardString");
$mixed = fopen("discardmixed://x", "r");
$string = fopen("discardstring://x", "r");
$file = tmpfile();
fwrite($file, "ready");
rewind($file);
$read = [$mixed, $string, $file]; $write = []; $except = [];
echo stream_select($read, $write, $except, 0), "|", count($read), "|", fread($read[0], 5);
fclose($mixed); fclose($string); fclose($file);
unset($mixed, $string, $file, $read, $write, $except);
stream_wrapper_unregister("discardmixed");
stream_wrapper_unregister("discardstring");
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "1|1|ready", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A userspace wrapper that does not implement `stream_cast` cannot be
/// represented as a select()-able descriptor, so `stream_select` excludes its
/// synthetic fd (matching PHP) and drops it from the ready set without crashing.
#[test]
fn test_stream_select_wrapper_without_stream_cast_excluded() {
    let out = compile_and_run(
        r#"<?php
class NoCast {
    public $context;
    public function stream_open($path, $mode, $options, &$opened): bool { return true; }
    public function stream_eof(): bool { return false; }
    public function stream_read(int $n): string { return ""; }
}
stream_wrapper_register("nocast", "NoCast");
$w = fopen("nocast://x", "r");
$r = [$w]; $wr = []; $e = [];
$n = stream_select($r, $wr, $e, 0, 0);
echo "n=" . $n . " kept=" . count($r);
"#,
    );
    assert_eq!(out, "n=0 kept=0");
}

/// Verifies `fread()` of a payload larger than the 64 KiB concat scratch buffer returns the whole
/// string AND leaves the stream-handle table intact, so the following `fclose()` still sees a
/// valid resource. Before the reservation fix the read ran past `_concat_buf` into the adjacent
/// BSS globals and `fclose()` failed with a bogus TypeError.
#[test]
fn test_fread_larger_than_concat_scratch_keeps_stream_table_intact() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
$payload = str_repeat("0123456789", 10000);
file_put_contents("big_fread.bin", $payload);
$f = fopen("big_fread.bin", "r");
$data = fread($f, 100000);
echo strlen($data), "|", substr($data, 0, 5), "|", substr($data, -5), "|";
echo ($data === $payload ? "same" : "DIFF"), "|";
echo (is_resource($f) ? "res" : "broken"), "|";
fclose($f);
unlink("big_fread.bin");
echo "closed";
"#,
    );
    assert_eq!(out, "100000|01234|56789|same|res|closed");
}

/// Verifies `stream_get_contents()` drains a stream larger than the 64 KiB concat scratch buffer
/// into one contiguous, byte-exact result through the growable reservation.
#[test]
fn test_stream_get_contents_larger_than_concat_scratch() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
$payload = str_repeat("abcdefghij", 10000);
file_put_contents("big_sgc.bin", $payload);
$f = fopen("big_sgc.bin", "r");
$data = stream_get_contents($f);
fclose($f);
unlink("big_sgc.bin");
echo strlen($data), "|", ($data === $payload ? "same" : "DIFF");
"#,
    );
    assert_eq!(out, "100000|same");
}

/// Verifies the bounded `stream_get_contents($f, $length)` form also honours a cap larger than the
/// 64 KiB concat scratch buffer without overrunning it.
#[test]
fn test_stream_get_contents_bounded_larger_than_concat_scratch() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
$payload = str_repeat("abcdefghij", 10000);
file_put_contents("big_sgc_b.bin", $payload);
$f = fopen("big_sgc_b.bin", "r");
$data = stream_get_contents($f, 70000);
fclose($f);
unlink("big_sgc_b.bin");
echo strlen($data), "|", ($data === substr($payload, 0, 70000) ? "same" : "DIFF");
"#,
    );
    assert_eq!(out, "70000|same");
}

/// Verifies `fgets()` returns a line longer than the 64 KiB concat scratch buffer intact: the line
/// accumulator grows into owned heap storage instead of writing past `_concat_buf`.
#[test]
fn test_fgets_line_larger_than_concat_scratch() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
$w = fopen("big_line.txt", "w");
fwrite($w, "first\n");
fwrite($w, str_repeat("Z", 200000));
fwrite($w, "\nlast\n");
fclose($w);
$f = fopen("big_line.txt", "r");
$a = fgets($f);
$b = fgets($f);
$c = fgets($f);
fclose($f);
unlink("big_line.txt");
echo rtrim($a), "|", strlen($b), "|", substr($b, 0, 3), "|", rtrim($c);
"#,
    );
    assert_eq!(out, "first|200001|ZZZ|last");
}

/// Verifies `stream_get_line()` honours a byte budget larger than the 64 KiB concat scratch
/// buffer, returning the full delimiter-stripped line from the reserved destination.
#[test]
fn test_stream_get_line_budget_larger_than_concat_scratch() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
$long = str_repeat("Q", 150000);
file_put_contents("big_sgl.txt", $long . "|tail");
$f = fopen("big_sgl.txt", "r");
$a = stream_get_line($f, 200000, "|");
$b = stream_get_line($f, 200000, "|");
fclose($f);
unlink("big_sgl.txt");
echo strlen($a), "|", substr($a, 0, 3), "|", $b;
"#,
    );
    assert_eq!(out, "150000|QQQ|tail");
}

/// Verifies a wrapper declaring the PHP manual's `stream_read(): string|false` returns its
/// actual bytes.
///
/// A wrapper method is called through the ABI its own return type produces: `: string` hands
/// back the raw pointer/length pair, while the manual's union has codegen representation
/// `Mixed` and hands back a single boxed cell. The runtime helper read the pair either way, so
/// the documented signature yielded the right LENGTH and the wrong bytes — `fread()` answered
/// five spaces where PHP answers "hello". Every other wrapper test in this file declares
/// `: string`, so the suite pinned the limitation and not one of them could fail on this.
#[test]
fn test_wrapper_stream_read_declared_string_or_false_returns_its_bytes() {
    let out = compile_and_run(
        r#"<?php
class UnionReadW {
    public $context;
    private $data = "hello world";
    private $pos = 0;
    public function stream_open($p, $m, $o, &$op): bool { return true; }
    public function stream_read(int $count): string|false {
        if ($this->pos >= strlen($this->data)) { return false; }
        $chunk = substr($this->data, $this->pos, $count);
        $this->pos = $this->pos + strlen($chunk);
        return $chunk;
    }
    public function stream_eof(): bool { return $this->pos >= strlen($this->data); }
}
stream_wrapper_register("unionread", "UnionReadW");
$f = fopen("unionread://x", "r");
echo "[", fread($f, 5), "][", fread($f, 6), "]";
fclose($f);
"#,
    );
    assert_eq!(out, "[hello][ world]");
}

/// Verifies a wrapper declaring the manual's `dir_readdir(): string|false` yields its entries
/// and stops on `false`.
///
/// Same boxed-return mismatch as the read slot above, and the reason `examples/dir-wrapper`
/// used to declare `: string` and signal the end of the directory with an empty string: that
/// spelling is not PHP's, and reference php loops forever on it because `"" !== false`.
#[test]
fn test_wrapper_dir_readdir_declared_string_or_false_ends_on_false() {
    let out = compile_and_run(
        r#"<?php
class UnionDirW {
    public $context;
    private $entries = ["alpha.txt", "beta.md"];
    private $pos = 0;
    public function dir_opendir($path, $options): bool { $this->pos = 0; return true; }
    public function dir_readdir(): string|false {
        if ($this->pos >= count($this->entries)) { return false; }
        $name = $this->entries[$this->pos];
        $this->pos = $this->pos + 1;
        return $name;
    }
    public function dir_rewinddir(): bool { $this->pos = 0; return true; }
    public function dir_closedir(): bool { return true; }
}
stream_wrapper_register("uniondir", "UnionDirW");
$dh = opendir("uniondir://x");
while (($entry = readdir($dh)) !== false) { echo "[", $entry, "]"; }
rewinddir($dh);
echo "|", readdir($dh);
closedir($dh);
"#,
    );
    assert_eq!(out, "[alpha.txt][beta.md]|alpha.txt");
}

/// Verifies the boxed return path releases the cell without freeing the string it hands back.
///
/// `__rt_mixed_cast_string` routes an already-persisted payload through `__rt_str_persist`,
/// which DUPLICATES it — but takes a concat temporary over IN PLACE and returns that same
/// pointer. Releasing the box afterwards would then free the entry name being returned, so the
/// box is retagged as a scalar first and only its own storage is released. A method returning a
/// concatenation is what makes that difference observable.
#[test]
fn test_wrapper_boxed_return_of_a_concatenation_survives_the_box_release() {
    let out = compile_and_run(
        r#"<?php
class ConcatDirW {
    public $context;
    private $names = ["one", "two", "three"];
    private $pos = 0;
    public function dir_opendir($path, $options): bool { $this->pos = 0; return true; }
    public function dir_readdir(): string|false {
        if ($this->pos >= count($this->names)) { return false; }
        $name = "e-" . $this->names[$this->pos] . ".txt";
        $this->pos = $this->pos + 1;
        return $name;
    }
    public function dir_closedir(): bool { return true; }
}
stream_wrapper_register("concatdir", "ConcatDirW");
$dh = opendir("concatdir://x");
while (($entry = readdir($dh)) !== false) { echo "[", $entry, "]"; }
closedir($dh);
"#,
    );
    assert_eq!(out, "[e-one.txt][e-two.txt][e-three.txt]");
}

/// Verifies the raw-pair path still works, so the conversion is selected and not applied to
/// everything.
///
/// The boxed path is chosen by a per-class mask, and a mask that was always set would pass
/// every test above while breaking every wrapper that declares `: string` — the spelling all
/// the other tests in this file use.
#[test]
fn test_wrapper_stream_read_declared_string_still_uses_the_raw_pair() {
    let out = compile_and_run(
        r#"<?php
class PlainReadW {
    public $context;
    private $data = "abcdef";
    private $pos = 0;
    public function stream_open($p, $m, $o, &$op): bool { return true; }
    public function stream_read(int $count): string {
        $chunk = substr($this->data, $this->pos, $count);
        $this->pos = $this->pos + strlen($chunk);
        return $chunk;
    }
    public function stream_eof(): bool { return $this->pos >= strlen($this->data); }
}
stream_wrapper_register("plainread", "PlainReadW");
$f = fopen("plainread://x", "r");
echo "[", fread($f, 3), "][", fread($f, 3), "]";
fclose($f);
"#,
    );
    assert_eq!(out, "[abc][def]");
}

/// Issue #506, raised in review: a stream wrapper's `mkdir()` receives PHP's real `$mode` and
/// `$options`, not two zeros.
///
/// Both trailing arguments used to be hard-coded, so a wrapper could see neither the
/// requested permissions nor that recursive creation was asked for. Measured against a
/// userland wrapper on the host PHP 8.5.10:
///
/// ```text
/// mkdir("w://d")                mkdir($path, 511, 8)
/// mkdir("w://d", 0700)          mkdir($path, 448, 8)
/// mkdir("w://d", 0700, true)    mkdir($path, 448, 9)
/// ```
///
/// The options word is `STREAM_REPORT_ERRORS` (8), which `mkdir()` always sets, plus
/// `STREAM_MKDIR_RECURSIVE` (1) when requested — the `8`, not a `0`, is the part that a
/// hard-coded zero got wrong even for a one-argument call.
#[test]
fn test_user_wrapper_mkdir_receives_mode_and_options() {
    let out = compile_and_run(
        r#"<?php
class PathOp {
    public function mkdir(string $path, int $mode, int $options): bool {
        echo "M(", $path, ",", $mode, ",", $options, ")";
        return true;
    }
}
stream_wrapper_register("pathop", "PathOp");
mkdir("pathop://dir");
mkdir("pathop://dir", 0700);
mkdir("pathop://dir", 0700, true);
"#,
    );
    assert_eq!(
        out,
        "M(pathop://dir,511,8)M(pathop://dir,448,8)M(pathop://dir,448,9)"
    );
}

/// Issue #1739: repeated `stream_context_set_option()` calls on the same wrapper must not
/// leak the nested options hash. The helper retains the sub-hash so `__rt_hash_set`'s
/// overwrite-decref cannot free the entry the context still references; on linux-x86_64
/// that retain must pass the pointer in `__rt_incref`'s input register (`rax`), not in the
/// SysV argument register `rdi`.
///
/// The process-lifetime context stays live at exit, so the heap is never literally empty;
/// the regression instead compares the live set after one call against five calls — it must
/// not grow. The x86_64 register setup itself is pinned by
/// `stream_context_set_option_4::tests::test_stream_context_set_option_4_x86_64_retains_use_incref_input_register`.
#[test]
fn test_stream_context_set_option_nested_hash_retain_does_not_leak() {
    /// Builds a fixture that writes the same option `iterations` times and echoes the last
    /// value, so a successful read-back proves the nested hash survived the overwrites.
    fn fixture(iterations: usize) -> String {
        format!(
            "<?php\n\
             $ctx = stream_context_create([\"http\" => [\"method\" => \"GET\"]]);\n\
             for ($i = 0; $i < {iterations}; $i++) {{\n\
                 stream_context_set_option($ctx, \"http\", \"header\", \"X-Test: \" . $i);\n\
             }}\n\
             $opts = stream_context_get_options($ctx);\n\
             echo ($opts[\"http\"][\"header\"] ?? \"missing\"), \"\\n\";\n"
        )
    }

    /// Reads the `(live_blocks, live_bytes)` pair from a heap-debug leak summary.
    fn live_set(stderr: &str) -> (u64, u64) {
        let summary = stderr
            .lines()
            .find(|line| line.starts_with("HEAP DEBUG: leak summary:"))
            .unwrap_or_else(|| panic!("no heap-debug leak summary in:\n{stderr}"));
        let field = |name: &str| -> u64 {
            summary
                .split_whitespace()
                .find_map(|token| token.strip_prefix(name))
                .and_then(|value| value.parse().ok())
                .unwrap_or_else(|| panic!("missing {name} in: {summary}"))
        };
        (field("live_blocks="), field("live_bytes="))
    }

    let single = compile_and_run_with_heap_debug(&fixture(1));
    let repeated = compile_and_run_with_heap_debug(&fixture(5));
    assert!(single.success, "{}", single.stderr);
    assert!(repeated.success, "{}", repeated.stderr);
    assert_eq!(single.stdout, "X-Test: 0\n");
    assert_eq!(repeated.stdout, "X-Test: 4\n");
    assert_eq!(
        live_set(&single.stderr),
        live_set(&repeated.stderr),
        "repeated stream_context_set_option() calls grew the live heap"
    );
}

/// Wrapper discovery snapshots live registrations and keeps names after unregister frees them.
#[test]
fn test_stream_get_wrappers_includes_registered_protocols() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class WrapperDiscovery {}
stream_wrapper_register('discoveryone', 'WrapperDiscovery');
stream_wrapper_register('discoverytwo', 'WrapperDiscovery');
$list = stream_get_wrappers();
var_dump(in_array('discoveryone', $list, true), in_array('discoverytwo', $list, true));
stream_wrapper_unregister('discoveryone');
stream_wrapper_unregister('discoverytwo');
var_dump(in_array('discoveryone', stream_get_wrappers(), true), in_array('discoveryone', $list, true));
unset($list);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "bool(true)\nbool(true)\nbool(false)\nbool(true)\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Filter discovery includes userspace names and wildcard patterns as independent string copies.
#[test]
fn test_stream_get_filters_includes_registered_patterns() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class FilterDiscovery extends php_user_filter {
    public function filter($in, $out, &$consumed, bool $closing): int { return PSFS_PASS_ON; }
}

stream_filter_register('discoveryfilter', 'FilterDiscovery');
stream_filter_register('discoveryfilter.*', 'FilterDiscovery');
$filters = stream_get_filters();
var_dump(in_array('discoveryfilter', $filters, true), in_array('discoveryfilter.*', $filters, true));
unset($filters);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "bool(true)\nbool(true)\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Runtime filter names use the same builtin transforms as literal append and prepend calls.
#[test]
fn test_stream_filter_dynamic_builtin_names() {
    let out = compile_and_run(r#"<?php
function readDynamicBuiltinFilter(string $name, bool $prepend): void {
    $stream = fopen('php://temp', 'w+');
    fwrite($stream, 'AbC'); rewind($stream);
    if ($prepend) { stream_filter_prepend($stream, $name, STREAM_FILTER_READ); }
    else { stream_filter_append($stream, $name, STREAM_FILTER_READ); }
    echo stream_get_contents($stream), '|';
    fclose($stream);
}
readDynamicBuiltinFilter('string.tolower', false);
readDynamicBuiltinFilter('string.toupper', true);
readDynamicBuiltinFilter('string.rot13', false);
"#);
    assert_eq!(out, "abc|ABC|NoP|");
}

/// PHP standard-stream wrappers own duplicates, so closing them preserves the process streams.
#[test]
fn test_php_standard_stream_handles_close_independently() {
    let out = compile_and_run_with_heap_debug(r#"<?php
$input = fopen('php://stdin', 'rb');
echo (int)(get_resource_id($input) !== get_resource_id(STDIN)), '|';
fclose($input);
$output = fopen('php://stdout', 'wb');
fclose($output);
$error = fopen('php://stderr', 'wb');
fclose($error);
echo get_resource_type(STDIN), ':', get_resource_type(STDOUT), ':', get_resource_type(STDERR);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "1|stream:stream:stream");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
/// Stream creation and reads retire fresh filename and handle argument copies independently.
#[test]
fn test_stream_fresh_arguments_do_not_alias_results() {
    let out = compile_and_run_with_heap_debug(r#"<?php
$path = tempnam(sys_get_temp_dir(), 'stream-owner-');
try {
    for ($i = 0; $i < 4; $i++) {
        $stream = fopen(substr('x' . $path, 1), 'w+');
        fwrite($stream, 'value');
        rewind($stream);
        echo stream_get_contents($stream), '|';
        fclose($stream);
    }
} finally { unlink($path); }
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "value|".repeat(4));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies `file_get_contents()` drains a registered user wrapper instead of only opening it.
#[test]
fn test_file_get_contents_user_wrapper_reads_content() {
    let out = compile_and_run(
        r#"<?php
class FgcContentWrapper {
    public string $data = "wrapper-content";
    public int $pos = 0;
    public function stream_open($path, $mode, $options, &$opened): bool { return true; }
    public function stream_read(int $count): string {
        $chunk = substr($this->data, $this->pos, $count);
        $this->pos += strlen($chunk);
        return $chunk;
    }
    public function stream_eof(): bool { return $this->pos >= strlen($this->data); }
    public function stream_close(): void {}
}
stream_wrapper_register("fgccontent", "FgcContentWrapper");
echo file_get_contents("fgccontent://x"), "|";
"#,
    );
    assert_eq!(out, "wrapper-content|");
}

/// A synchronous stream-notification exception must retire the native argument array.
#[test]
fn test_stream_notification_callback_unwind_releases_arguments() {
    let source = r#"<?php
$ctx = stream_context_create([], ['notification' => function($code, $sev, $msg, $mc, $bt, $bm) {
    throw new Exception("notification");
}]);
for ($i = 0; $i < (int)$argv[1]; $i++) {
    try {
        @fopen('http://127.0.0.1:1/', 'r');
    } catch (Exception $error) {
        echo $error->getMessage(), "|";
        unset($error);
    }
}
unset($ctx, $i);
stream_context_create([], ['other' => 1]);
echo "done";
"#;
    let counts = ["0", "1", "6"];
    let outputs = compile_and_run_with_heap_debug_per_argv(source, &[&["0"], &["1"], &["6"]]);
    let summaries: Vec<_> = outputs.iter().zip(counts).map(|(result, calls)| {
        assert!(result.success, "{}", result.stderr);
        assert_eq!(result.stdout, format!("{}done", "notification|".repeat(calls.parse().unwrap())));
        result.stderr.lines().find(|line| line.starts_with("HEAP DEBUG: leak summary:")).unwrap()
    }).collect();
    assert!(summaries.iter().all(|summary| *summary == summaries[0]), "{summaries:?}");
}

/// Releases raw and boxed by-reference writes and protects distinct slots across nested opens.
#[test]
fn test_native_wrapper_open_owners_survive_nested_calls_and_throw() {
    let output = compile_and_run_with_heap_debug(r#"<?php
class MemoirNestedOpenOwner {
    public static bool $opening_child = false;
    public static mixed $child = null;
    public string $path = "";
    public function stream_open(string $path, string $mode, int $options, ?string &$opened): bool {
        $this->path = $path;
        $opened = strtoupper($path);
        if ($path === "memoirprobe://throw") { throw new Exception("open"); }
        if (!self::$opening_child) {
            self::$opening_child = true;
            self::$child = fopen("memoirprobe://inner", "r");
            self::$opening_child = false;
        }
        return true;
    }
    public function stream_read(int $length): string { return $this->path; }
    public function stream_close(): void {}
    public function __destruct() { echo "drop:", $this->path, "\n"; }
}
class MemoirTypedOpenOwner {
    public function stream_open(string $path, string $mode, int $options, string &$opened): bool {
        $opened = strtoupper($path);
        echo $opened, "\n";
        return true;
    }
}
stream_wrapper_register("memoirprobe", "MemoirNestedOpenOwner");
stream_wrapper_register("memoirtyped", "MemoirTypedOpenOwner");
for ($i = 0; $i < 3; $i++) {
    try { fopen("memoirprobe://throw", "r"); }
    catch (Exception $error) { echo $error->getMessage(), "\n"; unset($error); }
    $outer = fopen("memoirprobe://outer", "r");
    $child = MemoirNestedOpenOwner::$child;
    echo fread($outer, 30), "\n", fread($child, 30), "\n";
    fclose($outer);
    fclose($child);
    MemoirNestedOpenOwner::$child = null;
    unset($outer, $child);
    $typed = fopen("memoirtyped://open", "r");
    fclose($typed);
    unset($typed);
}
"#);
    assert!(output.success, "{}", output.stderr);
    assert_eq!(
        output.stdout,
        "drop:memoirprobe://throw\nopen\nmemoirprobe://outer\nmemoirprobe://inner\ndrop:memoirprobe://outer\ndrop:memoirprobe://inner\nMEMOIRTYPED://OPEN\n".repeat(3),
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Releases native directory receivers before catches on open and close.
#[test]
fn test_native_wrapper_directory_retires_receivers_on_throw() {
    let output = compile_and_run_with_heap_debug(r#"<?php
class MemoirDirectoryOwner {
    public string $path = "";
    public function dir_opendir(string $path, int $options): bool {
        $this->path = $path;
        if ($path === "memoirprobe://open") { throw new Exception("open"); }
        return true;
    }
    public function dir_closedir(): void { throw new Exception("close"); }
    public function __destruct() { echo "drop:", $this->path, "\n"; }
}
stream_wrapper_register("memoirprobe", "MemoirDirectoryOwner");
for ($i = 0; $i < 3; $i++) {
    try { opendir("memoirprobe://open"); }
    catch (Exception $error) { echo $error->getMessage(), "\n"; unset($error); }
    $handle = opendir("memoirprobe://close");
    try { closedir($handle); }
    catch (Exception $error) {
        echo $error->getMessage(), ":", is_resource($handle) ? "live\n" : "closed\n";
        unset($error);
    }
    unset($handle);
}
"#);
    assert!(output.success, "{}", output.stderr);
    assert_eq!(
        output.stdout,
        "drop:memoirprobe://open\nopen\ndrop:memoirprobe://close\nclose:closed\n".repeat(3),
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Borrowed and throwing string callbacks leave their live cells intact and retire detached owners.
#[test]
fn test_native_wrapper_string_results_survive_borrowed_and_throwing_casts() {
    let output = compile_and_run_with_heap_debug(r#"<?php
class MemoirThrowingStringResult {
    public function __toString(): string { throw new Exception("cast"); }
    public function __destruct() { echo "result-drop|"; }
}
class MemoirRetirementStringResult {
    public function __toString(): string { return strtoupper("released"); }
    public function __destruct() { throw new Exception("retire"); }
}
class MemoirWrapperResultOwner {
    public mixed $entry = null;
    public static bool $retire_throws = false;
    public function stream_open(string $path, string $mode, int $options): bool { return true; }
    public function dir_opendir(string $path, int $options): bool {
        $this->entry = strtoupper($path);
        return true;
    }
    public function stream_read(int $length): mixed {
        if (self::$retire_throws) { return new MemoirRetirementStringResult(); }
        return new MemoirThrowingStringResult();
    }
    public function dir_readdir(): mixed {
        if ($this->entry === "MEMOIRCELL://THROW") {
            return new MemoirThrowingStringResult();
        }
        return $this->entry;
    }
    public function stream_close(): void {}
    public function dir_closedir(): void {}
}
stream_wrapper_register("memoircell", "MemoirWrapperResultOwner");
$file = fopen("memoircell://file", "r");
$directory = opendir("memoircell://entry");
$throwing = opendir("memoircell://throw");
for ($i = 0; $i < 3; $i++) {
    echo readdir($directory), "|";
    try { fread($file, 3); }
    catch (Exception $error) { echo $error->getMessage(), "|"; unset($error); }
    MemoirWrapperResultOwner::$retire_throws = true;
    try { fread($file, 4); }
    catch (Exception $error) { echo $error->getMessage(), "|"; unset($error); }
    MemoirWrapperResultOwner::$retire_throws = false;
    try { readdir($throwing); }
    catch (Exception $error) { echo $error->getMessage(), "|"; unset($error); }
}
fclose($file);
closedir($directory);
closedir($throwing);
unset($file, $directory, $throwing);
"#);
    assert!(output.success, "{}", output.stderr);
    assert_eq!(
        output.stdout,
        "MEMOIRCELL://ENTRY|result-drop|cast|retire|result-drop|cast|".repeat(3),
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Releases discarded wrapper returns using the callback's native ownership and result shape.
#[test]
fn test_native_wrapper_discarded_callbacks_release_owned_results() {
    let output = compile_and_run_with_heap_debug(r#"<?php
class MemoirIgnoredResult {
    public function __construct(public string $name) {}
    public function __destruct() { echo $this->name, "|"; }
}
class MemoirIgnoredStream {
    public mixed $context;
    public function stream_open(string $path, string $mode, int $options): bool { return true; }
}
class MemoirIgnoredStringClose extends MemoirIgnoredStream {
    public function stream_close(): string { return strtoupper("ignored string"); }
}
class MemoirIgnoredClosureClose extends MemoirIgnoredStream {
    public function stream_close(): Closure {
        $capture = new MemoirIgnoredResult("capture");
        return function () use ($capture) { return $capture; };
    }
}
class MemoirIgnoredReferenceClose extends MemoirIgnoredStream {
    public mixed $result = null;
    public function &stream_close(): mixed {
        $this->result = new MemoirIgnoredResult("reference");
        return $this->result;
    }
}
class MemoirIgnoredDirectory {
    public mixed $context;
    public function dir_opendir(string $path, int $options): bool { return true; }
    public function dir_rewinddir(): MemoirIgnoredResult { return new MemoirIgnoredResult("rewind"); }
    public function dir_closedir(): mixed { return new MemoirIgnoredResult("close"); }
}
stream_wrapper_register("memoirtext", "MemoirIgnoredStringClose");
stream_wrapper_register("memoirclosure", "MemoirIgnoredClosureClose");
stream_wrapper_register("memoirref", "MemoirIgnoredReferenceClose");
stream_wrapper_register("memoirdir", "MemoirIgnoredDirectory");
for ($i = 0; $i < 3; $i++) {
    $stream = fopen("memoirtext://a", "r");
    fclose($stream);
    unset($stream);
    $stream = fopen("memoirclosure://a", "r");
    fclose($stream);
    unset($stream);
    $stream = fopen("memoirref://a", "r");
    fclose($stream);
    unset($stream);
    $directory = opendir("memoirdir://a");
    rewinddir($directory);
    closedir($directory);
    unset($directory);
    echo "done|";
}
"#);
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "capture|reference|rewind|close|done|".repeat(3));
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Converts dynamic callback returns to PHP truth values and retires each owner.
#[test]
fn test_native_wrapper_set_option_consumes_return_owners() {
    let output = compile_and_run_with_heap_debug(r#"<?php
class OptionOwner {
    public function __destruct() { echo "drop|"; }
}
class MixedOptionsWrapper {
    public mixed $context;
    public function stream_open(string $path, string $mode, int $options): bool { return true; }
    public function stream_set_option(int $option, int $arg1, ?int $arg2): mixed {
        return $arg1 === 0 ? false : new OptionOwner();
    }
}
class StringOptionsWrapper {
    public mixed $context;
    public function stream_open(string $path, string $mode, int $options): bool { return true; }
    public function stream_set_option(int $option, int $arg1, ?int $arg2): string {
        return $arg1 === 0 ? strtoupper("0") : strtoupper("yes");
    }
}
stream_wrapper_register("mixedoptions", MixedOptionsWrapper::class);
stream_wrapper_register("stringoptions", StringOptionsWrapper::class);
$mixed = fopen("mixedoptions://a", "r");
$string = fopen("stringoptions://a", "r");
for ($i = 0; $i < 3; $i++) {
    echo stream_set_blocking($mixed, false) ? "T|" : "F|";
    echo stream_set_blocking($mixed, true) ? "T|" : "F|";
    echo stream_set_blocking($string, false) ? "T|" : "F|";
    echo stream_set_blocking($string, true) ? "T|" : "F|";
}
fclose($mixed);
fclose($string);
unset($mixed, $string);
"#);
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "F|drop|T|F|T|".repeat(3));
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Retires rejected stat owners and preserves a valid borrowed stat result.
#[test]
fn test_native_wrapper_stat_retires_invalid_return_owners() {
    let output = compile_and_run_with_heap_debug(r#"<?php
class RejectedStatOwner {
    public function __destruct() { echo "drop|"; }
}
class InvalidStatWrapper {
    public mixed $context;
    public function stream_open(string $path, string $mode, int $options): bool { return true; }
    public function stream_stat(): string { return strtoupper("invalid result"); }
    public function url_stat(string $path, int $flags): mixed { return new RejectedStatOwner(); }
}
class ValidStatWrapper {
    public mixed $context;
    public mixed $info = null;
    public function stream_open(string $path, string $mode, int $options): bool {
        $this->info = ["size" => 17];
        return true;
    }
    public function stream_stat(): mixed { return $this->info; }
}
class ReferenceStatWrapper extends ValidStatWrapper {
    public function &stream_stat(): mixed { return $this->info; }
}
stream_wrapper_register("invalidstattest", InvalidStatWrapper::class);
stream_wrapper_register("validstattest", ValidStatWrapper::class);
stream_wrapper_register("refstattest", ReferenceStatWrapper::class);
$invalid = fopen("invalidstattest://a", "r");
$valid = fopen("validstattest://a", "r");
$reference = fopen("refstattest://a", "r");
for ($i = 0; $i < 3; $i++) {
    echo fstat($invalid) === false ? "fd-false|" : "fd-other|";
    echo file_exists("invalidstattest://x" . $i) ? "url-true|" : "url-false|";
    echo fstat($reference) === false ? "ref-false|" : "ref-other|";
    $result = fstat($valid);
    echo $result["size"], "|";
    unset($result);
}
fclose($invalid);
fclose($valid);
fclose($reference);
unset($invalid, $valid, $reference);
"#);
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "fd-false|drop|url-false|ref-false|17|".repeat(3));
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Releasing the last stream alias invokes stream_close once, before the next statement.
#[test]
fn test_native_wrapper_stream_closes_at_the_last_alias() {
    let output = compile_and_run_with_heap_debug(include_str!("../../fixtures/wrapper_stream_last_alias.php"));
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "still-open|close|drop|after|".repeat(3));
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// A reentrant closedir releases the table entry while the active readdir still owns its receiver.
#[test]
fn test_native_wrapper_directory_keeps_the_active_read_receiver() {
    let output = compile_and_run_with_heap_debug(include_str!("../../fixtures/wrapper_directory_read_receiver.php"));
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "before|close|after|drop|ENTRY|".repeat(3));
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Read, write and seek prohibit a nested manual close and release that restriction on throw.
#[test]
fn test_native_wrapper_protects_active_operations_from_manual_close() {
    let output = compile_and_run_with_heap_debug(include_str!("../../fixtures/wrapper_stream_active_close.php"));
    assert!(output.success, "{}", output.stderr);
    assert_eq!(
        output.stdout,
        "blocked-read|read|blocked-write|2|blocked-seek|0|close|drop|ok|".repeat(3),
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Default directories survive local unset, then retire on replacement, explicit close or shutdown.
#[test]
fn test_native_default_directory_owns_the_last_open() {
    let output = compile_and_run_with_heap_debug(include_str!("../../fixtures/wrapper_default_directory.php"));
    assert!(output.success, "{}", output.stderr);
    assert_eq!(
        output.stdout,
        "A1|B1|rewind|B1|close:A|drop:A|close:B|drop:B|close:C|drop:C|No resource supplied|end|drop:D|close:D|",
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}
