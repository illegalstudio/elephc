//! Purpose:
//! Shares the per-descriptor state of the program's own streams (`STDIN`, `STDOUT`, `STDERR`
//! and every stream compiled code opened) with Magician.
//!
//! Called from:
//! - `super::emit_eval_bridge_runtime()`; Magician calls the C entry around its own I/O.
//!
//! Key details:
//! - Both sides read and write the same descriptor without buffering, so the kernel offset is
//!   already common. Only the end-of-file flag and the close bookkeeping live in the runtime.
//! - A descriptor whose bytes the runtime transforms (filter, TLS session, buffered filtered
//!   bytes) or that names a directory is reported as such: Magician must not touch it.
//! - The entry never enters PHP code, so no exception can cross the Rust caller.

use super::*;
use crate::codegen_support::fd_tables::{self, FdTable};

/// Clears the end-of-file flag of the descriptor.
const CLEAR_EOF: u32 = 0;
/// Sets the end-of-file flag of the descriptor.
const SET_EOF: u32 = 1;
/// Answers the state bits of the descriptor.
const QUERY: u32 = 2;
/// Forgets every per-descriptor state, right before Magician closes the descriptor.
const RETIRE: u32 = 3;
/// State bit of a descriptor Magician cannot read or write directly. Bit 0 is the
/// end-of-file flag itself, stored as 0 or 1.
const TRANSFORMED: u32 = 2;

/// Byte-sized tables a closed descriptor must not leave behind.
const BYTE_STATE: [FdTable; 3] = [FdTable::EofFlags, FdTable::PhpWrapperFds, FdTable::StreamOrigin];

/// Emits `__elephc_eval_host_stream(fd, action) -> state`.
pub(super) fn emit(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: eval access to the program's streams ---");
    label_c_global(emitter, "__elephc_eval_host_stream");
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64(emitter),
        Arch::X86_64 => emit_x86_64(emitter),
    }
}

/// Emits the AArch64 body: x0 = descriptor, x1 = action, result in x0.
fn emit_aarch64(emitter: &mut Emitter) {
    emitter.instruction("stp x29, x30, [sp, #-16]!");                           // save the frame record around the runtime helpers
    emitter.instruction("mov x29, sp");                                         // establish the frame pointer
    for (action, label) in [
        (SET_EOF, "__elephc_eval_host_stream_set"),
        (QUERY, "__elephc_eval_host_stream_query"),
        (RETIRE, "__elephc_eval_host_stream_retire"),
    ] {
        emitter.instruction(&format!("cmp x1, #{action}"));                     // which action does Magician request?
        emitter.instruction(&format!("b.eq {label}"));                          // enter its body
    }
    debug_assert_eq!(CLEAR_EOF, 0);

    // -- clear the end-of-file flag after a write or a seek --
    fd_tables::emit_fd_slot_address(emitter, FdTable::EofFlags, "x0", "x9", "x10");
    emitter.instruction("strb wzr, [x9]");                                      // the stream may be read again
    emitter.instruction("b __elephc_eval_host_stream_zero");                    // nothing to report

    // -- set the end-of-file flag after a read found no more bytes --
    emitter.label("__elephc_eval_host_stream_set");
    fd_tables::emit_fd_slot_grow_address(emitter, FdTable::EofFlags, "x0", "x9");
    emitter.instruction("mov w10, #1");                                         // end-of-file marker
    emitter.instruction("strb w10, [x9]");                                      // compiled feof() answers true as well
    emitter.instruction("b __elephc_eval_host_stream_zero");                    // nothing to report

    // -- gather the state bits --
    emitter.label("__elephc_eval_host_stream_query");
    emitter.instruction("mov x11, #0");                                         // transformation evidence found so far
    for table in [FdTable::ReadFilters, FdTable::WriteFilters] {
        fd_tables::emit_fd_slot_address(emitter, table, "x0", "x9", "x10");
        emitter.instruction("ldrb w9, [x9]");                                   // attached filter identifier, 0 for none
        emitter.instruction("orr x11, x11, x9");                                // a filter transforms the bytes
    }
    for table in [FdTable::TlsSessions, FdTable::DirHandles, FdTable::GlobHandles, FdTable::ReadAhead] {
        fd_tables::emit_fd_slot_address(emitter, table, "x0", "x9", "x10");
        emitter.instruction("ldr x9, [x9]");                                    // session, directory or read-ahead pointer, 0 for none
        emitter.instruction("orr x11, x11, x9");                                // any of them rules out direct access
    }
    fd_tables::emit_fd_slot_address(emitter, FdTable::EofFlags, "x0", "x9", "x10");
    emitter.instruction("ldrb w0, [x9]");                                       // end-of-file flag is state bit 0
    emitter.instruction("cbz x11, __elephc_eval_host_stream_done");             // plain bytes: no other bit to report
    emitter.instruction(&format!("orr x0, x0, #{TRANSFORMED}"));                // tell Magician to leave the descriptor alone
    emitter.instruction("b __elephc_eval_host_stream_done");                    // return the state bits

    // -- forget the descriptor before its number can be reused --
    emitter.label("__elephc_eval_host_stream_retire");
    emitter.instruction("bl __rt_ra_release");                                  // free any read-ahead block, x0 = descriptor kept
    for table in BYTE_STATE {
        fd_tables::emit_fd_slot_address(emitter, table, "x0", "x9", "x10");
        emitter.instruction("strb wzr, [x9]");                                  // the next stream on this number starts clean
    }
    fd_tables::emit_fd_slot_address(emitter, FdTable::ChunkSize, "x0", "x9", "x10");
    emitter.instruction("str xzr, [x9]");                                       // and with the default chunk size
    emitter.label("__elephc_eval_host_stream_zero");
    emitter.instruction("mov x0, #0");                                          // this action has no state to report
    emitter.label("__elephc_eval_host_stream_done");
    emitter.instruction("ldp x29, x30, [sp], #16");                             // restore the frame record
    emitter.instruction("ret");                                                 // return the state to Magician
}

/// Emits the x86_64 body: rdi = descriptor, rsi = action, result in rax.
fn emit_x86_64(emitter: &mut Emitter) {
    emitter.instruction("push rbp");                                            // align the stack for the runtime helpers
    emitter.instruction("mov rbp, rsp");                                        // establish the frame pointer
    for (action, label) in [
        (SET_EOF, "__elephc_eval_host_stream_set"),
        (QUERY, "__elephc_eval_host_stream_query"),
        (RETIRE, "__elephc_eval_host_stream_retire"),
    ] {
        emitter.instruction(&format!("cmp rsi, {action}"));                     // which action does Magician request?
        emitter.instruction(&format!("je {label}"));                            // enter its body
    }

    // -- clear the end-of-file flag after a write or a seek --
    fd_tables::emit_fd_slot_address(emitter, FdTable::EofFlags, "rdi", "r9", "r10");
    emitter.instruction("mov BYTE PTR [r9], 0");                                // the stream may be read again
    emitter.instruction("jmp __elephc_eval_host_stream_zero");                  // nothing to report

    // -- set the end-of-file flag after a read found no more bytes --
    emitter.label("__elephc_eval_host_stream_set");
    fd_tables::emit_fd_slot_grow_address(emitter, FdTable::EofFlags, "rdi", "r9");
    emitter.instruction("mov BYTE PTR [r9], 1");                                // compiled feof() answers true as well
    emitter.instruction("jmp __elephc_eval_host_stream_zero");                  // nothing to report

    // -- gather the state bits --
    emitter.label("__elephc_eval_host_stream_query");
    emitter.instruction("xor r11d, r11d");                                      // transformation evidence found so far
    for table in [FdTable::ReadFilters, FdTable::WriteFilters] {
        fd_tables::emit_fd_slot_address(emitter, table, "rdi", "r9", "r10");
        emitter.instruction("movzx r9d, BYTE PTR [r9]");                        // attached filter identifier, 0 for none
        emitter.instruction("or r11, r9");                                      // a filter transforms the bytes
    }
    for table in [FdTable::TlsSessions, FdTable::DirHandles, FdTable::GlobHandles, FdTable::ReadAhead] {
        fd_tables::emit_fd_slot_address(emitter, table, "rdi", "r9", "r10");
        emitter.instruction("or r11, QWORD PTR [r9]");                          // a session, directory or read-ahead pointer rules out direct access
    }
    fd_tables::emit_fd_slot_address(emitter, FdTable::EofFlags, "rdi", "r9", "r10");
    emitter.instruction("movzx eax, BYTE PTR [r9]");                            // end-of-file flag is state bit 0
    emitter.instruction("test r11, r11");                                       // did anything rule out direct access?
    emitter.instruction("jz __elephc_eval_host_stream_done");                   // plain bytes: no other bit to report
    emitter.instruction(&format!("or rax, {TRANSFORMED}"));                     // tell Magician to leave the descriptor alone
    emitter.instruction("jmp __elephc_eval_host_stream_done");                  // return the state bits

    // -- forget the descriptor before its number can be reused --
    emitter.label("__elephc_eval_host_stream_retire");
    emitter.instruction("call __rt_ra_release");                                // free any read-ahead block, rax = descriptor kept
    emitter.instruction("mov rdi, rax");                                        // the libc call may have clobbered the argument register
    for table in BYTE_STATE {
        fd_tables::emit_fd_slot_address(emitter, table, "rdi", "r9", "r10");
        emitter.instruction("mov BYTE PTR [r9], 0");                            // the next stream on this number starts clean
    }
    fd_tables::emit_fd_slot_address(emitter, FdTable::ChunkSize, "rdi", "r9", "r10");
    emitter.instruction("mov QWORD PTR [r9], 0");                               // and with the default chunk size
    emitter.label("__elephc_eval_host_stream_zero");
    emitter.instruction("xor eax, eax");                                        // this action has no state to report
    emitter.label("__elephc_eval_host_stream_done");
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the state to Magician
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every target exposes the entry under its C name and answers each action.
    #[test]
    fn every_target_emits_each_action() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit(&mut emitter);
            let asm = emitter.output();
            let symbol = target.extern_symbol("__elephc_eval_host_stream");
            assert!(asm.contains(&format!("{symbol}:")), "{name}: {asm}");
            for label in ["set", "query", "retire", "zero", "done"] {
                assert!(asm.contains(&format!("__elephc_eval_host_stream_{label}:")), "{name}: {label}");
            }
            assert!(asm.contains("__rt_ra_release"), "{name}");
        }
    }
}
