//! Purpose:
//! End-to-end checks for builtins eval runs on their compiled runtime routine.
//!
//! Called from:
//! - `cargo test --test codegen_tests_eval eval_runtime_bridge` through Rust's test harness.
//!
//! Key details:
//! - The fragments reach `eval()` through a variable, so the interpreter runs them: a literal
//!   fragment would be compiled ahead of time and never touch the bridge.
//! - Each fixture is one eval-linked program, which lowers the whole bridge catalog, so the
//!   cases share a compile instead of taking one each.
//! - Expected output was taken from PHP 8.5. `strcoll()` returns libc's raw result, whose
//!   magnitude differs between C libraries (glibc on AArch64 gives -64 for "a" and "b"), so
//!   only its sign is compared.

use crate::support::*;

/// Verifies every bridged builtin family inside `eval()`: direct calls, named arguments,
/// nullable defaults, string and closure callbacks, `call_user_func`, first-class callable
/// syntax, `function_exists` and Reflection, with a clean heap at exit.
#[test]
fn test_eval_runtime_bridge_builtins_match_php() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
function run(string $code): mixed { return eval($code); }
function gt5(int $v): bool { return $v > 5; }
$cases = [
    'return levenshtein("flaw", "lawn") . "," . similar_text("World", "Word") . "," . soundex("Robert") . "," . metaphone("Thompson");',
    'return strnatcmp("img12", "img10") . "," . strnatcasecmp("A1", "a2") . "," . (strcoll("a", "b") <=> 0) . "," . substr_compare("Hello", "llo", -3) . "," . version_compare("1.0", "1.0.1");',
    'return strspn("42 apples", "0123456789") . "," . strspn("42 apples", "0123456789", 1, null) . "," . strcspn("abcd", "cd", 1, 2) . "," . strrchr("a/b/c", "/") . "," . strrchr("a/b/c", "/", true);',
    'return str_increment("Az") . "," . str_decrement("Ba") . "," . stripcslashes("a\\\\x41") . "," . htmlspecialchars_decode("&lt;b&gt;") . "," . quoted_printable_decode("a=3Db") . "," . strlen(str_shuffle("abcdef"));',
    'return convert_uudecode(convert_uuencode("round trip")) . "," . bin2hex(hebrev("\xE0\xE1")) . "," . count(get_html_translation_table(HTML_SPECIALCHARS));',
    '$t = strtok("a b c", " "); $o = []; while ($t !== false) { $o[] = $t; $t = strtok(" "); } return implode("-", $o) . "," . strtok("x y", " ");',
    'return json_encode(unpack("nbig/Clittle", "\x01\x02\x03")) . http_build_query(["a" => 1, "b" => [2, 3]]);',
    'return json_encode(array_change_key_case(["Ab" => 1, "cD" => 2], CASE_UPPER)) . json_encode(array_find_key([3, 8, 12], "gt5")) . json_encode(array_find_key([3, 8], function ($v) { return $v > 5; }));',
    'return json_encode(array_diff_ukey(["a" => 1, "b" => 2], ["A" => 9], "strcasecmp")) . json_encode(array_intersect_ukey(["a" => 1, "b" => 2], ["A" => 9], "strcasecmp")) . json_encode(array_diff_uassoc(["a" => 1, "b" => 2], ["A" => 1], "strcasecmp")) . json_encode(array_intersect_uassoc(["a" => 1, "b" => 2], ["A" => 1], "strcasecmp"));',
    'return json_encode(array_udiff_assoc(["a" => "X", "b" => "y"], ["a" => "x"], "strcasecmp")) . json_encode(array_uintersect_assoc(["a" => "X", "b" => "y"], ["a" => "x"], "strcasecmp")) . json_encode(array_udiff_uassoc(["a" => 1, "b" => 2], ["a" => 1], function ($x, $y) { return $x <=> $y; }, "strcmp")) . json_encode(array_uintersect_uassoc(["a" => 1, "b" => 2], ["A" => 1], function ($x, $y) { return $x <=> $y; }, "strcasecmp"));',
    'return call_user_func("levenshtein", "kitten", "sitting") . "," . levenshtein(string2: "b", string1: "a") . "," . (function_exists("strtok") ? "exists" : "missing");',
    '$f = levenshtein(...); $r = new ReflectionFunction("strspn"); return $f("a", "b") . "," . ($r->isInternal() ? "internal" : "user") . "," . $r->getNumberOfParameters() . "," . $r->getNumberOfRequiredParameters();',
];
foreach ($cases as $i => $code) {
    echo $i, ": ", run($code), "\n";
}
"#,
    );
    assert!(output.success, "{}", output.stderr);
    assert_eq!(
        output.stdout,
        "0: 2,4,R163,0MPSN\n\
         1: 1,-1,-1,0,-1\n\
         2: 2,1,1,/c,a/b\n\
         3: Ba,Az,aA,<b>,a=b,6\n\
         4: round trip,e1e0,5\n\
         5: a-b-c,x\n\
         6: {\"big\":258,\"little\":3}a=1&b%5B0%5D=2&b%5B1%5D=3\n\
         7: {\"AB\":1,\"CD\":2}11\n\
         8: {\"b\":2}{\"a\":1}{\"b\":2}{\"a\":1}\n\
         9: {\"b\":\"y\"}{\"a\":\"X\"}{\"b\":2}{\"a\":1}\n\
         10: 3,1,exists\n\
         11: 1,internal,4,2\n"
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Verifies a bridged builtin behaves like a PHP internal function at the call boundary:
/// the contract deprecation, `null` passed to a non-nullable scalar, the internal wording
/// of `ArgumentCountError` for too few and too many arguments, and a strict-mode `TypeError`.
#[test]
fn test_eval_runtime_bridge_internal_function_errors() {
    let out = compile_and_run(
        r#"<?php
function run(string $code): mixed { return eval($code); }
set_error_handler(function (int $level, string $message): bool {
    echo "[", $level === E_DEPRECATED ? "deprecated" : "other", ": ", $message, "]";
    return true;
});
$cases = [
    'return bin2hex(utf8_decode("\xC3\xA9")) . "," . bin2hex(utf8_encode("\xE9"));',
    'return levenshtein(null, "ab");',
    'try { return levenshtein("a"); } catch (ArgumentCountError $e) { return get_class($e) . ": " . $e->getMessage(); }',
    'try { return levenshtein("a", "b", 1, 1, 1, 1); } catch (ArgumentCountError $e) { return get_class($e) . ": " . $e->getMessage(); }',
    'try { return strcoll("a"); } catch (ArgumentCountError $e) { return get_class($e) . ": " . $e->getMessage(); }',
    'declare(strict_types=1); try { return levenshtein(1, "b"); } catch (TypeError $e) { return get_class($e) . ": " . $e->getMessage(); }',
];
foreach ($cases as $i => $code) {
    echo $i, ": ", run($code), "\n";
}
"#,
    );
    assert_eq!(
        out,
        "0: [deprecated: Function utf8_decode() is deprecated since 8.2, visit the php.net documentation for various alternatives]\
         [deprecated: Function utf8_encode() is deprecated since 8.2, visit the php.net documentation for various alternatives]e9,c3a9\n\
         1: [deprecated: levenshtein(): Passing null to parameter #1 ($string1) of type string is deprecated]2\n\
         2: ArgumentCountError: levenshtein() expects at least 2 arguments, 1 given\n\
         3: ArgumentCountError: levenshtein() expects at most 5 arguments, 6 given\n\
         4: ArgumentCountError: strcoll() expects exactly 2 arguments, 1 given\n\
         5: TypeError: levenshtein(): Argument #1 ($string1) must be of type string, int given\n"
    );
}

/// Verifies the highlighters inside `eval()` in a program that never calls them directly, so it
/// links no tokenizer bridge: Magician installs the chopper's scan into the runtime's slots, and
/// the output matches PHP 8.5's for a string, a stripped file and an echoed file with a `#!`
/// line, with a clean heap at exit.
#[test]
fn test_eval_highlight_runs_on_the_magician_scan() {
    let output = compile_and_run_with_heap_debug(
        r##"<?php
file_put_contents(__DIR__ . "/e.php", "#!php\n<?php  // x\n 1;");
eval($argc > 0 ? 'var_dump(highlight_string("<?php 1; /* c */", true)); var_dump(php_strip_whitespace(__DIR__ . "/e.php")); highlight_file(__DIR__ . "/e.php"); echo "\n";' : '');
"##,
    );
    assert!(output.success, "{}", output.stderr);
    assert_eq!(
        output.stdout,
        r#"string(174) "<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php 1</span><span style="color: #007700">; </span><span style="color: #FF8000">/* c */</span></code></pre>"
string(9) "<?php  1;"
<pre><code style="color: #000000"><span style="color: #0000BB">&lt;?php  </span><span style="color: #FF8000">// x
 </span><span style="color: #0000BB">1</span><span style="color: #007700">;</span></code></pre>
"#
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}
