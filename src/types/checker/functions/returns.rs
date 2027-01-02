//! Purpose:
//! Validates function returns semantics for the checker.
//! Keeps call diagnostics and return-flow analysis consistent with signatures and inferred expression types.
//!
//! Called from:
//! - `crate::types::checker::functions`
//!
//! Key details:
//! - Diagnostics should map shared planner errors back to source spans without duplicating call semantics.

use crate::errors::CompileError;
use crate::names::php_symbol_key;
use crate::parser::ast::{Expr, ExprKind, StaticReceiver, Stmt, StmtKind, TypeExpr};
use crate::types::checker::type_compat::unions::normalize_union_members;
use crate::types::{FunctionSig, PhpType, TypeEnv};

use super::super::Checker;

/// Holds the inferred type and whether a return statement provided a value.
/// Used by return-type checking to collect return type information across all paths.
#[derive(Clone)]
pub(crate) struct ReturnInfo {
    pub ty: PhpType,
    pub has_value: bool,
    /// The statement is `return <this very function or method>(...);`, whose value is by
    /// definition one of the values the other returns produce.
    pub self_call: bool,
}

/// Adds one scalar member to an inferred return type, the way [`nullable_return_type`] adds
/// `Void` — the shared shape behind `string|false` and `?string`.
///
/// `Checker::resolve_type_expr` expands a declared `string|false` to `Union([Str, False])`,
/// so building the same shape here keeps a hint-less union return byte-identical to the
/// declared spelling, which already lowered correctly. `codegen_repr()` maps such a union to
/// a boxed representation, which is what carries `false` distinctly from `""` instead of
/// coercing it into the other arm's zero value.
///
/// `Mixed` already admits every value and is left alone; an existing union gains the member
/// rather than nesting, so folding three or more returns pairwise stays flat.
fn union_return_type(other: &PhpType, member: PhpType) -> PhpType {
    normalize_union_members(vec![other.clone(), member])
}

/// Makes an inferred return type nullable, the way a declared `?T` hint resolves.
///
/// `Checker::resolve_type_expr` expands `?T` to `Union([T, Void])`, and
/// `nullable_match_arm_type` builds the same shape for ternary/match joins, so this keeps a
/// hint-less nullable return byte-identical to both. `codegen_repr()` maps such a union to
/// `Mixed` (or `TaggedScalar` for `int|null`), which is why `return null` then boxes instead
/// of being coerced into the other arm's zero value.
///
/// `Mixed` already admits null and is left alone; an existing union gains `Void` as one more
/// member rather than nesting; `Void`/`Never` collapse to plain `Void` so a function whose
/// every path yields null does not become `null|null`.
fn nullable_return_type(other: &PhpType) -> PhpType {
    match other {
        PhpType::Mixed => PhpType::Mixed,
        PhpType::Void | PhpType::Never => PhpType::Void,
        PhpType::Union(members) => {
            if members.iter().any(|member| matches!(member, PhpType::Void)) {
                PhpType::Union(members.clone())
            } else {
                let mut members = members.clone();
                members.push(PhpType::Void);
                PhpType::Union(members)
            }
        }
        other => PhpType::Union(vec![other.clone(), PhpType::Void]),
    }
}

/// Returns `ty` without its null member: `null` becomes `never`, a union drops its `Void`
/// member, and any other type is unchanged. Used for the `??` / short-ternary return
/// contribution when the default branch is a recursive self-call (#3322).
fn without_void(ty: &PhpType) -> PhpType {
    match ty {
        PhpType::Union(members) => {
            let kept: Vec<PhpType> = members
                .iter()
                .filter(|member| !matches!(member, PhpType::Void))
                .cloned()
                .collect();
            match kept.len() {
                0 => PhpType::Never,
                1 => kept.into_iter().next().unwrap(),
                _ => PhpType::Union(kept),
            }
        }
        PhpType::Void => PhpType::Never,
        other => other.clone(),
    }
}

impl Checker {
    /// Recursively collects ReturnInfo from all return statements in `stmt` and its
    /// nested blocks (if/while/try/etc.), appending each to `returns`. Untyped or unresolvable
    /// expressions are skipped silently — only well-typed returns contribute to the vector.
    pub(crate) fn collect_return_infos(
        &mut self,
        stmt: &Stmt,
        env: &TypeEnv,
        returns: &mut Vec<ReturnInfo>,
    ) {
        match &stmt.kind {
            StmtKind::Return(Some(expr)) => {
                // Prefer the type recorded while this exact statement was checked: it reflects
                // the environment at the return site, whereas `env` here is the body's final
                // environment and would leak a later narrowing backwards. Falls back to
                // re-inference when nothing was recorded (e.g. an unchecked body).
                let recorded = self
                    .flow_typed_returns
                    .get(&(stmt as *const Stmt as usize))
                    .filter(|(span, _)| *span == stmt.span)
                    .map(|(_, ty)| ty.clone());
                self.collect_return_expr(expr, env, recorded, returns);
            }
            StmtKind::Return(None) => {
                returns.push(ReturnInfo {
                    ty: PhpType::Void,
                    has_value: false,
                    self_call: false,
                });
            }
            StmtKind::If {
                then_body,
                elseif_clauses,
                else_body,
                ..
            } => {
                for s in then_body {
                    self.collect_return_infos(s, env, returns);
                }
                for (_, body) in elseif_clauses {
                    for s in body {
                        self.collect_return_infos(s, env, returns);
                    }
                }
                if let Some(body) = else_body {
                    for s in body {
                        self.collect_return_infos(s, env, returns);
                    }
                }
            }
            StmtKind::While { body, .. }
            | StmtKind::DoWhile { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::Foreach { body, .. } => {
                for s in body {
                    self.collect_return_infos(s, env, returns);
                }
            }
            StmtKind::Try {
                try_body,
                catches,
                finally_body,
            } => {
                for s in try_body {
                    self.collect_return_infos(s, env, returns);
                }
                for catch_clause in catches {
                    for s in &catch_clause.body {
                        self.collect_return_infos(s, env, returns);
                    }
                }
                if let Some(body) = finally_body {
                    for s in body {
                        self.collect_return_infos(s, env, returns);
                    }
                }
            }
            StmtKind::Switch { cases, default, .. } => {
                for (_, body) in cases {
                    for s in body {
                        self.collect_return_infos(s, env, returns);
                    }
                }
                if let Some(body) = default {
                    for s in body {
                        self.collect_return_infos(s, env, returns);
                    }
                }
            }
            _ => {}
        }
    }

    /// Collects return callable sigs for the surrounding analysis or metadata result.
    pub(crate) fn collect_return_callable_sigs(
        &mut self,
        stmt: &Stmt,
        env: &TypeEnv,
        returns: &mut Vec<FunctionSig>,
    ) {
        match &stmt.kind {
            StmtKind::Return(Some(expr)) => {
                if let Ok(Some(sig)) = self.resolve_expr_callable_sig(expr, env) {
                    returns.push(sig);
                }
            }
            StmtKind::If {
                then_body,
                elseif_clauses,
                else_body,
                ..
            } => {
                for s in then_body {
                    self.collect_return_callable_sigs(s, env, returns);
                }
                for (_, body) in elseif_clauses {
                    for s in body {
                        self.collect_return_callable_sigs(s, env, returns);
                    }
                }
                if let Some(body) = else_body {
                    for s in body {
                        self.collect_return_callable_sigs(s, env, returns);
                    }
                }
            }
            StmtKind::While { body, .. }
            | StmtKind::DoWhile { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::Foreach { body, .. } => {
                for s in body {
                    self.collect_return_callable_sigs(s, env, returns);
                }
            }
            StmtKind::Try {
                try_body,
                catches,
                finally_body,
            } => {
                for s in try_body {
                    self.collect_return_callable_sigs(s, env, returns);
                }
                for catch_clause in catches {
                    for s in &catch_clause.body {
                        self.collect_return_callable_sigs(s, env, returns);
                    }
                }
                if let Some(body) = finally_body {
                    for s in body {
                        self.collect_return_callable_sigs(s, env, returns);
                    }
                }
            }
            StmtKind::Switch { cases, default, .. } => {
                for (_, body) in cases {
                    for s in body {
                        self.collect_return_callable_sigs(s, env, returns);
                    }
                }
                if let Some(body) = default {
                    for s in body {
                        self.collect_return_callable_sigs(s, env, returns);
                    }
                }
            }
            _ => {}
        }
    }

    /// Collects callable element signatures from array-returning statements.
    ///
    /// This records homogeneous `array<callable>` return metadata separately from
    /// direct callable returns so callers can propagate element signatures without
    /// treating the function call expression itself as a callable.
    pub(crate) fn collect_return_callable_array_sigs(
        &mut self,
        stmt: &Stmt,
        env: &TypeEnv,
        returns: &mut Vec<FunctionSig>,
    ) {
        match &stmt.kind {
            StmtKind::Return(Some(expr)) => {
                if let Ok(Some(sig)) = self.resolve_expr_callable_array_sig(expr, env) {
                    returns.push(sig);
                }
            }
            StmtKind::If {
                then_body,
                elseif_clauses,
                else_body,
                ..
            } => {
                for s in then_body {
                    self.collect_return_callable_array_sigs(s, env, returns);
                }
                for (_, body) in elseif_clauses {
                    for s in body {
                        self.collect_return_callable_array_sigs(s, env, returns);
                    }
                }
                if let Some(body) = else_body {
                    for s in body {
                        self.collect_return_callable_array_sigs(s, env, returns);
                    }
                }
            }
            StmtKind::While { body, .. }
            | StmtKind::DoWhile { body, .. }
            | StmtKind::For { body, .. }
            | StmtKind::Foreach { body, .. } => {
                for s in body {
                    self.collect_return_callable_array_sigs(s, env, returns);
                }
            }
            StmtKind::Try {
                try_body,
                catches,
                finally_body,
            } => {
                for s in try_body {
                    self.collect_return_callable_array_sigs(s, env, returns);
                }
                for catch_clause in catches {
                    for s in &catch_clause.body {
                        self.collect_return_callable_array_sigs(s, env, returns);
                    }
                }
                if let Some(body) = finally_body {
                    for s in body {
                        self.collect_return_callable_array_sigs(s, env, returns);
                    }
                }
            }
            StmtKind::Switch { cases, default, .. } => {
                for (_, body) in cases {
                    for s in body {
                        self.collect_return_callable_array_sigs(s, env, returns);
                    }
                }
                if let Some(body) = default {
                    for s in body {
                        self.collect_return_callable_array_sigs(s, env, returns);
                    }
                }
            }
            _ => {}
        }
    }

    /// Returns true if `body` contains at least one Return statement at any nesting depth,
    /// including inside conditionals, loops, try/catch, switch, or synthetic blocks.
    pub(crate) fn body_contains_return(body: &[Stmt]) -> bool {
        body.iter().any(Self::stmt_contains_return)
    }

    /// Accepts a declared non-void return type whose body can fall through.
    ///
    /// PHP compiles this shape and raises a catchable `TypeError` only when execution reaches
    /// the end of the body (`f(): Return value must be of type T, none returned`). The EIR
    /// terminator (`terminate_open_block`) emits that throw, so the checker must not reject the
    /// program. Bare `return;` statements and incompatible returned values keep their own
    /// compile-time diagnostics.
    pub(crate) fn require_declared_return_coverage(
        &self,
        _declared_ret: &PhpType,
        _body: &[Stmt],
        _span: crate::span::Span,
        _context: &str,
    ) -> Result<(), CompileError> {
        Ok(())
    }

    /// Null-only declarations require an explicit value return despite sharing void storage.
    pub(crate) fn require_return_hint_coverage(
        &self, hint: &TypeExpr, expected: &PhpType, body: &[Stmt],
        span: crate::span::Span, context: &str,
    ) -> Result<(), CompileError> {
        let null_only = matches!(hint, TypeExpr::Named(name) if name.as_str().eq_ignore_ascii_case("null"));
        let coverage_type = if null_only { &PhpType::Mixed } else { expected };
        self.require_declared_return_coverage(coverage_type, body, span, context)
    }

    /// Keeps source null and void return rules separate while retaining their shared runtime value.
    pub(crate) fn require_compatible_return_hint(
        &self, hint: &TypeExpr, expected: &PhpType, actual: &PhpType, has_value: bool,
        span: crate::span::Span, context: &str,
    ) -> Result<(), CompileError> {
        if matches!(hint, TypeExpr::Named(name) if name.as_str().eq_ignore_ascii_case("null")) {
            if has_value && *actual == PhpType::Void { return Ok(()); }
            return Err(CompileError::new(span, &format!("{context} must return a null value")));
        }
        self.require_compatible_return_type(expected, actual, has_value, span, context)
    }

    /// Checks that an actual return type is compatible with the declared return type.
    /// Handles three cases: void-returning functions (no value allowed), value-returning
    /// functions (value required and must be assignable to `expected`), and nullability
    /// via `declared_type_accepts_null`. Delegates to `require_compatible_arg_type` for
    /// the final assignability check.
    pub(crate) fn require_compatible_return_type(
        &self,
        expected: &PhpType,
        actual: &PhpType,
        has_value: bool,
        span: crate::span::Span,
        context: &str,
    ) -> Result<(), CompileError> {
        if !has_value {
            if matches!(expected, PhpType::Void) {
                return Ok(());
            }
            return Err(CompileError::new(
                span,
                &format!("{} must return a value of type {:?}", context, expected),
            ));
        }

        if matches!(expected, PhpType::Void) {
            return Err(CompileError::new(
                span,
                &format!("{} must not return a value", context),
            ));
        }

        if matches!(actual, PhpType::Void) && !Self::declared_type_accepts_null(expected) {
            return Err(CompileError::new(
                span,
                &format!("{} expects {}, got null", context, expected),
            ));
        }
        // Parameter compatibility accepts `Object|null` because PHP only throws when the
        // value is actually null at run time. A return type is a static contract, though:
        // a nullable union returned as `W` is exactly the property-hook narrowing bug.
        if Self::union_contains_void(actual) && !Self::declared_type_accepts_null(expected) {
            return Err(CompileError::new(
                span,
                &format!("{} expects {}, got {}", context, expected, actual),
            ));
        }

        Self::require_matching_array_element_storage(expected, actual, span, context)?;

        // PHP returns a `mixed` (or `object|null`) value from a class-typed function and checks
        // its class at run time; EIR return coercion emits that check and its `TypeError`.
        if crate::types::object_boundary::runtime_object_boundary(expected, actual).is_some() {
            return Ok(());
        }
        self.require_compatible_arg_type(expected, actual, span, context)
    }

    /// Rejects a declared `array<T>` return whose body produces an array with a DIFFERENT
    /// element representation.
    ///
    /// Assignability alone cannot catch this: `Mixed` is compatible with every type, so
    /// `require_compatible_arg_type` accepts an `array<mixed>` body for a declared
    /// `array<int>`. Their STORAGE is not interchangeable, though — an `array<int>` holds raw
    /// 64-bit values while an `array<mixed>` holds pointers to boxed cells, and the element
    /// layout lives in the array header tag rather than in the static type. Letting the
    /// declaration through unchecked makes every caller read the callee's boxed pointers as
    /// integers; measured, `function squares(int $n): array<int>` built with
    /// `$out = []; $out[] = $i * $i;` returned pointer values instead of squares.
    ///
    /// A declared bare `array` is `Array(Mixed)` and imposes no element contract, so it is
    /// exempt. Only a CONCRETE declared element type is enforced here.
    fn require_matching_array_element_storage(
        expected: &PhpType,
        actual: &PhpType,
        span: crate::span::Span,
        context: &str,
    ) -> Result<(), CompileError> {
        // A declared bare `array` is `Array(Mixed)` and imposes no element contract.
        if Self::is_generic_array_hint(expected) {
            return Ok(());
        }
        let (expected_elem, actual_elem) = match (expected, actual) {
            (PhpType::Array(expected_elem), PhpType::Array(actual_elem)) => {
                (expected_elem, actual_elem)
            }
            // Hash storage: only the VALUE is compared. The key is a runtime-tagged hash key
            // either way, so `array<string, int>` and `array<int, int>` share a layout, while
            // `array<string, int>` and `array<string, mixed>` do not.
            (
                PhpType::AssocArray {
                    value: expected_value,
                    ..
                },
                PhpType::AssocArray {
                    value: actual_value,
                    ..
                },
            ) => (expected_value, actual_value),
            // A packed element vector and a hash table are not interchangeable at all, so a
            // declared form that disagrees with the body's is rejected outright — unless the
            // body returns an empty literal, which carries no storage to disagree with.
            (PhpType::Array(_), PhpType::AssocArray { .. })
            | (PhpType::AssocArray { .. }, PhpType::Array(_))
                if !Self::returns_empty_array_literal_inner(actual) =>
            {
                return Err(CompileError::new(
                    span,
                    &format!(
                        "{} declares {} but returns {}; the storage differs",
                        context, expected, actual
                    ),
                ));
            }
            _ => return Ok(()),
        };
        let expected_repr = expected_elem.codegen_repr();
        let actual_repr = actual_elem.codegen_repr();
        if expected_repr == actual_repr || matches!(**actual_elem, PhpType::Never) {
            return Ok(());
        }
        // A `null` element of a pointer array is the null pointer word, so `return [null]` from
        // `: array<ptr<T>|null>` shares the declared pointer storage.
        if matches!(expected_repr, PhpType::Pointer(_))
            && crate::types::merge_pointer_elements(expected_elem, actual_elem).is_some()
        {
            return Ok(());
        }
        Err(CompileError::new(
            span,
            &format!(
                "{} declares {} but returns {}; the element storage differs{}",
                context,
                expected,
                actual,
                Self::element_storage_hint(expected_elem, actual_elem)
            ),
        ))
    }

    /// Returns the way out of an element-storage mismatch, when there is a known one.
    ///
    /// `int|float` elements are almost always a loop counter: PHP promotes an integer at the
    /// overflow boundary, so `for ($i = 0; …) { $out[] = $i; }` builds a list of numbers that
    /// are each an int OR a float, and that is boxed storage rather than a packed `int` vector.
    /// A cast at the append pins the element type and costs nothing at runtime for a value that
    /// is already an int, which is the fix a reader would otherwise have to guess.
    fn element_storage_hint(expected_elem: &PhpType, actual_elem: &PhpType) -> String {
        if actual_elem.is_int_float_union() && matches!(expected_elem, PhpType::Int) {
            return ". A loop counter is `int|float` after `++`, because PHP promotes it at the \
                    overflow boundary; write `(int) $counter` at the append to pin the element \
                    type"
                .to_string();
        }
        String::new()
    }

    /// Returns true when `ty` is the element type an EMPTY array literal infers.
    ///
    /// `return [];` carries no element storage, so it satisfies any declared container form,
    /// indexed or associative. The checker types it `Array(Never)`.
    fn returns_empty_array_literal_inner(ty: &PhpType) -> bool {
        matches!(ty, PhpType::Array(elem) if matches!(**elem, PhpType::Never))
    }

    /// Returns true if `ty` can accept a null/void value — covers PhpType::Mixed,
    /// PhpType::Void, and PhpType::Union types where any member accepts null.
    ///
    /// Shared with the by-reference PARAMETER position
    /// (`Checker::require_by_ref_argument_storage`), which asks the identical question of a
    /// declared type: PHP's `?int`/`mixed` accept null in both positions and a bare `int`
    /// accepts it in neither. Kept as one predicate rather than two so the two sites cannot
    /// drift on a type either of them later learns about.
    pub(crate) fn declared_type_accepts_null(ty: &PhpType) -> bool {
        match ty {
            PhpType::Mixed => true,
            PhpType::Union(members) => members.iter().any(Self::declared_type_accepts_null),
            PhpType::Void => true,
            _ => false,
        }
    }

    /// Returns true if `stmt` or any nested statement within it contains a Return.
    /// Recurses through If, While, DoWhile, For, Foreach, Try, Switch, Synthetic,
    /// NamespaceBlock, and IfDef. Used by `body_contains_return` for control-flow analysis.
    fn stmt_contains_return(stmt: &Stmt) -> bool {
        match &stmt.kind {
            StmtKind::Return(_) => true,
            StmtKind::Synthetic(stmts) | StmtKind::NamespaceBlock { body: stmts, .. } => {
                Self::body_contains_return(stmts)
            }
            StmtKind::If {
                then_body,
                elseif_clauses,
                else_body,
                ..
            } => {
                Self::body_contains_return(then_body)
                    || elseif_clauses
                        .iter()
                        .any(|(_, body)| Self::body_contains_return(body))
                    || else_body
                        .as_ref()
                        .is_some_and(|body| Self::body_contains_return(body))
            }
            StmtKind::While { body, .. }
            | StmtKind::DoWhile { body, .. }
            | StmtKind::Foreach { body, .. } => Self::body_contains_return(body),
            StmtKind::For {
                init, update, body, ..
            } => {
                init.as_ref()
                    .is_some_and(|stmt| Self::stmt_contains_return(stmt))
                    || update
                        .as_ref()
                        .is_some_and(|stmt| Self::stmt_contains_return(stmt))
                    || Self::body_contains_return(body)
            }
            StmtKind::Try {
                try_body,
                catches,
                finally_body,
            } => {
                Self::body_contains_return(try_body)
                    || catches
                        .iter()
                        .any(|catch_clause| Self::body_contains_return(&catch_clause.body))
                    || finally_body
                        .as_ref()
                        .is_some_and(|body| Self::body_contains_return(body))
            }
            StmtKind::Switch { cases, default, .. } => {
                cases
                    .iter()
                    .any(|(_, body)| Self::body_contains_return(body))
                    || default
                        .as_ref()
                        .is_some_and(|body| Self::body_contains_return(body))
            }
            StmtKind::IfDef {
                then_body,
                else_body,
                ..
            } => {
                Self::body_contains_return(then_body)
                    || else_body
                        .as_ref()
                        .is_some_and(|body| Self::body_contains_return(body))
            }
            _ => false,
        }
    }

    /// Joins the types of two `return` statements of one hint-less body.
    ///
    /// PHP converts nothing at the `return` of a function without a return type, so every arm
    /// must reach the caller with its own type. The join therefore never picks one arm as "the
    /// wider" one; it answers a type whose storage keeps both apart:
    /// - Equal types stay, and `Never` contributes nothing (it materializes no value).
    /// - `Void` (elephc's spelling of PHP `null`) makes the other type nullable.
    /// - `False`/`Bool` beside a string or a float gives the union a declared `string|false`
    ///   resolves to, so failure sentinels stay visible to the parameter diagnostics.
    /// - `Int` beside `Float` gives `int|float`, the union checked arithmetic already produces.
    /// - A union keeps its members and gains the other type.
    /// - Everything else, a string beside a number included, is `Mixed`.
    ///
    /// A string beside a number is `Mixed` and not `int|string` on purpose. Both box, so the
    /// value is the same, but a scalar union is refused at a typed parameter, property or return
    /// unless every member fits, and PHP decides that on the value: `function f(int $x)` called
    /// with the int arm of `int|string` is a valid program whose types nobody wrote down. For
    /// the same reason `int|float` joined with anything but a number or `null` is `Mixed`,
    /// whatever the order of the `return` statements.
    ///
    /// `Str` and `Float` used to absorb every other scalar here, following PHP's coercion order.
    /// That order describes operators; on a `return` it turned `1` into `"1"`.
    pub(crate) fn wider_type(a: &PhpType, b: &PhpType) -> PhpType {
        match (a, b) {
            _ if a == b => a.clone(),
            (PhpType::Never, other) | (other, PhpType::Never) => other.clone(),
            (PhpType::Void, other) | (other, PhpType::Void) => nullable_return_type(other),
            // `false` is the literal subtype of `bool`, so together they are just `bool`.
            (PhpType::Bool, PhpType::False) | (PhpType::False, PhpType::Bool) => PhpType::Bool,
            (PhpType::False, other @ (PhpType::Str | PhpType::Float))
            | (other @ (PhpType::Str | PhpType::Float), PhpType::False) => {
                union_return_type(other, PhpType::False)
            }
            (PhpType::Bool, other @ (PhpType::Str | PhpType::Float))
            | (other @ (PhpType::Str | PhpType::Float), PhpType::Bool) => {
                union_return_type(other, PhpType::Bool)
            }
            (PhpType::Int, PhpType::Float) | (PhpType::Float, PhpType::Int) => {
                PhpType::Union(vec![PhpType::Int, PhpType::Float])
            }
            (PhpType::Mixed, _) | (_, PhpType::Mixed) => PhpType::Mixed,
            // `int|float` stands for one number: beside another number it stays, and beside
            // anything else it is `Mixed`, as `int` alone is, whatever the order of the returns.
            (numeric, PhpType::Int | PhpType::Float) | (PhpType::Int | PhpType::Float, numeric)
                if numeric.is_int_float_union() =>
            {
                numeric.clone()
            }
            (numeric, _) | (_, numeric) if numeric.is_int_float_union() => PhpType::Mixed,
            // A union already carries its members distinctly, so a third `return` extends it
            // instead of collapsing what the first two built.
            (PhpType::Union(_), _) | (_, PhpType::Union(_)) => {
                normalize_union_members(vec![a.clone(), b.clone()])
            }
            _ => PhpType::Mixed,
        }
    }

    /// Folds the collected returns of a body without a declared return type into one type.
    ///
    /// While a body is being checked, a call to itself has only a provisional type (`Int`, see
    /// `provisional_return_type`). `return us($x . "a");` beside `return $x;` must not turn a
    /// recursive `string` function into a boxed `mixed` one because of that placeholder, so a
    /// direct self-call is left out when the other returns settle on `Str` or `Float`. Every
    /// other fold keeps the self-call's own type. Returns `None` when nothing was collected.
    pub(crate) fn fold_inferred_returns(returns: &[ReturnInfo]) -> Option<PhpType> {
        let fold = |keep_self_calls: bool| {
            returns
                .iter()
                .filter(|info| keep_self_calls || !info.self_call)
                .map(|info| info.ty.clone())
                .reduce(|widest, ty| Self::wider_type(&widest, &ty))
        };
        match fold(false) {
            Some(settled @ (PhpType::Str | PhpType::Float)) => Some(settled),
            _ => fold(true),
        }
    }

    /// Records the return contributions of one returned expression.
    ///
    /// A recursive self-call nested inside a returned ternary or `match` no longer boxes the
    /// whole return as `mixed` (#3322): the expression is split into one `ReturnInfo` per branch,
    /// so the branch that is the self-call keeps `self_call: true` (and stays out of the narrow
    /// `Str`/`Float` fold in `fold_inferred_returns`) while the other branches contribute their own
    /// types. A `??` / short ternary is NOT split — its value branch may legitimately be nullable
    /// — but when its default branch is the self-call, the contribution is the value's
    /// non-null type with `self_call: true`, which is exactly the type the coalesced expression
    /// has once the recursive call returns the same type (the fixpoint the fold assumes).
    /// Any other returned expression keeps the historical single contribution, marked `self_call`
    /// only when the whole expression is the call.
    fn collect_return_expr(
        &mut self,
        expr: &Expr,
        env: &TypeEnv,
        recorded: Option<PhpType>,
        returns: &mut Vec<ReturnInfo>,
    ) {
        if self.is_call_to_current_body(expr) {
            if let Some(ty) = recorded.or_else(|| self.infer_type(expr, env).ok()) {
                returns.push(ReturnInfo {
                    ty,
                    has_value: true,
                    self_call: true,
                });
            }
            return;
        }
        // A `throw` branch of a split ternary/match returns no value: it must not contribute a
        // bogus null type to the declared-hint check (#3322). Only split branches (recorded is
        // none) are skipped — a whole `return throw ...` keeps its historical contribution.
        if recorded.is_none() && matches!(expr.kind, ExprKind::Throw(_)) {
            return;
        }
        match &expr.kind {
            ExprKind::Ternary {
                then_expr,
                else_expr,
                ..
            } => {
                // Split only when a branch is (or contains) the recursive self-call: otherwise
                // the whole-expression `recorded` type keeps flow narrowing intact (#3322).
                if self.expr_contains_call_to_current_body(then_expr)
                    || self.expr_contains_call_to_current_body(else_expr)
                {
                    self.collect_return_expr(then_expr, env, None, returns);
                    self.collect_return_expr(else_expr, env, None, returns);
                } else if let Some(ty) = recorded.or_else(|| self.infer_type(expr, env).ok()) {
                    returns.push(ReturnInfo {
                        ty,
                        has_value: true,
                        self_call: false,
                    });
                }
            }
            ExprKind::Match { arms, default, .. } => {
                let mut branches: Vec<&Expr> = arms.iter().map(|(_, arm_expr)| arm_expr).collect();
                if let Some(default) = default {
                    branches.push(default);
                }
                if branches
                    .iter()
                    .any(|branch| self.expr_contains_call_to_current_body(branch))
                {
                    for (_, arm_expr) in arms {
                        self.collect_return_expr(arm_expr, env, None, returns);
                    }
                    if let Some(default) = default {
                        self.collect_return_expr(default, env, None, returns);
                    }
                } else if let Some(ty) = recorded.or_else(|| self.infer_type(expr, env).ok()) {
                    returns.push(ReturnInfo {
                        ty,
                        has_value: true,
                        self_call: false,
                    });
                }
            }
            ExprKind::NullCoalesce { value, default }
            | ExprKind::ShortTernary { value, default } => {
                let value_self = self.expr_contains_call_to_current_body(value);
                let default_self = self.expr_contains_call_to_current_body(default);
                if value_self || default_self {
                    // `$v ?? self(...)`: the coalesced value contributes non-null($v), and the
                    // default is collected too — an `int` base case under the self-call must
                    // not be folded into the narrow value type (#3378).
                    match self.infer_type(value, env) {
                        Ok(value_ty) => returns.push(ReturnInfo {
                            ty: without_void(&value_ty),
                            has_value: true,
                            self_call: value_self,
                        }),
                        Err(_) => {
                            if let Some(ty) =
                                recorded.or_else(|| self.infer_type(expr, env).ok())
                            {
                                returns.push(ReturnInfo {
                                    ty,
                                    has_value: true,
                                    self_call: value_self || default_self,
                                });
                            }
                        }
                    }
                    self.collect_return_expr(default, env, None, returns);
                } else if let Some(ty) = recorded.or_else(|| self.infer_type(expr, env).ok()) {
                    returns.push(ReturnInfo {
                        ty,
                        has_value: true,
                        self_call: false,
                    });
                }
            }
            _ => {
                let from_split_branch = recorded.is_none();
                if let Some(ty) = recorded.or_else(|| self.infer_type(expr, env).ok()) {
                    // A `throw` branch of a split ternary/match returns no value: it must not
                    // contribute a bogus null type to the declared-hint check (#3322).
                    if from_split_branch && matches!(ty, PhpType::Never) {
                        return;
                    }
                    returns.push(ReturnInfo {
                        ty,
                        has_value: true,
                        self_call: false,
                    });
                }
            }
        }
    }

    /// Returns true when `expr` contains, anywhere outside a nested closure body, a call to the
    /// function or method whose body is being checked.
    fn expr_contains_call_to_current_body(&self, expr: &Expr) -> bool {
        if self.is_call_to_current_body(expr) {
            return true;
        }
        let mut subs: Vec<&Expr> = Vec::new();
        match &expr.kind {
            ExprKind::Reference(inner)
            | ExprKind::Negate(inner)
            | ExprKind::Not(inner)
            | ExprKind::BitNot(inner)
            | ExprKind::Throw(inner)
            | ExprKind::ErrorSuppress(inner)
            | ExprKind::Print(inner)
            | ExprKind::Cast { expr: inner, .. }
            | ExprKind::Spread(inner)
            | ExprKind::Clone(inner)
            | ExprKind::YieldFrom(inner)
            | ExprKind::IncludeValue { path: inner, .. }
            | ExprKind::PtrCast { expr: inner, .. } => subs.push(inner),
            ExprKind::BinaryOp { left, right, .. } => {
                subs.push(left);
                subs.push(right);
            }
            ExprKind::InstanceOf { value, .. } => subs.push(value),
            ExprKind::NullCoalesce { value, default }
            | ExprKind::Pipe { value, callable: default } => {
                subs.push(value);
                subs.push(default);
            }
            ExprKind::ShortTernary { value, default } => {
                subs.push(value);
                subs.push(default);
            }
            ExprKind::Assignment {
                target,
                value,
                result_target,
                ..
            } => {
                subs.push(target);
                subs.push(value);
                if let Some(result_target) = result_target {
                    subs.push(result_target);
                }
            }
            ExprKind::FunctionCall { args, .. }
            | ExprKind::ClosureCall { args, .. }
            | ExprKind::NewObject { args, .. }
            | ExprKind::NewGeneric { args, .. }
            | ExprKind::NewScopedObject { args, .. }
            | ExprKind::StaticMethodCall { args, .. } => subs.extend(args.iter()),
            ExprKind::ExprCall { callee, args } => {
                subs.push(callee);
                subs.extend(args.iter());
            }
            ExprKind::NewDynamic { name_expr, args }
            | ExprKind::NewDynamicObject {
                class_name: name_expr,
                args,
                ..
            } => {
                subs.push(name_expr);
                subs.extend(args.iter());
            }
            ExprKind::ArrayLiteral(items) => subs.extend(items.iter()),
            ExprKind::ArrayLiteralAssoc(pairs) => {
                for (key, value) in pairs {
                    subs.push(key);
                    subs.push(value);
                }
            }
            ExprKind::ArrayLiteralMixed(entries) => {
                for entry in entries {
                    subs.extend(entry.exprs());
                }
            }
            ExprKind::Match {
                subject,
                arms,
                default,
            } => {
                subs.push(subject);
                for (conds, arm_expr) in arms {
                    subs.extend(conds.iter());
                    subs.push(arm_expr);
                }
                if let Some(default) = default {
                    subs.push(default);
                }
            }
            ExprKind::ArrayAccess { array, index } => {
                subs.push(array);
                subs.push(index);
            }
            ExprKind::Ternary {
                condition,
                then_expr,
                else_expr,
            } => {
                subs.push(condition);
                subs.push(then_expr);
                subs.push(else_expr);
            }
            ExprKind::NamedArg { value, .. } => subs.push(value),
            ExprKind::PropertyAccess { object, .. }
            | ExprKind::NullsafePropertyAccess { object, .. } => subs.push(object),
            ExprKind::DynamicPropertyAccess { object, property }
            | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
                subs.push(object);
                subs.push(property);
            }
            ExprKind::MethodCall { object, args, .. }
            | ExprKind::NullsafeMethodCall { object, args, .. } => {
                subs.push(object);
                subs.extend(args.iter());
            }
            ExprKind::NullsafeDynamicMethodCall {
                object,
                method,
                args,
            } => {
                subs.push(object);
                subs.push(method);
                subs.extend(args.iter());
            }
            ExprKind::BufferNew { len, .. } => subs.push(len),
            ExprKind::ObjectClassName { object } => subs.push(object),
            ExprKind::Yield { key, value } => {
                if let Some(key) = key {
                    subs.push(key);
                }
                if let Some(value) = value {
                    subs.push(value);
                }
            }
            // A nested closure body is a separate function: its calls are not this body's
            // self-calls. Every leaf variant (literals, variables, `This`, static accesses...)
            // holds no sub-expression.
            _ => {}
        }
        subs.into_iter()
            .any(|sub| self.expr_contains_call_to_current_body(sub))
    }

    /// Returns true when `expr` calls the function or method whose body is being checked.
    fn is_call_to_current_body(&self, expr: &Expr) -> bool {
        let is_current_method = |method: &str| {
            self.current_method
                .as_deref()
                .is_some_and(|current| current == php_symbol_key(method))
        };
        match &expr.kind {
            ExprKind::FunctionCall { name, .. } => self
                .current_function
                .as_deref()
                .is_some_and(|current| php_symbol_key(current) == php_symbol_key(name.as_str())),
            ExprKind::MethodCall { object, method, .. } => {
                matches!(object.kind, ExprKind::This) && is_current_method(method)
            }
            ExprKind::StaticMethodCall {
                receiver: StaticReceiver::Self_ | StaticReceiver::Static,
                method,
                ..
            } => is_current_method(method),
            _ => false,
        }
    }

    /// Unions two inferred parameter types for call-site specialization: identical
    /// types stay, `Void`/`Never` are absorbed by the other type, and any genuine
    /// disagreement widens to `Mixed`. Like `wider_type`, this preserves the distinction between
    /// scalar tags, so a parameter called with both an int and a string is `Mixed`
    /// (boxed) rather than collapsed to one type and mis-tagged at runtime.
    pub(crate) fn union_param_type(a: &PhpType, b: &PhpType) -> PhpType {
        match (a, b) {
            _ if a == b => a.clone(),
            // Under the tagged null representation a null call-site argument makes the
            // parameter genuinely nullable: widen scalar params to int|null instead of
            // riding null in as the in-band sentinel of a plain Int.
            (PhpType::Void, PhpType::Int) | (PhpType::Int, PhpType::Void)
                if crate::codegen::sentinels::null_repr_is_tagged() =>
            {
                PhpType::Union(vec![PhpType::Int, PhpType::Void])
            }
            (PhpType::Void | PhpType::Never, other) | (other, PhpType::Void | PhpType::Never) => {
                other.clone()
            }
            // An object parameter called with various concrete subtypes keeps its
            // object type (e.g. a `Throwable` param invoked with a concrete
            // exception) instead of widening to `Mixed`, which would break
            // object-typed dispatch (`Fiber::throw` / `Generator::throw`).
            (PhpType::Object(_), PhpType::Object(_)) => a.clone(),
            (PhpType::Array(left), PhpType::Array(right)) => {
                PhpType::Array(Box::new(Self::union_array_payload_type(left, right)))
            }
            (
                PhpType::AssocArray {
                    key: left_key,
                    value: left_value,
                },
                PhpType::AssocArray {
                    key: right_key,
                    value: right_value,
                },
            ) => PhpType::AssocArray {
                key: Box::new(Self::union_array_payload_type(left_key, right_key)),
                value: Box::new(Self::union_array_payload_type(left_value, right_value)),
            },
            _ => PhpType::Mixed,
        }
    }

    /// Joins one indexed/associative array payload position without discarding container shape.
    fn union_array_payload_type(left: &PhpType, right: &PhpType) -> PhpType {
        if left == right || left.codegen_repr() == right.codegen_repr() {
            return left.clone();
        }
        match (left, right) {
            (PhpType::Never, other) | (other, PhpType::Never) => other.clone(),
            // Pointers and `null` share the pointer word, so `[null]` passed to an
            // `array<?ptr<T>>` keeps pointer storage instead of boxing every element.
            _ => crate::types::merge_pointer_elements(left, right).unwrap_or(PhpType::Mixed),
        }
    }
}
