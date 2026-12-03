//! Purpose:
//! Regression tests for `feof()` after a short `fread()`: PHP keeps reading a plain file until the
//! request is filled or a read returns zero bytes, so `fread($h, 100)` on a 3-byte file already
//! reports EOF; pipes, sockets and `php://` descriptor streams stop after one read without EOF.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Expected outputs are PHP 8.5's, recorded from the same fixtures. Files live in the per-test
//!   directory created by `compile_and_run_in_dir`.

use super::*;

/// Verifies a short `fread()` of a plain file sets EOF like PHP's greedy plain-file read, while an
/// exact-length read does not, across `r`, `r+`, `a+`, empty files and `while (!feof())` loops.
#[test]
fn test_fread_short_plain_file_read_sets_eof() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
function b($v) { return $v ? "T" : "F"; }
file_put_contents("short.txt", "abc");
$h = fopen("short.txt", "r"); $r = fread($h, 100); echo "larger:", $r, ":", b(feof($h)), "\n"; fclose($h);
$h = fopen("short.txt", "r"); $r = fread($h, 3); echo "exact:", $r, ":", b(feof($h)), "\n";
$r = fread($h, 3); echo "after:", $r, ":", b(feof($h)), "\n"; fclose($h);
$h = fopen("short.txt", "r"); $r = fread($h, 2); echo "part:", $r, ":", b(feof($h)), "\n";
$r = fread($h, 2); echo "rest:", $r, ":", b(feof($h)), "\n";
rewind($h); echo "rewind:", b(feof($h)), "\n";
$r = fread($h, 8192); echo "again:", $r, ":", b(feof($h)), "\n"; fclose($h);
$h = fopen("short.txt", "r"); $n = 0; while (!feof($h)) { $c = fread($h, 8192); $n++; } echo "loop8192:", $n, "\n"; fclose($h);
$h = fopen("short.txt", "r"); $n = 0; while (!feof($h)) { $c = fread($h, 2); $n++; } echo "loop2:", $n, "\n"; fclose($h);
$h = fopen("short.txt", "r"); $n = 0; while (!feof($h)) { $g = fgetc($h); $n++; } echo "loopc:", $n, "\n"; fclose($h);
file_put_contents("lines.txt", "a\nb\n");
$h = fopen("lines.txt", "r"); $n = 0; while (!feof($h)) { $l = fgets($h); $n++; } echo "loopnl:", $n, "\n"; fclose($h);
file_put_contents("lines.txt", "a\nb");
$h = fopen("lines.txt", "r"); $n = 0; while (!feof($h)) { $l = fgets($h); $n++; } echo "loopnonl:", $n, "\n"; fclose($h);
$h = fopen("short.txt", "r+"); $r = fread($h, 100); echo "r+:", $r, ":", b(feof($h)), "\n";
fwrite($h, "d"); echo "r+write:", b(feof($h)), "\n"; fclose($h);
$h = fopen("short.txt", "a+"); fwrite($h, "e"); echo "a+write:", b(feof($h)), "\n";
rewind($h); $r = fread($h, 100); echo "a+:", $r, ":", b(feof($h)), "\n"; fclose($h);
file_put_contents("empty.txt", "");
$h = fopen("empty.txt", "r"); echo "empty:", b(feof($h)), "\n"; $r = fread($h, 10); echo "emptyread:", $r, ":", b(feof($h)), "\n"; fclose($h);
unlink("short.txt"); unlink("lines.txt"); unlink("empty.txt");
"#,
    );
    assert_eq!(
        out,
        "larger:abc:T\nexact:abc:F\nafter::T\npart:ab:F\nrest:c:T\nrewind:F\nagain:abc:T\nloop8192:1\nloop2:2\nloopc:4\nloopnl:3\nloopnonl:2\nr+:abc:T\nr+write:T\na+write:F\na+:abcde:T\nempty:F\nemptyread::T\n"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `php://memory`, `php://temp` and `tmpfile()` streams (temp-file backed in elephc,
/// greedy streams in PHP) also report EOF after a short `fread()`.
#[test]
fn test_fread_short_read_of_memory_temp_and_tmpfile_sets_eof() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
function b($v) { return $v ? "T" : "F"; }
function probe($h, $label) {
    fwrite($h, "abc"); rewind($h);
    $r = fread($h, 3); echo $label, " exact:", $r, ":", b(feof($h)), "\n";
    rewind($h); $r = fread($h, 100); echo $label, " larger:", $r, ":", b(feof($h)), "\n";
    rewind($h); echo $label, " rewind:", b(feof($h)), "\n";
    fclose($h);
}
probe(fopen("php://memory", "w+"), "memory");
probe(fopen("php://temp", "w+"), "temp");
probe(tmpfile(), "tmpfile");
"#,
    );
    assert_eq!(
        out,
        "memory exact:abc:F\nmemory larger:abc:T\nmemory rewind:F\ntemp exact:abc:F\ntemp larger:abc:T\ntemp rewind:F\ntmpfile exact:abc:F\ntmpfile larger:abc:T\ntmpfile rewind:F\n"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Verifies pipes, sockets and a `php://stdin` duplicate of a regular file stay non-greedy (a short
/// `fread()` leaves EOF clear until an empty read) while a plain file reusing the closed
/// `php://stdin` descriptor number is greedy again.
#[test]
fn test_fread_short_read_of_pipes_sockets_and_php_stdin_keeps_eof_clear() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
function b($v) { return $v ? "T" : "F"; }
file_put_contents("plain.txt", "abc");
$h = popen("printf abc", "r"); $r = fread($h, 100); echo "popen:", $r, ":", b(feof($h)), "\n";
$r = fread($h, 100); echo "popen end:", $r, ":", b(feof($h)), "\n"; pclose($h);
$p = stream_socket_pair(STREAM_PF_UNIX, STREAM_SOCK_STREAM, 0);
fwrite($p[0], "abc"); $r = fread($p[1], 100); echo "socket:", $r, ":", b(feof($p[1])), "\n";
fclose($p[0]); $r = fread($p[1], 100); echo "socket end:", $r, ":", b(feof($p[1])), "\n"; fclose($p[1]);
fclose(STDIN);
$file = fopen("plain.txt", "r");
$stdin = fopen("php://stdin", "r");
$r = fread($stdin, 100); echo "php://stdin:", $r, ":", b(feof($stdin)), "\n";
$r = fread($stdin, 100); echo "php://stdin end:", $r, ":", b(feof($stdin)), "\n"; fclose($stdin);
$h = fopen("plain.txt", "r"); $r = fread($h, 100); echo "plain:", $r, ":", b(feof($h)), "\n"; fclose($h);
unlink("plain.txt");
"#,
    );
    assert_eq!(
        out,
        "popen:abc:F\npopen end::T\nsocket:abc:F\nsocket end::T\nphp://stdin:abc:F\nphp://stdin end::T\nplain:abc:T\n"
    );
    let _ = fs::remove_dir_all(&dir);
}
