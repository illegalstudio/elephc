//! Purpose:
//! Maps a compiled wrapper return representation to its owned Mixed adapter.
//!
//! Called from:
//! - Wrapper vtable generation and platform runtime emission.
//!
//! Key details:
//! - The vtable selects the adapter before invoking PHP.
//! - Boxing uses the private PHP return marker or the by-reference return lease.

use crate::codegen;
use crate::codegen_support::{abi, emit::Emitter, value_boxing};
use crate::types::{PhpType, is_nullable_pointer_type};

/// One physical callback result and the representative PHP type used to box it.
#[derive(Clone, Copy)]
enum BoxShape {
    Null,
    Int,
    Bool,
    Float,
    String,
    Array,
    Iterable,
    Object,
    Callable,
    Mixed,
    TaggedScalar,
    NullablePointer,
    Resource,
}

impl BoxShape {
    const ALL: [Self; 13] = [
        Self::Null, Self::Int, Self::Bool, Self::Float, Self::String, Self::Array,
        Self::Iterable, Self::Object, Self::Callable, Self::Mixed, Self::TaggedScalar,
        Self::NullablePointer, Self::Resource,
    ];

    /// Maps the implementation signature to the actual return registers.
    fn for_type(ty: &PhpType) -> Self {
        if is_nullable_pointer_type(ty) {
            return Self::NullablePointer;
        }
        if matches!(ty, PhpType::Resource(_)) {
            return Self::Resource;
        }
        match ty.codegen_repr() {
            PhpType::Void | PhpType::Never => Self::Null,
            PhpType::Bool | PhpType::False => Self::Bool,
            PhpType::Float => Self::Float,
            PhpType::Str => Self::String,
            PhpType::Array(_) | PhpType::AssocArray { .. } => Self::Array,
            PhpType::Iterable => Self::Iterable,
            PhpType::Object(_) => Self::Object,
            PhpType::Callable => Self::Callable,
            PhpType::Mixed | PhpType::Union(_) | PhpType::DeclaredCallable => Self::Mixed,
            PhpType::TaggedScalar => Self::TaggedScalar,
            _ => Self::Int,
        }
    }

    /// Supplies a stable symbol suffix and a type with the same physical layout.
    fn representative(self) -> (&'static str, PhpType) {
        match self {
            Self::Null => ("null", PhpType::Void),
            Self::Int => ("int", PhpType::Int),
            Self::Bool => ("bool", PhpType::Bool),
            Self::Float => ("float", PhpType::Float),
            Self::String => ("string", PhpType::Str),
            Self::Array => ("array", PhpType::Array(Box::new(PhpType::Mixed))),
            Self::Iterable => ("iterable", PhpType::Iterable),
            Self::Object => ("object", PhpType::Object("WrapperResult".into())),
            Self::Callable => ("callable", PhpType::Callable),
            Self::Mixed => ("mixed", PhpType::Mixed),
            Self::TaggedScalar => ("tagged_scalar", PhpType::TaggedScalar),
            Self::NullablePointer => ("nullable_pointer", PhpType::Union(vec![
                PhpType::Pointer(None), PhpType::Void,
            ])),
            Self::Resource => ("resource", PhpType::Resource(None)),
        }
    }
}

/// Returns the native boxing entry for the physical method signature.
pub(crate) fn wrapper_box_result_entry(ty: &PhpType, by_ref: bool) -> String {
    let shape = BoxShape::for_type(ty);
    box_symbol(shape.representative().0, by_ref && !matches!(shape, BoxShape::Null))
}

/// Spells the shared adapter label for one representation and return convention.
fn box_symbol(suffix: &str, by_ref: bool) -> String {
    let reference = if by_ref { "ref_" } else { "" };
    format!("__rt_user_wrapper_box_{reference}{suffix}")
}

/// Emits the owned Mixed adapters selected by native wrapper vtables.
pub(super) fn emit_wrapper_result_boxes(emitter: &mut Emitter) {
    for shape in BoxShape::ALL {
        let (suffix, ty) = shape.representative();
        let entry = box_symbol(suffix, false);
        emitter.label_global(&entry);
        abi::emit_frame_prologue(emitter, 16);
        if matches!(shape, BoxShape::Mixed) {
            super::user_wrapper_unbox::emit_own_wrapper_box(emitter, &format!("{entry}_owned"));
        } else {
            value_boxing::emit_box_current_php_return_as_mixed(
                emitter, &ty, &format!("{entry}_owned"), &format!("{entry}_done"),
            );
        }
        abi::emit_frame_restore(emitter, 16);
        abi::emit_return(emitter);

        if !matches!(shape, BoxShape::Null) {
            emitter.label_global(&box_symbol(suffix, true));
            abi::emit_frame_prologue(emitter, 16);
            codegen::emit_boxed_reference_return(emitter, &ty);
            abi::emit_frame_restore(emitter, 16);
            abi::emit_return(emitter);
        }
    }
}
