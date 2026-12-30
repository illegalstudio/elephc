//! Purpose:
//! Dispatches one bounded group of typed builtin runtime targets.
//!
//! Called from:
//! - `super::lower()` while lowering typed EIR runtime calls.
//!
//! Key details:
//! - Dispatch is by enum identity, never by PHP function-name strings.
//! - Extracted bodies remain thin calls into target-aware backend emitters.

use crate::context::FunctionContext;
use crate::Result;
use elephc_ir::{RuntimeFnId, Instruction};

/// Lowers a target owned by bounded dispatch group 12, or returns `None`.
pub fn lower(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: RuntimeFnId,
) -> Option<Result<()>> {
    match target {
        RuntimeFnId::ArrayPtrSeek => Some({
            crate::lower_inst::builtins::arrays::lower_array_ptr_seek(ctx, inst)
        }),
        RuntimeFnId::ArrayPtrKey => Some({
            crate::lower_inst::builtins::arrays::lower_array_ptr_key(ctx, inst)
        }),
        RuntimeFnId::ArrayPtrValue => Some({
            crate::lower_inst::builtins::arrays::lower_array_ptr_value(ctx, inst)
        }),
        RuntimeFnId::BaseConvert => Some({
            crate::lower_inst::builtins::strings::lower_base_convert(ctx, inst)
        }),
        RuntimeFnId::ChunkSplit => Some({
            crate::lower_inst::builtins::strings::lower_chunk_split(ctx, inst)
        }),
        RuntimeFnId::ChunkSplitLen => Some({
            crate::lower_inst::builtins::strings::lower_chunk_split_len(ctx, inst)
        }),
        RuntimeFnId::StrWordCount => Some({
            crate::lower_inst::builtins::strings::lower_str_word_count(ctx, inst)
        }),
        RuntimeFnId::CountChars => Some({
            crate::lower_inst::builtins::strings::lower_count_chars(ctx, inst)
        }),
        RuntimeFnId::CountCharsDistinct => Some({
            crate::lower_inst::builtins::strings::lower_count_chars_distinct(ctx, inst)
        }),
        RuntimeFnId::Strtr => Some({
            crate::lower_inst::builtins::strings::lower_strtr(ctx, inst)
        }),
        RuntimeFnId::MethodExists => Some({
            crate::lower_inst::builtins::lower_member_exists(
                ctx,
                inst,
                "method_exists",
            )
        }),
        RuntimeFnId::PropertyExists => Some({
            crate::lower_inst::builtins::lower_member_exists(
                ctx,
                inst,
                "property_exists",
            )
        }),
        RuntimeFnId::System => Some({
            crate::lower_inst::builtins::system::lower_system(ctx, inst)
        }),
        RuntimeFnId::Time => Some({
            crate::lower_inst::builtins::system::lower_time(ctx, inst)
        }),
        RuntimeFnId::Unserialize => Some({
            crate::lower_inst::builtins::serialize::lower_unserialize(ctx, inst)
        }),
        RuntimeFnId::ElephcUnserializeStoreProperty => Some({
            crate::lower_inst::builtins::object_props::lower_unserialize_store_property(
                ctx, inst,
            )
        }),
        RuntimeFnId::Usleep => Some({
            crate::lower_inst::builtins::system::lower_usleep(ctx, inst)
        }),
        RuntimeFnId::ElephcPgRuntimeFetch => Some(crate::lower_inst::builtins::eval::lower_pgsql_runtime_fetch(ctx, inst)),
        RuntimeFnId::ElephcPgHydrateProperty => Some(crate::lower_inst::builtins::object_props::lower_pgsql_hydrate_property(ctx, inst)),
        RuntimeFnId::ElephcPgWeakConnection => Some(crate::lower_inst::builtins::io::pgsql_weak::lower(ctx, inst)),
        RuntimeFnId::ElephcPgLegacyHandle => Some(crate::lower_inst::builtins::io::pgsql_legacy::lower(ctx, inst)),
        RuntimeFnId::GetResourceId => Some({
            crate::lower_inst::builtins::types::lower_get_resource_id(ctx, inst)
        }),
        RuntimeFnId::GetResourceType => Some({
            crate::lower_inst::builtins::types::lower_get_resource_type(ctx, inst)
        }),
        RuntimeFnId::Gettype => Some({
            crate::lower_inst::builtins::lower_gettype(ctx, inst)
        }),
        RuntimeFnId::IntvalBase => Some({
            crate::lower_inst::builtins::types::lower_intval_base(ctx, inst)
        }),
        RuntimeFnId::IsCallable => Some({
            crate::lower_inst::builtins::lower_is_callable(ctx, inst)
        }),
        RuntimeFnId::IsFinite => Some({
            crate::lower_inst::builtins::math::lower_is_finite(ctx, inst)
        }),
        RuntimeFnId::IsInfinite => Some({
            crate::lower_inst::builtins::math::lower_is_infinite(ctx, inst)
        }),
        RuntimeFnId::IsNan => Some({
            crate::lower_inst::builtins::math::lower_is_nan(ctx, inst)
        }),
        RuntimeFnId::IsNumeric => Some({
            crate::lower_inst::builtins::is_numeric::lower_is_numeric(ctx, inst)
        }),
        RuntimeFnId::Settype => Some({
            crate::lower_inst::builtins::types::lower_settype(ctx, inst)
        }),
        _ => None,
    }
}
