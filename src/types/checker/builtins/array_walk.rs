//! Purpose:
//! Decides when `array_walk()` and `array_walk_recursive()` need their array in boxed storage,
//! because the callback can assign to the elements through its by-reference first parameter.
//!
//! Called from:
//! - `Checker::check_builtin()` for the by-reference receiver, before the call is inferred.
//! - The registry `check` hooks of both builtins, for the element type the callback sees.
//!
//! Key details:
//! - A callback can store any type into an element, so the receiver is treated like an argument
//!   for an `array &$a` parameter: the local becomes a boxed `array` from the call on.
//! - A callback the checker cannot resolve may take its value by reference, so it counts as
//!   writing, unless the array is aliased and cannot be boxed. A callback known to take its
//!   value by value keeps the typed array.
//! - The approved receiver is filed in `boxed_reference_promotion_sites`, where lowering reads it.

use crate::errors::CompileError;
use crate::parser::ast::{Expr, ExprKind};
use crate::span::Span;
use crate::types::{PhpType, TypeEnv};

use super::callables::callback_first_param_by_ref;
use super::super::stmt_check::promote_static_nested_write_root;
use super::super::Checker;

/// Files a walked element or property in `boxed_reference_promotion_sites`. It is no PHP
/// variable name, so it cannot approve boxing a local.
pub(crate) const WALKED_PLACE: &str = "#walked place";

impl Checker {
    /// Gives the array of a walk whose callback may write boxed storage from this call on.
    pub(crate) fn prepare_array_walk_receiver(
        &mut self,
        args: &[Expr],
        receiver: &Expr,
        can_widen_local: bool,
        span: Span,
        env: &TypeEnv,
    ) -> Result<(), CompileError> {
        let place = argument_place(receiver);
        let writes = array_walk_callback_writes(self, args, env);
        if writes == Some(false) {
            return Ok(());
        }
        let ExprKind::Variable(name) = &place.kind else {
            // Lowering stages the element or property in a boxed temporary and writes it back,
            // also when the callback throws.
            let actual = self.infer_type(place, env)?;
            if place.span.identifies_a_node() {
                if is_typed_array(&actual) {
                    self.widen_walked_place_root(place, &actual, span, env)?;
                }
                self.boxed_reference_promotion_sites
                    .entry((self.current_loop_storage_scope.clone(), place.span))
                    .or_default()
                    .insert(WALKED_PLACE.to_string());
            }
            return Ok(());
        };
        if writes.is_none() && self.local_has_ref_assign_alias(place) {
            // An aliased typed array cannot be boxed. Refusing it would also refuse a callback
            // that only reads, so an unknown callback keeps the typed walk here.
            return Ok(());
        }
        let array = PhpType::php_array();
        self.record_static_local_argument(place, Some(&array));
        if place.span.identifies_a_node() {
            self.boxed_reference_promotion_sites
                .entry((self.current_loop_storage_scope.clone(), place.span))
                .or_default()
                .insert(name.clone());
        }
        let actual = self.infer_type(place, env)?;
        if !is_typed_array(&actual) {
            return Ok(());
        }
        self.require_boxed_by_ref_storage(
            &array, &actual, place, env, can_widen_local, false, "array_walk() argument $array", false,
        )?;
        self.record_boxed_reference_output(place, &array, &actual, span, env, false)
    }

    /// Widens the variable or untyped property holding a walked element or property, so that
    /// it can store the boxed array written back after the call.
    fn widen_walked_place_root(
        &mut self,
        place: &Expr,
        actual: &PhpType,
        span: Span,
        env: &TypeEnv,
    ) -> Result<(), CompileError> {
        let mut root = place;
        while let ExprKind::ArrayAccess { array, .. } = &root.kind {
            root = array;
        }
        match &root.kind {
            ExprKind::Variable(_) => {
                self.record_static_local_argument(root, Some(&PhpType::php_array()));
                self.record_boxed_reference_output(place, &PhpType::Mixed, actual, span, env, false)
            }
            ExprKind::PropertyAccess { object, property } => {
                if let Some((class_name, true)) =
                    self.ref_property_slot_addressability(object, property, env)?
                {
                    self.reference_property_storage_widenings.insert((class_name, property.clone()));
                }
                Ok(())
            }
            ExprKind::StaticPropertyAccess { .. } => promote_static_nested_write_root(self, place, span),
            _ => Ok(()),
        }
    }
}

/// Returns the array type a walk callback is checked against: any PHP array when the callback
/// may write, because an earlier write can have changed what the elements hold.
pub(crate) fn array_walk_source_type(
    checker: &Checker,
    args: &[Expr],
    source: PhpType,
    env: &TypeEnv,
) -> PhpType {
    if is_typed_array(&source) && array_walk_callback_writes(checker, args, env) != Some(false) {
        PhpType::php_array()
    } else {
        source
    }
}

/// Returns whether `ty` is an array stored with one concrete element layout.
fn is_typed_array(ty: &PhpType) -> bool {
    matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. })
}

/// Returns the expression an argument passes, without its name or `@`.
fn argument_place(arg: &Expr) -> &Expr {
    let mut place = arg;
    while let ExprKind::NamedArg { value, .. } | ExprKind::ErrorSuppress(value) = &place.kind {
        place = value;
    }
    place
}

/// Returns whether the callback of a walk takes elements by reference, `None` when it is unknown.
fn array_walk_callback_writes(checker: &Checker, args: &[Expr], env: &TypeEnv) -> Option<bool> {
    let named = args.iter().find_map(|arg| match &arg.kind {
        ExprKind::NamedArg { name, value } if name == "callback" => Some(value.as_ref()),
        _ => None,
    });
    callback_first_param_by_ref(checker, named.or_else(|| args.get(1))?, env)
}
