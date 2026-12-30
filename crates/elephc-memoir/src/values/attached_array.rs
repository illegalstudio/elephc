//! Purpose:
//! Publishes relocated packed and associative array payloads into a live Mixed owner.
//!
//! Called from:
//! - Runtime setters, appenders, and child fetches for write.
//!
//! Key details:
//! - A callback-selected payload can remain shared while its ordinary copy-on-write path detaches.
//! - A replacement payload is published before its caller can inspect or update child owners.

use crate::{Arch, Emitter, ValueTag, heap_kind, layout};
use super::{array_header, packed_slots::{self, AttachedPackedSlots}};

/// A frame word holding the Mixed owner of an array payload.
#[derive(Clone, Copy)]
pub struct AttachedArrayOwner(pub usize);

impl AttachedArrayOwner {
    /// Publishes a callee's returned array into the owning Mixed cell.
    pub fn emit_publish(self, emitter: &mut impl Emitter, owner_register: &str) {
        load_slot(emitter, owner_register, self.0);
        layout::emit_store_mixed_low(emitter, emitter.int_result_reg(), owner_register);
    }

    /// Detaches a hash before the setter may inspect or replace its entries.
    pub fn emit_unique_hash_for_set(self, emitter: &mut impl Emitter) {
        let argument = emitter.int_arg_reg_name(0);
        layout::emit_load_mixed_low(emitter, argument, argument);
        emitter.emit_call_label("__rt_hash_ensure_unique");
        match emitter.arch() {
            Arch::AArch64 => {
                self.emit_publish(emitter, "x9");
                emitter.emit_reg_move(argument, "x9");
            }
            Arch::X86_64 => self.emit_publish(emitter, argument),
        }
    }

    /// Selects a writable hash, retaining the exact payload if a callback already selected it.
    pub fn emit_hash_for_fetch(self, emitter: &mut impl Emitter, flag: usize, ready: &str) {
        let argument = emitter.int_arg_reg_name(0);
        emitter.emit_reg_move(argument, emitter.secondary_scratch_reg());
        if emitter.arch() == Arch::X86_64 {
            emitter.emit_reg_move(emitter.int_result_reg(), "r10");
        }
        emit_branch_if_selected(emitter, flag, "x9", ready);
        emitter.emit_call_label("__rt_hash_ensure_unique");
        emitter.label(ready);
        match emitter.arch() {
            Arch::AArch64 => self.emit_publish(emitter, "x9"),
            Arch::X86_64 => {
                self.emit_publish(emitter, "r10");
                emitter.emit_reg_move(argument, emitter.int_result_reg());
            }
        }
    }
}

/// Records when a writer must preserve a payload selected before a callback ran.
pub struct SelectedPayload<'a> {
    /// Frame word recording whether the selected payload must remain shared.
    pub flag: usize,
    /// Entry for the shared mutation path.
    pub shared: &'a str,
    /// Common continuation after either path finishes.
    pub ready: &'a str,
}

impl AttachedPackedSlots {
    /// Normalizes packed slots for a Mixed write and republishes any copy-on-write replacement.
    ///
    /// The array arrives in the secondary scratch register. The normalized address stays in the
    /// integer result register, and the original length and requested index are staged for mutation.
    pub fn emit_prepare_mixed_write(
        &self, emitter: &mut impl Emitter, source_index: usize, previous_length: usize,
        selected: Option<SelectedPayload<'_>>,
    ) {
        let array = emitter.secondary_scratch_reg();
        let argument = emitter.int_arg_reg_name(0);
        let tag_argument = emitter.int_arg_reg_name(1);
        let (owner, length, index) = match emitter.arch() {
            Arch::AArch64 => {
                heap_kind::emit_load_metadata(emitter, "x12", array);
                array_header::emit_extract_value_tag_aarch64(emitter, tag_argument, "x12");
                ("x10", "x11", "x9")
            }
            Arch::X86_64 => {
                heap_kind::emit_load_metadata(emitter, "r8", array);
                array_header::emit_extract_value_tag_x86_64(emitter, "r8", "r8");
                emitter.emit_reg_move(tag_argument, "r8");
                ("r10", "r11", "r9")
            }
        };
        emitter.emit_reg_move(argument, array);
        if let Some(selected) = selected {
            emit_branch_if_selected(emitter, selected.flag, "x14", selected.shared);
            emitter.emit_call_label("__rt_array_to_mixed");
            emitter.emit_jump(selected.ready);
            emitter.label(selected.shared);
            emitter.emit_call_label("__rt_array_to_mixed_shared");
            emitter.label(selected.ready);
        } else {
            emitter.emit_call_label("__rt_array_to_mixed");
        }
        let result = emitter.int_result_reg();
        store_slot(emitter, result, self.array);
        AttachedArrayOwner(self.owner).emit_publish(emitter, owner);
        packed_slots::emit_load_length(emitter, length, result);
        store_slot(emitter, length, previous_length);
        load_slot(emitter, index, source_index);
        store_slot(emitter, index, self.index);
    }
}

/// Slots used to install a consumed boxed child into an attached hash.
pub struct AttachedHashChild {
    /// Owning Mixed cell to republish after insertion.
    pub owner: AttachedArrayOwner,
    /// Low word of the caller-normalized key.
    pub key_low: usize,
    /// High word of the caller-normalized key.
    pub key_high: usize,
    /// Slot containing the child to consume.
    pub child: usize,
}

impl AttachedHashChild {
    /// Inserts a staged child and publishes the resulting payload back to its Mixed owner.
    pub fn emit_store(&self, emitter: &mut impl Emitter) {
        self.emit_store_child(emitter, false, None);
    }

    /// Installs the current child, then retains it for the caller's independent result.
    pub fn emit_install_and_retain(&self, emitter: &mut impl Emitter, selected: SelectedPayload<'_>) {
        store_slot(emitter, emitter.int_result_reg(), self.child);
        self.emit_store_child(emitter, true, Some(selected));
        load_slot(emitter, emitter.int_result_reg(), self.child);
        match emitter.arch() {
            Arch::AArch64 => emitter.emit_call_label("__rt_incref"),
            Arch::X86_64 => crate::incref::emit_retain_result(emitter),
        }
    }

    /// Moves ownership into the hash entry and republishes any detached result.
    fn emit_store_child(
        &self, emitter: &mut impl Emitter, returning: bool, selected: Option<SelectedPayload<'_>>,
    ) {
        let owner = match (emitter.arch(), returning) {
            (Arch::AArch64, true) => "x9",
            (Arch::AArch64, false) => "x10",
            (Arch::X86_64, _) => "r10",
        };
        let hash_argument = emitter.int_arg_reg_name(0);
        load_slot(emitter, owner, self.owner.0);
        if returning {
            layout::emit_load_mixed_low(emitter, hash_argument, owner);
        } else {
            layout::emit_load_mixed_low(emitter, owner, owner);
            emitter.emit_reg_move(hash_argument, owner);
        }
        load_slot(emitter, emitter.int_arg_reg_name(1), self.key_low);
        load_slot(emitter, emitter.int_arg_reg_name(2), self.key_high);
        load_slot(emitter, emitter.int_arg_reg_name(3), self.child);
        match emitter.arch() {
            Arch::AArch64 => emitter.instruction("mov x4, xzr"),                // boxed children have no high payload word
            Arch::X86_64 => emitter.instruction("xor r8, r8"),                  // boxed children have no high payload word
        }
        crate::emit_load_value_tag(emitter, emitter.int_arg_reg_name(5), ValueTag::MIXED);
        if let Some(selected) = selected {
            emit_branch_if_selected(emitter, selected.flag, "x9", selected.shared);
            emitter.emit_call_label("__rt_hash_set");
            emitter.emit_jump(selected.ready);
            emitter.label(selected.shared);
            emitter.emit_call_label("__rt_hash_set_shared");
            emitter.label(selected.ready);
        } else {
            emitter.emit_call_label("__rt_hash_set");
        }
        self.owner.emit_publish(emitter, owner);
    }
}

/// Branches when a frame flag identifies a payload selected before a callback ran.
fn emit_branch_if_selected(emitter: &mut impl Emitter, flag: usize, scratch: &str, target: &str) {
    match emitter.arch() {
        Arch::AArch64 => {
            load_slot(emitter, scratch, flag);
            emitter.instruction(&format!("cbnz {scratch}, {target}"));          // preserve the selected payload
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp QWORD PTR [rbp - {flag}], 0"));   // check for a preselected payload
            emitter.instruction(&format!("jne {target}"));                      // preserve the selected payload
        }
    }
}

/// Loads a slot from the active native array helper frame.
fn load_slot(emitter: &mut impl Emitter, register: &str, offset: usize) {
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("ldr {register}, [sp, #{offset}]")),// load from an SP-relative helper frame
        Arch::X86_64 => emitter.load_at_offset(register, offset),
    }
}

/// Stores a slot in the active native array helper frame.
fn store_slot(emitter: &mut impl Emitter, register: &str, offset: usize) {
    match emitter.arch() {
        Arch::AArch64 => emitter.emit_store_to_sp(register, offset),
        Arch::X86_64 => emitter.store_at_offset(register, offset),
    }
}
