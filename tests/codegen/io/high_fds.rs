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
    if !ensure_fd_headroom("test_fopen_beyond_256_descriptors_does_not_crash", NEEDED_FDS) {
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
    if !ensure_fd_headroom("test_high_fd_stream_builtins_match_php", NEEDED_FDS) {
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
    if !ensure_fd_headroom("test_high_fd_user_filter_glob_and_zlib_match_php", NEEDED_FDS) {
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
    if !ensure_fd_headroom("test_high_fd_tables_are_heap_debug_clean", NEEDED_FDS) {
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

/// fclose must retire the fd's chunk size and EOF flag: the next stream PHP hands the same
/// descriptor number starts fresh. Above fd 255 the chunk size used to leak (4096 instead of
/// PHP's 8192); at any fd an exhausted file's EOF leaked into the next popen().
#[test]
fn test_fclose_retires_chunk_size_and_eof_for_reused_fd() {
    if !ensure_fd_headroom("test_fclose_retires_chunk_size_and_eof_for_reused_fd", NEEDED_FDS) {
        return;
    }
    let source = format!(
        "{PAD_FDS}{}",
        r#"
$f = fopen("/dev/null", "r");
var_dump(stream_set_chunk_size($f, 4096));
fclose($f);
$g = fopen("/dev/null", "r");
var_dump(stream_set_chunk_size($g, 100));
fclose($g);
file_put_contents("a.txt", "x");
$h = fopen("a.txt", "r");
while (!feof($h)) { fread($h, 10); }
var_dump(feof($h));
fclose($h);
$p = popen("echo hi", "r");
var_dump(feof($p));
echo fgets($p);
pclose($p);
foreach ($pad as $q) { fclose($q); }
"#
    );
    let (out, dir) = compile_and_run_in_dir(&source);
    assert_eq!(out, "int(8192)\nint(8192)\nbool(true)\nbool(false)\nhi\n");
    let _ = fs::remove_dir_all(&dir);
}

/// The same EOF reuse at low descriptor numbers, with no padding (pre-existing bug).
#[test]
fn test_fclose_retires_eof_before_popen_reuses_low_fd() {
    let (out, dir) = compile_and_run_in_dir(
        r#"<?php
file_put_contents("a.txt", "x");
$f = fopen("a.txt", "r");
while (!feof($f)) { fread($f, 10); }
fclose($f);
$p = popen("echo hi", "r");
var_dump(feof($p));
echo fgets($p);
pclose($p);
"#,
    );
    assert_eq!(out, "bool(false)\nhi\n");
    let _ = fs::remove_dir_all(&dir);
}

/// Filters on user-wrapper streams (synthetic descriptors) have no per-fd entry yet. PHP
/// applies them (`closed:ABC[DEF]` then `onClose`); elephc reports `false` instead of
/// claiming success while dropping the filter, and never leaks a user filter instance.
#[test]
fn test_filters_on_user_wrapper_streams_are_refused_without_leaking() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
class MemW {
    public $context;
    private string $d = "";
    public function stream_open(string $path, string $mode, int $options, ?string &$opened): bool { return true; }
    public function stream_write(string $data): int { $this->d .= $data; return strlen($data); }
    public function stream_eof(): bool { return true; }
    public function stream_close(): void { echo "closed:", $this->d, "\n"; }
}
class Brk extends php_user_filter {
    public function filter($in, $out, &$consumed, bool $closing): int {
        while ($b = stream_bucket_make_writeable($in)) { $consumed += $b->datalen; stream_bucket_append($out, $b); }
        return PSFS_PASS_ON;
    }
    public function onClose(): void { echo "onClose\n"; }
}
stream_wrapper_register("memw", "MemW");
stream_filter_register("brk", "Brk");
$h = fopen("memw://x", "w+");
var_dump(stream_filter_append($h, "string.toupper", STREAM_FILTER_WRITE));
var_dump(stream_filter_append($h, "brk", STREAM_FILTER_WRITE));
fwrite($h, "abc");
fclose($h);
"#,
    );
    assert!(output.success, "{:?}\n{}", output.status, output.stderr);
    assert_eq!(output.stdout, "bool(false)\nbool(false)\nclosed:abc\n");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// `fsockopen("tls://...")` publishes its TLS session in the growable `_tls_sessions` table, so a
/// socket above fd 300 still routes `fwrite()` through elephc-tls: the loopback peer must see
/// a TLS handshake record (0x16) rather than the plaintext payload.
#[test]
fn test_high_fd_fsockopen_tls_routes_writes_through_the_session() {
    if !ensure_fd_headroom("test_high_fd_fsockopen_tls_routes_writes_through_the_session", NEEDED_FDS) {
        return;
    }
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind loopback port");
    let port = listener.local_addr().expect("local addr").port();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use std::io::Read;
        let Ok((mut tcp, _)) = listener.accept() else {
            return;
        };
        use std::io::Write;
        let _ = tcp.set_read_timeout(Some(std::time::Duration::from_secs(10)));
        let mut first = [0u8; 1];
        let byte = match tcp.read(&mut first) {
            Ok(1) => Some(first[0]),
            _ => None,
        };
        let _ = tx.send(byte);
        // Drain the ClientHello and answer with a fatal handshake_failure alert, so the
        // client's handshake fails at once; keep the socket open until the client closes it
        // so its close_notify never hits a reset peer.
        let mut rest = [0u8; 65536];
        let _ = tcp.read(&mut rest);
        let _ = tcp.write_all(&[0x15, 0x03, 0x03, 0x00, 0x02, 0x02, 0x28]);
        while matches!(tcp.read(&mut rest), Ok(n) if n > 0) {}
    });
    let source = format!(
        "{PAD_FDS}{}",
        r#"
$s = fsockopen("tls://127.0.0.1", __PORT__);
var_dump(is_resource($s));
// Never runs: it only makes the program link the elephc-tls bridge.
if ($argc > 99) { stream_socket_enable_crypto($s, true); }
@fwrite($s, "plain");
fclose($s);
foreach ($pad as $q) { fclose($q); }
echo "done\n";
"#
        .replace("__PORT__", &port.to_string())
    );
    let (out, dir) = compile_and_run_in_dir(&source);
    assert_eq!(out, "bool(true)\ndone\n");
    let first = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("loopback peer reported the first byte");
    assert_eq!(first, Some(0x16), "the write must start a TLS handshake record");
    let _ = fs::remove_dir_all(&dir);
}

/// php://memory and php://temp streams opened above fd 300 keep their origin stamp: the
/// `_stream_origin` table grows like the other per-fd tables, so `stream_get_meta_data()`
/// reports PHP's `PHP`/`MEMORY`/`TEMP` shape instead of a plain `STDIO` stream, and a closed
/// stream's stamp is not inherited by the plain tmpfile() or file that reuses its number.
#[test]
fn test_high_fd_php_memory_temp_metadata_match_php() {
    if !ensure_fd_headroom("test_high_fd_php_memory_temp_metadata_match_php", NEEDED_FDS) {
        return;
    }
    let source = format!(
        "{PAD_FDS}{}",
        r#"
$m = fopen('php://memory', 'w+');
$mm = stream_get_meta_data($m);
echo $mm['wrapper_type'], '|', $mm['stream_type'], '|', $mm['mode'], '|', $mm['uri'], '|', implode(',', array_keys($mm)), "\n";
$t = fopen('php://temp', 'r');
$tm = stream_get_meta_data($t);
echo $tm['wrapper_type'], '|', $tm['stream_type'], '|', $tm['mode'], '|', $tm['uri'], '|', implode(',', array_keys($tm)), "\n";
$a = fopen('php://temp/maxmemory:64', 'a');
$am = stream_get_meta_data($a);
echo $am['wrapper_type'], '|', $am['stream_type'], '|', $am['mode'], "\n";
fclose($m);
fclose($t);
fclose($a);
$f = tmpfile();
$fm = stream_get_meta_data($f);
echo $fm['wrapper_type'], '|', $fm['stream_type'], "\n";
fclose($f);
$g = fopen('probe.txt', 'w');
$gm = stream_get_meta_data($g);
echo $gm['wrapper_type'], '|', $gm['stream_type'], '|', $gm['mode'], "\n";
fclose($g);
foreach ($pad as $q) { fclose($q); }
"#
    );
    let (out, dir) = compile_and_run_in_dir(&source);
    assert_eq!(
        out,
        "PHP|MEMORY|w+b|php://memory|timed_out,blocked,eof,wrapper_type,stream_type,mode,unread_bytes,seekable,uri\n\
         PHP|TEMP|rb|php://temp|wrapper_type,stream_type,mode,unread_bytes,seekable,uri\n\
         PHP|TEMP|a+b\n\
         plainfile|STDIO\n\
         plainfile|STDIO|w\n"
    );
    let _ = fs::remove_dir_all(&dir);
}
