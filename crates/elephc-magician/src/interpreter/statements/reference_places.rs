//! Purpose:
//! Binds references to array elements: `$r = &$a[k]`, `$a[k] = &$y`, by-reference
//! destructuring and `foreach ($a as &$v)`.
//!
//! Called from:
//! - Expression dispatch for `EvalExpr::ReferenceOf` and statement dispatch for
//!   `BindLocalReference` and `ForeachReference`.
//!
//! Key details:
//! - A referenced element and the names bound to it share one runtime reference cell.
//! - `foreach` by reference walks the live array, so elements appended by the body are visited.

use super::*;

/// Returns an owned reference cell shared with the variable or array element `place` names,
/// turning the place into a reference first when it is not one yet.
pub(in crate::interpreter) fn eval_reference_of(
    place: &EvalExpr, context: &mut ElephcEvalContext, scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match place {
        EvalExpr::AtLine { value, .. } => eval_reference_of(value, context, scope, values),
        EvalExpr::LoadVar(name) => {
            match eval_persistent_variable_reference(name, context, scope, values)? {
                Some(cell) => values.retain(cell),
                None => Err(EvalStatus::UnsupportedConstruct),
            }
        }
        EvalExpr::Global(name) => {
            let local = format!("\0global{}", name.as_ref() as *const EvalExpr as usize);
            eval_bind_global(&local, name, context, scope, values)?;
            let cell = eval_reference_of(&EvalExpr::LoadVar(local.clone()), context, scope, values);
            if let Some(previous) = unset_scope_cell(context, scope, local) {
                eval_release_value(context, values, previous)?;
            }
            cell
        }
        EvalExpr::ArrayGet { array, index } => {
            let key = eval_owned_expr(index, context, scope, values)?;
            let result = reference_of_overloaded_element(array, key, context, scope, values)
                .and_then(|cell| match cell {
                    Some(cell) => Ok(cell),
                    None => reference_of_element(array, key, context, scope, values),
                });
            let released = eval_release_value(context, values, key);
            result.and_then(|cell| released.map(|()| cell))
        }
        EvalExpr::PropertyGet { object, property } => {
            reference_of_property(object, property, context, scope, values)
        }
        EvalExpr::DynamicPropertyGet { object, property } => {
            let property = eval_dynamic_member_name(property, context, scope, values)?;
            reference_of_property(object, &property, context, scope, values)
        }
        EvalExpr::StaticPropertyGet { class_name, property } => {
            let class_name = ensure_generic_class(class_name, None, "", context, scope, values)?;
            reference_of_static_property(&class_name, property, context, values)
        }
        EvalExpr::DynamicStaticPropertyGet { class_name, property } => {
            let class = eval_owned_expr(class_name, context, scope, values)?;
            let class_name = eval_dynamic_class_name(class, context, values);
            eval_release_value(context, values, class)?;
            reference_of_static_property(&class_name?, property, context, values)
        }
        EvalExpr::DynamicStaticPropertyNameGet { class_name, property } => {
            let property = eval_dynamic_member_name(property, context, scope, values)?;
            let class = eval_owned_expr(class_name, context, scope, values)?;
            let class_name = eval_dynamic_class_name(class, context, values);
            eval_release_value(context, values, class)?;
            reference_of_static_property(&class_name?, &property, context, values)
        }
        _ => Err(EvalStatus::UnsupportedConstruct),
    }
}

/// Returns an owned reference cell shared with `$object->property`, making the property a
/// reference first when it is not one yet.
fn reference_of_property(
    object: &EvalExpr, property: &str, context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope, values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let object = eval_owned_expr(object, context, scope, values)?;
    let cell = reference_of_object_property(object, property, context, scope, values);
    let released = eval_release_value(context, values, object);
    let cell = cell?;
    released?;
    Ok(cell)
}

/// Selects the storage behind one property of an evaluated object value.
fn reference_of_object_property(
    object: RuntimeCellHandle, property: &str, context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope, values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if values.type_tag(object)? != EVAL_TAG_OBJECT {
        return Err(EvalStatus::UnsupportedConstruct);
    }
    if let Some(cell) = eval_native_property_reference_of(object, property, context, values)? {
        return Ok(cell);
    }
    // A property only `__get()` provides hands out a copy of its value.
    if let Some(value) = super::property_append_fetch::overloaded_value(object, property, context, values)? {
        let cell = values.reference_new(value);
        if let Ok(cell) = &cell {
            context.copy_array_metadata(value, *cell);
        }
        eval_release_value(context, values, value)?;
        return cell;
    }
    let declared = declared_property(object, property, context, values);
    if let Some((class, true)) = &declared {
        let message = format!("Cannot modify readonly property {class}::${property}");
        return throwables::eval_throw_error(&message, context, values);
    }
    if let Some(((class, _), name)) = declared.as_ref().map(|declared| (declared, property)) {
        // A cell the class already shares is only handed out where the property itself is.
        if let Some((owner, slot)) = eval_dynamic_property_for_access(class, name, context) {
            if validate_eval_member_access(&owner, slot.visibility(), context).is_err()
                || validate_eval_property_write_access(&owner, &slot, context).is_err()
            {
                return reference_of_inaccessible_property(class, &owner, &slot, context, values);
            }
        }
    }
    let slot = declared.as_ref().map(|declared| (declared, property));
    if let Some(cell) = shared_property_cell(object, property.as_bytes(), slot, context, scope, values)? {
        return Ok(cell);
    }
    let exists = declared.is_some()
        || instance_property_access::eval_object_public_property_exists(object, property, values)?;
    let value = if exists {
        eval_property_get_result(object, property, context, values)?
    } else {
        values.null()?
    };
    let cell = values.reference_new(value)?;
    context.copy_array_metadata(value, cell);
    if !value.is_borrowed() {
        eval_release_value(context, values, value)?;
    }
    let installed = if declared.is_some() {
        bind_declared_property_cell(object, property, cell, context, scope, values)
    } else {
        super::property_append_fetch::bind_cell(object, property, cell, context, values)
    };
    if let Err(status) = installed {
        eval_release_value(context, values, cell)?;
        return Err(status);
    }
    Ok(cell)
}

/// Throws PHP's `Error` for a reference to a property the current scope may not write.
fn reference_of_inaccessible_property(
    class: &str, owner: &str, property: &EvalClassProperty,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let name = property.name();
    if validate_eval_member_access(owner, property.visibility(), context).is_err() {
        return eval_throw_property_access_error(owner, name, property.visibility(), context, values);
    }
    let visibility = eval_visibility_label(property.write_visibility());
    let scope = eval_native_constructor_scope_label(context);
    let class = class.trim_start_matches('\\');
    throwables::eval_throw_error(
        &format!("Cannot indirectly modify {visibility}(set) property {class}::${name} from {scope}"),
        context, values,
    )
}

/// Aliases a declared property of an eval class to `cell`, through hidden locals.
fn bind_declared_property_cell(
    object: RuntimeCellHandle, property: &str, cell: RuntimeCellHandle,
    context: &mut ElephcEvalContext, scope: &mut ElephcEvalScope, values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let holder = format!("\0propobject{}", cell.as_ptr() as usize);
    let source = format!("\0propcell{}", cell.as_ptr() as usize);
    let held_object = values.retain(object)?;
    for replaced in set_scope_cell(context, scope, holder.clone(), held_object, ScopeCellOwnership::Owned, values)? {
        values.release(replaced)?;
    }
    let held_cell = values.retain(cell)?;
    bind_local_cell(&source, held_cell, context, scope, values)?;
    let bind = EvalStmt::DynamicPropertyReferenceBind {
        object: EvalExpr::LoadVar(holder.clone()),
        property: EvalExpr::Const(EvalConst::String(property.to_string())),
        source: source.clone(),
    };
    let bound = execute_stmt(&bind, context, scope, values);
    for name in [holder, source] {
        if let Some(previous) = unset_scope_cell(context, scope, name) {
            eval_release_value(context, values, previous)?;
        }
    }
    bound.map(|_| ())
}

/// Takes the reference inside a copy of an overloaded property's value, so `__get()` runs once
/// and the property stays as it was. Only a variable receiver can be probed without running it.
fn reference_of_overloaded_element(
    array: &EvalExpr, key: RuntimeCellHandle, context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope, values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let Some((object, property)) = crate::lower::container_property(array) else { return Ok(None); };
    if !is_variable(&object) { return Ok(None); }
    let holder = format!("\0overloaded{}", key.as_ptr() as usize);
    let found = crate::interpreter::expressions::eval_overloaded_container(
        &object, &property, &holder, context, scope, values)?;
    let overloaded = values.truthy(found);
    values.release(found)?;
    if !overloaded? { return Ok(None); }
    let copy = crate::lower::reroot(array.clone(), &EvalExpr::LoadVar(holder.clone()));
    let cell = reference_of_element(&copy, key, context, scope, values);
    if let Some(previous) = unset_scope_cell(context, scope, holder) {
        eval_release_value(context, values, previous)?;
    }
    cell.map(Some)
}

/// Returns whether `value` reads a variable, possibly carrying its source line.
fn is_variable(value: &EvalExpr) -> bool {
    match value {
        EvalExpr::AtLine { value, .. } => is_variable(value),
        value => matches!(value, EvalExpr::LoadVar(_)),
    }
}

/// Returns the reference cell of one element, installing a new one in the array when needed.
fn reference_of_element(
    array: &EvalExpr, key: RuntimeCellHandle, context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope, values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_report_float_key(key, values)?;
    let alias_key = eval_array_reference_key(key, values)?.ok_or(EvalStatus::RuntimeFatal)?;
    let container = eval_quiet_owned_expr(array, context, scope, values)?;
    let existing = match context.array_element_alias(container, &alias_key) {
        Some(EvalReferenceTarget::Cell { cell }) => Some(*cell),
        _ => None,
    };
    let current = match existing {
        Some(cell) => Some(values.retain(cell)?),
        None => None,
    };
    let exists = matches!(values.type_tag(container)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) && {
        let exists = values.array_key_exists(key, container)?;
        let truthy = values.truthy(exists);
        values.release(exists)?;
        truthy?
    };
    // An element that already is a reference is shared as it is: storing a new cell over a
    // referenced slot would write through the old one and leave the new cell detached.
    if current.is_none() && exists {
        let stored = values.array_get_preserving_references(container, key)?;
        if values.is_reference(stored)? {
            eval_release_value(context, values, container)?;
            return Ok(stored);
        }
        if !stored.is_borrowed() {
            eval_release_value(context, values, stored)?;
        }
    }
    let value = match current {
        Some(cell) => {
            eval_release_value(context, values, container)?;
            return Ok(cell);
        }
        None if exists => eval_array_get_result(container, key, context, values),
        None => values.null(),
    };
    let released = eval_release_value(context, values, container);
    let value = value?;
    released?;
    let cell = values.reference_new(value)?;
    context.copy_array_metadata(value, cell);
    if !value.is_borrowed() { eval_release_value(context, values, value)?; }

    // Install the cell through the ordinary write path so nested arrays are written back.
    let holder = format!("\0ref{}", cell.as_ptr() as usize);
    // `\0w`: the key already reported its conversion above.
    let index = format!("\0wkey{}", cell.as_ptr() as usize);
    let held_key = values.retain(key)?;
    for replaced in set_scope_cell(context, scope, index.clone(), held_key, ScopeCellOwnership::Owned, values)? {
        values.release(replaced)?;
    }
    let held_cell = values.retain(cell)?;
    for replaced in set_scope_cell(context, scope, holder.clone(), held_cell, ScopeCellOwnership::Owned, values)? {
        values.release(replaced)?;
    }
    let store = EvalStmt::DimensionWrite {
        array: array.clone(),
        index: Some(EvalExpr::LoadVar(index.clone())),
        op: None,
        value: EvalExpr::ReferenceCell(holder.clone()),
    };
    let stored = execute_stmt(&store, context, scope, values);
    for name in [holder, index] {
        if let Some(replaced) = unset_scope_cell(context, scope, name) {
            eval_release_value(context, values, replaced)?;
        }
    }
    // A refused write (a scalar used as an array) leaves the new cell without any holder.
    let container = stored.and_then(|_| eval_quiet_owned_expr(array, context, scope, values));
    let container = match container {
        Ok(container) => container,
        Err(status) => {
            eval_release_value(context, values, cell)?;
            return Err(status);
        }
    };
    context.bind_array_element_alias(container, alias_key, EvalReferenceTarget::Cell { cell });
    eval_release_value(context, values, container)?;
    Ok(cell)
}

/// Makes the local `name` another name for the referenced place.
pub(in crate::interpreter) fn eval_bind_local_reference(
    name: &str, source: &EvalExpr, context: &mut ElephcEvalContext, scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let cell = eval_reference_of(source, context, scope, values)?;
    bind_local_cell(name, cell, context, scope, values)
}

/// Binds an owned reference cell to a local, dropping whatever the name held or aliased.
fn bind_local_cell(
    name: &str, cell: RuntimeCellHandle, context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope, values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if let Some(previous) = unset_scope_cell(context, scope, name.to_string()) {
        eval_release_value(context, values, previous)?;
    }
    for replaced in scope.set_respecting_references(name.to_string(), cell, ScopeCellOwnership::Owned) {
        eval_release_value(context, values, replaced)?;
    }
    Ok(())
}

/// Runs `foreach (place as [key =>] &value)`.
pub(super) fn execute_foreach_reference_stmt(
    place: &EvalExpr, key_name: Option<&str>, value_name: &str, body: &[EvalStmt],
    context: &mut ElephcEvalContext, scope: &mut ElephcEvalScope, values: &mut impl RuntimeValueOps,
) -> Result<EvalControl, EvalStatus> {
    let (place, holder) = pin_foreach_source(place, context, scope, values)?;
    let mut visited = Vec::new();
    let walked = walk_referenced_elements(
        &place, key_name, value_name, body, &mut visited, context, scope, values,
    );
    for key in visited {
        values.release(key)?;
    }
    if let Some(holder) = holder {
        if let Some(previous) = unset_scope_cell(context, scope, holder) {
            eval_release_value(context, values, previous)?;
        }
    }
    walked
}

/// Returns the place a by-reference loop reads, with the hidden local that keeps its source alive.
///
/// PHP holds the source itself, so a body that unsets the variable leaves the loop running: an
/// array is held by a reference to it, and a property by the object that has it.
fn pin_foreach_source(
    place: &EvalExpr, context: &mut ElephcEvalContext, scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<(EvalExpr, Option<String>), EvalStatus> {
    let holder = format!("\0loop{}", place as *const EvalExpr as usize);
    let held = EvalExpr::LoadVar(holder.clone());
    match place {
        EvalExpr::AtLine { value, .. } => pin_foreach_source(value, context, scope, values),
        EvalExpr::PropertyGet { object, .. } | EvalExpr::DynamicPropertyGet { object, .. } => {
            let value = eval_owned_expr(object, context, scope, values)?;
            for replaced in set_scope_cell(context, scope, holder.clone(), value, ScopeCellOwnership::Owned, values)? {
                values.release(replaced)?;
            }
            let mut pinned = place.clone();
            if let EvalExpr::PropertyGet { object, .. } | EvalExpr::DynamicPropertyGet { object, .. } =
                &mut pinned
            {
                **object = held;
            }
            Ok((pinned, Some(holder)))
        }
        EvalExpr::LoadVar(_) | EvalExpr::Global(_) | EvalExpr::ArrayGet { .. } => {
            // Only an array is held: anything else is reported or walked as it is.
            let value = eval_quiet_owned_expr(place, context, scope, values)?;
            let tag = values.type_tag(value);
            eval_release_value(context, values, value)?;
            if !matches!(tag?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
                return Ok((place.clone(), None));
            }
            eval_bind_local_reference(&holder, place, context, scope, values)?;
            Ok((held, Some(holder)))
        }
        _ => Ok((place.clone(), None)),
    }
}

/// Runs the loop of `execute_foreach_reference_stmt`, recording the visited keys in `visited`.
///
/// The body may remove or replace elements, so the next one is found from the visited keys rather
/// than from a counter.
fn walk_referenced_elements(
    place: &EvalExpr, key_name: Option<&str>, value_name: &str, body: &[EvalStmt],
    visited: &mut Vec<RuntimeCellHandle>, context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope, values: &mut impl RuntimeValueOps,
) -> Result<EvalControl, EvalStatus> {
    let mut last_position = 0;
    let mut first = true;
    loop {
        let array = eval_quiet_owned_expr(place, context, scope, values)?;
        if first && values.type_tag(array)? == EVAL_TAG_OBJECT {
            return execute_foreach_property_references(
                array, key_name, value_name, body, context, scope, values,
            );
        }
        if !matches!(values.type_tag(array)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
            let given = eval_given_type_name(array, context, values)?;
            eval_release_value(context, values, array)?;
            if first {
                values.warning(&format!(
                    "Warning: foreach() argument must be of type array|object, {given} given\n"
                ))?;
            }
            break;
        }
        let position = next_reference_position(array, visited, last_position, context, values)?;
        if position >= values.array_len(array)? {
            eval_release_value(context, values, array)?;
            break;
        }
        let key = values.array_iter_key(array, position)?;
        eval_release_value(context, values, array)?;
        visited.push(values.retain(key)?);
        last_position = position;
        first = false;
        let element = reference_of_element(place, key, context, scope, values);
        if let Some(key_name) = key_name {
            for replaced in set_scope_cell(
                context, scope, key_name.to_string(), key, ScopeCellOwnership::Owned, values,
            )? {
                values.release(replaced)?;
            }
        } else {
            values.release(key)?;
        }
        bind_local_cell(value_name, element?, context, scope, values)?;
        match execute_statements(body, context, scope, values)? {
            EvalControl::None | EvalControl::Continue => {}
            EvalControl::Break => break,
            control => return Ok(control.leave_loop()),
        }
    }
    Ok(EvalControl::None)
}

/// Returns the position that follows the latest visited element still in `array`, or 0.
///
/// A visited element is a reference, so one that is gone or no longer a reference was removed or
/// replaced: its key is dropped from `visited`. So is a key that was removed and added again,
/// which is found at the end of the array behind an element the loop has not visited.
fn next_reference_position(
    array: RuntimeCellHandle, visited: &mut Vec<RuntimeCellHandle>, last_position: usize,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<usize, EvalStatus> {
    while let Some(&key) = visited.last() {
        let exists = values.array_key_exists(key, array)?;
        let present = values.truthy(exists);
        values.release(exists)?;
        if present? {
            let element = values.array_get_preserving_references(array, key)?;
            let referenced = values.is_reference(element);
            if !element.is_borrowed() {
                eval_release_value(context, values, element)?;
            }
            if referenced? {
                // Usually nothing moved, so the previous position is tried first.
                let len = values.array_len(array)?;
                for position in std::iter::once(last_position).chain(0..len) {
                    if position >= len {
                        continue;
                    }
                    let candidate = values.array_iter_key(array, position)?;
                    let same = values.compare(EvalBinOp::StrictEq, candidate, key);
                    let released = values.release(candidate);
                    let same = same?;
                    let found = values.truthy(same);
                    values.release(same)?;
                    released?;
                    if found? {
                        if position + 1 == len && appended_again(array, position, visited, values)? {
                            break;
                        }
                        return Ok(position + 1);
                    }
                }
            }
        }
        visited.pop();
        values.release(key)?;
    }
    Ok(0)
}

/// Reports whether the entry before `position` is one the loop has not visited.
///
/// PHP visits the elements in order, so everything before a visited element was visited too,
/// unless that element's key was removed and appended again.
fn appended_again(
    array: RuntimeCellHandle, position: usize, visited: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    if position == 0 {
        return Ok(false);
    }
    let previous = values.array_iter_key(array, position - 1)?;
    let mut seen = Ok(false);
    for &key in visited.iter().rev().skip(1) {
        seen = values.compare(EvalBinOp::StrictEq, previous, key).and_then(|same| {
            let equal = values.truthy(same);
            values.release(same)?;
            equal
        });
        if !matches!(seen, Ok(false)) {
            break;
        }
    }
    values.release(previous)?;
    seen.map(|seen| !seen)
}

/// Runs `foreach ($object as [key =>] &value)` over the properties visible from here.
///
/// Takes ownership of `object`. Each property is rebound to a reference cell that the value
/// variable shares: through the context's property aliases on an object of an eval class, and by
/// storing the cell itself on `stdClass` and compiled objects. A compiled property that holds no
/// reference cell copies the value out of it, so a change is written back after each iteration.
fn execute_foreach_property_references(
    object: RuntimeCellHandle, key_name: Option<&str>, value_name: &str, body: &[EvalStmt],
    context: &mut ElephcEvalContext, scope: &mut ElephcEvalScope, values: &mut impl RuntimeValueOps,
) -> Result<EvalControl, EvalStatus> {
    if eval_foreach_object_is_a(object, "Traversable", context, values)? {
        eval_release_value(context, values, object)?;
        return throwables::eval_throw_error(
            "An iterator cannot be used with foreach by reference", context, values,
        );
    }
    let identity = values.object_identity(object)?;
    let rebinds = context.dynamic_object_class(identity).is_some();
    let holder = format!("\0each{}", object.as_ptr() as usize);
    for replaced in set_scope_cell(context, scope, holder.clone(), object, ScopeCellOwnership::Owned, values)? {
        values.release(replaced)?;
    }
    let walked = walk_referenced_properties(
        object, rebinds, &holder, key_name, value_name, body, context, scope, values,
    );
    if let Some(previous) = unset_scope_cell(context, scope, holder) {
        eval_release_value(context, values, previous)?;
    }
    walked
}

/// Visits each property of `object` once, reading it when its turn comes.
///
/// The body may change, add or remove properties, so the next one is the first that the object
/// holds now and that was not visited yet. `rebinds` tells an object of an eval class.
fn walk_referenced_properties(
    object: RuntimeCellHandle, rebinds: bool, holder: &str, key_name: Option<&str>,
    value_name: &str, body: &[EvalStmt], context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope, values: &mut impl RuntimeValueOps,
) -> Result<EvalControl, EvalStatus> {
    let mut visited = std::collections::HashSet::new();
    loop {
        let next = next_visible_property(object, &visited, context, values)?;
        let Some((name, key, value)) = next else {
            return Ok(EvalControl::None);
        };
        visited.insert(name.clone());
        // An eval object binds a property by its textual name; other names share no cell.
        let text = std::str::from_utf8(&name).ok().map(str::to_string);
        // Only a declared property has a slot to alias: a dynamic one holds the cell itself.
        let declared = text.as_deref().filter(|_| rebinds)
            .and_then(|name| declared_property(object, name, context, values));
        // A compiled object keeps its readonly flags in the program's reflection metadata.
        let readonly = match &declared {
            Some((class, readonly)) => readonly.then(|| class.clone()),
            None => match text.as_deref() {
                Some(name) => compiled_readonly_class(object, name, context, values)?,
                None => None,
            },
        };
        if let Some(class) = readonly {
            let message = format!(
                "Cannot acquire reference to readonly property {class}::${}",
                String::from_utf8_lossy(&name),
            );
            values.release(key)?;
            if !value.is_borrowed() {
                eval_release_value(context, values, value)?;
            }
            return throwables::eval_throw_error(&message, context, values);
        }
        // A property that already is a reference lends its own cell to the value variable.
        let shared = shared_property_cell(
            object, &name, declared.as_ref().zip(text.as_deref()), context, scope, values,
        )?;
        let installs = shared.is_none();
        let rebinds = installs && declared.is_some();
        let cell = match shared {
            Some(cell) => cell,
            None => {
                let cell = values.reference_new(value)?;
                context.copy_array_metadata(value, cell);
                cell
            }
        };
        if !value.is_borrowed() {
            eval_release_value(context, values, value)?;
        }
        // Kept to tell whether the body wrote the variable or the property itself.
        let initial = if installs && !rebinds { Some(values.retain(cell)?) } else { None };
        bind_local_cell(value_name, cell, context, scope, values)?;
        if installs && !rebinds {
            if let Err(status) = values.property_set_bytes(object, &name, cell) {
                if let Some(initial) = initial {
                    values.release(initial)?;
                }
                values.release(key)?;
                return Err(status);
            }
        }
        if let Some(key_name) = key_name {
            for replaced in set_scope_cell(
                context, scope, key_name.to_string(), key, ScopeCellOwnership::Owned, values,
            )? {
                values.release(replaced)?;
            }
        } else {
            values.release(key)?;
        }
        if let Some(text) = text.filter(|_| rebinds) {
            let bind = EvalStmt::DynamicPropertyReferenceBind {
                object: EvalExpr::LoadVar(holder.to_string()),
                property: EvalExpr::Const(EvalConst::String(text)),
                source: value_name.to_string(),
            };
            execute_stmt(&bind, context, scope, values)?;
        }
        // A typed property copied the value out of the cell, which is what it held at the start.
        let initial = match initial {
            Some(cell) => {
                let held = values.property_get_bytes(object, &name);
                values.release(cell)?;
                Some(held?)
            }
            None => None,
        };
        let flow = execute_statements(body, context, scope, values);
        if let Some(initial) = initial {
            let written = match &flow {
                Ok(_) => write_back_property(
                    object, holder, &name, value_name, initial, context, scope, values,
                ),
                Err(_) => Ok(()),
            };
            if !initial.is_borrowed() {
                eval_release_value(context, values, initial)?;
            }
            written?;
        }
        match flow? {
            EvalControl::None | EvalControl::Continue => {}
            EvalControl::Break => return Ok(EvalControl::None),
            other => return Ok(other.leave_loop()),
        }
    }
}

/// Returns an owned handle on the reference cell the property `name` already holds, if any.
///
/// `declared` gives the declaring class and textual name of a declared property of an eval class,
/// whose reference lives in the context's property aliases. Any other property is read from the
/// object, which holds the cell itself.
fn shared_property_cell(
    object: RuntimeCellHandle, name: &[u8], declared: Option<(&(String, bool), &str)>,
    context: &mut ElephcEvalContext, scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if !values.supports_persistent_references() {
        return Ok(None);
    }
    let Some(((class, _), property_name)) = declared else {
        let held = values.property_get_bytes(object, name)?;
        if values.is_reference(held)? {
            return Ok(Some(if held.is_borrowed() { values.retain(held)? } else { held }));
        }
        if !held.is_borrowed() {
            eval_release_value(context, values, held)?;
        }
        return Ok(None);
    };
    let identity = values.object_identity(object)?;
    let Some((declaring_class, property)) =
        eval_dynamic_property_for_access(class, property_name, context)
    else {
        return Ok(None);
    };
    let storage = eval_instance_property_storage_name(&declaring_class, &property);
    let cell = match context.dynamic_property_alias(identity, &storage).cloned() {
        Some(EvalReferenceTarget::Cell { cell }) if values.is_reference(cell)? => cell,
        Some(EvalReferenceTarget::Variable { scope: target, name }) => {
            // The alias may name a variable of this scope or of a caller's one.
            let target = if std::ptr::eq(target, scope) {
                Some(scope)
            } else {
                unsafe { target.as_mut() }
            };
            let Some(target) = target else { return Ok(None) };
            match eval_persistent_variable_reference(&name, context, target, values)? {
                Some(cell) => cell,
                None => return Ok(None),
            }
        }
        _ => return Ok(None),
    };
    values.retain(cell).map(Some)
}

/// Returns the declaring class of the property `name` on an object of an eval class, and whether
/// that property is readonly; `None` for a dynamic property.
fn declared_property(
    object: RuntimeCellHandle, name: &str, context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Option<(String, bool)> {
    let identity = values.object_identity(object).ok()?;
    let class = context.dynamic_object_class(identity)?;
    let (declaring_class, property) = eval_dynamic_property_for_access(class.name(), name, context)?;
    Some((declaring_class, property.is_readonly()))
}

/// Returns the class of a compiled object whose property `name` is readonly.
pub(super) fn compiled_readonly_class(
    object: RuntimeCellHandle, name: &str, context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<String>, EvalStatus> {
    let identity = values.object_identity(object)?;
    if context.dynamic_object_class(identity).is_some() {
        return Ok(None);
    }
    let class_name = values.object_class_name(object)?;
    let bytes = values.string_bytes(class_name);
    values.release(class_name)?;
    let class = String::from_utf8_lossy(&bytes?).into_owned();
    let flags = values.reflection_property_flags(&class, name)?.unwrap_or_default();
    if flags & EVAL_REFLECTION_MEMBER_FLAG_READONLY == 0 {
        return Ok(None);
    }
    // PHP names the class that declares the property, which may be a parent.
    Ok(Some(values.reflection_property_declaring_class(&class, name)?.unwrap_or(class)))
}

/// Returns the first property of `properties` that is not in `visited`, with an owned key.
fn next_property(
    properties: RuntimeCellHandle, visited: &std::collections::HashSet<Vec<u8>>,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<(Vec<u8>, RuntimeCellHandle)>, EvalStatus> {
    for position in 0..values.array_len(properties)? {
        let key = values.array_iter_key(properties, position)?;
        let name = values.string_bytes(key)?;
        if !visited.contains(&name) {
            return Ok(Some((name, key)));
        }
        values.release(key)?;
    }
    Ok(None)
}

/// Picks the next property a `foreach` over an object visits and reads that one only.
pub(super) fn next_visible_property(
    object: RuntimeCellHandle, visited: &std::collections::HashSet<Vec<u8>>,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<Option<(Vec<u8>, RuntimeCellHandle, RuntimeCellHandle)>, EvalStatus> {
    let names = eval_object_vars_listing(object, ObjectVarsRead::Names, context, values)?;
    let next = next_property(names, visited, values);
    eval_release_value(context, values, names)?;
    let Some((name, key)) = next? else {
        return Ok(None);
    };
    let value = eval_object_vars_listing(object, ObjectVarsRead::Only(&name), context, values)
        .and_then(|properties| {
            let value = values.array_get(properties, key).and_then(|value| {
                if value.is_borrowed() { values.retain(value) } else { Ok(value) }
            });
            eval_release_value(context, values, properties)?;
            value
        });
    // The listing is an array, which turns a numeric name into an integer; a property name
    // stays a string.
    values.release(key)?;
    let value = value?;
    match values.string_bytes_value(&name) {
        Ok(key) => Ok(Some((name, key, value))),
        Err(status) => {
            let _ = eval_release_value(context, values, value);
            Err(status)
        }
    }
}

/// Reports whether the property listing holds `name`.
fn property_is_listed(
    properties: RuntimeCellHandle, name: &[u8], values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let key = values.string_bytes_value(name)?;
    let exists = values.array_key_exists(key, properties);
    let released = values.release(key);
    let exists = exists?;
    let listed = values.truthy(exists);
    values.release(exists)?;
    released?;
    listed
}

/// Copies the value variable into a property that did not share its cell.
///
/// Nothing is written when the body left the variable alone, removed the property, or the property
/// already holds the same value.
fn write_back_property(
    object: RuntimeCellHandle, holder: &str, name: &[u8], value_name: &str,
    initial: RuntimeCellHandle, context: &mut ElephcEvalContext, scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let current = eval_quiet_owned_expr(
        &EvalExpr::LoadVar(value_name.to_string()), context, scope, values,
    )?;
    let changed = values.compare(EvalBinOp::StrictNotEq, initial, current).and_then(|changed| {
        let differs = values.truthy(changed);
        let released = eval_release_value(context, values, changed);
        let differs = differs?;
        released.map(|()| differs)
    });
    let mut write = match changed {
        Ok(write) => write,
        Err(status) => {
            let _ = eval_release_value(context, values, current);
            return Err(status);
        }
    };
    if write {
        let listed = eval_object_vars_listing(object, ObjectVarsRead::Names, context, values)
            .and_then(|properties| {
                let listed = property_is_listed(properties, name, values);
                let released = eval_release_value(context, values, properties);
                let listed = listed?;
                released.map(|()| listed)
            });
        match listed {
            Ok(listed) => write = listed,
            Err(status) => {
                let _ = eval_release_value(context, values, current);
                return Err(status);
            }
        }
    }
    if write {
        let stored = values.property_get_bytes(object, name)?;
        let differs = values.compare(EvalBinOp::StrictNotEq, stored, current)?;
        write = values.truthy(differs)?;
        eval_release_value(context, values, differs)?;
        if !stored.is_borrowed() {
            eval_release_value(context, values, stored)?;
        }
    }
    let text = std::str::from_utf8(name).ok();
    if write && text.is_none() {
        values.property_set_bytes(object, name, current)?;
    }
    eval_release_value(context, values, current)?;
    if let Some(text) = text.filter(|_| write) {
        let store = EvalStmt::DynamicPropertySet {
            object: EvalExpr::LoadVar(holder.to_string()),
            property: EvalExpr::Const(EvalConst::String(text.to_string())),
            value: EvalExpr::LoadVar(value_name.to_string()),
        };
        execute_stmt(&store, context, scope, values)?;
    }
    Ok(())
}

/// Makes the hidden local `local` an alias of the global variable named at runtime.
pub(super) fn eval_bind_global(
    local: &str, name: &EvalExpr, context: &mut ElephcEvalContext, scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let name = eval_dynamic_member_name(name, context, scope, values)?;
    scope.mark_global_alias_to(local.to_string(), name);
    Ok(())
}

/// Removes a global variable for `unset($GLOBALS[...])`.
pub(super) fn eval_unset_global(
    name: &EvalExpr, context: &mut ElephcEvalContext, scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let name = eval_dynamic_member_name(name, context, scope, values)?;
    let global = global_scope_of(context, scope);
    let global = unsafe { global.as_mut() }.ok_or(EvalStatus::RuntimeFatal)?;
    if let Some(previous) = unset_scope_cell(context, global, name) {
        eval_release_value(context, values, previous)?;
    }
    Ok(())
}
