//! Purpose:
//! Contains exceptions raised by a user `__toString()` while Magician compares two values, and
//! by a user error handler while Magician reports a warning.
//!
//! Called from:
//! - The shared eval value bridge emitter on every supported target.
//!
//! Key details:
//! - Both operands are borrowed and a successful result transfers one Mixed owner through an
//!   out slot, which stays untouched when the comparison throws.
//! - The shared boundary returns status two for a throw, which must not unwind through Rust.

use super::{abi, Emitter};
use crate::codegen_support::runtime::exceptions::emit_protected;
use crate::codegen_support::try_handlers::TRY_HANDLER_SLOT_SIZE;

/// Emits the versioned comparison and spaceship entries called by the Rust interpreter.
pub(super) fn emit(emitter: &mut Emitter) {
    let compare = emitter.target.extern_symbol("__elephc_eval_value_compare_v1");
    emit_protected(emitter, &compare, compare_body);
    let spaceship = emitter.target.extern_symbol("__elephc_eval_value_spaceship_v1");
    emit_protected(emitter, &spaceship, spaceship_body);
    let warning = emitter.target.extern_symbol("__elephc_eval_warning_v1");
    emit_protected(emitter, &warning, warning_body);
    emit_skip_to_string_setter(emitter);
}

/// Reports the warning in C arguments zero and one, inside the boundary.
fn warning_body(emitter: &mut Emitter) {
    // -- forward the saved arguments to the Rust warning --
    for index in 0..2 {
        let register = abi::int_arg_reg_name(emitter.target, index);
        abi::emit_load_temporary_stack_slot(emitter, register, TRY_HANDLER_SLOT_SIZE + index * 8);
    }
    let symbol = emitter.target.extern_symbol("__elephc_eval_warning");
    abi::emit_call_label(emitter, &symbol);
}

/// Emits the leaf that stores the flag in C argument zero, read by `__rt_obj_compare_string`
/// and by the object/number notice of `__rt_php_compare`.
fn emit_skip_to_string_setter(emitter: &mut Emitter) {
    let entry = emitter.target.extern_symbol("__elephc_eval_compare_skip_to_string");
    emitter.label_global(&entry);
    let flag = abi::int_arg_reg_name(emitter.target, 0);
    abi::emit_store_reg_to_symbol(emitter, flag, "_rt_compare_skip_to_string", 0);
    abi::emit_return(emitter);
}

/// Compares with the operands and opcode in C arguments zero to two; argument three is the out slot.
fn compare_body(emitter: &mut Emitter) {
    body(emitter, "__elephc_eval_value_compare", 3);
}

/// Orders the operands in C arguments zero and one; argument two is the out slot.
fn spaceship_body(emitter: &mut Emitter) {
    body(emitter, "__elephc_eval_value_spaceship", 2);
}

/// Reloads the retained inputs, runs one comparison wrapper and publishes its boxed result.
fn body(emitter: &mut Emitter, wrapper: &str, inputs: usize) {
    // -- forward the saved arguments to the Rust wrapper --
    for index in 0..inputs {
        let register = abi::int_arg_reg_name(emitter.target, index);
        abi::emit_load_temporary_stack_slot(emitter, register, TRY_HANDLER_SLOT_SIZE + index * 8);
    }
    let symbol = emitter.target.extern_symbol(wrapper);
    abi::emit_call_label(emitter, &symbol);
    let output = abi::symbol_scratch_reg(emitter);
    abi::emit_load_temporary_stack_slot(emitter, output, TRY_HANDLER_SLOT_SIZE + inputs * 8);
    abi::emit_store_to_address(emitter, abi::int_result_reg(emitter), output, 0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every target installs the handler before comparing and reports a throw as a status.
    #[test]
    fn comparisons_contain_native_throwables_on_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit(&mut emitter);
            let asm = emitter.output();
            for wrapper in ["__elephc_eval_value_compare", "__elephc_eval_value_spaceship", "__elephc_eval_warning"] {
                let entry = target.extern_symbol(&format!("{wrapper}_v1"));
                let start = asm.find(&format!("{entry}:\n")).unwrap();
                let caught = asm.find(&format!("{entry}_throw:\n")).unwrap();
                let body = &asm[start..caught];
                let handler = body.find(&target.extern_symbol("_setjmp")).unwrap();
                let call = body.find(&format!(" {}\n", target.extern_symbol(wrapper))).unwrap();
                assert!(handler < call, "{name}: {body}");
            }
            assert!(!asm.contains("__rt_throw_current"), "{name}: a throw must return pending status");
        }
    }
}
