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
    let older = previous_register(emitter);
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
    let older = previous_register(emitter);
    emitter.load_at_offset(older, previous.bytes());
    abi::emit_call_label(emitter, "__rt_exception_chain");
    emitter.load_at_offset(result, pending.bytes());
    ACTIVE_EXCEPTION.emit_publish(emitter, result);
}

/// Publishes the supplied owner before chaining the exception it displaced.
pub fn emit_publish_chaining_active(emitter: &mut impl TargetAbi, owner: &str) {
    let older = previous_register(emitter);
    ACTIVE_EXCEPTION.emit_load(emitter, older);
    ACTIVE_EXCEPTION.emit_publish(emitter, owner);
    abi::emit_call_label(emitter, "__rt_exception_chain");
}

/// Receives the native chain helper's consumed predecessor.
fn previous_register(emitter: &impl TargetAbi) -> &'static str {
    match emitter.arch() {
        crate::Arch::AArch64 => "x1",
        crate::Arch::X86_64 => "rdi",
    }
}

/// Detaches a newly caught exception and adds the old pending owner behind it.
pub fn emit_capture_cleanup_throw(emitter: &mut impl TargetAbi, pending: FrameOffset) {
    ACTIVE_EXCEPTION.emit_take(emitter, abi::int_result_reg(emitter));
    emit_replace_frame_pending(emitter, pending);
}

/// Roots the current result (which can be a host marker) and consumes its displaced predecessor.
pub fn emit_replace_frame_pending(emitter: &mut impl TargetAbi, pending: FrameOffset) {
    emitter.load_at_offset(previous_register(emitter), pending.bytes());
    emitter.store_at_offset(abi::int_result_reg(emitter), pending.bytes());
    abi::emit_call_label(emitter, "__rt_exception_chain");
}

/// Detaches the parked predecessor before a chain operation that can reenter cleanup.
fn emit_take_previous(emitter: &mut impl TargetAbi, previous: FrameOffset) {
    emitter.load_at_offset(previous_register(emitter), previous.bytes());
    crate::frame_owners::emit_clear(emitter, previous);
}

/// Chains an already loaded pending exception and then republishes it from the rooted slot.
pub fn emit_resume_with_previous(
    emitter: &mut impl TargetAbi, pending: FrameOffset, previous: FrameOffset,
) {
    emit_take_previous(emitter, previous);
    abi::emit_call_label(emitter, "__rt_exception_chain");
    emit_restore_from_frame(emitter, pending);
}

/// Consumes the predecessor of a frame-rooted pending exception before resuming the unwind.
pub fn emit_chain_parked_previous(
    emitter: &mut impl TargetAbi, pending: FrameOffset, previous: FrameOffset,
) {
    emit_take_previous(emitter, previous);
    emitter.load_at_offset(abi::int_result_reg(emitter), pending.bytes());
    abi::emit_call_label(emitter, "__rt_exception_chain");
}

/// Consumes a parked predecessor into the hosted boundary's null escape marker.
pub fn emit_chain_host_escape(emitter: &mut impl TargetAbi, previous: FrameOffset) {
    emit_take_previous(emitter, previous);
    abi::emit_load_int_immediate(emitter, abi::int_result_reg(emitter), 0);
    abi::emit_call_label(emitter, "__rt_exception_chain");
}

/// Emits the native ownership walk shared by ordinary and hosted exception chaining.
pub fn emit_native_chain_adoption(emitter: &mut impl crate::Emitter) {
    match emitter.arch() {
        crate::Arch::AArch64 => emit_chain_adoption_aarch64(emitter),
        crate::Arch::X86_64 => emit_chain_adoption_x86_64(emitter),
    }
}

/// Checks AArch64 chain identity before moving the predecessor into the empty tail.
fn emit_chain_adoption_aarch64(emitter: &mut impl crate::Emitter) {
    emitter.label("__rt_exception_chain_scan");
    emitter.instruction("ldr x0, [sp, #8]");                                    // restart the old chain for this new-chain node
    emitter.label("__rt_exception_chain_ancestors");
    emitter.instruction("ldr x9, [sp]");                                        // borrow the current node of the new chain
    emitter.instruction("cmp x0, x9");                                          // does joining the chains repeat this object identity?
    emitter.instruction("b.eq __rt_exception_chain_release");                   // consume a redundant owner without creating a cycle
    emitter.instruction("bl __rt_throwable_previous");                          // follow the old chain without acquiring an extra owner
    emitter.instruction("cbnz x0, __rt_exception_chain_ancestors");             // inspect every old-chain ancestor for an overlap
    emitter.instruction("ldr x0, [sp]");                                        // recover the current new-chain node
    emitter.instruction("bl __rt_throwable_previous");                          // keep any previous link that was supplied by user code
    emitter.instruction("cbz x0, __rt_exception_chain_append");                 // append only at the existing chain's tail
    emitter.instruction("str x0, [sp]");                                        // advance through the borrowed new chain
    emitter.instruction("b __rt_exception_chain_scan");                         // check the next node against every old-chain ancestor

    // -- delegate physical previous-owner adoption to Memoir --
    emitter.label("__rt_exception_chain_append");
    emitter.instruction("ldr x0, [sp]");                                        // recover the tail whose previous link is empty
    emitter.instruction("ldr x1, [sp, #8]");                                    // supply the owned old exception as the boxed payload
    emitter.instruction("bl __rt_throwable_append_previous");                   // consume the owner through Memoir's layout-aware kernel
    emitter.instruction("str xzr, [sp, #8]");                                   // record that the incoming owner was consumed
}

/// Checks SysV chain identity before moving the predecessor into the empty tail.
fn emit_chain_adoption_x86_64(emitter: &mut impl crate::Emitter) {
    emitter.label("__rt_exception_chain_scan");
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // restart the old chain at its root
    emitter.label("__rt_exception_chain_ancestors");
    emitter.instruction("cmp rax, QWORD PTR [rbp - 8]");                        // would this link repeat a new-chain object identity?
    emitter.instruction("je __rt_exception_chain_release");                     // consume a redundant owner without introducing a cycle
    emitter.instruction("call __rt_throwable_previous");                        // borrow the next old-chain ancestor
    emitter.instruction("test rax, rax");                                       // has the old chain ended?
    emitter.instruction("jnz __rt_exception_chain_ancestors");                  // compare every old-chain object with the current new-chain node
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // recover the current new-chain node
    emitter.instruction("call __rt_throwable_previous");                        // preserve links supplied before this collector exception
    emitter.instruction("test rax, rax");                                       // is this the tail of the new chain?
    emitter.instruction("jz __rt_exception_chain_append");                      // append only after the existing links
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // advance the borrowed new-chain cursor
    emitter.instruction("jmp __rt_exception_chain_scan");                       // validate the next node against the old chain

    // -- delegate physical previous-owner adoption to Memoir --
    emitter.label("__rt_exception_chain_append");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // pass the new-chain tail as the destination
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // pass the old exception owner for consumption
    emitter.instruction("call __rt_throwable_append_previous");                 // consume the owner through Memoir's layout-aware kernel
    emitter.instruction("mov QWORD PTR [rbp - 16], 0");                         // record that the incoming owner was consumed
}

/// Discards a pending exit error and clears the request exception slot.
pub fn emit_discard_exit_error(emitter: &mut impl crate::Emitter) {
    match emitter.arch() {
        crate::Arch::AArch64 => {
            ACTIVE_EXCEPTION.emit_load(emitter, "x0");
            emitter.instruction("cbz x0, 1f");                                  // nothing was thrown: nothing to release
            emitter.instruction("bl __rt_decref_any");                          // release the Error an exit() raised
            emitter.label("1");
        }
        crate::Arch::X86_64 => {
            ACTIVE_EXCEPTION.emit_load(emitter, "rax");
            emitter.instruction("test rax, rax");                               // was an exception value left behind?
            emitter.instruction("jz 1f");                                       // nothing was thrown: nothing to release
            emitter.instruction("call __rt_decref_any");                        // release the Error an exit() raised
            emitter.label("1");
        }
    }
    ACTIVE_EXCEPTION.emit_clear(emitter);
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
