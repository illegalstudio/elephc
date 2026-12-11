//! Purpose:
//! Contains native property-unset exceptions before control returns to Rust eval.
//!
//! Called from:
//! - The per-program typed-property unset helper emitter.
//!
//! Key details:
//! - The versioned C entry takes five borrowed arguments and a non-null Throwable output slot.
//! - Native jumps stay below Rust frames, and enclosing exception and diagnostic state is restored.

use elephc_memoir::values::mixed_boxing;
use super::*;
use crate::codegen_support::try_handlers::TRY_HANDLER_SLOT_SIZE;
use elephc_memoir::{FrameOffset, cleanup::boundary::CleanupBoundary};

const FRAME: usize = TRY_HANDLER_SLOT_SIZE + 96;
const HANDLER: usize = FRAME - 16;
const OUTPUT: usize = 48;
const RESULT: usize = 56;
const PREVIOUS: usize = 64;
const THROWN: usize = 72;

/// Emits a C-compatible unset boundary that transfers any escaping Throwable as an owned box.
pub(super) fn emit(module: &Module, emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    let scratch = abi::secondary_scratch_reg(emitter);
    let boundary = CleanupBoundary::new(FrameOffset::new(HANDLER));
    label_c_global(module, emitter, "__elephc_eval_value_typed_property_unset_v2");
    // -- preserve inputs before installing the native jump target below the Rust caller --
    abi::emit_frame_prologue(emitter, FRAME);
    for index in 0..6 {
        abi::store_at_offset(emitter, abi::int_arg_reg_name(emitter.target, index), (index + 1) * 8);
    }
    abi::load_at_offset(emitter, scratch, OUTPUT);
    abi::emit_store_zero_to_address(emitter, scratch, 0);
    boundary.emit_install_with_previous(
        emitter,
        FrameOffset::new(PREVIOUS),
        "__rt_eval_unset_caught",
    );
    for index in 0..5 {
        abi::load_at_offset(emitter, abi::int_arg_reg_name(emitter.target, index), (index + 1) * 8);
    }
    abi::emit_call_label(emitter, "__rt_eval_typed_property_unset");
    abi::store_at_offset(emitter, result, RESULT);
    abi::emit_load_int_immediate(emitter, result, 0);
    abi::store_at_offset(emitter, result, THROWN);
    abi::emit_jump(emitter, "__rt_eval_unset_finish");

    // -- capture the escaping owner before restoring the enclosing native catch state --
    emitter.label("__rt_eval_unset_caught");
    elephc_memoir::exception_state::ACTIVE_EXCEPTION.emit_load(emitter, result);
    abi::store_at_offset(emitter, result, THROWN);
    abi::emit_load_int_immediate(emitter, result, 0);
    abi::store_at_offset(emitter, result, RESULT);
    emitter.label("__rt_eval_unset_finish");
    boundary.emit_restore(emitter);
    abi::load_at_offset(emitter, result, PREVIOUS);
    elephc_memoir::exception_state::ACTIVE_EXCEPTION.emit_publish(emitter, result);
    abi::load_at_offset(emitter, result, THROWN);
    abi::emit_branch_if_int_result_zero(emitter, "__rt_eval_unset_return");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("mov x1, x0");                                  // use the escaping object as the Mixed payload
            elephc_memoir::emit_load_value_tag(emitter, "x0", elephc_memoir::ValueTag::OBJECT);                                  // tag six describes an object value
            emitter.instruction("mov x2, #0");                                  // object values have no second payload word
        }
        Arch::X86_64 => {
            emitter.instruction("mov rdi, rax");                                // use the escaping object as the Mixed payload
            elephc_memoir::emit_load_value_tag(emitter, "eax", elephc_memoir::ValueTag::OBJECT);                                  // tag six describes an object value
            emitter.instruction("xor esi, esi");                                // object values have no second payload word
        }
    }
    mixed_boxing::emit_prepared(emitter);
    abi::load_at_offset(emitter, scratch, OUTPUT);
    abi::emit_store_to_address(emitter, result, scratch, 0);
    abi::load_at_offset(emitter, result, THROWN);
    abi::emit_call_label(emitter, "__rt_decref_any");
    emitter.label("__rt_eval_unset_return");
    abi::load_at_offset(emitter, result, RESULT);
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_return(emitter);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// All targets expose only the versioned ABI and contain throws before transferring boxed ownership.
    #[test]
    fn native_unset_boundary_contains_throws_and_versions_its_output_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let module = Module::new(target);
            let mut emitter = Emitter::new(target);
            emit(&module, &mut emitter);
            let asm = emitter.output();
            assert!(asm.contains(&format!("{}:", target.extern_symbol("__elephc_eval_value_typed_property_unset_v2"))), "{name}");
            assert!(!asm.contains(&format!("{}:", target.extern_symbol("__elephc_eval_value_typed_property_unset"))), "{name}");
            let enter = asm.find(&target.extern_symbol("_setjmp")).unwrap();
            let unset = asm.find("__rt_eval_typed_property_unset").unwrap();
            let caught = asm.find("__rt_eval_unset_caught:").unwrap();
            let boxed = asm.find("__rt_mixed_from_value").unwrap();
            let released = asm.find("__rt_decref_any").unwrap();
            assert!(enter < unset && unset < caught && caught < boxed && boxed < released, "{name}");
            assert!(asm.matches(elephc_memoir::exception_state::ACTIVE_EXCEPTION.symbol()).count() >= 4, "{name}");
        }
    }
}
