//! Purpose:
//! Emits the CSV runtime family: `__rt_fgetcsv` plus the shared `__rt_csv_controls`
//! validator and `__rt_csv_parse` record parser that `str_getcsv()` also uses.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::io`.
//!
//! Key details:
//! - `__rt_fgetcsv` reads one line through the bounded `__rt_fgets_max` entry (`0` =
//!   unbounded, else at most `$length` bytes) and hands it to `__rt_csv_parse` in stream mode
//!   so an open enclosure can pull continuation lines. php-src's `$length` range check runs
//!   in the call-site lowering, which owns the `ValueError`'s source location.
//! - A line longer than the 64 KiB concat scratch is owned heap storage; it is released
//!   through `__rt_heap_free_safe` after parsing (a scratch-backed line is skipped).
//! - A read of zero bytes is EOF: the helper returns a null array pointer, which the lowering
//!   boxes as PHP `false`.

use crate::codegen_support::{emit::Emitter, platform::Arch};

use super::csv_controls::emit_csv_controls;
use super::csv_parse::emit_csv_parse;

/// Emits `__rt_fgetcsv`, `__rt_csv_controls`, and `__rt_csv_parse`.
///
/// `__rt_fgetcsv` input: `x0`/`rdi` = fd, `x1`/`rsi` = `$length` (`0` = unbounded),
/// `x2`/`rdx` = packed controls. Output: `x0`/`rax` = array pointer, or `0` at EOF.
/// The caller has already rejected a negative `$length` and `PHP_INT_MAX`.
pub fn emit_fgetcsv(emitter: &mut Emitter) {
    emit_csv_controls(emitter);
    emit_csv_parse(emitter);
    if emitter.target.arch == Arch::X86_64 {
        emit_fgetcsv_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: fgetcsv ---");
    emitter.label_global("__rt_fgetcsv");
    emitter.instruction("sub sp, sp, #48");                                     // reserve fd/controls/line spills and frame linkage
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the fgetcsv frame
    emitter.instruction("stp x0, x2, [sp, #0]");                                // keep fd and controls across the read
    emitter.instruction("bl __rt_fgets_max");                                   // read at most $length bytes: x1 = ptr, x2 = len
    emitter.instruction("cbz x2, __rt_fgetcsv_eof");                            // nothing read at all is EOF
    emitter.instruction("str x1, [sp, #16]");                                   // keep the record line for its release
    emitter.instruction("mov x0, x1");                                          // record pointer
    emitter.instruction("mov x1, x2");                                          // record length
    emitter.instruction("ldp x2, x3, [sp, #0]");                                // stream fd and packed controls
    emitter.instruction("bl __rt_csv_parse");                                   // parse the record, pulling continuation lines
    emitter.instruction("str x0, [sp, #24]");                                   // keep the parsed row across the release
    emitter.instruction("ldr x0, [sp, #16]");                                   // the consumed record line
    emitter.instruction("bl __rt_heap_free_safe");                              // release it when it is owned heap storage
    emitter.instruction("ldr x0, [sp, #24]");                                   // return the parsed row
    emitter.instruction("b __rt_fgetcsv_ret");                                  // return the parsed row
    emitter.label("__rt_fgetcsv_eof");
    emitter.instruction("mov x0, #0");                                          // a null row is what the caller boxes as false
    emitter.label("__rt_fgetcsv_ret");
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the fgetcsv frame
    emitter.instruction("ret");                                                 // return the row or null
}

/// x86_64 variant of `__rt_fgetcsv` (rdi = fd, rsi = `$length`, rdx = packed controls).
fn emit_fgetcsv_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: fgetcsv ---");
    emitter.label_global("__rt_fgetcsv");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the fgetcsv frame
    emitter.instruction("sub rsp, 32");                                         // reserve aligned fd/controls/line spills
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // keep the stream fd
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // keep the packed controls
    emitter.instruction("call __rt_fgets_max");                                 // read at most $length bytes: rax = ptr, rdx = len
    emitter.instruction("test rdx, rdx");                                       // was anything read?
    emitter.instruction("jz __rt_fgetcsv_eof_x86");                             // nothing read at all is EOF
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // keep the record line for its release
    emitter.instruction("mov rdi, rax");                                        // record pointer
    emitter.instruction("mov rsi, rdx");                                        // record length
    emitter.instruction("mov rdx, QWORD PTR [rbp - 8]");                        // stream fd
    emitter.instruction("mov rcx, QWORD PTR [rbp - 16]");                       // packed controls
    emitter.instruction("call __rt_csv_parse");                                 // parse the record, pulling continuation lines
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // keep the parsed row across the release
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // the consumed record line
    emitter.instruction("call __rt_heap_free_safe");                            // release it when it is owned heap storage
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // return the parsed row
    emitter.instruction("jmp __rt_fgetcsv_ret_x86");                            // return the parsed row
    emitter.label("__rt_fgetcsv_eof_x86");
    emitter.instruction("xor eax, eax");                                        // a null row is what the caller boxes as false
    emitter.label("__rt_fgetcsv_ret_x86");
    emitter.instruction("mov rsp, rbp");                                        // release the fgetcsv frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the row or null
}
