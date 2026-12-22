//! Purpose:
//! Builds a packed variadic collector from an associative argument container.
//!
//! Called from:
//! - `super::emit_loaded_assoc_variadic_array_arg()`.
//!
//! Key details:
//! - The callee body is compiled for packed storage, so handing it the hash the dynamic
//!   collectors receive makes `foreach` and `...$n` read the hash header as elements.
//! - An `array<mixed>` collector is a hash only when a name reaches it
//!   (`emit_branch_if_unbound_name`); a positional tail is packed, as every other call builds it.
//! - For a scalar collector `emit_reject_invalid_named_arguments` already refused every string key
//!   it cannot hold: the string keys met here name regular parameters that were bound before.
//! - The collector is recorded as an invoker owner before the first conversion, and its length
//!   grows one stored element at a time, so an element conversion that throws releases exactly
//!   the elements stored so far.

use super::*;

/// Scratch slot holding the hash iterator's resume cursor.
const CURSOR_OFF: usize = 0;
/// Scratch slot holding the number of elements stored so far.
const COUNT_OFF: usize = 8;
/// Bytes reserved above the pushed collector for the two slots.
const SCRATCH_BYTES: usize = 16;
/// Bytes one pushed element occupies on the temporary stack.
const ELEMENT_SLOT_BYTES: usize = 16;

/// Returns whether the callee reads its by-value collector as packed, statically typed storage.
pub(super) fn is_static_indexed(sig: &FunctionSig, shape: &InvokerParamShape) -> bool {
    !shape.collector_needs_count
        && !variadic_param_is_by_ref(sig)
        && crate::types::signatures::variadic_needs_descriptor_container(sig)
}

/// Returns whether the callee's by-value collector is `array<mixed>`, which reads both a packed
/// array and, when the call passed names, a hash.
pub(super) fn is_mixed_indexed(sig: &FunctionSig, shape: &InvokerParamShape) -> bool {
    !shape.collector_needs_count
        && !variadic_param_is_by_ref(sig)
        && crate::types::signatures::variadic_param_index(sig).is_some_and(|index| {
            matches!(&sig.params[index].1, PhpType::Array(element)
                if element.codegen_repr() == PhpType::Mixed)
        })
}

/// Branches to `named_label` when the container holds a name no regular parameter declares, so
/// the collector has to keep it. Falls through for a purely positional tail.
pub(super) fn emit_branch_if_unbound_name(
    source_hash_reg: &str,
    sig: &FunctionSig,
    shape: &InvokerParamShape,
    named_label: &str,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) {
    const SCAN_BYTES: usize = 32;
    const KEY_PTR_OFF: usize = 8;
    const KEY_LEN_OFF: usize = 16;
    let loop_label = ctx.next_label("collector_name_scan_loop");
    let done_label = ctx.next_label("collector_name_scan_done");
    abi::emit_reserve_temporary_stack(emitter, SCAN_BYTES);
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_store_zero_to_address(emitter, "sp", CURSOR_OFF);
            emitter.label(&loop_label);
            emitter.instruction(&format!("mov x0, {source_hash_reg}"));         // pass the argument hash to the entry walk
            abi::emit_load_temporary_stack_slot(emitter, "x1", CURSOR_OFF);
            abi::emit_call_label(emitter, "__rt_hash_iter_next_value");
            emitter.instruction("cmn x0, #1");                                  // did the iterator return the -1 end sentinel?
            emit_named_scan_branch(emitter, true, &done_label);
            abi::emit_store_to_address(emitter, "x0", "sp", CURSOR_OFF);
            abi::emit_store_to_address(emitter, "x1", "sp", KEY_PTR_OFF);
            abi::emit_store_to_address(emitter, "x2", "sp", KEY_LEN_OFF);
            emitter.instruction("cmn x2, #1");                                  // key length -1 marks a positional entry
            emit_named_scan_branch(emitter, true, &loop_label);
        }
        Arch::X86_64 => {
            abi::emit_store_zero_to_address(emitter, "rsp", CURSOR_OFF);
            emitter.label(&loop_label);
            emitter.instruction(&format!("mov rdi, {source_hash_reg}"));        // pass the argument hash to the entry walk
            abi::emit_load_temporary_stack_slot(emitter, "rsi", CURSOR_OFF);
            abi::emit_call_label(emitter, "__rt_hash_iter_next_value");
            emitter.instruction("cmp rax, -1");                                 // did the iterator return the -1 end sentinel?
            emit_named_scan_branch(emitter, true, &done_label);
            abi::emit_store_to_address(emitter, "rax", "rsp", CURSOR_OFF);
            abi::emit_store_to_address(emitter, "rdi", "rsp", KEY_PTR_OFF);
            abi::emit_store_to_address(emitter, "rdx", "rsp", KEY_LEN_OFF);
            emitter.instruction("cmp rdx, -1");                                 // key length -1 marks a positional entry
            emit_named_scan_branch(emitter, true, &loop_label);
        }
    }
    for (name, _) in sig.params.iter().take(shape.visible_regular) {
        emit_branch_if_key_matches_param(
            name, KEY_PTR_OFF, KEY_LEN_OFF, &loop_label, emitter, data,
        );
    }
    abi::emit_release_temporary_stack(emitter, SCAN_BYTES);
    abi::emit_jump(emitter, named_label);
    emitter.label(&done_label);
    abi::emit_release_temporary_stack(emitter, SCAN_BYTES);
}

/// Pushes a packed collector holding every positional entry past the regular parameters, each
/// converted to `target_elem_ty`, and returns its PHP type.
#[allow(clippy::too_many_arguments)]
pub(super) fn push_from_hash(
    source_hash_reg: &str,
    source_elem_ty: &PhpType,
    target_elem_ty: &PhpType,
    shape: &InvokerParamShape,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) -> PhpType {
    let collector_ty = PhpType::Array(Box::new(target_elem_ty.clone()));
    let element_size = target_elem_ty.stack_size();
    let loop_label = ctx.next_label("packed_collector_loop");
    let done_label = ctx.next_label("packed_collector_done");

    // -- allocate a packed array that can hold every container entry --
    let capacity_reg = abi::int_arg_reg_name(emitter.target, 0);
    let size_reg = abi::int_arg_reg_name(emitter.target, 1);
    abi::emit_load_from_address(emitter, capacity_reg, source_hash_reg, 0);
    emit_add_usize(emitter, capacity_reg, 1);
    abi::emit_load_int_immediate(emitter, size_reg, element_size as i64);
    abi::emit_call_label(emitter, "__rt_array_new");
    crate::codegen::emit_array_value_type_stamp(
        emitter,
        abi::int_result_reg(emitter),
        target_elem_ty,
    );
    abi::emit_push_reg(emitter, abi::int_result_reg(emitter));
    ctx.argument_owners.record_pushed(shape.variadic_owner_index(), &collector_ty, emitter);
    abi::emit_reserve_temporary_stack(emitter, SCRATCH_BYTES);
    let stack_reg = match emitter.target.arch {
        Arch::AArch64 => "sp",
        Arch::X86_64 => "rsp",
    };
    for offset in [CURSOR_OFF, COUNT_OFF] {
        abi::emit_store_zero_to_address(emitter, stack_reg, offset);
    }

    emitter.label(&loop_label);
    emit_next_tail_entry(
        source_hash_reg, shape.visible_regular, stack_reg, &loop_label, &done_label, emitter,
    );
    // -- convert the entry into an owned element, then move it into the collector --
    push_loaded_hash_value_arg(source_elem_ty, Some(target_elem_ty), emitter, ctx, data);
    emit_append_pushed_element(element_size, stack_reg, emitter);
    abi::emit_release_temporary_stack(emitter, ELEMENT_SLOT_BYTES);
    abi::emit_jump(emitter, &loop_label);

    emitter.label(&done_label);
    abi::emit_release_temporary_stack(emitter, SCRATCH_BYTES);
    collector_ty
}

/// Advances to the next positional entry past the regular parameters and leaves its payload in
/// the registers `raw_hash_value_regs` names.
fn emit_next_tail_entry(
    source_hash_reg: &str,
    visible_regular: usize,
    stack_reg: &str,
    loop_label: &str,
    done_label: &str,
    emitter: &mut Emitter,
) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("mov x0, {source_hash_reg}"));         // pass the argument hash to the entry walk
            abi::emit_load_temporary_stack_slot(emitter, "x1", CURSOR_OFF);
            abi::emit_call_label(emitter, "__rt_hash_iter_next_value");
            emitter.instruction("cmn x0, #1");                                  // did the iterator return the -1 end sentinel?
            emitter.instruction(&format!("b.eq {done_label}"));                 // stop once every entry was visited
            abi::emit_store_to_address(emitter, "x0", stack_reg, CURSOR_OFF);
            emitter.instruction("cmn x2, #1");                                  // key length -1 marks a positional entry
            emitter.instruction(&format!("b.ne {loop_label}"));                 // a name here was already bound to its parameter
            abi::emit_load_int_immediate(emitter, "x9", visible_regular as i64);
            emitter.instruction("cmp x1, x9");                                  // does the position belong to a regular parameter?
            emitter.instruction(&format!("b.lt {loop_label}"));                 // skip the positions already bound
            emitter.instruction("mov x1, x3");                                  // stage the entry payload's low word
            emitter.instruction("mov x2, x4");                                  // stage the entry payload's high word
            emitter.instruction("mov x3, x5");                                  // stage the entry payload's runtime tag
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov rdi, {source_hash_reg}"));        // pass the argument hash to the entry walk
            abi::emit_load_temporary_stack_slot(emitter, "rsi", CURSOR_OFF);
            abi::emit_call_label(emitter, "__rt_hash_iter_next_value");
            emitter.instruction("cmp rax, -1");                                 // did the iterator return the -1 end sentinel?
            emitter.instruction(&format!("je {done_label}"));                   // stop once every entry was visited
            abi::emit_store_to_address(emitter, "rax", stack_reg, CURSOR_OFF);
            emitter.instruction("cmp rdx, -1");                                 // key length -1 marks a positional entry
            emitter.instruction(&format!("jne {loop_label}"));                  // a name here was already bound to its parameter
            abi::emit_load_int_immediate(emitter, "r10", visible_regular as i64);
            emitter.instruction("cmp rdi, r10");                                // does the position belong to a regular parameter?
            emitter.instruction(&format!("jl {loop_label}"));                   // skip the positions already bound
            emitter.instruction("mov rdi, rcx");                                // stage the entry payload's low word
            emitter.instruction("mov rsi, r8");                                 // stage the entry payload's high word
            emitter.instruction("mov rcx, r9");                                 // stage the entry payload's runtime tag
        }
    }
}

/// Moves the element on top of the temporary stack into the collector's next slot and publishes
/// the new length.
fn emit_append_pushed_element(element_size: usize, stack_reg: &str, emitter: &mut Emitter) {
    let count_slot = ELEMENT_SLOT_BYTES + COUNT_OFF;
    let collector_slot = ELEMENT_SLOT_BYTES + SCRATCH_BYTES;
    let shift = if element_size == 16 { 4 } else { 3 };
    let (count, collector, dest, word) = match emitter.target.arch {
        Arch::AArch64 => ("x9", "x10", "x11", "x12"),
        Arch::X86_64 => ("r10", "r11", "rax", "rcx"),
    };
    abi::emit_load_temporary_stack_slot(emitter, count, count_slot);
    abi::emit_load_temporary_stack_slot(emitter, collector, collector_slot);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("add {dest}, {collector}, {count}, lsl #{shift}")); // address the next element relative to the array header
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov {dest}, {count}"));               // start the element offset from the stored count
            emitter.instruction(&format!("shl {dest}, {shift}"));               // scale the count to the element stride
            emitter.instruction(&format!("add {dest}, {collector}"));           // address the next element relative to the array header
        }
    }
    // Every pushed element keeps its words in array order, floats included.
    for offset in (0..element_size).step_by(8) {
        abi::emit_load_temporary_stack_slot(emitter, word, offset);
        abi::emit_store_to_address(emitter, word, dest, 24 + offset);
    }
    emit_add_usize(emitter, count, 1);
    abi::emit_store_to_address(emitter, count, collector, 0);
    abi::emit_store_to_address(emitter, count, stack_reg, count_slot);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen::platform::Target;

    /// Builds the signature of `(int $x, T ...$rest)` with the collector stored as `array<T>`.
    fn collector_sig(element: PhpType) -> FunctionSig {
        FunctionSig {
            params: vec![
                ("x".to_string(), PhpType::Int),
                ("rest".to_string(), PhpType::Array(Box::new(element))),
            ],
            param_type_exprs: vec![None; 2],
            param_attributes: vec![Vec::new(); 2],
            defaults: vec![None; 2],
            return_type: PhpType::Void,
            declared_params: vec![true, true],
            ref_params: vec![false, false],
            variadic: Some("rest".to_string()),
            declared_return: false,
            by_ref_return: false,
            deprecation: None,
            is_generator: false,
        }
    }

    /// Every target gives a scalar collector packed storage only, and an `array<mixed>` one the
    /// storage its runtime keys need.
    #[test]
    fn assoc_containers_build_the_storage_the_collector_reads() {
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for (element, scalar) in [
                (PhpType::Int, true),
                (PhpType::Float, true),
                (PhpType::Str, true),
                (PhpType::Mixed, false),
            ] {
                let sig = collector_sig(element.clone());
                let shape = InvokerParamShape::of(&sig);
                let mut emitter = Emitter::new(Target::parse(target).unwrap());
                let owners = InvokerArgumentOwners::new(INVOKER_BOUNDARY_FRAME_SIZE, 2);
                let mut ctx = InvokerEmitContext::new(
                    "packed_collector", owners, false, false, Vec::new(), emitter.target,
                );
                let (hash_reg, count_reg) = match emitter.target.arch {
                    Arch::AArch64 => ("x20", "x21"),
                    Arch::X86_64 => ("r13", "r14"),
                };
                let ty = emit_loaded_assoc_variadic_array_arg(
                    hash_reg, &PhpType::Mixed, &sig, &shape, count_reg,
                    &mut emitter, &mut ctx, &mut DataSection::new(),
                );
                let asm = emitter.output();
                assert_eq!(matches!(ty, PhpType::Array(_)), scalar, "{target}: {element:?}");
                assert!(asm.contains("__rt_array_new"), "{target}: {element:?}");
                assert_eq!(asm.contains("__rt_hash_new"), !scalar, "{target}: {element:?}");
            }
        }
    }
}
