//! Purpose:
//! Registers eval class declarations and validates their direct parent.
//!
//! Called from:
//! - Statement dispatch for class and anonymous-class declarations.
//!
//! Key details:
//! - Registration occurs only after trait expansion and declaration validation succeed.

use super::*;

/// Registers an eval-declared class in the dynamic class table.
pub(in crate::interpreter) fn execute_class_decl_stmt(
    class: &EvalClass,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let parent = class.parent().map(|parent| ensure_generic_class(parent, None, "", context, scope, values)).transpose()?;
    let interfaces = class.interfaces().iter().map(|name| ensure_generic_class(name, None, "", context, scope, values)).collect::<Result<_, _>>()?;
    let traits: Vec<String> = class.traits().iter().map(|name| ensure_generic_class(name, None, "", context, scope, values)).collect::<Result<_, _>>()?;
    let adaptations = concrete_trait_adaptations(class.trait_adaptations(), &traits);
    let concrete = class.clone().with_specialized_relations(parent, interfaces, traits, adaptations);
    let class = &concrete;
    let name = class.name().trim_start_matches('\\');
    if context.generic_template(name).is_some()
        || context.has_class(name)
        || context.has_interface(name)
        || context.has_trait(name)
        || context.has_enum(name)
        || values.class_exists(name)?
        || eval_runtime_interface_exists(name, values)?
        || values.trait_exists(name)?
        || values.enum_exists(name)?
    {
        return Err(EvalStatus::RuntimeFatal);
    }
    let declared = class.clone();
    let class = expand_eval_class_traits(class, context)?.with_readonly_properties();
    let class = resolve_eval_inherited_property_hooks(class, context, values)?;
    let class = &class;
    validate_eval_class_modifiers(class, context, values)?;
    let native_parent = validate_eval_class_parent(class, context, values)?;
    for interface in class.interfaces() {
        if !context.has_interface(interface) && !eval_runtime_interface_exists(interface, values)? {
            return Err(EvalStatus::RuntimeFatal);
        }
    }
    validate_eval_interface_list_is_unique(class.interfaces(), class.parent(), context, values)?;
    validate_eval_class_does_not_implement_throwable_interfaces(class, context)?;
    validate_eval_class_does_not_implement_enum_interfaces(class, context)?;
    validate_declared_class_interface_members(class, context)?;
    validate_declared_class_builtin_interface_members(class, context)?;
    validate_declared_class_aot_interface_members(class, context, values)?;
    if !class.is_abstract() {
        validate_concrete_class_requirements(class, context)?;
        validate_concrete_class_builtin_interface_requirements(class, context)?;
        validate_concrete_class_aot_parent_requirements(class, context, values)?;
        validate_concrete_class_aot_interface_requirements(class, context, values, false)?;
    }
    // While the class is bound early, an override PHP accepts only once it has found a class
    // keeps the class for its statement when that class does not exist yet.
    if eval_required_override_lookup_is_missing(class, context, values)? {
        return Err(EvalStatus::RuntimeFatal);
    }
    if context.define_class(class.clone()) {
        if let Some(parent) = native_parent.as_deref() {
            if !context.define_native_class_parent(class.name(), parent) {
                return Err(EvalStatus::RuntimeFatal);
            }
        }
        initialize_eval_static_properties(class, context, scope, values)?;
        // Taken when the class is bound: at program entry for a class php-src binds while
        // compiling the program (see `early_binding`), at its statement otherwise.
        eval_record_declaration_snapshot(class.name(), context, values)?;
        eval_raise_trait_collision_deprecations(&declared, context, values)
    } else {
        Err(EvalStatus::RuntimeFatal)
    }
}

/// Preserves inherited hooks and backing storage when a child redeclares a property.
fn resolve_eval_inherited_property_hooks(
    class: EvalClass,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<EvalClass, EvalStatus> {
    let Some(parent) = class.parent() else { return Ok(class); };
    let abstract_class = class.is_abstract();
    let mut properties = class.properties().to_vec();
    for property in &mut properties {
        if property.is_static() { continue; }
        if let Some((_, inherited)) = context.class_property(parent, property.name()) {
            if inherited.is_static() || inherited.visibility() == EvalVisibility::Private {
                continue;
            }
            *property = property.clone()
                .with_hooks(property.has_get_hook() || inherited.has_get_hook(),
                    property.has_set_hook() || inherited.has_set_hook())
                .with_virtual(property.is_virtual() && inherited.is_virtual());
            if abstract_class && property.is_readonly() && !property.has_set_hook()
                && inherited.requires_set_hook()
            {
                *property = property.clone().with_inherited_abstract_setter();
            }
        } else {
            let native_parent = context.class_native_parent_name(parent)
                .unwrap_or_else(|| parent.to_string());
            if abstract_class && property.is_readonly() && !property.has_set_hook()
                && context.native_abstract_property_requirements(&native_parent).iter()
                    .any(|(_, contract)| contract.name() == property.name() && contract.requires_set())
            {
                *property = property.clone().with_inherited_abstract_setter();
            }
            if values.reflection_property_flags(&native_parent, property.name())?
                .is_some_and(|flags| flags & (EVAL_REFLECTION_MEMBER_FLAG_STATIC
                    | EVAL_REFLECTION_MEMBER_FLAG_PRIVATE | EVAL_REFLECTION_MEMBER_FLAG_VIRTUAL) == 0)
            {
                *property = property.clone().with_virtual(false);
            }
        }
    }
    Ok(class.with_properties(properties))
}

/// Validates an eval class parent and returns an AOT parent name when the parent is runtime-backed.
pub(super) fn validate_eval_class_parent(
    class: &EvalClass,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<String>, EvalStatus> {
    let Some(parent) = class.parent() else {
        return Ok(None);
    };
    let parent = context
        .resolve_class_name(parent)
        .unwrap_or_else(|| parent.trim_start_matches('\\').to_string());
    if let Some(parent_class) = context.class(&parent) {
        if parent_class.is_final()
            || parent_class.is_readonly_class() != class.is_readonly_class()
            || context.class_is_a(&parent, class.name(), false)
        {
            return Err(EvalStatus::RuntimeFatal);
        }
        return Ok(None);
    }
    let Some((parent_is_final, parent_is_readonly)) =
        eval_reflection_aot_class_inheritance_modifiers(&parent, values)?
    else {
        return Err(EvalStatus::RuntimeFatal);
    };
    if parent_is_final
        || parent_is_readonly != class.is_readonly_class()
        || native_class_is_a(&parent, class.name(), context)
    {
        return Err(EvalStatus::RuntimeFatal);
    }
    Ok(Some(parent))
}

/// Registers one eval anonymous class expression if this execution has not seen it yet.
pub(in crate::interpreter) fn ensure_eval_anonymous_class_decl(
    class: &EvalClass,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if !class.is_anonymous() {
        return Err(EvalStatus::RuntimeFatal);
    }
    if let Some(existing) = context.class(class.name()) {
        return if existing.is_anonymous() {
            Ok(())
        } else {
            Err(EvalStatus::RuntimeFatal)
        };
    }
    execute_class_decl_stmt(class, context, scope, values)
}

/// Evaluates, when execution reaches the class statement, the defaults php-src compares while
/// binding the class's traits (a class property compatibly redeclaring a trait's, or two traits
/// declaring the same property; see `eval_trait_collision_defaults`). Their deprecation notices
/// are raised here; class initialization later evaluates the winning default again.
fn eval_raise_trait_collision_deprecations(
    declared: &EvalClass,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let defaults = eval_trait_collision_defaults(declared.properties(), declared.traits(), context);
    for (default, origin) in &defaults {
        // A trait initialized before this statement holds its default already evaluated.
        if origin.as_deref().is_some_and(|origin| context.class_initialization_ran(origin)) {
            continue;
        }
        let mut default_scope = ElephcEvalScope::new();
        let value = eval_class_like_member_default(
            declared.name(), None, default, context, &mut default_scope, values,
        )?;
        if !value.is_borrowed() {
            values.release(value)?;
        }
    }
    Ok(())
}
