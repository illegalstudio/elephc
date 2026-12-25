//! Purpose:
//! Static-property reads, writes, and property type lookup.
//!
//! Called from:
//! - `crate::ir_lower::stmt`.
//!
//! Key details:
//! - Preserves statement ordering, CFG shape, EIR effects, and ownership contracts.

use super::*;

/// Loads a static property value through a high-level EIR read.
pub(super) fn load_static_property(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    property: &str,
    span: Span,
) -> LoweredValue {
    load_static_property_as(ctx, receiver, property, PhpType::Mixed, span)
}

/// Loads a static property value using known PHP metadata.
pub(super) fn load_static_property_as(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    property: &str,
    php_type: PhpType,
    span: Span,
) -> LoweredValue {
    if let Some(error) = crate::ir_lower::property_default_errors::for_receiver(ctx, receiver, span) {
        return error;
    }
    let name = format!("{}::{}", receiver_name(receiver), property);
    let data = ctx.intern_string(&name);
    ctx.emit_value(
        Op::LoadStaticProperty,
        Vec::new(),
        Some(Immediate::Data(data)),
        php_type,
        Op::LoadStaticProperty.default_effects(),
        Some(span),
    )
}

/// Stores a static property value through a high-level EIR write.
pub(super) fn store_static_property(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    property: &str,
    value: crate::ir::ValueId,
    span: Span,
) {
    if crate::ir_lower::property_default_errors::for_receiver(ctx, receiver, span).is_some() {
        return;
    }
    let name = format!("{}::{}", receiver_name(receiver), property);
    let data = ctx.intern_string(&name);
    let pins = crate::ir_lower::expr::pin_in_flight_owners(ctx, &[value], span);
    let strict = ctx.builder.emit_const_bool(crate::source::current_strict_types());
    let mut operands = vec![value, strict];
    if let Some(owner) = crate::ir_lower::expr::pinned_transfer_owner(ctx, &pins, span) { operands.push(owner); }
    ctx.emit_void(
        Op::StoreStaticProperty,
        operands,
        Some(Immediate::Data(data)),
        Op::StoreStaticProperty.default_effects(),
        Some(span),
    );
    crate::ir_lower::expr::unpin_in_flight_owners(ctx, pins, span);
}

/// Checks a boxed value assigned to a static property declared `Closure` (alone or in a nullable
/// or class union), throwing PHP's `Cannot assign T to property C::$p of type Closure`.
///
/// A plain `Closure` slot stores the raw descriptor, so the accepted value is unboxed; a
/// nullable or union slot keeps the box. A plain `callable(T): U` slot converts a value declared
/// `callable` instead of checking it. Any other property type returns `source` unchanged.
pub(super) fn guard_static_closure_store(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    property: &str,
    source: LoweredValue,
    span: Span,
) -> LoweredValue {
    if !matches!(source.ir_type, IrType::Heap(crate::ir::IrHeapKind::Mixed | crate::ir::IrHeapKind::Union))
        || crate::types::object_boundary::proven_closure_source(&ctx.builder.value_php_type(source.value))
    {
        return source;
    }
    let Some((class_name, declared, boundary)) = static_receiver_class_name(ctx, receiver).and_then(|class| {
        let info = ctx.classes.get(class.as_str())?;
        let (_, ty) = info.static_properties.iter().find(|(name, _)| name == property)?;
        let owner = info.static_property_declaring_classes.get(property).unwrap_or(&class);
        info.declared_static_properties.contains(property).then(|| (
            owner.clone(), ty.clone(),
            crate::types::object_boundary::closure_property_boundary(info, property, ty),
        ))
    }) else {
        return source;
    };
    let Some(boundary) = boundary else {
        // A `callable(T): U` slot stores the descriptor of whichever callable it is given.
        return if declared == PhpType::Callable {
            crate::ir_lower::expr::normalize_declared_callable(ctx, source, span)
        } else {
            source
        };
    };
    let suffix = format!(
        " to property {}::${property} of type {}",
        class_name.trim_start_matches('\\'),
        crate::types::diagnostic_names::php_type_name(&declared),
    );
    let release = ctx.value_is_owning_temporary(source);
    let source = crate::ir_lower::object_boundary_checks::guard_runtime_object_value(
        ctx, source, &boundary, Expr::string_lit("Cannot assign "), &suffix, release, span,
    );
    if declared == PhpType::Callable {
        crate::ir_lower::expr::unbox_callable_param_storage(ctx, source, Some(span))
    } else {
        source
    }
}

/// Formats a static receiver for metadata immediates.
pub(super) fn receiver_name(receiver: &StaticReceiver) -> String {
    // A receiver written `Box<int>::of()` names `Box` until instantiation renames
    // it, and this pass can run on a generic function's template body — which is
    // walked and then stripped, never instantiated.
    let receiver = &receiver.written_class_receiver();
    match receiver {
        // A generic receiver is instantiated into an ordinary named one before type checking;
        // a template has no class to reach through.
        StaticReceiver::Generic(_) => unreachable!(
            "StaticReceiver::Generic must be instantiated by generics::classes"
        ),
        StaticReceiver::Named(name) => name.as_str().to_string(),
        StaticReceiver::Self_ => "self".to_string(),
        StaticReceiver::Static => "static".to_string(),
        StaticReceiver::Parent => "parent".to_string(),
        StaticReceiver::Dynamic(_) => "dynamic".to_string(),
    }
}

/// Resolves the declared PHP type of a static property for statement lowering.
pub(crate) fn static_property_type(
    ctx: &LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    property: &str,
) -> Option<PhpType> {
    let class_name = static_receiver_class_name(ctx, receiver)?;
    ctx.classes
        .get(class_name.as_str())?
        .static_properties
        .iter()
        .find(|(name, _)| name == property)
        .map(|(_, property_ty)| property_lowering_type(property_ty))
}

/// Resolves a static receiver to a concrete class name when lexical metadata is available.
pub(super) fn static_receiver_class_name(
    ctx: &LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
) -> Option<String> {
    // A receiver written `Box<int>::of()` names `Box` until instantiation renames
    // it, and this pass can run on a generic function's template body — which is
    // walked and then stripped, never instantiated.
    let receiver = &receiver.written_class_receiver();
    match receiver {
        // A generic receiver is instantiated into an ordinary named one before type checking;
        // a template has no class to reach through.
        StaticReceiver::Generic(_) => unreachable!(
            "StaticReceiver::Generic must be instantiated by generics::classes"
        ),
        StaticReceiver::Named(name) => Some(name.as_str().trim_start_matches('\\').to_string()),
        StaticReceiver::Self_ | StaticReceiver::Static => ctx.current_class.clone(),
        StaticReceiver::Parent => {
            let current = ctx.current_class.as_deref()?;
            ctx.classes
                .get(current)
                .and_then(|class_info| class_info.parent.clone())
        }
        StaticReceiver::Dynamic(_) => None,
    }
}

/// Resolves the declared PHP type of an object property for statement lowering.
pub(super) fn object_property_type(
    ctx: &LoweringContext<'_, '_>,
    object: crate::ir::ValueId,
    property: &str,
) -> Option<PhpType> {
    object_type_property_type(ctx, &ctx.builder.value_php_type(object), property)
}

/// Resolves the declared PHP type of a property on a receiver of the given static type.
pub(super) fn object_type_property_type(
    ctx: &LoweringContext<'_, '_>,
    object_ty: &PhpType,
    property: &str,
) -> Option<PhpType> {
    let (class_name, _) = crate::ir_lower::expr::singular_object_class(object_ty)?;
    if crate::types::builtin_classes::native_property_method(class_name, property,
        elephc_builtin_contract::ObjectProperty::Set, ctx.classes).is_some()
    { return None; }
    ctx.classes
        .get(class_name.trim_start_matches('\\'))?
        .visible_property(property)
        .map(|(_, (_, property_ty))| property_lowering_type(property_ty))
}

/// Preserves boxed PHP array metadata until statement lowering selects its mutation path.
fn property_lowering_type(php_type: &PhpType) -> PhpType {
    if php_type.is_php_array() {
        php_type.clone()
    } else {
        normalize_value_php_type(php_type.codegen_repr())
    }
}

/// Returns true when a property type uses concrete indexed-array storage.
pub(super) fn is_indexed_array_type(php_type: &PhpType) -> bool {
    matches!(php_type.codegen_repr(), PhpType::Array(_))
}

/// Returns true when a property type uses concrete associative-array storage.
pub(super) fn is_assoc_array_type(php_type: &PhpType) -> bool {
    matches!(php_type.codegen_repr(), PhpType::AssocArray { .. })
}

/// Normalizes non-materializable statement metadata to the EIR null sentinel type.
pub(super) fn normalize_value_php_type(php_type: PhpType) -> PhpType {
    if matches!(php_type, PhpType::Never) {
        PhpType::Void
    } else {
        php_type
    }
}
