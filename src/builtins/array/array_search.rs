//! Purpose:
//! Home of the PHP `array_search` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - A `mixed` haystack or a union with an array member is checked at run time.
//!   The boxed scan raises a `TypeError` for a non-array payload.
//! - The full PHP signature is `array_search(mixed $needle, array $haystack, bool $strict = false)`
//!   (min=2, max=3) and is enforced verbatim: no `max_args` override narrows it. `strict`
//!   works positionally and as a named argument, and is honoured by `lower_array_search`.
//! - `strict` does not change the result type: PHP still returns the found key or `false`.

use crate::builtins::semantics::{
    runtime_fn_semantics, BuiltinEffects, BuiltinSemanticInput, BuiltinSemantics,
};
use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::ir::{Effects, RuntimeFnId};
use crate::types::checker::builtins::arrays::boxed_value_may_hold_array;
use crate::types::PhpType;

builtin! {
    contract: "array_search",
    check: check,
    semantics: BuiltinSemantics {
        effects: BuiltinEffects::Shared(effects),
        ..runtime_fn_semantics(RuntimeFnId::ArraySearch)
    },
}

/// Keep the runtime haystack check even when the search result is unused.
fn effects(input: &BuiltinSemanticInput<'_>) -> Effects {
    let base = RuntimeFnId::ArraySearch.effects();
    match input.arg_types.get(1) {
        Some(ty) if !ty.is_php_array() && boxed_value_may_hold_array(ty) => base | Effects::MAY_THROW,
        _ => base,
    }
}

/// Checks that the haystack can be an array and returns its key type unioned with `false`.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    cx.checker.infer_type(&cx.args[0], cx.env)?;
    let arr_ty = cx.checker.infer_type(&cx.args[1], cx.env)?;
    // The boxed scan can return either integer or string keys.
    if arr_ty.is_php_array() || boxed_value_may_hold_array(&arr_ty) {
        return Ok(cx.checker.normalize_union_type(vec![
            PhpType::Int,
            PhpType::Str,
            PhpType::False,
        ]));
    }
    if !matches!(arr_ty, PhpType::Array(_) | PhpType::AssocArray { .. }) {
        return Err(CompileError::new(
            cx.span,
            "array_search() second argument must be array",
        ));
    }
    match arr_ty {
        PhpType::AssocArray { key, .. } => {
            Ok(cx.checker.normalize_union_type(vec![*key, PhpType::False]))
        }
        _ => Ok(PhpType::Union(vec![PhpType::Int, PhpType::False])),
    }
}
