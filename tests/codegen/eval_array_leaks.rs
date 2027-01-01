//! Purpose:
//! Ownership tests for the array builtins run by the `eval()` interpreter: every temporary key,
//! value and callback result must be released, including when a callback throws.
//!
//! Called from:
//! - `cargo test --test codegen_tests_eval` through Rust's test harness.
//!
//! Key details:
//! - Expected text is PHP's output for the same fragment.
//! - Each fragment runs three times under the heap checker, so one leaked cell per call shows.

use crate::support::compile_and_run_with_heap_debug;

/// Runs `body` three times inside `eval()` and asserts its output and a clean heap.
fn assert_clean_eval(body: &str, expected: &str) {
    let source = format!("<?php\nfor ($i = 0; $i < 3; $i++) eval('{body}');\n");
    let out = compile_and_run_with_heap_debug(&source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected.repeat(3), "stderr: {}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Array builtins that build a new array release the temporaries they copy from.
#[test]
fn test_eval_array_builders_release_temporaries() {
    assert_clean_eval(
        r#"$x = ["a" => "b", "c" => "d"]; $n = ["1", "2"];
echo json_encode([array_reverse($x), array_reverse($n, true), array_values($x), array_keys($x),
  array_flip($x), array_merge($x, $n), array_slice($x, 0, 1), array_unique($n),
  array_combine($n, $n), array_fill(0, 2, "q"), array_fill_keys($n, "q"), array_chunk($n, 1),
  array_column([["id" => "a"]], "id"), array_count_values($n), array_pad($n, 3, "z"),
  range(1, 3), str_split("abc", 2)]);
unset($x, $n);"#,
        concat!(
            r#"[{"c":"d","a":"b"},{"1":"2","0":"1"},["b","d"],["a","c"],{"b":"a","d":"c"},"#,
            r#"{"a":"b","c":"d","0":"1","1":"2"},{"a":"b"},["1","2"],{"1":"1","2":"2"},["q","q"],"#,
            r#"{"1":"q","2":"q"},[["1"],["2"]],["a"],{"1":1,"2":1},["1","2","z"],[1,2,3],["ab","c"]]"#,
        ),
    );
}

/// Array builtins that reduce, search or mutate release the entries they read.
#[test]
fn test_eval_array_readers_and_mutators_release_temporaries() {
    assert_clean_eval(
        r#"$x = ["a" => "b", "c" => "d"]; $n = ["1", "2"];
echo json_encode([array_diff($n, $x), array_diff_key($x, $n), array_intersect($n, $n),
  array_intersect_key($x, $x), array_sum($n), array_product($n), array_search("2", $n),
  in_array("2", $n), current($x), key($x), next($x), end($x), prev($x), reset($x)]);
$s = ["3", "1", "2"]; sort($s); $r = $s; rsort($r); $a = $x; asort($a); $k = $x; ksort($k);
natsort($s); array_push($s, "4"); array_unshift($s, "0"); $p = array_pop($s); $q = array_shift($s);
$cut = array_splice($s, 1, 1, ["z", "w"]); $m = $x; array_splice($m, 0, 1, "y");
echo json_encode([$s, $r, $a, $k, $p, $q, $cut, $m]);
unset($x, $n, $s, $r, $a, $k, $p, $q, $cut, $m);"#,
        concat!(
            r#"[["1","2"],{"a":"b","c":"d"},["1","2"],{"a":"b","c":"d"},3,2,1,true,"b","a","d","d","b","b"]"#,
            r#"[["1","z","w","3"],["3","2","1"],{"a":"b","c":"d"},{"a":"b","c":"d"},"4","0",["2"],"#,
            r#"{"0":"y","c":"d"}]"#,
        ),
    );
}

/// Callback builtins release arguments and results, including when the callback throws.
#[test]
fn test_eval_array_callbacks_release_temporaries() {
    assert_clean_eval(
        r#"$x = ["a" => "b", "c" => "d"]; $n = ["2", "1"];
echo json_encode([array_map("strtoupper", $x), array_map(null, $n, $n),
  array_filter($x, function ($v) { return $v === "d"; }),
  array_reduce($n, function ($c, $v) { return $c . $v; }, "")]);
array_walk($n, function (&$v) { $v .= "!"; });
array_walk($x, function ($v, $k) { echo $k, $v; });
usort($n, "strcmp"); uksort($x, "strcmp"); uasort($x, "strcmp");
echo json_encode([$n, $x]);
try { array_map(function ($v) { throw new Exception("x"); }, $x); } catch (Exception $e) { echo 1; }
try { array_filter($x, function ($v) { throw new Exception("x"); }); } catch (Exception $e) { echo 2; }
try { usort($n, function ($a, $b) { throw new Exception("x"); }); } catch (Exception $e) { echo 3; }
try { array_walk($n, function ($v) { throw new Exception("x"); }); } catch (Exception $e) { echo 4; }
unset($x, $n, $e);"#,
        concat!(
            r#"[{"a":"B","c":"D"},[["2","2"],["1","1"]],{"c":"d"},"21"]abcd"#,
            r#"[["1!","2!"],{"a":"b","c":"d"}]1234"#,
        ),
    );
}
