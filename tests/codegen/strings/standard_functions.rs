//! Purpose:
//! End-to-end tests for the ext/standard string functions implemented in the native runtime:
//! the byte-string and text helpers, the php-src ports (`metaphone`, `hebrev`, uuencoding),
//! `strcoll`, `http_build_query`, `unpack` and `get_html_translation_table`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_data standard_functions` through Rust's test harness.
//!
//! Key details:
//! - Expected output was taken from the PHP 8.5.10 reference binary, including the raw
//!   byte difference `substr_compare()` returns for differing operands.

use super::*;

/// Verifies `strrchr`, `strspn`, `strcspn`, `substr_compare`, `soundex`, `levenshtein`,
/// `utf8_encode`, `utf8_decode` and a seeded `str_shuffle`, including PHP's `ValueError`
/// messages and the PHP 8.2 deprecation of the two UTF-8 functions.
#[test]
fn test_standard_byte_string_functions() {
    let output = compile_and_run_capture(
        r#"<?php
var_dump(strrchr("a/b/c", "/"), strrchr("a/b/c", "/", true), strrchr("abc", "x"), strrchr("hello world", "or"));
var_dump(strspn("42 is the answer", "1234567890"), strspn("foo", "o", 1, 2), strspn("foo", "o", -2), strspn("foo", "of", 0, -1), strspn("aaab", "a", 0, null));
var_dump(strcspn("abcd", "cd"), strcspn("hello", "l", 1, 2), strcspn("hello", "l", -3), strcspn("abc", "x", -1, -1));
var_dump(substr_compare("abcde", "bc", 1, 2), substr_compare("abc", "xyz", 0, 1), substr_compare("abcde", "BC", 1, 2, true), substr_compare("abcde", "bc", 1, 3), substr_compare("abcde", "E", 4, null, true));
try { substr_compare("abcde", "abc", 6); } catch (\ValueError $e) { echo $e->getMessage(), "\n"; }
try { substr_compare("abcde", "abc", 0, -1); } catch (\ValueError $e) { echo $e->getMessage(), "\n"; }
var_dump(soundex("Robert"), soundex("Tymczak"), soundex("Pfister"), soundex(""), soundex("o'Brien-Smith"), soundex("Lloyd"));
var_dump(levenshtein("kitten", "sitting"), levenshtein("", "abc"), levenshtein("kitten", "sitting", 2, 3, 5), levenshtein("carrrot", "carrot", 4, 5, 6));
var_dump(bin2hex(utf8_encode("caf\xE9 \xFF\x80")), bin2hex(utf8_decode("caf\xC3\xA9 \xE2\x82\xAC x")), bin2hex(utf8_decode("\xF0\x9F\x98\x80!\xC3\x28\xE2\x82")));
mt_srand(3); var_dump(str_shuffle("abcdefghij"), str_shuffle(""), str_shuffle("x"));
"#,
    );
    assert!(output.success, "stderr: {}", output.stderr);
    assert_eq!(
        output.stdout,
        "string(2) \"/c\"\n\
         string(3) \"a/b\"\n\
         bool(false)\n\
         string(4) \"orld\"\n\
         int(2)\n\
         int(2)\n\
         int(2)\n\
         int(2)\n\
         int(3)\n\
         int(2)\n\
         int(1)\n\
         int(0)\n\
         int(0)\n\
         int(0)\n\
         int(-23)\n\
         int(0)\n\
         int(1)\n\
         int(0)\n\
         substr_compare(): Argument #3 ($offset) must be contained in argument #1 ($haystack)\n\
         substr_compare(): Argument #4 ($length) must be greater than or equal to 0\n\
         string(4) \"R163\"\n\
         string(4) \"T522\"\n\
         string(4) \"P236\"\n\
         string(4) \"0000\"\n\
         string(4) \"O165\"\n\
         string(4) \"L300\"\n\
         int(3)\n\
         int(3)\n\
         int(8)\n\
         int(6)\n\
         string(20) \"636166c3a920c3bfc280\"\n\
         string(16) \"636166e9203f2078\"\n\
         string(10) \"3f213f283f\"\n\
         string(10) \"dhciajebfg\"\n\
         string(0) \"\"\n\
         string(1) \"x\"\n\
         "
    );
    for name in ["utf8_encode", "utf8_decode"] {
        let notice = format!(
            "Function {name}() is deprecated since 8.2, visit the php.net documentation for various alternatives"
        );
        assert!(output.stderr.contains(&notice), "stderr: {}", output.stderr);
    }
}

/// Verifies `strnatcmp`, `strnatcasecmp`, `version_compare`, `str_increment`,
/// `str_decrement`, `stripcslashes`, `quoted_printable_decode`, `htmlspecialchars_decode`,
/// `similar_text` and the stateful `strtok`, including its warning once the string is used up.
#[test]
fn test_standard_text_functions() {
    let output = compile_and_run_capture(
        r#"<?php
var_dump(strnatcmp("img12.png", "img10.png"), strnatcmp("img2", "img10"), strnatcasecmp("IMG2", "img10"), strnatcmp("1.010", "1.001"), strnatcmp("0001", "1"), strnatcmp("a  b", "a b"), strnatcmp("", "a"), strnatcasecmp("Abc", "aBC"), strnatcmp("x 12", "x 9"));
var_dump(version_compare("5.2", "5.10"), version_compare("1.0.0", "1.0.0-rc1", ">"), version_compare("1.0pl1", "1.0", "ge"), version_compare("8.5.10", "8.6.0-dev", "<>"), version_compare("1.0-beta2", "1.0-alpha9"), version_compare("1", "1.0", "=="), version_compare("", ""), version_compare("1.0", ""), version_compare("99999999999999999999", "9223372036854775807"));
try { version_compare("1.0", "1.0", "foo"); } catch (\ValueError $e) { echo $e->getMessage(), "\n"; }
var_dump(str_increment("a"), str_increment("Az"), str_increment("zz"), str_increment("a9"), str_increment("Zz9"), str_increment("99"));
var_dump(str_decrement("b"), str_decrement("Ba"), str_decrement("10"), str_decrement("aa"), str_decrement("A0"), str_decrement("100"));
foreach (["", "a-b", "0", "a", "A"] as $bad) { try { echo str_decrement($bad), "\n"; } catch (\ValueError $e) { echo $e->getMessage(), "\n"; } }
foreach (["", "a b"] as $bad) { try { echo str_increment($bad), "\n"; } catch (\ValueError $e) { echo $e->getMessage(), "\n"; } }
var_dump(bin2hex(stripcslashes('a\\n\\t\\x41\\101\\\\ \\q\\x\\777\\x4g\\18 end\\')));
var_dump(bin2hex(quoted_printable_decode("caf=C3=A9 =\r\nsoft =\nbreak =  \t\n x=3D=3d=ZZ=4")), quoted_printable_decode("a=\0b"));
var_dump(htmlspecialchars_decode("&amp;lt; &quot;x&quot; &#039;y&#39; &apos; &#x27; &lt;b&gt; &amp"), htmlspecialchars_decode("&quot;&#039;&apos;", ENT_NOQUOTES), htmlspecialchars_decode("&quot;&#039;&apos;", ENT_COMPAT), htmlspecialchars_decode("&quot;&#039;&apos;", ENT_QUOTES | ENT_HTML5), htmlspecialchars_decode("&#34;&#0034;&#x22;&#60;&#62;&#38;&#65;&lt"));
var_dump(similar_text("World", "Word"), similar_text("Hello", "World", $p), $p, similar_text("", "", $q), $q, similar_text("PHP IS GREAT", "WITH MYSQL", $r), $r);
var_dump(strtok("a,b;;c", ",;"), strtok(",;"), strtok(",;"), strtok(",;"), strtok("/a/b", "/"), strtok("b"), strtok("/"), strtok(",,,", ","));
$tok = strtok("This is\tan example\nstring", " \n\t"); $words = [];
while ($tok !== false) { $words[] = $tok; $tok = strtok(" \n\t"); }
echo implode("|", $words), "\n";
"#,
    );
    assert!(output.success, "stderr: {}", output.stderr);
    assert_eq!(
        output.stdout,
        "int(1)\n\
         int(-1)\n\
         int(-1)\n\
         int(1)\n\
         int(0)\n\
         int(0)\n\
         int(-1)\n\
         int(0)\n\
         int(1)\n\
         int(-1)\n\
         bool(true)\n\
         bool(true)\n\
         bool(true)\n\
         int(1)\n\
         bool(false)\n\
         int(0)\n\
         int(1)\n\
         int(0)\n\
         version_compare(): Argument #3 ($operator) must be a valid comparison operator\n\
         string(1) \"b\"\n\
         string(2) \"Ba\"\n\
         string(3) \"aaa\"\n\
         string(2) \"b0\"\n\
         string(4) \"AAa0\"\n\
         string(3) \"100\"\n\
         string(1) \"a\"\n\
         string(2) \"Az\"\n\
         string(1) \"9\"\n\
         string(1) \"z\"\n\
         string(1) \"9\"\n\
         string(2) \"99\"\n\
         str_decrement(): Argument #1 ($string) must not be empty\n\
         str_decrement(): Argument #1 ($string) must be composed only of alphanumeric ASCII characters\n\
         str_decrement(): Argument #1 ($string) \"0\" is out of decrement range\n\
         str_decrement(): Argument #1 ($string) \"a\" is out of decrement range\n\
         str_decrement(): Argument #1 ($string) \"A\" is out of decrement range\n\
         str_increment(): Argument #1 ($string) must not be empty\n\
         str_increment(): Argument #1 ($string) must be composed only of alphanumeric ASCII characters\n\
         string(38) \"610a0941415c207178ff0467013820656e645c\"\n\
         string(52) \"636166c3a920736f667420627265616b2020783d3d3d5a5a3d34\"\n\
         string(1) \"a\"\n\
         string(30) \"&lt; \"x\" 'y' &apos; ' <b> &amp\"\n\
         string(18) \"&quot;&#039;&apos;\"\n\
         string(13) \"\"&#039;&apos;\"\n\
         string(3) \"\"''\"\n\
         string(14) \"\"\"\"<>&&#65;&lt\"\n\
         int(4)\n\
         int(1)\n\
         float(20)\n\
         int(0)\n\
         float(0)\n\
         int(3)\n\
         float(27.272727272727273)\n\
         string(1) \"a\"\n\
         string(1) \"b\"\n\
         string(1) \"c\"\n\
         bool(false)\n\
         string(1) \"a\"\n\
         bool(false)\n\
         bool(false)\n\
         bool(false)\n\
         This|is|an|example|string\n\
         "
    );
    assert_eq!(
        output
            .stderr
            .matches("strtok(): Both arguments must be provided when starting tokenization")
            .count(),
        1,
        "stderr: {}",
        output.stderr
    );
}

/// Verifies a previous token survives subject replacement and shutdown retires the last subject.
#[test]
fn test_strtok_releases_its_held_string_at_exit() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
$first = strtok("alpha beta gamma", " ");
$second = strtok(" ");
echo strtok("delta epsilon", " "), "|", $first, "|", $second, "|", strtok(" "), "\n";
"#,
    );
    assert!(output.success, "stderr: {}", output.stderr);
    assert_eq!(output.stdout, "delta|alpha|beta|epsilon\n");
    assert!(
        output.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "stderr: {}",
        output.stderr
    );
}

/// Verifies the functions as callable strings and sort comparators, with case-insensitive
/// and fully qualified names, and that a namespaced user function of the same name does
/// not hide the global one. `eval()` is covered by `eval_runtime_bridge`, in the eval test
/// binary: a fragment that calls one of these links the interpreter.
#[test]
fn test_standard_string_call_forms() {
    let out = compile_and_run(
        r#"<?php
namespace Demo;
function strrchr(string $haystack, string $needle): string { return "user"; }
echo strrchr("a/b", "/"), "|", \strrchr("a/b", "/"), "|", StrNatCmp("a2", "a10"), "|";
echo \call_user_func('version_compare', "1.2", "1.10", "<") ? "older" : "newer", "|";
echo \implode(",", \array_map('soundex', ["Robert", "Rupert"])), "|";
$names = ["img12.png", "img10.png", "IMG2.png", "img1.png"];
\usort($names, 'strnatcasecmp');
echo \implode(",", $names), "|";
echo \levenshtein("flaw", "lawn") . \str_increment("Az"), "|";
var_dump(\function_exists('strtok'), \function_exists('similar_text'));
"#,
    );
    assert_eq!(
        out,
        "user|/b|-1|older|R163,R163|img1.png,IMG2.png,img10.png,img12.png|2Ba|bool(true)\n\
         bool(true)\n\
         "
    );
}

/// Verifies the ports of php-src `metaphone()`, `hebrev()`, `convert_uuencode()` and
/// `convert_uudecode()`, including the warning for a malformed uuencoded string.
#[test]
fn test_standard_phonetic_and_uu_functions() {
    let output = compile_and_run_capture(
        r##"<?php
echo metaphone("Thompson"), "|", metaphone("Knight"), "|", metaphone("school"), "|", metaphone("laugh"), "|", metaphone("PHP is great", 4), "|", metaphone("xylophone"), "|", metaphone(" 12 "), "\n";
try { metaphone("abc", -1); } catch (\ValueError $e) { echo $e->getMessage(), "\n"; }
echo bin2hex(hebrev("\xE0\xE1\xE2 abc (\xE3\xE4) 12/3")), "|", bin2hex(hebrev("\xE0\xE1 \xE2\xE3 \xE4\xE5 \xE6\xE7", 5)), "|", hebrev(""), "|", hebrev("plain text"), "\n";
$data = "The quick brown fox jumps over the lazy dog, twice: " . str_repeat("\x00\xFF\x10", 9);
$encoded = convert_uuencode($data);
echo strlen($encoded), "|", bin2hex(substr($encoded, 0, 12)), "|", convert_uudecode($encoded) === $data ? "roundtrip" : "broken", "\n";
var_dump(convert_uuencode(""), convert_uuencode("ab"), convert_uudecode("#86)C\n`\n"), convert_uudecode("M"));
"##,
    );
    assert!(output.success, "stderr: {}", output.stderr);
    assert_eq!(
        output.stdout,
        "0MPSN|NFT|SXL|LF|FPSK|SLFN|\n\
         metaphone(): Argument #2 ($max_phonemes) must be greater than or equal to 0\n\
         31322f332028e4e3292061626320e2e1e0|e3e220e1e00ae7e620e5e4||plain text\n\
         114|4d35264145282725553a362d|roundtrip\n\
         string(2) \"`\n\
         \"\n\
         string(8) \"\"86(`\n\
         `\n\
         \"\n\
         string(3) \"abc\"\n\
         bool(false)\n\
         "
    );
    assert_eq!(
        output
            .stderr
            .matches("convert_uudecode(): Argument #1 ($data) is not a valid uuencoded string")
            .count(),
        1,
        "stderr: {}",
        output.stderr
    );
}

/// Verifies `strcoll()`, which calls libc's function: sign of the result, the
/// stop at a NUL byte, named arguments, and use as a sort comparator and callable string.
#[test]
fn test_standard_strcoll_calls_libc() {
    let out = compile_and_run(
        r#"<?php
var_dump(strcoll("a", "b") <=> 0, strcoll("b", "a") <=> 0, strcoll("abc", "abc"), strcoll("a\0b", "a\0c"), strcoll("", "a") <=> 0, strcoll(string2: "a", string1: "b") <=> 0);
$names = ["b", "a", "C"];
usort($names, 'strcoll');
echo implode(",", $names), "\n";
var_dump(call_user_func('strcoll', "x", "x"), function_exists('strcoll'));
"#,
    );
    assert_eq!(
        out,
        "int(-1)\nint(1)\nint(0)\nint(0)\nint(-1)\nint(1)\nC,a,b\nint(0)\nbool(true)\n"
    );
}

/// Verifies `http_build_query()` over nested arrays and objects, both encodings, a numeric
/// prefix, a custom separator, skipped nulls and PHP's `TypeError` for a scalar.
#[test]
fn test_standard_http_build_query() {
    let out = compile_and_run(
        r#"<?php
class P { public $a = 1; protected $b = 2; private $c = 3; public $d = ["x" => "y z"]; }
echo http_build_query(new P), "|", http_build_query(["o" => new P, "e" => []]), "|", http_build_query([1.5, "a" => [[1, 2], ["k" => null]]], "p"), "\n";
echo http_build_query(["a b" => "c&d", "list" => [1, 2, ["deep" => true]], "f" => 1.0e25, "n" => null, "" => ["x" => 0.5]], "", "&amp;", PHP_QUERY_RFC3986), "\n";
echo http_build_query(["q" => "caf\u{e9} + tea", 5 => false], "num_"), "|", http_build_query([]), "\n";
function query(mixed $data): string { return http_build_query($data); }
try { query("x"); } catch (\TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        "a=1&d%5Bx%5D=y+z|o%5Ba%5D=1&o%5Bd%5D%5Bx%5D=y+z|p0=1.5&a%5B0%5D%5B0%5D=1&a%5B0%5D%5B1%5D=2\na%20b=c%26d&amp;list%5B0%5D=1&amp;list%5B1%5D=2&amp;list%5B2%5D%5Bdeep%5D=1&amp;f=1.0E%2B25&amp;%5Bx%5D=0.5\nq=caf%C3%A9+%2B+tea&num_5=0|\nhttp_build_query(): Argument #1 ($data) must be of type array, string given\n"
    );
}

/// Verifies a throwing coercion handler retires the output buffer and nested query owners.
#[test]
fn test_http_build_query_releases_nested_owners_after_nan_warning() {
    let output = compile_and_run_with_heap_debug(
        r#"<?php
set_error_handler(function(int $level, string $message): bool {
    echo http_build_query(["inside" => "x y"]), "\n";
    throw new RuntimeException("query warning", $level);
});
try {
    $padding = str_repeat(" ", 4096);
    echo http_build_query(["padding" => $padding, "nested" => [["nan" => NAN]]]);
} catch (RuntimeException $error) {
    echo $error->getMessage(), "\n";
}
restore_error_handler();
echo http_build_query(["after" => "a b"]), "\n";
"#,
    );
    assert!(output.success, "stderr: {}", output.stderr);
    assert_eq!(output.stdout, "inside=x+y\nquery warning\nafter=a+b\n");
    assert!(
        output.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "stderr: {}",
        output.stderr
    );
}

/// Verifies `unpack()` for every format code family: named and numbered keys, string and hex
/// codes, signed and unsigned integers of each width and byte order, IEEE-754 floats including
/// negative zero, infinities, NaN and a subnormal, the position codes, the offset argument, and
/// the `false` and `ValueError` outcomes.
#[test]
fn test_standard_unpack() {
    let out = compile_and_run(
        r#"<?php

var_dump(unpack("Cfirst/nsize/a4tag/x/Ztext", "\x07\x01\x02abcd\x00hi\x00zz"));
var_dump(unpack("c2/s/Slen/v/i/l/Lu/N/V", "\xff\x7f\xfe\xff\x01\x80\x34\x12\xff\xff\xff\xff\x00\x00\x00\x80\xfe\xff\xff\xff\x12\x34\x56\x78\x78\x56\x34\x12"));
var_dump(unpack("q/Qb/J/P", "\xff\xff\xff\xff\xff\xff\xff\xff\x01\x00\x00\x00\x00\x00\x00\x80\x00\x00\x00\x00\x00\x00\x01\x02\x02\x01\x00\x00\x00\x00\x00\x00"));
var_dump(unpack("d/e/E/f/g/G", pack("d", 1.5) . pack("e", -0.1) . pack("E", 1.0e300) . pack("f", 0.25) . pack("g", -3.5) . pack("G", 65536.0)));
var_dump(unpack("dz/dinf/dnan/dden", "\0\0\0\0\0\0\0\x80" . "\0\0\0\0\0\0\xf0\x7f" . "\1\0\0\0\0\0\xf8\x7f" . "\1\0\0\0\0\0\0\0"));
var_dump(unpack("H*hex", "\x1f\xa0"), unpack("h3low/H3high", "\x1f\xa0\x1f\xa0"), unpack("A6trim/a*rest", "ab \t\0\nxy\0 "));
var_dump(unpack("C*", "abc"), unpack("C2x/X2/Cback/@1/Cat", "abcd"), unpack("N", "\0\0\1\0", 0), unpack("Ca/Cb", "xyz", 1));
var_dump(unpack("n", "a"), unpack("C99999999999", "a"), unpack("", "abc"), unpack("a/A/Z", "x y"));
try { unpack("y", "a"); } catch (\ValueError $e) { echo $e->getMessage(), "\n"; }
try { unpack("C", "a", 5); } catch (\ValueError $e) { echo $e->getMessage(), "\n"; }
$r = unpack("Cversion/nlength", "\x02\x00\x10");
if ($r !== false) { echo $r["version"] + $r["length"], " ", count($r), "\n"; }
"#,
    );
    assert_eq!(
        out,
        "array(4) {\n  [\"first\"]=>\n  int(7)\n  [\"size\"]=>\n  int(258)\n  [\"tag\"]=>\n  string(4) \"abcd\"\n  [\"text\"]=>\n  string(1) \"h\"\n}\narray(4) {\n  [1]=>\n  int(305419896)\n  [2]=>\n  int(127)\n  [\"len\"]=>\n  int(32769)\n  [\"u\"]=>\n  int(4294967294)\n}\narray(2) {\n  [1]=>\n  int(258)\n  [\"b\"]=>\n  int(-9223372036854775807)\n}\narray(1) {\n  [1]=>\n  float(65536)\n}\narray(4) {\n  [\"z\"]=>\n  float(-0)\n  [\"inf\"]=>\n  float(INF)\n  [\"nan\"]=>\n  float(NAN)\n  [\"den\"]=>\n  float(5.0E-324)\n}\narray(1) {\n  [\"hex\"]=>\n  string(4) \"1fa0\"\n}\narray(2) {\n  [\"low\"]=>\n  string(3) \"f10\"\n  [\"high\"]=>\n  string(3) \"1fa\"\n}\narray(2) {\n  [\"trim\"]=>\n  string(2) \"ab\"\n  [\"rest\"]=>\n  string(4) \"xy\0 \"\n}\narray(3) {\n  [1]=>\n  int(97)\n  [2]=>\n  int(98)\n  [3]=>\n  int(99)\n}\narray(4) {\n  [\"x1\"]=>\n  int(97)\n  [\"x2\"]=>\n  int(98)\n  [\"back\"]=>\n  int(97)\n  [\"at\"]=>\n  int(98)\n}\narray(1) {\n  [1]=>\n  int(256)\n}\narray(2) {\n  [\"a\"]=>\n  int(121)\n  [\"b\"]=>\n  int(122)\n}\nbool(false)\nbool(false)\narray(0) {\n}\narray(1) {\n  [1]=>\n  string(1) \"y\"\n}\nInvalid format type y\nunpack(): Argument #3 ($offset) must be contained in argument #2 ($data)\n18 2\n"
    );
}

/// Verifies `get_html_translation_table()` against PHP for both tables, the quote flags, the
/// four document types and every supported charset (by entry count and digest), and that the
/// result feeds `strtr()`.
#[test]
fn test_standard_get_html_translation_table() {
    let out = compile_and_run(
        r##"<?php

function digest(array $t): string { return count($t) . ":" . md5(implode("|", array_keys($t)) . "#" . implode("|", $t)); }
var_dump(get_html_translation_table());
var_dump(get_html_translation_table(HTML_SPECIALCHARS, ENT_NOQUOTES), get_html_translation_table(HTML_SPECIALCHARS, ENT_QUOTES | ENT_HTML5));
$t = get_html_translation_table(HTML_ENTITIES);
echo digest($t), " ", $t["é"], " ", $t["€"], " ", $t["'"], " ", isset($t["\t"]) ? "tab" : "no-tab", "\n";
$t = get_html_translation_table(HTML_ENTITIES, ENT_QUOTES | ENT_HTML5);
echo digest($t), " ", $t["\t"], " ", $t["'"], " ", $t["fj"], " ", $t["𝕫"], "\n";
foreach ([ENT_COMPAT, ENT_QUOTES | ENT_XML1, ENT_QUOTES | ENT_XHTML, ENT_NOQUOTES | ENT_HTML5] as $flags) { echo digest(get_html_translation_table(HTML_ENTITIES, $flags)), "\n"; }
foreach (["ISO-8859-1", "cp1252", "ISO-8859-15", "KOI8-R", "cp1251", "iso-8859-5", "cp866", "MacRoman", "BIG5", "", "windows-1252"] as $e) { echo $e, " ", digest(get_html_translation_table(HTML_ENTITIES, ENT_QUOTES, $e)), " ", digest(get_html_translation_table(HTML_ENTITIES, ENT_QUOTES | ENT_HTML5, $e)), "\n"; }
echo strtr("café & <b>", get_html_translation_table(HTML_ENTITIES)), "\n";
echo count(get_html_translation_table(HTML_ENTITIES, ENT_QUOTES, "bogus")), "\n";
"##,
    );
    assert_eq!(
        out,
        "array(5) {\n  [\"\"\"]=>\n  string(6) \"&quot;\"\n  [\"&\"]=>\n  string(5) \"&amp;\"\n  [\"'\"]=>\n  string(6) \"&#039;\"\n  [\"<\"]=>\n  string(4) \"&lt;\"\n  [\">\"]=>\n  string(4) \"&gt;\"\n}\narray(3) {\n  [\"&\"]=>\n  string(5) \"&amp;\"\n  [\"<\"]=>\n  string(4) \"&lt;\"\n  [\">\"]=>\n  string(4) \"&gt;\"\n}\narray(5) {\n  [\"\"\"]=>\n  string(6) \"&quot;\"\n  [\"&\"]=>\n  string(5) \"&amp;\"\n  [\"'\"]=>\n  string(6) \"&apos;\"\n  [\"<\"]=>\n  string(4) \"&lt;\"\n  [\">\"]=>\n  string(4) \"&gt;\"\n}\n253:2743c4518575771387c524256ff8f71e &eacute; &euro; &#039; no-tab\n1511:f19299d9b7b7643ff0bcc19f5b387a85 &Tab; &apos; &fjlig; &zopf;\n252:fdab09c1c5089c64e124774c34434173\n5:ac4fcfbc02d7c5e0bcf95679908b3e69\n253:2743c4518575771387c524256ff8f71e\n1509:4e0dd7adab35a98fd1fe47bfc2293203\nISO-8859-1 101:64dcb14d5d6b22ac4be06939fbbb43c2 132:48a63c6ada7201e3cc2816ca9a9f307c\ncp1252 126:5bf56c6ed2383c9a94ac33eb372fbb23 156:88bca92ae8b7edbe644426ad6acf4253\nISO-8859-15 99:a768f3b9a2a831e51050e3d2680ed668 129:2c740e968a84c96c158777bbdd13da64\nKOI8-R 15:ea87e3d987664a1f8a5e246fab702cc8 155:059bbd5b49363739783a6fca1118d742\ncp1251 37:f227df82877804fbacc59f862880181b 158:ebaafe7c6ef273aac606c3b32fd72a6f\niso-8859-5 8:d116f3f3093eeba57beb8934bdf5eded 129:d3dbac201b990f9a6a0be8f3e999de8c\ncp866 10:603ea0643564e6afa05a0954aeb433d5 157:e18939c43d901cceab10da438a0368cb\nMacRoman 122:3060ba6c396fbf2c6dcbc9f65ce3f29d 157:d8361d05184d6caded47c1ae1685ae05\nBIG5 5:e90fb058f75ada8236dd418135c0d8fc 5:ac4fcfbc02d7c5e0bcf95679908b3e69\n 253:2743c4518575771387c524256ff8f71e 1511:f19299d9b7b7643ff0bcc19f5b387a85\nwindows-1252 126:5bf56c6ed2383c9a94ac33eb372fbb23 156:88bca92ae8b7edbe644426ad6acf4253\ncaf&eacute; &amp; &lt;b&gt;\n253\n"
    );
}

/// Verifies `doubleval()`, `metaphone()` and `strcoll()` raise PHP 8.6's deprecation in
/// compiled code and inside `eval()`, and stay silent under the default PHP 8.5 profile.
#[test]
fn test_standard_functions_deprecated_since_php86() {
    let source = r#"<?php
set_error_handler(function (int $no, string $message): bool { echo "[", $message, "]"; return true; });
var_dump(doubleval("1.5"), metaphone("Knight"), strcoll("a", "b") < 0);
$code = 'return [doubleval("2.5"), metaphone("Thumb"), strcoll("b", "a") > 0];';
var_dump(eval($code));
"#;
    let notices = "[Function doubleval() is deprecated since 8.6, use floatval() instead]\
                   [Function metaphone() is deprecated since 8.6, use a userland phonetic matching library instead]\
                   [Function strcoll() is deprecated since 8.6, use Collator::compare() instead]";
    let direct = "float(1.5)\nstring(3) \"NFT\"\nbool(true)\n";
    let evaluated = "array(3) {\n  [0]=>\n  float(2.5)\n  [1]=>\n  string(2) \"0M\"\n  [2]=>\n  bool(true)\n}\n";
    assert_eq!(
        compile_and_run_with_php_version(source, elephc::php_version::PhpVersion::Php86),
        format!("{notices}{direct}{notices}{evaluated}")
    );
    assert_eq!(
        compile_and_run_with_php_version(source, elephc::php_version::PhpVersion::Php85),
        format!("{direct}{evaluated}")
    );
}

/// Verifies a deprecated builtin reports once per call when it runs through a callable: a
/// first-class callable, a string callable chosen at run time, a callable passed to a user
/// function and an `array_map()` callback, under PHP 8.5 (`utf8_encode`, `utf8_decode`)
/// and PHP 8.6 (`metaphone`), matching PHP 8.5.10 and 8.6.0.
#[test]
fn test_deprecated_builtins_report_through_callables() {
    let source = r#"<?php
set_error_handler(function (int $no, string $message): bool { echo "[", $message, "]\n"; return true; });
function run(callable $c, string $s): string { return $c($s); }
$f = utf8_encode(...);
echo bin2hex($f("\xE9")), "\n";
$name = $argc > 0 ? "utf8_decode" : "utf8_encode";
echo bin2hex($name("\xC3\xA9")), "\n";
echo bin2hex(run("utf8_encode", "\xE9")), "\n";
echo bin2hex(implode(",", array_map("utf8_encode", ["\xE9", "\xE8"]))), "\n";
$m = metaphone(...);
echo $m("Thumb"), "|", run("metaphone", "Knight"), "\n";
"#;
    let encode = "[Function utf8_encode() is deprecated since 8.2, visit the php.net documentation for various alternatives]\n";
    let decode = "[Function utf8_decode() is deprecated since 8.2, visit the php.net documentation for various alternatives]\n";
    let utf8 = format!("{encode}c3a9\n{decode}e9\n{encode}c3a9\n{encode}{encode}c3a92cc3a8\n");
    let metaphone = "[Function metaphone() is deprecated since 8.6, use a userland phonetic matching library instead]\n";
    assert_eq!(
        compile_and_run_with_php_version(source, elephc::php_version::PhpVersion::Php85),
        format!("{utf8}0M|NFT\n")
    );
    assert_eq!(
        compile_and_run_with_php_version(source, elephc::php_version::PhpVersion::Php86),
        format!("{utf8}{metaphone}0M|{metaphone}NFT\n")
    );
}
