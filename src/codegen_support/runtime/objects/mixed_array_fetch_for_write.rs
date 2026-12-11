//! Purpose:
//! Exposes Memoir's fetch-for-write helpers through the compiler runtime.
//!
//! Called from:
//! - Runtime assembly orchestration and integration tests.
//!
//! Key details:
//! - The compiler integration tests exercise parent attachment and child ownership.

pub use elephc_memoir::values::mixed_array_fetch_for_write::emit_mixed_array_fetch_for_write;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::emit::Emitter;
    use crate::codegen_support::platform::Target;

    /// Every target splits parent hashes and installs detached child cells before nested writes.
    #[test]
    fn nested_write_fetches_separate_and_publish_cells_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_mixed_array_fetch_for_write(&mut emitter);
            let asm = emitter.output();
            let exact_owner_count = if name == "linux-x86_64" {
                "cmp DWORD PTR [r10 - 12], 2"
            } else {
                "cmp w9, #2"
            };
            assert!(asm.contains(exact_owner_count),
                "{name}: detached writes may bypass COW only for one surviving PHP payload owner");
            let indexed = asm.split("__rt_mixed_array_gfw_indexed:\n").nth(1).unwrap()
                .split("__rt_mixed_array_gfw_replace_null:\n").next().unwrap();
            assert!(indexed.contains("__rt_array_to_mixed"), "{name}");
            assert!(indexed.contains("__rt_array_to_mixed_shared"),
                "{name}: pending selections need an in-place conversion entry");
            assert!(indexed.contains("__rt_mixed_clone"), "{name}");
            assert!(indexed.contains("__rt_decref_mixed"), "{name}");
            let hash = asm.split("__rt_mixed_array_gfw_assoc:\n").nth(1).unwrap()
                .split("__rt_mixed_array_gfw_assoc_box:\n").next().unwrap();
            assert!(hash.find("__rt_hash_ensure_unique").unwrap() < hash.find("__rt_hash_get").unwrap(), "{name}");
            assert!(hash.contains("__rt_mixed_clone"), "{name}");
            assert!(hash.contains("__rt_mixed_array_gfw_assoc_install"), "{name}");
            assert!(asm.contains("__rt_hash_set_shared"),
                "{name}: pending selections need an insertion path without a second COW split");
            let typed = asm.split("__rt_mixed_array_gfw_assoc_box:\n").nth(1).unwrap()
                .split("__rt_mixed_array_gfw_assoc_create:\n").next().unwrap();
            assert!(typed.contains("__rt_mixed_from_value"), "{name}");
            assert!(typed.contains("__rt_mixed_array_gfw_assoc_install"), "{name}");
            assert!(!typed.contains("__rt_mixed_array_gfw_return"), "{name}");
            let promote_hash = asm
                .split("__rt_mixed_cell_promote_to_hash_hash:\n")
                .nth(1)
                .unwrap()
                .split("__rt_mixed_cell_promote_to_hash_invalid:\n")
                .next()
                .unwrap();
            let normalize = promote_hash.find("__rt_hash_to_mixed").unwrap();
            let republish = if name == "linux-x86_64" {
                promote_hash.find("mov QWORD PTR [r10 + 8], rax").unwrap()
            } else {
                promote_hash.find("str x0, [x9, #8]").unwrap()
            };
            assert!(normalize < republish, "{name}: {promote_hash}");
        }
    }
}
