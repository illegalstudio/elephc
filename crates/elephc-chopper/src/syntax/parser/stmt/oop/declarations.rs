//! Purpose:
//! Parses class-like declaration headers and compiler-specific packed declarations.
//! Handles class, enum, packed, abstract, readonly, and final declaration prefixes.
//!
//! Called from:
//! - `crate::syntax::parser::stmt::parse_stmt()`.
//!
//! Key details:
//! - Declaration headers keep unresolved names until resolver and name resolver apply include and namespace context.

use crate::syntax::parser::validation_only;
use crate::syntax::errors::CompileError;
use crate::syntax::lexer::{SpannedToken, Token};
use crate::syntax::names::Name;
use crate::syntax::parser::ast::{Expr, ExprKind, PackedField, Stmt, StmtKind, TypeExpr};
use crate::syntax::parser::expr::parse_args;
use crate::syntax::parser::{next_anonymous_class_name, register_anonymous_class};
use crate::syntax::span::Span;

use super::super::params::{
    parse_inherited_name, parse_name_list, parse_type_expr, parse_type_param_list,
};
use crate::syntax::parser::ast::GenericDecl;
use super::super::{expect_semicolon, expect_token, parse_unqualified_name};
use super::body::parse_class_like_body;

/// Parses a class declaration: `class Name extends Parent { implements Ifaces { body } }`.
/// Consumes `class`, expects a name, optional `extends`/implements clauses, and a `{ ... }` body.
/// The is_abstract, is_final, and is_readonly_class flags are passed through to the StmtKind::ClassDecl.
pub(in crate::syntax::parser::stmt) fn parse_class_decl(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
    is_abstract: bool,
    is_final: bool,
    is_readonly_class: bool,
) -> Result<Stmt, CompileError> {
    let class_start = tokens[*pos].1.span;
    *pos += 1; // consume 'class'

    let name = parse_unqualified_name(
        tokens,
        pos,
        span,
        "Expected class name after 'class'",
    )?;

    let _type_scope = crate::syntax::parser::runtime_templates::TypeScope::enter();
    let type_params = parse_type_param_list(tokens, pos, span)?;

    let (extends, extends_args) = if *pos < tokens.len() && tokens[*pos].0 == Token::Extends {
        *pos += 1;
        let (parent, args) = parse_inherited_name(
            tokens,
            pos,
            span,
            "Expected parent class name after 'extends'",
        )?;
        (Some(parent), args)
    } else {
        (None, Vec::new())
    };

    let (implements, interface_args) = if *pos < tokens.len()
        && tokens[*pos].0 == Token::Implements
    {
        *pos += 1;
        parse_name_list(
            tokens,
            pos,
            span,
            "Expected interface name after 'implements'",
        )?
    } else {
        (Vec::new(), Vec::new())
    };

    let generics = GenericDecl::new(type_params, extends_args, interface_args);

    expect_token(tokens, pos, &Token::LBrace, "Expected '{' after class name")?;

    let (trait_uses, properties, methods, constants, _cases) =
        parse_class_like_body(tokens, pos, "class", is_abstract)?;

    expect_token(tokens, pos, &Token::RBrace, "Expected '}' at end of class")?;
    let span = if crate::syntax::parser::runtime_fragment() {
        Span::with_end_from(class_start, tokens[*pos - 1].1.span)
    } else {
        span
    };

    // php's `ReflectionClass::getEndLine()` is the line the closing brace sits on, and the
    // declaration span carried only the `class` keyword's line in both slots, so every compiled
    // class reported a one-line body. The brace was just consumed, so its span is the one behind
    // the cursor.
    let span = close_brace_span(tokens, *pos, span);

    Ok(Stmt::new(
        StmtKind::ClassDecl {
            name,
            generics,
            doc_comment: None,
            extends,
            implements,
            is_abstract,
            is_final,
            is_readonly_class,
            trait_uses,
            properties,
            methods,
            constants,
        },
        span,
    ))
}

/// Widens a declaration span to end at the closing brace the parser has just consumed.
pub(super) fn close_brace_span(tokens: &[SpannedToken], pos: usize, span: Span) -> Span {
    let Some(close) = pos.checked_sub(1).and_then(|index| tokens.get(index)) else {
        return span;
    };
    Span {
        line: span.line,
        col: span.col,
        end_line: close.1.span.end_line.max(span.line),
        end_col: close.1.span.end_col,
    }
}

/// Parses an anonymous class expression `new class [(args)] [extends P] [implements I...] { body }`.
///
/// The class body is hoisted to the top level as a uniquely-named synthetic `ClassDecl` (via
/// `register_anonymous_class`) and the expression evaluates to `new <synthetic name>(args)`.
/// Assumes the `class` keyword is at `*pos` (already past `new`). `is_readonly` carries a leading
/// `readonly` modifier (`new readonly class {}`). PHP anonymous classes do not capture the
/// enclosing scope, so no captures are recorded.
pub fn parse_anonymous_class(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
    is_readonly: bool,
) -> Result<Expr, CompileError> {
    let class_start = tokens[*pos].1.span;
    *pos += 1; // consume 'class'

    // PHP places the constructor arguments before any `extends`/`implements` clause.
    let args = if *pos < tokens.len() && tokens[*pos].0 == Token::LParen {
        *pos += 1;
        parse_args(tokens, pos, span)?
    } else {
        Vec::new()
    };

    let (extends, extends_args) = if *pos < tokens.len() && tokens[*pos].0 == Token::Extends {
        *pos += 1;
        let (parent, args) = parse_inherited_name(
            tokens,
            pos,
            span,
            "Expected parent class name after 'extends'",
        )?;
        (Some(parent), args)
    } else {
        (None, Vec::new())
    };

    let (implements, interface_args) = if *pos < tokens.len()
        && tokens[*pos].0 == Token::Implements
    {
        *pos += 1;
        parse_name_list(
            tokens,
            pos,
            span,
            "Expected interface name after 'implements'",
        )?
    } else {
        (Vec::new(), Vec::new())
    };

    // An anonymous class cannot DECLARE type parameters — there is no name to instantiate under
    // — but it can implement someone else's template at a concrete type.
    let generics = GenericDecl::new(Vec::new(), extends_args, interface_args);

    expect_token(
        tokens,
        pos,
        &Token::LBrace,
        "Expected '{' to open anonymous class body",
    )?;
    let (trait_uses, properties, methods, constants, _cases) =
        parse_class_like_body(tokens, pos, "class", false)?;
    expect_token(
        tokens,
        pos,
        &Token::RBrace,
        "Expected '}' to close anonymous class body",
    )?;

    let name = next_anonymous_class_name();
    let declaration_span = if crate::syntax::parser::runtime_fragment() {
        Span::with_end_from(class_start, tokens[*pos - 1].1.span)
    } else {
        span
    };
    register_anonymous_class(Stmt::new(
        StmtKind::ClassDecl {
            name: name.clone(),
            generics,
            doc_comment: None,
            extends,
            implements,
            is_abstract: false,
            is_final: false,
            is_readonly_class: is_readonly,
            trait_uses,
            properties,
            methods,
            constants,
        },
        declaration_span,
    ));

    Ok(Expr::new(
        ExprKind::NewObject {
            class_name: Name::unqualified(&name),
            args,
        },
        span,
    ))
}

/// Parses a backed enum declaration with optional type expression and case list.
/// Consumes `enum`, expects a name, optional `: backing_type`, and `{ case; ... }` body.
/// Enum cases may carry attributes, have optional values, and end with semicolons.
pub(in crate::syntax::parser::stmt) fn parse_enum_decl(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Stmt, CompileError> {
    *pos += 1; // consume 'enum'

    let name = parse_unqualified_name(tokens, pos, span, "Expected enum name after 'enum'")?;

    let backing_type = if *pos < tokens.len() && tokens[*pos].0 == Token::Colon {
        *pos += 1;
        Some(parse_type_expr(tokens, pos, span)?)
    } else {
        None
    };

    let mut enum_interface_args: Vec<Vec<TypeExpr>> = Vec::new();
    let implements = if *pos < tokens.len() && tokens[*pos].0 == Token::Implements {
        *pos += 1;
        let (names, type_args) = parse_name_list(
            tokens,
            pos,
            span,
            "Expected interface name after 'implements'",
        )?;
        // Aligned index by index with `names`, the way `parse_name_list` returns them, so
        // `implements Labelled<string>, Countable` keeps the arguments on the interface they
        // were written on.
        enum_interface_args = type_args;
        names
    } else {
        Vec::new()
    };
    // An enum declares no type parameters of its own and extends nothing, so the only generic
    // half it can have is the arguments written on what it implements.
    let generics = GenericDecl::new(Vec::new(), Vec::new(), enum_interface_args);

    expect_token(tokens, pos, &Token::LBrace, "Expected '{' after enum name")?;
    // Enum bodies share the class member grammar (methods, constants) plus `case` declarations.
    let (trait_uses, properties, methods, constants, cases) =
        parse_class_like_body(tokens, pos, "enum", false)?;
    expect_token(tokens, pos, &Token::RBrace, "Expected '}' at end of enum")?;

    if !validation_only() && !properties.is_empty() {
        return Err(CompileError::runtime_unsupported(span, "Enums cannot declare properties"));
    }
    let span = if crate::syntax::parser::runtime_fragment() {
        Span::with_end_from(span, tokens[*pos - 1].1.span)
    } else {
        span
    };

    Ok(Stmt::new(
        StmtKind::EnumDecl {
            name,
            generics,
            backing_type,
            cases,
            implements,
            trait_uses,
            methods,
            constants,
        },
        span,
    ))
}

/// Parses a packed class declaration: packed class Name { fields... }
/// Consumes `packed`, then `class`, expects a name and `{ type $field; ... }` body.
/// Only public visibility is allowed; fields cannot have default values.
pub(in crate::syntax::parser::stmt) fn parse_packed_decl(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Stmt, CompileError> {
    *pos += 1; // consume 'packed'
    expect_token(
        tokens,
        pos,
        &Token::Class,
        "Expected 'class' after 'packed'",
    )?;

    let name = parse_unqualified_name(
        tokens,
        pos,
        span,
        "Expected class name after 'packed class'",
    )?;

    expect_token(
        tokens,
        pos,
        &Token::LBrace,
        "Expected '{' after packed class name",
    )?;
    let mut fields = Vec::new();
    while *pos < tokens.len() && !matches!(tokens[*pos].0, Token::RBrace | Token::Eof) {
        let field_span = tokens[*pos].1.span;
        match tokens.get(*pos).map(|(t, _)| t) {
            Some(Token::Public) => *pos += 1,
            Some(
                Token::Protected
                | Token::Private
                | Token::Static
                | Token::ReadOnly
                | Token::Abstract
                | Token::Final,
            ) => {
                return Err(CompileError::new(
                    field_span,
                    "Packed class fields may only use public visibility",
                ))
            }
            _ => {}
        }

        let type_expr = parse_type_expr(tokens, pos, field_span)?;
        let field_name = match tokens.get(*pos).map(|(t, _)| t) {
            Some(Token::Variable(name)) => {
                let name = name.clone();
                *pos += 1;
                name
            }
            _ => {
                return Err(CompileError::new(
                    field_span,
                    "Expected $field after packed field type",
                ))
            }
        };
        if *pos < tokens.len() && tokens[*pos].0 == Token::Assign {
            return Err(CompileError::new(
                field_span,
                "Packed class fields cannot have default values",
            ));
        }
        expect_semicolon(tokens, pos)?;
        fields.push(PackedField {
            name: field_name,
            type_expr,
            span: field_span,
        });
    }

    expect_token(
        tokens,
        pos,
        &Token::RBrace,
        "Expected '}' at end of packed class",
    )?;
    Ok(Stmt::new(StmtKind::PackedClassDecl { name, fields }, span))
}

/// Parses an abstract class declaration: abstract class Name { ... }
/// Consumes `abstract`, then delegates to parse_modified_class_decl to consume remaining modifiers and `class`.
pub(in crate::syntax::parser::stmt) fn parse_abstract_decl(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Stmt, CompileError> {
    parse_modified_class_decl(tokens, pos, span)
}

/// Parses a readonly class declaration: readonly class Name { ... }
/// Consumes `readonly`, then delegates to parse_modified_class_decl to consume remaining modifiers and `class`.
pub(in crate::syntax::parser::stmt) fn parse_readonly_decl(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Stmt, CompileError> {
    parse_modified_class_decl(tokens, pos, span)
}

/// Parses a final class declaration: final class Name { ... }
/// Consumes `final`, then delegates to parse_modified_class_decl to consume remaining modifiers and `class`.
pub(in crate::syntax::parser::stmt) fn parse_final_decl(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Stmt, CompileError> {
    parse_modified_class_decl(tokens, pos, span)
}

/// Consumes class modifier keywords (abstract, final, readonly) and then the `class` keyword,
/// routing to parse_class_decl with the accumulated flags. Fails if abstract and final both appear.
fn parse_modified_class_decl(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Stmt, CompileError> {
    let mut is_abstract = false;
    let mut is_final = false;
    let mut is_readonly_class = false;

    while *pos < tokens.len() {
        match tokens[*pos].0 {
            Token::Abstract => {
                if is_abstract {
                    return Err(CompileError::new(span, "Duplicate class modifier: abstract"));
                }
                is_abstract = true;
                *pos += 1;
            }
            Token::Final => {
                if is_final {
                    return Err(CompileError::new(span, "Duplicate class modifier: final"));
                }
                is_final = true;
                *pos += 1;
            }
            Token::ReadOnly => {
                if is_readonly_class {
                    return Err(CompileError::new(span, "Duplicate class modifier: readonly"));
                }
                is_readonly_class = true;
                *pos += 1;
            }
            Token::Class => {
                if is_abstract && is_final {
                    return Err(CompileError::new(
                        span,
                        "Cannot use the final modifier on an abstract class",
                    ));
                }
                return parse_class_decl(tokens, pos, span, is_abstract, is_final, is_readonly_class);
            }
            _ => {
                return Err(CompileError::new(
                    span,
                    "Expected 'class' after class modifier at statement position",
                ))
            }
        }
    }

    Err(CompileError::new(
        span,
        "Expected 'class' after class modifier at statement position",
    ))
}
