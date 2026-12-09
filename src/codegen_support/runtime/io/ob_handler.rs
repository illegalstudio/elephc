//! Purpose:
//! Emits the user output-handler invocation core for the `ob_*` builtins:
//! `__rt_ob_apply_handler` (phase computation and the in-handler guard),
//! `__rt_ob_result_to_bytes` (maps a handler's Mixed result to the replacement
//! triple), `__rt_ob_invoke_descriptor` (calls an AOT callable descriptor
//! through its uniform `(descriptor, mixed-arg-array)` invoker),
//! `__rt_ob_eval_trampoline` (calls the installed magician hook for
//! eval-registered handlers), and `__rt_ob_notice_named` (the PHP-parity
//! "Failed to … buffer of NAME (LEVEL)" notice writer).
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::io`.
//! - The flush/clean paths in `ob_buffer.rs` call `__rt_ob_apply_handler`
//!   before emitting or discarding buffered bytes.
//!
//! Key details:
//! - Handler stub ABI: `stub(env, buf_ptr, buf_len, phase)` returns the
//!   replacement triple (`x0`/`rax` = replaced?, then the owned replacement
//!   string pair in `x1`/`rdi` + `x2`/`rdx`). AOT handlers use
//!   `__rt_ob_invoke_descriptor` with env = retained callable-descriptor
//!   pointer; eval handlers use `__rt_ob_eval_trampoline` with env = magician
//!   registry id.
//! - `__rt_ob_result_to_bytes` maps `false` → pass-through and anything else
//!   through `__rt_mixed_cast_string` + `__rt_str_persist` (PHP casts handler
//!   returns to strings; `null` becomes ""). The persist happens BEFORE the
//!   descriptor path releases its argument container: identity handlers return
//!   an argument cell, so releasing first would free the bytes being returned.
//! - `__rt_ob_apply_handler(slot, phase)` ORs in PHP_OUTPUT_HANDLER_START on
//!   the handler's first run and sets `_ob_in_handler` around the call so
//!   handler-produced output is discarded and nested `ob_start()` is fatal.
//!   While a highlight body holds an exception (`_ob_held_exc`), it calls no user
//!   handler and reports pass-through, so the buffer is disabled, as php's
//!   `zend_call_function()` refuses to call one with an exception pending.

use elephc_memoir::buffers::output::{self, ControlField, SlotField};
use crate::codegen_support::abi;
use crate::codegen_support::{emit::Emitter, platform::Arch};

/// PHP_OUTPUT_HANDLER_START: ORed into the phase on the handler's first run.
const OB_PHASE_START: i64 = 1;

/// Emits `__rt_ob_apply_handler`: run the buffer's user handler, if any.
///
/// Inputs: `x0`/`rdi` = slot index, `x1`/`rsi` = base phase bits.
/// Outputs: `x0`/`rax` = 1 when the handler replaced the contents (then
/// `x1`/`rdi` + `x2`/`rdx` hold the owned replacement string pair), 0 for
/// pass-through (no handler, or the handler returned `false`).
pub fn emit_ob_apply_handler(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_ob_apply_handler_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: ob_apply_handler ---");
    emitter.label_global("__rt_ob_apply_handler");
    // frame: [0]=slot index, [8]=phase, [16]=replaced flag, [24]=rep ptr, [32]=rep len
    emitter.instruction("sub sp, sp, #64");                                     // allocate the apply-handler frame
    emitter.instruction("stp x29, x30, [sp, #48]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #48");                                    // establish the apply-handler frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the buffer slot index
    emitter.instruction("str x1, [sp, #8]");                                    // save the base phase bits
    output::emit_load_slot_field(emitter, "x10", "x0", "x9", SlotField::HandlerStub);
    emitter.instruction("cbz x10, __rt_ob_apply_none");                         // default handler — report pass-through
    output::emit_load_slot_field(emitter, "x12", "x0", "x11", SlotField::Flags);
    emitter.instruction("tbnz x12, #13, __rt_ob_apply_none");                   // disabled handlers do not run again
    abi::emit_load_symbol_to_reg(emitter, "x13", "_ob_held_exc", 0);
    emitter.instruction("cbnz x13, __rt_ob_apply_none");                        // a pending exception keeps php from calling it: it fails and is disabled
    emitter.instruction("orr x12, x12, #4096");                                 // publish STARTED before invoking PHP
    output::emit_store_slot_field(emitter, "x12", "x0", "x11", SlotField::Flags);
    // -- first-run START bit + started flag --
    output::emit_load_slot_field(emitter, "x12", "x0", "x11", SlotField::Started);
    emitter.instruction("cbnz x12, __rt_ob_apply_started");                     // already started — keep the base phase
    emitter.instruction("ldr x12, [sp, #8]");                                   // reload the base phase bits
    emitter.instruction(&format!("orr x12, x12, #{}", OB_PHASE_START));         // first handler run adds PHP_OUTPUT_HANDLER_START
    emitter.instruction("str x12, [sp, #8]");                                   // save the augmented phase bits
    emitter.instruction("mov x12, #1");                                         // mark the handler as started
    output::emit_store_slot_field(emitter, "x12", "x0", "x11", SlotField::Started);
    emitter.label("__rt_ob_apply_started");
    // -- marshal stub arguments: env, buffer ptr, buffer len, phase --
    output::emit_load_slot_field(emitter, "x9", "x0", "x11", SlotField::HandlerEnvironment);
    output::emit_load_slot_field(emitter, "x1", "x0", "x11", SlotField::Pointer);
    output::emit_load_slot_field(emitter, "x2", "x0", "x11", SlotField::Length);
    emitter.instruction("ldr x3, [sp, #8]");                                    // pass the final phase bits
    emitter.instruction("mov x0, x9");                                          // pass the handler env word
    // -- run the handler with its output discarded --
    output::emit_control_address(emitter, "x9", ControlField::InHandler);
    emitter.instruction("mov x11, #1");                                         // handler is about to run
    emitter.instruction("str x11, [x9]");                                       // set the in-handler flag (discard handler output)
    emitter.instruction("blr x10");                                             // invoke the handler stub → replacement triple
    emitter.instruction("str x0, [sp, #16]");                                   // save the replaced flag across the flag clear
    emitter.instruction("str x1, [sp, #24]");                                   // save the replacement string pointer
    emitter.instruction("str x2, [sp, #32]");                                   // save the replacement string length
    output::emit_control_address(emitter, "x9", ControlField::InHandler);
    emitter.instruction("str xzr, [x9]");                                       // clear the in-handler flag
    emitter.instruction("ldr x0, [sp, #16]");                                   // return the replaced flag
    emitter.instruction("ldr x1, [sp, #24]");                                   // return the replacement string pointer
    emitter.instruction("ldr x2, [sp, #32]");                                   // return the replacement string length
    emitter.instruction("b __rt_ob_apply_done");                                // finish
    emitter.label("__rt_ob_apply_none");
    emitter.instruction("mov x0, #0");                                          // report pass-through
    emitter.label("__rt_ob_apply_done");
    emitter.instruction("ldp x29, x30, [sp, #48]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #64");                                     // release the apply-handler frame
    emitter.instruction("ret");                                                 // return the replacement triple
}

/// Emits the Linux x86_64 variant of `__rt_ob_apply_handler`.
fn emit_ob_apply_handler_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ob_apply_handler ---");
    emitter.label_global("__rt_ob_apply_handler");
    // frame: [rbp-8]=slot, [rbp-16]=phase, [rbp-24]=replaced, [rbp-32]=ptr, [rbp-40]=len
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the apply-handler frame pointer
    emitter.instruction("sub rsp, 48");                                         // reserve the apply-handler local slots (16-aligned)
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the buffer slot index
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the base phase bits
    output::emit_load_slot_field(emitter, "r10", "rdi", "r9", SlotField::HandlerStub);
    emitter.instruction("test r10, r10");                                       // does this buffer have a user handler?
    emitter.instruction("jz __rt_ob_apply_none_x86");                           // default handler — report pass-through
    output::emit_slot_field_entry_address(emitter, "r11", "rdi", SlotField::Flags);
    emitter.instruction("test QWORD PTR [r11], 8192");                          // inspect whether a previous invocation disabled the handler
    emitter.instruction("jnz __rt_ob_apply_none_x86");                          // disabled handlers permanently pass raw bytes through
    emitter.instruction("or QWORD PTR [r11], 4096");                            // publish STARTED before calling PHP
    // -- first-run START bit + started flag --
    output::emit_slot_field_entry_address(emitter, "r11", "rdi", SlotField::Started);
    emitter.instruction("mov rax, QWORD PTR [r11]");                            // load the slot's started flag
    emitter.instruction("test rax, rax");                                       // has the handler run before?
    emitter.instruction("jnz __rt_ob_apply_started_x86");                       // already started — keep the base phase
    emitter.instruction(&format!("or QWORD PTR [rbp - 16], {}", OB_PHASE_START)); // first handler run adds PHP_OUTPUT_HANDLER_START
    emitter.instruction("mov QWORD PTR [r11], 1");                              // publish the started flag
    emitter.label("__rt_ob_apply_started_x86");
    // -- marshal stub arguments: env, buffer ptr, buffer len, phase --
    output::emit_load_slot_field(emitter, "rax", "rdi", "r11", SlotField::HandlerEnvironment);
    output::emit_load_slot_field(emitter, "rsi", "rdi", "r11", SlotField::Pointer);
    output::emit_load_slot_field(emitter, "rdx", "rdi", "r11", SlotField::Length);
    emitter.instruction("mov rcx, QWORD PTR [rbp - 16]");                       // pass the final phase bits
    emitter.instruction("mov rdi, rax");                                        // pass the handler env word
    // -- run the handler with its output discarded --
    output::emit_control_address(emitter, "r9", ControlField::InHandler);
    emitter.instruction("mov QWORD PTR [r9], 1");                               // set the in-handler flag (discard handler output)
    emitter.instruction("call r10");                                            // invoke the handler stub → replacement triple
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // save the replaced flag across the flag clear
    emitter.instruction("mov QWORD PTR [rbp - 32], rdi");                       // save the replacement string pointer
    emitter.instruction("mov QWORD PTR [rbp - 40], rdx");                       // save the replacement string length
    output::emit_control_address(emitter, "r9", ControlField::InHandler);
    emitter.instruction("mov QWORD PTR [r9], 0");                               // clear the in-handler flag
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // return the replaced flag
    emitter.instruction("mov rdi, QWORD PTR [rbp - 32]");                       // return the replacement string pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 40]");                       // return the replacement string length
    emitter.instruction("jmp __rt_ob_apply_done_x86");                          // finish
    emitter.label("__rt_ob_apply_none_x86");
    emitter.instruction("xor eax, eax");                                        // report pass-through
    emitter.label("__rt_ob_apply_done_x86");
    emitter.instruction("add rsp, 48");                                         // release the apply-handler local slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the replacement triple
}

/// Emits `__rt_ob_result_to_bytes`: map one handler result cell to the
/// replacement triple.
///
/// Input: `x0`/`rax` = Mixed result cell (0 = pass-through). Output:
/// `x0`/`rax` = replaced?, `x1`/`rdi` + `x2`/`rdx` = owned replacement string
/// pair. Boolean `false` maps to pass-through; every other value is cast to a
/// string (PHP semantics: `null` → "", `true` → "1", numbers stringified) and
/// persisted while the cell is still alive. The cell is released.
pub fn emit_ob_result_to_bytes(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_ob_result_to_bytes_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: ob_result_to_bytes ---");
    emitter.label_global("__rt_ob_result_to_bytes");
    // frame: [0]=result cell, [8]=rep ptr, [16]=rep len
    emitter.instruction("sub sp, sp, #48");                                     // allocate the result-mapping frame
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the result-mapping frame pointer
    emitter.instruction("cbz x0, __rt_ob_res_none");                            // no result cell — pass the raw bytes through
    emitter.instruction("str x0, [sp, #0]");                                    // save the handler result cell
    emitter.instruction("bl __rt_mixed_unbox");                                 // expose the result tag and payload words
    elephc_memoir::emit_compare_value_tag(emitter, "x0", elephc_memoir::ValueTag::STRING); // string payloads already provide a borrowed byte pair
    emitter.instruction("b.eq __rt_ob_res_persist");                            // persist strings once while their result cell remains alive
    elephc_memoir::emit_compare_value_tag(emitter, "x0", elephc_memoir::ValueTag::BOOL);                                          // is the result a boolean cell?
    emitter.instruction("b.ne __rt_ob_res_cast");                               // non-bool results are stringified
    emitter.instruction("cbnz x1, __rt_ob_res_cast");                           // boolean true is stringified like PHP ("1")
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the result cell for release
    emitter.instruction("bl __rt_decref_any");                                  // release the boolean false result cell
    emitter.instruction("b __rt_ob_res_none");                                  // report pass-through
    emitter.label("__rt_ob_res_cast");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the result cell for the string cast
    emitter.instruction("bl __rt_mixed_cast_string");                           // cast the handler result to a PHP string pair
    emitter.label("__rt_ob_res_persist");
    elephc_memoir::buffers::output::emit_persist_result_and_release_cell(emitter);
    emitter.instruction("mov x0, #1");                                          // report that the contents were replaced
    emitter.instruction("b __rt_ob_res_done");                                  // finish
    emitter.label("__rt_ob_res_none");
    emitter.instruction("mov x0, #0");                                          // report pass-through
    emitter.label("__rt_ob_res_done");
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the result-mapping frame
    emitter.instruction("ret");                                                 // return the replacement triple
}

/// Emits the Linux x86_64 variant of `__rt_ob_result_to_bytes`.
fn emit_ob_result_to_bytes_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ob_result_to_bytes ---");
    emitter.label_global("__rt_ob_result_to_bytes");
    // frame: [rbp-8]=result cell, [rbp-16]=rep ptr, [rbp-24]=rep len
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the result-mapping frame pointer
    emitter.instruction("sub rsp, 32");                                         // reserve the result-mapping local slots (16-aligned)
    emitter.instruction("test rax, rax");                                       // did the handler produce a result cell?
    emitter.instruction("jz __rt_ob_res_none_x86");                             // no result cell — pass the raw bytes through
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the handler result cell
    emitter.instruction("call __rt_mixed_unbox");                               // expose the result tag and payload words
    elephc_memoir::emit_compare_value_tag(emitter, "rax", elephc_memoir::ValueTag::STRING); // a string result already carries its borrowed byte pair
    emitter.instruction("jne __rt_ob_res_nonstring_x86");                       // other PHP values still require scalar string conversion
    emitter.instruction("mov rax, rdi");                                        // adapt the borrowed string payload to persistence input
    emitter.instruction("jmp __rt_ob_res_persist_x86");                         // avoid allocating an unused intermediate string copy
    emitter.label("__rt_ob_res_nonstring_x86");
    elephc_memoir::emit_compare_value_tag(emitter, "rax", elephc_memoir::ValueTag::BOOL);                                          // is the result a boolean cell?
    emitter.instruction("jne __rt_ob_res_cast_x86");                            // non-bool results are stringified
    emitter.instruction("test rdi, rdi");                                       // boolean payload: false = 0
    emitter.instruction("jnz __rt_ob_res_cast_x86");                            // boolean true is stringified like PHP ("1")
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the result cell for release
    emitter.instruction("call __rt_decref_any");                                // release the boolean false result cell
    emitter.instruction("jmp __rt_ob_res_none_x86");                            // report pass-through
    emitter.label("__rt_ob_res_cast_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the result cell for the string cast
    emitter.instruction("call __rt_mixed_cast_string");                         // cast the handler result to a PHP string pair
    emitter.label("__rt_ob_res_persist_x86");
    elephc_memoir::buffers::output::emit_persist_result_and_release_cell(emitter);
    emitter.instruction("mov eax, 1");                                          // report that the contents were replaced
    emitter.instruction("jmp __rt_ob_res_done_x86");                            // finish
    emitter.label("__rt_ob_res_none_x86");
    emitter.instruction("xor eax, eax");                                        // report pass-through
    emitter.label("__rt_ob_res_done_x86");
    emitter.instruction("add rsp, 32");                                         // release the result-mapping local slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the replacement triple
}

/// Emits the descriptor invocation with the PHP output handler's result mapper.
pub fn emit_ob_invoke_descriptor(emitter: &mut Emitter) {
    elephc_memoir::buffers::output_callback::emit_invoke_descriptor(emitter, "__rt_ob_result_to_bytes");
}

/// Emits `__rt_ob_eval_trampoline`: run an eval-registered output handler by
/// calling the installed magician hook and mapping its result cell.
///
/// Inputs match the handler stub ABI: `x0`/`rdi` = env (registry id),
/// `x1`/`rsi` = buffer pointer, `x2`/`rdx` = buffer length, `x3`/`rcx` = phase.
/// Output: the replacement triple (pass-through when no hook is installed).
pub fn emit_ob_eval_trampoline(emitter: &mut Emitter) {
    super::ob_eval_handler::emit(emitter);
}

/// Emits `__rt_ob_notice_named`: write a flags-gated ob_* notice with the
/// buffer's handler name and level, PHP-style: `<prefix>NAME (LEVEL)\n`.
///
/// Inputs: `x0`/`rdi` = message prefix pointer, `x1`/`rsi` = prefix length,
/// `x2`/`rdx` = slot index. No result. Routed through `__rt_stdout_write`, so
/// active buffers capture the notice like PHP with display_errors enabled.
pub fn emit_ob_notice_named(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_ob_notice_named_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: ob_notice_named ---");
    emitter.label_global("__rt_ob_notice_named");
    emitter.instruction("sub sp, sp, #32");                                     // allocate the notice frame
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // establish the notice frame pointer
    emitter.instruction("str x2, [sp, #0]");                                    // save the buffer slot index
    emitter.instruction("bl __rt_stdout_write");                                // write the notice prefix
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the buffer slot index
    output::emit_load_slot_field(emitter, "x0", "x9", "x10", SlotField::NamePointer);
    output::emit_load_slot_field(emitter, "x1", "x9", "x10", SlotField::NameLength);
    emitter.instruction("bl __rt_stdout_write");                                // write the handler display name
    abi::emit_symbol_address(emitter, "x0", "_ob_ntc_g_open");                  // load the " (" separator
    emitter.instruction("mov x1, #2");                                          // separator byte length
    emitter.instruction("bl __rt_stdout_write");                                // write the separator
    emitter.instruction("ldr x0, [sp, #0]");                                    // itoa input = the buffer slot index
    emitter.instruction("bl __rt_itoa");                                        // format the level → x1=ptr, x2=len
    emitter.instruction("mov x0, x1");                                          // write pointer = the formatted level
    emitter.instruction("mov x1, x2");                                          // write length = the formatted level length
    emitter.instruction("bl __rt_stdout_write");                                // write the level digits
    abi::emit_symbol_address(emitter, "x0", "_ob_ntc_g_close");                 // load the ")\n" terminator
    emitter.instruction("mov x1, #2");                                          // terminator byte length
    emitter.instruction("bl __rt_stdout_write");                                // write the terminator
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the notice frame
    emitter.instruction("ret");                                                 // return to caller
}

/// Emits the Linux x86_64 variant of `__rt_ob_notice_named`.
fn emit_ob_notice_named_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ob_notice_named ---");
    emitter.label_global("__rt_ob_notice_named");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the notice frame pointer
    emitter.instruction("sub rsp, 16");                                         // reserve an aligned slot for the slot index
    emitter.instruction("mov QWORD PTR [rbp - 8], rdx");                        // save the buffer slot index
    emitter.instruction("call __rt_stdout_write");                              // write the notice prefix
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the buffer slot index
    output::emit_load_slot_field(emitter, "rdi", "r10", "r11", SlotField::NamePointer);
    output::emit_load_slot_field(emitter, "rsi", "r10", "r11", SlotField::NameLength);
    emitter.instruction("call __rt_stdout_write");                              // write the handler display name
    abi::emit_symbol_address(emitter, "rdi", "_ob_ntc_g_open");                 // load the " (" separator
    emitter.instruction("mov esi, 2");                                          // separator byte length
    emitter.instruction("call __rt_stdout_write");                              // write the separator
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // itoa input = the buffer slot index
    emitter.instruction("call __rt_itoa");                                      // format the level → rax=ptr, rdx=len
    emitter.instruction("mov rdi, rax");                                        // write pointer = the formatted level
    emitter.instruction("mov rsi, rdx");                                        // write length = the formatted level length
    emitter.instruction("call __rt_stdout_write");                              // write the level digits
    abi::emit_symbol_address(emitter, "rdi", "_ob_ntc_g_close");                // load the ")\n" terminator
    emitter.instruction("mov esi, 2");                                          // terminator byte length
    emitter.instruction("call __rt_stdout_write");                              // write the terminator
    emitter.instruction("add rsp, 16");                                         // release the notice frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to caller
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{Arch, Platform, Target};

    /// Renders the handler-invocation helpers for one target.
    fn render(platform: Platform, arch: Arch) -> String {
        let mut emitter = Emitter::new(Target::new(platform, arch));
        emit_ob_apply_handler(&mut emitter);
        emit_ob_result_to_bytes(&mut emitter);
        emit_ob_invoke_descriptor(&mut emitter);
        emit_ob_eval_trampoline(&mut emitter);
        emit_ob_notice_named(&mut emitter);
        emitter.output()
    }

    /// Verifies every target exports the handler helper labels.
    #[test]
    fn emits_global_labels_for_all_targets() {
        for (platform, arch) in [
            (Platform::MacOS, Arch::AArch64),
            (Platform::Linux, Arch::AArch64),
            (Platform::Linux, Arch::X86_64),
        ] {
            let asm = render(platform, arch);
            for label in [
                "__rt_ob_apply_handler",
                "__rt_ob_result_to_bytes",
                "__rt_ob_invoke_descriptor",
                "__rt_ob_eval_trampoline",
                "__rt_ob_notice_named",
            ] {
                assert!(
                    asm.contains(&format!(".globl {label}\n")),
                    "missing {label} for {:?}/{:?}",
                    platform,
                    arch
                );
            }
        }
    }

    /// Verifies the descriptor invocation goes through the uniform invoker slot
    /// and maps its result before the argument container is released.
    #[test]
    fn invoke_descriptor_maps_result_before_container_release() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_ob_invoke_descriptor(&mut emitter);
            let asm = emitter.output();
            let (success, _) = asm.split_once("\n__rt_ob_invoke_desc_missing")
                .expect("missing-invoker fallback");
            let (load, map, release) = if target.arch == Arch::X86_64 {
                ("[r10 + 56]", "call __rt_ob_result_to_bytes", "call __rt_decref_any")
            } else {
                ("[x9, #56]", "bl __rt_ob_result_to_bytes", "bl __rt_decref_any")
            };
            let invoker_load = success.find(load).expect("invoker slot load");
            let mapper = success.find(map).expect("descriptor result mapper call");
            assert!(invoker_load < mapper, "{name}");
            assert!(success[mapper..].contains(release), "{name}: missing argument release");
            assert!(success.contains("__rt_array_push_refcounted"));
        }
    }

    /// Verifies apply_handler guards handler output with the in-handler flag and
    /// the result mapper treats boolean false as pass-through.
    #[test]
    fn apply_handler_guards_and_maps_false_to_passthrough() {
        let mac = render(Platform::MacOS, Arch::AArch64);
        assert!(mac.contains("_ob_in_handler"));
        assert!(mac.contains("bl __rt_mixed_unbox"));
        assert!(mac.contains("bl __rt_mixed_cast_string"));
        let linux_x86 = render(Platform::Linux, Arch::X86_64);
        assert!(linux_x86.contains("_ob_in_handler"));
        assert!(linux_x86.contains("call __rt_mixed_cast_string"));
    }
}
