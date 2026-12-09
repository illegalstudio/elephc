//! Purpose:
//! Parses PHP namespace declarations and use import statements.
//! Handles nested namespace bodies, grouped imports, aliases, and use-kind prefixes.
//!
//! Called from:
//! - `crate::syntax::parser::stmt::parse_stmt()`.
//!
//! Key details:
//! - Namespace and use syntax remains syntactic here; canonical resolution happens in `crate::name_resolver`.

use crate::syntax::parser::validation_only;
use crate::syntax::errors::CompileError;
use crate::syntax::lexer::{SpannedToken, Token};
use crate::syntax::names::{Name, NameKind};
use crate::syntax::parser::ast::{Stmt, StmtKind, UseItem, UseKind};
use crate::syntax::span::Span;

use super::{
    expect_semicolon, expect_token, name_part_from_token, parse_file_or_namespace_scope_item,
    parse_name, recover_to_statement_boundary,
};

/// Parses a `namespace` declaration or block.
///
/// Consumes the `namespace` keyword, then either:
/// - Parses a simple `namespace Name;` declaration, or
/// - Parses a `namespace Name { ... }` block containing statements.
///
/// Collects parse errors during block parsing and reports them all if the block
/// closes successfully.
pub(super) fn parse_namespace_stmt(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Stmt, CompileError> {
    // PHP refuses a namespace declaration anywhere but the top level of a file ("syntax
    // error, unexpected token namespace"). The resolver would scope one inside a function or
    // `if` body to that body while the relative-name tracking below is file-wide, so the two
    // could disagree on what `namespace\X` means after it.
    if !crate::syntax::parser::at_top_level_statement() {
        return Err(CompileError::new(
            span,
            "Namespace declarations are only allowed at the top level of a file, not inside a block, a function or another namespace",
        ));
    }
    *pos += 1; // consume namespace

    let name = if *pos < tokens.len() && tokens[*pos].0 == Token::LBrace {
        None
    } else if crate::syntax::parser::relative_name_starts_at(tokens, *pos) {
        // `namespace namespace\X;` would declare a name relative to itself; PHP refuses it.
        return Err(CompileError::new(
            span,
            "Expected namespace name after 'namespace'",
        ));
    } else if *pos < tokens.len() && tokens[*pos].0 == Token::Backslash {
        // `namespace\CONFIG;` is a relative name, not a declaration, and a declared name is
        // never fully qualified. Read as one, `\CONFIG` silently renamed the rest of the file.
        return Err(CompileError::new(
            span,
            "Expected namespace name after 'namespace'; a namespace declaration cannot start with '\\'",
        ));
    } else if let Some(word) = single_reserved_namespace_name(tokens, *pos) {
        // PHP accepts any reserved word but `namespace` as a one-segment namespace name:
        // `namespace Default;`, `namespace List { ... }` (#840).
        *pos += 1;
        Some(Name::unqualified(word))
    } else {
        Some(parse_name(
            tokens,
            pos,
            span,
            "Expected namespace name after 'namespace'",
        )?)
    };

    let declared_parts = name.as_ref().map(|name| name.parts.clone()).unwrap_or_default();
    if *pos < tokens.len() && tokens[*pos].0 == Token::Semicolon {
        *pos += 1;
        // `namespace X;` is the current namespace for relative names until the next declaration.
        crate::syntax::parser::enter_namespace(declared_parts);
        return Ok(Stmt::new(StmtKind::NamespaceDecl { name }, span));
    }

    expect_token(
        tokens,
        pos,
        &Token::LBrace,
        "Expected ';' or '{' after namespace name",
    )?;
    // A braced block is the current namespace for its body only; its `}` restores the one
    // before it, as the name resolver scopes the block.
    let previous_namespace = crate::syntax::parser::enter_namespace(declared_parts);
    let _namespace_body = crate::syntax::parser::enter_braced_namespace_body();
    let mut body = Vec::new();
    let mut errors = Vec::new();
    // Anonymous classes are hoisted out of expression position and appended to the program. One
    // written inside this block must land INSIDE it, or it loses the block's namespace and `use`
    // imports: `namespace { use Lib\T; … new class { use T; } }` failed with "unknown or invalid
    // trait 'T'". Classes hoisted before the block belong to the enclosing scope and are put back.
    let outer_anonymous_classes = crate::syntax::parser::take_anonymous_classes();
    while *pos < tokens.len() && !matches!(tokens[*pos].0, Token::RBrace | Token::Eof) {
        match parse_file_or_namespace_scope_item(tokens, pos, &mut body, false) {
            Ok(()) => {}
            Err(error) => {
                errors.extend(error.flatten());
                recover_to_statement_boundary(tokens, pos);
            }
        }
    }
    crate::syntax::parser::restore_namespace(previous_namespace);
    body.append(&mut crate::syntax::parser::take_anonymous_classes());
    crate::syntax::parser::restore_anonymous_classes(outer_anonymous_classes);
    expect_token(
        tokens,
        pos,
        &Token::RBrace,
        "Expected '}' after namespace block",
    )?;
    if !errors.is_empty() {
        return Err(CompileError::from_many(errors));
    }
    Ok(Stmt::new(StmtKind::NamespaceBlock { name, body }, span))
}

/// Returns the spelling of a reserved word used alone as a namespace declaration name, as in
/// `namespace Default;` or `namespace List { ... }`, or `None` when the token at `pos` is not a
/// keyword followed by `;` or `{`. `namespace` itself is refused, as PHP refuses it ("Cannot
/// use 'Namespace' as namespace name"); a keyword glued into a longer name is already an
/// identifier (see `crate::syntax::lexer::qualified_names`).
fn single_reserved_namespace_name(tokens: &[SpannedToken], pos: usize) -> Option<String> {
    let (token, metadata) = tokens.get(pos)?;
    if matches!(token, Token::Identifier(_)) {
        return None;
    }
    if !validation_only() && matches!(token, Token::Namespace) {
        return None;
    }
    if !matches!(tokens.get(pos + 1), Some((Token::Semicolon | Token::LBrace, _))) {
        return None;
    }
    crate::syntax::parser::keyword_name::bareword_name_from_token(token, metadata)
}

/// Parses a `use` import statement.
///
/// Handles `use`, `use function`, and `use const` declarations, including:
/// - Simple single-item imports (`use Foo\Bar;`)
/// - Grouped imports (`use Foo\{Bar, Baz};`)
/// - Multiple comma-separated imports (`use Foo, Bar;`)
/// - Optional `as` aliasing on each imported name.
///
/// Emits a `StmtKind::UseDecl` containing the complete list of `UseItem`s.
pub(super) fn parse_use_stmt(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Stmt, CompileError> {
    *pos += 1; // consume use
    if validation_only() && !crate::syntax::parser::at_file_or_namespace_level() {
        return Err(CompileError::new(
            span,
            "Import declarations are only allowed at the top level of a file or namespace",
        ));
    }

    let default_kind = if *pos < tokens.len() && tokens[*pos].0 == Token::Function {
        *pos += 1;
        UseKind::Function
    } else if *pos < tokens.len() && tokens[*pos].0 == Token::Const {
        *pos += 1;
        UseKind::Const
    } else {
        UseKind::Class
    };

    let prefix = parse_use_name(
        tokens,
        pos,
        span,
        "Expected imported name after 'use'",
        true,
    )?;

    let imports = if *pos < tokens.len() && tokens[*pos].0 == Token::LBrace {
        parse_group_use_items(tokens, pos, span, prefix, default_kind.clone())?
    } else {
        vec![parse_single_use_item_after_name(
            tokens,
            pos,
            span,
            prefix,
            default_kind.clone(),
        )?]
    };

    let mut all_imports = imports;
    while *pos < tokens.len() && tokens[*pos].0 == Token::Comma {
        *pos += 1;
        if crate::syntax::parser::runtime_fragment()
            && matches!(tokens.get(*pos).map(|(token, _)| token), Some(Token::Function | Token::Const))
        {
            return Err(CompileError::expected_semicolon(tokens[*pos].1.span));
        }
        let item_kind = if *pos < tokens.len() && tokens[*pos].0 == Token::Function {
            *pos += 1;
            UseKind::Function
        } else if *pos < tokens.len() && tokens[*pos].0 == Token::Const {
            *pos += 1;
            UseKind::Const
        } else {
            default_kind.clone()
        };
        let name = parse_use_name(
            tokens,
            pos,
            span,
            "Expected imported name after ',' in use declaration",
            false,
        )?;
        all_imports.push(parse_single_use_item_after_name(
            tokens, pos, span, name, item_kind,
        )?);
    }

    expect_semicolon(tokens, pos)?;
    for import in all_imports.iter().filter(|import| import.kind == UseKind::Function) {
        crate::syntax::parser::import_function(&import.alias, &import.name.parts);
    }
    Ok(Stmt::new(
        StmtKind::UseDecl {
            imports: all_imports,
        },
        span,
    ))
}

/// Parses an optional `as Alias` clause after a use item name.
///
/// Returns `Ok(None)` if no `as` keyword is present. Otherwise consumes `as` and
/// the following ordinary or soft-keyword name, returning an error when it is absent.
fn parse_optional_alias(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Option<String>, CompileError> {
    if *pos < tokens.len() && tokens[*pos].0 == Token::As {
        *pos += 1;
        let Some((token, metadata)) = tokens.get(*pos) else {
            return Err(CompileError::new(span, "Expected alias after 'as'"));
        };
        let alias = name_part_from_token(token, metadata)
            .ok_or_else(|| CompileError::new(span, "Expected alias after 'as'"))?;
        *pos += 1;
        return Ok(Some(alias));
    }
    Ok(None)
}

/// Builds a `UseItem` from an already-parsed name and kind.
///
/// If an explicit `as Alias` clause follows, that alias is used; otherwise the
/// last segment of `name` becomes the alias. Returns an error if the name is empty.
fn parse_single_use_item_after_name(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
    name: Name,
    kind: UseKind,
) -> Result<UseItem, CompileError> {
    let alias = parse_optional_alias(tokens, pos, span)?
        .or_else(|| name.last_segment().map(str::to_string))
        .ok_or_else(|| CompileError::new(span, "Imported name cannot be empty"))?;
    Ok(UseItem { kind, name, alias })
}

/// Parses a grouped use block `Prefix { ... }`.
///
/// Consumes the opening `{`, then parses a comma-separated list of use items relative
/// to `prefix`. Each item may override the `default_kind` with `function` or `const`.
/// Fully-qualified items inside the group are rejected. Returns the list of `UseItem`s.
fn parse_group_use_items(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
    prefix: Name,
    default_kind: UseKind,
) -> Result<Vec<UseItem>, CompileError> {
    expect_token(
        tokens,
        pos,
        &Token::LBrace,
        "Expected '{' in group use declaration",
    )?;
    let mut imports = Vec::new();
    while *pos < tokens.len() && !matches!(tokens[*pos].0, Token::RBrace | Token::Eof) {
        if !imports.is_empty() {
            expect_token(
                tokens,
                pos,
                &Token::Comma,
                "Expected ',' in group use declaration",
            )?;
            if crate::syntax::parser::runtime_fragment()
                && matches!(tokens.get(*pos).map(|(token, _)| token), Some(Token::RBrace))
            {
                break;
            }
        }

        let strict_kind = validation_only() || crate::syntax::parser::runtime_fragment();
        let kind = if *pos < tokens.len() && tokens[*pos].0 == Token::Function {
            if strict_kind && default_kind != UseKind::Class {
                return Err(CompileError::new(
                    span,
                    "Grouped function/const imports cannot repeat the import kind",
                ));
            }
            *pos += 1;
            UseKind::Function
        } else if *pos < tokens.len() && tokens[*pos].0 == Token::Const {
            if strict_kind && default_kind != UseKind::Class {
                return Err(CompileError::new(
                    span,
                    "Grouped function/const imports cannot repeat the import kind",
                ));
            }
            *pos += 1;
            UseKind::Const
        } else {
            default_kind.clone()
        };

        let suffix = parse_use_name(
            tokens,
            pos,
            span,
            "Expected imported name inside group use declaration",
            false,
        )?;
        if suffix.is_fully_qualified() {
            return Err(CompileError::new(
                span,
                "Group use items must be relative to the shared prefix",
            ));
        }
        let mut parts = prefix.parts.clone();
        parts.extend(suffix.parts);
        let name = Name::qualified(parts);
        imports.push(parse_single_use_item_after_name(
            tokens, pos, span, name, kind,
        )?);
    }
    if (validation_only() || crate::syntax::parser::runtime_fragment()) && imports.is_empty() {
        return Err(CompileError::new(span, "Group use declaration cannot be empty"));
    }
    expect_token(
        tokens,
        pos,
        &Token::RBrace,
        "Expected '}' after group use declaration",
    )?;
    Ok(imports)
}

/// Canonical import spelling for constant-like tokens the lexer eagerly tokenizes.
///
/// `use const PHP_INT_MAX;` is legal PHP, but `PHP_INT_MAX` never reaches the parser as an
/// identifier — the lexer emits a dedicated token. Accepting them here keeps such use
/// declarations parseable; aliases resolve through the normal constant import table because
/// the same names are seeded in the checker/prescan constant maps.
pub fn token_as_import_name(token: &Token, metadata: &crate::syntax::lexer::TokenMetadata) -> Option<String> {
    match token {
        Token::PhpIntMax
        | Token::PhpIntMin
        | Token::PhpFloatMax
        | Token::PhpFloatMin
        | Token::PhpFloatEpsilon
        | Token::Inf
        | Token::Nan
        | Token::MPi
        | Token::ME
        | Token::MSqrt2
        | Token::MPi2
        | Token::MPi4
        | Token::MLog2e
        | Token::MLog10e
        | Token::Stdin
        | Token::Stdout
        | Token::Stderr
        | Token::PhpEol
        | Token::PhpOs
        | Token::DirectorySeparator => token.word_spelling(metadata).map(str::to_string),
        _ => None,
    }
}

/// Parses one imported name, including lexer-tokenized predefined constants.
///
/// When `allow_group_prefix` is true, a trailing namespace separator before `{`
/// terminates the shared prefix without consuming the brace. Other callers require
/// a complete name and reject a trailing separator.
fn parse_use_name(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
    first_error: &str,
    allow_group_prefix: bool,
) -> Result<Name, CompileError> {
    // PHP's grammar refuses a relative name in an import ("unexpected namespace-relative
    // name"), so `use namespace\Foo;` and `use function namespace\f;` are syntax errors.
    if crate::syntax::parser::relative_name_starts_at(tokens, *pos) {
        return Err(CompileError::new(
            span,
            "A relative name (namespace\\...) cannot be imported with 'use'; write the fully qualified name",
        ));
    }
    let mut kind = NameKind::Unqualified;
    if *pos < tokens.len() && tokens[*pos].0 == Token::Backslash {
        kind = NameKind::FullyQualified;
        *pos += 1;
    }

    let mut parts = Vec::new();
    loop {
        // After a separator any reserved word is a segment: `use Foo\Default\Bar;` is valid PHP 8.
        let after_separator = !parts.is_empty() || kind == NameKind::FullyQualified;
        let part = tokens.get(*pos).and_then(|(token, metadata)| {
            name_part_from_token(token, metadata)
                .or_else(|| token_as_import_name(token, metadata))
                .or_else(|| {
                    after_separator
                        .then(|| {
                            crate::syntax::parser::stmt::names::qualified_name_part_from_token(
                                token, metadata,
                            )
                        })
                        .flatten()
                })
        });
        match part {
            Some(part) => {
                parts.push(part);
                *pos += 1;
            }
            _ if parts.is_empty() => {
                return Err(CompileError::new(span, first_error))
            }
            _ => {
                return Err(CompileError::new(
                    span,
                    "Expected identifier after '\\' in imported name",
                ))
            }
        }

        if *pos < tokens.len() && tokens[*pos].0 == Token::Backslash {
            if allow_group_prefix
                && *pos + 1 < tokens.len()
                && tokens[*pos + 1].0 == Token::LBrace
            {
                *pos += 1;
                break;
            }
            if kind != NameKind::FullyQualified {
                kind = NameKind::Qualified;
            }
            *pos += 1;
            continue;
        }
        break;
    }

    Ok(Name::from_parts(kind, parts))
}
