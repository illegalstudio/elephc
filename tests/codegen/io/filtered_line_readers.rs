//! Purpose:
//! Regression tests for read filters on line-oriented readers: `fgets`, `fgetcsv`, `fscanf`,
//! and `stream_get_line` must consume the same filtered read-ahead buffer as `fread`/`fgetc`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Expected outputs are PHP 8.5's for the same fixtures (run with `E_DEPRECATED` hidden,
//!   since PHP 8.5 deprecates `fgetcsv()` without an explicit `$escape`).
//! - Fixtures run in their own test directory, so relative file names stay unique per test.

use super::*;

/// Every line reader sees read-filtered bytes: built-in 1:1 filters, a length-changing
/// base64 decoder, and a user filter, next to fgetc()/fread() on fresh handles.
#[test]
fn test_line_readers_apply_read_filters() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
class rf_upper_filter extends php_user_filter {
    public function filter($in, $out, &$consumed, bool $closing): int {
        while ($bucket = stream_bucket_make_writeable($in)) {
            $bucket->data = strtoupper($bucket->data);
            $consumed += $bucket->datalen;
            stream_bucket_append($out, $bucket);
        }
        return PSFS_PASS_ON;
    }
}
stream_filter_register("rf.upper", "rf_upper_filter");
$f = "rf_lines.txt";
$cases = [
    ["string.toupper", "abc\ndef\nghi"],
    ["string.rot13", "abc\ndef\nghi\n"],
    ["convert.base64-decode", base64_encode("line1\nline2\nline3\n")],
    ["rf.upper", "abc\ndef\nghi"],
];
foreach ($cases as [$filter, $data]) {
    file_put_contents($f, $data);
    foreach (["fgets", "fgetcsv", "stream_get_line", "fscanf", "fgetc", "fread"] as $fn) {
        $h = fopen($f, "r");
        stream_filter_append($h, $filter, STREAM_FILTER_READ);
        $acc = [];
        for ($i = 0; $i < 3; $i++) {
            switch ($fn) {
                case "fgets": $r = fgets($h); break;
                case "fgetcsv": $r = fgetcsv($h); break;
                case "stream_get_line": $r = stream_get_line($h, 100, "\n"); break;
                case "fscanf": $r = fscanf($h, "%s"); break;
                case "fgetc": $r = fgetc($h); break;
                default: $r = fread($h, 4);
            }
            $acc[] = json_encode($r);
        }
        echo $filter, " ", $fn, ": ", implode(" ", $acc), "\n";
        fclose($h);
    }
}
unlink($f);
"#,
    );
    assert_eq!(
        out,
        r#"string.toupper fgets: "ABC\n" "DEF\n" "GHI"
string.toupper fgetcsv: ["ABC"] ["DEF"] ["GHI"]
string.toupper stream_get_line: "ABC" "DEF" "GHI"
string.toupper fscanf: ["ABC"] ["DEF"] ["GHI"]
string.toupper fgetc: "A" "B" "C"
string.toupper fread: "ABC\n" "DEF\n" "GHI"
string.rot13 fgets: "nop\n" "qrs\n" "tuv\n"
string.rot13 fgetcsv: ["nop"] ["qrs"] ["tuv"]
string.rot13 stream_get_line: "nop" "qrs" "tuv"
string.rot13 fscanf: ["nop"] ["qrs"] ["tuv"]
string.rot13 fgetc: "n" "o" "p"
string.rot13 fread: "nop\n" "qrs\n" "tuv\n"
convert.base64-decode fgets: "line1\n" "line2\n" "line3\n"
convert.base64-decode fgetcsv: ["line1"] ["line2"] ["line3"]
convert.base64-decode stream_get_line: "line1" "line2" "line3"
convert.base64-decode fscanf: ["line1"] ["line2"] ["line3"]
convert.base64-decode fgetc: "l" "i" "n"
convert.base64-decode fread: "line" "1\nli" "ne2\n"
rf.upper fgets: "ABC\n" "DEF\n" "GHI"
rf.upper fgetcsv: ["ABC"] ["DEF"] ["GHI"]
rf.upper stream_get_line: "ABC" "DEF" "GHI"
rf.upper fscanf: ["ABC"] ["DEF"] ["GHI"]
rf.upper fgetc: "A" "B" "C"
rf.upper fread: "ABC\n" "DEF\n" "GHI"
"#
    );
    let _ = fs::remove_dir_all(&dir);
}

/// fgets/fread/fgetc/stream_get_line/stream_get_contents interleave on one filtered handle;
/// feof(), ftell(), rewind(), fseek() (SEEK_SET and SEEK_CUR), a stream_get_contents()
/// offset, stream_filter_remove() mid-stream, and fd reuse after fclose() follow PHP.
#[test]
fn test_mixed_filtered_reads_share_one_buffer() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
$f = "rf_mixed.txt";
file_put_contents($f, "abc\ndef\nghi\njkl");
$h = fopen($f, "r");
stream_filter_append($h, "string.toupper", STREAM_FILTER_READ);
echo json_encode(fgets($h)), " ", json_encode(fread($h, 2)), " ", json_encode(fgets($h)), " ";
echo json_encode(fgetc($h)), " ", json_encode(stream_get_line($h, 10, "\n")), " ", json_encode(stream_get_contents($h)), "\n";
fclose($h);
$h = fopen($f, "r");
stream_filter_append($h, "string.toupper", STREAM_FILTER_READ);
while (($l = fgets($h)) !== false) { echo json_encode($l), " eof=", var_export(feof($h), true), "\n"; }
echo "end eof=", var_export(feof($h), true), "\n";
fclose($h);
$h = fopen($f, "r");
stream_filter_append($h, "string.toupper", STREAM_FILTER_READ);
echo json_encode(fgets($h)), " tell=", ftell($h), "\n";
rewind($h);
echo "rewind: ", json_encode(fgets($h)), " tell=", ftell($h), "\n";
fseek($h, 8);
echo "fseek 8: ", json_encode(fgets($h)), "\n";
fseek($h, 0); fgets($h); fseek($h, 1, SEEK_CUR);
echo "SEEK_CUR 1: ", json_encode(fgets($h)), "\n";
echo "offset 4: ", json_encode(stream_get_contents($h, -1, 4)), "\n";
fclose($h);
$h = fopen($f, "r");
$flt = stream_filter_append($h, "string.toupper", STREAM_FILTER_READ);
echo json_encode(fgets($h)), " ";
stream_filter_remove($flt);
echo json_encode(fgets($h)), " ", json_encode(fread($h, 3)), "\n";
fclose($h);
$h = fopen($f, "r");
stream_filter_append($h, "string.toupper", STREAM_FILTER_READ);
fgets($h);
fclose($h);
$h = fopen($f, "r");
echo "reopen: ", json_encode(fgets($h)), "\n";
fclose($h);
unlink($f);
"#,
    );
    assert_eq!(
        out,
        r#""ABC\n" "DE" "F\n" "G" "HI" "JKL"
"ABC\n" eof=false
"DEF\n" eof=false
"GHI\n" eof=false
"JKL" eof=true
end eof=true
"ABC\n" tell=4
rewind: "ABC\n" tell=4
fseek 8: "GHI\n"
SEEK_CUR 1: "EF\n"
offset 4: "DEF\nGHI\nJKL"
"ABC\n" "DEF\n" "GHI"
reopen: "abc\n"
"#
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Lines straddling the 8 KiB refill boundary, and a greedy fread() after fgets() on a plain
/// file, return the same filtered bytes as PHP.
#[test]
fn test_filtered_fgets_across_refill_boundary() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
$f = "rf_big.txt";
$s = "";
for ($i = 0; $i < 3000; $i++) { $s .= str_repeat(chr(97 + $i % 26), $i % 17) . "\n"; }
file_put_contents($f, $s);
$h = fopen($f, "r");
stream_filter_append($h, "string.toupper", STREAM_FILTER_READ);
$n = 0; $all = "";
while (($l = fgets($h)) !== false) { $n++; $all .= $l; }
echo $n, " ", strlen($all), " ", var_export($all === strtoupper($s), true), "\n";
fclose($h);
$h = fopen($f, "r");
stream_filter_append($h, "string.toupper", STREAM_FILTER_READ);
$a = fgets($h);
$b = fread($h, 20000);
echo strlen($a), " ", strlen($b), " ", var_export($a . $b === substr(strtoupper($s), 0, 20001), true), "\n";
fclose($h);
unlink($f);
"#,
    );
    assert_eq!(
        out,
        r#"3000 26964 true
1 20000 true
"#
    );
    let _ = fs::remove_dir_all(&dir);
}

/// fpassthru() and stream_copy_to_stream() continue from the filtered buffer fgets() left,
/// and a filtered popen() pipe reads uppercase lines.
#[test]
fn test_filtered_passthru_copy_and_pipe() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
$f = "rf_pass.txt";
file_put_contents($f, "abc\ndef\n");
$h = fopen($f, "r");
stream_filter_append($h, "string.toupper", STREAM_FILTER_READ);
echo json_encode(fgets($h)), " ";
fpassthru($h);
fclose($h);
$h = fopen($f, "r");
stream_filter_append($h, "string.toupper", STREAM_FILTER_READ);
$d = fopen("rf_copy.txt", "w");
echo json_encode(fgets($h)), " ", stream_copy_to_stream($h, $d), "\n";
fclose($h);
fclose($d);
echo json_encode(file_get_contents("rf_copy.txt")), "\n";
$p = popen("printf 'abc\\ndef\\n'", "r");
stream_filter_append($p, "string.toupper", STREAM_FILTER_READ);
echo json_encode(fgets($p)), " ", json_encode(fgets($p)), " ", json_encode(fgets($p)), "\n";
pclose($p);
unlink($f);
unlink("rf_copy.txt");
"#,
    );
    assert_eq!(
        out,
        r#""ABC\n" DEF
"ABC\n" 4
"DEF\n"
"ABC\n" "DEF\n" false
"#
    );
    let _ = fs::remove_dir_all(&dir);
}

/// A built-in and a chunk-reversing user read filter feed fgets/stream_get_line/fscanf/fread,
/// ftell, rewind and fpassthru; the read-ahead blocks live outside the PHP heap, so the
/// program stays heap-debug clean.
#[test]
fn test_filtered_line_readers_are_heap_debug_clean() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
class rf_heap_filter extends php_user_filter {
    public function filter($in, $out, &$consumed, bool $closing): int {
        while ($bucket = stream_bucket_make_writeable($in)) {
            $bucket->data = strrev($bucket->data);
            $consumed += $bucket->datalen;
            stream_bucket_append($out, $bucket);
        }
        return PSFS_PASS_ON;
    }
}
stream_filter_register("rf.rev", "rf_heap_filter");
$f = tempnam(sys_get_temp_dir(), "rfheap");
file_put_contents($f, "one\ntwo\nthree\nfour\n");
foreach (["string.toupper", "rf.rev"] as $filter) {
    $h = fopen($f, "r");
    stream_filter_append($h, $filter, STREAM_FILTER_READ);
    $line = fgets($h);
    $part = stream_get_line($h, 20, "\n");
    $scan = fscanf($h, "%s");
    $rest = fread($h, 100);
    echo $filter, ": ", json_encode([$line, $part, $scan, $rest, feof($h), ftell($h)]), "\n";
    rewind($h);
    echo fgets($h);
    fpassthru($h);
    fclose($h);
}
unlink($f);
"#,
    );
    assert!(output.success, "{:?}\n{}", output.status, output.stderr);
    assert_eq!(
        output.stdout,
        r#"string.toupper: ["ONE\n","TWO",["THREE"],"FOUR\n",true,19]
ONE
TWO
THREE
FOUR
rf.rev: ["\n","ruof",["eerht"],"owt\neno",true,19]

ruof
eerht
owt
eno"#
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// A filtered stream dropped without fclose() (scope exit, `$h = null`, a popen handle set to
/// null) releases its descriptor number; the next stream that reuses that number must read its
/// own bytes, unfiltered, never the previous stream's buffered filtered bytes. Heap-debug clean.
#[test]
fn test_recycled_fd_never_serves_stale_filtered_bytes() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
$old = tempnam(sys_get_temp_dir(), "rfold");
$new = tempnam(sys_get_temp_dir(), "rfnew");
file_put_contents($old, "old1\nold2\nold3\n");
file_put_contents($new, "new1\nnew2\n");
function rf_read_then_drop(string $path) {
    $h = fopen($path, "r");
    stream_filter_append($h, "string.toupper", STREAM_FILTER_READ);
    echo json_encode(fgets($h)), "\n";
}
rf_read_then_drop($old);
$g = fopen($new, "r");
echo json_encode(fgets($g)), " ", json_encode(fread($g, 100)), "\n";
fclose($g);
$h = fopen($old, "r");
stream_filter_append($h, "string.toupper", STREAM_FILTER_READ);
echo json_encode(fgets($h)), "\n";
$h = null;
$g = fopen($new, "r");
echo json_encode(stream_get_line($g, 100, "\n")), " ", json_encode(fgetc($g)), "\n";
fclose($g);
$p = popen("printf 'p1\\np2\\n'", "r");
stream_filter_append($p, "string.toupper", STREAM_FILTER_READ);
echo json_encode(fgets($p)), "\n";
$p = null;
$g = fopen($new, "r");
echo json_encode(fgets($g)), "\n";
fclose($g);
unlink($old);
unlink($new);
"#,
    );
    assert!(output.success, "{:?}\n{}", output.status, output.stderr);
    assert_eq!(
        output.stdout,
        r#""OLD1\n"
"new1\n" "new2\n"
"OLD1\n"
"new1" "n"
"P1\n"
"new1\n"
"#
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// fclose() drops the read-ahead buffer before user-filter close hooks run, so an onClose()
/// that throws cannot leave buffered bytes for the next stream on the same descriptor number.
#[test]
fn test_throwing_close_hook_still_drops_read_ahead() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
class rf_throw_on_close extends php_user_filter {
    public function filter($in, $out, &$consumed, bool $closing): int {
        while ($bucket = stream_bucket_make_writeable($in)) {
            $bucket->data = strtoupper($bucket->data);
            $consumed += $bucket->datalen;
            stream_bucket_append($out, $bucket);
        }
        return PSFS_PASS_ON;
    }
    public function onClose(): void { throw new RuntimeException("close hook"); }
}
stream_filter_register("rf.throw_on_close", "rf_throw_on_close");
$old = tempnam(sys_get_temp_dir(), "rfold");
$new = tempnam(sys_get_temp_dir(), "rfnew");
file_put_contents($old, "old1\nold2\nold3\n");
file_put_contents($new, "new1\nnew2\n");
$h = fopen($old, "r");
stream_filter_append($h, "rf.throw_on_close", STREAM_FILTER_READ);
echo json_encode(fgets($h)), "\n";
try { fclose($h); } catch (RuntimeException $e) { echo "caught: ", $e->getMessage(), "\n"; }
$g = fopen($new, "r");
echo json_encode(fgets($g)), " ", json_encode(fgets($g)), "\n";
fclose($g);
unlink($old);
unlink($new);
"#,
    );
    assert!(output.success, "{:?}\n{}", output.status, output.stderr);
    assert_eq!(
        output.stdout,
        r#""OLD1\n"
caught: close hook
"new1\n" "new2\n"
"#
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Descriptors from stream_socket_pair() and opendir() can recycle the number of a dropped
/// filtered stream; neither may inherit its buffered bytes or its filter.
#[test]
fn test_socket_pair_and_opendir_start_with_fresh_read_state() {
    let output = compile_and_run(
        r#"<?php
$f = tempnam(sys_get_temp_dir(), "rfsp");
file_put_contents($f, "aaaa\nbbbb\ncccc\n");
function drop_it(string $f) {
    $h = fopen($f, "r");
    stream_filter_append($h, "string.toupper", STREAM_FILTER_READ);
    echo json_encode(fgets($h)), "\n";
}
drop_it($f);
$pair = stream_socket_pair(STREAM_PF_UNIX, STREAM_SOCK_STREAM, STREAM_IPPROTO_IP);
fwrite($pair[1], "xy\n");
echo json_encode(fgets($pair[0])), "\n";
fclose($pair[0]); fclose($pair[1]);
drop_it($f);
$d = opendir(sys_get_temp_dir());
echo is_string(readdir($d)) ? "dir ok" : "dir bad", "\n";
closedir($d);
$g = fopen($f, "r");
echo json_encode(fgets($g)), "\n";
fclose($g);
unlink($f);
"#,
    );
    assert_eq!(
        output,
        r#""AAAA\n"
"xy\n"
"AAAA\n"
dir ok
"aaaa\n"
"#
    );
}
