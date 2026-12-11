//! Purpose:
//! Connects Memoir's boxed-key array setter to the compiler's nullable-reference diagnostic.
//!
//! Called from:
//! - The compiler's shared runtime emitter.
//!
//! Key details:
//! - Memoir owns the pending write, storage promotion, and diagnostic unwind leases.

use crate::codegen_support::emit::Emitter;

/// Emits the native mixed-key array setter with the compiler's nullable-reference diagnostic.
pub fn emit_array_set_mixed_key(emitter: &mut Emitter) {
    elephc_memoir::values::array_set_mixed_key::emit_array_set_mixed_key(
        emitter, super::container_refusal_owner::emit_throw,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Arch;
    use crate::codegen_support::platform::Target;

    /// Numeric strings reach the indexed marker guard before any promotion can release storage.
    #[test]
    fn normalized_numeric_string_keys_validate_indexed_markers_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_array_set_mixed_key(&mut emitter);
            let assembly = emitter.output();
            let normalized = assembly.split("__rt_array_set_mixed_key_string_promote:").nth(1).unwrap()
                .split("__rt_array_set_mixed_key_promote_alloc:").next().unwrap();
            assert!(normalized.find("__rt_hash_normalize_key").unwrap()
                < normalized.find("__rt_array_set_mixed_key_int_ready").unwrap(), "{name}: {normalized}");
            assert!(!normalized.contains("__rt_decref_array") && !normalized.contains("__rt_hash_new"),
                "{name}: normalization must not consume a destination owner");
        }
    }

    /// Mixed keys validate nullable marker writes before consuming the original array owner.
    #[test]
    fn nullable_marker_mixed_key_writes_precede_array_promotion_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_array_set_mixed_key(&mut emitter);
            let assembly = emitter.output();
            let selection = assembly.split("__rt_array_set_mixed_key_int_ready:").nth(1).unwrap()
                .split("__rt_array_set_mixed_key_int_plain:").next().unwrap();
            let invalid = selection.find("__rt_array_set_mixed_key_tagged_invalid:").unwrap();
            let valid = selection.find("__rt_array_set_mixed_key_tagged_valid:").unwrap();
            let refusal = &selection[invalid..valid];
            assert!(refusal.find("__rt_tagged_reference_assignment_error_new").unwrap()
                < refusal.find("__rt_decref_mixed").unwrap(), "{name}: {refusal}");
            assert!(refusal.find("__rt_decref_mixed").unwrap()
                < refusal.find("__rt_throw_current").unwrap(), "{name}: {refusal}");
            assert!(!selection.contains("__rt_decref_array") && !selection.contains("__rt_hash_new"),
                "{name}: a refused marker write must leave the destination owner intact");
            assert!(selection.contains("__rt_mixed_unbox"), "{name}: persistent reference replacements need decoding");
            let publication = &selection[valid..];
            let store = match target.arch {
                Arch::AArch64 => "str x0, [x10, #8]",
                Arch::X86_64 => "mov QWORD PTR [r10 + 8], rax",
            };
            assert!(publication.find(store).unwrap() < publication.find("__rt_decref_mixed").unwrap(),
                "{name}: publish both scalar words before retiring the decoded replacement");
            assert!(publication.contains("__rt_array_set_mixed_key_done"), "{name}: return the original array directly");
        }
    }

    /// Every supported target routes packed invoker slots to ownership-safe hash writeback.
    #[test]
    fn append_latest_invoker_promotion_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_array_set_mixed_key(&mut emitter);
            super::super::super::objects::emit_mixed_array_set(&mut emitter);
            super::super::super::system::emit_json_encode_mixed(&mut emitter);
            let asm = emitter.output();
            assert!(asm.contains("__rt_json_encode_mixed_invoker:"), "{name}");
            assert!(asm.contains("__rt_json_encode_mixed_nested:"), "{name}");
            match target.arch {
                Arch::AArch64 => {
                    assert!(asm.contains("cmp x11, #11"), "{name}");
                    assert!(asm.contains("b.ne __rt_array_set_mixed_key_int_promote"), "{name}");
                    assert!(asm.contains("cmp x9, #11\n"), "{name}");
                    assert!(asm.contains("b.eq __rt_mixed_array_set_promote"), "{name}");
                }
                Arch::X86_64 => {
                    assert!(asm.contains("cmp rcx, 11"), "{name}");
                    assert!(asm.contains("jne __rt_array_set_mixed_key_int_promote"), "{name}");
                    assert!(asm.contains("cmp r11, 11"), "{name}");
                    assert!(asm.contains("je __rt_mixed_array_set_promote"), "{name}");
                }
            }
        }
    }
}
