//! Purpose:
//! Retires one short-lived call operand while exception cleanup walks its scope record.
//!
//! Called from:
//! - The activation-chain walker through the record's unary C callback.
//!
//! Key details:
//! - The argument points to an owning slot, not directly to the payload.
//! - Clearing the slot prevents later PHP-frame cleanup from releasing the owner twice.
//! - Destructor exceptions are chained without escaping the cleanup walker.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Emits the non-escaping unary callback for a temporary owner slot on every native ABI.
pub fn emit_cleanup_call_operand_owner(emitter: &mut Emitter) {
    emit_owner_cleanup_entry(emitter, "__rt_cleanup_call_operand_owner", "__rt_decref_any");
    emit_owner_cleanup_entry(emitter, "__rt_cleanup_call_operand_descriptor", "__rt_callable_descriptor_release");
    emit_constructed_object_cleanup(emitter);
    emit_owner_cleanup_entry(emitter, "__rt_cleanup_call_reference_argument", "__rt_decref_any");
}

/// Emits one bounded cleanup entry with the release discipline of its owning slot.
fn emit_owner_cleanup_entry(emitter: &mut Emitter, label: &str, release: &str) {
    begin_owner_cleanup_entry(emitter, label);
    finish_owner_cleanup_entry(emitter, release);
}

/// Emits the cleanup of a new object whose constructor arguments threw while being released.
///
/// PHP releases that object without running its destructor: the `new` never completed. The slot
/// holds the object itself or the boxed cell around it.
fn emit_constructed_object_cleanup(emitter: &mut Emitter) {
    begin_owner_cleanup_entry(emitter, "__rt_cleanup_constructed_object");
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction("cbz x0, __rt_cleanup_constructed_object_release"); // nothing was constructed yet
        emitter.instruction("mov x9, x0");                                      // start from the value the slot owned
        emitter.instruction("ldrb w11, [x9, #-8]");                             // read the heap kind of that value
        emitter.instruction("cmp w11, #5");                                     // is it a boxed cell around the object?
        emitter.instruction("b.ne __rt_cleanup_constructed_object_mark");       // a raw object carries the destructor state itself
        emitter.instruction("ldr x9, [x9, #8]");                                // follow the cell to its object
        emitter.label("__rt_cleanup_constructed_object_mark");
        emitter.instruction("ldr x11, [x9, #-8]");                              // load the object kind and destructor state
        emitter.instruction("orr x11, x11, #0x4000");                           // an unfinished construction never runs __destruct
        emitter.instruction("str x11, [x9, #-8]");                              // keep that state if another owner outlives the slot
    } else {
        emitter.instruction("test rax, rax");                                   // was an object constructed?
        emitter.instruction("jz __rt_cleanup_constructed_object_release");      // nothing was constructed yet
        emitter.instruction("mov r11, rax");                                    // start from the value the slot owned
        emitter.instruction("cmp BYTE PTR [r11 - 8], 5");                       // is it a boxed cell around the object?
        emitter.instruction("jne __rt_cleanup_constructed_object_mark");        // a raw object carries the destructor state itself
        emitter.instruction("mov r11, QWORD PTR [r11 + 8]");                    // follow the cell to its object
        emitter.label("__rt_cleanup_constructed_object_mark");
        emitter.instruction("or QWORD PTR [r11 - 8], 0x4000");                  // an unfinished construction never runs __destruct
    }
    emitter.label("__rt_cleanup_constructed_object_release");
    finish_owner_cleanup_entry(emitter, "__rt_decref_any");
}

/// Opens a cleanup entry: the owning slot is cleared and its value left in the result register.
fn begin_owner_cleanup_entry(emitter: &mut Emitter, label: &str) {
    emitter.blank();
    emitter.label_global(label);
    abi::emit_frame_prologue(emitter, 16);
    let address = abi::secondary_scratch_reg(emitter);
    abi::emit_reg_move(emitter, address, abi::int_arg_reg_name(emitter.target, 0));
    abi::emit_load_from_address(emitter, abi::int_result_reg(emitter), address, 0);
    abi::emit_store_zero_to_address(emitter, address, 0);
}

/// Releases the value in the result register, chaining a destructor's exception, and returns.
fn finish_owner_cleanup_entry(emitter: &mut Emitter, release: &str) {
    let result = abi::int_result_reg(emitter);
    abi::emit_unary_cleanup_preserving_exception(emitter, release, result);
    abi::emit_frame_restore(emitter, 16);
    abi::emit_return(emitter);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Slot retirement precedes bounded release, including when the payload's destructor throws.
    #[test]
    fn call_operand_cleanup_clears_before_release_on_all_targets() {
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(target).unwrap());
            emit_cleanup_call_operand_owner(&mut emitter);
            let clear = if emitter.target.arch == Arch::AArch64 {
                "str xzr, [x10]"
            } else {
                "mov QWORD PTR [r10], 0"
            };
            let asm = emitter.output();
            assert!(asm.find(clear).unwrap() < asm.find("__rt_cleanup_preserve_exception").unwrap(), "{target}");
            assert!(!asm.contains("__rt_throw_current"), "{target}");
        }
    }

    /// Every target marks the unfinished construction before it releases the object.
    #[test]
    fn constructed_object_cleanup_suppresses_the_destructor_on_all_targets() {
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(target).unwrap());
            emit_constructed_object_cleanup(&mut emitter);
            let mark = if emitter.target.arch == Arch::AArch64 {
                "orr x11, x11, #0x4000"
            } else {
                "or QWORD PTR [r11 - 8], 0x4000"
            };
            let asm = emitter.output();
            assert!(asm.find(mark).unwrap() < asm.find("__rt_cleanup_preserve_exception").unwrap(), "{target}");
        }
    }
}
