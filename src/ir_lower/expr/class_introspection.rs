//! Purpose:
//! Lowers class-introspection calls whose results are assembled from resolved AOT metadata.
//!
//! Called from:
//! - `super::function_calls::lower_function_call()` before ordinary registry lowering.
//!
//! Key details:
//! - Direct calls, including literal and dynamic array spreads, accept runtime class-name
//!   strings; `get_class_methods()` also resolves an object's concrete runtime class.
//! - A boxed argument of either builtin is tag-checked before its class name is used, so an
//!   object, an array or a scalar is never coerced into a class-name string.
//! - The dispatch name is published as one scoped owner record and retired explicitly on both
//!   the selected-class path and the catchable TypeError path.
//! - Property defaults are lowered as ordinary EIR expressions and boxed into fresh Mixed cells.

use super::*;

/// Lowers direct class-variable and class-method introspection through AOT metadata dispatch.
pub(super) fn lower_class_introspection(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let kind = match php_symbol_key(name.trim_start_matches('\\')).as_str() {
        "get_class_vars" => ClassIntrospectionKind::Variables,
        // A CLASS's `get_class_methods()` stays on `RuntimeFnId::GetClassMethods`: visibility
        // follows the calling scope at run time (a private method is listed from inside its
        // class), and a class only eval declared is answered by the bridge. The runtime method
        // rows are indexed by class id, so interfaces, traits and enums (whose `cases`/`from`/
        // `tryFrom` are not declared methods) are answered from the static projection here,
        // and a runtime name that is none of those falls back to the runtime call.
        "get_class_methods" => ClassIntrospectionKind::Methods,
        _ => return None,
    };
    if let Some(class_name) = class_introspection_argument(args, kind)
        .and_then(literal_class_argument)
        .and_then(|requested| resolved_class_name(ctx, &requested))
        .map(|resolved| template_instantiation_for_marker(ctx, resolved))
    {
        if kind == ClassIntrospectionKind::Variables {
            return Some(materialize_class_introspection(ctx, kind, &class_name, expr));
        }
        if is_static_method_projection(ctx, &class_name) {
            let methods = materialize_class_introspection(ctx, kind, &class_name, expr);
            return Some(box_method_names(ctx, methods, expr));
        }
        // A literal compiled class keeps the plain runtime call.
        return None;
    }

    // Consume the shared argument planner for every source form, including an empty
    // spread followed by a named argument. StaticOnly calls must never fall through
    // to their intentionally unavailable generic descriptor invoker.
    let sig = call_signature(ctx, name, false);
    let operands = lower_builtin_call_args(ctx, name, sig.as_ref(), args);
    let [argument] = operands.as_slice() else {
        panic!("checked {name} call did not lower to exactly one operand");
    };
    let argument = lowered_value_from_id(ctx, *argument);
    if kind == ClassIntrospectionKind::Methods {
        return Some(lower_class_methods_value(ctx, argument, expr));
    }
    Some(lower_class_introspection_value(ctx, kind, argument, expr))
}

/// Answers `get_class_methods()` for an already lowered object, class-name string or boxed value.
///
/// An object goes straight to the runtime method rows (its class id, or the eval bridge for an
/// interpreted object). A name is first matched against the class-likes the runtime rows do not
/// cover (interfaces, traits, enums), then handed to the runtime call. A boxed value is
/// tag-checked first, so a scalar or an array raises php's TypeError naming its type.
fn lower_class_methods_value(
    ctx: &mut LoweringContext<'_, '_>,
    argument: LoweredValue,
    expr: &Expr,
) -> LoweredValue {
    let argument_type = ctx.builder.value_php_type(argument.value).codegen_repr();
    match argument_type {
        PhpType::Object(_) => emit_runtime_class_methods(ctx, argument, expr),
        PhpType::Mixed | PhpType::Union(_) => {
            let name = super::class_introspection_mixed::lower_mixed_class_name(
                ctx,
                ClassIntrospectionKind::Methods,
                argument,
                expr,
            );
            lower_class_methods_by_name(ctx, name, expr)
        }
        _ => lower_class_methods_by_name(ctx, argument, expr),
    }
}

/// A PHPDoc class template's marker interface (`Box`) is the class php knows by that name; its
/// first instantiation (`Box<int>`) carries the members every instantiation shares.
fn template_instantiation_for_marker(ctx: &LoweringContext<'_, '_>, name: String) -> String {
    if !ctx.interfaces.get(&name).is_some_and(|info| info.reflection_hidden) {
        return name;
    }
    ctx.classes
        .iter()
        .filter(|(_, info)| info.written_name.as_deref() == Some(name.as_str()))
        .min_by_key(|(_, info)| info.class_id)
        .map(|(class, _)| class.clone())
        .unwrap_or(name)
}

/// Returns whether `class_name` is answered by the static projection rather than the runtime
/// rows: everything class-like that is not an ordinary compiled class.
fn is_static_method_projection(ctx: &LoweringContext<'_, '_>, class_name: &str) -> bool {
    !ctx.classes.contains_key(class_name) || ctx.enums.contains_key(class_name)
}

/// The class-like names a runtime `get_class_methods()` name is matched against before the
/// runtime call, in deterministic order.
fn static_method_projection_candidates(ctx: &LoweringContext<'_, '_>) -> Vec<String> {
    class_introspection_candidates(ctx)
        .into_iter()
        .filter(|candidate| is_static_method_projection(ctx, candidate))
        .collect()
}

/// Boxes a statically projected method list into the `mixed` cell the runtime call answers.
fn box_method_names(
    ctx: &mut LoweringContext<'_, '_>,
    methods: LoweredValue,
    expr: &Expr,
) -> LoweredValue {
    ctx.box_value_as_mixed(methods, PhpType::Mixed, Some(expr.span))
}

/// Emits the runtime `get_class_methods()` call on an object, a class-name string or a box.
fn emit_runtime_class_methods(
    ctx: &mut LoweringContext<'_, '_>,
    argument: LoweredValue,
    expr: &Expr,
) -> LoweredValue {
    let result_owner = prepublish_call_result(ctx, &PhpType::Mixed, expr.span);
    let (argument, argument_owner) = root_owned_call_operand(ctx, argument, expr.span);
    let target = crate::ir::RuntimeFnId::GetClassMethods;
    let methods = ctx.emit_value(
        Op::RuntimeCall,
        vec![argument.value],
        Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::Function(target))),
        PhpType::Mixed,
        target.effects(),
        Some(expr.span),
    );
    stage_call_result(ctx, result_owner.as_ref(), methods, expr.span);
    if let Some(slot) = argument_owner {
        retire_owned_call_operand(ctx, slot, expr.span);
    }
    take_prepublished_call_result(ctx, result_owner, methods, expr.span)
}

/// Matches a class-name string against the statically projected class-likes, falling back to
/// the runtime call for every other name.
fn lower_class_methods_by_name(
    ctx: &mut LoweringContext<'_, '_>,
    name: LoweredValue,
    expr: &Expr,
) -> LoweredValue {
    let candidates = static_method_projection_candidates(ctx);
    if candidates.is_empty() {
        return emit_runtime_class_methods(ctx, name, expr);
    }
    // One published owner for the name across the whole comparison chain (see
    // `lower_dynamic_class_introspection`).
    let name_temp = ctx.declare_hidden_temp(PhpType::Str);
    store_value_into_temp(ctx, &name_temp, PhpType::Str, name, expr.span);
    let name_slot = ctx.local_slots[&name_temp];
    register_owned_call_operand(ctx, name_slot, expr.span);
    let name_var = Expr::new(ExprKind::Variable(name_temp.clone()), expr.span);
    let result_temp = ctx.declare_owned_hidden_temp(PhpType::Mixed);
    let merge = ctx
        .builder
        .create_named_block("class.methods.merge", Vec::new());
    for class_name in candidates {
        let match_block = ctx
            .builder
            .create_named_block("class.methods.match", Vec::new());
        let next_block = ctx
            .builder
            .create_named_block("class.methods.next", Vec::new());
        branch_on_class_name(ctx, &name_var, &class_name, match_block, next_block, expr);
        ctx.builder.position_at_end(match_block);
        let methods = materialize_class_introspection(
            ctx,
            ClassIntrospectionKind::Methods,
            &class_name,
            expr,
        );
        let boxed = box_method_names(ctx, methods, expr);
        store_value_into_temp(ctx, &result_temp, PhpType::Mixed, boxed, expr.span);
        branch_to(ctx, merge);
        ctx.builder.position_at_end(next_block);
    }
    let name_value = lower_expr(ctx, &name_var);
    let methods = emit_runtime_class_methods(ctx, name_value, expr);
    store_value_into_temp(ctx, &result_temp, PhpType::Mixed, methods, expr.span);
    branch_to(ctx, merge);
    ctx.builder.position_at_end(merge);
    retire_owned_call_operand(ctx, name_slot, expr.span);
    take_owned_temp(ctx, &result_temp, expr.span)
}

/// Resolves an already lowered class name or object and dispatches its AOT metadata projection.
fn lower_class_introspection_value(
    ctx: &mut LoweringContext<'_, '_>,
    kind: ClassIntrospectionKind,
    argument: LoweredValue,
    expr: &Expr,
) -> LoweredValue {
    let argument_type = ctx.builder.value_php_type(argument.value).codegen_repr();
    if matches!(argument_type, PhpType::Mixed | PhpType::Union(_)) {
        // A boxed argument carries its PHP tag at runtime, so BOTH builtins extract the class
        // name through the shared validator. Coercing the cell to a string here would turn an
        // object, an array or an int into a class name instead of raising PHP's TypeError.
        let name = super::class_introspection_mixed::lower_mixed_class_name(ctx, kind, argument, expr);
        return lower_dynamic_class_introspection(ctx, kind, name, None, expr);
    }
    let object_bound = match &argument_type {
        PhpType::Object(class) if kind == ClassIntrospectionKind::Methods
            && ctx.classes.contains_key(class) => Some(class.clone()),
        _ => None,
    };
    let name = if kind == ClassIntrospectionKind::Methods
        && matches!(argument_type, PhpType::Object(_))
    {
        let result_owner = prepublish_call_result(ctx, &PhpType::Str, expr.span);
        let (argument, argument_owner) = root_owned_call_operand(ctx, argument, expr.span);
        let target = crate::ir::RuntimeFnId::GetClass;
        let class_name = ctx.emit_value(
            Op::RuntimeCall,
            vec![argument.value],
            Some(Immediate::RuntimeCall(
                crate::ir::RuntimeCallTarget::Function(target),
            )),
            PhpType::Str,
            target.effects(),
            Some(expr.span),
        );
        stage_call_result(ctx, result_owner.as_ref(), class_name, expr.span);
        if let Some(slot) = argument_owner {
            retire_owned_call_operand(ctx, slot, expr.span);
        }
        take_prepublished_call_result(ctx, result_owner, class_name, expr.span)
    } else {
        argument
    };
    lower_dynamic_class_introspection(ctx, kind, name, object_bound.as_deref(), expr)
}

/// Identifies the metadata projection produced by one supported introspection builtin.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ClassIntrospectionKind {
    Variables,
    Methods,
}

impl ClassIntrospectionKind {
    /// Returns the PHP parameter name accepted by this builtin.
    fn parameter_name(self) -> &'static str {
        match self {
            Self::Variables => "class",
            Self::Methods => "object_or_class",
        }
    }

    /// Returns whether this builtin also accepts an object and resolves its runtime class.
    ///
    /// `get_class_vars()` declares a `string` parameter, so an object tag is invalid for it.
    pub(super) fn accepts_object(self) -> bool {
        matches!(self, Self::Methods)
    }

    /// Returns the TypeError prefix used when a boxed argument carries an unusable runtime tag.
    ///
    /// The runtime type name and the trailing `" given"` are appended by the throwing block, so
    /// both builtins keep their own function and parameter naming in the message.
    pub(super) fn invalid_argument_message(self) -> &'static str {
        match self {
            Self::Variables => "get_class_vars(): Argument #1 ($class) must be of type string, ",
            Self::Methods => {
                "get_class_methods(): Argument #1 ($object_or_class) must be an object or a valid class name, "
            }
        }
    }

    /// Returns the concrete EIR result type shared by every dispatch branch.
    fn result_type(self) -> PhpType {
        match self {
            Self::Variables => PhpType::AssocArray {
                key: Box::new(PhpType::Str),
                value: Box::new(PhpType::Mixed),
            },
            Self::Methods => PhpType::Array(Box::new(PhpType::Str)),
        }
    }
}

/// Extracts the single positional or correctly named argument from a checked call.
fn class_introspection_argument<'a>(
    args: &'a [Expr],
    kind: ClassIntrospectionKind,
) -> Option<&'a Expr> {
    let [argument] = args else {
        return None;
    };
    match &argument.kind {
        ExprKind::NamedArg { name, value }
            if php_symbol_key(name) == kind.parameter_name() =>
        {
            Some(value)
        }
        ExprKind::NamedArg { .. } | ExprKind::Spread(_) => None,
        _ => Some(argument),
    }
}

/// Dispatches a runtime class name across all class-like declarations known to AOT lowering.
fn lower_dynamic_class_introspection(
    ctx: &mut LoweringContext<'_, '_>,
    kind: ClassIntrospectionKind,
    name: LoweredValue,
    object_bound: Option<&str>,
    expr: &Expr,
) -> LoweredValue {
    // Dispatch reads the candidate name once per known class. A one-shot OwnedTemp would make
    // every read look like an ownership transfer and free a runtime-derived name after the first
    // failed comparison, so keep one ordinary hidden-slot owner for the whole dispatch chain.
    // That slot is published as one operand-owner record: an ordinary hidden temp is only swept
    // by frame cleanup, which a same-frame catch never runs, so the record plus the explicit
    // retirement on each exit is what bounds the name's lifetime to this expression.
    let name_temp = ctx.declare_hidden_temp(PhpType::Str);
    store_value_into_temp(ctx, &name_temp, PhpType::Str, name, expr.span);
    let name_slot = ctx.local_slots[&name_temp];
    register_owned_call_operand(ctx, name_slot, expr.span);
    let name_var = Expr::new(ExprKind::Variable(name_temp.clone()), expr.span);
    let result_type = kind.result_type();
    let result_temp = ctx.declare_owned_hidden_temp(result_type.clone());
    let merge = ctx
        .builder
        .create_named_block("class.introspection.merge", Vec::new());

    for class_name in class_introspection_candidates(ctx) {
        // Keep runtime subclass dispatch, but do not duplicate unrelated class inventories
        // at every typed-object call site. Strings and generic objects remain unrestricted.
        if object_bound.is_some_and(|bound| !class_extends_class(ctx, &class_name, bound)) {
            continue;
        }
        let match_block = ctx
            .builder
            .create_named_block("class.introspection.match", Vec::new());
        let next_block = ctx
            .builder
            .create_named_block("class.introspection.next", Vec::new());
        branch_on_class_name(ctx, &name_var, &class_name, match_block, next_block, expr);

        ctx.builder.position_at_end(match_block);
        let value = materialize_class_introspection(ctx, kind, &class_name, expr);
        store_value_into_temp(ctx, &result_temp, result_type.clone(), value, expr.span);
        branch_to(ctx, merge);
        ctx.builder.position_at_end(next_block);
    }

    lower_invalid_class_introspection_throw(ctx, kind, &name_var, name_slot, expr);
    ctx.builder.position_at_end(merge);
    retire_owned_call_operand(ctx, name_slot, expr.span);
    take_owned_temp(ctx, &result_temp, expr.span)
}

/// Returns class-like names in deterministic order for runtime-name dispatch.
///
/// A PHPDoc template's marker interface is left out when an instantiation owns the template's
/// written name: that name stands for the class php-src declares, which the owner answers.
fn class_introspection_candidates(ctx: &LoweringContext<'_, '_>) -> Vec<String> {
    let owned_php_names = ctx
        .classes
        .values()
        .filter(|info| info.owns_php_name)
        .filter_map(|info| info.php_name.as_deref())
        .map(php_symbol_key)
        .collect::<std::collections::HashSet<_>>();
    let mut candidates = ctx
        .classes
        .keys()
        .chain(
            // A PHPDoc class template's marker interface is the class php knows by that name:
            // the runtime registry answers it through an instantiation, so the owner's written
            // name already covers it.
            ctx.interfaces
                .iter()
                .filter(|(name, info)| {
                    !info.reflection_hidden && !owned_php_names.contains(&php_symbol_key(name))
                })
                .map(|(name, _)| name),
        )
        .chain(ctx.enums.keys())
        .chain(ctx.declared_trait_names.iter())
        .cloned()
        .collect::<Vec<_>>();
    candidates.sort_by_key(|candidate| php_symbol_key(candidate.trim_start_matches('\\')));
    candidates.dedup_by(|left, right| left.eq_ignore_ascii_case(right));
    candidates
}

/// Emits `strcasecmp($name, $text) === 0` for the string held by `name_var`.
///
/// Built from instructions rather than lowered as a PHP expression: a ladder holds one such test
/// per known class-like, and every lowered `||` or call joined the type of every local of the
/// body, which grew with the ladder (an ordinary-expression ladder made a build's `get_class_vars`
/// wrapper superlinear in the class count).
fn emit_class_name_equals(
    ctx: &mut LoweringContext<'_, '_>,
    name_var: &Expr,
    text: &str,
    expr: &Expr,
) -> LoweredValue {
    let name = lower_expr(ctx, name_var);
    let literal = lower_string_literal(ctx, text, expr);
    let target = crate::ir::RuntimeFnId::Strcasecmp;
    let order = ctx.emit_value(
        Op::RuntimeCall,
        vec![name.value, literal.value],
        Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::Function(target))),
        PhpType::Int,
        target.effects(),
        Some(expr.span),
    );
    let zero = lower_int_literal(ctx, 0, expr);
    ctx.emit_value(
        Op::StrictEq,
        vec![order.value, zero.value],
        None,
        PhpType::Bool,
        Op::StrictEq.default_effects(),
        Some(expr.span),
    )
}

/// Ends the current block with a case-insensitive test of the name held by `name_var` against
/// `class_name`, bare and with a leading backslash: it continues in `match_block` on a match and
/// in `next_block` otherwise.
fn branch_on_class_name(
    ctx: &mut LoweringContext<'_, '_>,
    name_var: &Expr,
    class_name: &str,
    match_block: BlockId,
    next_block: BlockId,
    expr: &Expr,
) {
    let bare = class_name.trim_start_matches('\\');
    let mut spellings = vec![bare.to_string(), format!("\\{bare}")];
    // The instantiation of a PHPDoc template that owns the written name answers it too.
    if let Some(php_name) = super::dynamic_constructors::owned_php_name(ctx, class_name) {
        let alias = php_name.trim_start_matches('\\').to_string();
        for spelling in [alias.clone(), format!("\\{alias}")] {
            if !spellings.contains(&spelling) {
                spellings.push(spelling);
            }
        }
    }
    for (index, spelling) in spellings.iter().enumerate() {
        let equals = emit_class_name_equals(ctx, name_var, spelling, expr);
        let on_miss = if index + 1 == spellings.len() {
            next_block
        } else {
            ctx.builder
                .create_named_block("class.introspection.qualified", Vec::new())
        };
        ctx.builder.terminate(Terminator::CondBr {
            cond: equals.value,
            then_target: match_block,
            then_args: Vec::new(),
            else_target: on_miss,
            else_args: Vec::new(),
        });
        if on_miss != next_block {
            ctx.builder.position_at_end(on_miss);
        }
    }
}

/// Materializes the selected class variable or method inventory.
fn materialize_class_introspection(
    ctx: &mut LoweringContext<'_, '_>,
    kind: ClassIntrospectionKind,
    class_name: &str,
    expr: &Expr,
) -> LoweredValue {
    match kind {
        ClassIntrospectionKind::Variables => materialize_class_vars(ctx, class_name, expr),
        ClassIntrospectionKind::Methods => materialize_class_methods(ctx, class_name, expr),
    }
}

/// Materializes a fresh associative array of class defaults visible in the lexical scope.
fn materialize_class_vars(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &str,
    expr: &Expr,
) -> LoweredValue {
    let entries = visible_class_default_entries(ctx, &class_name);
    emit_class_vars_deprecations(ctx, class_name, &entries, expr.span);
    let hash_ty = PhpType::AssocArray {
        key: Box::new(PhpType::Str),
        value: Box::new(PhpType::Mixed),
    };
    let hash = ctx.emit_value(
        Op::HashNew,
        Vec::new(),
        Some(Immediate::Capacity(entries.len() as u32)),
        hash_ty,
        Op::HashNew.default_effects(),
        Some(expr.span),
    );
    for entry in entries {
        let key = lower_string_literal(ctx, &entry.name, expr);
        let value = match entry.default {
            Some(default) => {
                // Visibility was filtered in the caller's scope. Relative constants in a
                // default instead belong to the property declaration, including inherited slots.
                let caller_class = ctx.current_class.replace(entry.declaring_class);
                // The deprecations php-src raises for these defaults were reported above.
                let value = with_constant_deprecations_suppressed(|| lower_expr(ctx, &default));
                ctx.current_class = caller_class;
                value
            }
            None => lower_null(ctx, expr),
        };
        let value = box_value_as_mixed(ctx, value, expr.span);
        ctx.emit_void(
            Op::HashSet,
            vec![hash.value, key.value, value.value],
            None,
            Op::HashSet.default_effects(),
            Some(expr.span),
        );
    }
    hash
}

/// Raises what `get_class_vars()` reports: php-src initializes the class (its ancestors first),
/// then copies each default it returns, evaluating every static default again on each call.
/// The instance defaults were evaluated in place by the initialization, so they stay silent.
/// A trait is initialized like a class without ancestors.
fn emit_class_vars_deprecations(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &str,
    entries: &[ClassDefaultEntry],
    span: crate::span::Span,
) {
    use crate::ir_lower::initializer_evaluation::{InitializerFrame, LineSource};
    use crate::ir_lower::initializer_reads::{emit_initializer_reads, reaches_deprecated_read_in};
    let reaching = |ctx: &LoweringContext<'_, '_>, entry: &&ClassDefaultEntry| {
        entry.default.as_ref().is_some_and(|default| {
            reaches_deprecated_read_in(ctx, Some(&entry.declaring_class), default)
        })
    };
    // An interface has no properties, but php-src still evaluates its constant table.
    if ctx.interfaces.contains_key(class_name) {
        for (owner, name) in crate::ir_lower::initializer_reads::class_constant_table(ctx, class_name) {
            crate::ir_lower::initializer_reads::emit_class_constant_evaluation(ctx, &owner, &name, LineSource::Static(span));
        }
        return;
    }
    let trait_constants = if ctx.classes.contains_key(class_name) {
        Vec::new()
    } else {
        crate::ir_lower::initializer_reads::trait_constants(class_name)
            .into_iter()
            .filter(|(_, value)| reaches_deprecated_read_in(ctx, Some(class_name), value))
            .collect()
    };
    if ctx.classes.contains_key(class_name) {
        crate::ir_lower::property_default_errors::emit_initialization_deprecations(ctx, class_name, span);
    } else if !trait_constants.is_empty() || entries.iter().any(|entry| reaching(ctx, &entry)) {
        let label = crate::ir_lower::property_default_errors::trait_initialization_label(class_name);
        let defaults: Vec<&ClassDefaultEntry> = entries.iter().filter(|entry| reaching(ctx, entry)).collect();
        crate::ir_lower::initializer_evaluation::emit_until_success(ctx, &label, span, |ctx| {
            // The trait's own constants first, held by the trait itself.
            for (name, value) in &trait_constants {
                let lone = crate::ir_lower::initializer_reads::lone_global_read(ctx, Some(class_name), value);
                let key = crate::ir_lower::initializer_evaluation::class_constant_once_key(class_name, name);
                let frame = InitializerFrame::top(true, LineSource::Static(span), lone, Some(key));
                emit_initializer_reads(ctx, value, Some(class_name), &frame);
            }
            for entry in &defaults {
                let default = entry.default.as_ref().expect("filtered on a default");
                let lone = crate::ir_lower::initializer_reads::lone_global_read(ctx, Some(&entry.declaring_class), default);
                let frame = InitializerFrame::top(true, LineSource::Static(span), lone, None);
                emit_initializer_reads(ctx, default, Some(&entry.declaring_class), &frame);
            }
        });
    }
    let statics: Vec<&ClassDefaultEntry> = entries.iter().filter(|entry| entry.is_static).collect();
    let ordered: Vec<&ClassDefaultEntry> = if ctx.classes.contains_key(class_name) {
        crate::ir_lower::initializer_reads::class_static_default_names(ctx, class_name)
            .into_iter()
            .filter_map(|name| statics.iter().copied().find(|entry| entry.name == name))
            .collect()
    } else {
        statics
    };
    let replayed: Vec<&ClassDefaultEntry> = ordered.into_iter().filter(|entry| reaching(ctx, entry)).collect();
    for entry in replayed {
        let default = entry.default.as_ref().expect("filtered on a default");
        let lone = crate::ir_lower::initializer_reads::lone_global_read(ctx, Some(&entry.declaring_class), default);
        let frame = InitializerFrame::top(true, LineSource::Static(span), lone, None);
        emit_initializer_reads(ctx, default, Some(&entry.declaring_class), &frame);
    }
}

/// Materializes visible method names from compact data instead of per-method EIR push sequences.
fn materialize_class_methods(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &str,
    expr: &Expr,
) -> LoweredValue {
    let names = visible_class_method_names(ctx, class_name);
    if names.len() > 1 {
        // PHP identifiers cannot contain NUL. Keep declaration order and spelling in one
        // literal, then use the typed splitter to create independently owned string slots.
        // Dynamic dispatch can contain hundreds of classes at each source call site, so
        // expanding every method into ArrayPush instructions makes the EIR graph needlessly large.
        let separator = lower_string_literal(ctx, "\0", expr);
        let encoded = lower_string_literal(ctx, &names.join("\0"), expr);
        let limit = lower_int_literal(ctx, i64::MAX, expr);
        let target = crate::ir::RuntimeFnId::Explode;
        return ctx.emit_value(
            Op::RuntimeCall,
            vec![separator.value, encoded.value, limit.value],
            Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::Function(target))),
            PhpType::Array(Box::new(PhpType::Str)),
            target.effects(),
            Some(expr.span),
        );
    }
    // Empty metadata must produce [], not explode's [""]. A singleton is cheaper to
    // materialize directly than to enter the general splitter.
    let items = names
        .into_iter()
        .map(|method| Expr::new(ExprKind::StringLiteral(method), expr.span))
        .collect::<Vec<_>>();
    lower_array_literal_with_expected_type(ctx, &Expr::new(ExprKind::ArrayLiteral(items), expr.span), PhpType::Str)
}

/// Extracts a literal named class from one already normalized argument expression.
fn literal_class_argument(argument: &Expr) -> Option<String> {
    match &argument.kind {
        ExprKind::StringLiteral(class_name) => {
            Some(class_name.trim_start_matches('\\').to_string())
        }
        ExprKind::ClassConstant { receiver } => match receiver {
            StaticReceiver::Named(name) => {
                Some(name.as_str().trim_start_matches('\\').to_string())
            }
            // A generic receiver is rewritten to its instantiated name before lowering, so one
            // reaching here belongs to a template body that is stripped rather than emitted.
            StaticReceiver::Self_
            | StaticReceiver::Static
            | StaticReceiver::Parent
            | StaticReceiver::Generic(_)
            | StaticReceiver::Dynamic(_) => None,
        },
        _ => None,
    }
}

/// Resolves a case-insensitive class-like name to its canonical declaration spelling.
fn resolved_class_name(ctx: &LoweringContext<'_, '_>, requested: &str) -> Option<String> {
    let key = php_symbol_key(requested);
    ctx.classes
        .keys()
        .chain(ctx.interfaces.keys())
        .chain(ctx.enums.keys())
        .chain(ctx.declared_trait_names.iter())
        .find(|candidate| php_symbol_key(candidate.trim_start_matches('\\')) == key)
        .cloned()
}

/// Collects method names visible from the current lexical class.
fn visible_class_method_names(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
) -> Vec<String> {
    let mut names = if let Some(info) = ctx.classes.get(class_name) {
        // Zend's function-table order: own methods, the parent's table, then trait methods.
        let mut order = crate::types::method_order::zend_method_table_order(
            class_name,
            ctx.classes,
            &|class| {
                crate::types::method_order::trait_imported_method_keys(
                    class,
                    ctx.declared_trait_methods,
                    &|method: &crate::ir::TraitMethodInfo| method.span,
                )
            },
        );
        if ctx.enums.contains_key(class_name) {
            order.extend(["cases", "from", "tryfrom"].map(str::to_string));
        }
        // Compiler-injected classes may have signatures without source declarations.
        // Keep their fallback deterministic without sorting user-declared methods.
        let mut fallback = info.methods.keys().chain(info.static_methods.keys()).cloned().collect::<Vec<_>>();
        fallback.sort_unstable();
        order.extend(fallback);
        order.iter()
            .filter(|method| info.methods.contains_key(*method) || info.static_methods.contains_key(*method))
            .filter(|method| {
                let declaring = info.method_declaring_classes.get(*method)
                    .and_then(|class| ctx.classes.get(class)).unwrap_or(info);
                !declaring.is_property_hook_method(method)
            })
            // Compiler-generated prelude helpers are implementation details, not part of the
            // PHP reflection surface. The fallback above re-adds them from the method maps.
            .filter(|method| !method.starts_with("__elephc_"))
            .filter(|method| class_method_visible(ctx, class_name, info, method))
            .filter(|method| {
                let declaring = info.method_declaring_classes.get(*method)
                    .or_else(|| info.static_method_declaring_classes.get(*method))
                    .map(String::as_str)
                    .unwrap_or(class_name);
                [class_name, declaring].iter().all(|owner| {
                    elephc_builtin_contract::lookup_class(owner)
                        .is_none_or(|class| class.method_is_php_visible(method))
                })
            })
            .map(|method| class_method_display_name(ctx, class_name, info, method))
            .collect::<Vec<_>>()
    } else if let Some(info) = ctx.interfaces.get(class_name) {
        let mut methods = info.method_decls.iter().map(|method| method.name.clone()).collect::<Vec<_>>();
        for parent in &info.parents {
            methods.extend(visible_class_method_names(ctx, parent));
        }
        methods.extend(info.method_order.iter().chain(info.static_method_order.iter()).cloned());
        methods
    } else if let Some(methods) = ctx
        .declared_trait_methods
        .iter()
        .find(|(candidate, _)| candidate.eq_ignore_ascii_case(class_name))
        .map(|(_, methods)| methods)
    {
        let mut methods = methods.values().collect::<Vec<_>>();
        methods.sort_by_key(|method| method.declaration_order);
        methods.into_iter()
            .filter(|method| property_visible(ctx, class_name, &method.visibility))
            .filter(|method| !ctx.declared_trait_properties.get(class_name).is_some_and(|properties| {
                properties.iter().any(|property| property.hooks.matches_accessor(&property.name, &method.declared_name))
            }))
            .map(|method| method.declared_name.clone())
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let mut seen = HashSet::default();
    names.retain(|name| seen.insert(php_symbol_key(name)));
    names
}

/// Restores the source spelling of a flattened method-map key from its declaring class.
fn class_method_display_name(
    ctx: &LoweringContext<'_, '_>,
    lookup_class: &str,
    info: &crate::types::ClassInfo,
    method: &str,
) -> String {
    let declaring_class = info
        .method_declaring_classes
        .get(method)
        .or_else(|| info.static_method_declaring_classes.get(method))
        .map(String::as_str)
        .unwrap_or(lookup_class);
    ctx.classes
        .get(declaring_class)
        .into_iter()
        .flat_map(|declaring| declaring.method_decls.iter())
        .find(|declaration| php_symbol_key(&declaration.name) == php_symbol_key(method))
        .map(|declaration| declaration.name.clone())
        .unwrap_or_else(|| {
            if ctx.enums.contains_key(lookup_class) && method == "tryfrom" {
                "tryFrom".to_string()
            } else {
                method.to_string()
            }
        })
}

/// Returns whether one class method is visible from the current lexical class.
fn class_method_visible(
    ctx: &LoweringContext<'_, '_>,
    lookup_class: &str,
    info: &crate::types::ClassInfo,
    method: &str,
) -> bool {
    let (visibility, declaring_class) = if info.methods.contains_key(method) {
        (
            info.method_visibilities
                .get(method)
                .unwrap_or(&Visibility::Public),
            info.method_declaring_classes
                .get(method)
                .map(String::as_str)
                .unwrap_or(lookup_class),
        )
    } else {
        (
            info.static_method_visibilities
                .get(method)
                .unwrap_or(&Visibility::Public),
            info.static_method_declaring_classes
                .get(method)
                .map(String::as_str)
                .unwrap_or(lookup_class),
        )
    };
    property_visible(ctx, declaring_class, visibility)
}

/// Throws PHP's catchable TypeError for a runtime string that names no known class-like symbol.
fn lower_invalid_class_introspection_throw(
    ctx: &mut LoweringContext<'_, '_>,
    kind: ClassIntrospectionKind,
    name_var: &Expr,
    name_slot: LocalSlotId,
    expr: &Expr,
) {
    let message = match kind {
        ClassIntrospectionKind::Variables => Expr::new(
            ExprKind::BinaryOp {
                left: Box::new(Expr::new(
                    ExprKind::BinaryOp {
                        left: Box::new(Expr::new(
                            ExprKind::StringLiteral(
                                "get_class_vars(): Argument #1 ($class) must be a valid class name, "
                                    .to_string(),
                            ),
                            expr.span,
                        )),
                        op: BinOp::Concat,
                        right: Box::new(name_var.clone()),
                    },
                    expr.span,
                )),
                op: BinOp::Concat,
                right: Box::new(Expr::new(
                    ExprKind::StringLiteral(" given".to_string()),
                    expr.span,
                )),
            },
            expr.span,
        ),
        ClassIntrospectionKind::Methods => Expr::new(
            ExprKind::StringLiteral(
                "get_class_methods(): Argument #1 ($object_or_class) must be an object or a valid class name, string given"
                    .to_string(),
            ),
            expr.span,
        ),
    };
    let exception = Expr::new(
        ExprKind::NewObject {
            class_name: Name::unqualified("TypeError"),
            args: vec![message],
        },
        expr.span,
    );
    let exception = lower_expr(ctx, &exception);
    // The message already copied the name, so the dispatch owner can be retired here. Doing it
    // before the throw is what a same-frame catch needs: it keeps the PHP activation alive, so
    // no frame cleanup would otherwise release this slot.
    retire_owned_call_operand(ctx, name_slot, expr.span);
    ctx.builder.terminate(Terminator::Throw {
        value: exception.value,
    });
}

/// Preserves the lexical owner of a visible property default through metadata projection.
struct ClassDefaultEntry {
    name: String,
    declaring_class: String,
    default: Option<Expr>,
    /// Whether the entry is a static property.
    is_static: bool,
}

/// Collects visible instance and static property defaults in physical declaration order.
fn visible_class_default_entries(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
) -> Vec<ClassDefaultEntry> {
    if ctx.interfaces.contains_key(class_name) {
        return Vec::new();
    }
    if ctx.enums.contains_key(class_name) && !ctx.classes.contains_key(class_name) {
        let mut names = vec!["name"];
        if ctx
            .enums
            .get(class_name)
            .is_some_and(|info| info.backing_type.is_some())
        {
            names.push("value");
        }
        return names.into_iter().map(|name| ClassDefaultEntry {
            name: name.to_string(), declaring_class: class_name.to_string(), default: None,
            is_static: false,
        }).collect();
    }
    let Some(info) = ctx.classes.get(class_name) else {
        return ctx.declared_trait_properties.get(class_name).into_iter()
            .flat_map(|properties| {
                properties.iter().filter(|property| !property.is_static)
                    .chain(properties.iter().filter(|property| property.is_static))
            })
            .filter(|property| property_visible(ctx, class_name, &property.visibility))
            .filter(|property| !property.hooks.is_virtual())
            .map(|property| ClassDefaultEntry {
                name: property.name.clone(), declaring_class: class_name.to_string(),
                default: property.default.clone(),
                is_static: property.is_static,
            })
            .collect();
    };
    let mut entries = Vec::new();
    let mut seen = HashSet::default();
    for (index, (property, _)) in info.properties.iter().enumerate() {
        if info.visible_property_index(property) != Some(index)
            || info.property_is_virtual(property)
            || !seen.insert(property.clone())
            || !instance_property_visible(ctx, class_name, info, property)
        {
            continue;
        }
        entries.push(ClassDefaultEntry {
            name: property.clone(),
            declaring_class: info.property_declaring_classes.get(property)
                .cloned().unwrap_or_else(|| class_name.to_string()),
            default: info.defaults.get(index).cloned().flatten(),
            is_static: false,
        });
    }
    let instance_count = entries.len();
    for (index, (property, _)) in info.static_properties.iter().enumerate() {
        if !seen.insert(property.clone()) || !static_property_visible(ctx, class_name, info, property)
        {
            continue;
        }
        entries.push(ClassDefaultEntry {
            name: property.clone(),
            declaring_class: info.static_property_declaring_classes.get(property)
                .cloned().unwrap_or_else(|| class_name.to_string()),
            default: info.static_defaults.get(index).cloned().flatten(),
            is_static: true,
        });
    }
    // php lists the instance properties, then the static ones, each in reflection order: the
    // class's own declarations as written, then what it inherits. The storage layouts above are
    // parent-first, so `class B extends A { public $b; }` answered `a, b` where php says `b, a`.
    //
    // A PRIVATE property of an ancestor is not in the class's reflection list, yet `get_class_vars()`
    // reports it from inside that ancestor's own scope -- where php keeps it at its place in the
    // ancestor's table, not after everything else. Such an entry inherits the position of the
    // nearest property before it in the physical layout (which is parent-first), so
    // `class P { public $b; private $c; public $n; }` still lists `b, c, n` for a child.
    let reflection_position = |name: &str| {
        info.reflection_properties
            .iter()
            .position(|listed| listed == name)
    };
    let order_key = |group: &[ClassDefaultEntry]| {
        let mut previous: i64 = -1;
        group
            .iter()
            .map(|entry| match reflection_position(&entry.name) {
                Some(position) => {
                    previous = position as i64;
                    (previous, 0u8)
                }
                None => (previous, 1u8),
            })
            .collect::<Vec<_>>()
    };
    for range in [0..instance_count, instance_count..entries.len()] {
        let keys = order_key(&entries[range.clone()]);
        let mut keyed: Vec<_> = entries.drain(range.clone()).zip(keys).collect();
        keyed.sort_by_key(|(_, key)| *key);
        for (offset, (entry, _)) in keyed.into_iter().enumerate() {
            entries.insert(range.start + offset, entry);
        }
    }
    entries
}

/// Returns whether an instance property is visible from the current lexical class.
fn instance_property_visible(
    ctx: &LoweringContext<'_, '_>,
    lookup_class: &str,
    info: &crate::types::ClassInfo,
    property: &str,
) -> bool {
    let declaring = info
        .property_declaring_classes
        .get(property)
        .map(String::as_str)
        .unwrap_or(lookup_class);
    let visibility = info
        .property_visibilities
        .get(property)
        .unwrap_or(&Visibility::Public);
    property_visible(ctx, declaring, visibility)
}

/// Returns whether a static property is visible from the current lexical class.
fn static_property_visible(
    ctx: &LoweringContext<'_, '_>,
    lookup_class: &str,
    info: &crate::types::ClassInfo,
    property: &str,
) -> bool {
    let declaring = info
        .static_property_declaring_classes
        .get(property)
        .map(String::as_str)
        .unwrap_or(lookup_class);
    let visibility = info
        .static_property_visibilities
        .get(property)
        .unwrap_or(&Visibility::Public);
    property_visible(ctx, declaring, visibility)
}

/// Applies PHP property visibility to one reflected default entry.
fn property_visible(
    ctx: &LoweringContext<'_, '_>,
    declaring_class: &str,
    visibility: &Visibility,
) -> bool {
    match visibility {
        Visibility::Public => true,
        Visibility::Private => ctx.current_class.as_deref() == Some(declaring_class),
        Visibility::Protected => ctx.current_class.as_deref().is_some_and(|current| {
            current == declaring_class
                || class_is_descendant(ctx, current, declaring_class)
                || class_is_descendant(ctx, declaring_class, current)
        }),
    }
}

/// Returns whether one resolved class descends from another.
fn class_is_descendant(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    ancestor: &str,
) -> bool {
    let mut current = ctx.classes.get(class_name).and_then(|info| info.parent.as_deref());
    while let Some(parent) = current {
        if parent == ancestor {
            return true;
        }
        current = ctx.classes.get(parent).and_then(|info| info.parent.as_deref());
    }
    false
}
