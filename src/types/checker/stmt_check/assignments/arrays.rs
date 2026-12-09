//! Purpose:
//! Type-checks assignment arrays forms.
//! Updates type environments and validates storage-specific rules for locals, arrays, and properties.
//!
//! Called from:
//! - `crate::types::checker::stmt_check::assignments`
//!
//! Key details:
//! - Assignment checking must distinguish value writes, by-reference mutation, nullable access, and declared property contracts.

use crate::errors::CompileError;
use crate::parser::ast::{BinOp, Expr, ExprKind, NESTED_APPEND_TEMP_PREFIX};
use crate::span::Span;
use crate::types::{
    array_key_contiguity_is_unproven, merge_array_key_types, nonempty_array_key_forces_hash_storage,
    nonempty_array_key_stays_in_range, normalized_array_key_type,
    static_array_key_forces_hash_storage, PhpType, TypeEnv,
};

use super::super::super::{Checker, GuardedLocalStorage};

/// Records the source local of `$array[$key] = &$source` as a reference-set member.
///
/// The element shares the source's managed cell, so the local joins an explicit `=&` group:
/// later assignments may rebind it to any payload type, and neither side may be killed or
/// retyped independently of the other. This mirrors what `$target = &$source` records,
/// because both spellings create the same managed reference cell.
fn record_reference_element_source(checker: &mut Checker, value: &Expr) {
    let (ExprKind::Reference(inner) | ExprKind::ArrayReference(inner)) = &value.kind else {
        return;
    };
    let ExprKind::Variable(name) = &inner.kind else {
        return;
    };
    checker.record_reference_alias_root(inner);
    checker.record_ref_assign_alias_root(inner);
    if checker.active_ref_params.insert(name.clone()) {
        checker.element_reference_sources.insert(name.clone());
    }
}

/// Types the value of `$array[$index] = $value` the way `&$source` is typed in its statement form.
///
/// The parser's `ArrayReference` marker stands for the element sharing the source's cell, which
/// the array literal reads as `mixed` storage. An element assignment keeps the source's own
/// checked type, as the `Reference` spelling does: lowering holds the boxed cell, and the
/// checked value type is what a later read of the element is proven against.
fn element_value_type(
    checker: &mut Checker,
    value: &Expr,
    env: &mut TypeEnv,
) -> Result<PhpType, CompileError> {
    match &value.kind {
        ExprKind::ArrayReference(inner) if matches!(inner.kind, ExprKind::Variable(_)) => {
            checker.infer_type_with_assignment_effects(inner, env)
        }
        _ => checker.infer_type_with_assignment_effects(value, env),
    }
}

/// Validates and updates the type environment for `$array[$index] = $value` assignments.
///
/// Checks direct string offset writes and merges element types for arrays/assoc-arrays,
/// checks buffer index type and element type compatibility, and requires ArrayAccess for objects.
/// Updates `env` with the merged key/value types; returns an error for invalid targets or type mismatches.
///
/// Errors:
/// - Undefined variable
/// - Invalid direct string offset or unsupported update operator
/// - Buffer element type mismatch
/// - Object assignment without ArrayAccess
pub(super) fn check_array_assign(
    checker: &mut Checker,
    array: &str,
    index: &Expr,
    value: &Expr,
    span: Span,
    env: &mut TypeEnv,
) -> Result<(), CompileError> {
    // PHP auto-vivifies an undefined variable on `$a[$k] = ...`: the write creates an
    // array (associative for a string key, indexed for an integer key). Mirror that
    // instead of rejecting the target, exactly as the append form already does.
    // A write to a `$GLOBALS`-aliased name has no local binding; it reads as mixed storage.
    if !env.contains_key(array) && !crate::globals_array::is_alias(array) {
        let idx_ty = checker.infer_type_with_assignment_effects(index, env)?;
        let val_ty = element_value_type(checker, value, env)?;
        checker.record_element_value_view(value, &val_ty, env);
        record_reference_element_source(checker, value);
        let val_ty = checker.element_storage_type(value, val_ty);
        let key_ty = normalized_array_key_type(index, idx_ty);
        let created = if key_ty == PhpType::Int {
            PhpType::Array(Box::new(val_ty))
        } else {
            PhpType::AssocArray {
                key: Box::new(key_ty),
                value: Box::new(val_ty),
            }
        };
        env.insert(array.to_string(), created);
        return Ok(());
    }
    let idx_ty = checker.infer_type_with_assignment_effects(index, env)?;
    let val_ty = element_value_type(checker, value, env)?;
    checker.record_element_value_view(value, &val_ty, env);
    record_reference_element_source(checker, value);
    super::locals::update_callable_assignment_metadata(checker, array, value, &val_ty, env)?;
    // The write selects its container after index/RHS effects, which may rebind it.
    let storage = checker.guarded_local_storage_type(&Expr::var(array), env).cloned()
        .or_else(|| env.get(array).cloned());
    let current = env.get(array).cloned().unwrap_or(PhpType::Mixed);
    let nullable = nullable_array_write_view(&current);
    let had_nullable_read = nullable.is_some();
    let arr_ty = nullable.unwrap_or(current);
    if matches!(arr_ty, PhpType::Array(_) | PhpType::AssocArray { .. }) || arr_ty.is_php_array() { env.insert(array.to_string(), arr_ty.clone()); }
    // Same storage-over-narrowing rule as `check_array_push`: an indexed element write moves the
    // slot's contents, so the ELEMENT TYPE it contributes has to describe the slot. Only the array
    // element merges below read it — the string-offset, `buffer<T>` and `ArrayAccess` arms are
    // acceptance CHECKS against a declared element type, and they must keep judging the value the
    // program actually wrote rather than the representation it is carried in.
    let element_val_ty = checker.stored_element_type(value, val_ty.clone());
    if arr_ty == PhpType::Str {
        // php accepts `$text[0] = &$value` and throws "Cannot create references to/from string
        // offsets" when it runs; lowering compiles that throw.
        if matches!(value.kind, ExprKind::Reference(_) | ExprKind::ArrayReference(_)) {
            return Ok(());
        }
        return check_string_offset_assign(array, index, &idx_ty, value, span);
    }
    // A boxed, volatile source (a global, a by-reference capture) is stored as the box it is.
    let val_ty = checker.element_storage_type(value, val_ty);
    if let PhpType::Array(elem_ty) = &arr_ty {
        let normalized_idx_ty = normalized_array_key_type(index, idx_ty.clone());
        // A foreach loop key is a boxed `Mixed` cell at runtime (`Op::IterCurrentKey`)
        // even when the checker types it as `Int`/`Str` from the source array, so it
        // may hold either an integer or a string and the destination must stay indexed
        // `Array(Mixed)` with the indexed-vs-hash decision deferred to the runtime
        // write helper (`Op::ArraySetMixedKey`). A non-foreach string-typed key (a
        // literal string, or a string-valued expression like `"k" . $i` or a plain
        // string variable) always means associative hash storage in PHP, so it
        // promotes to `AssocArray` and stays usable by direct string-key reads. A
        // non-foreach `Mixed`-typed key (e.g. a `mixed` parameter) is likewise a
        // runtime-tagged cell, so it stays `Array(Mixed)` to match the lowering's
        // `ArraySetMixedKey` routing.
        let index_is_foreach_key = matches!(&index.kind, ExprKind::Variable(name) if checker.is_foreach_key(name));
        // An INTEGER key into a still-empty array decides that array's storage, because packed
        // storage has no keys: slot `n` is key `n`, and a write past the end zero-fills the gap.
        // php instead promotes to a hash the moment an integer key skips, so `$rows[$id] = …`
        // over ids 101/102/205 counts 3 there and counted 206 here. A literal key is decided
        // exactly; anything this pass cannot bound against the length takes hash storage, where
        // a gap costs nothing. A foreach key and a `Mixed`-typed key are excluded: both are
        // runtime-tagged cells that stay on `Array(Mixed)` for `Op::ArraySetMixedKey` to
        // tag-dispatch, and pinning them to an `Int` hash key here would be a lie. The counter of
        // the `for` loop this write runs directly in IS bounded — it starts at 0 and advances one
        // slot per iteration — so `for ($i = 0; …; $i++) { $a[$i] = … }` keeps packed storage.
        let forces_hash = matches!(normalized_idx_ty, PhpType::Str)
            || (matches!(idx_ty, PhpType::Str) && !index_is_foreach_key)
            || (matches!(elem_ty.as_ref(), PhpType::Never)
                && (static_array_key_forces_hash_storage(index)
                    || (matches!(normalized_idx_ty, PhpType::Int)
                        && !index_is_foreach_key
                        && !checker.index_is_packed_loop_counter(array, index)
                        && array_key_contiguity_is_unproven(index))));
        // The same gap exists past the end of a NON-empty packed array: `$a = [1, 2]; $a[5] = 3;`
        // zero-filled slots 2..4 where php has `{"0":1,"1":2,"5":3}`, and a negative key cannot
        // live in packed storage at all. A literal key is decided below (only `0` and `1` are
        // always in range). A non-literal key the checker cannot bound takes hash storage here
        // too, and the site is recorded so lowering promotes the packed value it holds there.
        // Boxed `Mixed` elements are left out: `Op::ArraySetMixedKey` already promotes an
        // out-of-range integer key at run time. A foreach key or a boxed key (`Mixed`, or the
        // `int|float` every `$i++` counter carries) keeps the existing runtime-tagged route, which
        // reaches that same helper, so loop counters need no range proof here. The bare
        // packed-counter exemption above is not reused: an existing array can shrink under it
        // (`array_pop($a)` in the body), and its counter is boxed anyway.
        // A candidate `array<int>` local written under a key nothing bounds stays typed instead:
        // codegen keeps the packed write for a key in range and promotes the storage to a hash
        // only when the key really skips a slot, so the loop keeps raw integer slots where
        // widening to `Array(Mixed)` would box every one of them.
        let promotable = !forces_hash
            && checker.promotable_array_write(
                array, index, elem_ty, &idx_ty, &normalized_idx_ty, index_is_foreach_key, &val_ty,
            );
        // A literal key past `1` may skip a slot of any non-empty packed array, and a negative one
        // never fits packed storage: the static type moves to a hash, unless the local is a
        // promotable candidate, whose codegen decides at run time whether the key really skips.
        let forces_hash = forces_hash
            || (!promotable
                && !matches!(elem_ty.as_ref(), PhpType::Never)
                && nonempty_array_key_forces_hash_storage(index));
        if promotable {
            checker.record_promotable_array_local(array);
        }
        let skips_nonempty_slot = !forces_hash
            && !promotable
            && !matches!(elem_ty.as_ref(), PhpType::Never)
            && elem_ty.codegen_repr() != PhpType::Mixed
            && matches!(normalized_idx_ty, PhpType::Int)
            && !index_is_foreach_key
            && !matches!(idx_ty, PhpType::Mixed | PhpType::Union(_))
            && !nonempty_array_key_stays_in_range(index);
        if skips_nonempty_slot {
            checker
                .sparse_key_write_sites
                .entry(span)
                .or_default()
                .insert(array.to_string());
        }
        if promotable {
            // The local keeps its `array<int>` storage; nothing in its static type changes.
        } else if forces_hash || skips_nonempty_slot {
            let merged_key = if matches!(elem_ty.as_ref(), PhpType::Never) {
                normalized_idx_ty
            } else {
                merge_array_key_types(PhpType::Int, normalized_idx_ty)
            };
            let merged_value = if matches!(elem_ty.as_ref(), PhpType::Never) {
                element_val_ty.clone()
            } else if elem_ty.as_ref() == &element_val_ty {
                *elem_ty.clone()
            } else {
                checker
                    .merge_array_element_type(elem_ty, &element_val_ty)
                    .unwrap_or(PhpType::Mixed)
            };
            env.insert(
                array.to_string(),
                PhpType::AssocArray {
                    key: Box::new(merged_key),
                    value: Box::new(merged_value),
                },
            );
        } else if index_is_foreach_key || matches!(idx_ty, PhpType::Mixed) {
            env.insert(
                array.to_string(),
                PhpType::Array(Box::new(PhpType::Mixed)),
            );
        } else if **elem_ty != element_val_ty {
            let merged_ty = checker
                .merge_array_element_type(elem_ty, &element_val_ty)
                .unwrap_or(PhpType::Mixed);
            // A DECLARED element type (`array<int> $a = …`) is a contract, exactly like a
            // declared scalar local: widening it here would silently rewrite the array's
            // storage (`Op::ArrayToMixed`) and box every slot the declaration asked to keep
            // raw. An INFERRED element type has no such contract and still widens.
            //
            // The guard is the MERGE RESULT, not `elem_ty != val_ty`: that inequality is also
            // true when the merge changes nothing (a declared `array` is `Array(Mixed)`, and
            // `Mixed != Str` while `merge(Mixed, Str)` is still `Mixed`). Keying on the merge
            // is what keeps a bare `array` declaration writable.
            if merged_ty != **elem_ty {
                reject_declared_element_widening(checker, array, &arr_ty, value, &val_ty, span)?;
            }
            env.insert(array.to_string(), PhpType::Array(Box::new(merged_ty)));
        }
    } else if let PhpType::AssocArray {
        key,
        value: existing_value,
    } = &arr_ty
    {
        let merged_key = merge_array_key_types(
            *key.clone(),
            normalized_array_key_type(index, idx_ty),
        );
        let merged_value = if **existing_value == element_val_ty {
            *existing_value.clone()
        } else {
            // Pointers and `null` share the pointer word (`?ptr<T>` values).
            crate::types::merge_pointer_elements(existing_value, &val_ty).unwrap_or(PhpType::Mixed)
        };
        // Same contract as the indexed form, and guarded the same way — on the MERGE RESULT,
        // so a declared `array<string, mixed>` stays writable with anything while
        // `array<string, int>` rejects a string value instead of silently widening to
        // `array<string, mixed>` and boxing every slot.
        if merged_value != **existing_value {
            reject_declared_element_widening(checker, array, &arr_ty, value, &val_ty, span)?;
        }
        env.insert(
            array.to_string(),
            PhpType::AssocArray {
                key: Box::new(merged_key),
                value: Box::new(merged_value),
            },
        );
    } else if let PhpType::Buffer(elem_ty) = &arr_ty {
        validate_buffer_element_write(elem_ty, &idx_ty, &val_ty, span)?;
    } else if let PhpType::Object(class_name) = &arr_ty {
        if !checker.object_type_supports_dimensions(class_name) {
            return Err(CompileError::new(
                span,
                "Object array assignment requires ArrayAccess",
            ));
        }
    }
    finish_array_write_view(checker, array, &arr_ty, had_nullable_read, storage.as_ref(), env);
    Ok(())
}

/// Diagnostic for a string offset write whose string lives in a property.
pub(super) const STRING_OFFSET_ON_PROPERTY_UNSUPPORTED: &str =
    "String offset assignment on a property is not supported; copy the property into a local \
     variable, assign the offset there, and store the local back";

/// Validates a string offset write `$s[$i] = $v` on a local typed `string`.
///
/// The offset must be one a string read also accepts (integer, float, `mixed`, or a numeric
/// string literal). PHP refuses a compound operator on a string offset
/// (`$s[0] .= "x"`) with a runtime `Error`; that shape always fails, so it is refused here
/// with PHP's wording. The local keeps its `string` type.
fn check_string_offset_assign(
    array: &str,
    index: &Expr,
    idx_ty: &PhpType,
    value: &Expr,
    span: Span,
) -> Result<(), CompileError> {
    if let Some(message) = string_offset_read_modify_write_error(array, index, value, span) {
        return Err(CompileError::new(span, message));
    }
    if !crate::types::checker::inference::is_valid_string_offset_index(index, idx_ty) {
        return Err(CompileError::new(span, "String index must be integer"));
    }
    Ok(())
}

/// Returns PHP's error for a desugared read-modify-write of a string offset, if `value` is one.
///
/// The parser rewrites `$s[$i] <op>= $v` and the statement form of `$s[$i]++` / `--$s[$i]`
/// into `$s[$i] = $s[$i] <op> <rhs>`, giving the synthesized value the statement's own span;
/// that separates it from a user-written `$s[0] = $s[0] . "x"`, which PHP allows. An
/// increment's synthesized `1` also carries the statement span, whereas the `1` of a written
/// `$s[0] += 1` carries its own. `??=` desugars to a null-coalesce and stays allowed, as in PHP.
fn string_offset_read_modify_write_error(
    array: &str,
    index: &Expr,
    value: &Expr,
    span: Span,
) -> Option<&'static str> {
    if value.span != span {
        return None;
    }
    if let ExprKind::Assignment { value: step, prelude, .. } = &value.kind {
        if prelude.iter().any(|stmt| matches!(&stmt.kind,
            crate::parser::ast::StmtKind::Assign { value: read, .. }
                if expr_is_string_offset_target(read, array, index)))
        {
            return Some("Cannot increment/decrement string offsets");
        }
        if prelude.is_empty() {
            return string_offset_read_modify_write_error(array, index, step, span);
        }
    }
    let ExprKind::BinaryOp { left, op, right } = &value.kind else {
        return None;
    };
    if !expr_is_string_offset_target(left, array, index) {
        return None;
    }
    let synthesized_step = right.span == span && matches!(right.kind, ExprKind::IntLiteral(1));
    if synthesized_step && matches!(op, BinOp::Add | BinOp::Sub) {
        Some("Cannot increment/decrement string offsets")
    } else {
        Some("Cannot use assign-op operators with string offsets")
    }
}

/// Returns whether `expr` is exactly the string offset target `$array[index]`.
pub(in crate::types::checker) fn expr_is_string_offset_target(
    expr: &Expr,
    array: &str,
    index: &Expr,
) -> bool {
    matches!(
        &expr.kind,
        ExprKind::ArrayAccess { array: receiver, index: read_index }
            if matches!(&receiver.kind, ExprKind::Variable(name) if name == array)
                && read_index.as_ref() == index
    )
}

/// Validates the index and value types for a whole-element buffer write.
///
/// A width-declared element (`buffer<u8>`, `buffer<f32>`) takes exactly what an `int` or
/// `float` element takes; the store narrows the value to the element width. A packed element
/// copies a record of the same class from a packed address or typed pointer.
pub(super) fn validate_buffer_element_write(
    elem_ty: &PhpType,
    idx_ty: &PhpType,
    val_ty: &PhpType,
    span: Span,
) -> Result<(), CompileError> {
    if !matches!(idx_ty, PhpType::Int | PhpType::Mixed) && !idx_ty.is_int_float_union() {
        return Err(CompileError::new(span, "Buffer index must be integer"));
    }
    match &elem_ty.storage_value_type() {
        PhpType::Packed(record) => {
            let same_record = matches!(val_ty,
                PhpType::Packed(source) | PhpType::Pointer(Some(source))
                    if source.trim_start_matches('\\')
                        .eq_ignore_ascii_case(record.trim_start_matches('\\'))
            );
            if same_record {
                Ok(())
            } else {
                Err(CompileError::new(span, &format!(
                    "Buffer element type mismatch: expected {} record, got {}",
                    record, val_ty,
                )))
            }
        },
        inner if !buffer_element_accepts_assignment(inner, val_ty) => Err(CompileError::new(
            span,
            &format!(
                "Buffer element type mismatch: expected {}, got {}",
                inner, val_ty
            ),
        )),
        _ => Ok(()),
    }
}

/// Returns whether a buffer element accepts an assignment value after runtime coercion.
fn buffer_element_accepts_assignment(expected: &PhpType, actual: &PhpType) -> bool {
    if expected == actual {
        return true;
    }
    // `int|float` belongs with `Mixed` here: a buffer element is a raw scalar slot and the
    // runtime narrows either one the same way. Refusing it while accepting `Mixed` made the
    // narrower type the stricter one, which is what a loop counter runs into —
    // `for (…; $i++) { $buf[$k] = $i; }`.
    if matches!(expected, PhpType::Float | PhpType::Int | PhpType::Bool)
        && actual.is_int_float_union()
    {
        return true;
    }
    matches!(
        (expected, actual),
        (PhpType::Bool, PhpType::False)
            | (PhpType::Float | PhpType::Int | PhpType::Bool, PhpType::Mixed)
    )
}

/// Validates a nested array assignment like `$arr[$i] = $value` where the target itself is an array access.
///
/// Type-checks the array, index, and value expressions, then validates that the array type supports
/// nested offset assignment. Selected scalar array elements use catchable runtime checks;
/// `Mixed` and objects implementing `ArrayAccess` retain their existing write paths.
///
/// Errors:
/// - Target is not an array access expression
/// - Direct string storage is not supported by the plain offset-assignment surface
/// - Target type does not support nested assignment (not `Mixed` or `ArrayAccess`)
pub(super) fn check_nested_array_assign(
    checker: &mut Checker,
    target: &Expr,
    value: &Expr,
    span: Span,
    env: &mut TypeEnv,
) -> Result<(), CompileError> {
    let ExprKind::ArrayAccess { array, index } = &target.kind else {
        return Err(CompileError::new(span, "Invalid assignment target"));
    };

    super::static_properties::promote_static_nested_write_root(checker, target, span)?;
    let arr_ty = checker.infer_nested_write_parent_with_effects(array, env)?;
    checker.infer_type_with_assignment_effects(index, env)?;
    if !nested_write_parent_can_promote(&arr_ty, array)
        || !check_promoted_nested_update_value(checker, target, value, span, env)?
    {
        checker.infer_type_with_assignment_effects(value, env)?;
    }
    widen_nested_root_storage(checker, target, env);
    match arr_ty {
        PhpType::Mixed => Ok(()),
        PhpType::Array(_) | PhpType::AssocArray { .. } => Ok(()),
        PhpType::Str | PhpType::Bool | PhpType::False | PhpType::Int | PhpType::Float
            | PhpType::Resource(_) | PhpType::Void
            if matches!(array.kind, ExprKind::ArrayAccess { .. }) => Ok(()),
        PhpType::Union(members)
            if matches!(array.kind, ExprKind::ArrayAccess { .. })
                && members.iter().all(|member| matches!(member,
                    PhpType::Bool | PhpType::False | PhpType::Void)) => Ok(()),
        PhpType::Union(members) if members.iter().all(|member| match member {
            PhpType::Void => true,
            PhpType::Object(name) => crate::types::builtin_classes::has_native_dimensions(name, &checker.classes),
            _ => false,
        }) => Ok(()),
        PhpType::Str => Err(CompileError::new(
            span,
            "String offset assignment is not supported",
        )),
        PhpType::Object(class_name)
            if checker.object_type_supports_dimensions(&class_name) =>
        {
            Ok(())
        }
        _ => Err(CompileError::new(
            span,
            "Nested array assignment requires a Mixed or ArrayAccess target",
        )),
    }
}

/// Returns whether a nested write parent may contain a promotable false or null.
fn nested_write_parent_can_promote(parent: &PhpType, array: &Expr) -> bool {
    if !matches!(array.kind, ExprKind::ArrayAccess { .. }) {
        return false;
    }
    match parent {
        // An earlier false/null ancestor is already inferred as Mixed in write context.
        // Only recognized generated updates skip their ordinary read below.
        PhpType::Mixed | PhpType::Bool | PhpType::False | PhpType::Void => true,
        PhpType::Union(members) => members.iter().all(|member| matches!(member,
            PhpType::Bool | PhpType::False | PhpType::Void)),
        _ => false,
    }
}

/// Checks only the user operand of a desugared update whose missing leaf reads as null.
fn check_promoted_nested_update_value(
    checker: &mut Checker,
    target: &Expr,
    value: &Expr,
    span: Span,
    env: &mut TypeEnv,
) -> Result<bool, CompileError> {
    if value.span != span {
        return Ok(false);
    }
    match &value.kind {
        ExprKind::BinaryOp { left, right, .. } if left.as_ref() == target => {
            checker.infer_type_with_assignment_effects(right, env)?;
            Ok(true)
        }
        ExprKind::NullCoalesce { value: read, default } if read.as_ref() == target => {
            checker.infer_type_with_assignment_effects(default, env)?;
            Ok(true)
        }
        ExprKind::Assignment { target: result, value, prelude, result_target: None, .. }
            if matches!(prelude.len(), 1 | 2) =>
        {
            let crate::parser::ast::StmtKind::Assign { name, value: read } = &prelude[0].kind
                else { return Ok(false); };
            if read != target {
                return Ok(false);
            }
            let working = if prelude.len() == 2 {
                let crate::parser::ast::StmtKind::Assign { name: working, value: copy } = &prelude[1].kind
                    else { return Ok(false); };
                if !matches!(&copy.kind, ExprKind::Variable(source) if source == name) {
                    return Ok(false);
                }
                working
            } else {
                name
            };
            if !matches!(&value.kind,
                ExprKind::PreIncrement(local) | ExprKind::PreDecrement(local) if local == working)
            {
                return Ok(false);
            }
            let ExprKind::Variable(result) = &result.kind else { return Ok(false); };
            // The write-context lookup supplies a boxed null for the missing leaf.
            // Publish both captures without replaying an invalid read through false.
            env.insert(name.clone(), PhpType::Mixed);
            env.insert(working.clone(), PhpType::Mixed);
            let result_type = checker.infer_type_with_assignment_effects(value, env)?;
            env.insert(result.clone(), result_type);
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// Widens the root local or `$this->property` of a nested write to generic array storage.
///
/// A chain such as `$map[$first][$second] = $value` autovivifies an inner array. The checker must
/// expose that inner container to subsequent reads and `foreach` bindings even though its exact
/// indexed-or-hash shape depends on runtime keys. Object roots retain the same refinement only for
/// untyped `$this` properties; declared property contracts remain authoritative.
fn widen_nested_root_storage(checker: &mut Checker, target: &Expr, env: &mut TypeEnv) {
    let mut current = target;
    loop {
        match &current.kind {
            ExprKind::ArrayAccess { array, .. } => current = array,
            ExprKind::Variable(name) => {
                // Only an array (or a name nothing has bound yet) is widened: an `ArrayAccess`
                // object or a `mixed` root keeps its own type, since the inner container it
                // hands back is not this local's storage.
                if matches!(
                    env.get(name),
                    None | Some(PhpType::Array(_)) | Some(PhpType::AssocArray { .. })
                ) {
                    env.insert(
                        name.clone(),
                        PhpType::Array(Box::new(PhpType::Mixed)),
                    );
                }
                return;
            }
            ExprKind::PropertyAccess { object, property }
                if matches!(&object.kind, ExprKind::This) =>
            {
                let Some(class_name) = checker.current_class.clone() else {
                    return;
                };
                super::properties::refine_object_property_type(
                    checker,
                    &class_name,
                    property,
                    &PhpType::Array(Box::new(PhpType::Mixed)),
                );
                return;
            }
            _ => return,
        }
    }
}

/// Validates and updates the type environment for `$array[] = $value` (push) assignments.
///
/// Type-checks the value, then merges it into the element type of the array.
/// For `PhpType::Array`, updates the element type in `env` to the merged type.
/// For `PhpType::AssocArray`, merges the pushed value type and adds integer keys.
/// For buffers, returns an error (buffers do not support push).
/// For objects implementing `ArrayAccess`, allows the push without element type merging.
///
/// Errors:
/// - Undefined variable
/// - Buffer push (buffers require `buffer_new<T>(len)` for allocation)
/// - Object push without `ArrayAccess`
pub(super) fn check_array_push(
    checker: &mut Checker,
    array: &str,
    value: &Expr,
    span: Span,
    env: &mut TypeEnv,
) -> Result<(), CompileError> {
    // PHP 8 auto-vivifies an undefined variable on `$a[] = ...`: the append creates an
    // empty array and stores the value. Mirror that here instead of rejecting the write;
    // the generic Mixed element keeps subsequent pushes of other types representable.
    // A write to a `$GLOBALS`-aliased name has no local binding; it reads as mixed storage.
    if !env.contains_key(array) && !crate::globals_array::is_alias(array) {
        let _ = checker.infer_type_with_assignment_effects(value, env)?;
        env.insert(array.to_string(), PhpType::Array(Box::new(PhpType::Mixed)));
        return Ok(());
    }
    let val_ty = checker.infer_type_with_assignment_effects(value, env)?;
    checker.record_element_value_view(value, &val_ty, env);
    super::locals::update_callable_assignment_metadata(checker, array, value, &val_ty, env)?;
    // The write selects its container after index/RHS effects, which may rebind it.
    let storage = checker.guarded_local_storage_type(&Expr::var(array), env).cloned()
        .or_else(|| env.get(array).cloned());
    let current = env.get(array).cloned().unwrap_or(PhpType::Mixed);
    let nullable = nullable_array_write_view(&current);
    let had_nullable_read = nullable.is_some();
    let arr_ty = nullable.unwrap_or(current);
    if matches!(arr_ty, PhpType::Array(_) | PhpType::AssocArray { .. }) || arr_ty.is_php_array() { env.insert(array.to_string(), arr_ty.clone()); }
    // Nested appends retain their catchable runtime Error through the generated temporary.
    if arr_ty == PhpType::Str && !array.starts_with(NESTED_APPEND_TEMP_PREFIX) {
        return Err(CompileError::new(span, "[] operator not supported for strings"));
    }
    // The element type is the value's STORAGE, not its narrowed PHP type: a push moves whatever
    // the slot holds, and the array's element type is what decides how the payload is read back
    // — here and, through the body's inferred return type, in every caller. The `ArrayAccess`
    // arm below keeps the inferred type: it judges the receiver, not an element representation.
    let element_val_ty = checker.stored_element_type(value, val_ty.clone());
    let integer_element =
        record_array_append_element_type(checker, array, &arr_ty, value, &val_ty, span, env);
    // Integer arithmetic appended to a declared `array<int>` is converted to its element.
    let element_val_ty = if integer_element { PhpType::Int } else { element_val_ty };
    // A boxed, volatile source (a global, a by-reference capture) is appended as the box it is;
    // integer arithmetic appended to a declared `array<int>` is converted to its element.
    let val_ty = if integer_element { PhpType::Int } else { checker.element_storage_type(value, val_ty) };
    if let PhpType::Array(elem_ty) = &arr_ty {
        if **elem_ty != element_val_ty {
            let merged_ty = checker
                .merge_array_element_type(elem_ty, &element_val_ty)
                .unwrap_or(PhpType::Mixed);
            env.insert(array.to_string(), PhpType::Array(Box::new(merged_ty)));
        }
    } else if let PhpType::AssocArray {
        key,
        value: existing_value,
    } = &arr_ty
    {
        let merged_key = merge_array_key_types(*key.clone(), PhpType::Int);
        let merged_value = if **existing_value == element_val_ty {
            *existing_value.clone()
        } else {
            // Pointers and `null` share the pointer word, as in the keyed write above.
            crate::types::merge_pointer_elements(existing_value, &val_ty).unwrap_or(PhpType::Mixed)
        };
        env.insert(
            array.to_string(),
            PhpType::AssocArray {
                key: Box::new(merged_key),
                value: Box::new(merged_value),
            },
        );
    } else if matches!(arr_ty, PhpType::Buffer(_)) {
        return Err(CompileError::new(
            span,
            "buffer<T> does not support push; allocate with buffer_new<T>(len)",
        ));
    } else if let PhpType::Object(class_name) = &arr_ty {
        if !checker.object_type_supports_dimensions(class_name) {
            return Err(CompileError::new(
                span,
                "Object array push requires ArrayAccess",
            ));
        }
    }
    finish_array_write_view(checker, array, &arr_ty, had_nullable_read, storage.as_ref(), env);
    Ok(())
}

/// Records an exact append contract and returns whether the append converts integer arithmetic.
///
/// Only a stable variable storage type proves a boxed scalar's representation. Narrowed
/// mixed/nullable views, arbitrary expressions and conflicting authoritative visits do not.
/// Integer arithmetic appended to a declared `array<int>` records an `int|float` contract,
/// which EIR lowering narrows to the `int` element; the caller then merges `int` instead of the
/// value's type.
/// A speculative visit (a member-receiver analysis) answers without recording.
fn record_array_append_element_type(
    checker: &mut Checker, array: &str, receiver: &PhpType, value: &Expr,
    value_ty: &PhpType, span: Span, env: &TypeEnv,
) -> bool {
    let speculative = !span.identifies_a_node() || checker.member_receiver_analysis_scopes.iter().any(|(function, scope)| {
        function == &checker.current_function
            && crate::types::loop_storage_scope_is_within(&checker.current_loop_storage_scope, scope)
    });
    // Lowering finds the contract by span, so an append without one cannot convert.
    let integer_element = span.identifies_a_node()
        && append_converts_integer_arithmetic(checker, array, receiver, value, value_ty);
    let proof = match (checker.typed_local_names.get(array), receiver, &value.kind) {
        _ if integer_element => Some(integer_arithmetic_append_contract()),
        (Some(PhpType::Array(declared)), PhpType::Array(current), ExprKind::Variable(name))
            if declared.as_ref() == current.as_ref() && declared.as_ref() == value_ty
                && matches!(value_ty, PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Str | PhpType::Callable)
                && checker.local_flow_read_is_stable(name)
                && checker.definitely_bound_locals.contains(name)
                && checker.guarded_local_storage_type(value, env).or_else(|| env.get(name)) == Some(value_ty) =>
        {
            Some(value_ty.clone())
        }
        _ => None,
    };
    if speculative { return integer_element; }
    let key = (checker.current_loop_storage_scope.clone(), span);
    let integer = Some(integer_arithmetic_append_contract());
    checker.array_append_element_types.entry(key)
        .and_modify(|previous| {
            // A visit that typed the value `int` and one that proved it integer arithmetic
            // both merged `int`: the checked narrowing forwards an int, so it serves both.
            if *previous == integer || proof == integer {
                let compatible = |contract: &Option<PhpType>|
                    contract.is_none() || *contract == Some(PhpType::Int) || *contract == integer;
                *previous = if compatible(previous) && compatible(&proof) { integer.clone() } else { None };
            } else if *previous != proof {
                *previous = None;
            }
        })
        .or_insert(proof);
    integer_element
}

/// The append contract of integer arithmetic converted into a declared `array<int>`.
///
/// `int|float` names what the value can hold, an int or the float overflow promoted it to;
/// EIR lowering narrows it to the `int` element with a strict boundary, which throws a
/// `TypeError` for every float, even the in-range `-2^63` that `PHP_INT_MIN - 1` rounds to.
fn integer_arithmetic_append_contract() -> PhpType {
    PhpType::Union(vec![PhpType::Int, PhpType::Float])
}

/// Returns whether an append converts integer arithmetic into a declared `array<int>`.
///
/// The value is an `int`, the float an overflowing add, subtract, multiply or negation
/// promoted it to, or `null` read before a local's first store
/// (`Checker::appended_value_is_integer_arithmetic`). The append stores the int and refuses
/// anything else with the `TypeError` eval raises, so the declared element storage is kept. The
/// test is the one the loop-storage fixed point applies before the body, so a loop contract
/// that kept `array<int>` for an append always finds it converted here. A value already typed
/// `int` needs no conversion and is left to the ordinary merge.
fn append_converts_integer_arithmetic(
    checker: &Checker, array: &str, receiver: &PhpType, value: &Expr, value_ty: &PhpType,
) -> bool {
    *value_ty != PhpType::Int
        && checker.is_declared_int_array_local(array, receiver)
        && checker.appended_value_is_integer_arithmetic(value)
}

/// Rejects an element write that would widen a local's DECLARED element type.
///
/// `array<int> $a = …` and `array<string, int> $m = …` are programmer contracts in exactly
/// the sense `Checker::typed_local_names` already gives `int $x = …`: the declaration pins
/// the container's storage, and widening it is not a type refinement but a representation
/// rewrite (`Op::ArrayToMixed` boxes every slot). Accepting it silently is what made
/// `array<int> $a = [1,2,3]; $a[0] = "s";` compile to `array_to_mixed` with no diagnostic,
/// defeating the declaration.
///
/// `declared` is the whole container type rather than its element, so the diagnostic can name
/// the form the programmer actually wrote — `array<string, int>`, not `array<int>`.
///
/// `value` is the written expression, consulted only to word the diagnostic of a boxed,
/// volatile source (see `Checker::element_storage_type`).
///
/// Callers must have established that the write genuinely widens; a bare `array` declaration
/// is `Array(Mixed)` and absorbs every write without changing, so it never reaches here.
/// Inferred containers are absent from `typed_local_names` and keep widening as before.
fn reject_declared_element_widening(
    checker: &Checker,
    array: &str,
    declared: &PhpType,
    value: &Expr,
    val_ty: &PhpType,
    span: Span,
) -> Result<(), CompileError> {
    if !checker.typed_local_names.contains_key(array) {
        return Ok(());
    }
    // The checked type of a global or by-reference captured local may well match, but its
    // boxed cell can be rewritten behind this write, so name the variable and the way out
    // rather than report a `mixed` the programmer never wrote.
    if let Some(source) = checker.boxed_volatile_element_source(value) {
        return Err(CompileError::new(
            span,
            &format!(
                "cannot store ${} into ${} declared as {}: a global or by-reference captured \
                 variable is a boxed cell other code can replace, so cast it to the declared \
                 element type first",
                source, array, declared
            ),
        ));
    }
    Err(CompileError::new(
        span,
        &format!(
            "cannot store {} into ${} declared as {}",
            val_ty, array, declared
        ),
    ))
}

/// Removes only null from a concrete array or the shared PHP array contract before a write.
fn nullable_array_write_view(ty: &PhpType) -> Option<PhpType> {
    let PhpType::Union(members) = ty else { return None; };
    if !members.contains(&PhpType::Void) { return None; }
    let mut arrays: Vec<_> = members.iter().filter(|member| **member != PhpType::Void)
        .cloned().collect();
    let array = if arrays.len() == 1 { arrays.pop()? } else { PhpType::Union(arrays) };
    (matches!(array, PhpType::Array(_) | PhpType::AssocArray { .. }) || array.is_php_array())
        .then_some(array)
}

/// Publishes the updated element view while preserving the nullable container's boxed slot.
fn finish_array_write_view(
    checker: &mut Checker, array: &str, target: &PhpType, had_nullable_read: bool,
    previous_storage: Option<&PhpType>, env: &mut TypeEnv,
) {
    if !matches!(target, PhpType::Array(_) | PhpType::AssocArray { .. })
        && !target.is_php_array() { return; }
    let Some(view) = env.get(array).cloned() else { return; };
    let nullable_storage = previous_storage.is_some_and(|ty| nullable_array_write_view(ty).is_some());
    checker.record_local_storage_effect(array, &view);
    if nullable_storage {
        let storage = checker.normalize_union_type(vec![view.clone(), PhpType::Void]);
        checker.guarded_union_types.insert(array.to_string(),
            GuardedLocalStorage { ty: storage.clone(), coalesced: false });
        // A mutation has not introduced an EIR unbox for a formerly nullable read.
        if had_nullable_read || !checker.local_flow_read_is_stable(array) {
            env.insert(array.to_string(), storage);
        }
    }
}
