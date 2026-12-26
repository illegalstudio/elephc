//! Purpose:
//! Verifies that user sorts free the strings converted from boxed `mixed` values and keys when
//! the comparator takes `string` parameters, as string builtins do.
//!
//! Called from:
//! - The runtime GC codegen integration suite on every executable target.
//!
//! Key details:
//! - `usort()`, `uasort()` and `uksort()` reach a named or first-class builtin through a direct
//!   callback adapter that converts each boxed argument to an owned string.
//! - `$argc` is 1 in every fixture and keeps the arrays from being constant-folded.
//! - A hash with `mixed` values stores each entry under its own tag, so `uasort()` has to box
//!   both values before it can call a `mixed` comparator at all.

use crate::support::*;

/// Runs `body` under heap debug and requires the expected output and a clean leak summary.
fn assert_clean(body: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(&format!("<?php\n{body}"));
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `usort()` over boxed values frees every converted string for both builtin spellings.
#[test]
fn test_usort_builtin_string_comparator_frees_converted_values() {
    assert_clean(
        r#"
$a = [3, "b", 1.5, "a$argc"]; usort($a, "strcmp"); echo json_encode($a);
$a = [3, "b", 1.5, "a$argc"]; usort($a, strcmp(...)); echo json_encode($a);
$n = ["x10", "b", 1.5, "x9$argc", null, true]; usort($n, "strnatcasecmp"); echo json_encode($n);
"#,
        r#"[1.5,3,"a1","b"][1.5,3,"a1","b"][null,true,1.5,"b","x10","x91"]"#,
    );
}

/// `uasort()` over a packed list and over a `mixed`-valued hash frees every converted string.
#[test]
fn test_uasort_builtin_string_comparator_frees_converted_values() {
    assert_clean(
        r#"
$l = [3, "b", 1.5, "a$argc"]; uasort($l, "strcmp"); echo json_encode($l);
$l = [3, "b", 1.5, "a$argc"]; uasort($l, strcmp(...)); echo json_encode($l), "\n";
$h = ["b" => "z$argc", "a" => $argc, 3 => 2.5, "q" => "b"]; uasort($h, "strcmp"); echo json_encode($h);
$h = ["b" => "z$argc", "a" => $argc, 3 => 2.5, "q" => "b"]; uasort($h, strcmp(...)); echo json_encode($h);
"#,
        concat!(
            r#"{"2":1.5,"0":3,"3":"a1","1":"b"}{"2":1.5,"0":3,"3":"a1","1":"b"}"#,
            "\n",
            r#"{"a":1,"3":2.5,"q":"b","b":"z1"}{"a":1,"3":2.5,"q":"b","b":"z1"}"#,
        ),
    );
}

/// `uksort()` over mixed integer and string keys frees every converted string.
#[test]
fn test_uksort_builtin_string_comparator_frees_converted_keys() {
    assert_clean(
        r#"
$k = ["b" => 1, "a" => $argc, 3 => 2]; uksort($k, "strcmp"); echo json_encode($k);
$k = ["b" => 1, "a" => $argc, 3 => 2]; uksort($k, strcmp(...)); echo json_encode($k);
"#,
        r#"{"3":2,"a":1,"b":1}{"3":2,"a":1,"b":1}"#,
    );
}

/// A user comparator with `string` parameters shares the adapter: it may overwrite or keep its
/// arguments, or throw, without leaking or invalidating the converted strings.
#[test]
fn test_string_typed_user_comparators_borrow_converted_arguments() {
    assert_clean(
        r#"
function rewrites(string $a, string $b): int { $a .= "x"; $b = $b . "x"; return strcmp($a, $b); }
function keeps(string $a, string $b): int { global $seen; $seen[$a] = $a; $seen[$b] = $b; return strcmp($a, $b); }
function throws(string $a, string $b): int { throw new Exception("no|"); }
$seen = [];
$a = [3, "b", 1.5, "a$argc"]; usort($a, rewrites(...)); echo json_encode($a);
$a = [3, "b", 1.5, "a$argc"]; usort($a, keeps(...)); echo json_encode($a);
ksort($seen, SORT_STRING); echo implode(",", $seen), "|";
$h = ["p" => "b$argc", "q" => "a", 3 => 7];
for ($i = 0; $i < 3; $i++) {
    try { usort($a, throws(...)); } catch (Exception $e) { echo $e->getMessage(); unset($e); }
    try { uasort($h, throws(...)); } catch (Exception $e) { echo $e->getMessage(); unset($e); }
    try { uksort($h, throws(...)); } catch (Exception $e) { echo $e->getMessage(); unset($e); }
}
echo count($a), count($h);
"#,
        r#"[1.5,3,"a1","b"][1.5,3,"a1","b"]1.5,3,a1,b|no|no|no|no|no|no|no|no|no|43"#,
    );
}

/// `__toString()` results are freed, and one that throws while the second argument is converted
/// does not strand the first argument's string.
#[test]
fn test_builtin_comparator_frees_stringable_conversions_and_throws() {
    assert_clean(
        r#"
class Text {
    public function __construct(private string $s) {}
    public function __toString(): string {
        if ($this->s === "bad") { throw new Exception("no|"); }
        return $this->s . "!";
    }
}
$a = [new Text("z$argc"), "b", new Text("a"), 7]; usort($a, "strcmp"); echo implode(",", $a), "|";
$h = ["p" => "b$argc", "q" => new Text("bad")];
for ($i = 0; $i < 3; $i++) {
    try { uasort($h, "strcmp"); } catch (Exception $e) { echo $e->getMessage(); unset($e); }
}
unset($a, $h);
"#,
        "7,a!,b,z1!|no|no|no|",
    );
}

/// `uasort()` hands a `mixed` comparator each hash value as a box: scalars, containers, null and
/// the value behind a reference. It releases the boxes when the comparator returns or throws.
#[test]
fn test_uasort_mixed_hash_values_reach_an_untyped_comparator() {
    assert_clean(
        r#"
$h = ["b" => [2], "a" => null, 3 => 2.5, "q" => true, "s" => "t$argc"];
uasort($h, fn($a, $b) => strcmp(gettype($a), gettype($b))); echo json_encode($h), "\n";
$x = "m$argc"; $r = ["b" => "z", "a" => $argc, "r" => "k"]; $r["r"] = &$x;
uasort($r, fn($a, $b) => strcmp($b, $a)); $x = "changed"; echo json_encode($r), "\n";
for ($i = 0; $i < 3; $i++) {
    try { uasort($h, function ($a, $b) { throw new Exception("no|"); }); }
    catch (Exception $e) { echo $e->getMessage(); unset($e); }
}
"#,
        concat!(
            r#"{"a":null,"b":[2],"q":true,"3":2.5,"s":"t1"}"#,
            "\n",
            r#"{"b":"z","r":"changed","a":1}"#,
            "\nno|no|no|",
        ),
    );
}
