//! Purpose:
//! Emits `__rt_http_fire_notification`, the runtime shim that invokes a stream
//! context's registered `notification` callback at an HTTP transfer milestone
//! (`STREAM_NOTIFY_*`). The callback descriptor is captured at codegen time into
//! the `_stream_notification_callback` global by `stream_context_create` /
//! `stream_context_set_params`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::io`.
//! - `__rt_http_open` (src/codegen/runtime/io/http.rs) at the CONNECT,
//!   COMPLETED, and FAILURE milestones.
//!
//! Key details:
//! - PHP's callback signature is
//!   `(int $code, int $severity, ?string $message, int $message_code,
//!     int $bytes_transferred, int $bytes_max): void`. This shim builds a
//!   6-element indexed array of boxed-Mixed arguments and invokes the callback
//!   through its descriptor's own invoker (offset 56), which self-applies the
//!   declared signature — the same mechanism `call_user_func_array` uses.
//! - The argument array is filled with direct slot stores (`[array + 24 + i*8]`
//!   for each boxed element, `[array + 0]` for the running length) after a single
//!   `value_type = 7` (Mixed) stamp. It deliberately does NOT use
//!   `__rt_array_push_int`, which re-stamps the element type to scalar on the
//!   first write — exactly the invoker-array contract in `call_user_func_array`.
//! - When `_stream_notification_callback` is null (no callback registered) the
//!   shim is a no-op. `$message_code` is always 0 in v1 (HTTP does not surface a
//!   protocol message code); a null `$message` is passed when `msg_ptr` is 0.
//! - An owner activation keeps argument storage visible to GC and retires the
//!   boxed and raw arrays on return or exception unwinding.

use elephc_memoir::{frame_owners, gc_frame_slots, owner_records, values::packed_slots};
use crate::codegen_support::callable_descriptor::CALLABLE_DESC_INVOKER_OFFSET;
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

const NOTIFICATION_OWNERS: owner_records::Context<'static> = owner_records::Context {
    head: elephc_memoir::exception_state::CALL_FRAME_CHAIN.symbol(),
    cleanup: "__rt_http_notification_cleanup",
    visitor: "__rt_gc_http_notification_owners",
};

/// Emits `__rt_http_fire_notification(code, severity, msg_ptr, msg_len,
/// bytes_now, bytes_max)`.
///
/// Inputs (AArch64): x0 = code, x1 = severity, x2 = message pointer (0 = null
/// message), x3 = message length, x4 = bytes_transferred, x5 = bytes_max.
/// (x86_64): rdi, rsi, rdx, rcx, r8, r9 in the same order. No result (the
/// PHP callback returns void); all integer/pointer args are caller-saved.
pub fn emit_fire_notification(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_fire_notification_linux_x86_64(emitter);
    } else {
        emit_fire_notification_aarch64(emitter);
    }
    let [array, boxed] = notification_owner_offsets(emitter.target.arch);
    frame_owners::emit_addressed_cleanup(emitter, NOTIFICATION_OWNERS.cleanup, &[
        (boxed, "__rt_decref_mixed"),
        (array, "__rt_decref_any"),
    ]);
    gc_frame_slots::emit_native_frame_owners(emitter, NOTIFICATION_OWNERS.visitor, &[array, boxed]);
}

/// Emits the AArch64 notification shim.
fn emit_fire_notification_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: http_fire_notification ---");
    emitter.label_global("__rt_http_fire_notification");

    // Stack frame (144 bytes):
    //   [sp, #0]  = code           [sp, #8]  = severity
    //   [sp, #16] = msg_ptr        [sp, #24] = msg_len
    //   [sp, #32] = bytes_now      [sp, #40] = bytes_max
    //   [sp, #48] = args array ptr [sp, #56] = descriptor ptr
    //   [sp, #64] = boxed args    [sp, #80] = owner activation
    //   [sp, #128] = saved x29    [sp, #136] = saved x30
    emitter.instruction("sub sp, sp, #144");                                    // allocate the notification-shim frame
    emitter.instruction("stp x29, x30, [sp, #128]");                            // save frame pointer and return address
    emitter.instruction("add x29, sp, #128");                                   // establish the helper frame pointer

    // -- no-op fast path when no callback is registered --
    abi::emit_symbol_address(emitter, "x9", "_stream_notification_callback");
    emitter.instruction("ldr x9, [x9]");                                        // load the captured callback descriptor pointer
    emitter.instruction("cbz x9, __rt_hfn_done");                               // no callback registered → nothing to fire
    emitter.instruction("str x9, [sp, #56]");                                   // save the descriptor across the arg-building calls

    emitter.instruction("str x0, [sp, #0]");                                    // save code
    emitter.instruction("str x1, [sp, #8]");                                    // save severity
    emitter.instruction("str x2, [sp, #16]");                                   // save message pointer
    emitter.instruction("str x3, [sp, #24]");                                   // save message length
    emitter.instruction("str x4, [sp, #32]");                                   // save bytes_transferred
    emitter.instruction("str x5, [sp, #40]");                                   // save bytes_max

    emit_publish_notification_owners(emitter);

    // -- allocate a 6-slot argument array and stamp value_type = Mixed once --
    emitter.instruction("mov x0, #6");                                          // capacity: six PHP arguments (no growth needed)
    elephc_memoir::values::array_header::emit_allocate_mixed_slots(emitter);
    emitter.instruction("str x0, [sp, #48]");                                   // save the args array pointer (fixed for all slots)

    // -- arg 0: code (int) --
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::INT);                                          // runtime tag 0 = int
    emitter.instruction("ldr x1, [sp, #0]");                                    // value_lo = code
    emitter.instruction("mov x2, #0");                                          // value_hi = 0 for an integer scalar
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // x0 = boxed Mixed(int) code
    emitter.instruction("ldr x9, [sp, #48]");                                   // reload the args array pointer
    packed_slots::emit_publish_word_at(emitter, "x9", "x0", "x10", 0);

    // -- arg 1: severity (int) --
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::INT);                                          // runtime tag 0 = int
    emitter.instruction("ldr x1, [sp, #8]");                                    // value_lo = severity
    emitter.instruction("mov x2, #0");                                          // value_hi = 0
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // x0 = boxed Mixed(int) severity
    emitter.instruction("ldr x9, [sp, #48]");                                   // reload the args array pointer
    packed_slots::emit_publish_word_at(emitter, "x9", "x0", "x10", 1);

    // -- arg 2: message (string when msg_ptr != 0, else null) --
    emitter.instruction("ldr x9, [sp, #16]");                                   // reload the message pointer
    emitter.instruction("cbz x9, __rt_hfn_msg_null");                           // a null pointer means a PHP null message
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::STRING);                                          // runtime tag 1 = string
    emitter.instruction("ldr x1, [sp, #16]");                                   // value_lo = message pointer
    emitter.instruction("ldr x2, [sp, #24]");                                   // value_hi = message length
    emitter.instruction("b __rt_hfn_msg_box");                                  // box the string message
    emitter.label("__rt_hfn_msg_null");
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::NULL);                                          // runtime tag 8 = null
    emitter.instruction("mov x1, #0");                                          // null payload low word
    emitter.instruction("mov x2, #0");                                          // null payload high word
    emitter.label("__rt_hfn_msg_box");
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // x0 = boxed Mixed(string|null) message
    emitter.instruction("ldr x9, [sp, #48]");                                   // reload the args array pointer
    packed_slots::emit_publish_word_at(emitter, "x9", "x0", "x10", 2);

    // -- arg 3: message_code (always 0 in v1) --
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::INT);                                          // runtime tag 0 = int
    emitter.instruction("mov x1, #0");                                          // value_lo = 0 (HTTP surfaces no message code)
    emitter.instruction("mov x2, #0");                                          // value_hi = 0
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // x0 = boxed Mixed(int) message_code
    emitter.instruction("ldr x9, [sp, #48]");                                   // reload the args array pointer
    packed_slots::emit_publish_word_at(emitter, "x9", "x0", "x10", 3);

    // -- arg 4: bytes_transferred (int) --
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::INT);                                          // runtime tag 0 = int
    emitter.instruction("ldr x1, [sp, #32]");                                   // value_lo = bytes_transferred
    emitter.instruction("mov x2, #0");                                          // value_hi = 0
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // x0 = boxed Mixed(int) bytes_transferred
    emitter.instruction("ldr x9, [sp, #48]");                                   // reload the args array pointer
    packed_slots::emit_publish_word_at(emitter, "x9", "x0", "x10", 4);

    // -- arg 5: bytes_max (int) --
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::INT);                                          // runtime tag 0 = int
    emitter.instruction("ldr x1, [sp, #40]");                                   // value_lo = bytes_max
    emitter.instruction("mov x2, #0");                                          // value_hi = 0
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // x0 = boxed Mixed(int) bytes_max
    emitter.instruction("ldr x9, [sp, #48]");                                   // reload the args array pointer
    packed_slots::emit_publish_word_at(emitter, "x9", "x0", "x10", 5);

    // -- box the indexed argument array as a Mixed(indexed-array) cell --
    // The descriptor invoker expects arg1 to be a boxed Mixed cell (tag 4, array
    // pointer at offset 8), not a raw array — it un-boxes, clones, and normalizes
    // the elements (exactly the call_user_func_array invoker contract).
    emitter.instruction("ldr x1, [sp, #48]");                                   // raw args array pointer → payload lo
    emitter.instruction("mov x2, #0");                                          // payload hi unused for an array
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::INDEXED_ARRAY);                                          // runtime tag 4 = indexed array (this increfs the array)
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // x0 = boxed Mixed cell wrapping the args array
    emitter.instruction("str x0, [sp, #64]");                                   // save the boxed Mixed argument cell

    // -- invoke the callback through its descriptor's invoker (offset 56) --
    emitter.instruction("ldr x0, [sp, #56]");                                   // arg0 = callback descriptor pointer
    emitter.instruction("ldr x1, [sp, #64]");                                   // arg1 = the boxed Mixed argument cell
    emitter.instruction(&format!("ldr x9, [x0, #{}]", CALLABLE_DESC_INVOKER_OFFSET)); // load the per-callable invoker function pointer
    emitter.instruction("cbz x9, __rt_hfn_free");                               // no invoker (shouldn't happen) → just release the args
    abi::emit_load_int_immediate(emitter, "x2", -4);                            // pass the encoded weak-global invocation profile
    emitter.instruction("blr x9");                                              // invoke notification($code, …) → boxed Mixed result in x0
    emitter.instruction("bl __rt_decref_mixed");                                // release the ignored boxed void/return value (pointer in x0)

    emitter.label("__rt_hfn_free");
    emit_finish_notification_owners(emitter);
    emitter.label("__rt_hfn_done");
    abi::emit_frame_restore(emitter, 144);
    emitter.instruction("ret");                                                 // return to the http_open milestone site
}

/// x86_64 implementation of `__rt_http_fire_notification`.
fn emit_fire_notification_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: http_fire_notification ---");
    emitter.label_global("__rt_http_fire_notification");

    // Frame: [rbp-8] code, [rbp-16] severity, [rbp-24] msg_ptr, [rbp-32] msg_len,
    //   [rbp-40] bytes_now, [rbp-48] bytes_max, [rbp-56] args array, [rbp-64] desc,
    //   [rbp-72] boxed Mixed args cell.
    //   The owner record occupies the first 48 bytes from rsp.
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 128");                                        // spill slots for the six args, the array, the descriptor, and the cell

    // -- save the six incoming arguments before clobbering any register --
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save code
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save severity
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save message pointer
    emitter.instruction("mov QWORD PTR [rbp - 32], rcx");                       // save message length
    emitter.instruction("mov QWORD PTR [rbp - 40], r8");                        // save bytes_transferred
    emitter.instruction("mov QWORD PTR [rbp - 48], r9");                        // save bytes_max (the 6th incoming argument)

    // -- no-op fast path when no callback is registered --
    abi::emit_symbol_address(emitter, "r10", "_stream_notification_callback");  // address of the captured-callback global
    emitter.instruction("mov r10, QWORD PTR [r10]");                            // load the callback descriptor pointer
    emitter.instruction("test r10, r10");                                       // is a callback registered?
    emitter.instruction("jz __rt_hfn_done_x86");                                // no callback → nothing to fire
    emitter.instruction("mov QWORD PTR [rbp - 64], r10");                       // save the descriptor across the arg-building calls

    emit_publish_notification_owners(emitter);

    // -- allocate a 6-slot argument array and stamp value_type = Mixed once --
    emitter.instruction("mov rdi, 6");                                          // capacity: six PHP arguments (no growth needed)
    elephc_memoir::values::array_header::emit_allocate_mixed_slots(emitter);
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // save the args array pointer (fixed for all slots)

    // -- arg 0: code (int) --
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // value_lo = code
    emitter.instruction("xor esi, esi");                                        // value_hi = 0 for an integer scalar
    elephc_memoir::emit_load_value_tag(emitter, "eax", elephc_memoir::ValueTag::INT);
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // rax = boxed Mixed(int) code
    emitter.instruction("mov r10, QWORD PTR [rbp - 56]");                       // reload the args array pointer
    packed_slots::emit_publish_word_at(emitter, "r10", "rax", "r11", 0);

    // -- arg 1: severity (int) --
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // value_lo = severity
    emitter.instruction("xor esi, esi");                                        // value_hi = 0
    elephc_memoir::emit_load_value_tag(emitter, "eax", elephc_memoir::ValueTag::INT);
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // rax = boxed Mixed(int) severity
    emitter.instruction("mov r10, QWORD PTR [rbp - 56]");                       // reload the args array pointer
    packed_slots::emit_publish_word_at(emitter, "r10", "rax", "r11", 1);

    // -- arg 2: message (string when msg_ptr != 0, else null) --
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload the message pointer
    emitter.instruction("test r10, r10");                                       // a null pointer means a PHP null message
    emitter.instruction("jz __rt_hfn_msg_null_x86");                            // box null when there is no message
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // value_lo = message pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 32]");                       // value_hi = message length
    elephc_memoir::emit_load_value_tag(emitter, "eax", elephc_memoir::ValueTag::STRING);                                          // runtime tag 1 = string
    emitter.instruction("jmp __rt_hfn_msg_box_x86");                            // box the string message
    emitter.label("__rt_hfn_msg_null_x86");
    emitter.instruction("xor edi, edi");                                        // null payload low word
    emitter.instruction("xor esi, esi");                                        // null payload high word
    elephc_memoir::emit_load_value_tag(emitter, "eax", elephc_memoir::ValueTag::NULL);                                          // runtime tag 8 = null
    emitter.label("__rt_hfn_msg_box_x86");
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // rax = boxed Mixed(string|null) message
    emitter.instruction("mov r10, QWORD PTR [rbp - 56]");                       // reload the args array pointer
    packed_slots::emit_publish_word_at(emitter, "r10", "rax", "r11", 2);

    // -- arg 3: message_code (always 0 in v1) --
    emitter.instruction("xor edi, edi");                                        // value_lo = 0 (HTTP surfaces no message code)
    emitter.instruction("xor esi, esi");                                        // value_hi = 0
    elephc_memoir::emit_load_value_tag(emitter, "eax", elephc_memoir::ValueTag::INT);
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // rax = boxed Mixed(int) message_code
    emitter.instruction("mov r10, QWORD PTR [rbp - 56]");                       // reload the args array pointer
    packed_slots::emit_publish_word_at(emitter, "r10", "rax", "r11", 3);

    // -- arg 4: bytes_transferred (int) --
    emitter.instruction("mov rdi, QWORD PTR [rbp - 40]");                       // value_lo = bytes_transferred
    emitter.instruction("xor esi, esi");                                        // value_hi = 0
    elephc_memoir::emit_load_value_tag(emitter, "eax", elephc_memoir::ValueTag::INT);
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // rax = boxed Mixed(int) bytes_transferred
    emitter.instruction("mov r10, QWORD PTR [rbp - 56]");                       // reload the args array pointer
    packed_slots::emit_publish_word_at(emitter, "r10", "rax", "r11", 4);

    // -- arg 5: bytes_max (int) --
    emitter.instruction("mov rdi, QWORD PTR [rbp - 48]");                       // value_lo = bytes_max
    emitter.instruction("xor esi, esi");                                        // value_hi = 0
    elephc_memoir::emit_load_value_tag(emitter, "eax", elephc_memoir::ValueTag::INT);
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // rax = boxed Mixed(int) bytes_max
    emitter.instruction("mov r10, QWORD PTR [rbp - 56]");                       // reload the args array pointer
    packed_slots::emit_publish_word_at(emitter, "r10", "rax", "r11", 5);

    // -- box the indexed argument array as a Mixed(indexed-array) cell --
    // The descriptor invoker expects arg1 to be a boxed Mixed cell (tag 4, array
    // pointer at offset 8), not a raw array — it un-boxes, clones, and normalizes
    // the elements (exactly the call_user_func_array invoker contract).
    emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");                       // raw args array pointer → payload lo
    emitter.instruction("xor esi, esi");                                        // payload hi unused for an array
    elephc_memoir::emit_load_value_tag(emitter, "eax", elephc_memoir::ValueTag::INDEXED_ARRAY);                                          // runtime tag 4 = indexed array (this increfs the array)
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // rax = boxed Mixed cell wrapping the args array
    emitter.instruction("mov QWORD PTR [rbp - 72], rax");                       // save the boxed Mixed argument cell

    // -- invoke the callback through its descriptor's invoker (offset 56) --
    emitter.instruction("mov rdi, QWORD PTR [rbp - 64]");                       // arg0 = callback descriptor pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 72]");                       // arg1 = the boxed Mixed argument cell
    emitter.instruction(&format!("mov r10, QWORD PTR [rdi + {}]", CALLABLE_DESC_INVOKER_OFFSET)); // load the per-callable invoker function pointer
    emitter.instruction("test r10, r10");                                       // no invoker (shouldn't happen)?
    emitter.instruction("jz __rt_hfn_free_x86");                                // just release the args when absent
    abi::emit_load_int_immediate(emitter, "rdx", -4);                           // pass the encoded weak-global invocation profile
    emitter.instruction("call r10");                                            // invoke notification($code, …) → boxed Mixed result in rax
    abi::emit_call_label(emitter, "__rt_decref_mixed");                        // release the ignored boxed return value (pointer already in rax)

    emitter.label("__rt_hfn_free_x86");
    emit_finish_notification_owners(emitter);
    emitter.label("__rt_hfn_done_x86");
    abi::emit_frame_restore(emitter, 144);
    emitter.instruction("ret");                                                 // return to the http_open milestone site
}

/// Locates the raw and boxed argument owners relative to the fixed stack base.
fn notification_owner_offsets(arch: Arch) -> [usize; 2] {
    match arch {
        Arch::AArch64 => [48, 64],
        Arch::X86_64 => [72, 56],
    }
}

/// Locates the complete owner activation without overlapping the argument slots.
fn notification_record_offset(arch: Arch) -> usize {
    match arch {
        Arch::AArch64 => 80,
        Arch::X86_64 => 0,
    }
}

/// Publishes a record with empty slots before argument construction can fail.
fn emit_publish_notification_owners(emitter: &mut Emitter) {
    let data = abi::int_result_reg(emitter);
    abi::emit_load_int_immediate(emitter, data, 0);
    for offset in notification_owner_offsets(emitter.target.arch) {
        abi::emit_store_to_sp(emitter, data, offset);
    }
    abi::emit_temporary_stack_address(emitter, data, 0);
    let offset = notification_record_offset(emitter.target.arch);
    owner_records::publish_stack(emitter, data, offset, NOTIFICATION_OWNERS);
}

/// Removes the live activation and retires argument owners after ordinary return.
fn emit_finish_notification_owners(emitter: &mut Emitter) {
    let record = abi::secondary_scratch_reg(emitter);
    let offset = notification_record_offset(emitter.target.arch);
    abi::emit_temporary_stack_address(emitter, record, offset);
    owner_records::unlink_record(emitter, NOTIFICATION_OWNERS.head);
    let a0 = abi::int_arg_reg_name(emitter.target, 0);
    abi::emit_temporary_stack_address(emitter, a0, 0);
    abi::emit_call_label(emitter, NOTIFICATION_OWNERS.cleanup);
}
