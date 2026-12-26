//! Purpose:
//! Executes static-local declarations, switch, and loop statement families.
//!
//! Called from:
//! - `crate::interpreter::statements::execute_stmt()`.
//!
//! Key details:
//! - Break/continue control, foreach array/object/iterator traversal, and key materialization are preserved.
//! - By-value foreach owns its evaluated receiver through every body exit and retires it afterward.

use super::*;
use super::reference_places::next_visible_property;
use crate::diagnostic_site::DiagnosticSite;

/// Executes a PHP `static $name = expr;` declaration in the current eval scope.
pub(in crate::interpreter) fn execute_static_var_stmt(
    name: &str,
    init: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let Some(function_name) = context.current_function().map(str::to_string) else {
        let value = eval_expr(init, context, scope, values)?;
        if let Some(replaced) = scope.set(name.to_string(), value, ScopeCellOwnership::Owned) {
            values.release(replaced)?;
        }
        return Ok(());
    };
    if scope.contains_visible(name) {
        return Ok(());
    }
    let stored = match context.static_local(&function_name, name) {
        Some(value) => value,
        None => {
            let value = eval_expr(init, context, scope, values)?;
            let _ = context.set_static_local(function_name.clone(), name.to_string(), value);
            value
        }
    };
    // Every activation of the function writes through one reference cell, so a write is seen at
    // once by recursive calls and by suspended generators, not only when this body returns.
    let value = if values.supports_persistent_references() && !values.is_reference(stored)? {
        let reference = values.reference_new(stored)?;
        context.copy_array_metadata(stored, reference);
        if let Some(replaced) =
            context.set_static_local(function_name.clone(), name.to_string(), reference)
        {
            eval_release_value(context, values, replaced)?;
        }
        reference.borrowed()
    } else {
        stored
    };
    if let Some(replaced) = scope.set(name.to_string(), value, ScopeCellOwnership::Borrowed) {
        values.release(replaced)?;
    }
    Ok(())
}

/// Executes a PHP switch with loose case matching, default fallback, and fallthrough.
pub(in crate::interpreter) fn execute_switch_stmt(
    expr: &EvalExpr,
    cases: &[EvalSwitchCase],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<EvalControl, EvalStatus> {
    let subject = eval_expr(expr, context, scope, values)?;
    let mut default_index = None;
    let mut matched_index = None;
    for (index, case) in cases.iter().enumerate() {
        let Some(condition) = &case.condition else {
            if default_index.is_none() {
                default_index = Some(index);
            }
            continue;
        };
        let condition = eval_expr(condition, context, scope, values)?;
        let matches = values.compare(EvalBinOp::LooseEq, subject, condition)?;
        if values.truthy(matches)? {
            matched_index = Some(index);
            break;
        }
    }
    let Some(start_index) = matched_index.or(default_index) else {
        return Ok(EvalControl::None);
    };
    for case in &cases[start_index..] {
        match execute_statements(&case.body, context, scope, values)? {
            EvalControl::None => {}
            EvalControl::Break | EvalControl::Continue => break,
            EvalControl::Throw(result) => return Ok(EvalControl::Throw(result)),
            EvalControl::ReturnVoid => return Ok(EvalControl::ReturnVoid),
            EvalControl::Return(result) => return Ok(EvalControl::Return(result)),
            EvalControl::Goto(label) => return Ok(EvalControl::Goto(label)),
            outer @ (EvalControl::BreakOuter(_) | EvalControl::ContinueOuter(_)) => {
                return Ok(outer.leave_loop());
            }
        }
    }
    Ok(EvalControl::None)
}

/// Executes a PHP `do/while` loop, evaluating the condition after every body run.
pub(in crate::interpreter) fn execute_do_while_stmt(
    body: &[EvalStmt],
    condition: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<EvalControl, EvalStatus> {
    loop {
        match execute_statements(body, context, scope, values)? {
            EvalControl::None | EvalControl::Continue => {}
            EvalControl::Break => break,
            EvalControl::Throw(result) => return Ok(EvalControl::Throw(result)),
            EvalControl::ReturnVoid => return Ok(EvalControl::ReturnVoid),
            EvalControl::Return(result) => return Ok(EvalControl::Return(result)),
            EvalControl::Goto(label) => return Ok(EvalControl::Goto(label)),
            outer @ (EvalControl::BreakOuter(_) | EvalControl::ContinueOuter(_)) => {
                return Ok(outer.leave_loop());
            }
        }
        if !eval_condition(condition, context, scope, values)? {
            break;
        }
    }
    Ok(EvalControl::None)
}

/// Executes a PHP `for` loop while preserving update-on-continue semantics.
pub(in crate::interpreter) fn execute_for_stmt(
    init: &[EvalStmt],
    condition: Option<&EvalExpr>,
    update: &[EvalStmt],
    body: &[EvalStmt],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<EvalControl, EvalStatus> {
    match execute_statements(init, context, scope, values)? {
        EvalControl::None | EvalControl::Continue => {}
        EvalControl::Break => return Ok(EvalControl::None),
        EvalControl::Throw(result) => return Ok(EvalControl::Throw(result)),
        EvalControl::ReturnVoid => return Ok(EvalControl::ReturnVoid),
        EvalControl::Return(result) => return Ok(EvalControl::Return(result)),
        EvalControl::Goto(label) => return Ok(EvalControl::Goto(label)),
        outer @ (EvalControl::BreakOuter(_) | EvalControl::ContinueOuter(_)) => {
            return Ok(outer.leave_loop());
        }
    }
    loop {
        if let Some(condition) = condition {
            if !eval_condition(condition, context, scope, values)? {
                break;
            }
        }
        match execute_statements(body, context, scope, values)? {
            EvalControl::None | EvalControl::Continue => {}
            EvalControl::Break => break,
            EvalControl::Throw(result) => return Ok(EvalControl::Throw(result)),
            EvalControl::ReturnVoid => return Ok(EvalControl::ReturnVoid),
            EvalControl::Return(result) => return Ok(EvalControl::Return(result)),
            EvalControl::Goto(label) => return Ok(EvalControl::Goto(label)),
            outer @ (EvalControl::BreakOuter(_) | EvalControl::ContinueOuter(_)) => {
                return Ok(outer.leave_loop());
            }
        }
        match execute_statements(update, context, scope, values)? {
            EvalControl::None | EvalControl::Continue => {}
            EvalControl::Break => break,
            EvalControl::Throw(result) => return Ok(EvalControl::Throw(result)),
            EvalControl::ReturnVoid => return Ok(EvalControl::ReturnVoid),
            EvalControl::Return(result) => return Ok(EvalControl::Return(result)),
            EvalControl::Goto(label) => return Ok(EvalControl::Goto(label)),
            outer @ (EvalControl::BreakOuter(_) | EvalControl::ContinueOuter(_)) => {
                return Ok(outer.leave_loop());
            }
        }
    }
    Ok(EvalControl::None)
}

/// Executes a PHP `foreach` loop over eval array and Traversable object values.
pub(in crate::interpreter) fn execute_foreach_stmt(
    array: &EvalExpr,
    key_name: Option<&str>,
    value_name: &str,
    body: &[EvalStmt],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<EvalControl, EvalStatus> {
    let array = eval_owned_expr(array, context, scope, values)?;
    let result = (|| match values.type_tag(array)? {
        EVAL_TAG_ARRAY | EVAL_TAG_ASSOC => {
            execute_foreach_array_stmt(array, key_name, value_name, body, context, scope, values)
        }
        EVAL_TAG_OBJECT => {
            execute_foreach_object_stmt(array, key_name, value_name, body, context, scope, values)
        }
        _ => {
            let given = eval_given_type_name(array, context, values)?;
            values.warning(&format!(
                "Warning: foreach() argument must be of type array|object, {given} given\n"
            ))?;
            Ok(EvalControl::None)
        }
    })();
    let released = eval_release_value(context, values, array);
    match (result, released) {
        (Ok(control), Ok(())) => Ok(control),
        (Err(status), _) => Err(status),
        (Ok(control), Err(status)) => {
            if let EvalControl::Return(value) | EvalControl::Throw(value) = control {
                let _ = eval_release_value(context, values, value);
            }
            Err(status)
        }
    }
}

/// Executes `foreach` over a PHP array value using insertion-order runtime hooks.
pub(super) fn execute_foreach_array_stmt(
    array: RuntimeCellHandle,
    key_name: Option<&str>,
    value_name: &str,
    body: &[EvalStmt],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<EvalControl, EvalStatus> {
    let len = values.array_len(array)?;
    for index in 0..len {
        let key = values.array_iter_key(array, index)?;
        let value = values.array_iter_value(array, index)?;
        if let Some(key_name) = key_name {
            for replaced in set_scope_cell(
                context,
                scope,
                key_name.to_string(),
                key,
                ScopeCellOwnership::Owned,
                values,
            )? {
                values.release(replaced)?;
            }
        } else {
            values.release(key)?;
        }
        for replaced in set_scope_cell(
            context,
            scope,
            value_name.to_string(),
            value,
            ScopeCellOwnership::Owned,
            values,
        )? {
            values.release(replaced)?;
        }
        match execute_statements(body, context, scope, values)? {
            EvalControl::None | EvalControl::Continue => {}
            EvalControl::Break => break,
            EvalControl::Throw(result) => return Ok(EvalControl::Throw(result)),
            EvalControl::ReturnVoid => return Ok(EvalControl::ReturnVoid),
            EvalControl::Return(result) => return Ok(EvalControl::Return(result)),
            EvalControl::Goto(label) => return Ok(EvalControl::Goto(label)),
            outer @ (EvalControl::BreakOuter(_) | EvalControl::ContinueOuter(_)) => {
                return Ok(outer.leave_loop());
            }
        }
    }
    Ok(EvalControl::None)
}

/// Executes `foreach` over an Iterator or IteratorAggregate object.
pub(super) fn execute_foreach_object_stmt(
    object: RuntimeCellHandle,
    key_name: Option<&str>,
    value_name: &str,
    body: &[EvalStmt],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<EvalControl, EvalStatus> {
    if eval_foreach_object_is_a(object, "Iterator", context, values)? {
        return execute_foreach_iterator_stmt(
            object, key_name, value_name, body, context, scope, values,
        );
    }
    if eval_foreach_object_is_a(object, "IteratorAggregate", context, values)? {
        let iterator = eval_aggregate_iterator(object, context, values)?;
        let result = execute_foreach_object_stmt(
            iterator, key_name, value_name, body, context, scope, values,
        );
        let released = eval_release_value(context, values, iterator);
        return match (result, released) {
            (Ok(control), Ok(())) => Ok(control),
            (Err(status), _) => Err(status),
            (Ok(control), Err(status)) => {
                if let EvalControl::Return(value) | EvalControl::Throw(value) = control {
                    let _ = eval_release_value(context, values, value);
                }
                Err(status)
            }
        };
    }
    execute_foreach_property_values(object, key_name, value_name, body, context, scope, values)
}

/// Follows `getIterator()` down to an `Iterator`, returned owned by the caller.
///
/// An aggregate may answer another aggregate. A result that is not traversable, even an array, or
/// an aggregate already on the chain, is the `Exception` PHP throws.
pub(in crate::interpreter) fn eval_aggregate_iterator(
    aggregate: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    // The intermediate aggregates stay alive until the walk ends, so no identity is reused.
    let mut chain = Vec::new();
    let walked = walk_aggregate_chain(aggregate, &mut chain, context, values);
    let mut released = Ok(());
    for link in chain {
        released = released.and(eval_release_value(context, values, link));
    }
    let iterator = walked?;
    released?;
    Ok(iterator)
}

/// Runs the walk of `eval_aggregate_iterator`, recording the intermediate aggregates in `chain`.
fn walk_aggregate_chain(
    aggregate: RuntimeCellHandle,
    chain: &mut Vec<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut current = aggregate;
    let mut seen = std::collections::HashSet::from([values.object_identity(aggregate)?]);
    loop {
        let inner = eval_method_call_result(current, "getIterator", Vec::new(), context, values)?;
        let is_iterator = values.type_tag(inner).and_then(|tag| {
            if tag != EVAL_TAG_OBJECT {
                return Ok(None);
            }
            if eval_foreach_object_is_a(inner, "Iterator", context, values)? {
                return Ok(Some(true));
            }
            let nested = eval_foreach_object_is_a(inner, "IteratorAggregate", context, values)?
                && seen.insert(values.object_identity(inner)?);
            Ok(nested.then_some(false))
        });
        match is_iterator {
            Ok(Some(true)) => return Ok(inner),
            Ok(Some(false)) => {
                chain.push(inner);
                current = inner;
            }
            Ok(None) => {
                eval_release_value(context, values, inner)?;
                let class = eval_get_class_result(current, context, values)?;
                let name = values.string_bytes(class);
                values.release(class)?;
                let message = format!(
                    "Objects returned by {}::getIterator() must be traversable or implement interface Iterator",
                    String::from_utf8_lossy(&name?)
                );
                return eval_throw_builtin_exception("Exception", &message, context, values);
            }
            Err(status) => {
                eval_release_value(context, values, inner)?;
                return Err(status);
            }
        }
    }
}

/// Runs `foreach` over the properties of a plain object that are visible from here.
///
/// The body may change the object, so each step takes the first property it holds now that was
/// not visited yet.
fn execute_foreach_property_values(
    object: RuntimeCellHandle, key_name: Option<&str>, value_name: &str, body: &[EvalStmt],
    context: &mut ElephcEvalContext, scope: &mut ElephcEvalScope, values: &mut impl RuntimeValueOps,
) -> Result<EvalControl, EvalStatus> {
    let mut visited = std::collections::HashSet::new();
    loop {
        let next = next_visible_property(object, &visited, context, values)?;
        let Some((name, key, value)) = next else {
            return Ok(EvalControl::None);
        };
        visited.insert(name);
        if let Some(key_name) = key_name {
            for replaced in set_scope_cell(
                context, scope, key_name.to_string(), key, ScopeCellOwnership::Owned, values,
            )? {
                values.release(replaced)?;
            }
        } else {
            values.release(key)?;
        }
        for replaced in set_scope_cell(
            context, scope, value_name.to_string(), value, ScopeCellOwnership::Owned, values,
        )? {
            values.release(replaced)?;
        }
        match execute_statements(body, context, scope, values)? {
            EvalControl::None | EvalControl::Continue => {}
            EvalControl::Break => return Ok(EvalControl::None),
            other => return Ok(other.leave_loop()),
        }
    }
}

/// Drives one Iterator object through PHP's `foreach` method-call sequence.
pub(super) fn execute_foreach_iterator_stmt(
    iterator: RuntimeCellHandle,
    key_name: Option<&str>,
    value_name: &str,
    body: &[EvalStmt],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<EvalControl, EvalStatus> {
    let result = eval_traversal_rewind(iterator, context, values)?;
    values.release(result)?;
    let line = DiagnosticSite::current().line();
    loop {
        // The iterator is advanced at the loop's own line, not at the last one of its body.
        diagnostic_site::set_line(line);
        let valid = eval_method_call_result(iterator, "valid", Vec::new(), context, values)?;
        let is_valid = values.truthy(valid)?;
        values.release(valid)?;
        if !is_valid {
            return Ok(EvalControl::None);
        }

        let value = eval_method_call_result(iterator, "current", Vec::new(), context, values)?;
        let key = if key_name.is_some() {
            Some(eval_method_call_result(
                iterator,
                "key",
                Vec::new(),
                context,
                values,
            )?)
        } else {
            None
        };
        if let Some((key_name, key)) = key_name.zip(key) {
            for replaced in set_scope_cell(
                context,
                scope,
                key_name.to_string(),
                key,
                ScopeCellOwnership::Owned,
                values,
            )? {
                values.release(replaced)?;
            }
        }
        for replaced in set_scope_cell(
            context,
            scope,
            value_name.to_string(),
            value,
            ScopeCellOwnership::Owned,
            values,
        )? {
            values.release(replaced)?;
        }

        match execute_statements(body, context, scope, values)? {
            EvalControl::None | EvalControl::Continue => {
                let result =
                    eval_method_call_result(iterator, "next", Vec::new(), context, values)?;
                values.release(result)?;
            }
            EvalControl::Break => return Ok(EvalControl::None),
            EvalControl::Throw(result) => return Ok(EvalControl::Throw(result)),
            EvalControl::ReturnVoid => return Ok(EvalControl::ReturnVoid),
            EvalControl::Return(result) => return Ok(EvalControl::Return(result)),
            EvalControl::Goto(label) => return Ok(EvalControl::Goto(label)),
            outer @ (EvalControl::BreakOuter(_) | EvalControl::ContinueOuter(_)) => {
                return Ok(outer.leave_loop());
            }
        }
    }
}

/// Shares iterator-interface detection between foreach and iterator builtins.
pub(in crate::interpreter) fn eval_foreach_object_is_a(
    object: RuntimeCellHandle,
    target: &str,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    dynamic_object_is_a(object, target, false, context, values)?
        .map_or_else(|| values.object_is_a(object, target, false), Ok)
}
