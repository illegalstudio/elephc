//! Purpose:
//! Regression tests for the evaluation of `match` and `switch` conditions.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every condition up to the first match runs in source order, even when it is written like an
//!   earlier one. The expected output comes from `php -n`, and every program must end with a
//!   clean heap.

use super::*;

/// Runs `body` and compares its output with PHP's, requiring a clean heap.
fn assert_conditions(body: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(&format!("<?php\n{body}"));
    assert_eq!(out.stdout, expected, "{body}\n{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{body}\n{}", out.stderr);
}

/// Verifies: Equal conditions of a `match` each run, until one matches.
#[test]
fn test_repeated_match_conditions_are_all_evaluated() {
    assert_conditions(
        r#"$i = 0;
function nx() { global $i; return ++$i; }
function lg($x) { echo "[", $x, "]"; return $x; }
class D { public $n; function __construct($n) { $this->n = $n; echo "+", $n; } function __destruct() { echo "~", $this->n; } }
echo match(2) { nx() => "a", nx() => "b", default => "d" }, $i, "|";
echo match(5) { nx(), nx(), nx() => "a", default => "d" }, $i, "|";
echo match(99) { nx() => "a", nx() => "b", default => $i }, "|";
function post($v) { $j = 0; return match($v) { $j++ => "a", $j++ => "b", ++$j => "c", ++$j => "e", default => "d$j" }; }
echo post(0), post(1), post(3), post(4), post(7), "|";
echo match(true) { lg(false) => 1, lg(false) => 2, default => 3 }, "|";
echo match("q") { new D(1) => 1, new D(1) => 2, default => 3 }, "|";
try { echo match(5) { nx() => 1, nx() => 2 }; } catch (\UnhandledMatchError $e) { echo $e->getMessage(), $i; }
"#,
        "b2|a5|7|abced4|[][]3|+1~1+1~13|Unhandled match case 59",
    );
}

/// Verifies: Equal conditions of a `switch` each run, also when no body is selected.
#[test]
fn test_repeated_switch_conditions_are_all_evaluated() {
    assert_conditions(
        r#"$i = 0;
function nx() { global $i; return ++$i; }
function lg($x) { echo "[", $x, "]"; return $x; }
class D { public $n; function __construct($n) { $this->n = $n; echo "+", $n; } function __destruct() { echo "~", $this->n; } }
switch (2) { case nx(): echo "a"; break; case nx(): echo "b"; break; default: echo "d"; }
switch (5) { case nx(): echo "a"; case nx(): echo "b"; case nx(): echo "c"; break; default: echo "d"; }
switch (99) { case nx(): case nx(): echo "b"; break; default: echo $i; }
function post($v) { $j = 0; switch ($v) { case $j++: return "a"; case $j++: return "b"; default: return "d$j"; } }
echo "|", post(0), post(1), post(5), "|";
switch ("z") { case new D(1): echo 1; break; case new D(1): echo 2; break; default: echo 3; }
switch (99) { case nx(): case nx(): } echo "|", $i;
switch ($argc + 98) { case nx(): break; case nx(): break; default: break; } echo "|", $i;
"#,
        "bc7|abd2|+1~1+1~13|9|11",
    );
}

/// Verifies: A condition listed before one that matches a constant subject still runs.
#[test]
fn test_conditions_before_a_constant_match_are_evaluated() {
    assert_conditions(
        r#"$i = 0;
function nx() { global $i; return ++$i; }
function lg($x) { echo "[", $x, "]"; return $x; }
class D { public $n; function __construct($n) { $this->n = $n; echo "+", $n; } function __destruct() { echo "~", $this->n; } }
echo match(2) { nx(), 2 => "a", default => "d" }, $i;
switch (2) { case nx(): case 2: echo "a"; break; default: echo "d"; } echo $i, "|";
$z = 1; switch (2) { case $z = 5: case 2: $y = 1; break; default: $y = 2; } echo $z, $y, "|";
try { switch (2) { case throw new Exception("x"): case 2: echo "no"; } } catch (Exception $e) { echo "caught|"; }
switch ($argc) { case lg(4): default: }
"#,
        "a1a2|51|caught|[4]",
    );
}

/// Verifies: A condition that assigns a variable affects the equal and constant conditions after it.
#[test]
fn test_condition_that_changes_a_later_condition() {
    assert_conditions(
        r#"$i = 0;
function nx() { global $i; return ++$i; }
function lg($x) { echo "[", $x, "]"; return $x; }
class D { public $n; function __construct($n) { $this->n = $n; echo "+", $n; } function __destruct() { echo "~", $this->n; } }
function st($x) { global $i; $i = 7; return $x; }
echo match(7) { $i => "a", st(1) => "b", $i => "c", default => "d" }, "|";
function subject($v) { if ($v === 1) { switch ($v) { case ($v = 5) === 9: return "x"; case 1: return "a"; case 5: return "b"; } } return "none"; }
echo subject(1), "|";
function last($v) { $z = 1; switch ($v) { case $z = 5: break; case $z = 6: break; } return $z; }
echo last(5), last(6), last(7);
"#,
        "c|b|566",
    );
}

/// Verifies: A body that falls through into an equal body runs both.
#[test]
fn test_switch_runs_an_equal_body_it_falls_into() {
    assert_conditions(
        r#"function t($v) { $r = ""; switch ($v) { case 1: $r .= "a"; case 2: $r .= "a"; case 3: $r .= "b"; break; case 4: $r .= "b"; break; default: $r .= "b"; } return $r; }
echo t(1), ",", t(2), ",", t(3), ",", t(4), ",", t(5), "|";
switch ($argc) { case 1: echo "a"; case 2: echo "a"; break; }
"#,
        "aab,ab,b,b,b|aa",
    );
}

/// Verifies: A computed subject is released once, however many conditions it is compared with.
#[test]
fn test_switch_releases_a_temporary_subject() {
    assert_conditions(
        r#"$words = ["ab", "cd"];
for ($k = 0; $k < 3; $k++) {
    switch ($argc + $k) { case 1: echo "one"; break; case 2: echo "two"; break; case 9: echo "no"; break; default: echo "other"; }
    switch ($words[$k % 2] . $k) { case "ab0": echo "x"; break; case "cd1": echo "y"; continue 2; case "q": echo "z"; break; }
    echo ",";
}
"#,
        "onex,twoyother,",
    );
}
