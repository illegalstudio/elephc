//! Purpose:
//! Maps checked legacy hook types to Memoir's native return representations.
//!
//! Called from:
//! - User metadata emission.
//!
//! Key details:
//! - Tentative PHP return hints permit every storage shape, including omitted hints.
//! - The checked storage representation determines the callback's native result.

use crate::types::PhpType;
use elephc_memoir::interop::serializable::SerializableReturnAbi;

/// Selects cleanup and runtime validation from the checked native storage representation.
pub(super) fn return_abi(ty: &PhpType) -> SerializableReturnAbi {
    match ty.codegen_repr() {
        PhpType::Str => SerializableReturnAbi::String,
        PhpType::Mixed | PhpType::Union(_) => SerializableReturnAbi::Mixed,
        PhpType::Void | PhpType::Never => SerializableReturnAbi::Null,
        PhpType::TaggedScalar => SerializableReturnAbi::TaggedScalar,
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Object(_) | PhpType::Callable | PhpType::Iterable => SerializableReturnAbi::Heap,
        _ => SerializableReturnAbi::Scalar,
    }
}
