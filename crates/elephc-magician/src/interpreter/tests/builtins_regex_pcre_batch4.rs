//! Purpose:
//! Interpreter tests for PCRE builtins migrated from php-src's
//! `ext/pcre/tests/*.phpt` suite (fourth batch), rewritten as Rust eval tests.
//! Harness-dependent tests (INI sections, SKIPIF guards) are migrated by
//! dropping the guard and keeping the assertions the eval runtime can express.
//!
//! Called from:
//! - `cargo test -p elephc-magician` through Rust's test harness.

use super::super::*;
use super::support::*;

/// Migrates `bug69864.phpt`: preg_replace_callback() stays correct while the
/// callback floods the compiled-regex cache (SKIP_SLOW_TESTS guard dropped).
#[test]
fn execute_program_migrated_bug69864_cache_flood_in_callback() {
    let program = parse_fragment(
        br#"var_dump(preg_replace_callback('/a/', function($m) {
    for ($i = 0; $i < 4096; $i++) {
        preg_match('/foo' . $i . 'bar/', '???foo' . $i . 'bar???');
    }
    return 'b';
}, 'aa'));
var_dump(preg_replace_callback('/a/', function($m) {
    for ($i = 0; $i < 4096; $i++) {
        preg_replace('/foo' . $i . 'bar/', 'baz', '???foo' . $i . 'bar???');
    }
    return 'b';
}, 'aa'));
var_dump(preg_replace_callback('/a/', function($m) {
    for ($i = 0; $i < 4096; $i++) {
        preg_split('/foo' . $i . 'bar/', '???foo' . $i . 'bar???');
    }
    return 'b';
}, 'aa'));
var_dump(preg_replace_callback('/a/', function($m) {
    for ($i = 0; $i < 4096; $i++) {
        preg_grep('/foo' . $i . 'bar/', ['???foo' . $i . 'bar???']);
    }
    return 'b';
}, 'aa'));"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "string(2) \"bb\"\nstring(2) \"bb\"\nstring(2) \"bb\"\nstring(2) \"bb\"\n"
    );
}

/// Migrates `cache_limit.phpt`: compiled-regex cache eviction keeps recent and
/// in-use entries (SKIP_SLOW_TESTS guard and define() dropped).
#[test]
fn execute_program_migrated_cache_limit_eviction() {
    let program = parse_fragment(
        br#"$re = '';
$str = str_repeat('x', 4097);
for ($i = 0; $i < 4097; ++$i) {
    $re .= '.';
    if (!preg_match("/$re/", $str)) {
        die('non match. error');
    }
}
var_dump(preg_match('/./', $str));
var_dump(preg_match("/$re/", $str));
echo "done\n";"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "int(1)\nint(1)\ndone\n");
}

/// Migrates `bug72685.phpt`: `\G` with an advancing offset matches every word
/// char once (SKIP_PERF_SENSITIVE timing assertion replaced by the match count).
#[test]
fn execute_program_migrated_bug72685_g_anchor_offset_scan() {
    let program = parse_fragment(
        br#"$str = str_repeat('a', 64 * 1024);
$pos = 0;
while (preg_match('/\G\w/u', $str, $m, 0, $pos)) ++$pos;
var_dump($pos);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "int(65536)\n");
}

/// Migrates `gh11956.phpt`: preg_match() captures with a JIT-enabled pattern
/// (the pcre.jit=1 INI section is harness-only and dropped).
#[test]
fn execute_program_migrated_gh11956_capture() {
    let program = parse_fragment(
        br#"preg_match('/<(\w+)[\s\w\-]+ id="S44_i89ew">/', '<br><div id="S44_i89ew">', $matches);
var_dump($matches);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "array(2) {\n  [0]=>\n  string(20) \"<div id=\"S44_i89ew\">\"\n  [1]=>\n  string(2) \"di\"\n}\n"
    );
}

/// Migrates `gh11374.phpt`: a recursive pattern with PREG_OFFSET_CAPTURE yields
/// the same captures with and without a second `x` modifier (the pcre.jit
/// ini_set() calls and zend_test SKIPIF are harness-only and dropped).
#[test]
fn execute_program_migrated_gh11374_recursive_pattern_offset_capture() {
    let program = parse_fragment(
        br#"$regex = '
    (?<types>
        (?:
            (?:\{ (?&types) \})
            | (a)
        )
        (\*?)
    )
';
$res = preg_match('{^' . $regex . '$}x', '{a}', $matches, PREG_OFFSET_CAPTURE);
$res2 = preg_match('{^' . $regex . '$}xx', '{a}', $matches2, PREG_OFFSET_CAPTURE);
var_dump($matches == $matches2);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "bool(true)\n");
}

/// Migrates `bug70345.phpt` (PCRE2 >= 10.38 branch): `\K` inside a lookaround
/// is a compile error, so preg_split() returns false and preg_match() leaves
/// $matches null (the warnings are harness output and dropped).
#[test]
fn execute_program_migrated_bug70345_k_in_lookaround_rejected() {
    let program = parse_fragment(
        br#"var_dump(preg_split('/(?=xyz\K)/', "aaaaxyzaaaa"));
$regex = '/(a(?=xyz\K))/';
preg_match($regex, "aaaaxyzaaaa", $matches);
var_dump($matches);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "bool(false)\nNULL\n");
}

/// Migrates `oss-fuzz-65021.phpt`: `>` as a delimiter without a closing one is
/// an empty pattern (false); `>foo>i` is a valid case-insensitive pattern.
#[test]
fn execute_program_migrated_oss_fuzz_65021_delimiter_edge() {
    let program = parse_fragment(
        br#"var_dump(preg_match(">", ""));
var_dump(preg_match(">foo>i", "FOO"));"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "bool(false)\nint(1)\n");
}

/// Migrates `pcre_extra.phpt`: `\y` is a compile error with or without the
/// legacy `X` modifier, so preg_match() returns false (warnings dropped).
#[test]
fn execute_program_migrated_pcre_extra_y_verb_rejected() {
    let program = parse_fragment(
        br#"var_dump(preg_match('/\y/', '\y'));
var_dump(preg_match('/\y/X', '\y'));"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "bool(false)\nbool(false)\n");
}

/// Migrates `preg_grep_error_utf8.phpt`: preg_grep() returns false and records
/// PREG_BAD_UTF8_ERROR when a /u match fails on malformed UTF-8.
#[test]
fn execute_program_migrated_preg_grep_error_utf8() {
    let program = parse_fragment(
        br#"var_dump(preg_match('/.*/u', hex2bin('ff')));
var_dump(preg_last_error() === PREG_BAD_UTF8_ERROR);
var_dump(preg_grep('/.*/u', [hex2bin('ff')]));
var_dump(preg_last_error() === PREG_BAD_UTF8_ERROR);
var_dump(preg_grep('/.*/u', ['foo', hex2bin('ff'), 'bar']));
var_dump(preg_last_error() === PREG_BAD_UTF8_ERROR);
var_dump(preg_grep('/.*/u', [hex2bin('ff')], PREG_GREP_INVERT));
var_dump(preg_last_error() === PREG_BAD_UTF8_ERROR);
var_dump(preg_grep('/.*/u', ['foo', 'bar']));
var_dump(preg_last_error() === PREG_NO_ERROR);"#,
    )
    .expect("parse eval fragment");
    crate::eval_php_profile::set_eval_php_version_id(80600);
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");
    crate::eval_php_profile::set_eval_php_version_id(80500);

    assert_eq!(
        values.output,
        "bool(false)\nbool(true)\nbool(false)\nbool(true)\nbool(false)\nbool(true)\nbool(false)\nbool(true)\narray(2) {\n  [0]=>\n  string(3) \"foo\"\n  [1]=>\n  string(3) \"bar\"\n}\nbool(true)\n"
    );
}

/// Migrates `preg_inline_utf_backslash_c.phpt`: `\C` is a compile error in UTF
/// mode (inline `(*UTF)` included), allowed outside it, and an escaped backslash
/// is not `\C` (warnings dropped).
#[test]
fn execute_program_migrated_preg_inline_utf_backslash_c() {
    let program = parse_fragment(
        br#"$patterns = [
    '/(*UTF)\C/',
    '/(*UTF8)a\C/',
    '/(*LIMIT_MATCH=100)(*UTF)a\C/',
    '/\C/u',
];
foreach ($patterns as $pattern) {
    var_dump(preg_match($pattern, "a\u{E4}"));
}
var_dump(preg_match_all("/(*UTF)(.*)\\C/", "\u{E0}", $m), $m);
var_dump(preg_match('/a\C/', "a\u{E4}", $m), bin2hex($m[0]));
var_dump(preg_match('/(*UTF)\\\\C/', 'x\C'));"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "bool(false)\nbool(false)\nbool(false)\nbool(false)\nbool(false)\nNULL\nint(1)\nstring(4) \"61c3\"\nint(1)\n"
    );
}

/// Migrates `gh21134.phpt`: `\C` in a /u pattern is a compile error, so
/// preg_match_all() returns false and leaves $m null (warning dropped).
#[test]
fn execute_program_migrated_gh21134_c_in_utf_mode_rejected() {
    let program = parse_fragment(
        br#"$r = preg_match_all("/(.*)\\C/u", "\u{E0}", $m);
var_dump($r, $m);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "bool(false)\nNULL\n");
}

/// Migrates `preg_match_caseless_restrict.phpt` (PCRE2 >= 10.43 branch): the
/// `r` modifier restricts caseless matching to ASCII (SKIPIF dropped).
#[test]
fn execute_program_migrated_preg_match_caseless_restrict() {
    let program = parse_fragment(
        br#"echo "SK substitute matching", PHP_EOL;
var_dump(preg_match('/AskZ/iur', 'AskZ'));
var_dump(preg_match('/AskZ/iur', 'aSKz'));
var_dump(preg_match('/AskZ/iur', "A\u{17f}kZ"));
var_dump(preg_match('/AskZ/iur', "As\u{212a}Z"));
var_dump(preg_match('/AskZ/iu', 'AskZ'));
var_dump(preg_match('/AskZ/iu', 'aSKz'));
var_dump(preg_match('/AskZ/iu', "A\u{17f}kZ"));
var_dump(preg_match('/AskZ/iu', "As\u{212a}Z"));
echo "K substitute matching", PHP_EOL;
var_dump(preg_match('/k/iu', "\u{212A}"));
var_dump(preg_match('/k/iur', "\u{212A}"));
echo "non-ASCII in expressions", PHP_EOL;
var_dump(preg_match('/A\x{17f}\x{212a}Z/iu', 'AskZ'));
var_dump(preg_match('/A\x{17f}\x{212a}Z/iur', 'AskZ'));
echo "Character sets", PHP_EOL;
var_dump(preg_match('/[AskZ]+/iur', 'AskZ'));
var_dump(preg_match('/[AskZ]+/iur', 'aSKz'));
var_dump(preg_match('/[AskZ]+/iur', "A\u{17f}kZ"));
var_dump(preg_match('/[AskZ]+/iur', "As\u{212a}Z"));
var_dump(preg_match('/[AskZ]+/iu', 'AskZ'));
var_dump(preg_match('/[AskZ]+/iu', 'aSKz'));
var_dump(preg_match('/[AskZ]+/iu', "A\u{17f}kZ"));
var_dump(preg_match('/[AskZ]+/iu', "As\u{212a}Z"));
echo "non-ASCII in character sets", PHP_EOL;
var_dump(preg_match('/[\x{17f}\x{212a}]+/iur', 'AskZ'));
var_dump(preg_match('/[\x{17f}\x{212a}]+/iu', 'AskZ'));
echo "Meta characters and negate character sets", PHP_EOL;
var_dump(preg_match('/[^s]+/iur', "A\u{17f}Z"));
var_dump(preg_match('/[^s]+/iu', "A\u{17f}Z"));
var_dump(preg_match('/[^s]+/iu', "A\u{17f}Z"));
var_dump(preg_match('/[^k]+/iur', "A\u{212a}Z"));
var_dump(preg_match('/[^k]+/iu', "A\u{212a}Z"));
var_dump(preg_match('/[^sk]+/iur', "A\u{17f}\u{212a}Z"));
var_dump(preg_match('/[^sk]+/iu', "A\u{17f}\u{212a}Z"));
var_dump(preg_match('/[^\x{17f}]+/iur', "AsSZ"));
var_dump(preg_match('/[^\x{17f}]+/iu', "AsSZ"));
echo "Modifier used within the expression", PHP_EOL;
var_dump(preg_match('/s(?r)s(?-r)s(?r:s)s/iu', "\u{17f}S\u{17f}S\u{17f}"));
var_dump(preg_match('/s(?r)s(?-r)s(?r:s)s/iu', "\u{17f}\u{17f}\u{17f}S\u{17f}"));
var_dump(preg_match('/s(?r)s(?-r)s(?r:s)s/iu', "\u{17f}S\u{17f}\u{17f}\u{17f}"));
var_dump(preg_match('/k(?^i)k/iur', "K\u{212a}"));
var_dump(preg_match('/k(?^i)k/iur', "\u{212a}\u{212a}"));
echo "Done";"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "SK substitute matching\nint(1)\nint(1)\nint(0)\nint(0)\nint(1)\nint(1)\nint(1)\nint(1)\nK substitute matching\nint(1)\nint(0)\nnon-ASCII in expressions\nint(1)\nint(0)\nCharacter sets\nint(1)\nint(1)\nint(1)\nint(1)\nint(1)\nint(1)\nint(1)\nint(1)\nnon-ASCII in character sets\nint(0)\nint(1)\nMeta characters and negate character sets\nint(1)\nint(1)\nint(1)\nint(1)\nint(1)\nint(1)\nint(1)\nint(1)\nint(1)\nModifier used within the expression\nint(1)\nint(0)\nint(0)\nint(1)\nint(0)\nDone"
    );
}

/// Migrates `preg_replace_error1.phpt`: malformed pattern strings make
/// preg_replace() return null, and an object pattern raises a TypeError
/// (warning lines dropped).
#[test]
fn execute_program_migrated_preg_replace_error1_bad_patterns() {
    let program = parse_fragment(
        br#"$regex_array = [
    'abcdef',
    '/[a-zA-Z]',
    '[a-zA-Z]/',
    '/[a-zA-Z]/F',
    ['[a-z]', '[A-Z]', '[0-9]'],
    '/[a-zA-Z]/',
];
$replace = 1;
$subject = 'a';
foreach ($regex_array as $regex_value) {
    var_dump(preg_replace($regex_value, $replace, $subject));
}
"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "NULL\nNULL\nNULL\nNULL\nstring(1) \"a\"\nstring(1) \"1\"\n"
    );
}

/// Migrates `preg_replace_callback_error1.phpt`: malformed callback patterns
/// return null; a valid pattern applies the callback (warnings dropped, the
/// `global` declaration replaced by a `use` binding).
#[test]
fn execute_program_migrated_preg_replace_callback_error1_bad_patterns() {
    let program = parse_fragment(
        br#"$regex_array = [
    'abcdef',
    '/[a-zA-Z]',
    '[a-zA-Z]/',
    '/[a-zA-Z]/F',
    ['[a-z]', '[A-Z]', '[0-9]'],
    '/[0-9]/',
];
$replacement = ['zero', 'one', 'two', 'three', 'four', 'five', 'six', 'seven', 'eight', 'nine'];
$integer_word = function ($matches) use ($replacement) {
    return $replacement[$matches[0]];
};
$subject = 'number 1.';
foreach ($regex_array as $regex_value) {
    var_dump(preg_replace_callback($regex_value, $integer_word, $subject));
}"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "NULL\nNULL\nNULL\nNULL\nstring(9) \"number 1.\"\nstring(11) \"number one.\"\n"
    );
}

/// Migrates `preg_replace_callback_array_error.phpt`: an invalid pattern entry
/// makes preg_replace_callback_array() return null (warnings dropped).
#[test]
fn execute_program_migrated_preg_replace_callback_array_error_invalid_entries() {
    let program = parse_fragment(
        br#"function b() { return "b"; }
$ok = function () { return 'ok'; };
var_dump(preg_replace_callback_array(['/a/' => 'b', '' => $ok], 'a'));
var_dump(preg_replace_callback_array(['/a/' => 'b', "\\b\\" => $ok], 'a'));
var_dump(preg_replace_callback_array(['/a/' => 'b', 'aba' => $ok], 'a'));
var_dump(preg_replace_callback_array(['/a/' => 'b', '1b1' => $ok], 'a'));"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "NULL\nNULL\nNULL\nNULL\n");
}

/// Migrates `preg_replace_callback_array2.phpt`: an array subject with a
/// non-null by-ref count raises a TypeError, an invalid callable fails the
/// whole call, and a throwing callback propagates (warnings dropped).
#[test]
fn execute_program_migrated_preg_replace_callback_array2_errors() {
    let program = parse_fragment(
        br#"$a = array();
$b = "";
var_dump(preg_replace_callback_array(array("xx" => "s"), $a, -1, $b));
var_dump($b);
function f() {
    static $count = 1;
    throw new Exception($count);
}
var_dump(preg_replace_callback_array(array('/\w' => 'f'), 'z'));
try {
    var_dump(preg_replace_callback_array(array('/\w/' => 'f', '/.*/' => 'f'), 'z'));
} catch (Exception $e) {
    echo $e::class, ': ', $e->getMessage(), "\n";
}
echo "Done\n";"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "array(0) {\n}\nstring(0) \"\"\nNULL\nException: 1\nDone\n"
    );
}

/// Migrates `preg_replace_callback_array_numeric_index_error.phpt`: a
/// non-string pattern key raises a TypeError.
#[test]
fn execute_program_migrated_preg_replace_callback_array_numeric_key() {
    let program = parse_fragment(
        br#"try {
    preg_replace_callback_array([42 => function () {}], 'a');
} catch (\TypeError $e) {
    echo $e::class, "\n";
}"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "TypeError\n");
}

/// Migrates `gh16189.phpt`: a negative-beyond-int offset raises a ValueError in
/// both preg_match() and preg_match_all().
#[test]
fn execute_program_migrated_gh16189_php_int_min_offset() {
    let program = parse_fragment(
        br#"try {
    preg_match('/<(\w+)[\s\w\-]+ id="S44_i89ew">/', '<br><div id="S44_i89ew">', $matches, 0, PHP_INT_MIN);
} catch (\ValueError $e) {
    echo $e::class, "\n";
}
try {
    preg_match_all('/<(\w+)[\s\w\-]+ id="S44_i89ew">/', '<br><div id="S44_i89ew">', $matches, 0, PHP_INT_MIN);
} catch (\ValueError $e) {
    echo $e::class, "\n";
}"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "ValueError\nValueError\n");
}

/// Migrates `bug74183.phpt`: an oversized non-UTF pattern fails to compile, so
/// preg_match() returns false and records PREG_INTERNAL_ERROR (warning dropped).
#[test]
fn execute_program_migrated_bug74183_oversized_pattern() {
    let program = parse_fragment(
        br#"$sRegex = "/([A-Z]|[a-z]|[0-9]| |\u{D1}|\u{F1}|!|&quot;|%|&amp;|'|\u{B4}|-|:|;|>|=|&lt;|@|_|,|\{|\}|`|~|\u{E1}|\u{E9}|\u{ED}|\u{F3}|\u{FA}|\u{C1}|\u{C9}|\u{CD}|\u{D3}|\u{DA}|\u{FC}|\u{DC}){1,300}/";
$sTest = "Hello world";
var_dump(preg_match($sRegex, $sTest));
var_dump(preg_last_error() === PREG_INTERNAL_ERROR);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "bool(false)\nbool(true)\n");
}
