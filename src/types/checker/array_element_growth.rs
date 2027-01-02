//! Purpose:
//! Types an indexed array after a builtin inserted values into it by reference, and decides what
//! an array callback may assume about the elements it receives.
//!
//! Called from:
//! - `Checker::infer_type_with_assignment_effects`, after an `array_push()` or `array_splice()`.
//! - `crate::ir_lower::expr::array_splice`, for the shared replacement rule.
//! - The array-callback builtins under `src/builtins/array/`, for their callback hints.
//!
//! Key details:
//! - Lowering re-boxes the receiver local as `array<mixed>` when an inserted value does not fit its
//!   element slot. The checker must widen the local at the same call: a later `usort()` types its
//!   comparator's parameters from the checked element type, and a comparator typed `int` reads a
//!   boxed string as `0`.
//! - `splice_replacement_keeps_storage()` is the one rule for `$replacement`, so the checked type
//!   and the storage lowering chooses cannot disagree.
//! - A program global or by-reference captured array can be rewritten by code this body does not
//!   see, so its checked element type is not a promise a callback parameter may rely on.

use crate::names::php_symbol_key;
use crate::parser::ast::{Expr, ExprKind};
use crate::types::{PhpType, TypeEnv};

use super::Checker;

/// Reports whether `array_splice()` can insert `replacement` without re-boxing an
/// `array<element>` receiver.
///
/// An omitted, `null` or empty replacement inserts nothing. An array of the receiver's own element
/// type is copied verbatim, and a bare scalar of that type is a one-element insertion. Anything
/// else needs `array<mixed>` storage. A boxed (`mixed`) replacement never fits a typed receiver:
/// its cells can hold a string, `null` or float that an integer slot would silently turn into `0`.
pub(crate) fn splice_replacement_keeps_storage(element: &PhpType, replacement: &PhpType) -> bool {
    // `Never` is stored as `Void`, so an empty array is told from a list of `null` first.
    if matches!(replacement, PhpType::Array(inner) if **inner == PhpType::Never) {
        return true;
    }
    let element = element.codegen_repr();
    match replacement.codegen_repr() {
        PhpType::Void | PhpType::Never => true,
        PhpType::Array(inner) => inner.codegen_repr() == element,
        scalar => scalar == element,
    }
}

impl Checker {
    /// Widens the receiver of an `array_push()` or `array_splice()` to hold the inserted values.
    ///
    /// Only an array in a plain variable is retyped: an indexed one, or an int-keyed hash that
    /// `array_splice()` renumbers. Properties and declared `array` values already have storage for
    /// any element, and any other associative receiver has its own entry-type contract.
    pub(crate) fn apply_array_element_growth(
        &mut self,
        builtin_name: &str,
        args: &[Expr],
        env: &mut TypeEnv,
    ) {
        let key = php_symbol_key(builtin_name.trim_start_matches('\\'));
        if !matches!(key.as_str(), "array_push" | "array_splice") {
            return;
        }
        let Some(ExprKind::Variable(name)) = call_argument(args, 0, "array").map(|arg| &arg.kind)
        else {
            return;
        };
        let widened = match env.get(name).cloned() {
            Some(PhpType::Array(element)) => {
                let widened = if key == "array_push" {
                    self.pushed_element_type(name, &element, &args[1..], env)
                } else {
                    self.spliced_element_type(&element, args, env)
                };
                if widened == *element {
                    return;
                }
                PhpType::Array(Box::new(widened))
            }
            // A splice runs on the packed values of an int-keyed hash that keeps its layout.
            Some(PhpType::AssocArray { key: hash_key, value })
                if key == "array_splice" && *hash_key == PhpType::Int =>
            {
                let widened = self.spliced_element_type(&value, args, env);
                if widened == *value {
                    return;
                }
                PhpType::AssocArray { key: hash_key, value: Box::new(widened) }
            }
            _ => return,
        };
        self.record_local_storage_effect(name, &widened);
        env.insert(name.clone(), widened);
    }

    /// Joins the element type with every value `array_push()` appends, as `$array[] = $value` does.
    fn pushed_element_type(
        &mut self,
        name: &str,
        element: &PhpType,
        values: &[Expr],
        env: &TypeEnv,
    ) -> PhpType {
        let mut joined = element.clone();
        for value in values {
            // A declared `array<int>` keeps its element: the append converts integer arithmetic.
            if self.is_declared_int_array_local(name, &PhpType::Array(Box::new(joined.clone())))
                && self.appended_value_is_integer_arithmetic(value)
            {
                continue;
            }
            let incoming = if let ExprKind::Spread(source) = &value.kind {
                match self.infer_runtime_iterated_call_arg_types(value, env) {
                    Ok(_) if self.boxed_volatile_element_source(source).is_some() => PhpType::Mixed,
                    Ok((_, spread_element)) => spread_element,
                    Err(_) => PhpType::Mixed,
                }
            } else {
                match self.infer_type(value, env) {
                    // `$i++` types a `for` counter `int|float`, but one that starts at 0 and steps
                    // by 1 never reaches the overflow, and lowering appends the plain integer.
                    Ok(ty) if ty.is_int_float_union() && self.is_packed_loop_counter(value) => {
                        PhpType::Int
                    }
                    Ok(ty) => self.element_storage_type(value, ty),
                    Err(_) => PhpType::Mixed,
                }
            };
            joined = self.merge_array_element_type(&joined, &incoming).unwrap_or(PhpType::Mixed);
        }
        joined
    }

    /// Reports whether `value` reads the counter of the enclosing `for ($i = 0; …; $i++)`.
    fn is_packed_loop_counter(&self, value: &Expr) -> bool {
        let ExprKind::Variable(name) = &value.kind else {
            return false;
        };
        self.packed_loop_counter.as_ref().is_some_and(|counter| counter.name == *name)
    }

    /// Returns the element type an `array_splice()` leaves, given its `$replacement`.
    fn spliced_element_type(&mut self, element: &PhpType, args: &[Expr], env: &TypeEnv) -> PhpType {
        let Some(replacement) = call_argument(args, 3, "replacement") else {
            return element.clone();
        };
        let boxed = self.boxed_volatile_element_source(replacement).is_some();
        let keeps = !boxed
            && self
                .infer_type(replacement, env)
                .is_ok_and(|ty| splice_replacement_keeps_storage(element, &ty));
        if keeps { element.clone() } else { PhpType::Mixed }
    }

    /// Returns the array type a callback's contextual parameter types may be derived from.
    ///
    /// A concrete array in a boxed cell other code can replace (`global $k`, a by-reference
    /// capture) may hold other elements, or another layout, by the time the callback runs.
    /// An array of objects keeps its class, as `Checker::element_storage_type` does.
    pub(crate) fn callback_source_type(&self, source: &Expr, ty: &PhpType) -> PhpType {
        let source = match &source.kind {
            ExprKind::NamedArg { value, .. } => value.as_ref(),
            _ => source,
        };
        let element = match ty {
            PhpType::Array(element) => element,
            PhpType::AssocArray { value, .. } => value,
            _ => return ty.clone(),
        };
        if matches!(element.as_ref(), PhpType::Object(_))
            || self.boxed_volatile_element_source(source).is_none()
        {
            return ty.clone();
        }
        PhpType::Mixed
    }
}

/// Returns the argument bound to parameter `index`, written positionally or by `name`.
///
/// A spread before the parameter hides which argument reaches it, so the lookup gives up there.
pub(super) fn call_argument<'a>(args: &'a [Expr], index: usize, name: &str) -> Option<&'a Expr> {
    for (position, arg) in args.iter().enumerate() {
        match &arg.kind {
            ExprKind::Spread(_) => return None,
            ExprKind::NamedArg { name: written, value } => {
                if written.trim_start_matches('$') == name {
                    return Some(value);
                }
            }
            _ if position == index => return Some(arg),
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds an indexed array type.
    fn list(element: PhpType) -> PhpType {
        PhpType::Array(Box::new(element))
    }

    /// Verifies which replacements an integer receiver stores without being re-boxed.
    #[test]
    fn splice_replacement_rule_only_keeps_matching_payloads() {
        for kept in [PhpType::Void, PhpType::Int, list(PhpType::Never), list(PhpType::Int)] {
            assert!(splice_replacement_keeps_storage(&PhpType::Int, &kept), "{kept:?}");
        }
        for widened in [
            PhpType::Str,
            PhpType::Mixed,
            PhpType::php_array(),
            list(PhpType::Str),
            list(PhpType::Void),
            list(PhpType::Mixed),
        ] {
            assert!(!splice_replacement_keeps_storage(&PhpType::Int, &widened), "{widened:?}");
        }
        assert!(splice_replacement_keeps_storage(&PhpType::Mixed, &list(PhpType::Mixed)));
    }
}
