//! Purpose:
//! Interpreter tests for PCRE builtins migrated from php-src's
//! `ext/pcre/tests/*.phpt` suite (second batch), rewritten as Rust eval tests.
//!
//! Called from:
//! - `cargo test -p elephc-magician` through Rust's test harness.

use super::super::*;
use super::support::*;
/// Migrates `bug20528.phpt`: preg_split() with a \b boundary keeps every piece.
#[test]
fn execute_program_migrated_bug20528_split_word_boundary() {
    let program = parse_fragment(
        br#"$data = '(#11/19/2002#)';
var_dump(preg_split('/\\b/', $data));"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        concat!(
            "array(7) {\n",
            "  [0]=>\n",
            "  string(2) \"(#\"\n",
            "  [1]=>\n",
            "  string(2) \"11\"\n",
            "  [2]=>\n",
            "  string(1) \"/\"\n",
            "  [3]=>\n",
            "  string(2) \"19\"\n",
            "  [4]=>\n",
            "  string(1) \"/\"\n",
            "  [5]=>\n",
            "  string(4) \"2002\"\n",
            "  [6]=>\n",
            "  string(2) \"#)\"\n",
            "}\n",
        )
    );
}

/// Migrates `bug47662.phpt`: more than 127 named subpatterns compile and match.
#[test]
fn execute_program_migrated_bug47662_many_named_groups() {
    let program = parse_fragment(
        br#"$regex = '@';
for ($bar = 0; $bar < 129; $bar++) {
    $regex .= '((?P<x' . $bar . '>))';
}
$regex .= 'fo+bar@';
var_dump(preg_match($regex, 'foobar'));
echo "Done!\n";"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "int(1)\nDone!\n");
}

/// Migrates `bug61780.phpt`: PREG_UNMATCHED_AS_NULL keeps unmatched groups as null.
#[test]
fn execute_program_migrated_bug61780_unmatched_as_null() {
    let program = parse_fragment(
        br#"preg_match('/(a)?([a-z]*)(\d*)/', '123', $matches, PREG_UNMATCHED_AS_NULL);
var_dump($matches);"#,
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
            "  string(3) \"123\"\n",
            "  [1]=>\n",
            "  NULL\n",
            "  [2]=>\n",
            "  string(0) \"\"\n",
            "  [3]=>\n",
            "  string(3) \"123\"\n",
            "}\n",
        )
    );
}

/// Migrates `bug70232.phpt`: \K with empty matches bumps along correctly.
#[test]
fn execute_program_migrated_bug70232_keep_bump_along() {
    let program = parse_fragment(
        br#"$pattern = '~(?: |\G)\d\B\K~';
$subject = "123 a123 1234567 b123 123";
echo preg_replace($pattern, "*", $subject), "|";
echo implode(",", preg_split($pattern, $subject));"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "1*2*3 a123 1*2*3*4*5*6*7 b123 1*2*3|1,2,3 a123 1,2,3,4,5,6,7 b123 1,2,3"
    );
}

/// Migrates `bug78853.phpt`: preg_match() returns int(1), never more.
#[test]
fn execute_program_migrated_bug78853_match_returns_one() {
    let program = parse_fragment(
        br#"var_dump(preg_match('/^|\d{1,2}$/', "7"));"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "int(1)\n");
}

/// Migrates `bug81424a.phpt`: named group in alternation captures the right branch.
#[test]
fn execute_program_migrated_bug81424a_named_alternation() {
    let program = parse_fragment(
        br#"var_dump(preg_match('/(?P<size>\d+)m|M/', "4M", $m), $m);"#,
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
            "  string(1) \"M\"\n",
            "}\n",
        )
    );
}

/// Migrates `gh10968.phpt`: preg_replace_callback_array() with empty maps.
#[test]
fn execute_program_migrated_gh10968_callback_array_empty() {
    let program = parse_fragment(
        br#"var_dump(preg_replace_callback_array([], []));
var_dump(preg_replace_callback_array([], ''));"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "array(0) {\n}\nstring(0) \"\"\n");
}

/// Migrates `pcre_reentrancy.phpt`: nested preg calls must not corrupt the outer match data.
#[test]
fn execute_program_migrated_pcre_reentrancy() {
    let program = parse_fragment(
        br#"$subject = 'abc';
$result = preg_replace_callback('/./', function($m) {
    $char = $m[0];
    preg_match('/./', 'inner', $inner_m);
    preg_replace('/n/', 'N', 'inner');
    preg_split('/n/', 'inner');
    preg_grep('/n/', ['inner']);
    return strtoupper($char);
}, $subject);
var_dump($result);
$result = preg_replace_callback('/a/', function($m) {
    return preg_replace_callback('/b/', function($m) {
        return preg_replace_callback('/c/', function($m) {
            return "SUCCESS";
        }, 'c');
    }, 'b');
}, 'a');
var_dump($result);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "string(3) \"ABC\"\nstring(7) \"SUCCESS\"\n");
}

/// Migrates `study.phpt`: the /S study modifier does not change match results.
#[test]
fn execute_program_migrated_study_modifier() {
    let program = parse_fragment(
        br#"var_dump(preg_match('/(?:(?:(?:(?:(?:(.))))))/  S', 'aeiou', $dump), $dump[1]);
var_dump(preg_match('/(?:(?:(?:(?:(?:(.))))))/', 'aeiou', $dump), $dump[1]);
var_dump(preg_match('/(?>..)((?:(?>.)|.|.|.|u))/S', 'aeiou', $dump), $dump[1]);
var_dump(preg_match('/^aeiou$/S', 'aeiou', $dump), $dump[0]);
var_dump(preg_match('/aeiou/S', 'aeiou', $dump), $dump[0]);"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(
        values.output,
        "int(1)\nstring(1) \"a\"\nint(1)\nstring(1) \"a\"\nint(1)\nstring(1) \"i\"\nint(1)\nstring(5) \"aeiou\"\nint(1)\nstring(5) \"aeiou\"\n"
    );
}

/// Migrates `bug80866.phpt`: preg_split() honors limit with a \K zero-width full match.
#[test]
fn execute_program_migrated_bug80866_split_keep_limit() {
    let program = parse_fragment(
        br#"echo implode("|", preg_split('~.{3}\K~', 'abcdefghijklm', 3));"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "abc|def|ghijklm");
}

/// Migrates `bug21758.phpt`: array($this, 'method') callbacks work in preg_replace_callback().
#[test]
fn execute_program_migrated_bug21758_method_callback() {
    let program = parse_fragment(
        br#"class Foo21758 {
    public function run() {
        $s = 'preg_replace() is broken';
        return preg_replace_callback('/broken/', array($this, 'bar'), $s);
    }
    public function bar() { return 'working'; }
}
$o = new Foo21758();
var_dump($o->run());"#,
    )
    .expect("parse eval fragment");
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();

    execute_program(&program, &mut scope, &mut values).expect("execute eval ir");

    assert_eq!(values.output, "string(25) \"preg_replace() is working\"\n");
}
