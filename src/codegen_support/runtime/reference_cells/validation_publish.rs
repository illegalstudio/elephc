//! Purpose:
//! Integrates Memoir's native reference publication transaction with compiler TypeError metadata.
//!
//! Called from:
//! - Native reference publishers with the explicit validation capability enabled.
//!
//! Key details:
//! - Memoir owns rooting, validation, commit and cleanup order.
//! - The compiler supplies only the PHP-visible conflict exception allocation metadata.

use super::*;

/// Emits the generic owner transaction and its compiler-specific conflict allocator.
pub(in crate::codegen_support::runtime) fn emit(emitter: &mut Emitter) {
    elephc_memoir::reference_cells::native_validation_publish::emit(emitter);
    emit_reference_error_allocator(
        emitter,
        "__rt_reference_conflict_error_new",
        "_spl_type_error_class_id",
        "_native_reference_conflict_msg",
        NATIVE_REFERENCE_CONFLICT_MSG.len() as i64,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// All native ABIs root the same original input and unlink every lease before returning status.
    #[test]
    fn native_reference_publisher_roots_original_rhs_and_contains_every_exit() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit(&mut emitter);
            let assembly = emitter.output();
            let snapshot = assembly.find("__rt_mixed_clone").unwrap();
            let validate = assembly.find("__rt_reference_validate_native").unwrap();
            let commit = assembly.find("__rt_reference_commit_native").unwrap();
            let conflict = assembly.find("__rt_reference_conflict_error_new").unwrap();
            let cleanup = assembly.find("__rt_reference_publish_native_cleanup:").unwrap();
            assert!(snapshot < validate && validate < commit && commit < conflict && conflict < cleanup, "{name}");
            assert!(assembly.contains("_spl_type_error_class_id"), "{name}: conflict owns a TypeError before snapshot retirement");
            assert_eq!(assembly.matches("__rt_reference_validation_pin_enter").count(), 2, "{name}");
            assert_eq!(assembly.matches("__rt_reference_validation_pin_take").count(), 2, "{name}");
            assert_eq!(assembly.matches("__rt_reference_validation_release").count(), 3, "{name}");
            assert!(!assembly.contains("__rt_throw_current"), "{name}: the owner removes stack roots before a PHP exit");
        }
    }
}
