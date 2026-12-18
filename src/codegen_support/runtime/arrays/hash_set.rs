//! Purpose:
//! Connects the native Memoir hash setter to PHP assignment diagnostics.
//!
//! Called from:
//! - The compiler's shared runtime emitter.
//!
//! Key details:
//! - Memoir owns all bucket publication, rehashing and reference replacement.

use crate::codegen_support::emit::Emitter;

/// Emits the native hash setter with the compiler's nullable-reference diagnostic.
pub fn emit_hash_set(emitter: &mut Emitter) {
    elephc_memoir::values::hash_set::emit_hash_set(
        emitter, super::container_refusal_owner::emit_throw,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Mixed variadic hashes preserve boxed invoker markers and update caller storage on every ABI.
    #[test]
    fn hash_set_writes_through_boxed_invoker_reference_markers_on_every_target() {
        for name in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_hash_set(&mut emitter);
            let assembly = emitter.output();
            let prelookup = assembly.find("__rt_hash_get").unwrap();
            let cow = assembly.find("__rt_hash_ensure_unique").unwrap();
            assert!(prelookup < cow, "{name}: shared nullable references must refuse writes before COW consumes the caller owner");
            let update = assembly.split("__rt_hash_set_update:\n").nth(1).unwrap();
            let (marker_branch, write_label, publish, release) = if name == "linux-x86_64" {
                (
                    "je __rt_hash_set_invoker_reference_write_x",
                    "__rt_hash_set_invoker_reference_write_x:",
                    "mov QWORD PTR [r14], r13",
                    "call __rt_decref_mixed",
                )
            } else {
                (
                    "b.eq __rt_hash_set_invoker_reference_write",
                    "__rt_hash_set_invoker_reference_write:",
                    "str x13, [x14]",
                    "bl __rt_decref_mixed",
                )
            };
            assert!(update.contains(marker_branch), "{name}: missing nested marker detection");
            let write_through = update.split(write_label).nth(1).unwrap();
            assert!(write_through.contains("__rt_hash_to_mixed"), "{name}: replacement must be boxed for Mixed caller storage");
            assert!(
                write_through.find(publish).unwrap() < write_through.find(release).unwrap(),
                "{name}: publish replacement before releasing the previous Mixed owner"
            );
            let (tagged_label, tagged_store) = if name == "linux-x86_64" {
                ("__rt_hash_set_invoker_reference_tagged_x:", "mov QWORD PTR [r14 + 8], rax")
            } else {
                ("__rt_hash_set_invoker_reference_tagged:", "str x0, [x14, #8]")
            };
            let tagged = write_through.split(tagged_label).nth(1).unwrap();
            assert!(tagged.contains(tagged_store), "{name}: nullable sources publish their actual PHP tag");
            assert!(tagged.contains("__rt_mixed_unbox"), "{name}: boxed replacements must be decoded");
            assert!(tagged.contains("__rt_decref_mixed"), "{name}: the consumed replacement box must retire");
            let suffix = if name == "linux-x86_64" { "_x" } else { "" };
            for shape in ["tagged", "tagged_box"] {
                let valid = format!("__rt_hash_set_invoker_reference_{shape}_valid{suffix}:");
                let invalid = format!("__rt_hash_set_invoker_reference_{shape}_invalid{suffix}:");
                let guard_end = tagged.find(&invalid).unwrap();
                let publication = tagged.find(&valid).unwrap();
                let rejected = &tagged[guard_end..publication];
                assert!(rejected.find("__rt_tagged_reference_assignment_error_new").unwrap()
                    < rejected.find("__rt_decref_mixed").unwrap(),
                    "{name}: {shape} must root the refusal before destructor cleanup");
                assert!(rejected.find("__rt_decref_mixed").unwrap()
                    < rejected.find("__rt_throw_current").unwrap(),
                    "{name}: {shape} must release a rejected replacement before throwing");
                assert!(!rejected.contains(tagged_store), "{name}: {shape} modified the caller on refusal");
                let guard = &tagged[..guard_end];
                for tag in [elephc_memoir::ValueTag::INT, elephc_memoir::ValueTag::NULL] {
                    let compare = if name == "linux-x86_64" { format!("cmp rax, {tag}") }
                        else { format!("cmp x0, #{tag}") };
                    assert!(guard.contains(&compare), "{name}: {shape} accepts only integer and null tags");
                }
            }
        }
    }
}
