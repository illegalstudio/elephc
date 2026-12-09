//! Purpose:
//! Static-property reads, writes, and property type lookup.
//!
//! Called from:
//! - `crate::ir_lower::stmt`.
//!
//! Key details:
//! - Preserves statement ordering, CFG shape, EIR effects, and ownership contracts.

use super::*;

/// Interns the `Class::property` metadata immediate of a static-property op, first running the
/// property's run-once default initializer when it has one.
///
/// A static default that names a class only the run time knows is moved into
/// `__elephc_static_init_<property>` by `crate::lazy_static_defaults`; php evaluates such a default
/// when the class is first used, which is exactly the first access this guards. Every static
/// property op interns its name through here, so no access can run ahead of the initializer.
pub(in crate::ir_lower) fn static_property_ref_data(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    property: &str,
) -> crate::ir::DataId {
    emit_lazy_static_default_guard(ctx, receiver, property);
    let name = format!("{}::{}", receiver_name(receiver), property);
    ctx.intern_string(&name)
}

/// Calls the receiver class's lazy initializer for `property`, when the class has one.
fn emit_lazy_static_default_guard(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    property: &str,
) {
    let Some(class_name) = static_receiver_class_name(ctx, receiver) else {
        return;
    };
    let method = crate::lazy_static_defaults::static_init_method_name(property);
    let has_initializer = ctx
        .classes
        .get(class_name.as_str())
        .is_some_and(|class_info| class_info.static_methods.contains_key(&method));
    if !has_initializer {
        return;
    }
    let call = Expr::new(
        ExprKind::StaticMethodCall {
            receiver: StaticReceiver::Named(crate::names::Name::unqualified(&class_name)),
            method,
            args: Vec::new(),
        },
        Span::dummy(),
    );
    let result = lower_expr(ctx, &call);
    crate::ir_lower::ownership::release_if_owned(ctx, result, None);
}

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
    let data = static_property_ref_data(ctx, receiver, property);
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
pub(in crate::ir_lower) fn store_static_property(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    property: &str,
    value: crate::ir::ValueId,
    span: Span,
) {
    if crate::ir_lower::property_default_errors::for_receiver(ctx, receiver, span).is_some() {
        return;
    }
    let data = static_property_ref_data(ctx, receiver, property);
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

/// Returns the class label of a runtime-named static-property op.
///
/// A `static::` receiver keeps the literal `static` so codegen can dispatch on the called
/// class (late static binding) instead of the lexical class the method was declared in.
pub(in crate::ir_lower) fn dynamic_static_property_label(
    ctx: &LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
) -> String {
    if matches!(receiver.written_class_receiver(), StaticReceiver::Static)
        && ctx.current_class.is_some()
    {
        return "static".to_string();
    }
    static_receiver_class_name(ctx, receiver).unwrap_or_else(|| receiver_name(receiver))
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
pub(in crate::ir_lower) fn object_property_type(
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

/// Returns a concrete receiver's DECLARED property type, before lowering normalizes it.
///
/// `property_lowering_type` collapses `?array` to `Mixed`, which is right for the slot's storage
/// but loses the array member auto-initialization needs to know what container to make.
pub(in crate::ir_lower) fn declared_object_property_type(
    ctx: &LoweringContext<'_, '_>,
    object: crate::ir::ValueId,
    property: &str,
) -> Option<PhpType> {
    let PhpType::Object(class_name) = ctx.builder.value_php_type(object) else {
        return None;
    };
    ctx.classes
        .get(class_name.trim_start_matches('\\'))?
        .visible_property(property)
        .map(|(_, (_, property_ty))| property_ty.clone())
}

/// Resolves an array-like property type for a receiver declared as bare PHP `object`.
pub(in crate::ir_lower) fn generic_object_array_property_type(
    ctx: &LoweringContext<'_, '_>,
    object: crate::ir::ValueId,
    property: &str,
) -> Option<PhpType> {
    let PhpType::Object(class_name) = ctx.builder.value_php_type(object) else {
        return None;
    };
    if !class_name.trim_start_matches('\\').is_empty() {
        return object_property_type(ctx, object, property);
    }
    let candidates = ctx
        .classes
        .values()
        .filter_map(|class_info| {
            class_info
                .visible_property(property)
                .map(|(_, (_, property_ty))| normalize_value_php_type(property_ty.clone()))
        })
        .filter(|property_ty| {
            matches!(
                property_ty.codegen_repr(),
                PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Mixed
            ) || matches!(
                property_ty.codegen_repr(),
                PhpType::Object(class_name) if class_name.trim_start_matches('\\').is_empty()
            ) || type_satisfies_array_access_for_ir(ctx, property_ty)
        })
        .collect::<Vec<_>>();
    let first = candidates.first()?.clone();
    if candidates
        .iter()
        .all(|candidate| {
            matches!(
                candidate.codegen_repr(),
                PhpType::Object(class_name) if class_name.trim_start_matches('\\').is_empty()
            ) || type_satisfies_array_access_for_ir(ctx, candidate)
        })
    {
        return Some(PhpType::Object("ArrayAccess".to_string()));
    }
    if candidates.iter().all(|candidate| candidate == &first) {
        return Some(first);
    }
    if candidates
        .iter()
        .all(|candidate| matches!(candidate.codegen_repr(), PhpType::Array(_)))
    {
        return Some(PhpType::Array(Box::new(PhpType::Mixed)));
    }
    if candidates
        .iter()
        .all(|candidate| matches!(candidate.codegen_repr(), PhpType::AssocArray { .. }))
    {
        return Some(PhpType::AssocArray {
            key: Box::new(PhpType::Mixed),
            value: Box::new(PhpType::Mixed),
        });
    }
    Some(PhpType::Mixed)
}

/// Preserves boxed PHP array metadata until statement lowering selects its mutation path.
///
/// A nullable object (`?WeakMap`, `?SplObjectStorage`) keeps its declared union too: its boxed
/// representation is `Mixed`, which routed `$this->map[$object] = $v` to the Mixed array-storage
/// path and hashed the object as a key instead of calling `offsetSet()`.
fn property_lowering_type(php_type: &PhpType) -> PhpType {
    let nullable_object = matches!(php_type, PhpType::Union(members)
        if members.iter().any(|member| matches!(member, PhpType::Object(_)))
            && members.iter().all(|member| matches!(member, PhpType::Object(_) | PhpType::Void)));
    if php_type.is_php_array() || nullable_object {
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
