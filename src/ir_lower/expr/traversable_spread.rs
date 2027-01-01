//! Purpose:
//! Collects a `Traversable` unpacked inside an array literal (`[...$generator]`) into a hash
//! that the ordinary spread lowering then merges.
//!
//! Called from:
//! - Indexed and mixed array literal lowering for spread sources that are not arrays.
//!
//! Key details:
//! - PHP renumbers integer keys and keeps string keys, so integer-keyed elements are appended
//!   while the source is walked: two equal integer keys (`yield from`) both survive.
//! - The source and the collected hash sit in unwind-visible slots while user iterator code
//!   runs, so a throwing generator releases both.

use super::*;
use super::array_push_spread::{finish_scope, require, runtime_string_key_is_positional, walk_source};
use crate::ir::PhpTypePredicate;

/// Returns the hash type a collected `Traversable` spread has.
fn collected_type() -> PhpType {
    PhpType::AssocArray { key: Box::new(PhpType::Mixed), value: Box::new(PhpType::Mixed) }
}

/// Turns a lowered spread source that may not be an array into array storage.
///
/// Objects and `iterable` values are walked. A boxed value is walked when it holds an object
/// and validated as an array otherwise. Array sources are returned unchanged.
pub(super) fn lower_non_array_spread_source(
    ctx: &mut LoweringContext<'_, '_>,
    source: LoweredValue,
    span: Span,
) -> LoweredValue {
    let php_type = ctx.builder.value_php_type(source.value);
    match php_type.codegen_repr() {
        PhpType::Object(_) | PhpType::Iterable => collect_traversable(ctx, source, span),
        // A boxed value whose declared type is `array` cannot hold an object.
        PhpType::Mixed | PhpType::Union(_) if php_type.is_php_array() => {
            super::indexed_array_literals::lower_boxed_array_spread_source(ctx, source, span)
        }
        PhpType::Mixed | PhpType::Union(_) => lower_boxed_spread_source(ctx, source, span),
        _ => source,
    }
}

/// Branches a boxed spread source on whether it holds an object, joining in one hidden slot.
fn lower_boxed_spread_source(
    ctx: &mut LoweringContext<'_, '_>,
    source: LoweredValue,
    span: Span,
) -> LoweredValue {
    // Both branches read a borrowed load of one root, so neither releases the source itself.
    let mut roots = Vec::new();
    let source = super::indexed_array_literals::root_array_literal_item(ctx, source, span, &mut roots);
    let is_object = ctx.emit_value(
        Op::TypePredicate,
        vec![source.value],
        Some(Immediate::TypePredicate(PhpTypePredicate::Object)),
        PhpType::Bool,
        Op::TypePredicate.default_effects(),
        Some(span),
    );
    let result_slot = ctx.declare_owned_hidden_temp(collected_type());
    let object = ctx.builder.create_named_block("array.spread.traversable", Vec::new());
    let array = ctx.builder.create_named_block("array.spread.boxed_array", Vec::new());
    let done = ctx.builder.create_named_block("array.spread.source", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: is_object.value,
        then_target: object,
        then_args: Vec::new(),
        else_target: array,
        else_args: Vec::new(),
    });

    ctx.builder.position_at_end(object);
    let collected = collect_traversable(ctx, source, span);
    ctx.store_local(&result_slot, collected, collected_type(), Some(span));
    ctx.builder.terminate(Terminator::Br { target: done, args: Vec::new() });

    ctx.builder.position_at_end(array);
    let unpacked = super::indexed_array_literals::lower_boxed_array_spread_source(ctx, source, span);
    ctx.store_local(&result_slot, unpacked, collected_type(), Some(span));
    ctx.builder.terminate(Terminator::Br { target: done, args: Vec::new() });

    ctx.builder.position_at_end(done);
    for slot in roots {
        retire_owned_call_operand(ctx, slot, span);
    }
    let result = ctx.load_local(&result_slot, Some(span));
    ctx.clear_owned_hidden_temp(&result_slot, Some(span));
    result
}

/// Walks a `Traversable` into a fresh hash. A value that is not traversable raises PHP's
/// unpacking error through the iterator setup.
fn collect_traversable(
    ctx: &mut LoweringContext<'_, '_>,
    source: LoweredValue,
    span: Span,
) -> LoweredValue {
    let iterable = ctx.emit_value(
        Op::TypePredicate,
        vec![source.value],
        Some(Immediate::TypePredicate(PhpTypePredicate::Iterable)),
        PhpType::Bool,
        Op::TypePredicate.default_effects(),
        Some(span),
    );
    require(ctx, iterable, "TypeError", "Only arrays and Traversables can be unpacked", true, span);
    begin_call_argument_evaluation(ctx);
    let source_ty = ctx.builder.value_php_type(source.value);
    let source_slot = ctx.declare_synthetic_php_local(source_ty.clone());
    ctx.store_local(&source_slot, source, source_ty, Some(span));
    publish_scoped_value_local(ctx, &source_slot, span);
    let hash_slot = ctx.declare_synthetic_php_local(collected_type());
    let hash = ctx.emit_owned_value(
        Op::HashNew,
        Vec::new(),
        Some(Immediate::Capacity(8)),
        collected_type(),
        Op::HashNew.default_effects(),
        Some(span),
    );
    ctx.store_local(&hash_slot, hash, collected_type(), Some(span));
    publish_scoped_value_local(ctx, &hash_slot, span);
    walk_source(ctx, &source_slot, span, |ctx, iterator| {
        append_current_entry(ctx, iterator, &hash_slot, span);
    });
    let result = ctx.load_local(&hash_slot, Some(span));
    let result = crate::ir_lower::ownership::acquire_if_refcounted(ctx, result, Some(span));
    finish_scope(ctx, result)
}

/// Copies the iterator's current entry into the collected hash.
fn append_current_entry(
    ctx: &mut LoweringContext<'_, '_>,
    iterator: LoweredValue,
    hash_slot: &str,
    span: Span,
) {
    let value = ctx.emit_value(
        Op::IterCurrentValue,
        vec![iterator.value],
        None,
        PhpType::Mixed,
        Op::IterCurrentValue.default_effects(),
        Some(span),
    );
    // `key()` is user code: the value in flight is pinned so a throw there releases it.
    let value_pins = pin_in_flight_owners(ctx, &[value.value], span);
    let key = ctx.emit_value(
        Op::IterCurrentKey,
        vec![iterator.value],
        None,
        PhpType::Mixed,
        Op::IterCurrentKey.default_effects(),
        Some(span),
    );
    let string_key = ctx.emit_value(
        Op::TypePredicate,
        vec![key.value],
        Some(Immediate::TypePredicate(PhpTypePredicate::String)),
        PhpType::Bool,
        Op::TypePredicate.default_effects(),
        Some(span),
    );
    let key_pins = pin_in_flight_owners(ctx, &[key.value], span);
    let string = ctx.builder.create_named_block("array.spread.string", Vec::new());
    let non_string = ctx.builder.create_named_block("array.spread.non_string", Vec::new());
    let keyed = ctx.builder.create_named_block("array.spread.keyed", Vec::new());
    let append = ctx.builder.create_named_block("array.spread.append", Vec::new());
    let stored = ctx.builder.create_named_block("array.spread.stored", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: string_key.value,
        then_target: string,
        then_args: Vec::new(),
        else_target: non_string,
        else_args: Vec::new(),
    });
    ctx.builder.position_at_end(non_string);
    let integer_key = ctx.emit_value(
        Op::TypePredicate,
        vec![key.value],
        Some(Immediate::TypePredicate(PhpTypePredicate::Int)),
        PhpType::Bool,
        Op::TypePredicate.default_effects(),
        Some(span),
    );
    require(ctx, integer_key, "Error", "Keys must be of type int|string during array unpacking", true, span);
    ctx.builder.terminate(Terminator::Br { target: append, args: Vec::new() });
    // A numeric string such as "5" is an integer key to PHP, so it is renumbered too.
    ctx.builder.position_at_end(string);
    let positional = runtime_string_key_is_positional(ctx, key, span);
    ctx.builder.terminate(Terminator::CondBr {
        cond: positional.value,
        then_target: append,
        then_args: Vec::new(),
        else_target: keyed,
        else_args: Vec::new(),
    });
    ctx.builder.position_at_end(keyed);
    let hash = ctx.load_local(hash_slot, Some(span));
    ctx.emit_void(
        Op::HashSetValue,
        vec![hash.value, key.value, value.value],
        None,
        Op::HashSetValue.default_effects(),
        Some(span),
    );
    ctx.builder.terminate(Terminator::Br { target: stored, args: Vec::new() });
    ctx.builder.position_at_end(append);
    let hash = ctx.load_local(hash_slot, Some(span));
    ctx.emit_void(
        Op::RuntimeCall,
        vec![hash.value, value.value],
        None,
        effects_lookup::runtime_effects(),
        Some(span),
    );
    ctx.builder.terminate(Terminator::Br { target: stored, args: Vec::new() });
    ctx.builder.position_at_end(stored);
    unpin_in_flight_owners(ctx, key_pins, span);
    unpin_in_flight_owners(ctx, value_pins, span);
    for operand in [key, value] {
        if ctx.value_is_owning_temporary(operand) {
            crate::ir_lower::ownership::release_if_owned(ctx, operand, Some(span));
        }
    }
}
