//! Purpose:
//! Home of the PHP `array_multisort` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - The golden signature is php-src's variadic `array_multisort(array &$array, mixed ...$rest)`:
//!   the first argument is an array by reference, and every remaining argument is either another
//!   by-reference array sorted in lockstep or an integer sort flag that modifies the PRECEDING
//!   array (SORT_ASC/SORT_DESC order, SORT_REGULAR/SORT_NUMERIC/SORT_STRING type).
//! - `check` validates each argument's static type against that grammar: the first argument must
//!   be array-like, later arguments must be array-like or integer flags, and array-like arguments
//!   beyond the first must be lvalues the backend can write the sorted result back to. Dynamic
//!   `mixed` arguments are accepted here and validated at run time by the backend. A statically
//!   known hash (`AssocArray`) is refused at every position because the backend only moves packed
//!   payloads; declared `array` storage and Mixed cells pass and are layout-checked at run time.
//! - Every spread form is refused at check time: a dynamic `...$args` reaches the backend as one
//!   opaque operand, and a literal `...[$a, $b]` is flattened into direct arguments before this
//!   hook runs even though PHP unpacks those elements as values the by-reference sort must not
//!   write back to the source variables.
//! - Flag VALUES are validated by the backend, which runs php-src's parse state machine (one order
//!   flag and one type flag per array, php-src's exact TypeError/ValueError messages).

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "array_multisort",
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ArrayMultisort,
    ),
}

/// Validates argument types for an `array_multisort` call against php-src's variadic grammar.
///
/// The registry pre-validates arity (at least 1 argument) and infers every argument once for side
/// effects. This hook then checks each argument's static type: argument #1 must be array-like
/// (php-src raises `TypeError: array_multisort(): Argument #1 ($array) must be an array or a sort
/// flag that has not already been specified` for an integer, which its flag parse refuses, and
/// `... must be an array or a sort flag` for anything else), and every later argument must be
/// array-like or an integer sort flag (php-src: `... Argument #N must be an array or a sort
/// flag`). Array-like arguments after the first must be lvalues, because the backend mutates every
/// array in place and writes the sorted result back through the argument's storage. Boxed `mixed`
/// arguments pass here and are classified at run time. Returns `Ok(PhpType::Bool)` on success.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    // A spread (`array_multisort(...$args)` or `array_multisort(...[$a, $b])`) cannot be
    // lowered yet. A dynamic spread reaches the backend as one opaque operand because the
    // by-reference variadic binder declines this signature. A literal unpack is flattened
    // into direct argument expressions before this hook runs, but PHP unpacks those elements
    // as VALUES: the by-reference sort mutates the unpacked copies and leaves the source
    // variables untouched, while the flattened lowering mutates the sources themselves — a
    // silent wrong answer. Refuse every spread loudly instead; giving unpacked elements
    // PHP's copy semantics in the shared planner is tracked separately.
    let source_args = cx
        .argument_plan
        .map(|plan| plan.source_args.as_slice())
        .unwrap_or(cx.args);
    if cx
        .args
        .iter()
        .chain(source_args.iter())
        .any(|arg| matches!(arg.kind, crate::parser::ast::ExprKind::Spread(_)))
    {
        return Err(CompileError::new(
            cx.span,
            "array_multisort() with a spread argument (...$args or ...[...]) is not supported yet; pass the arrays and flags as direct arguments",
        ));
    }
    for (index, arg) in cx.args.iter().enumerate() {
        let ty = cx.checker.infer_type(arg, cx.env)?;
        // A statically known hash cannot be sorted: the backend only moves packed payloads,
        // and letting the call through would fail at run time with a message that misdescribes
        // the value (it IS an array, just not an indexed one). Declared `array` storage and
        // dynamic Mixed cells still pass here and are validated against their runtime layout.
        if matches!(ty, PhpType::AssocArray { .. }) {
            return Err(CompileError::new(
                arg.span,
                "array_multisort() arguments must be indexed arrays",
            ));
        }
        let array_like = ty.is_php_array()
            || matches!(ty, PhpType::Array(_) | PhpType::Mixed);
        if index == 0 {
            if !array_like {
                // php-src flag-parses an integer first argument before refusing it (a flag with
                // no preceding array is "not already specified"), while any other non-array
                // fails the plain type check with the shorter message.
                let suffix = if matches!(ty, PhpType::Int) {
                    "must be an array or a sort flag that has not already been specified"
                } else {
                    "must be an array or a sort flag"
                };
                return Err(CompileError::new(
                    arg.span,
                    &format!("array_multisort(): Argument #1 ($array) {suffix}"),
                ));
            }
            continue;
        }
        if array_like {
            // Every array argument is by-reference in php-src: the sort mutates it in lockstep,
            // so the argument needs storage the backend can write back to. The registry's
            // by-reference lvalue check only covers the fixed first parameter, so later array
            // arguments are held to the same rule here.
            if !cx.checker.is_builtin_by_ref_argument_lvalue(arg) {
                let param_name = if index == 1 { "rest" } else { "arg" };
                return Err(CompileError::new(
                    arg.span,
                    &format!(
                        "array_multisort(): Argument #{} (${}) could not be passed by reference",
                        index + 1,
                        param_name
                    ),
                ));
            }
            continue;
        }
        if matches!(ty, PhpType::Int) {
            // An integer argument is a sort flag for the preceding array; the backend validates
            // its value against php-src's parse state machine.
            continue;
        }
        return Err(CompileError::new(
            arg.span,
            &format!(
                "array_multisort(): Argument #{} must be an array or a sort flag",
                index + 1
            ),
        ));
    }
    Ok(PhpType::Bool)
}
