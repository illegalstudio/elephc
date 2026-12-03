//! Purpose:
//! Emits the CSV runtime family: `__rt_fgetcsv` plus the shared `__rt_csv_controls`
//! validator and `__rt_csv_parse` record parser that `str_getcsv()` also uses.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::io`.
//!
//! Key details:
//! - `__rt_fgetcsv` checks php-src's `$length` range, reads one line through the bounded
//!   `__rt_fgets_max` entry (`0` = unbounded, else at most `$length` bytes), and hands it to
//!   `__rt_csv_parse` in stream mode so an open enclosure can pull continuation lines.
//! - A read of zero bytes is EOF: the helper returns a null array pointer, which the lowering
//!   boxes as PHP `false`.

use crate::codegen_support::abi;
use crate::codegen_support::{emit::Emitter, platform::Arch};

use super::csv_controls::{csv_message_len, emit_csv_controls};
use super::csv_parse::emit_csv_parse;

/// Emits `__rt_fgetcsv`, `__rt_csv_controls`, `__rt_csv_throw_value_error`, and `__rt_csv_parse`.
///
/// `__rt_fgetcsv` input: `x0`/`rdi` = fd, `x1`/`rsi` = `$length` (`0` = unbounded),
/// `x2`/`rdx` = packed controls. Output: `x0`/`rax` = array pointer, or `0` at EOF.
/// A negative `$length` or `PHP_INT_MAX` throws php-src's `ValueError`.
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
    emitter.instruction("cmp x1, #0");                                          // a negative length is out of range
    emitter.instruction("b.lt __rt_fgetcsv_bad_length");                        // raise the length ValueError
    emitter.instruction("mov x9, #0x7fffffffffffffff");                         // PHP_INT_MAX leaves no room for the NUL
    emitter.instruction("cmp x1, x9");                                          // is the length PHP_INT_MAX?
    emitter.instruction("b.eq __rt_fgetcsv_bad_length");                        // raise the length ValueError
    emitter.instruction("sub sp, sp, #32");                                     // reserve fd/controls spills and frame linkage
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // establish the fgetcsv frame
    emitter.instruction("stp x0, x2, [sp, #0]");                                // keep fd and controls across the read
    emitter.instruction("bl __rt_fgets_max");                                   // read at most $length bytes: x1 = ptr, x2 = len
    emitter.instruction("cbz x2, __rt_fgetcsv_eof");                            // nothing read at all is EOF
    emitter.instruction("mov x0, x1");                                          // record pointer
    emitter.instruction("mov x1, x2");                                          // record length
    emitter.instruction("ldp x2, x3, [sp, #0]");                                // stream fd and packed controls
    emitter.instruction("bl __rt_csv_parse");                                   // parse the record, pulling continuation lines
    emitter.instruction("b __rt_fgetcsv_ret");                                  // return the parsed row
    emitter.label("__rt_fgetcsv_eof");
    emitter.instruction("mov x0, #0");                                          // a null row is what the caller boxes as false
    emitter.label("__rt_fgetcsv_ret");
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the fgetcsv frame
    emitter.instruction("ret");                                                 // return the row or null
    emitter.label("__rt_fgetcsv_bad_length");
    abi::emit_symbol_address(emitter, "x0", "_csv_value_error_length");
    emitter.instruction(&format!("mov x1, #{}", csv_message_len("_csv_value_error_length"))); // message length
    emitter.instruction("b __rt_csv_throw_value_error");                        // raise the length ValueError
}

/// x86_64 variant of `__rt_fgetcsv` (rdi = fd, rsi = `$length`, rdx = packed controls).
fn emit_fgetcsv_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: fgetcsv ---");
    emitter.label_global("__rt_fgetcsv");
    emitter.instruction("test rsi, rsi");                                       // a negative length is out of range
    emitter.instruction("js __rt_fgetcsv_bad_length_x86");                      // raise the length ValueError
    emitter.instruction("mov rax, 0x7fffffffffffffff");                         // PHP_INT_MAX leaves no room for the NUL
    emitter.instruction("cmp rsi, rax");                                        // is the length PHP_INT_MAX?
    emitter.instruction("je __rt_fgetcsv_bad_length_x86");                      // raise the length ValueError
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the fgetcsv frame
    emitter.instruction("sub rsp, 16");                                         // reserve aligned fd/controls spills
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // keep the stream fd
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // keep the packed controls
    emitter.instruction("call __rt_fgets_max");                                 // read at most $length bytes: rax = ptr, rdx = len
    emitter.instruction("test rdx, rdx");                                       // was anything read?
    emitter.instruction("jz __rt_fgetcsv_eof_x86");                             // nothing read at all is EOF
    emitter.instruction("mov rdi, rax");                                        // record pointer
    emitter.instruction("mov rsi, rdx");                                        // record length
    emitter.instruction("mov rdx, QWORD PTR [rbp - 8]");                        // stream fd
    emitter.instruction("mov rcx, QWORD PTR [rbp - 16]");                       // packed controls
    emitter.instruction("call __rt_csv_parse");                                 // parse the record, pulling continuation lines
    emitter.instruction("jmp __rt_fgetcsv_ret_x86");                            // return the parsed row
    emitter.label("__rt_fgetcsv_eof_x86");
    emitter.instruction("xor eax, eax");                                        // a null row is what the caller boxes as false
    emitter.label("__rt_fgetcsv_ret_x86");
    emitter.instruction("mov rsp, rbp");                                        // release the fgetcsv frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the row or null
    emitter.label("__rt_fgetcsv_bad_length_x86");
    abi::emit_symbol_address(emitter, "rax", "_csv_value_error_length");
    emitter.instruction(&format!("mov edx, {}", csv_message_len("_csv_value_error_length"))); // message length
    emitter.instruction("jmp __rt_csv_throw_value_error");                      // raise the length ValueError
}
