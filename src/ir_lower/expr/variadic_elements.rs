//! Purpose:
//! Binds collected arguments to a variadic parameter's declared scalar element type when the
//! collector stores boxed values.
//!
//! Called from:
//! - `crate::ir_lower::expr::variadic_args`, `named_spreads` and `dynamic_spreads`, which collect
//!   the arguments and mark a collector that still has to be checked.
//! - `call_arg_coercion::coerce_operands_to_params_with_checks`, which binds a marked collector
//!   once every regular parameter is bound.
//!
//! Key details:
//! - A collector that can receive string keys is `array<mixed>` whatever its declaration says
//!   (`crate::types::signatures::descriptor_variadic_container`), so storage no longer converts
//!   an element: `float ...$xs` called with `1` must still collect `1.0`.
//! - PHP evaluates every argument, binds the regular parameters, then checks the collected ones
//!   in order. Collecting therefore stores raw values, and one pass over the finished collector
//!   checks and converts them.
//! - A `TypeError` numbers a positional element by its place and every named one by the first
//!   place after the positional ones, as PHP does.

use super::dynamic_spreads::{
    branch, conditional, initialize_owned_slot, initialize_slot, retire_slot,
};
use super::*;
use crate::parser::ast::CastType;

/// Prepares one collected argument for `sig`'s variadic, reporting whether it must still be
/// checked by [`bind_collected_elements`].
///
/// A value whose static type the declaration names is already bound, and an int widens to a
/// float-only declaration here because that conversion is unobservable. Everything else waits.
pub(super) fn stage_variadic_element(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    value: LoweredValue,
    span: Span,
) -> (LoweredValue, bool) {
    let Some(declared) = boxed_collector_scalar(sig) else {
        return (value, false);
    };
    let members = strict_accepted_scalar_members(&declared);
    let source = ctx.builder.value_php_type(value.value).codegen_repr();
    if members.contains(&source) {
        return (value, false);
    }
    if source == PhpType::Int && members.contains(&PhpType::Float) {
        return (coerce_to_float_at_span(ctx, value, Some(span)), false);
    }
    (value, true)
}

/// Records that `collector` holds elements [`bind_collected_elements`] must check.
pub(super) fn mark_unbound_elements(
    ctx: &mut LoweringContext<'_, '_>,
    collector: LoweredValue,
    unbound: bool,
) -> LoweredValue {
    if unbound {
        ctx.unbound_variadic_collectors.insert(collector.value);
    }
    collector
}

/// Checks and converts every element of a marked collector, returning the bound collector.
///
/// The result keeps the source's shape, a list or a hash, and its keys. The source is consumed
/// when the caller owned it; a published one stays with its owner.
pub(super) fn bind_collected_elements(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    collector: LoweredValue,
    span: Span,
) -> LoweredValue {
    let Some(declared) = boxed_collector_scalar(sig) else {
        return collector;
    };
    let ty = ctx.builder.value_php_type(collector.value);
    let is_list = matches!(ty, PhpType::Array(_));
    let owned = if ctx.value_is_owning_temporary(collector) {
        collector
    } else {
        crate::ir_lower::ownership::acquire_if_refcounted(ctx, collector, Some(span))
    };
    let source_owner = publish_constructed_container(ctx, owned, span);
    let new_op = if is_list { Op::ArrayNew } else { Op::HashNew };
    let bound = ctx.emit_value(new_op, Vec::new(), Some(Immediate::Capacity(4)), ty.clone(),
        new_op.default_effects(), Some(span));
    let bound_owner = publish_constructed_container(ctx, bound, span);
    let null = Expr::new(ExprKind::Null, span);
    let key_slot = initialize_owned_slot(ctx, PhpType::Mixed, &null);
    let value_slot = initialize_owned_slot(ctx, PhpType::Mixed, &null);
    let first = crate::types::call_args::regular_param_count(sig) as i64 + 1;
    let position = initialize_slot(ctx, PhpType::Int, &Expr::new(ExprKind::IntLiteral(first), span));

    let source = load_published_container(ctx, source_owner, ty.clone(), span);
    let (iterator, iterator_owner, _) = ctx.emit_iter_start(source, false, span);
    let header = ctx.builder.create_named_block("variadic.bind.next", Vec::new());
    let body = ctx.builder.create_named_block("variadic.bind.body", Vec::new());
    let exit = ctx.builder.create_named_block("variadic.bind.exit", Vec::new());
    branch(ctx, header);
    ctx.builder.position_at_end(header);
    let next = ctx.emit_value(Op::IterNext, vec![iterator.value], None, PhpType::Bool,
        Op::IterNext.default_effects(), Some(span));
    conditional(ctx, next.value, body, exit);
    ctx.builder.position_at_end(body);
    for (op, slot) in [(Op::IterCurrentKey, &key_slot), (Op::IterCurrentValue, &value_slot)] {
        let value = ctx.emit_value(op, vec![iterator.value], None, PhpType::Mixed,
            op.default_effects(), Some(span));
        ctx.store_local(slot, value, PhpType::Mixed, Some(span));
    }
    ElementBinding { sig, declared, value: value_slot.clone(), position: position.clone(), span }
        .emit(ctx);
    let value = ctx.load_local(&value_slot, Some(span));
    let target = load_published_container(ctx, bound_owner, ty.clone(), span);
    if is_list {
        ctx.emit_void(Op::ArrayPush, vec![target.value, value.value], None,
            Op::ArrayPush.default_effects(), Some(span));
        advance_position(ctx, &position, span);
    } else {
        let key = ctx.load_local(&key_slot, Some(span));
        ctx.emit_void(Op::HashSetValue, vec![target.value, key.value, value.value], None,
            Op::HashSetValue.default_effects(), Some(span));
        let positional = ctx.builder.create_named_block("variadic.bind.positional", Vec::new());
        let named = predicate_call(ctx, "is_string", &key_slot, span);
        conditional(ctx, named, header, positional);
        ctx.builder.position_at_end(positional);
        advance_position(ctx, &position, span);
    }
    branch(ctx, header);
    ctx.builder.position_at_end(exit);
    if let Some(slot) = iterator_owner {
        ctx.retire_iter_start_owner(slot, span);
    }
    retire_slot(ctx, &value_slot, span);
    retire_slot(ctx, &key_slot, span);
    let bound = take_published_container(ctx, bound_owner, ty, span);
    retire_owned_call_operand(ctx, source_owner, span);
    bound
}

/// Counts one positional element in the argument number a refusal reports.
fn advance_position(ctx: &mut LoweringContext<'_, '_>, position: &str, span: Span) {
    let current = ctx.load_local(position, Some(span));
    let one = emit_i64_at_span(ctx, 1, span);
    let next = ctx.emit_value(Op::IAdd, vec![current.value, one.value], None, PhpType::Int,
        Op::IAdd.default_effects(), Some(span));
    ctx.store_local(position, next, PhpType::Int, Some(span));
}

/// Calls a one-argument boolean builtin on a boxed local.
fn predicate_call(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    local: &str,
    span: Span,
) -> crate::ir::ValueId {
    lower_expr(ctx, &call_on(name, local, span)).value
}

/// Builds `name($local)`.
fn call_on(name: &str, local: &str, span: Span) -> Expr {
    Expr::new(ExprKind::FunctionCall {
        name: Name::unqualified(name),
        args: vec![Expr::new(ExprKind::Variable(local.to_string()), span)],
    }, span)
}

/// The binding of the boxed value in `value` to the declared element type.
struct ElementBinding<'a> {
    sig: &'a FunctionSig,
    declared: PhpType,
    /// Rooted `mixed` local holding the element; the bound value replaces it.
    value: String,
    /// Local holding the argument number PHP reports for this element.
    position: String,
    span: Span,
}

impl ElementBinding<'_> {
    /// Emits the checks in PHP's order: the value's own type, then (outside `strict_types`) the
    /// first of `int`, `float`, `string` and `bool` the declaration names and the value
    /// converts to. A value nothing accepts throws `TypeError`.
    fn emit(&self, ctx: &mut LoweringContext<'_, '_>) {
        let members = strict_accepted_scalar_members(&self.declared);
        let has = |ty: PhpType| members.contains(&ty);
        let done = ctx.builder.create_named_block("variadic.element.done", Vec::new());
        for member in &members {
            let value = ctx.load_local(&self.value, Some(self.span));
            let exact = strict_member_predicate(ctx, value.value, member, self.span);
            let next = ctx.builder.create_named_block("variadic.element.next", Vec::new());
            conditional(ctx, exact, done, next);
            ctx.builder.position_at_end(next);
        }
        let is = |name: &str| call_on(name, &self.value, self.span);
        let any = |tests: Vec<Expr>| tests.into_iter()
            .reduce(|left, right| self.binary(left, BinOp::Or, right)).expect("a test");
        let numeric_string = || self.binary(is("is_string"), BinOp::And, is("is_numeric"));
        if crate::source::current_strict_types() {
            if has(PhpType::Float) && !has(PhpType::Int) {
                self.convert(ctx, is("is_int"), CastType::Float, done);
            }
            self.refuse(ctx);
            ctx.builder.position_at_end(done);
            return;
        }
        if has(PhpType::Str) {
            let value = ctx.load_local(&self.value, Some(self.span));
            let stringable = stringable_object_predicate(ctx, value.value, self.span);
            self.store_when(ctx, stringable, done, |ctx| {
                let value = ctx.load_local(&self.value, Some(self.span));
                coerce_to_string_at_span(ctx, value, Some(self.span))
            });
        }
        if has(PhpType::Int) {
            self.convert(ctx, is("is_bool"), CastType::Int, done);
            if has(PhpType::Float) {
                // `int|float` takes whichever type the numeric string spells.
                let numeric = lower_expr(ctx, &numeric_string()).value;
                self.store_when(ctx, numeric, done, |ctx| lower_expr(ctx, &self.number()));
            } else {
                let numeric = any(vec![is("is_float"), numeric_string()]);
                let fits = self.binary(numeric, BinOp::And, self.fits_int());
                let fits = lower_expr(ctx, &fits).value;
                self.store_when(ctx, fits, done, |ctx| self.to_int(ctx));
            }
        }
        if has(PhpType::Float) {
            let test = any(vec![is("is_int"), is("is_bool"), numeric_string()]);
            self.convert(ctx, test, CastType::Float, done);
        }
        for (member, cast) in [(PhpType::Str, CastType::String), (PhpType::Bool, CastType::Bool)] {
            if has(member) {
                self.convert(ctx, is("is_scalar"), cast, done);
            }
        }
        self.refuse(ctx);
        ctx.builder.position_at_end(done);
    }

    /// Builds a binary expression at the binding's span.
    fn binary(&self, left: Expr, op: BinOp, right: Expr) -> Expr {
        Expr::new(ExprKind::BinaryOp { left: Box::new(left), op, right: Box::new(right) }, self.span)
    }

    /// Builds `$value + 0`, the number a numeric string or a float stands for.
    fn number(&self) -> Expr {
        let value = Expr::new(ExprKind::Variable(self.value.clone()), self.span);
        self.binary(value, BinOp::Add, Expr::new(ExprKind::IntLiteral(0), self.span))
    }

    /// Builds the test that a numeric value is an int or a float in int range (never `NAN`).
    fn fits_int(&self) -> Expr {
        let limit = |value: f64| Expr::new(ExprKind::FloatLiteral(value), self.span);
        let is_int = Expr::new(ExprKind::FunctionCall {
            name: Name::unqualified("is_int"), args: vec![self.number()],
        }, self.span);
        let bound = 9_223_372_036_854_775_808.0;
        let in_range = self.binary(
            self.binary(self.number(), BinOp::GtEq, limit(-bound)),
            BinOp::And,
            self.binary(self.number(), BinOp::Lt, limit(bound)),
        );
        self.binary(is_int, BinOp::Or, in_range)
    }

    /// Converts a value [`Self::fits_int`] accepted, with PHP's precision deprecation, which
    /// reports the parameter's declaration.
    fn to_int(&self, ctx: &mut LoweringContext<'_, '_>) -> LoweredValue {
        let value = ctx.load_local(&self.value, Some(self.span));
        let index = self.sig.params.len() - 1;
        let site = ctx.call_description.as_deref()
            .and_then(|callee| super::scalar_param_guards::param_decl_site(callee, index));
        super::emit_scalar_guard(ctx, value, &PhpType::Int, "", "", self.span, ScalarGuardEmit {
            release_on_refusal: false,
            also_release: Vec::new(),
            diagnostic_span: site.unwrap_or(self.span),
            complete: false,
            dispatch_receiver: None,
        }).expect("an int guard yields the converted value")
    }

    /// Casts the value and finishes when `test` holds.
    fn convert(&self, ctx: &mut LoweringContext<'_, '_>, test: Expr, cast: CastType, done: BlockId) {
        let test = lower_expr(ctx, &test).value;
        let cast = Expr::new(ExprKind::Cast {
            target: cast,
            expr: Box::new(Expr::new(ExprKind::Variable(self.value.clone()), self.span)),
        }, self.span);
        self.store_when(ctx, test, done, |ctx| lower_expr(ctx, &cast));
    }

    /// Replaces the value with `convert`'s result and finishes when `test` holds; otherwise
    /// lowering continues at the next check.
    fn store_when(
        &self,
        ctx: &mut LoweringContext<'_, '_>,
        test: crate::ir::ValueId,
        done: BlockId,
        convert: impl FnOnce(&mut LoweringContext<'_, '_>) -> LoweredValue,
    ) {
        let matched = ctx.builder.create_named_block("variadic.element.convert", Vec::new());
        let next = ctx.builder.create_named_block("variadic.element.next", Vec::new());
        conditional(ctx, test, matched, next);
        ctx.builder.position_at_end(matched);
        let converted = convert(ctx);
        store_value_into_temp(ctx, &self.value, PhpType::Mixed, converted, self.span);
        branch(ctx, done);
        ctx.builder.position_at_end(next);
    }

    /// Throws PHP's `TypeError`, which numbers the argument and never names the collector.
    fn refuse(&self, ctx: &mut LoweringContext<'_, '_>) {
        let callable = ctx.call_description.clone().unwrap_or_default();
        let label = super::scalar_param_guards::guard_callee_label(ctx, &callable);
        let text = |text: String| Expr::new(ExprKind::StringLiteral(text), self.span);
        let position = Expr::new(ExprKind::Variable(self.position.clone()), self.span);
        let expected = crate::types::diagnostic_names::php_type_name(&self.declared);
        let prefix = self.binary(
            self.binary(text(format!("{label}(): Argument #")), BinOp::Concat, position),
            BinOp::Concat,
            text(format!(" must be of type {expected}, ")),
        );
        let suffix = format!(
            " given, called in {} on line {}",
            ctx.source_path().unwrap_or("unknown"),
            ctx.call_site_span.map_or(self.span.line, |call| call.line),
        );
        let value = ctx.load_local(&self.value, Some(self.span));
        crate::ir_lower::object_boundary_checks::throw_object_boundary_error(
            ctx, value, prefix, &suffix, false, self.span,
        );
        if !ctx.builder.insertion_block_is_terminated() {
            ctx.builder.terminate(Terminator::Unreachable);
        }
    }
}

/// Returns the declared scalar (or scalar union) of a by-value variadic whose collector stores
/// boxed values.
pub(super) fn boxed_collector_scalar(sig: &FunctionSig) -> Option<PhpType> {
    if !collects_boxed_values(sig) {
        return None;
    }
    crate::types::signatures::variadic_source_element_type_expr(sig)
        .and_then(super::call_arg_coercion::declared_scalar_from_type_expr)
}

/// Returns whether `sig` has a by-value source variadic stored as `array<mixed>`, the container
/// that can hold string keys.
pub(super) fn collects_boxed_values(sig: &FunctionSig) -> bool {
    sig.variadic.is_some()
        && !crate::func_args::sig_collects_surplus_args(sig)
        && !variadic_param_is_by_ref(sig)
        && matches!(
            variadic_array_type(sig),
            PhpType::Array(element) if element.codegen_repr() == PhpType::Mixed
        )
}
