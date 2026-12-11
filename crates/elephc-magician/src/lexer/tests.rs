//! Purpose:
//! Pins the token shapes the double-quoted string lexer produces.
//!
//! Before this suite existed the eval interpreter's lexer returned every double-quoted
//! literal as one opaque `TokenKind::String`, so a runtime-interpreted fragment printed
//! `a:$i:` where PHP 8.5.6 prints `a:7:`. These cases pin both halves of the contract:
//! a literal WITHOUT interpolation must still be exactly one `String` token, and a
//! literal WITH interpolation must be a parenthesized `.` concatenation.
//!
//! Called from:
//! - `cargo test -p elephc-magician --lib lexer::tests` through Rust's test harness.
//!
//! Key details:
//! - Assertions compare the WHOLE token vector, never a "contains" probe, so a stray
//!   extra or missing token fails.
//! - Malformed simple offsets are PHP parse errors (measured against PHP 8.5.6) and are
//!   pinned as refusals so a future rewrite cannot start silently accepting them.

use super::{tokenize, tokenize_with_semantics};
use super::TokenKind;
use crate::errors::EvalParseError;
use elephc_semantics::{SemanticProfile, StrictFeature};

/// Preserves hexadecimal/octal bytes and keeps private-use source characters distinct from byte markers.
#[test]
fn string_literal_bytes_preserve_raw_escapes_and_private_use_text() {
    for (source, expected) in [(r#""\xFF\377\xC3\xA9";"#.to_owned(), vec![0xff, 0xff, 0xc3, 0xa9]),
        ("\"\u{e000}\u{e0ff}\";".to_owned(), "\u{e000}\u{e0ff}".as_bytes().to_vec()),
        ("'\u{e000}\u{e0ff}';".to_owned(), "\u{e000}\u{e0ff}".as_bytes().to_vec())] {
        let tokens = kinds(&source);
        let [TokenKind::String(value), TokenKind::Semicolon, TokenKind::Eof] = tokens.as_slice() else { panic!("unexpected tokens: {tokens:?}"); };
        assert_eq!(elephc_builtin_contract::string_literal::literal_bytes(value), expected);
    }
}

/// Tokenizes a fragment and returns the token kinds, failing the test on a parse error.
fn kinds(source: &str) -> Vec<TokenKind> {
    tokenize(source)
        .expect("fragment should tokenize")
        .into_iter()
        .map(super::Token::into_kind)
        .collect()
}

/// Keeps PHP simple-interpolation integer grammar independent of exact array-key mode.
#[test]
fn canonical_simple_offset_is_integer_in_every_array_key_profile() {
    for exact in [false, true] {
        let profile = SemanticProfile::PERMISSIVE.with(StrictFeature::ArrayKeys, exact);
        let tokens = tokenize_with_semantics(r#""$a[1]";"#, profile)
            .expect("fragment should tokenize")
            .into_iter()
            .map(super::Token::into_kind)
            .collect::<Vec<_>>();
        assert!(tokens.contains(&TokenKind::Int(1)), "exact={exact}: {tokens:?}");
        assert!(!tokens.contains(&TokenKind::String("1".to_owned())), "exact={exact}: {tokens:?}");
    }
}

/// Numeric-looking simple offsets retain the PHP key kind observed by `ArrayAccess`.
#[test]
fn numeric_simple_offsets_preserve_php_key_kinds() {
    for spelling in ["-9223372036854775808", "0x10", "-0x10", "0b10", "0o10", "1_0"] {
        let tokens = kinds(&format!(r#""$a[{spelling}]";"#));
        assert!(tokens.contains(&TokenKind::String(spelling.to_owned())), "{spelling}: {tokens:?}");
    }
    let tokens = kinds(r#""$a[-9223372036854775807]";"#);
    assert!(tokens.contains(&TokenKind::Int(-9_223_372_036_854_775_807)), "{tokens:?}");
    for spelling in ["0x", "0b", "0o", "1_"] {
        assert!(tokenize(&format!(r#""$a[{spelling}]";"#)).is_err(), "{spelling}");
    }
}

/// Returns the parse error a fragment produces, failing the test if it tokenizes.
fn error(source: &str) -> EvalParseError {
    tokenize(source).expect_err("fragment should be refused")
}

/// Builds a `TokenKind::String` from a literal for terser expectations.
fn string(value: &str) -> TokenKind {
    TokenKind::String(value.to_string())
}

/// Builds a `TokenKind::DollarIdent` from a literal for terser expectations.
fn var(name: &str) -> TokenKind {
    TokenKind::DollarIdent(name.to_string())
}

/// Verifies a double-quoted literal without interpolation stays exactly ONE string token.
///
/// This is the invariant that keeps constant initializers, property defaults, enum
/// backing values and `declare()` arguments behaving identically: `parser::primary` maps
/// a lone `TokenKind::String` straight to `EvalConst::String`, and a parenthesized concat
/// would change that shape for every plain literal in every fragment.
#[test]
fn plain_double_quoted_literal_stays_one_string_token() {
    assert_eq!(kinds(r#""plain";"#), vec![string("plain"), TokenKind::Semicolon, TokenKind::Eof]);
}

/// Verifies single-quoted literals never interpolate and stay one token.
#[test]
fn single_quoted_literal_never_interpolates() {
    assert_eq!(
        kinds(r#"'$v and {$v}';"#),
        vec![string("$v and {$v}"), TokenKind::Semicolon, TokenKind::Eof]
    );
}

/// Shared operator recognition preserves token boundaries expected by the eval grammar.
#[test]
fn shared_operator_scan_preserves_eval_token_shapes() {
    assert_eq!(
        kinds("??= >>= <=> <> |>"),
        vec![
            TokenKind::QuestionQuestion,
            TokenKind::Equal,
            TokenKind::GreaterGreaterEqual,
            TokenKind::Spaceship,
            TokenKind::Less,
            TokenKind::Greater,
            TokenKind::Pipe,
            TokenKind::Greater,
            TokenKind::Eof,
        ],
    );
}

/// Verifies `\$` yields a literal `$` and suppresses interpolation, still as one token.
#[test]
fn escaped_dollar_stays_literal_and_suppresses_interpolation() {
    assert_eq!(
        kinds(r#""\$v";"#),
        vec![string("$v"), TokenKind::Semicolon, TokenKind::Eof]
    );
}

/// Verifies simple, hexadecimal, and octal double-quoted escapes.
#[test]
fn double_quoted_escape_table_is_unchanged() {
    assert_eq!(
        kinds(r#""a\nb\tc\\d\"e\q\x41\101\0";"#),
        vec![
            string("a\nb\tc\\d\"e\\qAA\0"),
            TokenKind::Semicolon,
            TokenKind::Eof
        ]
    );
}

/// Verifies a simple `$name` expands to a parenthesized concatenation.
///
/// The leading empty string literal is deliberate: it is what makes the resulting `.`
/// chain string-typed, matching PHP's rule that a double-quoted literal is always a
/// string even when it holds nothing but an integer variable.
#[test]
fn simple_variable_expands_to_parenthesized_concat() {
    assert_eq!(
        kinds(r#""$v";"#),
        vec![
            TokenKind::LParen,
            string(""),
            TokenKind::Dot,
            TokenKind::StringFormat,
            TokenKind::LParen,
            var("v"),
            TokenKind::RParen,
            TokenKind::RParen,
            TokenKind::Semicolon,
            TokenKind::Eof,
        ]
    );
}

/// Verifies literal text around an interpolation is concatenated on both sides.
#[test]
fn surrounding_literal_text_is_concatenated() {
    assert_eq!(
        kinds(r#""pre-$v-post";"#),
        vec![
            TokenKind::LParen,
            string("pre-"),
            TokenKind::Dot,
            TokenKind::StringFormat,
            TokenKind::LParen,
            var("v"),
            TokenKind::RParen,
            TokenKind::Dot,
            string("-post"),
            TokenKind::RParen,
            TokenKind::Semicolon,
            TokenKind::Eof,
        ]
    );
}

/// Verifies a bare `$a[key]` offset becomes a string key, which is PHP's simple syntax.
#[test]
fn bare_offset_key_becomes_a_string_key() {
    assert_eq!(
        kinds(r#""$a[k]";"#),
        vec![
            TokenKind::LParen,
            string(""),
            TokenKind::Dot,
            TokenKind::StringFormat,
            TokenKind::LParen,
            var("a"),
            TokenKind::LBracket,
            string("k"),
            TokenKind::RBracket,
            TokenKind::RParen,
            TokenKind::RParen,
            TokenKind::Semicolon,
            TokenKind::Eof,
        ]
    );
}

/// Verifies a negative simple offset lexes as one negative integer, not unary minus.
#[test]
fn negative_offset_key_becomes_one_negative_integer() {
    assert_eq!(
        kinds(r#""$a[-1]";"#),
        vec![
            TokenKind::LParen,
            string(""),
            TokenKind::Dot,
            TokenKind::StringFormat,
            TokenKind::LParen,
            var("a"),
            TokenKind::LBracket,
            TokenKind::Int(-1),
            TokenKind::RBracket,
            TokenKind::RParen,
            TokenKind::RParen,
            TokenKind::Semicolon,
            TokenKind::Eof,
        ]
    );
}

/// Verifies a variable simple offset keeps the variable rather than a bareword key.
#[test]
fn variable_offset_key_stays_a_variable() {
    assert_eq!(
        kinds(r#""$a[$k]";"#),
        vec![
            TokenKind::LParen,
            string(""),
            TokenKind::Dot,
            TokenKind::StringFormat,
            TokenKind::LParen,
            var("a"),
            TokenKind::LBracket,
            var("k"),
            TokenKind::RBracket,
            TokenKind::RParen,
            TokenKind::RParen,
            TokenKind::Semicolon,
            TokenKind::Eof,
        ]
    );
}

/// Verifies `$obj->prop` simple syntax emits the property access tokens.
#[test]
fn simple_property_access_is_interpolated() {
    assert_eq!(
        kinds(r#""$o->p";"#),
        vec![
            TokenKind::LParen,
            string(""),
            TokenKind::Dot,
            TokenKind::StringFormat,
            TokenKind::LParen,
            var("o"),
            TokenKind::Arrow,
            TokenKind::Ident("p".to_string()),
            TokenKind::RParen,
            TokenKind::RParen,
            TokenKind::Semicolon,
            TokenKind::Eof,
        ]
    );
}

/// Verifies `->` followed by a digit is literal text, matching PHP 8.5.6.
///
/// Measured: `"$o->1"` interpolates `$o` alone and keeps `->1` as text (it fails with
/// "Object of class Obj could not be converted to string", proving the object itself was
/// the interpolated value). A property name may not start with a digit.
#[test]
fn arrow_followed_by_a_digit_is_literal_text() {
    assert_eq!(
        kinds(r#""$o->1";"#),
        vec![
            TokenKind::LParen,
            string(""),
            TokenKind::Dot,
            TokenKind::StringFormat,
            TokenKind::LParen,
            var("o"),
            TokenKind::RParen,
            TokenKind::Dot,
            string("->1"),
            TokenKind::RParen,
            TokenKind::Semicolon,
            TokenKind::Eof,
        ]
    );
}

/// Verifies complex `{$expr}` interpolation nests the fragment inside its own parens.
#[test]
fn complex_interpolation_nests_the_fragment() {
    assert_eq!(
        kinds(r#""{$a['k']}";"#),
        vec![
            TokenKind::LParen,
            string(""),
            TokenKind::Dot,
            TokenKind::StringFormat,
            TokenKind::LParen,
            TokenKind::LParen,
            var("a"),
            TokenKind::LBracket,
            string("k"),
            TokenKind::RBracket,
            TokenKind::RParen,
            TokenKind::RParen,
            TokenKind::RParen,
            TokenKind::Semicolon,
            TokenKind::Eof,
        ]
    );
}

/// Verifies a `{` not followed by `$` stays literal text, matching PHP's `"{ $x }"`.
#[test]
fn brace_without_dollar_is_literal_text() {
    assert_eq!(
        kinds(r#""{ $s }";"#),
        vec![
            TokenKind::LParen,
            string("{ "),
            TokenKind::Dot,
            TokenKind::StringFormat,
            TokenKind::LParen,
            var("s"),
            TokenKind::RParen,
            TokenKind::Dot,
            string(" }"),
            TokenKind::RParen,
            TokenKind::Semicolon,
            TokenKind::Eof,
        ]
    );
}

/// Verifies the legacy `${name}` form interpolates the named variable.
#[test]
fn legacy_dollar_brace_form_interpolates() {
    assert_eq!(
        kinds(r#""${v}";"#),
        vec![
            TokenKind::LParen,
            string(""),
            TokenKind::Dot,
            TokenKind::StringFormat,
            TokenKind::LParen,
            TokenKind::LParen,
            var("v"),
            TokenKind::RParen,
            TokenKind::RParen,
            TokenKind::RParen,
            TokenKind::Semicolon,
            TokenKind::Eof,
        ]
    );
}

/// Verifies `$` followed by a digit is literal text and the literal stays ONE token.
///
/// Measured on PHP 8.5.6: `echo "$2-$1";` prints `$2-$1`, because a PHP variable name
/// cannot start with a digit. This is not academic — it is exactly how `preg_replace()`
/// back-references are written inside a double-quoted replacement, so treating `$2` as a
/// variable silently breaks every such call. The magician's general `lex_ident()` DOES
/// accept a leading digit, so the interpolation path must gate on `is_ident_start`.
#[test]
fn dollar_followed_by_a_digit_is_literal_text() {
    assert_eq!(
        kinds(r#""$2-$1";"#),
        vec![string("$2-$1"), TokenKind::Semicolon, TokenKind::Eof]
    );
}

/// Verifies a digit-led simple offset variable is refused rather than read as a variable.
///
/// PHP 8.5.6 on `"$a[$2]"`: `syntax error, unexpected token "$"`.
#[test]
fn digit_led_offset_variable_is_refused() {
    assert_eq!(error(r#""$a[$2]";"#), EvalParseError::ExpectedVariable);
}

/// Verifies `$` with no identifier after it is literal text, so `"$$s"` yields `$` + `$s`.
#[test]
fn dollar_without_identifier_is_literal_text() {
    assert_eq!(
        kinds(r#""$$s";"#),
        vec![
            TokenKind::LParen,
            string("$"),
            TokenKind::Dot,
            TokenKind::StringFormat,
            TokenKind::LParen,
            var("s"),
            TokenKind::RParen,
            TokenKind::RParen,
            TokenKind::Semicolon,
            TokenKind::Eof,
        ]
    );
}

/// Verifies every synthetic token of a multi-line literal carries the opening-quote line
/// and that the token after the literal resumes at the real line.
///
/// `__LINE__` inside a fragment reads these numbers, so an interpolation that stamped the
/// closing-quote line would silently shift diagnostics.
#[test]
fn interpolated_tokens_carry_the_opening_quote_line() {
    let tokens = tokenize("$x;\n\"a\n$v\nb\";\n$y;").expect("fragment should tokenize");
    let lines: Vec<i64> = tokens.iter().map(super::Token::line).collect();
    // `$x` `;` on line 1, then the literal's ten tokens
    // (`(` `"a\n"` `.` `StringFormat` `(` `$v` `)` `.` `"\nb"` `)`) all stamped with
    // its opening-quote line 2,
    // the `;` after the closing quote on line 4, then `$y` `;` on line 5 and EOF.
    assert_eq!(
        kinds("$x;\n\"a\n$v\nb\";\n$y;"),
        vec![
            var("x"),
            TokenKind::Semicolon,
            TokenKind::LParen,
            string("a\n"),
            TokenKind::Dot,
            TokenKind::StringFormat,
            TokenKind::LParen,
            var("v"),
            TokenKind::RParen,
            TokenKind::Dot,
            string("\nb"),
            TokenKind::RParen,
            TokenKind::Semicolon,
            var("y"),
            TokenKind::Semicolon,
            TokenKind::Eof,
        ]
    );
    assert_eq!(lines, vec![1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 4, 5, 5, 5]);
}

/// Verifies `"$a[]"` is refused. PHP 8.5.6: `syntax error, unexpected token "]"`.
///
/// The main compiler lexer accepts this and invents an empty-string key; the port must
/// not reproduce that over-acceptance.
#[test]
fn empty_simple_offset_is_refused() {
    assert_eq!(error(r#""$a[]";"#), EvalParseError::UnexpectedToken);
}

/// Verifies `"$a['k']"` is refused. PHP 8.5.6 rejects quoted keys in simple syntax.
#[test]
fn quoted_simple_offset_is_refused() {
    assert_eq!(error(r#""$a['k']";"#), EvalParseError::UnexpectedToken);
}

/// Verifies `"$a[ 0]"` is refused. PHP 8.5.6 rejects whitespace in simple syntax offsets.
#[test]
fn spaced_simple_offset_is_refused() {
    assert_eq!(error(r#""$a[ 0]";"#), EvalParseError::UnexpectedToken);
}

/// Verifies `"$a[-]"` is refused. PHP 8.5.6: `syntax error, unexpected token "]"`.
#[test]
fn lone_minus_simple_offset_is_refused() {
    assert_eq!(error(r#""$a[-]";"#), EvalParseError::InvalidNumber);
}

/// Verifies a simple offset that never closes is refused rather than silently truncated.
#[test]
fn unterminated_simple_offset_is_refused() {
    assert_eq!(error(r#""$a[0";"#), EvalParseError::UnterminatedString);
}

/// Verifies an unterminated `{$...}` is refused.
#[test]
fn unterminated_complex_interpolation_is_refused() {
    assert_eq!(error(r#""{$v";"#), EvalParseError::UnterminatedString);
}

/// Verifies errors from the recursive brace tokenizer propagate instead of being swallowed.
///
/// Swallowing them would turn arbitrary garbage inside `{...}` into silently accepted
/// text, which is the over-acceptance this port is most exposed to.
#[test]
fn garbage_inside_braces_propagates_the_inner_error() {
    assert_eq!(error(r#""{$ }";"#), EvalParseError::ExpectedVariable);
}

/// Verifies an unterminated double-quoted literal is still refused.
#[test]
fn unterminated_double_quoted_literal_is_refused() {
    assert_eq!(error(r#""abc"#), EvalParseError::UnterminatedString);
}

/// Verifies a nested literal inside `{$...}` is captured whole, braces and quotes included.
#[test]
fn nested_literal_inside_braces_is_captured_verbatim() {
    assert_eq!(
        kinds(r#""{$a['}{']}";"#),
        vec![
            TokenKind::LParen,
            string(""),
            TokenKind::Dot,
            TokenKind::StringFormat,
            TokenKind::LParen,
            TokenKind::LParen,
            var("a"),
            TokenKind::LBracket,
            string("}{"),
            TokenKind::RBracket,
            TokenKind::RParen,
            TokenKind::RParen,
            TokenKind::RParen,
            TokenKind::Semicolon,
            TokenKind::Eof,
        ]
    );
}

/// Pins every base PHP writes an integer literal in.
///
/// The eval lexer used to read decimal digits only. `0700` therefore tokenized as the integer
/// SEVEN HUNDRED rather than 448, and `0x1F` / `0b101` / `0o17` / `1_000` made the whole
/// fragment invalid. A plain `eval('return mkdir($p, 0700, true);')` reached both: the mode
/// arrived as 700, which `mkdir(2)` then masked into the nonsense permissions `0254`.
///
/// Every expectation is the host PHP 8.5.10 value for the same literal.
#[test]
fn integer_literals_are_read_in_every_php_base() {
    assert_eq!(kinds("0700"), vec![TokenKind::Int(448), TokenKind::Eof]);
    assert_eq!(kinds("0o17"), vec![TokenKind::Int(15), TokenKind::Eof]);
    assert_eq!(kinds("0O17"), vec![TokenKind::Int(15), TokenKind::Eof]);
    assert_eq!(kinds("0x1F"), vec![TokenKind::Int(31), TokenKind::Eof]);
    assert_eq!(kinds("0X1f"), vec![TokenKind::Int(31), TokenKind::Eof]);
    assert_eq!(kinds("0b101"), vec![TokenKind::Int(5), TokenKind::Eof]);
    assert_eq!(kinds("0B101"), vec![TokenKind::Int(5), TokenKind::Eof]);
    assert_eq!(kinds("42"), vec![TokenKind::Int(42), TokenKind::Eof]);
    assert_eq!(kinds("0"), vec![TokenKind::Int(0), TokenKind::Eof]);
}

/// Pins PHP's `_` numeric separators, which are legal only BETWEEN digits.
#[test]
fn numeric_separators_are_dropped_between_digits() {
    assert_eq!(kinds("1_000"), vec![TokenKind::Int(1000), TokenKind::Eof]);
    assert_eq!(kinds("0xFF_FF"), vec![TokenKind::Int(65535), TokenKind::Eof]);
    assert_eq!(kinds("0b1010_1010"), vec![TokenKind::Int(170), TokenKind::Eof]);
    assert_eq!(kinds("1_000.5"), vec![TokenKind::Float(1000.5), TokenKind::Eof]);
}

/// Pins the float spellings, including the exponent the decimal-only scanner never read.
#[test]
fn float_literals_keep_their_fraction_and_exponent() {
    assert_eq!(kinds("1.5"), vec![TokenKind::Float(1.5), TokenKind::Eof]);
    assert_eq!(kinds("1e3"), vec![TokenKind::Float(1000.0), TokenKind::Eof]);
    assert_eq!(kinds("1E3"), vec![TokenKind::Float(1000.0), TokenKind::Eof]);
    assert_eq!(kinds("1.5e-2"), vec![TokenKind::Float(0.015), TokenKind::Eof]);
    assert_eq!(kinds("2e+2"), vec![TokenKind::Float(200.0), TokenKind::Eof]);
    assert_eq!(kinds("1."), vec![TokenKind::Float(1.0), TokenKind::Eof]);
    assert_eq!(kinds("1000."), vec![TokenKind::Float(1000.0), TokenKind::Eof]);
    assert_eq!(kinds("1.e3"), vec![TokenKind::Float(1000.0), TokenKind::Eof]);
}

/// An integer literal past `PHP_INT_MAX` becomes a float in PHP rather than an error, in
/// every base.
#[test]
fn oversized_integer_literals_become_floats() {
    assert_eq!(
        kinds("9223372036854775808"),
        vec![TokenKind::Float(9223372036854775808.0), TokenKind::Eof]
    );
    assert_eq!(
        kinds("0xFFFFFFFFFFFFFFFFF"),
        vec![TokenKind::Float(295147905179352825855.0), TokenKind::Eof]
    );
}

/// Pins the malformed literals PHP refuses, which the radix support must refuse too.
///
/// `078` is the one that mattered: `8` is not an octal digit, so the legacy-octal conversion
/// reached a `to_digit(8)` that cannot answer and PANICKED the interpreter. PHP reports
/// "Invalid numeric literal" for all of these, and so does the scanner now.
#[test]
fn malformed_numeric_literals_are_refused() {
    assert_eq!(error("078"), EvalParseError::InvalidNumber);
    assert_eq!(error("099"), EvalParseError::InvalidNumber);
    assert_eq!(error("0o78"), EvalParseError::InvalidNumber);
    assert_eq!(error("0x1G"), EvalParseError::InvalidNumber);
    assert_eq!(error("0b12"), EvalParseError::InvalidNumber);
    assert_eq!(error("123abc"), EvalParseError::InvalidNumber);
    assert_eq!(error("0x"), EvalParseError::InvalidNumber);
    assert_eq!(error("1e"), EvalParseError::InvalidNumber);
}

/// `\u{…}` is decoded to its codepoint's UTF-8 bytes, as reference PHP 8.5.10 decodes it.
///
/// The eval lexer had no `\u` arm and kept the six characters `\u{e9}`. Without a `{` the
/// escape stays literal; an empty, non-hex or out-of-range body is refused.
#[test]
fn a_unicode_escape_is_decoded_to_utf8() {
    assert_eq!(kinds("\"\\u{e9}\";")[0], string("é"));
    assert_eq!(kinds("\"\\u{1F600}!\";")[0], string("😀!"));
    assert_eq!(kinds("\"\\u41\";")[0], string("\\u41"));
    assert_eq!(error("\"\\u{}\";"), EvalParseError::InvalidUtf8);
    assert_eq!(error("\"\\u{zz}\";"), EvalParseError::InvalidUtf8);
    assert_eq!(error("\"\\u{110000}\";"), EvalParseError::InvalidUtf8);
}

/// A `?>` in a line comment inside `{$…}` is refused, as reference PHP refuses it.
///
/// It ends the comment, then PHP mode, in the middle of the expression: PHP 8.5.10 raises a
/// parse error for `"{$a[// ?>⏎"k"]}"`, and the eval lexer evaluated it to `v` (PR #968 review,
/// two reviewers). A `?>` elsewhere in the capture is still an ordinary pair of characters.
#[test]
fn a_close_tag_in_a_line_comment_inside_an_interpolation_is_refused() {
    assert_eq!(error("\"{$a[// ?>\n\"k\"]}\";"), EvalParseError::UnexpectedToken);
    assert_eq!(error("\"{$a[# ?>\n\"k\"]}\";"), EvalParseError::UnexpectedToken);
    assert_eq!(kinds("\"{$a[/* ?> */\"k\"]}\";"), kinds(r#""{$a["k"]}";"#));
}

/// A comment inside `{$…}` is inert to the eval lexer too: the fragment lexes exactly as it does
/// without the comment. A quote or brace in the comment used to end the capture or open a string.
///
/// The empty comments pin a second defect: the capture skipped the first byte of a block
/// comment's body, which for `/**/` is the closing star, so the scan ran past `*/` and the
/// fragment failed to parse (PR #968 review; reference PHP 8.5.10 prints `v`).
#[test]
fn a_comment_inside_a_complex_interpolation_is_inert() {
    let plain = kinds(r#""{$a["k"]}";"#);
    for source in [
        r#""{$a[/**/"k"]}";"#,
        r#""{$a[/***/"k"]}";"#,
        r#""{$a[/*/ */"k"]}";"#,
        r#""{$a[/* " */ "k"]}";"#,
        r#""{$a[/* } { */ "k"]}";"#,
        "\"{$a[ // \" } '\n\"k\"]}\";",
        "\"{$a[ # \" }\n\"k\"]}\";",
    ] {
        assert_eq!(kinds(source), plain, "{source}");
    }
}

/// Shared scans count newlines before handing the lexer back to the next token.
#[test]
fn shared_string_scans_preserve_following_token_lines() {
    let source = "'a\nb';\n\"{$a[/* a\nb */ 'k']}\";\n__LINE__;";
    let tokens = tokenize(source).expect("multiline strings should tokenize");
    assert!(matches!(tokens[0].kind(), TokenKind::String(value) if value == "a\nb"));
    assert_eq!(tokens[1].line(), 2);
    assert_eq!(tokens[tokens.len() - 3].line(), 5);
}

/// Retains generic PHPDoc comments while ordinary block and line comments remain trivia.
#[test]
fn generic_doc_comments_keep_lines_and_content() {
    let tokens = tokenize("/* ignored */\n/** @template T */\nfunction id() {}").unwrap();
    assert!(matches!(tokens[0].kind(), TokenKind::DocComment(comment) if comment == "/** @template T */"));
    assert_eq!(tokens[0].line(), 2);
    assert!(matches!(tokens[1].kind(), TokenKind::Ident(name) if name == "function"));
    assert_eq!(tokens[1].line(), 3);
}

/// Verifies a reserved word glued to `\` and a further segment lexes as the head of a qualified
/// name (#826), while the same word with a space before the `\`, an ordinary identifier, and a
/// leading `namespace\` (the relative-name prefix) keep their `Ident` token.
#[test]
fn reserved_word_glued_into_a_name_is_a_name_head() {
    let ident = |name: &str| TokenKind::Ident(name.to_string());
    assert_eq!(
        kinds(r"Function\Lib; use function \f; Vendor\Lib; namespace\x;"),
        vec![
            TokenKind::ReservedNameHead("Function".to_string()),
            TokenKind::Backslash,
            ident("Lib"),
            TokenKind::Semicolon,
            ident("use"),
            ident("function"),
            TokenKind::Backslash,
            ident("f"),
            TokenKind::Semicolon,
            ident("Vendor"),
            TokenKind::Backslash,
            ident("Lib"),
            TokenKind::Semicolon,
            ident("namespace"),
            TokenKind::Backslash,
            ident("x"),
            TokenKind::Semicolon,
            TokenKind::Eof,
        ]
    );
}
