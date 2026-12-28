//! Purpose:
//! Collects the arguments a run-time unpack leaves for a user callee's by-value `T ...$rest`,
//! and checks each one against the declared element type.
//!
//! Called from:
//! - `dynamic_spreads::bind_boxed_spread_args()`, which binds the fixed parameters itself.
//!
//! Key details:
//! - Only a callee the checker keyed (`types::checker::callables::keyed_callable_tail`) is
//!   accepted: its collector is passed as `array<mixed>`, which may hold a hash at run time.
//! - PHP lists the positional arguments first and the unknown names after them, whatever the
//!   order they were bound in (`f(...['q' => 1], ...[2])`), so names wait in their own slot.
//! - Elements are checked after every fixed parameter. The error names the implementation the
//!   receiver's runtime class selects, whose element type may be wider than the called one.
//! - Both slots stay published as call operands until the operand owns its own reference, so a
//!   throwing check, conversion or duplicate name releases them.

use super::*;
use super::dynamic_spreads::{initialize_owned_slot, require_expression, retire_slot};
use super::enum_argument_guards::{
    bind_collected_variadic_elements, concat, VariadicElementError,
};
use super::scalar_param_guards::{selected_implementation, SelectedImplementation};

/// The published slots of one call's variadic arguments, both exact `array`s.
pub(super) struct SourceVariadic {
    /// Positional arguments; the names join them once every argument is bound.
    collected: String,
    /// Arguments whose name matches no parameter.
    names: String,
}

/// Returns whether the callee's by-value variadic can receive names only known at run time.
///
/// `function` is a function's canonical name, or empty for the method `description` names. A
/// description without a class is a method called on a receiver of unknown class, through the
/// signature every class declaring it shares.
pub(super) fn collects_run_time_keys(
    ctx: &LoweringContext<'_, '_>,
    sig: &FunctionSig,
    function: &str,
    description: Option<&str>,
) -> bool {
    use crate::ir_lower::keyed_variadic_closures::{contains_function, contains_method};
    if sig.variadic.is_none()
        || crate::func_args::sig_collects_surplus_args(sig)
        || !crate::types::signatures::variadic_storage_accepts_named_entries(sig)
    {
        return false;
    }
    if !function.is_empty() {
        return contains_function(function);
    }
    let Some(description) = description else { return false };
    if let Some((class, method)) = description.rsplit_once("::") {
        return contains_method(class, method);
    }
    let method = php_symbol_key(description);
    let mut declaring = ctx.classes.iter()
        .filter(|(_, info)| info.methods.contains_key(&method))
        .peekable();
    declaring.peek().is_some() && declaring.all(|(class, _)| contains_method(class, &method))
}

impl SourceVariadic {
    /// Creates both slots, empty.
    pub(super) fn publish(ctx: &mut LoweringContext<'_, '_>, span: Span) -> Self {
        let mut empty = || initialize_owned_slot(
            ctx, PhpType::php_array(), &Expr::new(ExprKind::ArrayLiteral(Vec::new()), span),
        );
        Self { collected: empty(), names: empty() }
    }

    /// Appends the positional argument held by the local `value`.
    pub(super) fn bind_positional(&self, ctx: &mut LoweringContext<'_, '_>, value: &str, span: Span) {
        crate::ir_lower::stmt::lower_stmt(ctx, &Stmt::new(StmtKind::ArrayPush {
            array: self.collected.clone(),
            value: variable(value, span),
        }, span));
    }

    /// Adds the argument held by the local `value` under the name `key`, which PHP accepts once.
    pub(super) fn bind_name(
        &self,
        ctx: &mut LoweringContext<'_, '_>,
        key: &Expr,
        value: &str,
        span: Span,
    ) {
        let bound = Expr::new(ExprKind::FunctionCall {
            name: Name::unqualified("array_key_exists"),
            args: vec![key.clone(), variable(&self.names, span)],
        }, span);
        let free = lower_expr(ctx, &Expr::new(ExprKind::Not(Box::new(bound)), span));
        let message = concat(
            concat(Expr::string_lit("Named parameter $"), key.clone(), span),
            Expr::string_lit(" overwrites previous argument"),
            span,
        );
        require_expression(ctx, free, "Error", message, span);
        crate::ir_lower::stmt::lower_stmt(ctx, &Stmt::new(StmtKind::ArrayAssign {
            array: self.names.clone(),
            index: key.clone(),
            value: variable(value, span),
        }, span));
    }

    /// Moves the names behind the positional arguments, then checks and converts every element
    /// as the implementation the call selects declares it. `fixed` is the number of parameters
    /// before the variadic.
    pub(super) fn merge_and_check(
        &self,
        ctx: &mut LoweringContext<'_, '_>,
        sig: &FunctionSig,
        function: &str,
        fixed: usize,
        span: Span,
    ) {
        let key = ctx.declare_hidden_temp(PhpType::Mixed);
        let value = ctx.declare_hidden_temp(PhpType::Mixed);
        crate::ir_lower::stmt::lower_stmt(ctx, &Stmt::new(StmtKind::Foreach {
            array: variable(&self.names, span),
            key_var: Some(key.clone()),
            value_var: value.clone(),
            value_by_ref: false,
            body: vec![Stmt::new(StmtKind::ArrayAssign {
                array: self.collected.clone(),
                index: variable(&key, span),
                value: variable(&value, span),
            }, span)],
        }, span));
        let description = ctx.call_description.clone().unwrap_or_else(|| function.to_string());
        let line = ctx.call_site_span.unwrap_or(span).line;
        let suffix = format!(
            " given, called in {} on line {line}", ctx.source_path().unwrap_or("unknown"),
        );
        let element = |sig: &FunctionSig| {
            crate::types::signatures::variadic_source_element_type_expr(sig)
                .map(crate::ir_lower::context::type_expr_to_php_type)
        };
        let check = |ctx: &mut LoweringContext<'_, '_>, callee: &str, label: &str, element: Option<PhpType>| {
            let Some(element) = element else { return };
            let error = VariadicElementError {
                callee: Expr::string_lit(label), suffix: suffix.clone(),
            };
            bind_collected_variadic_elements(ctx, callee, &error, fixed + 1, &self.collected, &element);
        };
        let label = super::scalar_param_guards::guard_callee_label(ctx, &description);
        let selection = selected_implementation(ctx, &description, span, |left, right| {
            element(left) == element(right)
        });
        let (selected_class, implementations) = match selection {
            SelectedImplementation::ByClass(class, implementations) => (class, implementations),
            SelectedImplementation::Described => {
                check(ctx, &description, &label, element(sig));
                return;
            }
            // The callee checks and converts a scalar element itself on entry, under its own name.
            SelectedImplementation::Unknown => return,
        };
        // One branch per implementation; a class no branch names runs the called method.
        let done = ctx.builder.create_named_block("spread.variadic.checked", Vec::new());
        for implementation in implementations {
            let class_matches = implementation.classes.iter().map(|class| {
                Expr::new(ExprKind::BinaryOp {
                    left: Box::new(selected_class.clone()), op: BinOp::StrictEq,
                    right: Box::new(Expr::string_lit(class)),
                }, span)
            }).reduce(|left, right| Expr::new(ExprKind::BinaryOp {
                left: Box::new(left), op: BinOp::Or, right: Box::new(right),
            }, span)).expect("an implementation has a class");
            let class_matches = lower_expr(ctx, &class_matches);
            let selected = ctx.builder.create_named_block("spread.variadic.selected", Vec::new());
            let other = ctx.builder.create_named_block("spread.variadic.other", Vec::new());
            ctx.builder.terminate(Terminator::CondBr {
                cond: class_matches.value,
                then_target: selected, then_args: Vec::new(),
                else_target: other, else_args: Vec::new(),
            });
            ctx.builder.position_at_end(selected);
            check(
                ctx, &implementation.description, &implementation.label, element(&implementation.signature),
            );
            ctx.builder.terminate(Terminator::Br { target: done, args: Vec::new() });
            ctx.builder.position_at_end(other);
        }
        check(ctx, &description, &label, element(sig));
        ctx.builder.terminate(Terminator::Br { target: done, args: Vec::new() });
        ctx.builder.position_at_end(done);
    }

    /// Returns the collected arguments in the callee's `array<mixed>` storage, owned.
    pub(super) fn operand(&self, ctx: &mut LoweringContext<'_, '_>, span: Span) -> LoweredValue {
        let storage = crate::types::signatures::descriptor_variadic_container();
        let collected = ctx.load_local(&self.collected, Some(span));
        ctx.emit_owned_value(
            Op::MixedUnbox, vec![collected.value], None, storage.clone(),
            Op::mixed_unbox_effects(&storage), Some(span),
        )
    }

    /// Releases both slots, the latest published first.
    pub(super) fn retire(&self, ctx: &mut LoweringContext<'_, '_>, span: Span) {
        retire_slot(ctx, &self.names, span);
        retire_slot(ctx, &self.collected, span);
    }
}

/// Reads a compiler-owned local.
fn variable(name: &str, span: Span) -> Expr {
    Expr::new(ExprKind::Variable(name.to_string()), span)
}
