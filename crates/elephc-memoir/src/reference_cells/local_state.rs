//! Purpose:
//! Emits storage and ownership transitions for a native local's runtime reference state.
//!
//! Called from:
//! - Native local initialization, loads, stores, aliasing, cleanup and eval synchronization.
//!
//! Key details:
//! - Zero denotes raw storage, one denotes an ordinary attached cell, and a larger word owns
//!   one lease on the managed cell at that address.
//! - Counted retirement publishes the replacement state before releasing the detached lease.

use crate::{Arch, Emitter, FrameOffset, TargetAbi};

const BORROWED: i64 = 1;

/// A frame word holding the runtime representation and counted alias lease of a local.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct LocalState(FrameOffset);

impl LocalState {
    /// Associates the state word with its compiler-selected, aligned frame offset.
    pub const fn new(offset: usize) -> Self {
        Self(FrameOffset::new(offset))
    }

    /// Loads a state word for a caller that needs to keep its counted address live.
    pub fn emit_load(self, emitter: &mut impl TargetAbi, register: &str) {
        emitter.load_at_offset(register, self.0.bytes());
    }

    /// Marks the value slot as raw, with no pending reference-state lease.
    pub fn emit_mark_raw(self, emitter: &mut impl TargetAbi) {
        emitter.emit_store_zero_to_local_slot(self.0.bytes());
    }

    /// Marks the value slot as attached without a counted lease in this state word.
    pub fn emit_mark_borrowed(self, emitter: &mut impl TargetAbi) {
        let result = emitter.int_result_reg();
        emitter.emit_load_int_immediate(result, BORROWED);
        emitter.store_at_offset(result, self.0.bytes());
    }

    /// Branches to a nearby label when the active value slot holds an attached cell.
    pub fn emit_branch_if_attached(self, emitter: &mut impl Emitter, register: &str, label: &str) {
        self.emit_load(emitter, register);
        match emitter.arch() {
            Arch::AArch64 => emitter.instruction(&format!("cbnz {register}, {label}")), // nonzero state selects cell storage
            Arch::X86_64 => {
                emitter.instruction(&format!("test {register}, {register}"));   // inspect the local's runtime representation
                emitter.instruction(&format!("jne {label}"));                   // nonzero state selects cell storage
            }
        }
    }

    /// Branches when the active value slot holds an attached cell, using the host result branch.
    pub fn emit_branch_if_attached_result(self, emitter: &mut impl TargetAbi, label: &str) {
        self.emit_load(emitter, emitter.int_result_reg());
        emitter.emit_branch_if_int_result_nonzero(label);
    }

    /// Branches to a nearby label when the active value slot holds a raw value.
    pub fn emit_branch_if_raw(self, emitter: &mut impl Emitter, register: &str, label: &str) {
        self.emit_branch_if_raw_with_scratch(emitter, register, "x9", label);
    }

    /// Branches on raw storage while preserving other live registers for large offsets.
    pub fn emit_branch_if_raw_with_scratch(
        self, emitter: &mut impl Emitter, register: &str, address_scratch: &str, label: &str,
    ) {
        emitter.load_at_offset_scratch(register, self.0.bytes(), address_scratch);
        match emitter.arch() {
            Arch::AArch64 => emitter.instruction(&format!("cbz {register}, {label}")), // zero state selects raw storage
            Arch::X86_64 => {
                emitter.instruction(&format!("test {register}, {register}"));   // inspect the local's runtime representation
                emitter.instruction(&format!("jz {label}"));                    // zero state selects raw storage
            }
        }
    }

    /// Branches on raw storage with the host's wide zero-result branch.
    pub fn emit_branch_if_raw_result(self, emitter: &mut impl TargetAbi, label: &str) {
        self.emit_load(emitter, emitter.int_result_reg());
        emitter.emit_branch_if_int_result_zero(label);
    }

    /// Selects raw and attached continuations with the local promotion branch encoding.
    pub fn emit_branch_representation(self, emitter: &mut impl Emitter, raw: &str, attached: &str) {
        let register = emitter.int_result_reg();
        self.emit_load(emitter, register);
        match emitter.arch() {
            Arch::AArch64 => emitter.instruction(&format!("cbz {register}, {raw}")), // promote only a raw value slot
            Arch::X86_64 => {
                emitter.instruction(&format!("test {register}, {register}"));   // inspect the state before promotion
                emitter.instruction(&format!("je {raw}"));                      // promote only a raw value slot
            }
        }
        emitter.emit_jump(attached);
    }

    /// Detaches any counted lease into a register and restores the raw representation marker.
    pub fn emit_take(self, emitter: &mut impl TargetAbi, register: &str) {
        self.emit_load(emitter, register);
        self.emit_mark_raw(emitter);
    }

    /// Skips a counted-owner operation when the loaded word is raw or borrowed.
    pub fn emit_branch_if_uncounted(emitter: &mut impl Emitter, register: &str, label: &str) {
        match emitter.arch() {
            Arch::AArch64 => {
                emitter.instruction(&format!("cmp {register}, #{BORROWED}"));   // only addresses above the borrowed marker own a counted lease
                emitter.instruction(&format!("b.ls {label}"));                  // raw and borrowed states leave the reference count unchanged
            }
            Arch::X86_64 => {
                emitter.instruction(&format!("cmp {register}, {BORROWED}"));    // only addresses above the borrowed marker own a counted lease
                emitter.instruction(&format!("jbe {label}"));                   // raw and borrowed states leave the reference count unchanged
            }
        }
    }

    /// Installs and retains the managed cell owned by the new alias state word.
    pub fn emit_bind_counted(self, emitter: &mut impl Emitter, cell: &str) {
        self.emit_bind(emitter, cell, emitter.tertiary_scratch_reg());
    }

    /// Copies a source alias's managed lease or writes the ordinary attached marker.
    pub fn emit_alias(self, emitter: &mut impl Emitter, source: Option<Self>, ordinary: &str, done: &str) {
        let (cell, marker_scratch) = match emitter.arch() {
            Arch::AArch64 => ("x9", "x11"),
            Arch::X86_64 => ("r10", "r11"),
        };
        if let Some(source) = source {
            source.emit_load(emitter, cell);
            Self::emit_branch_if_uncounted(emitter, cell, ordinary);
            self.emit_bind(emitter, cell, marker_scratch);
            emitter.emit_jump(done);
        }
        emitter.label(ordinary);
        emitter.emit_load_int_immediate(cell, BORROWED);
        emitter.store_at_offset_scratch(cell, self.0.bytes(), marker_scratch);
        emitter.label(done);
    }

    /// Drops a counted lease after marking the still-present pointer as merely attached.
    pub fn emit_release_counted(self, emitter: &mut impl Emitter, done: &str) {
        let (cell, marker) = match emitter.arch() {
            Arch::AArch64 => ("x9", "x10"),
            Arch::X86_64 => ("r10", "r11"),
        };
        self.emit_load(emitter, cell);
        Self::emit_branch_if_uncounted(emitter, cell, done);
        match emitter.arch() {
            Arch::AArch64 => emitter.instruction(&format!("mov {marker}, #{BORROWED}")), // leave the pointer classified as a cell during cleanup
            Arch::X86_64 => emitter.instruction(&format!("mov {marker}, {BORROWED}")), // leave the pointer classified as a cell during cleanup
        }
        emitter.store_at_offset_scratch(marker, self.0.bytes(), "x11");
        emitter.emit_reg_move(emitter.int_result_reg(), cell);
        emitter.emit_call_label("__rt_decref_any");
        emitter.label(done);
    }

    /// Publishes an acquired alias before retaining its independent state-word lease.
    fn emit_bind(self, emitter: &mut impl TargetAbi, cell: &str, scratch: &str) {
        emitter.store_at_offset_scratch(cell, self.0.bytes(), scratch);
        emitter.emit_reg_move(emitter.int_result_reg(), cell);
        emitter.emit_call_label("__rt_incref");
    }
}
