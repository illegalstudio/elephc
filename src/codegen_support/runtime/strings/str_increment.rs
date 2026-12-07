//! Purpose:
//! Emits the `__rt_str_increment` and `__rt_str_decrement` runtime helpers for the PHP 8.3
//! `str_increment` and `str_decrement` builtins.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::strings`.
//!
//! Key details:
//! - The source arrives in `x1`/`x2` (AArch64) or `rax`/`rdx` (x86_64) and the result leaves
//!   in the same pair. A status leaves in `x0` / `rcx`: 0 success, 1 empty string, 2 a byte
//!   that is not ASCII alphanumeric, 3 (decrement only) out of decrement range. The backend
//!   lowering turns 1 to 3 into PHP's `ValueError`s, so the helpers never unwind.
//! - Both find the pivot first: the rightmost byte that does not wrap (`z`, `Z`, `9` when
//!   incrementing; `a`, `A`, `0` when decrementing). Bytes left of the pivot are copied, the
//!   pivot moves by one, bytes right of it wrap. That fixes the result length before the
//!   reservation, so the result always starts at the reserved pointer.
//! - Incrementing with no pivot grows the string by one byte: `1` before a wrapped digit,
//!   otherwise the wrapped first letter again (`zz` becomes `aaa`, `Zz` becomes `AAa`).
//! - Decrementing drops the first byte when no pivot exists or when the pivot is a leading
//!   `1` of a longer string (`10` becomes `9`, `a0` becomes `9`); a single-byte string with
//!   no pivot (`a`, `A`) and any string starting with `0` are out of range.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits `__rt_str_increment` and `__rt_str_decrement` for the active target.
pub fn emit_str_increment(emitter: &mut Emitter) {
    for decrement in [false, true] {
        if emitter.target.arch == Arch::X86_64 {
            emit_linux_x86_64(emitter, decrement);
        } else {
            emit_aarch64(emitter, decrement);
        }
    }
}

/// The per-direction constants of the shared emitters.
struct Direction {
    /// Runtime symbol, also the prefix of every local label.
    symbol: &'static str,
    /// The three bytes that wrap instead of moving: lowercase, uppercase, digit.
    wrapping: [u8; 3],
    /// What a wrapping digit becomes.
    wrapped_digit: u8,
    /// Mnemonic that moves the pivot byte by one.
    step: &'static str,
    /// Mnemonic that wraps a letter by 25 positions.
    wrap_letter: &'static str,
}

/// Returns the constants for one direction.
fn direction(decrement: bool) -> Direction {
    if decrement {
        Direction { symbol: "__rt_str_decrement", wrapping: [97, 65, 48], wrapped_digit: 57, step: "sub", wrap_letter: "add" }
    } else {
        Direction { symbol: "__rt_str_increment", wrapping: [122, 90, 57], wrapped_digit: 48, step: "add", wrap_letter: "sub" }
    }
}

/// Emits one AArch64 helper.
///
/// Registers: `x1`/`x2` = source, `x12` = pivot index or -1, `x13` = leading bytes dropped
/// (decrement), `x9`/`x10` = destination cursor and start, `x14` = copy index, `w11` = byte.
fn emit_aarch64(e: &mut Emitter, decrement: bool) {
    let d = direction(decrement);
    let s = d.symbol;
    let digit = d.wrapping[2];
    e.blank();
    e.comment(&format!("--- runtime: {} ---", &s[5..]));
    e.label_global(s);

    // -- validate: non-empty and ASCII alphanumeric --
    e.instruction(&format!("cbz x2, {s}_empty"));                               // an empty string is a ValueError
    e.instruction("mov x9, #0");                                                // validation index
    e.label(&format!("{s}_validate"));
    e.instruction("cmp x9, x2");                                                // was every byte validated?
    e.instruction(&format!("b.hs {s}_validated"));                              // the string is alphanumeric
    e.instruction("ldrb w10, [x1, x9]");                                        // load the next byte
    e.instruction("sub w11, w10, #48");                                         // distance from the digit zero
    e.instruction("cmp w11, #9");                                               // is it a digit?
    e.instruction(&format!("b.ls {s}_validate_next"));                          // digits are accepted
    e.instruction("orr w11, w10, #0x20");                                       // fold ASCII letters to lowercase
    e.instruction("sub w11, w11, #97");                                         // distance from the letter a
    e.instruction("cmp w11, #25");                                              // is it a letter?
    e.instruction(&format!("b.hi {s}_invalid"));                                // anything else is a ValueError
    e.label(&format!("{s}_validate_next"));
    e.instruction("add x9, x9, #1");                                            // advance the validation index
    e.instruction(&format!("b {s}_validate"));                                  // validate the next byte
    e.label(&format!("{s}_validated"));
    if decrement {
        e.instruction("ldrb w10, [x1]");                                        // load the first byte
        e.instruction("cmp w10, #48");                                          // does the string start with a zero?
        e.instruction(&format!("b.eq {s}_range"));                              // a leading zero cannot be decremented
    }

    // -- find the pivot: the rightmost byte that does not wrap --
    e.instruction("sub x12, x2, #1");                                           // start at the last byte
    e.label(&format!("{s}_pivot"));
    e.instruction("ldrb w10, [x1, x12]");                                       // load the candidate byte
    e.instruction(&format!("cmp w10, #{}", d.wrapping[0]));                     // does the lowercase letter wrap?
    e.instruction(&format!("b.eq {s}_pivot_next"));                             // keep looking to the left
    e.instruction(&format!("cmp w10, #{}", d.wrapping[1]));                     // does the uppercase letter wrap?
    e.instruction(&format!("b.eq {s}_pivot_next"));                             // keep looking to the left
    e.instruction(&format!("cmp w10, #{digit}"));                               // does the digit wrap?
    e.instruction(&format!("b.ne {s}_pivot_found"));                            // this byte absorbs the step
    e.label(&format!("{s}_pivot_next"));
    e.instruction("sub x12, x12, #1");                                          // move one byte to the left
    e.instruction("cmn x12, #1");                                               // did the search run off the start?
    e.instruction(&format!("b.ne {s}_pivot"));                                  // no: inspect the next candidate
    e.label(&format!("{s}_pivot_found"));

    if decrement {
        // -- decide whether the first byte is dropped --
        e.instruction("mov x13, #0");                                           // keep the first byte by default
        e.instruction("cmn x12, #1");                                           // is there a pivot at all?
        e.instruction(&format!("b.ne {s}_leading_one"));                        // yes: only a leading 1 can vanish
        e.instruction("cmp x2, #1");                                            // a single wrapping byte has nothing below it
        e.instruction(&format!("b.eq {s}_range"));                              // out of decrement range
        e.instruction("mov x13, #1");                                           // the borrow consumes the first byte
        e.instruction(&format!("b {s}_reserve"));                               // the layout is decided
        e.label(&format!("{s}_leading_one"));
        e.instruction(&format!("cbnz x12, {s}_reserve"));                       // a pivot past the first byte keeps the length
        e.instruction("ldrb w10, [x1]");                                        // load the pivot, which is the first byte
        e.instruction("cmp w10, #49");                                          // would it become a leading zero?
        e.instruction(&format!("b.ne {s}_reserve"));                            // no: the length is kept
        e.instruction("cmp x2, #1");                                            // a lone 1 decrements to 0
        e.instruction(&format!("b.eq {s}_reserve"));                            // and keeps its only byte
        e.instruction("mov x13, #1");                                           // drop the leading zero
        e.label(&format!("{s}_reserve"));
    }

    // -- reserve the result --
    e.instruction("sub sp, sp, #48");                                           // allocate the helper frame
    e.instruction("stp x29, x30, [sp, #32]");                                   // save the frame pointer and return address
    e.instruction("add x29, sp, #32");                                          // establish the helper frame pointer
    e.instruction("stp x1, x2, [sp]");                                          // save the source across the reservation
    if decrement {
        e.instruction("stp x12, x13, [sp, #16]");                               // save the pivot and the drop count
        e.instruction("mov x0, x2");                                            // the result is never longer than the source
    } else {
        e.instruction("str x12, [sp, #16]");                                    // save the pivot
        e.instruction("add x0, x2, #1");                                        // room for one extra leading byte
    }
    e.instruction("bl __rt_concat_reserve");                                    // reserve scratch or heap storage for the result
    e.instruction("mov x9, x0");                                                // destination cursor
    e.instruction("mov x10, x0");                                               // result start
    e.instruction("ldp x1, x2, [sp]");                                          // reload the source
    if decrement {
        e.instruction("ldp x12, x13, [sp, #16]");                               // reload the pivot and the drop count
        e.instruction("mov x14, x13");                                          // skip the dropped first byte
    } else {
        e.instruction("ldr x12, [sp, #16]");                                    // reload the pivot
        e.instruction("mov x14, #0");                                           // copy from the first byte
        e.instruction("cmn x12, #1");                                           // did every byte wrap?
        e.instruction(&format!("b.ne {s}_copy"));                               // no: the length is kept
        e.instruction("ldrb w11, [x1]");                                        // load the first source byte
        e.instruction("mov w13, #49");                                          // a wrapped digit is led by a 1
        e.instruction("cmp w11, #57");                                          // is the first byte a 9?
        e.instruction(&format!("b.eq {s}_lead"));                               // yes: prepend the 1
        e.instruction("sub w13, w11, #25");                                     // otherwise repeat the wrapped first letter
        e.label(&format!("{s}_lead"));
        e.instruction("strb w13, [x9], #1");                                    // write the extra leading byte
    }

    // -- copy left of the pivot, step the pivot, wrap right of it --
    e.label(&format!("{s}_copy"));
    e.instruction("cmp x14, x2");                                               // was every source byte handled?
    e.instruction(&format!("b.hs {s}_done"));                                   // publish the result
    e.instruction("ldrb w11, [x1, x14]");                                       // load the source byte
    e.instruction("cmp x14, x12");                                              // where is it relative to the pivot?
    e.instruction(&format!("b.lt {s}_store"));                                  // left of the pivot: unchanged
    e.instruction(&format!("b.eq {s}_step"));                                   // the pivot moves by one
    e.instruction(&format!("cmp w11, #{digit}"));                               // right of the pivot: is it the wrapping digit?
    e.instruction(&format!("b.ne {s}_wrap_letter"));                            // letters wrap by 25 positions
    e.instruction(&format!("mov w11, #{}", d.wrapped_digit));                   // the digit wraps around
    e.instruction(&format!("b {s}_store"));                                     // write it
    e.label(&format!("{s}_wrap_letter"));
    e.instruction(&format!("{} w11, w11, #25", d.wrap_letter));                 // wrap the letter to the other end of its range
    e.instruction(&format!("b {s}_store"));                                     // write it
    e.label(&format!("{s}_step"));
    e.instruction(&format!("{} w11, w11, #1", d.step));                         // move the pivot byte by one
    e.label(&format!("{s}_store"));
    e.instruction("strb w11, [x9], #1");                                        // write the result byte
    e.instruction("add x14, x14, #1");                                          // advance the copy index
    e.instruction(&format!("b {s}_copy"));                                      // handle the next byte

    e.label(&format!("{s}_done"));
    e.instruction("mov x1, x10");                                               // result pointer
    e.instruction("sub x2, x9, x10");                                           // result length
    e.instruction("bl __rt_concat_publish");                                    // advance the scratch offset for a scratch-backed result
    e.instruction("ldp x29, x30, [sp, #32]");                                   // restore the frame pointer and return address
    e.instruction("add sp, sp, #48");                                           // release the helper frame
    e.instruction("mov x0, #0");                                                // report success
    e.instruction("ret");                                                       // return the stepped string
    e.label(&format!("{s}_empty"));
    e.instruction("mov x0, #1");                                                // report the empty string
    e.instruction("ret");                                                       // let the caller raise the ValueError
    e.label(&format!("{s}_invalid"));
    e.instruction("mov x0, #2");                                                // report the non-alphanumeric byte
    e.instruction("ret");                                                       // let the caller raise the ValueError
    if decrement {
        e.label(&format!("{s}_range"));
        e.instruction("mov x0, #3");                                            // report the out-of-range string
        e.instruction("ret");                                                   // let the caller raise the ValueError
    }
}

/// Emits one x86_64 SysV helper.
///
/// Registers before the reservation: `rax`/`rdx` = source, `r11` = pivot index or -1,
/// `r8` = leading bytes dropped (decrement). After it: `rsi`/`rdi` = source pointer and
/// length, `r9`/`r10` = destination cursor and start, `r8` = copy index, `ecx` = byte.
fn emit_linux_x86_64(e: &mut Emitter, decrement: bool) {
    let d = direction(decrement);
    let s = d.symbol;
    let x = "_linux_x86_64";
    let digit = d.wrapping[2];
    e.blank();
    e.comment(&format!("--- runtime: {} ---", &s[5..]));
    e.label_global(s);

    // -- validate: non-empty and ASCII alphanumeric --
    e.instruction("test rdx, rdx");                                             // is the string empty?
    e.instruction(&format!("jz {s}_empty{x}"));                                 // an empty string is a ValueError
    e.instruction("xor r9d, r9d");                                              // validation index
    e.label(&format!("{s}_validate{x}"));
    e.instruction("cmp r9, rdx");                                               // was every byte validated?
    e.instruction(&format!("jae {s}_validated{x}"));                            // the string is alphanumeric
    e.instruction("movzx ecx, BYTE PTR [rax + r9]");                            // load the next byte
    e.instruction("lea r10d, [rcx - 48]");                                      // distance from the digit zero
    e.instruction("cmp r10d, 9");                                               // is it a digit?
    e.instruction(&format!("jbe {s}_validate_next{x}"));                        // digits are accepted
    e.instruction("or ecx, 0x20");                                              // fold ASCII letters to lowercase
    e.instruction("sub ecx, 97");                                               // distance from the letter a
    e.instruction("cmp ecx, 25");                                               // is it a letter?
    e.instruction(&format!("ja {s}_invalid{x}"));                               // anything else is a ValueError
    e.label(&format!("{s}_validate_next{x}"));
    e.instruction("add r9, 1");                                                 // advance the validation index
    e.instruction(&format!("jmp {s}_validate{x}"));                             // validate the next byte
    e.label(&format!("{s}_validated{x}"));
    if decrement {
        e.instruction("cmp BYTE PTR [rax], 48");                                // does the string start with a zero?
        e.instruction(&format!("je {s}_range{x}"));                             // a leading zero cannot be decremented
    }

    // -- find the pivot: the rightmost byte that does not wrap --
    e.instruction("lea r11, [rdx - 1]");                                        // start at the last byte
    e.label(&format!("{s}_pivot{x}"));
    e.instruction("movzx ecx, BYTE PTR [rax + r11]");                           // load the candidate byte
    e.instruction(&format!("cmp ecx, {}", d.wrapping[0]));                      // does the lowercase letter wrap?
    e.instruction(&format!("je {s}_pivot_next{x}"));                            // keep looking to the left
    e.instruction(&format!("cmp ecx, {}", d.wrapping[1]));                      // does the uppercase letter wrap?
    e.instruction(&format!("je {s}_pivot_next{x}"));                            // keep looking to the left
    e.instruction(&format!("cmp ecx, {digit}"));                                // does the digit wrap?
    e.instruction(&format!("jne {s}_pivot_found{x}"));                          // this byte absorbs the step
    e.label(&format!("{s}_pivot_next{x}"));
    e.instruction("sub r11, 1");                                                // move one byte to the left
    e.instruction(&format!("jns {s}_pivot{x}"));                                // still inside the string: inspect the next candidate
    e.label(&format!("{s}_pivot_found{x}"));

    e.instruction("xor r8d, r8d");                                              // keep the first byte by default
    if decrement {
        // -- decide whether the first byte is dropped --
        e.instruction("cmp r11, -1");                                           // is there a pivot at all?
        e.instruction(&format!("jne {s}_leading_one{x}"));                      // yes: only a leading 1 can vanish
        e.instruction("cmp rdx, 1");                                            // a single wrapping byte has nothing below it
        e.instruction(&format!("je {s}_range{x}"));                             // out of decrement range
        e.instruction("mov r8d, 1");                                            // the borrow consumes the first byte
        e.instruction(&format!("jmp {s}_reserve{x}"));                          // the layout is decided
        e.label(&format!("{s}_leading_one{x}"));
        e.instruction("test r11, r11");                                         // is the pivot the first byte?
        e.instruction(&format!("jnz {s}_reserve{x}"));                          // a pivot past the first byte keeps the length
        e.instruction("cmp BYTE PTR [rax], 49");                                // would it become a leading zero?
        e.instruction(&format!("jne {s}_reserve{x}"));                          // no: the length is kept
        e.instruction("cmp rdx, 1");                                            // a lone 1 decrements to 0
        e.instruction(&format!("je {s}_reserve{x}"));                           // and keeps its only byte
        e.instruction("mov r8d, 1");                                            // drop the leading zero
        e.label(&format!("{s}_reserve{x}"));
    }

    // -- reserve the result --
    e.instruction("push rbp");                                                  // preserve the caller frame pointer
    e.instruction("mov rbp, rsp");                                              // establish the helper frame
    e.instruction("sub rsp, 32");                                               // reserve aligned spill slots
    e.instruction("mov QWORD PTR [rbp - 8], rax");                              // save the source pointer across the reservation
    e.instruction("mov QWORD PTR [rbp - 16], rdx");                             // save the source length across the reservation
    e.instruction("mov QWORD PTR [rbp - 24], r11");                             // save the pivot
    e.instruction("mov QWORD PTR [rbp - 32], r8");                              // save the drop count
    if decrement {
        e.instruction("mov rax, rdx");                                          // the result is never longer than the source
    } else {
        e.instruction("lea rax, [rdx + 1]");                                    // room for one extra leading byte
    }
    e.instruction("call __rt_concat_reserve");                                  // reserve scratch or heap storage for the result
    e.instruction("mov r9, rax");                                               // destination cursor
    e.instruction("mov r10, rax");                                              // result start
    e.instruction("mov rsi, QWORD PTR [rbp - 8]");                              // reload the source pointer
    e.instruction("mov rdi, QWORD PTR [rbp - 16]");                             // reload the source length
    e.instruction("mov r11, QWORD PTR [rbp - 24]");                             // reload the pivot
    e.instruction("mov r8, QWORD PTR [rbp - 32]");                              // copy index, past a dropped first byte
    if !decrement {
        e.instruction("cmp r11, -1");                                           // did every byte wrap?
        e.instruction(&format!("jne {s}_copy{x}"));                             // no: the length is kept
        e.instruction("movzx ecx, BYTE PTR [rsi]");                             // load the first source byte
        e.instruction("mov edx, 49");                                           // a wrapped digit is led by a 1
        e.instruction("cmp ecx, 57");                                           // is the first byte a 9?
        e.instruction(&format!("je {s}_lead{x}"));                              // yes: prepend the 1
        e.instruction("lea edx, [rcx - 25]");                                   // otherwise repeat the wrapped first letter
        e.label(&format!("{s}_lead{x}"));
        e.instruction("mov BYTE PTR [r9], dl");                                 // write the extra leading byte
        e.instruction("add r9, 1");                                             // advance the destination cursor
    }

    // -- copy left of the pivot, step the pivot, wrap right of it --
    e.label(&format!("{s}_copy{x}"));
    e.instruction("cmp r8, rdi");                                               // was every source byte handled?
    e.instruction(&format!("jae {s}_done{x}"));                                 // publish the result
    e.instruction("movzx ecx, BYTE PTR [rsi + r8]");                            // load the source byte
    e.instruction("cmp r8, r11");                                               // where is it relative to the pivot?
    e.instruction(&format!("jl {s}_store{x}"));                                 // left of the pivot: unchanged
    e.instruction(&format!("je {s}_step{x}"));                                  // the pivot moves by one
    e.instruction(&format!("cmp ecx, {digit}"));                                // right of the pivot: is it the wrapping digit?
    e.instruction(&format!("jne {s}_wrap_letter{x}"));                          // letters wrap by 25 positions
    e.instruction(&format!("mov ecx, {}", d.wrapped_digit));                    // the digit wraps around
    e.instruction(&format!("jmp {s}_store{x}"));                                // write it
    e.label(&format!("{s}_wrap_letter{x}"));
    e.instruction(&format!("{} ecx, 25", d.wrap_letter));                       // wrap the letter to the other end of its range
    e.instruction(&format!("jmp {s}_store{x}"));                                // write it
    e.label(&format!("{s}_step{x}"));
    e.instruction(&format!("{} ecx, 1", d.step));                               // move the pivot byte by one
    e.label(&format!("{s}_store{x}"));
    e.instruction("mov BYTE PTR [r9], cl");                                     // write the result byte
    e.instruction("add r9, 1");                                                 // advance the destination cursor
    e.instruction("add r8, 1");                                                 // advance the copy index
    e.instruction(&format!("jmp {s}_copy{x}"));                                 // handle the next byte

    e.label(&format!("{s}_done{x}"));
    e.instruction("mov rax, r10");                                              // result pointer
    e.instruction("mov rdx, r9");                                               // copy the destination cursor
    e.instruction("sub rdx, r10");                                              // result length
    e.instruction("call __rt_concat_publish");                                  // advance the scratch offset for a scratch-backed result
    e.instruction("add rsp, 32");                                               // release the spill slots
    e.instruction("pop rbp");                                                   // restore the caller frame pointer
    e.instruction("xor ecx, ecx");                                              // report success
    e.instruction("ret");                                                       // return the stepped string
    e.label(&format!("{s}_empty{x}"));
    e.instruction("mov ecx, 1");                                                // report the empty string
    e.instruction("ret");                                                       // let the caller raise the ValueError
    e.label(&format!("{s}_invalid{x}"));
    e.instruction("mov ecx, 2");                                                // report the non-alphanumeric byte
    e.instruction("ret");                                                       // let the caller raise the ValueError
    if decrement {
        e.label(&format!("{s}_range{x}"));
        e.instruction("mov ecx, 3");                                            // report the out-of-range string
        e.instruction("ret");                                                   // let the caller raise the ValueError
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies both targets emit both helpers and only the decrement reports status 3.
    #[test]
    fn str_increment_and_decrement_are_emitted_on_all_targets() {
        for name in ["macos-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_str_increment(&mut emitter);
            let assembly = emitter.output();
            assert!(assembly.contains("__rt_str_increment_copy"), "{name}: {assembly}");
            assert!(assembly.contains("__rt_str_decrement_range"), "{name}: {assembly}");
            assert!(!assembly.contains("__rt_str_increment_range"), "{name}: {assembly}");
        }
    }
}
