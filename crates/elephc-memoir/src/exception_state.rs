//! Purpose:
//! Owns the active Throwable slot and the native exception and activation chain heads.
//!
//! Called from:
//! - Memoir cleanup, collector and activation helpers.
//! - Compiler exception lowering through typed state operations.
//!
//! Key details:
//! - Only the active Throwable slot carries a refcounted owner.
//! - Handler and call-frame heads borrow stack-resident activation records.
//! - Declaration entry points preserve the existing fixed-data ordering.

use crate::{FrameOffset, TargetAbi, abi, data::StaticStorage};
use crate::symbol_owners::StaticOwnerSlot;

/// One fixed pointer slot that borrows a stack-resident runtime record.
#[derive(Clone, Copy)]
pub struct StaticRecordHead {
    storage: StaticStorage,
}

impl StaticRecordHead {
    /// Defines one record-head slot and its stable backing symbol.
    pub const fn new(symbol: &'static str) -> Self {
        Self { storage: StaticStorage { symbol, bytes: 8 } }
    }

    /// Returns the storage descriptor for fixed-data emission.
    pub const fn storage(self) -> StaticStorage { self.storage }

    /// Returns the stable symbol for generic activation helpers.
    pub const fn symbol(self) -> &'static str { self.storage.symbol }

    /// Loads the currently published record address.
    pub fn emit_load(self, emitter: &mut impl TargetAbi, destination: &str) {
        emitter.emit_load_symbol_to_reg(destination, self.storage.symbol, 0);
    }

    /// Publishes an initialized record address.
    pub fn emit_publish(self, emitter: &mut impl TargetAbi, source: &str) {
        emitter.emit_store_reg_to_symbol(source, self.storage.symbol, 0);
    }

    /// Clears the borrowed record address.
    pub fn emit_clear(self, emitter: &mut impl TargetAbi) {
        emitter.emit_store_zero_to_symbol(self.storage.symbol, 0);
    }

    /// Materializes the address of the record-head slot.
    pub fn emit_address(self, emitter: &mut impl TargetAbi, destination: &str) {
        emitter.emit_symbol_address(destination, self.storage.symbol);
    }
}

/// Owner of the Throwable currently published by the runtime.
pub const ACTIVE_EXCEPTION: StaticOwnerSlot = StaticOwnerSlot::new("_exc_value");
/// Head of the stack-resident native exception-handler chain.
pub const HANDLER_CHAIN: StaticRecordHead = StaticRecordHead::new("_exc_handler_top");
/// Head of the stack-resident PHP activation chain.
pub const CALL_FRAME_CHAIN: StaticRecordHead = StaticRecordHead::new("_exc_call_frame_top");

/// Declares the two borrowed activation-chain heads in their historical data position.
pub fn append_activation_storage(out: &mut String, target: &impl crate::data::DataTarget) {
    HANDLER_CHAIN.storage().append(out, target);
    CALL_FRAME_CHAIN.storage().append(out, target);
}

/// Declares the active Throwable owner in its historical data position.
pub fn append_active_storage(out: &mut String, target: &impl crate::data::DataTarget) {
    ACTIVE_EXCEPTION.storage().append(out, target);
}

/// Transfers the active exception owner into one caller frame slot and clears publication.
pub fn emit_take_to_frame(emitter: &mut impl TargetAbi, pending: FrameOffset) {
    let result = abi::int_result_reg(emitter);
    ACTIVE_EXCEPTION.emit_take(emitter, result);
    emitter.store_at_offset(result, pending.bytes());
}

/// Republishes the exception owner retained in one caller frame slot.
pub fn emit_restore_from_frame(emitter: &mut impl TargetAbi, pending: FrameOffset) {
    let result = abi::int_result_reg(emitter);
    emitter.load_at_offset(result, pending.bytes());
    ACTIVE_EXCEPTION.emit_publish(emitter, result);
}

/// Chains the frame-retained pending exception behind the active owner and republishes it.
pub fn emit_chain_pending_from_frame(emitter: &mut impl TargetAbi, pending: FrameOffset) {
    let result = abi::int_result_reg(emitter);
    emitter.load_at_offset(result, pending.bytes());
    let older = match emitter.arch() {
        crate::Arch::AArch64 => "x1",
        crate::Arch::X86_64 => "rdi",
    };
    ACTIVE_EXCEPTION.emit_take(emitter, older);
    abi::emit_call_label(emitter, "__rt_exception_chain");
    emitter.load_at_offset(result, pending.bytes());
    ACTIVE_EXCEPTION.emit_publish(emitter, result);
}

/// Chains one frame-retained exception behind another and publishes the pending owner.
pub fn emit_chain_frame_pending(
    emitter: &mut impl TargetAbi,
    pending: FrameOffset,
    previous: FrameOffset,
) {
    let result = abi::int_result_reg(emitter);
    emitter.load_at_offset(result, pending.bytes());
    let older = match emitter.arch() {
        crate::Arch::AArch64 => "x1",
        crate::Arch::X86_64 => "rdi",
    };
    emitter.load_at_offset(older, previous.bytes());
    abi::emit_call_label(emitter, "__rt_exception_chain");
    emitter.load_at_offset(result, pending.bytes());
    ACTIVE_EXCEPTION.emit_publish(emitter, result);
}

/// Publishes the supplied owner before chaining the exception it displaced.
pub fn emit_publish_chaining_active(emitter: &mut impl TargetAbi, owner: &str) {
    let older = match emitter.arch() {
        crate::Arch::AArch64 => "x1",
        crate::Arch::X86_64 => "rdi",
    };
    ACTIVE_EXCEPTION.emit_load(emitter, older);
    ACTIVE_EXCEPTION.emit_publish(emitter, owner);
    abi::emit_call_label(emitter, "__rt_exception_chain");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Exception state keeps one owner slot and two non-owning record heads.
    #[test]
    fn exception_state_storage_has_stable_word_shapes() {
        assert_eq!(ACTIVE_EXCEPTION.storage().bytes, 8);
        assert_eq!(HANDLER_CHAIN.storage().bytes, 8);
        assert_eq!(CALL_FRAME_CHAIN.storage().bytes, 8);
        assert_ne!(ACTIVE_EXCEPTION.symbol(), HANDLER_CHAIN.symbol());
    }
}
