//! Purpose:
//! Emits the `__rt_array_map*` runtime helpers that map an indexed array to a new list, one per
//! callback result kind: a raw word, an owned Mixed cell, and a borrowed or owned string pair.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - The result array is owned by the helper until the callback loop completes. A callback
//!   throw is caught by a bounded cleanup guard that releases the partial result before the
//!   original exception is rethrown.
//! - The heap-owning variants publish the result length after every stored element, so the
//!   release finds exactly the elements the callback produced.
//! - Array helpers operate on runtime array headers and element cells; mutations must respect capacity and COW contracts.

use crate::codegen_support::arrays::emit_array_value_type_stamp;
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};
use crate::types::PhpType;

/// Main frame: context slots below the frame footer and the cleanup-guard spill area.
const FRAME: usize = 96;
/// Distance from the current stack pointer to the frame footer, used to make the context
/// pointer addressable with positive offsets from the body.
const CONTEXT_BASE: usize = FRAME - 16;
const CALLBACK: usize = 8;
const SOURCE: usize = 16;
const ENV: usize = 24;
const RESULT: usize = 32;
const LENGTH: usize = 40;
const WIDTH: usize = 48;
const PENDING: usize = 56;

/// Converts a main-frame slot offset into a positive offset from the context pointer.
fn context_offset(slot: usize) -> usize {
    CONTEXT_BASE - slot
}

/// What a callback leaves in the result registers, which fixes the destination slots.
#[derive(Clone, Copy, PartialEq)]
enum MapResult {
    /// One raw word the slot stores as it is.
    Word,
    /// An owned Mixed cell the slot takes over.
    Mixed,
    /// A string pair in storage the callee still owns: the slot gets a persisted copy.
    BorrowedString,
    /// A string pair the slot takes over (descriptor callback wrappers detach it).
    OwnedString,
}

impl MapResult {
    /// Returns the global label of the helper storing this kind of result.
    fn label(self) -> &'static str {
        match self {
            MapResult::Word => "__rt_array_map",
            MapResult::Mixed => "__rt_array_map_mixed",
            MapResult::BorrowedString => "__rt_array_map_str",
            MapResult::OwnedString => "__rt_array_map_str_owned",
        }
    }

    /// Returns whether a destination slot holds a string pointer/length pair.
    fn is_string(self) -> bool {
        matches!(self, MapResult::BorrowedString | MapResult::OwnedString)
    }
}

/// Emits `__rt_array_map`, for callbacks that return one raw word.
pub fn emit_array_map(emitter: &mut Emitter) {
    emit_map(emitter, MapResult::Word);
}

/// Emits `__rt_array_map_mixed`, for descriptor callbacks that return an owned Mixed cell.
pub fn emit_array_map_mixed(emitter: &mut Emitter) {
    emit_map(emitter, MapResult::Mixed);
}

/// Emits `__rt_array_map_str`, for callbacks that return a borrowed string pair.
pub fn emit_array_map_str(emitter: &mut Emitter) {
    emit_map(emitter, MapResult::BorrowedString);
}

/// Emits `__rt_array_map_str_owned`, for descriptor callbacks that return an owned string pair.
pub fn emit_array_map_str_owned(emitter: &mut Emitter) {
    emit_map(emitter, MapResult::OwnedString);
}

/// Emits one map helper for both supported architectures.
///
/// # Input registers
/// - `x0`/`rdi`: callback function address
/// - `x1`/`rsi`: source array pointer
/// - `x2`/`rdx`: optional callback environment pointer (capture closure)
///
/// # Output registers
/// - `x0`/`rax`: pointer to the new mapped array
fn emit_map(emitter: &mut Emitter, kind: MapResult) {
    let name = kind.label();
    let result = abi::int_result_reg(emitter);
    let arg0 = abi::int_arg_reg_name(emitter.target, 0);
    let arg1 = abi::int_arg_reg_name(emitter.target, 1);
    let arg2 = abi::int_arg_reg_name(emitter.target, 2);
    emitter.blank();
    emitter.comment(&format!("--- runtime: {} ---", name.trim_start_matches("__rt_")));
    emitter.label_global(name);

    // -- preserve the callback contract and source metadata in the context frame --
    abi::emit_frame_prologue(emitter, FRAME);
    for (index, offset) in [CALLBACK, SOURCE, ENV].into_iter().enumerate() {
        abi::store_at_offset(emitter, abi::int_arg_reg_name(emitter.target, index), offset);
    }
    abi::emit_load_int_immediate(emitter, result, 0);
    abi::store_at_offset(emitter, result, PENDING);
    abi::load_at_offset(emitter, result, SOURCE);
    abi::emit_load_from_address(emitter, result, result, 0);
    abi::store_at_offset(emitter, result, LENGTH);
    abi::load_at_offset(emitter, result, SOURCE);
    abi::emit_load_from_address(emitter, result, result, 16);
    abi::store_at_offset(emitter, result, WIDTH);

    // -- allocate the destination array before the callback boundary --
    abi::load_at_offset(emitter, arg0, LENGTH);
    abi::emit_load_int_immediate(emitter, arg1, if kind.is_string() { 16 } else { 8 });
    abi::emit_call_label(emitter, "__rt_array_new");
    match kind {
        MapResult::Word => {}
        MapResult::Mixed => emit_array_value_type_stamp(emitter, result, &PhpType::Mixed),
        _ => emit_array_value_type_stamp(emitter, result, &PhpType::Str),
    }
    abi::store_at_offset(emitter, result, RESULT);

    // -- protect the partial result across callback throws --
    abi::emit_temporary_stack_address(emitter, arg1, 0);
    abi::emit_symbol_address(emitter, arg0, &format!("{name}_body"));
    abi::emit_frame_slot_address(emitter, arg2, PENDING);
    abi::emit_call_label(emitter, "__rt_cleanup_invoke");
    abi::load_at_offset(emitter, result, PENDING);
    abi::emit_branch_if_int_result_nonzero(emitter, &format!("{name}_throw"));

    // -- publish the mapped length and return the completed array --
    abi::load_at_offset(emitter, result, RESULT);
    abi::load_at_offset(emitter, abi::secondary_scratch_reg(emitter), LENGTH);
    abi::emit_store_to_address(emitter, abi::secondary_scratch_reg(emitter), result, 0);
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_return(emitter);

    // -- release the partial result, then rethrow the callback exception --
    emitter.label(&format!("{name}_throw"));
    abi::load_at_offset(emitter, result, RESULT);
    abi::emit_reg_move(emitter, arg1, result);
    abi::emit_symbol_address(emitter, arg0, "__rt_decref_any");
    abi::emit_frame_slot_address(emitter, arg2, PENDING);
    abi::emit_call_label(emitter, "__rt_cleanup_invoke");
    abi::load_at_offset(emitter, result, PENDING);
    let older = if emitter.target.arch == Arch::AArch64 { "x1" } else { "rdi" };
    abi::emit_load_symbol_to_reg(emitter, older, "_exc_value", 0);
    abi::emit_store_zero_to_symbol(emitter, "_exc_value", 0);
    abi::emit_call_label(emitter, "__rt_exception_chain");
    abi::load_at_offset(emitter, result, PENDING);
    abi::emit_store_reg_to_symbol(emitter, result, "_exc_value", 0);
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_jump(emitter, "__rt_throw_current");

    emit_body(emitter, kind);
}

/// Emits the guarded callback loop. The cleanup invoker passes the context pointer in
/// `x0`/`rax`; a callback throw longjmps back to the invoker, which releases the partial
/// result and rethrows from the caller.
fn emit_body(emitter: &mut Emitter, kind: MapResult) {
    emitter.blank();
    emitter.label_global(&format!("{}_body", kind.label()));
    match emitter.target.arch {
        Arch::AArch64 => emit_body_aarch64(emitter, kind),
        Arch::X86_64 => emit_body_x86_64(emitter, kind),
    }
}

/// Emits the AArch64 callback loop with the context in x19 and the index in x20.
fn emit_body_aarch64(emitter: &mut Emitter, kind: MapResult) {
    let name = kind.label();
    // -- save the loop registers and start at the first element --
    emitter.instruction("stp x29, x30, [sp, #-16]!");                           // preserve body linkage
    emitter.instruction("mov x29, sp");                                         // establish a stable body frame
    emitter.instruction("stp x19, x20, [sp, #-16]!");                           // preserve the context and index registers
    emitter.instruction("mov x19, x0");                                         // x19 = caller-owned context pointer
    emitter.instruction("mov x20, xzr");                                        // x20 = current source index
    // -- load one source element in its own storage width --
    emitter.label(&format!("{name}_body_loop"));
    emitter.instruction(&format!("ldr x9, [x19, #{}]", context_offset(LENGTH)));// load the source element count
    emitter.instruction("cmp x20, x9");                                         // has every source element been mapped?
    emitter.instruction(&format!("b.ge {name}_body_done"));                     // finish the loop
    emitter.instruction(&format!("ldr x1, [x19, #{}]", context_offset(SOURCE)));// load the source array pointer
    emitter.instruction("add x1, x1, #24");                                     // skip the indexed-array header to the payload base
    emitter.instruction(&format!("ldr x10, [x19, #{}]", context_offset(WIDTH)));// load the source element width
    emitter.instruction("cmp x10, #16");                                        // does the source hold string pointer/length pairs?
    emitter.instruction(&format!("b.eq {name}_body_str"));                      // use the string callback ABI
    emitter.instruction("ldr x0, [x1, x20, lsl #3]");                           // load the scalar source element
    emitter.instruction(&format!("ldr x9, [x19, #{}]", context_offset(ENV)));   // load the optional capture environment
    emitter.instruction(&format!("cbz x9, {name}_body_call"));                  // keep the one-argument callback ABI without captures
    emitter.instruction("mov x1, x9");                                          // pass the capture environment as the second argument
    emitter.instruction(&format!("b {name}_body_call"));                        // invoke the callback
    // -- string elements pass a pointer/length pair --
    emitter.label(&format!("{name}_body_str"));
    emitter.instruction("lsl x11, x20, #4");                                    // convert the logical index into a 16-byte string-slot offset
    emitter.instruction("add x11, x1, x11");                                    // address the current source string slot
    emitter.instruction("ldr x0, [x11]");                                       // load the source string pointer
    emitter.instruction("ldr x1, [x11, #8]");                                   // load the source string length
    emitter.instruction(&format!("ldr x9, [x19, #{}]", context_offset(ENV)));   // load the optional capture environment
    emitter.instruction(&format!("cbz x9, {name}_body_call"));                  // keep the string callback ABI without captures
    emitter.instruction("mov x2, x9");                                          // pass the capture environment after ptr/len
    // -- call back, then store the result and count it as owned --
    emitter.label(&format!("{name}_body_call"));
    emitter.instruction(&format!("ldr x9, [x19, #{}]", context_offset(CALLBACK))); // load the callback address
    emitter.instruction("blr x9");                                              // invoke the user callback
    if kind == MapResult::BorrowedString {
        abi::emit_call_label(emitter, "__rt_str_persist");
    }
    emitter.instruction(&format!("ldr x9, [x19, #{}]", context_offset(RESULT)));// reload the destination array pointer
    if kind.is_string() {
        emitter.instruction("add x10, x9, x20, lsl #4");                        // address the 16-byte destination string slot
        emitter.instruction("stp x1, x2, [x10, #24]");                          // store the owned string pair past the header
    } else {
        emitter.instruction("add x10, x9, x20, lsl #3");                        // address the 8-byte destination slot
        emitter.instruction("str x0, [x10, #24]");                              // store the mapped value past the header
    }
    emitter.instruction("add x20, x20, #1");                                    // advance the mapping index
    if kind != MapResult::Word {
        emitter.instruction("str x20, [x9]");                                   // publish the elements the result owns so far
    }
    emitter.instruction(&format!("b {name}_body_loop"));                        // continue until every element is mapped
    // -- restore the loop registers --
    emitter.label(&format!("{name}_body_done"));
    emitter.instruction("ldp x19, x20, [sp], #16");                             // restore the context and index registers
    emitter.instruction("ldp x29, x30, [sp], #16");                             // restore body linkage
    emitter.instruction("ret");                                                 // return to the cleanup invoker
}

/// Emits the x86_64 callback loop with the context in r12 and the index in r13.
fn emit_body_x86_64(emitter: &mut Emitter, kind: MapResult) {
    let name = kind.label();
    // -- save the loop registers and start at the first element --
    emitter.instruction("push rbp");                                            // preserve body linkage
    emitter.instruction("mov rbp, rsp");                                        // establish a stable body frame
    emitter.instruction("push r12");                                            // preserve the context register
    emitter.instruction("push r13");                                            // preserve the index register
    emitter.instruction("mov r12, rax");                                        // r12 = caller-owned context pointer
    emitter.instruction("xor r13d, r13d");                                      // r13 = current source index
    // -- load one source element in its own storage width --
    emitter.label(&format!("{name}_body_loop"));
    emitter.instruction(&format!("mov r10, QWORD PTR [r12 + {}]", context_offset(LENGTH))); // load the source element count
    emitter.instruction("cmp r13, r10");                                        // has every source element been mapped?
    emitter.instruction(&format!("jge {name}_body_done"));                      // finish the loop
    emitter.instruction(&format!("mov r10, QWORD PTR [r12 + {}]", context_offset(SOURCE))); // load the source array pointer
    emitter.instruction("add r10, 24");                                         // skip the indexed-array header to the payload base
    emitter.instruction(&format!("mov r11, QWORD PTR [r12 + {}]", context_offset(WIDTH))); // load the source element width
    emitter.instruction("cmp r11, 16");                                         // does the source hold string pointer/length pairs?
    emitter.instruction(&format!("je {name}_body_str"));                        // use the string callback ABI
    emitter.instruction("mov rdi, QWORD PTR [r10 + r13 * 8]");                  // load the scalar source element
    emitter.instruction(&format!("mov r11, QWORD PTR [r12 + {}]", context_offset(ENV))); // load the optional capture environment
    emitter.instruction("test r11, r11");                                       // is a capture environment present?
    emitter.instruction(&format!("jz {name}_body_call"));                       // keep the one-argument callback ABI without captures
    emitter.instruction("mov rsi, r11");                                        // pass the capture environment as the second argument
    emitter.instruction(&format!("jmp {name}_body_call"));                      // invoke the callback
    // -- string elements pass a pointer/length pair --
    emitter.label(&format!("{name}_body_str"));
    emitter.instruction("mov rcx, r13");                                        // copy the logical source index
    emitter.instruction("shl rcx, 4");                                          // convert it into a 16-byte string-slot offset
    emitter.instruction("lea rcx, [r10 + rcx]");                                // address the current source string slot
    emitter.instruction("mov rdi, QWORD PTR [rcx]");                            // load the source string pointer
    emitter.instruction("mov rsi, QWORD PTR [rcx + 8]");                        // load the source string length
    emitter.instruction(&format!("mov r11, QWORD PTR [r12 + {}]", context_offset(ENV))); // load the optional capture environment
    emitter.instruction("test r11, r11");                                       // is a capture environment present?
    emitter.instruction(&format!("jz {name}_body_call"));                       // keep the string callback ABI without captures
    emitter.instruction("mov rdx, r11");                                        // pass the capture environment after ptr/len
    // -- call back, then store the result and count it as owned --
    emitter.label(&format!("{name}_body_call"));
    emitter.instruction(&format!("mov r10, QWORD PTR [r12 + {}]", context_offset(CALLBACK))); // load the callback address
    emitter.instruction("call r10");                                            // invoke the user callback
    if kind == MapResult::BorrowedString {
        abi::emit_call_label(emitter, "__rt_str_persist");
    }
    emitter.instruction(&format!("mov r10, QWORD PTR [r12 + {}]", context_offset(RESULT))); // reload the destination array pointer
    if kind.is_string() {
        emitter.instruction("mov rcx, r13");                                    // copy the mapping index
        emitter.instruction("shl rcx, 4");                                      // convert it into a 16-byte string-slot offset
        emitter.instruction("mov QWORD PTR [r10 + rcx + 24], rax");             // store the owned string pointer past the header
        emitter.instruction("mov QWORD PTR [r10 + rcx + 32], rdx");             // store the string length beside it
    } else {
        emitter.instruction("mov QWORD PTR [r10 + r13 * 8 + 24], rax");         // store the mapped value at the matching index
    }
    emitter.instruction("inc r13");                                             // advance the mapping index
    if kind != MapResult::Word {
        emitter.instruction("mov QWORD PTR [r10], r13");                        // publish the elements the result owns so far
    }
    emitter.instruction(&format!("jmp {name}_body_loop"));                      // continue until every element is mapped
    // -- restore the loop registers --
    emitter.label(&format!("{name}_body_done"));
    emitter.instruction("pop r13");                                             // restore the index register
    emitter.instruction("pop r12");                                             // restore the context register
    emitter.instruction("pop rbp");                                             // restore body linkage
    emitter.instruction("ret");                                                 // return to the cleanup invoker
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every variant releases its partial result when the callback throws, on every target.
    #[test]
    fn map_helpers_guard_the_partial_result_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for kind in [
                MapResult::Word, MapResult::Mixed, MapResult::BorrowedString, MapResult::OwnedString,
            ] {
                let mut emitter = Emitter::new(Target::parse(name).unwrap());
                emit_map(&mut emitter, kind);
                let asm = emitter.output();
                let label = kind.label();
                assert!(asm.contains(&format!("{label}_throw:")), "{name}: {asm}");
                assert_eq!(asm.matches("__rt_cleanup_invoke").count(), 2, "{name}: {label}: {asm}");
                assert_eq!(
                    asm.matches("__rt_str_persist").count(),
                    usize::from(kind == MapResult::BorrowedString), "{name}: {label}: {asm}",
                );
            }
        }
    }
}
