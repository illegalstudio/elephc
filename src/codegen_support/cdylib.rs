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

use crate::codegen_support::abi;
use crate::codegen_support::data_section::DataSection;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::{Arch, Target};
use crate::codegen_support::try_handlers::{
    TRY_HANDLER_DIAG_DEPTH_OFFSET, TRY_HANDLER_JMP_BUF_OFFSET,
};
use crate::exports::{is_string_return_signature, ExportedFunction, ELEPHC_ABI_VERSION};

mod apm;
mod boundary;
mod owned_string;
mod lifecycle;
mod phpext;
#[cfg(test)]
pub(crate) mod c_entry_tests;

pub(crate) use phpext::emit_phpext_exports;

pub(crate) const STATUS_OK: i32 = 0;
pub(crate) const STATUS_INVALID_ARGUMENT: i32 = 1;
pub(crate) const STATUS_PHP_EXCEPTION: i32 = 2;
pub(crate) use elephc_memoir::layout::STATUS_ALLOCATION_FAILURE;
pub(crate) const STATUS_RUNTIME_FAILURE: i32 = 4;
pub(crate) const STATUS_REPLACEMENT_LIMIT: i32 = 6;

pub(crate) use elephc_memoir::layout::BOUNDARY_ACTIVE;
pub(crate) use elephc_memoir::layout::BOUNDARY_STATUS;
pub(crate) const PHPEXT_REPLACEMENT_OWNER_COUNT: &str =
    "_elephc_phpext_replacement_owner_count";
pub(crate) const PHPEXT_REPLACEMENT_OWNER_BASE: &str =
    "_elephc_phpext_replacement_owner_base";
pub(crate) const PHPEXT_REPLACEMENT_OWNERS: &str = "_elephc_phpext_replacement_owners";
pub(crate) const PHPEXT_REPLACEMENT_OWNER_LIMIT: usize = 64;

/// Native replacement-owner table shared by hosted chaining and export cleanup.
pub(crate) const REPLACEMENT_OWNER_STORAGE: elephc_memoir::interop::replacement_owners::ReplacementOwners<'static> =
    elephc_memoir::interop::replacement_owners::ReplacementOwners {
        count: PHPEXT_REPLACEMENT_OWNER_COUNT,
        base: PHPEXT_REPLACEMENT_OWNER_BASE,
        limit: PHPEXT_REPLACEMENT_OWNER_LIMIT,
    };

/// Materializes the hosted replacement table through the compiler's external ABI.
pub(crate) fn emit_replacement_owners_address(emitter: &mut Emitter, dest: &str) {
    abi::emit_extern_symbol_address(emitter, dest, PHPEXT_REPLACEMENT_OWNERS);
}

/// Converts a guarded host callback failure into a contained native cleanup unwind.
pub(crate) fn emit_host_callback_check(emitter: &mut Emitter, done: &str) {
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
const LAST_ERROR_BUFFER: &str = "_elephc_last_error_buffer";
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
pub(crate) fn emit_cdylib_exports(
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
pub(crate) struct LibraryApm {
    /// Whether an `--apm-collector` address is embedded to send the counts to.
    pub(crate) collector: bool,
    /// Whether the project's `[apm]` include/exclude rules are embedded.
    pub(crate) rules: bool,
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
    elephc_memoir::activation_records::emit_save_addressed_try_prefix(emitter, "x9", "x11");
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
    elephc_memoir::activation_records::emit_save_frame_try_prefix(emitter, "r10", handler_base);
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
    elephc_memoir::strings::concat_cursor::emit_boundary_reset(emitter);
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


#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{AppleVariant, Platform, Target};
    use crate::span::Span;
    use crate::types::{FunctionSig, PhpType};

    /// Hosted storage accessors assemble with the Mach-O state snapshot footer.
    #[test]
    #[cfg(unix)]
    #[cfg_attr(not(target_os = "macos"), ignore = "requires clang with the Mach-O AArch64 assembler")]
    fn phpext_hosted_storage_accessors_assemble_with_macho_subsections() {
        use std::io::Write;
        use std::process::{Command, Stdio};

        let target = Target::new(Platform::MacOS, Arch::AArch64);
        let mut emitter = Emitter::new_cdylib(target);
        emitter.phpext_output = true;
        let mut data = DataSection::new();
        emit_phpext_exports(&mut emitter, &mut data, target, &[], false, None);
        let asm = crate::phpext::state::combine(&[&emitter.output(), &data.emit(target)], target)
            .expect("combine hosted exports and their state");
        let mut assembler = Command::new("clang")
            .args(["-target", "arm64-apple-macos11", "-x", "assembler", "-c", "-", "-o", "/dev/null"])
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start Mach-O assembler");
        assembler.stdin.take().unwrap().write_all(asm.as_bytes()).expect("write hosted assembly");
        let output = assembler.wait_with_output().expect("assemble hosted exports");
        assert!(
            output.status.success(),
            "Mach-O assembler rejected hosted exports:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    /// AArch64 host callbacks inspect C int results through w0 on every native host target.
    #[test]
    fn phpext_c_int_status_checks_use_w0_on_aarch64_hosts() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new(Platform::Linux, Arch::AArch64),
        ] {
            let mut callback = Emitter::new_cdylib(target);
            emit_host_callback_check(&mut callback, "L_callback_done");
            let callback_asm = callback.output();
            assert!(callback_asm.contains("cbz w0, L_callback_done"), "{target:?}: {callback_asm}");
            assert!(!callback_asm.contains("cbz x0, L_callback_done"), "{target:?}: {callback_asm}");

            let mut thunk = Emitter::new_cdylib(target);
            let mut data = DataSection::new();
            let export = string_export();
            emit_phpext_exports(&mut thunk, &mut data, target, &[&export], false, None);
            let thunk_asm = thunk.output();
            assert!(thunk_asm.contains("cbnz w0, L_roundtrip_rollback"), "{target:?}: {thunk_asm}");
            assert!(!thunk_asm.contains("cbnz x0, L_roundtrip_rollback"), "{target:?}: {thunk_asm}");
        }
    }

    /// Guarded host callbacks publish the distinct PHP-exception status on every host target.
    #[test]
    fn phpext_host_callback_escapes_keep_their_boundary_status() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new_cdylib(target);
            emit_host_callback_check(&mut emitter, "L_callback_done");
            let asm = emitter.output();
            let expected = if target.arch == Arch::AArch64 {
                "mov x10, #2"
            } else {
                "mov QWORD PTR [r11], 2"
            };
            assert!(asm.contains(expected), "{target:?}: {asm}");
        }
    }

    /// Hosted exception thunks copy each native previous link before releasing its owner.
    #[test]
    fn phpext_exception_thunks_copy_native_previous_chains_on_every_host_target() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new_cdylib(target);
            let mut data = DataSection::new();
            let export = string_export();
            emit_phpext_exports(&mut emitter, &mut data, target, &[&export], false, None);
            let asm = emitter.output();
            let continuation = target.extern_symbol("elephc_php_exception_previous");
            assert!(asm.contains(&continuation), "{target:?}: {asm}");
            let walk = asm.find("__rt_throwable_previous").unwrap();
            let copy = asm.find(&continuation).unwrap();
            let release = asm[copy..].find("__rt_decref_any").map(|offset| copy + offset).unwrap();
            assert!(walk < copy && copy < release, "{target:?}: {asm}");
            assert!(asm.contains("_elephc_phpext_replacement_owner_count"), "{target:?}: {asm}");
            assert!(asm.contains("_elephc_phpext_replacement_owner_base"), "{target:?}: {asm}");
            assert!(asm.contains("_elephc_phpext_replacement_owners"), "{target:?}: {asm}");
            assert!(asm.contains("L_roundtrip_release_replacement_owner"), "{target:?}: {asm}");
        }
    }

    /// Wide AArch64 exports load the frame base before the global count reuses x9.
    #[test]
    fn phpext_wide_aarch64_thunks_preserve_replacement_release_count() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new(Platform::Linux, Arch::AArch64),
        ] {
            let mut emitter = Emitter::new_cdylib(target);
            let mut data = DataSection::new();
            let export = wide_integer_export();
            emit_phpext_exports(&mut emitter, &mut data, target, &[&export], false, None);
            let asm = emitter.output();
            let release = asm.find("L_wide_release_replacement_owner:").unwrap();
            let compare = asm[release..].find("cmp x9, x10").unwrap() + release;
            let setup = &asm[release..compare];
            let base = setup.find("sub x9, x29, #256").unwrap();
            let count = setup.find(PHPEXT_REPLACEMENT_OWNER_COUNT).unwrap();
            assert!(base < count, "{target:?}: {asm}");
        }
    }

    /// Nested entries read their linked runtime's actual arena bound on every library target.
    #[test]
    fn nested_boundary_reads_linked_concat_capacity_on_all_targets() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new_cdylib(target);
            boundary::emit_enter_boundary(&mut emitter, 8, "arena_test");
            let asm = emitter.output();
            assert!(asm.contains("_concat_capacity"), "{target:?}: {asm}");
            assert!(!asm.contains("65536"), "nested entry must not bake in the old bound: {asm}");
            for (heap, capacity) in [(16_384, 65_536), (524_288, 524_288), (1usize << 31, 1usize << 30)] {
                let data = crate::codegen_support::runtime::emit_runtime_data_fixed(
                    heap, target, crate::codegen::compile_php_version(),
                    crate::codegen_support::RuntimeFeatures::all(),
                );
                assert!(data.contains(&format!("_concat_capacity:\n    .quad {capacity}\n")),
                    "{target:?}: heap size {heap} must publish capacity {capacity}");
            }
        }
    }

    /// Builds one single-string-input owned-result export fixture.
    fn string_export() -> ExportedFunction {
        let source_sig = FunctionSig {
            params: vec![("input".to_string(), PhpType::Str)],
            param_type_exprs: vec![None],
            param_attributes: vec![Vec::new()],
            defaults: vec![None],
            return_type: PhpType::Str,
            declared_return: true,
            by_ref_return: false,
            ref_params: vec![false],
            declared_params: vec![true],
            variadic: None,
            deprecation: None,
            is_generator: false,
        };
        ExportedFunction {
            name: "roundtrip".to_string(),
            c_name: "roundtrip".to_string(),
            source_sig: source_sig.clone(),
            internal_sig: source_sig,
            span: Span::dummy(),
            php_void_return: false,
        }
    }

    /// Builds an export whose replacement-owner base lies beyond AArch64's unscaled range.
    fn wide_integer_export() -> ExportedFunction {
        let params = (0..25)
            .map(|index| (format!("value{index}"), PhpType::Int))
            .collect::<Vec<_>>();
        let source_sig = FunctionSig {
            params,
            param_type_exprs: vec![None; 25],
            param_attributes: vec![Vec::new(); 25],
            defaults: vec![None; 25],
            return_type: PhpType::Int,
            declared_return: true,
            by_ref_return: false,
            ref_params: vec![false; 25],
            declared_params: vec![true; 25],
            variadic: None,
            deprecation: None,
            is_generator: false,
        };
        ExportedFunction {
            name: "wide".to_string(),
            c_name: "wide".to_string(),
            source_sig: source_sig.clone(),
            internal_sig: source_sig,
            span: Span::dummy(),
            php_void_return: false,
        }
    }

    /// Adds the generated physical collector used when unrelated eval or backtrace code exists.
    fn add_internal_collector(export: &mut ExportedFunction) {
        export.internal_sig.params.push((
            crate::func_args::HIDDEN_ARGS_PARAM.to_string(),
            PhpType::Array(Box::new(PhpType::Mixed)),
        ));
        export.internal_sig.param_type_exprs.push(None);
        export.internal_sig.param_attributes.push(Vec::new());
        export.internal_sig.defaults.push(None);
        export.internal_sig.ref_params.push(false);
        export.internal_sig.declared_params.push(false);
        export.internal_sig.variadic = Some(crate::func_args::HIDDEN_ARGS_PARAM.to_string());
    }

    /// Emits an AArch64 boundary with setjmp, owned copy, and lifecycle exports.
    #[test]
    fn emits_aarch64_owned_string_boundary() {
        let target = Target::new(Platform::MacOS, Arch::AArch64);
        let mut emitter = Emitter::new_cdylib(target);
        let mut data = DataSection::new();
        let export = string_export();
        emit_cdylib_exports(&mut emitter, &mut data, target, &[&export], false, None, None);
        let asm = emitter.output();
        assert!(asm.contains("_roundtrip:"));
        assert!(asm.contains("bl __setjmp"));
        assert!(asm.contains("bl __rt_heap_alloc"));
        assert!(asm.contains("add x9, x9, #1"));
        assert!(asm.contains("sub x9, x9, #1"));
        assert!(asm.contains("_elephc_abi_version:"));
        assert!(asm.contains("bl __rt_stack_limit_init"));
        let saved_host_args = asm.find("stur x3, [x29, #-32]").unwrap();
        let lazy_init = asm.find("bl __rt_stack_limit_init").unwrap();
        let boundary_push = asm.find("bl __setjmp").unwrap();
        assert!(
            saved_host_args < lazy_init && lazy_init < boundary_push,
            "lazy stack init must follow host-argument preservation and precede boundary entry:\n{asm}"
        );
        assert!(data.emit(target).contains(LAST_ERROR_BUFFER));
    }

    /// Pins the ABI-v3 Darwin boundary to real iOS device and Simulator targets,
    /// including the persisted cache key and Mach-O linker platform token.
    #[test]
    fn emits_ios_aarch64_v3_boundary_with_distinct_target_identity() {
        for (variant, cache_key, macho_platform) in [
            (AppleVariant::IOS, "ios-arm64", "ios"),
            (
                AppleVariant::IOSSimulator,
                "ios-sim-arm64",
                "ios-simulator",
            ),
        ] {
            let target = Target::new_apple(Arch::AArch64, variant);
            assert_eq!(target.as_str(), cache_key);
            assert_eq!(target.apple_platform_name(), macho_platform);

            let mut emitter = Emitter::new_cdylib(target);
            let mut data = DataSection::new();
            let export = string_export();
            emit_cdylib_exports(&mut emitter, &mut data, target, &[&export], false, None, None);
            let asm = emitter.output();

            assert!(
                asm.contains(".globl _roundtrip\n_roundtrip:"),
                "{cache_key}: missing public Darwin export"
            );
            assert!(
                asm.contains("stur x2, [x29, #-24]")
                    && asm.contains("stur x3, [x29, #-32]"),
                "{cache_key}: missing ABI-v3 output-address preservation:\n{asm}"
            );
            assert!(asm.contains("_elephc_abi_version:"));
            assert!(asm.contains(&format!("mov w0, #{ELEPHC_ABI_VERSION}")));
            assert!(data.emit(target).contains(LAST_ERROR_BUFFER));
        }
    }

    /// Lifecycle initialization preserves linkage and aligns helper calls on every target.
    #[test]
    fn cdylib_init_preserves_the_host_frame_on_all_targets() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new_cdylib(target);
            let mut data = DataSection::new();
            let export = string_export();
            emit_cdylib_exports(&mut emitter, &mut data, target, &[&export], false, None, None);
            let asm = emitter.output();
            let init_label = format!("{}:", target.extern_symbol("elephc_init"));
            let shutdown_label = format!("{}:", target.extern_symbol("elephc_shutdown"));
            let init_start = asm.find(&init_label).unwrap();
            let init_end = asm[init_start..].find(&shutdown_label).unwrap() + init_start;
            let init = &asm[init_start..init_end];
            let (save, call, restore) = match target.arch {
                Arch::AArch64 => ("stp x29, x30, [sp, #0]", "bl __rt_stack_limit_init", "ldp x29, x30, [x9]"),
                Arch::X86_64 => ("push rbp", "call __rt_stack_limit_init", "leave"),
            };
            let save = init.find(save).unwrap();
            let call = init.find(call).unwrap();
            let restore = init.find(restore).unwrap();
            assert!(
                save < call && call < restore,
                "{target:?} did not preserve the native frame around initialization:\n{init}"
            );
        }
    }

    /// Emits an x86_64 boundary with the System V status/out-parameter shape.
    #[test]
    fn emits_x86_64_owned_string_boundary() {
        let target = Target::new(Platform::Linux, Arch::X86_64);
        let mut emitter = Emitter::new_cdylib(target);
        let mut data = DataSection::new();
        let export = string_export();
        emit_cdylib_exports(&mut emitter, &mut data, target, &[&export], false, None, None);
        let asm = emitter.output();
        assert!(asm.contains("roundtrip:"));
        assert!(asm.contains("call _setjmp"));
        assert!(asm.contains("call __rt_heap_alloc"));
        assert!(asm.contains("add r10, 1"));
        assert!(asm.contains("sub r10, 1"));
        assert!(asm.contains("elephc_free:"));
        assert!(asm.contains("call __rt_stack_limit_init"));
        let saved_host_args = asm.find("mov QWORD PTR [rbp - 32], rcx").unwrap();
        let lazy_init = asm.find("call __rt_stack_limit_init").unwrap();
        let boundary_push = asm.find("call _setjmp").unwrap();
        assert!(
            saved_host_args < lazy_init && lazy_init < boundary_push,
            "lazy stack init must follow host-argument preservation and precede boundary entry:\n{asm}"
        );
    }

    /// Every target saves owned-string host arguments before stack/configuration startup
    /// and installs the PHP exception handler only after the non-unwinding initializer.
    #[test]
    fn preserves_owned_string_host_arguments_across_lazy_stack_init_for_all_targets() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new_cdylib(target);
            let mut data = DataSection::new();
            let export = string_export();
            emit_cdylib_exports(&mut emitter, &mut data, target, &[&export], false,
                Some("__rt_mbstring_startup_status"), None);
            let asm = emitter.output();
            let lazy_init = asm.find("__rt_stack_limit_init").unwrap();
            let configure = asm.find("__rt_mbstring_startup_status").unwrap();
            let call = if target.arch == Arch::AArch64 { "bl" } else { "call" };
            let handler = asm.find(&format!("{call} {}", target.extern_symbol("_setjmp"))).unwrap();
            assert!(lazy_init < configure && configure < handler,
                "{target:?} must initialize before installing the PHP handler:\n{asm}");
            let first_output_load = match target.arch {
                Arch::AArch64 => asm[lazy_init..].find("ldur x9, [x29, #-24]").unwrap() + lazy_init,
                Arch::X86_64 => {
                    asm[lazy_init..]
                        .find("mov r10, QWORD PTR [rbp - 24]")
                        .unwrap()
                        + lazy_init
                }
            };
            let saved_arguments = match target.arch {
                Arch::AArch64 => [
                    "stur x0, [x29, #-8]",
                    "stur x1, [x29, #-16]",
                    "stur x2, [x29, #-24]",
                    "stur x3, [x29, #-32]",
                ],
                Arch::X86_64 => [
                    "mov QWORD PTR [rbp - 8], rdi",
                    "mov QWORD PTR [rbp - 16], rsi",
                    "mov QWORD PTR [rbp - 24], rdx",
                    "mov QWORD PTR [rbp - 32], rcx",
                ],
            };
            for saved_argument in saved_arguments {
                let saved = asm.find(saved_argument).unwrap();
                assert!(
                    saved < lazy_init,
                    "{target:?} did not preserve `{saved_argument}` before lazy initialization:\n{asm}"
                );
            }
            assert!(
                lazy_init < first_output_load,
                "{target:?} loaded an output address before lazy initialization completed:\n{asm}"
            );
        }
    }

    /// Synthesizes and owns the hidden collector without adding a host parameter on any target.
    #[test]
    fn emits_internal_hidden_collector_for_all_supported_targets() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new_cdylib(target);
            let mut data = DataSection::new();
            let mut export = string_export();
            add_internal_collector(&mut export);
            emit_cdylib_exports(&mut emitter, &mut data, target, &[&export], false, None, None);
            let asm = emitter.output();
            let public_label = if matches!(target.platform, Platform::MacOS) {
                "_roundtrip:"
            } else {
                "roundtrip:"
            };
            let boundary = &asm[asm.find(public_label).unwrap()..];
            let setjmp = boundary.find("setjmp").unwrap();
            let allocate = boundary.find("__rt_array_new").unwrap();
            let publish = boundary.find("__rt_cleanup_call_operand_owner").unwrap();
            let call_body = boundary.find("_fn_roundtrip").unwrap();
            let detach = boundary[call_body..]
                .find("_exc_call_frame_top")
                .map(|offset| offset + call_body)
                .unwrap();
            let release = boundary[call_body..]
                .find("__rt_decref_any")
                .map(|offset| offset + call_body)
                .unwrap();

            assert!(setjmp < allocate && allocate < publish && publish < call_body);
            assert!(call_body < detach && detach < release);
            assert_eq!(boundary.matches("__rt_array_new").count(), 1);
            match target.arch {
                Arch::AArch64 => {
                    assert!(boundary.contains("stur x0, [x29, #-8]"));
                    assert!(boundary.contains("stur x1, [x29, #-16]"));
                    assert!(!boundary.contains("stur x4, [x29"));
                }
                Arch::X86_64 => {
                    assert!(boundary.contains("mov QWORD PTR [rbp - 8], rdi"));
                    assert!(boundary.contains("mov QWORD PTR [rbp - 16], rsi"));
                    assert!(!boundary.contains("mov QWORD PTR [rbp - 40], r8"));
                }
            }
        }
    }

    /// Under `--with-apm` the public symbol counts the call around the
    /// renamed wrapper on every target; `elephc_init` starts monitoring and
    /// `elephc_shutdown` sends the last counts.
    #[test]
    fn apm_exports_count_calls_around_the_wrapper_on_all_targets() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new_apple(Arch::AArch64, AppleVariant::IOS),
            Target::new_apple(Arch::AArch64, AppleVariant::IOSSimulator),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new_cdylib(target);
            let mut data = DataSection::new();
            let export = string_export();
            emit_cdylib_exports(
                &mut emitter,
                &mut data,
                target,
                &[&export],
                false,
                None,
                Some(LibraryApm { collector: true, rules: false }),
            );
            let asm = emitter.output();
            let public = format!("{}:", target.extern_symbol(&export.c_name));
            let inner = target.extern_symbol(&format!("{}{}", apm::INNER_PREFIX, export.c_name));
            let body = &asm[asm.find(&public).expect("the public symbol")..];
            let begin = body.find(&target.extern_symbol("elephc_probe_txn_begin")).expect("opens the transaction");
            let call = body.find(&inner).expect("calls the wrapper");
            let end = body.find(&target.extern_symbol("elephc_probe_txn_end")).expect("closes the transaction");
            assert!(begin < call && call < end, "{target:?}: begin, wrapper, end:\n{body}");
            assert!(asm.contains(&format!("{inner}:")), "{target:?}: the wrapper keeps its body under its new name");
            assert!(asm.contains(&target.extern_symbol("elephc_probe_apm_init")), "{target:?}: elephc_init starts it");
            // With counting on at once: a library has no `--apm` to pass (review).
            let init = &asm[asm.find(&format!("{}:", target.extern_symbol("elephc_init"))).unwrap()..];
            let call = init.find(&target.extern_symbol("elephc_probe_apm_init")).unwrap();
            let enable = match target.arch {
                Arch::AArch64 => "mov x2, #1",
                Arch::X86_64 => "mov rdx, 1",
            };
            assert!(init[..call].contains(enable), "{target:?}: elephc_init enables counting:\n{}", &init[..call]);
            assert!(asm.contains(&target.extern_symbol("elephc_probe_apm_shutdown")), "{target:?}: elephc_shutdown sends and stops the sending thread");
        }
    }

    /// Without `--with-apm` the export is the wrapper itself, as before.
    #[test]
    fn exports_without_apm_have_no_trampoline() {
        let target = Target::new(Platform::Linux, Arch::X86_64);
        let mut emitter = Emitter::new_cdylib(target);
        let mut data = DataSection::new();
        let export = string_export();
        emit_cdylib_exports(&mut emitter, &mut data, target, &[&export], false, None, None);
        let asm = emitter.output();
        assert!(!asm.contains(apm::INNER_PREFIX) && !asm.contains("elephc_probe_txn_begin"));
    }
}
