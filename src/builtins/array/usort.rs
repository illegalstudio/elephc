//! Purpose:
//! Home of the PHP `usort` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - The golden signature is `first_param_ref(fixed(["array", "callback"]))`: exactly 2
//!   arguments, the `array` param is by-reference. The `ref` marker drives in-place
//!   mutation (ir_lower reads `ref_params` from the registry sig).
//! - `check` derives the comparator element type from the array value type and validates both
//!   callback parameters contextually, including object and opaque element types. Returns `Void`.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "usort",
    check: check,
    lazy_check: true,
    semantics: crate::builtins::semantics::with_argument_lowering(
        crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::Usort),
        crate::builtins::semantics::BuiltinArgumentLowering::UserValueSort,
    ),
}

/// Validates the array and comparator callback arguments for a `usort` call.
///
/// Infers the array value element type and validates both comparator arguments with that type.
/// Closure bodies receive contextual hints for unannotated
/// parameters, while `Mixed`/`Never` elements leave explicit declarations authoritative.
/// Arity (exactly 2) is pre-validated by the registry. Returns `Ok(PhpType::Bool)`.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    let arr_ty = cx.checker.infer_type(&cx.args[0], cx.env)?;
    if arr_ty.codegen_repr() == PhpType::Mixed {
        promote_boxed_property_receiver(cx)?;
    }
    let cmp_ty = crate::types::checker::builtins::array_element_type(&arr_ty);
    let label = format!("{}() callback", cx.name);
    let cmp_ty = comparator_operand_type(&cx.args[1], cmp_ty);
    let callback_arg_types = [cmp_ty.clone(), cmp_ty];
    crate::types::checker::builtins::check_array_callback_builtin_call(
        cx.checker,
        &cx.args[1],
        &callback_arg_types,
        cx.span,
        cx.env,
        &label,
    )?;
    Ok(PhpType::Bool)
}

/// Gives a boxed property receiver a stable cell across comparator construction and execution.
fn promote_boxed_property_receiver(cx: &mut BuiltinCheckCtx) -> Result<(), CompileError> {
    use crate::names::{php_symbol_key, property_hook_get_method, property_hook_set_method};
    use crate::parser::ast::ExprKind;

    let receiver = match &cx.args[0].kind {
        ExprKind::NamedArg { value, .. } => value.as_ref(),
        _ => &cx.args[0],
    };
    let ExprKind::PropertyAccess { object, property } = &receiver.kind else { return Ok(()); };
    let object_ty = cx.checker.infer_type(object, cx.env)?;
    let Some(class) = crate::types::checker::single_object_class_name(&object_ty) else { return Ok(()); };
    let ordinary = cx.checker.classes.get(class.as_str()).is_some_and(|info| {
        !info.readonly_properties.contains(property)
            && !info.methods.contains_key(&php_symbol_key(&property_hook_get_method(property)))
            && !info.methods.contains_key(&php_symbol_key(&property_hook_set_method(property)))
    });
    if ordinary {
        cx.checker.reference_property_promotions.insert((class, property.clone()));
    }
    Ok(())
}

/// Types a comparator operand for a literal builtin name (`usort($ints, 'strcmp')`).
///
/// php coerces a scalar element to the builtin's parameter type when the sort calls it (weak
/// mode), so the element's own scalar type must not be matched against that parameter at compile
/// time. An opaque (`never`) operand is what the builtin-callback check widens and coerces at run
/// time, the same as for an element whose type is not known.
pub(super) fn comparator_operand_type(
    callback: &crate::parser::ast::Expr,
    operand: PhpType,
) -> PhpType {
    use crate::parser::ast::ExprKind;
    let callback = match &callback.kind {
        ExprKind::NamedArg { value, .. } => value.as_ref(),
        _ => callback,
    };
    let names_builtin = matches!(&callback.kind, ExprKind::StringLiteral(name)
        if crate::types::checker::builtins::canonical_builtin_function_name(name).is_some());
    if names_builtin && matches!(operand, PhpType::Int | PhpType::Float | PhpType::Bool) {
        PhpType::Never
    } else {
        operand
    }
}
