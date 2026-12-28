//! Purpose:
//! Emits callback wrappers that adapt array-runtime callbacks to callable descriptor invokers.
//! Owns temporary Mixed argument-array construction and descriptor result casting.
//!
//! Called from:
//! - `crate::codegen_support::wrappers::callback::emit_callback_wrapper()`.
//!
//! Key details:
//! - Runtime array helpers expect callee-saved loop registers to survive callback invocation.
//! - Descriptor invokers return boxed `Mixed`; wrappers cast or detach results before returning.
//! - The consuming invocation boundary releases temporary arguments even when a callback throws.

use crate::codegen_support::abi;
use crate::codegen_support::arrays::emit_array_value_type_stamp;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::{DeferredCallbackWrapper, DeferredExternCallbackTrampoline};
use crate::types::PhpType;

use super::{align16, frame_arg_slot_offset, incoming_env_reg, spill_visible_args};

/// Emits a descriptor-backed callback wrapper for the current target.
pub(super) fn emit_descriptor_callback_wrapper(
    emitter: &mut Emitter,
    wrapper: &DeferredCallbackWrapper,
    return_ty: &PhpType,
) {
    if emitter.target.arch == Arch::X86_64 {
        emit_x86_64_descriptor_callback_wrapper(emitter, wrapper, return_ty);
    } else {
        emit_aarch64_descriptor_callback_wrapper(emitter, wrapper, return_ty);
    }
}

/// Emits an ARM64 callback wrapper that adapts runtime descriptor dispatch to array callbacks.
fn emit_aarch64_descriptor_callback_wrapper(
    emitter: &mut Emitter,
    wrapper: &DeferredCallbackWrapper,
    return_ty: &PhpType,
) {
    let visible_count = wrapper.visible_arg_types.len();
    let slot_count = (visible_count + 1).max(1);
    let frame_size = align16(slot_count * 16 + 48);
    let saved_descriptor_offset = frame_size - 48;
    let saved_runtime_offset = frame_size - 32;

    emitter.blank();
    emitter.comment(&format!("descriptor callback wrapper: {}", wrapper.label));
    emitter.raw(".align 2");
    emitter.label_global(&wrapper.label);
    abi::emit_frame_prologue(emitter, frame_size);
    emitter.instruction(&format!("stp x19, x20, [sp, #{}]", saved_descriptor_offset)); // preserve descriptor-wrapper callee-saved registers
    emitter.instruction(&format!("stp x21, x22, [sp, #{}]", saved_runtime_offset)); // preserve runtime-loop callee-saved registers across descriptor invocation

    let env_reg = incoming_env_reg(emitter, &wrapper.visible_arg_types);
    emitter.instruction(&format!("mov x20, {}", env_reg));                      // keep the descriptor callback environment pointer across nested calls
    emitter.instruction("ldr x19, [x20]");                                      // load the selected callable descriptor from env slot zero

    spill_visible_args(emitter, &wrapper.visible_arg_types);
    emit_build_descriptor_invoker_arg_array(emitter, wrapper, frame_size, "x20");
    emit_box_descriptor_arg_array_as_mixed(emitter, frame_size, visible_count);
    emit_call_descriptor_invoker_from_wrapper(
        emitter,
        "x19",
        wrapper.invocation_scope_class_id,
    );
    emit_cast_descriptor_mixed_result_for_callback(emitter, return_ty, &wrapper.label);

    emitter.instruction(&format!("ldp x21, x22, [sp, #{}]", saved_runtime_offset)); // restore runtime-loop callee-saved registers after descriptor invocation
    emitter.instruction(&format!("ldp x19, x20, [sp, #{}]", saved_descriptor_offset)); // restore descriptor-wrapper callee-saved registers
    abi::emit_frame_restore(emitter, frame_size);
    abi::emit_return(emitter);
}

/// Emits an x86_64 callback wrapper that adapts runtime descriptor dispatch to array callbacks.
fn emit_x86_64_descriptor_callback_wrapper(
    emitter: &mut Emitter,
    wrapper: &DeferredCallbackWrapper,
    return_ty: &PhpType,
) {
    let visible_count = wrapper.visible_arg_types.len();
    let slot_count = (visible_count + 1).max(1);
    let frame_size = align16(slot_count * 16 + 64);
    let saved_descriptor_offset = slot_count * 16 + 16;
    let saved_env_offset = slot_count * 16 + 24;
    let saved_runtime_index_offset = slot_count * 16 + 32;
    let saved_runtime_count_offset = slot_count * 16 + 40;
    let saved_callee_rbx_offset = slot_count * 16 + 48;

    emitter.blank();
    emitter.comment(&format!("descriptor callback wrapper: {}", wrapper.label));
    emitter.raw(".align 16");
    emitter.label_global(&wrapper.label);
    abi::emit_frame_prologue(emitter, frame_size);
    abi::store_at_offset(emitter, "rbx", saved_callee_rbx_offset);
    abi::store_at_offset(emitter, "r12", saved_descriptor_offset);
    abi::store_at_offset(emitter, "r13", saved_env_offset);
    abi::store_at_offset(emitter, "r14", saved_runtime_index_offset);
    abi::store_at_offset(emitter, "r15", saved_runtime_count_offset);

    let env_reg = incoming_env_reg(emitter, &wrapper.visible_arg_types);
    emitter.instruction(&format!("mov r13, {}", env_reg));                      // keep the descriptor callback environment pointer across nested calls
    emitter.instruction("mov r12, QWORD PTR [r13]");                            // load the selected callable descriptor from env slot zero

    spill_visible_args(emitter, &wrapper.visible_arg_types);
    emit_build_descriptor_invoker_arg_array(emitter, wrapper, frame_size, "r13");
    emit_box_descriptor_arg_array_as_mixed(emitter, frame_size, visible_count);
    emit_call_descriptor_invoker_from_wrapper(
        emitter,
        "r12",
        wrapper.invocation_scope_class_id,
    );
    emit_cast_descriptor_mixed_result_for_callback(emitter, return_ty, &wrapper.label);

    abi::load_at_offset(emitter, "r15", saved_runtime_count_offset);
    abi::load_at_offset(emitter, "r14", saved_runtime_index_offset);
    abi::load_at_offset(emitter, "r13", saved_env_offset);
    abi::load_at_offset(emitter, "r12", saved_descriptor_offset);
    abi::load_at_offset(emitter, "rbx", saved_callee_rbx_offset);
    abi::emit_frame_restore(emitter, frame_size);
    abi::emit_return(emitter);
}

/// Emits a C-ABI extern callback trampoline backed by a global descriptor slot.
pub(super) fn emit_extern_callback_trampoline(
    emitter: &mut Emitter,
    trampoline: &DeferredExternCallbackTrampoline,
) {
    if emitter.target.arch == Arch::X86_64 {
        emit_x86_64_extern_callback_trampoline(emitter, trampoline);
    } else {
        emit_aarch64_extern_callback_trampoline(emitter, trampoline);
    }
}

/// Emits an ARM64 extern callback trampoline for descriptor-backed FFI callbacks.
fn emit_aarch64_extern_callback_trampoline(
    emitter: &mut Emitter,
    trampoline: &DeferredExternCallbackTrampoline,
) {
    let wrapper = extern_trampoline_wrapper_view(trampoline);
    let visible_count = wrapper.visible_arg_types.len();
    let slot_count = (visible_count + 1).max(1);
    let frame_size = align16(slot_count * 16 + 48);
    let saved_descriptor_offset = frame_size - 48;
    let saved_runtime_offset = frame_size - 32;

    emitter.blank();
    emitter.comment(&format!(
        "extern descriptor callback trampoline: {}",
        trampoline.label
    ));
    emitter.raw(".align 2");
    emitter.label_global(&trampoline.label);
    abi::emit_frame_prologue(emitter, frame_size);
    emitter.instruction(&format!("stp x19, x20, [sp, #{}]", saved_descriptor_offset)); // preserve descriptor trampoline registers across invoker dispatch
    emitter.instruction(&format!("stp x21, x22, [sp, #{}]", saved_runtime_offset)); // preserve runtime-loop registers across descriptor invocation

    abi::emit_load_symbol_to_reg(emitter, "x19", &trampoline.descriptor_slot_label, 0);
    spill_visible_args(emitter, &wrapper.visible_arg_types);
    emit_build_descriptor_invoker_arg_array(emitter, &wrapper, frame_size, "x20");
    emit_box_descriptor_arg_array_as_mixed(emitter, frame_size, visible_count);
    emit_call_descriptor_invoker_from_wrapper(
        emitter,
        "x19",
        wrapper.invocation_scope_class_id,
    );
    emit_cast_descriptor_mixed_result_for_callback(emitter, &trampoline.return_type, &trampoline.label);

    emitter.instruction(&format!("ldp x21, x22, [sp, #{}]", saved_runtime_offset)); // restore runtime-loop registers after descriptor invocation
    emitter.instruction(&format!("ldp x19, x20, [sp, #{}]", saved_descriptor_offset)); // restore descriptor trampoline registers
    abi::emit_frame_restore(emitter, frame_size);
    abi::emit_return(emitter);
}

/// Emits an x86_64 extern callback trampoline for descriptor-backed FFI callbacks.
fn emit_x86_64_extern_callback_trampoline(
    emitter: &mut Emitter,
    trampoline: &DeferredExternCallbackTrampoline,
) {
    let wrapper = extern_trampoline_wrapper_view(trampoline);
    let visible_count = wrapper.visible_arg_types.len();
    let slot_count = (visible_count + 1).max(1);
    let frame_size = align16(slot_count * 16 + 64);
    let saved_descriptor_offset = slot_count * 16 + 16;
    let saved_env_offset = slot_count * 16 + 24;
    let saved_runtime_index_offset = slot_count * 16 + 32;
    let saved_runtime_count_offset = slot_count * 16 + 40;
    let saved_callee_rbx_offset = slot_count * 16 + 48;

    emitter.blank();
    emitter.comment(&format!(
        "extern descriptor callback trampoline: {}",
        trampoline.label
    ));
    emitter.raw(".align 16");
    emitter.label_global(&trampoline.label);
    abi::emit_frame_prologue(emitter, frame_size);
    abi::store_at_offset(emitter, "rbx", saved_callee_rbx_offset);
    abi::store_at_offset(emitter, "r12", saved_descriptor_offset);
    abi::store_at_offset(emitter, "r13", saved_env_offset);
    abi::store_at_offset(emitter, "r14", saved_runtime_index_offset);
    abi::store_at_offset(emitter, "r15", saved_runtime_count_offset);

    abi::emit_load_symbol_to_reg(emitter, "r12", &trampoline.descriptor_slot_label, 0);
    spill_visible_args(emitter, &wrapper.visible_arg_types);
    emit_build_descriptor_invoker_arg_array(emitter, &wrapper, frame_size, "r13");
    emit_box_descriptor_arg_array_as_mixed(emitter, frame_size, visible_count);
    emit_call_descriptor_invoker_from_wrapper(
        emitter,
        "r12",
        wrapper.invocation_scope_class_id,
    );
    emit_cast_descriptor_mixed_result_for_callback(emitter, &trampoline.return_type, &trampoline.label);

    abi::load_at_offset(emitter, "r15", saved_runtime_count_offset);
    abi::load_at_offset(emitter, "r14", saved_runtime_index_offset);
    abi::load_at_offset(emitter, "r13", saved_env_offset);
    abi::load_at_offset(emitter, "r12", saved_descriptor_offset);
    abi::load_at_offset(emitter, "rbx", saved_callee_rbx_offset);
    abi::emit_frame_restore(emitter, frame_size);
    abi::emit_return(emitter);
}

/// Builds the descriptor-wrapper view reused by extern callback trampolines.
fn extern_trampoline_wrapper_view(
    trampoline: &DeferredExternCallbackTrampoline,
) -> DeferredCallbackWrapper {
    DeferredCallbackWrapper {
        label: trampoline.label.clone(),
        visible_arg_types: trampoline.visible_arg_types.clone(),
        target_visible_arg_types: None,
        capture_types: Vec::new(),
        descriptor_prefix_types: Vec::new(),
        descriptor_return_type: Some(trampoline.return_type.clone()),
        invocation_scope_class_id: -1,
    }
}

/// Builds the boxed-Mixed indexed argument array consumed by descriptor invokers.
fn emit_build_descriptor_invoker_arg_array(
    emitter: &mut Emitter,
    wrapper: &DeferredCallbackWrapper,
    frame_size: usize,
    env_reg: &str,
) {
    let visible_arg_types = &wrapper.visible_arg_types;
    let visible_count = visible_arg_types.len();
    let prefix_count = wrapper.descriptor_prefix_types.len();
    let total_count = prefix_count + visible_count;
    let array_frame_offset = descriptor_array_frame_offset(emitter, frame_size, visible_count);

    emit_allocate_descriptor_arg_array(emitter, total_count);
    abi::store_at_offset(emitter, abi::int_result_reg(emitter), array_frame_offset);
    emit_array_value_type_stamp(emitter, abi::int_result_reg(emitter), &PhpType::Mixed);

    for (idx, ty) in wrapper.descriptor_prefix_types.iter().enumerate() {
        load_descriptor_prefix_arg_to_result(emitter, env_reg, idx, ty);
        emit_box_visible_arg_as_mixed(emitter, ty);
        emit_store_current_mixed_arg_array_element(emitter, array_frame_offset, idx);
    }

    for (idx, ty) in visible_arg_types.iter().enumerate() {
        load_spilled_visible_arg_to_result(emitter, frame_size, idx, ty);
        emit_box_visible_arg_as_mixed(emitter, ty);
        emit_store_current_mixed_arg_array_element(emitter, array_frame_offset, prefix_count + idx);
    }
}

/// Loads a descriptor-prefix argument stored in the callback environment.
fn load_descriptor_prefix_arg_to_result(
    emitter: &mut Emitter,
    env_reg: &str,
    idx: usize,
    ty: &PhpType,
) {
    let slot_offset = (idx + 1) * 16;
    match ty.codegen_repr() {
        PhpType::Float => {
            abi::emit_load_from_address(
                emitter,
                abi::float_result_reg(emitter),
                env_reg,
                slot_offset,
            );
        }
        PhpType::Str => {
            let (ptr_reg, len_reg) = abi::string_result_regs(emitter);
            abi::emit_load_from_address(emitter, ptr_reg, env_reg, slot_offset);
            abi::emit_load_from_address(emitter, len_reg, env_reg, slot_offset + 8);
        }
        PhpType::Void | PhpType::Never => {}
        _ => {
            abi::emit_load_from_address(
                emitter,
                abi::int_result_reg(emitter),
                env_reg,
                slot_offset,
            );
        }
    }
}

/// Allocates the temporary indexed array used as the descriptor invoker argument container.
fn emit_allocate_descriptor_arg_array(emitter: &mut Emitter, visible_count: usize) {
    let capacity = visible_count.max(4) as i64;
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_int_immediate(emitter, "x0", capacity);
            abi::emit_load_int_immediate(emitter, "x1", 8);
            abi::emit_call_label(emitter, "__rt_array_new"); // allocate the descriptor invoker argument array
        }
        Arch::X86_64 => {
            abi::emit_load_int_immediate(emitter, "rdi", capacity);
            abi::emit_load_int_immediate(emitter, "rsi", 8);
            abi::emit_call_label(emitter, "__rt_array_new"); // allocate the descriptor invoker argument array
        }
    }
}

/// Loads a spilled callback-visible argument back into the ABI result registers.
fn load_spilled_visible_arg_to_result(
    emitter: &mut Emitter,
    frame_size: usize,
    idx: usize,
    ty: &PhpType,
) {
    let slot_offset = visible_arg_frame_offset(emitter, frame_size, idx);
    match ty.codegen_repr() {
        PhpType::Float => {
            abi::load_at_offset(emitter, abi::float_result_reg(emitter), slot_offset);
        }
        PhpType::Str => {
            let (ptr_reg, len_reg) = abi::string_result_regs(emitter);
            abi::load_at_offset(emitter, ptr_reg, slot_offset);
            abi::load_at_offset(emitter, len_reg, slot_offset - 8);
        }
        PhpType::Void | PhpType::Never => {}
        _ => {
            abi::load_at_offset(emitter, abi::int_result_reg(emitter), slot_offset);
        }
    }
}

/// Converts the current visible argument result to an owned boxed-Mixed argument cell.
fn emit_box_visible_arg_as_mixed(emitter: &mut Emitter, ty: &PhpType) {
    // Box with the resource-aware type: a resource keeps its declared type so it boxes with
    // runtime tag 9 instead of the integer tag its codegen word would produce.
    let lowered = crate::types::mixed_box_php_type(ty);
    match lowered.codegen_repr() {
        PhpType::Mixed | PhpType::Union(_) => {
            abi::emit_incref_if_refcounted(emitter, &PhpType::Mixed);
        }
        _ => crate::codegen_support::emit_box_current_value_as_mixed(emitter, &lowered),
    }
}

/// Stores the boxed-Mixed current result into the indexed invoker argument array.
fn emit_store_current_mixed_arg_array_element(
    emitter: &mut Emitter,
    array_frame_offset: usize,
    idx: usize,
) {
    let array_reg = match emitter.target.arch {
        Arch::AArch64 => "x9",
        Arch::X86_64 => "r10",
    };
    let len_reg = match emitter.target.arch {
        Arch::AArch64 => "x10",
        Arch::X86_64 => "r11",
    };
    let elem_offset = 24 + idx * 8;

    abi::load_at_offset(emitter, array_reg, array_frame_offset);
    abi::emit_store_to_address(
        emitter,
        abi::int_result_reg(emitter),
        array_reg,
        elem_offset,
    );
    abi::emit_load_int_immediate(emitter, len_reg, (idx + 1) as i64);
    abi::emit_store_to_address(emitter, len_reg, array_reg, 0);
}

/// Boxes the prepared indexed argument array as the second descriptor-invoker argument.
fn emit_box_descriptor_arg_array_as_mixed(
    emitter: &mut Emitter,
    frame_size: usize,
    visible_count: usize,
) {
    let array_arg_reg = abi::int_arg_reg_name(emitter.target, 1);
    let array_frame_offset = descriptor_array_frame_offset(emitter, frame_size, visible_count);
    let container_ty = PhpType::Array(Box::new(PhpType::Mixed));

    abi::load_at_offset(emitter, array_arg_reg, array_frame_offset);
    crate::codegen_support::callable_invoker_args::emit_box_invoker_arg_clone_as_mixed(
        array_arg_reg,
        &container_ty,
        emitter,
    );
}

/// Transfers the boxed argument owner to the exception-safe descriptor invocation boundary.
fn emit_call_descriptor_invoker_from_wrapper(
    emitter: &mut Emitter,
    descriptor_reg: &str,
    invocation_scope_class_id: i64,
) {
    let descriptor_arg_reg = abi::int_arg_reg_name(emitter.target, 0);

    if descriptor_reg != descriptor_arg_reg {
        emitter.instruction(&format!("mov {}, {}", descriptor_arg_reg, descriptor_reg)); // pass the selected callable descriptor to the uniform invoker
    }
    abi::emit_load_int_immediate(
        emitter,
        abi::int_arg_reg_name(emitter.target, 2),
        invocation_scope_class_id,
    );
    abi::emit_call_label(emitter, "__rt_callable_invoke_owned_args");
}

/// Converts the descriptor invoker's boxed-Mixed result to the callback runtime return type.
fn emit_cast_descriptor_mixed_result_for_callback(
    emitter: &mut Emitter,
    return_ty: &PhpType,
    label_prefix: &str,
) {
    match return_ty.codegen_repr() {
        PhpType::Bool => {
            abi::emit_push_reg(emitter, abi::int_result_reg(emitter)); // preserve the owned Mixed callback result while casting to bool
            abi::emit_call_label(emitter, "__rt_mixed_cast_bool"); // convert the boxed callback result to PHP truthiness
            emit_release_preserved_mixed_result_after_cast(emitter, &PhpType::Bool);
        }
        PhpType::Int | PhpType::Resource(_) | PhpType::Pointer(_) => {
            abi::emit_push_reg(emitter, abi::int_result_reg(emitter)); // preserve the owned Mixed callback result while casting to int
            abi::emit_call_label(emitter, "__rt_mixed_cast_int"); // convert the boxed callback result to an integer value
            emit_release_preserved_mixed_result_after_cast(emitter, return_ty);
        }
        PhpType::Float => {
            abi::emit_push_reg(emitter, abi::int_result_reg(emitter)); // preserve the owned Mixed callback result while casting to float
            abi::emit_call_label(emitter, "__rt_mixed_cast_float"); // convert the boxed callback result to a floating-point value
            emit_release_preserved_mixed_result_after_cast(emitter, &PhpType::Float);
        }
        PhpType::Str => {
            emit_owned_descriptor_string_result(emitter, label_prefix);
        }
        PhpType::Void | PhpType::Never => {
            abi::emit_decref_if_refcounted(emitter, &PhpType::Mixed);
        }
        _ => {}
    }
}

/// Copies a borrowed string payload or scalar formatting result exactly once before releasing its box.
fn emit_owned_descriptor_string_result(emitter: &mut Emitter, label_prefix: &str) {
    let persist = format!("{label_prefix}_persist_string_result");
    let result = abi::int_result_reg(emitter);
    let (ptr_reg, len_reg) = abi::string_result_regs(emitter);
    abi::emit_push_reg(emitter, result);
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("cmp x0, #1");                                  // existing strings borrow the payload held by the saved Mixed owner
            emitter.instruction(&format!("b.eq {persist}"));                    // avoid the string cast's extra owned copy
        }
        Arch::X86_64 => {
            emitter.instruction("cmp rax, 1");                                  // identify an existing string before replacing the tag register
            emitter.instruction("mov rax, rdi");                                // adapt the borrowed string payload to the string-result ABI
            emitter.instruction(&format!("je {persist}"));                      // avoid allocating a string copy that persistence would duplicate
        }
    }
    abi::emit_load_temporary_stack_slot(emitter, result, 0);
    abi::emit_call_label(emitter, "__rt_mixed_cast_string");
    emitter.label(&persist);
    abi::emit_call_label(emitter, "__rt_str_persist");
    abi::emit_push_reg_pair(emitter, ptr_reg, len_reg);
    abi::emit_load_temporary_stack_slot(emitter, result, 16);
    abi::emit_decref_if_refcounted(emitter, &PhpType::Mixed);
    abi::emit_pop_reg_pair(emitter, ptr_reg, len_reg);
    abi::emit_release_temporary_stack(emitter, 16);
}

/// Releases the preserved boxed-Mixed result after a numeric cast and restores the cast value.
fn emit_release_preserved_mixed_result_after_cast(emitter: &mut Emitter, cast_ty: &PhpType) {
    abi::emit_push_result_value(emitter, cast_ty);
    abi::emit_load_temporary_stack_slot(emitter, abi::int_result_reg(emitter), 16);
    abi::emit_decref_if_refcounted(emitter, &PhpType::Mixed);
    match cast_ty.codegen_repr() {
        PhpType::Float => abi::emit_pop_float_reg(emitter, abi::float_result_reg(emitter)),
        _ => abi::emit_pop_reg(emitter, abi::int_result_reg(emitter)),
    }
    abi::emit_release_temporary_stack(emitter, 16);
}

/// Returns the local-frame offset for a spilled visible callback argument.
fn visible_arg_frame_offset(emitter: &Emitter, frame_size: usize, idx: usize) -> usize {
    match emitter.target.arch {
        Arch::AArch64 => frame_size - 16 - idx * 16,
        Arch::X86_64 => frame_arg_slot_offset(idx),
    }
}

/// Returns the local-frame offset for the temporary descriptor-invoker argument array.
fn descriptor_array_frame_offset(
    emitter: &Emitter,
    frame_size: usize,
    visible_count: usize,
) -> usize {
    match emitter.target.arch {
        Arch::AArch64 => frame_size - 16 - visible_count * 16,
        Arch::X86_64 => frame_arg_slot_offset(visible_count),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Asserts the x86_64 frame stores and reloads rbx in the same reserved slot.
    ///
    /// The frame keeps the local area at `[rsp, rbp]` after `push rbp`/`sub rsp, N`; the saved
    /// rbx slot must fit below `rbp`, the prologue must keep rsp 16-byte aligned at calls, and
    /// the spill must surround the PHP invoker call.
    fn assert_sysv_rbx_spill(asm: &str, name: &str) {
        let save_line = asm
            .lines()
            .find(|line| line.contains("[rbp - ") && line.trim_end().ends_with(", rbx"))
            .unwrap_or_else(|| panic!("{name}: rbx is not saved: {asm}"));
        let start = save_line.find("[rbp - ").unwrap() + "[rbp - ".len();
        let end = start + save_line[start..].find(']').unwrap();
        let offset: usize = save_line[start..end]
            .parse()
            .unwrap_or_else(|_| panic!("{name}: unreadable rbx slot: {save_line}"));
        let restore_line = format!("mov rbx, QWORD PTR [rbp - {offset}]");
        assert!(
            asm.contains(&restore_line),
            "{name}: rbx is not restored from its slot: {asm}"
        );
        let invoke = asm
            .find("__rt_callable_invoke_owned_args")
            .unwrap_or_else(|| panic!("{name}: missing invoker call: {asm}"));
        let save = asm.find(save_line).unwrap();
        let restore = asm.find(&restore_line).unwrap();
        assert!(
            save < invoke && invoke < restore,
            "{name}: the invoker call is not between the rbx spill and reload: {asm}"
        );
        let local_bytes: usize = asm
            .lines()
            .find_map(|line| line.trim().strip_prefix("sub rsp, ")?.parse().ok())
            .unwrap_or_else(|| panic!("{name}: missing prologue reserve: {asm}"));
        assert!(
            offset <= local_bytes,
            "{name}: rbx slot {offset} exceeds the {local_bytes}-byte local area: {asm}"
        );
        assert_eq!(local_bytes % 16, 0, "{name}: rsp is misaligned at calls: {asm}");
    }

    /// Asserts the AArch64 frame brackets the invoker call with its callee-saved register pairs.
    ///
    /// Foreign C owns x19-x22 under AAPCS64; the wrapper saves both pairs before the PHP
    /// invoker and restores them after it, like the x86_64 rbx spill. Each pair must stay
    /// inside the reserved frame and be 8-byte aligned.
    fn assert_aarch64_callee_saved(asm: &str, name: &str) {
        let invoke = asm
            .find("__rt_callable_invoke_owned_args")
            .unwrap_or_else(|| panic!("{name}: missing invoker call: {asm}"));
        let save_descriptor = asm
            .find("stp x19, x20, [sp, #")
            .unwrap_or_else(|| panic!("{name}: x19/x20 are not saved: {asm}"));
        let save_runtime = asm
            .find("stp x21, x22, [sp, #")
            .unwrap_or_else(|| panic!("{name}: x21/x22 are not saved: {asm}"));
        let restore_runtime = asm
            .find("ldp x21, x22, [sp, #")
            .unwrap_or_else(|| panic!("{name}: x21/x22 are not restored: {asm}"));
        let restore_descriptor = asm
            .find("ldp x19, x20, [sp, #")
            .unwrap_or_else(|| panic!("{name}: x19/x20 are not restored: {asm}"));
        assert!(
            save_descriptor < save_runtime && save_runtime < invoke,
            "{name}: callee-saved saves do not precede the invoker: {asm}"
        );
        assert!(
            invoke < restore_runtime && restore_runtime < restore_descriptor,
            "{name}: callee-saved restores do not follow the invoker: {asm}"
        );
        let frame_bytes: usize = asm
            .lines()
            .find_map(|line| line.trim().strip_prefix("sub sp, sp, #")?.trim().parse().ok())
            .unwrap_or_else(|| panic!("{name}: missing prologue reserve: {asm}"));
        let pair_offset = |prefix: &str| -> usize {
            let start = asm.find(prefix).unwrap() + prefix.len();
            let end = start + asm[start..].find(']').unwrap();
            asm[start..end].trim().parse().unwrap_or_else(|_| panic!("{name}: bad pair offset: {asm}"))
        };
        let descriptor_offset = pair_offset("stp x19, x20, [sp, #");
        let runtime_offset = pair_offset("stp x21, x22, [sp, #");
        assert_eq!(pair_offset("ldp x19, x20, [sp, #"), descriptor_offset, "{name}: {asm}");
        assert_eq!(pair_offset("ldp x21, x22, [sp, #"), runtime_offset, "{name}: {asm}");
        assert_eq!(descriptor_offset % 8, 0, "{name}: unaligned x19/x20 pair: {asm}");
        assert_eq!(runtime_offset % 8, 0, "{name}: unaligned x21/x22 pair: {asm}");
        assert!(
            descriptor_offset + 16 <= frame_bytes && runtime_offset + 16 <= frame_bytes,
            "{name}: callee-saved pair exceeds the {frame_bytes}-byte frame: {asm}"
        );
    }

    /// Existing string results bypass the allocating cast while scalar results still gain an owner.
    #[test]
    fn descriptor_string_results_only_persist_one_copy_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_owned_descriptor_string_result(&mut emitter, "test_callback");
            let asm = emitter.output();
            let branch = match target.arch {
                Arch::AArch64 => "b.eq test_callback_persist_string_result",
                Arch::X86_64 => "je test_callback_persist_string_result",
            };
            let unbox = asm.find("__rt_mixed_unbox").unwrap();
            let branch = asm.find(branch).unwrap();
            let cast = asm.find("__rt_mixed_cast_string").unwrap();
            let persist = asm.find("test_callback_persist_string_result:").unwrap();
            let release = asm.find("__rt_decref_mixed").unwrap();
            assert!(unbox < branch && branch < cast && cast < persist && persist < release, "{name}: {asm}");
            assert_eq!(asm.matches("__rt_str_persist").count(), 1, "{name}: {asm}");
        }
    }

    /// Callback and extern adapters transfer arguments to the protected helper on every target.
    #[test]
    fn descriptor_callback_wrappers_use_the_owned_argument_boundary() {
        let wrapper = DeferredCallbackWrapper {
            label: "test_owned_callback".to_string(),
            visible_arg_types: vec![PhpType::Int],
            target_visible_arg_types: None,
            capture_types: Vec::new(),
            descriptor_prefix_types: Vec::new(),
            descriptor_return_type: Some(PhpType::Bool),
            invocation_scope_class_id: 17,
        };
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_descriptor_callback_wrapper(&mut emitter, &wrapper, &PhpType::Bool);
            let asm = emitter.output();
            assert_eq!(asm.matches("__rt_callable_invoke_owned_args").count(), 1, "{name}: {asm}");
            let scope_arg = match Target::parse(name).unwrap().arch {
                Arch::AArch64 => "mov x2, #17",
                Arch::X86_64 => "mov rdx, 17",
            };
            let scope = asm
                .find(scope_arg)
                .unwrap_or_else(|| panic!("{name}: missing callback scope argument: {asm}"));
            let invoke = asm
                .find("__rt_callable_invoke_owned_args")
                .expect("descriptor boundary call");
            assert!(scope < invoke, "{name}: {asm}");
            match Target::parse(name).unwrap().arch {
                // Foreign C code owns rbx on SysV; the wrapper calls the PHP invoker, which
                // uses rbx as a scratch register, so it must spill and reload it.
                Arch::X86_64 => assert_sysv_rbx_spill(&asm, name),
                Arch::AArch64 => assert_aarch64_callee_saved(&asm, name),
            }
            assert!(!asm.lines().any(|line| {
                let instruction = line.trim_start();
                instruction.starts_with("blr ") || instruction.starts_with("call r")
            }), "{name}: {asm}");
            let trampoline = DeferredExternCallbackTrampoline {
                label: "test_owned_extern_callback".to_string(),
                descriptor_slot_label: "test_owned_extern_descriptor".to_string(),
                visible_arg_types: vec![PhpType::Int],
                return_type: PhpType::Bool,
            };
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_extern_callback_trampoline(&mut emitter, &trampoline);
            let asm = emitter.output();
            assert_eq!(asm.matches("__rt_callable_invoke_owned_args").count(), 1, "{name}: {asm}");
            let global_scope_arg = match Target::parse(name).unwrap().arch {
                Arch::AArch64 => "mov x2, #-1",
                Arch::X86_64 => "mov rdx, -1",
            };
            assert!(asm.contains(global_scope_arg), "{name}: {asm}");
            match Target::parse(name).unwrap().arch {
                // The extern trampoline is entered from foreign C too; rbx must survive it.
                Arch::X86_64 => assert_sysv_rbx_spill(&asm, name),
                Arch::AArch64 => assert_aarch64_callee_saved(&asm, name),
            }
        }
    }
}
