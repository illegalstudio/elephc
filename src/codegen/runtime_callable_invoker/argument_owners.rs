//! Purpose:
//! Maps PHP invoker arguments to their Memoir owner representation.
//!
//! Called from:
//! - The indexed and associative native invoker argument builders.
//!
//! Key details:
//! - PHP by-value and reference semantics select the appropriate owner kind.

use super::{Emitter, PhpType};
use elephc_memoir::callables::invoker_frame::InvokerArgumentOwnerKind;
pub(super) use elephc_memoir::callables::invoker_frame::InvokerArgumentOwners;

/// Records raw descriptors, copied strings and refcounted argument leases.
pub(super) fn record_pushed(
    owners: &mut InvokerArgumentOwners, index: usize, ty: &PhpType, emitter: &mut Emitter,
) {
    let representation = ty.codegen_repr();
    let kind = match representation {
        PhpType::Callable => InvokerArgumentOwnerKind::Descriptor,
        PhpType::Str => InvokerArgumentOwnerKind::Heap,
        _ if representation.is_refcounted() => InvokerArgumentOwnerKind::Heap,
        _ => return,
    };
    owners.record_pushed(index, kind, emitter);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::abi;
    use crate::codegen::platform::Target;

    /// Returns the ABI offset expected for the indexed owner in the test's base frame.
    fn expected_offset(index: usize) -> usize {
        super::super::INVOKER_BOUNDARY_FRAME_SIZE - 8 + index * 8
    }

    /// The actual invoker argument, return and pending-exception slots remain Fiber edges.
    #[test]
    fn invoker_owner_frames_visit_every_cleanup_slot_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            let owners = InvokerArgumentOwners::new(super::super::INVOKER_BOUNDARY_FRAME_SIZE, 2);
            owners.initialize(&mut emitter);
            owners.link_frame(&mut emitter, "invoker_owners_probe");
            owners.unlink_frame(&mut emitter);
            owners.emit_frame_visitor(&mut emitter, "invoker_owners_probe");
            let assembly = emitter.output();
            assert_eq!(assembly.matches("__rt_gc_frame_owner_slot").count(), 4, "{name}: {assembly}");
            for index in 0..4 {
                let offset = owners.frame_size() - 16 - expected_offset(index);
                assert!(offset >= abi::CALL_OPERAND_OWNER_RECORD_BYTES, "{name}: owner overlaps record");
                let offset = offset - abi::CALL_OPERAND_OWNER_RECORD_BYTES;
                let address = if target.arch == crate::codegen_support::platform::Arch::AArch64 {
                    format!("add x0, x0, #{offset}")
                } else { format!("add rdi, {offset}") };
                assert!(assembly.contains(&address), "{name}: missing slot {index}: {assembly}");
            }
            let data = if target.arch == crate::codegen_support::platform::Arch::AArch64 {
                "mov x0, sp\n    add x0, x0, #48"
            } else { "lea rax, [rsp + 48]" };
            assert!(assembly.contains(data), "{name}: an extended inventory cannot use the compact guard marker");
            assert!(assembly.contains("invoker_owners_probe_cleanup"), "{name}: {assembly}");
            assert!(assembly.contains(elephc_memoir::exception_state::CALL_FRAME_CHAIN.symbol()), "{name}: {assembly}");
        }
    }

    /// Raw callable values retire descriptors, while managed callable reference cells retire cells.
    #[test]
    fn invoker_callable_owners_select_typed_cleanup_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            let mut owners = InvokerArgumentOwners::new(super::super::INVOKER_BOUNDARY_FRAME_SIZE, 2);
            owners.initialize(&mut emitter);
            record_pushed(&mut owners, 0, &PhpType::Callable, &mut emitter);
            record_pushed(&mut owners, 1, &PhpType::Callable, &mut emitter);
            owners.record_pushed_reference(1, &mut emitter);
            owners.finish_return(&mut emitter);
            let normal = emitter.output();
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            owners.release_all(&mut emitter);
            let unwind = emitter.output();
            // Normal cleanup calls the descriptor release once. Unwind cleanup materializes its
            // address once, using one x86_64 instruction or the AArch64 adrp/add pair. Keep each
            // path exact so an extra release cannot hide behind a target-independent lower bound.
            assert_eq!(normal.matches("__rt_callable_descriptor_release").count(), 1, "{name}: {normal}");
            let address_mentions = if name == "linux-x86_64" { 1 } else { 2 };
            assert_eq!(
                unwind.matches("__rt_callable_descriptor_release").count(), address_mentions,
                "{name}: {unwind}"
            );
            assert_eq!(unwind.matches("__rt_cleanup_invoke").count(), 3, "{name}: {unwind}");
        }
    }

    /// All target layouts keep owners outside the exception record and clean both exit paths.
    #[test]
    fn invoker_argument_owners_cover_normal_and_exception_exits() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            let mut owners = InvokerArgumentOwners::new(super::super::INVOKER_BOUNDARY_FRAME_SIZE, 4);
            assert!(expected_offset(0) > super::super::INVOKER_BOUNDARY_BASE_OFFSET);
            assert!(expected_offset(3) <= owners.frame_size() - 16);
            assert!(expected_offset(5) <= owners.frame_size() - 16);
            assert_eq!(owners.frame_size() % 16, 0);
            owners.initialize(&mut emitter);
            record_pushed(&mut owners, 0, &PhpType::Mixed, &mut emitter);
            record_pushed(&mut owners, 1, &PhpType::Array(Box::new(PhpType::Int)), &mut emitter);
            record_pushed(&mut owners, 2, &PhpType::Int, &mut emitter);
            record_pushed(&mut owners, 3, &PhpType::Str, &mut emitter);
            owners.finish_return(&mut emitter);
            owners.release_all(&mut emitter);
            let asm = emitter.output();
            assert!(asm.matches("__rt_decref_any").count() >= 9, "{name}");
            assert_eq!(asm.matches("__rt_cleanup_invoke").count(), 5, "{name}");
        }
    }

    /// Both invoker exits are one call into the shared routines, carrying the descriptor mask.
    #[test]
    fn invoker_exits_call_the_shared_routines_on_every_target() {
        use crate::codegen_support::runtime::{INVOKER_EXIT_ESCAPE, INVOKER_EXIT_NORMAL};
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            let mut owners = InvokerArgumentOwners::new(super::super::INVOKER_BOUNDARY_FRAME_SIZE, 3);
            owners.record_pushed(1, &PhpType::Callable, &mut emitter);
            assert!(owners.shares_exit_routines(), "{name}");
            assert_eq!(owners.descriptor_mask(), 0b10, "{name}: only slot 1 is a raw descriptor");
            let mut normal = Emitter::new(target);
            owners.emit_shared_exit_normal(&mut normal, super::super::INVOKER_BOUNDARY_BASE_OFFSET);
            let mut escape = Emitter::new(target);
            owners.emit_shared_exit_escape(&mut escape, super::super::INVOKER_BOUNDARY_BASE_OFFSET);
            let (normal, escape) = (normal.output(), escape.output());
            for (asm, routine) in [(&normal, INVOKER_EXIT_NORMAL), (&escape, INVOKER_EXIT_ESCAPE)] {
                assert_eq!(asm.matches(routine).count(), 1, "{name}: {asm}");
                assert!(!asm.contains("__rt_decref_any") && !asm.contains("__rt_cleanup_invoke"), "{name}: {asm}");
            }
            let too_many = InvokerArgumentOwners::new(super::super::INVOKER_BOUNDARY_FRAME_SIZE, 64);
            assert!(!too_many.shares_exit_routines(), "{name}: the mask cannot describe 64 owners");
        }
    }

    /// Borrowed native object and iterable parameters still have invoker leases on every target.
    #[test]
    fn invoker_tracks_object_and_iterable_argument_leases() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for ty in [PhpType::Object("LeaseOwner".to_string()), PhpType::Iterable] {
                let mut emitter = Emitter::new(crate::codegen::platform::Target::parse(name).unwrap());
                let mut owners = InvokerArgumentOwners::new(super::super::INVOKER_BOUNDARY_FRAME_SIZE, 1);
                record_pushed(&mut owners, 0, &ty, &mut emitter);
                assert!(!emitter.output().is_empty(), "{name}: {ty:?}");
            }
        }
    }
}
