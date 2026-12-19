//! Purpose:
//! Checks that the path-reading builtins other than `fopen()` (`file_get_contents()`, `file()`,
//! `readfile()`, `hash_file()`) open stream URLs through the shared run-time dispatch
//! `__rt_path_read_contents`, with scheme names matched without regard to ASCII case.
//!
//! Called from:
//! - The codegen integration harness, io domain.
//!
//! Key details:
//! - Expected outputs come from the PHP CLI with ext/zlib, ext/bz2 and ext/phar, run on the same
//!   programs. The failure warnings keep the stream layer's PHP 8.5 form, which names the URL
//!   between the parentheses (`file(compress.zlib://...)`); PHP 8.6 leaves them empty.
//! - `path()` hides a literal from the compiler, so a URL also takes the run-time route.

use crate::support::*;

use super::streams::{build_minimal_phar, write_signed_phar_fixture};

/// A `php://memory` or `php://temp` URL known only at run time opens a fresh, empty stream for
/// every reader, as `fopen()` already did (#2859); other `php://` names read their stream.
#[test]
fn test_path_readers_open_runtime_php_memory_and_temp() {
    let out = compile_and_run(
        r##"<?php
function path(string $name): string { return strrev(strrev($name)); }
$u = path("php://memory");
$h = fopen($u, "w+");
fwrite($h, "hello");
rewind($h);
var_dump(stream_get_contents($h));
var_dump(file_get_contents($u));
var_dump(readfile($u));
var_dump(file($u));
var_dump(hash_file("md5", $u) === md5(""));
var_dump(file_get_contents(path("php://temp/maxmemory:1024")));
var_dump(file(path("PHP://Temp")));
var_dump(file_get_contents("php://memory"));
var_dump(readfile("php://temp"));
var_dump(file_get_contents(path("php://input")));
var_dump(@file_get_contents(path("php://bogus")));
"##,
    );
    assert_eq!(
        out,
        r##"string(5) "hello"
string(0) ""
int(0)
array(0) {
}
bool(true)
string(0) ""
array(0) {
}
string(0) ""
int(0)
string(0) ""
bool(false)
"##
    );
}

/// `file()`, `readfile()` and `hash_file()` read `compress.zlib://`, `compress.bzip2://` and
/// `php://filter/` URLs, literal or run-time, and their failures warn under their own name
/// (#2917). Plain paths keep their direct readers.
#[test]
fn test_path_readers_read_compress_and_filter_urls() {
    let (out, _dir) = compile_and_run_in_dir(
        r##"<?php
set_error_handler(function (int $level, string $message): bool {
    echo "[$level] ", $message, "\n";
    return true;
});
function path(string $name): string { return strrev(strrev($name)); }
function gz(string $data): string {
    return "\x1f\x8b\x08\x00\x00\x00\x00\x00\x00\x03" . gzdeflate($data) . pack("V", crc32($data)) . pack("V", strlen($data));
}
$text = "line one\nline two\n";
file_put_contents("t.gz", gz($text));
file_put_contents("t.txt", $text);
file_put_contents("two.bz2", hex2bin("425a68343141592653597813c082000001c10000100201a000219a68334d0cbc5dc914e14241e04f0208425a68343141592653592eb71ad700000141800010000084802000219a68334d073c5dc914e14240badc6b5c"));
var_dump(file("compress.zlib://t.gz"));
var_dump(file(path("compress.zlib://t.gz"), FILE_IGNORE_NEW_LINES));
var_dump(readfile("compress.zlib://t.gz"));
var_dump(readfile(path("COMPRESS.ZLIB://t.gz")));
var_dump(hash_file("md5", "compress.zlib://t.gz") === md5($text));
var_dump(hash_file("sha256", path("compress.zlib://t.gz")) === hash("sha256", $text));
var_dump(md5_file(path("compress.zlib://t.gz")) === md5($text));
var_dump(file(path("compress.bzip2://two.bz2")));
var_dump(readfile("compress.bzip2://two.bz2"));
var_dump(hash_file("crc32b", path("compress.bzip2://two.bz2")) === hash("crc32b", "one\n"));
$f = "php://filter/read=string.toupper/resource=t.txt";
var_dump(file($f));
var_dump(readfile(path($f)));
var_dump(hash_file("md5", path($f)) === md5(strtoupper($text)));
var_dump(file(path("compress.zlib://nope.gz")));
var_dump(readfile(path("compress.zlib://nope.gz")));
var_dump(hash_file("md5", path("compress.zlib://nope.gz")));
var_dump(file("php://filter/read=no.such/resource=t.txt"));
var_dump(file("t.txt", FILE_IGNORE_NEW_LINES));
var_dump(readfile("t.txt"));
"##,
    );
    assert_eq!(
        out,
        r##"array(2) {
  [0]=>
  string(9) "line one
"
  [1]=>
  string(9) "line two
"
}
array(2) {
  [0]=>
  string(8) "line one"
  [1]=>
  string(8) "line two"
}
line one
line two
int(18)
line one
line two
int(18)
bool(true)
bool(true)
bool(true)
array(1) {
  [0]=>
  string(4) "one
"
}
one
int(4)
bool(true)
array(2) {
  [0]=>
  string(9) "LINE ONE
"
  [1]=>
  string(9) "LINE TWO
"
}
LINE ONE
LINE TWO
int(18)
bool(true)
[2] file(compress.zlib://nope.gz): Failed to open stream: operation failed
bool(false)
[2] readfile(compress.zlib://nope.gz): Failed to open stream: operation failed
bool(false)
[2] hash_file(compress.zlib://nope.gz): Failed to open stream: operation failed
bool(false)
[2] file(): Unable to locate filter "no.such"
[2] file(): Unable to create filter (no.such)
array(2) {
  [0]=>
  string(9) "line one
"
  [1]=>
  string(9) "line two
"
}
array(2) {
  [0]=>
  string(8) "line one"
  [1]=>
  string(8) "line two"
}
line one
line two
int(18)
"##
    );
}

/// `phar://`, `file://` and `php://` match without regard to ASCII case in every reader and in
/// `fopen()`, literal or run-time, nested under `php://filter/` too (#2919).
#[test]
fn test_path_readers_match_schemes_without_regard_to_case() {
    let phar = build_minimal_phar(&[("hello.txt", b"Hello from phar!\n")]);
    let path = std::env::temp_dir().join(format!("elephc_path_readers_case_{}.phar", std::process::id()));
    write_signed_phar_fixture(&path, &phar);
    let out = compile_and_run(&format!(
        r##"<?php
function path(string $name): string {{ return strrev(strrev($name)); }}
var_dump(file_get_contents("PHAR://{p}/hello.txt"));
var_dump(file_get_contents(path("Phar://{p}/hello.txt")));
$h = fopen(path("PHAR://{p}/hello.txt"), "r");
var_dump(fgets($h));
fclose($h);
$h = fopen("pHaR://{p}/hello.txt", "r");
var_dump(fread($h, 5));
fclose($h);
var_dump(file(path("PHAR://{p}/hello.txt")));
var_dump(readfile("PHAR://{p}/hello.txt"));
var_dump(hash_file("md5", path("PHAR://{p}/hello.txt")) === md5("Hello from phar!\n"));
var_dump(file_get_contents(path("FILE://" . __FILE__)) === file_get_contents(__FILE__));
var_dump(count(file(path("File://localhost" . __FILE__))) > 3);
var_dump(file_get_contents(path("PHP://filter/read=string.toupper/resource=PHAR://{p}/hello.txt")));
"##,
        p = path.display()
    ));
    std::fs::remove_file(&path).ok();
    assert_eq!(
        out,
        r##"string(17) "Hello from phar!
"
string(17) "Hello from phar!
"
string(17) "Hello from phar!
"
string(5) "Hello"
array(1) {
  [0]=>
  string(17) "Hello from phar!
"
}
Hello from phar!
int(17)
bool(true)
bool(true)
bool(true)
string(17) "HELLO FROM PHAR!
"
"##
    );
}

/// A registered user wrapper serves `file()`, `readfile()` and `hash_file()` as it serves
/// `file_get_contents()`, through the same dispatch.
#[test]
fn test_path_readers_read_user_wrapper_urls() {
    let out = compile_and_run(
        r##"<?php
class MemW {
    public $context;
    private $pos = 0;
    private static $data = "a\nb\nc\n";
    public function stream_open($path, $mode, $options, &$opened) { $this->pos = 0; return true; }
    public function stream_read($n) { $r = substr(self::$data, $this->pos, $n); $this->pos += strlen($r); return $r; }
    public function stream_eof() { return $this->pos >= strlen(self::$data); }
    public function stream_stat() { return []; }
    public function stream_close() {}
}
stream_wrapper_register("mem", "MemW");
$u = strrev(strrev("mem://x"));
var_dump(file($u, FILE_IGNORE_NEW_LINES));
var_dump(readfile($u));
var_dump(hash_file("md5", $u) === md5("a\nb\nc\n"));
var_dump(count(file("mem://y")));
"##,
    );
    assert_eq!(
        out,
        r##"array(3) {
  [0]=>
  string(1) "a"
  [1]=>
  string(1) "b"
  [2]=>
  string(1) "c"
}
a
b
c
int(6)
bool(true)
int(3)
"##
    );
}

/// `file()`, `readfile()` and `hash_file()` have no compile-time `phar://` route, so a lowercase
/// literal `phar://` URL still links and publishes the phar bridge their run-time dispatch reads
/// through.
#[test]
fn test_path_readers_read_lowercase_literal_phar_urls() {
    let phar = build_minimal_phar(&[("hello.txt", b"Hello from phar!\n")]);
    let path = std::env::temp_dir().join(format!("elephc_path_readers_lower_{}.phar", std::process::id()));
    write_signed_phar_fixture(&path, &phar);
    let out = compile_and_run(&format!(
        r##"<?php
var_dump(file("phar://{p}/hello.txt"));
var_dump(readfile("phar://{p}/hello.txt"));
var_dump(hash_file("md5", "phar://{p}/hello.txt") === md5("Hello from phar!\n"));
"##,
        p = path.display()
    ));
    std::fs::remove_file(&path).ok();
    assert_eq!(
        out,
        r##"array(1) {
  [0]=>
  string(17) "Hello from phar!
"
}
Hello from phar!
int(17)
bool(true)
"##
    );
}

/// A `phar://` URL spelled in another case writes into the archive through `fopen()` and
/// `file_put_contents()`, literal or run-time, instead of reporting a write that is dropped.
#[test]
fn test_phar_writes_match_the_scheme_without_regard_to_case() {
    let phar = build_minimal_phar(&[("hello.txt", b"Hello from phar!\n")]);
    let path = std::env::temp_dir().join(format!("elephc_path_readers_write_{}.phar", std::process::id()));
    write_signed_phar_fixture(&path, &phar);
    let out = compile_and_run(&format!(
        r##"<?php
function path(string $s): string {{ return strrev(strrev($s)); }}
$h = fopen('PHAR://{p}/x.txt', 'w');
var_dump(fwrite($h, "lit"));
fclose($h);
$h = fopen(path('Phar://{p}/y.txt'), 'w');
var_dump(fwrite($h, "dyn"));
fclose($h);
var_dump(file_put_contents('PHAR://{p}/z.txt', "put"));
var_dump(file_put_contents(path('pHAR://{p}/q.txt'), "put2"));
foreach (["x", "y", "z", "q", "hello"] as $n) {{
    var_dump(file_get_contents(path("phar://{p}/$n.txt")));
}}
"##,
        p = path.display()
    ));
    std::fs::remove_file(&path).ok();
    assert_eq!(
        out,
        r##"int(3)
int(3)
int(3)
int(4)
string(3) "lit"
string(3) "dyn"
string(3) "put"
string(4) "put2"
string(17) "Hello from phar!
"
"##
    );
}
