//! Purpose:
//! Emits the `__rt_abs_mixed` runtime helper assembly that computes PHP `abs()` on a boxed
//! Mixed value while preserving int-vs-float result typing.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - Mirrors the `mixed_numeric_binops` pattern: unbox the payload (`__rt_mixed_unbox`),
//!   branch on the runtime tag, apply the integer or floating-point absolute value, then
//!   rebox via `__rt_mixed_from_value`. PHP keeps `abs(int)` integer and `abs(float)` float.
//! - Strings follow PHP's `int|float` parameter coercion, not an int cast: `__rt_str_numeric_value`
//!   classifies the spelling exactly like php-src — an integral in-range numeric string boxes
//!   back as `int` (`abs("3")` is `int(3)`), any other numeric spelling becomes `float`
//!   (`abs("-3.5")` is `float(3.5)`), and a non-numeric string raises the `TypeError` php-src's
//!   ZPP would raise (#3138).
//! - Bool payloads widen to their 0/1 integer; other tags keep the legacy
//!   `__rt_mixed_cast_int` fallback.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::data::ABS_NON_NUMERIC_STRING_MSG;
use crate::codegen_support::runtime::exceptions::static_throw::emit_throw_static_exception;

/// Emits the `__rt_abs_mixed` runtime helper.
///
/// Input: the boxed Mixed pointer in the integer result register (`x0` / `rax`).
/// Output: a freshly boxed Mixed pointer (int- or float-tagged) in the same register.
/// Dispatches to the x86_64 variant on Linux/x86_64; otherwise emits the ARM64 variant.
pub fn emit_mixed_abs(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_mixed_abs_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: abs_mixed ---");
    emitter.label_global("__rt_abs_mixed");
    emitter.instruction("sub sp, sp, #32");                                     // frame: saved boxed pointer plus alignment padding
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address across nested helper calls
    emitter.instruction("add x29, sp, #16");                                    // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the original boxed pointer for the coercion fallback
    emitter.instruction("bl __rt_mixed_unbox");                                 // x0 = runtime tag, x1 = value_lo, x2 = value_hi
    emitter.instruction("cmp x0, #2");                                          // does the payload hold a float?
    emitter.instruction("b.eq __rt_abs_mixed_float");                           // floats clear the IEEE-754 sign bit and stay float-typed
    emitter.instruction("cmp x0, #0");                                          // does the payload already hold an integer?
    emitter.instruction("b.eq __rt_abs_mixed_int");                             // ints use their unboxed payload directly
    emitter.instruction("cmp x0, #1");                                          // does the payload hold a string?
    emitter.instruction("b.eq __rt_abs_mixed_string");                          // strings coerce through the int|float parameter rules below
    emitter.instruction("cmp x0, #3");                                          // does the payload hold a bool?
    emitter.instruction("b.eq __rt_abs_mixed_int");                             // bools widen to their 0/1 integer payload
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the original boxed pointer for the legacy coercion fallback
    emitter.instruction("bl __rt_mixed_cast_int");                              // null and remaining payloads keep the integer-cast behavior
    emitter.instruction("mov x1, x0");                                          // move the coerced integer into the absolute-value input register
    emitter.instruction("b __rt_abs_mixed_int");                                // the coerced integer joins the shared int tail

    emitter.label("__rt_abs_mixed_string");
    emitter.instruction("mov x0, x1");                                          // pass the unboxed string pointer as the classifier's first argument
    emitter.instruction("mov x1, x2");                                          // pass the unboxed string length as the classifier's second argument
    emitter.instruction("bl __rt_str_numeric_value");                           // x0 = int/float tag, x1 = value, x2 = status (0 = whole-string numeric)
    emitter.instruction("cbnz x2, __rt_abs_mixed_string_type_error");           // a non-numeric string raises TypeError like php-src's ZPP
    emitter.instruction("cmp x0, #0");                                          // did the classifier pick the integer member?
    emitter.instruction("b.eq __rt_abs_mixed_int");                             // an integral in-range spelling keeps the int result path
    emitter.instruction("b __rt_abs_mixed_float");                              // any other numeric spelling keeps the float result path

    emitter.label("__rt_abs_mixed_string_type_error");
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address before throwing
    emitter.instruction("add sp, sp, #32");                                     // release the helper frame before throwing
    emit_throw_static_exception(
        emitter,
        "_spl_type_error_class_id",
        "_abs_non_numeric_string_msg",
        ABS_NON_NUMERIC_STRING_MSG.len(),
    );

    emitter.label("__rt_abs_mixed_int");
    emitter.instruction("cmp x1, #0");                                          // compare the integer payload against zero
    emitter.instruction("cneg x1, x1, lt");                                     // negate the integer only when it was negative
    emitter.instruction("tbnz x1, #63, __rt_abs_mixed_int_overflow");           // only PHP_INT_MIN stays negative: PHP promotes that one to float
    emitter.instruction("mov x0, #0");                                          // runtime tag 0 = integer
    emitter.instruction("mov x2, #0");                                          // integer payloads do not use a high word
    emitter.instruction("bl __rt_mixed_from_value");                            // box the integer absolute value into a Mixed cell
    emitter.instruction("b __rt_abs_mixed_done");                               // return the boxed integer result

    emitter.label("__rt_abs_mixed_int_overflow");
    emitter.instruction("movz x1, #0x43e0, lsl #48");                           // 9223372036854775808.0 (2^63) as IEEE-754 bits
    emitter.instruction("mov x0, #2");                                          // runtime tag 2 = float
    emitter.instruction("mov x2, #0");                                          // float payloads do not use a high word
    emitter.instruction("bl __rt_mixed_from_value");                            // box abs(PHP_INT_MIN) as the promoted float like PHP
    emitter.instruction("b __rt_abs_mixed_done");                               // return the boxed float result

    emitter.label("__rt_abs_mixed_float");
    emitter.instruction("fmov d0, x1");                                         // move the unboxed float bits into the FP register file
    emitter.instruction("fabs d0, d0");                                         // take the floating-point absolute value
    emitter.instruction("fmov x1, d0");                                         // move the absolute-value bits back for boxing
    emitter.instruction("mov x0, #2");                                          // runtime tag 2 = float
    emitter.instruction("mov x2, #0");                                          // float payloads do not use a high word
    emitter.instruction("bl __rt_mixed_from_value");                            // box the float absolute value into a Mixed cell

    emitter.label("__rt_abs_mixed_done");
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return the boxed Mixed absolute value
}

/// Dispatches to the architecture-specific `__rt_abs_str` emitter.
pub fn emit_abs_str(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_abs_str_linux_x86_64(emitter);
        return;
    }
    emit_abs_str_aarch64(emitter);
}

/// Emits the AArch64 `__rt_abs_str` helper for `abs()` on a string-typed operand.
///
/// Input: the string in the string-result registers (`x1` = pointer, `x2` = length).
/// Output: a freshly boxed Mixed pointer in `x0`, like `__rt_abs_mixed`.
///
/// The string is classified with `__rt_str_numeric_value` (PHP's `int|float` verdict:
/// integral in-range spellings become int, other numeric spellings float). The int/float
/// tails are duplicated here rather than shared with `__rt_abs_mixed`: cross-helper branches
/// to internal labels would be stripped under macOS `-dead_strip`
/// (`test_macos_dead_strip_no_cross_atom_internal_refs`). A non-numeric string
/// raises the `TypeError` php-src's ZPP would raise. No intermediate box is allocated,
/// so the throw path releases nothing but the exception itself (#3138).
fn emit_abs_str_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: abs_str ---");
    emitter.label_global("__rt_abs_str");
    emitter.instruction("sub sp, sp, #32");                                     // frame with one saved-pointer slot, keeping calls 16-byte aligned
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // establish the helper frame pointer
    emitter.instruction("mov x0, x1");                                          // pass the string pointer as the classifier's first argument
    emitter.instruction("mov x1, x2");                                          // pass the string length as the classifier's second argument
    emitter.instruction("bl __rt_str_numeric_value");                           // x0 = int/float tag, x1 = value, x2 = status
    emitter.instruction("cbnz x2, __rt_abs_str_type_error");                    // not a whole-string numeric spelling: TypeError like ZPP
    emitter.instruction("cmp x0, #0");                                          // classifier verdict: 0 = integer
    emitter.instruction("b.eq __rt_abs_str_int");                               // integral spelling: own int tail (x1 = payload)
    emitter.instruction("b __rt_abs_str_float");                                // other numeric spelling: own float tail (x1 = bits)

    emitter.label("__rt_abs_str_int");
    emitter.instruction("cmp x1, #0");                                          // compare the integer payload against zero
    emitter.instruction("cneg x1, x1, lt");                                     // negate the integer only when it was negative
    emitter.instruction("tbnz x1, #63, __rt_abs_str_int_overflow");             // only PHP_INT_MIN stays negative: PHP promotes that one to float
    emitter.instruction("mov x0, #0");                                          // runtime tag 0 = integer
    emitter.instruction("mov x2, #0");                                          // integer payloads do not use a high word
    emitter.instruction("bl __rt_mixed_from_value");                            // box the integer absolute value into a Mixed cell
    emitter.instruction("b __rt_abs_str_done");                                 // join the shared result tail

    emitter.label("__rt_abs_str_int_overflow");
    emitter.instruction("movz x1, #0x43e0, lsl #48");                           // 9223372036854775808.0 (2^63) as IEEE-754 bits
    emitter.instruction("mov x0, #2");                                          // runtime tag 2 = float
    emitter.instruction("mov x2, #0");                                          // high word of the integer payload is zero
    emitter.instruction("bl __rt_mixed_from_value");                            // box abs(PHP_INT_MIN) as the promoted float like PHP
    emitter.instruction("b __rt_abs_str_done");                                 // join the shared result tail

    emitter.label("__rt_abs_str_float");
    emitter.instruction("fmov d0, x1");                                         // move the classified float bits into the FP register file
    emitter.instruction("fabs d0, d0");                                         // take the floating-point absolute value
    emitter.instruction("fmov x1, d0");                                         // move the absolute-value bits back for boxing
    emitter.instruction("mov x0, #2");                                          // runtime tag 2 = float
    emitter.instruction("mov x2, #0");                                          // high word of the integer payload is zero
    emitter.instruction("bl __rt_mixed_from_value");                            // box the float absolute value into a Mixed cell

    emitter.label("__rt_abs_str_done");
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return the boxed Mixed absolute value

    emitter.label("__rt_abs_str_type_error");
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the helper frame
    emit_throw_static_exception(
        emitter,
        "_spl_type_error_class_id",
        "_abs_non_numeric_string_msg",
        ABS_NON_NUMERIC_STRING_MSG.len(),
    );
}

/// Emits the x86_64 `__rt_abs_str` helper: the System V mirror of the AArch64 variant.
///
/// Input: the string in the string-result registers (`rax` = pointer, `rdx` = length).
/// Output: a freshly boxed Mixed pointer in `rax`. Self-contained tails: cross-helper
/// branches to internal labels would be stripped under macOS `-dead_strip`.
fn emit_abs_str_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: abs_str ---");
    emitter.label_global("__rt_abs_str");
    emitter.instruction("push rbp");                                            // preserve caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the frame pointer
    emitter.instruction("sub rsp, 16");                                         // one spill slot, keeping every call 16-byte aligned
    emitter.instruction("mov rdi, rax");                                        // pass the string pointer as the classifier's first argument (SysV arg0)
    emitter.instruction("mov rsi, rdx");                                        // pass the string length as the classifier's second argument
    emitter.instruction("call __rt_str_numeric_value");                         // rax = int/float tag, rdi = value, rdx = status
    emitter.instruction("test rdx, rdx");                                       // not a whole-string numeric spelling: TypeError like ZPP
    emitter.instruction("jnz __rt_abs_str_type_error_x86");                     // non-numeric string: TypeError like ZPP
    emitter.instruction("cmp rax, 0");                                          // runtime tag 0 = integer
    emitter.instruction("je __rt_abs_str_int_x86");                             // integral spelling: own int tail (rdi = payload)
    emitter.instruction("jmp __rt_abs_str_float_x86");                          // other numeric spelling: own float tail (rdi = bits)

    emitter.label("__rt_abs_str_int_x86");
    emitter.instruction("mov r10, rdi");                                        // copy the integer payload before branchless sign handling
    emitter.instruction("sar r10, 63");                                         // expand the sign bit into an all-zero or all-one mask
    emitter.instruction("xor rdi, r10");                                        // flip the payload bits when the integer was negative
    emitter.instruction("sub rdi, r10");                                        // finish the two's-complement absolute value
    emitter.instruction("test rdi, rdi");                                       // inspect the sign of the computed magnitude
    emitter.instruction("js __rt_abs_str_int_overflow_x86");                    // only PHP_INT_MIN stays negative: PHP promotes that one to float
    emitter.instruction("xor rsi, rsi");                                        // integer payloads do not use a high word
    emitter.instruction("mov rax, 0");                                          // runtime tag 0 = integer
    emitter.instruction("call __rt_mixed_from_value");                          // box the integer absolute value into a Mixed cell
    emitter.instruction("jmp __rt_abs_str_done_x86");                           // join the shared result tail

    emitter.label("__rt_abs_str_int_overflow_x86");
    emitter.instruction("mov rdi, 0x43e0000000000000");                         // 9223372036854775808.0 (2^63) as IEEE-754 bits
    emitter.instruction("xor rsi, rsi");                                        // high word of the payload is zero
    emitter.instruction("mov rax, 2");                                          // runtime tag 2 = float
    emitter.instruction("call __rt_mixed_from_value");                          // box abs(PHP_INT_MIN) as the promoted float like PHP
    emitter.instruction("jmp __rt_abs_str_done_x86");                           // join the shared result tail

    emitter.label("__rt_abs_str_float_x86");
    emitter.instruction("mov r11, 0x7fffffffffffffff");                         // materialize a mask that clears the IEEE-754 sign bit
    emitter.instruction("and rdi, r11");                                        // clear the sign bit so the float payload becomes its absolute value
    emitter.instruction("xor rsi, rsi");                                        // high word of the payload is zero
    emitter.instruction("mov rax, 2");                                          // runtime tag 2 = float
    emitter.instruction("call __rt_mixed_from_value");                          // box the float absolute value into a Mixed cell

    emitter.label("__rt_abs_str_done_x86");
    emitter.instruction("add rsp, 16");                                         // release the spill slot
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return the boxed Mixed absolute value

    emitter.label("__rt_abs_str_type_error_x86");
    emitter.instruction("add rsp, 16");                                         // release the spill slot
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emit_throw_static_exception(
        emitter,
        "_spl_type_error_class_id",
        "_abs_non_numeric_string_msg",
        ABS_NON_NUMERIC_STRING_MSG.len(),
    );
}

/// x86_64 Linux variant of `emit_mixed_abs` using System V ABI register conventions.
///
/// `__rt_mixed_unbox` returns the tag in `rax` and the payload words in `rdi`/`rdx`;
/// `__rt_mixed_from_value` takes the tag in `rax`, the value in `rdi`, and the high word
/// in `rsi`. The string-result registers are `rax` (pointer) / `rdx` (length), so the
/// unboxed string payload moves `rdi` into `rax` before the numeric scans. The original
/// boxed pointer plus the string pointer/length are spilled to the frame across the scans.
fn emit_mixed_abs_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: abs_mixed ---");
    emitter.label_global("__rt_abs_mixed");
    emitter.instruction("push rbp");                                            // preserve caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame
    emitter.instruction("sub rsp, 16");                                         // one spill slot for the boxed pointer, keeping every call 16-byte aligned
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the original boxed pointer for the coercion fallback
    emitter.instruction("call __rt_mixed_unbox");                               // rax = runtime tag, rdi = value_lo, rdx = value_hi
    emitter.instruction("cmp rax, 2");                                          // does the payload hold a float?
    emitter.instruction("je __rt_abs_mixed_float_x86");                         // floats clear the IEEE-754 sign bit and stay float-typed
    emitter.instruction("cmp rax, 0");                                          // does the payload already hold an integer?
    emitter.instruction("je __rt_abs_mixed_int_x86");                           // ints use their unboxed payload directly
    emitter.instruction("cmp rax, 1");                                          // does the payload hold a string?
    emitter.instruction("je __rt_abs_mixed_string_x86");                        // strings coerce through the int|float parameter rules below
    emitter.instruction("cmp rax, 3");                                          // does the payload hold a bool?
    emitter.instruction("je __rt_abs_mixed_int_x86");                           // bools widen to their 0/1 integer payload
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the original boxed pointer for the legacy coercion fallback
    emitter.instruction("call __rt_mixed_cast_int");                            // null and remaining payloads keep the integer-cast behavior
    emitter.instruction("mov rdi, rax");                                        // move the coerced integer into the absolute-value input register
    emitter.instruction("jmp __rt_abs_mixed_int_x86");                          // the coerced integer joins the shared int tail

    emitter.label("__rt_abs_mixed_string_x86");
    emitter.instruction("mov rsi, rdx");                                        // pass the unboxed string length as the classifier's second argument
    emitter.instruction("call __rt_str_numeric_value");                         // rax = int/float tag, rdi = value, rdx = status (0 = whole-string numeric)
    emitter.instruction("test rdx, rdx");                                       // a non-numeric string raises TypeError like php-src's ZPP
    emitter.instruction("jnz __rt_abs_mixed_string_type_error_x86");            // non-numeric string: TypeError like ZPP
    emitter.instruction("cmp rax, 0");                                          // did the classifier pick the integer member?
    emitter.instruction("je __rt_abs_mixed_int_x86");                           // an integral in-range spelling keeps the int result path
    emitter.instruction("jmp __rt_abs_mixed_float_x86");                        // any other numeric spelling keeps the float result path

    emitter.label("__rt_abs_mixed_string_type_error_x86");
    emitter.instruction("add rsp, 16");                                         // release the spill slot before throwing
    emitter.instruction("pop rbp");                                             // restore caller frame pointer before throwing
    emit_throw_static_exception(
        emitter,
        "_spl_type_error_class_id",
        "_abs_non_numeric_string_msg",
        ABS_NON_NUMERIC_STRING_MSG.len(),
    );

    emitter.label("__rt_abs_mixed_int_x86");
    emitter.instruction("mov r10, rdi");                                        // copy the integer payload before branchless sign handling
    emitter.instruction("sar r10, 63");                                         // expand the sign bit into an all-zero or all-one mask
    emitter.instruction("xor rdi, r10");                                        // flip the payload bits when the integer was negative
    emitter.instruction("sub rdi, r10");                                        // subtract the sign mask to finish the two's-complement absolute value
    emitter.instruction("test rdi, rdi");                                       // inspect the sign of the computed magnitude
    emitter.instruction("js __rt_abs_mixed_int_overflow_x86");                  // only PHP_INT_MIN stays negative: PHP promotes that one to float
    emitter.instruction("xor rsi, rsi");                                        // integer payloads do not use a high word
    emitter.instruction("mov rax, 0");                                          // runtime tag 0 = integer
    emitter.instruction("call __rt_mixed_from_value");                          // box the integer absolute value into a Mixed cell
    emitter.instruction("jmp __rt_abs_mixed_done_x86");                         // return the boxed integer result

    emitter.label("__rt_abs_mixed_int_overflow_x86");
    emitter.instruction("mov rdi, 0x43e0000000000000");                         // 9223372036854775808.0 (2^63) as IEEE-754 bits
    emitter.instruction("xor rsi, rsi");                                        // float payloads do not use a high word
    emitter.instruction("mov rax, 2");                                          // runtime tag 2 = float
    emitter.instruction("call __rt_mixed_from_value");                          // box abs(PHP_INT_MIN) as the promoted float like PHP
    emitter.instruction("jmp __rt_abs_mixed_done_x86");                         // return the boxed float result

    emitter.label("__rt_abs_mixed_float_x86");
    emitter.instruction("mov r11, 0x7fffffffffffffff");                         // materialize a mask that clears the IEEE-754 sign bit
    emitter.instruction("and rdi, r11");                                        // clear the sign bit so the float payload becomes its absolute value
    emitter.instruction("xor rsi, rsi");                                        // float payloads do not use a high word
    emitter.instruction("mov rax, 2");                                          // runtime tag 2 = float
    emitter.instruction("call __rt_mixed_from_value");                          // box the float absolute value into a Mixed cell

    emitter.label("__rt_abs_mixed_done_x86");
    emitter.instruction("add rsp, 16");                                         // release the spill slot
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return the boxed Mixed absolute value
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::emit::Emitter;
    use crate::codegen_support::platform::Target;

    /// Every supported target emits both abs helpers, with the string variant classifying
    /// through `__rt_str_numeric_value` and sharing the Mixed tails (#3138).
    #[test]
    fn abs_helpers_emitted_on_every_supported_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_mixed_abs(&mut emitter);
            emit_abs_str(&mut emitter);
            let output = emitter.output();
            for needle in [
                "__rt_abs_mixed:",
                "__rt_abs_str:",
                "__rt_str_numeric_value",
                "_abs_non_numeric_string_msg",
                "__rt_abs_str_int",
                "__rt_abs_str_float",
                "__rt_abs_mixed_int",
                "__rt_abs_mixed_float",
            ] {
                assert!(output.contains(needle), "{name}: {needle}");
            }
        }
    }
}
