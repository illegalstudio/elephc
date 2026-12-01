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

use crate::{Emitter, data::StaticStorage};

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
