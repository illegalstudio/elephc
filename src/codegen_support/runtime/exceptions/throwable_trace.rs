//! Purpose:
//! Captures a Throwable's stack trace once, stores it beside its creation line, and renders
//! `Exception::__toString()` / `Error::__toString()` from it.
//!
//! Called from:
//! - Both `new` lowerings (compact and ordinary Throwables), `__rt_throw_current` for errors the
//!   runtime synthesizes, the trace getters, the uncaught report and the `__toString` bodies.
//!
//! Key details:
//! - PHP records the trace when the object is CREATED, so the activation chain is rendered then;
//!   the frames are gone by the time a `catch` block asks for the text.
//! - The trace reference lives in bits 32..=62 of the creation-line word, which no PHP property
//!   and no layout table can see: `0` = not captured, `1` = captured with only `#0 {main}`,
//!   anything else = `(cell - _heap_buf) >> 3` of an owned boxed string. The largest supported
//!   heap is 1 GiB, so the offset always fits. `__rt_object_free_deep` releases the cell.
//! - A Throwable created outside the main script also names its file there: the cell's text is
//!   then `NUL file NUL trace`, while a plain trace always starts with `#`.
//! - Text is collected through the `print_r` capture buffer, whose state, the concat cursor, the
//!   fatal route and the collector suppression are saved and restored: a Throwable can be created
//!   in the middle of a concatenation, a `print_r(..., true)` or a deep release.
//! - The frame readers own every register, so the capture preserves all callee-saved ones.

use crate::codegen_support::sentinels::{
    emit_branch_if_null_container, THROWABLE_CREATION_LINE_OFFSET,
};
use crate::codegen_support::value_boxing::emit_box_current_owned_value_as_mixed;
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};
use crate::types::PhpType;

/// Frame slot of the receiver.
const OBJECT: usize = 8;
/// Frame slot of the metadata word's address (capture) or of the chain length (rendering).
const WORD: usize = 16;
/// Frame slots of the captured string pointer and length.
const TEXT: (usize, usize) = (24, 32);
/// Process globals the capture borrows, with the frame slot that keeps the caller's value.
const STATE: [(&str, usize); 7] = [
    ("_print_r_ptr", 40),
    ("_print_r_cap", 48),
    ("_print_r_off", 56),
    ("_print_r_mode", 64),
    ("_concat_off", 72),
    ("_rt_fatal_route", 80),
    ("_gc_release_suppressed", 88),
];
/// Frame slots of the borrowed file name and its length; a zero length means the main script.
const FILE: (usize, usize) = (96, 104);
/// First frame slot of the callee-saved register area.
const SAVED_REGISTERS: usize = 112;
/// Frame size covering every slot above on both architectures.
const FRAME: usize = 272;

/// Byte length of `"#0 {main}"`, the trace of a Throwable created outside every function.
const MAIN_TRACE_LEN: i64 = 9;

/// Emits the metadata lookup, the capture, the borrowed and owned trace readers and the
/// `__toString` renderer.
pub fn emit_throwable_trace(emitter: &mut Emitter) {
    emit_word_address(emitter);
    emit_trace_cell(emitter);
    emit_capture_thrown(emitter);
    emit_capture(emitter);
    emit_trace_borrowed(emitter);
    emit_file_borrowed(emitter);
    emit_trace_owned(emitter);
    emit_trace_release(emitter);
    emit_to_string(emitter);
}

/// Returns every callee-saved register a frame reader may overwrite.
fn callee_saved(emitter: &Emitter) -> &'static [&'static str] {
    match emitter.target.arch {
        Arch::AArch64 => &[
            "x19", "x20", "x21", "x22", "x23", "x24", "x25", "x26", "x27", "x28", "d8", "d9",
            "d10", "d11", "d12", "d13", "d14", "d15",
        ],
        Arch::X86_64 => &["rbx", "r12", "r13", "r14", "r15"],
    }
}

/// Parks the borrowed process state and starts an empty capture.
fn begin_capture(emitter: &mut Emitter) {
    let scratch = abi::secondary_scratch_reg(emitter);
    for (symbol, slot) in STATE {
        abi::emit_load_symbol_to_reg(emitter, scratch, symbol, 0);
        abi::store_at_offset(emitter, scratch, slot);
    }
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction("orr x10, x10, #1"),               // printing arguments must not start a collection whose destructors echo into the trace
        Arch::X86_64 => emitter.instruction("or r10, 1"),                       // printing arguments must not start a collection whose destructors echo into the trace
    }
    abi::emit_store_reg_to_symbol(emitter, scratch, "_gc_release_suppressed", 0);
    for symbol in ["_print_r_ptr", "_print_r_cap", "_print_r_off", "_rt_fatal_route"] {
        abi::emit_store_zero_to_symbol(emitter, symbol, 0);
    }
    abi::emit_load_int_immediate(emitter, scratch, 1);
    abi::emit_store_reg_to_symbol(emitter, scratch, "_print_r_mode", 0);
}

/// Detaches the captured text into the `TEXT` slots and puts the parked state back.
fn finish_capture(emitter: &mut Emitter) {
    let (pointer, length) = abi::string_result_regs(emitter);
    abi::emit_call_label(emitter, "__rt_pr_finish");
    abi::store_at_offset(emitter, pointer, TEXT.0);
    abi::store_at_offset(emitter, length, TEXT.1);
    restore_state(emitter);
}

/// Puts the parked capture, concat, route and collector state back.
fn restore_state(emitter: &mut Emitter) {
    let scratch = abi::secondary_scratch_reg(emitter);
    for (symbol, slot) in STATE {
        abi::load_at_offset(emitter, scratch, slot);
        abi::emit_store_reg_to_symbol(emitter, scratch, symbol, 0);
    }
}

/// Emits `__rt_throwable_word_address`: Throwable in the integer result register, address of its
/// creation-line word back in the same register, or zero when the value carries none (null, a
/// private cancellation marker, a class without construction metadata).
fn emit_word_address(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: throwable_word_address ---");
    emitter.label_global("__rt_throwable_word_address");
    match emitter.target.arch {
        Arch::AArch64 => {
            emit_branch_if_null_container(emitter, "x0", "x9", "__rt_throwable_word_missing");
            // The class id stays out of x9, the scratch register of the symbol loads below.
            emitter.instruction("ldr x11, [x0]");                               // runtime class id
            abi::emit_load_symbol_to_reg(emitter, "x10", "_class_gc_desc_count", 0);
            emitter.instruction("cmp x11, x10");                                // private markers use negative class words
            emitter.instruction("b.hs __rt_throwable_word_missing");            // never index the layout table out of bounds
            emitter.instruction("ldurb w10, [x0, #-8]");                        // physical heap kind without collector bits
            emitter.instruction("cmp w10, #6");                                 // kind six is the compact Throwable payload
            emitter.instruction("b.eq __rt_throwable_word_compact");            // which reserves a fixed metadata word
            abi::emit_symbol_address(emitter, "x10", "_class_throwable_line_offsets");
            emitter.instruction("ldr x10, [x10, x11, lsl #3]");                 // private word beyond the PHP properties
            emitter.instruction("cbz x10, __rt_throwable_word_missing");        // not a Throwable class
            emitter.instruction("add x0, x0, x10");                             // address of the ordinary object's word
            emitter.instruction("ret");                                         // return the borrowed metadata address
            emitter.label("__rt_throwable_word_compact");
            emitter.instruction(&format!("add x0, x0, #{THROWABLE_CREATION_LINE_OFFSET}")); // address of the compact payload's word
            emitter.instruction("ret");                                         // return the borrowed metadata address
            emitter.label("__rt_throwable_word_missing");
            emitter.instruction("mov x0, #0");                                  // this value cannot carry a trace
        }
        Arch::X86_64 => {
            emit_branch_if_null_container(emitter, "rax", "r10", "__rt_throwable_word_missing");
            emitter.instruction("mov r10, QWORD PTR [rax]");                    // runtime class id
            abi::emit_load_symbol_to_reg(emitter, "r11", "_class_gc_desc_count", 0);
            emitter.instruction("cmp r10, r11");                                // private markers use negative class words
            emitter.instruction("jae __rt_throwable_word_missing");             // never index the layout table out of bounds
            emitter.instruction("cmp BYTE PTR [rax - 8], 6");                   // kind six is the compact Throwable payload
            emitter.instruction("je __rt_throwable_word_compact");              // which reserves a fixed metadata word
            abi::emit_symbol_address(emitter, "r11", "_class_throwable_line_offsets");
            emitter.instruction("mov r11, QWORD PTR [r11 + r10 * 8]");          // private word beyond the PHP properties
            emitter.instruction("test r11, r11");                               // does this class reserve construction metadata?
            emitter.instruction("jz __rt_throwable_word_missing");              // not a Throwable class
            emitter.instruction("add rax, r11");                                // address of the ordinary object's word
            emitter.instruction("ret");                                         // return the borrowed metadata address
            emitter.label("__rt_throwable_word_compact");
            emitter.instruction(&format!("add rax, {THROWABLE_CREATION_LINE_OFFSET}")); // address of the compact payload's word
            emitter.instruction("ret");                                         // return the borrowed metadata address
            emitter.label("__rt_throwable_word_missing");
            emitter.instruction("xor eax, eax");                                // this value cannot carry a trace
        }
    }
    emitter.instruction("ret");                                                 // report the missing metadata word
}

/// Emits `__rt_throwable_trace_cell`: Throwable in the integer result register, its borrowed
/// trace cell back in the same register, or zero when only `#0 {main}` applies.
fn emit_trace_cell(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: throwable_trace_cell ---");
    emitter.label_global("__rt_throwable_trace_cell");
    abi::emit_frame_prologue(emitter, 16);
    abi::emit_call_label(emitter, "__rt_throwable_word_address");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("cbz x0, __rt_throwable_trace_cell_done");      // no metadata word: no stored trace
            emitter.instruction("ldr x0, [x0]");                                // creation line, trace reference and scanned flag
            emitter.instruction("ubfx x0, x0, #32, #31");                       // isolate the trace reference
            emitter.instruction("cmp x0, #1");                                  // zero and one carry no cell
            emitter.instruction("b.ls __rt_throwable_trace_cell_none");         // only `#0 {main}` applies
            abi::emit_symbol_address(emitter, "x9", "_heap_buf");
            emitter.instruction("add x0, x9, x0, lsl #3");                      // rebuild the cell address from its heap offset
            emitter.instruction("b __rt_throwable_trace_cell_done");            // return the borrowed cell
            emitter.label("__rt_throwable_trace_cell_none");
            emitter.instruction("mov x0, #0");                                  // report that no cell is stored
        }
        Arch::X86_64 => {
            emitter.instruction("test rax, rax");                               // does the value carry a metadata word?
            emitter.instruction("jz __rt_throwable_trace_cell_done");           // no metadata word: no stored trace
            emitter.instruction("mov rax, QWORD PTR [rax]");                    // creation line, trace reference and scanned flag
            emitter.instruction("btr rax, 63");                                 // drop the scanned-buffer flag
            emitter.instruction("shr rax, 32");                                 // isolate the trace reference
            emitter.instruction("cmp rax, 1");                                  // zero and one carry no cell
            emitter.instruction("jbe __rt_throwable_trace_cell_none");          // only `#0 {main}` applies
            abi::emit_symbol_address(emitter, "r10", "_heap_buf");
            emitter.instruction("lea rax, [r10 + rax * 8]");                    // rebuild the cell address from its heap offset
            emitter.instruction("jmp __rt_throwable_trace_cell_done");          // return the borrowed cell
            emitter.label("__rt_throwable_trace_cell_none");
            emitter.instruction("xor eax, eax");                                // report that no cell is stored
        }
    }
    emitter.label("__rt_throwable_trace_cell_done");
    abi::emit_frame_restore(emitter, 16);
    abi::emit_return(emitter);
}

/// Returns the registers that pass a file name to `__rt_throwable_capture_trace_at`.
pub(crate) fn capture_file_regs(emitter: &Emitter) -> (&'static str, &'static str) {
    match emitter.target.arch {
        Arch::AArch64 => ("x1", "x2"),
        Arch::X86_64 => ("rdi", "rsi"),
    }
}

/// Emits `__rt_throwable_capture_thrown`: capture the trace of the Throwable being thrown.
///
/// Every `new` captures its own trace, so a Throwable that still lacks one here was built by the
/// runtime. A line in it was read from the published call site, whose file belongs to it too;
/// without a line the origin is unknown and the file stays the main script.
fn emit_capture_thrown(emitter: &mut Emitter) {
    let (file, file_length) = capture_file_regs(emitter);
    emitter.blank();
    emitter.comment("--- runtime: throwable_capture_thrown ---");
    emitter.label_global("__rt_throwable_capture_thrown");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("stp x29, x30, [sp, #-32]!");                   // keep the caller's linkage across the metadata lookup
            emitter.instruction("str x0, [sp, #16]");                           // and the thrown value
            abi::emit_call_label(emitter, "__rt_throwable_word_address");
            emitter.instruction("cbz x0, __rt_throwable_capture_thrown_word");  // a value without metadata has no line
            emitter.instruction("ldr w0, [x0]");                                // the low half of the word is the creation line
            emitter.label("__rt_throwable_capture_thrown_word");
            emitter.instruction("mov x3, x0");                                  // keep the line while the thrown value returns to its register
            emitter.instruction("ldr x0, [sp, #16]");                           // the capture takes the thrown value
            emitter.instruction("ldp x29, x30, [sp], #32");                     // the capture returns straight to the caller
            emitter.instruction("cbz x3, __rt_throwable_capture_thrown_unknown"); // no call site stamped this Throwable
        }
        Arch::X86_64 => {
            emitter.instruction("push rax");                                    // keep the thrown value across the metadata lookup
            abi::emit_call_label(emitter, "__rt_throwable_word_address");
            emitter.instruction("test rax, rax");                               // does the value carry metadata?
            emitter.instruction("jz __rt_throwable_capture_thrown_word");       // a value without metadata has no line
            emitter.instruction("mov eax, DWORD PTR [rax]");                    // the low half of the word is the creation line
            emitter.label("__rt_throwable_capture_thrown_word");
            emitter.instruction("mov r10, rax");                                // keep the line while the thrown value returns to its register
            emitter.instruction("pop rax");                                     // the capture takes the thrown value
            emitter.instruction("test r10, r10");                               // did a call site stamp this Throwable?
            emitter.instruction("jz __rt_throwable_capture_thrown_unknown");    // no: its origin stays unknown
        }
    }
    abi::emit_load_symbol_to_reg(emitter, file, "_php_diagnostic_file", 0);
    abi::emit_load_symbol_to_reg(emitter, file_length, "_php_diagnostic_file_len", 0);
    abi::emit_jump(emitter, "__rt_throwable_capture_trace_at");
    emitter.label("__rt_throwable_capture_thrown_unknown");
    abi::emit_jump(emitter, "__rt_throwable_capture_trace");
}

/// Emits `__rt_throwable_capture_trace` and `__rt_throwable_capture_trace_at`: render the live
/// PHP frames into the Throwable once.
///
/// The Throwable arrives and returns in the integer result register, borrowed; every
/// callee-saved register survives. A second call, null, and a value without metadata are no-ops.
/// The `_at` entry also takes the borrowed name of the file that created the Throwable, in
/// `capture_file_regs()`; the plain entry stands for the main script.
fn emit_capture(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    let arm = emitter.target.arch == Arch::AArch64;
    emitter.blank();
    emitter.comment("--- runtime: throwable_capture_trace ---");
    let (file, file_length) = capture_file_regs(emitter);
    emitter.label_global("__rt_throwable_capture_trace");
    abi::emit_load_int_immediate(emitter, file_length, 0);
    // Runtime helpers are linked one by one, so an entry never falls through into the next.
    abi::emit_jump(emitter, "__rt_throwable_capture_trace_at");
    emitter.blank();
    emitter.comment("--- runtime: throwable_capture_trace_at ---");
    emitter.label_global("__rt_throwable_capture_trace_at");
    abi::emit_frame_prologue(emitter, FRAME);
    abi::store_at_offset(emitter, result, OBJECT);
    abi::store_at_offset(emitter, file, FILE.0);
    abi::store_at_offset(emitter, file_length, FILE.1);

    // -- skip values that cannot carry a trace or already do --
    abi::emit_call_label(emitter, "__rt_throwable_word_address");
    abi::store_at_offset(emitter, result, WORD);
    if arm {
        emitter.instruction("cbz x0, __rt_throwable_capture_done");             // null, a private marker, or a class without metadata
        emitter.instruction("ldr x9, [x0]");                                    // creation line, trace reference and scanned flag
        emitter.instruction("ubfx x10, x9, #32, #31");                          // isolate the trace reference
        emitter.instruction("cbnz x10, __rt_throwable_capture_done");           // PHP records the trace once, at creation
        emitter.instruction("orr x9, x9, #0x100000000");                        // assume the common `#0 {main}` trace
        emitter.instruction("str x9, [x0]");                                    // which needs no allocation at all
    } else {
        emitter.instruction("test rax, rax");                                   // can this value carry a trace?
        emitter.instruction("jz __rt_throwable_capture_done");                  // null, a private marker, or a class without metadata
        emitter.instruction("mov r10, QWORD PTR [rax]");                        // creation line, trace reference and scanned flag
        emitter.instruction("mov r11, r10");                                    // keep the full word while testing its reference
        emitter.instruction("btr r11, 63");                                     // drop the scanned-buffer flag
        emitter.instruction("shr r11, 32");                                     // isolate the trace reference
        emitter.instruction("jnz __rt_throwable_capture_done");                 // PHP records the trace once, at creation
        emitter.instruction("bts r10, 32");                                     // assume the common `#0 {main}` trace
        emitter.instruction("mov QWORD PTR [rax], r10");                        // which needs no allocation at all
    }

    // -- the main script is every Throwable's default file --
    let (published, main) = if arm { ("x10", "x11") } else { ("r10", "r11") };
    abi::load_at_offset(emitter, published, FILE.0);
    abi::emit_symbol_address(emitter, main, "_script_source_file");
    emitter.instruction(&format!("cmp {published}, {main}"));                   // did a call site publish the main script?
    emitter.instruction(if arm {
        "b.ne __rt_throwable_capture_file_known"
    } else {
        "jne __rt_throwable_capture_file_known"
    });                                                                         // any other file is recorded with the trace
    abi::emit_load_int_immediate(emitter, published, 0);
    abi::store_at_offset(emitter, published, FILE.1);
    emitter.label("__rt_throwable_capture_file_known");

    // -- render the synthetic builtin frame and every live activation --
    for (index, register) in callee_saved(emitter).iter().enumerate() {
        abi::store_at_offset(emitter, register, SAVED_REGISTERS + index * 8);
    }
    begin_capture(emitter);

    // -- a file other than the main script goes first, between two NUL bytes --
    abi::load_at_offset(emitter, result, FILE.1);
    abi::emit_branch_if_int_result_zero(emitter, "__rt_throwable_capture_frames");
    write_symbol(emitter, "_throwable_file_mark", 1);
    abi::load_at_offset(emitter, abi::int_arg_reg_name(emitter.target, 0), FILE.0);
    abi::load_at_offset(emitter, abi::int_arg_reg_name(emitter.target, 1), FILE.1);
    abi::emit_call_label(emitter, "__rt_stdout_write");
    write_symbol(emitter, "_throwable_file_mark", 1);
    emitter.label("__rt_throwable_capture_frames");
    abi::load_at_offset(emitter, result, OBJECT);
    abi::emit_call_label(emitter, "__rt_uncaught_write_internal_frame");
    abi::emit_call_label(emitter, "__rt_uncaught_write_trace");
    abi::store_at_offset(emitter, result, TEXT.0);
    if arm {
        abi::load_at_offset(emitter, "x9", FILE.1);
        emitter.instruction("orr x0, x0, x9");                                  // is there a function frame or a file to record?
    } else {
        abi::load_at_offset(emitter, "r10", FILE.1);
        emitter.instruction("or rax, r10");                                     // is there a function frame or a file to record?
    }
    abi::emit_branch_if_int_result_zero(emitter, "__rt_throwable_capture_restore"); // neither: keep the shared trace

    // -- close the trace with its `#<n> {main}` line --
    write_symbol(emitter, "_uncaught_exc_hash", 1);
    abi::load_at_offset(emitter, result, TEXT.0);
    abi::emit_call_label(emitter, "__rt_itoa");
    write_string_result(emitter);
    write_symbol(emitter, "_uncaught_exc_main", 7);

    // -- move the text into an owned cell and publish its heap offset --
    finish_capture(emitter);
    let (pointer, length) = abi::string_result_regs(emitter);
    abi::load_at_offset(emitter, pointer, TEXT.0);
    abi::load_at_offset(emitter, length, TEXT.1);
    emit_publish_trace(emitter);
    abi::emit_jump(emitter, "__rt_throwable_capture_registers"); // the capture state is already restored
    // Nothing was written, so there is no buffer to detach: finishing the capture would only
    // allocate an empty string with no owner.
    emitter.label("__rt_throwable_capture_restore");
    restore_state(emitter);
    emitter.label("__rt_throwable_capture_registers");
    for (index, register) in callee_saved(emitter).iter().enumerate() {
        abi::load_at_offset(emitter, register, SAVED_REGISTERS + index * 8);
    }
    emitter.label("__rt_throwable_capture_done");
    abi::load_at_offset(emitter, result, OBJECT);
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_return(emitter);
}

/// Boxes the owned string in the string result registers and makes it the trace of the Throwable
/// whose metadata address is in the `WORD` slot, which must hold no owned cell.
fn emit_publish_trace(emitter: &mut Emitter) {
    emit_box_current_owned_value_as_mixed(emitter, &PhpType::Str);
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(emitter, "x9", "_heap_buf");
            emitter.instruction("sub x0, x0, x9");                              // heap offset of the trace cell
            emitter.instruction("lsr x0, x0, #3");                              // cells are at least eight-byte aligned
            abi::load_at_offset(emitter, "x10", WORD);
            emitter.instruction("ldr x9, [x10]");                               // reload the creation line and scanned flag
            emitter.instruction("bfi x9, x0, #32, #31");                        // replace only the trace reference
            emitter.instruction("str x9, [x10]");                               // the Throwable now owns its trace
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(emitter, "r10", "_heap_buf");
            emitter.instruction("sub rax, r10");                                // heap offset of the trace cell
            emitter.instruction("shr rax, 3");                                  // cells are at least eight-byte aligned
            emitter.instruction("shl rax, 32");                                 // position it above the creation line
            abi::load_at_offset(emitter, "r11", WORD);
            emitter.instruction("btr QWORD PTR [r11], 32");                     // clear the provisional `#0 {main}` reference
            emitter.instruction("or QWORD PTR [r11], rax");                     // the Throwable now owns its trace
        }
    }
}

/// Emits `__rt_throwable_adopt_site`: gives a Throwable without a creation line the line and the
/// complete trace text of the interpreted code that raised it.
///
/// The Throwable arrives borrowed in the integer result register, with its line and the borrowed
/// text (`NUL file NUL trace`) in the first three integer argument registers after it: `x1`-`x3`
/// or `rdi`, `rsi`, `rdx`. A trace recorded earlier is released.
pub(crate) fn emit_adopt_site(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    let (line, text, length) = match emitter.target.arch {
        Arch::AArch64 => ("x1", "x2", "x3"),
        Arch::X86_64 => ("rdi", "rsi", "rdx"),
    };
    emitter.blank();
    emitter.comment("--- runtime: throwable_adopt_site ---");
    emitter.label_global("__rt_throwable_adopt_site");
    abi::emit_frame_prologue(emitter, 64);
    abi::store_at_offset(emitter, result, OBJECT);
    abi::store_at_offset(emitter, text, TEXT.0);
    abi::store_at_offset(emitter, length, TEXT.1);
    abi::store_at_offset(emitter, line, 40);
    abi::emit_call_label(emitter, "__rt_throwable_word_address");
    abi::store_at_offset(emitter, result, WORD);
    abi::emit_branch_if_int_result_zero(emitter, "__rt_throwable_adopt_site_done");
    abi::load_at_offset(emitter, result, OBJECT);
    abi::emit_call_label(emitter, "__rt_throwable_release_trace");
    let (pointer, string_length) = abi::string_result_regs(emitter);
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::load_at_offset(emitter, "x9", WORD);
            abi::load_at_offset(emitter, "x10", 40);
            emitter.instruction("mov w10, w10");                                // keep the 32 bits the word reserves for the line
            emitter.instruction("str x10, [x9]");                               // record the line; the released trace is gone
        }
        Arch::X86_64 => {
            abi::load_at_offset(emitter, "r10", WORD);
            abi::load_at_offset(emitter, "r11", 40);
            emitter.instruction("mov r11d, r11d");                              // keep the 32 bits the word reserves for the line
            emitter.instruction("mov QWORD PTR [r10], r11");                    // record the line; the released trace is gone
        }
    }
    abi::load_at_offset(emitter, pointer, TEXT.0);
    abi::load_at_offset(emitter, string_length, TEXT.1);
    abi::emit_call_label(emitter, "__rt_str_persist");
    emit_publish_trace(emitter);
    emitter.label("__rt_throwable_adopt_site_done");
    abi::emit_frame_restore(emitter, 64);
    abi::emit_return(emitter);
}

/// Writes a constant runtime string through the captured output funnel.
fn write_symbol(emitter: &mut Emitter, symbol: &str, length: i64) {
    let pointer_arg = abi::int_arg_reg_name(emitter.target, 0);
    let length_arg = abi::int_arg_reg_name(emitter.target, 1);
    abi::emit_symbol_address(emitter, pointer_arg, symbol);
    abi::emit_load_int_immediate(emitter, length_arg, length);
    abi::emit_call_label(emitter, "__rt_stdout_write");
}

/// Writes the string held in the string result registers through the captured output funnel.
fn write_string_result(emitter: &mut Emitter) {
    let (pointer, length) = abi::string_result_regs(emitter);
    let pointer_arg = abi::int_arg_reg_name(emitter.target, 0);
    let length_arg = abi::int_arg_reg_name(emitter.target, 1);
    // AArch64 needs this order too: the pointer result is the length argument's register.
    abi::emit_reg_move(emitter, pointer_arg, pointer);
    abi::emit_reg_move(emitter, length_arg, length);
    abi::emit_call_label(emitter, "__rt_stdout_write");
}

/// Emits `__rt_throwable_trace_borrowed`: Throwable in the integer result register, its trace
/// text in the string result registers, owned by the Throwable or by static data.
fn emit_trace_borrowed(emitter: &mut Emitter) {
    let (pointer, length) = abi::string_result_regs(emitter);
    let scratch = abi::symbol_scratch_reg(emitter);
    emitter.blank();
    emitter.comment("--- runtime: throwable_trace_borrowed ---");
    emitter.label_global("__rt_throwable_trace_borrowed");
    abi::emit_frame_prologue(emitter, 16);
    abi::emit_call_label(emitter, "__rt_throwable_trace_cell");
    abi::emit_branch_if_int_result_zero(emitter, "__rt_throwable_trace_main");
    abi::emit_reg_move(emitter, scratch, abi::int_result_reg(emitter));
    abi::emit_load_from_address(emitter, pointer, scratch, 8);
    abi::emit_load_from_address(emitter, length, scratch, 16);
    // -- step over the file name of a Throwable created outside the main script --
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldrb w10, [x1]");                              // a plain trace starts with `#`
            emitter.instruction("cbnz w10, __rt_throwable_trace_ready");        // no file name precedes this trace
            emitter.label("__rt_throwable_trace_skip_file");
            emitter.instruction("ldrb w10, [x1, #1]!");                         // next byte of the file name
            emitter.instruction("sub x2, x2, #1");                              // which is not part of the trace
            emitter.instruction("cbnz w10, __rt_throwable_trace_skip_file");    // until the closing NUL
            emitter.instruction("add x1, x1, #1");                              // the trace starts after that NUL
            emitter.instruction("sub x2, x2, #1");                              // and excludes it
        }
        Arch::X86_64 => {
            emitter.instruction("cmp BYTE PTR [rax], 0");                       // a plain trace starts with `#`
            emitter.instruction("jne __rt_throwable_trace_ready");              // no file name precedes this trace
            emitter.label("__rt_throwable_trace_skip_file");
            emitter.instruction("add rax, 1");                                  // next byte of the file name
            emitter.instruction("sub rdx, 1");                                  // which is not part of the trace
            emitter.instruction("cmp BYTE PTR [rax], 0");                       // is it the closing NUL?
            emitter.instruction("jne __rt_throwable_trace_skip_file");          // continue through the file name
            emitter.instruction("add rax, 1");                                  // the trace starts after that NUL
            emitter.instruction("sub rdx, 1");                                  // and excludes it
        }
    }
    abi::emit_jump(emitter, "__rt_throwable_trace_ready");
    emitter.label("__rt_throwable_trace_main");
    abi::emit_symbol_address(emitter, pointer, "_throwable_main_trace");
    abi::emit_load_int_immediate(emitter, length, MAIN_TRACE_LEN);
    emitter.label("__rt_throwable_trace_ready");
    abi::emit_frame_restore(emitter, 16);
    abi::emit_return(emitter);
}

/// Emits `__rt_throwable_file_borrowed`: Throwable in the integer result register, the name of
/// the file that created it in the string result registers, owned by the Throwable or static.
fn emit_file_borrowed(emitter: &mut Emitter) {
    let (pointer, length) = abi::string_result_regs(emitter);
    emitter.blank();
    emitter.comment("--- runtime: throwable_file_borrowed ---");
    emitter.label_global("__rt_throwable_file_borrowed");
    abi::emit_frame_prologue(emitter, 16);
    abi::emit_call_label(emitter, "__rt_throwable_trace_cell");
    abi::emit_branch_if_int_result_zero(emitter, "__rt_throwable_file_main");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldr x1, [x0, #8]");                            // borrow the recorded text
            emitter.instruction("ldrb w9, [x1], #1");                           // a file name follows a leading NUL
            emitter.instruction("cbnz w9, __rt_throwable_file_main");           // a plain trace belongs to the main script
            emitter.instruction("mov x2, #0");                                  // measure the name
            emitter.label("__rt_throwable_file_scan");
            emitter.instruction("ldrb w9, [x1, x2]");                           // next byte of the name
            emitter.instruction("cbz w9, __rt_throwable_file_ready");           // the closing NUL ends it
            emitter.instruction("add x2, x2, #1");                              // count the byte
            emitter.instruction("b __rt_throwable_file_scan");                  // continue through the name
        }
        Arch::X86_64 => {
            emitter.instruction("mov rax, QWORD PTR [rax + 8]");                // borrow the recorded text
            emitter.instruction("cmp BYTE PTR [rax], 0");                       // a file name follows a leading NUL
            emitter.instruction("jne __rt_throwable_file_main");                // a plain trace belongs to the main script
            emitter.instruction("add rax, 1");                                  // the name starts after that NUL
            emitter.instruction("xor edx, edx");                                // measure the name
            emitter.label("__rt_throwable_file_scan");
            emitter.instruction("cmp BYTE PTR [rax + rdx], 0");                 // the closing NUL ends it
            emitter.instruction("je __rt_throwable_file_ready");                // the name is complete
            emitter.instruction("add rdx, 1");                                  // count the byte
            emitter.instruction("jmp __rt_throwable_file_scan");                // continue through the name
        }
    }
    emitter.label("__rt_throwable_file_main");
    abi::emit_symbol_address(emitter, pointer, "_script_source_file");
    abi::emit_load_symbol_to_reg(emitter, length, "_script_source_file_len", 0);
    emitter.label("__rt_throwable_file_ready");
    abi::emit_frame_restore(emitter, 16);
    abi::emit_return(emitter);
}

/// Emits `__rt_throwable_get_trace_string`: the caller-owned text of `getTraceAsString()`.
fn emit_trace_owned(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: throwable_get_trace_string ---");
    emitter.label_global("__rt_throwable_get_trace_string");
    abi::emit_frame_prologue(emitter, 16);
    abi::emit_call_label(emitter, "__rt_throwable_trace_borrowed");
    abi::emit_call_label(emitter, "__rt_str_persist");
    abi::emit_frame_restore(emitter, 16);
    abi::emit_return(emitter);
}

/// Emits `__rt_throwable_release_trace`: retires the trace cell of an object being freed.
///
/// The object arrives in the integer result register. Ordinary non-Throwable objects reach this
/// from the shared deep-free path and leave it after the metadata lookup.
fn emit_trace_release(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: throwable_release_trace ---");
    emitter.label_global("__rt_throwable_release_trace");
    abi::emit_frame_prologue(emitter, 16);
    abi::emit_call_label(emitter, "__rt_throwable_trace_cell");
    abi::emit_branch_if_int_result_zero(emitter, "__rt_throwable_release_trace_done");
    abi::emit_call_label(emitter, "__rt_decref_mixed");
    emitter.label("__rt_throwable_release_trace_done");
    abi::emit_frame_restore(emitter, 16);
    abi::emit_return(emitter);
}

/// Emits `__rt_throwable_to_string`: Throwable in the integer result register, PHP's
/// `Class: message in file:line` text with its trace and previous chain back as an owned string.
fn emit_to_string(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    emitter.blank();
    emitter.comment("--- runtime: throwable_to_string ---");
    emitter.label_global("__rt_throwable_to_string");
    abi::emit_frame_prologue(emitter, FRAME);
    abi::store_at_offset(emitter, result, OBJECT);
    begin_capture(emitter);
    abi::load_at_offset(emitter, result, OBJECT);
    abi::emit_call_label(emitter, "__rt_uncaught_chain_length");
    // The renderer takes the links left in the second integer register of its convention.
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction("mov x1, x0"),                     // render every distinct link
        Arch::X86_64 => emitter.instruction("mov rdi, rax"),                    // render every distinct link
    }
    abi::load_at_offset(emitter, result, OBJECT);
    abi::emit_call_label(emitter, "__rt_uncaught_render_chain");
    finish_capture(emitter);
    let (pointer, length) = abi::string_result_regs(emitter);
    abi::load_at_offset(emitter, pointer, TEXT.0);
    abi::load_at_offset(emitter, length, TEXT.1);
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_return(emitter);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    const TARGETS: [&str; 5] =
        ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"];

    /// Renders the module for one target, optionally with PIC data references.
    fn render(name: &str, pic: bool) -> String {
        let mut emitter = Emitter::new(Target::parse(name).unwrap());
        emitter.pic_data_refs = pic;
        emit_throwable_trace(&mut emitter);
        emitter.output()
    }

    /// Returns one global helper's body.
    fn body<'a>(assembly: &'a str, symbol: &str) -> &'a str {
        let start = assembly.find(&format!("\n{symbol}:\n")).unwrap_or_else(|| panic!("{symbol}"));
        let rest = &assembly[start + 1..];
        &rest[..rest.find("--- runtime:").unwrap_or(rest.len())]
    }

    /// Every supported target exports the capture, the readers, the release and the renderer.
    #[test]
    fn throwable_trace_helpers_exist_on_every_target() {
        for name in TARGETS {
            for pic in [false, true] {
                let assembly = render(name, pic);
                for symbol in [
                    "__rt_throwable_word_address",
                    "__rt_throwable_trace_cell",
                    "__rt_throwable_capture_thrown",
                    "__rt_throwable_capture_trace",
                    "__rt_throwable_capture_trace_at",
                    "__rt_throwable_trace_borrowed",
                    "__rt_throwable_file_borrowed",
                    "__rt_throwable_get_trace_string",
                    "__rt_throwable_release_trace",
                    "__rt_throwable_to_string",
                ] {
                    assert!(assembly.contains(&format!(".globl {symbol}\n")), "{name}: {symbol}");
                }
            }
        }
    }

    /// The class id survives the symbol loads that precede its two uses: AArch64 loads go through
    /// `x9`, so an id kept there turned every lookup into "no metadata".
    #[test]
    fn word_lookup_keeps_the_class_id_clear_of_symbol_scratch() {
        for name in TARGETS {
            let assembly = render(name, false);
            let lookup = body(&assembly, "__rt_throwable_word_address");
            let (load, id) = match Target::parse(name).unwrap().arch {
                Arch::AArch64 => ("ldr x11, [x0]\n", "x11"),
                Arch::X86_64 => ("mov r10, QWORD PTR [rax]\n", "r10"),
            };
            let live = &lookup[lookup.find(load).unwrap() + load.len()..];
            let writes = live.lines().filter(|line| {
                line.trim_start().split_once(' ').is_some_and(|(operation, operands)| {
                    operation != "cmp" && operands.starts_with(&format!("{id},"))
                })
            });
            assert_eq!(writes.count(), 0, "{name}: {id} is overwritten\n{lookup}");
        }
    }

    /// The frame readers clobber callee-saved registers, so the capture restores each of them.
    #[test]
    fn capture_preserves_every_callee_saved_register() {
        for name in TARGETS {
            let assembly = render(name, false);
            let capture = body(&assembly, "__rt_throwable_capture_trace_at");
            let emitter = Emitter::new(Target::parse(name).unwrap());
            for (index, register) in callee_saved(&emitter).iter().enumerate() {
                let slot = SAVED_REGISTERS + index * 8;
                assert!(slot <= FRAME - 16, "{name}: {register} is outside the frame");
                let (save, restore) = match emitter.target.arch {
                    Arch::AArch64 => (
                        format!("stur {register}, [x29, #-{slot}]"),
                        format!("ldur {register}, [x29, #-{slot}]"),
                    ),
                    Arch::X86_64 => (
                        format!("mov QWORD PTR [rbp - {slot}], {register}"),
                        format!("mov {register}, QWORD PTR [rbp - {slot}]"),
                    ),
                };
                let walk = capture.find("__rt_uncaught_write_trace").unwrap();
                assert!(capture.find(&save).unwrap() < walk, "{name}: {register}");
                assert!(capture.rfind(&restore).unwrap() > walk, "{name}: {register}");
            }
        }
    }

    /// Both capture users put the caller's capture, concat, route and collector state back.
    #[test]
    fn capture_state_is_parked_and_restored() {
        for name in TARGETS {
            let assembly = render(name, false);
            for symbol in ["__rt_throwable_capture_trace_at", "__rt_throwable_to_string"] {
                let helper = body(&assembly, symbol);
                let finish = helper.rfind("__rt_pr_finish").unwrap();
                for (state, _) in STATE {
                    assert!(helper.find(state).unwrap() < finish, "{name}: {symbol} parks {state}");
                    assert!(helper[finish..].contains(state), "{name}: {symbol} restores {state}");
                }
            }
        }
    }
}
