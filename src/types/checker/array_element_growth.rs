//! Purpose:
//! Widens a local's array type where the value put into it no longer fits the element type:
//! `array_push()`, the replacement of `array_splice()`, and rebinding to a boxed-element array.
//!
//! Called from:
//! - `Checker::infer_type_with_assignment_effects`, after a builtin call was inferred.
//! - `stmt_check::assignments::locals::merge_local_assignment_type`, for `$a = <array>`.
//!
//! Key details:
//! - EIR lowering converts the local to `array<mixed>` storage at exactly these writes. A type
//!   left at `array<int>` reaches the inferred return type, and callers then read the boxed
//!   slots as raw integers.
//! - The element rule is the one `$a[] = $value` uses, so both appends type a local alike.
//! - A list that started as `[]` keeps its unknown element type for `array_push()` and
//!   `array_splice()`: it never reaches a raw-element read.
//! - A declared `array<int> $a` keeps its contract: a value of another type is refused.

use crate::errors::CompileError;
use crate::names::php_symbol_key;
use crate::parser::ast::{Expr, ExprKind};
use crate::types::{PhpType, TypeEnv};

use super::Checker;

impl Checker {
    /// Widens the plain local a mutating builtin inserted values into.
    ///
    /// Other builtins, receivers that are not packed-array locals and calls that insert nothing
    /// leave `env` alone. Returns an error when the local's declaration forbids the value.
    pub(crate) fn widen_grown_array_receiver(
        &mut self,
        builtin_name: &str,
        args: &[Expr],
        env: &mut TypeEnv,
    ) -> Result<(), CompileError> {
        let push = match php_symbol_key(builtin_name.trim_start_matches('\\')).as_str() {
            "array_push" => true,
            "array_splice" => false,
            _ => return Ok(()),
        };
        let Some(receiver) = super::array_layout_changes::sort_receiver(args) else {
            return Ok(());
        };
        let Some(PhpType::Array(element)) = env.get(receiver).cloned() else {
            return Ok(());
        };
        let mut merged = element.as_ref().clone();
        // A list that started empty is read by its runtime layout. Typing it here would box the
        // integers a loop appends to it.
        if matches!(merged.codegen_repr(), PhpType::Mixed | PhpType::Never) {
            return Ok(());
        }
        let inserted = if push {
            args.iter().skip(1).collect::<Vec<_>>()
        } else {
            splice_replacement(args).into_iter().collect()
        };
        for value in inserted {
            let inserted_ty = if push {
                let (_, ty) = self.infer_runtime_iterated_call_arg_types(value, env)?;
                self.element_storage_type(value, ty)
            } else {
                let ty = self.infer_type(value, env)?;
                match splice_element_type(ty) {
                    Some(ty) => ty,
                    None => continue,
                }
            };
            if inserted_ty == PhpType::Never || inserted_ty == merged {
                continue;
            }
            let widened = self
                .merge_array_element_type(&merged, &inserted_ty)
                .unwrap_or(PhpType::Mixed);
            if widened.codegen_repr() != merged.codegen_repr() {
                if let Some(declared) = self.typed_local_names.get(receiver) {
                    // Integer arithmetic keeps the declared `int` element, as `$a[] =` does.
                    if self.appended_value_is_integer_arithmetic(value) {
                        continue;
                    }
                    return Err(CompileError::new(
                        value.span,
                        &format!("cannot store {inserted_ty} into ${receiver} declared as {declared}"),
                    ));
                }
            }
            merged = widened;
        }
        if merged != *element {
            let widened = PhpType::Array(Box::new(merged));
            self.record_local_storage_effect(receiver, &widened);
            env.insert(receiver.to_string(), widened);
        }
        Ok(())
    }

    /// Returns the type `$name = <value>` leaves in a local typed as an array of raw elements,
    /// when the assigned array has boxed elements.
    ///
    /// Compatibility alone keeps the old type here, because an `array<int>` contract accepts an
    /// `array<mixed>` value. A declared local keeps its declaration and refuses the value.
    pub(crate) fn boxed_element_rebinding(
        &self,
        name: &str,
        existing: &PhpType,
        assigned: &PhpType,
        span: crate::span::Span,
    ) -> Result<Option<PhpType>, CompileError> {
        if !boxes_array_elements(existing, assigned) {
            return Ok(None);
        }
        if let Some(declared) = self.typed_local_names.get(name) {
            if boxes_array_elements(declared, assigned) {
                return Err(CompileError::new(
                    span,
                    &format!("cannot store {assigned} into ${name} declared as {declared}"),
                ));
            }
        }
        Ok(Some(assigned.clone()))
    }
}

/// Reports whether `assigned` is the same kind of array as `existing` with boxed values where
/// `existing` has raw ones, at any nesting depth.
pub(super) fn boxes_array_elements(existing: &PhpType, assigned: &PhpType) -> bool {
    let (old, new) = match (existing, assigned) {
        (PhpType::Array(old), PhpType::Array(new)) => (old, new),
        (PhpType::AssocArray { value: old, .. }, PhpType::AssocArray { value: new, .. }) => (old, new),
        _ => return false,
    };
    let raw = !matches!(old.codegen_repr(), PhpType::Mixed | PhpType::Never | PhpType::Void);
    raw && (new.codegen_repr() == PhpType::Mixed || boxes_array_elements(old, new))
}

/// Returns the `$replacement` argument of an `array_splice()` call.
///
/// A replacement hidden in a spread is returned as the spread itself.
fn splice_replacement(args: &[Expr]) -> Option<&Expr> {
    let named = args.iter().find_map(|arg| match &arg.kind {
        ExprKind::NamedArg { name, value }
            if name.trim_start_matches('$').eq_ignore_ascii_case("replacement") =>
        {
            Some(value.as_ref())
        }
        _ => None,
    });
    named
        .or_else(|| args.iter().find(|arg| matches!(arg.kind, ExprKind::Spread(_))))
        .or_else(|| args.get(3).filter(|arg| !matches!(arg.kind, ExprKind::NamedArg { .. })))
}

/// Returns the element type a splice replacement of type `ty` inserts, or `None` for nothing.
fn splice_element_type(ty: PhpType) -> Option<PhpType> {
    match ty {
        PhpType::Void => None,
        PhpType::Array(element) => Some(*element),
        PhpType::AssocArray { value, .. } => Some(*value),
        PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool | PhpType::False => Some(ty),
        _ => Some(PhpType::Mixed),
    }
}
