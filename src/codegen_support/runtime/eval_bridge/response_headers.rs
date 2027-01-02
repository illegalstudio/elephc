//! Purpose:
//! Joins eval's `header()`, `header_remove()`, `headers_list()` and `http_response_code()` to the
//! helpers compiled PHP calls, so both edit the same response.
//!
//! Called from:
//! - Both architecture arms of the versioned eval runtime dispatcher.
//!
//! Key details:
//! - The fresh list is boxed without a retain, so its cell is the only owner.
//! - Converting an argument and raising a refusal's warning can run PHP code that throws, so every
//!   other call runs behind the shared exception boundary and never unwinds across Rust frames.
//! - `headers_sent()` has no arm here: the interpreter calls its injected PHP declaration.

use super::*;
use crate::codegen_support::runtime::exceptions::{
    emit_protected_status, emit_protected_status_owning, OWNED_BLOCK_SLOT,
};
use crate::codegen_support::try_handlers::TRY_HANDLER_SLOT_SIZE;
use elephc_builtin_contract::RuntimeBuiltinStatus;

/// The protected removal entry emitted after the dispatcher.
const REMOVE_BOUNDARY: &str = "__rt_eval_protected_header_remove";
/// The protected `header()` entry.
const HEADER_BOUNDARY: &str = "__rt_eval_protected_header";
/// The protected `http_response_code()` entry.
const STATUS_BOUNDARY: &str = "__rt_eval_protected_http_response_code";

/// Frame slot of the boundary's first input: the boxed argument array.
const ARGUMENTS_SLOT: usize = TRY_HANDLER_SLOT_SIZE;
/// Frame slot of the boundary's second input: where the boxed result goes.
const RESULT_SLOT: usize = TRY_HANDLER_SLOT_SIZE + 8;
/// Frame slot of the boundary's third input: the argument count.
const COUNT_SLOT: usize = TRY_HANDLER_SLOT_SIZE + 16;
/// Frame slot of the boundary's unused fourth input, free for the body.
const SPARE_SLOT: usize = TRY_HANDLER_SLOT_SIZE + 24;

/// Emits the dispatch arms for the emitter's architecture.
pub(super) fn emit_cases(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::AArch64 {
        emitter.label("__elephc_runtime_builtin_v1_headers_list");
        emitter.instruction("cbnz x21, __elephc_runtime_builtin_v1_unsupported"); // require zero PHP arguments
        emitter.instruction("bl __rt_headers_list");                            // build the owned list of pending header lines
        emitter.instruction("mov x1, x0");                                      // the owned array becomes the box payload
        emitter.instruction("mov x0, #4");                                      // runtime tag 4 = indexed array
        emitter.instruction("mov x2, xzr");                                     // indexed arrays do not use the high payload word
        emitter.instruction("bl __rt_mixed_box_raw");                           // adopt the array into a fresh Mixed cell without a retain
        emitter.instruction("b __elephc_runtime_builtin_v1_result");            // transfer the boxed array result

        emitter.label("__elephc_runtime_builtin_v1_header_remove");
        emitter.instruction("cmp x21, #1");                                     // accept zero or one PHP argument
        emitter.instruction("b.hi __elephc_runtime_builtin_v1_unsupported");    // reject more than one argument
        emitter.instruction("mov x0, xzr");                                     // an omitted name is a null cell pointer
        emitter.instruction("cbz x21, __elephc_runtime_builtin_v1_header_remove_ready"); // leave the argument array alone when it is empty
        emitter.instruction("ldr x0, [x20]");                                   // borrow the boxed name cell
        emitter.label("__elephc_runtime_builtin_v1_header_remove_ready");
        emitter.instruction("mov x1, x22");                                     // pass the initialized result-out slot
        abi::emit_call_label(emitter, REMOVE_BOUNDARY);
        emitter.instruction("b __elephc_runtime_builtin_v1_done");              // return the protected status

        for (label, boundary) in [
            ("__elephc_runtime_builtin_v1_header", HEADER_BOUNDARY),
            ("__elephc_runtime_builtin_v1_http_response_code", STATUS_BOUNDARY),
        ] {
            emitter.label(label);
            emitter.instruction("mov x0, x20");                                 // pass the borrowed argument array
            emitter.instruction("mov x1, x22");                                 // pass the initialized result-out slot
            emitter.instruction("mov x2, x21");                                 // pass the argument count
            abi::emit_call_label(emitter, boundary);
            emitter.instruction("b __elephc_runtime_builtin_v1_done");          // return the protected status
        }
        return;
    }
    emitter.label("__elephc_runtime_builtin_v1_headers_list_x86");
    emitter.instruction("test r13, r13");                                       // require zero PHP arguments
    emitter.instruction("jnz __elephc_runtime_builtin_v1_unsupported_x86");     // reject unsupported arity
    emitter.instruction("call __rt_headers_list");                              // build the owned list of pending header lines
    emitter.instruction("mov rdi, rax");                                        // the owned array becomes the box payload
    emitter.instruction("mov eax, 4");                                          // runtime tag 4 = indexed array
    emitter.instruction("xor esi, esi");                                        // indexed arrays do not use the high payload word
    emitter.instruction("call __rt_mixed_box_raw");                             // adopt the array into a fresh Mixed cell without a retain
    emitter.instruction("jmp __elephc_runtime_builtin_v1_result_x86");          // transfer the boxed array result

    emitter.label("__elephc_runtime_builtin_v1_header_remove_x86");
    emitter.instruction("cmp r13, 1");                                          // accept zero or one PHP argument
    emitter.instruction("ja __elephc_runtime_builtin_v1_unsupported_x86");      // reject more than one argument
    emitter.instruction("xor edi, edi");                                        // an omitted name is a null cell pointer
    emitter.instruction("test r13, r13");                                       // detect whether the caller supplied a name
    emitter.instruction("jz __elephc_runtime_builtin_v1_header_remove_ready_x86"); // leave the argument array alone when it is empty
    emitter.instruction("mov rdi, QWORD PTR [r12]");                            // borrow the boxed name cell
    emitter.label("__elephc_runtime_builtin_v1_header_remove_ready_x86");
    emitter.instruction("mov rsi, r14");                                        // pass the initialized result-out slot
    abi::emit_call_label(emitter, REMOVE_BOUNDARY);
    emitter.instruction("jmp __elephc_runtime_builtin_v1_done_x86");            // return the protected status

    for (label, boundary) in [
        ("__elephc_runtime_builtin_v1_header_x86", HEADER_BOUNDARY),
        ("__elephc_runtime_builtin_v1_http_response_code_x86", STATUS_BOUNDARY),
    ] {
        emitter.label(label);
        emitter.instruction("mov rdi, r12");                                    // pass the borrowed argument array
        emitter.instruction("mov rsi, r14");                                    // pass the initialized result-out slot
        emitter.instruction("mov rdx, r13");                                    // pass the argument count
        abi::emit_call_label(emitter, boundary);
        emitter.instruction("jmp __elephc_runtime_builtin_v1_done_x86");        // return the protected status
    }
}

/// Emits the protected entries after the dispatcher and all its internal labels.
pub(super) fn emit_boundaries(emitter: &mut Emitter) {
    emit_protected_status_owning(emitter, REMOVE_BOUNDARY, remove_body);
    emit_protected_status_owning(emitter, HEADER_BOUNDARY, header_body);
    emit_protected_status(emitter, STATUS_BOUNDARY, status_body);
}

/// Removes the headers the borrowed name cell selects and publishes a boxed null result.
///
/// A missing or null name removes every header (`__rt_header_remove` with a negative length). A
/// string is borrowed from its cell, so a throwing warning handler leaves nothing to release. Any
/// other value is converted first, and the boundary owns that string: it is freed here after the
/// call, or by the boundary when a warning handler throws.
fn remove_body(emitter: &mut Emitter) {
    let arm = emitter.target.arch == Arch::AArch64;
    let result = abi::int_result_reg(emitter);
    abi::emit_load_temporary_stack_slot(emitter, result, TRY_HANDLER_SLOT_SIZE);
    abi::emit_branch_if_int_result_zero(emitter, "__rt_eval_header_remove_all");
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    if arm {
        emitter.instruction("cmp x0, #8");                                      // runtime tag 8 = null
        emitter.instruction("b.eq __rt_eval_header_remove_all");                // header_remove(null) removes every header too
        emitter.instruction("cmp x0, #1");                                      // runtime tag 1 = string
        emitter.instruction("b.ne __rt_eval_header_remove_convert");            // any other name is converted to its string form
        emitter.instruction("mov x0, x1");                                      // borrow the name pointer from its cell
        emitter.instruction("mov x1, x2");                                      // pass the name length
    } else {
        emitter.instruction("cmp rax, 8");                                      // runtime tag 8 = null
        emitter.instruction("je __rt_eval_header_remove_all");                  // header_remove(null) removes every header too
        emitter.instruction("cmp rax, 1");                                      // runtime tag 1 = string
        emitter.instruction("jne __rt_eval_header_remove_convert");             // any other name is converted to its string form
        emitter.instruction("mov rsi, rdx");                                    // pass the name length beside the pointer borrowed in rdi
    }
    abi::emit_jump(emitter, "__rt_eval_header_remove_borrowed");
    emitter.label("__rt_eval_header_remove_all");
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 0), 0);
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 1), -1);
    emitter.label("__rt_eval_header_remove_borrowed");
    abi::emit_call_label(emitter, "__rt_header_remove");
    abi::emit_jump(emitter, "__rt_eval_header_remove_result");
    // -- the conversion may allocate; the free ignores scratch and static strings --
    emitter.label("__rt_eval_header_remove_convert");
    abi::emit_load_temporary_stack_slot(emitter, result, TRY_HANDLER_SLOT_SIZE);
    abi::emit_call_label(emitter, "__rt_mixed_cast_string");
    let (pointer, _) = abi::string_result_regs(emitter);
    abi::emit_store_to_sp(emitter, pointer, OWNED_BLOCK_SLOT);
    if arm {
        emitter.instruction("mov x0, x1");                                      // pass the name pointer
        emitter.instruction("mov x1, x2");                                      // pass the name length
    } else {
        emitter.instruction("mov rdi, rax");                                    // pass the name pointer
        emitter.instruction("mov rsi, rdx");                                    // pass the name length
    }
    abi::emit_call_label(emitter, "__rt_header_remove");
    abi::emit_load_temporary_stack_slot(emitter, result, OWNED_BLOCK_SLOT);
    abi::emit_call_label(emitter, "__rt_heap_free");
    emitter.label("__rt_eval_header_remove_result");
    publish_null(emitter);
}

/// Publishes a boxed null result and the success status.
fn publish_null(emitter: &mut Emitter) {
    emitter.bl_c("__elephc_eval_value_null");
    publish_result(emitter);
}

/// Moves the boxed cell in the result register to the caller and reports success.
fn publish_result(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    let output = abi::symbol_scratch_reg(emitter);
    abi::emit_load_temporary_stack_slot(emitter, output, RESULT_SLOT);
    abi::emit_store_to_address(emitter, result, output, 0);
    abi::emit_load_int_immediate(emitter, result, RuntimeBuiltinStatus::Success as i64);
}

/// Loads argument `index` converted by `cast`, or `default` when the call omits it.
fn load_scalar_argument(
    emitter: &mut Emitter,
    index: usize,
    cast: &str,
    default: i64,
    prefix: &str,
) {
    let result = abi::int_result_reg(emitter);
    let present = format!("{prefix}_{index}_present");
    let done = format!("{prefix}_{index}_done");
    abi::emit_load_temporary_stack_slot(emitter, result, COUNT_SLOT);
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction(&format!("cmp x0, #{index}"));                      // did the call pass this argument?
        emitter.instruction(&format!("b.hi {present}"));                        // convert the supplied cell
    } else {
        emitter.instruction(&format!("cmp rax, {index}"));                      // did the call pass this argument?
        emitter.instruction(&format!("ja {present}"));                          // convert the supplied cell
    }
    abi::emit_load_int_immediate(emitter, result, default);
    abi::emit_jump(emitter, &done);
    emitter.label(&present);
    abi::emit_load_temporary_stack_slot(emitter, result, ARGUMENTS_SLOT);
    abi::emit_load_from_address(emitter, result, result, index * 8);
    abi::emit_call_label(emitter, cast);
    emitter.label(&done);
}

/// Runs `header()` over the borrowed cells and publishes a boxed null result.
///
/// The count slot is reused for the replace flag once no argument is left to test. The line is
/// borrowed from a string cell; any other line is converted, and the boundary then owns that
/// string, which is freed here after the call or by the boundary when a warning handler throws.
fn header_body(emitter: &mut Emitter) {
    let arm = emitter.target.arch == Arch::AArch64;
    let result = abi::int_result_reg(emitter);
    load_scalar_argument(emitter, 2, "__rt_mixed_cast_int", 0, "__rt_eval_header");
    abi::emit_store_to_sp(emitter, result, SPARE_SLOT);
    load_scalar_argument(emitter, 1, "__rt_mixed_cast_bool", 1, "__rt_eval_header");
    abi::emit_store_to_sp(emitter, result, COUNT_SLOT);
    abi::emit_load_temporary_stack_slot(emitter, result, ARGUMENTS_SLOT);
    abi::emit_load_from_address(emitter, result, result, 0);
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    if arm {
        emitter.instruction("cmp x0, #1");                                      // runtime tag 1 = string
        emitter.instruction("b.ne __rt_eval_header_convert");                   // any other line is converted to its string form
    } else {
        emitter.instruction("cmp rax, 1");                                      // runtime tag 1 = string
        emitter.instruction("jne __rt_eval_header_convert");                    // any other line is converted to its string form
        emitter.instruction("mov rax, rdi");                                    // carry the borrowed pointer beside the length in rdx
    }
    abi::emit_jump(emitter, "__rt_eval_header_call");
    emitter.label("__rt_eval_header_convert");
    abi::emit_load_temporary_stack_slot(emitter, result, ARGUMENTS_SLOT);
    abi::emit_load_from_address(emitter, result, result, 0);
    abi::emit_call_label(emitter, "__rt_mixed_cast_string");
    let (pointer, _) = abi::string_result_regs(emitter);
    abi::emit_store_to_sp(emitter, pointer, OWNED_BLOCK_SLOT);
    // -- run the compiled header() with its four arguments --
    emitter.label("__rt_eval_header_call");
    if arm {
        emitter.instruction("mov x0, x1");                                      // pass the line pointer
        emitter.instruction("mov x1, x2");                                      // pass the line length
    } else {
        emitter.instruction("mov rdi, rax");                                    // pass the line pointer
        emitter.instruction("mov rsi, rdx");                                    // pass the line length
    }
    let replace = abi::int_arg_reg_name(emitter.target, 2);
    let status = abi::int_arg_reg_name(emitter.target, 3);
    abi::emit_load_temporary_stack_slot(emitter, replace, COUNT_SLOT);
    abi::emit_load_temporary_stack_slot(emitter, status, SPARE_SLOT);
    abi::emit_call_label(emitter, "__rt_header");
    abi::emit_load_temporary_stack_slot(emitter, result, OWNED_BLOCK_SLOT);
    abi::emit_branch_if_int_result_zero(emitter, "__rt_eval_header_result");
    abi::emit_call_label(emitter, "__rt_heap_free");
    emitter.label("__rt_eval_header_result");
    publish_null(emitter);
}

/// Runs `http_response_code()` and publishes the boxed cell it returns.
fn status_body(emitter: &mut Emitter) {
    load_scalar_argument(emitter, 0, "__rt_mixed_cast_int", 0, "__rt_eval_status");
    if emitter.target.arch == Arch::X86_64 {
        emitter.instruction("mov rdi, rax");                                    // pass the requested status, zero to read it
    }
    abi::emit_call_label(emitter, "__rt_http_response_code");
    publish_result(emitter);
}
