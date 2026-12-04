//! Purpose:
//! Emits the native runtime helper for creating a temporary file.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via the I/O emitter.
//!
//! Key details:
//! - Resolve the directory before creation and return the path written by mkstemp.
//! - Keep the mutable template in the call frame until it can be persisted.

use super::super::arrays::value_error;
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

const DIRECTORY_PTR: usize = 0;
const DIRECTORY_LEN: usize = 8;
const INPUT_PREFIX_PTR: usize = 16;
const INPUT_PREFIX_LEN: usize = 24;
const TRYING_SYSTEM_DIR: usize = 32;
const PREFIX: usize = 48;
const TEMPLATE: usize = PREFIX + 64;
// Room for realpath's 4096 bytes, a slash, 63 prefix bytes, and the mkstemp suffix.
const FRAME: usize = TEMPLATE + 4096 + 80 + 16;
const FALLBACK_NOTICE: &str = "Notice: tempnam(): file created in the system's temporary directory\n";
const DIRECTORY_ERROR: &str = "tempnam(): Argument #1 ($directory) must not contain any null bytes";
const PREFIX_ERROR: &str = "tempnam(): Argument #2 ($prefix) must not contain any null bytes";

/// Creates and closes a unique file in the resolved directory, returning its owned path.
pub fn emit_tempnam(emitter: &mut Emitter) {
    let arm = emitter.target.arch == Arch::AArch64;
    let (ptr, len) = abi::string_result_regs(emitter);
    let (prefix_ptr, prefix_len) = if arm { ("x3", "x4") } else { ("rdi", "rsi") };
    let result = abi::int_result_reg(emitter);
    let arg0 = abi::int_arg_reg_name(emitter.target, 0);
    let arg1 = abi::int_arg_reg_name(emitter.target, 1);
    let arg2 = abi::int_arg_reg_name(emitter.target, 2);

    emitter.blank();
    emitter.raw("    .p2align 2");
    emitter.comment("--- runtime: tempnam ---");
    emitter.label_global("__rt_tempnam");
    abi::emit_frame_prologue(emitter, FRAME);

    // -- Reject embedded null bytes before any filesystem call can truncate the path. --
    abi::emit_store_to_sp(emitter, ptr, DIRECTORY_PTR);
    abi::emit_store_to_sp(emitter, len, DIRECTORY_LEN);
    abi::emit_store_to_sp(emitter, prefix_ptr, INPUT_PREFIX_PTR);
    abi::emit_store_to_sp(emitter, prefix_len, INPUT_PREFIX_LEN);
    emit_tempnam_argument_guard(emitter, DIRECTORY_PTR, DIRECTORY_LEN, "directory");
    emit_tempnam_argument_guard(emitter, INPUT_PREFIX_PTR, INPUT_PREFIX_LEN, "prefix");

    // -- Normalize the prefix to a filename component and preserve it across retries. --
    abi::emit_load_temporary_stack_slot(emitter, ptr, INPUT_PREFIX_PTR);
    abi::emit_load_temporary_stack_slot(emitter, len, INPUT_PREFIX_LEN);
    abi::emit_load_int_immediate(emitter, prefix_len, 0);
    abi::emit_call_label(emitter, "__rt_basename");
    if arm {
        emitter.instruction("mov x9, #63");                                     // PHP keeps up to 63 bytes of the basename
        emitter.instruction("cmp x2, x9");                                      // compare the basename length with the limit
        emitter.instruction("csel x2, x2, x9, ls");                             // keep the shorter length
    } else {
        emitter.instruction("mov r10d, 63");                                    // PHP keeps up to 63 bytes of the basename
        emitter.instruction("cmp rdx, r10");                                    // compare the basename length with the limit
        emitter.instruction("cmova rdx, r10");                                  // keep the shorter length
    }
    abi::emit_reg_move(emitter, arg1, ptr);
    abi::emit_reg_move(emitter, arg2, len);
    abi::emit_temporary_stack_address(emitter, arg0, PREFIX);
    if arm {
        emitter.instruction("strb wzr, [x0, x2]");                              // terminate the bounded prefix in frame storage
    } else {
        emitter.instruction("mov BYTE PTR [rdi + rdx], 0");                     // terminate the bounded prefix in frame storage
    }
    abi::emit_branch_if_zero_wide(emitter, arg2, "__rt_tempnam_prefix_ready");
    emitter.bl_c("memcpy");

    emitter.label("__rt_tempnam_prefix_ready");
    abi::emit_load_temporary_stack_slot(emitter, len, DIRECTORY_LEN);
    abi::emit_load_int_immediate(emitter, result, 0);
    abi::emit_store_to_sp(emitter, result, TRYING_SYSTEM_DIR);
    abi::emit_branch_if_zero_wide(emitter, len, "__rt_tempnam_system");
    abi::emit_load_temporary_stack_slot(emitter, ptr, DIRECTORY_PTR);
    abi::emit_call_label(emitter, "__rt_cstr");
    abi::emit_reg_move(emitter, arg0, result);

    // -- Resolve the directory before constructing the template in the same frame buffer. --
    emitter.label("__rt_tempnam_try");
    abi::emit_temporary_stack_address(emitter, arg1, TEMPLATE);
    emitter.bl_c("realpath");
    abi::emit_branch_if_int_result_zero(emitter, "__rt_tempnam_retry");
    if arm {
        emitter.instruction("ldrb w9, [x0, #1]");                               // only the canonical root is already slash-terminated
        emitter.instruction("cbz w9, __rt_tempnam_append_prefix");              // reuse the root's slash
    } else {
        emitter.instruction("cmp BYTE PTR [rax + 1], 0");                       // only the canonical root is already slash-terminated
        emitter.instruction("je __rt_tempnam_append_prefix");                   // reuse the root's slash
    }
    abi::emit_reg_move(emitter, arg0, result);
    abi::emit_symbol_address(emitter, arg1, "__rt_tempnam_slash");
    emitter.bl_c("strcat");

    emitter.label("__rt_tempnam_append_prefix");
    abi::emit_temporary_stack_address(emitter, arg1, PREFIX);
    abi::emit_temporary_stack_address(emitter, arg0, TEMPLATE);
    emitter.bl_c("strcat");
    abi::emit_reg_move(emitter, arg0, result);
    abi::emit_symbol_address(emitter, arg1, "__rt_tempnam_suffix");
    emitter.bl_c("strcat");

    // -- Create with mkstemp and close the descriptor before returning the path. --
    abi::emit_reg_move(emitter, arg0, result);
    emitter.bl_c("mkstemp");
    if arm {
        emitter.instruction("tbnz w0, #31, __rt_tempnam_retry");                // a negative C int means no file was created
    } else {
        emitter.instruction("test eax, eax");                                   // test the signed C int descriptor
        emitter.instruction("js __rt_tempnam_retry");                           // a negative C int means no file was created
    }
    abi::emit_reg_move(emitter, arg0, result);
    emitter.bl_c("close");
    abi::emit_temporary_stack_address(emitter, arg0, TEMPLATE);
    emitter.bl_c("strlen");
    abi::emit_reg_move(emitter, len, result);
    abi::emit_temporary_stack_address(emitter, ptr, TEMPLATE);
    abi::emit_call_label(emitter, "__rt_str_persist");
    abi::emit_jump(emitter, "__rt_tempnam_done");

    // -- Retry once in Elephc's system temporary directory. --
    emitter.label("__rt_tempnam_retry");
    abi::emit_load_temporary_stack_slot(emitter, result, TRYING_SYSTEM_DIR);
    abi::emit_branch_if_int_result_nonzero(emitter, "__rt_tempnam_fail");
    let (notice_ptr, notice_len) = if arm { (ptr, len) } else { (arg0, arg1) };
    abi::emit_symbol_address(emitter, notice_ptr, "__rt_tempnam_notice");
    abi::emit_load_int_immediate(emitter, notice_len, FALLBACK_NOTICE.len() as i64);
    abi::emit_call_label(emitter, "__rt_diag_warning");

    emitter.label("__rt_tempnam_system");
    abi::emit_load_int_immediate(emitter, result, 1);
    abi::emit_store_to_sp(emitter, result, TRYING_SYSTEM_DIR);
    abi::emit_symbol_address(emitter, arg0, "__rt_tempnam_system_dir");
    abi::emit_jump(emitter, "__rt_tempnam_try");

    emitter.label("__rt_tempnam_fail");
    abi::emit_load_int_immediate(emitter, ptr, 0);
    abi::emit_load_int_immediate(emitter, len, 0);
    emitter.label("__rt_tempnam_done");
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_return(emitter);

    emit_tempnam_argument_error(emitter, "directory", DIRECTORY_ERROR);
    emit_tempnam_argument_error(emitter, "prefix", PREFIX_ERROR);

    emitter.label("__rt_tempnam_slash");
    emitter.raw(r#"    .asciz "/""#);
    emitter.label("__rt_tempnam_suffix");
    emitter.raw(r#"    .asciz "XXXXXX""#);
    emitter.label("__rt_tempnam_system_dir");
    emitter.raw(r#"    .asciz "/tmp""#);
    emitter.label("__rt_tempnam_notice");
    emitter.raw(&format!("    .ascii {FALLBACK_NOTICE:?}"));
    emitter.raw("    .p2align 2");
}

/// Checks the complete PHP string before passing its bytes to a C path API.
fn emit_tempnam_argument_guard(emitter: &mut Emitter, ptr_slot: usize, len_slot: usize, name: &str) {
    let arg0 = abi::int_arg_reg_name(emitter.target, 0);
    let arg1 = abi::int_arg_reg_name(emitter.target, 1);
    let arg2 = abi::int_arg_reg_name(emitter.target, 2);
    let valid = format!("__rt_tempnam_valid_{name}");
    let invalid = format!("__rt_tempnam_invalid_{name}");
    abi::emit_load_temporary_stack_slot(emitter, arg2, len_slot);
    abi::emit_branch_if_zero_wide(emitter, arg2, &valid);
    abi::emit_load_temporary_stack_slot(emitter, arg0, ptr_slot);
    abi::emit_load_int_immediate(emitter, arg1, 0);
    emitter.bl_c("memchr");
    abi::emit_branch_if_int_result_nonzero(emitter, &invalid);
    emitter.label(&valid);
}

/// Leaves the tempnam frame and throws PHP's ValueError for the invalid argument.
fn emit_tempnam_argument_error(emitter: &mut Emitter, name: &str, message: &str) {
    let message_symbol = format!("__rt_tempnam_error_{name}");
    emitter.label(&format!("__rt_tempnam_invalid_{name}"));
    abi::emit_frame_restore(emitter, FRAME);
    match emitter.target.arch {
        Arch::AArch64 => {
            value_error::emit_throw_value_error_aarch64(emitter, &message_symbol, message.len())
        }
        Arch::X86_64 => {
            value_error::emit_throw_value_error_x86_64(emitter, &message_symbol, message.len())
        }
    }
    emitter.label(&message_symbol);
    emitter.raw(&format!("    .ascii {message:?}"));
    emitter.raw("    .p2align 2");
}
