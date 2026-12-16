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

/// Verifies the standard streams stay non-greedy because they are marked as `php://` streams,
/// not because of their fd number: a plain file reopened onto fd 0 after `fclose(STDIN)` is
/// greedy again, while `STDIN` redirected from a regular file still needs a second, empty read
/// before EOF.
#[test]
fn test_fread_standard_stream_marks_follow_the_descriptor() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
function b($v) { return $v ? "T" : "F"; }
if ($argc > 1) {
    $r = fread(STDIN, 100); echo "STDIN:", $r, ":", b(feof(STDIN)), "\n";
    $r = fread(STDIN, 100); echo "STDIN end:", $r, ":", b(feof(STDIN)), "\n";
} else {
    file_put_contents("plain.txt", "abc");
    fclose(STDIN);
    $h = fopen("plain.txt", "r"); $r = fread($h, 100); echo "fd0 plain:", $r, ":", b(feof($h)), "\n";
    $r = fread($h, 100); echo "fd0 plain end:", $r, ":", b(feof($h)), "\n"; fclose($h);
    unlink("plain.txt");
}
"#,
    );
    assert_eq!(out, "fd0 plain:abc:T\nfd0 plain end::T\n");
    // Re-run the same binary with STDIN redirected from a regular file (native targets only).
    if !(target().platform == Platform::Linux && target().arch == Arch::AArch64 && cfg!(target_arch = "x86_64")) {
        let input = dir.join("in.txt");
        fs::write(&input, "abc").unwrap();
        let output = Command::new(dir.join("test"))
            .arg("read")
            .current_dir(&dir)
            .stdin(fs::File::open(&input).unwrap())
            .output()
            .expect("failed to run the fixture with redirected stdin");
        assert!(output.status.success(), "fixture failed: {:?}", output);
        assert_eq!(String::from_utf8_lossy(&output.stdout), "STDIN:abc:F\nSTDIN end::T\n");
    }
    let _ = fs::remove_dir_all(&dir);
}

/// Verifies a temp stream that reuses the descriptor number of a closed `php://stdin` duplicate
/// (closed by `pclose()`, or when the last owner drops the resource without `fclose()`) reports
/// EOF after a short read like PHP.
///
/// Only `__rt_fopen` and `__rt_tmpfile` (which also backs `php://memory`, `php://temp`, `data://`
/// and the buffered remote/phar streams) produce regular-file streams, and both reset the
/// `_php_wrapper_fds` marker on open, so this guards the open-path reset. The close paths also
/// clear the marker, but defensively: no stream producer exists that would observe a stale one.
#[test]
fn test_fread_temp_stream_reusing_a_closed_php_stdin_descriptor_is_greedy() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
function b($v) { return $v ? "T" : "F"; }
$s = fopen("php://stdin", "r"); pclose($s);
$m = fopen("php://memory", "w+"); fwrite($m, "abc"); rewind($m); $r = fread($m, 100); echo "after pclose:", $r, ":", b(feof($m)), "\n"; fclose($m);
function drop() { $s = fopen("php://stdin", "r"); return 1; }
drop();
$t = tmpfile(); fwrite($t, "abc"); rewind($t); $r = fread($t, 100); echo "after drop:", $r, ":", b(feof($t)), "\n"; fclose($t);
$a = [fopen("php://stdin", "r")]; $a = null;
$t = tmpfile(); fwrite($t, "abc"); rewind($t); $r = fread($t, 100); echo "after array drop:", $r, ":", b(feof($t)), "\n"; fclose($t);
"#,
    );
    assert_eq!(out, "after pclose:abc:T\nafter drop:abc:T\nafter array drop:abc:T\n");
    let _ = fs::remove_dir_all(&dir);
}

/// Verifies the `php://` stream marks survive `_php_wrapper_fds` outgrowing its 256-fd inline
/// block: with 300 `php://stdin` duplicates open, both the standard stream (marked on the inline
/// block before the growth) and the last duplicate (marked after it) stay non-greedy, and a
/// `php://memory` stream reusing those descriptors afterwards is greedy again.
#[test]
fn test_fread_php_stream_marks_survive_table_growth_past_the_inline_block() {
    // 300 duplicates plus the standard streams and the harness's own descriptors.
    if !ensure_fd_headroom("test_fread_php_stream_marks_survive_table_growth_past_the_inline_block", 512) {
        return;
    }
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
function b($v) { return $v ? "T" : "F"; }
$hs = [];
for ($i = 0; $i < 300; $i++) { $hs[] = fopen("php://stdin", "r"); }
if ($argc > 1 && $argv[1] == "last") {
    $r = fread($hs[299], 100); echo "dup 300:", $r, ":", b(feof($hs[299])), "\n";
} elseif ($argc > 1) {
    $r = fread(STDIN, 100); echo "STDIN:", $r, ":", b(feof(STDIN)), "\n";
}
foreach ($hs as $h) { fclose($h); }
$m = fopen("php://memory", "w+"); fwrite($m, "abc"); rewind($m); $r = fread($m, 100); echo "memory:", $r, ":", b(feof($m)), "\n";
"#,
    );
    assert_eq!(out, "memory:abc:T\n");
    // Re-run with STDIN redirected from a regular file (native targets only), which is greedy
    // unless the descriptor carries its `php://` mark.
    if !(target().platform == Platform::Linux && target().arch == Arch::AArch64 && cfg!(target_arch = "x86_64")) {
        let input = dir.join("in.txt");
        fs::write(&input, "abc").unwrap();
        for (mode, expected) in [("last", "dup 300:abc:F\nmemory:abc:T\n"), ("std", "STDIN:abc:F\nmemory:abc:T\n")] {
            let output = Command::new(dir.join("test"))
                .arg(mode)
                .current_dir(&dir)
                .stdin(fs::File::open(&input).unwrap())
                .output()
                .expect("failed to run the fixture with redirected stdin");
            assert!(output.status.success(), "fixture failed: {:?}", output);
            assert_eq!(String::from_utf8_lossy(&output.stdout), expected, "mode {mode}");
        }
    }
    let _ = fs::remove_dir_all(&dir);
}
