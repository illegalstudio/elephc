//! Purpose:
//! Validates class schema properties rules.
//! Owns one slice of class metadata construction used by object inference and method checking.
//!
//! Called from:
//! - `crate::types::checker::schema::classes`
//!
//! Key details:
//! - Class metadata is shared globally after construction, so validation must reject inconsistent inheritance early.

use crate::fast_hash::{FastMap as HashMap, FastSet as HashSet};

use crate::errors::CompileError;
use crate::parser::ast::{ClassProperty, Expr, ExprKind, StaticReceiver, Visibility};
use crate::span::Span;
use crate::types::traits::FlattenedClass;
use crate::types::PhpType;

use super::super::super::{infer_expr_type_syntactic, Checker};
use super::super::validation::visibility_rank;
use super::super::interfaces::{build_property_contract, merge_property_contract};
use super::state::ClassBuildState;
use super::{collect_attribute_args, collect_attribute_names};

/// Returns whether an inherited property of the same name is an ANCESTOR's private one.
///
/// A private property is not inherited in PHP, so a subclass may declare its own property of
/// that name with the other staticness: `symfony/mime`'s `AbstractHeader` has a
/// `private static $encoder` and its subclass `ParameterizedHeader` a `private $encoder`.
/// Only a conflict with a visible (or same-class) declaration is a redeclaration error.
fn is_ancestor_private(
    declaring_class: &str,
    visibility: Option<&Visibility>,
    class: &FlattenedClass,
) -> bool {
    visibility == Some(&Visibility::Private) && !declaring_class.eq_ignore_ascii_case(&class.name)
}

/// Applies property schema validation and metadata for all static and instance
/// properties declared in `class`. Static properties are validated for PHP
/// inheritance rules (final, visibility, override) and inserted into
/// `state.static_prop_types`. Instance properties are validated and inserted
/// into `state.prop_types`. Each property runs either `apply_static_property`
/// or `apply_instance_property` based on `prop.is_static`.
pub(super) fn apply_properties(
    state: &mut ClassBuildState,
    class: &FlattenedClass,
    class_map: &HashMap<String, FlattenedClass>,
    checker: &Checker,
) -> Result<(), CompileError> {
    super::property_defaults::validate_promoted_defaults(
        &class.properties, &class.methods, &class.name,
        class.extends.as_deref().or_else(|| {
            checker.trait_imported_constructors.contains(&class.name).then_some(class.name.as_str())
        }),
    )?;
    let mut default_errors: [Option<String>; 4] = [None, None, None, None];
    for prop in &class.properties {
        let normalized = prop.default.as_ref().map(|default| {
            let validation_parent = class.extends.as_deref().or_else(|| {
                checker.trait_imported_properties.get(&class.name)
                    .is_some_and(|names| names.contains(&prop.name)).then_some(class.name.as_str())
            });
            super::constants::validate_compile_time_default_in_scope(
                default, &class.name, validation_parent,
            )?;
            super::constants::normalize_lexical_default_in_scope(
                default, Some(&class.name), class.extends.as_deref(),
            )
        }).transpose();
        let normalized = match normalized {
            Ok(default) => default,
            Err(error) if class.extends.is_none()
                && (error.message == "Cannot access \"parent\" when current class scope has no parent"
                    || (error.message == "Cannot use \"parent\" when current class scope has no parent"
                        && checker.trait_imported_properties.get(&class.name)
                            .is_some_and(|names| names.contains(&prop.name)))) =>
            {
                // PHP resolves instance before static defaults, and each class's own
                // declarations before imported traits. Preserve order within each group.
                let imported = checker.trait_imported_properties.get(&class.name)
                    .is_some_and(|names| names.contains(&prop.name));
                let priority = usize::from(prop.is_static) * 2 + usize::from(imported);
                default_errors[priority].get_or_insert_with(|| error.message.clone());
                Some(super::constants::deferred_default_error(error.message, error.span))
            }
            Err(error) => return Err(error),
        };
        if let Some(message) = normalized.as_ref()
            .and_then(crate::types::deferred_defaults::unconditional_error_message)
        {
            let imported = checker.trait_imported_properties.get(&class.name)
                .is_some_and(|names| names.contains(&prop.name));
            let priority = usize::from(prop.is_static) * 2 + usize::from(imported);
            default_errors[priority].get_or_insert_with(|| message.to_string());
        }
        if prop.attributes.iter().flat_map(|group| &group.attributes)
            .any(|attribute| super::super::validation::matches_global_builtin_attribute(attribute, "Override"))
        {
            let inherited = if prop.is_static {
                state.static_property_declaring_classes.contains_key(&prop.name)
                    && state.static_property_visibilities.get(&prop.name) != Some(&Visibility::Private)
            } else {
                state.property_declaring_classes.contains_key(&prop.name)
                    && state.property_visibilities.get(&prop.name) != Some(&Visibility::Private)
                    || class.implements.iter().chain(&state.interfaces).any(|interface| {
                        checker.interfaces.get(interface)
                            .is_some_and(|info| info.properties.contains_key(&prop.name))
                    })
            };
            if !inherited {
                return Err(CompileError::new(class.span, &format!(
                    "{}::${} has #[\\Override] attribute, but no matching parent property was found", class.name, prop.name)));
            }
        }
        if prop.is_static {
            apply_static_property(state, class, checker, prop)?;
        } else {
            let mut hooks = prop.hooks.clone();
            if !hooks.any() {
                hooks.uses_backing_slot = true;
            }
            if state.property_visibilities.get(&prop.name) != Some(&Visibility::Private) {
                if let Some(inherited) = state.property_hooks.get(&prop.name) {
                    hooks.uses_backing_slot |= !inherited.is_virtual();
                    if !hooks.requires_get() {
                        hooks.get = inherited.get;
                        hooks.get_by_ref = inherited.get_by_ref;
                    }
                    hooks.set |= inherited.set;
                }
            }
            apply_instance_property(state, class, class_map, checker, prop)?;
            state.property_hooks.insert(prop.name.clone(), hooks);
        }
        if prop.default.is_some() {
            if prop.is_static {
                let slot = state.static_prop_types.iter().position(|(name, _)| name == &prop.name)
                    .expect("static property schema slot was just recorded");
                state.static_defaults[slot] = normalized;
            } else if let Some(slot) = state.prop_types.iter().rposition(|(name, _)| name == &prop.name) {
                state.defaults[slot] = normalized;
            }
        }
    }
    if state.deferred_property_default_error.is_none() {
        state.deferred_property_default_error = default_errors.into_iter().flatten().next();
    }
    Ok(())
}

/// Validates a static property declaration against PHP inheritance rules and
/// records it in `state`. Rejects by-reference static properties, final private
/// combinations, and property type/redeclare conflicts. Computes the property
/// type from the declared hint, the default value, or defaults to `PhpType::Mixed`
/// (an untyped property with no default implicitly holds null but remains freely writable).
/// Updates `state.static_prop_types`, `state.static_property_declaring_classes`,
/// `state.final_static_properties`, and attribute maps.
fn apply_static_property(
    state: &mut ClassBuildState,
    class: &FlattenedClass,
    checker: &Checker,
    prop: &ClassProperty,
) -> Result<(), CompileError> {
    // PHP semantics: `readonly` only applies to instance properties. A `readonly class`
    // does not propagate `readonly` to its static properties — they remain mutable, and
    // an explicit `public readonly static` declaration is rejected at parse time.
    if prop.by_ref {
        return Err(CompileError::new(
            prop.span,
            "Static by-reference properties are not supported",
        ));
    }
    if prop.is_final && prop.visibility == Visibility::Private {
        return Err(CompileError::new(
            prop.span,
            "Property cannot be both final and private",
        ));
    }
    if prop.set_visibility.is_some() {
        return Err(CompileError::new(
            prop.span,
            &format!(
                "Static property may not declare asymmetric visibility: {}::${}",
                class.name, prop.name
            ),
        ));
    }
    if state
        .property_declaring_classes
        .get(&prop.name)
        .is_some_and(|declaring| {
            !is_ancestor_private(declaring, state.property_visibilities.get(&prop.name), class)
        })
    {
        return Err(CompileError::new(
            prop.span,
            &format!(
                "Cannot redeclare instance property as static property: {}::{}",
                class.name, prop.name
            ),
        ));
    }

    let inherited_static_declaring_class =
        state.static_property_declaring_classes.get(&prop.name).cloned();
    let declared_ty = resolve_property_declared_type(checker, &class.name, prop)?;
    if let Some(parent_declaring_class) = inherited_static_declaring_class.as_ref() {
        validate_static_property_override(state, class, prop, declared_ty.as_ref(), parent_declaring_class)?;
    }

    let ty = if let Some(declared_ty) = declared_ty {
        checker.validate_schema_declared_default_type(
            &declared_ty,
            prop.default.as_ref(),
            prop.span,
            &format!("Static property {}::${} default", class.name, prop.name),
        )?;
        state.declared_static_properties.insert(prop.name.clone());
        refine_declared_array_type_from_default(declared_ty, prop.default.as_ref())
    } else if let Some(default) = &prop.default {
        state.declared_static_properties.remove(&prop.name);
        infer_untyped_property_default_type(checker, class, default)
    } else {
        state.declared_static_properties.remove(&prop.name);
        PhpType::Mixed
    };

    if let Some(slot) = state
        .static_prop_types
        .iter()
        .position(|(name, _)| name == &prop.name)
    {
        state.static_prop_types[slot] = (prop.name.clone(), ty);
        state.static_defaults[slot] = untyped_property_schema_default(prop);
    } else {
        state.static_prop_types.push((prop.name.clone(), ty));
        state.static_defaults.push(untyped_property_schema_default(prop));
    }
    state
        .static_property_declaring_classes
        .insert(prop.name.clone(), class.name.clone());
    state
        .property_attribute_names
        .insert(prop.name.clone(), collect_attribute_names(&prop.attributes));
    state
        .property_attribute_args
        .insert(prop.name.clone(), collect_attribute_args(&prop.attributes));
    state
        .static_property_visibilities
        .insert(prop.name.clone(), prop.visibility.clone());
    if prop.is_final {
        state.final_static_properties.insert(prop.name.clone());
    } else {
        state.final_static_properties.remove(&prop.name);
    }
    Ok(())
}

/// Validates that a static property override maintains PHP inheritance constraints:
/// final properties cannot be overridden, visibility cannot be reduced, and the
/// type must be invariant with the parent declaration. Retrieves inherited
/// visibility and finality from `state` to produce precise error messages.
fn validate_static_property_override(
    state: &ClassBuildState,
    class: &FlattenedClass,
    prop: &ClassProperty,
    declared_ty: Option<&PhpType>,
    parent_declaring_class: &str,
) -> Result<(), CompileError> {
    let inherited_visibility = state
        .static_property_visibilities
        .get(&prop.name)
        .cloned()
        .unwrap_or(Visibility::Public);
    let inherited_is_private = inherited_visibility == Visibility::Private;
    if state.final_static_properties.contains(&prop.name) {
        let declaring_class = state
            .static_property_declaring_classes
            .get(&prop.name)
            .cloned()
            .unwrap_or_else(|| class.name.clone());
        return Err(CompileError::new(
            prop.span,
            &format!(
                "Cannot override final static property {}::${}",
                declaring_class, prop.name
            ),
        ));
    }
    if inherited_is_private {
        return Ok(());
    }
    if visibility_rank(&prop.visibility) < visibility_rank(&inherited_visibility) {
        return Err(CompileError::new(
            prop.span,
            &format!(
                "Cannot reduce visibility when overriding static property: {}::{}",
                class.name, prop.name
            ),
        ));
    }

    let parent_declared = state.declared_static_properties.contains(&prop.name);
    validate_property_type_invariance(
        parent_declared,
        || inherited_static_property_type(state, &prop.name),
        declared_ty,
        &class.name,
        &prop.name,
        parent_declaring_class,
        prop.span,
    )
}

/// Validates and records an instance property declaration. Rejects final+private
/// combinations and static/redeclare conflicts. Handles readonly classes, promoted
/// parameters, by-reference semantics, abstract properties, and property contracts.
/// Computes the property type and assigns a slot index (offset). Updates
/// `state.prop_types`, `state.property_offsets`, `state.property_declaring_classes`,
/// `state.readonly_properties`, `state.reference_properties`, `state.abstract_properties`,
/// and attribute maps. On redeclaration, delegates to `apply_instance_property_redeclaration`.
fn apply_instance_property(
    state: &mut ClassBuildState,
    class: &FlattenedClass,
    class_map: &HashMap<String, FlattenedClass>,
    checker: &Checker,
    prop: &ClassProperty,
) -> Result<(), CompileError> {
    if prop.is_final && prop.visibility == Visibility::Private {
        return Err(CompileError::new(
            prop.span,
            "Property cannot be both final and private",
        ));
    }
    validate_asymmetric_visibility(prop)?;
    if state
        .static_property_declaring_classes
        .get(&prop.name)
        .is_some_and(|declaring| {
            !is_ancestor_private(declaring, state.static_property_visibilities.get(&prop.name), class)
        })
    {
        return Err(CompileError::new(
            prop.span,
            &format!(
                "Cannot redeclare static property as instance property: {}::{}",
                class.name, prop.name
            ),
        ));
    }
    if prop.by_ref && (class.is_readonly_class || prop.readonly) {
        return Err(CompileError::new(
            prop.span,
            &format!(
                "Readonly promoted property cannot be by-reference: {}::${}",
                class.name, prop.name
            ),
        ));
    }
    if let Some(parent_declaring_class) =
        state.property_declaring_classes.get(&prop.name).cloned()
    {
        return apply_instance_property_redeclaration(
            state,
            class,
            class_map,
            checker,
            prop,
            &parent_declaring_class,
        );
    }

    let mut is_declared_slot = false;
    let ty = if let Some(declared_ty) = resolve_property_declared_type(checker, &class.name, prop)? {
        checker.validate_schema_declared_default_type(
            &declared_ty,
            prop.default.as_ref(),
            prop.span,
            &format!("Property {}::${} default", class.name, prop.name),
        )?;
        state.declared_properties.insert(prop.name.clone());
        is_declared_slot = true;
        refine_declared_array_type_from_default(declared_ty, prop.default.as_ref())
    } else if let Some(default) = &prop.default {
        infer_untyped_property_default_type(checker, class, default)
    } else {
        PhpType::Mixed
    };

    let slot_index = state.prop_types.len();
    state.prop_types.push((prop.name.clone(), ty));
    state
        .property_offsets
        .insert(prop.name.clone(), 8 + slot_index * 16);
    state
        .property_declaring_classes
        .insert(prop.name.clone(), class.name.clone());
    state.property_declared_slots.push(is_declared_slot);
    state.property_reference_slots.push(prop.by_ref);
    state.property_slot_declaring_classes.push(class.name.clone());
    state
        .property_attribute_names
        .insert(prop.name.clone(), collect_attribute_names(&prop.attributes));
    state
        .property_attribute_args
        .insert(prop.name.clone(), collect_attribute_args(&prop.attributes));
    state.defaults.push(untyped_property_schema_default(prop));
    state
        .property_visibilities
        .insert(prop.name.clone(), prop.visibility.clone());
    apply_set_visibility(state, class, prop);
    if property_is_effectively_final(prop) {
        state.final_properties.insert(prop.name.clone());
    } else {
        state.final_properties.remove(&prop.name);
    }
    if class.is_readonly_class || prop.readonly {
        state.readonly_properties.insert(prop.name.clone());
    }
    // A hooked property whose hooks touch `$this-><prop>` keeps its backing slot; PHP only
    // refuses a write to a VIRTUAL one, whose hooks never name it.
    if prop.hooks.backed {
        state.backed_hooked_properties.insert(prop.name.clone());
    }
    if prop.by_ref {
        state.reference_properties.insert(prop.name.clone());
    }
    if prop.is_promoted {
        state.promoted_properties.insert(prop.name.clone());
    } else {
        state.promoted_properties.remove(&prop.name);
    }
    // Fresh declarations only ever add to `abstract_properties`. Concrete
    // declarations of a brand-new property never appear there in the first
    // place, so there is nothing to remove; the only path that clears a
    // property from `abstract_properties` is `apply_instance_property_redeclaration`
    // when a concrete child overrides an inherited abstract slot.
    if prop.is_abstract {
        state.abstract_properties.insert(prop.name.clone());
        let contract = build_property_contract(checker, &class.name, prop)?;
        state
            .abstract_property_hooks
            .insert(prop.name.clone(), contract);
    }
    Ok(())
}

/// Handles a child-class redeclaration of an instance property inherited from a
/// parent. Validates final, readonly, by-reference, and visibility constraints via
/// `validate_instance_property_override`. Updates the slot with the child's type
/// or default, merges abstract property contracts if applicable, and syncs
/// `state.prop_types`, `state.property_declaring_classes`, `state.final_properties`,
/// `state.readonly_properties`, `state.abstract_properties`, and
/// `state.reference_properties`.
fn apply_instance_property_redeclaration(
    state: &mut ClassBuildState,
    class: &FlattenedClass,
    class_map: &HashMap<String, FlattenedClass>,
    checker: &Checker,
    prop: &ClassProperty,
    parent_declaring_class: &str,
) -> Result<(), CompileError> {
    let inherited_visibility = state
        .property_visibilities
        .get(&prop.name)
        .cloned()
        .unwrap_or(Visibility::Public);
    if inherited_visibility == Visibility::Private {
        return apply_private_parent_property_shadowing(state, class, checker, prop);
    }
    if state.final_properties.contains(&prop.name) {
        return Err(CompileError::new(
            prop.span,
            &format!(
                "Cannot override final property {}::${}",
                parent_declaring_class, prop.name
            ),
        ));
    }
    let declared_ty = resolve_property_declared_type(checker, &class.name, prop)?;
    validate_instance_property_override(
        state,
        class,
        class_map,
        checker,
        prop,
        declared_ty.as_ref(),
        parent_declaring_class,
    )?;

    let is_declared_slot = declared_ty.is_some();
    let ty = if let Some(declared_ty) = declared_ty {
        checker.validate_schema_declared_default_type(
            &declared_ty,
            prop.default.as_ref(),
            prop.span,
            &format!("Property {}::${} default", class.name, prop.name),
        )?;
        state.declared_properties.insert(prop.name.clone());
        refine_declared_array_type_from_default(declared_ty, prop.default.as_ref())
    } else if let Some(default) = &prop.default {
        infer_untyped_property_default_type(checker, class, default)
    } else {
        PhpType::Mixed
    };

    let slot = find_instance_property_slot(state, &prop.name);
    state.prop_types[slot] = (prop.name.clone(), ty);
    state.defaults[slot] = untyped_property_schema_default(prop);
    if let Some(slot_declared) = state.property_declared_slots.get_mut(slot) {
        *slot_declared = is_declared_slot;
    }
    if let Some(slot_reference) = state.property_reference_slots.get_mut(slot) {
        *slot_reference = prop.by_ref;
    }
    if let Some(slot_declaring) = state.property_slot_declaring_classes.get_mut(slot) {
        *slot_declaring = class.name.clone();
    }
    state
        .property_declaring_classes
        .insert(prop.name.clone(), class.name.clone());
    state
        .property_visibilities
        .insert(prop.name.clone(), prop.visibility.clone());
    apply_set_visibility(state, class, prop);
    if property_is_effectively_final(prop) {
        state.final_properties.insert(prop.name.clone());
    }
    if class.is_readonly_class || prop.readonly {
        state.readonly_properties.insert(prop.name.clone());
    }
    // A hooked property whose hooks touch `$this-><prop>` keeps its backing slot; PHP only
    // refuses a write to a VIRTUAL one, whose hooks never name it.
    if prop.hooks.backed {
        state.backed_hooked_properties.insert(prop.name.clone());
    }
    if prop.is_abstract {
        state.abstract_properties.insert(prop.name.clone());
        let mut contract = build_property_contract(checker, &class.name, prop)?;
        if let Some(existing) = state.abstract_property_hooks.get(&prop.name) {
            merge_property_contract(
                &mut contract,
                existing,
                checker,
                prop.span,
                &class.name,
                &prop.name,
                "redeclaring abstract property",
            )?;
        }
        state
            .abstract_property_hooks
            .insert(prop.name.clone(), contract);
    } else {
        state.abstract_properties.remove(&prop.name);
        if class.is_abstract && (class.is_readonly_class || prop.readonly)
            && state.abstract_property_hooks.get(&prop.name)
                .is_some_and(|contract| contract.set_type.is_some())
        {
            // Backing storage implements the getter, but the inherited setter stays abstract.
            if let Some(contract) = state.abstract_property_hooks.get_mut(&prop.name) {
                contract.get_type = None;
                contract.get_by_ref = false;
            }
        } else {
            state.abstract_property_hooks.remove(&prop.name);
        }
    }
    if prop.by_ref {
        state.reference_properties.insert(prop.name.clone());
    }
    if prop.is_promoted {
        state.promoted_properties.insert(prop.name.clone());
    } else {
        state.promoted_properties.remove(&prop.name);
    }
    Ok(())
}

/// Records a child property with the same name as a private parent property as a
/// fresh physical slot, matching PHP's private-property shadowing semantics.
fn apply_private_parent_property_shadowing(
    state: &mut ClassBuildState,
    class: &FlattenedClass,
    checker: &Checker,
    prop: &ClassProperty,
) -> Result<(), CompileError> {
    let declared_ty = resolve_property_declared_type(checker, &class.name, prop)?;
    let is_declared_slot = declared_ty.is_some();
    let ty = if let Some(declared_ty) = declared_ty {
        // The SCHEMA-time validator, as every other property path uses: a class-constant default
        // (`private int $s = CascadingStrategy::NONE;`) cannot be typed until class constants
        // exist, and the plain validator read it syntactically as a string.
        checker.validate_schema_declared_default_type(
            &declared_ty,
            prop.default.as_ref(),
            prop.span,
            &format!("Property {}::${} default", class.name, prop.name),
        )?;
        state.declared_properties.insert(prop.name.clone());
        refine_declared_array_type_from_default(declared_ty, prop.default.as_ref())
    } else if let Some(default) = &prop.default {
        state.declared_properties.remove(&prop.name);
        infer_untyped_property_default_type(checker, class, default)
    } else {
        state.declared_properties.remove(&prop.name);
        PhpType::Mixed
    };

    let slot_index = state.prop_types.len();
    state.prop_types.push((prop.name.clone(), ty));
    state
        .property_offsets
        .insert(prop.name.clone(), 8 + slot_index * 16);
    state.defaults.push(untyped_property_schema_default(prop));
    state.property_declared_slots.push(is_declared_slot);
    state.property_reference_slots.push(prop.by_ref);
    state.property_slot_declaring_classes.push(class.name.clone());
    state
        .property_declaring_classes
        .insert(prop.name.clone(), class.name.clone());
    state
        .property_attribute_names
        .insert(prop.name.clone(), collect_attribute_names(&prop.attributes));
    state
        .property_attribute_args
        .insert(prop.name.clone(), collect_attribute_args(&prop.attributes));
    state
        .property_visibilities
        .insert(prop.name.clone(), prop.visibility.clone());
    apply_set_visibility(state, class, prop);
    replace_active_property_flags(state, class, checker, prop)?;
    Ok(())
}

/// Replaces the name-keyed flags for the property currently visible from this
/// class after private-parent shadowing creates a fresh child slot.
fn replace_active_property_flags(
    state: &mut ClassBuildState,
    class: &FlattenedClass,
    checker: &Checker,
    prop: &ClassProperty,
) -> Result<(), CompileError> {
    if property_is_effectively_final(prop) {
        state.final_properties.insert(prop.name.clone());
    } else {
        state.final_properties.remove(&prop.name);
    }
    if class.is_readonly_class || prop.readonly {
        state.readonly_properties.insert(prop.name.clone());
    } else {
        state.readonly_properties.remove(&prop.name);
    }
    // A hooked property whose hooks touch `$this-><prop>` keeps its backing slot; PHP only
    // refuses a write to a VIRTUAL one, whose hooks never name it.
    if prop.hooks.backed {
        state.backed_hooked_properties.insert(prop.name.clone());
    } else {
        state.backed_hooked_properties.remove(&prop.name);
    }
    if prop.by_ref {
        state.reference_properties.insert(prop.name.clone());
    } else {
        state.reference_properties.remove(&prop.name);
    }
    if prop.is_promoted {
        state.promoted_properties.insert(prop.name.clone());
    } else {
        state.promoted_properties.remove(&prop.name);
    }
    if prop.is_abstract {
        state.abstract_properties.insert(prop.name.clone());
        let contract = build_property_contract(checker, &class.name, prop)?;
        state
            .abstract_property_hooks
            .insert(prop.name.clone(), contract);
    } else {
        state.abstract_properties.remove(&prop.name);
        state.abstract_property_hooks.remove(&prop.name);
    }
    Ok(())
}

/// Validates an instance property override against PHP inheritance rules:
/// visibility reduction, final override attempts, readonly changes, by-reference
/// toggling, and making a concrete property abstract. For abstract parent
/// properties, delegates to `validate_abstract_property_contract`; otherwise
/// validates type invariance. Private parent shadowing is handled before this
/// validation because those declarations own separate storage slots.
fn validate_instance_property_override(
    state: &ClassBuildState,
    class: &FlattenedClass,
    class_map: &HashMap<String, FlattenedClass>,
    checker: &Checker,
    prop: &ClassProperty,
    declared_ty: Option<&PhpType>,
    parent_declaring_class: &str,
) -> Result<(), CompileError> {
    let inherited_visibility = state
        .property_visibilities
        .get(&prop.name)
        .cloned()
        .unwrap_or(Visibility::Public);
    if visibility_rank(&prop.visibility) < visibility_rank(&inherited_visibility) {
        return Err(CompileError::new(
            prop.span,
            &format!(
                "Cannot reduce visibility when overriding property: {}::${}",
                class.name, prop.name
            ),
        ));
    }

    let parent_has_setter = state.property_hooks.get(&prop.name)
        .is_none_or(|hooks| !hooks.is_virtual() || hooks.set);
    // Abstract hooks describe access, not the readonly status of storage.
    // Concrete virtual getters still retain the ordinary readonly invariant.
    let parent_abstract = state.abstract_properties.contains(&prop.name);
    let parent_readonly = state.readonly_properties.contains(&prop.name);
    let child_readonly = class.is_readonly_class || prop.readonly;
    if parent_readonly != child_readonly && !parent_abstract {
        let (parent_modifier, child_modifier) = if parent_readonly {
            ("readonly", "non-readonly")
        } else { ("non-readonly", "readonly") };
        return Err(CompileError::new(prop.span, &format!(
            "Cannot redeclare {parent_modifier} property {parent_declaring_class}::${} as {child_modifier} {}::${}",
            prop.name, class.name, prop.name,
        )));
    }

    let parent_set_visibility = state.property_set_visibilities.get(&prop.name)
        .unwrap_or(&inherited_visibility);
    let child_set_visibility = effective_set_visibility(class, prop);
    if parent_has_setter
        && visibility_rank(&child_set_visibility) < visibility_rank(parent_set_visibility)
    {
        // PHP normalizes equal read/write access to an omitted setter, including
        // an explicit public(set). An implicit readonly protected setter differs.
        let (access, suffix) = if parent_set_visibility == &inherited_visibility {
            ("omitted", "")
        } else {
            (match parent_set_visibility {
                Visibility::Public => "public(set)",
                Visibility::Protected => "protected(set)",
                Visibility::Private => "private(set)",
            }, " or weaker")
        };
        return Err(CompileError::new(prop.span, &format!(
            "Set access level of {}::${} must be {access} (as in class {parent_declaring_class}){suffix}",
            class.name, prop.name,
        )));
    }

    if parent_abstract {
        validate_abstract_property_contract(
            state,
            checker,
            class,
            class_map,
            prop,
            declared_ty,
            parent_declaring_class,
        )?;
    } else {
        let parent_declared = state.declared_properties.contains(&prop.name);
        validate_property_type_invariance(
            parent_declared,
            || inherited_instance_property_type(state, &prop.name),
            declared_ty,
            &class.name,
            &prop.name,
            parent_declaring_class,
            prop.span,
        )?;
    }

    let parent_ref = state.reference_properties.contains(&prop.name);
    if parent_ref != prop.by_ref {
        return Err(CompileError::new(
            prop.span,
            &format!(
                "Cannot change by-reference qualifier when redeclaring property: {}::${}",
                class.name, prop.name
            ),
        ));
    }

    if !parent_abstract && prop.is_abstract {
        return Err(CompileError::new(
            prop.span,
            &format!(
                "Cannot make concrete property abstract: {}::${}",
                class.name, prop.name
            ),
        ));
    }

    Ok(())
}

/// Validates that a concrete property satisfies the `get`/`set` type contract
/// inherited from an abstract property declaration in the parent. For abstract
/// child declarations, merges the child's contract with the parent's contract.
/// For concrete overrides, checks that the declared or inferred type is
/// compatible with the required getter and, unless readonly, the required setter.
/// Returns `Ok` if no contract exists or validation passes.
fn validate_abstract_property_contract(
    state: &ClassBuildState,
    checker: &Checker,
    class: &FlattenedClass,
    class_map: &HashMap<String, FlattenedClass>,
    prop: &ClassProperty,
    declared_ty: Option<&PhpType>,
    parent_declaring_class: &str,
) -> Result<(), CompileError> {
    let Some(contract) = state.abstract_property_hooks.get(&prop.name) else {
        return Ok(());
    };
    if prop.is_abstract {
        let mut child_contract = build_property_contract(checker, &class.name, prop)?;
        merge_property_contract(
            &mut child_contract,
            contract,
            checker,
            prop.span,
            &class.name,
            &prop.name,
            "redeclaring abstract property",
        )?;
        return Ok(());
    }

    let actual_ty = declared_ty.cloned().unwrap_or(PhpType::Mixed);
    if let Some(required_get) = contract.get_type.as_ref() {
        if !checker.type_accepts(required_get, &actual_ty) {
            return Err(CompileError::new(
                prop.span,
                &format!(
                    "Type of {}::${} must be compatible with get property contract {} from {}",
                    class.name, prop.name, required_get, parent_declaring_class
                ),
            ));
        }
    }
    if let Some(required_set) = contract.set_type.as_ref() {
        if !abstract_setter_storage_type_accepts(checker, class_map, &actual_ty, required_set) {
            return Err(CompileError::new(
                prop.span,
                &format!(
                    "Type of {}::${} must accept set property contract {} from {}",
                    class.name, prop.name, required_set, parent_declaring_class
                ),
            ));
        }
        if class.is_readonly_class || prop.readonly {
            if class.is_abstract {
                return Ok(());
            }
            return Err(CompileError::new(
                prop.span,
                &format!(
                    "Class {} contains 1 abstract method and must therefore be declared abstract or implement the remaining method ({}::${}::set)",
                    class.name, parent_declaring_class, prop.name
                ),
            ));
        }
    }
    Ok(())
}

/// Checks setter-storage contravariance against every declaration, including classes whose
/// alphabetic schema turn has not yet run.
fn abstract_setter_storage_type_accepts(
    checker: &Checker,
    class_map: &HashMap<String, FlattenedClass>,
    storage: &PhpType,
    setter: &PhpType,
) -> bool {
    // Two classes the program declares are related through the complete declaration map. The
    // class table is still being built here, so `type_accepts` sees a declared class that is not
    // in it yet as one a runtime autoloader supplies and accepts it unproven: php -n 8.5.10
    // refuses `public public(set) readonly J $x` over an `abstract public Z $x { set; }` whose
    // `Z` is not a `J` ("Type of B::$x must be supertype of Z").
    if let (PhpType::Object(storage_name), PhpType::Object(setter_name)) = (storage, setter) {
        if !storage_name.is_empty()
            && declared_in_program(checker, class_map, storage_name)
            && declared_in_program(checker, class_map, setter_name)
        {
            return declared_class_is_a(checker, class_map, setter_name, storage_name)
                || checker.interface_extends_interface(
                    setter_name.trim_start_matches('\\'),
                    storage_name.trim_start_matches('\\'),
                );
        }
    }
    if checker.type_accepts(storage, setter) {
        return true;
    }
    if let PhpType::Union(members) = setter {
        return members.iter().all(|member| {
            abstract_setter_storage_type_accepts(checker, class_map, storage, member)
        });
    }
    if let PhpType::Union(members) = storage {
        return members.iter().any(|member| {
            abstract_setter_storage_type_accepts(checker, class_map, member, setter)
        });
    }
    let (PhpType::Object(storage_name), PhpType::Object(setter_name)) = (storage, setter) else {
        return false;
    };
    declared_class_is_a(checker, class_map, setter_name, storage_name)
}

/// Whether `name` is a class in the flattened declaration map or an interface the program
/// declares, so its ancestry is known without the partially built class table.
fn declared_in_program(
    checker: &Checker,
    class_map: &HashMap<String, FlattenedClass>,
    name: &str,
) -> bool {
    let name = name.trim_start_matches('\\');
    let key = crate::names::php_symbol_key(name);
    class_map
        .keys()
        .any(|declared| crate::names::php_symbol_key(declared.trim_start_matches('\\')) == key)
        || checker.interfaces.contains_key(name)
        || checker.declared_interfaces.contains(name)
}

/// Walks the complete flattened declaration map instead of the partially built class table.
fn declared_class_is_a(
    checker: &Checker,
    class_map: &HashMap<String, FlattenedClass>,
    class_name: &str,
    ancestor_name: &str,
) -> bool {
    let canonical = |name: &str| crate::names::php_symbol_key(name.trim_start_matches('\\'));
    let ancestor = canonical(ancestor_name);
    let mut current = canonical(class_name);
    let mut seen = HashSet::default();
    while seen.insert(current.clone()) {
        if current == ancestor {
            return true;
        }
        let Some(class) = class_map.iter()
            .find_map(|(name, class)| (canonical(name) == current).then_some(class))
        else {
            return false;
        };
        if class.implements.iter().any(|interface| {
            canonical(interface) == ancestor || checker.interface_extends_interface(
                interface.trim_start_matches('\\'), ancestor_name.trim_start_matches('\\'),
            )
        }) { return true; }
        let Some(parent) = class.extends.as_deref() else { return false };
        current = canonical(parent);
    }
    false
}

/// Looks up the declared type of a static property named `property` from the
/// parent's resolved types in `state.static_prop_types`. Returns `PhpType::Int`
/// if the property is not found, matching the undeclared-property default.
fn inherited_static_property_type(state: &ClassBuildState, property: &str) -> PhpType {
    state
        .static_prop_types
        .iter()
        .find(|(name, _)| name == property)
        .map(|(_, ty)| ty.clone())
        .unwrap_or(PhpType::Int)
}

/// Looks up the declared type of an instance property named `property` from the
/// parent's resolved types in `state.prop_types`. Returns `PhpType::Int`
/// if the property is not found, matching the undeclared-property default.
fn inherited_instance_property_type(state: &ClassBuildState, property: &str) -> PhpType {
    let slot = find_instance_property_slot(state, property);
    state
        .prop_types
        .get(slot)
        .map(|(_, ty)| ty.clone())
        .unwrap_or(PhpType::Int)
}

/// Finds the slot index of an instance property by name in `state.prop_types`.
/// Panics if the property is not found; the caller is responsible for ensuring
/// the property exists via prior checks on `state.property_declaring_classes`.
fn find_instance_property_slot(state: &ClassBuildState, name: &str) -> usize {
    if let Some(index) = state
        .property_offsets
        .get(name)
        .and_then(|offset| offset.checked_sub(8))
        .filter(|payload_offset| payload_offset % 16 == 0)
        .map(|payload_offset| payload_offset / 16)
        .filter(|index| *index < state.prop_types.len())
    {
        return index;
    }
    state
        .prop_types
        .iter()
        .rposition(|(prop_name, _)| prop_name == name)
        .expect("redeclaration path: property must exist in prop_types when declaring_classes has it")
}

/// Checks that a redeclared property's typed/untyped status and declared type match the
/// parent's. Static and instance properties share these PHP rules: a typed parent must
/// be redeclared with the identical type, and an untyped parent cannot gain a type in
/// the child (and vice versa). The `parent_ty` closure is invoked only when an actual
/// type lookup is needed for the error message.
fn validate_property_type_invariance<F>(
    parent_declared: bool,
    parent_ty: F,
    child_ty: Option<&PhpType>,
    class_name: &str,
    prop_name: &str,
    parent_declaring_class: &str,
    span: Span,
) -> Result<(), CompileError>
where
    F: FnOnce() -> PhpType,
{
    match (parent_declared, child_ty) {
        (true, None) => Err(CompileError::new(
            span,
            &format!(
                "Type of {}::${} must be {} (as in class {})",
                class_name,
                prop_name,
                parent_ty(),
                parent_declaring_class
            ),
        )),
        (false, Some(_)) => Err(CompileError::new(
            span,
            &format!(
                "Type of {}::${} must not be defined (as in class {})",
                class_name, prop_name, parent_declaring_class
            ),
        )),
        (true, Some(child)) => {
            let parent = parent_ty();
            if !php_property_types_invariant(&parent, child) {
                return Err(CompileError::new(
                    span,
                    &format!(
                        "Type of {}::${} must be {}, not {} (as in class {})",
                        class_name, prop_name, parent, child, parent_declaring_class
                    ),
                ));
            }
            Ok(())
        }
        (false, None) => Ok(()),
    }
}

/// Reports whether `ty` is one of elephc's PHP `array` storage shapes. The compiler internally
/// splits the single PHP `array` hint into integer-keyed `Array` (list) and `AssocArray` (hash)
/// storage; both correspond to the same PHP-visible `array` type.
fn is_php_array_family(ty: &PhpType) -> bool {
    ty.is_php_array() || matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. })
}

/// Checks PHP property-type invariance between a parent and child redeclaration. Property types
/// are invariant in PHP, but both `Array` and `AssocArray` (and any element/value refinement of
/// them) denote the same PHP `array` hint, so any two array-family types are treated as invariant.
/// This keeps associative-default refinement from spuriously rejecting a redeclared `array`
/// property whose default has a different element shape.
fn php_property_types_invariant(parent: &PhpType, child: &PhpType) -> bool {
    if is_php_array_family(parent) && is_php_array_family(child) {
        return true;
    }
    parent == child
}

/// Refines a declared generic `array` property type using its default value. PHP's `array` hint is
/// ambiguous between list and hash storage; an associative literal default (`['a' => 1]`) is stored
/// as `AssocArray` so string-key access type-checks, mirroring how untyped associative-default
/// properties are inferred. Its key and value storage are both widened to `Mixed`: the PHP
/// `array` hint constrains only the container, so specializing either dimension from the default
/// would reject a later valid whole-array assignment. Non-array hints, missing defaults, and
/// positional/empty array defaults keep the declared type unchanged.
fn refine_declared_array_type_from_default(declared_ty: PhpType, default: Option<&Expr>) -> PhpType {
    if let (PhpType::Array(_), Some(default)) = (&declared_ty, default) {
        if matches!(default.kind, ExprKind::ArrayLiteralAssoc(_)) {
            return PhpType::AssocArray {
                key: Box::new(PhpType::Mixed),
                value: Box::new(PhpType::Mixed),
            };
        }
    }
    declared_ty
}

/// Infers storage for an untyped property default while widening the literal `false` subtype.
/// Mutable untyped properties initialized with `false` must continue accepting later boolean
/// writes; explicit `false` property declarations retain their narrower contract.
///
/// A constant in the default (`self::K`, `GREETING`) is first replaced by its value: the
/// syntactic guess types a class constant `string` and a global one `int` whatever they hold, and
/// propinit then stored `9` into a `string` slot -- `public $c = self::K;` failed the build. A
/// constant resolved nowhere here (an enum case, a runtime `define()`) is read as `mixed` in
/// place, so an array of enum cases stays an array.
fn infer_untyped_property_default_type(
    checker: &Checker,
    class: &FlattenedClass,
    default: &Expr,
) -> PhpType {
    let ty = match resolve_default_constants(checker, ConstantScope::Declaring(class), default, 0) {
        Some(resolved) => infer_expr_type_syntactic(&resolved),
        // A constant no schema resolves (an enum case, a runtime `define()`) keeps the default's
        // container shape with that element read as `mixed`.
        None => infer_property_default_syntactic(default),
    };
    widen_false_literal_storage_type(ty)
}

/// How deep constant-to-constant references are followed before the slot falls back to `mixed`.
const MAX_DEFAULT_CONSTANT_DEPTH: usize = 8;

/// The class a `self::` / `parent::` reference in a constant expression names.
#[derive(Clone, Copy)]
enum ConstantScope<'a> {
    /// The class whose schema is being built: its own constants are not in `checker.classes` yet.
    Declaring(&'a FlattenedClass),
    /// An already built class, by name.
    Built(&'a str),
}

/// Returns `expr` with each constant reference replaced by its value, or by a literal of the
/// constant's type, so the syntactic guess sees what the slot will hold; `None` when a constant
/// cannot be resolved from the schema built so far.
///
/// Only the constant-expression forms a property default may use are rebuilt; any other node is
/// returned as it is.
fn resolve_default_constants(
    checker: &Checker,
    scope: ConstantScope<'_>,
    expr: &Expr,
    depth: usize,
) -> Option<Expr> {
    if depth > MAX_DEFAULT_CONSTANT_DEPTH {
        return None;
    }
    let resolve = |inner: &Expr| resolve_default_constants(checker, scope, inner, depth);
    let boxed = |inner: &Expr| resolve(inner).map(Box::new);
    let kind = match &expr.kind {
        ExprKind::ConstRef(name) => {
            let ty = checker
                .constants
                .get(name.as_str())
                .or_else(|| checker.constants.get(name.as_str().trim_start_matches('\\')))?;
            return type_placeholder(ty, expr.span);
        }
        ExprKind::ScopedConstantAccess { receiver, name } => {
            let (value, value_scope) = class_constant_value(checker, scope, receiver, name)?;
            return resolve_default_constants(checker, value_scope, &value, depth + 1);
        }
        ExprKind::ArrayLiteral(elements) => ExprKind::ArrayLiteral(
            elements.iter().map(resolve).collect::<Option<Vec<_>>>()?,
        ),
        ExprKind::ArrayLiteralAssoc(entries) => ExprKind::ArrayLiteralAssoc(
            entries
                .iter()
                .map(|(key, value)| Some((resolve(key)?, resolve(value)?)))
                .collect::<Option<Vec<_>>>()?,
        ),
        ExprKind::Negate(inner) => ExprKind::Negate(boxed(inner)?),
        ExprKind::Not(inner) => ExprKind::Not(boxed(inner)?),
        ExprKind::BitNot(inner) => ExprKind::BitNot(boxed(inner)?),
        ExprKind::BinaryOp { left, op, right } => ExprKind::BinaryOp {
            left: boxed(left)?,
            op: op.clone(),
            right: boxed(right)?,
        },
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => ExprKind::Ternary {
            condition: boxed(condition)?,
            then_expr: boxed(then_expr)?,
            else_expr: boxed(else_expr)?,
        },
        ExprKind::ShortTernary { value, default } => ExprKind::ShortTernary {
            value: boxed(value)?,
            default: boxed(default)?,
        },
        ExprKind::NullCoalesce { value, default } => ExprKind::NullCoalesce {
            value: boxed(value)?,
            default: boxed(default)?,
        },
        ExprKind::Cast { target, expr: inner } => ExprKind::Cast {
            target: target.clone(),
            expr: boxed(inner)?,
        },
        _ => return Some(expr.clone()),
    };
    Some(Expr::new(kind, expr.span))
}

/// Returns a class constant's value expression and the scope its own `self::` names, or `None`
/// for an enum case, an unknown class, or a constant not declared where the schema can see it.
fn class_constant_value<'a>(
    checker: &'a Checker,
    scope: ConstantScope<'a>,
    receiver: &'a StaticReceiver,
    name: &str,
) -> Option<(Expr, ConstantScope<'a>)> {
    let owner: ConstantScope<'a> = match receiver {
        // A generic receiver is instantiated into an ordinary named one before type checking;
        // a template has no class to reach through.
        StaticReceiver::Generic(_) => unreachable!(
            "StaticReceiver::Generic must be instantiated by generics::classes"
        ),
        StaticReceiver::Dynamic(_) => return None,
        // `static::` is refused in a constant expression; reading it as `self::` is harmless.
        StaticReceiver::Self_ | StaticReceiver::Static => scope,
        StaticReceiver::Parent => ConstantScope::Built(match scope {
            ConstantScope::Declaring(class) => class.extends.as_deref()?,
            ConstantScope::Built(class_name) => checker.classes.get(class_name)?.parent.as_deref()?,
        }),
        StaticReceiver::Named(class_name) => ConstantScope::Built(class_name.as_str()),
    };
    match owner {
        ConstantScope::Declaring(class) => {
            if let Some(constant) = class.constants.iter().find(|constant| constant.name == name) {
                return Some((constant.value.clone(), owner));
            }
            let parent = class.extends.as_deref()?;
            class_constant_value(checker, ConstantScope::Built(parent), &StaticReceiver::Self_, name)
        }
        ConstantScope::Built(class_name) => {
            let class_name = class_name.trim_start_matches('\\');
            if checker.enums.contains_key(class_name) {
                return None;
            }
            if let Some(info) = checker.classes.get(class_name) {
                return info.constants.get(name).map(|value| (value.clone(), owner));
            }
            checker
                .interfaces
                .get(class_name)?
                .constants
                .get(name)
                .map(|value| (value.clone(), owner))
        }
    }
}

/// A literal of `ty` for the syntactic guess, or `None` when no literal carries the type.
fn type_placeholder(ty: &PhpType, span: Span) -> Option<Expr> {
    let kind = match ty {
        PhpType::Int => ExprKind::IntLiteral(0),
        PhpType::Float => ExprKind::FloatLiteral(0.0),
        PhpType::Str => ExprKind::StringLiteral(String::new()),
        PhpType::Bool => ExprKind::BoolLiteral(true),
        PhpType::False => ExprKind::BoolLiteral(false),
        PhpType::Void => ExprKind::Null,
        _ => return None,
    };
    Some(Expr::new(kind, span))
}

/// Syntactic type of an untyped property default, with every constant (`Class::NAME`, `NAME`)
/// read as `mixed`.
///
/// `infer_expr_type_syntactic` has no class tables, so it answers `string` for ANY scoped
/// constant. For an enum case, or a constant of another type, that is a fabricated type: an
/// untyped `protected $levels = ['debug' => Level::Debug, ...]` became `array<string, string>`,
/// and `return $this->levels[$key]` cast the enum object to a string -- "Object of class
/// Monolog\Level could not be converted to string" in Laravel's `LogManager`. The element (or the
/// property itself, for a bare constant) is `mixed`; the container shape is unchanged.
fn infer_property_default_syntactic(default: &Expr) -> PhpType {
    if matches!(
        default.kind,
        ExprKind::ScopedConstantAccess { .. } | ExprKind::ConstRef(_)
    ) {
        return PhpType::Mixed;
    }
    let inferred = infer_expr_type_syntactic(default);
    if !default_array_holds_scoped_constant(default) {
        return inferred;
    }
    match inferred {
        PhpType::Array(_) => PhpType::Array(Box::new(PhpType::Mixed)),
        PhpType::AssocArray { key, .. } => PhpType::AssocArray {
            key,
            value: Box::new(PhpType::Mixed),
        },
        other => other,
    }
}

/// Whether an array-literal default holds a scoped constant (`Class::NAME`) at any depth.
fn default_array_holds_scoped_constant(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::ScopedConstantAccess { .. } | ExprKind::ConstRef(_) => true,
        ExprKind::ArrayLiteral(items) => items.iter().any(default_array_holds_scoped_constant),
        ExprKind::ArrayLiteralAssoc(pairs) => pairs
            .iter()
            .any(|(_, value)| default_array_holds_scoped_constant(value)),
        _ => false,
    }
}

/// PHP treats a plain untyped property with no explicit default as `= null`: the slot
/// implicitly holds null until first written, and `ReflectionProperty` reports a null
/// default. Synthesizes that implicit `= null` so propinit, inline construction, and
/// reflection emit the same default an explicit `= null` would. Promoted, abstract,
/// by-ref, and hooked properties keep their parsed (absent) default: their
/// initialization flows through constructors or accessors instead of propinit.
fn untyped_property_schema_default(prop: &ClassProperty) -> Option<Expr> {
    if prop.type_expr.is_none()
        && prop.default.is_none()
        && !prop.is_promoted
        && !prop.is_abstract
        && !prop.by_ref
        && !prop.hooks.get
        && !prop.hooks.set
    {
        Some(Expr::new(ExprKind::Null, prop.span))
    } else {
        prop.default.clone()
    }
}

/// Recursively widens literal `false` members to `bool` for mutable property storage shapes.
fn widen_false_literal_storage_type(ty: PhpType) -> PhpType {
    match ty {
        PhpType::False => PhpType::Bool,
        PhpType::Array(element) => PhpType::Array(Box::new(widen_false_literal_storage_type(*element))),
        PhpType::AssocArray { key, value } => PhpType::AssocArray {
            key: Box::new(widen_false_literal_storage_type(*key)),
            value: Box::new(widen_false_literal_storage_type(*value)),
        },
        PhpType::Union(members) => PhpType::Union(
            members
                .into_iter()
                .map(widen_false_literal_storage_type)
                .collect(),
        ),
        other => other,
    }
}

/// Resolves the declared type for a property from its `type_expr` using
/// `checker.resolve_declared_property_hint`. Returns `Ok(None)` if the
/// property has no type declaration. Errors are mapped to the property's
/// span and name for clear diagnostics.
fn resolve_property_declared_type(
    checker: &Checker,
    class_name: &str,
    prop: &ClassProperty,
) -> Result<Option<PhpType>, CompileError> {
    prop.type_expr
        .as_ref()
        .map(|type_expr| {
            checker.resolve_declared_property_type_hint(
                type_expr,
                prop.span,
                &format!("Property {}::${}", class_name, prop.name),
            )
        })
        .transpose()
}

/// Validates a property's PHP 8.4 asymmetric visibility. The write (`set`) visibility must not be
/// weaker (more permissive) than the read visibility, and the property must be typed, matching
/// PHP. Returns `Ok(())` when the property declares no `set` visibility.
fn validate_asymmetric_visibility(prop: &ClassProperty) -> Result<(), CompileError> {
    if let Some(set_visibility) = &prop.set_visibility {
        if visibility_rank(set_visibility) > visibility_rank(&prop.visibility) {
            return Err(CompileError::new(
                prop.span,
                &format!(
                    "Asymmetric set visibility must not be weaker than the get visibility: ${}",
                    prop.name
                ),
            ));
        }
        if prop.type_expr.is_none() {
            return Err(CompileError::new(
                prop.span,
                &format!(
                    "Property with asymmetric visibility must have a type: ${}",
                    prop.name
                ),
            ));
        }
    }
    Ok(())
}

/// Computes explicit write access or the implicit protected setter of public readonly storage.
fn effective_set_visibility(class: &FlattenedClass, prop: &ClassProperty) -> Visibility {
    prop.set_visibility.clone().unwrap_or_else(|| {
        if (class.is_readonly_class || prop.readonly) && prop.visibility == Visibility::Public {
            Visibility::Protected
        } else { prop.visibility.clone() }
    })
}

/// A private setter is implicitly final only when it restricts a wider read visibility.
fn property_is_effectively_final(prop: &ClassProperty) -> bool {
    prop.is_final || (prop.set_visibility == Some(Visibility::Private)
        && prop.visibility != Visibility::Private)
}

/// Records effective setter access while retaining explicit public(set) for readonly Reflection.
fn apply_set_visibility(state: &mut ClassBuildState, class: &FlattenedClass, prop: &ClassProperty) {
    let set_visibility = effective_set_visibility(class, prop);
    let explicit_readonly_public_set = prop.set_visibility == Some(Visibility::Public)
        && (class.is_readonly_class || prop.readonly);
    if explicit_readonly_public_set || set_visibility != prop.visibility {
        state
            .property_set_visibilities
            .insert(prop.name.clone(), set_visibility);
    } else {
        state.property_set_visibilities.remove(&prop.name);
    }
}
