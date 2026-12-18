//! Purpose:
//! Owns temporary stream-context options and notification callbacks in application requests.
//!
//! Called from:
//! - Application request boundaries and stream-context lowering in application builds.
//!
//! Key details:
//! - A replacement is published before releasing the preceding owner, including on re-entry.
//! - Options retain a borrowed input; callback publication adopts an already retained descriptor.
//! - The caller selects application or legacy lifetime policy.

use crate::{abi, cleanup::Scope as CleanupScope, Arch, Emitter, ValueTag};

const OPTIONS: &str = "_stream_context_options";
const NOTIFICATION: &str = "_stream_notification_callback";
/// Native entry that borrows and publishes new ambient options.
pub const STORE_OPTIONS: &str = "__rt_stream_context_options_store";
/// Native entry that adopts the loaded notification descriptor.
pub const STORE_NOTIFICATION: &str = "__rt_stream_context_notification_store";

/// Declares the ambient stream-context owner slots.
pub fn append_ambient_storage(out: &mut String, target: &impl crate::data::DataTarget) {
    out.push_str(&target.common(OPTIONS, 8));
    out.push_str(&target.common(NOTIFICATION, 8));
}

/// Materializes the address of the ambient stream-context options owner slot.
pub fn emit_options_address(emitter: &mut impl Emitter, destination: &str) {
    emitter.emit_symbol_address(destination, OPTIONS);
}

/// Loads the ambient stream-context options owner.
pub fn emit_load_options(emitter: &mut impl Emitter, destination: &str) {
    emitter.emit_load_symbol_to_reg(destination, OPTIONS, 0);
}

/// Publishes the ambient stream-context options owner.
pub fn emit_store_options(emitter: &mut impl Emitter, source: &str) {
    emitter.emit_store_reg_to_symbol(source, OPTIONS, 0);
}

/// Borrows the current notification descriptor from the ambient owner slot.
pub fn emit_load_notification(emitter: &mut impl Emitter, destination: &str) {
    emitter.emit_load_symbol_to_reg(destination, NOTIFICATION, 0);
}

/// Clears both ambient stream-context owner slots without invoking releases.
pub fn emit_clear_ambient_slots(emitter: &mut impl Emitter) {
    emitter.emit_store_zero_to_symbol(OPTIONS, 0);
    emitter.emit_store_zero_to_symbol(NOTIFICATION, 0);
}

/// Emits the ownership-aware ambient stores used by both application and standalone code.
pub fn emit_stores(emitter: &mut impl Emitter) {
    // Empty options can retain indexed-array storage, so release by runtime kind.
    store(emitter, STORE_OPTIONS, OPTIONS, "__rt_decref_any", true);
    store(emitter, STORE_NOTIFICATION, NOTIFICATION, "__rt_callable_descriptor_release", false);
}

/// Emits the resumable reset used at application request boundaries.
pub fn emit_reset(emitter: &mut impl Emitter) {
    let scope = CleanupScope { arm: 0, x86: 40 };
    let result = abi::int_result_reg(emitter);
    emitter.label_global("__rt_web_ambient_reset");
    abi::emit_frame_prologue(emitter, 64);
    scope.begin(emitter);
    emitter.label("__rt_web_ambient_reset_again");
    for (symbol, helper) in [
        (OPTIONS, "__rt_decref_any"),
        (NOTIFICATION, "__rt_callable_descriptor_release"),
    ] {
        abi::emit_load_symbol_to_reg(emitter, result, symbol, 0);
        abi::emit_store_zero_to_symbol(emitter, symbol, 0);
        scope.call(emitter, helper, false);
    }
    for symbol in [OPTIONS, NOTIFICATION] {
        abi::emit_load_symbol_to_reg(emitter, result, symbol, 0);
        abi::emit_branch_if_int_result_nonzero(emitter, "__rt_web_ambient_reset_again");
    }
    finish(emitter, scope, "__rt_web_ambient_reset_done");
}

/// Publishes one retained input before retiring the detached preceding value.
fn store(emitter: &mut impl Emitter, entry: &str, symbol: &str, release: &str, retain: bool) {
    let result = abi::int_result_reg(emitter);
    let scope = CleanupScope { arm: 0, x86: 40 };
    emitter.label_global(entry);
    // -- retain inputs before a previous owner's destructor can re-enter this store --
    abi::emit_frame_prologue(emitter, 64);
    abi::store_at_offset(emitter, result, 16);
    if retain { abi::emit_call_label(emitter, "__rt_incref"); }
    abi::emit_load_symbol_to_reg(emitter, result, symbol, 0);
    abi::store_at_offset(emitter, result, 8);
    abi::load_at_offset(emitter, result, 16);
    abi::emit_store_reg_to_symbol(emitter, result, symbol, 0);
    scope.begin(emitter);
    abi::load_at_offset(emitter, result, 8);
    scope.call(emitter, release, false);
    finish(emitter, scope, &format!("{entry}_done"));
}

/// Propagates a cleanup exception only after restoring the native frame and collector state.
fn finish(emitter: &mut impl Emitter, scope: CleanupScope, done: &str) {
    scope.finish(emitter);
    abi::emit_branch_if_int_result_zero(emitter, done);
    abi::emit_frame_restore(emitter, 64);
    abi::emit_jump(emitter, "__rt_throw_current");
    emitter.label(done);
    abi::emit_frame_restore(emitter, 64);
    abi::emit_return(emitter);
}

/// `__rt_stream_context_set_option_4`:
/// Input:  AArch64 x0=wrapper_ptr x1=wrapper_len x2=opt_ptr x3=opt_len
///                 x4=val_ptr x5=val_len.
///         x86_64  rdi=wrapper_ptr rsi=wrapper_len rdx=opt_ptr rcx=opt_len
///                 r8=val_ptr r9=val_len.
/// Output: 1 always (the helper never fails — all allocation failures
///         abort through `__rt_heap_alloc`'s exhaustion path).
pub fn emit_nested_option_store(emitter: &mut impl Emitter, option_tag: ValueTag) {
    if emitter.arch() == Arch::X86_64 {
        emit_nested_option_store_x86_64(emitter, option_tag);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: stream_context_set_option_4 ---");
    emitter.label_global("__rt_stream_context_set_option_4");

    // Frame (96 bytes):
    //   [sp,  0] wrapper_ptr
    //   [sp,  8] wrapper_len
    //   [sp, 16] opt_ptr
    //   [sp, 24] opt_len
    //   [sp, 32] val_ptr
    //   [sp, 40] val_len
    //   [sp, 48] top hash pointer (after any grow)
    //   [sp, 56] sub hash pointer (after any grow)
    //   [sp, 64..72] padding
    //   [sp, 72] saved x29
    //   [sp, 80] saved x30
    emitter.instruction("sub sp, sp, #96");                                     // helper frame
    emitter.instruction("stp x29, x30, [sp, #72]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #72");                                    // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save wrapper_ptr
    emitter.instruction("str x1, [sp, #8]");                                    // save wrapper_len
    emitter.instruction("str x2, [sp, #16]");                                   // save opt_ptr
    emitter.instruction("str x3, [sp, #24]");                                   // save opt_len
    emitter.instruction("str x4, [sp, #32]");                                   // save val_ptr
    emitter.instruction("str x5, [sp, #40]");                                   // save val_len

    // -- ensure _stream_context_options has a top-level hash --
    emit_options_address(emitter, "x9");
    emitter.instruction("ldr x10, [x9]");                                       // x10 = current top hash (may be null)
    emitter.instruction("cbnz x10, __rt_scso4_top_ok");                         // already initialised → skip allocation
    emitter.instruction("mov x0, #4");                                          // initial capacity for the wrapper-keyed top hash
    crate::emit_load_value_tag(emitter, "x1", ValueTag::MIXED);                                          // value tag = Mixed (the top hash holds Mixed-boxed sub-hashes)
    emitter.instruction("bl __rt_hash_new");                                    // call runtime helper
    emit_options_address(emitter, "x9");
    emitter.instruction("str x0, [x9]");                                        // publish the fresh top hash
    emitter.instruction("bl __rt_incref");                                      // retain — the global slot owns it
    emitter.instruction("mov x10, x0");                                         // move runtime value between registers
    emitter.label("__rt_scso4_top_ok");
    emitter.instruction("str x10, [sp, #48]");                                  // save the top hash pointer

    // -- look up the sub-hash by wrapper key --
    emitter.instruction("mov x0, x10");                                         // top hash
    emitter.instruction("ldr x1, [sp, #0]");                                    // wrapper_ptr
    emitter.instruction("ldr x2, [sp, #8]");                                    // wrapper_len
    emitter.instruction("bl __rt_hash_get");                                    // x0=found, x1=value_lo (sub-hash ptr on hit)
    emitter.instruction("cbnz x0, __rt_scso4_sub_found");                       // branch when the checked value is nonzero or different
    // Not found → allocate a new sub-hash.
    emitter.instruction("mov x0, #4");                                          // initial capacity for the option sub-hash
    crate::emit_load_value_tag(emitter, "x1", ValueTag::MIXED);                                          // value tag = Mixed (per-option boxed values)
    emitter.instruction("bl __rt_hash_new");                                    // call runtime helper
    emitter.instruction("str x0, [sp, #56]");                                   // save the new sub-hash
    emitter.instruction("b __rt_scso4_have_sub");                               // continue at target label

    emitter.label("__rt_scso4_sub_found");
    emitter.instruction("str x1, [sp, #56]");                                   // existing sub-hash pointer

    emitter.label("__rt_scso4_have_sub");
    // -- insert option → value (as string) into the sub-hash --
    if option_tag == ValueTag::STRING {
        crate::values::hash_payload::emit_persist_staged_string(
            emitter, 32, crate::values::hash_payload::StringSlotStore::Separate,
        );
    }
    emitter.instruction("ldr x0, [sp, #56]");                                   // sub-hash
    emitter.instruction("ldr x1, [sp, #16]");                                   // opt_ptr
    emitter.instruction("ldr x2, [sp, #24]");                                   // opt_len
    emitter.instruction("ldr x3, [sp, #32]");                                   // val_ptr → value_lo
    emitter.instruction("ldr x4, [sp, #40]");                                   // val_len → value_hi
    crate::emit_load_value_tag(emitter, "x5", option_tag);                                          // value tag = string
    emitter.instruction("bl __rt_hash_set");                                    // x0 = possibly-grown sub-hash
    emitter.instruction("str x0, [sp, #56]");                                   // record the updated sub-hash

    // -- re-insert the sub-hash into the top-level hash so any growth is
    //    visible to the next set_option call. Increment the sub-hash's
    //    refcount first so __rt_hash_set's overwrite-decref of the
    //    existing entry doesn't drop the only live reference. --
    emitter.instruction("ldr x0, [sp, #56]");                                   // sub-hash ptr for incref
    emitter.instruction("bl __rt_incref");                                      // sub-hash now has +1 refcount to survive the upcoming overwrite-decref
    emitter.instruction("ldr x0, [sp, #48]");                                   // top hash
    emitter.instruction("ldr x1, [sp, #0]");                                    // wrapper_ptr
    emitter.instruction("ldr x2, [sp, #8]");                                    // wrapper_len
    emitter.instruction("ldr x3, [sp, #56]");                                   // updated sub-hash → value_lo
    emitter.instruction("mov x4, #0");                                          // value_hi unused for refcounted heap pointers
    crate::emit_load_value_tag(emitter, "x5", ValueTag::ASSOC_ARRAY);                                          // value tag = assoc array
    emitter.instruction("bl __rt_hash_set");                                    // x0 = possibly-grown top hash
    emit_options_address(emitter, "x9");
    emitter.instruction("str x0, [x9]");                                        // publish any new top pointer

    emitter.instruction("mov x0, #1");                                          // PHP true
    emitter.instruction("ldp x29, x30, [sp, #72]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #96");                                     // release runtime stack frame
    emitter.instruction("ret");                                                 // return to caller
}

/// Emits the Linux x86_64 stream runtime helper for stream context set option 4.
fn emit_nested_option_store_x86_64(emitter: &mut impl Emitter, option_tag: ValueTag) {
    emitter.blank();
    emitter.comment("--- runtime: stream_context_set_option_4 ---");
    emitter.label_global("__rt_stream_context_set_option_4");

    // rbp-relative frame:
    //   [rbp -  8] wrapper_ptr
    //   [rbp - 16] wrapper_len
    //   [rbp - 24] opt_ptr
    //   [rbp - 32] opt_len
    //   [rbp - 40] val_ptr
    //   [rbp - 48] val_len
    //   [rbp - 56] top hash pointer
    //   [rbp - 64] sub hash pointer
    emitter.instruction("push rbp");                                            // save caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish runtime frame pointer
    emitter.instruction("sub rsp, 80");                                         // 64 used + 16 alignment padding
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save wrapper_ptr
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save wrapper_len
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save opt_ptr
    emitter.instruction("mov QWORD PTR [rbp - 32], rcx");                       // save opt_len
    emitter.instruction("mov QWORD PTR [rbp - 40], r8");                        // save val_ptr
    emitter.instruction("mov QWORD PTR [rbp - 48], r9");                        // save val_len

    // -- ensure top-level hash exists --
    emit_load_options(emitter, "rax");
    emitter.instruction("test rax, rax");                                       // check whether the runtime value is zero
    emitter.instruction("jnz __rt_scso4_top_ok_x86");                           // branch when the checked value is nonzero or different
    emitter.instruction("mov edi, 4");                                          // initial capacity
    crate::emit_load_value_tag(emitter, "esi", ValueTag::MIXED);                                          // value tag = Mixed
    emitter.instruction("call __rt_hash_new");                                  // call runtime helper
    emit_store_options(emitter, "rax");
    emitter.comment("rax already holds the fresh top hash __rt_incref reads from its input register"); // no SysV rdi shuffle: the incref helper is not a SysV callee
    emitter.instruction("call __rt_incref");                                    // retain the just-created top hash for the global slot
    emitter.label("__rt_scso4_top_ok_x86");
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // save top hash ptr

    // -- look up the sub-hash --
    emitter.instruction("mov rdi, rax");                                        // top hash
    emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                        // wrapper_ptr
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // wrapper_len
    emitter.instruction("call __rt_hash_get");                                  // rax=found, rdi=value_lo, rsi=value_hi, rcx=tag (SysV mirror of x1/x2/x3 on ARM64)
    emitter.instruction("test rax, rax");                                       // check whether the runtime value is zero
    emitter.instruction("jnz __rt_scso4_sub_found_x86");                        // branch when the checked value is nonzero or different
    emitter.instruction("mov edi, 4");                                          // prepare SysV call argument
    emitter.instruction("mov esi, 7");                                          // prepare SysV call argument
    emitter.instruction("call __rt_hash_new");                                  // call runtime helper
    emitter.instruction("mov QWORD PTR [rbp - 64], rax");                       // new sub-hash
    emitter.instruction("jmp __rt_scso4_have_sub_x86");                         // continue at target label
    emitter.label("__rt_scso4_sub_found_x86");
    emitter.instruction("mov QWORD PTR [rbp - 64], rdi");                       // existing sub-hash from hash_get's value_lo (rdi on x86_64)
    emitter.label("__rt_scso4_have_sub_x86");

    // -- insert option → value into the sub-hash --
    if option_tag == ValueTag::STRING {
        crate::values::hash_payload::emit_persist_staged_string(
            emitter, 40, crate::values::hash_payload::StringSlotStore::Separate,
        );
    }
    emitter.instruction("mov rdi, QWORD PTR [rbp - 64]");                       // sub-hash
    emitter.instruction("mov rsi, QWORD PTR [rbp - 24]");                       // opt_ptr
    emitter.instruction("mov rdx, QWORD PTR [rbp - 32]");                       // opt_len
    emitter.instruction("mov rcx, QWORD PTR [rbp - 40]");                       // val_ptr → value_lo
    emitter.instruction("mov r8, QWORD PTR [rbp - 48]");                        // val_len → value_hi
    crate::emit_load_value_tag(emitter, "r9", option_tag);                                           // value tag = string
    emitter.instruction("call __rt_hash_set");                                  // rax = possibly-grown sub-hash
    emitter.instruction("mov QWORD PTR [rbp - 64], rax");                       // store runtime value

    // -- re-insert sub-hash into top. Incref first to survive the
    //    overwrite-decref inside __rt_hash_set. --
    emitter.instruction("mov rax, QWORD PTR [rbp - 64]");                       // sub-hash ptr in the incref helper's input register
    emitter.instruction("call __rt_incref");                                    // sub-hash now has +1 refcount to survive the upcoming overwrite-decref
    emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");                       // top hash
    emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                        // prepare SysV call argument
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // prepare SysV call argument
    emitter.instruction("mov rcx, QWORD PTR [rbp - 64]");                       // updated sub-hash
    emitter.instruction("xor r8, r8");                                          // clear register value
    crate::emit_load_value_tag(emitter, "r9", ValueTag::ASSOC_ARRAY);                                           // value tag = assoc array
    emitter.instruction("call __rt_hash_set");                                  // rax = updated top
    emit_store_options(emitter, "rax");

    emitter.instruction("mov eax, 1");                                          // PHP true
    emitter.instruction("add rsp, 80");                                         // release runtime stack frame
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return to caller
}
