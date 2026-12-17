//! Purpose:
//! Normalizes the lowered operand count of `preg_match()` / `preg_match_all()` calls to
//! the form the source selected, so the backend chooses its helper from the operand
//! count alone.
//!
//! Called from:
//! - `crate::ir_lower::expr::array_builtin_args::lower_builtin_call_args()`.
//!
//! Key details:
//! - `preg_match_uses_boxed_capture()` is the single source-level predicate for
//!   `preg_match()`: when `$flags` or `$offset` is passed, or `$matches` is captured from a
//!   pattern that may report a `(*MARK:name)`, `$matches` is `array<mixed>` and the call
//!   carries all five operands (padded with PHP's `0` defaults); otherwise it is
//!   `array<string>` and the call carries at most three.
//! - Named-argument planning may materialize the `$flags`/`$offset` defaults for a call
//!   that never passed them; those trailing constants are dropped here. A spread that
//!   selected the extended form but supplied fewer operands is padded with PHP's `0`
//!   defaults.
//! - `preg_match_all()` follows `uses_extended_capture()`: the three-operand form is the typed
//!   `array<array<string>>` capture, and a call that passes `$flags` or `$offset` always
//!   carries `$flags`. One that never passed `$offset` drops a materialized default so
//!   count-only calls keep the count helper.
//! - A pattern that declares a named capture group or may report a `MARK` makes the runtime
//!   build a hash-backed matrix with boxed Mixed cells. Those three-operand calls carry an
//!   explicit zero `$flags` operand so the backend stores the boxed matrix instead of
//!   unboxing it into typed rows.

use super::*;

/// Returns `preg_match()` / `preg_match_all()` operands trimmed or padded to the source form.
pub(super) fn normalize_operands(
    ctx: &mut LoweringContext<'_, '_>,
    canonical: &str,
    args: &[Expr],
    mut operands: Vec<crate::ir::ValueId>,
) -> Vec<crate::ir::ValueId> {
    let span = args.first().map_or_else(Span::dummy, |arg| arg.span);
    if canonical == "preg_match_all" {
        let extended = crate::builtins::preg_match_uses_extended_capture(args);
        if !extended {
            operands.truncate(3);
            // A named capture group or a pattern that may report a `MARK` makes the helper
            // build a hash-backed matrix with boxed cells: carry an explicit zero `$flags`
            // operand so the backend stores it boxed instead of unboxing typed rows.
            let typed_matrix = crate::builtins::preg_capture_output_type(canonical, args)
                .is_some_and(|ty| crate::builtins::is_preg_capture_matrix(&ty));
            if !typed_matrix && operands.len() == 3 {
                operands.push(const_zero(ctx, span));
            }
            return operands;
        }
        if !crate::builtins::preg_passes_parameter_from(args, &["offset"], 4) {
            operands.truncate(4);
        }
        if operands.len() == 3 {
            // The backend reads a three-operand call as the typed capture form.
            operands.push(const_zero(ctx, span));
        }
        return operands;
    }
    if canonical != "preg_match" || operands.len() < 2 {
        return operands;
    }
    if !crate::builtins::preg_match_uses_boxed_capture(args) {
        operands.truncate(3);
        return operands;
    }
    if operands.len() == 2 {
        let matches = ctx
            .builder
            .emit_with_effects(
                Op::ConstNull,
                Vec::new(),
                None,
                IrType::I64,
                PhpType::Void,
                Ownership::NonHeap,
                Op::ConstNull.default_effects(),
                Some(span),
            )
            .expect("const_null produces a value");
        operands.push(matches);
    }
    while operands.len() < 5 {
        operands.push(const_zero(ctx, span));
    }
    operands
}

/// Emits the integer `0` PHP uses for an omitted `$flags` or `$offset`.
fn const_zero(ctx: &mut LoweringContext<'_, '_>, span: Span) -> crate::ir::ValueId {
    ctx.builder
        .emit_with_effects(
            Op::ConstI64,
            Vec::new(),
            Some(Immediate::I64(0)),
            IrType::I64,
            PhpType::Int,
            Ownership::NonHeap,
            Op::ConstI64.default_effects(),
            Some(span),
        )
        .expect("const_i64 produces a value")
}
