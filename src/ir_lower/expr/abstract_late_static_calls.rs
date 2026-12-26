//! Purpose:
//! Rejects static calls and `X::m(...)` when the class the receiver selects has no body for `m`:
//! per called class for `static::`, always for a named class, `self::` and `parent::`.
//!
//! Called from:
//! - `crate::ir_lower::expr::static_method_calls::lower_static_method_call_bound()`.
//! - `crate::ir_lower::expr::static_method_calls::lower_static_method_descriptor_call()` and
//!   `crate::ir_lower::expr::descriptor_calls` for literal callable arrays.
//! - `crate::ir_lower::expr::scoped_values` for first-class callable creation.
//! - `crate::ir_lower::expr::abstract_static_callbacks` for callbacks of builtins.
//! - `crate::ir_lower::expr::private_late_static_calls` for the shared message and dispatch.
//!
//! Key details:
//! - An abstract static method leaves an empty static-vtable slot in every class that inherits
//!   it unimplemented. php-src raises `Error` for such a call instead of running it.
//! - A statically bound receiver would name the missing body's symbol, which cannot link, so
//!   its call is replaced by the throw instead of being guarded.
//! - The check precedes the arguments, as php-src's method lookup does.
//! - An eval-declared called class runs with its native parent's class id, so the check reads
//!   the id through `LoadCalledClassId`'s native-only form and leaves that call to eval.

use super::*;

/// What names the abstract method, which decides php-src's message for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AbstractMethodUse {
    /// A call, or the creation of a callable: names the declaring class.
    Call,
    /// A builtin's callback: the reason in its `TypeError`, naming the class the callback selects.
    Callback,
}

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
    emit_abstract_late_static_throws(ctx, receiver, method, AbstractMethodUse::Call, span, |ctx, message| {
        crate::ir_lower::stmt::lower_throw_access_error(ctx, message, span);
    });
}

/// Emits the called-class check of [`emit_abstract_late_static_guard`], with `throw` lowering
/// the rejection of each group of called classes from php-src's message for it.
pub(super) fn emit_abstract_late_static_throws(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    method: &str,
    method_use: AbstractMethodUse,
    span: Span,
    mut throw: impl FnMut(&mut LoweringContext<'_, '_>, &str),
) {
    if !matches!(receiver, StaticReceiver::Static) || ctx.local_slots.contains_key("this") {
        return;
    }
    let Some(scope) = ctx.current_class.clone() else {
        return;
    };
    let groups = abstract_called_classes(ctx, &scope, method, method_use);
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
        throw(ctx, &message);
    }
    ctx.builder.position_at_end(resume);
    ctx.restore_initialized_slots(initialized);
}

/// Throws php-src's "Cannot call abstract method" `Error` in place of a call or callable whose
/// statically bound receiver leaves `method` abstract, and returns a placeholder of `php_type`.
///
/// Returns `None`, having emitted nothing, when the method has a body or `static` decides.
pub(super) fn lower_abstract_bound_throw(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    method: &str,
    php_type: PhpType,
    span: Span,
) -> Option<LoweredValue> {
    let message = abstract_bound_method_message(ctx, receiver, method, AbstractMethodUse::Call)?;
    Some(crate::ir_lower::stmt::lower_throw_access_error_expr_as(ctx, &message, span, php_type))
}

/// Returns php-src's message when a named class, `self::` or `parent::` selects a class that
/// leaves the static `method` abstract. The object a caller may have does not matter: these
/// receivers never dispatch on it.
pub(super) fn abstract_bound_method_message(
    ctx: &LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    method: &str,
    method_use: AbstractMethodUse,
) -> Option<String> {
    if matches!(receiver, StaticReceiver::Static) {
        return None;
    }
    let class_name = static_receiver_class_name(ctx, receiver)?;
    let info = ctx.classes.get(&class_name)?;
    let key = php_symbol_key(method);
    info.abstract_static_methods
        .contains(&key)
        .then(|| inherited_abstract_method_message(ctx, &class_name, info, method, method_use))
}

/// Lists every abstract static method each class declares or inherits, as class name, folded
/// method name and php-src's message, in class-id and name order for deterministic output.
pub(super) fn declared_class_abstract_methods(
    ctx: &LoweringContext<'_, '_>,
    method_use: AbstractMethodUse,
) -> Vec<(String, String, String)> {
    let mut classes = ctx
        .classes
        .iter()
        .filter(|(_, info)| !info.abstract_static_methods.is_empty())
        .collect::<Vec<_>>();
    classes.sort_by_key(|(_, info)| info.class_id);
    let mut methods = Vec::new();
    for (name, info) in classes {
        let mut keys = info.abstract_static_methods.iter().collect::<Vec<_>>();
        keys.sort();
        for key in keys {
            let message = inherited_abstract_method_message(ctx, name, info, key, method_use);
            methods.push((name.clone(), key.clone(), message));
        }
    }
    methods
}

/// Returns php-src's message for a use of the abstract `method` that `class_name` inherits.
fn inherited_abstract_method_message(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    info: &crate::types::ClassInfo,
    method: &str,
    method_use: AbstractMethodUse,
) -> String {
    let declaring = info
        .static_method_declaring_classes
        .get(&php_symbol_key(method))
        .map_or(class_name, String::as_str);
    match method_use {
        AbstractMethodUse::Call => abstract_method_message(ctx, declaring, method),
        AbstractMethodUse::Callback => {
            let (_, name) = abstract_method_declaration(ctx, declaring, method);
            format!("cannot call abstract method {class_name}::{name}()")
        }
    }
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
    let (owner, name) = abstract_method_declaration(ctx, class_name, method);
    format!("Cannot call abstract method {owner}::{name}()")
}

/// Returns the class or interface that declares the abstract `method` of `class_name`, and its
/// declared spelling, falling back to the names given.
fn abstract_method_declaration(
    ctx: &LoweringContext<'_, '_>,
    class_name: &str,
    method: &str,
) -> (String, String) {
    declared_abstract_method(ctx, class_name, &php_symbol_key(method))
        .unwrap_or_else(|| (class_name.to_string(), method.to_string()))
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
    method_use: AbstractMethodUse,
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
        let message = inherited_abstract_method_message(ctx, name, info, method, method_use);
        match groups.iter_mut().find(|(existing, _)| *existing == message) {
            Some((_, class_ids)) => class_ids.push(info.class_id),
            None => groups.push((message, vec![info.class_id])),
        }
    }
    groups
}
