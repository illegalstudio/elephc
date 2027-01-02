//! Purpose:
//! End-to-end tests of `copy()`: what it does to the destination when it fails, its warnings, and
//! files larger than its buffer, compiled and inside `eval()`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness (mounted by `tests/codegen/io.rs`).
//!
//! Key details:
//! - Every expectation is the output of PHP 8.5.10.
//! - Nothing here depends on a refused permission, because CI may run as root.

use super::*;

/// A missing source, unusable destinations, an empty file, one file under several names,
/// the permissions of a new file, empty paths, and a file of several buffers.
const COPIES: &str = r###"set_error_handler(function ($n, $m) { echo "[$n] $m\n"; return true; });
file_put_contents("keep", "precious");
file_put_contents("empty", "");
file_put_contents("long", str_repeat("z", 100));
mkdir("dir");
chmod("keep", 0600);
umask(022);
var_dump(copy("missing", "keep"), file_get_contents("keep"));
var_dump(copy("missing", "nodir/x"), copy("keep", "nodir/x"));
var_dump(copy("empty", "e2"), filesize("e2"));
var_dump(copy("dir", "d2"), copy("keep", "dir"), copy("missing", "dir"));
symlink("keep", "soft");
link("keep", "hard");
var_dump(copy("keep", "keep"), copy("keep", "soft"), copy("hard", "keep"), file_get_contents("keep"));
var_dump(copy("soft", "new"), is_link("new"), (fileperms("new") & 0777) === 0644);
var_dump(copy("keep", "long"), file_get_contents("long"));
foreach ([["", "x"], ["keep", ""], ["missing", ""]] as $paths) {
    try { var_dump(copy($paths[0], $paths[1])); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
}
$bytes = "";
for ($i = 0; $i < 5000; $i++) { $bytes .= chr($i % 256) . "$i,"; }
file_put_contents("big", $bytes);
var_dump(strlen($bytes), copy("big", "big2"), file_get_contents("big2") === $bytes);
"###;

/// What [`COPIES`] prints.
const COPIES_EXPECTED: &str = "[2] copy(missing): Failed to open stream: No such file or directory\n\
bool(false)\n\
string(8) \"precious\"\n\
[2] copy(missing): Failed to open stream: No such file or directory\n\
[2] copy(nodir/x): Failed to open stream: No such file or directory\n\
bool(false)\n\
bool(false)\n\
bool(true)\n\
int(0)\n\
[2] copy(): The first argument to copy() function cannot be a directory\n\
[2] copy(): The second argument to copy() function cannot be a directory\n\
[2] copy(missing): Failed to open stream: No such file or directory\n\
bool(false)\n\
bool(false)\n\
bool(false)\n\
bool(false)\n\
bool(false)\n\
bool(false)\n\
string(8) \"precious\"\n\
bool(true)\n\
bool(false)\n\
bool(true)\n\
bool(true)\n\
string(8) \"precious\"\n\
Path must not be empty\n\
Path must not be empty\n\
[2] copy(missing): Failed to open stream: No such file or directory\n\
bool(false)\n\
int(28890)\n\
bool(true)\n\
bool(true)\n";

/// Verifies `copy()` in compiled code. Before the fix a source that does not exist emptied the
/// destination.
#[test]
fn test_copy_keeps_the_destination_when_it_fails() {
    assert_eq!(compile_and_run(&format!("<?php\n{COPIES}")), COPIES_EXPECTED);
}

/// Verifies `copy()` inside `eval()`, where a file copied onto itself was emptied.
#[test]
fn test_copy_keeps_the_destination_when_it_fails_inside_eval() {
    let out = compile_and_run(&format!("<?php\neval(<<<'CODE'\n{COPIES}CODE);\n"));
    assert_eq!(out, COPIES_EXPECTED);
}

/// Verifies that a copy of 16 MiB needs less than one MiB of the heap, and that neither a copy, a
/// failed one, nor a warning handler that throws leaves anything allocated.
#[test]
fn test_copy_does_not_hold_the_file_in_memory() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
$file = fopen("big", "w");
$line = str_repeat("0123456789abcdef", 1024);
for ($i = 0; $i < 1024; $i++) { fwrite($file, $line); }
fclose($file);
unset($line);
var_dump(copy("big", "big" . $argc), filesize("big1"));
var_dump(@copy("missing" . $argc, "big1"), filesize("big1"));
set_error_handler(function ($n, $m) { throw new Exception($m); });
try { copy("missing" . $argc, "big1"); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
restore_error_handler();
echo filesize("big1");
"#,
    );
    assert!(output.success, "{}", output.stderr);
    assert_eq!(
        output.stdout,
        "bool(true)\nint(16777216)\nbool(false)\nint(16777216)\n\
copy(missing1): Failed to open stream: No such file or directory\n16777216"
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
    let peak = output.stderr.split("peak_live_bytes=").nth(1).and_then(|rest| rest.split_whitespace().next());
    let peak: usize = peak.and_then(|bytes| bytes.parse().ok()).expect("the heap checker's peak");
    assert!(peak < 1024 * 1024, "{}", output.stderr);
}

/// Verifies that the source is closed when the destination does not open and the warning handler
/// throws, in compiled code and inside `eval()`.
#[test]
fn test_copy_closes_the_source_when_the_handler_throws() {
    let out = compile_and_run(
        r#"<?php
file_put_contents("src", "data");
set_error_handler(function ($n, $m) { throw new Exception($m); });
$open = count(scandir("/dev/fd"));
for ($i = 0; $i < 5; $i++) {
    try { copy("src", "missing/dest"); } catch (Exception $e) { echo "."; }
}
echo count(scandir("/dev/fd")) - $open;
for ($i = 0; $i < 5; $i++) {
    try { eval('copy("src", "missing/dest");'); } catch (Exception $e) { echo "."; }
}
echo count(scandir("/dev/fd")) - $open, $e->getMessage();
"#,
    );
    assert_eq!(
        out,
        ".....0.....0copy(missing/dest): Failed to open stream: No such file or directory"
    );
}
