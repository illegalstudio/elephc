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

use crate::codegen_support::abi;
use crate::codegen_support::emit::{Emitter, EVAL_REGISTER_ROWS_ROUTINE, EVAL_REGISTER_ROW_WORDS};
use crate::codegen_support::platform::Arch;

const FRAME: usize = 48;
const CONTEXT: usize = 8;
const CURSOR: usize = 16;
const REMAINING: usize = 24;

/// Emits the shared row-replay routine for the active target.
pub(super) fn emit(emitter: &mut Emitter) {
    let (cursor, callee) = match emitter.target.arch {
        Arch::AArch64 => ("x10", "x11"),
        Arch::X86_64 => ("r10", "r11"),
    };
    let target = emitter.target;
    emitter.blank();
    emitter.comment("--- runtime: eval native inventory row replay ---");
    emitter.label_global(EVAL_REGISTER_ROWS_ROUTINE);
    abi::emit_frame_prologue(emitter, FRAME);
    abi::store_at_offset(emitter, abi::int_arg_reg_name(target, 0), CONTEXT);
    abi::store_at_offset(emitter, abi::int_arg_reg_name(target, 1), CURSOR);
    abi::store_at_offset(emitter, abi::int_arg_reg_name(target, 2), REMAINING);

    emitter.label("__rt_eval_register_rows_loop");
    abi::load_at_offset(emitter, callee, REMAINING);
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction("cbz x11, __rt_eval_register_rows_done"), // stop once every row was replayed
        Arch::X86_64 => {
            emitter.instruction("test r11, r11");                               // check whether any row is left
            emitter.instruction("jz __rt_eval_register_rows_done");             // stop once every row was replayed
        }
    }
    abi::load_at_offset(emitter, cursor, CURSOR);
    for operand in 1..EVAL_REGISTER_ROW_WORDS {
        abi::emit_load_from_address(emitter, abi::int_arg_reg_name(target, operand), cursor, operand * 8);
    }
    abi::emit_load_from_address(emitter, callee, cursor, 0);
    abi::load_at_offset(emitter, abi::int_arg_reg_name(target, 0), CONTEXT);
    abi::emit_call_reg(emitter, callee);

    abi::load_at_offset(emitter, cursor, CURSOR);
    add_immediate(emitter, cursor, (EVAL_REGISTER_ROW_WORDS * 8) as i64);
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
fn add_immediate(emitter: &mut Emitter, reg: &str, value: i64) {
    match emitter.target.arch {
        Arch::AArch64 if value >= 0 => emitter.instruction(&format!("add {reg}, {reg}, #{value}")), // advance by the constant
        Arch::AArch64 => emitter.instruction(&format!("sub {reg}, {reg}, #{}", -value)), // step back by the constant
        Arch::X86_64 => emitter.instruction(&format!("add {reg}, {value}")),    // add the signed constant
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// The routine is a global symbol on every target and makes exactly one indirect call.
    #[test]
    fn row_replay_routine_is_global_with_one_indirect_call_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit(&mut emitter);
            let asm = emitter.output();
            assert!(asm.contains(&format!("\n{EVAL_REGISTER_ROWS_ROUTINE}:")) || asm.contains(&format!("\n{}:", target.extern_symbol(EVAL_REGISTER_ROWS_ROUTINE))), "{name}");
            assert!(asm.contains(&format!(".globl {EVAL_REGISTER_ROWS_ROUTINE}")) || name.contains("macos") || name.contains("ios"), "{name}: global");
            let indirect = if name.contains("aarch64") || name.contains("arm64") { "blr x11" } else { "call r11" };
            assert_eq!(asm.matches(indirect).count(), 1, "{name}");
        }
    }
}
