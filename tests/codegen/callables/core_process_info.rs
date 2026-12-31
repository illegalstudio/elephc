//! Purpose:
//! End-to-end tests for ext/standard's process information builtins: the script identity
//! readers `getmyuid()`, `getmygid()`, `getmyinode()`, `getlastmod()` and
//! `get_current_user()`, and `getrusage()` and `sys_getloadavg()`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core test_core_process_info_`.
//!
//! Key details:
//! - php-src describes the script file it runs; a compiled program's script is its
//!   executable, so the identity is checked against `stat()` of `PHP_BINARY` and the owner's
//!   name against `id -un`, which answers nothing for an unknown uid, as
//!   `get_current_user()` answers `""`.
//! - Resource usage and load averages change between calls, so the fixtures check shapes,
//!   key order and ranges. The parameter binding expectations were taken from PHP 8.5.10
//!   (`php -n`).

use crate::support::*;

/// Verifies the identity readers describe the running executable, through direct calls, a
/// run-time name, `call_user_func()` and a first-class callable.
#[test]
fn test_core_process_info_script_identity_describes_the_executable() {
    let out = compile_and_run(
        r##"<?php
var_dump(getmyuid() === fileowner(PHP_BINARY));
var_dump(getmygid() === filegroup(PHP_BINARY));
var_dump(getmyinode() === fileinode(PHP_BINARY));
var_dump(getlastmod() === filemtime(PHP_BINARY));
var_dump(get_current_user() === trim((string) shell_exec("id -un " . getmyuid() . " 2>/dev/null")));
var_dump(is_int(getmyuid()), is_int(getlastmod()));
$f = "getmyinode";
var_dump($f() === getmyinode(), call_user_func("GETMYGID") === getmygid());
$g = get_current_user(...);
var_dump($g() === get_current_user());
"##,
    );
    assert_eq!(out, "bool(true)\n".repeat(10));
}

/// Verifies the identity still describes the executable when the program was started by a
/// relative path and changed directory before its first identity call, as `PHP_BINARY`
/// does: the stat uses the executable's canonical path (dyld then `realpath()` on Apple
/// targets, the procfs link on Linux), not a path relative to the working directory.
#[test]
fn test_core_process_info_script_identity_survives_relative_start_and_chdir() {
    let out = compile_and_run(
        r##"<?php
if (($argv[1] ?? "") === "child") {
    chdir("/");
    var_dump(getmyinode() === fileinode(PHP_BINARY), getlastmod() === filemtime(PHP_BINARY));
    var_dump(getmyuid() === fileowner(PHP_BINARY), is_int(getmyinode()));
    exit(0);
}
echo shell_exec("cd " . escapeshellarg(dirname(PHP_BINARY)) . " && ./" . escapeshellarg(basename(PHP_BINARY)) . " child");
"##,
    );
    assert_eq!(out, "bool(true)\n".repeat(4));
}

/// Verifies `getrusage()` answers php-src's seventeen integer entries in php-src's order for
/// the process and for its children, with microseconds below one million. Linux splits the
/// CPU time between user and system by sampling ticks, so a short process can report no
/// user time; the check reads their sum.
#[test]
fn test_core_process_info_getrusage_follows_php_src() {
    let out = compile_and_run(
        r##"<?php
for ($i = 0; $i < 200000; $i++) { $x = $i * 2; }
foreach ([getrusage(), getrusage(1), getrusage(mode: 0)] as $usage) {
    echo implode(",", array_keys($usage)), "\n";
    $valid = true;
    foreach ($usage as $value) { $valid = $valid && is_int($value) && $value >= 0; }
    var_dump($valid, $usage["ru_utime.tv_usec"] < 1000000, $usage["ru_stime.tv_usec"] < 1000000);
}
$usage = getrusage();
$cpu = ($usage["ru_utime.tv_sec"] + $usage["ru_stime.tv_sec"]) * 1000000 + $usage["ru_utime.tv_usec"] + $usage["ru_stime.tv_usec"];
var_dump($usage["ru_maxrss"] > 0, $cpu > 0);
"##,
    );
    let keys = "ru_oublock,ru_inblock,ru_msgsnd,ru_msgrcv,ru_maxrss,ru_ixrss,ru_idrss,ru_minflt,ru_majflt,\
ru_nsignals,ru_nvcsw,ru_nivcsw,ru_nswap,ru_utime.tv_usec,ru_utime.tv_sec,ru_stime.tv_usec,ru_stime.tv_sec\n";
    let checks = "bool(true)\nbool(true)\nbool(true)\n";
    assert_eq!(out, format!("{keys}{checks}{keys}{checks}{keys}{checks}bool(true)\nbool(true)\n"));
}

/// Verifies `getrusage()`'s `$mode` binds by PHP's `int` rules in a coercive file, for direct
/// calls and for a run-time name: strings and floats convert with PHP's deprecations, `null`
/// is deprecated, and a non-numeric string or an array throws `TypeError`.
#[test]
fn test_core_process_info_getrusage_binds_mode_coercively() {
    let out = compile_and_run(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { echo $no, "|", $message, "\n"; return true; });
function pick(): string { $names = ["strlen", "getrusage"]; return $names[random_int(1, 1)]; }
$f = pick();
foreach (["1", true, null, 1.5, "1.5", " 1", -1, PHP_INT_MAX] as $mode) {
    $direct = count(getrusage($mode));
    $dynamic = count($f($mode));
    echo $direct, " ", $dynamic, "\n";
}
try { getrusage(pick() === "getrusage" ? "x" : 1); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { $f([1]); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
echo count(call_user_func($f, "0")), "\n";
"##,
    );
    let null = "8192|getrusage(): Passing null to parameter #1 ($mode) of type int is deprecated\n";
    let float = "8192|Implicit conversion from float 1.5 to int loses precision\n";
    let float_string = "8192|Implicit conversion from float-string \"1.5\" to int loses precision\n";
    let refused = |given: &str| format!("getrusage(): Argument #1 ($mode) must be of type int, {given} given\n");
    assert_eq!(
        out,
        format!(
            "17 17\n17 17\n{null}{null}17 17\n{float}{float}17 17\n{float_string}{float_string}17 17\n17 17\n17 17\n17 17\n{}{}17\n",
            refused("string"),
            refused("array"),
        )
    );
}

/// Verifies a strict file refuses every `$mode` that is not an int, through direct calls, a
/// run-time name and `call_user_func()`, as PHP 8.5.10 does.
#[test]
fn test_core_process_info_getrusage_strict_types_refuses_non_int_mode() {
    let out = compile_and_run(
        r##"<?php
declare(strict_types=1);
function pick(): string { $names = ["strlen", "getrusage"]; return $names[random_int(1, 1)]; }
$f = pick();
try { getrusage("1"); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { getrusage(1.0); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { $f(true); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { $f(null); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { call_user_func($f, "0"); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
echo count(getrusage(1)), " ", count($f(0)), "\n";
"##,
    );
    let refused = |given: &str| format!("getrusage(): Argument #1 ($mode) must be of type int, {given} given\n");
    assert_eq!(
        out,
        format!(
            "{}{}{}{}{}17 17\n",
            refused("string"),
            refused("float"),
            refused("true"),
            refused("null"),
            refused("string"),
        )
    );
}

/// Verifies an object given straight to an `int` builtin parameter throws PHP's `TypeError`
/// with its class name, an enum case included, in coercive and strict files. The shared
/// guard used to fall through to the int conversion, which has no object case, so
/// `getrusage(new Box())`, `set_time_limit(new Box())` and `assert_options(new Box())` did
/// not compile; PHP 8.5.10 prints these messages.
#[test]
fn test_core_process_info_int_arguments_refuse_objects() {
    let out = compile_and_run(
        r##"<?php
namespace App\Model;
set_error_handler(function (int $no, string $message): bool { echo $no, "|", $message, "\n"; return true; });
class Box {}
enum Suit { case Hearts; }
try { getrusage(new Box()); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
try { getrusage(Suit::Hearts); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
try { set_time_limit(new Box()); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
try { assert_options(new Box()); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
echo ini_get("max_execution_time"), "\n";
"##,
    );
    assert_eq!(
        out,
        "getrusage(): Argument #1 ($mode) must be of type int, App\\Model\\Box given\n\
getrusage(): Argument #1 ($mode) must be of type int, App\\Model\\Suit given\n\
set_time_limit(): Argument #1 ($seconds) must be of type int, App\\Model\\Box given\n\
8192|Function assert_options() is deprecated since 8.3\n\
assert_options(): Argument #1 ($option) must be of type int, App\\Model\\Box given\n0\n"
    );
    let strict = compile_and_run(
        r##"<?php
declare(strict_types=1);
class Box {}
try { getrusage(new Box()); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"##,
    );
    assert_eq!(strict, "getrusage(): Argument #1 ($mode) must be of type int, Box given\n");
}

/// Verifies the refused object is named by its runtime class, as PHP 8.5.10 does: a `Child`
/// passed through a `Base` parameter reports `Child given` at the `int` parameters of
/// `getrusage()` and `set_time_limit()` and at the `bool` parameters of `parse_ini_string()`
/// and `highlight_string()`. Both guards used to print the declared class, `Base`.
#[test]
fn test_core_process_info_scalar_guards_name_the_runtime_class() {
    let out = compile_and_run(
        r##"<?php
class Base {}
class Child extends Base {}
function probe(Base $x): void {
    try { getrusage($x); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { set_time_limit($x); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { parse_ini_string("a=1", $x); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
    try { highlight_string("x", $x); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
}
probe(new Child());
probe(new Base());
"##,
    );
    let messages = |class: &str| {
        format!(
            "getrusage(): Argument #1 ($mode) must be of type int, {class} given\n\
set_time_limit(): Argument #1 ($seconds) must be of type int, {class} given\n\
parse_ini_string(): Argument #2 ($process_sections) must be of type bool, {class} given\n\
highlight_string(): Argument #2 ($return) must be of type bool, {class} given\n"
        )
    };
    assert_eq!(out, format!("{}{}", messages("Child"), messages("Base")));
}

/// Verifies `sys_getloadavg()` answers a list of three non-negative floats, which array
/// functions accept as an array.
#[test]
fn test_core_process_info_sys_getloadavg_answers_three_floats() {
    let out = compile_and_run(
        r##"<?php
$loads = sys_getloadavg();
var_dump(count($loads), array_is_list($loads));
echo json_encode(array_map("is_float", $loads)), "\n";
var_dump($loads[0] >= 0.0 && $loads[1] >= 0.0 && $loads[2] >= 0.0);
$f = "sys_getloadavg";
var_dump(count($f()), count(call_user_func("SYS_GETLOADAVG")));
"##,
    );
    assert_eq!(out, "int(3)\nbool(true)\n[true,true,true]\nbool(true)\nint(3)\nint(3)\n");
}

/// Checks direct and callable dispatch when Magician parses the fragment at runtime.
#[test]
fn test_core_process_info_sys_getloadavg_in_dynamic_eval() {
    let out = compile_and_run(
        r##"<?php
$source = '
$loads = sys_getloadavg();
echo count($loads), ":";
foreach ($loads as $value) {
    echo is_float($value) && $value >= 0.0 ? "1" : "0";
}
$via_callable = call_user_func("SYS_GETLOADAVG");
echo ":", count($via_callable);
';
eval($source . " // " . $argc);
"##,
    );
    assert_eq!(out, "3:111:3");
}

/// Verifies `eval()` reaches the same runtime routines through the runtime bridge: the same
/// identity, php-src's keys, three load averages, `$mode`'s `TypeError` and the
/// zero-argument `ArgumentCountError`.
#[test]
fn test_core_process_info_eval_runs_the_compiled_routines() {
    let out = compile_and_run(
        r##"<?php
$uid = getmyuid(); $gid = getmygid(); $inode = getmyinode(); $time = getlastmod(); $user = get_current_user();
eval('var_dump(getmyuid() === $uid, getmygid() === $gid, getmyinode() === $inode, getlastmod() === $time, get_current_user() === $user);');
eval('$usage = getrusage(1); echo count($usage), " ", array_keys($usage)[0], " ", array_keys($usage)[16], "\n";');
eval('$loads = sys_getloadavg(); var_dump(count($loads), is_float($loads[2]));');
eval('try { getrusage("x"); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }');
eval('try { getmyuid(1); } catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; }');
"##,
    );
    assert_eq!(
        out,
        "bool(true)\nbool(true)\nbool(true)\nbool(true)\nbool(true)\n\
17 ru_oublock ru_stime.tv_sec\nint(3)\nbool(true)\n\
getrusage(): Argument #1 ($mode) must be of type int, string given\n\
getmyuid() expects exactly 0 arguments, 1 given\n"
    );
}
