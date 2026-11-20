//! Purpose:
//! Lowers mutating walks over boxed PHP arrays through a storage-neutral callback runtime.
//!
//! Called from:
//! - `lower_array_walk()` and `lower_array_walk_recursive()`.
//!
//! Key details:
//! - The receiver is separated before callback normalization so element references mutate only
//!   the caller-visible array owner.
//! - The runtime consumes one retained callable descriptor and preserves actual key/value tags.

use super::*;

const CALLBACK_STACK_BYTES: usize = 2 * elephc_memoir::values::stack_cell::BORROWED_MIXED_ARG_CELL_BYTES;

/// Lowers a boxed `array_walk` variant and returns whether this path handled the operand.
pub(super) fn lower_boxed_array_walk(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    array: ValueId,
    callback: ValueId,
    name: &str,
    recursive: bool,
) -> Result<bool> {
    if ctx.value_php_type(array)?.codegen_repr() != PhpType::Mixed {
        return Ok(false);
    }

    // A boxed FFI object (for example the result of `$ffi->new()` dispatched through
    // `__call`) is not an array: php-src walks no PHP-visible properties and returns true.
    // Probe the boxed payload before the array mutation path so it does not raise the
    // `must be of type array` TypeError.
    let ffi_ids: Vec<i64> = ["FFI", "FFI\\CData"]
        .iter()
        .filter_map(|class| {
            ctx.module
                .class_infos
                .get(*class)
                .map(|info| info.class_id as i64)
        })
        .collect();
    let ffi_label = (!ffi_ids.is_empty()).then(|| ctx.next_label("array_walk_ffi_object"));
    let done_label = ffi_label
        .as_ref()
        .map(|_| ctx.next_label("array_walk_ffi_done"));
    if let Some(label) = &ffi_label {
        let skip = ctx.next_label("array_walk_not_ffi");
        ctx.load_value_to_reg(array, abi::int_result_reg(ctx.emitter))?;
        abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction("cmp x0, #6");                          // is the boxed payload an object?
                ctx.emitter.instruction(&format!("b.ne {}", skip));             // non-objects keep the array walk path
                ctx.emitter.instruction("ldr x9, [x1]");                        // load the object's runtime class id
                for class_id in &ffi_ids {
                    abi::emit_load_int_immediate(ctx.emitter, "x10", *class_id);
                    ctx.emitter.instruction("cmp x9, x10");                     // is this an FFI object?
                    ctx.emitter.instruction(&format!("b.eq {}", label));        // return true without walking
                }
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("cmp rax, 6");                          // is the boxed payload an object?
                ctx.emitter.instruction(&format!("jne {}", skip));              // non-objects keep the array walk path
                ctx.emitter.instruction("mov r9, QWORD PTR [rdi]");             // load the object's runtime class id
                for class_id in &ffi_ids {
                    abi::emit_load_int_immediate(ctx.emitter, "r10", *class_id);
                    ctx.emitter.instruction("cmp r9, r10");                     // is this an FFI object?
                    ctx.emitter.instruction(&format!("je {}", label));          // return true without walking
                }
            }
        }
        ctx.emitter.label(&skip);
    }
    super::boxed_mutation::prepare_boxed_array_receiver(ctx, array, name)?;
    abi::emit_reserve_temporary_stack(ctx.emitter, CALLBACK_STACK_BYTES);
    super::boxed_membership::store_borrowed_cell(ctx, callback, 32)?;
    let callback_error = if recursive {
        "array_walk_recursive(): Argument #2 ($callback) must be a valid callback"
    } else {
        "array_walk(): Argument #2 ($callback) must be a valid callback"
    };
    super::boxed_predicates::acquire_callback_descriptor(
        ctx,
        inst,
        callback,
        name,
        callback_error,
    )?;
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_reg_move(
        ctx.emitter,
        abi::int_arg_reg_name(ctx.emitter.target, 0),
        result,
    );
    ctx.load_value_to_reg(array, abi::int_arg_reg_name(ctx.emitter.target, 1))?;
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_arg_reg_name(ctx.emitter.target, 2),
        i64::from(recursive),
    );
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_arg_reg_name(ctx.emitter.target, 3),
        ctx.callable_callback_scope(),
    );
    abi::emit_call_label(ctx.emitter, "__rt_array_walk_boxed");
    abi::emit_release_temporary_stack(ctx.emitter, CALLBACK_STACK_BYTES);
    if let Some(done) = &done_label {
        abi::emit_jump(ctx.emitter, done);
        ctx.emitter.label(ffi_label.as_ref().expect("FFI label pairs with done"));
        ctx.emitter.label(done);
    }
    store_true_builtin_result(ctx, inst)?;
    Ok(true)
}
