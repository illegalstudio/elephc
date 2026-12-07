//! Purpose:
//! Emits library lifecycle, status, diagnostic, and owned-buffer C entry points.
//!
//! Called from:
//! - The library export orchestrator after scalar and string wrappers.
//!
//! Key details:
//! - Initialization preserves native linkage and returns optional startup failures through the C ABI.
//! - Repeated initialization does not reset the mbstring request settings used by exported PHP calls.
//! - Entries that call into the runtime preserve the host's SysV callee-saved registers on x86_64.

use super::*;

/// Emits ABI version, lifecycle, last-status, last-error, and owned-buffer release exports.
pub(super) fn emit(emitter: &mut Emitter, target: Target, heap_debug: bool,
    startup: Option<&str>, runtime_error: (&str, usize), apm: Option<LibraryApm>) {
    emitter.blank();
    emitter.comment("cdylib ABI version");
    emitter.label_global(&target.extern_symbol("elephc_abi_version"));
    let abi_version = if emitter.abi_v4 {
        crate::exports::ELEPHC_V4_ABI_VERSION
    } else {
        ELEPHC_ABI_VERSION
    };
    match target.arch {
        Arch::AArch64 => emitter.instruction(&format!("mov w0, #{abi_version}")), // return the ABI version declared by the generated header
        Arch::X86_64 => emitter.instruction(&format!("mov eax, {abi_version}")), // return the ABI version declared by the generated header
    }
    emitter.instruction("ret");                                                 // return to the current C-ABI caller

    if emitter.abi_v4 {
        emitter.blank();
        emitter.comment("cdylib ABI v4 layout hash");
        emitter.label_global(&target.extern_symbol("elephc_abi_layout_hash"));
        abi::emit_load_int_immediate(
            emitter,
            if target.arch == Arch::AArch64 { "x0" } else { "rax" },
            elephc_host_abi::LAYOUT_HASH as i64,
        );
        emitter.instruction("ret");                                             // return the frozen value-layout hash

        emitter.blank();
        emitter.comment("cdylib ABI v4 capability flags");
        emitter.label_global(&target.extern_symbol("elephc_feature_flags"));
        match target.arch {
            Arch::AArch64 => emitter.instruction(&format!(
                "mov x0, #{}",
                elephc_host_abi::feature::DEFAULT_CONTEXT
            )), // report the default-context capability
            Arch::X86_64 => emitter.instruction(&format!(
                "mov rax, {}",
                elephc_host_abi::feature::DEFAULT_CONTEXT
            )), // report the default-context capability
        }
        emitter.instruction("ret");                                             // return the capability bitmask

        emitter.blank();
        emitter.comment("cdylib ABI v4 default context");
        emitter.label_global(&target.extern_symbol("elephc_context_default"));
        abi::emit_local_symbol_address(
            emitter,
            if target.arch == Arch::AArch64 { "x0" } else { "rax" },
            "elephc_host_abi_bootstrap",
        );
        emitter.instruction("ret");                                             // return a stable opaque default-context token
    }

    for lifecycle in ["elephc_init", "elephc_shutdown"] {
        emitter.blank();
        emitter.comment(&format!("cdylib lifecycle: {lifecycle}"));
        // Initialization reaches the stack-limit and startup runtime helpers, and shutdown the
        // APM probe; the shim keeps the host's rbx and r12-r15 across both on SysV x86_64.
        emitter.label_global_c_entry(&target.extern_symbol(lifecycle), 0);
        if lifecycle == "elephc_init" {
            abi::emit_frame_prologue(emitter, 16);
        }
        emit_clear_error_inline(emitter);
        emit_reset_concat_inline(emitter);
        emit_store_immediate_to_symbol(emitter, BOUNDARY_ACTIVE, 0);
        emit_store_immediate_to_symbol(emitter, BOUNDARY_STATUS, STATUS_OK as i64);
        if lifecycle == "elephc_init" {
            crate::codegen::stack_guard::emit_stack_limit_init_call(emitter);
            crate::codegen_support::fd_tables::emit_mark_standard_streams_once_call(emitter);
            // `--with-apm`: the counters, and the I/O slots that charge a
            // call's queries to it. Once, however often the host calls this.
            if let Some(apm) = apm {
                if apm.rules {
                    crate::codegen_support::apm_init::emit_apm_rules_slot(emitter);
                }
                crate::codegen_support::apm_init::emit_apm_init_call(emitter, apm.collector, true);
                crate::codegen_support::apm_init::emit_event_active_slot(emitter);
                crate::codegen_support::apm_init::emit_probe_io_slots(emitter);
            }
            if heap_debug {
                abi::emit_enable_heap_debug_flag(emitter);
            }
            super::emit_startup_check(emitter, startup, "L_cdylib_init_failed");
            if emitter.host_abi {
                abi::emit_call_label(emitter, "elephc_host_abi_bootstrap");
            }
            match target.arch {
                Arch::AArch64 => {
                    emitter.instruction(&format!("mov w0, #{STATUS_OK}"));      // return successful runtime initialization
                }
                Arch::X86_64 => emitter.instruction(&format!("mov eax, {STATUS_OK}")), // return successful runtime initialization
            }
        }
        if lifecycle == "elephc_init" {
            if startup.is_some() {
                emitter.instruction(if target.arch == Arch::AArch64 { "b L_cdylib_init_return" } else { "jmp L_cdylib_init_return" }); // preserve successful initialization status
                emitter.label("L_cdylib_init_failed");
                match target.arch {
                    Arch::AArch64 => emit_set_static_error_aarch64(emitter, runtime_error),
                    Arch::X86_64 => emit_set_static_error_x86_64(emitter, runtime_error),
                }
                emit_store_immediate_to_symbol(emitter, BOUNDARY_STATUS, STATUS_RUNTIME_FAILURE as i64);
                let failure = match target.arch {
                    Arch::AArch64 => format!("mov w0, #{STATUS_RUNTIME_FAILURE}"),
                    Arch::X86_64 => format!("mov eax, {STATUS_RUNTIME_FAILURE}"),
                };
                emitter.instruction(&failure);                                  // return recoverable runtime failure to the host initializer
                emitter.label("L_cdylib_init_return");
            }
            abi::emit_frame_restore(emitter, 16);
        }
        // `--with-apm`: a library has no exit of its own, so its shutdown
        // sends what it counted since its last periodic send, and stops the
        // thread that sends.
        if lifecycle == "elephc_shutdown" && apm.is_some_and(|apm| apm.collector) {
            abi::emit_frame_prologue(emitter, 16);
            // The last counts, then the sending thread stopped and joined:
            // the host may unload the library once this returns (review).
            abi::emit_call_label(emitter, &target.extern_symbol("elephc_probe_apm_shutdown"));
            abi::emit_frame_restore(emitter, 16);
        }
        emitter.instruction("ret");                                             // return to the current C-ABI caller
    }

    emitter.blank();
    emitter.comment("cdylib status of the most recent exported call");
    emitter.label_global(&target.extern_symbol("elephc_last_status"));
    match target.arch {
        Arch::AArch64 => abi::emit_load_symbol_to_reg(emitter, "x0", BOUNDARY_STATUS, 0),
        Arch::X86_64 => abi::emit_load_symbol_to_reg(emitter, "rax", BOUNDARY_STATUS, 0),
    }
    emitter.instruction("ret");                                                 // return the most recent recoverable boundary status

    emitter.blank();
    emitter.comment("cdylib borrowed last-error pointer");
    emitter.label_global(&target.extern_symbol("elephc_last_error"));
    match target.arch {
        Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(emitter, "x9", LAST_ERROR_PRESENT, 0);
            emitter.instruction("cbz x9, L_cdylib_last_error_none_aarch64");    // return NULL only when no diagnostic is recorded
            abi::emit_symbol_address(emitter, "x0", LAST_ERROR_BUFFER);
            emitter.instruction("ret");                                         // return to the current C-ABI caller
            emitter.label("L_cdylib_last_error_none_aarch64");
            emitter.instruction("mov x0, #0");                                  // return a NULL last-error pointer
            emitter.instruction("ret");                                         // return to the current C-ABI caller
        }
        Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(emitter, "r10", LAST_ERROR_PRESENT, 0);
            emitter.instruction("test r10, r10");                               // test whether a diagnostic is recorded
            emitter.instruction("je L_cdylib_last_error_none_x86_64");          // return NULL only when no diagnostic is recorded
            abi::emit_symbol_address(emitter, "rax", LAST_ERROR_BUFFER);
            emitter.instruction("ret");                                         // return to the current C-ABI caller
            emitter.label("L_cdylib_last_error_none_x86_64");
            emitter.instruction("xor eax, eax");                                // return a NULL last-error pointer
            emitter.instruction("ret");                                         // return to the current C-ABI caller
        }
    }

    emitter.blank();
    emitter.comment("cdylib release of caller-owned export storage");
    // `__rt_heap_free_safe` is runtime code free to use r12-r15 as scratch.
    emitter.label_global_c_entry(&target.extern_symbol("elephc_free"), 0);
    match target.arch {
        Arch::AArch64 => emitter.instruction("b __rt_heap_free_safe"),          // release non-borrowed runtime storage when present
        Arch::X86_64 => {
            emitter.instruction("mov rax, rdi");                                // adapt the SysV pointer register to the runtime free ABI
            emitter.instruction("jmp __rt_heap_free_safe");                     // release non-borrowed runtime storage when present
        }
    }
}
