//! Purpose:
//! Emits `__rt_eval_register_rows`, the routine that replays a table of native-inventory
//! registration calls: for every six-word row it loads the callee address and five operands and
//! calls the callee with the eval context handle in the first argument register.
//!
//! Called from:
//! - `crate::codegen_support::runtime::eval_bridge::emit_eval_bridge_runtime()`.
//! - The module-level `__elephc_eval_register_inventory` helper, through the table of rows that
//!   `Emitter::end_row_capture` builds.
//!
//! Key details:
//! - Arguments: handle, address of the first row, row count. Callee results are discarded, so
//!   only callees whose result nobody reads are ever recorded as rows.
//! - Every row loads exactly five operands, so a callee that declares fewer parameters simply
//!   ignores the surplus registers. Rows run strictly in table order.
//! - The routine owns a 16-byte aligned frame so each indirect call is System V aligned.

use crate::{Arch, Emitter, abi};

/// Runtime routine that walks a table of native-inventory registration calls.
pub const ROUTINE: &str = "__rt_eval_register_rows";
/// Arguments after the shared eval-context handle in each registration call.
pub const OPERANDS: usize = 5;
/// Words in a row: the function address followed by the operand words.
pub const WORDS: usize = 1 + OPERANDS;

const FRAME: usize = 48;
const CONTEXT: usize = 8;
const CURSOR: usize = 16;
const REMAINING: usize = 24;

/// Emits the shared row-replay routine for the active target.
pub fn emit(emitter: &mut impl Emitter) {
    let (cursor, callee) = match emitter.arch() {
        Arch::AArch64 => ("x10", "x11"),
        Arch::X86_64 => ("r10", "r11"),
    };
    emitter.blank();
    emitter.comment("--- runtime: eval native inventory row replay ---");
    emitter.label_global(ROUTINE);
    abi::emit_frame_prologue(emitter, FRAME);
    abi::store_at_offset(emitter, emitter.int_arg_reg_name(0), CONTEXT);
    abi::store_at_offset(emitter, emitter.int_arg_reg_name(1), CURSOR);
    abi::store_at_offset(emitter, emitter.int_arg_reg_name(2), REMAINING);

    emitter.label("__rt_eval_register_rows_loop");
    abi::load_at_offset(emitter, callee, REMAINING);
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction("cbz x11, __rt_eval_register_rows_done"), // stop once every row was replayed
        Arch::X86_64 => {
            emitter.instruction("test r11, r11");                               // check whether any row is left
            emitter.instruction("jz __rt_eval_register_rows_done");             // stop once every row was replayed
        }
    }
    abi::load_at_offset(emitter, cursor, CURSOR);
    for operand in 1..WORDS {
        abi::emit_load_from_address(emitter, emitter.int_arg_reg_name(operand), cursor, operand * 8);
    }
    abi::emit_load_from_address(emitter, callee, cursor, 0);
    abi::load_at_offset(emitter, emitter.int_arg_reg_name(0), CONTEXT);
    abi::emit_call_reg(emitter, callee);

    abi::load_at_offset(emitter, cursor, CURSOR);
    add_immediate(emitter, cursor, (WORDS * 8) as i64);
    abi::store_at_offset(emitter, cursor, CURSOR);
    abi::load_at_offset(emitter, cursor, REMAINING);
    add_immediate(emitter, cursor, -1);
    abi::store_at_offset(emitter, cursor, REMAINING);
    abi::emit_jump(emitter, "__rt_eval_register_rows_loop");

    emitter.label("__rt_eval_register_rows_done");
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_return(emitter);
}

/// Adds a small signed constant to `reg`.
fn add_immediate(emitter: &mut impl Emitter, reg: &str, value: i64) {
    match emitter.arch() {
        Arch::AArch64 if value >= 0 => emitter.instruction(&format!("add {reg}, {reg}, #{value}")), // advance by the constant
        Arch::AArch64 => emitter.instruction(&format!("sub {reg}, {reg}, #{}", -value)), // step back by the constant
        Arch::X86_64 => emitter.instruction(&format!("add {reg}, {value}")),    // add the signed constant
    }
}
