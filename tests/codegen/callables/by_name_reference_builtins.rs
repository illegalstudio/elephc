//! Purpose:
//! Verifies calling a builtin with by-reference parameters through its name, against PHP.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - The expected output of every fixture is the output of the PHP interpreter.
//! - `pick()` hides the name from constant folding, so the call stays dynamic.

use crate::support::*;

/// Sorting, stack, walking and scalar builtins write through the argument variable.
#[test]
fn test_array_builtins_called_by_name_write_the_caller_array() {
    let out = compile_and_run(
        r#"<?php
function pick(string $name): string { return getenv('ELEPHC_UNSET_NAME') ?: $name; }
function show(string $label, $value): void { echo $label, " ", json_encode($value), "\n"; }
foreach (['sort', 'rsort', 'asort', 'arsort', 'ksort', 'krsort', 'natsort', 'natcasesort'] as $name) {
    $a = ["b" => "img10", "a" => "img9", "c" => "IMG1"];
    $f = pick($name);
    $f($a);
    show($name, $a);
}
$a = [3, 1, 2];
$f = pick('usort'); $f($a, fn($x, $y) => $y <=> $x); show('usort', $a);
$f = pick('uasort'); $f($a, fn($x, $y) => $x <=> $y); show('uasort', $a);
$f = pick('uksort'); $f($a, fn($x, $y) => $x <=> $y); show('uksort', $a);
$f = pick('shuffle'); $one = ["x" => 7]; $f($one); show('shuffle', $one);
$f = pick('array_push'); show('array_push', $f($a, 4, 5)); show('pushed', $a);
$f = pick('array_unshift'); $u = ["k" => 1, 5 => 2]; show('array_unshift', $f($u, "n", "m")); show('unshifted', $u);
$f = pick('array_pop'); show('array_pop', $f($a)); show('popped', $a);
$f = pick('array_shift'); show('array_shift', $f($a)); show('shifted', $a);
$f = pick('array_splice'); show('array_splice', $f($a, 1, 1, ["z"])); show('spliced', $a);
$list = [10, 20, 30];
foreach (['end', 'reset'] as $name) { $f = pick($name); show($name, $f($list)); }
$f = pick('array_walk'); $w = [1, 2]; $f($w, function (&$v, $k, $by) { $v *= $by; }, 10); show('array_walk', $w);
$f = pick('array_walk_recursive'); $r = [1, [2, 3]]; $f($r, function (&$v) { $v++; }); show('array_walk_recursive', $r);
$f = pick('array_walk'); $n = [1]; $f(array: $n, callback: function (&$v, $k, $by) { $v += $by; }, arg: 10); show('array_walk_named', $n);
$f = pick('array_multisort'); $m = [3, 1, 2]; $f($m); show('array_multisort', $m);
$f = pick('settype'); $v = "12abc"; $f($v, "int"); show('settype', $v);
$f = pick('similar_text'); $p = 0.0; show('similar_text', $f("World", "Hello", $p)); show('percent', $p);
$lit = 'shuffle'; $one = [1]; $lit($one); show('literal', $one);
$lit = 'asort'; $l = [2, 1]; $lit($l); show('literal asort', $l);
$lit = 'end'; show('literal end', $lit($l));
$c = [3, 1, 2]; call_user_func_array('sort', [&$c]); show('call_user_func_array', $c);
$f = pick('rsort'); call_user_func_array($f, [&$c]); show('call_user_func_array by name', $c);
$f = pick('sort');
try { $x = 1; $f($x); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        r#"sort ["IMG1","img10","img9"]
rsort ["img9","img10","IMG1"]
asort {"c":"IMG1","b":"img10","a":"img9"}
arsort {"a":"img9","b":"img10","c":"IMG1"}
ksort {"a":"img9","b":"img10","c":"IMG1"}
krsort {"c":"IMG1","b":"img10","a":"img9"}
natsort {"c":"IMG1","a":"img9","b":"img10"}
natcasesort {"c":"IMG1","a":"img9","b":"img10"}
usort [3,2,1]
uasort {"2":1,"1":2,"0":3}
uksort [3,2,1]
shuffle [7]
array_push 5
pushed [3,2,1,4,5]
array_unshift 4
unshifted {"0":"n","1":"m","k":1,"2":2}
array_pop 5
popped [3,2,1,4]
array_shift 3
shifted [2,1,4]
array_splice [1]
spliced [2,"z",4]
end 30
reset 10
array_walk [10,20]
array_walk_recursive [2,[3,4]]
array_walk_named [11]
array_multisort [1,2,3]
settype 12
similar_text 1
percent 20
literal [1]
literal asort {"1":1,"0":2}
literal end 2
call_user_func_array [1,2,3]
call_user_func_array by name [3,2,1]
sort(): Argument #1 ($array) must be of type array, int given
"#
    );
}

/// Stream, lock, option and process builtins fill their by-reference outputs.
#[test]
fn test_stream_and_process_builtins_called_by_name_fill_their_outputs() {
    let out = compile_and_run(
        r#"<?php
function pick(string $name): string { return getenv('ELEPHC_UNSET_NAME') ?: $name; }
$would = 0; $rest = 0; $pipes = []; $code = 0; $message = ""; $peer = "";
$handle = fopen('by-name.lock', 'w');
$f = pick('flock'); var_dump($f($handle, LOCK_EX, $would), $would);
$f = pick('getopt'); var_dump($f('a:', [], $rest), $rest);
$f = pick('proc_open'); $process = $f(['true'], [1 => ['pipe', 'w']], $pipes); var_dump(count($pipes)); proc_close($process);
$f = pick('stream_socket_server'); $server = $f('tcp://127.0.0.1:0', $code, $message); var_dump($code, $message);
$read = [$server]; $write = null; $except = null;
$f = pick('stream_select'); var_dump($f($read, $write, $except, 0, 0), count($read));
$address = stream_socket_get_name($server, false);
$client = stream_socket_client('tcp://' . $address);
$f = pick('stream_socket_accept'); $accepted = $f($server, 1.5, $peer); var_dump($peer !== "");
fwrite($client, 'yo');
$f = pick('stream_socket_recvfrom'); echo $f($accepted, 2), "\n";
$port = (int) substr(strrchr($address, ':'), 1);
$f = pick('fsockopen'); $socket = $f('127.0.0.1', $port, $code, $message, 1.0); var_dump($code, $socket !== false);
unlink('by-name.lock');
"#,
    );
    assert_eq!(
        out,
        r#"bool(true)
int(0)
array(0) {
}
int(1)
int(1)
int(0)
string(0) ""
int(0)
int(0)
bool(true)
yo
int(0)
bool(true)
"#
    );
}

/// Signal and wait builtins fill their by-reference outputs.
#[test]
fn test_pcntl_builtins_called_by_name_fill_their_outputs() {
    let out = compile_and_run(
        r#"<?php
function pick(string $name): string { return getenv('ELEPHC_UNSET_NAME') ?: $name; }
$old = []; $status = 0;
$f = pick('pcntl_sigprocmask'); var_dump($f(SIG_BLOCK, [SIGUSR1], $old), count($old));
$f = pick('pcntl_wait'); var_dump($f($status));
$f = pick('pcntl_waitpid'); var_dump($f(-1, $status));
"#,
    );
    assert_eq!(
        out,
        r#"bool(true)
int(0)
int(-1)
int(-1)
"#
    );
}

/// `preg_match()` and `preg_match_all()` fill the matches array.
#[test]
fn test_preg_builtins_called_by_name_fill_matches() {
    let out = compile_and_run(
        r#"<?php
function pick(string $name): string { return getenv('ELEPHC_UNSET_NAME') ?: $name; }
$m = []; $f = pick('preg_match'); echo $f('/a(b)/', 'ab', $m), " ", json_encode($m), "\n";
$all = []; $f = pick('preg_match_all'); echo $f('/./', 'ab', $all), " ", json_encode($all), "\n";
"#,
    );
    assert_eq!(
        out,
        r#"1 ["ab","b"]
2 [["a","b"]]
"#
    );
}

/// `openssl_encrypt()` fills the authentication tag.
#[test]
fn test_openssl_encrypt_called_by_name_fills_the_tag() {
    let out = compile_and_run(
        r#"<?php
$f = $argc > 0 ? 'openssl_encrypt' : 'strlen';
$t=null; $c=$f('abc','aes-256-gcm',str_repeat('k',32),0,str_repeat('i',12),$t); echo $c,' ',bin2hex($t),"\n"; echo $f('abc','aes-256-cbc',str_repeat('k',32),0,str_repeat('i',16)),"\n";
"#,
    );
    assert_eq!(
        out,
        r#"u+ab 9b79f0b90cc0eb94570f619f93a244fe
eBD/+6rC5/mmHCq5S91Bpg==
"#
    );
}

/// `xml_parse_into_struct()` fills the values and index arrays.
#[test]
fn test_xml_parse_into_struct_called_by_name_fills_both_arrays() {
    let out = compile_and_run(
        r#"<?php
$v=[]; $i=[]; $f = $argc>0?'xml_parse_into_struct':'strlen'; $p=xml_parser_create(); echo $f($p,'<a><b>1</b></a>',$v,$i), count($v),"\n";
"#,
    );
    assert_eq!(
        out,
        r#"13
"#
    );
}

/// `settype()` converts to arrays, objects and null, both by name and by a direct call.
#[test]
fn test_settype_converts_to_array_object_and_null() {
    let out = compile_and_run(
        r#"<?php
$f = $argc > 0 ? 'settype' : 'strlen';
foreach (['array', 'object', 'null', 'ARRAY', 'int'] as $type) {
    $v = 5;
    $f($v, $type);
    echo json_encode($v), ";";
}
function direct(mixed $x): void {
    for ($i = 0; $i < 3; $i++) { settype($x, "array"); }
    echo json_encode($x), ";";
    var_dump(settype(type: "object", var: $x));
    var_dump($x instanceof stdClass);
    settype($x, "null");
    echo json_encode($x), ";";
}
direct(2);
$s = "3"; $lit = 'settype'; $lit($s, "array"); echo json_encode($s), ";";
$a = [1, "2"]; settype($a[1], "array"); echo json_encode($a), ";";
try { $v = 1; $f($v, "bogus"); } catch (ValueError $e) { echo $e->getMessage(); }
"#,
    );
    assert_eq!(
        out,
        r#"[5];{"scalar":5};null;[5];5;[2];bool(true)
bool(true)
null;["3"];[1,["2"]];settype(): Argument #2 ($type) must be a valid type"#
    );
}

/// The interpreter's `settype()` converts to the same types as compiled code.
#[test]
fn test_eval_settype_converts_to_array_object_and_null() {
    let out = compile_and_run(
        r#"<?php
$code = $argc > 0 ? '$x = 5; settype($x, "array"); echo json_encode($x), ";";
settype($x, "object"); echo json_encode($x), ";"; settype($x, "null"); echo json_encode($x), ";";
$y = "s"; settype($y, "object"); echo json_encode($y), ";";
$n = null; settype($n, "object"); echo json_encode($n);' : '';
eval($code);
"#,
    );
    assert_eq!(out, r#"[5];{"0":5};null;{"scalar":"s"};{}"#);
}

/// `call_user_func()` passes by value, so a by-reference builtin leaves the variable alone,
/// while `call_user_func_array()` with a reference element writes it.
#[test]
fn test_call_user_func_passes_a_by_reference_builtin_a_copy() {
    let out = compile_and_run_capture(
        r#"<?php
$a = [2, 1]; call_user_func("sort", $a); call_user_func("natsort", $a);
call_user_func("array_push", $a, 3); echo json_encode($a), ";";
$s = "3"; call_user_func("settype", $s, "int"); echo json_encode($s), ";";
$t = "3"; call_user_func_array("settype", [&$t, "int"]); echo json_encode($t), ";";
call_user_func_array("sort", [&$a]); echo json_encode($a);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert!(out.stdout.ends_with(r#"[2,1];"3";3;[1,2]"#), "{}", out.stdout);
}

/// Repeated calls by name release every temporary the generated declarations create.
#[test]
fn test_by_name_calls_leave_the_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$name = $argc > 0 ? 'rsort' : 'strlen';
for ($i = 0; $i < 3; $i++) {
    $a = [1, 3, 2];
    $name($a);
    echo implode(",", $a), ";";
}
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "3,2,1;3,2,1;3,2,1;");
    assert!(out.stderr.contains("leak summary: clean"), "{}", out.stderr);
}

/// A direct `settype()` to a non-scalar type evaluates the receivers, names and indexes of the
/// place once, like a compound assignment.
#[test]
fn test_settype_evaluates_its_place_once() {
    let out = compile_and_run(
        r#"<?php
class Child { public mixed $value = 'v'; }
class Owner {
    private Child $c;
    public function __construct() { $this->c = new Child; }
    public function __get($n) { echo "get;"; return $this->c; }
}
function index(): int { echo "index;"; return 0; }
function name(): string { echo "name;"; return 'value'; }
function t(): void {
    $o = new Owner;
    settype($o->child->value, 'array');
    echo json_encode($o->child->value), ";";
    $a = ['x', 'y'];
    settype($a[index()], 'array');
    settype($a[1], 'null');
    echo json_encode($a), ";";
    $d = new Child;
    settype($d->{name()}, 'object');
    echo get_class($d->value), ";";
}
t();
"#,
    );
    assert_eq!(out, r#"get;get;["v"];index;[["x"],null];name;stdClass;"#);
}

/// `settype($array, "object")` in `eval()` keeps keys that are not valid UTF-8 apart.
#[test]
fn test_eval_settype_object_keeps_binary_keys() {
    let out = compile_and_run(
        r#"<?php
$code = '$x = ["\xff" => 1, "\xfe" => 2]; settype($x, "object");
foreach ((array) $x as $k => $v) { echo bin2hex($k), "=", $v, ";"; }';
eval($argc > 0 ? $code : '');
"#,
    );
    assert_eq!(out, "ff=1;fe=2;");
}

/// `settype($array, "object")` in `eval()` keeps each property linked to the variable its
/// element referenced, for a direct call and a call by name.
#[test]
fn test_eval_settype_object_keeps_element_references() {
    let out = compile_and_run(
        r#"<?php
$code = '$v = 1; $w = 2; $a = ["p" => &$v, "q" => 5]; settype($a, "object");
$v = 3; echo $a->p, $a->q, ";"; $a->p = 7; echo $v, ";";
$f = "settype"; $b = ["r" => &$w]; $f($b, "object"); $w = 4; echo json_encode($b);';
eval($argc > 0 ? $code : '');
"#,
    );
    assert_eq!(out, r#"35;7;{"r":4}"#);
}

/// `settype($closure, "object")` in `eval()` leaves a compiled closure as it is, for a direct
/// call and a call by name, so it stays callable.
#[test]
fn test_eval_settype_object_keeps_a_compiled_closure() {
    let out = compile_and_run(
        r#"<?php
$f = function () { return 1; };
$code = '$g = $f; settype($g, "object"); echo $g instanceof Closure ? "C" : "no", $g(), ";";
$g = $f; $s = "settype"; $s($g, "object"); echo $g === $f ? "same" : "other";';
eval($argc > 0 ? $code : '');
"#,
    );
    assert_eq!(out, "C1;same");
}
