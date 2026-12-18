//! Purpose:
//! Emits core runtime helpers for scope-only literal eval AOT fragments.
//! Provides a small materialized name-to-Mixed-cell map without linking the
//! optional Rust eval interpreter bridge.
//!
//! Called from:
//! - `crate::codegen::runtime::emitters::emit_runtime()` when `eval_scope` is
//!   needed without `eval_bridge`.
//!
//! Key details:
//! - Memoir emits the native storage and its accessor ABI.
//! - Elephc supplies eval statuses and the scope-only type validator.

use elephc_memoir::EvalScopeFlags;
use elephc_memoir::values::eval_scope_storage;

use crate::codegen::emit::Emitter;
use crate::codegen::platform::Arch;

const EVAL_STATUS_OK: i64 = 0;
const EVAL_STATUS_RUNTIME_FATAL: i64 = 2;

/// Emits the target-specific eval-scope core helper surface.
pub(crate) fn emit_eval_scope_runtime(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: eval scope core helpers ---");
    eval_scope_storage::emit_lifecycle(emitter, EvalScopeFlags::OWNED);
    eval_scope_storage::emit_access(
        emitter,
        EVAL_STATUS_OK,
        EVAL_STATUS_RUNTIME_FATAL,
    );
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64_eval_scope_native_type(emitter),
        Arch::X86_64 => emit_x86_64_eval_scope_native_type(emitter),
    }
}

/// Emits the scope-only native-type validator stub.
///
/// Literal AOT eval does not enter Magician, so no interpreter assignment can violate a native
/// local's declared object type. The shared barrier still calls the bridge ABI, and this stub
/// keeps that surface link-complete while reporting success.
fn emit_aarch64_eval_scope_native_type(emitter: &mut Emitter) {
    label_c_global(emitter, "__elephc_eval_scope_native_type_v1");
    emitter.instruction(&format!("mov x0, #{}", EVAL_STATUS_OK));               // scope-only barriers have no interpreter write to validate
    emitter.instruction("ret");                                                 // return the successful eval status
}

/// Emits the x86_64 scope-only native-type validator stub.
fn emit_x86_64_eval_scope_native_type(emitter: &mut Emitter) {
    label_c_global(emitter, "__elephc_eval_scope_native_type_v1");
    emitter.instruction(&format!("mov eax, {}", EVAL_STATUS_OK));               // scope-only barriers have no interpreter write to validate
    emitter.instruction("ret");                                                 // return the successful eval status
}

/// Emits a global label with platform C-symbol mangling.
fn label_c_global(emitter: &mut Emitter, name: &str) {
    let symbol = emitter.target.extern_symbol(name);
    emitter.label_global(&symbol);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen::platform::Target;

    /// Eval-scope flag loads use the 32-bit C ABI width on every supported target.
    #[test]
    fn eval_scope_flag_load_uses_abi_width_on_all_targets() {
        for name in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_eval_scope_runtime(&mut emitter);
            let arch = emitter.target.arch;
            let assembly = emitter.output();
            let expected = match arch {
                Arch::AArch64 => "ldr w10, [x9, #32]",
                Arch::X86_64 => "mov r10d, DWORD PTR [r9 + 32]",
            };

            assert!(assembly.contains(expected), "{name}");
            assert!(!assembly.contains("mov r10d, QWORD PTR [r9 + 32]"), "{name}");
        }
    }
}
