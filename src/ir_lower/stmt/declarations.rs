//! Purpose:
//! Constant, list, global, and static-local declarations.
//!
//! Called from:
//! - `crate::ir_lower::stmt`.
//!
//! Key details:
//! - Preserves statement ordering, CFG shape, EIR effects, and ownership contracts.

use super::*;

/// Lowers a global constant declaration.
pub(super) fn lower_const_decl(ctx: &mut LoweringContext<'_, '_>, name: &str, value: &Expr, span: Span) {
    let value = lower_expr(ctx, value);
    let data = ctx.intern_global_name(name);
    ctx.emit_void(
        Op::StoreGlobal,
        vec![value.value],
        Some(Immediate::GlobalName(data)),
        Op::StoreGlobal.default_effects(),
        Some(span),
    );
}

/// Lowers simple positional list destructuring into indexed reads plus local writes.
pub(super) fn lower_list_unpack(ctx: &mut LoweringContext<'_, '_>, vars: &[String], value: &Expr, span: Span) {
    let source = lower_expr(ctx, value);
    // A destination can replace the RHS local before later elements are read.
    let source = if ctx.value_is_owning_temporary(source) {
        source
    } else {
        crate::ir_lower::ownership::acquire_if_refcounted(ctx, source, Some(span))
    };
    let item_type = list_unpack_item_type(ctx, source.value);
    let get_op = list_unpack_get_op(source.ir_type);
    for (index, var) in vars.iter().enumerate() {
        let index_value = lower_list_unpack_index(ctx, index, span);
        let mut operands = vec![source.value, index_value.value];
        // Boxed `Mixed` sources read through `__rt_mixed_array_get`, which takes an
        // explicit warn-on-missing flag. Destructuring is an ordinary read, so a
        // short source reports PHP's undefined-key warning like `$src[$i]` would.
        if matches!(get_op, Op::RuntimeCall) {
            let warning_flag = crate::ir_lower::expr::emit_bool_literal(ctx, true, Some(span));
            operands.push(warning_flag.value);
        }
        let item = ctx.emit_value(
            get_op,
            operands,
            None,
            item_type.clone(),
            get_op.default_effects(),
            Some(span),
        );
        ctx.store_local(var, item, item_type.clone(), Some(span));
    }
    crate::ir_lower::ownership::release_if_owned(ctx, source, Some(span));
}

/// Emits the positional integer key used to read one list-unpack element.
pub(super) fn lower_list_unpack_index(
    ctx: &mut LoweringContext<'_, '_>,
    index: usize,
    span: Span,
) -> LoweredValue {
    ctx.emit_value(
        Op::ConstI64,
        Vec::new(),
        Some(Immediate::I64(index as i64)),
        PhpType::Int,
        Op::ConstI64.default_effects(),
        Some(span),
    )
}

/// Returns the element-read opcode for a list-unpack source value.
pub(super) fn list_unpack_get_op(source_type: IrType) -> Op {
    match source_type {
        IrType::Heap(crate::ir::IrHeapKind::Array) => Op::ArrayGet,
        IrType::Heap(crate::ir::IrHeapKind::Hash) => Op::HashGet,
        _ => Op::RuntimeCall,
    }
}

/// Returns the PHP type assigned to each simple list-unpack destination.
///
/// Indexed-array reads use `Op::ArrayGet`, whose runtime OOB fallback produces a
/// null in the result shape (tagged scalar or sentinel). To preserve that null
/// for `??` and `IsNull`, the destination type is widened the same way as a
/// direct array index read (see `array_access_element_result_type`). Without
/// this widening an `Array(Int)` element would lower to `PhpType::Int`, whose
/// null fallback is the in-band `NULL_SENTINEL` i64, and `$b ?? 'n'` would see
/// a non-null integer instead of null for missing keys (#337).
pub(super) fn list_unpack_item_type(ctx: &LoweringContext<'_, '_>, source: crate::ir::ValueId) -> PhpType {
    let item_type = match ctx.builder.value_php_type(source).codegen_repr() {
        PhpType::Array(elem_ty) => array_access_element_result_type(elem_ty.codegen_repr()),
        PhpType::AssocArray { value, .. } => {
            array_access_element_result_type(value.codegen_repr())
        }
        _ => PhpType::Mixed,
    };
    normalize_materialized_element_type(item_type)
}

/// Normalizes non-materializable element metadata to the null sentinel.
pub(super) fn normalize_materialized_element_type(item_type: PhpType) -> PhpType {
    match item_type {
        PhpType::Never => PhpType::Void,
        other => other,
    }
}

/// Normalizes indexed-array write payloads to storage shapes Phase 04 can lower.
///
/// A payload whose storage is the inline tagged scalar (`int|null`) becomes a boxed `mixed`
/// cell: a hash has no tagged entry and the tagged indexed array is an append-only
/// specialization, so a string-key write of `$n ?? null` or a `?int` parameter widens the
/// container to `mixed` values (see `box_tagged_scalar_element`).
pub(super) fn normalize_array_write_element_type(item_type: PhpType) -> PhpType {
    let item_type = crate::ir_lower::expr::box_tagged_scalar_element(
        normalize_materialized_element_type(item_type),
    );
    if item_type.is_refcounted() && !matches!(item_type, PhpType::Str) {
        PhpType::Mixed
    } else {
        item_type
    }
}

/// Declares global aliases in the local slot table.
pub(super) fn lower_global(
    ctx: &mut LoweringContext<'_, '_>,
    vars: &[String],
    span: crate::span::Span,
) {
    for var in vars {
        let php_type = ctx.global_alias_type(var);
        ctx.declare_local_with_kind(var, php_type, LocalKind::GlobalAlias);
        // `global $x` creates the symbol-table entry (with a null payload) even when no
        // assignment follows, so `$GLOBALS` lists it and a direct read does not warn.
        ctx.mark_global_written(var, Some(span));
    }
}

/// Lowers a static local variable initialization.
///
/// A static the body uses as a reference keeps its value in a managed reference cell
/// (`static_local_references`); any other one is stored inline in its symbol.
pub(super) fn lower_static_var(ctx: &mut LoweringContext<'_, '_>, name: &str, init: &Expr, span: Span) {
    if ctx.static_local_needs_ref_cell(name) {
        ctx.bind_static_local_ref_cell(name, init, span);
        return;
    }
    let slot = lower_static_initializer_once(ctx, span, |ctx| {
        let value = lower_expr(ctx, init);
        // The initializer runs once; subsequent calls may enter with an object or another value.
        // A null initializer therefore requires boxed persistent storage and no null-only flow fact.
        let initialized_type = ctx.builder.value_php_type(value.value);
        // The checker typed the re-entry edge: a later call finds whatever the body stored, so the
        // slot is declared with that storage (`crate::types::checker::static_reentry`).
        let reentry_storage = ctx
            .loop_storage_types
            .get(&(ctx.loop_storage_scope.clone(), span))
            .and_then(|contract| contract.types.get(name))
            .cloned();
        // An empty `[]` initializer names no element type, so `array<never>` holds only on the
        // first call. Without a recorded re-entry storage the static is kept boxed, like a null
        // one, so later calls read the elements an earlier one stored (#2761).
        let empty_array = matches!(
            &initialized_type,
            PhpType::Array(element) if matches!(**element, PhpType::Never)
        );
        let storage_type = match reentry_storage {
            Some(storage) => storage,
            None if initialized_type == PhpType::Void || empty_array => PhpType::Mixed,
            None => initialized_type,
        };
        let value = convert_static_initializer(ctx, value, &storage_type, span);
        (ctx.declare_local_with_kind(name, storage_type, LocalKind::StaticLocal), value)
    });
    ctx.set_local_type(name, ctx.builder.local_php_type(slot));
    ctx.clear_static_callable_locals();
}

/// Lowers a static's initializer so that it runs only until the static holds a value, and
/// returns the storage slot `init` declared. Lowering continues after the guarded block.
///
/// PHP evaluates the initializer only until the static holds a value, so it is lowered in
/// its own block behind a `static_local_uninitialized` branch: `static $c = new C();` runs
/// the constructor once, not on every call. The initializer is lowered first, out of line,
/// because its type is what declares the slot the guard then names.
pub(in crate::ir_lower) fn lower_static_initializer_once<'m, 'f>(
    ctx: &mut LoweringContext<'m, 'f>,
    span: Span,
    init: impl FnOnce(&mut LoweringContext<'m, 'f>) -> (LocalSlotId, LoweredValue),
) -> LocalSlotId {
    let entry_block = ctx
        .builder
        .insertion_block()
        .expect("a static declaration is lowered inside a block");
    let init_block = ctx.builder.create_named_block("static_local_init", Vec::new());
    let after_block = ctx.builder.create_named_block("static_local_after", Vec::new());

    ctx.builder.position_at_end(init_block);
    let (slot, value) = init(ctx);
    ctx.builder.emit_with_effects(
        Op::InitStaticLocal,
        vec![value.value],
        Some(Immediate::LocalSlot(slot)),
        IrType::Void,
        PhpType::Void,
        Ownership::NonHeap,
        Op::InitStaticLocal.default_effects(),
        Some(span),
    );
    branch_to(ctx, after_block);

    ctx.builder.position_at_end(entry_block);
    let uninitialized = ctx
        .builder
        .emit_with_effects(
            Op::StaticLocalUninitialized,
            Vec::new(),
            Some(Immediate::LocalSlot(slot)),
            IrType::I64,
            PhpType::Bool,
            Ownership::NonHeap,
            Op::StaticLocalUninitialized.default_effects(),
            Some(span),
        )
        .expect("static_local_uninitialized produces a branch condition");
    ctx.builder.terminate(Terminator::CondBr {
        cond: uninitialized,
        then_target: init_block,
        then_args: Vec::new(),
        else_target: after_block,
        else_args: Vec::new(),
    });
    ctx.builder.position_at_end(after_block);
    slot
}

/// Converts a static initializer's value to the slot's re-entry storage representation.
///
/// Array layouts use the same in-place conversions a loop storage contract materializes
/// (`apply_loop_storage_contracts`); any other mismatch with a `Mixed` slot is boxed here, so
/// the backend's `init_static_local` receives the slot's own representation.
fn convert_static_initializer(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    storage_type: &PhpType,
    span: Span,
) -> LoweredValue {
    let source = ctx.builder.value_php_type(value.value).codegen_repr();
    let target = storage_type.codegen_repr();
    if source == target {
        return value;
    }
    let op = match (&source, &target) {
        (PhpType::Mixed, _) => return value,
        (_, PhpType::Mixed) => {
            return ctx.box_value_as_mixed(value, PhpType::Mixed, Some(span));
        }
        (PhpType::Array(_), PhpType::AssocArray { .. }) => Op::ArrayToHash,
        (PhpType::Array(_), PhpType::Array(element)) if element.codegen_repr() == PhpType::Mixed => {
            Op::ArrayToMixed
        }
        (PhpType::AssocArray { .. }, PhpType::AssocArray { value: element, .. })
            if element.codegen_repr() == PhpType::Mixed =>
        {
            Op::HashToMixed
        }
        _ => return value,
    };
    ctx.emit_value(op, vec![value.value], None, storage_type.clone(), op.default_effects(), Some(span))
}
