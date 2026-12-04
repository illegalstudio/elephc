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
//! - A Memoir activation owns the arguments and keeps the selected callback alive during dispatch.

use elephc_memoir::{buffers::notification_owners::NotificationOwners, values::packed_slots};
use crate::codegen_support::callable_descriptor::CALLABLE_DESC_INVOKER_OFFSET;
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Emits `__rt_http_fire_notification(code, severity, msg_ptr, msg_len,
/// bytes_now, bytes_max)`.
///
/// Inputs (AArch64): x0 = code, x1 = severity, x2 = message pointer (0 = null
/// message), x3 = message length, x4 = bytes_transferred, x5 = bytes_max.
/// (x86_64): rdi, rsi, rdx, rcx, r8, r9 in the same order. No result (the
/// PHP callback returns void); all integer/pointer args are caller-saved.
pub fn emit_fire_notification(emitter: &mut Emitter) {
    let owners = NotificationOwners::new(emitter.target.arch);
    if emitter.target.arch == Arch::X86_64 {
        emit_fire_notification_linux_x86_64(emitter, &owners);
    } else {
        emit_fire_notification_aarch64(emitter, &owners);
    }
    owners.emit_callbacks(emitter);
}

/// Emits the AArch64 notification shim.
fn emit_fire_notification_aarch64(emitter: &mut Emitter, owners: &NotificationOwners) {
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
    abi::emit_frame_prologue(emitter, NotificationOwners::FRAME_BYTES);

    emitter.instruction("str x0, [sp, #0]");                                    // save code
    emitter.instruction("str x1, [sp, #8]");                                    // save severity
    emitter.instruction("str x2, [sp, #16]");                                   // save message pointer
    emitter.instruction("str x3, [sp, #24]");                                   // save message length
    emitter.instruction("str x4, [sp, #32]");                                   // save bytes_transferred
    emitter.instruction("str x5, [sp, #40]");                                   // save bytes_max

    owners.emit_publish(emitter, "__rt_hfn_done");

    // -- allocate a 6-slot argument array and stamp value_type = Mixed once --
    emitter.instruction("mov x0, #6");                                          // capacity: six PHP arguments (no growth needed)
    elephc_memoir::values::array_header::emit_allocate_mixed_slots(emitter);
    owners.emit_adopt_array(emitter);

    // -- arg 0: code (int) --
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::INT);                                          // runtime tag 0 = int
    emitter.instruction("ldr x1, [sp, #0]");                                    // value_lo = code
    emitter.instruction("mov x2, #0");                                          // value_hi = 0 for an integer scalar
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // x0 = boxed Mixed(int) code
    owners.emit_load_array(emitter, "x9");
    packed_slots::emit_publish_word_at(emitter, "x9", "x0", "x10", 0);

    // -- arg 1: severity (int) --
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::INT);                                          // runtime tag 0 = int
    emitter.instruction("ldr x1, [sp, #8]");                                    // value_lo = severity
    emitter.instruction("mov x2, #0");                                          // value_hi = 0
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // x0 = boxed Mixed(int) severity
    owners.emit_load_array(emitter, "x9");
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
    owners.emit_load_array(emitter, "x9");
    packed_slots::emit_publish_word_at(emitter, "x9", "x0", "x10", 2);

    // -- arg 3: message_code (always 0 in v1) --
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::INT);                                          // runtime tag 0 = int
    emitter.instruction("mov x1, #0");                                          // value_lo = 0 (HTTP surfaces no message code)
    emitter.instruction("mov x2, #0");                                          // value_hi = 0
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // x0 = boxed Mixed(int) message_code
    owners.emit_load_array(emitter, "x9");
    packed_slots::emit_publish_word_at(emitter, "x9", "x0", "x10", 3);

    // -- arg 4: bytes_transferred (int) --
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::INT);                                          // runtime tag 0 = int
    emitter.instruction("ldr x1, [sp, #32]");                                   // value_lo = bytes_transferred
    emitter.instruction("mov x2, #0");                                          // value_hi = 0
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // x0 = boxed Mixed(int) bytes_transferred
    owners.emit_load_array(emitter, "x9");
    packed_slots::emit_publish_word_at(emitter, "x9", "x0", "x10", 4);

    // -- arg 5: bytes_max (int) --
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::INT);                                          // runtime tag 0 = int
    emitter.instruction("ldr x1, [sp, #40]");                                   // value_lo = bytes_max
    emitter.instruction("mov x2, #0");                                          // value_hi = 0
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // x0 = boxed Mixed(int) bytes_max
    owners.emit_load_array(emitter, "x9");
    packed_slots::emit_publish_word_at(emitter, "x9", "x0", "x10", 5);

    // -- box the indexed argument array as a Mixed(indexed-array) cell --
    // The descriptor invoker expects arg1 to be a boxed Mixed cell (tag 4, array
    // pointer at offset 8), not a raw array — it un-boxes, clones, and normalizes
    // the elements (exactly the call_user_func_array invoker contract).
    owners.emit_load_array(emitter, "x1");
    emitter.instruction("mov x2, #0");                                          // payload hi unused for an array
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::INDEXED_ARRAY);                                          // runtime tag 4 = indexed array (this increfs the array)
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // x0 = boxed Mixed cell wrapping the args array

    // -- invoke the callback through its descriptor's invoker (offset 56) --
    owners.emit_prepare_call(emitter);
    emitter.instruction(&format!("ldr x9, [x0, #{}]", CALLABLE_DESC_INVOKER_OFFSET)); // load the per-callable invoker function pointer
    emitter.instruction("cbz x9, __rt_hfn_free");                               // no invoker (shouldn't happen) → just release the args
    abi::emit_load_int_immediate(emitter, "x2", -4);                            // pass the encoded weak-global invocation profile
    emitter.instruction("blr x9");                                              // invoke notification($code, …) → boxed Mixed result in x0
    emitter.instruction("bl __rt_decref_mixed");                                // release the ignored boxed void/return value (pointer in x0)

    emitter.label("__rt_hfn_free");
    owners.emit_finish(emitter);
    emitter.label("__rt_hfn_done");
    abi::emit_frame_restore(emitter, NotificationOwners::FRAME_BYTES);
    emitter.instruction("ret");                                                 // return to the http_open milestone site
}

/// x86_64 implementation of `__rt_http_fire_notification`.
fn emit_fire_notification_linux_x86_64(emitter: &mut Emitter, owners: &NotificationOwners) {
    emitter.blank();
    emitter.comment("--- runtime: http_fire_notification ---");
    emitter.label_global("__rt_http_fire_notification");

    // Frame: [rbp-8] code, [rbp-16] severity, [rbp-24] msg_ptr, [rbp-32] msg_len,
    //   [rbp-40] bytes_now, [rbp-48] bytes_max, [rbp-56] args array, [rbp-64] desc,
    //   [rbp-72] boxed Mixed args cell.
    //   The owner record occupies the first 48 bytes from rsp.
    abi::emit_frame_prologue(emitter, NotificationOwners::FRAME_BYTES);

    // -- save the six incoming arguments before clobbering any register --
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save code
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save severity
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save message pointer
    emitter.instruction("mov QWORD PTR [rbp - 32], rcx");                       // save message length
    emitter.instruction("mov QWORD PTR [rbp - 40], r8");                        // save bytes_transferred
    emitter.instruction("mov QWORD PTR [rbp - 48], r9");                        // save bytes_max (the 6th incoming argument)

    owners.emit_publish(emitter, "__rt_hfn_done_x86");

    // -- allocate a 6-slot argument array and stamp value_type = Mixed once --
    emitter.instruction("mov rdi, 6");                                          // capacity: six PHP arguments (no growth needed)
    elephc_memoir::values::array_header::emit_allocate_mixed_slots(emitter);
    owners.emit_adopt_array(emitter);

    // -- arg 0: code (int) --
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // value_lo = code
    emitter.instruction("xor esi, esi");                                        // value_hi = 0 for an integer scalar
    elephc_memoir::emit_load_value_tag(emitter, "eax", elephc_memoir::ValueTag::INT);
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // rax = boxed Mixed(int) code
    owners.emit_load_array(emitter, "r10");
    packed_slots::emit_publish_word_at(emitter, "r10", "rax", "r11", 0);

    // -- arg 1: severity (int) --
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // value_lo = severity
    emitter.instruction("xor esi, esi");                                        // value_hi = 0
    elephc_memoir::emit_load_value_tag(emitter, "eax", elephc_memoir::ValueTag::INT);
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // rax = boxed Mixed(int) severity
    owners.emit_load_array(emitter, "r10");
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
    owners.emit_load_array(emitter, "r10");
    packed_slots::emit_publish_word_at(emitter, "r10", "rax", "r11", 2);

    // -- arg 3: message_code (always 0 in v1) --
    emitter.instruction("xor edi, edi");                                        // value_lo = 0 (HTTP surfaces no message code)
    emitter.instruction("xor esi, esi");                                        // value_hi = 0
    elephc_memoir::emit_load_value_tag(emitter, "eax", elephc_memoir::ValueTag::INT);
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // rax = boxed Mixed(int) message_code
    owners.emit_load_array(emitter, "r10");
    packed_slots::emit_publish_word_at(emitter, "r10", "rax", "r11", 3);

    // -- arg 4: bytes_transferred (int) --
    emitter.instruction("mov rdi, QWORD PTR [rbp - 40]");                       // value_lo = bytes_transferred
    emitter.instruction("xor esi, esi");                                        // value_hi = 0
    elephc_memoir::emit_load_value_tag(emitter, "eax", elephc_memoir::ValueTag::INT);
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // rax = boxed Mixed(int) bytes_transferred
    owners.emit_load_array(emitter, "r10");
    packed_slots::emit_publish_word_at(emitter, "r10", "rax", "r11", 4);

    // -- arg 5: bytes_max (int) --
    emitter.instruction("mov rdi, QWORD PTR [rbp - 48]");                       // value_lo = bytes_max
    emitter.instruction("xor esi, esi");                                        // value_hi = 0
    elephc_memoir::emit_load_value_tag(emitter, "eax", elephc_memoir::ValueTag::INT);
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // rax = boxed Mixed(int) bytes_max
    owners.emit_load_array(emitter, "r10");
    packed_slots::emit_publish_word_at(emitter, "r10", "rax", "r11", 5);

    // -- box the indexed argument array as a Mixed(indexed-array) cell --
    // The descriptor invoker expects arg1 to be a boxed Mixed cell (tag 4, array
    // pointer at offset 8), not a raw array — it un-boxes, clones, and normalizes
    // the elements (exactly the call_user_func_array invoker contract).
    owners.emit_load_array(emitter, "rdi");
    emitter.instruction("xor esi, esi");                                        // payload hi unused for an array
    elephc_memoir::emit_load_value_tag(emitter, "eax", elephc_memoir::ValueTag::INDEXED_ARRAY);                                          // runtime tag 4 = indexed array (this increfs the array)
    abi::emit_call_label(emitter, "__rt_mixed_from_value");                     // rax = boxed Mixed cell wrapping the args array

    // -- invoke the callback through its descriptor's invoker (offset 56) --
    owners.emit_prepare_call(emitter);
    emitter.instruction(&format!("mov r10, QWORD PTR [rdi + {}]", CALLABLE_DESC_INVOKER_OFFSET)); // load the per-callable invoker function pointer
    emitter.instruction("test r10, r10");                                       // no invoker (shouldn't happen)?
    emitter.instruction("jz __rt_hfn_free_x86");                                // just release the args when absent
    abi::emit_load_int_immediate(emitter, "rdx", -4);                           // pass the encoded weak-global invocation profile
    emitter.instruction("call r10");                                            // invoke notification($code, …) → boxed Mixed result in rax
    abi::emit_call_label(emitter, "__rt_decref_mixed");                        // release the ignored boxed return value (pointer already in rax)

    emitter.label("__rt_hfn_free_x86");
    owners.emit_finish(emitter);
    emitter.label("__rt_hfn_done_x86");
    abi::emit_frame_restore(emitter, NotificationOwners::FRAME_BYTES);
    emitter.instruction("ret");                                                 // return to the http_open milestone site
}
