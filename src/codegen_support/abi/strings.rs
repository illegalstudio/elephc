//! Purpose:
//! Converts borrowed boxed values into independently owned native string results.
//!
//! Called from:
//! - Descriptor argument coercion and typed static-property stores.
//!
//! Key details:
//! - Input is a borrowed Mixed cell in the integer result register.
//! - Memoir adopts an owned cast or persists the borrowed bytes.
//! - Callers supply a unique label and remain responsible for the source box owner.

pub use elephc_memoir::values::mixed_transfer::emit_owned_mixed_string;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::{emit::Emitter, platform::{Arch, Target}};

    /// An owned cast bypasses the borrowed result's copy on every supported target.
    #[test]
    fn mixed_string_conversion_persists_exactly_once_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_owned_mixed_string(&mut emitter, "owned_payload");
            let asm = emitter.output();
            let adopt = match target.arch {
                Arch::AArch64 => "cbnz x15, owned_payload",
                Arch::X86_64 => "jnz owned_payload",
            };
            assert_eq!(asm.matches("__rt_str_persist").count(), 1, "{name}: {asm}");
            assert_eq!(asm.matches("__rt_mixed_cast_string").count(), 1, "{name}: {asm}");
            assert!(asm.find("__rt_mixed_cast_string").unwrap() < asm.find(adopt).unwrap(), "{name}: {asm}");
            assert!(asm.find(adopt).unwrap() < asm.find("__rt_str_persist").unwrap(), "{name}: {asm}");
            assert!(asm.find("__rt_str_persist").unwrap() < asm.find("owned_payload:").unwrap(), "{name}: {asm}");
        }
    }
}
