//! Purpose:
//! Tracks undefined globals that top-level code passes to a callee whose signature is unknown,
//! and defines them when the selected callee binds the argument by reference.
//!
//! Called from:
//! - `crate::codegen::lower_inst::globals_constants` when an argument marker names a global.
//! - `crate::codegen::runtime_callable_invoker` when a by-reference parameter takes a marker.
//!
//! Key details:
//! - The caller cannot tell whether the parameter is by reference and the invoker only receives
//!   the storage address, so each offered global links one record into a program-wide list.
//! - A record is `{next, storage address, written-marker address}`; a zero marker word means the
//!   record is not linked yet. Records are never unlinked, and the marker state decides whether
//!   an offer is still open.
//! - The bind routine preserves every register, so call sites need no spills.

use super::runtime_callable_invoker::emit_branch_if_invoker_ref_cell_tag;
use crate::codegen::abi;
use crate::codegen::data_section::DataSection;
use crate::codegen::emit::Emitter;
use crate::codegen::platform::Arch;
use crate::names::{ir_global_symbol, ir_global_written_symbol};

/// Written-marker state of an undefined global passed to a callee of unknown signature.
pub(super) const GLOBAL_REFERENCE_OFFERED: i64 = 2;

/// Head of the program-wide list of offered globals.
const OFFER_LIST_SYMBOL: &str = "_global_reference_offers";
/// Shared routine that closes the offer of one storage address.
const BIND_STORAGE_HELPER: &str = "__elephc_bind_offered_global";
/// Shared routine that closes the offer named by a boxed argument, when it is a marker.
const BIND_ARGUMENT_HELPER: &str = "__elephc_bind_offered_global_argument";

const RECORD_STORAGE_OFFSET: usize = 8;
const RECORD_MARKER_OFFSET: usize = 16;
const RECORD_SIZE: usize = 24;

/// Opens an offer for a global whose written marker is known to be zero.
pub(super) fn emit_open_offer(
    emitter: &mut Emitter,
    data: &mut DataSection,
    name: &str,
    linked: &str,
) {
    let marker = ir_global_written_symbol(name);
    let storage = ir_global_symbol(name);
    let record = data.add_comm(format!("{marker}_offer"), RECORD_SIZE);
    let head = data.add_comm(OFFER_LIST_SYMBOL.to_string(), 8);
    let reg = abi::int_result_reg(emitter);
    abi::emit_store_imm_to_symbol(emitter, &marker, 0, GLOBAL_REFERENCE_OFFERED);
    // -- a record that already carries its marker address is already in the list --
    abi::emit_load_symbol_to_reg(emitter, reg, &record, RECORD_MARKER_OFFSET);
    abi::emit_branch_if_int_result_nonzero(emitter, linked);
    // -- fill the record and make it the new list head --
    abi::emit_symbol_address(emitter, reg, &marker);
    abi::emit_store_reg_to_symbol(emitter, reg, &record, RECORD_MARKER_OFFSET);
    abi::emit_symbol_address(emitter, reg, &storage);
    abi::emit_store_reg_to_symbol(emitter, reg, &record, RECORD_STORAGE_OFFSET);
    abi::emit_load_symbol_to_reg(emitter, reg, &head, 0);
    abi::emit_store_reg_to_symbol(emitter, reg, &record, 0);
    abi::emit_symbol_address(emitter, reg, &record);
    abi::emit_store_reg_to_symbol(emitter, reg, &head, 0);
}

/// Defines the offered global stored at `storage`, if any, because a parameter now aliases it.
pub(super) fn emit_bind_storage(emitter: &mut Emitter, data: &mut DataSection, storage: &str) {
    emit_bind_call(emitter, data, storage, BIND_STORAGE_HELPER, false);
}

/// Defines the offered global named by the boxed argument in `boxed`, if it is a marker.
pub(super) fn emit_bind_argument(emitter: &mut Emitter, data: &mut DataSection, boxed: &str) {
    emit_bind_call(emitter, data, boxed, BIND_ARGUMENT_HELPER, true);
}

/// Calls one bind routine with its operand on the stack, defining the routine on first use.
fn emit_bind_call(
    emitter: &mut Emitter,
    data: &mut DataSection,
    operand: &str,
    helper: &'static str,
    boxed: bool,
) {
    if data.claim_shared_helper(helper) {
        let head = data.add_comm(OFFER_LIST_SYMBOL.to_string(), 8);
        let scope = emitter.begin_out_of_line();
        emitter.blank();
        emitter.comment("shared by-reference binding of offered globals");
        emitter.raw(".align 2");
        emitter.label_global(helper);
        emit_bind_body(emitter, helper, &head, boxed);
        emitter.end_out_of_line(scope);
    }
    abi::emit_push_reg(emitter, operand);
    abi::emit_call_label(emitter, helper);
    abi::emit_pop_reg(emitter, operand);
}

/// Emits a bind routine: finds the record of the operand's storage and closes an open offer.
fn emit_bind_body(emitter: &mut Emitter, helper: &str, head: &str, boxed: bool) {
    let next = format!("{helper}_next");
    let found = format!("{helper}_found");
    let marker = format!("{helper}_marker");
    let done = format!("{helper}_done");
    match emitter.target.arch {
        Arch::AArch64 => {
            // -- preserve the scratch registers and load the operand below them --
            emitter.instruction("stp x9, x10, [sp, #-16]!");                    // preserve the caller's scratch registers
            emitter.instruction("stp x11, x12, [sp, #-16]!");                   // preserve the remaining scratch registers
            abi::emit_load_symbol_to_reg(emitter, "x10", head, 0);
            emitter.instruction("ldr x9, [sp, #32]");                           // load the operand the caller pushed
            if boxed {
                emitter.instruction("ldr x11, [x9]");                           // read the boxed argument's runtime tag
                emit_branch_if_invoker_ref_cell_tag("x11", &marker, emitter);
                emitter.instruction(&format!("b {done}"));                      // an ordinary value names no storage
                emitter.label(&marker);
                emitter.instruction("ldr x9, [x9, #8]");                        // load the storage address the marker names
            }
            // -- find the record of this storage address --
            emitter.label(&next);
            emitter.instruction(&format!("cbz x10, {done}"));                   // the storage was never offered
            emitter.instruction(&format!("ldr x11, [x10, #{RECORD_STORAGE_OFFSET}]")); // load the record's storage address
            emitter.instruction("cmp x11, x9");                                 // is this the bound storage?
            emitter.instruction(&format!("b.eq {found}"));                      // close its offer
            emitter.instruction("ldr x10, [x10]");                              // follow the list to the next record
            emitter.instruction(&format!("b {next}"));                          // keep searching
            // -- an open offer becomes a definition --
            emitter.label(&found);
            emitter.instruction(&format!("ldr x11, [x10, #{RECORD_MARKER_OFFSET}]")); // load the written marker's address
            emitter.instruction("ldr x12, [x11]");                              // load the written marker
            emitter.instruction(&format!("cmp x12, #{GLOBAL_REFERENCE_OFFERED}")); // is the offer still open?
            emitter.instruction(&format!("b.ne {done}"));                       // a settled marker keeps its state
            emitter.instruction("mov x12, #1");                                 // 1 marks the name as defined
            emitter.instruction("str x12, [x11]");                              // define the global, whatever it holds
            // -- restore every register --
            emitter.label(&done);
            emitter.instruction("ldp x11, x12, [sp], #16");                     // restore the second scratch pair
            emitter.instruction("ldp x9, x10, [sp], #16");                      // restore the first scratch pair
        }
        Arch::X86_64 => {
            // -- preserve the scratch registers and load the operand above them --
            emitter.instruction("push r9");                                     // preserve the operand scratch register
            emitter.instruction("push r10");                                    // preserve the record scratch register
            emitter.instruction("push r11");                                    // preserve the address scratch register
            abi::emit_load_symbol_to_reg(emitter, "r10", head, 0);
            emitter.instruction("mov r9, QWORD PTR [rsp + 32]");                // load the operand the caller pushed
            if boxed {
                emitter.instruction("mov r11, QWORD PTR [r9]");                 // read the boxed argument's runtime tag
                emit_branch_if_invoker_ref_cell_tag("r11", &marker, emitter);
                emitter.instruction(&format!("jmp {done}"));                    // an ordinary value names no storage
                emitter.label(&marker);
                emitter.instruction("mov r9, QWORD PTR [r9 + 8]");              // load the storage address the marker names
            }
            // -- find the record of this storage address --
            emitter.label(&next);
            emitter.instruction("test r10, r10");                               // is the list exhausted?
            emitter.instruction(&format!("jz {done}"));                         // the storage was never offered
            emitter.instruction(&format!("cmp QWORD PTR [r10 + {RECORD_STORAGE_OFFSET}], r9")); // is this the bound storage?
            emitter.instruction(&format!("je {found}"));                        // close its offer
            emitter.instruction("mov r10, QWORD PTR [r10]");                    // follow the list to the next record
            emitter.instruction(&format!("jmp {next}"));                        // keep searching
            // -- an open offer becomes a definition --
            emitter.label(&found);
            emitter.instruction(&format!("mov r11, QWORD PTR [r10 + {RECORD_MARKER_OFFSET}]")); // load the written marker's address
            emitter.instruction(&format!("cmp QWORD PTR [r11], {GLOBAL_REFERENCE_OFFERED}")); // is the offer still open?
            emitter.instruction(&format!("jne {done}"));                        // a settled marker keeps its state
            emitter.instruction("mov QWORD PTR [r11], 1");                      // define the global, whatever it holds
            // -- restore every register --
            emitter.label(&done);
            emitter.instruction("pop r11");                                     // restore the address scratch register
            emitter.instruction("pop r10");                                     // restore the record scratch register
            emitter.instruction("pop r9");                                      // restore the operand scratch register
        }
    }
    abi::emit_return(emitter);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen::platform::Target;

    /// The shared routines are defined once and restore every register they use on each target.
    #[test]
    fn bind_routines_are_shared_and_preserve_registers_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let (operand, saves, restores) = match target.arch {
                Arch::AArch64 => ("x9", "stp x", "ldp x"),
                Arch::X86_64 => ("r11", "push r", "pop r"),
            };
            let mut emitter = Emitter::new(target);
            let mut data = DataSection::new();
            for _ in 0..2 {
                emit_bind_storage(&mut emitter, &mut data, operand);
                emit_bind_argument(&mut emitter, &mut data, operand);
            }
            let assembly = emitter.output();
            for helper in [BIND_STORAGE_HELPER, BIND_ARGUMENT_HELPER] {
                let label = format!("{helper}:");
                let definitions = assembly.lines().filter(|line| line.ends_with(&label)).count();
                assert_eq!(definitions, 1, "{name}: {assembly}");
            }
            assert!(assembly.contains(saves), "{name}: {assembly}");
            assert_eq!(
                assembly.matches(saves).count(),
                assembly.matches(restores).count(),
                "{name}: {assembly}",
            );
        }
    }
}
