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
//! - Mutual recursion reads the placeholder return of the function still being walked:
//!   `a()` calls `b()`, whose `return a()` is typed before `a()` is. `b()` is walked again when
//!   `a()` completes, otherwise its callers would read `a()`'s result as the placeholder.

use std::collections::HashMap;

use crate::errors::CompileError;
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
            if self.resolving_functions.contains(callee) {
                self.placeholder_return_reads.insert(callee.to_string());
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
