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

/// A user filter that drops the first 8 KiB of the stream does not end the stream: fgets,
/// fpassthru and stream_copy_to_stream keep reading until the filter produces bytes.
#[test]
fn test_swallowed_chunk_is_not_eof() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
class rf_drop_head extends php_user_filter {
    private int $seen = 0;
    public function filter($in, $out, &$consumed, bool $closing): int {
        while ($bucket = stream_bucket_make_writeable($in)) {
            $consumed += $bucket->datalen;
            $start = max(0, 8192 - $this->seen);
            $this->seen += $bucket->datalen;
            if ($start >= $bucket->datalen) { continue; }
            $bucket->data = substr($bucket->data, $start);
            stream_bucket_append($out, $bucket);
        }
        return PSFS_PASS_ON;
    }
}
stream_filter_register("rf.drop_head", "rf_drop_head");
$f = tempnam(sys_get_temp_dir(), "rfdh");
$body = "";
for ($i = 0; $i < 2000; $i++) { $body .= sprintf("line%05d\n", $i); }
file_put_contents($f, $body);
$h = fopen($f, "r");
stream_filter_append($h, "rf.drop_head", STREAM_FILTER_READ);
echo json_encode(fgets($h)), "\n";
$n = 1; while (fgets($h) !== false) { $n++; } echo $n, "\n";
fclose($h);
$h = fopen($f, "r");
stream_filter_append($h, "rf.drop_head", STREAM_FILTER_READ);
ob_start(); $c = fpassthru($h); $s = ob_get_clean(); echo $c, " ", strlen($s), " ", md5($s), "\n";
fclose($h);
$h = fopen($f, "r");
stream_filter_append($h, "rf.drop_head", STREAM_FILTER_READ);
$g = tempnam(sys_get_temp_dir(), "rfdo");
$o = fopen($g, "w");
echo stream_copy_to_stream($h, $o), "\n";
fclose($h); fclose($o);
echo md5(file_get_contents($g)), "\n";
unlink($f); unlink($g);
"#,
    );
    assert!(output.success, "{:?}\n{}", output.status, output.stderr);
    assert_eq!(
        output.stdout,
        r#""ne00819\n"
1181
11808 11808 5792a15b7762013a11187054e3696e24
11808
5792a15b7762013a11187054e3696e24
"#
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// ftell() reports filtered bytes returned so far and fseek(SEEK_CUR) is relative to them, even
/// when the filter changes the length; forward seeks inside the buffer skip filtered bytes.
#[test]
fn test_ftell_and_fseek_use_the_logical_position() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
$f = tempnam(sys_get_temp_dir(), "rfpos");
file_put_contents($f, base64_encode("alpha\nbeta\ngamma\ndelta\n"));
$h = fopen($f, "r");
stream_filter_append($h, "convert.base64-decode", STREAM_FILTER_READ);
echo json_encode(fgets($h)), " ", ftell($h), "\n";
echo json_encode(fgets($h)), " ", ftell($h), "\n";
echo fseek($h, 3, SEEK_CUR), " ", ftell($h), " ", json_encode(fgets($h)), "\n";
echo fseek($h, 20, SEEK_SET), " ", ftell($h), " ", json_encode(fgets($h)), "\n";
echo json_encode(fgets($h)), " ", ftell($h), " ", var_export(feof($h), true), "\n";
fclose($h);
$h = fopen($f, "r");
stream_filter_append($h, "string.rot13", STREAM_FILTER_READ);
echo json_encode(fread($h, 5)), " ", ftell($h), "\n";
echo fseek($h, -3, SEEK_CUR), " ", ftell($h), " ", json_encode(fread($h, 4)), "\n";
echo fseek($h, -4, SEEK_END), " ", ftell($h), " ", json_encode(fread($h, 10)), "\n";
fclose($h);
unlink($f);
"#,
    );
    assert!(output.success, "{:?}\n{}", output.status, output.stderr);
    assert_eq!(
        output.stdout,
        r#""alpha\n" 6
"beta\n" 11
0 14 "ma\n"
0 20 "ta\n"
false 23 true
"LJkjn" 5
0 2 "kjnT"
0 28 "LDb="
"#
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// A read stream with unread filtered bytes is ready at once instead of blocking for new data.
/// PHP 8.5 refuses to select a filtered stream ("Cannot cast a filtered stream"), so this
/// expected output documents elephc's buffered-stream emulation rather than PHP's.
#[test]
fn test_stream_select_reports_buffered_read_streams() {
    let output = compile_and_run(
        r#"<?php
$p = stream_socket_pair(STREAM_PF_UNIX, STREAM_SOCK_STREAM, STREAM_IPPROTO_IP);
stream_filter_append($p[0], "string.toupper", STREAM_FILTER_READ);
fwrite($p[1], "one\ntwo\n");
echo json_encode(fgets($p[0])), "\n";
$r = [$p[0]]; $w = null; $e = null;
$t = microtime(true);
$n = stream_select($r, $w, $e, 2);
echo $n, " ", count($r), " ", (microtime(true) - $t) < 1 ? "fast" : "slow", "\n";
echo json_encode(fgets($p[0])), "\n";
$r = [$p[0]]; $w = [$p[1]]; $e = null;
$n = stream_select($r, $w, $e, 0);
echo $n, " ", count($r), " ", count($w), "\n";
fclose($p[0]); fclose($p[1]);
"#,
    );
    assert_eq!(
        output,
        r#""ONE\n"
1 1 fast
"TWO\n"
1 0 1
"#
    );
}

/// fwrite() after a filtered fgets() on an r+ stream writes at the logical position, not at the
/// end of the raw chunk the read-ahead consumed.
#[test]
fn test_write_after_filtered_read_lands_at_the_logical_position() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
$f = tempnam(sys_get_temp_dir(), "rfrw");
file_put_contents($f, "aaaa\nbbbb\ncccc\n");
$h = fopen($f, "r+");
stream_filter_append($h, "string.toupper", STREAM_FILTER_READ);
echo json_encode(fgets($h)), " ", ftell($h), "\n";
fwrite($h, "XX");
echo ftell($h), "\n";
fclose($h);
echo json_encode(file_get_contents($f)), "\n";
unlink($f);
"#,
    );
    assert!(output.success, "{:?}\n{}", output.status, output.stderr);
    assert_eq!(
        output.stdout,
        r#""AAAA\n" 5
7
"aaaa\nXXbb\ncccc\n"
"#
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// A failed fseek()/rewind() on a pipe keeps the filtered bytes already buffered, and a forward
/// SEEK_CUR inside the buffer succeeds by skipping them, as in PHP.
#[test]
fn test_failed_seek_on_a_pipe_keeps_buffered_bytes() {
    let output = compile_and_run(
        r#"<?php
$p = popen("printf 'p1\\np2\\np3\\n'", "r");
stream_filter_append($p, "string.toupper", STREAM_FILTER_READ);
echo json_encode(fgets($p)), "\n";
var_dump(@fseek($p, 0, SEEK_SET));
var_dump(@fseek($p, 1, SEEK_CUR));
var_dump(@rewind($p));
echo json_encode(fgets($p)), " ", json_encode(fgets($p)), " ", json_encode(fgets($p)), "\n";
pclose($p);
"#,
    );
    assert_eq!(
        output,
        r#""P1\n"
int(-1)
int(0)
bool(false)
"2\n" "P3\n" false
"#
    );
}

/// An fseek() mode other than SEEK_SET, SEEK_CUR or SEEK_END fails on a filtered stream and
/// leaves its logical position where it was, as in PHP. (PHP also drops its read buffer on that
/// failed seek; elephc keeps the buffered bytes, so the reads that follow are not pinned here.)
#[test]
fn test_unknown_seek_mode_leaves_a_filtered_stream_in_place() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
file_put_contents("rf_whence.txt", "ab\ncd\nef\n");
$h = fopen("php://filter/read=string.toupper/resource=rf_whence.txt", "r");
echo json_encode(fgets($h)), "\n";
$p = ftell($h);
var_dump(@fseek($h, 1, 99));
var_dump(ftell($h) === $p);
fclose($h);
unlink("rf_whence.txt");
"#,
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        out,
        r#""AB\n"
int(-1)
bool(true)
"#
    );
}

/// A filtered stream freed without fclose() runs its user filter's onClose() right away instead
/// of leaving the instance for the next stream that reuses the descriptor number.
#[test]
fn test_dropped_filtered_stream_runs_on_close_at_once() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
class rf_noisy extends php_user_filter {
    public function filter($in, $out, &$consumed, bool $closing): int {
        while ($b = stream_bucket_make_writeable($in)) { $consumed += $b->datalen; stream_bucket_append($out, $b); }
        return PSFS_PASS_ON;
    }
    public function onClose(): void { echo "onClose ", $this->params, "\n"; }
}
stream_filter_register("rf.noisy", "rf_noisy");
$f = tempnam(sys_get_temp_dir(), "rfn");
file_put_contents($f, "x\ny\n");
function drop(string $f) { $h = fopen($f, "r"); stream_filter_append($h, "rf.noisy", STREAM_FILTER_READ, "first"); fgets($h); }
drop($f);
echo "dropped\n";
$g = fopen($f, "r");
echo json_encode(fgets($g)), "\n";
fclose($g);
echo "closed\n";
unlink($f);
"#,
    );
    assert!(output.success, "{:?}\n{}", output.status, output.stderr);
    assert_eq!(
        output.stdout,
        r#"onClose first
dropped
"x\n"
closed
"#
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Refills read stream_set_chunk_size() bytes, so a filter sees PHP-sized buckets.
#[test]
fn test_refill_uses_the_stream_chunk_size() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
class rf_count extends php_user_filter {
    public static array $sizes = [];
    public function filter($in, $out, &$consumed, bool $closing): int {
        while ($b = stream_bucket_make_writeable($in)) { self::$sizes[] = $b->datalen; $consumed += $b->datalen; stream_bucket_append($out, $b); }
        return PSFS_PASS_ON;
    }
}
stream_filter_register("rf.count", "rf_count");
$f = tempnam(sys_get_temp_dir(), "rfc");
file_put_contents($f, str_repeat("abcdefghi\n", 300));
$h = fopen($f, "r");
stream_set_chunk_size($h, 1024);
stream_filter_append($h, "rf.count", STREAM_FILTER_READ);
fgets($h);
echo implode(",", rf_count::$sizes), "\n";
fclose($h);
unlink($f);
"#,
    );
    assert!(output.success, "{:?}\n{}", output.status, output.stderr);
    assert_eq!(
        output.stdout,
        r#"1024
"#
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// fputcsv() and the destination of stream_copy_to_stream() write at the logical position of a
/// filtered read, like fwrite(), instead of past the refilled chunk.
#[test]
fn test_fputcsv_and_copy_destination_write_at_the_logical_position() {
    let output = compile_and_run(
        r#"<?php
$p = tempnam(sys_get_temp_dir(), "rfcsv");
file_put_contents($p, "aaa\nbbb\nccc\n");
$f = fopen($p, "r+");
stream_filter_append($f, "string.toupper", STREAM_FILTER_READ);
echo fgets($f);
fputcsv($f, ["X", "Y"]);
fclose($f);
echo json_encode(file_get_contents($p)), "\n";
$s = tempnam(sys_get_temp_dir(), "rfsrc");
file_put_contents($s, "QR");
$d = fopen($p, "r+");
stream_filter_append($d, "string.toupper", STREAM_FILTER_READ);
echo fgets($d);
$src = fopen($s, "r");
echo stream_copy_to_stream($src, $d), " ", ftell($d), "\n";
fclose($src); fclose($d);
echo json_encode(file_get_contents($p)), "\n";
unlink($p); unlink($s);
"#,
    );
    assert_eq!(
        output,
        r#"AAA
"aaa\nX,Y\nccc\n"
AAA
2 6
"aaa\nQRY\nccc\n"
"#
    );
}

/// A filter() that freads another stream itself must not make a swallowed chunk look like EOF.
#[test]
fn test_filter_reading_another_stream_keeps_the_raw_count() {
    let output = compile_and_run(
        r#"<?php
class Peek extends php_user_filter {
  private $n = 0;
  public static $side = "";
  function filter($in, $out, &$consumed, $closing): int {
    $g = fopen(self::$side, "r"); fread($g, 10); fclose($g);
    $this->n++;
    while ($b = stream_bucket_make_writeable($in)) {
      $consumed += $b->datalen;
      if ($this->n > 1) { stream_bucket_append($out, $b); }
    }
    return $this->n > 1 ? PSFS_PASS_ON : PSFS_FEED_ME;
  }
}
Peek::$side = tempnam(sys_get_temp_dir(), "rfside");
stream_filter_register("peek", "Peek");
$p = tempnam(sys_get_temp_dir(), "rfpeek");
file_put_contents($p, str_repeat("x", 20000));
$f = fopen($p, "r");
stream_filter_append($f, "peek", STREAM_FILTER_READ);
echo strlen(fread($f, 10)), " ", json_encode(feof($f)), "\n";
fclose($f);
unlink($p); unlink(Peek::$side);
"#,
    );
    assert_eq!(
        output,
        r#"10 false
"#
    );
}

/// With buffered read bytes (also after stream_filter_remove()), stream_select() does not wait:
/// as PHP's stream_array_emulate_read_fd_set, it reports only those streams and empties the
/// write and except arrays.
#[test]
fn test_stream_select_with_buffered_bytes_reports_only_those_streams() {
    let output = compile_and_run(
        r#"<?php
[$a, $b] = stream_socket_pair(STREAM_PF_UNIX, STREAM_SOCK_STREAM, STREAM_IPPROTO_IP);
[$c, $d] = stream_socket_pair(STREAM_PF_UNIX, STREAM_SOCK_STREAM, STREAM_IPPROTO_IP);
fwrite($b, "one\ntwo\n");
$flt = stream_filter_append($a, "string.toupper", STREAM_FILTER_READ);
echo fgets($a);
stream_filter_remove($flt);
fwrite($d, "x");
$r = [$a, $c]; $w = [$b]; $e = [$c];
$n = stream_select($r, $w, $e, 0);
echo $n, " ", count($r), " ", count($w), " ", count($e), " ", json_encode($r[0] === $a), "\n";
echo fgets($a);
$r = [$a, $c]; $w = [$b]; $e = null;
$n = stream_select($r, $w, $e, 0);
foreach ($r as $x) { echo $n, " ", count($r), " ", count($w), " ", json_encode($x === $c), "\n"; }
"#,
    );
    assert_eq!(
        output,
        r#"ONE
1 1 0 0 true
TWO
2 1 1 true
"#
    );
}

/// Writing after the filtered bytes were all consumed keeps the logical position: ftell() adds the
/// written bytes to it instead of reporting the raw offset.
#[test]
fn test_ftell_after_writing_past_a_drained_filtered_read_stays_logical() {
    let output = compile_and_run(
        r#"<?php
$p = tempnam(sys_get_temp_dir(), "rftell");
file_put_contents($p, base64_encode(str_repeat("abcdefgh\n", 10)));
$f = fopen($p, "r+");
stream_filter_append($f, "convert.base64-decode", STREAM_FILTER_READ);
echo fgets($f);
echo strlen(stream_get_contents($f)), " ", ftell($f), "\n";
fwrite($f, "Q");
echo ftell($f), "\n";
fprintf($f, "%s", "RS");
echo ftell($f), "\n";
fclose($f);
unlink($p);
"#,
    );
    assert_eq!(
        output,
        r#"abcdefgh
81 90
91
93
"#
    );
}

/// pclose() and a popen() pipe dropped without pclose() run the user filter's onClose(), also when
/// onClose() throws, and the pipe is still closed and reaped.
#[test]
fn test_pclose_and_dropped_pipes_run_user_filter_on_close() {
    let output = compile_and_run(
        r#"<?php
class C extends php_user_filter {
  function filter($in, $out, &$consumed, $closing): int {
    while ($b = stream_bucket_make_writeable($in)) { $consumed += $b->datalen; stream_bucket_append($out, $b); }
    return PSFS_PASS_ON;
  }
  function onClose(): void { echo "onClose\n"; }
}
class Boom extends C {
  function onClose(): void { echo "boom onClose\n"; throw new Exception("boom"); }
}
stream_filter_register("c", "C");
stream_filter_register("boom", "Boom");
$q = popen("printf 'a\\nb\\n'", "r");
stream_filter_append($q, "c", STREAM_FILTER_READ);
echo fgets($q);
echo "pclose\n";
echo pclose($q), "\n";
$q = popen("printf 'c\\nd\\n'", "r");
stream_filter_append($q, "c", STREAM_FILTER_READ);
echo fgets($q);
$q = null;
echo "dropped\n";
function drop() {
  $q = popen("printf 'e\\n'", "r");
  stream_filter_append($q, "boom", STREAM_FILTER_READ);
  echo fgets($q);
}
try { drop(); } catch (Exception $e) { echo "caught ", $e->getMessage(), "\n"; }
$q = popen("printf 'f\\n'", "r");
stream_filter_append($q, "boom", STREAM_FILTER_READ);
echo fgets($q);
try { pclose($q); } catch (Exception $e) { echo "caught ", $e->getMessage(), "\n"; }
$g = popen("printf 'g\\n'", "r");
echo fgets($g);
echo pclose($g), "\n";
"#,
    );
    assert_eq!(
        output,
        r#"a
pclose
onClose
0
c
onClose
dropped
e
boom onClose
caught boom
f
boom onClose
caught boom
g
0
"#
    );
}

/// With buffered read bytes, stream_select() returns the number of read array entries kept, as
/// PHP does, so a stream listed twice counts twice.
#[test]
fn test_stream_select_with_buffered_bytes_counts_read_array_entries() {
    let output = compile_and_run(
        r#"<?php
[$a, $b] = stream_socket_pair(STREAM_PF_UNIX, STREAM_SOCK_STREAM, STREAM_IPPROTO_IP);
fwrite($b, "one\ntwo\n");
$flt = stream_filter_append($a, "string.toupper", STREAM_FILTER_READ);
echo fgets($a);
stream_filter_remove($flt);
$r = [$a, $a, $b]; $w = [$b]; $e = null;
$n = stream_select($r, $w, $e, 0);
echo $n, " ", count($r), " ", count($w), "\n";
fclose($a); fclose($b);
"#,
    );
    assert_eq!(
        output,
        r#"ONE
2 2 0
"#
    );
}

/// fputcsv() takes the fwrite() dispatch, so an attached write filter transforms its output
/// like fwrite(), fprintf() and the destination of stream_copy_to_stream().
#[test]
fn test_fputcsv_goes_through_write_filters() {
    let output = compile_and_run(
        r#"<?php
$p = tempnam(sys_get_temp_dir(), "rfcsvw");
$f = fopen($p, "w");
stream_filter_append($f, "string.toupper", STREAM_FILTER_WRITE);
echo fputcsv($f, ["ab", "cd", "e\"f"]), "\n";
$s = tempnam(sys_get_temp_dir(), "rfcsvs");
file_put_contents($s, "xy\n");
$src = fopen($s, "r");
echo stream_copy_to_stream($src, $f), "\n";
fprintf($f, "%s\n", "pq");
fclose($f); fclose($src);
echo json_encode(file_get_contents($p)), "\n";
unlink($p); unlink($s);
"#,
    );
    assert_eq!(
        output,
        r#"13
3
"AB,CD,\"E\"\"F\"\nXY\nPQ\n"
"#
    );
}

/// Compiles `source` (with or without heap debug), runs it with `stdin_data` piped to its
/// standard input, and returns the raw stdout, stderr and exit status.
fn compile_and_run_piping_stdin(source: &str, stdin_data: &str, heap_debug: bool) -> ProgramOutput {
    use std::io::Write;
    let id = TEST_ID.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "elephc_test_rf_stdin_{}_{:?}_{}",
        std::process::id(),
        std::thread::current().id(),
        id
    ));
    fs::create_dir_all(&dir).unwrap();
    let (user_asm, runtime_asm, requirements) =
        compile_source_to_asm_with_options(source, &dir, 8_388_608, false, heap_debug);
    let runtime_obj = runtime_obj_for_asm(&runtime_asm);
    let obj_path = dir.join("test.o");
    let bin_path = dir.join("test");
    assemble_from_stdin(&user_asm, &obj_path);
    link_binary(&obj_path, &runtime_obj, &bin_path, &requirements, &default_link_paths(), &[]);
    let mut child = Command::new(&bin_path)
        .current_dir(&dir)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn the compiled fixture");
    child.stdin.take().unwrap().write_all(stdin_data.as_bytes()).unwrap();
    let output = child.wait_with_output().expect("wait for the compiled fixture");
    let _ = fs::remove_dir_all(&dir);
    ProgramOutput {
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
        success: output.status.success(),
        status: output.status,
    }
}

/// A read filter removed after fgets() filled the read-ahead buffer leaves bytes buffered while
/// the refill's greedy plain-file read already hit end of file: feof() and
/// stream_get_meta_data() must stay false until those bytes are read, like PHP's
/// `_php_stream_eof()`, so the loop sees the whole file. Expected output is PHP 8.5's.
#[test]
fn test_feof_waits_for_buffered_bytes_after_filter_removal() {
    let source = r#"<?php
$p = tempnam(sys_get_temp_dir(), "rfeof");
file_put_contents($p, str_repeat("abcdefghi\n", 1000));
$h = fopen($p, "r");
$f = stream_filter_append($h, "string.toupper", STREAM_FILTER_READ);
$first = fgets($h);
stream_filter_remove($f);
$d = "";
$chunks = 0;
while (!feof($h)) { $d .= fread($h, 8200); $chunks++; }
echo json_encode($first), " ", strlen($first) + strlen($d), " ", substr_count($d, "ABCDEFGHI"), " ", substr_count($d, "abcdefghi"), " ", $chunks, "\n";
fclose($h);
$h = fopen($p, "r");
stream_filter_append($h, "string.toupper", STREAM_FILTER_READ);
fgets($h);
$meta = stream_get_meta_data($h);
echo json_encode($meta["eof"]), " ", json_encode(feof($h)), "\n";
fclose($h);
unlink($p);
"#;
    let expected = "\"ABCDEFGHI\\n\" 10000 818 180 2\nfalse false\n";
    let out = compile_and_run(source);
    assert_eq!(out, expected);
    let output = compile_and_run_with_heap_debug(source);
    assert!(output.success, "{:?}\n{}", output.status, output.stderr);
    assert_eq!(output.stdout, expected);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// A popen() pipe with a built-in read filter, closed by pclose() or dropped without it, frees
/// its descriptor number; a `php://stdin` duplicate that reuses the number must read stdin
/// unfiltered. Expected output is PHP 8.5's with "lower\n" on stdin.
#[test]
fn test_stdin_duplicate_on_a_recycled_pipe_fd_is_unfiltered() {
    let closed = r#"<?php
$p = popen("echo hi", "r");
stream_filter_append($p, "string.toupper", STREAM_FILTER_READ);
echo json_encode(fgets($p)), "\n";
pclose($p);
$in = fopen("php://stdin", "r");
echo json_encode(fgets($in)), "\n";
fclose($in);
"#;
    let dropped = r#"<?php
$p = popen("echo there", "r");
stream_filter_append($p, "string.toupper", STREAM_FILTER_READ);
echo json_encode(fgets($p)), "\n";
$p = null;
$in = fopen("php://stdin", "r");
echo json_encode(fgets($in)), "\n";
fclose($in);
"#;
    for (source, expected) in [(closed, "\"HI\\n\"\n\"lower\\n\"\n"), (dropped, "\"THERE\\n\"\n\"lower\\n\"\n")] {
        for heap_debug in [false, true] {
            let output = compile_and_run_piping_stdin(source, "lower\n", heap_debug);
            assert!(output.success, "{:?}\n{}", output.status, output.stderr);
            assert_eq!(output.stdout, expected, "heap_debug={heap_debug}");
            if heap_debug {
                assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
            }
        }
    }
}

/// Verifies `stream_filter_append()`, `stream_filter_prepend()` and `stream_context_get_options()`
/// take PHP's parameter names, in compiled code and in `eval()`. Each stream has one filter, and
/// the `eval()` part does not read through it, because of #3401.
#[test]
fn test_stream_filter_and_context_named_arguments() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
function names(): void {
    file_put_contents("names.txt", "abc\n");
    $h = fopen("names.txt", "r+");
    var_dump(is_resource(stream_filter_append(stream: $h, filter_name: "string.toupper", mode: STREAM_FILTER_READ)));
    echo fgets($h);
    fclose($h);
    $h = fopen("names.txt", "r+");
    var_dump(is_resource(stream_filter_prepend($h, mode: STREAM_FILTER_READ, filter_name: "string.rot13")));
    echo fgets($h);
    fclose($h);
    $c = stream_context_create(["http" => ["method" => "POST"]]);
    echo json_encode(stream_context_get_options(stream_or_context: $c)), "\n";
}
names();
eval('$h = fopen("names.txt", "r+");
var_dump(is_resource(stream_filter_append(stream: $h, filter_name: "string.toupper", mode: STREAM_FILTER_READ)));
var_dump(is_resource(stream_filter_prepend($h, mode: STREAM_FILTER_READ, filter_name: "string.rot13")));
fclose($h);
echo count(stream_context_get_options(stream_or_context: stream_context_create())), "\n";');
"#,
    );
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(out, "bool(true)\nABC\nbool(true)\nnop\n{\"http\":{\"method\":\"POST\"}}\nbool(true)\nbool(true)\n0\n");
}
