//! Purpose:
//! End-to-end tests for the `ext/standard` alias functions: each alias must behave as the
//! function it names, in compiled code and inside `eval()`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_data standard_aliases` through Rust's test harness.
//!
//! Key details:
//! - Expected output was taken from the PHP 8.5.10 reference binary.
//! - The `eval()` fixtures use literal source, so they compile only the builtins they name.

use crate::support::*;

/// Verifies the scalar, array and string aliases, including case-insensitive and namespaced
/// calls and use as a string callable.
#[test]
fn test_standard_value_aliases_match_their_targets() {
    let out = compile_and_run(
        r#"<?php
namespace Demo;
$a = ['x' => 1, 'y' => null];
var_dump(doubleval("3.5abc"), DoubleVal(7), \doubleval(true));
var_dump(key_exists('y', $a), Key_Exists('z', $a));
$list = [10, 20, 30];
next($list);
var_dump(pos($list), POS($list));
var_dump(strchr("user@example.com", "@"), strchr("user@example.com", "@", true), StrChr("abc", "z"));
echo implode(",", array_map('doubleval', ["1.5", "2", "x"])), "\n";
var_dump(function_exists('doubleval'), function_exists('key_exists'), function_exists('pos'), function_exists('strchr'));
"#,
    );
    assert_eq!(
        out,
        "float(3.5)\nfloat(7)\nfloat(1)\nbool(true)\nbool(false)\nint(20)\nint(20)\n\
         string(12) \"@example.com\"\nstring(4) \"user\"\nbool(false)\n1.5,2,0\n\
         bool(true)\nbool(true)\nbool(true)\nbool(true)\n"
    );
}

/// Verifies the stream aliases on a real file: `fputs`, `set_file_buffer`,
/// `socket_set_blocking`, `socket_get_status` and `diskfreespace`.
///
/// `set_file_buffer()` and `socket_get_status()` are compared with their targets instead of
/// with PHP's values: elephc's `stream_set_write_buffer()` reports `0` for every stream
/// (docs/php/streams.md) and the reported `mode` / `uri` metadata is being aligned by other
/// work, so those differences belong to the targets, not to the aliases.
#[test]
fn test_standard_stream_aliases_match_their_targets() {
    let out = compile_and_run(
        r#"<?php
$path = sys_get_temp_dir() . "/elephc_alias_" . getmypid() . ".txt";
$h = fopen($path, "w+");
var_dump(fputs($h, "hello"), FPuts($h, " wo"), fputs($h, ""));
var_dump(set_file_buffer($h, 0) === stream_set_write_buffer($h, 0));
var_dump(socket_set_blocking($h, true));
$meta = socket_get_status($h);
var_dump($meta === stream_get_meta_data($h), $meta['seekable'], $meta['stream_type']);
rewind($h);
echo fread($h, 100), "\n";
fclose($h);
unlink($path);
var_dump(diskfreespace(".") > 0);
var_dump(function_exists('fputs'), function_exists('set_file_buffer'), function_exists('diskfreespace'), function_exists('socket_get_status'), function_exists('socket_set_blocking'), function_exists('socket_set_timeout'), function_exists('stream_register_wrapper'));
"#,
    );
    assert_eq!(
        out,
        "int(5)\nint(3)\nint(0)\nbool(true)\nbool(true)\nbool(true)\nbool(true)\nstring(5) \"STDIO\"\n\
         hello wo\nbool(true)\nbool(true)\nbool(true)\nbool(true)\nbool(true)\nbool(true)\n\
         bool(true)\nbool(true)\n"
    );
}

/// Verifies `stream_register_wrapper()` registers a userland wrapper class that the
/// reachability analysis keeps, and refuses a protocol that is already registered.
#[test]
fn test_stream_register_wrapper_registers_a_user_wrapper() {
    let out = compile_and_run(
        r#"<?php
class AliasWrapper {
    public $context;
    private int $pos = 0;
    private string $data = "wrapped data";
    public function stream_open(string $path, string $mode, int $options, ?string &$opened): bool { return true; }
    public function stream_read(int $count): string { $chunk = substr($this->data, $this->pos, $count); $this->pos += strlen($chunk); return $chunk; }
    public function stream_eof(): bool { return $this->pos >= strlen($this->data); }
    public function stream_stat(): array { return []; }
}
var_dump(stream_register_wrapper("aliasdemo", "AliasWrapper"));
var_dump(in_array("aliasdemo", stream_get_wrappers(), true));
echo file_get_contents("aliasdemo://anything"), "\n";
var_dump(@stream_register_wrapper("aliasdemo", "AliasWrapper"));
"#,
    );
    assert_eq!(out, "bool(true)\nbool(true)\nwrapped data\nbool(false)\n");
}

/// Verifies `socket_set_timeout()` reports PHP 8.5's deprecation for a direct call, a
/// callable-string call and a call inside `eval()`, and returns what `stream_set_timeout()`
/// returns.
#[test]
fn test_socket_set_timeout_is_deprecated_alias_of_stream_set_timeout() {
    let output = compile_and_run_capture(
        r#"<?php
$h = fopen("php://memory", "w+");
echo socket_set_timeout($h, 5) === stream_set_timeout($h, 5) ? "same" : "differs", "|";
echo call_user_func('socket_set_timeout', $h, 1) ? "set" : "unset", "|";
echo eval('return socket_set_timeout($h, 1);') ? "set" : "unset";
"#,
    );
    assert!(output.success, "stderr: {}", output.stderr);
    assert_eq!(output.stdout, "same|unset|unset");
    let notice =
        "Function socket_set_timeout() is deprecated since 8.5, use stream_set_timeout() instead";
    assert_eq!(output.stderr.matches(notice).count(), 3, "stderr: {}", output.stderr);
}

/// Verifies every alias resolves and runs inside `eval()` through the shared alias hook.
#[test]
fn test_standard_aliases_inside_eval() {
    let out = compile_and_run(
        r#"<?php
echo eval('return doubleval("2.5") + 1;'), "\n";
var_dump(eval('return key_exists("a", ["a" => null]);'));
var_dump(eval('$l = [4, 5]; next($l); return pos($l);'));
var_dump(eval('return strchr("a:b", ":");'));
var_dump(eval('$h = fopen("php://memory", "w+"); $n = fputs($h, "abc"); $m = socket_get_status($h); return [$n, $m === stream_get_meta_data($h), set_file_buffer($h, 0) === stream_set_write_buffer($h, 0), socket_set_blocking($h, true)];'));
var_dump(eval('return diskfreespace(".") > 0;'));
var_dump(eval('return function_exists("doubleval") && function_exists("stream_register_wrapper");'));
"#,
    );
    assert_eq!(
        out,
        "3.5\nbool(true)\nint(5)\nstring(2) \":b\"\narray(4) {\n  [0]=>\n  int(3)\n  [1]=>\n  \
         bool(true)\n  [2]=>\n  bool(true)\n  [3]=>\n  bool(true)\n}\nbool(true)\nbool(true)\n"
    );
}
