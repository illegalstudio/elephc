//! Purpose:
//! Rust tests ported from the PHP 8.5.13 `ext/zip` PHPT corpus.
//!
//! Called from:
//! - `cargo test` through `tests/codegen/zip_php_src.rs`.
//!
//! Key details:
//! - This module is the source of truth for the ported corpus; the upstream
//!   php-src 8.5.13 provenance and compatibility edits live in
//!   `tests/php_src/zip/README.md`.
//! - Each test carries its PHP source and assertion inline. No `.phpt` file is
//!   committed or parsed at run time.
use super::{assert_format, run_case};
use crate::support::zip_native::skip_without_zip_native;

/// Replays php-src `001.phpt`.
#[test]
fn test_php_src_zip_001() {
    if skip_without_zip_native("test_php_src_zip_001") { return; }
    let out = run_case(r#"<?php
echo "zip extension is available";
"#, &[], &[]);
    assert_eq!(out, r#"zip extension is available"#);
}
/// Replays php-src `addGlob_default_options.phpt`.
#[test]
fn test_php_src_zip_addGlob_default_options() {
    if skip_without_zip_native("test_php_src_zip_addGlob_default_options") { return; }
    let out = run_case(r#"<?php
$dir = __DIR__ . '/addglob_default_options_dir';
@mkdir($dir);
$src = $dir . '/data.txt';
file_put_contents($src, str_repeat('The quick brown fox. ', 3000));
$archive = $dir . '/test.zip';

function stat_first(string $archive): array
{
    $zip = new ZipArchive();
    $zip->open($archive);
    $sb = $zip->statIndex(0);
    $zip->close();

    return $sb;
}

function add_glob(string $archive, string $pattern, mixed $options): bool
{
    $zip = new ZipArchive();
    $zip->open($archive, ZipArchive::CREATE | ZipArchive::OVERWRITE);
    $added = $options === null
        ? $zip->addGlob($pattern)
        : $zip->addGlob($pattern, 0, $options);
    $zip->close();

    return is_array($added);
}

/* comp_method defaults to "leave it to libzip", i.e. deflate, not CM_STORE. */
foreach (['no options' => null, 'empty options' => []] as $label => $options) {
    echo "-- $label --", PHP_EOL;
    @unlink($archive);
    var_dump(add_glob($archive, $dir . '/*.txt', $options));
    $sb = stat_first($archive);
    var_dump($sb['comp_method'] === ZipArchive::CM_DEFLATE);
    var_dump($sb['comp_size'] < $sb['size']);
}

/* flags defaults to FL_OVERWRITE, so an existing entry is replaced. */
echo '-- overwrites an existing entry --', PHP_EOL;
@unlink($archive);
$zip = new ZipArchive();
$zip->open($archive, ZipArchive::CREATE | ZipArchive::OVERWRITE);
$zip->addFromString($src, 'placeholder');
var_dump(is_array($zip->addGlob($dir . '/*.txt')));
$zip->close();

$zip = new ZipArchive();
$zip->open($archive);
var_dump($zip->numFiles);
var_dump($zip->getFromName($src) === file_get_contents($src));
$zip->close();
"#, &[], &[]);
    assert_eq!(out, r#"-- no options --
bool(true)
bool(true)
bool(true)
-- empty options --
bool(true)
bool(true)
bool(true)
-- overwrites an existing entry --
bool(true)
int(1)
bool(true)"#);
}
/// Replays php-src `addGlob_empty_options.phpt`.
#[test]
fn test_php_src_zip_addGlob_empty_options() {
    if skip_without_zip_native("test_php_src_zip_addGlob_empty_options") { return; }
    let out = run_case(r#"<?php

touch($file = __DIR__ . '/addglob_empty_options.zip');

$zip = new ZipArchive();
$zip->open($file, ZipArchive::CREATE | ZipArchive::OVERWRITE);
$zip->addGlob(__FILE__, 0, []);
var_dump($zip->statIndex(0)['name'] === __FILE__);
$zip->close();

"#, &[], &[]);
    assert_eq!(out, r#"bool(true)"#);
}
/// Replays php-src `addGlob_too_long_add_path_option.phpt`.
#[test]
fn test_php_src_zip_addGlob_too_long_add_path_option() {
    if skip_without_zip_native("test_php_src_zip_addGlob_too_long_add_path_option") { return; }
    let out = run_case(r#"<?php

touch($file = __DIR__ . '/addglob_too_long_add_path.zip');

$zip = new ZipArchive();
$zip->open($file, ZipArchive::CREATE | ZipArchive::OVERWRITE);
$zip->addGlob(__FILE__, 0, ['add_path' => str_repeat('A', PHP_MAXPATHLEN - 2)]);
$zip->close();

"#, &[], &[]);
    assert_format(&out, r#"Warning: ZipArchive::addGlob(): Entry name too long (max: %d, %d given) in %s on line %d"#);
}
/// Replays php-src `addPattern_default_options.phpt`.
#[test]
fn test_php_src_zip_addPattern_default_options() {
    if skip_without_zip_native("test_php_src_zip_addPattern_default_options") { return; }
    let out = run_case(r#"<?php
$dir = __DIR__ . DIRECTORY_SEPARATOR . 'addpattern_default_options_dir';
@mkdir($dir);
$src = $dir . DIRECTORY_SEPARATOR . 'data.txt';
file_put_contents($src, str_repeat('The quick brown fox. ', 3000));
$archive = $dir . DIRECTORY_SEPARATOR . 'test.zip';

function stat_first(string $archive): array
{
    $zip = new ZipArchive();
    $zip->open($archive);
    $sb = $zip->statIndex(0);
    $zip->close();

    return $sb;
}

function add_pattern(string $archive, string $pattern, string $path, mixed $options): bool
{
    $zip = new ZipArchive();
    $zip->open($archive, ZipArchive::CREATE | ZipArchive::OVERWRITE);
    $added = $options === null
        ? $zip->addPattern($pattern, $path)
        : $zip->addPattern($pattern, $path, $options);
    $zip->close();

    return is_array($added);
}

/* comp_method defaults to "leave it to libzip", i.e. deflate, not CM_STORE. */
foreach (['no options' => null, 'empty options' => []] as $label => $options) {
    echo "-- $label --", PHP_EOL;
    @unlink($archive);
    var_dump(add_pattern($archive, '/^data\.txt$/', $dir, $options));
    $sb = stat_first($archive);
    var_dump($sb['comp_method'] === ZipArchive::CM_DEFLATE);
    var_dump($sb['comp_size'] < $sb['size']);
}

/* flags defaults to FL_OVERWRITE, so an existing entry is replaced. */
echo '-- overwrites an existing entry --', PHP_EOL;
@unlink($archive);
$zip = new ZipArchive();
$zip->open($archive, ZipArchive::CREATE | ZipArchive::OVERWRITE);
$zip->addFromString($src, 'placeholder');
var_dump(is_array($zip->addPattern('/^data\.txt$/', $dir)));
$zip->close();

$zip = new ZipArchive();
$zip->open($archive);
var_dump($zip->numFiles);
var_dump($zip->getFromIndex(0) === file_get_contents($src));
$zip->close();
"#, &[], &[]);
    assert_eq!(out, r#"-- no options --
bool(true)
bool(true)
bool(true)
-- empty options --
bool(true)
bool(true)
bool(true)
-- overwrites an existing entry --
bool(true)
int(1)
bool(true)"#);
}
/// Replays php-src `bug11216.phpt`.
#[test]
fn test_php_src_zip_bug11216() {
    if skip_without_zip_native("test_php_src_zip_bug11216") { return; }
    let out = run_case(r#"<?php
$archive = new ZipArchive();
$archive->open('__test.zip', ZIPARCHIVE::CREATE);
var_dump($archive->addEmptyDir('test'));
print_r($archive);
var_dump($archive->addEmptyDir('test'));
$archive->close();
unlink('__test.zip');
"#, &[], &[]);
    assert_format(&out, r#"bool(true)
ZipArchive Object
(
    [lastId] => 0
    [status] => 0
    [statusSys] => 0
    [numFiles] => 1
    [filename] => %s
    [comment] => 
)
bool(false)"#);
}
/// Replays php-src `bug14962.phpt`.
#[test]
fn test_php_src_zip_bug14962() {
    if skip_without_zip_native("test_php_src_zip_bug14962") { return; }
    let out = run_case(r#"<?php

$dir = __DIR__;
$file = '__tmp14962.txt';
$fullpath = $dir . '/' . $file;
$za = new ZipArchive;
$za->open($dir . '/__14962.zip', ZIPARCHIVE::CREATE);
$za->addFromString($file, '1234');
$za->close();

if (!is_file($dir . "/__14962.zip")) {
    exit(1);
}
$za = new ZipArchive;
$za->open($dir . '/__14962.zip');
$za->extractTo($dir, NULL);
$za->close();

if (is_file($fullpath)) {
    unlink($fullpath);
    echo "Ok";
}
unlink($dir . '/' . '__14962.zip');
"#, &[], &[]);
    assert_eq!(out, r#"Ok"#);
}
/// Replays php-src `bug38943_2.phpt`.
#[test]
fn test_php_src_zip_bug38943_2() {
    if skip_without_zip_native("test_php_src_zip_bug38943_2") { return; }
    let out = run_case(r#"<?php
include 'bug38943.inc';
"#, &[], &[]);
    assert_format(&out, r#"array(1) {
  [0]=>
  int(1)
}
object(myZip)#1 (%d) {
  ["lastId"]=>
  int(-1)
  ["status"]=>
  int(0)
  ["statusSys"]=>
  int(0)
  ["numFiles"]=>
  int(0)
  ["filename"]=>
  string(0) ""
  ["comment"]=>
  string(0) ""
  ["test"]=>
  int(0)
  ["testp"]=>
  string(6) "foobar"
  ["testarray"]=>
  array(1) {
    [0]=>
    int(1)
  }
}"#);
}
/// Replays php-src `bug38944.phpt`.
#[test]
fn test_php_src_zip_bug38944() {
    if skip_without_zip_native("test_php_src_zip_bug38944") { return; }
    let out = run_case(r#"<?php

$arc_name = __DIR__."/bug38944.zip";
$foo = new ZipArchive;
$foo->open($arc_name, ZIPARCHIVE::CREATE);

var_dump($foo->status);
var_dump($foo->statusSys);
var_dump($foo->numFiles);
var_dump($foo->filename);
var_dump($foo->comment);

var_dump($foo);

echo "Done\n";
"#, &[], &[]);
    assert_format(&out, r#"int(0)
int(0)
int(0)
string(%d) "%s"
string(0) ""
object(ZipArchive)#%d (6) {
  ["lastId"]=>
  int(-1)
  ["status"]=>
  int(0)
  ["statusSys"]=>
  int(0)
  ["numFiles"]=>
  int(0)
  ["filename"]=>
  string(%d) "%s"
  ["comment"]=>
  string(0) ""
}
Done"#);
}
/// Replays php-src `bug40228-mb.phpt`.
#[test]
fn test_php_src_zip_bug40228_mb() {
    if skip_without_zip_native("test_php_src_zip_bug40228_mb") { return; }
    let out = run_case(r#"<?php
$dest = __DIR__ . "/bug40228-mb";
$arc_name = __DIR__ . "/bug40228私はガラスを食べられます.zip";
$zip = new ZipArchive;
$zip->open($arc_name, ZIPARCHIVE::CREATE);
$zip->extractTo($dest);
if (is_dir($dest . '/test/empty')) {
    echo "Ok\n";
    rmdir($dest . '/test/empty');
    rmdir($dest . '/test');
    rmdir($dest);
} else {
    echo "Failed.\n";
}
echo "Done\n";
"#, &[], &[]);
    assert_eq!(out, r#"Ok
Done"#);
}
/// Replays php-src `bug40228.phpt`.
#[test]
fn test_php_src_zip_bug40228() {
    if skip_without_zip_native("test_php_src_zip_bug40228") { return; }
    let out = run_case(r#"<?php
$dest = __DIR__ . "/bug40228";
$arc_name = __DIR__ . "/bug40228.zip";
$zip = new ZipArchive;
$zip->open($arc_name, ZIPARCHIVE::CREATE);
$zip->extractTo($dest);
if (is_dir($dest . '/test/empty')) {
    echo "Ok\n";
    rmdir($dest . '/test/empty');
    rmdir($dest . '/test');
    rmdir($dest);
} else {
    echo "Failed.\n";
}
echo "Done\n";
"#, &[], &[]);
    assert_eq!(out, r#"Ok
Done"#);
}
/// Replays php-src `bug47667.phpt`.
#[test]
fn test_php_src_zip_bug47667() {
    if skip_without_zip_native("test_php_src_zip_bug47667") { return; }
    let out = run_case(r#"<?php
$thisdir = __DIR__;
$filename = $thisdir . "/bug47667.zip";

$zip = new ZipArchive();
if ($zip->open($filename, ZipArchive::CREATE) !== true) {
    exit(1);
} else {
    $zip->addFromString('foo.txt', 'foo bar foobar');
    $zip->close();
}

for ($i = 0; $i < 10; $i++) {
    $zip = new ZipArchive();
    if ($zip->open($filename, ZipArchive::OVERWRITE) !== true) {
        exit(1);
    }
    $zip->addFromString("foo_{$i}.txt", 'foo bar foobar');
    $zip->close();
}

$zip = new ZipArchive();
if ($zip->open($filename, ZipArchive::CREATE) !== true) {
    exit(1);
}

echo "files: " , $zip->numFiles;
$zip->close();

unlink($filename);
"#, &[], &[]);
    assert_eq!(out, r#"files: 1"#);
}
/// Replays php-src `bug49072.phpt`.
#[test]
fn test_php_src_zip_bug49072() {
    if skip_without_zip_native("test_php_src_zip_bug49072") { return; }
    let out = run_case(r#"<?php
$f = __DIR__  . '/bug49072.zip';
$o = new ZipArchive();
if (! $o->open($f, ZipArchive::CHECKCONS)) {
    exit(1);
}
$r = $o->getStream('file1'); if (!is_resource($r)) { exit(1); } // this file has a wrong crc
if (!$r)exit(1);
$s = '';
while (! feof($r)) {
    $s .= fread($r,1024);
}
"#, &[], &[]);
    assert_format(&out, r#"Warning: fread(): Zip stream error: CRC error in %s on line %d"#);
}
/// Replays php-src `bug50678.phpt`.
#[test]
fn test_php_src_zip_bug50678() {
    if skip_without_zip_native("test_php_src_zip_bug50678") { return; }
    let out = run_case(r#"<?php
$filename = __DIR__ . '/test.zip';
$dirname = __DIR__ . '/bug50678';

@mkdir($dirname);

$zip = new ZipArchive();
$zip->open($filename);
$zip->extractTo($dirname);
$zip->close();

var_dump(date('Ym', filemtime($dirname . '/entry1.txt')));
echo 'Done
';"#, &[(r#"date.timezone"#, r#"UTC"#)], &[]);
    assert_eq!(out, r#"string(6) "200607"
Done"#);
}
/// Replays php-src `bug51353.phpt`.
#[ignore = "upstream SKIPIF: 100,000-entry stress test"]
#[test]
fn test_php_src_zip_bug51353() {
    if skip_without_zip_native("test_php_src_zip_bug51353") { return; }
    let out = run_case(r#"<?php
/* This test might get very long depending on the mashine it's running on. Therefore
adding an explicit skip, remove it to run this test. */

$base_path = __DIR__;

/* Either we ship a file with 100000 entries which would be >12M big,
    or create it dynamically. */
$zip = new ZipArchive;
$r = $zip->open("$base_path/51353.zip", ZIPARCHIVE::CREATE | ZIPARCHIVE::OVERWRITE);
if ($r) {
    for ($i = 0; $i < 100000; $i++) {
        $zip->addFromString("$i.txt", '1');
    }
    $zip->close();
} else {
    exit(1);
}

$zip = new ZipArchive;
$r = $zip->open("$base_path/51353.zip");
if ($r) {
    $zip->extractTo("$base_path/51353_unpack");
    $zip->close();

    $a = glob("$base_path/51353_unpack/*.txt");
    echo count($a) . "\n";
} else {
    exit(1);
}

echo "OK";
"#, &[], &[]);
    assert_eq!(out, r#"100000
OK"#);
}
/// Replays php-src `bug53579.phpt`.
#[test]
fn test_php_src_zip_bug53579() {
    if skip_without_zip_native("test_php_src_zip_bug53579") { return; }
    let out = run_case(r#"<?php
$dirname = __DIR__ . '/';
$file = $dirname . 'test_with_comment.zip';
include __DIR__ . '/utils.inc';
$zip = new ZipArchive;
if (!$zip->open($file)) {
    exit(1);
}
$fp = $zip->getStream('foo'); if (!is_resource($fp)) { exit(1); }

var_dump($fp);
if(!$fp) exit(1);
$contents = stream_get_contents($fp);

fclose($fp);
$zip->close();
var_dump($contents);


$fp = fopen('zip://' . __DIR__ . '/test_with_comment.zip#foo', 'rb'); if (!is_resource($fp)) { exit(1); }
if (!$fp) {
  exit(1);
}
$contents = stream_get_contents($fp);
var_dump($contents);
fclose($fp);

"#, &[], &[]);
    assert_format(&out, r#"resource(%d) of type (stream)
string(5) "foo

"
string(5) "foo

""#);
}
/// Replays php-src `bug53603.phpt`.
#[test]
fn test_php_src_zip_bug53603() {
    if skip_without_zip_native("test_php_src_zip_bug53603") { return; }
    let out = run_case(r#"<?php

class TestStream {
    public $context;
    function url_stat($path, $flags) {
        if (!($flags & STREAM_URL_STAT_QUIET))
            trigger_error("not quiet");
        return array();
    }
}

stream_wrapper_register("teststream", "TestStream");

$dirname = __DIR__ . '/';
$file = $dirname . 'test_with_comment.zip';
$zip = new ZipArchive;
if ($zip->open($file) !== TRUE) {
    echo "open failed.\n";
    exit(1);
}

$a = $zip->extractTo('teststream://test');
var_dump($a);
"#, &[], &[]);
    assert_format(&out, r#"Warning: ZipArchive::extractTo(teststream://test/foo): Failed to open stream: "TestStream::stream_open" is not implemented in %s on line %d
bool(false)"#);
}
/// Replays php-src `bug53854.phpt`.
#[test]
fn test_php_src_zip_bug53854() {
    if skip_without_zip_native("test_php_src_zip_bug53854") { return; }
    let out = run_case(r#"<?php

var_dump(ZipArchive::CM_DEFAULT);
var_dump(ZipArchive::CM_STORE);
var_dump(ZipArchive::CM_SHRINK);
var_dump(ZipArchive::CM_REDUCE_1);
var_dump(ZipArchive::CM_REDUCE_2);
var_dump(ZipArchive::CM_REDUCE_3);
var_dump(ZipArchive::CM_REDUCE_4);
var_dump(ZipArchive::CM_IMPLODE);
var_dump(ZipArchive::CM_DEFLATE);
var_dump(ZipArchive::CM_DEFLATE64);
var_dump(ZipArchive::CM_PKWARE_IMPLODE);
var_dump(ZipArchive::CM_BZIP2);
var_dump(ZipArchive::CM_LZMA);
var_dump(ZipArchive::CM_TERSE);
var_dump(ZipArchive::CM_LZ77);
var_dump(ZipArchive::CM_WAVPACK);
var_dump(ZipArchive::CM_PPMD);
"#, &[], &[]);
    assert_eq!(out, r#"int(-1)
int(0)
int(1)
int(2)
int(3)
int(4)
int(5)
int(6)
int(8)
int(9)
int(10)
int(12)
int(14)
int(18)
int(19)
int(97)
int(98)"#);
}
/// Replays php-src `bug53885.phpt`.
#[test]
fn test_php_src_zip_bug53885() {
    if skip_without_zip_native("test_php_src_zip_bug53885") { return; }
    let out = run_case(r#"<?php
$fname = __DIR__."/test53885.zip";
if(file_exists($fname)) unlink($fname);
touch($fname);
$nx=new ZipArchive();
$nx->open($fname);
$nx->locateName("a",ZIPARCHIVE::FL_UNCHANGED);
$nx->statName("a",ZIPARCHIVE::FL_UNCHANGED);
echo '==DONE==
';"#, &[], &[]);
    assert_format(&out, r#"Deprecated: ZipArchive::open(): Using empty file as ZipArchive is deprecated in %s
==DONE=="#);
}
/// Replays php-src `bug64342_0.phpt`.
#[test]
fn test_php_src_zip_bug64342_0() {
    if skip_without_zip_native("test_php_src_zip_bug64342_0") { return; }
    let out = run_case(r#"<?php

$zip = new ZipArchive;
$res = $zip->open(__DIR__ . '/bug64342.zip', ZipArchive::CREATE);
if ($res === TRUE) {
    $f = md5('unique-tmp-name') . '.txt';
    echo "$f\n";
    $res = $zip->addFile($f);
    if (true == $res) {
        echo "add ok\n";
    } else {
        echo "add failed\n";
    }
    $res = $zip->close();
    if (true == $res) {
        echo "close ok\n";
    } else {
        echo "close failed\n";
    }
} else {
    echo "open failed\n";
}


echo 'DONE
';"#, &[], &[]);
    assert_format(&out, r#"%s.txt

Warning: ZipArchive::addFile(): No such file or directory in %s on line %d
add failed
close ok
DONE"#);
}
/// Replays php-src `bug64342_1-mb.phpt`.
#[test]
fn test_php_src_zip_bug64342_1_mb() {
    if skip_without_zip_native("test_php_src_zip_bug64342_1_mb") { return; }
    let out = run_case(r#"<?php

$dirname = __DIR__ . '/';
include __DIR__ . '/utils.inc';
$file = $dirname . '__私はガラスを食べられますtmp_oo_addfile.zip';

copy($dirname . 'test.zip', $file);

$zip = new ZipArchive;
if (!$zip->open($file)) {
    exit(1);
}
if (!$zip->addFile($dirname . 'cant_find_me.txt', 'test.php')) {
    echo "failed\n";
}
if ($zip->status == ZIPARCHIVE::ER_OK) {
    if (!verify_entries($zip, [
        "bar",
        "foobar/",
        "foobar/baz",
        "entry1.txt"
    ])) {
        echo "failed\n";
    } else {
        echo "OK";
    }
    $zip->close();
} else {
    echo "failed\n";
}
@unlink($file);
"#, &[], &[]);
    assert_format(&out, r#"Warning: ZipArchive::addFile(): No such file or directory in %s on line %d
failed
OK"#);
}
/// Replays php-src `bug64342_1.phpt`.
#[test]
fn test_php_src_zip_bug64342_1() {
    if skip_without_zip_native("test_php_src_zip_bug64342_1") { return; }
    let out = run_case(r#"<?php

$dirname = __DIR__ . '/';
include __DIR__ . '/utils.inc';
$file = $dirname . 'bug64342_1.zip';

copy($dirname . 'test.zip', $file);

$zip = new ZipArchive;
if (!$zip->open($file)) {
    exit(1);
}
if (!$zip->addFile($dirname . 'cant_find_me.txt', 'test.php')) {
    echo "failed\n";
}
if ($zip->status == ZIPARCHIVE::ER_OK) {
    if (!verify_entries($zip, [
        "bar",
        "foobar/",
        "foobar/baz",
        "entry1.txt"
    ])) {
        echo "failed\n";
    } else {
        echo "OK";
    }
    $zip->close();
} else {
    echo "failed\n";
}
@unlink($file);
"#, &[], &[]);
    assert_format(&out, r#"Warning: ZipArchive::addFile(): No such file or directory in %s on line %d
failed
OK"#);
}
/// Replays php-src `bug70103.phpt`.
#[test]
fn test_php_src_zip_bug70103() {
    if skip_without_zip_native("test_php_src_zip_bug70103") { return; }
    let out = run_case(r#"<?php
$dir = __DIR__ . '/bug70103';

mkdir($dir); chmod($dir, 0777);
file_put_contents($dir . '/foo.txt', 'foo');

$zip = new ZipArchive();
$zip->open($dir . '/test.zip', ZipArchive::CREATE | ZipArchive::OVERWRITE);
$zip->addGlob($dir . '/*.txt', GLOB_NOSORT, array('remove_all_path' => true));
$zip->close();

$zip = new ZipArchive();
$zip->open($dir . '/test.zip');
var_dump($zip->numFiles);
var_dump($zip->getNameIndex(0));
$zip->close();
"#, &[], &[]);
    assert_eq!(out, r#"int(1)
string(7) "foo.txt""#);
}
/// Replays php-src `bug70322.phpt`.
#[test]
fn test_php_src_zip_bug70322() {
    if skip_without_zip_native("test_php_src_zip_bug70322") { return; }
    let out = run_case(r#"<?php
$zipfile = __DIR__ . '/bug70322.zip';
$textfile = __DIR__ . '/bug70322.txt';
touch($textfile);
$zip = new ZipArchive();
$zip->open($zipfile, ZipArchive::CREATE);
$zip->addFile($textfile);
unlink($textfile);
var_dump($zip->close());
"#, &[], &[]);
    assert_format(&out, r#"Warning: ZipArchive::close(): %s: No such file or directory in %s%etest.php on line %d
bool(false)"#);
}
/// Replays php-src `bug70350.phpt`.
#[test]
fn test_php_src_zip_bug70350() {
    if skip_without_zip_native("test_php_src_zip_bug70350") { return; }
    let out = run_case(r#"<?php

$dir = __DIR__."/bug70350";
mkdir($dir);
$archive = new ZipArchive();
$archive->open("$dir/a.zip",ZipArchive::CREATE);
$archive->addEmptyDir("../down2/");
$archive->close();

$archive2 = new ZipArchive();
$archive2->open("$dir/a.zip");
$archive2->extractTo($dir);
$archive2->close();
var_dump(file_exists("$dir/down2/"));
var_dump(file_exists("../down2/"));
"#, &[], &[]);
    assert_eq!(out, r#"bool(true)
bool(false)"#);
}
/// Replays php-src `bug70752.phpt`.
#[test]
fn test_php_src_zip_bug70752() {
    if skip_without_zip_native("test_php_src_zip_bug70752") { return; }
    let out = run_case(r#"<?php
$filename = __DIR__ . DIRECTORY_SEPARATOR . 'bug70752.zip';
$zip = new ZipArchive();
$zip->open($filename);

$filename =  __DIR__ . DIRECTORY_SEPARATOR . 'bug70752.txt';
var_dump(file_exists($filename));

$zip->setPassword('bar'); // correct password would be 'foo'
$zip->extractTo(__DIR__);
$zip->close();

var_dump(file_exists($filename));
"#, &[], &[]);
    assert_eq!(out, r#"bool(false)
bool(false)"#);
}
/// Replays php-src `bug7214.phpt`.
#[test]
fn test_php_src_zip_bug7214() {
    if skip_without_zip_native("test_php_src_zip_bug7214") { return; }
    let out = run_case(r#"<?php
$zip = zip_open(__DIR__."/binarynull.zip");
if (!is_resource($zip)) exit(1);
$entries = 0;
$entry = zip_read($zip);
$contents = zip_entry_read($entry, (int) zip_entry_filesize($entry));
if (strlen($contents) == zip_entry_filesize($entry)) {
    echo "Ok";
} else {
    echo "failed";
}

"#, &[], &[]);
    assert_format(&out, r#"Deprecated: Function zip_open() is deprecated since 8.0, use ZipArchive::open() instead in %s on line %d

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_filesize() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_read() is deprecated since 8.0, use ZipArchive::getFromIndex() instead in %s on line %d

Deprecated: Function zip_entry_filesize() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d
Ok"#);
}
/// Replays php-src `bug72258.phpt`.
#[test]
fn test_php_src_zip_bug72258() {
    if skip_without_zip_native("test_php_src_zip_bug72258") { return; }
    let out = run_case(r#"<?php

$fn = __DIR__ . DIRECTORY_SEPARATOR . "bug72258.zip";

$zip = new \ZipArchive();
$res = $zip->open($fn);
if ($res !== true) {
        echo 'Error opening: ' . $res;
            die();
}

for ($i = 0; $i < $zip->numFiles; $i++) {
    $fnInArc = $zip->getNameIndex($i, ZipArchive::FL_ENC_RAW);
    var_dump(bin2hex($fnInArc));
}
"#, &[], &[]);
    assert_eq!(out, r#"string(12) "80818283842f""#);
}
/// Replays php-src `bug72374.phpt`.
#[test]
fn test_php_src_zip_bug72374() {
    if skip_without_zip_native("test_php_src_zip_bug72374") { return; }
    let out = run_case(r#"<?php
$dirname = dirname(__FILE__) . '/';
include __DIR__ . '/utils.inc';

$dirname = $dirname . 'bug72374';
mkdir($dirname);
$file1 = $dirname . '/some-foo.txt';
touch($file1);
$file2 = $dirname . '/some-bar.txt';
touch($file2);

$zip = new ZipArchive();
$zip->open($dirname . '/test.zip', ZipArchive::CREATE | ZipArchive::OVERWRITE);
$zip->addGlob($file1, 0, array('remove_path' => $dirname . '/some-'));
$zip->addGlob($file1, 0, array('remove_path' => $dirname . '/'));
$zip->addGlob($file2, 0, array('remove_path' => $dirname));
verify_entries($zip, ['foo.txt', 'some-foo.txt', 'some-bar.txt']);
$zip->close();
"#, &[], &[]);
    assert_eq!(out, r#""#);
}
/// Replays php-src `bug72660.phpt`.
#[test]
fn test_php_src_zip_bug72660() {
    if skip_without_zip_native("test_php_src_zip_bug72660") { return; }
    let out = run_case(r#"<?php
$zip = new ZipArchive();
$zip->open(__DIR__ . "/bug72660.zip", ZIPARCHIVE::CREATE);
$zip->addPattern("/noexists/");
echo 'okey
';"#, &[], &[]);
    assert_eq!(out, r#"okey"#);
}
/// Replays php-src `bug76524.phpt`.
#[test]
fn test_php_src_zip_bug76524() {
    if skip_without_zip_native("test_php_src_zip_bug76524") { return; }
    let out = run_case(r#"<?php

$i = 0;
do {
    $filename = __DIR__ . "/nonexistent" . ($i++) . ".zip";
} while (file_exists($filename));

$zip = new ZipArchive();
$zip->open($filename, ZipArchive::CREATE | ZipArchive::OVERWRITE);
echo 'ok';

/* Zip-related error messages depend on platform and libzip version,
   so the regex is used to check that Zend MM does NOT show warnings
   about leaks: */
"#, &[], &[]);
    assert!(out.starts_with("ok"));
    assert!(!out.contains("memory leaks detected"), "{out}");
}
/// Replays php-src `bug7658.phpt`.
#[test]
fn test_php_src_zip_bug7658() {
    if skip_without_zip_native("test_php_src_zip_bug7658") { return; }
    let out = run_case(r#"<?php
$found = [];
$expect = array(
    "mimetype",
    "Configurations2/statusbar/",
    "Configurations2/accelerator/current.xml",
    "Configurations2/floater/",
    "Configurations2/popupmenu/",
    "Configurations2/progressbar/",
    "Configurations2/menubar/",
    "Configurations2/toolbar/",
    "Configurations2/images/Bitmaps/",
    "content.xml",
    "styles.xml",
    "meta.xml",
    "Thumbnails/thumbnail.png",
    "settings.xml",
    "META-INF/manifest.xml",
);
$dirname = __DIR__ . '/';
include __DIR__ . '/utils.inc';
$file = $dirname . '__tmp_bug7658.odt';
$zip = new ZipArchive();
copy($dirname . 'bug7658.odt', $file);
if(!$zip->open($file)) {
    echo 'failed';
}


$zip->deleteName('content.xml');
$zip->addFile($dirname . "bug7658.xml","content.xml");
$zip->close();
echo "\n";
$zip->open($file);

for($i=0; $i < $zip->numFiles; $i++) {
    $sb = $zip->statIndex($i);
    $found[] = $sb['name'];
}
$ar = []; foreach ($found as $one) { if (!in_array($one, $expect)) { $ar[] = $one; } }

var_dump($ar);
unset($zip);
unlink($file);
"#, &[], &[]);
    assert_eq!(out, r#"array(0) {
}"#);
}
/// Replays php-src `bug77978.phpt`.
#[test]
fn test_php_src_zip_bug77978() {
    if skip_without_zip_native("test_php_src_zip_bug77978") { return; }
    let out = run_case(r#"<?php
$file = __DIR__ . "/bug77978.zip";
$target = __DIR__ . "/bug77978";

mkdir($target);

$zip = new ZipArchive();
$zip->open($file, ZipArchive::CREATE|ZipArchive::OVERWRITE);
$zip->addFromString("dir/test:/filename.txt", "contents");
$zip->close();

$zip->open($file);
// Windows won't extract filenames with colons; we suppress the warning
@$zip->extractTo($target, "dir/test:/filename.txt");
$zip->close();

var_dump(!file_exists("$target/filename.txt"));
var_dump(PHP_OS_FAMILY === "Windows" || file_exists("$target/dir/test:/filename.txt"));
"#, &[], &[]);
    assert_eq!(out, r#"bool(true)
bool(true)"#);
}
/// Replays php-src `bug78641.phpt`.
#[test]
fn test_php_src_zip_bug78641() {
    if skip_without_zip_native("test_php_src_zip_bug78641") { return; }
    let out = run_case(r#"<?php
define("TMPDIR", __DIR__ . "/");

$file = TMPDIR . 'bug78641';
touch($file);

$zip = new ZipArchive();
$zip->open(TMPDIR . "bug78641.zip", ZipArchive::CREATE | ZipArchive::OVERWRITE);
var_dump(basename(TMPDIR));
$zip->addGlob($file, 0, ["remove_path" => TMPDIR]);
var_dump(basename(TMPDIR));
$zip->close();
"#, &[], &[]);
    assert_eq!(out, r#"string(5) "tests"
string(5) "tests""#);
}
/// Replays php-src `bug8009.phpt`.
#[test]
fn test_php_src_zip_bug8009() {
    if skip_without_zip_native("test_php_src_zip_bug8009") { return; }
    let out = run_case(r#"<?php
$thisdir = __DIR__;
$src = $thisdir . "/bug8009.zip";
$filename = $thisdir . "/tmp8009.zip";
copy($src, $filename);

$zip = new ZipArchive();

if (!$zip->open($filename)) {
       exit(1);
}
$zip->addFromString("2.txt", "=)");
$zip->close();
unlink($filename);
echo "status: " . $zip->status . "\n";
echo "\n";
"#, &[], &[]);
    assert_eq!(out, r#"status: 0"#);
}
/// Replays php-src `bug80833.phpt`.
#[test]
fn test_php_src_zip_bug80833() {
    if skip_without_zip_native("test_php_src_zip_bug80833") { return; }
    let out = run_case(r#"<?php
$create_zip = new ZipArchive();
$create_zip->open(__DIR__ . "/80833.zip", ZipArchive::CREATE);
$create_zip->setPassword("default_password");
$create_zip->addFromString("test.txt", "This is a test string.");
$create_zip->setEncryptionName("test.txt", ZipArchive::EM_AES_256, "first_password");
$create_zip->addFromString("test2.txt", "This is another test string.");
$create_zip->setEncryptionName("test2.txt", ZipArchive::EM_AES_256, "second_password");
$create_zip->close();

// Stream API
$o = [
	'zip' => [
		'password' => "first_password",
	],
];
$c = stream_context_create($o);
var_dump(file_get_contents("zip://" . __DIR__ . "/80833.zip#test.txt", false, $c));

// getStream method
$extract_zip = new ZipArchive();
$extract_zip->open(__DIR__ . "/80833.zip", ZipArchive::RDONLY);
$extract_zip->setPassword("first_password");
$file_stream = $extract_zip->getStream("test.txt"); if (!is_resource($file_stream)) { exit(1); }
var_dump(stream_get_contents($file_stream));
fclose($file_stream);
$extract_zip->setPassword("second_password");
$file_stream = $extract_zip->getStream("test2.txt"); if (!is_resource($file_stream)) { exit(1); }
var_dump(stream_get_contents($file_stream));
fclose($file_stream);

// Archive close before the stream
$extract_zip->setPassword("first_password");
$file_stream = $extract_zip->getStream("test.txt"); if (!is_resource($file_stream)) { exit(1); }
$extract_zip->close();
var_dump(stream_get_contents($file_stream));
fclose($file_stream);
"#, &[], &[]);
    assert_format(&out, r#"string(22) "This is a test string."
string(22) "This is a test string."
string(28) "This is another test string."

Warning: stream_get_contents(): Zip stream error: Containing zip archive was closed in %s
string(0) """#);
}
/// Replays php-src `bug80863.phpt`.
#[test]
fn test_php_src_zip_bug80863() {
    if skip_without_zip_native("test_php_src_zip_bug80863") { return; }
    let out = run_case(r#"<?php
$archive = __DIR__ . "/bug80863.zip";

$zip = new ZipArchive();
$zip->open($archive, ZipArchive::CREATE | ZipArchive::OVERWRITE);
$zip->addFromString("file1.txt", "contents");
$zip->addFromString("file2.txt", "contents");
$zip->close();

$target = __DIR__ . "/bug80683";
mkdir($target);

$files = [
    "file1.txt",
    "file2.txt",
];
// turn into references
foreach ($files as &$file);

$zip = new ZipArchive();
$zip->open($archive);
$zip->extractTo($target, $files);
var_dump(is_file("$target/file1.txt"));
var_dump(is_file("$target/file2.txt"));
"#, &[], &[]);
    assert_eq!(out, r#"bool(true)
bool(true)"#);
}
/// Replays php-src `bug81420.phpt`.
#[test]
fn test_php_src_zip_bug81420() {
    if skip_without_zip_native("test_php_src_zip_bug81420") { return; }
    let out = run_case(r#"<?php
$zip = new ZipArchive();
$zip->open(__DIR__ . "/bug81420.zip");
$destination = __DIR__ . "/bug81420";
mkdir($destination);
$zip->extractTo($destination);
var_dump(file_exists("$destination/nt1/zzr_noharm.php"));
"#, &[], &[]);
    assert_eq!(out, r#"bool(true)"#);
}
/// Replays php-src `bug81490.phpt`.
#[test]
fn test_php_src_zip_bug81490() {
    if skip_without_zip_native("test_php_src_zip_bug81490") { return; }
    let out = run_case(r#"<?php
$zip = new ZipArchive();
$zip->open(__DIR__ . "/bug81490.zip", ZipArchive::CREATE|ZipArchive::OVERWRITE);
$zip->addFromString("", "yada yada");
mkdir(__DIR__ . "/bug81490");
$zip->open(__DIR__ . "/bug81490.zip");
$zip->extractTo(__DIR__ . "/bug81490", "");
"#, &[], &[]);
    assert_eq!(out, r#""#);
}
/// Replays php-src `bug8700.phpt`.
#[test]
fn test_php_src_zip_bug8700() {
    if skip_without_zip_native("test_php_src_zip_bug8700") { return; }
    let out = run_case(r#"<?php
$thisdir = __DIR__;
$filename = $thisdir . "/bug8009.zip";

$zip = new ZipArchive();

if ($zip->open($filename) === FALSE) {
       exit(1);
}
$contents_from_idx = $zip->getFromIndex(0);
$contents_from_name = $zip->getFromName('1.txt');
if ($contents_from_idx != $contents_from_name) {
    echo "failed:";
    var_dump($contents_from_idx, $contents_from_name);
}

$zip->close();
echo "status: " . $zip->status . "\n";
echo "\n";
"#, &[], &[]);
    assert_eq!(out, r#"status: 0"#);
}
/// Replays php-src `bug_gh12661.phpt`.
#[test]
fn test_php_src_zip_bug_gh12661() {
    if skip_without_zip_native("test_php_src_zip_bug_gh12661") { return; }
    let out = run_case(r#"<?php
include __DIR__ . '/utils.inc';

touch($file = __DIR__ . '/bug_gh12661.zip');

$zip = new ZipArchive();
$zip->open($file, ZipArchive::CREATE | ZipArchive::OVERWRITE);
$zip->addGlob(__FILE__, 0, ['remove_path' => 'bug_']);  // unchanged (bug is not a prefix)
$zip->addGlob(__FILE__, 0, ['remove_path' => dirname(__DIR__)]);
verify_entries($zip, [__FILE__, basename(__DIR__) . DIRECTORY_SEPARATOR . basename(__FILE__)]);
$zip->close();

echo 'Done
';"#, &[], &[]);
    assert_eq!(out, r#"Done"#);
}
/// Replays php-src `bug_gh21705.phpt`.
#[test]
fn test_php_src_zip_bug_gh21705() {
    if skip_without_zip_native("test_php_src_zip_bug_gh21705") { return; }
    let out = run_case(r#"<?php
$name = __DIR__ . '/bug_gh21705.zip';
@unlink($name);
$zip = new ZipArchive;
$zip->open($name, ZipArchive::CREATE);
$zip->addFromString('foo.txt', 'foo');
$zip->addFromString('bar.txt', 'bar');
$zip->close();

$zip = new ZipArchive;
$zip->open($name);

$index = (int) $zip->locateName('bar.txt');
$zip->deleteName('bar.txt');

var_dump($zip->getFromName('bar.txt', 0, ZipArchive::FL_UNCHANGED));
var_dump($zip->getFromIndex($index, 0, ZipArchive::FL_UNCHANGED));

$zip->close();
"#, &[], &[]);
    assert_eq!(out, r#"string(3) "bar"
string(3) "bar""#);
}
/// Replays php-src `bug_gh8781.phpt`.
#[test]
fn test_php_src_zip_bug_gh8781() {
    if skip_without_zip_native("test_php_src_zip_bug_gh8781") { return; }
    let out = run_case(r#"<?php
touch($file = __DIR__ . '/bug_gh8781.zip');
var_dump(is_file($file));

$zip = new ZipArchive();
$zip->open($file, ZipArchive::CREATE | ZipArchive::OVERWRITE);
$zip->close();

var_dump(is_file($file));
"#, &[], &[]);
    assert_eq!(out, r#"bool(true)
bool(false)"#);
}
/// Replays php-src `compression_methods.phpt`.
#[test]
fn test_php_src_zip_compression_methods() {
    if skip_without_zip_native("test_php_src_zip_compression_methods") { return; }
    let out = run_case(r#"<?php
$methods = array(
    'store'     => ZipArchive::CM_STORE,
    'deflate'   => ZipArchive::CM_DEFLATE,
    'deflate64' => ZipArchive::CM_DEFLATE64,
    'bzip2'     => ZipArchive::CM_BZIP2,
    'lzma'      => ZipArchive::CM_LZMA,
    'ppmd'      => ZipArchive::CM_PPMD
);
$zip = new ZipArchive();
$zip->open(__DIR__ . '/compression_methods.zip');
foreach ($methods as $filename => $method) {
    echo "$filename: ";
    var_dump($zip->statName($filename)['comp_method'] === $method);
}
$zip->close();
"#, &[], &[]);
    assert_eq!(out, r#"store: bool(true)
deflate: bool(true)
deflate64: bool(true)
bzip2: bool(true)
lzma: bool(true)
ppmd: bool(true)"#);
}
/// Replays php-src `doubleclose.phpt`.
#[test]
fn test_php_src_zip_doubleclose() {
    if skip_without_zip_native("test_php_src_zip_doubleclose") { return; }
    let out = run_case(r#"<?php

echo "Procedural\n";
$zip = zip_open(__DIR__ . '/test.zip');
if (!is_resource($zip)) {
    exit(1);
}
var_dump(zip_close($zip));
try {
    var_dump(zip_close($zip));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}

echo "Object\n";
$zip = new ZipArchive();
if (!$zip->open(__DIR__ . '/test.zip')) {
    exit(1);
}
if ($zip->status == ZIPARCHIVE::ER_OK) {
    var_dump($zip->close());
    try {
        $zip->close();
    } catch (ValueError $err) {
        echo $err->getMessage(), PHP_EOL;
    }
} else {
    exit(1);
}

echo 'Done
';"#, &[], &[]);
    assert_format(&out, r#"Procedural

Deprecated: Function zip_open() is deprecated since 8.0, use ZipArchive::open() instead in %s on line %d

Deprecated: Function zip_close() is deprecated since 8.0, use ZipArchive::close() instead in %s on line %d
NULL

Deprecated: Function zip_close() is deprecated since 8.0, use ZipArchive::close() instead in %s on line %d
zip_close(): supplied resource is not a valid Zip Directory resource
Object
bool(true)
Invalid or uninitialized Zip object
Done"#);
}
/// Replays php-src `gh17319.phpt`.
#[test]
fn test_php_src_zip_gh17319() {
    if skip_without_zip_native("test_php_src_zip_gh17319") { return; }
    let out = run_case(r#"<?php
$zip = zip_open(__DIR__."/test_procedural.zip");
if (!is_resource($zip)) exit(1);
// no need to bother looping over, the entry name should point to a dangling address from the first iteration
$entry = zip_read($zip);
@zip_close($zip);
var_dump(zip_entry_name($entry));
"#, &[], &[]);
    assert_format(&out, r#"Deprecated: Function zip_open() is deprecated since 8.0, use ZipArchive::open() instead in %s on line %d

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_name() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d
bool(false)"#);
}
/// Replays php-src `gh17787.phpt`.
#[test]
fn test_php_src_zip_gh17787() {
    if skip_without_zip_native("test_php_src_zip_gh17787") { return; }
    let out = run_case(r#"<?php
$name = __DIR__ . '/gh17787.zip';
$data = str_repeat("The quick brown fox jumps over the lazy dog.\n", 4000);

$zip = new ZipArchive;
$zip->open($name, ZipArchive::CREATE | ZipArchive::OVERWRITE);
$zip->addFromString('entry.txt', (string) $data);
$zip->close();

$zip = new ZipArchive;
$zip->open($name, ZipArchive::RDONLY);
$stream = $zip->getStreamIndex(0, ZipArchive::FL_UNCHANGED); if (!is_resource($stream)) { exit(1); }

// Free the archive while the stream is still open
$zip = null;

var_dump(stream_get_contents($stream) === $data);
fclose($stream);

// Same with getStreamName()
$zip = new ZipArchive;
$zip->open($name, ZipArchive::RDONLY);
$stream = $zip->getStreamName('entry.txt', ZipArchive::FL_UNCHANGED); if (!is_resource($stream)) { exit(1); }
$zip = null;

var_dump(stream_get_contents($stream) === $data);
fclose($stream);

// Same with getStream()
$zip = new ZipArchive;
$zip->open($name, ZipArchive::RDONLY);
$stream = $zip->getStream('entry.txt'); if (!is_resource($stream)) { exit(1); }
$zip = null;

var_dump(stream_get_contents($stream) === $data);
fclose($stream);

// Pending changes are still committed once the last stream is closed
$name = __DIR__ . '/gh17787_write.zip';

$zip = new ZipArchive;
var_dump($zip->open($name, ZipArchive::CREATE | ZipArchive::OVERWRITE));
$zip->addFromString('first.txt', 'first');
$zip->close();

$zip = new ZipArchive;
var_dump($zip->open($name));
$zip->addFromString('second.txt', 'second');
$stream = $zip->getStreamName('first.txt', ZipArchive::FL_UNCHANGED); if (!is_resource($stream)) { exit(1); }
$zip = null;

var_dump(stream_get_contents($stream));
fclose($stream);

$zip = new ZipArchive;
var_dump($zip->open($name, ZipArchive::RDONLY));
var_dump($zip->numFiles);
var_dump($zip->getFromName('second.txt'));
$zip->close();
"#, &[], &[]);
    assert_eq!(out, r#"bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
string(5) "first"
bool(true)
int(2)
string(6) "second""#);
}
/// Replays php-src `gh18431.phpt`.
#[test]
fn test_php_src_zip_gh18431() {
    if skip_without_zip_native("test_php_src_zip_gh18431") { return; }
    let out = run_case(r#"<?php
$file = __DIR__ . '/gh18431.zip';
$callback = function ($value) { var_dump($value); };
$zip = new ZipArchive;
$zip->open($file, ZIPARCHIVE::CREATE);
$zip->registerProgressCallback(0.5, $callback);
$zip->registerProgressCallback(0.5, $callback);
$zip->addFromString('foo', 'entry #1');
"#, &[], &[]);
    assert_eq!(out, r#"float(0)
float(1)"#);
}
/// Replays php-src `gh18438.phpt`.
#[test]
fn test_php_src_zip_gh18438() {
    if skip_without_zip_native("test_php_src_zip_gh18438") { return; }
    let out = run_case(r#"<?php
class CustomStreamWrapper {
    public $context;
    function dir_closedir(): bool {
        return true;
    }
    function dir_opendir(string $path, int $options): bool {
        return true;
    }
    function dir_readdir(): string|false {
        return false;
    }
    function dir_rewinddir(): bool {
        return false;
    }
}

$file = __DIR__ . '/gh18438.zip';
$zip = new ZipArchive;
$zip->open($file, ZIPARCHIVE::CREATE);
var_dump($zip->addPattern('/nomatches/'));
var_dump($zip->addPattern('/invalid'));

stream_wrapper_register('custom', CustomStreamWrapper::class);
var_dump($zip->addPattern('/invalid', 'custom://'));
"#, &[], &[]);
    assert_format(&out, r#"array(0) {
}

Warning: ZipArchive::addPattern(): No ending delimiter '/' found in %s on line %d

Warning: ZipArchive::addPattern(): Invalid expression in %s on line %d
bool(false)
array(0) {
}"#);
}
/// Replays php-src `gh18439.phpt`.
#[test]
fn test_php_src_zip_gh18439() {
    if skip_without_zip_native("test_php_src_zip_gh18439") { return; }
    let out = run_case(r#"<?php

function &cb() {
    $test = false;
    return $test;
}

$file = __DIR__ . '/gh18439.zip';
$zip = new ZipArchive;
$zip->open($file, ZIPARCHIVE::CREATE);
$zip->registerCancelCallback(cb(...));
$zip->addFromString('test', 'test');
echo "Done\n";

"#, &[], &[]);
    assert_eq!(out, r#"Done"#);
}
/// Replays php-src `gh19688.phpt`.
#[test]
fn test_php_src_zip_gh19688() {
    if skip_without_zip_native("test_php_src_zip_gh19688") { return; }
    let out = run_case(r#"<?php
$dir = __DIR__ . '/';
$testfile = $dir . '001.txt';
$zip = new ZipArchive();
$filename = $dir . '/gh19688.zip';
$zip->open($filename, ZipArchive::CREATE | ZipArchive::OVERWRITE);
$options = array('remove_path' => $dir . 'a very long string here that will overrun');
$zip->addGlob($testfile, 0, $options);
var_dump($zip->getNameIndex(0));
"#, &[], &[]);
    assert_format(&out, r#"string(%d) "%s001.txt""#);
}
/// Replays php-src `gh19932.phpt`.
#[test]
fn test_php_src_zip_gh19932() {
    if skip_without_zip_native("test_php_src_zip_gh19932") { return; }
    let out = run_case(r#"<?php
$zip = new ZipArchive();
$zip->open(__DIR__ . "/gh19932.zip", ZipArchive::CREATE);
$zip->addFromString("test.txt", "test");
$zip->setEncryptionName("test.txt", ZipArchive::EM_AES_256, "password");
$zip->setEncryptionName("test.txt", ZipArchive::EM_AES_256, "password");
$zip->setEncryptionIndex("0", ZipArchive::EM_AES_256, "password");
$zip->setEncryptionIndex("0", ZipArchive::EM_AES_256, "password");
$zip->close();
echo "OK";
"#, &[], &[]);
    assert_eq!(out, r#"OK"#);
}
/// Replays php-src `gh21698.phpt`.
#[test]
fn test_php_src_zip_gh21698() {
    if skip_without_zip_native("test_php_src_zip_gh21698") { return; }
    let out = run_case(r#"<?php
$zipfile = __DIR__ . '/gh21698.zip';
$zip = new ZipArchive();
$zip->open($zipfile, ZipArchive::CREATE | ZipArchive::OVERWRITE);

ini_set('open_basedir', '/nonexistent_dir_for_gh21698');
var_dump($zip->addGlob(__FILE__, 0, []));
$zip->close();
"#, &[], &[]);
    assert_format(&out, r#"Warning: ZipArchive::addGlob(): open_basedir restriction in effect. File(%s) is not within the allowed path(s): (%s) in %s on line %d
bool(false)"#);
}
/// Replays php-src `gh22649.phpt`.
#[test]
fn test_php_src_zip_gh22649() {
    if skip_without_zip_native("test_php_src_zip_gh22649") { return; }
    let out = run_case(r#"<?php
$file = __DIR__ . '/gh22649.zip';

@unlink($file);

$zip = new ZipArchive;
if (!$zip->open($file, ZipArchive::CREATE)) {
    exit(1);
}

$zip->addFromString('dir/entry2d.txt', 'entry #2');
var_dump($zip->setCommentName('dir/entry2d.txt', 'dir/entry2d.txt'));

$zip->addFromString('dir/entry3d.txt', 'entry #3');
var_dump($zip->setCommentIndex((int) $zip->lastId, 'dir/entry3d.txt'));

$zip->close();

if (!$zip->open($file, ZipArchive::CREATE)) {
    exit(1);
}

$zip->addFromString('dir/entry2d.txt', 'updated entry #2');
var_dump($zip->setCommentName('dir/entry2d.txt', 'dir/entry2d.txt'));

$zip->addFromString('dir/entry3d.txt', 'updated entry #3');
var_dump($zip->setCommentIndex((int) $zip->lastId, 'dir/entry3d.txt'));

$zip->close();

if (!$zip->open($file)) {
    exit(1);
}

var_dump($zip->getCommentName('dir/entry2d.txt'));
var_dump($zip->getCommentName('dir/entry3d.txt'));

$zip->close();
"#, &[], &[]);
    assert_eq!(out, r#"bool(true)
bool(true)
bool(true)
bool(true)
string(15) "dir/entry2d.txt"
string(15) "dir/entry3d.txt""#);
}
/// Replays php-src `gh23276.phpt`.
#[test]
fn test_php_src_zip_gh23276() {
    if skip_without_zip_native("test_php_src_zip_gh23276") { return; }
    let out = run_case(r#"<?php
class Holder extends ZipArchive {
    public $stream;
    public $bag = [];
}

class ResurrectingHolder extends Holder {
    public function __destruct() {
        global $resurrected;
        $resurrected = $this;
    }
}

function getEntryStream(ZipArchive $zip) {
    $stream = $zip->getStream('entry.txt'); if (!is_resource($stream)) { exit(1); }
    if (!is_resource($stream)) {
        throw new Exception('Failed to open entry stream');
    }
    return $stream;
}

$resurrected = null;
$filename = __DIR__ . '/gh23276.zip';

$zip = new Holder;
$zip->open($filename, ZipArchive::CREATE | ZipArchive::OVERWRITE);
$zip->addFromString('entry.txt', 'contents');
$zip->close();

// An archive holding its own stream in a property must be destroyed.
$zip->open($filename, ZipArchive::RDONLY);
$zip->stream = getEntryStream($zip);
$weakRef = WeakReference::create($zip);
unset($zip);
var_dump($weakRef->get());

// Same through an indirect edge (property -> array -> resource).
$zip = new Holder;
$zip->open($filename, ZipArchive::RDONLY);
$zip->bag[] = getEntryStream($zip);
$weakRef = WeakReference::create($zip);
unset($zip);
var_dump($weakRef->get());

// Two archives cross-holding each other's streams.
$a = new Holder;
$b = new Holder;
$a->open($filename, ZipArchive::RDONLY);
$b->open($filename, ZipArchive::RDONLY);
$a->stream = getEntryStream($b);
$b->stream = getEntryStream($a);
$weakRef = WeakReference::create($a);
unset($a, $b);
var_dump($weakRef->get());

// A resurrected object must retain a usable stream.
$zip = new ResurrectingHolder;
$zip->open($filename, ZipArchive::RDONLY);
$zip->stream = getEntryStream($zip);
unset($zip);
var_dump($resurrected instanceof ResurrectingHolder);
if ($resurrected instanceof ResurrectingHolder) {
    var_dump(stream_get_contents($resurrected->stream));
    fclose($resurrected->stream);
}
unset($resurrected);

// Externally held streams no longer keep the object alive. Closing one stream
// must not close the archive while another stream still uses it.
$zip = new Holder;
$zip->open($filename, ZipArchive::RDONLY);
$stream1 = getEntryStream($zip);
$stream2 = getEntryStream($zip);
$weakRef = WeakReference::create($zip);
unset($zip);
var_dump($weakRef->get());
fclose($stream1);
var_dump(stream_get_contents($stream2));
fclose($stream2);
"#, &[], &[]);
    assert_eq!(out, r#"NULL
NULL
NULL
bool(true)
string(8) "contents"
NULL
string(8) "contents""#);
}
/// Replays php-src `gh23276_cancel_callback.phpt`.
#[test]
fn test_php_src_zip_gh23276_cancel_callback() {
    if skip_without_zip_native("test_php_src_zip_gh23276_cancel_callback") { return; }
    let out = run_case(r#"<?php
$filename = __DIR__ . '/gh23276_cancel_callback.zip';

$zip = new ZipArchive;
$zip->open($filename, ZipArchive::CREATE | ZipArchive::OVERWRITE);
$zip->addFromString('entry.txt', 'contents');
$zip->close();

$zip->open($filename);
$callbackState = new stdClass;
$callbackStateRef = WeakReference::create($callbackState);
var_dump($zip->registerCancelCallback(
    static function () use ($callbackState): int { return 0; },
));
$zip->addFromString('cancel.txt', 'late');
$stream = $zip->getStream('entry.txt'); if (!is_resource($stream)) { exit(1); }
if (!is_resource($stream)) {
    throw new Exception('Failed to open entry stream');
}
$weakRef = WeakReference::create($zip);
unset($callbackState, $zip);

var_dump($weakRef->get());
var_dump($callbackStateRef->get() !== null);
var_dump(stream_get_contents($stream));
fclose($stream);
var_dump($callbackStateRef->get());
"#, &[], &[]);
    assert_eq!(out, r#"bool(true)
NULL
bool(true)
string(8) "contents"
NULL"#);
}
/// Replays php-src `gh23276_close_with_open_stream.phpt`.
#[test]
fn test_php_src_zip_gh23276_close_with_open_stream() {
    if skip_without_zip_native("test_php_src_zip_gh23276_close_with_open_stream") { return; }
    let out = run_case(r#"<?php
$filename = __DIR__ . '/gh23276_close_with_open_stream.zip';

$zip = new ZipArchive;
$zip->open($filename, ZipArchive::CREATE | ZipArchive::OVERWRITE);
$zip->addFromString('entry.txt', 'contents');
$zip->close();

$zip->open($filename, ZipArchive::RDONLY);
$stream = $zip->getStream('entry.txt'); if (!is_resource($stream)) { exit(1); }
var_dump($zip->close());
$weakRef = WeakReference::create($zip);
unset($zip);
var_dump($weakRef->get());
var_dump(stream_get_contents($stream));
fclose($stream);

$zip = new ZipArchive;
$zip->open($filename, ZipArchive::RDONLY);
$stream = $zip->getStream('entry.txt'); if (!is_resource($stream)) { exit(1); }
var_dump($zip->open($filename, ZipArchive::RDONLY));
$weakRef = WeakReference::create($zip);
unset($zip);
var_dump($weakRef->get());
var_dump(stream_get_contents($stream));
fclose($stream);
"#, &[], &[]);
    assert_format(&out, r#"bool(true)
NULL

Warning: stream_get_contents(): Zip stream error: %s in %s on line %d
string(0) ""
bool(true)
NULL

Warning: stream_get_contents(): Zip stream error: %s in %s on line %d
string(0) """#);
}
/// Replays php-src `gh23276_progress_callback.phpt`.
#[test]
fn test_php_src_zip_gh23276_progress_callback() {
    if skip_without_zip_native("test_php_src_zip_gh23276_progress_callback") { return; }
    let out = run_case(r#"<?php
$filename = __DIR__ . '/gh23276_progress_callback.zip';

$zip = new ZipArchive;
$zip->open($filename, ZipArchive::CREATE | ZipArchive::OVERWRITE);
$zip->addFromString('entry.txt', 'contents');
$zip->close();

$zip->open($filename);
$callbackState = new stdClass;
$callbackStateRef = WeakReference::create($callbackState);
var_dump($zip->registerProgressCallback(
    0.5,
    static function (float $rate) use ($callbackState): void {},
));
$zip->addFromString('progress.txt', 'late');
$stream = $zip->getStream('entry.txt'); if (!is_resource($stream)) { exit(1); }
if (!is_resource($stream)) {
    throw new Exception('Failed to open entry stream');
}
$weakRef = WeakReference::create($zip);
unset($callbackState, $zip);

var_dump($weakRef->get());
var_dump($callbackStateRef->get() !== null);
var_dump(stream_get_contents($stream));
fclose($stream);
var_dump($callbackStateRef->get());
"#, &[], &[]);
    assert_eq!(out, r#"bool(true)
NULL
bool(true)
string(8) "contents"
NULL"#);
}
/// Replays php-src `gh23747.phpt`.
#[test]
fn test_php_src_zip_gh23747() {
    if skip_without_zip_native("test_php_src_zip_gh23747") { return; }
    let out = run_case(r#"<?php
function populate(ZipArchive $zip, string $filename): void {
    $zip->open($filename, ZipArchive::CREATE | ZipArchive::OVERWRITE);
    for ($i = 0; $i < 64; $i++) {
        $zip->addFromString("f$i.txt", str_repeat('x', 2000));
    }
}

$filename = __DIR__ . '/gh23747.zip';

$zip = new ZipArchive();
populate($zip, $filename);
$zip->registerProgressCallback(0.0, function ($rate) use ($zip) {
    static $done = false;
    if (!$done) {
        $done = true;
        try {
            $zip->close();
        } catch (Error $e) {
            echo $e::class, ': ', $e->getMessage(), PHP_EOL;
        }
    }
});
var_dump($zip->close());

$zip = new ZipArchive();
populate($zip, $filename);
$zip->registerCancelCallback(function () use ($zip) {
    static $done = false;
    if (!$done) {
        $done = true;
        try {
            $zip->close();
        } catch (Error $e) {
            echo $e::class, ': ', $e->getMessage(), PHP_EOL;
        }
    }
    return 0;
});
var_dump($zip->close());

$zip = new ZipArchive();
populate($zip, $filename);
$zip->registerProgressCallback(0.0, function ($rate) use ($zip) {
    static $done = false;
    if (!$done) {
        $done = true;
        try {
            $zip->close();
        } catch (Error $e) {
            echo $e::class, ': ', $e->getMessage(), PHP_EOL;
        }
    }
});
var_dump($zip->open($filename));
var_dump($zip->count());

$zip = new ZipArchive();
populate($zip, $filename);
$zip->registerProgressCallback(0.0, function ($rate) use ($zip, $filename) {
    static $done = false;
    if (!$done) {
        $done = true;
        try {
            $zip->open($filename);
        } catch (Error $e) {
            echo $e::class, ': ', $e->getMessage(), PHP_EOL;
        }
    }
});
var_dump($zip->close());
"#, &[], &[]);
    assert_eq!(out, r#"Error: Already being closed
bool(true)
Error: Already being closed
bool(true)
Error: Already being closed
bool(true)
int(64)
Error: Already being closed
bool(true)"#);
}
/// Replays php-src `gh23747_close_error.phpt`.
#[test]
fn test_php_src_zip_gh23747_close_error() {
    if skip_without_zip_native("test_php_src_zip_gh23747_close_error") { return; }
    let out = run_case(r#"<?php
$filename = __DIR__ . '/gh23747_close_error.zip';
$source = __DIR__ . '/gh23747_close_error.txt';

foreach (['close', 'destruct'] as $operation) {
    echo $operation, ":\n";
    file_put_contents($source, 'contents');
    $zip = new ZipArchive();
    $zip->open($filename, ZipArchive::CREATE | ZipArchive::OVERWRITE);
    $zip->addFile($source, 'file.txt');
    unlink($source);

    $weak = WeakReference::create($zip);
    set_error_handler(static function (int $errno, string $message) use ($weak): bool {
        try {
            $weak->get()->close();
        } catch (Error $error) {
            echo $error::class, ': ', $error->getMessage(), "\n";
        }
        return true;
    });

    if ($operation === 'close') {
        var_dump($zip->close());
    } else {
        unset($zip);
        echo "destroyed\n";
    }
    restore_error_handler();
}
"#, &[], &[]);
    assert_eq!(out, r#"close:
Error: Already being closed
bool(false)
destruct:
Error: Already being closed
destroyed"#);
}
/// Replays php-src `gh23747_dtor.phpt`.
#[test]
fn test_php_src_zip_gh23747_dtor() {
    if skip_without_zip_native("test_php_src_zip_gh23747_dtor") { return; }
    let out = run_case(r#"<?php
$filename = __DIR__ . '/gh23747_dtor.zip';

foreach ([
    ['close', []],
    ['getStream', ['f0.txt']],
    ['getStreamName', ['f0.txt']],
    ['getStreamIndex', [0]],
] as [$method, $arguments]) {
    $zip = new ZipArchive();
    $zip->open($filename, ZipArchive::CREATE | ZipArchive::OVERWRITE);
    for ($index = 0; $index < 64; $index++) {
        $zip->addFromString("f$index.txt", str_repeat('x', 2000));
    }

    $weak = WeakReference::create($zip);
    $state = new \stdClass();
    $state->done = false;
    $callback = static function (float $rate) use ($weak, $method, $arguments, $state): void {
        if ($state->done) {
            return;
        }
        $state->done = true;

        try {
            $weak->get()->$method(...$arguments);
        } catch (Error $error) {
            echo $method, ': ', $error->getMessage(), "\n";
        }
    };
    $zip->registerProgressCallback(0.0, $callback);
    unset($zip);
    echo "destroyed\n";
}
"#, &[], &[]);
    assert_eq!(out, r#"close: Already being closed
destroyed
getStream: Already being closed
destroyed
getStreamName: Already being closed
destroyed
getStreamIndex: Already being closed
destroyed"#);
}
/// Replays php-src `oo_add_encoding.phpt`.
#[test]
fn test_php_src_zip_oo_add_encoding() {
    if skip_without_zip_native("test_php_src_zip_oo_add_encoding") { return; }
    let out = run_case(r#"<?php

include __DIR__ . '/utils.inc';
$dirname = __DIR__ . '/oo_add_encoding_dir/';
$file = $dirname . 'tmp.zip';

@mkdir($dirname);
$zip = new ZipArchive;
if (!$zip->open($file, ZipArchive::CREATE)) {
    exit(1);
}

$zip->addEmptyDir('foo');
$zip->addEmptyDir(chr(0x82), ZipArchive::FL_ENC_CP437);
$zip->addEmptyDir('è', ZipArchive::FL_ENC_UTF_8);

$zip->addFromString('bar', __FILE__);
$zip->addFromString(chr(0x91), __FILE__, ZipArchive::FL_ENC_CP437);
$zip->addFromString('€', __FILE__, ZipArchive::FL_ENC_UTF_8);

if ($zip->status == ZIPARCHIVE::ER_OK) {
    dump_entries_name($zip);
    $zip->close();
} else {
    echo "failed\n";
}
"#, &[], &[]);
    assert_eq!(out, r#"0 foo/
1 é/
2 è/
3 bar
4 æ
5 €"#);
}
/// Replays php-src `oo_add_from_string.phpt`.
#[test]
fn test_php_src_zip_oo_add_from_string() {
    if skip_without_zip_native("test_php_src_zip_oo_add_from_string") { return; }
    let out = run_case(r#"<?php

include __DIR__ . '/utils.inc';
$dirname = __DIR__ . '/oo_add_from_string_dir/';
$file = $dirname . 'tmp.zip';

@mkdir($dirname);
copy(__DIR__ . '/test.zip', $file);

$zip = new ZipArchive();
if (!$zip->open($file)) {
        exit(1);
}

// New file
var_dump($zip->addFromString('bar', __FILE__));
var_dump($zip->status == ZipArchive::ER_OK);
// Fails to add existing file
var_dump($zip->addFromString('entry1.txt', __FILE__, 0));
var_dump($zip->status == ZipArchive::ER_EXISTS);
// Overwrite
var_dump($zip->addFromString('entry1.txt', __FILE__, ZipArchive::FL_OVERWRITE));
var_dump($zip->status == ZipArchive::ER_OK);

if ($zip->status == ZipArchive::ER_OK) {
    dump_entries_name($zip);
    $zip->close();
} else {
    echo "failed\n";
}
echo 'Done
';"#, &[], &[]);
    assert_eq!(out, r#"bool(true)
bool(true)
bool(false)
bool(true)
bool(true)
bool(true)
0 bar
1 foobar/
2 foobar/baz
3 entry1.txt
Done"#);
}
/// Replays php-src `oo_addemptydir.phpt`.
#[test]
fn test_php_src_zip_oo_addemptydir() {
    if skip_without_zip_native("test_php_src_zip_oo_addemptydir") { return; }
    let out = run_case(r#"<?php

$dirname = __DIR__ . '/';
include __DIR__ . '/utils.inc';
$file = $dirname . 'oo_addemptydir.zip';

copy($dirname . 'test.zip', $file);

$zip = new ZipArchive;
if (!$zip->open($file)) {
    exit(1);
}

var_dump($zip->lastId); // -1 (nothing added)
$zip->addEmptyDir('emptydir');
var_dump($zip->lastId); // 4
$zip->addEmptyDir('emptydir');
var_dump($zip->lastId); // -1 (already exists)
$zip->addEmptyDir('emptydir', ZipArchive::FL_OVERWRITE);
var_dump($zip->lastId); // 4
if ($zip->status == ZIPARCHIVE::ER_OK) {
    if (!verify_entries($zip, [
        "bar",
        "foobar/",
        "foobar/baz",
        "entry1.txt",
        "emptydir/"
    ])) {
        echo "failed\n";
    } else {
        echo "OK";
    }
    $zip->close();
} else {
    echo "failed3\n";
}
@unlink($file);
"#, &[], &[]);
    assert_eq!(out, r#"int(-1)
int(4)
int(-1)
int(4)
OK"#);
}
/// Replays php-src `oo_addemptydir_error.phpt`.
#[test]
fn test_php_src_zip_oo_addemptydir_error() {
    if skip_without_zip_native("test_php_src_zip_oo_addemptydir_error") { return; }
    let out = run_case(r#"<?php

include __DIR__ . '/utils.inc';

$zip = new ZipArchive;
if (!$zip->open(__DIR__ . '/test.zip', ZipArchive::RDONLY)) {
    exit(1);
}

var_dump($zip->addEmptyDir('emptydir'));
if ($zip->status == ZipArchive::ER_RDONLY) {
    echo "OK\n";
} else if ($zip->status == ZipArchive::ER_OK) {
    dump_entries_name($zip);
} else {
    echo "Lost\n";
}
$zip->close();
"#, &[], &[]);
    assert_eq!(out, r#"bool(false)
OK"#);
}
/// Replays php-src `oo_addfile.phpt`.
#[test]
fn test_php_src_zip_oo_addfile() {
    if skip_without_zip_native("test_php_src_zip_oo_addfile") { return; }
    let out = run_case(r#"<?php

$dirname = __DIR__ . '/';
include __DIR__ . '/utils.inc';
$file = $dirname . 'oo_addfile.zip';

copy($dirname . 'test.zip', $file);

$zip = new ZipArchive;
if (!$zip->open($file)) {
    exit(1);
}
var_dump($zip->lastId);
if (!$zip->addFile($dirname . 'utils.inc', 'test.php')) {
    echo "failed\n";
}
var_dump($zip->lastId);
if (!$zip->addFile($dirname . 'utils.inc', 'mini.txt', 12, 34)) {
    echo "failed\n";
}
var_dump($zip->lastId);
if (!$zip->addFile($dirname . 'utils.inc', 'other.txt', 0, ZipArchive::LENGTH_TO_END, ZipArchive::FL_OPEN_FILE_NOW)) {
    echo "failed\n";
}
var_dump($zip->lastId);
$del = $dirname . '__tmp_oo_addfile.txt';
file_put_contents($del, 'foo');
if (!$zip->addFile($del, 'deleted.txt', 0, 0, ZipArchive::FL_OPEN_FILE_NOW)) {
    echo "failed\n";
}
if (substr(PHP_OS, 0, 3) != 'WIN') {
	unlink($del);
}
var_dump($zip->lastId);
if ($zip->status == ZIPARCHIVE::ER_OK) {
    if (!verify_entries($zip, [
        "bar",
        "foobar/",
        "foobar/baz",
        "entry1.txt",
        "test.php",
        "mini.txt",
        "other.txt",
        "deleted.txt"
    ])) {
        echo "failed\n";
    } else {
        echo "OK\n";
    }
    $zip->close();
} else {
    echo "failed\n";
}
if (!$zip->open($file)) {
    exit(1);
}
var_dump(strlen((string) $zip->getFromName('test.php')) == filesize($dirname . 'utils.inc'));
var_dump(strlen((string) $zip->getFromName('mini.txt')) == 34);
var_dump(strlen((string) $zip->getFromName('other.txt')) == filesize($dirname . 'utils.inc'));
var_dump($zip->getFromName('deleted.txt') === "foo");
@unlink($file);
@unlink($del);
"#, &[], &[]);
    assert_eq!(out, r#"int(-1)
int(4)
int(5)
int(6)
int(7)
OK
bool(true)
bool(true)
bool(true)
bool(true)"#);
}
/// Replays php-src `oo_addfile_proc.phpt`.
#[cfg(target_os = "linux")]
#[test]
fn test_php_src_zip_oo_addfile_proc() {
    if skip_without_zip_native("test_php_src_zip_oo_addfile_proc") { return; }
    let out = run_case(r#"<?php

include __DIR__ . '/utils.inc';
$file = __DIR__ . '/__tmp_oo_addfile_proc.zip';

$zip = new ZipArchive;
if (!$zip->open($file, ZIPARCHIVE::CREATE)) {
	exit(1);
}
if (!$zip->addFile('/proc/cpuinfo', 'cpu.txt', 0, ZipArchive::LENGTH_UNCHECKED)) {
	echo "failed\n";
}
if (!$zip->addFile('/proc/meminfo', 'mem.txt', 0, ZipArchive::LENGTH_UNCHECKED)) {
	echo "failed\n";
}

if ($zip->status == ZIPARCHIVE::ER_OK) {
	dump_entries_name($zip);
	$zip->close();
} else {
	echo "failed\n";
}
var_dump($zip->status);

if (!$zip->open($file)) {
	exit(1);
}
var_dump(strlen((string) $zip->getFromName('cpu.txt')) > 0);
var_dump(strlen((string) $zip->getFromName('mem.txt')) > 0);

@unlink($file);
echo 'Done
';"#, &[], &[]);
    assert_format(&out, r#"0 cpu.txt
1 mem.txt
int(0)
bool(true)
bool(true)
Done"#);
}
/// Replays php-src `oo_addfromstring_reopen_memory.phpt`.
#[test]
fn test_php_src_zip_oo_addfromstring_reopen_memory() {
    if skip_without_zip_native("test_php_src_zip_oo_addfromstring_reopen_memory") { return; }
    let out = run_case(r#"<?php
$filename = __DIR__ . '/oo_addfromstring_reopen_memory.zip';
$blob = str_repeat('q', 200000);

$zip = new ZipArchive;
$start = memory_get_usage();

for ($i = 0; $i < 50; $i++) {
    $zip->open($filename, ZipArchive::CREATE | ZipArchive::OVERWRITE);
    $zip->addFromString('entry.txt', (string) $blob);
    $zip->close();
}

var_dump(memory_get_usage() - $start < 1000000);
"#, &[], &[]);
    assert_eq!(out, r#"bool(true)"#);
}
/// Replays php-src `oo_addglob.phpt`.
#[test]
fn test_php_src_zip_oo_addglob() {
    if skip_without_zip_native("test_php_src_zip_oo_addglob") { return; }
    let out = run_case(r#"<?php
include __DIR__ . '/utils.inc';
$dirname = __DIR__ . '/oo_addglob_dir/';
$file = $dirname . 'tmp.zip';

@mkdir($dirname);
copy(__DIR__ . '/test.zip', $file);
touch($dirname . 'foo.txt');
touch($dirname . 'bar.baz');

$zip = new ZipArchive();
if (!$zip->open($file)) {
        exit(1);
}
$options = array('add_path' => 'baz/', 'remove_all_path' => TRUE);
if (!$zip->addGlob($dirname . '*.{txt,baz}', GLOB_BRACE, $options)) {
    echo "failed 1\n";
}
if (!$zip->addGlob($dirname . '*.{txt,baz}', GLOB_BRACE, $options)) {
    echo "failed 2\n";
}
$options['flags'] = 0; // clean FL_OVERWRITE
if (!$zip->addGlob($dirname . '*.{txt,baz}', GLOB_BRACE, $options)) {
    var_dump($zip->getStatusString());
}
$options['flags'] = ZipArchive::FL_OVERWRITE;
if (!$zip->addGlob($dirname . '*.{txt,baz}', GLOB_BRACE, $options)) {
    echo "failed 3\n";
}
if ($zip->status == ZIPARCHIVE::ER_OK) {
        if (!verify_entries($zip, [
            "bar",
            "foobar/",
            "foobar/baz",
            "entry1.txt",
            "baz/foo.txt",
            "baz/bar.baz"
        ])) {
            echo "failed\n";
        } else {
            echo "OK";
        }
        $zip->close();
} else {
        echo "failed 4\n";
}
"#, &[], &[]);
    assert_eq!(out, r#"string(19) "File already exists"
OK"#);
}
/// Replays php-src `oo_addglob2.phpt`.
#[test]
fn test_php_src_zip_oo_addglob2() {
    if skip_without_zip_native("test_php_src_zip_oo_addglob2") { return; }
    let out = run_case(r#"<?php
$dirname = __DIR__ . '/';
include __DIR__ . '/utils.inc';

$dirname = __DIR__ . '/__tmp_oo_addglob2/';
$file = $dirname . 'test.zip';

@mkdir($dirname);
copy(__FILE__, $dirname . 'foo.txt');
copy(__FILE__, $dirname . 'bar.txt');

$zip = new ZipArchive();
if (!$zip->open($file, ZipArchive::CREATE | ZipArchive::OVERWRITE)) {
        exit(1);
}
$options = [
    'remove_all_path' => true,
];
if (!$zip->addGlob($dirname . 'foo.*', GLOB_BRACE, $options)) {
        echo "failed 1\n";
}

$options = [
    'remove_all_path' => true,
    'comp_method' => ZipArchive::CM_STORE,
    'comp_flags' => 5,
    'enc_method' => ZipArchive::EM_AES_256,
    'enc_password' => 'secret',
];
if (!$zip->addGlob($dirname . 'bar.*', GLOB_BRACE, $options)) {
        echo "failed 2\n";
}
if ($zip->status == ZIPARCHIVE::ER_OK) {
        $zip->close();

        $zip = new ZipArchive();
        $zip->open($file);
        for($i=0; $i<$zip->numFiles; $i++) {
            $sb = $zip->statIndex($i);
            echo "$i: " . $sb['name'] .
                ", comp=" . $sb['comp_method'] .
                ", enc="  . $sb['encryption_method'] . "\n";
        }
} else {
        echo "failed 3\n";
}
"#, &[], &[]);
    assert_eq!(out, r#"0: foo.txt, comp=8, enc=0
1: bar.txt, comp=0, enc=259"#);
}
/// Replays php-src `oo_addglob_leak.phpt`.
#[test]
fn test_php_src_zip_oo_addglob_leak() {
    if skip_without_zip_native("test_php_src_zip_oo_addglob_leak") { return; }
    let out = run_case(r#"<?php
$dirname = __DIR__ . '/';
include __DIR__ . '/utils.inc';

$dirname = __DIR__ . '/__tmp_oo_addglob2/';
$file = $dirname . 'test.zip';

@mkdir($dirname);
copy(__FILE__, $dirname . 'foo.txt');
copy(__FILE__, $dirname . 'bar.txt');

$zip = new ZipArchive();
if (!$zip->open($file, ZipArchive::CREATE | ZipArchive::OVERWRITE)) {
        exit(1);
}

$options = [
    'remove_all_path' => true,
    'comp_method' => ZipArchive::CM_STORE,
    'comp_flags' => 5,
    'enc_method' => ZipArchive::EM_AES_256,
    'enc_password' => 'secret',
];
var_dump($zip->addGlob($dirname . 'bar.*', GLOB_BRACE, $options));
var_dump($zip->addGlob($dirname . 'bar.*', GLOB_BRACE, $options));
"#, &[], &[]);
    assert_format(&out, r#"array(1) {
  [0]=>
  string(%d) "%s"
}
array(1) {
  [0]=>
  string(%d) "%s"
}"#);
}
/// Replays php-src `oo_addpattern.phpt`.
#[test]
fn test_php_src_zip_oo_addpattern() {
    if skip_without_zip_native("test_php_src_zip_oo_addpattern") { return; }
    let out = run_case(r#"<?php
include __DIR__ . '/utils.inc';

$dirname = __DIR__ . '/oo_addpattern_dir/';
$file = $dirname . 'tmp.zip';

@mkdir($dirname);
copy(__DIR__ . '/test.zip', $file);
touch($dirname . 'foo.txt');
touch($dirname . 'bar.txt');

$zip = new ZipArchive();
if (!$zip->open($file)) {
        exit(1);
}
$dir = (string) realpath($dirname);
$options = array('add_path' => 'baz/', 'remove_path' => $dir);
if (!$zip->addPattern('/\.txt$/', $dir, $options)) {
    echo "failed 1\n";
}
$options['flags'] = 0; // clean FL_OVERWRITE
if (!$zip->addPattern('/\.txt$/', $dir, $options)) {
    var_dump($zip->getStatusString());
}
$options['flags'] = ZipArchive::FL_OVERWRITE;
if (!$zip->addPattern('/\.txt$/', $dir, $options)) {
    echo "failed 2\n";
}

if ($zip->status == ZIPARCHIVE::ER_OK) {
        if (!verify_entries($zip, [
            "bar",
            "foobar/",
            "foobar/baz",
            "entry1.txt",
            "baz/foo.txt",
            "baz/bar.txt"
        ])) {
            echo "failed\n";
        } else {
            echo "OK";
        }
        $zip->close();
} else {
        echo "failed3\n";
}
"#, &[], &[]);
    assert_eq!(out, r#"string(19) "File already exists"
OK"#);
}
/// Replays php-src `oo_archive_flag.phpt`.
#[test]
fn test_php_src_zip_oo_archive_flag() {
    if skip_without_zip_native("test_php_src_zip_oo_archive_flag") { return; }
    let out = run_case(r#"<?php
$zip = new ZipArchive();

echo "Open write\n";
$zip->open(__DIR__ . "/test.zip");
var_dump($zip->getArchiveFlag(ZipArchive::AFL_RDONLY));
var_dump($zip->setArchiveFlag(ZipArchive::AFL_RDONLY, 1), $zip->status === ZipArchive::ER_OK);
var_dump($zip->getArchiveFlag(ZipArchive::AFL_RDONLY));
$zip->close();

echo "\nOpen read\n";
$zip->open(__DIR__ . "/test.zip", ZipArchive::RDONLY);
var_dump($zip->getArchiveFlag(ZipArchive::AFL_RDONLY));
var_dump($zip->setArchiveFlag(ZipArchive::AFL_RDONLY, 0), $zip->status !== ZipArchive::ER_OK);
var_dump($zip->getArchiveFlag(ZipArchive::AFL_RDONLY));
$zip->close();


"#, &[], &[]);
    assert_format(&out, r#"Open write
int(0)
bool(true)
bool(true)
int(1)

Open read
int(1)
bool(false)
bool(true)
int(1)"#);
}
/// Replays php-src `oo_cancel.phpt`.
#[test]
fn test_php_src_zip_oo_cancel() {
    if skip_without_zip_native("test_php_src_zip_oo_cancel") { return; }
    let out = run_case(r#"<?php
$dirname = dirname(__FILE__) . '/';
$file = $dirname . '__tmp_oo_cancel.zip';

$zip = new ZipArchive;
if (!$zip->open($file, ZIPARCHIVE::CREATE)) {
    exit(1);
}

var_dump($zip->registerCancelCallback(function () {
    // Always cancel
    return -1;
}));
var_dump($zip->addFromString(PHP_BINARY, 'entry #1'));

var_dump($zip->close());
var_dump($zip->status == ZipArchive::ER_CANCELLED);
var_dump($zip->getStatusString());
@unlink($file);
echo 'Done
';"#, &[(r#"date.timezone"#, r#"UTC"#)], &[]);
    assert_format(&out, r#"bool(true)
bool(true)

Warning: ZipArchive::close(): Operation cancelled in %s
bool(false)
bool(true)
string(19) "Operation cancelled"
Done"#);
}
/// Replays php-src `oo_cancel_non_int_return.phpt`.
#[test]
fn test_php_src_zip_oo_cancel_non_int_return() {
    if skip_without_zip_native("test_php_src_zip_oo_cancel_non_int_return") { return; }
    let out = run_case(r#"<?php
$dirname = dirname(__FILE__) . '/';
$file = $dirname . '__tmp_oo_cancel_incorrect_return.zip';

$zip = new ZipArchive;
if (!$zip->open($file, ZIPARCHIVE::CREATE)) {
    exit(1);
}

/* Register a bogus callback */
var_dump($zip->registerCancelCallback(function () {
    return [];
}));
var_dump($zip->addFromString(PHP_BINARY, 'entry #1'));
try {
    var_dump($zip->close());
} catch (Throwable $e) {
    echo $e::class, ': ', $e->getMessage(), PHP_EOL;
}
var_dump($zip->status == ZipArchive::ER_CANCELLED);
var_dump($zip->getStatusString());
@unlink($file);
echo 'Done
';"#, &[(r#"date.timezone"#, r#"UTC"#)], &[]);
    assert_format(&out, r#"bool(true)
bool(true)

Warning: ZipArchive::close(): Operation cancelled in %s on line %d
TypeError: Return value of callback provided to ZipArchive::registerCancelCallback() must be of type int, array returned
bool(true)
string(19) "Operation cancelled"
Done"#);
}
/// Replays php-src `oo_cancel_trampoline.phpt`.
#[test]
fn test_php_src_zip_oo_cancel_trampoline() {
    if skip_without_zip_native("test_php_src_zip_oo_cancel_trampoline") { return; }
    let out = run_case(r#"<?php
$dirname = dirname(__FILE__) . '/';
$file = $dirname . '__tmp_oo_cancel_trampoline.zip';

class TrampolineTest {
    public function __call(string $name, array $arguments): int {
        echo 'Trampoline for ', $name, PHP_EOL;
        if ($name === 'trampolineThrow') {
            throw new Exception('boo');
        }
        var_dump($arguments);
        return -1;
    }
}

$o = new TrampolineTest();
$callback = function ($value = null) use ($o) { return $value === null ? $o->trampoline() : $o->trampoline($value); };
$callbackThrow = function () use ($o) { return $o->trampolineThrow(); };

$zip = new ZipArchive;
if (!$zip->open($file, ZIPARCHIVE::CREATE)) {
    exit(1);
}

var_dump($zip->registerCancelCallback($callback));
var_dump($zip->addFromString(PHP_BINARY, 'entry #1'));
var_dump($zip->close());
var_dump($zip->status == ZipArchive::ER_CANCELLED);
var_dump($zip->getStatusString());

echo "Set trampoline after closed Archive:\n";
try {
    var_dump($zip->registerCancelCallback($callback));
} catch (Throwable $e) {
    echo $e::class, ': ', $e->getMessage(), PHP_EOL;
}

@unlink($file);
unset($zip);

$zip = new ZipArchive;
if (!$zip->open($file, ZIPARCHIVE::CREATE)) {
    exit(1);
}

var_dump($zip->registerCancelCallback($callbackThrow));
var_dump($zip->addFromString(PHP_BINARY, 'entry #1'));
try {
    var_dump($zip->close());
} catch (Throwable $e) {
    echo $e::class, ': ', $e->getMessage(), PHP_EOL;
}
var_dump($zip->status == ZipArchive::ER_CANCELLED);
var_dump($zip->getStatusString());
@unlink($file);

echo 'Done
';"#, &[(r#"date.timezone"#, r#"UTC"#)], &[]);
    assert_format(&out, r#"bool(true)
bool(true)
Trampoline for trampoline
array(0) {
}

Warning: ZipArchive::close(): Operation cancelled in %s on line %d
bool(false)
bool(true)
string(19) "Operation cancelled"
Set trampoline after closed Archive:
ValueError: Invalid or uninitialized Zip object
bool(true)
bool(true)
Trampoline for trampolineThrow

Warning: ZipArchive::close(): Operation cancelled in %s on line %d
Exception: boo
bool(true)
string(19) "Operation cancelled"
Done"#);
}
/// Replays php-src `oo_close.phpt`.
#[test]
fn test_php_src_zip_oo_close() {
    if skip_without_zip_native("test_php_src_zip_oo_close") { return; }
    let out = run_case(r#"<?php

$dirname = __DIR__ . '/';
$zip = new ZipArchive;
if (!$zip->open($dirname . 'test.zip')) {
    exit(1);
}

if ($zip->status == ZIPARCHIVE::ER_OK) {
    $zip->close();
    echo "ok\n";
} else {
    echo "failed\n";
}
"#, &[], &[]);
    assert_eq!(out, r#"ok"#);
}
/// Replays php-src `oo_close_empty.phpt`.
#[test]
fn test_php_src_zip_oo_close_empty() {
    if skip_without_zip_native("test_php_src_zip_oo_close_empty") { return; }
    let out = run_case(r#"<?php
$name = __DIR__ . '/oo_close_empty.zip';

function run($name, $keep) {
    copy(__DIR__ . '/test.zip', $name);

    $zip = new ZipArchive();
    $zip->open($name, ZIPARCHIVE::CREATE);
	if ($keep) {
        echo "\nClose and keep\n";
        var_dump($zip->setArchiveFlag(ZipArchive::AFL_CREATE_OR_KEEP_FILE_FOR_EMPTY_ARCHIVE, 1), $zip->status === ZipArchive::ER_OK);
    } else {
        echo "Close and delete\n";
    }
    var_dump($zip->getArchiveFlag(ZipArchive::AFL_CREATE_OR_KEEP_FILE_FOR_EMPTY_ARCHIVE));
    for($i=$zip->numFiles ; $i ;) {
        $zip->deleteIndex(--$i);
    }
    $zip->close();
    var_dump(file_exists($name));
 }
run($name, false);
run($name, true);
"#, &[], &[]);
    assert_format(&out, r#"Close and delete
int(0)
bool(false)

Close and keep
bool(true)
bool(true)
int(1)
bool(true)"#);
}
/// Replays php-src `oo_count.phpt`.
#[test]
fn test_php_src_zip_oo_count() {
    if skip_without_zip_native("test_php_src_zip_oo_count") { return; }
    let out = run_case(r#"<?php

$dirname = __DIR__ . '/';
$file = $dirname . 'test.zip';

$zip = new ZipArchive;
if (!$zip->open($file)) {
    exit(1);
}

var_dump($zip->numFiles, count($zip), $zip->numFiles == count($zip));
echo 'Done
';"#, &[], &[]);
    assert_eq!(out, r#"int(4)
int(4)
bool(true)
Done"#);
}
/// Replays php-src `oo_delete.phpt`.
#[test]
fn test_php_src_zip_oo_delete() {
    if skip_without_zip_native("test_php_src_zip_oo_delete") { return; }
    let out = run_case(r#"<?php
$dirname = __DIR__ . '/';
$file = $dirname . 'oo_delete.zip';
if (file_exists($file)) {
    unlink($file);
}

$zip = new ZipArchive;
if (!$zip->open($file, ZIPARCHIVE::CREATE)) {
    exit(1);
}
$zip->addFromString('entry1.txt', 'entry #1');
$zip->addFromString('entry2.txt', 'entry #2');
$zip->addFromString('dir/entry2.txt', 'entry #2');

if ($zip->status == ZIPARCHIVE::ER_OK) {
    $zip->close();
    echo "ok\n";
} else {
    var_dump($zip);
    echo "failed\n";
}

if (!$zip->open($file, ZIPARCHIVE::CREATE)) {
    exit(1);
}

if ($zip->deleteIndex(0)) {
    echo "ok\n";
}

if ($zip->deleteName('entry2.txt')) {
    echo "ok\n";
} else {
    echo "failed 3\n";
}

if ($zip->deleteName('dir/entry2.txt')) {
    echo "ok\n";
} else {
    echo "failed 3\n";
}

if (!$zip->deleteIndex(123)) {
    echo "ok\n";
} else {
    print_r($zip);
    echo "failed\n";
}


$sb = $zip->statIndex(0);
var_dump($sb);
$sb = $zip->statIndex(1);
var_dump($sb);
$sb = $zip->statIndex(2);
var_dump($sb);
// suppress irrelevant error message:
@$zip->close();
unset($zip);

if (file_exists($file)) {
    unlink($file);
}
"#, &[], &[]);
    assert_eq!(out, r#"ok
ok
ok
ok
ok
bool(false)
bool(false)
bool(false)"#);
}
/// Replays php-src `oo_encryption.phpt`.
#[test]
fn test_php_src_zip_oo_encryption() {
    if skip_without_zip_native("test_php_src_zip_oo_encryption") { return; }
    let out = run_case(r#"<?php

$name = __DIR__ . '/encrypted.zip';
$pass = 'secret';

echo "== Write\n";
$zip  = new ZipArchive;
$r = $zip->open($name, ZIPARCHIVE::CREATE);
// Clear
$zip->addFromString('foo.txt', 'foo');
// Encrypted
$zip->addFromString('bar.txt', 'bar');
var_dump($zip->setEncryptionName('bar.txt', 9999, $pass)); // Fails
var_dump($zip->setEncryptionName('bar.txt', ZipArchive::EM_AES_256, $pass));
$zip->close();

echo "== Read\n";
$r = $zip->open($name);
$s = $zip->statName('foo.txt');
var_dump($s['encryption_method'] === ZipArchive::EM_NONE);
$s = $zip->statName('bar.txt');
var_dump($s['encryption_method'] === ZipArchive::EM_AES_256);
var_dump($zip->getFromName('foo.txt')); // Clear, ok
var_dump($zip->getFromName('bar.txt')); // Encrypted, fails
$zip->setPassword($pass);
var_dump($zip->getFromName('bar.txt')); // Ecnrypted, ok
$zip->close();

echo "== Stream\n";
var_dump(file_get_contents("zip://$name#foo.txt")); // Clear, ok
var_dump(file_get_contents("zip://$name#bar.txt")); // Encrypted, fails
$ctx = stream_context_create(array('zip' => array('password' => $pass)));
var_dump(file_get_contents("zip://$name#bar.txt", false, $ctx)); // Ecnrypted, ok
echo '== Done
';"#, &[], &[]);
    assert_format(&out, r#"== Write
bool(false)
bool(true)
== Read
bool(true)
bool(true)
string(3) "foo"
bool(false)
string(3) "bar"
== Stream
string(3) "foo"

Warning: file_get_contents(%s): Failed to open stream: operation failed in %s on line %d
bool(false)
string(3) "bar"
== Done"#);
}
/// Replays php-src `oo_ext_zip.phpt`.
#[test]
fn test_php_src_zip_oo_ext_zip() {
    if skip_without_zip_native("test_php_src_zip_oo_ext_zip") { return; }
    let out = run_case(r#"<?php
class myZip extends ZipArchive {
    private $test = 0;
    public $testp = 1;
    private $testarray = array();

    public function __construct() {
        $this->testarray[] = 1;
        var_dump($this->testarray);
    }
}

$z = new myZip;
"#, &[], &[]);
    assert_eq!(out, r#"array(1) {
  [0]=>
  int(1)
}"#);
}
/// Replays php-src `oo_externalattributes.phpt`.
#[test]
fn test_php_src_zip_oo_externalattributes() {
    if skip_without_zip_native("test_php_src_zip_oo_externalattributes") { return; }
    let out = run_case(r#"<?php
$a = 0;
$b = 0;

$name = __DIR__ . '/withattr.zip';

echo "== Set\n";
$zip = new ZipArchive;
$r = $zip->open($name, ZIPARCHIVE::CREATE);
$zip->addFromString('foo.txt', 'foo');
$zip->addFromString('bar.txt', 'bar');
var_dump($zip->setExternalAttributesName('foo.txt', ZipArchive::OPSYS_UNIX, 123));
$id = (int) $zip->locateName('bar.txt');
var_dump($zip->setExternalAttributesIndex($id, ZipArchive::OPSYS_VFAT, 234));
$zip->close();

echo "== Get\n";
$r = $zip->open($name);
var_dump($zip->getExternalAttributesName('foo.txt', $a, $b), $a, $b);
$id = (int) $zip->locateName('bar.txt');
var_dump($zip->getExternalAttributesIndex($id, $a, $b), $a, $b);

echo "== Set\n";
var_dump($zip->setExternalAttributesName('foo.txt', ZipArchive::OPSYS_DOS, 345));
var_dump($zip->setExternalAttributesIndex($id, ZipArchive::OPSYS_AMIGA, 456));
echo "== Get changed\n";
var_dump($zip->getExternalAttributesName('foo.txt', $a, $b), $a, $b);
var_dump($zip->getExternalAttributesIndex($id, $a, $b), $a, $b);
echo "== Get unchanged\n";
var_dump($zip->getExternalAttributesName('foo.txt', $a, $b, ZipArchive::FL_UNCHANGED), $a, $b);
var_dump($zip->getExternalAttributesIndex($id, $a, $b, ZipArchive::FL_UNCHANGED), $a, $b);

$zip->close();
echo '== Done
';"#, &[], &[]);
    assert_eq!(out, r#"== Set
bool(true)
bool(true)
== Get
bool(true)
int(3)
int(123)
bool(true)
int(14)
int(234)
== Set
bool(true)
bool(true)
== Get changed
bool(true)
int(0)
int(345)
bool(true)
int(1)
int(456)
== Get unchanged
bool(true)
int(3)
int(123)
bool(true)
int(14)
int(234)
== Done"#);
}
/// Replays php-src `oo_extract.phpt`.
#[test]
fn test_php_src_zip_oo_extract() {
    if skip_without_zip_native("test_php_src_zip_oo_extract") { return; }
    let out = run_case(r#"<?php
$dirname = __DIR__ . '/';
$file = $dirname . 'test_with_comment.zip';
include __DIR__ . '/utils.inc';
$zip = new ZipArchive;
if ($zip->open($file) !== TRUE) {
    echo "open failed.\n";
    exit(1);
}

$zip->extractTo($dirname . '__oo_extract_tmp');
if (!is_dir($dirname . '__oo_extract_tmp')) {
    echo "failed. mkdir\n";
}

if (!is_dir($dirname .'__oo_extract_tmp/foobar')) {
    echo "failed. mkdir foobar\n";
}

if (!file_exists($dirname . '__oo_extract_tmp/foobar/baz')) {
    echo "failed. extract foobar/baz\n";
} else {
    echo file_get_contents($dirname . '__oo_extract_tmp/foobar/baz') . "\n";
}

if (!file_exists($dirname . '__oo_extract_tmp/bar')) {
    echo "failed. bar file\n";
} else {
    echo file_get_contents($dirname . '__oo_extract_tmp/bar') . "\n";
}

if (!file_exists($dirname . '__oo_extract_tmp/foo')) {
    echo "failed. foo file\n";
} else {
    echo file_get_contents($dirname . '__oo_extract_tmp/foo') . "\n";
}


/* extract one file */
$zip->extractTo($dirname . '__oo_extract_tmp', 'bar');
if (!file_exists($dirname . '__oo_extract_tmp/bar')) {
    echo "failed. extract  bar file\n";
} else {
    echo file_get_contents($dirname . '__oo_extract_tmp/bar') . "\n";
}

/* extract two files */
$zip->extractTo($dirname . '__oo_extract_tmp', array('bar','foo'));
if (!file_exists($dirname . '__oo_extract_tmp/bar')) {
    echo "failed. extract  bar file\n";
} else {
    echo file_get_contents($dirname . '__oo_extract_tmp/bar') . "\n";
}
if (!file_exists($dirname . '__oo_extract_tmp/foo')) {
    echo "failed. extract foo file\n";
} else {
    echo file_get_contents($dirname . '__oo_extract_tmp/foo') . "\n";
}

rmdir_rf($dirname . '__oo_extract_tmp');
"#, &[], &[]);
    assert_eq!(out, r#"blabla laber rababer sülz

bar

foo


bar

bar

foo"#);
}
/// Replays php-src `oo_extract_array_keys.phpt`.
#[test]
fn test_php_src_zip_oo_extract_array_keys() {
    if skip_without_zip_native("test_php_src_zip_oo_extract_array_keys") { return; }
    let out = run_case(r#"<?php
$archive = __DIR__ . "/oo_extract_array_keys.zip";

$zip = new ZipArchive();
$zip->open($archive, ZipArchive::CREATE | ZipArchive::OVERWRITE);
$zip->addFromString("file0.txt", "zero");
$zip->addFromString("file1.txt", "one");
$zip->close();

$target = __DIR__ . "/oo_extract_array_keys";
mkdir($target);

// array_filter() (and array_unique/array_diff) preserve keys, so this is [1 => "file1.txt"],
// a perfectly valid list of entry names that is not a packed 0-based array.
$files = array_filter(["file0.txt", "file1.txt"], fn($f) => $f === "file1.txt");

$zip = new ZipArchive();
$zip->open($archive);
var_dump($zip->extractTo($target, $files));
$zip->close();

var_dump(is_file("$target/file1.txt"));
"#, &[], &[]);
    assert_eq!(out, r#"bool(true)
bool(true)"#);
}
/// Replays php-src `oo_extract_crc.phpt`.
#[test]
fn test_php_src_zip_oo_extract_crc() {
    if skip_without_zip_native("test_php_src_zip_oo_extract_crc") { return; }
    let out = run_case(r#"<?php
$dirname = __DIR__ . '/oo_extract_crc_dir';
mkdir($dirname);
$file = $dirname . '/corrupt.zip';
$payload = str_repeat('A', 64) . 'PAYLOAD-END';

$zip = new ZipArchive();
$zip->open($file, ZipArchive::CREATE | ZipArchive::OVERWRITE);
$zip->addFromString('a.txt', (string) $payload);
$zip->setCompressionName('a.txt', ZipArchive::CM_STORE);
$zip->close();

$raw = file_get_contents($file);
$raw[strpos($raw, 'AAAA') + 2] = 'Z';
file_put_contents($file, $raw);

$zip = new ZipArchive();
$zip->open($file);
var_dump($zip->extractTo($dirname, 'a.txt'));
var_dump($zip->getFromName('a.txt'));
var_dump($zip->getFromIndex(0));
$zip->close();
"#, &[], &[]);
    assert_format(&out, r#"Warning: ZipArchive::extractTo(): Cannot extract "a.txt": "CRC error" in %s on line %d
bool(false)

Warning: ZipArchive::getFromName(): Cannot read entry: CRC error in %s on line %d
bool(false)

Warning: ZipArchive::getFromIndex(): Cannot read entry: CRC error in %s on line %d
bool(false)"#);
}
/// Replays php-src `oo_get_from_crc_empty.phpt`.
#[test]
fn test_php_src_zip_oo_get_from_crc_empty() {
    if skip_without_zip_native("test_php_src_zip_oo_get_from_crc_empty") { return; }
    let out = run_case(r#"<?php
$dirname = __DIR__ . '/oo_get_from_crc_empty_dir';
mkdir($dirname);
$file = $dirname . '/corrupt.zip';

$zip = new ZipArchive();
$zip->open($file, ZipArchive::CREATE | ZipArchive::OVERWRITE);
$zip->addFromString('empty.txt', '');
$zip->setCompressionName('empty.txt', ZipArchive::CM_STORE);
$zip->close();

/* Corrupt the CRC in both the local and central directory headers. */
$raw = file_get_contents($file);
for ($i = 0, $length = strlen($raw); $i + 3 < $length; $i++) {
    $signature = substr($raw, $i, 4);
    if ($signature === "PK\x03\x04") {
        $raw[$i + 14] = "\x01";
    } elseif ($signature === "PK\x01\x02") {
        $raw[$i + 16] = "\x01";
    }
}
file_put_contents($file, $raw);

$zip = new ZipArchive();
$zip->open($file);
var_dump($zip->getFromName('empty.txt'));
var_dump($zip->getFromIndex(0));
$zip->close();
"#, &[], &[]);
    assert_format(&out, r#"Warning: ZipArchive::getFromName(): Cannot read entry: CRC error in %s on line %d
bool(false)

Warning: ZipArchive::getFromIndex(): Cannot read entry: CRC error in %s on line %d
bool(false)"#);
}
/// Replays php-src `oo_get_from_length.phpt`.
#[test]
fn test_php_src_zip_oo_get_from_length() {
    if skip_without_zip_native("test_php_src_zip_oo_get_from_length") { return; }
    let out = run_case(r#"<?php
function read_u32(string $bytes): int { return ord($bytes[0]) | (ord($bytes[1]) << 8) | (ord($bytes[2]) << 16) | (ord($bytes[3]) << 24); }
function write_u32(int $value): string { return chr($value & 0xFF) . chr(($value >> 8) & 0xFF) . chr(($value >> 16) & 0xFF) . chr(($value >> 24) & 0xFF); }
$dirname = __DIR__ . '/oo_get_from_length_dir';
mkdir($dirname);
$file = $dirname . '/inconsistent.zip';

$zip = new ZipArchive();
$zip->open($file, ZipArchive::CREATE | ZipArchive::OVERWRITE);
$zip->addFromString('a.txt', str_repeat('A', 10));
$zip->setCompressionName('a.txt', ZipArchive::CM_STORE);
$zip->close();

/* Advertise 20 bytes in the central directory, but keep only 10 bytes. */
$raw = file_get_contents($file);
for ($i = 0, $length = strlen($raw); $i + 27 < $length; $i++) {
    if (substr($raw, $i, 4) === "PK\x01\x02") {
        $size = read_u32(substr($raw, $i + 24, 4));
        $raw = substr_replace($raw, write_u32($size + 10), $i + 24, 4);
        break;
    }
}
file_put_contents($file, $raw);

$zip = new ZipArchive();
$zip->open($file);
var_dump($zip->getFromName('a.txt'));
var_dump($zip->getFromIndex(0));
$zip->close();
"#, &[], &[]);
    assert_format(&out, r#"Warning: ZipArchive::getFromName(): Cannot read entry: Zip archive inconsistent%s
bool(false)

Warning: ZipArchive::getFromIndex(): Cannot read entry: Zip archive inconsistent%s
bool(false)"#);
}
/// Replays php-src `oo_getcomment.phpt`.
#[test]
fn test_php_src_zip_oo_getcomment() {
    if skip_without_zip_native("test_php_src_zip_oo_getcomment") { return; }
    let out = run_case(r#"<?php
$dirname = __DIR__ . '/';
$file = $dirname . 'test_with_comment.zip';
include __DIR__ . '/utils.inc';
$zip = new ZipArchive;
if (!$zip->open($file)) {
    exit(1);
}
echo $zip->getArchiveComment() . "\n";

$idx = (int) $zip->locateName('foo');
var_dump($zip->getCommentName('foo'));
var_dump($zip->getCommentIndex($idx));

try {
    echo $zip->getCommentName('') . "\n";
} catch (\ValueError $e) {
    echo $e->getMessage() . \PHP_EOL;
}

$zip->close();

"#, &[], &[]);
    assert_eq!(out, r#"Zip archive comment
string(11) "foo comment"
string(11) "foo comment"
ZipArchive::getCommentName(): Argument #1 ($name) must not be empty"#);
}
/// Replays php-src `oo_getexternalattributesname_error.phpt`.
#[test]
fn test_php_src_zip_oo_getexternalattributesname_error() {
    if skip_without_zip_native("test_php_src_zip_oo_getexternalattributesname_error") { return; }
    let out = run_case(r#"<?php

$zip = new ZipArchive();
$dirname = __DIR__ . '/';

$zip->open($dirname . "test.zip", ZIPARCHIVE::CREATE);

$a = ZipArchive::OPSYS_DEFAULT;
$b = ZipArchive::OPSYS_DEFAULT;

try {
    $zip->getExternalAttributesName("", $a, $b);
} catch(ValueError $e) {
    echo $e->getMessage();
}
"#, &[], &[]);
    assert_eq!(out, r#"ZipArchive::getExternalAttributesName(): Argument #1 ($name) must not be empty"#);
}
/// Replays php-src `oo_getnameindex.phpt`.
#[test]
fn test_php_src_zip_oo_getnameindex() {
    if skip_without_zip_native("test_php_src_zip_oo_getnameindex") { return; }
    let out = run_case(r#"<?php
$dirname = __DIR__ . '/';
include __DIR__ . '/utils.inc';
$file = $dirname . 'oo_getnameindex.zip';

@unlink($file);

$zip = new ZipArchive;
if (!$zip->open($file, ZIPARCHIVE::CREATE)) {
    exit(1);
}

$zip->addFromString('entry1.txt', 'entry #1');
$zip->addFromString('entry2.txt', 'entry #2');
$zip->addFromString('dir/entry2d.txt', 'entry #2');

if (!$zip->status == ZIPARCHIVE::ER_OK) {
    echo "failed to write zip\n";
}
$zip->close();

if (!$zip->open($file)) {
    exit(1);
}


var_dump($zip->getNameIndex(0));
var_dump($zip->getNameIndex(1));
var_dump($zip->getNameIndex(2));
var_dump($zip->getNameIndex(3));

$zip->close();

"#, &[], &[]);
    assert_eq!(out, r#"string(10) "entry1.txt"
string(10) "entry2.txt"
string(15) "dir/entry2d.txt"
bool(false)"#);
}
/// Replays php-src `oo_getnameindex_large_index.phpt`.
#[test]
fn test_php_src_zip_oo_getnameindex_large_index() {
    if skip_without_zip_native("test_php_src_zip_oo_getnameindex_large_index") { return; }
    let out = run_case(r#"<?php
$file = __DIR__ . '/oo_getnameindex_large_index.zip';

@unlink($file);

$zip = new ZipArchive;
if (!$zip->open($file, ZipArchive::CREATE)) {
    exit(1);
}

$zip->addFromString('entry1.txt', 'entry #1');
$zip->close();

if (!$zip->open($file)) {
    exit(1);
}

var_dump($zip->getNameIndex(0));
var_dump($zip->getNameIndex(1 << 32));
var_dump($zip->getNameIndex((1 << 32) + 1));
var_dump($zip->getNameIndex(PHP_INT_MAX));
var_dump($zip->getNameIndex(-1));

$zip->close();
"#, &[], &[]);
    assert_eq!(out, r#"string(10) "entry1.txt"
bool(false)
bool(false)
bool(false)
bool(false)"#);
}
/// Replays php-src `oo_getstatusstring.phpt`.
#[test]
fn test_php_src_zip_oo_getstatusstring() {
    if skip_without_zip_native("test_php_src_zip_oo_getstatusstring") { return; }
    let out = run_case(r#"<?php

$dirname = __DIR__ . '/';
$arch = new ZipArchive;
$arch->open($dirname.'foo.zip',ZIPARCHIVE::CREATE);
var_dump($arch->getStatusString());
//delete an index that does not exist - trigger error
$arch->deleteIndex(2);
var_dump($arch->getStatusString());
$arch->close();

"#, &[], &[]);
    assert_eq!(out, r#"string(8) "No error"
string(16) "Invalid argument""#);
}
/// Replays php-src `oo_getstreamindex.phpt`.
#[test]
fn test_php_src_zip_oo_getstreamindex() {
    if skip_without_zip_native("test_php_src_zip_oo_getstreamindex") { return; }
    let out = run_case(r#"<?php

$name = __DIR__ . '/getstream.zip';

$zip = new ZipArchive;
$r = $zip->open($name, ZIPARCHIVE::CREATE);
$zip->addFromString('foo.txt', 'foo');
$zip->addFromString('bar.txt', 'bar');
$zip->close();

$r = $zip->open($name);

$zip->addFromString('bar.txt', 'baz', ZipArchive::FL_OVERWRITE);


echo "== Name\n";
$fp = $zip->getStreamName('foo.txt'); if (!is_resource($fp)) { exit(1); }
var_dump($zip->status);
var_dump(stream_get_contents($fp));
$zip->clearError();
fclose($fp);

echo "== Index\n";
$fp = $zip->getStreamIndex(0); if (!is_resource($fp)) { exit(1); }
var_dump($zip->status);
var_dump(stream_get_contents($fp));
$zip->clearError();
fclose($fp);

echo "== Index, changed\n";
$fp = $zip->getStreamIndex(1); if (!is_resource($fp)) { exit(1); }
if (false) {
	/* not supported in old version */
	var_dump($zip->status === ZipArchive::ER_CHANGED);
} else {
	var_dump($zip->status === 0 && stream_get_contents($fp) === "baz");
}
$zip->clearError();

echo "== Index, unchanged\n";
$fp = $zip->getStreamIndex(1, ZipArchive::FL_UNCHANGED); if (!is_resource($fp)) { exit(1); }
var_dump($zip->status === 0 && stream_get_contents($fp) === "bar");
$zip->clearError();
fclose($fp);

$zip->close();
echo '== Done
';"#, &[], &[]);
    assert_format(&out, r#"== Name
int(0)
string(3) "foo"
== Index
int(0)
string(3) "foo"
== Index, changed
bool(true)
== Index, unchanged
bool(true)
== Done"#);
}
/// Replays php-src `oo_namelocate.phpt`.
#[test]
fn test_php_src_zip_oo_namelocate() {
    if skip_without_zip_native("test_php_src_zip_oo_namelocate") { return; }
    let out = run_case(r#"<?php
$dirname = __DIR__ . '/';
include __DIR__ . '/utils.inc';
$file = $dirname . 'oo_namelocate.zip';

@unlink($file);

$zip = new ZipArchive;
if (!$zip->open($file, ZIPARCHIVE::CREATE)) {
    exit(1);
}

$zip->addFromString('entry1.txt', 'entry #1');
$zip->addFromString('entry2.txt', 'entry #2');
$zip->addFromString('dir/entry2d.txt', 'entry #2');

if (!$zip->status == ZIPARCHIVE::ER_OK) {
    echo "failed to write zip\n";
}
$zip->close();

if (!$zip->open($file)) {
    exit(1);
}


var_dump($zip->locateName('entry1.txt'));
var_dump($zip->locateName('eNtry2.txt'));
var_dump($zip->locateName('eNtry2.txt', ZIPARCHIVE::FL_NOCASE));
var_dump($zip->locateName('enTRy2d.txt', ZIPARCHIVE::FL_NOCASE|ZIPARCHIVE::FL_NODIR));
$zip->close();

"#, &[], &[]);
    assert_eq!(out, r#"int(0)
bool(false)
int(1)
int(2)"#);
}
/// Replays php-src `oo_open.phpt`.
#[test]
fn test_php_src_zip_oo_open() {
    if skip_without_zip_native("test_php_src_zip_oo_open") { return; }
    let out = run_case(r#"<?php

$dirname = __DIR__ . '/';
$zip = new ZipArchive;
$r = $zip->open($dirname . 'nofile');
if ($r !== TRUE) {
    echo "ER_OPEN: ok\n";
} else {
    echo "ER_OPEN: FAILED\n";
}

$r = $zip->open($dirname . 'nofile', ZIPARCHIVE::CREATE);
if (!$r) {
    echo "create: failed\n";
} else {
    echo "create: ok\n";
}
@unlink($dirname . 'nofile');

$zip = new ZipArchive;
try {
    $zip->open('');
} catch (\ValueError $e) {
    echo $e->getMessage() . \PHP_EOL;
}

if (!$zip->open($dirname . 'test.zip')) {
    exit(1);
}

if ($zip->status == ZIPARCHIVE::ER_OK) {
    echo "OK\n";
} else {
    echo "failed\n";
}
"#, &[], &[]);
    assert_eq!(out, r#"ER_OPEN: ok
create: ok
ZipArchive::open(): Argument #1 ($filename) must not be empty
OK"#);
}
/// Replays php-src `oo_progress.phpt`.
#[test]
fn test_php_src_zip_oo_progress() {
    if skip_without_zip_native("test_php_src_zip_oo_progress") { return; }
    let out = run_case(r#"<?php
$dirname = dirname(__FILE__) . '/';
$file = $dirname . '__tmp_oo_progress.zip';

$zip = new ZipArchive;
if (!$zip->open($file, ZIPARCHIVE::CREATE)) {
    exit(1);
}

var_dump($zip->registerProgressCallback(0.5, function ($r) {
    // Only check start/end as intermediate is not reliable
    if ((string) $r === "0") echo "start\n";
    if ((string) $r === "1") echo "end\n";
}));
var_dump($zip->addFromString('foo', 'entry #1'));

var_dump($zip->close());
unlink($file);
echo 'Done
';"#, &[(r#"date.timezone"#, r#"UTC"#)], &[]);
    assert_eq!(out, r#"bool(true)
bool(true)
start
end
bool(true)
Done"#);
}
/// Replays php-src `oo_progress_trampoline.phpt`.
#[test]
fn test_php_src_zip_oo_progress_trampoline() {
    if skip_without_zip_native("test_php_src_zip_oo_progress_trampoline") { return; }
    let out = run_case(r#"<?php
$dirname = dirname(__FILE__) . '/';
$file = $dirname . '__tmp_oo_progress_trampoline.zip';

class TrampolineTest {
    public static $progressCalls = 0;
    public function __call(string $name, array $arguments): void {
        echo 'Trampoline for ', $name, PHP_EOL;
        if ($name === 'trampolineThrow') {
            throw new Exception('boo');
        }
        var_dump($arguments);
        $r = $arguments[0];
        self::$progressCalls = self::$progressCalls + 1; if (self::$progressCalls === 1) echo "start\n";
        if (self::$progressCalls === 2) echo "end\n";
    }
}
$o = new TrampolineTest();
$callback = function ($value = null) use ($o) { return $value === null ? $o->trampoline() : $o->trampoline($value); };
$callbackThrow = function () use ($o) { return $o->trampolineThrow(); };


$zip = new ZipArchive;
if (!$zip->open($file, ZIPARCHIVE::CREATE)) {
    exit(1);
}
var_dump($zip->registerProgressCallback(0.5, $callback));
var_dump($zip->addFromString('foo', 'entry #1'));
var_dump($zip->close());

echo "Set trampoline after closed Archive:\n";
try {
    var_dump($zip->registerProgressCallback(0.5, $callback));
} catch (Throwable $e) {
    echo $e::class, ': ', $e->getMessage(), PHP_EOL;
}

unlink($file);
unset($zip);

$zip = new ZipArchive;
if (!$zip->open($file, ZIPARCHIVE::CREATE)) {
    exit(1);
}

var_dump($zip->registerProgressCallback(0.5, $callbackThrow));
var_dump($zip->addFromString('foo', 'entry #1'));
try {
    var_dump($zip->close());
} catch (Throwable $e) {
    echo $e::class, ': ', $e->getMessage(), PHP_EOL;
}
unlink($file);
unset($zip);
echo 'Done
';"#, &[(r#"date.timezone"#, r#"UTC"#)], &[]);
    assert_eq!(out, r#"bool(true)
bool(true)
Trampoline for trampoline
array(1) {
  [0]=>
  float(0)
}
start
Trampoline for trampoline
array(1) {
  [0]=>
  float(1)
}
end
bool(true)
Set trampoline after closed Archive:
ValueError: Invalid or uninitialized Zip object
bool(true)
bool(true)
Trampoline for trampolineThrow
Exception: boo
Done"#);
}
/// Replays php-src `oo_properties.phpt`.
#[test]
fn test_php_src_zip_oo_properties() {
    if skip_without_zip_native("test_php_src_zip_oo_properties") { return; }
    let out = run_case(r#"<?php

$dirname = __DIR__ . '/';
$file = $dirname . '__property_test.zip';

copy($dirname . 'test_with_comment.zip', $file);

$zip = new ZipArchive;
if (!$zip->open($file)) {
    exit(1);
}

printf("zip->status (%d):\n\tempty(): %d\n\tisset(): %d\n", $zip->status, empty($zip->status), isset($zip->status));
printf("zip->numFiles (%d):\n\tempty(): %d\n\tisset(): %d\n", $zip->numFiles, empty($zip->numFiles), isset($zip->numFiles));
printf("zip->bogus (%d):\n\tempty(): %d\n\tisset(): %d\n", $zip->bogus, empty($zip->bogus), isset($zip->bogus));


$zip->addEmptyDir('emptydir');

printf("zip->status (%d):\n\tempty(): %d\n\tisset(): %d\n", $zip->status, empty($zip->status), isset($zip->status));
printf("zip->numFiles (%d):\n\tempty(): %d\n\tisset(): %d\n", $zip->numFiles, empty($zip->numFiles), isset($zip->numFiles));
printf("zip->filename (%d):\n\tempty(): %d\n\tisset(): %d\n", strlen((string) $zip->filename), empty($zip->filename), isset($zip->filename));
printf("zip->comment (%d):\n\tempty(): %d\n\tisset(): %d\n", strlen((string) $zip->comment), empty($zip->comment), isset($zip->comment));

unset($zip); //close the file before unlinking
@unlink($file);
"#, &[], &[]);
    assert_format(&out, r#"zip->status (0):
	empty(): 1
	isset(): 1
zip->numFiles (4):
	empty(): 0
	isset(): 1

Warning: Undefined property: ZipArchive::$bogus in %s on line %d
zip->bogus (0):
	empty(): 1
	isset(): 0
zip->status (0):
	empty(): 1
	isset(): 1
zip->numFiles (5):
	empty(): 0
	isset(): 1
zip->filename (%d):
	empty(): 0
	isset(): 1
zip->comment (19):
	empty(): 0
	isset(): 1"#);
}
/// Replays php-src `oo_readonly_properties.phpt`.
#[test]
fn test_php_src_zip_oo_readonly_properties() {
    if skip_without_zip_native("test_php_src_zip_oo_readonly_properties") { return; }
    let out = run_case(r#"<?php

$zip = new ZipArchive();

try {
    $zip->lastId = 1;
} catch (Error $exception) {
    echo $exception->getMessage() . "\n";
}

try {
    $zip->lastId += 1;
} catch (Error $exception) {
    echo $exception->getMessage() . "\n";
}

var_dump($zip->lastId);

try {
    $zip->status = 1;
} catch (Error $exception) {
    echo $exception->getMessage() . "\n";
}

var_dump($zip->status);

try {
    $zip->statusSys = 1;
} catch (Error $exception) {
    echo $exception->getMessage() . "\n";
}

var_dump($zip->statusSys);

try {
    $zip->numFiles = 1;
} catch (Error $exception) {
    echo $exception->getMessage() . "\n";
}

var_dump($zip->numFiles);

try {
    $zip->filename = "a";
} catch (Error $exception) {
    echo $exception->getMessage() . "\n";
}

var_dump($zip->filename);

try {
    $zip->comment = "a";
} catch (Error $exception) {
    echo $exception->getMessage() . "\n";
}

var_dump($zip->comment);

"#, &[], &[]);
    assert_eq!(out, r#"Cannot write read-only property ZipArchive::$lastId
Cannot write read-only property ZipArchive::$lastId
int(-1)
Cannot write read-only property ZipArchive::$status
int(0)
Cannot write read-only property ZipArchive::$statusSys
int(0)
Cannot write read-only property ZipArchive::$numFiles
int(0)
Cannot write read-only property ZipArchive::$filename
string(0) ""
Cannot write read-only property ZipArchive::$comment
string(0) """#);
}
/// Replays php-src `oo_rename.phpt`.
#[test]
fn test_php_src_zip_oo_rename() {
    if skip_without_zip_native("test_php_src_zip_oo_rename") { return; }
    let out = run_case(r#"<?php
$dirname = __DIR__ . '/';
include __DIR__ . '/utils.inc';
$file = $dirname . 'oo_rename.zip';

@unlink($file);

$zip = new ZipArchive;
if (!$zip->open($file, ZIPARCHIVE::CREATE)) {
    exit(1);
}

$zip->addFromString('entry1.txt', 'entry #1');
$zip->addFromString('entry2.txt', 'entry #2');
$zip->addFromString('dir/entry2.txt', 'entry #2');

if (!$zip->status == ZIPARCHIVE::ER_OK) {
    var_dump($zip);
    echo "failed2\n";
}

$zip->close();

if (!$zip->open($file)) {
    exit(1);
}

if (!verify_entries($zip, [
    "entry1.txt",
    "entry2.txt",
    "dir/entry2.txt"
])) {
    exit(1);
} else {
    echo "OK\n";
}

if (!$zip->renameIndex(0, 'ren_entry1.txt')) {
    echo "failed index 0\n";
}

if (!$zip->renameName('dir/entry2.txt', 'dir3/ren_entry2.txt')) {
    echo "failed name dir/entry2.txt\n";
}

if (!verify_entries($zip, [
    "ren_entry1.txt",
    "entry2.txt",
    "dir3/ren_entry2.txt"
])) {
    exit(1);
} else {
    echo "OK\n";
}
$zip->close();

@unlink($file);
"#, &[], &[]);
    assert_eq!(out, r#"OK
OK"#);
}
/// Replays php-src `oo_replacefile.phpt`.
#[test]
fn test_php_src_zip_oo_replacefile() {
    if skip_without_zip_native("test_php_src_zip_oo_replacefile") { return; }
    let out = run_case(r#"<?php

$dirname = __DIR__ . '/';
include __DIR__ . '/utils.inc';
$file = $dirname . 'oo_replacefile.zip';

copy($dirname . 'test.zip', $file);

$zip = new ZipArchive;
if (!$zip->open($file)) {
    exit(1);
}
if ($zip->replaceFile($dirname . 'utils.inc', 5)) {
    echo "replace 5 succeed\n";
}
if (!$zip->replaceFile($dirname . 'utils.inc', 0)) {
    echo "replace 0 failed\n";
}
if (!$zip->replaceFile($dirname . 'utils.inc', 2, 12, 42)) {
    echo "replace 2 failed\n";
}
if ($zip->status == ZIPARCHIVE::ER_OK) {
    if (!verify_entries($zip, [
        "bar",
        "foobar/",
        "foobar/baz",
        "entry1.txt",
    ])) {
        echo "verify failed\n";
    } else {
        echo "OK\n";
    }
    $zip->close();
} else {
    echo "failed\n";
}
if (!$zip->open($file)) {
    exit(1);
}
var_dump(strlen((string) $zip->getFromName('bar')) == filesize($dirname . 'utils.inc'));
var_dump(strlen((string) $zip->getFromName('foobar/baz')) == 42);
@unlink($file);
"#, &[], &[]);
    assert_eq!(out, r#"OK
bool(true)
bool(true)"#);
}
/// Replays php-src `oo_setcomment.phpt`.
#[test]
fn test_php_src_zip_oo_setcomment() {
    if skip_without_zip_native("test_php_src_zip_oo_setcomment") { return; }
    let out = run_case(r#"<?php
$dirname = __DIR__ . '/';
include __DIR__ . '/utils.inc';
$file = $dirname . 'oo_setcomment.zip';

@unlink($file);

$zip = new ZipArchive;
if (!$zip->open($file, ZIPARCHIVE::CREATE)) {
    exit(1);
}

$zip->addFromString('entry1.txt', 'entry #1');
$zip->addFromString('entry2.txt', 'entry #2');
$zip->addFromString('dir/entry2d.txt', 'entry #2');
$zip->addFromString('entry4.txt', 'entry #1');
var_dump($zip->setCommentIndex((int) $zip->lastId, 'entry4.txt'));
$zip->addFromString('entry5.txt', 'entry #2');
var_dump($zip->setCommentIndex((int) $zip->lastId, 'entry5.txt'));


var_dump($zip->setCommentName('entry1.txt', 'entry1.txt'));
var_dump($zip->setCommentName('entry2.txt', 'entry2.txt'));
var_dump($zip->setCommentName('dir/entry2d.txt', 'dir/entry2d.txt'));
var_dump($zip->setArchiveComment('archive'));

var_dump($zip->setArchiveComment('archive'));

if (!$zip->status == ZIPARCHIVE::ER_OK) {
    echo "failed to write zip\n";
}
$zip->close();

if (!$zip->open($file)) {
    @unlink($file);
    exit(1);
}

var_dump($zip->getCommentIndex(0));
var_dump($zip->getCommentIndex(1));
var_dump($zip->getCommentIndex(2));
var_dump($zip->getCommentIndex(3));
var_dump($zip->getCommentIndex(4));
var_dump($zip->getArchiveComment());

$zip->close();
@unlink($file);

"#, &[], &[]);
    assert_eq!(out, r#"bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
string(10) "entry1.txt"
string(10) "entry2.txt"
string(15) "dir/entry2d.txt"
string(10) "entry4.txt"
string(10) "entry5.txt"
string(7) "archive""#);
}
/// Replays php-src `oo_setcomment_error.phpt`.
#[test]
fn test_php_src_zip_oo_setcomment_error() {
    if skip_without_zip_native("test_php_src_zip_oo_setcomment_error") { return; }
    let out = run_case(r#"<?php
$file = __DIR__ . '/__tmp_oo_set_comment_error.zip';

@unlink($file);

$zip = new ZipArchive;
if (!$zip->open($file, ZIPARCHIVE::CREATE)) {
    exit(1);
}

$zip->addFromString('entry1.txt', 'entry #1');
$zip->addFromString('entry2.txt', 'entry #2');

$longComment = str_repeat('a', 0x10000);

try {
    var_dump($zip->setArchiveComment($longComment));
} catch (\ValueError $e) {
    echo $e->getMessage() . \PHP_EOL;
}
try {
    var_dump($zip->setCommentName('entry1.txt', $longComment));
} catch (\ValueError $e) {
    echo $e->getMessage() . \PHP_EOL;
}
try {
    var_dump($zip->setCommentIndex(1, $longComment));
} catch (\ValueError $e) {
    echo $e->getMessage() . \PHP_EOL;
}

$zip->close();
"#, &[], &[]);
    assert_eq!(out, r#"ZipArchive::setArchiveComment(): Argument #1 ($comment) must be less than 65535 bytes
ZipArchive::setCommentName(): Argument #2 ($comment) must be less than 65535 bytes
ZipArchive::setCommentIndex(): Argument #2 ($comment) must be less than 65535 bytes"#);
}
/// Replays php-src `oo_setcompression.phpt`.
#[test]
fn test_php_src_zip_oo_setcompression() {
    if skip_without_zip_native("test_php_src_zip_oo_setcompression") { return; }
    let out = run_case(r#"<?php
$tmpfile = __DIR__ . '/oo_setcompression.zip';

if (file_exists($tmpfile)) {
    unlink($tmpfile);
}

// generate the ZIP file
$zip = new ZipArchive;
if ($zip->open($tmpfile, ZipArchive::CREATE) !== TRUE) {
    exit(1);
}
$txt = file_get_contents(__FILE__);
$zip->addFromString('entry1.txt', (string) $txt);
$zip->addFromString('entry2.txt', (string) $txt);
$zip->addFromString('dir/entry3.txt', (string) $txt);
$zip->addFromString('entry4.txt', (string) $txt);
$zip->addFromString('entry5.txt', (string) $txt);
$zip->addFromString('entry6.txt', (string) $txt);
$zip->addFromString('entry7.txt', (string) $txt);

var_dump($zip->setCompressionName('entry2.txt', ZipArchive::CM_DEFAULT));
var_dump($zip->setCompressionName('dir/entry3.txt', ZipArchive::CM_STORE));
var_dump($zip->setCompressionName('entry4.txt', ZipArchive::CM_DEFLATE));

var_dump($zip->setCompressionIndex(4, ZipArchive::CM_STORE));
var_dump($zip->setCompressionIndex(5, ZipArchive::CM_DEFLATE));
var_dump($zip->setCompressionIndex(6, ZipArchive::CM_DEFAULT));

if (!$zip->close()) {
    exit(1);
}


// check the ZIP file
$zip = zip_open($tmpfile);
if (!is_resource($zip)) {
    exit(1);
}

while ($e = zip_read($zip)) {
    echo zip_entry_name($e) . ': ' . zip_entry_compressionmethod($e) . "\n";
}
zip_close($zip);
"#, &[], &[]);
    assert_format(&out, r#"bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)

Deprecated: Function zip_open() is deprecated since 8.0, use ZipArchive::open() instead in %s on line %d

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_name() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_compressionmethod() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d
entry1.txt: deflated

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_name() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_compressionmethod() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d
entry2.txt: deflated

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_name() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_compressionmethod() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d
dir/entry3.txt: stored

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_name() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_compressionmethod() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d
entry4.txt: deflated

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_name() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_compressionmethod() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d
entry5.txt: stored

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_name() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_compressionmethod() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d
entry6.txt: deflated

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_name() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_compressionmethod() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d
entry7.txt: deflated

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_close() is deprecated since 8.0, use ZipArchive::close() instead in %s on line %d"#);
}
/// Replays php-src `oo_setmtime.phpt`.
#[test]
fn test_php_src_zip_oo_setmtime() {
    if skip_without_zip_native("test_php_src_zip_oo_setmtime") { return; }
    let out = run_case(r#"<?php
$dirname = dirname(__FILE__) . '/';
include __DIR__ . '/utils.inc';
$file = $dirname . '__tmp_oo_set_mtime.zip';

@unlink($file);

$zip = new ZipArchive;
if (!$zip->open($file, ZIPARCHIVE::CREATE)) {
    exit(1);
}

$zip->addFromString('foo', 'entry #1');
$zip->addFromString('bar', 'entry #2');

$t1 = mktime(0,0,0,12,25,2019);
$t2 = mktime(0,0,0,14,7,2018);

echo "Set 1\n";
$s = $zip->statName('foo');
var_dump($s['mtime'] > $t1);
var_dump($zip->setMtimeName('foo', $t1));
$s = $zip->statName('foo');
// ONLY with 1.6.0 - var_dump($s['mtime'] ==  $t1);

echo "Set 2\n";
$s = $zip->statIndex(1);
var_dump($s['mtime'] > $t2);
var_dump($zip->setMtimeIndex(1, $t2));
$s = $zip->statIndex(1);
// ONLY with 1.6.0 - var_dump($s['mtime'] ==  $t2);

if (!$zip->status == ZIPARCHIVE::ER_OK) {
    echo "failed to write zip\n";
}
$zip->close();

if (!$zip->open($file)) {
    @unlink($file);
    exit(1);
}

echo "Get 1\n";
$s = $zip->statIndex(0);
var_dump($s['mtime'] ==  $t1);

echo "Get 2\n";
$s = $zip->statName('bar');
var_dump($s['mtime'] ==  $t2);

$zip->close();
@unlink($file);

"#, &[(r#"date.timezone"#, r#"UTC"#)], &[]);
    assert_eq!(out, r#"Set 1
bool(true)
bool(true)
Set 2
bool(true)
bool(true)
Get 1
bool(true)
Get 2
bool(true)"#);
}
/// Replays php-src `oo_stream.phpt`.
#[test]
fn test_php_src_zip_oo_stream() {
    if skip_without_zip_native("test_php_src_zip_oo_stream") { return; }
    let out = run_case(r#"<?php
$dirname = __DIR__ . '/';
$file = $dirname . 'test_with_comment.zip';
include __DIR__ . '/utils.inc';
$zip = new ZipArchive;
if (!$zip->open($file)) {
    exit(1);
}
$fp = $zip->getStream('foo'); if (!is_resource($fp)) { exit(1); }

var_dump($fp);
if(!$fp) exit(1);
$contents = '';
while (!feof($fp)) {
    $contents .= fread($fp, 255);
}

fclose($fp);
$zip->close();
var_dump($contents);


$fp = fopen('zip://' . __DIR__ . '/test_with_comment.zip#foo', 'rb'); if (!is_resource($fp)) { exit(1); }
if (!$fp) {
  exit(1);
}
$contents = '';
while (!feof($fp)) {
  $contents .= fread($fp, 2);
}
var_dump($contents);
fclose($fp);

"#, &[], &[]);
    assert_format(&out, r#"resource(%d) of type (stream)
string(5) "foo

"
string(5) "foo

""#);
}
/// Replays php-src `oo_stream_seek.phpt`.
#[test]
fn test_php_src_zip_oo_stream_seek() {
    if skip_without_zip_native("test_php_src_zip_oo_stream_seek") { return; }
    let out = run_case(r#"<?php
var_dump(ZipArchive::LIBZIP_VERSION);
$file = __DIR__ . '/test.zip';
$zip = new ZipArchive;
if (!$zip->open($file)) {
	exit(1);
}
echo "+ ZipArchive::getStream\n";
$fp = $zip->getStream('bar'); if (!is_resource($fp)) { exit(1); }
if(!$fp) exit(1);
var_dump($fp);

var_dump(fseek($fp, 1, 0));
var_dump(fread($fp, 2));
var_dump(ftell($fp));
var_dump(fseek($fp, 0, 0));
var_dump(fread($fp, 2));
var_dump(ftell($fp));

fclose($fp);

echo "+ ZipArchive::getStream no supported\n";
$fp = $zip->getStream('entry1.txt'); if (!is_resource($fp)) { exit(1); }
if(!$fp) exit(1);
var_dump($fp);

var_dump(fseek($fp, 2, 0));
var_dump(fread($fp, 2));
fclose($fp);

$zip->close();


echo "+ Zip Stream\n";
$fp = fopen('zip://' . __DIR__ . '/test.zip#bar', 'rb'); if (!is_resource($fp)) { exit(1); }
if(!$fp) exit(1);
var_dump($fp);
var_dump(fseek($fp, 1, 0));
var_dump(fread($fp, 2));
var_dump(ftell($fp));
var_dump(fseek($fp, 0, 0));
var_dump(fread($fp, 2));
var_dump(ftell($fp));
fclose($fp);

"#, &[], &[]);
    assert_format(&out, r#"string(%d) "%s"
+ ZipArchive::getStream
resource(%d) of type (stream)
int(0)
string(2) "ar"
int(3)
int(0)
string(2) "ba"
int(2)
+ ZipArchive::getStream no supported
resource(%d) of type (stream)

Warning: fseek(): %s does not support seeking in %s
int(-1)
string(2) "en"
+ Zip Stream
resource(%d) of type (stream)
int(0)
string(2) "ar"
int(3)
int(0)
string(2) "ba"
int(2)"#);
}
/// Replays php-src `oo_supported.phpt`.
#[test]
fn test_php_src_zip_oo_supported() {
    if skip_without_zip_native("test_php_src_zip_oo_supported") { return; }
    let out = run_case(r#"<?php
$methods = [
    ZipArchive::CM_STORE      => "STORE",
    ZipArchive::CM_DEFLATE    => "DEFLATE",
    ZipArchive::CM_BZIP2      => "BZIP2",
    ZipArchive::CM_XZ         => "XZ",
];
foreach($methods as $method => $name) {
    echo "Compression $name\n";
    var_dump(ZipArchive::isCompressionMethodSupported($method));
    var_dump(ZipArchive::isCompressionMethodSupported($method, false));
}

$methods = [
    ZipArchive::EM_NONE        => "NONE",
    ZipArchive::EM_TRAD_PKWARE => "TRAD_PKWARE",
    ZipArchive::EM_AES_128     => "AES-128",
    ZipArchive::EM_AES_192     => "AES-192",
    ZipArchive::EM_AES_256     => "AES-256",
];
foreach($methods as $method => $name) {
    echo "Encryption $name\n";
    var_dump(ZipArchive::isEncryptionMethodSupported($method));
    var_dump(ZipArchive::isEncryptionMethodSupported($method, false));
}
echo 'Done
';"#, &[], &[]);
    assert_format(&out, r#"Compression STORE
bool(true)
bool(true)
Compression DEFLATE
bool(true)
bool(true)
Compression BZIP2
bool(%s)
bool(%s)
Compression XZ
bool(%s)
bool(%s)
Encryption NONE
bool(true)
bool(true)
Encryption TRAD_PKWARE
bool(true)
bool(true)
Encryption AES-128
bool(%s)
bool(%s)
Encryption AES-192
bool(%s)
bool(%s)
Encryption AES-256
bool(%s)
bool(%s)
Done"#);
}
/// Replays php-src `oo_torrentzip.phpt`.
#[test]
fn test_php_src_zip_oo_torrentzip() {
    if skip_without_zip_native("test_php_src_zip_oo_torrentzip") { return; }
    let out = run_case(r#"<?php
$name = __DIR__ . '/torrent.zip';

$zip = new ZipArchive();

echo "Open write\n";
$zip->open($name, ZIPARCHIVE::CREATE);
var_dump($zip->getArchiveFlag(ZipArchive::AFL_IS_TORRENTZIP));
var_dump($zip->setArchiveFlag(ZipArchive::AFL_WANT_TORRENTZIP, 1), $zip->status === ZipArchive::ER_OK);
var_dump($zip->addFile(__FILE__, "test.php"));
$zip->close();

echo "\nOpen read\n";
$zip->open($name, ZipArchive::RDONLY);
var_dump($zip->getArchiveFlag(ZipArchive::AFL_IS_TORRENTZIP));
$zip->close();
"#, &[], &[]);
    assert_format(&out, r#"Open write
int(0)
bool(true)
bool(true)
bool(true)

Open read
int(1)"#);
}
/// Replays php-src `oo_unchangeIndex.phpt`.
#[test]
fn test_php_src_zip_oo_unchangeIndex() {
    if skip_without_zip_native("test_php_src_zip_oo_unchangeIndex") { return; }
    let out = run_case(r#"<?php
$dirname = __DIR__ . '/';
$file = $dirname . 'oo_unchangeIndex.zip';
copy($dirname.'test.zip', $file);

var_dump(md5((string) file_get_contents($file)));

$zip = new ZipArchive();
$zip->open($file);
var_dump($zip->getNameIndex(0));
var_dump($zip->getCommentIndex(0));

$zip->renameIndex(0, 'baz filename');
$zip->setCommentIndex(0, 'baz comment');

var_dump($zip->getNameIndex(0));
var_dump($zip->getCommentIndex(0));

$zip->unchangeIndex(0);

var_dump($zip->getNameIndex(0));
var_dump($zip->getCommentIndex(0));

$zip->close();

var_dump(md5((string) file_get_contents($file)));
"#, &[], &[]);
    assert_eq!(out, r#"string(32) "cb753d0a812b2edb386bdcbc4cd7d131"
string(3) "bar"
string(0) ""
string(12) "baz filename"
string(11) "baz comment"
string(3) "bar"
string(0) ""
string(32) "cb753d0a812b2edb386bdcbc4cd7d131""#);
}
/// Replays php-src `oo_unchangeName.phpt`.
#[test]
fn test_php_src_zip_oo_unchangeName() {
    if skip_without_zip_native("test_php_src_zip_oo_unchangeName") { return; }
    let out = run_case(r#"<?php
$dirname = __DIR__ . '/';
$file = $dirname . 'oo_unchangeName.zip';
copy($dirname.'test.zip', $file);

var_dump(md5((string) file_get_contents($file)));

$zip = new ZipArchive();
$zip->open($file);
var_dump($zip->getNameIndex(0));
var_dump($zip->getCommentIndex(0));

$zip->renameIndex(0, 'baz filename');
$zip->setCommentIndex(0, 'baz comment');

var_dump($zip->getNameIndex(0));
var_dump($zip->getCommentIndex(0));

$zip->unchangeName('baz filename');

var_dump($zip->getNameIndex(0));
var_dump($zip->getCommentIndex(0));

$zip->close();

var_dump(md5((string) file_get_contents($file)));
"#, &[], &[]);
    assert_eq!(out, r#"string(32) "cb753d0a812b2edb386bdcbc4cd7d131"
string(3) "bar"
string(0) ""
string(12) "baz filename"
string(11) "baz comment"
string(3) "bar"
string(0) ""
string(32) "cb753d0a812b2edb386bdcbc4cd7d131""#);
}
/// Replays php-src `pecl12414.phpt`.
#[test]
fn test_php_src_zip_pecl12414() {
    if skip_without_zip_native("test_php_src_zip_pecl12414") { return; }
    let out = run_case(r#"<?php
$filename = 'MYLOGOV2.GFX';
$zipname = __DIR__ . "/pecl12414.zip";
$za = new ZipArchive();
$res =$za->open($zipname);
if ($res === TRUE) {
    $finfo=$za->statName($filename);
    $file_size=$finfo['size'];

    if($file_size>0) {
        $contents=$za->getFromName($filename);

        echo "ZIP contents size: " . strlen($contents) . "\n";
        if(strlen($contents)!=$file_size) {
            echo "zip_readfile recorded data does not match unpacked size: " . $zipname . " : " . $filename;
        }
    } else {
        $contents=false;
        echo "zip_readfile could not open stream from zero length file " . $zipname . " : " .$filename;
    }

    $za->close();
} else {
    echo "zip_readfile could not read from " . $zipname . " : " . $filename;
}

"#, &[], &[]);
    assert_format(&out, r#"zip_readfile could not read from %specl12414.zip : MYLOGOV2.GFX"#);
}
/// Replays php-src `property_existence_test.phpt`.
#[test]
fn test_php_src_zip_property_existence_test() {
    if skip_without_zip_native("test_php_src_zip_property_existence_test") { return; }
    let out = run_case(r#"<?php

$archive = new ZipArchive(__DIR__.'/property_existence.zip');
var_dump([$archive->lastId]);

"#, &[], &[]);
    assert_eq!(out, r#"array(1) {
  [0]=>
  int(-1)
}"#);
}
/// Replays php-src `stream_fstat_unreadable_archive.phpt`.
#[test]
fn test_php_src_zip_stream_fstat_unreadable_archive() {
    if skip_without_zip_native("test_php_src_zip_stream_fstat_unreadable_archive") { return; }
    let out = run_case(r#"<?php
$file = __DIR__ . '/stream_fstat_unreadable_archive.zip';

@unlink($file);

$zip = new ZipArchive;
if (!$zip->open($file, ZipArchive::CREATE)) {
    exit(1);
}

$zip->addFromString('entry.txt', 'entry');
$zip->close();

$fp = fopen('zip://' . $file . '#entry.txt', 'rb'); if (!is_resource($fp)) { exit(1); }
var_dump($fp !== false);

file_put_contents($file, 'this is not a zip archive');

var_dump(fstat($fp));

fclose($fp);
"#, &[], &[]);
    assert_eq!(out, r#"bool(true)
bool(false)"#);
}
/// Replays php-src `stream_meta_data.phpt`.
#[test]
fn test_php_src_zip_stream_meta_data() {
    if skip_without_zip_native("test_php_src_zip_stream_meta_data") { return; }
    let out = run_case(r#"<?php
$dirname = __DIR__ . '/';
$file = $dirname . 'test_with_comment.zip';
include __DIR__ . '/utils.inc';
$zip = new ZipArchive;
if (!$zip->open($file)) {
    exit(1);
}
$fp = $zip->getStream('foo'); if (!is_resource($fp)) { exit(1); }

if(!$fp) exit(1);

var_dump(stream_get_meta_data($fp));

fclose($fp);
$zip->close();


$fp = fopen('zip://' . __DIR__ . '/test_with_comment.zip#foo', 'rb'); if (!is_resource($fp)) { exit(1); }
if (!$fp) {
  exit(1);
}

var_dump(stream_get_meta_data($fp));
fclose($fp);

"#, &[], &[]);
    assert_format(&out, r#"array(8) {
  ["timed_out"]=>
  bool(false)
  ["blocked"]=>
  bool(true)
  ["eof"]=>
  bool(false)
  ["stream_type"]=>
  string(3) "zip"
  ["mode"]=>
  string(2) "rb"
  ["unread_bytes"]=>
  int(0)
  ["seekable"]=>
  bool(%s)
  ["uri"]=>
  string(3) "foo"
}
array(9) {
  ["timed_out"]=>
  bool(false)
  ["blocked"]=>
  bool(true)
  ["eof"]=>
  bool(false)
  ["wrapper_type"]=>
  string(11) "zip wrapper"
  ["stream_type"]=>
  string(3) "zip"
  ["mode"]=>
  string(2) "rb"
  ["unread_bytes"]=>
  int(0)
  ["seekable"]=>
  bool(%s)
  ["uri"]=>
  string(%d) "zip://%stest_with_comment.zip#foo"
}"#);
}
/// Replays php-src `zip_close.phpt`.
#[test]
fn test_php_src_zip_zip_close() {
    if skip_without_zip_native("test_php_src_zip_zip_close") { return; }
    let out = run_case(r#"<?php
$zip = zip_open(__DIR__."/test_procedural.zip");
if (!is_resource($zip)) exit(1);
zip_close($zip);
echo "OK";

"#, &[], &[]);
    assert_format(&out, r#"Deprecated: Function zip_open() is deprecated since 8.0, use ZipArchive::open() instead in %s on line %d

Deprecated: Function zip_close() is deprecated since 8.0, use ZipArchive::close() instead in %s on line %d
OK"#);
}
/// Replays php-src `zip_close_mutator_reentry.phpt`.
#[test]
fn test_php_src_zip_zip_close_mutator_reentry() {
    if skip_without_zip_native("test_php_src_zip_zip_close_mutator_reentry") { return; }
    let out = run_case(r#"<?php
$filename = __DIR__ . '/zip_close_mutator_reentry.zip';

function populate(ZipArchive $zip, string $filename): void {
    $zip->open($filename, ZipArchive::CREATE | ZipArchive::OVERWRITE);
    $zip->addFromString('a.txt', str_repeat('a', 100000));
    $zip->addFromString('b.txt', str_repeat('b', 100000));
}

$zip = new ZipArchive();
populate($zip, $filename);
$zip->registerProgressCallback(0.0, function ($rate) use ($zip) {
    static $done = false;
    if ($done || $rate <= 0) {
        return;
    }
    $done = true;
    try {
        var_dump($zip->deleteIndex(0));
    } catch (Error $e) {
        echo $e::class, ': ', $e->getMessage(), PHP_EOL;
    }
});
var_dump($zip->close());

$zip = new ZipArchive();
populate($zip, $filename);
$mutators = [
    'deleteIndex' => fn() => $zip->deleteIndex(0),
    'deleteName' => fn() => $zip->deleteName('a.txt'),
    'unchangeIndex' => fn() => $zip->unchangeIndex(0),
    'unchangeName' => fn() => $zip->unchangeName('a.txt'),
    'unchangeAll' => fn() => $zip->unchangeAll(),
    'unchangeArchive' => fn() => $zip->unchangeArchive(),
    'addEmptyDir' => fn() => $zip->addEmptyDir('dir'),
    'addFile' => fn() => $zip->addFile(__FILE__, 'file.phpt'),
    'addFromString' => fn() => $zip->addFromString('c.txt', 'c'),
    'addGlob' => fn() => $zip->addGlob(__FILE__),
    'addPattern' => fn() => $zip->addPattern('/\.phpt$/', __DIR__),
    'replaceFile' => fn() => $zip->replaceFile(__FILE__, 0),
    'renameIndex' => fn() => $zip->renameIndex(0, 'x.txt'),
    'renameName' => fn() => $zip->renameName('a.txt', 'x.txt'),
    'setArchiveComment' => fn() => $zip->setArchiveComment('comment'),
    'setArchiveFlag' => fn() => $zip->setArchiveFlag(ZipArchive::AFL_RDONLY, 1),
    'setCommentIndex' => fn() => $zip->setCommentIndex(0, 'comment'),
    'setCommentName' => fn() => $zip->setCommentName('a.txt', 'comment'),
    'setCompressionIndex' => fn() => $zip->setCompressionIndex(0, ZipArchive::CM_STORE),
    'setCompressionName' => fn() => $zip->setCompressionName('a.txt', ZipArchive::CM_STORE),
    'setEncryptionIndex' => fn() => $zip->setEncryptionIndex(0, ZipArchive::EM_AES_256, 'secret'),
    'setEncryptionName' => fn() => $zip->setEncryptionName('a.txt', ZipArchive::EM_AES_256, 'secret'),
    'setExternalAttributesIndex' => fn() => $zip->setExternalAttributesIndex(0, ZipArchive::OPSYS_UNIX, 0),
    'setExternalAttributesName' => fn() => $zip->setExternalAttributesName('a.txt', ZipArchive::OPSYS_UNIX, 0),
    'setMtimeIndex' => fn() => $zip->setMtimeIndex(0, 0),
    'setMtimeName' => fn() => $zip->setMtimeName('a.txt', 0),
    'setPassword' => fn() => $zip->setPassword('secret'),
    'registerCancelCallback' => fn() => $zip->registerCancelCallback(fn() => 0),
    'registerProgressCallback' => fn() => $zip->registerProgressCallback(0.5, function () {}),
];

$zip->registerProgressCallback(0.0, function ($rate) use ($mutators) {
    static $done = false;
    if ($done || $rate <= 0) {
        return;
    }
    $done = true;
    foreach ($mutators as $name => $mutator) {
        try {
            var_dump($mutator());
        } catch (Error $e) {
            echo $name, ': ', $e::class, ': ', $e->getMessage(), PHP_EOL;
        }
    }
});
var_dump($zip->close());

$zip = new ZipArchive();
var_dump($zip->open($filename, ZipArchive::CHECKCONS));
var_dump($zip->numFiles);
var_dump($zip->getFromName('a.txt') === str_repeat('a', 100000));
var_dump($zip->getFromName('b.txt') === str_repeat('b', 100000));
var_dump($zip->getArchiveComment());
$zip->close();
"#, &[], &[]);
    assert_eq!(out, r#"Error: Already being closed
bool(true)
deleteIndex: Error: Already being closed
deleteName: Error: Already being closed
unchangeIndex: Error: Already being closed
unchangeName: Error: Already being closed
unchangeAll: Error: Already being closed
unchangeArchive: Error: Already being closed
addEmptyDir: Error: Already being closed
addFile: Error: Already being closed
addFromString: Error: Already being closed
addGlob: Error: Already being closed
addPattern: Error: Already being closed
replaceFile: Error: Already being closed
renameIndex: Error: Already being closed
renameName: Error: Already being closed
setArchiveComment: Error: Already being closed
setArchiveFlag: Error: Already being closed
setCommentIndex: Error: Already being closed
setCommentName: Error: Already being closed
setCompressionIndex: Error: Already being closed
setCompressionName: Error: Already being closed
setEncryptionIndex: Error: Already being closed
setEncryptionName: Error: Already being closed
setExternalAttributesIndex: Error: Already being closed
setExternalAttributesName: Error: Already being closed
setMtimeIndex: Error: Already being closed
setMtimeName: Error: Already being closed
setPassword: Error: Already being closed
registerCancelCallback: Error: Already being closed
registerProgressCallback: Error: Already being closed
bool(true)
bool(true)
int(2)
bool(true)
bool(true)
string(0) """#);
}
/// Replays php-src `zip_close_mutator_reentry_cancel.phpt`.
#[test]
fn test_php_src_zip_zip_close_mutator_reentry_cancel() {
    if skip_without_zip_native("test_php_src_zip_zip_close_mutator_reentry_cancel") { return; }
    let out = run_case(r#"<?php
$filename = __DIR__ . '/zip_close_mutator_reentry_cancel.zip';
$zip = new ZipArchive();
$zip->open($filename, ZipArchive::CREATE | ZipArchive::OVERWRITE);
$zip->addFromString('a.txt', str_repeat('a', 100000));
$zip->addFromString('b.txt', str_repeat('b', 100000));
$zip->registerCancelCallback(function () use ($zip) {
    static $done = false;
    if ($done) {
        return 0;
    }
    $done = true;
    $mutators = [
        'deleteIndex' => fn() => $zip->deleteIndex(0),
        'addFromString' => fn() => $zip->addFromString('c.txt', 'c'),
        'registerCancelCallback' => fn() => $zip->registerCancelCallback(fn() => 0),
    ];
    foreach ($mutators as $name => $mutator) {
        try {
            var_dump($mutator());
        } catch (Error $e) {
            echo $name, ': ', $e::class, ': ', $e->getMessage(), PHP_EOL;
        }
    }
    return 0;
});
var_dump($zip->close());
var_dump($zip->open($filename, ZipArchive::CHECKCONS));
var_dump($zip->numFiles);
var_dump($zip->getFromName('a.txt') === str_repeat('a', 100000));
var_dump($zip->getFromName('b.txt') === str_repeat('b', 100000));
$zip->close();
"#, &[], &[]);
    assert_eq!(out, r#"deleteIndex: Error: Already being closed
addFromString: Error: Already being closed
registerCancelCallback: Error: Already being closed
bool(true)
bool(true)
int(2)
bool(true)
bool(true)"#);
}
/// Replays php-src `zip_close_mutator_reentry_open.phpt`.
#[test]
fn test_php_src_zip_zip_close_mutator_reentry_open() {
    if skip_without_zip_native("test_php_src_zip_zip_close_mutator_reentry_open") { return; }
    let out = run_case(r#"<?php
$filename = __DIR__ . '/zip_close_mutator_reentry_open.zip';
$nextFilename = __DIR__ . '/zip_close_mutator_reentry_open_next.zip';
$zip = new ZipArchive();
$zip->open($filename, ZipArchive::CREATE | ZipArchive::OVERWRITE);
$zip->addFromString('a.txt', str_repeat('a', 100000));
$zip->addFromString('b.txt', str_repeat('b', 100000));
$zip->registerProgressCallback(0.0, function ($rate) use ($zip) {
    static $done = false;
    if ($done || $rate <= 0) {
        return;
    }
    $done = true;
    $mutators = [
        'deleteIndex' => fn() => $zip->deleteIndex(0),
        'addFromString' => fn() => $zip->addFromString('c.txt', 'c'),
        'registerProgressCallback' => fn() => $zip->registerProgressCallback(0.5, function () {}),
    ];
    foreach ($mutators as $name => $mutator) {
        try {
            var_dump($mutator());
        } catch (Error $e) {
            echo $name, ': ', $e::class, ': ', $e->getMessage(), PHP_EOL;
        }
    }
});
var_dump($zip->open($nextFilename, ZipArchive::CREATE | ZipArchive::OVERWRITE));
var_dump($zip->addFromString('new.txt', 'new contents'));
var_dump($zip->close());
var_dump($zip->open($filename, ZipArchive::CHECKCONS));
var_dump($zip->numFiles);
var_dump($zip->getFromName('a.txt') === str_repeat('a', 100000));
var_dump($zip->getFromName('b.txt') === str_repeat('b', 100000));
$zip->close();
var_dump($zip->open($nextFilename, ZipArchive::CHECKCONS));
var_dump($zip->numFiles);
var_dump($zip->getFromName('new.txt') === 'new contents');
$zip->close();
"#, &[], &[]);
    assert_eq!(out, r#"deleteIndex: Error: Already being closed
addFromString: Error: Already being closed
registerProgressCallback: Error: Already being closed
bool(true)
bool(true)
bool(true)
bool(true)
int(2)
bool(true)
bool(true)
bool(true)
int(1)
bool(true)"#);
}
/// Replays php-src `zip_entry_close.phpt`.
#[test]
fn test_php_src_zip_zip_entry_close() {
    if skip_without_zip_native("test_php_src_zip_zip_entry_close") { return; }
    let out = run_case(r#"<?php
$zip    = zip_open(__DIR__."/test_procedural.zip");
$entry  = zip_read($zip);
echo "entry_open:  "; var_dump(zip_entry_open($zip, $entry, "r"));
echo "entry_close: "; var_dump(zip_entry_close($entry));
try {
    echo "entry_close: "; var_dump(zip_entry_close($entry));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
zip_close($zip);
echo 'Done
';"#, &[], &[]);
    assert_format(&out, r#"Deprecated: Function zip_open() is deprecated since 8.0, use ZipArchive::open() instead in %s on line %d

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d
entry_open:  
Deprecated: Function zip_entry_open() is deprecated since 8.0 in %s on line %d
bool(true)
entry_close: 
Deprecated: Function zip_entry_close() is deprecated since 8.0 in %s on line %d
bool(true)
entry_close: 
Deprecated: Function zip_entry_close() is deprecated since 8.0 in %s on line %d
zip_entry_close(): supplied resource is not a valid Zip Entry resource

Deprecated: Function zip_close() is deprecated since 8.0, use ZipArchive::close() instead in %s on line %d
Done"#);
}
/// Replays php-src `zip_entry_compressedsize.phpt`.
#[test]
fn test_php_src_zip_zip_entry_compressedsize() {
    if skip_without_zip_native("test_php_src_zip_zip_entry_compressedsize") { return; }
    let out = run_case(r#"<?php
$zip = zip_open(__DIR__."/test_procedural.zip");
if (!is_resource($zip)) exit(1);
$entries = 0;
while ($entry = zip_read($zip)) {
  echo zip_entry_compressedsize($entry)."\n";
}
zip_close($zip);

"#, &[], &[]);
    assert_format(&out, r#"Deprecated: Function zip_open() is deprecated since 8.0, use ZipArchive::open() instead in %s on line %d

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_compressedsize() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d
5

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_compressedsize() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d
4

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_compressedsize() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d
0

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_compressedsize() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d
24

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_close() is deprecated since 8.0, use ZipArchive::close() instead in %s on line %d"#);
}
/// Replays php-src `zip_entry_compressionmethod.phpt`.
#[test]
fn test_php_src_zip_zip_entry_compressionmethod() {
    if skip_without_zip_native("test_php_src_zip_zip_entry_compressionmethod") { return; }
    let out = run_case(r#"<?php
$zip = zip_open(__DIR__."/test_procedural.zip");
if (!is_resource($zip)) exit(1);
$entries = 0;
while ($entry = zip_read($zip)) {
  echo zip_entry_compressionmethod($entry)."\n";
}
zip_close($zip);

"#, &[], &[]);
    assert_format(&out, r#"Deprecated: Function zip_open() is deprecated since 8.0, use ZipArchive::open() instead in %s on line %d

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_compressionmethod() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d
stored

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_compressionmethod() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d
stored

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_compressionmethod() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d
stored

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_compressionmethod() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d
deflated

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_close() is deprecated since 8.0, use ZipArchive::close() instead in %s on line %d"#);
}
/// Replays php-src `zip_entry_filesize.phpt`.
#[test]
fn test_php_src_zip_zip_entry_filesize() {
    if skip_without_zip_native("test_php_src_zip_zip_entry_filesize") { return; }
    let out = run_case(r#"<?php
$zip = zip_open(__DIR__."/test_procedural.zip");
if (!is_resource($zip)) exit(1);
$entries = 0;
while ($entry = zip_read($zip)) {
  echo zip_entry_filesize($entry)."\n";
}
zip_close($zip);

"#, &[], &[]);
    assert_format(&out, r#"Deprecated: Function zip_open() is deprecated since 8.0, use ZipArchive::open() instead in %s on line %d

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_filesize() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d
5

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_filesize() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d
4

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_filesize() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d
0

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_filesize() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d
27

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_close() is deprecated since 8.0, use ZipArchive::close() instead in %s on line %d"#);
}
/// Replays php-src `zip_entry_name.phpt`.
#[test]
fn test_php_src_zip_zip_entry_name() {
    if skip_without_zip_native("test_php_src_zip_zip_entry_name") { return; }
    let out = run_case(r#"<?php
$zip = zip_open(__DIR__."/test_procedural.zip");
if (!is_resource($zip)) exit(1);
$entries = 0;
while ($entry = zip_read($zip)) {
  echo zip_entry_name($entry)."\n";
}
zip_close($zip);

"#, &[], &[]);
    assert_format(&out, r#"Deprecated: Function zip_open() is deprecated since 8.0, use ZipArchive::open() instead in %s on line %d

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_name() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d
foo

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_name() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d
bar

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_name() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d
foobar/

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_name() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d
foobar/baz

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_close() is deprecated since 8.0, use ZipArchive::close() instead in %s on line %d"#);
}
/// Replays php-src `zip_entry_open.phpt`.
#[test]
fn test_php_src_zip_zip_entry_open() {
    if skip_without_zip_native("test_php_src_zip_zip_entry_open") { return; }
    let out = run_case(r#"<?php
$zip    = zip_open(__DIR__."/test_procedural.zip");
$entry  = zip_read($zip);
echo zip_entry_open($zip, $entry, "r") ? "OK" : "Failure";
zip_entry_close($entry);
zip_close($zip);

"#, &[], &[]);
    assert_format(&out, r#"Deprecated: Function zip_open() is deprecated since 8.0, use ZipArchive::open() instead in %s on line %d

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_open() is deprecated since 8.0 in %s on line %d
OK
Deprecated: Function zip_entry_close() is deprecated since 8.0 in %s on line %d

Deprecated: Function zip_close() is deprecated since 8.0, use ZipArchive::close() instead in %s on line %d"#);
}
/// Replays php-src `zip_entry_read.phpt`.
#[test]
fn test_php_src_zip_zip_entry_read() {
    if skip_without_zip_native("test_php_src_zip_zip_entry_read") { return; }
    let out = run_case(r#"<?php
$zip    = zip_open(__DIR__."/test_procedural.zip");
$entry  = zip_read($zip);
if (!zip_entry_open($zip, $entry, "r")) exit(1);
echo zip_entry_read($entry);
zip_entry_close($entry);
zip_close($zip);

"#, &[], &[]);
    assert_format(&out, r#"Deprecated: Function zip_open() is deprecated since 8.0, use ZipArchive::open() instead in %s on line %d

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_entry_open() is deprecated since 8.0 in %s on line %d

Deprecated: Function zip_entry_read() is deprecated since 8.0, use ZipArchive::getFromIndex() instead in %s on line %d
foo


Deprecated: Function zip_entry_close() is deprecated since 8.0 in %s on line %d

Deprecated: Function zip_close() is deprecated since 8.0, use ZipArchive::close() instead in %s on line %d"#);
}
/// Replays php-src `zip_open.phpt`.
#[test]
fn test_php_src_zip_zip_open() {
    if skip_without_zip_native("test_php_src_zip_zip_open") { return; }
    let out = run_case(r#"<?php
$zip = zip_open(__DIR__."/test_procedural.zip");

echo is_resource($zip) ? "OK" : "Failure";

"#, &[], &[]);
    assert_format(&out, r#"Deprecated: Function zip_open() is deprecated since 8.0, use ZipArchive::open() instead in %s on line %d
OK"#);
}
/// Replays php-src `zip_open_error.phpt`.
#[test]
fn test_php_src_zip_zip_open_error() {
    if skip_without_zip_native("test_php_src_zip_zip_open_error") { return; }
    let out = run_case(r#"<?php
echo "Test case 1:";
try {
    $zip = zip_open("");
} catch (\ValueError $e) {
    echo $e->getMessage() . \PHP_EOL;
}

echo "Test case 2:\n";
$zip = zip_open("/non_exisitng_directory/test_procedural.zip");
echo is_resource($zip) ? "OK" : "Failure";
"#, &[], &[]);
    assert_format(&out, r#"Test case 1:
Deprecated: Function zip_open() is deprecated since 8.0, use ZipArchive::open() instead in %s on line %d
zip_open(): Argument #1 ($filename) must not be empty
Test case 2:

Deprecated: Function zip_open() is deprecated since 8.0, use ZipArchive::open() instead in %s on line %d
Failure"#);
}
/// Replays php-src `zip_read.phpt`.
#[test]
fn test_php_src_zip_zip_read() {
    if skip_without_zip_native("test_php_src_zip_zip_read") { return; }
    let out = run_case(r#"<?php
$zip = zip_open(__DIR__."/test_procedural.zip");
if (!is_resource($zip)) exit(1);
$entries = 0;
while ($entry = zip_read($zip)) {
  $entries++;
}
zip_close($zip);
echo "$entries entries";

"#, &[], &[]);
    assert_format(&out, r#"Deprecated: Function zip_open() is deprecated since 8.0, use ZipArchive::open() instead in %s on line %d

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_read() is deprecated since 8.0, use ZipArchive::statIndex() instead in %s on line %d

Deprecated: Function zip_close() is deprecated since 8.0, use ZipArchive::close() instead in %s on line %d
4 entries"#);
}
