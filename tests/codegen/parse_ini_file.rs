//! Purpose:
//! Codegen tests for `parse_ini_file()`: php's include-style open of the name (`include_path`,
//! the executing file's directory, the stream wrappers an include accepts) and its read.
//!
//! Called from:
//! - `tests/codegen_tests_ext.rs`.
//!
//! Key details:
//! - Every expected output was produced by the PHP 8.5.10 CLI (`php -n -d include_path=.`)
//!   running the same files from the fixture root, with the script in `app/`, so the working
//!   directory and the executing file's directory differ. The error handler names the fixture
//!   root `D` and `show()` names the script directory `S`.
//! - A directory refused after `fstat()` reports the `errno` php has then. The fixture reaches
//!   it after an `ENOENT`, and the handler's `realpath()` must leave that `errno` alone, as
//!   php's does (glibc's `realpath()` sets `EINVAL`).

use crate::support::*;

/// The handler and printer every fixture but the throwing one starts with.
const PRELUDE: &str = r##"<?php
function clean($message) {
    $root = dirname(__DIR__);
    return str_replace($root, "D", str_replace(realpath($root), "D", $message));
}
set_error_handler(function ($level, $message) { echo "[$level] ", clean($message), "\n"; return true; });
function show($name) {
    echo "-- ", addcslashes(str_replace(__DIR__, "S", $name), "\0"), ": ";
    try {
        echo json_encode(parse_ini_file($name)), "\n";
    } catch (\Throwable $e) {
        echo get_class($e), ": ", clean($e->getMessage()), "\n";
    }
}
"##;

/// Compiles `app/main.php` (the prelude, then `body`) with the CLI, beside the other `files`,
/// runs it from the fixture root and returns its output. The CLI pipeline injects the preludes
/// the fixtures use (`pack()`, `ErrorException`).
fn run_fixture(body: &str, files: &[(&str, &str)]) -> String {
    let main = format!("{PRELUDE}{body}");
    let mut all = vec![("app/main.php", main.as_str())];
    all.extend_from_slice(files);
    compile_cli_files_and_run(&all, "app/main.php")
}

/// Builds a ustar archive holding `entries`, which php's phar wrapper reads as a tar-based
/// archive; a name ending in `/` is a directory record. Text entries keep the whole archive
/// valid UTF-8, as the fixture writer needs.
fn tar_archive(entries: &[(&str, &str)]) -> String {
    let mut archive = Vec::new();
    for (name, data) in entries {
        let mut header = vec![0u8; 512];
        header[..name.len()].copy_from_slice(name.as_bytes());
        header[100..108].copy_from_slice(b"0000644\0");
        header[108..116].copy_from_slice(b"0000000\0");
        header[116..124].copy_from_slice(b"0000000\0");
        header[124..136].copy_from_slice(format!("{:011o}\0", data.len()).as_bytes());
        header[136..148].copy_from_slice(b"00000000000\0");
        header[148..156].copy_from_slice(b"        ");
        header[156] = if name.ends_with('/') { b'5' } else { b'0' };
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        let checksum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
        header[148..156].copy_from_slice(format!("{checksum:06o}\0 ").as_bytes());
        archive.extend_from_slice(&header);
        archive.extend_from_slice(data.as_bytes());
        archive.resize(archive.len().div_ceil(512) * 512, 0);
    }
    archive.resize(archive.len() + 1024, 0);
    String::from_utf8(archive).expect("text entries keep the archive UTF-8")
}

/// Names resolve as php's `php_resolve_path()` resolves an include: each `include_path` entry
/// (the working directory for `.`, the root for an empty one), then the executing file's
/// directory, while `./`, `../`, absolute and `file://` names and an empty `include_path` use
/// `realpath()` alone; an unresolved name folds onto the working directory lexically. The
/// `eval()` route, the sections flag and the scanner modes are checked too.
#[test]
fn test_parse_ini_file_resolves_names_like_an_include() {
    let out = run_fixture(
        r##"$root = dirname(__DIR__);
foreach (["s.ini", "c.ini", "both.ini", "./s.ini", "./c.ini", "../app/s.ini", "app/../c.ini", "nosuch.ini", "i.ini",
    __DIR__ . "/s.ini", "file://" . __DIR__ . "/s.ini", "file://localhost" . __DIR__ . "/s.ini", "FILE://" . __DIR__ . "/s.ini"] as $name) {
    show($name);
}
eval('echo "-- eval: ", json_encode(parse_ini_file("s.ini")), "\n";');
set_include_path($root . "/inc" . PATH_SEPARATOR . ".");
foreach (["both.ini", "i.ini", "c.ini", "s.ini", "./i.ini", "nosuch.ini"] as $name) {
    show($name);
}
set_include_path("");
foreach (["c.ini", "s.ini"] as $name) {
    show($name);
}
set_include_path(PATH_SEPARATOR . $root . "/inc");
foreach (["c.ini", "i.ini", "sub/../c.ini"] as $name) {
    show($name);
}
var_dump(parse_ini_file("sec.ini", true));
var_dump(parse_ini_file("sec.ini", false, INI_SCANNER_TYPED));
var_dump(parse_ini_file("sec.ini", true, INI_SCANNER_RAW));
"##,
        &[
            ("app/s.ini", r##"a=script
"##),
            ("app/both.ini", r##"w=script
"##),
            ("app/sec.ini", r##"[one]
a=1
n=2.5
[two]
b=on
c="${HOME_NOT_SET}x"
"##),
            ("both.ini", r##"w=cwd
"##),
            ("c.ini", r##"a=cwd
"##),
            ("inc/i.ini", r##"a=inc
"##),
            ("inc/both.ini", r##"w=inc
"##),
        ],
    );
    assert_eq!(
        out,
        r##"-- s.ini: {"a":"script"}
-- c.ini: {"a":"cwd"}
-- both.ini: {"w":"cwd"}
-- ./s.ini: [2] parse_ini_file(./s.ini): Failed to open stream: No such file or directory
false
-- ./c.ini: {"a":"cwd"}
-- ../app/s.ini: [2] parse_ini_file(../app/s.ini): Failed to open stream: No such file or directory
false
-- app/../c.ini: {"a":"cwd"}
-- nosuch.ini: [2] parse_ini_file(nosuch.ini): Failed to open stream: No such file or directory
false
-- i.ini: [2] parse_ini_file(i.ini): Failed to open stream: No such file or directory
false
-- S/s.ini: {"a":"script"}
-- file://S/s.ini: {"a":"script"}
-- file://localhostS/s.ini: {"a":"script"}
-- FILE://S/s.ini: {"a":"script"}
-- eval: {"a":"script"}
-- both.ini: {"w":"inc"}
-- i.ini: {"a":"inc"}
-- c.ini: {"a":"cwd"}
-- s.ini: {"a":"script"}
-- ./i.ini: [2] parse_ini_file(./i.ini): Failed to open stream: No such file or directory
false
-- nosuch.ini: [2] parse_ini_file(nosuch.ini): Failed to open stream: No such file or directory
false
-- c.ini: {"a":"cwd"}
-- s.ini: {"a":"script"}
-- c.ini: {"a":"cwd"}
-- i.ini: {"a":"inc"}
-- sub/../c.ini: {"a":"cwd"}
array(2) {
  ["one"]=>
  array(2) {
    ["a"]=>
    string(1) "1"
    ["n"]=>
    string(3) "2.5"
  }
  ["two"]=>
  array(2) {
    ["b"]=>
    string(1) "1"
    ["c"]=>
    string(1) "x"
  }
}
array(4) {
  ["a"]=>
  int(1)
  ["n"]=>
  float(2.5)
  ["b"]=>
  bool(true)
  ["c"]=>
  string(1) "x"
}
array(2) {
  ["one"]=>
  array(2) {
    ["a"]=>
    string(1) "1"
    ["n"]=>
    string(3) "2.5"
  }
  ["two"]=>
  array(2) {
    ["b"]=>
    string(2) "on"
    ["c"]=>
    string(16) "${HOME_NOT_SET}x"
  }
}
"##
    );
}

/// The `php://` streams an include may open, and the refusals with php's warnings: the URL
/// wrappers (`allow_url_include=0`), `glob://`, an unknown or remote wrapper, `php://stdin`,
/// `php://input` and `php://fd/`, anything but a regular file (with the `errno` php has then),
/// the `ValueError`s for an empty name, a NUL byte and a negative `/maxmemory:`, and an
/// invalid scanner mode after the open.
#[test]
fn test_parse_ini_file_refuses_what_an_include_refuses() {
    let out = run_fixture(
        r##"$d = __DIR__;
foreach ([
    "php://memory", "php://temp", "php://temp/maxmemory:10", "php://tempXYZ", "PHP://Temp/MaxMemory:5", "PHP://memory",
    "php://stdin", "php://input", "php://fd/0", "php://FD/0", "php://output", "php://nosuch",
    "data:,a=1", "data://text/plain,a=1", "http://localhost/x.ini", "ftp://x/y", "https://x", "ftps://x",
    "glob://$d/*.ini", "file:///nonexistent", "file://rel/k.ini", "foo://bar", "w://x",
    "nosuch.ini", "dir.ini", "$d/dir.ini", "/nonexistent/x.ini", "empty.ini", "/dev/null", $d, "",
    "php://temp/maxmemory:-1", "a\0b",
] as $name) {
    show($name);
}
var_dump(parse_ini_file("empty.ini", false, 99));
var_dump(parse_ini_file("nosuch.ini", false, 99));
"##,
        &[
            ("app/k.ini", r##"a=1
b=two
"##),
            ("app/empty.ini", ""),
            ("app/dir.ini/keep.txt", ""),
        ],
    );
    assert_eq!(
        out,
        r##"-- php://memory: []
-- php://temp: []
-- php://temp/maxmemory:10: []
-- php://tempXYZ: []
-- PHP://Temp/MaxMemory:5: []
-- PHP://memory: []
-- php://stdin: [2] parse_ini_file(php://stdin): Failed to open stream: operation failed
false
-- php://input: [2] parse_ini_file(php://input): Failed to open stream: operation failed
false
-- php://fd/0: [2] parse_ini_file(php://fd/0): Failed to open stream: operation failed
false
-- php://FD/0: [2] parse_ini_file(php://FD/0): Failed to open stream: operation failed
false
-- php://output: false
-- php://nosuch: [2] parse_ini_file(): Invalid php:// URL specified
[2] parse_ini_file(php://nosuch): Failed to open stream: operation failed
false
-- data:,a=1: [2] parse_ini_file(): data:// wrapper is disabled in the server configuration by allow_url_include=0
[2] parse_ini_file(data:,a=1): Failed to open stream: no suitable wrapper could be found
false
-- data://text/plain,a=1: [2] parse_ini_file(): data:// wrapper is disabled in the server configuration by allow_url_include=0
[2] parse_ini_file(data://text/plain,a=1): Failed to open stream: no suitable wrapper could be found
false
-- http://localhost/x.ini: [2] parse_ini_file(): http:// wrapper is disabled in the server configuration by allow_url_include=0
[2] parse_ini_file(http://localhost/x.ini): Failed to open stream: no suitable wrapper could be found
false
-- ftp://x/y: [2] parse_ini_file(): ftp:// wrapper is disabled in the server configuration by allow_url_include=0
[2] parse_ini_file(ftp://x/y): Failed to open stream: no suitable wrapper could be found
false
-- https://x: [2] parse_ini_file(): https:// wrapper is disabled in the server configuration by allow_url_include=0
[2] parse_ini_file(https://x): Failed to open stream: no suitable wrapper could be found
false
-- ftps://x: [2] parse_ini_file(): ftps:// wrapper is disabled in the server configuration by allow_url_include=0
[2] parse_ini_file(ftps://x): Failed to open stream: no suitable wrapper could be found
false
-- glob://S/*.ini: [2] parse_ini_file(glob://D/app/*.ini): Failed to open stream: wrapper does not support stream open
false
-- file:///nonexistent: [2] parse_ini_file(file:///nonexistent): Failed to open stream: No such file or directory
false
-- file://rel/k.ini: [2] parse_ini_file(): Remote host file access not supported, file://rel/k.ini
[2] parse_ini_file(file://rel/k.ini): Failed to open stream: no suitable wrapper could be found
false
-- foo://bar: [2] parse_ini_file(): Unable to find the wrapper "foo" - did you forget to enable it when you configured PHP?
[2] parse_ini_file(): Unable to find the wrapper "foo" - did you forget to enable it when you configured PHP?
[2] parse_ini_file(foo://bar): Failed to open stream: No such file or directory
false
-- w://x: [2] parse_ini_file(w://x): Failed to open stream: No such file or directory
false
-- nosuch.ini: [2] parse_ini_file(nosuch.ini): Failed to open stream: No such file or directory
false
-- dir.ini: [2] parse_ini_file(D/app/dir.ini): Failed to open stream: No such file or directory
false
-- S/dir.ini: [2] parse_ini_file(D/app/dir.ini): Failed to open stream: No such file or directory
false
-- /nonexistent/x.ini: [2] parse_ini_file(/nonexistent/x.ini): Failed to open stream: No such file or directory
false
-- empty.ini: []
-- /dev/null: [2] parse_ini_file(/dev/null): Failed to open stream: No such file or directory
false
-- S: [2] parse_ini_file(D/app): Failed to open stream: No such file or directory
false
-- : ValueError: parse_ini_file(): Argument #1 ($filename) must not be empty
-- php://temp/maxmemory:-1: ValueError: parse_ini_file(): Argument #2 ($process_sections) must be greater than or equal to 0
-- a\000b: ValueError: parse_ini_file(): Argument #1 ($filename) must not contain any null bytes
[2] Invalid scanner mode
bool(false)
[2] parse_ini_file(nosuch.ini): Failed to open stream: No such file or directory
bool(false)
"##
    );
}

/// `compress.zlib://` and `php://filter/` open their inner resource as an include opens it:
/// through `include_path` and the executing file's directory, refusing `data:`, `php://stdin`
/// and directories, and warning twice about an unknown wrapper; php's filter parser reads a
/// `resource=` right after `filter/` as a filter name too.
#[test]
fn test_parse_ini_file_opens_inner_streams_as_includes() {
    let out = run_fixture(
        r##"$d = __DIR__;
$data = "a=1\nb=two\n";
file_put_contents("$d/k.ini.gz", "\x1f\x8b\x08\0\0\0\0\0\0\x03\x01" . pack("vv", strlen($data), ~strlen($data) & 0xffff)
    . $data . pack("VV", crc32($data), strlen($data)));
foreach ([
    "php://filter/read=string.toupper/resource=k.ini", "php://filter/read=string.toupper/resource=$d/k.ini",
    "php://filter/read=nosuch/resource=$d/k.ini", "php://filter/resource=nosuch.ini", "php://filter/resource=c.ini",
    "compress.zlib://k.ini.gz", "compress.zlib://$d/k.ini.gz", "Compress.Zlib://$d/k.ini.gz", "compress.zlib://nosuch.gz",
    "compress.zlib://data:,a=1", "php://filter/resource=data:,a=1", "php://filter/resource=php://stdin",
    "php://filter/resource=php://memory", "php://filter/resource=kdir.ini", "compress.zlib://kdir.ini",
    "php://filter/resource=foo://x", "compress.zlib://php://stdin",
    "php://filter/read=string.toupper/resource=php://filter/resource=k.ini",
    "file://$d/kdir.ini", "kdir.ini",
] as $name) {
    show($name);
}
"##,
        &[
            ("app/k.ini", r##"a=1
b=two
"##),
            ("app/kdir.ini/keep.txt", ""),
            ("c.ini", r##"a=cwd
"##),
        ],
    );
    assert_eq!(
        out,
        r##"-- php://filter/read=string.toupper/resource=k.ini: {"A":"1","B":"TWO"}
-- php://filter/read=string.toupper/resource=S/k.ini: {"A":"1","B":"TWO"}
-- php://filter/read=nosuch/resource=S/k.ini: [2] parse_ini_file(): Unable to locate filter "nosuch"
[2] parse_ini_file(): Unable to create filter (nosuch)
{"a":"1","b":"two"}
-- php://filter/resource=nosuch.ini: [2] parse_ini_file(php://filter/resource=nosuch.ini): Failed to open stream: operation failed
false
-- php://filter/resource=c.ini: [2] parse_ini_file(): Unable to locate filter "resource=c.ini"
[2] parse_ini_file(): Unable to create filter (resource=c.ini)
{"a":"cwd"}
-- compress.zlib://k.ini.gz: {"a":"1","b":"two"}
-- compress.zlib://S/k.ini.gz: {"a":"1","b":"two"}
-- Compress.Zlib://S/k.ini.gz: {"a":"1","b":"two"}
-- compress.zlib://nosuch.gz: [2] parse_ini_file(compress.zlib://nosuch.gz): Failed to open stream: operation failed
false
-- compress.zlib://data:,a=1: [2] parse_ini_file(compress.zlib://data:,a=1): Failed to open stream: operation failed
false
-- php://filter/resource=data:,a=1: [2] parse_ini_file(php://filter/resource=data:,a=1): Failed to open stream: operation failed
false
-- php://filter/resource=php://stdin: [2] parse_ini_file(php://filter/resource=php://stdin): Failed to open stream: operation failed
false
-- php://filter/resource=php://memory: [2] parse_ini_file(): Unable to locate filter "resource=php:"
[2] parse_ini_file(): Unable to create filter (resource=php:)
[2] parse_ini_file(): Unable to locate filter "memory"
[2] parse_ini_file(): Unable to create filter (memory)
[]
-- php://filter/resource=kdir.ini: [2] parse_ini_file(php://filter/resource=kdir.ini): Failed to open stream: operation failed
false
-- compress.zlib://kdir.ini: [2] parse_ini_file(compress.zlib://kdir.ini): Failed to open stream: operation failed
false
-- php://filter/resource=foo://x: [2] parse_ini_file(): Unable to find the wrapper "foo" - did you forget to enable it when you configured PHP?
[2] parse_ini_file(): Unable to find the wrapper "foo" - did you forget to enable it when you configured PHP?
[2] parse_ini_file(php://filter/resource=foo://x): Failed to open stream: operation failed
false
-- compress.zlib://php://stdin: [2] parse_ini_file(compress.zlib://php://stdin): Failed to open stream: operation failed
false
-- php://filter/read=string.toupper/resource=php://filter/resource=k.ini: [2] parse_ini_file(): Unable to locate filter "resource=k.ini"
[2] parse_ini_file(): Unable to create filter (resource=k.ini)
{"A":"1","B":"TWO"}
-- file://S/kdir.ini: [2] parse_ini_file(D/app/kdir.ini): Failed to open stream: No such file or directory
false
-- kdir.ini: [2] parse_ini_file(D/app/kdir.ini): Failed to open stream: No such file or directory
false
"##
    );
}

/// A read that fails warns with php's `E_NOTICE`, naming the chunk it asked for; a handler that
/// throws from it leaves the reader without a leak. Linux only: there `fstat()` of a pipe has
/// no size, while on macOS it counts the bytes still unread, which the test harness drains.
#[test]
fn test_parse_ini_file_reports_failed_reads_like_php() {
    if target().platform != Platform::Linux {
        return;
    }
    let out = run_fixture(
        r##"foreach (["php://stdout", "php://stderr"] as $name) {
    show($name);
}
set_error_handler(function ($level, $message) { throw new ErrorException($message); });
try {
    parse_ini_file("php://stdout");
} catch (ErrorException $e) {
    echo "caught: ", $e->getMessage(), "\n";
}
show("k.ini");
"##,
        &[
            ("app/k.ini", r##"a=1
b=two
"##),
        ],
    );
    assert_eq!(
        out,
        r##"-- php://stdout: [8] parse_ini_file(): Read of 4096 bytes failed with errno=9 Bad file descriptor
false
-- php://stderr: [8] parse_ini_file(): Read of 4096 bytes failed with errno=9 Bad file descriptor
false
caught: parse_ini_file(): Read of 4096 bytes failed with errno=9 Bad file descriptor
-- k.ini: {"a":"1","b":"two"}
"##
    );
}

/// An error handler that throws from any of the warnings unwinds through the reader's cleanup
/// record, and the next call still works.
#[test]
fn test_parse_ini_file_survives_a_throwing_warning_handler() {
    let out = compile_cli_files_and_run(
        &[
            ("app/main.php", r##"<?php
function clean($message) {
    $root = dirname(__DIR__);
    return str_replace($root, "D", str_replace(realpath($root), "D", $message));
}
set_error_handler(function ($level, $message) { throw new ErrorException(clean($message)); });
foreach (["nosuch.ini", "foo://x", "php://nosuch", "php://filter/read=nosuch/resource=k.ini", "http://x/y"] as $name) {
    try {
        parse_ini_file($name);
        echo "no exception\n";
    } catch (ErrorException $e) {
        echo $e->getMessage(), "\n";
    }
}
echo json_encode(parse_ini_file("k.ini")), "\n";
"##),
            ("app/k.ini", r##"a=1
b=two
"##),
        ],
        "app/main.php",
    );
    assert_eq!(
        out,
        r##"parse_ini_file(nosuch.ini): Failed to open stream: No such file or directory
parse_ini_file(): Unable to find the wrapper "foo" - did you forget to enable it when you configured PHP?
parse_ini_file(): Invalid php:// URL specified
parse_ini_file(): Unable to locate filter "nosuch"
parse_ini_file(): http:// wrapper is disabled in the server configuration by allow_url_include=0
{"a":"1","b":"two"}
"##
    );
}

/// A `Stringable` name stays owned by its object when a warning handler throws from inside the
/// open: the call's operand is a box of the object, and the throw releases that box, never the
/// object's own reference a second time (which left `$m` freed while the program still used it).
#[test]
fn test_parse_ini_file_keeps_a_stringable_name_alive_when_the_handler_throws() {
    let output = compile_and_run_with_heap_debug(
        r##"<?php
class M { function __toString(): string { return __DIR__ . "/missing.ini"; } }
$m = new M;
set_error_handler(function () { throw new RuntimeException("w"); });
for ($i = 0; $i < 3; $i++) {
    try { parse_ini_file($m); } catch (RuntimeException $e) { echo "caught\n"; }
}
restore_error_handler();
var_dump($m instanceof M, (string) $m === __DIR__ . "/missing.ini");
"##,
    );
    assert!(output.success, "{}{}", output.stdout, output.stderr);
    assert_eq!(output.stdout, "caught\ncaught\ncaught\nbool(true)\nbool(true)\n");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// `phar://` names read an archive entry, with the scheme in any case (as the inner resource of
/// a `php://filter/` or `compress.zlib://` URL too), and a `phar://`
/// `include_path` entry serves the names under it before the later entries, as php's
/// `php_resolve_path()` keeps the first candidate the phar wrapper's `url_stat` finds; a
/// literal relative name links the phar bridge for that. A compress wrapper's inner resource
/// found that way is a phar stream, which php refuses to cast to a descriptor. A candidate
/// whose `url_stat` succeeds but that does not open (a directory, implied by its entries or
/// recorded) ends the search with a failed open; there php's warning gives the phar wrapper's
/// cause, `phar error: ...`, where elephc says `operation failed` (#2942), the only lines that
/// differ from the PHP 8.5.10 output.
#[test]
fn test_parse_ini_file_reads_phar_entries_and_phar_include_path_entries() {
    let archive = tar_archive(&[
        ("a.ini", "a=1\n"),
        ("b.ini", "b=from_phar\n"),
        ("c.ini", "c=phar\n"),
        ("sub/d.ini", "d=4\n"),
        ("g.ini.gz", "not gzip\n"),
        ("empty/", ""),
    ]);
    let out = run_fixture(
        r##"show("phar://conf.tar/a.ini");
show("PHAR://conf.tar/a.ini");
foreach (["php://filter/read=string.toupper/resource=PHAR://conf.tar/a.ini", "php://filter/read=string.toupper/resource=Phar://conf.tar/a.ini",
    "compress.zlib://PHAR://conf.tar/a.ini", "php://filter/read=string.toupper/resource=PHAR://conf.tar/nosuch.ini"] as $name) {
    show($name);
}
set_include_path("/nonexistent" . PATH_SEPARATOR . "phar://conf.tar" . PATH_SEPARATOR . ".");
foreach (["b.ini", "c.ini", "./c.ini", substr($argv[0], 0, 0) . "b.ini", "php://filter/read=string.toupper/resource=b.ini",
    "compress.zlib://g.ini.gz", "php://filter/resource=compress.zlib://g.ini.gz", "compress.zlib://php://filter/resource=c.ini"] as $name) {
    show($name);
}
set_include_path("phar://conf.tar/sub");
show("d.ini");
set_include_path("PHAR://conf.tar");
show("b.ini");
set_include_path("phar://nosuch.tar" . PATH_SEPARATOR . ".");
show("e.ini");
show("zz.ini");
set_include_path("phar://conf.tar" . PATH_SEPARATOR . "dirs");
foreach (["sub", "empty", "compress.zlib://sub", "php://filter/resource=empty", "su"] as $name) {
    show($name);
}
"##,
        &[
            ("conf.tar", archive.as_str()),
            ("c.ini", "c=cwd\n"),
            ("app/e.ini", "e=script\n"),
            ("dirs/sub", "x=dirs\n"),
            ("dirs/empty", "x=dirs\n"),
            ("dirs/su", "x=dirs\n"),
        ],
    );
    assert_eq!(
        out,
        r##"-- phar://conf.tar/a.ini: {"a":"1"}
-- PHAR://conf.tar/a.ini: {"a":"1"}
-- php://filter/read=string.toupper/resource=PHAR://conf.tar/a.ini: {"A":"1"}
-- php://filter/read=string.toupper/resource=Phar://conf.tar/a.ini: {"A":"1"}
-- compress.zlib://PHAR://conf.tar/a.ini: [2] parse_ini_file(): Cannot represent a stream of type phar stream as a File Descriptor
[2] parse_ini_file(compress.zlib://PHAR://conf.tar/a.ini): Failed to open stream: operation failed
false
-- php://filter/read=string.toupper/resource=PHAR://conf.tar/nosuch.ini: [2] parse_ini_file(php://filter/read=string.toupper/resource=PHAR://conf.tar/nosuch.ini): Failed to open stream: operation failed
false
-- b.ini: {"b":"from_phar"}
-- c.ini: {"c":"phar"}
-- ./c.ini: {"c":"cwd"}
-- b.ini: {"b":"from_phar"}
-- php://filter/read=string.toupper/resource=b.ini: {"B":"FROM_PHAR"}
-- compress.zlib://g.ini.gz: [2] parse_ini_file(): Cannot represent a stream of type phar stream as a File Descriptor
[2] parse_ini_file(compress.zlib://g.ini.gz): Failed to open stream: operation failed
false
-- php://filter/resource=compress.zlib://g.ini.gz: [2] parse_ini_file(): Cannot represent a stream of type phar stream as a File Descriptor
[2] parse_ini_file(php://filter/resource=compress.zlib://g.ini.gz): Failed to open stream: operation failed
false
-- compress.zlib://php://filter/resource=c.ini: [2] parse_ini_file(): Unable to locate filter "resource=c.ini"
[2] parse_ini_file(): Unable to create filter (resource=c.ini)
[2] parse_ini_file(): Cannot represent a stream of type phar stream as a File Descriptor
[2] parse_ini_file(compress.zlib://php://filter/resource=c.ini): Failed to open stream: operation failed
false
-- d.ini: {"d":"4"}
-- b.ini: {"b":"from_phar"}
-- e.ini: {"e":"script"}
-- zz.ini: [2] parse_ini_file(zz.ini): Failed to open stream: No such file or directory
false
-- sub: [2] parse_ini_file(phar://conf.tar/sub): Failed to open stream: operation failed
false
-- empty: [2] parse_ini_file(phar://conf.tar/empty): Failed to open stream: operation failed
false
-- compress.zlib://sub: [2] parse_ini_file(compress.zlib://sub): Failed to open stream: operation failed
false
-- php://filter/resource=empty: [2] parse_ini_file(php://filter/resource=empty): Failed to open stream: operation failed
false
-- su: {"x":"dirs"}
"##
    );
}

/// A ZIP archive loads as php's zip loader loads it: one entry with a compression method php
/// does not accept refuses the whole archive, so a direct read fails and a `phar://`
/// `include_path` entry over it is passed over; an entry whose deflate stream is corrupt is
/// still found by the phar `url_stat`, so its read fails and the search ends there, while its
/// siblings read. The loader's other refusals (a local header naming another name length or
/// past the end, a central extra field over its length, bytes after the end record, another
/// disk) are refused whole the same way. An entry whose CRC-32 does not match its bytes, or
/// whose local header disagrees with its central record, is found by `url_stat` and fails on
/// its first read, so the search ends there too. php's loaders key a directory entry without its
/// trailing `/`: a zip `.phar/signature.bin/` directory is a signature that cannot be read, and
/// a zip or tar `.phar/stub.php/` directory makes an unsigned archive an executable phar, which
/// the default `phar.require_hash` refuses. The archives are written by the program (`hex2bin()`), as the fixture files
/// are text. The expected output is the PHP 8.5.10 one except the failed opens, where php gives
/// the phar wrapper's cause (`phar error: ...`, and zlib's `data error` notice) and elephc
/// says `operation failed` (#2942).
#[test]
fn test_parse_ini_file_loads_zip_archives_as_php_does() {
    let stub_tar = tar_archive(&[("a.ini", "x=1\n"), (".phar/stub.php/", "")]);
    let out = run_fixture(
        &format!(
            r##"file_put_contents("sib.zip", hex2bin("{sib}"));
file_put_contents("bad.zip", hex2bin("{bad}"));
foreach (["phar://sib.zip/a.ini", "phar://bad.zip/c.ini", "phar://bad.zip/a.ini"] as $name) {{
    show($name);
}}
set_include_path("phar://sib.zip" . PATH_SEPARATOR . "later");
show("a.ini");
set_include_path("phar://bad.zip" . PATH_SEPARATOR . "later");
show("c.ini");
show("a.ini");
// sib.zip with b.bin stored (method 0 in its local header at 41 and its central record at 131)
$good = substr_replace(substr_replace(file_get_contents("sib.zip"), "\0\0", 49, 2), "\0\0", 141, 2);
// a central extra field declaring 8 bytes where 2 follow: b.bin's extra length, the directory size
$over = substr($good, 0, 182) . "UT\x08\x00\x01\x00" . substr($good, 182);
$over = substr_replace(substr_replace($over, "\x06\x00", 161, 2), "\x6c\x00\x00\x00", 200, 4);
$variants = [
    "good" => $good,
    "local" => substr_replace($good, "\x04\x00", 67, 2),
    "offset" => substr_replace($good, "\x00\xff\xff\x7f", 173, 4),
    "extra" => $over,
    "trailing" => $good . "junk",
    "disk" => substr_replace($good, "\x01\x00", 186, 2),
    // a.ini's CRC-32 (local header at 14, central record at 96) zeroed in both, then in the local one
    "crc" => substr_replace(substr_replace($good, "\0\0\0\0", 14, 4), "\0\0\0\0", 96, 4),
    "local_crc" => substr_replace($good, "\0\0\0\0", 14, 4),
];
foreach ($variants as $name => $bytes) {{
    file_put_contents("$name.zip", $bytes);
    show("phar://$name.zip/a.ini");
    set_include_path("phar://$name.zip" . PATH_SEPARATOR . "later");
    show("a.ini");
}}
file_put_contents("signature.zip", hex2bin("{signature}"));
file_put_contents("stub.zip", hex2bin("{stub}"));
foreach (["signature.zip", "stub.zip", "stub.tar"] as $archive) {{
    show("phar://$archive/a.ini");
    set_include_path("phar://$archive" . PATH_SEPARATOR . "later");
    show("a.ini");
}}
"##,
            sib = SIB_ZIP,
            bad = BAD_ZIP,
            signature = SIGNATURE_DIR_ZIP,
            stub = STUB_DIR_ZIP,
        ),
        &[
            ("later/a.ini", "x=later_a\n"),
            ("later/c.ini", "x=later_c\n"),
            ("stub.tar", stub_tar.as_str()),
        ],
    );
    assert_eq!(
        out,
        r##"-- phar://sib.zip/a.ini: [2] parse_ini_file(phar://sib.zip/a.ini): Failed to open stream: operation failed
false
-- phar://bad.zip/c.ini: [2] parse_ini_file(phar://bad.zip/c.ini): Failed to open stream: operation failed
false
-- phar://bad.zip/a.ini: {"x":"bad_a"}
-- a.ini: {"x":"later_a"}
-- c.ini: [2] parse_ini_file(phar://bad.zip/c.ini): Failed to open stream: operation failed
false
-- a.ini: {"x":"bad_a"}
-- phar://good.zip/a.ini: {"x":"sib"}
-- a.ini: {"x":"sib"}
-- phar://local.zip/a.ini: [2] parse_ini_file(phar://local.zip/a.ini): Failed to open stream: operation failed
false
-- a.ini: {"x":"later_a"}
-- phar://offset.zip/a.ini: [2] parse_ini_file(phar://offset.zip/a.ini): Failed to open stream: operation failed
false
-- a.ini: {"x":"later_a"}
-- phar://extra.zip/a.ini: [2] parse_ini_file(phar://extra.zip/a.ini): Failed to open stream: operation failed
false
-- a.ini: {"x":"later_a"}
-- phar://trailing.zip/a.ini: [2] parse_ini_file(phar://trailing.zip/a.ini): Failed to open stream: operation failed
false
-- a.ini: {"x":"later_a"}
-- phar://disk.zip/a.ini: [2] parse_ini_file(phar://disk.zip/a.ini): Failed to open stream: operation failed
false
-- a.ini: {"x":"later_a"}
-- phar://crc.zip/a.ini: [2] parse_ini_file(phar://crc.zip/a.ini): Failed to open stream: operation failed
false
-- a.ini: [2] parse_ini_file(phar://crc.zip/a.ini): Failed to open stream: operation failed
false
-- phar://local_crc.zip/a.ini: [2] parse_ini_file(phar://local_crc.zip/a.ini): Failed to open stream: operation failed
false
-- a.ini: [2] parse_ini_file(phar://local_crc.zip/a.ini): Failed to open stream: operation failed
false
-- phar://signature.zip/a.ini: [2] parse_ini_file(phar://signature.zip/a.ini): Failed to open stream: operation failed
false
-- a.ini: {"x":"later_a"}
-- phar://stub.zip/a.ini: [2] parse_ini_file(phar://stub.zip/a.ini): Failed to open stream: operation failed
false
-- a.ini: {"x":"later_a"}
-- phar://stub.tar/a.ini: [2] parse_ini_file(phar://stub.tar/a.ini): Failed to open stream: operation failed
false
-- a.ini: {"x":"later_a"}
"##
    );
}


/// A tar archive loads as php 8.5.10's tar loader (`phar_parse_tarfile()`) loads it: a header
/// whose checksum does not match refuses the whole archive, so a direct read fails and a
/// `phar://` `include_path` entry over it is passed over; a regular record named `a.ini/` is
/// the file `a.ini`; the last record of a name is the one read; an old (v7) archive without
/// the `ustar` magic loads; a symbolic link reads its target when it names it from the archive
/// root, while a link php resolves only against its own directory is found by `url_stat` and
/// fails to open, ending the search; a reserved `.phar/` file reads; and a GNU `L` record
/// names the record after it. The archives are written by the program, so php and elephc
/// read the same bytes. The expected output is the PHP 8.5.10 one except the failed opens,
/// where php gives the phar wrapper's cause (`phar error: ...`) and elephc says
/// `operation failed` (#2942).
#[test]
fn test_parse_ini_file_loads_tar_archives_as_php_does() {
    let out = run_fixture(
        r##"function tar_rec($name, $data, $type = "0", $link = "", $magic = true) {
    $header = str_pad($name, 100, "\0") . "0000644\0" . "0000000\0" . "0000000\0" . sprintf("%011o\0", strlen($data))
        . "00000000000\0" . "        " . $type . str_pad($link, 100, "\0") . ($magic ? "ustar\x0000" : str_repeat("\0", 8));
    $header = str_pad($header, 512, "\0");
    $sum = 0;
    for ($i = 0; $i < 512; $i++) {
        $sum += ord($header[$i]);
    }
    $header = substr_replace($header, sprintf("%06o\0 ", $sum), 148, 8);
    return $header . str_pad($data, intdiv(strlen($data) + 511, 512) * 512, "\0");
}
$end = str_repeat("\0", 1024);
file_put_contents("checksum.tar", substr_replace(tar_rec("a.ini", "x=bad\n"), "0000000\0", 148, 8) . $end);
file_put_contents("slash.tar", tar_rec("a.ini/", "x=slash\n") . $end);
file_put_contents("twice.tar", tar_rec("a.ini", "x=first\n") . tar_rec("a.ini", "x=second\n") . $end);
file_put_contents("v7.tar", tar_rec("a.ini", "x=v7\n", "0", "", false) . $end);
foreach (["checksum.tar", "slash.tar", "twice.tar", "v7.tar"] as $archive) {
    show("phar://$archive/a.ini");
    set_include_path("phar://$archive" . PATH_SEPARATOR . "later");
    show("a.ini");
}
file_put_contents("links.tar", tar_rec("a.ini", "x=target\n") . tar_rec("l.ini", "", "2", "a.ini")
    . tar_rec("d/t.ini", "x=sub\n") . tar_rec("d/r.ini", "", "2", "t.ini") . tar_rec(".phar/x.ini", "x=control\n") . $end);
foreach (["l.ini", "d/r.ini", ".phar/x.ini"] as $entry) {
    show("phar://links.tar/$entry");
}
set_include_path("phar://links.tar" . PATH_SEPARATOR . "later");
show("l.ini");
show("d/r.ini");
$long = str_repeat("l", 110) . ".ini";
file_put_contents("long.tar", tar_rec("././@LongLink", $long, "L") . tar_rec("short.ini", "x=long\n") . $end);
show("phar://long.tar/$long");
show("phar://long.tar/short.ini");
"##,
        &[("later/a.ini", "x=later_a\n"), ("later/d/r.ini", "x=later_r\n")],
    );
    assert_eq!(
        out,
        r##"-- phar://checksum.tar/a.ini: [2] parse_ini_file(phar://checksum.tar/a.ini): Failed to open stream: operation failed
false
-- a.ini: {"x":"later_a"}
-- phar://slash.tar/a.ini: {"x":"slash"}
-- a.ini: {"x":"slash"}
-- phar://twice.tar/a.ini: {"x":"second"}
-- a.ini: {"x":"second"}
-- phar://v7.tar/a.ini: {"x":"v7"}
-- a.ini: {"x":"v7"}
-- phar://links.tar/l.ini: {"x":"target"}
-- phar://links.tar/d/r.ini: [2] parse_ini_file(phar://links.tar/d/r.ini): Failed to open stream: operation failed
false
-- phar://links.tar/.phar/x.ini: {"x":"control"}
-- l.ini: {"x":"target"}
-- d/r.ini: [2] parse_ini_file(phar://links.tar/d/r.ini): Failed to open stream: operation failed
false
-- phar://long.tar/llllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllll.ini: {"x":"long"}
-- phar://long.tar/short.ini: [2] parse_ini_file(phar://long.tar/short.ini): Failed to open stream: operation failed
false
"##
    );
}

/// A `phar://` path names the entry php's wrapper names: the path is folded as
/// `phar_fix_filepath()` folds it (trailing and repeated slashes, `.` and `..` segments, a
/// segment of three dots, never above the root), the root (`sub/..`, or no path at all) does
/// not open, a path with no `/` after its first segment is kept (`//a.ini` reads `a.ini`) and a
/// `?` ends the name an open looks up. Through `include_path` the phar `url_stat` is asked
/// first, as `php_resolve_path()` asks it: `a.ini?x` and the `phar://p.tar/` entry's
/// `phar://p.tar//a.ini` are not found there, so the search moves on although the open would
/// read them, while `sub/` and the root are directories that end the search. The expected
/// output is the PHP 8.5.10 one except the failed opens, where php gives the phar wrapper's
/// cause (`phar error: ...`) and elephc says `operation failed` (#2942).
#[test]
fn test_parse_ini_file_folds_phar_paths_as_php_does() {
    let archive = tar_archive(&[("a.ini", "x=phar_a\n"), ("sub/d.ini", "x=phar_d\n"), ("empty/", "")]);
    let out = run_fixture(
        r##"foreach (["phar://p.tar/a.ini/", "phar://p.tar/sub/../a.ini", "phar://p.tar/./sub//d.ini", "phar://p.tar/../sub/d.ini", "phar://p.tar/.../a.ini",
    "phar://p.tar//a.ini", "phar://p.tar/a.ini?x=1", "phar://p.tar/empty/", "phar://p.tar/sub/..", "phar://p.tar"] as $name) {
    show($name);
}
set_include_path("phar://p.tar" . PATH_SEPARATOR . "later");
foreach (["a.ini/", "sub/../a.ini", "x/../a.ini", "sub//d.ini", "sub/", "sub/..", "a.ini?x"] as $name) {
    show($name);
}
set_include_path("phar://p.tar/" . PATH_SEPARATOR . "later");
show("a.ini");
"##,
        &[("p.tar", archive.as_str()), ("later/a.ini", "x=later_a\n")],
    );
    assert_eq!(
        out,
        r##"-- phar://p.tar/a.ini/: {"x":"phar_a"}
-- phar://p.tar/sub/../a.ini: {"x":"phar_a"}
-- phar://p.tar/./sub//d.ini: {"x":"phar_d"}
-- phar://p.tar/../sub/d.ini: {"x":"phar_d"}
-- phar://p.tar/.../a.ini: {"x":"phar_a"}
-- phar://p.tar//a.ini: {"x":"phar_a"}
-- phar://p.tar/a.ini?x=1: {"x":"phar_a"}
-- phar://p.tar/empty/: [2] parse_ini_file(phar://p.tar/empty/): Failed to open stream: operation failed
false
-- phar://p.tar/sub/..: [2] parse_ini_file(phar://p.tar/sub/..): Failed to open stream: operation failed
false
-- phar://p.tar: [2] parse_ini_file(phar://p.tar): Failed to open stream: operation failed
false
-- a.ini/: {"x":"phar_a"}
-- sub/../a.ini: {"x":"phar_a"}
-- x/../a.ini: {"x":"phar_a"}
-- sub//d.ini: {"x":"phar_d"}
-- sub/: [2] parse_ini_file(phar://p.tar/sub/): Failed to open stream: operation failed
false
-- sub/..: [2] parse_ini_file(phar://p.tar/sub/..): Failed to open stream: operation failed
false
-- a.ini?x: [2] parse_ini_file(a.ini?x): Failed to open stream: No such file or directory
false
-- a.ini: {"x":"later_a"}
"##
    );
}


/// A ZIP archive (as `hex2bin()` input) whose stored `a.ini` reads `x=sib`, beside a `b.bin`
/// entry with compression method 99, which php's zip loader refuses.
const SIB_ZIP: &str = concat!(
    "504b03041400000000000000215cde4d9086060000000600000005000000612e696e69783d736962",
    "0a504b03041400000063000000215c3c7ba019040000000400000005000000622e62696e7a7a7a7a",
    "504b010214031400000000000000215cde4d90860600000006000000050000000000000000000000",
    "800100000000612e696e69504b010214031400000063000000215c3c7ba019040000000400000005",
    "0000000000000000000000800129000000622e62696e504b05060000000002000200660000005000",
    "00000000",
);

/// A ZIP archive (as `hex2bin()` input) with a stored `a.ini` (`x=1`) and an empty
/// `.phar/signature.bin/` directory entry.
const SIGNATURE_DIR_ZIP: &str = concat!(
    "504b03041400000000000000215000cff485040000000400000005000000612e696e69783d310a50",
    "4b030414000000000000002150000000000000000000000000140000002e706861722f7369676e61",
    "747572652e62696e2f504b010214031400000000000000215000cff4850400000004000000050000",
    "000000000000000000800100000000612e696e69504b010214031400000000000000215000000000",
    "00000000000000001400000000000000000000008001270000002e706861722f7369676e61747572",
    "652e62696e2f504b0506000000000200020075000000590000000000",
);

/// A ZIP archive (as `hex2bin()` input) with a stored `a.ini` (`x=1`) and an empty
/// `.phar/stub.php/` directory entry, and no signature.
const STUB_DIR_ZIP: &str = concat!(
    "504b03041400000000000000215000cff485040000000400000005000000612e696e69783d310a50",
    "4b0304140000000000000021500000000000000000000000000f0000002e706861722f737475622e",
    "7068702f504b010214031400000000000000215000cff48504000000040000000500000000000000",
    "00000000800100000000612e696e69504b0102140314000000000000002150000000000000000000",
    "0000000f00000000000000000000008001270000002e706861722f737475622e7068702f504b0506",
    "000000000200020070000000540000000000",
);

/// A ZIP archive (as `hex2bin()` input) with a stored `a.ini` (`x=bad_a`) and a deflated
/// `c.ini` whose first six stream bytes are flipped, so its payload does not decode.
const BAD_ZIP: &str = concat!(
    "504b03041400000000000000215c53dbda7d080000000800000005000000612e696e69783d626164",
    "5f610a504b03041400000008000000215c7dc2656e0d000000a000000005000000632e696e69544f",
    "b2b5b3764fe6aa18a43400504b010214031400000000000000215c53dbda7d080000000800000005",
    "0000000000000000000000800100000000612e696e69504b010214031400000008000000215c7dc2",
    "656e0d000000a000000005000000000000000000000080012b000000632e696e69504b0506000000",
    "0002000200660000005b0000000000",
);

/// A dynamic callable selector lowers a `parse_ini_file()` wrapper whether or not the program
/// names the builtin, and the wrapper publishes only the stream readers the program links, so a
/// program that never calls it directly links (it failed to, on the readers it did not link)
/// and runs. Called through a name known only at run time, it reads a plain file through
/// `include_path`; a `phar://` name fails closed there, as such a program does not link the phar
/// bridge, where php reads the entry. The fixture skips the shared prelude, whose `show()`
/// calls `parse_ini_file()` directly and so links every reader.
#[test]
fn test_parse_ini_file_dynamic_callable_links_without_its_stream_readers() {
    let archive = tar_archive(&[("a.ini", "a=1\n")]);
    let main = r#"<?php
set_error_handler(function ($level, $message) {
    echo "[$level] ", str_replace(dirname(__DIR__), "D", $message), "\n";
    return true;
});
$names = ["strtoupper", "parse_ini_file"];
$upper = $names[$argc - 1];
echo $upper("abc"), "\n";
$parse = $names[$argc];
echo json_encode($parse("conf/a.ini")), "\n";
echo json_encode($parse("phar://" . dirname(__DIR__) . "/p.tar/a.ini")), "\n";
"#;
    let out = compile_cli_files_and_run(
        &[("app/main.php", main), ("conf/a.ini", "a=1\n"), ("p.tar", &archive)],
        "app/main.php",
    );
    assert_eq!(
        out,
        "ABC\n{\"a\":\"1\"}\n[2] parse_ini_file(phar://D/p.tar/a.ini): Failed to open stream: operation failed\nfalse\n"
    );
}

/// Whether a compress wrapper's inner stream is a phar stream stays the answer of its own
/// include-style open, though warnings run the error handler and PHP code in it opens other
/// streams: while a `php://filter` resource's filters are created, and during the inner open
/// itself (an unknown wrapper, tried as a path). A `php://filter` nested in another passes its
/// resource's answer on. A nested `compress.zlib://` read cleared the shared marker, so a
/// resource found in a `phar://` `include_path` entry was read where PHP refuses to cast it,
/// and a nested `parse_ini_file()` through that entry set it, so a local resource was refused.
/// The first case and the calls without a nested open match the PHP 8.5.10 output. In the others, PHP 8.5.10 crashes (its ini scanner is not reentrant: the
/// nested parse runs inside the outer one's open); elephc answers as without the nested call.
#[test]
fn test_parse_ini_file_keeps_its_phar_stream_check_across_nested_opens() {
    let archive = tar_archive(&[("b.ini", "b=from_phar\n")]);
    let out = run_fixture(
        r##"class Nested { public static string $mode = ""; }
set_include_path("phar://conf.tar" . PATH_SEPARATOR . ".");
set_error_handler(function ($level, $message) {
    echo "[$level] ", clean($message), "\n";
    if (Nested::$mode === "phar") {
        echo "   nested: ", json_encode(parse_ini_file("b.ini")), "\n";
    } elseif (Nested::$mode === "compress") {
        echo "   nested: ", json_encode(file_get_contents("compress.zlib://local.ini")), "\n";
    }
    return true;
});
Nested::$mode = "compress";
show("compress.zlib://php://filter/read=bogus/resource=b.ini");
Nested::$mode = "";
show("compress.zlib://php://filter/read=bogus/resource=local.ini");
show("compress.zlib://php://filter/read=bogus/resource=b.ini");
Nested::$mode = "phar";
show("compress.zlib://php://filter/read=bogus/resource=local.ini");
foreach (["", "phar"] as $mode) {
    Nested::$mode = $mode;
    show("compress.zlib://foo://local.ini");
    show("compress.zlib://php://filter/read=/resource=foo://local.ini");
}
Nested::$mode = "";
show("compress.zlib://php://filter/read=/resource=php://filter/read=/resource=b.ini");
show("compress.zlib://php://filter/read=/resource=php://filter/read=/resource=local.ini");
"##,
        &[("conf.tar", archive.as_str()), ("local.ini", "l=1\n"), ("foo:/local.ini", "l=2\n")],
    );
    assert_eq!(
        out,
        r##"-- compress.zlib://php://filter/read=bogus/resource=b.ini: [2] parse_ini_file(): Unable to locate filter "bogus"
   nested: "l=1\n"
[2] parse_ini_file(): Unable to create filter (bogus)
   nested: "l=1\n"
[2] parse_ini_file(): Cannot represent a stream of type phar stream as a File Descriptor
   nested: "l=1\n"
[2] parse_ini_file(compress.zlib://php://filter/read=bogus/resource=b.ini): Failed to open stream: operation failed
   nested: "l=1\n"
false
-- compress.zlib://php://filter/read=bogus/resource=local.ini: [2] parse_ini_file(): Unable to locate filter "bogus"
[2] parse_ini_file(): Unable to create filter (bogus)
{"l":"1"}
-- compress.zlib://php://filter/read=bogus/resource=b.ini: [2] parse_ini_file(): Unable to locate filter "bogus"
[2] parse_ini_file(): Unable to create filter (bogus)
[2] parse_ini_file(): Cannot represent a stream of type phar stream as a File Descriptor
[2] parse_ini_file(compress.zlib://php://filter/read=bogus/resource=b.ini): Failed to open stream: operation failed
false
-- compress.zlib://php://filter/read=bogus/resource=local.ini: [2] parse_ini_file(): Unable to locate filter "bogus"
   nested: {"b":"from_phar"}
[2] parse_ini_file(): Unable to create filter (bogus)
   nested: {"b":"from_phar"}
{"l":"1"}
-- compress.zlib://foo://local.ini: [2] parse_ini_file(): Unable to find the wrapper "foo" - did you forget to enable it when you configured PHP?
{"l":"2"}
-- compress.zlib://php://filter/read=/resource=foo://local.ini: [2] parse_ini_file(): Unable to find the wrapper "foo" - did you forget to enable it when you configured PHP?
{"l":"2"}
-- compress.zlib://foo://local.ini: [2] parse_ini_file(): Unable to find the wrapper "foo" - did you forget to enable it when you configured PHP?
   nested: {"b":"from_phar"}
{"l":"2"}
-- compress.zlib://php://filter/read=/resource=foo://local.ini: [2] parse_ini_file(): Unable to find the wrapper "foo" - did you forget to enable it when you configured PHP?
   nested: {"b":"from_phar"}
{"l":"2"}
-- compress.zlib://php://filter/read=/resource=php://filter/read=/resource=b.ini: [2] parse_ini_file(): Cannot represent a stream of type phar stream as a File Descriptor
[2] parse_ini_file(compress.zlib://php://filter/read=/resource=php://filter/read=/resource=b.ini): Failed to open stream: operation failed
false
-- compress.zlib://php://filter/read=/resource=php://filter/read=/resource=local.ini: {"l":"1"}
"##
    );
}

/// A user wrapper read as a compress wrapper's inner stream (directly, or as the resource of a
/// `php://filter` layer) runs PHP code in its `stream_open`, and a `parse_ini_file()` there that
/// reads a `phar://` `include_path` entry set the shared phar-stream marker, so the cast that
/// follows refused the wrapper's stream as a phar stream. `file_get_contents()` and `fopen()`
/// share that reader; the output is identical to PHP 8.5.10's. The wrapper answers
/// `stream_cast()` too, which PHP's zlib wrapper uses where elephc reads `stream_read()`.
#[test]
fn test_parse_ini_file_nested_in_a_user_wrapper_keeps_its_stream_castable() {
    let archive = tar_archive(&[("b.ini", "b=from_phar\n")]);
    let out = run_fixture(
        r##"class Mine {
    public $context;
    private $h;
    public function stream_open(string $path, string $mode, int $options, ?string &$opened): bool {
        echo "open ", $path, ": ", json_encode(parse_ini_file("b.ini")), "\n";
        $this->h = fopen("payload.txt", "r");
        return true;
    }
    public function stream_read(int $count): string|false { return fread($this->h, $count); }
    public function stream_eof(): bool { return feof($this->h); }
    public function stream_stat(): array|false { return []; }
    public function stream_cast(int $as) { return $this->h; }
    public function stream_close(): void { fclose($this->h); }
}
set_include_path("phar://conf.tar");
set_error_handler(function ($level, $message) { echo "[$level] ", clean($message), "\n"; return true; });
stream_wrapper_register("mine", "Mine");
var_dump(file_get_contents("compress.zlib://mine://payload"));
$h = fopen("compress.zlib://mine://payload", "r");
var_dump($h === false ? false : fread($h, 100));
var_dump(file_get_contents("compress.zlib://php://filter/read=/resource=mine://payload"));
"##,
        &[("conf.tar", archive.as_str()), ("payload.txt", "a=1\n")],
    );
    assert_eq!(
        out,
        "open mine://payload: {\"b\":\"from_phar\"}\nstring(4) \"a=1\n\"\n\
open mine://payload: {\"b\":\"from_phar\"}\nstring(4) \"a=1\n\"\n\
open mine://payload: {\"b\":\"from_phar\"}\nstring(4) \"a=1\n\"\n"
    );
}

/// A zip data archive holding `a.ini` and a SHA-1 `.phar/signature.bin`, as php 8.5.10's
/// `PharData` writes it (the local records end at 152, where the central directory starts).
const SIGNED_ZIP: &str = concat!(
    "504b03040000000800006c4c955d15d7e5a8040000000400000005001200612e696e696e750e0084",
    "5bb5fca4010000000000000000613d310a504b030400000008000000002100c64b31db1c0000001c",
    "000000130012002e706861722f7369676e61747572652e62696e6e750e00ff12d941000000000000",
    "0000000002000000140000008470718a5e73a9b10c3d43cbaa9ad4e9bd5d3485504b010200000000",
    "000800006c4c955d15d7e5a80400000004000000050012000000000000000000000000000000612e",
    "696e696e750e00845bb5fca4010000000000000000504b0102000000000008000000002100c64b31",
    "db1c0000001c0000001300120000000000000000000000390000002e706861722f7369676e617475",
    "72652e62696e6e750e00ff12d94100000000000000000000504b0506000000000200020098000000",
    "980000000000",
);

/// A signed zip opens when its signature covers what php 8.5.10 hashes (the bytes before the
/// signature's local header, the central records before its record, the comment), so padding
/// between the signature's local record and the directory leaves it readable; an entry after
/// the signature refuses the archive, whether its digest is php's or one taken over every byte
/// but the signature's records, which elephc accepted. php reads the digest after the signature
/// payload's eight-byte head whatever its length word says, which elephc refused. php reads a
/// `.phar/signature.bin/` directory record's signature where its loader places a directory's
/// payload, a byte before the written signature here (refused, where elephc read the written
/// bytes) or at it when the central extra is a byte longer, and reads a signature record naming
/// deflate as it is (elephc refused it). The archives are written by the program (`hex2bin()`,
/// `pack()`), as the fixture files are text. The output is php 8.5.10's except the failed opens,
/// where php gives the phar wrapper's cause (`phar error: entries exist after signature`,
/// `signature cannot be verified: broken signature`, `... broken or unsupported signature`) and
/// elephc says `operation failed` (#2942).
#[test]
fn test_parse_ini_file_checks_zip_signatures_as_php_does() {
    let out = run_fixture(
        &format!(
            r##"// a.ini, then a SHA-1 .phar/signature.bin, as php 8.5.10's PharData writes them: the local
// records end at 152, where the central directory starts; the digest is at 132..152
$base = hex2bin("{signed}");
// PAD! between the signature's local record and the directory, whose offset (the end record's,
// at 324 once moved) grows by 4: php's signed range does not reach these bytes
$gap = substr($base, 0, 152) . "PAD!" . substr($base, 152);
$gap = substr_replace($gap, pack("V", 156), 324, 4);
// b.ini after the signature: its local record before the directory, its central record last
$data = "b=1\n";
$local = "PK\x03\x04" . pack("vvvvvVVVvv", 20, 0, 0, 0, 0, crc32($data), 4, 4, 5, 0) . "b.ini" . $data;
$central = "PK\x01\x02" . pack("vvvvvvVVVvvvvvVV", 20, 20, 0, 0, 0, 0, crc32($data), 4, 4, 5, 0, 0, 0, 0, 0, 152) . "b.ini";
$after = substr($base, 0, 152) . $local . substr($base, 152, 152) . $central
    . "PK\x05\x06" . pack("vvvvVVv", 0, 0, 3, 3, 203, 191, 0);
// the same, its digest taken over every byte but the signature's records instead of php's range
$range = substr($after, 0, 57) . substr($after, 152, 39) . substr($after, 191, 69) . substr($after, 343, 51);
$resigned = substr_replace($after, sha1($range, true), 132, 20);
// the signature payload's length word (at 128) says 0 bytes: php reads the digest after it anyway
$len0 = substr_replace($base, pack("V", 0), 128, 4);
// one record laid out as the archive above lays them out, its central extra field given
function zip_record(string &$local, string &$central, string $name, string $data, string $central_extra, int $method): void {{
    $sizes = pack("VVV", crc32($data), strlen($data), strlen($data));
    $offset = strlen($local);
    $local .= "PK\x03\x04" . pack("vvvvv", 20, 0, $method, 0, 0) . $sizes . pack("vv", strlen($name), 18)
        . $name . "nu" . pack("v", 14) . str_repeat("\0", 14) . $data;
    $central .= "PK\x01\x02" . pack("vvvvvv", 20, 20, 0, $method, 0, 0) . $sizes
        . pack("vvvvvVV", strlen($name), strlen($central_extra), 0, 0, 0, 0, $offset) . $name . $central_extra;
}}
// a.ini, then a SHA-1 signature over php's range named $name, $pad zero bytes after the nu
// field of its central extra, naming $method
function signed_zip(string $name, int $pad, int $method): string {{
    $nu = "nu" . pack("v", 14) . str_repeat("\0", 14);
    $local = "";
    $central = "";
    zip_record($local, $central, "a.ini", "a=1\n", $nu, 0);
    $signature = pack("VV", 2, 20) . sha1($local . $central, true);
    zip_record($local, $central, $name, $signature, $nu . str_repeat("\0", $pad), $method);
    return $local . $central . "PK\x05\x06" . pack("vvvvVVv", 0, 0, 2, 2, strlen($central), strlen($local), 0);
}}
// a directory record's payload is placed from its central record, past the name without its
// `/` and the central extra: a byte before the signature's bytes, unless that extra is a byte
// longer; and the signature is read as it is whatever method its record names
$archives = ["base" => $base, "gap" => $gap, "after" => $after, "resigned" => $resigned, "len0" => $len0,
    "dirsig" => signed_zip(".phar/signature.bin/", 0, 0), "aligned" => signed_zip(".phar/signature.bin/", 1, 0),
    "deflate" => signed_zip(".phar/signature.bin", 0, 8)];
foreach ($archives as $name => $bytes) {{
    file_put_contents("$name.zip", $bytes);
    show("phar://$name.zip/a.ini");
    set_include_path("phar://$name.zip" . PATH_SEPARATOR . "later");
    show("a.ini");
}}
"##,
            signed = SIGNED_ZIP,
        ),
        &[("later/a.ini", "x=later_a\n")],
    );
    assert_eq!(
        out,
        r##"-- phar://base.zip/a.ini: {"a":"1"}
-- a.ini: {"a":"1"}
-- phar://gap.zip/a.ini: {"a":"1"}
-- a.ini: {"a":"1"}
-- phar://after.zip/a.ini: [2] parse_ini_file(phar://after.zip/a.ini): Failed to open stream: operation failed
false
-- a.ini: {"x":"later_a"}
-- phar://resigned.zip/a.ini: [2] parse_ini_file(phar://resigned.zip/a.ini): Failed to open stream: operation failed
false
-- a.ini: {"x":"later_a"}
-- phar://len0.zip/a.ini: {"a":"1"}
-- a.ini: {"a":"1"}
-- phar://dirsig.zip/a.ini: [2] parse_ini_file(phar://dirsig.zip/a.ini): Failed to open stream: operation failed
false
-- a.ini: {"x":"later_a"}
-- phar://aligned.zip/a.ini: {"a":"1"}
-- a.ini: {"a":"1"}
-- phar://deflate.zip/a.ini: {"a":"1"}
-- a.ini: {"a":"1"}
"##
    );
}

/// php 8.5.10's `phar_parse_pharfile()` refuses a native manifest record with an empty name
/// ("zero-length filename encountered", a record php writes for `phar://x.phar/?x`), so a
/// signed native phar holding `a.ini` and such a record does not load: its `phar://` read
/// fails, and an `include_path` search passes over it to the next directory. elephc read
/// `a.ini` from it and stopped the search there. The archives are written by the program
/// (`pack()`, `sha1()`); the output is php 8.5.10's except the failed open, where php gives
/// the loader's cause and elephc says `operation failed` (#2942).
#[test]
fn test_parse_ini_file_passes_over_a_native_phar_with_an_empty_entry_name() {
    let out = run_fixture(
        r##"// a SHA-1 signed native phar of `$entries` (name => contents), laid out as php writes one
function native_phar(array $entries): string {
    $manifest = "";
    $data = "";
    foreach ($entries as $name => $contents) {
        $name = (string) $name;
        $manifest .= pack("V", strlen($name)) . $name
            . pack("VVVVVV", strlen($contents), 0, strlen($contents), crc32($contents), 0x1a4, 0);
        $data .= $contents;
    }
    $manifest = pack("V", count($entries)) . "\x11\x00" . pack("VVV", 0x10000, 0, 0) . $manifest;
    $phar = "<?php __HALT_COMPILER(); ?>\r\n" . pack("V", strlen($manifest)) . $manifest . $data;
    return $phar . sha1($phar, true) . pack("V", 2) . "GBMB";
}
file_put_contents("named.phar", native_phar(["a.ini" => "k=1\n", "b.ini" => "Z"]));
file_put_contents("empty.phar", native_phar(["a.ini" => "k=1\n", "" => "Z"]));
foreach (["named", "empty"] as $name) {
    show("phar://$name.phar/a.ini");
    set_include_path("phar://$name.phar" . PATH_SEPARATOR . "later");
    show("a.ini");
}
"##,
        &[("later/a.ini", "k=from-disk\n")],
    );
    assert_eq!(
        out,
        r##"-- phar://named.phar/a.ini: {"k":"1"}
-- a.ini: {"k":"1"}
-- phar://empty.phar/a.ini: [2] parse_ini_file(phar://empty.phar/a.ini): Failed to open stream: operation failed
false
-- a.ini: {"k":"from-disk"}
"##
    );
}

/// php 8.5.10's `phar_parse_pharfile()` refuses a native phar whose API version is below
/// 1.0.0, whose uncompressed entry declares a size its stored bytes do not have, whose
/// manifest length leaves out part of a record, or whose stored alias holds a `/`; an
/// `include_path` search passes over each to the next directory. It loads one whose last entry
/// runs past the end of the file, reading `a.ini` from it. elephc loaded the first four and
/// refused the last. The signed archives are written by the program (`pack()`, `sha1()`); the
/// output is php 8.5.10's.
#[test]
fn test_parse_ini_file_passes_over_native_phars_php_refuses() {
    let out = run_fixture(
        r##"// a SHA-1 signed native phar of `$entries` (name => [contents, declared size]) with API
// version bytes `$api` and alias `$alias`, its manifest length `$short` bytes short and `$cut`
// bytes cut from its end before the signature
function native_phar(array $entries, string $api, string $alias, int $short, int $cut): string {
    $manifest = "";
    $data = "";
    foreach ($entries as $name => $entry) {
        $name = (string) $name;
        $manifest .= pack("V", strlen($name)) . $name
            . pack("VVVVVV", $entry[1], 0, strlen($entry[0]), crc32($entry[0]), 0x1a4, 0);
        $data .= $entry[0];
    }
    $manifest = pack("V", count($entries)) . $api . pack("VV", 0x10000, strlen($alias)) . $alias
        . pack("V", 0) . $manifest;
    $phar = "<?php __HALT_COMPILER(); ?>\r\n" . pack("V", strlen($manifest) - $short) . $manifest . $data;
    $phar = substr($phar, 0, strlen($phar) - $cut);
    return $phar . sha1($phar, true) . pack("V", 2) . "GBMB";
}
$a = ["k=from-phar\n", 12];
$cases = [
    "plain" => native_phar(["a.ini" => $a], "\x11\x10", "", 0, 0),
    "api0" => native_phar(["a.ini" => $a], "\x00\x00", "", 0, 0),
    "sizes" => native_phar(["a.ini" => $a, "b.ini" => ["Z", 99]], "\x11\x10", "", 0, 0),
    "short" => native_phar(["a.ini" => $a], "\x11\x10", "", 1, 0),
    "alias" => native_phar(["a.ini" => $a], "\x11\x10", "a/b", 0, 0),
    "cut" => native_phar(["a.ini" => $a, "b.ini" => [str_repeat("j", 40), 40]], "\x11\x10", "", 0, 35),
];
foreach ($cases as $name => $bytes) {
    file_put_contents("$name.phar", $bytes);
    set_include_path("phar://$name.phar" . PATH_SEPARATOR . "later");
    echo $name, " ";
    show("a.ini");
}
"##,
        &[("later/a.ini", "k=from-disk\n")],
    );
    assert_eq!(
        out,
        r##"plain -- a.ini: {"k":"from-phar"}
api0 -- a.ini: {"k":"from-disk"}
sizes -- a.ini: {"k":"from-disk"}
short -- a.ini: {"k":"from-disk"}
alias -- a.ini: {"k":"from-disk"}
cut -- a.ini: {"k":"from-phar"}
"##
    );
}
