//! Purpose:
//! Emits the `__rt_fopen`, `__rt_cstr` runtime helper assembly for fopen.
//! Keeps PHP filesystem/resource behavior, libc calls, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::io`.
//!
//! Key details:
//! - I/O helpers bridge PHP strings, resources, descriptors, and libc calls while returning runtime arrays or pointer/length strings.

use super::MIN_WRAPPER_SCHEME_LEN;
use crate::codegen_support::runtime::data::USER_WRAPPER_VTABLE_BOXED_MASK_OFFSET;
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};
use crate::codegen_support::fd_tables::{self, FdTable};

/// fopen: open a file and return its file descriptor.
/// Input:  x1/x2=filename string, x3/x4=mode string
/// Output: x0=file descriptor (or negative on error)
pub fn emit_fopen(emitter: &mut Emitter, user_stream_wrapper: bool) {
    emit_fopen_body(emitter, user_stream_wrapper);
    emit_open_failed_routines(emitter);
}

/// The `(errno, label, reason symbol, reason length)` table of `__rt_errno_open_failed`; the
/// numbers are the same on Linux and macOS, the texts are strerror's.
const OPEN_ERRNO_REASONS: [(i64, &str, &str, usize); 6] = [
    (1, "eperm", "_diag_wo_r_eperm", 24),
    (2, "noent", "_diag_wo_r_noent", 26),
    (13, "perm", "_diag_wo_r_perm", 18),
    (17, "exist", "_diag_wo_r_exist", 12),
    (20, "notdir", "_diag_wo_r_notdir", 16),
    (21, "isdir", "_diag_wo_r_isdir", 15),
];

/// Emits the shared "Failed to open stream" formatter of every opener (`fopen()`,
/// `file_get_contents()`, `file()`), selected by `_wrapper_open_fn` (0 fopen, 1
/// file_get_contents, 2 file):
/// - `__rt_open_failed`: path and reason string in, `Warning: <fn>(<path>): Failed to open stream: <reason>`.
///   AArch64: x1/x2 path, x3/x4 reason (text ends in a newline). x86_64: rdi/rsi path, rdx/rcx reason.
/// - `__rt_wrapper_open_failed`: a stream wrapper's failure; php says "No such file or directory" for a
///   user class and "operation failed" for its own internal wrappers (elephc's `__Elephc*` classes).
///   Input: path as above, class name in x3/x4 (rdx/rcx).
/// - `__rt_errno_open_failed`: a libc/syscall failure, php's strerror text. Input: x0 (r8) errno,
///   x1 (rdi) NUL-terminated path.
fn emit_open_failed_routines(emitter: &mut Emitter) {
    let arm = emitter.target.arch == Arch::AArch64;
    let internal_prefix = i64::from_le_bytes(*b"__Elephc");
    emitter.blank();
    emitter.comment("--- runtime: open_failed ---");
    emitter.label_global("__rt_open_failed");
    let frag = if arm { "bl __rt_diag_warning_fragment" } else { "call __rt_diag_warning_fragment" };
    let done = if arm { "bl __rt_diag_warning" } else { "call __rt_diag_warning" };
    if arm {
        abi::emit_load_symbol_to_reg(emitter, "x9", "_wrapper_open_fn", 0);
        emitter.instruction("cmp x9, #5");                                      // is the opener quiet (a nested php://filter resource)?
        emitter.instruction("b.ne __rt_open_failed_loud");                      // no: report the failure
        emitter.instruction("ret");                                             // yes: the outer stream reports once, like php
        emitter.label("__rt_open_failed_loud");
        emitter.instruction("sub sp, sp, #64");                                 // reserve the spilled path/reason/class and the return address
        emitter.instruction("str x30, [sp, #48]");                              // save the return address across the warning calls
        emitter.instruction("stp x5, x6, [sp, #32]");                           // spill the wrapper class (used when the reason pointer is null)
        emitter.instruction("stp x1, x2, [sp, #0]");                            // spill the failing path
        emitter.instruction("stp x3, x4, [sp, #16]");                           // spill the reason text
        emitter.instruction("bl __rt_open_fn_prefix");                          // x1/x2 = "Warning: <fn>(" for the current opener
        emitter.instruction(frag);                                              // "Warning: <fn>("
        emitter.instruction("ldp x1, x2, [sp, #0]");                            // reload the failing path
        emitter.instruction(frag);                                              // the path
        abi::emit_symbol_address(emitter, "x1", "_diag_wo_mid");
        emitter.instruction("mov x2, #26");                                     // strlen("): Failed to open stream: ")
        emitter.instruction(frag);                                              // "): Failed to open stream: "
        emitter.instruction("ldp x1, x2, [sp, #16]");                           // reload the reason text
        emitter.instruction("cbnz x1, __rt_open_failed_plain");                 // a fixed reason: dispatch it as is
        abi::emit_symbol_address(emitter, "x1", "_diag_wo_q");
        emitter.instruction("mov x2, #1");                                      // strlen("\"")
        emitter.instruction(frag);                                              // opening quote
        emitter.instruction("ldp x1, x2, [sp, #32]");                           // reload the wrapper class name
        emitter.instruction(frag);                                              // the class name
        emitter.instruction("ldr x2, [sp, #24]");                               // the reason length doubles as the flavor: 1 = stream_open is missing
        emitter.instruction("cmp x2, #1");                                      // a class without stream_open?
        emitter.instruction("b.ne __rt_open_failed_callfail");                  // no: stream_open ran and returned false
        abi::emit_symbol_address(emitter, "x1", "_diag_wo_notimpl");
        emitter.instruction("mov x2, #34");                                     // strlen("::stream_open\" is not implemented\n")
        emitter.instruction("b __rt_open_failed_plain");                        // dispatch it
        emitter.label("__rt_open_failed_callfail");
        abi::emit_symbol_address(emitter, "x1", "_diag_wo_callfail");
        emitter.instruction("mov x2, #27");                                     // strlen("::stream_open\" call failed\n")
        emitter.label("__rt_open_failed_plain");
        emitter.instruction(done);                                              // finish and dispatch the warning
        emitter.instruction("ldr x30, [sp, #48]");                              // restore the return address
        emitter.instruction("add sp, sp, #64");                                 // release the spill area
        emitter.instruction("ret");                                             // back to the opener

        // -- the opener's name as a warning prefix: one table for every open-failure warning --
        emitter.blank();
        emitter.label_global("__rt_open_fn_prefix");
        abi::emit_load_symbol_to_reg(emitter, "x9", "_wrapper_open_fn", 0);
        abi::emit_symbol_address(emitter, "x1", "_diag_wo_fopen");
        emitter.instruction("mov x2, #15");                                     // strlen("Warning: fopen(")
        emitter.instruction("cmp x9, #1");                                      // opened by file_get_contents()?
        emitter.instruction("b.ne __rt_open_failed_not_fgc");                   // no: keep the fopen() or file() wording
        abi::emit_symbol_address(emitter, "x1", "_diag_fgc_wrapper_prefix");
        emitter.instruction("mov x2, #27");                                     // strlen("Warning: file_get_contents(")
        emitter.label("__rt_open_failed_not_fgc");
        emitter.instruction("cmp x9, #2");                                      // opened by file()?
        emitter.instruction("b.ne __rt_open_failed_not_file");                  // no: try the remaining names
        abi::emit_symbol_address(emitter, "x1", "_diag_wo_file");
        emitter.instruction("mov x2, #14");                                     // strlen("Warning: file(")
        emitter.label("__rt_open_failed_not_file");
        emitter.instruction("cmp x9, #3");                                      // opened by readfile()?
        emitter.instruction("b.ne __rt_open_failed_not_readfile");              // no
        abi::emit_symbol_address(emitter, "x1", "_diag_wo_readfile");
        emitter.instruction("mov x2, #18");                                     // strlen("Warning: readfile(")
        emitter.label("__rt_open_failed_not_readfile");
        emitter.instruction("cmp x9, #4");                                      // opened by copy()?
        emitter.instruction("b.ne __rt_open_failed_name");                      // no: the name is chosen
        abi::emit_symbol_address(emitter, "x1", "_diag_wo_copy");
        emitter.instruction("mov x2, #14");                                     // strlen("Warning: copy(")
        emitter.label("__rt_open_failed_name");
        emitter.instruction("ret");                                             // x1/x2 = the prefix

        // -- php's "Unable to find the wrapper" warning for an unregistered scheme://, then the plain-file fallback --
        // Input: x1 = NUL-terminated path. Preserves nothing but sp/x29; the caller spills what it needs.
        emitter.blank();
        emitter.label_global("__rt_unknown_wrapper_warn");
        emitter.instruction("sub sp, sp, #48");                                 // frame: path, scheme length, return address
        emitter.instruction("str x30, [sp, #32]");                              // save the return address across the fragment calls
        emitter.instruction("str x1, [sp, #0]");                                // keep the path
        emitter.instruction("mov x2, #0");                                      // scheme length counter
        emitter.label("__rt_uw_scan");
        emitter.instruction("ldrb w9, [x1, x2]");                               // next path byte
        emitter.instruction("cmp w9, #58");                                     // ':' ends the scheme
        emitter.instruction("b.eq __rt_uw_colon");                              // check what follows
        emitter.instruction("cmp w9, #43");                                     // '+'
        emitter.instruction("b.eq __rt_uw_next");                               // scheme character
        emitter.instruction("cmp w9, #45");                                     // '-'
        emitter.instruction("b.eq __rt_uw_next");                               // scheme character
        emitter.instruction("cmp w9, #46");                                     // '.'
        emitter.instruction("b.eq __rt_uw_next");                               // scheme character
        emitter.instruction("sub w10, w9, #48");                                // '0'..'9'
        emitter.instruction("cmp w10, #9");                                     // digit?
        emitter.instruction("b.ls __rt_uw_next");                               // scheme character
        emitter.instruction("orr w10, w9, #0x20");                              // fold case
        emitter.instruction("sub w10, w10, #97");                               // 'a'..'z'
        emitter.instruction("cmp w10, #25");                                    // letter?
        emitter.instruction("b.hi __rt_uw_return");                             // not a scheme character (or NUL): a plain path
        emitter.label("__rt_uw_next");
        emitter.instruction("add x2, x2, #1");                                  // count it
        emitter.instruction("b __rt_uw_scan");                                  // next byte
        emitter.label("__rt_uw_colon");
        emitter.instruction("cmp x2, #2");                                      // php wants more than one scheme character
        emitter.instruction("b.lo __rt_uw_return");                             // too short: a drive-style path
        emitter.instruction("add x10, x1, x2");                                 // address of ':'
        emitter.instruction("ldrb w9, [x10, #1]");                              // first byte after ':'
        emitter.instruction("cmp w9, #47");                                     // '/'
        emitter.instruction("b.ne __rt_uw_return");                             // no "//": not a wrapper URL
        emitter.instruction("ldrb w9, [x10, #2]");                              // second byte after ':'
        emitter.instruction("cmp w9, #47");                                     // '/'
        emitter.instruction("b.ne __rt_uw_return");                             // no "//": not a wrapper URL
        emitter.instruction("str x2, [sp, #8]");                                // keep the scheme length
        abi::emit_symbol_address(emitter, "x11", "_known_wrapper_schemes");
        emitter.label("__rt_uw_entry");
        emitter.instruction("ldrb w9, [x11]");                                  // first byte of the next known scheme
        emitter.instruction("cbz w9, __rt_uw_unknown");                         // end of the table: nothing matched
        emitter.instruction("mov x12, #0");                                     // compared bytes
        emitter.label("__rt_uw_cmp");
        emitter.instruction("ldrb w13, [x11, x12]");                            // known scheme byte
        emitter.instruction("cbz w13, __rt_uw_cmp_end");                        // the known scheme ended
        emitter.instruction("cmp x12, x2");                                     // the path scheme is shorter?
        emitter.instruction("b.hs __rt_uw_skip");                               // yes: no match
        emitter.instruction("ldrb w14, [x1, x12]");                             // path scheme byte
        emitter.instruction("orr w14, w14, #0x20");                             // fold case (letters; digits and .+- never match a letter entry differently)
        emitter.instruction("cmp w13, w14");                                    // equal?
        emitter.instruction("b.ne __rt_uw_skip");                               // no: next known scheme
        emitter.instruction("add x12, x12, #1");                                // next byte
        emitter.instruction("b __rt_uw_cmp");                                   // keep comparing
        emitter.label("__rt_uw_cmp_end");
        emitter.instruction("cmp x12, x2");                                     // same length?
        emitter.instruction("b.eq __rt_uw_return");                             // a known scheme: nothing to warn about
        emitter.label("__rt_uw_skip");
        emitter.instruction("ldrb w13, [x11], #1");                             // advance past this entry's bytes
        emitter.instruction("cbnz w13, __rt_uw_skip");                          // up to and including its NUL
        emitter.instruction("b __rt_uw_entry");                                 // next known scheme
        emitter.label("__rt_uw_unknown");
        emitter.instruction("bl __rt_open_fn_prefix");                          // x1/x2 = "Warning: <fn>("
        emitter.instruction(frag);                                              // "Warning: <fn>("
        abi::emit_symbol_address(emitter, "x1", "_diag_uw_mid");
        emitter.instruction(&format!("mov x2, #{}", elephc_builtin_contract::stream_wrapper_names::UNKNOWN_WRAPPER_WARNING_MID.len())); // strlen of the middle text
        emitter.instruction(frag);                                              // "): Unable to find the wrapper \""
        emitter.instruction("ldp x1, x2, [sp, #0]");                            // path pointer, scheme length: x2 reloaded below
        emitter.instruction("ldr x2, [sp, #8]");                                // the scheme length
        emitter.instruction(frag);                                              // the scheme
        abi::emit_symbol_address(emitter, "x1", "_diag_uw_end");
        emitter.instruction(&format!("mov x2, #{}", elephc_builtin_contract::stream_wrapper_names::UNKNOWN_WRAPPER_WARNING_END.len())); // strlen of the closing text
        emitter.instruction(done);                                              // finish and dispatch the warning
        emitter.label("__rt_uw_return");
        emitter.instruction("ldr x30, [sp, #32]");                              // restore the return address
        emitter.instruction("add sp, sp, #48");                                 // release the frame
        emitter.instruction("ret");                                             // back to the formatter

        emitter.blank();
        emitter.label_global("__rt_wrapper_open_failed");
        emitter.instruction("cmp x4, #8");                                      // long enough to carry the internal prefix?
        emitter.instruction("b.lo __rt_wrapper_open_failed_user");              // too short: a user class
        emitter.instruction("ldr x9, [x3]");                                    // the class name's first eight bytes
        abi::emit_load_int_immediate(emitter, "x10", internal_prefix);
        emitter.instruction("cmp x9, x10");                                     // "__Elephc..." names an internal wrapper
        emitter.instruction("b.ne __rt_wrapper_open_failed_user");              // a user class
        abi::emit_symbol_address(emitter, "x3", "_diag_wo_r_op");
        emitter.instruction("mov x4, #17");                                     // strlen("operation failed\n")
        emitter.instruction("b __rt_open_failed");                              // report through the shared formatter
        emitter.label("__rt_wrapper_open_failed_user");
        emitter.instruction("mov x5, x3");                                      // hand the class name over as the formatted reason's input
        emitter.instruction("mov x6, x4");                                      // class name length
        emitter.instruction("mov x3, #0");                                      // a null reason pointer asks for `"<Class>::stream_open" call failed`
        emitter.instruction("mov x4, #0");                                      // no fixed reason length
        emitter.instruction("b __rt_open_failed");                              // report through the shared formatter
        emitter.label_global("__rt_wrapper_open_not_implemented");
        emitter.instruction("mov x5, x3");                                      // the class name, as for a refusing stream_open
        emitter.instruction("mov x6, x4");                                      // class name length
        emitter.instruction("mov x3, #0");                                      // null reason pointer: a formatted reason
        emitter.instruction("mov x4, #1");                                      // length 1 selects `"<Class>::stream_open" is not implemented`
        emitter.instruction("b __rt_open_failed");                              // report through the shared formatter

        emitter.blank();
        emitter.label_global("__rt_errno_open_failed");
        emitter.instruction("mov x2, #0");                                      // path length counter
        emitter.label("__rt_errno_open_failed_len");
        emitter.instruction("ldrb w9, [x1, x2]");                               // next path byte
        emitter.instruction("cbz w9, __rt_errno_open_failed_pick");             // NUL ends the path
        emitter.instruction("add x2, x2, #1");                                  // count it
        emitter.instruction("b __rt_errno_open_failed_len");                    // keep scanning
        emitter.label("__rt_errno_open_failed_pick");
        // A php:// URL the program could not serve fails in php's own wrapper: "operation failed".
        for (index, byte) in b"php://".iter().enumerate() {
            emitter.instruction(&format!("ldrb w9, [x1, #{}]", index));         // next byte of the path
            emitter.instruction(&format!("cmp w9, #{}", byte));                 // does it spell php:// so far?
            emitter.instruction("b.ne __rt_errno_open_failed_notphp");          // no: a plain filesystem failure
        }
        emitter.instruction("b __rt_errno_open_failed_opfail");                 // a php:// URL
        emitter.label("__rt_errno_open_failed_notphp");
        emitter.instruction("sub sp, sp, #48");                                 // keep the errno, path and return address across the warning
        emitter.instruction("stp x0, x1, [sp, #0]");                            // errno and path
        emitter.instruction("str x2, [sp, #16]");                               // path length
        emitter.instruction("str x30, [sp, #24]");                              // return address
        emitter.instruction("bl __rt_unknown_wrapper_warn");                    // an unregistered scheme:// warns before the plain-file fallback fails
        emitter.instruction("ldr x30, [sp, #24]");                              // restore the return address
        emitter.instruction("ldr x2, [sp, #16]");                               // restore the path length
        emitter.instruction("ldp x0, x1, [sp, #0]");                            // restore errno and path
        emitter.instruction("add sp, sp, #48");                                 // release the frame
        for (code, label, _, _) in OPEN_ERRNO_REASONS {
            emitter.instruction(&format!("cmp x0, #{}", code));                 // is it this errno?
            emitter.instruction(&format!("b.eq __rt_errno_open_failed_{}", label)); // yes: its strerror text
        }
        emitter.label("__rt_errno_open_failed_opfail");
        abi::emit_symbol_address(emitter, "x3", "_diag_wo_r_op");
        emitter.instruction("mov x4, #17");                                     // strlen("operation failed\n"): any other cause
        emitter.instruction("b __rt_open_failed");                              // report through the shared formatter
        for (_, label, sym, len) in OPEN_ERRNO_REASONS {
            emitter.label(&format!("__rt_errno_open_failed_{}", label));
            abi::emit_symbol_address(emitter, "x3", sym);
            emitter.instruction(&format!("mov x4, #{}", len));                  // reason text length
            emitter.instruction("b __rt_open_failed");                          // report through the shared formatter
        }
    } else {
        abi::emit_load_symbol_to_reg(emitter, "r11", "_wrapper_open_fn", 0);
        emitter.instruction("cmp r11, 5");                                      // is the opener quiet (a nested php://filter resource)?
        emitter.instruction("jne __rt_open_failed_loud");                       // no: report the failure
        emitter.instruction("ret");                                             // yes: the outer stream reports once, like php
        emitter.label("__rt_open_failed_loud");
        emitter.instruction("sub rsp, 72");                                     // spill area, 16-byte aligned with the return address
        emitter.instruction("mov QWORD PTR [rsp + 0], rdi");                    // spill the path pointer
        emitter.instruction("mov QWORD PTR [rsp + 8], rsi");                    // spill the path length
        emitter.instruction("mov QWORD PTR [rsp + 16], rdx");                   // spill the reason pointer
        emitter.instruction("mov QWORD PTR [rsp + 24], rcx");                   // spill the reason length
        emitter.instruction("mov QWORD PTR [rsp + 32], r8");                    // spill the wrapper class pointer (used when the reason pointer is null)
        emitter.instruction("mov QWORD PTR [rsp + 40], r9");                    // spill the wrapper class length
        emitter.instruction("call __rt_open_fn_prefix");                        // rdi/rsi = "Warning: <fn>(" for the current opener
        emitter.instruction(frag);                                              // "Warning: <fn>("
        emitter.instruction("mov rdi, QWORD PTR [rsp + 0]");                    // reload the path pointer
        emitter.instruction("mov rsi, QWORD PTR [rsp + 8]");                    // reload the path length
        emitter.instruction(frag);                                              // the path
        abi::emit_symbol_address(emitter, "rdi", "_diag_wo_mid");
        emitter.instruction("mov esi, 26");                                     // strlen("): Failed to open stream: ")
        emitter.instruction(frag);                                              // "): Failed to open stream: "
        emitter.instruction("mov rdi, QWORD PTR [rsp + 16]");                   // reload the reason pointer
        emitter.instruction("mov rsi, QWORD PTR [rsp + 24]");                   // reload the reason length
        emitter.instruction("test rdi, rdi");                                   // a null reason pointer asks for the call-failed wording
        emitter.instruction("jnz __rt_open_failed_plain");                      // a fixed reason: dispatch it as is
        abi::emit_symbol_address(emitter, "rdi", "_diag_wo_q");
        emitter.instruction("mov esi, 1");                                      // strlen("\"")
        emitter.instruction(frag);                                              // opening quote
        emitter.instruction("mov rdi, QWORD PTR [rsp + 32]");                   // reload the wrapper class name
        emitter.instruction("mov rsi, QWORD PTR [rsp + 40]");                   // class name length
        emitter.instruction(frag);                                              // the class name
        emitter.instruction("cmp QWORD PTR [rsp + 24], 1");                     // the reason length doubles as the flavor: 1 = stream_open is missing
        emitter.instruction("jne __rt_open_failed_callfail");                   // no: stream_open ran and returned false
        abi::emit_symbol_address(emitter, "rdi", "_diag_wo_notimpl");
        emitter.instruction("mov esi, 34");                                     // strlen("::stream_open\" is not implemented\n")
        emitter.instruction("jmp __rt_open_failed_plain");                      // dispatch it
        emitter.label("__rt_open_failed_callfail");
        abi::emit_symbol_address(emitter, "rdi", "_diag_wo_callfail");
        emitter.instruction("mov esi, 27");                                     // strlen("::stream_open\" call failed\n")
        emitter.label("__rt_open_failed_plain");
        emitter.instruction(done);                                              // finish and dispatch the warning
        emitter.instruction("add rsp, 72");                                     // release the spill area
        emitter.instruction("ret");                                             // back to the opener

        // -- the opener's name as a warning prefix: one table for every open-failure warning --
        emitter.blank();
        emitter.label_global("__rt_open_fn_prefix");
        abi::emit_load_symbol_to_reg(emitter, "r9", "_wrapper_open_fn", 0);
        abi::emit_symbol_address(emitter, "rdi", "_diag_wo_fopen");
        emitter.instruction("mov esi, 15");                                     // strlen("Warning: fopen(")
        emitter.instruction("cmp r9, 1");                                       // opened by file_get_contents()?
        emitter.instruction("jne __rt_open_failed_not_fgc");                    // no: keep the fopen() or file() wording
        abi::emit_symbol_address(emitter, "rdi", "_diag_fgc_wrapper_prefix");
        emitter.instruction("mov esi, 27");                                     // strlen("Warning: file_get_contents(")
        emitter.label("__rt_open_failed_not_fgc");
        emitter.instruction("cmp r9, 2");                                       // opened by file()?
        emitter.instruction("jne __rt_open_failed_not_file");                   // no: try the remaining names
        abi::emit_symbol_address(emitter, "rdi", "_diag_wo_file");
        emitter.instruction("mov esi, 14");                                     // strlen("Warning: file(")
        emitter.label("__rt_open_failed_not_file");
        emitter.instruction("cmp r9, 3");                                       // opened by readfile()?
        emitter.instruction("jne __rt_open_failed_not_readfile");               // no
        abi::emit_symbol_address(emitter, "rdi", "_diag_wo_readfile");
        emitter.instruction("mov esi, 18");                                     // strlen("Warning: readfile(")
        emitter.label("__rt_open_failed_not_readfile");
        emitter.instruction("cmp r9, 4");                                       // opened by copy()?
        emitter.instruction("jne __rt_open_failed_name");                       // no: the name is chosen
        abi::emit_symbol_address(emitter, "rdi", "_diag_wo_copy");
        emitter.instruction("mov esi, 14");                                     // strlen("Warning: copy(")
        emitter.label("__rt_open_failed_name");
        emitter.instruction("ret");                                             // rdi/rsi = the prefix

        // -- php's "Unable to find the wrapper" warning for an unregistered scheme://, then the plain-file fallback --
        // Input: rdi = NUL-terminated path. The caller spills what it needs.
        emitter.blank();
        emitter.label_global("__rt_unknown_wrapper_warn");
        emitter.instruction("sub rsp, 24");                                     // frame: path, scheme length (16-byte aligned with the return address)
        emitter.instruction("mov QWORD PTR [rsp + 0], rdi");                    // keep the path
        emitter.instruction("xor esi, esi");                                    // scheme length counter
        emitter.label("__rt_uw_scan");
        emitter.instruction("movzx eax, BYTE PTR [rdi + rsi]");                 // next path byte
        emitter.instruction("cmp eax, 58");                                     // ':' ends the scheme
        emitter.instruction("je __rt_uw_colon");                                // check what follows
        emitter.instruction("cmp eax, 43");                                     // '+'
        emitter.instruction("je __rt_uw_next");                                 // scheme character
        emitter.instruction("cmp eax, 45");                                     // '-'
        emitter.instruction("je __rt_uw_next");                                 // scheme character
        emitter.instruction("cmp eax, 46");                                     // '.'
        emitter.instruction("je __rt_uw_next");                                 // scheme character
        emitter.instruction("lea ecx, [rax - 48]");                             // '0'..'9'
        emitter.instruction("cmp ecx, 9");                                      // digit?
        emitter.instruction("jbe __rt_uw_next");                                // scheme character
        emitter.instruction("mov ecx, eax");                                    // copy for case folding
        emitter.instruction("or ecx, 0x20");                                    // fold case
        emitter.instruction("sub ecx, 97");                                     // 'a'..'z'
        emitter.instruction("cmp ecx, 25");                                     // letter?
        emitter.instruction("ja __rt_uw_return");                               // not a scheme character (or NUL): a plain path
        emitter.label("__rt_uw_next");
        emitter.instruction("add rsi, 1");                                      // count it
        emitter.instruction("jmp __rt_uw_scan");                                // next byte
        emitter.label("__rt_uw_colon");
        emitter.instruction("cmp rsi, 2");                                      // php wants more than one scheme character
        emitter.instruction("jb __rt_uw_return");                               // too short: a drive-style path
        emitter.instruction("cmp BYTE PTR [rdi + rsi + 1], 47");                // '/' after ':'?
        emitter.instruction("jne __rt_uw_return");                              // no "//": not a wrapper URL
        emitter.instruction("cmp BYTE PTR [rdi + rsi + 2], 47");                // second '/'?
        emitter.instruction("jne __rt_uw_return");                              // no "//": not a wrapper URL
        emitter.instruction("mov QWORD PTR [rsp + 8], rsi");                    // keep the scheme length
        abi::emit_symbol_address(emitter, "r11", "_known_wrapper_schemes");
        emitter.label("__rt_uw_entry");
        emitter.instruction("cmp BYTE PTR [r11], 0");                           // end of the table?
        emitter.instruction("je __rt_uw_unknown");                              // nothing matched
        emitter.instruction("xor r8d, r8d");                                    // compared bytes
        emitter.label("__rt_uw_cmp");
        emitter.instruction("movzx eax, BYTE PTR [r11 + r8]");                  // known scheme byte
        emitter.instruction("test eax, eax");                                   // the known scheme ended?
        emitter.instruction("jz __rt_uw_cmp_end");                              // compare lengths
        emitter.instruction("cmp r8, rsi");                                     // the path scheme is shorter?
        emitter.instruction("jae __rt_uw_skip");                                // yes: no match
        emitter.instruction("movzx ecx, BYTE PTR [rdi + r8]");                  // path scheme byte
        emitter.instruction("or ecx, 0x20");                                    // fold case
        emitter.instruction("cmp eax, ecx");                                    // equal?
        emitter.instruction("jne __rt_uw_skip");                                // no: next known scheme
        emitter.instruction("add r8, 1");                                       // next byte
        emitter.instruction("jmp __rt_uw_cmp");                                 // keep comparing
        emitter.label("__rt_uw_cmp_end");
        emitter.instruction("cmp r8, rsi");                                     // same length?
        emitter.instruction("je __rt_uw_return");                               // a known scheme: nothing to warn about
        emitter.label("__rt_uw_skip");
        emitter.instruction("movzx eax, BYTE PTR [r11]");                       // advance past this entry's bytes
        emitter.instruction("add r11, 1");                                      // next byte
        emitter.instruction("test eax, eax");                                   // up to and including its NUL
        emitter.instruction("jnz __rt_uw_skip");                                // keep skipping
        emitter.instruction("jmp __rt_uw_entry");                               // next known scheme
        emitter.label("__rt_uw_unknown");
        emitter.instruction("call __rt_open_fn_prefix");                        // rdi/rsi = "Warning: <fn>("
        emitter.instruction(frag);                                              // "Warning: <fn>("
        abi::emit_symbol_address(emitter, "rdi", "_diag_uw_mid");
        emitter.instruction(&format!("mov esi, {}", elephc_builtin_contract::stream_wrapper_names::UNKNOWN_WRAPPER_WARNING_MID.len())); // strlen of the middle text
        emitter.instruction(frag);                                              // "): Unable to find the wrapper \""
        emitter.instruction("mov rdi, QWORD PTR [rsp + 0]");                    // the scheme starts the path
        emitter.instruction("mov rsi, QWORD PTR [rsp + 8]");                    // the scheme length
        emitter.instruction(frag);                                              // the scheme
        abi::emit_symbol_address(emitter, "rdi", "_diag_uw_end");
        emitter.instruction(&format!("mov esi, {}", elephc_builtin_contract::stream_wrapper_names::UNKNOWN_WRAPPER_WARNING_END.len())); // strlen of the closing text
        emitter.instruction(done);                                              // finish and dispatch the warning
        emitter.label("__rt_uw_return");
        emitter.instruction("add rsp, 24");                                     // release the frame
        emitter.instruction("ret");                                             // back to the formatter

        emitter.blank();
        emitter.label_global("__rt_wrapper_open_failed");
        emitter.instruction("cmp rcx, 8");                                      // long enough to carry the internal prefix?
        emitter.instruction("jb __rt_wrapper_open_failed_user");                // too short: a user class
        emitter.instruction("mov r9, QWORD PTR [rdx]");                         // the class name's first eight bytes
        abi::emit_load_int_immediate(emitter, "r10", internal_prefix);
        emitter.instruction("cmp r9, r10");                                     // "__Elephc..." names an internal wrapper
        emitter.instruction("jne __rt_wrapper_open_failed_user");               // a user class
        abi::emit_symbol_address(emitter, "rdx", "_diag_wo_r_op");
        emitter.instruction("mov ecx, 17");                                     // strlen("operation failed\n")
        emitter.instruction("jmp __rt_open_failed");                            // report through the shared formatter
        emitter.label("__rt_wrapper_open_failed_user");
        emitter.instruction("mov r8, rdx");                                     // hand the class name over as the formatted reason's input
        emitter.instruction("mov r9, rcx");                                     // class name length
        emitter.instruction("xor edx, edx");                                    // a null reason pointer asks for `"<Class>::stream_open" call failed`
        emitter.instruction("xor ecx, ecx");                                    // no fixed reason length
        emitter.instruction("jmp __rt_open_failed");                            // report through the shared formatter
        emitter.label_global("__rt_wrapper_open_not_implemented");
        emitter.instruction("mov r8, rdx");                                     // the class name, as for a refusing stream_open
        emitter.instruction("mov r9, rcx");                                     // class name length
        emitter.instruction("xor edx, edx");                                    // null reason pointer: a formatted reason
        emitter.instruction("mov ecx, 1");                                      // length 1 selects `"<Class>::stream_open" is not implemented`
        emitter.instruction("jmp __rt_open_failed");                            // report through the shared formatter

        emitter.blank();
        emitter.label_global("__rt_errno_open_failed");
        emitter.instruction("xor esi, esi");                                    // path length counter
        emitter.label("__rt_errno_open_failed_len");
        emitter.instruction("cmp BYTE PTR [rdi + rsi], 0");                     // does the path end here?
        emitter.instruction("je __rt_errno_open_failed_pick");                  // NUL ends the path
        emitter.instruction("add rsi, 1");                                      // count the byte
        emitter.instruction("jmp __rt_errno_open_failed_len");                  // keep scanning
        emitter.label("__rt_errno_open_failed_pick");
        // A php:// URL the program could not serve fails in php's own wrapper: "operation failed".
        for (index, byte) in b"php://".iter().enumerate() {
            emitter.instruction(&format!("cmp BYTE PTR [rdi + {}], {}", index, byte)); // does the path spell php:// so far?
            emitter.instruction("jne __rt_errno_open_failed_notphp");           // no: a plain filesystem failure
        }
        emitter.instruction("jmp __rt_errno_open_failed_opfail");               // a php:// URL
        emitter.label("__rt_errno_open_failed_notphp");
        emitter.instruction("push r8");                                         // keep the errno across the warning
        emitter.instruction("push rdi");                                        // keep the path
        emitter.instruction("push rsi");                                        // keep the path length
        emitter.instruction("call __rt_unknown_wrapper_warn");                  // an unregistered scheme:// warns before the plain-file fallback fails
        emitter.instruction("pop rsi");                                         // restore the path length
        emitter.instruction("pop rdi");                                         // restore the path
        emitter.instruction("pop r8");                                          // restore the errno
        for (code, label, _, _) in OPEN_ERRNO_REASONS {
            emitter.instruction(&format!("cmp r8, {}", code));                  // is it this errno?
            emitter.instruction(&format!("je __rt_errno_open_failed_{}", label)); // yes: its strerror text
        }
        emitter.label("__rt_errno_open_failed_opfail");
        abi::emit_symbol_address(emitter, "rdx", "_diag_wo_r_op");
        emitter.instruction("mov ecx, 17");                                     // strlen("operation failed\n"): any other cause
        emitter.instruction("jmp __rt_open_failed");                            // report through the shared formatter
        for (_, label, sym, len) in OPEN_ERRNO_REASONS {
            emitter.label(&format!("__rt_errno_open_failed_{}", label));
            abi::emit_symbol_address(emitter, "rdx", sym);
            emitter.instruction(&format!("mov ecx, {}", len));                  // reason text length
            emitter.instruction("jmp __rt_open_failed");                        // report through the shared formatter
        }
    }
}

/// The fopen() body shared by both targets.
fn emit_fopen_body(emitter: &mut Emitter, user_stream_wrapper: bool) {
    if emitter.target.arch == Arch::X86_64 {
        emit_fopen_linux_x86_64(emitter, user_stream_wrapper);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: fopen ---");
    emitter.label_global("__rt_fopen");

    // -- set up stack frame --
    emitter.instruction("sub sp, sp, #48");                                     // allocate 48 bytes on the stack
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish new frame pointer

    // -- an RFC 2397 "data:" URL is decoded in memory, never opened as a file --
    emitter.instruction("cmp x2, #5");                                          // room for "data:"?
    emitter.instruction("b.lt __rt_fopen_not_data");                            // no
    emitter.instruction("ldr w9, [x1]");                                        // first four path bytes
    emitter.instruction("orr w9, w9, #0x20202020");                             // scheme names compare case-insensitively
    abi::emit_load_int_immediate(emitter, "x10", i64::from_le_bytes(*b"data\0\0\0\0"));
    emitter.instruction("cmp w9, w10");                                         // "data"?
    emitter.instruction("b.ne __rt_fopen_not_data");                            // no
    emitter.instruction("ldrb w9, [x1, #4]");                                   // fifth byte
    emitter.instruction("cmp w9, #58");                                         // ':'?
    emitter.instruction("b.ne __rt_fopen_not_data");                            // no
    emitter.instruction("bl __rt_data_uri_open");                               // x0 = descriptor or -1 (already warned)
    emitter.instruction("cmp x0, #0");                                          // failed?
    emitter.instruction("b.lt __rt_fopen_return");                              // return the failure
    emitter.instruction("b __rt_fopen_opened");                                 // clear the stale EOF state and return the descriptor
    emitter.label("__rt_fopen_not_data");

    // -- a read-mode "http://" URL known only at run time opens through the HTTP wrapper --
    emitter.instruction("cmp x2, #7");                                          // room for "http://"?
    emitter.instruction("b.lt __rt_fopen_not_http");                            // no
    emitter.instruction("ldrb w9, [x3]");                                       // first mode byte
    emitter.instruction("cmp w9, #114");                                        // 'r'? only reads go over the wire
    emitter.instruction("b.ne __rt_fopen_not_http");                            // write modes keep their plain-file handling
    emitter.instruction("ldr w9, [x1]");                                        // first four path bytes
    emitter.instruction("orr w9, w9, #0x20202020");                             // scheme names compare case-insensitively
    abi::emit_load_int_immediate(emitter, "x10", i64::from_le_bytes(*b"http\0\0\0\0"));
    emitter.instruction("cmp w9, w10");                                         // "http"?
    emitter.instruction("b.ne __rt_fopen_not_http");                            // no
    emitter.instruction("ldrb w9, [x1, #4]");                                   // fifth byte
    emitter.instruction("cmp w9, #58");                                         // ':'?
    emitter.instruction("b.ne __rt_fopen_not_http");                            // no
    emitter.instruction("ldrb w9, [x1, #5]");                                   // sixth byte
    emitter.instruction("cmp w9, #47");                                         // '/'?
    emitter.instruction("b.ne __rt_fopen_not_http");                            // no
    emitter.instruction("ldrb w9, [x1, #6]");                                   // seventh byte
    emitter.instruction("cmp w9, #47");                                         // '/'?
    emitter.instruction("b.ne __rt_fopen_not_http");                            // no
    emitter.instruction("bl __rt_http_open_url");                               // x0 = response-body descriptor or -1
    emitter.instruction("cmp x0, #0");                                          // failed?
    emitter.instruction("b.lt __rt_fopen_return");                              // return the failure
    emitter.instruction("b __rt_fopen_opened");                                 // clear the stale EOF state and return the descriptor
    emitter.label("__rt_fopen_not_http");

    // -- recognise user-registered stream wrappers before opening a real file
    //    (Phase 10 dispatch v1: silent-false on match; the wrapper class is
    //    not yet invoked) --
    emitter.instruction(&format!("mov x9, #{}", MIN_WRAPPER_SCHEME_LEN));       // wrapper scheme scan index: a one-letter scheme is never a wrapper
    emitter.label("__rt_fopen_uw_scan");
    emitter.instruction("add x10, x9, #3");                                     // need three bytes for the \"://\" marker
    emitter.instruction("cmp x10, x2");                                         // do enough bytes remain in the path?
    emitter.instruction("b.gt __rt_fopen_uw_done");                             // no scheme separator found in the path
    emitter.instruction("ldrb w11, [x1, x9]");                                  // load the candidate \":\" byte
    emitter.instruction("cmp w11, #58");                                        // is it ':'?
    emitter.instruction("b.ne __rt_fopen_uw_next");                             // not the start of the scheme marker
    emitter.instruction("add x12, x9, #1");                                     // index of the first '/'
    emitter.instruction("ldrb w11, [x1, x12]");                                 // load the candidate first '/' byte
    emitter.instruction("cmp w11, #47");                                        // is it '/'?
    emitter.instruction("b.ne __rt_fopen_uw_next");                             // not the scheme marker
    emitter.instruction("add x12, x9, #2");                                     // index of the second '/'
    emitter.instruction("ldrb w11, [x1, x12]");                                 // load the candidate second '/' byte
    emitter.instruction("cmp w11, #47");                                        // is it '/'?
    emitter.instruction("b.ne __rt_fopen_uw_next");                             // not the scheme marker
    emitter.instruction("b __rt_fopen_uw_check_wrappers");                      // \"://\" found at index x9 — check the registrations
    emitter.label("__rt_fopen_uw_next");
    emitter.instruction("add x9, x9, #1");                                      // advance the scan index
    emitter.instruction("b __rt_fopen_uw_scan");                                // keep scanning for the scheme marker

    emitter.label("__rt_fopen_uw_check_wrappers");
    abi::emit_symbol_address(emitter, "x10", "_user_wrappers");
    emitter.instruction("mov x11, #0");                                         // wrapper slot index
    emitter.label("__rt_fopen_uw_slot");
    emitter.instruction("cmp x11, #64");                                        // checked every wrapper slot (USER_WRAPPER_REGISTRATIONS_CAP)?
    emitter.instruction("b.ge __rt_fopen_uw_done");                             // no registered wrapper matched
    emitter.instruction("add x12, x10, x11, lsl #5");                           // slot base = table + index * 32
    emitter.instruction("ldr x13, [x12]");                                      // stored protocol pointer
    emitter.instruction("cbz x13, __rt_fopen_uw_slot_next");                    // empty slot — skip it
    emitter.instruction("ldr x14, [x12, #8]");                                  // stored protocol length
    emitter.instruction("cmp x14, x9");                                         // does the stored length match the scheme length?
    emitter.instruction("b.ne __rt_fopen_uw_slot_next");                        // length mismatch — try the next slot
    emitter.instruction("mov x15, #0");                                         // byte compare index
    emitter.label("__rt_fopen_uw_bytes");
    emitter.instruction("cmp x15, x9");                                         // compared every protocol byte?
    emitter.instruction("b.ge __rt_fopen_uw_match");                            // full match — dispatch into the user wrapper class
    emitter.instruction("ldrb w16, [x13, x15]");                                // stored protocol byte
    emitter.instruction("ldrb w17, [x1, x15]");                                 // path scheme byte
    emitter.instruction("orr w16, w16, #0x20");                                 // lowercase the stored scheme byte
    emitter.instruction("orr w17, w17, #0x20");                                 // lowercase the path scheme byte
    emitter.instruction("cmp w16, w17");                                        // do the bytes match?
    emitter.instruction("b.ne __rt_fopen_uw_slot_next");                        // protocol byte differs — try the next slot
    emitter.instruction("add x15, x15, #1");                                    // advance the compare index
    emitter.instruction("b __rt_fopen_uw_bytes");                               // continue comparing bytes
    emitter.label("__rt_fopen_uw_slot_next");
    emitter.instruction("add x11, x11, #1");                                    // advance the slot index
    emitter.instruction("b __rt_fopen_uw_slot");                                // continue scanning slots
    emitter.label("__rt_fopen_uw_done");

    // -- save mode string for later parsing --
    emitter.instruction("stp x3, x4, [sp, #16]");                               // save mode ptr and len on stack

    // -- null-terminate the filename via __rt_cstr --
    emitter.instruction("bl __rt_cstr");                                        // convert filename to C string, x0=cstr path
    emitter.instruction("str x0, [sp, #0]");                                    // save null-terminated path pointer

    // -- parse mode string to derive open() flags --
    emitter.instruction("ldp x3, x4, [sp, #16]");                               // reload mode ptr and len
    emitter.instruction("cmp x4, #0");                                          // reject an empty fopen() mode before reading the first byte
    emitter.instruction("b.eq __rt_fopen_fail");                                // empty modes fail like PHP and return false
    emitter.instruction("ldrb w9, [x3]");                                       // load first character of mode string

    // -- check for 'r' mode --
    emitter.instruction("cmp w9, #0x72");                                       // compare with 'r'
    emitter.instruction("b.ne __rt_fopen_check_w");                             // if not 'r', check for 'w'
    emitter.instruction("mov x1, #0");                                          // O_RDONLY = 0
    emitter.instruction("b __rt_fopen_check_plus");                             // proceed to check for '+' modifier

    // -- check for 'w' mode --
    emitter.label("__rt_fopen_check_w");
    emitter.instruction("cmp w9, #0x77");                                       // compare with 'w'
    emitter.instruction("b.ne __rt_fopen_check_a");                             // if not 'w', check for 'a'
    emitter.instruction(&format!("mov x1, #0x{:X}", emitter.platform.o_wronly_creat_trunc())); // O_WRONLY|O_CREAT|O_TRUNC
    emitter.instruction("b __rt_fopen_check_plus");                             // proceed to check for '+' modifier

    // -- check for 'a' mode (append) --
    emitter.label("__rt_fopen_check_a");
    emitter.instruction("cmp w9, #0x61");                                       // compare with 'a'
    emitter.instruction("b.ne __rt_fopen_check_x");                             // if not 'a', check for 'x'
    emitter.instruction(&format!("mov x1, #0x{:X}", emitter.platform.o_wronly_creat_append())); // O_WRONLY|O_CREAT|O_APPEND
    emitter.instruction("b __rt_fopen_check_plus");                             // proceed to check for '+' modifier

    // -- check for 'x' mode (exclusive create) --
    emitter.label("__rt_fopen_check_x");
    emitter.instruction("cmp w9, #0x78");                                       // compare with 'x'
    emitter.instruction("b.ne __rt_fopen_check_c");                             // if not 'x', check for 'c'
    emitter.instruction(&format!("mov x1, #0x{:X}", emitter.platform.o_wronly_creat_excl())); // O_WRONLY|O_CREAT|O_EXCL: fail when the file exists
    emitter.instruction("b __rt_fopen_check_plus");                             // proceed to check for '+' modifier

    // -- check for 'c' mode (create without truncating) --
    emitter.label("__rt_fopen_check_c");
    emitter.instruction("cmp w9, #0x63");                                       // compare with 'c'
    emitter.instruction("b.ne __rt_fopen_fail");                                // reject unsupported fopen() mode letters
    emitter.instruction(&format!("mov x1, #0x{:X}", emitter.platform.o_wronly_creat())); // O_WRONLY|O_CREAT: open or create, never truncate
    // fall through to check_plus

    // -- scan the rest of the mode for '+' (php accepts it anywhere: "r+b", "rb+") --
    emitter.label("__rt_fopen_check_plus");
    emitter.instruction("mov x10, #1");                                         // start scanning after the mode letter
    emitter.label("__rt_fopen_plus_scan");
    emitter.instruction("cmp x10, x4");                                         // scanned every mode byte?
    emitter.instruction("b.ge __rt_fopen_do_open");                             // no '+': keep the base flags
    emitter.instruction("ldrb w11, [x3, x10]");                                 // load the next mode byte
    emitter.instruction("add x10, x10, #1");                                    // advance the scan index
    emitter.instruction("cmp w11, #0x2B");                                      // compare with '+'
    emitter.instruction("b.ne __rt_fopen_plus_scan");                           // not '+': keep scanning
    // -- upgrade to O_RDWR: clear O_RDONLY/O_WRONLY bits, set O_RDWR --
    emitter.instruction("and x1, x1, #0xFFFFFFFFFFFFFFFC");                     // clear lowest 2 bits (O_RDONLY/O_WRONLY)
    emitter.instruction("orr x1, x1, #0x2");                                    // set O_RDWR flag

    // -- perform the open syscall --
    emitter.label("__rt_fopen_do_open");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload null-terminated path
    emitter.instruction("mov x2, #0x1A4");                                      // file mode 0644 (octal)
    emitter.syscall(5);

    // -- check if open failed --
    if emitter.platform.needs_cmp_before_error_branch() {
        emitter.instruction("cmp x0, #0");                                      // Linux: check if return value is negative
    }
    emitter.instruction(&emitter.platform.branch_on_syscall_success("__rt_fopen_opened")); // branch if syscall succeeded
    if emitter.platform.needs_cmp_before_error_branch() {
        emitter.instruction("neg x0, x0");                                      // Linux returns -errno: make it the positive errno
    }
    emitter.instruction("b __rt_fopen_fail_report");                            // report with the syscall's errno
    emitter.label("__rt_fopen_fail");
    emitter.instruction("mov x0, #0");                                          // a bad mode has no errno: php's generic reason
    emitter.label("__rt_fopen_fail_report");
    emitter.instruction("ldr x1, [sp, #0]");                                    // the NUL-terminated path the open was given
    emitter.instruction("bl __rt_errno_open_failed");                           // "fopen(<path>): Failed to open stream: <strerror>" like php
    emitter.label("__rt_fopen_fail_return");
    emitter.instruction("mov x0, #-1");                                         // return -1 to indicate failure
    emitter.instruction("b __rt_fopen_return");                                 // skip eof-flag reset on failed opens

    // -- user-wrapper dispatch: matched scheme, x12 = wrapper slot base --
    //    Stack scratch layout below the fopen frame:
    //      [sp, #0]  path ptr
    //      [sp, #8]  path len
    //      [sp, #16] mode ptr
    //      [sp, #24] mode len
    //      [sp, #32] obj ptr (from __rt_new_by_name)
    //      [sp, #40] handle slot index
    //      [sp, #48] stream_open ptr (saved across blr)
    //      [sp, #56] stream_open boxed-result flag
    emitter.label("__rt_fopen_uw_match");
    //      [sp, #64] wrapper class name ptr / [sp, #72] len (for the failure warning)
    //      [sp, #80] raise-site record pointer (file and line), restored after stream_open
    emitter.instruction("sub sp, sp, #112");                                    // reserve wrapper-dispatch scratch below the fopen frame
    emitter.instruction("stp x1, x2, [sp, #0]");                                // save path ptr/len across __rt_new_by_name and stream_open
    emitter.instruction("stp x3, x4, [sp, #16]");                               // save mode ptr/len across __rt_new_by_name and stream_open
    emitter.instruction("ldp x9, x10, [x12, #16]");                             // wrapper class name ptr/len from the registry slot
    emitter.instruction("stp x9, x10, [sp, #64]");                              // keep the class name for the failure warning
    let site = abi::php_site_symbol(&emitter.target);
    abi::emit_load_symbol_to_reg(emitter, "x10", &site, 0);
    emitter.instruction("str x10, [sp, #80]");                                  // remember the raise site (file and line): instantiating and running the wrapper publish their own
    emitter.instruction("str xzr, [sp, #32]");                                  // pre-initialise the obj slot to 0 so the fail path can tell whether an object was allocated

    // -- instantiate the wrapper class via __rt_new_by_name --
    emitter.instruction("ldr x1, [x12, #16]");                                  // wrapper class name pointer from the registry slot
    emitter.instruction("ldr x2, [x12, #24]");                                  // wrapper class name length from the registry slot
    emitter.instruction("bl __rt_new_by_name");                                 // returns obj pointer in x0, or 0 when the class is unknown
    emitter.instruction("ldr x10, [sp, #80]");                                  // the raise site saved before the wrapper was instantiated
    abi::emit_store_reg_to_symbol(emitter, "x10", &site, 0);
    emitter.instruction("cbz x0, __rt_fopen_uw_fail");                          // unknown class → silent fail with -1
    emitter.instruction("str x0, [sp, #32]");                                   // save the wrapper object pointer for later

    // -- php-src assigns the stream context RESOURCE before stream_open; SimpleXML refuses it --
    emitter.instruction("ldr x9, [x0]");                                        // class id stored at the wrapper object head
    abi::emit_symbol_address(emitter, "x10", "_class_native_xml");             // per-class native SimpleXML flag table
    emitter.instruction("ldrb w10, [x10, x9]");                                 // load this class's native-view flag
    emitter.instruction("cbnz w10, __rt_fopen_uw_xml_fail");                    // XML classes raise the chained context TypeError

    // -- assign the engine-owned `$context` property before stream_open --
    emitter.instruction("ldr x0, [sp, #32]");                                   // reload the wrapper object
    emitter.instruction("ldr x9, [x0]");                                        // class id stored at the object head
    abi::emit_symbol_address(emitter, "x10", "_user_wrapper_context_ptrs");     // per-class context initializer table
    emitter.instruction("ldr x10, [x10, x9, lsl #3]");                          // resolve the class's public __set initializer
    emitter.instruction("cbz x10, __rt_fopen_uw_context_done");                 // no __set → nothing observes the write
    emitter.instruction("blr x10");                                             // invoke __set("context", null)
    emitter.label("__rt_fopen_uw_context_done");
    emitter.instruction("ldr x0, [sp, #32]");                                   // reload the wrapper object for stream_open dispatch

    // -- look up stream_open in the per-class user-wrapper vtable (slot 0) --
    emitter.instruction("ldr x9, [x0]");                                        // class_id stored at the head of every wrapper object
    abi::emit_symbol_address(emitter, "x10", "_user_wrapper_vtable_ptrs");
    emitter.instruction("ldr x10, [x10, x9, lsl #3]");                          // per-class user-wrapper vtable for the resolved class
    emitter.instruction(&format!("ldr x13, [x10, #{}]", USER_WRAPPER_VTABLE_BOXED_MASK_OFFSET)); // boxed-result mask, read before x10 is reused
    emitter.instruction("and x13, x13, #1");                                    // stream_open is slot 0, so its mask bit is bit 0
    emitter.instruction("str x13, [sp, #56]");                                  // save the flag across the handle-slot scan and the call
    emitter.instruction("ldr x11, [x10]");                                      // load the stream_open method pointer from slot 0
    emitter.instruction("cbz x11, __rt_fopen_uw_noimpl");                       // class did not implement stream_open → php's "is not implemented" warning
    emitter.instruction("str x11, [sp, #48]");                                  // save stream_open ptr across the upcoming blr

    // -- allocate the first free slot in _user_wrapper_handles --
    abi::emit_symbol_address(emitter, "x10", "_user_wrapper_handles");
    emitter.instruction("mov x12, #0");                                         // start scanning from handle slot 0
    emitter.label("__rt_fopen_uw_handle_scan");
    emitter.instruction("cmp x12, #256");                                       // does any free handle slot remain (USER_WRAPPER_HANDLES_CAP)?
    emitter.instruction("b.ge __rt_fopen_uw_fail");                             // table full → silent fail (obj is freed on the shared fail path)
    emitter.instruction("ldr x13, [x10, x12, lsl #3]");                         // load slot — null means free
    emitter.instruction("cbz x13, __rt_fopen_uw_handle_alloc");                 // free slot found
    emitter.instruction("add x12, x12, #1");                                    // advance to the next handle slot
    emitter.instruction("b __rt_fopen_uw_handle_scan");                         // keep scanning
    emitter.label("__rt_fopen_uw_handle_alloc");
    emitter.instruction("str x12, [sp, #40]");                                  // save the allocated handle slot index

    // -- call stream_open(obj, path, mode, options=0) --
    emitter.instruction("ldr x0, [sp, #32]");                                   // $this = wrapper object
    emitter.instruction("ldp x1, x2, [sp, #0]");                                // path ptr/len → string-arg pair 1
    emitter.instruction("ldp x3, x4, [sp, #16]");                               // mode ptr/len → string-arg pair 2
    emitter.instruction("mov x5, #0");                                          // options = 0 (PHP STREAM_USE_PATH/REPORT_ERRORS unused in v1)
    // -- 5th arg `?string &$opened_path` (Tier 2.2): address of a 16-byte
    //    scratch slot, zero'd just before the call. The wrapper may write to
    //    this slot via the PHP-faithful by-reference signature; elephc does
    //    not read the value back. --
    abi::emit_symbol_address(emitter, "x6", "_stream_open_opened_path_scratch");
    emitter.instruction("stp xzr, xzr, [x6]");                                  // zero the opened_path scratch slot before the call
    emitter.instruction("ldr x11, [sp, #48]");                                  // reload stream_open method pointer
    emitter.instruction("ldr x13, [sp, #56]");                                  // reload the boxed-result flag
    emitter.instruction("tbnz x13, #0, __rt_fopen_uw_boxed");                   // an undeclared return type arrives boxed
    emitter.instruction("blr x11");                                             // invoke stream_open on the wrapper object
    emitter.instruction("b __rt_fopen_uw_called");                              // the declared shape needs no conversion
    emitter.label("__rt_fopen_uw_boxed");
    emitter.instruction("blr x11");                                             // invoke stream_open; x0 = owned Mixed cell
    emitter.instruction("bl __rt_wrapper_unbox_int");                           // x0 = the boolean, reference released
    emitter.label("__rt_fopen_uw_called");
    emitter.instruction("ldr x10, [sp, #80]");                                   // the raise site saved before stream_open ran
    abi::emit_store_reg_to_symbol(emitter, "x10", &site, 0);
    emitter.instruction("cbz x0, __rt_fopen_uw_fail");                          // stream_open returned false → "call failed" warning (obj is freed on the shared fail path)

    // -- success: store obj in the handle slot and return the synthetic fd --
    emitter.instruction("ldr x12, [sp, #40]");                                  // reload the handle slot index
    emitter.instruction("ldr x13, [sp, #32]");                                  // reload the wrapper object pointer
    abi::emit_symbol_address(emitter, "x10", "_user_wrapper_handles");
    emitter.instruction("str x13, [x10, x12, lsl #3]");                         // _user_wrapper_handles[slot] = obj
    emitter.instruction("ldr x0, [sp, #40]");                                   // handle slot → metadata helper arg0
    emitter.instruction("ldp x1, x2, [sp, #0]");                                // path ptr/len → metadata helper args
    emitter.instruction("ldp x3, x4, [sp, #16]");                               // fopen mode ptr/len → metadata helper args
    if user_stream_wrapper {
        abi::emit_call_label(emitter, "__rt_zip_register_stream_meta");
    } else {
        // No wrapper can be registered in this program, so the metadata helper is not
        // linked; still return a valid synthetic descriptor for the unreachable path.
        emitter.instruction("mov x9, #0x4000");                                 // high half of USER_WRAPPER_FD_BASE
        emitter.instruction("lsl x9, x9, #16");                                 // form 0x40000000
        emitter.instruction("orr x0, x0, x9");                                  // synthetic fd = base | slot
    }
    emitter.instruction("add sp, sp, #112");                                    // release the wrapper-dispatch scratch
    emitter.instruction("b __rt_fopen_return");                                 // share the common return path

    emitter.label("__rt_fopen_uw_xml_fail");
    emitter.instruction("ldr x0, [sp, #32]");                                   // reload the allocated wrapper object
    emitter.instruction("str xzr, [sp, #32]");                                  // clear the slot so the shared fail path cannot release it twice
    emitter.instruction("bl __rt_decref_object");                               // release the uninitialized wrapper object
    emitter.instruction("bl __rt_simplexml_wrapper_failure");                   // raise TypeError(context resource) with the init Error as previous
    emitter.instruction("b __rt_fopen_uw_fail_release");                        // unreachable when the helper throws; keep a safe fallback

    emitter.label("__rt_fopen_uw_noimpl");
    emitter.instruction("ldp x1, x2, [sp, #0]");                                // the failing URL
    emitter.instruction("ldp x3, x4, [sp, #64]");                               // the wrapper class name
    emitter.instruction("bl __rt_wrapper_open_not_implemented");                // "stream_open" is not implemented, like php
    emitter.instruction("b __rt_fopen_uw_fail_reported");                       // release the wrapper like any failure
    emitter.label("__rt_fopen_uw_fail");
    emitter.instruction("ldp x1, x2, [sp, #0]");                                // the failing URL
    emitter.instruction("ldp x3, x4, [sp, #64]");                               // the wrapper class name
    emitter.instruction("bl __rt_wrapper_open_failed");                         // "Failed to open stream: <reason>" like php
    emitter.label("__rt_fopen_uw_fail_reported");
    emitter.instruction("ldr x0, [sp, #32]");                                   // reload the wrapper object pointer (or 0 if instantiation never happened)
    emitter.instruction("cbz x0, __rt_fopen_uw_fail_release");                  // no object to release — skip the deep-free
    emitter.instruction("bl __rt_decref_object");                               // consume the failed wrapper owner and preserve any destructor-retained alias
    emitter.label("__rt_fopen_uw_fail_release");
    emitter.instruction("add sp, sp, #112");                                    // release the wrapper-dispatch scratch before falling into the shared -1 return
    emitter.instruction("b __rt_fopen_fail_return");                            // share the existing -1 return

    // -- restore frame and return fd in x0 --
    emitter.label("__rt_fopen_opened");
    fd_tables::emit_fd_slot_address(emitter, FdTable::EofFlags, "x0", "x9", "x10");
    emitter.instruction("strb wzr, [x9]");                                      // clear stale EOF state for the newly opened descriptor
    fd_tables::emit_fd_slot_address(emitter, FdTable::PhpWrapperFds, "x0", "x9", "x10");
    emitter.instruction("strb wzr, [x9]");                                      // a plain file is never a php:// wrapper stream
    fd_tables::emit_fd_slot_address(emitter, FdTable::StreamOrigin, "x0", "x9", "x10");
    emitter.instruction("strb wzr, [x9]");                                      // a plain file open carries no php:// origin
    emitter.label("__rt_fopen_return");
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // deallocate stack frame
    emitter.instruction("ret");                                                 // return to caller with fd in x0
}

/// Emits the x86_64 Linux variant of `__rt_fopen`.
/// Accepts filename (rax=ptr, rdx=len) and mode (rdi=ptr, rsi=len) as ElephC string registers,
/// converts both to null-terminated C strings via `__rt_cstr`/`__rt_cstr2`, parses the mode character
/// to derive Linux `open()` flags, calls libc `open()`, and returns the file descriptor in rax
/// (or -1 on failure). Clears the EOF flag entry for the newly opened descriptor before returning.
///
/// # Call-ABI
/// - Filename: rax=pointer, rdx=length
/// - Mode: rdi=pointer, rsi=length (ElephC string registers, caller-preserved across `__rt_cstr`)
/// - Returns: rax=fd or -1
fn emit_fopen_linux_x86_64(emitter: &mut Emitter, user_stream_wrapper: bool) {
    emitter.blank();
    emitter.comment("--- runtime: fopen ---");
    emitter.label_global("__rt_fopen");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer while fopen() uses stack locals for path and mode parsing
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for the temporary pathname and mode spill slots
    emitter.instruction("sub rsp, 32");                                         // reserve aligned stack space for the saved mode pair, cstring path, and cstring mode pointers

    // -- an RFC 2397 "data:" URL is decoded in memory, never opened as a file --
    emitter.instruction("cmp rdx, 5");                                          // room for "data:"?
    emitter.instruction("jl __rt_fopen_not_data_x86");                          // no
    emitter.instruction("mov r11d, DWORD PTR [rax]");                           // first four path bytes
    emitter.instruction("or r11d, 0x20202020");                                 // scheme names compare case-insensitively
    emitter.instruction("cmp r11d, 0x61746164");                                // "data"?
    emitter.instruction("jne __rt_fopen_not_data_x86");                         // no
    emitter.instruction("cmp BYTE PTR [rax + 4], 58");                          // ':'?
    emitter.instruction("jne __rt_fopen_not_data_x86");                         // no
    emitter.instruction("call __rt_data_uri_open");                             // rax = descriptor or -1 (already warned)
    emitter.instruction("test rax, rax");                                       // failed?
    emitter.instruction("js __rt_fopen_return_x86");                            // return the failure
    emitter.instruction("jmp __rt_fopen_opened_x86");                           // clear the stale EOF state and return the descriptor
    emitter.label("__rt_fopen_not_data_x86");

    // -- a read-mode "http://" URL known only at run time opens through the HTTP wrapper --
    emitter.instruction("cmp rdx, 7");                                          // room for "http://"?
    emitter.instruction("jl __rt_fopen_not_http_x86");                          // no
    emitter.instruction("cmp BYTE PTR [rdi], 114");                             // 'r'? only reads go over the wire
    emitter.instruction("jne __rt_fopen_not_http_x86");                         // write modes keep their plain-file handling
    emitter.instruction("mov r11d, DWORD PTR [rax]");                           // first four path bytes
    emitter.instruction("or r11d, 0x20202020");                                 // scheme names compare case-insensitively
    emitter.instruction("cmp r11d, 0x70747468");                                // "http"?
    emitter.instruction("jne __rt_fopen_not_http_x86");                         // no
    emitter.instruction("cmp BYTE PTR [rax + 4], 58");                          // ':'?
    emitter.instruction("jne __rt_fopen_not_http_x86");                         // no
    emitter.instruction("cmp BYTE PTR [rax + 5], 47");                          // '/'?
    emitter.instruction("jne __rt_fopen_not_http_x86");                         // no
    emitter.instruction("cmp BYTE PTR [rax + 6], 47");                          // '/'?
    emitter.instruction("jne __rt_fopen_not_http_x86");                         // no
    emitter.instruction("call __rt_http_open_url");                             // rax = response-body descriptor or -1
    emitter.instruction("test rax, rax");                                       // failed?
    emitter.instruction("js __rt_fopen_return_x86");                            // return the failure
    emitter.instruction("jmp __rt_fopen_opened_x86");                           // clear the stale EOF state and return the descriptor
    emitter.label("__rt_fopen_not_http_x86");

    // -- recognise user-registered stream wrappers before opening a real file --
    emitter.instruction(&format!("mov r9d, {}", MIN_WRAPPER_SCHEME_LEN));       // wrapper scheme scan index: a one-letter scheme is never a wrapper
    emitter.label("__rt_fopen_uw_scan_x86");
    emitter.instruction("lea r10, [r9 + 3]");                                   // need three bytes for the \"://\" marker
    emitter.instruction("cmp r10, rdx");                                        // do enough bytes remain in the path?
    emitter.instruction("jg __rt_fopen_uw_done_x86");                           // no scheme separator found in the path
    emitter.instruction("movzx r11d, BYTE PTR [rax + r9]");                     // load the candidate \":\" byte
    emitter.instruction("cmp r11b, 58");                                        // is it ':'?
    emitter.instruction("jne __rt_fopen_uw_next_x86");                          // not the start of the scheme marker
    emitter.instruction("lea r12, [r9 + 1]");                                   // index of the first '/'
    emitter.instruction("movzx r11d, BYTE PTR [rax + r12]");                    // load the candidate first '/' byte
    emitter.instruction("cmp r11b, 47");                                        // is it '/'?
    emitter.instruction("jne __rt_fopen_uw_next_x86");                          // not the scheme marker
    emitter.instruction("lea r12, [r9 + 2]");                                   // index of the second '/'
    emitter.instruction("movzx r11d, BYTE PTR [rax + r12]");                    // load the candidate second '/' byte
    emitter.instruction("cmp r11b, 47");                                        // is it '/'?
    emitter.instruction("jne __rt_fopen_uw_next_x86");                          // not the scheme marker
    emitter.instruction("jmp __rt_fopen_uw_check_wrappers_x86");                // \"://\" found at r9 — check the registrations
    emitter.label("__rt_fopen_uw_next_x86");
    emitter.instruction("inc r9");                                              // advance the scan index
    emitter.instruction("jmp __rt_fopen_uw_scan_x86");                          // keep scanning for the scheme marker

    emitter.label("__rt_fopen_uw_check_wrappers_x86");
    abi::emit_symbol_address(emitter, "r10", "_user_wrappers");                 // wrapper table base
    emitter.instruction("xor r11, r11");                                        // wrapper slot index
    emitter.label("__rt_fopen_uw_slot_x86");
    emitter.instruction("cmp r11, 64");                                         // checked every wrapper slot (USER_WRAPPER_REGISTRATIONS_CAP)?
    emitter.instruction("jge __rt_fopen_uw_done_x86");                          // no registered wrapper matched
    emitter.instruction("mov r12, r11");                                        // copy the slot index for scaling
    emitter.instruction("shl r12, 5");                                          // slot offset = index * 32
    emitter.instruction("add r12, r10");                                        // slot base = table + offset
    emitter.instruction("mov r13, QWORD PTR [r12]");                            // stored protocol pointer
    emitter.instruction("test r13, r13");                                       // is this slot empty?
    emitter.instruction("jz __rt_fopen_uw_slot_next_x86");                      // skip empty slots
    emitter.instruction("mov r14, QWORD PTR [r12 + 8]");                        // stored protocol length
    emitter.instruction("cmp r14, r9");                                         // does the stored length match the scheme length?
    emitter.instruction("jne __rt_fopen_uw_slot_next_x86");                     // length mismatch — try the next slot
    emitter.instruction("xor r15, r15");                                        // byte compare index
    emitter.label("__rt_fopen_uw_bytes_x86");
    emitter.instruction("cmp r15, r9");                                         // compared every protocol byte?
    emitter.instruction("jge __rt_fopen_uw_match_x86");                         // full match — dispatch into the user wrapper class
    emitter.instruction("movzx ecx, BYTE PTR [r13 + r15]");                     // stored protocol byte
    emitter.instruction("movzx r8d, BYTE PTR [rax + r15]");                     // path scheme byte
    emitter.instruction("or cl, 0x20");                                         // lowercase the stored scheme byte
    emitter.instruction("or r8b, 0x20");                                        // lowercase the path scheme byte
    emitter.instruction("cmp cl, r8b");                                         // do the bytes match?
    emitter.instruction("jne __rt_fopen_uw_slot_next_x86");                     // protocol byte differs — try the next slot
    emitter.instruction("inc r15");                                             // advance the compare index
    emitter.instruction("jmp __rt_fopen_uw_bytes_x86");                         // continue comparing bytes
    emitter.label("__rt_fopen_uw_slot_next_x86");
    emitter.instruction("inc r11");                                             // advance the slot index
    emitter.instruction("jmp __rt_fopen_uw_slot_x86");                          // continue scanning slots
    emitter.label("__rt_fopen_uw_done_x86");

    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // preserve the elephc mode pointer while the filename string is converted to a C string
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // preserve the elephc mode length while the filename string is converted to a C string
    emitter.instruction("call __rt_cstr");                                      // convert the elephc filename in rax/rdx into a null-terminated C path in rax
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // preserve the C pathname pointer for the later libc open() call

    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the elephc mode pointer into the standard x86_64 string-result pointer register
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // reload the elephc mode length into the standard x86_64 string-result length register
    emitter.instruction("call __rt_cstr2");                                     // convert the elephc mode string into the secondary null-terminated C string buffer
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // preserve the C mode pointer for the mode-flag parser below

    emitter.instruction("mov r10, QWORD PTR [rbp - 32]");                       // load the C mode string pointer so fopen() can inspect the first mode byte
    emitter.instruction("movzx r11d, BYTE PTR [r10]");                          // load the first fopen() mode character to choose the base Linux open() flags
    emitter.instruction("cmp r11b, 0x72");                                      // does the mode string start with 'r' for read-only access?
    emitter.instruction("jne __rt_fopen_check_w_x86");                          // if not, fall through to the write-mode checks
    emitter.instruction("xor esi, esi");                                        // O_RDONLY = 0 for the Linux read-only fopen() path
    emitter.instruction("jmp __rt_fopen_check_plus_x86");                       // continue with the optional '+' upgrade after selecting the base flags

    emitter.label("__rt_fopen_check_w_x86");
    emitter.instruction("cmp r11b, 0x77");                                      // does the mode string start with 'w' for truncate-on-open writes?
    emitter.instruction("jne __rt_fopen_check_a_x86");                          // if not, fall through to the append-mode check
    emitter.instruction(&format!("mov esi, 0x{:X}", emitter.platform.o_wronly_creat_trunc())); // select O_WRONLY|O_CREAT|O_TRUNC for the Linux write-mode fopen() path
    emitter.instruction("jmp __rt_fopen_check_plus_x86");                       // continue with the optional '+' upgrade after selecting the base flags

    emitter.label("__rt_fopen_check_a_x86");
    emitter.instruction("cmp r11b, 0x61");                                      // does the mode string start with 'a' for append writes?
    emitter.instruction("jne __rt_fopen_check_x_x86");                          // if not, fall through to the exclusive-create check
    emitter.instruction(&format!("mov esi, 0x{:X}", emitter.platform.o_wronly_creat_append())); // select O_WRONLY|O_CREAT|O_APPEND for the Linux append-mode fopen() path
    emitter.instruction("jmp __rt_fopen_check_plus_x86");                       // continue with the optional '+' upgrade after selecting the base flags

    emitter.label("__rt_fopen_check_x_x86");
    emitter.instruction("cmp r11b, 0x78");                                      // does the mode string start with 'x' for exclusive creation?
    emitter.instruction("jne __rt_fopen_check_c_x86");                          // if not, fall through to the create-without-truncate check
    emitter.instruction(&format!("mov esi, 0x{:X}", emitter.platform.o_wronly_creat_excl())); // select O_WRONLY|O_CREAT|O_EXCL so an existing file makes fopen() fail
    emitter.instruction("jmp __rt_fopen_check_plus_x86");                       // continue with the optional '+' upgrade after selecting the base flags

    emitter.label("__rt_fopen_check_c_x86");
    emitter.instruction("cmp r11b, 0x63");                                      // does the mode string start with 'c' for create-without-truncate?
    emitter.instruction("jne __rt_fopen_fail_x86");                             // reject unsupported fopen() mode letters
    emitter.instruction(&format!("mov esi, 0x{:X}", emitter.platform.o_wronly_creat())); // select O_WRONLY|O_CREAT so the file is opened or created but never truncated

    emitter.label("__rt_fopen_check_plus_x86");
    emitter.instruction("lea r11, [r10 + 1]");                                  // scan the mode bytes after the mode letter; php accepts '+' anywhere ("rb+")
    emitter.label("__rt_fopen_plus_scan_x86");
    emitter.instruction("movzx eax, BYTE PTR [r11]");                           // load the next mode byte from the null-terminated C mode string
    emitter.instruction("test al, al");                                         // reached the terminating NUL without finding '+'?
    emitter.instruction("jz __rt_fopen_do_open_x86");                           // keep the base flags when the mode string does not contain '+'
    emitter.instruction("add r11, 1");                                          // advance to the following mode byte
    emitter.instruction("cmp al, 0x2B");                                        // is this byte the read-write '+' modifier?
    emitter.instruction("jne __rt_fopen_plus_scan_x86");                        // keep scanning the rest of the mode string
    emitter.instruction("and esi, 0xFFFFFFFC");                                 // clear the low access-mode bits before upgrading the Linux fopen() flags to O_RDWR
    emitter.instruction("or esi, 0x2");                                         // set O_RDWR so 'r+'/'w+'/'a+' open the file for both reading and writing

    emitter.label("__rt_fopen_do_open_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // pass the converted C pathname as the first libc open() argument
    emitter.instruction("mov edx, 0x1A4");                                      // pass mode 0644 for create-capable fopen() modes
    emitter.instruction("call open");                                           // open the requested file through libc open() using the parsed fopen() flags
    emitter.instruction("test eax, eax");                                       // did libc open() return a negative C int descriptor?
    emitter.instruction("jns __rt_fopen_opened_x86");                           // skip the warning when fopen() succeeded
    emitter.instruction("call __errno_location");                               // libc open() failed: find its errno cell
    emitter.instruction("mov r8d, DWORD PTR [rax]");                            // the errno php turns into strerror's text
    emitter.instruction("jmp __rt_fopen_fail_report_x86");                      // report with the syscall's errno
    emitter.label("__rt_fopen_fail_x86");
    emitter.instruction("xor r8d, r8d");                                        // a bad mode has no errno: php's generic reason
    emitter.label("__rt_fopen_fail_report_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // the NUL-terminated path the open was given
    emitter.instruction("call __rt_errno_open_failed");                         // "fopen(<path>): Failed to open stream: <strerror>" like php
    emitter.label("__rt_fopen_fail_return_x86");
    emitter.instruction("mov rax, -1");                                         // normalize all open failures to the PHP false sentinel path
    emitter.instruction("jmp __rt_fopen_return_x86");                           // skip eof-flag reset on failed opens

    // -- user-wrapper dispatch: matched scheme, r12 = wrapper slot base --
    //    Stack scratch layout below the fopen frame:
    //      [rsp + 0]  path ptr
    //      [rsp + 8]  path len
    //      [rsp + 16] mode ptr
    //      [rsp + 24] mode len
    //      [rsp + 32] obj ptr (from __rt_new_by_name)
    //      [rsp + 40] handle slot index
    //      [rsp + 48] stream_open ptr (saved across call rax)
    //      [rsp + 56] stream_open boxed-result flag
    emitter.label("__rt_fopen_uw_match_x86");
    //      [rsp + 64] wrapper class name ptr / [rsp + 72] len (for the failure warning)
    //      [rsp + 80] raise-site record pointer (file and line), restored after stream_open
    emitter.instruction("sub rsp, 112");                                        // reserve wrapper-dispatch scratch below the fopen frame
    emitter.instruction("mov r10, QWORD PTR [r12 + 16]");                       // wrapper class name pointer from the registry slot
    emitter.instruction("mov QWORD PTR [rsp + 64], r10");                       // keep the class name pointer for the failure warning
    emitter.instruction("mov r10, QWORD PTR [r12 + 24]");                       // wrapper class name length from the registry slot
    emitter.instruction("mov QWORD PTR [rsp + 72], r10");                       // keep the class name length for the failure warning
    let site = abi::php_site_symbol(&emitter.target);
    abi::emit_load_symbol_to_reg(emitter, "r10", &site, 0);
    emitter.instruction("mov QWORD PTR [rsp + 80], r10");                       // remember the raise site (file and line): instantiating and running the wrapper publish their own
    emitter.instruction("mov QWORD PTR [rsp + 0], rax");                        // save path ptr across __rt_new_by_name and stream_open
    emitter.instruction("mov QWORD PTR [rsp + 8], rdx");                        // save path len across __rt_new_by_name and stream_open
    emitter.instruction("mov QWORD PTR [rsp + 16], rdi");                       // save mode ptr across __rt_new_by_name and stream_open
    emitter.instruction("mov QWORD PTR [rsp + 24], rsi");                       // save mode len across __rt_new_by_name and stream_open
    emitter.instruction("mov QWORD PTR [rsp + 32], 0");                         // pre-initialise the obj slot to 0 so the fail path can tell whether an object was allocated

    // -- instantiate the wrapper class via __rt_new_by_name --
    emitter.instruction("mov rax, QWORD PTR [r12 + 16]");                       // wrapper class name pointer from the registry slot
    emitter.instruction("mov rdx, QWORD PTR [r12 + 24]");                       // wrapper class name length from the registry slot
    emitter.instruction("call __rt_new_by_name");                               // returns obj pointer in rax, or 0 when the class is unknown
    emitter.instruction("mov r10, QWORD PTR [rsp + 80]");                       // the raise site saved before the wrapper was instantiated
    abi::emit_store_reg_to_symbol(emitter, "r10", &site, 0);
    emitter.instruction("test rax, rax");                                       // unknown class?
    emitter.instruction("jz __rt_fopen_uw_fail_x86");                           // unknown class → silent fail with -1
    emitter.instruction("mov QWORD PTR [rsp + 32], rax");                       // save the wrapper object pointer for later

    // -- php-src assigns the stream context RESOURCE before stream_open; SimpleXML refuses it --
    emitter.instruction("mov r10, QWORD PTR [rax]");                            // class id stored at the wrapper object head
    abi::emit_symbol_address(emitter, "r11", "_class_native_xml");             // per-class native SimpleXML flag table
    emitter.instruction("movzx r10d, BYTE PTR [r11 + r10]");                    // load this class's native-view flag
    emitter.instruction("test r10d, r10d");                                     // is this a SimpleXMLElement subclass?
    emitter.instruction("jnz __rt_fopen_uw_xml_fail_x86");                      // XML classes raise the chained context TypeError

    // -- assign the engine-owned `$context` property before stream_open --
    emitter.instruction("mov rax, QWORD PTR [rsp + 32]");                       // reload the wrapper object
    emitter.instruction("mov r10, QWORD PTR [rax]");                            // class id stored at the object head
    abi::emit_symbol_address(emitter, "r11", "_user_wrapper_context_ptrs");     // per-class context initializer table
    emitter.instruction("mov r11, QWORD PTR [r11 + r10 * 8]");                  // resolve the class's public __set initializer
    emitter.instruction("test r11, r11");                                       // no __set → nothing observes the write
    emitter.instruction("jz __rt_fopen_uw_context_done_x86");                   // skip the initializer call
    emitter.instruction("call r11");                                            // invoke __set("context", null)
    emitter.label("__rt_fopen_uw_context_done_x86");
    emitter.instruction("mov rax, QWORD PTR [rsp + 32]");                       // reload the wrapper object for stream_open dispatch

    // -- look up stream_open in the per-class user-wrapper vtable (slot 0) --
    emitter.instruction("mov r10, QWORD PTR [rax]");                            // class_id stored at the head of every wrapper object
    abi::emit_symbol_address(emitter, "r11", "_user_wrapper_vtable_ptrs");      // base of the per-class user-wrapper vtable pointer table
    emitter.instruction("mov r11, QWORD PTR [r11 + r10 * 8]");                  // per-class user-wrapper vtable for the resolved class
    emitter.instruction(&format!("mov r10, QWORD PTR [r11 + {}]", USER_WRAPPER_VTABLE_BOXED_MASK_OFFSET)); // boxed-result mask, read before r11 is reused
    emitter.instruction("and r10, 1");                                          // stream_open is slot 0, so its mask bit is bit 0
    emitter.instruction("mov QWORD PTR [rsp + 56], r10");                       // save the flag across the handle-slot scan and the call
    emitter.instruction("mov r11, QWORD PTR [r11]");                            // load the stream_open method pointer from slot 0
    emitter.instruction("test r11, r11");                                       // class did not implement stream_open?
    emitter.instruction("jz __rt_fopen_uw_noimpl_x86");                         // no stream_open → php's "is not implemented" warning
    emitter.instruction("mov QWORD PTR [rsp + 48], r11");                       // save stream_open ptr across the upcoming call

    // -- allocate the first free slot in _user_wrapper_handles --
    abi::emit_symbol_address(emitter, "r10", "_user_wrapper_handles");          // handle table base
    emitter.instruction("xor r12, r12");                                        // start scanning from handle slot 0
    emitter.label("__rt_fopen_uw_handle_scan_x86");
    emitter.instruction("cmp r12, 256");                                        // does any free handle slot remain (USER_WRAPPER_HANDLES_CAP)?
    emitter.instruction("jge __rt_fopen_uw_fail_x86");                          // table full → silent fail (obj is freed on the shared fail path)
    emitter.instruction("mov r13, QWORD PTR [r10 + r12 * 8]");                  // load slot — null means free
    emitter.instruction("test r13, r13");                                       // is this slot free?
    emitter.instruction("jz __rt_fopen_uw_handle_alloc_x86");                   // free slot found
    emitter.instruction("inc r12");                                             // advance to the next handle slot
    emitter.instruction("jmp __rt_fopen_uw_handle_scan_x86");                   // keep scanning
    emitter.label("__rt_fopen_uw_handle_alloc_x86");
    emitter.instruction("mov QWORD PTR [rsp + 40], r12");                       // save the allocated handle slot index

    // -- call stream_open(obj, path, mode, options=0, opened_path_addr) --
    //    The 7th int-arg (opened_path scratch address) overflows the 6-reg
    //    SysV limit and must be passed on the stack at [rsp+0]. The 16-byte
    //    sub/add preserves rsp 16-byte alignment at the call point and
    //    shifts the dispatch scratch frame by +16 only across the call;
    //    we load r11 (stream_open ptr) BEFORE the sub so its [rsp+48]
    //    reference is still valid.
    emitter.instruction("mov rdi, QWORD PTR [rsp + 32]");                       // $this = wrapper object
    emitter.instruction("mov rsi, QWORD PTR [rsp + 0]");                        // path ptr
    emitter.instruction("mov rdx, QWORD PTR [rsp + 8]");                        // path len
    emitter.instruction("mov rcx, QWORD PTR [rsp + 16]");                       // mode ptr
    emitter.instruction("mov r8,  QWORD PTR [rsp + 24]");                       // mode len
    emitter.instruction("xor r9d, r9d");                                        // options = 0 (PHP STREAM_USE_PATH/REPORT_ERRORS unused in v1)
    emitter.instruction("mov r11, QWORD PTR [rsp + 48]");                       // reload stream_open method pointer before the stack shift
    abi::emit_symbol_address(emitter, "r10", "_stream_open_opened_path_scratch"); // address of the 16-byte opened_path scratch slot
    emitter.instruction("mov QWORD PTR [r10], 0");                              // zero the opened_path low half before the call
    emitter.instruction("mov QWORD PTR [r10 + 8], 0");                          // zero the opened_path high half before the call
    emitter.instruction("sub rsp, 16");                                         // reserve a 16-byte stack-arg slot for the 7th int arg (rsp stays 16-aligned)
    emitter.instruction("mov QWORD PTR [rsp], r10");                            // 7th arg (opened_path address) at [rsp+0]
    emitter.instruction("call r11");                                            // invoke stream_open on the wrapper object
    emitter.instruction("add rsp, 16");                                         // release the stack-arg slot
    emitter.instruction("mov r10, QWORD PTR [rsp + 56]");                       // reload the boxed-result flag
    emitter.instruction("test r10, r10");                                       // an undeclared return type arrives boxed
    emitter.instruction("jz __rt_fopen_uw_called_x86");                         // the declared shape needs no conversion
    emitter.instruction("call __rt_wrapper_unbox_int");                         // rax = the boolean, reference released
    emitter.label("__rt_fopen_uw_called_x86");
    emitter.instruction("mov r10, QWORD PTR [rsp + 80]");                       // the raise site saved before stream_open ran
    abi::emit_store_reg_to_symbol(emitter, "r10", &site, 0);
    emitter.instruction("test rax, rax");                                       // did stream_open return false?
    emitter.instruction("jz __rt_fopen_uw_fail_x86");                           // stream_open returned false → "call failed" warning (obj is freed on the shared fail path)

    // -- success: store obj in the handle slot and return the synthetic fd --
    emitter.instruction("mov r12, QWORD PTR [rsp + 40]");                       // reload the handle slot index
    emitter.instruction("mov r13, QWORD PTR [rsp + 32]");                       // reload the wrapper object pointer
    abi::emit_symbol_address(emitter, "r10", "_user_wrapper_handles");          // handle table base
    emitter.instruction("mov QWORD PTR [r10 + r12 * 8], r13");                  // _user_wrapper_handles[slot] = obj
    emitter.instruction("mov rdi, QWORD PTR [rsp + 40]");                       // handle slot → metadata helper arg0
    emitter.instruction("mov rsi, QWORD PTR [rsp + 0]");                        // path ptr → metadata helper
    emitter.instruction("mov rdx, QWORD PTR [rsp + 8]");                        // path len → metadata helper
    emitter.instruction("mov rcx, QWORD PTR [rsp + 16]");                       // fopen mode ptr → metadata helper
    emitter.instruction("mov r8, QWORD PTR [rsp + 24]");                        // fopen mode len → metadata helper
    if user_stream_wrapper {
        abi::emit_call_label(emitter, "__rt_zip_register_stream_meta");
    } else {
        // No wrapper can be registered in this program, so the metadata helper is not
        // linked; still return a valid synthetic descriptor for the unreachable path.
        emitter.instruction("mov rax, rdi");                                    // synthetic slot = wrapper handle slot
        emitter.instruction("mov r10, 0x40000000");                             // USER_WRAPPER_FD_BASE
        emitter.instruction("or rax, r10");                                     // synthetic fd = base | slot
    }
    emitter.instruction("add rsp, 112");                                        // release the wrapper-dispatch scratch
    emitter.instruction("jmp __rt_fopen_return_x86");                           // share the common return path

    emitter.label("__rt_fopen_uw_xml_fail_x86");
    emitter.instruction("mov rax, QWORD PTR [rsp + 32]");                       // reload the allocated wrapper object
    emitter.instruction("mov QWORD PTR [rsp + 32], 0");                         // clear the slot so the shared fail path cannot release it twice
    emitter.instruction("call __rt_decref_object");                             // release the uninitialized wrapper object
    emitter.instruction("call __rt_simplexml_wrapper_failure");                 // raise TypeError(context resource) with the init Error as previous
    emitter.instruction("jmp __rt_fopen_uw_fail_release_x86");                  // unreachable when the helper throws; keep a safe fallback

    emitter.label("__rt_fopen_uw_noimpl_x86");
    emitter.instruction("mov rdi, QWORD PTR [rsp + 0]");                     // the failing URL pointer
    emitter.instruction("mov rsi, QWORD PTR [rsp + 8]");                        // the failing URL length
    emitter.instruction("mov rdx, QWORD PTR [rsp + 64]");                       // the wrapper class name pointer
    emitter.instruction("mov rcx, QWORD PTR [rsp + 72]");                       // the wrapper class name length
    emitter.instruction("call __rt_wrapper_open_not_implemented");              // "stream_open" is not implemented, like php
    emitter.instruction("jmp __rt_fopen_uw_fail_reported_x86");                 // release the wrapper like any failure
    emitter.label("__rt_fopen_uw_fail_x86");
    emitter.instruction("mov rdi, QWORD PTR [rsp + 0]");                     // the failing URL pointer
    emitter.instruction("mov rsi, QWORD PTR [rsp + 8]");                        // the failing URL length
    emitter.instruction("mov rdx, QWORD PTR [rsp + 64]");                       // the wrapper class name pointer
    emitter.instruction("mov rcx, QWORD PTR [rsp + 72]");                       // the wrapper class name length
    emitter.instruction("call __rt_wrapper_open_failed");                       // "Failed to open stream: <reason>" like php
    emitter.label("__rt_fopen_uw_fail_reported_x86");
    emitter.instruction("mov rax, QWORD PTR [rsp + 32]");                       // pass the owned wrapper through the private object-release convention
    emitter.instruction("test rax, rax");                                       // inspect whether wrapper instantiation produced an owner
    emitter.instruction("jz __rt_fopen_uw_fail_release_x86");                   // no object to release — skip the deep-free
    emitter.instruction("call __rt_decref_object");                             // release the failed wrapper without discarding a destructor-retained alias
    emitter.label("__rt_fopen_uw_fail_release_x86");
    emitter.instruction("add rsp, 112");                                        // release the wrapper-dispatch scratch before falling into the shared -1 return
    emitter.instruction("jmp __rt_fopen_fail_return_x86");                      // share the existing -1 return

    emitter.label("__rt_fopen_opened_x86");
    emitter.instruction("cdqe");                                                // normalize the successful C int fd into the runtime's 64-bit descriptor value
    fd_tables::emit_fd_slot_address(emitter, FdTable::EofFlags, "rax", "r10", "r11");
    emitter.instruction("mov BYTE PTR [r10], 0");                               // clear stale EOF state before returning the descriptor
    fd_tables::emit_fd_slot_address(emitter, FdTable::PhpWrapperFds, "rax", "r10", "r11");
    emitter.instruction("mov BYTE PTR [r10], 0");                               // a plain file is never a php:// wrapper stream
    fd_tables::emit_fd_slot_address(emitter, FdTable::StreamOrigin, "rax", "r10", "r11");
    emitter.instruction("mov BYTE PTR [r10], 0");                               // a plain file open carries no php:// origin
    emitter.label("__rt_fopen_return_x86");

    emitter.instruction("add rsp, 32");                                         // release the temporary pathname and mode spill slots before returning the file descriptor
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer after the x86_64 fopen() helper completes
    emitter.instruction("ret");                                                 // return the libc open() file descriptor or negative error value in rax
}
