//! Purpose:
//! Types `static` locals from every store in the body, not from the initializer alone.
//!
//! Called from:
//! - `stmt_check::assignments::locals` (declaration, assignment, `??=`, list unpack).
//! - `stmt_check::foreach_bindings` (`foreach` targets).
//! - The body drivers that repeat a walk (`resolve_function_signature`, the method pass, the
//!   top-level pass).
//!
//! Key details:
//! - A static outlives the call: `static $n = 0; echo $n; $n = "s";` reads a string at the
//!   `echo` of the next call. The declaration is checked before the stores, so a store the
//!   initializer's type does not describe is recorded and the body walked again with the static
//!   typed `mixed` from its declaration, or `?array` when it holds only null and arrays:
//!   `mixed` does not satisfy a declared `array` or `?array` return.
//! - The record keeps the one type stored next to a null initializer, which is what
//!   `$cache ??= [...]` leaves in the static.
//! - A record only widens, at most twice, which bounds the repetition.
//! - EIR lowering reaches the same decision from the lowered stores
//!   (`ir_lower::static_local_storage`).

use crate::types::PhpType;

use super::Checker;

impl Checker {
    /// Records the initializer type of the static `name` and returns the type it is bound to.
    pub(crate) fn declare_static_local_type(&mut self, name: &str, init: PhpType) -> PhpType {
        let key = (self.current_loop_storage_scope.clone(), name.to_string());
        let declared = self.retyped_static_locals.get(&key).map(retyped_static_type);
        self.static_local_init_types.insert(key, init.clone());
        declared.unwrap_or(init)
    }

    /// Notes an `unset()` of the static `name`, whose later stores no longer widen it.
    ///
    /// PHP detaches the name there, so those stores make an ordinary local instead of reaching
    /// the static. The binding is not killable, so they must keep fitting its type.
    pub(crate) fn note_static_local_unset(&mut self, name: &str) {
        if self.active_statics.contains(name) {
            self.unset_static_locals
                .insert((self.current_loop_storage_scope.clone(), name.to_string()));
        }
    }

    /// Notes a store of `ty` into `name`. For a static local that this store or another one
    /// retypes, returns the type the local has after the store.
    pub(crate) fn note_static_local_store(&mut self, name: &str, ty: &PhpType) -> Option<PhpType> {
        if !self.active_statics.contains(name) {
            return None;
        }
        let key = (self.current_loop_storage_scope.clone(), name.to_string());
        if self.unset_static_locals.contains(&key) {
            return None;
        }
        let init = self.static_local_init_types.get(&key)?;
        let recorded = self.retyped_static_locals.get(&key);
        if recorded.is_none() && self.static_initializer_describes(init, ty) {
            return None;
        }
        let stored = stored_static_type(&self.strip_void_from_union(ty));
        let joined = match recorded {
            None if *init == PhpType::Void => stored,
            Some(recorded) if *recorded == stored || *ty == PhpType::Void => recorded.clone(),
            _ => PhpType::Mixed,
        };
        let declared = retyped_static_type(&joined);
        self.retyped_static_locals.insert(key, joined);
        // A store that certainly ran is the newest fact about the value, which a declared
        // `array` return needs. After a conditional one the static may still hold another value.
        let view_holds = self.local_conditional_depth == 0
            && (!matches!(ty, PhpType::Void | PhpType::Union(_)) || ty.is_php_array());
        Some(if view_holds { ty.clone() } else { declared })
    }

    /// Returns the type `name` has after a store of `ty`, which is `ty` unless `name` is a
    /// retyped static local.
    pub(crate) fn static_local_store_view(&mut self, name: &str, ty: PhpType) -> PhpType {
        self.note_static_local_store(name, &ty).unwrap_or(ty)
    }

    /// Returns the type `$name ??= <default>` leaves in a static local initialized to null.
    ///
    /// The static then holds the default or what an earlier call stored. When every store has
    /// one type, the result has that type; otherwise returns `None`.
    pub(crate) fn coalesced_static_local_type(
        &self,
        name: &str,
        default: &PhpType,
    ) -> Option<PhpType> {
        if !self.active_statics.contains(name) {
            return None;
        }
        let key = (self.current_loop_storage_scope.clone(), name.to_string());
        self.retyped_static_locals
            .get(&key)
            .filter(|recorded| **recorded != PhpType::Mixed && **recorded == stored_static_type(default))
            .cloned()
    }

    /// Returns whether a read typed `init` is still right once the static holds a `stored` value.
    fn static_initializer_describes(&self, init: &PhpType, stored: &PhpType) -> bool {
        let (init_repr, stored_repr) = (init.codegen_repr(), stored.codegen_repr());
        if init_repr == stored_repr || *stored == PhpType::Never {
            return true;
        }
        match (&init_repr, &stored_repr) {
            (PhpType::Mixed, _) => self.merged_assignment_type(init, stored).is_some(),
            // An empty-array static already has boxed storage, and its later array types are
            // merged like those of an ordinary local.
            (PhpType::Array(element), PhpType::Array(_) | PhpType::AssocArray { .. })
                if **element == PhpType::Never => true,
            (PhpType::Array(_), PhpType::Array(element)) if **element == PhpType::Never => true,
            // Raw words (pointers, buffers, packed records) have no boxed form to widen to.
            (PhpType::Pointer(_) | PhpType::Buffer(_) | PhpType::Packed(_), _)
            | (_, PhpType::Pointer(_) | PhpType::Buffer(_) | PhpType::Packed(_)) => true,
            _ => false,
        }
    }

    /// Counts the facts of `scope` and its closures that make its walk be repeated.
    pub(crate) fn rewalk_facts_within(&self, scope: &str) -> usize {
        self.promotable_view_denials_within(scope)
            + self
                .retyped_static_locals
                .iter()
                .filter(|((walked, _), _)| crate::types::loop_storage_scope_is_within(walked, scope))
                .map(|(_, ty)| widening_steps(ty))
                .sum::<usize>()
    }

    /// Counts the facts of every scope that make a walk be repeated.
    pub(crate) fn rewalk_facts(&self) -> usize {
        self.promotable_view_denied.len()
            + self.retyped_static_locals.values().map(widening_steps).sum::<usize>()
    }
}

/// Returns the type recorded for a value stored into a null-initialized static.
///
/// Element writes and later stores change an array's element type, so every array is recorded as
/// a plain PHP `array`.
fn stored_static_type(ty: &PhpType) -> PhpType {
    match ty {
        PhpType::Array(_) | PhpType::AssocArray { .. } => PhpType::php_array(),
        PhpType::Union(_) if !ty.is_php_array() => PhpType::Mixed,
        _ => ty.clone(),
    }
}

/// Returns the type a retyped static is declared with, given its recorded stored type.
///
/// `mixed` satisfies every declared return and parameter type except the array ones, so a static
/// holding null or an array is `?array` instead.
fn retyped_static_type(recorded: &PhpType) -> PhpType {
    if !recorded.is_php_array() {
        return PhpType::Mixed;
    }
    PhpType::Union(vec![
        PhpType::Array(Box::new(PhpType::Mixed)),
        PhpType::AssocArray { key: Box::new(PhpType::Mixed), value: Box::new(PhpType::Mixed) },
        PhpType::Void,
    ])
}

/// Returns how far a retyped static has widened, so each widening changes the re-walk count.
fn widening_steps(ty: &PhpType) -> usize {
    if *ty == PhpType::Mixed { 2 } else { 1 }
}
