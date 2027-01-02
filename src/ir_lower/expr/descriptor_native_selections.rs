//! Purpose:
//! Chooses how XML and property arguments are read from a runtime callable's passing modes.
//!
//! Called from:
//! - Signature-unknown direct descriptor call argument construction.
//!
//! Key details:
//! - Modes are captured before argument effects; only the selected reference edge creates nodes.
//! - Empty managed cells are published before the argument container to keep unwind records LIFO.

use super::*;

/// One argument whose lowering depends on the passing mode of the selected target.
pub(super) enum SelectionArgument {
    Xml(XmlSelection),
    Property(descriptor_property_alias::PropertyArgument),
}

/// One XML argument's preselected passing mode and independently owned writable cell.
pub(super) struct XmlSelection {
    by_reference: LoweredValue,
    alias: String,
}

/// Captures modes and publishes possible reference cells before evaluating any argument.
pub(super) fn prepare(
    ctx: &mut LoweringContext<'_, '_>, callback: &mut RootedDescriptorCallback,
    args: &[Expr], span: Span,
) -> Vec<Option<SelectionArgument>> {
    let xml: Vec<bool> = args.iter()
        .map(|arg| may_be_native_selection_reference_argument(ctx, arg))
        .collect();
    // A position after a spread is only known at run time, so such an argument passes by value.
    let spread = args.iter().position(|arg| matches!(arg.kind, ExprKind::Spread(_)))
        .unwrap_or(args.len());
    let property: Vec<bool> = args.iter().enumerate()
        .map(|(index, arg)| !xml[index]
            && (index < spread || matches!(arg.kind, ExprKind::NamedArg { .. }))
            && descriptor_property_alias::property_place(arg).is_some())
        .collect();
    let has_xml = xml.contains(&true);
    if !has_xml && !property.contains(&true) {
        return (0..args.len()).map(|_| None).collect();
    }
    // Only the interpreter knows the signature of a callable `eval()` declared.
    let interpreted = has_xml || crate::ir_lower::program_eval::contains_eval();
    let (target, owner, op) = if interpreted {
        ctx.declare_eval_context_local();
        let ty = ctx.builder.value_php_type(callback.value.value);
        let borrowed = ctx.emit_value(Op::Borrow, vec![callback.value.value], None, ty,
            Op::Borrow.default_effects(), Some(span));
        ctx.builder.set_value_ownership(borrowed.value, Ownership::Borrowed);
        let boxed = ctx.box_value_as_mixed(borrowed, PhpType::Mixed, Some(span));
        let (boxed, owner) = root_owned_call_operand(ctx, boxed, span);
        (boxed, owner, crate::ir::RuntimeCallTarget::CallableParameterIsByRef)
    } else if ctx.builder.value_php_type(callback.value.value) == PhpType::Callable {
        (callback.value, None, crate::ir::RuntimeCallTarget::NativeCallableParameterIsByRef)
    } else {
        let descriptor = ctx.emit_owned_value(Op::NormalizeCallable, vec![callback.value.value],
            None, PhpType::Callable, Op::NormalizeCallable.default_effects(), Some(span));
        let (descriptor, owner) = root_owned_call_operand(ctx, descriptor, span);
        (descriptor, owner, crate::ir::RuntimeCallTarget::NativeCallableParameterIsByRef)
    };
    let modes: Vec<_> = args.iter().enumerate().map(|(index, arg)| {
        if !xml[index] && !property[index] { return None; }
        let name = match &arg.kind { ExprKind::NamedArg { name, .. } => name.as_str(), _ => "" };
        let name_expr = Expr::new(ExprKind::StringLiteral(name.to_string()), arg.span);
        let name = lower_expr(ctx, &name_expr);
        let position = ctx.builder.emit_const_i64(index as i64);
        Some(ctx.emit_value(Op::RuntimeCall, vec![target.value, name.value, position],
            Some(Immediate::RuntimeCall(op)),
            PhpType::Bool, Op::RuntimeCall.default_effects(), Some(arg.span)))
    }).collect();
    if let Some(owner) = owner { retire_owned_call_operand(ctx, owner, span); }
    modes.into_iter().zip(args).enumerate().map(|(index, (mode, arg))| mode.map(|by_reference| {
        if property[index] {
            let place = descriptor_property_alias::property_place(arg).expect("checked above");
            let argument = descriptor_property_alias::PropertyArgument::declare(ctx, place, by_reference);
            callback.property_arguments.push(argument.finisher());
            return SelectionArgument::Property(argument);
        }
        let alias = ctx.declare_synthetic_php_local(PhpType::Mixed);
        let null = ctx.builder.emit_const_null();
        let null = LoweredValue { value: null, ir_type: IrType::I64 };
        store_value_into_temp(ctx, &alias, PhpType::Mixed, null, arg.span);
        ctx.promote_local_mixed_ref_cell(&alias, Some(arg.span));
        let slot = ctx.ref_cell_owner_slot(&alias).expect("managed selection cell");
        register_owned_call_operand(ctx, slot, arg.span);
        callback.selection_aliases.push((alias.clone(), arg.span));
        SelectionArgument::Xml(XmlSelection { by_reference, alias })
    })).collect()
}

/// Evaluates exactly one argument in the passing context captured for its selected target.
pub(super) fn lower(
    ctx: &mut LoweringContext<'_, '_>, arg: &Expr, selection: &SelectionArgument,
) -> LoweredValue {
    let selection = match selection {
        SelectionArgument::Property(property) => return property.lower(ctx),
        SelectionArgument::Xml(selection) => selection,
    };
    let arg = if let ExprKind::NamedArg { value, .. } = &arg.kind { value.as_ref() } else { arg };
    let result = ctx.declare_owned_hidden_temp(PhpType::Mixed);
    let initial = ctx.initialized_slots_snapshot();
    let reference = ctx.builder.create_named_block("call.xml.reference", Vec::new());
    let read = ctx.builder.create_named_block("call.xml.value", Vec::new());
    let merge = ctx.builder.create_named_block("call.xml.argument", Vec::new());
    ctx.builder.terminate(Terminator::CondBr { cond: selection.by_reference.value,
        then_target: reference, then_args: Vec::new(), else_target: read, else_args: Vec::new() });
    ctx.builder.position_at_end(reference);
    let value = property_access::lower_runtime_reference_argument(ctx, arg, &selection.alias);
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
