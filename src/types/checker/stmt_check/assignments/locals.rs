//! Purpose:
//! Type-checks assignment locals forms.
//! Updates type environments and validates storage-specific rules for locals, arrays, and properties.
//!
//! Called from:
//! - `crate::types::checker::stmt_check::assignments`
//!
//! Key details:
//! - Assignment checking must distinguish value writes, by-reference mutation, nullable access, and declared property contracts.

use crate::errors::CompileError;
use crate::errors::CompileWarning;
use crate::names::{php_symbol_key, Name};
use crate::parser::ast::{
    is_compound_assignment_self_read, BinOp, CallableTarget, Expr, ExprKind, StaticReceiver,
    TypeExpr,
};
use crate::span::Span;
use crate::types::{normalized_array_key_type, PhpType, TypeEnv};

use super::super::super::{Checker, GuardedLocalStorage};
use super::super::narrowing::type_is_definitely_non_null;

/// Binds an otherwise-unbound local as `Mixed` after its assignment fails.
///
/// Error recovery must preserve a valid earlier binding, while ensuring a name
/// introduced by the failed statement does not trigger misleading follow-on
/// `Undefined variable` diagnostics.
fn poison_unbound_local(env: &mut TypeEnv, name: &str) {
    env.entry(name.to_string()).or_insert(PhpType::Mixed);
}

/// Extracts the default expression from a null-coalescing assignment to a specific variable.
///
/// Returns `Some(&default)` if `value` is a `NullCoalesce` expression where the current
/// value is a variable matching `name`. Otherwise returns `None`.
///
/// This is used during null-coalescing assignment type-checking to determine whether
/// the assignment targets an existing variable and what its default expression is.
fn null_coalesce_assignment_default<'a>(name: &str, value: &'a Expr) -> Option<&'a Expr> {
    if let ExprKind::NullCoalesce {
        value: current,
        default,
    } = &value.kind
    {
        if matches!(&current.kind, ExprKind::Variable(current_name) if current_name == name) {
            return Some(default);
        }
    }
    None
}

/// Determines the resulting type of a null-coalescing assignment operation.
///
/// Combines the existing type of `existing` with the inferred type of `default_ty`,
/// returning the merged type or an error if the types are incompatible.
/// Handles special cases: `Void` existing types, `Mixed`, and union types.
///
/// Returns `Ok(PhpType)` with the resolved type, or `Err` if the null-coalescing
/// assignment would violate type constraints.
fn null_coalesce_assignment_type(
    checker: &Checker,
    name: &str,
    existing: &PhpType,
    default_ty: &PhpType,
    default: &Expr,
    span: Span,
    env: &TypeEnv,
) -> Result<PhpType, CompileError> {
    let default_ty = if (*existing == PhpType::Void || Checker::union_contains_void(existing))
        && type_is_definitely_non_null(default_ty)
        && !checker.stored_value_is_non_null(default, default_ty, env)
    {
        checker.normalize_union_type(vec![default_ty.clone(), PhpType::Void])
    } else { default_ty.clone() };
    let default_ty = &default_ty;
    if *existing == PhpType::Void {
        return Ok(default_ty.clone());
    }
    if *existing == PhpType::Mixed {
        return Ok(PhpType::Mixed);
    }
    if matches!(existing, PhpType::Union(_)) {
        if *default_ty == PhpType::Void || checker.type_accepts(existing, default_ty) {
            if !matches!(default_ty, PhpType::Void | PhpType::Mixed | PhpType::Never | PhpType::TaggedScalar)
                && !Checker::union_contains_void(default_ty)
            {
                return Ok(checker.strip_void_from_union(existing));
            }
            return Ok(existing.clone());
        }
        return Err(CompileError::new(
            span,
            &format!(
                "Type error: null coalescing assignment for ${} must keep {}, got {}",
                name, existing, default_ty
            ),
        ));
    }
    if existing == default_ty || matches!(default.kind, ExprKind::Null) {
        return Ok(existing.clone());
    }
    Err(CompileError::new(
        span,
        &format!(
            "Type error: null coalescing assignment for ${} must keep {}, got {}",
            name, existing, default_ty
        ),
    ))
}

/// Checks a statement store while leaving the assigned expression value to expression callers.
pub(super) fn check_assign(
    checker: &mut Checker, name: &str, value: &Expr, span: Span,
    env: &mut TypeEnv, stmt_form: bool,
) -> Result<(), CompileError> {
    // A promotable `array<int>` stored into a candidate local stays raw, and the local is then
    // promotable itself: its element ops dispatch on the heap kind the value may already have.
    let promotes = checker.prepare_promotable_assignment(name, value, env);
    // `$t = $t` keeps what the guard proved: only another local starts from the wider type.
    let widened = match &value.kind {
        ExprKind::Variable(source) if source == name => Vec::new(),
        _ => checker.widen_copied_views(value, env),
    };
    let checked = check_assign_value_type(checker, name, value, span, env, stmt_form);
    checker.restore_copied_views(widened, env);
    checked?;
    // `$total += $n` arrives here as `$total = $total + $n`: an overflow throws when `$total`
    // is a declared `int`.
    let declared = checker.typed_local_names.get(name).cloned();
    checker.record_typed_int_local_store(declared.as_ref(), value);
    // Judged once the value is checked: a call is known to return a promotable value only now.
    if promotes
        && checker.is_promotable_value_expr(value, env)
        && matches!(env.get(name), Some(PhpType::Array(elem)) if elem.codegen_repr() == PhpType::Int)
    {
        checker.record_promotable_array_local(name);
    }
    Ok(())
}

/// Type-checks a simple variable assignment (`$name = value`).
///
/// Handles null-coalescing assignment by extracting the default expression and combining
/// types appropriately. Preserves callable metadata when assigning closures or callable
/// expressions. Updates the type environment with the merged assignment type.
///
/// On success, updates `env` with the resolved type for `name`. On error, returns a
/// type mismatch diagnostic.
///
/// `stmt_form` is `true` only when this assignment IS a statement (`StmtKind::Assign`).
/// An assignment used as an expression (`f($x = "s")`, `$y = ($x = "s")`) yields the
/// assigned value to its enclosing expression, so re-binding `$x` to a fresh slot of a
/// different type there has no single well-defined result value to hand back — only the
/// statement form is eligible for the permissive retype below.
fn check_assign_value_type(
    checker: &mut Checker,
    name: &str,
    value: &Expr,
    span: Span,
    env: &mut TypeEnv,
    stmt_form: bool,
) -> Result<PhpType, CompileError> {
    // A direct reassignment (`$k = ...`) makes `$k` an ordinary local: it is no
    // longer the boxed `Mixed` `foreach` iteration key. Drop the foreach-key
    // marker so a subsequent `$dst[$k] = $v` is routed by `$k`'s real type (e.g.
    // a string key promotes the destination to `AssocArray`) instead of being
    // forced onto the `Array(Mixed)` / `Op::ArraySetMixedKey` path, which would
    // disagree with the lowering (it routes on the index's runtime IR type) and
    // produce a spurious `AssocArray -> Array(Mixed)` backend error.
    checker.foreach_key_locals.remove(name);
    // The same store ends any proof of the old value (`Checker::proven_local_views`).
    checker.end_local_proof(name);

    // PHP allows compound assignment on an undefined variable (`$x += 1`),
    // treating the undefined variable as null/0 with a warning. The parser
    // lowers `$x += 1` to `Assign { name: "x", value: BinaryOp { left:
    // Variable("x"), op: Add, right: 1 } }`. When `$x` is not in `env`, the
    // inference of the BinaryOp would fail with "Undefined variable: $x".
    // Inject the variable as Void (null) so inference treats it as 0/null,
    // matching PHP semantics. `??=` is exempt: null-coalesce is designed to
    // handle undefined variables without warning.
    if !env.contains_key(name) && is_compound_assignment_self_read(value, name, span) {
        let is_null_coalesce = matches!(&value.kind, ExprKind::NullCoalesce { .. });
        env.insert(name.to_string(), PhpType::Void);
        if !is_null_coalesce {
            checker.warnings.push(CompileWarning {
                span,
                message: format!("Undefined variable: ${} (treated as null)", name),
                kind: crate::errors::WarningKind::Warning,
            });
        }
    }

    let null_coalesce_default = null_coalesce_assignment_default(name, value);
    let null_coalesce_origin = null_coalesce_default.and_then(|_| env.get(name).cloned());
    let saved_self_ref_ty = if closure_captures_name_by_ref(value, name) {
        if let Some(previous_ty) = env.insert(name.to_string(), PhpType::Callable) {
            Some(Some(previous_ty))
        } else {
            Some(None)
        }
    } else {
        None
    };
    let callable_source = if let Some(default) = null_coalesce_default {
        if matches!(env.get(name), Some(existing) if *existing == PhpType::Void) {
            default
        } else {
            value
        }
    } else {
        value
    };
    let reflection_class_target = reflection_class_assignment_target(checker, callable_source, env);
    let ty_result: Result<PhpType, CompileError> = (|| {
        if let Some(default) = null_coalesce_default {
            if let Some(existing) = env.get(name).cloned() {
                let default_ty = if existing == PhpType::Void {
                    checker.infer_type_with_assignment_effects(default, env)?
                } else if type_is_definitely_non_null(&existing)
                    && checker.stored_value_is_non_null(&Expr::var(name), &existing, env)
                {
                    // Only a retained coalescing proof justifies skipping compatibility.
                    // A bare non-null type can also belong to a possibly undefined local.
                    let coalesced = checker.definitely_bound_locals.contains(name)
                        && checker.guarded_union_types.get(name).is_some_and(|storage| storage.coalesced);
                    let mut default_env = env.clone();
                    let checked = checker.with_preserved_binding_flow(|checker|
                        checker.infer_type_with_assignment_effects(default, &mut default_env));
                    let ty = checked?;
                    if coalesced { return Ok(existing); }
                    ty
                } else {
                    let mut flow = checker.snapshot_conditional_flow(env);
                    let mut default_env = env.clone();
                    let ty = checker.with_conditional_flow_arm(&mut flow, &mut default_env,
                        |checker, env| checker.infer_type_with_assignment_effects(default, env))?;
                    Checker::merge_short_circuit_storage_effects(env, &default_env);
                    checker.finish_conditional_flow(flow, env);
                    ty
                };
                null_coalesce_assignment_type(checker, name, &existing, &default_ty, default, span, env)
            } else {
                checker.infer_type_with_assignment_effects(value, env)
            }
        } else {
            checker.infer_type_with_assignment_effects(value, env)
        }
    })()
    .and_then(|ty| specialize_callable_array_assignment_type(checker, callable_source, ty, env));
    let metadata_result = match &ty_result {
        Ok(ty) => update_callable_assignment_metadata(checker, name, callable_source, ty, env),
        Err(_) => Ok(()),
    };
    if let Some(previous) = saved_self_ref_ty {
        match previous {
            Some(previous_ty) => {
                env.insert(name.to_string(), previous_ty);
            }
            None => {
                env.remove(name);
            }
        }
    }
    let mut ty = match ty_result {
        Ok(ty) => ty,
        Err(error) => {
            // Error recovery: the initializer failed to type, but the assignment
            // still names `$name`, so register it before propagating the real RHS
            // error. Without this, every later use of `$name` produces a
            // misleading follow-on `Undefined variable: $name` that buries the one
            // genuine diagnostic. Poison it as `Mixed` (unknown) only when it is
            // not already bound, so a valid earlier binding is preserved and no new
            // false diagnostics appear downstream.
            poison_unbound_local(env, name);
            return Err(error);
        }
    };
    if let Err(error) = metadata_result {
        poison_unbound_local(env, name);
        return Err(error);
    }
    let stored_non_null = checker.stored_value_is_non_null(value, &ty, env);
    // An array element or other unproved read can carry null even when its checker
    // type omits it. A nullable destination must not turn that store into a proof.
    if null_coalesce_default.is_none() && type_is_definitely_non_null(&ty)
        && !stored_non_null
        && checker.guarded_local_storage_type(&Expr::var(name), env).or_else(|| env.get(name))
            .is_some_and(Checker::union_contains_void)
    {
        ty = checker.normalize_union_type(vec![ty, PhpType::Void]);
    }
    let may_store_null = checker.stored_value_may_be_null(value, &ty, env);
    update_reflection_class_assignment_metadata(checker, name, reflection_class_target);
    let previous_view = env.get(name).cloned();
    let previous_storage = checker.guarded_union_types.get(name).cloned();
    let previously_bound = checker.definitely_bound_locals.contains(name);
    // A new ordinary store is measured against the binding, then owns its merge result.
    // It must not inherit a read-only flow view or have a widening overwritten afterwards.
    // A sibling guard complement can retain nullable storage only in its narrowing origin.
    let nullable_guard_store = !type_is_definitely_non_null(&ty)
        && checker.guarded_local_storage_type(&Expr::var(name), env)
            .is_some_and(Checker::union_contains_void);
    if null_coalesce_default.is_none()
        && (nullable_guard_store || previous_storage.as_ref().is_some_and(|origin|
            origin.coalesced || !type_is_definitely_non_null(&ty)))
    {
        checker.invalidate_local_flow_narrowing(name, env);
    }
    // A declared scalar local binds the stored value like a parameter and keeps its type.
    let binding = null_coalesce_default.is_none()
        .then(|| checker.declared_scalar_binding(name, env))
        .flatten();
    checker.record_declared_scalar_store(name, value.span, binding.clone());
    if let Some(declared) = binding {
        checker.bind_declared_scalar_local(name, &declared, &ty, value, span, false)?;
        ty = declared;
    }
    let merged = merge_local_assignment_type(checker, name, &ty, value, span, env, stmt_form);
    if merged.is_ok() {
        // A completed non-null store ends the missing-binding alternative. Keep the physical
        // contract while retracting the null that an earlier conditional binding added.
        if !previously_bound && stored_non_null
            && checker.local_flow_read_is_stable(name)
        {
            if let Some(read) = env.get(name).filter(|read| Checker::union_contains_void(read)).cloned() {
                let storage = checker.guarded_local_storage_type(&Expr::var(name), env)
                    .unwrap_or(&read).clone();
                env.insert(name.to_string(), checker.strip_void_from_union(&read));
                checker.guarded_union_types.insert(name.to_string(), GuardedLocalStorage {
                    ty: storage, coalesced: false,
                });
            }
        }
        if null_coalesce_default.is_none() {
            // A compatible non-null store can keep the current read view even when the
            // coalescing contract had to be consulted to validate the write.
            if let (Some(previous), Some(storage)) = (&previous_view, &previous_storage) {
                if storage.coalesced && type_is_definitely_non_null(&ty)
                    && type_is_definitely_non_null(previous)
                    && checker.merged_assignment_type(previous, &ty).as_ref() == Some(previous)
                    && checker.merged_assignment_type(&storage.ty, &ty).as_ref() == Some(&storage.ty)
                    && env.get(name) == Some(&storage.ty)
                {
                    env.insert(name.to_string(), previous.clone());
                    checker.guarded_union_types.insert(name.to_string(), storage.clone());
                }
            }
            let retain = checker.guarded_union_types.get(name).is_some_and(|origin| {
                env.get(name).is_some_and(|view| {
                    checker.merged_assignment_type(&origin.ty, view).as_ref() == Some(&origin.ty)
                })
            });
            if !retain {
                checker.guarded_union_types.remove(name);
            }
            if checker.local_flow_read_is_stable(name) {
                if stored_non_null && env.get(name).is_some_and(Checker::is_raw_non_null_contract) {
                    // Keep a successful fresh-value proof available to later local copies.
                    // A sibling complement may retain nullable storage only in its guard origin.
                    let storage = checker.guarded_local_storage_type(&Expr::var(name), env)
                        .or_else(|| env.get(name)).expect("successful assignment").clone();
                    checker.guarded_union_types.entry(name.to_string())
                        .or_insert(GuardedLocalStorage { ty: storage, coalesced: false });
                } else if checker.guarded_union_types.get(name)
                    .is_some_and(|storage| Checker::is_raw_non_null_contract(&storage.ty))
                {
                    // An unproved replacement ends a previous raw-value proof.
                    checker.guarded_union_types.remove(name);
                }
            }
            // A plain store proves the stored member the way a coalescing one does below.
            super::store_narrowing::narrow_local_to_stored_value(
                checker, name, value, &ty, stored_non_null, env,
            );
        }
        // The assignment merge protects the slot's contract. A coalescing store also proves
        // the current value's narrower type, without changing boxed parameter storage.
        if null_coalesce_default.is_some()
            && !checker.mixed_storage_locals.contains(name)
            && !checker.boxed_ref_aliased_locals.contains(name)
            && !checker.ref_aliased_locals.contains(name)
            && !checker.active_ref_params.contains(name)
            && !checker.active_globals.contains(name)
            && !checker.static_local_names.contains(name)
            && !checker.top_level_binding_is_program_global(name)
        {
            if let Some(origin @ PhpType::Union(_)) = null_coalesce_origin {
                checker.guarded_union_types.entry(name.to_string())
                    .and_modify(|entry| entry.coalesced = true)
                    .or_insert(GuardedLocalStorage { ty: origin, coalesced: true });
            }
            env.insert(name.to_string(), ty.clone());
        }
        if checker.local_conditional_depth == 0 {
            let boxed_source = matches!(&value.kind, ExprKind::Variable(source)
                if checker.boxed_parameter_locals.contains(source));
            if boxed_source {
                checker.boxed_parameter_locals.insert(name.to_string());
            } else {
                checker.boxed_parameter_locals.remove(name);
            }
        }
        // Whatever the environment holds for `name` from here on was put there by this store,
        // so a guard that narrowed the name no longer speaks for it. `merge_local_assignment_type`
        // has already consulted the guard view, which is why this runs after it and not before.
        checker.record_store_over_flow_narrowing(name);
        checker.record_finally_assignment_type(value, &ty);
        // A declared scalar local converts or rejects `null` at the store, as `ty` now says.
        if may_store_null && crate::types::checker::type_may_be_null(&ty) {
            checker.record_null_store(name);
        }
    }
    merged.map(|()| ty)
}

/// Type-checks a reference alias assignment (`$target =& <source>`).
///
/// The source may be a plain variable (`$b`), an object property (`$obj->prop`), or a
/// call to a by-reference-returning callee (`f()`, `$o->m()`). For a property source the
/// property is recorded for reference-property promotion so codegen routes every access
/// through its ref-cell (write-through). The target is rebound to the source value type
/// and marked as by-reference storage.
pub(super) fn check_ref_assign(
    checker: &mut Checker,
    target: &str,
    source: &Expr,
    span: Span,
    env: &mut TypeEnv,
) -> Result<(), CompileError> {
    checker.invalidate_local_flow_narrowing(target, env);
    if let ExprKind::Variable(source_name) = &source.kind {
        checker.invalidate_local_flow_narrowing(source_name, env);
        // Both names share the storage the condition operand bound, at the type it bound.
        if checker.operand_binding_is_current(source_name, env) {
            if let Some(binding) = checker.operand_bound_locals.remove(source_name) {
                env.insert(source_name.clone(), binding.bound);
            }
        }
    }
    if crate::names::append_update_alias_kind(target).is_some() {
        if let ExprKind::ArrayAccess { array, .. } = &source.kind {
            if let ExprKind::Variable(name) = &array.kind {
                if let Some(ty) = env.get(name).cloned() {
                    let widened = match ty {
                        PhpType::Array(_) => PhpType::Array(Box::new(PhpType::Mixed)),
                        PhpType::AssocArray { key, .. } => PhpType::AssocArray {
                            key, value: Box::new(PhpType::Mixed),
                        },
                        other => other,
                    };
                    env.insert(name.clone(), widened);
                }
            }
        }
    }
    let mut target_has_boxed_ref_provenance = match &source.kind {
        ExprKind::Variable(source_name) => {
            checker.boxed_ref_aliased_locals.contains(source_name)
        }
        _ => false,
    };
    // `=&` always replaces the target binding. Preserve provenance only when the new source is
    // itself the same managed Mixed cell, never from a prior binding of this name.
    checker.invalidate_boxed_ref_alias_binding(target);
    // Both sides of `$target =& <source>` share one cell from here on, so neither binding can
    // be killed or re-bound independently. Recorded before the per-shape checks so an aliasing
    // that fails a later validation is still treated as an alias.
    checker.ref_aliased_locals.insert(target.to_string());
    checker
        .non_builtin_ref_aliased_locals
        .insert(target.to_string());
    checker.ref_assign_aliased_locals.insert(target.to_string());
    checker.record_reference_alias_root(source);
    checker.record_ref_assign_alias_root(source);
    let result = match &source.kind {
        ExprKind::Variable(source_name) => {
            check_ref_assign_variable(checker, target, source_name, span, env)
        }
        ExprKind::PropertyAccess { object, property } => {
            let object_ty = checker.infer_type_with_assignment_effects(object, env)?;
            let target_ty = checker.infer_type(source, env)?;
            checker.record_operation_exception_flow(source, env);
            if let Some(class) =
                crate::types::checker::single_object_class_name(&object_ty)
            {
                // Native property handlers (SimpleXML's selection path) own undeclared names
                // through their runtime accessor, so only a plain dynamic property is refused.
                let native_reference = crate::types::builtin_classes::native_property_method(
                    &class,
                    property,
                    elephc_builtin_contract::ObjectProperty::ReferenceSelect,
                    &checker.classes,
                )
                .is_some();
                if !native_reference
                    && checker
                        .classes
                        .get(&class)
                        .is_some_and(|info| info.visible_property_index(property).is_none())
                {
                    return Err(CompileError::new(
                        source.span,
                        "Reference assignment to a dynamic property is not supported; declare the property on the class",
                    ));
                }
                checker
                    .reference_property_promotions
                    .insert((class, property.clone()));
            } else if matches!(object_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
                promote_unknown_receiver_reference_property(checker, property);
            }
            env.insert(target.to_string(), target_ty);
            checker.active_ref_params.insert(target.to_string());
            checker
                .property_ref_aliased_locals
                .insert(target.to_string());
            clear_callable_metadata(checker, target);
            Ok(())
        }
        ExprKind::StaticPropertyAccess { receiver, property } => {
            if let Some(key) = super::static_properties::static_reference_key(checker, receiver, property) {
                checker.static_reference_sources.insert(key, span);
            }
            let target_ty = checker.infer_type(source, env)?;
            target_has_boxed_ref_provenance = target_ty.codegen_repr() == PhpType::Mixed;
            env.insert(target.to_string(), target_ty);
            checker.active_ref_params.insert(target.to_string());
            clear_callable_metadata(checker, target);
            Ok(())
        }
        ExprKind::FunctionCall { args, .. }
        | ExprKind::MethodCall { args, .. }
        | ExprKind::StaticMethodCall { args, .. }
        | ExprKind::ClosureCall { args, .. }
        | ExprKind::ExprCall { args, .. } => {
            for arg in args {
                promote_ref_call_property_argument(checker, arg, env)?;
            }
            let target_ty = checker.infer_type_with_assignment_effects(source, env)?;
            env.insert(target.to_string(), target_ty);
            checker.active_ref_params.insert(target.to_string());
            clear_callable_metadata(checker, target);
            Ok(())
        }
        ExprKind::ArrayAccess { array, index } => {
            let array_ty = checker.infer_type_with_assignment_effects(array, env)?;
            target_has_boxed_ref_provenance = match array_ty.codegen_repr() {
                PhpType::AssocArray { .. } | PhpType::Mixed => true,
                PhpType::Array(element) => element.codegen_repr() == PhpType::Mixed,
                _ => false,
            };
            let index_ty = checker.infer_type_with_assignment_effects(index, env)?;
            let normalized_index_ty = normalized_array_key_type(index, index_ty);
            let valid_php_key = matches!(
                normalized_index_ty,
                PhpType::Int | PhpType::Str | PhpType::Mixed
            );
            let supported_key = match array_ty.codegen_repr() {
                PhpType::Object(ref name) if name.eq_ignore_ascii_case("WeakMap") => true,
                PhpType::Array(element) if element.codegen_repr() == PhpType::Mixed => {
                    valid_php_key
                }
                PhpType::Array(_) => normalized_index_ty == PhpType::Int,
                PhpType::AssocArray { .. } | PhpType::Mixed | PhpType::Union(_) => {
                    valid_php_key
                }
                _ => {
                    return Err(CompileError::new(
                        span,
                        "Reference assignment to an array element requires an array",
                    ));
                }
            };
            if !supported_key {
                return Err(CompileError::new(
                    span,
                    "Reference assignment to an array element requires an integer or string array key",
                ));
            }
            // The alias reads the element's PHP value type, not the container's promoted
            // storage: boxing an object element into a Mixed cell does not make the reference
            // itself Mixed, so resolve it before the container promotion below.
            let target_ty = checker.infer_type(source, env)?;
            // A reference element forces hash storage with boxed Mixed values. Mirror that
            // promotion in the flow-sensitive type environment so later array builtins see the
            // same layout the EIR writer installs instead of a stale packed-array type.
            //
            // A WeakMap/object receiver stores the reference in its own entry table; promoting
            // the root array (`$maps[0][$key]`) would turn the array<WeakMap> into a mixed hash
            // and lose the specialized reference path.
            let promotes_root_array = !matches!(array_ty.codegen_repr(), PhpType::Object(_));
            let mut promoted_root = false;
            let mut root = array;
            while let ExprKind::ArrayAccess { array, .. } = &root.kind {
                root = array;
            }
            if promotes_root_array {
                if let ExprKind::Variable(root_name) = &root.kind {
                    let storage = match env.get(root_name).map(PhpType::codegen_repr) {
                        Some(PhpType::Array(_)) => Some(PhpType::AssocArray {
                            key: Box::new(PhpType::Int),
                            value: Box::new(PhpType::Mixed),
                        }),
                        Some(PhpType::AssocArray { key, .. }) => Some(PhpType::AssocArray {
                            key,
                            value: Box::new(PhpType::Mixed),
                        }),
                        _ => None,
                    };
                    if let Some(storage) = storage {
                        env.insert(root_name.clone(), storage);
                        promoted_root = true;
                    }
                }
            }
            // The writer installs a boxed Mixed cell for the promoted element, so the alias
            // storage is boxed even when the element's PHP value type stays concrete.
            target_has_boxed_ref_provenance |= promoted_root;
            checker.record_operation_exception_flow(source, env);
            env.insert(target.to_string(), target_ty);
            checker.active_ref_params.insert(target.to_string());
            clear_callable_metadata(checker, target);
            Ok(())
        }
        _ => Err(CompileError::new(
            span,
            "Reference assignment source must be a variable, array/property element, or a by-reference call",
        )),
    };
    if let Err(error) = result {
        poison_unbound_local(env, target);
        return Err(error);
    }
    if crate::names::append_update_alias_kind(target).is_some() {
        // The parser's writable-cell lease is representation-neutral, not a value snapshot.
        env.insert(target.to_string(), PhpType::Mixed);
        target_has_boxed_ref_provenance = true;
    }
    if target_has_boxed_ref_provenance {
        checker.boxed_ref_aliased_locals.insert(target.to_string());
    }
    Ok(())
}

/// Gives `$property` a reference cell on every user class that declares it.
///
/// `$x = &$o->prop` with an unknown receiver class is resolved by runtime class, and the alias
/// is `mixed`. An untyped property accepts any value, so its storage is boxed to match; a typed
/// one keeps its own representation.
fn promote_unknown_receiver_reference_property(checker: &mut Checker, property: &str) {
    let owners: Vec<String> = checker
        .classes
        .iter()
        .filter(|(_, info)| {
            !info.is_internal
                && info.visible_property_index(property).is_some()
                && !info.readonly_properties.contains(property)
                && info.property_hooks.get(property).is_none_or(|hooks| !hooks.any())
        })
        .map(|(name, _)| name.clone())
        .collect();
    for owner in owners {
        checker
            .reference_property_storage_widenings
            .insert((owner.clone(), property.to_string()));
        checker
            .reference_property_promotions
            .insert((owner, property.to_string()));
    }
}

/// Promotes a property passed to a by-reference call so `=&` can later alias its storage.
///
/// `function &grab(&$x) { return $x; } $r = &grab($obj->prop);` must leave `$r` aliasing the
/// property itself, not the hidden temporary used to call `grab`. The property needs reference
/// storage before codegen; the direct-property RefAssign branch records the same promotion.
fn promote_ref_call_property_argument(
    checker: &mut Checker,
    arg: &Expr,
    env: &TypeEnv,
) -> Result<(), CompileError> {
    let mut place = arg;
    while let ExprKind::NamedArg { value, .. } | ExprKind::ErrorSuppress(value) = &place.kind {
        place = value;
    }
    let ExprKind::PropertyAccess { object, property } = &place.kind else {
        return Ok(());
    };
    let object_ty = checker.infer_type(object, env)?;
    if let Some(class) = crate::types::checker::single_object_class_name(&object_ty) {
        checker
            .reference_property_promotions
            .insert((class, property.clone()));
    } else {
        let owners: Vec<String> = checker
            .classes
            .iter()
            .filter(|(_, info)| info.properties.iter().any(|(name, _)| name == property))
            .map(|(name, _)| name.clone())
            .collect();
        for owner in owners {
            checker
                .reference_property_promotions
                .insert((owner, property.clone()));
        }
    }
    Ok(())
}

/// Returns whether `candidate` is exactly `existing` with one `null` alternative added.
///
/// The nullable-wrapper pattern (`T` cursor/parameter -> `T|null`) is safe because every
/// value the variable already holds is still accepted. Any other widening (`array` ->
/// `array|false`) changes the set of values the declared binding promised, so it stays a
/// reassignment error.
fn is_nullable_widening_of(existing: &PhpType, candidate: &PhpType) -> bool {
    let PhpType::Union(members) = candidate else {
        return false;
    };
    if members.iter().filter(|member| matches!(member, PhpType::Void)).count() != 1 {
        return false;
    }
    let without_null = members
        .iter()
        .filter(|member| !matches!(member, PhpType::Void))
        .cloned()
        .collect::<Vec<_>>();
    let existing_members = match existing {
        PhpType::Union(list) => list.clone(),
        other => vec![other.clone()],
    };
    without_null.len() == existing_members.len()
        && without_null.iter().all(|member| existing_members.contains(member))
        && existing_members.iter().all(|member| without_null.contains(member))
}

/// Rebinds a local by reference while preserving the source slot's type and alias metadata.
fn check_ref_assign_variable(
    checker: &mut Checker,
    target: &str,
    source: &str,
    span: Span,
    env: &mut TypeEnv,
) -> Result<(), CompileError> {
    let source_ty = env.get(source).cloned().ok_or_else(|| {
        CompileError::new(span, &format!("Undefined variable: ${}", source))
    })?;
    if target == source {
        return Ok(());
    }
    env.insert(target.to_string(), source_ty.clone());
    checker.active_ref_params.insert(target.to_string());
    if source_ty.is_callable_like() || is_callable_array_type(&source_ty) {
        copy_callable_metadata(checker, target, source);
    } else {
        clear_callable_metadata(checker, target);
    }
    copy_reflection_class_metadata(checker, target, source);
    Ok(())
}


/// Returns `true` if `value` is a closure that captures `name` both by value and by reference.
///
/// Used to detect self-referential assignments (`$x = fn() use($x) { ... }`) where the
/// variable being assigned is captured by the closure on both sides of the assignment.
/// When detected, the variable's type is temporarily promoted to `Callable` during inference.
fn closure_captures_name_by_ref(value: &Expr, name: &str) -> bool {
    matches!(
        &value.kind,
        ExprKind::Closure {
            captures,
            capture_refs,
            ..
        } if captures.iter().any(|capture| capture == name)
            && capture_refs.iter().any(|capture| capture == name)
    )
}

impl Checker {
    /// Type-checks a local variable assignment and returns the resulting type.
    ///
    /// Validates that the variable exists in `env` after assignment, returning its type.
    /// Used by the checker when processing assignment expressions to propagate the
    /// assigned type back to the caller.
    ///
    /// This is the EXPRESSION form of an assignment, so it passes `stmt_form: false`: an
    /// incompatible retype here keeps the hard error in both modes.
    pub(crate) fn check_local_assignment_expression(
        &mut self,
        name: &str,
        value: &Expr,
        span: Span,
        env: &mut TypeEnv,
    ) -> Result<PhpType, CompileError> {
        let result = check_assign_value_type(self, name, value, span, env, false);
        if result.is_ok() { self.definitely_bound_locals.insert(name.to_string()); }
        result
    }
}

/// Updates callability metadata when assigning a callable expression to a variable.
///
/// When `ty` is `Callable`, extracts and stores the callable signature, closure return
/// type, capture list, and first-class callable target on the checker. When `ty` is not
/// callable, clears any previously stored metadata for `name`.
///
/// This ensures that subsequent uses of the variable can resolve its callable signature
/// and closure metadata. Handles closures, variables, array access, and first-class callables.
pub(super) fn update_callable_assignment_metadata(
    checker: &mut Checker,
    name: &str,
    callable_source: &Expr,
    ty: &PhpType,
    env: &mut TypeEnv,
) -> Result<(), CompileError> {
    if let ExprKind::StringLiteral(callback) = &callable_source.kind {
        if let Some(function_name) = checker.canonical_function_name_folded(callback) {
            // Lowering tracks a statically known function-name string as a descriptor target.
            // Promote its variadic storage at the same point so a later dynamic
            // `call_user_func_array($name, $args)` can preserve unknown string keys in the tail.
            checker.promote_descriptor_variadic_container(&function_name)?;
        }
    }
    update_callable_array_assignment_metadata(checker, name, callable_source, env)?;

    if ty.is_callable_like() {
        if let Some(sig) = checker.resolve_expr_callable_sig(callable_source, env)? {
            checker
                .closure_return_types
                .insert(name.to_string(), sig.return_type.clone());
            checker.callable_sigs.insert(name.to_string(), sig);
            if let ExprKind::Closure {
                captures,
                capture_refs,
                ..
            } = &callable_source.kind
            {
                let capture_types = captures
                    .iter()
                    .map(|capture| {
                        (
                            capture.clone(),
                            env.get(capture).cloned().unwrap_or(PhpType::Mixed),
                            capture_refs.iter().any(|ref_capture| ref_capture == capture)
                                || checker.ref_aliased_locals.contains(capture),
                        )
                    })
                    .collect();
                checker
                    .callable_captures
                    .insert(name.to_string(), capture_types);
            } else if let ExprKind::Variable(src_name) = &callable_source.kind {
                if let Some(captures) = checker.callable_captures.get(src_name).cloned() {
                    checker.callable_captures.insert(name.to_string(), captures);
                } else {
                    checker.callable_captures.remove(name);
                }
            } else if let ExprKind::ArrayAccess { array, .. } = &callable_source.kind {
                if let ExprKind::Variable(src_name) = &array.kind {
                    if let Some(captures) = checker.callable_captures.get(src_name).cloned() {
                        checker.callable_captures.insert(name.to_string(), captures);
                    } else {
                        checker.callable_captures.remove(name);
                    }
                } else {
                    checker.callable_captures.remove(name);
                }
            } else {
                checker.callable_captures.remove(name);
            }
            if let ExprKind::FirstClassCallable(target) = &callable_source.kind {
                checker
                    .first_class_callable_targets
                    .insert(name.to_string(), target.clone());
            } else if let ExprKind::Variable(src_name) = &callable_source.kind {
                if let Some(target) = checker.first_class_callable_targets.get(src_name).cloned() {
                    checker
                        .first_class_callable_targets
                        .insert(name.to_string(), target);
                } else {
                    checker.first_class_callable_targets.remove(name);
                }
            } else if let ExprKind::ArrayAccess { array, .. } = &callable_source.kind {
                if let ExprKind::Variable(src_name) = &array.kind {
                    if let Some(target) =
                        checker.first_class_callable_targets.get(src_name).cloned()
                    {
                        checker
                            .first_class_callable_targets
                            .insert(name.to_string(), target);
                    } else {
                        checker.first_class_callable_targets.remove(name);
                    }
                } else {
                    checker.first_class_callable_targets.remove(name);
                }
            } else {
                checker.first_class_callable_targets.remove(name);
            }
        } else {
            checker.closure_return_types.remove(name);
            checker.callable_sigs.remove(name);
            checker.callable_captures.remove(name);
            checker.first_class_callable_targets.remove(name);
        }
    } else if is_callable_array_type(ty) {
        if let Some(sig) = checker.resolve_expr_callable_array_sig(callable_source, env)? {
            checker
                .closure_return_types
                .insert(name.to_string(), sig.return_type.clone());
            checker.callable_sigs.insert(name.to_string(), sig);
            if let ExprKind::Variable(src_name) = &callable_source.kind {
                if let Some(captures) = checker.callable_captures.get(src_name).cloned() {
                    checker.callable_captures.insert(name.to_string(), captures);
                } else {
                    checker.callable_captures.remove(name);
                }
                if let Some(target) = checker.callable_array_targets.get(src_name).cloned() {
                    checker
                        .callable_array_targets
                        .insert(name.to_string(), target);
                } else {
                    checker.callable_array_targets.remove(name);
                }
                if let Some(target) = checker.first_class_callable_targets.get(src_name).cloned() {
                    checker
                        .first_class_callable_targets
                        .insert(name.to_string(), target);
                } else {
                    checker.first_class_callable_targets.remove(name);
                }
            } else {
                checker.callable_captures.remove(name);
                checker.callable_array_targets.remove(name);
                checker.first_class_callable_targets.remove(name);
            }
        } else {
            clear_callable_metadata(checker, name);
        }
    } else {
        checker.closure_return_types.remove(name);
        checker.callable_sigs.remove(name);
        checker.callable_captures.remove(name);
        checker.first_class_callable_targets.remove(name);
    }
    Ok(())
}

/// Updates static `ReflectionClass` metadata for one assigned local.
fn update_reflection_class_assignment_metadata(
    checker: &mut Checker,
    name: &str,
    reflected_class: Option<String>,
) {
    if let Some(reflected_class) = reflected_class {
        checker
            .reflection_class_targets
            .insert(name.to_string(), reflected_class);
    } else {
        checker.reflection_class_targets.remove(name);
    }
}

/// Mirrors static `ReflectionClass` metadata across a reference alias assignment.
fn copy_reflection_class_metadata(checker: &mut Checker, target: &str, source: &str) {
    if let Some(reflected_class) = checker.reflection_class_targets.get(source).cloned() {
        checker
            .reflection_class_targets
            .insert(target.to_string(), reflected_class);
    } else {
        checker.reflection_class_targets.remove(target);
    }
}

/// Resolves the statically-known class reflected by a `new ReflectionClass(...)` expression.
fn reflection_class_assignment_target(
    checker: &Checker,
    source: &Expr,
    env: &TypeEnv,
) -> Option<String> {
    let ExprKind::NewObject { class_name, args } = &source.kind else {
        return None;
    };
    if php_symbol_key(class_name.as_str().trim_start_matches('\\')) != "reflectionclass" {
        return None;
    }
    let class_arg = reflection_class_constructor_arg(args)?;
    match &class_arg.kind {
        ExprKind::StringLiteral(class_name) => {
            resolve_class_name(checker, class_name).map(str::to_string)
        }
        ExprKind::ClassConstant { receiver } => {
            resolve_static_receiver_class(checker, receiver, class_arg.span).ok()
        }
        _ => match env
            .get(variable_name(class_arg).unwrap_or_default())
            .cloned()
            .unwrap_or_else(|| crate::types::checker::infer_expr_type_syntactic(class_arg))
            .codegen_repr()
        {
            PhpType::Object(class_name) if !class_name.is_empty() => Some(class_name),
            _ => None,
        },
    }
}

/// Returns the ReflectionClass constructor class argument after simple named-argument matching.
fn reflection_class_constructor_arg(args: &[Expr]) -> Option<&Expr> {
    if let Some(positional) = args.iter().find(|arg| !matches!(arg.kind, ExprKind::NamedArg { .. })) {
        return Some(positional);
    }
    args.iter().find_map(|arg| {
        let ExprKind::NamedArg { name, value } = &arg.kind else {
            return None;
        };
        match php_symbol_key(name).as_str() {
            "class" | "classname" | "class_name" | "objectorclass" | "object_or_class" => {
                Some(value.as_ref())
            }
            _ => None,
        }
    })
}

/// Returns true when a local assignment stores an array whose elements are callable descriptors.
fn is_callable_array_type(ty: &PhpType) -> bool {
    match ty {
        PhpType::Array(elem_ty) => elem_ty.as_ref() == &PhpType::Callable,
        PhpType::AssocArray { value, .. } => value.as_ref() == &PhpType::Callable,
        _ => false,
    }
}

/// Specializes generic array assignment types when callable-array metadata is known.
fn specialize_callable_array_assignment_type(
    checker: &mut Checker,
    callable_source: &Expr,
    ty: PhpType,
    env: &TypeEnv,
) -> Result<PhpType, CompileError> {
    if is_callable_array_type(&ty) {
        return Ok(ty);
    }
    if !matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. }) {
        return Ok(ty);
    }
    if checker
        .resolve_expr_callable_array_sig(callable_source, env)?
        .is_none()
    {
        return Ok(ty);
    }
    Ok(match ty {
        PhpType::AssocArray { key, .. } => PhpType::AssocArray {
            key,
            value: Box::new(PhpType::Callable),
        },
        _ => PhpType::Array(Box::new(PhpType::Callable)),
    })
}

/// Provides the Update callable array assignment metadata helper used by the locals module.
fn update_callable_array_assignment_metadata(
    checker: &mut Checker,
    name: &str,
    callable_source: &Expr,
    env: &TypeEnv,
) -> Result<(), CompileError> {
    let copied_target_version = match &callable_source.kind {
        ExprKind::Variable(source_name) => checker
            .callable_array_target_versions
            .get(source_name)
            .copied(),
        _ => None,
    };
    checker.mark_callable_array_target_write(name);
    if let Some(target) = resolve_callable_array_target(checker, callable_source, env)? {
        // Recording the target is the MATERIALIZATION of a callable descriptor: from here the
        // pair can be invoked with named arguments, and it can also leave this frame through a
        // `callable` parameter and be invoked where no target record survives. So the callee's
        // variadic collector moves onto the descriptor container now, not at the call, which is
        // the only point that is guaranteed to be reached.
        checker.promote_descriptor_variadic_container_for_callable_target(&target, env)?;
        checker
            .callable_array_targets
            .insert(name.to_string(), target);
    } else if let ExprKind::Variable(src_name) = &callable_source.kind {
        if let Some(target) = checker.callable_array_targets.get(src_name).cloned() {
            checker
                .callable_array_targets
                .insert(name.to_string(), target);
            if let Some(version) = copied_target_version {
                checker
                    .callable_array_target_versions
                    .insert(name.to_string(), version);
            }
        } else {
            checker.callable_array_targets.remove(name);
        }
    } else {
        checker.callable_array_targets.remove(name);
    }
    Ok(())
}

/// Resolves callable array target using the available compile-time metadata.
fn resolve_callable_array_target(
    checker: &Checker,
    expr: &Expr,
    env: &TypeEnv,
) -> Result<Option<CallableTarget>, CompileError> {
    let Some((receiver, method)) = callable_array_parts(expr) else {
        return Ok(None);
    };
    if let Some(receiver) = static_callable_receiver(checker, receiver, expr.span)? {
        return Ok(Some(CallableTarget::StaticMethod {
            receiver,
            method: method.to_string(),
        }));
    }
    let receiver_ty = env
        .get(variable_name(receiver).unwrap_or_default())
        .cloned()
        .unwrap_or_else(|| crate::types::checker::infer_expr_type_syntactic(receiver));
    if checker.invokable_class_for_type(&receiver_ty).is_some() {
        return Ok(Some(CallableTarget::Method {
            object: Box::new(receiver.clone()),
            method: method.to_string(),
        }));
    }
    Ok(None)
}

/// Provides the Callable array parts helper used by the locals module.
fn callable_array_parts(expr: &Expr) -> Option<(&Expr, &str)> {
    let elems = match &expr.kind {
        ExprKind::ArrayLiteral(elems) => elems,
        _ => return None,
    };
    if elems.len() != 2 {
        return None;
    }
    let ExprKind::StringLiteral(method) = &elems[1].kind else {
        return None;
    };
    Some((&elems[0], method.as_str()))
}

/// Provides the Variable name helper used by the locals module.
fn variable_name(expr: &Expr) -> Option<&str> {
    match &expr.kind {
        ExprKind::Variable(name) => Some(name),
        _ => None,
    }
}

/// Provides the Static callable receiver helper used by the locals module.
fn static_callable_receiver(
    checker: &Checker,
    receiver: &Expr,
    span: Span,
) -> Result<Option<StaticReceiver>, CompileError> {
    let class_name = match &receiver.kind {
        ExprKind::StringLiteral(class_name) => resolve_class_name(checker, class_name)
            .map(str::to_string),
        ExprKind::ClassConstant { receiver } => {
            Some(resolve_static_receiver_class(checker, receiver, span)?)
        }
        _ => None,
    };
    Ok(class_name.map(|class_name| StaticReceiver::Named(Name::from(class_name))))
}

/// Resolves static receiver class using the available compile-time metadata.
fn resolve_static_receiver_class(
    checker: &Checker,
    receiver: &StaticReceiver,
    span: Span,
) -> Result<String, CompileError> {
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
        StaticReceiver::Dynamic(_) => Err(CompileError::new(
            span,
            "Dynamic class access is not supported for a static property",
        )),
        StaticReceiver::Named(name) => resolve_class_name(checker, name.as_str())
            .map(str::to_string)
            .ok_or_else(|| CompileError::new(span, &format!("Undefined class: {}", name))),
        StaticReceiver::Self_ | StaticReceiver::Static => checker
            .current_class
            .clone()
            .ok_or_else(|| CompileError::new(span, "Cannot use self::class outside a class context")),
        StaticReceiver::Parent => {
            let current_class = checker.current_class.as_ref().ok_or_else(|| {
                CompileError::new(span, "Cannot use parent::class outside a class context")
            })?;
            checker
                .classes
                .get(current_class)
                .and_then(|class_info| class_info.parent.clone())
                .ok_or_else(|| {
                    CompileError::new(
                        span,
                        &format!("Class '{}' has no parent class", current_class),
                    )
                })
        }
    }
}

/// Resolves class name using the available compile-time metadata.
fn resolve_class_name<'a>(checker: &'a Checker, class_name: &str) -> Option<&'a str> {
    let class_key = php_symbol_key(class_name.trim_start_matches('\\'));
    checker
        .classes
        .keys()
        .find(|existing| php_symbol_key(existing) == class_key)
        .map(String::as_str)
}

/// Keeps `--strict-locals` reporting a store that a scalar local refused before it held `null`.
///
/// A `null` store retypes the local to `null` or `mixed`, which accept any later value. The
/// permissive default boxes such a local, but the strict mode still measures the store against
/// the scalar the local was created with. A local bound to anything else since then is forgotten.
///
/// Inside a flow guard the environment holds the guard's view or a value stored in its region, so
/// the binding is judged by the type it had before the guard. A store that such a view accepts was
/// never refused, and stays accepted.
fn reject_strict_store_over_nulled_scalar(
    checker: &mut Checker,
    name: &str,
    ty: &PhpType,
    span: Span,
    env: &TypeEnv,
) -> Result<(), CompileError> {
    if !checker.strict_locals {
        return Ok(());
    }
    let key = (checker.current_loop_storage_scope.clone(), name.to_string());
    let current = env.get(name);
    let narrowing = checker.narrowed_local_origins.get(name);
    let binding = narrowing.map(|entry| &entry.origin).or(current);
    if !matches!(binding, Some(PhpType::Void | PhpType::Mixed)) {
        checker.nulled_scalar_locals.remove(&key);
        return Ok(());
    }
    let is_null_guard = current == Some(&PhpType::Void)
        && narrowing.is_some_and(|entry| entry.view.as_ref() == current);
    let view_accepts = is_null_guard
        || current.is_some_and(|view| !matches!(view, PhpType::Void | PhpType::Mixed)
            && checker.merged_assignment_type(view, ty).is_some());
    if view_accepts {
        return Ok(());
    }
    match checker.nulled_scalar_locals.get(&key) {
        Some(scalar) if checker.merged_assignment_type(scalar, ty).is_none()
            && !is_nullable_widening_of(scalar, ty) =>
        {
            Err(CompileError::new(
                span,
                &format!("Type error: cannot reassign ${name} from {scalar} to {ty}"),
            ))
        }
        _ => Ok(()),
    }
}

/// Merges the assigned type into the type environment for the given variable.
///
/// If `name` already exists in `env`, attempts to merge the new type with the existing
/// type using `checker.merged_assignment_type()`. If merging is not possible, returns
/// a type incompatibility error. If `name` does not exist, inserts the type directly.
///
/// The merge operation supports widening (e.g., `Int | Float` from separate assignments)
/// and preserves type specificity where possible.
///
/// When the two types cannot merge, the assignment either RE-BINDS `name` to a fresh
/// binding of the new type (permissive default) or stays a hard error (`--strict-locals`,
/// and every shape a re-bind would be unsound for). Re-binding is what PHP does — the old
/// value is simply dropped — and it is only safe where the store definitely runs and no
/// reference can still reach the old cell, which is exactly
/// [`Checker::local_binding_is_killable`].
///
/// A COMPATIBLE merge between two different numeric types may re-bind as well, silently and
/// for storage alone: see [`splits_numeric_binding`]. `value` is the assigned expression,
/// which that decision inspects.
fn merge_local_assignment_type(
    checker: &mut Checker,
    name: &str,
    ty: &PhpType,
    value: &Expr,
    span: Span,
    env: &mut TypeEnv,
    stmt_form: bool,
) -> Result<(), CompileError> {
    // This visit RE-DECIDES the site, so any decision a superseded walk recorded for it is
    // dropped first. The checker walks a body more than once (top level twice, method bodies
    // to stability, a function body once per call-site re-specialization) and only the LAST
    // walk's decisions may reach EIR lowering — a retype recorded against a type the final
    // walk no longer infers would otherwise make lowering re-bind a compatible assignment.
    // Mirrors the `unset` kill sites in `inference::expr::effects`, and the per-scope clear
    // `loop_storage_types` does before each re-walk.
    //
    // Qualified by NAME, because a `Span` has no file identity: the same (line, column) in an
    // included file is an EQUAL span, and this visit must not drop the decision recorded for
    // that unrelated assignment — a `$x = …` in the main file would otherwise silently disarm
    // the retype of a `$w = …` at the same position in a library. Exactly ONE name leaves the
    // span's set of re-bound locals; the key itself goes only once the set is empty.
    checker.numeric_region_retypes.remove(&(span, name.to_owned()));
    if checker.regex_output_rebind_sites.remove(&(span, name.to_owned())) {
        if let Some(boxed) = checker.mixed_storage_store_sites.get_mut(&span) {
            boxed.remove(name);
            if boxed.is_empty() {
                checker.mixed_storage_store_sites.remove(&span);
            }
        }
    }
    if checker
        .local_retype_sites
        .get(&span)
        .is_some_and(|retyped| retyped.contains(name))
    {
        if let Some(retyped) = checker.local_retype_sites.get_mut(&span) {
            retyped.remove(name);
            if retyped.is_empty() {
                checker.local_retype_sites.remove(&span);
            }
        }
        // The WARNING is part of the decision and goes with it. A superseded walk's warning used
        // to survive its own retraction, which made the diagnostic depend on the order of a
        // function's call sites — see `Checker::binding_decision_warnings`.
        checker
            .binding_decision_warnings
            .remove(&(span, name.to_string()));
    }
    // The syntactic pre-scan's mark is AUTHORITATIVE, on every assignment path and not just at the
    // first store: the name's frame slot is boxed `Mixed` for the whole body (see
    // `checker::mixed_storage_scan`), so `Mixed` is the only type the environment may hold for it.
    //
    // Consulting the mark on the fresh-insert branch alone left the invariant falsifiable by
    // FLOW NARROWING. `control_flow` inserts a guard's narrowed type into the shared environment
    // for the guarded body, so `if (…) { $a = 1; } else { $a = "s"; } if (is_int($a)) { $a = "z"; }`
    // reached this function with `$a` bound `int` — an existing binding, so the mark was never
    // looked at — and the merge failed with the hard `cannot reassign $a from int to string` in
    // BOTH modes. Re-asserting `Mixed` here is what makes the boxed slot and the checker's view
    // agree again; the guard's narrowing is restored by `control_flow` after the branch either way.
    //
    // Everything above still runs (the retype-site re-decision, and the callable/reflection
    // metadata updates `check_assign` performed before calling in), so only the type merge is
    // short-circuited.
    // All stores of a region-split name must remain numeric. A later nonnumeric store
    // retracts earlier region decisions as well, before any lowering can consume them.
    let numeric_region_value = super::super::super::numeric_regions::numeric_assignment(
        checker, value, ty, env);
    if !numeric_region_value {
        let mut pending = vec![name.to_owned()];
        let mut rejected = std::collections::HashSet::new();
        while let Some(name) = pending.pop() {
            if !rejected.insert(name.clone()) { continue; }
            pending.extend(checker.numeric_region_dependents.get(&name).into_iter().flatten().cloned());
            for (site, names) in &mut checker.numeric_region_sites {
                if names.remove(&name) && checker.numeric_region_retypes.remove(&(*site, name.clone())) {
                    if let Some(names) = checker.local_retype_sites.get_mut(site) { names.remove(&name); }
                }
            }
        }
        checker.local_retype_sites.retain(|_, names| !names.is_empty());
        checker.numeric_region_sites.retain(|_, names| !names.is_empty());
    }
    if checker.mixed_storage_locals.contains(name)
        || checker.boxed_ref_aliased_locals.contains(name)
    {
        // A marked name still needs its binding depth on its FIRST store, for the same reason the
        // fresh-insert branch below records one: it is the name's single authority on whether a
        // later decision is judged against a binding this body definitely created.
        checker
            .local_binding_depth
            .entry(name.to_string())
            .or_insert(checker.local_conditional_depth);
        env.insert(name.to_string(), PhpType::Mixed);
        return Ok(());
    }
    reject_strict_store_over_nulled_scalar(checker, name, ty, span, env)?;
    if let Some(existing) = env.get(name) {
        // A null store into an object-typed local widens it to the nullable union instead of
        // being absorbed. `merged_assignment_type` keeps `existing` for a `Void` store, which
        // hid the null from every downstream flow join: a property read after the branch was
        // typed against plain `C`, no nullable-read site was recorded, and DCE tail-sank the
        // read into the null arm (EIR abort `prop_get for receiver PHP type Void`, the #2699
        // mirror `$c = new C(); if ($b) { $c = null; } var_dump($c->n);`). The widened union is
        // exactly the `is_nullable_widening_of` pattern (`T` -> `T|null`), and the original
        // #2699 shape (`$c = null;` then an object store) never reaches this arm.
        //
        // A scalar local cannot absorb the null either: `$x = 0; $x = null;` stayed `int`, and
        // every copy, argument, capture and return of `$x` read the null as a scalar. A `null`
        // stored by a statement that always runs makes the local `null`, exactly as if it had
        // started there. Any other nullable store (in a branch, or `$x = $c ? 1 : null;`) makes
        // it `mixed`, like two different scalars do. Storage that something outside this flow
        // shares keeps its own contract.
        let scalar_gains_null = (*ty == PhpType::Void || Checker::union_contains_void(ty))
            && matches!(existing,
                PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool | PhpType::False)
            && checker.merged_assignment_type(existing, ty).as_ref() == Some(existing)
            && checker.local_flow_read_is_stable(name)
            && !checker.typed_local_names.contains_key(name);
        let merged_ty = if scalar_gains_null {
            if checker.strict_locals {
                checker.nulled_scalar_locals.insert(
                    (checker.current_loop_storage_scope.clone(), name.to_string()), existing.clone());
            }
            let always_null = *ty == PhpType::Void && stmt_form && checker.local_binding_is_killable(name);
            Some(if always_null { PhpType::Void } else { PhpType::Mixed })
        } else if *ty == PhpType::Void && matches!(existing, PhpType::Object(_)) {
            Some(checker.normalize_union_type(vec![existing.clone(), PhpType::Void]))
        } else {
            checker.merged_assignment_type(existing, ty).or_else(|| {
            // An inferred boolean flag can widen into a scalar union that already contains
            // every bool value. Its ordinary local slot can become boxed; declared or
            // externally shared boolean storage must retain its existing contract.
            let containing_scalar_union = matches!(ty, PhpType::Union(members)
                if members.contains(&PhpType::Bool) && members.iter().all(|member|
                    matches!(member, PhpType::Bool | PhpType::False | PhpType::Int | PhpType::Float | PhpType::Str)));
            (matches!(existing, PhpType::Bool | PhpType::False) && containing_scalar_union
                && checker.local_flow_read_is_stable(name)
                && !checker.local_parameter_names.contains(name)
                && !checker.typed_local_names.contains_key(name)).then(|| ty.clone())
        }).or_else(|| {
            checker.guarded_union_types.get(name)
                .filter(|storage| checker.narrowed_local_origins.get(name)
                    .is_none_or(|origin| origin.origin == storage.ty))
                .filter(|original| checker.merged_assignment_type(&original.ty, existing).as_ref() == Some(&original.ty))
                .and_then(|original| checker.merged_assignment_type(&original.ty, ty))
            })
        };
        if merged_ty.is_none() {
            // A typed regex capture took the place of an `array<mixed>` output, which accepted
            // any array and any `mixed` read of its own cells. Rebinding such a local falls back
            // to that contract instead of failing against the narrower capture type.
            //
            // Another array stored by a STATEMENT of the list the capture ran in keeps
            // `array<mixed>` here and its own type in lowering: nothing branches between the
            // two stores, so every later read sees the new array. Any other store makes the
            // local `mixed` and is recorded as a boxed store site, because the path that skips
            // it still holds the capture. That includes an expression-form store, which can sit
            // in a condition of that same list and not run at all (`while ($i < $n && ($m =
            // [7]))`). The name stays a regex output: a sibling `if` arm is checked against the
            // capture.
            let captured_in = checker.regex_output_locals.get(name).copied()
                .filter(|_| crate::builtins::is_preg_capture_matrix(existing));
            if let Some(captured_in) = captured_in {
                let legacy = PhpType::Array(Box::new(PhpType::Mixed));
                let straight_line = stmt_form && captured_in == checker.current_statement_block;
                let rebound = straight_line
                    .then(|| checker.merged_assignment_type(&legacy, ty))
                    .flatten()
                    .unwrap_or(PhpType::Mixed);
                let boxed_store = rebound == PhpType::Mixed;
                if !boxed_store || span.identifies_a_node() {
                    if boxed_store {
                        record_regex_output_rebind(checker, name, span);
                    }
                    env.insert(name.to_string(), rebound);
                    return Ok(());
                }
            }
            // `existing` may be a FLOW FACT rather than the binding: inside a guarded region the
            // environment holds the guard's view, and `$g = glob(…); if ($g === false) { $g =
            // []; }` reached here with `false` on the left and `array<never>` on the right. That
            // store is not a retype at all — the binding is `array<string>|false` and an empty
            // array is one of the things it holds — so the failed merge is re-measured against
            // the type the binding had before the guard narrowed it (issue #509).
            //
            // Only while the environment still holds the GUARD'S OWN view, which is what makes
            // this a fact about the narrowing rather than about the binding. A region that has
            // already stored something of its own put that entry there itself, and the shapes the
            // branch-divergent `Mixed`-storage marking exists for are exactly those —
            // `$a = 1; if (is_string($a)) { $a = "x"; $a = 2; }` must keep reaching
            // `mixed_storage_scan` and its `--strict-locals` error, not be waved through here on
            // the strength of `$a`'s original `int`.
            //
            // The ENVIRONMENT takes the assigned type, not the origin: the store is the newest
            // fact about the value and the rest of the guarded region should read it as such
            // (`if (is_int($x)) { $x = "s"; strlen($x); }`). The enclosing construct restores the
            // pre-guard view when the region ends, as it always did.
            //
            // Nothing is recorded in `local_retype_sites`: no slot is abandoned, because the one
            // the binding already owns is wide enough. That is also why this arm does not need
            // `local_binding_is_killable` — the depth-0 requirement exists to make abandoning a
            // slot safe, and there is no abandonment here.
            if let Some(narrowing) = checker.narrowed_local_origins.get(name) {
                if narrowing.view.as_ref() == Some(existing)
                    && checker
                        .merged_assignment_type(&narrowing.origin, ty)
                        .is_some()
                {
                    env.insert(name.to_string(), ty.clone());
                    return Ok(());
                }
            }
            // A DECLARED local's contract is its declaration, not whatever a guard narrowed it
            // to. `?Node $c = $head; while ($c !== null) { $c = $c->next; }` arrives here with
            // `$c` bound `Node` — the guard's narrowing, inserted into the shared environment
            // for the loop body — and the merge rejects the `?Node` the declaration always
            // allowed. That rejected the cursor idiom every linked structure is written with.
            //
            // Same shape as the `mixed_storage_locals` re-assertion above, and for the same
            // reason: flow narrowing falsified an invariant the declaration owns. Consulted only
            // once the merge has FAILED, so no program that compiles today changes type here —
            // this branch can only accept what was previously an error.
            if let Some(declared) = checker.typed_local_names.get(name).cloned() {
                if checker.type_accepts(&declared, ty) {
                    env.insert(name.to_string(), ty.clone());
                    return Ok(());
                }
            }
            // A tagged by-reference local has no widening path: its frame slot is the callee's
            // `?int` cell, so a store of another storage class re-binds the name to a fresh slot
            // exactly like the ordinary retype below. The name is frame-private, so no other
            // name reaches the old cell.
            if !checker.strict_locals
                && stmt_form
                && (checker.local_binding_is_killable(name)
                    || checker.tagged_reference_local_is_rebindable(name))
            {
                // Parser-generated incdec captures are internal places, not user locals. A
                // native XML property read captures the proxy object while the operator's
                // numeric region pre-types the temporary, so reporting the storage widening
                // would warn about a compiler temporary on valid `$xml->node++` code. The
                // retype below still runs; only the user-visible diagnostic is withheld.
                if !name.contains("__elephc_element_incdec_") {
                    let message = format!(
                        "${} changes type from {} to {}; the previous value is discarded (compile with --strict-locals to make this an error)",
                        name, existing, ty
                    );
                    // Filed against the DECISION's key, not pushed straight into `warnings`, so a
                    // later walk that re-decides this site and drops the retype drops the warning
                    // too. A span that names no node files no decision either, so its warning has
                    // nothing that could retract it and goes out directly, as before.
                    if span.identifies_a_node() {
                        checker.binding_decision_warnings.insert(
                            (span, name.to_string()),
                            CompileWarning::new(span, &message),
                        );
                    } else {
                        checker.warnings.push(CompileWarning::new(span, &message));
                    }
                }
                // The span EIR lowering consults to abandon the old frame slot instead of
                // storing the new value through it.
                //
                // A `Span::dummy()` is NOT such a span: it names no node
                // (`Span::identifies_a_node`), it is what every compiler-generated AST node
                // carries, and lowering consults this set at EVERY `StmtKind::Assign`. One
                // prelude assignment recorded under it would therefore re-bind the local at
                // every OTHER dummy-span assignment in the program — synthetic class bodies
                // and the PDO/mysqli/curl preludes are made of those. The re-bind still
                // happens in the type ENVIRONMENT (that is what keeps such a body compiling
                // at all); withholding only the span leaves the assignment on the storage
                // widening path it used before retypes were lowered.
                //
                // Inserted into the span's SET of re-bound names rather than over it: two
                // DIFFERENT locals re-bound at one (line, column) in two files are two decisions,
                // and one used to evict the other.
                if span.identifies_a_node() {
                    checker
                        .local_retype_sites
                        .entry(span)
                        .or_default()
                        .insert(name.to_string());
                }
                // The fresh binding is created here, at depth 0 — pin that explicitly so a
                // later kill or retype of the same name is judged against THIS binding.
                checker.local_binding_depth.insert(name.to_string(), 0);
                checker.guarded_union_types.remove(name);
                // Unlike the `unset` kill, the per-name callable/reflection tables are NOT
                // cleared here. The old binding's metadata is already gone: `check_assign`
                // ran `update_callable_assignment_metadata`,
                // `update_callable_array_assignment_metadata` and
                // `update_reflection_class_assignment_metadata` for THIS assignment before
                // calling in, and between them they set-or-remove every entry
                // `Checker::clear_local_binding_metadata` touches (`foreach_key_locals` is
                // dropped at the top of `check_assign`). Clearing again would discard the
                // NEW binding's metadata instead: `$f = 1; $f = function (int $a) {…};
                // $f("s")` would lose the signature that reports the bad argument.
                env.insert(name.to_string(), ty.clone());
                return Ok(());
            }
            // Adding `null` is the common cursor/optional-wrapper pattern and keeps every value
            // the variable could already hold. Broader widenings remain reassignment errors.
            if is_nullable_widening_of(existing, ty) {
                env.insert(name.to_string(), ty.clone());
                return Ok(());
            }
            // The operand that bound the name may not have run, and no declaration or earlier
            // statement fixed its type: `if ($a && $t = f()) { $t = (int) $t; }`. An alias or a
            // by-reference capture still addresses the storage at the old type.
            if checker.operand_binding_is_current(name, env)
                && checker.local_binding_is_unaliased(name)
            {
                begin_binding_after_operand(checker, name, ty, env);
                return Ok(());
            }
            // A local holding one array layout takes a value of the declared type `array`, whose
            // layout is only known at run time: the local becomes such an array itself.
            if ty.is_php_array()
                && matches!(existing, PhpType::Array(_) | PhpType::AssocArray { .. })
                && checker.type_contains_values(ty, existing)
                && checker.local_flow_read_is_stable(name)
                && !checker.local_parameter_names.contains(name)
                && !checker.typed_local_names.contains_key(name)
            {
                env.insert(name.to_string(), ty.clone());
                return Ok(());
            }
            return Err(CompileError::new(
                span,
                &format!(
                    "Type error: cannot reassign ${} from {} to {}",
                    name, existing, ty
                ),
            ));
        }
        if let Some(merged_ty) = merged_ty {
            if checker.operand_binding_is_current(name, env) && checker.local_binding_is_unaliased(name) {
                begin_binding_after_operand(checker, name, ty, env);
                return Ok(());
            }
            if let Some(storage) = checker.operand_storage_refusing(name, ty, env) {
                return Err(CompileError::new(
                    span,
                    &format!("Type error: cannot reassign ${name} from {storage} to {ty}"),
                ));
            }
            // A shared binding published as `mixed` keeps its record, so that later stores are
            // checked against the storage too.
            if *existing != PhpType::Mixed {
                checker.operand_bound_locals.remove(name);
            }
            // A storage-only re-bind (see `splits_numeric_binding`), at the eligibility the
            // retype above uses. Nothing typing-visible changes: the environment still takes the
            // merged type and no warning is filed, so the decision is only which frame slot the
            // store writes. `--strict-locals` does not veto it for the same reason. A parameter
            // keeps its one slot: backtrace frames read its current argument value by name from
            // the first slot of that name (`debug_backtrace()[0]["args"]`).
            let independent_split = splits_numeric_binding(existing, ty, value)
                && checker.local_binding_is_killable(name);
            let region_split = checker.numeric_region_sites.get(&span).is_some_and(|names| names.contains(name))
                && (matches!(existing, PhpType::Int | PhpType::Float | PhpType::Mixed) || existing.is_int_float_union())
                && numeric_region_value;
            if stmt_form
                && span.identifies_a_node()
                && (independent_split || region_split)
                && !checker.local_parameter_names.contains(name)
                && !checker.top_level_binding_is_program_global(name)
            {
                checker
                    .local_retype_sites
                    .entry(span)
                    .or_default()
                    .insert(name.to_string());
                if !independent_split {
                    checker.numeric_region_retypes.insert((span, name.to_owned()));
                }
            }
            // A `?int &$v` call pinned this local's slot to the parameter's inline tagged cell, and
            // that cell only holds an int or null. Any merged storage the cell cannot carry — the
            // `int|float` an increment may produce, a string, a container — re-binds the name to a
            // fresh slot at a retype site instead of widening the pinned one, which the callee
            // already wrote through with a 16-byte store.
            let tagged_storage_change = checker.tagged_reference_locals.contains(name)
                && stmt_form
                && span.identifies_a_node()
                && {
                    let current_storage = checker
                        .guarded_local_storage_type(&Expr::var(name), env)
                        .unwrap_or(existing)
                        .codegen_repr();
                    current_storage == PhpType::TaggedScalar
                        && !matches!(
                            merged_ty.codegen_repr(),
                            PhpType::TaggedScalar
                                | PhpType::Int
                                | PhpType::Bool
                                | PhpType::Void
                                | PhpType::Never
                        )
                }
                && checker.tagged_reference_local_is_rebindable(name);
            if tagged_storage_change {
                checker
                    .local_retype_sites
                    .entry(span)
                    .or_default()
                    .insert(name.to_string());
            }
            // A regex output that an ordinary merge widens to `mixed` (`$m = $v;` after a
            // flag-form capture) diverges from the path that skips the store the same way as
            // the fallback above, and is recorded like it.
            //
            // So does an EXPRESSION-form store of a different array (`while ($i < $n && ($m =
            // [7]))` on a loop's second walk, where the capture already joined to
            // `array<mixed>`): lowering stores an expression's value at the value's own type,
            // without the conversion to the local's storage a statement gets, so the path that
            // skips it would read the capture through the stored array's layout. Such a store
            // binds `mixed` as well.
            let regex_output = checker.regex_output_locals.contains_key(name) && span.identifies_a_node();
            let unconverted_expression_store = regex_output && !stmt_form && merged_ty != *ty
                && matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. });
            let merged_ty = if unconverted_expression_store { PhpType::Mixed } else { merged_ty };
            if regex_output && merged_ty == PhpType::Mixed && *existing != PhpType::Mixed {
                record_regex_output_rebind(checker, name, span);
            }
            if &merged_ty != existing {
                env.insert(name.to_string(), merged_ty);
            }
        }
    } else {
        // A fresh binding: remember the conditional depth it was created at, so a later
        // depth-0 `unset`/retype knows whether the store that created it definitely ran.
        checker.regex_output_locals.remove(name);
        checker.operand_bound_locals.remove(name);
        checker
            .local_binding_depth
            .insert(name.to_string(), checker.local_conditional_depth);
        // A MARKED name never reaches here: the authoritative check at the top of this function
        // binds it `Mixed` and returns, on this store and on every later one alike.
        env.insert(name.to_string(), ty.clone());
    }
    Ok(())
}

/// Starts a local's first ordinary binding over what only a boolean operand had bound.
///
/// The store that follows `if ($a && $t = f()) { ... }` is the first one that surely runs, so the
/// local takes its type and its conditional depth, as it does when nothing bound it before.
fn begin_binding_after_operand(checker: &mut Checker, name: &str, ty: &PhpType, env: &mut TypeEnv) {
    checker.operand_bound_locals.remove(name);
    checker.local_binding_depth.insert(name.to_string(), checker.local_conditional_depth);
    env.insert(name.to_string(), ty.clone());
}

/// Files `span` as a boxed store site of the regex output `name`.
///
/// See [`Checker::regex_output_rebind_sites`]. The site also enters `mixed_storage_store_sites`,
/// the map lowering and the AST optimizer read.
fn record_regex_output_rebind(checker: &mut Checker, name: &str, span: Span) {
    checker.regex_output_rebind_sites.insert((span, name.to_string()));
    checker.mixed_storage_store_sites.entry(span).or_default().insert(name.to_string());
}

/// Returns whether a type-compatible reassignment should still start a FRESH binding, so two
/// numeric bindings of one name get two frame slots instead of sharing one.
///
/// A slot is typed by everything ever stored into it. `for ($i = $n - 1; …; $i--)` stores a
/// checked `int - int`, which is `mixed` until proven, so it used to widen the one slot an
/// earlier `for ($i = 0; $i < $n; $i++)` also used, and the earlier loop, whose own updates are
/// provably integer, ran boxed too. With a binding per assignment each loop keeps the storage
/// its own stores need. PHP cannot observe the difference: the assignment drops the old value
/// either way.
///
/// Only numeric bindings qualify (`int`, `float`, the `int|float` an increment leaves behind,
/// and `mixed`), and only when the assigned type differs from the binding's (two `mixed`
/// bindings would share a representation anyway). The re-bind releases the old occupant
/// BEFORE the store retains the new value, so the value must not be able to borrow the old
/// cell: it is either a raw `int`/`float` or a fresh arithmetic result. `$i = $c ? $i : 0`
/// keeps the shared slot.
fn splits_numeric_binding(existing: &PhpType, incoming: &PhpType, value: &Expr) -> bool {
    let raw_scalar = |ty: &PhpType| matches!(ty, PhpType::Int | PhpType::Float);
    let numeric = |ty: &PhpType| raw_scalar(ty) || ty.is_int_float_union() || *ty == PhpType::Mixed;
    existing != incoming
        && numeric(existing)
        && numeric(incoming)
        && (raw_scalar(incoming) || is_fresh_arithmetic_result(value))
}

/// Returns whether an expression evaluates to a freshly computed arithmetic result.
///
/// The arithmetic operators always produce a new value (an integer, a float, a boxed numeric
/// result or an operator-overloaded object), never a view of one of their operands.
fn is_fresh_arithmetic_result(value: &Expr) -> bool {
    matches!(
        &value.kind,
        ExprKind::BinaryOp {
            op: BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod | BinOp::Pow,
            ..
        }
    )
}

/// Type-checks a typed local variable declaration with a type hint (`Type $name = value`).
///
/// Resolves the declared type from `type_expr`, infers the value's type, validates
/// that the value is assignable to the declared type, and inserts the declared type
/// (not the inferred type) into the environment.
///
/// Unlike `check_assign`, this uses the declared type as the final type rather than
/// inferring from the value, enforcing the programmer's type hint.
pub(super) fn check_typed_assign(
    checker: &mut Checker,
    type_expr: &TypeExpr,
    name: &str,
    value: &Expr,
    span: Span,
    env: &mut TypeEnv,
) -> Result<(), CompileError> {
    let declared_ty = checker.resolve_declared_local_type_hint(
        type_expr,
        span,
        &format!("Typed local ${}", name),
    )?;
    let value_ty = match checker.infer_type_with_assignment_effects(value, env) {
        Ok(value_ty) => value_ty,
        Err(error) => {
            // Error recovery: the initializer failed to type. Bind `$name` before
            // propagating the real RHS error so later uses do not cascade into
            // misleading `Undefined variable: $name` diagnostics. Poison it as
            // `Mixed` (unknown) rather than the declared type: a poisoned target
            // must not spawn new follow-on type errors downstream (e.g. a declared
            // `int` would make a later `count($name)` a spurious second error).
            // Only bind when unbound so a valid earlier binding is preserved.
            poison_unbound_local(env, name);
            return Err(error);
        }
    };
    // A runtime-named constructor has no statically known class, so inference keeps its result
    // as Mixed. The expression still either produces an object or throws before assignment, which
    // is sufficient for the non-nominal `object` contract. Do not extend this exception to an
    // arbitrary Mixed value or to a named class, because neither has a runtime nominal guard here.
    let dynamic_new_satisfies_object =
        matches!(&declared_ty, PhpType::Object(class) if class.is_empty())
            && matches!(value.kind, ExprKind::NewDynamic { .. });
    // A declared scalar binds its initializer like a parameter of that type.
    if crate::types::checker::typed_scalar_locals::binds_like_scalar_param(&declared_ty) {
        if let Err(error) = checker.bind_declared_scalar_local(
            name, &declared_ty, &value_ty, value, span, true,
        ) {
            poison_unbound_local(env, name);
            return Err(error);
        }
    } else if !checker.type_accepts(&declared_ty, &value_ty) && !dynamic_new_satisfies_object {
        // The initializer typed successfully but violates the declared type. Poison
        // `$name` as `Mixed` for recovery so later uses do not cascade, then report
        // the initialization mismatch as the one real diagnostic.
        poison_unbound_local(env, name);
        return Err(CompileError::new(
            span,
            &format!(
                "Type error: cannot initialize ${} as {} with {}",
                name, declared_ty, value_ty
            ),
        ));
    }
    // A declared type is a programmer contract: the local is never kill/retype eligible, in
    // either mode. The binding depth is still recorded so the name has one authority.
    checker.record_typed_int_local_store(Some(&declared_ty), value);
    checker
        .typed_local_names
        .insert(name.to_string(), declared_ty.clone());
    checker
        .local_binding_depth
        .entry(name.to_string())
        .or_insert(checker.local_conditional_depth);
    env.insert(name.to_string(), declared_ty);
    let reflected_class = reflection_class_assignment_target(checker, value, env);
    update_reflection_class_assignment_metadata(checker, name, reflected_class);
    Ok(())
}

/// Type-checks a constant declaration and records it in the checker's constant table.
///
/// Infers the type of the constant value expression and inserts it into
/// `checker.constants` under `name`. Unlike variable assignments, constants are
/// stored on the checker itself and not in the local type environment.
pub(super) fn check_const_decl(
    checker: &mut Checker,
    name: &str,
    value: &Expr,
    env: &mut TypeEnv,
) -> Result<(), CompileError> {
    let ty = checker.infer_type_with_assignment_effects(value, env)?;
    checker.constants.entry(name.to_string()).or_insert(ty);
    Ok(())
}

/// Type-checks a list unpacking assignment (`[$a, $b, ...] = $arr`).
///
/// Infers the right-hand side and accepts concrete arrays or boxed PHP array values.
/// Indexed arrays propagate their element type; keyed and dynamically boxed values bind as
/// `Mixed`. Statically non-array types and unresolved nullable unions remain errors.
pub(super) fn check_list_unpack(
    checker: &mut Checker,
    vars: &[String],
    value: &Expr,
    span: Span,
    env: &mut TypeEnv,
) -> Result<(), CompileError> {
    // The items of a literal source are judged one by one: `[$a, $b] = [$b, $a + $b]` stores no
    // null although the literal's joined element type is `mixed`.
    let inferred = match &value.kind {
        ExprKind::ArrayLiteral(items)
            if !items.iter().any(|item| matches!(item.kind, ExprKind::Spread(_))) =>
        {
            checker
                .infer_array_literal_item_nullability(value, items, env)
                .map(|(ty, nullable)| (ty, Some(nullable)))
        }
        _ => checker.infer_type_with_assignment_effects(value, env).map(|ty| (ty, None)),
    };
    let (arr_ty, nullable_items) = match inferred {
        Ok(inferred) => inferred,
        Err(error) => {
            for var in vars {
                poison_unbound_local(env, var);
            }
            return Err(error);
        }
    };
    let unpack_ty = match &arr_ty {
        ty if ty.is_php_array() => PhpType::Mixed,
        PhpType::Array(elem_ty) => *elem_ty.clone(),
        // Associative arrays can contain integer keys used by positional destructuring. Their
        // element type stays adaptive because hash values may be heterogeneous or absent.
        PhpType::AssocArray { .. } | PhpType::Mixed => PhpType::Mixed,
        _ => {
            for var in vars {
                poison_unbound_local(env, var);
            }
            return Err(CompileError::new(
                span,
                "List unpacking requires an array on the right-hand side",
            ));
        }
    };
    for (index, var) in vars.iter().enumerate() {
        // A target past the literal's last item is assigned null.
        let may_be_null = match &nullable_items {
            Some(nullable) => nullable.get(index).copied().unwrap_or(true),
            None => crate::types::checker::type_may_be_null(&unpack_ty),
        };
        if may_be_null {
            checker.record_null_store(var);
        }
    }
    for var in vars {
        checker.record_loop_binding_end(var);
        checker.invalidate_local_flow_narrowing(var, env);
        env.insert(var.clone(), unpack_ty.clone());
        update_list_unpack_callable_metadata(checker, var, value, &unpack_ty);
        checker.reflection_class_targets.remove(var);
    }
    Ok(())
}

/// Updates callable metadata for a variable assigned by list unpacking.
///
/// List unpacking copies an array element into a local without constructing an
/// explicit `ArrayAccess` assignment node. When the homogeneous element type is
/// callable and the source array has known callable metadata, propagate that
/// signature/capture/target information to the destination variable. Non-callable
/// unpack targets clear stale callable metadata.
fn update_list_unpack_callable_metadata(
    checker: &mut Checker,
    dest: &str,
    source_array: &Expr,
    elem_ty: &PhpType,
) {
    if elem_ty != &PhpType::Callable {
        clear_callable_metadata(checker, dest);
        return;
    }
    if let ExprKind::Variable(src_name) = &source_array.kind {
        copy_callable_metadata(checker, dest, src_name);
    } else {
        clear_callable_metadata(checker, dest);
    }
}

/// Copies callable signature, capture, first-class target, and callable-array metadata.
///
/// The checker stores homogeneous callable-array metadata under the source array
/// variable name so later element reads can be treated as callable variables with
/// a known signature. This helper mirrors that metadata onto a list-unpack target.
fn copy_callable_metadata(checker: &mut Checker, dest: &str, src: &str) {
    let copied_target_version = checker.callable_array_target_versions.get(src).copied();
    checker.mark_callable_array_target_write(dest);
    if let Some(return_ty) = checker.closure_return_types.get(src).cloned() {
        checker
            .closure_return_types
            .insert(dest.to_string(), return_ty);
    } else {
        checker.closure_return_types.remove(dest);
    }
    if let Some(sig) = checker.callable_sigs.get(src).cloned() {
        checker.callable_sigs.insert(dest.to_string(), sig);
    } else {
        checker.callable_sigs.remove(dest);
    }
    if let Some(captures) = checker.callable_captures.get(src).cloned() {
        checker.callable_captures.insert(dest.to_string(), captures);
    } else {
        checker.callable_captures.remove(dest);
    }
    if let Some(target) = checker.callable_array_targets.get(src).cloned() {
        checker
            .callable_array_targets
            .insert(dest.to_string(), target);
        if let Some(version) = copied_target_version {
            checker
                .callable_array_target_versions
                .insert(dest.to_string(), version);
        }
    } else {
        checker.callable_array_targets.remove(dest);
    }
    if let Some(target) = checker.first_class_callable_targets.get(src).cloned() {
        checker
            .first_class_callable_targets
            .insert(dest.to_string(), target);
    } else {
        checker.first_class_callable_targets.remove(dest);
    }
}

/// Clears all callable metadata for a list-unpack destination.
fn clear_callable_metadata(checker: &mut Checker, dest: &str) {
    checker.mark_callable_array_target_write(dest);
    checker.closure_return_types.remove(dest);
    checker.callable_sigs.remove(dest);
    checker.callable_captures.remove(dest);
    checker.callable_array_targets.remove(dest);
    checker.first_class_callable_targets.remove(dest);
}

/// Type-checks a `global` declaration and registers the variables as globals.
///
/// For each variable name, marks it as a global in `checker.active_globals` and
/// populates the local type environment with the variable's type from
/// `checker.top_level_env` if available, otherwise uses `Mixed`.
pub(super) fn check_global(
    checker: &mut Checker,
    vars: &[String],
    env: &mut TypeEnv,
) -> Result<(), CompileError> {
    for var in vars {
        let retired = checker.binding_retirement_type(var, env);
        checker.record_loop_binding_end(var);
        checker.invalidate_local_flow_narrowing(var, env);
        checker.active_globals.insert(var.clone());
        if !env.contains_key(var) {
            if let Some(global_ty) = checker.top_level_env.get(var) {
                env.insert(var.clone(), global_ty.clone());
            } else {
                // Function-like bodies are checked before the top-level statement walk has
                // necessarily reached the global's first assignment. PHP globals have no
                // implicit integer contract: a later callback, generator resume, or destructor
                // may replace the cell with any value. Seeding an unseen alias as `Int` made a
                // perfectly valid `$global = function () { ... };` fail before lowering.
                env.insert(var.clone(), PhpType::Mixed);
            }
        }
        checker.record_binding_retirement_exception_flow(&retired, env);
    }
    Ok(())
}

/// Widens the initializer type of a `static` that the body uses as a reference.
///
/// Its storage holds a boxed value that a write through another name, in this call or an earlier
/// one, can replace. An array stays an array with `mixed` elements, the type a plain `array`
/// declaration has, so array operations and `array` returns still accept it.
fn referenced_static_type(initializer: PhpType) -> PhpType {
    match initializer {
        PhpType::Array(_) => PhpType::Array(Box::new(PhpType::Mixed)),
        PhpType::AssocArray { .. } => PhpType::AssocArray {
            key: Box::new(PhpType::Mixed),
            value: Box::new(PhpType::Mixed),
        },
        _ => PhpType::Mixed,
    }
}

/// Type-checks a `static` variable declaration and registers it in the checker.
///
/// Infers the type of the initializer expression, marks the variable as static in
/// `checker.active_statics`, and inserts the inferred type into the local environment.
/// Static variables retain their values across function calls, so a `null` initializer only
/// describes the first call: a later one reads whatever an earlier one stored, and the name is
/// `Mixed`, as the lowered storage is.
pub(super) fn check_static_var(
    checker: &mut Checker,
    name: &str,
    init: &Expr,
    env: &mut TypeEnv,
) -> Result<(), CompileError> {
    // A `static` local's storage outlives the call, so its binding is never killable — record
    // it before inference so an erroring initializer still marks the name.
    checker.record_loop_binding_end(name);
    checker.invalidate_local_flow_narrowing(name, env);
    checker.static_local_names.insert(name.to_string());
    let ty = match checker.infer_type_with_assignment_effects(init, env) {
        Ok(ty) => ty,
        Err(error) => {
            poison_unbound_local(env, name);
            checker.active_statics.insert(name.to_string());
            return Err(error);
        }
    };
    checker.active_statics.insert(name.to_string());
    let ty = if checker.referenced_static_locals.contains(name) {
        referenced_static_type(ty)
    } else if ty == PhpType::Void {
        PhpType::Mixed
    } else {
        ty
    };
    env.insert(name.to_string(), ty);
    Ok(())
}
