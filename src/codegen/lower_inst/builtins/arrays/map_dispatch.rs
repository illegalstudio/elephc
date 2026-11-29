//! Purpose:
//! Array map target selection and callback descriptor dispatch.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::arrays`.
//!
//! Key details:
//! - Preserves callback ABI, target parity, array storage, and ownership contracts.

use super::*;

/// Destination shape an `array_map()` lowering builds.
///
/// php-src's single-array `array_map()` PRESERVES string keys, so an associative source must
/// rebuild a hash rather than a list. The two shapes share every callback-resolution path and
/// differ only in which runtime helper receives the resolved callback.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ArrayMapTarget {
    /// Indexed source: the `__rt_array_map*` helpers build a list.
    Indexed,
    /// Associative source: `__rt_hash_map` rebuilds a hash under the source keys.
    Hash,
    /// Boxed PHP array: runtime storage selects traversal and every callback input is Mixed.
    Boxed,
}

/// Lowers `array_map()` through the callback runtime helper matching the callback result type.
///
/// Associative sources take the `__rt_hash_map` path, which walks the source hash and reuses
/// each entry's key; indexed sources keep the existing list-building helpers. Callback
/// resolution — descriptor, runtime string name, callable array, or a statically bound function
/// — is identical for both and is shared verbatim.
pub(crate) fn lower_array_map(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::super::ensure_arg_count(inst, "array_map", 2)?;
    let callback = expect_operand(inst, 0)?;
    let array = expect_operand(inst, 1)?;
    if ctx.value_php_type(callback)?.codegen_repr() == PhpType::Void {
        return boxed_map_callback::lower_array_map_identity(ctx, inst, array);
    }
    let source_ty = ctx.value_php_type(array)?.codegen_repr();
    let (elem_ty, target) = if source_ty == PhpType::Mixed {
        (PhpType::Mixed, ArrayMapTarget::Boxed)
    } else if matches!(source_ty, PhpType::AssocArray { .. }) {
        (
            hash_map_source_value_type(&source_ty)?,
            ArrayMapTarget::Hash,
        )
    } else {
        (
            array_map_callback_array_element_type(ctx.value_php_type(array)?)?,
            ArrayMapTarget::Indexed,
        )
    };
    if target == ArrayMapTarget::Boxed {
        // PHP accepts any value for `($array)` at compile time and raises its run-time
        // `Argument #2 ($array) must be of type array, <type> given` TypeError. The boxed
        // helper only answers a bare zero for invalid input, so name the actual payload kind
        // here, where the box is still addressable, before the helper consumes it.
        let holder = abi::int_arg_reg_name(ctx.emitter.target, 1);
        ctx.load_value_to_reg(array, holder)?;
        super::mixed_array_argument_guard::emit_mixed_array_argument_guard(
            ctx, "array_map", "#2 ($array)", holder,
        )?;
    }
    match ctx.value_php_type(callback)?.codegen_repr() {
        PhpType::Mixed => {
            return boxed_map_callback::lower_array_map_mixed_callback(
                ctx, inst, callback, array, &elem_ty, target,
            );
        }
        PhpType::Callable => {
            let callback_elem_ty = array_map_descriptor_callback_result_element_type(inst)?;
            let result_elem_ty = array_map_result_element_type(inst, &callback_elem_ty)?;
            return lower_array_map_descriptor_callback(
                ctx,
                inst,
                callback,
                array,
                &elem_ty,
                &callback_elem_ty,
                &result_elem_ty,
                target,
            );
        }
        PhpType::Str => {
            // The same narrowed element type every other arm uses. A callback named by string
            // binds through a descriptor whose result arrives boxed, but the wrapper casts that
            // box to the declared return type before the runtime helper sees it — so there is no
            // reason for this arm alone to force `Mixed`, and forcing it cost `array_map('label',
            // …)` the `array<string>` that `function label(int $n): string` plainly promises.
            //
            // The narrowing set is `Int`/`Bool`/`Str` and nothing else, so anything the wrapper
            // cannot cast still arrives here as `Mixed` and lowers exactly as it did.
            let callback_elem_ty = array_map_descriptor_callback_result_element_type(inst)?;
            let result_elem_ty = array_map_result_element_type(inst, &callback_elem_ty)?;
            lower_runtime_string_descriptor_callback(
                ctx,
                callback,
                Some(&PhpType::Array(Box::new(elem_ty.clone()))),
                vec![elem_ty.clone()],
                callback_elem_ty.clone(),
                super::super::super::instruction_strict_php_profile(inst),
                "array_map",
                |ctx, wrapper_label, env_bytes| {
                    let callback_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
                    let array_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 1);
                    let env_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 2);
                    abi::emit_symbol_address(ctx.emitter, callback_arg_reg, wrapper_label);
                    ctx.load_value_to_reg(array, array_arg_reg)?;
                    load_static_callback_env_arg(ctx, env_arg_reg, env_bytes);
                    emit_array_map_runtime_call(ctx, &callback_elem_ty, env_bytes, target)?;
                    Ok(())
                },
            )?;
            finish_array_map_result(ctx, inst, target, &callback_elem_ty, &result_elem_ty)?;
            store_if_result(ctx, inst)?;
            return Ok(());
        }
        PhpType::Array(elem) if matches!(elem.codegen_repr(), PhpType::Mixed | PhpType::Str) => {
            let callback_elem_ty = array_map_descriptor_callback_result_element_type(inst)?;
            let result_elem_ty = array_map_result_element_type(inst, &callback_elem_ty)?;
            return lower_array_map_callable_array_descriptor_callback(
                ctx,
                inst,
                callback,
                array,
                &elem_ty,
                &callback_elem_ty,
                &result_elem_ty,
                target,
            );
        }
        _ => {}
    }
    if descriptor_callback_local_without_same_block_store(ctx, callback)? {
        let callback_elem_ty = array_map_descriptor_callback_result_element_type(inst)?;
        let result_elem_ty = array_map_result_element_type(inst, &callback_elem_ty)?;
        return lower_array_map_descriptor_callback(
            ctx,
            inst,
            callback,
            array,
            &elem_ty,
            &callback_elem_ty,
            &result_elem_ty,
            target,
        );
    }
    let callback_binding =
        static_sort_callback_binding(ctx, callback, "array_map callback", Some(&[elem_ty]))?;
    let callback_elem_ty = array_map_callback_result_element_type(&callback_binding.return_ty)?;
    let result_elem_ty = array_map_result_element_type(inst, &callback_elem_ty)?;
    let env_bytes = reserve_static_callback_env(ctx, callback_binding.env_source)?;
    let callback_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
    let array_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 1);
    let env_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 2);
    abi::emit_symbol_address(ctx.emitter, callback_arg_reg, &callback_binding.label);
    ctx.load_value_to_reg(array, array_arg_reg)?;
    load_static_callback_env_arg(ctx, env_arg_reg, env_bytes);
    emit_array_map_runtime_call(ctx, &callback_elem_ty, env_bytes, target)?;
    if env_bytes != 0 {
        abi::emit_release_temporary_stack(ctx.emitter, env_bytes);
    }
    finish_array_map_result(ctx, inst, target, &callback_elem_ty, &result_elem_ty)?;
    store_if_result(ctx, inst)
}

/// Lowers `array_map()` through a descriptor-backed callback wrapper.
pub(super) fn lower_array_map_descriptor_callback(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    callback: ValueId,
    array: ValueId,
    elem_ty: &PhpType,
    callback_elem_ty: &PhpType,
    result_elem_ty: &PhpType,
    target: ArrayMapTarget,
) -> Result<()> {
    if let Some(symbol) =
        try_direct_plain_closure(ctx, callback, elem_ty, callback_elem_ty, result_elem_ty, target)?
    {
        let callback_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
        let array_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 1);
        let env_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 2);
        abi::emit_symbol_address(ctx.emitter, callback_arg_reg, &symbol);
        ctx.load_value_to_reg(array, array_arg_reg)?;
        abi::emit_load_int_immediate(ctx.emitter, env_arg_reg, 0);
        emit_array_map_runtime_call(ctx, callback_elem_ty, 0, target)?;
        finish_array_map_result(ctx, inst, target, callback_elem_ty, result_elem_ty)?;
        return store_if_result(ctx, inst);
    }
    if let Some(wrapper_label) =
        try_emit_direct_closure_wrapper(ctx, callback, elem_ty, callback_elem_ty)?
    {
        let callback_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
        let array_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 1);
        let env_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 2);
        abi::emit_symbol_address(ctx.emitter, callback_arg_reg, &wrapper_label);
        ctx.load_value_to_reg(array, array_arg_reg)?;
        abi::emit_load_int_immediate(ctx.emitter, env_arg_reg, 0);
        emit_array_map_runtime_call(ctx, callback_elem_ty, 0, target)?;
        finish_array_map_result(ctx, inst, target, callback_elem_ty, result_elem_ty)?;
        return store_if_result(ctx, inst);
    }
    let wrapper_label =
        emit_descriptor_callback_wrapper(ctx, vec![elem_ty.clone()], callback_elem_ty.clone());
    let env_bytes = reserve_descriptor_callback_env(ctx, callback)?;
    let callback_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
    let array_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 1);
    let env_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 2);
    abi::emit_symbol_address(ctx.emitter, callback_arg_reg, &wrapper_label);
    ctx.load_value_to_reg(array, array_arg_reg)?;
    load_static_callback_env_arg(ctx, env_arg_reg, env_bytes);
    emit_array_map_runtime_call(ctx, callback_elem_ty, env_bytes, target)?;
    abi::emit_release_temporary_stack(ctx.emitter, env_bytes);
    finish_array_map_result(ctx, inst, target, callback_elem_ty, result_elem_ty)?;
    store_if_result(ctx, inst)
}

/// Lowers `array_map()` for runtime callable-array callbacks through descriptor envs.
pub(super) fn lower_array_map_callable_array_descriptor_callback(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    callback: ValueId,
    array: ValueId,
    elem_ty: &PhpType,
    callback_elem_ty: &PhpType,
    result_elem_ty: &PhpType,
    target: ArrayMapTarget,
) -> Result<()> {
    let wrapper_label =
        emit_descriptor_callback_wrapper(ctx, vec![elem_ty.clone()], callback_elem_ty.clone());
    super::super::super::callables::emit_runtime_callable_array_descriptor_value(
        ctx,
        callback,
        "array_map callable array",
    )?;
    let descriptor_reg = abi::int_result_reg(ctx.emitter);
    let env_bytes = reserve_descriptor_callback_env_from_reg(ctx, descriptor_reg);
    let callback_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 0);
    let array_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 1);
    let env_arg_reg = abi::int_arg_reg_name(ctx.emitter.target, 2);
    abi::emit_symbol_address(ctx.emitter, callback_arg_reg, &wrapper_label);
    ctx.load_value_to_reg(array, array_arg_reg)?;
    load_static_callback_env_arg(ctx, env_arg_reg, env_bytes);
    emit_array_map_runtime_call(ctx, callback_elem_ty, env_bytes, target)?;
    release_descriptor_callback_env_preserving_result(ctx);
    abi::emit_release_temporary_stack(ctx.emitter, env_bytes);
    finish_array_map_result(ctx, inst, target, callback_elem_ty, result_elem_ty)?;
    store_if_result(ctx, inst)
}

/// Releases a one-slot descriptor callback env while preserving the runtime result.
pub(super) fn release_descriptor_callback_env_preserving_result(ctx: &mut FunctionContext<'_>) {
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result_reg);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, 16);
    callable_descriptor::emit_release_current_descriptor(ctx.emitter);
    abi::emit_pop_reg(ctx.emitter, result_reg);
}

/// Resolves a capture-free closure literal behind transparent ownership wrappers.
///
/// A closure stored in a local (`$f = function (...) { ... };`) is resolved through its
/// unique entry-block store, so `array_map($f, $a)` keeps the direct wrapper instead of paying
/// the descriptor invocation boundary for every element.
fn resolve_capture_free_closure_name(
    ctx: &FunctionContext<'_>,
    callback: ValueId,
) -> Result<Option<String>> {
    let mut current = callback;
    for _ in 0..16 {
        let Some(value) = ctx.function.value(current) else {
            return Ok(None);
        };
        let ValueDef::Instruction { block, index, inst } = value.def else {
            return Ok(None);
        };
        let Some(inst) = ctx.function.instruction(inst) else {
            return Ok(None);
        };
        match inst.op {
            Op::Acquire | Op::Move | Op::Borrow | Op::EnsureOwned | Op::MixedClone
                if inst.operands.len() == 1 =>
            {
                current = inst.operands[0];
            }
            Op::LoadLocal => {
                let Some(Immediate::LocalSlot(slot)) = inst.immediate else {
                    return Ok(None);
                };
                let Some(stored) =
                    super::callback_sources::static_closure_local_store(ctx, block, index, slot)?
                else {
                    return Ok(None);
                };
                current = stored;
            }
            Op::ClosureNew if inst.operands.is_empty() => {
                let name =
                    crate::codegen::lower_inst::descriptor_metadata::callable_target_data(
                        ctx, inst,
                    )?;
                return Ok(Some(name.to_string()));
            }
            _ => return Ok(None),
        }
    }
    Ok(None)
}

/// Finds the EIR closure body for a capture-free literal.
pub(super) fn capture_free_closure<'a>(
    ctx: &'a FunctionContext<'_>,
    callback: ValueId,
) -> Result<Option<&'a crate::ir::Function>> {
    let Some(name) = resolve_capture_free_closure_name(ctx, callback)? else {
        return Ok(None);
    };
    Ok(ctx.module.closures.iter().find(|function| function.name == name))
}

/// Uses the closure entry point directly when its whole ABI matches the indexed map helper.
///
/// The plain `__rt_array_map` callback ABI is one raw element in the first integer register and
/// one raw scalar result out. A capture-free closure whose single parameter and declared return
/// are the same 8-byte scalar type needs no adapter at all: the helper can call its entry point
/// for every element.
fn try_direct_plain_closure(
    ctx: &FunctionContext<'_>,
    callback: ValueId,
    elem_ty: &PhpType,
    callback_elem_ty: &PhpType,
    result_elem_ty: &PhpType,
    target: ArrayMapTarget,
) -> Result<Option<String>> {
    if target != ArrayMapTarget::Indexed {
        return Ok(None);
    }
    let element = elem_ty.codegen_repr();
    if !matches!(element, PhpType::Int | PhpType::Bool)
        || callback_elem_ty.codegen_repr() != element
        || result_elem_ty.codegen_repr() != element
    {
        return Ok(None);
    }
    let Some(closure) = capture_free_closure(ctx, callback)? else {
        return Ok(None);
    };
    if closure.params.len() > 1
        || closure.flags.is_generator
        || closure.flags.is_fiber_wrapper
        || closure.flags.by_ref_return
        || closure.return_php_type.codegen_repr() != element
    {
        return Ok(None);
    }
    if let Some(param) = closure.params.first() {
        if param.by_ref || param.variadic || param.php_type.codegen_repr() != element {
            return Ok(None);
        }
    }
    Ok(Some(crate::names::function_symbol(&closure.name)))
}

/// Emits a direct capture-free closure callback wrapper when its ABI matches the map helper.
///
/// The generic descriptor path packs each element into a one-slot argument array and routes it
/// through `__rt_callable_invoke_owned_args`. For a literal capture-free closure whose single
/// parameter is boxed `Mixed`, the same call can be made directly. A scalar source element is
/// boxed once; a parameter already typed like its source element is passed raw. The wrapper
/// ignores the callback environment because the closure captures nothing.
fn try_emit_direct_closure_wrapper(
    ctx: &mut FunctionContext<'_>,
    callback: ValueId,
    elem_ty: &PhpType,
    callback_elem_ty: &PhpType,
) -> Result<Option<String>> {
    if callback_elem_ty.codegen_repr() != PhpType::Mixed {
        return Ok(None);
    }
    let Some(closure) = capture_free_closure(ctx, callback)? else {
        return Ok(None);
    };
    if closure.params.len() != 1
        || closure.params[0].by_ref
        || closure.params[0].variadic
        || closure.flags.is_generator
        || closure.flags.is_fiber_wrapper
        || closure.flags.by_ref_return
    {
        return Ok(None);
    }
    let element = elem_ty.codegen_repr();
    if !matches!(element, PhpType::Int | PhpType::Bool | PhpType::Mixed) {
        return Ok(None);
    }
    // The wrapper returns the closure's `x0` as an owned Mixed cell. Only a closure whose
    // result is actually boxed uses that ABI; a string/int/bool return arrives raw (or as a
    // string pair) and must take the generic descriptor path.
    if closure.return_php_type.codegen_repr() != PhpType::Mixed {
        return Ok(None);
    }
    let param = closure.params[0].php_type.codegen_repr();
    if param != PhpType::Mixed && param != element {
        return Ok(None);
    }
    let symbol = crate::names::function_symbol(&closure.name);
    let return_ty = closure.return_php_type.clone();
    Ok(Some(emit_direct_closure_wrapper(
        ctx, &symbol, &element, &param, &return_ty,
    )))
}

/// Boxes one direct closure result into the Mixed cell the map helper expects.
///
/// The closure's EIR return type is authoritative: an untyped `fn($v) => $v * 1.5` returns a raw
/// `F64` in `d0`/`xmm0`, while the Mixed map helper reads an owned Mixed pointer from `x0`/`rax`.
/// Scalars keep the ordinary value-boxing path; owned string/container results transfer their
/// owner exactly like the shared callable invoker does.
fn box_direct_closure_return(emitter: &mut crate::codegen_support::emit::Emitter, return_ty: &PhpType) {
    let repr = return_ty.codegen_repr();
    match &repr {
        PhpType::Mixed | PhpType::Union(_) => {}
        PhpType::Str
        | PhpType::Array(_)
        | PhpType::AssocArray { .. }
        | PhpType::Iterable
        | PhpType::Object(_)
        | PhpType::Callable => {
            crate::codegen::emit_box_current_owned_value_as_mixed(emitter, &repr)
        }
        _ => crate::codegen::emit_box_current_value_as_mixed(emitter, return_ty),
    }
}

/// Prepares a raw element as the owned `mixed` cell a directly called closure parameter needs.
///
/// A raw scalar is boxed into a fresh cell. An element that is already a boxed `mixed` cell is
/// borrowed from the array slot, so the wrapper must acquire its own reference before the
/// closure observes it and release it afterwards; `emit_box_current_value_as_mixed()` is a
/// no-op for `mixed`, so the acquire is explicit.
pub(super) fn box_direct_closure_argument(
    emitter: &mut crate::codegen_support::emit::Emitter,
    element: &PhpType,
) {
    if matches!(element.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
        crate::codegen_support::abi::emit_incref_if_refcounted(emitter, &PhpType::Mixed);
    } else {
        crate::codegen_support::emit_box_current_value_as_mixed(emitter, element);
    }
}

/// Emits one out-of-line wrapper that calls a closure entry point with the map element.
fn emit_direct_closure_wrapper(
    ctx: &mut FunctionContext<'_>,
    closure_symbol: &str,
    element: &PhpType,
    param: &PhpType,
    return_ty: &PhpType,
) -> String {
    let label = ctx.next_global_label("array_map_direct_closure");
    let scope = ctx.emitter.begin_out_of_line();
    ctx.emitter.blank();
    ctx.emitter.comment(&format!("direct closure callback wrapper: {label}"));
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.emitter.raw(".align 2"),
        Arch::X86_64 => ctx.emitter.raw(".align 16"),
    }
    ctx.emitter.label_global(&label);
    if param == element {
        if return_ty.codegen_repr() == PhpType::Mixed {
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction(&format!("b {closure_symbol}"));    // tail-call a closure that already returns an owned Mixed cell
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction(&format!("jmp {closure_symbol}"));  // tail-call a closure that already returns an owned Mixed cell
                }
            }
            ctx.emitter.end_out_of_line(scope);
            return label;
        }
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction("stp x29, x30, [sp, #-16]!");           // preserve the wrapper return address across the closure and boxing calls
                ctx.emitter.instruction("mov x29, sp");                         // establish a stable wrapper frame
                ctx.emitter.instruction(&format!("bl {closure_symbol}"));       // invoke the closure with the raw map element
                box_direct_closure_return(ctx.emitter, return_ty);
                ctx.emitter.instruction("ldp x29, x30, [sp], #16");             // restore the wrapper return address
                ctx.emitter.instruction("ret");                                 // return the boxed Mixed result to the map helper
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("push rbp");                            // preserve the wrapper return address across the closure and boxing calls
                ctx.emitter.instruction("mov rbp, rsp");                        // establish a stable wrapper frame
                ctx.emitter.instruction(&format!("call {closure_symbol}"));     // invoke the closure with the raw map element
                box_direct_closure_return(ctx.emitter, return_ty);
                ctx.emitter.instruction("pop rbp");                             // restore the wrapper return address
                ctx.emitter.instruction("ret");                                 // return the boxed Mixed result to the map helper
            }
        }
        ctx.emitter.end_out_of_line(scope);
        return label;
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("sub sp, sp, #32");                         // reserve the boxed input and result slots
            ctx.emitter.instruction("stp x29, x30, [sp, #16]");                 // preserve the caller frame across the closure call
            ctx.emitter.instruction("add x29, sp, #16");                        // establish a stable frame base
            box_direct_closure_argument(ctx.emitter, element);
            ctx.emitter.instruction("str x0, [x29, #-16]");                     // keep the owned input box in its cleanup slot
            ctx.emitter.instruction("add x11, x29, #-16");                      // address the input owner slot for the exception unwinder
            abi::emit_push_call_operand_owner(ctx.emitter, "x11", false);
            ctx.emitter.instruction("ldr x0, [x29, #-16]");                     // pass the boxed cell as the closure parameter
            ctx.emitter.instruction(&format!("bl {closure_symbol}"));           // invoke the closure body directly
            box_direct_closure_return(ctx.emitter, return_ty);
            ctx.emitter.instruction("str x0, [x29, #-8]");                      // keep the owned Mixed result
            ctx.emitter.instruction("ldr x9, [x29, #-16]");                     // load the input box before clearing its cleanup slot
            ctx.emitter.instruction("str xzr, [x29, #-16]");                    // clear the slot so a throwing release cannot free it twice
            ctx.emitter.instruction("mov x0, x9");                              // pass the input box to the release helper
            ctx.emitter.instruction("bl __rt_decref_mixed");                    // retire the temporary argument box
            abi::emit_pop_call_operand_owner(ctx.emitter);
            ctx.emitter.instruction("ldr x0, [x29, #-8]");                      // return the owned Mixed result
            ctx.emitter.instruction("ldp x29, x30, [sp, #16]");                 // restore the caller frame
            ctx.emitter.instruction("add sp, sp, #32");                         // release the wrapper frame
            ctx.emitter.instruction("ret");                                     // return the closure result to the map helper
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("push rbp");                                // preserve the caller frame across the closure call
            ctx.emitter.instruction("mov rbp, rsp");                            // establish a stable frame base
            ctx.emitter.instruction("sub rsp, 32");                             // reserve the boxed input and result slots
            ctx.emitter.instruction("mov rax, rdi");                            // move the raw element into the boxing result register
            box_direct_closure_argument(ctx.emitter, element);
            ctx.emitter.instruction("mov QWORD PTR [rbp - 8], rax");            // keep the owned input box in its cleanup slot
            ctx.emitter.instruction("lea r11, [rbp - 8]");                      // address the input owner slot for the exception unwinder
            abi::emit_push_call_operand_owner(ctx.emitter, "r11", false);
            ctx.emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");            // pass the boxed cell as the closure parameter
            ctx.emitter.instruction(&format!("call {closure_symbol}"));         // invoke the closure body directly
            box_direct_closure_return(ctx.emitter, return_ty);
            ctx.emitter.instruction("mov QWORD PTR [rbp - 16], rax");           // keep the owned Mixed result
            ctx.emitter.instruction("mov rax, QWORD PTR [rbp - 8]");            // load the input box before clearing its cleanup slot
            ctx.emitter.instruction("mov QWORD PTR [rbp - 8], 0");              // clear the slot so a throwing release cannot free it twice
            ctx.emitter.instruction("call __rt_decref_mixed");                  // retire the temporary argument box
            abi::emit_pop_call_operand_owner(ctx.emitter);
            ctx.emitter.instruction("mov rax, QWORD PTR [rbp - 16]");           // return the owned Mixed result
            ctx.emitter.instruction("leave");                                   // restore the caller frame
            ctx.emitter.instruction("ret");                                     // return the closure result to the map helper
        }
    }
    ctx.emitter.end_out_of_line(scope);
    label
}

/// Emits a descriptor callback wrapper for the current EIR function body.
///
/// The wrapper's global label opens its own ELF text section, so it is emitted out of line,
/// after all other text: spliced into the caller, the caller's tail would land in the wrapper's
/// section and a near conditional branch into it would need a cross-section relocation that
/// the linker may place out of AArch64 `b.cond` range.
pub(super) fn emit_descriptor_callback_wrapper(
    ctx: &mut FunctionContext<'_>,
    visible_arg_types: Vec<PhpType>,
    return_ty: PhpType,
) -> String {
    let wrapper_label = ctx.next_global_label("array_map_descriptor_callback_wrapper");
    let wrapper = DeferredCallbackWrapper {
        label: wrapper_label.clone(),
        visible_arg_types,
        target_visible_arg_types: None,
        capture_types: Vec::new(),
        descriptor_prefix_types: Vec::new(),
        descriptor_return_type: Some(return_ty),
        invocation_scope_class_id: ctx.callable_callback_scope(),
    };
    // Out of line, not spliced into the caller: see `Emitter::begin_out_of_line`.
    let scope = ctx.emitter.begin_out_of_line();
    crate::codegen::emit_callback_wrapper(ctx.emitter, &wrapper);
    ctx.emitter.end_out_of_line(scope);
    wrapper_label
}

/// Reserves a one-slot callback environment containing the runtime callable descriptor.
pub(super) fn reserve_descriptor_callback_env(
    ctx: &mut FunctionContext<'_>,
    callback: ValueId,
) -> Result<usize> {
    abi::emit_reserve_temporary_stack(ctx.emitter, 16);
    let callback_ty = ctx.load_value_to_result(callback)?;
    if callback_ty != PhpType::Callable {
        return Err(CodegenIrError::invalid_module(format!(
            "descriptor callback operand has PHP type {:?}",
            callback_ty
        )));
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("str x0, [sp]");                            // store the runtime callable descriptor for the descriptor callback wrapper
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov QWORD PTR [rsp], rax");                // store the runtime callable descriptor for the descriptor callback wrapper
        }
    }
    Ok(16)
}

/// Calls a descriptor-backed array callback runtime using a callable descriptor value.
pub(super) fn lower_descriptor_callback_runtime<F>(
    ctx: &mut FunctionContext<'_>,
    callback: ValueId,
    visible_arg_types: Vec<PhpType>,
    return_ty: PhpType,
    mut emit_call: F,
) -> Result<()>
where
    F: FnMut(&mut FunctionContext<'_>, &str, usize) -> Result<()>,
{
    let wrapper_label = emit_descriptor_callback_wrapper(ctx, visible_arg_types, return_ty);
    let env_bytes = reserve_descriptor_callback_env(ctx, callback)?;
    emit_call(ctx, &wrapper_label, env_bytes)?;
    abi::emit_release_temporary_stack(ctx.emitter, env_bytes);
    Ok(())
}

/// Dispatches a runtime string callback name to a descriptor-backed array callback runtime.
pub(super) fn lower_runtime_string_descriptor_callback<F>(
    ctx: &mut FunctionContext<'_>,
    callback: ValueId,
    source_arg_ty: Option<&PhpType>,
    visible_arg_types: Vec<PhpType>,
    return_ty: PhpType,
    strict_php: bool,
    owner: &str,
    mut emit_call: F,
) -> Result<()>
where
    F: FnMut(&mut FunctionContext<'_>, &str, usize) -> Result<()>,
{
    let callback_ty = ctx.load_value_to_result(callback)?;
    if callback_ty.codegen_repr() != PhpType::Str {
        return Err(CodegenIrError::invalid_module(format!(
            "{} runtime string callback has PHP type {:?}",
            owner, callback_ty
        )));
    }

    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    abi::emit_push_reg_pair(ctx.emitter, ptr_reg, len_reg);

    let call_reg = abi::nested_call_reg(ctx.emitter);
    let specialization_ty = visible_arg_types.first().or(source_arg_ty);
    let candidate_names = ctx.runtime_callable_candidates(callback);
    let cases = runtime_string_descriptor_cases(
        ctx,
        specialization_ty,
        candidate_names.as_deref(),
        strict_php,
    )?;

    let done_label = ctx.next_label(&format!("{}_runtime_string_callback_done", owner));
    let selector = callable_dispatch::RuntimeCallableSelector::StringNameStack {
        ptr_offset: 0,
        len_offset: 8,
        call_reg,
    };
    for case in &cases {
        let next_case = ctx.next_label(&format!("{}_runtime_string_callback_next", owner));
        let matched_label = ctx.next_label("callable_string_match");
        callable_dispatch::emit_branch_if_callable_case_mismatch(
            &selector,
            case,
            &next_case,
            ctx.emitter,
            &matched_label,
            ctx.data,
        );
        let wrapper_label =
            emit_descriptor_callback_wrapper(ctx, visible_arg_types.clone(), return_ty.clone());
        let env_bytes = reserve_descriptor_callback_env_from_reg(ctx, call_reg);
        emit_call(ctx, &wrapper_label, env_bytes)?;
        abi::emit_release_temporary_stack(ctx.emitter, env_bytes);
        abi::emit_jump(ctx.emitter, &done_label);
        ctx.emitter.label(&next_case);
    }

    emit_dynamic_string_callback_abort(ctx, owner);
    ctx.emitter.label(&done_label);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    Ok(())
}

/// Reserves a descriptor callback environment using a descriptor already held in a register.
pub(super) fn reserve_descriptor_callback_env_from_reg(
    ctx: &mut FunctionContext<'_>,
    descriptor_reg: &str,
) -> usize {
    abi::emit_reserve_temporary_stack(ctx.emitter, 16);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter
                .instruction(&format!("str {}, [sp]", descriptor_reg)); // store the selected runtime string descriptor for the descriptor callback wrapper
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(&format!("mov QWORD PTR [rsp], {}", descriptor_reg));
            // store the selected runtime string descriptor for the descriptor callback wrapper
        }
    }
    16
}

/// Emits a fatal diagnostic for runtime callback names that do not resolve to descriptors.
pub(super) fn emit_dynamic_string_callback_abort(ctx: &mut FunctionContext<'_>, owner: &str) {
    let message = format!(
        "Fatal error: {} callback string does not name a supported callable\n",
        owner
    );
    let (message_label, message_len) = ctx.data.add_string(message.as_bytes());
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, #2");                              // write the unresolved runtime callback diagnostic to stderr
            ctx.emitter.adrp("x1", &message_label); // load the runtime callback diagnostic page
            ctx.emitter.add_lo12("x1", "x1", &message_label); // resolve the runtime callback diagnostic address
            ctx.emitter
                .instruction(&format!("mov x2, #{}", message_len)); // pass the runtime callback diagnostic byte length to write
            ctx.emitter.syscall(4);
            abi::emit_exit(ctx.emitter, 1);
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov edi, 2");                              // write the unresolved runtime callback diagnostic to Linux stderr
            abi::emit_symbol_address(ctx.emitter, "rsi", &message_label);
            ctx.emitter
                .instruction(&format!("mov edx, {}", message_len)); // pass the runtime callback diagnostic byte length to write
            ctx.emitter.instruction("mov eax, 1");                              // Linux x86_64 syscall 1 = write
            ctx.emitter.instruction("syscall");                                 // emit the fatal diagnostic before terminating
            abi::emit_exit(ctx.emitter, 1);
        }
    }
}
