//! Purpose:
//! Wires object-specific runtime helpers for stdClass, Mixed property access, and Mixed array/object indexing.
//! Keeps object helper emitters re-exported for the top-level runtime emitter.
//!
//! Called from:
//! - `crate::runtime::emitters::emit_runtime()`.
//!
//! Key details:
//! - Helper names are consumed directly by codegen paths for `stdClass` and JSON-decoded `Mixed` values.

pub mod call_destructor;
pub mod dump_dynamic_props;
pub mod enum_debug;
pub mod export_props;
pub mod handles;
pub mod magic_set_guard;
pub mod mixed_array_append;
pub mod mixed_array_fetch_for_write;
pub mod mixed_array_get;
pub mod mixed_object_offset_unset;
pub mod object_not_array;
pub mod mixed_array_set;
pub mod mixed_cell_autovivify;
pub mod new_by_name;
pub mod native_debug;
pub use native_debug::emit_native_debug;
pub mod debug_info;
pub mod object_vars;
pub mod print_r_object;
pub mod stdclass;
pub mod weak_reference;
pub mod weak_map;
pub use weak_map::emit_weak_map;
pub use weak_reference::emit_weak_reference;

pub use call_destructor::emit_call_object_destructor;
pub use dump_dynamic_props::{
    emit_load_dump_dyn_hash, emit_obj_dump_dyn_props, emit_obj_dyn_prop_at,
};
pub use enum_debug::{
    emit_obj_enum_case_name, emit_obj_enum_kind, emit_obj_enum_name_offset, emit_obj_is_enum,
    emit_var_dump_emit_enum_line,
};
pub use export_props::{emit_obj_prop_count, emit_obj_prop_name, emit_obj_prop_value};
pub use debug_info::{
    emit_obj_debuginfo_fetch, emit_pr_debuginfo_object, emit_vd_debuginfo_object,
};
pub use print_r_object::{emit_pr_obj_desc, emit_print_r_object};
pub use handles::{
    emit_acquire_object_handle, emit_object_handles, object_handle_free_slots,
    object_handle_index_slots,
};
pub use mixed_array_append::emit_mixed_array_append;
pub use magic_set_guard::emit_magic_set_guard;
pub use mixed_array_fetch_for_write::emit_mixed_array_fetch_for_write;
pub use mixed_array_get::emit_mixed_array_get;
pub use mixed_object_offset_unset::emit_mixed_object_offset_unset;
pub use object_not_array::{
    emit_throw_object_not_array, emit_throw_serialization_denied, emit_throw_unserialization_denied,
};
pub use mixed_array_set::emit_mixed_array_set;
pub use mixed_cell_autovivify::emit_mixed_cell_autovivify_array;
pub use new_by_name::emit_new_by_name;
pub use object_vars::emit_object_to_hash;
pub use stdclass::{
    emit_json_encode_stdclass, emit_mixed_property_get, emit_mixed_property_set,
    emit_stdclass_from_hash, emit_stdclass_get, emit_stdclass_new, emit_stdclass_set,
};
