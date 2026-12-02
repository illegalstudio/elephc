//! Purpose:
//! Regression tests for streams whose descriptor number is 256 or higher: the per-fd runtime
//! tables (EOF flags, filters, popen/dir/glob handles, chunk sizes, user-filter instances, ...)
//! grow on demand instead of indexing past a fixed 256-entry array.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Each fixture first opens 300 `/dev/null` handles so every stream it then exercises gets
//!   an fd above 300. Expected outputs are PHP 8.5's, recorded with the same fixtures.
//! - The test process raises its own `RLIMIT_NOFILE` soft limit (children inherit it) so the
//!   fixtures do not depend on the runner's `ulimit -n`; a hard limit below 512 skips the test
//!   with a note instead of failing, since such a host cannot open the descriptors at all.

use super::*;

/// Descriptors every fixture needs: 300 padding handles plus the streams under test.
const NEEDED_FDS: u64 = 512;

/// Raises this process's soft `RLIMIT_NOFILE` towards 1024 so spawned fixtures inherit room
/// for fds above 300. Returns false (after logging why) when the hard limit is too low.
fn ensure_fd_headroom(test: &str) -> bool {
    // SAFETY: getrlimit/setrlimit only read and write the local `rlimit` value.
    let soft = unsafe {
        let mut limit: libc::rlimit = std::mem::zeroed();
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) != 0 {
            eprintln!("skipping {test}: getrlimit(RLIMIT_NOFILE) failed");
            return false;
        }
        let wanted = 1024 as libc::rlim_t;
        if limit.rlim_cur < wanted {
            limit.rlim_cur = wanted.min(limit.rlim_max);
            libc::setrlimit(libc::RLIMIT_NOFILE, &limit);
            libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit);
        }
        limit.rlim_cur as u64
    };
    if soft < NEEDED_FDS {
        eprintln!("skipping {test}: RLIMIT_NOFILE soft limit {soft} < {NEEDED_FDS}");
        return false;
    }
    true
}

/// PHP prologue shared by the fixtures: occupy 300 descriptors so later opens land above 300.
const PAD_FDS: &str = r#"<?php
$pad = [];
for ($i = 0; $i < 300; $i++) {
    $p = fopen("/dev/null", "r");
    if ($p === false) { echo "skip: fd limit\n"; exit(0); }
    $pad[] = $p;
}
"#;

/// Opening more than 256 streams used to zero bytes past `_eof_flags` and segfault (rc 139).
#[test]
fn test_fopen_beyond_256_descriptors_does_not_crash() {
    if !ensure_fd_headroom("test_fopen_beyond_256_descriptors_does_not_crash") {
        return;
    }
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
$h = [];
for ($i = 0; $i < 300; $i++) { $h[] = fopen("x_" . $i, "w+"); }
echo "opened ", count($h), "\n";
fwrite($h[299], "last");
rewind($h[299]);
echo fread($h[299], 10), "\n";
foreach ($h as $f) { fclose($f); }
echo "closed\n";
"#,
    );
    assert_eq!(out, "opened 300\nlast\nclosed\n");
    let _ = fs::remove_dir_all(&dir);
}

/// File reads/writes, the `feof()` loop, metadata, chunk size, built-in filters on both
/// directions, descriptor reuse, tmpfile, popen, opendir and a socket pair all above fd 300.
#[test]
fn test_high_fd_stream_builtins_match_php() {
    if !ensure_fd_headroom("test_high_fd_stream_builtins_match_php") {
        return;
    }
    let source = format!(
        "{PAD_FDS}{}",
        r#"
$path = "probe.txt";
$f = fopen($path, "w+");
var_dump(fwrite($f, "alpha\nbeta\ngamma\n"));
rewind($f);
var_dump(fgets($f));
var_dump(fread($f, 5));
var_dump(feof($f));
$n = 0;
while (!feof($f)) { $line = fgets($f); if ($line !== false) { $n++; echo "line:", $line; } }
var_dump($n, feof($f));
$m = stream_get_meta_data($f);
var_dump($m["eof"], $m["seekable"]);
var_dump(stream_set_chunk_size($f, 4096));
var_dump(stream_set_chunk_size($f, 1024));
var_dump(fclose($f));
$w = fopen($path, "w");
stream_filter_append($w, "string.toupper", STREAM_FILTER_WRITE);
fwrite($w, "shout\n");
fclose($w);
echo file_get_contents($path);
$r = fopen($path, "r");
stream_filter_append($r, "string.toupper", STREAM_FILTER_READ);
var_dump(fread($r, 100));
fclose($r);
$r2 = fopen($path, "r");
var_dump(feof($r2), fread($r2, 100));
fclose($r2);
unlink($path);
$t = tmpfile();
fwrite($t, "tmp-data");
rewind($t);
var_dump(stream_get_contents($t));
var_dump(feof($t));
fclose($t);
$pp = popen("echo piped", "r");
var_dump(fgets($pp));
var_dump(pclose($pp));
$dir = "probe_dir";
mkdir($dir);
touch($dir . "/one");
$d = opendir($dir);
$names = [];
while (($e = readdir($d)) !== false) { $names[] = $e; }
sort($names);
echo implode(",", $names), "\n";
rewinddir($d);
var_dump(readdir($d) !== false);
closedir($d);
unlink($dir . "/one");
rmdir($dir);
$pair = stream_socket_pair(STREAM_PF_UNIX, STREAM_SOCK_STREAM, STREAM_IPPROTO_IP);
fwrite($pair[0], "ping\n");
var_dump(fgets($pair[1]));
fclose($pair[0]);
var_dump(fgets($pair[1]), feof($pair[1]));
fclose($pair[1]);
foreach ($pad as $p) { fclose($p); }
echo "done\n";
"#
    );
    let (out, dir) = compile_and_run_in_dir(&source);
    assert_eq!(
        out,
        concat!(
            "int(17)\n",
            "string(6) \"alpha\n\"\n",
            "string(5) \"beta\n\"\n",
            "bool(false)\n",
            "line:gamma\n",
            "int(1)\n",
            "bool(true)\n",
            "bool(true)\n",
            "bool(true)\n",
            "int(8192)\n",
            "int(4096)\n",
            "bool(true)\n",
            "SHOUT\n",
            "string(6) \"SHOUT\n\"\n",
            "bool(false)\n",
            "string(6) \"SHOUT\n\"\n",
            "string(8) \"tmp-data\"\n",
            "bool(true)\n",
            "string(6) \"piped\n\"\n",
            "int(0)\n",
            ".,..,one\n",
            "bool(true)\n",
            "string(5) \"ping\n\"\n",
            "bool(false)\n",
            "bool(true)\n",
            "done\n",
        )
    );
    let _ = fs::remove_dir_all(&dir);
}

/// User filters (per-fd instance pairs), `glob://` directory handles (registered on a `dup`ed
/// fd, previously refused above 255) and the zlib write filter's per-fd stream above fd 300.
#[test]
fn test_high_fd_user_filter_glob_and_zlib_match_php() {
    if !ensure_fd_headroom("test_high_fd_user_filter_glob_and_zlib_match_php") {
        return;
    }
    let source = format!(
        "{}{}",
        PAD_FDS.replacen(
            "<?php\n",
            r#"<?php
class Shout extends php_user_filter {
    public function filter($in, $out, &$consumed, bool $closing): int {
        while ($bucket = stream_bucket_make_writeable($in)) {
            $bucket->data = strtoupper($bucket->data);
            $consumed += $bucket->datalen;
            stream_bucket_append($out, $bucket);
        }
        return PSFS_PASS_ON;
    }
}
"#,
            1,
        ),
        r#"
stream_filter_register("shout", "Shout");
$w = fopen("user.txt", "w");
stream_filter_append($w, "shout", STREAM_FILTER_WRITE);
fwrite($w, "quiet words\n");
fclose($w);
echo file_get_contents("user.txt");
$r = fopen("user.txt", "r");
stream_filter_append($r, "shout", STREAM_FILTER_READ);
var_dump(fread($r, 100));
fclose($r);
unlink("user.txt");
mkdir("g");
touch("g/a.txt");
touch("g/b.txt");
$d = opendir("glob://g/*.txt");
$names = [];
while (($e = readdir($d)) !== false) { $names[] = basename($e); }
sort($names);
echo implode(",", $names), "\n";
rewinddir($d);
var_dump(basename(readdir($d)));
closedir($d);
unlink("g/a.txt");
unlink("g/b.txt");
rmdir("g");
$z = fopen("z.bin", "w");
stream_filter_append($z, "zlib.deflate", STREAM_FILTER_WRITE);
fwrite($z, str_repeat("abc", 100));
fclose($z);
var_dump(strlen(gzinflate(file_get_contents("z.bin"))));
unlink("z.bin");
foreach ($pad as $p) { fclose($p); }
echo "done\n";
"#
    );
    let (out, dir) = compile_and_run_in_dir(&source);
    assert_eq!(
        out,
        concat!(
            "QUIET WORDS\n",
            "string(12) \"QUIET WORDS\n\"\n",
            "a.txt,b.txt\n",
            "string(5) \"a.txt\"\n",
            "int(300)\n",
            "done\n",
        )
    );
    let _ = fs::remove_dir_all(&dir);
}

/// The grown tables live outside the PHP heap, so a high-fd program stays heap-debug clean.
#[test]
fn test_high_fd_tables_are_heap_debug_clean() {
    if !ensure_fd_headroom("test_high_fd_tables_are_heap_debug_clean") {
        return;
    }
    let source = format!(
        "{PAD_FDS}{}",
        r#"
$t = tmpfile();
stream_filter_append($t, "string.toupper", STREAM_FILTER_WRITE);
fwrite($t, "abc");
rewind($t);
while (!feof($t)) { echo fread($t, 2); }
echo "|", stream_set_chunk_size($t, 512), "\n";
fclose($t);
$pp = popen("echo hi", "r");
echo fgets($pp);
pclose($pp);
foreach ($pad as $p) { fclose($p); }
"#
    );
    let output = compile_and_run_with_heap_debug(&source);
    assert!(output.success, "{:?}\n{}", output.status, output.stderr);
    assert_eq!(output.stdout, "ABC|8192\nhi\n");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}
