//! Purpose:
//! Emits the continuation of `__rt_unser_store_entry` for a repeated key whose earlier or
//! incoming value is a PHP reference.
//!
//! Called from:
//! - `super::duplicate_keys::emit()`, between the entry store and the payload release.
//!
//! Key details:
//! - It runs inside `__rt_unser_store_entry`'s frame: hash at 8, incoming value at 32.
//! - PHP drops the key's earlier binding instead of writing through it: other members of the
//!   old reference set keep their value.
//! - The entry's earlier box or cell is deferred to the parser context, and every `R:`/`r:`
//!   registry slot that named it now names the replacement.
//! - The registry holds its own reference to a cell made here, as `__rt_unser_at_slot` does:
//!   `__wakeup()` can unset the entry while a later `R:` still has to read the cell.
//! - A plain value replacing a cell gets its own cell, so a later `R:` can still share the key.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Emits `__rt_unser_store_rebind` for the current target.
pub(super) fn emit(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emit_aarch64(emitter);
        }
        Arch::X86_64 => {
            emit_x86_64(emitter);
        }
    }
}

/// Emits the AArch64 rebinding. Entered with x4 = the matching entry's address.
fn emit_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: unserialize rebinds a repeated key ---");
    emitter.label("__rt_unser_store_rebind");
    abi::store_at_offset(emitter, "x4", 40);
    emitter.instruction("ldr x9, [x4, #24]");                                   // box or cell the entry owns now
    abi::store_at_offset(emitter, "x9", 48);
    abi::load_at_offset(emitter, "x0", 32);
    abi::store_at_offset(emitter, "x0", 56);
    emitter.instruction("ldrb w9, [x0, #-8]");                                  // heap kind of the incoming value
    emitter.instruction("cmp w9, #8");                                          // is it already a reference cell?
    emitter.instruction("b.eq __rt_unser_store_rebind_cell");                   // bind the entry to it

    // -- a plain value replaces a reference: give it a cell of its own --
    emitter.instruction("mov x0, #7");                                          // the cell owns a boxed Mixed value
    abi::emit_call_label(emitter, "__rt_reference_cell_new");
    abi::store_at_offset(emitter, "x0", 56);
    abi::emit_call_label(emitter, "__rt_incref");
    abi::load_at_offset(emitter, "x0", 56);
    abi::emit_call_label(emitter, "__rt_unserialize_defer_data");
    abi::load_at_offset(emitter, "x0", 56);
    abi::load_at_offset(emitter, "x9", 32);
    emitter.instruction("str x9, [x0]");                                        // move the parsed box into the cell

    emitter.label("__rt_unser_store_rebind_cell");
    abi::load_at_offset(emitter, "x0", 48);
    abi::emit_call_label(emitter, "__rt_unserialize_defer_data");

    // -- later R: and r: naming this place read the new binding --
    abi::load_at_offset(emitter, "x0", 56);
    abi::emit_call_label(emitter, "__rt_unser_note_rebind");

    emitter.label("__rt_unser_store_rebind_entry");
    abi::load_at_offset(emitter, "x9", 40);
    abi::load_at_offset(emitter, "x15", 56);
    emitter.instruction("str x15, [x9, #24]");                                  // the entry owns the new cell
    emitter.instruction("str xzr, [x9, #32]");                                  // reference entries carry no high payload word
    emitter.instruction("mov x10, #11");                                        // value tag = managed reference cell
    emitter.instruction("str x10, [x9, #40]");                                  // stamp the entry
    abi::load_at_offset(emitter, "x0", 8);
    emitter.instruction("b __rt_unser_store_done");                             // the table itself did not move
}

/// Emits the x86_64 rebinding. Entered with r8 = the matching entry's address.
fn emit_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: unserialize rebinds a repeated key ---");
    emitter.label("__rt_unser_store_rebind_x");
    abi::store_at_offset(emitter, "r8", 40);
    emitter.instruction("mov r9, QWORD PTR [r8 + 24]");                         // box or cell the entry owns now
    abi::store_at_offset(emitter, "r9", 48);
    abi::load_at_offset(emitter, "rax", 32);
    abi::store_at_offset(emitter, "rax", 56);
    emitter.instruction("cmp BYTE PTR [rax - 8], 8");                           // is the incoming value already a reference cell?
    emitter.instruction("je __rt_unser_store_rebind_cell_x");                   // bind the entry to it

    // -- a plain value replaces a reference: give it a cell of its own --
    emitter.instruction("mov rdi, 7");                                          // the cell owns a boxed Mixed value
    abi::emit_call_label(emitter, "__rt_reference_cell_new");
    abi::store_at_offset(emitter, "rax", 56);
    abi::emit_call_label(emitter, "__rt_incref");
    abi::load_at_offset(emitter, "rax", 56);
    abi::emit_call_label(emitter, "__rt_unserialize_defer_data");
    abi::load_at_offset(emitter, "rax", 56);
    abi::load_at_offset(emitter, "r9", 32);
    emitter.instruction("mov QWORD PTR [rax], r9");                             // move the parsed box into the cell

    emitter.label("__rt_unser_store_rebind_cell_x");
    abi::load_at_offset(emitter, "rax", 48);
    abi::emit_call_label(emitter, "__rt_unserialize_defer_data");

    // -- later R: and r: naming this place read the new binding --
    abi::load_at_offset(emitter, "rax", 56);
    abi::emit_call_label(emitter, "__rt_unser_note_rebind");

    emitter.label("__rt_unser_store_rebind_entry_x");
    abi::load_at_offset(emitter, "r9", 40);
    abi::load_at_offset(emitter, "rdi", 56);
    emitter.instruction("mov QWORD PTR [r9 + 24], rdi");                        // the entry owns the new cell
    emitter.instruction("mov QWORD PTR [r9 + 32], 0");                          // reference entries carry no high payload word
    emitter.instruction("mov QWORD PTR [r9 + 40], 11");                         // value tag = managed reference cell
    abi::load_at_offset(emitter, "rax", 8);
    emitter.instruction("jmp __rt_unser_store_done_x");                         // the table itself did not move
}
