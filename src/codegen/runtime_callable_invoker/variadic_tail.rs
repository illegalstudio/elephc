//! Purpose:
//! Builds the raw indexed variadic tail a callee compiled for `array<T>` storage reads, from an
//! associative argument container.
//!
//! Called from:
//! - `super::emit_loaded_assoc_variadic_array_arg()`.
//!
//! Key details:
//! - A dynamic construction (`new $c(...$args)`) always delivers its arguments in a hash, but a
//!   constructor's `string ...$rest` collector is not promoted to the descriptor container
//!   (`crate::types::signatures::descriptor_variadic_container`). Handing it the tail as a hash
//!   made its body read hash entries as raw string slots.
//! - Named tail entries never get here: `emit_reject_invalid_named_arguments` refuses them for
//!   any collector without `Mixed` storage, so only positional entries remain to be copied.
//! - Each element goes through the by-value argument path, so it reaches its slot with exactly
//!   one owner. The array is recorded before the first conversion and its length grows after each
//!   store, so a `__toString()` that throws releases precisely the elements already copied.

use super::*;

/// Reports whether the variadic slot holds raw `T` elements that a hash tail cannot represent.
///
/// By-reference tails and the hidden counted collector of `func_get_args()` keep their own
/// `Mixed` containers.
pub(super) fn needs_indexed_storage(sig: &FunctionSig, shape: &InvokerParamShape) -> bool {
    !shape.collector_needs_count && crate::types::signatures::variadic_needs_descriptor_container(sig)
}

/// Pushes an owned `array<elem_ty>` holding the container's positional tail and returns its type.
pub(super) fn emit_indexed_from_hash(
    source_hash_reg: &str,
    sig: &FunctionSig,
    shape: &InvokerParamShape,
    elem_ty: &PhpType,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) -> PhpType {
    const SCRATCH_BYTES: usize = 16;
    const CURSOR_OFF: usize = 0;
    const SOURCE_HASH_OFF: usize = 8;
    debug_assert!(!variadic_param_is_by_ref(sig), "by-reference tails share their cells");

    let array_ty = PhpType::Array(Box::new(elem_ty.clone()));
    let loop_label = ctx.next_label("assoc_indexed_tail_loop");
    let copy_label = ctx.next_label("assoc_indexed_tail_copy");
    let done_label = ctx.next_label("assoc_indexed_tail_done");
    let hash_arg = abi::int_arg_reg_name(emitter.target, 0);
    let second_arg = abi::int_arg_reg_name(emitter.target, 1);
    // `__rt_hash_iter_next_value` results: cursor, key pointer/number, key length, then the value.
    let (cursor_reg, key_reg, key_len_reg, value_regs, stack_reg) = match emitter.target.arch {
        Arch::AArch64 => ("x0", "x1", "x2", ["x3", "x4", "x5"], "sp"),
        Arch::X86_64 => ("rax", "rdi", "rdx", ["rcx", "r8", "r9"], "rsp"),
    };
    let (array_reg, dest_reg, offset_reg, index_reg) = match emitter.target.arch {
        Arch::AArch64 => ("x9", "x10", "x11", "x12"),
        Arch::X86_64 => ("r11", "r10", "r8", "rcx"),
    };

    // -- allocate the tail; the container's entry count bounds its length --
    abi::emit_load_from_address(emitter, hash_arg, source_hash_reg, 0);
    abi::emit_load_int_immediate(emitter, second_arg, elem_ty.stack_size() as i64);
    abi::emit_call_label(emitter, "__rt_array_new");
    crate::codegen::emit_array_value_type_stamp(emitter, abi::int_result_reg(emitter), elem_ty);
    abi::emit_push_reg(emitter, abi::int_result_reg(emitter));
    argument_owners::record_pushed(&mut ctx.argument_owners, shape.variadic_owner_index(), &array_ty, emitter);

    // -- seed the iterator over the argument container --
    abi::emit_reserve_temporary_stack(emitter, SCRATCH_BYTES);
    abi::emit_store_to_address(emitter, source_hash_reg, stack_reg, SOURCE_HASH_OFF);
    abi::emit_store_zero_to_address(emitter, stack_reg, CURSOR_OFF);

    // -- fetch the next entry, skipping those bound to regular parameters --
    emitter.label(&loop_label);
    abi::emit_load_temporary_stack_slot(emitter, hash_arg, SOURCE_HASH_OFF);
    abi::emit_load_temporary_stack_slot(emitter, second_arg, CURSOR_OFF);
    abi::emit_call_label(emitter, "__rt_hash_iter_next_value");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("cmn x0, #1");                                  // did the iterator return the -1 end sentinel?
            emitter.instruction(&format!("b.eq {}", done_label));               // stop once the container is exhausted
        }
        Arch::X86_64 => {
            emitter.instruction("cmp rax, -1");                                 // did the iterator return the -1 end sentinel?
            emitter.instruction(&format!("je {}", done_label));                 // stop once the container is exhausted
        }
    }
    abi::emit_store_to_address(emitter, cursor_reg, stack_reg, CURSOR_OFF);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmn {}, #1", key_len_reg));           // key length -1 marks a positional entry
            emitter.instruction(&format!("b.ne {}", loop_label));               // a surviving name was bound to a regular parameter
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {}, -1", key_len_reg));           // key length -1 marks a positional entry
            emitter.instruction(&format!("jne {}", loop_label));                // a surviving name was bound to a regular parameter
        }
    }
    emit_compare_len_ge(emitter, key_reg, shape.visible_regular, &copy_label);
    abi::emit_jump(emitter, &loop_label);

    // -- convert the entry to an independently owned element --
    emitter.label(&copy_label);
    let (raw_lo_reg, raw_hi_reg, raw_tag_reg) = raw_hash_value_regs(emitter);
    abi::emit_reg_move(emitter, raw_lo_reg, value_regs[0]);
    abi::emit_reg_move(emitter, raw_hi_reg, value_regs[1]);
    abi::emit_reg_move(emitter, raw_tag_reg, value_regs[2]);
    let stored_ty = push_loaded_mixed_hash_value_arg(Some(elem_ty), emitter, ctx, data);
    let shape = pushed_result_shape(emitter, &stored_ty);
    elephc_memoir::values::mixed_transfer::emit_restore_result(emitter, shape);

    // -- append it, then publish the new length --
    abi::emit_load_temporary_stack_slot(emitter, array_reg, SCRATCH_BYTES);
    abi::emit_load_from_address(emitter, index_reg, array_reg, 0);
    emit_store_current_value_to_array_slot(
        emitter, &stored_ty, array_reg, dest_reg, offset_reg, index_reg,
    );
    emit_increment_reg(emitter, index_reg);
    abi::emit_store_to_address(emitter, index_reg, array_reg, 0);
    abi::emit_jump(emitter, &loop_label);

    emitter.label(&done_label);
    abi::emit_release_temporary_stack(emitter, SCRATCH_BYTES);
    array_ty
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen::platform::Target;

    /// Every target copies a raw string tail into an owner-tracked indexed array, never a hash.
    #[test]
    fn raw_string_tail_is_an_owned_indexed_array_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut sig = crate::types::first_class_callable_builtin_sig("strlen").unwrap();
            sig.params = vec![("rest".to_string(), PhpType::Array(Box::new(PhpType::Str)))];
            sig.ref_params = vec![false];
            sig.variadic = Some("rest".to_string());
            let shape = InvokerParamShape::of(&sig);
            assert!(needs_indexed_storage(&sig, &shape), "{name}");

            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            let owners = InvokerArgumentOwners::new(INVOKER_BOUNDARY_FRAME_SIZE, 1);
            let mut ctx =
                InvokerEmitContext::new("raw_tail", owners, false, false, Vec::new(), emitter.target);
            let hash_reg = match emitter.target.arch {
                Arch::AArch64 => "x20",
                Arch::X86_64 => "r13",
            };
            let ty = emit_indexed_from_hash(
                hash_reg, &sig, &shape, &PhpType::Str, &mut emitter, &mut ctx, &mut DataSection::new(),
            );
            assert_eq!(ty, PhpType::Array(Box::new(PhpType::Str)), "{name}");
            let asm = emitter.output();
            assert_eq!(asm.matches("__rt_array_new").count(), 1, "{name}: {asm}");
            assert!(!asm.contains("__rt_hash_new") && !asm.contains("__rt_hash_set"), "{name}: {asm}");

            sig.params[0].1 = crate::types::signatures::descriptor_variadic_container();
            assert!(!needs_indexed_storage(&sig, &shape), "{name}: promoted storage keeps its hash");
        }
    }
}
