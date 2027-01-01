//! Purpose:
//! Integration or regression tests for lexer tokenization coverage of PHP source structure, including open tag, line comment, and block comment.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP source is tokenized and assertions check exact token kinds, literals, and source structure.

use super::*;

/// Keeps physical spans while projecting trivia gaps and returning from a decoded literal.
#[test]
fn test_shared_scanner_preserves_source_spans_after_interpolation() {
    use elephc::lexer::tokenize_with_mode_and_source_id;
    use elephc::source::SourceMode;

    let tokens = tokenize_with_mode_and_source_id(
        "\u{feff}/*é*/<?php\n/*é*/ $名 = \"{$x}\";\n/* note */\n",
        SourceMode::Php,
        17,
    ).expect("the shared scanner should decode interpolation and resume after the quote");
    let start = tokens[0].1.span;
    let variable = tokens[1].1.span;
    let (semicolon, semicolon_metadata) = &tokens[tokens.len() - 2];
    let end = tokens.last().unwrap().1.span;

    assert_eq!(tokens[1].0, Token::Variable("名".into()));
    assert_eq!((start.line, start.col), (1, 6));
    assert_eq!((variable.line, variable.col, variable.end_column()), (2, 7, 9));
    assert_eq!(*semicolon, Token::Semicolon);
    assert_eq!((semicolon_metadata.span.line, semicolon_metadata.span.col), (2, 18));
    assert_eq!((end.line, end.col), (4, 1));
    assert!(tokens.iter().all(|(_, metadata)| metadata.span.source_id() == 17));
}

/// Verifies `<?php` produces `OpenTag` and EOF, the bare minimum valid PHP script.
#[test]
fn test_open_tag() {
    let t = tokens("<?php");
    assert_eq!(t, vec![Token::OpenTag, Token::Eof]);
}

/// Verifies a trailing `?>` close tag at end of input: the newline PHP swallows right
/// after the tag leaves no token, and the empty HTML stretch still marks the close as
/// the implicit statement terminator.
#[test]
fn test_close_tag_at_eof() {
    let t = tokens("<?php echo 1;\n?>\n");
    assert_eq!(
        t,
        vec![
            Token::OpenTag,
            Token::Echo,
            Token::IntLiteral(1),
            Token::Semicolon,
            Token::InlineHtml(String::new()),
            Token::Eof,
        ]
    );
}

/// Verifies `?>` swallows php's whole NEWLINE sequence (`\r\n`, `\n`, and a lone `\r`).
///
/// PHP's lexer eats ONE newline after a close tag, and NEWLINE includes CRLF and a bare CR;
/// consuming only `\n` leaked the `\r` into the inline HTML of every CRLF-terminated file
/// (`<?php echo "A"; ?>\r\nB` printed `A\r\nB` where php prints `AB`).
#[test]
fn test_close_tag_swallows_crlf_and_cr() {
    for terminator in ["\r\n", "\n", "\r"] {
        let source = format!("<?php echo 1; ?>{terminator}B");
        let t = tokens(&source);
        assert_eq!(
            t,
            vec![
                Token::OpenTag,
                Token::Echo,
                Token::IntLiteral(1),
                Token::Semicolon,
                Token::InlineHtml("B".to_string()),
                Token::Eof,
            ],
            "close tag must swallow the {terminator:?} terminator"
        );
    }
}

/// Verifies mid-file close/open pairs: the text between `?>` and the next `<?php` is
/// inline HTML, and the re-entry tag puts the stream back in code mode.
#[test]
fn test_close_tag_inline_html_and_reentry() {
    let t = tokens("<?php echo 1 ?>x<?php echo 2;");
    assert_eq!(
        t,
        vec![
            Token::OpenTag,
            Token::Echo,
            Token::IntLiteral(1),
            Token::InlineHtml("x".to_string()),
            Token::OpenTag,
            Token::Echo,
            Token::IntLiteral(2),
            Token::Semicolon,
            Token::Eof,
        ]
    );
}

/// Verifies a leading UTF-8 BOM (U+FEFF) before `<?php` is stripped, so files saved by
/// editors that emit BOM-prefixed UTF-8 still tokenize starting at `OpenTag`.
#[test]
fn test_utf8_bom_before_open_tag_is_stripped() {
    let t = tokens("\u{feff}<?php echo \"hi\";");
    assert_eq!(t[0], Token::OpenTag);
    assert_eq!(t[1], Token::Echo);
}

/// Verifies `// ...` line comments are consumed and do not appear in the token stream.
#[test]
fn test_line_comment() {
    let t = tokens("<?php // this is a comment\necho \"hi\";");
    assert_eq!(t[1], Token::Echo);
}

/// Verifies `/* ... */` block comments are consumed and do not appear in the token stream.
#[test]
fn test_block_comment() {
    let t = tokens("<?php /* block */ echo \"hi\";");
    assert_eq!(t[1], Token::Echo);
}

/// Verifies consecutive comments (block and line) are all skipped correctly.
#[test]
fn test_consecutive_comments() {
    let t = tokens("<?php /* a *//* b */// c\necho \"ok\";");
    assert_eq!(t[1], Token::Echo);
}

// --- Complex tokens ---

/// Verifies text without an open tag lexes as literal output, as PHP prints it verbatim.
#[test]
fn test_source_without_open_tag_is_inline_output() {
    assert_eq!(
        tokens("echo \"hi\";"),
        vec![
            Token::OpenTag,
            Token::Echo,
            Token::StringLiteral("echo \"hi\";".into()),
            Token::Semicolon,
            Token::Eof,
        ]
    );
}

/// Verifies `?>` lexes as a statement terminator, swallows one newline, and the text up to
/// the next `<?=` becomes an `echo`.
#[test]
fn test_close_tag_and_reopening_with_echo_tag() {
    assert_eq!(
        tokens("<?php $a ?>\n\nx<?= $a;"),
        vec![
            Token::OpenTag,
            Token::Variable("a".into()),
            Token::Semicolon,
            Token::Echo,
            Token::StringLiteral("\nx".into()),
            Token::Semicolon,
            Token::Echo,
            Token::Variable("a".into()),
            Token::Semicolon,
            Token::Eof,
        ]
    );
}

/// Verifies `<?php` is case-insensitive and `<?phpx` is the short tag followed by code.
#[test]
fn test_open_tag_case_and_short_tag_boundary() {
    assert_eq!(tokens("<?PhP $a;")[1], Token::Variable("a".into()));
    assert_eq!(tokens("<?phpx;")[1], Token::Identifier("phpx".into()));
}

/// Verifies an unterminated double-quoted string produces a lex error.
#[test]
fn test_unterminated_string() {
    assert!(tokenize("<?php \"no closing").is_err());
}

// --- Spans ---

/// Verifies line tracking: `echo` on line 2 reports line=2, col=1.
#[test]
fn test_span_tracking() {
    let spanned = tokenize("<?php\necho \"hi\";").unwrap();
    let echo_span = spanned[1].1.span;
    assert_eq!(echo_span.line, 2);
    assert_eq!(echo_span.col, 1);
}

/// Verifies multiline sources report the correct line number for the last token.
#[test]
fn test_span_multiline() {
    let spanned = tokenize("<?php\n\n\n$x").unwrap();
    let var_span = spanned[1].1.span;
    assert_eq!(var_span.line, 4);
}

// --- Strict comparison ---

/// Verifies trailing space after `<?php` still produces only `OpenTag` + `Eof`.
#[test]
fn test_empty_after_open_tag() {
    let t = tokens("<?php ");
    assert_eq!(t, vec![Token::OpenTag, Token::Eof]);
}

/// Verifies `<?php` with no trailing whitespace produces `OpenTag` + `Eof`.
#[test]
fn test_open_tag_no_trailing_space() {
    let t = tokens("<?php");
    assert_eq!(t, vec![Token::OpenTag, Token::Eof]);
}

/// Verifies `<?php\n` (newline only after open tag) produces `OpenTag` + `Eof`.
#[test]
fn test_open_tag_newline_only() {
    let t = tokens("<?php\n");
    assert_eq!(t, vec![Token::OpenTag, Token::Eof]);
}

/// Verifies a line comment after open tag with no trailing code produces `OpenTag` + `Eof`.
#[test]
fn test_open_tag_with_comment_no_code() {
    let t = tokens("<?php // nothing here\n");
    assert_eq!(t, vec![Token::OpenTag, Token::Eof]);
}

/// Verifies a block comment after open tag with no trailing code produces `OpenTag` + `Eof`.
#[test]
fn test_open_tag_with_block_comment_no_code() {
    let t = tokens("<?php /* empty */");
    assert_eq!(t, vec![Token::OpenTag, Token::Eof]);
}
