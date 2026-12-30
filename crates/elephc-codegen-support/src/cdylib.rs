//! Purpose:
//! Emits the library C ABI boundary, including scalar trampolines, owned
//! binary-string marshaling, lifecycle functions, and recoverable diagnostics.
//!
//! Called from:
//! - `crate::codegen::finalize_user_asm()` for cdylib and staticlib artifacts.
//!
//! Key details:
//! - Scalar exports retain their original C signatures and recover failures through
//!   `elephc_last_status()` plus the shared diagnostic channel.
//! - String-return exports return status plus caller-owned output storage for every fixed input shape.
//! - Nested native boundaries isolate concat scratch state and restore their caller.
//! - On SysV x86_64 every entry that reaches compiled or runtime code preserves rbx and
//!   r12-r15 for the host through `Emitter::label_global_c_entry`.

use elephc_abi::abi;
use elephc_core::data_section::DataSection;
use elephc_abi::emit::Emitter;
use elephc_core::platform::{Arch, Target};
use crate::try_handlers::{
    TRY_HANDLER_DIAG_DEPTH_OFFSET, TRY_HANDLER_JMP_BUF_OFFSET,
};
use elephc_core::builtin_semantics::is_string_return_signature;
use elephc_core::exports::{ExportedFunction, ELEPHC_ABI_VERSION};

pub mod apm;
pub mod boundary;
pub mod owned_string;
pub mod lifecycle;
pub mod phpext;

pub use phpext::emit_phpext_exports;

pub const STATUS_OK: i32 = 0;
pub const STATUS_INVALID_ARGUMENT: i32 = 1;
pub const STATUS_PHP_EXCEPTION: i32 = 2;
pub const STATUS_ALLOCATION_FAILURE: i32 = 3;
pub use elephc_core::abi_consts::STATUS_RUNTIME_FAILURE;
pub const STATUS_REPLACEMENT_LIMIT: i32 = 6;

pub use elephc_core::abi_consts::{BOUNDARY_ACTIVE, BOUNDARY_STATUS};
pub const PHPEXT_REPLACEMENT_OWNER_COUNT: &str =
    "_elephc_phpext_replacement_owner_count";
pub const PHPEXT_REPLACEMENT_OWNER_BASE: &str =
    "_elephc_phpext_replacement_owner_base";
pub const PHPEXT_REPLACEMENT_OWNERS: &str = "_elephc_phpext_replacement_owners";
pub const PHPEXT_REPLACEMENT_OWNER_LIMIT: usize = 64;

/// Converts a guarded host callback failure into a contained native cleanup unwind.
pub fn emit_host_callback_check(emitter: &mut Emitter, done: &str) {
    let status_ready = format!("{done}_host_status_ready");
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction(&format!("cbz w0, {done}")),       // inspect the C int result at its declared width
        Arch::X86_64 => {
            emitter.instruction("test eax, eax");                               // inspect the guarded host callback status
            emitter.instruction(&format!("jz {done}"));                         // resume normal native execution only after a successful host callback
        }
    }
    abi::emit_load_symbol_to_reg(emitter, abi::int_result_reg(emitter), BOUNDARY_STATUS, 0);
    abi::emit_branch_if_int_result_nonzero(emitter, &status_ready);
    abi::emit_store_imm_to_symbol(emitter, BOUNDARY_STATUS, 0, STATUS_PHP_EXCEPTION as i64);
    emitter.label(&status_ready);
    abi::emit_store_zero_to_symbol(emitter, "_exc_value", 0);
    abi::emit_jump(emitter, "__rt_throw_current");
}
pub const LAST_ERROR_BUFFER: &str = "_elephc_last_error_buffer";
const LAST_ERROR_LENGTH: &str = "_elephc_last_error_length";
const LAST_ERROR_PRESENT: &str = "_elephc_last_error_present";
const LAST_ERROR_CAPACITY: usize = 4096;

/// Reserves the fixed, allocation-free state shared by every library export.
fn reserve_boundary_data(data: &mut DataSection) {
    data.add_comm(BOUNDARY_ACTIVE.to_string(), 8);
    data.add_comm(BOUNDARY_STATUS.to_string(), 8);
    data.add_comm(LAST_ERROR_PRESENT.to_string(), 8);
    data.add_comm(LAST_ERROR_LENGTH.to_string(), 8);
    data.add_comm(LAST_ERROR_BUFFER.to_string(), LAST_ERROR_CAPACITY);
}

/// Emits all public export trampolines and lifecycle/error helpers.
pub fn emit_cdylib_exports(
    emitter: &mut Emitter,
    data: &mut DataSection,
    target: Target,
    exports: &[&ExportedFunction],
    heap_debug: bool,
    startup: Option<&str>,
    apm: Option<LibraryApm>,
) {
    reserve_boundary_data(data);
    let (invalid_ptr, invalid_len) = data.add_string(b"invalid string export arguments");
    let (allocation_ptr, allocation_len) = data.add_string(b"elephc allocation failed");
    let (runtime_ptr, runtime_len) = data.add_string(b"elephc runtime boundary failed");

    emit_error_helpers(emitter, target);
    for export in exports {
        // Under `--with-apm` the public symbol is a trampoline counting the
        // call, in front of the ordinary wrapper under another name.
        let renamed;
        let export: &ExportedFunction = if apm.is_some() {
            let inner_name = format!("{}{}", apm::INNER_PREFIX, export.c_name);
            let stack_words = boundary::c_stack_words(emitter, export);
            apm::emit_trampoline(
                emitter,
                data,
                &target.extern_symbol(&export.c_name),
                &target.extern_symbol(&inner_name),
                &export.c_name,
                stack_words,
            );
            renamed = ExportedFunction { c_name: inner_name, ..ExportedFunction::clone(export) };
            &renamed
        } else {
            *export
        };
        if is_string_return_signature(&export.source_sig) {
            owned_string::emit_owned_string_export(
                emitter,
                target,
                export,
                (&invalid_ptr, invalid_len),
                (&allocation_ptr, allocation_len),
                (&runtime_ptr, runtime_len),
                startup,
            );
        } else {
            boundary::emit_scalar_export(
                emitter,
                target,
                export,
                (&invalid_ptr, invalid_len),
                (&allocation_ptr, allocation_len),
                (&runtime_ptr, runtime_len),
                startup,
            );
        }
    }
    lifecycle::emit(emitter, target, heap_debug, startup, (&runtime_ptr, runtime_len), apm);
}

/// Transaction monitoring in a library (`--with-apm`): `elephc_init` starts
/// it, and every export call is counted.
#[derive(Clone, Copy, Debug)]
pub struct LibraryApm {
    /// Whether an `--apm-collector` address is embedded to send the counts to.
    pub collector: bool,
    /// Whether the project's `[apm]` include/exclude rules are embedded.
    pub rules: bool,
}

/// Runs optional non-PHP initialization after host inputs are saved and before installing the PHP handler.
fn emit_startup_check(emitter: &mut Emitter, startup: Option<&str>, failed: &str) {
    let Some(symbol) = startup else { return; };
    abi::emit_call_label(emitter, symbol);
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction(&format!("cbnz w0, {failed}")),    // return an initialization failure through the existing host boundary
        Arch::X86_64 => {
            emitter.instruction("test eax, eax");                               // inspect non-unwinding initialization status
            emitter.instruction(&format!("jnz {failed}"));                      // preserve the host process on initialization failure
        }
    }
}

/// Builds a deterministic local-label suffix from a public PHP export name.
fn label_suffix(name: &str) -> String {
    name.chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '_' {
                character
            } else {
                '_'
            }
        })
        .collect()
}

/// Pushes the cdylib exception handler record and snapshots it with `setjmp` on AArch64.
fn emit_boundary_push_aarch64(emitter: &mut Emitter, escaped: &str, handler_base: usize) {
    abi::emit_frame_slot_address(emitter, "x11", handler_base);
    abi::emit_load_symbol_to_reg(emitter, "x9", "_exc_handler_top", 0);
    emitter.instruction("str x9, [x11]");                                       // snapshot the previous native exception-handler record
    abi::emit_load_symbol_to_reg(emitter, "x9", "_exc_call_frame_top", 0);
    emitter.instruction("str x9, [x11, #8]");                                   // snapshot the current PHP cleanup-frame chain
    abi::emit_load_symbol_to_reg(emitter, "x9", "_rt_diag_suppression", 0);
    emitter.instruction(&format!("str x9, [x11, #{TRY_HANDLER_DIAG_DEPTH_OFFSET}]")); // snapshot diagnostic-suppression depth
    abi::emit_store_reg_to_symbol(emitter, "x11", "_exc_handler_top", 0);
    emitter.instruction(&format!("add x0, x11, #{TRY_HANDLER_JMP_BUF_OFFSET}")); // materialize the jump buffer embedded in the handler record
    emitter.save_exception_handler();
    emitter.instruction(&format!("cbnz x0, {escaped}"));                        // enter boundary recovery after longjmp returns nonzero
}

/// Restores the previous exception and diagnostic state on AArch64.
fn emit_boundary_pop_aarch64(emitter: &mut Emitter, handler_base: usize) {
    abi::emit_frame_slot_address(emitter, "x11", handler_base);
    emitter.instruction("ldr x10, [x11]");                                      // restore the previous native exception-handler record
    abi::emit_store_reg_to_symbol(emitter, "x10", "_exc_handler_top", 0);
    emitter.instruction(&format!("ldr x10, [x11, #{TRY_HANDLER_DIAG_DEPTH_OFFSET}]")); // restore diagnostic-suppression depth
    abi::emit_store_reg_to_symbol(emitter, "x10", "_rt_diag_suppression", 0);
}

/// Pushes the cdylib exception handler record and snapshots it with `setjmp` on x86_64.
fn emit_boundary_push_x86_64(emitter: &mut Emitter, escaped: &str, handler_base: usize) {
    abi::emit_load_symbol_to_reg(emitter, "r10", "_exc_handler_top", 0);
    emitter.instruction(&format!("mov QWORD PTR [rbp - {handler_base}], r10")); // snapshot the previous native exception-handler record
    abi::emit_load_symbol_to_reg(emitter, "r10", "_exc_call_frame_top", 0);
    emitter.instruction(&format!("mov QWORD PTR [rbp - {}], r10", handler_base - 8)); // snapshot the current PHP cleanup-frame chain
    abi::emit_load_symbol_to_reg(emitter, "r10", "_rt_diag_suppression", 0);
    emitter.instruction(&format!(                                               // snapshot diagnostic suppression in the boundary record
        "mov QWORD PTR [rbp - {}], r10",
        handler_base - TRY_HANDLER_DIAG_DEPTH_OFFSET
    ));
    emitter.instruction(&format!("lea r10, [rbp - {handler_base}]"));           // materialize the current exception-handler record
    abi::emit_store_reg_to_symbol(emitter, "r10", "_exc_handler_top", 0);
    emitter.instruction(&format!(                                               // pass the embedded jump buffer to setjmp
        "lea rdi, [rbp - {}]",
        handler_base - TRY_HANDLER_JMP_BUF_OFFSET
    ));
    emitter.save_exception_handler();
    emitter.instruction("test eax, eax");                                       // test whether setjmp returned through longjmp
    emitter.instruction(&format!("jne {escaped}"));                             // enter boundary recovery after longjmp returns nonzero
}

/// Restores the previous exception and diagnostic state on x86_64.
fn emit_boundary_pop_x86_64(emitter: &mut Emitter, handler_base: usize) {
    emitter.instruction(&format!("mov r10, QWORD PTR [rbp - {handler_base}]")); // restore the previous native exception-handler record
    abi::emit_store_reg_to_symbol(emitter, "r10", "_exc_handler_top", 0);
    emitter.instruction(&format!(                                               // restore diagnostic suppression from the boundary record
        "mov r10, QWORD PTR [rbp - {}]",
        handler_base - TRY_HANDLER_DIAG_DEPTH_OFFSET
    ));
    abi::emit_store_reg_to_symbol(emitter, "r10", "_rt_diag_suppression", 0);
}

/// Emits the bounded, allocation-free diagnostic copy helper for both targets.
fn emit_error_helpers(emitter: &mut Emitter, target: Target) {
    emitter.blank();
    emitter.comment("--- cdylib: copy borrowed diagnostic into stable storage ---");
    emitter.label_global("__rt_cdylib_set_error");
    match target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(emitter, "x9", LAST_ERROR_BUFFER);
            emitter.instruction(&format!("mov x10, #{}", LAST_ERROR_CAPACITY - 1)); // cap the copied diagnostic to stable buffer capacity
            emitter.instruction("cmp x1, x10");                                 // bound the stable diagnostic copy to its recorded length
            emitter.instruction("csel x1, x1, x10, ls");                        // move bounded diagnostic state between source and stable storage
            emitter.instruction("mov x11, #0");                                 // move bounded diagnostic state between source and stable storage
            emitter.label("L_cdylib_error_copy_aarch64");
            emitter.instruction("cmp x11, x1");                                 // bound the stable diagnostic copy to its recorded length
            emitter.instruction("b.hs L_cdylib_error_copied_aarch64");          // finish when the bounded diagnostic copy reaches its length
            emitter.instruction("ldrb w12, [x0, x11]");                         // load one byte from the borrowed diagnostic
            emitter.instruction("strb w12, [x9, x11]");                         // copy one byte into stable diagnostic storage
            emitter.instruction("add x11, x11, #1");                            // advance the diagnostic copy cursor
            emitter.instruction("b L_cdylib_error_copy_aarch64");               // continue the bounded diagnostic copy loop
            emitter.label("L_cdylib_error_copied_aarch64");
            emitter.instruction("strb wzr, [x9, x1]");                          // NUL-terminate the stable diagnostic storage
            abi::emit_store_reg_to_symbol(emitter, "x1", LAST_ERROR_LENGTH, 0);
            emit_store_immediate_to_symbol(emitter, LAST_ERROR_PRESENT, 1);
            emitter.instruction("ret");                                         // return to the current C-ABI caller
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(emitter, "r8", LAST_ERROR_BUFFER);
            emitter.instruction(&format!("mov r9, {}", LAST_ERROR_CAPACITY - 1)); // cap the copied diagnostic to stable buffer capacity
            emitter.instruction("cmp rsi, r9");                                 // bound the stable diagnostic copy to its recorded length
            emitter.instruction("cmova rsi, r9");                               // move bounded diagnostic state between source and stable storage
            emitter.instruction("xor r10d, r10d");                              // move bounded diagnostic state between source and stable storage
            emitter.label("L_cdylib_error_copy_x86_64");
            emitter.instruction("cmp r10, rsi");                                // bound the stable diagnostic copy to its recorded length
            emitter.instruction("jae L_cdylib_error_copied_x86_64");            // finish when the bounded diagnostic copy reaches its length
            emitter.instruction("movzx r11d, BYTE PTR [rdi + r10]");            // load one byte from the borrowed diagnostic
            emitter.instruction("mov BYTE PTR [r8 + r10], r11b");               // copy one byte into stable diagnostic storage
            emitter.instruction("add r10, 1");                                  // advance the diagnostic copy cursor
            emitter.instruction("jmp L_cdylib_error_copy_x86_64");              // continue the bounded diagnostic copy loop
            emitter.label("L_cdylib_error_copied_x86_64");
            emitter.instruction("mov BYTE PTR [r8 + rsi], 0");                  // NUL-terminate the stable diagnostic storage
            abi::emit_store_reg_to_symbol(emitter, "rsi", LAST_ERROR_LENGTH, 0);
            emit_store_immediate_to_symbol(emitter, LAST_ERROR_PRESENT, 1);
            emitter.instruction("ret");                                         // return to the current C-ABI caller
        }
    }
}

/// Clears the stable diagnostic state without touching any C argument registers.
fn emit_clear_error_inline(emitter: &mut Emitter) {
    emit_store_immediate_to_symbol(emitter, LAST_ERROR_PRESENT, 0);
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(emitter, "x9", LAST_ERROR_LENGTH);
            emitter.instruction("str xzr, [x9]");                               // clear the recorded diagnostic length or leading byte
            abi::emit_symbol_address(emitter, "x9", LAST_ERROR_BUFFER);
            emitter.instruction("strb wzr, [x9]");                              // clear the recorded diagnostic length or leading byte
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(emitter, "r10", LAST_ERROR_LENGTH);
            emitter.instruction("mov QWORD PTR [r10], 0");                      // clear the recorded diagnostic length or leading byte
            abi::emit_symbol_address(emitter, "r10", LAST_ERROR_BUFFER);
            emitter.instruction("mov BYTE PTR [r10], 0");                       // clear the recorded diagnostic length or leading byte
        }
    }
}

/// Restores the process-global concat scratch cursor between native host calls.
fn emit_reset_concat_inline(emitter: &mut Emitter) {
    emit_store_immediate_to_symbol(emitter, "_concat_off", 0);
}

/// Stores one small integer in a fixed cdylib state symbol.
fn emit_store_immediate_to_symbol(emitter: &mut Emitter, symbol: &str, value: i64) {
    abi::emit_store_imm_to_symbol(emitter, symbol, 0, value);
}

/// Copies one compiler-emitted diagnostic into stable storage on AArch64.
fn emit_set_static_error_aarch64(emitter: &mut Emitter, error: (&str, usize)) {
    abi::emit_symbol_address(emitter, "x0", error.0);
    emitter.instruction(&format!("mov x1, #{}", error.1));                      // pass the static diagnostic byte length to the copy helper
    emitter.instruction("bl __rt_cdylib_set_error");                            // copy the current diagnostic into stable boundary storage
}

/// Copies one compiler-emitted diagnostic into stable storage on x86_64.
fn emit_set_static_error_x86_64(emitter: &mut Emitter, error: (&str, usize)) {
    abi::emit_symbol_address(emitter, "rdi", error.0);
    emitter.instruction(&format!("mov rsi, {}", error.1));                      // pass the static diagnostic byte length to the copy helper
    emitter.instruction("call __rt_cdylib_set_error");                          // copy the current diagnostic into stable boundary storage
}


