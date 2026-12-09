//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of strings encoding, including ord, ord empty string, and chr.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use super::*;

#[path = "strip_tags_review.rs"]
mod strip_tags_review;
#[path = "strip_tags_stringable.rs"]
mod strip_tags_stringable;
#[path = "strip_tags_ownership_review.rs"]
mod strip_tags_ownership_review;

/// Verifies `ord()` returns the ASCII code 65 for a single uppercase "A".
#[test]
fn test_ord() {
    let out = compile_and_run(r#"<?php echo ord("A");"#);
    assert_eq!(out, "65");
}

/// Verifies `ord()` returns 0 for an empty string, matching PHP behavior.
#[test]
fn test_ord_empty_string() {
    let out = compile_and_run(r#"<?php echo ord("");"#);
    assert_eq!(out, "0");
}

/// Verifies `ord()` correctly handles double-quoted control character escapes:
/// \r (carriage return = 13), \v (vertical tab = 11), \e (escape = 27), \f (form feed = 12).
#[test]
fn test_double_quoted_control_escape_ord_values() {
    let out = compile_and_run(
        r#"<?php echo ord("\r") . "," . ord("\v") . "," . ord("\e") . "," . ord("\f");"#,
    );
    assert_eq!(out, "13,11,27,12");
}

/// Verifies double-quoted string escape handling: null byte (\x00), octal (\101 = 'A'),
/// Unicode grapheme (\u{1F600} = 😀), and that `strlen` and `ord` operate on the
/// actual byte representation after escape substitution.
#[test]
fn test_double_quoted_hex_octal_unicode_and_null_escapes() {
    let out = compile_and_run(
        r#"<?php
$s = "a\x00b";
echo "\x41\101\u{1F600}:" . strlen($s) . ":" . ord($s[1]);
"#,
    );
    assert_eq!(out, "AA😀:3:0");
}

/// Verifies high-byte escape sequences in double-quoted strings remain single PHP bytes:
/// \xFF (255), \777 octal (255), and Unicode scalar values outside BMP that encode as
/// multi-byte UTF-8 (\u{D800} → eda080, \u{E000} → ee8080).
#[test]
fn test_double_quoted_high_byte_escapes_remain_single_php_bytes() {
    let out = compile_and_run(
        r#"<?php
echo ord("\xFF") . ":" . ord("\777") . ":" . bin2hex("\xC3\xA9") . ":" . bin2hex("\u{D800}") . ":" . bin2hex("\u{E000}");
"#,
    );
    assert_eq!(out, "255:255:c3a9:eda080:ee8080");
}

/// Verifies `chr()` returns the single-character string "A" for ASCII code 65.
#[test]
fn test_chr() {
    let out = compile_and_run("<?php echo chr(65);");
    assert_eq!(out, "A");
}

/// Verifies `addslashes()` escapes double quotes and apostrophes with backslashes.
#[test]
fn test_addslashes() {
    let out = compile_and_run(r#"<?php echo addslashes("He said \"hi\" and it's ok");"#);
    assert_eq!(out, r#"He said \"hi\" and it\'s ok"#);
}

/// PHP escapes the NUL byte as the two-character `\0` sequence.
#[test]
fn test_addslashes_escapes_nul_byte() {
    let out = compile_and_run(r#"<?php echo bin2hex(addslashes("a\0b"));"#);
    assert_eq!(out, "615c3062");
}

/// Expands PHP's ascending character ranges and escapes printable members with a backslash.
#[test]
fn test_addcslashes_expands_ranges() {
    let out = compile_and_run(r#"<?php echo addcslashes("foo[ ]", "A..z");"#);
    assert_eq!(out, r"\f\o\o\[ \]");
}

/// Uses PHP's short C escapes for control characters and octal for other non-printables.
#[test]
fn test_addcslashes_uses_short_and_octal_escapes() {
    let out = compile_and_run(
        r#"<?php echo bin2hex(addcslashes("a\nb\0c", "\n\0"));"#,
    );
    assert_eq!(out, "615c6e625c30303063");
}

/// Rejects a descending range, escapes its literal bytes, and reports one warning per range.
#[test]
fn test_addcslashes_descending_range_warns_and_keeps_literals() {
    let output = compile_and_run_capture(r#"<?php echo addcslashes("azAZ", "z..A y..B");"#);
    assert_eq!(output.stdout, r"a\z\AZ");
    assert_eq!(
        output.stderr.matches("Invalid '..'-range").count(),
        2,
        "stderr: {:?}",
        output.stderr
    );
}

/// Starts a `..` range at the first dot for php-src's three-dot `H...o` shape.
#[test]
fn test_addcslashes_three_dot_range_starts_at_the_first_dot() {
    let out = compile_and_run(
        r#"<?php echo addcslashes("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz", "H...o");"#,
    );
    assert_eq!(
        out,
        r"\A\B\C\D\E\F\G\H\I\J\K\L\M\N\O\P\Q\R\S\T\U\V\W\X\Y\Z\a\b\c\d\e\f\g\h\i\j\k\l\m\n\opqrstuvwxyz"
    );
}

/// Emits php-src's four `Invalid '..'-range` diagnostics in character-list order.
/// A first-class `addcslashes()` callable emits its runtime helper without a direct call.
#[test]
fn test_addcslashes_first_class_callable_emits_runtime_helper() {
    let out = compile_and_run(
        r#"<?php
$escape = addcslashes(...);
echo $escape("a\nb", "\n");
"#,
    );
    assert_eq!(out, "a\\nb");
}

#[test]
fn test_addcslashes_range_diagnostics_match_php() {
    let output = compile_and_run_capture(
        r#"<?php
echo addcslashes("abc", ".."), "|";
echo addcslashes("abc", "a.."), "|";
echo addcslashes("abc", "a..b..c"), "|";
echo addcslashes("abc", "H..o..e"), "|";
"#,
    );
    assert_eq!(output.stdout, r"abc|\abc|\a\b\c|\a\b\c|");
    let left = output
        .stderr
        .find("no character to the left of '..'")
        .expect("missing left-range diagnostic");
    let right = output
        .stderr
        .find("no character to the right of '..'")
        .expect("missing right-range diagnostic");
    let plain = output
        .stderr
        .find("Invalid '..'-range in ")
        .expect("missing plain range diagnostic");
    let increment = output
        .stderr
        .find("'..'-range needs to be incrementing")
        .expect("missing incrementing-range diagnostic");
    assert!(left < right && right < plain && plain < increment, "stderr: {:?}", output.stderr);
    assert_eq!(output.stderr.matches("Warning: addcslashes()").count(), 4);
}

/// A discarded addcslashes result still runs: its descending-range warning is observable
/// output, so dead-code elimination must not remove the call.
#[test]
fn test_addcslashes_warning_is_not_dead_code() {
    let output = compile_and_run_capture(r#"<?php addcslashes("azAZ", "z..A"); echo "done";"#);
    assert_eq!(output.stdout, "done");
    assert_eq!(
        output.stderr.matches("Invalid '..'-range").count(),
        1,
        "stderr: {:?}",
        output.stderr
    );
}

/// Reserves the four-bytes-per-byte worst case, including the heap fallback above scratch.
#[test]
fn test_addcslashes_large_input_uses_the_reserved_capacity() {
    let out = compile_and_run(
        r#"<?php echo strlen(addcslashes(str_repeat("a", 20000), "a"));"#,
    );
    assert_eq!(out, "40000");
}

/// Leaves the input unchanged when the character list is empty.
#[test]
fn test_addcslashes_empty_character_list_is_identity() {
    let out = compile_and_run(r#"<?php echo addcslashes("abc", "");"#);
    assert_eq!(out, "abc");
}

/// Verifies `stripslashes()` removes backslash escaping from \" and \' sequences.
#[test]
fn test_stripslashes() {
    let out = compile_and_run(r#"<?php echo stripslashes("He said \\\"hi\\\"");"#);
    assert_eq!(out, r#"He said "hi""#);
}

/// Verifies `nl2br()` inserts `<br />` before each newline while preserving the original \n.
#[test]
fn test_nl2br() {
    let out = compile_and_run("<?php echo nl2br(\"line1\\nline2\");");
    assert_eq!(out, "line1<br />\nline2");
}

/// Verifies `wordwrap()` breaks at word boundaries (the last space at/after the width),
/// matching PHP exactly rather than breaking mid-word at fixed column offsets.
#[test]
fn test_wordwrap() {
    let out = compile_and_run(
        r#"<?php echo wordwrap("The quick brown fox jumped over the lazy dog", 15, "\n");"#,
    );
    assert_eq!(out, "The quick brown\nfox jumped over\nthe lazy dog");
}

/// Verifies `wordwrap()` with the default cut flag leaves a word longer than the width intact
/// (PHP only breaks at spaces unless cut_long_words is set).
#[test]
fn test_wordwrap_long_word_not_cut() {
    let out = compile_and_run(r#"<?php echo wordwrap("A verylongword here", 8, "\n");"#);
    assert_eq!(out, "A\nverylongword\nhere");
}

/// Verifies `wordwrap()` with cut_long_words=true breaks an over-long word at the width.
#[test]
fn test_wordwrap_long_word_cut() {
    let out = compile_and_run(r#"<?php echo wordwrap("A verylongword here", 8, "\n", true);"#);
    assert_eq!(out, "A\nverylong\nword\nhere");
}

/// Verifies `wordwrap()` with cut_long_words=true chops a single space-free run into width-sized
/// pieces (no trailing break on the final short piece).
#[test]
fn test_wordwrap_cut_single_run() {
    let out = compile_and_run(r#"<?php echo wordwrap("abcdefghij", 4, "\n", true);"#);
    assert_eq!(out, "abcd\nefgh\nij");
}

/// Verifies `wordwrap()` with cut_long_words=false (default) returns a space-free over-long word
/// unchanged.
#[test]
fn test_wordwrap_no_cut_single_run() {
    let out = compile_and_run(r#"<?php echo wordwrap("abcdefghij", 4, "\n");"#);
    assert_eq!(out, "abcdefghij");
}

/// Verifies `wordwrap()` preserves existing newlines in the input and resets the line length at
/// each one (a hard break does not count toward the next line's width).
#[test]
fn test_wordwrap_preserves_existing_newlines() {
    let out = compile_and_run("<?php echo wordwrap(\"preserve\nnewlines here ok\", 10, \"\\n\");");
    assert_eq!(out, "preserve\nnewlines\nhere ok");
}

/// Verifies `wordwrap()` accepts a multi-character break string and inserts it at each wrap point.
#[test]
fn test_wordwrap_multichar_break() {
    let out = compile_and_run(r#"<?php echo wordwrap("aaa bbb ccc", 3, "<br>");"#);
    assert_eq!(out, "aaa<br>bbb<br>ccc");
}

/// Verifies `wordwrap()` leaves a string shorter than the width untouched (no break inserted).
#[test]
fn test_wordwrap_under_width_unchanged() {
    let out = compile_and_run(r#"<?php echo wordwrap("hello world", 20);"#);
    assert_eq!(out, "hello world");
}

/// Verifies `bin2hex()` converts a binary string "AB" to its hexadecimal representation "4142".
#[test]
fn test_bin2hex() {
    let out = compile_and_run(r#"<?php echo bin2hex("AB");"#);
    assert_eq!(out, "4142");
}

/// Verifies `hex2bin()` converts a hexadecimal string "4142" to the binary string "AB".
#[test]
fn test_hex2bin() {
    let out = compile_and_run(r#"<?php echo hex2bin("4142");"#);
    assert_eq!(out, "AB");
}

/// Verifies a roundtrip: `hex2bin(bin2hex("Hello"))` recovers the original string.
#[test]
fn test_bin2hex_hex2bin_roundtrip() {
    let out = compile_and_run(r#"<?php echo hex2bin(bin2hex("Hello"));"#);
    assert_eq!(out, "Hello");
}

// --- v0.4 batch 3: encoding, URL, base64, ctype ---

/// Verifies `htmlspecialchars()` converts `<`, `>`, `"`, `&`, and `'` to their HTML entities.
#[test]
fn test_htmlspecialchars() {
    let out = compile_and_run(r#"<?php echo htmlspecialchars("<b>\"Hi\" & 'bye'</b>");"#);
    assert_eq!(
        out,
        "&lt;b&gt;&quot;Hi&quot; &amp; &#039;bye&#039;&lt;/b&gt;"
    );
}

/// Verifies `htmlentities()` converts `<` and `>` to their HTML entities, encoding all applicable characters.
#[test]
fn test_htmlentities() {
    let out = compile_and_run(r#"<?php echo htmlentities("<a>");"#);
    assert_eq!(out, "&lt;a&gt;");
}

/// Verifies `html_entity_decode()` converts HTML entities back to their character equivalents.
#[test]
fn test_html_entity_decode() {
    let out = compile_and_run(r#"<?php echo html_entity_decode("&lt;b&gt;hi&lt;/b&gt;");"#);
    assert_eq!(out, "<b>hi</b>");
}

/// Verifies `html_entity_decode()` honours `$flags` (quote handling, doctype) and `$encoding`
/// and decodes numeric and named references past the five the native helper knew.
#[test]
fn test_html_entity_decode_honours_flags_and_encoding() {
    let out = compile_and_run(
        r#"<?php
$s = "&quot;a&quot; &#039;b&#39; &#x27; &apos; &amp;quot; &euro; &eacute; &hellip; & &&amp; &#34;";
foreach ([ENT_NOQUOTES, ENT_COMPAT, ENT_QUOTES, ENT_QUOTES | ENT_HTML5, ENT_QUOTES | ENT_XML1, ENT_QUOTES | ENT_XHTML] as $f) {
    echo $f, ": ", html_entity_decode($s, $f), "\n";
}
echo bin2hex(html_entity_decode("&euro;&eacute;&#8364;&amp;", ENT_QUOTES, "ISO-8859-1")), "\n";
echo html_entity_decode("&eacute;", ENT_QUOTES, "UTF-8"), "\n";
"#,
    );
    let expected = "0: &quot;a&quot; &#039;b&#39; &#x27; &apos; &quot; € é … & && &#34;\n2: \"a\" &#039;b&#39; &#x27; &apos; &quot; € é … & && \"\n3: \"a\" 'b' ' &apos; &quot; € é … & && \"\n51: \"a\" 'b' ' ' &quot; € é … & && \"\n19: \"a\" 'b' ' ' &quot; &euro; &eacute; &hellip; & && \"\n35: \"a\" 'b' ' ' &quot; € é … & && \"\n266575726f3be92623383336343b26\né\n";
    assert_eq!(out, expected);
}

/// Verifies a roundtrip: `html_entity_decode(htmlspecialchars(...))` recovers the original string.
#[test]
fn test_htmlspecialchars_roundtrip() {
    let out = compile_and_run(
        r#"<?php echo html_entity_decode(htmlspecialchars("<div>\"test\"</div>"));"#,
    );
    assert_eq!(out, "<div>\"test\"</div>");
}

/// Verifies `urlencode()` percent-encodes spaces as `+` and special chars (`&`, `=`) as `%XX`.
#[test]
fn test_urlencode() {
    let out = compile_and_run(r#"<?php echo urlencode("hello world&foo=bar");"#);
    assert_eq!(out, "hello+world%26foo%3Dbar");
}

/// Verifies `urldecode()` decodes `+` to space and `%XX` sequences to their byte values.
#[test]
fn test_urldecode() {
    let out = compile_and_run(r#"<?php echo urldecode("hello+world%26foo%3Dbar");"#);
    assert_eq!(out, "hello world&foo=bar");
}

/// Verifies `rawurlencode()` percent-encodes all special characters including space as `%20`.
#[test]
fn test_rawurlencode() {
    let out = compile_and_run(r#"<?php echo rawurlencode("hello world");"#);
    assert_eq!(out, "hello%20world");
}

/// Verifies the compatibility query builder handles nested arrays, custom separators, and RFC3986.
#[test]
fn test_http_build_query_nested_rfc3986() {
    let out = compile_and_run(
        r#"<?php
echo http_build_query(
    ["a" => "hello world", "nested" => ["x" => "a/b"]],
    "",
    ";",
    PHP_QUERY_RFC3986,
);
"#,
    );
    assert_eq!(out, "a=hello%20world;nested%5Bx%5D=a%2Fb");
}

/// Verifies `rawurldecode()` decodes `%XX` sequences without touching `+` (leaves it as `+`).
#[test]
fn test_rawurldecode() {
    let out = compile_and_run(r#"<?php echo rawurldecode("hello%20world");"#);
    assert_eq!(out, "hello world");
}

/// Regression: `urlencode()`/`rawurlencode()` used to percent-encode ASCII DIGITS on every
/// target (`urlencode("42")` answered `"%34%32"`).
///
/// `src/codegen_support/runtime/strings/urlencode.rs` and `rawurlencode.rs` checked A-Z, then
/// a-z, then 0-9 through a chain of "below this range -> check safe punctuation" branches. Every
/// digit (0x30-0x39) is below `'A'`, so the first comparison already took that early exit and the
/// 0-9 comparison was unreachable. Both the AArch64 and the x86_64 emitters now test 0-9 first.
/// Found while pinning a curl-era shared-builtin bug; `http_build_query()` depends on it too.
#[test]
fn test_urlencode_and_rawurlencode_keep_digits() {
    let out = compile_and_run(
        r#"<?php
echo urlencode("42"), ":";
echo urlencode("a1b2"), ":";
echo rawurlencode("42"), ":";
echo rawurlencode("a1b2"), ":";
$n = 1907;
echo urlencode("v" . $n . " 0~"), ":", rawurlencode("v" . $n . " 0~");"#,
    );
    assert_eq!(out, "42:a1b2:42:a1b2:v1907+0%7E:v1907%200~");
}

/// `urlencode()`/`rawurlencode()` match reference PHP 8.5 over runtime (unfolded) strings:
/// digits, letters, the unreserved `-_.~`, spaces, multibyte UTF-8 and reserved punctuation.
#[test]
fn test_urlencode_and_rawurlencode_match_php_byte_classes() {
    let out = compile_and_run(
        r#"<?php
function enc(string $s): string { return urlencode($s) . "|" . rawurlencode($s); }
$inputs = ["a42-b.c_d~e f", "0123456789", "AZaz", "-_.~ ", "héllo wörld", "€/?&=+%#", ""];
foreach ($inputs as $i) { echo enc($i), "\n"; }"#,
    );
    assert_eq!(
        out,
        "a42-b.c_d%7Ee+f|a42-b.c_d~e%20f\n0123456789|0123456789\nAZaz|AZaz\n-_.%7E+|-_.~%20\n\
h%C3%A9llo+w%C3%B6rld|h%C3%A9llo%20w%C3%B6rld\n%E2%82%AC%2F%3F%26%3D%2B%25%23|%E2%82%AC%2F%3F%26%3D%2B%25%23\n|\n"
    );
}

/// `urlencode()`/`rawurlencode()` pass ASCII digits through, as php does.
///
/// Both runtime helpers used to test A-Z first with a "below 'A' -> check punctuation" branch,
/// and every digit sits below 'A', so the 0-9 test after it was unreachable and `"42"` came back
/// as `"%34%32"` on every target. The digit range is now tested first. The inputs derive from
/// `$argc` so the calls reach the runtime helpers: a literal argument is folded at compile time
/// by Rust code that was always right, which is how this survived the literal-only tests.
/// Expected output is php 8.5's.
#[test]
fn test_urlencode_and_rawurlencode_pass_digits_through() {
    let out = compile_and_run(
        r#"<?php
$n = $argc > 0 ? "42" : "";
$m = $argc > 0 ? "a1b2 9-_.~Z" : "";
echo urlencode($n), ":";
echo urlencode($m), ":";
echo rawurlencode($n), ":";
echo rawurlencode($m), ":";
echo urlencode("42"), ":", rawurlencode("a1b2"), ":";
echo http_build_query(["page" => $argc > 0 ? 10 : 1, "b" => [2, 3]]);"#,
    );
    assert_eq!(
        out,
        "42:a1b2+9-_.%7EZ:42:a1b2%209-_.~Z:42:a1b2:page=10&b%5B0%5D=2&b%5B1%5D=3"
    );
}

/// Verifies `base64_encode()` correctly encodes "Hello" to the Base64 string "SGVsbG8=".
#[test]
fn test_base64_encode() {
    let out = compile_and_run(r#"<?php echo base64_encode("Hello");"#);
    assert_eq!(out, "SGVsbG8=");
}

/// Verifies `base64_decode()` correctly decodes the Base64 string "SGVsbG8=" to "Hello".
#[test]
fn test_base64_decode() {
    let out = compile_and_run(r#"<?php echo base64_decode("SGVsbG8=");"#);
    assert_eq!(out, "Hello");
}

/// Verifies a roundtrip: `base64_decode(base64_encode("Test 123!"))` recovers the original string.
#[test]
fn test_base64_roundtrip() {
    let out = compile_and_run(r#"<?php echo base64_decode(base64_encode("Test 123!"));"#);
    assert_eq!(out, "Test 123!");
}

/// Regression: `base64_decode()` skips embedded whitespace instead of decoding it.
///
/// The old chunked decoder consumed four raw bytes per iteration, so a space, newline, or tab
/// inside the payload shifted the rest of the input into the wrong quartet lane and produced
/// silent garbage (`"SGVs bG8="` decoded to `48656c01b1bc` instead of `Hello`). php-src's
/// reverse table marks exactly tab, LF, FF, CR, and space skippable, so all four spellings
/// below decode to `Hello`. Expected values are `LC_ALL=C php 8.4.20` output.
#[test]
fn test_base64_decode_skips_embedded_whitespace() {
    let out = compile_and_run(
        r#"<?php
echo base64_decode("SGVs bG8="), "|";
echo base64_decode("SGVs\nbG8="), "|";
echo base64_decode("SGVs\tbG8="), "|";
echo base64_decode("SGVs\r\nbG8=");
"#,
    );
    assert_eq!(out, "Hello|Hello|Hello|Hello");
}

/// Regression: `base64_decode()` decodes an unpadded final group.
///
/// The old decoder required a full four-character chunk, so it dropped the trailing group
/// entirely and returned `"Hel"` for `"SGVsbG8"`. php-src flushes whatever the accumulator
/// holds: 2 leftover characters yield 1 byte and 3 yield 2. Expected values are
/// `LC_ALL=C php 8.4.20` output.
#[test]
fn test_base64_decode_accepts_missing_padding() {
    let out = compile_and_run(
        r#"<?php
echo base64_decode("SGVsbG8"), "|";
echo bin2hex(base64_decode("ab")), "|";
echo bin2hex(base64_decode("abc")), "|";
echo bin2hex(base64_decode("a")), "|";
echo bin2hex(base64_decode("AA==")), "|";
echo bin2hex(base64_decode("AAA="));
"#,
    );
    assert_eq!(out, "Hello|69|69b7||00|0000");
}

/// Regression: a stray byte is DROPPED by the lax decoder, not folded into the output.
///
/// The old table mapped every non-alphabet byte to sextet 0, so `"SGVsbG8*"` decoded to
/// `"Hello\0"` — one byte longer than PHP's `"Hello"`. The same rule makes a `=` in the middle
/// of the payload transparent in lax mode. Expected values are `LC_ALL=C php 8.4.20` output.
#[test]
fn test_base64_decode_lax_drops_invalid_characters() {
    let out = compile_and_run(
        r#"<?php
echo bin2hex(base64_decode("SGVsbG8*")), "|";
echo bin2hex(base64_decode("SGV=sbG8=")), "|";
echo bin2hex(base64_decode("=SGVsbG8=")), "|";
echo bin2hex(base64_decode("!!!!")), "|";
echo bin2hex(base64_decode("SGVsbG8=extra"));
"#,
    );
    assert_eq!(out, "48656c6c6f|48656c6c6f|48656c6c6f||48656c6c6f1ec6dada");
}

/// Verifies the `$strict` parameter returns `false` on every input php-src rejects.
///
/// Covers all four `goto fail` paths: a byte outside the alphabet, data after a padding
/// character, a truncated one-character final group, and an invalid padding amount. Whitespace
/// stays skippable in strict mode, and an empty string is still a successful empty decode.
/// Expected values are `LC_ALL=C php 8.4.20` output.
#[test]
fn test_base64_decode_strict_mode() {
    let out = compile_and_run(
        r#"<?php
var_dump(base64_decode("SGVsbG8=", true));
var_dump(base64_decode("SGVsbG8", true));
var_dump(base64_decode("SGVs bG8=", true));
var_dump(base64_decode("SGVsbG8*", true));
var_dump(base64_decode("SGV=sbG8=", true));
var_dump(base64_decode("a", true));
var_dump(base64_decode("SGVsbG8==", true));
var_dump(base64_decode("A===", true));
var_dump(base64_decode("", true));
var_dump(base64_decode("==", true));
"#,
    );
    assert_eq!(
        out,
        concat!(
            "string(5) \"Hello\"\n",
            "string(5) \"Hello\"\n",
            "string(5) \"Hello\"\n",
            "bool(false)\n",
            "bool(false)\n",
            "bool(false)\n",
            "bool(false)\n",
            "bool(false)\n",
            "string(0) \"\"\n",
            "bool(false)\n",
        )
    );
}

/// Verifies `base64_decode()` through a case-insensitive and a namespaced call site.
///
/// PHP resolves an unqualified builtin call inside a namespace by falling back to the global
/// function table, and builtin names are case-insensitive; both spellings must reach the same
/// typed runtime target as the plain lowercase call.
#[test]
fn test_base64_decode_case_insensitive_and_namespaced() {
    let out = compile_and_run(
        r#"<?php
namespace App;
echo \BASE64_DECODE("SGVsbG8="), "|";
echo Base64_Decode("SGk="), "|";
var_dump(base64_decode("SGVsbG8*", true));
"#,
    );
    assert_eq!(out, "Hello|Hi|bool(false)\n");
}

/// Verifies `base64_decode()` over an input far past the 64 KiB bounded-scratch capacity.
///
/// A 160000-character payload cannot be served from `_concat_buf`, so `__rt_concat_reserve`
/// hands back an owned heap block instead; the decode must still round-trip exactly, and the
/// strict decoder must handle a `chunk_split()`-wrapped copy whose embedded newlines are
/// skipped rather than decoded.
#[test]
fn test_base64_decode_above_scratch_capacity() {
    let out = compile_and_run(
        r#"<?php
$raw = str_repeat("elephc-base64-bounded-scratch-", 4000);
$enc = base64_encode($raw);
echo strlen($enc), "|", strlen(base64_decode($enc)), "|";
echo (base64_decode($enc) === $raw ? "roundtrip-ok" : "roundtrip-bad"), "|";
$wrapped = chunk_split($enc, 76, "\n");
echo (base64_decode($wrapped, true) === $raw ? "wrapped-ok" : "wrapped-bad"), "|";
var_dump(base64_decode($wrapped . "*", true));
"#,
    );
    assert_eq!(
        out,
        "160000|120000|roundtrip-ok|wrapped-ok|bool(false)\n"
    );
}

/// Verifies `ctype_alpha()` returns `"1"` (truthy) for an all-alphabetic string "Hello".
#[test]
fn test_gzcompress_roundtrip() {
    // gzcompress() / gzuncompress() round-trip a string through system zlib.
    let out = compile_and_run(
        r#"<?php
$data = "repeat repeat repeat repeat repeat repeat";
$packed = gzcompress($data);
echo (strlen($packed) < strlen($data) ? "smaller" : "bigger");
echo "|";
echo (gzuncompress($packed) === $data ? "roundtrip-ok" : "roundtrip-fail");
"#,
    );
    assert_eq!(out, "smaller|roundtrip-ok");
}


/// Repeats gzuncompress so the boxed output must be reclaimed instead of exhausting the heap.
#[test]
fn test_gzuncompress_repeated_calls_release_the_output() {
    let out = compile_and_run(r#"<?php
$packed = gzcompress("hello");
$sum = 0;
for ($i = 0; $i < 2000; $i++) { $sum += strlen(gzuncompress($packed)); }
echo $sum;
"#);
    assert_eq!(out, "10000");
}

/// Verifies the constant-local one-argument gzip round-trip length fold and its fallbacks.
///
/// The compressed value must be produced once in the entry block from a literal; the optional
/// `max_length` and a runtime-built input must keep the real decompression path.
#[test]
fn test_gzip_literal_roundtrip_length_fold() {
    let out = compile_and_run_with_heap_debug(r#"<?php
$z = gzcompress("hello");
$d = gzdeflate("wörld");
echo strlen(gzuncompress($z)), "|";
echo strlen(gzinflate($d)), "|";
echo strlen(gzuncompress($z, 64)), "|";
$late = "hello" . $argc;
echo strlen(gzuncompress(gzcompress($late))), "|";
echo bin2hex(gzuncompress($z)) === bin2hex("hello") ? "hex-ok" : "hex-bad", "|";
echo "\n";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "5|6|5|6|hex-ok|\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies compiled PHP output for gzuncompress invalid is false.
#[test]
fn test_gzuncompress_invalid_is_false() {
    // gzuncompress() of non-zlib data returns false.
    let out = compile_and_run(
        r#"<?php echo gzuncompress("this is not zlib data") === false ? "false" : "ok";"#,
    );
    assert_eq!(out, "false");
}

/// Verifies compiled PHP output for gzdeflate gzinflate roundtrip.
#[test]
fn test_gzdeflate_gzinflate_roundtrip() {
    // gzdeflate() / gzinflate() round-trip a string through raw DEFLATE.
    let out = compile_and_run(
        r#"<?php
$data = str_repeat("raw deflate raw deflate ", 16);
$packed = gzdeflate($data);
echo (strlen($packed) < strlen($data) ? "smaller" : "bigger");
echo "|";
echo (gzinflate($packed) === $data ? "roundtrip-ok" : "roundtrip-fail");
"#,
    );
    assert_eq!(out, "smaller|roundtrip-ok");
}

/// Verifies compiled PHP output for gzinflate invalid is false.
#[test]
fn test_gzinflate_invalid_is_false() {
    // gzinflate() of data that is not raw DEFLATE returns false.
    let out = compile_and_run(
        r#"<?php echo gzinflate("this is not deflate data") === false ? "false" : "ok";"#,
    );
    assert_eq!(out, "false");
}

/// Verifies compiled PHP output for gzinflate decodes zlib deflate filter.
#[test]
fn test_gzinflate_decodes_zlib_deflate_filter() {
    // gzinflate() decodes the raw DEFLATE produced by the zlib.deflate stream
    // filter — the two zlib features agree on the wire format.
    let out = compile_and_run(
        r#"<?php
$data = str_repeat("filter and builtin agree. ", 20);
$w = fopen("filtered.bin", "w");
stream_filter_append($w, "zlib.deflate", STREAM_FILTER_WRITE);
fwrite($w, $data);
fclose($w);
echo (gzinflate(file_get_contents("filtered.bin")) === $data ? "decoded-ok" : "FAIL");
"#,
    );
    assert_eq!(out, "decoded-ok");
}

/// Verifies compiled PHP output for gz builtins case insensitive.
#[test]
fn test_gz_builtins_case_insensitive() {
    // PHP builtin names are case-insensitive.
    let out = compile_and_run(
        r#"<?php $s = "case test case test"; echo GZINFLATE(GzDeflate($s)) === $s ? "ci-ok" : "FAIL";"#,
    );
    assert_eq!(out, "ci-ok");
}

/// Verifies compiled PHP output for ctype alpha true.
#[test]
fn test_ctype_alpha_true() {
    let out = compile_and_run(r#"<?php echo ctype_alpha("Hello");"#);
    assert_eq!(out, "1");
}

/// Verifies `ctype_alpha()` returns `""` (empty/falsy) for a string containing digits "Hello123".
#[test]
fn test_ctype_alpha_false() {
    let out = compile_and_run(r#"<?php echo ctype_alpha("Hello123");"#);
    assert_eq!(out, "");
}

/// Verifies `ctype_digit()` returns `"1"` (truthy) for an all-digit string "12345".
#[test]
fn test_ctype_digit_true() {
    let out = compile_and_run(r#"<?php echo ctype_digit("12345");"#);
    assert_eq!(out, "1");
}

/// Verifies `ctype_digit()` returns `""` (empty/falsy) for a string containing letters "123abc".
#[test]
fn test_ctype_digit_false() {
    let out = compile_and_run(r#"<?php echo ctype_digit("123abc");"#);
    assert_eq!(out, "");
}

/// Verifies `ctype_alnum()` returns `"1"` (truthy) for an alphanumeric string "Hello123".
#[test]
fn test_ctype_alnum_true() {
    let out = compile_and_run(r#"<?php echo ctype_alnum("Hello123");"#);
    assert_eq!(out, "1");
}

/// Verifies `ctype_alnum()` returns `""` (empty/falsy) for a string containing a space "Hello 123".
#[test]
fn test_ctype_alnum_false() {
    let out = compile_and_run(r#"<?php echo ctype_alnum("Hello 123");"#);
    assert_eq!(out, "");
}

/// Verifies `ctype_space()` returns `"1"` (truthy) for a string containing only whitespace characters.
#[test]
fn test_ctype_space_true() {
    let out = compile_and_run("<?php echo ctype_space(\" \\t\\n\");");
    assert_eq!(out, "1");
}

/// Verifies `ctype_space()` returns `""` (empty/falsy) for a non-whitespace alphabetic string.
#[test]
fn test_ctype_space_false() {
    let out = compile_and_run(r#"<?php echo ctype_space("hello");"#);
    assert_eq!(out, "");
}

// --- sprintf / printf ---

/// Verifies `sprintf()` with `%x` format produces lowercase hex output for decimal 255.
#[test]
fn test_sprintf_hex() {
    let out = compile_and_run(r#"<?php echo sprintf("%x", 255);"#);
    assert_eq!(out, "ff");
}

// --- long2ip ---

/// Verifies compiled PHP output for long2ip private address.
#[test]
fn test_long2ip_private_address() {
    let out = compile_and_run(r#"<?php echo long2ip(3232235777);"#);
    assert_eq!(out, "192.168.1.1");
}

/// Verifies compiled PHP output for long2ip loopback.
#[test]
fn test_long2ip_loopback() {
    let out = compile_and_run(r#"<?php echo long2ip(2130706433);"#);
    assert_eq!(out, "127.0.0.1");
}

/// Verifies compiled PHP output for long2ip zero and broadcast.
#[test]
fn test_long2ip_zero_and_broadcast() {
    let out = compile_and_run(r#"<?php echo long2ip(0) . "|" . long2ip(4294967295);"#);
    assert_eq!(out, "0.0.0.0|255.255.255.255");
}

// --- ip2long ---

/// Verifies compiled PHP output for ip2long valid addresses.
#[test]
fn test_ip2long_valid_addresses() {
    let out = compile_and_run(
        r#"<?php echo ip2long("192.168.1.1") . "|" . ip2long("0.0.0.0") . "|" . ip2long("255.255.255.255");"#,
    );
    assert_eq!(out, "3232235777|0|4294967295");
}

/// Verifies compiled PHP output for ip2long rejects invalid.
#[test]
fn test_ip2long_rejects_invalid() {
    let out = compile_and_run(
        r#"<?php
echo ip2long("not.an.ip") === false ? "a" : "A";
echo ip2long("1.2.3") === false ? "b" : "B";
echo ip2long("256.0.0.1") === false ? "c" : "C";
echo ip2long("1.2.3.4.5") === false ? "d" : "D";
"#,
    );
    assert_eq!(out, "abcd");
}

// --- inet_ntop / inet_pton ---

/// Verifies compiled PHP output for inet ntop ipv4.
#[test]
fn test_inet_ntop_ipv4() {
    let out = compile_and_run(r#"<?php echo inet_ntop(chr(192) . chr(168) . chr(0) . chr(1));"#);
    assert_eq!(out, "192.168.0.1");
}

/// Verifies compiled PHP output for inet ntop loopback.
#[test]
fn test_inet_ntop_loopback() {
    let out = compile_and_run(r#"<?php echo inet_ntop(chr(127) . chr(0) . chr(0) . chr(1));"#);
    assert_eq!(out, "127.0.0.1");
}

/// Verifies compiled PHP output for inet ntop rejects wrong length.
#[test]
fn test_inet_ntop_rejects_wrong_length() {
    let out = compile_and_run(r#"<?php var_dump(inet_ntop("xx"));"#);
    assert_eq!(out, "bool(false)\n");
}

/// Verifies compiled PHP output for inet pton valid and invalid.
#[test]
fn test_inet_pton_valid_and_invalid() {
    let out = compile_and_run(
        r#"<?php
echo inet_pton("1.2.3.4") === false ? "F" : "S";
echo inet_pton("nonsense") === false ? "F" : "S";
"#,
    );
    assert_eq!(out, "SF");
}

/// EC-11 (#506): htmlspecialchars()/htmlentities() accept the optional ENT_* flags argument
/// (the common `htmlspecialchars($s, ENT_QUOTES)` form) and the ENT_* constants resolve to their
/// PHP values. Byte-parity vs PHP 8.5 for ENT_QUOTES escaping (the runtime applies ENT_QUOTES).
#[test]
fn test_htmlspecialchars_ent_flags() {
    assert_eq!(
        compile_and_run("<?php echo htmlspecialchars('<b> & x', ENT_QUOTES), '|', htmlentities('<y>', ENT_QUOTES), '|', (ENT_QUOTES + ENT_HTML5);"),
        "&lt;b&gt; &amp; x|&lt;y&gt;|51"
    );
}

/// Verifies `htmlspecialchars()`'s fourth parameter, `$double_encode`, on both backends.
///
/// `true` re-encodes every `&`; `false` keeps each character reference the doctype considers
/// valid: HTML 4.01 names (case-sensitive, no `&apos;`), `&#…;`/`&#x…;` up to U+10FFFF, and under
/// `ENT_XML1` only the five XML names. Laravel's `e()` passes the flag positionally on every Blade
/// `{{ }}`, and the four-argument call stopped EIR lowering (and fataled inside `eval()`).
///
/// Reference value captured from php 8.5.10.
#[test]
fn test_htmlspecialchars_double_encode_parameter() {
    let out = compile_and_run(
        r#"<?php
function e($value, $doubleEncode = true) {
    return htmlspecialchars($value ?? '', ENT_QUOTES | ENT_SUBSTITUTE, 'UTF-8', $doubleEncode);
}
$s = "&apos; &nbsp; &foo; &#39; &#x27; &#xZZ; &#1114111; &#1114112; &# &#; &amp &AMP; &Eacute; <b>\"q\"</b> 'x' &";
echo e($s), "\n";
echo e($s, false), "\n";
echo htmlspecialchars("&apos; &amp; &nbsp;", ENT_QUOTES | ENT_XML1, 'UTF-8', false), "\n";
echo htmlspecialchars("&apos; &nbsp;", ENT_QUOTES | ENT_XHTML, 'UTF-8', false), "\n";
echo eval('return htmlspecialchars("&nbsp; &foo; <i>", ENT_QUOTES, "UTF-8", false);'), "\n";
echo eval('return htmlspecialchars("&nbsp; <i>", ENT_QUOTES, "UTF-8", true);'), "\n";
"#,
    );
    assert_eq!(
        out,
        concat!(
            "&amp;apos; &amp;nbsp; &amp;foo; &amp;#39; &amp;#x27; &amp;#xZZ; &amp;#1114111; ",
            "&amp;#1114112; &amp;# &amp;#; &amp;amp &amp;AMP; &amp;Eacute; ",
            "&lt;b&gt;&quot;q&quot;&lt;/b&gt; &#039;x&#039; &amp;\n",
            "&amp;apos; &nbsp; &amp;foo; &#39; &#x27; &amp;#xZZ; &#1114111; &amp;#1114112; ",
            "&amp;# &amp;#; &amp;amp &amp;AMP; &Eacute; &lt;b&gt;&quot;q&quot;&lt;/b&gt; ",
            "&#039;x&#039; &amp;\n",
            "&apos; &amp; &amp;nbsp;\n",
            "&apos; &nbsp;\n",
            "&nbsp; &amp;foo; &lt;i&gt;\n",
            "&amp;nbsp; &lt;i&gt;\n",
        )
    );
}

/// Regression: an uncoercible (array) subject must be reported against the builtin that was
/// actually called. `htmlentities()` previously reported "htmlspecialchars string coercion ..."
/// from the shared `lower_html_escape` emitter; the checker now refuses the array first, in
/// php's own TypeError wording, and that message must name htmlentities just the same.
#[test]
fn test_htmlentities_coercion_error_names_htmlentities() {
    let dir = make_cli_test_dir("elephc_htmlentities_diag");
    let php_path = dir.join("main.php");
    fs::write(&php_path, "<?php echo htmlentities([1, 2]);").unwrap();

    let output = elephc_cli_command(&dir)
        .arg(&php_path)
        .output()
        .expect("failed to run elephc CLI");
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        !output.status.success(),
        "expected the compile to fail on an array subject, got success; stderr={stderr}"
    );
    assert!(
        stderr.contains("htmlentities(): Argument #1 ($string) must be of type string, array given"),
        "coercion diagnostic must name htmlentities, got stderr={stderr}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Verifies `bin2hex()` of a 100 KB payload — whose 200 KB hexadecimal expansion cannot fit the
/// shared 64 KiB concat scratch buffer — produces the full correct result instead of writing past
/// the scratch end into the adjacent BSS globals (concat-scratch overflow regression).
#[test]
fn test_bin2hex_result_larger_than_concat_scratch() {
    let out = compile_and_run(
        r#"<?php
$s = str_repeat("\x00\x11\xfe", 40000);
$h = bin2hex($s);
echo strlen($h), "|", substr($h, 0, 6), "|", substr($h, -6);
"#,
    );
    assert_eq!(out, "240000|0011fe|0011fe");
}

/// Verifies `base64_encode()` / `base64_decode()` round-trip a payload whose encoding exceeds the
/// 64 KiB concat scratch buffer, so both directions take the heap fallback and stay byte-exact.
#[test]
fn test_base64_roundtrip_larger_than_concat_scratch() {
    let out = compile_and_run(
        r#"<?php
$s = str_repeat("elephc", 20000);
$e = base64_encode($s);
$d = base64_decode($e);
echo strlen($e), "|", substr($e, 0, 8), "|", strlen($d), "|", ($d === $s ? "same" : "DIFF");
"#,
    );
    assert_eq!(out, "160000|ZWxlcGhj|120000|same");
}

/// Verifies `urlencode()` of a payload whose worst-case 3x percent-encoded expansion exceeds the
/// 64 KiB concat scratch buffer keeps every escape intact through the heap fallback.
#[test]
fn test_urlencode_result_larger_than_concat_scratch() {
    let out = compile_and_run(
        r#"<?php
$s = str_repeat("%~", 30000);
$e = urlencode($s);
echo strlen($e), "|", substr($e, 0, 6), "|", substr($e, -6);
"#,
    );
    assert_eq!(out, "180000|%25%7E|%25%7E");
}

/// Verifies `hex2bin()` decoding a hexadecimal string longer than the 64 KiB concat scratch
/// buffer still produces the exact binary payload.
#[test]
fn test_hex2bin_input_larger_than_concat_scratch() {
    let out = compile_and_run(
        r#"<?php
$h = str_repeat("41", 70000);
$b = hex2bin($h);
echo strlen($b), "|", substr($b, 0, 3), "|", substr($b, -3);
"#,
    );
    assert_eq!(out, "70000|AAA|AAA");
}

/// Verifies `rawurlencode()` of a payload whose worst-case 3x percent-encoded expansion exceeds
/// the 64 KiB concat scratch buffer keeps every RFC 3986 escape intact through the heap fallback.
#[test]
fn test_rawurlencode_result_larger_than_concat_scratch() {
    let out = compile_and_run(
        r#"<?php
$e = rawurlencode(str_repeat("%~ ", 30000));
echo strlen($e), "|", substr($e, 0, 9), "|", substr($e, -9);
"#,
    );
    assert_eq!(out, "210000|%25~%20%2|20%25~%20");
}

/// Verifies `urldecode()` of a percent-encoded payload longer than the 64 KiB concat scratch
/// buffer decodes every escape through the heap fallback.
#[test]
fn test_urldecode_input_larger_than_concat_scratch() {
    let out = compile_and_run(
        r#"<?php
$u = urldecode(str_repeat("%41+", 30000));
echo strlen($u), "|", substr($u, 0, 4), "|", substr($u, -4);
"#,
    );
    assert_eq!(out, "60000|A A |A A ");
}

/// Verifies `preg_quote()` escapes exactly php's PCRE metacharacter set.
///
/// The expected text is what `php -n` prints for the same input. Note the two bytes that are
/// deliberately NOT escaped here: `/` is a metacharacter only when it is the delimiter, and `~`
/// never is.
#[test]
fn test_preg_quote() {
    let out = compile_and_run(
        r#"<?php echo preg_quote("a.b\\c+d*e?f[g^h]i\$j(k)l{m}n=o!p>q<r|s:t-u#v/w~x");"#,
    );
    assert_eq!(
        out,
        r#"a\.b\\c\+d\*e\?f\[g\^h\]i\$j\(k\)l\{m\}n\=o\!p\>q\<r\|s\:t\-u\#v/w~x"#
    );
}

/// Verifies the optional delimiter is escaped on top of the metacharacter set, and that only its
/// FIRST byte participates -- php escapes `a` and not `b` when handed the delimiter `"ab"`.
#[test]
fn test_preg_quote_delimiter() {
    let out = compile_and_run(
        r#"<?php echo preg_quote("a/b", "/"), "|", preg_quote("a~b", "~"), "|",
             preg_quote("a.b", "ab"), "|", preg_quote("a.b", "."), "|", preg_quote("////", "/");"#,
    );
    assert_eq!(out, r#"a\/b|a\~b|\a\.b|a\.b|\/\/\/\/"#);
}

/// Verifies an omitted, null, and empty delimiter all behave identically, which is why the
/// runtime carries no separate presence flag.
#[test]
fn test_preg_quote_absent_null_and_empty_delimiter_agree() {
    let out = compile_and_run(
        r#"<?php echo preg_quote("a.b"), "|", preg_quote("a.b", null), "|", preg_quote("a.b", "");"#,
    );
    assert_eq!(out, r#"a\.b|a\.b|a\.b"#);
}

/// Verifies NUL is spelled as the four-character sequence `\000`, php's one escape that is not
/// simply a backslash-prefixed byte.
#[test]
fn test_preg_quote_nul_becomes_four_characters() {
    let out = compile_and_run(
        r#"<?php echo bin2hex(preg_quote("a\0b")), "|", bin2hex(preg_quote("\0"));"#,
    );
    assert_eq!(out, "615c30303062|5c303030");
}

/// Verifies an empty subject and a subject with nothing to escape pass through untouched.
#[test]
fn test_preg_quote_empty_and_plain() {
    let out = compile_and_run(
        r#"<?php echo "|", preg_quote(""), "|", preg_quote("no specials here"), "|";"#,
    );
    assert_eq!(out, "||no specials here|");
}

/// Verifies `preg_quote()` resolves through case-insensitive and namespaced call forms.
#[test]
fn test_preg_quote_case_insensitive_and_namespaced() {
    let out = compile_and_run(r#"<?php echo Preg_Quote("A.B"), "|", \preg_quote("C*D");"#);
    assert_eq!(out, "A\\.B|C\\*D");
}

/// Sweeps every byte `1..=255` and pins the digest `php -n` produces for the same sweep.
///
/// A per-character assertion would restate the implementation; a digest of the whole sweep
/// fails on any single wrong byte and cannot be satisfied by copying the escape table.
#[test]
fn test_preg_quote_matches_php_over_every_byte() {
    let out = compile_and_run(
        r#"<?php
$sweep = "";
for ($i = 1; $i < 256; $i++) {
    $sweep .= chr($i);
}
$quoted = preg_quote($sweep);
echo strlen($quoted), "|", md5($quoted);"#,
    );
    assert_eq!(out, "276|b80e12d7dd7f7bc4f2d22ae99551b95f");
}

/// Verifies a result whose worst-case 4x expansion exceeds the 64 KiB concat scratch buffer
/// keeps every escape intact through the bounded heap fallback.
#[test]
fn test_preg_quote_result_larger_than_concat_scratch() {
    let out = compile_and_run(
        r#"<?php
$big = str_repeat("a.b/", 20000);
$quoted = preg_quote($big, "/");
echo strlen($quoted), "|", md5($quoted);"#,
    );
    assert_eq!(out, "120000|64aa0923eb317d6813d6f05b097b9187");
}

/// Verifies `quotemeta()` escapes every php-src metacharacter and leaves other bytes alone.
#[test]
fn test_quotemeta() {
    let out = compile_and_run(
        r#"<?php echo quotemeta("Hello world. (can you hear me?) [yes] \$5 + 3 * 2 = 11 \\ ^end");"#,
    );
    assert_eq!(
        out,
        r#"Hello world\. \(can you hear me\?\) \[yes\] \$5 \+ 3 \* 2 = 11 \\ \^end"#
    );
}

/// Verifies `quotemeta()` returns an empty string unchanged and passes non-metacharacters through.
#[test]
fn test_quotemeta_empty_and_plain() {
    let out = compile_and_run(
        r#"<?php echo "|", quotemeta(""), "|", quotemeta("no specials here"), "|";"#,
    );
    assert_eq!(out, "||no specials here|");
}

/// Verifies `quotemeta()` resolves through case-insensitive and namespaced call forms.
#[test]
fn test_quotemeta_case_insensitive_and_namespaced() {
    let out = compile_and_run(r#"<?php echo QuoteMeta("A.B"), "|", \quotemeta("C*D");"#);
    assert_eq!(out, "A\\.B|C\\*D");
}

/// Verifies `quotemeta()` of a payload whose worst-case 2x expansion exceeds the 64 KiB concat
/// scratch buffer keeps every escape intact through the bounded heap fallback.
#[test]
fn test_quotemeta_result_larger_than_concat_scratch() {
    let out = compile_and_run(
        r#"<?php
$q = quotemeta(str_repeat("a.b(c)", 20000));
echo strlen($q), "|", substr($q, 0, 10), "|", substr($q, -10);
"#,
    );
    assert_eq!(out, "180000|a\\.b\\(c\\)a|)a\\.b\\(c\\)");
}

/// Verifies `chunk_split()` appends the separator after every chunk, including the trailing
/// partial one, and reproduces php-src's lone-separator result for an empty subject.
#[test]
fn test_chunk_split() {
    let out = compile_and_run(
        r#"<?php
echo chunk_split("abcdefgh", 3, "-"), "|";
echo chunk_split("abcdef", 3, "-"), "|";
echo chunk_split("", 3, "-"), "|";
echo chunk_split("ab", 5, "|");
"#,
    );
    assert_eq!(out, "abc-def-gh-|abc-def-|-|ab|");
}

/// Verifies `chunk_split()` defaults to 76-byte chunks joined by CRLF and accepts an empty
/// separator without inserting anything.
#[test]
fn test_chunk_split_defaults_and_empty_separator() {
    let out = compile_and_run(
        r#"<?php
echo bin2hex(chunk_split("abc")), "|", chunk_split("abcdefgh", 3, "");
"#,
    );
    assert_eq!(out, "6162630d0a|abcdefgh");
}

/// Verifies `chunk_split()` resolves through case-insensitive and namespaced call forms.
#[test]
fn test_chunk_split_case_insensitive_and_namespaced() {
    let out = compile_and_run(
        r#"<?php echo Chunk_Split("xyz", 1, "."), "|", \chunk_split("xyz", 2, ".");"#,
    );
    assert_eq!(out, "x.y.z.|xy.z.");
}

/// Verifies `chunk_split()` raises php-src's `ValueError` for a non-positive `$length`.
#[test]
fn test_chunk_split_non_positive_length_throws() {
    let out = compile_and_run(
        r#"<?php
try { chunk_split("ab", 0, "|"); } catch (\ValueError $e) { echo $e->getMessage(), "\n"; }
try { chunk_split("ab", -1, "|"); } catch (\ValueError $e) { echo $e->getMessage(); }
"#,
    );
    assert_eq!(
        out,
        "chunk_split(): Argument #2 ($length) must be greater than 0\nchunk_split(): Argument #2 ($length) must be greater than 0"
    );
}

/// Verifies `chunk_split()` of a result larger than the 64 KiB concat scratch buffer keeps
/// every chunk boundary intact through the bounded heap fallback.
#[test]
fn test_chunk_split_result_larger_than_concat_scratch() {
    let out = compile_and_run(
        r#"<?php
$s = chunk_split(str_repeat("A", 80000), 40, "==");
echo strlen($s), "|", substr($s, 38, 6), "|", substr($s, -5);
"#,
    );
    assert_eq!(out, "84000|AA==AA|AAA==");
}

/// Verifies `str_word_count()` counts php-src's words and returns them as a plain list,
/// including the apostrophe-joined form and the empty-subject shortcuts.
#[test]
fn test_str_word_count() {
    let out = compile_and_run(
        r#"<?php
echo str_word_count("Hello friend, you're looking          good today!"), "|";
echo implode(",", str_word_count("Hello friend, you're looking good today!", 1)), "|";
echo str_word_count(""), "|", count(str_word_count("", 1));
"#,
    );
    assert_eq!(out, "6|Hello,friend,you're,looking,good,today|0|0");
}

/// Verifies `str_word_count()` format 2 keys every word by its byte offset in the subject.
#[test]
fn test_str_word_count_offset_map() {
    let out = compile_and_run(
        r#"<?php
foreach (str_word_count("Hello friend, you're here", 2) as $offset => $word) { echo $offset, ":", $word, " "; }
"#,
    );
    assert_eq!(out, "0:Hello 6:friend 14:you're 21:here ");
}

/// Verifies `str_word_count()` honours the extra `$characters` alphabet and php-src's rule
/// that a leading `'`/`-` and a trailing `-` are dropped unless the list re-admits them.
#[test]
fn test_str_word_count_characters_and_boundaries() {
    let out = compile_and_run(
        r#"<?php
echo implode(",", str_word_count("fri3nd", 1)), "|";
echo implode(",", str_word_count("fri3nd", 1, "3")), "|";
echo implode(",", str_word_count("-abc-", 1)), "|";
echo implode(",", str_word_count("-abc-", 1, "-")), "|";
echo implode(",", str_word_count("'abc'", 1)), "|";
echo implode(",", str_word_count("a-b'c", 1));
"#,
    );
    assert_eq!(out, "fri,nd|fri3nd|abc|-abc-|abc'|a-b'c");
}

/// Verifies `str_word_count()` resolves through case-insensitive, namespaced, and named
/// argument call forms.
#[test]
fn test_str_word_count_case_insensitive_and_named() {
    let out = compile_and_run(
        r#"<?php echo Str_Word_Count("a b c"), "|", \str_word_count("a b c"), "|", str_word_count(string: "a b", format: 1)[1];"#,
    );
    assert_eq!(out, "3|3|b");
}

/// Verifies `str_word_count()` raises php-src's `ValueError` for a `$format` outside 0..2.
#[test]
fn test_str_word_count_invalid_format_throws() {
    let out = compile_and_run(
        r#"<?php
try { str_word_count("ab", 3); } catch (\ValueError $e) { echo $e->getMessage(), "\n"; }
try { str_word_count("ab", -1); } catch (\ValueError $e) { echo $e->getMessage(); }
"#,
    );
    assert_eq!(
        out,
        "str_word_count(): Argument #2 ($format) must be a valid format value\nstr_word_count(): Argument #2 ($format) must be a valid format value"
    );
}

/// Verifies `str_word_count()` format 1 keeps growing its result array well past the initial
/// capacity, so the appended words survive every reallocation.
#[test]
fn test_str_word_count_list_grows_past_initial_capacity() {
    let out = compile_and_run(
        r#"<?php
$words = str_word_count(str_repeat("alpha beta ", 8000), 1);
echo count($words), "|", $words[0], "|", $words[15999];
"#,
    );
    assert_eq!(out, "16000|alpha|beta");
}

/// Verifies `count_chars()` returns the used-byte tally for mode 1 and the used / unused byte
/// lists for modes 3 and 4.
#[test]
fn test_count_chars_modes() {
    let out = compile_and_run(
        r#"<?php
$used = count_chars("hello world", 1);
foreach ($used as $byte => $count) { echo $byte, "=", $count, " "; }
echo "|", count_chars("hello world", 3), "|", strlen(count_chars("hello world", 4));
"#,
    );
    assert_eq!(
        out,
        "32=1 100=1 101=1 104=1 108=3 111=2 114=1 119=1 | dehlorw|248"
    );
}

/// Verifies `count_chars()` mode 0 (and the omitted default) tallies all 256 byte values while
/// mode 2 keeps only the ones the subject never uses.
#[test]
fn test_count_chars_full_and_unused_tallies() {
    let out = compile_and_run(
        r#"<?php
$all = count_chars("aab", 0);
$unused = count_chars("aab", 2);
$default = count_chars("aab");
echo count($all), "|", $all[97], "|", $all[98], "|", $all[0], "|";
echo count($unused), "|", $unused[0], "|", (isset($unused[97]) ? "y" : "n"), "|";
echo count($default), "|", $default[97];
"#,
    );
    assert_eq!(out, "256|2|1|0|254|0|n|256|2");
}

/// Verifies `count_chars()` returns php-src's empty results for an empty subject.
#[test]
fn test_count_chars_empty_subject() {
    let out = compile_and_run(
        r#"<?php
echo count(count_chars("", 1)), "|", strlen(count_chars("", 3)), "|", strlen(count_chars("", 4)), "|", count(count_chars("", 2));
"#,
    );
    assert_eq!(out, "0|0|256|256");
}

/// Verifies `count_chars()` resolves through case-insensitive, namespaced, and named argument
/// call forms.
#[test]
fn test_count_chars_case_insensitive_and_named() {
    let out = compile_and_run(
        r#"<?php echo Count_Chars("abc", 3), "|", \count_chars("cba", 3), "|", count_chars(string: "zya", mode: 3), "|", count(count_chars(string: "aab", mode: 1));"#,
    );
    assert_eq!(out, "abc|abc|ayz|2");
}

/// Verifies `count_chars()` raises php-src's `ValueError` for a `$mode` outside 0..4.
#[test]
fn test_count_chars_invalid_mode_throws() {
    let out = compile_and_run(
        r#"<?php
try { count_chars("ab", 5); } catch (\ValueError $e) { echo $e->getMessage(), "\n"; }
try { count_chars("ab", -1); } catch (\ValueError $e) { echo $e->getMessage(); }
"#,
    );
    assert_eq!(
        out,
        "count_chars(): Argument #2 ($mode) must be between 0 and 4 (inclusive)\ncount_chars(): Argument #2 ($mode) must be between 0 and 4 (inclusive)"
    );
}

/// Verifies `strtr()` replacement pairs apply longest-match-first in one left-to-right pass
/// with no re-substitution of already replaced text.
#[test]
fn test_strtr_replacement_pairs() {
    let out = compile_and_run(
        r#"<?php
echo strtr("foo bar", ["foo"=>"bar","bar"=>"baz"]), "|";
echo strtr("hi all, I said hello", ["hello"=>"hi","hi"=>"hello"]), "|";
echo strtr("abc", ["a"=>"b","ab"=>"X"]), "|";
echo strtr("abcabc", ["abc"=>"x","bca"=>"y"]), "|";
echo strtr("aXbXc", ["X"=>"","b"=>"BB"]);
"#,
    );
    assert_eq!(out, "bar baz|hello all, I said hi|Xc|xx|aBBc");
}

/// Verifies pair values use PHP's runtime string coercion when the hash stores boxed values.
#[test]
fn test_strtr_replacement_pairs_coerce_mixed_values() {
    let out = compile_and_run(
        r#"<?php
$pairs = ["int" => 7, "string" => "ok", "null" => null, "bool" => true];
echo strtr("int|string|null|bool", $pairs);
"#,
    );
    assert_eq!(out, "7|ok||1");
}

/// Verifies a statically typed pair array of ints, floats, bools and objects spells each value as
/// php does, and that an object's `__toString()` runs once per pair, not once per match.
#[test]
fn test_strtr_replacement_pairs_coerce_typed_values_once() {
    let out = compile_and_run(
        r#"<?php
class S { function __toString(): string { echo "[ts]"; return "OBJ"; } }
echo strtr("a-b", ["a" => 5, "b" => 6]), "\n";
echo strtr("a-b", ["a" => 1.5, "b" => 2.5]), "\n";
echo strtr("a-b", ["a" => true, "b" => false]), "\n";
function f(array $p) { return strtr("a-a-a", $p); }
echo f(["a" => 7]), "\n";
echo f(["a" => new S]), "\n";
$p = ["x" => new S];
echo strtr("xxx", $p), "\n";
"#,
    );
    assert_eq!(out, "5-6\n1.5-2.5\n1-\n7-7-7\n[ts]OBJ-OBJ-OBJ\n[ts]OBJOBJOBJ\n");
}

/// Verifies `strtr()` skips keys longer than the subject, matches numeric-string and integer
/// keys through their decimal spelling, and returns the subject for an empty pair list.
#[test]
fn test_strtr_key_edge_cases() {
    let out = compile_and_run(
        r#"<?php
echo strtr("abc", ["abcd"=>"X"]), "|";
echo strtr("12345", [1=>"one", 23=>"two-three"]), "|";
echo strtr("0a1", ["0"=>"zero","1"=>"one"]), "|";
echo strtr("abc", []), "|";
echo strtr("abc", ["a","b"]);
"#,
    );
    assert_eq!(out, "abc|onetwo-three45|zeroaone|abc|abc");
}

/// Verifies the three-argument `strtr()` byte translation truncates to the shorter list, never
/// re-translates an already written byte, and lets a later pair win for the same source byte.
#[test]
fn test_strtr_pairwise() {
    let out = compile_and_run(
        r#"<?php
echo strtr("abcd", "abc", "xy"), "|";
echo strtr("abcd", "ab", "xyz"), "|";
echo strtr("abcd", "", ""), "|";
echo strtr("aab", "ab", "ba"), "|";
echo strtr("a", "aa", "xy");
"#,
    );
    assert_eq!(out, "xycd|xycd|abcd|bba|y");
}

/// Verifies `strtr()` resolves through case-insensitive, namespaced, and named argument call
/// forms in both of its shapes.
#[test]
fn test_strtr_case_insensitive_and_named() {
    let out = compile_and_run(
        r#"<?php $map = ["b"=>"B"]; echo StrTr("abc", "abc", "xyz"), "|", \strtr("abc", ["a"=>"1"]), "|", strtr(string: "abc", from: $map), "|", strtr(string: "abc", from: "ab", to: "xy");"#,
    );
    assert_eq!(out, "xyz|1bc|aBc|xyc");
}

/// Verifies a `strtr()` result far larger than the 64 KiB concat scratch buffer stays intact
/// through the bounded heap fallback.
#[test]
fn test_strtr_result_larger_than_concat_scratch() {
    let out = compile_and_run(
        r#"<?php
$out = strtr(str_repeat("ab", 50000), ["ab" => "cdef"]);
echo strlen($out), "|", substr($out, 0, 8), "|", substr($out, -8);
"#,
    );
    assert_eq!(out, "200000|cdefcdef|cdefcdef");
}

/// Verifies `quoted_printable_encode()` escapes exactly the byte classes php-src escapes.
///
/// Control bytes, `0x7F`, high-bit bytes, and `=` itself always become `=XX`; ordinary
/// printable ASCII is copied through. A TRAILING space stays a literal space (php-src only
/// escapes a space that is directly followed by a `CR`), while a trailing tab is a control
/// byte and always becomes `=09`. Expected values are verbatim `LC_ALL=C php` 8.4.20 output.
#[test]
fn test_quoted_printable_encode_escapes_php_byte_classes() {
    let out = compile_and_run(
        r#"<?php
echo quoted_printable_encode("Hello, World!"), "|";
echo quoted_printable_encode(""), "|";
echo quoted_printable_encode("a=b=c"), "|";
echo quoted_printable_encode("caf\xC3\xA9"), "|";
echo quoted_printable_encode("\x00\x01\x1F\x7F\x80"), "|";
echo quoted_printable_encode("a\tb"), "|";
echo quoted_printable_encode("a "), "|";
echo quoted_printable_encode("a\t");
"#,
    );
    assert_eq!(
        out,
        "Hello, World!||a=3Db=3Dc|caf=C3=A9|=00=01=1F=7F=80|a=09b|a |a=09"
    );
}

/// Verifies `quoted_printable_encode()` line-ending handling.
///
/// An embedded `CRLF` is a hard line break and is copied through unchanged, but a lone `CR`
/// or `LF` is an ordinary control byte and becomes `=0D`/`=0A`. A space directly before a
/// `CRLF` is escaped so transport cannot strip it. Expected values are verbatim
/// `LC_ALL=C php` 8.4.20 output.
#[test]
fn test_quoted_printable_encode_line_endings() {
    let out = compile_and_run(
        r#"<?php
echo bin2hex(quoted_printable_encode("a \r\nb")), "|";
echo bin2hex(quoted_printable_encode("a\r\nb")), "|";
echo bin2hex(quoted_printable_encode("a\nb")), "|";
echo bin2hex(quoted_printable_encode("a\rb")), "|";
echo bin2hex(quoted_printable_encode("line1\r\nline2\r\n"));
"#,
    );
    assert_eq!(
        out,
        "613d32300d0a62|610d0a62|613d304162|613d304462|6c696e65310d0a6c696e65320d0a"
    );
}

/// Verifies the 76-character soft line break: 75 columns of payload followed by a trailing `=`
/// and a `CRLF`.
///
/// A 75-byte line is emitted whole; the 76th byte moves to a new line behind `=\r\n`
/// (`...61 3d 0d 0a 61`). 30 `=` characters encode to 93 bytes — more than php-src's own
/// `3 * length` allocation bound, which is why the runtime reserves `4 * len + 8`. The last
/// two cases pin php-src's UTF-8 lookahead allowance: a 2-byte lead breaks one column earlier
/// than an ASCII escape and a 3-byte lead two columns earlier, so a character is never split
/// across the fold. Expected values are verbatim `LC_ALL=C php` 8.4.20 output.
#[test]
fn test_quoted_printable_encode_soft_line_breaks() {
    let out = compile_and_run(
        r#"<?php
echo strlen(quoted_printable_encode(str_repeat("a", 75))), "|";
echo bin2hex(quoted_printable_encode(str_repeat("a", 76))), "|";
echo strlen(quoted_printable_encode(str_repeat("=", 30))), "|";
echo bin2hex(quoted_printable_encode(str_repeat("a", 74) . "\xC3\xA9")), "|";
echo bin2hex(quoted_printable_encode(str_repeat("a", 73) . "\xE2\x82\xAC"));
"#,
    );
    assert_eq!(
        out,
        concat!(
            "75|6161616161616161616161616161616161616161616161616161616161616161616161616",
            "1616161616161616161616161616161616161616161616161616161616161616161616161616",
            "13d0d0a61|93|616161616161616161616161616161616161616161616161616161616161616",
            "1616161616161616161616161616161616161616161616161616161616161616161616161616",
            "1616161613d0d0a3d43333d4139|616161616161616161616161616161616161616161616161",
            "6161616161616161616161616161616161616161616161616161616161616161616161616161",
            "61616161616161616161613d0d0a3d45323d38323d4143",
        )
    );
}

/// Verifies `quoted_printable_encode()` through case-insensitive, namespaced, named-argument,
/// and dynamic call sites, so the registry catalog resolves every spelling to one target.
#[test]
fn test_quoted_printable_encode_case_insensitive_and_namespaced() {
    let out = compile_and_run(
        r#"<?php
namespace App;
echo \QUOTED_PRINTABLE_ENCODE("caf\xC3\xA9"), "|";
echo Quoted_Printable_Encode("a=b"), "|";
echo quoted_printable_encode(string: "x\tz"), "|";
echo call_user_func('quoted_printable_encode', "= ");
"#,
    );
    assert_eq!(out, "caf=C3=A9|a=3Db|x=09z|=3D ");
}

/// Verifies `quoted_printable_encode()` over a result far past the 64 KiB bounded-scratch
/// capacity, so `__rt_concat_reserve` serves the reservation from an owned heap block.
/// Expected values are verbatim `LC_ALL=C php` 8.4.20 output.
#[test]
fn test_quoted_printable_encode_above_scratch_capacity() {
    let out = compile_and_run(
        r#"<?php
$raw = str_repeat("=\xC3\xA9 x", 20000);
$out = quoted_printable_encode($raw);
echo strlen($raw), "|", strlen($out), "|", md5($out);
"#,
    );
    assert_eq!(out, "100000|228997|e5e2d387e026fd978522763ba791144f");
}

/// `htmlspecialchars()` honours its `$flags`: `ENT_NOQUOTES` leaves both quotes literal,
/// `ENT_COMPAT` escapes only `"`, `ENT_QUOTES` both, and the XML1/XHTML/HTML5 doctypes spell the
/// single quote `&apos;`. Every call behaved as `ENT_QUOTES`. Regression for #645.
#[test]
fn test_htmlspecialchars_honours_its_flags() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$s = "a'b\"c<d>&e";
echo htmlspecialchars($s), "\n";
echo htmlspecialchars($s, ENT_NOQUOTES), "\n";
echo htmlspecialchars($s, ENT_COMPAT), "\n";
echo htmlspecialchars($s, ENT_QUOTES), "\n";
echo htmlspecialchars($s, ENT_QUOTES | ENT_HTML5), "\n";
echo htmlspecialchars($s, ENT_QUOTES | ENT_XML1), "\n";
echo htmlspecialchars($s, ENT_QUOTES | ENT_XHTML), "\n";
echo htmlspecialchars($s, ENT_COMPAT | ENT_HTML5), "\n";
echo htmlspecialchars($s, 1), "\n";
$flags = $argc > 5 ? ENT_QUOTES : ENT_NOQUOTES;
echo htmlspecialchars($s . $argc, $flags), "\n";
echo htmlentities($s, ENT_NOQUOTES), "\n";
$long = str_repeat("'\"<", 3000);
echo strlen(htmlspecialchars($long, ENT_NOQUOTES)), " ", strlen(htmlspecialchars($long, ENT_QUOTES | ENT_HTML5)), "\n";
"#,
    );
    assert_eq!(
        out.stdout,
        concat!(
            "a&#039;b&quot;c&lt;d&gt;&amp;e\n",
            "a'b\"c&lt;d&gt;&amp;e\n",
            "a'b&quot;c&lt;d&gt;&amp;e\n",
            "a&#039;b&quot;c&lt;d&gt;&amp;e\n",
            "a&apos;b&quot;c&lt;d&gt;&amp;e\n",
            "a&apos;b&quot;c&lt;d&gt;&amp;e\n",
            "a&apos;b&quot;c&lt;d&gt;&amp;e\n",
            "a'b&quot;c&lt;d&gt;&amp;e\n",
            "a&#039;b\"c&lt;d&gt;&amp;e\n",
            "a'b\"c&lt;d&gt;&amp;e1\n",
            "a'b\"c&lt;d&gt;&amp;e\n",
            "18000 48000\n",
        ),
        "stderr: {}",
        out.stderr
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected clean heap, got: {}",
        out.stderr
    );
}

/// Verifies PHP 8.5 `strip_tags()` strips tags, comments, PHP, and NULs, keeps
/// `1 < 2`, discards unclosed tags, honors string/array allow-lists, and
/// matches Termwind's `strip_tags($html) === $html` plain-text check.
#[test]
fn test_strip_tags() {
    let out = compile_and_run(
        r#"<?php
echo strip_tags("<p>Hello <b>World</b></p>");
echo "|";
echo strip_tags("plain");
echo "|";
echo strip_tags("a<!-- hide -->b");
echo "|";
echo strip_tags("a<?php echo 1; ?>b");
echo "|";
echo strip_tags("hello<b");
echo "|";
echo strip_tags("1 < 2");
echo "|";
echo strip_tags("<p>Hello <b>World</b></p>", "<p>");
echo "|";
echo strip_tags("<BR/>hi</br>", "<br>");
echo "|";
echo strip_tags("<p class=\"x\">Hi</p>", "<p>");
echo "|";
echo strip_tags("<p>Hello <b>World</b></p>", ["p"]);
echo "|";
echo strip_tags("<p>Hi</p>") === "<p>Hi</p>" ? "tagged" : "plain";
echo "|";
echo STRIP_TAGS("<b>x</b>");
echo "|";
echo \strip_tags("<i>y</i>");
echo "|";
echo strip_tags(string: "<em>z</em>");
echo "|";
echo strip_tags("<p>A</p><b>B</b>", allowed_tags: "<p>");
echo "|";
echo strip_tags("a\0b<c>");
"#,
    );
    assert_eq!(
        out,
        "Hello World|plain|ab|ab|hello|1 < 2|<p>Hello World</p>|<BR/>hi</br>|<p class=\"x\">Hi</p>|<p>Hello World</p>|plain|x|y|z|<p>A</p>B|ab"
    );
}

/// Verifies every `ctype_*` predicate answers per byte what php answers, compiled and through eval.
///
/// php asks libc, and darwin classifies bytes above 0x7f as Latin-1 where glibc classifies none,
/// so the expected population depends on the host: these are php 8.5.10's numbers on each.
#[test]
fn test_ctype_byte_classes_match_php() {
    let expected = if cfg!(target_os = "macos") {
        "alnum 127 alpha 117 cntrl 66 digit 10 graph 188 lower 59 print 190 punct 39 space 7 upper 56 xdigit 22 "
    } else {
        "alnum 62 alpha 52 cntrl 33 digit 10 graph 94 lower 26 print 95 punct 32 space 6 upper 26 xdigit 22 "
    };
    let body = r#"
$checks = ['alnum' => fn($c) => ctype_alnum($c), 'alpha' => fn($c) => ctype_alpha($c), 'cntrl' => fn($c) => ctype_cntrl($c),
    'digit' => fn($c) => ctype_digit($c), 'graph' => fn($c) => ctype_graph($c), 'lower' => fn($c) => ctype_lower($c),
    'print' => fn($c) => ctype_print($c), 'punct' => fn($c) => ctype_punct($c), 'space' => fn($c) => ctype_space($c),
    'upper' => fn($c) => ctype_upper($c), 'xdigit' => fn($c) => ctype_xdigit($c)];
foreach ($checks as $n => $f) {
    $count = 0;
    for ($i = 0; $i < 256; $i++) {
        if ($f(chr($i))) {
            $count++;
        }
    }
    echo $n, ' ', $count, ' ';
}
"#;
    assert_eq!(compile_and_run(&format!("<?php {body}")), expected);
    assert_eq!(compile_and_run(&format!("<?php eval(<<<'CODE'\n{body}\nCODE);")), expected);
}

/// Verifies direct calls read the same table, and that an empty string fails every predicate.
#[test]
fn test_ctype_direct_calls() {
    let out = compile_and_run(
        r#"<?php
echo (int) ctype_upper('AB'), (int) ctype_upper('Ab'), (int) ctype_lower('ab'), (int) ctype_lower('aB');
echo (int) ctype_punct('!?'), (int) ctype_punct('!a'), (int) ctype_xdigit('fF0'), (int) ctype_xdigit('g');
echo (int) ctype_cntrl("\n\t"), (int) ctype_cntrl('a'), (int) ctype_graph('a!'), (int) ctype_graph('a b');
echo (int) ctype_print('a b'), (int) ctype_print("a\n"), (int) ctype_upper(''), (int) ctype_print('');"#,
    );
    assert_eq!(out, "1010101010101000");
}

/// Verifies `htmlspecialchars(..., double_encode: false)` keeps a numeric reference by the
/// doctype rule only under `ENT_DISALLOWED`, as php does (measured against `php -n` 8.5.10).
#[test]
fn test_htmlspecialchars_keeps_numeric_references_by_disallowed_rule() {
    let out = compile_and_run(
        r#"<?php
foreach ([16, 16 | 128, 48, 48 | 128, 32 | 128, 128] as $flags) {
    foreach (['&#1;', '&#xD;', '&#x9F;', '&#xFFFE;', '&#xD800;', '&#x110000;'] as $ref) {
        echo $flags, ' ', htmlspecialchars($ref, $flags, 'UTF-8', false), "\n";
    }
}
"#,
    );
    assert_eq!(
        out,
        "16 &#1;\n16 &#xD;\n16 &#x9F;\n16 &#xFFFE;\n16 &#xD800;\n16 &amp;#x110000;\n\
         144 &amp;#1;\n144 &#xD;\n144 &#x9F;\n144 &amp;#xFFFE;\n144 &amp;#xD800;\n144 &amp;#x110000;\n\
         48 &#1;\n48 &#xD;\n48 &#x9F;\n48 &#xFFFE;\n48 &#xD800;\n48 &amp;#x110000;\n\
         176 &amp;#1;\n176 &amp;#xD;\n176 &amp;#x9F;\n176 &amp;#xFFFE;\n176 &#xD800;\n176 &amp;#x110000;\n\
         160 &amp;#1;\n160 &#xD;\n160 &#x9F;\n160 &amp;#xFFFE;\n160 &amp;#xD800;\n160 &amp;#x110000;\n\
         128 &#1;\n128 &#xD;\n128 &#x9F;\n128 &#xFFFE;\n128 &#xD800;\n128 &amp;#x110000;\n"
    );
}

/// `strtr()` over a pairs array whose values are boxed Mixed cells must unwrap each cell before
/// coercing it (the x86_64 helper unboxed the tag instead of the cell and faulted).
#[test]
fn test_strtr_pairs_array_param_with_mixed_values() {
    let out = compile_and_run(
        r#"<?php
function f(array $pairs) { return strtr("a %l b", $pairs); }
echo f(['%l' => 12]), "|", f(['%l' => "x", 'a' => 1.5]);
"#,
    );
    assert_eq!(out, "a 12 b|1.5 x b");
}

/// A reading `$mixed[$i]` past the end of a boxed string reports `Uninitialized string offset`
/// and answers an empty string, as php does.
#[test]
fn test_mixed_string_offset_read_past_end_warns() {
    let out = compile_and_run_capture(
        r#"<?php
function f(mixed $m) { return $m[10]; }
var_dump(f("abc"));
"#,
    );
    assert_eq!(out.stdout, "string(0) \"\"\n");
    assert!(out.stderr.contains("Uninitialized string offset 10"), "{}", out.stderr);
}

/// Object projections must keep a string property's length, pair `(array)` keys with the values
/// of the same property row, and list an enum's `name` first.
#[test]
fn test_object_projections_keep_string_lengths_and_row_pairing() {
    let out = compile_and_run(
        r#"<?php
enum Suit: string { case Hearts = 'H'; }
class P { private $a = 1; public $b = 2; function __debugInfo() { return ['x' => $this->b]; } }
class A { public ?string $s = "abc"; public mixed $m = "xy"; }
echo json_encode((array) Suit::Hearts), "\n";
$arr = (array) new P;
echo count($arr), ":", json_encode(array_values($arr)), "\n";
echo json_encode(get_object_vars(new A)), "\n";
"#,
    );
    assert_eq!(out, "{\"name\":\"Hearts\",\"value\":\"H\"}\n2:[1,2]\n{\"s\":\"abc\",\"m\":\"xy\"}\n");
}

/// Applying many search elements to a large subject must release every heap-backed intermediate.
#[test]
fn test_str_replace_array_search_releases_intermediates() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$page = str_repeat("a&b<c>d\"e'f", 2000);
for ($i = 0; $i < 3; $i++) {
    $r = str_replace(['&','<','>','"',"'"], ['&amp;','&lt;','&gt;','&quot;','&#039;'], $page);
}
echo md5($r);
"#,
    );
    assert_eq!(out.stdout, "a09fdf07ab970955bb02798f8e5a10c1");
}

/// Verifies the loop-invariant gzip length hoist and a mutated-subject fallback.
#[test]
fn test_gzip_length_loop_hoist_and_mutation_fallback() {
    let out = compile_and_run_with_heap_debug(r#"<?php
$s = "hello";
$n = 0;
for ($i = 0; $i < 3; $i++) { $n ^= strlen(gzcompress($s)) + $i; }
echo $n, "|";
$s = "hello";
$n = 0;
for ($i = 0; $i < 3; $i++) { $n ^= strlen(gzdeflate($s)) + $i; $s .= "!"; }
echo $n, "|";
echo strlen(gzcompress("hello")), "|";
echo "\n";
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "12|5|13|\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
