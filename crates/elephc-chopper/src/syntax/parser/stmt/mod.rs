//! Purpose:
//! Dispatches PHP statement parsing and exposes shared statement parser helpers.
//! Owns statement recovery, blocks, names, semicolons, and top-level syntax routing.
//!
//! Called from:
//! - `crate::syntax::parser::parse()` and nested block/control parsers.
//!
//! Key details:
//! - Recovery stops at PHP statement boundaries so follow-up diagnostics remain useful.

mod assign;
mod blocks;
mod declare;
mod ffi;
mod goto;
mod names;
mod namespace_use;
mod oop;
/// Parameter parsing helpers for function declarations, including typed parameters and return types.
pub mod params;
mod simple;
mod recovery;

use crate::syntax::parser::validation_only;
use crate::syntax::errors::CompileError;
use crate::syntax::lexer::{SpannedToken, Token};
use crate::syntax::parser::ast::{AttributeGroup, Expr, ExprKind, Stmt, StmtKind};
use crate::syntax::parser::control;
use crate::syntax::parser::expr::parse_expr;
use crate::syntax::span::Span;

pub use ffi::parse_extern_stmts;
pub use blocks::{parse_block, parse_body};
pub(crate) use blocks::parse_executable_block;
pub use oop::parse_anonymous_class;
pub use params::{
    looks_like_typed_param, parse_inherited_name, parse_inherited_name_at,
    parse_type_arguments_only, parse_type_expr, type_arguments_end,
};
pub(crate) use params::parameter_error_span;
pub(in crate::syntax::parser) use params::parse_type_param_list;
pub use assign::assignment_target_store_stmt;
pub(crate) use assign::{
    assignment_target_append_stmt, lower_nested_append_assignment,
    can_replay_assignment_target, is_valid_reference_source, vivify_reference_root, lower_postfix_incdec_assignment,
    lower_scoped_instance_dimension_incdec,
    update_dimension_base_is_snapshotted, update_index_needs_snapshot,
};
pub use blocks::{expect_semicolon, expect_token};
pub(in crate::syntax::parser) use simple::try_parse_value_include;
pub use names::{name_part_from_token, name_starts_at, parse_name, parse_unqualified_name};
pub(crate) use assign::{
    lower_destructuring_assignment_expression,
    parse_destructuring_pattern_unpack,
    starts_destructuring_pattern,
    try_parse_destructuring_assignment_expression_pattern,
};
pub use namespace_use::token_as_import_name;
pub use recovery::recover_to_statement_boundary;

/// Doc comments of interface, trait and enum declarations, keyed by declaration span and SHORT
/// name.
///
/// `ClassDecl` keeps its `/** ... */` block in the node; the other class-like kinds have no slot
/// for one, and giving them one touches every construction and pattern of those nodes. Without it
/// `ReflectionClass::getDocComment()` answered `false` for every interface, and Symfony's
/// `debug:autowiring` describes each service interface from exactly that comment. The short name
/// survives namespace resolution; with the span it is unique across the files one build parses.
/// A mutex rather than a thread-local: included files can be parsed on worker threads.
static CLASSLIKE_DOC_COMMENTS: std::sync::Mutex<
    Option<crate::fast_hash::FastMap<(crate::syntax::span::Span, String), String>>,
> = std::sync::Mutex::new(None);

/// Forgets every recorded doc comment; a compile calls it before its first file is parsed.
///
/// Source identities restart at every compile, so a span recorded by an earlier compile in the
/// same process could otherwise be answered for an undocumented declaration at the same place.
pub fn reset_classlike_doc_comments() {
    if let Ok(mut table) = CLASSLIKE_DOC_COMMENTS.lock() {
        *table = None;
    }
}

/// Records the doc comment written before one interface, trait or enum declaration.
fn record_classlike_doc_comment(span: crate::syntax::span::Span, name: &str, doc_comment: String) {
    let short = name.rsplit('\\').next().unwrap_or(name).to_ascii_lowercase();
    if let Ok(mut table) = CLASSLIKE_DOC_COMMENTS.lock() {
        table.get_or_insert_with(Default::default).insert((span, short), doc_comment);
    }
}

/// Returns the doc comment recorded for a declaration, given its span and (qualified) name.
pub fn classlike_doc_comment(span: crate::syntax::span::Span, name: &str) -> Option<String> {
    let short = name.rsplit('\\').next().unwrap_or(name).to_ascii_lowercase();
    CLASSLIKE_DOC_COMMENTS
        .lock()
        .ok()?
        .as_ref()?
        .get(&(span, short))
        .cloned()
}

/// Appends one parsed statement to a file or namespace statement list.
///
/// Declaration groups must be exposed before function discovery, including
/// groups produced by a declare body. Ordinary lowered groups keep their shape
/// because the checker and source-map lowering consume their boundaries.
pub fn push_parsed_stmt(stmts: &mut Vec<Stmt>, stmt: Stmt) {
    super::declaration_groups::append_root_statement(stmts, stmt);
}

/// Parses and appends one item allowed directly in a file or braced namespace.
///
/// Extern library blocks can expand to several declarations, while every ordinary statement
/// produces one item that still passes through the shared const-list expansion.
/// `allows_strict_types` is true only for a leading file-scope `declare`; braced namespace
/// bodies always pass false.
pub fn parse_file_or_namespace_scope_item(
    tokens: &[SpannedToken],
    pos: &mut usize,
    stmts: &mut Vec<Stmt>,
    allows_strict_types: bool,
) -> Result<(), CompileError> {
    if tokens.get(*pos).is_some_and(|(token, _)| token == &Token::Extern) {
        let mut extern_stmts = parse_extern_stmts(tokens, pos)?;
        stmts.append(&mut extern_stmts);
    } else {
        let stmt =
            crate::syntax::parser::declare_context::parse_top_level_stmt(tokens, pos, allows_strict_types)?;
        push_parsed_stmt(stmts, stmt);
    }
    Ok(())
}

/// Parses a single PHP statement, including optional PHP 8 attribute groups.
pub fn parse_stmt(tokens: &[SpannedToken], pos: &mut usize) -> Result<Stmt, CompileError> {
    let doc_comment = match tokens.get(*pos).map(|(token, _)| token) {
        Some(Token::DocComment(doc_comment)) => {
            *pos += 1;
            Some(doc_comment.clone())
        }
        _ => None,
    };
    // PHP attribute groups (`#[...]`) may decorate any statement-level
    // declaration. We capture them here and attach the result to the parsed
    // statement; non-declaration kinds reject non-empty attribute lists below.
    let body_start = crate::syntax::parser::ticks::take_body_start();
    let attributes = crate::syntax::parser::parse_attribute_lists(tokens, pos)?;

    // An attribute group can decorate a closure or arrow-function expression, e.g.
    // `#[A] fn() => 1;` and `#[A] function () {};`. Those are expressions, not declarations.
    if !attributes.is_empty() && starts_closure_expression(tokens, *pos) {
        let span = tokens.get(*pos).map_or(Span::dummy(), |(_, metadata)| metadata.span);
        let ticks_before = crate::syntax::parser::ticks::current();
        let expr = parse_expr(tokens, pos)?;
        expect_semicolon(tokens, pos)?;
        let stmt = Stmt::new(StmtKind::ExprStmt(expr), span);
        return Ok(crate::syntax::parser::ticks::insert(stmt, &Token::Fn, ticks_before, false, body_start));
    }

    if *pos >= tokens.len() {
        let span = tokens
            .last()
            .map(|(_, metadata)| metadata.span)
            .unwrap_or(Span::dummy());
        return Err(CompileError::new(span, "Unexpected end of input after attributes"));
    }
    let span = tokens[*pos].1.span;

    // Counts statement nesting, so a namespace declaration can tell it is not at the top level.
    let _nesting = crate::syntax::parser::enter_statement();
    let first = tokens[*pos].0.clone();
    let ticks_before = crate::syntax::parser::ticks::current();
    if body_start && matches!(first, Token::LBrace | Token::Declare) {
        crate::syntax::parser::ticks::reopen_body_start();
    }
    let mut stmt = attach_attributes_to_stmt(parse_stmt_dispatch(tokens, pos, span)?, attributes, span)?;
    match &mut stmt.kind {
        StmtKind::ClassDecl { doc_comment: slot, .. } => *slot = doc_comment,
        StmtKind::InterfaceDecl { name, .. }
        | StmtKind::TraitDecl { name, .. }
        | StmtKind::EnumDecl { name, .. } => {
            if let Some(doc_comment) = doc_comment {
                record_classlike_doc_comment(stmt.span, name, doc_comment);
            }
        }
        _ => {}
    }
    let file_level = crate::syntax::parser::at_file_or_namespace_level();
    Ok(crate::syntax::parser::ticks::insert(stmt, &first, ticks_before, file_level, body_start))
}

/// Returns whether the token at `pos` begins an anonymous function or arrow-function expression.
fn starts_closure_expression(tokens: &[SpannedToken], pos: usize) -> bool {
    match tokens.get(pos).map(|(token, _)| token) {
        Some(Token::Fn) => true,
        Some(Token::Function) => function_token_starts_closure(tokens, pos),
        Some(Token::Static) => match tokens.get(pos + 1).map(|(token, _)| token) {
            Some(Token::Fn) => true,
            Some(Token::Function) => function_token_starts_closure(tokens, pos + 1),
            _ => false,
        },
        _ => false,
    }
}

/// Returns whether a `function` token is followed by a parameter list (an anonymous closure)
/// rather than by a declaration name.
fn function_token_starts_closure(tokens: &[SpannedToken], pos: usize) -> bool {
    matches!(tokens.get(pos + 1).map(|(token, _)| token), Some(Token::LParen))
        || matches!(
            (
                tokens.get(pos + 1).map(|(token, _)| token),
                tokens.get(pos + 2).map(|(token, _)| token),
            ),
            (Some(Token::Ampersand), Some(Token::LParen))
        )
}

/// Attaches parsed attribute groups to a statement, validating that the statement kind supports attributes.
///
/// Returns an error if attributes are attached to a statement type that does not support them
/// (e.g., expressions, control flow). Callable only after `stmt_kind_supports_attributes` confirms eligibility.
fn attach_attributes_to_stmt(
    mut stmt: Stmt,
    attributes: Vec<AttributeGroup>,
    span: Span,
) -> Result<Stmt, CompileError> {
    if attributes.is_empty() {
        return Ok(stmt);
    }
    // A grouped `const` declaration has one AST node per name. Each constant gets the
    // attributes written before `const`.
    if let StmtKind::Synthetic(constants) = &mut stmt.kind {
        if !constants.is_empty()
            && constants
                .iter()
                .all(|constant| matches!(constant.kind, StmtKind::ConstDecl { .. }))
        {
            for constant in constants {
                constant.attributes = attributes.clone();
            }
            return Ok(stmt);
        }
    }
    if stmt_kind_supports_attributes(&stmt.kind) {
        stmt.attributes = attributes;
        Ok(stmt)
    } else {
        Err(CompileError::new(
            span,
            "Attributes are only allowed before declarations \
             (class, interface, trait, enum, function, const)",
        ))
    }
}

/// Returns true if the given statement kind supports PHP 8 attribute groups.
///
/// Only class-like declarations (class, interface, trait, enum, function, packed class)
/// accept attribute groups per PHP syntax rules.
fn stmt_kind_supports_attributes(kind: &StmtKind) -> bool {
    matches!(
        kind,
        StmtKind::ClassDecl { .. }
            | StmtKind::InterfaceDecl { .. }
            | StmtKind::TraitDecl { .. }
            | StmtKind::EnumDecl { .. }
            | StmtKind::FunctionDecl { .. }
            | StmtKind::PackedClassDecl { .. }
            // php 8.5 accepts attributes on global constants (`#[\Deprecated] const X = 1;`,
            // symfony/polyfill-uuid's `bootstrap85.php`). They are kept on the statement; the
            // deprecation such an attribute raises on read is not modelled yet.
            | StmtKind::ConstDecl { .. }
    )
}

/// Dispatches to the appropriate statement parser based on the current token.
///
/// This is the top-level statement parser entry point. It handles all PHP statement types
/// including declarations, expressions, control flow, includes, and assignments.
/// Recovery errors within this function stop at PHP statement boundaries to preserve follow-up diagnostics.
fn parse_stmt_dispatch(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Stmt, CompileError> {
    if crate::syntax::parser::runtime_fragment() {
        if let Some(statement) = assign::try_parse_runtime_write(tokens, pos, span)? {
            return Ok(statement);
        }
    }
    if let Some(label) = goto::goto_label(tokens, *pos) {
        return Ok(goto::parse_goto_label(label, pos, span));
    }
    if validation_only() && matches!(&tokens[*pos].0, Token::Extern | Token::Packed) {
        return Err(CompileError::new(
            span,
            "elephc extension declaration is not valid PHP",
        ));
    }
    match &tokens[*pos].0 {
        Token::Semicolon => {
            *pos += 1;
            Ok(Stmt::new(StmtKind::Synthetic(Vec::new()), span))
        }
        // A bare `{ ... }` block. PHP gives it no scope of its own, so its statements simply run
        // in place.
        Token::LBrace => {
            // Runtime bodies consume their own delimiters. A standalone block
            // is outside the grammar accepted by Magician's eval entry point.
            if crate::syntax::parser::runtime_fragment() {
                return Err(CompileError::new(span, "Unexpected standalone block"));
            }
            let stmts = parse_block(tokens, pos)?;
            Ok(Stmt::new(StmtKind::Synthetic(stmts), span))
        }
        Token::Echo => simple::parse_echo(tokens, pos, span),
        Token::Print => simple::parse_expr_stmt(tokens, pos, span),
        // `clone $o;` and PHP 8.5's `clone($o, $overrides);` are ordinary expression statements
        // whose result is discarded. Without an arm here the leading keyword reached the
        // catch-all below and a standalone clone was a parse error rather than a no-op copy.
        Token::Clone => simple::parse_expr_stmt(tokens, pos, span),
        // `!isset($x['port']) || throw new E(...);` -- a guard whose only effect is the `throw`
        // on the right of a short-circuit operator. The leading unary operator is an ordinary
        // expression start, exactly like the parenthesized spelling already accepted.
        Token::Bang | Token::Tilde | Token::Minus | Token::Plus => {
            simple::parse_expr_stmt(tokens, pos, span)
        }
        Token::At => simple::parse_error_suppressed_stmt(tokens, pos, span),
        Token::Variable(_) => assign::parse_variable_stmt(tokens, pos, span),
        Token::This => simple::parse_this_stmt(tokens, pos, span),
        Token::PlusPlus | Token::MinusMinus => assign::parse_incdec_stmt(tokens, pos, span),
        Token::Class => oop::parse_class_decl(tokens, pos, span, false, false, false),
        Token::Enum
            if crate::syntax::parser::runtime_fragment() || tokens.get(*pos + 1).is_some_and(|(token, metadata)| {
                name_part_from_token(token, metadata).is_some()
            }) =>
        {
            oop::parse_enum_decl(tokens, pos, span)
        }
        Token::ReadOnly => oop::parse_readonly_decl(tokens, pos, span),
        Token::Packed => oop::parse_packed_decl(tokens, pos, span),
        Token::Interface => oop::parse_interface_decl(tokens, pos, span),
        Token::Trait => oop::parse_trait_decl(tokens, pos, span),
        Token::Abstract => oop::parse_abstract_decl(tokens, pos, span),
        Token::Final => oop::parse_final_decl(tokens, pos, span),
        // A `function` with no NAME is a closure EXPRESSION, not a declaration, and PHP
        // accepts one as an expression statement (the value is simply discarded). Routing it
        // to the declaration parser reported "Expected function name" for valid PHP —
        // reachable both as a bare statement and, since #476, as a `for` clause member.
        // `function &() {}` is the by-reference closure spelling; `function &f()` is still a
        // named declaration, so the `&` is only skipped when a `(` follows it.
        Token::Function
            if matches!(
                tokens.get(*pos + 1).map(|(token, _)| token),
                Some(Token::LParen)
            ) || matches!(
                (
                    tokens.get(*pos + 1).map(|(token, _)| token),
                    tokens.get(*pos + 2).map(|(token, _)| token),
                ),
                (Some(Token::Ampersand), Some(Token::LParen))
            ) =>
        {
            simple::parse_expr_stmt(tokens, pos, span)
        }
        Token::Function => params::parse_function_decl(tokens, pos, span),
        // `fn (…) => …` is always an arrow-function expression; it has no declaration form.
        Token::Fn => simple::parse_expr_stmt(tokens, pos, span),
        // `namespace\helper();` is a relative name leading an expression statement (#825).
        Token::Namespace if crate::syntax::parser::relative_name_starts_at(tokens, *pos) => {
            parse_expression_led_stmt(tokens, pos, span)
        }
        Token::Namespace => namespace_use::parse_namespace_stmt(tokens, pos, span),
        Token::Use => namespace_use::parse_use_stmt(tokens, pos, span),
        Token::Declare => declare::parse_declare(tokens, pos, span),
        Token::Return => simple::parse_return(tokens, pos, span),
        Token::Throw => simple::parse_throw(tokens, pos, span),
        Token::Yield => {
            let expr = parse_expr(tokens, pos)?;
            expect_semicolon(tokens, pos)?;
            Ok(Stmt::new(StmtKind::ExprStmt(expr), span))
        }
        Token::Include => simple::parse_include(tokens, pos, span, false, false),
        Token::IncludeOnce => simple::parse_include(tokens, pos, span, true, false),
        Token::Require => simple::parse_include(tokens, pos, span, false, true),
        Token::RequireOnce => simple::parse_include(tokens, pos, span, true, true),
        Token::Const => simple::parse_const_decl(tokens, pos, span),
        Token::Global => assign::parse_global(tokens, pos, span),
        Token::EndIf
        | Token::EndWhile
        | Token::EndFor
        | Token::EndForeach
        | Token::EndSwitch
        | Token::EndDeclare => {
            let keyword = tokens[*pos]
                .0
                .canonical_word_spelling()
                .unwrap_or("end-block keyword");
            *pos += 1;
            Err(crate::syntax::parser::alt_syntax::unopened_terminator_error(
                keyword, span,
            ))
        }
        Token::Goto => goto::parse_goto(tokens, pos, span),
        Token::Static => {
            if *pos + 1 < tokens.len() && tokens[*pos + 1].0 == Token::DoubleColon {
                if let Some(stmt) =
                    assign::try_parse_scoped_property_assignment(tokens, pos, span)?
                {
                    return Ok(stmt);
                }
                if let Some(stmt) = assign::try_parse_scoped_postfix_incdec(tokens, pos, span)? {
                    return Ok(stmt);
                }
                let expr = parse_expr(tokens, pos)?;
                expect_semicolon(tokens, pos)?;
                Ok(Stmt::new(StmtKind::ExprStmt(expr), span))
            } else if matches!(
                tokens.get(*pos + 1).map(|(token, _)| token),
                Some(Token::Function | Token::Fn)
            ) {
                let expr = parse_expr(tokens, pos)?;
                expect_semicolon(tokens, pos)?;
                Ok(Stmt::new(StmtKind::ExprStmt(expr), span))
            } else {
                assign::parse_static_var(tokens, pos, span)
            }
        }
        Token::LBracket if starts_bracket_destructuring_assignment(tokens, *pos) => {
            assign::parse_list_unpack(tokens, pos, span)
        }
        // PHP allows the `exit`/`die` language constructs without a call parenthesis:
        // `exit;` terminates with status 0 exactly like `exit();`.
        Token::Identifier(name)
            if matches!(name.to_ascii_lowercase().as_str(), "exit" | "die")
                && matches!(
                    tokens.get(*pos + 1).map(|(token, _)| token),
                    Some(Token::Semicolon)
                ) =>
        {
            let name = name.clone();
            *pos += 1;
            expect_semicolon(tokens, pos)?;
            let call = crate::syntax::parser::ast::Expr::new(
                ExprKind::FunctionCall {
                    name: crate::syntax::names::Name::unqualified(name),
                    args: Vec::new(),
                },
                span,
            );
            Ok(Stmt::new(StmtKind::ExprStmt(call), span))
        }
        // `unset(...)` is a statement-only construct; expression positions reject it while
        // this arm accepts the standalone statement form PHP's grammar allows.
        Token::Identifier(name)
            if (validation_only() || crate::syntax::parser::runtime_fragment()) && name.eq_ignore_ascii_case("unset")
                && matches!(tokens.get(*pos + 1).map(|(token, _)| token), Some(Token::LParen)) =>
        {
            *pos += 1; // consume `unset`
            *pos += 1; // consume '('
            let call = crate::syntax::parser::expr::parse_statement_unset_call(tokens, pos, span)?;
            expect_semicolon(tokens, pos)?;
            Ok(Stmt::new(StmtKind::ExprStmt(call), span))
        }
        Token::Identifier(_)
        | Token::Enum
        | Token::StringLiteral(_)
        | Token::IntLiteral(_)
        | Token::FloatLiteral(_)
        | Token::True
        | Token::False
        | Token::Null
        | Token::Inf
        | Token::Nan
        | Token::PhpIntMax
        | Token::PhpIntMin
        | Token::PhpFloatMax
        | Token::PhpFloatMin
        | Token::PhpFloatEpsilon
        | Token::MPi
        | Token::ME
        | Token::MSqrt2
        | Token::MPi2
        | Token::MPi4
        | Token::MLog2e
        | Token::MLog10e
        | Token::Self_
        | Token::Parent
        | Token::Backslash
        | Token::Question
        | Token::New
        | Token::LParen
        | Token::LBracket
        | Token::Match
        | Token::Stdin
        | Token::Stdout
        | Token::Stderr
        | Token::PhpEol
        | Token::PhpOs
        | Token::DirectorySeparator
        | Token::DunderDir
        | Token::DunderFile
        | Token::DunderLine
        | Token::DunderFunction
        | Token::DunderClass
        | Token::DunderMethod
        | Token::DunderNamespace
        | Token::DunderTrait => parse_expression_led_stmt(tokens, pos, span),
        // Control flow — delegated to control.rs
        Token::Switch => control::parse_switch(tokens, pos, span),
        Token::If => control::parse_if(tokens, pos, span),
        Token::IfDef => control::parse_ifdef(tokens, pos, span),
        Token::Try => control::parse_try(tokens, pos, span),
        Token::While => control::parse_while(tokens, pos, span),
        Token::Do => control::parse_do_while(tokens, pos, span),
        Token::For => control::parse_for(tokens, pos, span),
        Token::Foreach => control::parse_foreach(tokens, pos, span),
        Token::Break => {
            *pos += 1;
            let levels = parse_loop_exit_level("break", tokens, pos)?;
            expect_semicolon(tokens, pos)?;
            Ok(Stmt::new(StmtKind::Break(levels), span))
        }
        Token::Continue => {
            *pos += 1;
            let levels = parse_loop_exit_level("continue", tokens, pos)?;
            expect_semicolon(tokens, pos)?;
            Ok(Stmt::new(StmtKind::Continue(levels), span))
        }
        // Inline HTML between a close tag and the next open tag is PHP output: an Echo of
        // the raw text. The empty marker emitted for the close tag itself echoes nothing.
        Token::InlineHtml(text) => {
            *pos += 1;
            Ok(Stmt::new(
                StmtKind::Echo(Expr::new(ExprKind::StringLiteral(text.clone()), span)),
                span,
            ))
        }
        // A re-entry `<?php`/`<?=` after a close tag is a no-op in code mode: it produces no
        // statement, exactly like a lone `;`. Returning an empty synthetic — rather than
        // recursing into the next token — is what lets the enclosing loop see the following
        // token: a block's own `}` ends the block, and `foreach … { ?> <html> <?php } ?>` is
        // valid PHP. (A `<?php` reached WITHOUT an intervening close tag is not PHP — the
        // lexer only emits these tokens across the close/re-open boundary.)
        Token::OpenTag => {
            *pos += 1;
            Ok(Stmt::new(StmtKind::Synthetic(Vec::new()), span))
        }
        Token::Dollar => {
            crate::syntax::parser::variable_variables::parse_assignment_statement(tokens, pos, span)
        }
        other => Err(CompileError::new(
            span,
            &format!("Unexpected token at statement position: {}", other.variant_name()),
        )),
    }
}

/// Parses a statement that starts with a name or an expression rather than a keyword:
/// `list(...) = ...`, a typed local, a static property assignment or increment, a postfix
/// assignment, or an expression statement ending in `;`.
#[allow(unreachable_code)]
fn parse_expression_led_stmt(
    tokens: &[SpannedToken],
    pos: &mut usize,
    span: Span,
) -> Result<Stmt, CompileError> {
    if matches!(&tokens[*pos].0, Token::Identifier(name) if name.eq_ignore_ascii_case("list"))
        && matches!(tokens.get(*pos + 1).map(|(token, _)| token), Some(Token::LParen))
    {
        return assign::parse_list_construct_unpack(tokens, pos, span);
    }
    if assign::looks_like_typed_assign(tokens, *pos) {
        return assign::parse_typed_assign(tokens, pos, span);
    }
    if statement_lhs_contains_double_colon(tokens, *pos) {
        if let Some(stmt) = assign::try_parse_scoped_property_assignment(tokens, pos, span)? {
            return Ok(stmt);
        }
        if let Some(stmt) = assign::try_parse_scoped_postfix_incdec(tokens, pos, span)? {
            return Ok(stmt);
        }
    }
    if validation_only() {
        let expr = parse_expr(tokens, pos)?;
        expect_semicolon(tokens, pos)?;
        return Ok(Stmt::new(StmtKind::ExprStmt(expr), span));
    }
    if let Some(stmt) = assign::try_parse_postfix_assignment(tokens, pos, span)? {
        return Ok(stmt);
    }
    if let Some(stmt) = assign::try_parse_computed_property_element_postfix_incdec(tokens, pos, span)? {
        return Ok(stmt);
    }
    let expr = parse_expr(tokens, pos)?;
    expect_semicolon(tokens, pos)?;
    Ok(Stmt::new(StmtKind::ExprStmt(expr), span))
}

/// Distinguishes bracket destructuring from array expressions by the matching closing bracket.
fn starts_bracket_destructuring_assignment(tokens: &[SpannedToken], start: usize) -> bool {
    let mut depth = 0usize;
    for (index, (token, _)) in tokens.iter().enumerate().skip(start) {
        match token {
            Token::LBracket => depth += 1,
            Token::RBracket => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return matches!(tokens.get(index + 1).map(|entry| &entry.0), Some(Token::Assign));
                }
            }
            _ => {}
        }
    }
    false
}

/// Parses the exit level for `break` or `continue` statements.
///
/// Accepts an optional positive integer literal to specify the number of loop levels to exit.
/// Returns 1 if no level is specified. Fails if the expression is not a positive integer literal
/// or exceeds `usize` range.
#[allow(unreachable_code)]
fn parse_loop_exit_level(
    keyword: &str,
    tokens: &[SpannedToken],
    pos: &mut usize,
) -> Result<usize, CompileError> {
    if tokens[*pos].0 == Token::Semicolon {
        return Ok(1);
    }

    let expr = parse_expr(tokens, pos)?;
    if validation_only() {
        return Ok(1);
    }
    match expr.kind {
        ExprKind::IntLiteral(level) if level > 0 => usize::try_from(level).map_err(|_| {
            CompileError::new(
                expr.span,
                &format!("{} operator accepts only positive integers", keyword),
            )
        }),
        ExprKind::IntLiteral(_) => Err(CompileError::new(
            expr.span,
            &format!("{} operator accepts only positive integers", keyword),
        )),
        _ => Err(CompileError::new(
            expr.span,
            &format!("{} operator requires an integer literal level", keyword),
        )),
    }
}

/// Scans tokens from `start` forward to detect whether a `::` appears outside of parentheses or brackets.
///
/// Used to disambiguate scoped property accesses (e.g., `Foo::$bar`) from comparison operators
/// in expression statements. Stops scanning when it encounters an assignment operator at depth 0,
/// returning false in that case.
fn statement_lhs_contains_double_colon(tokens: &[SpannedToken], start: usize) -> bool {
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;
    for (token, _) in tokens.iter().skip(start) {
        match token {
            Token::LParen => paren_depth += 1,
            Token::RParen => paren_depth = paren_depth.saturating_sub(1),
            Token::LBracket => bracket_depth += 1,
            Token::RBracket => bracket_depth = bracket_depth.saturating_sub(1),
            Token::DoubleColon if paren_depth == 0 && bracket_depth == 0 => return true,
            Token::Assign
            | Token::PlusAssign
            | Token::MinusAssign
            | Token::StarAssign
            | Token::StarStarAssign
            | Token::SlashAssign
            | Token::DotAssign
            | Token::PercentAssign
            | Token::AmpAssign
            | Token::PipeAssign
            | Token::CaretAssign
            | Token::LessLessAssign
            | Token::GreaterGreaterAssign
            | Token::QuestionQuestionAssign
            | Token::Semicolon
                if paren_depth == 0 && bracket_depth == 0 =>
            {
                return false;
            }
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod classlike_doc_comment_tests {
    //! Purpose:
    //! Unit tests for the process-global interface/trait/enum doc comment table.

    use super::*;

    /// A compile starts from an empty table: a doc comment recorded by an earlier compile in the
    /// same process is not answered for a declaration at the same span.
    #[test]
    fn reset_forgets_the_doc_comments_of_an_earlier_compile() {
        let source = "<?php\n/** documented */\ninterface RecordedByTheResetTest {}\n";
        let tokens = crate::syntax::lexer::tokenize(source).expect("source must lex");
        let program = crate::syntax::parser::parse(&tokens).expect("source must parse");
        let span = program
            .iter()
            .find_map(|stmt| match &stmt.kind {
                StmtKind::InterfaceDecl { .. } => Some(stmt.span),
                _ => None,
            })
            .expect("the interface must be parsed");
        assert_eq!(
            classlike_doc_comment(span, "RecordedByTheResetTest").as_deref(),
            Some("/** documented */")
        );

        reset_classlike_doc_comments();

        assert_eq!(classlike_doc_comment(span, "RecordedByTheResetTest"), None);
    }
}
