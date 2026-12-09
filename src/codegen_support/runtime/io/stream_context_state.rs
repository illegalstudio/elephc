//! Purpose:
//! Emits the per-context state of PHP stream contexts: the record every
//! `stream_context_create()` result owns, the one routine that makes a record's
//! options and notification callback the active ones, its destructor, and the
//! ownership-aware stores of the active slots.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::io`.
//! - `crate::codegen::lower_inst::builtins::io` (create, option and params builtins, and the
//!   one shared wrapper every opener goes through when it is handed a context).
//! - `__rt_mixed_free_deep`, whose resource kind 10 arm calls `__rt_stream_context_free`.
//!
//! Key details:
//! - THE DEFAULT CONTEXT LIVES IN THE TWO GLOBALS `_stream_context_options` and
//!   `_stream_notification_callback`, so a stream opened without a context reads them exactly as
//!   before and pays nothing for contexts existing.
//! - A user context is a 16-byte heap record `[options hash, notification descriptor]` and its
//!   resource payload IS the record address. Kind 10 (stream-context) in the Mixed cell's high
//!   word marks it; the cell's destructor frees the record when the last owner drops.
//! - `__rt_stream_context_swap` EXCHANGES the record's two words with the globals. Calling it
//!   once makes the context active, calling it again with the same payload restores the default,
//!   so every consumer of the globals (the http request builder, the socket option readers, the
//!   notification shim, set/get option) works on a context without knowing contexts exist.
//! - A payload that is not a record address is ignored by the swap and the destructor: the
//!   default context payload and eval's payloads sit at `1 << 62` and above, descriptors below
//!   `0x10000`. Both ranges are rejected by one range test.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Payloads below this are descriptors or the standard streams, never record addresses.
const RECORD_PAYLOAD_MIN: i64 = 0x10000;

/// Emits every stream-context state helper for the active target.
pub fn emit_stream_context_state(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_x86_64(emitter);
        return;
    }
    emit_aarch64(emitter);
}

/// AArch64 helpers. The swap clobbers only x9-x13; every other register survives.
fn emit_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stream_context_new (fresh empty record) ---");
    emitter.label_global("__rt_stream_context_new");
    emitter.instruction("sub sp, sp, #16");                                     // reserve the frame record
    emitter.instruction("stp x29, x30, [sp]");                                  // preserve the caller frame
    emitter.instruction("mov x29, sp");                                         // establish the frame
    emitter.instruction("mov x0, #16");                                         // two words: options hash, notification descriptor
    abi::emit_call_label(emitter, "__rt_heap_alloc");
    emitter.instruction("stp xzr, xzr, [x0]");                                  // a new context holds no options and no callback
    emitter.instruction("ldp x29, x30, [sp]");                                  // restore the caller frame
    emitter.instruction("add sp, sp, #16");                                     // release the frame record
    emitter.instruction("ret");                                                 // x0 = record address = the resource payload

    emitter.blank();
    emitter.comment("--- runtime: stream_context_swap (x9 = payload) ---");
    emitter.label_global("__rt_stream_context_swap");
    emitter.instruction(&format!("cmp x9, #{}", RECORD_PAYLOAD_MIN));           // descriptors and standard streams are not records
    emitter.instruction("b.lo __rt_stream_context_swap_done");                  // nothing to swap for them
    emitter.instruction("lsr x10, x9, #48");                                    // the default context and eval payloads sit at 1 << 62 and above
    emitter.instruction("cbnz x10, __rt_stream_context_swap_done");             // those use the globals directly
    abi::emit_symbol_address(emitter, "x11", "_stream_context_options");
    emitter.instruction("ldr x10, [x9]");                                       // the record's options
    emitter.instruction("ldr x12, [x11]");                                      // the active options
    emitter.instruction("str x12, [x9]");                                       // the record keeps what was active
    emitter.instruction("str x10, [x11]");                                      // the record's options become the active ones
    abi::emit_symbol_address(emitter, "x11", "_stream_notification_callback");
    emitter.instruction("ldr x10, [x9, #8]");                                   // the record's notification descriptor
    emitter.instruction("ldr x12, [x11]");                                      // the active notification descriptor
    emitter.instruction("str x12, [x9, #8]");                                   // the record keeps what was active
    emitter.instruction("str x10, [x11]");                                      // the record's callback becomes the active one
    emitter.label("__rt_stream_context_swap_done");
    emitter.instruction("ret");                                                 // x0-x8 and the float registers are untouched

    emitter.blank();
    emitter.comment("--- runtime: stream_context_free (x0 = payload) ---");
    emitter.label_global("__rt_stream_context_free");
    emitter.instruction(&format!("cmp x0, #{}", RECORD_PAYLOAD_MIN));           // only a record address owns heap storage
    emitter.instruction("b.lo __rt_stream_context_free_done");                  // a descriptor-sized payload owns nothing
    emitter.instruction("lsr x9, x0, #48");                                     // default, eval and closed payloads are far above any address
    emitter.instruction("cbnz x9, __rt_stream_context_free_done");              // they own nothing either
    emitter.instruction("sub sp, sp, #32");                                     // reserve the record slot and the frame record
    emitter.instruction("stp x29, x30, [sp, #16]");                             // preserve the caller frame
    emitter.instruction("add x29, sp, #16");                                    // establish the frame
    emitter.instruction("str x0, [sp]");                                        // keep the record across the releases
    abi::emit_symbol_address(emitter, "x9", "_stream_fd_context");
    emitter.instruction("mov x10, #0");                                         // descriptor index
    emitter.label("__rt_stream_context_free_unlink");
    emitter.instruction("ldr x11, [x9, x10, lsl #3]");                          // the context this descriptor was opened with
    emitter.instruction("cmp x11, x0");                                         // is it the record being freed?
    emitter.instruction("b.ne __rt_stream_context_free_unlink_next");           // no
    emitter.instruction("str xzr, [x9, x10, lsl #3]");                          // the stream falls back to the default context
    emitter.label("__rt_stream_context_free_unlink_next");
    emitter.instruction("add x10, x10, #1");                                    // next descriptor
    emitter.instruction("cmp x10, #256");                                       // scanned every slot?
    emitter.instruction("b.lo __rt_stream_context_free_unlink");                // keep scanning
    emitter.instruction("ldr x0, [x0]");                                        // the record's options hash
    emitter.instruction("cbz x0, __rt_stream_context_free_callback");           // a context without options has nothing to release
    abi::emit_call_label(emitter, "__rt_decref_any");
    emitter.label("__rt_stream_context_free_callback");
    emitter.instruction("ldr x9, [sp]");                                        // reload the record
    emitter.instruction("ldr x0, [x9, #8]");                                    // the record's notification descriptor
    emitter.instruction("cbz x0, __rt_stream_context_free_record");             // no callback was registered
    abi::emit_call_label(emitter, "__rt_decref_any");
    emitter.label("__rt_stream_context_free_record");
    emitter.instruction("ldr x0, [sp]");                                        // reload the record for the final free
    abi::emit_call_label(emitter, "__rt_heap_free");
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore the caller frame
    emitter.instruction("add sp, sp, #32");                                     // release the frame
    emitter.label("__rt_stream_context_free_done");
    emitter.instruction("ret");                                                 // the record is gone

    emitter.blank();
    emitter.comment("--- runtime: stream_context_options_set (x0 = borrowed options or 0) ---");
    emitter.label_global("__rt_stream_context_options_set");
    emitter.instruction("sub sp, sp, #32");                                     // reserve the input slot and the frame record
    emitter.instruction("stp x29, x30, [sp, #16]");                             // preserve the caller frame
    emitter.instruction("add x29, sp, #16");                                    // establish the frame
    emitter.instruction("str x0, [sp]");                                        // keep the new options across the retain
    emitter.instruction("cbz x0, __rt_stream_context_options_set_swap");        // clearing retains nothing
    abi::emit_call_label(emitter, "__rt_incref");
    emitter.label("__rt_stream_context_options_set_swap");
    emitter.instruction("ldr x1, [sp]");                                        // the options the active slot takes over
    abi::emit_symbol_address(emitter, "x9", "_stream_context_options");
    emitter.instruction("ldr x0, [x9]");                                        // the options being replaced
    emitter.instruction("str x1, [x9]");                                        // publish the replacement before releasing the old owner
    emitter.instruction("cbz x0, __rt_stream_context_options_set_done");        // nothing was installed before
    abi::emit_call_label(emitter, "__rt_decref_any");
    emitter.label("__rt_stream_context_options_set_done");
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore the caller frame
    emitter.instruction("add sp, sp, #32");                                     // release the frame
    emitter.instruction("ret");                                                 // the active options are the new ones

    emitter.blank();
    emitter.comment("--- runtime: stream_context_callback_set (x0 = retained descriptor or 0) ---");
    emitter.label_global("__rt_stream_context_callback_set");
    emitter.instruction("sub sp, sp, #16");                                     // reserve the frame record
    emitter.instruction("stp x29, x30, [sp]");                                  // preserve the caller frame
    emitter.instruction("mov x29, sp");                                         // establish the frame
    abi::emit_symbol_address(emitter, "x9", "_stream_notification_callback");
    emitter.instruction("ldr x1, [x9]");                                        // the descriptor being replaced
    emitter.instruction("str x0, [x9]");                                        // publish the replacement (the caller's retain is adopted)
    emitter.instruction("mov x0, x1");                                          // release the replaced descriptor
    emitter.instruction("cbz x0, __rt_stream_context_callback_set_done");       // nothing was registered before
    abi::emit_call_label(emitter, "__rt_decref_any");
    emitter.label("__rt_stream_context_callback_set_done");
    emitter.instruction("ldp x29, x30, [sp]");                                  // restore the caller frame
    emitter.instruction("add sp, sp, #16");                                     // release the frame record
    emitter.instruction("ret");                                                 // the active callback is the new one

    emitter.blank();
    emitter.comment("--- runtime: stream_context_apply_params (x0 = params hash, active context) ---");
    emitter.label_global("__rt_stream_context_apply_params");
    emitter.instruction("cbz x0, __rt_stream_context_apply_params_none");       // a missing params value changes nothing
    emitter.instruction("sub sp, sp, #32");                                     // reserve the hash slot and the frame record
    emitter.instruction("stp x29, x30, [sp, #16]");                             // preserve the caller frame
    emitter.instruction("add x29, sp, #16");                                    // establish the frame
    emitter.instruction("str x0, [sp]");                                        // keep the params across the kind probe
    abi::emit_call_label(emitter, "__rt_heap_kind");
    emitter.instruction("cmp x0, #3");                                          // only an associative array can carry a notification entry
    emitter.instruction("b.ne __rt_stream_context_apply_params_done");          // a list or a foreign value changes nothing
    emitter.instruction("ldr x0, [sp]");                                        // reload the params hash
    abi::emit_symbol_address(emitter, "x1", "_notification_key_str");
    emitter.instruction("mov x2, #12");                                         // strlen("notification")
    abi::emit_call_label(emitter, "__rt_hash_get");
    emitter.instruction("cbz x0, __rt_stream_context_apply_params_done");       // the params carry no notification entry
    // The slot keeps the original php value as a Mixed cell: stream_context_get_params() returns
    // it, and the notification shim fires it when it is a callable.
    emitter.instruction("cmp x3, #7");                                          // an already boxed Mixed entry?
    emitter.instruction("b.ne __rt_stream_context_apply_params_box");           // box every other value
    emitter.instruction("mov x0, x1");                                          // the entry's own cell
    abi::emit_call_label(emitter, "__rt_incref");                               // the context owns its own reference
    emitter.instruction("b __rt_stream_context_apply_params_set");              // publish it
    emitter.label("__rt_stream_context_apply_params_box");
    emitter.instruction("mov x0, x3");                                          // value tag
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // x0 = owned Mixed cell holding the value
    emitter.label("__rt_stream_context_apply_params_set");
    abi::emit_call_label(emitter, "__rt_stream_context_callback_set");
    emitter.label("__rt_stream_context_apply_params_done");
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore the caller frame
    emitter.instruction("add sp, sp, #32");                                     // release the frame
    emitter.label("__rt_stream_context_apply_params_none");
    emitter.instruction("ret");                                                 // the active context has its notification, if any

    emitter.blank();
    emitter.comment("--- runtime: stream_fd_context_get (x0 = descriptor -> x0 = record or 0) ---");
    emitter.label_global("__rt_stream_fd_context_get");
    emitter.instruction("cmp x0, #256");                                        // the table covers 256 descriptors
    emitter.instruction("b.hs __rt_stream_fd_context_get_none");                // anything else has no recorded context
    abi::emit_symbol_address(emitter, "x9", "_stream_fd_context");
    emitter.instruction("ldr x0, [x9, x0, lsl #3]");                            // the context record, or 0
    emitter.instruction("ret");                                                 // the stream's context
    emitter.label("__rt_stream_fd_context_get_none");
    emitter.instruction("mov x0, #0");                                          // the default context
    emitter.instruction("ret");                                                 // no recorded context

    emitter.blank();
    emitter.comment("--- runtime: stream_fd_context_note (x0 = boxed open result, x1 = record or 0) ---");
    emitter.label_global("__rt_stream_fd_context_note");
    emitter.instruction("cbz x1, __rt_stream_fd_context_note_done");            // no context was handed to the opener
    emitter.instruction("cbz x0, __rt_stream_fd_context_note_done");            // no result cell
    emitter.instruction("sub sp, sp, #32");                                     // reserve the record slot and the frame record
    emitter.instruction("stp x29, x30, [sp, #16]");                             // preserve the caller frame
    emitter.instruction("add x29, sp, #16");                                    // establish the frame
    emitter.instruction("str x1, [sp]");                                        // keep the record across the unbox
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    emitter.instruction("cmp x0, #9");                                          // only a resource result names a stream
    emitter.instruction("b.ne __rt_stream_fd_context_note_out");                // false and other results remember nothing
    emitter.instruction("cmp x2, #1");                                          // only a plain stream descriptor (kind 1)
    emitter.instruction("b.ne __rt_stream_fd_context_note_out");                // directories, pipes and contexts remember nothing
    emitter.instruction("cmp x1, #256");                                        // the table covers 256 descriptors
    emitter.instruction("b.hs __rt_stream_fd_context_note_out");                // higher ones fall back to the default context
    abi::emit_symbol_address(emitter, "x10", "_stream_fd_context");
    emitter.instruction("ldr x9, [sp]");                                        // the record
    emitter.instruction("str x9, [x10, x1, lsl #3]");                           // remember it for this descriptor
    emitter.label("__rt_stream_fd_context_note_out");
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore the caller frame
    emitter.instruction("add sp, sp, #32");                                     // release the frame
    emitter.label("__rt_stream_fd_context_note_done");
    emitter.instruction("ret");                                                 // done
}

/// x86_64 helpers. The swap clobbers only r10 and r11; every other register survives.
fn emit_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stream_context_new (fresh empty record) ---");
    emitter.label_global("__rt_stream_context_new");
    emitter.instruction("push rbp");                                            // preserve the caller frame
    emitter.instruction("mov rbp, rsp");                                        // establish the frame
    emitter.instruction("mov rax, 16");                                         // two words: options hash, notification descriptor
    abi::emit_call_label(emitter, "__rt_heap_alloc");
    emitter.instruction("mov QWORD PTR [rax], 0");                              // a new context holds no options
    emitter.instruction("mov QWORD PTR [rax + 8], 0");                          // and no callback
    emitter.instruction("pop rbp");                                             // restore the caller frame
    emitter.instruction("ret");                                                 // rax = record address = the resource payload

    emitter.blank();
    emitter.comment("--- runtime: stream_context_swap (r11 = payload) ---");
    emitter.label_global("__rt_stream_context_swap");
    emitter.instruction(&format!("cmp r11, {}", RECORD_PAYLOAD_MIN));           // descriptors and standard streams are not records
    emitter.instruction("jb __rt_stream_context_swap_done");                    // nothing to swap for them
    emitter.instruction("mov r10, r11");                                        // test the high bits of the payload
    emitter.instruction("shr r10, 48");                                         // the default context and eval payloads sit at 1 << 62 and above
    emitter.instruction("jnz __rt_stream_context_swap_done");                   // those use the globals directly
    emitter.instruction("push rax");                                            // free two scratch registers without touching a result register
    emitter.instruction("push rcx");                                            // second scratch register
    abi::emit_symbol_address(emitter, "r10", "_stream_context_options");
    emitter.instruction("mov rax, QWORD PTR [r11]");                            // the record's options
    emitter.instruction("mov rcx, QWORD PTR [r10]");                            // the active options
    emitter.instruction("mov QWORD PTR [r11], rcx");                            // the record keeps what was active
    emitter.instruction("mov QWORD PTR [r10], rax");                            // the record's options become the active ones
    abi::emit_symbol_address(emitter, "r10", "_stream_notification_callback");
    emitter.instruction("mov rax, QWORD PTR [r11 + 8]");                        // the record's notification descriptor
    emitter.instruction("mov rcx, QWORD PTR [r10]");                            // the active notification descriptor
    emitter.instruction("mov QWORD PTR [r11 + 8], rcx");                        // the record keeps what was active
    emitter.instruction("mov QWORD PTR [r10], rax");                            // the record's callback becomes the active one
    emitter.instruction("pop rcx");                                             // restore the second scratch register
    emitter.instruction("pop rax");                                             // restore the first scratch register
    emitter.label("__rt_stream_context_swap_done");
    emitter.instruction("ret");                                                 // every register but r10/r11 is untouched

    emitter.blank();
    emitter.comment("--- runtime: stream_context_free (rax = payload) ---");
    emitter.label_global("__rt_stream_context_free");
    emitter.instruction(&format!("cmp rax, {}", RECORD_PAYLOAD_MIN));           // only a record address owns heap storage
    emitter.instruction("jb __rt_stream_context_free_done");                    // a descriptor-sized payload owns nothing
    emitter.instruction("mov r10, rax");                                        // test the high bits of the payload
    emitter.instruction("shr r10, 48");                                         // default, eval and closed payloads are far above any address
    emitter.instruction("jnz __rt_stream_context_free_done");                   // they own nothing either
    emitter.instruction("push rbp");                                            // preserve the caller frame
    emitter.instruction("mov rbp, rsp");                                        // establish the frame
    emitter.instruction("sub rsp, 16");                                         // the record slot, keeping the stack aligned
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // keep the record across the releases
    abi::emit_symbol_address(emitter, "r10", "_stream_fd_context");
    emitter.instruction("xor ecx, ecx");                                        // descriptor index
    emitter.label("__rt_stream_context_free_unlink");
    emitter.instruction("cmp QWORD PTR [r10 + rcx * 8], rax");                  // was this descriptor opened with the record being freed?
    emitter.instruction("jne __rt_stream_context_free_unlink_next");            // no
    emitter.instruction("mov QWORD PTR [r10 + rcx * 8], 0");                    // the stream falls back to the default context
    emitter.label("__rt_stream_context_free_unlink_next");
    emitter.instruction("inc rcx");                                             // next descriptor
    emitter.instruction("cmp rcx, 256");                                        // scanned every slot?
    emitter.instruction("jb __rt_stream_context_free_unlink");                  // keep scanning
    emitter.instruction("mov rax, QWORD PTR [rax]");                            // the record's options hash
    emitter.instruction("test rax, rax");                                       // a context without options has nothing to release
    emitter.instruction("jz __rt_stream_context_free_callback");                // skip the options release
    abi::emit_call_label(emitter, "__rt_decref_any");
    emitter.label("__rt_stream_context_free_callback");
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the record
    emitter.instruction("mov rax, QWORD PTR [r10 + 8]");                        // the record's notification descriptor
    emitter.instruction("test rax, rax");                                       // no callback was registered
    emitter.instruction("jz __rt_stream_context_free_record");                  // skip the descriptor release
    abi::emit_call_label(emitter, "__rt_decref_any");
    emitter.label("__rt_stream_context_free_record");
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the record for the final free
    abi::emit_call_label(emitter, "__rt_heap_free");
    emitter.instruction("leave");                                               // restore the caller frame
    emitter.label("__rt_stream_context_free_done");
    emitter.instruction("ret");                                                 // the record is gone

    emitter.blank();
    emitter.comment("--- runtime: stream_context_options_set (rax = borrowed options or 0) ---");
    emitter.label_global("__rt_stream_context_options_set");
    emitter.instruction("push rbp");                                            // preserve the caller frame
    emitter.instruction("mov rbp, rsp");                                        // establish the frame
    emitter.instruction("sub rsp, 16");                                         // the input slot, keeping the stack aligned
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // keep the new options across the retain
    emitter.instruction("test rax, rax");                                       // clearing retains nothing
    emitter.instruction("jz __rt_stream_context_options_set_swap");             // skip the retain
    abi::emit_call_label(emitter, "__rt_incref");                               // x86_64 incref takes and returns the pointer in rax
    emitter.label("__rt_stream_context_options_set_swap");
    emitter.instruction("mov rcx, QWORD PTR [rbp - 8]");                        // the options the active slot takes over
    abi::emit_symbol_address(emitter, "r10", "_stream_context_options");
    emitter.instruction("mov rax, QWORD PTR [r10]");                            // the options being replaced
    emitter.instruction("mov QWORD PTR [r10], rcx");                            // publish the replacement before releasing the old owner
    emitter.instruction("test rax, rax");                                       // nothing was installed before
    emitter.instruction("jz __rt_stream_context_options_set_done");             // skip the release
    abi::emit_call_label(emitter, "__rt_decref_any");
    emitter.label("__rt_stream_context_options_set_done");
    emitter.instruction("leave");                                               // restore the caller frame
    emitter.instruction("ret");                                                 // the active options are the new ones

    emitter.blank();
    emitter.comment("--- runtime: stream_context_callback_set (rax = retained descriptor or 0) ---");
    emitter.label_global("__rt_stream_context_callback_set");
    emitter.instruction("push rbp");                                            // preserve the caller frame
    emitter.instruction("mov rbp, rsp");                                        // establish the frame
    abi::emit_symbol_address(emitter, "r10", "_stream_notification_callback");
    emitter.instruction("mov rcx, QWORD PTR [r10]");                            // the descriptor being replaced
    emitter.instruction("mov QWORD PTR [r10], rax");                            // publish the replacement (the caller's retain is adopted)
    emitter.instruction("mov rax, rcx");                                        // release the replaced descriptor
    emitter.instruction("test rax, rax");                                       // nothing was registered before
    emitter.instruction("jz __rt_stream_context_callback_set_done");            // skip the release
    abi::emit_call_label(emitter, "__rt_decref_any");
    emitter.label("__rt_stream_context_callback_set_done");
    emitter.instruction("pop rbp");                                             // restore the caller frame
    emitter.instruction("ret");                                                 // the active callback is the new one

    emitter.blank();
    emitter.comment("--- runtime: stream_context_apply_params (rax = params hash, active context) ---");
    emitter.label_global("__rt_stream_context_apply_params");
    emitter.instruction("test rax, rax");                                       // a missing params value changes nothing
    emitter.instruction("jz __rt_stream_context_apply_params_none");            // nothing to read
    emitter.instruction("push rbp");                                            // preserve the caller frame
    emitter.instruction("mov rbp, rsp");                                        // establish the frame
    emitter.instruction("sub rsp, 16");                                         // the params slot, keeping the stack aligned
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // keep the params across the kind probe
    abi::emit_call_label(emitter, "__rt_heap_kind");
    emitter.instruction("cmp eax, 3");                                          // only an associative array can carry a notification entry
    emitter.instruction("jne __rt_stream_context_apply_params_done");           // a list or a foreign value changes nothing
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the params hash
    abi::emit_symbol_address(emitter, "rsi", "_notification_key_str");
    emitter.instruction("mov edx, 12");                                         // strlen("notification")
    abi::emit_call_label(emitter, "__rt_hash_get");
    emitter.instruction("test rax, rax");                                       // the params carry no notification entry
    emitter.instruction("jz __rt_stream_context_apply_params_done");            // nothing to register
    // The slot keeps the original php value as a Mixed cell: stream_context_get_params() returns
    // it, and the notification shim fires it when it is a callable.
    emitter.instruction("cmp rcx, 7");                                          // an already boxed Mixed entry?
    emitter.instruction("jne __rt_stream_context_apply_params_box");            // box every other value
    emitter.instruction("mov rax, rdi");                                        // the entry's own cell
    abi::emit_call_label(emitter, "__rt_incref");                               // x86_64 incref takes and returns the pointer in rax
    emitter.instruction("jmp __rt_stream_context_apply_params_set");            // publish it
    emitter.label("__rt_stream_context_apply_params_box");
    emitter.instruction("mov rax, rcx");                                        // value tag (rdi = lo, rsi = hi already in place)
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // rax = owned Mixed cell holding the value
    emitter.label("__rt_stream_context_apply_params_set");
    abi::emit_call_label(emitter, "__rt_stream_context_callback_set");
    emitter.label("__rt_stream_context_apply_params_done");
    emitter.instruction("leave");                                               // restore the caller frame
    emitter.label("__rt_stream_context_apply_params_none");
    emitter.instruction("ret");                                                 // the active context has its notification, if any

    emitter.blank();
    emitter.comment("--- runtime: stream_fd_context_get (rax = descriptor -> rax = record or 0) ---");
    emitter.label_global("__rt_stream_fd_context_get");
    emitter.instruction("cmp rax, 256");                                        // the table covers 256 descriptors
    emitter.instruction("jae __rt_stream_fd_context_get_none");                 // anything else has no recorded context
    abi::emit_symbol_address(emitter, "r10", "_stream_fd_context");
    emitter.instruction("mov rax, QWORD PTR [r10 + rax * 8]");                  // the context record, or 0
    emitter.instruction("ret");                                                 // the stream's context
    emitter.label("__rt_stream_fd_context_get_none");
    emitter.instruction("xor eax, eax");                                        // the default context
    emitter.instruction("ret");                                                 // no recorded context

    emitter.blank();
    emitter.comment("--- runtime: stream_fd_context_note (rax = boxed open result, rdi = record or 0) ---");
    emitter.label_global("__rt_stream_fd_context_note");
    emitter.instruction("test rdi, rdi");                                       // no context was handed to the opener
    emitter.instruction("jz __rt_stream_fd_context_note_done");                 // nothing to remember
    emitter.instruction("test rax, rax");                                       // no result cell
    emitter.instruction("jz __rt_stream_fd_context_note_done");                 // nothing to attach to
    emitter.instruction("push rbp");                                            // preserve the caller frame
    emitter.instruction("mov rbp, rsp");                                        // establish the frame
    emitter.instruction("sub rsp, 16");                                         // the record slot, keeping the stack aligned
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // keep the record across the unbox
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    emitter.instruction("cmp rax, 9");                                          // only a resource result names a stream
    emitter.instruction("jne __rt_stream_fd_context_note_out");                 // false and other results remember nothing
    emitter.instruction("cmp rdx, 1");                                          // only a plain stream descriptor (kind 1)
    emitter.instruction("jne __rt_stream_fd_context_note_out");                 // directories, pipes and contexts remember nothing
    emitter.instruction("cmp rdi, 256");                                        // the table covers 256 descriptors
    emitter.instruction("jae __rt_stream_fd_context_note_out");                 // higher ones fall back to the default context
    abi::emit_symbol_address(emitter, "r10", "_stream_fd_context");
    emitter.instruction("mov r9, QWORD PTR [rbp - 8]");                         // the record
    emitter.instruction("mov QWORD PTR [r10 + rdi * 8], r9");                   // remember it for this descriptor
    emitter.label("__rt_stream_fd_context_note_out");
    emitter.instruction("leave");                                               // restore the caller frame
    emitter.label("__rt_stream_fd_context_note_done");
    emitter.instruction("ret");                                                 // done
}
