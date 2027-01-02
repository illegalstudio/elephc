//! Purpose:
//! Emits the helpers behind PHP's `header_remove()` and `headers_list()`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::io`.
//! - The EIR lowering of both builtins and the eval runtime dispatcher call these labels.
//!
//! Key details:
//! - Under `--web` both act on the pending header list `header()` fills in the web bridge.
//! - Other builds never reference web bridge symbols: nothing is removed and the list is empty,
//!   as with the php CLI, whose SAPI keeps no header list.
//! - A late removal is refused through the record `header()` consults (`super::headers_sent`).

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

use super::headers_sent::{branch_if_zero, HEADERS_SENT};

/// PHP's warning for a `header_remove()` name that holds a colon.
pub(crate) const HEADER_COLON_WARNING: &str = "Warning: Header to delete may not contain colon.\n";

/// Emits the `__rt_header_remove` runtime helper.
///
/// Input: the name pointer and length in the first two integer argument registers; a negative
/// length removes every header. Nothing is returned. A call made after the headers were sent
/// raises the warning `header()` raises. Under `--web` the bridge then edits its list and answers
/// a status; the warnings are raised here, after the bridge call has returned, so a user error
/// handler may throw.
pub fn emit_header_remove(emitter: &mut Emitter, web: bool) {
    emitter.blank();
    emitter.comment("--- runtime: header_remove ---");
    emitter.label_global("__rt_header_remove");
    // -- refuse the edit once output has sent the headers --
    let sent = abi::secondary_scratch_reg(emitter);
    abi::emit_load_symbol_to_reg(emitter, sent, HEADERS_SENT, 0);
    branch_if_zero(emitter, sent, "__rt_header_remove_open");
    abi::emit_jump(emitter, "__rt_headers_sent_warning");
    emitter.label("__rt_header_remove_open");
    if web {
        // -- edit the pending list through the bridge, whose arguments are already in place --
        let result = abi::int_result_reg(emitter);
        abi::emit_frame_prologue(emitter, 16);
        emitter.bl_c("elephc_web_header_remove");
        branch_if_zero(emitter, result, "__rt_header_remove_done");
        if emitter.target.arch == Arch::AArch64 {
            emitter.instruction("cmp x0, #1");                                  // status 1 means the head is already sent
            emitter.instruction("b.ne __rt_header_remove_colon");               // the other status refuses a name with a colon
        } else {
            emitter.instruction("cmp rax, 1");                                  // status 1 means the head is already sent
            emitter.instruction("jne __rt_header_remove_colon");                // the other status refuses a name with a colon
        }
        abi::emit_call_label(emitter, "__rt_headers_sent_warning");
        abi::emit_jump(emitter, "__rt_header_remove_done");
        emitter.label("__rt_header_remove_colon");
        let (message, length) = if emitter.target.arch == Arch::AArch64 { ("x1", "x2") } else { ("rdi", "rsi") };
        abi::emit_symbol_address(emitter, message, "_diag_header_colon");
        abi::emit_load_int_immediate(emitter, length, HEADER_COLON_WARNING.len() as i64);
        abi::emit_call_label(emitter, "__rt_diag_warning");
        emitter.label("__rt_header_remove_done");
        abi::emit_frame_restore(emitter, 16);
    }
    abi::emit_return(emitter);
}

/// Emits the `__rt_headers_list` runtime helper backing PHP's `headers_list()`.
///
/// Output: `x0`/`rax` = a fresh string array the caller owns. Under `--web` it holds one
/// `"Name: value"` line per pending response header, in send order, read through
/// `elephc_web_response_header_line`; everywhere else it is empty, which is what the php CLI
/// answers too (the CLI SAPI keeps no header list). The web bridge formats each line into a
/// scratch buffer it reuses, so every line is copied by `__rt_array_push_str` before the next
/// call.
pub fn emit_headers_list(emitter: &mut Emitter, web: bool) {
    if emitter.target.arch == Arch::X86_64 {
        emit_headers_list_x86_64(emitter, web);
        return;
    }
    emitter.blank();
    emitter.comment("--- runtime: headers_list ---");
    emitter.label_global("__rt_headers_list");
    emitter.instruction("sub sp, sp, #48");                                     // reserve slots for the result array, the index and the line length
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address across the helper calls
    emitter.instruction("add x29, sp, #32");                                    // establish the helper frame pointer
    emitter.instruction("mov x0, #8");                                          // initial capacity for a typical handful of headers
    emitter.instruction("mov x1, #16");                                         // string slots carry a pointer and a length
    emitter.instruction("bl __rt_array_new");                                   // allocate the result array the caller will own
    emitter.instruction("str x0, [sp, #0]");                                    // keep the result array across the bridge calls
    if web {
        emitter.instruction("str xzr, [sp, #8]");                               // start at the first pending header
        emitter.label("__rt_headers_list_loop");
        emitter.instruction("ldr x0, [sp, #8]");                                // pass the header index
        emitter.instruction("add x1, sp, #16");                                 // pass the slot that receives the line length
        emitter.bl_c("elephc_web_response_header_line");
        emitter.instruction("cbz x0, __rt_headers_list_done");                  // a null line means every header has been listed
        emitter.instruction("mov x1, x0");                                      // the line bytes borrowed from the bridge scratch
        emitter.instruction("ldr x2, [sp, #16]");                               // the line length the bridge reported
        emitter.instruction("ldr x0, [sp, #0]");                                // reload the result array
        emitter.instruction("bl __rt_array_push_str");                          // copy the line into an owned string slot
        emitter.instruction("str x0, [sp, #0]");                                // keep the possibly-grown result array
        emitter.instruction("ldr x9, [sp, #8]");                                // reload the header index
        emitter.instruction("add x9, x9, #1");                                  // advance to the next pending header
        emitter.instruction("str x9, [sp, #8]");                                // store the advanced index
        emitter.instruction("b __rt_headers_list_loop");                        // list the next header
        emitter.label("__rt_headers_list_done");
    }
    emitter.instruction("ldr x0, [sp, #0]");                                    // return the result array
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return the owned string array
}

/// Emits the x86_64 Linux variant of `__rt_headers_list`.
fn emit_headers_list_x86_64(emitter: &mut Emitter, web: bool) {
    emitter.blank();
    emitter.comment("--- runtime: headers_list ---");
    emitter.label_global("__rt_headers_list");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame base
    emitter.instruction("sub rsp, 32");                                         // reserve aligned slots for the result array, the index and the line length
    emitter.instruction("mov rdi, 8");                                          // initial capacity for a typical handful of headers
    emitter.instruction("mov rsi, 16");                                         // string slots carry a pointer and a length
    emitter.instruction("call __rt_array_new");                                 // allocate the result array the caller will own
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // keep the result array across the bridge calls
    if web {
        emitter.instruction("mov QWORD PTR [rbp - 16], 0");                     // start at the first pending header
        emitter.label("__rt_headers_list_loop");
        emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                   // pass the header index
        emitter.instruction("lea rsi, [rbp - 24]");                             // pass the slot that receives the line length
        emitter.bl_c("elephc_web_response_header_line");
        emitter.instruction("test rax, rax");                                   // a null line means every header has been listed
        emitter.instruction("jz __rt_headers_list_done");                       // stop once the bridge runs out of headers
        emitter.instruction("mov rsi, rax");                                    // the line bytes borrowed from the bridge scratch
        emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                   // the line length the bridge reported
        emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                    // reload the result array
        emitter.instruction("call __rt_array_push_str");                        // copy the line into an owned string slot
        emitter.instruction("mov QWORD PTR [rbp - 8], rax");                    // keep the possibly-grown result array
        emitter.instruction("add QWORD PTR [rbp - 16], 1");                     // advance to the next pending header
        emitter.instruction("jmp __rt_headers_list_loop");                      // list the next header
        emitter.label("__rt_headers_list_done");
    }
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // return the result array
    emitter.instruction("add rsp, 32");                                         // release the helper slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the owned string array
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Both helpers exist on every target and name only the bridges the build links.
    #[test]
    fn header_list_helpers_reference_only_linked_bridges() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for web in [false, true] {
                let mut emitter = Emitter::new(Target::parse(name).unwrap());
                emit_header_remove(&mut emitter, web);
                emit_headers_list(&mut emitter, web);
                let output = emitter.output();
                let build = format!("{name}, web={web}");
                assert!(output.contains("__rt_header_remove:"), "{build}");
                assert!(output.contains("__rt_headers_list:"), "{build}");
                for symbol in ["elephc_web_header_remove", "elephc_web_response_header_line"] {
                    assert_eq!(output.contains(symbol), web, "{build}: {symbol}");
                }
            }
        }
    }
}
