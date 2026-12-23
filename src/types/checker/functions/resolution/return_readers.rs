//! Purpose:
//! Keeps the signatures of functions that forward another function's result in step with it.
//!
//! Called from:
//! - `crate::types::checker::functions::resolution::{call, specialization, signature}`.
//!
//! Key details:
//! - A later call can re-specialize a function and change its inferred return type. A caller that
//!   was checked before it would keep the old type, so `function one() { return pack(1); }` would
//!   describe a boxed array as `array<int>` and its own callers would read cells as integers.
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
    /// Records that the function whose body is being walked reads the result of `callee`.
    pub(super) fn record_return_reader(&mut self, callee: &str) {
        let Some(reader) = self.current_function.clone() else {
            return;
        };
        if reader != callee {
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
        let mut walks: HashMap<String, usize> = HashMap::new();
        let mut changed = vec![name.to_string()];
        let mut unjoined: BTreeSet<String> = BTreeSet::new();
        loop {
            let Some(callee) = changed.pop() else {
                let Some(group) = unjoined.pop_first() else { break };
                if self.rejoin_variant_group(&group) {
                    changed.push(group);
                }
                continue;
            };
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
                unjoined.extend(self.published_groups_of_variant(&reader));
                if refreshed != sig.return_type {
                    changed.push(reader);
                }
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
