//! Purpose:
//! Emits the two shared exit routines of descriptor-based callable invokers: the normal return
//! (`__rt_invoker_exit_normal`) and the exception escape (`__rt_invoker_exit_escape`).
//! They retire the argument owner slots, pop the native exception boundary and unlink the call
//! operand record, work every invoker used to inline.
//!
//! Called from:
//! - The compiler runtime orchestrator and descriptor invoker code generation.
//!
//! Key details:
//! - Arguments: the integer argument registers 1..=5 carry the address of owner slot 0, the owner
//!   count, the descriptor-slot bitmask, the address of the boundary handler record and the
//!   address of the call operand record. The normal routine also receives the boxed result in the
//!   integer result register and returns it there.
//! - Owner slot `i` lives at `base - 8 * i`. Slot `count` roots the boxed result and slot
//!   `count + 1` is the pending-exception slot. A set mask bit `i` (always `< count`, so at most
//!   63 owners are describable) selects `__rt_callable_descriptor_release`; every other slot,
//!   including the result slot, uses `__rt_decref_any`.
//! - Every slot is cleared BEFORE its release, so a reentrant cleanup cannot consume it twice.
//! - The escape routine releases through `__rt_cleanup_invoke` with the pending slot, restores
//!   `_exc_value` afterwards, and keeps the order pop boundary, release, unlink. The normal
//!   routine releases directly, then pops the boundary and unlinks, like the inline code did.
//! - The routines own a 16-byte aligned frame so every `call` is System V aligned on x86_64.

use crate::{Arch, Emitter, abi, activation_records, exception_state, owner_records};

/// Label of the shared normal-return exit routine.
pub const INVOKER_EXIT_NORMAL: &str = "__rt_invoker_exit_normal";
/// Label of the shared exception-escape exit routine.
pub const INVOKER_EXIT_ESCAPE: &str = "__rt_invoker_exit_escape";
/// Largest owner count the descriptor-slot bitmask can describe.
pub const INVOKER_EXIT_MAX_OWNERS: usize = 63;

const FRAME: usize = 80;
const BASE: usize = 8;
const COUNT: usize = 16;
const MASK: usize = 24;
const IDX: usize = 32;
const PENDING: usize = 40;
const BOUNDARY: usize = 48;
const UNLINK: usize = 56;
const RESULT: usize = 64;

/// Returns the registers carrying (slot 0 address, owner count, mask, boundary record, unlink record).
pub(super) fn invoker_exit_arg_regs(emitter: &impl Emitter) -> [&'static str; 5] {
    [
        emitter.int_arg_reg_name(1),
        emitter.int_arg_reg_name(2),
        emitter.int_arg_reg_name(3),
        emitter.int_arg_reg_name(4),
        emitter.int_arg_reg_name(5),
    ]
}

/// Emits both shared invoker exit routines for the active target.
pub fn emit_invoker_exits(emitter: &mut impl Emitter) {
    emit_normal(emitter);
    emit_escape(emitter);
}

/// Scratch registers (index, base, address) the routines use between calls.
fn scratch(emitter: &impl Emitter) -> (&'static str, &'static str, &'static str) {
    match emitter.arch() {
        Arch::AArch64 => ("x10", "x11", "x12"),
        Arch::X86_64 => ("r10", "r11", "rcx"),
    }
}

/// Spills the five argument registers into the routine frame.
fn save_args(emitter: &mut impl Emitter) {
    let regs = invoker_exit_arg_regs(emitter);
    for (reg, offset) in regs.iter().zip([BASE, COUNT, MASK, BOUNDARY, UNLINK]) {
        abi::store_at_offset(emitter, reg, offset);
    }
}

/// Computes `dst = base - 8 * idx`, the address of owner slot `idx`.
fn slot_address(emitter: &mut impl Emitter, dst: &str, idx: &str, base: &str) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("lsl {dst}, {idx}, #3"));              // scale the slot index to its byte distance
            emitter.instruction(&format!("sub {dst}, {base}, {dst}"));          // owner slots descend from the first slot address
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov {dst}, {idx}"));                  // start from the slot index
            emitter.instruction(&format!("shl {dst}, 3"));                      // scale the slot index to its byte distance
            emitter.instruction(&format!("neg {dst}"));                         // owner slots descend from the first slot address
            emitter.instruction(&format!("add {dst}, {base}"));                 // add the first slot address
        }
    }
}

/// Branches to `label` when `idx >= limit` (unsigned).
fn branch_if_index_at_least(emitter: &mut impl Emitter, idx: &str, limit: &str, label: &str) {
    emitter.instruction(&format!("cmp {idx}, {limit}"));                        // compare the loop index with the owner limit
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("b.hs {label}")),         // stop once every owner slot was visited
        Arch::X86_64 => emitter.instruction(&format!("jae {label}")),           // stop once every owner slot was visited
    }
}

/// Branches to `label` when mask bit `idx` is set; clobbers `tmp` and leaves `mask` intact.
fn branch_if_mask_bit(emitter: &mut impl Emitter, mask: &str, idx: &str, tmp: &str, label: &str) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("lsr {tmp}, {mask}, {idx}"));          // move this slot's descriptor flag to bit zero
            emitter.instruction(&format!("tbnz {tmp}, #0, {label}"));           // raw callable descriptors use their own release entry
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("bt {mask}, {idx}"));                  // test this slot's descriptor flag
            emitter.instruction(&format!("jc {label}"));                        // raw callable descriptors use their own release entry
        }
    }
}

/// Reloads the saved boundary record and restores the handler head and diagnostic depth.
fn pop_boundary(emitter: &mut impl Emitter) {
    // The record stays out of the symbol scratch register (`r11` on x86_64) the stores below use.
    let (tmp, _, record) = scratch(emitter);
    abi::load_at_offset(emitter, record, BOUNDARY);
    activation_records::emit_restore_addressed_try_handler(emitter, tmp, record);
}

/// Splices the saved call operand record out of the activation chain.
fn unlink_record(emitter: &mut impl Emitter) {
    let record = emitter.secondary_scratch_reg();
    abi::load_at_offset(emitter, record, UNLINK);
    owner_records::unlink_record(emitter, exception_state::CALL_FRAME_CHAIN.symbol());
}

/// Emits `__rt_invoker_exit_normal`.
fn emit_normal(emitter: &mut impl Emitter) {
    let result = abi::int_result_reg(emitter);
    let (idx, base, addr) = scratch(emitter);
    emitter.blank();
    emitter.comment("--- runtime: descriptor invoker normal exit ---");
    emitter.label_global(INVOKER_EXIT_NORMAL);
    abi::emit_frame_prologue(emitter, FRAME);
    save_args(emitter);

    // -- root the boxed result in owner slot `count` while the argument owners retire --
    abi::load_at_offset(emitter, idx, COUNT);
    abi::load_at_offset(emitter, base, BASE);
    slot_address(emitter, addr, idx, base);
    abi::emit_store_to_address(emitter, result, addr, 0);
    abi::emit_store_zero_to_local_slot(emitter, IDX);

    // -- release owner slots 0..count, clearing each one first --
    emitter.label("__rt_invoker_exit_normal_loop");
    abi::load_at_offset(emitter, idx, IDX);
    abi::load_at_offset(emitter, addr, COUNT);
    branch_if_index_at_least(emitter, idx, addr, "__rt_invoker_exit_normal_done");
    abi::load_at_offset(emitter, base, BASE);
    slot_address(emitter, addr, idx, base);
    abi::emit_load_from_address(emitter, result, addr, 0);
    abi::emit_store_zero_to_address(emitter, addr, 0);
    abi::load_at_offset(emitter, base, MASK);
    branch_if_mask_bit(emitter, base, idx, addr, "__rt_invoker_exit_normal_descriptor");
    abi::emit_call_label(emitter, "__rt_decref_any");
    abi::emit_jump(emitter, "__rt_invoker_exit_normal_next");
    emitter.label("__rt_invoker_exit_normal_descriptor");
    abi::emit_call_label(emitter, "__rt_callable_descriptor_release");
    emitter.label("__rt_invoker_exit_normal_next");
    abi::load_at_offset(emitter, idx, IDX);
    emitter.instruction(&match emitter.arch() {
        Arch::AArch64 => format!("add {idx}, {idx}, #1"),
        Arch::X86_64 => format!("add {idx}, 1"),
    });                                                                         // advance to the next owner slot
    abi::store_at_offset(emitter, idx, IDX);
    abi::emit_jump(emitter, "__rt_invoker_exit_normal_loop");

    // -- reload the result, clear its root, then pop the boundary and unlink the record --
    emitter.label("__rt_invoker_exit_normal_done");
    abi::load_at_offset(emitter, idx, COUNT);
    abi::load_at_offset(emitter, base, BASE);
    slot_address(emitter, addr, idx, base);
    abi::emit_load_from_address(emitter, result, addr, 0);
    abi::emit_store_zero_to_address(emitter, addr, 0);
    abi::store_at_offset(emitter, result, RESULT);
    pop_boundary(emitter);
    unlink_record(emitter);
    abi::load_at_offset(emitter, result, RESULT);
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_return(emitter);
}

/// Emits `__rt_invoker_exit_escape`.
fn emit_escape(emitter: &mut impl Emitter) {
    let result = abi::int_result_reg(emitter);
    let (idx, base, addr) = scratch(emitter);
    let arg0 = emitter.int_arg_reg_name(0);
    let arg1 = emitter.int_arg_reg_name(1);
    let arg2 = emitter.int_arg_reg_name(2);
    emitter.blank();
    emitter.comment("--- runtime: descriptor invoker exception escape exit ---");
    emitter.label_global(INVOKER_EXIT_ESCAPE);
    abi::emit_frame_prologue(emitter, FRAME);
    save_args(emitter);
    pop_boundary(emitter);

    // -- park the active exception in the pending slot (slot count + 1) --
    abi::load_at_offset(emitter, idx, COUNT);
    emitter.instruction(&match emitter.arch() {
        Arch::AArch64 => format!("add {idx}, {idx}, #1"),
        Arch::X86_64 => format!("add {idx}, 1"),
    });                                                                         // the pending slot follows the result slot
    abi::load_at_offset(emitter, base, BASE);
    slot_address(emitter, addr, idx, base);
    abi::store_at_offset(emitter, addr, PENDING);
    exception_state::ACTIVE_EXCEPTION.emit_take(emitter, result);
    abi::emit_store_to_address(emitter, result, addr, 0);
    abi::emit_store_zero_to_local_slot(emitter, IDX);

    // -- release owner slots 0..=count through the guarded cleanup boundary --
    emitter.label("__rt_invoker_exit_escape_loop");
    abi::load_at_offset(emitter, idx, IDX);
    abi::load_at_offset(emitter, addr, COUNT);
    emitter.instruction(&match emitter.arch() {
        Arch::AArch64 => format!("add {addr}, {addr}, #1"),
        Arch::X86_64 => format!("add {addr}, 1"),
    });                                                                         // the result slot is released too
    branch_if_index_at_least(emitter, idx, addr, "__rt_invoker_exit_escape_done");
    abi::load_at_offset(emitter, base, BASE);
    slot_address(emitter, addr, idx, base);
    abi::emit_load_from_address(emitter, arg1, addr, 0);
    abi::emit_store_zero_to_address(emitter, addr, 0);
    abi::load_at_offset(emitter, base, MASK);
    branch_if_mask_bit(emitter, base, idx, addr, "__rt_invoker_exit_escape_descriptor");
    abi::emit_symbol_address(emitter, arg0, "__rt_decref_any");
    abi::emit_jump(emitter, "__rt_invoker_exit_escape_call");
    emitter.label("__rt_invoker_exit_escape_descriptor");
    abi::emit_symbol_address(emitter, arg0, "__rt_callable_descriptor_release");
    emitter.label("__rt_invoker_exit_escape_call");
    abi::load_at_offset(emitter, arg2, PENDING);
    abi::emit_call_label(emitter, "__rt_cleanup_invoke");
    abi::load_at_offset(emitter, idx, IDX);
    emitter.instruction(&match emitter.arch() {
        Arch::AArch64 => format!("add {idx}, {idx}, #1"),
        Arch::X86_64 => format!("add {idx}, 1"),
    });                                                                         // advance to the next owner slot
    abi::store_at_offset(emitter, idx, IDX);
    abi::emit_jump(emitter, "__rt_invoker_exit_escape_loop");

    // -- republish the pending exception, then unlink the record --
    emitter.label("__rt_invoker_exit_escape_done");
    abi::load_at_offset(emitter, addr, PENDING);
    abi::emit_load_from_address(emitter, result, addr, 0);
    exception_state::ACTIVE_EXCEPTION.emit_publish(emitter, result);
    unlink_record(emitter);
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_return(emitter);
}
