//! Purpose:
//! Constructs Reflection owners for eval and AOT class-like targets.
//! It also centralizes instantiability and constructor visibility metadata.
//!
//! Called from:
//! - `crate::interpreter::reflection` for ReflectionClass/Object/Enum construction.
//!
//! Key details:
//! - Class-like flags merge eval declarations with focused AOT runtime metadata.

use super::*;

/// Builds an eval-backed `ReflectionClass` object when the reflected class-like exists in eval.
pub(super) fn eval_reflection_class_new(
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let args = bind_evaluated_function_args(&[String::from("class_name")], evaluated_args)?;
    let class_name = eval_reflection_class_target_name(args[0], context, values)?;
    if !eval_reflection_class_like_or_runtime_exists(&class_name, context, values)? {
        let _ = crate::interpreter::eval_spl_autoload_class(&class_name, context, values)?;
    }
    let reflected_name = context
        .resolve_class_like_name(&class_name)
        .unwrap_or_else(|| class_name.trim_start_matches('\\').to_string());
    let result = eval_reflection_class_owner_object_result(
        EVAL_REFLECTION_OWNER_CLASS,
        &reflected_name,
        context,
        values,
    )?;
    if result.is_some() {
        return Ok(result);
    }
    eval_throw_reflection_exception(
        &format!("Class \"{}\" does not exist", reflected_name),
        context,
        values,
    )
}

/// Builds an eval-backed `ReflectionObject` from an object instance.
pub(super) fn eval_reflection_object_new(
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let args = bind_evaluated_function_args(&[String::from("object")], evaluated_args)?;
    let tag = values.type_tag(args[0])?;
    if tag != EVAL_TAG_OBJECT {
        return super::class_lookup::eval_throw_type_error(
            &format!(
                "ReflectionObject::__construct(): Argument #1 ($object) must be of type object, {} given",
                eval_reflection_type_error_type_name(tag)
            ),
            context,
            values,
        );
    }
    let reflected_name = eval_reflection_object_class_name(args[0], context, values)?;
    let Some(object) = eval_reflection_class_owner_object_result(
        EVAL_REFLECTION_OWNER_OBJECT,
        &reflected_name,
        context,
        values,
    )?
    else {
        return Err(EvalStatus::RuntimeFatal);
    };
    eval_reflection_with_declaring_class_scope("ReflectionObject", context, |_| {
        values.property_set(object, "__object", args[0])
    })?;
    Ok(Some(object))
}

/// Materializes class metadata for `ReflectionClass` or `ReflectionObject`.
pub(super) fn eval_reflection_class_owner_object_result(
    owner_kind: u64,
    reflected_name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let Some(metadata) = eval_reflection_class_like_attributes(reflected_name, context) else {
        if reflected_name
            .trim_start_matches('\\')
            .eq_ignore_ascii_case("Closure")
        {
            return eval_reflection_builtin_closure_class_object_result(
                owner_kind, context, values,
            )
            .map(Some);
        }
        let Some((flags, modifiers)) = eval_reflection_aot_class_flags(reflected_name, values)?
        else {
            return Ok(None);
        };
        let resolved_name = context.resolve_class_like_name(reflected_name);
        let resolved_name = resolved_name.as_deref().unwrap_or(reflected_name);
        let canonical_name = values
            .reflection_canonical_class_name(resolved_name)?
            .unwrap_or_else(|| resolved_name.trim_start_matches('\\').to_string());
        let method_names = eval_reflection_aot_member_names(
            EVAL_REFLECTION_OWNER_METHOD,
            &canonical_name,
            values,
        )?;
        let property_names = eval_reflection_aot_member_names(
            EVAL_REFLECTION_OWNER_PROPERTY,
            &canonical_name,
            values,
        )?;
        let interface_names = eval_reflection_aot_class_interface_names(&canonical_name, values)?;
        let trait_names = eval_reflection_aot_class_trait_names(&canonical_name, values)?;
        let parent_class_name = eval_reflection_aot_parent_class_name(&canonical_name, values)?;
        let attributes = context.native_class_attributes(&canonical_name);
        let object = eval_reflection_owner_object(
            owner_kind,
            &canonical_name,
            &attributes,
            &interface_names,
            &trait_names,
            &method_names,
            &property_names,
            parent_class_name.as_deref(),
            &[],
            None,
            None,
            None,
            None,
            flags,
            modifiers,
            0,
            None,
            None,
            context,
            values,
        )?;
        let doc_comment = values.reflection_class_doc_comment(&canonical_name)?;
        return eval_reflection_apply_class_doc_comment(
            owner_kind,
            object,
            doc_comment.as_deref(),
            context,
            values,
        )
        .map(Some);
    };
    let interface_names =
        eval_reflection_eval_metadata_interface_names(&metadata, context, values)?;
    let flags = eval_reflection_eval_metadata_flags(&metadata, context, values)?;
    let object = eval_reflection_owner_object(
        owner_kind,
        &metadata.resolved_name,
        &metadata.attributes,
        &interface_names,
        &metadata.trait_names,
        &metadata.method_names,
        &metadata.property_names,
        metadata.parent_class_name.as_deref(),
        &[],
        None,
        None,
        None,
        None,
        flags,
        metadata.modifiers,
        0,
        None,
        None,
        context,
        values,
    )?;
    eval_reflection_apply_class_doc_comment(
        owner_kind,
        object,
        metadata.doc_comment.as_deref(),
        context,
        values,
    )
    .map(Some)
}

/// Stores a reflected class doc comment in native ReflectionClass-compatible slots.
fn eval_reflection_apply_class_doc_comment(
    owner_kind: u64,
    object: RuntimeCellHandle,
    doc_comment: Option<&str>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !matches!(
        owner_kind,
        EVAL_REFLECTION_OWNER_CLASS | EVAL_REFLECTION_OWNER_OBJECT
    ) {
        return Ok(object);
    }
    let Some(doc_comment) = doc_comment else {
        return Ok(object);
    };
    let doc_comment = values.string(doc_comment)?;
    let has_doc_comment = values.bool_value(true)?;
    let stored = eval_reflection_with_declaring_class_scope("ReflectionClass", context, |_| {
        values.property_set(object, "__doc_comment", doc_comment)?;
        values.property_set(object, "__has_doc_comment", has_doc_comment)
    });
    // `property_set` takes its own reference, so the two temporaries are released here, as every
    // other slot writer of this module does; on failure the object is released too.
    let released = values.release(doc_comment).and(values.release(has_doc_comment));
    if let Err(status) = stored.and(released) {
        let _ = values.release(object);
        return Err(status);
    }
    Ok(object)
}

/// Builds the ReflectionClass metadata object for PHP's builtin Closure class.
pub(super) fn eval_reflection_builtin_closure_class_object_result(
    owner_kind: u64,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let flags = EVAL_REFLECTION_CLASS_FLAG_FINAL | EVAL_REFLECTION_CLASS_FLAG_INTERNAL;
    let modifiers = eval_reflection_class_modifiers(true, false, false, false);
    let method_names = eval_reflection_builtin_closure_method_names();
    eval_reflection_owner_object(
        owner_kind,
        "Closure",
        &[],
        &[],
        &[],
        &method_names,
        &[],
        None,
        &[],
        None,
        None,
        None,
        None,
        flags,
        modifiers,
        0,
        None,
        None,
        context,
        values,
    )
}

/// Builds an eval-backed `ReflectionEnum` object for a declared enum.
pub(super) fn eval_reflection_enum_new(
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let args = bind_evaluated_function_args(&[String::from("class_name")], evaluated_args)?;
    let class_name = eval_reflection_class_target_name(args[0], context, values)?;
    let reflected_name = context
        .resolve_enum_name(&class_name)
        .or_else(|| context.resolve_class_like_name(&class_name))
        .unwrap_or_else(|| class_name.trim_start_matches('\\').to_string());
    if context.enum_decl(&reflected_name).is_some() {
        return eval_reflection_enum_object_result(&reflected_name, context, values).map(Some);
    }
    if eval_reflection_class_like_exists(&reflected_name, context) {
        return eval_throw_reflection_exception(
            &format!("Class \"{}\" is not an enum", reflected_name),
            context,
            values,
        );
    }
    if let Some((flags, _)) = eval_reflection_aot_class_flags(&reflected_name, values)? {
        if flags & EVAL_REFLECTION_CLASS_FLAG_ENUM == 0 {
            return eval_throw_reflection_exception(
                &format!("Class \"{}\" is not an enum", reflected_name), context, values,
            );
        }
        return eval_reflection_class_owner_object_result(
            EVAL_REFLECTION_OWNER_ENUM, &reflected_name, context, values,
        );
    }
    eval_throw_reflection_exception(
        &format!("Class \"{}\" does not exist", reflected_name),
        context,
        values,
    )
}

/// Materializes one eval-backed `ReflectionEnum` owner object.
pub(super) fn eval_reflection_enum_object_result(
    enum_name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let reflected_name = context
        .resolve_enum_name(enum_name)
        .unwrap_or_else(|| enum_name.trim_start_matches('\\').to_string());
    let Some(metadata) = eval_reflection_class_like_attributes(&reflected_name, context) else {
        return Err(EvalStatus::RuntimeFatal);
    };
    if !context.has_enum(&metadata.resolved_name) {
        return Err(EvalStatus::RuntimeFatal);
    }
    eval_reflection_owner_object(
        EVAL_REFLECTION_OWNER_ENUM,
        &metadata.resolved_name,
        &metadata.attributes,
        &metadata.interface_names,
        &metadata.trait_names,
        &metadata.method_names,
        &metadata.property_names,
        metadata.parent_class_name.as_deref(),
        &[],
        None,
        None,
        None,
        None,
        metadata.flags,
        metadata.modifiers,
        0,
        None,
        None,
        context,
        values,
    )
}

/// Resolves a ReflectionClass constructor target from a class-name string or object.
pub(super) fn eval_reflection_class_target_name(
    target: RuntimeCellHandle,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<String, EvalStatus> {
    if values.type_tag(target)? == EVAL_TAG_OBJECT {
        return eval_reflection_object_class_name(target, context, values);
    }
    eval_reflection_string_arg(target, values)
}

thread_local! {
    /// Flags of generated classes already found to exist, keyed by the case-folded name.
    static AOT_CLASS_FLAGS: std::cell::RefCell<
        std::collections::HashMap<
            String,
            (u64, u64),
            std::hash::BuildHasherDefault<rustc_hash::FxHasher>,
        >,
    > = std::cell::RefCell::new(std::collections::HashMap::default());
}

/// Returns generated/AOT class flags for synthetic ReflectionClass fallback objects.
///
/// Only a class that EXISTS is remembered: a class never stops existing, and everything the
/// flags describe (kind, final/abstract/readonly, whether the constructor and `__clone` are
/// public) is fixed when it is declared. A miss is not remembered, because a conditionally
/// declared class can start existing later in the request. Each answer costs four existence
/// probes and two lifecycle lookups, and a Symfony request asks for the same classes over and
/// over.
pub(super) fn eval_reflection_aot_class_flags(
    class_name: &str,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<(u64, u64)>, EvalStatus> {
    let key = class_name.trim_start_matches('\\').to_ascii_lowercase();
    if let Some(flags) = AOT_CLASS_FLAGS.with(|cache| cache.borrow().get(&key).copied()) {
        return Ok(Some(flags));
    }
    let answer = eval_reflection_aot_class_flags_uncached(class_name, values)?;
    if let Some(flags) = answer {
        AOT_CLASS_FLAGS.with(|cache| {
            cache.borrow_mut().insert(key, flags);
        });
    }
    Ok(answer)
}

fn eval_reflection_aot_class_flags_uncached(
    class_name: &str,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<(u64, u64)>, EvalStatus> {
    let runtime_class_name = class_name.trim_start_matches('\\');
    let is_class = values.class_exists(runtime_class_name)?;
    let is_interface = eval_runtime_interface_exists(runtime_class_name, values)?;
    let is_trait = values.trait_exists(runtime_class_name)?;
    let is_enum = values.enum_exists(runtime_class_name)?;
    if crate::eval_trace::enabled() {
        eprintln!(
            "[elephc-eval-trace] phase=reflection_aot_class_flags name={runtime_class_name:?} class={is_class} interface={is_interface} trait={is_trait} enum={is_enum}"
        );
    }
    if !(is_class || is_interface || is_trait || is_enum) {
        return Ok(None);
    }
    let mut flags = 0;
    if eval_reflection_class_like_is_internal(runtime_class_name) {
        flags |= EVAL_REFLECTION_CLASS_FLAG_INTERNAL;
    } else {
        flags |= EVAL_REFLECTION_CLASS_FLAG_USER_DEFINED;
    }
    let compiled_flags = values.reflection_class_flags(runtime_class_name)?;
    // The compiled word knows a throwable, however deep below Exception or Error, is not
    // cloneable; the lifecycle lookup below only sees a non-public `__clone`.
    let compiled_refuses_clone = compiled_flags
        .is_some_and(|word| word & EVAL_REFLECTION_CLASS_FLAG_CLONEABLE == 0 && is_class);
    let mut class_flags = compiled_flags.unwrap_or(0);
    if is_enum {
        class_flags &= !EVAL_REFLECTION_CLASS_FLAG_READONLY;
    }
    // The compiled word also knows which compiled classes are iterable (a Traversable class
    // that is not abstract); the builtin list below only covers the runtime's own classes.
    flags |= class_flags
        & (EVAL_REFLECTION_CLASS_FLAG_FINAL
            | EVAL_REFLECTION_CLASS_FLAG_ABSTRACT
            | EVAL_REFLECTION_CLASS_FLAG_READONLY
            | EVAL_REFLECTION_CLASS_FLAG_ITERABLE);
    if is_interface {
        flags |= EVAL_REFLECTION_CLASS_FLAG_INTERFACE;
    }
    if is_trait {
        flags |= EVAL_REFLECTION_CLASS_FLAG_TRAIT;
    }
    if is_enum {
        flags |= EVAL_REFLECTION_CLASS_FLAG_FINAL | EVAL_REFLECTION_CLASS_FLAG_ENUM;
    }
    if eval_reflection_builtin_class_is_iterable(runtime_class_name) {
        flags |= EVAL_REFLECTION_CLASS_FLAG_ITERABLE;
    }
    if is_class && !is_enum && flags & EVAL_REFLECTION_CLASS_FLAG_ABSTRACT == 0 {
        let contract = elephc_builtin_contract::lookup_class(runtime_class_name)
            .filter(|_| flags & EVAL_REFLECTION_CLASS_FLAG_INTERNAL != 0);
        if contract.is_some_and(|class| !class.method_is_php_visible("__construct"))
            || eval_reflection_aot_lifecycle_method_allows_public_reflection(
                runtime_class_name, "__construct", values,
            )? {
            flags |= EVAL_REFLECTION_CLASS_FLAG_INSTANTIABLE;
        }
        if contract.is_none_or(|class| class.cloneable)
            && !compiled_refuses_clone
            && eval_reflection_aot_lifecycle_method_allows_public_reflection(
                runtime_class_name, "__clone", values,
            )? {
            flags |= EVAL_REFLECTION_CLASS_FLAG_CLONEABLE;
        }
    }
    let modifiers = eval_reflection_class_modifiers(
        flags & EVAL_REFLECTION_CLASS_FLAG_FINAL != 0,
        flags & EVAL_REFLECTION_CLASS_FLAG_ABSTRACT != 0,
        flags & EVAL_REFLECTION_CLASS_FLAG_READONLY != 0,
        is_enum,
    );
    Ok(Some((flags, modifiers)))
}

/// Returns AOT class modifiers relevant to validating an eval `extends` clause.
pub(in crate::interpreter) fn eval_reflection_aot_class_inheritance_modifiers(
    class_name: &str,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<(bool, bool)>, EvalStatus> {
    let Some((flags, _)) = eval_reflection_aot_class_flags(class_name, values)? else {
        return Ok(None);
    };
    if flags
        & (EVAL_REFLECTION_CLASS_FLAG_INTERFACE
            | EVAL_REFLECTION_CLASS_FLAG_TRAIT
            | EVAL_REFLECTION_CLASS_FLAG_ENUM)
        != 0
    {
        return Ok(None);
    }
    Ok(Some((
        flags & EVAL_REFLECTION_CLASS_FLAG_FINAL != 0,
        flags & EVAL_REFLECTION_CLASS_FLAG_READONLY != 0,
    )))
}

/// Returns the catchable error for generated/AOT allocation without constructor, if any.
pub(in crate::interpreter) fn eval_reflection_aot_class_without_constructor_error(
    class_name: &str,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<String>, EvalStatus> {
    let Some((flags, _)) = eval_reflection_aot_class_flags(class_name, values)? else {
        return Ok(None);
    };
    Ok(eval_reflection_non_instantiable_error_message(
        class_name, flags,
    ))
}

/// Returns the catchable error for generated/AOT public ReflectionClass construction, if any.
pub(in crate::interpreter) fn eval_reflection_aot_class_public_instantiation_error(
    class_name: &str,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<EvalReflectionInstantiationError>, EvalStatus> {
    let Some((flags, _)) = eval_reflection_aot_class_flags(class_name, values)? else {
        return Ok(None);
    };
    if let Some(message) = eval_reflection_non_instantiable_error_message(class_name, flags) {
        return Ok(Some(EvalReflectionInstantiationError::ThrowableError(message)));
    }
    if flags & EVAL_REFLECTION_CLASS_FLAG_INSTANTIABLE == 0 {
        return Ok(Some(
            EvalReflectionInstantiationError::ReflectionException(format!(
                "Access to non-public constructor of class {}",
                class_name.trim_start_matches('\\')
            )),
        ));
    }
    Ok(None)
}

/// Builds PHP's non-instantiable class-like message from ReflectionClass flags.
pub(super) fn eval_reflection_non_instantiable_error_message(class_name: &str, flags: u64) -> Option<String> {
    let class_name = class_name.trim_start_matches('\\');
    if flags & EVAL_REFLECTION_CLASS_FLAG_ABSTRACT != 0 {
        return Some(format!("Cannot instantiate abstract class {}", class_name));
    }
    if flags & EVAL_REFLECTION_CLASS_FLAG_INTERFACE != 0 {
        return Some(format!("Cannot instantiate interface {}", class_name));
    }
    if flags & EVAL_REFLECTION_CLASS_FLAG_TRAIT != 0 {
        return Some(format!("Cannot instantiate trait {}", class_name));
    }
    if flags & EVAL_REFLECTION_CLASS_FLAG_ENUM != 0 {
        return Some(format!("Cannot instantiate enum {}", class_name));
    }
    None
}

/// Returns whether an absent or public AOT lifecycle method allows public reflection.
pub(super) fn eval_reflection_aot_lifecycle_method_allows_public_reflection(
    class_name: &str,
    method_name: &str,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let Some(flags) = values.reflection_method_flags(class_name, method_name)? else {
        return Ok(true);
    };
    Ok(flags & EVAL_REFLECTION_MEMBER_FLAG_PUBLIC != 0
        && flags & EVAL_REFLECTION_MEMBER_FLAG_ABSTRACT == 0)
}

/// Returns AOT constructor access metadata when the constructor is not public.
pub(in crate::interpreter) fn eval_reflection_aot_non_public_constructor(
    class_name: &str,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<(String, EvalVisibility)>, EvalStatus> {
    let runtime_class_name = class_name.trim_start_matches('\\');
    let Some(flags) = values.reflection_method_flags(runtime_class_name, "__construct")? else {
        return Ok(None);
    };
    let visibility = if flags & EVAL_REFLECTION_MEMBER_FLAG_PRIVATE != 0 {
        EvalVisibility::Private
    } else if flags & EVAL_REFLECTION_MEMBER_FLAG_PROTECTED != 0 {
        EvalVisibility::Protected
    } else {
        return Ok(None);
    };
    let declaring_class = values
        .reflection_method_declaring_class(runtime_class_name, "__construct")?
        .unwrap_or_else(|| runtime_class_name.to_string());
    Ok(Some((declaring_class, visibility)))
}
