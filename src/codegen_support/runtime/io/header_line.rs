//! Purpose:
//! Emits what `header()` checks and records without a server bridge: the refusal of a line that
//! holds a second header or a NUL byte, and the status `http_response_code()` answers.
//!
//! Called from:
//! - `super::http_response::emit_header()` and `super::response_metadata`, outside `--web`.
//!
//! Key details:
//! - Both follow php-src's `sapi_header_op()`. A `--web` response does the same work in
//!   `elephc-web`, and an mbstring build validates the line in its own bridge.
//! - The warning is complete before the dispatcher runs, so a user error handler may throw.

use super::headers_sent::{branch_if_zero, CLI_STATUS};
use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// The texts this module needs, as `(symbol, bytes)`.
pub(crate) const TEXTS: &[(&str, &str)] = &[
    ("_diag_header_newline", "Warning: Header may not contain more than a single header, new line detected\n"),
    ("_diag_header_nul", "Warning: Header may not contain NUL bytes\n"),
    ("_header_http_prefix", "HTTP/"),
    ("_header_location_name", "Location:"),
];

/// Returns the byte length of one of [`TEXTS`].
fn text_len(symbol: &str) -> i64 {
    TEXTS.iter().find(|(name, _)| *name == symbol).expect("known text").1.len() as i64
}

/// Emits `__rt_header_check`: line pointer and length in, one for an acceptable line out. A
/// refused line warns and answers zero.
pub(super) fn emit_check(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: header_check ---");
    emitter.label_global("__rt_header_check");
    let arm = emitter.target.arch == Arch::AArch64;
    if arm {
        emit_scan_aarch64(emitter);
    } else {
        emit_scan_x86_64(emitter);
    }
    let result = abi::int_result_reg(emitter);
    let (pointer, length) = if arm { ("x1", "x2") } else { ("rdi", "rsi") };
    for (label, message) in [
        ("__rt_header_check_newline", "_diag_header_newline"),
        ("__rt_header_check_nul", "_diag_header_nul"),
    ] {
        emitter.label(label);
        abi::emit_symbol_address(emitter, pointer, message);
        abi::emit_load_int_immediate(emitter, length, text_len(message));
        abi::emit_call_label(emitter, "__rt_diag_warning");
        abi::emit_load_int_immediate(emitter, result, 0);
        abi::emit_jump(emitter, "__rt_header_check_done");
    }
    emitter.label("__rt_header_check_valid");
    abi::emit_load_int_immediate(emitter, result, 1);
    emitter.label("__rt_header_check_done");
    if arm {
        emitter.instruction("ldp x29, x30, [sp], #16");                         // restore native linkage
    } else {
        emitter.instruction("pop rbp");                                         // restore the caller frame
    }
    abi::emit_return(emitter);
}

/// Scans the line in `x0`/`x1` and branches to the verdict's label.
fn emit_scan_aarch64(emitter: &mut Emitter) {
    emitter.instruction("stp x29, x30, [sp, #-16]!");                           // retain the caller across a possible warning
    emitter.instruction("mov x29, sp");                                         // establish aligned native linkage
    emitter.comment("PHP drops trailing whitespace before it looks at the line");
    emitter.label("__rt_header_check_trim");
    emitter.instruction("cbz x1, __rt_header_check_valid");                     // nothing but whitespace is left to refuse
    emitter.instruction("sub x9, x1, #1");                                      // index the last remaining byte
    emitter.instruction("ldrb w10, [x0, x9]");                                  // read that byte
    emitter.instruction("cmp w10, #32");                                        // is it a space?
    emitter.instruction("b.eq __rt_header_check_drop");                         // drop a trailing space
    emitter.instruction("sub w11, w10, #9");                                    // rebase the tab to carriage-return range at zero
    emitter.instruction("cmp w11, #4");                                         // is it one of the five whitespace controls?
    emitter.instruction("b.hi __rt_header_check_begin");                        // the line ends at its last visible byte
    emitter.label("__rt_header_check_drop");
    emitter.instruction("mov x1, x9");                                          // shorten the line by one byte
    emitter.instruction("b __rt_header_check_trim");                            // look at the new last byte
    emitter.label("__rt_header_check_begin");
    emitter.instruction("mov x9, #0");                                          // scan from the first byte
    emitter.label("__rt_header_check_scan");
    emitter.instruction("cmp x9, x1");                                          // has every byte been accepted?
    emitter.instruction("b.hs __rt_header_check_valid");                        // the line holds one header
    emitter.instruction("ldrb w10, [x0, x9]");                                  // read the next byte
    emitter.instruction("cmp w10, #10");                                        // is it a line feed?
    emitter.instruction("b.eq __rt_header_check_newline");                      // a second line would inject a header
    emitter.instruction("cmp w10, #13");                                        // is it a carriage return?
    emitter.instruction("b.eq __rt_header_check_newline");                      // a second line would inject a header
    emitter.instruction("cbz w10, __rt_header_check_nul");                      // a NUL byte would cut the line short
    emitter.instruction("add x9, x9, #1");                                      // move past the accepted byte
    emitter.instruction("b __rt_header_check_scan");                            // examine the rest of the line
}

/// Scans the line in `rdi`/`rsi` and branches to the verdict's label.
fn emit_scan_x86_64(emitter: &mut Emitter) {
    emitter.instruction("push rbp");                                            // retain the caller frame and align the stack
    emitter.instruction("mov rbp, rsp");                                        // establish native linkage
    emitter.comment("PHP drops trailing whitespace before it looks at the line");
    emitter.label("__rt_header_check_trim");
    emitter.instruction("test rsi, rsi");                                       // is any byte left?
    emitter.instruction("jz __rt_header_check_valid");                          // nothing but whitespace is left to refuse
    emitter.instruction("movzx eax, BYTE PTR [rdi + rsi - 1]");                 // read the last remaining byte
    emitter.instruction("cmp eax, 32");                                         // is it a space?
    emitter.instruction("je __rt_header_check_drop");                           // drop a trailing space
    emitter.instruction("sub eax, 9");                                          // rebase the tab to carriage-return range at zero
    emitter.instruction("cmp eax, 4");                                          // is it one of the five whitespace controls?
    emitter.instruction("ja __rt_header_check_begin");                          // the line ends at its last visible byte
    emitter.label("__rt_header_check_drop");
    emitter.instruction("dec rsi");                                             // shorten the line by one byte
    emitter.instruction("jmp __rt_header_check_trim");                          // look at the new last byte
    emitter.label("__rt_header_check_begin");
    emitter.instruction("xor ecx, ecx");                                        // scan from the first byte
    emitter.label("__rt_header_check_scan");
    emitter.instruction("cmp rcx, rsi");                                        // has every byte been accepted?
    emitter.instruction("jae __rt_header_check_valid");                         // the line holds one header
    emitter.instruction("movzx eax, BYTE PTR [rdi + rcx]");                     // read the next byte
    emitter.instruction("cmp eax, 10");                                         // is it a line feed?
    emitter.instruction("je __rt_header_check_newline");                        // a second line would inject a header
    emitter.instruction("cmp eax, 13");                                         // is it a carriage return?
    emitter.instruction("je __rt_header_check_newline");                        // a second line would inject a header
    emitter.instruction("test eax, eax");                                       // is it a NUL byte?
    emitter.instruction("jz __rt_header_check_nul");                            // a NUL byte would cut the line short
    emitter.instruction("inc rcx");                                             // move past the accepted byte
    emitter.instruction("jmp __rt_header_check_scan");                          // examine the rest of the line
}

/// Emits `__rt_header_status`: line pointer, line length and explicit status code in.
///
/// A status line sets its own code, 200 when it names none. A `Location` line sets 302 unless the
/// status already redirects or is 201. A nonzero explicit code then wins over the latter.
pub(super) fn emit_status(emitter: &mut Emitter) {
    let arm = emitter.target.arch == Arch::AArch64;
    let result = abi::int_result_reg(emitter);
    let scratch = abi::secondary_scratch_reg(emitter);
    emitter.blank();
    emitter.comment("--- runtime: header_status ---");
    emitter.label_global("__rt_header_status");
    abi::emit_frame_prologue(emitter, 48);
    for index in 0..3 {
        let argument = abi::int_arg_reg_name(emitter.target, index);
        abi::emit_store_to_sp(emitter, argument, index * 8);
    }
    emit_prefix_test(emitter, "_header_http_prefix", "__rt_header_status_field");
    if arm {
        emit_code_aarch64(emitter);
    } else {
        emit_code_x86_64(emitter);
    }
    let code = if arm { "x11" } else { "r10" };
    emitter.label("__rt_header_status_parsed");
    abi::emit_store_reg_to_symbol(emitter, code, CLI_STATUS, 0);
    abi::emit_jump(emitter, "__rt_header_status_done");
    emitter.label("__rt_header_status_default");
    abi::emit_load_int_immediate(emitter, code, 200);
    abi::emit_jump(emitter, "__rt_header_status_parsed");
    // -- an ordinary header: only Location implies a status --
    emitter.label("__rt_header_status_field");
    emit_prefix_test(emitter, "_header_location_name", "__rt_header_status_explicit");
    abi::emit_load_symbol_to_reg(emitter, result, CLI_STATUS, 0);
    if arm {
        emitter.instruction("cmp x0, #201");                                    // did the script answer that it created something?
        emitter.instruction("b.eq __rt_header_status_explicit");                // 201 carries a Location of its own
        emitter.instruction("sub x9, x0, #300");                                // rebase the redirect range at zero
        emitter.instruction("cmp x9, #99");                                     // does the status already redirect?
        emitter.instruction("b.ls __rt_header_status_explicit");                // keep the redirect the script chose
    } else {
        emitter.instruction("cmp rax, 201");                                    // did the script answer that it created something?
        emitter.instruction("je __rt_header_status_explicit");                  // 201 carries a Location of its own
        emitter.instruction("sub rax, 300");                                    // rebase the redirect range at zero
        emitter.instruction("cmp rax, 99");                                     // does the status already redirect?
        emitter.instruction("jbe __rt_header_status_explicit");                 // keep the redirect the script chose
    }
    abi::emit_load_int_immediate(emitter, result, 302);
    abi::emit_store_reg_to_symbol(emitter, result, CLI_STATUS, 0);
    emitter.label("__rt_header_status_explicit");
    abi::emit_load_temporary_stack_slot(emitter, scratch, 16);
    branch_if_zero(emitter, scratch, "__rt_header_status_done");
    abi::emit_store_reg_to_symbol(emitter, scratch, CLI_STATUS, 0);
    emitter.label("__rt_header_status_done");
    abi::emit_frame_restore(emitter, 48);
    abi::emit_return(emitter);
}

/// Branches to `otherwise` unless the line saved in the frame starts with the text at `symbol`,
/// ignoring ASCII case.
fn emit_prefix_test(emitter: &mut Emitter, symbol: &str, otherwise: &str) {
    let length = text_len(symbol);
    let result = abi::int_result_reg(emitter);
    abi::emit_load_temporary_stack_slot(emitter, result, 8);
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction(&format!("cmp x0, #{length}"));                     // is the line long enough to hold the prefix?
        emitter.instruction(&format!("b.lo {otherwise}"));                      // a shorter line cannot start with it
    } else {
        emitter.instruction(&format!("cmp rax, {length}"));                     // is the line long enough to hold the prefix?
        emitter.instruction(&format!("jb {otherwise}"));                        // a shorter line cannot start with it
    }
    abi::emit_load_temporary_stack_slot(emitter, abi::int_arg_reg_name(emitter.target, 0), 0);
    abi::emit_symbol_address(emitter, abi::int_arg_reg_name(emitter.target, 1), symbol);
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 2), length);
    emitter.bl_c("strncasecmp");
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction(&format!("cbnz w0, {otherwise}"));                  // the line starts differently
    } else {
        emitter.instruction("test eax, eax");                                   // did the comparison find a difference?
        emitter.instruction(&format!("jnz {otherwise}"));                       // the line starts differently
    }
}

/// Reads the code of the status line saved in the frame into `x11`.
fn emit_code_aarch64(emitter: &mut Emitter) {
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the status line
    emitter.instruction("ldr x1, [sp, #8]");                                    // reload its length
    emitter.instruction("mov x9, #5");                                          // start after the HTTP/ prefix
    emitter.label("__rt_header_status_version");
    emitter.instruction("cmp x9, x1");                                          // does the version run to the end of the line?
    emitter.instruction("b.hs __rt_header_status_default");                     // a line without a code means 200
    emitter.instruction("ldrb w10, [x0, x9]");                                  // read the next byte of the version
    emitter.instruction("add x9, x9, #1");                                      // move past it
    emitter.instruction("cmp w10, #32");                                        // does the version end here?
    emitter.instruction("b.ne __rt_header_status_version");                     // keep looking for the separator
    emitter.label("__rt_header_status_spaces");
    emitter.instruction("cmp x9, x1");                                          // is anything left after the separator?
    emitter.instruction("b.hs __rt_header_status_default");                     // a line without a code means 200
    emitter.instruction("ldrb w10, [x0, x9]");                                  // read the byte after the separator
    emitter.instruction("cmp w10, #32");                                        // is it another separator?
    emitter.instruction("b.ne __rt_header_status_number");                      // the code starts at the first other byte
    emitter.instruction("add x9, x9, #1");                                      // skip the extra separator
    emitter.instruction("b __rt_header_status_spaces");                         // keep looking for the code
    emitter.label("__rt_header_status_number");
    emitter.instruction("mov x11, #0");                                         // accumulate the code from zero
    emitter.instruction("mov x12, #10");                                        // decimal base
    emitter.label("__rt_header_status_digit");
    emitter.instruction("cmp x9, x1");                                          // is the line exhausted?
    emitter.instruction("b.hs __rt_header_status_parsed");                      // keep the digits read so far
    emitter.instruction("ldrb w10, [x0, x9]");                                  // read one digit candidate
    emitter.instruction("sub w10, w10, #48");                                   // rebase the digit zero
    emitter.instruction("cmp w10, #9");                                         // is it a decimal digit?
    emitter.instruction("b.hi __rt_header_status_parsed");                      // the code ends at the first other byte
    emitter.instruction("madd x11, x11, x12, x10");                             // append the digit
    emitter.instruction("add x9, x9, #1");                                      // move past it
    emitter.instruction("b __rt_header_status_digit");                          // read the next digit
}

/// Reads the code of the status line saved in the frame into `r10`.
fn emit_code_x86_64(emitter: &mut Emitter) {
    emitter.instruction("mov rdi, QWORD PTR [rsp]");                            // reload the status line
    emitter.instruction("mov rsi, QWORD PTR [rsp + 8]");                        // reload its length
    emitter.instruction("mov ecx, 5");                                          // start after the HTTP/ prefix
    emitter.label("__rt_header_status_version");
    emitter.instruction("cmp rcx, rsi");                                        // does the version run to the end of the line?
    emitter.instruction("jae __rt_header_status_default");                      // a line without a code means 200
    emitter.instruction("movzx eax, BYTE PTR [rdi + rcx]");                     // read the next byte of the version
    emitter.instruction("inc rcx");                                             // move past it
    emitter.instruction("cmp eax, 32");                                         // does the version end here?
    emitter.instruction("jne __rt_header_status_version");                      // keep looking for the separator
    emitter.label("__rt_header_status_spaces");
    emitter.instruction("cmp rcx, rsi");                                        // is anything left after the separator?
    emitter.instruction("jae __rt_header_status_default");                      // a line without a code means 200
    emitter.instruction("movzx eax, BYTE PTR [rdi + rcx]");                     // read the byte after the separator
    emitter.instruction("cmp eax, 32");                                         // is it another separator?
    emitter.instruction("jne __rt_header_status_number");                       // the code starts at the first other byte
    emitter.instruction("inc rcx");                                             // skip the extra separator
    emitter.instruction("jmp __rt_header_status_spaces");                       // keep looking for the code
    emitter.label("__rt_header_status_number");
    emitter.instruction("xor r10d, r10d");                                      // accumulate the code from zero
    emitter.label("__rt_header_status_digit");
    emitter.instruction("cmp rcx, rsi");                                        // is the line exhausted?
    emitter.instruction("jae __rt_header_status_parsed");                       // keep the digits read so far
    emitter.instruction("movzx eax, BYTE PTR [rdi + rcx]");                     // read one digit candidate
    emitter.instruction("sub eax, 48");                                         // rebase the digit zero
    emitter.instruction("cmp eax, 9");                                          // is it a decimal digit?
    emitter.instruction("ja __rt_header_status_parsed");                        // the code ends at the first other byte
    emitter.instruction("imul r10, r10, 10");                                   // make room for the digit
    emitter.instruction("add r10, rax");                                        // append the digit
    emitter.instruction("inc rcx");                                             // move past it
    emitter.instruction("jmp __rt_header_status_digit");                        // read the next digit
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every target emits both helpers with every text they name.
    #[test]
    fn header_line_helpers_cover_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_check(&mut emitter);
            emit_status(&mut emitter);
            let output = emitter.output();
            for symbol in ["__rt_header_check:", "__rt_header_status:", CLI_STATUS, "strncasecmp"] {
                assert!(output.contains(symbol), "{name}: {symbol}");
            }
            for (symbol, _) in TEXTS {
                assert!(output.contains(symbol), "{name}: {symbol}");
            }
        }
    }
}
