//! Purpose:
//! Binds a value stored into a declared `int`, `float`, `string` or `bool` local with PHP's
//! parameter rule, the contract the checker applies to the same store
//! (`Checker::bind_declared_scalar_local`).
//!
//! Called from:
//! - `crate::ir_lower::stmt::typed_foreach::lower_typed_assign` (declarations).
//! - `crate::ir_lower::stmt::local_assignments::contextualize_local_assignment` and
//!   `crate::ir_lower::expr::assignments` (reassignments of a declared local).
//!
//! Key details:
//! - A declaration always binds; a later store binds exactly where the checker decided it does
//!   (`LoweringContext::declared_scalar_store`, from `CheckResult::typed_scalar_store_sites`),
//!   so a declaration in a branch that did not run constrains nothing after it.
//! - A literal the parameter rule decides at compile time is rewritten before lowering
//!   (`int $t = "42";` stores `42`); the checker already refused every other literal.
//! - A concrete scalar takes the total conversion a parameter takes (`(string)`, `(bool)`,
//!   int to float, bool to int); the fallible ones are checker errors.
//! - A boxed `mixed` or union value at a site the checker recorded is checked by one
//!   `ScalarParamGuard`, coercive or `strict_types` like the file, whose refusal throws the
//!   complete `TypeError: Typed local $t expects T` that `eval()` raises. A box the checker
//!   proved scalar is converted without the check.
//! - Overflowed integer arithmetic into an `int` local is narrowed before this binding by
//!   `narrow_checked_integer_for_int_local`, which keeps the scalar fast path.

use crate::ir::{IrHeapKind, IrType};
use crate::ir_lower::context::{LoweredValue, LoweringContext};
use crate::parser::ast::Expr;
use crate::span::Span;
use crate::types::PhpType;

/// Returns whether a store into a local declared `ty` binds with the scalar parameter rule.
fn binds_like_scalar_param(ty: &PhpType) -> bool {
    matches!(ty, PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool)
}

/// Returns the literal a store into a local declared `declared` binds instead of `value`.
///
/// `None` keeps `value`: it is no literal, its type already matches, or its binding is a
/// value-level conversion that [`bind_declared_scalar_local`] applies after lowering.
pub(crate) fn declared_scalar_literal(declared: &PhpType, value: &Expr) -> Option<Expr> {
    if !binds_like_scalar_param(declared) {
        return None;
    }
    crate::types::param_binding::rewrite_literal_param_binding(declared, value)
}

/// Converts `lowered`, stored into the local `$name` declared `declared`, to its declared
/// type with the scalar parameter rule.
///
/// `source` is the stored expression's span, the key under which the checker recorded a
/// boxed value that needs the runtime check.
pub(crate) fn bind_declared_scalar_local(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    declared: &PhpType,
    source: Span,
    lowered: LoweredValue,
    span: Span,
) -> LoweredValue {
    let actual = ctx.builder.value_php_type(lowered.value).codegen_repr();
    if !binds_like_scalar_param(declared) || actual == *declared {
        return lowered;
    }
    let boxed = matches!(lowered.ir_type, IrType::Heap(IrHeapKind::Mixed | IrHeapKind::Union));
    if boxed && ctx.scalar_guard_arg_sites.contains(&source) {
        let message = format!(
            "Typed local ${name} expects {}",
            crate::types::diagnostic_names::php_type_name(declared),
        );
        let converted = crate::ir_lower::expr::emit_scalar_guard(
            ctx, lowered, declared, &message, "", span,
            crate::ir_lower::expr::ScalarGuardEmit {
                release_on_refusal: true,
                also_release: Vec::new(),
                diagnostic_span: span,
                complete: true,
                dispatch_receiver: None,
                integral_float_binds: false,
            },
        );
        // `int` and `float` yield the converted scalar; `string` and `bool` convert the
        // accepted box below, which releases an owned temporary box.
        if let Some(converted) = converted {
            return converted;
        }
    }
    match declared {
        PhpType::Int => super::instanceof_coercions::coerce_to_int_at_span(ctx, lowered, Some(span)),
        PhpType::Float => super::instanceof_coercions::coerce_to_float_at_span(ctx, lowered, Some(span)),
        PhpType::Str => super::instanceof_coercions::coerce_to_string_at_span(ctx, lowered, Some(span)),
        _ => super::lower_truthy_bool(ctx, lowered, Some(span)),
    }
}
