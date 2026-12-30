//! Purpose:
//! Exposes Memoir's native resource-id hash table emitter.
//!
//! Called from:
//! - Runtime assembly orchestration and resource ABI integration tests.
//!
//! Key details:
//! - Tests check ids for both open and closed resource payloads.

pub(crate) use elephc_memoir::values::resource_ids::emit_resource_ids;
#[cfg(test)]
use elephc_memoir::values::resource_weak::RESOURCE_ID_TABLE_SLOTS;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::{emit::Emitter, platform::{Arch, Platform, Target}};
    use elephc_memoir::values::resource_ids::{ResourcePayloadRegister, emit_find_payload_by_id};

    /// Both reverse lookup ABIs branch on an absent id before loading a payload.
    #[test]
    fn resource_id_reverse_lookup_preserves_both_output_abis() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            for output in [ResourcePayloadRegister::FirstArgument, ResourcePayloadRegister::Scratch] {
                let mut emitter = Emitter::new(target);
                let payload = emit_find_payload_by_id(&mut emitter, output, "lookup", "missing");
                let expected = match (target.arch, output) {
                    (Arch::AArch64, ResourcePayloadRegister::FirstArgument) => "x0",
                    (Arch::AArch64, ResourcePayloadRegister::Scratch) => "x12",
                    (Arch::X86_64, ResourcePayloadRegister::FirstArgument) => "rdi",
                    (Arch::X86_64, ResourcePayloadRegister::Scratch) => "rax",
                };
                assert_eq!(payload, expected, "{name}");
                let assembly = emitter.output();
                let absent = if target.arch == Arch::AArch64 { "b.hs missing" } else { "jae missing" };
                assert!(assembly.find(absent).unwrap() < assembly.find("lookup_found:").unwrap(), "{name}");
            }
        }
    }

    /// The slot count must stay a power of two: both helpers reduce the hash with a
    /// single `and` against `SLOTS - 1`, which is only a modulo for powers of two.
    #[test]
    fn table_slot_count_is_a_power_of_two() {
        assert!(RESOURCE_ID_TABLE_SLOTS.is_power_of_two());
        assert!(RESOURCE_ID_TABLE_SLOTS >= 64);
    }

    /// Verifies both architectures emit both entry points.
    #[test]
    fn emits_both_entry_points_on_both_targets() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new(target);
            emit_resource_ids(&mut emitter);
            let asm = emitter.output();
            assert!(asm.contains("__rt_resource_id_mint:"), "{target:?}");
            assert!(asm.contains("__rt_resource_id_of:"), "{target:?}");
        }
    }

    /// Pins the AArch64 closed-handle arm of `__rt_resource_id_of`: a payload with bit
    /// 63 set is a `-id` sentinel stamped by `fclose`/`pclose`/`closedir`, and must be
    /// negated back into the id it carries.
    ///
    /// php-src leaves `zend_resource.handle` alone on close, so under 8.5.6
    /// `fclose($r); echo "$r";` still prints `Resource id #5` and
    /// `get_resource_id($r)` still answers 5. The bare `-1` sentinel this replaced had
    /// no such arm: every display of a closed handle missed the table, minted, printed
    /// `Resource id #6` and shifted the next `fopen()` to 7.
    #[test]
    fn aarch64_reports_the_id_a_closed_handle_carries() {
        let mut emitter = Emitter::new(Target::new(Platform::MacOS, Arch::AArch64));
        emit_resource_ids(&mut emitter);
        let asm = emitter.output();
        assert!(asm.contains("tbnz x0, #63, __rt_resource_id_of_closed"), "{asm}");
        assert!(asm.contains("__rt_resource_id_of_closed:\n"), "{asm}");
        assert!(asm.contains("neg x0, x0"), "{asm}");
    }

    /// Pins the same closed-handle arm on x86_64, so the two targets cannot drift.
    #[test]
    fn x86_64_reports_the_id_a_closed_handle_carries() {
        let mut emitter = Emitter::new(Target::new(Platform::Linux, Arch::X86_64));
        emit_resource_ids(&mut emitter);
        let asm = emitter.output();
        assert!(asm.contains("js __rt_resource_id_of_closed_x86"), "{asm}");
        assert!(asm.contains("__rt_resource_id_of_closed_x86:\n"), "{asm}");
        assert!(asm.contains("neg rax"), "{asm}");
    }

    /// The closed-handle arm must reach the epilogue WITHOUT probing or minting: it may
    /// not read `_resource_id_next`, or a program that merely displays a closed handle
    /// would still steal the id the next `fopen()` is owed.
    #[test]
    fn the_closed_handle_arm_never_mints_on_either_target() {
        for (target, label, end) in [
            (
                Target::new(Platform::MacOS, Arch::AArch64),
                "__rt_resource_id_of_closed:\n",
                "__rt_resource_id_of_lookup:\n",
            ),
            (
                Target::new(Platform::Linux, Arch::X86_64),
                "__rt_resource_id_of_closed_x86:\n",
                "__rt_resource_id_of_lookup_x86:\n",
            ),
        ] {
            let mut emitter = Emitter::new(target);
            emit_resource_ids(&mut emitter);
            let asm = emitter.output();
            let arm = asm
                .split(label)
                .nth(1)
                .unwrap_or_else(|| panic!("missing closed arm for {target:?}:\n{asm}"));
            let arm = arm.split(end).next().expect("closed arm precedes the lookup");
            assert!(
                !arm.contains("_resource_id_next"),
                "closed handles must not mint a fresh id ({target:?}):\n{arm}"
            );
            assert!(
                !arm.contains("_resource_id_keys") && !arm.contains("_resource_id_vals"),
                "closed handles must not probe the table ({target:?}):\n{arm}"
            );
        }
    }

    /// The AArch64 helpers must never end a body with `ret` after an internal `bl`,
    /// and in fact contain no `bl` at all: they are leaf helpers so the call sites
    /// (including `__rt_mixed_from_value`, mid-allocation) cannot lose `x30`.
    #[test]
    fn aarch64_helpers_are_leaf_helpers() {
        let mut emitter = Emitter::new(Target::new(Platform::MacOS, Arch::AArch64));
        emit_resource_ids(&mut emitter);
        let asm = emitter.output();
        assert!(!asm.contains("    bl "), "resource-id helpers must stay leaf helpers:\n{asm}");
    }
}
