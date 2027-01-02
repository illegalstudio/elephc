//! Purpose:
//! Resolves a runtime callable that names no declared method through `__call()` or
//! `__callStatic()`.
//!
//! Called from:
//! - The miss path of every runtime callable selector in the parent callable lowerer.
//! - `crate::codegen::lower_inst::builtins::member_queries::lower_is_callable()`, after the
//!   runtime lookup.
//!
//! Key details:
//! - `__elephc_magic_callable()` (`crate::magic_callable_prelude`) decides and builds the closure;
//!   a program without it has no class with such a method, and takes the miss path directly.
//! - `__callStatic()` does not answer for an instance method the calling class can access. The
//!   list of those is a literal computed for the calling class; a shared selector has no class of
//!   its own and replays its caller's (`FunctionContext::shared_selector_scope`).
//! - The helper is ordinary PHP: its boxed result is owned or borrowed according to the return
//!   status register, which is normalized before the descriptor is taken out of the box.

use super::*;

/// Returns whether the module can answer an undeclared method at run time.
pub(super) fn available(ctx: &FunctionContext<'_>) -> bool {
    has_function(ctx, crate::magic_callable_prelude::HELPER)
}

/// Returns whether the module kept the injected function `name`.
fn has_function(ctx: &FunctionContext<'_>, name: &str) -> bool {
    ctx.module.functions.iter().any(|function| function.name == name)
}

/// Returns the class whose access rules apply to a callable resolved here.
fn scope<'a>(ctx: &'a FunctionContext<'_>) -> Option<&'a str> {
    ctx.shared_selector_scope.as_deref().or_else(|| ctx.lexical_class())
}

/// Returns the calling class when it changes what `__callStatic()` answers for.
///
/// A shared selector is requested once for all the other callers.
pub(super) fn deciding_scope(ctx: &FunctionContext<'_>) -> Option<String> {
    let class = scope(ctx).filter(|_| available(ctx))?;
    (refused_names(ctx, Some(class)) != refused_names(ctx, None)).then(|| class.to_string())
}

/// Lists, as `;class::method;` entries, the instance methods `scope` can access in the classes
/// that have `__callStatic()`.
fn refused_names(ctx: &FunctionContext<'_>, scope: Option<&str>) -> String {
    let infos = &ctx.module.class_infos;
    let mut names = std::collections::BTreeSet::new();
    for (class, info) in infos.iter().filter(|(_, info)| info.static_methods.contains_key("__callstatic")) {
        let mut seen = std::collections::HashSet::new();
        let mut current = Some((class.as_str(), info));
        while let Some((holder, held)) = current {
            for method in held.methods.keys().filter(|method| !held.static_methods.contains_key(*method)) {
                if !seen.insert(method.as_str()) {
                    continue;
                }
                let declaring = held.method_declaring_classes.get(method).map_or(holder, String::as_str);
                if scope::method_visible_from(ctx, held.method_visibilities.get(method), declaring, method, false, scope) {
                    names.insert(format!(";{class}::{method};"));
                    if let Some(visible) = info.php_name.as_ref().filter(|_| info.owns_php_name) {
                        names.insert(format!(";{visible}::{method};"));
                    }
                }
            }
            seen.extend(held.static_methods.keys().map(String::as_str));
            current = held.parent.as_deref().and_then(|parent| infos.get(parent).map(|info| (parent, info)));
        }
    }
    names.into_iter().collect()
}

/// Turns a true `is_callable()` verdict in the integer result register into false when `value`
/// names, without an object, an instance method the calling class can access.
pub(in crate::codegen) fn emit_refused_is_callable(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<()> {
    if !has_function(ctx, crate::magic_callable_prelude::REFUSES) {
        return Ok(());
    }
    let refused = refused_names(ctx, scope(ctx));
    if refused.is_empty() {
        return Ok(());
    }
    let result = abi::int_result_reg(ctx.emitter);
    let done = ctx.next_label("is_callable_refusal_done");
    ctx.emitter.comment("is_callable: __callStatic() does not answer for an instance method");
    abi::emit_branch_if_int_result_zero(ctx.emitter, &done);
    let boxed_here = emit_push_boxed(ctx, value)?;
    emit_refused_argument(ctx, 1, &refused);
    abi::emit_call_label(ctx.emitter, &function_symbol(crate::magic_callable_prelude::REFUSES));
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("eor x0, x0, #1");                          // a refused name is not callable
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("xor rax, 1");                              // a refused name is not callable
        }
    }
    if boxed_here {
        abi::emit_push_reg(ctx.emitter, result);
        abi::emit_load_temporary_stack_slot(ctx.emitter, result, 16);
        abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
        abi::emit_pop_reg(ctx.emitter, result);
    }
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    ctx.emitter.label(&done);
    Ok(())
}

/// Boxes `value` when it is not boxed yet, pushes the box and passes it as the first argument.
///
/// Returns whether this site made the box, and so releases it.
fn emit_push_boxed(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<bool> {
    let result = abi::int_result_reg(ctx.emitter);
    let ty = ctx.load_value_to_result(value)?;
    let boxed_here = !matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::DeclaredCallable | PhpType::Union(_));
    emit_box_current_value_as_mixed(ctx.emitter, &ty);
    abi::emit_push_reg(ctx.emitter, result);
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 0), result);
    Ok(boxed_here)
}

/// Passes the list of refused names in the two argument registers from `index` on.
fn emit_refused_argument(ctx: &mut FunctionContext<'_>, index: usize, refused: &str) {
    let target = ctx.emitter.target;
    let (label, length) = ctx.data.add_string(refused.as_bytes());
    abi::emit_symbol_address(ctx.emitter, abi::int_arg_reg_name(target, index), &label);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, index + 1), length as i64);
}

/// Leaves an owned descriptor for `callable` in the integer result register, or branches to `miss`.
///
/// `open` marks `$f(...)`, whose signature reflection reports differently from
/// `Closure::fromCallable()`. The temporary stack is as the caller left it on both exits. The
/// module must have the helper ([`available`]).
pub(super) fn emit_descriptor_or_branch(
    ctx: &mut FunctionContext<'_>,
    callable: ValueId,
    open: bool,
    miss: &str,
) -> Result<()> {
    let target = ctx.emitter.target;
    let result = abi::int_result_reg(ctx.emitter);
    let refused_list = refused_names(ctx, scope(ctx));
    ctx.emitter.comment("ask __call()/__callStatic() for an undeclared method");
    let boxed_here = emit_push_boxed(ctx, callable)?;
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 1), i64::from(open));
    emit_refused_argument(ctx, 2, &refused_list);
    abi::emit_call_label(ctx.emitter, &function_symbol(crate::magic_callable_prelude::HELPER));

    // -- own the boxed answer, whichever return path produced it --
    let owned = ctx.next_label("magic_callable_owned");
    abi::emit_branch_if_php_return_owned(ctx.emitter, &owned);
    abi::emit_push_reg(ctx.emitter, result);
    abi::emit_call_label(ctx.emitter, "__rt_incref");
    abi::emit_pop_reg(ctx.emitter, result);
    ctx.emitter.label(&owned);
    abi::emit_push_reg(ctx.emitter, result);

    // -- take the closure out of the box; null means the class has no such method --
    let refused = ctx.next_label("magic_callable_refused");
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    match target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp x0, #{}", MIXED_TAG_CALLABLE)); // did the helper build a closure?
            ctx.emitter.instruction(&format!("b.ne {refused}"));                // null keeps the caller's not-callable path
            ctx.emitter.instruction("mov x0, x1");                              // take the closure descriptor out of the box
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp rax, {}", MIXED_TAG_CALLABLE)); // did the helper build a closure?
            ctx.emitter.instruction(&format!("jne {refused}"));                 // null keeps the caller's not-callable path
            ctx.emitter.instruction("mov rax, rdi");                            // take the closure descriptor out of the box
        }
    }
    callable_descriptor::emit_retain_current_descriptor(ctx.emitter);
    emit_release_boxes(ctx, boxed_here, true);
    let done = ctx.next_label("magic_callable_done");
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&refused);
    emit_release_boxes(ctx, boxed_here, false);
    abi::emit_jump(ctx.emitter, miss);
    ctx.emitter.label(&done);
    Ok(())
}

/// Leaves an owned descriptor for `callable` and jumps to `done`, or falls through on a miss.
pub(super) fn emit_descriptor_or_continue(
    ctx: &mut FunctionContext<'_>,
    callable: ValueId,
    open: bool,
    done: &str,
) -> Result<()> {
    if !available(ctx) {
        return Ok(());
    }
    let refused = ctx.next_label("magic_callable_miss");
    emit_descriptor_or_branch(ctx, callable, open, &refused)?;
    abi::emit_jump(ctx.emitter, done);
    ctx.emitter.label(&refused);
    Ok(())
}

/// Invokes what answers for `callable` and jumps to `done`, or falls through on a miss.
pub(super) fn emit_invocation_or_continue(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    callable: ValueId,
    arguments: ValueId,
    op_name: &str,
    done: &str,
) -> Result<()> {
    if !available(ctx) {
        return Ok(());
    }
    let refused = ctx.next_label("magic_callable_miss");
    emit_descriptor_or_branch(ctx, callable, true, &refused)?;
    let descriptor = abi::nested_call_reg(ctx.emitter);
    abi::emit_reg_move(ctx.emitter, descriptor, abi::int_result_reg(ctx.emitter));
    emit_descriptor_reg_invoker_call_with_mixed_arg(ctx, inst, descriptor, arguments, op_name, true)?;
    abi::emit_jump(ctx.emitter, done);
    ctx.emitter.label(&refused);
    Ok(())
}

/// Releases the helper's answer and, when this site made it, the box around the callable.
///
/// Both are on the temporary stack, the answer on top; `keep_result` preserves the integer result.
fn emit_release_boxes(ctx: &mut FunctionContext<'_>, boxed_here: bool, keep_result: bool) {
    let result = abi::int_result_reg(ctx.emitter);
    let offset = if keep_result {
        abi::emit_push_reg(ctx.emitter, result);
        16
    } else {
        0
    };
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, offset);
    abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    if boxed_here {
        abi::emit_load_temporary_stack_slot(ctx.emitter, result, offset + 16);
        abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    }
    if keep_result {
        abi::emit_pop_reg(ctx.emitter, result);
    }
    abi::emit_release_temporary_stack(ctx.emitter, 32);
}
