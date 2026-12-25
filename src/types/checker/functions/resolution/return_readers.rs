//! Purpose:
//! Keeps the signatures of functions that forward another function's result in step with it.
//!
//! Called from:
//! - `crate::types::checker::functions::resolution::{call, specialization, signature}`.
//! - `crate::types::checker::driver`, after the method pass settled inferred method returns.
//!
//! Key details:
//! - A later call can re-specialize a function and change its inferred return type. A caller that
//!   was checked before it would keep the old type, so `function one() { return pack(1); }` would
//!   describe a boxed array as `array<int>` and its own callers would read cells as integers.
//! - A body that is still being walked cannot be walked again under itself. It is marked, and
//!   `resolve_function_signature` repeats its walk.
//! - Function bodies are walked before the method pass infers undeclared method returns and
//!   unifies override families, so a function that reads such a result is walked again after it.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::errors::{CompileError, CompileErrorKind};
use crate::types::checker::stmt_check::boxed_write_widens_scalar_slot;
use crate::types::PhpType;

use super::super::super::Checker;

/// Walks one propagation may spend on a function. Parameter types only widen, but mutually
/// recursive functions could otherwise keep changing each other's inferred return.
const MAX_READER_WALKS: usize = 8;

/// Methods PHP calls for syntax that does not name them, so no reader is recorded under them.
const IMPLICIT_METHODS: [&str; 7] =
    ["__get", "__call", "__callstatic", "__invoke", "offsetget", "current", "key"];

/// Return types of undeclared methods, keyed by class, method and whether it is static.
pub(in crate::types::checker) type InferredMethodReturns = HashMap<(String, String, bool), PhpType>;

impl Checker {
    /// Records that the function whose body is being walked reads the result of `callee`.
    pub(super) fn record_return_reader(&mut self, callee: &str) {
        let Some(reader) = self.current_function.clone() else {
            return;
        };
        if reader != callee {
            self.function_return_readers.entry(callee.to_string()).or_default().insert(reader);
        }
    }

    /// Records that the function whose body is being walked reads the result of a method named
    /// `method_key`, on whatever class the receiver selects.
    pub(in crate::types::checker) fn record_method_return_reader(&mut self, method_key: &str) {
        let Some(reader) = self.current_function.as_ref() else {
            return;
        };
        let readers = self.method_return_readers.entry(method_key.to_string()).or_default();
        if !readers.contains(reader) {
            readers.insert(reader.clone());
        }
    }

    /// Returns the current return type of every method that declares none.
    pub(in crate::types::checker) fn inferred_method_returns(&self) -> InferredMethodReturns {
        let mut returns = InferredMethodReturns::new();
        for (class_name, info) in &self.classes {
            for (is_static, methods) in [(false, &info.methods), (true, &info.static_methods)] {
                for (method_key, sig) in methods {
                    if !sig.declared_return {
                        returns.insert(
                            (class_name.clone(), method_key.clone(), is_static),
                            sig.return_type.clone(),
                        );
                    }
                }
            }
        }
        returns
    }

    /// Returns the untyped properties whose slot holds an unboxed scalar, `T` or `?T`, keyed by
    /// class, property and whether it is static. A write can still widen such a slot to `mixed`.
    pub(in crate::types::checker) fn unboxed_scalar_properties(
        &self,
    ) -> BTreeSet<(String, String, bool)> {
        let mut unboxed = BTreeSet::new();
        for (class_name, info) in &self.classes {
            for (is_static, properties) in [(false, &info.properties), (true, &info.static_properties)] {
                for (property, ty) in properties {
                    if boxed_write_widens_scalar_slot(ty, &PhpType::Mixed) {
                        unboxed.insert((class_name.clone(), property.clone(), is_static));
                    }
                }
            }
        }
        unboxed
    }

    /// Walks again every function that read a method result whose inferred type is no longer the
    /// one in `previous`, or every completed function when `property_boxed` says a property one
    /// of them may have read as a scalar is now boxed.
    ///
    /// The walk that ran before the method pass read a provisional return: `return $o->n();`
    /// recorded `int` for a family the pass then boxed as `mixed`, and lowering cast every
    /// override's result to `int`. A body that no longer checks keeps its signature, with an
    /// undeclared by-value return widened to `mixed`, which holds whatever the method returns.
    /// Its storage mismatches go to `errors`, keyed by function, until a later walk clears them: a
    /// declared `array<int>` cannot hold the boxed elements the body now builds. Other errors are
    /// dropped, since an inferred return can be narrower than the method's results: `string|null`
    /// for one that also returns `int`, whose result the body may well decrement.
    pub(in crate::types::checker) fn refresh_readers_of_changed_methods(
        &mut self,
        previous: &InferredMethodReturns,
        property_boxed: bool,
        errors: &mut BTreeMap<String, CompileError>,
    ) {
        let changed: BTreeSet<String> = self
            .inferred_method_returns()
            .into_iter()
            .filter(|(key, return_type)| previous.get(key) != Some(return_type))
            .map(|((_, method_key, _), _)| method_key)
            .collect();
        // Property reads, indexing, casts and object calls reach these without naming them.
        let readers: BTreeSet<String> = if property_boxed
            || changed.iter().any(|key| IMPLICIT_METHODS.contains(&key.as_str()))
        {
            self.completed_function_signatures.iter().cloned().collect()
        } else {
            changed
                .iter()
                .filter_map(|key| self.method_return_readers.get(key))
                .flatten()
                .cloned()
                .collect()
        };
        for reader in readers {
            if !self.completed_function_signatures.contains(&reader) {
                continue;
            }
            let (Some(decl), Some(sig)) =
                (self.fn_decls.get(&reader).cloned(), self.functions.get(&reader).cloned())
            else {
                continue;
            };
            let result = self
                .resolve_function_signature(&reader, &decl, sig.params.clone())
                .and_then(|_| self.refresh_readers_of_changed_return(&reader, &sig.return_type));
            errors.remove(&reader);
            if let (false, Err(error)) =
                (self.completed_function_signatures.contains(&reader), result)
            {
                let mismatches: Vec<_> = error
                    .flatten()
                    .into_iter()
                    .filter(|error| error.kind == CompileErrorKind::StorageMismatch)
                    .collect();
                if !mismatches.is_empty() {
                    errors.insert(reader.clone(), CompileError::from_many(mismatches));
                }
                self.failed_function_body_errors.remove(&reader);
                let mut widened = sig;
                if !widened.declared_return && !widened.by_ref_return {
                    widened.return_type = PhpType::Mixed;
                }
                self.publish_function_signature(reader.clone(), widened);
                self.completed_function_signatures.insert(reader.clone());
            }
            self.republish_groups_of_variant(&reader);
        }
    }

    /// Walks the callers of `name` again, transitively, when its return type is no longer
    /// `previous`.
    pub(super) fn refresh_readers_of_changed_return(
        &mut self,
        name: &str,
        previous: &PhpType,
    ) -> Result<(), CompileError> {
        if !self.functions.get(name).is_some_and(|sig| sig.return_type != *previous) {
            return Ok(());
        }
        let mut walks: HashMap<String, usize> = HashMap::new();
        let mut changed = vec![name.to_string()];
        while let Some(callee) = changed.pop() {
            let readers = self.function_return_readers.get(&callee).cloned().unwrap_or_default();
            for reader in readers {
                if self.resolving_functions.contains(&reader) {
                    self.stale_in_flight_return_readers.insert(reader);
                    continue;
                }
                if !self.completed_function_signatures.contains(&reader) {
                    continue;
                }
                let (Some(decl), Some(sig)) =
                    (self.fn_decls.get(&reader).cloned(), self.functions.get(&reader).cloned())
                else {
                    continue;
                };
                let spent = walks.entry(reader.clone()).or_default();
                if *spent == MAX_READER_WALKS {
                    continue;
                }
                *spent += 1;
                let refreshed = self.resolve_function_signature(&reader, &decl, sig.params)?;
                if refreshed != sig.return_type {
                    changed.extend(self.republish_groups_of_variant(&reader));
                    changed.push(reader);
                }
            }
        }
        Ok(())
    }

    /// Copies the signature of a refreshed include variant to the groups it belongs to, once all
    /// their variants agree on it, and returns those groups.
    fn republish_groups_of_variant(&mut self, variant: &str) -> Vec<String> {
        let Some(sig) = self.functions.get(variant).cloned() else {
            return Vec::new();
        };
        let mut groups: Vec<String> = self
            .function_variant_groups
            .iter()
            .filter(|(group, variants)| {
                self.functions.contains_key(*group)
                    && variants.iter().any(|name| name == variant)
                    && variants.iter().all(|name| self.functions.get(name) == Some(&sig))
            })
            .map(|(group, _)| group.clone())
            .collect();
        groups.sort();
        for group in &groups {
            self.publish_function_signature(group.clone(), sig.clone());
        }
        groups
    }
}
