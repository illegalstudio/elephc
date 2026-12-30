//! Purpose:
//! Preserves compiler imports and tests for Memoir boxed-value ownership.
//!
//! Called from:
//! - Compiler runtime emission and memory integration tests.
//!
//! Key details:
//! - Assembly implementation lives in the Memoir codegen feature.

pub use elephc_memoir::cleanup_preserve::*;

#[cfg(test)]
use crate::codegen_support::{emit::Emitter};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// An older exception selects preservation before ordinary source cleanup can propagate.
    #[test]
    fn normal_object_retirement_checks_pending_state_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            for pic in [false, true] {
                let mut emitter = Emitter::new(target);
                emitter.pic_data_refs = pic;
                emit_normal_object_retirement_gate(&mut emitter, "normal_owner_protected", "normal_owner_done");
                let asm = emitter.output();
                let pending = asm.find(elephc_memoir::exception_state::ACTIVE_EXCEPTION.symbol()).unwrap();
                let direct = asm.find("__rt_decref_object").unwrap();
                let protected = asm.find("normal_owner_protected:").unwrap();
                assert!(pending < direct && direct < protected, "{name}, pic={pic}");
                assert!(asm.contains("normal_owner_done"), "{name}, pic={pic}");
                assert!(!asm.contains("setjmp"), "{name}, pic={pic}");
            }
            let mut extension = Emitter::new(target);
            extension.phpext_output = true;
            for mut emitter in [Emitter::new_cdylib(target), Emitter::new_staticlib(target), extension] {
                emit_normal_object_retirement_gate(&mut emitter, "normal_owner_protected", "normal_owner_done");
                assert!(emitter.output().is_empty(), "{name}: retain the host boundary");
            }
        }
    }

    /// Every ABI republishes the pending chain and returns the independent newly-caught flag.
    #[test]
    fn frame_cleanup_preserves_the_pending_chain_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_cleanup_preserve_exception(&mut emitter);
            let arch = emitter.target.arch;
            let asm = emitter.output();
            let invoke = asm.find("__rt_cleanup_invoke").unwrap();
            let publish = asm.rfind(elephc_memoir::exception_state::ACTIVE_EXCEPTION.symbol()).unwrap();
            let (caught_store, caught_reload) = match arch {
                crate::codegen_support::platform::Arch::AArch64 => (
                    "stur x0, [x29, #-32]",
                    "ldur x0, [x29, #-32]",
                ),
                crate::codegen_support::platform::Arch::X86_64 => {
                    (
                        "mov QWORD PTR [rbp - 32], rax",
                        "mov rax, QWORD PTR [rbp - 32]",
                    )
                }
            };
            let save = asm.find(caught_store).unwrap();
            let reload = asm.rfind(caught_reload).unwrap();
            assert!(asm.find(elephc_memoir::exception_state::ACTIVE_EXCEPTION.symbol()).unwrap() < invoke, "{name}");
            assert!(invoke < save && save < publish && publish < reload, "{name}");
            assert!(!asm.contains("__rt_throw_current"), "{name}");
        }
    }
}
