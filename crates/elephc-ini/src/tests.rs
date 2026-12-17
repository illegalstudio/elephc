//! Purpose:
//! Unit tests of the INI scanner and parser against php 8.5's own behavior.
//!
//! Called from:
//! - `cargo test -p elephc-ini`.
//!
//! Key details:
//! - Every expected event list, typed value and error text was checked against `php -n`.

use crate::{Event, Failure, OffsetKey, Session, Value, MODE_NORMAL, MODE_RAW, MODE_TYPED};

fn events(input: &str, mode: i64) -> Vec<Event> {
    let mut session = Session::open(input.as_bytes(), mode, None);
    session.finish();
    assert_eq!(session.failure(), None, "{input:?}");
    session.events().to_vec()
}

fn error(input: &str, mode: i64) -> String {
    let session = Session::open(input.as_bytes(), mode, None);
    match session.failure() {
        Some(Failure::Syntax(text)) => text.clone(),
        Some(Failure::InvalidMode) => "Invalid scanner mode".to_string(),
        None => panic!("{input:?} parsed"),
    }
}

fn entry(key: &str, value: Value) -> Event {
    Event::Entry { key: key.as_bytes().to_vec(), value }
}

fn text(s: &str) -> Value {
    Value::Str(s.as_bytes().to_vec())
}

#[test]
fn plain_entries_and_sections() {
    assert_eq!(
        events("a = 1\n[sec]\nb = two words\n", MODE_NORMAL),
        vec![
            entry("a", text("1")),
            Event::Section(b"sec".to_vec()),
            entry("b", text("two words")),
        ]
    );
}

#[test]
fn quotes_comments_and_escapes() {
    assert_eq!(
        events("a = \"x \\\" y\" ; c\nb = 'raw $x'\nc = d ; e\n", MODE_NORMAL),
        vec![entry("a", text("x \" y")), entry("b", text("raw $x")), entry("c", text("d"))]
    );
}

#[test]
fn booleans_null_and_numbers_are_typed_only_in_typed_mode() {
    let source = "a = on\nb = off\nc = null\nd = 12\ne = 1.5\nf = abc\ng = 0x1A\n";
    assert_eq!(
        events(source, MODE_NORMAL),
        vec![
            entry("a", text("1")),
            entry("b", text("")),
            entry("c", text("")),
            entry("d", text("12")),
            entry("e", text("1.5")),
            entry("f", text("abc")),
            entry("g", text("0x1A")),
        ]
    );
    assert_eq!(
        events(source, MODE_TYPED),
        vec![
            entry("a", Value::Bool(true)),
            entry("b", Value::Bool(false)),
            entry("c", Value::Null),
            entry("d", Value::Int(12)),
            entry("e", Value::Float(1.5)),
            entry("f", text("abc")),
            entry("g", text("0x1A")),
        ]
    );
}

#[test]
fn keywords_match_in_any_case_like_phps_case_inverted_scanner() {
    assert_eq!(
        events("a = TRUE\nb = On\nc = NONE\nd = Null\ne = YES\nf = Off\n", MODE_TYPED),
        vec![
            entry("a", Value::Bool(true)),
            entry("b", Value::Bool(true)),
            entry("c", Value::Bool(false)),
            entry("d", Value::Null),
            entry("e", Value::Bool(true)),
            entry("f", Value::Bool(false)),
        ]
    );
}

#[test]
fn raw_mode_keeps_operators_and_quotes_apart() {
    assert_eq!(
        events("a = \"x\" y\nb = 1|2\n", MODE_RAW),
        vec![entry("a", text("\"x\" y")), entry("b", text("1|2"))]
    );
}

#[test]
fn offsets_use_php_numeric_keys() {
    let out = events("a[] = 1\na[k] = 2\n5[7] = 3\n05[x] = 4\n", MODE_NORMAL);
    assert_eq!(
        out,
        vec![
            Event::Offset { key: OffsetKey::Str(b"a".to_vec()), sub: None, value: text("1") },
            Event::Offset { key: OffsetKey::Str(b"a".to_vec()), sub: Some(b"k".to_vec()), value: text("2") },
            Event::Offset { key: OffsetKey::Int(5), sub: Some(b"7".to_vec()), value: text("3") },
            Event::Offset { key: OffsetKey::Str(b"05".to_vec()), sub: Some(b"x".to_vec()), value: text("4") },
        ]
    );
}

#[test]
fn operators_fold_to_decimal_strings_or_ints() {
    assert_eq!(events("a = 1|2\nb = (6&3)\nc = !0\nd = ~0\n", MODE_NORMAL), vec![
        entry("a", text("3")),
        entry("b", text("2")),
        entry("c", text("1")),
        entry("d", text("-1")),
    ]);
    assert_eq!(events("a = 1|2\n", MODE_TYPED), vec![entry("a", Value::Int(3))]);
}

#[test]
fn constants_are_resolved_in_a_second_pass() {
    let mut session = Session::open(b"a = FOO\nb = BAR\nc = FOO\n", MODE_NORMAL, None);
    assert_eq!(session.constant_names(), vec![&b"FOO"[..], &b"BAR"[..]]);
    session.resolve(0, Some(b"7".to_vec()));
    session.finish();
    assert_eq!(
        session.events().to_vec(),
        vec![entry("a", text("7")), entry("b", text("BAR")), entry("c", text("7"))]
    );
}

#[test]
fn syntax_errors_carry_phps_wording() {
    assert_eq!(
        error("a=\"b", MODE_NORMAL),
        "syntax error, unexpected end of file, expecting TC_DOLLAR_CURLY or TC_QUOTED_STRING or '\"' in Unknown on line 1\n"
    );
    assert_eq!(
        error("a=${b", MODE_NORMAL),
        "syntax error, unexpected end of file, expecting TC_FALLBACK or '}' in Unknown on line 1\n"
    );
    assert_eq!(
        error("a=${b:-a", MODE_NORMAL),
        "syntax error, unexpected TC_FALLBACK, expecting TC_VARNAME in Unknown on line 1\n"
    );
}

#[test]
fn special_constants_resolve_without_the_caller() {
    let mut session = Session::open(b"a = ${UNSETVAR:-true}\nb = ${UNSETVAR:-False}\nc = ${UNSETVAR:-NULL}\n", MODE_NORMAL, None);
    session.finish();
    assert_eq!(session.failure(), None);
    assert_eq!(
        session.events().to_vec(),
        vec![entry("a", text("1")), entry("b", text("")), entry("c", text(""))]
    );
}

#[test]
fn an_unknown_scanner_mode_is_refused() {
    assert_eq!(error("a=1", 7), "Invalid scanner mode");
}

#[test]
fn variables_read_the_environment_with_a_fallback() {
    assert_eq!(
        events("a = ${ELEPHC_INI_SURELY_UNSET:-fallback}\nb = ${ELEPHC_INI_SURELY_UNSET}\n", MODE_NORMAL),
        vec![entry("a", text("fallback")), entry("b", text(""))]
    );
}
