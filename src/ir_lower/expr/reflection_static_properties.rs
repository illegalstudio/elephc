//! Purpose:
//! ReflectionClass static-property reads, writes, and metadata.
//!
//! Called from:
//! - `crate::ir_lower::expr`.
//!
//! Key details:
//! - Preserves source-order evaluation, EIR typing, effects, and ownership contracts.

use super::*;

/// Lowers `ReflectionClass::getStaticProperties()` to a live static-property map.
pub(super) fn lower_reflection_class_get_static_properties(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    if !args.is_empty() {
        return None;
    }
    let properties = reflection_class_static_property_map_entries(ctx, class_name)?;
    let hash_ty = PhpType::AssocArray {
        key: Box::new(PhpType::Str),
        value: Box::new(PhpType::Mixed),
    };
    let owner = ctx.declare_owned_hidden_temp(hash_ty.clone());
    let hash = ctx.emit_value(
        Op::HashNew,
        Vec::new(),
        Some(Immediate::Capacity(properties.len() as u32)),
        hash_ty.clone(),
        Op::HashNew.default_effects(),
        Some(expr.span),
    );
    ctx.store_local(&owner, hash, hash_ty, Some(expr.span));
    for (property, declaring_class, property_ty) in properties {
        let initialized = lower_reflection_static_property_initialized_by_class_name(
            ctx, &declaring_class, &property, expr);
        let present = ctx.builder.create_named_block("reflection.statics.present", Vec::new());
        let next = ctx.builder.create_named_block("reflection.statics.omitted", Vec::new());
        ctx.builder.terminate(Terminator::CondBr { cond: initialized.value,
            then_target: present, then_args: Vec::new(), else_target: next, else_args: Vec::new() });
        ctx.builder.position_at_end(present);
        let key_expr = Expr::new(ExprKind::StringLiteral(property.clone()), expr.span);
        let key = lower_string_literal(ctx, &property, &key_expr);
        let value = lower_reflection_static_property_get_by_class_name(
            ctx,
            &declaring_class,
            &property,
            property_ty,
            expr,
        );
        let value = box_value_as_mixed(ctx, value, expr.span);
        ctx.emit_void(
            Op::HashSet,
            vec![hash.value, key.value, value.value],
            None,
            Op::HashSet.default_effects(),
            Some(expr.span),
        );
        branch_to(ctx, next);
        ctx.builder.position_at_end(next);
    }
    Some(take_owned_temp(ctx, &owner, expr.span))
}

/// Lowers `ReflectionClass::getStaticPropertyValue()` to a live static-property read.
pub(super) fn lower_reflection_class_get_static_property_value(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let (property, default) = reflection_class_get_static_property_value_args(args)?;
    let target = reflection_class_static_property_target(ctx, class_name, &property);
    if target.is_some() && default.is_some() {
        // The generic call evaluates the default and then initializes the reflected class.
        return None;
    }
    // php-src evaluates the arguments, then initializes the reflected class, then reads the
    // property or reports it missing.
    let default = default.map(|default| lower_expr(ctx, &default));
    if let Some(error) = crate::ir_lower::property_default_errors::for_class(ctx, class_name, expr.span) {
        if let Some(default) = default {
            crate::ir_lower::ownership::release_if_owned(ctx, default, Some(expr.span));
        }
        return Some(error);
    }
    if let Some((declaring_class, property_ty)) = target {
        return Some(lower_reflection_static_property_get_by_class_name(
            ctx,
            &declaring_class,
            &property,
            property_ty,
            expr,
        ));
    }
    Some(match default {
        Some(default) => default,
        None => lower_reflection_class_missing_static_property(ctx, class_name, &property, expr),
    })
}

/// Lowers `ReflectionClass::setStaticPropertyValue()` to a live static-property write.
pub(super) fn lower_reflection_class_set_static_property_value(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &str,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let (property, value) = reflection_class_set_static_property_value_args(args)?;
    if ctx.classes.get(class_name.trim_start_matches('\\')).is_some_and(|class| {
        !reflection_static_property_is_visible(class, class_name, &property)
    }) {
        let value = lower_expr(ctx, &value);
        crate::ir_lower::ownership::release_if_owned(ctx, value, Some(expr.span));
        return Some(lower_reflection_class_missing_static_property(ctx, class_name, &property, expr));
    }
    let (declaring_class, property_ty) =
        reflection_class_static_property_target(ctx, class_name, &property)?;
    let value = lower_expr(ctx, &value);
    // php-src initializes the reflected class after evaluating the arguments.
    if let Some(error) = crate::ir_lower::property_default_errors::for_class(ctx, class_name, expr.span) {
        crate::ir_lower::ownership::release_if_owned(ctx, value, Some(expr.span));
        return Some(error);
    }
    // PHP null or a packed record address bound for a pointer slot becomes the stored word.
    let value = ctx.retype_packed_address_for_pointer_sink(value, &property_ty, Some(expr.span));
    store_reflection_static_property_by_class_name(
        ctx,
        &declaring_class,
        &property,
        value.value,
        expr.span,
    );
    Some(lower_null(ctx, expr))
}

/// Lowers a missing static-property lookup to PHP's catchable ReflectionException.
pub(super) fn lower_reflection_class_missing_static_property(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &str,
    property: &str,
    expr: &Expr,
) -> LoweredValue {
    let message = format!(
        "Property {}::${} does not exist",
        class_name.trim_start_matches('\\'),
        property
    );
    let exception = Expr::new(
        ExprKind::NewObject {
            class_name: Name::unqualified("ReflectionException"),
            args: vec![Expr::new(ExprKind::StringLiteral(message), expr.span)],
        },
        expr.span,
    );
    let placeholder = lower_null(ctx, expr);
    let exception = lower_expr(ctx, &exception);
    ctx.builder.terminate(Terminator::Throw {
        value: exception.value,
    });
    placeholder
}

/// Returns synthetic array entries for current static-property values on a reflected class.
pub(super) fn reflection_class_static_property_map_entries(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
) -> Option<Vec<(String, String, PhpType)>> {
    let mut names = Vec::new();
    let mut seen = std::collections::HashSet::new();
    collect_static_property_names(ctx, class_name, 0, &mut names, &mut seen);
    let mut entries = Vec::with_capacity(names.len());
    for property in names {
        let declaring_class = static_property_declaring_class(ctx, class_name, &property)
            .unwrap_or_else(|| class_name.trim_start_matches('\\').to_string());
        let property_ty = ctx
            .classes
            .get(declaring_class.trim_start_matches('\\'))
            .and_then(|info| {
                info.static_properties
                    .iter()
                    .find(|(name, _)| name == &property)
                    .map(|(_, ty)| ty)
            })?;
        let property_ty = normalize_value_php_type(crate::types::eir_value_php_type(property_ty));
        entries.push((property, declaring_class, property_ty));
    }
    Some(entries)
}

/// Appends a class's own static properties, then its ancestors', excluding private inheritance.
fn collect_static_property_names(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    depth: usize,
    names: &mut Vec<String>,
    seen: &mut std::collections::HashSet<String>,
) {
    if depth > ctx.classes.len() {
        return;
    }
    let Some(info) = ctx.classes.get(class_name.trim_start_matches('\\')) else {
        return;
    };
    for name in &info.property_initialization_order {
        if !info
            .static_properties
            .iter()
            .any(|(property, _)| property == name)
        {
            continue;
        }
        if info
            .static_property_declaring_classes
            .get(name)
            .is_some_and(|declaring| declaring != class_name.trim_start_matches('\\'))
        {
            continue;
        }
        if depth > 0
            && matches!(
                info.static_property_visibilities.get(name),
                Some(crate::parser::ast::Visibility::Private)
            )
        {
            continue;
        }
        if !reflection_static_property_is_visible(info, class_name, name) {
            continue;
        }
        if seen.insert(name.clone()) {
            names.push(name.clone());
        }
    }
    if let Some(parent) = info.parent.as_deref() {
        if parent.trim_start_matches('\\') != class_name.trim_start_matches('\\') {
            collect_static_property_names(ctx, parent, depth + 1, names, seen);
        }
    }
}

/// Returns the class that declares a visible static property.
fn static_property_declaring_class(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    property: &str,
) -> Option<String> {
    let mut current = class_name.trim_start_matches('\\');
    for _ in 0..=ctx.classes.len() {
        let info = ctx.classes.get(current)?;
        if info.static_properties.iter().any(|(name, _)| name == property) {
            return info
                .static_property_declaring_classes
                .get(property)
                .cloned()
                .or_else(|| Some(current.to_string()));
        }
        current = info.parent.as_deref()?.trim_start_matches('\\');
    }
    None
}

/// Boxes a concrete PHP value into the runtime `Mixed` cell representation.
pub(super) fn box_value_as_mixed(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    span: Span,
) -> LoweredValue {
    if ctx.builder.value_php_type(value.value).codegen_repr() == PhpType::Mixed {
        return value;
    }
    ctx.emit_value(
        Op::MixedBox,
        vec![value.value],
        None,
        PhpType::Mixed,
        Op::MixedBox.default_effects(),
        Some(span),
    )
}

/// Returns the literal property name and optional explicit default argument for a get call.
pub(super) fn reflection_class_get_static_property_value_args(
    args: &[Expr],
) -> Option<(String, Option<Expr>)> {
    let args = reflection_class_new_instance_args(args);
    if args.iter().any(is_spread_arg) {
        return None;
    }
    let (name, default) =
        reflection_class_static_property_regular_args(&args, "name", Some("default"))?;
    let property = reflection_class_static_property_name_arg(name.as_ref()?)?;
    Some((property, default))
}

/// Returns the literal property name and value expression for a set call.
pub(super) fn reflection_class_set_static_property_value_args(args: &[Expr]) -> Option<(String, Expr)> {
    let args = reflection_class_new_instance_args(args);
    if args.iter().any(is_spread_arg) {
        return None;
    }
    let (name, value) =
        reflection_class_static_property_regular_args(&args, "name", Some("value"))?;
    let property = reflection_class_static_property_name_arg(name.as_ref()?)?;
    let value = value?;
    Some((property, value))
}

/// Normalizes supported static-property method arguments into parameter order.
pub(super) fn reflection_class_static_property_regular_args(
    args: &[Expr],
    first_name: &str,
    second_name: Option<&str>,
) -> Option<(Option<Expr>, Option<Expr>)> {
    if !crate::types::call_args::has_named_args(args) {
        return match args {
            [first] => Some((Some(first.clone()), None)),
            [first, second] => Some((Some(first.clone()), Some(second.clone()))),
            _ => None,
        };
    }

    let mut first = None;
    let mut second = None;
    for arg in args {
        match &arg.kind {
            ExprKind::NamedArg { name, value } if php_symbol_key(name) == first_name => {
                first = Some((**value).clone());
            }
            ExprKind::NamedArg { name, value }
                if second_name.is_some_and(|expected| php_symbol_key(name) == expected) =>
            {
                second = Some((**value).clone());
            }
            _ => return None,
        }
    }
    Some((first, second))
}

/// Extracts a literal property name from a ReflectionClass static-property call argument.
pub(super) fn reflection_class_static_property_name_arg(arg: &Expr) -> Option<String> {
    match &arg.kind {
        ExprKind::StringLiteral(name) => Some(name.clone()),
        _ => None,
    }
}

/// Returns the declaring class and retained PHP type for one reflected static property.
pub(super) fn reflection_class_static_property_target(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    property: &str,
) -> Option<(String, PhpType)> {
    let class_info = ctx.classes.get(class_name.trim_start_matches('\\'))?;
    if !reflection_static_property_is_visible(class_info, class_name, property) {
        return None;
    }
    let property_ty = class_info
        .static_properties
        .iter()
        .find(|(name, _)| name == property)
        .map(|(_, property_ty)| normalize_value_php_type(crate::types::eir_value_php_type(property_ty)))?;
    let declaring_class = class_info
        .static_property_declaring_classes
        .get(property)
        .cloned()
        .unwrap_or_else(|| class_name.trim_start_matches('\\').to_string());
    Some((declaring_class, property_ty))
}

/// Keeps the FTP factory's implementation state out of direct static reflection.
fn reflection_static_property_is_visible(
    class_info: &crate::types::ClassInfo,
    class_name: &str,
    property: &str,
) -> bool {
    let class_name = class_name.trim_start_matches('\\');
    !(class_info.is_internal && crate::ftp_prelude::owns_private_members(class_name)
        && elephc_builtin_contract::lookup_class(class_name)
            .is_some_and(|class| class.property_is_hidden(property)))
}

/// Emits a visibility-bypassing reflection static-property read.
pub(super) fn lower_reflection_static_property_get_by_class_name(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &str,
    property: &str,
    result_type: PhpType,
    expr: &Expr,
) -> LoweredValue {
    lower_static_property_get_by_class_name_with_op(
        ctx,
        class_name,
        property,
        result_type,
        expr,
        Op::LoadReflectionStaticProperty,
    )
}

/// Emits a visibility-bypassing static-property initialization probe.
pub(super) fn lower_reflection_static_property_initialized_by_class_name(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &str,
    property: &str,
    expr: &Expr,
) -> LoweredValue {
    lower_static_property_get_by_class_name_with_op(
        ctx,
        class_name,
        property,
        PhpType::Bool,
        expr,
        Op::ReflectionStaticPropertyInitialized,
    )
}

/// Emits a static-property read using the requested static-property opcode.
pub(super) fn lower_static_property_get_by_class_name_with_op(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &str,
    property: &str,
    result_type: PhpType,
    expr: &Expr,
    op: Op,
) -> LoweredValue {
    if let Some(error) = crate::ir_lower::property_default_errors::for_class(ctx, class_name, expr.span) {
        return error;
    }
    let data = ctx.intern_string(&format!("{}::{}", class_name, property));
    ctx.emit_value(
        op,
        Vec::new(),
        Some(Immediate::Data(data)),
        result_type,
        op.default_effects(),
        Some(expr.span),
    )
}

/// Emits a visibility-bypassing reflection static-property write.
pub(super) fn store_reflection_static_property_by_class_name(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &str,
    property: &str,
    value: ValueId,
    span: Span,
) {
    store_static_property_by_class_name_with_op(
        ctx,
        class_name,
        property,
        value,
        span,
        Op::StoreReflectionStaticProperty,
    );
}

/// Rewrites a PHP null or packed record address bound for a pointer static property into the
/// pointer word its slot stores, as a direct `Class::$prop = ...` assignment does.
pub(super) fn retype_reflection_static_property_value(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &str,
    property: &str,
    value: LoweredValue,
    span: Span,
) -> LoweredValue {
    match reflection_class_static_property_target(ctx, class_name, property) {
        Some((_, property_ty)) => {
            ctx.retype_packed_address_for_pointer_sink(value, &property_ty, Some(span))
        }
        None => value,
    }
}

/// Emits a static-property write using the requested static-property opcode.
pub(super) fn store_static_property_by_class_name_with_op(
    ctx: &mut LoweringContext<'_, '_>,
    class_name: &str,
    property: &str,
    value: ValueId,
    span: Span,
    op: Op,
) {
    if crate::ir_lower::property_default_errors::for_class(ctx, class_name, span).is_some() {
        return;
    }
    let (value, argument_pins) = if reflection_class_static_property_target(ctx, class_name, property)
        .is_some_and(|(_, ty)| ty.codegen_repr() == PhpType::Mixed)
    {
        let source = LoweredValue { value, ir_type: ctx.builder.value_type(value) };
        // Reflection is a call: its by-value argument remains alive until the setter returns,
        // independently of the destination publisher's consuming owner.
        let argument = ctx.box_value_as_mixed(source, PhpType::Mixed, Some(span));
        let argument_pins = super::pin_in_flight_owners(ctx, &[argument.value], span);
        let stored = ctx.emit_value(Op::MixedClone, vec![argument.value], None, PhpType::Mixed,
            Op::MixedClone.default_effects(), Some(span));
        (stored.value, argument_pins)
    } else { (value, Vec::new()) };
    let data = ctx.intern_string(&format!("{}::{}", class_name, property));
    let pins = super::pin_in_flight_owners(ctx, &[value], span);
    let strict = ctx.builder.emit_const_bool(op != Op::StoreReflectionStaticProperty
        && crate::source::current_strict_types());
    let mut operands = vec![value, strict];
    if let Some(owner) = super::pinned_transfer_owner(ctx, &pins, span) { operands.push(owner); }
    ctx.emit_void(
        op,
        operands,
        Some(Immediate::Data(data)),
        op.default_effects(),
        Some(span),
    );
    super::unpin_in_flight_owners(ctx, pins, span);
    super::call_operand_owners::release_pinned_in_flight_owners(ctx, argument_pins, span);
}
