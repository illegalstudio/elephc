//! Purpose:
//! Settles the inferred signatures that function, method and top-level bodies read from each
//! other, and runs the final top-level pass over the settled types.
//!
//! Called from:
//! - `crate::types::checker::driver::check_types_impl()`, after every function has a signature.
//!
//! Key details:
//! - A function body is first walked before any method body, so an undeclared method return is
//!   still the syntactic guess (`int` for `return $value;`) there. The function's return type,
//!   its locals and the parameters it specializes in its callees were all built from that guess.
//! - Functions are therefore walked again once the method pass is stable, and the method pass runs
//!   again when that changes a function a method can call.
//! - Only functions naming a member whose inferred type moved are walked again (`stale_members`),
//!   plus the callers of what changes. Walking a body is not idempotent: it specializes the
//!   parameters of its callees, and a second walk can accept an argument the first refused.
//! - The same guess can refuse a valid body (`return $o->getClosure()();`). A first-pass error is
//!   retired only when such a stale body checks cleanly with the parameter types that failed.
//! - Only the diagnostics of the last round count: earlier rounds read types that moved.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::errors::CompileError;
use crate::parser::ast::Program;
use crate::types::traits::FlattenedClass;
use crate::types::{ClassInfo, FunctionSig, TypeEnv};

use super::super::builtin_interfaces::apply_implicit_stringable_interfaces;
use super::super::builtin_spl_classes::patch_builtin_spl_storage_signatures;
use super::super::{Checker, FailedFunctionWalk};
use super::stale_members::{BodyMembers, MovedMembers};

/// Rounds the driver may spend settling signatures. A round moves a type across at least one
/// function/method boundary, so this is the depth of an alternating call chain it can follow;
/// the bound only matters for signatures that keep changing each other.
const MAX_SETTLE_ROUNDS: usize = 32;

/// Walks one refresh may spend on a function whose callees keep changing their return type.
const MAX_REFRESH_WALKS: usize = 8;

/// The inferred function facts that callers read.
#[derive(Clone, PartialEq)]
struct FunctionFacts {
    signatures: HashMap<String, FunctionSig>,
    callable_returns: HashMap<String, FunctionSig>,
    callable_array_returns: HashMap<String, FunctionSig>,
}

/// What the settled program type-checks to.
pub(super) struct SettledProgram {
    /// Top-level environment of the final pass.
    pub global_env: TypeEnv,
    /// Errors of the final top-level pass, one entry per statement.
    pub top_level_errors: Vec<Vec<CompileError>>,
    /// Errors of functions that failed in the first pass and still fail (see
    /// `Checker::recheck_failed_function_bodies`).
    pub failed_body_errors: Vec<(String, Vec<CompileError>)>,
    /// First-pass errors that only a placeholder type caused.
    pub retired_errors: Vec<CompileError>,
}

/// Reports whether `errors` holds the same diagnostic as `error`.
pub(super) fn contains_error(errors: &[CompileError], error: &CompileError) -> bool {
    errors.iter().any(|seen| {
        seen.span == error.span && seen.file == error.file && seen.message == error.message
    })
}

impl Checker {
    /// Repeats the method pass, the function refresh and the top-level pass until none of them
    /// changes a signature or class fact another one read.
    ///
    /// Drops the retired first-pass errors from `errors` and appends what the last method pass
    /// and the last function refresh reported.
    pub(super) fn settle_inferred_signatures(
        &mut self,
        program: &Program,
        methods_to_check: &[FlattenedClass],
        initial_top_level_errors: &[Vec<CompileError>],
        errors: &mut Vec<CompileError>,
    ) -> Result<SettledProgram, CompileError> {
        let first_failures = self.first_pass_function_failures.take().unwrap_or_default();
        let mut retired_errors = Vec::new();
        let body_members = self.function_body_members();
        let mut refresh_errors = BTreeMap::new();
        let mut rechecked = HashSet::new();
        // Starts after the first pass: a property a function body retyped there is already settled
        // in it, and joining the same writes again can widen it further.
        let mut classes_read_by_functions = self.classes.clone();
        let mut round = 1;
        loop {
            let last_round = round == MAX_SETTLE_ROUNDS;
            round += 1;
            let functions_seen = self.function_facts();
            let mut method_errors = Vec::new();
            self.type_check_methods_until_stable(methods_to_check, &mut method_errors)?;
            patch_builtin_spl_storage_signatures(self);
            apply_implicit_stringable_interfaces(&mut self.classes);
            let classes_seen = self.classes.clone();

            let moved = MovedMembers::between(&classes_read_by_functions, &classes_seen);
            self.refresh_function_bodies(
                &moved,
                &body_members,
                &first_failures,
                &mut retired_errors,
                &mut refresh_errors,
            );
            classes_read_by_functions = self.classes.clone();
            if !last_round && !self.signatures_match(&classes_seen, &functions_seen) {
                continue;
            }

            let failed_body_errors =
                self.recheck_failed_function_bodies(initial_top_level_errors, &mut rechecked);
            let (global_env, top_level_errors) = self.check_top_level_program(program);
            if last_round || self.signatures_match(&classes_seen, &functions_seen) {
                // A caller's failure repeats its callee's errors. The caller can check cleanly
                // against the callee's placeholder signature, so an error stays while any
                // function that raised it still fails.
                let still_failing: Vec<CompileError> = first_failures
                    .iter()
                    .filter(|(name, _)| !self.completed_function_signatures.contains(*name))
                    .flat_map(|(_, walks)| walks.iter().flat_map(|walk| walk.errors.clone()))
                    .collect();
                retired_errors.retain(|error| !contains_error(&still_failing, error));
                errors.retain(|error| !contains_error(&retired_errors, error));
                errors.extend(method_errors);
                errors.extend(refresh_errors.into_values().flatten());
                return Ok(SettledProgram {
                    global_env,
                    top_level_errors,
                    failed_body_errors,
                    retired_errors,
                });
            }
        }
    }

    /// Copies the inferred function facts that callers read.
    fn function_facts(&self) -> FunctionFacts {
        FunctionFacts {
            signatures: self.functions.clone(),
            callable_returns: self.callable_return_sigs.clone(),
            callable_array_returns: self.callable_array_return_sigs.clone(),
        }
    }

    /// Copies the signatures of the callable, and of the array of callables, `name` returns.
    fn returned_callables(&self, name: &str) -> (Option<FunctionSig>, Option<FunctionSig>) {
        (
            self.callable_return_sigs.get(name).cloned(),
            self.callable_array_return_sigs.get(name).cloned(),
        )
    }

    /// Reports whether the class and function facts still are the ones a pass read.
    fn signatures_match(
        &self,
        classes: &HashMap<String, ClassInfo>,
        functions: &FunctionFacts,
    ) -> bool {
        self.functions == functions.signatures
            && self.callable_return_sigs == functions.callable_returns
            && self.callable_array_return_sigs == functions.callable_array_returns
            && self.classes == *classes
    }

    /// Collects the members every function the refresh may walk names in its body.
    ///
    /// Compiler-injected prelude functions declare their types, so they are left alone, and a
    /// generic template has no signature of its own.
    fn function_body_members(&self) -> BTreeMap<String, BodyMembers> {
        self.fn_decls
            .iter()
            .filter(|(_, decl)| decl.type_params.is_empty() && !decl.internal_prelude)
            .map(|(name, decl)| (name.clone(), BodyMembers::collect(&decl.body)))
            .collect()
    }

    /// Walks again, from their stored parameter types, the functions that name a member whose
    /// inferred type `moved`, the callers of every function whose signature or returned callable
    /// changes, and the other readers of a property one of these walks retypes.
    ///
    /// A function with a declared return is walked too: its body specializes the untyped
    /// parameters of the functions and methods it calls.
    ///
    /// A completed body that no longer checks keeps its previous signature, so later walks stay
    /// comparable, and its errors are kept in `failures` until it checks again. A body that
    /// failed in the first pass is walked again while its parameter types are the ones that
    /// failed; when it now checks, the errors of those walks are added to `retired`. When it
    /// still fails, the first-pass record is left for `recheck_failed_function_bodies`.
    fn refresh_function_bodies(
        &mut self,
        moved: &MovedMembers,
        body_members: &BTreeMap<String, BodyMembers>,
        first_failures: &HashMap<String, Vec<FailedFunctionWalk>>,
        retired: &mut Vec<CompileError>,
        failures: &mut BTreeMap<String, Vec<CompileError>>,
    ) {
        let can_walk = |checker: &Self, name: &String| {
            body_members.contains_key(name)
                && (checker.completed_function_signatures.contains(name)
                    || first_failures.get(name).is_some_and(|walks| {
                        checker.functions.get(name).is_some_and(|sig| {
                            walks.iter().any(|walk| walk.params == sig.params)
                        })
                    }))
        };
        let mut pending: BTreeSet<String> = body_members
            .iter()
            .filter(|(name, members)| {
                // A later call can have specialized a failed body's parameters since.
                (moved.are_read_by(members) || failures.contains_key(*name))
                    && can_walk(self, name)
            })
            .map(|(name, _)| name.clone())
            .collect();
        let mut walks: HashMap<String, usize> = HashMap::new();
        let mut classes_seen = self.classes.clone();
        // The driver walks bodies outside any eval barrier.
        let saved_eval_barrier_active = std::mem::replace(&mut self.eval_barrier_active, false);
        while let Some(name) = pending.pop_first() {
            let (Some(decl), Some(sig)) =
                (self.fn_decls.get(&name).cloned(), self.functions.get(&name).cloned())
            else {
                continue;
            };
            let spent = walks.entry(name.clone()).or_default();
            if *spent == MAX_REFRESH_WALKS {
                continue;
            }
            *spent += 1;
            let was_completed = self.completed_function_signatures.contains(&name);
            let recorded_errors = self.failed_function_body_errors.get(&name).cloned();
            let callables_seen = self.returned_callables(&name);
            let walked = self.resolve_function_signature(&name, &decl, sig.params.clone());
            if self.classes != classes_seen {
                let retyped = MovedMembers::between(&classes_seen, &self.classes);
                classes_seen = self.classes.clone();
                pending.extend(
                    body_members
                        .iter()
                        .filter(|(reader, members)| {
                            **reader != name
                                && retyped.are_read_by(members)
                                && can_walk(self, reader)
                        })
                        .map(|(reader, _)| reader.clone()),
                );
            }
            if let Err(error) = walked {
                self.publish_function_signature(name.clone(), sig);
                self.failed_function_body_errors.remove(&name);
                if let Some(errors) = recorded_errors {
                    self.failed_function_body_errors.insert(name.clone(), errors);
                }
                if was_completed {
                    self.completed_function_signatures.insert(name.clone());
                    failures.insert(name, error.flatten());
                }
                continue;
            }
            if !was_completed {
                let walks = first_failures.get(&name).into_iter().flatten();
                retired.extend(
                    walks.filter(|walk| walk.params == sig.params)
                        .flat_map(|walk| walk.errors.clone()),
                );
            }
            failures.remove(&name);
            self.widen_dynamic_only_passthrough_return(&name);
            if was_completed
                && self.functions.get(&name) == Some(&sig)
                && self.returned_callables(&name) == callables_seen
            {
                continue;
            }
            for changed in self.republish_groups_of_variant(&name).into_iter().chain([name]) {
                let readers = self.function_return_readers.get(&changed).cloned();
                pending.extend(
                    readers.unwrap_or_default().into_iter().filter(|name| can_walk(self, name)),
                );
            }
        }
        self.eval_barrier_active = saved_eval_barrier_active;
    }
}
