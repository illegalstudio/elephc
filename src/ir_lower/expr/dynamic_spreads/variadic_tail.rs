//! Purpose:
//! Collects the values and unknown names a run-time unpack passes to a user callee's declared
//! variadic parameter.
//!
//! Called from:
//! - `crate::ir_lower::expr::dynamic_spreads` (the run-time binder).
//!
//! Key details:
//! - Values and names are collected boxed while the arguments are evaluated. A declared scalar
//!   checks and converts them once the fixed parameters were checked, as PHP's callee does.
//! - PHP puts every positional value before the names, whatever order the unpacks came in, and
//!   reports a refused name under the first argument number after the positional values.
//! - A tail that received a name is a hash. Only a collector stored as `array<mixed>` or
//!   `iterable` reads its storage by heap kind, and the checker promotes a callee that a keyed
//!   unpack can reach (`checker::callables::keyed_unpack_tail`). A callee it could not promote
//!   throws for a name instead.
//! - A builtin's unknown names are recorded here too, only to refuse a repeated one first.
//! - Every slot holding a heap value is published, so a throw releases it.

use super::*;

/// The slots a user callee's variadic tail is collected in.
pub(super) struct VariadicTail {
    /// The positional values, boxed.
    pub(super) values: String,
    /// The callee's collector type, `array<element>`.
    collector: PhpType,
    /// Whether that storage can hold a name.
    accepts_names: bool,
    /// The per-value check of a declared scalar; `None` passes the boxed values as they are.
    checked: Option<CheckedTail>,
}

/// The unpacked names that match no parameter of a variadic callee.
pub(super) struct UnknownNames {
    /// The names and their values, as a boxed PHP array.
    names: String,
    /// Whether there is any.
    pub(super) any: String,
}

/// The slots of a declared scalar variadic's per-value check.
struct CheckedTail {
    declared: PhpType,
    /// Position of the variadic in the signature, for its declaration line.
    index: usize,
    /// The argument number of the value being checked, counted from 1.
    argument: String,
    /// The `TypeError` head built for that argument number.
    prefix: String,
    /// The converted value.
    converted: String,
    /// The converted values, in the collector's storage.
    values: String,
}

/// Returns the element a run-time unpack collects for a user callee's by-value variadic:
/// `mixed` for an untyped or `mixed` one, else the declared scalar each value is checked
/// against, whether the collector stores it raw or boxed. `None` leaves the call to the
/// signature-ordered lowering.
///
/// The caller cannot name the callee of a method an override can replace, so it collects the
/// values unchecked when the body checks a boxed collector on entry. Raw storage has to be
/// converted here: a refused value then names the method the call was typed against.
pub(super) fn user_variadic_element(
    ctx: &LoweringContext<'_, '_>,
    sig: &FunctionSig,
    user_callee: bool,
) -> Option<PhpType> {
    let name = sig.variadic.as_ref()?;
    if !user_callee || crate::func_args::sig_collects_surplus_args(sig) {
        return None;
    }
    let index = sig.params.iter().position(|(param, _)| param == name)?;
    let declared = sig.declared_params.get(index).copied().unwrap_or(false);
    let ty = &sig.params[index].1;
    if sig.ref_params.get(index).copied().unwrap_or(false) {
        return None;
    }
    let PhpType::Array(element) = variadic_array_type(sig) else { return None };
    let stored = element.codegen_repr();
    let stored_boxed = stored == PhpType::Mixed;
    let element = crate::types::signatures::variadic_source_element_type_expr(sig)
        .map(crate::ir_lower::context::type_expr_to_php_type)
        .filter(|_| stored_boxed)
        .map_or(stored, |hint| hint.codegen_repr());
    match element {
        PhpType::Mixed if !declared || matches!(ty, PhpType::Array(ty) if **ty == PhpType::Mixed) => {
            Some(PhpType::Mixed)
        }
        element @ (PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool)
            if declared && super::super::scalar_param_guards::unpacked_variadic_guard_applies(ctx) =>
        {
            Some(element)
        }
        element @ (PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool)
            if declared && !stored_boxed && ctx.call_description.is_some() =>
        {
            Some(element)
        }
        // Boxed storage is converted by the body on entry, whichever override runs.
        PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool
            if declared && stored_boxed && *ty != PhpType::Iterable => Some(PhpType::Mixed),
        _ => None,
    }
}

/// Returns true when the positional spread lowering slices an untyped tail out of the source: a
/// declared `array`, whose storage it can cut with its keys, unpacked alone into a callee without
/// fixed parameters, which one of its names could repeat.
pub(super) fn slices_untyped_tail(
    ctx: &LoweringContext<'_, '_>,
    sig: &FunctionSig,
    args: &[Expr],
) -> bool {
    let regular = crate::types::call_args::regular_param_count(sig);
    regular == 0
        && args.len() == 1
        && matches!(&args[0].kind, ExprKind::Spread(source)
            if spread_source_storage_type_for_ir(ctx, source).is_php_array())
}

/// Message of the `Error` thrown for a name whose callee kept list storage.
const NAMES_REFUSED: &str = "Unpacking string keys into this variadic parameter is not supported yet";

/// Message of the `Error` thrown when raw storage would receive values nothing converts.
const TAIL_REFUSED: &str = "Unpacking an array into this variadic parameter is not supported yet";

/// Throws, before the positional lowering cuts a tail from a boxed `source`, when that tail
/// would put values in a collector with raw elements (objects, iterables).
///
/// The slice leaves boxed cells, or a hash, behind the raw element type, so the callee would
/// read heap addresses. The binder converts the scalar ones, and the checker boxes the storage
/// of every callee whose body allows it, so only the others get here.
pub(in crate::ir_lower::expr) fn require_convertible_tail(
    ctx: &mut LoweringContext<'_, '_>,
    sig: &FunctionSig,
    source: &Expr,
    offset: usize,
    span: Span,
) {
    let by_ref = crate::types::signatures::variadic_param_index(sig)
        .is_some_and(|index| sig.ref_params.get(index).copied().unwrap_or(false));
    if by_ref
        || crate::types::signatures::variadic_storage_accepts_named_entries(sig)
        || spread_source_storage_type_for_ir(ctx, source).codegen_repr() != PhpType::Mixed
    {
        return;
    }
    let empty = lower_expr(ctx, &Expr::new(ExprKind::BinaryOp {
        left: Box::new(builtin_call("count", source, span)),
        op: BinOp::LtEq,
        right: Box::new(Expr::new(ExprKind::IntLiteral(offset as i64), span)),
    }, span));
    require_expression(ctx, empty, "Error", Expr::string_lit(TAIL_REFUSED), span);
}

/// Throws when `source`, typed `array<mixed>`, holds a hash: only a collector that received
/// names stores one behind that type, and the positional lowering reads it as a list. `builtin`
/// names the internal callee, which refuses every unknown name as PHP does.
pub(in crate::ir_lower::expr) fn require_no_unpacked_names(
    ctx: &mut LoweringContext<'_, '_>,
    source: &Expr,
    builtin: Option<&str>,
    span: Span,
) {
    let is_list = lower_expr(ctx, &builtin_call("array_is_list", source, span));
    let (class, message) = match builtin {
        Some(name) => ("ArgumentCountError",
            format!("{}() does not accept unknown named parameters", name.trim_start_matches('\\'))),
        None => ("Error", NAMES_REFUSED.to_string()),
    };
    require_expression(ctx, is_list, class, Expr::string_lit(&message), span);
}

/// Builds a call of the global builtin `name` on `argument`.
fn builtin_call(name: &str, argument: &Expr, span: Span) -> Expr {
    Expr::new(ExprKind::FunctionCall {
        name: Name::from_parts(crate::names::NameKind::FullyQualified, vec![name.to_string()]),
        args: vec![argument.clone()],
    }, span)
}

impl VariadicTail {
    /// Declares and publishes the slots of a tail collecting `element`s.
    pub(super) fn new(
        ctx: &mut LoweringContext<'_, '_>,
        sig: &FunctionSig,
        element: PhpType,
        span: Span,
    ) -> Self {
        let empty = Expr::new(ExprKind::ArrayLiteral(Vec::new()), span);
        let list = |element: PhpType| PhpType::Array(Box::new(element));
        let collector = variadic_array_type(sig);
        let checked = (element != PhpType::Mixed).then(|| {
            let zero = Expr::new(match element {
                PhpType::Float => ExprKind::FloatLiteral(0.0),
                PhpType::Str => ExprKind::StringLiteral(String::new()),
                PhpType::Bool => ExprKind::BoolLiteral(false),
                _ => ExprKind::IntLiteral(0),
            }, span);
            CheckedTail {
                index: crate::types::call_args::regular_param_count(sig),
                argument: initialize_slot(ctx, PhpType::Int, &Expr::new(ExprKind::IntLiteral(0), span)),
                prefix: initialize_owned_slot(ctx, PhpType::Str, &Expr::string_lit("")),
                // The unwinder releases what an owner slot holds, so a raw scalar is not one.
                converted: if element == PhpType::Str {
                    initialize_owned_slot(ctx, element.clone(), &zero)
                } else {
                    initialize_slot(ctx, element.clone(), &zero)
                },
                values: initialize_owned_slot(ctx, collector.clone(), &empty),
                declared: element.clone(),
            }
        });
        VariadicTail {
            values: initialize_owned_slot(ctx, list(PhpType::Mixed), &empty),
            collector,
            accepts_names: crate::types::signatures::variadic_storage_accepts_named_entries(sig),
            checked,
        }
    }

    /// Returns the slot holding the finished tail.
    pub(super) fn collected(&self) -> &str {
        self.checked.as_ref().map_or(&self.values, |checked| &checked.values)
    }

    /// Checks and converts the collected values, then appends the names, once every fixed
    /// parameter (`regular` of them) was checked.
    pub(super) fn finish(
        &self,
        ctx: &mut LoweringContext<'_, '_>,
        unknown: &UnknownNames,
        regular: usize,
        span: Span,
    ) {
        let null = Expr::new(ExprKind::Null, span);
        let item = initialize_owned_slot(ctx, PhpType::Mixed, &null);
        if let Some(checked) = &self.checked {
            let first = emit_i64_at_span(ctx, regular as i64 + 1, span);
            ctx.store_local(&checked.argument, first, PhpType::Int, Some(span));
            walk(ctx, &self.values, None, &item, span, |ctx| {
                checked.convert(ctx, &item, span);
                push(ctx, &checked.values, &checked.converted, span);
                let argument = ctx.load_local(&checked.argument, Some(span));
                let one = emit_i64_at_span(ctx, 1, span);
                let next = ctx.emit_value(Op::IAdd, vec![argument.value, one.value], None,
                    PhpType::Int, Op::IAdd.default_effects(), Some(span));
                ctx.store_local(&checked.argument, next, PhpType::Int, Some(span));
            });
        }
        let named = ctx.load_local(&unknown.any, Some(span));
        let append = ctx.builder.create_named_block("spread.tail.names", Vec::new());
        let done = ctx.builder.create_named_block("spread.tail.done", Vec::new());
        conditional(ctx, named.value, append, done);
        ctx.builder.position_at_end(append);
        if !self.accepts_names {
            throw_expression(ctx, "Error", Expr::string_lit(NAMES_REFUSED), span);
            ctx.builder.position_at_end(done);
            retire_slot(ctx, &item, span);
            return;
        }
        let empty = Expr::new(ExprKind::ArrayLiteral(Vec::new()), span);
        let merged = initialize_owned_slot(ctx, PhpType::php_array(), &empty);
        let key = initialize_owned_slot(ctx, PhpType::Mixed, &null);
        walk(ctx, self.collected(), None, &item, span, |ctx| push(ctx, &merged, &item, span));
        walk(ctx, &unknown.names, Some(&key), &item, span, |ctx| {
            let value = match &self.checked {
                Some(checked) => {
                    checked.convert(ctx, &item, span);
                    &checked.converted
                }
                None => &item,
            };
            assign_entry(ctx, &merged, variable(&key, span), variable(value, span), span);
        });
        // The slice of a keyed array is a hash typed as the callee's list.
        let slice = super::super::positional_spreads::lower_positional_spread_tail(
            ctx, &self.collector, &variable(&merged, span), 0, span,
        );
        store_value_into_temp(ctx, self.collected(), self.collector.clone(), slice, span);
        retire_slot(ctx, &key, span);
        retire_slot(ctx, &merged, span);
        branch(ctx, done);
        ctx.builder.position_at_end(done);
        retire_slot(ctx, &item, span);
    }

    /// Retires the published slots in reverse order of their publication.
    pub(super) fn retire(&self, ctx: &mut LoweringContext<'_, '_>, span: Span) {
        retire_slot(ctx, &self.values, span);
        if let Some(checked) = &self.checked {
            retire_slot(ctx, &checked.values, span);
            if checked.declared == PhpType::Str {
                retire_slot(ctx, &checked.converted, span);
            }
            retire_slot(ctx, &checked.prefix, span);
        }
    }
}

impl UnknownNames {
    /// Declares and publishes an empty list of names.
    pub(super) fn new(ctx: &mut LoweringContext<'_, '_>, span: Span) -> Self {
        UnknownNames {
            names: initialize_owned_slot(
                ctx, PhpType::php_array(), &Expr::new(ExprKind::ArrayLiteral(Vec::new()), span),
            ),
            any: initialize_slot(ctx, PhpType::Bool, &Expr::new(ExprKind::BoolLiteral(false), span)),
        }
    }

    /// Records the value in `value` under the name `key`, refusing a repeated one.
    pub(super) fn bind(&self, ctx: &mut LoweringContext<'_, '_>, key: Expr, value: &str, span: Span) {
        let taken = lower_expr(ctx, &Expr::new(ExprKind::FunctionCall {
            name: Name::unqualified("array_key_exists"),
            args: vec![key.clone(), variable(&self.names, span)],
        }, span));
        let zero = emit_i64_at_span(ctx, 0, span);
        let free = compare_ints(ctx, taken.value, zero.value, CmpPredicate::Eq, span);
        let concat = super::super::enum_argument_guards::concat;
        let message = concat(
            concat(Expr::string_lit("Named parameter $"), key.clone(), span),
            Expr::string_lit(" overwrites previous argument"),
            span,
        );
        require_expression(ctx, free, "Error", message, span);
        assign_entry(ctx, &self.names, key, variable(value, span), span);
        set_flag(ctx, &self.any, span);
    }

    /// Retires the published names.
    pub(super) fn retire(&self, ctx: &mut LoweringContext<'_, '_>, span: Span) {
        retire_slot(ctx, &self.names, span);
    }
}

impl CheckedTail {
    /// Checks the boxed value in `item` against the declared scalar as PHP binds it (weak
    /// coercion, `strict_types`, a `TypeError` naming its argument number) and stores the
    /// converted value.
    fn convert(&self, ctx: &mut LoweringContext<'_, '_>, item: &str, span: Span) {
        let callee = ctx.call_description.clone().unwrap_or_default();
        let boxed = ctx.load_local(item, Some(span));
        let guarded = super::super::scalar_param_guards::guard_unpacked_variadic_value(
            ctx, &callee, self.index, &self.declared, boxed, &self.argument, &self.prefix, span,
        );
        let converted = match (&self.declared, guarded) {
            (_, Some(converted)) => converted,
            (PhpType::Str, None) => coerce_to_string_at_span(ctx, boxed, Some(span)),
            (_, None) => lower_expr(ctx, &Expr::new(ExprKind::Cast {
                target: CastType::Bool,
                expr: Box::new(variable(item, span)),
            }, span)),
        };
        store_value_into_temp(ctx, &self.converted, self.declared.clone(), converted, span);
    }
}

/// Reads a compiler-private slot as an expression.
fn variable(name: &str, span: Span) -> Expr {
    Expr::new(ExprKind::Variable(name.to_string()), span)
}

/// Appends the value of slot `value` to the array in slot `array`.
fn push(ctx: &mut LoweringContext<'_, '_>, array: &str, value: &str, span: Span) {
    let push = Stmt::new(StmtKind::ArrayPush {
        array: array.to_string(), value: variable(value, span),
    }, span);
    crate::ir_lower::stmt::lower_stmt(ctx, &push);
}

/// Stores `$array[index] = value` in a boxed PHP array slot.
fn assign_entry(ctx: &mut LoweringContext<'_, '_>, array: &str, index: Expr, value: Expr, span: Span) {
    let assign = Stmt::new(StmtKind::ArrayAssign { array: array.to_string(), index, value }, span);
    crate::ir_lower::stmt::lower_stmt(ctx, &assign);
}

/// Runs `body` for each entry of the array in slot `source`, with its value (and key) boxed in
/// published slots, so a throw releases them.
fn walk(
    ctx: &mut LoweringContext<'_, '_>,
    source: &str,
    key: Option<&str>,
    item: &str,
    span: Span,
    mut body: impl FnMut(&mut LoweringContext<'_, '_>),
) {
    super::super::array_push_spread::walk_source(ctx, source, span, |ctx, iterator| {
        for (op, slot) in [(Op::IterCurrentValue, Some(item)), (Op::IterCurrentKey, key)] {
            let Some(slot) = slot else { continue };
            let value = ctx.emit_value(op, vec![iterator.value], None, PhpType::Mixed,
                op.default_effects(), Some(span));
            ctx.store_local(slot, value, PhpType::Mixed, Some(span));
        }
        body(ctx);
    });
}
