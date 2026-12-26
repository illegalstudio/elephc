//! Purpose:
//! Type tags carried by the runtime `define()` flag so constant reads can reload a
//! conditionally-defined constant with the type its winning declaration actually stored.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::scalar_metadata::lower_define` writes the tag of
//!   the value it stores into the per-name flag word (readers only ever tested zero vs
//!   nonzero, so existing probes keep working).
//! - `crate::ir_lower::expr::constants` maps a read flag tag back to the PHP type the slot
//!   must be loaded with.
//!
//! Key details:
//! - Tags distinguish storage shapes, not just PHP types: `lower_define` stores the value in
//!   its native representation, so the tag must tell the read arm how to reload the slot
//!   (scalar word, float register, string pair, tagged-scalar pair) and how to box it.
//!   Reloading a raw array pointer as a Mixed cell reads the array header as a cell tag and
//!   corrupts the value, so pointer-like payloads do NOT share one tag.
//! - Heap containers (tag 7) reload as `Iterable` so boxing reads the payload's runtime heap
//!   kind (indexed vs associative) instead of stamping a static tag; objects (tag 8) stamp
//!   the object tag; genuine Mixed cells (tag 9) reload as-is with no boxing.

use crate::types::PhpType;

/// Tag written into the `define()` flag word for a stored value of type `ty`.
pub(crate) fn constant_storage_tag(ty: &PhpType) -> i64 {
    match ty {
        // A resource stores as an int word but must reload and box as a resource.
        PhpType::Resource(_) => 10,
        // A nullable-pointer union stores one raw word (0 = null), not a Mixed cell.
        PhpType::Union(_) if crate::types::is_nullable_pointer_type(ty) => 12,
        _ => match ty.codegen_repr() {
            PhpType::Int => 1,
            PhpType::Bool | PhpType::False => 2,
            PhpType::Float => 3,
            PhpType::Str => 4,
            PhpType::Void | PhpType::Never => 5,
            PhpType::TaggedScalar => 6,
            PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Iterable => 7,
            PhpType::Object(_) => 8,
            // Genuine Mixed cells (mixed, non-pointer unions, declared callables) reload as-is.
            PhpType::Mixed | PhpType::Union(_) | PhpType::DeclaredCallable => 9,
            // codegen_repr never returns Resource (it erases to Int); the declared-type arm
            // above already routed resources to tag 10.
            PhpType::Resource(_) => 10,
            PhpType::Callable => 11,
            PhpType::Pointer(_) | PhpType::Buffer(_) | PhpType::Packed(_) | PhpType::Narrow(_) => 12,
        },
    }
}

/// PHP type a constant slot must be loaded with for a flag carrying `tag`.
///
/// `recorded` lists the types the name's compiled declarations registered; tags whose load
/// annotation must preserve runtime detail (tagged-scalar unions, objects, resources, raw
/// pointers) prefer the recorded declaration type, and every other tag has a fixed load type.
/// Tag 7 reloads as `Iterable` so the boxer reads the payload's runtime heap kind, and tag 9
/// reloads as `Mixed` with no boxing because the slot already holds a cell.
pub(crate) fn constant_tag_load_type(tag: i64, recorded: &[PhpType]) -> PhpType {
    let recorded_for = |tag: i64| {
        recorded
            .iter()
            .find(|ty| constant_storage_tag(ty) == tag)
            .cloned()
    };
    match tag {
        1 => PhpType::Int,
        2 => PhpType::Bool,
        3 => PhpType::Float,
        4 => PhpType::Str,
        5 => PhpType::Void,
        6 => recorded_for(6).unwrap_or(PhpType::TaggedScalar),
        7 => PhpType::Iterable,
        8 => recorded_for(8).unwrap_or_else(|| PhpType::Object(String::new())),
        9 => PhpType::Mixed,
        10 => recorded_for(10).unwrap_or(PhpType::Resource(None)),
        11 => PhpType::Callable,
        12 => recorded_for(12).unwrap_or(PhpType::Pointer(None)),
        _ => PhpType::Mixed,
    }
}
