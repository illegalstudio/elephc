//! Purpose:
//! End-to-end tests of `$double_encode` of `htmlspecialchars()` and `htmlentities()` and of
//! `$use_xhtml` of `nl2br()`, in compiled code and inside `eval()`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_data html_encode_options` through Rust's test harness.
//!
//! Key details:
//! - Expected output was taken from the PHP 8.5.10 reference binary.
//! - The `eval()` halves run the same source through the interpreter: the source is only known
//!   at run time.

use super::*;

/// Prints, for each document type with and without `ENT_DISALLOWED`, which entities survive.
const KEPT: &str = r##"function kept(string $text, int $flags): string {
    return htmlspecialchars($text, $flags, null, false) === $text ? "1" : "0";
}
$entities = ["&amp;", "&quot;", "&apos;", "&#039;", "&lt;", "&eacute;", "&Eacute;", "&EACUTE;", "&thetasym;", "&AMP;",
    "&phone;", "&CounterClockwiseContourIntegral;", "&amp", "&;", "&", "&#;", "&#x;", "&#X41;", "&#x0x41;", "&#x0X;",
    "&#x0xg;", "&#xg;", "&#4a;", "&#-1;", "&#+1;", "&# 1;", "&a b;", "&a-b;", "&unknown;", "&#1114111;", "&#1114112;",
    "&#x10FFFF;", "&#x110000;", "&#99999999999999999999;", "&#00000000000000000000065;", "&#0;", "&#1;", "&#9;", "&#10;",
    "&#12;", "&#13;", "&#32;", "&#126;", "&#127;", "&#159;", "&#160;", "&#xD7FF;", "&#xD800;", "&#xDFFF;", "&#xE000;",
    "&#xFDCF;", "&#xFDD0;", "&#xFDEF;", "&#xFDF0;", "&#xFFFD;", "&#xFFFE;", "&#x10000;", "&#x1FFFD;", "&#x1FFFF;"];
foreach ([ENT_HTML401, ENT_XML1, ENT_XHTML, ENT_HTML5] as $type) {
    foreach ([0, ENT_DISALLOWED] as $more) {
        foreach ($entities as $entity) { echo kept($entity, $type | $more | ENT_QUOTES); }
        echo "\n";
    }
}
$known = 0;
foreach (get_html_translation_table(HTML_ENTITIES, ENT_QUOTES | ENT_HTML5) as $name) {
    $known += (int) kept($name, ENT_QUOTES | ENT_HTML5);
}
echo $known, "\n";"##;

/// PHP's output for `KEPT`.
const KEPT_OUTPUT: &str = r##"11011110100000000110000000000101001111111111111111111111111
11011110100000000110000000000101001111111111111111111111111
11111000000000000110000000000101001111111111111111111111111
11111000000000000110000000000101001001101111111001111110111
11111110100000000110000000000101001111111111111111111111111
11111110100000000110000000000101001001101111111001111110111
11111110111100000110000000000101001111111111111111111111111
11111110111100000110000000000000001001110110011111100110110
1511
"##;

/// Every call form of the two encoders with `$double_encode`.
const FORMS: &str = r##"$text = "Tom &amp; Jerry & <b>\"caf&eacute;\"</b> &copy; &bogus; &#8364; it's &";
echo htmlspecialchars($text, double_encode: false), "\n";
echo htmlspecialchars($text, ENT_NOQUOTES, "UTF-8", false), "\n";
echo htmlspecialchars($text, ENT_QUOTES | ENT_XML1, null, false), "\n";
echo htmlspecialchars($text, ENT_QUOTES, null, true), "\n";
echo HtmlEntities($text, ENT_QUOTES, double_encode: false), "\n";
$again = $argc > 1;
$list = [$text, ENT_COMPAT, null, $again];
echo htmlspecialchars(...$list), "\n";
echo htmlspecialchars(...["string" => $text, "double_encode" => 0]), "\n";
$escape = htmlspecialchars(...);
echo $escape("&lt;&", ENT_QUOTES, null, $again), "\n";
echo call_user_func_array("htmlentities", ["&lt;&", ENT_QUOTES, "UTF-8", false]), "\n";
echo htmlspecialchars(htmlspecialchars($text) . $argc, double_encode: false), "\n";
$long = str_repeat("&lt;a&>", 20000);
$kept = htmlspecialchars($long, double_encode: false);
echo strlen($kept), " ", md5($kept), "\n";
echo strlen(htmlspecialchars("", double_encode: false)), "\n";"##;

/// PHP's output for `FORMS`.
const FORMS_OUTPUT: &str = r##"Tom &amp; Jerry &amp; &lt;b&gt;&quot;caf&eacute;&quot;&lt;/b&gt; &copy; &amp;bogus; &#8364; it&#039;s &amp;
Tom &amp; Jerry &amp; &lt;b&gt;"caf&eacute;"&lt;/b&gt; &copy; &amp;bogus; &#8364; it's &amp;
Tom &amp; Jerry &amp; &lt;b&gt;&quot;caf&amp;eacute;&quot;&lt;/b&gt; &amp;copy; &amp;bogus; &#8364; it&apos;s &amp;
Tom &amp;amp; Jerry &amp; &lt;b&gt;&quot;caf&amp;eacute;&quot;&lt;/b&gt; &amp;copy; &amp;bogus; &amp;#8364; it&#039;s &amp;
Tom &amp; Jerry &amp; &lt;b&gt;&quot;caf&eacute;&quot;&lt;/b&gt; &copy; &amp;bogus; &#8364; it&#039;s &amp;
Tom &amp; Jerry &amp; &lt;b&gt;&quot;caf&eacute;&quot;&lt;/b&gt; &copy; &amp;bogus; &#8364; it's &amp;
Tom &amp; Jerry &amp; &lt;b&gt;&quot;caf&eacute;&quot;&lt;/b&gt; &copy; &amp;bogus; &#8364; it&#039;s &amp;
&lt;&amp;
&lt;&amp;
Tom &amp;amp; Jerry &amp; &lt;b&gt;&quot;caf&amp;eacute;&quot;&lt;/b&gt; &amp;copy; &amp;bogus; &amp;#8364; it&#039;s &amp;1
280000 c00213b10af517ef4042fc0f2343932f
0
"##;

/// Every line end and call form of `nl2br()`.
const BREAKS: &str = r##"foreach (["a\nb", "a\rb", "a\r\nb", "a\n\rb", "\n\n", "\r\r\n", "\n\r\n", "\r\n\r", "x\n", "x\r", "none", ""] as $text) {
    echo json_encode(nl2br($text)), " ", json_encode(nl2br($text, false)), "\n";
}
echo bin2hex(nl2br(use_xhtml: $argc > 1, string: "a\nb" . $argc)), "\n";
echo bin2hex(\NL2BR("a\nb", 0)), " ", bin2hex(nl2br("a\nb", "yes")), "\n";
$break = nl2br(...);
echo bin2hex($break("a\nb", false)), " ", bin2hex(implode("", array_map("nl2br", ["a\n", "b\r"]))), "\n";
echo bin2hex(nl2br(...["a\nb", $argc > 1])), "\n";
$long = nl2br(str_repeat("\r\n", 30000) . $argc, false);
echo strlen($long), " ", md5($long), "\n";"##;

/// PHP's output for `BREAKS`.
const BREAKS_OUTPUT: &str = r##""a<br \/>\nb" "a<br>\nb"
"a<br \/>\rb" "a<br>\rb"
"a<br \/>\r\nb" "a<br>\r\nb"
"a<br \/>\n\rb" "a<br>\n\rb"
"<br \/>\n<br \/>\n" "<br>\n<br>\n"
"<br \/>\r<br \/>\r\n" "<br>\r<br>\r\n"
"<br \/>\n\r<br \/>\n" "<br>\n\r<br>\n"
"<br \/>\r\n<br \/>\r" "<br>\r\n<br>\r"
"x<br \/>\n" "x<br>\n"
"x<br \/>\r" "x<br>\r"
"none" "none"
"" ""
613c62723e0a6231
613c62723e0a62 613c6272202f3e0a62
613c62723e0a62 613c6272202f3e0a623c6272202f3e0d
613c62723e0a62
180001 94987c5fd8766bb2bfcee31bd369bc73
"##;

/// Compiles `body` and checks its output and that it leaves the heap clean.
fn assert_compiled(body: &str, expected: &str) {
    let output = compile_and_run_with_heap_debug(&format!("<?php\n{body}"));
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, expected);
    assert!(output.stderr.contains("leak summary: clean"), "{}", output.stderr);
}

/// Runs `body` through a run-time `eval()` source and checks its output.
fn assert_evaluated(body: &str, expected: &str) {
    let source = format!("<?php\n$code = <<<'CODE'\n{body}\nCODE;\neval($argc > 0 ? $code : '');\n");
    assert_eq!(compile_and_run(&source), expected);
}

/// Verifies which numeric and named entities compiled code keeps per document type.
#[test]
fn test_double_encode_keeps_the_entities_of_the_document_type() {
    assert_compiled(KEPT, KEPT_OUTPUT);
}

/// Verifies `eval()` keeps the same entities.
#[test]
fn test_eval_double_encode_keeps_the_entities_of_the_document_type() {
    assert_evaluated(KEPT, KEPT_OUTPUT);
}

/// Verifies positional, named, unpacked, callable and run-time `$double_encode` arguments, a
/// null `$encoding`, and a subject too long for the scratch buffer.
#[test]
fn test_double_encode_call_forms() {
    assert_compiled(FORMS, FORMS_OUTPUT);
}

/// Verifies the same call forms inside `eval()`.
#[test]
fn test_eval_double_encode_call_forms() {
    assert_evaluated(FORMS, FORMS_OUTPUT);
}

/// Verifies `nl2br()` treats `\n`, `\r`, `\r\n` and `\n\r` as line ends, and both tag styles.
#[test]
fn test_nl2br_line_ends_and_tag_style() {
    assert_compiled(BREAKS, BREAKS_OUTPUT);
}

/// Verifies the same `nl2br()` calls inside `eval()`.
#[test]
fn test_eval_nl2br_line_ends_and_tag_style() {
    assert_evaluated(BREAKS, BREAKS_OUTPUT);
}
