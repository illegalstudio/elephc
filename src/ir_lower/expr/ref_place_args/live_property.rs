//! Purpose:
//! Capture the live reference of an array_unshift property receiver before its value arguments.
//!
//! Called from:
//! - `super::lower_builtin_ref_place_call()` before snapshot materialization, and
//!   `crate::ir_lower::expr::callable_resolution::lower_static_callable_call()` for builtins
//!   reached through a first-class or string callable.
//!
//! Key details:
//! - PHP binds the receiver reference at its own argument position, so a later argument that
//!   shifts, clones or rebinds the object still mutates the property cell bound first.
//! - The property cell is retained independently of its object, preserving PHP destructor order
//!   for a temporary owner, and its hidden owner is published before binding so an argument
//!   exception retires the lease.
//! - A readonly property raises PHP's `Cannot indirectly modify readonly property` Error at the
//!   binding point. A receiver whose class is not statically known keeps the snapshot lowering.

use crate::ir::{RuntimeCallTarget, RuntimeFnId};
use crate::ir_lower::context::{LoweredValue, LoweringContext};
use crate::names::Name;
use crate::parser::ast::{Expr, ExprKind};
use crate::types::{FunctionSig, PhpType};

/// Binds the receiver to a managed cell whose payload can change during argument evaluation.
///
/// Returns `None` when the call is not `array_unshift` on a promoted native property place, so
/// the ordinary by-reference lowering keeps handling it.
pub(in crate::ir_lower::expr) fn lower_unshift_property_reference(
    ctx: &mut LoweringContext<'_, '_>,
    name: &Name,
    sig: &FunctionSig,
    args: &[Expr],
    expr: &Expr,
) -> Option<LoweredValue> {
    let definition = crate::builtins::registry::lookup(name.as_str())?;
    if !matches!(definition.spec.semantics.lowering,
        crate::builtins::semantics::BuiltinLowering::Runtime(
            RuntimeCallTarget::Function(RuntimeFnId::ArrayUnshift)))
    {
        return None;
    }
    let original = args.first()?;
    let place = super::ref_param_place(sig, 0, original)?;
    match &place.kind {
        ExprKind::PropertyAccess { object, property } => {
            // A receiver whose class is only known at run time keeps the snapshot lowering.
            let class = super::place_object_class_name(ctx, object)?;
            let info = ctx.classes.get(class.as_str())?;
            if info.readonly_properties.contains(property) {
                let owner = info.property_declaring_classes.get(property)
                    .cloned().unwrap_or_else(|| class.clone());
                let message = format!("Cannot indirectly modify readonly property {owner}::${property}");
                // PHP resolves the receiver object before refusing the binding.
                let object_value = super::lower_expr(ctx, object);
                if ctx.value_is_owning_temporary(object_value) {
                    crate::ir_lower::ownership::release_if_owned(ctx, object_value, Some(place.span));
                }
                return Some(crate::ir_lower::stmt::lower_throw_access_error_expr_as(
                    ctx, &message, place.span, PhpType::Int));
            }
            if !info.reference_properties.contains(property) {
                return None;
            }
        }
        ExprKind::StaticPropertyAccess { .. } => {
            if !matches!(super::static_place_type(ctx, place)?.codegen_repr(),
                PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Mixed)
                && !super::static_place_type(ctx, place)?.is_php_array()
            {
                return None;
            }
        }
        _ => return None,
    }
    Some(bind_alias_and_call(ctx, name, args, expr, place))
}

/// Publishes the hidden cell owner, binds the property cell, runs the call on the alias, and
/// retires the lease once the call (or its exception unwind) is done.
fn bind_alias_and_call(
    ctx: &mut LoweringContext<'_, '_>,
    name: &Name,
    args: &[Expr],
    expr: &Expr,
    place: &Expr,
) -> LoweredValue {
    let original = &args[0];
    let (alias, owner) = ctx.predeclare_returned_ref_cell_staging();
    super::super::call_operand_owners::register_owned_call_operand(ctx, owner, place.span);
    if matches!(place.kind, ExprKind::StaticPropertyAccess { .. }) {
        super::super::property_access::lower_ref_assign_static_property(ctx, &alias, place, place.span);
    } else {
        super::super::property_access::lower_ref_assign_property(ctx, &alias, place, place.span);
    }
    let variable = Expr::new(ExprKind::Variable(alias.clone()), place.span);
    let mut arguments = args.to_vec();
    arguments[0] = match &original.kind {
        ExprKind::NamedArg { name, .. } => Expr::new(ExprKind::NamedArg {
            name: name.clone(), value: Box::new(variable),
        }, original.span),
        _ => variable,
    };
    let result = super::lower_function_call(ctx, name, &arguments, expr);
    super::super::call_operand_owners::unregister_owned_call_operand(ctx, owner, place.span);
    ctx.release_ref_cell_owner(&alias, Some(place.span));
    result
}
