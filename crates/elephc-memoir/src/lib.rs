//! Purpose:
//! Owns Elephc's emitted memory-management helpers and Magician's eval ownership protocols.
//!
//! Called from:
//! - Elephc enables `codegen` and supplies an emitter and target ABI.
//! - Magician enables `runtime` and supplies PHP cells, release callbacks and diagnostics.
//!
//! Key details:
//! - Cargo can build each consumer with just its own feature.
//! - The codegen module forbids unsafe code. Only the eval allocator calls libc directly.

#![deny(unsafe_code)]

#[cfg(any(feature = "codegen", feature = "runtime"))]
mod eval_scope_flags;
#[cfg(any(feature = "codegen", feature = "runtime"))]
pub use eval_scope_flags::EvalScopeFlags;

#[cfg(any(feature = "codegen", feature = "runtime"))]
mod resource_kind;
#[cfg(any(feature = "codegen", feature = "runtime"))]
pub use resource_kind::ResourceKind;
#[cfg(any(feature = "codegen", feature = "runtime"))]
pub mod resource_payload;
#[cfg(feature = "codegen")]
pub use resource_kind::{emit_compare_pgsql_object_range, emit_compare_resource_kind, emit_load_resource_kind};

#[cfg(any(feature = "codegen", feature = "runtime"))]
mod property_reference_type;
#[cfg(any(feature = "codegen", feature = "runtime"))]
pub use property_reference_type::PropertyReferenceType;
#[cfg(feature = "codegen")]
pub use property_reference_type::emit_compare_property_reference_type;

#[cfg(any(feature = "codegen", feature = "runtime"))]
mod value_tags;
#[cfg(any(feature = "codegen", feature = "runtime"))]
mod array_value_type;
#[cfg(any(feature = "codegen", feature = "runtime"))]
pub use array_value_type::ArrayValueType;
#[cfg(feature = "codegen")]
pub use array_value_type::{
    emit_compare_array_value_type, emit_compare_array_value_type_range,
    emit_load_array_value_type, emit_store_array_value_type,
};
#[cfg(any(feature = "codegen", feature = "runtime"))]
pub use value_tags::{
    ARRAY_VALUE_TAGS, REFCOUNTED_VALUE_TAGS, SCALAR_VALUE_TAGS, ValueTag, ValueTagRange,
};
#[cfg(feature = "codegen")]
pub use value_tags::{
    emit_compare_value_tag, emit_compare_value_tag_range, emit_extract_value_tag_from_metadata,
    emit_load_value_tag, emit_select_value_tag, emit_store_value_tag,
    emit_store_value_tag_with_scratch,
};

#[cfg(any(feature = "codegen", feature = "runtime"))]
pub mod owner_layout;

#[cfg(any(feature = "codegen", feature = "runtime"))]
pub mod owner_visitor;

#[cfg(any(feature = "codegen", feature = "runtime"))]
pub mod pcntl_storage;

#[cfg(any(feature = "codegen", feature = "runtime"))]
pub mod native_offset_pairs;

#[cfg(any(feature = "codegen", feature = "runtime"))]
mod raw_pointer_width;
#[cfg(any(feature = "codegen", feature = "runtime"))]
pub use raw_pointer_width::{RawFloatWidth, RawIntegerWidth};

#[cfg(feature = "codegen")]
#[path = "codegen_root.rs"]
mod codegen_root;

#[cfg(feature = "codegen")]
pub use codegen_root::*;

#[cfg(feature = "runtime")]
pub mod cell_retirement;
#[cfg(feature = "runtime")]
pub mod eval_buffers;
#[cfg(feature = "runtime")]
pub mod object_owners;
#[cfg(feature = "runtime")]
pub mod resource_cells;
#[cfg(feature = "runtime")]
pub mod output_handlers;
#[cfg(feature = "runtime")]
pub mod runtime_argument_owner;
#[cfg(feature = "runtime")]
pub mod runtime_shared_storage;
#[cfg(feature = "runtime")]
pub mod runtime_bytes;
#[cfg(feature = "runtime")]
#[allow(unsafe_code)]
pub mod runtime_foreign_owner;
#[cfg(feature = "runtime")]
pub mod runtime_invoker_slots;
#[cfg(feature = "runtime")]
pub mod runtime_leases;
#[cfg(feature = "runtime")]
#[allow(unsafe_code)]
pub mod runtime_opaque_owner;
#[cfg(feature = "runtime")]
#[allow(unsafe_code)]
pub mod runtime_pointer;
#[cfg(feature = "runtime")]
#[allow(unsafe_code)]
pub mod runtime_owner_frame;
#[cfg(feature = "runtime")]
pub mod runtime_owners;
#[cfg(feature = "runtime")]
#[allow(unsafe_code)]
pub mod runtime_owner_out;
