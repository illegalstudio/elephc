//! Purpose:
//! Checks that by-reference array builtins called from eval fragments release every temporary.
//!
//! Called from:
//! - The runtime GC integration suite.
//!
//! Key details:
//! - Mutators rebuild their array, so a leaked key, element read or replacement shows up as
//!   live blocks at exit even though the PHP-visible result is correct.
//! - Locals, globals, element/property storage and dynamic callables use different write-backs.

use crate::support::*;

/// Every call form below acts on `$l` and has a deterministic result.
const MUTATIONS: &str = r#"
    sort($l); echo json_encode($l);
    rsort($l); echo json_encode($l);
    asort($l); echo json_encode($l);
    arsort($l); echo json_encode($l);
    ksort($l); echo json_encode($l);
    krsort($l, SORT_NUMERIC); echo json_encode($l);
    natsort($l); echo json_encode($l);
    natcasesort($l); echo json_encode($l), "|";
    shuffle($l); echo count($l), "|";
    sort($l); echo array_push($l, 9), array_unshift($l, 8, 7), json_encode($l);
    echo array_pop($l), array_shift($l), json_encode($l), "|";
    echo json_encode(array_splice($l, 1, 1, [5, 6])), json_encode($l);
    array_splice($l, 0, 1, 4); echo json_encode($l), "|";
    usort($l, function ($a, $b) { return $b <=> $a; }); echo json_encode($l);
    uasort($l, function ($a, $b) { return $a <=> $b; }); echo json_encode($l);
    uksort($l, function ($a, $b) { return $a <=> $b; }); echo json_encode($l), "|";
    array_walk($l, function (&$value, $key) { $value = $value . "-" . $key; });
    echo json_encode($l), "|";
    echo end($l), prev($l), next($l), reset($l), current($l);
"#;

/// Output of `MUTATIONS` when `$l` starts as `[3, 1, 2]`.
const MUTATED: &str = concat!(
    r#"[1,2,3][3,2,1]{"2":1,"1":2,"0":3}[3,2,1][3,2,1]{"2":1,"1":2,"0":3}"#,
    r#"{"2":1,"1":2,"0":3}{"2":1,"1":2,"0":3}|3|"#,
    r#"46[8,7,1,2,3,9]98[7,1,2,3]|"#,
    r#"[1][7,5,6,2,3][4,5,6,2,3]|"#,
    r#"[6,5,4,3,2]{"4":2,"3":3,"2":4,"1":5,"0":6}[6,5,4,3,2]|"#,
    r#"["6-0","5-1","4-2","3-3","2-4"]|2-43-32-46-06-0"#,
);

/// Runs a fixture and requires the expected output with an empty heap at exit.
fn assert_clean(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\n{}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Mutating an eval-local array releases rebuild temporaries, operands and callback results.
#[test]
fn test_eval_array_mutators_release_local_temporaries() {
    assert_clean(
        &format!("<?php function f() {{ eval('$l = [3, 1, 2]; {MUTATIONS}'); }} f();"),
        MUTATED,
    );
}

/// Mutating a global alias hands the replacement to the program's own storage.
#[test]
fn test_eval_array_mutators_release_global_temporaries() {
    assert_clean(
        &format!(
            "<?php $l = [3, 1, 2]; function f() {{ global $l; eval('global $l; {MUTATIONS}'); }} \
             f(); echo '|', count($l); unset($l);"
        ),
        &format!("{MUTATED}|5"),
    );
}

/// String keys and refcounted elements survive the rebuild without extra owners.
#[test]
fn test_eval_array_mutators_release_hash_and_string_elements() {
    assert_clean(
        r#"<?php function f() { eval('
$l = ["b" => "x3", "a" => "x1", 5 => "x2"];
array_push($l, "x" . "9"); array_unshift($l, "x" . "0"); echo json_encode($l);
echo array_shift($l), array_pop($l), json_encode($l), "|";
ksort($l, SORT_STRING); echo json_encode($l);
echo json_encode(array_splice($l, 1, 1, "y")), json_encode($l);
usort($l, "strcmp"); echo json_encode($l), "|";
$copy = $l; $n = "array_push"; $n($l, [1, 2]); call_user_func_array("rsort", [&$copy]);
echo json_encode($l), json_encode($copy);
'); } f();"#,
        concat!(
            r#"{"0":"x0","b":"x3","a":"x1","1":"x2","2":"x9"}x0x9{"b":"x3","a":"x1","0":"x2"}|"#,
            r#"{"0":"x2","a":"x1","b":"x3"}{"a":"x1"}{"0":"x2","1":"y","b":"x3"}["x2","x3","y"]|"#,
            r#"["x2","x3","y",[1,2]]["y","x3","x2"]"#,
        ),
    );
}

/// Element, property, static-property and aliased targets retire the replacement they retain.
#[test]
fn test_eval_array_mutators_release_indirect_targets() {
    assert_clean(
        r#"<?php function f() { eval('
class MutatedHolder { public $a = [3, 1]; public static $s = [3, 1]; }
$o = new MutatedHolder(); $m = ["q" => [3, 1]]; $l = [3, 1]; $z = &$l;
sort($o->a); array_push($o->a, 4); sort(MutatedHolder::$s); array_push(MutatedHolder::$s, 4);
sort($m["q"]); array_push($m["q"], 4); sort($l); array_push($l, 4);
array_walk($m["q"], function (&$value) { $value++; });
echo json_encode($o->a), json_encode(MutatedHolder::$s), json_encode($m), json_encode($z);
'); } f();"#,
        r#"[1,3,4][1,3,4]{"q":[2,4,5]}[1,3,4]"#,
    );
}

/// A throwing callback leaves the array unchanged and abandons no collected entries.
#[test]
fn test_eval_array_mutators_release_entries_when_callback_throws() {
    assert_clean(
        r#"<?php function f() { eval('
$l = ["b" => "x3", "a" => "x1"];
$fail = function ($a, $b) { throw new Exception("t"); };
try { usort($l, $fail); } catch (Exception $e) { echo $e->getMessage(); unset($e); }
try { uksort($l, $fail); } catch (Exception $e) { echo $e->getMessage(); unset($e); }
try { array_walk($l, $fail); } catch (Exception $e) { echo $e->getMessage(); unset($e); }
echo json_encode($l);
'); } f();"#,
        r#"ttt{"b":"x3","a":"x1"}"#,
    );
}
