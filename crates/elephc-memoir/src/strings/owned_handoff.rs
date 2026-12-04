//! Purpose:
//! Owns temporary string-result handoffs shared between runtime helpers and builtin lowering.
//!
//! Called from:
//! - Socket runtime producers, their optional output consumers and fixed runtime data emission.
//!
//! Key details:
//! - Publishing retires any unconsumed predecessor before the new owner becomes observable.
//! - Taking clears storage and transfers the sole owner in canonical string-result registers.
//! - Discarding closes optional-output paths that otherwise leave a hidden global owner alive.

use crate::{abi, Arch, Emitter, FrameOffset, ValueTag, data::StaticStorage};
use crate::{frame_owners, owner_layout::EvalResultWords};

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
        match emitter.arch() {
            Arch::AArch64 => {
                emitter.instruction(&format!("cmp {pointer}, {old}"));           // check whether persistence adopted the original bytes
                emitter.instruction(&format!("b.eq {done}"));                    // the adopted allocation belongs to the result
            }
            Arch::X86_64 => {
                emitter.instruction(&format!("cmp {pointer}, {old}"));           // check whether persistence adopted the original bytes
                emitter.instruction(&format!("je {done}"));                      // the adopted allocation belongs to the result
            }
        }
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
                emitter.instruction("cmp x0, #3");                               // check for an uncaught eval Throwable
                emitter.instruction(&format!("b.eq {throwable}"));                // consume the exception result
            }
            Arch::X86_64 => {
                emitter.instruction("cmp rax, 3");                               // check for an uncaught eval Throwable
                emitter.instruction(&format!("je {throwable}"));                  // consume the exception result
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
