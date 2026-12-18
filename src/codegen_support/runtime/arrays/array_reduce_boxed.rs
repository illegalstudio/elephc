//! Purpose:
//! Reduces packed and associative PHP arrays using independently owned Mixed carries.
//!
//! Called from:
//! - The typed ArrayReduce backend through the C argument ABI.
//!
//! Key details:
//! - Consumes a callable descriptor and borrows validated source and initial-value cells.
//! - The fourth ABI argument carries the invocation-site lexical class id to nested callbacks.
//! - A payload snapshot protects iteration against callback writes through COW.
//! - A native exception boundary owns every intermediate, including a pending callback result.

use elephc_memoir::{cleanup::NativeOwnerRelease, frame_owners};
use elephc_memoir::{callables::argument_storage::FramedArguments, exception_state};
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};
use crate::codegen_support::try_handlers::TRY_HANDLER_SLOT_SIZE;
use elephc_memoir::{FrameOffset, cleanup::boundary::CleanupBoundary};

const FRAME: usize = TRY_HANDLER_SLOT_SIZE + 160;
const HANDLER: usize = FRAME - 16;
const CALLBACK: usize = 8;
const SOURCE: usize = 16;
const CARRY: usize = 24;
const INPUT: usize = 32;
const ARGUMENTS: usize = 40;
const NEXT: usize = 48;
const CURSOR: usize = 56;
const PAYLOAD: usize = 64;
const BORROWED_SOURCE: usize = 72;
const BORROWED_INITIAL: usize = 80;
const ENTRY: usize = 112;
const PREVIOUS: usize = 120;
const PENDING: usize = 128;
const INVOCATION_SCOPE: usize = 136;

/// Emits the owned-descriptor, borrowed-source, borrowed-initial reduction entry on every target.
pub fn emit_array_reduce_boxed(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    emitter.blank();
    emitter.label_global("__rt_array_reduce_boxed");
    abi::emit_frame_prologue(emitter, FRAME);
    for (index, offset) in [CALLBACK, BORROWED_SOURCE, BORROWED_INITIAL].into_iter().enumerate() {
        abi::store_at_offset(emitter, abi::int_arg_reg_name(emitter.target, index), offset);
    }
    abi::store_at_offset(
        emitter,
        abi::int_arg_reg_name(emitter.target, 3),
        INVOCATION_SCOPE,
    );
    for offset in [SOURCE, CARRY, INPUT, ARGUMENTS, NEXT, CURSOR, PENDING] {
        clear_slot(emitter, offset);
    }
    install_boundary(emitter);

    // -- retain the source payload separately from the caller's mutable Mixed cell --
    elephc_memoir::values::mixed_from_value::emit_snapshot_with_payload(
        emitter, FrameOffset::new(BORROWED_SOURCE), FrameOffset::new(PAYLOAD), FrameOffset::new(SOURCE),
    );
    abi::load_at_offset(emitter, result, BORROWED_INITIAL);
    elephc_memoir::values::mixed_from_value::emit_snapshot_borrowed_cell(emitter);
    abi::store_at_offset(emitter, result, CARRY);

    // -- the logical iterator handles packed widths, hash holes and insertion order --
    emitter.label("__rt_array_reduce_boxed_loop");
    for (index, offset) in [PAYLOAD, CURSOR].into_iter().enumerate() {
        abi::load_at_offset(emitter, abi::int_arg_reg_name(emitter.target, index), offset);
    }
    abi::emit_call_label(emitter, "__rt_array_iter_next");
    ins(emitter, "cmn x0, #1", "cmp rax, -1");
    ins(emitter, "b.eq __rt_array_reduce_boxed_cleanup", "je __rt_array_reduce_boxed_cleanup");
    abi::store_at_offset(emitter, result, CURSOR);
    let fields = if emitter.target.arch == Arch::AArch64 { ["x3", "x4", "x5"] } else { ["r8", "r9", "r10"] };
    for (index, reg) in fields.into_iter().enumerate() {
        abi::store_at_offset(emitter, reg, ENTRY - index * 8);
    }
    abi::emit_frame_slot_address(emitter, result, ENTRY);
    elephc_memoir::values::mixed_from_value::emit_snapshot_borrowed_cell(emitter);
    abi::store_at_offset(emitter, result, INPUT);
    let arguments = FramedArguments(FrameOffset::new(ARGUMENTS));
    arguments.emit_box_pair(emitter, FrameOffset::new(CARRY), FrameOffset::new(INPUT));
    arguments.emit_invoke_consuming(
        emitter, FrameOffset::new(CALLBACK), FrameOffset::new(INVOCATION_SCOPE),
    );
    abi::store_at_offset(emitter, result, NEXT);
    elephc_memoir::frame_owners::emit_promote_after_release(
        emitter, FrameOffset::new(CARRY), FrameOffset::new(NEXT), NativeOwnerRelease::Boxed,
    );
    abi::emit_jump(emitter, "__rt_array_reduce_boxed_loop");

    // -- clear each owner before release so a destructor throw can resume this cleanup --
    emitter.label("__rt_array_reduce_boxed_cleanup");
    frame_owners::emit_retire_local(emitter, FrameOffset::new(INPUT), NativeOwnerRelease::Boxed);
    frame_owners::emit_retire_local(emitter, FrameOffset::new(ARGUMENTS), NativeOwnerRelease::Dynamic);
    frame_owners::emit_retire_local(emitter, FrameOffset::new(NEXT), NativeOwnerRelease::Boxed);
    frame_owners::emit_retire_local_if_nonzero(
        emitter, FrameOffset::new(PENDING), FrameOffset::new(CARRY),
        NativeOwnerRelease::Boxed, "__rt_array_reduce_boxed_release_sources",
    );
    frame_owners::emit_retire_local(emitter, FrameOffset::new(SOURCE), NativeOwnerRelease::Boxed);
    frame_owners::emit_retire_local(emitter, FrameOffset::new(CALLBACK), NativeOwnerRelease::Callable);
    CleanupBoundary::new(FrameOffset::new(HANDLER)).emit_restore_or_throw(
        emitter, FrameOffset::new(PENDING), FrameOffset::new(PREVIOUS), FRAME, "__rt_array_reduce_boxed_return",
    );
    abi::load_at_offset(emitter, result, CARRY);
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_return(emitter);

    emitter.label("__rt_array_reduce_boxed_caught");
    exception_state::emit_capture_cleanup_throw(emitter, elephc_memoir::FrameOffset::new(PENDING));
    abi::emit_jump(emitter, "__rt_array_reduce_boxed_cleanup");
}

/// Publishes a local handler before snapshot or carry ownership can require unwinding.
fn install_boundary(emitter: &mut Emitter) {
    CleanupBoundary::new(FrameOffset::new(HANDLER)).emit_install_with_previous(
        emitter,
        FrameOffset::new(PREVIOUS),
        "__rt_array_reduce_boxed_caught",
    );
}

/// Clears an owner without clobbering either exception-chain or outgoing callback arguments.
fn clear_slot(emitter: &mut Emitter, offset: usize) {
    elephc_memoir::frame_owners::emit_clear(emitter, elephc_memoir::FrameOffset::new(offset));
}


/// Emits the equivalent instruction for each supported architecture.
fn ins(emitter: &mut Emitter, arm: &str, x86: &str) {
    emitter.instruction(if emitter.target.arch == Arch::AArch64 { arm } else { x86 }); // keep reduction control flow identical across native ABIs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every target roots the carry before callbacks and uses the storage-neutral iterator.
    #[test]
    fn boxed_reduce_roots_dynamic_carries_and_unwinds_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_array_reduce_boxed(&mut emitter);
            let asm = emitter.output();
            let boundary = asm.find(&target.extern_symbol("_setjmp")).unwrap();
            let acquire = asm.find("__rt_mixed_from_value").unwrap();
            let invoke = asm.find("__rt_callable_invoke_owned_args").unwrap();
            assert!(boundary < acquire && acquire < invoke, "{name}");
            assert!(asm.contains("__rt_array_iter_next"), "{name}");
            assert!(asm.contains("__rt_array_reduce_boxed_caught:"), "{name}");
            assert!(asm.contains("__rt_exception_chain"), "{name}");
            assert!(asm.contains("__rt_callable_descriptor_release"), "{name}");
            assert!(asm.contains("__rt_throw_current"), "{name}");
            assert!(!asm.contains("__rt_mixed_clone"), "{name}: stack triples are borrowed");
            if target.arch == Arch::X86_64 {
                assert!(asm.contains("mov rsi, rdx"), "preserve high payload words");
            }
        }
    }
}
