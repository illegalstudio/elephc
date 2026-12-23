//! Purpose:
//! Keeps the signatures of functions that forward another function's result in step with it.
//!
//! Called from:
//! - `crate::types::checker::functions::resolution::{call, specialization, signature}`.
//! - `crate::types::checker::driver::functions` for include variant groups.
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
//! - Include variants may infer different returns, which `unify_variant_signatures` joins. A
//!   refreshed variant loses that join, so its group is joined again once every reader settled:
//!   callers read the group's return type, whichever variant runs.

use std::collections::{BTreeSet, HashMap};

use crate::errors::CompileError;
use crate::span::Span;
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
        let mut unjoined: BTreeSet<String> = BTreeSet::new();
        loop {
            let Some(readers) = pending.pop() else {
                let Some(group) = unjoined.pop_first() else { break };
                if self.rejoin_variant_group(&group) {
                    pending.push(self.return_readers_of(&group));
                }
                continue;
            };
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
                unjoined.extend(self.published_groups_of_variant(&reader));
                if refreshed != sig.return_type {
                    pending.push(self.return_readers_of(&reader));
                }
            }
        }
        self.require_rewalked_variants_agree(&walks)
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

    /// Returns the include groups with a published signature that `variant` belongs to.
    fn published_groups_of_variant(&self, variant: &str) -> Vec<String> {
        self.function_variant_groups
            .iter()
            .filter(|(group, variants)| {
                self.functions.contains_key(*group) && variants.iter().any(|name| name == variant)
            })
            .map(|(group, _)| group.clone())
            .collect()
    }

    /// Publishes the joined signature of a group's refreshed variants, and reports whether the
    /// group's return type changed.
    ///
    /// Variants that disagree on more than their inferred return keep the published signature:
    /// the call that resolves the whole group reports them.
    fn rejoin_variant_group(&mut self, group: &str) -> bool {
        let Some(variants) = self.function_variant_groups.get(group).cloned() else {
            return false;
        };
        let Ok(joined) = self.unify_variant_signatures(group, &variants, Span::dummy()) else {
            return false;
        };
        let changed = self
            .functions
            .get(group)
            .is_some_and(|published| published.return_type != joined.return_type);
        self.publish_function_signature(group.to_string(), joined);
        changed
    }
}
