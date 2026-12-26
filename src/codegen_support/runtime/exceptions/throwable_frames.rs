//! Purpose:
//! Keeps the frames `Throwable::getTrace()` returns, for the programs that name that method.
//!
//! Called from:
//! - `super::throwable_trace`, whose capture asks for the frames beside the text of the trace.
//! - The `getTrace()` lowering, the object release path, and the Reflection prelude, which gives
//!   an error it raises for the engine the frame PHP reports.
//!
//! Key details:
//! - `_throwable_frames` holds one owned array per object handle, because the metadata word of a
//!   Throwable already refers to its text. No entry means that no PHP function was running.
//! - The generated program sets `_throwable_frames_wanted`; zero keeps every routine here idle.
//! - `_throwable_frames_live` counts the entries, so releasing an ordinary object costs one load.
//! - The arrays hold the arguments: releasing one can run destructors, and the cycle collector
//!   visits them through `arrays::gc_object_children`.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};
use crate::types::PhpType;

/// Frame slots of the capture; the callee-saved registers belong to its caller.
const OBJECT: usize = 8;
const TRACE: usize = 16;
const CURSOR: usize = 24;
const VALUE: usize = 32;
const COROUTINE: usize = 40;

/// Emits the capture, the reader, the replacement, the release and the coroutine walk.
pub(crate) fn emit_throwable_frames(emitter: &mut Emitter) {
    emit_capture(emitter);
    emit_get(emitter);
    emit_place(emitter);
    emit_drop(emitter);
    emit_coroutine_outer_frames(emitter);
}

/// Leaves the address of the exception's table entry in the integer result register.
pub(crate) fn emit_throwable_frames_entry(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    let table = abi::symbol_scratch_reg(emitter);
    abi::emit_call_label(emitter, "__rt_object_handle_of");
    abi::emit_symbol_address(emitter, table, "_throwable_frames");
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction(&format!("add {result}, {table}, {result}, lsl #3")), // one eight-byte owner per object handle
        Arch::X86_64 => emitter.instruction(&format!("lea {result}, [{table} + {result} * 8]")), // one eight-byte owner per object handle
    }
}

/// Adds `delta` to the number of live traces.
fn emit_count(emitter: &mut Emitter, delta: i64) {
    let count = abi::secondary_scratch_reg(emitter);
    abi::emit_load_symbol_to_reg(emitter, count, "_throwable_frames_live", 0);
    match (emitter.target.arch, delta > 0) {
        (Arch::AArch64, true) => emitter.instruction(&format!("add {count}, {count}, #1")), // one more exception carries a trace
        (Arch::AArch64, false) => emitter.instruction(&format!("sub {count}, {count}, #1")), // one exception less carries a trace
        (Arch::X86_64, true) => emitter.instruction(&format!("add {count}, 1")), // one more exception carries a trace
        (Arch::X86_64, false) => emitter.instruction(&format!("sub {count}, 1")), // one exception less carries a trace
    }
    abi::emit_store_reg_to_symbol(emitter, count, "_throwable_frames_live", 0);
}

/// Allocates an empty array of boxed values in the integer result register.
fn emit_new_trace(emitter: &mut Emitter) {
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 0), 4);
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 1), 8);
    abi::emit_call_label(emitter, "__rt_array_new");
    let result = abi::int_result_reg(emitter);
    crate::codegen_support::arrays::emit_array_value_type_stamp(emitter, result, &PhpType::Mixed);
}

/// Emits `__rt_throwable_frames_capture`: describes every live PHP frame of the Throwable in the
/// integer result register, once.
///
/// The frame readers overwrite callee-saved registers, which `__rt_throwable_capture_trace` saves.
fn emit_capture(emitter: &mut Emitter) {
    let arch = emitter.target.arch;
    let result = abi::int_result_reg(emitter);
    let scratch = abi::secondary_scratch_reg(emitter);
    let reader = match arch {
        Arch::AArch64 => "x10",
        Arch::X86_64 => "r10",
    };
    let (walk, next, done, idle) = (
        "__rt_throwable_frames_capture_walk",
        "__rt_throwable_frames_capture_next",
        "__rt_throwable_frames_capture_done",
        "__rt_throwable_frames_capture_idle",
    );
    emitter.blank();
    emitter.comment("--- runtime: throwable_frames_capture ---");
    emitter.label_global("__rt_throwable_frames_capture");
    abi::emit_frame_prologue(emitter, 64);
    abi::emit_load_symbol_to_reg(emitter, scratch, "_throwable_frames_wanted", 0);
    abi::emit_branch_if_zero_wide(emitter, scratch, idle);
    abi::store_at_offset(emitter, result, OBJECT);
    emit_new_trace(emitter);
    abi::store_at_offset(emitter, result, TRACE);
    abi::emit_load_symbol_to_reg(emitter, result, "_fiber_current", 0);
    abi::store_at_offset(emitter, result, COROUTINE);
    abi::emit_load_symbol_to_reg(emitter, result, "_exc_call_frame_top", 0);
    abi::store_at_offset(emitter, result, CURSOR);

    // -- ask every PHP frame of the activation chain to describe itself --
    emitter.label(walk);
    abi::load_at_offset(emitter, result, CURSOR);
    abi::emit_branch_if_int_result_zero(emitter, done);
    abi::emit_load_from_address(emitter, scratch, result, 16);
    emitter.instruction(&format!("cmp {scratch}, {result}"));                   // an ownership guard stores its own address here
    emitter.instruction(&match arch {                                           // guards are not PHP frames
        Arch::AArch64 => format!("b.eq {next}"),
        Arch::X86_64 => format!("je {next}"),
    });
    abi::emit_load_from_address(emitter, reader, result, 24);
    abi::emit_branch_if_zero_wide(emitter, reader, next);
    abi::load_at_offset(emitter, abi::int_arg_reg_name(emitter.target, 0), CURSOR);
    abi::emit_load_int_immediate(
        emitter,
        abi::int_arg_reg_name(emitter.target, 1),
        super::uncaught_report::uncaught_trace_options(),
    );
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 2), -1);
    abi::emit_call_reg(emitter, reader);
    abi::store_at_offset(emitter, result, VALUE);
    abi::load_at_offset(emitter, abi::int_arg_reg_name(emitter.target, 0), TRACE);
    abi::load_at_offset(emitter, abi::int_arg_reg_name(emitter.target, 1), VALUE);
    abi::emit_call_label(emitter, "__rt_array_push_refcounted");
    abi::store_at_offset(emitter, result, TRACE);
    abi::load_at_offset(emitter, result, VALUE);
    abi::emit_call_label(emitter, "__rt_decref_mixed");
    emitter.label(next);
    abi::load_at_offset(emitter, result, CURSOR);
    abi::emit_load_from_address(emitter, result, result, 0);
    abi::store_at_offset(emitter, result, CURSOR);
    abi::emit_branch_if_int_result_nonzero(emitter, walk);
    abi::emit_frame_slot_address(emitter, abi::int_arg_reg_name(emitter.target, 0), COROUTINE);
    abi::emit_call_label(emitter, "__rt_coroutine_outer_frames");
    abi::store_at_offset(emitter, result, CURSOR);
    abi::emit_jump(emitter, walk);

    // -- hand the finished array to the table --
    emitter.label(done);
    abi::load_at_offset(emitter, result, OBJECT);
    emit_throwable_frames_entry(emitter);
    abi::load_at_offset(emitter, scratch, TRACE);
    abi::emit_store_to_address(emitter, scratch, result, 0);
    emit_count(emitter, 1);
    emitter.label(idle);
    abi::emit_frame_restore(emitter, 64);
    abi::emit_return(emitter);
}

/// Emits `__rt_throwable_frames_get`, which returns an owned array.
fn emit_get(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    let empty = "__rt_throwable_frames_get_empty";
    let done = "__rt_throwable_frames_get_done";
    emitter.blank();
    emitter.comment("--- runtime: throwable_frames_get ---");
    emitter.label_global("__rt_throwable_frames_get");
    abi::emit_frame_prologue(emitter, 16);
    emit_throwable_frames_entry(emitter);
    abi::emit_load_from_address(emitter, result, result, 0);
    abi::emit_branch_if_int_result_zero(emitter, empty);
    abi::emit_call_label(emitter, "__rt_incref");
    abi::emit_jump(emitter, done);
    emitter.label(empty);
    emit_new_trace(emitter);
    emitter.label(done);
    abi::emit_frame_restore(emitter, 16);
    abi::emit_return(emitter);
}

/// Emits `__rt_throwable_place(exception, line, text, frame)`, which moves an exception to the
/// position and the stack the engine would have created it on.
///
/// `text` is a boxed string that replaces the text of the trace, and `frame` a boxed array put
/// before the captured frames. The routine consumes one owner of each; the exception must be one
/// that a `new` created, which always has a metadata word.
fn emit_place(emitter: &mut Emitter) {
    const WORD: usize = 16;
    const TEXT: usize = 24;
    const FRAME: usize = 32;
    const ENTRY: usize = 40;
    const LIST: usize = 48;
    const INDEX: usize = 56;
    let result = abi::int_result_reg(emitter);
    let scratch = abi::secondary_scratch_reg(emitter);
    let arguments = [0, 1, 2, 3].map(|index| abi::int_arg_reg_name(emitter.target, index));
    let (done, next, last, unwanted) = (
        "__rt_throwable_place_done", "__rt_throwable_place_next",
        "__rt_throwable_place_last", "__rt_throwable_place_unwanted",
    );
    emitter.blank();
    emitter.comment("--- runtime: throwable_place ---");
    emitter.label_global("__rt_throwable_place");
    abi::emit_frame_prologue(emitter, 80);
    for (register, slot) in arguments.into_iter().zip([OBJECT, INDEX, TEXT, FRAME]) {
        abi::store_at_offset(emitter, register, slot);
    }
    abi::load_at_offset(emitter, result, OBJECT);
    abi::emit_call_label(emitter, "__rt_throwable_word_address");
    abi::store_at_offset(emitter, result, WORD);

    // -- replace the creation line and the owned text --
    abi::load_at_offset(emitter, result, OBJECT);
    abi::emit_call_label(emitter, "__rt_throwable_release_trace");
    abi::load_at_offset(emitter, result, TEXT);
    abi::emit_symbol_address(emitter, scratch, "_heap_buf");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("sub x0, x0, {scratch}"));             // heap offset of the text cell
            emitter.instruction("lsr x0, x0, #3");                              // cells are at least eight-byte aligned
            abi::load_at_offset(emitter, "x11", WORD);
            abi::load_at_offset(emitter, "x12", INDEX);
            emitter.instruction("ldr x9, [x11]");                               // creation line, trace reference and scanned flag
            emitter.instruction("bfi x9, x0, #32, #31");                        // refer to the new text
            emitter.instruction("bfi x9, x12, #0, #32");                        // report the new line
            emitter.instruction("str x9, [x11]");                               // publish both, keeping the scanned flag
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("sub rax, {scratch}"));                // heap offset of the text cell
            emitter.instruction("shr rax, 3");                                  // cells are at least eight-byte aligned
            emitter.instruction("shl rax, 32");                                 // position it above the creation line
            abi::load_at_offset(emitter, "r11", WORD);
            abi::load_at_offset(emitter, "rcx", INDEX);
            emitter.instruction("mov ecx, ecx");                                // keep the 32 bits of the new line
            emitter.instruction("or rax, rcx");                                 // combine it with the reference to the new text
            emitter.instruction("mov r10, QWORD PTR [r11]");                    // creation line, trace reference and scanned flag
            emitter.instruction("shr r10, 63");                                 // isolate the scanned flag
            emitter.instruction("shl r10, 63");                                 // and put it back in its place
            emitter.instruction("or rax, r10");                                 // keep it beside the new line and reference
            emitter.instruction("mov QWORD PTR [r11], rax");                    // publish the word
        }
    }

    // -- put the given frame before the captured ones --
    abi::emit_load_symbol_to_reg(emitter, result, "_throwable_frames_wanted", 0);
    abi::emit_branch_if_int_result_zero(emitter, unwanted);
    abi::load_at_offset(emitter, result, OBJECT);
    emit_throwable_frames_entry(emitter);
    abi::store_at_offset(emitter, result, ENTRY);
    emit_new_trace(emitter);
    abi::store_at_offset(emitter, result, LIST);
    emit_append(emitter, LIST, FRAME);
    abi::load_at_offset(emitter, result, FRAME);
    abi::emit_call_label(emitter, "__rt_decref_mixed");
    abi::load_at_offset(emitter, scratch, ENTRY);
    abi::emit_load_from_address(emitter, result, scratch, 0);
    abi::store_at_offset(emitter, result, TEXT);
    abi::load_at_offset(emitter, scratch, LIST);
    abi::load_at_offset(emitter, result, ENTRY);
    abi::emit_store_to_address(emitter, scratch, result, 0);
    abi::load_at_offset(emitter, result, TEXT);
    let counted = "__rt_throwable_place_counted";
    abi::emit_branch_if_int_result_nonzero(emitter, counted);
    emit_count(emitter, 1);
    abi::emit_jump(emitter, done);
    emitter.label(counted);
    abi::emit_load_int_immediate(emitter, scratch, 0);
    abi::store_at_offset(emitter, scratch, INDEX);
    emitter.label(next);
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::load_at_offset(emitter, "x9", TEXT);
            abi::load_at_offset(emitter, "x11", INDEX);
            emitter.instruction("ldr x12, [x9]");                               // number of captured frames
            emitter.instruction("cmp x11, x12");                                // is every one appended?
            emitter.instruction(&format!("b.ge {last}"));                       // the list is complete
            emitter.instruction("add x9, x9, x11, lsl #3");                     // step to this frame's slot
            emitter.instruction("ldr x9, [x9, #24]");                           // its boxed array, past the array header
            abi::store_at_offset(emitter, "x9", FRAME);
            emitter.instruction("add x11, x11, #1");                            // move to the following frame
            abi::store_at_offset(emitter, "x11", INDEX);
        }
        Arch::X86_64 => {
            abi::load_at_offset(emitter, "r10", TEXT);
            abi::load_at_offset(emitter, "r11", INDEX);
            emitter.instruction("cmp r11, QWORD PTR [r10]");                    // is every captured frame appended?
            emitter.instruction(&format!("jge {last}"));                        // the list is complete
            emitter.instruction("mov r10, QWORD PTR [r10 + r11 * 8 + 24]");     // this frame's boxed array, past the array header
            abi::store_at_offset(emitter, "r10", FRAME);
            emitter.instruction("add r11, 1");                                  // move to the following frame
            abi::store_at_offset(emitter, "r11", INDEX);
        }
    }
    emit_append(emitter, LIST, FRAME);
    // Appending can move the list.
    abi::load_at_offset(emitter, scratch, LIST);
    abi::load_at_offset(emitter, result, ENTRY);
    abi::emit_store_to_address(emitter, scratch, result, 0);
    abi::emit_jump(emitter, next);
    emitter.label(last);
    abi::load_at_offset(emitter, result, TEXT);
    abi::emit_call_label(emitter, "__rt_decref_any");
    abi::emit_jump(emitter, done);
    emitter.label(unwanted);
    abi::load_at_offset(emitter, result, FRAME);
    abi::emit_call_label(emitter, "__rt_decref_mixed");
    emitter.label(done);
    abi::emit_frame_restore(emitter, 80);
    abi::emit_return(emitter);
}

/// Appends the borrowed boxed value in slot `value` to the array in slot `list`.
fn emit_append(emitter: &mut Emitter, list: usize, value: usize) {
    abi::load_at_offset(emitter, abi::int_arg_reg_name(emitter.target, 0), list);
    abi::load_at_offset(emitter, abi::int_arg_reg_name(emitter.target, 1), value);
    abi::emit_call_label(emitter, "__rt_array_push_refcounted");
    abi::store_at_offset(emitter, abi::int_result_reg(emitter), list);
}

/// Emits `__rt_throwable_frames_drop`, which releases the trace of a dying exception.
///
/// The argument arrives in the first argument register, as guarded cleanup calls pass it.
fn emit_drop(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    let done = "__rt_throwable_frames_drop_done";
    emitter.blank();
    emitter.comment("--- runtime: throwable_frames_drop ---");
    emitter.label_global("__rt_throwable_frames_drop");
    abi::emit_frame_prologue(emitter, 32);
    abi::emit_reg_move(emitter, result, abi::int_arg_reg_name(emitter.target, 0));
    emit_throwable_frames_entry(emitter);
    abi::store_at_offset(emitter, result, OBJECT);
    abi::emit_load_from_address(emitter, result, result, 0);
    abi::emit_branch_if_int_result_zero(emitter, done);
    abi::store_at_offset(emitter, result, TRACE);
    emit_count(emitter, -1);
    abi::load_at_offset(emitter, result, OBJECT);
    let zero = abi::secondary_scratch_reg(emitter);
    abi::emit_load_int_immediate(emitter, zero, 0);
    abi::emit_store_to_address(emitter, zero, result, 0);
    abi::load_at_offset(emitter, result, TRACE);
    abi::emit_call_label(emitter, "__rt_decref_any");
    emitter.label(done);
    abi::emit_frame_restore(emitter, 32);
    abi::emit_return(emitter);
}

/// Emits `__rt_coroutine_outer_frames(slot)`, which continues a walk that reached the end of a
/// coroutine's stack.
///
/// `slot` holds that coroutine, or zero on the main stack. It is moved to the coroutine that
/// resumed it, and the routine returns the innermost activation there, or zero when none is left.
fn emit_coroutine_outer_frames(emitter: &mut Emitter) {
    use crate::codegen_support::runtime::fibers::{FIBER_CALLER_OFFSET, FIBER_OWN_CALL_FRAME_OFFSET};
    let result = abi::int_result_reg(emitter);
    let slot = abi::int_arg_reg_name(emitter.target, 0);
    let (next, done) = ("__rt_coroutine_outer_frames_next", "__rt_coroutine_outer_frames_done");
    let (cursor, main) = (abi::secondary_scratch_reg(emitter), "__rt_coroutine_outer_frames_main");
    emitter.blank();
    emitter.comment("--- runtime: coroutine_outer_frames ---");
    emitter.label_global("__rt_coroutine_outer_frames");
    emitter.label(next);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldr {cursor}, [{slot}]"));            // the coroutine whose stack was walked
            emitter.instruction(&format!("cbz {cursor}, {done}"));              // nothing lies outside the main stack
            emitter.instruction(&format!("ldr {cursor}, [{cursor}, #{FIBER_CALLER_OFFSET}]")); // the coroutine that resumed it
            emitter.instruction(&format!("str {cursor}, [{slot}]"));            // continue the walk there
            emitter.instruction(&format!("cbz {cursor}, {main}"));              // the main stack resumed it
            emitter.instruction(&format!("ldr {cursor}, [{cursor}, #{FIBER_OWN_CALL_FRAME_OFFSET}]")); // its innermost activation
            emitter.instruction(&format!("cbz {cursor}, {next}"));              // a stack without activations is skipped
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov {cursor}, QWORD PTR [{slot}]"));  // the coroutine whose stack was walked
            emitter.instruction(&format!("test {cursor}, {cursor}"));           // is the walk already on the main stack?
            emitter.instruction(&format!("jz {done}"));                         // nothing lies outside it
            emitter.instruction(&format!("mov {cursor}, QWORD PTR [{cursor} + {FIBER_CALLER_OFFSET}]")); // the coroutine that resumed it
            emitter.instruction(&format!("mov QWORD PTR [{slot}], {cursor}"));  // continue the walk there
            emitter.instruction(&format!("test {cursor}, {cursor}"));           // was it resumed from the main stack?
            emitter.instruction(&format!("jz {main}"));                         // whose activations are saved apart
            emitter.instruction(&format!("mov {cursor}, QWORD PTR [{cursor} + {FIBER_OWN_CALL_FRAME_OFFSET}]")); // its innermost activation
            emitter.instruction(&format!("test {cursor}, {cursor}"));           // does that stack have activations?
            emitter.instruction(&format!("jz {next}"));                         // skip one without any
        }
    }
    abi::emit_jump(emitter, done);
    emitter.label(main);
    abi::emit_load_symbol_to_reg(emitter, cursor, "_fiber_main_saved_call_frame", 0);
    emitter.label(done);
    abi::emit_reg_move(emitter, result, cursor);
    abi::emit_return(emitter);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every target emits each routine, and publishes a captured array only once it is complete.
    #[test]
    fn frames_are_published_after_the_walk_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_throwable_frames(&mut emitter);
            let asm = emitter.output();
            for routine in ["throwable_frames_capture", "throwable_frames_get", "throwable_place",
                "throwable_frames_drop", "coroutine_outer_frames"] {
                assert!(asm.contains(&format!("__rt_{routine}:")), "{name}: {routine}");
            }
            let push = asm.find("__rt_array_push_refcounted").unwrap();
            let entry = asm.find("__rt_object_handle_of").unwrap();
            assert!(push < entry, "{name}");
        }
    }
}
