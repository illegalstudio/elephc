//! Purpose:
//! Rejects `static::m()` and `static::m(...)` when the called class has no body for `m`.
//!
//! Called from:
//! - `crate::ir_lower::expr::static_method_calls::lower_static_method_call_bound()`.
//! - `crate::ir_lower::expr::scoped_values` for first-class callable creation.
//! - `crate::ir_lower::expr::private_late_static_calls` for the shared message and dispatch.
//!
//! Key details:
//! - An abstract static method leaves an empty static-vtable slot in every class that inherits
//!   it unimplemented. php-src raises `Error` for such a call instead of running it.
//! - The check precedes the arguments, as php-src's method lookup does.
//! - An eval-declared called class runs with its native parent's class id, so the check reads
//!   the id through `LoadCalledClassId`'s native-only form and leaves that call to eval.

use super::*;

/// Throws php-src's "Cannot call abstract method" `Error` when the called class of a
/// `static::method` lookup inherits an abstract static `method`.
///
/// Emits nothing when the receiver is not `static`, when every class of the lexical class's
/// tree implements the method, or when the caller has `$this`: an object's class is never
/// abstract. Lowering continues in the block that every other called class reaches.
pub(super) fn emit_abstract_late_static_guard(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    method: &str,
    span: Span,
) {
    if !matches!(receiver, StaticReceiver::Static) || ctx.local_slots.contains_key("this") {
        return;
    }
    let Some(scope) = ctx.current_class.clone() else {
        return;
    };
    let groups = abstract_called_classes(ctx, &scope, method);
    if groups.is_empty() {
        return;
    }
    let called_class_id = ctx.emit_value(
        Op::LoadCalledClassId,
        Vec::new(),
        Some(Immediate::Bool(true)),
        PhpType::Int,
        Op::LoadCalledClassId.default_effects(),
        Some(span),
    );
    let mut arms = Vec::with_capacity(groups.len());
    for (message, class_ids) in groups {
        let block = ctx.builder.create_named_block("abstract_static.throw", Vec::new());
        branch_on_called_class(ctx, called_class_id, &class_ids, block, "abstract_static.skip", span);
        arms.push((block, message));
    }
    let initialized = ctx.initialized_slots_snapshot();
    let resume = ctx.builder.create_named_block("abstract_static.resume", Vec::new());
    branch_to(ctx, resume);
    for (block, message) in arms {
        ctx.builder.position_at_end(block);
        ctx.restore_initialized_slots(initialized.clone());
        crate::ir_lower::stmt::lower_throw_access_error(ctx, &message, span);
    }
    ctx.builder.position_at_end(resume);
    ctx.restore_initialized_slots(initialized);
}

/// Branches to `target` when the called class is one of `class_ids`, and leaves the builder in
/// the block that every other called class reaches.
pub(super) fn branch_on_called_class(
    ctx: &mut LoweringContext<'_, '_>,
    called_class_id: LoweredValue,
    class_ids: &[u64],
    target: BlockId,
    skip_name: &str,
    span: Span,
) {
    for class_id in class_ids {
        let class_id_value = ctx.emit_value(
            Op::ConstI64,
            Vec::new(),
            Some(Immediate::I64(*class_id as i64)),
            PhpType::Int,
            Op::ConstI64.default_effects(),
            Some(span),
        );
        let is_called_class = ctx.emit_value(
            Op::ICmp,
            vec![called_class_id.value, class_id_value.value],
            Some(Immediate::CmpPredicate(CmpPredicate::Eq)),
            PhpType::Bool,
            Op::ICmp.default_effects(),
            Some(span),
        );
        let skip = ctx.builder.create_named_block(skip_name, Vec::new());
        ctx.builder.terminate(Terminator::CondBr {
            cond: is_called_class.value,
            then_target: target,
            then_args: Vec::new(),
            else_target: skip,
            else_args: Vec::new(),
        });
        ctx.builder.position_at_end(skip);
    }
}

/// Returns php-src's message for a call that reached the abstract `method` of `class_name`,
/// with the method spelled as its declaration spells it.
pub(super) fn abstract_method_message(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    method: &str,
) -> String {
    let key = php_symbol_key(method);
    let (owner, name) = declared_abstract_method(ctx, class_name, &key)
        .unwrap_or_else(|| (class_name.to_string(), method.to_string()));
    format!("Cannot call abstract method {owner}::{name}()")
}

/// Finds the class or interface that declares the method `class_name` records under `key`, and
/// the declared spelling. A class that leaves an interface's method unimplemented records the
/// method as its own but has no declaration of it, so its interfaces are searched next.
fn declared_abstract_method(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    key: &str,
) -> Option<(String, String)> {
    let spelling = |decls: &[crate::parser::ast::ClassMethod]| {
        decls.iter().find(|decl| php_symbol_key(&decl.name) == key).map(|decl| decl.name.clone())
    };
    let info = ctx.classes.get(class_name)?;
    if let Some(name) = spelling(&info.method_decls) {
        return Some((class_name.to_string(), name));
    }
    info.interfaces.iter().find_map(|interface| {
        let interface_info = ctx.interfaces.get(interface)?;
        let owner = interface_info
            .static_method_declaring_interfaces
            .get(key)
            .or_else(|| interface_info.method_declaring_interfaces.get(key))?;
        let name = spelling(&ctx.interfaces.get(owner)?.method_decls)?;
        Some((owner.clone(), name))
    })
}

/// Groups the classes from `scope` down that inherit an abstract static `method` by the message
/// php-src raises for them, in class-id order for deterministic output.
fn abstract_called_classes(
    ctx: &LoweringContext<'_, '_>,
    scope: &str,
    method: &str,
) -> Vec<(String, Vec<u64>)> {
    let key = php_symbol_key(method);
    let mut classes = ctx
        .classes
        .iter()
        .filter(|(name, info)| {
            info.abstract_static_methods.contains(&key)
                && is_same_or_descendant_class(ctx, name, scope)
        })
        .collect::<Vec<_>>();
    classes.sort_by_key(|(_, info)| info.class_id);
    let mut groups: Vec<(String, Vec<u64>)> = Vec::new();
    for (name, info) in classes {
        let declaring = info.static_method_declaring_classes.get(&key).unwrap_or(name);
        let message = abstract_method_message(ctx, declaring, method);
        match groups.iter_mut().find(|(existing, _)| *existing == message) {
            Some((_, class_ids)) => class_ids.push(info.class_id),
            None => groups.push((message, vec![info.class_id])),
        }
    }
    groups
}
