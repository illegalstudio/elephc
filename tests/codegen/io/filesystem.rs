//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of I/O filesystem, including mkdir rmdir, copy unlink, and rename file.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use super::*;

/// Verifies mkdir, rmdir, and is_dir by creating a directory, confirming it
/// exists, removing it, and confirming it no longer exists.
#[test]
fn test_fread_inside_user_function_does_not_overwrite_other_locals() {
    // Regression for a frame-layout bug: when fread() was used inside a user
    // function and its result was assigned to a local variable, the codegen
    // inference fell back to PhpType::Mixed (8-byte slot) instead of Str
    // (16-byte). The store path still wrote the string as a 16-byte (ptr+len)
    // pair, so the second 8 bytes clobbered the adjacent local — typically
    // the just-opened $f resource — and the next fclose($f) crashed because
    // it tried to mixed-unbox an integer length.
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
file_put_contents("readfn.txt", "elephc");
function read_back() {
    $f = fopen("readfn.txt", "r");
    $r = fread($f, 64);
    fclose($f);
    return $r;
}
echo read_back();
unlink("readfn.txt");
"#,
    );
    assert_eq!(out, "elephc");
}

/// Verifies compiled PHP output for mkdir rmdir.
#[test]
fn test_mkdir_rmdir() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
mkdir("testdir");
if (is_dir("testdir")) { echo "made"; }
rmdir("testdir");
if (!is_dir("testdir")) { echo "gone"; }
"#,
    );
    assert_eq!(out, "madegone");
}

/// Verifies copy, unlink, and file existence by creating a file, copying it,
/// reading through the copy, deleting both files, and confirming removal.
#[test]
fn test_copy_unlink() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
file_put_contents("orig.txt", "content");
copy("orig.txt", "dup.txt");
echo file_get_contents("dup.txt");
unlink("dup.txt");
if (!file_exists("dup.txt")) { echo "|gone"; }
unlink("orig.txt");
"#,
    );
    assert_eq!(out, "content|gone");
}

/// Verifies rename by creating a file, renaming it, confirming the new name
/// holds the data, confirming the old name is gone, and cleaning up.
#[test]
fn test_rename_file() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
file_put_contents("old.txt", "data");
rename("old.txt", "new.txt");
echo file_get_contents("new.txt");
if (!file_exists("old.txt")) { echo "|moved"; }
unlink("new.txt");
"#,
    );
    assert_eq!(out, "data|moved");
}

/// Verifies getcwd returns a non-empty string (platform-independent check).
#[test]
fn test_getcwd() {
    let out = compile_and_run(
        r#"<?php
$cwd = getcwd();
if (strlen($cwd) > 0) { echo "ok"; }
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies sys_get_temp_dir returns a path containing "tmp" (case-insensitive
/// check to cover Linux, macOS, and Windows temp naming).
#[test]
fn test_sys_get_temp_dir() {
    let out = compile_and_run(
        r#"<?php
$tmp = sys_get_temp_dir();
echo $tmp;
"#,
    );
    assert!(out.contains("tmp") || out.contains("Tmp"));
}

/// Verifies chdir changes the working directory and getcwd reflects the new
/// path, confirming the change by checking path length increased after chdir.
#[test]
fn test_chdir_getcwd() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
mkdir("subdir");
$before = getcwd();
chdir("subdir");
$after = getcwd();
if (strlen($after) > strlen($before)) { echo "changed"; }
chdir("..");
rmdir("subdir");
"#,
    );
    assert_eq!(out, "changed");
}

/// Verifies scandir by creating two files, confirming all four entries (. .. a.txt b.txt)
/// appear in the result, and cleaning up the directory.
#[test]
fn test_scandir() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
mkdir("sd");
file_put_contents("sd/a.txt", "a");
file_put_contents("sd/b.txt", "b");
$files = scandir("sd");
if (
    count($files) == 4 &&
    in_array(".", $files) &&
    in_array("..", $files) &&
    in_array("a.txt", $files) &&
    in_array("b.txt", $files)
) {
    echo "ok";
}
unlink("sd/a.txt");
unlink("sd/b.txt");
rmdir("sd");
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies scandir() releases every entry name with its array (#2932): the AArch64 runtime
/// persisted each name before `__rt_array_push_str` persisted it again, leaking one string per
/// entry on macOS and linux-aarch64 while x86_64 stayed clean.
#[test]
fn test_scandir_entry_names_heap_debug_clean() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
$d = __DIR__ . "/sd2932";
@mkdir($d);
touch($d . "/a");
touch($d . "/bb");
$a = scandir($d);
echo count($a), "\n";
unset($a);
echo count(scandir($d)), "\n";
unlink($d . "/a");
unlink($d . "/bb");
rmdir($d);
"#,
    );
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "4\n4\n");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Verifies glob by creating two files matching a pattern, confirming both
/// are returned with their full paths, and cleaning up.
#[test]
fn test_glob_fn() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
mkdir("gd");
file_put_contents("gd/g1.txt", "a");
file_put_contents("gd/g2.txt", "b");
$matches = glob("gd/*.txt");
if (
    count($matches) == 2 &&
    in_array("gd/g1.txt", $matches) &&
    in_array("gd/g2.txt", $matches)
) {
    echo "ok";
}
unlink("gd/g1.txt");
unlink("gd/g2.txt");
rmdir("gd");
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies tempnam creates a unique file in the given directory and that it
/// exists immediately, then cleans up the temporary file.
#[test]
fn test_glob_stream_wrapper_iterates_matches() {
    // Phase 6: opendir("glob://pattern") returns a synthetic directory
    // resource backed by libc glob; readdir iterates the matches, closedir
    // releases the gl_pathv, rewinddir restarts the iteration. libc glob
    // returns the matches in sorted order on every target we support.
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
mkdir("gw");
file_put_contents("gw/a.txt", "1");
file_put_contents("gw/b.txt", "2");
$h = opendir("glob://gw/*.txt");
$first = readdir($h);
$second = readdir($h);
$end = readdir($h);
rewinddir($h);
$first_again = readdir($h);
closedir($h);
echo $first . "|" . $second . "|" . ($end === false ? "end" : "x") . "|" . $first_again;
unlink("gw/a.txt");
unlink("gw/b.txt");
rmdir("gw");
"#,
    );
    assert_eq!(out, "gw/a.txt|gw/b.txt|end|gw/a.txt");
}

/// Successful close and a no-match open both retire each native glob envelope.
#[test]
fn test_glob_stream_wrapper_releases_envelope_on_close_and_no_match() {
    let out = compile_and_run_with_heap_debug(r#"<?php
file_put_contents("glob-owned.txt", "sample");
for ($i = 0; $i < 3; $i++) {
    $directory = opendir("glob://glob-owned.*");
    if ($directory !== false) {
        echo "open ";
        closedir($directory);
    }
    if (@opendir("glob://glob-never-matches-*") === false) {
        echo "missing ";
    }
}
unlink("glob-owned.txt");
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "open missing open missing open missing ");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A successful libc glob followed by a failed descriptor duplication releases its owners.
#[test]
fn test_glob_stream_wrapper_releases_envelope_when_dup_fails() {
    let out = compile_and_run_with_heap_debug_and_c_fixture(
        r#"<?php
extern function glob_fixture_disable_stderr(): int;
extern function glob_fixture_restore_stderr(): int;
file_put_contents("glob-dup.txt", "sample");
$disabled = glob_fixture_disable_stderr();
$missing = @opendir("glob://glob-dup.*") === false;
$restored = glob_fixture_restore_stderr();
unlink("glob-dup.txt");
echo $disabled === 1 && $missing && $restored === 1 ? "clean" : "fixture failed";
"#,
        r#"
#include <stdint.h>
#include <unistd.h>

static int saved_stderr = -1;

int64_t glob_fixture_disable_stderr(void) {
    saved_stderr = dup(STDERR_FILENO);
    return saved_stderr >= 0 && close(STDERR_FILENO) == 0;
}

int64_t glob_fixture_restore_stderr(void) {
    if (saved_stderr < 0) {
        return 0;
    }
    int restored = dup2(saved_stderr, STDERR_FILENO);
    close(saved_stderr);
    return restored == STDERR_FILENO;
}
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "clean");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies canonical paths, fallback notices, and rejection of truncated C paths.
#[test]
fn test_tempnam_resolves_directory() {
    let (out, _dir) = compile_and_run_in_dir(
        r##"<?php
function check_tempnam(string $directory, string $expected, string $prefix = "test"): void {
    $path = tempnam($directory, $prefix);
    echo dirname($path) === $expected
        && realpath($path) === $path
        && str_starts_with(basename($path), "test")
        && file_exists($path) ? "ok\n" : "bad\n";
    if ($path !== false) {
        unlink($path);
    }
}

function tempnam_notice(int $level, string $message): bool {
    echo $level === E_NOTICE
        && str_contains($message, "file created in the system") ? "notice\n" : "bad notice\n";
    return true;
}

mkdir("target");
mkdir("nested");
mkdir("nested/inner");
symlink("target", "alias");
$cwd = getcwd();
$target = (string) realpath("target");
check_tempnam($cwd . "/target", $target);
check_tempnam($cwd . "/nested/inner/../../target", $target);
check_tempnam($cwd . "/./target", $target);
check_tempnam("target", $target);
check_tempnam("alias", $target);
check_tempnam("target", $target, "nested/test");

file_put_contents("regular-file", "x");
set_error_handler("tempnam_notice");
$system = (string) realpath(sys_get_temp_dir());
check_tempnam("missing", $system);
check_tempnam("regular-file", $system);
check_tempnam("", $system);
restore_error_handler();

foreach (["target\0ignored", "target"] as $directory) {
    $prefix = $directory === "target" ? "test\0ignored" : "test";
    $argument = $directory === "target" ? "#2" : "#1";
    try {
        tempnam($directory, $prefix);
        echo "accepted null byte\n";
    } catch (ValueError $error) {
        echo str_contains($error->getMessage(), $argument) ? "invalid\n" : "wrong argument\n";
    }
}
echo count(glob("target/*")) === 0 ? "empty\n" : "file leaked\n";
"##,
    );
    assert_eq!(out, "ok\nok\nok\nok\nok\nok\nnotice\nok\nnotice\nok\nok\ninvalid\ninvalid\nempty\n");
}

/// Assembles the Mach-O cdylib runtime to catch invalid GOT fixups for tempnam data.
#[test]
fn test_tempnam_assembles_in_macho_cdylib_mode() {
    use elephc::codegen::{generate_runtime_with_features_mode, RuntimeFeatures};
    use elephc::codegen_support::platform::{Arch, Platform, Target};
    use std::io::{ErrorKind, Write};
    use std::process::{Command, Stdio};

    let assembler = Command::new("clang")
        .args(["-target", "arm64-apple-macos11", "-c", "-x", "assembler"])
        .args(["-", "-o", "/dev/null"])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut assembler = match assembler {
        Ok(assembler) => assembler,
        Err(error) if error.kind() == ErrorKind::NotFound => return,
        Err(error) => panic!("could not start Clang: {error}"),
    };
    let target = Target::new(Platform::MacOS, Arch::AArch64);
    let assembly = generate_runtime_with_features_mode(
        8_388_608, target, RuntimeFeatures::all(), true, true,
    );
    let written = assembler.stdin.take().unwrap().write_all(assembly.as_bytes());
    let output = assembler.wait_with_output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    written.unwrap();
}

/// Verifies compiled PHP output for disk space positive and ordered.
#[test]
fn test_disk_space_positive_and_ordered() {
    let out = compile_and_run(
        r#"<?php
$free = disk_free_space("/");
$total = disk_total_space("/");
echo $free > 0 ? "f" : "F";
echo $total > 0 ? "t" : "T";
echo $total >= $free ? "o" : "O";
"#,
    );
    assert_eq!(out, "fto");
}

/// Verifies invalid disk-space paths return strict PHP `false`, not a successful `0.0` byte count.
#[test]
fn test_disk_space_invalid_path_is_strict_false() {
    let out = compile_and_run(
        r#"<?php
var_dump(disk_free_space("/no/such/path/xyz123"));
var_dump(disk_total_space("/no/such/path/xyz123"));
echo disk_free_space("/no/such/path/xyz123") === false ? "strict" : "!";
"#,
    );
    assert_eq!(out, "bool(false)\nbool(false)\nstrict");
}

/// Verifies disk-space failures keep PHP boolean ordering against negative numbers.
/// Casting the boxed `false` to an integer would make both relational and spaceship
/// results point in the opposite direction because PHP compares a boolean operand by truthiness.
#[test]
fn test_disk_space_invalid_path_uses_false_ordering_rules() {
    let out = compile_and_run(
        r#"<?php
$free = disk_free_space("/no/such/path/xyz123");
$total = disk_total_space("/no/such/path/xyz123");
var_dump($free > -1);
var_dump($free < -1);
var_dump($free <=> -1);
var_dump(-1 <=> $free);
var_dump($total > -1);
var_dump($total <=> -1);
"#,
    );
    assert_eq!(
        out,
        "bool(false)\nbool(true)\nint(-1)\nint(1)\nbool(false)\nint(-1)\n"
    );
}

/// Verifies a successful `disk_free_space()` still behaves as a float after the return type
/// widened to `float|false`.
///
/// Declaring a union changes how a SUCCESSFUL value is carried, not just what it can be, so the
/// success side needs its own guard: `is_float()`, an arithmetic use, and the ordering against
/// `disk_total_space()` that any real caller depends on.
#[test]
fn test_disk_space_success_still_behaves_as_a_float() {
    let out = compile_and_run(
        r#"<?php
$free = disk_free_space(".");
$total = disk_total_space(".");
echo is_float($free) ? "f" : "!";
echo is_float($total) ? "t" : "!";
echo $free > 0 ? "p" : "!";
echo $total >= $free ? "o" : "!";
echo ($free + 1.0) > $free ? "a" : "!";
"#,
    );
    assert_eq!(out, "ftpoa");
}

/// Issue #506: `mkdir()` takes PHP's `$permissions` and `$recursive`.
///
/// Both were absent: the arity was capped at one argument and the runtime hard-coded mode
/// 0755. The fixture keeps the contrast the issue relies on — a missing parent WITHOUT
/// `$recursive` still fails, exactly as in PHP, and creating an existing directory fails
/// either way.
///
/// Every expectation is the host PHP 8.5.10 output for the same fixture, including the octal
/// mode read back with `fileperms()`.
#[test]
fn test_mkdir_permissions_and_recursive() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
var_dump(mkdir("root"));
var_dump(@mkdir("root/a/b"));
var_dump(is_dir("root/a/b"));
var_dump(mkdir("root/a/b", 0777, true));
var_dump(is_dir("root/a"));
var_dump(is_dir("root/a/b"));
var_dump(@mkdir("root/a/b", 0777, true));
var_dump(mkdir("root/x/y/z", 0700, true));
printf("%o\n", fileperms("root/x/y/z") & 0777);
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nbool(false)\nbool(false)\nbool(true)\nbool(true)\nbool(true)\n\
         bool(false)\nbool(true)\n700\n"
    );
}

/// Issue #506: `file_put_contents()` takes PHP's `$flags`, honouring `FILE_APPEND` and
/// `LOCK_EX`.
///
/// The two spellings reach different runtime helpers, so both are exercised: a LITERAL path
/// is known at compile time and skips the phar gate, while a path in a variable goes through
/// the dynamic `maybe_phar` entry point.
///
/// The last pair is the one that pins the LOCK_EX ordering. That combination opens WITHOUT
/// `O_TRUNC` — php-src's `'c'` mode, so a waiting writer cannot have its contents destroyed
/// before it holds the lock — and truncates once locked. Writing a short line over a longer
/// one is what catches a missing truncate: the file would keep the tail.
#[test]
fn test_file_put_contents_flags() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
$f = "log.txt";
var_dump(file_put_contents($f, "a\n", 0));
var_dump(file_put_contents($f, "b\n", 0));
echo file_get_contents($f);
var_dump(file_put_contents($f, "one\n"));
var_dump(file_put_contents($f, "two\n", FILE_APPEND));
var_dump(file_put_contents($f, "three\n", FILE_APPEND | LOCK_EX));
echo file_get_contents($f);
var_dump(file_put_contents($f, "last\n", LOCK_EX));
echo file_get_contents($f);
file_put_contents("literal.txt", "x\n");
file_put_contents("literal.txt", "y\n", FILE_APPEND);
echo file_get_contents("literal.txt");
file_put_contents($f, "a much longer previous line\n");
file_put_contents($f, "short\n", LOCK_EX);
echo file_get_contents($f);
"#,
    );
    assert_eq!(
        out,
        "int(2)\nint(2)\nb\nint(4)\nint(4)\nint(6)\none\ntwo\nthree\nint(5)\nlast\nx\ny\nshort\n"
    );
}

/// Issue #506, raised in review: the two expanded signatures are reachable by the spellings
/// PHP accepts for any builtin — case-insensitively, and fully qualified.
///
/// AGENTS.md asks for this on every PHP-visible builtin that changes, and it is not a
/// formality here: the optional arguments are resolved by a lowering that the name resolution
/// has to reach first, so a signature that only works under one spelling would be a real gap.
///
/// Every expectation is the host PHP 8.5.10 output for the same fixture.
#[test]
fn test_mkdir_and_file_put_contents_optional_arguments_are_case_insensitive() {
    let (out, _dir) = compile_and_run_in_dir(
        r#"<?php
var_dump(MKDIR("upper/deep", 0700, true));
var_dump(is_dir("upper/deep"));
printf("%o\n", fileperms("upper/deep") & 0777);
var_dump(\MkDir("qualified", 0755, false));

$f = "log.txt";
var_dump(FILE_PUT_CONTENTS($f, "one\n"));
var_dump(\File_Put_Contents($f, "two\n", FILE_APPEND));
var_dump(file_put_contents($f, "three\n", FILE_APPEND | LOCK_EX));
echo file_get_contents($f);
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nbool(true)\n700\nbool(true)\nint(4)\nint(4)\nint(6)\none\ntwo\nthree\n"
    );
}

/// `file_put_contents()` into a directory that does not exist fails without writing the
/// data anywhere. On macOS a failed raw `open` returns a POSITIVE errno with the carry flag
/// set; the unchecked result (ENOENT = 2) was used as a descriptor, so the payload went to
/// stderr and the call reported the full byte count. A literal and a runtime-built path are
/// both covered, since they reach the same runtime helper.
#[test]
fn test_file_put_contents_into_a_missing_directory_fails_without_writing() {
    let out = compile_and_run_capture(
        r#"<?php
$literal = file_put_contents("elephc-missing-dir-xyz/out.txt", "SECRET-PAYLOAD-1");
$dir = "elephc-missing-dir-" . strlen("xyz");
$dynamic = file_put_contents($dir . "/out.txt", "SECRET-PAYLOAD-2");
echo ($literal === strlen("SECRET-PAYLOAD-1") ? "wrote" : "failed"), "\n";
echo ($dynamic === strlen("SECRET-PAYLOAD-2") ? "wrote" : "failed"), "\n";
"#,
    );
    assert_eq!(out.stdout, "failed\nfailed\n", "stderr: {}", out.stderr);
    assert!(
        !out.stderr.contains("SECRET-PAYLOAD"),
        "the payload must not reach another descriptor: {}",
        out.stderr
    );
}
