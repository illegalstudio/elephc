//! Purpose:
//! Emits the code that keeps a runtime helper's unfinished output while user code runs: the
//! bytes in the shared scratch buffer, and the global state of a `json_encode()` under way.
//!
//! Called from:
//! - Helpers that can reach a lazy initializer, a property hook or a destructor halfway.
//!
//! Key details:
//! - The copy of the scratch bytes is an owned string, released by the exception chain when the
//!   user code throws.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// The global state of a `json_encode()` under way, which user code may change.
const JSON_STATE: [&str; 5] = [
    "_json_last_error",
    "_json_active_flags",
    "_json_active_depth",
    "_json_indent_depth",
    "_json_depth_limit",
];

/// Names the scratch registers these sequences use besides the string result registers.
fn scratch_pair(emitter: &Emitter) -> (&'static str, &'static str) {
    match emitter.target.arch {
        Arch::AArch64 => ("x10", "x11"),
        Arch::X86_64 => ("r10", "r11"),
    }
}

/// The frame slots and labels of one stretch of user code.
pub(crate) struct ScratchScope<'a> {
    /// Frame slot that owns the copy of the bytes.
    pub(crate) prefix: usize,
    /// Frame slot that holds their number.
    pub(crate) length: usize,
    /// Stack offset of the 48-byte owner record.
    pub(crate) record: usize,
    /// Prefix of the labels this stretch emits.
    pub(crate) label: &'a str,
}

/// Copies the scratch bytes written so far before user code runs. Clobbers every argument and
/// result register.
pub(crate) fn emit_keep_scratch(emitter: &mut Emitter, scope: &ScratchScope<'_>) {
    let (scratch, owner) = scratch_pair(emitter);
    let (text, length) = abi::string_result_regs(emitter);
    let call = format!("{}_call", scope.label);
    abi::emit_load_int_immediate(emitter, scratch, 0);
    abi::store_at_offset(emitter, scratch, scope.prefix);
    abi::emit_load_symbol_to_reg(emitter, length, "_concat_off", 0);
    abi::store_at_offset(emitter, length, scope.length);
    abi::emit_branch_if_zero_wide(emitter, length, &call);
    abi::emit_symbol_address(emitter, text, "_concat_buf");
    abi::emit_call_label(emitter, "__rt_str_persist");
    abi::store_at_offset(emitter, text, scope.prefix);
    emitter.label(&call);
    abi::emit_frame_slot_address(emitter, owner, scope.prefix);
    abi::emit_link_call_operand_owner_at_stack(emitter, owner, false, scope.record);
}

/// Puts the bytes of [`emit_keep_scratch`] back. Clobbers every argument and result register.
pub(crate) fn emit_put_scratch_back(emitter: &mut Emitter, scope: &ScratchScope<'_>) {
    let (scratch, address) = scratch_pair(emitter);
    let result = abi::int_result_reg(emitter);
    let done = format!("{}_kept", scope.label);
    abi::emit_unlink_call_operand_owner_at_stack(emitter, scope.record);
    abi::load_at_offset(emitter, scratch, scope.length);
    abi::emit_symbol_address(emitter, address, "_concat_off");
    abi::emit_store_to_address(emitter, scratch, address, 0);
    abi::load_at_offset(emitter, result, scope.prefix);
    abi::emit_branch_if_zero_wide(emitter, result, &done);
    emit_copy_back(emitter, scope.label);
    abi::emit_call_label(emitter, "__rt_decref_any");
    emitter.label(&done);
}

/// Copies the kept bytes at the result register back to the start of the scratch buffer; the
/// first scratch register holds their number.
fn emit_copy_back(emitter: &mut Emitter, label: &str) {
    let (copy, copied) = (format!("{label}_copy"), format!("{label}_copied"));
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(emitter, "x12", "_concat_buf");
            emitter.label(&copy);
            emitter.instruction(&format!("cbz x10, {copied}"));                 // every byte is back
            emitter.instruction("sub x10, x10, #1");                            // take the last byte that is not
            emitter.instruction("ldrb w13, [x0, x10]");                         // read the kept byte
            emitter.instruction("strb w13, [x12, x10]");                        // write it where the walker left it
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(emitter, "r8", "_concat_buf");
            emitter.label(&copy);
            emitter.instruction("test r10, r10");                               // is every byte back?
            emitter.instruction(&format!("jz {copied}"));                       // yes: release the copy
            emitter.instruction("sub r10, 1");                                  // take the last byte that is not
            emitter.instruction("mov cl, BYTE PTR [rax + r10]");                // read the kept byte
            emitter.instruction("mov BYTE PTR [r8 + r10], cl");                 // write it where the walker left it
        }
    }
    abi::emit_jump(emitter, &copy);
    emitter.label(&copied);
}

/// Saves the JSON state in five frame slots, the first at `slot`.
pub(crate) fn emit_keep_json_state(emitter: &mut Emitter, slot: usize) {
    let (scratch, _) = scratch_pair(emitter);
    for (index, symbol) in JSON_STATE.iter().enumerate() {
        abi::emit_load_symbol_to_reg(emitter, scratch, symbol, 0);
        abi::store_at_offset(emitter, scratch, slot + index * 8);
    }
}

/// Restores the JSON state from [`emit_keep_json_state`]. The result registers survive.
pub(crate) fn emit_put_json_state_back(emitter: &mut Emitter, slot: usize) {
    let (scratch, address) = scratch_pair(emitter);
    for (index, symbol) in JSON_STATE.iter().enumerate() {
        abi::load_at_offset(emitter, scratch, slot + index * 8);
        abi::emit_symbol_address(emitter, address, symbol);
        abi::emit_store_to_address(emitter, scratch, address, 0);
    }
}
