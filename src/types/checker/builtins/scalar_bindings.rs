//! Purpose:
//! Records the builtin arguments that EIR lowering binds at run time by PHP's internal-function
//! parameter rules, so a call that can throw `TypeError` or warn is not treated as pure.
//!
//! Called from:
//! - `Checker::check_builtin()`, once a registry builtin's arguments were type-checked.
//!
//! Key details:
//! - The decision is `types::builtin_param_binding`, which lowering applies to the same span.
//! - A checker hook infers its own arguments. Inferring one that contains a call again would
//!   double the work at every nesting level, so such an argument uses the type already known for
//!   a builtin call, or is recorded: an extra record only keeps the call observable, because lowering
//!   still decides from the value's type.

use crate::builtins::registry::BuiltinDef;
use crate::parser::ast::{BinOp, Expr, ExprKind};
use crate::types::builtin_param_binding::{bound_scalar_param, scalar_binding_needed};
use crate::types::{PhpType, TypeEnv};

use super::Checker;

impl Checker {
    /// Records every argument of a call to `def` that its scalar parameter checks at run time.
    ///
    /// `args` are the planned arguments in parameter order and `arg_types` their inferred types
    /// when the caller has them.
    pub(super) fn record_builtin_scalar_bindings(
        &mut self,
        def: &BuiltinDef,
        args: &[Expr],
        arg_types: Option<&[PhpType]>,
        env: &TypeEnv,
    ) {
        if crate::strict_php::is_internal_source() {
            return;
        }
        for (position, arg) in args.iter().enumerate() {
            if let ExprKind::Spread(source) = &arg.kind {
                // The unpacked elements are checked from their values.
                if (position..def.params.len()).any(|index| bound_scalar_param(def, index).is_some()) {
                    self.record_builtin_binding_site(source.span);
                }
                return;
            }
            let (index, value) = match &arg.kind {
                ExprKind::NamedArg { name, value } => {
                    match def.params.iter().position(|(param, _)| param == name) {
                        Some(index) => (index, value.as_ref()),
                        None => continue,
                    }
                }
                _ => (position, arg),
            };
            let Some(declared) = bound_scalar_param(def, index) else { continue };
            let actual = match arg_types.and_then(|types| types.get(position)) {
                Some(ty) => Some(ty.clone()),
                None => self.known_argument_type(value, env),
            };
            let actual = self.arithmetic_result_type(value, env).or(actual);
            if actual.is_none_or(|ty| scalar_binding_needed(&declared, &ty, self.strict_types)) {
                self.record_builtin_binding_site(value.span);
            }
        }
    }

    /// Records one argument span. An argument the compiler built (a synthesized default, the body
    /// of an injected class) has no source position and is skipped.
    fn record_builtin_binding_site(&mut self, span: crate::span::Span) {
        if span.is_from_source() {
            self.record_scalar_guard_arg_site(span);
        }
    }

    /// Returns the type of an argument a checker hook already inferred, or `None` when finding it
    /// would repeat the inference of a nested call.
    fn known_argument_type(&mut self, arg: &Expr, env: &TypeEnv) -> Option<PhpType> {
        if matches!(arg.kind, ExprKind::FunctionCall { .. }) {
            return self.builtin_call_types.get(&arg.span).cloned();
        }
        if is_call_free(arg) { self.infer_type(arg, env).ok() } else { None }
    }

    /// Returns the type an arithmetic argument binds as, or `None` for any other argument.
    ///
    /// The checker types `$a + $b` as `mixed` because an overflow yields a `float`, but the
    /// result is a number either way and never the `null` or array a check looks for. Integer
    /// arithmetic binds as `int`, as it does for a user function's parameter.
    fn arithmetic_result_type(&mut self, arg: &Expr, env: &TypeEnv) -> Option<PhpType> {
        let ExprKind::BinaryOp { left, op, right } = &arg.kind else { return None };
        if !matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul)
            || !is_call_free(left)
            || !is_call_free(right)
        {
            return None;
        }
        let left = self.infer_type(left, env).ok()?;
        let right = self.infer_type(right, env).ok()?;
        let integer = |ty: &PhpType| matches!(ty, PhpType::Int | PhpType::Bool | PhpType::False);
        (integer(&left) && integer(&right)).then_some(PhpType::Int)
    }
}

/// Whether inferring `expr` is cheap: it is built from literals, variables, reads and operators
/// only.
fn is_call_free(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Variable(_)
        | ExprKind::This
        | ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::ConstRef(_) => true,
        ExprKind::Negate(inner) | ExprKind::Not(inner) | ExprKind::Cast { expr: inner, .. } => {
            is_call_free(inner)
        }
        ExprKind::PropertyAccess { object, .. } => is_call_free(object),
        ExprKind::ArrayAccess { array, index } => is_call_free(array) && is_call_free(index),
        ExprKind::BinaryOp { left, right, .. } => is_call_free(left) && is_call_free(right),
        _ => false,
    }
}
