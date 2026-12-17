//! Purpose:
//! Provides the public parser entry points from spanned tokens to an AST program.
//! Coordinates statement parsing and optional recovery for collecting multiple syntax errors.
//!
//! Called from:
//! - `crate::pipeline::compile()` and `crate::resolver::files::parse_file()`.
//!
//! Key details:
//! - Parser output preserves spans and PHP syntax shape for later passes to rewrite safely.

/// PHP alternative control-structure syntax (`:` … `endif;`) body parsing helpers.
mod alt_syntax;
/// Defines AST node types representing the PHP syntax tree produced by the parser.
pub mod ast;
mod attributes;
/// Control flow statements: `if`, `while`, `for`, `foreach`, `switch`, `try`, `goto`, and `label` parsing.
mod control;
pub mod expr;
/// Maps tokens that may legally appear as bareword names (identifiers and semi-reserved keywords).
mod keyword_name;
mod declare_context;
pub mod declaration_groups;
/// Resolves relative `namespace\name` references against the namespace being parsed.
mod relative_names;
mod runtime_templates;
pub mod ticks;
pub(crate) mod tokenizer_feedback;
pub mod stmt;
pub use stmt::{classlike_doc_comment, reset_classlike_doc_comments};
mod terminal_goto;
pub mod variable_variables;

pub use attributes::{consume_attribute_lists, parse_attribute_lists};
pub use relative_names::{
    at_file_or_namespace_level, at_top_level_statement, current_namespace_parts,
    enter_braced_namespace_body, enter_namespace, enter_statement, import_function,
    imported_function, relative_name_starts_at, restore_namespace,
};

/// Re-exports the root AST node for a parsed PHP file, containing all top-level statements.
pub use ast::Program;
pub use runtime_templates::{RuntimeTemplateHeader, RuntimeTemplateReference, RuntimeTemplateSyntax};

use std::cell::{Cell, RefCell};

use crate::syntax::errors::CompileError;
use crate::syntax::lexer::{SpannedToken, Token};
use crate::syntax::parser::ast::Stmt;
use crate::syntax::span::Span;

/// Shares class-like name token grammar with source attribution tools.
pub fn name_part_from_token(token: &Token, metadata: &crate::syntax::lexer::TokenMetadata) -> Option<String> {
    stmt::name_part_from_token(token, metadata)
}

/// Returns a process-unique id for parser-generated incdec capture locals.
pub(crate) fn next_generated_incdec_id() -> u64 {
    GENERATED_INCDEC_ID.with(|id| {
        let next = id.get().wrapping_add(1);
        id.set(next);
        next
    })
}

/// Caps syntactic delimiter nesting before recursive expression parsing can
/// consume the compiler process stack.
const MAX_COMPILER_NESTING: usize = 1024;

thread_local! {
    /// Anonymous-class declarations (`new class {}`) hoisted out of expression position during
    /// the current parse. Drained into the program by `parse_with_recovery`.
    static ANONYMOUS_CLASSES: RefCell<Vec<Stmt>> = const { RefCell::new(Vec::new()) };
    /// Monotonic counter producing unique synthetic class names. Never reset within a process so
    /// that anonymous classes from different files (e.g. includes) cannot collide once merged.
    static ANONYMOUS_CLASS_COUNTER: Cell<usize> = const { Cell::new(0) };
    /// While an included file parses: a stable key for that file and the anonymous classes it has
    /// declared so far. Set by `with_anonymous_class_scope`.
    static ANONYMOUS_CLASS_SCOPE: RefCell<Option<(u64, usize)>> = const { RefCell::new(None) };
    /// Whether the current parse only validates syntax and may discard statement ASTs eagerly.
    static VALIDATION_ONLY: Cell<bool> = const { Cell::new(false) };
    /// Whether the input is a tagless fragment for the runtime interpreter.
    static RUNTIME_FRAGMENT: Cell<bool> = const { Cell::new(false) };
    /// Monotonic id for parser-generated incdec capture locals.
    ///
    /// Two statements in different included files can share a span line/column, so a
    /// span-derived name is not unique across the merged program.
    static GENERATED_INCDEC_ID: Cell<u64> = const { Cell::new(0) };
    /// Attribute groups written in front of a runtime closure, keyed by the closure's start
    /// position (`ExprKind::Closure` has no field for them).
    static CLOSURE_ATTRIBUTES: RefCell<std::collections::HashMap<(u32, u32), Vec<ast::AttributeGroup>>> =
        RefCell::new(std::collections::HashMap::new());
}

/// Remembers the attributes written before the closure that starts at `span`.
pub(crate) fn record_closure_attributes(span: Span, groups: Vec<ast::AttributeGroup>) {
    if !groups.is_empty() {
        CLOSURE_ATTRIBUTES.with(|map| map.borrow_mut().insert((span.line, span.col), groups));
    }
}

/// Takes the attributes written before the runtime closure that starts at `span`.
pub fn take_closure_attributes(span: Span) -> Vec<ast::AttributeGroup> {
    CLOSURE_ATTRIBUTES.with(|map| map.borrow_mut().remove(&(span.line, span.col))).unwrap_or_default()
}

/// Restores the enclosing parser's fragment mode, including on unwind.
struct RuntimeFragmentGuard(bool);

impl Drop for RuntimeFragmentGuard {
    /// Restores the preceding parse mode.
    fn drop(&mut self) {
        RUNTIME_FRAGMENT.with(|flag| flag.set(self.0));
    }
}

/// Indicates that implicit array keys are assigned by the consumer at runtime.
pub(crate) fn runtime_fragment() -> bool {
    RUNTIME_FRAGMENT.with(Cell::get)
}

/// Scoped parser mode that drops each top-level statement after it validates.
///
/// TOKEN_PARSE only needs parser success and the recorded identifier feedback. Keeping the
/// whole AST alive for a 500k-token source costs hundreds of megabytes, so validation parses
/// release each declaration before reading the next one.
struct ValidationOnlyGuard {
    previous: bool,
    compiler_classes: Option<AnonymousClassState>,
}

/// Compiler-side state isolated while the tokenizer parses anonymous classes.
struct AnonymousClassState {
    declarations: Vec<Stmt>,
    scope: Option<(u64, usize)>,
    counter: usize,
}

impl AnonymousClassState {
    /// Saves the enclosing parse's anonymous classes and starts a fresh set.
    fn isolate() -> Self {
        Self {
            declarations: take_anonymous_classes(),
            scope: ANONYMOUS_CLASS_SCOPE.with(|scope| scope.replace(None)),
            counter: ANONYMOUS_CLASS_COUNTER.with(|counter| counter.replace(0)),
        }
    }
}

impl Drop for AnonymousClassState {
    /// Restores anonymous class declarations and numbering on exit or unwind.
    fn drop(&mut self) {
        let declarations = std::mem::take(&mut self.declarations);
        ANONYMOUS_CLASSES.with(|classes| classes.replace(declarations));
        ANONYMOUS_CLASS_SCOPE.with(|saved| saved.replace(self.scope));
        ANONYMOUS_CLASS_COUNTER.with(|saved| saved.set(self.counter));
    }
}

impl ValidationOnlyGuard {
    /// Enables validation-only parsing and remembers the previous thread-local state.
    fn start() -> Self {
        let previous = VALIDATION_ONLY.with(|flag| flag.replace(true));
        let compiler_classes = (!previous).then(AnonymousClassState::isolate);
        Self { previous, compiler_classes }
    }
}

impl Drop for ValidationOnlyGuard {
    /// Restores the parser mode of the enclosing parse.
    fn drop(&mut self) {
        drop(self.compiler_classes.take());
        VALIDATION_ONLY.with(|flag| flag.set(self.previous));
    }
}

/// Returns whether the current parse may release statements after syntax validation.
#[inline]
pub(crate) fn validation_only() -> bool {
    VALIDATION_ONLY.with(Cell::get)
}

/// Runs a tokenizer request in validation mode, including its lexer and grammar prechecks.
pub(crate) fn with_tokenizer_validation<T>(validate: impl FnOnce() -> T) -> T {
    let _validation = ValidationOnlyGuard::start();
    let profile = crate::syntax::source::SourceProfile::new(crate::syntax::source::SourceMode::Internal);
    crate::syntax::source::with_parse_mode(profile, || relative_names::with_global_namespace_scope(validate))
}

/// Returns a fresh synthetic class name for an anonymous class. The `@`/`#` characters cannot
/// appear in a PHP identifier, so the name never collides with a user class, and `mangle_fqn`
/// hex-encodes them when generating assembly symbols.
///
/// Inside `with_anonymous_class_scope` the name is derived from the file and the class's position
/// in it, so every parse of one included file names its anonymous classes alike: the resolver
/// parses an included file once to discover its declarations and again to inline its body, and
/// the two must agree. Elsewhere a process-wide counter keeps the names unique.
pub fn next_anonymous_class_name() -> String {
    let scoped = ANONYMOUS_CLASS_SCOPE.with(|scope| {
        scope.borrow_mut().as_mut().map(|(file, position)| {
            let name = format!("class@anonymous#{:016x}x{}", file, position);
            *position += 1;
            name
        })
    });
    if let Some(name) = scoped {
        return name;
    }
    let id = ANONYMOUS_CLASS_COUNTER.with(|counter| {
        let id = counter.get();
        counter.set(id + 1);
        id
    });
    format!("class@anonymous#{}", id)
}

/// Returns the next anonymous-class number, for [`restore_anonymous_class_counter`].
pub fn anonymous_class_counter() -> usize {
    ANONYMOUS_CLASS_COUNTER.with(|counter| counter.get())
}

/// Rewinds the anonymous-class numbering after a parse whose result is discarded (the autoload
/// prelude probe), so the real parse names its anonymous classes exactly as without it.
pub fn restore_anonymous_class_counter(next: usize) {
    ANONYMOUS_CLASS_COUNTER.with(|counter| counter.set(next));
}

/// Returns whether `name` is a synthetic anonymous-class name from `next_anonymous_class_name`.
///
/// The name resolver prefixes the namespace, so the synthetic segment sits at the end:
/// `Doctrine\Persistence\Mapping\class@anonymous#12` is an anonymous class too.
pub fn is_anonymous_class_name(name: &str) -> bool {
    name.rsplit('\\')
        .next()
        .is_some_and(|segment| segment.starts_with("class@anonymous#"))
}

/// Runs `parse` with anonymous classes named after `file` and their position in it (see
/// `next_anonymous_class_name`), restoring the previous naming afterwards, so a nested include
/// keeps its own count.
pub fn with_anonymous_class_scope<T>(file: &str, parse: impl FnOnce() -> T) -> T {
    // FNV-1a over the file path: stable for a path within and across runs.
    let key = file.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    let previous = ANONYMOUS_CLASS_SCOPE.with(|scope| scope.replace(Some((key, 0))));
    let result = parse();
    ANONYMOUS_CLASS_SCOPE.with(|scope| scope.replace(previous));
    result
}

/// Records a hoisted anonymous-class `ClassDecl` so the current parse appends it to the program.
pub fn register_anonymous_class(decl: Stmt) {
    ANONYMOUS_CLASSES.with(|classes| classes.borrow_mut().push(decl));
}

/// Removes and returns every anonymous-class declaration collected so far in this thread.
pub fn take_anonymous_classes() -> Vec<Stmt> {
    ANONYMOUS_CLASSES.with(|classes| std::mem::take(&mut *classes.borrow_mut()))
}

/// Puts back declarations taken with [`take_anonymous_classes`], ahead of any collected since.
pub fn restore_anonymous_classes(mut earlier: Vec<Stmt>) {
    ANONYMOUS_CLASSES.with(|classes| {
        let mut classes = classes.borrow_mut();
        earlier.append(&mut classes);
        *classes = earlier;
    });
}

/// Parses tokens into an AST program, returning the first error if any.
pub fn parse(tokens: &[SpannedToken]) -> Result<Program, CompileError> {
    parse_with_mode(tokens, crate::syntax::source::SourceMode::Php)
}

/// Parses one PHP fixture under the test harness's ordinary source mode.
///
/// A test-oriented convenience for module tests that need an AST; production code goes
/// through the pipeline. It is public because the compiler crate's tests re-export this
/// parser and cannot see a `#[cfg(test)]` dependency build.
pub fn parse_test_source(source: &str) -> Result<Program, CompileError> {
    let tokens = crate::syntax::lexer::tokenize(source)?;
    parse(&tokens)
}

/// Parses compiler-generated tagged source without exposing it to user strict-PHP rules.
pub fn parse_internal(tokens: &[SpannedToken]) -> Result<Program, CompileError> {
    // Helper and prelude sources share the entry file's source identity: see
    // `stmt::params::without_recording_param_lines`.
    stmt::params::without_recording_param_lines(|| {
        parse_with_mode(tokens, crate::syntax::source::SourceMode::Internal)
    })
}

/// Parses tokens under an explicit physical-file source mode.
///
/// Parser-created statements retain the mode so later builtin resolution can
/// distinguish strict PHP from LFC code after include/autoload AST merging.
pub fn parse_with_mode(
    tokens: &[SpannedToken],
    mode: crate::syntax::source::SourceMode,
) -> Result<Program, CompileError> {
    match parse_with_recovery_in_mode(tokens, mode) {
        Ok(program) => Ok(program),
        Err(errors) => Err(CompileError::from_many(errors)),
    }
}

/// Parses an eval fragment starting in PHP code mode with the shared syntax AST.
///
/// Retains ordered array entries, source ranges and the fragment's strict-types flag.
pub fn parse_runtime_fragment(tokens: &[SpannedToken]) -> Result<(Program, bool), CompileError> {
    parse_runtime_fragment_in_scope(tokens, "", false).map(|(ast, strict, _)| (ast, strict))
}

/// Parses tagless runtime tokens under a declaration's retained namespace and strict-types mode.
pub fn parse_runtime_fragment_in_scope(
    tokens: &[SpannedToken],
    namespace: &str,
    strict_types: bool,
) -> Result<(Program, bool, RuntimeTemplateSyntax), CompileError> {
    let _guard = RuntimeFragmentGuard(RUNTIME_FRAGMENT.with(|flag| flag.replace(true)));
    CLOSURE_ATTRIBUTES.with(|map| map.borrow_mut().clear());
    let _classes = AnonymousClassState::isolate();
    let trace = runtime_templates::Trace::start();
    use crate::syntax::source::{SourceMode, SourceProfile, current_strict_types, with_parse_mode};
    with_parse_mode(SourceProfile { mode: SourceMode::Php, strict_types }, || {
        let namespace = namespace.split('\\').filter(|part| !part.is_empty()).map(str::to_owned).collect();
        reject_excessive_nesting(tokens).map_err(CompileError::from_many)?;
        let ast = relative_names::with_namespace_scope(namespace, || {
            crate::syntax::compiler_stack::with_compiler_stack(|| parse_checked_tokens(tokens))
        }).map_err(CompileError::from_many)?;
        Ok((ast, current_strict_types(), trace.take()))
    })
}

/// Parses a complete standalone type used when looking up a runtime specialization.
pub fn parse_runtime_type(tokens: &[SpannedToken]) -> Result<ast::TypeExpr, CompileError> {
    parse_runtime_type_with(tokens, std::convert::identity)
}

/// Parses a standalone type and projects its AST on the same protected stack.
pub fn parse_runtime_type_with<T>(
    tokens: &[SpannedToken],
    project: impl FnOnce(ast::TypeExpr) -> T,
) -> Result<T, CompileError> {
    reject_excessive_nesting(tokens).map_err(CompileError::from_many)?;
    with_runtime_type_stack(tokens, || {
        let ty = {
            let _guard = RuntimeFragmentGuard(RUNTIME_FRAGMENT.with(|flag| flag.replace(true)));
            let _trace = runtime_templates::Trace::start();
            relative_names::with_global_namespace_scope(|| {
                let mut pos = 0;
                let span = tokens.first().map_or(Span::dummy(), |(_, metadata)| metadata.span);
                let ty = stmt::parse_type_expr(tokens, &mut pos, span)?;
                if !matches!(tokens.get(pos), Some((Token::Eof, _))) {
                    return Err(CompileError::new(span, "Unexpected token after type"));
                }
                Ok(ty)
            })?
        };
        Ok(project(ty))
    })
}

/// Parses the leading type parameter list used by runtime declaration annotations.
pub fn parse_runtime_type_parameters(tokens: &[SpannedToken]) -> Result<Vec<ast::TypeParam>, CompileError> {
    parse_runtime_type_parameters_with(tokens, std::convert::identity)
}

/// Parses a type parameter list and projects its AST on the same protected stack.
pub fn parse_runtime_type_parameters_with<T>(
    tokens: &[SpannedToken],
    project: impl FnOnce(Vec<ast::TypeParam>) -> T,
) -> Result<T, CompileError> {
    reject_excessive_nesting(tokens).map_err(CompileError::from_many)?;
    with_runtime_type_stack(tokens, || {
        let parameters = {
            let _guard = RuntimeFragmentGuard(RUNTIME_FRAGMENT.with(|flag| flag.replace(true)));
            relative_names::with_global_namespace_scope(|| {
                let span = tokens.first().map_or(Span::dummy(), |(_, metadata)| metadata.span);
                stmt::parse_type_param_list(tokens, &mut 0, span)
            })?
        };
        Ok(project(parameters))
    })
}

/// Gives short, standalone type inputs a parser-sized stack. Larger inputs use the compiler
/// budget. The explicit switch also works when a native Fiber owns the caller's stack.
fn with_runtime_type_stack<R>(tokens: &[SpannedToken], parse: impl FnOnce() -> R) -> R {
    // Recursive type productions consume input tokens. Four MiB leaves headroom for debug
    // frames as well as deeply nested types within the short-input token budget.
    const SHORT_TYPE_TOKEN_LIMIT: usize = 64;
    const SHORT_TYPE_STACK_BYTES: usize = 4 * 1024 * 1024;
    let stack_bytes = if tokens.len() <= SHORT_TYPE_TOKEN_LIMIT {
        SHORT_TYPE_STACK_BYTES
    } else {
        crate::syntax::compiler_stack::COMPILER_STACK_BYTES
    };
    stacker::grow(stack_bytes, parse)
}

/// Parses tokens with recovery, collecting all syntax errors encountered.
pub fn parse_with_recovery(tokens: &[SpannedToken]) -> Result<Program, Vec<CompileError>> {
    parse_with_recovery_in_mode(tokens, crate::syntax::source::SourceMode::Php)
}

/// Parses PHP source for TOKEN_PARSE and returns the keyword tokens used as identifiers.
///
/// The returned spans point at tokens Zend must rewrite from their keyword token ID to
/// T_STRING. A parse error is returned exactly as the ordinary parser reports it.
pub fn parse_with_tokenizer_feedback(
    tokens: &[SpannedToken],
) -> (Result<Program, CompileError>, Vec<(Span, String)>) {
    let feedback = tokenizer_feedback::FeedbackGuard::start();
    let validation = ValidationOnlyGuard::start();
    let result = parse_with_recovery_in_mode(tokens, crate::syntax::source::SourceMode::Php)
        .map_err(CompileError::from_many);
    drop(validation);
    let names = feedback.names();
    (result, names)
}

/// Parses tokens with recovery while tagging parser-created statements with `mode`.
pub fn parse_with_recovery_in_mode(
    tokens: &[SpannedToken],
    mode: crate::syntax::source::SourceMode,
) -> Result<Program, Vec<CompileError>> {
    crate::syntax::source::with_parse_mode(crate::syntax::source::SourceProfile::new(mode), || {
        parse_with_recovery_inner(tokens)
    })
}

/// Implements recovery parsing after the source-mode scope has been installed.
fn parse_with_recovery_inner(tokens: &[SpannedToken]) -> Result<Program, Vec<CompileError>> {
    reject_excessive_nesting(tokens)?;
    relative_names::with_global_namespace_scope(|| {
        crate::syntax::compiler_stack::with_compiler_stack(|| parse_checked_tokens(tokens))
    })
}

/// Parses tokens whose nesting depth is already known to be within the compiler's limit.
fn parse_checked_tokens(tokens: &[SpannedToken]) -> Result<Program, Vec<CompileError>> {
    let validate_only = validation_only();
    // Every file and eval fragment starts with ticks off, like php-src's file context.
    let _ticks = ticks::scope(0);
    let mut pos = 0;
    let mut stmts = Vec::new();
    let mut errors = Vec::new();
    let mut leading_declares = true;

    // Discard any anonymous classes left over from a previous parse that errored before draining.
    let _ = take_anonymous_classes();

    if !runtime_fragment() {
        if pos < tokens.len() && tokens[pos].0 == Token::OpenTag {
            pos += 1;
        } else {
            let span = if pos < tokens.len() {
                tokens[pos].1.span
            } else {
                Span::dummy()
            };
            return Err(vec![CompileError::new(span, "Expected '<?php' open tag")]);
        }
    }

    while pos < tokens.len() {
        if tokens[pos].0 == Token::Eof {
            break;
        }
        let allows_strict_types = leading_declares
            && tokens
                .get(declare_context::skip_doc_comments(tokens, pos))
                .is_some_and(|(token, _)| *token == Token::Declare);
        leading_declares = allows_strict_types;
        let item_start = stmts.len();
        match stmt::parse_file_or_namespace_scope_item(
            tokens,
            &mut pos,
            &mut stmts,
            allows_strict_types,
        ) {
            Ok(()) => {
                if validate_only {
                    stmts.clear();
                } else if let Some(offset) = stmts[item_start..].iter().position(|stmt| {
                    matches!(stmt.kind, crate::syntax::parser::ast::StmtKind::NamespaceDecl { .. })
                }) {
                    // A `namespace X;` ends the previous namespace's scope, so the anonymous
                    // classes hoisted out of it are emitted before it: appended at the end of
                    // the file they would be resolved in the LAST namespace, with its imports.
                    let hoisted = take_anonymous_classes();
                    let at = item_start + offset;
                    stmts.splice(at..at, hoisted);
                }
            }
            Err(error) => {
                errors.extend(error.flatten());
                stmt::recover_to_statement_boundary(tokens, &mut pos);
            }
        }
    }

    if validate_only {
        let _ = take_anonymous_classes();
        return if errors.is_empty() { Ok(Vec::new()) } else { Err(errors) };
    }

    // Append anonymous-class declarations hoisted out of expression position. Their position in
    // the program does not matter: declaration discovery scans all declarations before use.
    stmts.append(&mut take_anonymous_classes());

    if errors.is_empty() {
        if let Err(error) = terminal_goto::desugar_scope(&mut stmts) {
            errors.extend(error.flatten());
        }
    }

    if errors.is_empty() {
        if crate::syntax::source::current_strict_types() {
            declare_context::mark_main_strict_types(&mut stmts);
        }
        Ok(stmts)
    } else {
        Err(errors)
    }
}

/// Rejects syntactically nested delimiters before recursive parser routines
/// can overflow the compiler stack on hostile source input.
fn reject_excessive_nesting(tokens: &[SpannedToken]) -> Result<(), Vec<CompileError>> {
    let mut depth = 0usize;
    for (token, location) in tokens {
        match token {
            Token::LParen | Token::LBrace | Token::DollarBrace | Token::LBracket => {
                depth += 1;
                if depth > MAX_COMPILER_NESTING {
                    return Err(vec![CompileError::new(
                        location.span,
                        "maximum compiler nesting depth exceeded",
                    )]);
                }
            }
            Token::RParen | Token::RBrace | Token::RBracket => {
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
    }
    Ok(())
}
