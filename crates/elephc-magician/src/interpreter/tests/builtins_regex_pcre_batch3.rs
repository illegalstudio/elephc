//! Purpose:
//! Interpreter tests for PCRE builtins migrated from php-src's
//! `ext/pcre/tests/*.phpt` suite (third batch), rewritten as Rust eval tests.
//!
//! Called from:
//! - `cargo test -p elephc-magician` through Rust's test harness.

use super::super::*;
use super::support::*;

/// Migrates `bug26927.phpt`: preg_quote() escapes NUL so the quoted pattern matches.
#[test]
fn execute_program_migrated_bug26927_preg_quote_nul() {
    let program = parse_fragment(
        br#"$str = "a\000b";
$str_quoted = preg_quote($str);
var_dump(preg_match("!{$str_quoted}!", $str), $str_quoted);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "int(1)\nstring(6) \"a\\000b\"\n"
    );
}

/// Migrates `gh16184.phpt`: preg_replace() with array patterns and array replacements.
#[test]
fn execute_program_migrated_gh16184_array_patterns() {
    let program = parse_fragment(
        br#"$string = 'This is a string. It contains numbers (0*9) as well as parentheses and some other things!';
echo preg_replace(array('/\\b\\w{1}s/', '/(\\d{1})*(\\d{1})/', '/[\\(!\\)]/'), array('test', '$1 to $2', '*'), $string), "\n";"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "This test a string. It contains numbers * to 0* to 9* test well test parentheses and some other things*\n"
    );
}

/// Migrates `gh17122.phpt`: preg_match() coerces an int subject and exposes named groups.
#[test]
fn execute_program_migrated_gh17122_int_subject_coercion() {
    let program = parse_fragment(
        br#"preg_match('|(?P<name>)(\\d+)|', 0xffffffff, $m1);
var_dump($m1);
preg_match('|(?P<name2>)(\\d+)|', 0, $m2);
var_dump($m2);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        concat!(
            "array(4) {\n",
            "  [0]=>\n",
            "  string(10) \"4294967295\"\n",
            "  [\"name\"]=>\n",
            "  string(0) \"\"\n",
            "  [1]=>\n",
            "  string(0) \"\"\n",
            "  [2]=>\n",
            "  string(10) \"4294967295\"\n",
            "}\n",
            "array(4) {\n",
            "  [0]=>\n",
            "  string(1) \"0\"\n",
            "  [\"name2\"]=>\n",
            "  string(0) \"\"\n",
            "  [1]=>\n",
            "  string(0) \"\"\n",
            "  [2]=>\n",
            "  string(1) \"0\"\n",
            "}\n",
        )
    );
}

/// Migrates `mark_named_collision.phpt`: (*MARK:name) does not collide with a group named MARK.
#[test]
fn execute_program_migrated_mark_named_collision() {
    let program = parse_fragment(
        br#"preg_match('/(?P<MARK>[abc])(*MARK:value)/', "abc", $m);
echo "count: ", count($m), "\n";
echo "MARK: ", $m['MARK'], "\n";
echo "json: ", json_encode($m), "\n";
echo "keys: ", implode(',', array_keys($m)), "\n";"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        concat!(
            "count: 3\n",
            "MARK: value\n",
            "json: {\"0\":\"a\",\"MARK\":\"value\",\"1\":\"a\"}\n",
            "keys: 0,MARK,1\n",
        )
    );
}

/// Migrates `preg_replace_error2.phpt`: wrong replacement types raise TypeError.
#[test]
fn execute_program_migrated_preg_replace_error2_bad_replacement() {
    let program = parse_fragment(
        br#"$regex = '/[a-zA-Z]/';
$replace = array('this is a string', array('this is', 'a subarray'),);
$subject = 'test';
foreach($replace as $value) {
    try {
        var_dump(preg_replace($regex, $value, $subject));
    } catch (TypeError $e) {
        echo $e::class, ': ', $e->getMessage(), "\n";
    }
}
$value = new stdClass();
try {
    var_dump(preg_replace($regex, $value, $subject));
} catch (Error $e) {
    echo $e::class, ': ', $e->getMessage(), "\n";
}"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        concat!(
            "string(64) \"this is a stringthis is a stringthis is a stringthis is a string\"\n",
            "TypeError: preg_replace(): Argument #1 ($pattern) must be of type array when argument #2 ($replacement) is an array, string given\n",
            "TypeError: preg_replace(): Argument #2 ($replacement) must be of type array|string, stdClass given\n",
        )
    );
}

/// Migrates `request47456.phpt`: the J modifier allows duplicate group names, like (?J).
#[test]
fn execute_program_migrated_request47456_dup_names_j() {
    let program = parse_fragment(
        br#"preg_match_all('/(?J)(?<chr>[ac])(?<num>\\d)|(?<chr>[b])/', 'a1bc3', $m, PREG_SET_ORDER);
var_dump($m);
unset($m);
preg_match_all('/(?<chr>[ac])(?<num>\\d)|(?<chr>[b])/J', 'a1bc3', $m, PREG_SET_ORDER);
var_dump($m);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    let one_match = concat!(
        "  array(5) {\n",
        "    [0]=>\n",
        "    string(2) \"a1\"\n",
        "    [\"chr\"]=>\n",
        "    string(1) \"a\"\n",
        "    [1]=>\n",
        "    string(1) \"a\"\n",
        "    [\"num\"]=>\n",
        "    string(1) \"1\"\n",
        "    [2]=>\n",
        "    string(1) \"1\"\n",
        "  }\n",
    );
    let b_match = concat!(
        "  array(6) {\n",
        "    [0]=>\n",
        "    string(1) \"b\"\n",
        "    [\"chr\"]=>\n",
        "    string(1) \"b\"\n",
        "    [1]=>\n",
        "    string(0) \"\"\n",
        "    [\"num\"]=>\n",
        "    string(0) \"\"\n",
        "    [2]=>\n",
        "    string(0) \"\"\n",
        "    [3]=>\n",
        "    string(1) \"b\"\n",
        "  }\n",
    );
    let c_match = concat!(
        "  array(5) {\n",
        "    [0]=>\n",
        "    string(2) \"c3\"\n",
        "    [\"chr\"]=>\n",
        "    string(1) \"c\"\n",
        "    [1]=>\n",
        "    string(1) \"c\"\n",
        "    [\"num\"]=>\n",
        "    string(1) \"3\"\n",
        "    [2]=>\n",
        "    string(1) \"3\"\n",
        "  }\n",
    );
    let expected = format!(
        "array(3) {{\n  [0]=>\n{0}  [1]=>\n{1}  [2]=>\n{2}}}\narray(3) {{\n  [0]=>\n{0}  [1]=>\n{1}  [2]=>\n{2}}}\n",
        one_match, b_match, c_match
    );
    assert_eq!(values.output, expected);
}

/// Migrates `bug79241.phpt`: UTF-8 match errors set PREG_BAD_UTF8_* and return false.
#[test]
fn execute_program_migrated_bug79241_bad_utf8_offset() {
    let program = parse_fragment(
        br#"$text = chr(0xE2) . chr(0x80) . chr(0x99);
$pattern = '/\\b/u';
var_dump(preg_match($pattern, $text, $matches, 0, 0));
var_dump(preg_match($pattern, $text, $matches, 0, 1));
var_dump(preg_last_error() == PREG_BAD_UTF8_OFFSET_ERROR);
echo "\n";
$text = "VA" . chr(0xFF) . "LID";
var_dump(preg_match($pattern, $text, $matches, 0, 4));
var_dump(preg_match($pattern, $text, $matches, 0, 0));
var_dump(preg_last_error() == PREG_BAD_UTF8_ERROR);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        concat!(
            "int(0)\n",
            "bool(false)\n",
            "bool(true)\n",
            "\n",
            "int(1)\n",
            "bool(false)\n",
            "bool(true)\n",
        )
    );
}

/// Migrates `bug21732.phpt`: invalid pattern with array replacement raises TypeError; array callable works.
#[test]
fn execute_program_migrated_bug21732_invalid_params() {
    let program = parse_fragment(
        br#"class Foo21732 {
    public function cb($param) {
        var_dump($param);
        return "yes!";
    }
}
try {
    var_dump(preg_replace('', array(), ''));
} catch (TypeError $e) {
    echo $e::class, ': ', $e->getMessage(), "\n";
}
var_dump(preg_replace_callback("/(ab)(cd)(e)/", array(new Foo21732(), "cb"), 'abcde'));"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        concat!(
            "TypeError: preg_replace(): Argument #1 ($pattern) must be of type array when argument #2 ($replacement) is an array, string given\n",
            "array(4) {\n",
            "  [0]=>\n",
            "  string(5) \"abcde\"\n",
            "  [1]=>\n",
            "  string(2) \"ab\"\n",
            "  [2]=>\n",
            "  string(2) \"cd\"\n",
            "  [3]=>\n",
            "  string(1) \"e\"\n",
            "}\n",
            "string(4) \"yes!\"\n",
        )
    );
}
