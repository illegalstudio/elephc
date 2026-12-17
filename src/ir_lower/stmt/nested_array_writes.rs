//! Purpose:
//! Nested write-context array autovivification.
//!
//! Called from:
//! - `crate::ir_lower::stmt`.
//!
//! Key details:
//! - Preserves statement ordering, CFG shape, EIR effects, and ownership contracts.
//! - String parents preserve reference markers and publish their stored child before leaf writes.

use super::*;
use super::nested_property_updates::{attached_property_root, capture_compound_rhs};

/// Writes an expression's captured nested update without repeating its key diagnoses.
pub(crate) fn lower_nested_array_assign_after_read(
    ctx: &mut LoweringContext<'_, '_>,
    target: &Expr,
    value: &Expr,
    span: Span,
) {
    lower_nested_array_assign_inner(ctx, target, value, span, true);
}

/// Lowers a nested array assignment that already carries an expression target.
pub(super) fn lower_nested_array_assign(
    ctx: &mut LoweringContext<'_, '_>,
    target: &Expr,
    value: &Expr,
    span: Span,
) {
    // A function-scope `$GLOBALS['name'] = ...` addresses program storage by name; it must not
    // read the frame's projected `$GLOBALS` hash and write into that copy. The target key is a
    // literal, so evaluating the value here preserves PHP's order.
    if !ctx.in_main {
        if let ExprKind::ArrayAccess { array, index } = &target.kind {
            if matches!(&array.kind, ExprKind::Variable(root) if root == "GLOBALS") {
                if let ExprKind::StringLiteral(name) = &index.kind {
                    if ctx.global_write_names.contains(name) {
                        let value = lower_expr(ctx, value);
                        ctx.store_program_global(name, value, Some(span));
                        return;
                    }
                }
            }
        }
    }
    let weak_map_update = desugared_element_update(value, span, |read| read == target);
    if matches!(weak_map_update, None | Some(ElementUpdate::Compound | ElementUpdate::IncDec { .. }))
        && crate::ir_lower::expr::lower_weak_map_nested_assign(
            ctx, target, value, span,
            &|value, read| if weak_map_update.is_some() {
                super::nested_runtime_property_updates::with_read(value, read)
            } else { value.clone() },
        )
    {
        return;
    }
    if let Some((temp, rewritten, name)) =
        capture_globals_array_target(ctx, target, span, true)
    {
        lower_nested_array_assign_dispatch(ctx, &rewritten, value, span);
        let updated = ctx.load_local(&temp, Some(span));
        ctx.store_program_global(&name, updated, Some(span));
        return;
    }
    if super::native_reference_mutations::lower_target(ctx, target, span,
        |ctx| lower_nested_array_assign_dispatch(ctx, target, value, span)) { return; }
    lower_nested_array_assign_dispatch(ctx, target, value, span);
}

/// Returns the `$GLOBALS['literal']` node at the base of an array-access chain.
fn globals_array_root(expr: &Expr) -> Option<(&Expr, &str)> {
    match &expr.kind {
        ExprKind::ArrayAccess { array, index } => {
            if matches!(&array.kind, ExprKind::Variable(root) if root == "GLOBALS") {
                if let ExprKind::StringLiteral(name) = &index.kind {
                    return Some((expr, name));
                }
            }
            globals_array_root(array)
        }
        _ => None,
    }
}

/// Rebuilds an array-access chain with its `$GLOBALS['literal']` base replaced by a local.
fn replace_globals_array_root(expr: &Expr, name: &str, temp: &str) -> Expr {
    match &expr.kind {
        ExprKind::ArrayAccess { array, index } => {
            if matches!(&array.kind, ExprKind::Variable(root) if root == "GLOBALS")
                && matches!(&index.kind, ExprKind::StringLiteral(value) if value == name)
            {
                return Expr::new(ExprKind::Variable(temp.to_string()), expr.span);
            }
            Expr::new(
                ExprKind::ArrayAccess {
                    array: Box::new(replace_globals_array_root(array, name, temp)),
                    index: index.clone(),
                },
                expr.span,
            )
        }
        _ => expr.clone(),
    }
}

/// Copies a program global into a hidden temporary and rewrites the target's global base to it.
///
/// The caller performs the nested mutation on the temporary, then publishes it back through
/// `store_program_global`, matching PHP's in-place update of the global symbol.
pub(crate) fn capture_globals_array_target(
    ctx: &mut LoweringContext<'_, '_>,
    target: &Expr,
    span: Span,
    require_nested: bool,
) -> Option<(String, Expr, String)> {
    let (root, name) = globals_array_root(target)?;
    if require_nested && std::ptr::eq(root, target) {
        return None;
    }
    let name = name.to_string();
    let current = ctx.load_program_global(&name, span);
    // A synthetic PHP local rather than a hidden temp: the nested store path publishes a
    // mutated Mixed container back through an ordinary local slot, while hidden temporaries
    // are treated as detached values.
    let temp = ctx.declare_synthetic_php_local(PhpType::Mixed);
    ctx.store_local(&temp, current, PhpType::Mixed, Some(span));
    let rewritten = replace_globals_array_root(target, &name, &temp);
    Some((temp, rewritten, name))
}

/// Selects plain and updating deep stores after the native root layout is established./// Selects plain and updating deep stores after the native root layout is established.
fn lower_nested_array_assign_dispatch(
    ctx: &mut LoweringContext<'_, '_>, target: &Expr, value: &Expr, span: Span,
) {
    let update = desugared_element_update(value, span, |read| read == target);
    if let Some(ElementUpdate::NullCoalesce { read, default }) = update {
        let mut snapshots = Vec::new();
        let (read, write) = snapshot_nested_update_keys(ctx, read, &mut snapshots, false);
        crate::ir_lower::expr::lower_null_coalesce_update_stmt_to(ctx, &read, &write, default, span);
        retire_update_keys(ctx, snapshots, span);
        return;
    }
    if update.is_none() {
        super::nested_plain_writes::lower_store(ctx, target, value, span);
        return;
    }
    if matches!(&update, Some(ElementUpdate::Compound | ElementUpdate::IncDec { .. }))
        && crate::ir_lower::expr::lower_weak_map_incdec_stmt(ctx, value, span)
    {
        return;
    }
    let static_update = matches!(&update,
        Some(ElementUpdate::Compound | ElementUpdate::IncDec { .. }));
    let runtime_property = super::nested_write_sources::scoped_runtime_property_root(target);
    if static_update
        && (nested_target_has_static_array_root(ctx, target)
            || nested_target_has_local_array_root(ctx, target)
            || attached_property_root(ctx, target) || runtime_property)
    {
        let mut sources = Vec::new();
        let mut value = value.clone();
        // The parser already captured the receiver and raw name. PHP converts that name
        // only after the compound RHS, then both update halves share the converted string.
        if runtime_property { capture_compound_rhs(ctx, &mut value, &mut sources); }
        let target = super::nested_write_sources::capture_update_target(ctx, target, &mut sources);
        if !runtime_property { capture_compound_rhs(ctx, &mut value, &mut sources); }
        let value = super::nested_runtime_property_updates::with_read(&value, &target);
        if !runtime_property || !super::nested_runtime_property_updates::lower(ctx, &target, &value, span) {
            lower_captured_update(ctx, &target, &value, span);
        }
        super::nested_write_sources::retire(ctx, sources, span);
        return;
    }
    if ctx.classes.contains_key("SimpleXMLElement") && matches!(update, Some(ElementUpdate::IncDec { .. })) {
        let mut sources = Vec::new();
        let target = super::nested_write_sources::capture_target(ctx, target, &mut sources);
        let mut snapshots = Vec::new();
        let (read, write) = snapshot_nested_update_keys(ctx, &target, &mut snapshots, true);
        let ExprKind::ArrayAccess { array, index } = &read.kind else { unreachable!() };
        let parent = lower_nested_assign_parent_with_diagnosed_key(ctx, array, span, true);
        let parent = if ctx.builder.value_php_type(parent.value).codegen_repr() == PhpType::Mixed {
            let resolved = ctx.emit_owned_value(Op::RuntimeCall, vec![parent.value],
                Some(Immediate::RuntimeCall(RuntimeCallTarget::MixedCellResolveForWrite)),
                PhpType::Mixed, effects_lookup::runtime_effects(), Some(span));
            crate::ir_lower::ownership::release_if_owned(ctx, parent, Some(span));
            resolved
        } else { parent };
        let (parent, owner) = root_static_update_receiver(ctx, parent, span);
        let Some(ElementUpdate::IncDec { increment }) = update else { unreachable!() };
        let handled = super::native_dimension_incdec::lower(ctx, parent, index, increment, value_incdec_locals(value), span,
            |ctx, parent| lower_boxed_nested_update_from_parent(ctx, parent, &read, &write,
                ElementUpdate::IncDec { increment }, value, span));
        if !handled {
            lower_boxed_nested_update_from_parent(ctx, parent, &read, &write,
                ElementUpdate::IncDec { increment }, value, span);
        }
        if let Some(owner) = owner { crate::ir_lower::expr::retire_owned_call_operand(ctx, owner, span); }
        retire_update_keys(ctx, snapshots, span);
        super::nested_write_sources::retire(ctx, sources, span);
        return;
    }
    if let Some((_, write)) = bind_concrete_static_update_root(ctx, target, target) {
        lower_nested_array_assign_inner(ctx, &write, value, span, static_update);
    } else { lower_nested_array_assign_inner(ctx, target, value, span, static_update); }
}

/// Records a runtime property receiver classification already proved by the caller.
#[derive(Clone, Copy)]
pub(super) enum CapturedPropertyReceiver {
    /// The receiver still needs XML-versus-ordinary dispatch.
    Dispatch,
    /// The captured receiver passed the XML class guard.
    Native,
    /// The captured receiver failed the XML guard or has a concrete ordinary class.
    Ordinary,
}

/// Uses the established attached parent and native incdec kernels after inputs are captured.
pub(super) fn lower_captured_update(
    ctx: &mut LoweringContext<'_, '_>, target: &Expr, value: &Expr, span: Span,
) {
    lower_captured_update_for_receiver(ctx, target, value, span, CapturedPropertyReceiver::Dispatch);
}

/// Reuses a captured receiver class proof while retaining key snapshots and receiver leases.
pub(super) fn lower_captured_update_for_receiver(
    ctx: &mut LoweringContext<'_, '_>, target: &Expr, value: &Expr, span: Span,
    receiver: CapturedPropertyReceiver,
) {
    if super::native_reference_mutations::lower_target(ctx, target, span,
        |ctx| lower_captured_update_selected(ctx, target, value, span, receiver)) { return; }
    lower_captured_update_selected(ctx, target, value, span, receiver);
}

/// Updates one captured deep target through the native layout selected for its local root.
fn lower_captured_update_selected(
    ctx: &mut LoweringContext<'_, '_>, target: &Expr, value: &Expr, span: Span,
    receiver: CapturedPropertyReceiver,
) {
    let update = desugared_element_update(value, span, |read| read == target)
        .expect("captured update retains its canonical self-read");
    let mut snapshots = Vec::new();
    let (read, write) = snapshot_nested_update_keys(ctx, target, &mut snapshots, true);
    if ctx.classes.contains_key("SimpleXMLElement")
        && runtime_property_root(target).is_some()
        && matches!(update, ElementUpdate::IncDec { .. })
    {
        lower_runtime_property_native_incdec(ctx, &read, &write, update, value, span, receiver);
    } else if let Some((read, write)) = bind_concrete_static_update_root(ctx, &read, &write) {
        lower_boxed_static_nested_update(ctx, &read, &write, update, value, value.span);
    } else if nested_static_root_is_boxed(ctx, target)
        || nested_target_has_local_array_root(ctx, target)
        || attached_property_root(ctx, target)
        || runtime_property_root(target).is_some() {
        lower_boxed_static_nested_update(ctx, &read, &write, update, value, value.span);
    } else {
        let value = super::nested_runtime_property_updates::with_read(value, &read);
        lower_nested_array_assign_inner(ctx, &write, &value, span, true);
    }
    retire_update_keys(ctx, snapshots, span);
}

/// Gives a captured runtime-name property the native XML no-writeback incdec path first.
fn lower_runtime_property_native_incdec(
    ctx: &mut LoweringContext<'_, '_>,
    read: &Expr,
    write: &Expr,
    update: ElementUpdate<'_>,
    source_value: &Expr,
    span: Span,
    receiver: CapturedPropertyReceiver,
) {
    let (object, _) = runtime_property_root(read).expect("captured runtime property root");
    let object = lower_expr(ctx, object);
    let (object, owner) = root_static_update_receiver(ctx, object, span);
    match receiver {
        CapturedPropertyReceiver::Native | CapturedPropertyReceiver::Ordinary => {
            if matches!(receiver, CapturedPropertyReceiver::Native) {
                lower_selected_runtime_property_native_incdec(ctx, read, write, update, source_value, span);
            } else {
                lower_boxed_static_nested_update(ctx, read, write, update, source_value, span);
            }
            if let Some(owner) = owner { crate::ir_lower::expr::retire_owned_call_operand(ctx, owner, span); }
            return;
        }
        CapturedPropertyReceiver::Dispatch => {}
    }
    let class = ctx.intern_class_name("SimpleXMLElement");
    let native = ctx.emit_value(Op::InstanceOf, vec![object.value], Some(Immediate::Data(class)),
        PhpType::Bool, Op::InstanceOf.default_effects(), Some(span));
    let selected = ctx.builder.create_named_block("xml.indexed_update.native", Vec::new());
    let ordinary = ctx.builder.create_named_block("xml.indexed_update.ordinary", Vec::new());
    let done = ctx.builder.create_named_block("xml.indexed_update.done", Vec::new());
    let initial = ctx.initialized_slots_snapshot();
    ctx.builder.terminate(Terminator::CondBr { cond: native.value,
        then_target: selected, then_args: Vec::new(), else_target: ordinary, else_args: Vec::new() });
    ctx.builder.position_at_end(selected);
    lower_selected_runtime_property_native_incdec(ctx, read, write, update, source_value, span);
    if !ctx.builder.insertion_block_is_terminated() {
        ctx.builder.terminate(Terminator::Br { target: done, args: Vec::new() });
    }
    let native_slots = ctx.initialized_slots_snapshot();
    ctx.builder.position_at_end(ordinary);
    ctx.restore_initialized_slots(initial);
    lower_boxed_static_nested_update(ctx, read, write, update, source_value, span);
    if !ctx.builder.insertion_block_is_terminated() {
        ctx.builder.terminate(Terminator::Br { target: done, args: Vec::new() });
    }
    let ordinary_slots = ctx.initialized_slots_snapshot();
    ctx.builder.position_at_end(done);
    ctx.restore_initialized_slots(native_slots.intersection(&ordinary_slots).copied().collect());
    if let Some(owner) = owner {
        crate::ir_lower::expr::retire_owned_call_operand(ctx, owner, span);
    }
}

/// Selects a native property's child without applying ordinary array-slot writeback.
fn lower_selected_runtime_property_native_incdec(
    ctx: &mut LoweringContext<'_, '_>,
    read: &Expr,
    write: &Expr,
    update: ElementUpdate<'_>,
    source_value: &Expr,
    span: Span,
) {
    let ExprKind::ArrayAccess { array, index } = &read.kind else {
        unreachable!("a runtime property dimension update retains its leaf index")
    };
    let stable_native_root = matches!(&array.kind,
        ExprKind::DynamicPropertyAccess { object, .. } if matches!(&object.kind,
            ExprKind::Variable(_) | ExprKind::This | ExprKind::StaticPropertyAccess { .. }));
    let parent = if stable_native_root {
        let ExprKind::DynamicPropertyAccess { object, property } = &array.kind else { unreachable!() };
        // Reuse the class guard only while rereading the same captured receiver.
        let object = lower_expr(ctx, object);
        let name = lower_expr(ctx, property);
        crate::ir_lower::expr::lower_dynamic_property_fetch_from_operands(
            ctx, object, name, PhpType::Mixed, crate::ir::PropertyFetchMode::Read, true, array,
        )
    } else { lower_nested_assign_parent_with_diagnosed_key(ctx, array, span, true) };
    let parent = if ctx.builder.value_php_type(parent.value).codegen_repr() == PhpType::Mixed {
        let resolved = ctx.emit_owned_value(
            Op::RuntimeCall,
            vec![parent.value],
            Some(Immediate::RuntimeCall(RuntimeCallTarget::MixedCellResolveForWrite)),
            PhpType::Mixed,
            effects_lookup::runtime_effects(),
            Some(span),
        );
        crate::ir_lower::ownership::release_if_owned(ctx, parent, Some(span));
        resolved
    } else {
        parent
    };
    let (parent, owner) = root_static_update_receiver(ctx, parent, span);
    let ElementUpdate::IncDec { increment } = update else {
        unreachable!("runtime property native routing is limited to incdec")
    };
    if !super::native_dimension_incdec::lower(ctx, parent, index, increment, value_incdec_locals(source_value), span, |ctx, parent| {
        lower_boxed_nested_update_from_parent(
            ctx,
            parent,
            read,
            write,
            update,
            source_value,
            span,
        );
    }) {
        lower_boxed_nested_update_from_parent(
            ctx,
            parent,
            read,
            write,
            update,
            source_value,
            span,
        );
    }
    if let Some(owner) = owner {
        crate::ir_lower::expr::retire_owned_call_operand(ctx, owner, span);
    }
}

/// Returns the runtime-name root without inspecting unrelated dimensions or captured operands.
pub(super) fn runtime_property_root(target: &Expr) -> Option<(&Expr, &Expr)> {
    let mut root = target;
    while let ExprKind::ArrayAccess { array, .. } = &root.kind { root = array; }
    let ExprKind::DynamicPropertyAccess { object, property } = &root.kind else { return None; };
    Some((object, property))
}

/// Releases key snapshots without widening their already allocated PHP storage.
fn retire_update_keys(ctx: &mut LoweringContext<'_, '_>, snapshots: Vec<String>, span: Span) {
    for name in snapshots {
        // Null assignment would widen earlier String reloads into untracked backend casts.
        let slot = ctx.local_slots[&name];
        ctx.release_stored_local_value(&name, slot, Some(span));
        ctx.emit_void(Op::ZeroLocalSlot, Vec::new(), Some(Immediate::LocalSlot(slot)),
            Op::ZeroLocalSlot.default_effects(), Some(span));
    }
}

/// Gives a concrete mixed-element root the existing relocating local writeback protocol.
pub(super) fn bind_concrete_static_update_root(
    ctx: &mut LoweringContext<'_, '_>, read: &Expr, write: &Expr,
) -> Option<(Expr, Expr)> {
    let mut root = read;
    while let ExprKind::ArrayAccess { array, .. } = &root.kind { root = array; }
    let name = bind_mixed_static_array_write_root(ctx, root)?;
    Some((replace_static_update_root(read, &name), replace_static_update_root(write, &name)))
}

/// Includes both indexed and associative concrete storage with boxed element cells.
fn static_root_has_mixed_elements(ty: &PhpType) -> bool {
    match ty.codegen_repr() {
        PhpType::Array(element) => element.codegen_repr() == PhpType::Mixed,
        PhpType::AssocArray { value, .. } => value.codegen_repr() == PhpType::Mixed,
        _ => false,
    }
}

/// Replaces only the static root while preserving captured dimensions and source spans.
fn replace_static_update_root(target: &Expr, name: &str) -> Expr {
    let kind = match &target.kind {
        ExprKind::ArrayAccess { array, index } => ExprKind::ArrayAccess {
            array: Box::new(replace_static_update_root(array, name)), index: index.clone(),
        },
        ExprKind::StaticPropertyAccess { .. } => ExprKind::Variable(name.to_string()),
        _ => unreachable!("a classified static update has a static root"),
    };
    Expr::new(kind, target.span)
}

/// Rebuilds the read with key captures at each dimension, not before the entire chain.
fn snapshot_nested_update_keys(
    ctx: &mut LoweringContext<'_, '_>,
    target: &Expr,
    snapshots: &mut Vec<String>,
    capture_bare_variables: bool,
) -> (Expr, Expr) {
    let ExprKind::ArrayAccess { array, index } = &target.kind else {
        return (target.clone(), target.clone());
    };
    let (read_array, write_array) =
        snapshot_nested_update_keys(ctx, array, snapshots, capture_bare_variables);
    if matches!(index.kind, ExprKind::IntLiteral(_) | ExprKind::StringLiteral(_))
        || (!capture_bare_variables && matches!(index.kind, ExprKind::Variable(_)))
    {
        return (
            Expr::new(ExprKind::ArrayAccess { array: Box::new(read_array), index: index.clone() }, target.span),
            Expr::new(ExprKind::ArrayAccess { array: Box::new(write_array), index: index.clone() }, target.span),
        );
    }
    let key_type = match &index.kind {
        ExprKind::Variable(name) if ctx.is_ref_bound_local(name) => PhpType::Mixed,
        ExprKind::Variable(name) => ctx.local_type(name),
        _ => crate::types::checker::infer_expr_type_syntactic(index),
    };
    let name = ctx.declare_synthetic_php_local(key_type);
    snapshots.push(name.clone());
    let key = Expr::new(ExprKind::Variable(name), index.span);
    let captured = Expr::new(ExprKind::Assignment {
        target: Box::new(key.clone()), value: index.clone(), result_target: None,
        prelude: Vec::new(), conditional_value_temp: None,
    }, index.span);
    (
        Expr::new(ExprKind::ArrayAccess { array: Box::new(read_array), index: Box::new(captured) }, target.span),
        Expr::new(ExprKind::ArrayAccess { array: Box::new(write_array), index: Box::new(key) }, target.span),
    )
}

/// Limits one-level static append fusion to boxed or mixed-element storage.
pub(super) fn static_root_supports_attached_fetch(ctx: &LoweringContext<'_, '_>, root: &Expr) -> bool {
    let ExprKind::StaticPropertyAccess { receiver, property } = &root.kind else { return false; };
    static_property_type(ctx, receiver, property).is_some_and(|ty|
        ty.codegen_repr() == PhpType::Mixed || static_root_has_mixed_elements(&ty))
}

/// Recognizes static PHP array cells whose nested parents support write-context lookup.
fn nested_static_root_is_boxed(ctx: &LoweringContext<'_, '_>, target: &Expr) -> bool {
    match &target.kind {
        ExprKind::ArrayAccess { array, .. } => nested_static_root_is_boxed(ctx, array),
        ExprKind::StaticPropertyAccess { receiver, property } => {
            static_property_type(ctx, receiver, property)
                .is_some_and(|ty| ty.codegen_repr() == PhpType::Mixed)
        }
        _ => false,
    }
}

/// Recognizes local array roots whose indexed parents need attached update traversal.
fn nested_target_has_local_array_root(ctx: &LoweringContext<'_, '_>, target: &Expr) -> bool {
    match &target.kind {
        ExprKind::ArrayAccess { array, .. } => nested_target_has_local_array_root(ctx, array),
        ExprKind::Variable(name) => matches!(ctx.local_mutation_type(name).codegen_repr(),
            PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Mixed),
        _ => false,
    }
}

/// Reads and updates a local or static leaf through the same retained write-context parent cell.
fn lower_boxed_static_nested_update(
    ctx: &mut LoweringContext<'_, '_>,
    read: &Expr,
    write: &Expr,
    update: ElementUpdate<'_>,
    source_value: &Expr,
    span: Span,
) {
    let ExprKind::ArrayAccess { array: read_array, index: read_key } = &read.kind else { unreachable!() };
    let ExprKind::ArrayAccess { array: write_array, .. } = &write.kind else { unreachable!() };
    let parent = lower_static_update_parent(ctx, read_array, write_array, span);
    let (pinned, owner) = root_static_update_receiver(ctx, parent, span);
    if let ElementUpdate::IncDec { increment } = &update {
        if super::native_dimension_incdec::lower(ctx, pinned, read_key, *increment, value_incdec_locals(source_value), span,
            |ctx, parent| lower_boxed_nested_update_from_parent(ctx, parent, read, write, update, source_value, span))
        {
            if let Some(owner) = owner { crate::ir_lower::expr::retire_owned_call_operand(ctx, owner, span); }
            return;
        }
    }
    lower_boxed_nested_update_from_parent(ctx, pinned, read, write, update, source_value, span);
    if let Some(owner) = owner { crate::ir_lower::expr::retire_owned_call_operand(ctx, owner, span); }
}

/// Computes and stores an ordinary nested update through its already retained parent.
fn lower_boxed_nested_update_from_parent(
    ctx: &mut LoweringContext<'_, '_>, pinned: LoweredValue, read: &Expr, write: &Expr,
    update: ElementUpdate<'_>, source_value: &Expr, span: Span,
) {
    let ExprKind::ArrayAccess { index: read_key, .. } = &read.kind else { unreachable!() };
    let ExprKind::ArrayAccess { index: write_key, .. } = &write.kind else { unreachable!() };
    let incdec = matches!(update, ElementUpdate::IncDec { .. });
    let string_error = if incdec { "Cannot increment/decrement string offsets" }
        else { "Cannot use assign-op operators with string offsets" };
    let attached = lower_static_update_key_and_guard(ctx, pinned, read_key, string_error, span);
    let current = super::static_false_parent::read_update_leaf(
        ctx, pinned, write_key, read, attached, span,
    );
    let current_ty = ctx.builder.value_php_type(current.value);
    if let ExprKind::Assignment { prelude, .. } = &source_value.kind {
        if let Some(Stmt { kind: StmtKind::Assign { name, .. }, .. }) = prelude.first() {
            // The specialized update bypasses the AST prelude. Keep its postfix result
            // independent of both the mutable leaf cell and the incdec working local.
            let borrowed = ctx.emit_value(Op::Borrow, vec![current.value], None, current_ty.clone(),
                Op::Borrow.default_effects(), Some(span));
            ctx.builder.set_value_ownership(borrowed.value, crate::ir::Ownership::Borrowed);
            let captured = crate::ir_lower::ownership::copy_assignment_value(ctx, borrowed, Some(span));
            ctx.store_call_argument_local(name, captured, current_ty.clone(), Some(span));
        }
    }
    let temp = ctx.declare_synthetic_php_local(current_ty.clone());
    let stored = crate::ir_lower::ownership::acquire_if_refcounted(ctx, current, Some(span));
    ctx.store_local(&temp, stored, current_ty, Some(span));
    if stored.value != current.value && ctx.value_is_owning_temporary(current) {
        crate::ir_lower::ownership::release_if_owned(ctx, current, Some(span));
    }
    let value = match update {
        ElementUpdate::IncDec { increment } => Expr::new(if increment {
            ExprKind::PreIncrement(temp.clone())
        } else { ExprKind::PreDecrement(temp.clone()) }, span),
        ElementUpdate::Compound => {
            let operation = match &source_value.kind {
                ExprKind::Assignment { value, prelude, .. } if prelude.is_empty() => value.as_ref(),
                _ => source_value,
            };
            let ExprKind::BinaryOp { op, right, .. } = &operation.kind else { unreachable!() };
            Expr::new(ExprKind::BinaryOp {
                left: Box::new(Expr::new(ExprKind::Variable(temp.clone()), span)),
                op: op.clone(), right: right.clone(),
            }, span)
        }
        ElementUpdate::NullCoalesce { .. } => unreachable!(),
    };
    let value = lower_expr(ctx, &value);
    let key = lower_expr(ctx, write_key);
    let key = crate::ir_lower::ownership::persist_string_byte_view(
        ctx,
        key,
        Some(write_key.span),
    );
    let key_pins = crate::ir_lower::expr::pin_in_flight_owners(ctx, &[key.value], write_key.span);
    // A warning handler may replace the stored parent. The pending update still
    // targets the old pinned cell, not a fresh traversal of the static property.
    ctx.emit_void(Op::RuntimeCall, vec![pinned.value, key.value, value.value],
        Some(Immediate::Bool(true)), effects_lookup::runtime_effects(), Some(span));
    crate::ir_lower::expr::unpin_in_flight_owners(ctx, key_pins, write_key.span);
    release_persisted_string_operand(ctx, key, span);
    if let ExprKind::Assignment { target, .. } = &source_value.kind {
        if let ExprKind::Variable(name) = &target.kind {
            // Expression prefix forms yield this captured new value, not another traversal.
            let captured = crate::ir_lower::ownership::acquire_if_refcounted(ctx, value, Some(span));
            let ty = ctx.builder.value_php_type(captured.value);
            ctx.store_call_argument_local(name, captured, ty, Some(span));
        }
    }
    if ctx.value_is_owning_temporary(value) {
        crate::ir_lower::ownership::release_if_owned(ctx, value, Some(span));
    }
    let null = LoweredValue { value: ctx.builder.emit_const_null(), ir_type: IrType::I64 };
    ctx.unset_local(&temp, null, Some(span));
}

/// Reads an object offset once while retaining array diagnostics and autovivification.
fn lower_static_update_parent(
    ctx: &mut LoweringContext<'_, '_>,
    read: &Expr,
    write: &Expr,
    span: Span,
) -> LoweredValue {
    let ExprKind::ArrayAccess { array: read_array, index: read_key } = &read.kind else {
        if let ExprKind::Variable(name) = &read.kind {
            if ctx.live_native_mutation_locals.contains_key(name)
                && matches!(ctx.local_mutation_type(name).codegen_repr(),
                    PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Mixed)
            {
                return load_array_local_for_write(ctx, name, span);
            }
        }
        if let ExprKind::PropertyAccess { object, property } = &read.kind {
            return crate::ir_lower::expr::lower_nested_assignment_property_source(
                ctx, object, property, read, PropertyDimensionFetchMode::ReadWrite,
            );
        }
        return lower_expr(ctx, read);
    };
    let ExprKind::ArrayAccess { array: write_array, index: write_key } = &write.kind else { unreachable!() };
    let receiver = lower_static_update_parent(ctx, read_array, write_array, span);
    let (pinned, owner) = root_static_update_receiver(ctx, receiver, span);
    lower_static_update_key_and_guard(ctx, pinned, read_key,
        "Cannot use string offset as an array", span);
    let probe = lower_array_access_from_lowered_receiver(ctx, pinned, write_key, read);
    let receiver_type = ctx.builder.value_php_type(pinned.value).codegen_repr();
    let known_object = matches!(receiver_type, PhpType::Object(_));
    let known_array = matches!(receiver_type, PhpType::Array(_) | PhpType::AssocArray { .. });
    let selected = ctx.declare_owned_hidden_temp(PhpType::Mixed);
    let slot = ctx.local_slots[&selected];
    ctx.clear_owned_hidden_temp(&selected, Some(span));
    let initialized = ctx.initialized_slots_snapshot();
    let object_block = (!known_array).then(|| ctx.builder.create_named_block("static.update.object.parent", Vec::new()));
    let array_block = (!known_object).then(|| ctx.builder.create_named_block("static.update.array.parent", Vec::new()));
    let merge = ctx.builder.create_named_block("static.update.parent.merge", Vec::new());
    match (object_block, array_block) {
        (Some(object), None) | (None, Some(object)) => branch_to(ctx, object),
        (Some(object_block), Some(array_block)) => {
            let object = ctx.emit_value(Op::TypePredicate, vec![pinned.value],
                Some(Immediate::TypePredicate(crate::ir::PhpTypePredicate::Object)), PhpType::Bool,
                Op::TypePredicate.default_effects(), Some(span));
            ctx.builder.terminate(Terminator::CondBr {
                cond: object.value, then_target: object_block, then_args: Vec::new(),
                else_target: array_block, else_args: Vec::new(),
            });
        }
        (None, None) => unreachable!("a property update has at least one storage arm"),
    }
    let mut branch_slots: Option<HashSet<LocalSlotId>> = None;
    if let Some(object_block) = object_block {
        ctx.builder.position_at_end(object_block);
        let parent = retain_static_update_parent(ctx, probe, span);
        let ty = ctx.builder.value_php_type(parent.value);
        ctx.store_call_argument_local(&selected, parent, ty, Some(span));
        branch_to(ctx, merge);
        branch_slots = Some(ctx.initialized_slots_snapshot());
    }
    if let Some(array_block) = array_block {
        ctx.builder.position_at_end(array_block);
        ctx.restore_initialized_slots(initialized.clone());
        if ctx.value_is_owning_temporary(probe) {
            crate::ir_lower::ownership::release_if_owned(ctx, probe, Some(span));
        }
        let parent = lower_static_update_array_parent(ctx, pinned, read_array, write_key, read, span);
        let parent = retain_static_update_parent(ctx, parent, span);
        let ty = ctx.builder.value_php_type(parent.value);
        ctx.store_call_argument_local(&selected, parent, ty, Some(span));
        branch_to(ctx, merge);
        let array_slots = ctx.initialized_slots_snapshot();
        branch_slots = Some(match branch_slots {
            Some(object_slots) => object_slots.intersection(&array_slots).copied().collect(),
            None => array_slots,
        });
    }
    ctx.builder.position_at_end(merge);
    ctx.restore_initialized_slots(branch_slots.unwrap_or(initialized));
    // Replace the original parent's topmost record before publishing the child:
    // operand scopes are LIFO, even though the EIR pop names its protected slot.
    if let Some(owner) = owner {
        ctx.emit_void(Op::PopCallOperandOwner, Vec::new(), Some(Immediate::LocalSlot(owner)),
            Op::PopCallOperandOwner.default_effects(), Some(span));
    }
    ctx.emit_void(Op::PushCallOperandOwner, Vec::new(), Some(Immediate::LocalSlot(slot)),
        Op::PushCallOperandOwner.default_effects(), Some(span));
    if let Some(owner) = owner {
        // The child is now unwind-visible if releasing the original parent throws.
        ctx.emit_void(Op::ReleaseLocalSlot, Vec::new(), Some(Immediate::LocalSlot(owner)),
            Op::ReleaseLocalSlot.default_effects(), Some(span));
    }
    let result = ctx.load_local(&selected, Some(span));
    ctx.clear_owned_hidden_temp(&selected, Some(span));
    ctx.emit_void(Op::PopCallOperandOwner, Vec::new(), Some(Immediate::LocalSlot(slot)),
        Op::PopCallOperandOwner.default_effects(), Some(span));
    result
}

/// Keeps a selected child alive without cloning or detaching its writable identity.
fn retain_static_update_parent(
    ctx: &mut LoweringContext<'_, '_>, parent: LoweredValue, span: Span,
) -> LoweredValue {
    if ctx.value_is_owning_temporary(parent) { parent }
    else { crate::ir_lower::ownership::acquire_lifetime_pin_if_refcounted(ctx, parent, Some(span)) }
}

/// Creates an array's writable child after its first read has diagnosed the dimension.
fn lower_static_update_array_parent(
    ctx: &mut LoweringContext<'_, '_>, pinned: LoweredValue, read_array: &Expr,
    write_key: &Expr, read: &Expr, span: Span,
) -> LoweredValue {
    if let ExprKind::Variable(name) = &read_array.kind {
        if let Some(parent) = lower_local_parent_fetch_for_write_inner(ctx, name, write_key, read, true) {
            return parent;
        }
    }
    let key = lower_expr(ctx, write_key);
    let key = crate::ir_lower::ownership::persist_string_byte_view(
        ctx,
        key,
        Some(write_key.span),
    );
    let key_pins = crate::ir_lower::expr::pin_in_flight_owners(ctx, &[key.value], write_key.span);
    let parent = ctx.emit_value(Op::RuntimeCall, vec![pinned.value, key.value],
        Some(Immediate::RuntimeCall(RuntimeCallTarget::ArrayFetchForWriteAlreadyDiagnosed)),
        PhpType::Mixed, effects_lookup::runtime_effects(), Some(span));
    crate::ir_lower::expr::unpin_in_flight_owners(ctx, key_pins, write_key.span);
    release_persisted_string_operand(ctx, key, span);
    parent
}

/// Runs captured dimensions and selects the leaf or intermediate string-parent Error.
fn lower_static_update_key_and_guard(
    ctx: &mut LoweringContext<'_, '_>, parent: LoweredValue, read_key: &Expr, string_error: &str, span: Span,
) -> LoweredValue {
    if !matches!(read_key.kind, ExprKind::IntLiteral(_) | ExprKind::StringLiteral(_)) {
        let key = lower_expr(ctx, read_key);
        if ctx.value_is_owning_temporary(key) {
            crate::ir_lower::ownership::release_if_owned(ctx, key, Some(span));
        }
    }
    super::static_false_parent::normalize_null_for_update(ctx, parent, span);
    let attached = super::static_false_parent::normalize_for_update(ctx, parent, span);
    let array = ctx.emit_value(Op::TypePredicate, vec![parent.value],
        Some(Immediate::TypePredicate(crate::ir::PhpTypePredicate::Array)), PhpType::Bool,
        Op::TypePredicate.default_effects(), Some(span));
    let object = ctx.emit_value(Op::TypePredicate, vec![parent.value],
        Some(Immediate::TypePredicate(crate::ir::PhpTypePredicate::Object)), PhpType::Bool,
        Op::TypePredicate.default_effects(), Some(span));
    let valid = ctx.emit_value(Op::IBitOr, vec![array.value, object.value], None, PhpType::Bool,
        Op::IBitOr.default_effects(), Some(span));
    let present = ctx.builder.create_named_block("static.update.array", Vec::new());
    let invalid = ctx.builder.create_named_block("static.update.invalid", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: valid.value, then_target: present, then_args: Vec::new(),
        else_target: invalid, else_args: Vec::new(),
    });
    ctx.builder.position_at_end(invalid);
    let string = ctx.emit_value(Op::TypePredicate, vec![parent.value],
        Some(Immediate::TypePredicate(crate::ir::PhpTypePredicate::String)), PhpType::Bool,
        Op::TypePredicate.default_effects(), Some(span));
    let string_block = ctx.builder.create_named_block("static.update.string", Vec::new());
    let scalar = ctx.builder.create_named_block("static.update.scalar", Vec::new());
    ctx.builder.terminate(Terminator::CondBr {
        cond: string.value, then_target: string_block, then_args: Vec::new(),
        else_target: scalar, else_args: Vec::new(),
    });
    ctx.builder.position_at_end(string_block);
    lower_throw_access_error(ctx, string_error, span);
    ctx.builder.position_at_end(scalar);
    lower_throw_access_error(ctx, "Cannot use a scalar value as an array", span);
    ctx.builder.position_at_end(present);
    attached
}

/// Transfers a pending receiver into an unwind-visible owner and returns its borrowed view.
pub(super) fn root_static_update_receiver(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: LoweredValue,
    span: Span,
) -> (LoweredValue, Option<crate::ir::LocalSlotId>) {
    let ty = ctx.builder.value_php_type(receiver.value);
    if !crate::ir::Ownership::php_type_needs_lifetime_tracking(&ty) {
        return (receiver, None);
    }
    let receiver = if ctx.value_is_owning_temporary(receiver) {
        receiver
    } else {
        crate::ir_lower::ownership::acquire_lifetime_pin_if_refcounted(ctx, receiver, Some(span))
    };
    let (rooted, owner) = crate::ir_lower::expr::root_owned_call_operand(ctx, receiver, span);
    let ty = ctx.builder.value_php_type(rooted.value);
    let borrowed = ctx.emit_value(Op::Borrow, vec![rooted.value], None, ty,
        Op::Borrow.default_effects(), Some(span));
    ctx.builder.set_value_ownership(borrowed.value, crate::ir::Ownership::Borrowed);
    (borrowed, owner)
}

/// Restricts the update protocol to class-static array chains, leaving ordinary store timing intact.
pub(super) fn nested_target_has_static_array_root(ctx: &LoweringContext<'_, '_>, target: &Expr) -> bool {
    match &target.kind {
        ExprKind::ArrayAccess { array, .. } => nested_target_has_static_array_root(ctx, array),
        ExprKind::StaticPropertyAccess { receiver, property } => {
            static_property_type(ctx, receiver, property)
                .is_some_and(|ty| ty == PhpType::Mixed
                    || ty.is_php_array() || is_indexed_array_type(&ty)
                    || static_root_has_mixed_elements(&ty))
        }
        _ => false,
    }
}

/// Writes a captured update after its read, or applies ordinary nested assignment ordering.
fn lower_nested_array_assign_inner(
    ctx: &mut LoweringContext<'_, '_>,
    target: &Expr,
    value: &Expr,
    span: Span,
    key_already_diagnosed: bool,
) {
    if super::native_reference_mutations::lower_target(ctx, target, span,
        |ctx| lower_nested_array_assign_selected(ctx, target, value, span, key_already_diagnosed))
    { return; }
    lower_nested_array_assign_selected(ctx, target, value, span, key_already_diagnosed);
}

/// Keeps nested update traversal on the raw or canonical root selected for this operation.
fn lower_nested_array_assign_selected(
    ctx: &mut LoweringContext<'_, '_>, target: &Expr, value: &Expr,
    span: Span, key_already_diagnosed: bool,
) {
    // Lowering the FULL target as an expression routes the write through the
    // read helper (`__rt_mixed_array_get`), which returns a detached fresh box
    // whenever the slot storage is not already a boxed Mixed cell; the
    // two-operand cell replacement then mutated a temporary and the write was
    // silently lost (#529). Splitting off the innermost key writes through the
    // parent cell instead (`__rt_mixed_array_set` for Mixed parents,
    // `offsetSet` for ArrayAccess objects), which mutates the aliased
    // container for every slot representation. The parent chain itself is
    // lowered with fetch-for-write semantics so missing or null intermediate
    // elements autovivify as arrays instead of dropping the write (#555).
    if let ExprKind::ArrayAccess { array, index } = &target.kind {
        // PHP reads a plain-variable index at STORE time, and a nested target reads EVERY one of
        // them there: `$a[$i][$i] = ($i = 1)` writes through the index the right-hand side left
        // behind, not the one it started with. Deferring the whole target is sound only when it
        // carries no index EXPRESSION — otherwise a call would move across the right-hand side —
        // so the shape is checked and anything else keeps the original order. Constant
        // propagation applies the same rule ahead of this pass; fixing either alone changes
        // nothing, because the fold has already replaced the variable by the time lowering runs.
        let deferred = nested_target_is_all_bare_variables(target)
            || nested_target_has_static_root(target);
        let mut roots = Vec::new();
        let mut root_operand = |ctx: &mut LoweringContext<'_, '_>, operand: LoweredValue| {
            let (operand, owner) = crate::ir_lower::expr::root_owned_call_operand(ctx, operand, span);
            if let Some(owner) = owner { roots.push(owner); }
            operand
        };
        let value_first = (deferred || key_already_diagnosed).then(|| {
            // A parser-owned `ArrayReference` marker carries a promoted local reference cell into
            // the leaf slot; the marker-aware lowering preserves alias identity.
            let value = lower_array_reference_or_value(ctx, value);
            root_operand(ctx, value)
        });
        let parent = if key_already_diagnosed {
            lower_nested_assign_parent_with_diagnosed_key(ctx, array, span, true)
        } else {
            lower_nested_assign_parent(ctx, array, span)
        };
        let parent = if ctx.builder.value_php_type(parent.value).codegen_repr() == PhpType::Mixed {
            let resolved = ctx.emit_owned_value(
                Op::RuntimeCall, vec![parent.value],
                Some(Immediate::RuntimeCall(RuntimeCallTarget::MixedCellResolveForWrite)),
                PhpType::Mixed, effects_lookup::runtime_effects(), Some(span),
            );
            crate::ir_lower::ownership::release_if_owned(ctx, parent, Some(span));
            resolved
        } else { parent };
        let parent = root_operand(ctx, parent);
        let key = lower_expr(ctx, index);
        let key = crate::ir_lower::ownership::persist_string_byte_view(
            ctx,
            key,
            Some(index.span),
        );
        let key = root_operand(ctx, key);
        let value = match value_first {
            Some(value) => value,
            None => {
                let value = lower_array_reference_or_value(ctx, value);
                root_operand(ctx, value)
            }
        };
        if !super::nested_write_guards::guard_nested_write_parent(ctx, parent, Some(index), span) {
            return;
        }
        super::nested_scalar_writes::lower_nested_set(
            ctx,
            parent,
            key,
            value,
            span,
            key_already_diagnosed,
        );
        // The boxed writer borrows all three operands and retains or copies the stored value.
        // Roots also retire computed Mixed values and keep earlier operands safe if a later
        // operand or the write throws into a same-frame catch.
        for root in roots.into_iter().rev() {
            crate::ir_lower::expr::retire_owned_call_operand(ctx, root, span);
        }
        return;
    }
    let target = lower_expr(ctx, target);
    let value = lower_expr(ctx, value);
    ctx.emit_void(
        Op::RuntimeCall,
        vec![target.value, value.value],
        None,
        effects_lookup::runtime_effects(),
        Some(span),
    );
}

/// Recognizes static roots independently of their already captured dimension expressions.
fn nested_target_has_static_root(target: &Expr) -> bool {
    match &target.kind {
        ExprKind::StaticPropertyAccess { .. } => true,
        ExprKind::ArrayAccess { array, .. } => nested_target_has_static_root(array),
        _ => false,
    }
}

/// Lowers the parent chain of a nested array assignment with write-context
/// (fetch-for-write) semantics (issue #555): missing indexed elements, null
/// gap slots, boxed `Mixed(null)` elements, and missing hash keys autovivify
/// as empty arrays installed into the parent storage, and the STORED cell is
/// returned so the leaf write lands in the parent container. PHP emits no
/// undefined-key warning for these legal writes, and neither does this path.
/// Shapes without a for-write lowering fall back to the plain read used
/// before (ArrayAccess objects, non-container receivers).
pub(crate) fn lower_nested_assign_parent(
    ctx: &mut LoweringContext<'_, '_>,
    expr: &Expr,
    span: Span,
) -> LoweredValue {
    lower_nested_assign_parent_with_diagnosed_key_inner(ctx, expr, span, false, false)
}

/// Defers false conversion until a plain store or append has finished evaluating its RHS.
pub(super) fn lower_nested_assign_parent_for_store(
    ctx: &mut LoweringContext<'_, '_>, expr: &Expr, span: Span,
) -> LoweredValue {
    lower_nested_assign_parent_with_diagnosed_key_inner(ctx, expr, span, false, true)
}

/// Reuses key diagnoses when the same parent chain was already read by a captured update.
fn lower_nested_assign_parent_with_diagnosed_key(
    ctx: &mut LoweringContext<'_, '_>,
    expr: &Expr,
    span: Span,
    key_already_diagnosed: bool,
) -> LoweredValue {
    lower_nested_assign_parent_with_diagnosed_key_inner(ctx, expr, span, key_already_diagnosed, false)
}

/// Traverses an attached parent with the caller's key-diagnostic and conversion timing.
fn lower_nested_assign_parent_with_diagnosed_key_inner(
    ctx: &mut LoweringContext<'_, '_>, expr: &Expr, span: Span,
    key_already_diagnosed: bool, convert_false: bool,
) -> LoweredValue {
    let ExprKind::ArrayAccess { array, index } = &expr.kind else {
        if let ExprKind::Variable(name) = &expr.kind {
            if ctx.local_mutation_type(name).codegen_repr() == PhpType::Mixed {
                return load_array_local_for_write(ctx, name, span);
            }
            if ctx.live_native_mutation_locals.contains_key(name) {
                return ctx.load_local_for_mutation(name, Some(span));
            }
        }
        if let ExprKind::PropertyAccess { object, property } = &expr.kind {
            return crate::ir_lower::expr::lower_nested_assignment_property_source(
                ctx, object, property, expr, PropertyDimensionFetchMode::Write,
            );
        }
        return lower_expr(ctx, expr);
    };
    // Concrete container locals: ensure the element exists through the
    // runtime wrapper and store the possibly reallocated container back.
    if let ExprKind::Variable(name) = &array.kind {
        let name = name.clone();
        if let Some(parent) = lower_local_parent_fetch_for_write(
            ctx, &name, index, expr, key_already_diagnosed,
        ) {
            return parent;
        }
    }
    // Generic array properties may promote or relocate while fetching a child for write.
    // Publish that container back into the property before descending to the leaf.
    if let ExprKind::PropertyAccess { object, property } = &array.kind {
        if let Some(parent) =
            lower_property_parent_fetch_for_write(ctx, object, property, index, expr)
        {
            return parent;
        }
    }
    // Static array properties need the same fetch-for-write/store-back cycle as instance
    // properties. A plain expression read returns a detached Mixed child, so mutating that
    // child would never reach the symbol-backed static slot.
    if let ExprKind::StaticPropertyAccess { receiver, property } = &array.kind {
        if let Some(parent) =
            lower_static_property_parent_fetch_for_write(ctx, receiver, property, index, expr)
        {
            return parent;
        }
    }
    // Boxed Mixed receivers: chains recurse with for-write semantics; other
    // receiver shapes evaluate once as plain reads of the receiver cell.
    let receiver = lower_nested_assign_parent_with_diagnosed_key_inner(
        ctx, array, span, key_already_diagnosed, convert_false,
    );
    if let Some(parent) = super::native_dimension_incdec::select_parent(ctx, receiver, index, expr,
        |ctx, receiver| lower_nested_parent_from_receiver(ctx, receiver, array, index, expr,
            span, key_already_diagnosed, convert_false))
    { return parent; }
    lower_nested_parent_from_receiver(ctx, receiver, array, index, expr, span, key_already_diagnosed, convert_false)
}

/// Retains the existing ordinary autovivification and key behavior after native parent dispatch.
fn lower_nested_parent_from_receiver(
    ctx: &mut LoweringContext<'_, '_>, receiver: LoweredValue, array: &Expr, index: &Expr,
    expr: &Expr, span: Span, key_already_diagnosed: bool, convert_false: bool,
) -> LoweredValue {
    if convert_false && ctx.builder.value_php_type(receiver.value).codegen_repr() == PhpType::Str {
        crate::ir_lower::ownership::release_if_owned(ctx, receiver, Some(span));
        lower_throw_access_error(ctx, "Cannot use string offset as an array", span);
        return receiver;
    }
    if matches!(ctx.builder.value_php_type(receiver.value).codegen_repr(), PhpType::Object(class)
        if crate::types::builtin_classes::spl_storage_write_fetch_owner(&class, ctx.classes).is_some()) {
        let receiver = ctx.box_value_as_mixed(receiver, PhpType::Mixed, Some(span));
        return super::nested_plain_writes::fetch_parent(ctx, receiver, index, expr.span, key_already_diagnosed);
    }
    if let Some(parent) = super::nested_spl_writes::fetch_interface_parent(
        ctx, receiver, index, expr, key_already_diagnosed,
    ) { return parent; }
    if ctx.builder.value_php_type(receiver.value).codegen_repr() == PhpType::Mixed {
        if convert_false {
            return super::nested_plain_writes::fetch_parent(ctx, receiver, index, expr.span, key_already_diagnosed);
        }
        let key = lower_expr(ctx, index);
        let key = crate::ir_lower::ownership::persist_string_byte_view(
            ctx,
            key,
            Some(index.span),
        );
        let key_pins =
            crate::ir_lower::expr::pin_in_flight_owners(ctx, &[key.value], index.span);
        let pending_append = matches!(&array.kind,
            ExprKind::Variable(name) if ctx.append_update_cell_aliases.contains(name));
        let target = match (pending_append, key_already_diagnosed) {
            (false, false) => RuntimeCallTarget::ArrayFetchForWrite,
            (false, true) => RuntimeCallTarget::ArrayFetchForWriteAlreadyDiagnosed,
            (true, false) => RuntimeCallTarget::PendingAppendFetchForWrite,
            (true, true) => RuntimeCallTarget::PendingAppendFetchForWriteAlreadyDiagnosed,
        };
        let parent = ctx.emit_value(
            Op::RuntimeCall,
            vec![receiver.value, key.value],
            Some(Immediate::RuntimeCall(target)),
            PhpType::Mixed,
            effects_lookup::runtime_effects(),
            Some(expr.span),
        );
        crate::ir_lower::expr::unpin_in_flight_owners(ctx, key_pins, index.span);
        release_persisted_string_operand(ctx, key, span);
        if ctx.value_is_owning_temporary(receiver) {
            crate::ir_lower::ownership::release_if_owned(ctx, receiver, Some(span));
        }
        return parent;
    }
    // The receiver is already evaluated but not a boxed Mixed cell: finish as
    // the plain subscript read the pre-#555 lowering produced.
    lower_array_access_from_lowered_receiver(ctx, receiver, index, expr)
}

/// Ensures `$object->property[$index]` exists as the parent of a nested write.
///
/// Generic PHP `array` properties use Mixed element storage but may hold either indexed or hash
/// runtime storage. The fetch-for-write helper separates and autovivifies the requested child,
/// then `PropSet` publishes the possibly relocated container back into the property.
pub(super) fn lower_property_parent_fetch_for_write(
    ctx: &mut LoweringContext<'_, '_>,
    object: &Expr,
    property: &str,
    index: &Expr,
    parent_expr: &Expr,
) -> Option<LoweredValue> {
    let span = parent_expr.span;
    let object = lower_expr(ctx, object);
    // A NESTED write auto-initializes its property exactly as a single-level one does:
    // `$o->p['k']['j'] = 1` makes `$o->p` an array where PHP does, and this path used to read
    // it with a bare `PropGet` and raise `Typed property C::$p must not be accessed before
    // initialization`. The one-level writers already call this; only the nested parent chain
    // did not, so the two shapes disagreed about the same uninitialized property.
    let initialize_uninitialized = is_concrete_object_receiver(ctx, object.value);
    if let Some(declared_ty) = generic_object_array_property_type(ctx, object.value, property) {
        initialize_uninitialized_array_property_for_write(
            ctx,
            object.value,
            property,
            &declared_ty,
            initialize_uninitialized,
            span,
        );
    }
    let property_ty = object_property_type(ctx, object.value, property)?.codegen_repr();
    // Decide BEFORE emitting anything. A declared `array` property is a boxed union since the
    // origin/main merge, so this path declines it -- and it used to decline after the `PropGet`
    // and its acquire below were already emitted. The caller's fallback then did the write while
    // that extra reference stayed live: every `$o->p[$k][$j] = v` copied the whole property on
    // write and leaked the old copy. Symfony's `HtmlSanitizerConfig::allowSafeElements()`
    // exhausted a 256 MB heap that way on every page rendering a post.
    let handled = match &property_ty {
        PhpType::Array(_) => true,
        PhpType::AssocArray { value, .. } => value.codegen_repr() == PhpType::Mixed,
        _ => false,
    };
    if !handled {
        return None;
    }
    let data = ctx.intern_string(property);
    let property_value = ctx.emit_value(
        Op::PropGet,
        vec![object.value],
        Some(Immediate::Data(data)),
        property_ty.clone(),
        Op::PropGet.default_effects(),
        Some(span),
    );
    let property_value =
        crate::ir_lower::ownership::acquire_if_refcounted(ctx, property_value, Some(span));
    let key = lower_expr(ctx, index);
    let key_ty = lowered_index_expr_key_type(ctx, index, key.value).codegen_repr();
    let (ensured_ty, read_op) = match &property_ty {
        // A PHP property declared simply as `array` may keep the empty/default element marker
        // even though its EIR storage is the generic Mixed-slot representation. Nested writes are
        // valid for every such declared array; the runtime key decides whether it stays indexed or
        // promotes to a hash.
        PhpType::Array(_) => match key_ty {
            PhpType::Int => (property_ty.clone(), Op::ArrayGetForWrite),
            PhpType::Str => (
                promoted_assoc_array_type(property_ty.clone(), PhpType::Mixed),
                Op::HashGetForWrite,
            ),
            PhpType::Mixed | PhpType::Union(_) => {
                (property_ty.clone(), Op::ArrayGetMixedKeyForWrite)
            }
            _ => return None,
        },
        PhpType::AssocArray { value, .. } if value.codegen_repr() == PhpType::Mixed => {
            (property_ty.clone(), Op::HashGetForWrite)
        }
        _ => return None,
    };
    let ensured = ctx.emit_value(
        Op::RuntimeCall,
        vec![property_value.value, key.value],
        Some(Immediate::RuntimeCall(RuntimeCallTarget::ArrayFetchForWrite)),
        ensured_ty.clone(),
        effects_lookup::runtime_effects(),
        Some(span),
    );
    ctx.emit_void(
        Op::PropSet,
        vec![object.value, ensured.value],
        Some(Immediate::Data(data)),
        Op::PropSet.default_effects(),
        Some(span),
    );
    let parent = ctx.emit_value(
        read_op,
        vec![ensured.value, key.value],
        None,
        PhpType::Mixed,
        read_op.default_effects(),
        Some(span),
    );
    release_rewritten_property_value_after_retaining_store(ctx, &ensured_ty, ensured, span);
    if ctx.value_is_owning_temporary(key) {
        crate::ir_lower::ownership::release_if_owned(ctx, key, Some(span));
    } else {
        release_persisted_string_operand(ctx, key, span);
    }
    Some(parent)
}

/// Ensures `Class::$property[$index]` exists as the parent of a nested write.
///
/// The loaded static container is explicitly acquired before the consuming ensure helper. The
/// returned unique container is then read for write and moved back into the static slot, allowing
/// both autovivification and any hash relocation to remain observable through the property.
fn lower_static_property_parent_fetch_for_write(
    ctx: &mut LoweringContext<'_, '_>,
    receiver: &StaticReceiver,
    property: &str,
    index: &Expr,
    parent_expr: &Expr,
) -> Option<LoweredValue> {
    let span = parent_expr.span;
    let property_ty = static_property_type(ctx, receiver, property)?.codegen_repr();
    let key_ty = index_expr_key_type(ctx, index).codegen_repr();
    let (ensured_ty, read_op) = match &property_ty {
        PhpType::Array(_) => match key_ty {
            PhpType::Int => (property_ty.clone(), Op::ArrayGetForWrite),
            PhpType::Str => (
                promoted_assoc_array_type(property_ty.clone(), PhpType::Mixed),
                Op::HashGetForWrite,
            ),
            PhpType::Mixed | PhpType::Union(_) => {
                (property_ty.clone(), Op::ArrayGetMixedKeyForWrite)
            }
            _ => return None,
        },
        PhpType::AssocArray { value, .. } if value.codegen_repr() == PhpType::Mixed => {
            (property_ty.clone(), Op::HashGetForWrite)
        }
        _ => return None,
    };
    let key = lower_expr(ctx, index);
    let property_value = load_static_property_as(ctx, receiver, property, property_ty, span);
    let property_value =
        crate::ir_lower::ownership::acquire_if_refcounted(ctx, property_value, Some(span));
    let ensured = ctx.emit_value(
        Op::RuntimeCall,
        vec![property_value.value, key.value],
        Some(Immediate::RuntimeCall(RuntimeCallTarget::ArrayFetchForWrite)),
        ensured_ty,
        effects_lookup::runtime_effects(),
        Some(span),
    );
    let parent = ctx.emit_value(
        read_op,
        vec![ensured.value, key.value],
        None,
        PhpType::Mixed,
        read_op.default_effects(),
        Some(span),
    );
    store_static_property(ctx, receiver, property, ensured.value, span);
    crate::ir_lower::ownership::release_if_owned(ctx, ensured, Some(span));
    if ctx.value_is_owning_temporary(key) {
        crate::ir_lower::ownership::release_if_owned(ctx, key, Some(span));
    } else {
        release_persisted_string_operand(ctx, key, span);
    }
    Some(parent)
}

/// Normalizes an indexed local whose ELEMENTS are concretely-typed containers to boxed `Mixed`
/// slots, so a nested write can use the parent cell the leaf writer needs.
///
/// `lower_nested_array_assign` finishes EVERY nested target through the shared boxed-Mixed
/// writer (`lower_mixed_array_runtime_set`), which accepts only a `Mixed`/union parent — that is
/// what lets one writer mutate an aliased container whatever its slot representation is. A local
/// typed `array<array<int>>` hands that writer a raw `array<int>` parent instead, and the build
/// stops in the BACKEND with `runtime_call array set with receiver PHP type Array(Int)`. Two
/// lines of ordinary PHP inside any function reproduce it:
///
/// ```php
/// $dp = [[0, 0], [0, 0]];
/// $dp[1][0] = 5;
/// ```
///
/// It compiles at TOP LEVEL, where the same local is already boxed, which is why the hole went
/// unnoticed; `Symfony\Polyfill\Php85\Php85::grapheme_levenshtein`'s Levenshtein matrix
/// (`array_fill(0, $l1 + 1, array_fill(0, $l2 + 1, 0))`, then `$dp[$i][0] = …`) is what found it.
///
/// Normalizing is the same device `prepare_indexed_array_local_set` and `lower_array_unshift_args`
/// already use when a write would make a typed payload heterogeneous: `Op::ArrayToMixed` rewrites
/// the container's slots and the local is re-typed to `array<mixed>`, which is a representation
/// the Mixed fetch-for-write and set helpers both understand. The runtime helper is a no-op on an
/// already-normalized array, and the re-typed local no longer matches the guard, so a second
/// nested write to the same name converts nothing.
fn normalize_concrete_nested_container(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    span: Span,
) {
    // The hash twin: `$services = ['definitions' => [], 'aliases' => []];` types every value as
    // the empty `array<never>`, and `$services['aliases'][$id] = $alias` handed the leaf writer
    // that raw parent ("runtime_call array set with receiver PHP type Array(Never)") -- Symfony's
    // `MarkdownDescriptor::describeContainerServices()`. Boxing the values is `Op::HashToMixed`.
    if let PhpType::AssocArray { key, value } = ctx.local_type(name).codegen_repr() {
        if !matches!(
            value.codegen_repr(),
            PhpType::Array(_) | PhpType::AssocArray { .. }
        ) {
            return;
        }
        let target = PhpType::AssocArray {
            key,
            value: Box::new(PhpType::Mixed),
        };
        let local = ctx.load_local(name, Some(span));
        ctx.prepare_mutated_local_owner(name, local, target.clone(), Some(span));
        let converted = ctx.emit_value(
            Op::HashToMixed,
            vec![local.value],
            None,
            target.clone(),
            Op::HashToMixed.default_effects(),
            Some(span),
        );
        ctx.store_prepared_mutated_local(name, converted, target, Some(span));
        return;
    }
    let PhpType::Array(elem_ty) = ctx.local_type(name).codegen_repr() else {
        return;
    };
    if !matches!(
        elem_ty.codegen_repr(),
        PhpType::Array(_) | PhpType::AssocArray { .. }
    ) {
        return;
    }
    let target = PhpType::Array(Box::new(PhpType::Mixed));
    let local = ctx.load_local(name, Some(span));
    let converted = ctx.emit_value(
        Op::ArrayToMixed,
        vec![local.value],
        None,
        target.clone(),
        Op::ArrayToMixed.default_effects(),
        Some(span),
    );
    ctx.store_call_normalized_local(name, converted, target, Some(span));
}

/// Lowers `$local[key]` as the parent of a nested assignment when the local
/// holds an indexed array or an assoc array:
/// `__rt_array_ensure_elem_for_write` autovivifies the element in write
/// context, the possibly promoted/reallocated container is stored back into
/// the local, and the guaranteed-present element is re-read as the parent
/// cell. Every key shape keeps selected scalar storage attached, keys are evaluated once,
/// and a captured compound diagnosis is reused.
/// Returns `None` for receiver or key shapes without a concrete lowering.
pub(super) fn lower_local_parent_fetch_for_write(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    index: &Expr,
    parent_expr: &Expr,
    key_already_diagnosed: bool,
) -> Option<LoweredValue> {
    lower_local_parent_fetch_for_write_inner(ctx, name, index, parent_expr, key_already_diagnosed)
}

/// Reuses an update's converted numeric dimension without issuing a duplicate warning.
fn lower_local_parent_fetch_for_write_inner(
    ctx: &mut LoweringContext<'_, '_>, name: &str, index: &Expr, parent_expr: &Expr,
    key_already_diagnosed: bool,
) -> Option<LoweredValue> {
    let span = parent_expr.span;
    normalize_concrete_nested_container(ctx, name, span);
    let local_ty = ctx.local_mutation_type(name);
    match local_ty.codegen_repr() {
        PhpType::Array(elem_ty) => {
            match index_expr_key_type(ctx, index) {
                PhpType::Int => {
                    let array = ctx.load_local_for_mutation(name, Some(span));
                    let key = lower_expr(ctx, index);
                    let key = crate::ir_lower::ownership::persist_string_byte_view(
                        ctx,
                        key,
                        Some(index.span),
                    );
                    if matches!(key.ir_type, IrType::Str
                        | IrType::Heap(crate::ir::IrHeapKind::Mixed | crate::ir::IrHeapKind::Union)) {
                        // Syntactic inference defaults variables/calls to integer keys. Their
                        // lowered values are authoritative, and must not be coerced to zero.
                        if ctx.is_ref_bound_local(name) && elem_ty.codegen_repr() == PhpType::Mixed {
                            let cell = lower_indexed_parent_fetch_for_write(
                                ctx, name, array, key, span, key_already_diagnosed,
                            );
                            crate::ir_lower::ownership::release_if_owned(ctx, key, Some(span));
                            return Some(cell);
                        }
                        let assoc_ty = promoted_assoc_array_type(local_ty, PhpType::Mixed);
                        ctx.prepare_mutated_local_owner_for_backend_retire(name, array, assoc_ty.clone(), Some(span));
                        // The slot's reference moves into the conversion; codegen consumes only a marked move.
                        let hash = ctx.emit_local_array_to_hash_move(name, array, assoc_ty.clone(), span);
                        return Some(lower_hash_parent_fetch_for_write_with_key(
                            ctx,
                            name,
                            hash,
                            assoc_ty,
                            key,
                            span,
                            key_already_diagnosed,
                        ));
                    }
                    // A nested write needs the attached child cell even for a typed string
                    // or boolean element. A plain read loses its writeback identity.
                    let key = coerce_array_key_to_int_at_span(
                        ctx,
                        key,
                        Some(index.span),
                        key_already_diagnosed,
                    );
                    Some(lower_indexed_parent_fetch_for_write(ctx, name, array, key, span, key_already_diagnosed))
                }
                PhpType::Float | PhpType::Bool => {
                    let array = ctx.load_local_for_mutation(name, Some(span));
                    let key = lower_expr(ctx, index);
                    let key = crate::ir_lower::ownership::persist_string_byte_view(
                        ctx,
                        key,
                        Some(index.span),
                    );
                    let key = coerce_array_key_to_int_at_span(
                        ctx,
                        key,
                        Some(index.span),
                        key_already_diagnosed,
                    );
                    Some(lower_indexed_parent_fetch_for_write(ctx, name, array, key, span, key_already_diagnosed))
                }
                PhpType::Str if elem_ty.codegen_repr() == PhpType::Mixed
                    && ctx.is_ref_bound_local(name) => {
                    // Keep reference variadics on the runtime storage-aware fetch. A string
                    // parent can promote storage, but must not reinterpret marker payloads.
                    let array = ctx.load_local_for_mutation(name, Some(span));
                    let key = lower_expr(ctx, index);
                    let key = crate::ir_lower::ownership::persist_string_byte_view(
                        ctx,
                        key,
                        Some(index.span),
                    );
                    let cell = lower_indexed_parent_fetch_for_write(
                        ctx, name, array, key, span, key_already_diagnosed,
                    );
                    release_persisted_string_operand(ctx, key, span);
                    Some(cell)
                }
                PhpType::Str | PhpType::Mixed | PhpType::TaggedScalar | PhpType::Void => {
                    // A string, boxed key, or nullable scalar can select a hash key:
                    // promote to a Mixed-valued hash, whose key conversion
                    // preserves string/numeric keys and null's empty-string key. The
                    // promoted hash flows straight into the ensure call and
                    // is stored back exactly once at the end.
                    let array_value = ctx.load_local_for_mutation(name, Some(span));
                    let assoc_ty = promoted_assoc_array_type(local_ty, PhpType::Mixed);
                    ctx.prepare_mutated_local_owner_for_backend_retire(name, array_value, assoc_ty.clone(), Some(span));
                    // The slot's reference moves into the conversion; codegen consumes only a marked move.
                    let hash = ctx.emit_local_array_to_hash_move(name, array_value, assoc_ty.clone(), span);
                    Some(lower_hash_parent_fetch_for_write(ctx, name, hash, assoc_ty, index, span, key_already_diagnosed))
                }
                _ => None,
            }
        }
        PhpType::AssocArray { key, .. } => {
            let hash_value = ctx.load_local_for_mutation(name, Some(span));
            let assoc_ty = PhpType::AssocArray { key, value: Box::new(PhpType::Mixed) };
            // Fetch-for-write normalizes typed entries in place and returns their attached
            // Mixed cells. Declare that result contract before publishing the changed hash.
            ctx.prepare_mutated_local_owner(name, hash_value, assoc_ty.clone(), Some(span));
            Some(lower_hash_parent_fetch_for_write(ctx, name, hash_value, assoc_ty, index, span, key_already_diagnosed))
        }
        _ => None,
    }
}

/// Ensures and re-reads a writable indexed or runtime-promoted parent without copying its cell.
/// The ensure helper consumes the loaded owner; prepared storeback must not retire it again.
/// Mixed-backed frame slots are widened before cleanup, while reference cells publish normally.
fn lower_indexed_parent_fetch_for_write(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    array: LoweredValue,
    key: LoweredValue,
    span: Span,
    key_already_diagnosed: bool,
) -> LoweredValue {
    let ensured_ty = PhpType::Array(Box::new(PhpType::Mixed));
    ctx.prepare_mutated_local_owner(name, array, ensured_ty.clone(), Some(span));
    let key_pins = crate::ir_lower::expr::pin_in_flight_owners(ctx, &[key.value], span);
    let ensured = ctx.emit_value(
        Op::RuntimeCall,
        vec![array.value, key.value],
        Some(Immediate::RuntimeCall(if key_already_diagnosed {
            RuntimeCallTarget::ArrayFetchForWriteAlreadyDiagnosed
        } else {
            RuntimeCallTarget::ArrayFetchForWrite
        })),
        ensured_ty.clone(),
        effects_lookup::runtime_effects(),
        Some(span),
    );
    ctx.store_prepared_mutated_local(name, ensured, ensured_ty, Some(span));
    let cell = ctx.emit_value(
        Op::ArrayGetForWrite,
        vec![ensured.value, key.value],
        None,
        PhpType::Mixed,
        Op::ArrayGetForWrite.default_effects(),
        Some(span),
    );
    crate::ir_lower::expr::unpin_in_flight_owners(ctx, key_pins, span);
    cell
}

/// Ensures a hash element exists for a nested write parent, stores the
/// possibly reallocated hash back into the local (the previous owner was
/// already released by `prepare_mutated_local_owner`), and re-reads the
/// stored cell (retained by `Op::HashGetForWrite`) as the parent of the leaf write.
/// An earlier read's key diagnosis is preserved during this relocation.
fn lower_hash_parent_fetch_for_write(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    hash_value: LoweredValue,
    assoc_ty: PhpType,
    index: &Expr,
    span: Span,
    key_already_diagnosed: bool,
) -> LoweredValue {
    let key = lower_expr(ctx, index);
    lower_hash_parent_fetch_for_write_with_key(
        ctx,
        name,
        hash_value,
        assoc_ty,
        key,
        span,
        key_already_diagnosed,
    )
}

/// Uses an already evaluated hash key for both the ensure and stored-cell read, then retires it.
fn lower_hash_parent_fetch_for_write_with_key(
    ctx: &mut LoweringContext<'_, '_>,
    name: &str,
    hash_value: LoweredValue,
    assoc_ty: PhpType,
    key: LoweredValue,
    span: Span,
    key_already_diagnosed: bool,
) -> LoweredValue {
    let key = crate::ir_lower::ownership::persist_string_byte_view(ctx, key, Some(span));
    let key_pins = crate::ir_lower::expr::pin_in_flight_owners(ctx, &[key.value], span);
    let ensured = ctx.emit_value(
        Op::RuntimeCall,
        vec![hash_value.value, key.value],
        Some(Immediate::RuntimeCall(if key_already_diagnosed {
            RuntimeCallTarget::ArrayFetchForWriteAlreadyDiagnosed
        } else {
            RuntimeCallTarget::ArrayFetchForWrite
        })),
        assoc_ty.clone(),
        effects_lookup::runtime_effects(),
        Some(span),
    );
    ctx.store_prepared_mutated_local(name, ensured, assoc_ty, Some(span));
    let cell = ctx.emit_value(
        Op::HashGetForWrite,
        vec![ensured.value, key.value],
        Some(Immediate::Bool(true)),
        PhpType::Mixed,
        Op::HashGetForWrite.default_effects(),
        Some(span),
    );
    crate::ir_lower::expr::unpin_in_flight_owners(ctx, key_pins, span);
    crate::ir_lower::ownership::release_if_owned(ctx, key, Some(span));
    cell
}

/// Returns true when every part of a nested write target is a bare variable.
///
/// `$a[$i][$j]` qualifies; `$a[f()][$i]` does not. With no index expression there is no side
/// effect whose order could change, so deferring the target past the right-hand side moves only
/// the READ of each variable — which is exactly PHP's store-time rule applied to a chain.
fn nested_target_is_all_bare_variables(target: &Expr) -> bool {
    match &target.kind {
        ExprKind::Variable(_) => true,
        ExprKind::ArrayAccess { array, index } => {
            matches!(index.kind, ExprKind::Variable(_))
                && nested_target_is_all_bare_variables(array)
        }
        _ => false,
    }
}
