//! Purpose:
//! Checks that `define()` evaluates its value once, whoever reads the constant afterwards.
//!
//! Called from:
//! - The `casts_and_constants` codegen integration test module.
//!
//! Key details:
//! - The expected output was produced by the local `php` binary from the same source.
//! - `tick()` counts evaluations, so a read that evaluated the value again shows in the output.

use super::*;

/// Verifies compiled functions, other constants, introspection and `eval()` all read the value the
/// one `define()` call stored.
#[test]
fn test_define_evaluates_its_value_once() {
    let out = compile_and_run(
        r##"<?php
function tick(): int { static $n = 0; return ++$n; }
function readers() { return [ONCE, ONCE, LABEL, RATIO, LISTED[1], MAPPED['k']['z']]; }
define('ONCE', tick());
define('LABEL', strtoupper('a' . ONCE));
define('RATIO', ONCE / 4);
define('LISTED', [ONCE, LABEL, 2.5]);
define('MAPPED', ['k' => ['z' => LABEL . '!']]);
const COPIED = ONCE;
const NESTED = [ONCE, [COPIED, 'x']];
echo json_encode(readers()), json_encode([COPIED, NESTED, LISTED]), tick(), "\n";
var_dump(ONCE + 1, LABEL . 'x', constant('LISTED')[0], defined('LATE'));
if ($argc > 0) { define('LATE', PHP_INT_MAX + $argc); }
var_dump(LATE, defined('LATE'), constant('LATE'), constant('NESTED')[1]);
define('PICK', $argc > 5 ? 'many' : [1, 'few']);
echo json_encode(PICK), var_export(@define('ONCE', 9), true), ONCE, "\n";
function sorted(array $names): array { ksort($names); return $names; }
echo json_encode(sorted(get_defined_constants(true)['user'])), "\n";
eval('echo json_encode([ONCE, LISTED]); define("EVALED", ONCE + 40);');
echo EVALED, tick(), "\n";
final class Holder { public int $v = ONCE; }
echo json_encode(new Holder), "\n";
"##,
    );
    assert_eq!(
        out,
        r##"[1,1,"A1",0.25,"A1","A1!"][1,[1,[1,"x"]],[1,"A1",2.5]]2
int(2)
string(3) "A1x"
int(1)
bool(false)
float(9.223372036854776E+18)
bool(true)
float(9.223372036854776E+18)
array(2) {
  [0]=>
  int(1)
  [1]=>
  string(1) "x"
}
[1,"few"]false1
{"COPIED":1,"LABEL":"A1","LATE":9.223372036854776e+18,"LISTED":[1,"A1",2.5],"MAPPED":{"k":{"z":"A1!"}},"NESTED":[1,[1,"x"]],"ONCE":1,"PICK":[1,"few"],"RATIO":0.25}
[1,[1,"A1",2.5]]413
{"v":1}
"##
    );
}

/// Verifies a `const` built from a run-time `define()` value, and array constants holding one,
/// read directly, through `constant()` and through `get_defined_constants()`.
#[test]
fn test_const_built_from_runtime_define() {
    let out = compile_and_run(
        r#"<?php
define('A', strtoupper('x'));
const B = A . '!';
const C = [A, 'k' => B];
define('D', [A]);
$local = [A];
$all = get_defined_constants();
echo B, constant('B'), $all['B'], "|";
echo C[0], C['k'], $all['C'][0], $all['C']['k'], "|";
echo D[0], $local[0], defined('B') ? 'yes' : 'no';
"#,
    );
    assert_eq!(out, "X!X!X!|XX!XX!|XXyes");
}
