//! Purpose:
//! Direct array writes, key promotion, and write-operand ownership.
//!
//! Called from:
//! - `crate::ir_lower::stmt`.
//!
//! Key details:
//! - Preserves statement ordering, CFG shape, EIR effects, and ownership contracts.

use super::*;

/// Releases the value operand of an array/hash element write when it is an owned
/// string. These writes PERSIST (copy) a string value into the container instead
/// of moving it (`__rt_str_persist`), so an owned string operand — e.g. a function
/// or extern call result like `$_ENV[$k] = getenv_value()` — would otherwise never
/// be freed (a per-write heap leak that exhausts the heap under `--web`). Non-string
/// refcounted values (objects, arrays) are moved, or retained only when borrowed,
/// by the write itself, so they must not be released here.
pub(in crate::ir_lower) fn release_persisted_string_operand(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    span: Span,
) {
    let ty = ctx.builder.value_php_type(value.value);
    // A later widening can make a local read allocate a detached string. Emit its
    // provisional retirement too; ownership finalization removes borrowed concrete reads.
    if matches!(ty.codegen_repr(), PhpType::Str) && ctx.value_needs_release_after_use(value) {
        crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
    }
}

/// Releases a string written into a Mixed container slot when the slot's box COPIED it.
///
/// A box takes over a heap string that a call or `StrPersist` produced
/// (`Op::yields_box_absorbable_string`), so that one is no longer this write's to release --
/// releasing it freed the string the container now holds. Every other fresh string -- a
/// `(string)` cast, a concatenation -- is copied into the box and still has to be dropped.
pub(in crate::ir_lower) fn release_string_copied_into_box(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    span: Span,
) {
    let absorbed = ctx
        .builder
        .value_defining_op(value.value)
        .is_some_and(Op::yields_box_absorbable_string);
    if !absorbed {
        release_persisted_string_operand(ctx, value, span);
    }
}

/// Retires a hash key whose bytes or boxed payload were only borrowed by normalization.
pub(super) fn release_hash_key_operand(
    ctx: &mut LoweringContext<'_, '_>, key: LoweredValue, span: Span,
) {
    release_persisted_string_operand(ctx, key, span);
    if matches!(ctx.builder.value_php_type(key.value).codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
        crate::ir_lower::ownership::release_if_owned(ctx, key, Some(span));
    }
}

/// Releases an indexed-array write operand when the backend retained or copied it.
pub(in crate::ir_lower) fn release_indexed_array_write_operand(
    ctx: &mut LoweringContext<'_, '_>,
    container_elem_ty: Option<&PhpType>,
    value: LoweredValue,
    span: Span,
) {
    let value_ty = ctx.builder.value_php_type(value.value).codegen_repr();
    let detached_string = value_ty == PhpType::Str && ctx.value_needs_release_after_use(value);
    // A callable read out of a local that a later store widens to boxed Mixed (any eval-linked
    // program keeps its main-scope variables boxed) comes back as its own retained descriptor,
    // while the array push retains it again: without this release every closure put into a
    // literal or an element write kept one reference forever. A local that stays a plain
    // callable lends the value, and finalization prunes the provisional release.
    let detached_callable = value_ty == PhpType::Callable && ctx.value_needs_release_after_use(value);
    if !ctx.value_is_owning_temporary(value) && !detached_string && !detached_callable {
        return;
    }
    // Boxing a concrete operand into a `mixed` slot takes over an owning temporary. A string is
    // the exception: the box persists its own copy, like every other container write, so a
    // detached string (a cast of a boxed value) still has to be retired here.
    if matches!(
        container_elem_ty.map(PhpType::codegen_repr),
        Some(PhpType::Mixed)
    ) && !matches!(value_ty, PhpType::Mixed | PhpType::Union(_))
        && !detached_string
        && !detached_callable
    {
        // The element's box takes over only a string a call or `acquire` produced; any other
        // fresh string -- the merged arm of `[$c ? 'a' : 'b']`, a concatenation -- is COPIED into
        // the box, so this write still owns it. Returning for every string leaked that copy's
        // source once per element of an untyped function's returned literal.
        if value_ty == PhpType::Str {
            release_string_copied_into_box(ctx, value, span);
        }
        return;
    }
    crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
}

/// Returns the indexed-array element type in effect for a write.
pub(in crate::ir_lower) fn indexed_array_write_element_type(
    ctx: &LoweringContext<'_, '_>,
    array_value: LoweredValue,
    updated_ty: Option<&PhpType>,
) -> Option<PhpType> {
    let array_ty = updated_ty
        .cloned()
        .unwrap_or_else(|| ctx.builder.value_php_type(array_value.value));
    match array_ty.codegen_repr() {
        PhpType::Array(elem_ty) => Some(elem_ty.codegen_repr()),
        _ => None,
    }
}

/// Lowers the key and the value of an element write in PHP's evaluation order.
///
/// PHP freezes an index *expression* into a temporary before the right-hand side runs, so
/// `$a[idx()] = val()` prints `[idx][val]` and stores at whatever `idx()` returned. But a
/// plain *variable* index is not frozen: the store reads the variable's slot at store time,
/// after the right-hand side, so `$i = 0; $a[$i] = ($i = 1);` writes index 1, not index 0.
/// Only the read moves — the index expression keeps its place so side-effect order is
/// unchanged, which for a bare variable is no order at all.
///
/// The value goes through `lower_array_reference_or_value`, so `$a[$k] = &$x` materializes the
/// source's ref cell instead of a plain read. That path is a strict extension: an expression that
/// is not an `ArrayReference` marker lowers exactly as `lower_expr` would.
pub(super) fn lower_write_key_and_value(
    ctx: &mut LoweringContext<'_, '_>,
    index: &Expr,
    value: &Expr,
) -> (
    LoweredValue,
    LoweredValue,
    Vec<crate::ir_lower::expr::PinnedInFlightOwner>,
) {
    lower_write_key_then(ctx, index, |ctx| lower_array_reference_or_value(ctx, value))
}

/// Lowers an element write's key and then its value, in the order of `lower_write_key_and_value`.
///
/// `lower_value` produces the stored value; a bare variable key is still read after it and a
/// computed key before it, with the key kept unwind-visible while the value runs.
pub(super) fn lower_write_key_then<'m, 'f, T>(
    ctx: &mut LoweringContext<'m, 'f>,
    index: &Expr,
    lower_value: impl FnOnce(&mut LoweringContext<'m, 'f>) -> T,
) -> (
    LoweredValue,
    T,
    Vec<crate::ir_lower::expr::PinnedInFlightOwner>,
) {
    if matches!(index.kind, ExprKind::Variable(_)) {
        let value_value = lower_value(ctx);
        return (lower_expr(ctx, index), value_value, Vec::new());
    }
    // A scratch key (`"svc$i"`) must outlive a value whose calls reset the concat buffer:
    // `$defs["svc$i"] = (new Def())->m([new Ref("a$i")])->m(["name$i"])` keyed the entry "name"
    // once the second concatenation reused the bytes, so Symfony's container lost services.
    let index_value = lower_expr(ctx, index);
    let index_value = crate::ir_lower::ownership::persist_string_byte_view(
        ctx,
        index_value,
        Some(index.span),
    );
    let mut pending = [index_value];
    let (value_value, index_pins) = crate::ir_lower::expr::lower_with_pending_owners(
        ctx, &mut pending, index.span, lower_value,
    );
    (pending[0], value_value, index_pins)
}

/// Lowers an indexed array assignment.
pub(super) fn lower_array_assign(
    ctx: &mut LoweringContext<'_, '_>,
    array: &str,
    index: &Expr,
    value: &Expr,
    span: Span,
) {
    // At top level, `$GLOBALS` projects the main frame's locals. A string-keyed write
    // therefore creates or updates the same local PHP's global `$name` addresses.
    if array == "GLOBALS" {
        if let ExprKind::StringLiteral(name) = &index.kind {
            if ctx.in_main {
                let value = lower_expr(ctx, value);
                let value_type = ctx.builder.value_php_type(value.value);
                ctx.store_local(name, value, value_type, Some(span));
                return;
            }
            // A function-scope write addresses the program-global symbol directly. It must not
            // touch a same-named ordinary local in this frame.
            if ctx.global_write_names.contains(name) {
                let value = lower_expr(ctx, value);
                ctx.store_program_global(name, value, Some(span));
                return;
            }
        }
    }
    let update = desugared_element_update(value, span, |read| {
        reads_local_array_element(read, array, index)
    });
    if matches!(&update, Some(ElementUpdate::Compound | ElementUpdate::IncDec { .. }))
        && crate::ir_lower::expr::lower_weak_map_incdec_stmt(ctx, value, span)
    {
        return;
    }
    if let Some(ElementUpdate::NullCoalesce { read, default }) = update {
        crate::ir_lower::expr::lower_null_coalesce_update_stmt(ctx, read, default, span);
        return;
    }
    let incdec = match &update {
        Some(ElementUpdate::IncDec { increment }) => Some(*increment),
        _ => None,
    };
    lower_array_assign_with_update(ctx, array, index, value, span, update.is_some(), incdec);
}

/// How a statement value produced by the parser's update desugaring re-reads its own target.
///
/// `$place[$k] op= $v` is written as `$place[$k] op $v` and `$place[$k] ??= $v` as
/// `$place[$k] ?? $v`, both built with the statement's own span. A right-hand side the user
/// wrote never carries that span, so `$a[$k] = $a[$k] + 1` stays two separate PHP accesses.
#[derive(Clone, Copy)]
pub(crate) enum ElementUpdate<'a> {
    /// A compound operator. The value already read the element, so the write reuses the key
    /// that read converted instead of diagnosing a float key a second time.
    Compound,
    /// A captured static element uses the shared PHP string/null incdec rules.
    IncDec { increment: bool },
    /// A null-coalescing assignment. `read` probes the element, and `default` is written only
    /// when that probe produced null, as PHP does.
    NullCoalesce { read: &'a Expr, default: &'a Expr },
}

/// Classifies a statement value that re-reads the element the statement writes.
pub(crate) fn desugared_element_update<'a>(
    value: &'a Expr,
    assignment_span: Span,
    reads_target: impl Fn(&Expr) -> bool,
) -> Option<ElementUpdate<'a>> {
    if value.span != assignment_span {
        return None;
    }
    let value = match &value.kind {
        ExprKind::Assignment { target, value, result_target: None, prelude, .. }
            if prelude.is_empty() && matches!(target.kind, ExprKind::Variable(_)) => value,
        _ => value,
    };
    if value.span != assignment_span {
        return None;
    }
    match &value.kind {
        ExprKind::BinaryOp { left, .. } if reads_target(left) => Some(ElementUpdate::Compound),
        ExprKind::NullCoalesce { value: read, default } if reads_target(read) => {
            Some(ElementUpdate::NullCoalesce { read, default })
        }
        ExprKind::Assignment { value, prelude, result_target: None, .. }
            if matches!(prelude.len(), 1 | 2) => {
            let StmtKind::Assign { name, value: read } = &prelude[0].kind else { return None; };
            if !reads_target(read) { return None; }
            let working = if let Some(copy) = prelude.get(1) {
                let StmtKind::Assign { name: working, value: copy } = &copy.kind else { return None; };
                if !matches!(&copy.kind, ExprKind::Variable(source) if source == name) { return None; }
                working
            } else { name };
            match &value.kind {
                ExprKind::PreIncrement(local) if local == working => Some(ElementUpdate::IncDec { increment: true }),
                ExprKind::PreDecrement(local) if local == working => Some(ElementUpdate::IncDec { increment: false }),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Returns whether `read` is the element `$array[index]` of the named local.
fn reads_local_array_element(read: &Expr, array: &str, index: &Expr) -> bool {
    matches!(
        &read.kind,
        ExprKind::ArrayAccess { array: receiver, index: read_index }
            if matches!(&receiver.kind, ExprKind::Variable(name) if name == array)
                && read_index.as_ref() == index
    )
}

/// Lowers an array write after an earlier read of the same source-level dimension.
pub(crate) fn lower_array_assign_with_diagnosed_key(
    ctx: &mut LoweringContext<'_, '_>,
    array: &str,
    index: &Expr,
    value: &Expr,
    span: Span,
    key_already_diagnosed: bool,
) {
    lower_array_assign_with_update(ctx, array, index, value, span, key_already_diagnosed, None);
}

/// Lowers an array write whose value may be a statement `++`/`--` of the element it writes.
///
/// `incdec` carries the direction of such an update. A local scalar buffer takes it in
/// registers (`buffer_element_updates`); every other container lowers the value as written.
fn lower_array_assign_with_update(
    ctx: &mut LoweringContext<'_, '_>,
    array: &str,
    index: &Expr,
    value: &Expr,
    span: Span,
    key_already_diagnosed: bool,
    incdec: Option<bool>,
) {
    // The write path is chosen from the container's type BEFORE the key and the value are
    // lowered, and an `eval()` or runtime include among them widens every local to `mixed` as it
    // runs. Widen first, so the path chosen is the one the container has when it is written:
    // `$routes[4] = $forDump ? $code : eval($code)` (Symfony's CompiledUrlMatcherDumper) picked
    // the indexed writer and then handed it the boxed container.
    // A build without the interpreter only widens for an eval of a literal fragment: a computed string
    // raises instead of running, so it can change no local.
    // An operand that IS a literal `eval()` the planner proves fully native changes no local and
    // needs no interpreter context: the same predicate the eval call's own lowering consults.
    let widens = |expr: &Expr| {
        if let ExprKind::FunctionCall { name, args } = &expr.kind {
            if let Some(fragment) = crate::ir_lower::expr::eval_literal_fragment(name.as_str(), args) {
                if !crate::ir_lower::expr::eval_literal_needs_barrier(ctx, fragment) {
                    return false;
                }
            }
        }
        crate::ir_lower::expr::expr_contains_eval_call(expr)
            && !(crate::no_interpreter::is_enabled() && !contains_literal_eval(expr))
    };
    if widens(value) || widens(index) {
        ctx.apply_eval_barrier();
    }
    if super::native_reference_mutations::lower(ctx, array, span,
        |ctx| lower_array_assign_selected(ctx, array, index, value, span, key_already_diagnosed, incdec))
    { return; }
    lower_array_assign_selected(ctx, array, index, value, span, key_already_diagnosed, incdec);
}

/// Emits the selected raw or canonical local writer without changing PHP operand order.
#[allow(clippy::too_many_arguments)]
fn lower_array_assign_selected(
    ctx: &mut LoweringContext<'_, '_>, array: &str, index: &Expr, value: &Expr,
    span: Span, key_already_diagnosed: bool, incdec: Option<bool>,
) {
    if string_offset_writes::local_is_string_offset_target(ctx, array) {
        // `$text[0] = &$value`: php compiles it and throws when it runs, since a string offset
        // is not reference storage (the checker lets the statement through for this reason).
        if matches!(value.kind, ExprKind::Reference(_) | ExprKind::ArrayReference(_)) {
            crate::ir_lower::stmt::lower_throw_access_error(
                ctx, "Cannot create references to/from string offsets", span,
            );
            return;
        }
        string_offset_writes::lower_string_offset_assign(ctx, array, index, value, span);
        return;
    }
    // The container is not loaded here: it is fetched after the key and the value (see
    // `lower_array_assign_from_value`). Only a first-binding local is built up front as an empty
    // auto-vivified container, published once the operands ran.
    let auto_viv = super::array_write_storage::auto_vivified_array_type(ctx, array);
    // PHP fetches the receiver for writing only after the key and the value. When either one may
    // write the receiver, fetch it late so the write lands in the array the local holds then.
    if auto_viv.is_none()
        && incdec.is_none()
        && !matches!(value.kind, ExprKind::Reference(_) | ExprKind::ArrayReference(_))
        && super::element_write_order::element_write_operands_may_write_receiver(
            ctx, array, &[index, value],
        )
    {
        super::element_write_late_fetch::lower_array_assign_late_receiver(
            ctx, array, index, value, span, key_already_diagnosed,
        );
        return;
    }
    if let Some(ty) = &auto_viv {
        let array_value = super::array_write_storage::empty_auto_vivified_container(ctx, array, ty, span);
        if let Some(increment) = incdec {
            if super::native_dimension_incdec::lower(ctx, array_value, index, increment, value_incdec_locals(value), span,
                |ctx, array_value| lower_array_assign_from_value(ctx, array, Some(array_value), index, value, span, key_already_diagnosed, incdec, auto_viv.clone()))
            { return; }
        }
        lower_array_assign_from_value(ctx, array, Some(array_value), index, value, span, key_already_diagnosed, incdec, auto_viv);
        return;
    }
    if let Some(increment) = incdec {
        // A native XML receiver is selected at run time for a statement `++`/`--`; only the guard
        // needs the container early. Every other container is fetched after the key and the value
        // below, so an array local is never loaded twice.
        if super::native_dimension_incdec::may_contain_xml(ctx, &ctx.local_type(array)) {
            let array_value = load_array_local_for_write(ctx, array, span);
            if super::native_dimension_incdec::lower(ctx, array_value, index, increment, value_incdec_locals(value), span,
                |ctx, _array_value| lower_array_assign_from_value(ctx, array, None, index, value, span, key_already_diagnosed, incdec, None))
            { return; }
            // The guard declined, so nothing consumed the early load: the ordinary writer fetches its own.
            if ctx.value_is_owning_temporary(array_value) {
                crate::ir_lower::ownership::release_if_owned(ctx, array_value, Some(span));
            }
        }
    }
    lower_array_assign_from_value(ctx, array, None, index, value, span, key_already_diagnosed, incdec, None);
}

/// Lowers `$array[$key] = &$source` for a local array receiver.
///
/// PHP replaces the element's binding with the source variable's reference cell. A concrete
/// hash or packed container can express that directly: the source local is promoted to a
/// managed cell (or keeps the cell it already owns), and the hash entry is rebound to it in
/// place. Rebinding detaches whatever cell the entry held before without writing through it,
/// so `$a = [&$y]; $a[0] = &$x;` leaves `$y` untouched, and an existing key keeps its
/// insertion position. Boxed Mixed receivers and sources that cannot own a frame cell keep
/// the two-step write-then-alias lowering.
#[allow(clippy::too_many_arguments)]
fn lower_array_reference_assignment(
    ctx: &mut LoweringContext<'_, '_>,
    array: &str,
    array_value: Option<LoweredValue>,
    index: &Expr,
    source: &Expr,
    source_name: &str,
    span: Span,
    key_already_diagnosed: bool,
    incdec: Option<bool>,
    auto_viv: Option<PhpType>,
    marker: bool,
) -> bool {
    // A container that was not loaded up front is chosen from the representation it would load
    // with, so a boxed receiver never holds an early load that the writer below loads again.
    let storage = array_set_op(match array_value {
        Some(container) => container.ir_type,
        None => ctx.peek_local_load_ir_type(array),
    });
    // A hash entry's tag-11 cell must own a boxed Mixed payload. A source local that is not
    // bound yet can be promoted directly to that layout; one already sharing a boxed-Mixed
    // cell can reuse it. A concrete reference cell (a typed by-ref parameter, an interior
    // element alias) keeps the established two-step lowering instead of changing a payload
    // layout every other alias of that cell still reads with its concrete type.
    let bindable_source = !ctx.is_borrowed_element_ref_local(source_name)
        && ctx.local_can_own_reference_cell(source_name)
        && (!ctx.is_ref_bound_local(source_name)
            || ctx.local_type(source_name).codegen_repr() == PhpType::Mixed);
    if marker
        && (!(matches!(storage, Op::HashSet | Op::ArraySet) && bindable_source)
            // A property's reference cell keeps the property's own payload representation, which
            // a hash entry's tag-11 cell (a boxed Mixed payload) cannot adopt: the marker's
            // writer records the storage tag instead.
            || ctx.is_property_cell_local(source_name))
    {
        // The marker's own writer takes the element, exactly as before this rebinding existed.
        return false;
    }
    if matches!(storage, Op::HashSet | Op::ArraySet) && bindable_source {
        let array_value = match array_value {
            Some(container) => container,
            None => load_array_local_for_write(ctx, array, span),
        };
        lower_concrete_array_reference_bind(
            ctx,
            array,
            array_value,
            index,
            source_name,
            span,
            auto_viv,
        );
        return true;
    }
    // A boxed PHP array stores references through the nested persistent-cell ABI, and an
    // interior element alias owns no cell this frame may hand out. Keep the established
    // two-step lowering for those receivers: store the source value, then join the
    // element's cell. The parser stabilizes any effectful key, so re-reading it is safe.
    // The widened local is stored, so the writer below re-reads it after the operands.
    let array_value = match (&auto_viv, array_value) {
        (None, None) if storage == Op::HashSet => {
            let loaded = load_array_local_for_write(ctx, array, span);
            widen_hash_for_reference_entry(ctx, array, loaded, span);
            None
        }
        (_, container) => container,
    };
    lower_array_assign_from_value(
        ctx, array, array_value, index, source, span, key_already_diagnosed, incdec, auto_viv,
    );
    let array_value = load_array_local_for_write(ctx, array, span);
    let element_ty = array_element_type_for_reference_bind(ctx, array_value);
    let index_value = lower_expr(ctx, index);
    let cell = ctx.emit_value(
        Op::LoadArrayElemRefCell,
        vec![array_value.value, index_value.value],
        None,
        PhpType::Mixed,
        Op::LoadArrayElemRefCell.default_effects(),
        Some(span),
    );
    ctx.bind_owned_local_ref_cell_ptr(source_name, cell, element_ty, Some(span));
    true
}

/// Rebinds one concrete hash entry to the source local's managed reference cell.
///
/// The hash is widened to Mixed values first, because a reference entry carries runtime tag
/// 11 instead of a concrete payload. A packed array is converted to a hash of Mixed values;
/// that representation can hold the reference marker, and PHP's insertion order is unchanged.
fn lower_concrete_array_reference_bind(
    ctx: &mut LoweringContext<'_, '_>,
    array: &str,
    array_value: LoweredValue,
    index: &Expr,
    source_name: &str,
    span: Span,
    auto_viv: Option<PhpType>,
) {
    ctx.promote_local_mixed_ref_cell(source_name, Some(span));
    let Some(owner_slot) = ctx.ref_cell_ptr_slot(source_name) else {
        return;
    };
    let cell = ctx.emit_value(
        Op::LoadLocalRefCellPtr,
        Vec::new(),
        Some(Immediate::LocalSlot(owner_slot)),
        PhpType::Pointer(None),
        Op::LoadLocalRefCellPtr.default_effects(),
        Some(span),
    );
    let (index_value, (), index_pins) = lower_write_key_then(ctx, index, |_| ());
    // The key expression may have bound the destination. Publish the fresh container only
    // after the key ran, and re-read the slot when the key could have replaced it.
    let array_value = match auto_viv {
        Some(ty) if crate::ir_lower::expr::expr_writes_local(index, array) => {
            super::array_write_storage::publish_current_auto_vivified_container(
                ctx, array, array_value, ty, span,
            )
        }
        Some(ty) => super::array_write_storage::publish_auto_vivified_container(
            ctx, array, array_value, ty, span,
        ),
        None => array_value,
    };
    let current_ty = ctx.builder.value_php_type(array_value.value);
    match current_ty.codegen_repr() {
        PhpType::AssocArray { .. } => {
            let (hash, updated_ty) = super::array_write_storage::prepare_hash_local_write(
                ctx, array, array_value, cell, span,
            );
            bind_hash_entry_reference(ctx, hash, index_value, cell, span);
            if let Some(updated_ty) = updated_ty {
                ctx.store_mutated_local(array, hash, updated_ty, Some(span));
            }
        }
        _ => {
            let assoc_ty = promoted_assoc_array_type(current_ty, PhpType::Mixed);
            ctx.prepare_mutated_local_owner_for_backend_retire(
                array,
                array_value,
                assoc_ty.clone(),
                Some(span),
            );
            let hash = ctx.emit_value(
                Op::ArrayToHash,
                vec![array_value.value],
                None,
                assoc_ty.clone(),
                Op::ArrayToHash.default_effects(),
                Some(span),
            );
            bind_hash_entry_reference(ctx, hash, index_value, cell, span);
            ctx.store_prepared_mutated_local(array, hash, assoc_ty, Some(span));
        }
    }
    crate::ir_lower::expr::unpin_in_flight_owners(ctx, index_pins, span);
    release_hash_key_operand(ctx, index_value, span);
}

/// Rebinds the entry through the backend, which publishes a relocated hash into `hash`.
///
/// The call deliberately has no EIR result: the backend writes the table pointer the helper
/// returns back into the `hash` operand's SSA home, exactly like `HashSet` does after growth
/// or copy-on-write, so the caller stores that same operand into the array local.
fn bind_hash_entry_reference(
    ctx: &mut LoweringContext<'_, '_>,
    hash: LoweredValue,
    index: LoweredValue,
    cell: LoweredValue,
    span: Span,
) {
    ctx.emit_void(
        Op::RuntimeCall,
        vec![hash.value, index.value, cell.value],
        Some(Immediate::RuntimeCall(
            RuntimeCallTarget::HashEntrySetReference,
        )),
        effects_lookup::runtime_effects(),
        Some(span),
    );
}

/// Widens a concrete-valued hash receiver to Mixed values before a fallback reference bind.
///
/// Joining an entry's cell boxes the hash's values at runtime, since a reference entry
/// carries a boxed Mixed payload. The local must say so, as the direct bind does through
/// `prepare_hash_local_write`: with its old concrete value type, a reader that copies values
/// by that type (`array_values`, `implode`, a spread) reads the boxed cells as values.
fn widen_hash_for_reference_entry(
    ctx: &mut LoweringContext<'_, '_>,
    array: &str,
    array_value: LoweredValue,
    span: Span,
) -> LoweredValue {
    let current_ty = ctx.builder.value_php_type(array_value.value);
    let PhpType::AssocArray { key, value } = current_ty.codegen_repr() else {
        return array_value;
    };
    if value.codegen_repr() == PhpType::Mixed {
        return array_value;
    }
    let updated_ty = PhpType::AssocArray { key, value: Box::new(PhpType::Mixed) };
    // `HashToMixed` consumes its input owner and a reference-bound local's load is borrowed.
    let array_value = if ctx.is_ref_bound_local(array) {
        crate::ir_lower::ownership::acquire_if_refcounted(ctx, array_value, Some(span))
    } else {
        array_value
    };
    let converted = ctx.emit_value(
        Op::HashToMixed,
        vec![array_value.value],
        None,
        updated_ty.clone(),
        Op::HashToMixed.default_effects(),
        Some(span),
    );
    ctx.store_mutated_local(array, converted, updated_ty, Some(span));
    converted
}

/// Returns the payload type a fallback reference binding exposes through its local.
///
/// A hash entry is promoted to a managed cell whose payload is always a boxed Mixed value, so
/// the bound local must read it as Mixed even when the hash's declared value type is concrete.
/// Packed storage instead exposes the element's inline address with its own raw layout.
fn array_element_type_for_reference_bind(
    ctx: &LoweringContext<'_, '_>,
    array: LoweredValue,
) -> PhpType {
    match ctx.builder.value_php_type(array.value).codegen_repr() {
        PhpType::Array(element) => element.codegen_repr(),
        _ => PhpType::Mixed,
    }
}

/// Preserves the established typed and boxed writer after a native incdec guard.
#[allow(clippy::too_many_arguments)]
fn lower_array_assign_from_value(
    ctx: &mut LoweringContext<'_, '_>, array: &str, array_value: Option<LoweredValue>,
    index: &Expr, value: &Expr, span: Span, key_already_diagnosed: bool, incdec: Option<bool>,
    auto_viv: Option<PhpType>,
) {
    // `ArrayReference` is the parser's marker for an element that shares its place's cell: the
    // same rebinding as `Reference`, kept on its own writer when the source cannot be bound in place.
    let reference = match &value.kind {
        ExprKind::Reference(source) => Some((source, false)),
        ExprKind::ArrayReference(source) => Some((source, true)),
        _ => None,
    };
    if let Some((source, marker)) = reference {
        if let ExprKind::Variable(source_name) = &source.kind {
            if lower_array_reference_assignment(
                ctx, array, array_value, index, source, source_name, span,
                key_already_diagnosed, incdec, auto_viv.clone(), marker,
            ) {
                return;
            }
        }
    }
    if let Some(increment) = incdec {
        if matches!(ctx.local_type(array).codegen_repr(), PhpType::Buffer(_)) {
            let array_value = match array_value {
                Some(container) => container,
                None => load_array_local_for_write(ctx, array, span),
            };
            if let Some(update) = super::buffer_element_updates::statement_update(
                ctx, array_value, value, increment,
            ) {
                super::buffer_element_updates::lower_local_update(
                    ctx, array_value, index, &update, span,
                );
                return;
            }
            // Nothing consumed the load: the ordinary writer below fetches its own.
            if auto_viv.is_none() && ctx.value_is_owning_temporary(array_value) {
                crate::ir_lower::ownership::release_if_owned(ctx, array_value, Some(span));
            }
        }
    }
    // The path is chosen from the representation the container would load with, without loading
    // it: the container is fetched below, after the key and the value. A real load taken here
    // was left behind once the chosen path loaded again, and a load that unboxes a Mixed-storage
    // slot holds its own reference -- `$set = []; $set['k'] = true;` leaked the array per write
    // in any function whose frame widened to boxed slots.
    // `$boxed[$k] = &$x` binds a reference, which the boxed writer cannot carry: the general
    // path below materializes it through `lower_array_reference_or_value`.
    // A raw scalar local (an `int &$x` that an `eval()` may have retyped, seen through a native
    // reference view) has no array writer either: `array_set_op` sends it to the boxed writer,
    // which boxes the scalar so the runtime dispatch (string offset or PHP's scalar error) decides.
    // The raw IR types are the ones `array_set_op` maps to `Op::RuntimeCall` for a plain scalar.
    if auto_viv.is_none()
        && matches!(
            ctx.peek_local_load_ir_type(array),
            IrType::Heap(crate::ir::IrHeapKind::Mixed | crate::ir::IrHeapKind::Union)
                | IrType::I64
                | IrType::F64
        )
        && !matches!(value.kind, ExprKind::ArrayReference(_))
        // An operand that rebinds the receiver (`$a = null; $a[0] = count($a = [10, 20])`) changes
        // the container kind before the write, so the typed writer below picks it afterwards.
        && !crate::ir_lower::expr::expr_writes_local(value, array)
        && !crate::ir_lower::expr::expr_writes_local(index, array)
    {
        lower_boxed_array_set(ctx, array, index, value, span, key_already_diagnosed);
        return;
    }
    let (index_value, value_value, index_pins) = lower_write_key_and_value(ctx, index, value);
    finish_array_local_set(
        ctx, array, array_value, index, value, index_value, value_value, index_pins, span,
        key_already_diagnosed, auto_viv, false,
    );
}

/// Lowers a typed element write into a fetched receiver, from already-lowered operands.
///
/// This is the tail of `lower_array_assign_from_value`, split out so the late-fetch path (an
/// operand may write the receiver, see `element_write_order`) runs the same storage selection,
/// promotion and store-back choreography. `fetched_late` says the receiver was fetched after
/// the operands ran, so it is current and must not be re-read.
#[allow(clippy::too_many_arguments)]
pub(super) fn finish_array_local_set(
    ctx: &mut LoweringContext<'_, '_>, array: &str, array_value: Option<LoweredValue>,
    index: &Expr, value: &Expr, mut index_value: LoweredValue, mut value_value: LoweredValue,
    mut index_pins: Vec<crate::ir_lower::expr::PinnedInFlightOwner>, span: Span,
    key_already_diagnosed: bool, auto_viv: Option<PhpType>, fetched_late: bool,
) {
    // `??=` borrows its result temp: the slot keeps the reference and hands it to the
    // expression consumer, so the container write must retain its own owner instead of
    // adopting the temp (which would leave a dangling hash entry after the merge releases it).
    value_value = ctx.borrow_write_operand_if_needed(value_value, span);
    // The offset and value expressions have run. The container is fetched for writing only now,
    // as PHP does: a value that grows the array (`$a['x'] = grow($a)` with a by-reference `grow`)
    // reallocates it, and a pointer loaded first would write into the old block. An early load
    // that the chosen path then loads again also leaked a reference for Mixed-storage slots.
    // Only an auto-vivified container is built up front; it is published here. A local receiver
    // may have been reassigned by one of the operands (`$a[0] = count($a = [10, 20])`): the
    // container captured before evaluation would overwrite that assignment on store-back, so
    // the slot is re-read and auto-vivified only when it is still unbound.
    if ctx.builder.insertion_block_is_terminated() {
        return;
    }
    let writes_receiver = !fetched_late
        && (crate::ir_lower::expr::expr_writes_local(value, array)
            || crate::ir_lower::expr::expr_writes_local(index, array));
    let array_value = match (auto_viv, array_value) {
        (Some(ty), Some(container)) if writes_receiver => {
            super::array_write_storage::publish_current_auto_vivified_container(
                ctx, array, container, ty, span,
            )
        }
        (Some(ty), Some(container)) => super::array_write_storage::publish_auto_vivified_container(
            ctx, array, container, ty, span,
        ),
        (None, Some(container)) if !writes_receiver => container,
        _ => load_array_local_for_write(ctx, array, span),
    };
    // The receiver may have changed kind while the operands ran (`$a = null; $a[0] =
    // count($a = [10, 20])` binds a packed array over a killed slot). Select the writer and
    // retype the value from the container that is actually stored now.
    let op = array_set_op(array_value.ir_type);
    let container_ty = ctx.builder.value_php_type(array_value.value);
    value_value = ctx.retype_value_for_container_element(&container_ty, value_value, Some(value.span));
    // A boxed operand the checker typed as the payload this container stores is written as
    // that payload, so the keyed write keeps the element layout every checked reader expects.
    if let Some(element) = crate::ir_lower::expr::container_element_type(&container_ty) {
        value_value = crate::ir_lower::expr::project_element_value(
            ctx, value_value, value.span, None, Some(&element),
        );
    }
    // A hash whose stamped value type cannot hold the assigned value widens its storage first,
    // like the indexed path does; PHP's untyped arrays keep the runtime value (#1951).
    // A `static` hash keeps one storage type across calls, so this write cannot widen it the way
    // it widens an ordinary local: `$s['k'] = $s['k'] + 1` produced a boxed sum, the slot was
    // rewritten as `array<string, mixed>`, and the next call still read `int` values -- the box's
    // address. Coerce into the slot's int element BEFORE the widening below looks at the value.
    if op == Op::HashSet && matches!(ctx.local_kinds.get(array), Some(LocalKind::StaticLocal)) {
        let current_ty = ctx.builder.value_php_type(array_value.value);
        value_value = super::array_write_storage::coerce_static_hash_set_value(
            ctx,
            &current_ty,
            value_value,
            Some(value.span),
        );
    }
    let (array_value, hash_storeback) = if op == Op::HashSet {
        super::array_write_storage::prepare_hash_local_write(ctx, array, array_value, value_value, span)
    } else {
        (array_value, None)
    };
    if op == Op::ArraySet
        && ctx.is_promotable_array_local(array)
        && matches!(ctx.builder.value_php_type(array_value.value).codegen_repr(),
            PhpType::Array(element) if element.codegen_repr() == PhpType::Int)
    {
        lower_promotable_array_local_set(
            ctx,
            array,
            array_value,
            index_value,
            value_value,
            std::mem::take(&mut index_pins),
            index.span,
            value.span,
            span,
            key_already_diagnosed,
        );
        return;
    }
    // Concrete string keys normally select associative storage. Ref-bound Mixed-slot arrays and
    // copies of by-reference variadic collectors use the shared writer, preserving invoker
    // markers and keeping numeric strings indexed. A boxed Mixed/Union index may hold either
    // an integer or a string key (foreach loop keys are always Mixed in EIR via
    // `Op::IterCurrentKey`), so it goes through `Op::ArraySetMixedKey`, whose
    // runtime helper keeps integer keys on indexed storage (preserving indexed
    // consumers like `implode`) and promotes only string keys to a hash. This
    // stops a `foreach($arr as $k=>$v) $dst[$k]=$v` rebuild from collapsing a
    // string key onto int 0. A foreach key over a concretely-indexed array is
    // known to be int-valued, so it is left on the coerce path to avoid
    // needlessly dispatching.
    let empty_sparse_key = matches!(ctx.builder.value_php_type(array_value.value).codegen_repr(),
        PhpType::Array(element) if is_empty_indexed_array_element(&element))
        && crate::types::empty_array_key_requires_hash_storage(index)
        && !index_is_boxed_mixed_key(index_value.ir_type);
    let nonempty_sparse_key = matches!(ctx.builder.value_php_type(array_value.value).codegen_repr(),
        PhpType::Array(element) if !is_empty_indexed_array_element(&element))
        && crate::types::nonempty_array_key_forces_hash_storage(index)
        && !index_is_boxed_mixed_key(index_value.ir_type);
    let mixed_elements = matches!(ctx.builder.value_php_type(array_value.value).codegen_repr(),
        PhpType::Array(element) if element.codegen_repr() == PhpType::Mixed);
    let reference_array = mixed_elements
        && (ctx.is_ref_bound_local(array) || ctx.local_may_contain_reference_markers(array));
    let reference_string_key = reference_array && index_value.ir_type == IrType::Str;
    // The checker promoted this write because its integer key may land past the end of the
    // non-empty packed array the local holds, where `ArraySet` would zero-fill the gap. The
    // decision is the checker's (it alone sees the loop-counter proofs), and it is acted on only
    // while the value is still a typed packed array: a loop contract may already have converted it.
    // The key gate mirrors the checker's: the checker walks a body more than once and specializes
    // it per call site, so a site recorded under an integer key must not act where this
    // specialization holds a boxed key, which the checker routes to `Array(Mixed)` instead. A raw
    // float key normalizes to an integer key in the checker too, and the hash writer converts it
    // once with its precision diagnostic.
    let recorded_sparse_key = op == Op::ArraySet
        && !mixed_elements
        && matches!(index_value.ir_type, IrType::I64 | IrType::F64)
        && ctx.is_recorded_sparse_key_write(span, array)
        && matches!(ctx.builder.value_php_type(array_value.value).codegen_repr(),
            PhpType::Array(element) if !is_empty_indexed_array_element(&element));
    if op == Op::ArraySet
        && (index_value.ir_type == IrType::Str
            || empty_sparse_key
            || (nonempty_sparse_key && !reference_array)
            || recorded_sparse_key)
        && !reference_string_key
    {
        lower_array_key_hash_promotion(
            ctx,
            array,
            array_value,
            index_value,
            value_value,
            std::mem::take(&mut index_pins),
            span,
            key_already_diagnosed,
        );
        return;
    }
    // Contextual storage may already have widened an empty destination to Mixed slots.
    // A scalar key can still be negative or sparse, even when arithmetic lowering
    // produced an unboxed integer for a checker-facing Mixed expression. Even a
    // literal zero must preserve an existing invoker marker through the shared writer.
    if op == Op::ArraySet
        && mixed_elements
        && !index_is_boxed_mixed_key(index_value.ir_type)
        && !index_is_foreach_int_key(ctx, index)
        && (index_value.ir_type == IrType::Str
            || crate::types::empty_array_key_requires_hash_storage(index)
            || matches!(value_value.ir_type,
                IrType::Heap(crate::ir::IrHeapKind::Mixed | crate::ir::IrHeapKind::Union)))
    {
        // A later eval barrier can widen a local string key to Mixed storage. Its earlier
        // Str load then owns the detached copy produced by `__rt_mixed_cast_string`, even
        // though the EIR load still looks borrowed. Remember that provisional owner before
        // `box_value_as_mixed` persists its own key copy; owning temporaries are retired by
        // the boxer itself and must not be released twice here.
        let release_detached_string_key = index_value.ir_type == IrType::Str
            && !ctx.value_is_owning_temporary(index_value)
            && ctx.value_needs_release_after_use(index_value);
        let key = ctx.box_value_as_mixed(index_value, PhpType::Mixed, Some(index.span));
        crate::ir_lower::expr::unpin_in_flight_owners(
            ctx,
            std::mem::take(&mut index_pins),
            index.span,
        );
        lower_mixed_key_array_set(
            ctx, array, array_value, key, value_value, span, key_already_diagnosed,
        );
        if release_detached_string_key {
            crate::ir_lower::ownership::release_if_owned(ctx, index_value, Some(index.span));
        }
        crate::ir_lower::ownership::release_if_owned(ctx, key, Some(index.span));
        return;
    }
    if op == Op::ArraySet && index_value.ir_type == IrType::TaggedScalar {
        // The mixed-key helper reads a boxed key. Preserve null's tag while
        // adapting an inline nullable scalar, then retire the unconsumed box.
        let key = ctx.box_value_as_mixed(index_value, PhpType::Mixed, Some(index.span));
        crate::ir_lower::expr::unpin_in_flight_owners(
            ctx,
            std::mem::take(&mut index_pins),
            index.span,
        );
        release_persisted_string_operand(ctx, index_value, span);
        lower_mixed_key_array_set(
            ctx, array, array_value, key, value_value, span, key_already_diagnosed,
        );
        crate::ir_lower::ownership::release_if_owned(ctx, key, Some(index.span));
        return;
    }
    if op == Op::ArraySet
        && index_is_boxed_mixed_key(index_value.ir_type)
        && !index_is_foreach_int_key(ctx, index)
    {
        crate::ir_lower::expr::unpin_in_flight_owners(
            ctx,
            std::mem::take(&mut index_pins),
            index.span,
        );
        lower_mixed_key_array_set(
            ctx, array, array_value, index_value, value_value, span, key_already_diagnosed,
        );
        // The helper only borrows the key cell: a call's fresh key (`$map[key()] = 1`) is
        // released here, as the boxed scalar key above is; the backend skips a borrowed one.
        crate::ir_lower::ownership::release_if_owned(ctx, index_value, Some(index.span));
        return;
    }
    if op == Op::ArraySet
        && index_value.ir_type == IrType::I64
        && index_requires_runtime_array_key_dispatch(index)
    {
        let index_value = ctx.box_value_as_mixed(index_value, PhpType::Mixed, Some(index.span));
        crate::ir_lower::expr::unpin_in_flight_owners(
            ctx,
            std::mem::take(&mut index_pins),
            index.span,
        );
        lower_mixed_key_array_set(
            ctx, array, array_value, index_value, value_value, span, key_already_diagnosed,
        );
        // The helper only borrows the key cell, so the box made for this write is dropped here.
        crate::ir_lower::ownership::release_if_owned(ctx, index_value, Some(index.span));
        return;
    }
    if op == Op::ArraySet {
        crate::ir_lower::expr::unpin_in_flight_owners(
            ctx,
            std::mem::take(&mut index_pins),
            index.span,
        );
        index_value = coerce_array_key_to_int_at_span(
            ctx, index_value, Some(index.span), key_already_diagnosed,
        );
        // A reference marker is the slot's new IDENTITY, not a value to narrow into the current
        // element type: casting it to `int` stored the referenced value's copy and dropped the
        // reference. Left Mixed, the write below widens the container to boxed slots instead.
        if !matches!(value.kind, ExprKind::ArrayReference(_)) {
            let array_ty = ctx.builder.value_php_type(array_value.value);
            value_value =
                coerce_indexed_array_set_value(ctx, &array_ty, value_value, Some(value.span));
        }
    }
    if op == Op::BufferSet {
        crate::ir_lower::expr::unpin_in_flight_owners(
            ctx,
            std::mem::take(&mut index_pins),
            index.span,
        );
        index_value = coerce_to_int_at_span(ctx, index_value, Some(index.span));
        let buffer_ty = ctx.builder.value_php_type(array_value.value);
        value_value = coerce_buffer_set_value(ctx, &buffer_ty, value_value, Some(value.span));
    }
    if op == Op::ArraySet {
        let (array_value, updated_ty, needs_storeback) =
            prepare_indexed_array_local_set(ctx, array_value, value_value, span);
        ctx.emit_void(
            op,
            vec![array_value.value, index_value.value, value_value.value],
            None,
            op.default_effects(),
            Some(span),
        );
        let elem_ty = indexed_array_write_element_type(ctx, array_value, updated_ty.as_ref());
        finish_indexed_array_local_write(
            ctx,
            array,
            array_value,
            updated_ty,
            needs_storeback,
            span,
        );
        release_indexed_array_write_operand(ctx, elem_ty.as_ref(), value_value, span);
        return;
    }
    lower_concrete_array_set_values(
        ctx,
        array_value,
        index_value,
        value_value,
        index_pins,
        span,
        key_already_diagnosed,
    );
    super::array_write_storage::finish_hash_local_write(
        ctx, array, array_value, hash_storeback, span,
    );
}

/// Stores evaluated operands after concrete storage promotion and scalar coercion are complete.
pub(super) fn lower_concrete_array_set_values(
    ctx: &mut LoweringContext<'_, '_>, array: LoweredValue,
    index: LoweredValue, value: LoweredValue,
    index_pins: Vec<crate::ir_lower::expr::PinnedInFlightOwner>,
    span: Span, key_already_diagnosed: bool,
) {
    let op = array_set_op(array.ir_type);
    ctx.emit_void(
        op,
        vec![array.value, index.value, value.value],
        (op == Op::HashSet && key_already_diagnosed).then_some(Immediate::Bool(true)),
        op.default_effects(),
        Some(span),
    );
    crate::ir_lower::expr::unpin_in_flight_owners(ctx, index_pins, span);
    if op == Op::HashSet { release_hash_key_operand(ctx, index, span); }
    else { release_persisted_string_operand(ctx, index, span); }
    if op == Op::RuntimeCall {
        release_object_offset_set_operand(ctx, value, span);
        // The key is borrowed by `offsetSet()` too. An object key unboxed from a slot another
        // store widened to boxed storage (`$s[$q] = 1` with `$q` later reassigned) is an owned
        // unbox, and `$s[new P()] = 1` builds one; neither was released.
        if !matches!(ctx.builder.value_php_type(index.value).codegen_repr(), PhpType::Str) {
            release_object_offset_set_operand(ctx, index, span);
        }
    } else {
        release_persisted_string_operand(ctx, value, span);
    }
}

/// Releases the value an `ArrayAccess` write handed to `offsetSet()`.
///
/// `$o[$k] = v` on an object is a method call: `offsetSet()` BORROWS its arguments and acquires
/// what it stores, so a fresh temporary of any kind is still this write's to drop. Releasing
/// only strings leaked one array per `$o[$k] = [ ... ]` -- every `SplObjectStorage`/`WeakMap`
/// entry and every user `ArrayAccess` write of a literal.
pub(in crate::ir_lower) fn release_object_offset_set_operand(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    span: Span,
) {
    // A closure read out of a local that a later store widens to boxed Mixed is its own retained
    // descriptor; finalization prunes this provisional release when the local stays callable.
    let detached_callable = ctx.builder.value_php_type(value.value).codegen_repr() == PhpType::Callable
        && ctx.value_needs_release_after_use(value);
    if ctx.value_is_owning_temporary(value) || detached_callable {
        crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
    }
}

/// Returns whether an integer-keyed indexed write needs a runtime storage dispatch.
///
/// Dense indexed storage can represent only known non-negative literal offsets. A dynamic
/// integer may be negative or sparse, both of which require hash storage in PHP; boxing it and
/// routing through `ArraySetMixedKey` keeps the dense fast path for proven literals while the
/// runtime helper promotes the other cases without losing the key.
fn index_requires_runtime_array_key_dispatch(index: &Expr) -> bool {
    !matches!(index.kind, ExprKind::IntLiteral(value) if value >= 0)
}

/// Roots and retires operands borrowed by the boxed writer, including on same-frame catches.
/// The backend copies strings and retains other payloads in a separate consumed box.
/// `key_already_diagnosed` marks the write half of a compound update, whose read already
/// reported a float key's conversion, so the boxed writer rebuilds the key silently.
pub(super) fn lower_boxed_array_set(
    ctx: &mut LoweringContext<'_, '_>,
    array: &str,
    index: &Expr,
    value: &Expr,
    span: Span,
    key_already_diagnosed: bool,
) {
    let mut roots = Vec::new();
    let mut lower_operand = |ctx: &mut LoweringContext<'_, '_>, expr: &Expr| {
        let value = lower_expr(ctx, expr);
        let (value, root) = crate::ir_lower::expr::root_owned_call_operand(ctx, value, expr.span);
        if let Some(root) = root { roots.push(root); }
        value
    };
    // Preserve the existing PHP ordering for bare variable keys versus computed keys.
    let (index, value) = if matches!(index.kind, ExprKind::Variable(_)) {
        let value = lower_operand(ctx, value);
        (lower_operand(ctx, index), value)
    } else {
        let index = lower_operand(ctx, index);
        (index, lower_operand(ctx, value))
    };
    // The box is detached and fetched AFTER the operands, like the typed paths: a by-reference
    // call among them (`$v['r'] = rec($v)`) detaches and republishes the shared cell's box, and a
    // box fetched first received the write and was then dropped -- every such entry vanished.
    // Each operand is rooted above, so one BORROWED from that box (`$context['_parent'] =
    // $context`, which every compiled Twig template starts its loops with) stays alive across
    // the detach, which stores a clone into the slot and releases the box it held.
    if ctx.builder.insertion_block_is_terminated() {
        return;
    }
    // Rooting only covers OWNED temporaries: a borrowed operand (the local itself, or one of its
    // elements) has no root, and the detach below would free the box it reads from. A lifetime
    // pin keeps each borrowed operand alive across the detach and the write.
    // The pin is rooted like the owned operands: a throw out of the write (a ValueError from an
    // element view's offset handler) would otherwise unwind past it and leak the borrowed
    // string's persisted copy.
    for operand in [index, value] {
        if ctx.value_is_owning_temporary(operand) {
            continue;
        }
        let pin = crate::ir_lower::ownership::acquire_lifetime_pin_if_refcounted(
            ctx, operand, Some(span),
        );
        if pin.value != operand.value {
            let (_, root) = crate::ir_lower::expr::root_owned_call_operand(ctx, pin, span);
            if let Some(root) = root { roots.push(root); }
        }
    }
    let array = load_array_local_for_write(ctx, array, span);
    let array = boxed_invalid_scalar_receiver(ctx, array, span);
    let (array, receiver_owner) =
        super::nested_array_writes::root_static_update_receiver(ctx, array, span);
    if let Some(owner) = receiver_owner { roots.push(owner); }
    string_offset_writes::lower_boxed_set(
        ctx, array, index, value, span, key_already_diagnosed,
    );
    for root in roots.into_iter().rev() {
        crate::ir_lower::expr::retire_owned_call_operand(ctx, root, span);
    }
}

/// Stores operands that the caller already evaluated while preserving boxed-writer unwind roots.
pub(super) fn lower_boxed_array_set_values(
    ctx: &mut LoweringContext<'_, '_>,
    array: LoweredValue,
    index: LoweredValue,
    value: LoweredValue,
    span: Span,
    key_already_diagnosed: bool,
) {
    let mut roots = Vec::new();
    let array = boxed_invalid_scalar_receiver(ctx, array, span);
    let (array, receiver_owner) = super::nested_array_writes::root_static_update_receiver(ctx, array, span);
    if let Some(owner) = receiver_owner { roots.push(owner); }
    let mut root = |ctx: &mut LoweringContext<'_, '_>, operand: LoweredValue| {
        if crate::ir_lower::erased_writes::is_lent_operand(ctx, operand.value) { return operand; }
        let (operand, owner) = crate::ir_lower::expr::root_owned_call_operand(ctx, operand, span);
        if let Some(owner) = owner {
            roots.push(owner);
        }
        operand
    };
    let index = root(ctx, index);
    let value = root(ctx, value);
    string_offset_writes::lower_boxed_set(
        ctx, array, index, value, span, key_already_diagnosed,
    );
    for root in roots.into_iter().rev() {
        crate::ir_lower::expr::retire_owned_call_operand(ctx, root, span);
    }
}

/// Routes impossible integer/float stores through the existing boxed PHP error path.
fn boxed_invalid_scalar_receiver(
    ctx: &mut LoweringContext<'_, '_>, array: LoweredValue, span: Span,
) -> LoweredValue {
    if matches!(ctx.builder.value_php_type(array.value).codegen_repr(), PhpType::Int | PhpType::Float) {
        ctx.box_value_as_mixed(array, PhpType::Mixed, Some(span))
    } else { array }
}

/// Coerces a buffer element write value into the scalar storage accepted by `BufferSet`.
pub(super) fn coerce_buffer_set_value(
    ctx: &mut LoweringContext<'_, '_>,
    buffer_ty: &PhpType,
    value: LoweredValue,
    span: Option<Span>,
) -> LoweredValue {
    let coerced = match buffer_ty.codegen_repr() {
        PhpType::Buffer(elem_ty) => match elem_ty.storage_value_type().codegen_repr() {
            PhpType::Float => coerce_to_float(ctx, value, span),
            PhpType::Int | PhpType::Bool => coerce_to_int(ctx, value, span),
            _ => value,
        },
        _ => value,
    };
    if coerced.value != value.value && ctx.value_is_owning_temporary(value) {
        crate::ir_lower::ownership::release_if_owned(ctx, value, span);
    }
    coerced
}

/// Writes into a promotable `array<int>` local through the heap-kind-dispatching `ArraySet`.
///
/// The checker kept the local typed although the key may skip a slot, so codegen decides at run
/// time: a key in `[0, count]` writes the packed slot, any other key promotes the storage to a
/// hash once, and a local promoted earlier writes its hash. A boxed key is passed through for
/// codegen to normalize (numeric strings become integers, strings stay hash keys); a nullable key
/// is boxed so `null` keeps PHP's empty-string key; a float key converts with its diagnostic. A
/// nullable integer value stays tagged so a `null` is stored as `null`, not as zero.
/// A boxed key is only borrowed by the backend and is released after the write when it owns.
fn lower_promotable_array_local_set(
    ctx: &mut LoweringContext<'_, '_>,
    array: &str,
    array_value: LoweredValue,
    index_value: LoweredValue,
    value_value: LoweredValue,
    index_pins: Vec<crate::ir_lower::expr::PinnedInFlightOwner>,
    index_span: Span,
    value_span: Span,
    span: Span,
    key_already_diagnosed: bool,
) {
    crate::ir_lower::expr::unpin_in_flight_owners(ctx, index_pins, index_span);
    // The backend only borrows a boxed key, so an owning one (`$j + 1`, a call's result, or the
    // box made here) is released after the write, exactly as the boxed-key writer's callers do.
    let (index_value, boxed_key) = match index_value.ir_type {
        IrType::I64 => (index_value, None),
        IrType::Heap(crate::ir::IrHeapKind::Mixed) => (index_value, Some(index_value)),
        IrType::TaggedScalar | IrType::Heap(crate::ir::IrHeapKind::Union) | IrType::Str => {
            let key = ctx.box_value_as_mixed(index_value, PhpType::Mixed, Some(index_span));
            release_persisted_string_operand(ctx, index_value, span);
            (key, Some(key))
        }
        _ => (
            coerce_array_key_to_int_at_span(ctx, index_value, Some(index_span), key_already_diagnosed),
            None,
        ),
    };
    // A `?int` local read the checker viewed as `mixed` arrives freshly boxed; the write takes
    // the tagged scalar inside instead, keeps its `null`, and retires the unused box.
    let mut value_value = unboxed_tagged_scalar_write_value(ctx, value_value, value_span);
    // The checker only admits an integer or a nullable integer here, so a boxed value is a `?int`
    // read of a key (`$a[$k] = $a[$miss]`): its `null` must reach the hash as `null`, not as the
    // zero a coercion to `int` would store.
    if value_value.ir_type == IrType::Heap(crate::ir::IrHeapKind::Mixed)
        && matches!(
            ctx.builder.value_php_type(array_value.value).codegen_repr(),
            PhpType::Array(element) if element.codegen_repr() == PhpType::Int
        )
    {
        let boxed = value_value;
        value_value = super::return_coercions::coerce_to_tagged_scalar(ctx, boxed, Some(value_span));
        crate::ir_lower::ownership::release_if_owned(ctx, boxed, Some(value_span));
    }
    // A nullable integer stays tagged: codegen keeps its `null` as a null entry of the promoted
    // hash rather than the zero a coercion to `int` would store.
    let (value_value, (array_value, updated_ty, needs_storeback)) =
        if value_value.ir_type == IrType::TaggedScalar {
            (value_value, (array_value, None, false))
        } else {
            let array_ty = ctx.builder.value_php_type(array_value.value);
            let value_value =
                coerce_indexed_array_set_value(ctx, &array_ty, value_value, Some(value_span));
            (value_value, prepare_indexed_array_local_set(ctx, array_value, value_value, span))
        };
    ctx.emit_void(
        Op::ArraySet,
        vec![array_value.value, index_value.value, value_value.value],
        Some(Immediate::PromotableArray),
        Op::ArraySet.default_effects(),
        Some(span),
    );
    let elem_ty = indexed_array_write_element_type(ctx, array_value, updated_ty.as_ref());
    finish_indexed_array_local_write(ctx, array, array_value, updated_ty, needs_storeback, span);
    release_indexed_array_write_operand(ctx, elem_ty.as_ref(), value_value, span);
    if let Some(key) = boxed_key {
        crate::ir_lower::ownership::release_if_owned(ctx, key, Some(index_span));
    }
}

/// Returns the tagged scalar a fresh `MixedBox` wraps, releasing the box, or `value` unchanged.
fn unboxed_tagged_scalar_write_value(
    ctx: &mut LoweringContext<'_, '_>,
    value: LoweredValue,
    span: Span,
) -> LoweredValue {
    let Some(inner) = ctx
        .builder
        .value_defining_instruction(value.value)
        .filter(|inst| inst.op == Op::MixedBox)
        .and_then(|inst| inst.operands.first().copied())
    else {
        return value;
    };
    if ctx.builder.value_type(inner) != IrType::TaggedScalar {
        return value;
    }
    crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
    LoweredValue { value: inner, ir_type: IrType::TaggedScalar }
}

/// Promotes string-key or potentially sparse first writes into associative storage.
pub(super) fn lower_array_key_hash_promotion(
    ctx: &mut LoweringContext<'_, '_>,
    array: &str,
    array_value: LoweredValue,
    index: LoweredValue,
    value: LoweredValue,
    index_pins: Vec<crate::ir_lower::expr::PinnedInFlightOwner>,
    span: Span,
    key_already_diagnosed: bool,
) {
    let current_ty = ctx.builder.value_php_type(array_value.value);
    let value_ty = ctx.builder.value_php_type(value.value);
    let assoc_ty = promoted_assoc_array_type(current_ty, value_ty);
    ctx.prepare_mutated_local_owner_for_backend_retire(array, array_value, assoc_ty.clone(), Some(span));
    // The slot's reference moves into the conversion; codegen consumes only a marked move.
    let hash = ctx.emit_local_array_to_hash_move(array, array_value, assoc_ty.clone(), span);
    ctx.emit_void(
        Op::HashSet,
        vec![hash.value, index.value, value.value],
        key_already_diagnosed.then_some(Immediate::Bool(true)),
        Op::HashSet.default_effects(),
        Some(span),
    );
    crate::ir_lower::expr::unpin_in_flight_owners(ctx, index_pins, span);
    release_persisted_string_operand(ctx, index, span);
    release_persisted_string_operand(ctx, value, span);
    ctx.store_prepared_mutated_local(array, hash, assoc_ty, Some(span));
}

/// Writes `value` into the indexed local `array` under a boxed Mixed/Union key.
///
/// The destination stays statically `Array(Mixed)` (so indexed consumers such as
/// `implode` keep routing to the indexed path) while `Op::ArraySetMixedKey`
/// dispatches the key tag at runtime: integer keys stay on indexed storage and
/// string keys promote the destination to a hash. This is the Mixed-key analogue
/// of `lower_array_key_hash_promotion`, which promotes known hash-key writes.
pub(super) fn lower_mixed_key_array_set(
    ctx: &mut LoweringContext<'_, '_>,
    array: &str,
    array_value: LoweredValue,
    index: LoweredValue,
    value: LoweredValue,
    span: Span,
    key_already_diagnosed: bool,
) {
    let mixed_array_ty = PhpType::Array(Box::new(PhpType::Mixed));
    let operand_pins = crate::ir_lower::expr::pin_in_flight_owners(
        ctx,
        &[index.value, value.value],
        span,
    );
    // The helper consumes the slot's reference and hands back the one the slot will own -- the
    // same array written in place, a grown or split copy, or the hash it promoted to -- so this is
    // the consuming-mutation protocol `lower_array_key_hash_promotion` uses: a boxed owner is
    // dropped before the write, and the result is stored without releasing the old pointer, which
    // the growth may already have freed or the split left to its other owner.
    ctx.prepare_mutated_local_owner(array, array_value, mixed_array_ty.clone(), Some(span));
    let result = ctx.emit_value(
        Op::ArraySetMixedKey,
        vec![array_value.value, index.value, value.value],
        key_already_diagnosed.then_some(Immediate::Bool(true)),
        mixed_array_ty.clone(),
        Op::ArraySetMixedKey.default_effects(),
        Some(span),
    );
    // The runtime consumes one destination owner and transfers its replacement to the store.
    // Final Mixed frame storage must adopt that owner rather than retain and abandon it.
    ctx.builder.set_value_ownership(result.value, crate::ir::Ownership::Owned);
    crate::ir_lower::expr::unpin_in_flight_owners(ctx, operand_pins, span);
    ctx.store_prepared_mutated_local(array, result, mixed_array_ty, Some(span));
    // The key cell is the caller's to release: the helper only borrows it, and every caller drops
    // the box it made (or the fresh key a call produced) after this returns.
    // The backend retains a Mixed value before the helper stores it, so a call's fresh value cell
    // is released here like any other Mixed-element write operand (`$map[$k] = value()`). A boxed
    // temporary -- an element just read with `$values[$i]` -- keeps its own reference too
    // (`$chunk[$k] = $values[$k]` in a loop that had widened `$k` leaked one box per iteration).
    release_indexed_array_write_operand(ctx, Some(&PhpType::Mixed), value, span);
    // A fresh string the box COPIED -- `$out[$key] = (string) $value` -- is still this write's
    // to drop; without it every such element leaked the cast's string. One the box took over (a
    // call result) is not.
    release_string_copied_into_box(ctx, value, span);
}

/// Returns the associative type produced by a string-key write to an indexed array.
pub(super) fn promoted_assoc_array_type(current_ty: PhpType, value_ty: PhpType) -> PhpType {
    let value_ty = normalize_array_write_element_type(value_ty.codegen_repr());
    let assoc_value_ty = match current_ty.codegen_repr() {
        PhpType::Array(elem_ty) if is_empty_indexed_array_element(elem_ty.as_ref()) => value_ty,
        PhpType::Array(elem_ty) => {
            let elem_ty = normalize_array_write_element_type(elem_ty.codegen_repr());
            if elem_ty == value_ty {
                elem_ty
            } else {
                PhpType::Mixed
            }
        }
        _ => PhpType::Mixed,
    };
    PhpType::AssocArray {
        key: Box::new(PhpType::Mixed),
        value: Box::new(assoc_value_ty),
    }
}

/// Whether `expr` contains an `eval()` whose code is a string literal (the only eval a
/// build without the interpreter still runs); every other eval there raises instead of running code.
fn contains_literal_eval(expr: &Expr) -> bool {
    let text = format!("{expr:?}");
    let mut rest = text.as_str();
    while let Some(at) = rest.find("\"eval\"") {
        let after = &rest[at..];
        let window_end = after.find("FunctionCall").unwrap_or(after.len()).min(240);
        if after[..window_end].contains("args: [Expr { kind: StringLiteral(") {
            return true;
        }
        rest = &after[5..];
    }
    false
}
