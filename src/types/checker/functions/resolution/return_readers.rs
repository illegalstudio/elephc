//! Purpose:
//! Keeps the signatures of functions that forward another function's result in step with it.
//!
//! Called from:
//! - `crate::types::checker::functions::resolution::{call, specialization, signature}`.
//! - `crate::types::checker::driver::functions` for include variant groups.
//! - `crate::types::checker::storage_readers` for functions that read widened class storage.
//!
//! Key details:
//! - A later call can re-specialize a function and change its inferred return type. A caller that
//!   was checked before it would keep the old type, so `function one() { return pack(1); }` would
//!   describe a boxed array as `array<int>` and its own callers would read cells as integers.
//! - A function called while its own signature is incomplete answers with a provisional return
//!   type (mutual recursion between hint-less functions). Those readers are recorded apart and
//!   walked again once the signature completes with another type.
//! - A body that is still being walked cannot be walked again under itself. It is marked, and
//!   `resolve_function_signature` repeats its walk.

use std::collections::{BTreeSet, HashMap};

use crate::errors::CompileError;
use crate::types::PhpType;

use super::super::super::Checker;

/// Walks one propagation may spend on a function. Parameter types only widen, but mutually
/// recursive functions could otherwise keep changing each other's inferred return.
const MAX_READER_WALKS: usize = 8;

impl Checker {
    /// Records that the function whose body is being walked reads the result of `callee`, and
    /// whether the return type it reads is still the provisional one.
    pub(super) fn record_return_reader(&mut self, callee: &str) {
        let Some(reader) = self.current_function.clone() else {
            return;
        };
        if reader != callee {
            if self.functions.contains_key(callee)
                && !self.completed_function_signatures.contains(callee)
            {
                self.placeholder_return_readers
                    .entry(callee.to_string())
                    .or_default()
                    .insert(reader.clone());
            }
            self.function_return_readers.entry(callee.to_string()).or_default().insert(reader);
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
        self.rewalk_return_readers(self.return_readers_of(name))
    }

    /// Walks again, transitively, the functions that read the provisional return type
    /// `placeholder` of `name`, now that its signature is complete, when the two types differ.
    ///
    /// Only the recorded placeholder readers start the propagation: the caller whose call
    /// triggered this resolution has not read a type yet.
    pub(in crate::types::checker) fn refresh_readers_of_placeholder_return(
        &mut self,
        name: &str,
        placeholder: &PhpType,
    ) -> Result<(), CompileError> {
        let Some(readers) = self.placeholder_return_readers.remove(name) else {
            return Ok(());
        };
        if !self.functions.get(name).is_some_and(|sig| sig.return_type != *placeholder) {
            return Ok(());
        }
        self.rewalk_return_readers(readers)
    }

    /// Returns the functions recorded as reading the result of `callee`.
    fn return_readers_of(&self, callee: &str) -> BTreeSet<String> {
        self.function_return_readers.get(callee).cloned().unwrap_or_default()
    }

    /// Walks `readers` again, then the readers of every function whose return type changed,
    /// spending at most `MAX_READER_WALKS` walks on each function.
    fn rewalk_return_readers(&mut self, readers: BTreeSet<String>) -> Result<(), CompileError> {
        let mut walks: HashMap<String, usize> = HashMap::new();
        let mut pending = vec![readers];
        while let Some(readers) = pending.pop() {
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
                    for group in self.republish_groups_of_variant(&reader) {
                        pending.push(self.return_readers_of(&group));
                    }
                    pending.push(self.return_readers_of(&reader));
                }
            }
        }
        self.require_rewalked_variants_agree(&walks)
    }

    /// Walks `stale` functions again from their stored parameter types, then the readers of every
    /// function whose return type changed, and returns whether any return did.
    ///
    /// Unlike `rewalk_return_readers`, a failed walk restores the previous signature: these
    /// functions already checked, and a store elsewhere must not refuse them.
    pub(in crate::types::checker) fn refresh_function_signatures(
        &mut self,
        stale: BTreeSet<String>,
    ) -> Result<bool, CompileError> {
        let mut walks: HashMap<String, usize> = HashMap::new();
        let mut returns_changed = false;
        let mut pending = vec![stale];
        while let Some(names) = pending.pop() {
            for name in names {
                if !self.completed_function_signatures.contains(&name) {
                    continue;
                }
                let (Some(decl), Some(sig)) =
                    (self.fn_decls.get(&name).cloned(), self.functions.get(&name).cloned())
                else {
                    continue;
                };
                let spent = walks.entry(name.clone()).or_default();
                if *spent == MAX_READER_WALKS {
                    continue;
                }
                *spent += 1;
                let previous = sig.return_type.clone();
                match self.resolve_function_signature(&name, &decl, sig.params.clone()) {
                    Ok(refreshed) if refreshed != previous => {
                        returns_changed = true;
                        for group in self.republish_groups_of_variant(&name) {
                            pending.push(self.return_readers_of(&group));
                        }
                        pending.push(self.return_readers_of(&name));
                    }
                    Ok(_) => {}
                    Err(_) => {
                        self.failed_function_body_errors.remove(&name);
                        self.publish_function_signature(name.clone(), sig);
                        self.completed_function_signatures.insert(name);
                    }
                }
            }
        }
        self.require_rewalked_variants_agree(&walks)?;
        Ok(returns_changed)
    }

    /// Refuses a completed include group whose variants no longer share one signature after the
    /// walks in `walks`.
    ///
    /// The group keeps the signature its variants had when it completed, so callers would read
    /// the result of a variant that now returns another type in the wrong representation.
    fn require_rewalked_variants_agree(
        &self,
        walks: &HashMap<String, usize>,
    ) -> Result<(), CompileError> {
        let mut groups: Vec<_> = self
            .function_variant_groups
            .iter()
            .filter(|(group, variants)| {
                self.completed_function_signatures.contains(*group)
                    && variants.iter().any(|name| walks.contains_key(name))
                    && variants.iter().all(|name| self.completed_function_signatures.contains(name))
            })
            .collect();
        groups.sort();
        for (group, variants) in groups {
            let first = variants.first().and_then(|name| self.functions.get(name));
            if let Some(variant) = variants.iter().find(|name| self.functions.get(*name) != first) {
                let span = self
                    .fn_decls
                    .get(variant)
                    .map_or(crate::span::Span::dummy(), |decl| decl.span);
                return Err(CompileError::new(
                    span,
                    &format!("Function variants for '{}' must have identical signatures", group),
                ));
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
