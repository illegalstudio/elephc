//! Purpose:
//! Converts a native reference-returning callable's transferred cell into the invoker's owned value.
//!
//! Called from:
//! - The native descriptor invoker and eval instance/static method bridges.
//!
//! Key details:
//! - The raw return always uses the integer result register, including string and float references.
//! - Boxing acquires the value before the returned cell lease is retired.

use super::{abi, Emitter, PhpType};

/// Copies the referenced value into an owned Mixed return and consumes the callee's cell lease.
pub(crate) fn emit_boxed_reference_return(emitter: &mut Emitter, php_type: &PhpType) {
    let repr = php_type.codegen_repr();
    elephc_memoir::reference_cells::emit_box_returned_cell(emitter, |emitter, cell| {
        super::load_array_element_to_result(emitter, &repr, cell, 0);
        if matches!(repr, PhpType::Mixed | PhpType::Union(_)) {
            abi::emit_call_label(emitter, "__rt_mixed_clone");
        } else {
            // The declared type, so a `?ptr<T>` result boxes address 0 as PHP null.
            super::emit_box_current_value_as_mixed(emitter, php_type);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Descriptor return boxing precedes cell retirement for all supported target ABIs and payload shapes.
    #[test]
    fn descriptor_reference_returns_copy_before_retiring_the_cell() {
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for php_type in [PhpType::Str, PhpType::Float, PhpType::Mixed, PhpType::Int] {
                let mut emitter = Emitter::new(Target::parse(target).unwrap());
                emit_boxed_reference_return(&mut emitter, &php_type);
                let assembly = emitter.output();
                let box_entry = if php_type == PhpType::Mixed { "__rt_mixed_clone" } else { "__rt_mixed_from_value" };
                assert!(assembly.find(box_entry).unwrap() < assembly.find("__rt_reference_cell_release").unwrap(),
                    "{target}: {php_type:?}");
            }
        }
    }
}
