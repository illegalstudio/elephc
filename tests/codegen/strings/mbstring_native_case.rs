//! Purpose:
//! End-to-end coverage of UTF-8 case mapping answered by the native runtime helpers instead
//! of the mbstring bridge: `mb_strtolower()`, `mb_strtoupper()`, `mb_convert_case()`,
//! `mb_stripos()` and `mb_strripos()`.
//!
//! Called from:
//! - The codegen string integration suite.
//!
//! Key details:
//! - Expected output is PHP 8.5's own for the same source (Unicode 17).
//! - Every fixture runs with EIR optimization enabled and disabled, under heap diagnostics.
//! - A fixture stays native only while it calls nothing else from mbstring; the unit suite
//!   `ir_lower::tests::mbstring_fast_semantics` asserts which programs link the bridge.

use crate::support::*;

/// Checks output and heap balance with EIR optimization enabled and disabled.
fn assert_native_case(source: &str, expected: &str) {
    let check = || {
        let out = compile_and_run_with_heap_debug(source);
        assert!(out.success, "{}", out.stderr);
        assert_eq!(out.stdout, expected);
        assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
        assert!(!out.stderr.contains("Warning:"), "{}", out.stderr);
    };
    check();
    without_ir_opt(check);
}

/// Full case mapping with the encoding omitted, literal and null: expanding mappings (ß, ﬃ, İ),
/// titlecase digraphs, Greek final sigma, supplementary planes, and invalid input replaced by
/// `?` one marker per maximal invalid sequence.
#[test]
fn test_mb_native_case_maps_utf8() {
    assert_native_case(r#"<?php
function show(string $text): void
{
    echo mb_strtolower($text), "|", mb_strtoupper($text, "UTF-8"), "|", mb_convert_case($text, MB_CASE_TITLE, null), "\n";
}
show("Café ÖLÇÜ");
show("straße ﬃ ŉ ǰ");
show("İstanbul ΐ ǆ ǅ Ǆ");
show("ΌΣΟΣ ΣΑΣ Σ. ΑΣ'");
show("ᾈ ᾳ ß ẞ ա և");
show("𐐀𐐨 𞤀𞤢 Ａａ Ⅰⅰ Ⓐⓐ");
show("o'neil mc-donald's 3rd e.g. ǆungla");
show("");
echo bin2hex(mb_strtoupper("a\xffb\xe2\x82")), "|", bin2hex(mb_strtolower("A\xed\xa0\x80\xf4\x90\x80\x80Z")), "|", bin2hex(mb_convert_case("\xc0\x80x \xf0\x9f\x98", MB_CASE_TITLE)), "\n";
echo MB_strToLower("ÀÉ"), "|", \mb_strtoupper("àé", "utf8"), "\n";
"#, r#"café ölçü|CAFÉ ÖLÇÜ|Café Ölçü
straße ﬃ ŉ ǰ|STRASSE FFI ʼN J̌|Straße Ffi ʼN J̌
i̇stanbul ΐ ǆ ǆ ǆ|İSTANBUL Ϊ́ Ǆ Ǆ Ǆ|İstanbul Ϊ́ ǅ ǅ ǅ
όσος σας σ. ας'|ΌΣΟΣ ΣΑΣ Σ. ΑΣ'|Όσος Σας Σ. Ας'
ᾀ ᾳ ß ß ա և|ἈΙ ΑΙ SS ẞ Ա ԵՒ|ᾈ ᾼ Ss ẞ Ա Եւ
𐐨𐐨 𞤢𞤢 ａａ ⅰⅰ ⓐⓐ|𐐀𐐀 𞤀𞤀 ＡＡ ⅠⅠ ⒶⒶ|𐐀𐐨 𞤀𞤢 Ａａ Ⅰⅰ Ⓐⓐ
o'neil mc-donald's 3rd e.g. ǆungla|O'NEIL MC-DONALD'S 3RD E.G. ǄUNGLA|O'neil Mc-Donald's 3Rd E.g. ǅungla
||
413f423f|613f3f3f3f3f3f3f7a|3f3f58203f
àé|ÀÉ
"#);
}

/// Every `MB_CASE_*` mode: the full modes expand and apply final sigma, the simple modes
/// keep one codepoint per codepoint.
#[test]
fn test_mb_native_case_convert_case_modes() {
    assert_native_case(r#"<?php
function modes(string $text): void
{
    echo mb_convert_case($text, MB_CASE_UPPER), "|", mb_convert_case($text, MB_CASE_LOWER), "|",
        mb_convert_case($text, MB_CASE_TITLE), "|", mb_convert_case($text, MB_CASE_FOLD), "\n";
    echo mb_convert_case($text, MB_CASE_UPPER_SIMPLE), "|", mb_convert_case($text, MB_CASE_LOWER_SIMPLE, "UTF-8"), "|",
        mb_convert_case($text, MB_CASE_TITLE_SIMPLE), "|", mb_convert_case($text, MB_CASE_FOLD_SIMPLE), "\n";
}
modes("Straße ﬃ İ ΌΣΟΣ ǆ");
modes("ǅ ᾈ ᾳ ŉ ΐ ẞ K Å ſ");
modes("hello WORLD o'neil ΑΣ");
"#, r#"STRASSE FFI İ ΌΣΟΣ Ǆ|straße ﬃ i̇ όσος ǆ|Straße Ffi İ Όσος ǅ|strasse ffi i̇ όσοσ ǆ
STRAßE ﬃ İ ΌΣΟΣ Ǆ|straße ﬃ i όσοσ ǆ|Straße ﬃ İ Όσοσ ǅ|straße ﬃ İ όσοσ ǆ
Ǆ ἈΙ ΑΙ ʼN Ϊ́ ẞ K Å S|ǆ ᾀ ᾳ ŉ ΐ ß k å ſ|ǅ ᾈ ᾼ ʼN Ϊ́ ẞ K Å S|ǆ ἀι αι ʼn ΐ ss k å s
Ǆ ᾈ ᾼ ŉ ΐ ẞ K Å S|ǆ ᾀ ᾳ ŉ ΐ ß k å ſ|ǅ ᾈ ᾼ ŉ ΐ ẞ K Å S|ǆ ᾀ ᾳ ŉ ΐ ß k å s
HELLO WORLD O'NEIL ΑΣ|hello world o'neil ας|Hello World O'neil Ας|hello world o'neil ασ
HELLO WORLD O'NEIL ΑΣ|hello world o'neil ασ|Hello World O'neil Ασ|hello world o'neil ασ
"#);
}

/// Final sigma looks behind and ahead across the 64-codepoint batches PHP converts in, and
/// expanding mappings keep growing the output past a batch.
#[test]
fn test_mb_native_case_final_sigma_across_batches() {
    assert_native_case(r#"<?php
function probe(int $pad, string $tail): void
{
    $text = str_repeat("Α", $pad) . $tail;
    echo $pad, ":", bin2hex(substr(mb_strtolower($text), -12)), ":", bin2hex(substr(mb_convert_case($text, MB_CASE_TITLE), -12)), "\n";
}
foreach ([61, 62, 63, 64, 65, 127, 128, 129] as $pad) {
    probe($pad, "Σ");
    probe($pad, "Σ.");
    probe($pad, "ΣΑ");
    probe($pad, "Σ\u{301}\u{301}");
    probe($pad, "\u{301}Σ Σ");
}
echo mb_strtolower(str_repeat("ß", 70) . "İ" . str_repeat("Σ", 3)), "\n";
echo mb_strtoupper(str_repeat("ﬃ", 70) . "ß"), "\n";
"#, r#"61:ceb1ceb1ceb1ceb1ceb1cf82:ceb1ceb1ceb1ceb1ceb1cf82
61:b1ceb1ceb1ceb1ceb1cf822e:b1ceb1ceb1ceb1ceb1cf822e
61:ceb1ceb1ceb1ceb1cf83ceb1:ceb1ceb1ceb1ceb1cf83ceb1
61:ceb1ceb1ceb1cf82cc81cc81:ceb1ceb1ceb1cf82cc81cc81
61:b1ceb1ceb1cc81cf8220cf83:b1ceb1ceb1cc81cf8220cea3
62:ceb1ceb1ceb1ceb1ceb1cf82:ceb1ceb1ceb1ceb1ceb1cf82
62:b1ceb1ceb1ceb1ceb1cf822e:b1ceb1ceb1ceb1ceb1cf822e
62:ceb1ceb1ceb1ceb1cf83ceb1:ceb1ceb1ceb1ceb1cf83ceb1
62:ceb1ceb1ceb1cf82cc81cc81:ceb1ceb1ceb1cf82cc81cc81
62:b1ceb1ceb1cc81cf8220cf83:b1ceb1ceb1cc81cf8220cea3
63:ceb1ceb1ceb1ceb1ceb1cf82:ceb1ceb1ceb1ceb1ceb1cf82
63:b1ceb1ceb1ceb1ceb1cf822e:b1ceb1ceb1ceb1ceb1cf822e
63:ceb1ceb1ceb1ceb1cf83ceb1:ceb1ceb1ceb1ceb1cf83ceb1
63:ceb1ceb1ceb1cf82cc81cc81:ceb1ceb1ceb1cf82cc81cc81
63:b1ceb1ceb1cc81cf8220cf83:b1ceb1ceb1cc81cf8220cea3
64:ceb1ceb1ceb1ceb1ceb1cf82:ceb1ceb1ceb1ceb1ceb1cf82
64:b1ceb1ceb1ceb1ceb1cf822e:b1ceb1ceb1ceb1ceb1cf822e
64:ceb1ceb1ceb1ceb1cf83ceb1:ceb1ceb1ceb1ceb1cf83ceb1
64:ceb1ceb1ceb1cf82cc81cc81:ceb1ceb1ceb1cf82cc81cc81
64:b1ceb1ceb1cc81cf8220cf83:b1ceb1ceb1cc81cf8220cea3
65:ceb1ceb1ceb1ceb1ceb1cf82:ceb1ceb1ceb1ceb1ceb1cf82
65:b1ceb1ceb1ceb1ceb1cf822e:b1ceb1ceb1ceb1ceb1cf822e
65:ceb1ceb1ceb1ceb1cf83ceb1:ceb1ceb1ceb1ceb1cf83ceb1
65:ceb1ceb1ceb1cf82cc81cc81:ceb1ceb1ceb1cf82cc81cc81
65:b1ceb1ceb1cc81cf8220cf83:b1ceb1ceb1cc81cf8220cea3
127:ceb1ceb1ceb1ceb1ceb1cf82:ceb1ceb1ceb1ceb1ceb1cf82
127:b1ceb1ceb1ceb1ceb1cf822e:b1ceb1ceb1ceb1ceb1cf822e
127:ceb1ceb1ceb1ceb1cf83ceb1:ceb1ceb1ceb1ceb1cf83ceb1
127:ceb1ceb1ceb1cf82cc81cc81:ceb1ceb1ceb1cf82cc81cc81
127:b1ceb1ceb1cc81cf8220cf83:b1ceb1ceb1cc81cf8220cea3
128:ceb1ceb1ceb1ceb1ceb1cf82:ceb1ceb1ceb1ceb1ceb1cf82
128:b1ceb1ceb1ceb1ceb1cf822e:b1ceb1ceb1ceb1ceb1cf822e
128:ceb1ceb1ceb1ceb1cf83ceb1:ceb1ceb1ceb1ceb1cf83ceb1
128:ceb1ceb1ceb1cf82cc81cc81:ceb1ceb1ceb1cf82cc81cc81
128:b1ceb1ceb1cc81cf8220cf83:b1ceb1ceb1cc81cf8220cea3
129:ceb1ceb1ceb1ceb1ceb1cf82:ceb1ceb1ceb1ceb1ceb1cf82
129:b1ceb1ceb1ceb1ceb1cf822e:b1ceb1ceb1ceb1ceb1cf822e
129:ceb1ceb1ceb1ceb1cf83ceb1:ceb1ceb1ceb1ceb1cf83ceb1
129:ceb1ceb1ceb1cf82cc81cc81:ceb1ceb1ceb1cf82cc81cc81
129:b1ceb1ceb1cc81cf8220cf83:b1ceb1ceb1cc81cf8220cea3
ßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßßi̇σσς
FFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFIFFISS
"#);
}

/// Case-insensitive search by simple case folding: character positions, forward and negative
/// offsets, empty needles, invalid bytes that only match themselves, and the raw integer
/// form the cast sink produces.
#[test]
fn test_mb_native_case_insensitive_search() {
    assert_native_case(r#"<?php
function find(string $haystack, string $needle, int $offset = 0): void
{
    var_dump(mb_stripos($haystack, $needle, $offset), mb_strripos($haystack, $needle, $offset, "UTF-8"));
}
find("Café ölçü", "ÇÜ");
find("Ünïcode ünÏCODE", "ÏC");
find("Ünïcode ünÏCODE", "ÏC", 3);
find("Ünïcode ünÏCODE", "ÏC", -4);
find("Ünïcode ünÏCODE", "ÏC", -15);
find("ΌΣΟΣ όσος", "ΟΣ");
find("Straße STRASSE", "SS");
find("Straße", "ẞ");
find("abc", "z");
find("abc", "");
find("abc", "", 3);
find("", "");
find("", "a");
find("a\xffb", "\xfe");
find("x\xe2\x82y", "Y");
find("𐐀𐐨𐐀", "𐐨", 1);
function at(string $haystack, string $needle): int { return (int) mb_stripos($haystack, $needle); }
function last(string $haystack, string $needle): int { return (int) mb_strripos($haystack, $needle); }
echo at("ÀÉÎ", "î"), at("ÀÉÎ", "z"), last("îÀÉÎ", "Î"), last("ÀÉÎ", "z"), "\n";
var_dump(MB_STRIPOS("ÀÉ", "é", 0, null), \mb_strripos("éÀÉ", "É"));
"#, r#"int(7)
int(7)
int(2)
int(10)
int(10)
int(10)
bool(false)
int(10)
int(2)
bool(false)
int(2)
int(7)
int(11)
int(11)
int(4)
int(4)
bool(false)
bool(false)
int(0)
int(3)
int(3)
int(3)
int(0)
int(0)
bool(false)
bool(false)
int(1)
int(1)
int(2)
int(2)
int(1)
int(2)
2030
int(1)
int(2)
"#);
}

/// An offset outside the haystack throws PHP's `ValueError` from both directions, and a
/// caught one releases the folded operands.
#[test]
fn test_mb_native_case_search_offset_errors() {
    assert_native_case(r#"<?php
function attempt(string $haystack, string $needle, int $offset, bool $reverse): void
{
    try {
        var_dump($reverse ? mb_strripos($haystack, $needle, $offset) : mb_stripos($haystack, $needle, $offset));
    } catch (ValueError $e) {
        echo get_class($e), ": ", $e->getMessage(), "\n";
    }
}
foreach ([false, true] as $reverse) {
    attempt("àbc", "B", 3, $reverse);
    attempt("àbc", "B", 4, $reverse);
    attempt("àbc", "B", -3, $reverse);
    attempt("àbc", "B", -4, $reverse);
    attempt("", "", 1, $reverse);
    attempt("àbc", "", PHP_INT_MAX, $reverse);
    attempt("àbc", "", PHP_INT_MIN, $reverse);
}
function total(string $haystack): int
{
    try {
        return (int) mb_stripos($haystack, "b", 9);
    } catch (ValueError $e) {
        return -1;
    }
}
echo total("àbc"), "\n";
"#, r#"bool(false)
ValueError: mb_stripos(): Argument #3 ($offset) must be contained in argument #1 ($haystack)
int(1)
ValueError: mb_stripos(): Argument #3 ($offset) must be contained in argument #1 ($haystack)
ValueError: mb_stripos(): Argument #3 ($offset) must be contained in argument #1 ($haystack)
ValueError: mb_stripos(): Argument #3 ($offset) must be contained in argument #1 ($haystack)
ValueError: mb_stripos(): Argument #3 ($offset) must be contained in argument #1 ($haystack)
bool(false)
ValueError: mb_strripos(): Argument #3 ($offset) must be contained in argument #1 ($haystack)
bool(false)
ValueError: mb_strripos(): Argument #3 ($offset) must be contained in argument #1 ($haystack)
ValueError: mb_strripos(): Argument #3 ($offset) must be contained in argument #1 ($haystack)
ValueError: mb_strripos(): Argument #3 ($offset) must be contained in argument #1 ($haystack)
ValueError: mb_strripos(): Argument #3 ($offset) must be contained in argument #1 ($haystack)
-1
"#);
}

/// A program that needs the bridge anyway keeps every case call on it, so a substitute
/// character or internal encoding changed at run time still applies.
#[test]
fn test_mb_native_case_yields_to_the_bridge() {
    assert_native_case(r#"<?php
var_dump(extension_loaded("mbstring"));
$text = "Straße ΌΣΟΣ";
echo mb_strtoupper($text), "|", mb_strtolower($text), "|", mb_strlen($text), "\n";
$lower = mb_strtolower(...);
echo $lower("ÀÉÎ"), "|", implode(",", array_map("mb_strtoupper", ["é", "ß"])), "\n";
echo bin2hex(mb_strtoupper("\xe9", "ISO-8859-1")), "|", bin2hex(mb_strtolower("\xc9", "Windows-1252")), "\n";
mb_substitute_character(0x263A);
echo mb_strtoupper("a\xffb"), "|", mb_convert_case("x\xffy", MB_CASE_TITLE), "\n";
mb_internal_encoding("ISO-8859-1");
echo bin2hex(mb_strtolower("\xc9")), "|";
var_dump(mb_stripos("a\xc9", "\xe9"));
"#, r#"bool(true)
STRASSE ΌΣΟΣ|straße όσος|11
àéî|É,SS
c9|e9
A☺B|X☺y
e9|int(1)
"#);
}

/// A program whose only mbstring call is native still reports the extension as loaded.
#[test]
fn test_mb_native_case_keeps_extension_identity() {
    assert_native_case(r#"<?php
var_dump(extension_loaded("mbstring"), function_exists("mb_strtolower"));
echo mb_strtolower("ÀÉÎ"), "\n";
"#, r#"bool(true)
bool(true)
àéî
"#);
}
