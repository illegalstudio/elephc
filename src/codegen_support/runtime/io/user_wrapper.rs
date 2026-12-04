//! Purpose:
//! Emits runtime dispatch helpers for synthetic user-wrapper file descriptors.
//! `__rt_user_wrapper_fclose`/`fread`/`fwrite`/`feof` translate a fopen-returned
//! synthetic fd into a call against the wrapper object's PHP-side method, looked
//! up through `_user_wrapper_vtable_<class_id>` (a fixed-slot table; the first
//! slots are stream_open, stream_close, stream_read, stream_write, stream_eof,
//! stream_tell, stream_seek, stream_flush, then stream_stat/url_stat and the
//! G1 surface — stream_lock at slot 11 and stream_truncate at slot 12 are wired
//! here; see `UserWrapperMethod` for the full slot order).
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::io`.
//! - The fread/fwrite/fclose/feof builtin emitters branch into these helpers
//!   when the resolved file descriptor is `>= 0x40000000`
//!   (`USER_WRAPPER_FD_BASE`).
//!
//! Key details:
//! - Memoir validates the synthetic descriptor and borrows its registered receiver.
//! - The wrapper object is referenced through `_user_wrapper_handles[slot]`.
//!   When the slot is empty the helpers fall through to the "missing method"
//!   path: 0 bytes / `false` / EOF / NULL string, matching PHP's behavior when
//!   a wrapper method is absent.
//! - Wrapper methods follow the regular elephc method ABI: `$this` in the
//!   first int-arg register, then standard parameter packing. Returns are
//!   expected in their declared register form — string in the string-result
//!   pair, int/bool in the int-result register — so wrapper classes should
//!   declare `: string`/`: int`/`: bool` on the methods they implement.

use elephc_memoir::buffers::stream_tables::{self, UserWrapperMethod};
use elephc_memoir::buffers::wrapper_handle_owners::WrapperHandleOwners;

use crate::codegen_support::runtime::exceptions::guards;
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// `__rt_user_wrapper_fclose`: invoke the wrapper's `stream_close` (if any)
/// and release the handle's object owner. Always returns 1 (`true`) once the slot is
/// freed, mirroring PHP's "fclose succeeded as far as we can tell" semantics
/// for wrappers; an empty slot still returns 1 so callers see consistent
/// fclose-after-fclose behavior.
pub fn emit_user_wrapper_fclose(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_user_wrapper_fclose_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: user_wrapper_fclose ---");
    emitter.label_global("__rt_user_wrapper_fclose");

    // Frame: object at 0, exception guard at 16..48, saved x29/x30 at 48..64.
    // -- transfer the table owner before callbacks can reuse its handle slot --
    emitter.instruction("sub sp, sp, #64");                                     // reserve the object owner and exception activation
    emitter.instruction("stp x29, x30, [sp, #48]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #48");                                    // establish the helper frame pointer
    stream_tables::emit_borrow_wrapper_owner(emitter, "__rt_uwfclose_done");                  // resolve the object and leave its slot index in x9
    emitter.instruction("str x0, [sp, #0]");                                    // transfer the handle's reference into local ownership
    stream_tables::emit_clear_wrapper_slot(emitter, "x10", "x9");
    emitter.instruction("mov x11, #0x40000000");                                // reconstruct the synthetic descriptor from its slot
    emitter.instruction("orr x9, x9, x11");                                     // compare the complete descriptor rather than a reusable slot
    emitter.instruction("mov x0, x9");                                          // resolve the descriptor's stable PHP resource identity
    abi::emit_call_label(emitter, "__rt_resource_id_of");
    abi::emit_load_symbol_to_reg(emitter, "x11", "_simplexml_unwind_stream", 0);
    emitter.instruction("cmp x0, x11");                                         // does this incarnation own the pending XML read failure?
    emitter.instruction("cset x11, eq");                                        // remember the policy before guard publication
    emitter.instruction("str x11, [sp, #8]");                                   // preserve this stream's close policy across the guard
    emitter.instruction("cbz x11, __rt_uwfclose_policy_ready");                 // unrelated streams retain their close callback
    abi::emit_store_reg_to_symbol(emitter, "xzr", "_simplexml_unwind_stream", 0);
    emitter.label("__rt_uwfclose_policy_ready");
    emitter.instruction("ldr x0, [sp, #0]");                                    // restore the object owner for exceptional cleanup
    guards::guard(emitter, 16, 48);

    // -- invoke an optional close method with exceptional object cleanup active --
    emitter.instruction("ldr x0, [sp, #0]");                                    // restore the wrapper receiver after publishing the guard
    abi::emit_load_symbol_to_reg(emitter, "x11", "_stream_close_silent", 0);
    emitter.instruction("ldr x9, [sp, #8]");                                    // restore policy after the symbol helper borrows x9
    emitter.instruction("orr x9, x9, x11");                                     // combine XML resource suppression with native fileinfo cleanup mode
    emitter.instruction("cbnz x9, __rt_uwfclose_release");                      // skip PHP callbacks while unwinding a native-extension exception
    emit_aarch64_method_lookup(emitter, "__rt_uwfclose_release", UserWrapperMethod::StreamClose);
    stream_tables::emit_adapted_user_wrapper_call(emitter, "__rt_uwfclose_release");

    // -- consume the detached owner even when stream_close is absent --
    emitter.label("__rt_uwfclose_release");
    guards::unguard(emitter, 16, 48);
    emitter.instruction("ldr x0, [sp, #0]");                                    // recover the owner after removing exceptional cleanup
    emitter.instruction("bl __rt_decref_object");                               // release properties and run the last owner's destructor
    emitter.label("__rt_uwfclose_done");
    emitter.instruction("mov x0, #1");                                          // fclose() on a wrapper always reports success
    emitter.instruction("ldp x29, x30, [sp, #48]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #64");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return to the inline fclose dispatch site
}

/// Emits the Linux x86_64 stream runtime helper for user wrapper fclose.
fn emit_user_wrapper_fclose_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: user_wrapper_fclose ---");
    emitter.label_global("__rt_user_wrapper_fclose");

    // -- detach the handle owner before invoking reentrant PHP callbacks --
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 48");                                         // reserve the object owner and a 32-byte exception guard
    stream_tables::emit_borrow_wrapper_owner(emitter, "__rt_uwfclose_done_x86");                 // resolve the object and leave its slot index in r9
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // transfer the handle's reference into local ownership
    stream_tables::emit_clear_wrapper_slot(emitter, "r10", "r9");
    emitter.instruction("or r9, 0x40000000");                                   // reconstruct the complete synthetic descriptor
    emitter.instruction("mov rax, r9");                                         // resolve the descriptor's stable PHP resource identity
    abi::emit_call_label(emitter, "__rt_resource_id_of");
    abi::emit_load_symbol_to_reg(emitter, "r11", "_simplexml_unwind_stream", 0);
    emitter.instruction("cmp rax, r11");                                        // match only the resource incarnation whose XML read failed
    emitter.instruction("sete cl");                                             // materialize this stream's close policy
    emitter.instruction("movzx ecx, cl");                                       // clear the remaining policy bits
    emitter.instruction("mov QWORD PTR [rbp - 16], rcx");                       // preserve policy across guard publication
    emitter.instruction("test rcx, rcx");                                       // may a nested close reuse this descriptor safely?
    emitter.instruction("jz __rt_uwfclose_policy_ready_x86");                   // unrelated streams keep their close callbacks
    emitter.instruction("xor r11d, r11d");                                      // consume suppression before releasing or invoking PHP
    abi::emit_store_reg_to_symbol(emitter, "r11", "_simplexml_unwind_stream", 0);
    emitter.label("__rt_uwfclose_policy_ready_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // provide the object through the native owner-guard convention
    guards::guard(emitter, 16, 48);

    // -- protect the wrapper while its optional close method executes --
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the receiver after guard publication
    emitter.instruction("mov r9, QWORD PTR [rbp - 16]");                        // only the detached failing stream suppresses its callback
    abi::emit_load_symbol_to_reg(emitter, "r11", "_stream_close_silent", 0);
    emitter.instruction("or r9, r11");                                          // combine XML resource suppression with native fileinfo cleanup mode
    emitter.instruction("test r9, r9");                                         // check the native-extension exception cleanup mode
    emitter.instruction("jnz __rt_uwfclose_release_x86");                       // release without stream_close during native-extension unwinding
    emit_x86_method_lookup(emitter, "__rt_uwfclose_release_x86", UserWrapperMethod::StreamClose);
    stream_tables::emit_adapted_user_wrapper_call(emitter, "__rt_uwfclose_release_x86");

    // -- consume the owner after unlinking its exceptional cleanup activation --
    emitter.label("__rt_uwfclose_release_x86");
    guards::unguard(emitter, 16, 48);
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // restore the native object-release argument
    emitter.instruction("call __rt_decref_object");                             // release the wrapper and its property owners exactly once
    emitter.label("__rt_uwfclose_done_x86");
    emitter.instruction("mov eax, 1");                                          // fclose() on a wrapper always reports success
    emitter.instruction("add rsp, 48");                                         // release the helper frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to the inline fclose dispatch site
}

/// Calls stream_read and returns a string pair with independent ownership.
pub fn emit_user_wrapper_fread(emitter: &mut Emitter) {
    let owners = WrapperHandleOwners::new(0);
    let frame = WrapperHandleOwners::BYTES + 48;
    let empty = "__rt_uwfread_empty";
    let no_method = "__rt_uwfread_no_method";
    let transfer = "__rt_uwfread_transfer";
    let done = "__rt_uwfread_return";
    let count = abi::int_arg_reg_name(emitter.target, 1);
    emitter.blank();
    emitter.label_global("__rt_user_wrapper_fread");
    abi::emit_frame_prologue(emitter, frame);
    abi::store_at_offset(emitter, count, 8);
    emit_guarded_slot_lookup(emitter, &owners, empty, no_method, UserWrapperMethod::StreamRead);
    abi::load_at_offset(emitter, count, 8);
    emit_string_slot_call(
        emitter, UserWrapperMethod::StreamRead, "__rt_uwfread_boxed", transfer,
    );
    emitter.label(transfer);
    owners.emit_string_handoff(emitter);
    abi::emit_jump(emitter, done);
    emitter.label(no_method);
    owners.emit_retire(emitter);
    emitter.label(empty);
    emit_empty_wrapper_string(emitter);
    emitter.label(done);
    abi::emit_frame_restore(emitter, frame);
    abi::emit_return(emitter);
}

/// Pins a borrowed receiver before resolving a stream or directory callback.
pub(super) fn emit_guarded_slot_lookup(
    emitter: &mut Emitter, owners: &WrapperHandleOwners, no_handle: &str,
    no_method: &str, method: UserWrapperMethod,
) {
    let receiver = abi::int_arg_reg_name(emitter.target, 0);
    let result = abi::int_result_reg(emitter);
    let block_manual_close = matches!(
        method, UserWrapperMethod::StreamRead | UserWrapperMethod::StreamWrite | UserWrapperMethod::StreamSeek
    );
    if block_manual_close {
        abi::store_at_offset(emitter, receiver, 24);
    }
    stream_tables::emit_borrow_wrapper_owner(emitter, no_handle);
    abi::emit_reg_move(emitter, result, receiver);
    owners.emit_retain_receiver(emitter);
    if block_manual_close {
        abi::load_at_offset(emitter, result, 24);
        owners.emit_block_manual_close(emitter, no_method);
    }
    owners.emit_load_receiver(emitter, receiver);
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64_method_lookup(emitter, no_method, method),
        Arch::X86_64 => emit_x86_method_lookup(emitter, no_method, method),
    }
}

/// Normalizes raw and boxed wrapper returns to the same owned string pair.
pub(super) fn emit_string_slot_call(
    emitter: &mut Emitter, method: UserWrapperMethod, boxed: &str, done: &str,
) {
    let call = match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("tbnz x13, #{}, {boxed}", method.slot())); // dispatch boxed callback results
            "blr x11"
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("bt r8, {}", method.slot())); // inspect the declared result storage
            emitter.instruction(&format!("jc {boxed}")); // dispatch boxed callback results
            "call r11"
        }
    };
    emitter.instruction(call); // invoke the resolved wrapper method for its raw string
    abi::emit_branch_if_php_return_owned(emitter, done);
    abi::emit_call_label(emitter, "__rt_str_persist");
    abi::emit_jump(emitter, done);
    emitter.label(boxed);
    emitter.instruction(call); // invoke the resolved wrapper method for its boxed return
    abi::emit_call_label(emitter, "__rt_wrapper_unbox_string");
}

/// Produces a null string pair for a missing callback or an end-of-directory sentinel.
pub(super) fn emit_empty_wrapper_string(emitter: &mut Emitter) {
    let (pointer, length) = abi::string_result_regs(emitter);
    abi::emit_load_int_immediate(emitter, pointer, 0);
    abi::emit_load_int_immediate(emitter, length, 0);
}

/// Calls stream_write and returns the byte count, with zero for a missing method.
pub fn emit_user_wrapper_fwrite(emitter: &mut Emitter) {
    emit_guarded_scalar_call(emitter, "fwrite", UserWrapperMethod::StreamWrite, 2, 0);
}

/// Calls stream_eof, treating a missing method as end of stream.
pub fn emit_user_wrapper_feof(emitter: &mut Emitter) {
    emit_guarded_scalar_call(emitter, "feof", UserWrapperMethod::StreamEof, 0, 1);
}

/// Calls stream_tell, returning -1 if the wrapper cannot report a position.
pub fn emit_user_wrapper_ftell(emitter: &mut Emitter) {
    emit_guarded_scalar_call(emitter, "ftell", UserWrapperMethod::StreamTell, 0, -1);
}

/// Calls the optional stream_flush callback.
pub fn emit_user_wrapper_fflush(emitter: &mut Emitter) {
    emit_guarded_scalar_call(emitter, "fflush", UserWrapperMethod::StreamFlush, 0, 1);
}

/// Calls stream_seek and maps its truthiness to the native fseek result.
pub fn emit_user_wrapper_fseek(emitter: &mut Emitter) {
    emit_guarded_scalar_call(emitter, "fseek", UserWrapperMethod::StreamSeek, 2, -1);
}

/// Calls the optional stream_lock callback with the requested operation.
pub fn emit_user_wrapper_flock(emitter: &mut Emitter) {
    emit_guarded_scalar_call(emitter, "flock", UserWrapperMethod::StreamLock, 1, 0);
}

/// Calls the optional stream_truncate callback with the requested length.
pub fn emit_user_wrapper_ftruncate(emitter: &mut Emitter) {
    emit_guarded_scalar_call(emitter, "ftruncate", UserWrapperMethod::StreamTruncate, 1, 0);
}

/// Preserves raw argument words and delegates receiver and result lifetime to Memoir.
fn emit_guarded_scalar_call(
    emitter: &mut Emitter, name: &str, method: UserWrapperMethod, argument_words: usize,
    missing_result: i64,
) {
    let owners = WrapperHandleOwners::new(0);
    let frame = WrapperHandleOwners::BYTES + 48;
    let no_handle = format!("__rt_uw{name}_no_handle");
    let no_method = format!("__rt_uw{name}_no_method");
    let done = format!("__rt_uw{name}_return");
    let result = abi::int_result_reg(emitter);
    let target = emitter.target;
    emitter.label_global(&format!("__rt_user_wrapper_{name}"));
    abi::emit_frame_prologue(emitter, frame);
    for word in 1..=argument_words {
        abi::store_at_offset(emitter, abi::int_arg_reg_name(target, word), word * 8);
    }
    emit_guarded_slot_lookup(emitter, &owners, &no_handle, &no_method, method);
    for word in 1..=argument_words {
        abi::load_at_offset(emitter, abi::int_arg_reg_name(target, word), word * 8);
    }
    match target.arch {
        Arch::AArch64 => emit_aarch64_scalar_slot_call(emitter, method, name),
        Arch::X86_64 => emit_x86_scalar_slot_call(emitter, method, name),
    }
    owners.emit_scalar_handoff(emitter);
    if method == UserWrapperMethod::StreamSeek {
        abi::emit_branch_if_int_result_zero(emitter, &no_handle);
        abi::emit_load_int_immediate(emitter, result, 0);
    }
    abi::emit_jump(emitter, &done);
    emitter.label(&no_method);
    owners.emit_retire(emitter);
    emitter.label(&no_handle);
    abi::emit_load_int_immediate(emitter, result, missing_result);
    emitter.label(&done);
    abi::emit_frame_restore(emitter, frame);
    abi::emit_return(emitter);
}

/// Calls stream_stat with a pinned receiver and returns an owned stat array or false.
pub fn emit_user_wrapper_fstat(emitter: &mut Emitter) {
    use elephc_memoir::buffers::wrapper_handle_owners::WrapperHandleOwners;

    let owners = WrapperHandleOwners::new(0);
    let frame = WrapperHandleOwners::BYTES + 16;
    let receiver = abi::int_arg_reg_name(emitter.target, 0);
    let result = abi::int_result_reg(emitter);
    let no_handle = "__rt_uwfstat_no_handle";
    let no_method = "__rt_uwfstat_no_method";
    let done = "__rt_uwfstat_done";
    emitter.label_global("__rt_user_wrapper_fstat");
    abi::emit_frame_prologue(emitter, frame);
    stream_tables::emit_borrow_wrapper_owner(emitter, no_handle);
    abi::emit_reg_move(emitter, result, receiver);
    owners.emit_retain_receiver(emitter);
    owners.emit_load_receiver(emitter, receiver);
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64_method_lookup(emitter, no_method, UserWrapperMethod::StreamStat),
        Arch::X86_64 => emit_x86_method_lookup(emitter, no_method, UserWrapperMethod::StreamStat),
    }
    stream_tables::emit_adapted_user_wrapper_call(emitter, no_method);
    abi::emit_call_label(emitter, "__rt_box_wrapper_stat_result");
    owners.emit_box_handoff(emitter);
    abi::emit_jump(emitter, done);
    emitter.label(no_method);
    owners.emit_retire(emitter);
    emitter.label(no_handle);
    abi::emit_load_int_immediate(emitter, result, 0);
    abi::emit_call_label(emitter, "__rt_box_wrapper_stat_result");
    emitter.label(done);
    abi::emit_frame_restore(emitter, frame);
    abi::emit_return(emitter);
}

/// AArch64: invoke the resolved wrapper method (x11) for a slot whose helper reads
/// a raw integer or boolean, normalizing a boxed result into that scalar.
///
/// A method with no declared return type has codegen representation `Mixed`, so it
/// hands back a boxed cell where the helper reads a raw scalar — and NOT declaring
/// a return type is how ordinary wrapper code is written, so the broken shape is the
/// common one. The per-class mask the method lookup already left in x13 says which
/// slots do it; x13 is consumed here, before the call, so nothing has to survive it.
fn emit_aarch64_scalar_slot_call(emitter: &mut Emitter, method: UserWrapperMethod, tag: &str) {
    let boxed = format!("__rt_uw{tag}_boxed_scalar");
    let done = format!("__rt_uw{tag}_scalar_done");
    emitter.instruction(&format!("tbnz x13, #{}, {}", method.slot(), boxed)); // an undeclared return type arrives boxed instead
    emitter.instruction("blr x11");                                             // invoke the wrapper method for its raw scalar
    emitter.instruction(&format!("b {}", done));                                // the declared shape needs no conversion
    emitter.label(&boxed);
    emitter.instruction("blr x11");                                             // invoke the wrapper method; x0 = owned Mixed cell
    emitter.instruction("bl __rt_wrapper_unbox_int");                           // x0 = the scalar, box released
    emitter.label(&done);
}

/// x86_64 twin of `emit_aarch64_scalar_slot_call`; the mask is in r8.
fn emit_x86_scalar_slot_call(emitter: &mut Emitter, method: UserWrapperMethod, tag: &str) {
    let boxed = format!("__rt_uw{tag}_boxed_scalar_x86");
    let done = format!("__rt_uw{tag}_scalar_done_x86");
    emitter.instruction(&format!("bt r8, {}", method.slot()));                 // an undeclared return type arrives boxed instead
    emitter.instruction(&format!("jc {}", boxed));                              // the mask bit selects the boxed path
    emitter.instruction("call r11");                                            // invoke the wrapper method for its raw scalar
    emitter.instruction(&format!("jmp {}", done));                              // the declared shape needs no conversion
    emitter.label(&boxed);
    emitter.instruction("call r11");                                            // invoke the wrapper method; rax = owned Mixed cell
    emitter.instruction("call __rt_wrapper_unbox_int");                         // rax = the scalar, box released
    emitter.label(&done);
}

/// Emits an AArch64 wrapper-vtable lookup that branches to the missing-method path when absent.
pub(super) fn emit_aarch64_method_lookup(emitter: &mut Emitter, missing_label: &str, method: UserWrapperMethod) {
    elephc_memoir::values::object_storage::emit_load_class_id(emitter, "x10", "x0");
    abi::emit_symbol_address(emitter, "x11", "_user_wrapper_vtable_ptrs");
    emitter.instruction("ldr x11, [x11, x10, lsl #3]");                         // per-class user-wrapper vtable for the resolved class
    stream_tables::emit_load_user_wrapper_boxed_mask(emitter, "x13", "x11");
    stream_tables::emit_load_user_wrapper_result_adapter(emitter, "x11", method);
    stream_tables::emit_load_user_wrapper_method(emitter, "x11", "x11", method);
    emitter.instruction(&format!("cbz x11, {}", missing_label));                // method absent: take the fallback path
}

/// x86_64: resolve the method pointer for the selected vtable method of the
/// class of the object currently held in `rdi`. Leaves the method pointer
/// in `r11`. On a missing method jumps to `missing_label`.
pub(super) fn emit_x86_method_lookup(emitter: &mut Emitter, missing_label: &str, method: UserWrapperMethod) {
    elephc_memoir::values::object_storage::emit_load_class_id(emitter, "r10", "rdi");
    abi::emit_symbol_address(emitter, "r11", "_user_wrapper_vtable_ptrs");      // base of the per-class user-wrapper vtable pointer table
    emitter.instruction("mov r11, QWORD PTR [r11 + r10 * 8]");                  // per-class user-wrapper vtable for the resolved class
    stream_tables::emit_load_user_wrapper_boxed_mask(emitter, "r8", "r11");
    stream_tables::emit_load_user_wrapper_result_adapter(emitter, "r11", method);
    stream_tables::emit_load_user_wrapper_method(emitter, "r11", "r11", method);
    emitter.instruction("test r11, r11");                                       // is the method missing?
    emitter.instruction(&format!("jz {}", missing_label));                      // method absent: take the fallback
}

#[cfg(test)]
mod tests {
    use crate::codegen_support::emit::Emitter;
    use crate::codegen_support::platform::Target;

    use super::*;

    /// The read helper dispatches both result shapes on BOTH architectures.
    ///
    /// Companion to the directory guard: the behaviour test for the manual's
    /// `stream_read(): string|false` runs only on the host architecture, and a conversion
    /// present on one target and missing on the other reads a boxed cell as a string pointer,
    /// the exact silent corruption this change removes.
    #[test]
    fn the_read_helper_dispatches_both_result_shapes_on_both_architectures() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_user_wrapper_fread(&mut emitter);
            let asm = emitter.output();
            assert!(asm.contains("__rt_uwfread_boxed:\n"), "{name}: boxed dispatch: {asm}");
            assert!(asm.contains("__rt_wrapper_unbox_string"), "{name}: shared conversion: {asm}");
            assert!(!asm.contains("__rt_mixed_free_deep"), "{name}: never discard the original payload: {asm}");
            assert!(asm.contains("__rt_str_persist"),
                "{name}: borrowed byte returns need an independent owner: {asm}");
            assert!(
                asm.contains("__rt_uwfread_empty"),
                "{name}: the missing-method fallback must survive:\n{asm}"
            );
        }
    }
}

/// Queries or swaps the failing XML stream descriptor through a leaf C ABI entry.
pub(crate) fn emit_stream_close_mode(emitter: &mut Emitter) {
    let name = emitter.target.extern_symbol("elephc_runtime_simplexml_stream_close_mode");
    emitter.label_global(&name);
    let done = "__rt_stream_close_mode_done";
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(emitter, "x14", "_simplexml_unwind_stream", 0);
            emitter.instruction(&format!("tbnz x0, #63, {done}"));              // a negative mode only reads the current cleanup policy
            abi::emit_store_reg_to_symbol(emitter, "x0", "_simplexml_unwind_stream", 0);
            emitter.label(done);
            emitter.instruction("mov x0, x14");                                 // return the previous mode through the C ABI
        }
        Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(emitter, "rax", "_simplexml_unwind_stream", 0);
            emitter.instruction("test rdi, rdi");                               // a negative mode only reads the current cleanup policy
            emitter.instruction(&format!("js {done}"));                         // preserve the mode for read-only queries
            abi::emit_store_reg_to_symbol(emitter, "rdi", "_simplexml_unwind_stream", 0);
            emitter.label(done);
        }
    }
    emitter.instruction("ret");                                                 // return the mode without invoking PHP callbacks
}

/// Every target exports the C cleanup control and protects the wrapper owner around callbacks.
#[cfg(test)]
#[test]
fn simplexml_stream_cleanup_exports_on_all_targets() {
    use crate::codegen_support::platform::Target;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let target = Target::parse(name).unwrap();
        let mut emitter = Emitter::new(target);
        emit_stream_close_mode(&mut emitter);
        emit_user_wrapper_fclose(&mut emitter);
        let assembly = emitter.output();
        assert!(assembly.contains(&target.extern_symbol("elephc_runtime_simplexml_stream_close_mode")), "{name}: C cleanup entry");
        assert!(assembly.contains("__rt_exception_guard_owned"), "{name}: exceptional wrapper owner");
        assert!(assembly.contains("__rt_exception_unguard_owned"), "{name}: normal owner transfer");
        assert!(assembly.contains("__rt_decref_object"), "{name}: wrapper storage release");
    }
}

/// Symbol-address scratch registers must not replace the resource-specific close decision.
#[cfg(test)]
#[test]
fn wrapper_close_restores_policy_after_symbol_loads_on_all_targets() {
    use crate::codegen_support::platform::Target;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        for pic in [false, true] {
            let target = Target::parse(name).unwrap();
            let mut emitter = if pic { Emitter::new_pic(target) } else { Emitter::new(target) };
            emit_user_wrapper_fclose(&mut emitter);
            let assembly = emitter.output();
            let arm = target.arch == Arch::AArch64;
            let combine = if arm { "orr x9, x9, x11" } else { "or r9, r11" };
            let combine = assembly.rfind(combine).expect("combined stream close policy");
            let restore = if arm { "ldr x9, [sp, #8]" } else { "mov r9, QWORD PTR [rbp - 16]" };
            let restore = assembly[..combine].rfind(restore).expect("saved resource policy");
            if arm {
                let symbol = assembly[..combine].rfind("_stream_close_silent").unwrap();
                assert!(symbol < restore, "{name} pic={pic}: symbol addressing borrows x9");
            }
            let between = &assembly[restore..combine];
            assert!(!between.contains("call ") && !between.contains("bl "),
                "{name} pic={pic}: retain both policy inputs until the branch");
        }
    }
}
