//! Purpose:
//! Transfers user-filter params and instance owners safely through attachment callbacks.
//!
//! Called from:
//! - Stream-filter attach lowering through the shared I/O runtime emitter.
//!
//! Key details:
//! - Params and the new instance have independent exceptional owners until publication.
//! - The params property publishes its replacement before its previous default is retired.
//! - Each selected direction owns its instance; lifecycle cleanup deduplicates callbacks.

use elephc_memoir::buffers::{stream_tables, user_filter_owners};

use crate::codegen_support::{emit::Emitter, platform::Arch};
use crate::codegen_support::fd_tables::{self, FdTable};

/// `__rt_stream_filter_attach_user`: end-to-end attach helper for a user
/// filter. Resolves the filter name into an id, instantiates the
/// associated class via `__rt_new_by_name`, caches the instance in
/// `_user_filter_instances[fd*2 + dir]`, and records the id byte in
/// `_stream_read_filters[fd]` / `_stream_write_filters[fd]` according to
/// the requested mode (STREAM_FILTER_READ=1, WRITE=2, ALL=3).
///
/// Input:  AArch64 x0=fd x1=name_ptr x2=name_len x3=mode x4=params_mixed.
///         x86_64  rdi=fd rsi=name_ptr rdx=name_len rcx=mode r8=params_mixed.
/// Output: 1 on success, 0 on unknown filter name or instantiation
///         failure. Provisional roots are published before onCreate: refusal
///         rolls them back, while a throw leaves them owned until stream close.
pub fn emit_stream_filter_attach_user(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_stream_filter_attach_user_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: stream_filter_attach_user ---");
    emitter.label_global("__rt_stream_filter_attach_user");

    // Frame (128 bytes):
    //   [sp, #0]  fd
    //   [sp, #8]  mode
    //   [sp, #16] params Mixed*
    //   [sp, #24] resolved id
    //   [sp, #32] obj_ptr stash (success path only)
    //   [sp, #48..80] params owner guard
    //   [sp, #80..112] object owner guard
    //   [sp, #112] saved x29
    //   [sp, #120] saved x30
    emitter.instruction("sub sp, sp, #128");                                    // helper frame
    emitter.instruction("stp x29, x30, [sp, #112]");                            // save frame pointer and return address
    emitter.instruction("add x29, sp, #112");                                   // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save fd
    emitter.instruction("str x3, [sp, #8]");                                    // save mode
    emitter.instruction("str x4, [sp, #16]");                                   // save boxed filter params
    // -- wrapper/phar descriptors have no per-fd instance entry: fail before instantiating --
    emitter.instruction(&format!("mov x9, #{}", fd_tables::MAX_FD));            // first synthetic (wrapper) descriptor number
    emitter.instruction("cmp x0, x9");                                          // negative or synthetic descriptor (unsigned compare)?
    emitter.instruction("b.hs __rt_sfau_fail_release_params");                  // fail (releasing params) instead of leaking the instance

    // -- resolve filter name → id --
    emitter.instruction("mov x0, x1");                                          // move name_ptr into the resolver's first arg
    emitter.instruction("mov x1, x2");                                          // move name_len into the resolver's second arg
    emitter.instruction("bl __rt_resolve_user_filter_id");                      // x0 = id (>=128) or 0
    emitter.instruction("cbz x0, __rt_sfau_fail_release_params");               // unknown filter name → fail and release params
    emitter.instruction("str x0, [sp, #24]");                                   // save the resolved id across __rt_new_by_name

    // -- protect transferred params while instantiation can enter PHP --
    user_filter_owners::emit_guard_params(emitter);
    emitter.instruction("ldr x0, [sp, #24]");                                   // restore the resolved filter id

    // -- look up class_name in the registry slot --
    emitter.instruction("sub x9, x0, #128");                                    // slot_index = id - USER_FILTER_ID_BASE
    stream_tables::emit_registration_entry_address(stream_tables::USER_FILTER_REGISTRY, emitter, "x10", "x9", "x10");
    stream_tables::emit_load_registration_field(emitter, "x1", "x10", stream_tables::RegistrationField::ClassPointer);
    stream_tables::emit_load_registration_field(emitter, "x2", "x10", stream_tables::RegistrationField::ClassLength);
    emitter.instruction("bl __rt_new_by_name");                                 // x0 = obj or 0
    emitter.instruction("cbz x0, __rt_sfau_fail_guarded_params");               // class missing → fail and release params
    user_filter_owners::emit_guard_receiver(emitter);

    // -- seed php_user_filter::$params before onCreate() observes $this --
    elephc_memoir::values::object_storage::emit_load_class_id(emitter, "x6", "x0");
    abi::emit_symbol_address(emitter, "x7", "_user_filter_vtable_ptrs");
    emitter.instruction("ldr x7, [x7, x6, lsl #3]");                            // per-class user-filter vtable
    stream_tables::emit_load_user_filter_vtable_field(
        emitter,
        "x9",
        "x7",
        stream_tables::UserFilterVtableField::ParamsOffset,
    );
    user_filter_owners::emit_publish_params_property(emitter, "x9");

    // -- reserve every selected fd slot while Memoir still guards the receiver --
    emitter.instruction("ldr x4, [sp, #0]");                                    // reload the descriptor for the owner pair
    fd_tables::emit_reserve_user_filter_instance(emitter, "x4", "x10");
    emitter.instruction("ldr x5, [sp, #8]");                                    // reload the selected directions
    emitter.instruction("tst x5, #1");                                          // does the read direction need a byte slot?
    emitter.instruction("b.eq __rt_sfau_read_reserved");                        // skip the unselected read table
    emitter.instruction("ldr x4, [sp, #0]");                                    // reload the descriptor after table growth
    fd_tables::emit_reserve_fd_byte(emitter, FdTable::ReadFilters, "x4", "x10");
    emitter.label("__rt_sfau_read_reserved");
    emitter.instruction("ldr x5, [sp, #8]");                                    // reload the selected directions
    emitter.instruction("tst x5, #2");                                          // does the write direction need a byte slot?
    emitter.instruction("b.eq __rt_sfau_write_reserved");                       // skip the unselected write table
    emitter.instruction("ldr x4, [sp, #0]");                                    // reload the descriptor after table growth
    fd_tables::emit_reserve_fd_byte(emitter, FdTable::WriteFilters, "x4", "x10");
    emitter.label("__rt_sfau_write_reserved");

    // -- transfer one owner per published direction before onCreate can throw --
    user_filter_owners::emit_prepare_direction_owners(emitter);

    // -- record state per direction bit --
    emitter.instruction("ldr x4, [sp, #0]");                                    // reload fd
    emitter.instruction("ldr x5, [sp, #8]");                                    // reload mode
    emitter.instruction("ldr x6, [sp, #24]");                                   // reload resolved id (u8 in the low byte)


    // mode & 1 → read direction
    emitter.instruction("tst x5, #1");                                          // STREAM_FILTER_READ bit set?
    emitter.instruction("b.eq __rt_sfau_skip_read");                            // skip read-direction state otherwise
    fd_tables::emit_publish_user_filter_instance(
        emitter,
        "x4",
        fd_tables::UserFilterDirection::Read,
        "x0",
        "x10",
    );
    fd_tables::emit_publish_fd_byte(emitter, FdTable::ReadFilters, "x4", "w6", "x12");
    emitter.label("__rt_sfau_skip_read");

    // mode & 2 → write direction
    emitter.instruction("tst x5, #2");                                          // STREAM_FILTER_WRITE bit set?
    emitter.instruction("b.eq __rt_sfau_skip_write");                           // skip write-direction state otherwise
    fd_tables::emit_publish_user_filter_instance(
        emitter,
        "x4",
        fd_tables::UserFilterDirection::Write,
        "x0",
        "x10",
    );
    fd_tables::emit_publish_fd_byte(emitter, FdTable::WriteFilters, "x4", "w6", "x12");
    emitter.label("__rt_sfau_skip_write");

    // -- onCreate() lifecycle hook (vtable slot 1). When present, the
    //    user's filter class can refuse the attach by returning false.
    //    If the method is absent in the vtable, the slot is null and we
    //    fall through. --
    elephc_memoir::values::object_storage::emit_load_class_id(emitter, "x6", "x0");
    abi::emit_symbol_address(emitter, "x7", "_user_filter_vtable_ptrs");
    emitter.instruction("ldr x7, [x7, x6, lsl #3]");                            // per-class user-filter vtable
    stream_tables::emit_load_user_filter_vtable_field(
        emitter,
        "x8",
        "x7",
        stream_tables::UserFilterVtableField::OnCreate,
    );
    emitter.instruction("cbz x8, __rt_sfau_oncreate_skip");                     // method absent → skip the hook
    emitter.instruction("blr x8");                                              // call onCreate($this) → x0 = bool
    emitter.instruction("cbnz x0, __rt_sfau_oncreate_skip");                    // truthy result → proceed with the attach
    // onCreate returning false rolls back the provisional roots without onClose.
    emitter.instruction("ldr x0, [sp, #0]");                                    // recover the descriptor whose provisional attach was refused
    emitter.instruction("ldr x1, [sp, #32]");                                   // remove only slots belonging to the rejected object
    emitter.instruction("bl __rt_user_filter_reject_fd");                       // retire its owners without invoking onClose
    emitter.instruction("b __rt_sfau_fail");                                    // continue at target label
    emitter.label("__rt_sfau_oncreate_skip");
    emitter.instruction("mov x0, #1");                                          // success
    emitter.instruction("ldp x29, x30, [sp, #112]");                            // restore frame pointer and return address
    emitter.instruction("add sp, sp, #128");                                    // release the helper frame
    emitter.instruction("ret");                                                 // return to the caller

    emitter.label("__rt_sfau_fail_guarded_params");
    user_filter_owners::emit_detach_params(emitter);
    emitter.label("__rt_sfau_fail_release_params");
    user_filter_owners::emit_retire_params(emitter);
    emitter.label("__rt_sfau_fail");
    emitter.instruction("mov x0, #0");                                          // failure: unknown name or instantiation failed
    emitter.instruction("ldp x29, x30, [sp, #112]");                            // restore frame pointer and return address
    emitter.instruction("add sp, sp, #128");                                    // release the helper frame
    emitter.instruction("ret");                                                 // return to the caller
}

/// Emits the Linux x86_64 stream runtime helper for stream filter attach user.
fn emit_stream_filter_attach_user_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stream_filter_attach_user ---");
    emitter.label_global("__rt_stream_filter_attach_user");

    // rbp-relative frame:
    //   [rbp - 8]  fd
    //   [rbp - 16] mode
    //   [rbp - 24] params Mixed*
    //   [rbp - 32] resolved id
    //   [rbp - 40] obj_ptr stash
    //   [rbp - 80..-48] params guard, [rbp - 112..-80] object guard
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 112");                                        // helper frame
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save fd
    emitter.instruction("mov QWORD PTR [rbp - 16], rcx");                       // save mode
    emitter.instruction("mov QWORD PTR [rbp - 24], r8");                        // save boxed filter params
    // -- wrapper/phar descriptors have no per-fd instance entry: fail before instantiating --
    emitter.instruction(&format!("cmp rdi, {}", fd_tables::MAX_FD));            // negative or synthetic descriptor (unsigned compare)?
    emitter.instruction("jae __rt_sfau_fail_release_params_x86");               // fail (releasing params) instead of leaking the instance

    // -- resolve filter name → id --
    emitter.instruction("mov rdi, rsi");                                        // move name_ptr into the resolver's first arg
    emitter.instruction("mov rsi, rdx");                                        // move name_len into the resolver's second arg
    emitter.instruction("call __rt_resolve_user_filter_id");                    // rax = id or 0
    emitter.instruction("test rax, rax");                                       // unknown filter name?
    emitter.instruction("jz __rt_sfau_fail_release_params_x86");                // fail and release params without touching state
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // save resolved id

    // -- protect transferred params across filter construction --
    user_filter_owners::emit_guard_params(emitter);
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // restore the resolved filter id

    // -- look up class_name in the registry slot --
    emitter.instruction("mov r9, rax");                                         // copy id into a scratch register
    emitter.instruction("sub r9, 128");                                         // slot_index = id - USER_FILTER_ID_BASE
    stream_tables::emit_registration_entry_address(stream_tables::USER_FILTER_REGISTRY, emitter, "r10", "r9", "r11");
    stream_tables::emit_load_registration_field(emitter, "rax", "r10", stream_tables::RegistrationField::ClassPointer);
    stream_tables::emit_load_registration_field(emitter, "rdx", "r10", stream_tables::RegistrationField::ClassLength);
    emitter.instruction("call __rt_new_by_name");                               // rax = obj or 0
    emitter.instruction("test rax, rax");                                       // class missing?
    emitter.instruction("jz __rt_sfau_fail_guarded_params_x86");                // fail and release guarded params without touching state
    user_filter_owners::emit_guard_receiver(emitter);

    // -- seed php_user_filter::$params before onCreate() observes $this --
    elephc_memoir::values::object_storage::emit_load_class_id(emitter, "r10", "rax");
    abi::emit_symbol_address(emitter, "r11", "_user_filter_vtable_ptrs");       // load runtime data address
    emitter.instruction("mov r11, QWORD PTR [r11 + r10 * 8]");                  // per-class user-filter vtable
    stream_tables::emit_load_user_filter_vtable_field(
        emitter,
        "r9",
        "r11",
        stream_tables::UserFilterVtableField::ParamsOffset,
    );
    user_filter_owners::emit_publish_params_property(emitter, "r9");

    // -- reserve every selected fd slot while Memoir still guards the receiver --
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the descriptor for the owner pair
    fd_tables::emit_reserve_user_filter_instance(emitter, "rdi", "r10");
    emitter.instruction("test QWORD PTR [rbp - 16], 1");                        // does the read direction need a byte slot?
    emitter.instruction("jz __rt_sfau_read_reserved_x86");                      // skip the unselected read table
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the descriptor after table growth
    fd_tables::emit_reserve_fd_byte(emitter, FdTable::ReadFilters, "rdi", "r10");
    emitter.label("__rt_sfau_read_reserved_x86");
    emitter.instruction("test QWORD PTR [rbp - 16], 2");                        // does the write direction need a byte slot?
    emitter.instruction("jz __rt_sfau_write_reserved_x86");                     // skip the unselected write table
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the descriptor after table growth
    fd_tables::emit_reserve_fd_byte(emitter, FdTable::WriteFilters, "rdi", "r10");
    emitter.label("__rt_sfau_write_reserved_x86");

    // -- give each selected direction an independent owner before invoking onCreate --
    user_filter_owners::emit_prepare_direction_owners(emitter);

    // -- record state per direction bit --
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload fd
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // reload mode
    emitter.instruction("mov rdx, QWORD PTR [rbp - 32]");                       // reload resolved id (u8 in the low byte)


    // mode & 1 → read direction
    emitter.instruction("test rsi, 1");                                         // STREAM_FILTER_READ bit set?
    emitter.instruction("jz __rt_sfau_skip_read_x86");                          // skip read-direction state otherwise
    fd_tables::emit_publish_user_filter_instance(
        emitter,
        "rdi",
        fd_tables::UserFilterDirection::Read,
        "rax",
        "r10",
    );
    fd_tables::emit_publish_fd_byte(emitter, FdTable::ReadFilters, "rdi", "dl", "r11");
    emitter.label("__rt_sfau_skip_read_x86");

    // mode & 2 → write direction
    emitter.instruction("test rsi, 2");                                         // STREAM_FILTER_WRITE bit set?
    emitter.instruction("jz __rt_sfau_skip_write_x86");                         // skip write-direction state otherwise
    fd_tables::emit_publish_user_filter_instance(
        emitter,
        "rdi",
        fd_tables::UserFilterDirection::Write,
        "rax",
        "r10",
    );
    fd_tables::emit_publish_fd_byte(emitter, FdTable::WriteFilters, "rdi", "dl", "r11");
    emitter.label("__rt_sfau_skip_write_x86");

    // -- onCreate() lifecycle hook (vtable slot 1) , see ARM64 path. --
    elephc_memoir::values::object_storage::emit_load_class_id(emitter, "r10", "rax");
    abi::emit_symbol_address(emitter, "r11", "_user_filter_vtable_ptrs");       // load runtime data address
    emitter.instruction("mov r11, QWORD PTR [r11 + r10 * 8]");                  // per-class user-filter vtable
    stream_tables::emit_load_user_filter_vtable_field(
        emitter,
        "r11",
        "r11",
        stream_tables::UserFilterVtableField::OnCreate,
    );
    emitter.instruction("test r11, r11");                                       // check whether the runtime value is zero
    emitter.instruction("jz __rt_sfau_oncreate_skip_x86");                      // method absent → skip the hook
    emitter.instruction("mov rdi, rax");                                        // $this in SysV first arg
    emitter.instruction("call r11");                                            // call onCreate($this) → rax = bool
    emitter.instruction("test rax, rax");                                       // check whether the runtime value is zero
    emitter.instruction("jnz __rt_sfau_oncreate_skip_x86");                     // truthy result → proceed
    // A refusal rolls back this provisional attach without onClose.
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // recover the descriptor with the provisional attach
    emitter.instruction("mov rsi, QWORD PTR [rbp - 40]");                       // identify exactly the rejected object
    emitter.instruction("call __rt_user_filter_reject_fd");                     // consume its roots without running onClose
    emitter.instruction("jmp __rt_sfau_fail_x86");                              // continue at target label
    emitter.label("__rt_sfau_oncreate_skip_x86");
    emitter.instruction("mov eax, 1");                                          // success
    emitter.instruction("add rsp, 112");                                        // release the helper frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to the caller

    emitter.label("__rt_sfau_fail_guarded_params_x86");
    user_filter_owners::emit_detach_params(emitter);
    emitter.label("__rt_sfau_fail_release_params_x86");
    user_filter_owners::emit_retire_params(emitter);
    emitter.label("__rt_sfau_fail_x86");
    emitter.instruction("xor eax, eax");                                        // failure
    emitter.instruction("add rsp, 112");                                        // release the helper frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to the caller
}
