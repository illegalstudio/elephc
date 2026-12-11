//! Purpose:
//! Converts boxed join elements through scalar formatting, warnings or native object string hooks.
//!
//! Called from:
//! - The `__rt_implode` runtime emitter.
//!
//! Key details:
//! - Object conversion reuses the formatter's class table and owned-string contract.
//! - PHP callbacks may reset concat scratch, so its published prefix is saved and restored.
//! - The prefix owner is visible to exception unwinding while user code runs.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};
use elephc_memoir::strings::concat_checkpoint::PrefixCheckpoint;

/// Emits a borrowed-box conversion entry that preserves pending join bytes across PHP callbacks.
pub(super) fn emit_implode_element_cast(emitter: &mut Emitter) {
    let result = abi::int_result_reg(emitter);
    let (ptr, len) = abi::string_result_regs(emitter);
    let owner = abi::tertiary_scratch_reg(emitter);
    emitter.blank();
    emitter.label_global("__rt_implode_cast_string");
    abi::emit_frame_prologue(emitter, 64);
    abi::store_at_offset(emitter, result, 8);
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    match emitter.target.arch {
        Arch::AArch64 => {
            elephc_memoir::emit_compare_value_tag(emitter, "x0", elephc_memoir::ValueTag::INDEXED_ARRAY);                                  // indexed arrays may invoke a PHP warning handler
            emitter.instruction("b.eq __rt_implode_cast_object");               // preserve scratch before dispatching the array warning
            elephc_memoir::emit_compare_value_tag(emitter, "x0", elephc_memoir::ValueTag::ASSOC_ARRAY);                                  // associative arrays share the warning-capable conversion
            emitter.instruction("b.eq __rt_implode_cast_object");               // preserve scratch before dispatching the hash warning
            elephc_memoir::emit_compare_value_tag(emitter, "x0", elephc_memoir::ValueTag::OBJECT);                                  // native objects require their PHP string conversion hook
            emitter.instruction("b.eq __rt_implode_cast_object");               // preserve scratch before invoking object code
            elephc_memoir::emit_compare_value_tag(emitter, "x0", elephc_memoir::ValueTag::CALLABLE);                                 // closures use the formatter's catchable conversion error
            emitter.instruction("b.eq __rt_implode_cast_object");               // reject callable objects without silently returning empty text
        }
        Arch::X86_64 => {
            elephc_memoir::emit_compare_value_tag(emitter, "rax", elephc_memoir::ValueTag::INDEXED_ARRAY);                                  // indexed arrays may invoke a PHP warning handler
            emitter.instruction("je __rt_implode_cast_object");                 // preserve scratch before dispatching the array warning
            elephc_memoir::emit_compare_value_tag(emitter, "rax", elephc_memoir::ValueTag::ASSOC_ARRAY);                                  // associative arrays share the warning-capable conversion
            emitter.instruction("je __rt_implode_cast_object");                 // preserve scratch before dispatching the hash warning
            elephc_memoir::emit_compare_value_tag(emitter, "rax", elephc_memoir::ValueTag::OBJECT);                                  // native objects require their PHP string conversion hook
            emitter.instruction("je __rt_implode_cast_object");                 // preserve scratch before invoking object code
            elephc_memoir::emit_compare_value_tag(emitter, "rax", elephc_memoir::ValueTag::CALLABLE);                                 // closures use the formatter's catchable conversion error
            emitter.instruction("je __rt_implode_cast_object");                 // reject callable objects without silently returning empty text
        }
    }
    abi::load_at_offset(emitter, result, 8);
    abi::emit_call_label(emitter, "__rt_mixed_cast_string");
    abi::emit_jump(emitter, "__rt_implode_cast_done");

    emitter.label("__rt_implode_cast_object");
    let prefix = match emitter.target.arch {
        Arch::AArch64 => PrefixCheckpoint { length: "[sp, #32]", owner: "[sp, #24]" },
        Arch::X86_64 => PrefixCheckpoint { length: "[rbp - 16]", owner: "[rbp - 24]" },
    };
    prefix.emit_capture(emitter);
    prefix.emit_save(emitter, "__rt_implode_cast_prefix_saved");
    abi::emit_frame_slot_address(emitter, owner, 24);
    abi::emit_push_call_operand_owner(emitter, owner, false);
    abi::load_at_offset(emitter, result, 8);
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("mov x2, #0");                                  // native join conversion has no interpreter execution context
        }
        Arch::X86_64 => {
            emitter.instruction("mov rsi, rdi");                                // preserve the unboxed object payload as the second C argument
            emitter.instruction("mov rdi, rax");                                // pass the concrete tag as the first C argument
            emitter.instruction("xor edx, edx");                                // native join conversion has no interpreter execution context
        }
    }
    abi::emit_call_label(emitter, "__rt_sprintf_mixed_to_string");
    abi::store_at_offset(emitter, ptr, 32);
    abi::store_at_offset(emitter, len, 40);
    abi::emit_pop_call_operand_owner(emitter);
    prefix.emit_restore(emitter, "__rt_implode_cast_prefix_copy", "__rt_implode_cast_prefix_restored");
    abi::load_at_offset(emitter, ptr, 32);
    abi::load_at_offset(emitter, len, 40);
    emitter.label("__rt_implode_cast_done");
    abi::emit_frame_restore(emitter, 64);
    abi::emit_return(emitter);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every ABI roots the prefix before user conversion and restores it before releasing the copy.
    #[test]
    fn implode_object_cast_preserves_prefix_ownership_on_all_targets() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_implode_element_cast(&mut emitter);
            let asm = emitter.output();
            let publish = asm.find("__rt_cleanup_call_operand_owner").unwrap();
            let invoke = asm.find("__rt_sprintf_mixed_to_string").unwrap();
            let restore = asm.find("__rt_implode_cast_prefix_copy:").unwrap();
            let release = asm.find("__rt_decref_any").unwrap();
            assert!(publish < invoke && invoke < restore && restore < release, "{name}: {asm}");
            assert!(asm.contains("__rt_mixed_cast_string"), "{name}: scalar fallback");
        }
    }
}
