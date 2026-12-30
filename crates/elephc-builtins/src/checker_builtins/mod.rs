//! Purpose:
//! Dispatches type checking for supported PHP builtin function families.
//! Centralizes builtin return inference, arity diagnostics, and target library requirements.
//!
//! Called from:
//! - `crate::types::checker::Checker::infer_type()` for function-call expressions.
//!
//! Key details:
//! - Builtin names must flow through the catalog so case-insensitive lookup and namespace fallback stay coherent.

pub mod arg_type_checks;
pub mod arrays;
mod callables;
pub use callables::callback_dummy_arg_for_type;
pub use callables::is_callback_argument_placeholder;
pub use callables::callback_args_have_opaque_placeholder;
pub mod catalog;
pub mod io;
pub mod language_constructs;
pub mod spl;

pub use arg_type_checks::{
    is_non_numeric_string_literal, reject_hooked_arg_type, reject_hooked_array_args_at_string_params,
};

use elephc_core::errors::CompileError;
use elephc_chopper::syntax::parser::ast::{Expr, ExprKind};
use elephc_core::value_model::PhpType;


pub use catalog::{
    canonical_builtin_function_name,
    is_php_visible_builtin_function_for_profile, is_php_visible_builtin_function_for_target,
    strict_php_hidden_builtin,
    supported_builtin_function_names_for_profile, supported_builtin_function_names_for_target,
};
pub use catalog::is_php_visible_builtin_function;
pub use callables::{
    array_element_type, array_filter_callback_arg_types, array_key_type, hash_view_of_exact_array,
    callback_supports_complex_descriptor_env, check_array_callback_builtin_call,
    check_array_walk_callback_builtin_call,
    check_call_user_func, check_call_user_func_array, check_forward_static_call,
    check_forward_static_call_array, check_function_exists,
    check_preg_replace_callback_first_class_call,
    contextual_callback_arg_positions,
    runtime_callable_array_type,
};



/// Refuses a statically-known ARRAY at a builtin parameter declared `string`.
///
/// A builtin with no checker hook is validated for arity only, and its arguments then meet their
/// parameters in the IR, where `string <- mixed` is a runtime cast. A bare `array` declaration is
/// `array<mixed>|array<mixed, mixed>`, whose codegen form is `mixed`, so it took that cast and
/// became the string "Array": `str_replace($a, "z", "xyx")` returned `xyx`, searching for "Array",
/// silently. php throws `TypeError` for an array at a string parameter, and a typed `array<int>` was
/// already refused further down; this gives the bare declaration the same answer, at compile time,
/// in php's own words.
///
/// Some of these builtins accept `array|string` in php-src (`str_replace`, `substr_replace`,
/// `preg_replace`) where elephc's contract narrows the parameter to `string`. For those this is the
/// honest refusal of a form elephc does not implement, instead of a wrong answer.
pub fn reject_array_at_string_param(
    name: &str,
    params: &[(String, PhpType)],
    variadic: bool,
    args: &[Expr],
    arg_types: &[PhpType],
) -> Result<(), CompileError> {
    let fixed = if variadic { params.len().saturating_sub(1) } else { params.len() };
    for (index, (arg, ty)) in args.iter().zip(arg_types).enumerate() {
        // A named argument reaches the same parameter by name, and php numbers it by that
        // parameter's position; a spread's targets are unknown until it is unpacked.
        let index = match &arg.kind {
            ExprKind::Spread(_) => return Ok(()),
            ExprKind::NamedArg { name: written, .. } => {
                match params[..fixed].iter().position(|(param, _)| param == written) {
                    Some(position) => position,
                    None => continue,
                }
            }
            _ if index >= fixed => break,
            _ => index,
        };
        let (param, param_ty) = &params[index];
        let is_array = ty.is_php_array()
            || matches!(ty.codegen_repr(), PhpType::Array(_) | PhpType::AssocArray { .. });
        if *param_ty == PhpType::Str && is_array {
            return Err(CompileError::new(
                arg.span,
                &format!(
                    "{}(): Argument #{} (${}) must be of type string, array given",
                    name,
                    index + 1,
                    param
                ),
            ));
        }
    }
    Ok(())
}
