//! Purpose:
//! Owns temporary string-result handoffs shared between runtime helpers and builtin lowering.
//!
//! Called from:
//! - Socket runtime producers, their optional output consumers and fixed runtime data emission.
//! - Typed property lowering when a converted string becomes a new slot owner.
//!
//! Key details:
//! - Publishing retires any unconsumed predecessor before the new owner becomes observable.
//! - Taking clears storage and transfers the sole owner in canonical string-result registers.
//! - Discarding closes optional-output paths that otherwise leave a hidden global owner alive.

use crate::{abi, Arch, Emitter, FrameOffset, RecordOffset, ValueTag, data::StaticStorage};
use crate::{frame_owners, owner_layout::EvalResultWords};
use crate::values::mixed_boxing::RETIRE_STRING_OWNER_HELPER;

/// Native result shape protected while a stacked byte owner is retired.
#[derive(Clone, Copy)]
pub enum PreservedResult {
    /// One integer or pointer result register.
    Word,
    /// The canonical string pointer and length result pair.
    String,
}

/// Retires the byte owner in the caller's top stack slot while preserving the current result.
pub fn emit_retire_stacked_bytes_preserving_result(
    emitter: &mut impl Emitter,
    shape: PreservedResult,
) {
    let result = emitter.int_result_reg();
    let (pointer, length) = emitter.string_result_regs();
    match shape {
        PreservedResult::Word => emitter.emit_push_reg(result),
        PreservedResult::String => emitter.emit_push_reg_pair(pointer, length),
    }
    emitter.emit_load_temporary_stack_slot(result, 16);
    emitter.emit_call_label("__rt_heap_free_safe");
    match shape {
        PreservedResult::Word => emitter.emit_pop_reg(result),
        PreservedResult::String => emitter.emit_pop_reg_pair(pointer, length),
    }
    emitter.emit_release_temporary_stack(16);
}

/// Clears an ABI result consisting of a byte pointer, length and optional independent owner.
pub fn emit_clear_native_string_result(emitter: &mut impl Emitter, out: &str) {
    if emitter.arch() == Arch::AArch64 {
        emitter.instruction(&format!("stp xzr, xzr, [{out}]"));                 // expose neither borrowed bytes nor a length yet
        emitter.emit_store_zero_to_address(out, 16);
    } else {
        for offset in [0, 8, 16] {
            emitter.instruction(&format!("mov QWORD PTR [{out} + {offset}], 0")); // clear one word of the caller's result
        }
    }
}

/// Publishes the ABI byte view and its optional owner without retaining either.
pub fn emit_publish_native_string_result(emitter: &mut impl Emitter, out: &str, owner: Option<&str>) {
    let (pointer, length) = emitter.string_result_regs();
    if emitter.arch() == Arch::AArch64 {
        emitter.instruction(&format!("stp {pointer}, {length}, [{out}]"));      // publish the borrowed view of the bytes
    } else {
        emitter.emit_store_to_address(pointer, out, 0);
        emitter.emit_store_to_address(length, out, 8);
    }
    if let Some(owner) = owner {
        emitter.emit_store_to_address(owner, out, 16);
    } else {
        emitter.emit_store_zero_to_address(out, 16);
    }
}

/// Detaches a borrowed string from the Mixed box that supplied the unboxed pair.
pub fn emit_persist_unboxed_string(emitter: &mut impl Emitter) {
    let arch = emitter.arch();
    let (pointer, _) = emitter.string_result_regs();
    let payload = crate::values::mixed_unbox::payload_low_result_reg(arch);
    if pointer != payload {
        emitter.emit_reg_move(pointer, payload);
    }
    emitter.emit_call_label("__rt_str_persist");
}

/// Stores the text a string cast just returned in `owner` when the cast reports it as an
/// owned copy, and zero otherwise. The text registers are left as the cast returned them.
pub fn emit_stage_cast_owner(emitter: &mut impl Emitter, owner: FrameOffset) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("cmp x15, #0");                                 // did the cast return an owned copy?
            emitter.instruction("csel x10, x1, xzr, ne");                       // an owned text is freed after the comparison
            abi::store_at_offset(emitter, "x10", owner.bytes());
        }
        Arch::X86_64 => {
            emitter.instruction("xor r10d, r10d");                              // a borrowed text has no owner to free
            emitter.instruction("test r11, r11");                               // did the cast return an owned copy?
            emitter.instruction("cmovnz r10, rax");                             // an owned text is freed after the comparison
            abi::store_at_offset(emitter, "r10", owner.bytes());
        }
    }
}

/// Frame storage for comparing two casts whose strings can independently own bytes.
pub struct FramedStringComparison {
    /// Borrowed view of the first cast's bytes, spilled across the second cast.
    pub left_bytes: [FrameOffset; 2],
    /// Optional byte owners, initialized before either cast can run.
    pub owners: [FrameOffset; 2],
    /// Preserves the equality result across cleanup calls.
    pub result: FrameOffset,
}

impl FramedStringComparison {
    /// Initializes both cleanup slots so unwinding from either cast can use one path.
    pub fn emit_clear(&self, emitter: &mut impl Emitter) {
        for slot in self.owners {
            frame_owners::emit_clear(emitter, slot);
        }
    }

    /// Casts the two boxes, retires their owned text and consumes the second input.
    pub fn emit_compare(&self, emitter: &mut impl Emitter, left: FrameOffset, right: FrameOffset) {
        let result = emitter.int_result_reg();
        let (pointer, length) = emitter.string_result_regs();
        emitter.load_at_offset(result, left.bytes());
        emitter.emit_call_label("__rt_mixed_cast_string");
        emit_stage_cast_owner(emitter, self.owners[0]);
        emitter.store_at_offset(pointer, self.left_bytes[0].bytes());
        emitter.store_at_offset(length, self.left_bytes[1].bytes());

        emitter.load_at_offset(result, right.bytes());
        emitter.emit_call_label("__rt_mixed_cast_string");
        emit_stage_cast_owner(emitter, self.owners[1]);
        let left_registers = match emitter.arch() {
            Arch::AArch64 => {
                emitter.instruction("mov x3, x1");                              // preserve the right cast pointer
                emitter.instruction("mov x4, x2");                              // preserve the right cast length
                ["x1", "x2"]
            }
            Arch::X86_64 => {
                emitter.instruction("mov rcx, rdx");                            // preserve the right cast length
                emitter.instruction("mov rdx, rax");                            // preserve the right cast pointer
                ["rdi", "rsi"]
            }
        };
        for (register, slot) in left_registers.into_iter().zip(self.left_bytes) {
            emitter.load_at_offset(register, slot.bytes());
        }
        emitter.emit_call_label("__rt_str_eq");
        emitter.store_at_offset(result, self.result.bytes());
        self.emit_release(emitter);
        frame_owners::emit_release(emitter, right, "__rt_decref_mixed");
        emitter.load_at_offset(result, self.result.bytes());
    }

    /// Releases the cast bytes still owned by this frame on normal or exceptional exit.
    pub fn emit_release(&self, emitter: &mut impl Emitter) {
        for slot in self.owners {
            frame_owners::emit_release(emitter, slot, RETIRE_STRING_OWNER_HELPER);
        }
    }
}

/// A pointer/length pair whose pointer owns one runtime string allocation.
#[derive(Clone, Copy)]
pub struct OwnedStringHandoff {
    /// Storage holding the owned byte pointer.
    pub pointer: StaticStorage,
    /// Storage holding the byte length.
    pub length: StaticStorage,
}

impl OwnedStringHandoff {
    /// Declares both words used by the handoff.
    pub fn append_storage(self, out: &mut String, target: &impl crate::data::DataTarget) {
        self.pointer.append(out, target);
        self.length.append(out, target);
    }

    /// Replaces the handoff from a live pointer/length pair and retires any stale owner.
    pub fn emit_publish(self, emitter: &mut impl Emitter, pointer: &str, length: &str) {
        emitter.emit_push_reg_pair(pointer, length);
        let previous = emitter.int_result_reg();
        emitter.emit_load_symbol_to_reg(previous, self.pointer.symbol, 0);
        let new_pointer = emitter.secondary_scratch_reg();
        let new_length = emitter.tertiary_scratch_reg();
        emitter.emit_load_temporary_stack_slot(new_pointer, 0);
        emitter.emit_load_temporary_stack_slot(new_length, 8);
        emitter.emit_store_reg_to_symbol(new_pointer, self.pointer.symbol, 0);
        emitter.emit_store_reg_to_symbol(new_length, self.length.symbol, 0);
        emitter.emit_call_label("__rt_heap_free_safe");
        emitter.emit_release_temporary_stack(16);
    }

    /// Takes the published owner into canonical string-result registers and clears storage.
    pub fn emit_take(self, emitter: &mut impl Emitter) {
        let (pointer, length) = emitter.string_result_regs();
        emitter.emit_load_symbol_to_reg(pointer, self.pointer.symbol, 0);
        emitter.emit_load_symbol_to_reg(length, self.length.symbol, 0);
        emitter.emit_store_zero_to_symbol(self.pointer.symbol, 0);
        emitter.emit_store_zero_to_symbol(self.length.symbol, 0);
    }

    /// Clears the handoff and retires its owner when an optional output is absent or fails.
    pub fn emit_discard(self, emitter: &mut impl Emitter) {
        let pointer = emitter.int_result_reg();
        emitter.emit_load_symbol_to_reg(pointer, self.pointer.symbol, 0);
        emitter.emit_store_zero_to_symbol(self.pointer.symbol, 0);
        emitter.emit_store_zero_to_symbol(self.length.symbol, 0);
        emitter.emit_call_label("__rt_heap_free_safe");
    }
}

/// Peer address returned by `stream_socket_accept` before optional-output publication.
pub const ACCEPT_PEER: OwnedStringHandoff = OwnedStringHandoff {
    pointer: StaticStorage { symbol: "_accept_peer_ptr", bytes: 8 },
    length: StaticStorage { symbol: "_accept_peer_len", bytes: 8 },
};

/// Sender address returned by `stream_socket_recvfrom` before optional-output publication.
pub const RECVFROM_ADDRESS: OwnedStringHandoff = OwnedStringHandoff {
    pointer: StaticStorage { symbol: "_recvfrom_addr_ptr", bytes: 8 },
    length: StaticStorage { symbol: "_recvfrom_addr_len", bytes: 8 },
};

/// Declares every socket string handoff owned by Memoir.
pub fn append_socket_storage(out: &mut String, target: &impl crate::data::DataTarget) {
    ACCEPT_PEER.append_storage(out, target);
    RECVFROM_ADDRESS.append_storage(out, target);
}

/// Persists an owned string result, freeing its original bytes only when a copy was made.
pub fn emit_persist_owned_string_result(emitter: &mut impl Emitter, adopted: &str) {
    const SOURCE_POINTER: usize = 0;
    const SOURCE_LENGTH: usize = 8;
    const PERSISTED_POINTER: usize = 16;
    const PERSISTED_LENGTH: usize = 24;
    const STACK_BYTES: usize = 32;

    let (pointer, length) = emitter.string_result_regs();
    let original = emitter.int_result_reg();
    let persisted = emitter.secondary_scratch_reg();
    emitter.emit_reserve_temporary_stack(STACK_BYTES);
    emitter.emit_store_to_sp(pointer, SOURCE_POINTER);
    emitter.emit_store_to_sp(length, SOURCE_LENGTH);
    emitter.emit_call_label("__rt_str_persist");
    emitter.emit_store_to_sp(pointer, PERSISTED_POINTER);
    emitter.emit_store_to_sp(length, PERSISTED_LENGTH);
    emitter.emit_load_temporary_stack_slot(original, SOURCE_POINTER);
    emitter.emit_load_temporary_stack_slot(persisted, PERSISTED_POINTER);
    emit_branch_if_same_pointer(emitter, original, persisted, adopted);
    emitter.emit_call_label("__rt_heap_free_safe");
    emitter.label(adopted);
    emitter.emit_load_temporary_stack_slot(pointer, PERSISTED_POINTER);
    emitter.emit_load_temporary_stack_slot(length, PERSISTED_LENGTH);
    emitter.emit_release_temporary_stack(STACK_BYTES);
}

/// Stages a converted array element in the caller's slots while retiring copied cast bytes.
pub fn emit_stage_array_string_result(emitter: &mut impl Emitter, adopted: &str) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("str x1, [sp, #8]");                            // preserve the temporary cast pointer
            emitter.instruction("bl __rt_str_persist");                         // adopt or copy the cast result
            emitter.instruction("stp x1, x2, [sp, #16]");                       // stage the independently owned pointer and length
            emitter.instruction("ldr x0, [sp, #8]");                            // reload the cast pointer for retirement
            emitter.instruction("cmp x0, x1");                                  // persistence may adopt a transient block
            emitter.instruction(&format!("b.eq {adopted}"));                    // keep the block the result now owns
        }
        Arch::X86_64 => {
            emitter.instruction("mov QWORD PTR [rsp + 8], rax");                // preserve the temporary cast pointer
            emitter.instruction("call __rt_str_persist");                       // adopt or copy the cast result
            emitter.instruction("mov QWORD PTR [rsp + 16], rax");               // stage the independently owned pointer
            emitter.instruction("mov QWORD PTR [rsp + 24], rdx");               // stage the persisted byte length
            emitter.instruction("mov rax, QWORD PTR [rsp + 8]");                // reload the cast pointer for retirement
            emitter.instruction("cmp rax, QWORD PTR [rsp + 16]");               // persistence may adopt a transient block
            emitter.instruction(&format!("je {adopted}"));                      // keep the block the result now owns
        }
    }
    emitter.emit_call_label("__rt_heap_free");
    emitter.label(adopted);
}

/// Retires optional bytes in an architecture-native frame slot before reuse or return.
/// AArch64 slots are SP-relative. SysV slots are positive distances below RBP.
pub fn emit_retire_optional_string(
    emitter: &mut impl Emitter, spill: usize, empty: &str, reusable: bool,
) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldr x0, [sp, #{spill}]"));            // load an independent owner or empty slot
            emitter.instruction(&format!("cbz x0, {empty}"));                   // skip empty storage
            if reusable {
                emitter.instruction(&format!("str xzr, [sp, #{spill}]"));       // clear the owner before the slot is reused
            }
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {spill}]")); // load an independent owner or empty slot
            emitter.instruction("test rax, rax");                               // check whether a temporary was recorded
            emitter.instruction(&format!("jz {empty}"));                        // skip empty storage
            if reusable {
                emitter.instruction(&format!("mov QWORD PTR [rbp - {spill}], 0")); // clear the owner before reuse
            }
        }
    }
    emitter.emit_call_label("__rt_heap_free_safe");
}

/// Boxes a persisted string and retires the independent source allocation after the copy.
pub fn emit_box_persisted_string_result(emitter: &mut impl Emitter) {
    const SOURCE_POINTER: usize = 0;
    const BOX: usize = 16;
    const STACK_BYTES: usize = 32;

    let (pointer, _) = emitter.string_result_regs();
    let result = emitter.int_result_reg();
    emitter.emit_reserve_temporary_stack(STACK_BYTES);
    emitter.emit_store_to_sp(pointer, SOURCE_POINTER);
    crate::values::mixed_boxing::emit_string(emitter);
    emitter.emit_store_to_sp(result, BOX);
    emitter.emit_load_temporary_stack_slot(result, SOURCE_POINTER);
    emitter.emit_call_label("__rt_heap_free_safe");
    emitter.emit_load_temporary_stack_slot(result, BOX);
    emitter.emit_release_temporary_stack(STACK_BYTES);
}

/// Copies a validated eval string result before detaching and retiring its box.
pub fn emit_consume_eval_string_result(emitter: &mut impl Emitter, record: RecordOffset) {
    let result = emitter.int_result_reg();
    let (pointer, length) = emitter.string_result_regs();
    emitter.emit_load_temporary_stack_slot(result, record.bytes() + EvalResultWords::VALUE_CELL);
    emitter.emit_call_label("__rt_mixed_unbox");
    if emitter.arch() == Arch::X86_64 {
        emitter.emit_reg_move(pointer, emitter.int_arg_reg_name(0));
    }
    emitter.emit_call_label("__rt_str_persist");
    emitter.emit_push_reg_pair(pointer, length);
    EvalResultWords::emit_take_stack_cell(emitter, RecordOffset::new(record.bytes() + 16));
    emitter.emit_call_label("__rt_decref_mixed");
    emitter.emit_pop_reg_pair(pointer, length);
}

/// Skips original-owner retirement when persistence adopted the exact source allocation.
fn emit_branch_if_same_pointer(emitter: &mut impl Emitter, left: &str, right: &str, adopted: &str) {
    emitter.instruction(&format!("cmp {left}, {right}"));                       // compare the original and persisted byte pointers
    let branch = if emitter.arch() == Arch::AArch64 { "b.eq" } else { "je" };
    emitter.instruction(&format!("{branch} {adopted}"));                        // the adopted allocation belongs to the result
}

/// Frame slots for a persisted string and its independent post-copy owner.
#[derive(Clone, Copy)]
pub struct FramedStringResult {
    /// String pointer returned to the caller.
    pub pointer: usize,
    /// Byte length returned to the caller.
    pub length: usize,
    /// Pointer the caller retires after using the bytes.
    pub owner: usize,
}

impl FramedStringResult {
    /// Persists the current string result and publishes the pair and its owner.
    fn emit_persist(self, emitter: &mut impl Emitter) {
        let (pointer, length) = emitter.string_result_regs();
        abi::emit_call_label(emitter, "__rt_str_persist");
        abi::store_at_offset(emitter, pointer, self.pointer);
        abi::store_at_offset(emitter, length, self.length);
        abi::store_at_offset(emitter, pointer, self.owner);
    }

    /// Persists a native method result and retires the original if persistence did not adopt it.
    pub fn emit_adopt_native(self, emitter: &mut impl Emitter, original: usize, done: &str) {
        let (pointer, _) = emitter.string_result_regs();
        let old = abi::secondary_scratch_reg(emitter);
        abi::store_at_offset(emitter, pointer, original);
        self.emit_persist(emitter);
        abi::load_at_offset(emitter, old, original);
        emit_branch_if_same_pointer(emitter, pointer, old, done);
        abi::emit_reg_move(emitter, abi::int_result_reg(emitter), old);
        abi::emit_call_label(emitter, "__rt_heap_free_safe");
    }
}

/// Owns the temporary input and result of an eval-backed string conversion.
#[derive(Clone, Copy)]
pub struct EvalStringResult {
    /// Frame distance to the first byte of the ABI result record.
    pub record: usize,
    /// Temporary boxed receiver or a borrowed input box.
    pub input: usize,
    /// Nonzero only when the temporary receiver is owned.
    pub owned_input: usize,
    /// Destination for the persisted string bytes.
    pub output: FramedStringResult,
}

impl EvalStringResult {
    /// Initializes the bridge record and passes its address as the final ABI argument.
    pub fn emit_prepare(self, emitter: &mut impl Emitter) {
        for field in [EvalResultWords::KIND, EvalResultWords::VALUE_CELL, EvalResultWords::ERROR] {
            frame_owners::emit_clear(emitter, FrameOffset::new(self.record - field));
        }
        abi::emit_frame_slot_address(emitter, abi::int_arg_reg_name(emitter, 2), self.record);
    }

    /// Persists a successful string or transfers a returned Throwable into native unwinding.
    pub fn emit_receive(
        self,
        emitter: &mut impl Emitter,
        prefix: &str,
        missing: &str,
        done: &str,
    ) {
        let success = format!("{prefix}_result");
        let throwable = format!("{prefix}_throwable");
        let invalid = format!("{prefix}_invalid");
        let result = abi::int_result_reg(emitter);
        let value = FrameOffset::new(self.record - EvalResultWords::VALUE_CELL);
        abi::emit_branch_if_int_result_zero(emitter, &success);
        match emitter.arch() {
            Arch::AArch64 => {
                emitter.instruction("cmp x0, #3");                              // check for an uncaught eval Throwable
                emitter.instruction(&format!("b.eq {throwable}"));              // consume the exception result
            }
            Arch::X86_64 => {
                emitter.instruction("cmp rax, 3");                              // check for an uncaught eval Throwable
                emitter.instruction(&format!("je {throwable}"));                // consume the exception result
            }
        }
        self.emit_retire_input(emitter, &format!("{prefix}_missing_input"), false);
        abi::emit_jump(emitter, missing);
        emitter.label(&success);
        abi::load_at_offset(emitter, result, value.bytes());
        abi::emit_call_label(emitter, "__rt_mixed_unbox");
        crate::emit_compare_value_tag(emitter, result, ValueTag::STRING);
        match emitter.arch() {
            Arch::AArch64 => emitter.instruction(&format!("b.ne {invalid}")),   // reject a non-string result
            Arch::X86_64 => emitter.instruction(&format!("jne {invalid}")),     // reject a non-string result
        }
        if emitter.arch() == Arch::X86_64 {
            abi::emit_reg_move(emitter, result, "rdi");
        }
        self.output.emit_persist(emitter);
        frame_owners::emit_release(emitter, value, "__rt_decref_any");
        self.emit_retire_input(emitter, &format!("{prefix}_success_input"), false);
        abi::emit_jump(emitter, done);
        emitter.label(&invalid);
        frame_owners::emit_release(emitter, value, "__rt_decref_any");
        self.emit_retire_input(emitter, &format!("{prefix}_invalid_input"), false);
        abi::emit_jump(emitter, missing);
        emitter.label(&throwable);
        frame_owners::emit_take(emitter, FrameOffset::new(self.record - EvalResultWords::ERROR));
        abi::emit_call_label(emitter, "__rt_throwable_take_boxed");
        crate::exception_state::ACTIVE_EXCEPTION.emit_publish(emitter, result);
        self.emit_retire_input(emitter, &format!("{prefix}_throw_input"), true);
        abi::emit_jump(emitter, "__rt_throw_current");
    }

    /// Consumes the temporary receiver while preserving a returned exception when present.
    fn emit_retire_input(self, emitter: &mut impl Emitter, done: &str, preserving: bool) {
        let result = abi::int_result_reg(emitter);
        abi::load_at_offset(emitter, result, self.owned_input);
        abi::emit_branch_if_int_result_zero(emitter, done);
        frame_owners::emit_take(emitter, FrameOffset::new(self.input));
        if preserving {
            crate::cleanup_preserve::emit_unary_cleanup_preserving_exception(emitter, "__rt_decref_any", result);
        } else {
            abi::emit_call_label(emitter, "__rt_decref_any");
        }
        emitter.label(done);
    }
}

/// Persists an object conversion and releases the previous result only when copied.
/// The caller provides two scratch words and the shared owned-return label.
pub fn emit_persist_object_cast(emitter: &mut impl Emitter) {
    if emitter.arch() == Arch::AArch64 {
        emitter.instruction("str x1, [sp]");                                    // remember the method's own result pointer
        emitter.instruction("bl __rt_str_persist");                             // own the bytes independently of the method's storage
        emitter.instruction("ldr x9, [sp]");                                    // reload the method's own result pointer
        emitter.instruction("cmp x1, x9");                                      // did persist adopt that very block?
        emitter.instruction("b.eq __rt_mixed_cast_string_owned");               // yes, there is nothing left to release
        emitter.instruction("stp x1, x2, [sp]");                                // save the persisted pair across the release
        emitter.instruction("mov x0, x9");                                      // release the independently owned method result
        emitter.instruction("bl __rt_heap_free_safe");                          // borrowed and static pointers are ignored by contract
        emitter.instruction("ldp x1, x2, [sp]");                                // restore the persisted pair as the result
        emitter.instruction("b __rt_mixed_cast_string_owned");                  // return the owned __toString text
    } else {
        emitter.instruction("mov QWORD PTR [rsp], rax");                        // remember the method's own result pointer
        emitter.instruction("call __rt_str_persist");                           // own the bytes independently of the method's storage
        emitter.instruction("cmp rax, QWORD PTR [rsp]");                        // did persist adopt that very block?
        emitter.instruction("je __rt_mixed_cast_string_object_owned");          // yes, there is nothing left to release
        emitter.instruction("mov QWORD PTR [rsp + 8], rdx");                    // save the persisted length across the release
        emitter.instruction("mov rcx, QWORD PTR [rsp]");                        // the method's own result pointer
        emitter.instruction("mov QWORD PTR [rsp], rax");                        // keep the persisted pointer for the return
        emitter.instruction("mov rax, rcx");                                    // release the independently owned method result
        emitter.instruction("call __rt_heap_free_safe");                        // borrowed and static pointers are ignored by contract
        emitter.instruction("mov rax, QWORD PTR [rsp]");                        // restore the persisted pointer as the result
        emitter.instruction("mov rdx, QWORD PTR [rsp + 8]");                    // restore the persisted length as the result
        emitter.label("__rt_mixed_cast_string_object_owned");
        emitter.instruction("add rsp, 16");                                     // release the object-arm scratch
        emitter.instruction("jmp __rt_mixed_cast_string_owned");                // return the owned __toString text
    }
}
