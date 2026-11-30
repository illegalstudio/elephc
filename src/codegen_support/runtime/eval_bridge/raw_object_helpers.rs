//! Purpose:
//! Boxes raw objects and installs dynamic-object destructor hooks.
//!
//! Called from:
//! - The eval bridge runtime facade and sibling bridge emitters.
//!
//! Key details:
//! - Both supported architectures expose the same bridge callbacks.
//! - The v2 destructor installer rejects archives using the legacy callback ABI at link time.
//! - The v1 clone installer fills the slot the generated `clone` lowering consults before its
//!   own shallow-clone adapter, so an eval-declared object is cloned by Magician instead.
//! - The v1 highlight installer fills the scan slots a direct highlight call fills from the
//!   tokenizer bridge, which an eval host does not link.

use super::*;

/// Emits the ARM64 wrapper that boxes a borrowed raw object pointer for Rust eval.
pub(super) fn emit_aarch64_object_from_raw_wrapper(emitter: &mut Emitter) {
    label_c_global(emitter, "__elephc_eval_value_object_from_raw");
    emitter.instruction("cbz x0, __elephc_eval_value_object_from_raw_null");    // null raw object pointers become PHP null cells
    emitter.instruction("mov x1, x0");                                          // move the raw object pointer into the Mixed payload
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::OBJECT);                                          // runtime tag 6 = object
    emitter.instruction("mov x2, xzr");                                         // object payloads do not use a high word
    emitter.instruction("b __rt_mixed_from_value");                             // box and retain the borrowed object for eval
    emitter.label("__elephc_eval_value_object_from_raw_null");
    elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::NULL);                                          // runtime tag 8 = null
    emitter.instruction("mov x1, xzr");                                         // null has no low payload word
    emitter.instruction("mov x2, xzr");                                         // null has no high payload word
    emitter.instruction("b __rt_mixed_from_value");                             // box the null payload and return to Rust
}

/// Emits the ARM64 wrapper that installs the dynamic object destructor callback.
pub(super) fn emit_aarch64_install_dynamic_object_destructor_hook(emitter: &mut Emitter) {
    label_c_global(emitter, "__elephc_eval_install_dynamic_object_destructor_hook_v2");
    abi::emit_symbol_address(emitter, "x9", "_elephc_eval_dynamic_object_destruct_fn");
    emitter.instruction("str x0, [x9]");                                        // store the Rust callback pointer for object destruction
    emitter.instruction("ret");                                                 // return after installing the optional eval hook
    emit_install_object_owner_hooks(emitter);
    emit_install_object_clone_hook(emitter);
    emit_install_closure_bind_hook(emitter);
    emit_install_highlight_scan_hook(emitter);
}

/// Emits the x86_64 wrapper that boxes a borrowed raw object pointer for Rust eval.
pub(super) fn emit_x86_64_object_from_raw_wrapper(emitter: &mut Emitter) {
    label_c_global(emitter, "__elephc_eval_value_object_from_raw");
    emitter.instruction("test rdi, rdi");                                       // null raw object pointers become PHP null cells
    emitter.instruction("jz __elephc_eval_value_object_from_raw_null_x86");     // branch to null boxing for missing object payloads
    elephc_memoir::emit_load_value_tag(emitter, "eax", elephc_memoir::ValueTag::OBJECT);                                          // runtime tag 6 = object
    emitter.instruction("xor esi, esi");                                        // object payloads do not use a high word
    emitter.instruction("jmp __rt_mixed_from_value");                           // box and retain the borrowed object for eval
    emitter.label("__elephc_eval_value_object_from_raw_null_x86");
    elephc_memoir::emit_load_value_tag(emitter, "eax", elephc_memoir::ValueTag::NULL);                                          // runtime tag 8 = null
    emitter.instruction("xor edi, edi");                                        // null has no low payload word
    emitter.instruction("xor esi, esi");                                        // null has no high payload word
    emitter.instruction("jmp __rt_mixed_from_value");                           // box the null payload and return to Rust
}

/// Emits the x86_64 wrapper that installs the dynamic object destructor callback.
pub(super) fn emit_x86_64_install_dynamic_object_destructor_hook(emitter: &mut Emitter) {
    label_c_global(emitter, "__elephc_eval_install_dynamic_object_destructor_hook_v2");
    abi::emit_symbol_address(emitter, "r10", "_elephc_eval_dynamic_object_destruct_fn");
    emitter.instruction("mov QWORD PTR [r10], rdi");                            // store the Rust callback pointer for object destruction
    emitter.instruction("ret");                                                 // return after installing the optional eval hook
    emit_install_object_owner_hooks(emitter);
    emit_install_object_clone_hook(emitter);
    emit_install_closure_bind_hook(emitter);
    emit_install_highlight_scan_hook(emitter);
}

/// Installs the C callback `__rt_closure_bind` rebinds an eval closure's `$this` through.
fn emit_install_closure_bind_hook(emitter: &mut Emitter) {
    label_c_global(emitter, "__elephc_eval_install_closure_bind_hook_v1");
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(emitter, "x9", "_elephc_eval_closure_bind_fn");
            emitter.instruction("str x0, [x9]");                                // store the eval closure rebinding callback
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(emitter, "r10", "_elephc_eval_closure_bind_fn");
            emitter.instruction("mov QWORD PTR [r10], rdi");                    // store the eval closure rebinding callback
        }
    }
    emitter.instruction("ret");                                                 // return after installing the optional eval bind hook
}

/// Installs the highlight scan and its release that `highlight_*()` and `php_strip_whitespace()`
/// read: an eval host links no tokenizer bridge, so Magician supplies the chopper's scan.
fn emit_install_highlight_scan_hook(emitter: &mut Emitter) {
    use crate::codegen_support::runtime::{HIGHLIGHT_RELEASE_FN, HIGHLIGHT_SCAN_FN};
    label_c_global(emitter, "__elephc_eval_install_highlight_scan_hook_v1");
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(emitter, "x9", HIGHLIGHT_SCAN_FN);
            emitter.instruction("str x0, [x9]");                                // store the eval highlight scan
            abi::emit_symbol_address(emitter, "x9", HIGHLIGHT_RELEASE_FN);
            emitter.instruction("str x1, [x9]");                                // store the eval highlight scan's release
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(emitter, "r10", HIGHLIGHT_SCAN_FN);
            emitter.instruction("mov QWORD PTR [r10], rdi");                    // store the eval highlight scan
            abi::emit_symbol_address(emitter, "r10", HIGHLIGHT_RELEASE_FN);
            emitter.instruction("mov QWORD PTR [r10], rsi");                    // store the eval highlight scan's release
        }
    }
    emitter.instruction("ret");                                                 // return after installing the eval highlight scan
}

/// Installs C callbacks whose final-release hook returns an owned Throwable box or null.
fn emit_install_object_owner_hooks(emitter: &mut Emitter) {
    label_c_global(emitter, "__elephc_eval_install_object_owner_hooks_v2");
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(emitter, "x9", "_elephc_eval_object_gc_child_fn");
            emitter.instruction("str x0, [x9]");                                // store the child enumeration callback
            abi::emit_symbol_address(emitter, "x9", "_elephc_eval_object_release_fn");
            emitter.instruction("str x1, [x9]");                                // store the final ownership release callback
            abi::emit_symbol_address(emitter, "x9", "_elephc_eval_array_reference_retire_fn");
            emitter.instruction("str x2, [x9]");                                // store the boxed array-reference retirement callback
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(emitter, "r10", "_elephc_eval_object_gc_child_fn");
            emitter.instruction("mov QWORD PTR [r10], rdi");                    // store the child enumeration callback
            abi::emit_symbol_address(emitter, "r10", "_elephc_eval_object_release_fn");
            emitter.instruction("mov QWORD PTR [r10], rsi");                    // store the final ownership release callback
            abi::emit_symbol_address(emitter, "r10", "_elephc_eval_array_reference_retire_fn");
            emitter.instruction("mov QWORD PTR [r10], rdx");                    // store the boxed array-reference retirement callback
        }
    }
    emitter.instruction("ret");                                                 // return after installing all optional ownership callbacks
}

/// Installs the C callback a generated `clone` offers every Mixed object to before cloning it.
fn emit_install_object_clone_hook(emitter: &mut Emitter) {
    label_c_global(emitter, "__elephc_eval_install_object_clone_hook_v1");
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(emitter, "x9", "_elephc_eval_object_clone_fn");
            emitter.instruction("str x0, [x9]");                                // store the eval dynamic-object clone callback
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(emitter, "r10", "_elephc_eval_object_clone_fn");
            emitter.instruction("mov QWORD PTR [r10], rdi");                    // store the eval dynamic-object clone callback
        }
    }
    emitter.instruction("ret");                                                 // return after installing the optional eval clone hook
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Callback installers retain platform symbol mangling and all three owner hooks on every target.
    #[test]
    fn eval_object_owner_installer_has_all_target_c_abi_symbols() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = crate::codegen_support::platform::Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            match target.arch {
                Arch::AArch64 => emit_aarch64_install_dynamic_object_destructor_hook(&mut emitter),
                Arch::X86_64 => emit_x86_64_install_dynamic_object_destructor_hook(&mut emitter),
            }
            let output = emitter.output();
            let destructor = target.extern_symbol("__elephc_eval_install_dynamic_object_destructor_hook_v2");
            assert_eq!(output.matches(&format!("{destructor}:")).count(), 1, "{name}");
            let legacy = target.extern_symbol("__elephc_eval_install_dynamic_object_destructor_hook");
            assert!(!output.contains(&format!("{legacy}:")), "{name}");
            let symbol = target.extern_symbol("__elephc_eval_install_object_owner_hooks_v2");
            assert_eq!(output.matches(&format!("{symbol}:")).count(), 1, "{name}");
            assert!(output.contains("_elephc_eval_object_gc_child_fn"), "{name}");
            assert!(output.contains("_elephc_eval_object_release_fn"), "{name}");
            assert!(output.contains("_elephc_eval_array_reference_retire_fn"), "{name}");
            let clone_installer = target.extern_symbol("__elephc_eval_install_object_clone_hook_v1");
            assert_eq!(output.matches(&format!("{clone_installer}:")).count(), 1, "{name}");
            assert!(output.contains("_elephc_eval_object_clone_fn"), "{name}");
            let highlight = target.extern_symbol("__elephc_eval_install_highlight_scan_hook_v1");
            assert_eq!(output.matches(&format!("{highlight}:")).count(), 1, "{name}");
            assert!(output.contains("_elephc_highlight_scan_fn"), "{name}");
            assert!(output.contains("_elephc_highlight_release_fn"), "{name}");
            let third_arg_store = match target.arch {
                Arch::AArch64 => "str x2, [x9]",
                Arch::X86_64 => "mov QWORD PTR [r10], rdx",
            };
            assert!(output.contains(third_arg_store), "{name}");
        }
    }
}
