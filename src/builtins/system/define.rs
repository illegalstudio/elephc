//! Purpose:
//! Home of the PHP `define` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - `check` registers a literal name's type in `checker.constants` as a compile-time side
//!   effect; a computed name goes to the run-time constant table instead.
//! - The hook calls `infer_type` on the value argument to obtain its type for registration.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::parser::ast::ExprKind;
use crate::types::PhpType;

builtin! {
    contract: "define",
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Define,
    ),
}

/// Validates that the first argument is a string literal and registers the constant.
///
/// Checks that `constant_name` is a `StringLiteral` expression (AOT requirement);
/// infers the type of `value`; and registers the constant's name→type mapping in
/// `checker.constants` so that subsequent `defined()` and `constant()` calls see it.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    let normalized = literal_define_arguments(cx.args);
    let args: &[crate::parser::ast::Expr] = normalized.as_deref().unwrap_or(cx.args);
    let name_str = match &args[0].kind {
        ExprKind::StringLiteral(s) => s.clone(),
        // A computed name lands in the run-time constant table (`crate::dynamic_define_prelude`),
        // which the lowering routes the call to; there is nothing to register at compile time.
        // Checking the call the lowering emits is also what resolves the table's signature: a
        // function no source calls is never resolved, and the lowering only routes to a resolved one.
        _ => {
            let table_call = crate::parser::ast::Expr::new(
                ExprKind::FunctionCall {
                    name: crate::names::Name::unqualified(
                        crate::dynamic_define_prelude::DYNAMIC_CONSTANTS_NAME,
                    ),
                    args: vec![
                        crate::parser::ast::Expr::new(
                            ExprKind::IntLiteral(crate::dynamic_define_prelude::OP_DEFINE),
                            cx.span,
                        ),
                        args[0].clone(),
                        args[1].clone(),
                    ],
                },
                cx.span,
            );
            cx.checker.infer_type(&table_call, cx.env)?;
            return Ok(PhpType::Bool);
        }
    };
    let ty = cx.checker.infer_type(&args[1], cx.env)?;
    cx.checker
        .runtime_define_names
        .insert(name_str.trim_start_matches('\\').to_string());
    // Defines of one name that disagree on the value's type share a boxed Mixed slot. So do
    // defines that disagree on the value: which one ran is a runtime fact, and a read must not be
    // folded to the first one.
    let key = name_str.trim_start_matches('\\');
    let disagrees = cx.checker.runtime_define_types.get(key).is_some_and(|recorded| *recorded != ty)
        || cx
            .checker
            .runtime_define_values
            .get(key)
            .is_some_and(|recorded| *recorded != args[1].kind);
    if disagrees {
        cx.checker
            .runtime_define_types
            .insert(name_str.trim_start_matches('\\').to_string(), PhpType::Mixed);
        cx.checker.constants.insert(name_str.clone(), PhpType::Mixed);
    } else {
        cx.checker
            .runtime_define_types
            .entry(name_str.trim_start_matches('\\').to_string())
            .or_insert_with(|| ty.clone());
    }
    cx.checker
        .runtime_define_values
        .entry(name_str.trim_start_matches('\\').to_string())
        .or_insert_with(|| args[1].kind.clone());
    cx.checker.constants.entry(name_str).or_insert(ty);
    Ok(PhpType::Bool)
}

/// Resolves a `define()` call whose arguments are literal unpacks or named arguments
/// (`define(...["X", 7])`, `define(...["constant_name" => "X", "value" => 7])`) to the plain
/// `[name, value]` pair php's compile-time expansion binds, or `None` when the call is
/// already plain or some argument is only known at run time.
pub(crate) fn literal_define_arguments(
    args: &[crate::parser::ast::Expr],
) -> Option<Vec<crate::parser::ast::Expr>> {
    if !args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_) | ExprKind::NamedArg { .. })) {
        return None;
    }
    let mut positional = Vec::new();
    let mut named: Vec<(String, crate::parser::ast::Expr)> = Vec::new();
    for arg in crate::types::call_args::expand_static_assoc_spread_args(args) {
        match &arg.kind {
            ExprKind::Spread(inner) => match &inner.kind {
                ExprKind::ArrayLiteral(items) => positional.extend(items.iter().cloned()),
                _ => return None,
            },
            ExprKind::NamedArg { name, value } => named.push((name.clone(), (**value).clone())),
            _ => positional.push(arg.clone()),
        }
    }
    let mut slots: [Option<crate::parser::ast::Expr>; 2] = [None, None];
    for (index, value) in positional.into_iter().enumerate() {
        *slots.get_mut(index)? = Some(value);
    }
    for (name, value) in named {
        let slot = match name.as_str() {
            "constant_name" => 0,
            "value" => 1,
            _ => return None,
        };
        if slots[slot].replace(value).is_some() {
            return None;
        }
    }
    let [Some(name), Some(value)] = slots else { return None };
    Some(vec![name, value])
}
