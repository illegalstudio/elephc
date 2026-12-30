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

/// Lowers a target owned by bounded dispatch group 00, or returns `None`.
pub fn lower(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: RuntimeFnId,
) -> Option<Result<()>> {
    match target {
        RuntimeFnId::ArrayAll => Some({
            crate::lower_inst::builtins::arrays::lower_array_all(ctx, inst)
        }),
        RuntimeFnId::ArrayAny => Some({
            crate::lower_inst::builtins::arrays::lower_array_any(ctx, inst)
        }),
        RuntimeFnId::ArrayChunk => Some({
            crate::lower_inst::builtins::arrays::lower_array_chunk(ctx, inst)
        }),
        RuntimeFnId::ArrayColumn => Some({
            crate::lower_inst::builtins::arrays::lower_array_column(ctx, inst)
        }),
        RuntimeFnId::ArrayCombine => Some({
            crate::lower_inst::builtins::arrays::lower_array_combine(ctx, inst)
        }),
        RuntimeFnId::ArrayDiff => Some({
            crate::lower_inst::builtins::arrays::lower_array_diff(ctx, inst)
        }),
        RuntimeFnId::ArrayCountValues => Some({
            crate::lower_inst::builtins::arrays::lower_array_count_values(ctx, inst)
        }),
        RuntimeFnId::ArrayDiffAssoc => Some({
            crate::lower_inst::builtins::arrays::lower_array_diff_assoc(ctx, inst)
        }),
        RuntimeFnId::ArrayDiffKey => Some({
            crate::lower_inst::builtins::arrays::lower_array_diff_key(ctx, inst)
        }),
        RuntimeFnId::ArrayFill => Some({
            crate::lower_inst::builtins::arrays::lower_array_fill(ctx, inst)
        }),
        RuntimeFnId::ArrayFillKeys => Some({
            crate::lower_inst::builtins::arrays::lower_array_fill_keys(ctx, inst)
        }),
        RuntimeFnId::ArrayFilter => Some({
            crate::lower_inst::builtins::arrays::lower_array_filter(ctx, inst)
        }),
        RuntimeFnId::ArrayFind => Some({
            crate::lower_inst::builtins::arrays::lower_array_find(ctx, inst)
        }),
        RuntimeFnId::ArrayFindKey => Some({
            crate::lower_inst::builtins::arrays::lower_array_find_key(ctx, inst)
        }),
        RuntimeFnId::ArrayFirst => Some({
            crate::lower_inst::builtins::arrays::lower_array_first(ctx, inst)
        }),
        RuntimeFnId::ArrayFlip => Some({
            crate::lower_inst::builtins::arrays::lower_array_flip(ctx, inst)
        }),
        RuntimeFnId::ArrayIntersect => Some({
            crate::lower_inst::builtins::arrays::lower_array_intersect(ctx, inst)
        }),
        RuntimeFnId::ArrayIntersectAssoc => Some({
            crate::lower_inst::builtins::arrays::lower_array_intersect_assoc(ctx, inst)
        }),
        RuntimeFnId::ArrayIntersectKey => Some({
            crate::lower_inst::builtins::arrays::lower_array_intersect_key(ctx, inst)
        }),
        RuntimeFnId::ArrayIsList => Some({
            crate::lower_inst::builtins::arrays::lower_array_is_list(ctx, inst)
        }),
        RuntimeFnId::ArrayKeyExists => Some({
            crate::lower_inst::builtins::arrays::lower_array_key_exists(ctx, inst)
        }),
        RuntimeFnId::ArrayKeyFirst => Some({
            crate::lower_inst::builtins::arrays::lower_array_key_first(ctx, inst)
        }),
        RuntimeFnId::ArrayKeyLast => Some({
            crate::lower_inst::builtins::arrays::lower_array_key_last(ctx, inst)
        }),
        RuntimeFnId::ArrayKeys => Some({
            crate::lower_inst::builtins::arrays::lower_array_keys(ctx, inst)
        }),
        RuntimeFnId::ArrayLast => Some({
            crate::lower_inst::builtins::arrays::lower_array_last(ctx, inst)
        }),
        RuntimeFnId::ArrayMap => Some({
            crate::lower_inst::builtins::arrays::lower_array_map(ctx, inst)
        }),
        RuntimeFnId::ArrayMerge => Some({
            crate::lower_inst::builtins::arrays::lower_array_merge(ctx, inst)
        }),
        RuntimeFnId::ArrayMergeRecursive => Some({
            crate::lower_inst::builtins::arrays::lower_array_merge_recursive(ctx, inst)
        }),
        RuntimeFnId::ArrayMultisort => Some({
            crate::lower_inst::builtins::arrays::lower_array_multisort(ctx, inst)
        }),
        RuntimeFnId::ArrayPad => Some({
            crate::lower_inst::builtins::arrays::lower_array_pad(ctx, inst)
        }),
        RuntimeFnId::ArrayPop => Some({
            crate::lower_inst::builtins::arrays::lower_array_pop(ctx, inst)
        }),
        RuntimeFnId::ArrayProduct => Some({
            crate::lower_inst::builtins::arrays::lower_array_product(ctx, inst)
        }),
        RuntimeFnId::ArrayPush => Some({
            crate::lower_inst::builtins::arrays::lower_array_push(ctx, inst)
        }),
        RuntimeFnId::ArrayReduce => Some({
            crate::lower_inst::builtins::arrays::lower_array_reduce(ctx, inst)
        }),
        RuntimeFnId::ArrayReplace => Some({
            crate::lower_inst::builtins::arrays::lower_array_replace(ctx, inst)
        }),
        RuntimeFnId::ArrayReplaceRecursive => Some({
            crate::lower_inst::builtins::arrays::lower_array_replace_recursive(ctx, inst)
        }),
        RuntimeFnId::ArrayReverse => Some({
            crate::lower_inst::builtins::arrays::lower_array_reverse(ctx, inst)
        }),
        RuntimeFnId::ArraySearch => Some({
            crate::lower_inst::builtins::arrays::lower_array_search(ctx, inst)
        }),
        _ => None,
    }
}
