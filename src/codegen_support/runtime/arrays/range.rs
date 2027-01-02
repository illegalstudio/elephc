//! Purpose:
//! Emits the `__rt_range`, `__rt_range_descending` runtime helper assembly for range.
//! Keeps PHP array/hash storage, heap ownership, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - Range allocation must size the output array before filling so capacity and heap accounting stay consistent.
//! - The inclusive element count `|end - start| / |step| + 1` is computed in signed 64-bit arithmetic
//!   and can overflow for wide intervals. A real count is always >= 1, so a computed count <= 0 means
//!   the interval wrapped and the range is rejected instead of allocating a mis-sized array.
//! - `__rt_range` takes PHP's `$step` as a THIRD argument (`x2` / `rdx`). Its sign is ignored — the
//!   traversal direction comes from `start` vs `end`, exactly like php-src — and the caller is
//!   responsible for raising PHP's `ValueError`s for a zero step, a negative step on an increasing
//!   range, and a step wider than the spanned interval before calling in.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::data::RANGE_SIZE_MSG;

/// Dispatches to the architecture-specific range-emitter implementation.
pub fn emit_range(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_range_linux_x86_64(emitter);
        emit_range_mixed_linux_x86_64(emitter);
        super::range_size_error::emit_range_size_value_errors(emitter);
        return;
    }
    emit_range_mixed_aarch64(emitter);
    super::range_size_error::emit_range_size_value_errors(emitter);

    emitter.blank();
    emitter.comment("--- runtime: range ---");
    emitter.label_global("__rt_range");

    // -- set up stack frame, save arguments --
    emitter.instruction("sub sp, sp, #48");                                     // allocate 48 bytes on the stack
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // set up new frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save start value
    emitter.instruction("str x1, [sp, #8]");                                    // save end value

    // -- normalize the requested step to its traversal magnitude --
    emitter.instruction("cmp x2, #0");                                          // is the requested PHP step negative?
    emitter.instruction("cneg x9, x2, lt");                                     // x9 = |step|, the magnitude every direction walks by
    emitter.instruction("cmp x9, #0");                                          // a zero or unrepresentable magnitude cannot advance the range
    emitter.instruction("b.le __rt_range_size_fail");                           // reject it instead of dividing by zero below

    // -- determine direction and calculate the spanned interval --
    emitter.instruction("cmp x0, x1");                                          // compare start with end
    emitter.instruction("b.gt __rt_range_descending");                          // if start > end, use descending path

    // -- ascending: span = end - start, traversal step = +|step| --
    emitter.instruction("sub x2, x1, x0");                                      // x2 = span = end - start
    emitter.instruction("mov x7, x9");                                          // x7 = step = +|step| (ascending)
    emitter.instruction("b __rt_range_count");                                  // jump to the shared element-count computation

    // -- descending: span = start - end, traversal step = -|step| --
    emitter.label("__rt_range_descending");
    emitter.instruction("sub x2, x0, x1");                                      // x2 = span = start - end
    emitter.instruction("neg x7, x9");                                          // x7 = step = -|step| (descending)

    // -- count = span / |step| + 1 --
    emitter.label("__rt_range_count");
    emitter.instruction("cmp x2, #0");                                          // an inclusive span is never negative
    emitter.instruction("b.lt __rt_range_size_fail");                           // a negative span means the interval overflowed
    emitter.instruction("udiv x2, x2, x9");                                     // x2 = whole steps that fit inside the span
    emitter.instruction("add x2, x2, #1");                                      // x2 = count, the inclusive element count

    // -- allocate array --
    emitter.label("__rt_range_alloc");
    emitter.instruction("cmp x2, #0");                                          // an inclusive range always holds at least one element
    emitter.instruction("b.le __rt_range_size_fail");                           // a non-positive count means the interval overflowed
    emitter.instruction("str x2, [sp, #16]");                                   // save count
    emitter.instruction("str x7, [sp, #8]");                                    // save step (reuse end slot, no longer needed)
    emitter.instruction("mov x0, x2");                                          // x0 = capacity = count
    emitter.instruction("mov x1, #8");                                          // x1 = elem_size = 8 (integers)
    emitter.instruction("bl __rt_array_new");                                   // allocate new array
    emitter.instruction("str x0, [sp, #24]");                                   // save new array pointer

    // -- fill array with values from start, stepping by the signed traversal step --
    emitter.instruction("add x3, x0, #24");                                     // x3 = data base of new array
    emitter.instruction("ldr x4, [sp, #0]");                                    // x4 = current value = start
    emitter.instruction("ldr x5, [sp, #16]");                                   // x5 = count
    emitter.instruction("ldr x7, [sp, #8]");                                    // x7 = signed traversal step
    emitter.instruction("mov x6, #0");                                          // x6 = i = 0

    emitter.label("__rt_range_loop");
    emitter.instruction("cmp x6, x5");                                          // compare i with count
    emitter.instruction("b.ge __rt_range_done");                                // if i >= count, filling complete
    emitter.instruction("str x4, [x3, x6, lsl #3]");                            // data[i] = current value
    emitter.instruction("add x4, x4, x7");                                      // current value += the signed traversal step
    emitter.instruction("add x6, x6, #1");                                      // i += 1
    emitter.instruction("b __rt_range_loop");                                   // continue loop

    // -- set length and return --
    emitter.label("__rt_range_done");
    emitter.instruction("ldr x0, [sp, #24]");                                   // x0 = new array pointer
    emitter.instruction("ldr x9, [sp, #16]");                                   // x9 = count
    emitter.instruction("str x9, [x0]");                                        // set array length = count

    // -- tear down stack frame and return --
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // deallocate stack frame
    emitter.instruction("ret");                                                 // return with x0 = array [start..end]

    // -- fatal error: the inclusive range does not fit in an array --
    emitter.label("__rt_range_size_fail");
    emitter.instruction("mov x0, #2");                                          // fd = stderr
    abi::emit_symbol_address(emitter, "x1", "_range_size_err_msg");
    emitter.instruction(&format!("mov x2, #{}", RANGE_SIZE_MSG.len()));         // pass the exact range-size diagnostic byte count
    emitter.syscall(4);
    emitter.instruction("mov x0, #1");                                          // exit code 1
    emitter.syscall(1);
}

/// Emits the x86_64 Linux implementation of `__rt_range` for both ascending and descending integer ranges.
/// Input: rdi = start (inclusive), rsi = end (inclusive), rdx = step (sign ignored, magnitude used)
/// Output: rax = pointer to new indexed array containing values from start to end
/// Uses rbp-based frame with spill slots for start, end, count, traversal step, and array pointer.
/// Preserves 16-byte stack alignment for nested calls.
fn emit_range_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: range ---");
    emitter.label_global("__rt_range");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer before reserving range-construction spill slots
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for start, end, count, step, and destination array bookkeeping
    emitter.instruction("sub rsp, 48");                                         // ROUNDED UP to a 16-byte multiple: `push rbp` already landed rsp on a 16-byte boundary, so reserving an odd multiple of 8 here would leave every `call` in this body misaligned and hand the callee a stack SysV x86_64 forbids. Pinned by `every_x86_64_runtime_call_site_is_sysv_aligned`; see arrays/array_free_deep.rs for the curl SIGSEGV that class of bug produced.
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // preserve the inclusive range start value across count calculation and destination-array allocation
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // preserve the inclusive range end value across count calculation and destination-array allocation
    emitter.instruction("mov r10, rdx");                                        // copy the requested PHP step before normalizing it to a traversal magnitude
    emitter.instruction("mov r11, r10");                                        // stage the negated requested step for the conditional magnitude select
    emitter.instruction("neg r11");                                             // negate the requested step so a negative one yields its magnitude
    emitter.instruction("test r10, r10");                                       // is the requested PHP step negative?
    emitter.instruction("cmovs r10, r11");                                      // r10 = |step|, the magnitude every direction walks by
    emitter.instruction("cmp r10, 0");                                          // a zero or unrepresentable magnitude cannot advance the range
    emitter.instruction("jle __rt_range_size_fail");                            // reject it instead of dividing by zero below
    emitter.instruction("cmp rdi, rsi");                                        // compare the inclusive range start and end values to choose the traversal direction
    emitter.instruction("jg __rt_range_descending_x86");                        // switch to the descending range path when the start value is greater than the end value
    emitter.instruction("mov rax, rsi");                                        // copy the inclusive range end value before subtracting the start value to derive the spanned interval
    emitter.instruction("sub rax, rdi");                                        // compute end - start for the ascending integer range
    emitter.instruction("mov QWORD PTR [rbp - 32], r10");                       // preserve the ascending traversal step so the fill loop can advance by +|step|
    emitter.instruction("jmp __rt_range_count_x86");                            // jump to the shared element-count computation after preparing the ascending span and step
    emitter.label("__rt_range_descending_x86");
    emitter.instruction("mov rax, rdi");                                        // copy the inclusive range start value before subtracting the end value to derive the spanned interval
    emitter.instruction("sub rax, rsi");                                        // compute start - end for the descending integer range
    emitter.instruction("mov r11, r10");                                        // stage the traversal magnitude before negating it for the descending direction
    emitter.instruction("neg r11");                                             // negate the traversal magnitude so the fill loop walks downwards
    emitter.instruction("mov QWORD PTR [rbp - 32], r11");                       // preserve the descending traversal step so the fill loop can advance by -|step|
    emitter.label("__rt_range_count_x86");
    emitter.instruction("cmp rax, 0");                                          // an inclusive span is never negative
    emitter.instruction("jl __rt_range_size_fail");                             // a negative span means the interval overflowed
    emitter.instruction("xor edx, edx");                                        // clear the high dividend word before the unsigned span division
    emitter.instruction("div r10");                                             // rax = whole steps that fit inside the span
    emitter.instruction("add rax, 1");                                          // convert the whole-step count into the inclusive element count
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // preserve the computed element count across destination-array allocation
    emitter.label("__rt_range_alloc_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // pass the final integer range length as the destination indexed-array capacity to the constructor
    emitter.instruction("cmp rdi, 0");                                          // an inclusive range always holds at least one element
    emitter.instruction("jle __rt_range_size_fail");                            // a non-positive count means the interval overflowed
    emitter.instruction("mov rsi, 8");                                          // use 8-byte payload slots because the range helper produces an indexed array of integers
    emitter.instruction("call __rt_array_new");                                 // allocate the destination integer range array through the shared x86_64 indexed-array constructor
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // preserve the destination integer range array pointer while the fill loop writes payload slots
    emitter.instruction("lea r8, [rax + 24]");                                  // compute the destination integer range payload base address once before entering the fill loop
    emitter.instruction("mov r9, QWORD PTR [rbp - 8]");                         // reload the current integer value from the inclusive range start before entering the fill loop
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload the final integer range element count before entering the fill loop
    emitter.instruction("mov r11, QWORD PTR [rbp - 32]");                       // reload the signed traversal step before entering the fill loop
    emitter.instruction("xor rcx, rcx");                                        // initialize the range fill loop index to the first destination payload slot
    emitter.label("__rt_range_loop_x86");
    emitter.instruction("cmp rcx, r10");                                        // compare the current range fill loop index against the final element count
    emitter.instruction("jge __rt_range_done_x86");                             // stop once every destination integer payload slot has been initialized
    emitter.instruction("mov QWORD PTR [r8 + rcx * 8], r9");                    // store the current integer value into the selected destination range payload slot
    emitter.instruction("add r9, r11");                                         // advance the current integer value by the preserved signed traversal step for the next payload slot
    emitter.instruction("add rcx, 1");                                          // advance the range fill loop index after initializing one destination payload slot
    emitter.instruction("jmp __rt_range_loop_x86");                             // continue filling integer range payload slots until the inclusive interval is exhausted
    emitter.label("__rt_range_done_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // reload the destination integer range array pointer before publishing the final logical length
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload the computed integer range element count before publishing the final logical length
    emitter.instruction("mov QWORD PTR [rax], r10");                            // publish the final logical length in the destination integer range array header
    emitter.instruction("add rsp, 48");                                         // release the range-construction spill slots before returning
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer before returning
    emitter.instruction("ret");                                                 // return the constructed integer range array pointer in rax

    // -- fatal error: the inclusive range does not fit in an array --
    emitter.label("__rt_range_size_fail");
    emitter.instruction("mov edi, 2");                                          // fd = stderr for the range-size fatal error message
    abi::emit_symbol_address(emitter, "rsi", "_range_size_err_msg");
    emitter.instruction(&format!("mov edx, {}", RANGE_SIZE_MSG.len()));         // pass the exact range-size diagnostic byte count
    emitter.instruction("mov eax, 1");                                          // Linux x86_64 syscall 1 = write
    emitter.instruction("syscall");                                             // print the fatal range-size message to stderr
    emitter.instruction("mov edi, 1");                                          // exit code 1 for an unrepresentable range size
    emitter.instruction("mov eax, 60");                                         // Linux x86_64 syscall 60 = exit
    emitter.instruction("syscall");                                             // terminate the process after reporting the range-size failure
}

/// Emits the AArch64 `__rt_range_mixed` helper for a `range()` whose `$step` is only known
/// at runtime (a boxed `Mixed` third argument).
///
/// Input: `x0` = start (int64), `x1` = end (int64), `x2` = boxed Mixed step.
/// Output: `x0` = indexed array whose slots are boxed Mixed cells (value_type 7).
///
/// The step is coerced with PHP's `int|float` parameter rules: ints and bools stay int,
/// floats stay float, and strings go through `__rt_str_numeric_value` (integral in-range
/// spellings become int, other numeric spellings float, non-numeric raises `TypeError`).
/// The `ValueError` guards for a non-finite step, a zero step, a negative step on an increasing range, and a
/// step wider than the spanned interval run here in php-src's order, because the step is
/// only resolved at runtime (#3138). A fractional float step makes every element a float,
/// while an integral one (`1.0`, `"2.0"`) is an integer step, exactly like php-src.
fn emit_range_mixed_aarch64(emitter: &mut Emitter) {
    use crate::codegen_support::runtime::data::{
        RANGE_INF_STEP_MSG, RANGE_NAN_STEP_MSG,
        RANGE_NEGATIVE_STEP_MSG, RANGE_STEP_TOO_WIDE_MSG, RANGE_STEP_TYPE_STRING_MSG,
        RANGE_ZERO_STEP_MSG,
    };
    use crate::codegen_support::runtime::exceptions::static_throw::emit_throw_static_exception;

    emitter.blank();
    emitter.comment("--- runtime: range_mixed ---");
    emitter.label_global("__rt_range_mixed");
    emitter.instruction("sub sp, sp, #128");                                    // frame: spill slots below plus the four saved callee-saved registers
    emitter.instruction("stp x29, x30, [sp, #112]");                            // save frame pointer and return address
    emitter.instruction("stp x19, x20, [sp, #96]");                             // save callee-saved registers used across the fill loop
    emitter.instruction("stp x21, x22, [sp, #80]");                             // save callee-saved registers used across calls
    emitter.instruction("stp d8, d9, [sp, #24]");                               // save callee-saved FP registers used by the float fill loop (AAPCS64)
    emitter.instruction("add x29, sp, #112");                                   // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save start
    emitter.instruction("str x1, [sp, #8]");                                    // save end
    emitter.instruction("str x2, [sp, #16]");                                   // save the boxed step
    emitter.instruction("str x3, [sp, #64]");                                   // save the owns-box flag (fourth argument)
    // -- unbox the step and dispatch on its runtime tag --
    emitter.instruction("mov x0, x2");                                          // unbox input: boxed step into the first argument register
    emitter.instruction("bl __rt_mixed_unbox");                                 // x0 = tag, x1 = value_lo, x2 = value_hi
    emitter.instruction("cmp x0, #0");                                          // classifier verdict: 0 = integer
    emitter.instruction("b.eq __rt_range_mixed_int_step");                      // int payload: the step is already an integer
    emitter.instruction("cmp x0, #2");                                          // runtime tag 2 = float
    emitter.instruction("b.eq __rt_range_mixed_float_step");                    // float payload: the step is a double
    emitter.instruction("cmp x0, #1");                                          // classifier verdict: 1 = float
    emitter.instruction("b.eq __rt_range_mixed_string_step");                   // string payload: classify with PHP's int|float rules
    emitter.instruction("cmp x0, #3");                                          // runtime tag 3 = bool
    emitter.instruction("b.eq __rt_range_mixed_int_step");                      // bool payload widens to its 0/1 integer
    emitter.instruction("ldr x0, [sp, #16]");                                   // reload the boxed step for the legacy cast fallback
    emitter.instruction("bl __rt_mixed_cast_int");                              // legacy integer-cast fallback for other payloads
    emitter.instruction("mov x1, x0");                                          // move the coerced integer into the value register
    emitter.instruction("b __rt_range_mixed_int_step");                         // integer step classified: store it and continue

    emitter.label("__rt_range_mixed_string_step");
    emitter.instruction("mov x0, x1");                                          // pass the string pointer as the classifier's first argument
    emitter.instruction("mov x1, x2");                                          // pass the string length as the classifier's second argument
    emitter.instruction("bl __rt_str_numeric_value");                           // x0 = int/float tag, x1 = value, x2 = status
    emitter.instruction("cbnz x2, __rt_range_mixed_step_type_error");           // not a whole-string numeric spelling: TypeError like ZPP
    emitter.instruction("cmp x0, #0");                                          // classifier verdict: 0 = integer
    emitter.instruction("b.eq __rt_range_mixed_int_step");                      // integral in-range spelling stays an int step
    emitter.instruction("b __rt_range_mixed_float_step");                       // any other numeric spelling becomes a float step

    emitter.label("__rt_range_mixed_int_step");
    emitter.instruction("str xzr, [sp, #48]");                                  // is_float = 0
    emitter.instruction("str x1, [sp, #40]");                                   // step raw = integer payload
    emitter.instruction("ldr x9, [sp, #64]");                                   // owns-box flag
    emitter.instruction("cbz x9, __rt_range_mixed_int_step_owned_done");        // no owned box to release
    emitter.instruction("ldr x0, [sp, #16]");                                   // release the caller-created step box
    emitter.instruction("bl __rt_decref_mixed");                                // release the boxed step this helper owns
    emitter.label("__rt_range_mixed_int_step_owned_done");
    emitter.instruction("b __rt_range_mixed_guards");                           // step classified: run the ValueError guards

    emitter.label("__rt_range_mixed_float_step");
    // an integral in-range float is an integer step for php-src (zend_is_long_compatible)
    emitter.instruction("fmov d0, x1");                                         // load the float step
    emitter.instruction("fcvtzs x9, d0");                                       // truncate it to a saturated int64
    emitter.instruction("mov x10, #0x7fffffffffffffff");                        // INT64_MAX is no double, so it only appears by saturation
    emitter.instruction("cmp x9, x10");                                         // did the conversion saturate?
    emitter.instruction("b.eq __rt_range_mixed_float_step_kept");               // out of int64 range: stays a float step
    emitter.instruction("scvtf d1, x9");                                        // convert the truncated step back
    emitter.instruction("fcmp d0, d1");                                         // unchanged by the round trip?
    emitter.instruction("b.ne __rt_range_mixed_float_step_kept");               // fractional or NAN: stays a float step
    emitter.instruction("mov x1, x9");                                          // integral: continue with the integer payload
    emitter.instruction("b __rt_range_mixed_int_step");                         // classify it as an integer step
    emitter.label("__rt_range_mixed_float_step_kept");
    emitter.instruction("mov x9, #1");                                          // is_float = 1
    emitter.instruction("str x9, [sp, #48]");                                   // is_float = 1
    emitter.instruction("str x1, [sp, #40]");                                   // step raw = float bits
    emitter.instruction("ldr x9, [sp, #64]");                                   // owns-box flag
    emitter.instruction("cbz x9, __rt_range_mixed_float_step_owned_done");      // no owned box to release
    emitter.instruction("ldr x0, [sp, #16]");                                   // release the caller-created step box
    emitter.instruction("bl __rt_decref_mixed");                                // release the boxed step this helper owns
    emitter.label("__rt_range_mixed_float_step_owned_done");

    // -- ValueError guards, in php-src's order --
    emitter.label("__rt_range_mixed_guards");
    emitter.instruction("ldr x0, [sp, #0]");                                    // start
    emitter.instruction("ldr x1, [sp, #8]");                                    // end
    emitter.instruction("ldr x2, [sp, #40]");                                   // step raw
    emitter.instruction("ldr x3, [sp, #48]");                                   // is_float
    emitter.instruction("cbz x3, __rt_range_mixed_guards_int");                 // integer step: integer guards
    // php-src rejects a non-finite step before any other check
    emitter.instruction("and x9, x2, #0x7fffffffffffffff");                     // drop the sign: PHP reports -INF as INF
    emitter.instruction("movz x10, #0x7ff0, lsl #48");                          // infinity as IEEE-754 bits
    emitter.instruction("cmp x9, x10");                                         // classify the step magnitude
    emitter.instruction("b.eq __rt_range_mixed_inf_step");                      // an infinite step cannot advance the range
    emitter.instruction("b.hi __rt_range_mixed_nan_step");                      // bit patterns above infinity are NAN
    // float guards
    emitter.instruction("fmov d0, x2");                                         // step_f
    emitter.instruction("fcmp d0, #0.0");                                       // compare the step against zero
    emitter.instruction("b.eq __rt_range_mixed_zero_step");                     // a zero step cannot advance the range
    emitter.instruction("cmp x0, x1");                                          // start vs end
    emitter.instruction("b.ge __rt_range_mixed_float_span");                    // descending or degenerate ranges accept either step sign
    emitter.instruction("fcmp d0, #0.0");                                       // compare the step against zero
    emitter.instruction("b.mi __rt_range_mixed_negative_step");                 // an increasing range rejects a negative step
    emitter.label("__rt_range_mixed_float_span");
    emitter.instruction("scvtf d1, x1");                                        // end_f
    emitter.instruction("scvtf d2, x0");                                        // start_f
    emitter.instruction("fsub d1, d1, d2");                                     // span_f = end_f - start_f
    emitter.instruction("fabs d1, d1");                                         // span_f = |end_f - start_f|
    emitter.instruction("fabs d2, d0");                                         // |step|
    emitter.instruction("fcmp d2, d1");                                         // |step| vs span
    emitter.instruction("b.le __rt_range_mixed_float_count");                   // a step within the span needs no wide guard
    emitter.instruction("cmp x0, x1");                                          // start vs end
    emitter.instruction("b.eq __rt_range_mixed_float_count");                   // start == end always yields the single-element range
    emitter.instruction("b __rt_range_mixed_too_wide");                         // |step| exceeds the span: too-wide ValueError
    emitter.label("__rt_range_mixed_float_count");
    emitter.instruction("fdiv d2, d1, d2");                                     // span / |step|
    emitter.instruction("frintm d2, d2");                                       // floor
    emitter.instruction("movz x9, #0x3ff0, lsl #48");                           // 1.0 as IEEE-754 bits (fadd/fcmp take no nonzero float immediate)
    emitter.instruction("fmov d3, x9");                                         // load the IEEE-754 threshold bits
    emitter.instruction("fadd d2, d2, d3");                                     // inclusive element count
    emitter.instruction("fcmp d2, d3");                                         // count vs threshold
    emitter.instruction("b.lt __rt_range_mixed_size_fail");                     // a non-positive count means the interval overflowed
    emitter.instruction("movz x9, #0x41d0, lsl #48");                           // 2^30 as IEEE-754 bits
    emitter.instruction("fmov d3, x9");                                         // load the IEEE-754 threshold bits
    emitter.instruction("fcmp d2, d3");                                         // count vs threshold
    emitter.instruction("b.ge __rt_range_mixed_size_fail");                     // count >= 2^30: oversized, catchable ValueError like the int-step path
    emitter.instruction("fcvtzs x5, d2");                                       // count as an integer
    emitter.instruction("b __rt_range_mixed_alloc");                            // the count fits an array: allocate and fill
    // int guards
    emitter.label("__rt_range_mixed_guards_int");
    emitter.instruction("cbz x2, __rt_range_mixed_zero_step");                  // a zero step cannot advance the range
    emitter.instruction("cmp x0, x1");                                          // start vs end
    emitter.instruction("b.ge __rt_range_mixed_int_span");                      // descending or degenerate ranges accept either step sign
    emitter.instruction("cmp x2, #0");                                          // step sign check
    emitter.instruction("b.mi __rt_range_mixed_negative_step");                 // an increasing range rejects a negative step
    emitter.label("__rt_range_mixed_int_span");
    emitter.instruction("cmp x0, x1");                                          // start vs end
    emitter.instruction("b.le __rt_range_mixed_int_span_asc");                  // ascending span = end - start
    emitter.instruction("sub x4, x0, x1");                                      // span = start - end (descending), read as unsigned like php-src
    emitter.instruction("b __rt_range_mixed_int_span_have");                    // span computed: continue with the magnitude checks
    emitter.label("__rt_range_mixed_int_span_asc");
    emitter.instruction("sub x4, x1, x0");                                      // span = end - start (ascending), read as unsigned like php-src
    emitter.label("__rt_range_mixed_int_span_have");
    emitter.instruction("cmp x2, #0");                                          // step sign check
    emitter.instruction("cneg x5, x2, lt");                                     // mag = |step|
    emitter.instruction("cmp x0, x1");                                          // start vs end
    emitter.instruction("b.eq __rt_range_mixed_int_count");                     // start == end always yields the single-element range
    emitter.instruction("cmp x5, x4");                                          // unsigned compare: |step| vs span
    emitter.instruction("b.hi __rt_range_mixed_too_wide");                      // unsigned: |step| > span rejects the range
    emitter.label("__rt_range_mixed_int_count");
    emitter.instruction("udiv x5, x4, x5");                                     // whole steps that fit inside the span
    emitter.instruction("movz x9, #0xffff");                                    // low halfword of HT_MAX_SIZE - 1 = 2^30 - 1
    emitter.instruction("movk x9, #0x3fff, lsl #16");                           // x9 = 0x3fffffff = 1073741823, php-src's refusal threshold
    emitter.instruction("cmp x5, x9");                                          // php-src refuses (high-low)/|step| >= 2^30 - 1
    emitter.instruction("b.hs __rt_range_mixed_size_fail");                     // oversized: catchable interpolated ValueError, like the int-step path
    emitter.instruction("add x5, x5, #1");                                      // inclusive element count
    emitter.instruction("cbz x5, __rt_range_mixed_size_fail");                  // a wrapped count means the interval overflowed

    // -- allocate the Mixed-cell array and fill it --
    emitter.label("__rt_range_mixed_alloc");
    emitter.instruction("str x5, [sp, #56]");                                   // save count
    emitter.instruction("mov x0, x5");                                          // capacity = count
    emitter.instruction("mov x1, #8");                                          // 8-byte boxed-cell slots
    emitter.instruction("bl __rt_array_new");                                   // allocate the indexed array payload
    emitter.instruction("mov x19, x0");                                         // x19 = array
    emitter.instruction("ldr x9, [x19, #-8]");                                  // stamp the header value_type byte as 7 (boxed Mixed cells)
    emitter.instruction("mov x10, #0x80ff");                                    // header mask preserving the low value_type byte
    emitter.instruction("and x9, x9, x10");                                     // mask the header word down to the preserved low bytes
    emitter.instruction("mov x11, #7");                                         // value_type 7 = boxed Mixed cells
    emitter.instruction("lsl x11, x11, #8");                                    // shift the value_type byte into position
    emitter.instruction("orr x9, x9, x11");                                     // stamp the value_type byte into the header
    emitter.instruction("str x9, [x19, #-8]");                                  // load the array header word for stamping
    emitter.instruction("ldr x0, [sp, #0]");                                    // start
    emitter.instruction("ldr x2, [sp, #40]");                                   // step raw
    emitter.instruction("ldr x3, [sp, #48]");                                   // is_float
    emitter.instruction("cbz x3, __rt_range_mixed_fill_int");                   // integer fill path
    // float fill setup: d8 = current, d9 = signed traversal step
    emitter.instruction("scvtf d8, x0");                                        // current = (double)start
    emitter.instruction("fmov d9, x2");                                         // signed traversal step starts from the raw step bits
    emitter.instruction("fabs d9, d9");                                         // |step|
    emitter.instruction("ldr x1, [sp, #8]");                                    // end
    emitter.instruction("cmp x0, x1");                                          // start vs end
    emitter.instruction("b.le __rt_range_mixed_float_step_signed");             // ascending walk keeps +|step|
    emitter.instruction("fneg d9, d9");                                         // descending walks by -|step|
    emitter.label("__rt_range_mixed_float_step_signed");
    emitter.instruction("mov x21, #0");                                         // i = 0
    emitter.label("__rt_range_mixed_loop_float");
    emitter.instruction("ldr x5, [sp, #56]");                                   // count
    emitter.instruction("cmp x21, x5");                                         // loop index vs element count
    emitter.instruction("b.ge __rt_range_mixed_done");                          // all elements boxed: publish the result
    emitter.instruction("fmov x1, d8");                                         // box current as float
    emitter.instruction("mov x0, #2");                                          // runtime tag 2 = float
    emitter.instruction("mov x2, #0");                                          // high word of the integer payload is zero
    emitter.instruction("bl __rt_mixed_from_value");                            // box the current element as a Mixed cell
    emitter.instruction("add x9, x19, #24");                                    // data base
    emitter.instruction("str x0, [x9, x21, lsl #3]");                           // data[i] = boxed current
    emitter.instruction("fadd d8, d8, d9");                                     // current += signed step
    emitter.instruction("add x21, x21, #1");                                    // advance the loop index
    emitter.instruction("b __rt_range_mixed_loop_float");                       // next float element
    // int fill setup: x20 = current, x22 = signed traversal step, x21 = i
    emitter.label("__rt_range_mixed_fill_int");
    emitter.instruction("mov x20, x0");                                         // current = start
    emitter.instruction("cmp x2, #0");                                          // step sign check
    emitter.instruction("cneg x22, x2, lt");                                    // x22 = |step|
    emitter.instruction("ldr x1, [sp, #8]");                                    // end
    emitter.instruction("cmp x0, x1");                                          // start vs end
    emitter.instruction("b.le __rt_range_mixed_int_step_signed");               // ascending walk keeps +|step|
    emitter.instruction("neg x22, x22");                                        // descending walks by -|step|
    emitter.label("__rt_range_mixed_int_step_signed");
    emitter.instruction("mov x21, #0");                                         // i = 0
    emitter.label("__rt_range_mixed_loop_int");
    emitter.instruction("ldr x5, [sp, #56]");                                   // count
    emitter.instruction("cmp x21, x5");                                         // loop index vs element count
    emitter.instruction("b.ge __rt_range_mixed_done");                          // all elements boxed: publish the result
    emitter.instruction("mov x0, #0");                                          // runtime tag 0 = integer
    emitter.instruction("mov x1, x20");                                         // current value into the boxing input register
    emitter.instruction("mov x2, #0");                                          // high word of the integer payload is zero
    emitter.instruction("bl __rt_mixed_from_value");                            // box the current element as a Mixed cell
    emitter.instruction("add x9, x19, #24");                                    // data base
    emitter.instruction("str x0, [x9, x21, lsl #3]");                           // data[i] = boxed current
    emitter.instruction("add x20, x20, x22");                                   // current += signed step
    emitter.instruction("add x21, x21, #1");                                    // advance the loop index
    emitter.instruction("b __rt_range_mixed_loop_int");                         // next int element

    emitter.label("__rt_range_mixed_done");
    emitter.instruction("ldr x5, [sp, #56]");                                   // reload the element count
    emitter.instruction("str x5, [x19]");                                       // publish the logical length
    emitter.instruction("mov x0, x19");                                         // return the array
    emitter.instruction("ldp d8, d9, [sp, #24]");                               // restore callee-saved FP registers before any exit
    emitter.instruction("ldp x21, x22, [sp, #80]");                             // restore callee-saved registers
    emitter.instruction("ldp x19, x20, [sp, #96]");                             // restore callee-saved registers
    emitter.instruction("ldp x29, x30, [sp, #112]");                            // restore frame pointer and return address
    emitter.instruction("add sp, sp, #128");                                    // release the helper frame
    emitter.instruction("ret");                                                 // return the built array to the caller

    // -- throw paths: tear the frame down, then raise --
    emitter.label("__rt_range_mixed_zero_step");
    emitter.instruction("ldp d8, d9, [sp, #24]");                               // restore callee-saved FP registers before any exit
    emitter.instruction("ldp x21, x22, [sp, #80]");                             // restore callee-saved registers
    emitter.instruction("ldp x19, x20, [sp, #96]");                             // restore callee-saved registers
    emitter.instruction("ldp x29, x30, [sp, #112]");                            // restore frame pointer and return address
    emitter.instruction("add sp, sp, #128");                                    // release the helper frame
    emit_throw_static_exception(emitter, "_spl_value_error_class_id", "_range_zero_step_msg", RANGE_ZERO_STEP_MSG.len());
    emitter.label("__rt_range_mixed_negative_step");
    emitter.instruction("ldp d8, d9, [sp, #24]");                               // restore callee-saved FP registers before any exit
    emitter.instruction("ldp x21, x22, [sp, #80]");                             // restore callee-saved registers
    emitter.instruction("ldp x19, x20, [sp, #96]");                             // restore callee-saved registers
    emitter.instruction("ldp x29, x30, [sp, #112]");                            // restore frame pointer and return address
    emitter.instruction("add sp, sp, #128");                                    // release the helper frame
    emit_throw_static_exception(emitter, "_spl_value_error_class_id", "_range_negative_step_msg", RANGE_NEGATIVE_STEP_MSG.len());
    emitter.label("__rt_range_mixed_too_wide");
    emitter.instruction("ldp d8, d9, [sp, #24]");                               // restore callee-saved FP registers before any exit
    emitter.instruction("ldp x21, x22, [sp, #80]");                             // restore callee-saved registers
    emitter.instruction("ldp x19, x20, [sp, #96]");                             // restore callee-saved registers
    emitter.instruction("ldp x29, x30, [sp, #112]");                            // restore frame pointer and return address
    emitter.instruction("add sp, sp, #128");                                    // release the helper frame
    emit_throw_static_exception(emitter, "_spl_value_error_class_id", "_range_step_too_wide_msg", RANGE_STEP_TOO_WIDE_MSG.len());
    emitter.label("__rt_range_mixed_inf_step");
    emitter.instruction("ldp d8, d9, [sp, #24]");                               // restore callee-saved FP registers before any exit
    emitter.instruction("ldp x21, x22, [sp, #80]");                             // restore callee-saved registers
    emitter.instruction("ldp x19, x20, [sp, #96]");                             // restore callee-saved registers
    emitter.instruction("ldp x29, x30, [sp, #112]");                            // restore frame pointer and return address
    emitter.instruction("add sp, sp, #128");                                    // release the helper frame
    emit_throw_static_exception(emitter, "_spl_value_error_class_id", "_range_inf_step_msg", RANGE_INF_STEP_MSG.len());
    emitter.label("__rt_range_mixed_nan_step");
    emitter.instruction("ldp d8, d9, [sp, #24]");                               // restore callee-saved FP registers before any exit
    emitter.instruction("ldp x21, x22, [sp, #80]");                             // restore callee-saved registers
    emitter.instruction("ldp x19, x20, [sp, #96]");                             // restore callee-saved registers
    emitter.instruction("ldp x29, x30, [sp, #112]");                            // restore frame pointer and return address
    emitter.instruction("add sp, sp, #128");                                    // release the helper frame
    emit_throw_static_exception(emitter, "_spl_value_error_class_id", "_range_nan_step_msg", RANGE_NAN_STEP_MSG.len());
    emitter.label("__rt_range_mixed_step_type_error");
    emitter.instruction("ldr x9, [sp, #64]");                                   // owns-box flag
    emitter.instruction("cbz x9, __rt_range_mixed_step_type_error_owned_done"); // no owned box to release
    emitter.instruction("ldr x0, [sp, #16]");                                   // release the caller-created step box before throwing
    emitter.instruction("bl __rt_decref_mixed");                                // release the boxed step this helper owns
    emitter.label("__rt_range_mixed_step_type_error_owned_done");
    emitter.instruction("ldp d8, d9, [sp, #24]");                               // restore callee-saved FP registers before any exit
    emitter.instruction("ldp x21, x22, [sp, #80]");                             // restore callee-saved registers
    emitter.instruction("ldp x19, x20, [sp, #96]");                             // restore callee-saved registers
    emitter.instruction("ldp x29, x30, [sp, #112]");                            // restore frame pointer and return address
    emitter.instruction("add sp, sp, #128");                                    // release the helper frame
    emit_throw_static_exception(emitter, "_spl_type_error_class_id", "_range_step_type_string_msg", RANGE_STEP_TYPE_STRING_MSG.len());

    // -- oversized range: catchable ValueError with the interpolated interval, like the int-step path --
    emitter.label("__rt_range_mixed_size_fail");
    // the step box was already released by the int/float step classification above
    emitter.instruction("ldr x9, [sp, #0]");                                    // start
    emitter.instruction("ldr x10, [sp, #8]");                                   // end
    emitter.instruction("ldr x2, [sp, #40]");                                   // step raw
    emitter.instruction("ldr x3, [sp, #48]");                                   // is_float
    emitter.instruction("cmp x9, x10");                                         // normalize the endpoints smallest-first
    emitter.instruction("csel x0, x9, x10, le");                                // low into the first message argument
    emitter.instruction("csel x1, x10, x9, le");                                // high into the second message argument
    emitter.instruction("ldp d8, d9, [sp, #24]");                               // restore callee-saved FP registers before any exit
    emitter.instruction("ldp x21, x22, [sp, #80]");                             // restore callee-saved registers
    emitter.instruction("ldp x19, x20, [sp, #96]");                             // restore callee-saved registers
    emitter.instruction("ldp x29, x30, [sp, #112]");                            // restore frame pointer and return address
    emitter.instruction("add sp, sp, #128");                                    // release the helper frame
    emitter.instruction("cbnz x3, __rt_range_mixed_size_fail_float");           // a fractional step takes php-src's float wording
    emitter.instruction("cmp x2, #0");                                          // step sign check
    emitter.instruction("cneg x2, x2, lt");                                     // |step| for an integer step
    emitter.instruction("b __rt_range_size_value_error");                       // throws the integer form; never returns
    emitter.label("__rt_range_mixed_size_fail_float");
    emitter.instruction("and x2, x2, #0x7fffffffffffffff");                     // clear the sign bit: |step| as double bits
    emitter.instruction("b __rt_range_size_value_error_float");                 // throws the float form; never returns
}

/// Emits the x86_64 `__rt_range_mixed` helper: the System V mirror of the AArch64 variant.
///
/// Input: `rdi` = start (int64), `rsi` = end (int64), `rdx` = boxed Mixed step.
/// Output: `rax` = indexed array of boxed Mixed cells (value_type 7).
/// Callee-saved `rbx`/`r12`-`r15` carry the array, current value, loop index, signed step,
/// and count across the `__rt_mixed_from_value` boxing calls; `xmm8`/`xmm9` carry the
/// float current value and signed step on the float path.
fn emit_range_mixed_linux_x86_64(emitter: &mut Emitter) {
    use crate::codegen_support::runtime::data::{
        RANGE_INF_STEP_MSG, RANGE_NAN_STEP_MSG,
        RANGE_NEGATIVE_STEP_MSG, RANGE_STEP_TOO_WIDE_MSG, RANGE_STEP_TYPE_STRING_MSG,
        RANGE_ZERO_STEP_MSG,
    };
    use crate::codegen_support::runtime::exceptions::static_throw::emit_throw_static_exception;

    emitter.blank();
    emitter.comment("--- runtime: range_mixed ---");
    emitter.label_global("__rt_range_mixed");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("push rbx");                                            // callee-saved: array pointer
    emitter.instruction("push r12");                                            // callee-saved: current value (int path)
    emitter.instruction("push r13");                                            // callee-saved: loop index
    emitter.instruction("push r14");                                            // callee-saved: signed traversal step (int path)
    emitter.instruction("push r15");                                            // callee-saved: element count
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for the spill slots
    emitter.instruction("sub rsp, 120");                                        // spill slots; 6 pushes + 120 keeps every call 16-byte aligned under SysV
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save start
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save end
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save the boxed step
    emitter.instruction("mov QWORD PTR [rbp - 72], rcx");                       // save the owns-box flag (fourth argument)
    // -- unbox the step and dispatch on its runtime tag --
    emitter.instruction("mov rax, rdx");                                        // unbox input: boxed step into the result register
    emitter.instruction("call __rt_mixed_unbox");                               // rax = tag, rdi = value_lo, rdx = value_hi
    emitter.instruction("cmp rax, 0");                                          // runtime tag 0 = integer
    emitter.instruction("je __rt_range_mixed_int_step_x86");                    // runtime tag 0/3 = integer
    emitter.instruction("cmp rax, 2");                                          // runtime tag 2 = float
    emitter.instruction("je __rt_range_mixed_float_step_x86");                  // runtime tag 2 = float
    emitter.instruction("cmp rax, 1");                                          // runtime tag 1 = string
    emitter.instruction("je __rt_range_mixed_string_step_x86");                 // runtime tag 1 = string
    emitter.instruction("cmp rax, 3");                                          // runtime tag 3 = bool
    emitter.instruction("je __rt_range_mixed_int_step_x86");                    // bool payload widens to its 0/1 integer
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // reload the boxed step for the legacy cast fallback
    emitter.instruction("call __rt_mixed_cast_int");                            // legacy integer-cast fallback for other payloads
    emitter.instruction("mov rdi, rax");                                        // move the coerced integer into the step payload register
    emitter.instruction("jmp __rt_range_mixed_int_step_x86");                   // integer step classified: store it and continue

    emitter.label("__rt_range_mixed_string_step_x86");
    emitter.instruction("mov rsi, rdx");                                        // pass the string length as the classifier's second argument
    emitter.instruction("call __rt_str_numeric_value");                         // rax = int/float tag, rdi = value, rdx = status
    emitter.instruction("test rdx, rdx");                                       // not a whole-string numeric spelling: TypeError like ZPP
    emitter.instruction("jnz __rt_range_mixed_step_type_error_x86");            // non-numeric string step: TypeError like ZPP
    emitter.instruction("cmp rax, 0");                                          // runtime tag 0 = integer
    emitter.instruction("je __rt_range_mixed_int_step_x86");                    // integral in-range spelling stays an int step
    emitter.instruction("jmp __rt_range_mixed_float_step_x86");                 // any other numeric spelling becomes a float step

    emitter.label("__rt_range_mixed_int_step_x86");
    emitter.instruction("mov QWORD PTR [rbp - 56], 0");                         // is_float = 0
    emitter.instruction("mov QWORD PTR [rbp - 48], rdi");                       // step raw = integer payload
    emitter.instruction("cmp QWORD PTR [rbp - 72], 0");                         // owns-box flag
    emitter.instruction("je __rt_range_mixed_int_step_owned_done_x86");         // no owned box to release
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // release the caller-created step box (x86 decref reads its pointer in rax)
    emitter.instruction("call __rt_decref_mixed");                              // release the boxed step this helper owns
    emitter.label("__rt_range_mixed_int_step_owned_done_x86");
    emitter.instruction("jmp __rt_range_mixed_guards_x86");                     // step classified: run the ValueError guards

    emitter.label("__rt_range_mixed_float_step_x86");
    // an integral in-range float is an integer step for php-src (zend_is_long_compatible)
    emitter.instruction("movq xmm0, rdi");                                      // load the float step
    emitter.instruction("cvttsd2si r9, xmm0");                                  // truncate it; out-of-range values become INT64_MIN
    emitter.instruction("cvtsi2sd xmm1, r9");                                   // convert the truncated step back
    emitter.instruction("ucomisd xmm0, xmm1");                                  // unchanged by the round trip?
    emitter.instruction("jp __rt_range_mixed_float_step_kept_x86");             // NAN: stays a float step
    emitter.instruction("jne __rt_range_mixed_float_step_kept_x86");            // fractional or out of range: stays a float step
    emitter.instruction("mov rdi, r9");                                         // integral: continue with the integer payload
    emitter.instruction("jmp __rt_range_mixed_int_step_x86");                   // classify it as an integer step
    emitter.label("__rt_range_mixed_float_step_kept_x86");
    emitter.instruction("mov QWORD PTR [rbp - 56], 1");                         // is_float = 1
    emitter.instruction("mov QWORD PTR [rbp - 48], rdi");                       // step raw = float bits
    emitter.instruction("cmp QWORD PTR [rbp - 72], 0");                         // owns-box flag
    emitter.instruction("je __rt_range_mixed_float_step_owned_done_x86");       // no owned box to release
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // release the caller-created step box (x86 decref reads its pointer in rax)
    emitter.instruction("call __rt_decref_mixed");                              // release the boxed step this helper owns
    emitter.label("__rt_range_mixed_float_step_owned_done_x86");

    emitter.label("__rt_range_mixed_guards_x86");
    emitter.instruction("mov rcx, QWORD PTR [rbp - 8]");                        // start
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // end
    emitter.instruction("mov r8, QWORD PTR [rbp - 48]");                        // step raw
    emitter.instruction("cmp QWORD PTR [rbp - 56], 0");                         // is_float flag
    emitter.instruction("jne __rt_range_mixed_guards_float_x86");               // float step: float guards
    // int guards
    emitter.instruction("test r8, r8");                                         // step sign check
    emitter.instruction("jz __rt_range_mixed_zero_step_x86");                   // a zero step cannot advance the range
    emitter.instruction("cmp rcx, rdx");                                        // start vs end
    emitter.instruction("jge __rt_range_mixed_int_span_x86");                   // descending or degenerate ranges accept either step sign
    emitter.instruction("test r8, r8");                                         // step sign check
    emitter.instruction("js __rt_range_mixed_negative_step_x86");               // an increasing range rejects a negative step
    emitter.label("__rt_range_mixed_int_span_x86");
    emitter.instruction("cmp rcx, rdx");                                        // start vs end
    emitter.instruction("jle __rt_range_mixed_int_span_asc_x86");               // ascending span = end - start
    emitter.instruction("mov rax, rcx");                                        // span = start - end (descending)
    emitter.instruction("sub rax, rdx");                                        // span = start - end (descending)
    emitter.instruction("jmp __rt_range_mixed_int_span_have_x86");              // span computed: continue with the magnitude checks
    emitter.label("__rt_range_mixed_int_span_asc_x86");
    emitter.instruction("mov rax, rdx");                                        // span = end - start (ascending)
    emitter.instruction("sub rax, rcx");                                        // span = end - start (ascending)
    emitter.label("__rt_range_mixed_int_span_have_x86");
    emitter.instruction("mov r9, r8");                                          // step
    emitter.instruction("mov r10, r8");                                         // copy the step before deriving its magnitude
    emitter.instruction("sar r10, 63");                                         // sign mask in r10
    emitter.instruction("xor r9, r10");                                         // flip the payload bits when the step was negative
    emitter.instruction("sub r9, r10");                                         // finish the two's-complement magnitude in r9 = |step|
    emitter.instruction("cmp rcx, rdx");                                        // start vs end
    emitter.instruction("je __rt_range_mixed_int_count_x86");                   // start == end always yields the single-element range
    emitter.instruction("cmp r9, rax");                                         // unsigned compare: |step| vs span
    emitter.instruction("ja __rt_range_mixed_too_wide_x86");                    // unsigned: |step| > span rejects the range
    emitter.label("__rt_range_mixed_int_count_x86");
    emitter.instruction("xor rdx, rdx");                                        // unsigned divide span / |step|
    emitter.instruction("div r9");                                              // unsigned divide span / |step|
    emitter.instruction("cmp rax, 0x3fffffff");                                 // php-src refuses (high-low)/|step| >= 2^30 - 1 = 1073741823
    emitter.instruction("jae __rt_range_mixed_size_fail_x86");                  // oversized: catchable interpolated ValueError, like the int-step path
    emitter.instruction("add rax, 1");                                          // inclusive element count
    emitter.instruction("jz __rt_range_mixed_size_fail_x86");                   // a wrapped count means the interval overflowed
    emitter.instruction("jmp __rt_range_mixed_alloc_x86");                      // the count fits an array: allocate and fill
    // float guards
    emitter.label("__rt_range_mixed_guards_float_x86");
    // php-src rejects a non-finite step before any other check
    emitter.instruction("mov rax, r8");                                         // copy the step bits
    emitter.instruction("btr rax, 63");                                         // drop the sign: PHP reports -INF as INF
    emitter.instruction("mov r9, 0x7ff0000000000000");                          // infinity as IEEE-754 bits
    emitter.instruction("cmp rax, r9");                                         // classify the step magnitude
    emitter.instruction("je __rt_range_mixed_inf_step_x86");                    // an infinite step cannot advance the range
    emitter.instruction("ja __rt_range_mixed_nan_step_x86");                    // bit patterns above infinity are NAN
    emitter.instruction("movq xmm0, r8");                                       // step_f
    emitter.instruction("pxor xmm1, xmm1");                                     // zero the comparison register
    emitter.instruction("ucomisd xmm0, xmm1");                                  // compare the step against zero
    emitter.instruction("je __rt_range_mixed_zero_step_x86");                   // a zero step cannot advance the range
    emitter.instruction("cmp rcx, rdx");                                        // start vs end
    emitter.instruction("jge __rt_range_mixed_float_span_x86");                 // descending or degenerate ranges accept either step sign
    emitter.instruction("ucomisd xmm0, xmm1");                                  // compare the step against zero
    emitter.instruction("jb __rt_range_mixed_negative_step_x86");               // an increasing range rejects a negative step
    emitter.label("__rt_range_mixed_float_span_x86");
    emitter.instruction("cvtsi2sd xmm1, rdx");                                  // end_f
    emitter.instruction("cvtsi2sd xmm2, rcx");                                  // start_f
    emitter.instruction("subsd xmm1, xmm2");                                    // span_f = end_f - start_f
    emitter.instruction("mov rax, 0x7fffffffffffffff");                         // load the double sign-mask bits
    emitter.instruction("movq xmm3, rax");                                      // load the threshold bits into an XMM register
    emitter.instruction("andpd xmm1, xmm3");                                    // span_f = |end_f - start_f|
    emitter.instruction("movq xmm2, r8");                                       // step bits into an XMM register
    emitter.instruction("andpd xmm2, xmm3");                                    // |step|
    emitter.instruction("ucomisd xmm2, xmm1");                                  // |step| vs span
    emitter.instruction("jbe __rt_range_mixed_float_count_x86");                // a step within the span needs no wide guard
    emitter.instruction("cmp rcx, rdx");                                        // start vs end
    emitter.instruction("je __rt_range_mixed_float_count_x86");                 // start == end always yields the single-element range
    emitter.instruction("jmp __rt_range_mixed_too_wide_x86");                   // |step| exceeds the span: too-wide ValueError
    emitter.label("__rt_range_mixed_float_count_x86");
    emitter.instruction("divsd xmm1, xmm2");                                    // span / |step|
    emitter.instruction("roundsd xmm1, xmm1, 1");                               // floor
    emitter.instruction("mov rax, 0x3ff0000000000000");                         // 1.0
    emitter.instruction("movq xmm2, rax");                                      // load the 1.0 bits into an XMM register
    emitter.instruction("addsd xmm1, xmm2");                                    // inclusive element count
    emitter.instruction("ucomisd xmm1, xmm2");                                  // count >= 1?
    emitter.instruction("jb __rt_range_mixed_size_fail_x86");                   // count below 1 means the interval overflowed
    emitter.instruction("mov rax, 0x41d0000000000000");                         // 2^30 as IEEE-754 bits
    emitter.instruction("movq xmm3, rax");                                      // load the threshold bits into an XMM register
    emitter.instruction("ucomisd xmm1, xmm3");                                  // count vs threshold
    emitter.instruction("jae __rt_range_mixed_size_fail_x86");                  // count >= 2^30: oversized, catchable ValueError like the int-step path
    emitter.instruction("cvttsd2si rax, xmm1");                                 // count as an integer

    emitter.label("__rt_range_mixed_alloc_x86");
    emitter.instruction("mov QWORD PTR [rbp - 64], rax");                       // save count
    emitter.instruction("mov r15, rax");                                        // r15 = count
    emitter.instruction("mov rdi, rax");                                        // capacity = count
    emitter.instruction("mov rsi, 8");                                          // 8-byte boxed-cell slots
    emitter.instruction("call __rt_array_new");                                 // allocate the indexed array payload
    emitter.instruction("mov rbx, rax");                                        // rbx = array
    emitter.instruction("mov r10, QWORD PTR [rbx - 8]");                        // stamp the header value_type byte as 7 (boxed Mixed cells)
    emitter.instruction("mov r12, 0xffffffff000080ff");                         // header mask preserving the low value_type byte
    emitter.instruction("and r10, r12");                                        // mask the header word down to the preserved low bytes
    emitter.instruction("mov r12, 7");                                          // value_type 7 = boxed Mixed cells
    emitter.instruction("shl r12, 8");                                          // shift the value_type byte into position
    emitter.instruction("or r10, r12");                                         // stamp the value_type byte into the header
    emitter.instruction("mov QWORD PTR [rbx - 8], r10");                        // store the stamped array header
    emitter.instruction("mov rcx, QWORD PTR [rbp - 8]");                        // start
    emitter.instruction("mov r8, QWORD PTR [rbp - 48]");                        // step raw
    emitter.instruction("cmp QWORD PTR [rbp - 56], 0");                         // is_float flag
    emitter.instruction("jne __rt_range_mixed_fill_float_x86");                 // float fill path
    // int fill: r12 = current, r14 = signed step, r13 = i
    emitter.instruction("mov r12, rcx");                                        // current = start
    emitter.instruction("mov r14, r8");                                         // signed traversal step starts from the raw step
    emitter.instruction("mov r10, r8");                                         // copy the step before deriving its magnitude
    emitter.instruction("sar r10, 63");                                         // sign mask
    emitter.instruction("xor r14, r10");                                        // flip the payload bits when the step was negative
    emitter.instruction("sub r14, r10");                                        // r14 = |step|
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // end
    emitter.instruction("cmp rcx, rax");                                        // start vs end
    emitter.instruction("jle __rt_range_mixed_int_step_signed_x86");            // ascending walk keeps +|step|
    emitter.instruction("neg r14");                                             // descending walks by -|step|
    emitter.label("__rt_range_mixed_int_step_signed_x86");
    emitter.instruction("xor r13, r13");                                        // i = 0
    emitter.label("__rt_range_mixed_loop_int_x86");
    emitter.instruction("cmp r13, r15");                                        // loop index vs element count
    emitter.instruction("jge __rt_range_mixed_done_x86");                       // all elements boxed: publish the result
    emitter.instruction("xor eax, eax");                                        // runtime tag 0 = integer
    emitter.instruction("mov rdi, r12");                                        // value = current
    emitter.instruction("xor rsi, rsi");                                        // high word of the payload is zero
    emitter.instruction("call __rt_mixed_from_value");                          // box the current element as a Mixed cell
    emitter.instruction("lea r10, [rbx + 24]");                                 // data base
    emitter.instruction("mov QWORD PTR [r10 + r13 * 8], rax");                  // data[i] = boxed current
    emitter.instruction("add r12, r14");                                        // current += signed step
    emitter.instruction("add r13, 1");                                          // advance the loop index
    emitter.instruction("jmp __rt_range_mixed_loop_int_x86");                   // next int element
    // float fill: xmm8 = current, xmm9 = signed step, r13 = i
    emitter.label("__rt_range_mixed_fill_float_x86");
    emitter.instruction("cvtsi2sd xmm8, rcx");                                  // current = (double)start
    emitter.instruction("movq xmm9, r8");                                       // signed traversal step starts from the raw step bits
    emitter.instruction("mov rax, 0x7fffffffffffffff");                         // load the double sign-mask bits
    emitter.instruction("movq xmm10, rax");                                     // load the mask bits into an XMM register
    emitter.instruction("andpd xmm9, xmm10");                                   // |step|
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // end
    emitter.instruction("cmp rcx, rax");                                        // start vs end
    emitter.instruction("jle __rt_range_mixed_float_step_signed_x86");          // ascending walk keeps +|step|
    emitter.instruction("mov rax, 0x8000000000000000");                         // sign-bit mask
    emitter.instruction("movq xmm10, rax");                                     // load the mask bits into an XMM register
    emitter.instruction("xorpd xmm9, xmm10");                                   // descending walks by -|step|
    emitter.label("__rt_range_mixed_float_step_signed_x86");
    emitter.instruction("xor r13, r13");                                        // i = 0
    emitter.label("__rt_range_mixed_loop_float_x86");
    emitter.instruction("cmp r13, r15");                                        // loop index vs element count
    emitter.instruction("jge __rt_range_mixed_done_x86");                       // all elements boxed: publish the result
    emitter.instruction("movq rdi, xmm8");                                      // value = current float bits
    emitter.instruction("mov rax, 2");                                          // runtime tag 2 = float
    emitter.instruction("xor rsi, rsi");                                        // high word of the payload is zero
    emitter.instruction("call __rt_mixed_from_value");                          // box the current element as a Mixed cell
    emitter.instruction("lea r10, [rbx + 24]");                                 // data base
    emitter.instruction("mov QWORD PTR [r10 + r13 * 8], rax");                  // data[i] = boxed current
    emitter.instruction("addsd xmm8, xmm9");                                    // current += signed step
    emitter.instruction("add r13, 1");                                          // advance the loop index
    emitter.instruction("jmp __rt_range_mixed_loop_float_x86");                 // next float element

    emitter.label("__rt_range_mixed_done_x86");
    emitter.instruction("mov rax, rbx");                                        // return the array
    emitter.instruction("mov QWORD PTR [rax], r15");                            // publish the logical length
    emitter.instruction("add rsp, 120");                                        // release the spill slots
    emitter.instruction("pop r15");                                             // restore callee-saved register
    emitter.instruction("pop r14");                                             // restore callee-saved register
    emitter.instruction("pop r13");                                             // restore callee-saved register
    emitter.instruction("pop r12");                                             // restore callee-saved register
    emitter.instruction("pop rbx");                                             // restore callee-saved register
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the built array to the caller

    // -- throw paths: tear the frame down, then raise --
    emitter.label("__rt_range_mixed_zero_step_x86");
    emitter.instruction("add rsp, 120");                                        // release the spill slots
    emitter.instruction("pop r15");                                             // restore callee-saved register
    emitter.instruction("pop r14");                                             // restore callee-saved register
    emitter.instruction("pop r13");                                             // restore callee-saved register
    emitter.instruction("pop r12");                                             // restore callee-saved register
    emitter.instruction("pop rbx");                                             // restore callee-saved register
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emit_throw_static_exception(emitter, "_spl_value_error_class_id", "_range_zero_step_msg", RANGE_ZERO_STEP_MSG.len());
    emitter.label("__rt_range_mixed_negative_step_x86");
    emitter.instruction("add rsp, 120");                                        // release the spill slots
    emitter.instruction("pop r15");                                             // restore callee-saved register
    emitter.instruction("pop r14");                                             // restore callee-saved register
    emitter.instruction("pop r13");                                             // restore callee-saved register
    emitter.instruction("pop r12");                                             // restore callee-saved register
    emitter.instruction("pop rbx");                                             // restore callee-saved register
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emit_throw_static_exception(emitter, "_spl_value_error_class_id", "_range_negative_step_msg", RANGE_NEGATIVE_STEP_MSG.len());
    emitter.label("__rt_range_mixed_too_wide_x86");
    emitter.instruction("add rsp, 120");                                        // release the spill slots
    emitter.instruction("pop r15");                                             // restore callee-saved register
    emitter.instruction("pop r14");                                             // restore callee-saved register
    emitter.instruction("pop r13");                                             // restore callee-saved register
    emitter.instruction("pop r12");                                             // restore callee-saved register
    emitter.instruction("pop rbx");                                             // restore callee-saved register
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emit_throw_static_exception(emitter, "_spl_value_error_class_id", "_range_step_too_wide_msg", RANGE_STEP_TOO_WIDE_MSG.len());
    emitter.label("__rt_range_mixed_inf_step_x86");
    emitter.instruction("add rsp, 120");                                        // release the spill slots
    emitter.instruction("pop r15");                                             // restore callee-saved register
    emitter.instruction("pop r14");                                             // restore callee-saved register
    emitter.instruction("pop r13");                                             // restore callee-saved register
    emitter.instruction("pop r12");                                             // restore callee-saved register
    emitter.instruction("pop rbx");                                             // restore callee-saved register
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emit_throw_static_exception(emitter, "_spl_value_error_class_id", "_range_inf_step_msg", RANGE_INF_STEP_MSG.len());
    emitter.label("__rt_range_mixed_nan_step_x86");
    emitter.instruction("add rsp, 120");                                        // release the spill slots
    emitter.instruction("pop r15");                                             // restore callee-saved register
    emitter.instruction("pop r14");                                             // restore callee-saved register
    emitter.instruction("pop r13");                                             // restore callee-saved register
    emitter.instruction("pop r12");                                             // restore callee-saved register
    emitter.instruction("pop rbx");                                             // restore callee-saved register
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emit_throw_static_exception(emitter, "_spl_value_error_class_id", "_range_nan_step_msg", RANGE_NAN_STEP_MSG.len());
    emitter.label("__rt_range_mixed_step_type_error_x86");
    emitter.instruction("cmp QWORD PTR [rbp - 72], 0");                         // owns-box flag
    emitter.instruction("je __rt_range_mixed_step_type_error_owned_done_x86");  // no owned box to release
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // release the caller-created step box before throwing (x86 decref reads rax)
    emitter.instruction("call __rt_decref_mixed");                              // release the boxed step this helper owns
    emitter.label("__rt_range_mixed_step_type_error_owned_done_x86");
    emitter.instruction("add rsp, 120");                                        // release the spill slots
    emitter.instruction("pop r15");                                             // restore callee-saved register
    emitter.instruction("pop r14");                                             // restore callee-saved register
    emitter.instruction("pop r13");                                             // restore callee-saved register
    emitter.instruction("pop r12");                                             // restore callee-saved register
    emitter.instruction("pop rbx");                                             // restore callee-saved register
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emit_throw_static_exception(emitter, "_spl_type_error_class_id", "_range_step_type_string_msg", RANGE_STEP_TYPE_STRING_MSG.len());

    // -- oversized range: catchable ValueError with the interpolated interval, like the int-step path --
    emitter.label("__rt_range_mixed_size_fail_x86");
    // the step box was already released by the int/float step classification above
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // start
    emitter.instruction("mov rcx, QWORD PTR [rbp - 16]");                       // end
    emitter.instruction("mov rdx, QWORD PTR [rbp - 48]");                       // step raw
    emitter.instruction("mov r11, QWORD PTR [rbp - 56]");                       // is_float
    emitter.instruction("mov rdi, rax");                                        // stage start as the low endpoint
    emitter.instruction("mov rsi, rcx");                                        // stage end as the high endpoint
    emitter.instruction("cmp rax, rcx");                                        // normalize the endpoints smallest-first
    emitter.instruction("cmovg rdi, rcx");                                      // low into the first message argument
    emitter.instruction("cmovg rsi, rax");                                      // high into the second message argument
    emitter.instruction("add rsp, 120");                                        // release the spill slots
    emitter.instruction("pop r15");                                             // restore callee-saved register
    emitter.instruction("pop r14");                                             // restore callee-saved register
    emitter.instruction("pop r13");                                             // restore callee-saved register
    emitter.instruction("pop r12");                                             // restore callee-saved register
    emitter.instruction("pop rbx");                                             // restore callee-saved register
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("test r11, r11");                                       // is the step fractional?
    emitter.instruction("jnz __rt_range_mixed_size_fail_float_x86");            // a fractional step takes php-src's float wording
    emitter.instruction("mov r10, rdx");                                        // copy the step before deriving its magnitude
    emitter.instruction("sar r10, 63");                                         // sign mask
    emitter.instruction("xor rdx, r10");                                        // flip the payload bits when the step was negative
    emitter.instruction("sub rdx, r10");                                        // rdx = |step| for an integer step
    emitter.instruction("jmp __rt_range_size_value_error");                     // throws the integer form; never returns
    emitter.label("__rt_range_mixed_size_fail_float_x86");
    emitter.instruction("btr rdx, 63");                                         // clear the sign bit: |step| as double bits
    emitter.instruction("jmp __rt_range_size_value_error_float");               // throws the float form; never returns
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::emit::Emitter;
    use crate::codegen_support::platform::Target;

    /// Every supported target emits the `__rt_range_mixed` helper with its classifier,
    /// boxing, guard-throw, and size-error symbols, plus the shared oversized-range
    /// `ValueError` message builder (#3138).
    #[test]
    fn range_mixed_helper_emitted_on_every_supported_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_range(&mut emitter);
            let output = emitter.output();
            for needle in [
                "__rt_range_mixed:",
                "__rt_range_size_value_error:",
                "__rt_str_numeric_value",
                "__rt_mixed_from_value",
                "__rt_decref_mixed",
                "__rt_str_persist",
                "_range_zero_step_msg",
                "_range_negative_step_msg",
                "_range_step_too_wide_msg",
                "_range_inf_step_msg",
                "_range_nan_step_msg",
                "_range_step_type_string_msg",
                "_range_size_err_msg",
                "__rt_range_size_value_error_float:",
                "_range_size_int_fmt",
                "_range_size_float_fmt",
            ] {
                assert!(output.contains(needle), "{name}: {needle}");
            }
        }
    }
}
