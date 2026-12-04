//! Purpose:
//! Emits the directory-iteration dispatch helpers for synthetic userspace
//! stream-wrapper descriptors: `__rt_user_wrapper_opendir` (path → `dir_opendir`,
//! vtable slot 19, allocating a handle and returning a synthetic fd) plus the
//! fd-based `__rt_user_wrapper_dir_readdir`/`dir_closedir`/`dir_rewinddir`
//! (vtable slots 20/21/22).
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::io`.
//! - `__rt_opendir`'s userspace-wrapper probe (for `__rt_user_wrapper_opendir`)
//!   and the `readdir`/`closedir`/`rewinddir` builtin emitters after a
//!   synthetic-fd check (`fd >= USER_WRAPPER_FD_BASE`).
//!
//! Key details:
//! - A directory handle is just a wrapper object held in the shared
//!   `_user_wrapper_handles` table (256-slot cap) under the same
//!   `0x40000000 | slot` synthetic fd as a stream handle; `dir_closedir` frees
//!   the slot exactly like `fclose`.
//! - `__rt_user_wrapper_opendir` returns the synthetic fd on success, `-1` when
//!   the matched wrapper failed (so `opendir()` boxes `false`), and `-2` when no
//!   registered scheme matched (so `__rt_opendir` falls through to `glob://`/libc).
//! - `dir_readdir` returns the wrapper method's declared string in the
//!   string-result pair (x1/x2 on ARM64, rax/rdx on x86_64); a zero-length
//!   result is normalized to a null pointer so `readdir()` boxes end-of-directory
//!   as `false` (a real entry name is never empty).

use elephc_memoir::buffers::{
    stream_tables::{self, UserWrapperMethod}, wrapper_handle_owners::WrapperHandleOwners,
};

use super::{MIN_WRAPPER_SCHEME_LEN, user_wrapper::{emit_aarch64_method_lookup, emit_x86_method_lookup}};

const ARM_OPEN_OWNERS: WrapperHandleOwners = WrapperHandleOwners::new(48);
const X86_OPEN_OWNERS: WrapperHandleOwners = WrapperHandleOwners::new(0);
const DIRECTORY_OPEN_STACK: usize = 48 + WrapperHandleOwners::BYTES;
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Emits `__rt_user_wrapper_opendir(path_ptr, path_len) -> fd | -1 | -2`.
///
/// Inputs (AArch64): x1 = path pointer, x2 = path length. (x86_64): rax = path
/// pointer, rdx = path length — matching `__rt_opendir`'s own entry convention so
/// the probe needs no register shuffle. Output: a synthetic wrapper fd
/// (`0x40000000 | slot`) when a registered scheme matched and its `dir_opendir`
/// returned true; `-1` when a scheme matched but instantiation/`dir_opendir`
/// failed; `-2` when no registered scheme matched the path.
pub fn emit_user_wrapper_opendir(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_user_wrapper_opendir_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: user_wrapper_opendir ---");
    emitter.label_global("__rt_user_wrapper_opendir");

    // The stack keeps linkage and the path pair ahead of the ownership record.
    abi::emit_reserve_temporary_stack(emitter, DIRECTORY_OPEN_STACK);
    emitter.instruction("stp x29, x30, [sp, #0]");                              // save frame pointer and return address
    emitter.instruction("mov x29, sp");                                         // establish the helper frame pointer
    emitter.instruction("str x1, [sp, #16]");                                   // save the path pointer across the helper calls
    emitter.instruction("str x2, [sp, #24]");                                   // save the path length across the helper calls

    // -- scan the path for the "://" scheme separator (x1=ptr, x2=len) --
    emitter.instruction(&format!("mov x9, #{}", MIN_WRAPPER_SCHEME_LEN));       // scheme scan index: a one-letter scheme is never a wrapper
    emitter.label("__rt_uwod_scan");
    emitter.instruction("add x10, x9, #3");                                     // need three bytes for the "://" marker
    emitter.instruction("cmp x10, x2");                                         // do enough bytes remain in the path?
    emitter.instruction("b.gt __rt_uwod_none");                                 // no scheme separator → not a wrapper URL
    emitter.instruction("ldrb w11, [x1, x9]");                                  // load the candidate ':' byte
    emitter.instruction("cmp w11, #58");                                        // is it ':'?
    emitter.instruction("b.ne __rt_uwod_scan_next");                            // not the scheme marker
    emitter.instruction("add x12, x9, #1");                                     // index of the first '/'
    emitter.instruction("ldrb w11, [x1, x12]");                                 // load the candidate first '/' byte
    emitter.instruction("cmp w11, #47");                                        // is it '/'?
    emitter.instruction("b.ne __rt_uwod_scan_next");                            // not the scheme marker
    emitter.instruction("add x12, x9, #2");                                     // index of the second '/'
    emitter.instruction("ldrb w11, [x1, x12]");                                 // load the candidate second '/' byte
    emitter.instruction("cmp w11, #47");                                        // is it '/'?
    emitter.instruction("b.ne __rt_uwod_scan_next");                            // not the scheme marker
    emitter.instruction("b __rt_uwod_check");                                   // "://" found at index x9 — x9 is the scheme length
    emitter.label("__rt_uwod_scan_next");
    emitter.instruction("add x9, x9, #1");                                      // advance the scan index
    emitter.instruction("b __rt_uwod_scan");                                    // keep scanning for the scheme marker

    // -- match the scheme against the registered-wrapper table (x9=scheme len) --
    emitter.label("__rt_uwod_check");
    emitter.instruction("mov x11, #0");                                         // wrapper slot index
    emitter.label("__rt_uwod_slot");
    emitter.instruction(&format!("cmp x11, #{}", stream_tables::WRAPPER_REGISTRATION_CAPACITY));                                        // checked every wrapper slot (USER_WRAPPER_REGISTRATIONS_CAP)?
    emitter.instruction("b.ge __rt_uwod_none");                                 // no registered wrapper matched the scheme
    stream_tables::emit_registration_entry_address(stream_tables::USER_WRAPPERS, emitter, "x12", "x11", "x10");
    stream_tables::emit_load_registration_field(emitter, "x13", "x12", stream_tables::RegistrationField::NamePointer);
    emitter.instruction("cbz x13, __rt_uwod_slot_next");                        // empty slot — skip it
    stream_tables::emit_load_registration_field(emitter, "x14", "x12", stream_tables::RegistrationField::NameLength);
    emitter.instruction("cmp x14, x9");                                         // does the stored length match the scheme length?
    emitter.instruction("b.ne __rt_uwod_slot_next");                            // length mismatch — try the next slot
    emitter.instruction("mov x15, #0");                                         // byte compare index
    emitter.label("__rt_uwod_bytes");
    emitter.instruction("cmp x15, x9");                                         // compared every protocol byte?
    emitter.instruction("b.ge __rt_uwod_match");                                // full match — instantiate the wrapper class
    emitter.instruction("ldrb w16, [x13, x15]");                                // stored protocol byte
    emitter.instruction("ldrb w17, [x1, x15]");                                 // path scheme byte (x1 still = path ptr)
    emitter.instruction("cmp w16, w17");                                        // do the bytes match?
    emitter.instruction("b.ne __rt_uwod_slot_next");                            // protocol byte differs — try the next slot
    emitter.instruction("add x15, x15, #1");                                    // advance the compare index
    emitter.instruction("b __rt_uwod_bytes");                                   // continue comparing bytes
    emitter.label("__rt_uwod_slot_next");
    emitter.instruction("add x11, x11, #1");                                    // advance the slot index
    emitter.instruction("b __rt_uwod_slot");                                    // continue scanning slots

    // -- matched scheme: x12 = registry slot base --
    emitter.label("__rt_uwod_match");
    stream_tables::emit_load_registration_field(emitter, "x1", "x12", stream_tables::RegistrationField::ClassPointer);
    stream_tables::emit_load_registration_field(emitter, "x2", "x12", stream_tables::RegistrationField::ClassLength);
    emitter.instruction("bl __rt_new_by_name");                                 // instantiate the wrapper class → x0 = obj, or 0 when unknown
    emitter.instruction("cbz x0, __rt_uwod_fail_noobj");                        // unknown class → false (no object to free)
    ARM_OPEN_OWNERS.emit_adopt(emitter);
    ARM_OPEN_OWNERS.emit_load_receiver(emitter, "x0");

    // -- look up dir_opendir (vtable slot 19) for the object's class --
    elephc_memoir::values::object_storage::emit_load_class_id(emitter, "x9", "x0");
    abi::emit_symbol_address(emitter, "x10", "_user_wrapper_vtable_ptrs");
    emitter.instruction("ldr x10, [x10, x9, lsl #3]");                          // per-class user-wrapper vtable
    stream_tables::emit_load_user_wrapper_boxed_mask(emitter, "x13", "x10");
    stream_tables::emit_load_user_wrapper_method(
        emitter,
        "x11",
        "x10",
        UserWrapperMethod::DirOpendir,
    );
    emitter.instruction("cbz x11, __rt_uwod_fail");                             // class did not implement dir_opendir → false

    // -- call dir_opendir($this, path_ptr, path_len, options=0) → x0 = bool --
    ARM_OPEN_OWNERS.emit_load_receiver(emitter, "x0");
    emitter.instruction("ldr x1, [sp, #16]");                                   // path ptr → string-arg pair
    emitter.instruction("ldr x2, [sp, #24]");                                   // path len → string-arg pair
    emitter.instruction("mov x3, #0");                                          // options = 0
    emitter.instruction(&format!("tbnz x13, #{}, __rt_uwod_boxed", UserWrapperMethod::DirOpendir.slot())); // an undeclared return type arrives boxed
    emitter.instruction("blr x11");                                             // invoke dir_opendir on the wrapper object
    emitter.instruction("b __rt_uwod_called");                                  // the declared shape needs no conversion
    emitter.label("__rt_uwod_boxed");
    emitter.instruction("blr x11");                                             // invoke dir_opendir; x0 = owned Mixed cell
    emitter.instruction("bl __rt_wrapper_unbox_int");                           // x0 = the boolean, reference released
    emitter.label("__rt_uwod_called");
    emitter.instruction("cbz x0, __rt_uwod_fail");                              // dir_opendir returned false → free obj, false

    // -- success: allocate the first free slot in _user_wrapper_handles --
    ARM_OPEN_OWNERS.emit_publish_handle(emitter, "__rt_uwod_hslot", "__rt_uwod_hfound", "__rt_uwod_fail");
    stream_tables::emit_published_wrapper_fd(emitter);
    emitter.instruction("b __rt_uwod_ret");                                     // return the synthetic directory descriptor

    emitter.label("__rt_uwod_fail");
    ARM_OPEN_OWNERS.emit_retire(emitter);
    emitter.label("__rt_uwod_fail_noobj");
    emitter.instruction("mov x0, #-1");                                         // -1: matched wrapper failed → opendir() boxes false
    emitter.instruction("b __rt_uwod_ret");                                     // share the common return path

    emitter.label("__rt_uwod_none");
    emitter.instruction("mov x0, #-2");                                         // -2: no registered scheme matched → fall through to libc

    emitter.label("__rt_uwod_ret");
    emitter.instruction("ldp x29, x30, [sp, #0]");                              // restore frame pointer and return address
    abi::emit_release_temporary_stack(emitter, DIRECTORY_OPEN_STACK);
    emitter.instruction("ret");                                                 // return fd / -1 / -2
}

/// x86_64 implementation of `__rt_user_wrapper_opendir`.
fn emit_user_wrapper_opendir_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: user_wrapper_opendir ---");
    emitter.label_global("__rt_user_wrapper_opendir");

    // The path pair stays relative to rbp. Owners start at rsp.
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    abi::emit_reserve_temporary_stack(emitter, DIRECTORY_OPEN_STACK);
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the path pointer across the helper calls
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // save the path length across the helper calls

    // -- scan the path for the "://" scheme separator (rax=ptr, rdx=len) --
    emitter.instruction(&format!("mov r9d, {}", MIN_WRAPPER_SCHEME_LEN));       // scheme scan index: a one-letter scheme is never a wrapper
    emitter.label("__rt_uwod_scan_x86");
    emitter.instruction("lea r10, [r9 + 3]");                                   // need three bytes for the "://" marker
    emitter.instruction("cmp r10, rdx");                                        // do enough bytes remain in the path?
    emitter.instruction("jg __rt_uwod_none_x86");                               // no scheme separator → not a wrapper URL
    emitter.instruction("movzx r11d, BYTE PTR [rax + r9]");                     // load the candidate ':' byte
    emitter.instruction("cmp r11b, 58");                                        // is it ':'?
    emitter.instruction("jne __rt_uwod_next_x86");                              // not the scheme marker
    emitter.instruction("lea r12, [r9 + 1]");                                   // index of the first '/'
    emitter.instruction("movzx r11d, BYTE PTR [rax + r12]");                    // load the candidate first '/' byte
    emitter.instruction("cmp r11b, 47");                                        // is it '/'?
    emitter.instruction("jne __rt_uwod_next_x86");                              // not the scheme marker
    emitter.instruction("lea r12, [r9 + 2]");                                   // index of the second '/'
    emitter.instruction("movzx r11d, BYTE PTR [rax + r12]");                    // load the candidate second '/' byte
    emitter.instruction("cmp r11b, 47");                                        // is it '/'?
    emitter.instruction("jne __rt_uwod_next_x86");                              // not the scheme marker
    emitter.instruction("jmp __rt_uwod_check_x86");                             // "://" found at r9 — r9 is the scheme length
    emitter.label("__rt_uwod_next_x86");
    emitter.instruction("inc r9");                                              // advance the scan index
    emitter.instruction("jmp __rt_uwod_scan_x86");                              // keep scanning for the scheme marker

    // -- match the scheme against the registered-wrapper table (r9=scheme len) --
    emitter.label("__rt_uwod_check_x86");
    emitter.instruction("xor r11, r11");                                        // wrapper slot index
    emitter.label("__rt_uwod_slot_x86");
    emitter.instruction(&format!("cmp r11, {}", stream_tables::WRAPPER_REGISTRATION_CAPACITY));                                         // checked every wrapper slot (USER_WRAPPER_REGISTRATIONS_CAP)?
    emitter.instruction("jge __rt_uwod_none_x86");                              // no registered wrapper matched the scheme
    stream_tables::emit_registration_entry_address(stream_tables::USER_WRAPPERS, emitter, "r12", "r11", "r10");
    stream_tables::emit_load_registration_field(emitter, "r13", "r12", stream_tables::RegistrationField::NamePointer);
    emitter.instruction("test r13, r13");                                       // is this slot empty?
    emitter.instruction("jz __rt_uwod_slotnext_x86");                           // empty slot — skip it
    stream_tables::emit_load_registration_field(emitter, "r14", "r12", stream_tables::RegistrationField::NameLength);
    emitter.instruction("cmp r14, r9");                                         // does the stored length match the scheme length?
    emitter.instruction("jne __rt_uwod_slotnext_x86");                          // length mismatch — try the next slot
    emitter.instruction("xor r15, r15");                                        // byte compare index
    emitter.label("__rt_uwod_bytes_x86");
    emitter.instruction("cmp r15, r9");                                         // compared every protocol byte?
    emitter.instruction("jge __rt_uwod_match_x86");                             // full match — instantiate the wrapper class
    emitter.instruction("movzx ecx, BYTE PTR [r13 + r15]");                     // stored protocol byte
    emitter.instruction("movzx esi, BYTE PTR [rax + r15]");                     // path scheme byte (rax still = path ptr)
    emitter.instruction("cmp cl, sil");                                         // do the bytes match?
    emitter.instruction("jne __rt_uwod_slotnext_x86");                          // protocol byte differs — try the next slot
    emitter.instruction("inc r15");                                             // advance the compare index
    emitter.instruction("jmp __rt_uwod_bytes_x86");                             // continue comparing bytes
    emitter.label("__rt_uwod_slotnext_x86");
    emitter.instruction("inc r11");                                             // advance the slot index
    emitter.instruction("jmp __rt_uwod_slot_x86");                              // continue scanning slots

    // -- matched scheme: r12 = registry slot base --
    emitter.label("__rt_uwod_match_x86");
    stream_tables::emit_load_registration_field(emitter, "rax", "r12", stream_tables::RegistrationField::ClassPointer);
    stream_tables::emit_load_registration_field(emitter, "rdx", "r12", stream_tables::RegistrationField::ClassLength);
    emitter.instruction("call __rt_new_by_name");                               // instantiate the wrapper class → rax = obj, or 0 when unknown
    emitter.instruction("test rax, rax");                                       // did instantiation fail?
    emitter.instruction("jz __rt_uwod_failnoobj_x86");                          // unknown class → false (no object to free)
    X86_OPEN_OWNERS.emit_adopt(emitter);
    X86_OPEN_OWNERS.emit_load_receiver(emitter, "rax");

    // -- look up dir_opendir (vtable slot 19) for the object's class --
    elephc_memoir::values::object_storage::emit_load_class_id(emitter, "r10", "rax");
    abi::emit_symbol_address(emitter, "r11", "_user_wrapper_vtable_ptrs");      // base of the per-class vtable pointer table
    emitter.instruction("mov r11, QWORD PTR [r11 + r10 * 8]");                  // per-class user-wrapper vtable
    stream_tables::emit_load_user_wrapper_boxed_mask(emitter, "r8", "r11");
    stream_tables::emit_load_user_wrapper_method(
        emitter,
        "r11",
        "r11",
        UserWrapperMethod::DirOpendir,
    );
    emitter.instruction("test r11, r11");                                       // class did not implement dir_opendir?
    emitter.instruction("jz __rt_uwod_fail_x86");                               // missing dir_opendir → free obj, false

    // -- call dir_opendir($this, path_ptr, path_len, options=0) → rax = bool --
    X86_OPEN_OWNERS.emit_load_receiver(emitter, "rdi");
    emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                        // path ptr → string-arg pair
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // path len → string-arg pair
    emitter.instruction("xor rcx, rcx");                                        // options = 0
    emitter.instruction(&format!("bt r8, {}", UserWrapperMethod::DirOpendir.slot())); // an undeclared return type arrives boxed
    emitter.instruction("jc __rt_uwod_boxed_x86");                              // the mask bit selects the boxed path
    emitter.instruction("call r11");                                            // invoke dir_opendir on the wrapper object
    emitter.instruction("jmp __rt_uwod_called_x86");                            // the declared shape needs no conversion
    emitter.label("__rt_uwod_boxed_x86");
    emitter.instruction("call r11");                                            // invoke dir_opendir; rax = owned Mixed cell
    emitter.instruction("call __rt_wrapper_unbox_int");                         // rax = the boolean, reference released
    emitter.label("__rt_uwod_called_x86");
    emitter.instruction("test rax, rax");                                       // did dir_opendir return false?
    emitter.instruction("jz __rt_uwod_fail_x86");                               // dir_opendir returned false → free obj, false

    // -- success: allocate the first free slot in _user_wrapper_handles --
    X86_OPEN_OWNERS.emit_publish_handle(emitter, "__rt_uwod_hslot_x86", "__rt_uwod_hfound_x86", "__rt_uwod_fail_x86");
    stream_tables::emit_published_wrapper_fd(emitter);
    emitter.instruction("jmp __rt_uwod_ret_x86");                               // return the synthetic directory descriptor

    emitter.label("__rt_uwod_fail_x86");
    X86_OPEN_OWNERS.emit_retire(emitter);
    emitter.label("__rt_uwod_failnoobj_x86");
    emitter.instruction("mov rax, -1");                                         // -1: matched wrapper failed → opendir() boxes false
    emitter.instruction("jmp __rt_uwod_ret_x86");                               // share the common return path

    emitter.label("__rt_uwod_none_x86");
    emitter.instruction("mov rax, -2");                                         // -2: no registered scheme matched → fall through to libc

    emitter.label("__rt_uwod_ret_x86");
    abi::emit_release_temporary_stack(emitter, DIRECTORY_OPEN_STACK);
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return fd / -1 / -2
}

/// Emits `__rt_user_wrapper_dir_readdir(fd) -> string`.
///
/// Inputs (AArch64): x0 = synthetic wrapper fd. (x86_64): rdi = fd. Output: the
/// wrapper `dir_readdir()` string in the string-result pair (x1/x2 on ARM64,
/// rax/rdx on x86_64). A missing handle/method or a zero-length result yields a
/// null pointer so `readdir()` boxes end-of-directory as `false`.
pub fn emit_user_wrapper_dir_readdir(emitter: &mut Emitter) {
    let empty = "__rt_uwrd_empty";
    let check = "__rt_uwrd_check";
    let discard = "__rt_uwrd_discard";
    let done = "__rt_uwrd_return";
    emitter.blank();
    emitter.label_global("__rt_user_wrapper_dir_readdir");
    abi::emit_frame_prologue(emitter, 16);
    super::user_wrapper::emit_string_slot_lookup(emitter, empty, UserWrapperMethod::DirReaddir);
    super::user_wrapper::emit_string_slot_call(
        emitter, UserWrapperMethod::DirReaddir, "__rt_uwrd_boxed", check,
    );
    emitter.label(check);
    let (pointer, length) = abi::string_result_regs(emitter);
    abi::emit_branch_if_zero_wide(emitter, length, discard);
    abi::emit_jump(emitter, done);
    emitter.label(discard);
    abi::emit_reg_move(emitter, abi::int_result_reg(emitter), pointer);
    abi::emit_call_label(emitter, "__rt_heap_free_safe");
    emitter.label(empty);
    super::user_wrapper::emit_empty_wrapper_string(emitter);
    emitter.label(done);
    abi::emit_frame_restore(emitter, 16);
    abi::emit_return(emitter);
}

/// Consumes the directory handle and protects its receiver through the close callback.
pub fn emit_user_wrapper_dir_closedir(emitter: &mut Emitter) {
    const OWNERS: WrapperHandleOwners = WrapperHandleOwners::new(0);
    const FRAME_BYTES: usize = WrapperHandleOwners::BYTES + 16;
    const RETIRE: &str = "__rt_uwcd_retire";
    const DONE: &str = "__rt_uwcd_done";

    emitter.blank();
    emitter.comment("--- runtime: user_wrapper_dir_closedir ---");
    emitter.label_global("__rt_user_wrapper_dir_closedir");
    abi::emit_frame_prologue(emitter, FRAME_BYTES);
    stream_tables::emit_take_wrapper_owner(emitter, DONE);
    OWNERS.emit_adopt(emitter);
    let receiver = abi::int_arg_reg_name(emitter.target, 0);
    OWNERS.emit_load_receiver(emitter, receiver);
    match emitter.target.arch {
        Arch::AArch64 => {
            emit_aarch64_method_lookup(emitter, RETIRE, UserWrapperMethod::DirClosedir);
            emitter.instruction("blr x11"); // invoke dir_closedir with the detached receiver rooted
        }
        Arch::X86_64 => {
            emit_x86_method_lookup(emitter, RETIRE, UserWrapperMethod::DirClosedir);
            emitter.instruction("call r11"); // invoke dir_closedir with the detached receiver rooted
        }
    }
    emitter.label(RETIRE);
    OWNERS.emit_retire(emitter);
    emitter.label(DONE);
    abi::emit_load_int_immediate(emitter, abi::int_result_reg(emitter), 1);
    abi::emit_frame_restore(emitter, FRAME_BYTES);
    emitter.instruction("ret"); // report a consumed directory descriptor
}

/// Emits `__rt_user_wrapper_dir_rewinddir(fd) -> bool`.
///
/// Inputs (AArch64): x0 = synthetic wrapper fd. (x86_64): rdi = fd. Invokes the
/// wrapper's `dir_rewinddir()` and returns its bool result, or 0 when the handle
/// slot is empty or the class does not implement the method.
pub fn emit_user_wrapper_dir_rewinddir(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_user_wrapper_dir_rewinddir_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: user_wrapper_dir_rewinddir ---");
    emitter.label_global("__rt_user_wrapper_dir_rewinddir");

    emitter.instruction("sub sp, sp, #16");                                     // helper frame for the wrapper dispatch
    emitter.instruction("stp x29, x30, [sp, #0]");                              // save frame pointer and return address
    emitter.instruction("mov x29, sp");                                         // establish the helper frame pointer

    // -- resolve the open wrapper instance from the synthetic fd --
    emitter.instruction("mov x9, #0x40000000");                                 // USER_WRAPPER_FD_BASE
    emitter.instruction("sub x9, x0, x9");                                      // x9 = handle slot index = fd - BASE
    stream_tables::emit_load_wrapper_owner(emitter, "x10", "x9", "x0");
    emitter.instruction("cbz x0, __rt_uwrw_false");                             // empty slot → false

    // -- resolve dir_rewinddir (vtable slot 22) for the object's class --
    elephc_memoir::values::object_storage::emit_load_class_id(emitter, "x10", "x0");
    abi::emit_symbol_address(emitter, "x11", "_user_wrapper_vtable_ptrs");
    emitter.instruction("ldr x11, [x11, x10, lsl #3]");                         // per-class user-wrapper vtable
    stream_tables::emit_load_user_wrapper_method(
        emitter,
        "x11",
        "x11",
        UserWrapperMethod::DirRewinddir,
    );
    emitter.instruction("cbz x11, __rt_uwrw_false");                            // class did not implement dir_rewinddir → false

    // -- call dir_rewinddir($this) → bool in x0 --
    emitter.instruction("blr x11");                                             // invoke dir_rewinddir on the wrapper object
    emitter.instruction("ldp x29, x30, [sp, #0]");                              // restore frame pointer and return address
    emitter.instruction("add sp, sp, #16");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return the wrapper's bool result

    emitter.label("__rt_uwrw_false");
    emitter.instruction("mov x0, #0");                                          // false when the handle or method is absent
    emitter.instruction("ldp x29, x30, [sp, #0]");                              // restore frame pointer and return address
    emitter.instruction("add sp, sp, #16");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return false
}

/// x86_64 implementation of `__rt_user_wrapper_dir_rewinddir`.
fn emit_user_wrapper_dir_rewinddir_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: user_wrapper_dir_rewinddir ---");
    emitter.label_global("__rt_user_wrapper_dir_rewinddir");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer

    // -- resolve the open wrapper instance from the synthetic fd --
    emitter.instruction("mov r9, rdi");                                         // copy the synthetic fd
    emitter.instruction("sub r9, 0x40000000");                                  // r9 = handle slot index = fd - USER_WRAPPER_FD_BASE
    stream_tables::emit_load_wrapper_owner(emitter, "r10", "r9", "rdi");
    emitter.instruction("test rdi, rdi");                                       // empty slot?
    emitter.instruction("jz __rt_uwrw_false_x86");                              // empty slot → false

    // -- resolve dir_rewinddir (vtable slot 22) for the object's class --
    elephc_memoir::values::object_storage::emit_load_class_id(emitter, "r10", "rdi");
    abi::emit_symbol_address(emitter, "r11", "_user_wrapper_vtable_ptrs");      // base of the per-class vtable pointer table
    emitter.instruction("mov r11, QWORD PTR [r11 + r10 * 8]");                  // per-class user-wrapper vtable
    stream_tables::emit_load_user_wrapper_method(
        emitter,
        "r11",
        "r11",
        UserWrapperMethod::DirRewinddir,
    );
    emitter.instruction("test r11, r11");                                       // class did not implement dir_rewinddir?
    emitter.instruction("jz __rt_uwrw_false_x86");                              // missing dir_rewinddir → false

    // -- call dir_rewinddir($this) → bool in rax --
    emitter.instruction("call r11");                                            // invoke dir_rewinddir on the wrapper object
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the wrapper's bool result

    emitter.label("__rt_uwrw_false_x86");
    emitter.instruction("xor eax, eax");                                        // false when the handle or method is absent
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return false
}

#[cfg(test)]
mod tests {
    use crate::codegen_support::emit::Emitter;
    use crate::codegen_support::platform::{Arch, Platform, Target};

    use super::*;

    /// Emits `__rt_user_wrapper_dir_readdir` for one target.
    fn emit_for(platform: Platform, arch: Arch) -> String {
        let mut emitter = Emitter::new(Target::new(platform, arch));
        emit_user_wrapper_dir_readdir(&mut emitter);
        emitter.output()
    }

    /// The boxed path uses Memoir and the raw path preserves borrowed bytes on both architectures.
    #[test]
    fn both_result_shapes_are_dispatched_on_both_architectures() {
        for (platform, arch) in [(Platform::MacOS, Arch::AArch64), (Platform::Linux, Arch::X86_64)] {
            let asm = emit_for(platform, arch);
            assert!(asm.contains(&format!("{}]", stream_tables::USER_WRAPPER_VTABLE_BOXED_MASK_OFFSET)),
                "{arch:?}: load the boxed-result mask: {asm}");
            assert!(asm.contains("__rt_uwrd_boxed:\n") && asm.contains("__rt_wrapper_unbox_string"),
                "{arch:?}: route boxed values through the shared conversion: {asm}");
            assert!(!asm.contains("__rt_mixed_free_deep"), "{arch:?}: keep the source cell intact: {asm}");
            assert!(asm.contains("__rt_str_persist") && asm.contains("__rt_heap_free_safe"),
                "{arch:?}: give the caller owned bytes and retire empty results: {asm}");
            assert!(asm.contains("__rt_uwrd_empty"), "{arch:?}: preserve end-of-directory: {asm}");
        }
    }
}
