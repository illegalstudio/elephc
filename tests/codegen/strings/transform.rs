//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of strings transform, including strtolower, strtoupper, and ucfirst.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use super::*;

/// Keeps form feed outside PHP's default trim mask in native calls, eval, and constant-folded pipes.
#[test]
fn test_trim_preserves_form_feed_with_default_mask() {
    let body = r#"$subject = " \x0b\x0cA\x0c\x0b ";
echo bin2hex(trim($subject)), "|", bin2hex(ltrim($subject)), "|", bin2hex(rtrim($subject));"#;
    for eval in [false, true] {
        let source = if eval { format!("<?php $source = $argc > 0 ? '{body}' : ''; eval($source);") }
            else { format!("<?php {body}") };
        assert_eq!(compile_and_run(&source), "0c410c|0c410c0b20|200b0c410c", "eval={eval}");
    }
    let pipe = r#"<?php echo bin2hex("\x0cA\x0c" |> trim(...));"#;
    assert_eq!(compile_and_run(pipe), "0c410c");
}

/// Verifies strtolower converts all alphabetic characters to lowercase.
#[test]
fn test_strtolower() {
    let out = compile_and_run(r#"<?php echo strtolower("Hello WORLD");"#);
    assert_eq!(out, "hello world");
}

/// Verifies strtoupper converts all alphabetic characters to uppercase.
#[test]
fn test_strtoupper() {
    let out = compile_and_run(r#"<?php echo strtoupper("Hello World");"#);
    assert_eq!(out, "HELLO WORLD");
}

/// Verifies ucfirst capitalizes the first character of a string.
#[test]
fn test_ucfirst() {
    let out = compile_and_run(r#"<?php echo ucfirst("hello");"#);
    assert_eq!(out, "Hello");
}

/// Verifies lcfirst lowercases the first character of a string.
#[test]
fn test_lcfirst() {
    let out = compile_and_run(r#"<?php echo lcfirst("Hello");"#);
    assert_eq!(out, "hello");
}

/// Verifies trim removes whitespace from both ends of a string.
#[test]
fn test_trim() {
    let out = compile_and_run("<?php echo trim(\"  hello  \");");
    assert_eq!(out, "hello");
}

/// Verifies ltrim removes whitespace from the left end of a string.
#[test]
fn test_ltrim() {
    let out = compile_and_run("<?php echo ltrim(\"  hello\");");
    assert_eq!(out, "hello");
}

/// Verifies rtrim removes whitespace from the right end of a string.
#[test]
fn test_rtrim() {
    let out = compile_and_run("<?php echo rtrim(\"hello  \");");
    assert_eq!(out, "hello");
}

/// Verifies str_repeat repeats a string the given number of times.
#[test]
fn test_str_repeat() {
    let out = compile_and_run(r#"<?php echo str_repeat("ab", 3);"#);
    assert_eq!(out, "ababab");
}

/// Verifies str_repeat handles large results that exceed the small-string inline buffer threshold (32768+ bytes), confirming the result is heap-allocated and its reported length is correct.
#[test]
fn test_str_repeat_large_heap_backed_result() {
    let out = compile_and_run(
        r#"<?php
echo strlen(str_repeat("ab", 32769));
echo ",";
$s = str_repeat("ab", 33000);
echo strlen($s);
"#,
    );
    assert_eq!(out, "65538,66000");
}

/// Verifies an uncaught `str_repeat()` negative count reports PHP's uncaught-`ValueError` fatal.
///
/// The count used to reach `__rt_str_repeat`, which printed a bare fatal no `catch` block could
/// ever intercept. It is now screened at the call site and raised as a real `ValueError`, so the
/// uncaught diagnostic gains PHP's `Uncaught ValueError:` prefix.
#[test]
fn test_str_repeat_negative_count_reports_runtime_error() {
    let err = compile_and_run_expect_failure(r#"<?php echo str_repeat("ab", -1);"#);
    assert!(err.contains(
        "Fatal error: Uncaught ValueError: str_repeat(): Argument #2 ($times) must be greater than or equal to 0"
    ));
}

/// Verifies `str_repeat()` with a negative count raises a catchable `ValueError` like PHP 8.4.
#[test]
fn test_str_repeat_negative_count_is_a_catchable_value_error() {
    let out = compile_and_run(
        r#"<?php
try {
    echo str_repeat("ab", -1);
} catch (ValueError $e) {
    echo get_class($e), "|", $e->getMessage();
}
echo "|", str_repeat("ab", 0), "|", str_repeat("ab", 2);
"#,
    );
    assert_eq!(
        out,
        "ValueError|str_repeat(): Argument #2 ($times) must be greater than or equal to 0||abab"
    );
}

/// Verifies strrev reverses the characters in a string.
#[test]
fn test_strrev() {
    let out = compile_and_run(r#"<?php echo strrev("Hello");"#);
    assert_eq!(out, "olleH");
}

/// Verifies ROT13 wraps both ASCII cases and preserves NUL and high bytes.
#[test]
fn test_str_rot13_bytes_and_involution() {
    let out = compile_and_run(r#"<?php
echo str_rot13("Hello, PHP!"), "|";
echo bin2hex(str_rot13("\x00A\xffz")), "|";
echo str_rot13(str_rot13("Abc XYZ!"));
"#);
    assert_eq!(out, "Uryyb, CUC!|004eff6d|Abc XYZ!");
}

/// Verifies namespaced, case-insensitive and named calls resolve the PHP builtin.
#[test]
fn test_str_rot13_named_and_namespaced() {
    let out = compile_and_run(r#"<?php
namespace Demo;
echo \STR_ROT13(string: "Abc"), "|", function_exists("str_rot13");
"#);
    assert_eq!(out, "Nop|1");
}

/// Verifies the transform reserves owned storage when its output exceeds concat scratch.
#[test]
fn test_str_rot13_large_result() {
    let out = compile_and_run(r#"<?php
$result = str_rot13(str_repeat("A", 65537));
echo strlen($result), "|", substr($result, 0, 2), "|", substr($result, -2);
"#);
    assert_eq!(out, "65537|NN|NN");
}

/// Verifies grapheme_strrev reverses ASCII text like strrev while returning the PHP string|false shape.
#[test]
fn test_grapheme_strrev_ascii() {
    let out = compile_and_run(r#"<?php echo grapheme_strrev("ABCDE");"#);
    assert_eq!(out, "EDCBA");
}

/// Verifies grapheme_strrev keeps a combining mark attached to its base character.
#[test]
fn test_grapheme_strrev_combining_mark_cluster() {
    let out = compile_and_run("<?php echo grapheme_strrev(\"Ae\\u{0301}B\");");
    assert_eq!(out, "Be\u{0301}A");
}

/// Verifies grapheme_strrev keeps emoji modifiers and ZWJ sequences together as one cluster.
#[test]
fn test_grapheme_strrev_emoji_modifier_zwj_cluster() {
    let out = compile_and_run("<?php echo grapheme_strrev(\"A\\u{1F469}\\u{1F3FD}\\u{200D}\\u{1F4BB}B\");");
    assert_eq!(out, "B\u{1F469}\u{1F3FD}\u{200D}\u{1F4BB}A");
}

/// Verifies grapheme_strrev preserves embedded NUL bytes while reversing surrounding clusters.
#[test]
fn test_grapheme_strrev_preserves_nul_bytes() {
    let out = compile_and_run(r#"<?php echo grapheme_strrev("ab\0cd");"#);
    assert_eq!(out.as_bytes(), b"dc\0ba");
}

/// Verifies grapheme_strrev participates in builtin lookup, namespace fallback, and first-class callable syntax.
#[test]
fn test_grapheme_strrev_lookup_and_first_class_callable() {
    let out = compile_and_run(
        r#"<?php
namespace Demo;
echo function_exists("GrApHeMe_StRrEv") ? "1" : "0";
echo ":";
echo GrApHeMe_StRrEv("desk");
echo ":";
$rev = grapheme_strrev(...);
echo $rev("tool");
"#,
    );
    assert_eq!(out, "1:ksed:loot");
}

/// Verifies str_replace performs a simple find-and-replace on a string.
#[test]
fn test_str_replace() {
    let out = compile_and_run(r#"<?php echo str_replace("World", "PHP", "Hello World");"#);
    assert_eq!(out, "Hello PHP");
}

/// Verifies str_replace replaces all occurrences of a needle in a string.
#[test]
fn test_str_replace_multiple() {
    let out = compile_and_run(r#"<?php echo str_replace("o", "0", "Hello World");"#);
    assert_eq!(out, "Hell0 W0rld");
}

/// Verifies explode splits a string on a delimiter and returns an indexed array.
#[test]
fn test_explode() {
    let out = compile_and_run(
        r#"<?php
$parts = explode(",", "a,b,c");
echo count($parts);
echo " ";
echo $parts[0] . " " . $parts[1] . " " . $parts[2];
"#,
    );
    assert_eq!(out, "3 a b c");
}

/// Verifies implode joins array elements into a string with a given separator.
#[test]
fn test_implode() {
    let out = compile_and_run(
        r#"<?php
$arr = ["Hello", "World"];
echo implode(" ", $arr);
"#,
    );
    assert_eq!(out, "Hello World");
}

/// Regression: `implode()` over an array whose STATIC type is `Mixed` SIGSEGVed on int elements.
///
/// A `Mixed` operand carries no compile-time element type, so `implode_runtime_label` sent it to
/// `__rt_implode` — the renderer that reads 16-byte string `{ptr,len}` slots. An int array stores
/// 8-byte payloads, so element 0 (`1`) was dereferenced as a string pointer and the process died
/// with SIGSEGV (exit 139). Measured with `php -n` (8.5.6):
/// `$r = eval('return [1,2];'); echo implode(",", $r);` prints `1,2`.
#[test]
fn test_implode_mixed_operand_int_elements() {
    let out = compile_and_run(
        r#"<?php
$r = eval('return [1, 2];');
echo implode(",", $r), "\n";
function h(): mixed { return [10, 20, 30]; }
echo implode("-", h()), "\n";
echo join(",", eval('return [7, 8];')), "\n";
echo implode(eval('return [4, 5];')), "\n";
"#,
    );
    assert_eq!(out, "1,2\n10-20-30\n7,8\n45\n");
}

/// Regression: `implode()` over a `Mixed` operand holding a BOOL array rendered the wrong bytes.
///
/// PHP stringifies `true` as `"1"` and `false` as the EMPTY string, which only `__rt_implode_bool`
/// does. Reading the 8-byte bool payloads as 16-byte string pairs silently produced `","` instead.
/// Measured with `php -n` (8.5.6): `implode(",", [true, false])` is `"1,"`.
#[test]
fn test_implode_mixed_operand_bool_elements() {
    let out = compile_and_run(
        r#"<?php
$r = eval('return [true, false];');
echo implode(",", $r), "|\n";
function h(): mixed { return [true, true]; }
echo implode("-", h()), "|\n";
"#,
    );
    assert_eq!(out, "1,|\n1-1|\n");
}

/// Guard: the `Mixed`-operand dispatcher must leave the layouts that already worked untouched.
///
/// String slots (value_type tag 1), boxed Mixed cells (tag 7), and the empty array (unstamped, so
/// it shares the int tag) all round-trip through `__rt_implode_dyn` unchanged. Measured with
/// `php -n` (8.5.6): `"a,b"`, `"1,a"`, and the empty string.
#[test]
fn test_implode_mixed_operand_preserves_string_and_boxed_layouts() {
    let out = compile_and_run(
        r#"<?php
echo implode(",", eval('return ["a", "b"];')), "|\n";
echo implode(",", eval('return [1, "a"];')), "|\n";
echo implode(",", eval('return [];')), "|\n";
"#,
    );
    assert_eq!(out, "a,b|\n1,a|\n|\n");
}

/// Regression: `implode()` over an array of FLOATS had no renderer at all.
///
/// A statically `array<float>` operand was refused at codegen with "implode array element PHP type
/// Float", and the same array behind a `Mixed` operand (runtime value_type tag 2) reached
/// `__rt_implode`, which read the 8-byte doubles as 16-byte string `{ptr,len}` pairs and SIGSEGVed
/// (exit 139). `__rt_implode_float` renders each element through `__rt_ftoa`, PHP's `precision=14`
/// / `zend_gcvt` spelling. Measured with `php -n` (8.5.6):
/// `implode(",", [1.5, 2.0, 1e20, 0.1+0.2, -0.0, INF])` is `1.5,2,1.0E+20,0.3,-0,INF`, and
/// `implode(",", [1/3, 1e-7, 1e15])` is `0.33333333333333,1.0E-7,1.0E+15`.
#[test]
fn test_implode_float_elements() {
    let out = compile_and_run(
        r#"<?php
echo implode(",", [1.5, 2.5]), "|\n";
echo implode(",", [1.5, 2.0, 1e20, 0.1 + 0.2, -0.0, INF]), "|\n";
echo implode(",", [1/3, 1e-7, 1e15]), "|\n";
echo implode(",", [-1.5, -INF]), "|\n";
echo implode(",", [2.0]), "|\n";
echo join(",", [1.5, 2.5]), "|\n";
echo implode([1.5, 2.5]), "|\n";
$r = eval('return [1.5, 2.5];');
echo implode(",", $r), "|\n";
function h(): mixed { return [1.25, 2.75, 3.0]; }
echo implode("-", h()), "|\n";
"#,
    );
    assert_eq!(
        out,
        "1.5,2.5|\n\
         1.5,2,1.0E+20,0.3,-0,INF|\n\
         0.33333333333333,1.0E-7,1.0E+15|\n\
         -1.5,-INF|\n\
         2|\n\
         1.5,2.5|\n\
         1.52.5|\n\
         1.5,2.5|\n\
         1.25-2.75-3|\n"
    );
}

/// Guard: the float renderer must publish the LIVE concat cursor before every conversion.
///
/// `__rt_ftoa` formats into `_concat_buf` at `_concat_off` and advances the offset by the bytes it
/// actually wrote — unlike `__rt_itoa`, which always reserves a fixed 21-byte scratch. Leaving
/// `_concat_off` parked at the implode result START made the second element's conversion overwrite
/// the glue already copied, so a glue LONGER than the rendered element is what exposes it. The
/// trailing concat and `strlen` pin the other half: the ABSOLUTE end offset must be stamped on
/// completion, or the next string written reuses the joined bytes. Measured with `php -n` (8.5.6).
#[test]
fn test_implode_float_publishes_concat_cursor() {
    let out = compile_and_run(
        r#"<?php
echo implode("XXXXXXXXXXXXXXXXXXXXXXXXXXXX", [1.5, 2.5, 3.5]), "|\n";
echo implode(",", [1.5, 2.5]) . "TAIL", "|\n";
echo strlen(implode(",", [1.5, 2.0, 1e20])), "|\n";
"#,
    );
    assert_eq!(
        out,
        "1.5XXXXXXXXXXXXXXXXXXXXXXXXXXXX2.5XXXXXXXXXXXXXXXXXXXXXXXXXXXX3.5|\n\
         1.5,2.5TAIL|\n\
         13|\n"
    );
}

/// Regression: `implode()` over a HASH held in a `Mixed` operand SIGSEGVed for every value type.
///
/// A statically `AssocArray` operand was already flattened into a temporary indexed array of its
/// values, but a `Mixed` operand carries no compile-time storage kind, so hash storage reached
/// `__rt_implode`, which read the entry table as 16-byte string slots and died (exit 139) — for
/// int, float, string, bool, null and heterogeneous values alike. The call site now probes
/// `__rt_heap_kind` and flattens kind 3 the same way, flagging the temporary so only IT is freed.
/// Measured with `php -n` (8.5.6): php's `implode()` reads only the VALUES, in insertion order.
#[test]
fn test_implode_mixed_operand_hash_storage() {
    let out = compile_and_run(
        r#"<?php
echo implode(",", eval('return ["k" => 10, "j" => 13];')), "|\n";
echo implode(",", eval('return ["k" => 1.5, "j" => 2.0];')), "|\n";
echo implode(",", eval('return ["k" => "aa", "j" => "bb"];')), "|\n";
echo implode(",", eval('return ["k" => true, "j" => false];')), "|\n";
echo implode(",", eval('return ["k" => null, "j" => null];')), "|\n";
echo implode(",", eval('return ["k" => 1, "j" => "two", "l" => 3.5, "m" => true, "n" => null];')), "|\n";
echo implode(",", eval('return [5 => 10, 9 => 13];')), "|\n";
echo implode(",", eval('return ["k" => 1];')), "|\n";
echo join("-", eval('return ["k" => 10, "j" => 13];')), "|\n";
echo implode(eval('return ["k" => 10, "j" => 13];')), "|\n";
"#,
    );
    assert_eq!(
        out,
        "10,13|\n1.5,2|\naa,bb|\n1,|\n,|\n1,two,3.5,1,|\n10,13|\n1|\n10-13|\n1013|\n"
    );
}

/// Guard: only the MATERIALIZED temporary may be freed, never the caller's own array.
///
/// The `Mixed` arm decides at runtime whether it handed the renderer a temporary (hash storage) or
/// the caller's own indexed array, so an unconditional deep-free would destroy a live operand.
/// Both storage kinds are joined twice and read afterwards. Measured with `php -n` (8.5.6).
#[test]
fn test_implode_mixed_operand_does_not_free_borrowed_array() {
    let out = compile_and_run(
        r#"<?php
$r = eval('return [1.5, 2.5, 3.5];');
echo implode(",", $r), "|", implode("-", $r), "|", count($r), "|\n";
$h = eval('return ["a" => 1.5, "b" => "two", "c" => 3];');
echo implode(",", $h), "|", implode("-", $h), "|", count($h), "|", $h["b"], "|\n";
"#,
    );
    assert_eq!(
        out,
        "1.5,2.5,3.5|1.5-2.5-3.5|3|\n1.5,two,3|1.5-two-3|3|two|\n"
    );
}

/// Regression: a statically `array<string, float>` hash had no `implode()` renderer.
///
/// `emit_loaded_assoc_array_values` stamps the values array with value_type tag 2 and appends the
/// raw f64 payloads as 8-byte words, so the float renderer reads it directly; before this the
/// lowering refused with "implode hash value PHP type Float". Measured with `php -n` (8.5.6):
/// `implode(",", ["x" => 1.5, "y" => 2.0])` is `1.5,2`.
#[test]
fn test_implode_hash_float_values() {
    let out = compile_and_run(
        r#"<?php
echo implode(",", ["x" => 1.5, "y" => 2.0]), "|\n";
echo implode("-", ["x" => 1e20, "y" => 0.1 + 0.2, "z" => -0.0]), "|\n";
"#,
    );
    assert_eq!(out, "1.5,2|\n1.0E+20-0.3--0|\n");
}

/// Verifies `implode()` and `join()` accept an ASSOCIATIVE array, joining its values.
///
/// PHP ignores the keys entirely, so this is ordinary code — but the renderers walk a dense
/// indexed payload and a hash was rejected outright at lowering time, whatever its value
/// type. The sparse-key case is the one that shows the keys really are ignored rather than
/// used as positions.
#[test]
fn test_implode_joins_associative_array_values() {
    let out = compile_and_run(
        r#"<?php
echo implode(",", ["a" => 1, "b" => 2, "c" => 3]), "|";
echo implode("-", ["x" => "p", "y" => "q"]), "|";
echo join(["x" => "p", "y" => "q"]), "|";
echo implode("|", [0 => "u", 5 => "v", 9 => "w"]);
"#,
    );
    assert_eq!(out, "1,2,3|p-q|pq|u|v|w");
}

/// Verifies the indexed copy `implode()` makes from a hash is released.
///
/// The values are copied into a fresh indexed array the caller owns, so the join has to
/// stack its STRING result pair while that copy is released — releasing first would free the
/// payload the join just read. A single call hides an imbalance; the loop is what makes one
/// accumulate. Measured with the release removed: 7 blocks and 400 bytes leaked.
#[test]
fn test_implode_releases_the_indexed_copy_it_makes_from_a_hash() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$map = ["a" => 1, "b" => 2, "c" => 3];
$strs = ["x" => "p", "y" => "q"];
for ($i = 0; $i < 200; $i++) {
    $s = implode(",", $map);
    $t = implode("-", $strs);
}
echo $s, $t;
"#,
    );
    let report = format!("{}{}", out.stdout, out.stderr);
    assert!(
        report.contains("leak summary: clean"),
        "implode must release the indexed copy it makes from a hash:\n{report}"
    );
}

/// Verifies explode followed by implode produces the expected string transformation.
#[test]
fn test_explode_implode_roundtrip() {
    let out = compile_and_run(
        r#"<?php
$str = "one-two-three";
$parts = explode("-", $str);
echo implode(", ", $parts);
"#,
    );
    assert_eq!(out, "one, two, three");
}

// --- v0.4 batch 2: more string functions ---

/// Verifies ucwords capitalizes the first character of each word in a string.
#[test]
fn test_ucwords() {
    let out = compile_and_run(r#"<?php echo ucwords("hello world foo");"#);
    assert_eq!(out, "Hello World Foo");
}

/// Verifies str_ireplace performs case-insensitive find-and-replace.
#[test]
fn test_str_ireplace() {
    let out = compile_and_run(r#"<?php echo str_ireplace("WORLD", "PHP", "Hello World");"#);
    assert_eq!(out, "Hello PHP");
}

/// Verifies str_pad with default right-padding when pad_type is omitted.
#[test]
fn test_str_pad_right() {
    let out = compile_and_run(r#"<?php echo str_pad("hi", 5);"#);
    assert_eq!(out, "hi   ");
}

/// Verifies str_pad left-padding when pad_type is explicitly 0 (left).
#[test]
fn test_str_pad_left() {
    let out = compile_and_run(r#"<?php echo str_pad("hi", 5, " ", 0);"#);
    assert_eq!(out, "   hi");
}

/// Verifies str_pad with pad_type 2 (both sides) and a custom pad character.
#[test]
fn test_str_pad_both() {
    let out = compile_and_run(r#"<?php echo str_pad("hi", 6, "-", 2);"#);
    assert_eq!(out, "--hi--");
}

/// Verifies str_pad left-padding with a custom zero character.
#[test]
fn test_str_pad_custom_char() {
    let out = compile_and_run(r#"<?php echo str_pad("42", 5, "0", 0);"#);
    assert_eq!(out, "00042");
}

/// Verifies str_split splits a string into chunks of a given length.
#[test]
fn test_str_split() {
    let out = compile_and_run(
        r#"<?php
$parts = str_split("Hello", 2);
echo count($parts) . " " . $parts[0] . " " . $parts[1] . " " . $parts[2];
"#,
    );
    assert_eq!(out, "3 He ll o");
}

/// Verifies `str_pad()` with an empty `$pad_string` raises PHP's catchable `ValueError`.
///
/// The runtime pad loop copied `$length - strlen($string)` bytes out of the pad string, so an
/// empty pad string made it read whatever followed the zero-length buffer: `str_pad("x", 4, "")`
/// returned `"xUUU"` built from uninitialized memory. PHP only rejects the empty pad string when
/// padding would actually happen, so the shorter-`$length` call must still return the input.
#[test]
fn test_str_pad_empty_pad_string_is_a_catchable_value_error() {
    let out = compile_and_run(
        r#"<?php
try {
    echo str_pad("x", 4, "");
} catch (ValueError $e) {
    echo get_class($e), "|", $e->getMessage();
}
echo "|", str_pad("xyz", 1, ""), "|", str_pad("x", 4, "-", STR_PAD_LEFT);
"#,
    );
    assert_eq!(
        out,
        "ValueError|str_pad(): Argument #3 ($pad_string) must not be empty|xyz|---x"
    );
}

/// Verifies an uncaught empty `str_pad()` pad string reports PHP's uncaught-`ValueError` fatal.
#[test]
fn test_str_pad_empty_pad_string_uncaught_reports_value_error_fatal() {
    let err = compile_and_run_expect_failure(r#"<?php echo str_pad("x", 4, "");"#);
    assert!(err.contains(
        "Fatal error: Uncaught ValueError: str_pad(): Argument #3 ($pad_string) must not be empty"
    ));
}

/// Verifies `str_pad()` rejects a `$pad_type` outside `STR_PAD_LEFT`/`RIGHT`/`BOTH`.
#[test]
fn test_str_pad_invalid_pad_type_is_a_catchable_value_error() {
    let out = compile_and_run(
        r#"<?php
try {
    echo str_pad("x", 4, "ab", 9);
} catch (ValueError $e) {
    echo get_class($e), "|", $e->getMessage();
}
echo "|", str_pad("x", 5, "ab", STR_PAD_BOTH);
"#,
    );
    assert_eq!(
        out,
        "ValueError|str_pad(): Argument #4 ($pad_type) must be STR_PAD_LEFT, STR_PAD_RIGHT, or STR_PAD_BOTH|abxab"
    );
}

/// Verifies `str_split()` with a non-positive `$length` raises PHP's catchable `ValueError`.
///
/// `__rt_str_split` advanced its cursor by the chunk length, so `0` spun forever pushing empty
/// chunks until the heap was exhausted and `-1` walked the cursor backwards and crashed.
#[test]
fn test_str_split_non_positive_length_is_a_catchable_value_error() {
    let out = compile_and_run(
        r#"<?php
foreach ([0, -1] as $len) {
    try {
        var_dump(str_split("abc", $len));
    } catch (ValueError $e) {
        echo get_class($e), "|", $e->getMessage(), "\n";
    }
}
echo implode(",", str_split("abcde", 2)), "\n";
"#,
    );
    assert_eq!(
        out,
        "ValueError|str_split(): Argument #2 ($length) must be greater than 0\n\
         ValueError|str_split(): Argument #2 ($length) must be greater than 0\n\
         ab,cd,e\n"
    );
}

/// Verifies an uncaught zero `str_split()` chunk length reports PHP's uncaught-`ValueError` fatal.
#[test]
fn test_str_split_zero_length_uncaught_reports_value_error_fatal() {
    let err = compile_and_run_expect_failure(r#"<?php var_dump(str_split("abc", 0));"#);
    assert!(err.contains(
        "Fatal error: Uncaught ValueError: str_split(): Argument #2 ($length) must be greater than 0"
    ));
}

/// Verifies `explode()` with an empty separator raises PHP's catchable `ValueError`.
///
/// A zero-length separator matched at every position, so the splitter never advanced and pushed
/// empty segments until the heap was exhausted.
#[test]
fn test_explode_empty_separator_is_a_catchable_value_error() {
    let out = compile_and_run(
        r#"<?php
try {
    var_dump(explode("", "abc"));
} catch (ValueError $e) {
    echo get_class($e), "|", $e->getMessage();
}
echo "|", implode("/", explode(",", "a,b,c"));
"#,
    );
    assert_eq!(
        out,
        "ValueError|explode(): Argument #1 ($separator) must not be empty|a/b/c"
    );
}

/// Verifies an uncaught empty `explode()` separator reports PHP's uncaught-`ValueError` fatal.
#[test]
fn test_explode_empty_separator_uncaught_reports_value_error_fatal() {
    let err = compile_and_run_expect_failure(r#"<?php var_dump(explode("", "abc"));"#);
    assert!(err.contains(
        "Fatal error: Uncaught ValueError: explode(): Argument #1 ($separator) must not be empty"
    ));
}

/// Verifies `explode()`'s third `$limit` parameter follows php-src for every sign.
///
/// A positive limit caps the element count and lets the last element absorb the remaining
/// suffix, `0` behaves like `1`, and a negative limit drops that many trailing segments —
/// including down to an empty array when it drops them all.
#[test]
fn test_explode_limit_matches_php_for_every_sign() {
    let out = compile_and_run(
        r#"<?php
$s = "a,b,c";
echo implode("/", explode(",", $s, 0)), "|";
echo implode("/", explode(",", $s, 1)), "|";
echo implode("/", explode(",", $s, 2)), "|";
echo implode("/", explode(",", $s, 3)), "|";
echo implode("/", explode(",", $s, 99)), "|";
echo count(explode(",", $s, -1)), ":", implode("/", explode(",", $s, -1)), "|";
echo count(explode(",", $s, -2)), ":", implode("/", explode(",", $s, -2)), "|";
echo count(explode(",", $s, -3)), "|";
echo count(explode(",", $s, -9)), "|";
echo count(explode(",", "", -1)), "|";
echo count(explode(",", "", 0));
"#,
    );
    assert_eq!(out, "a,b,c|a,b,c|a/b,c|a/b/c|a/b/c|2:a/b|1:a|0|0|0|1");
}

/// Verifies `wordwrap()` rejects the argument combinations reference PHP refuses to wrap with.
///
/// An empty `$break` left the wrapper with nothing to insert, so it silently returned the input
/// unwrapped; a zero `$width` with `$cut_long_words` asks for progress-free cutting. php-src
/// checks `$break` first, then the width/cut pair.
#[test]
fn test_wordwrap_invalid_arguments_are_catchable_value_errors() {
    let out = compile_and_run(
        r#"<?php
try {
    echo wordwrap("ab cd", 3, "");
} catch (ValueError $e) {
    echo get_class($e), "|", $e->getMessage();
}
echo "|";
try {
    echo wordwrap("abcdef", 0, "\n", true);
} catch (ValueError $e) {
    echo get_class($e), "|", $e->getMessage();
}
echo "|", wordwrap("ab cd", 3, "|"), "|", wordwrap("abcdef", 0, "\n", false);
"#,
    );
    assert_eq!(
        out,
        "ValueError|wordwrap(): Argument #3 ($break) must not be empty|\
         ValueError|wordwrap(): Argument #4 ($cut_long_words) cannot be true when argument #2 ($width) is 0|\
         ab|cd|abcdef"
    );
}

/// Verifies sprintf zero-pads an integer to a given width.
#[test]
fn test_sprintf_zero_padded_int() {
    let out = compile_and_run(r#"<?php echo sprintf("%05d", 42);"#);
    assert_eq!(out, "00042");
}

/// Regression: a string builtin applied to a boxed `Mixed` value inside a concatenation must
/// unbox the argument into the string ABI registers. Before the fix `strtoupper` read the stale
/// left-hand concat operand (`"L:"`) instead of the Mixed argument, producing `"L:L:"`.
#[test]
fn test_strtoupper_of_mixed_in_concatenation() {
    let out = compile_and_run(r#"<?php $j = json_decode('"widget"'); echo "L:" . strtoupper($j);"#);
    assert_eq!(out, "L:WIDGET");
}

/// Regression: the same unboxing applies across string-transform builtins taking a `Mixed`
/// argument (here `strtolower`, `strrev`, `ucfirst`), not just `strtoupper`.
#[test]
fn test_string_transforms_of_mixed_argument() {
    let out = compile_and_run(
        r#"<?php
        $h = json_decode('"HELLO"');
        $a = json_decode('"abc"');
        echo strtolower($h), "|", strrev($a), "|", ucfirst($a);
        "#,
    );
    assert_eq!(out, "hello|cba|Abc");
}

/// Regression: multi-argument string builtins must also unbox a `Mixed` string argument, whether
/// it is the subject (`str_replace` arg 3), the haystack (`strpos`), or the source (`explode`) —
/// not only the first argument. Before the fix these read stale string registers for a Mixed arg.
#[test]
fn test_multiarg_string_builtins_of_mixed_argument() {
    let out = compile_and_run(
        r#"<?php
        $m = json_decode('"hello world"');
        echo str_replace("o", "0", $m), "|", strpos($m, "world"), "|", implode(",", explode(" ", $m));
        "#,
    );
    assert_eq!(out, "hell0 w0rld|6|hello,world");
}

/// Verifies `str_pad()` to a target width far beyond the 64 KiB concat scratch buffer produces the
/// full padded string instead of running the pad loop past the scratch end (overflow regression).
#[test]
fn test_str_pad_target_larger_than_concat_scratch() {
    let out = compile_and_run(
        r#"<?php
$p = str_pad("a", 1 << 20, "xy");
echo strlen($p), "|", substr($p, 0, 5), "|", substr($p, -5);
"#,
    );
    assert_eq!(out, "1048576|axyxy|xyxyx");
}

/// Verifies `str_repeat()` reports PHP's allocation-overflow fatal error instead of crashing when
/// `length * times` wraps a machine word (`4 * 2^62` wraps to 0, which used to pass the 64 KiB
/// scratch check and then SIGBUS while copying `times * length` bytes).
#[test]
fn test_str_repeat_length_times_overflow_is_a_controlled_error() {
    let err = compile_and_run_expect_failure(r#"<?php echo str_repeat("aaaa", 4611686018427387904);"#);
    assert!(
        err.contains("Fatal error: Possible integer overflow in memory allocation"),
        "expected an allocation-overflow fatal error, got: {err}"
    );
}

// --- Expansive transformers beyond the 64 KiB concat scratch buffer ---

/// Verifies `htmlspecialchars()` on a payload whose worst-case 6x entity expansion cannot fit the
/// shared 64 KiB concat scratch buffer produces the full correct escaping instead of writing past
/// the scratch end into the adjacent BSS globals (concat-scratch overflow regression).
#[test]
fn test_htmlspecialchars_result_larger_than_concat_scratch() {
    let out = compile_and_run(
        r#"<?php
$h = htmlspecialchars(str_repeat("<a href=\"x\">&'", 8000));
echo strlen($h), "|", substr($h, 0, 12), "|", substr($h, -12);
"#,
    );
    assert_eq!(out, "312000|&lt;a href=&|;&amp;&#039;");
}

/// Verifies `html_entity_decode()` of an entity-encoded payload longer than the 64 KiB concat
/// scratch buffer decodes every entity through the heap fallback.
#[test]
fn test_html_entity_decode_input_larger_than_concat_scratch() {
    let out = compile_and_run(
        r#"<?php
$d = html_entity_decode(str_repeat("&lt;a&gt;&amp;&quot;&#039;", 5000));
echo strlen($d), "|", substr($d, 0, 8), "|", substr($d, -8);
"#,
    );
    assert_eq!(out, "30000|<a>&\"'<a|\"'<a>&\"'");
}

/// Verifies `nl2br()` on an all-newline-heavy payload whose worst-case 7x expansion exceeds the
/// 64 KiB concat scratch buffer keeps every injected break tag intact.
#[test]
fn test_nl2br_result_larger_than_concat_scratch() {
    let out = compile_and_run(
        r#"<?php
$n = nl2br(str_repeat("a\nb\n", 20000));
echo strlen($n), "|", substr($n, 0, 8), "|", substr($n, -8);
"#,
    );
    assert_eq!(out, "320000|a<br />\n|b<br />\n");
}

/// Verifies `addslashes()` / `stripslashes()` round-trip a payload whose 2x escaped form exceeds
/// the 64 KiB concat scratch buffer, so both directions take the heap fallback and stay byte-exact.
#[test]
fn test_addslashes_roundtrip_larger_than_concat_scratch() {
    let out = compile_and_run(
        r#"<?php
$s = str_repeat("a'b\"c\\d", 20000);
$a = addslashes($s);
$b = stripslashes($a);
echo strlen($a), "|", substr($a, 0, 10), "|", strlen($b), "|", ($b === $s ? "same" : "DIFF");
"#,
    );
    assert_eq!(out, "200000|a\\'b\\\"c\\\\d|140000|same");
}

/// Verifies `wordwrap()` on a payload whose wrapped form far exceeds the 64 KiB concat scratch
/// buffer inserts every break string instead of running the copy helper past the scratch end.
#[test]
fn test_wordwrap_result_larger_than_concat_scratch() {
    let out = compile_and_run(
        r#"<?php
$t = str_repeat("hello world ", 8000);
$w = wordwrap($t, 5, "<BR>", true);
echo strlen($w), "|", substr($w, 0, 14), "|", substr($w, -9);
"#,
    );
    assert_eq!(out, "144000|hello<BR>world|world<BR>");
}

/// Verifies `str_replace()` with an expanding replacement whose result exceeds the 64 KiB concat
/// scratch buffer emits every replacement instead of overrunning the scratch end.
#[test]
fn test_str_replace_expansion_larger_than_concat_scratch() {
    let out = compile_and_run(
        r#"<?php
$s = str_repeat("ab", 40000);
$r = str_replace("a", "XYZW", $s);
echo strlen($r), "|", substr($r, 0, 10), "|", substr($r, -10);
"#,
    );
    assert_eq!(out, "200000|XYZWbXYZWb|XYZWbXYZWb");
}

/// Verifies `str_ireplace()` with an expanding case-insensitive replacement whose result exceeds
/// the 64 KiB concat scratch buffer stays byte-exact through the heap fallback.
#[test]
fn test_str_ireplace_expansion_larger_than_concat_scratch() {
    let out = compile_and_run(
        r#"<?php
$s = str_repeat("ab", 40000);
$i = str_ireplace("A", "0123456789", $s);
echo strlen($i), "|", substr($i, 0, 12), "|", substr($i, -12);
"#,
    );
    assert_eq!(out, "440000|0123456789b0|b0123456789b");
}

/// Verifies `substr_replace()` on a subject plus replacement that together exceed the 64 KiB
/// concat scratch buffer keeps the prefix, replacement, and suffix intact.
#[test]
fn test_substr_replace_result_larger_than_concat_scratch() {
    let out = compile_and_run(
        r#"<?php
$s = str_repeat("x", 50000);
$r = str_repeat("R", 50000);
$o = substr_replace($s, $r, 100, 200);
echo strlen($o), "|", $o[0], $o[99], $o[100], $o[50099], $o[50100];
"#,
    );
    assert_eq!(out, "99800|xxRRx");
}

/// Verifies `number_format()` still formats correctly when the shared concat scratch buffer is
/// already nearly full, which used to spill its grouped output past the scratch end.
#[test]
fn test_number_format_near_end_of_concat_scratch() {
    let out = compile_and_run(
        r#"<?php
$pad = str_repeat("z", 65400);
$n = $pad . number_format(1234567.891, 2, ".", ",");
echo strlen($n), "|", substr($n, -12);
"#,
    );
    assert_eq!(out, "65412|1,234,567.89");
}

/// Verifies `join()` behaves as `implode()`'s alias for the two-argument call form.
/// Fixture and expectation come from `LC_ALL=C php`: `join(", ", ["a","b","c"])` is `"a, b, c"`.
#[test]
fn test_join_with_separator() {
    let out = compile_and_run(r#"<?php echo join(", ", ["a", "b", "c"]);"#);
    assert_eq!(out, "a, b, c");
}

/// Verifies `join()`'s single-argument form joins with an empty separator.
/// PHP declares `join(string|array $separator, ?array $array = null)`, so `join($array)`
/// concatenates the elements: `LC_ALL=C php` prints `abc`.
#[test]
fn test_join_single_array_argument() {
    let out = compile_and_run(r#"<?php echo join(["a", "b", "c"]);"#);
    assert_eq!(out, "abc");
}

/// Verifies `join()` resolves case-insensitively and through a namespace-qualified call,
/// and that its parameters are reachable by name.
#[test]
fn test_join_case_insensitive_namespaced_and_named_args() {
    let out = compile_and_run(
        r#"<?php
$a = ["x", "y"];
echo JOIN("-", $a), "|", \join("+", $a), "|", join(separator: "*", array: $a);
"#,
    );
    assert_eq!(out, "x-y|x+y|x*y");
}

/// Verifies `join()` joins an integer array, which routes through the integer renderer.
#[test]
fn test_join_int_array() {
    let out = compile_and_run(r#"<?php echo join("+", [1, 2, 3]), "|", join([1, 2, 3]);"#);
    assert_eq!(out, "1+2+3|123");
}

/// Verifies `implode()`/`join()` accept an empty array literal, whose element type is
/// uninhabited. `LC_ALL=C php` prints an empty string for both.
#[test]
fn test_join_empty_array() {
    let out = compile_and_run(r#"<?php echo "[", implode("", []), join([]), "]";"#);
    assert_eq!(out, "[]");
}

/// Emits PHP's precision-loss deprecation for weak float-to-int builtin arguments.
#[test]
fn test_str_repeat_float_count_precision_loss_is_deprecated() {
    let out = compile_and_run_capture(
        r#"<?php
echo str_repeat("a", 2.7), "|";
$counts = [2.7, 2];
echo str_repeat("b", $counts[0]), "|";
echo eval('return str_repeat("c", 2.7);');
"#,
    );
    assert_eq!(out.stdout, "aa|bb|cc");
    assert_eq!(
        out.diagnostics
            .matches("Deprecated: Implicit conversion from float 2.7 to int loses precision")
            .count(),
        3,
        "{}",
        out.stderr
    );
}

/// Stringifies boxed arrays and resources consistently in concat and `implode()`.
#[test]
fn test_boxed_arrays_and_resources_use_php_string_conversion() {
    let out = compile_and_run_capture(
        r#"<?php
function boxed_string_value(mixed $value): mixed { return $value; }
$resource = fopen("php://memory", "r");
echo boxed_string_value([0]), "|";
echo "[" . boxed_string_value([1]) . "]|";
echo implode(",", [boxed_string_value([2]), boxed_string_value($resource)]);
"#,
    );
    assert!(
        out.stdout.starts_with("Array|[Array]|Array,Resource id #"),
        "{}",
        out.stdout
    );
    assert_eq!(
        out.diagnostics.matches("Warning: Array to string conversion").count(),
        3,
        "{}",
        out.stderr
    );
}

/// Verifies `ucwords()` accepts PHP's second `$separators` argument positionally and by
/// name. `$separators` is a byte SET: each listed byte ends a word, an empty set leaves only
/// the very first character capitalized, and a separator run capitalizes only the byte after
/// the last one. The final case pins PHP's own default set, which includes the `\r`, `\f`,
/// and `\v` that the previous hard-coded space/tab/newline scan silently ignored.
/// Every expected value is verbatim `LC_ALL=C php` 8.4 output for the same program.
#[test]
fn test_ucwords_separators_positional_and_named() {
    let out = compile_and_run(
        r#"<?php
var_dump(ucwords("hello world"));
var_dump(ucwords("hello|world", "|"));
var_dump(ucwords("hello-world", "-"));
var_dump(ucwords("hello world-again", " -"));
var_dump(ucwords("hello world", ""));
var_dump(ucwords("", "-"));
var_dump(ucwords("a.b.c", "."));
var_dump(ucwords("hello world", separators: "|"));
var_dump(ucwords(string: "hello|world", separators: "|"));
var_dump(ucwords("--x", "-"));
var_dump(ucwords("1abc def"));
var_dump(ucwords("HELLO world"));
var_dump(ucwords("hello\tworld\nfoo\rbar\fbaz\vqux"));
"#,
    );
    assert_eq!(
        out,
        "string(11) \"Hello World\"\n\
string(11) \"Hello|World\"\n\
string(11) \"Hello-World\"\n\
string(17) \"Hello World-Again\"\n\
string(11) \"Hello world\"\n\
string(0) \"\"\n\
string(5) \"A.B.C\"\n\
string(11) \"Hello world\"\n\
string(11) \"Hello|World\"\n\
string(3) \"--X\"\n\
string(8) \"1abc Def\"\n\
string(11) \"HELLO World\"\n\
string(27) \"Hello\tWorld\nFoo\rBar\u{0c}Baz\u{0b}Qux\"\n"
    );
}

/// Verifies the separator set is honored when neither the subject nor the set can be folded
/// at compile time, so the runtime membership scan is exercised rather than a constant.
/// `$argc` is 1 for a binary run without arguments.
/// Expected values are verbatim `LC_ALL=C php` 8.4 output for the same program.
#[test]
fn test_ucwords_separators_from_runtime_values() {
    let out = compile_and_run(
        r#"<?php
$subject = "hello|world-again" . ($argc > 100 ? "z" : "");
$separators = "|" . ($argc > 100 ? "" : "-");
var_dump(ucwords($subject, $separators));
var_dump(ucwords($subject, separators: $separators));
var_dump(ucwords($subject));
"#,
    );
    assert_eq!(
        out,
        "string(17) \"Hello|World-Again\"\n\
string(17) \"Hello|World-Again\"\n\
string(17) \"Hello|world-again\"\n"
    );
}

/// Verifies `str_replace()` with an ARRAY `$search`, php's idiomatic form.
///
/// It did not compile at all: the EIR backend refused with `str_replace string coercion for PHP
/// type Array(Str)`, because the shared string-coercion helper has no array case — and rightly so,
/// an array is not a string. The array form gets its own path instead.
///
/// Two rules are measured on `php -n` 8.5.6 and neither is guessable:
///
/// - The pairs CASCADE. Each applies to the result of the last, not to the original subject, so
///   `str_replace(["a","b"], ["b","c"], "a")` answers `"c"` — the `a` became a `b`, and the second
///   pair then rewrote it.
/// - A `$replace` array SHORTER than `$search` pairs the remainder with the empty string:
///   `str_replace(["a","b"], ["1"], "abc")` answers `"1c"`, not `"1bc"`.
#[test]
fn test_str_replace_accepts_an_array_search() {
    let out = compile_and_run(
        r#"<?php
var_dump(str_replace(["a", "b"], ["1", "2"], "abcabc"));
var_dump(str_replace(["a", "b"], "X", "abcabc"));
var_dump(str_replace(["a", "b"], ["1"], "abc"));
var_dump(str_replace(["a", "b", "c"], [], "abc"));
var_dump(str_replace(["a", "b"], ["b", "c"], "a"));
var_dump(str_replace([], [], "abc"));
var_dump(str_replace(["z"], ["!"], "abc"));
var_dump(str_replace(["abcdef"], ["x"], "abc"));
var_dump(str_replace(["ab", "bc"], ["-", "+"], "abcabc"));
var_dump(str_replace(["a"], ["b"], ""));
$s = ["x", "y"];
$r = ["1", "2"];
var_dump(str_replace($s, $r, "xyxy"));
var_dump(str_replace("a", "Z", "banana"));
"#,
    );
    assert_eq!(
        out,
        concat!(
            "string(6) \"12c12c\"\n",
            "string(6) \"XXcXXc\"\n",
            "string(2) \"1c\"\n",
            "string(0) \"\"\n",
            "string(1) \"c\"\n",
            "string(3) \"abc\"\n",
            "string(3) \"abc\"\n",
            "string(3) \"abc\"\n",
            "string(4) \"-c-c\"\n",
            "string(0) \"\"\n",
            "string(4) \"1212\"\n",
            "string(6) \"bZnZnZ\"\n",
        )
    );
}

/// Verifies `str_replace()` with an ARRAY `$subject`, which php answers with an array.
///
/// The call did not compile at all: the subject reached the shared string coercion, which has no
/// array case. What makes this form different from the array `$search` landed alongside it is that
/// the RESULT SHAPE moves — php replaces inside every element and hands back an array — so the
/// builtin needed a `check` hook that reads the subject's type. A plain string subject still
/// answers a string, which is what every existing call site relied on.
///
/// Both search forms go through the same loop, scalar and array, and the subject is re-dumped
/// afterwards to pin that php replaces into a COPY rather than in place.
#[test]
fn test_str_replace_accepts_an_array_subject() {
    let out = compile_and_run(
        r#"<?php
var_dump(str_replace("a", "X", ["abc", "aaa"]));
var_dump(str_replace(["a", "b"], ["1", "2"], ["ab", "ba"]));
var_dump(str_replace("a", "X", []));
var_dump(str_replace(["a"], "Y", ["aa", "b"]));
$subject = ["one", "two", "three"];
var_dump(str_replace("t", "T", $subject));
var_dump($subject);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "array(2) {\n  [0]=>\n  string(3) \"Xbc\"\n  [1]=>\n  string(3) \"XXX\"\n}\n",
            "array(2) {\n  [0]=>\n  string(2) \"12\"\n  [1]=>\n  string(2) \"21\"\n}\n",
            "array(0) {\n}\n",
            "array(2) {\n  [0]=>\n  string(2) \"YY\"\n  [1]=>\n  string(1) \"b\"\n}\n",
            "array(3) {\n  [0]=>\n  string(3) \"one\"\n  [1]=>\n  string(3) \"Two\"\n  [2]=>\n  string(5) \"Three\"\n}\n",
            "array(3) {\n  [0]=>\n  string(3) \"one\"\n  [1]=>\n  string(3) \"two\"\n  [2]=>\n  string(5) \"three\"\n}\n",
        )
    );
}

/// Verifies `str_ireplace()` is case-insensitive in EVERY argument shape, not just the scalar one.
///
/// Both array loops called `__rt_str_replace` unconditionally, so an array `$search` silently
/// matched case-SENSITIVELY: `str_ireplace(["A","N"], ["x","y"], "banana")` answered `"banana"`
/// where php answers `"bxyxyx"`. The single-element spelling hid it — `["A"]` against `"BANANA"`
/// answers the same either way — so the fixture uses a subject with no uppercase match at all.
///
/// The array SUBJECT was a second failure with the same cause and a different symptom: with no
/// `check` hook this builtin took the contract's declared `Str`, so it answered a string where
/// php answers an array, having replaced inside the last element only.
///
/// Every expectation measured on `php -n` 8.5.6.
#[test]
fn test_str_ireplace_folds_case_in_every_argument_shape() {
    let out = compile_and_run(
        r#"<?php
var_dump(str_ireplace(["A", "N"], ["x", "y"], "banana"));
var_dump(str_ireplace(["A"], "x", "BANANA"));
var_dump(str_ireplace("A", "x", ["banana", "Apple"]));
var_dump(str_ireplace(["A", "P"], ["x", "y"], ["banana", "Apple"]));
"#,
    );
    assert_eq!(
        out,
        concat!(
            "string(6) \"bxyxyx\"\n",
            "string(6) \"BxNxNx\"\n",
            "array(2) {\n  [0]=>\n  string(6) \"bxnxnx\"\n  [1]=>\n  string(5) \"xpple\"\n}\n",
            "array(2) {\n  [0]=>\n  string(6) \"bxnxnx\"\n  [1]=>\n  string(5) \"xyyle\"\n}\n",
        )
    );
}

/// Verifies php's fourth `str_replace()` argument reports the replacements the WHOLE call made.
///
/// The parameter was declared by VALUE and capped out by `max_args: 3`, so
/// `str_replace($a, $b, $s, $n)` — the idiomatic spelling — did not compile at all:
/// `str_replace() takes exactly 3 arguments`.
///
/// The count is written even when nothing matched, which is why `$z` starts at 99 here: php
/// leaves `int(0)`, not the previous value. Every expectation measured on `php -n` 8.5.6.
#[test]
fn test_str_replace_reports_its_replacement_count() {
    let out = compile_and_run(
        r#"<?php
$n = 0;
var_dump(str_replace("a", "b", "banana", $n), $n);
$m = 0;
var_dump(str_replace(["a", "n"], ["x", "y"], "banana", $m), $m);
$z = 99;
var_dump(str_replace("q", "w", "banana", $z), $z);
$i = 0;
var_dump(str_ireplace("A", "b", "banana", $i), $i);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "string(6) \"bbnbnb\"\nint(3)\n",
            "string(6) \"bxyxyx\"\nint(5)\n",
            "string(6) \"banana\"\nint(0)\n",
            "string(6) \"bbnbnb\"\nint(3)\n",
        )
    );
}

/// Verifies the count spans every element when `$subject` is an array.
///
/// The array-subject helper answers the result ARRAY in the register the scalar helpers use for
/// the count, so it reports the count beside it — and the write-back has to take that register
/// before the array reclaims it. Measured on `php -n` 8.5.6.
#[test]
fn test_str_replace_counts_across_an_array_subject() {
    let out = compile_and_run(
        r#"<?php
$a = 0;
str_replace("a", "b", ["banana", "apple", "kiwi"], $a);
var_dump($a);
$b = 0;
str_replace(["a", "n"], ["x", "y"], ["banana", "apple"], $b);
var_dump($b);
$c = 7;
str_replace("z", "q", ["banana", "apple"], $c);
var_dump($c);
$d = 0;
str_ireplace(["A", "P"], ["x", "y"], ["banana", "Apple"], $d);
var_dump($d);
$e = 3;
var_dump(str_replace("a", "b", [], $e), $e);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "int(4)\n",
            "int(6)\n",
            "int(0)\n",
            "int(6)\n",
            "array(0) {\n}\nint(0)\n",
        )
    );
}

/// Verifies `similar_text()` answers php's count, in every shape its recursion branches on.
///
/// The builtin was absent entirely — `Undefined function: similar_text` — and php's algorithm
/// recurses into BOTH remainders around the longest common substring it finds. The corpus is
/// chosen for the branches: empty strings, a shared prefix only, a shared suffix only, both,
/// repeated runs (`mississippi`/`missouri`), and a reversal that shares no run longer than one.
///
/// Every expectation measured on `php -n` 8.5.6, and the engine was differed against php's own
/// builtin over 576 pairs of this corpus with zero mismatches before it was wired up.
#[test]
fn test_similar_text_counts_the_way_php_does() {
    let out = compile_and_run(
        r#"<?php
var_dump(similar_text("World shares", "Hello World"));
var_dump(similar_text("abc", "abd"));
var_dump(similar_text("", ""));
var_dump(similar_text("abc", ""));
var_dump(similar_text("mississippi", "missouri"));
var_dump(similar_text("abcdefghij", "jihgfedcba"));
var_dump(similar_text("aXbXc", "abc"));
"#,
    );
    assert_eq!(
        out,
        concat!(
            "int(5)\n",
            "int(2)\n",
            "int(0)\n",
            "int(0)\n",
            "int(5)\n",
            "int(1)\n",
            "int(3)\n",
        )
    );
}

/// Verifies the optional third argument receives php's percentage, by reference.
///
/// Two things had to be right for this to land. The prelude's parameter is declared `mixed`, not
/// left untyped: an untyped by-reference parameter takes its type from the call site, and a
/// prelude is resolved before any call site is seen, so the caller read back its own initial
/// `0.0` twice and uninitialized memory once. And the backend refused a FLOAT caller local
/// outright — `by-reference Mixed parameter writeback to PHP type Float` — for a program php runs.
///
/// Both strings empty is the case that would divide by zero; php answers `float(0)`.
#[test]
fn test_similar_text_writes_its_percentage_by_reference() {
    let out = compile_and_run(
        r#"<?php
$p = 0.0;
var_dump(similar_text("abc", "abd", $p), round($p, 6));
$q = 0.0;
var_dump(similar_text("World shares", "Hello World", $q), round($q, 6));
$r = 0.0;
var_dump(similar_text("", "", $r), $r);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "int(2)\nfloat(66.666667)\n",
            "int(5)\nfloat(43.478261)\n",
            "int(0)\nfloat(0)\n",
        )
    );
}

/// Verifies `(int)` over a numeric STRING caps at PHP_INT_MAX/MIN instead of wrapping.
///
/// PHP applies two different rules, and elephc was using the wrong one here. A float VALUE is
/// reduced modulo 2^64 (`(int)1e19` is negative in PHP too, and `__rt_php_float_to_int` is right
/// to do that); a numeric STRING is CAPPED. Routing the string through the wrapping helper made
/// `(int)"1e19"` answer -8446744073709551616, and `(int)"1e308"` answer 0.
///
/// The `9007199254740993` case is the guard on the fix: 2^53+1 is exactly representable as an
/// integer but not as a double, so a cap applied to the parsed double instead of to the
/// integer-form parse would round it down by one.
#[test]
fn test_int_cast_of_a_numeric_string_caps_instead_of_wrapping() {
    let out = compile_and_run(
        r#"<?php
$cases = ["1e19", "-1e19", "1.8e19", "1e100", "1e308", "9e18", "9.9", "-9.9",
          "9223372036854775807", "9223372036854775808", "-9223372036854775809",
          "9007199254740993"];
foreach ($cases as $s) { echo (int)$s, ","; }
"#,
    );
    assert_eq!(
        out,
        "9223372036854775807,-9223372036854775808,9223372036854775807,9223372036854775807,9223372036854775807,9000000000000000000,9,-9,9223372036854775807,9223372036854775807,-9223372036854775808,9007199254740993,"
    );
}

/// Pins the same cap on the LITERAL inputs the constant folder sees, and on `intval()`.
///
/// The runtime siblings above feed the helper a variable, so they never reach `fold_intval` or
/// the literal `(int)` fold. Those entry points parse with Rust's `i64::from_str`, which simply
/// refuses `"1e19"` and a 310-digit run and leaves the call to the runtime; a future fold that
/// accepted them by routing through `f64` would silently answer `-8446744073709551616` and `0`
/// here while every existing test stayed green.
#[test]
fn test_int_cast_and_intval_of_literal_numeric_strings_match_php() {
    let out = compile_and_run(
        r#"<?php
echo (int)"1e19", ",", (int)"-1e19", ",";
echo intval("1e19"), ",", intval("-1e19"), ",";
echo (int)"1111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111", ",";
echo intval("1111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111111"), ",";
echo (int)"1e309", ",", intval("1e309"), ",";
echo intval("9223372036854775808"), ",", intval("-9223372036854775809"), ",";
echo intval("9007199254740993"), ",", intval("42"), ",";
"#,
    );
    assert_eq!(
        out,
        "9223372036854775807,-9223372036854775808,\
9223372036854775807,-9223372036854775808,\
0,0,\
0,0,\
9223372036854775807,-9223372036854775808,\
9007199254740993,42,"
    );
}

/// Verifies a numeric string whose value overflows the double casts to 0, as PHP does.
///
/// `strtoll` saturates a 310-digit integer to PHP_INT_MAX, so the integer-form path answered
/// with that; PHP classifies such a string as a double, and INF casts to 0. The check has to
/// come before the integer/float form choice, because this string is integer-form.
#[test]
fn test_int_cast_of_an_infinite_numeric_string_is_zero() {
    let out = compile_and_run(
        r#"<?php
$huge = str_repeat("1", 310);
echo (int)$huge, ",", (int)("-" . $huge), ",", (int)("   " . $huge), ",";
echo (int)"1e309", ",", (int)"-1e309", ",";
$finite = str_repeat("1", 309);
echo (int)$finite, ",";
"#,
    );
    assert_eq!(
        out,
        "0,0,0,0,0,9223372036854775807,"
    );
}
