//! Purpose:
//! Associates PHPDoc with individual declaration tokens instead of whole source lines.
//! Recovers comments only between lexer tokens, excluding strings and ordinary comments.
//!
//! Called from:
//! - `crate::docblock::collect()` before applying annotations to a physical file's AST.
//!
//! Key details:
//! - Keys retain both line and column, so members cannot adopt their owner's docblock.
//! - Attribute groups are skipped with token-balanced brackets.
//! - Property declarators also get their declaration's block because their spans start at `$`.
//! - The raw text of every docblock is also retained by declaration span for
//!   `ReflectionClass`/`ReflectionFunction`/`ReflectionProperty` doc-comment metadata; the
//!   registry is per-compilation and reset before the entry file is lexed.

use std::cell::RefCell;
use std::collections::HashMap;

use crate::lexer::{tokenize, tokenize_with_mode, SpannedToken, Token};
use crate::source::SourceMode;
use crate::span::Span;

use super::{parse_block, DocBlock};

thread_local! {
    /// Raw docblock text keyed by `(source id, line, column)` of its declaration.
    static RAW_DOC_COMMENTS: RefCell<HashMap<(u32, u32, u32), String>> = RefCell::new(HashMap::new());
    /// Predefined constants the lexer replaced by their value, keyed like the docblocks.
    static NAMED_CONSTANTS: RefCell<HashMap<(u32, u32, u32), &'static str>> = RefCell::new(HashMap::new());
}

/// One physical file's annotated and raw docblock positions.
pub(super) struct CollectedDocBlocks {
    /// Blocks carrying an annotation this pass consumes, keyed by declaration position.
    pub blocks: HashMap<(u32, u32), DocBlock>,
    /// Every docblock's raw text keyed by declaration position, before source identity is
    /// attached by the caller (which owns the AST's source identity).
    pub raw: Vec<((u32, u32), String)>,
    /// Every predefined constant the lexer replaces by its value, keyed by position.
    pub constants: Vec<((u32, u32), &'static str)>,
}

/// Clears the raw doc-comment and named-constant registries at the start of one compilation.
pub fn reset_raw_doc_comments() {
    RAW_DOC_COMMENTS.with(|comments| comments.borrow_mut().clear());
    NAMED_CONSTANTS.with(|constants| constants.borrow_mut().clear());
}

/// Publishes one file's named constants under the source identity its AST spans carry.
pub(super) fn register_named_constants(source_id: u32, constants: Vec<((u32, u32), &'static str)>) {
    NAMED_CONSTANTS.with(|known| {
        known.borrow_mut().extend(constants.into_iter().map(|((line, col), name)| ((source_id, line, col), name)));
    });
}

/// Returns the predefined constant written at `span`, whose expression only holds the value.
pub(crate) fn named_constant(span: Span) -> Option<&'static str> {
    NAMED_CONSTANTS.with(|known| known.borrow().get(&(span.source_id(), span.line, span.col)).copied())
}

/// Publishes one file's raw docblocks under the source identity its AST spans carry.
pub(super) fn register_raw_doc_comments(source_id: u32, raw: Vec<((u32, u32), String)>) {
    RAW_DOC_COMMENTS.with(|comments| {
        let mut comments = comments.borrow_mut();
        for ((line, col), text) in raw {
            comments.insert((source_id, line, col), text);
        }
    });
}

/// Returns the raw `/** ... */` text attached to the declaration at `span`.
pub(crate) fn raw_doc_comment(span: Span) -> Option<String> {
    RAW_DOC_COMMENTS.with(|comments| {
        comments
            .borrow()
            .get(&(span.source_id(), span.line, span.col))
            .cloned()
    })
}

/// Returns the spans the first closure of a statement can start at, before any brace or `;`.
fn first_closure_spans(tokens: &[SpannedToken]) -> Vec<Span> {
    for (index, (token, meta)) in tokens.iter().enumerate() {
        match token {
            Token::Function if tokens.get(index + 1).is_some_and(|(next, _)| matches!(next, Token::Identifier(_))) => break,
            Token::Function | Token::Fn => {
                let is_static = index > 0 && matches!(tokens[index - 1].0, Token::Static);
                let start = is_static.then(|| tokens[index - 1].1.span);
                return start.into_iter().chain([meta.span]).collect();
            }
            Token::LBrace | Token::RBrace | Token::Semicolon | Token::Eof => break,
            _ => {}
        }
    }
    Vec::new()
}

/// Collects annotated declaration positions, including property declarator positions.
pub(super) fn collect(source: &str) -> CollectedDocBlocks {
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    let mut blocks = HashMap::new();
    let mut raw = Vec::new();
    let Ok(tokens) = tokenize(source).or_else(|_| tokenize_with_mode(source, SourceMode::Lfc)) else {
        return CollectedDocBlocks { blocks, raw, constants: Vec::new() };
    };
    let mut lines = Vec::new();
    let mut offset = 0;
    for line in source.split_inclusive('\n') {
        let columns = (!line.is_ascii()).then(|| line.char_indices().map(|(index, _)| index).collect());
        lines.push((offset, line.len(), columns));
        offset += line.len();
    }
    lines.push((source.len(), 0, None));
    let mut previous_end = 0;
    for (index, (token, meta)) in tokens.iter().enumerate() {
        let start = source_offset(&lines, meta.span.line, meta.span.col);
        if start >= previous_end {
            if let Some(comment) = last_docblock(&source[previous_end..start]) {
                let block = parse_block(&comment.lines().collect::<Vec<_>>());
                if let Some(target) = declaration_after_attributes(&tokens, index) {
                    let target_is_modifier = matches!(
                        tokens[target].0,
                        Token::Public
                            | Token::Protected
                            | Token::Private
                            | Token::Static
                            | Token::Abstract
                            | Token::Final
                            | Token::ReadOnly
                    );
                    let mut raw_spans = vec![tokens[target].1.span];
                    // AST declaration spans may start at different tokens than the docblock
                    // target (a class span begins at `class`, a constant span at its name), so
                    // retain the raw comment on every token that can begin that declaration.
                    // The scan stops at the first initializer/body: php attaches a leading
                    // docblock only to the FIRST declarator of `public $a, $b;`.
                    for (token, meta) in &tokens[target..] {
                        if matches!(
                            token,
                            Token::Function
                                | Token::Class
                                | Token::Interface
                                | Token::Trait
                                | Token::Enum
                        ) {
                            // A modifier-start target (`public function`, `final class`) also
                            // needs its declaration keyword; a body token (`}` followed by the
                            // next method) must not adopt this docblock.
                            if target_is_modifier {
                                raw_spans.push(meta.span);
                            }
                            break;
                        }
                        if matches!(
                            token,
                            Token::LParen
                                | Token::LBrace
                                | Token::Semicolon
                                | Token::Assign
                                | Token::Comma
                                | Token::Eof
                        ) {
                            break;
                        }
                        raw_spans.push(meta.span);
                    }
                    // PHP hands a docblock to the next function declaration, so one written before a
                    // statement documents the first closure inside it.
                    raw_spans.extend(first_closure_spans(&tokens[target..]));
                    for span in &raw_spans {
                        raw.push(((span.line, span.col), comment.to_string()));
                    }
                    if !block.is_empty() {
                        let mut annotation_spans = vec![tokens[target].1.span];
                        // Property AST spans start at each variable, after modifiers and hints;
                        // generic annotations historically apply to every declarator.
                        for (token, meta) in &tokens[target..] {
                            if matches!(token, Token::Function | Token::Class | Token::Interface
                                | Token::Trait | Token::Enum | Token::LParen | Token::LBrace
                                | Token::Semicolon | Token::Eof)
                            {
                                // A method's AST span starts at `function`, after its modifiers.
                                if target_is_modifier && matches!(token, Token::Function) {
                                    annotation_spans.push(meta.span);
                                }
                                break;
                            }
                            if matches!(token, Token::Variable(_)) {
                                annotation_spans.push(meta.span);
                            }
                        }
                        for span in &annotation_spans {
                            blocks.insert((span.line, span.col), block.clone());
                        }
                    }
                }
            }
        }
        if *token == Token::OpenTag && source[start..].starts_with("<?php") {
            // The opening tag has a point span rather than the ordinary token extent.
            previous_end = start + 5;
        } else if *token != Token::Eof {
            previous_end = previous_end.max(source_offset(
                &lines, meta.span.end_line, meta.span.end_column(),
            ));
        }
    }
    let constants = tokens
        .iter()
        .enumerate()
        .filter_map(|(index, (token, meta))| {
            // The expression of a fully qualified name starts at its `\`.
            let start = match index.checked_sub(1).map(|before| &tokens[before]) {
                Some((Token::Backslash, meta)) => meta.span,
                _ => meta.span,
            };
            let name = token.constant_name().filter(|name| !name.starts_with("__"))?;
            Some(((start.line, start.col), name))
        })
        .collect();
    CollectedDocBlocks { blocks, raw, constants }
}

/// Converts the lexer's character coordinates to a byte offset in the original source.
fn source_offset(lines: &[(usize, usize, Option<Vec<usize>>)], line: u32, col: u32) -> usize {
    let (offset, len, columns) = &lines[line as usize - 1];
    offset + columns.as_ref().map_or(col as usize - 1, |columns| {
        columns.get(col as usize - 1).copied().unwrap_or(*len)
    })
}

/// Finds the last real docblock in a gap made of whitespace and comments.
fn last_docblock(mut gap: &str) -> Option<&str> {
    let mut last = None;
    loop {
        gap = gap.trim_start();
        if gap.is_empty() {
            return last;
        }
        if gap.starts_with("//") || gap.starts_with('#') {
            gap = gap.find('\n').map_or("", |end| &gap[end + 1..]);
        } else if gap.starts_with("/*") {
            // The opener is consumed before the closer is searched for, as php's lexer does: in
            // `/*/ kept */` the `*` of `/*` and the `/` after it are not a closer, so finding `*/`
            // from the start ended the comment at its third byte and read the rest as code.
            let end = gap[2..].find("*/")? + 4;
            // Only a docblock replaces the one already seen. An ordinary `/* … */` between the
            // docblock and its declaration, on one line or several, is skipped like `//` is; it
            // used to clear `last`, and the declaration lost its `@template`.
            if is_docblock(gap) {
                last = Some(&gap[..end]);
            }
            gap = &gap[end..];
        } else {
            return None;
        }
    }
}

/// Returns whether a comment starting `gap` is a docblock as php's lexer defines one.
///
/// `T_DOC_COMMENT` is `/**` followed by a space, tab, LF or CR. `/***` banners and the empty
/// `/**/` are ordinary `T_COMMENT`s, and `ReflectionFunction::getDocComment()` skips them, so they
/// must not replace the real docblock above them.
fn is_docblock(gap: &str) -> bool {
    // php's rule is `"/**"[ \n\r\t]`: a form feed, a vertical tab or a non-breaking space after
    // the opener makes an ordinary comment, which `getDocComment()` ignores too.
    gap.strip_prefix("/**")
        .and_then(|rest| rest.chars().next())
        .is_some_and(|next| matches!(next, ' ' | '\t' | '\n' | '\r'))
}

/// Skips consecutive attribute groups and returns the declaration's first token.
fn declaration_after_attributes(tokens: &[SpannedToken], mut index: usize) -> Option<usize> {
    while tokens.get(index)?.0 == Token::AttrOpen {
        index += 1;
        let mut depth = 1;
        while depth > 0 {
            match tokens.get(index)?.0 {
                Token::AttrOpen | Token::LBracket => depth += 1,
                Token::RBracket => depth -= 1,
                Token::Eof => return None,
                _ => {}
            }
            index += 1;
        }
    }
    (tokens.get(index)?.0 != Token::Eof).then_some(index)
}
