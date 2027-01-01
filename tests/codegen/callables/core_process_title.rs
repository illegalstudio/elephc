//! Purpose:
//! End-to-end tests for `chroot()`, `cli_set_process_title()` and `cli_get_process_title()`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core test_core_process_title_`.
//!
//! Key details:
//! - The title expectations were taken from PHP 8.5.10's CLI (`php -n`) on the same fixtures.
//!   PHP builds `chroot()` only into CLI-like SAPIs, and the local PHP does not have it, so its
//!   expectations follow php-src's `PHP_FUNCTION(chroot)`: a failure warns
//!   `chroot(): <strerror> (errno <n>)`.
//! - The tests run unprivileged, so a `chroot()` that would succeed fails with `EPERM` instead;
//!   only the missing-directory error is the same on every target.
//! - `/proc/<pid>/cmdline` shows the title on Linux only, and not under qemu-user.

use crate::support::*;

/// Verifies the title starts empty, binds `string` by PHP's coercive rules, keeps NUL bytes,
/// refuses a title longer than the area, and leaves `$argv`, `getopt()` and the environment
/// intact.
#[test]
fn test_core_process_title_sets_reads_and_binds_the_title() {
    let outputs = compile_and_run_per_argv(
        r##"<?php
set_error_handler(function (int $no, string $msg): bool { echo "[$no] $msg\n"; return true; });
class Name { public function __toString(): string { return "from object"; } }
var_dump(cli_get_process_title());
var_dump(cli_set_process_title("first"), cli_get_process_title());
var_dump(cli_set_process_title(123), cli_get_process_title());
var_dump(cli_set_process_title(1.5), cli_get_process_title());
var_dump(cli_set_process_title(true), cli_get_process_title());
var_dump(cli_set_process_title(null), cli_get_process_title());
var_dump(cli_set_process_title(new Name()), cli_get_process_title());
var_dump(cli_set_process_title("a\0b"), bin2hex(cli_get_process_title()));
var_dump(cli_set_process_title(str_repeat("x", 4 << 20)), bin2hex(cli_get_process_title()));
function pick(mixed $v): mixed { return $v; }
try { cli_set_process_title(pick([])); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
try { cli_set_process_title(pick(new stdClass())); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
echo implode(",", array_slice($argv, 1)), " ", json_encode(getopt("x:")), "\n";
putenv("ELEPHC_TITLE_PROBE=kept");
echo getenv("ELEPHC_TITLE_PROBE"), " ", getenv("PATH") !== false ? "path" : "no path", "\n";
"##,
        &[&["-x", "value", "tail"]],
    );
    assert_eq!(
        outputs[0],
        "string(0) \"\"\n\
         bool(true)\nstring(5) \"first\"\n\
         bool(true)\nstring(3) \"123\"\n\
         bool(true)\nstring(3) \"1.5\"\n\
         bool(true)\nstring(1) \"1\"\n\
         [8192] cli_set_process_title(): Passing null to parameter #1 ($title) of type string is deprecated\n\
         bool(true)\nstring(0) \"\"\n\
         bool(true)\nstring(11) \"from object\"\n\
         bool(true)\nstring(6) \"610062\"\n\
         [2] cli_set_process_title(): cli_set_process_title had an error: Too long\n\
         bool(false)\nstring(6) \"610062\"\n\
         cli_set_process_title(): Argument #1 ($title) must be of type string, array given\n\
         cli_set_process_title(): Argument #1 ($title) must be of type string, stdClass given\n\
         -x,value,tail {\"x\":\"value\"}\n\
         kept path\n"
    );
}

/// Verifies a title that does not fit or holds a NUL byte before php 8.5: the title is copied as
/// a C string, so it is shortened without a warning. The expectations follow php-src 8.4's
/// `set_ps_title()`, which ends it with `strlcpy()`.
#[test]
fn test_core_process_title_shortens_the_title_before_php_8_5() {
    use elephc::php_version::PhpVersion;
    let source = r##"<?php
set_error_handler(function (int $no, string $msg): bool { echo "[$no] $msg\n"; return true; });
var_dump(cli_set_process_title("a\0b"), bin2hex(cli_get_process_title()));
var_dump(cli_set_process_title("\0"), cli_get_process_title(), cli_set_process_title("whole"), cli_get_process_title());
var_dump(cli_set_process_title(str_repeat("x", 4 << 20)));
$title = cli_get_process_title();
var_dump(strlen($title) > 5, strlen($title) < 4 << 20, trim($title, "x"));
// The longest title that fits keeps its length, and one more byte is dropped.
var_dump(cli_set_process_title(str_repeat("y", strlen($title))), strlen(cli_get_process_title()) === strlen($title));
var_dump(cli_set_process_title(str_repeat("z", strlen($title) + 1)), cli_get_process_title() === str_repeat("z", strlen($title)));
"##;
    for version in [PhpVersion::Php80, PhpVersion::Php84] {
        assert_eq!(
            compile_and_run_with_php_version(source, version),
            "bool(true)\nstring(2) \"61\"\n\
             bool(true)\nstring(0) \"\"\nbool(true)\nstring(5) \"whole\"\n\
             bool(true)\n\
             bool(true)\nbool(true)\nstring(0) \"\"\n\
             bool(true)\nbool(true)\n\
             bool(true)\nbool(true)\n",
            "{version:?}"
        );
    }
}

/// Verifies every call form reaches the same title, and that strict mode refuses what is not
/// a string, as PHP's CLI does.
#[test]
fn test_core_process_title_call_forms_and_strict_types() {
    let out = compile_and_run(
        r##"<?php
$f = "cli_set_process_title";
var_dump($f("dyn"), call_user_func("cli_get_process_title"));
$g = cli_get_process_title(...);
var_dump($g());
var_dump(\CLI_SET_PROCESS_TITLE("upper"), Cli_Get_Process_Title());
var_dump(cli_set_process_title(title: "named"), cli_get_process_title());
var_dump(call_user_func_array("cli_set_process_title", ["title" => "spread"]), cli_get_process_title());
"##,
    );
    assert_eq!(
        out,
        "bool(true)\nstring(3) \"dyn\"\nstring(3) \"dyn\"\n\
         bool(true)\nstring(5) \"upper\"\n\
         bool(true)\nstring(5) \"named\"\n\
         bool(true)\nstring(6) \"spread\"\n"
    );
    let out = compile_and_run(
        r##"<?php
declare(strict_types=1);
function pick(mixed $v): mixed { return $v; }
foreach ([7, 1.5, true, null, "ok"] as $v) {
    try { var_dump(cli_set_process_title(pick($v))); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
}
try { var_dump(cli_set_process_title(7)); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
$f = "cli_set_process_title";
try { var_dump($f(8)); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
try { var_dump(call_user_func("cli_set_process_title", 9)); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
"##,
    );
    assert_eq!(
        out,
        "cli_set_process_title(): Argument #1 ($title) must be of type string, int given\n\
         cli_set_process_title(): Argument #1 ($title) must be of type string, float given\n\
         cli_set_process_title(): Argument #1 ($title) must be of type string, true given\n\
         cli_set_process_title(): Argument #1 ($title) must be of type string, null given\n\
         bool(true)\n\
         cli_set_process_title(): Argument #1 ($title) must be of type string, int given\n\
         cli_set_process_title(): Argument #1 ($title) must be of type string, int given\n\
         cli_set_process_title(): Argument #1 ($title) must be of type string, int given\n"
    );
}

/// Verifies run-time names, a namespaced call, a run-time spread and `eval()` reach the same
/// routines, the title set in either being the one both read, and that `PHP_CLI_PROCESS_TITLE`
/// is `true` in both on every target. PHP 8.5.10 prints the title lines; the `chroot()` lines
/// follow php-src.
#[test]
fn test_core_process_title_runtime_names_namespaces_and_eval() {
    let out = compile_and_run(
        r##"<?php
namespace App;
set_error_handler(function (int $no, string $message): bool { echo $no, "|", $message, "\n"; return true; });
function pick(string $name): string { $names = ["strlen", $name]; return $names[random_int(1, 1)]; }
$set = pick("cli_set_process_title");
$get = pick("cli_get_process_title");
$root = pick("chroot");
var_dump($set(7), $get(), cli_get_process_title());
try { $set(pick("x") === "x" ? [] : "y"); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
try { $root("a\0b"); } catch (\ValueError $e) { echo $e->getMessage(), "\n"; }
var_dump($root("/definitely/missing/elephc"));
var_dump(\cli_set_process_title(...[pick("x")]), CLI_GET_PROCESS_TITLE());
var_dump(PHP_CLI_PROCESS_TITLE);
eval('var_dump(PHP_CLI_PROCESS_TITLE, cli_set_process_title("from eval"), cli_get_process_title()); try { chroot("a\0b"); } catch (\ValueError $e) { echo $e->getMessage(), "\n"; }');
echo cli_get_process_title(), "\n";
"##,
    );
    // XNU refuses an unprivileged chroot() before it looks the directory up.
    let missing = if cfg!(target_os = "linux") || out.contains("|chroot(): No such file") {
        "No such file or directory (errno 2)"
    } else {
        "Operation not permitted (errno 1)"
    };
    assert_eq!(
        out,
        format!(
            "bool(true)\nstring(1) \"7\"\nstring(1) \"7\"\n\
             cli_set_process_title(): Argument #1 ($title) must be of type string, array given\n\
             chroot(): Argument #1 ($directory) must not contain any null bytes\n\
             2|chroot(): {missing}\nbool(false)\n\
             bool(true)\nstring(1) \"x\"\n\
             bool(true)\n\
             bool(true)\nbool(true)\nstring(9) \"from eval\"\n\
             chroot(): Argument #1 ($directory) must not contain any null bytes\n\
             from eval\n"
        )
    );
}

/// Verifies the title overwrites the process's argument area, which `/proc/<pid>/cmdline`
/// reads, padded with NUL bytes as php-src's CLI pads it, for the process itself and for `ps`.
///
/// qemu-user answers a process's own `cmdline` from its copy of the guest arguments, which the
/// title never reaches, so the fixture reports `emulated` when the kernel's view, read by a
/// child process, differs from the process's own view before any title is set.
#[cfg(target_os = "linux")]
#[test]
fn test_core_process_title_shows_in_proc_cmdline() {
    let outputs = compile_and_run_per_argv(
        r##"<?php
function cmdline(string $who): string { $h = fopen("/proc/$who/cmdline", "r"); $t = (string) stream_get_contents($h); fclose($h); return $t; }
$before = cmdline("self");
if ((string) shell_exec("cat /proc/" . getmypid() . "/cmdline") !== $before) {
    echo "emulated\n";
    exit;
}
var_dump(cli_set_process_title("renamed"));
$after = cmdline("self");
echo strlen($before) === strlen($after) ? "same length" : "length changed", "\n";
echo $after === "renamed" . str_repeat("\0", strlen($after) - 7) ? "title shown" : bin2hex($after), "\n";
echo (string) shell_exec("cat /proc/" . getmypid() . "/cmdline") === $after ? "ps sees it" : "ps differs", "\n";
"##,
        &[&["one", "two"]],
    );
    if outputs[0] != "emulated\n" {
        assert_eq!(outputs[0], "bool(true)\nsame length\ntitle shown\nps sees it\n");
    }
}

/// Verifies `chroot()` warns with `strerror()` and errno and answers `false` when the directory
/// is missing or the process may not change its root, and refuses a NUL byte or an array.
///
/// Linux reports a missing directory before a missing privilege, while XNU checks the
/// privilege first, so an unprivileged macOS process sees `EPERM` for both calls.
#[test]
fn test_core_process_title_chroot_failures() {
    let out = compile_and_run(
        r##"<?php
set_error_handler(function (int $no, string $msg): bool { echo "[$no] $msg\n"; return true; });
echo getmyuid() === 0 ? "root" : "user", "\n";
var_dump(chroot("/definitely/missing/elephc/dir"));
try { chroot("a\0b"); } catch (\ValueError $e) { echo $e->getMessage(), "\n"; }
function pick(mixed $v): mixed { return $v; }
try { chroot(pick("a\0b")); } catch (\ValueError $e) { echo $e->getMessage(), "\n"; }
try { chroot(pick([])); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
$cwd = getcwd();
var_dump(chroot(directory: "/"));
echo getcwd() === "/" ? "at the root" : (getcwd() === $cwd ? "cwd kept" : "cwd moved"), "\n";
"##,
    );
    let root = out.starts_with("root\n");
    let missing = if root || cfg!(target_os = "linux") {
        "[2] chroot(): No such file or directory (errno 2)"
    } else {
        "[2] chroot(): Operation not permitted (errno 1)"
    };
    let tail = if root {
        "bool(true)\nat the root\n".to_string()
    } else {
        "[2] chroot(): Operation not permitted (errno 1)\nbool(false)\ncwd kept\n".to_string()
    };
    let expected = format!(
        "{}\n{missing}\nbool(false)\n\
         chroot(): Argument #1 ($directory) must not contain any null bytes\n\
         chroot(): Argument #1 ($directory) must not contain any null bytes\n\
         chroot(): Argument #1 ($directory) must be of type string, array given\n{tail}",
        if root { "root" } else { "user" },
    );
    assert_eq!(out, expected);
}
