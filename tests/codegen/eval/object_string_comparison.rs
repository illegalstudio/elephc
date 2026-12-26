//! Purpose:
//! Checks object-against-string comparisons made by run-time `eval()` code, and compiled
//! comparisons over objects of eval-declared classes.
//!
//! Called from:
//! - The codegen eval integration test module.
//!
//! Key details:
//! - Runtime-selected source forces Magician, which converts the object itself so that a
//!   throwing `__toString()` never unwinds through the generated comparison wrapper.
//! - Expected output was taken from the PHP interpreter for the same program.

use super::*;

/// Verifies operators, `switch`, searches, `min()`/`max()` and throwing conversions in both
/// directions across the eval boundary.
#[test]
fn test_dynamic_eval_object_string_comparisons() {
    let out = compile_and_run(
        r##"<?php
class NativeText { function __toString(): string { return "abc1"; } }
$native = new NativeText; $t = "abc" . $argc;
$code = $argc > 0 ? '
class EvalText { public $v; function __construct($v) { $this->v = $v; } function __toString(): string { return $this->v; } }
class EvalPlain { public $x = 1; }
class EvalThrow { function __toString(): string { throw new Exception("boom"); } }
$b = function ($v) { return $v ? "t" : "f"; };
$o = new EvalText("abc1"); $p = new EvalPlain;
echo $b($o == $t), $b($t == $o), $b($o != $t), $b($o == "x"), $b($o === $t), $b($native == $t), " ";
echo $o <=> $t, $t <=> $o, $o <=> "abd", $b($o < "abd"), $b("abd" > $o), $b($o >= $t), " ";
echo $b($p == $t), $p <=> $t, $t <=> $p, $b($p > $t), $b($t < $p), " ";
echo $b(in_array($t, [1, $o])), $b(in_array($t, [$o], true)), array_search($o, ["a" => "q", "b" => $t]), " ";
switch ($o) { case "q": echo "q"; break; case $t: echo "case"; break; default: echo "def"; }
echo " ", max($o, "abb"), min("abd", $o), " ";
foreach (["==", "<", "<=>"] as $op) {
    try {
        if ($op === "==") { $r = (new EvalThrow) == $t; } elseif ($op === "<") { $r = $t < new EvalThrow; } else { $r = (new EvalThrow) <=> $t; }
        echo "none";
    } catch (Exception $e) { echo $e->getMessage(); }
}
try { in_array($t, [new EvalThrow]); echo "none"; } catch (Exception $e) { echo $e->getMessage(); }
try { switch (new EvalThrow) { case $t: echo "none"; } } catch (Exception $e) { echo $e->getMessage(); }
' : '';
eval($code);
$made = eval('return new EvalText("abc1");'); $bad = eval('return new EvalThrow;'); $plain = eval('return new EvalPlain;');
echo " ", $made == $t ? "t" : "f", $t <=> $made, $made < "abd" ? "t" : "f", in_array($t, [$plain, $made]) ? "t" : "f", $plain == $t ? "t" : "f", $plain > $t ? "t" : "f";
try { echo $bad == $t ? "t" : "f"; } catch (Exception $e) { echo $e->getMessage(); }"##,
    );
    assert_eq!(out, "ttffft 00-1ttt f1-1tt tfb case abc1abc1 boomboomboomboomboom t0ttftboom");
}

/// Verifies `switch` reads a variable subject again for every label, and owns any other subject
/// until the switch ends, on return and throw as well.
#[test]
fn test_dynamic_eval_switch_subject_lifetime() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class Text { public $s; function __construct($s) { $this->s = $s; } function __toString(): string { return $this->s; } function __destruct() { echo "[d]"; } }
class Bad { function __toString(): string { throw new Exception("boom"); } function __destruct() { echo "[b]"; } }
eval($argc > 0 ? '
class Assigns { function __toString(): string { global $o; $o = "hit"; return "miss"; } }
$o = new Assigns; switch ($o) { case "no": echo "no"; break; case "hit": echo "hit"; break; default: echo "default"; } echo "|";
$i = 1; switch ($i) { case $i = 3: echo "same"; break; default: echo "none"; } echo "|";
switch (new Text("a")) { case "x": echo "x"; break; case "a": echo "a"; case "z": echo "fall"; break; default: echo "def"; } echo "|";
switch (new Text("q")) { case "x": break; } echo "none|";
try { switch (new Bad) { case "x": echo "x"; } } catch (Exception $e) { echo $e->getMessage(); } unset($e); echo "|";
function pick($v) { switch (new Text($v)) { case "r": return "ret" . $v; default: throw new Exception("t" . $v); } }
echo pick("r"); try { pick("u"); } catch (Exception $e) { echo $e->getMessage(); } unset($e);
' : '');"##,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "hit|same|afall[d]|[d]none|[b]boom|[d]retr[d]tu");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
