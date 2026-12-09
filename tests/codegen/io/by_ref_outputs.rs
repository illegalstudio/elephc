//! Purpose:
//! Pins every place a builtin's by-reference scalar output (`flock()`'s `$would_block`) can
//! name, against the values php -n prints for the same programs.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - A variable first written by the call itself is promoted to a reference cell before the
//!   call; the lowering used to refuse that, and Symfony's `Store::isLocked()` and
//!   `LockRegistry::compute()` hit it.
//! - Each program runs under heap debugging and with eval linked, so both the raw and the
//!   boxed representation of the output variable are covered and nothing leaks.

use super::*;

/// The preamble every fixture shares: a contended lock, so `$would_block` is `1`.
const CONTENDED: &str = r#"<?php
$path = sys_get_temp_dir() . "/elephc_flock_" . getmypid() . "_" . uniqid();
$holder = fopen($path, "w");
$probe = fopen($path, "r");
flock($holder, LOCK_EX);
"#;

/// Runs one fixture twice (plain, then with eval linked) and checks output and leak summary.
fn assert_flock_program(body: &str, expected: &str) {
    for eval_linked in [false, true] {
        let link_eval = if eval_linked { "if ($argc > 99) { eval('1;'); }\n" } else { "" };
        let source = format!("{CONTENDED}{link_eval}{body}\nunlink($path);\n");
        let output = compile_and_run_with_heap_debug(&source);
        assert!(output.success, "eval={eval_linked}\n{}\n{}", output.stdout, output.stderr);
        assert_eq!(output.stdout, expected, "eval={eval_linked}\n{}", output.stderr);
        assert!(
            output.stderr.contains("HEAP DEBUG: leak summary: clean"),
            "eval={eval_linked}\n{}",
            output.stderr
        );
    }
}

/// A variable written only by the call (the `Store::isLocked()` shape).
#[test]
fn test_flock_would_block_into_undefined_local() {
    assert_flock_program(
        r#"
function isLocked($probe) {
    flock($probe, LOCK_EX | LOCK_NB, $wouldBlock);
    return (bool) $wouldBlock;
}
var_dump(isLocked($probe));
"#,
        "bool(true)\n",
    );
}

/// A by-reference parameter, a `global`, a `static` and a closure's `use (&$x)`.
#[test]
fn test_flock_would_block_into_reference_variables() {
    assert_flock_program(
        r#"
function viaRef(&$wb, $h) { return flock($h, LOCK_EX | LOCK_NB, $wb); }
function viaGlobal($h) { global $gwb; flock($h, LOCK_EX | LOCK_NB, $gwb); }
function viaStatic($h) { static $s; flock($h, LOCK_EX | LOCK_NB, $s); var_dump($s); }
var_dump(viaRef($r, $probe)); var_dump($r);
viaGlobal($probe); var_dump($GLOBALS['gwb']);
viaStatic($probe);
$cb = function () use ($probe, &$cap) { flock($probe, LOCK_EX | LOCK_NB, $cap); var_dump($cap); };
$cb();
"#,
        "bool(false)\nint(1)\nint(1)\nint(1)\nint(1)\n",
    );
}

/// A local already holding another type keeps php's by-reference store of an int.
#[test]
fn test_flock_would_block_into_local_with_prior_value() {
    assert_flock_program(
        r#"
$local = 5;
var_dump(flock($probe, LOCK_EX | LOCK_NB, $local));
var_dump($local);
flock($holder, LOCK_UN);
var_dump(flock($probe, LOCK_EX | LOCK_NB, $local));
var_dump($local);
"#,
        "bool(false)\nint(1)\nbool(true)\nint(0)\n",
    );
}

/// A property, a static property and an array element name the output too.
#[test]
fn test_flock_would_block_into_places() {
    assert_flock_program(
        r#"
class Holder { public $wb; public static $swb; public array $arr = []; public bool $typed = false; }
$o = new Holder;
var_dump(flock($probe, LOCK_EX | LOCK_NB, $o->wb)); var_dump($o->wb);
var_dump(flock($probe, LOCK_EX | LOCK_NB, Holder::$swb)); var_dump(Holder::$swb);
$arr = [];
var_dump(flock($probe, LOCK_EX | LOCK_NB, $arr['k'])); var_dump($arr);
var_dump(flock($probe, LOCK_EX | LOCK_NB, $o->arr[2])); var_dump($o->arr);
var_dump(flock($probe, LOCK_EX | LOCK_NB, $o->typed)); var_dump($o->typed);
"#,
        "bool(false)\nint(1)\nbool(false)\nint(1)\nbool(false)\narray(1) {\n  [\"k\"]=>\n  int(1)\n}\nbool(false)\narray(1) {\n  [2]=>\n  int(1)\n}\nbool(false)\nbool(true)\n",
    );
}

/// `sscanf()` fills properties, static properties and elements the same way (php -n output).
#[test]
fn test_sscanf_outputs_into_places() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
class S { public $a; public $b; public static $c; public array $arr = [];
  public function run() {
    $n = sscanf("age: 25 name: bob", "age: %d name: %s", $this->a, $this->b);
    var_dump($n, $this->a, $this->b);
    sscanf("7", "%d", self::$c);
    var_dump(self::$c);
    sscanf("x 9", "%s %d", $this->arr['k'], $this->arr['n']);
    var_dump($this->arr);
  }
}
(new S)->run();
"#,
    );
    assert!(output.success, "{}\n{}", output.stdout, output.stderr);
    assert_eq!(
        output.stdout,
        "int(2)\nint(25)\nstring(3) \"bob\"\nint(7)\narray(2) {\n  [\"k\"]=>\n  string(1) \"x\"\n  [\"n\"]=>\n  int(9)\n}\n",
        "{}",
        output.stderr
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// A variable whose static type cannot hold the output is retyped by the call, as php's
/// reference leaves it (`$s = "str"; flock($h, LOCK_EX | LOCK_NB, $s)` makes `$s` `int(1)`): a
/// string, array, float, null, object, by-reference parameter and int local (php -n output).
#[test]
fn test_flock_would_block_retypes_a_variable_of_another_type() {
    assert_flock_program(
        r#"
$s = "str";
var_dump(flock($probe, LOCK_EX | LOCK_NB, $s));
var_dump($s);
$a = [1, 2];
flock($probe, LOCK_EX | LOCK_NB, $a);
var_dump($a);
$f = 1.5;
flock($probe, LOCK_EX | LOCK_NB, $f);
var_dump($f);
$n = null;
flock($probe, LOCK_EX | LOCK_NB, $n);
var_dump($n);
$o = new stdClass;
flock($probe, LOCK_EX | LOCK_NB, $o);
var_dump($o);
function retype(&$r, $probe) { flock($probe, LOCK_EX | LOCK_NB, $r); }
$param = "p";
retype($param, $probe);
var_dump($param);
$i = 7;
flock($probe, LOCK_EX | LOCK_NB, $i);
var_dump($i);
"#,
        "bool(false)\nint(1)\nint(1)\nint(1)\nint(1)\nint(1)\nint(1)\nint(1)\n",
    );
}
