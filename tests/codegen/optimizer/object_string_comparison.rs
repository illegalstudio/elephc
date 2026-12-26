//! Purpose:
//! Optimizer regressions for comparisons that call a user `__toString()` method.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core` through Rust's test harness.
//!
//! Key details:
//! - The converted text and the written globals change on every call, so merging, dropping or
//!   reusing a comparison, or keeping a value cached across it, changes the output.

use crate::support::*;

/// Verifies unused comparison results keep the method call and its static-property writes.
#[test]
fn test_discarded_object_string_comparisons_still_call_to_string() {
    let out = compile_and_run(
        r##"<?php
class G { public static $n = 0; function __toString(): string { self::$n++; return "g" . self::$n; } }
function m($x): mixed { return $x; }
$g = new G; $s = $argc > 0 ? "z" : "y";
$g == $s; $g < $s; $g <=> $s; $g != "z"; in_array($s, [$g]); array_search($s, [$g]); max(m($g), $s);
echo G::$n, " ";
$before = G::$n; $c = $g == "g8"; echo $before, " ", G::$n, " ", $c ? "t" : "f";"##,
    );
    assert_eq!(out, r##"7 7 8 t"##);
}

/// Verifies guards, chained conditions and loops re-run the conversion, and that globals written
/// by it are reloaded afterwards.
#[test]
fn test_repeated_object_string_comparisons_are_not_merged() {
    let out = compile_and_run(
        r##"<?php
class C { public $i = 0; function __toString(): string { $this->i++; return "v" . $this->i; } }
class P { public $x = 1; }
function f($o) { if ($o == "v1") { echo "a"; if ($o == "v1") { echo "same"; } else { echo "diff"; } if ($o != "v1") echo "ne"; } echo $o->i, "\n"; }
function g($o) { if ($o > "v") { if ($o <= "v") echo "le"; else echo "nle"; } else { echo "ngt "; if ($o <= "v") echo "le"; else echo "nle"; } echo "\n"; }
function h($o) { if ($o == "v1" && $o == "v2" && $o == "v3") echo "chain"; echo $o->i, "\n"; }
function t($o) { $r = ""; while ($o != "v5") { $r .= "."; } return $r; }
f(new C); g(new C); g(new P); h(new C); echo t(new C), "\n";
$c = new C; $c == "zz"; $c < "zz"; $c <=> "zz"; echo $c->i, "\n";
$x = "k"; class W { function __toString(): string { global $x; $x = "changed"; return "w"; } }
$w = new W; $x = "k"; if ($w < "x") { echo $x, "\n"; } $x = "k"; $z = $w == "w"; echo $x, "\n"; $x = "k"; $z = $w <=> "w"; echo $x, $z, "\n";
$x = "k"; in_array("w", [$w]); echo $x, "\n"; $x = "k"; array_search("w", [$w]); echo $x, "\n";
switch (new C) { case "v9": echo 9; case "v2": echo 2; break; case "v3": echo 3; }
echo "\n";"##,
    );
    assert_eq!(out, r##"adiffne3
nle
nle
chain3
....
3
changed
changed
changed0
changed
changed
2
"##);
}

/// Verifies pruning keeps every observable `switch` and `match` comparison: labels with empty
/// bodies, repeated labels, and string labels an object can still equal after a strict mismatch
/// or a truthiness check. Expected output was taken from the PHP interpreter.
#[test]
fn test_switch_pruning_keeps_object_string_comparisons() {
    let out = compile_and_run(
        r##"<?php
class Counter { public $n = 0; function __toString(): string { $this->n++; echo "[", $this->n, "]"; return "v" . $this->n; } }
class Zero { function __toString(): string { return "0"; } }
function sw_empty1($o, $z) { switch ($o) { case "v1": break; } }
function sw_empty2($o, $z) { switch ($o) { case "a": case "b": break; } }
function sw_empty3($o, $z) { switch ($o) { case "a": break; case "b": break; } }
function sw_trail($o, $z) { switch ($o) { case "a": echo "a"; break; case "b": break; } }
function sw_traildef($o, $z) { switch ($o) { case "a": echo "a"; break; case "b": default: echo "d"; } }
function sw_dup($o, $z) { switch ($o) { case "v2": echo "one"; break; case "v2": echo "two"; break; default: echo "d"; } }
function sw_dup2($o, $z) { switch ($o) { case "v3": case "v3": case "v3": echo "hit"; break; } }
function sw_swtrue($o, $z) { switch (true) { case $o == "v2": echo "a"; break; case $o == "v2": echo "b"; break; } }
function sw_swtrue2($o, $z) { switch (true) { case $o == "a": break; } }
function sw_matchtrue($o, $z) { echo match (true) { $o == "v2" => "a", $o == "v2" => "b", default => "c" }; }
function sw_caller($o, $z) { $g = function () { echo "g"; return "zz"; }; switch ("lit") { case $g(): break; } }
function sw_g1($o, $z) { if ($z !== "0") { switch ($z) { case "0": echo "hit"; break; default: echo "miss"; } } }
function sw_g2($o, $z) { if ($z) { switch ($z) { case "0": echo "hit"; break; default: echo "miss"; } } }
function sw_g9($o, $z) { switch ($o) { case "a": echo "a"; break; case "b": default: echo "d"; } echo "tail"; return 1; }
function sw_g10($o, $z) { switch ($o) { case "a": echo "a"; break; case "v2": break; default: } echo "tail"; return 1; }
echo "\nempty1 "; sw_empty1(new Counter, new Zero);
echo "\nempty2 "; sw_empty2(new Counter, new Zero);
echo "\nempty3 "; sw_empty3(new Counter, new Zero);
echo "\ntrail "; sw_trail(new Counter, new Zero);
echo "\ntraildef "; sw_traildef(new Counter, new Zero);
echo "\ndup "; sw_dup(new Counter, new Zero);
echo "\ndup2 "; sw_dup2(new Counter, new Zero);
echo "\nswtrue "; sw_swtrue(new Counter, new Zero);
echo "\nswtrue2 "; sw_swtrue2(new Counter, new Zero);
echo "\nmatchtrue "; sw_matchtrue(new Counter, new Zero);
echo "\ncaller "; sw_caller(new Counter, new Zero);
echo "\ng1 "; sw_g1(new Counter, new Zero);
echo "\ng2 "; sw_g2(new Counter, new Zero);
echo "\ng9 "; sw_g9(new Counter, new Zero);
echo "\ng10 "; sw_g10(new Counter, new Zero);
"##,
    );
    let expected = r##"
empty1 [1]
empty2 [1][2]
empty3 [1][2]
trail [1][2]
traildef [1][2]d
dup [1][2]two
dup2 [1][2][3]hit
swtrue [1][2]b
swtrue2 [1]
matchtrue [1][2]b
caller g
g1 hit
g2 hit
g9 [1][2]dtail
g10 [1][2]tail"##;
    assert_eq!(out, expected);
}
