//! Purpose:
//! Exposes user-wrapper class metadata and stream-stat diagnostics through narrow C ABI queries.
//!
//! Called from:
//! - The fileinfo runtime emitter and its prelude after filter creation, before fstat.
//!
//! Key details:
//! - Resolves PHP resource IDs through the existing bounded resource-ID registry.
//! - Reads immutable class-name spans without assuming a trailing NUL byte.
//! - Invokes no PHP callbacks and changes no stream or resource-ID state.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};
use crate::codegen_support::runtime::resources::layout::{SLOT_STATE_PTR_OFFSET, STREAM_FD_OFFSET};

/// Emits the missing-method metadata probe and explicit pointer/length class-name accessors.
pub(super) fn emit_fileinfo_stat(emitter: &mut Emitter) {
    emit_close_mode(emitter);
    emit_exception_warning(emitter);
    for (name, missing_stat) in [("elephc_runtime_stream_missing_stat_class", true), ("elephc_runtime_stream_class", false)] {
        let name = emitter.target.extern_symbol(name);
        emitter.label_global(&name);
        match emitter.target.arch {
            Arch::AArch64 => emit_aarch64_probe(emitter, missing_stat),
            Arch::X86_64 => emit_x86_probe(emitter, missing_stat),
        }
    }
    for (name, offset) in [("elephc_runtime_stream_stat_name", 0), ("elephc_runtime_stream_stat_name_length", 8)] {
        // -- expose immutable class-name metadata through leaf C ABI accessors --
        let symbol = emitter.target.extern_symbol(name);
        emitter.label_global(&symbol);
        match emitter.target.arch {
            Arch::AArch64 => emitter.instruction(&format!("ldr x0, [x0, #{offset}]")), // borrow the requested immutable class-name metadata word
            Arch::X86_64 => emitter.instruction(&format!("mov rax, QWORD PTR [rdi + {offset}]")), // borrow the requested immutable class-name metadata word
        }
        emitter.instruction("ret");                                             // return the metadata word through the target C ABI
    }
}

/// Reports an exception-time warning only when PHP has no registered error handler.
fn emit_exception_warning(emitter: &mut Emitter) {
    let arm = emitter.target.arch == Arch::AArch64;
    let (arg, ret, frame, scratch) = if arm { ("x0", "x0", "sp", "x14") } else { ("rdi", "rax", "rsp", "r11") };
    let name = emitter.target.extern_symbol("elephc_runtime_stream_exception_warning");
    emitter.label_global(&name);
    // -- select default reporting only when no matching PHP handler suppresses it --
    abi::emit_load_symbol_to_reg(emitter, scratch, "_php_error_handler_callable", 0);
    emitter.instruction(if arm { "cmp x14, #0" } else { "test r11, r11" });     // a registered handler cannot run with a pending exception
    emitter.instruction(if arm { "b.eq __rt_finfo_exception_warning_report" } else { "jz __rt_finfo_exception_warning_report" }); // no handler means ordinary default reporting
    abi::emit_load_symbol_to_reg(emitter, scratch, "_php_error_handler_mask", 0);
    emitter.instruction(if arm { "tst x14, #2" } else { "test r11, 2" });       // only a matching E_WARNING handler suppresses the exception-time diagnostic
    emitter.instruction(if arm { "b.ne __rt_finfo_exception_warning_done" } else { "jnz __rt_finfo_exception_warning_done" }); // PHP cannot enter the matching handler while an exception is pending
    emitter.label("__rt_finfo_exception_warning_report");
    // -- emit the default warning while preserving the original pending exception --
    if arm {
        emitter.instruction("sub sp, sp, #48");                                 // reserve the warning inputs and caller linkage
        emitter.instruction("stp x29, x30, [sp, #32]");                         // preserve the caller frame and return address
    } else {
        emitter.instruction("push rbp");                                        // preserve the SysV caller frame
        emitter.instruction("mov rbp, rsp");                                    // establish the warning frame pointer
        emitter.instruction("sub rsp, 32");                                     // keep libc and warning calls aligned
    }
    abi::emit_store_to_address(emitter, arg, frame, 0);
    abi::emit_load_from_address(emitter, arg, frame, 0);
    emitter.bl_c("strlen");
    abi::emit_store_to_address(emitter, ret, frame, 16);
    abi::emit_load_from_address(emitter, if arm { "x1" } else { "rdi" }, frame, 0);
    abi::emit_load_from_address(emitter, if arm { "x2" } else { "rsi" }, frame, 16);
    emitter.instruction(if arm { "bl __rt_diag_warning" } else { "call __rt_diag_warning" }); // preserve default reporting without invoking PHP during a pending exception
    if arm {
        emitter.instruction("ldp x29, x30, [sp, #32]");                         // restore the caller linkage after native reporting
        emitter.instruction("add sp, sp, #48");                                 // release the complete warning frame
    } else {
        emitter.instruction("add rsp, 32");                                     // release the aligned warning inputs
        emitter.instruction("pop rbp");                                         // restore the SysV caller frame
    }
    emitter.label("__rt_finfo_exception_warning_done");
    emitter.instruction("ret");                                                 // leave the original PHP exception available to its caller
}

/// Queries or replaces the native-extension close mode, returning its prior state.
fn emit_close_mode(emitter: &mut Emitter) {
    let name = emitter.target.extern_symbol("elephc_runtime_stream_close_mode");
    emitter.label_global(&name);
    // -- query or replace the close mode without losing its previous value --
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(emitter, "x14", "_stream_close_silent", 0);
            emitter.instruction("tbnz x0, #63, __rt_finfo_close_mode_return");  // a negative mode only queries the current state
            abi::emit_store_reg_to_symbol(emitter, "x0", "_stream_close_silent", 0);
            emitter.label("__rt_finfo_close_mode_return");
            emitter.instruction("mov x0, x14");                                 // return the previous mode without the store helper's x9 scratch
        }
        Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(emitter, "rax", "_stream_close_silent", 0);
            emitter.instruction("test rdi, rdi");                               // a negative mode only queries the current state
            emitter.instruction("js __rt_finfo_close_mode_return");             // leave the mode unchanged for a query
            abi::emit_store_reg_to_symbol(emitter, "rdi", "_stream_close_silent", 0);
            emitter.label("__rt_finfo_close_mode_return");
        }
    }
    emitter.instruction("ret");                                                 // return the previous mode through the target C ABI
}

/// Resolves the display id to its authoritative registry slot, then derives wrapper metadata.
///
/// The `_resource_id_*` compatibility map carries legacy payloads only; registry-owned streams
/// store their displayed id in the registry slot, so the probe asks the registry first and then
/// reads the wrapper descriptor from the stream state.
fn emit_aarch64_probe(emitter: &mut Emitter, missing_stat: bool) {
    let suffix = if missing_stat { "stat" } else { "class" };
    let empty = format!("__rt_finfo_{suffix}_empty");
    emitter.instruction("str x30, [sp, #-16]!");                                // preserve caller linkage across registry lookup
    abi::emit_call_label(emitter, "__rt_resource_lookup_php_id");
    emitter.instruction(&format!("cbz x0, {empty}"));                           // no live stream carries this displayed id
    emitter.instruction(&format!(
        "ldr x0, [x0, #{}]",
        SLOT_STATE_PTR_OFFSET
    ));                                                                         // read the stream state behind the slot
    emitter.instruction(&format!("cbz x0, {empty}"));                           // a closed slot owns no wrapper state
    emitter.instruction(&format!(
        "ldr x12, [x0, #{}]",
        STREAM_FD_OFFSET
    ));                                                                         // read the backend descriptor
    emitter.instruction("mov x0, #0x4000");                                     // low 16 bits of USER_WRAPPER_FD_BASE
    emitter.instruction("lsl x0, x0, #16");                                     // form the synthetic wrapper base 0x40000000
    emitter.instruction("sub x12, x12, x0");                                    // convert a wrapper descriptor into its handle-table index
    abi::emit_load_symbol_to_reg(emitter, "x13", "_user_wrapper_handles_cap", 0);
    emitter.instruction("cmp x12, x13");                                        // reject non-wrapper payloads and out-of-range slots
    emitter.instruction(&format!("b.hs {empty}"));                              // unsigned comparison also rejects descriptors below the base
    abi::emit_symbol_address(emitter, "x13", "_user_wrapper_handles_ptr");
    emitter.instruction("ldr x13, [x13]");                                      // the growable wrapper-handle table
    emitter.instruction(&format!("cbz x13, {empty}"));                          // no wrapper has ever been opened
    emitter.instruction("ldr x12, [x13, x12, lsl #3]");                         // borrow the live wrapper object
    emitter.instruction(&format!("cbz x12, {empty}"));                          // closed wrapper handles expose no metadata
    emitter.instruction("ldr x12, [x12]");                                      // read the object's dense class ID
    abi::emit_load_symbol_to_reg(emitter, "x13", "_class_name_count", 0);
    emitter.instruction("cmp x12, x13");                                        // check the class metadata bounds before any table access
    emitter.instruction(&format!("b.hs {empty}"));                              // reject unknown runtime class IDs
    abi::emit_symbol_address(emitter, "x13", "_user_wrapper_vtable_ptrs");
    emitter.instruction("ldr x13, [x13, x12, lsl #3]");                         // load the wrapper class's method table
    emitter.instruction(&format!("cbz x13, {empty}"));                          // tolerate classes without a wrapper vtable
    if missing_stat {
        emitter.instruction("ldr x14, [x13, #64]");                             // vtable slot eight is stream_stat
        emitter.instruction(&format!("cbnz x14, {empty}"));                     // implemented methods need no missing-method warning
    }
    abi::emit_symbol_address(emitter, "x13", "_class_name_entries");
    emitter.instruction("add x0, x13, x12, lsl #4");                            // return the immutable class-name metadata row
    emitter.instruction("ldr x30, [sp], #16");                                  // restore caller linkage
    emitter.instruction("ret");                                                 // leave the class-name span available until program exit
    emitter.label(&empty);
    emitter.instruction("mov x0, #0");                                          // no matching wrapper metadata was found
    emitter.instruction("ldr x30, [sp], #16");                                  // restore caller linkage
    emitter.instruction("ret");                                                 // return a null metadata pointer
}

/// x86_64 counterpart of [`emit_aarch64_probe`].
fn emit_x86_probe(emitter: &mut Emitter, missing_stat: bool) {
    let suffix = if missing_stat { "stat" } else { "class" };
    let empty = format!("__rt_finfo_{suffix}_empty");
    emitter.instruction("sub rsp, 8");                                          // align the stack at the registry lookup call
    abi::emit_call_label(emitter, "__rt_resource_lookup_php_id");
    emitter.instruction("add rsp, 8");                                          // release the call-alignment slot
    emitter.instruction("test rax, rax");                                       // did a live stream carry this displayed id?
    emitter.instruction(&format!("jz {empty}"));                                // no live stream carries this displayed id
    emitter.instruction(&format!(
        "mov rax, QWORD PTR [rax + {}]",
        SLOT_STATE_PTR_OFFSET
    ));                                                                         // read the stream state behind the slot
    emitter.instruction("test rax, rax");                                       // a closed slot owns no wrapper state
    emitter.instruction(&format!("jz {empty}"));                                // nothing to resolve
    emitter.instruction(&format!(
        "mov rax, QWORD PTR [rax + {}]",
        STREAM_FD_OFFSET
    ));                                                                         // read the backend descriptor
    emitter.instruction("sub rax, 0x40000000");                                 // convert a wrapper descriptor into its handle-table index
    abi::emit_load_symbol_to_reg(emitter, "r9", "_user_wrapper_handles_cap", 0);
    emitter.instruction("cmp rax, r9");                                         // reject non-wrapper payloads and out-of-range slots
    emitter.instruction(&format!("jae {empty}"));                               // unsigned comparison also rejects descriptors below the base
    abi::emit_symbol_address(emitter, "r8", "_user_wrapper_handles_ptr");
    emitter.instruction("mov r8, QWORD PTR [r8]");                              // the growable wrapper-handle table
    emitter.instruction("test r8, r8");                                         // no wrapper has ever been opened
    emitter.instruction(&format!("jz {empty}"));                                // nothing to resolve
    emitter.instruction("mov rax, QWORD PTR [r8 + rax * 8]");                   // borrow the live wrapper object
    emitter.instruction("test rax, rax");                                       // detect a cleared wrapper handle
    emitter.instruction(&format!("jz {empty}"));                                // closed handles expose no metadata
    emitter.instruction("mov rax, QWORD PTR [rax]");                            // read the object's dense class ID
    abi::emit_load_symbol_to_reg(emitter, "r9", "_class_name_count", 0);
    emitter.instruction("cmp rax, r9");                                         // check class metadata bounds before any table access
    emitter.instruction(&format!("jae {empty}"));                               // reject unknown runtime class IDs
    abi::emit_symbol_address(emitter, "r8", "_user_wrapper_vtable_ptrs");
    emitter.instruction("mov r8, QWORD PTR [r8 + rax * 8]");                    // load the wrapper class's method table
    emitter.instruction("test r8, r8");                                         // detect a class without a wrapper vtable
    emitter.instruction(&format!("jz {empty}"));                                // tolerate an absent wrapper method table
    if missing_stat {
        emitter.instruction("cmp QWORD PTR [r8 + 64], 0");                      // vtable slot eight is stream_stat
        emitter.instruction(&format!("jne {empty}"));                           // implemented methods need no missing-method warning
    }
    abi::emit_symbol_address(emitter, "r8", "_class_name_entries");
    emitter.instruction("shl rax, 4");                                          // scale the class ID by its 16-byte pointer/length row
    emitter.instruction("add rax, r8");                                         // return the immutable class-name metadata row
    emitter.instruction("ret");                                                 // leave the class-name span available until program exit
    emitter.label(&empty);
    emitter.instruction("xor eax, eax");                                        // no matching wrapper metadata was found
    emitter.instruction("ret");                                                 // return a null metadata pointer
}
