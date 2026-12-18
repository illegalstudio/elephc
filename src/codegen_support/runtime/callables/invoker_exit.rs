//! Purpose:
//! Emits the two shared exit routines of descriptor-based callable invokers: the normal return
//! (`__rt_invoker_exit_normal`) and the exception escape (`__rt_invoker_exit_escape`).
//! They retire the argument owner slots, pop the native exception boundary and unlink the call
//! operand record, work every invoker used to inline.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()`.
//! - The invoker emitter in `crate::codegen::runtime_callable_invoker::argument_owners`.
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

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::{Arch, Target};
use crate::codegen_support::try_handlers::TRY_HANDLER_DIAG_DEPTH_OFFSET;

/// Label of the shared normal-return exit routine.
pub(crate) const INVOKER_EXIT_NORMAL: &str = "__rt_invoker_exit_normal";
/// Label of the shared exception-escape exit routine.
pub(crate) const INVOKER_EXIT_ESCAPE: &str = "__rt_invoker_exit_escape";
/// Largest owner count the descriptor-slot bitmask can describe.
pub(crate) const INVOKER_EXIT_MAX_OWNERS: usize = 63;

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
pub(crate) fn invoker_exit_arg_regs(target: Target) -> [&'static str; 5] {
    [
        abi::int_arg_reg_name(target, 1),
        abi::int_arg_reg_name(target, 2),
        abi::int_arg_reg_name(target, 3),
        abi::int_arg_reg_name(target, 4),
        abi::int_arg_reg_name(target, 5),
    ]
}

/// Emits both shared invoker exit routines for the active target.
pub(crate) fn emit_invoker_exits(emitter: &mut Emitter) {
    emit_normal(emitter);
    emit_escape(emitter);
}

/// Scratch registers (index, base, address) the routines use between calls.
fn scratch(emitter: &Emitter) -> (&'static str, &'static str, &'static str) {
    match emitter.target.arch {
        Arch::AArch64 => ("x10", "x11", "x12"),
        Arch::X86_64 => ("r10", "r11", "rcx"),
    }
}

/// Spills the five argument registers into the routine frame.
fn save_args(emitter: &mut Emitter) {
    let regs = invoker_exit_arg_regs(emitter.target);
    for (reg, offset) in regs.iter().zip([BASE, COUNT, MASK, BOUNDARY, UNLINK]) {
        abi::store_at_offset(emitter, reg, offset);
    }
}

/// Computes `dst = base - 8 * idx`, the address of owner slot `idx`.
fn slot_address(emitter: &mut Emitter, dst: &str, idx: &str, base: &str) {
    match emitter.target.arch {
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
fn branch_if_index_at_least(emitter: &mut Emitter, idx: &str, limit: &str, label: &str) {
    emitter.instruction(&format!("cmp {idx}, {limit}"));                        // compare the loop index with the owner limit
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction(&format!("b.hs {label}")),         // stop once every owner slot was visited
        Arch::X86_64 => emitter.instruction(&format!("jae {label}")),           // stop once every owner slot was visited
    }
}

/// Branches to `label` when mask bit `idx` is set; clobbers `tmp` and leaves `mask` intact.
fn branch_if_mask_bit(emitter: &mut Emitter, mask: &str, idx: &str, tmp: &str, label: &str) {
    match emitter.target.arch {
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
fn pop_boundary(emitter: &mut Emitter) {
    // The record stays out of the symbol scratch register (`r11` on x86_64) the stores below use.
    let (tmp, _, record) = scratch(emitter);
    abi::load_at_offset(emitter, record, BOUNDARY);
    abi::emit_load_from_address(emitter, tmp, record, 0);
    abi::emit_store_reg_to_symbol(emitter, tmp, "_exc_handler_top", 0);
    abi::emit_load_from_address(emitter, tmp, record, TRY_HANDLER_DIAG_DEPTH_OFFSET);
    abi::emit_store_reg_to_symbol(emitter, tmp, "_rt_diag_suppression", 0);
}

/// Splices the saved call operand record out of the activation chain.
fn unlink_record(emitter: &mut Emitter) {
    let address = match emitter.target.arch {
        Arch::AArch64 => "x12",
        Arch::X86_64 => "rdx",
    };
    abi::load_at_offset(emitter, address, UNLINK);
    abi::emit_unlink_call_operand_owner_at_address(emitter, address);
}

/// Emits `__rt_invoker_exit_normal`.
fn emit_normal(emitter: &mut Emitter) {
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
    emitter.instruction(&match emitter.target.arch {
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
fn emit_escape(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    let (idx, base, addr) = scratch(emitter);
    let arg0 = abi::int_arg_reg_name(emitter.target, 0);
    let arg1 = abi::int_arg_reg_name(emitter.target, 1);
    let arg2 = abi::int_arg_reg_name(emitter.target, 2);
    emitter.blank();
    emitter.comment("--- runtime: descriptor invoker exception escape exit ---");
    emitter.label_global(INVOKER_EXIT_ESCAPE);
    abi::emit_frame_prologue(emitter, FRAME);
    save_args(emitter);
    pop_boundary(emitter);

    // -- park the active exception in the pending slot (slot count + 1) --
    abi::load_at_offset(emitter, idx, COUNT);
    emitter.instruction(&match emitter.target.arch {
        Arch::AArch64 => format!("add {idx}, {idx}, #1"),
        Arch::X86_64 => format!("add {idx}, 1"),
    });                                                                         // the pending slot follows the result slot
    abi::load_at_offset(emitter, base, BASE);
    slot_address(emitter, addr, idx, base);
    abi::store_at_offset(emitter, addr, PENDING);
    abi::emit_load_symbol_to_reg(emitter, result, "_exc_value", 0);
    abi::emit_store_to_address(emitter, result, addr, 0);
    abi::emit_store_zero_to_symbol(emitter, "_exc_value", 0);
    abi::emit_store_zero_to_local_slot(emitter, IDX);

    // -- release owner slots 0..=count through the guarded cleanup boundary --
    emitter.label("__rt_invoker_exit_escape_loop");
    abi::load_at_offset(emitter, idx, IDX);
    abi::load_at_offset(emitter, addr, COUNT);
    emitter.instruction(&match emitter.target.arch {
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
    emitter.instruction(&match emitter.target.arch {
        Arch::AArch64 => format!("add {idx}, {idx}, #1"),
        Arch::X86_64 => format!("add {idx}, 1"),
    });                                                                         // advance to the next owner slot
    abi::store_at_offset(emitter, idx, IDX);
    abi::emit_jump(emitter, "__rt_invoker_exit_escape_loop");

    // -- republish the pending exception, then unlink the record --
    emitter.label("__rt_invoker_exit_escape_done");
    abi::load_at_offset(emitter, addr, PENDING);
    abi::emit_load_from_address(emitter, result, addr, 0);
    abi::emit_store_reg_to_symbol(emitter, result, "_exc_value", 0);
    unlink_record(emitter);
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_return(emitter);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The normal exit keeps the boxed result across every owner release on every target.
    ///
    /// Only one boxed Mixed pointer reaches this routine: the invoker boxes strings (pointer and
    /// length pair), floats and every other result kind into one cell before the exit call, so
    /// the result register never holds a pair that a release call could clobber. The routine
    /// stores that pointer into owner slot `count` before the first release, the release loop
    /// stops below `count` (so the slot is never released), each release call is preceded by a
    /// reload of the owner pointer into the argument register, and the pointer is reloaded from
    /// the slot after the last release and re-parked in the frame across the boundary pop.
    #[test]
    fn normal_exit_preserves_the_boxed_result_across_releases_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let x86 = matches!(target.arch, Arch::X86_64);
            let mut emitter = Emitter::new(target);
            emit_normal(&mut emitter);
            let asm = emitter.output();
            let lines: Vec<&str> = asm.lines().map(str::trim).collect();
            let position = |needle: &str| {
                lines.iter().position(|line| line.starts_with(needle))
                    .unwrap_or_else(|| panic!("{name}: missing {needle}\n{asm}"))
            };
            let is_call = |line: &&str| line.contains("__rt_decref_any") || line.contains("__rt_callable_descriptor_release");
            let first_call = lines.iter().position(|l| is_call(l)).unwrap();
            let last_call = lines.iter().rposition(|l| is_call(l)).unwrap();
            assert_eq!(lines.iter().filter(|l| is_call(l)).count(), 2, "{name}: one release call per entry kind");
            // The result register is stored through the slot address register before any release.
            let store = if x86 { "mov QWORD PTR [rcx], rax" } else { "str x0, [x12]" };
            let load = if x86 { "mov rax, QWORD PTR [rcx]" } else { "ldr x0, [x12]" };
            assert!(lines[..first_call].iter().any(|l| *l == store), "{name}: result stored before the first release\n{asm}");
            // Each release is fed from a slot reload, never from the result's old value.
            let loop_label = position("__rt_invoker_exit_normal_loop:");
            let done_label = position("__rt_invoker_exit_normal_done:");
            assert!(loop_label < first_call && last_call < done_label, "{name}: calls sit inside the loop");
            assert!(lines[loop_label..first_call].iter().any(|l| *l == load), "{name}: owner reloaded before release");
            // The loop bound compares against `count` and exits unsigned-at-or-above, so slot `count` survives.
            let exit_branch = if x86 { "jae __rt_invoker_exit_normal_done" } else { "b.hs __rt_invoker_exit_normal_done" };
            assert!(lines[loop_label..first_call].iter().any(|l| *l == exit_branch), "{name}: loop bound");
            // After the loop the pointer is reloaded from slot `count` before any further call.
            let after = &lines[done_label..];
            let reload = after.iter().position(|l| *l == load).unwrap_or_else(|| panic!("{name}: no reload\n{asm}"));
            let next_call = after.iter().position(|l| l.starts_with("bl ") || l.starts_with("call ")).unwrap_or(usize::MAX);
            assert!(reload < next_call, "{name}: result reloaded before the boundary pop and unlink calls");
            // The final value returned is the one parked in the frame slot, not a scratch leftover.
            let final_reload = if x86 { format!("mov rax, QWORD PTR [rbp - {}]", RESULT) } else { format!("ldur x0, [x29, #-{}]", RESULT) };
            assert!(lines.iter().any(|l| *l == final_reload), "{name}: final reload of the parked result\n{asm}");
        }
    }

    /// Both routines are global symbols on every target and reach the right release entries.
    #[test]
    fn exit_routines_are_global_and_call_the_release_entries_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_invoker_exits(&mut emitter);
            let asm = emitter.output();
            for label in [INVOKER_EXIT_NORMAL, INVOKER_EXIT_ESCAPE] {
                assert!(asm.contains(&format!("\n{}:", target.extern_symbol(label)))
                    || asm.contains(&format!("\n{label}:")), "{name}: {label} is not a label");
                assert!(asm.contains(&format!(".globl {}", target.extern_symbol(label)))
                    || asm.contains(&format!(".globl {label}")), "{name}: {label} is not global");
            }
            assert_eq!(asm.matches("__rt_cleanup_invoke").count(), 1, "{name}: one guarded cleanup call");
            assert!(asm.contains("__rt_callable_descriptor_release"), "{name}");
            assert!(asm.contains("__rt_decref_any"), "{name}");
            assert!(asm.contains(elephc_memoir::exception_state::HANDLER_CHAIN.symbol()) && asm.contains("_rt_diag_suppression"), "{name}");
        }
    }
}
