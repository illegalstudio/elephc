//! Purpose:
//! Checks the run-time stream layer behind `compress.zlib://`, `compress.bzip2://` and
//! `php://filter` reads through `file_get_contents()` and `fopen()`.
//!
//! Called from:
//! - The codegen integration harness, io domain.
//!
//! Key details:
//! - Expected outputs come from PHP 8.5.10 built with ext/zlib and ext/bz2.
//! - Every program writes its own fixtures; the corrupt zlib data is made of hand-built stored
//!   blocks, so every zlib build decodes the same bytes.
//! - `path()` hides a literal from the compiler, so a URL also takes the run-time route.

use crate::support::*;

use super::streams::{build_minimal_phar, spawn_https_server, write_signed_phar_fixture};

/// `compress.zlib://` follows gzread(): gzip members decode in order, trailing bytes that are not
/// gzip are ignored, plain input passes through, and literal and run-time URLs behave alike.
#[test]
fn test_runtime_compress_zlib_reads_gzip_members_like_gzread() {
    let (out, _dir) = compile_and_run_in_dir(
        r##"<?php
function gz(string $data): string {
    return "\x1f\x8b\x08\x00\x00\x00\x00\x00\x00\x03" . gzdeflate($data) . pack("V", crc32($data)) . pack("V", strlen($data));
}
function path(string $name): string { return strrev(strrev($name)); }
file_put_contents("one.gz", gz("gzip member\n"));
file_put_contents("multi.gz", gz("first\n") . gz("second\n") . "trailing bytes");
file_put_contents("plain.txt", "not compressed\n");
echo file_get_contents("compress.zlib://one.gz");
echo file_get_contents("compress.zlib://multi.gz");
echo file_get_contents("compress.zlib://plain.txt");
echo file_get_contents(path("COMPRESS.ZLIB://one.gz"));
$h = fopen("compress.zlib://multi.gz", "r");
echo fgets($h);
var_dump(feof($h));
echo stream_get_contents($h);
var_dump(feof($h));
fclose($h);
$h = fopen(path("compress.zlib://one.gz"), path("rb"));
echo fread($h, 4), "|", ftell($h), "\n";
fclose($h);
"##,
    );
    assert_eq!(
        out,
        r##"gzip member
first
second
not compressed
gzip member
first
bool(false)
second
bool(true)
gzip|4
"##
    );
}

/// A truncated gzip member keeps what decoded, a data error keeps the 8 KiB php read during
/// which gzread() began the failing fetch (zlib 1.3.2), and the `zlib.inflate` filter drops
/// the failing 8 KiB input chunk with php's notice.
#[test]
fn test_runtime_zlib_errors_keep_php_read_granularity() {
    let (out, _dir) = compile_and_run_in_dir(
        r##"<?php
// Raw deflate built from stored blocks, so every zlib build reads the same bytes.
function stored(string $data, int $block, int $broken = -1): string {
    $out = "";
    $count = intdiv(strlen($data) + $block - 1, $block);
    for ($i = 0; $i < $count; $i++) {
        $part = substr($data, $i * $block, $block);
        $len = strlen($part);
        $nlen = $i === $broken ? $len : $len ^ 0xffff;
        $out .= chr($i === $count - 1 ? 1 : 0) . pack("v", $len) . pack("v", $nlen) . $part;
    }
    return $out;
}
function gz(string $deflate, string $data): string {
    return "\x1f\x8b\x08\x00\x00\x00\x00\x00\x00\x03" . $deflate . pack("V", crc32($data)) . pack("V", strlen($data));
}
$big = "";
for ($i = 0; $i < 180000; $i++) {
    $big .= chr(65 + ($i * 7 + intdiv($i, 26)) % 26);
}
set_error_handler(function (int $level, string $message): bool { echo "[$level] $message\n"; return true; });
$member = gz(stored($big, 10000), $big);
file_put_contents("trunc.gz", substr($member, 0, 70000));
$out = file_get_contents("compress.zlib://trunc.gz");
echo strlen($out), " ", $out === substr($big, 0, strlen($out)) ? "prefix" : "different", "\n";
file_put_contents("corrupt.gz", gz(stored("kept member\n", 100), "kept member\n") . gz(stored($big, 10000, 10), $big));
$out = file_get_contents("compress.zlib://corrupt.gz");
echo strlen($out), " ", $out === substr("kept member\n" . $big, 0, strlen($out)) ? "prefix" : "different", "\n";
file_put_contents("corrupt.deflate", stored($big, 10000, 10));
$out = file_get_contents("php://filter/read=zlib.inflate/resource=corrupt.deflate");
echo strlen($out), " ", $out === substr($big, 0, strlen($out)) ? "prefix" : "different", "\n";
file_put_contents("whole.deflate", stored($big, 10000));
$out = file_get_contents("php://filter/read=zlib.inflate/resource=whole.deflate");
echo strlen($out), " ", $out === $big ? "same" : "different", "\n";
$b64 = file_get_contents("php://filter/read=convert.base64-encode/resource=trunc.gz");
echo strlen($b64), " ", $b64 === base64_encode(file_get_contents("trunc.gz")) ? "same" : "different", "\n";
"##,
    );
    assert_eq!(
        out,
        r##"69955 prefix
100012 prefix
[8] file_get_contents(): zlib: data error
98254 prefix
180000 same
93336 same
"##
    );
}

/// `compress.bzip2://` and `bzip2.decompress` read the first bzip2 stream; plain or truncated
/// input reads empty, and fopen() modes follow php's bzip2 wrapper.
#[test]
fn test_runtime_compress_bzip2_reads_first_stream_with_php_modes() {
    let (out, _dir) = compile_and_run_in_dir(
        r##"<?php
file_put_contents("two.bz2", hex2bin("425a68343141592653597813c082000001c10000100201a000219a68334d0cbc5dc914e14241e04f0208425a68343141592653592eb71ad700000141800010000084802000219a68334d073c5dc914e14240badc6b5c"));
file_put_contents("plain.txt", "not compressed\n");
echo file_get_contents("compress.bzip2://two.bz2");
var_dump(file_get_contents("compress.bzip2://plain.txt"));
echo file_get_contents("php://filter/read=bzip2.decompress/resource=two.bz2");
$whole = file_get_contents("two.bz2");
file_put_contents("trunc.bz2", substr($whole, 0, 30));
var_dump(file_get_contents("compress.bzip2://trunc.bz2"));
foreach (["r", "rb", "r+", "x", "9", "rx", "wr", "ab", "zz", ""] as $mode) {
    $h = @fopen("compress.bzip2://two.bz2", $mode);
    echo "'$mode': ", $h === false ? "false" : fread($h, 3), "\n";
}
echo file_get_contents("compress.zlib://compress.bzip2://two.bz2");
"##,
    );
    assert_eq!(
        out,
        r##"one
string(0) ""
one
string(0) ""
'r': one
'rb': one
'r+': one
'x': one
'9': one
'rx': one
'wr': one
'ab': false
'zz': false
'': false
one
"##
    );
}

/// Wrapper failures warn once with php's text, refused fopen() modes fail, and inner streams that
/// cannot be cast to a descriptor warn as php does.
#[test]
fn test_runtime_compress_wrapper_failures_and_inner_streams() {
    let (out, _dir) = compile_and_run_in_dir(
        r##"<?php
file_put_contents("plain.txt", "Hello wrapped world\n");
set_error_handler(function (int $level, string $message): bool { echo "[$level] $message\n"; return true; });
var_dump(file_get_contents("compress.zlib://missing.gz"));
var_dump(fopen("compress.bzip2://missing.bz2", "r"));
foreach (["r+", "x", "c", "", "e", "rz"] as $mode) {
    $h = fopen("compress.zlib://plain.txt", $mode);
    echo "'$mode': ", $h === false ? "false" : fread($h, 5), "\n";
}
try { file_get_contents("compress.zlib://"); } catch (ValueError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
var_dump(file_get_contents("compress.zlib://php://memory"));
var_dump(file_get_contents("compress.zlib://php://temp"));
var_dump(file_get_contents("compress.zlib://compress.zlib://plain.txt"));
var_dump(file_get_contents("compress.bzip2://compress.bzip2://plain.txt"));
var_dump(file_get_contents("compress.zlib://php://filter/read=string.toupper/resource=plain.txt"));
echo file_get_contents("compress.zlib://php://filter/read=/resource=plain.txt");
var_dump(file_get_contents("compress.zlib://file://relative.txt"));
echo file_get_contents("compress.zlib://file://" . getcwd() . "/plain.txt");
"##,
    );
    assert_eq!(
        out,
        r##"[2] file_get_contents(compress.zlib://missing.gz): Failed to open stream: operation failed
bool(false)
[2] fopen(compress.bzip2://missing.bz2): Failed to open stream: operation failed
bool(false)
[2] fopen(compress.zlib://plain.txt): Failed to open stream: operation failed
'r+': false
[2] fopen(compress.zlib://plain.txt): Failed to open stream: operation failed
'x': false
[2] fopen(compress.zlib://plain.txt): Failed to open stream: operation failed
'c': false
[2] fopen(compress.zlib://plain.txt): Failed to open stream: operation failed
'': false
[2] fopen(compress.zlib://plain.txt): Failed to open stream: operation failed
'e': false
'rz': Hello
ValueError: Path must not be empty
[2] file_get_contents(): Cannot represent a stream of type MEMORY as a File Descriptor
[2] file_get_contents(compress.zlib://php://memory): Failed to open stream: operation failed
bool(false)
string(0) ""
[2] file_get_contents(): Cannot represent a stream of type ZLIB as a File Descriptor
[2] file_get_contents(compress.zlib://compress.zlib://plain.txt): Failed to open stream: operation failed
bool(false)
[2] file_get_contents(): Cannot represent a stream of type BZip2 as a File Descriptor
[2] file_get_contents(compress.bzip2://compress.bzip2://plain.txt): Failed to open stream: operation failed
bool(false)
[2] file_get_contents(): Cannot cast a filtered stream on this system
[2] file_get_contents(compress.zlib://php://filter/read=string.toupper/resource=plain.txt): Failed to open stream: operation failed
bool(false)
Hello wrapped world
[2] file_get_contents(compress.zlib://file://relative.txt): Failed to open stream: operation failed
bool(false)
Hello wrapped world
"##
    );
}

/// Run-time `php://filter` URLs apply their read chain in order, with php's name matching, url
/// decoding, nesting and the `consumed` filter.
#[test]
fn test_runtime_php_filter_read_chains() {
    let (out, _dir) = compile_and_run_in_dir(
        r##"<?php
function path(string $name): string { return strrev(strrev($name)); }
file_put_contents("plain.txt", "Hello wrapped world\n");
file_put_contents("raw.deflate", gzdeflate("inflated through the filter\n"));
echo file_get_contents("php://filter/read=string.toupper|string.rot13/resource=plain.txt");
echo file_get_contents("php://filter/string.toupper/resource=plain.txt");
echo file_get_contents("php://filter/read=string.rot13/read=string.toupper/resource=plain.txt");
echo file_get_contents("php://filter/read=convert.base64-encode|convert.base64-decode/resource=plain.txt");
echo file_get_contents("php://filter/read=convert.BASE64-encode/resource=plain.txt"), "\n";
echo file_get_contents("php://filter/read=zlib.inflate/resource=raw.deflate");
echo file_get_contents("php://filter/read=zlib.INFLATE/resource=raw.deflate");
echo file_get_contents("php://filter/read=string.toupper%00ignored/resource=plain.txt");
var_dump(file_get_contents("php://filter/read=consumed/resource=plain.txt"));
echo file_get_contents("php://filter/read=string.rot13/resource=php://filter/read=string.toupper/resource=plain.txt");
echo file_get_contents(path("php://filter/read=string.toupper/resource=plain.txt"));
var_dump(file_get_contents("php://filter/read=string.toupper/resource=php://temp"));
$h = fopen("php://filter/read=string.toupper/resource=plain.txt", "r");
echo fgets($h);
fclose($h);
$h = fopen(path("php://filter/read=convert.base64-encode/resource=plain.txt"), path("rb"));
echo fread($h, 8), "\n";
fclose($h);
"##,
    );
    assert_eq!(
        out,
        r##"URYYB JENCCRQ JBEYQ
HELLO WRAPPED WORLD
URYYB JENCCRQ JBEYQ
Hello wrapped world
SGVsbG8gd3JhcHBlZCB3b3JsZAo=
inflated through the filter
inflated through the filter
HELLO WRAPPED WORLD
string(0) ""
URYYB JENCCRQ JBEYQ
HELLO WRAPPED WORLD
string(0) ""
HELLO WRAPPED WORLD
SGVsbG8g
"##
    );
}

/// Unknown filters warn and are skipped, a failing decoder notices, and a missing or empty
/// resource fails like php.
#[test]
fn test_runtime_php_filter_diagnostics() {
    let (out, _dir) = compile_and_run_in_dir(
        r##"<?php
file_put_contents("plain.txt", "Hello wrapped world\n");
set_error_handler(function (int $level, string $message): bool { echo "[$level] $message\n"; return true; });
echo file_get_contents("php://filter/read=nope|convert.nope|zlib.nope/resource=plain.txt");
echo file_get_contents("php://filter/read=string.toupper%7Cstring.rot13/resource=plain.txt");
echo file_get_contents("php://filter/read=string.toupper/write=bogus|string.rot13/resource=plain.txt");
echo file_get_contents("php://filter/read=string+toupper/resource=plain.txt");
echo file_get_contents("php://filter/resource=plain.txt");
var_dump(file_get_contents("php://filter/read=zlib.inflate/resource=plain.txt"));
var_dump(file_get_contents("php://filter/read=string.toupper/resource=missing.txt"));
try { file_get_contents("php://filter/read=string.toupper"); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { file_get_contents("php://filter/read=string.toupper/resource="); } catch (ValueError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
"##,
    );
    assert_eq!(
        out,
        r##"[2] file_get_contents(): Unable to locate filter "nope"
[2] file_get_contents(): Unable to create filter (nope)
[2] file_get_contents(): Unable to create or locate filter "convert.nope"
[2] file_get_contents(): Unable to create filter (convert.nope)
[2] file_get_contents(): Unable to create or locate filter "zlib.nope"
[2] file_get_contents(): Unable to create filter (zlib.nope)
Hello wrapped world
[2] file_get_contents(): Unable to locate filter "string.toupper|string.rot13"
[2] file_get_contents(): Unable to create filter (string.toupper|string.rot13)
Hello wrapped world
[2] file_get_contents(): Unable to locate filter "bogus"
[2] file_get_contents(): Unable to create filter (bogus)
HELLO WRAPPED WORLD
[2] file_get_contents(): Unable to locate filter "string toupper"
[2] file_get_contents(): Unable to create filter (string toupper)
Hello wrapped world
[2] file_get_contents(): Unable to locate filter "resource=plain.txt"
[2] file_get_contents(): Unable to create filter (resource=plain.txt)
Hello wrapped world
[8] file_get_contents(): zlib: data error
string(0) ""
[2] file_get_contents(php://filter/read=string.toupper/resource=missing.txt): Failed to open stream: operation failed
bool(false)
Error: No URL resource specified
ValueError: Path must not be empty
"##
    );
}

/// A user wrapper registered for `compress.zlib` takes the scheme over from the built-in reader.
#[test]
fn test_runtime_compress_zlib_yields_to_user_wrapper() {
    let (out, _dir) = compile_and_run_in_dir(
        r##"<?php
class UpperWrapper {
    public $context;
    private string $data = "";
    private int $pos = 0;
    public function stream_open(string $path, string $mode, int $options, ?string &$opened): bool {
        $this->data = strtoupper($path);
        return true;
    }
    public function stream_read(int $count): string|false {
        $chunk = substr($this->data, $this->pos, $count);
        $this->pos += strlen($chunk);
        return $chunk;
    }
    public function stream_eof(): bool { return $this->pos >= strlen($this->data); }
    public function stream_stat(): array|false { return []; }
}
stream_wrapper_unregister("compress.zlib");
var_dump(stream_wrapper_register("compress.zlib", "UpperWrapper"));
echo file_get_contents("compress.zlib://a.gz"), "\n";
$h = fopen("compress.zlib://b.gz", "r");
echo fread($h, 100), "\n";
"##,
    );
    assert_eq!(
        out,
        r##"bool(true)
COMPRESS.ZLIB://A.GZ
COMPRESS.ZLIB://B.GZ
"##
    );
}

/// A literal `php://filter` URL opened with a mode known only at run time picks its route when the
/// call runs: a reading mode builds php's whole read chain, a writing mode keeps the write chain.
#[test]
fn test_runtime_php_filter_literal_url_with_runtime_mode() {
    let (out, _dir) = compile_and_run_in_dir(
        r##"<?php
function path(string $name): string { return strrev(strrev($name)); }
set_error_handler(function (int $level, string $message): bool { echo "[$level] $message\n"; return true; });
file_put_contents("plain.txt", "Hello wrapped world\n");
file_put_contents("raw.deflate", gzdeflate("inflated through the filter\n"));
$read = path("r");
echo stream_get_contents(fopen("php://filter/read=string.toupper|string.rot13/resource=plain.txt", $read));
echo stream_get_contents(fopen("php://filter/read=zlib.inflate/resource=raw.deflate", $read));
$h = fopen("php://filter/write=string.toupper/resource=out.txt", path("w"));
fwrite($h, "written through the chain\n");
fclose($h);
echo file_get_contents("out.txt");
$h = fopen("php://filter/read=string.toupper/resource=plain.txt", path("r+"));
echo fread($h, 5), "\n";
fclose($h);
"##,
    );
    assert_eq!(
        out,
        r##"URYYB JENCCRQ JBEYQ
inflated through the filter
WRITTEN THROUGH THE CHAIN
HELLO
"##
    );
}

/// A literal wrapper URL whose resource is a `phar://` entry links and publishes the phar reader:
/// `php://filter` reads the entry, and the compress wrappers fail like php, which cannot cast a
/// phar stream to a descriptor. The lowercase scheme is used because elephc does not yet match
/// `PHAR://` (#2919).
#[test]
fn test_runtime_wrappers_over_inner_phar_entry() {
    let phar = build_minimal_phar(&[("hello.txt", b"Hello from phar!\n")]);
    let path = std::env::temp_dir().join(format!("elephc_rtw_inner_{}.phar", std::process::id()));
    write_signed_phar_fixture(&path, &phar);
    let out = compile_and_run(&format!(
        r##"<?php
set_error_handler(function (int $level, string $message): bool {{
    echo "[$level] ", str_replace("{p}", "P", $message), "\n";
    return true;
}});
echo file_get_contents("php://filter/read=string.toupper/resource=phar://{p}/hello.txt");
$h = fopen("php://filter/read=string.rot13/resource=phar://{p}/hello.txt", "r");
echo fgets($h);
fclose($h);
var_dump(file_get_contents("compress.zlib://phar://{p}/hello.txt"));
var_dump(fopen("compress.zlib://phar://{p}/hello.txt", "r"));
var_dump(file_get_contents("compress.zlib://phar://{p}/nope.txt"));
"##,
        p = path.display()
    ));
    std::fs::remove_file(&path).ok();
    assert_eq!(
        out,
        r##"HELLO FROM PHAR!
Uryyb sebz cune!
[2] file_get_contents(): Cannot represent a stream of type phar stream as a File Descriptor
[2] file_get_contents(compress.zlib://phar://P/hello.txt): Failed to open stream: operation failed
bool(false)
[2] fopen(): Cannot represent a stream of type phar stream as a File Descriptor
[2] fopen(compress.zlib://phar://P/hello.txt): Failed to open stream: operation failed
bool(false)
[2] file_get_contents(compress.zlib://phar://P/nope.txt): Failed to open stream: operation failed
bool(false)
"##
    );
}

/// A literal wrapper URL whose resource is `https://` links and publishes the TLS bridge, so the
/// inner request runs with the default context's ssl options.
#[test]
fn test_runtime_wrappers_over_inner_https_resource() {
    let (_filter_server, filter_port) = spawn_https_server(b"filtered over https");
    let (_zlib_server, zlib_port) = spawn_https_server(b"plain bytes over https");
    let out = compile_and_run(&format!(
        r##"<?php
stream_context_set_option(stream_context_get_default(), "ssl", "verify_peer", "0");
stream_context_set_option(stream_context_get_default(), "ssl", "verify_peer_name", "0");
echo file_get_contents("php://filter/read=string.toupper/resource=https://127.0.0.1:{filter_port}/a.txt"), "\n";
echo file_get_contents("compress.zlib://https://127.0.0.1:{zlib_port}/a.txt"), "\n";
"##
    ));
    assert_eq!(out, "FILTERED OVER HTTPS\nplain bytes over https\n");
}

/// A run-time wrapper URL opened only through `fopen()` links the TLS bridge, so an inner
/// `https://` resource opens even when no other call in the program asks for TLS.
#[test]
fn test_runtime_fopen_of_dynamic_wrapper_over_https() {
    let (_filter_server, filter_port) = spawn_https_server(b"filtered over https");
    let (_zlib_server, zlib_port) = spawn_https_server(b"plain bytes over https");
    let out = compile_and_run(&format!(
        r##"<?php
function path(string $name): string {{ return strrev(strrev($name)); }}
stream_context_set_option(stream_context_get_default(), "ssl", "verify_peer", "0");
stream_context_set_option(stream_context_get_default(), "ssl", "verify_peer_name", "0");
echo stream_get_contents(fopen(path("php://filter/read=string.toupper/resource=https://127.0.0.1:{filter_port}/a.txt"), "r")), "\n";
echo stream_get_contents(fopen(path("compress.zlib://https://127.0.0.1:{zlib_port}/a.txt"), "r")), "\n";
"##
    ));
    assert_eq!(out, "FILTERED OVER HTTPS\nplain bytes over https\n");
}

/// A wrapper's inner resource can be a `data:` URL (php's RFC 2397 rules: optional `//`,
/// validated media type and parameters, strict base64, url-decoded text, exact `data:`
/// spelling) or a `php://` stream: `fd/N` and `stdin` read standard input, `input` is empty in
/// the CLI and cannot be cast, `output` reads empty, and an unknown name warns under the
/// calling function. Failures stay quiet, as php's inner opens do.
#[test]
fn test_runtime_wrappers_over_data_urls_and_php_streams() {
    let out = compile_and_run_with_stdin(
        r##"<?php
set_error_handler(function (int $level, string $message): bool { echo "[$level] $message\n"; return true; });
function path(string $name): string { return strrev(strrev($name)); }
$h = fopen("php://filter/read=string.toupper/resource=data://text/plain,hello", "r");
var_dump(stream_get_contents($h));
$cases = ["data://text/plain,a%41+b", "data:text/plain,x", "data:,plain", "data://,x", "DATA://text/plain,up", "data://text/plain", "data://text,bad",
  "data://;base64,aGk=", "data://text/plain;base64,aGk", "data://text/plain;base64,a", "data://text/plain;base64,aG%20k=", "data://text/plain;base64,aG k=", "data://text/plain;base64,a*Gk=",
  "data://text/plain;charset=utf-8;base64,aGk=", "data://text/plain;charset=utf-8,y", "data://text/plain;foo,z", "data://text/plain;base64;x=y,aGk=",
  "data://;x=y,q", "data://;foo=ba,q", "data://text/plain;base64,aGk==", "data://text/plain;base64,aGk=x", "data://text/plain;mediatype=a/b,w", "data://a/b;c=d;base64x,q",
  "data://text;a=b/c,v", "data:text/plain;=v,e", "data://text/plain;a=,f", "data://,", "data:"];
foreach ($cases as $c) { echo $c, " => "; var_dump(file_get_contents(path("php://filter/read=string.rot13/resource=$c"))); }
var_dump(file_get_contents("compress.zlib://data://text/plain;base64,H4sIAAAAAAAAA0uvUsjMU0hJLEnkAgAkHpBCCwAAAA=="));
var_dump(file_get_contents("compress.zlib://data:text/plain,plain"));
var_dump(file_get_contents("php://filter/read=string.toupper/resource=php://fd/0"));
var_dump(file_get_contents("php://filter/read=string.toupper/resource=php://stdin"));
var_dump(file_get_contents("compress.zlib://php://stdin"));
var_dump(file_get_contents("php://filter/read=string.toupper/resource=php://input"));
var_dump(file_get_contents("compress.zlib://php://input"));
var_dump(file_get_contents("compress.zlib://php://output"));
var_dump(file_get_contents("php://filter/resource=php://output"));
var_dump(file_get_contents("php://filter/read=string.toupper/resource=php://fd/x"));
var_dump(file_get_contents("php://filter/read=string.toupper/resource=php://fd/99"));
var_dump(file_get_contents("php://filter/read=string.toupper/resource=php://fd/-1"));
var_dump(file_get_contents("php://filter/read=string.toupper/resource=php://bogus"));
var_dump(file_get_contents("compress.zlib://php://bogus"));
$h = fopen(path("php://filter/read=string.toupper/resource=php://bogus"), "r");
var_dump($h);
var_dump(file_get_contents("php://filter/read=string.toupper/resource=php://filter"));
"##,
        "stdin text\n",
    );
    assert_eq!(
        out,
        r##"string(5) "HELLO"
data://text/plain,a%41+b => string(4) "nN o"
data:text/plain,x => string(1) "k"
data:,plain => string(5) "cynva"
data://,x => string(1) "k"
DATA://text/plain,up => [2] file_get_contents(php://filter/read=string.rot13/resource=DATA://text/plain,up): Failed to open stream: operation failed
bool(false)
data://text/plain => [2] file_get_contents(php://filter/read=string.rot13/resource=data://text/plain): Failed to open stream: operation failed
bool(false)
data://text,bad => [2] file_get_contents(php://filter/read=string.rot13/resource=data://text,bad): Failed to open stream: operation failed
bool(false)
data://;base64,aGk= => string(2) "uv"
data://text/plain;base64,aGk => string(2) "uv"
data://text/plain;base64,a => [2] file_get_contents(php://filter/read=string.rot13/resource=data://text/plain;base64,a): Failed to open stream: operation failed
bool(false)
data://text/plain;base64,aG%20k= => [2] file_get_contents(php://filter/read=string.rot13/resource=data://text/plain;base64,aG%20k=): Failed to open stream: operation failed
bool(false)
data://text/plain;base64,aG k= => string(2) "uv"
data://text/plain;base64,a*Gk= => [2] file_get_contents(php://filter/read=string.rot13/resource=data://text/plain;base64,a*Gk=): Failed to open stream: operation failed
bool(false)
data://text/plain;charset=utf-8;base64,aGk= => string(2) "uv"
data://text/plain;charset=utf-8,y => string(1) "l"
data://text/plain;foo,z => [2] file_get_contents(php://filter/read=string.rot13/resource=data://text/plain;foo,z): Failed to open stream: operation failed
bool(false)
data://text/plain;base64;x=y,aGk= => [2] file_get_contents(php://filter/read=string.rot13/resource=data://text/plain;base64;x=y,aGk=): Failed to open stream: operation failed
bool(false)
data://;x=y,q => [2] file_get_contents(php://filter/read=string.rot13/resource=data://;x=y,q): Failed to open stream: operation failed
bool(false)
data://;foo=ba,q => [2] file_get_contents(php://filter/read=string.rot13/resource=data://;foo=ba,q): Failed to open stream: operation failed
bool(false)
data://text/plain;base64,aGk== => [2] file_get_contents(php://filter/read=string.rot13/resource=data://text/plain;base64,aGk==): Failed to open stream: operation failed
bool(false)
data://text/plain;base64,aGk=x => [2] file_get_contents(php://filter/read=string.rot13/resource=data://text/plain;base64,aGk=x): Failed to open stream: operation failed
bool(false)
data://text/plain;mediatype=a/b,w => string(1) "j"
data://a/b;c=d;base64x,q => [2] file_get_contents(php://filter/read=string.rot13/resource=data://a/b;c=d;base64x,q): Failed to open stream: operation failed
bool(false)
data://text;a=b/c,v => [2] file_get_contents(php://filter/read=string.rot13/resource=data://text;a=b/c,v): Failed to open stream: operation failed
bool(false)
data:text/plain;=v,e => string(1) "r"
data://text/plain;a=,f => string(1) "s"
data://, => string(0) ""
data: => [2] file_get_contents(php://filter/read=string.rot13/resource=data:): Failed to open stream: operation failed
bool(false)
string(11) "gz in data
"
string(5) "plain"
string(11) "STDIN TEXT
"
string(0) ""
string(0) ""
string(0) ""
[2] file_get_contents(): Cannot represent a stream of type Input as a File Descriptor
[2] file_get_contents(compress.zlib://php://input): Failed to open stream: operation failed
bool(false)
[2] file_get_contents(compress.zlib://php://output): Failed to open stream: operation failed
bool(false)
[2] file_get_contents(): Unable to locate filter "resource=php:"
[2] file_get_contents(): Unable to create filter (resource=php:)
[2] file_get_contents(): Unable to locate filter "output"
[2] file_get_contents(): Unable to create filter (output)
string(0) ""
[2] file_get_contents(php://filter/read=string.toupper/resource=php://fd/x): Failed to open stream: operation failed
bool(false)
[2] file_get_contents(php://filter/read=string.toupper/resource=php://fd/99): Failed to open stream: operation failed
bool(false)
[2] file_get_contents(php://filter/read=string.toupper/resource=php://fd/-1): Failed to open stream: operation failed
bool(false)
[2] file_get_contents(): Invalid php:// URL specified
[2] file_get_contents(php://filter/read=string.toupper/resource=php://bogus): Failed to open stream: operation failed
bool(false)
[2] file_get_contents(): Invalid php:// URL specified
[2] file_get_contents(compress.zlib://php://bogus): Failed to open stream: operation failed
bool(false)
[2] fopen(): Invalid php:// URL specified
[2] fopen(php://filter/read=string.toupper/resource=php://bogus): Failed to open stream: operation failed
bool(false)
[2] file_get_contents(): Invalid php:// URL specified
[2] file_get_contents(php://filter/read=string.toupper/resource=php://filter): Failed to open stream: operation failed
bool(false)
"##
    );
}

/// gzread() as zlib 1.3.2 runs it under php's 8 KiB reads: bytes after a member that fail
/// before producing output are ignored, a data error keeps everything up to the end of the
/// php read during which the failing 16 KiB fetch began (fetches restart at each member), and
/// input whose first four bytes are not a gzip header reads raw.
#[test]
fn test_runtime_compress_zlib_errors_follow_zlib_1_3_2_gzread() {
    let (out, _dir) = compile_and_run_in_dir(
        r##"<?php
// gzip members built from stored deflate blocks, so every zlib build decodes the same bytes.
function stored(string $data, int $block): string {
    $out = "";
    $count = max(1, intdiv(strlen($data) + $block - 1, $block));
    for ($i = 0; $i < $count; $i++) {
        $part = substr($data, $i * $block, $block);
        $len = strlen($part);
        $out .= chr($i === $count - 1 ? 1 : 0) . pack("v", $len) . pack("v", $len ^ 0xffff) . $part;
    }
    return $out;
}
function gz(string $data, int $crc_flip = 0): string {
    return "\x1f\x8b\x08\x00\x00\x00\x00\x00\x00\x03" . stored($data, 7000) . pack("V", crc32($data) ^ $crc_flip) . pack("V", strlen($data));
}
function text(int $n): string {
    $s = "";
    for ($i = 0; $i < $n; $i++) {
        $s .= chr(97 + ($i * 11 + intdiv($i, 26)) % 26);
    }
    return $s;
}
function check(string $name, string $bytes, string $plain): void {
    file_put_contents($name, $bytes);
    $out = file_get_contents("compress.zlib://$name");
    echo $name, ": ", strlen($out), " ", $out === substr($plain, 0, strlen($out)) ? "prefix" : "different", "\n";
}
$junk = "\x1f\x8b\xff\xff\xff";
foreach ([100, 10000, 20000] as $n) {
    check("junk_$n.gz", gz(text($n)) . $junk, text($n));
}
foreach ([100, 8193, 10000, 16384, 20000, 25000, 70000] as $n) {
    check("crc_$n.gz", gz(text($n), 1), text($n));
}
check("second_crc.gz", gz(text(5000)) . gz(text(30000), 1), text(5000) . text(30000));
check("late_crc.gz", gz(text(20000)) . gz(text(100), 1), text(20000) . text(100));
check("early_crc.gz", gz(text(8000)) . gz(text(10000), 1), text(8000) . text(10000));
check("zeros.gz", gz(text(300)) . str_repeat("\0", 64), text(300));
foreach (["magic" => "\x1f\x8b", "method" => "\x1f\x8b\x09\x00abc", "flags" => "\x1f\x8b\x08\xe0abc"] as $name => $raw) {
    file_put_contents("$name.gz", $raw);
    echo $name, ": ", bin2hex(file_get_contents("compress.zlib://$name.gz")), "\n";
}
"##,
    );
    assert_eq!(
        out,
        r##"junk_100.gz: 100 prefix
junk_10000.gz: 10000 prefix
junk_20000.gz: 20000 prefix
crc_100.gz: 100 prefix
crc_8193.gz: 8192 prefix
crc_10000.gz: 8192 prefix
crc_16384.gz: 8192 prefix
crc_20000.gz: 20000 prefix
crc_25000.gz: 24576 prefix
crc_70000.gz: 70000 prefix
second_crc.gz: 24576 prefix
late_crc.gz: 20100 prefix
early_crc.gz: 8192 prefix
zeros.gz: 300 prefix
magic: 1f8b
method: 1f8b0900616263
flags: 1f8b08e0616263
"##
    );
}

/// A `data:` resource whose decoded payload no longer fits the concat scratch is decoded into a
/// heap block of its own; the wrapper keeps an owned copy and releases that block.
#[test]
fn test_runtime_wrappers_release_large_data_url_payloads() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
$payload = str_repeat("abcdefgh", 9000 + $argc);
$base64 = "php://filter/read=string.rot13/resource=data://text/plain;base64," . base64_encode($payload);
$plain = "php://filter/read=string.rot13/resource=data:," . $payload;
foreach ([$base64, $plain, "compress.zlib://" . substr($plain, 40)] as $url) {
    // crc32() keeps its 8 MB argument in the concat scratch (the size of this test's heap) for
    // the whole statement, so the decoded payload has to take the heap path.
    $out = crc32(str_repeat("x", 8350000 + $argc)) . "|" . file_get_contents($url);
    $tail = substr($out, strpos($out, "|") + 1);
    echo strlen($tail), " ", $tail === $payload || $tail === str_rot13($payload) ? "same" : "different", "\n";
}
"#,
    );
    assert!(output.success, "{:?}\n{}", output.status, output.stderr);
    assert_eq!(output.stdout, "72008 same\n72008 same\n72008 same\n");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// A user wrapper registered for `data` reads a `data://` inner resource, as php's wrapper
/// table decides, and built-in `data:` text keeps invalid `%` escapes like php_url_decode().
#[test]
fn test_runtime_wrappers_inner_resources_follow_user_wrappers() {
    let (out, _dir) = compile_and_run_in_dir(
        r##"<?php
var_dump(file_get_contents("php://filter/read=string.toupper/resource=data:,hello%zz%4+x%41"));
class MemW {
    public $context;
    private int $done = 0;
    public function stream_open(string $path, string $mode, int $options, ?string &$opened): bool {
        echo "open $path\n";
        return true;
    }
    public function stream_read(int $count): string|false {
        return $this->done++ ? "" : "user bytes";
    }
    public function stream_eof(): bool { return $this->done > 1; }
    public function stream_stat(): array|false { return []; }
}
stream_wrapper_unregister("data");
stream_wrapper_register("data", "MemW");
var_dump(file_get_contents("php://filter/read=string.toupper/resource=data://text/plain,hello"));
"##,
    );
    assert_eq!(
        out,
        r##"string(13) "HELLO%ZZ%4 XA"
open data://text/plain,hello
string(10) "USER BYTES"
"##
    );
}

/// php opens the stream under a compress wrapper, then casts it to a descriptor without reading
/// it, so a refused cast leaves `php://stdin` unread. The stream cast is the final resource of
/// `php://filter` layers: a filter on it (nested layers included) or its own type refuses the
/// cast, and the zlib wrapper's `STREAM_MUST_SEEK` reaches it, copying a bzip2 resource and
/// failing `php://output`. A castable stream the filter probe only opened is read afterwards.
#[test]
fn test_runtime_refused_casts_open_inner_streams_without_reading() {
    let out = compile_and_run_with_stdin(
        r##"<?php
$dir = __DIR__;
set_error_handler(function (int $level, string $message) use ($dir): bool { echo "[$level] ", str_replace($dir, "DIR", $message), "\n"; return true; });
file_put_contents("$dir/x.bz2", base64_decode("QlpoOTFBWSZTWYmBuwEAAAEBgDQABBAgADDNAMNAXTcXckU4UJCJgbsB"));
file_put_contents("$dir/plain.txt", "hi");
@mkdir("$dir/sub");
foreach ([
    "compress.zlib://compress.zlib://php://stdin",
    "compress.zlib://php://filter/read=string.toupper/resource=php://stdin",
    "compress.bzip2://compress.bzip2://php://fd/0",
    "compress.bzip2://compress.bzip2://",
    "compress.zlib://compress.zlib://$dir/sub",
    "compress.zlib://compress.zlib://$dir/plain.txt/",
    "compress.zlib://php://filter/read=nosuch/resource=compress.zlib://$dir/plain.txt",
    "compress.zlib://php://filter/read=nosuch/resource=php://memory",
    "compress.zlib://php://filter/read=nosuch/resource=php://input",
    "compress.zlib://php://filter/read=nosuch/resource=php://output",
    "compress.bzip2://php://filter/read=nosuch/resource=php://output",
    "compress.zlib://php://filter/read=nosuch/resource=php://filter/read=string.toupper/resource=$dir/plain.txt",
    "compress.zlib://php://filter/read=nosuch/resource=php://filter/read=nosuch2/resource=$dir/plain.txt",
    "compress.zlib://php://filter/read=string.toupper/resource=compress.bzip2://$dir/x.bz2",
    "compress.zlib://php://filter/read=nosuch/resource=compress.bzip2://$dir/x.bz2",
    "compress.bzip2://php://filter/read=nosuch/resource=compress.bzip2://$dir/x.bz2",
    "compress.zlib://php://filter/read=nosuch/resource=$dir/plain.txt",
] as $u) {
    echo "== ", str_replace($dir, "DIR", $u), "\n";
    var_dump(file_get_contents($u));
}
var_dump(fopen("compress.zlib://compress.zlib://php://stdin", "r"));
var_dump(stream_get_contents(STDIN));
"##,
        "hello-stdin\n",
    );
    assert_eq!(
        out,
        r##"== compress.zlib://compress.zlib://php://stdin
[2] file_get_contents(): Cannot represent a stream of type ZLIB as a File Descriptor
[2] file_get_contents(compress.zlib://compress.zlib://php://stdin): Failed to open stream: operation failed
bool(false)
== compress.zlib://php://filter/read=string.toupper/resource=php://stdin
[2] file_get_contents(): Cannot cast a filtered stream on this system
[2] file_get_contents(compress.zlib://php://filter/read=string.toupper/resource=php://stdin): Failed to open stream: operation failed
bool(false)
== compress.bzip2://compress.bzip2://php://fd/0
[2] file_get_contents(): Cannot represent a stream of type BZip2 as a File Descriptor
[2] file_get_contents(compress.bzip2://compress.bzip2://php://fd/0): Failed to open stream: operation failed
bool(false)
== compress.bzip2://compress.bzip2://
[2] file_get_contents(): Cannot represent a stream of type BZip2 as a File Descriptor
[2] file_get_contents(compress.bzip2://compress.bzip2://): Failed to open stream: operation failed
bool(false)
== compress.zlib://compress.zlib://DIR/sub
[2] file_get_contents(): Cannot represent a stream of type ZLIB as a File Descriptor
[2] file_get_contents(compress.zlib://compress.zlib://DIR/sub): Failed to open stream: operation failed
bool(false)
== compress.zlib://compress.zlib://DIR/plain.txt/
[2] file_get_contents(compress.zlib://compress.zlib://DIR/plain.txt/): Failed to open stream: operation failed
bool(false)
== compress.zlib://php://filter/read=nosuch/resource=compress.zlib://DIR/plain.txt
[2] file_get_contents(): Unable to locate filter "nosuch"
[2] file_get_contents(): Unable to create filter (nosuch)
[2] file_get_contents(): Cannot represent a stream of type ZLIB as a File Descriptor
[2] file_get_contents(compress.zlib://php://filter/read=nosuch/resource=compress.zlib://DIR/plain.txt): Failed to open stream: operation failed
bool(false)
== compress.zlib://php://filter/read=nosuch/resource=php://memory
[2] file_get_contents(): Unable to locate filter "nosuch"
[2] file_get_contents(): Unable to create filter (nosuch)
[2] file_get_contents(): Cannot represent a stream of type MEMORY as a File Descriptor
[2] file_get_contents(compress.zlib://php://filter/read=nosuch/resource=php://memory): Failed to open stream: operation failed
bool(false)
== compress.zlib://php://filter/read=nosuch/resource=php://input
[2] file_get_contents(): Unable to locate filter "nosuch"
[2] file_get_contents(): Unable to create filter (nosuch)
[2] file_get_contents(): Cannot represent a stream of type Input as a File Descriptor
[2] file_get_contents(compress.zlib://php://filter/read=nosuch/resource=php://input): Failed to open stream: operation failed
bool(false)
== compress.zlib://php://filter/read=nosuch/resource=php://output
[2] file_get_contents(compress.zlib://php://filter/read=nosuch/resource=php://output): Failed to open stream: operation failed
bool(false)
== compress.bzip2://php://filter/read=nosuch/resource=php://output
[2] file_get_contents(): Unable to locate filter "nosuch"
[2] file_get_contents(): Unable to create filter (nosuch)
[2] file_get_contents(): Cannot represent a stream of type Output as a File Descriptor
[2] file_get_contents(compress.bzip2://php://filter/read=nosuch/resource=php://output): Failed to open stream: operation failed
bool(false)
== compress.zlib://php://filter/read=nosuch/resource=php://filter/read=string.toupper/resource=DIR/plain.txt
[2] file_get_contents(): Unable to locate filter "nosuch"
[2] file_get_contents(): Unable to create filter (nosuch)
[2] file_get_contents(): Cannot cast a filtered stream on this system
[2] file_get_contents(compress.zlib://php://filter/read=nosuch/resource=php://filter/read=string.toupper/resource=DIR/plain.txt): Failed to open stream: operation failed
bool(false)
== compress.zlib://php://filter/read=nosuch/resource=php://filter/read=nosuch2/resource=DIR/plain.txt
[2] file_get_contents(): Unable to locate filter "nosuch2"
[2] file_get_contents(): Unable to create filter (nosuch2)
[2] file_get_contents(): Unable to locate filter "nosuch"
[2] file_get_contents(): Unable to create filter (nosuch)
string(2) "hi"
== compress.zlib://php://filter/read=string.toupper/resource=compress.bzip2://DIR/x.bz2
[2] file_get_contents(): Cannot cast a filtered stream on this system
[2] file_get_contents(compress.zlib://php://filter/read=string.toupper/resource=compress.bzip2://DIR/x.bz2): Failed to open stream: operation failed
bool(false)
== compress.zlib://php://filter/read=nosuch/resource=compress.bzip2://DIR/x.bz2
[2] file_get_contents(): Unable to locate filter "nosuch"
[2] file_get_contents(): Unable to create filter (nosuch)
string(6) "bzdata"
== compress.bzip2://php://filter/read=nosuch/resource=compress.bzip2://DIR/x.bz2
[2] file_get_contents(): Unable to locate filter "nosuch"
[2] file_get_contents(): Unable to create filter (nosuch)
[2] file_get_contents(): Cannot represent a stream of type BZip2 as a File Descriptor
[2] file_get_contents(compress.bzip2://php://filter/read=nosuch/resource=compress.bzip2://DIR/x.bz2): Failed to open stream: operation failed
bool(false)
== compress.zlib://php://filter/read=nosuch/resource=DIR/plain.txt
[2] file_get_contents(): Unable to locate filter "nosuch"
[2] file_get_contents(): Unable to create filter (nosuch)
string(2) "hi"
[2] fopen(): Cannot represent a stream of type ZLIB as a File Descriptor
[2] fopen(compress.zlib://compress.zlib://php://stdin): Failed to open stream: operation failed
bool(false)
string(12) "hello-stdin
"
"##
    );
}

/// php opens a `php://filter` resource, creates every layer's filters (warning for the unknown
/// ones), and only then reads the stream it opened: an error handler that rewrites the same file
/// during the warnings changes the bytes, one that replaces it with a new file does not. Nested
/// layers apply their chains innermost first, and the compress wrappers read the resource they
/// cast the same way.
#[test]
fn test_runtime_filter_resource_reads_the_stream_it_opened() {
    let (out, _dir) = compile_and_run_in_dir(
        r##"<?php
$dir = __DIR__;
$unlink = false;
set_error_handler(function (int $level, string $message) use ($dir, &$unlink): bool {
    echo "warning: ", str_replace($dir, "DIR", $message), "\n";
    if ($unlink) {
        unlink("$dir/p.txt");
    }
    file_put_contents("$dir/p.txt", "replaced");
    return true;
});
foreach ([true, false] as $u) {
    $unlink = $u;
    echo "== ", $u ? "new file" : "same file", "\n";
    foreach ([
        "compress.zlib://php://filter/read=nosuch/resource=",
        "compress.zlib://php://filter/read=nosuch/resource=php://filter/read=other/resource=",
        "php://filter/read=string.toupper|nosuch/resource=",
        "php://filter/read=string.toupper/resource=php://filter/read=string.rot13|other/resource=",
        "php://filter/read=nosuch/resource=php://filter/read=string.rot13/resource=",
    ] as $f) {
        file_put_contents("$dir/p.txt", "original");
        var_dump(file_get_contents("$f$dir/p.txt"));
    }
}
file_put_contents("$dir/p.txt", "original");
$h = fopen("php://filter/read=string.tolower|nosuch/resource=$dir/p.txt", "r");
var_dump(stream_get_contents($h));
"##,
    );
    assert_eq!(
        out,
        r##"== new file
warning: file_get_contents(): Unable to locate filter "nosuch"
warning: file_get_contents(): Unable to create filter (nosuch)
string(8) "original"
warning: file_get_contents(): Unable to locate filter "other"
warning: file_get_contents(): Unable to create filter (other)
warning: file_get_contents(): Unable to locate filter "nosuch"
warning: file_get_contents(): Unable to create filter (nosuch)
string(8) "original"
warning: file_get_contents(): Unable to locate filter "nosuch"
warning: file_get_contents(): Unable to create filter (nosuch)
string(8) "ORIGINAL"
warning: file_get_contents(): Unable to locate filter "other"
warning: file_get_contents(): Unable to create filter (other)
string(8) "BEVTVANY"
warning: file_get_contents(): Unable to locate filter "nosuch"
warning: file_get_contents(): Unable to create filter (nosuch)
string(8) "bevtvany"
== same file
warning: file_get_contents(): Unable to locate filter "nosuch"
warning: file_get_contents(): Unable to create filter (nosuch)
string(8) "replaced"
warning: file_get_contents(): Unable to locate filter "other"
warning: file_get_contents(): Unable to create filter (other)
warning: file_get_contents(): Unable to locate filter "nosuch"
warning: file_get_contents(): Unable to create filter (nosuch)
string(8) "replaced"
warning: file_get_contents(): Unable to locate filter "nosuch"
warning: file_get_contents(): Unable to create filter (nosuch)
string(8) "REPLACED"
warning: file_get_contents(): Unable to locate filter "other"
warning: file_get_contents(): Unable to create filter (other)
string(8) "ERCYNPRQ"
warning: file_get_contents(): Unable to locate filter "nosuch"
warning: file_get_contents(): Unable to create filter (nosuch)
string(8) "ercynprq"
warning: fopen(): Unable to locate filter "nosuch"
warning: fopen(): Unable to create filter (nosuch)
string(8) "replaced"
"##
    );
}

/// The throwing error handler program shared by the two unwind tests: `$check` decides whether
/// it compares the open descriptors before and after the loop.
fn throwing_filter_handler_program(check_descriptors: bool) -> String {
    let (before, after) = if check_descriptors {
        ("$fds = count(scandir(\"/dev/fd\"));\n", "var_dump(count(scandir(\"/dev/fd\")) === $fds);\n")
    } else {
        ("", "")
    };
    format!(
        r##"<?php
$dir = __DIR__;
file_put_contents("$dir/p.txt", "original");
set_error_handler(function (int $level, string $message): bool {{
    throw new Exception($message);
}});
{before}$seen = [];
$caught = 0;
for ($i = 0; $i < 40; $i++) {{
    foreach ([
        "php://filter/read=nosuch/resource=$dir/p.txt",
        "php://filter/read=string.toupper/resource=php://filter/read=other/resource=$dir/p.txt",
        "php://filter/read=string.toupper/resource=php://filter/read=zlib.inflate/resource=$dir/p.txt",
        "compress.zlib://php://filter/read=nosuch/resource=$dir/p.txt",
        "php://filter/read=string.toupper|nosuch/resource=data:,inline",
        "php://filter/read=zlib.inflate/resource=data:,not-deflate",
    ] as $url) {{
        try {{
            file_get_contents($url);
        }} catch (Exception $e) {{
            $caught++;
            $seen[$e->getMessage()] = true;
        }}
    }}
}}
restore_error_handler();
echo implode("\n", array_keys($seen)), "\n", $caught, "\n";
{after}var_dump(file_get_contents("php://filter/read=string.toupper/resource=$dir/p.txt"));
"##
    )
}

/// What PHP 8.5.10 prints for `throwing_filter_handler_program`, without the descriptor line.
const THROWING_FILTER_HANDLER_OUTPUT: &str = r##"file_get_contents(): Unable to locate filter "nosuch"
file_get_contents(): Unable to locate filter "other"
file_get_contents(): zlib: data error
240
"##;

/// An error handler that throws from a `php://filter` warning or decoder notice unwinds the
/// reader: the descriptor it kept open is closed, for direct and nested URLs and the
/// compress-wrapper probe, as php closes the stream.
#[test]
fn test_runtime_php_filter_closes_its_stream_when_a_handler_throws() {
    let (out, _dir) = compile_and_run_in_dir(&throwing_filter_handler_program(true));
    assert_eq!(out, format!("{THROWING_FILTER_HANDLER_OUTPUT}bool(true)\nstring(8) \"ORIGINAL\"\n"));
}

/// The same unwinding frees every buffer the reader and its nested layers own.
#[test]
fn test_runtime_php_filter_frees_its_buffers_when_a_handler_throws() {
    let output = compile_and_run_with_heap_debug(&throwing_filter_handler_program(false));
    assert!(output.success, "{:?}\n{}", output.status, output.stderr);
    assert_eq!(output.stdout, format!("{THROWING_FILTER_HANDLER_OUTPUT}string(8) \"ORIGINAL\"\n"));
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// A program whose error handler takes the `php` scheme over with a user wrapper during the
/// first filter warning, then reads `url` (over `plain.txt`, which holds `hello`) and a direct
/// `php://filter` URL that the new wrapper now owns.
fn php_wrapper_swap_program(url: &str) -> String {
    format!(
        r##"<?php
class Mine {{
    public $context;
    private $done = false;
    public function stream_open($path, $mode, $options, &$opened) {{ return true; }}
    public function stream_read($n) {{ if ($this->done) return ""; $this->done = true; return "mine"; }}
    public function stream_eof() {{ return $this->done; }}
    public function stream_stat() {{ return []; }}
}}
$dir = __DIR__;
file_put_contents("$dir/plain.txt", "hello");
$swapped = false;
set_error_handler(function (int $level, string $message) use ($dir, &$swapped): bool {{
    echo "warning: ", str_replace($dir, "DIR", $message), "\n";
    if (!$swapped) {{
        $swapped = true;
        @stream_wrapper_unregister("php");
        stream_wrapper_register("php", "Mine");
    }}
    return true;
}});
var_dump(file_get_contents("{url}$dir/plain.txt"));
var_dump(file_get_contents("php://filter/read=string.toupper/resource=$dir/plain.txt"));
"##
    )
}

/// A `php` wrapper registered by an error handler during a filter warning leaves the nested
/// `php://filter` chain that already opened in place, at the outer layer and inside a layer the
/// outer one applies, while the URLs opened afterwards go to the new wrapper, as in PHP.
#[test]
fn test_runtime_php_filter_keeps_its_nested_chain_when_php_is_registered() {
    let (two, _dir) = compile_and_run_in_dir(&php_wrapper_swap_program(
        "php://filter/read=nosuch/resource=php://filter/read=string.toupper/resource=",
    ));
    assert_eq!(
        two,
        r##"warning: file_get_contents(): Unable to locate filter "nosuch"
warning: file_get_contents(): Unable to create filter (nosuch)
string(5) "HELLO"
string(4) "mine"
"##
    );
    let (three, _dir) = compile_and_run_in_dir(&php_wrapper_swap_program(
        "php://filter/read=string.rot13/resource=php://filter/read=nosuch/resource=php://filter/read=string.toupper/resource=",
    ));
    assert_eq!(
        three,
        r##"warning: file_get_contents(): Unable to locate filter "nosuch"
warning: file_get_contents(): Unable to create filter (nosuch)
string(5) "URYYB"
string(4) "mine"
"##
    );
}

/// Dropping the last reference to a user wrapper handle closes it like PHP does (#3284):
/// `dir_closedir()` runs once per handle and the 256-entry handle table never fills up.
#[test]
fn test_dropped_user_wrapper_dir_handle_is_closed_and_slot_freed() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class W {
    public $context;
    public function dir_opendir(string $p, int $o): bool { return true; }
    public function dir_readdir(): string|false { return false; }
    public function dir_rewinddir(): bool { return true; }
    public function dir_closedir(): bool { global $closed; $closed++; return true; }
}
$closed = 0; $fail = 0;
stream_wrapper_register("wrap", "W");
for ($i = 0; $i < 300; $i++) { $h = opendir("wrap://a"); if ($h === false) { $fail++; } unset($h); }
echo "closed=$closed failed=$fail\n";
"#,
    );
    assert!(out.success, "{:?}\n{}", out.status, out.stderr);
    assert_eq!(out.stdout, "closed=300 failed=0\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{}",
        out.stderr
    );
}

/// Same for a stream wrapper handle: `stream_close()` runs when the last reference goes away.
#[test]
fn test_dropped_user_wrapper_stream_handle_is_closed_and_slot_freed() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class S {
    public $context;
    public function stream_open(string $p, string $m, int $o, &$opened): bool { return true; }
    public function stream_read(int $n): string { return ""; }
    public function stream_close(): void { global $closed; $closed++; }
}
$closed = 0; $fail = 0;
stream_wrapper_register("wraps", "S");
for ($i = 0; $i < 300; $i++) { $h = fopen("wraps://a", "r"); if ($h === false) { $fail++; } unset($h); }
echo "closed=$closed failed=$fail\n";
"#,
    );
    assert!(out.success, "{:?}\n{}", out.status, out.stderr);
    assert_eq!(out.stdout, "closed=300 failed=0\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{}",
        out.stderr
    );
}
