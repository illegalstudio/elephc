//! Purpose:
//! End-to-end coverage of php's null-byte refusal for the built-in classes and prelude functions
//! that take a path: the SPL file classes, the image/exif/fileinfo functions, `ZipArchive`,
//! `tidy`, and the XML/DOM readers and writers.
//!
//! Called from:
//! - `cargo test --test codegen_tests_ext nul_byte_preludes` through Rust's test harness.
//!
//! Key details:
//! - Expected output is the real output of `php` 8.5 for the same program, so the exception class,
//!   the public function or method named in the message, the argument number and the parameter
//!   name are php's, not those of the inner builtin the prelude happens to call.
//! - Paths are built with `chr(0)` so constant folding cannot hollow the runtime check.
//! - The SPL fixture throws from constructors in plain statements: constructing a temporary inside
//!   an arrow function is a separate, unrelated codegen gap.

use crate::support::*;

/// The SPL file and directory classes refuse a NUL byte in their constructor path.
const SPL_PHP: &str = r#"<?php
$p = "/tmp/x" . chr(0) . "y";
try { new SplFileObject($p); } catch (ValueError $e) { echo "SplFileObject: ", $e->getMessage(), "\n"; }
try { new SplFileInfo($p); } catch (ValueError $e) { echo "SplFileInfo: ", $e->getMessage(), "\n"; }
try { new DirectoryIterator($p); } catch (ValueError $e) { echo "DirectoryIterator: ", $e->getMessage(), "\n"; }
try { new FilesystemIterator($p); } catch (ValueError $e) { echo "FilesystemIterator: ", $e->getMessage(), "\n"; }
try { new RecursiveDirectoryIterator($p); } catch (ValueError $e) { echo "RecursiveDirectoryIterator: ", $e->getMessage(), "\n"; }
try { new GlobIterator($p); } catch (ValueError $e) { echo "GlobIterator: ", $e->getMessage(), "\n"; }
class MyInfo extends SplFileInfo {}
try { new MyInfo($p); } catch (ValueError $e) { echo "MyInfo: ", $e->getMessage(), "\n"; }
$info = new SplFileInfo("/etc/hosts");
var_dump($info->isFile());
$dir = new DirectoryIterator("/etc");
var_dump($dir->isDot() || true);
$file = new SplFileObject("/etc/hosts");
var_dump($file->isFile());
$temp = new SplTempFileObject();
$temp->fwrite("a\n");
var_dump($temp->ftell());
"#;

/// Reference output of [`SPL_PHP`] under php 8.5.
const SPL_EXPECTED: &str = "\
SplFileObject: SplFileObject::__construct(): Argument #1 ($filename) must not contain any null bytes
SplFileInfo: SplFileInfo::__construct(): Argument #1 ($filename) must not contain any null bytes
DirectoryIterator: DirectoryIterator::__construct(): Argument #1 ($directory) must not contain any null bytes
FilesystemIterator: FilesystemIterator::__construct(): Argument #1 ($directory) must not contain any null bytes
RecursiveDirectoryIterator: RecursiveDirectoryIterator::__construct(): Argument #1 ($directory) must not contain any null bytes
GlobIterator: GlobIterator::__construct(): Argument #1 ($pattern) must not contain any null bytes
MyInfo: SplFileInfo::__construct(): Argument #1 ($filename) must not contain any null bytes
bool(true)
bool(true)
bool(true)
int(2)
";

/// Every SPL class that takes a path names itself, not the inner `fopen()` or `scandir()`.
#[test]
fn test_nul_byte_spl_classes_name_the_constructor_like_php() {
    assert_eq!(compile_and_run(SPL_PHP), SPL_EXPECTED);
}

/// The image, exif and fileinfo functions name the public function and php's parameter.
const IMAGE_PHP: &str = r#"<?php
$p = "/tmp/x" . chr(0) . "y";
function t(string $l, callable $f): void {
    try { $f(); echo $l, ": no exception\n"; }
    catch (Throwable $e) { echo $l, ": ", get_class($e), ": ", $e->getMessage(), "\n"; }
}
t("getimagesize", fn() => getimagesize($p));
t("exif_imagetype", fn() => exif_imagetype($p));
t("exif_read_data", fn() => exif_read_data($p));
t("exif_thumbnail", fn() => exif_thumbnail($p));
t("imagecreatefrompng", fn() => imagecreatefrompng($p));
t("imagecreatefromjpeg", fn() => imagecreatefromjpeg($p));
t("iptcembed", fn() => iptcembed("x", $p));
$image = imagecreatetruecolor(1, 1);
t("imagepng", fn() => imagepng($image, $p));
t("imagejpeg", fn() => imagejpeg($image, $p));
t("mime_content_type", fn() => mime_content_type($p));
t("finfo_file", function () use ($p) { $f = finfo_open(FILEINFO_MIME_TYPE); return finfo_file($f, $p); });
t("finfo::file", function () use ($p) { $f = new finfo(FILEINFO_MIME_TYPE); return $f->file($p); });
t("finfo_open", fn() => finfo_open(FILEINFO_MIME_TYPE, $p));
"#;

/// Reference output of [`IMAGE_PHP`] under php 8.5.
const IMAGE_EXPECTED: &str = "\
getimagesize: ValueError: getimagesize(): Argument #1 ($filename) must not contain any null bytes
exif_imagetype: ValueError: exif_imagetype(): Argument #1 ($filename) must not contain any null bytes
exif_read_data: ValueError: exif_read_data(): Argument #1 ($file) must not contain any null bytes
exif_thumbnail: ValueError: exif_thumbnail(): Argument #1 ($file) must not contain any null bytes
imagecreatefrompng: ValueError: imagecreatefrompng(): Argument #1 ($filename) must not contain any null bytes
imagecreatefromjpeg: ValueError: imagecreatefromjpeg(): Argument #1 ($filename) must not contain any null bytes
iptcembed: ValueError: iptcembed(): Argument #2 ($filename) must not contain any null bytes
imagepng: TypeError: imagepng(): Argument #2 ($file) must not contain null bytes
imagejpeg: TypeError: imagejpeg(): Argument #2 ($file) must not contain null bytes
mime_content_type: TypeError: mime_content_type(): Argument #1 ($filename) must not contain any null bytes
finfo_file: ValueError: finfo_file(): Argument #2 ($filename) must not contain any null bytes
finfo::file: ValueError: finfo::file(): Argument #1 ($filename) must not contain any null bytes
finfo_open: ValueError: finfo_open(): Argument #2 ($magic_database) must not contain any null bytes
";

/// Prelude image, exif and fileinfo functions throw php's own exception for a NUL byte.
#[test]
fn test_nul_byte_image_and_fileinfo_preludes_name_the_public_function() {
    assert_eq!(compile_and_run(IMAGE_PHP), IMAGE_EXPECTED);
}

/// `ZipArchive` and `zip_open()` refuse a NUL byte before any archive is touched.
#[test]
fn test_nul_byte_zip_prelude_names_the_public_method() {
    if skip_without_zip_native("test_nul_byte_zip_prelude_names_the_public_method") { return; }
    let out = compile_and_run(r#"<?php
$p = "/tmp/x" . chr(0) . "y";
function t(string $l, callable $f): void {
    try { $f(); echo $l, ": no exception\n"; }
    catch (Throwable $e) { echo $l, ": ", get_class($e), ": ", $e->getMessage(), "\n"; }
}
t("zip_open", fn() => @zip_open($p));
$zip = new ZipArchive();
t("ZipArchive::open", fn() => $zip->open($p));
$file = __DIR__ . '/nul_prelude.zip';
$zip->open($file, ZipArchive::CREATE | ZipArchive::OVERWRITE);
t("ZipArchive::addFile", fn() => $zip->addFile($p, "a"));
t("ZipArchive::addGlob", fn() => $zip->addGlob($p));
t("ZipArchive::extractTo", fn() => $zip->extractTo($p));
$zip->close();
@unlink($file);
"#);
    assert_eq!(
        out,
        "\
zip_open: ValueError: zip_open(): Argument #1 ($filename) must not contain any null bytes
ZipArchive::open: ValueError: ZipArchive::open(): Argument #1 ($filename) must not contain any null bytes
ZipArchive::addFile: ValueError: ZipArchive::addFile(): Argument #1 ($filepath) must not contain any null bytes
ZipArchive::addGlob: ValueError: ZipArchive::addGlob(): Argument #1 ($pattern) must not contain any null bytes
ZipArchive::extractTo: ValueError: ZipArchive::extractTo(): Argument #1 ($pathto) must not contain any null bytes
"
    );
}

/// The tidy file readers name the function or method php names, not the inner `file_get_contents()`.
#[test]
fn test_nul_byte_tidy_prelude_names_the_public_function() {
    if skip_without_tidy_native("test_nul_byte_tidy_prelude_names_the_public_function") { return; }
    let out = compile_and_run(r#"<?php
$p = "/tmp/x" . chr(0) . "y";
function t(string $l, callable $f): void {
    try { $f(); echo $l, ": no exception\n"; }
    catch (Throwable $e) { echo $l, ": ", get_class($e), ": ", $e->getMessage(), "\n"; }
}
t("tidy_parse_file", fn() => tidy_parse_file($p));
t("tidy_repair_file", fn() => tidy_repair_file($p));
$tidy = new tidy();
t("tidy::parseFile", fn() => $tidy->parseFile($p));
t("tidy::repairFile", fn() => $tidy->repairFile($p));
t("tidy::__construct", fn() => new tidy($p));
"#);
    assert_eq!(
        out,
        "\
tidy_parse_file: ValueError: tidy_parse_file(): Argument #1 ($filename) must not contain any null bytes
tidy_repair_file: ValueError: tidy_repair_file(): Argument #1 ($filename) must not contain any null bytes
tidy::parseFile: ValueError: tidy::parseFile(): Argument #1 ($filename) must not contain any null bytes
tidy::repairFile: ValueError: tidy::repairFile(): Argument #1 ($filename) must not contain any null bytes
tidy::__construct: ValueError: tidy::__construct(): Argument #1 ($filename) must not contain any null bytes
"
    );
}

/// `simplexml_load_file()`, `XMLWriter` and `DOMDocument::load()` name themselves for a NUL byte.
#[test]
fn test_nul_byte_xml_preludes_name_the_public_function() {
    if skip_without_xml_native("test_nul_byte_xml_preludes_name_the_public_function") { return; }
    let out = compile_and_run(r#"<?php
$p = "/tmp/x" . chr(0) . "y";
function t(string $l, callable $f): void {
    try { $f(); echo $l, ": no exception\n"; }
    catch (Throwable $e) { echo $l, ": ", get_class($e), ": ", $e->getMessage(), "\n"; }
}
t("simplexml_load_file", fn() => simplexml_load_file($p));
$writer = new XMLWriter();
t("XMLWriter::openUri", fn() => $writer->openUri($p));
t("XMLWriter::toUri", fn() => XMLWriter::toUri($p));
t("xmlwriter_open_uri", fn() => xmlwriter_open_uri($p));
$doc = new DOMDocument();
t("DOMDocument::load", fn() => $doc->load($p));
"#);
    assert_eq!(
        out,
        "\
simplexml_load_file: ValueError: simplexml_load_file(): Argument #1 ($filename) must not contain any null bytes
XMLWriter::openUri: ValueError: XMLWriter::openUri(): Argument #1 ($uri) must not contain any null bytes
XMLWriter::toUri: ValueError: XMLWriter::toUri(): Argument #1 ($uri) must not contain any null bytes
xmlwriter_open_uri: ValueError: xmlwriter_open_uri(): Argument #1 ($uri) must not contain any null bytes
DOMDocument::load: ValueError: DOMDocument::load(): Argument #1 ($filename) must not contain any null bytes
"
    );
}
