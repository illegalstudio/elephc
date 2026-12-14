//! Purpose:
//! Releases the owned strings stored in userspace stream wrapper and filter registrations.
//!
//! Called from:
//! - Wrapper unregistration, full legacy request resets, and executable shutdown.
//!
//! Key details:
//! - A retired row is cleared before releasing either string, so reuse cannot observe stale owners.
//! - Filter registrations remain available until shutdown, after user close callbacks finish.
//! - Application orphan pruning preserves registrations across requests.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Emits registration retirement and process-shutdown cleanup for both supported architectures.
pub(crate) fn emit_stream_registry(emitter: &mut Emitter) {
    emit_retire(emitter);
    emit_cleanup(emitter);
}

/// Saves caller linkage and reserves three pointer-sized state slots.
fn prologue(emitter: &mut Emitter) {
    // -- reserve aligned state while preserving the native caller linkage --
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction("sub sp, sp, #48");                                 // reserve aligned state and caller linkage
        emitter.instruction("stp x29, x30, [sp, #32]");                         // preserve the caller frame and return address
    } else {
        emitter.instruction("push rbp");                                        // preserve the SysV caller frame pointer
        emitter.instruction("mov rbp, rsp");                                    // establish the cleanup frame pointer
        emitter.instruction("sub rsp, 32");                                     // reserve aligned state across string release calls
    }
}

/// Restores the caller linkage while retaining the integer result register.
fn epilogue(emitter: &mut Emitter) {
    // -- restore the native caller after all registration owners have retired --
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction("ldp x29, x30, [sp, #32]");                         // restore the original caller linkage
        emitter.instruction("add sp, sp, #48");                                 // release the aligned cleanup state
    } else {
        emitter.instruction("add rsp, 32");                                     // release the aligned state slots
        emitter.instruction("pop rbp");                                         // restore the SysV caller frame pointer
    }
    emitter.instruction("ret");                                                 // return to unregistration or normal shutdown
}

/// Consumes one registration row through the native integer ABI and returns PHP true.
fn emit_retire(emitter: &mut Emitter) {
    let arm = emitter.target.arch == Arch::AArch64;
    let (result, frame, scratch) = if arm { ("x0", "sp", "x9") } else { ("rax", "rsp", "r9") };
    emitter.label_global("__rt_stream_registry_retire");
    // -- retain both string owners before clearing the complete registration row --
    prologue(emitter);
    for (source, destination) in [(0, 0), (16, 8)] {
        abi::emit_load_from_address(emitter, scratch, result, source);
        abi::emit_store_to_address(emitter, scratch, frame, destination);
    }
    for offset in [0, 8, 16, 24] {
        abi::emit_store_zero_to_address(emitter, result, offset);
    }
    // -- release each transferred owner after the row no longer publishes it --
    for offset in [0, 8] {
        abi::emit_load_from_address(emitter, result, frame, offset);
        abi::emit_call_label(emitter, "__rt_heap_free_safe");
    }
    abi::emit_load_int_immediate(emitter, result, 1);
    epilogue(emitter);
}

/// Retires every remaining row once the executable can no longer enter PHP close callbacks.
///
/// The wrapper table is the GROWABLE one (`_user_wrappers_ptr` / `_user_wrappers_cap`), so it is
/// scanned through those globals and then released with its parallel flag table. The filter
/// registry is still the fixed 128-row `.bss` table. Scanning the old fixed wrapper table here
/// retired nothing: every shutdown with a user wrapper left the heap table, its flags, and the
/// persisted protocol/class names live, and `--heap-debug` reported them as a leak.
fn emit_cleanup(emitter: &mut Emitter) {
    let arm = emitter.target.arch == Arch::AArch64;
    emitter.label_global("__rt_stream_registry_cleanup");
    prologue(emitter);
    if arm {
        // -- visit every allocated row of the growable wrapper table --
        super::emit_load_table_base(emitter, "x10");
        emitter.instruction("str x10, [sp, #0]");                               // [0] = wrapper table base
        emitter.instruction("cbz x10, __rt_stream_registry_wrappers_free");     // nothing registered, but the handle table may still be allocated
        super::emit_load_table_cap(emitter, "x11");
        emitter.instruction("str x11, [sp, #8]");                               // [8] = allocated slot count
        emitter.instruction("str xzr, [sp, #16]");                              // [16] = slot cursor
        emitter.label("__rt_stream_registry_wrapper_scan");
        emitter.instruction("ldr x10, [sp, #16]");                              // load the field
        emitter.instruction("ldr x11, [sp, #8]");                               // load the field
        emitter.instruction("cmp x10, x11");                                    // scanned every allocated slot?
        emitter.instruction("b.ge __rt_stream_registry_wrappers_free");         // branch to __rt_stream_registry_wrappers_free
        emitter.instruction("lsl x12, x10, #5");                                // slot offset = index * 32
        emitter.instruction("ldr x13, [sp, #0]");                               // load the field
        emitter.instruction("add x12, x13, x12");                               // slot base
        emitter.instruction("ldr x14, [x12]");                                  // stored protocol pointer
        emitter.instruction("cbz x14, __rt_stream_registry_wrapper_next");      // vacant row
        emitter.instruction("mov x0, x12");                                     // retire this row's owned names
        abi::emit_call_label(emitter, "__rt_stream_registry_retire");
        emitter.label("__rt_stream_registry_wrapper_next");
        emitter.instruction("ldr x10, [sp, #16]");                              // load the field
        emitter.instruction("add x10, x10, #1");                                // compute the address or sum
        emitter.instruction("str x10, [sp, #16]");                              // advance the slot cursor
        emitter.instruction("b __rt_stream_registry_wrapper_scan");             // branch to __rt_stream_registry_wrapper_scan
        emitter.label("__rt_stream_registry_wrappers_free");
        emitter.instruction("ldr x0, [sp, #0]");                                // the now-empty wrapper table
        emitter.instruction("cbz x0, __rt_stream_registry_flags_free");         // never registered: keep freeing the parallel tables
        abi::emit_call_label(emitter, "__rt_heap_free");
        emitter.label("__rt_stream_registry_flags_free");
        abi::emit_symbol_address(emitter, "x9", "_user_wrappers_ptr");
        emitter.instruction("str xzr, [x9]");                                   // unpublish before the next registration
        abi::emit_symbol_address(emitter, "x9", "_user_wrappers_cap");
        emitter.instruction("str xzr, [x9]");                                   // move the value
        abi::emit_symbol_address(emitter, "x9", "_user_wrapper_flags_ptr");
        emitter.instruction("ldr x0, [x9]");                                    // the parallel definition-flag table
        emitter.instruction("str xzr, [x9]");                                   // move the value
        abi::emit_call_label(emitter, "__rt_heap_free_safe");                  // release it when it was ever allocated
        abi::emit_symbol_address(emitter, "x9", "_user_wrapper_handles_ptr");
        emitter.instruction("ldr x0, [x9]");                                    // the open-stream handle table
        emitter.instruction("str xzr, [x9]");                                   // unpublish it for the final teardown
        abi::emit_call_label(emitter, "__rt_heap_free_safe");
        abi::emit_symbol_address(emitter, "x9", "_user_wrapper_handles_cap");
        emitter.instruction("str xzr, [x9]");                                   // no capacity remains
        emitter.label("__rt_stream_registry_wrappers_done");
        // -- visit the fixed 128-row filter registry --
        abi::emit_symbol_address(emitter, "x10", "_user_filter_registry");
        emitter.instruction("str x10, [sp, #0]");                               // [0] = current filter row
        emitter.instruction("mov x11, #128");                                   // move the value
        emitter.instruction("str x11, [sp, #8]");                               // [8] = remaining rows
        emitter.label("__rt_stream_registry_filter_scan");
        emitter.instruction("ldr x10, [sp, #0]");                               // load the field
        emitter.instruction("ldr x9, [x10]");                                   // stored filter name
        emitter.instruction("cbz x9, __rt_stream_registry_filter_next");        // vacant row
        emitter.instruction("mov x0, x10");                                     // retire this row's owned names
        abi::emit_call_label(emitter, "__rt_stream_registry_retire");
        emitter.label("__rt_stream_registry_filter_next");
        emitter.instruction("ldr x10, [sp, #0]");                               // load the field
        emitter.instruction("add x10, x10, #32");                               // advance by one four-word row
        emitter.instruction("str x10, [sp, #0]");                               // move the value
        emitter.instruction("ldr x11, [sp, #8]");                               // load the field
        emitter.instruction("sub x11, x11, #1");                                // consume one row
        emitter.instruction("str x11, [sp, #8]");                               // move the value
        emitter.instruction("cbnz x11, __rt_stream_registry_filter_scan");      // branch when the value is non-zero
    } else {
        super::emit_load_table_base(emitter, "r10");
        emitter.instruction("mov QWORD PTR [rbp - 8], r10");                    // [rbp-8] = wrapper table base
        emitter.instruction("test r10, r10");                                   // test the flag or mask
        emitter.instruction("jz __rt_stream_registry_wrappers_free_x86");       // nothing registered, but the handle table may still be allocated
        super::emit_load_table_cap(emitter, "r11");
        emitter.instruction("mov QWORD PTR [rbp - 16], r11");                   // [rbp-16] = allocated slot count
        emitter.instruction("mov QWORD PTR [rbp - 24], 0");                     // [rbp-24] = slot cursor
        emitter.label("__rt_stream_registry_wrapper_scan_x86");
        emitter.instruction("mov r9, QWORD PTR [rbp - 24]");                    // move the value
        emitter.instruction("cmp r9, QWORD PTR [rbp - 16]");                    // scanned every allocated slot?
        emitter.instruction("jge __rt_stream_registry_wrappers_free_x86");      // branch to __rt_stream_registry_wrappers_free_x86
        emitter.instruction("mov r10, r9");                                     // move the value
        emitter.instruction("shl r10, 5");                                      // slot offset = index * 32
        emitter.instruction("add r10, QWORD PTR [rbp - 8]");                    // slot base
        emitter.instruction("mov rax, QWORD PTR [r10]");                        // stored protocol pointer
        emitter.instruction("test rax, rax");                                   // test the flag or mask
        emitter.instruction("jz __rt_stream_registry_wrapper_next_x86");        // vacant row
        emitter.instruction("mov rdi, r10");                                    // retire this row's owned names
        abi::emit_call_label(emitter, "__rt_stream_registry_retire");
        emitter.label("__rt_stream_registry_wrapper_next_x86");
        emitter.instruction("inc QWORD PTR [rbp - 24]");                        // advance the slot cursor
        emitter.instruction("jmp __rt_stream_registry_wrapper_scan_x86");       // branch to __rt_stream_registry_wrapper_scan_x86
        emitter.label("__rt_stream_registry_wrappers_free_x86");
        emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                    // the now-empty wrapper table
        emitter.instruction("test rax, rax");                                   // never registered: keep freeing the parallel tables
        emitter.instruction("jz __rt_stream_registry_flags_free_x86");          // keep freeing the parallel tables
        abi::emit_call_label(emitter, "__rt_heap_free");
        emitter.label("__rt_stream_registry_flags_free_x86");
        abi::emit_symbol_address(emitter, "r9", "_user_wrappers_ptr");
        emitter.instruction("mov QWORD PTR [r9], 0");                           // unpublish before the next registration
        abi::emit_symbol_address(emitter, "r9", "_user_wrappers_cap");
        emitter.instruction("mov QWORD PTR [r9], 0");                           // move the value
        abi::emit_symbol_address(emitter, "r9", "_user_wrapper_flags_ptr");
        emitter.instruction("mov rax, QWORD PTR [r9]");                         // the parallel definition-flag table
        emitter.instruction("mov QWORD PTR [r9], 0");                           // move the value
        abi::emit_call_label(emitter, "__rt_heap_free_safe");                  // release it when it was ever allocated
        abi::emit_symbol_address(emitter, "r9", "_user_wrapper_handles_ptr");
        emitter.instruction("mov rax, QWORD PTR [r9]");                         // the open-stream handle table
        emitter.instruction("mov QWORD PTR [r9], 0");                           // unpublish it for the final teardown
        abi::emit_call_label(emitter, "__rt_heap_free_safe");
        abi::emit_symbol_address(emitter, "r9", "_user_wrapper_handles_cap");
        emitter.instruction("mov QWORD PTR [r9], 0");                           // no capacity remains
        emitter.label("__rt_stream_registry_wrappers_done_x86");
        abi::emit_symbol_address(emitter, "r10", "_user_filter_registry");
        emitter.instruction("mov QWORD PTR [rbp - 8], r10");                    // [rbp-8] = current filter row
        emitter.instruction("mov QWORD PTR [rbp - 16], 128");                   // [rbp-16] = remaining rows
        emitter.label("__rt_stream_registry_filter_scan_x86");
        emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                    // move the value
        emitter.instruction("mov rax, QWORD PTR [r10]");                        // stored filter name
        emitter.instruction("test rax, rax");                                   // test the flag or mask
        emitter.instruction("jz __rt_stream_registry_filter_next_x86");         // vacant row
        emitter.instruction("mov rdi, r10");                                    // retire this row's owned names
        abi::emit_call_label(emitter, "__rt_stream_registry_retire");
        emitter.label("__rt_stream_registry_filter_next_x86");
        emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                    // move the value
        emitter.instruction("add r10, 32");                                     // advance by one four-word row
        emitter.instruction("mov QWORD PTR [rbp - 8], r10");                    // move the value
        emitter.instruction("dec QWORD PTR [rbp - 16]");                        // consume one row
        emitter.instruction("jnz __rt_stream_registry_filter_scan_x86");        // branch to __rt_stream_registry_filter_scan_x86
    }
    // The user-filter staging block outlives dispatches on purpose; shutdown is where its
    // high-water heap block (if any) is released.
    abi::emit_call_label(emitter, "__rt_stream_filter_out_release");
    epilogue(emitter);
}

/// Every target retires both registries, then releases the growable wrapper tables.
///
/// The wrapper table is heap-backed (`_user_wrappers_ptr` + its parallel flags table), so the
/// cleanup must scan it through the globals AND release both blocks; the filter registry stays
/// the fixed 128-row `.bss` table. Each table calls the shared row retirement, which releases the
/// two persisted names with `__rt_heap_free_safe`; the flags table and the open-stream handle
/// table are the third and fourth such releases.
#[test]
fn stream_registration_shutdown_retires_owned_names_on_all_targets() {
    use crate::codegen_support::platform::Target;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let mut emitter = Emitter::new(Target::parse(name).unwrap());
        emit_stream_registry(&mut emitter);
        let assembly = emitter.output();
        assert!(assembly.contains("_user_wrappers_ptr"), "{name}: growable wrapper table");
        assert!(assembly.contains("_user_wrapper_flags_ptr"), "{name}: wrapper flag table");
        assert!(assembly.contains("_user_filter_registry"), "{name}: filter names");
        assert_eq!(
            assembly.matches("__rt_heap_free_safe").count(),
            4,
            "{name}: two names per retired row, the flag table and the handle table"
        );
        assert_eq!(assembly.lines().filter(|line| {
            let line = line.trim_start();
            (line.starts_with("bl ") || line.starts_with("call "))
                && line.contains("__rt_stream_registry_retire")
        }).count(), 2, "{name}: both tables call shared retirement");
        let clear = if name == "linux-x86_64" { "mov QWORD PTR [rax + 24], 0" } else { "str xzr, [x0, #24]" };
        assert!(assembly.find(clear).unwrap() < assembly.find("__rt_heap_free_safe").unwrap(), "{name}: retire before free");
    }
}
