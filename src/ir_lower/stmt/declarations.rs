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
    let borrowed = crate::ir_lower::reflection_metadata::borrowed_static(name);
    if borrowed.as_ref().map_or_else(|| ctx.static_local_needs_ref_cell(name), |borrowed| borrowed.is_ref_cell) {
        ctx.bind_static_local_ref_cell(name, init, span);
        return;
    }
    let slot = lower_static_initializer_once(ctx, span, |ctx| {
        if let Some(borrowed) = borrowed.as_ref().filter(|borrowed| !borrowed.constant) {
            let slot = ctx.declare_local_with_kind(name, borrowed.storage.clone(), LocalKind::StaticLocal);
            return (slot, None);
        }
        let value = lower_expr(ctx, init);
        // The initializer runs once; subsequent calls may enter with an object or another value.
        // A null initializer therefore requires boxed persistent storage and no null-only flow fact.
        let initialized_type = ctx.builder.value_php_type(value.value);
        // An empty `[]` initializer names no element type, so `array<never>` holds only on the
        // first call: a later call reads the elements an earlier one stored. The static is kept
        // boxed, like a null one, so those reads see what was actually written (#2761).
        let empty_array = matches!(
            &initialized_type,
            PhpType::Array(element) if matches!(**element, PhpType::Never)
        );
        let value = if empty_array {
            ctx.box_value_as_mixed(value, PhpType::Mixed, Some(span))
        } else {
            own_static_initializer(ctx, value, span)
        };
        let storage_type = if initialized_type == PhpType::Void || empty_array {
            PhpType::Mixed
        } else {
            initialized_type
        };
        let storage_type = borrowed.map_or(storage_type, |borrowed| borrowed.storage);
        (ctx.declare_local_with_kind(name, storage_type, LocalKind::StaticLocal), Some(value))
    });
    ctx.set_local_type(name, ctx.builder.local_php_type(slot));
    ctx.clear_static_callable_locals();
}

/// Lowers a static's initializer so that it runs only until the static holds a value, and
/// returns the storage slot `init` declared. Lowering continues after the guarded block.
///
/// `init` answers no value for a static borrowed from the function that owns it when only that
/// function may run the initializer, which can use what only the owner has: the current function
/// then returns null.
///
/// PHP evaluates the initializer only until the static holds a value, so it is lowered in
/// its own block behind a `static_local_uninitialized` branch: `static $c = new C();` runs
/// the constructor once, not on every call. The initializer is lowered first, out of line,
/// because its type is what declares the slot the guard then names.
pub(in crate::ir_lower) fn lower_static_initializer_once<'m, 'f>(
    ctx: &mut LoweringContext<'m, 'f>,
    span: Span,
    init: impl FnOnce(&mut LoweringContext<'m, 'f>) -> (LocalSlotId, Option<LoweredValue>),
) -> LocalSlotId {
    let entry_block = ctx
        .builder
        .insertion_block()
        .expect("a static declaration is lowered inside a block");
    let init_block = ctx.builder.create_named_block("static_local_init", Vec::new());
    let after_block = ctx.builder.create_named_block("static_local_after", Vec::new());

    ctx.builder.position_at_end(init_block);
    let (slot, value) = init(ctx);
    if let Some(value) = value {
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
    } else {
        super::control_exit::lower_return(ctx, Some(&Expr::new(ExprKind::Null, span)), span);
    }

    ctx.builder.position_at_end(entry_block);
    branch_unless_initialized(ctx, slot, init_block, after_block, span);
    slot
}

/// Gives a static its own lease on an initializer that something else owns.
///
/// The slot outlives the call, so it cannot borrow a parameter, a property or the scratch
/// storage a concatenation leaves its result in.
pub(in crate::ir_lower) fn own_static_initializer(ctx: &mut LoweringContext<'_, '_>, value: LoweredValue, span: Span) -> LoweredValue {
    let op = ctx.builder.value_defining_op(value.value);
    let owning = ctx.value_is_owning_temporary(value);
    match ctx.builder.value_php_type(value.value).codegen_repr() {
        // A concatenation counts as an owner, but its bytes are scratch storage.
        PhpType::Str if matches!(op, Some(Op::ConstStr | Op::StrPersist | Op::Acquire)) => value,
        PhpType::Str => crate::ir_lower::expr::persist_pending_string(ctx, value, span),
        PhpType::Mixed | PhpType::Union(_) if !owning => {
            crate::ir_lower::ownership::copy_assignment_value(ctx, value, Some(span))
        }
        // The slot of a loaded variable stays an owner. The release balances a load that had to
        // unbox; finalization removes it from any other one.
        _ if !owning || matches!(op, Some(Op::LoadLocal | Op::LoadStaticLocal)) => {
            let own = crate::ir_lower::ownership::acquire_if_refcounted(ctx, value, Some(span));
            if owning {
                crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
            }
            own
        }
        _ => value,
    }
}

/// Ends the current block with a jump to `init` while the static `slot` holds no value, or to
/// `after`, where lowering continues.
fn branch_unless_initialized(
    ctx: &mut LoweringContext<'_, '_>,
    slot: LocalSlotId,
    init: BlockId,
    after: BlockId,
    span: Span,
) {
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
        then_target: init,
        then_args: Vec::new(),
        else_target: after,
        else_args: Vec::new(),
    });
    ctx.builder.position_at_end(after);
}
