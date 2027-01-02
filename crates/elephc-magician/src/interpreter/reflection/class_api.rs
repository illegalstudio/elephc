//! Purpose:
//! Implements eval-backed `ReflectionClass` query and static-property APIs.
//! It keeps the public method dispatch layer separate from owner construction.
//!
//! Called from:
//! - `crate::interpreter::statements` while dispatching Reflection methods.
//!
//! Key details:
//! - Queries combine eval declarations with focused AOT metadata hooks.
//! - PHP-visible errors and missing-member results are preserved at this boundary.

use super::*;

/// Handles eval-backed `ReflectionClass::implementsInterface()` calls.
pub(in crate::interpreter) fn eval_reflection_class_implements_interface_result(
    identity: u64,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if !method_name.eq_ignore_ascii_case("implementsInterface") {
        return Ok(None);
    }
    let Some(reflected_name) = context
        .eval_reflection_class_name(identity)
        .map(str::to_string)
    else {
        return Ok(None);
    };
    let args = bind_evaluated_function_args(&[String::from("interface")], evaluated_args)?;
    let interface_name = eval_reflection_string_arg(args[0], values)?;
    if !eval_reflection_interface_exists(&interface_name, context, values)? {
        if eval_reflection_non_interface_exists(&interface_name, context, values)? {
            return eval_throw_reflection_exception(
                &format!("{} is not an interface", interface_name),
                context,
                values,
            );
        }
        return eval_throw_reflection_exception(
            &format!("Interface \"{}\" does not exist", interface_name),
            context,
            values,
        );
    }
    let result = if eval_reflection_class_like_exists(&reflected_name, context) {
        eval_reflection_class_implements_interface_name(
            &reflected_name,
            &interface_name,
            context,
            values,
        )?
    } else if eval_runtime_interface_exists(&reflected_name, values)? {
        eval_reflection_same_class_like_name(&reflected_name, &interface_name)
    } else {
        let reflected_class = values.string(&reflected_name)?;
        let result = values.object_is_a(reflected_class, &interface_name, false);
        values.release(reflected_class)?;
        result?
    };
    values.bool_value(result).map(Some)
}

/// Handles eval-backed `ReflectionClass::isSubclassOf()` calls.
pub(in crate::interpreter) fn eval_reflection_class_is_subclass_of_result(
    identity: u64,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if !method_name.eq_ignore_ascii_case("isSubclassOf") {
        return Ok(None);
    }
    let Some(reflected_name) = context
        .eval_reflection_class_name(identity)
        .map(str::to_string)
    else {
        return Ok(None);
    };
    let args = bind_evaluated_function_args(&[String::from("class")], evaluated_args)?;
    let target_name = eval_reflection_string_arg(args[0], values)?;
    if !eval_reflection_class_like_exists(&target_name, context)
        && !values.class_exists(&target_name)?
        && !eval_runtime_interface_exists(&target_name, values)?
        && !values.trait_exists(&target_name)?
        && !values.enum_exists(&target_name)?
    {
        return eval_throw_reflection_exception(
            &format!("Class \"{}\" does not exist", target_name),
            context,
            values,
        );
    }
    let result = if eval_reflection_class_like_exists(&reflected_name, context) {
        eval_reflection_class_is_subclass_of_name(
            &reflected_name,
            &target_name,
            context,
            values,
        )?
    } else {
        let reflected_class = values.string(&reflected_name)?;
        let result = values.object_is_a(reflected_class, &target_name, true)?;
        values.release(reflected_class)?;
        result
    };
    values.bool_value(result).map(Some)
}

/// Handles eval-backed `ReflectionClass::isInstance()` calls.
pub(in crate::interpreter) fn eval_reflection_class_is_instance_result(
    identity: u64,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if !method_name.eq_ignore_ascii_case("isInstance") {
        return Ok(None);
    }
    let Some(reflected_name) = context
        .eval_reflection_class_name(identity)
        .map(str::to_string)
    else {
        return Ok(None);
    };
    let args = bind_evaluated_function_args(&[String::from("object")], evaluated_args)?;
    let object = args[0];
    if values.type_tag(object)? != EVAL_TAG_OBJECT {
        return Err(EvalStatus::RuntimeFatal);
    }
    let result = dynamic_object_is_a(object, &reflected_name, false, context, values)?
        .map_or_else(|| values.object_is_a(object, &reflected_name, false), Ok)?;
    values.bool_value(result).map(Some)
}

/// Handles eval-backed `ReflectionClass` source-location metadata calls.
pub(in crate::interpreter) fn eval_reflection_class_source_location_result(
    identity: u64,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let method_key = method_name.to_ascii_lowercase();
    if !matches!(
        method_key.as_str(),
        "getfilename" | "getstartline" | "getendline"
    ) {
        return Ok(None);
    }
    let Some(reflected_name) = context.eval_reflection_class_name(identity) else {
        return Ok(None);
    };
    let (source_file, source_location) =
        if let Some(metadata) = eval_reflection_class_like_attributes(reflected_name, context) {
            (None, metadata.source_location)
        } else {
            eval_reflection_aot_class_source_metadata(reflected_name, values)?
        };
    eval_reflection_source_location_result(
        method_key.as_str(),
        source_file.as_deref(),
        source_location,
        evaluated_args,
        context,
        values,
    )
}

/// Returns AOT source-file and line metadata for a generated ReflectionClass.
fn eval_reflection_aot_class_source_metadata(
    class_name: &str,
    values: &mut impl RuntimeValueOps,
) -> Result<(Option<String>, Option<EvalSourceLocation>), EvalStatus> {
    let Some(flags) = values.reflection_class_flags(class_name.trim_start_matches('\\'))? else {
        return Ok((None, None));
    };
    let Some(source_location) = eval_reflection_aot_class_source_location_from_flags(flags) else {
        return Ok((None, None));
    };
    let Some(source_file) = values.reflection_source_file()? else {
        return Ok((None, None));
    };
    Ok((Some(source_file), Some(source_location)))
}

/// Decodes AOT ReflectionClass source lines packed into high flag bits.
fn eval_reflection_aot_class_source_location_from_flags(flags: u64) -> Option<EvalSourceLocation> {
    let start_line = ((flags >> EVAL_REFLECTION_CLASS_SOURCE_START_SHIFT)
        & EVAL_REFLECTION_CLASS_SOURCE_LINE_MASK) as i64;
    let end_line = ((flags >> EVAL_REFLECTION_CLASS_SOURCE_END_SHIFT)
        & EVAL_REFLECTION_CLASS_SOURCE_LINE_MASK) as i64;
    (start_line > 0 && end_line >= start_line)
        .then(|| EvalSourceLocation::new(start_line, end_line))
}

/// Handles eval-backed `ReflectionClass` scalar metadata methods.
pub(in crate::interpreter) fn eval_reflection_class_basic_metadata_result(
    identity: u64,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let Some(reflected_name) = context
        .eval_reflection_class_name(identity)
        .map(str::to_string)
    else {
        return Ok(None);
    };
    let method_key = method_name.to_ascii_lowercase();
    let Some(metadata) = eval_reflection_class_like_attributes(&reflected_name, context) else {
        // AOT class reflectors have no eval class registration. Read the public
        // contract before delegating remaining methods to the runtime reflector.
        let Some(contract) = elephc_builtin_contract::lookup_class(&reflected_name)
            .filter(|contract| contract.module.is_php() && eval_reflection_class_like_is_internal(&reflected_name))
        else { return Ok(None) };
        return match method_key.as_str() {
            "getextensionname" => {
                eval_reflection_bind_no_args(evaluated_args)?;
                values.string(contract.module.registered_name()).map(Some)
            }
            "getconstructor" if !contract.method_is_php_visible("__construct") => {
                eval_reflection_bind_no_args(evaluated_args)?;
                values.null().map(Some)
            }
            _ => Ok(None),
        };
    };
    match method_key.as_str() {
        "getname" => {
            eval_reflection_bind_no_args(evaluated_args)?;
            values.string(&metadata.resolved_name).map(Some)
        }
        "getextensionname" => {
            eval_reflection_bind_no_args(evaluated_args)?;
            let module = elephc_builtin_contract::lookup_class(&metadata.resolved_name)
                .filter(|_| metadata.flags & EVAL_REFLECTION_CLASS_FLAG_INTERNAL != 0)
                .map(|contract| contract.module).filter(|module| module.is_php());
            match module {
                Some(module) => values.string(module.registered_name()).map(Some),
                None => values.bool_value(false).map(Some),
            }
        }
        "getshortname" => {
            eval_reflection_bind_no_args(evaluated_args)?;
            values
                .string(&eval_reflection_short_name(&metadata.resolved_name))
                .map(Some)
        }
        "getnamespacename" => {
            eval_reflection_bind_no_args(evaluated_args)?;
            values
                .string(&eval_reflection_namespace_name(&metadata.resolved_name))
                .map(Some)
        }
        "innamespace" => {
            eval_reflection_bind_no_args(evaluated_args)?;
            values
                .bool_value(!eval_reflection_namespace_name(&metadata.resolved_name).is_empty())
                .map(Some)
        }
        "getinterfacenames" => {
            eval_reflection_bind_no_args(evaluated_args)?;
            let interface_names =
                eval_reflection_eval_metadata_interface_names(&metadata, context, values)?;
            eval_reflection_string_array_result(&interface_names, values).map(Some)
        }
        "gettraitnames" => {
            eval_reflection_bind_no_args(evaluated_args)?;
            eval_reflection_string_array_result(&metadata.trait_names, values).map(Some)
        }
        "getparentclass" => {
            eval_reflection_bind_no_args(evaluated_args)?;
            eval_reflection_related_class_result(
                EVAL_REFLECTION_OWNER_CLASS,
                metadata.parent_class_name.as_deref(),
                context,
                values,
            )
            .map(Some)
        }
        "getconstructor" => {
            eval_reflection_bind_no_args(evaluated_args)?;
            eval_reflection_constructor_object_result(
                EVAL_REFLECTION_OWNER_CLASS,
                &metadata.resolved_name,
                context,
                values,
            )
            .map(Some)
        }
        "getmodifiers" => {
            eval_reflection_bind_no_args(evaluated_args)?;
            values.int(metadata.modifiers as i64).map(Some)
        }
        "isfinal" => eval_reflection_class_flag_result(
            metadata.flags,
            EVAL_REFLECTION_CLASS_FLAG_FINAL,
            evaluated_args,
            values,
        ),
        "isabstract" => eval_reflection_class_flag_result(
            metadata.flags,
            EVAL_REFLECTION_CLASS_FLAG_ABSTRACT,
            evaluated_args,
            values,
        ),
        "isinterface" => eval_reflection_class_flag_result(
            metadata.flags,
            EVAL_REFLECTION_CLASS_FLAG_INTERFACE,
            evaluated_args,
            values,
        ),
        "istrait" => eval_reflection_class_flag_result(
            metadata.flags,
            EVAL_REFLECTION_CLASS_FLAG_TRAIT,
            evaluated_args,
            values,
        ),
        "isenum" => eval_reflection_class_flag_result(
            metadata.flags,
            EVAL_REFLECTION_CLASS_FLAG_ENUM,
            evaluated_args,
            values,
        ),
        "isreadonly" => eval_reflection_class_flag_result(
            metadata.flags,
            EVAL_REFLECTION_CLASS_FLAG_READONLY,
            evaluated_args,
            values,
        ),
        "isanonymous" => eval_reflection_class_flag_result(
            metadata.flags,
            EVAL_REFLECTION_CLASS_FLAG_ANONYMOUS,
            evaluated_args,
            values,
        ),
        "isinstantiable" => eval_reflection_class_flag_result(
            metadata.flags,
            EVAL_REFLECTION_CLASS_FLAG_INSTANTIABLE,
            evaluated_args,
            values,
        ),
        "iscloneable" => eval_reflection_class_flag_result(
            metadata.flags,
            EVAL_REFLECTION_CLASS_FLAG_CLONEABLE,
            evaluated_args,
            values,
        ),
        "isiterable" | "isiterateable" => {
            let flags = eval_reflection_eval_metadata_flags(&metadata, context, values)?;
            eval_reflection_class_flag_result(
                flags,
                EVAL_REFLECTION_CLASS_FLAG_ITERABLE,
                evaluated_args,
                values,
            )
        }
        "isinternal" => eval_reflection_class_flag_result(
            metadata.flags,
            EVAL_REFLECTION_CLASS_FLAG_INTERNAL,
            evaluated_args,
            values,
        ),
        "isuserdefined" => eval_reflection_class_flag_result(
            metadata.flags,
            EVAL_REFLECTION_CLASS_FLAG_USER_DEFINED,
            evaluated_args,
            values,
        ),
        _ => Ok(None),
    }
}

/// Handles `ReflectionClass::__toString()` calls for eval-visible class metadata.
pub(in crate::interpreter) fn eval_reflection_class_to_string_result(
    identity: u64,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if !method_name.eq_ignore_ascii_case("__toString") {
        return Ok(None);
    }
    let Some(reflected_name) = context
        .eval_reflection_class_name(identity)
        .map(str::to_string)
    else {
        return Ok(None);
    };
    eval_reflection_bind_no_args(evaluated_args)?;
    let rendered = eval_reflection_class_to_string(&reflected_name, context, values)?;
    values.string(&rendered).map(Some)
}

/// Returns one boolean ReflectionClass flag after validating a no-arg call.
fn eval_reflection_class_flag_result(
    flags: u64,
    flag: u64,
    evaluated_args: Vec<EvaluatedCallArg>,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    eval_reflection_bind_no_args(evaluated_args)?;
    values.bool_value(flags & flag != 0).map(Some)
}

/// Handles eval-backed `ReflectionClass::hasMethod()` calls.
pub(in crate::interpreter) fn eval_reflection_class_has_method_result(
    identity: u64,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if !method_name.eq_ignore_ascii_case("hasMethod") {
        return Ok(None);
    }
    let Some(reflected_name) = context
        .eval_reflection_class_name(identity)
        .map(str::to_string)
    else {
        return Ok(None);
    };
    let args = bind_evaluated_function_args(&[String::from("name")], evaluated_args)?;
    let requested_name = eval_reflection_string_arg(args[0], values)?;
    let exists =
        if let Some(metadata) = eval_reflection_class_like_attributes(&reflected_name, context) {
            metadata
                .method_names
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&requested_name))
        } else {
            eval_reflection_aot_method_metadata_if_exists(&reflected_name, &requested_name, values)?
                .is_some()
        };
    values.bool_value(exists).map(Some)
}

/// Handles eval-backed `ReflectionClass::hasProperty()` and inherited `ReflectionObject` calls.
pub(in crate::interpreter) fn eval_reflection_class_has_property_result(
    object: RuntimeCellHandle,
    identity: u64,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if !method_name.eq_ignore_ascii_case("hasProperty") {
        return Ok(None);
    }
    let Some(reflected_name) = context
        .eval_reflection_class_name(identity)
        .map(str::to_string)
    else {
        return Ok(None);
    };
    let args = bind_evaluated_function_args(&[String::from("name")], evaluated_args)?;
    let property_name = eval_reflection_string_arg(args[0], values)?;
    let mut exists =
        if let Some(metadata) = eval_reflection_class_like_attributes(&reflected_name, context) {
            metadata
                .property_names
                .iter()
                .any(|name| name == &property_name)
        } else {
            eval_reflection_aot_property_metadata_if_exists(
                &reflected_name,
                &property_name,
                context,
                values,
            )?
            .is_some()
                || eval_reflection_native_interface_property_requirement(
                    &reflected_name,
                    &property_name,
                    context,
                )
                .is_some()
        };
    if !exists {
        if let Some(dynamic_object) =
            eval_reflection_object_reflected_object(object, context, values)?
        {
            let dynamic_exists = eval_reflection_object_dynamic_property_exists(
                dynamic_object,
                &property_name,
                values,
            );
            values.release(dynamic_object)?;
            exists = dynamic_exists?;
        }
    }
    values.bool_value(exists).map(Some)
}

/// Handles eval-backed `ReflectionClass::hasConstant()` calls.
pub(in crate::interpreter) fn eval_reflection_class_has_constant_result(
    identity: u64,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if !method_name.eq_ignore_ascii_case("hasConstant") {
        return Ok(None);
    }
    let Some(reflected_name) = context
        .eval_reflection_class_name(identity)
        .map(str::to_string)
    else {
        return Ok(None);
    };
    let args = bind_evaluated_function_args(&[String::from("name")], evaluated_args)?;
    let constant_name = eval_reflection_string_arg(args[0], values)?;
    let constant_names = eval_reflection_constant_names(&reflected_name, context, values)?;
    values
        .bool_value(constant_names.iter().any(|name| name == &constant_name))
        .map(Some)
}

/// Handles eval-backed `ReflectionEnum` methods that are not inherited from `ReflectionClass`.
pub(in crate::interpreter) fn eval_reflection_enum_methods_result(
    object: RuntimeCellHandle,
    identity: u64,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if !eval_reflection_object_has_class(object, "ReflectionEnum", values)? {
        return Ok(None);
    }
    let Some(reflected_name) = context
        .eval_reflection_class_name(identity)
        .map(str::to_string)
    else {
        return Ok(None);
    };
    let Some(enum_name) = context.resolve_enum_name(&reflected_name) else {
        return Ok(None);
    };
    match method_name.to_ascii_lowercase().as_str() {
        "hascase" => {
            let args = bind_evaluated_function_args(&[String::from("name")], evaluated_args)?;
            let requested_name = eval_reflection_string_arg(args[0], values)?;
            let exists = context
                .enum_decl(&enum_name)
                .and_then(|enum_decl| enum_decl.case(&requested_name))
                .is_some();
            values.bool_value(exists).map(Some)
        }
        "getcase" => {
            let args = bind_evaluated_function_args(&[String::from("name")], evaluated_args)?;
            let requested_name = eval_reflection_string_arg(args[0], values)?;
            let owner_kind = eval_reflection_enum_case_owner_kind(&enum_name, context)?;
            let result = eval_reflection_enum_case_object_result(
                owner_kind,
                &enum_name,
                &requested_name,
                context,
                values,
            )?;
            Ok(Some(result))
        }
        "getcases" => {
            eval_reflection_bind_no_args(evaluated_args)?;
            let (case_names, owner_kind) = {
                let enum_decl = context.enum_decl(&enum_name).ok_or(EvalStatus::RuntimeFatal)?;
                let case_names = enum_decl
                    .cases()
                    .iter()
                    .map(|case| case.name().to_string())
                    .collect::<Vec<_>>();
                (case_names, eval_reflection_enum_case_owner_kind(&enum_name, context)?)
            };
            let mut result = values.object_array_new(case_names.len())?;
            for case_name in &case_names {
                let case_object = eval_reflection_enum_case_object_result(
                    owner_kind, &enum_name, case_name, context, values,
                )?;
                result = crate::interpreter::reflection::owned_collections::push_owned_object(
                    values, result, case_object,
                )?;
            }
            Ok(Some(result))
        }
        "isbacked" => {
            eval_reflection_bind_no_args(evaluated_args)?;
            let is_backed = context
                .enum_decl(&enum_name)
                .and_then(EvalEnum::backing_type)
                .is_some();
            values.bool_value(is_backed).map(Some)
        }
        "getbackingtype" => {
            eval_reflection_bind_no_args(evaluated_args)?;
            let backing_type = context
                .enum_decl(&enum_name)
                .and_then(EvalEnum::backing_type);
            let Some(backing_type) = backing_type else {
                return values.null().map(Some);
            };
            let metadata = eval_reflection_enum_backing_type_metadata(backing_type);
            eval_reflection_type_object_result(&metadata, values).map(Some)
        }
        _ => Ok(None),
    }
}

/// Handles eval-backed `ReflectionClass::getInterfaces()` and `getTraits()` calls.
pub(in crate::interpreter) fn eval_reflection_class_get_relation_objects_result(
    identity: u64,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let relation_kind = if method_name.eq_ignore_ascii_case("getInterfaces") {
        "interfaces"
    } else if method_name.eq_ignore_ascii_case("getTraits") {
        "traits"
    } else {
        return Ok(None);
    };
    if !evaluated_args.is_empty() {
        return Err(EvalStatus::RuntimeFatal);
    }
    let Some(reflected_name) = context
        .eval_reflection_class_name(identity)
        .map(str::to_string)
    else {
        return Ok(None);
    };
    let names =
        if let Some(metadata) = eval_reflection_class_like_attributes(&reflected_name, context) {
            if relation_kind == "interfaces" {
                eval_reflection_eval_metadata_interface_names(&metadata, context, values)?
            } else {
                metadata.trait_names
            }
        } else if relation_kind == "interfaces" {
            eval_reflection_aot_class_interface_names(&reflected_name, values)?
        } else {
            eval_reflection_aot_class_trait_names(&reflected_name, values)?
        };
    eval_reflection_class_object_map_result(&names, context, values).map(Some)
}

/// Handles eval-backed `ReflectionClass::getTraitAliases()` calls.
pub(in crate::interpreter) fn eval_reflection_class_get_trait_aliases_result(
    identity: u64,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if !method_name.eq_ignore_ascii_case("getTraitAliases") {
        return Ok(None);
    }
    eval_reflection_bind_no_args(evaluated_args)?;
    let Some(reflected_name) = context
        .eval_reflection_class_name(identity)
        .map(str::to_string)
    else {
        return Ok(None);
    };
    let aliases = if context.trait_decl(&reflected_name).is_some() {
        context.trait_trait_aliases(&reflected_name)
    } else if eval_reflection_class_like_exists(&reflected_name, context) {
        context.class_trait_aliases(&reflected_name)
    } else {
        eval_reflection_aot_class_trait_aliases(&reflected_name, values)?
    };
    eval_reflection_string_assoc_result(aliases, values).map(Some)
}

/// Handles eval-backed `ReflectionClass::getConstant()` calls.
pub(in crate::interpreter) fn eval_reflection_class_get_constant_result(
    identity: u64,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if !method_name.eq_ignore_ascii_case("getConstant") {
        return Ok(None);
    }
    let Some(reflected_name) = context
        .eval_reflection_class_name(identity)
        .map(str::to_string)
    else {
        return Ok(None);
    };
    let args = bind_evaluated_function_args(&[String::from("name")], evaluated_args)?;
    let constant_name = eval_reflection_string_arg(args[0], values)?;
    if let Some(value) =
        eval_reflection_constant_value(&reflected_name, &constant_name, context, values)?
    {
        return Ok(Some(value));
    }
    values.bool_value(false).map(Some)
}

/// Handles eval-backed `ReflectionClass::getConstants()` calls.
pub(in crate::interpreter) fn eval_reflection_class_get_constants_result(
    identity: u64,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if !method_name.eq_ignore_ascii_case("getConstants") {
        return Ok(None);
    }
    let filter = eval_reflection_member_filter(evaluated_args, values)?;
    let Some(reflected_name) = context
        .eval_reflection_class_name(identity)
        .map(str::to_string)
    else {
        return Ok(None);
    };
    eval_reflection_constants_map(&reflected_name, filter, context, values).map(Some)
}

/// Builds the name-keyed constant map `getConstants()` answers for one reflected class, enum
/// cases included, optionally restricted by a `ReflectionClassConstant::IS_*` filter.
///
/// Shared by eval's own `getConstants()` handler and by class reflector construction, which
/// stores the unfiltered map where the compiled getter reads it.
pub(super) fn eval_reflection_constants_map(
    reflected_name: &str,
    filter: Option<u64>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let names = eval_reflection_constant_names(reflected_name, context, values)?;
    let mut result = values.assoc_new(names.len())?;
    for name in names {
        if !eval_reflection_constant_matches_filter(reflected_name, &name, filter, context, values)?
        {
            continue;
        }
        // A reflector being built (a silent evaluation) stores null for a value php-src has
        // not evaluated yet and eval cannot preview; `getConstants()` evaluates it.
        let value = eval_reflection_constant_value(reflected_name, &name, context, values);
        let value = if context.deprecations_silenced() {
            match crate::interpreter::statements::eval_preview_outcome(value, context, values)? {
                Some(value) => value,
                None => Some(values.null()?),
            }
        } else {
            value?
        };
        let Some(value) = value else {
            continue;
        };
        let key = values.string(&name)?;
        result = crate::interpreter::reflection::owned_collections::insert_retained_element(values, result, key, value)?;
    }
    Ok(result)
}

/// What `ReflectionClass::getDefaultProperties()` answers for one reflected class.
pub(super) enum EvalReflectionDefaultProperties {
    /// The name-keyed default values, as one owned array.
    Values(RuntimeCellHandle),
    /// The retained default Error message php throws instead of answering.
    DeferredError(String),
}

/// Handles eval-backed `ReflectionClass::getDefaultProperties()` calls.
pub(in crate::interpreter) fn eval_reflection_class_get_default_properties_result(
    identity: u64,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if !method_name.eq_ignore_ascii_case("getDefaultProperties") {
        return Ok(None);
    }
    if !evaluated_args.is_empty() {
        return Err(EvalStatus::RuntimeFatal);
    }
    let Some(reflected_name) = context
        .eval_reflection_class_name(identity)
        .map(str::to_string)
    else {
        return Ok(None);
    };
    // php-src initializes the class on this call, then evaluates every static default again
    // for the array; the materialization below keeps its own notices out of that.
    eval_raise_class_initialization_deprecations(&reflected_name, context, values)?;
    eval_raise_reflected_static_default_deprecations(&reflected_name, context, values)?;
    context.begin_deprecation_silence();
    let defaults = eval_reflection_default_properties(&reflected_name, context, values);
    context.end_deprecation_silence();
    match defaults? {
        EvalReflectionDefaultProperties::Values(result) => Ok(Some(result)),
        EvalReflectionDefaultProperties::DeferredError(message) => {
            super::super::throwables::eval_throw_error(&message, context, values)
        }
    }
}

/// Materializes the default-property map of one reflected class, or reports the retained
/// default error its declaration deferred to this call.
///
/// Shared by eval's own `getDefaultProperties()` handler and by class reflector construction,
/// which stores the answer where the compiled getter reads it.
pub(super) fn eval_reflection_default_properties(
    reflected_name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<EvalReflectionDefaultProperties, EvalStatus> {
    let property_names = eval_reflection_default_property_names(reflected_name, context, values)?;
    let mut defaults = Vec::new();
    for name in property_names {
        let Some(member) =
            eval_reflection_default_property_metadata(reflected_name, &name, context, values)?
        else {
            continue;
        };
        let declaring_class = member.declaring_class_name.as_deref().unwrap_or(reflected_name);
        if let Some(message) = context.native_property_default_error(declaring_class, &name)
            .or_else(|| context.native_property_default_error(reflected_name, &name))
            .map(str::to_string)
        {
            // Check retained errors before skipping missing values or allocating the result.
            return Ok(EvalReflectionDefaultProperties::DeferredError(message));
        }
        if member.default_value.is_some() { defaults.push((name, member)); }
    }
    let mut result = values.assoc_new(defaults.len())?;
    let outcome = (|| {
        for (name, member) in defaults {
            let default = member.default_value.as_ref().ok_or(EvalStatus::RuntimeFatal)?;
            let value = eval_reflection_member_default_value(&member, default, context, values)?;
            let key = match values.string(&name) {
                Ok(key) => key,
                Err(status) => { let _ = eval_release_value(context, values, value); return Err(status); }
            };
            let stored = values.array_set(result, key, value);
            let released_value = eval_release_value(context, values, value);
            let released_key = values.release(key);
            result = stored?;
            released_value.and(released_key)?;
        }
        Ok(result)
    })();
    if outcome.is_err() { let _ = eval_release_value(context, values, result); }
    outcome.map(EvalReflectionDefaultProperties::Values)
}

/// Handles eval-backed `ReflectionClass::getStaticProperties()` calls.
pub(in crate::interpreter) fn eval_reflection_class_get_static_properties_result(
    identity: u64,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if !method_name.eq_ignore_ascii_case("getStaticProperties") {
        return Ok(None);
    }
    if !evaluated_args.is_empty() {
        return Err(EvalStatus::RuntimeFatal);
    }
    let Some(reflected_name) = context
        .eval_reflection_class_name(identity)
        .map(str::to_string)
    else {
        return Ok(None);
    };
    // Reading the static properties initializes the class, as in php-src.
    eval_raise_class_initialization_deprecations(&reflected_name, context, values)?;
    let property_names = eval_reflection_static_property_names(&reflected_name, context, values)?;
    let mut result = values.assoc_new(property_names.len())?;
    // array_set borrows its key and value while storage retains its own reference, so every
    // per-iteration owner must be released after the loop on every path; release_expr_result
    // keeps storage borrows (eval-declared class cells) untouched.
    let mut operands: Vec<RuntimeCellHandle> = Vec::new();
    let outcome = (|| {
        for name in property_names {
            let Some(value) =
                eval_reflection_static_property_value(&reflected_name, &name, context, values)?
            else {
                continue;
            };
            let key = match values.string(&name) {
                Ok(key) => key,
                Err(status) => {
                    let _ = release_expr_result(value, context, values);
                    return Err(status);
                }
            };
            operands.push(key);
            operands.push(value);
            result = values.array_set(result, key, value)?;
        }
        Ok(result)
    })();
    for operand in operands {
        let _ = release_expr_result(operand, context, values);
    }
    if outcome.is_err() {
        let _ = eval_release_value(context, values, result);
    }
    Ok(Some(outcome?))
}

/// Handles eval-backed `ReflectionClass::getStaticPropertyValue()` calls.
pub(in crate::interpreter) fn eval_reflection_class_get_static_property_value_result(
    identity: u64,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if !method_name.eq_ignore_ascii_case("getStaticPropertyValue") {
        return Ok(None);
    }
    let Some(reflected_name) = context
        .eval_reflection_class_name(identity)
        .map(str::to_string)
    else {
        return Ok(None);
    };
    let (property_name, default_value) =
        eval_reflection_static_property_value_args(evaluated_args)?;
    // php-src initializes the reflected class once the arguments are evaluated, whether the
    // property exists or not.
    eval_raise_class_initialization_deprecations(&reflected_name, context, values)?;
    let property_name = eval_reflection_string_arg(property_name, values)?;
    if let Some(value) =
        eval_reflection_static_property_value(&reflected_name, &property_name, context, values)?
    {
        return Ok(Some(value));
    }
    if let Some(default_value) = default_value {
        return Ok(Some(default_value));
    }
    eval_throw_reflection_exception(
        &format!(
            "Property {}::${} does not exist",
            reflected_name, property_name
        ),
        context,
        values,
    )
}

/// Handles eval-backed `ReflectionClass::setStaticPropertyValue()` calls.
pub(in crate::interpreter) fn eval_reflection_class_set_static_property_value_result(
    identity: u64,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if !method_name.eq_ignore_ascii_case("setStaticPropertyValue") {
        return Ok(None);
    }
    let Some(reflected_name) = context
        .eval_reflection_class_name(identity)
        .map(str::to_string)
    else {
        return Ok(None);
    };
    let args = bind_evaluated_function_args(
        &[String::from("name"), String::from("value")],
        evaluated_args,
    )?;
    let property_name = eval_reflection_string_arg(args[0], values)?;
    // php-src initializes the reflected class once the arguments are evaluated, whether the
    // property exists or not.
    eval_raise_class_initialization_deprecations(&reflected_name, context, values)?;
    let Some(member) =
        eval_reflection_static_property_metadata(&reflected_name, &property_name, context, values)?
    else {
        return eval_reflection_static_property_missing_for_set(
            &reflected_name,
            &property_name,
            context,
            values,
        );
    };
    if !member.is_static {
        return eval_reflection_static_property_missing_for_set(
            &reflected_name,
            &property_name,
            context,
            values,
        );
    }
    if eval_reflection_class_like_exists(&reflected_name, context) {
        let declaring_class = member
            .declaring_class_name
            .as_deref()
            .ok_or(EvalStatus::RuntimeFatal)?;
        store_borrowed_static_property(declaring_class, &property_name, args[1], context, values)?;
    } else {
        let declaring_class = member
            .declaring_class_name
            .as_deref()
            .unwrap_or(reflected_name.as_str());
        let updated = eval_reflection_with_declaring_class_scope(declaring_class, context, |_| {
            values.static_property_set(&reflected_name, &property_name, args[1])
        })?;
        if updated {
            return values.null().map(Some);
        }
        return eval_reflection_static_property_missing_for_set(
            &reflected_name,
            &property_name,
            context,
            values,
        );
    }
    values.null().map(Some)
}
