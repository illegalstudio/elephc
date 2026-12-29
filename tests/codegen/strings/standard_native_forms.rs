//! Purpose:
//! End-to-end tests for the call forms and edge cases of the ext/standard functions that are
//! native runtime routines: comparator and sort callbacks, dynamic calls, `mixed` and
//! nullable arguments, warnings and thrown errors.
//!
//! Called from:
//! - `cargo test --test codegen_tests_data standard_native_forms` through Rust's test harness.
//!
//! Key details:
//! - Expected output was taken from the PHP 8.5.10 reference binary.
//! - The harness keeps warnings on stderr, so they are asserted there by message.

use super::*;

/// Verifies the natural-order length tiebreak, `substr_compare()` offsets and case folding,
/// the numeric references `htmlspecialchars_decode()` accepts under each quote flag, and
/// `version_compare()` with a trailing dot, special forms, numbers past 64 bits, every
/// operator spelling, a run-time null operator and the `ValueError` for an unknown one.
#[test]
fn test_standard_comparison_and_decoding_edges() {
    let output = compile_and_run_capture(
        r##"<?php
var_dump(strnatcmp("img12", "img10"), strnatcmp("a01", "a1"), strnatcmp("a1", "a01"), strnatcasecmp("A1", "a01"), strnatcmp("abc", "abcd"), strnatcmp("1.5", "1.10"), strnatcmp("x 9", "x  10"));
var_dump(substr_compare("Hello", "hello", 0, 5, true), substr_compare("abcde", "de", -2), substr_compare("abcde", "bcg", 1, 2), substr_compare("abc", "abcd", 0), substr_compare("abcde", "", 5));
var_dump(htmlspecialchars_decode("&#39; &#039; &#x27; &#X27; &#0x27; &#x0x27; &#34; &#x22;"), htmlspecialchars_decode("&#39; &quot; &apos;", ENT_NOQUOTES), htmlspecialchars_decode("&apos; &#039;", ENT_QUOTES | ENT_HTML5), htmlspecialchars_decode("&lt;a&gt; &amp;amp; &amp;lt;"));
var_dump(version_compare("1.0.", "1.0"), version_compare("1.0-rc1", "1.0rc1"), version_compare("5.2", "5.10"), version_compare("1.0-dev", "1.0-alpha"), version_compare("1.0pl1", "1.0"), version_compare("1.0#", "1.0"));
var_dump(version_compare("99999999999999999999999", "99999999999999999999998"), version_compare("1", "1.0.0"), version_compare("", ""), version_compare("1.0", "1.0", "eq"), version_compare("1", "2", "<>"), version_compare("2", "1", "le"));
function cmp(?string $operator) { return version_compare("1.2", "1.10", $operator); }
var_dump(cmp(null), cmp("<"), cmp("ne"), cmp(">="));
try { cmp("near"); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
"##,
    );
    assert!(output.success, "stderr: {}", output.stderr);
    assert_eq!(output.stdout, "int(1)\nint(-1)\nint(1)\nint(1)\nint(-1)\nint(-1)\nint(-1)\nint(0)\nint(0)\nint(0)\nint(-1)\nint(0)\nstring(21) \"' ' ' ' &#0x27; ' \" \"\"\nstring(19) \"&#39; &quot; &apos;\"\nstring(3) \"' '\"\nstring(14) \"<a> &amp; &lt;\"\nint(0)\nint(0)\nint(-1)\nint(-1)\nint(1)\nint(0)\nint(0)\nint(-1)\nint(0)\nbool(true)\nbool(true)\nbool(false)\nint(-1)\nbool(true)\nbool(true)\nbool(false)\nversion_compare(): Argument #3 ($operator) must be a valid comparison operator\n");
}

/// Verifies `similar_text()` with its by-reference percentage in every numeric consumer,
/// the `strtok()` state across calls and across a nullable argument, `number_format()` on a
/// `mixed` argument, and further `metaphone()` and `hebrev()` cases.
#[test]
fn test_standard_text_metrics_and_tokenizer_state() {
    let output = compile_and_run_capture(
        r##"<?php
$percent = 0.0;
echo similar_text("World", "Word", $percent), "|", number_format($percent, 4), "|", number_format($percent), "\n";
echo similar_text("", "", $percent), "|", $percent, "|", similar_text("abc", "xyz", $percent), "|", $percent, "\n";
function ratio(mixed $left, mixed $right): string { $p = 0; $n = similar_text($left, $right, $p); return $n . ":" . round($p, 3); }
echo ratio("PHP IS GREAT", "WITH MYSQL"), "|", ratio(12345, 23456), "|", ratio("aaaa", "aa"), "\n";
$first = strtok("a,b;;c", ",;");
$rest = [];
while ($first !== false) { $rest[] = $first; $first = strtok(",;"); }
echo implode("/", $rest), "|";
var_dump(strtok("/path/to", "/"), strtok("/"), strtok("/"), strtok(""), strtok("x"));
function token(?string $delimiters) { return $delimiters === null ? strtok(" one two", " ") : strtok($delimiters); }
var_dump(token(null), token(" "), token(" "));
function fmt(mixed $value): string { return number_format($value, 2) . "/" . number_format($value); }
echo fmt(1234.567), "|", fmt("9876.25"), "|", fmt(-1234.5678), "|", fmt(7), "\n";
echo metaphone("Wright"), "|", metaphone("Xavier"), "|", metaphone("Gnome"), "|", metaphone("Which"), "|", metaphone("Schmidt"), "|", metaphone("Bough", 2), "|", metaphone("") === "" ? "empty" : "text", "\n";
echo bin2hex(hebrev("\xF9\xEC\xE5\xED world 2026!")), "|", bin2hex(hebrev("a\nb \xE0\xE1", 3)), "\n";
"##,
    );
    assert!(output.success, "stderr: {}", output.stderr);
    assert_eq!(output.stdout, "4|88.8889|89\n0|0|0|0\n3:27.273|4:80|2:66.667\na/b/c|string(4) \"path\"\nstring(2) \"to\"\nbool(false)\nbool(false)\nbool(false)\nstring(3) \"one\"\nstring(3) \"two\"\nbool(false)\n1,234.57/1,235|9,876.25/9,876|-1,234.57/-1,235|7.00/7\nRFT|SFR|NM|WX|SXMTT|B|empty\n21776f726c64203230323620ede5ecf9|610a620ae1e0\n");
}

/// Verifies `number_format()` separator arguments in every form PHP accepts them: `null`
/// selects the parameter default (never the empty string), an empty string suppresses that
/// separator, scalars coerce weakly, and multi-byte separator strings are copied whole —
/// for literals, `mixed` variables, and `?string` parameters alike (#3146).
#[test]
fn test_number_format_nullable_and_multi_byte_separators() {
    let output = compile_and_run_capture(
        r##"<?php
echo number_format(1234567.891, 2, null, null), "\n";
echo number_format(1234567.891, 2, null), "\n";
echo number_format(1234567.891, 2, ",", null), "\n";
echo number_format(1234567.891, 2, null, "_"), "\n";
echo number_format(1234567.891, 2, "", ","), "\n";
echo number_format(1234567.891, 2, ",", ""), "\n";
echo number_format(1234567.891, 2, "ab", "cde"), "\n";
echo number_format(1234567.891, 2, 5, 7), "\n";
echo number_format(1234567.891, 2, true, false), "\n";
$d = null;
echo number_format(1234567.891, 2, $d, $d), "\n";
$s = ",";
echo number_format(1234567.891, 2, $s, "_"), "\n";
function f(mixed $x): void { echo number_format(1234567.891, 2, $x, $x), "\n"; }
f(null); f(","); f(5); f(true); f(""); f(1.5);
function g(?string $x): void { echo number_format(5555.5, 1, $x, $x), "\n"; }
g(null); g("Q"); g("");
echo number_format(-1234567.891, 2, null, " "), "\n";
"##,
    );
    assert!(output.success, "stderr: {}", output.stderr);
    assert_eq!(output.stdout, "1,234,567.89\n1,234,567.89\n1,234,567,89\n1_234_567.89\n1,234,56789\n1234567,89\n1cde234cde567ab89\n172347567589\n1234567189\n1,234,567.89\n1_234_567,89\n1,234,567.89\n1,234,567,89\n152345567589\n112341567189\n123456789\n11.52341.55671.589\n5,555.5\n5Q555Q5\n55555\n-1 234 567.89\n");
}

/// Verifies every storage form a `number_format()` separator reaches the backend in: nullable
/// int, float, bool and string parameters, `mixed` cells, array elements, named and spread
/// arguments, and callable forms, with separators long enough to outgrow the raw digits (#3146).
#[test]
fn test_number_format_separator_storage_forms() {
    let output = compile_and_run_capture(
        r##"<?php
function i(?int $x, ?int $y): void { echo number_format(1234567.891, 2, $x, $y), "\n"; }
i(null, null); i(5, null); i(null, 123); i(-5, 0);
function fb(?float $x, ?bool $y): void { echo number_format(1234567.891, 2, $x, $y), "\n"; }
fb(null, null); fb(1.5, true); fb(null, false);
function s(?string $x, ?string $y): void { echo number_format(-1234567.891, 3, $x, $y), "\n"; }
s("", null); s(null, ""); s("€", "’"); s(str_repeat("é", 3), str_repeat("ü", 2));
function m(mixed $x, mixed $y): void { echo number_format(1234567.891, 2, $x, $y), "\n"; }
m("", ""); m("€", "::"); m(1.5, 2.25); m(null, "abcdefghijklmnop"); m("abcdefghijklmnop", null);
echo number_format(1234567.5, 0, "€", "’"), "|", number_format(-1234567.5, -3, null, "’"), "\n";
echo number_format(999, 2, "ab", "cd"), "|", number_format(0, 2, "", ""), "\n";
echo strlen(number_format(1e300, 2, "€€", "’’")), "\n";
echo number_format(num: 1234.5, thousands_separator: "xx", decimals: 1), "\n";
echo number_format(num: 1234.5, decimals: 1, decimal_separator: null, thousands_separator: null), "\n";
echo number_format(1234567.891, 2, ...[null, "€"]), "\n";
$f = number_format(...);
echo $f(1234567.891, 2, null, "€"), "|", $f(1234567.891, 2, "€", null), "\n";
echo call_user_func('number_format', 1234567.891, 2, null, "’"), "\n";
$a = ["a" => null, "b" => "__", "c" => 3];
echo number_format(1234567.891, 2, $a["a"], $a["b"]), "|", number_format(1234567.891, 2, $a["c"], $a["a"]), "\n";
"##,
    );
    assert!(output.success, "stderr: {}", output.stderr);
    assert_eq!(output.stdout, "1,234,567.89\n1,234,567589\n1123234123567.89\n102340567-589\n1,234,567.89\n1123415671.589\n1234567.89\n-1,234,567891\n-1234567.891\n-1’234’567€891\n-1üü234üü567ééé891\n123456789\n1::234::567€89\n12.252342.255671.589\n1abcdefghijklmnop234abcdefghijklmnop567.89\n1,234,567abcdefghijklmnop89\n1’234’568|-1’235’000\n999ab00|000\n909\n1xx234.5\n1,234.5\n1€234€567.89\n1€234€567.89|1,234,567€89\n1’234’567.89\n1__234__567.89|1,234,567389\n");
}

/// Verifies a `mixed` separator holding a `Stringable` is rendered through `__toString()`, and
/// that the strings the conversion allocates are freed for every payload kind (#3146).
#[test]
fn test_number_format_mixed_separator_conversion_does_not_leak() {
    let output = compile_and_run_with_heap_debug(
        r##"<?php
class Sep {
    public function __construct(private string $s) {}
    public function __toString(): string { return "<" . $this->s . ">"; }
}
function show(mixed $x, mixed $y): string { return number_format(1234567.891, 2, $x, $y); }
for ($i = 0; $i < 3; $i++) {
    echo show(new Sep("d" . $i), new Sep("t")), "|", show(new Sep("d"), null), "|", show(null, new Sep("t")), "\n";
    echo show("d" . $i, "t" . $i), "|", show($i, 1.5), "|", show(true, "€"), "|", show(null, null), "\n";
}
"##,
    );
    assert!(output.success, "stderr: {}", output.stderr);
    assert_eq!(output.stdout, "1<t>234<t>567<d0>89|1,234,567<d>89|1<t>234<t>567.89\n1t0234t0567d089|11.52341.5567089|1€234€567189|1,234,567.89\n1<t>234<t>567<d1>89|1,234,567<d>89|1<t>234<t>567.89\n1t1234t1567d189|11.52341.5567189|1€234€567189|1,234,567.89\n1<t>234<t>567<d2>89|1,234,567<d>89|1<t>234<t>567.89\n1t2234t2567d289|11.52341.5567289|1€234€567189|1,234,567.89\n");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Verifies the ported functions as callbacks: builtin names, `Class::method` strings,
/// callable arrays, first-class callables and a `callable` parameter as keyed set
/// comparators, builtin names (one with an optional third parameter) as sort comparators,
/// and callable strings, first-class callables and `call_user_func` forms of the functions.
#[test]
fn test_standard_functions_as_callbacks() {
    let output = compile_and_run_capture(
        r##"<?php
class Order {
    public static function byKey($x, $y): int { return strcmp((string) $x, (string) $y); }
    public function byValue($x, $y): int { return $x <=> $y; }
}
function keep(array $left, array $right, callable $compare): array { return array_intersect_ukey($left, $right, $compare); }
$left = ["b" => 2, "a" => 1, "C" => 3, 10 => "x"];
$right = ["a" => 9, "c" => 3, "10" => "x"];
echo json_encode(array_diff_ukey($left, $right, 'strcasecmp')), "|", json_encode(array_intersect_ukey($left, $right, 'Order::byKey')), "|", json_encode(array_udiff_assoc($left, $right, [new Order, 'byValue'])), "\n";
echo json_encode(array_uintersect_uassoc($left, $right, (new Order)->byValue(...), Order::byKey(...))), "|", json_encode(array_udiff_uassoc($left, $right, fn($x, $y) => $x <=> $y, 'strcmp')), "|", json_encode(keep($left, $right, 'strcasecmp')), "\n";
echo json_encode(array_diff_uassoc($left, $right, 'strcmp')), "|", json_encode(array_intersect_uassoc($left, $right, 'strcasecmp')), "|", json_encode(array_uintersect_assoc($left, $right, 'strcmp')), "\n";
$names = ["v1.10", "V1.2", "v1.9"];
usort($names, 'strnatcasecmp'); echo implode(",", $names), "|";
usort($names, 'version_compare'); echo implode(",", $names), "|";
usort($names, strcoll(...)); echo implode(",", $names), "\n";
$distance = 'levenshtein'; $split = 'strtok'; $rate = similar_text(...);
echo $distance("flaw", "lawn"), "|", $split("k=v", "="), "|", $rate("Hello", "World"), "|", call_user_func('soundex', "Robert"), "|", call_user_func_array('str_increment', ["Zz"]), "|", implode(",", array_map('metaphone', ["Knight", "Thumb"])), "\n";
echo (strrchr(...))("a/b", "/"), "|", implode(",", array_map(str_decrement(...), ["b", "Az"])), "|", json_encode((ARRAY_CHANGE_KEY_CASE(...))(["Ab" => 1, 5 => 2], CASE_UPPER)), "|", \Version_Compare("1", "2"), "\n";
"##,
    );
    assert!(output.success, "stderr: {}", output.stderr);
    assert_eq!(output.stdout, "{\"b\":2}|{\"a\":1,\"10\":\"x\"}|{\"b\":2,\"a\":1,\"C\":3}\n{\"10\":\"x\"}|{\"b\":2,\"a\":1,\"C\":3}|{\"a\":1,\"C\":3,\"10\":\"x\"}\n{\"b\":2,\"a\":1,\"C\":3}|{\"C\":3,\"10\":\"x\"}|{\"10\":\"x\"}\nV1.2,v1.9,v1.10|V1.2,v1.9,v1.10|V1.2,v1.10,v1.9\n2|k|1|R163|AAa|NFT,0M\n/b|a,Ay|{\"AB\":1,\"5\":2}|-1\n");
}

/// Verifies `http_build_query()` with a null versus an empty separator, nested objects
/// whose non-public properties are skipped, both encodings, numeric prefixes, named
/// arguments, a `mixed` argument with the `TypeError` for each scalar type, and the dynamic
/// call forms.
#[test]
fn test_standard_http_build_query_forms() {
    let output = compile_and_run_capture(
        r##"<?php
class Point { public $x = 1; public $y = [2, 3]; protected $hidden = 4; public ?Point $next = null; }
$point = new Point; $point->next = new Point;
$data = ["a" => 1, "b" => "two words", "c" => [true, false, null, 1.5], "d" => $point];
function separator(?string $with): string { return http_build_query(["a" => 1, "b" => 2], "", $with); }
echo separator(null), "|", separator(""), "|", separator(";"), "|", separator("&amp;"), "\n";
echo http_build_query($data), "\n";
echo http_build_query($data, "n", ";", PHP_QUERY_RFC3986), "\n";
echo http_build_query([3 => "x", "k" => [5 => "y"]], "item_"), "|", http_build_query(encoding_type: PHP_QUERY_RFC3986, data: ["a b" => "c d"]), "|", http_build_query(new Point), "\n";
function build(mixed $data): string { return http_build_query($data); }
echo build(["m" => [1, ["n" => "o"]]]), "|", build($point), "|", build([]), "\n";
foreach ([42, "text", null, 1.5] as $bad) { try { build($bad); } catch (TypeError $e) { echo $e->getMessage(), "\n"; } }
$build = 'http_build_query'; $again = http_build_query(...);
echo $build(["q" => "a&b"]), "|", $again(["q" => [1, 2]], "", "+"), "|", call_user_func('http_build_query', ["f" => -0.0, "g" => 1e100, "h" => 0.1]), "\n";
"##,
    );
    assert!(output.success, "stderr: {}", output.stderr);
    assert_eq!(output.stdout, "a=1&b=2|a=1b=2|a=1;b=2|a=1&amp;b=2\na=1&b=two+words&c%5B0%5D=1&c%5B1%5D=0&c%5B3%5D=1.5&d%5Bx%5D=1&d%5By%5D%5B0%5D=2&d%5By%5D%5B1%5D=3&d%5Bnext%5D%5Bx%5D=1&d%5Bnext%5D%5By%5D%5B0%5D=2&d%5Bnext%5D%5By%5D%5B1%5D=3\na=1;b=two%20words;c%5B0%5D=1;c%5B1%5D=0;c%5B3%5D=1.5;d%5Bx%5D=1;d%5By%5D%5B0%5D=2;d%5By%5D%5B1%5D=3;d%5Bnext%5D%5Bx%5D=1;d%5Bnext%5D%5By%5D%5B0%5D=2;d%5Bnext%5D%5By%5D%5B1%5D=3\nitem_3=x&k%5B5%5D=y|a%20b=c%20d|x=1&y%5B0%5D=2&y%5B1%5D=3\nm%5B0%5D=1&m%5B1%5D%5Bn%5D=o|x=1&y%5B0%5D=2&y%5B1%5D=3&next%5Bx%5D=1&next%5By%5D%5B0%5D=2&next%5By%5D%5B1%5D=3|\nhttp_build_query(): Argument #1 ($data) must be of type array, int given\nhttp_build_query(): Argument #1 ($data) must be of type array, string given\nhttp_build_query(): Argument #1 ($data) must be of type array, null given\nhttp_build_query(): Argument #1 ($data) must be of type array, float given\nq=a%26b|q%5B0%5D=1+q%5B1%5D=2|f=-0&g=1.0E%2B100&h=0.1\n");
}

/// Verifies `get_html_translation_table()` for both tables, each document type and quote
/// flag, every single-byte and multibyte charset family, as input of `strtr()`, in the
/// dynamic call forms, and the warning for an unsupported charset.
#[test]
fn test_standard_get_html_translation_table_forms() {
    let output = compile_and_run_capture(
        r##"<?php
function digest(array $table): string { ksort($table); return count($table) . ":" . crc32(implode("\0", array_keys($table)) . "\1" . implode("\0", $table)); }
echo digest(get_html_translation_table()), "|", digest(get_html_translation_table(HTML_ENTITIES)), "|", digest(get_html_translation_table(HTML_ENTITIES, ENT_QUOTES | ENT_HTML5)), "|", digest(get_html_translation_table(HTML_SPECIALCHARS, ENT_NOQUOTES)), "\n";
foreach (["ISO-8859-1", "iso-8859-15", "cp1252", "Windows-1251", "KOI8-R", "cp866", "MacRoman", "BIG5", "Shift_JIS", "utf-8"] as $charset) {
    echo $charset, "=", digest(get_html_translation_table(HTML_ENTITIES, ENT_QUOTES | ENT_HTML401, $charset)), " ";
}
echo "\n";
echo json_encode(get_html_translation_table(HTML_SPECIALCHARS, ENT_QUOTES | ENT_XML1)), "|", json_encode(get_html_translation_table(HTML_SPECIALCHARS, ENT_QUOTES | ENT_HTML5)), "|", json_encode(get_html_translation_table(flags: ENT_COMPAT | ENT_XHTML)), "\n";
$table = get_html_translation_table(HTML_ENTITIES, ENT_QUOTES | ENT_HTML5);
echo strtr("caf\u{e9} <b> \u{2260} 'x'", $table), "|", $table["\u{20ac}"], "|", $table["<"], "|", isset($table["a"]) ? "has a" : "no a", "\n";
$name = 'get_html_translation_table'; $bound = get_html_translation_table(...);
function table(mixed $kind, mixed $flags, mixed $charset): string { return digest(get_html_translation_table($kind, $flags, $charset)); }
echo count($name(HTML_ENTITIES)), "|", $bound(HTML_SPECIALCHARS)["<"], "|", count(call_user_func('get_html_translation_table', HTML_ENTITIES, ENT_HTML5)), "|", table(1, 3, "ISO-8859-1"), "|", table(HTML_SPECIALCHARS, ENT_QUOTES, "UTF-8"), "\n";
echo digest(get_html_translation_table(HTML_ENTITIES, ENT_COMPAT, "no-such-charset")), "\n";
"##,
    );
    assert!(output.success, "stderr: {}", output.stderr);
    assert_eq!(output.stdout, "5:770606060|253:4017085915|1511:1382529667|3:3437182153\nISO-8859-1=101:3792539036 iso-8859-15=99:2430257681 cp1252=126:489718043 Windows-1251=37:1253306143 KOI8-R=15:2291653 cp866=10:843346680 MacRoman=122:209659903 BIG5=5:770606060 Shift_JIS=5:770606060 utf-8=253:4017085915 \n{\"\\\"\":\"&quot;\",\"&\":\"&amp;\",\"'\":\"&apos;\",\"<\":\"&lt;\",\">\":\"&gt;\"}|{\"\\\"\":\"&quot;\",\"&\":\"&amp;\",\"'\":\"&apos;\",\"<\":\"&lt;\",\">\":\"&gt;\"}|{\"\\\"\":\"&quot;\",\"&\":\"&amp;\",\"<\":\"&lt;\",\">\":\"&gt;\"}\ncaf&eacute; &lt;b&gt; &NotEqual; &apos;x&apos;|&euro;|&lt;|no a\n253|&lt;|1509|101:3792539036|5:770606060\n252:2031207502\n");
    assert!(output.stderr.contains("get_html_translation_table(): Charset \"no-such-charset\" is not supported, assuming UTF-8"), "stderr: {}", output.stderr);
}

/// Verifies `unpack()` with named, repeated and numbered elements, the position codes,
/// the offset argument, the warning and `false` for short input, the `ValueError` cases and
/// the dynamic call forms.
#[test]
fn test_standard_unpack_forms() {
    let output = compile_and_run_capture(
        r##"<?php
echo json_encode(unpack("nbig/vlittle/c2byte/a3text", "\x01\x02\x03\x04\xFF\x7Fabc")), "|", json_encode(unpack("C*", "abc")), "|", json_encode(unpack("N", "\xFF\xFF\xFF\xFF")), "\n";
echo json_encode(unpack("C2/n", "\x01\x02\x03\x04")), "|", json_encode(unpack("a2x/a2y/@0/a4all", "abcd")), "|", json_encode(unpack("H*hex/x0", "\xAB\xCD")), "|", json_encode(unpack("Z*z/A*a", "ab\0cd  ")), "\n";
var_dump(unpack("N", "ab"), unpack("C2", "a"), unpack("x5", "abc"));
echo json_encode(unpack("q", "\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF")), "|", json_encode(unpack("Cfirst/Csecond", "AB", 0)), "|", json_encode(unpack("v", "xxAB", 2)), "\n";
foreach (["N", "?", "a", "C*name/"] as $format) {
    try { var_dump(unpack($format, "abcd", $format === "a" ? 9 : 0) !== false); } catch (ValueError $e) { echo $e->getMessage(), "\n"; }
}
function open(mixed $format, mixed $bytes): string { return json_encode(unpack($format, $bytes)); }
$unpack = 'unpack'; $bound = unpack(...);
echo open("e", pack("e", 1.5)), "|", json_encode($unpack("n2", "\0\1\0\2")), "|", json_encode($bound("Cv", "A")), "|", json_encode(call_user_func('unpack', "A2k", "hi")), "\n";
"##,
    );
    assert!(output.success, "stderr: {}", output.stderr);
    assert_eq!(output.stdout, "{\"big\":258,\"little\":1027,\"byte1\":-1,\"byte2\":127,\"text\":\"abc\"}|{\"1\":97,\"2\":98,\"3\":99}|{\"1\":4294967295}\n{\"1\":772,\"2\":2}|false|{\"hex\":\"abcd\"}|{\"z\":\"ab\",\"a\":\"\"}\nbool(false)\nbool(false)\nbool(false)\n{\"1\":-1}|{\"first\":65,\"second\":66}|{\"1\":16961}\nbool(true)\nInvalid format type ?\nunpack(): Argument #3 ($offset) must be contained in argument #2 ($data)\nbool(true)\n{\"1\":1.5}|{\"1\":1,\"2\":2}|{\"v\":65}|{\"k\":\"hi\"}\n");
    assert!(output.stderr.contains("unpack(): Type N: not enough input values, need 4 values but only 2 were provided"), "stderr: {}", output.stderr);
    assert!(output.stderr.contains("unpack(): Type C: not enough input values, need 1 values but only 0 were provided"), "stderr: {}", output.stderr);
    assert!(output.stderr.contains("unpack(): Type x: not enough input values"), "stderr: {}", output.stderr);
}
