//! Purpose:
//! Wires object-specific runtime helpers for stdClass, Mixed property access, and Mixed array/object indexing.
//! Keeps object helper emitters re-exported for the top-level runtime emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()`.
//!
//! Key details:
//! - Helper names are consumed directly by codegen paths for `stdClass` and JSON-decoded `Mixed` values.

mod call_destructor;
mod shutdown_destructors;
pub(crate) use shutdown_destructors::emit_shutdown_destructors;
mod class_alias;
mod dump_dynamic_props;
mod enum_debug;
mod export_props;
mod handles;
mod magic_set_guard;
mod mixed_array_append;
mod mixed_array_fetch_for_write;
mod mixed_array_get;
mod mixed_object_offset_unset;
mod object_not_array;
mod mixed_array_set;
mod mixed_buffer_access;
mod mixed_cell_autovivify;
mod new_by_name;
mod class_id_by_name;
mod native_debug;
pub(crate) use native_debug::emit_native_debug;
mod debug_info;
mod object_to_array;
mod object_vars;
mod print_r_object;
mod prop_scope_denied;
mod stdclass;
mod stdclass_prop_ref_cell;
mod weak_reference;
mod weak_map;
pub(crate) use weak_map::emit_weak_map;
pub(crate) use weak_reference::emit_weak_reference;

pub(crate) use call_destructor::emit_call_object_destructor;
pub(crate) use class_alias::{emit_class_alias, CLASS_ALIAS_CAPACITY};
pub(crate) use dump_dynamic_props::{
    emit_load_dump_dyn_hash, emit_obj_dump_dyn_props, emit_obj_dyn_prop_at,
};
pub(crate) use enum_debug::{
    emit_obj_enum_case_name, emit_obj_enum_kind, emit_obj_enum_name_offset,
    emit_var_dump_emit_enum_line,
};
pub(crate) use export_props::{
    emit_obj_prop_cast_name, emit_obj_prop_count, emit_obj_prop_name, emit_obj_prop_value,
};
pub(crate) use debug_info::{
    emit_obj_debuginfo_fetch, emit_pr_debuginfo_object, emit_vd_debuginfo_object,
};
pub(crate) use print_r_object::{emit_pr_obj_desc, emit_print_r_object};
pub(crate) use handles::{
    emit_acquire_object_handle, emit_object_handles, object_handle_free_slots,
    object_handle_index_slots,
};
pub(crate) use mixed_array_append::emit_mixed_array_append;
pub(crate) use magic_set_guard::emit_magic_set_guard;
pub(crate) use mixed_array_fetch_for_write::emit_mixed_array_fetch_for_write;
pub(crate) use mixed_array_get::emit_mixed_array_get;
pub(crate) use mixed_object_offset_unset::emit_mixed_object_offset_unset;
pub(crate) use object_not_array::{
    emit_throw_buffer_as_value, emit_throw_object_not_array, emit_throw_serialization_denied, emit_throw_unserialization_denied,
};
pub(crate) use mixed_array_set::emit_mixed_array_set;
pub(crate) use mixed_buffer_access::emit_mixed_buffer_access;
pub(crate) use mixed_cell_autovivify::emit_mixed_cell_autovivify_array;
pub(crate) use new_by_name::emit_new_by_name;
pub(crate) use class_id_by_name::emit_class_id_by_name;
pub(crate) use prop_scope_denied::emit_prop_scope_denied;
pub(crate) use object_to_array::emit_object_to_array;
pub(crate) use object_vars::emit_object_to_hash;
pub(crate) use stdclass_prop_ref_cell::{emit_object_hash_prop_ref_cell, emit_stdclass_prop_ref_cell};
pub(crate) use stdclass::{
    emit_json_encode_stdclass, emit_mixed_property_get, emit_mixed_property_set,
    emit_stdclass_from_hash, emit_stdclass_get, emit_stdclass_new, emit_stdclass_set,
};
