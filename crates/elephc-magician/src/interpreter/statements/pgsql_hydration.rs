//! Purpose:
//! Hydrates PostgreSQL rows into objects whose classes were declared in eval.
//!
//! Called from:
//! - Magician's native function dispatcher after it binds the PHP arguments.
//!
//! Key details:
//! - The host owns the result cursor. Magician owns the object and invokes its constructor.

use super::*;
use crate::runtime_hooks::owner_frames::{RuntimeOwnerSlot, with_runtime_owners};

/// Handles runtime class declarations after native positional and named arguments are bound.
pub(in crate::interpreter) fn eval_pgsql_fetch_object(
    args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let Some(&class_arg) = args.get(2) else { return Ok(None) };
    if values.type_tag(class_arg)? != EVAL_TAG_STRING || args.len() > 4 {
        return Ok(None);
    }
    let Ok(requested) = String::from_utf8(values.string_bytes(class_arg)?) else {
        return Ok(None);
    };
    let class = context.class(&requested).cloned();
    let refused = if let Some(decl) = context.interface(&requested) {
        Some(format!("Cannot instantiate interface {}", decl.name()))
    } else if let Some(decl) = context.enum_decl(&requested) {
        Some(format!("Cannot instantiate enum {}", decl.name()))
    } else if let Some(decl) = context.trait_decl(&requested) {
        Some(format!("Cannot instantiate trait {}", decl.name()))
    } else if let Some(decl) = class.as_ref().filter(|decl| decl.is_abstract()) {
        Some(format!("Cannot instantiate abstract class {}", decl.name()))
    } else {
        None
    };
    if class.is_none() && refused.is_none() {
        return Ok(None);
    }

    // libpq still advances the cursor and reports exhaustion before class allocation.
    let row = eval_host_prelude_values_result("__elephc_pg_object_row", &args[..2], context, values)?;
    with_eval_cell_replacement(row, context, values, |row, context, values| {
        if !values.is_array_like(row)? {
            return Ok(Some(row));
        }
        if let Some(message) = refused {
            return eval_throw_error(&message, context, values);
        }
        let class = class.ok_or(EvalStatus::RuntimeFatal)?;
        let object = RuntimeOwnerSlot::new(eval_dynamic_class_allocate_object(
            &class, context, &mut ElephcEvalScope::new(), values,
        )?);
        with_runtime_owners(&object, || {
            let initialized = (|| {
                write_fields(class.name(), object.borrowed(), row, context, values)?;
                let returned = if let Some(&parameters) = args.get(3) {
                    with_eval_array_call_arguments(parameters, context, values, |args, context, values| {
                        call_constructor(class.name(), object.borrowed(), args, context, values)
                    })?
                } else {
                    call_constructor(class.name(), object.borrowed(), Vec::new(), context, values)?
                };
                release_expr_result(returned, context, values)
            })();
            object.finish(initialized, |object| {
                discard_failed_dynamic_object(object, context, values);
                Ok(())
            }).map(Some)
        })
    })
}

/// Writes the physical row before invoking any constructor, preserving property hook semantics.
fn write_fields(
    class: &str, object: RuntimeCellHandle, row: RuntimeCellHandle,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let identity = values.object_identity(object)?;
    let direct = can_attach_row(class, context, values)?;
    context.push_class_scope(class);
    let written = (|| {
        for index in 0..values.array_len(row)? {
            let key = values.array_iter_key(row, index)?;
            with_eval_value_lease(key, context, values, |key, context, values| {
                let text = values.cast_string(key)?;
                with_eval_value_lease(text, context, values, |text, context, values| {
                    let name = String::from_utf8(values.string_bytes(text)?).map_err(|_| EvalStatus::RuntimeFatal)?;
                    let field = values.array_iter_value(row, index)?;
                    with_eval_value_lease(field, context, values, |field, context, values| {
                        if direct {
                            eval_write_public_dynamic_property(object, identity, class, &name, field, context, values)
                        } else {
                            write_declared_field(class, object, &name, field, context, values)
                        }
                    })
                })
            })?;
        }
        Ok(())
    })();
    context.pop_class_scope();
    if matches!(written, Err(EvalStatus::UncaughtThrowable))
        && crate::eval_php_profile::eval_php_version_id() < 80_200
        && has_constructor(class, context, values)?
    {
        let previous = context.take_pending_throw().ok_or(EvalStatus::RuntimeFatal)?;
        return with_eval_value_lease(previous, context, values, |previous, context, values| {
            eval_throw_builtin_exception_with_previous(
                "Exception", &format!("Could not execute {class}::__construct()"),
                Some(previous), context, values,
            )
        });
    }
    written
}

/// libpq delivers text or SQL NULL. Apply PHP's weak typed-property rules in the receiving scope.
fn write_declared_field(
    class: &str, object: RuntimeCellHandle, name: &str, field: RuntimeCellHandle,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let declared = eval_dynamic_property_for_access(class, name, context).filter(|(owner, prop)|
        !prop.is_static() && !prop.has_set_hook()
            && validate_eval_member_access(owner, prop.visibility(), context).is_ok());
    let Some((owner, ty)) = declared.and_then(|(owner, prop)|
        prop.property_type().cloned().map(|ty| (owner, ty))) else {
        return eval_property_set_result(object, name, field, context, values);
    };
    if eval_method_parameter_type_accepts_exact(&ty, field, context, values)? {
        return eval_property_set_result(object, name, field, context, values);
    }
    if values.type_tag(field)? == EVAL_TAG_STRING && !ty.is_intersection() {
        if let Some(value) = coerce_text_field(&ty, field, values)? {
            return with_eval_value_lease(value, context, values, |value, context, values|
                eval_property_set_result(object, name, value, context, values));
        }
    }
    let given = eval_given_type_name(field, context, values)?;
    let expected = eval_boundary_type_label(&ty, Some(&owner), Some(class), context)?;
    eval_throw_type_error(
        &format!("Cannot assign {given} to property {owner}::${name} of type {expected}"),
        context, values,
    )
}

/// PHP prefers the numeric representation of a string when a union accepts both int and float.
fn coerce_text_field(
    ty: &EvalParameterType, field: RuntimeCellHandle, values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    use EvalParameterTypeVariant::{Bool, Float, Int};
    let variants = ty.variants();
    let bytes = values.string_bytes(field)?;
    let source = std::str::from_utf8(&bytes).ok();
    let text = source.map(|source|
        source.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{b}' | '\u{c}')));
    let integer_syntax = text.is_some_and(|s| s.parse::<i64>().is_ok());
    if variants.contains(&Int) && (integer_syntax || !variants.contains(&Float)) {
        if let Some(source) = source {
            if let Some(integer) = eval_weak_text_int(source, values)? {
                return values.int(integer).map(Some);
            }
        }
    }
    if variants.contains(&Float) {
        // Rust also accepts inf and NaN spellings; PHP requires decimal digits.
        if let Some(number) = text.filter(|s| s.bytes().any(|c| c.is_ascii_digit()))
            .and_then(|s| s.parse::<f64>().ok())
        {
            return values.float(number).map(Some);
        }
    }
    if variants.contains(&Bool) {
        return values.cast_bool(field).map(Some);
    }
    Ok(None)
}

/// PHP attaches a row directly only when no physical instance slot or __set handles the fields.
fn can_attach_row(
    class: &str, context: &ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    if context.class_method(class, "__set").is_some()
        || context.class_chain(class).iter().any(|decl| decl.properties().iter()
            .any(|p| !p.is_static() && !p.is_virtual() && !p.is_abstract()))
    {
        return Ok(false);
    }
    let Some(parent) = context.class_native_parent_name(class) else { return Ok(true) };
    if eval_aot_method_dispatch_metadata_in_hierarchy(&parent, "__set", context, values)?.is_some() {
        return Ok(false);
    }
    let names = values.reflection_property_names(&parent)?;
    for name in eval_owned_runtime_string_array_to_vec(names, values)? {
        if values.reflection_property_flags(&parent, &name)?.is_some_and(|flags|
            flags & (EVAL_REFLECTION_MEMBER_FLAG_STATIC | EVAL_REFLECTION_MEMBER_FLAG_VIRTUAL) == 0)
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Finds constructors declared in either eval or a compiled parent class.
fn has_constructor(
    class: &str, context: &ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    if context.class_method(class, "__construct").is_some() {
        return Ok(true);
    }
    let Some(parent) = context.class_native_parent_name(class) else { return Ok(false) };
    Ok(eval_aot_method_dispatch_metadata_in_hierarchy(&parent, "__construct", context, values)?.is_some())
}

/// Calls the known constructor with PHP's original named or positional argument array.
fn call_constructor(
    class: &str, object: RuntimeCellHandle, args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if let Some((owner, constructor)) = context.class_method(class, "__construct") {
        return eval_dynamic_method_with_values_and_ref_mode(
            &owner, class, &constructor, object, constructor.parameter_is_by_ref(), args,
            EvalByRefBindingMode::RequireTarget, context, values,
        );
    }
    if let Some(parent) = context.class_native_parent_name(class) {
        if eval_aot_method_dispatch_metadata_in_hierarchy(&parent, "__construct", context, values)?.is_some() {
            eval_native_constructor_with_evaluated_args_and_ref_mode(
                &parent, object, args, EvalByRefBindingMode::RequireTarget, context, values,
            )?;
            return values.null();
        }
    }
    if !args.is_empty() {
        let exception = if crate::eval_php_profile::eval_php_version_id() < 80_300 {
            "Exception"
        } else {
            "ValueError"
        };
        return eval_throw_builtin_exception(exception, &format!(
            "pg_fetch_object(): Argument #3 ($class) must be empty when the specified class ({class}) does not have a constructor"
        ), context, values);
    }
    values.null()
}
