//! Purpose:
//! Migrated PHP 8.5.10 `ext/fileinfo` tests as inline Rust fixtures.
//!
//! Called from:
//! - `cargo test` through `tests/codegen/fileinfo_php_src.rs`.
//!
//! Key details:
//! - Each test carries its PHP source and assertion inline. The original `.phpt`
//!   sources are no longer committed; the binary/text assets remain under
//!   `tests/php_src/fileinfo/` with their `LICENSE` and `VERSION`.
//! - The test process never parses a `.phpt` file at run time.
//! - Hand-maintained: edit a test here when adding or refreshing a case.
//!   `scripts/php-src-fileinfo.py` remains available to compare a newer php-src
//!   checkout against the compiler.

use super::{assert_format, run_case, run_case_with_heap};

/// Replays php-src `bug-gh11891.phpt`.
#[test]
fn test_php_src_fileinfo_bug_gh11891() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_bug_gh11891") { return; }
    let out = run_case(r#"<?php
var_dump(
    (new \finfo(\FILEINFO_MIME_TYPE))->file(
        __DIR__ . '/bug-gh11891.svg',
    ),
);
"#, &[], &[]);
    assert_eq!(out, r#"string(13) "image/svg+xml""#);
}

/// Replays php-src `bug57547.phpt`.
#[test]
fn test_php_src_fileinfo_bug57547() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_bug57547") { return; }
    let out = run_case(r#"<?php

$filenames = array("..", __FILE__);

foreach ($filenames as $filename) {
    $finfo = new finfo(FILEINFO_MIME);
    var_dump($finfo->file($filename));

    $finfo2 = new finfo();
    var_dump($finfo2->file($filename, FILEINFO_MIME));
}

"#, &[], &[]);
    assert_eq!(out, r#"string(9) "directory"
string(9) "directory"
string(28) "text/x-php; charset=us-ascii"
string(28) "text/x-php; charset=us-ascii""#);
}

/// Replays php-src `bug61173.phpt`.
#[test]
fn test_php_src_fileinfo_bug61173() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_bug61173") { return; }
    let out = run_case(r#"<?php

try {
    $finfo = new finfo(1, '', false);
    var_dump($finfo);
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
"#, &[], &[]);
    assert_eq!(out, r#"finfo::__construct() expects at most 2 arguments, 3 given"#);
}

/// Replays php-src `bug61964-mb.phpt`.
#[test]
fn test_php_src_fileinfo_bug61964_mb() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_bug61964_mb") { return; }
    let out = run_case(r#"<?php

$magic_file = __DIR__ . DIRECTORY_SEPARATOR . 'magic私はガラスを食べられます';

$ret = @finfo_open(FILEINFO_NONE, $magic_file . ".non-exits私はガラスを食べられます");
var_dump($ret);

$dir = __DIR__ . "/bug61964-mb";
@mkdir($dir);

$magic_file_copy = $dir . "/magic私はガラスを食べられます.copy";
$magic_file_copy2 = $magic_file_copy . "2";
copy($magic_file, $magic_file_copy);
copy($magic_file, $magic_file_copy2);

$ret = finfo_open(FILEINFO_NONE, $dir);
var_dump($ret);

$ret = @finfo_open(FILEINFO_NONE, $dir);
var_dump($ret);

$ret = @finfo_open(FILEINFO_NONE, $dir. "/non-exits-dir私はガラスを食べられます");
var_dump($ret);

// write some test files to test folder
file_put_contents($dir . "/test1.txt", "string\n> Core\n> Me");
file_put_contents($dir . "/test2.txt", "a\nb\n");
@mkdir($dir . "/test-inner-folder私はガラスを食べられます");

finfo_open(FILEINFO_NONE, $dir);
echo "DONE: testing dir with files\n";

rmdir($dir . "/test-inner-folder私はガラスを食べられます");
unlink($dir . "/test1.txt");
unlink($dir . "/test2.txt");

unlink($magic_file_copy);
unlink($magic_file_copy2);
rmdir($dir);
"#, &[], &[]);
    assert_format(&out, r#"bool(false)%A
object(finfo)#%d (0) {
}
object(finfo)#%d (0) {
}
bool(false)%A
Warning: finfo_open(): offset `string' invalid in %stest.php on line %d

Warning: finfo_open(): offset ` Core' invalid in %stest.php on line %d

Warning: finfo_open(): offset ` Me' invalid in %stest.php on line %d

Warning: finfo_open(): offset `a' invalid in %stest.php on line %d

Warning: finfo_open(): offset `b' invalid in %stest.php on line %d

Warning: finfo_open(): Failed to load magic database at "%sbug61964-mb" in %stest.php on line %d
DONE: testing dir with files"#);
}

/// Replays php-src `bug61964.phpt`.
#[test]
fn test_php_src_fileinfo_bug61964() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_bug61964") { return; }
    let out = run_case(r#"<?php

$magic_file = __DIR__ . DIRECTORY_SEPARATOR . 'magic';

$ret = @finfo_open(FILEINFO_NONE, $magic_file . ".non-exits");
var_dump($ret);

$dir = __DIR__ . "/bug61964";
@mkdir($dir);

$magic_file_copy = $dir . "/magic.copy";
$magic_file_copy2 = $magic_file_copy . "2";
copy($magic_file, $magic_file_copy);
copy($magic_file, $magic_file_copy2);

$ret = finfo_open(FILEINFO_NONE, $dir);
var_dump($ret);

$ret = @finfo_open(FILEINFO_NONE, $dir);
var_dump($ret);

$ret = @finfo_open(FILEINFO_NONE, $dir. "/non-exits-dir");
var_dump($ret);

// write some test files to test folder
file_put_contents($dir . "/test1.txt", "string\n> Core\n> Me");
file_put_contents($dir . "/test2.txt", "a\nb\n");
@mkdir($dir . "/test-inner-folder");

finfo_open(FILEINFO_NONE, $dir);
echo "DONE: testing dir with files\n";

rmdir($dir . "/test-inner-folder");
unlink($dir . "/test1.txt");
unlink($dir . "/test2.txt");

unlink($magic_file_copy);
unlink($magic_file_copy2);
rmdir($dir);
"#, &[], &[]);
    assert_format(&out, r#"bool(false)%A
object(finfo)#%d (0) {
}
object(finfo)#%d (0) {
}
bool(false)%A
Warning: finfo_open(): offset `string' invalid in %stest.php on line %d

Warning: finfo_open(): offset ` Core' invalid in %stest.php on line %d

Warning: finfo_open(): offset ` Me' invalid in %stest.php on line %d

Warning: finfo_open(): offset `a' invalid in %stest.php on line %d

Warning: finfo_open(): offset `b' invalid in %stest.php on line %d

Warning: finfo_open(): Failed to load magic database at "%sbug61964" in %stest.php on line %d
DONE: testing dir with files"#);
}

/// Replays php-src `bug67516.phpt`.
#[test]
fn test_php_src_fileinfo_bug67516() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_bug67516") { return; }
    let out = run_case(r#"<?php

$f = new finfo;
var_dump($f->file(__DIR__ . "/bug67516.gif", FILEINFO_MIME_TYPE));
var_dump($f->file(__DIR__ . "/bug67516.gif", FILEINFO_MIME));
"#, &[], &[]);
    assert_eq!(out, r#"string(9) "image/gif"
string(25) "image/gif; charset=binary""#);
}

/// Replays php-src `bug67647-mb.phpt`.
#[test]
fn test_php_src_fileinfo_bug67647_mb() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_bug67647_mb") { return; }
    let out = run_case(r#"<?php

$src = __DIR__ . DIRECTORY_SEPARATOR . "67647.mov";

$f_base = "67647私はガラスを食べられます.mov";
$f = __DIR__ . DIRECTORY_SEPARATOR . $f_base;

/* Streams mb path support is tested a lot elsewhere. Copy the existing file
    therefore, avoid duplication in the repo. */
if (!copy($src, $f) || empty(glob($f))) {
    die("failed to copy '$src' to '$f'");
}

$fi = new finfo(FILEINFO_MIME_TYPE);
var_dump($fi->file($f));

echo '+++DONE+++
';
"#, &[], &[]);
    assert_eq!(out, r#"string(15) "video/quicktime"
+++DONE+++"#);
}

/// Replays php-src `bug67647.phpt`.
#[test]
fn test_php_src_fileinfo_bug67647() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_bug67647") { return; }
    let out = run_case(r#"<?php

$f = __DIR__ . DIRECTORY_SEPARATOR . "67647.mov";

$fi = new finfo(FILEINFO_MIME_TYPE);
var_dump($fi->file($f));
echo '+++DONE+++
';
"#, &[], &[]);
    assert_eq!(out, r#"string(15) "video/quicktime"
+++DONE+++"#);
}

/// Replays php-src `bug68398.phpt`.
#[test]
fn test_php_src_fileinfo_bug68398() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_bug68398") { return; }
    let out = run_case(r#"<?php

$f = new finfo(FILEINFO_MIME);
var_dump($f->file(__DIR__ . DIRECTORY_SEPARATOR . '68398.zip'));
echo '+++DONE+++
';
"#, &[], &[]);
    assert_eq!(out, r#"string(31) "application/zip; charset=binary"
+++DONE+++"#);
}

/// Replays php-src `bug68731.phpt`.
#[test]
fn test_php_src_fileinfo_bug68731() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_bug68731") { return; }
    let out = run_case(r#"<?php
    $buffer = file_get_contents(__DIR__ . '/68731.gif');
    $finfo = finfo_open(FILEINFO_MIME_TYPE);
    echo finfo_buffer($finfo, $buffer);
"#, &[], &[]);
    assert_eq!(out, r#"image/gif"#);
}

/// Replays php-src `bug68735.phpt`.
#[test]
fn test_php_src_fileinfo_bug68735() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_bug68735") { return; }
    let out = run_case(r#"<?php
    $test_file = __DIR__ . DIRECTORY_SEPARATOR . "bug68735.jpg";
    $f = new finfo;

    var_dump($f->file($test_file));

"#, &[], &[]);
    assert_format(&out, r#"string(%d) "JPEG image data, JFIF standard 1.01, resolution (DPI), density 180x52, segment length 16, comment: "%S"""#);
}

/// Replays php-src `bug68819_001.phpt`.
#[test]
fn test_php_src_fileinfo_bug68819_001() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_bug68819_001") { return; }
    let out = run_case(r#"<?php

$string = <<<HERE
----a-----'''---------a---------------a--------a-----a-----a---------a-----as-------a----a--a-------------a--as-----s---------------a---------a---a--s-a-----a-----------asy---------a-----a-----------a----s--------a-------------a-------a--------a----s------------a-----a----------------a----s-----------------\r\n-------------------a-------a-a-------a-----a----a----s----s--------a-----------------------a----a----s-------------a------------------s-------a----a---a------as---s-a--------------s-----a------a-y--a-------a-----a--a--------a----s--------a-------------a-------a--------a----s--------------a-----a----------a----------s--a----------s-----------------\r\n-------------------a-------a-a-------a-----a----a----s----s--------a----------a----------------------a----a----s-------------a----------------------------s-------a----a---a------as---s-a--------------s-----a------a-y--a-------a-----a--a--------a----s--------a-------------a-------a--------a----s--------------a-----a----------a----------s--a----------s-----------------\r\n------a-------a-a-------a-----a----a---a-----a-----------------------a----a---a-----a------------------s-------a----a---a-----a------as---s-a--------------s-----a------a-y--a-------a-----a--a--------a----s--------a-------------a-------a--------a----s--------------a-----a----------a----------s--a----------s------\r\n-------------------a-------a-a-------a-----a----a---a-------a------------------------a----a---a-----''--a-------------------s-------a----a---a------as---s-a--------------s-----a------a-y--a-------a-----a--a--------a----s--------a-------------a-------a--------a----s--------------a-----a----------a----------s--a----------s-----------------\r\n-------------------a-------a-a-------a-----a----a-------s-----a---a-------------------------a----a-------------a---a-------------------s-------a----a-------------a---a-----as-a--------------a-----a--s----s---------y------------a-----a-s---a-------''----a---s--a-''------''----s------------a-y----------------s------a-----y--a-s--a-s------s--a-s----------''----------------------------a---s--a----a---------a-s---a-s--------s--------a---------s--a-y-------------as----a----a-------------a------a---s--a-s------a--------a----s----y--as--a----a-s---------------a-----a--------------------------------------\r\n-------------------a-------a-a-------a-----a----a-----------s--------a-----------------------a----a--------------------a------------------s-------a----a---a------as---s-a--------------s-----a------a-y--a-------a-----a--a--------a----s--------a-------------a-------a--------a----s--------------a-----a----------a----------s--a----------s-----------------\r\n-------------------a-------a-a-------a-----a----a-----------s--------a----------a----------------------a----a--------------------a------------------------------s-------a----a---a------as---s-a--------------s-----a------a-y--a-------a-----a--a--------a----s--------a-------------a-------a--------a----s--------------a-----a----------a----------s--a----------s-----------------\r\n-------------------a-------a-a-------a-----a----a---a-----------------------a----a---a------------------s-------a----a---a------as---s-a--------------s-----a------a-y--a-------a-----a--a--------a----s--------a-------------a-------a--------a----s--------------a-----a----------a----------s--a----------s-----------------\r\n-------------------a-------a-a-------a-----a----a---a----------a----------------------a----a---a------------------------------s-------a----a---a------as---s-a--------------s-----a------a-y--a-------a-----a--a--------a----s--------a-------------a-------a--------a----s--------------a-----a----------a----------s--a----------s-----------------\r\n-----a-a-----------a-------a-a-------a-----a----a----a---s-----a-----------------------a----a----a---------a-----------------s-------a----a----a---------a------as---s-a--------------s-----a------a-y--a-------a-----a--a--------a----s--------a-------------a-------a--------a----s--------------a-----a----------a----------s--a----------s-----------------\r\n-------------------a-------a-a-------a-----a----a--------a----a-----------------------a----a----------a----a------------------s-------a----a---a------as---s-a--------------s-----a------a-y--a-------a-----a--a--------a----s--------a-------------a-------a--------a----s--------------a-----a----------a----------s--a----------s-----------------\r\n-----a-------------a-------a-a-------a-----a----a--------s-----a---a-------------------------a----a--------------a---a-------------------s-------------a---------------a----a---a---a-----as-a--------------a-----a--s----s---------y------------a-----a-s---a-------''----a---s--a-''------''----s------------a-y----------------s------a-----y--a-s--a-s------s--a-s----------''----------------------------a---s--a----a---------a-s---a-s--------s--------a---------s--a-y-------------as----a----a-------------a------a---s--a-s------a--------a----s----y--as--a----a-s---------------a-----a--------------------------------------\r\n-------------------a-------a-a-------a-----a----a----------------a-----------------------a----a----------------a------------------s-------a----a---a------as---s-a--------------s-----a------a-y--a-------a-----a--a--------a----s--------a-------------a-------a--------a----s--------------a-----a----------a----------s--a----------s-----------------\r\n-------------------a-------a-a-------a-----a----a----------------a----------a----------------------a----a----------------a-----------------------------s-------a----a---a------as---s-a--------------s-----a------a-y--a-------a-----a--a--------a----s--------a-------------a-------a--------a----s--------------a-----a----------a----------s--a----------s-----------------\r\n---a---------------a-------a-a-------a-----as------------------------a--a--s------------------a-s------------------------a-----s--a-----'''----------a-s---------------------------------------------a-----s--a-----------------a---------a---a--s-a-----a-----------asy---------a-----a-----------a----s----------------------a----s--a-------------a-------a--------a----s------------a-----a----------------a----s------------------\r\n-a-----------------a-------a-a-------a--y---------a------------------y---------a-----'''-------y------a-y--a-------------------------a---------a---a----------as-a---a--s-a-----a-----------asy---------a-----a-----------a----s--------a-------------a-------a--------a----s---------a-----a----------------a----s------------------\r\n-a-----------------a-------a-a-------a--y-------------a------------------y-------------a-----'''-------y----------a-y--a-------------------------a---------a---a----------as-a---a--s-a-----a-----------asy---------a-----a-----------a----s--------a-------------a-------a--------a----s---------a-----a----------------a----s------------------\r\n-------------------a-------a-a-------a--a----a-----a------------------a----a-----a-----'''----------a----s----a----a-------s---a------------------a-----------a--s-a-----a---------------------a------a----s-a-----a-------s-s-------a----s--------a-------------a-------a--------a----s---------a-----a----------------a----s------------------\r\n------aa-----------a-------a-a------------s-a--s---------a---a------------------------a------------a---a------------------s--------a------------a---a------as---s-a--------------s-----a------a-y--a-------a-----a--a--------a----s--------a-------------a-------a--------a----s--------------a-----a----------a----------s--a----------s-----------------\r\n-------------------a-------a-a------------------------s-----s--a----a-----------------------------------------s--a----a------------------s---------------------------------s--a----a------as---s-a--------------s-----a------a-y--a-------a-----a--a--------a----s--------a-------------a-------a--------a----s--------------a-----a----------a----------s--a----------s-----------------\r\n-------------------a-------a-a--------------s-a---a--------------------------a---a------------------s----------a---a------as---s-a--------------s-----a------a-y--a-------a-----a--a--------a----s--------a-------------a-------a--------a----s---------------a-----a----------a----------s--a----------s-----------------\r\nsay-------a------------s-----''------a----s--------a-------------a-\r\n
HERE;

$finfo = new finfo();
$type = $finfo->buffer($string);

var_dump($type);
"#, &[], &[]);
    assert_eq!(out, r#"string(66) "ASCII text, with very long lines (617), with CRLF line terminators""#);
}

/// Replays php-src `bug68819_002.phpt`.
#[test]
fn test_php_src_fileinfo_bug68819_002() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_bug68819_002") { return; }
    let out = run_case(r#"<?php

$string = '';

// These two in any order
$string .= "\r\n";
$string .= "''''";

// Total string length > 8192
$string .= str_repeat("a", 8184);

// Ending in this string
$string .= "say";

$finfo = new finfo();
$type = $finfo->buffer($string);
var_dump($type);

"#, &[], &[]);
    assert_eq!(out, r#"string(67) "ASCII text, with very long lines (8191), with CRLF line terminators""#);
}

/// Replays php-src `bug68996.phpt`.
#[test]
fn test_php_src_fileinfo_bug68996() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_bug68996") { return; }
    let out = run_case(r#"<?php
finfo_open(FILEINFO_MIME_TYPE, "\xfc\x63");
"#, &[(r#"html_errors"#, r#"1"#)], &[]);
    assert_format(&out, r#"<br />
<b>Warning</b>:  finfo_open(%s�c): Failed to open stream: No such file or directory in <b>%stest.php</b> on line <b>%d</b><br />
<br />
<b>Warning</b>:  finfo_open(%s�c): Failed to open stream: No such file or directory in <b>%stest.php</b> on line <b>%d</b><br />
<br />
<b>Warning</b>:  finfo_open(): Failed to load magic database at &quot;%s�c&quot; in <b>%s</b> on line <b>%d</b><br />"#);
}

/// Replays php-src `bug69107.phpt`.
#[test]
fn test_php_src_fileinfo_bug69107() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_bug69107") { return; }
    let out = run_case(r#"<?php
$finfo = new finfo(FILEINFO_MIME_TYPE);

var_dump($finfo->buffer("<?php\nclass A{}"));
var_dump($finfo->buffer("<?php class A{}"));
var_dump($finfo->buffer("<?php\tclass A{}"));
var_dump($finfo->buffer("<?php\n\rclass A{}"));
"#, &[], &[]);
    assert_eq!(out, r#"string(10) "text/x-php"
string(10) "text/x-php"
string(10) "text/x-php"
string(10) "text/x-php""#);
}

/// Replays php-src `bug69320.phpt`.
#[test]
fn test_php_src_fileinfo_bug69320() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_bug69320") { return; }
    let out = run_case(r#"<?php

$fname = __DIR__ . DIRECTORY_SEPARATOR . "bug69320.txt";
file_put_contents($fname, "foo");
var_dump(finfo_file(finfo_open(FILEINFO_MIME_TYPE), $fname));

"#, &[], &[]);
    assert_eq!(out, r#"string(10) "text/plain""#);
}

/// Replays php-src `bug71434.phpt`.
#[test]
fn test_php_src_fileinfo_bug71434() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_bug71434") { return; }
    let out = run_case(r#"<?php
$a='#!env python
# -*- coding:utf-8 -*-

from serial import Serial
from sys import exit
';
$finfo = new finfo(FILEINFO_MIME_TYPE);
echo $finfo->buffer($a) . "\n";
$finfo = new finfo();
echo $finfo->buffer($a) . "\n";
"#, &[], &[]);
    assert_eq!(out, r#"text/x-script.python
Python script, ASCII text executable"#);
}

/// Replays php-src `bug71527-mb.phpt`.
#[test]
fn test_php_src_fileinfo_bug71527_mb() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_bug71527_mb") { return; }
    let out = run_case(r#"<?php
    $finfo = finfo_open(FILEINFO_NONE, __DIR__ . DIRECTORY_SEPARATOR . "bug71527私はガラスを食べられます.magic");
    var_dump($finfo);
"#, &[], &[(r#"USE_ZEND_ALLOC"#, r#"0"#)]);
    assert_format(&out, r#"Warning: finfo_open(): Failed to load magic database at "%sbug71527私はガラスを食べられます.magic" in %stest.php on line %d
bool(false)"#);
}

/// Replays php-src `bug71527.phpt`.
#[test]
fn test_php_src_fileinfo_bug71527() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_bug71527") { return; }
    let out = run_case(r#"<?php
    $finfo = finfo_open(FILEINFO_NONE, __DIR__ . DIRECTORY_SEPARATOR . "bug71527.magic");
    var_dump($finfo);
"#, &[], &[(r#"USE_ZEND_ALLOC"#, r#"0"#)]);
    assert_format(&out, r#"Warning: finfo_open(): Failed to load magic database at "%sbug71527.magic" in %stest.php on line %d
bool(false)"#);
}

/// Replays php-src `bug74170.phpt`.
#[test]
fn test_php_src_fileinfo_bug74170() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_bug74170") { return; }
    let out = run_case(r#"<?php
if (setlocale(LC_CTYPE, 'ru_RU.koi8r') === false) { echo "SKIP-LOCALE\n"; exit; }
var_dump(setlocale(LC_CTYPE, 'ru_RU.koi8r'));
var_dump(nl_langinfo(CODESET));
var_dump(mime_content_type(__DIR__ . '/resources/test.ppt'));
var_dump(nl_langinfo(CODESET));
"#, &[], &[]);
    if out.trim_end() == "SKIP-LOCALE" { return; }
    assert_eq!(out, r#"string(11) "ru_RU.koi8r"
string(6) "KOI8-R"
string(29) "application/vnd.ms-powerpoint"
string(6) "KOI8-R""#);
}

/// Replays php-src `bug77961.phpt`.
#[test]
fn test_php_src_fileinfo_bug77961() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_bug77961") { return; }
    let out = run_case(r#"<?php
finfo_open(FILEINFO_NONE, __DIR__ . '/bug77961.magic');
"#, &[], &[]);
    assert_format(&out, r#"Warning: finfo_open(): Expected numeric type got `indirect' in %s on line %d

Warning: finfo_open(): Failed to load magic database at "%sbug77961.magic" in %s on line %d"#);
}

/// Replays php-src `bug79283.phpt`.
#[test]
fn test_php_src_fileinfo_bug79283() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_bug79283") { return; }
    let out = run_case(r#"<?php
$magic_file = __DIR__ . '/bug79283.db';
file_put_contents($magic_file, "
0	regex	\\0\\0\\0\\0	Test
");

$finfo = new finfo(FILEINFO_NONE, $magic_file);
var_dump($finfo->buffer("buffer\n"));
"#, &[], &[]);
    assert_eq!(out, r#"string(10) "ASCII text""#);
}

/// Replays php-src `bug79756.phpt`.
#[test]
fn test_php_src_fileinfo_bug79756() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_bug79756") { return; }
    let out = run_case(r#"<?php
$filename = __DIR__ . '/bug79756.xls';
$finfo = finfo_open(FILEINFO_MIME);
$mime = finfo_file($finfo, $filename);
echo $mime;
"#, &[], &[]);
    assert_eq!(out, r#"application/vnd.ms-excel; charset=binary"#);
}

/// Replays php-src `bug81723.phpt`.
#[test]
fn test_php_src_fileinfo_bug81723() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_bug81723") { return; }
    let out = run_case(r#"<?php
$data = hex2bin("00018a7570001097db97979897977d87979797000092001f0051000000000000000000ffff7fff00000000001e0000000000000000000000000c0000000000000000000000000000dc0000000100000000000000004f011900007f0000000000180039000000000000000000000000000000dc0000000100000000000000004f011900007f0000f500000000eeff0000000000000000010000fd00");

$f = finfo_open();
finfo_buffer($f, $data);
"#, &[], &[]);
    assert_eq!(out, r#""#);
}

/// Replays php-src `clone_serialize.phpt`.
#[test]
fn test_php_src_fileinfo_clone_serialize() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_clone_serialize") { return; }
    let out = run_case(r#"<?php

$finfo = new finfo;
var_dump($finfo->buffer("Test string"));
try {
    $finfo2 = clone $finfo;
    var_dump($finfo2->buffer("Test string"));
} catch (Error $e) {
    echo $e->getMessage(), "\n";
}
try {
    $finfo3 = unserialize(serialize($finfo));
    var_dump($finfo3->buffer("Test string"));
} catch (Exception $e) {
    echo $e->getMessage(), "\n";
}

"#, &[], &[]);
    assert_format(&out, r#"string(%d) "%s"
Trying to clone an uncloneable object of class finfo
Serialization of 'finfo' is not allowed"#);
}

/// Replays php-src `cve-2014-1943-mb.phpt`.
#[test]
fn test_php_src_fileinfo_cve_2014_1943_mb() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_cve_2014_1943_mb") { return; }
    let out = run_case(r#"<?php
$fd = __DIR__.'/cve-2014-1943私はガラスを食べられます.data';
$fm = __DIR__.'/cve-2014-1943私はガラスを食べられます.magic';

$a = "\105\122\000\000\000\000\000";
$b = str_repeat("\001", 250000);
$m =  "0           byte        x\n".
      ">(1.b)      indirect    x\n";

file_put_contents($fd, $a);
$fi = finfo_open(FILEINFO_NONE);
var_dump(finfo_file($fi, $fd));

file_put_contents($fd, $b);
file_put_contents($fm, $m);
$fi = finfo_open(FILEINFO_NONE, $fm);
var_dump(finfo_file($fi, $fd));
echo 'Done
';
"#, &[], &[]);
    assert_format(&out, r#"string(%d) "%s"
string(14) "SIMH tape data"
Done"#);
}

/// Replays php-src `cve-2014-1943.phpt`.
#[test]
fn test_php_src_fileinfo_cve_2014_1943() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_cve_2014_1943") { return; }
    let out = run_case(r#"<?php
$fd = __DIR__.'/cve-2014-1943.data';
$fm = __DIR__.'/cve-2014-1943.magic';

$a = "\105\122\000\000\000\000\000";
$b = str_repeat("\001", 250000);
$m =  "0           byte        x\n".
      ">(1.b)      indirect    x\n";

file_put_contents($fd, $a);
$fi = finfo_open(FILEINFO_NONE);
var_dump(finfo_file($fi, $fd));

file_put_contents($fd, $b);
file_put_contents($fm, $m);
$fi = finfo_open(FILEINFO_NONE, $fm);
var_dump(finfo_file($fi, $fd));
echo 'Done
';
"#, &[], &[]);
    assert_format(&out, r#"string(%d) "%s"
string(14) "SIMH tape data"
Done"#);
}

/// Replays php-src `cve-2014-3538-mb.phpt`.
#[test]
fn test_php_src_fileinfo_cve_2014_3538_mb() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_cve_2014_3538_mb") { return; }
    if std::env::var_os("SKIP_PERF_SENSITIVE").is_some() { return; }
    let out = run_case(r#"<?php
$fd = __DIR__.'/cve-2014-3538私はガラスを食べられます.data';

file_put_contents($fd,
  'try:' .
  str_repeat("\n", 1000000));

$fi = finfo_open(FILEINFO_NONE);
$t = microtime(true);
var_dump(finfo_file($fi, $fd));
$t = microtime(true) - $t;
if ($t < 3) {
    echo "Ok\n";
} else {
    printf("Failed, time=%.2f\n", $t);
}

echo 'Done
';
"#, &[], &[]);
    assert_format(&out, r#"string(%d) "%s"
Ok
Done"#);
}

/// Replays php-src `cve-2014-3538-nojit.phpt`.
#[test]
fn test_php_src_fileinfo_cve_2014_3538_nojit() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_cve_2014_3538_nojit") { return; }
    if std::env::var_os("SKIP_PERF_SENSITIVE").is_some() { return; }
    let out = run_case(r#"<?php
$fd = __DIR__.'/cve-2014-3538-nojit.data';

file_put_contents($fd,
  'try:' .
  str_repeat("\n", 1000000));

$fi = finfo_open(FILEINFO_NONE);
$t = microtime(true);
var_dump(finfo_file($fi, $fd));
$t = microtime(true) - $t;
if ($t < 2) {
    echo "Ok\n";
} else {
    printf("Failed, time=%.2f\n", $t);
}

echo 'Done
';
"#, &[(r#"pcre.jit"#, r#"0"#)], &[]);
    assert_format(&out, r#"string(%d) "%s"
Ok
Done"#);
}

/// Replays php-src `cve-2014-3538.phpt`.
#[test]
fn test_php_src_fileinfo_cve_2014_3538() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_cve_2014_3538") { return; }
    if std::env::var_os("SKIP_PERF_SENSITIVE").is_some() { return; }
    let out = run_case(r#"<?php
$fd = __DIR__.'/cve-2014-3538.data';

file_put_contents($fd,
  'try:' .
  str_repeat("\n", 1000000));

$fi = finfo_open(FILEINFO_NONE);
$t = microtime(true);
var_dump(finfo_file($fi, $fd));
$t = microtime(true) - $t;
if ($t < 2) {
    echo "Ok\n";
} else {
    printf("Failed, time=%.2f\n", $t);
}

echo 'Done
';
"#, &[], &[]);
    assert_format(&out, r#"string(%d) "%s"
Ok
Done"#);
}

/// Replays php-src `finfo_apple_flag.phpt`.
#[test]
fn test_php_src_fileinfo_finfo_apple_flag() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_finfo_apple_flag") { return; }
    let out = run_case(r#"<?php

$f = new finfo;
var_dump($f->file(__DIR__ . "/resources/test.jpg", FILEINFO_APPLE));
var_dump($f->file(__DIR__ . "/resources/test.gif", FILEINFO_APPLE));
var_dump($f->file(__DIR__ . "/resources/test.ppt", FILEINFO_APPLE));

"#, &[], &[]);
    assert_eq!(out, r#"string(8) "8BIMJPEG"
string(8) "8BIMGIFf"
string(8) "????PPT3""#);
}

/// Replays php-src `finfo_buffer_basic-mb.phpt`.
#[test]
fn test_php_src_fileinfo_finfo_buffer_basic_mb() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_finfo_buffer_basic_mb") { return; }
    let out = run_case(r#"<?php
$magicFile = __DIR__ . DIRECTORY_SEPARATOR . 'magic私はガラスを食べられます';

$options = array(
    FILEINFO_NONE,
    FILEINFO_MIME,
);

$buffers = array(
    "Regular string here",
    "\177ELF",
    "\000\000\0001\000\000\0000\000\000\0000\000\000\0002\000\000\0000\000\000\0000\000\000\0003",
    "\x55\x7A\x6E\x61",
    "id=ImageMagick\x0a\x0c\x0a:\x1a",
    "RIFFüîò^BAVI LISTv",
);

echo "*** Testing finfo_buffer() : basic functionality ***\n";

foreach( $options as $option ) {
    $finfo = finfo_open( $option, $magicFile );
    foreach( $buffers as $string ) {
        var_dump( finfo_buffer( $finfo, $string, $option ) );
    }
}

"#, &[], &[]);
    assert_eq!(out, r#"*** Testing finfo_buffer() : basic functionality ***
string(36) "ASCII text, with no line terminators"
string(3) "ELF"
string(22) "old ACE/gr binary file"
string(12) "xo65 object,"
string(15) "MIFF image data"
string(25) "RIFF (little-endian) data"
string(28) "text/plain; charset=us-ascii"
string(26) "text/plain; charset=ebcdic"
string(40) "application/octet-stream; charset=binary"
string(28) "text/plain; charset=us-ascii"
string(28) "image/x-miff; charset=binary"
string(25) "text/plain; charset=utf-8""#);
}

/// Replays php-src `finfo_buffer_basic.phpt`.
#[test]
fn test_php_src_fileinfo_finfo_buffer_basic() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_finfo_buffer_basic") { return; }
    let out = run_case(r#"<?php
$magicFile = __DIR__ . DIRECTORY_SEPARATOR . 'magic';

$options = array(
    FILEINFO_NONE,
    FILEINFO_MIME,
);

$buffers = array(
    "Regular string here",
    "\177ELF",
    "\000\000\0001\000\000\0000\000\000\0000\000\000\0002\000\000\0000\000\000\0000\000\000\0003",
    "\x55\x7A\x6E\x61",
    "id=ImageMagick\x0a\x0c\x0a:\x1a",
    "RIFFüîò^BAVI LISTv",
);

echo "*** Testing finfo_buffer() : basic functionality ***\n";

foreach( $options as $option ) {
    $finfo = finfo_open( $option, $magicFile );
    foreach( $buffers as $string ) {
        var_dump( finfo_buffer( $finfo, $string, $option ) );
    }
}

"#, &[], &[]);
    assert_eq!(out, r#"*** Testing finfo_buffer() : basic functionality ***
string(36) "ASCII text, with no line terminators"
string(3) "ELF"
string(22) "old ACE/gr binary file"
string(12) "xo65 object,"
string(15) "MIFF image data"
string(25) "RIFF (little-endian) data"
string(28) "text/plain; charset=us-ascii"
string(26) "text/plain; charset=ebcdic"
string(40) "application/octet-stream; charset=binary"
string(28) "text/plain; charset=us-ascii"
string(28) "image/x-miff; charset=binary"
string(25) "text/plain; charset=utf-8""#);
}

/// Replays php-src `finfo_buffer_deprecated_context_param.phpt`.
#[test]
fn test_php_src_fileinfo_finfo_buffer_deprecated_context_param() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_finfo_buffer_deprecated_context_param") { return; }
    let out = run_case(r#"<?php

$finfo = finfo_open();
$buffer = "Regular string here";

var_dump(finfo_buffer($finfo, $buffer, FILEINFO_NONE, null));
var_dump($finfo->buffer($buffer, FILEINFO_NONE, null));

"#, &[], &[]);
    assert_format(&out, r#"Deprecated: finfo_buffer(): The $context parameter has no effect for finfo_buffer() in %s on line %d
string(36) "ASCII text, with no line terminators"

Deprecated: finfo::buffer(): The $context parameter has no effect for finfo_buffer() in %s on line %d
string(36) "ASCII text, with no line terminators""#);
}

/// Replays php-src `finfo_buffer_variation1-mb.phpt`.
#[test]
fn test_php_src_fileinfo_finfo_buffer_variation1_mb() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_finfo_buffer_variation1_mb") { return; }
    let out = run_case(r#"<?php
$magicFile = __DIR__ . DIRECTORY_SEPARATOR . 'magic私はガラスを食べられます';

$options = array(
    FILEINFO_NONE,
    FILEINFO_MIME,
);

$buffers = array(
    "Regular string here",
    "\177ELF",
    "\000\000\0001\000\000\0000\000\000\0000\000\000\0002\000\000\0000\000\000\0000\000\000\0003",
    "\x55\x7A\x6E\x61",
    "id=ImageMagick\x0a\x0c\x0a:\x1a",
    "RIFFüîò^BAVI LISTv",
);

echo "*** Testing finfo_buffer() : variation functionality with oo interface ***\n";

foreach( $options as $option ) {
    $finfo = new finfo( $option, $magicFile );
    foreach( $buffers as $string ) {
        var_dump( $finfo->buffer( $string, $option ) );
    }
}

"#, &[], &[]);
    assert_eq!(out, r#"*** Testing finfo_buffer() : variation functionality with oo interface ***
string(36) "ASCII text, with no line terminators"
string(3) "ELF"
string(22) "old ACE/gr binary file"
string(12) "xo65 object,"
string(15) "MIFF image data"
string(25) "RIFF (little-endian) data"
string(28) "text/plain; charset=us-ascii"
string(26) "text/plain; charset=ebcdic"
string(40) "application/octet-stream; charset=binary"
string(28) "text/plain; charset=us-ascii"
string(28) "image/x-miff; charset=binary"
string(25) "text/plain; charset=utf-8""#);
}

/// Replays php-src `finfo_buffer_variation1.phpt`.
#[test]
fn test_php_src_fileinfo_finfo_buffer_variation1() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_finfo_buffer_variation1") { return; }
    let out = run_case(r#"<?php
$magicFile = __DIR__ . DIRECTORY_SEPARATOR . 'magic';

$options = array(
    FILEINFO_NONE,
    FILEINFO_MIME,
);

$buffers = array(
    "Regular string here",
    "\177ELF",
    "\000\000\0001\000\000\0000\000\000\0000\000\000\0002\000\000\0000\000\000\0000\000\000\0003",
    "\x55\x7A\x6E\x61",
    "id=ImageMagick\x0a\x0c\x0a:\x1a",
    "RIFFüîò^BAVI LISTv",
);

echo "*** Testing finfo_buffer() : variation functionality with oo interface ***\n";

foreach( $options as $option ) {
    $finfo = new finfo( $option, $magicFile );
    foreach( $buffers as $string ) {
        var_dump( $finfo->buffer( $string, $option ) );
    }
}

"#, &[], &[]);
    assert_eq!(out, r#"*** Testing finfo_buffer() : variation functionality with oo interface ***
string(36) "ASCII text, with no line terminators"
string(3) "ELF"
string(22) "old ACE/gr binary file"
string(12) "xo65 object,"
string(15) "MIFF image data"
string(25) "RIFF (little-endian) data"
string(28) "text/plain; charset=us-ascii"
string(26) "text/plain; charset=ebcdic"
string(40) "application/octet-stream; charset=binary"
string(28) "text/plain; charset=us-ascii"
string(28) "image/x-miff; charset=binary"
string(25) "text/plain; charset=utf-8""#);
}

/// Replays php-src `finfo_close_basic.phpt`.
#[test]
fn test_php_src_fileinfo_finfo_close_basic() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_finfo_close_basic") { return; }
    let out = run_case(r#"<?php
echo "*** Testing finfo_close() : basic functionality ***\n";

$magicFile = __DIR__ . DIRECTORY_SEPARATOR . 'magic';

$finfo = finfo_open( FILEINFO_MIME, $magicFile );
var_dump( $finfo );

// Calling finfo_close() with all possible arguments
var_dump( finfo_close($finfo) );

$finfo = new finfo( FILEINFO_MIME, $magicFile );
var_dump( $finfo );
unset( $finfo );

"#, &[], &[]);
    assert_format(&out, r#"*** Testing finfo_close() : basic functionality ***
object(finfo)#%d (0) {
}

Deprecated: Function finfo_close() is deprecated since 8.5, as finfo objects are freed automatically in %s on line %d
bool(true)
object(finfo)#%d (%d) {
}"#);
}

/// Replays php-src `finfo_close_error.phpt`.
#[test]
fn test_php_src_fileinfo_finfo_close_error() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_finfo_close_error") { return; }
    let out = run_case(r#"<?php
echo "*** Testing finfo_close() : error conditions ***\n";

echo "\n-- Testing finfo_close() function with wrong resource type --\n";
$fp = fopen( __FILE__, 'r' );
try {
    var_dump( finfo_close( $fp ) );
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}

"#, &[], &[]);
    assert_format(&out, r#"*** Testing finfo_close() : error conditions ***

-- Testing finfo_close() function with wrong resource type --

Deprecated: Function finfo_close() is deprecated since 8.5, as finfo objects are freed automatically in %s on line %d
finfo_close(): Argument #1 ($finfo) must be of type finfo, resource given"#);
}

/// Replays php-src `finfo_extension_flag.phpt`.
#[test]
fn test_php_src_fileinfo_finfo_extension_flag() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_finfo_extension_flag") { return; }
    let out = run_case(r#"<?php

$f = new finfo;
var_dump($f->file(__DIR__ . "/resources/test.jpg", FILEINFO_EXTENSION));

"#, &[], &[]);
    assert_eq!(out, r#"string(17) "jpeg/jpg/jpe/jfif""#);
}

/// Replays php-src `finfo_file_001.phpt`.
#[test]
fn test_php_src_fileinfo_finfo_file_001() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_finfo_file_001") { return; }
    let out = run_case(r#"<?php

$fp = finfo_open();
try {
    var_dump(finfo_file($fp, "\0"));
} catch (\ValueError $e) {
    echo $e->getMessage() . \PHP_EOL;
}
try {
    var_dump(finfo_file($fp, ''));
} catch (\ValueError $e) {
    echo $e->getMessage() . \PHP_EOL;
}
var_dump(finfo_file($fp, '.'));
var_dump(finfo_file($fp, '&'));

"#, &[], &[]);
    assert_format(&out, r#"finfo_file(): Argument #2 ($filename) must not contain any null bytes
finfo_file(): Argument #2 ($filename) must not be empty
string(9) "directory"

Warning: finfo_file(&): Failed to open stream: No such file or directory in %s on line %d
bool(false)"#);
}

/// Replays php-src `finfo_file_002.phpt`.
#[test]
fn test_php_src_fileinfo_finfo_file_002() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_finfo_file_002") { return; }
    let out = run_case(r#"<?php

$fp = finfo_open(FILEINFO_MIME_TYPE);
$results = array();

foreach (glob(__DIR__ . "/resources/*") as $filename) {
    if (is_file($filename)) {
        $results["$filename"] = finfo_file($fp, $filename);
    }
}
ksort($results);

var_dump($results);
"#, &[], &[]);
    assert_format(&out, r#"array(%d) {
  ["%s/resources/dir.zip"]=>
  string(15) "application/zip"
  ["%s/resources/test.awk"]=>
  string(10) "text/plain"
  ["%s/resources/test.bmp"]=>
  string(9) "image/bmp"
  ["%s/resources/test.gif"]=>
  string(9) "image/gif"
  ["%s/resources/test.jpg"]=>
  string(10) "image/jpeg"
  ["%s/test.json"]=>
  string(16) "application/json"
  ["%s/resources/test.mp3"]=>
  string(10) "audio/mpeg"
  ["%s/resources/test.pdf"]=>
  string(15) "application/pdf"
  ["%s/resources/test.png"]=>
  string(9) "image/png"
  ["%s/resources/test.ppt"]=>
  string(29) "application/vnd.ms-powerpoint"
  ["%s/resources/test.tga"]=>
  string(11) "image/x-tga"
  ["%s/resources/test.webm"]=>
  string(10) "video/webm"
  ["%s/resources/test.woff"]=>
  string(9) "font/woff"
  ["%s/resources/test.xz"]=>
  string(16) "application/x-xz"
}"#);
}

/// Replays php-src `finfo_file_basic.phpt`.
#[test]
fn test_php_src_fileinfo_finfo_file_basic() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_finfo_file_basic") { return; }
    let out = run_case(r#"<?php
$magicFile = __DIR__ . DIRECTORY_SEPARATOR . 'magic';
$finfo = finfo_open( FILEINFO_MIME );

echo "*** Testing finfo_file() : basic functionality ***\n";

// Calling finfo_file() with all possible arguments
var_dump( finfo_file( $finfo, __FILE__) );
var_dump( finfo_file( $finfo, __FILE__, FILEINFO_CONTINUE ) );
var_dump( finfo_file( $finfo, $magicFile ) );
try {
    var_dump( finfo_file( $finfo, $magicFile.chr(0).$magicFile) );
} catch (\ValueError $e) {
    echo $e->getMessage() . \PHP_EOL;
}

"#, &[], &[]);
    assert_eq!(out, r#"*** Testing finfo_file() : basic functionality ***
string(28) "text/x-php; charset=us-ascii"
string(22) "PHP script, ASCII text"
string(29) "text/x-file; charset=us-ascii"
finfo_file(): Argument #2 ($filename) must not contain any null bytes"#);
}

/// Replays php-src `finfo_file_regex.phpt`.
#[test]
fn test_php_src_fileinfo_finfo_file_regex() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_finfo_file_regex") { return; }
    let out = run_case(r#"<?php
/**
 * Works with the unix file command:
 * $ file -m magic resources/test.awk
 * resources/test.awk: awk script, ASCII text
 */
$magicFile = __DIR__ . DIRECTORY_SEPARATOR . 'magic';
$finfo = finfo_open( FILEINFO_MIME, $magicFile );

echo "*** Testing finfo_file() : regex rules ***\n";

// Calling finfo_file() with all possible arguments
$file = __DIR__ . '/resources/test.awk';
var_dump( finfo_file( $finfo, $file ) );
var_dump( finfo_file( $finfo, $file, FILEINFO_CONTINUE ) );

"#, &[], &[]);
    assert_format(&out, r#"*** Testing finfo_file() : regex rules ***
string(28) "text/plain; charset=us-ascii"
string(%d) "awk%sscript, ASCII text%A""#);
}

/// Replays php-src `finfo_file_stream_001.phpt`.
#[test]
fn test_php_src_fileinfo_finfo_file_stream_001() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_finfo_file_stream_001") { return; }
    if crate::support::zip_native::skip_without_zip_native("test_php_src_fileinfo_finfo_file_stream_001") { return; }
    let out = run_case(r##"<?php

$fp = finfo_open(FILEINFO_MIME_TYPE);
$results = array();

$zip = __DIR__ . "/resources/dir.zip";
$stream = "zip://" . __DIR__ . "/resources/dir.zip";
$dir = $stream . "#dir/";
$png = $stream . "#dir/test.png";

var_dump(
         finfo_file($fp, $zip),
         finfo_file($fp, $dir),
         finfo_file($fp, $png)
);
"##, &[], &[]);
    assert_eq!(out, r#"string(15) "application/zip"
string(9) "directory"
string(9) "image/png""#);
}

/// Replays php-src `finfo_open_001.phpt`.
#[test]
fn test_php_src_fileinfo_finfo_open_001() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_finfo_open_001") { return; }
    let out = run_case(r#"<?php
try {
    var_dump(finfo_open(FILEINFO_MIME, "\0"));
} catch (ValueError $e) {
    echo $e->getMessage(), "\n";
}

var_dump(finfo_open(FILEINFO_MIME, NULL));
var_dump(finfo_open(FILEINFO_MIME, ''));
var_dump(finfo_open(FILEINFO_MIME, 123));
var_dump(finfo_open(FILEINFO_MIME, 1.0));
var_dump(finfo_open(FILEINFO_MIME, '/foo/bar/inexistent'));

var_dump($obj = new finfo(FILEINFO_MIME, NULL));
var_dump($obj = new finfo(FILEINFO_MIME, ''));

try {
    var_dump($obj = new finfo(FILEINFO_MIME, 123));
} catch (\Exception $e) {
    echo $e->getMessage() . PHP_EOL;
}

try {
    var_dump($obj = new finfo(FILEINFO_MIME, 1.0));
} catch (\Exception $e) {
    echo $e->getMessage() . PHP_EOL;
}

try {
    var_dump($obj = new finfo(FILEINFO_MIME, '/foo/bar/inexistent'));
} catch (\Exception $e) {
    echo $e->getMessage() . PHP_EOL;
}
"#, &[], &[]);
    assert_format(&out, r#"finfo_open(): Argument #2 ($magic_database) must not contain any null bytes
object(finfo)#%d (0) {
}
object(finfo)#%d (0) {
}

Warning: finfo_open(%s123): Failed to open stream: No such file or directory in %s on line %d

Warning: finfo_open(%s123): Failed to open stream: No such file or directory in %s on line %d

Warning: finfo_open(): Failed to load magic database at "%s123" in %s on line %d
bool(false)

Warning: finfo_open(%s1): Failed to open stream: No such file or directory in %s on line %d

Warning: finfo_open(%s1): Failed to open stream: No such file or directory in %s on line %d

Warning: finfo_open(): Failed to load magic database at "%s1" in %s on line %d
bool(false)

Warning: finfo_open(%sinexistent): Failed to open stream: No such file or directory in %s on line %d

Warning: finfo_open(%sinexistent): Failed to open stream: No such file or directory in %s on line %d

Warning: finfo_open(): Failed to load magic database at "%sinexistent" in %s on line %d
bool(false)
object(finfo)#%d (%d) {
}
object(finfo)#%d (%d) {
}
finfo::__construct(%s123): Failed to open stream: No such file or directory
finfo::__construct(%s1): Failed to open stream: No such file or directory
finfo::__construct(%sinexistent): Failed to open stream: No such file or directory"#);
}

/// Replays php-src `finfo_open_002.phpt`.
#[test]
fn test_php_src_fileinfo_finfo_open_002() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_finfo_open_002") { return; }
    let out = run_case(r#"<?php

$x = new finfo;
$x->__construct();

echo "done!\n";

"#, &[], &[]);
    assert_eq!(out, r#"done!"#);
}

/// Replays php-src `finfo_open_003.phpt`.
#[test]
fn test_php_src_fileinfo_finfo_open_003() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_finfo_open_003") { return; }
    let out = run_case(r#"<?php
$buggyPath = str_repeat('a', PHP_MAXPATHLEN + 1);

var_dump(finfo_open(FILEINFO_MIME, $buggyPath));

try {
    $object = new finfo(FILEINFO_MIME, $buggyPath);
} catch (\Exception $ex) {
    echo "TEST:" . $ex->getMessage() . PHP_EOL;
}
"#, &[], &[]);
    assert_format(&out, r#"bool(false)
TEST:Constructor failed"#);
}

/// Replays php-src `finfo_open_004.phpt`.
#[test]
fn test_php_src_fileinfo_finfo_open_004() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_finfo_open_004") { return; }
    let out = run_case(r#"<?php
$buggyPath = str_repeat('a', PHP_MAXPATHLEN + 1);

var_dump(finfo_open(FILEINFO_MIME, $buggyPath));

try {
    $object = new finfo(FILEINFO_MIME, $buggyPath);
} catch (\Exception $ex) {
    echo "TEST:" . $ex->getMessage() . PHP_EOL;
}
"#, &[(r#"open_basedir"#, r#"'.'"#)], &[]);
    assert_format(&out, r#"Warning: finfo_open(): File name is longer than the maximum allowed path length on this platform (%d): %s in %s on line %d
bool(false)
TEST:finfo::__construct(): File name is longer than the maximum allowed path length on this platform (%d): %s"#);
}

/// Replays php-src `finfo_open_basic.phpt`.
#[test]
fn test_php_src_fileinfo_finfo_open_basic() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_finfo_open_basic") { return; }
    let out = run_case(r#"<?php
$magicFile = __DIR__ . DIRECTORY_SEPARATOR . 'magic';

echo "*** Testing finfo_open() : basic functionality ***\n";

// Calling finfo_open() with different options
var_dump( finfo_open( FILEINFO_MIME, $magicFile ) );
var_dump( finfo_open( FILEINFO_NONE, $magicFile ) );
var_dump( finfo_open( FILEINFO_SYMLINK, $magicFile ) );
//var_dump( finfo_open( FILEINFO_COMPRESS, $magicFile ) );
var_dump( finfo_open( FILEINFO_DEVICES, $magicFile ) );
var_dump( finfo_open( FILEINFO_CONTINUE, $magicFile ) );
var_dump( finfo_open( FILEINFO_PRESERVE_ATIME, $magicFile ) );
var_dump( finfo_open( FILEINFO_RAW, $magicFile ) );

// OO interface to finfo
var_dump( new finfo( FILEINFO_MIME, $magicFile ) );
var_dump( new finfo() );

"#, &[], &[]);
    assert_format(&out, r#"*** Testing finfo_open() : basic functionality ***
object(finfo)#%d (0) {
}
object(finfo)#%d (0) {
}
object(finfo)#%d (0) {
}
object(finfo)#%d (0) {
}
object(finfo)#%d (0) {
}
object(finfo)#%d (0) {
}
object(finfo)#%d (0) {
}
object(finfo)#%d (0) {
}
object(finfo)#%d (0) {
}"#);
}

/// Replays php-src `finfo_open_error.phpt`.
#[test]
fn test_php_src_fileinfo_finfo_open_error() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_finfo_open_error") { return; }
    let out = run_case(r#"<?php
$magicFile = __DIR__ . DIRECTORY_SEPARATOR . 'magic';

echo "*** Testing finfo_open() : error functionality ***\n";

var_dump( finfo_open( FILEINFO_MIME, 'foobarfile' ) );
var_dump( finfo_open( PHP_INT_MAX - 1, $magicFile ) );

try {
    var_dump( finfo_open( 'foobar' ) );
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}

try {
    var_dump( new finfo('foobar') );
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}

"#, &[], &[]);
    assert_format(&out, r#"*** Testing finfo_open() : error functionality ***

Warning: finfo_open(%sfoobarfile): Failed to open stream: No such file or directory in %stest.php on line %d

Warning: finfo_open(%sfoobarfile): Failed to open stream: No such file or directory in %stest.php on line %d

Warning: finfo_open(): Failed to load magic database at "%sfoobarfile" in %stest.php on line %d
bool(false)

Warning: finfo_open(): using regular magic file `%smagic' in %stest.php on line %d
object(finfo)#%d (0) {
}
finfo_open(): Argument #1 ($flags) must be of type int, string given
finfo::__construct(): Argument #1 ($flags) must be of type int, string given"#);
}

/// Replays php-src `finfo_open_variation1.phpt`.
#[test]
fn test_php_src_fileinfo_finfo_open_variation1() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_finfo_open_variation1") { return; }
    let out = run_case(r#"<?php
$magicFile = __DIR__ . DIRECTORY_SEPARATOR . 'magic';

echo "*** Testing finfo_open() : variations in opening ***\n";

// Calling finfo_open() with different options
var_dump( finfo_open( FILEINFO_MIME | FILEINFO_SYMLINK, $magicFile ) );
//var_dump( finfo_open( FILEINFO_COMPRESS | FILEINFO_PRESERVE_ATIME, $magicFile ) );
var_dump( finfo_open( FILEINFO_DEVICES | FILEINFO_RAW, $magicFile ) );

"#, &[], &[]);
    assert_format(&out, r#"*** Testing finfo_open() : variations in opening ***
object(finfo)#%d (0) {
}
object(finfo)#%d (0) {
}"#);
}

/// Replays php-src `finfo_phpinfo_basic.phpt`.
#[test]
fn test_php_src_fileinfo_finfo_phpinfo_basic() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_finfo_phpinfo_basic") { return; }
    let out = run_case_with_heap(r#"<?php
new finfo();

echo "*** Testing finfo extension : loading info phpinfo() ***\n";

ob_start();
echo phpinfo(8);
$output = ob_get_clean();

var_dump(str_contains($output, "fileinfo support => enabled") ? 1 : 0);

"#, &[], &[], 16_777_216);
    assert_eq!(out, r#"*** Testing finfo extension : loading info phpinfo() ***
int(1)"#);
}

/// Replays php-src `finfo_set_flags_basic-mb.phpt`.
#[test]
fn test_php_src_fileinfo_finfo_set_flags_basic_mb() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_finfo_set_flags_basic_mb") { return; }
    let out = run_case(r#"<?php
$magicFile = __DIR__ . DIRECTORY_SEPARATOR . 'magic私はガラスを食べられます';
$finfo = finfo_open( FILEINFO_MIME, $magicFile );

echo "*** Testing finfo_set_flags() : basic functionality ***\n";

var_dump( finfo_set_flags( $finfo, FILEINFO_NONE ) );
var_dump( finfo_set_flags( $finfo, FILEINFO_SYMLINK ) );

// OO way
$finfo = new finfo( FILEINFO_NONE, $magicFile );
var_dump( $finfo->set_flags( FILEINFO_MIME ) );

"#, &[], &[]);
    assert_eq!(out, r#"*** Testing finfo_set_flags() : basic functionality ***
bool(true)
bool(true)
bool(true)"#);
}

/// Replays php-src `finfo_set_flags_basic.phpt`.
#[test]
fn test_php_src_fileinfo_finfo_set_flags_basic() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_finfo_set_flags_basic") { return; }
    let out = run_case(r#"<?php
$magicFile = __DIR__ . DIRECTORY_SEPARATOR . 'magic';
$finfo = finfo_open( FILEINFO_MIME, $magicFile );

echo "*** Testing finfo_set_flags() : basic functionality ***\n";

var_dump( finfo_set_flags( $finfo, FILEINFO_NONE ) );
var_dump( finfo_set_flags( $finfo, FILEINFO_SYMLINK ) );

// OO way
$finfo = new finfo( FILEINFO_NONE, $magicFile );
var_dump( $finfo->set_flags( FILEINFO_MIME ) );

"#, &[], &[]);
    assert_eq!(out, r#"*** Testing finfo_set_flags() : basic functionality ***
bool(true)
bool(true)
bool(true)"#);
}

/// Replays php-src `finfo_uninitialized.phpt`.
#[test]
fn test_php_src_fileinfo_finfo_uninitialized() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_finfo_uninitialized") { return; }
    let out = run_case(r#"<?php

$finfo = (new ReflectionClass('finfo'))->newInstanceWithoutConstructor();

try {
	var_dump(finfo_set_flags($finfo, FILEINFO_NONE));
} catch (Error $e) {
	echo $e::class, ": ", $e->getMessage(), PHP_EOL;
}

try {
	var_dump($finfo->set_flags(FILEINFO_NONE));
} catch (Error $e) {
	echo $e::class, ": ", $e->getMessage(), PHP_EOL;
}

try {
	var_dump(finfo_file($finfo, __FILE__));
} catch (Error $e) {
	echo $e::class, ": ", $e->getMessage(), PHP_EOL;
}

try {
	var_dump($finfo->file(__FILE__));
} catch (Error $e) {
	echo $e::class, ": ", $e->getMessage(), PHP_EOL;
}

try {
	var_dump(finfo_buffer($finfo, file_get_contents(__FILE__)));
} catch (Error $e) {
	echo $e::class, ": ", $e->getMessage(), PHP_EOL;
}

try {
	var_dump($finfo->file(file_get_contents(__FILE__)));
} catch (Error $e) {
	echo $e::class, ": ", $e->getMessage(), PHP_EOL;
}

"#, &[], &[]);
    assert_eq!(out, r#"Error: Invalid finfo object
Error: Invalid finfo object
Error: Invalid finfo object
Error: Invalid finfo object
Error: Invalid finfo object
Error: Invalid finfo object"#);
}

/// Replays php-src `finfo_upstream.phpt`.
#[test]
fn test_php_src_fileinfo_finfo_upstream() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_finfo_upstream") { return; }
    let out = run_case(r#"<?php

$lst = glob(__DIR__ . DIRECTORY_SEPARATOR . "upstream/*.testfile");

foreach($lst as $p) {
	$mp = dirname($p) . DIRECTORY_SEPARATOR . basename($p, ".testfile") . ".magic";
	$tp = dirname($p) . DIRECTORY_SEPARATOR . basename($p, ".testfile") . ".result";
	$finfo = finfo_open(FILEINFO_NONE, file_exists($mp) ? $mp : NULL);
	$i = finfo_file( $finfo, $p);
	$exp = trim(file_get_contents($tp));
	if ($i !== $exp) {
		echo "'$p' failed\nexp: '$exp'\ngot: '$i'\n";
	}
}

echo "==DONE==";
"#, &[], &[(r#"TZ"#, r#"UTC"#)]);
    assert_eq!(out, r#"==DONE=="#);
}

/// Replays php-src `gh13344.phpt`.
#[test]
fn test_php_src_fileinfo_gh13344() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_gh13344") { return; }
    let out = run_case(r#"<?php
$data = pack('H*','fffe000000099999');
$mime_type = (new finfo(FILEINFO_MIME))->buffer($data);
echo $mime_type;
"#, &[], &[]);
    assert_eq!(out, r#"application/octet-stream; charset=utf-32le"#);
}

/// Replays php-src `gh17039.phpt`.
#[test]
fn test_php_src_fileinfo_gh17039() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_gh17039") { return; }
    let out = run_case(r#"<?php

class Foo
{
    public function bar()
    {
        $this->baz(function () {});
    }
}

echo mime_content_type(__FILE__);

"#, &[], &[]);
    assert_eq!(out, r#"text/x-php"#);
}

/// Replays php-src `gh18267.phpt`.
#[test]
fn test_php_src_fileinfo_gh18267() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_gh18267") { return; }
    let out = run_case(r#"<?php
$cls = new finfo();
try {
    $cls->file("test",FILEINFO_NONE, STDERR);
} catch (\TypeError $e) {
    echo $e->getMessage();
}
"#, &[], &[]);
    assert_eq!(out, r#"finfo::file(): supplied resource is not a valid Stream-Context resource"#);
}

/// Replays php-src `mime_content_type_001.phpt`.
#[test]
fn test_php_src_fileinfo_mime_content_type_001() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_mime_content_type_001") { return; }
    let out = run_case(r#"<?php

try {
    mime_content_type(1);
} catch (\TypeError $e) {
    echo $e->getMessage() . \PHP_EOL;
}
try {
    mime_content_type(NULL);
} catch (\TypeError $e) {
    echo $e->getMessage() . \PHP_EOL;
}
try {
    mime_content_type(new stdclass);
} catch (\TypeError $e) {
    echo $e->getMessage() . \PHP_EOL;
}
try {
    mime_content_type(array());
} catch (\TypeError $e) {
    echo $e->getMessage() . \PHP_EOL;
}

mime_content_type('foo/inexistent');

try {
    mime_content_type('');
} catch (\ValueError $e) {
    echo $e->getMessage() . \PHP_EOL;
}
try {
    mime_content_type("\0");
} catch (\TypeError $e) {
    echo $e->getMessage() . \PHP_EOL;
}

"#, &[], &[]);
    assert_format(&out, r#"mime_content_type(): Argument #1 ($filename) must be of type resource|string, int given
mime_content_type(): Argument #1 ($filename) must be of type resource|string, null given
mime_content_type(): Argument #1 ($filename) must be of type resource|string, stdClass given
mime_content_type(): Argument #1 ($filename) must be of type resource|string, array given

Warning: mime_content_type(foo/inexistent): Failed to open stream: No such file or directory in %s on line %d
mime_content_type(): Argument #1 ($filename) must not be empty
mime_content_type(): Argument #1 ($filename) must not contain any null bytes"#);
}

/// Replays php-src `mime_content_type_002.phpt`.
#[test]
fn test_php_src_fileinfo_mime_content_type_002() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_mime_content_type_002") { return; }
    let out = run_case(r#"<?php

var_dump(mime_content_type(__FILE__));
var_dump(mime_content_type(fopen(__FILE__, 'r')));
var_dump(mime_content_type('.'));
var_dump(mime_content_type('./..'));

"#, &[], &[]);
    assert_format(&out, r#"string(%d) "%s"
string(%d) "%s"
string(9) "directory"
string(9) "directory""#);
}

/// Replays php-src `precedural_finfo_in_method.phpt`.
#[test]
fn test_php_src_fileinfo_precedural_finfo_in_method() {
    if crate::support::fileinfo_native::skip("test_php_src_fileinfo_precedural_finfo_in_method") { return; }
    let out = run_case(r#"<?php

class Test {
    public function method() {
        $finfo = finfo_open(FILEINFO_MIME);
        var_dump(finfo_file($finfo, __FILE__));
    }
}

$test = new Test;
$test->method();

"#, &[], &[]);
    assert_eq!(out, r#"string(28) "text/x-php; charset=us-ascii""#);
}
