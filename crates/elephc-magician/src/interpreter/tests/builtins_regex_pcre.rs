//! Purpose:
//! Interpreter tests for PCRE builtins migrated from php-src's
//! `ext/pcre/tests/*.phpt` suite, rewritten as Rust eval tests.
//!
//! Called from:
//! - `cargo test -p elephc-magician` through Rust's test harness.
//!
//! Key details:
//! - Each test mirrors one or more php-src phpt cases (noted in the doc
//!   comment) and asserts echo output plus recorded warnings.

use super::super::*;
use super::support::*;

/// Migrates `pcre.constants.phpt`: all PREG_* and PCRE_* constants resolve.
#[test]
fn execute_program_migrated_pcre_constants() {
    let program = parse_fragment(
        br#"echo PREG_PATTERN_ORDER, ":", PREG_SET_ORDER, ":", PREG_OFFSET_CAPTURE, ":";
echo PREG_UNMATCHED_AS_NULL, ":", PREG_SPLIT_NO_EMPTY, ":", PREG_SPLIT_DELIM_CAPTURE, ":";
echo PREG_SPLIT_OFFSET_CAPTURE, ":", PREG_GREP_INVERT, ":", PREG_NO_ERROR, ":";
echo PREG_INTERNAL_ERROR, ":", PREG_BACKTRACK_LIMIT_ERROR, ":", PREG_RECURSION_LIMIT_ERROR, ":";
echo PREG_BAD_UTF8_ERROR, ":", PREG_BAD_UTF8_OFFSET_ERROR, ":", PREG_JIT_STACKLIMIT_ERROR, ":";
echo PCRE_VERSION_MAJOR, ":", PCRE_VERSION_MINOR, ":", PCRE_JIT_SUPPORT, ":";
return defined("PCRE_VERSION") && strlen(PCRE_VERSION) > 0;"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    let result = execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    let fields: Vec<&str> = values.output.split(':').collect();
    assert_eq!(fields[..15].join(":"), "1:2:256:512:1:2:4:1:0:1:2:3:4:5:6");
    assert_eq!(fields[15], "10");
    assert!(fields[16].parse::<i64>().unwrap_or(0) >= 40);
    assert!(fields[17] == "0" || fields[17] == "1");
    assert_eq!(values.get(result), FakeValue::Bool(true));
}

/// Migrates `preg_match_basic.phpt`: first-match captures, offset capture, and offset arg.
#[test]
fn execute_program_migrated_preg_match_basic() {
    let program = parse_fragment(
        br#"$string = 'Hello, world. [*], this is \ a string';
echo preg_match('/^[hH]ello,\s/', $string, $match1), ":", implode("|", $match1), ";";
echo preg_match('/l^o,\s\w{5}/', $string, $match2, PREG_OFFSET_CAPTURE), ":", count($match2), ";";
echo preg_match('/\[\*\],\s(.*)/', $string, $match3), ":", implode("|", $match3), ";";
echo preg_match('@\w{4}\s\w{2}\s\\\(?:\s.*)@', $string, $match4, PREG_OFFSET_CAPTURE, 14), ":";
echo $match4[0][0], "@", $match4[0][1], ";";
echo preg_match('/hello world/', $string, $match5), ":", count($match5);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        r"1:Hello, ;0:0;1:[*], this is \ a string|this is \ a string;1:this is \ a string@19;0:0"
    );
}

/// Migrates `delimiters.phpt`: delimiter and modifier validation warnings plus false.
#[test]
fn execute_program_migrated_delimiters_errors() {
    let program = parse_fragment(
        br#"echo preg_match('', '') ? "true" : "false"; echo ";";
echo preg_match('      ', '') ? "true" : "false"; echo ";";
echo preg_match('@@', '') ? "true" : "false"; echo ";";
echo preg_match('12', '') ? "true" : "false"; echo ";";
echo preg_match('<>', '') ? "true" : "false"; echo ";";
echo preg_match('~a', '') ? "true" : "false"; echo ";";
echo preg_match('@\@\@@', '@@') ? "true" : "false"; echo ";";
echo preg_match('//z', '@@') ? "true" : "false"; echo ";";
echo preg_match('{', '') ? "true" : "false"; echo ";";
echo preg_match(chr(0) . chr(0), '') ? "true" : "false"; echo ";";
echo preg_match('{}{', '') ? "true" : "false";"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "false;false;true;false;true;false;true;false;false;false;false"
    );
    assert_eq!(
        values.warnings,
        vec![
            "preg_match(): Empty regular expression",
            "preg_match(): Empty regular expression",
            "preg_match(): Delimiter must not be alphanumeric, backslash, or NUL",
            "preg_match(): No ending delimiter '~' found",
            "preg_match(): Unknown modifier 'z'",
            "preg_match(): No ending matching delimiter '}' found",
            "preg_match(): Delimiter must not be alphanumeric, backslash, or NUL",
            "preg_match(): Unknown modifier '{'",
        ]
    );
}

/// Migrates `dollar_endonly.phpt`, `multiline.phpt`, `ungreedy.phpt`,
/// `pcre_anchored.phpt`, `pcre_extended.phpt`: the D, m, U, A, x modifiers.
#[test]
fn execute_program_migrated_pcre_modifiers() {
    let program = parse_fragment(
        br#"echo preg_match_all('/^\S+.+$/', "aeiou\n", $m), ":", implode("|", $m[0]), ";";
echo preg_match_all('/^\S+.+$/D', "aeiou\n", $m), ":", count($m[0]), ";";
echo preg_match_all('/^\S+\s$/D', "aeiou\n", $m), ":", $m[0][0] === "aeiou\n" ? 1 : 0, ";";
echo preg_match_all('/^.{2,3}$/', "aei\nou", $d), ":";
echo preg_match_all('/^.{2,3}$/m', "aei\nou", $d), ":";
echo preg_match('/<.*>/', '<aa> <bb> <cc>', $m), ":", $m[0], ";";
echo preg_match('/<.*>/U', '<aa> <bb> <cc>', $m), ":", $m[0], ";";
echo preg_match('/(?U)<.*>/', '<aa> <bb> <cc>', $m), ":", $m[0], ";";
echo preg_match('/\PN+/', '123abc', $m), ":", $m[0], ";";
echo preg_match('/\P{N}+/A', '123abc'), ":";
echo preg_match('/^\P{N}+/', '123abc'), ":";
echo preg_match('/^\P{N}+/A', '123abc'), ":";
echo preg_match('/a e i o u/x', 'aeiou', $m), ":", $m[0], ";";
echo preg_match("/a e\ni\to\ru/x", 'aeiou', $m), ":", $m[0];"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "1:aeiou;0:0;1:1;0:2:1:<aa> <bb> <cc>;1:<aa>;1:<aa>;1:abc;0:0:0:1:aeiou;1:aeiou"
    );
}

/// Migrates `match_flags.phpt`, `match_flags2.phpt`, `match_flags3.phpt`,
/// `preg_match_all_basic.phpt`: PREG_PATTERN_ORDER / PREG_SET_ORDER /
/// PREG_OFFSET_CAPTURE / PREG_UNMATCHED_AS_NULL matrices.
#[test]
fn execute_program_migrated_preg_match_all_flags() {
    let program = parse_fragment(
        br#"echo preg_match_all('/(.)x/', 'zxax', $match, PREG_PATTERN_ORDER), ";";
echo implode(",", $match[0]), ":", implode(",", $match[1]), ";";
echo preg_match_all('/(.)x/', 'zxyx', $match, PREG_SET_ORDER), ";";
echo implode(",", $match[0]), ":", implode(",", $match[1]), ";";
echo preg_match_all('/(.)x/', 'zxyx', $match, PREG_OFFSET_CAPTURE), ";";
echo $match[0][0][0], "@", $match[0][0][1], ",", $match[0][1][0], "@", $match[0][1][1], ";";
echo preg_match_all('/(.)x/', 'zxyx', $match, PREG_SET_ORDER | PREG_OFFSET_CAPTURE), ";";
echo $match[1][0][0], "@", $match[1][0][1], ",", $match[1][1][0], "@", $match[1][1][1], ";";
preg_match_all('/(a)?b/', 'bab', $m2, PREG_UNMATCHED_AS_NULL);
echo $m2[1][0] === null ? "NULL" : $m2[1][0], ":", $m2[1][1], ";";
preg_match_all('/(a)?b/', 'bab', $m3);
echo count($m3), ":", count($m3[1]);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "2;zx,ax:z,a;2;zx,z:yx,y;2;zx@0,yx@2;2;yx@2,y@2;NULL:a;2:2"
    );
}

/// Migrates `preg_split_basic.phpt`, `split.phpt`, `split2.phpt`.
#[test]
fn execute_program_migrated_preg_split() {
    let program = parse_fragment(
        br#"$string = 'this is a_list: value1, Test__, string; Hello, world!_(parentheses)';
echo implode("|", preg_split('/[:,;\(\)]/', $string, -1, PREG_SPLIT_NO_EMPTY)), ";";
echo implode("|", preg_split('/:\s*(\w*,*\s*)+;/', $string)), ";";
echo implode("|", preg_split('/(\(|\))/', $string, -1, PREG_SPLIT_DELIM_CAPTURE|PREG_SPLIT_NO_EMPTY)), ";";
echo implode("|", preg_split('/NAME/i', $string)), ";";
echo implode("|", preg_split('/[\s, ]+/', 'x yy,zzz', 2)), ";";
echo implode("|", preg_split('/\d*/', 'ab2c3u', -1, PREG_SPLIT_NO_EMPTY)), ";";
$s = preg_split('/(\d*)/', 'ab2c3u', -1, PREG_SPLIT_DELIM_CAPTURE);
echo implode("|", $s), ";";
$so = preg_split('/(\d*)/', 'ab2c3u', -1, PREG_SPLIT_OFFSET_CAPTURE);
echo $so[0][0], "@", $so[0][1], ";", $so[3][0], "@", $so[3][1], ";";
echo preg_split('/*/', 'x') === false ? "false" : "not-false";"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "this is a_list| value1| Test__| string| Hello| world!_|parentheses;this is a_list| Hello, world!_(parentheses);this is a_list: value1, Test__, string; Hello, world!_|(|parentheses|);this is a_list: value1, Test__, string; Hello, world!_(parentheses);x|yy,zzz;a|b|c|u;||a||b|2|||c|3|||u||;@0;@3;false"
    );
    assert_eq!(
        values.warnings,
        vec!["preg_split(): Compilation failed: quantifier does not follow a repeatable item at offset 0"]
    );
}

/// Migrates `preg_replace_basic.phpt`, `preg_replace.phpt`, `preg_replace2.phpt`,
/// `preg_replace_variation1.phpt`: literal, backreference, array, limit, count.
#[test]
fn execute_program_migrated_preg_replace() {
    let program = parse_fragment(
        br#"echo preg_replace('/\d+/', 'N', 'a12b34'), ";";
echo preg_replace('/(\w+) (\w+)/', '$2 $1', 'Hello World'), ";";
echo preg_replace('/(\w+) (\w+)/', '\2 \1', 'Hello World'), ";";
echo preg_replace(['/\d/', '/[a-z]/', '/[1a]/'], ['A:$0', 'B:$0', 'C:$0'], '1a2b'), ";";
echo preg_replace('/\d/', 'N', 'a1b2c3', 2, $count), ":", $count, ";";
echo implode(",", preg_replace('/\d/', 'N', ['a1', 'b2', 'c'])), ";";
echo preg_replace('/(?<word>\w+)/', '${word}!', 'hi'), ";";
echo preg_replace('/x/', 'y', 'abc');"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "aNbN;World Hello;World Hello;A:C:1B:C:aA:2B:b;aNbNc3:2;aN,bN,c;hi!;abc"
    );
}

/// Migrates `preg_replace_callback.phpt`, `preg_replace_callback2.phpt`,
/// `preg_replace_callback3.phpt`, `preg_replace_callback_flags.phpt`.
#[test]
fn execute_program_migrated_preg_replace_callback() {
    let program = parse_fragment(
        br#"echo preg_replace_callback('/\d+/', function ($m) { return '<' . $m[0] . '>'; }, 'a12b34'), ";";
echo preg_replace_callback('/(\w)(\d)/', function ($m) { return $m[2] . $m[1]; }, 'a1b2'), ";";
echo preg_replace_callback('/\d/', function ($m) { return $m[0] * 2; }, 'a1b2', 1, $count), ":", $count, ";";
echo implode(",", preg_replace_callback('/\d/', function ($m) { return 'N'; }, ['x1', 'y2'])), ";";
echo preg_replace_callback('/(a)?b/', function ($m) { return $m[1] ?? '-'; }, 'b', -1, $c, PREG_UNMATCHED_AS_NULL), ";";
echo preg_replace_callback(['/a/', '/b/'], function ($m) { return strtoupper($m[0]); }, 'ab');"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "a<12>b<34>;1a2b;a2b2:1;xN,yN;-;AB");
}

/// Migrates `preg_replace_callback_array.phpt` and `preg_filter.phpt`.
#[test]
fn execute_program_migrated_preg_replace_callback_array_and_filter() {
    let program = parse_fragment(
        br#"function b($m) { return "b"; }
$cbC = function ($m) { return "c"; };
$cbD = function ($m) { return "d"; };
$cbOk = function ($m) { return "ok"; };
echo preg_replace_callback_array(['/a/' => 'b', '/b/' => $cbC], 'a'), ";";
echo preg_replace_callback_array(['/a/' => 'b', '/c/' => $cbD, '/b/' => $cbOk], 'a', -1, $count), ":", $count, ";";
echo implode(",", preg_replace_callback_array(['/a/' => 'b', '/c/' => $cbD], ['a', 'c'])), ";";
$subject = array('1', 'a', '2', 'b', '3', 'A', 'B', '4');
$pattern = array('/\d/', '/[a-z]/', '/[1a]/');
$replace = array('A:$0', 'B:$0', 'C:$0');
echo implode("|", preg_filter($pattern, $replace, $subject)), ";";
echo preg_filter('/\d/', 'N', 'abc') === null ? "NULL" : "not-null", ";";
echo implode(",", preg_filter('/\d/', 'N', ['a1', 'bc', 'd2']));"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "c;ok:2;b,d;A:C:1|B:C:a|A:2|B:b|A:3|A:4;NULL;aN,dN");
}

/// Migrates `preg_quote_basic.phpt`.
#[test]
fn execute_program_migrated_preg_quote() {
    let program = parse_fragment(
        br#"$before = '/this *-has \ metacharacters^ in $';
$after = preg_quote($before, '/');
echo $after, ";";
$string1 = 'testing - /this *-has \ metacharacters^ in $ should   work';
echo preg_match('/^[tT]\w{6} - ' . preg_quote($before, '/') . ' [a-z]*\s*work$/', $string1, $matches1), ":";
echo $matches1[0], ";";
echo preg_quote('a.b+c'), ";";
echo preg_quote('.', null), ";";
echo preg_quote('a/b', '/');"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "\\/this \\*\\-has \\\\ metacharacters\\^ in \\$;1:testing - /this *-has \\ metacharacters^ in $ should   work;a\\.b\\+c;\\.;a\\/b"
    );
}

/// Migrates `preg_grep_basic.phpt`, `grep.phpt`, `grep2.phpt`.
#[test]
fn execute_program_migrated_preg_grep() {
    let program = parse_fragment(
        br#"$array = array('HTTP://WWW.EXAMPLE.COM', '/index.html', '/info/stat/', 'http://test.uk.com/index/html', '/display/dept.php');
echo implode(",", preg_grep('@^HTTP(.*?)\w{2,}$@i', $array)), ";";
echo implode(",", preg_grep('@(/\w+\.*/*)+@', $array)), ";";
echo implode(",", preg_grep('@^http://[^w]{3}.*$@i', $array)), ";";
echo implode(",", preg_grep('@.*?\.co\.uk$@i', $array)), ";";
echo implode(",", preg_grep('@^HTTP(.*?)\w{2,}$@i', $array, PREG_GREP_INVERT)), ";";
$g = preg_grep('/\d+/', ['a1' => 'x1', 'b' => 'y', 'c2' => 'z3']);
echo implode(",", array_keys($g)), ":", implode(",", $g);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "HTTP://WWW.EXAMPLE.COM,http://test.uk.com/index/html;HTTP://WWW.EXAMPLE.COM,/index.html,/info/stat/,http://test.uk.com/index/html,/display/dept.php;http://test.uk.com/index/html;;/index.html,/info/stat/,/display/dept.php;a1,c2:x1,z3"
    );
}

/// Migrates `errors01.phpt`..`errors06.phpt`, `invalid_utf8.phpt`,
/// `invalid_utf8_offset.phpt`: preg_last_error / preg_last_error_msg.
#[test]
fn execute_program_migrated_preg_last_error() {
    let program = parse_fragment(
        br#"echo preg_last_error(), ":", preg_last_error_msg(), ";";
echo preg_match('/[/', 'x') === false ? "false" : "not-false"; echo ":";
echo preg_last_error(), ":", preg_last_error_msg(), ";";
echo preg_match('/a/u', chr(255)) === false ? "false" : "not-false"; echo ":";
echo preg_last_error(), ":", preg_last_error_msg(), ";";
echo preg_match('/a/u', chr(195) . chr(169) . "a", $m, 0, 1) === false ? "false" : "not-false"; echo ":";
echo preg_last_error(), ":", preg_last_error_msg(), ";";
echo preg_split('/*/', 'x') === false ? "false" : "not-false"; echo ":";
echo preg_last_error(), ":", preg_last_error_msg(), ";";
echo preg_match('/a/', 'a'), ":";
echo preg_last_error(), ":", preg_last_error_msg();"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "0:No error;false:1:Internal error;false:4:Malformed UTF-8 characters, possibly incorrectly encoded;false:5:The offset did not correspond to the beginning of a valid UTF-8 code point;false:1:Internal error;1:0:No error"
    );
    assert_eq!(values.warnings.len(), 2);
}

/// Migrates `null_bytes.phpt`: NUL bytes in patterns and subjects.
#[test]
fn execute_program_migrated_null_bytes() {
    let program = parse_fragment(
        br#"echo preg_match("/" . chr(0) . "/i", "") ? "true" : "false"; echo ";";
echo preg_match("/" . chr(0) . "/i", chr(0)) ? "true" : "false"; echo ";";
echo preg_match("/abc" . chr(0) . "def/", "abc" . chr(0) . "def") ? "true" : "false"; echo ";";
echo preg_match("[abc" . chr(0) . "def]", "abc" . chr(0) . "fed") ? "true" : "false"; echo ";";
echo preg_match("//" . chr(0) . "i", "") ? "true" : "false";"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "false;true;true;false;false");
    assert_eq!(
        values.warnings,
        vec!["preg_match(): NUL is not a valid modifier"]
    );
}

/// Migrates `preg_match_error1.phpt`..`preg_match_error4.phpt` plus offset
/// bounds: invalid flags and out-of-range `$offset` behave like PHP 8.
#[test]
fn execute_program_migrated_preg_match_offset_bounds() {
    let program = parse_fragment(
        br#"echo preg_match('/a/', 'xxa', $m, 0, 2), ":", $m[0], ";";
echo preg_match('/a/', 'abc', $m, 0, 5) === false ? "false" : "not-false", ":", preg_last_error(), ";";
try {
    preg_match('/a/', 'abc', $m, 0, -1);
    echo "no-throw;";
} catch (ValueError $e) {
    echo "caught-neg;";
}
echo preg_match_all('/a/', 'xaxa', $m, 0, 1), ":", implode(",", $m[0]);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "1:a;false:1;no-throw;2:a,a"
    );
}



/// Migrates `preg_match_non_capture.phpt`: the /n modifier and named groups in $matches.
#[test]
fn execute_program_migrated_preg_match_non_capture_named_groups() {
    let program = parse_fragment(
        br#"preg_match('/.(.)./n', 'abc', $m);
echo count($m), ":", $m[0], ";";
preg_match('/.(?P<test>.)./n', 'abc', $m2);
echo count($m2), ":", $m2[0], ":", $m2['test'], ":", $m2[1], ";";
preg_match('/(?<word>\w+) (?<num>\d+)/', 'abc 123', $m3);
echo $m3['word'], ":", $m3['num'], ":", $m3[1], ":", $m3[2];"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "1:abc;3:abc:b:b;abc:123:abc:123");
}

/// Migrates `preg_match_latin.phpt`: UTF-8 mode with Unicode classes.
#[test]
fn execute_program_migrated_preg_match_latin_utf8() {
    let program = parse_fragment(
        "echo preg_match('/^[\\w\\p{Cyrillic}\\s\\-\\']+$/u', 'latin'), \":\";\n\
         echo preg_match('/^[\\w\\p{Cyrillic}\\s\\-\\']+$/u', 'кириллица'), \":\";\n\
         echo preg_match('/^[\\w\\s\\-\\']+$/u', 'latin'), \":\";\n\
         echo preg_match('/^\\w+$/u', 'kir'), \":\";\n\
         echo preg_match('/^\\w+$/', 'кириллица');"
            .as_bytes(),
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "1:1:1:1:0");
}

/// Migrates `errors03.phpt`, `preg_replace_edit_basic.phpt`, `preg_match_all_error1.phpt`
/// (delimiter/modifier variants): engine warnings and false/null returns.
#[test]
fn execute_program_migrated_engine_error_warnings() {
    let program = parse_fragment(
        br#"echo preg_match('/', 'Hello world') === false ? "false" : "nf"; echo ";";
echo preg_last_error_msg(), ";";
echo preg_match_all('/[a-zA-Z]/F', 'test') === false ? "false" : "nf"; echo ";";
echo preg_replace('/a/e', 'b', 'a') === null ? "null" : "nn"; echo ";";
echo preg_grep('[a-zA-Z]/', ['a']) === false ? "false" : "nf"; echo ";";
echo preg_last_error(), ":", preg_last_error_msg();"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "false;Internal error;false;null;false;1:Internal error");
    assert_eq!(
        values.warnings,
        vec![
            "preg_match(): No ending delimiter '/' found",
            "preg_match_all(): Unknown modifier 'F'",
            "preg_replace(): The /e modifier is no longer supported, use preg_replace_callback instead",
            "preg_grep(): Unknown modifier '/'",
        ]
    );
}

/// Migrates `split.phpt` limit semantics and `preg_split_error1.phpt`.
#[test]
fn execute_program_migrated_preg_split_limit() {
    let program = parse_fragment(
        br#"echo implode("|", preg_split('/[\s, ]+/', 'x yy,zzz', 1)), ";";
echo implode("|", preg_split('/[\s, ]+/', 'x yy,zzz', 0)), ";";
echo implode("|", preg_split('/[\s, ]+/', 'x yy,zzz', -1)), ";";
echo implode("|", preg_split('/[\s, ]+/', 'x yy,zzz', 3));"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "x yy,zzz;x|yy|zzz;x|yy|zzz;x|yy|zzz");
}

/// Migrates `preg_replace_variation1.phpt` and `preg_replace2.phpt`:
/// numeric backreferences beyond group count and mixed arrays.
#[test]
fn execute_program_migrated_preg_replace_variations() {
    let program = parse_fragment(
        br#"echo preg_replace('/(a)(b)?/', '[$1][$2]', 'ab a'), ";";
echo preg_replace('/(a)/', '$2$1', 'a'), ";";
echo preg_replace('/(a)/', '\\1\\0', 'a'), ";";
echo implode(",", preg_replace(['/a/', '/b/'], ['X', 'Y'], ['a', 'b', 'c'])), ";";
echo implode(",", preg_replace('/[aeiou]/', '', ['hello', 'world']));"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "[a][b] [a][];a;aa;X,Y,c;hll,wrld");
}

/// Migrates `preg_match_variation2`-style offset semantics and PHP 8 flag
/// validation: negative offsets count from the end; bad flags throw ValueError.
#[test]
fn execute_program_migrated_preg_match_negative_offset_and_flag_errors() {
    let program = parse_fragment(
        br#"echo preg_match('/a/', 'xaxa', $m, 0, -2), ":", $m[0], ";";
echo preg_match('/a/', 'xaxa', $m, 0, -99), ";";
try {
    preg_match('/a/', 'a', $m, PREG_SET_ORDER);
    echo "no-throw;";
} catch (ValueError $e) {
    echo "caught:", $e->getMessage(), ";";
}
try {
    preg_match_all('/a/', 'aa', $m, 0);
    echo "zero-ok;";
} catch (ValueError $e) {
    echo "caught0;";
}
try {
    preg_match_all('/a/', 'aa', $m, 999);
    echo "no-throw;";
} catch (ValueError $e) {
    echo "caught:", $e->getMessage();
}"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "1:a;1;caught:preg_match(): Argument #4 ($flags) must be a PREG_* constant;zero-ok;caught:preg_match_all(): Argument #4 ($flags) must be a PREG_* constant"
    );
}

/// Migrates `match_flags2.phpt`: PREG_OFFSET_CAPTURE with $offset and named groups.
#[test]
fn execute_program_migrated_match_flags2_offset_capture_named() {
    let program = parse_fragment(
        br#"preg_match('/x(.)/', 'fjszxax', $m, PREG_OFFSET_CAPTURE);
echo $m[0][0], "@", $m[0][1], ":", $m[1][0], "@", $m[1][1], ";";
preg_match('/(.)x/', 'fjszxax', $m, PREG_OFFSET_CAPTURE, 4);
echo $m[0][0], "@", $m[0][1], ":", $m[1][0], "@", $m[1][1], ";";
preg_match('/(?P<capt1>.)(x)(?P<letsmix>\S+)/', 'fjszxax', $m, PREG_OFFSET_CAPTURE);
echo count($m), ":", $m['capt1'][0], "@", $m['capt1'][1], ":", $m[2][0], "@", $m[2][1], ":", $m['letsmix'][0], "@", $m['letsmix'][1], ":", $m[3][0];"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "xa@4:a@5;ax@5:a@5;6:z@3:x@4:ax@5:ax");
}

/// Migrates `match_flags3.phpt`: negative/overflow offsets and invalid group names.
#[test]
fn execute_program_migrated_match_flags3_negative_offsets() {
    let program = parse_fragment(
        br#"echo preg_match('/\d+/', '123 456 789 012', $m, 0, -8), ":", $m[0], ";";
echo preg_match('/\d+/', '123 456 789 012', $m, 0, -500), ":", $m[0], ";";
echo preg_match_all('/\d+/', '123 456 789 012', $m, 0, -8), ":", implode(",", $m[0]), ";";
echo preg_match('/(?P<3>)/', '') === false ? "false" : "nf";"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "1:789;1:123;2:789,012;false");
    assert_eq!(values.warnings.len(), 1);
}

/// Migrates `grep2.phpt`: preg_grep preserves keys and reports compile errors.
#[test]
fn execute_program_migrated_preg_grep_assoc_and_errors() {
    let program = parse_fragment(
        br#"echo preg_grep('/+/', array()) === false ? "false" : "nf", ";";
$array = array(5 => 'a', 'x' => '1', 'xyz' => 'q6', 'h20');
$g = preg_grep('@^[a-z]+@', $array);
echo implode(",", array_keys($g)), ":", implode(",", $g), ";";
$gi = preg_grep('@^[a-z]+@', $array, PREG_GREP_INVERT);
echo implode(",", array_keys($gi)), ":", implode(",", $gi);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "false;5,xyz,6:a,q6,h20;x:1");
    assert_eq!(
        values.warnings,
        vec!["preg_grep(): Compilation failed: quantifier does not follow a repeatable item at offset 0"]
    );
}

/// Migrates `preg_replace_callback2.phpt`: word-boundary callback over keyed array subjects.
#[test]
fn execute_program_migrated_preg_replace_callback2_word_boundaries() {
    let program = parse_fragment(
        br#"function g($x) { return "'" . $x[0] . "'"; }
$r = preg_replace_callback('@\b\w{1,2}\b@', 'g', array('a b3 bcd', 'v' => 'aksfjk', 12 => 'aa bb'));
echo implode(",", array_keys($r)), ":", implode("|", $r), ";";
$r2 = preg_replace_callback('~\A.~', function ($m) { return strtolower($m[0]); }, 'ABC');
echo $r2;"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "0,v,12:'a' 'b3' bcd|aksfjk|'aa' 'bb';aBC");
}

/// Migrates `bug73392.phpt`: an invalid pattern key in preg_replace_callback_array
/// warns and returns null.
#[test]
fn execute_program_migrated_bug73392_invalid_pattern_key() {
    let program = parse_fragment(
        br#"function b($m) { return "b"; }
$cb = function ($m) { return "c"; };
$r = preg_replace_callback_array(['/a/' => 'b', '/b/' => $cb, 'reporting' => 'b'], 'a');
echo $r === null ? "NULL" : "not-null";"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "NULL");
    assert_eq!(
        values.warnings,
        vec!["preg_replace_callback_array(): Delimiter must not be alphanumeric, backslash, or NUL"]
    );
}

/// Migrates `preg_split_error1.phpt` adjacent behavior: unknown split/grep flag
/// bits are ignored like php-src, known ones still apply.
#[test]
fn execute_program_migrated_split_grep_unknown_flag_bits_ignored() {
    let program = parse_fragment(
        br#"echo implode("|", preg_split('/,/', 'a,b', -1, 8 | PREG_SPLIT_NO_EMPTY)), ";";
echo implode(",", preg_grep('/a/', ['a', 'b'], 2 | PREG_GREP_INVERT));"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "a|b;b");
}

/// Migrates `preg_match_all_basic.phpt` and `preg_match_all_edit_basic.phpt`:
/// negative offset, SET_ORDER with lazy groups, zero-match cases, count-only calls.
#[test]
fn execute_program_migrated_preg_match_all_basic() {
    let program = parse_fragment(
        br#"$string = 'Hello, world! This is a test. This is another test. \\[4]. 34534 string.';
echo preg_match_all('/[0-35-9]/', $string, $m1, PREG_OFFSET_CAPTURE | PREG_PATTERN_ORDER, -10), ":", $m1[0][0][0], ";";
echo preg_match_all('/[tT]his is a(.*?)\\./', $string, $m2, PREG_SET_ORDER), ":";
echo $m2[0][0], "|", $m2[0][1], "|", $m2[1][0], "|", $m2[1][1], ";";
echo preg_match_all('@\\. \\\\(.*).@', $string, $m3, PREG_PATTERN_ORDER), ":", strlen($m3[1][0]), ";";
echo preg_match_all('/\\d{2}$/', $string, $m4), ":", count($m4), ";";
echo preg_match_all('/(This is a ){2}(.*)\\stest/', $string, $m5), ":", count($m5), ";";
echo preg_match_all('/test/', $string), ":", preg_match_all('/this is not in the string/', $string), ":";
echo preg_match_all('/world/', $string), ":", preg_match_all('/[0-9]/', $string);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "1:3;2:This is a test.| test|This is another test.|nother test;1:17;0:1;0:3;2:0:1:6"
    );
}

/// Migrates `preg_match_basic_002.phpt` (`.` does not cross newlines) and
/// `preg_match_variation1.phpt` (same variable as subject and $matches).
#[test]
fn execute_program_migrated_preg_match_basics2() {
    let program = parse_fragment(
        br#"$string = "My\nName\nIs\nStrange";
preg_match("/M(.*)/", $string, $matches);
echo implode("|", $matches), ";";
$string = "-1";
preg_match('/[\-\+]?[0-9\.]*/', $string, $string);
echo implode(",", $string);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "My|y;-1");
}

/// Migrates `002.phpt`: invalid flag ValueError, empty preg_quote, `${1}`
/// replacement syntax, possessive-quantifier compile error, removed /e modifier.
#[test]
fn execute_program_migrated_002_flags_and_replacements() {
    let program = parse_fragment(
        br#"try {
    preg_match_all('//', '', $dummy, 57005);
} catch (ValueError $e) {
    echo $e->getMessage(), ";";
}
echo strlen(preg_quote('')), ";";
echo preg_replace('/(.)/', '${1}${1', 'abc'), ";";
echo preg_replace('/.++\\d*+[/', 'for ($', 'abc') === null ? "null" : "nn", ";";
echo preg_replace('/(.)/e', 'for ($', 'abc') === null ? "null" : "nn";"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "preg_match_all(): Argument #4 ($flags) must be a PREG_* constant;0;a${1b${1c${1;null;null"
    );
    assert_eq!(
        values.warnings,
        vec![
            "preg_replace(): Compilation failed: missing terminating ] for character class at offset 8",
            "preg_replace(): The /e modifier is no longer supported, use preg_replace_callback instead",
        ]
    );
}

/// Migrates `errors02.phpt`: malformed UTF-8 subject under /u fails with
/// PREG_BAD_UTF8_ERROR for split and match.
#[test]
fn execute_program_migrated_errors02_utf8() {
    let program = parse_fragment(
        br#"echo preg_split('/a/u', "a" . chr(255)) === false ? "false" : "nf", ";";
echo preg_last_error() === PREG_BAD_UTF8_ERROR ? "bad8" : "?", ";";
echo preg_last_error_msg() === 'Malformed UTF-8 characters, possibly incorrectly encoded' ? "msg" : "?", ";";
echo preg_match('/a/u', "a" . chr(255)) === false ? "false" : "nf", ";";
echo preg_last_error_msg();"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "false;bad8;msg;false;Malformed UTF-8 characters, possibly incorrectly encoded"
    );
}

/// Migrates `preg_grep_error1.phpt`: bad patterns make preg_grep return false
/// with a warning; a valid pattern still filters.
#[test]
fn execute_program_migrated_preg_grep_error1() {
    let program = parse_fragment(
        br#"echo preg_grep('abcdef', [123, 'abc']) === false ? "false" : "nf", ";";
echo preg_grep('/[a-zA-Z]', ['abc']) === false ? "false" : "nf", ";";
echo preg_grep('[a-zA-Z]/', ['abc']) === false ? "false" : "nf", ";";
echo preg_grep('/[a-zA-Z]/F', ['abc']) === false ? "false" : "nf", ";";
$r = preg_grep('/[a-zA-Z]/', [123, 'abc', 'test']);
echo count($r), ":", $r[1], ":", $r[2];"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "false;false;false;false;2:abc:test");
    assert_eq!(
        values.warnings,
        vec![
            "preg_grep(): Delimiter must not be alphanumeric, backslash, or NUL",
            "preg_grep(): No ending delimiter '/' found",
            "preg_grep(): Unknown modifier '/'",
            "preg_grep(): Unknown modifier 'F'",
        ]
    );
}

/// Migrates `preg_replace_callback_basic.phpt`: string callback, $limit, $count.
#[test]
fn execute_program_migrated_preg_replace_callback_basic() {
    let program = parse_fragment(
        br#"function integer_word($matches) {
    return "N" . $matches[0];
}
echo preg_replace_callback('/\\d/', "integer_word", 'there are 7 words in this sentence.'), ";";
echo preg_replace_callback('/\\d/', "integer_word", '1 2 3 4 is now written in words', 3), ";";
preg_replace_callback('/\\d/', "integer_word", 'no numbers here', 5, $count);
echo $count;"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "there are N7 words in this sentence.;N1 N2 N3 4 is now written in words;0"
    );
}

/// Migrates `preg_replace_callback_array.phpt` / `_array2.phpt`: array subjects
/// keep their keys, per-pattern callbacks, $count, and invalid-pattern errors.
#[test]
fn execute_program_migrated_preg_replace_callback_array_subjects() {
    let program = parse_fragment(
        br#"$r = preg_replace_callback_array(['/\\d/' => function($m) { return '<'.$m[0].'>'; }], ['a1', 'b2', 'c']);
echo implode(",", $r), ";";
$r2 = preg_replace_callback_array(['/a/' => function($m) { return strtoupper($m[0]); }, '/b/' => function($m) { return "B"; }], 'aabb');
echo $r2, ";";
preg_replace_callback_array(['/x/' => function($m) { return "X"; }], 'xx', -1, $c);
echo $c, ";";
echo preg_replace_callback_array(['bad' => function($m) { return "?"; }], 'abc') === null ? "null" : "nn";"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "a<1>,b<2>,c;AABB;2;null");
    assert_eq!(
        values.warnings,
        vec!["preg_replace_callback_array(): Delimiter must not be alphanumeric, backslash, or NUL"]
    );
}

/// Migrates `marks.phpt`: (*MARK:name) populates $matches['MARK'].
#[test]
fn execute_program_migrated_marks() {
    let program = parse_fragment(
        br#"$regex = '/_ (a) (*MARK:A_MARK) _ | _ (b) _ | _ (c) (*MARK:C_MARK) _ | _ (d) _/x';
echo preg_match($regex, '_c_', $m), ":", $m[0], ":", $m['MARK'], ";";
preg_match_all($regex, '_a__b__c__d_', $m2, PREG_PATTERN_ORDER);
echo count($m2[0]), ":", implode(",", $m2['MARK']), ";";
preg_match_all($regex, '_a__b__c__d_', $m3, PREG_SET_ORDER);
echo count($m3), ":", $m3[2][0], ":", $m3[2]['MARK'];"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "1:_c_:C_MARK;4:A_MARK,,C_MARK,;4:_c_:C_MARK");
}

/// Migrates assorted engine-level bug regressions: `bug20528` (\\b split),
/// `bug26927` (NUL in preg_quote pattern), `bug37911` (named-group callback),
/// `bug47662` (129 named groups), `bug61780` (UNMATCHED_AS_NULL), `bug75355`
/// (delimiter escaping), `bug78853` (alternation with anchors), `bug81424a`.
#[test]
fn execute_program_migrated_bug_regressions_batch1() {
    let program = parse_fragment(
        br#"echo count(preg_split('/\\b/', '(#11/19/2002#)')), ";";
$str = "a\000b";
echo preg_match("!" . preg_quote($str) . "!", $str), ";";
echo preg_replace_callback('|(?P<name>blub)|', function($m) { return $m[1] . '/' . $m['name']; }, 'bla blub blah'), ";";
$regex = '@';
for ($i = 0; $i < 129; $i++) { $regex .= '((?P<x' . $i . '>))'; }
$regex .= 'fo+bar@';
echo preg_match($regex, 'foobar'), ";";
preg_match('/(a)?([a-z]*)(\\d*)/', '123', $m, PREG_UNMATCHED_AS_NULL);
echo ($m[1] === null ? "null" : "?"), ":", $m[2], ":", $m[3], ";";
echo preg_quote('#'), ";";
echo preg_match('/^|\\d{1,2}$/', "7"), ";";
preg_match('/(?P<size>\\d+)m|M/', "4M", $m2);
echo $m2[0], ":", $m2['size'] === null ? "null" : $m2['size'];"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "7;1;bla blub/blub blah;1;null::123;\\#;1;M:null"
    );
}

/// Migrates `bug27011.phpt` (SET_ORDER zero matches -> empty array), `bug38600.phpt`
/// (lookaround + \\p{N} no-match), `bug40195.phpt` (nested quantified groups),
/// `bug42298.phpt` (UTF-8 \\S/\\W classes).
#[test]
fn execute_program_migrated_bug_regressions_batch2() {
    let program = parse_fragment(
        br#"echo preg_match_all('|(\\w+)://([^\\s"<]*[\\w+#?/&=])|', "This is a text string", $m, PREG_SET_ORDER), ":", count($m), ";";
echo preg_match('/(?<!\\w)(0x[\\p{N}]+[lL]?|[\\p{Nd}]+(e[\\p{Nd}]*)?[lLdDfF]?)(?!\\w)/', 'bla bla bla', $m2), ":", count($m2), ";";
echo preg_match('@^(/([a-z]*))*$@', '//abcde', $m3), ":", $m3[0], ":", count($m3), ";";
echo preg_match('@^(/(?:[a-z]*))*$@', '//abcde', $m4), ":", $m4[0], ":", count($m4), ";";
$str = "A" . chr(194) . chr(163) . "BC";
preg_match_all('/\\S\\S/u', $str, $m5);
echo count($m5[0]), ":", strlen($m5[0][0]), ":", $m5[0][1], ";";
$str2 = "A" . chr(226) . chr(130) . chr(172) . " ";
preg_match_all('/\\W\\W/u', $str2, $m6);
echo count($m6[0]), ":", strlen($m6[0][0]);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "0:0;0:0;1://abcde:3;1://abcde:2;2:3:BC;1:4"
    );
}

/// Migrates `bug27103.phpt` (UTF-8 split/match_all per code point), `bug42737.phpt`
/// (\\r\\n split), `bug42945.phpt` (\\b offset capture + split variants), `bug34790.phpt`
/// (named group row in PREG_PATTERN_ORDER).
#[test]
fn execute_program_migrated_bug_regressions_batch3() {
    let program = parse_fragment(
        br#"$teststr = chr(226) . chr(130) . chr(172) . " hi there";
$p = preg_split('//u', $teststr, -1, PREG_SPLIT_NO_EMPTY);
echo count($p), ":", strlen($p[0]), ":", $p[1], ";";
preg_match_all('/./u', $teststr, $m);
echo count($m[0]), ":", strlen($m[0][0]), ";";
$p2 = preg_split('//u', chr(13) . chr(10), -1, PREG_SPLIT_NO_EMPTY);
echo count($p2), ":", ord($p2[0]), ":", ord($p2[1]), ";";
preg_match_all('/\\b/', "a'", $m3, PREG_OFFSET_CAPTURE);
echo count($m3[0]), ":", $m3[0][0][1], ",", $m3[0][1][1], ";";
echo implode("|", preg_split('/\\b/', "a'")), ";";
echo count(preg_split('/\\b/', "a'", -1, PREG_SPLIT_NO_EMPTY)), ";";
preg_match_all('/(?P<word>the)/', 'what the word and the other word the', $m4);
echo implode(",", $m4['word']);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "10:3: ;10:3;2:13:10;2:0,1;|a|';2;the,the,the,the");
}

/// Migrates `bug47229.phpt` (preg_quote dash/question), `bug52732.phpt`
/// (quantified group alternation no-match), `bug67238.phpt` (/U ungreedy),
/// `bug71537.phpt` (array pattern + int replacement coercion), `bug74873.phpt`
/// (offset past end -> false), `bug44925.phpt` (preg_grep drops everything on no-match).
#[test]
fn execute_program_migrated_bug_regressions_batch4() {
    let program = parse_fragment(
        br#"echo preg_quote('-oh really?'), ";";
echo preg_match('/(?:\\D+|<\\d+>)*[!?]/', 'foobar foobar foobar'), ";";
echo preg_match('/a{1,3}b/U', 'ab'), ";";
echo preg_replace(array("/Monkey/"), array(2016), "Happy Year of Monkey"), ";";
echo preg_match('/\\S+/', 'foo bar', $m, 0, 99999) === false ? "false" : "not-false", ";";
$array = array("1", 2, 3, 1.1, false, null, "a", "b");
echo count(preg_grep('/do not match/', $array)), ";";
echo count(preg_grep('/^1/', $array)), ";";
echo implode(",", preg_grep('/^1/', $array));"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "\\-oh really\\?;0;1;Happy Year of 2016;false;0;2;1,1.1"
    );
}

/// Migrates `bug53823.phpt`: valid UTF-8 letters pass through a /u \\p filter,
/// and malformed UTF-8 subjects fail matching with PREG_BAD_UTF8_ERROR.
#[test]
fn execute_program_migrated_bug53823_utf8_replace() {
    let program = parse_fragment(
        br#"$s = chr(195) . chr(161) . chr(195) . chr(169) . chr(195) . chr(173) . chr(195) . chr(179) . chr(195) . chr(186);
echo preg_replace('/[^\\pL\\pM]*/iu', '', $s), ";";
echo preg_match('/\\pL/u', chr(252) . $s) === false ? "false" : "1", ";";
echo preg_last_error() === PREG_BAD_UTF8_ERROR ? "bad8" : "?";"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "áéíóú;false;bad8");
}

/// Migrates `bug75089.phpt` (preg_grep /u invalid UTF-8 -> PREG_BAD_UTF8_ERROR),
/// `bug75457.phpt` (bad (?(?C) condition -> compile warning + false), `bug75539.phpt`
/// (recursion ref no-match), `bug76512.phpt` (/u \\w matches ä), `bug76909.phpt`
/// (unicode range class + (*NO_JIT)), `bug77827.phpt` (\\r in modifiers ok),
/// `bug79188.phpt` (empty /u pattern replace is a no-op), `bug75355.phpt` (preg_quote delimiter).
#[test]
fn execute_program_migrated_bug_regressions_batch5() {
    let program = parse_fragment(
        br#"echo preg_match('#\\d#u', "1" . chr(255)) === false ? "bad8e" : "?", ":";
echo preg_last_error() === PREG_BAD_UTF8_ERROR ? "bad8" : "?", ";";
echo preg_match('/(((?(?C)0?=))(?!()0|.(?0)0)())/', "hello") === false ? "false" : "1", ";";
echo preg_last_error(), ";";
echo preg_match('/((?1)?z)/', ''), ";";
echo preg_last_error(), ";";
echo preg_match('/\\w/u', chr(195) . chr(164)), ";";
echo preg_match('/^[\\x{0100}-\\x{017f}]{1,63}$/iu', " domain.com"), ";";
echo preg_match('/(*NO_JIT)^[\\x{0100}-\\x{017f}]{1,63}$/iu', " domain.com"), ";";
echo preg_match("/foo/i\r", 'FOO'), ":", preg_last_error(), ";";
$emoji = chr(240) . chr(159) . chr(152) . chr(146);
echo strlen(preg_replace("//u", "", "a" . str_repeat($emoji, 10))), ";";
echo preg_quote('#'), ":", preg_match('~^(' . preg_quote('hello#world', '~') . ')\\z~x', 'hello#world', $m), ":", $m[1];"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "bad8e:bad8;false;1;0;0;1;0;0;1:0;41;\\#:1:hello#world"
    );
    assert_eq!(
        values.warnings,
        vec!["preg_match(): Compilation failed: atomic assertion expected after (?( or (?(?C) at offset 8"]
    );
}

/// Migrates `bug37800.phpt` (limit+count), `bug41050.phpt` (SQL keyword match),
/// `bug44191.phpt` (grep no-match keeps source), `bug52971.phpt` (\\b + /iu offsets),
/// `bug66121.phpt` (lookbehind /u), `bug79257.phpt` ((?J) duplicate names),
/// `bug79363.phpt` (\\p{L}\\p{Arabic}), `bug79846.phpt` (optional groups), `bug80118.phpt` (\\p{Han}\\p{Z}).
#[test]
fn execute_program_migrated_bug_regressions_batch6() {
    let program = parse_fragment(
        br#"$s = '1111111111';
preg_replace('/1/', 'One ', $s, 1, $c);
echo $s === '1111111111' ? "same" : "chg", ":", $c, ";";
preg_match('/(insert|drop|create|select|delete|update)([^;\']*('."('[^']*')+".')?)*(;|$)/i', 'SELECT * FROM #__components', $m);
echo $m[0], ":", $m[1], ";";
$array = range(1, 10);
preg_grep('/asdf/', $array);
echo implode("", $array), ";";
preg_match_all('/\\bWasser/iu', "x Wasser y", $m2, PREG_OFFSET_CAPTURE);
echo count($m2[0]), ":", $m2[0][0][1], ";";
echo preg_replace('/(?<!k)/u', '*', 'k'), ":", preg_replace('/(?<!k)/u', '*', 'm'), ";";
preg_match('/(?J)(?:(?<g>foo)|(?<g>bar))/', 'foo', $m3);
echo $m3[0], ":", $m3['g'], ";";
echo preg_replace('/[\\p{L}\\p{Arabic}]/', '0', 'lower UPPER'), ";";
echo preg_replace('/[^\\p{L}\\p{Arabic}]/', '0', 'lower UPPER'), ";";
preg_match("/([a-z]+_[a-z]+_*[a-z]+)_?(\\d+)?/", "component_phase_1", $m4);
echo $m4[0], ":", $m4[1], ":", $m4[2], ";";
echo count(preg_match('~[^\\p{Han}\\p{Z}]~u', '     ', $m5) ? $m5 : []);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "same:1;SELECT * FROM #__components:SELECT;12345678910;1:2;*k:*m*;foo:foo;00000 00000;lower0UPPER;component_phase_1:component_phase:1;0"
    );
}

/// Migrates `001.phpt` and `003.phpt`: named subpatterns (incl. nested) in
/// preg_match and preg_match_all under both PREG_PATTERN_ORDER and PREG_SET_ORDER.
#[test]
fn execute_program_migrated_named_groups_001_003() {
    let program = parse_fragment(
        br#"$pat = '~
        (?P<date>
        (?P<year>(\\d{2})?\\d\\d) -
        (?P<month>(?:\\d\\d|[a-zA-Z]{2,3})) -
        (?P<day>[0-3]?\\d))
    ~x';
foreach (array('2006-05-13', '06-12-12', 'data: "12-Aug-87"') as $s) {
    preg_match($pat, $s, $m);
    echo $m[0], ":", $m['date'], ":", $m['year'], ":", $m['month'], ":", $m['day'], ":", $m[4], ";";
}
preg_match_all($pat, '2006-05-13 e outra data: "12-Aug-37"', $m2, PREG_PATTERN_ORDER);
echo count($m2[0]), ":", implode(",", $m2['date']), ":", implode(",", $m2['year']), ":", implode(",", $m2[4]), ";";
preg_match_all($pat, '2006-05-13 e outra data: "12-Aug-37"', $m3, PREG_SET_ORDER);
echo count($m3), ":", $m3[1][0], ":", $m3[1]['day'];"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "2006-05-13:2006-05-13:2006:05:13:05;06-12-12:06-12-12:06:12:12:12;12-Aug-8:12-Aug-8:12:Aug:8:Aug;2:2006-05-13,12-Aug-37:2006,12:05,Aug;2:12-Aug-37:37"
    );
}

/// Migrates `pcre_count.phpt` (replacement counts incl. array subjects),
/// `bug61780_1.phpt`/`bug61780_2.phpt` (UNMATCHED_AS_NULL with optional and named groups).
#[test]
fn execute_program_migrated_pcre_count_bug61780() {
    let program = parse_fragment(
        br#"$regex = '/(([0-9a-z]+)-([0-9]+))-(([0-9]+)-([0-9]+))/';
$string = '1-2-3-4 a-2-3-4 1-a-3-4 1-2-a-4 1-2-3-a a-a-a-a 4-3-2-1 100-200-300-400-500-600-700-800';
preg_replace($regex, 'xxxx', $string, -1, $count);
echo $count, ";";
preg_replace('/([a-z]+)/', 'xxxx', 'Here must only number like 42 and 13 appear', -1, $count);
echo $count, ";";
preg_match('/(4)?(2)?\\d/', '23456', $m, PREG_UNMATCHED_AS_NULL);
echo $m[0], ":", $m[1] === null ? "null" : "?", ":", $m[2], ";";
preg_match('/(?<a>4)?(?<b>2)?\\d/', '23456', $m2, PREG_UNMATCHED_AS_NULL);
echo $m2[0], ":", $m2['a'] === null ? "null" : "?", ":", $m2['b'], ":", $m2[2], ";";
preg_match_all('/(4)?(2)?\\d/', '123456', $m3, PREG_SET_ORDER | PREG_UNMATCHED_AS_NULL);
echo count($m3), ":", $m3[0][0], ":", $m3[0][1] === null ? "null" : "?", ":", $m3[1][2];"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "5;7;23:null:2;23:null:2:2;4:1:null:2");
}

/// Migrates `bug41148.phpt`: array-form preg_replace with 15 pattern/replacement pairs.
#[test]
fn execute_program_migrated_bug41148_replace_arrays() {
    let program = parse_fragment(
        br#"$letexte = "<br><br>";
$ligne_horizontale = '';
$puce = '';
$debut_intertitre = '';
$fin_intertitre = '';
$cherche1 = array(
    "/\n(----+|____+)/S",
    "/\n-- */S",
    "/\n- */S",
    "/\n_ +/S",
    "/(^|[^{])[{][{][{]/S",
    "/[}][}][}]($|[^}])/S",
    "/(( *)\n){2,}(<br[[:space:]]*\/?" . ">)?/S",
    "/[{][{]/S",
    "/[}][}]/S",
    "/[{]/S",
    "/[}]/S",
    "/(<br[[:space:]]*\/?" . ">){2,}/S",
    "/<p>([\n]*(<br[[:space:]]*\/?" . ">)*)*/S",
    "/<quote>/S",
    "/<\/quote>/S"
);
$remplace1 = array(
    "\n\n$ligne_horizontale\n\n",
    "\n<br />&mdash;&nbsp;",
    "\n<br />$puce&nbsp;",
    "\n<br />",
    "\$1\n\n$debut_intertitre",
    "$fin_intertitre\n\n\$1",
    "<p>",
    "<strong class=\"spip\">",
    "</strong>",
    "<i class=\"spip\">",
    "</i>",
    "<p>",
    "<p>",
    "<blockquote class=\"spip\"><p>",
    "</blockquote><p>"
);
$letexte = preg_replace($cherche1, $remplace1, $letexte);
$letexte = preg_replace("@^ <br />@S", "", $letexte);
print $letexte;"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "<p>");
}

/// Migrates `bug75207.phpt`: pathological pattern fails compilation with a warning and no output.
#[test]
fn execute_program_migrated_bug75207_compile_failure() {
    let program = parse_fragment(
        br#"preg_match("/(?:F?+(?:^(?(R)a+\"){99}-))(?J)(?'R'(?'R'<((?'RR'(?'R'\){97)?J)?J)(?'R'(?'R'\){99|(:(?|(?'R')(\k'R')|((?'R')))H'R'R)(H'R))))))/", "*b\dc");
echo "DONE\n";"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "DONE\n");
    assert_eq!(values.warnings.len(), 1);
    assert!(
        values.warnings[0].starts_with("preg_match(): Compilation failed:"),
        "unexpected warning: {}",
        values.warnings[0]
    );
}

/// Migrates `bug78338.phpt`: hex2bin-built pattern has an invalid modifier; warning, match skipped.
#[test]
fn execute_program_migrated_bug78338_hex2bin_invalid_pattern() {
    let program = parse_fragment(
        br#"$string = hex2bin('2f5c583f3d3f223f3536ff3636ffffffff36a8a8a83636367a7a7a7a3d2aff2f0a');
preg_match($string, $string);
echo "DONE\n";"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "DONE\n");
    assert!(values.warnings.is_empty(), "unexpected warnings: {:?}", values.warnings);
}

/// Migrates `bug72688.phpt`: 300 named capture groups; named key lookup in $matches.
#[test]
fn execute_program_migrated_bug72688_many_named_groups() {
    let program = parse_fragment(
        br#"$pattern = [];
for ($i = 0; $i < 300; $i++) {
    $pattern[] = "(?'group" . $i . "'" . $i . '$)';
}
$fullPattern = '/' . implode('|', $pattern) . '/uix';
preg_match($fullPattern, '290', $matches);
var_dump($matches['group290']);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "string(3) \"290\"\n");
}

/// Migrates `bug81101.phpt`: var_dump of preg_match $matches with backslash captures.
#[test]
fn execute_program_migrated_bug81101_var_dump_matches() {
    let program = parse_fragment(
        br#"$matches = [];
$test = ' App\\Domain\\Repository\\MetaData\\SomethingRepositoryInterface';
preg_match('/\\\\([^\\\\]+)\s*$/', $test, $matches);
var_dump($matches);
$test2 = ' App\\Domain\\Exception\\NotFoundException';
preg_match('/\\\\([^\\\\]+)\s*$/', $test2, $matches);
var_dump($matches);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        concat!(
            "array(2) {\n",
            "  [0]=>\n",
            "  string(29) \"\\SomethingRepositoryInterface\"\n",
            "  [1]=>\n",
            "  string(28) \"SomethingRepositoryInterface\"\n",
            "}\n",
            "array(2) {\n",
            "  [0]=>\n",
            "  string(18) \"\\NotFoundException\"\n",
            "  [1]=>\n",
            "  string(17) \"NotFoundException\"\n",
            "}\n",
        )
    );
}









/// Migrates `preg_match_basic_edit.phpt`: var_dump form of the basic preg_match cases.
#[test]
fn execute_program_migrated_preg_match_basic_edit() {
    let program = parse_fragment(
        br#"$string = 'Hello, world. [*], this is \ a string';
var_dump(preg_match('/^[hH]ello,\s/', $string, $match1));
var_dump($match1);
var_dump(preg_match('/l^o,\s\w{5}/', $string, $match2, PREG_OFFSET_CAPTURE));
var_dump($match2);
var_dump(preg_match('/\[\*\],\s(.*)/', $string, $match3));
var_dump($match3);
var_dump(preg_match('@\w{4}\s\w{2}\s\\\(?:\s.*)@', $string, $match4, PREG_OFFSET_CAPTURE, 14));
var_dump($match4);
var_dump(preg_match('/hello world/', $string, $match5));
var_dump($match5);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        concat!(
            "int(1)\n",
            "array(1) {\n",
            "  [0]=>\n",
            "  string(7) \"Hello, \"\n",
            "}\n",
            "int(0)\n",
            "array(0) {\n",
            "}\n",
            "int(1)\n",
            "array(2) {\n",
            "  [0]=>\n",
            "  string(23) \"[*], this is \\ a string\"\n",
            "  [1]=>\n",
            "  string(18) \"this is \\ a string\"\n",
            "}\n",
            "int(1)\n",
            "array(1) {\n",
            "  [0]=>\n",
            "  array(2) {\n",
            "    [0]=>\n",
            "    string(18) \"this is \\ a string\"\n",
            "    [1]=>\n",
            "    int(19)\n",
            "  }\n",
            "}\n",
            "int(0)\n",
            "array(0) {\n",
            "}\n",
        )
    );
}

/// Migrates `bug40909.phpt`: preg_match_all PATTERN_ORDER matrix with quoted attribute values.
#[test]
fn execute_program_migrated_bug40909_match_all_pattern_order() {
    let program = parse_fragment(
        br#"$pattern = "/\s([\w_\.\/]+)(?:=([\'\"]?(?:[\w\d\s\?=\(\)\.,'_#\/\\:;&-]|(?:\\\\\"|\\\')?)+[\'\"]?))?/";
$context = "<simpletag an_attribute=\"simpleValueInside\">";
$match = array();
$result = preg_match_all($pattern, $context, $match);
if ($result) {
    var_dump($result);
    var_dump($match);
}"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        concat!(
            "int(1)\n",
            "array(3) {\n",
            "  [0]=>\n",
            "  array(1) {\n",
            "    [0]=>\n",
            "    string(33) \" an_attribute=\"simpleValueInside\"\"\n",
            "  }\n",
            "  [1]=>\n",
            "  array(1) {\n",
            "    [0]=>\n",
            "    string(12) \"an_attribute\"\n",
            "  }\n",
            "  [2]=>\n",
            "  array(1) {\n",
            "    [0]=>\n",
            "    string(19) \"\"simpleValueInside\"\"\n",
            "  }\n",
            "}\n",
        )
    );
}

/// Migrates `bug44214_2.phpt`: preg_replace_callback receives full-match captures.
/// (The eval engine does not support `global` in user functions, so the callback
/// asserts the captured value itself instead of collecting into a global.)
#[test]
fn execute_program_migrated_bug44214_2_callback_match_capture() {
    let program = parse_fragment(
        br#"$string = 'aaa bbb ccc ddd eee ccc aaa bbb';
$seen = '';
function myCallBack($match) {
    return $match[0] === 'aaa' ? 'xxx' : '???';
}
var_dump(preg_replace_callback('`a+`', 'myCallBack', $string));
var_dump(preg_replace_callback('`[b-e]+`', 'myCallBack', $string));"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        concat!(
            "string(31) \"xxx bbb ccc ddd eee ccc xxx bbb\"\n",
            "string(31) \"aaa ??? ??? ??? ??? ??? aaa ???\"\n",
        )
    );
}

/// Migrates `bug76127.phpt`: preg_split on invalid UTF-8 subject returns false with BAD_UTF8_ERROR.
#[test]
fn execute_program_migrated_bug76127_split_bad_utf8() {
    let program = parse_fragment(
        br#"var_dump(preg_split("/a/u", "a" . hex2bin('ff')));
var_dump(preg_last_error() == PREG_BAD_UTF8_ERROR);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "bool(false)\nbool(true)\n");
}





/// Migrates `bug41638.phpt`: pcre 7.0 regression with backreference patterns (print_r form).
#[test]
fn execute_program_migrated_bug41638_backreference_patterns() {
    let program = parse_fragment(
        br#"$str = "repeater id='loopt' dataSrc=subject columns=2";

preg_match_all("/(['\"])((.*(\\\\\\1)*)*)\\1/sU",$str,$str_instead);
print_r($str_instead);

// these two are from Magnus Holmgren (extracted from a pcre-dev mailing list post)
preg_match_all("/(['\"])((?:\\\\\\1|.)*)\\1/sU", $str, $str_instead);
print_r($str_instead);

preg_match_all("/(['\"])(.*)(?<!\\\\)\\1/sU", $str, $str_instead);
print_r($str_instead);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "Array\n(\n    [0] => Array\n        (\n            [0] => 'loopt'\n        )\n\n    [1] => Array\n        (\n            [0] => '\n        )\n\n    [2] => Array\n        (\n            [0] => loopt\n        )\n\n    [3] => Array\n        (\n            [0] => t\n        )\n\n    [4] => Array\n        (\n            [0] => \n        )\n\n)\nArray\n(\n    [0] => Array\n        (\n            [0] => 'loopt'\n        )\n\n    [1] => Array\n        (\n            [0] => '\n        )\n\n    [2] => Array\n        (\n            [0] => loopt\n        )\n\n)\nArray\n(\n    [0] => Array\n        (\n            [0] => 'loopt'\n        )\n\n    [1] => Array\n        (\n            [0] => '\n        )\n\n    [2] => Array\n        (\n            [0] => loopt\n        )\n\n)\n");
}

/// Migrates `004.phpt`: preg_match_all SET_ORDER / OFFSET_CAPTURE matrices and preg_split DELIM_CAPTURE|OFFSET_CAPTURE (var_dump form).
#[test]
fn execute_program_migrated_004_var_dump_matrices() {
    let program = parse_fragment(
        br#"var_dump(preg_match_all('/((?:(?:unsigned|struct)\s+)?\w+)(?:\s*(\*+)\s+|\s+(\**))(\w+(?:\[\s*\w*\s*\])?)\s*(?:(=)[^,;]+)?((?:\s*,\s*\**\s*\w+(?:\[\s*\w*\s*\])?\s*(?:=[^,;]+)?)*)\s*;/S', 'unsigned int xpto = 124; short a, b;', $m, PREG_SET_ORDER));
var_dump($m);

var_dump(preg_match_all('/(?:\([^)]+\))?(&?)([\w>.()-]+(?:\[\w+\])?)\s*,?((?:\)*\s*=)?)/S', '&a, b, &c', $m, PREG_SET_ORDER));
var_dump($m);

var_dump(preg_match_all('/zend_parse_parameters(?:_ex\s*\([^,]+,[^,]+|\s*\([^,]+),\s*"([^"]*)"\s*,\s*([^{;]*)/S', 'zend_parse_parameters( 0, "addd|s/", a, b, &c);', $m, PREG_SET_ORDER | PREG_OFFSET_CAPTURE));
var_dump($m);

var_dump(preg_split('/PHP_(?:NAMED_)?(?:FUNCTION|METHOD)\s*\((\w+(?:,\s*\w+)?)\)/S', "PHP_FUNCTION(s, preg_match)\n{\nlalala", -1, PREG_SPLIT_DELIM_CAPTURE | PREG_SPLIT_OFFSET_CAPTURE));"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "int(2)\narray(2) {\n  [0]=>\n  array(7) {\n    [0]=>\n    string(24) \"unsigned int xpto = 124;\"\n    [1]=>\n    string(12) \"unsigned int\"\n    [2]=>\n    string(0) \"\"\n    [3]=>\n    string(0) \"\"\n    [4]=>\n    string(4) \"xpto\"\n    [5]=>\n    string(1) \"=\"\n    [6]=>\n    string(0) \"\"\n  }\n  [1]=>\n  array(7) {\n    [0]=>\n    string(11) \"short a, b;\"\n    [1]=>\n    string(5) \"short\"\n    [2]=>\n    string(0) \"\"\n    [3]=>\n    string(0) \"\"\n    [4]=>\n    string(1) \"a\"\n    [5]=>\n    string(0) \"\"\n    [6]=>\n    string(3) \", b\"\n  }\n}\nint(3)\narray(3) {\n  [0]=>\n  array(4) {\n    [0]=>\n    string(3) \"&a,\"\n    [1]=>\n    string(1) \"&\"\n    [2]=>\n    string(1) \"a\"\n    [3]=>\n    string(0) \"\"\n  }\n  [1]=>\n  array(4) {\n    [0]=>\n    string(2) \"b,\"\n    [1]=>\n    string(0) \"\"\n    [2]=>\n    string(1) \"b\"\n    [3]=>\n    string(0) \"\"\n  }\n  [2]=>\n  array(4) {\n    [0]=>\n    string(2) \"&c\"\n    [1]=>\n    string(1) \"&\"\n    [2]=>\n    string(1) \"c\"\n    [3]=>\n    string(0) \"\"\n  }\n}\nint(1)\narray(1) {\n  [0]=>\n  array(3) {\n    [0]=>\n    array(2) {\n      [0]=>\n      string(46) \"zend_parse_parameters( 0, \"addd|s/\", a, b, &c)\"\n      [1]=>\n      int(0)\n    }\n    [1]=>\n    array(2) {\n      [0]=>\n      string(7) \"addd|s/\"\n      [1]=>\n      int(27)\n    }\n    [2]=>\n    array(2) {\n      [0]=>\n      string(9) \"a, b, &c)\"\n      [1]=>\n      int(37)\n    }\n  }\n}\narray(3) {\n  [0]=>\n  array(2) {\n    [0]=>\n    string(0) \"\"\n    [1]=>\n    int(0)\n  }\n  [1]=>\n  array(2) {\n    [0]=>\n    string(13) \"s, preg_match\"\n    [1]=>\n    int(13)\n  }\n  [2]=>\n  array(2) {\n    [0]=>\n    string(9) \"\n{\nlalala\"\n    [1]=>\n    int(27)\n  }\n}\n");
}

/// Migrates `007.phpt`: preg_replace_callback /u over valid then invalid UTF-8 subject.
/// (Adapted: no `global` in eval functions and no \xNN escapes; the subject is
/// corrupted between calls via hex2bin instead of inside the callback.)
#[test]
fn execute_program_migrated_007_utf8_callback_error() {
    let program = parse_fragment(
        br#"function evil($x) {
    var_dump($x);
    return $x[0];
}
$txt = "ola123";
var_dump(preg_replace_callback('#.#u', 'evil', $txt));
var_dump(preg_last_error() == PREG_NO_ERROR);
$txt = "ola" . hex2bin('ff') . "23";
var_dump(preg_replace_callback('#.#u', 'evil', $txt));
var_dump(preg_last_error() == PREG_BAD_UTF8_ERROR);
echo "Done!\n";"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    let mut expected = String::new();
    for ch in ["o", "l", "a", "1", "2", "3"] {
        expected.push_str(&format!("array(1) {{\n  [0]=>\n  string(1) \"{ch}\"\n}}\n"));
    }
    expected.push_str("string(6) \"ola123\"\nbool(true)\nNULL\nbool(true)\nDone!\n");
    assert_eq!(values.output, expected);
}

/// Migrates `bug44214.phpt`: preg_replace_callback receives full match arrays.
/// (Adapted like bug44214_2: the eval engine lacks `global` in user functions.)
#[test]
fn execute_program_migrated_bug44214_callback_match_array() {
    let program = parse_fragment(
        br#"$string = 'aaa bbb ccc ddd eee ccc aaa bbb';
function myCallBack($match) {
    return is_array($match) && $match[0] === 'aaa' ? 'xxx' : '???';
}
var_dump(preg_replace_callback('`a+`', 'myCallBack', $string));"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "string(31) \"xxx bbb ccc ddd eee ccc xxx bbb\"\n");
}

/// Verifies `preg_grep()` returns false instead of a partial array on match errors.
#[test]
fn execute_program_preg_grep_match_errors_return_false() {
    let program = parse_fragment(
        br#"echo preg_grep('/.*/u', ['foo', hex2bin('ff'), 'bar']) === false ? "false" : "array", ":";
echo preg_last_error() === PREG_BAD_UTF8_ERROR ? "bad8" : "?", ";";
echo preg_grep('/.*/u', [hex2bin('ff')], PREG_GREP_INVERT) === false ? "false" : "array", ":";
echo preg_last_error() === PREG_BAD_UTF8_ERROR ? "bad8" : "?", ";";
echo count(preg_grep('/.*/u', ['foo', 'bar'])), ":";
echo preg_last_error() === PREG_NO_ERROR ? "ok" : "?";"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "false:bad8;false:bad8;2:ok");
}

/// Verifies `preg_match()` rejects array subjects while retaining scalar coercion.
#[test]
fn execute_program_preg_match_array_subject_type_error() {
    let program = parse_fragment(
        br#"try {
    preg_match('/a/', []);
    echo "no-throw;";
} catch (TypeError $e) {
    echo $e->getMessage(), ";";
}
echo preg_match('/^1$/', 1), ":", preg_match('/^$/', null), ";";
try {
    call_user_func('preg_match', '/a/', []);
} catch (TypeError $e) {
    echo $e->getMessage();
}"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "preg_match(): Argument #2 ($subject) must be of type string, array given;1:1;preg_match(): Argument #2 ($subject) must be of type string, array given"
    );
}

/// Verifies php-src's distinct positive-overflow and PHP_INT_MIN offset behavior.
#[test]
fn execute_program_preg_offset_php_src_bounds() {
    let program = parse_fragment(
        br#"echo preg_match('/a/', 'abc', $m, 0, 99999) === false ? "false" : "not-false", ":", preg_last_error(), ";";
echo preg_match_all('/a/', 'abc', $m2, 0, 99999) === false ? "false" : "not-false", ":", preg_last_error(), ";";
try {
    preg_match('/a/', 'abc', $m3, 0, (-PHP_INT_MAX - 1));
} catch (ValueError $e) {
    echo $e->getMessage(), ";";
}
try {
    preg_match_all('/a/', 'abc', $m4, 0, (-PHP_INT_MAX - 1));
} catch (ValueError $e) {
    echo $e->getMessage();
}"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "false:1;false:1;preg_match(): Argument #5 ($offset) must be greater than -9223372036854775808;preg_match_all(): Argument #5 ($offset) must be greater than -9223372036854775808"
    );
}

/// Verifies stringable objects are accepted and other objects get a parameter TypeError.
#[test]
fn execute_program_preg_match_object_subjects() {
    let program = parse_fragment(
        br#"class EvalPregStringableSubject {
    public function __toString() { return "abc"; }
}
class EvalPregPlainSubject {}
echo preg_match('/^abc$/', new EvalPregStringableSubject()), ";";
try {
    preg_match('/a/', new EvalPregPlainSubject());
    echo "no-throw";
} catch (TypeError $e) {
    echo $e->getMessage(), "|";
}
try {
    preg_match('/a/', new stdClass());
} catch (TypeError $e) {
    echo $e->getMessage();
}"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "1;preg_match(): Argument #2 ($subject) must be of type string, EvalPregPlainSubject given|preg_match(): Argument #2 ($subject) must be of type string, stdClass given"
    );
}

/// Verifies preg_match_all() applies the same subject validation as preg_match().
#[test]
fn execute_program_preg_match_all_subject_validation() {
    let program = parse_fragment(
        br#"class EvalPregAllStringableSubject {
    public function __toString() { return "abc"; }
}
class EvalPregAllPlainSubject {}
try {
    preg_match_all('/a/', []);
} catch (TypeError $e) {
    echo $e->getMessage(), ";";
}
echo preg_match_all('/[a-z]/', new EvalPregAllStringableSubject()), ";";
try {
    preg_match_all('/a/', new EvalPregAllPlainSubject());
    echo "no-throw;";
} catch (TypeError $e) {
    echo $e->getMessage(), ";";
}
try {
    call_user_func('preg_match_all', '/a/', []);
} catch (TypeError $e) {
    echo $e->getMessage();
}"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "preg_match_all(): Argument #2 ($subject) must be of type string, array given;3;preg_match_all(): Argument #2 ($subject) must be of type string, EvalPregAllPlainSubject given;preg_match_all(): Argument #2 ($subject) must be of type string, array given"
    );
}

/// Verifies preg_split() applies the same subject validation as preg_match().
#[test]
fn execute_program_preg_split_subject_validation() {
    let program = parse_fragment(
        br#"try {
    preg_split('/,/', []);
} catch (TypeError $e) {
    echo $e->getMessage(), ";";
}
echo count(preg_split('/,/', "a,b,c")), ";";
try {
    call_user_func('preg_split', '/,/', []);
} catch (TypeError $e) {
    echo $e->getMessage();
}"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "preg_split(): Argument #2 ($subject) must be of type string, array given;3;preg_split(): Argument #2 ($subject) must be of type string, array given"
    );
}

/// Verifies array-subject and string|array-subject validation across the preg_* family.
#[test]
fn execute_program_preg_subject_kind_validation() {
    let program = parse_fragment(
        br#"class EvalPregPlainSubject2 {}
try { preg_grep('/a/', 'abc'); echo "grep-str:no-throw;"; } catch (TypeError $e) { echo "grep-str:", $e->getMessage(), ";"; }
try { preg_replace('/a/', 'x', new EvalPregPlainSubject2()); echo "replace-obj:no-throw;"; } catch (TypeError $e) { echo "replace-obj:", $e->getMessage(), ";"; }
try { preg_replace_callback('/a/', 'strtoupper', new stdClass()); echo "cb-obj:no-throw;"; } catch (TypeError $e) { echo "cb-obj:", $e->getMessage(), ";"; }
try { preg_replace_callback_array(['/a/' => 'strtoupper'], new stdClass()); echo "cba-obj:no-throw;"; } catch (TypeError $e) { echo "cba-obj:", $e->getMessage(), ";"; }
try { mb_ereg_match('a', []); echo "mb-arr:no-throw;"; } catch (TypeError $e) { echo "mb-arr:", $e->getMessage(), ";"; }
echo count(preg_replace('/a/', 'x', ['abc', 'def'])), ":";
echo preg_replace('/b/', 'X', 'abc'), ";";
echo preg_filter('/\d/', 'N', 'abc') === null ? "NULL" : "not-null", ";";
echo preg_filter('/\d/', 'N', ['a1', 'bc', 'd2'])[0];
"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "grep-str:preg_grep(): Argument #2 ($array) must be of type array, string given;replace-obj:preg_replace(): Argument #3 ($subject) must be of type string|array, EvalPregPlainSubject2 given;cb-obj:preg_replace_callback(): Argument #3 ($subject) must be of type string|array, stdClass given;cba-obj:preg_replace_callback_array(): Argument #2 ($subject) must be of type string|array, stdClass given;mb-arr:mb_ereg_match(): Argument #2 ($string) must be of type string, array given;2:aXc;NULL;aN"
    );
}
