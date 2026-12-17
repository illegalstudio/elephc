//! Purpose:
//! Routes typed EIR runtime-function IDs to bounded backend implementation groups.
//!
//! Called from:
//! - `crate::codegen::lower_inst::runtime_calls` for typed runtime operations.
//!
//! Key details:
//! - No PHP-name lookup participates in backend dispatch.
//! - Group files keep dispatch bounded while reusing the target-aware emitters.

use crate::codegen::context::FunctionContext;
use crate::codegen::{CodegenIrError, Result};
use crate::ir::{Instruction, RuntimeFnId, ValueId};
use crate::types::PhpType;

mod group_00;
mod group_01;
mod group_02;
mod group_03;
mod group_04;
mod group_05;
mod group_06;
mod group_07;
mod group_08;
mod group_09;
mod group_10;
mod group_11;
mod group_12;
mod group_13;
mod group_14;
mod group_15;

/// Whether `target` reads its array operand's storage through the static element type, so a
/// runtime-promoted hash behind a static `array<T>` must be routed to the hash lowering.
fn consumes_possibly_promoted_array(target: RuntimeFnId) -> bool {
    use RuntimeFnId as F;
    matches!(
        target,
        F::InArray | F::ArraySearch | F::ArrayKeyLast | F::Max | F::Min | F::ArraySum
            | F::ArrayProduct | F::Implode | F::ArrayFlip | F::ArrayValues | F::ArrayKeys
            | F::ArrayUnique | F::ArrayCountValues | F::ArrayCombine | F::ArrayDiff
            | F::ArrayDiffKey | F::ArrayDiffAssoc | F::ArrayIntersect | F::ArrayIntersectKey
            | F::ArrayIntersectAssoc | F::ArrayReverse | F::ArrayMap
            | F::ArrayMergeRecursive | F::ArrayReplace | F::ArrayChunk | F::ArraySplice
            | F::Sort | F::Rsort | F::Usort | F::Uasort | F::Uksort | F::Asort | F::Arsort
            | F::Ksort | F::Krsort | F::ArrayFilter | F::ArrayWalk
            | F::ArrayReduce | F::ArrayFirst | F::ArrayLast | F::ArrayIsList | F::ArrayHasRefs
            | F::Natsort | F::Natcasesort | F::ArrayMerge | F::ArrayPad | F::Shuffle
    )
}

/// How a runtime-promoted hash operand is made readable by a builtin's packed lowering.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PromotedArm {
    /// Re-run the builtin's associative lowering with the operand typed `array<int, T>`.
    HashLowering,
    /// Replace the receiver (operand 0) in place by the packed list of its values.
    ReceiverToList,
    /// Substitute a temporary packed list of the values for the operand, then restore it.
    TempList,
}

/// How many statically-packed array operands get a nested storage-kind dispatch. Each one nests
/// the builtin's lowering twice, so the emitted code doubles per operand: keep it small.
const MAX_NESTED_DISPATCHED_OPERANDS: usize = 2;

/// How many operands a linear (`TempList`) normalization covers. Each one adds one fixed-size
/// kind test and one restore, so the code grows linearly and the cap only bounds stack use.
const MAX_NORMALIZED_OPERANDS: usize = 16;

/// Picks how `target` reads a promoted hash operand.
fn promoted_arm(target: RuntimeFnId, operand_index: usize) -> PromotedArm {
    match target {
        RuntimeFnId::ArraySplice | RuntimeFnId::Usort | RuntimeFnId::Shuffle
            if operand_index == 0 =>
        {
            PromotedArm::ReceiverToList
        }
        RuntimeFnId::ArrayMerge | RuntimeFnId::ArrayPad => PromotedArm::TempList,
        _ => PromotedArm::HashLowering,
    }
}

/// The operand index of a builtin's `$context` parameter, when the call passes one.
///
/// Read from the builtin's contract signature, so every opener that takes a context (fopen,
/// file_get_contents, file_put_contents, file, readfile, copy, unlink, mkdir, rename, opendir,
/// scandir, stream_socket_client/server, ...) is covered by one rule instead of a per-builtin
/// list. The `stream_context_*` builtins manage a context themselves and are left out.
fn stream_context_operand(inst: &Instruction, target: RuntimeFnId) -> Option<usize> {
    let name = target.as_eir();
    if name.starts_with("stream_context_") {
        return None;
    }
    if name == "stream_socket_enable_crypto" {
        // The ssl options come from the context the stream was opened with.
        return (!inst.operands.is_empty()).then_some(0);
    }
    let def = crate::builtins::registry::lookup(name)?;
    let index = def.params.iter().position(|(param, _)| param == "context")?;
    (index < inst.operands.len()).then_some(index)
}

/// Whether the call is an opener whose `$context` parameter was left out: php allocates its
/// default stream context at that moment, so it takes the next resource id then.
fn opener_without_context(inst: &Instruction, target: RuntimeFnId) -> bool {
    let name = target.as_eir();
    if name.starts_with("stream_context_") || name == "stream_socket_enable_crypto" {
        return false;
    }
    crate::builtins::registry::lookup(name)
        .and_then(|def| def.params.iter().position(|(param, _)| param == "context"))
        .is_some_and(|index| index >= inst.operands.len())
}

/// Lowers one typed runtime function. A call that passes a `$context` runs with that context's
/// options and notification callback active (`with_active_context`), so every consumer of the
/// active slots -- the http request builder, the socket option readers, the notification shim --
/// sees the options of the context the caller handed over. A call without one is untouched: the
/// default context already is the active one.
pub(super) fn lower(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: RuntimeFnId,
) -> Result<()> {
    if let Some(index) = stream_context_operand(inst, target) {
        let context = inst.operands[index];
        // The opener's stream remembers the context it was handed (the enable_crypto operand is
        // already a stream, not a context).
        let remember = target.as_eir() != "stream_socket_enable_crypto";
        return super::builtins::io::with_active_context(ctx, context, |ctx| {
            lower_promoted_or_static(ctx, inst, target)?;
            burn_transient_stream_ids(ctx, inst, target)?;
            if remember {
                super::builtins::io::note_stream_context(ctx, context, inst.result)?;
            }
            Ok(())
        });
    }
    if opener_without_context(inst, target) {
        crate::codegen_support::abi::emit_call_label(ctx.emitter, "__rt_default_context_ensure");
    }
    lower_promoted_or_static(ctx, inst, target)?;
    burn_transient_stream_ids(ctx, inst, target)
}

/// How many streams a builtin opens of its own and closes before it returns. php numbers each as
/// a resource, so the program's next `fopen()` is that many ids later.
fn transient_stream_count(target: RuntimeFnId) -> usize {
    match target.as_eir() {
        "file_get_contents" | "file" | "readfile" | "file_put_contents" | "scandir" | "parse_ini_file"
        | "highlight_file" | "php_strip_whitespace" | "getimagesize" | "mime_content_type" => 1,
        "copy" => 2,
        _ => 0,
    }
}

/// The one step every such builtin shares: after a successful call, consume the ids its transient
/// streams took. A failed open (a `false` or null result) took none.
fn burn_transient_stream_ids(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: RuntimeFnId,
) -> Result<()> {
    use crate::codegen_support::abi;
    let count = transient_stream_count(target);
    if count == 0 {
        return Ok(());
    }
    let count_reg = match ctx.emitter.target.arch {
        crate::codegen_support::platform::Arch::AArch64 => "x1",
        crate::codegen_support::platform::Arch::X86_64 => "rdi",
    };
    let Some(result) = inst.result else {
        abi::emit_load_int_immediate(ctx.emitter, count_reg, count as i64);
        abi::emit_call_label(ctx.emitter, "__rt_resource_id_burn");
        return Ok(());
    };
    match ctx.raw_value_php_type(result)? {
        PhpType::Mixed | PhpType::Union(_) => {
            ctx.load_value_to_result(result)?;
            abi::emit_load_int_immediate(ctx.emitter, count_reg, count as i64);
            abi::emit_call_label(ctx.emitter, "__rt_resource_id_burn_mixed");
        }
        PhpType::Bool | PhpType::Int => {
            ctx.load_value_to_result(result)?;
            abi::emit_load_int_immediate(ctx.emitter, count_reg, count as i64);
            abi::emit_call_label(ctx.emitter, "__rt_resource_id_burn_nonzero");
        }
        _ => {
            abi::emit_load_int_immediate(ctx.emitter, count_reg, count as i64);
            abi::emit_call_label(ctx.emitter, "__rt_resource_id_burn");
        }
    }
    Ok(())
}

/// Lowers one typed runtime function, routing runtime-promoted arrays to the hash lowering.
///
/// A sparse integer write (`$a = [1, 2]; $a[7] = 3;`) promotes an `array<T>` to hash storage at
/// run time while its static type stays `array<T>`. For the builtins that read storage through the
/// static type, the heap kind of each of the first few statically-packed array operands is tested
/// (one call plus a compare on the packed path); a hash is handled as `promoted_arm` says.
fn lower_promoted_or_static(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: RuntimeFnId,
) -> Result<()> {
    // `array_map(null, $a)` hands back its source untouched (a shared reference). It never reads
    // the storage, and a hash-typed override would turn that share into a boxed copy that the
    // static `array<T>` result slot then misreads.
    let null_callback_identity = target == RuntimeFnId::ArrayMap
        && inst.operands.len() == 2
        && inst.operands.first().is_some_and(|callback| {
            matches!(ctx.value_php_type(*callback), Ok(ty) if ty.codegen_repr() == PhpType::Void)
        });
    if consumes_possibly_promoted_array(target) && !null_callback_identity {
        // An `array<mixed>` is how a declared `array` is typed, and it may legitimately hold
        // string keys; the key type this dispatch substitutes (`int`) would be a lie for it, and
        // those consumers already read the storage kind themselves.
        let packed: Vec<(usize, ValueId)> = inst
            .operands
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, operand)| {
                matches!(
                    ctx.value_php_type(*operand),
                    Ok(PhpType::Array(element))
                        if !matches!(
                            element.codegen_repr(),
                            PhpType::Void | PhpType::Never
                        )
                ) && !ctx.value_type_overrides.contains_key(operand)
            })
            .take(match promoted_arm(target, 0) {
                PromotedArm::ReceiverToList => 1,
                PromotedArm::TempList => MAX_NORMALIZED_OPERANDS,
                PromotedArm::HashLowering => MAX_NESTED_DISPATCHED_OPERANDS,
            })
            .collect();
        if !packed.is_empty() {
            // The hash arm reuses the builtin's associative lowering, which does not exist for
            // every element type. Rather than turning a program that compiled (and worked while
            // the list stayed packed) into a compile error, a dispatch that cannot be lowered is
            // dropped and the packed lowering stands alone, as it did before this dispatch.
            let checkpoint = ctx.emitter.checkpoint();
            let dispatched = if promoted_arm(target, 0) == PromotedArm::TempList {
                lower_normalized_operands(ctx, inst, target, &packed)
            } else {
                lower_promoted_operands(ctx, inst, target, &packed)
            };
            if dispatched.is_ok() {
                return dispatched;
            }
            for (_, operand) in &packed {
                ctx.value_type_overrides.remove(operand);
            }
            ctx.emitter.rollback_to(checkpoint);
        }
    }
    lower_by_static_type(ctx, inst, target)
}

/// Lowers a builtin that reads only the values of its array operands (`array_merge`,
/// `array_pad`) once, after normalizing every statically-packed operand to a packed list.
///
/// Each operand gets its own kind test: a runtime-promoted hash is replaced by a temporary list
/// of its values, a packed list is retained so both arms leave the same `[original, list]` pair
/// on the stack. The builtin is then lowered a single time and the pairs are restored in reverse
/// order, so the emitted code grows linearly with the operand count instead of doubling.
fn lower_normalized_operands(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: RuntimeFnId,
    operands: &[(usize, ValueId)],
) -> Result<()> {
    let mut normalized = Vec::with_capacity(operands.len());
    for &(_, array) in operands {
        let PhpType::Array(element) = ctx.value_php_type(array)? else {
            continue;
        };
        super::builtins::arrays::lower_by_runtime_storage_kind(
            ctx,
            array,
            |ctx| super::builtins::arrays::emit_retained_operand_pair(ctx, array),
            |ctx| super::builtins::arrays::emit_promoted_operand_as_temp_list(ctx, array, &element),
        )?;
        normalized.push(array);
    }
    let result = lower_by_static_type(ctx, inst, target);
    for array in normalized.into_iter().rev() {
        super::builtins::arrays::emit_restore_promoted_operand(ctx, array)?;
    }
    result
}

/// Emits the storage-kind dispatch for `operands[0]`, nesting one for each further operand.
fn lower_promoted_operands(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: RuntimeFnId,
    operands: &[(usize, ValueId)],
) -> Result<()> {
    let Some((&(index, array), rest)) = operands.split_first() else {
        return lower_by_static_type(ctx, inst, target);
    };
    let PhpType::Array(element) = ctx.value_php_type(array)? else {
        return lower_promoted_operands(ctx, inst, target, rest);
    };
    super::builtins::arrays::lower_by_runtime_storage_kind(
        ctx,
        array,
        |ctx| lower_promoted_operands(ctx, inst, target, rest),
        |ctx| match promoted_arm(target, index) {
            PromotedArm::ReceiverToList => {
                super::builtins::arrays::emit_hash_receiver_to_packed_list(
                    ctx,
                    array,
                    &element,
                    target.as_eir(),
                )?;
                lower_promoted_operands(ctx, inst, target, rest)
            }
            PromotedArm::TempList => {
                super::builtins::arrays::emit_promoted_operand_as_temp_list(ctx, array, &element)?;
                let result = lower_promoted_operands(ctx, inst, target, rest);
                super::builtins::arrays::emit_restore_promoted_operand(ctx, array)?;
                result
            }
            PromotedArm::HashLowering => {
                ctx.value_type_overrides.insert(
                    array,
                    PhpType::AssocArray {
                        // A boxed-element array may hold string keys behind its promoted view.
                        key: Box::new(if element.codegen_repr() == PhpType::Mixed {
                            PhpType::Mixed
                        } else {
                            PhpType::Int
                        }),
                        value: element.clone(),
                    },
                );
                let result = lower_promoted_operands(ctx, inst, target, rest);
                ctx.value_type_overrides.remove(&array);
                result
            }
        },
    )
}


/// Lowers one typed runtime function through its backend implementation dispatcher.
fn lower_by_static_type(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: RuntimeFnId,
) -> Result<()> {
    if let Some(result) = group_00::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_01::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_02::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_03::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_04::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_05::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_06::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_07::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_08::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_09::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_10::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_11::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_12::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_13::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_14::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_15::lower(ctx, inst, target) {
        return result;
    }
    Err(CodegenIrError::invalid_module(format!(
        "missing backend dispatch for typed builtin target {}",
        target.as_eir(),
    )))
}
