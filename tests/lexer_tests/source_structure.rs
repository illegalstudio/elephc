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

/// Verifies a leading `#!` line produces no output token and does not renumber the code.
///
/// PHP's CLI removes the whole line, newline included -- `php` on this source prints `hi` with
/// no leading blank line -- while still reporting the `echo` on physical line 3. Without the
/// removal the line is text before `<?php`, so it lexes as `Echo "#!..."` and every compiled
/// console entry point prints its own shebang.
#[test]
fn test_leading_shebang_is_removed_without_renumbering() {
    let spanned = tokenize("#!/usr/bin/env php\n<?php\necho \"hi\";").unwrap();
    let kinds: Vec<Token> = spanned.iter().map(|(t, _)| t.clone()).collect();
    assert_eq!(kinds[0], Token::OpenTag);
    assert_eq!(kinds[1], Token::Echo);
    assert_eq!(spanned[0].1.span.line, 2, "the open tag sits on physical line 2");
    assert_eq!(spanned[1].1.span.line, 3, "the echo sits on physical line 3");
}

/// Verifies `#!` is a shebang only at the very start: anywhere else it is an ordinary comment.
#[test]
fn test_hash_bang_after_the_open_tag_is_a_comment() {
    let t = tokens("<?php\n#!/usr/bin/env php\necho \"hi\";");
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

/// Verifies missing `<?php` open tag produces a lex error.
#[test]
fn test_missing_open_tag() {
    assert!(tokenize("echo \"hi\";").is_err());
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
