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

/// A float, int or bool argument to a `Str -> Str` runtime builtin is converted to its PHP
/// string form, through direct calls, a string callable, `call_user_func()` and `array_map()`.
#[test]
fn test_unary_string_builtins_convert_scalar_arguments() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$f = $argc + 0.5;
$i = intdiv($argc, 1) + 9;
$t = $argc > 0;
$n = $argc < 0;
echo strtoupper($f), "|", strtolower($f), "|", strrev($f), "|", nl2br($f), "|", addslashes($f), "\n";
echo strtoupper($i), "|", strrev($i), "|", bin2hex($i), "|", base64_encode($f), "\n";
echo strtoupper($t), "|", strrev($n), "|", urlencode($f * 1e20), "\n";
$fn = 'strrev';
echo $fn($f), "|", call_user_func('strtoupper', $f), "|", implode(",", array_map('strrev', [$f, $i])), "\n";
for ($k = 0; $k < 3; $k++) { echo strrev($f + $k), " "; }
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "1.5|1.5|5.1|1.5|1.5\n10|01|3130|MS41\n1||1.5E%2B20\n5.1|1.5|5.1,01\n5.1 5.2 5.3 "
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{}",
        out.stderr
    );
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

/// Verifies `Stringable` objects are converted through `__toString()` in every string
/// argument position of `str_replace()` and friends, for direct and named calls, through a
/// `Stringable` parameter, and in a subclass whose parent does not declare the method (#3147).
#[test]
fn test_str_replace_stringable_objects() {
    let out = compile_and_run(
        r#"<?php
class T { public function __toString(): string { return "b"; } }
class P { }
class C extends P { public function __toString(): string { return "a,b"; } }
echo str_replace(new T, "z", "abc"), "\n";
echo str_replace("b", new T, "abc"), "\n";
echo str_replace("b", "z", new T), "\n";
echo str_replace(search: new T, replace: "-", subject: "xbx"), "\n";
echo strpos(new T, "b"), "\n";
echo strlen(new T), "\n";
echo count(explode(",", new C)), "\n";
function f(Stringable $s): string { return str_replace($s, "!", "a" . $s . "z"); }
echo f(new T), "\n";
echo str_ireplace(new T, "Z", "aBcAbC"), "\n";
echo substr(new T, 0, 1), "\n";
echo strtoupper(new T), "\n";
"#,
    );
    assert_eq!(out, "azc\nabc\nz\nx-x\n0\n1\n2\na!z\naZcAZC\nb\nB\n");
}

/// PHP converts a `Stringable` argument after every argument was evaluated, in parameter order,
/// and still converts the original object when a later argument reassigns its variable (#3147).
#[test]
fn test_stringable_arguments_convert_after_argument_evaluation() {
    let out = compile_and_run(
        r#"<?php
class T {
    public function __construct(private string $s) {}
    public function __toString(): string { echo "[", $this->s, "]"; return $this->s; }
}
function say(string $s): string { echo "<", $s, ">"; return $s; }
echo str_replace(new T("a"), say("z"), "banana"), "\n";
echo str_replace(subject: new T("xyz"), search: new T("x"), replace: say("w")), "\n";
function reassign(T $t): void {
    echo str_replace($t, ($t = new T("n")) ? "r" : "", "banana"), "\n";
}
reassign(new T("a"));
"#,
    );
    assert_eq!(out, "<z>[a]bznznz\n<w>[x][xyz]wyz\n[a]brnrnr\n");
}

/// `declare(strict_types=1)` refuses an object at an internal function's string parameter in
/// PHP, so the weak-mode conversion must not apply there: the program is rejected at compile
/// time, for positional and named arguments, instead of silently calling `__toString()`.
#[test]
fn test_strict_types_does_not_convert_stringable_builtin_arguments() {
    for call in ["str_replace($s, 'a', 'b')", "strtoupper(string: $s)", "strlen($s)"] {
        let source = format!(
            "<?php\ndeclare(strict_types=1);\n\
             class S {{ public function __toString(): string {{ return 's'; }} }}\n\
             function f(S $s): void {{ echo {call}; }}\n\
             f(new S());\n"
        );
        let error = compile_cli_file_with_flags_expect_failure(&source, &[]);
        assert!(!error.is_empty() && !error.contains("panicked"), "{call}: {error}");
    }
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

/// Integer implode formats large and negative values without overwriting its own output via
/// the shared `_concat_buf` itoa scratch area.
#[test]
fn test_implode_int_content_with_large_and_negative_values() {
    let out = compile_and_run(
        r#"<?php
echo implode(",", range(1, 100)), "\n";
echo implode("::", [0, 9, 10, 99, 100, 101, -1, -9, -10, -99, -100, PHP_INT_MAX, PHP_INT_MIN]), "\n";
"#,
    );
    assert_eq!(
        out,
        "1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32,33,34,35,36,37,38,39,40,41,42,43,44,45,46,47,48,49,50,51,52,53,54,55,56,57,58,59,60,61,62,63,64,65,66,67,68,69,70,71,72,73,74,75,76,77,78,79,80,81,82,83,84,85,86,87,88,89,90,91,92,93,94,95,96,97,98,99,100\n\
0::9::10::99::100::101::-1::-9::-10::-99::-100::9223372036854775807::-9223372036854775808\n"
    );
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
        out.stderr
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
        out.stderr.matches("Warning: Array to string conversion").count(),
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

/// Case conversion crosses sixteen-byte vector and eight-byte word boundaries, preserves empty
/// and already-correct strings, and leaves non-ASCII UTF-8 bytes untouched.
#[test]
fn test_case_conversion_vector_boundaries_and_high_bytes() {
    let out = compile_and_run(
        r#"<?php
$a = str_repeat("AbC", 7);
echo strtolower($a), "|", strtoupper("aBc"), "|",
     strtolower(""), "|", strtoupper("ABC"), "|",
     strtolower("a\xc3\xa9Z"), "|", strtoupper("z\xc3\xa9A"), "\n";
"#,
    );
    assert_eq!(out, "abcabcabcabcabcabcabc|ABC||ABC|a\u{e9}z|Z\u{e9}A\n");
}

/// Reversal moves whole words then a byte tail, so lengths at and around the word boundary and
/// repeated-copy growth both return the exact source bytes.
#[test]
fn test_strrev_and_str_repeat_word_boundaries() {
    let out = compile_and_run(
        r#"<?php
$s = "abcdefghijklmnopq";
echo strrev($s), "|", strrev("a"), "|", strrev(""), "|",
     strlen(str_repeat("ab", 32)), "|", str_repeat("x", 1), "|",
     strlen(str_repeat("abc", 40)), "\n";
"#,
    );
    assert_eq!(out, "qponmlkjihgfedcba|a||64|x|120\n");
}

/// Constant `str_repeat()` lengths fold without allocating; a runtime count keeps the call.
#[test]
fn test_strlen_str_repeat_lengths_match_php() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$s = "ab";
echo strlen(str_repeat($s, 7)), '|';
echo strlen(str_repeat("abc", 0)), '|';
$n = $argc + 3;
echo strlen(str_repeat($s, $n)), "\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "14|0|8\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{}",
        out.stderr
    );
}

/// Length-only ASCII case conversion folds to the source length and keeps heap ownership clean.
#[test]
fn test_strlen_case_conversion_lengths_match_php() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$s = "Hello Wörld";
$t = str_repeat("ab", 7);
echo strlen(strtolower($s)), '|', strlen(strtoupper($s)), '|', strlen(strtolower($t)), "\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "12|12|14\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{}",
        out.stderr
    );
}

/// Length-only md5/base64 observations fold to their exact encoded lengths while preserving
/// operand evaluation, the binary md5 form, and heap ownership.
#[test]
fn test_strlen_md5_and_base64_lengths_match_php() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$s = str_repeat("abc", 40);
echo strlen(md5($s)), '|', strlen(base64_encode($s)), '|';
foreach ([0, 1, 2, 3, 4, 5, 119, 120, 121] as $n) {
    $t = str_repeat("a", $n);
    echo strlen(base64_encode($t)), ',';
}
echo '|', strlen(md5('abc', true)), '|';
$c = 0;
function f() { global $c; $c++; return 'abc'; }
echo strlen(md5(f())), '|', $c, "\n";
"#,
    );
    assert!(out.success, "program crashed: {}", out.stderr);
    assert_eq!(out.stdout, "32|160|0,4,4,4,8,8,160,160,164,|16|32|1\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{}",
        out.stderr
    );
}

/// Disabling EIR optimization keeps the real md5/base64 calls and produces the same lengths.
#[test]
fn test_strlen_md5_and_base64_lengths_no_ir_opt() {
    without_ir_opt(|| {
        let out = compile_and_run(
            r#"<?php
$s = str_repeat("abc", 40);
echo strlen(md5($s)), '|', strlen(base64_encode($s)), "\n";
"#,
        );
        assert_eq!(out, "32|160\n");
    });
}

/// Literal trim subjects and masks fold to their byte length; a `..` range mask
/// stays on the runtime path and must still match PHP.
#[test]
fn test_trim_length_only_literals_fold_to_their_byte_length() {
    let out = compile_and_run(
        r#"<?php
$s = "   hello world   ";
echo strlen(ltrim($s)), "|", strlen(rtrim($s)), "|", strlen(trim($s)), "|";
echo strlen(ltrim($s, " h")), "|", strlen(rtrim($s, " d")), "|", strlen(trim($s, " hd")), "|";
echo strlen(trim("abcxyz", "a..c")), "|";
$mask = $argc > 0 ? "a..c" : "a";
echo strlen(trim("abcxyz", $mask));
"#,
    );
    assert_eq!(out, "14|14|11|13|13|9|3|3");
}

/// Invalid trim charlists emit PHP's four `Invalid '..'-range` warnings with the
/// caller-visible function name in native code and in the eval interpreter.
#[test]
fn test_trim_invalid_ranges_warn_in_native_and_eval() {
    let body = r#"$s = "a.b";
echo ltrim($s, "b..a"), "|";
$m = $argc > 0 ? "b..a" : "a";
echo ltrim($s, $m), "|";
echo trim("abc", "..c"), "|";
echo rtrim("abc", "a.."), "|";
echo trim("d", "a..c..x"), "|";
echo chop("abc", "c..a"), "|";
echo trim("abc", "a..c"), "\n";"#;
    let expected = [
        "Warning: ltrim(): Invalid '..'-range, '..'-range needs to be incrementing",
        "Warning: trim(): Invalid '..'-range, no character to the left of '..'",
        "Warning: rtrim(): Invalid '..'-range, no character to the right of '..'",
        "Warning: trim(): Invalid '..'-range",
        "Warning: chop(): Invalid '..'-range, '..'-range needs to be incrementing",
    ];
    for eval in [false, true] {
        let source = if eval {
            format!("<?php $source = $argc > 0 ? '{body}' : ''; eval($source);")
        } else {
            format!("<?php {body}")
        };
        let out = compile_and_run_with_heap_debug(&source);
        assert!(out.success, "program crashed: {}", out.stderr);
        assert_eq!(out.stdout, "||ab|abc|d|ab|\n", "eval={eval}");
        for warning in expected {
            assert!(
                out.stderr.contains(warning),
                "missing {warning:?} for eval={eval}:\n{}",
                out.stderr
            );
        }
    }
}

/// PHP `start..end` trim ranges follow `php_charmask` in native code and in the eval
/// interpreter, including a runtime mask, decreasing ranges, three-dot forms, and
/// invalid ranges whose bytes stay literal.
#[test]
fn test_trim_ranges_match_php_in_native_and_eval() {
    let body = r#"$s = "abcxyz"; $m = "a..c";
echo trim($s, $m), "|", ltrim($s, $m), "|", rtrim($s, $m), "|";
$rm = $argc > 0 ? "a..c" : "a";
echo trim($s, $rm), "|", trim($s, "a..z0..9"), "|", trim("abc", "c..a"), "|";
echo bin2hex(ltrim("a.b", "b..a")), "|", bin2hex(trim("acb.", "b..a")), "|",
     bin2hex(trim("Z", "a...c")), "|", bin2hex(trim("d", "a..c..x")), "|",
     bin2hex(trim("a/b", "a..c")), "|", bin2hex(trim(".abc.", "..c")), "|",
     bin2hex(trim("mxdny", "x..y..z")), "|", bin2hex(trim(".", "....")), "|",
     bin2hex(trim("A1b", "a...c")), "|", bin2hex(trim("hello", "a..c..x")), "|",
     bin2hex(trim("a/b", "a...c"));
$null = null;
$null--;
echo "|", $null === null ? "n" : "x";
--$null;
echo "|", $null === null ? "n" : "x";
$null++;
echo "|", $null;"#;
    for eval in [false, true] {
        let source = if eval {
            format!("<?php $source = $argc > 0 ? '{body}' : ''; eval($source);")
        } else {
            format!("<?php {body}")
        };
        assert_eq!(
            compile_and_run(&source),
            "xyz|xyz|abcxyz|xyz||b||63||64|2f|6162|6d78646e|||68656c6c6f||n|n|1",
            "eval={eval}"
        );
    }
}

/// Verifies `html_entity_decode()` applies the runtime quote policy, including a dynamic flag
/// value, while decoding the common entities in every policy.
#[test]
fn test_html_entity_decode_quote_flags() {
    let out = compile_and_run(
        r#"<?php
echo html_entity_decode("&quot;x&quot;", ENT_NOQUOTES), "\n";
echo html_entity_decode("&quot;x&quot;", ENT_COMPAT), "\n";
echo html_entity_decode("&#039;x&#039;", ENT_COMPAT), "\n";
echo html_entity_decode("&#039;x&#039;", ENT_QUOTES), "\n";
echo html_entity_decode("&lt;&amp;&gt;", ENT_NOQUOTES), "\n";
$flags = ENT_NOQUOTES;
echo html_entity_decode("&quot;y&quot;", $flags), "\n";
"#,
    );
    assert_eq!(
        out,
        "&quot;x&quot;\n\"x\"\n&#039;x&#039;\n'x'\n<&>\n&quot;y&quot;\n"
    );
}

/// Verifies a dynamic HTML5/XML/XHTML doctype flag fails closed at runtime instead of
/// silently decoding through the HTML 4.01 table.
#[test]
fn test_html_entity_decode_dynamic_doctype_fails_closed() {
    let out = compile_and_run(
        r#"<?php
function decode_flags($flags) { return html_entity_decode("&lt;", $flags); }
var_dump(decode_flags(ENT_QUOTES));
try {
    var_dump(decode_flags(ENT_HTML5));
} catch (Error $e) {
    echo $e->getMessage(), "\n";
}
"#,
    );
    assert_eq!(
        out,
        "string(1) \"<\"\nhtml_entity_decode() currently supports only the HTML 4.01 doctype flags (ENT_HTML401); HTML5/XML/XHTML entity tables are not implemented\n"
    );
}
