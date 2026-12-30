//! Purpose:
//! Finds the locals that carry an array element read to a place where a missing element's `null`
//! shows, and boxes the stores that fill them: `$x = @$floats[7]; var_dump($x);`.
//!
//! Called from:
//! - `crate::types::checker::mixed_storage_scan`, whose body walk reports every node here.
//! - Local assignment checking (`missing_element_store_type`) and `return` checking
//!   (`element_read_loses_missing_null`).
//!
//! Key details:
//! - `crate::types::null_reads` decides which positions tell `null` from zero. A local read only
//!   by ordering, truth tests or numeric parameters keeps its raw slot.
//! - A local read by integer arithmetic, stored in an element or returned untyped is boxed only
//!   when a read under `@` fills it, so an ordinary numeric loop never pays for the box.
//! - A local with any other write shape (a reference, `++`, a compound assignment, `global`) keeps
//!   its typed slot, because that storage has a contract of its own.
//! - A boxed store is filed in `mixed_storage_store_sites`, which lowering reads.

use crate::parser::ast::{ArrayEntry, Expr, ExprKind, Stmt, StmtKind};
use crate::span::Span;
use crate::types::null_reads::{
    argument_observes_null, arithmetic_keeps_int, cast_observes_null, comparison_observes_null,
    element_is_unboxed_scalar, element_loses_missing_null, is_suppressed_element_read,
    parameter_observes_null, peel_read,
};
use crate::types::{PhpType, TypeEnv};

use super::mixed_storage_scan::{record_element_stored, record_int_arithmetic, record_null_observed, Facts};
use super::Checker;

impl Checker {
    /// Returns whether `value` reads an `array<float>`/`array<bool>` element, whose unboxed read
    /// answers zero or `false` for a missing key.
    ///
    /// The array's element type decides, as it does in lowering. The read's own type can already
    /// be nullable here (a checked key such as `$n + 5`) while the read itself stays raw.
    pub(crate) fn element_read_loses_missing_null(&mut self, value: &Expr, env: &TypeEnv) -> bool {
        self.read_element_type(value, env).is_some_and(|element| element_loses_missing_null(&element))
    }

    /// Returns whether `value` is `@$a[$k]` over unboxed scalar elements. Where the value is
    /// stored or returned without a declared type, that read is `mixed` so a miss stays `null`.
    pub(crate) fn suppressed_read_is_nullable(&mut self, value: &Expr, env: &TypeEnv) -> bool {
        is_suppressed_element_read(value)
            && self.read_element_type(value, env).is_some_and(|element| element_is_unboxed_scalar(&element))
    }

    /// Returns `mixed` for an arithmetic operand `@$floats[$k]` whose missing `null` would keep
    /// the result an int. Beside a float the result is a float either way, so the read stays raw.
    pub(crate) fn arithmetic_operand_type(
        &mut self,
        operand: &Expr,
        ty: PhpType,
        other: Option<(&Expr, &PhpType)>,
        env: &TypeEnv,
    ) -> PhpType {
        if !self.is_suppressed_float_read(operand, env) {
            return ty;
        }
        let beside_float = other.is_some_and(|(other, other_ty)| {
            *other_ty == PhpType::Float && !self.is_suppressed_float_read(other, env)
        });
        if beside_float { ty } else { PhpType::Mixed }
    }

    /// Returns whether `value` is `@$floats[$k]`.
    fn is_suppressed_float_read(&mut self, value: &Expr, env: &TypeEnv) -> bool {
        is_suppressed_element_read(value)
            && self.read_element_type(value, env)
                .is_some_and(|element| element.codegen_repr() == PhpType::Float)
    }

    /// Returns the element type of the array `value` reads from, looking through `@`.
    fn read_element_type(&mut self, value: &Expr, env: &TypeEnv) -> Option<PhpType> {
        let ExprKind::ArrayAccess { array, .. } = &peel_read(value).kind else {
            return None;
        };
        match self.infer_type(array, env) {
            Ok(PhpType::Array(element) | PhpType::AssocArray { value: element, .. }) => Some(*element),
            _ => None,
        }
    }

    /// Returns `mixed` for a store of such an element into a local whose `null` shows later, and
    /// files the store site so lowering boxes the read. Any other store keeps its own type.
    ///
    /// A site filed by a superseded walk of this body was already dropped by the body's scan.
    pub(crate) fn missing_element_store_type(
        &mut self,
        name: &str,
        value: &Expr,
        span: Span,
        env: &TypeEnv,
    ) -> Option<PhpType> {
        let stores_nullable = self.suppressed_stored_locals.contains(name)
            && self.suppressed_read_is_nullable(value, env);
        if !(stores_nullable || self.null_observed_element_locals.contains(name))
            || !span.identifies_a_node()
            || self.typed_local_names.contains_key(name)
            || self.active_globals.contains(name)
            || self.static_local_names.contains(name)
            || self.top_level_binding_is_program_global(name)
            || !(stores_nullable || self.element_read_loses_missing_null(value, env))
        {
            return None;
        }
        // A binding that cannot absorb a boxed value keeps its typed store.
        if env.get(name).is_some_and(|existing| {
            self.merged_assignment_type(existing, &PhpType::Mixed) != Some(PhpType::Mixed)
        }) {
            return None;
        }
        self.mixed_storage_store_sites.entry(span).or_default().insert(name.to_string());
        Some(PhpType::Mixed)
    }
}

/// Reports `expr` as a null-observing read when it is a bare local.
fn observe(expr: &Expr, facts: &mut Facts) {
    if let ExprKind::Variable(name) = &peel_read(expr).kind {
        record_null_observed(facts, name);
    }
}

/// Reports `expr` as stored in an element or returned untyped when it is a bare local.
fn stored(expr: &Expr, facts: &mut Facts) {
    if let ExprKind::Variable(name) = &peel_read(expr).kind {
        record_element_stored(facts, name);
    }
}

/// Reports `operand` as an operand of integer-keeping arithmetic when it is a bare local.
fn arithmetic(operand: &Expr, other: Option<&Expr>, facts: &mut Facts) {
    if other.is_some_and(|other| matches!(other.kind, ExprKind::FloatLiteral(_))) {
        return;
    }
    if let ExprKind::Variable(name) = &peel_read(operand).kind {
        record_int_arithmetic(facts, name);
    }
}

/// Reports the locals a statement reads directly where `null` shows.
pub(super) fn observe_stmt(stmt: &Stmt, facts: &mut Facts) {
    match &stmt.kind {
        StmtKind::Echo(value) => observe(value, facts),
        StmtKind::Return(Some(value)) if !crate::optimize::active_return_is_declared_scalar() => {
            observe(value, facts);
            if crate::optimize::active_return_is_undeclared() {
                stored(value, facts);
            }
        }
        StmtKind::ArrayAssign { value, .. }
        | StmtKind::NestedArrayAssign { value, .. }
        | StmtKind::ArrayPush { value, .. }
        | StmtKind::PropertyArrayPush { value, .. }
        | StmtKind::PropertyArrayAssign { value, .. }
        | StmtKind::StaticPropertyArrayPush { value, .. }
        | StmtKind::StaticPropertyArrayAssign { value, .. } => stored(value, facts),
        _ => {}
    }
}

/// Reports the locals an expression reads directly where `null` shows.
pub(super) fn observe_expr(checker: &Checker, expr: &Expr, facts: &mut Facts) {
    match &expr.kind {
        ExprKind::Print(value) => observe(value, facts),
        ExprKind::Cast { target, expr: value } if cast_observes_null(target) => observe(value, facts),
        ExprKind::NullCoalesce { value, .. } => observe(value, facts),
        ExprKind::Match { subject, .. } => observe(subject, facts),
        ExprKind::BinaryOp { left, op: crate::parser::ast::BinOp::Concat, right } => {
            observe(left, facts);
            observe(right, facts);
        }
        ExprKind::ArrayLiteral(items) => items.iter().for_each(|item| stored(item, facts)),
        ExprKind::ArrayLiteralAssoc(pairs) => pairs.iter().for_each(|(_, value)| stored(value, facts)),
        ExprKind::ArrayLiteralMixed(entries) => {
            for entry in entries {
                if let ArrayEntry::Keyed(_, value) | ArrayEntry::Value(value) = entry {
                    stored(value, facts);
                }
            }
        }
        ExprKind::Negate(inner) => arithmetic(inner, None, facts),
        ExprKind::BinaryOp { left, op, right } if arithmetic_keeps_int(op) => {
            arithmetic(left, Some(right), facts);
            arithmetic(right, Some(left), facts);
        }
        ExprKind::BinaryOp { left, op, right } => {
            if comparison_observes_null(op, right) {
                observe(left, facts);
            }
            if comparison_observes_null(op, left) {
                observe(right, facts);
            }
        }
        ExprKind::FunctionCall { name, args } => {
            let raw = name.as_str().trim_start_matches('\\');
            for (index, arg) in args.iter().enumerate() {
                if argument_may_observe_null(checker, raw, index) {
                    observe(arg, facts);
                }
            }
        }
        _ => {}
    }
}

/// Returns whether argument `index` of a call to `name` can tell `null` from zero.
///
/// A user function answers from its declaration, since its body may not be checked yet.
fn argument_may_observe_null(checker: &Checker, name: &str, index: usize) -> bool {
    if let Some(decl) = checker.fn_decls.get(name) {
        return decl.param_types.get(index).and_then(Option::as_ref).is_none_or(|hint| {
            checker.resolve_type_expr(hint, Span::dummy())
                .is_ok_and(|ty| parameter_observes_null(&ty))
        });
    }
    argument_observes_null(name, crate::builtins::registry::function_sig(name).as_ref(), index)
}
