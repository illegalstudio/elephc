//! Purpose:
//! States how many arguments PHP's reflection methods take, with PHP's messages for a wrong count.
//!
//! Called from:
//! - The checker's call validation, for a reflector whose class is known.
//! - EIR call lowering, for a reflector or an argument list known at run time only.
//!
//! Key details:
//! - PHP implements these methods in C: a wrong call is an `ArgumentCountError` when it runs.

use crate::parser::ast::{Expr, ExprKind};
use crate::span::Span;
use crate::types::call_args::{self, CallArgPlanError};
use crate::types::FunctionSig;

/// Returns the argument counts PHP states and enforces for `method`, declared with these ones.
///
/// Some prelude methods declare a parameter optional because their body decides, as `setValue()`
/// does for a static property. `isEnumCase()` never looks at its arguments in php-src.
pub(crate) fn stated_arity(method: &str, required: usize, maximum: Option<usize>) -> (usize, Option<usize>) {
    if !super::active() {
        return (required, maximum);
    }
    match method {
        "ReflectionProperty::setValue" | "ReflectionMethod::invokeArgs" => (2, Some(2)),
        "ReflectionFunction::invokeArgs" => (1, Some(1)),
        "ReflectionClassConstant::isEnumCase" => (0, None),
        _ => (required, maximum),
    }
}

/// Returns PHP's message when `callee`, declared with these counts, cannot take `given` arguments.
pub(crate) fn arity_error(callee: &str, required: usize, maximum: Option<usize>, given: usize) -> Option<String> {
    let too_few = given < required;
    if !too_few && maximum.is_none_or(|maximum| given <= maximum) {
        return None;
    }
    let (required, maximum) = stated_arity(callee, required, maximum);
    let bound = match maximum {
        Some(maximum) if maximum == required => "exactly",
        _ if too_few => "at least",
        Some(_) => "at most",
        None => return None,
    };
    let expected = if too_few { required } else { maximum.unwrap_or(required) };
    let plural = if expected == 1 { "" } else { "s" };
    Some(format!("{callee}() expects {bound} {expected} argument{plural}, {given} given"))
}

/// Returns PHP's message when these arguments leave out a parameter `callee` requires, or are too
/// many.
///
/// `assoc_spreads` tells which arguments unpack an array whose names are not known here. Nothing
/// can be said about an argument list whose length is only known at run time.
pub(crate) fn binding_error(
    callee: &str,
    sig: &FunctionSig,
    args: &[Expr],
    span: Span,
    assoc_spreads: &[bool],
) -> Option<String> {
    let regular = call_args::regular_param_count(sig);
    let takes_rest = sig.variadic.is_some() && !crate::func_args::sig_collects_surplus_args(sig);
    let args_bound = call_args::expand_static_assoc_spread_args(args);
    if args_bound.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_))) {
        return None;
    }
    let required = call_args::required_param_count(sig);
    let maximum = (!takes_rest).then_some(regular);
    if !call_args::has_named_args(&args_bound) {
        return arity_error(callee, required, maximum, args_bound.len());
    }
    let plan = call_args::plan_call_args_with_regular_param_count_and_assoc_spreads(
        sig, args, span, regular, false, takes_rest, assoc_spreads,
    );
    let Err(CallArgPlanError::MissingRequired { param_idx, .. }) = plan else {
        return None;
    };
    let named = |arg: &Expr| match &arg.kind {
        ExprKind::NamedArg { name, .. } => call_args::named_param_index(sig, regular, name),
        _ => None,
    };
    if args_bound.iter().filter_map(named).any(|index| index > param_idx) {
        return Some(format!("{callee}(): Argument #{} (${}) not passed", param_idx + 1, sig.params[param_idx].0));
    }
    arity_error(callee, required, maximum, param_idx)
}
