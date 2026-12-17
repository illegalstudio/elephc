//! Purpose:
//! Chooses native XML argument read context from a runtime callable's passing modes.
//!
//! Called from:
//! - Signature-unknown direct descriptor call argument construction.
//!
//! Key details:
//! - Modes are captured before argument effects; only the selected reference edge creates nodes.
//! - Empty managed cells are published before the argument container to keep unwind records LIFO.

use super::*;
use super::descriptor_invoke::{SelectionAlias, SelectionWriteBack};

/// One argument's preselected passing mode and independently owned writable cell.
pub(super) struct SelectionArgument {
    by_reference: LoweredValue,
    alias: String,
    /// Local set once the by-reference edge copied a property in, when one is owed a write-back.
    flag: Option<String>,
}

/// The property place, or element of a typed array that cannot hold a reference, of an argument
/// bound by copy-in/write-back, unwrapping a named argument.
fn copy_in_place<'a>(ctx: &LoweringContext<'_, '_>, arg: &'a Expr) -> Option<&'a Expr> {
    match &arg.kind {
        ExprKind::NamedArg { value, .. } => copy_in_place(ctx, value),
        ExprKind::PropertyAccess { .. } | ExprKind::DynamicPropertyAccess { .. }
        | ExprKind::StaticPropertyAccess { .. } => Some(arg),
        ExprKind::ArrayAccess { .. } if property_access::element_needs_copy_in(ctx, arg) => Some(arg),
        _ => None,
    }
}

/// Asks the callable's passing mode of every place argument, once, before any argument is
/// evaluated. `None` when no argument can be bound by reference (the call is an ordinary one).
///
/// The answers are the captured modes: the caller branches on them once per call (see
/// [`any_by_reference`]) so the by-value path runs ordinary argument evaluation, and only the
/// by-reference path builds selection cells ([`create_cells`]).
pub(super) fn query_modes(
    ctx: &mut LoweringContext<'_, '_>, callback: &mut RootedDescriptorCallback,
    args: &[Expr], span: Span,
) -> Option<Vec<Option<LoweredValue>>> {
    // Compiler-generated helpers (`__elephc_usort_mixed`, ...) hand their callback elements of
    // plain PHP arrays, never SimpleXML selections, so the passing-mode query is provably useless.
    if ctx.owner_name().starts_with("__elephc_")
        || !args.iter().any(|arg| may_be_native_selection_reference_argument(ctx, arg))
    {
        return None;
    }
    // The passing-mode query asks the interpreter's bridge only for a callable the interpreter
    // owns. A build without the interpreter has none: the query is answered from the compiled callable's own
    // descriptor, so no eval context is declared (it would link the whole interpreter).
    if !crate::no_interpreter::is_enabled() {
        ctx.declare_eval_context_local();
    }
    let ty = ctx.builder.value_php_type(callback.value.value);
    // A value typed `callable` is its own descriptor: it is queried as is, without the box (an
    // allocation per call) a Mixed callable needs for the shared resolver.
    let typed_callable = ty.codegen_repr() == PhpType::Callable;
    let (boxed, owner) = if typed_callable {
        (callback.value, None)
    } else {
        let borrowed = ctx.emit_value(Op::Borrow, vec![callback.value.value], None, ty,
            Op::Borrow.default_effects(), Some(span));
        ctx.builder.set_value_ownership(borrowed.value, Ownership::Borrowed);
        let boxed = ctx.box_value_as_mixed(borrowed, PhpType::Mixed, Some(span));
        root_owned_call_operand(ctx, boxed, span)
    };
    let modes: Vec<_> = args.iter().enumerate().map(|(index, arg)| {
        if !may_be_native_selection_reference_argument(ctx, arg) { return None; }
        let name = match &arg.kind { ExprKind::NamedArg { name, .. } => name.as_str(), _ => "" };
        let name_expr = Expr::new(ExprKind::StringLiteral(name.to_string()), arg.span);
        let name = lower_expr(ctx, &name_expr);
        let position = ctx.builder.emit_const_i64(index as i64);
        Some(ctx.emit_value(Op::RuntimeCall, vec![boxed.value, name.value, position],
            Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::CallableParameterIsByRef)),
            PhpType::Bool, Op::RuntimeCall.default_effects(), Some(arg.span)))
    }).collect();
    if let Some(owner) = owner { retire_owned_call_operand(ctx, owner, span); }
    // The by-reference edge binds an element of a local array, which needs `mixed` element
    // storage. Convert a concrete typed local once, here, so both edges of every argument see
    // the same representation (a conversion in only one edge would leave the merge mis-typed).
    for (mode, arg) in modes.iter().zip(args) {
        if mode.is_some() {
            widen_element_root_local(ctx, arg);
        }
    }
    Some(modes)
}

/// The test every call takes once: true when at least one place argument is taken by reference.
///
/// A false answer means every argument is by value, so the call is an ordinary one.
pub(super) fn any_by_reference(
    ctx: &mut LoweringContext<'_, '_>, modes: &[Option<LoweredValue>], span: Span,
) -> LoweredValue {
    let mut modes = modes.iter().flatten().copied();
    let mut any = modes.next().expect("a place argument was queried");
    for mode in modes {
        any = ctx.emit_value(Op::IBitOr, vec![any.value, mode.value], None, PhpType::Bool,
            Op::IBitOr.default_effects(), Some(span));
    }
    any
}

/// Declares the selection alias (and the write-back flag a property place owes) of every queried
/// argument, and records it on the callback so the invocation retires it. Runs before the call
/// branches on the modes: the exceptional edge reads the flags on both paths.
pub(super) fn declare_selections(
    ctx: &mut LoweringContext<'_, '_>, callback: &mut RootedDescriptorCallback,
    args: &[Expr], modes: Vec<Option<LoweredValue>>,
) -> Vec<Option<SelectionArgument>> {
    modes.into_iter().zip(args).map(|(mode, arg)| mode.map(|by_reference| {
        let alias = ctx.declare_synthetic_php_local(PhpType::Mixed);
        // A property place is copied in and assigned back (see `SelectionWriteBack`); the flag
        // is false until the by-reference edge has copied it in. It is set before the split
        // because the exceptional edge reads it on both modes.
        let write_back = copy_in_place(ctx, arg).filter(|place| property_access::replayable_place(place)).map(|place| {
            let flag = ctx.declare_synthetic_php_local(PhpType::Bool);
            let no = ctx.builder.emit_const_bool(false);
            ctx.store_local(&flag, LoweredValue { value: no, ir_type: IrType::I64 }, PhpType::Bool, Some(arg.span));
            SelectionWriteBack { place: place.clone(), flag }
        });
        let flag = write_back.as_ref().map(|wb| wb.flag.clone());
        callback.selection_aliases.push(SelectionAlias {
            alias: alias.clone(), span: arg.span, write_back, by_reference,
        });
        SelectionArgument { by_reference, alias, flag }
    })).collect()
}

/// Builds the selection cell of every queried argument whose callee takes it by reference.
///
/// Runs on the by-reference path only: a by-value call pays for no cell, no boxed null and no
/// owner record, and not for the branches that guard them either.
pub(super) fn create_cells(
    ctx: &mut LoweringContext<'_, '_>, args: &[Expr], selections: &[Option<SelectionArgument>],
) {
    for (selection, arg) in selections.iter().zip(args) {
        let Some(SelectionArgument { by_reference, alias, .. }) = selection else { continue };
        let (by_reference, alias) = (*by_reference, alias.clone());
        let initial = ctx.initialized_slots_snapshot();
        let make = ctx.builder.create_named_block("selection.cell", Vec::new());
        let skip = ctx.builder.create_named_block("selection.nocell", Vec::new());
        ctx.builder.terminate(Terminator::CondBr { cond: by_reference.value,
            then_target: make, then_args: Vec::new(), else_target: skip, else_args: Vec::new() });
        ctx.builder.position_at_end(make);
        // Start every execution of this site from a pristine alias. A previous execution (a loop
        // body) may have left it reference-bound to a cell that a throwing callee's unwind
        // already retired, and the store below would then go through that stale cell.
        let alias_slot = ctx.local_slots[&alias];
        for op in [Op::UnsetLocal, Op::ZeroLocalSlot] {
            ctx.emit_void(op, Vec::new(), Some(Immediate::LocalSlot(alias_slot)),
                op.default_effects(), Some(arg.span));
        }
        let null = ctx.builder.emit_const_null();
        let null = LoweredValue { value: null, ir_type: IrType::I64 };
        store_value_into_temp(ctx, &alias, PhpType::Mixed, null, arg.span);
        ctx.promote_local_mixed_ref_cell(&alias, Some(arg.span));
        let slot = ctx.ref_cell_owner_slot(&alias).expect("managed selection cell");
        register_owned_call_operand(ctx, slot, arg.span);
        branch_to(ctx, skip);
        ctx.builder.position_at_end(skip);
        // The cell exists on one edge only: after the merge no slot of it is definitely live.
        ctx.restore_initialized_slots(initial);
    }
}

/// Marks the cells of a selection alias as live inside a block only the by-reference edge reaches.
pub(super) fn note_selection_cell_live(ctx: &mut LoweringContext<'_, '_>, alias: &str) {
    if let Some(slot) = ctx.local_slots.get(alias).copied() { ctx.note_slot_initialized(slot); }
    if let Some(slot) = ctx.ref_cell_owner_slot(alias) { ctx.note_slot_initialized(slot); }
}

/// Converts the typed local array an element argument (`$a[0]`, `$a[0][1]`) belongs to to boxed
/// element storage, as a direct by-reference call does before it takes the element's address.
fn widen_element_root_local(ctx: &mut LoweringContext<'_, '_>, arg: &Expr) {
    let mut place = arg;
    while let ExprKind::NamedArg { value, .. } = &place.kind { place = value; }
    if !matches!(place.kind, ExprKind::ArrayAccess { .. }) { return; }
    let mut root = place;
    while let ExprKind::ArrayAccess { array, .. } = &root.kind { root = array; }
    if !matches!(root.kind, ExprKind::Variable(_)) { return; }
    // The by-reference edge normalizes the local to hash storage before it takes the element's
    // cell (as `$alias = &$a[$k]` does); doing it here, before the passing mode splits the
    // control flow, leaves both edges one representation to read the element from.
    crate::ir_lower::stmt::promote_by_ref_foreach_source(ctx, root, true);
    let local = lower_expr(ctx, root);
    let converted = property_access::prepare_local_array_element_reference_container(ctx, root, local, arg.span);
    if ctx.value_is_owning_temporary(converted) {
        crate::ir_lower::ownership::release_if_owned(ctx, converted, Some(arg.span));
    }
}

/// Evaluates exactly one argument in the passing context captured for its selected target.
pub(super) fn lower(
    ctx: &mut LoweringContext<'_, '_>, arg: &Expr, selection: &SelectionArgument,
) -> LoweredValue {
    let arg = if let ExprKind::NamedArg { value, .. } = &arg.kind { value.as_ref() } else { arg };
    let result = ctx.declare_owned_hidden_temp(PhpType::Mixed);
    let initial = ctx.initialized_slots_snapshot();
    let reference = ctx.builder.create_named_block("call.xml.reference", Vec::new());
    let read = ctx.builder.create_named_block("call.xml.value", Vec::new());
    let merge = ctx.builder.create_named_block("call.xml.argument", Vec::new());
    ctx.builder.terminate(Terminator::CondBr { cond: selection.by_reference.value,
        then_target: reference, then_args: Vec::new(), else_target: read, else_args: Vec::new() });
    ctx.builder.position_at_end(reference);
    note_selection_cell_live(ctx, &selection.alias);
    let value = property_access::lower_runtime_reference_argument(ctx, arg, &selection.alias, selection.flag.as_deref());
    store_value_into_temp(ctx, &result, PhpType::Mixed, value, arg.span);
    branch_to(ctx, merge);
    let reference_initialized = ctx.initialized_slots_snapshot();
    ctx.builder.position_at_end(read);
    ctx.restore_initialized_slots(initial.clone());
    let value = lower_expr(ctx, arg);
    store_value_into_temp(ctx, &result, PhpType::Mixed, value, arg.span);
    branch_to(ctx, merge);
    let read_initialized = ctx.initialized_slots_snapshot();
    ctx.builder.position_at_end(merge);
    ctx.restore_initialized_slots(merge_initialized_slots_for_expr(&initial,
        reference_initialized, true, read_initialized, true));
    take_owned_temp(ctx, &result, arg.span)
}
