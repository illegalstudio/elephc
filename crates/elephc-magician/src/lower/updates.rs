//! Purpose:
//! Builds the read-then-write forms a fragment can spell as expressions: increments,
//! compound and `??=` assignments, chained writes, and destructuring.
//!
//! Called from:
//! - Statement and expression lowering of runtime writes.
//!
//! Key details:
//! - Every form is a short statement sequence over hidden locals followed by a result, so
//!   the interpreter's ordinary reads and writes keep PHP's rules for each kind of target.
//! - Computed receivers and keys are evaluated once, into hidden locals, in written order.
//! - A hidden local starts with a NUL byte, which no PHP variable name can contain.

use std::sync::atomic::{AtomicU64, Ordering};

use elephc_chopper::syntax::parser::ast::{Expr, ExprKind, RuntimeListEntry, RuntimeListTarget};

use crate::eval_ir::{EvalBinOp, EvalConst, EvalExpr, EvalStmt};

use super::{Scope, local_name, lower_expression, writes};

/// Distinguishes the hidden locals of every write lowered by this process.
static NEXT_HIDDEN_LOCAL: AtomicU64 = AtomicU64::new(0);

/// The statements and hidden locals one write expression is built from.
#[derive(Default)]
pub(super) struct Update {
    body: Vec<EvalStmt>,
    temps: Vec<String>,
    /// Whether the target is written without having been read, so a key held for it has not
    /// reported its conversion yet.
    unread: bool,
}

impl Update {
    /// Evaluates `value` into a new hidden local and returns a read of it.
    pub(super) fn hold(&mut self, value: EvalExpr) -> EvalExpr {
        let name = next_hidden_name(self.unread);
        self.temps.push(name.clone());
        self.body.push(EvalStmt::StoreVar { name: name.clone(), value });
        EvalExpr::LoadVar(name)
    }

    /// Evaluates the computed parts of a target once, so it can be read and then written.
    pub(super) fn stabilize(&mut self, target: EvalExpr) -> EvalExpr {
        match target {
            EvalExpr::AtLine { line, keep, value } => {
                EvalExpr::AtLine { line, keep, value: Box::new(self.stabilize(*value)) }
            }
            EvalExpr::ArrayGet { array, index } => {
                let array = Box::new(self.stabilize(*array));
                EvalExpr::ArrayGet { array, index: Box::new(self.once(*index)) }
            }
            EvalExpr::PropertyGet { object, property } => {
                EvalExpr::PropertyGet { object: Box::new(self.receiver(*object)), property }
            }
            EvalExpr::DynamicPropertyGet { object, property } => {
                let object = Box::new(self.receiver(*object));
                EvalExpr::DynamicPropertyGet { object, property: Box::new(self.once(*property)) }
            }
            EvalExpr::DynamicStaticPropertyGet { class_name, property } => {
                EvalExpr::DynamicStaticPropertyGet { class_name: Box::new(self.once(*class_name)), property }
            }
            EvalExpr::DynamicStaticPropertyNameGet { class_name, property } => {
                let class_name = Box::new(self.once(*class_name));
                EvalExpr::DynamicStaticPropertyNameGet { class_name, property: Box::new(self.once(*property)) }
            }
            EvalExpr::LoadVar(name) => EvalExpr::LoadVar(name),
            EvalExpr::Global(name) => self.bind_global(*name),
            EvalExpr::StaticPropertyGet { class_name, property } => {
                EvalExpr::StaticPropertyGet { class_name, property }
            }
            other => self.hold(other),
        }
    }

    /// Fetches a property's receiver once: reading the target again would repeat `__get()`.
    fn receiver(&mut self, object: EvalExpr) -> EvalExpr {
        let object = self.stabilize(object);
        if is_php_variable(&object) { object } else { self.hold(object) }
    }

    /// Binds a new hidden local to a global variable and returns it as the target.
    pub(super) fn bind_global(&mut self, name: EvalExpr) -> EvalExpr {
        let local = next_hidden_name(self.unread);
        self.temps.push(local.clone());
        self.body.push(EvalStmt::BindGlobal { local: local.clone(), name });
        EvalExpr::LoadVar(local)
    }

    /// Holds the plain-variable keys of a stabilized target, once the right-hand side has run.
    ///
    /// PHP reads a variable used as a key when the write happens, so `$a[$i] += ($i = 1)`
    /// updates element 1; holding it then keeps the read and the write on one key.
    fn settle(&mut self, target: EvalExpr) -> EvalExpr {
        match target {
            EvalExpr::AtLine { line, keep, value } => {
                EvalExpr::AtLine { line, keep, value: Box::new(self.settle(*value)) }
            }
            EvalExpr::ArrayGet { array, index } => {
                let array = Box::new(self.settle(*array));
                EvalExpr::ArrayGet { array, index: Box::new(self.held_variable(*index)) }
            }
            EvalExpr::PropertyGet { object, property } => {
                EvalExpr::PropertyGet { object: Box::new(self.settle(*object)), property }
            }
            EvalExpr::DynamicPropertyGet { object, property } => {
                let object = Box::new(self.settle(*object));
                EvalExpr::DynamicPropertyGet { object, property: Box::new(self.held_variable(*property)) }
            }
            EvalExpr::DynamicStaticPropertyNameGet { class_name, property } => {
                EvalExpr::DynamicStaticPropertyNameGet { class_name, property: Box::new(self.held_variable(*property)) }
            }
            other => other,
        }
    }

    /// Holds a key that is still a PHP variable and keeps any other one.
    fn held_variable(&mut self, value: EvalExpr) -> EvalExpr {
        if is_php_variable(&value) { self.hold(value) } else { value }
    }

    /// Keeps a constant, a variable or an already hidden value as it is and holds anything else.
    fn once(&mut self, value: EvalExpr) -> EvalExpr {
        match value {
            value if is_php_variable(&value) => value,
            // A float key is held so that only its first use reports the truncation.
            EvalExpr::Const(constant) if !matches!(constant, EvalConst::Float(_)) => EvalExpr::Const(constant),
            EvalExpr::LoadVar(name) if name.starts_with('\0') => EvalExpr::LoadVar(name),
            other => self.hold(other),
        }
    }

    /// Appends the statement that stores `value` into `target`.
    pub(super) fn store(&mut self, target: EvalExpr, value: EvalExpr) -> Option<()> {
        self.body.push(store_stmt(target, value)?);
        Some(())
    }

    /// Marks the read just appended as the one feeding an update of an element.
    fn refuse_string_offset_read(&mut self, increment: bool) -> Option<()> {
        let read = Box::new(self.body.pop()?);
        self.body.push(EvalStmt::ElementUpdateRead { increment, read });
        Some(())
    }

    /// Makes the store just appended put a string offset's written byte into `result`.
    fn report_string_offset(&mut self, result: &EvalExpr) -> Option<()> {
        let EvalExpr::LoadVar(result) = result else { return None };
        let store = Box::new(self.body.pop()?);
        self.body.push(EvalStmt::StoreElementResult { result: result.clone(), store });
        Some(())
    }

    /// Appends the statement that appends `value` to `target`.
    pub(super) fn append(&mut self, target: EvalExpr, value: EvalExpr) -> Option<()> {
        self.body.push(match target {
            EvalExpr::LoadVar(name) => EvalStmt::ArrayAppendVar { name, value },
            target => writes::property_array_append_stmt(target, value).ok()?,
        });
        Some(())
    }

    /// Finishes the expression: run the statements, yield `result`, drop the hidden locals.
    pub(super) fn finish(self, result: EvalExpr) -> EvalExpr {
        EvalExpr::Sequence { body: self.body, result: Box::new(result), temps: self.temps }
    }
}

/// Returns whether `value` is a read of a variable, possibly carrying its source line.
fn is_php_variable(value: &EvalExpr) -> bool {
    match value {
        EvalExpr::AtLine { value, .. } => is_php_variable(value),
        EvalExpr::LoadVar(name) => !name.starts_with('\0'),
        _ => false,
    }
}

/// Returns a local name no PHP code can spell or collide with. `\0w` names a value held for a
/// target that is read, `\0p` one held for a target that is only written.
fn next_hidden_name(unread: bool) -> String {
    let kind = if unread { 'p' } else { 'w' };
    format!("\0{kind}{}", NEXT_HIDDEN_LOCAL.fetch_add(1, Ordering::Relaxed))
}

/// Reports whether a write target goes through `$GLOBALS`.
pub(super) fn reaches_globals(target: &EvalExpr) -> bool {
    match target {
        EvalExpr::Global(_) => true,
        EvalExpr::AtLine { value, .. } => reaches_globals(value),
        EvalExpr::ArrayGet { array, .. } => reaches_globals(array),
        EvalExpr::PropertyGet { object, .. } | EvalExpr::DynamicPropertyGet { object, .. } => {
            reaches_globals(object)
        }
        _ => false,
    }
}

/// Builds the statement that assigns a value to any writable target.
fn store_stmt(target: EvalExpr, value: EvalExpr) -> Option<EvalStmt> {
    Some(match target {
        EvalExpr::AtLine { value: target, .. } => return store_stmt(*target, value),
        EvalExpr::LoadVar(name) => EvalStmt::StoreVar { name, value },
        EvalExpr::ArrayGet { array, index } => match *array {
            EvalExpr::LoadVar(name) => EvalStmt::ArraySetVar { name, index: *index, value },
            array => writes::property_array_set_stmt(array, *index, None, value).ok()?,
        },
        target => writes::property_assignment_stmt(target, None, value).ok()?,
    })
}

/// `$target++` and friends as an expression: yields the old value, or the new one for `++$target`.
pub(super) fn increment(target: EvalExpr, increment: bool, prefix: bool) -> Option<EvalExpr> {
    let mut update = Update::default();
    let target = update.stabilize(target);
    let target = update.settle(target);
    update.on_property_container(target, |update, target| update.step(target, increment, prefix)).map(|result| update.finish(result))
}

impl Update {
    /// Appends the read, step and write of an increment and returns the value it yields.
    fn step(&mut self, target: EvalExpr, increment: bool, prefix: bool) -> Option<EvalExpr> {
    let update = self;
    let old = update.hold(target.clone());
    if is_element(&target) {
        update.refuse_string_offset_read(true)?;
    }
    let new = update.hold(old.clone());
    let EvalExpr::LoadVar(name) = &new else { return None };
    update.body.push(EvalStmt::IncDecVar { name: name.clone(), increment });
    let written = (prefix && is_property(&target)).then(|| target.clone());
    update.store(target, new.clone())?;
    if let Some(target) = written {
        update.yield_assigned(target, &new)?;
    }
    Some(if prefix { new } else { old })
    }

    /// Appends the read, operation and write of a compound assignment and returns its value.
    fn combine(&mut self, target: EvalExpr, op: Option<(EvalBinOp, EvalExpr)>, value: Option<EvalExpr>) -> Option<EvalExpr> {
        let value = match (op, value) {
            (Some((op, right)), _) => {
                EvalExpr::Binary { op, left: Box::new(target.clone()), right: Box::new(right) }
            }
            (None, value) => value?,
        };
        let result = self.hold(value);
        let element = is_element(&target);
        if element && !self.unread {
            self.refuse_string_offset_read(false)?;
        }
        let written = is_property(&target).then(|| target.clone());
        self.store(target, result.clone())?;
        if let Some(target) = written {
            self.yield_assigned(target, &result)?;
        }
        if element {
            self.report_string_offset(&result)?;
        }
        Some(result)
    }

    /// Replaces the held result of a property write with what the property now holds: a
    /// declared type may have converted the value, and the expression yields that one.
    fn yield_assigned(&mut self, target: EvalExpr, result: &EvalExpr) -> Option<()> {
        let EvalExpr::LoadVar(name) = result else { return None };
        let value = EvalExpr::AssignedValue { target: Box::new(target), value: Box::new(result.clone()) };
        self.body.push(EvalStmt::StoreVar { name: name.clone(), value });
        Some(())
    }

    /// Builds `apply` for a target, twice for an element of an object property: a property only
    /// `__get()` provides is read once, and the write then lands in that copy, as PHP does.
    fn on_property_container(
        &mut self, target: EvalExpr, apply: impl Fn(&mut Self, EvalExpr) -> Option<EvalExpr>,
    ) -> Option<EvalExpr> {
        if !is_element(&target) {
            return apply(self, target);
        }
        let Some((object, property)) = container_property(&target) else {
            return apply(self, target);
        };
        // The receiver is read once, so a getter earlier in the chain does not run again.
        let object = self.once(object);
        let local = next_hidden_name(self.unread);
        let result = next_hidden_name(self.unread);
        self.temps.push(local.clone());
        self.temps.push(result.clone());
        let copy = reroot(target.clone(), &EvalExpr::LoadVar(local.clone()));
        let target = reroot(target, &match &property {
            EvalExpr::Const(EvalConst::String(name)) => {
                EvalExpr::PropertyGet { object: Box::new(object.clone()), property: name.clone() }
            }
            name => EvalExpr::DynamicPropertyGet {
                object: Box::new(object.clone()), property: Box::new(name.clone()),
            },
        });
        let branch = |update: &mut Self, target: EvalExpr| {
            let outer = std::mem::take(&mut update.body);
            let value = apply(update, target);
            let mut body = std::mem::replace(&mut update.body, outer);
            body.push(EvalStmt::StoreVar { name: result.clone(), value: value? });
            Some(body)
        };
        let then_branch = branch(self, copy)?;
        let else_branch = branch(self, target)?;
        self.body.push(EvalStmt::If {
            condition: EvalExpr::OverloadedContainer {
                object: Box::new(object), property: Box::new(property), local,
            },
            then_branch,
            else_branch,
        });
        Some(EvalExpr::LoadVar(result))
    }
}

/// Returns the receiver and name of the property an element target is stored in.
pub(crate) fn container_property(target: &EvalExpr) -> Option<(EvalExpr, EvalExpr)> {
    match target {
        EvalExpr::AtLine { value, .. } => container_property(value),
        EvalExpr::ArrayGet { array, .. } => container_property(array),
        EvalExpr::PropertyGet { object, property } => {
            Some(((**object).clone(), EvalExpr::Const(EvalConst::String(property.clone()))))
        }
        EvalExpr::DynamicPropertyGet { object, property } => {
            Some(((**object).clone(), (**property).clone()))
        }
        _ => None,
    }
}

/// Returns `target` with the property its element chain starts on replaced by `root`.
pub(crate) fn reroot(target: EvalExpr, root: &EvalExpr) -> EvalExpr {
    match target {
        EvalExpr::AtLine { line, keep, value } => {
            EvalExpr::AtLine { line, keep, value: Box::new(reroot(*value, root)) }
        }
        EvalExpr::ArrayGet { array, index } => {
            EvalExpr::ArrayGet { array: Box::new(reroot(*array, root)), index }
        }
        _ => root.clone(),
    }
}

/// `$target = value`, `$target op= value` and `$target ??= value` as expressions.
pub(super) fn assignment(target: EvalExpr, op: Option<EvalBinOp>, value: EvalExpr) -> Option<EvalExpr> {
    let mut update = Update { unread: op.is_none(), ..Update::default() };
    let target = update.stabilize(target);
    let result = match op {
        Some(op) => {
            let right = update.hold(value);
            let target = update.settle(target);
            update.on_property_container(target, |update, target| {
                update.combine(target, Some((op, right.clone())), None)
            })?
        }
        None => update.combine(target, None, Some(value))?,
    };
    Some(update.finish(result))
}

/// Returns whether a write target is an instance or static property.
fn is_property(target: &EvalExpr) -> bool {
    match target {
        EvalExpr::AtLine { value, .. } => is_property(value),
        target => matches!(
            target,
            EvalExpr::PropertyGet { .. }
                | EvalExpr::DynamicPropertyGet { .. }
                | EvalExpr::StaticPropertyGet { .. }
                | EvalExpr::DynamicStaticPropertyGet { .. }
                | EvalExpr::DynamicStaticPropertyNameGet { .. }
        ),
    }
}

/// Returns whether a write target is an element, whose receiver may turn out to be a string.
fn is_element(target: &EvalExpr) -> bool {
    match target {
        EvalExpr::AtLine { value, .. } => is_element(value),
        target => matches!(target, EvalExpr::ArrayGet { .. }),
    }
}

/// `$target ??= value`: reads the target once, and evaluates the value only for a null read.
pub(super) fn coalesce_assignment(target: EvalExpr, value: EvalExpr) -> Option<EvalExpr> {
    let mut update = Update::default();
    let target = update.stabilize(target);
    let default = assignment(target.clone(), None, value)?;
    Some(update.finish(EvalExpr::NullCoalesce { value: Box::new(target), default: Box::new(default) }))
}

/// `$a[k] = &$source`: stores the source's reference cell itself, never a copy of it.
pub(super) fn reference_assignment(target: EvalExpr, source: EvalExpr) -> Option<EvalExpr> {
    let mut update = Update { unread: true, ..Update::default() };
    let target = update.stabilize(target);
    update.store(target, EvalExpr::ReferenceOf(Box::new(source)))?;
    Some(update.finish(EvalExpr::Const(EvalConst::Null)))
}

/// `unset()` of an element or property reached through `$GLOBALS`.
pub(super) fn unset_through_globals(target: EvalExpr) -> Option<EvalExpr> {
    let mut update = Update::default();
    let stmt = match update.stabilize(target) {
        EvalExpr::ArrayGet { array, index } => {
            EvalStmt::UnsetArrayElement { array: *array, index: *index }
        }
        EvalExpr::PropertyGet { object, property } => {
            EvalStmt::UnsetProperty { object: *object, property }
        }
        _ => return None,
    };
    update.body.push(stmt);
    Some(update.finish(EvalExpr::Const(EvalConst::Null)))
}

/// Computes a referenced place's receivers and keys once, ahead of the statement using it.
///
/// Appends the setup to `statements` and returns the stable place with the hidden locals to
/// drop afterwards. The statement stays on the ordinary statement path, so `return`, `break`
/// and `continue` leave it as they leave any other.
pub(super) fn stable_place(
    place: EvalExpr, statements: &mut Vec<EvalStmt>,
) -> (EvalExpr, Vec<EvalStmt>) {
    let mut update = Update::default();
    let place = update.stabilize(place);
    // The statement keeps the place it started on, even when its body changes a key variable.
    let place = update.settle(place);
    statements.append(&mut update.body);
    let cleanup = update.temps.into_iter().rev().map(|name| EvalStmt::UnsetVar { name }).collect();
    (place, cleanup)
}

/// `$target[] = value` as an expression.
pub(super) fn append_expression(target: EvalExpr, value: EvalExpr) -> Option<EvalExpr> {
    let mut update = Update::default();
    let target = update.stabilize(target);
    let result = update.hold(value);
    update.append(target, result.clone())?;
    Some(update.finish(result))
}

/// `[...] = value`: fetches each element in written order and stores it.
pub(super) fn destructure(scope: &Scope<'_>, entries: Vec<RuntimeListEntry>, value: Expr) -> Option<EvalExpr> {
    let mut update = Update::default();
    // A `foreach` pattern reads the loop's own hidden variable.
    let value = match value.kind {
        ExprKind::Variable(ref name) if elephc_chopper::syntax::names::is_generated_local_name(name) => {
            EvalExpr::LoadVar(hidden_loop_name(name))
        }
        _ if binds_references(&entries) => lower_expression(scope, value)?,
        _ => super::lower_value(scope, value)?,
    };
    // A by-reference pattern binds into the written source itself, never into a copy.
    let source = if binds_references(&entries) {
        let place = update.stabilize(value);
        update.settle(place)
    } else {
        update.hold(value)
    };
    destructure_into(scope, &mut update, entries, source.clone())?;
    Some(update.finish(source))
}

/// Stores the elements of one pattern level taken from a held source.
fn destructure_into(
    scope: &Scope<'_>, update: &mut Update, entries: Vec<RuntimeListEntry>, source: EvalExpr,
) -> Option<()> {
    for (position, entry) in entries.into_iter().enumerate() {
        let Some(target) = entry.target else { continue };
        let key = match entry.key {
            Some(key) => {
                let key = lower_expression(scope, key)?;
                update.once(key)
            }
            None => EvalExpr::Const(EvalConst::Int(i64::try_from(position).ok()?)),
        };
        let element = EvalExpr::ListElement { source: Box::new(source.clone()), key: Box::new(key.clone()) };
        let place = || EvalExpr::ArrayGet { array: Box::new(source.clone()), index: Box::new(key.clone()) };
        match target {
            RuntimeListTarget::Value(target) => {
                let target = lower_target(scope, target)?;
                update.store(target, element)?;
            }
            RuntimeListTarget::Append(base) => {
                let base = lower_target(scope, base)?;
                update.append(base, element)?;
            }
            RuntimeListTarget::Nested(entries) => {
                let nested = if binds_references(&entries) { place() } else { update.hold(element) };
                destructure_into(scope, update, entries, nested)?;
            }
            RuntimeListTarget::Reference(target) => match lower_target(scope, target)? {
                EvalExpr::LoadVar(name) => {
                    update.body.push(EvalStmt::BindLocalReference { name, source: place() });
                }
                target => update.store(target, EvalExpr::ReferenceOf(Box::new(place())))?,
            },
        }
    }
    Some(())
}

/// Reports whether any position of a pattern, at any depth, takes a reference.
fn binds_references(entries: &[RuntimeListEntry]) -> bool {
    entries.iter().any(|entry| match &entry.target {
        Some(RuntimeListTarget::Reference(_)) => true,
        Some(RuntimeListTarget::Nested(entries)) => binds_references(entries),
        _ => false,
    })
}

/// Lowers the destination of a destructured element.
fn lower_target(scope: &Scope<'_>, target: Expr) -> Option<EvalExpr> {
    match target.kind {
        ExprKind::Variable(name) => local_name(name).map(EvalExpr::LoadVar),
        _ => lower_expression(scope, target),
    }
}

/// Renames the parser's loop temporary so that PHP code cannot see or collide with it.
pub(super) fn hidden_loop_name(generated: &str) -> String {
    format!("\0{generated}")
}
