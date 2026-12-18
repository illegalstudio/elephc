//! Purpose:
//! Emits readfile() and the shared output drain for registered user wrappers.
//!
//! Called from:
//! - The readfile and fpassthru builtins for registered user wrappers.
//!
//! Key details:
//! - Checks EOF before each read and streams each nonempty chunk through the normal output sink.
//! - Returns the byte count, or -2 when the wrapper rejects the open.
//! - Memoir owns the hidden descriptor and each byte chunk across PHP callbacks.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};
use elephc_memoir::{buffers::wrapper_read_owners::WrapperStreamOwners, strings::owner_pair};

/// Opens a temporary wrapper descriptor and transfers it to the shared drain.
pub fn emit_readfile_wrapper(emitter: &mut Emitter) {
    const FAIL: &str = "__rt_rfw_fail";
    const OPEN_FRAME: usize = 16;

    let target = emitter.target;
    let result = abi::int_result_reg(emitter);
    let (mode, mode_length) = match target.arch {
        Arch::AArch64 => ("x3", "x4"),
        Arch::X86_64 => ("rdi", "rsi"),
    };
    emitter.blank();
    emitter.comment("--- runtime: readfile_wrapper ---");
    emitter.label_global("__rt_readfile_wrapper");
    abi::emit_frame_prologue(emitter, OPEN_FRAME);
    abi::emit_symbol_address(emitter, mode, "_meta_mode_r");
    abi::emit_load_int_immediate(emitter, mode_length, 1);
    abi::emit_call_label(emitter, "__rt_fopen");
    match target.arch {
        Arch::AArch64 => {
            emitter.instruction("cmp x0, #0");                                  // reject a failed open before adopting the descriptor
            emitter.instruction(&format!("b.lt {FAIL}"));                       // return the open-failure sentinel
        }
        Arch::X86_64 => {
            emitter.instruction("test rax, rax");                               // reject a failed open before adopting the descriptor
            emitter.instruction(&format!("js {FAIL}"));                         // return the open-failure sentinel
        }
    }
    abi::emit_frame_restore(emitter, OPEN_FRAME);
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(target, 1), 1);
    abi::emit_jump(emitter, "__rt_wrapper_stream_drain");

    emitter.label(FAIL);
    abi::emit_load_int_immediate(emitter, result, -2);
    abi::emit_frame_restore(emitter, OPEN_FRAME);
    abi::emit_return(emitter);
    emit_wrapper_stream_drain(emitter);
}

/// Streams a wrapper descriptor through stdout, taking ownership when the second ABI argument is set.
fn emit_wrapper_stream_drain(emitter: &mut Emitter) {
    const LOOP: &str = "__rt_wrapper_stream_loop";
    const RELEASE_EOF: &str = "__rt_wrapper_stream_release_eof";
    const DONE: &str = "__rt_wrapper_stream_done";
    const CHUNK_BYTES: i64 = 4096;

    let target = emitter.target;
    let result = abi::int_result_reg(emitter);
    let (length, scratch) = match target.arch {
        Arch::AArch64 => ("x2", "x9"),
        Arch::X86_64 => ("rdx", "r8"),
    };
    emitter.label_global("__rt_wrapper_stream_drain");
    abi::emit_frame_prologue(emitter, WrapperStreamOwners::FRAME_BYTES);
    WrapperStreamOwners::emit_begin(emitter);

    emitter.label(LOOP);
    WrapperStreamOwners::emit_load_fd(emitter);
    abi::emit_call_label(emitter, "__rt_feof");
    abi::emit_branch_if_int_result_nonzero(emitter, DONE);
    WrapperStreamOwners::emit_load_fd(emitter);
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(target, 1), CHUNK_BYTES);
    abi::emit_call_label(emitter, "__rt_fread");
    abi::emit_branch_if_zero_wide(emitter, length, RELEASE_EOF);
    WrapperStreamOwners::emit_consume_chunk(emitter, |emitter| {
        abi::emit_load_temporary_stack_slot(emitter, scratch, WrapperStreamOwners::COUNT);
        match target.arch {
            Arch::AArch64 => {
                emitter.instruction("add x9, x9, x2");                          // include this chunk in the output byte count
            }
            Arch::X86_64 => {
                emitter.instruction("add r8, rdx");                             // include this chunk in the output byte count
                abi::emit_reg_move(emitter, "rsi", result);
            }
        }
        abi::emit_store_to_sp(emitter, scratch, WrapperStreamOwners::COUNT);
        abi::emit_call_label(emitter, "__rt_vd_write");
    });
    abi::emit_jump(emitter, LOOP);

    emitter.label(RELEASE_EOF);
    owner_pair::emit_retire_owned_result(emitter);
    emitter.label(DONE);
    WrapperStreamOwners::emit_finish(emitter);
    abi::emit_load_temporary_stack_slot(emitter, result, WrapperStreamOwners::COUNT);
    abi::emit_frame_restore(emitter, WrapperStreamOwners::FRAME_BYTES);
    abi::emit_return(emitter);
    WrapperStreamOwners::emit_callbacks(emitter);
}
