//! Purpose:
//! Undoes the function signatures that failed body walks publish while the checker infers calls
//! speculatively, that is, while it discards the errors of the inference.
//!
//! Called from:
//! - `crate::types::checker::stmt_check::loop_entry` around loop storage stabilization.
//! - `crate::types::checker::builtins::callables` around the `function_exists()` probe.
//!
//! Key details:
//! - A failed walk leaves a provisional signature (return type `int` when undeclared), and the
//!   next call reads it without walking the body. That is right after the error was reported and
//!   wrong after it was discarded: the program would compile with the placeholder type.
//! - Only failed walks are undone, at the end of the whole speculative scope, so repeated
//!   inferences inside one scope do not walk a failing body again.
//! - A function that declares its return type is undone only when a call argument was refused.
//!   Its provisional signature is the declared one, and valid PHP the checker is too strict for
//!   (a nullable property returned as `int`, a local that changes type) compiles correctly
//!   through it. A refused argument does not: it reaches the callee's typed slot unconverted.
//! - A body refused only for replacing a guarded `false` (`is_false_fallback_store`) is not undone
//!   either: that is valid PHP, and lowering types its return on its own.

use std::collections::HashMap;

use crate::errors::CompileError;
use crate::types::FunctionSig;

use super::Checker;

/// What the checker knew about one function before a speculative scope first walked it.
pub(crate) struct PriorFunctionState {
    /// The published signature, or `None` when no call had resolved the function yet.
    signature: Option<FunctionSig>,
    /// Whether that signature came from a clean body walk.
    completed: bool,
    /// The errors of the latest failed walk, if any.
    body_errors: Option<Vec<CompileError>>,
    /// Whether the next direct call had to walk the failed body again.
    rewalk_due: bool,
}

impl PriorFunctionState {
    /// Whether the failed walk must be undone rather than leave its provisional signature.
    fn must_be_restored(&self, checker: &Checker, name: &str) -> bool {
        let errors = checker.failed_function_body_errors.get(name);
        // A variant group has no declaration of its own and publishes its variants' signature.
        let declares_return =
            checker.fn_decls.get(name).is_some_and(|decl| decl.return_type.is_some());
        if declares_return {
            return errors.is_some_and(|errors| {
                errors.iter().any(|error| error.message.contains(" parameter $"))
            });
        }
        !errors.is_some_and(|errors| errors.iter().all(is_false_fallback_store))
    }
}

/// Whether `error` refuses a store such as `if ($r === false) { $r = "none"; }`.
///
/// The type `false` comes from the guard: the local itself holds a boxed union, which can store
/// the new value, so the program behaves as in PHP although the checker refuses it.
fn is_false_fallback_store(error: &CompileError) -> bool {
    error.message.contains("cannot reassign $") && error.message.contains(" from false to ")
}

/// The functions walked in the current speculative scope, with their state on entry.
pub(crate) type SpeculativeWalks = HashMap<String, PriorFunctionState>;

impl Checker {
    /// Runs `infer`, whose inference errors are discarded, and then restores every function
    /// whose failed body walk could mislead a caller (`PriorFunctionState::must_be_restored`) to
    /// its previous state, so the next checked call walks the body again and reports the error.
    /// Scopes nest: an enclosing scope still sees the
    /// walks a nested one kept.
    pub(crate) fn with_speculative_calls<T>(&mut self, infer: impl FnOnce(&mut Self) -> T) -> T {
        let outer = self.speculative_walks.replace(HashMap::new());
        let result = infer(self);
        let walks = std::mem::replace(&mut self.speculative_walks, outer).unwrap_or_default();
        let mut failed = Vec::new();
        for (name, prior) in walks {
            if self.completed_function_signatures.contains(&name)
                || self.resolving_functions.contains(&name)
                || !prior.must_be_restored(self, &name)
            {
                if let Some(outer) = self.speculative_walks.as_mut() {
                    outer.entry(name).or_insert(prior);
                }
            } else {
                failed.push((name, prior));
            }
        }
        // `HashMap` order is random, and restoring a completed function walks its body.
        failed.sort_by(|(left, _), (right, _)| left.cmp(right));
        let mut completed = Vec::new();
        for (name, prior) in failed {
            if prior.completed {
                completed.push(name.clone());
            }
            self.restore_function_state(name, prior);
        }
        for name in completed {
            self.rewalk_restored_function(&name);
        }
        result
    }

    /// Records the state of `name` before the current speculative scope changes it; the first
    /// record wins. Does nothing outside such a scope.
    pub(crate) fn record_speculative_walk(&mut self, name: &str) {
        if !self.speculative_walks.as_ref().is_some_and(|walks| !walks.contains_key(name)) {
            return;
        }
        let prior = PriorFunctionState {
            signature: self.functions.get(name).cloned(),
            completed: self.completed_function_signatures.contains(name),
            body_errors: self.failed_function_body_errors.get(name).cloned(),
            rewalk_due: self.rewalk_failed_body_at_next_call.contains(name),
        };
        if let Some(walks) = self.speculative_walks.as_mut() {
            walks.insert(name.to_string(), prior);
        }
    }

    /// Puts back the signature, completion, body errors and re-walk mark in `prior`.
    fn restore_function_state(&mut self, name: String, prior: PriorFunctionState) {
        match prior.body_errors {
            Some(errors) => {
                self.failed_function_body_errors.insert(name.clone(), errors);
            }
            None => {
                self.failed_function_body_errors.remove(&name);
            }
        }
        if prior.rewalk_due {
            self.rewalk_failed_body_at_next_call.insert(name.clone());
        } else {
            self.rewalk_failed_body_at_next_call.remove(&name);
        }
        if prior.completed {
            self.completed_function_signatures.insert(name.clone());
        }
        match prior.signature {
            Some(signature) => {
                self.publish_function_signature(name, signature);
            }
            None => {
                self.remove_function_signature(&name);
            }
        }
    }

    /// Walks a restored completed body once more from its restored parameter types.
    ///
    /// The walk records per-body facts (loop storage contracts, receiver types) that lowering
    /// reads, and the failed speculative walk overwrote them for other parameter types. Should
    /// this walk fail, the restored signature stays, as in `refresh_completed_inferred_callee`.
    fn rewalk_restored_function(&mut self, name: &str) {
        // A variant group has no declaration of its own; its variants are restored by name.
        let (Some(decl), Some(signature)) =
            (self.fn_decls.get(name).cloned(), self.functions.get(name).cloned())
        else {
            return;
        };
        if self.resolve_function_signature(name, &decl, signature.params.clone()).is_err() {
            self.failed_function_body_errors.remove(name);
            self.publish_function_signature(name.to_string(), signature);
            self.completed_function_signatures.insert(name.to_string());
        }
    }
}
