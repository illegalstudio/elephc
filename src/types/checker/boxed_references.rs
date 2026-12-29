//! Purpose:
//! Types the locals whose shared reference is stored as a boxed value.
//!
//! Called from:
//! - `mixed_storage_scan`, which installs the names before a body is checked.
//! - `stmt_check::assignments::locals` and closure inference, where a store or a new reference
//!   changes what such a name is known to hold.
//!
//! Key details:
//! - `types::reference_groups` selects the names; EIR lowering boxes the same ones.
//! - A box that is known to hold an array keeps the type of a declared `array`, so array
//!   builtins and `array` returns still accept it. Everything else is `mixed`.
//! - A store through one name is a store to every name of the group.

use std::collections::HashMap;

use crate::parser::ast::Stmt;
use crate::types::reference_groups::{boxed_reference_locals, Incoming, KnownCallees};
use crate::types::{PhpType, TypeEnv};

use super::Checker;

/// Returns the type of a boxed reference holding a value of type `ty`.
fn boxed_type(ty: &PhpType) -> PhpType {
    if matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. }) || ty.is_php_array() {
        PhpType::php_array()
    } else {
        PhpType::Mixed
    }
}

impl Checker {
    /// Marks the locals of `body` that need boxed storage because a reference shares them.
    pub(super) fn mark_boxed_reference_locals(
        &mut self,
        body: &[Stmt],
        pre_bound_own_storage: &HashMap<String, PhpType>,
    ) {
        self.boxed_reference_locals = boxed_reference_locals(
            KnownCallees {
                function: &|name| {
                    let decl = self.fn_decls.get(name);
                    decl.map(|decl| (decl.ref_params.as_slice(), decl.param_types.as_slice())).or_else(|| {
                        let sig = self.functions.get(name)?;
                        Some((sig.ref_params.as_slice(), sig.param_type_exprs.as_slice()))
                    })
                },
                classes: &self.classes,
            },
            &|name| {
                if self.active_ref_params.contains(name) || self.name_is_seeded_program_storage(name) {
                    Incoming::Borrowed
                } else if self.local_parameter_names.contains(name) || pre_bound_own_storage.contains_key(name) {
                    Incoming::Owned
                } else {
                    Incoming::Unbound
                }
            },
            body,
        );
        self.mixed_storage_locals.extend(self.boxed_reference_locals.keys().cloned());
    }

    /// Widens the parameters and captures a body starts with to their boxed types.
    pub(super) fn widen_boxed_reference_entries(&self, env: &mut TypeEnv) {
        for name in self.boxed_reference_locals.keys() {
            self.share_boxed_reference_local(name, env);
        }
    }

    /// Returns the type `name` holds after a store of `ty`, or `None` when it is not a boxed
    /// reference local. Names that share the reference stop being known to hold an array when
    /// the stored value is not one.
    pub(super) fn store_boxed_reference_local(
        &self,
        name: &str,
        ty: &PhpType,
        env: &mut TypeEnv,
    ) -> Option<PhpType> {
        let local = self.boxed_reference_locals.get(name)?;
        let stored = if local.holds_other_values { PhpType::Mixed } else { boxed_type(ty) };
        if stored == PhpType::Mixed {
            for (other, shared) in &self.boxed_reference_locals {
                if shared.group == local.group {
                    if let Some(other) = env.get_mut(other) {
                        *other = PhpType::Mixed;
                    }
                }
            }
        }
        Some(stored)
    }

    /// Widens `name` before a reference to it is shared, and returns the type both names have.
    ///
    /// Returns `None` when it is not a boxed reference local or holds no value yet.
    pub(super) fn share_boxed_reference_local(&self, name: &str, env: &mut TypeEnv) -> Option<PhpType> {
        let local = self.boxed_reference_locals.get(name)?;
        let held = env.get_mut(name)?;
        *held = if local.holds_other_values { PhpType::Mixed } else { boxed_type(held) };
        Some(held.clone())
    }
}
