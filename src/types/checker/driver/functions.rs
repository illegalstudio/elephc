//! Purpose:
//! Implements the checker driver functions phase.
//! Owns one ordered step in building checker state and validating the program before optimization/codegen.
//!
//! Called from:
//! - `crate::types::checker::driver::check_types_impl()`
//!
//! Key details:
//! - Phase order controls diagnostics, available declarations, required libraries, and function-local environments.

use std::collections::HashSet;

use crate::errors::CompileError;
use crate::names::php_symbol_key;
use crate::parser::ast::{Expr, Program, StmtKind, TypeExpr};
use crate::types::FunctionSig;

use super::super::{Checker, FnDecl};

#[cfg(test)]
#[path = "function_variant_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "ref_param_storage_tests.rs"]
mod ref_param_storage_tests;

impl Checker {
    /// Collects top-level function declarations from the program, deduplicating by PHP case-insensitive
    /// symbol key. Emits `DuplicateFunction` for repeats and `CannotRedeclareBuiltin` when a user
    /// function shadows a built-in. Stores `FnDecl` records in `fn_decls` and variant groups in
    /// `function_variant_groups`.
    pub(super) fn collect_function_decls(
        &mut self,
        program: &Program,
        errors: &mut Vec<CompileError>,
    ) {
        let mut seen_functions = HashSet::new();
        for stmt in program {
            if let StmtKind::FunctionVariantGroup { name, variants } = &stmt.kind {
                if !seen_functions.insert(php_symbol_key(name)) {
                    errors.push(CompileError::new(
                        stmt.span,
                        &format!("Duplicate function declaration: {}", name),
                    ));
                    continue;
                }
                let builtin = crate::strict_php::with_source_mode(stmt.source_mode, || {
                    crate::types::checker::builtins::canonical_builtin_function_name(name)
                        .filter(|builtin| {
                            crate::types::checker::builtins::catalog::builtin_is_available_for_target(
                                builtin,
                                self.target,
                            ) && !crate::types::checker::builtins::catalog::compiler_only_builtin(builtin)
                        })
                });
                if let Some(builtin) = builtin {
                    errors.push(CompileError::new(
                        stmt.span,
                        &format!("Cannot redeclare built-in function: {}", builtin),
                    ));
                    continue;
                }
                self.publish_function_variants(name.clone(), variants.clone());
                continue;
            }
            if let StmtKind::FunctionDecl {
                name,
                type_params,
                params,
                param_attributes,
                variadic,
                variadic_by_ref,
                variadic_type,
                return_type,
                by_ref_return,
                body,
                ..
            } = &stmt.kind
            {
                if !seen_functions.insert(php_symbol_key(name)) {
                    errors.push(CompileError::new(
                        stmt.span,
                        &format!("Duplicate function declaration: {}", name),
                    ));
                    continue;
                }
                let builtin = crate::strict_php::with_source_mode(stmt.source_mode, || {
                    crate::types::checker::builtins::canonical_builtin_function_name(name)
                        .filter(|builtin| {
                            crate::types::checker::builtins::catalog::builtin_is_available_for_target(
                                builtin,
                                self.target,
                            ) && !crate::types::checker::builtins::catalog::compiler_only_builtin(builtin)
                        })
                });
                if let Some(builtin) = builtin {
                    errors.push(CompileError::new(
                        stmt.span,
                        &format!("Cannot redeclare built-in function: {}", builtin),
                    ));
                    continue;
                }
                let param_names: Vec<String> =
                    params.iter().map(|(n, _, _, _)| n.clone()).collect();
                let param_type_anns: Vec<Option<TypeExpr>> =
                    params.iter().map(|(_, t, _, _)| t.clone()).collect();
                // A free function has no lexical class even when called from a method.
                // Normalize before publishing any provisional or specialized signature so
                // every consumer preserves lazy relative-scope errors and rejects new static.
                let defaults: Result<Vec<Option<Expr>>, CompileError> = params.iter()
                    .map(|(_, _, default, _)| {
                        default.as_ref().map(
                            super::super::schema::normalize_free_function_default_in_scope,
                        ).transpose()
                    })
                    .collect();
                let defaults = match defaults {
                    Ok(defaults) => defaults,
                    Err(error) => {
                        errors.push(error);
                        continue;
                    }
                };
                let mut ref_flags: Vec<bool> = params.iter().map(|(_, _, _, r)| *r).collect();
                if variadic.is_some() {
                    ref_flags.push(*variadic_by_ref);
                }
                self.publish_function_declaration(
                    name.clone(),
                    FnDecl {
                        type_params: type_params.clone(),
                        params: param_names,
                        param_types: param_type_anns,
                        param_attributes: param_attributes.clone(),
                        defaults,
                        ref_params: ref_flags,
                        variadic: variadic.clone(),
                        variadic_by_ref: *variadic_by_ref,
                        variadic_type: variadic_type.clone(),
                        return_type: return_type.clone(),
                        by_ref_return: *by_ref_return,
                        span: stmt.span,
                        body: body.clone(),
                        attributes: stmt.attributes.clone(),
                        internal_prelude: stmt.source_mode == crate::source::SourceMode::Internal,
                    },
                );
            }
        }
        self.collect_generic_function_variant_templates(errors);
    }

    /// Returns true if `name` resolves to any declared function: user declaration, variant group, or
    /// extern. Resolution is case-insensitive via PHP symbol key matching.
    pub(crate) fn has_function_decl_folded(&self, name: &str) -> bool {
        self.can_name_function(name) && self.indexed_declared_function_name(name).is_some()
    }

    /// Returns the canonical (case-matching) name of a user function identified by `name` by
    /// case-insensitive lookup in `functions`, `function_variant_groups`, and `fn_decls`. Returns
    /// `None` if no matching function exists.
    pub(crate) fn canonical_function_name_folded(&self, name: &str) -> Option<String> {
        self.can_name_function(name).then(|| self.indexed_function_name(name)).flatten()
    }

    /// Returns the canonical (case-matching) name of an extern function identified by `name` by
    /// case-insensitive lookup in `extern_functions`. Returns `None` if no matching extern exists.
    pub(crate) fn canonical_extern_function_name_folded(&self, name: &str) -> Option<String> {
        self.can_name_function(name).then(|| self.indexed_extern_function_name(name)).flatten()
    }

    /// Keeps injected FTP implementation names out of user function lookup.
    pub(in crate::types::checker) fn can_name_function(&self, name: &str) -> bool {
        crate::strict_php::is_internal_source()
            || !self.internal_class_decls.contains("FTP\\Connection")
            || !crate::ftp_prelude::is_private_function(name)
    }

    /// Seeds the body-check parameter types for a function no call site resolved.
    ///
    /// An unhinted by-value parameter is `mixed` in php: this body sees whatever a dynamic
    /// caller passes — a curl read callback receives a stream resource — and the `Int`
    /// placeholder only exists for a call site to replace. Seeding `Int` here rejected
    /// `fread($handle, …)` in every callback a program registers without calling directly.
    /// The FFI callback and variant surfaces keep the placeholder through
    /// `initial_function_param_types`, which is where it is a declaration-time marker.
    fn deferred_function_param_types(
        &mut self,
        name: &str,
        decl: &FnDecl,
    ) -> Result<Vec<(String, crate::types::PhpType)>, CompileError> {
        let mut params = self.initial_function_param_types(name, decl)?;
        for (index, (_, ty)) in params.iter_mut().enumerate() {
            let unhinted = decl.param_types.get(index).and_then(|hint| hint.as_ref()).is_none();
            let has_default = decl.defaults.get(index).and_then(|value| value.as_ref()).is_some();
            let by_ref = decl.ref_params.get(index).copied().unwrap_or(false);
            if unhinted && !has_default && !by_ref && matches!(ty, crate::types::PhpType::Int) {
                *ty = crate::types::PhpType::Mixed;
            }
        }
        Ok(params)
    }

    /// Keeps compiler-only builtins out of calls written in PHP source.
    ///
    /// `__elephc_array_iterator_allocate` allocates any class without its constructor, abstract
    /// ones included; only the synthesized `ArrayObject::getIterator()` body may call it, after
    /// validating the class. Synthesized nodes carry no source span, so a call from source
    /// resolves as an undefined function, as it does in PHP, or as the user's own function of
    /// that name when the program declares one (PHP has no builtin to clash with).
    pub(in crate::types::checker) fn can_name_function_at(
        &self,
        name: &str,
        span: crate::span::Span,
    ) -> bool {
        self.can_name_function(name)
            && (!span.is_from_source()
                || !crate::types::checker::builtins::catalog::compiler_only_builtin(name)
                || self.has_function_decl_folded(name))
    }

    /// Resolves type signatures for all user functions that were not already resolved during the
    /// initial pass. Iterates `fn_decls`, calls `initial_function_param_types` then
    /// `resolve_function_signature` for each unchecked function, and finally resolves all variant
    /// groups via `resolve_function_variant_groups`. Appends errors to `errors`.
    pub(super) fn resolve_unchecked_functions(&mut self, errors: &mut Vec<CompileError>) {
        let mut unchecked: Vec<String> = self
            .fn_decls
            .iter()
            // A TEMPLATE has no signature of its own: its parameter types name type parameters
            // that only a call site can bind, so resolving it here would check the body against
            // `T` and report `Unknown type: T`. Its instantiations are ordinary entries in
            // `fn_decls` and are resolved by this same loop.
            .filter(|(name, decl)| {
                decl.type_params.is_empty() && !self.functions.contains_key(*name)
            })
            .map(|(name, _)| name.clone())
            .collect();
        // Resolving a body specializes the untyped parameters of every function it calls, and the
        // first call site seen decides what a generic `array` parameter is adopted as. `fn_decls`
        // is a randomly seeded `HashMap`, so walk the names in sorted order: otherwise the same
        // program types `__elephc_filter_parse_definition(array $definition)` differently from
        // one build to the next.
        unchecked.sort();
        for name in unchecked {
            if let Some(decl) = self.fn_decls.get(&name).cloned() {
                match self.deferred_function_param_types(&name, &decl) {
                    Ok(param_types) => {
                        if let Err(error) =
                            self.resolve_function_signature(&name, &decl, param_types)
                        {
                            errors.extend(error.flatten());
                        }
                    }
                    Err(error) => errors.extend(error.flatten()),
                }
            }
        }
        self.resolve_function_variant_groups(errors);
        // A promotable decision found while a body was on the resolution stack re-checks it here.
        if let Err(error) = self.flush_promotable_reresolutions() {
            errors.extend(error.flatten());
        }
    }

    /// Walks again, once method bodies have refined property and return types, every function
    /// whose failed body raised an initial top-level error the driver may drop as stale, and
    /// returns each one's errors that still hold.
    ///
    /// A function body first walked from a top-level call reports into that statement's
    /// initial errors, and the driver drops them (`Array index must be integer`, `Cannot index
    /// non-array`, `Undefined property: ...`) when the final pass of the statement is clean. The
    /// final pass reuses the provisional signature the failed walk left without walking the
    /// body, so a real error vanished and the program compiled wrong (`C::$m['k'] = 5` inside a
    /// function printed `[5]`; `$x = 5; return $x[0];` crashed). Walking the body again here
    /// lets a stale error vanish, publishing the full signature before the final pass reads
    /// it. The walk reuses the failed call's parameter types, which can be stale too, so the
    /// driver keeps the errors of a function only when the final pass did not complete it
    /// either (`unresolved_rechecked_body_errors`). Only bodies whose index or property errors
    /// reached such a statement are walked here, and only when every parameter declares its
    /// type (`declares_every_parameter_type`). An untyped function's parameter types are the
    /// failed call's argument types, which can be stale placeholders, so it is marked instead
    /// (`rewalk_failed_body_at_next_call`) and the final pass walks its body again at its next
    /// direct call, from the argument types that call settles on; an error that walk raises is
    /// a final-pass error of the calling statement and is reported.
    pub(super) fn recheck_failed_function_bodies(
        &mut self,
        initial_top_level_errors: &[Vec<CompileError>],
    ) -> Vec<(String, Vec<CompileError>)> {
        let droppable: Vec<&CompileError> = initial_top_level_errors
            .iter()
            .filter(|errors| Self::can_suppress_initial_top_level_errors(errors))
            .flatten()
            .filter(|error| Self::is_suppressible_initial_top_level_error(&error.message))
            .collect();
        let mut names: Vec<String> = self
            .failed_function_body_errors
            .iter()
            .filter(|(name, recorded)| {
                !self.completed_function_signatures.contains(*name)
                    && self.fn_decls.contains_key(*name)
                    && recorded.iter().any(|error| {
                        droppable.iter().any(|dropped| {
                            dropped.span == error.span
                                && dropped.file == error.file
                                && dropped.message == error.message
                        })
                    })
            })
            .map(|(name, _)| name.clone())
            .collect();
        names.sort();
        let (typed, untyped): (Vec<String>, Vec<String>) = names.into_iter().partition(|name| {
            self.fn_decls.get(name).is_some_and(Self::declares_every_parameter_type)
        });
        self.rewalk_failed_body_at_next_call.extend(untyped);
        let names = typed;
        let mut failures = Vec::new();
        // The failed walk ran from the top level, which checks with the eval barrier off.
        let saved_eval_barrier_active = std::mem::replace(&mut self.eval_barrier_active, false);
        let saved_refreshed = self.refreshed_inferred_callees.replace(HashSet::new());
        for name in names {
            let (Some(decl), Some(sig)) =
                (self.fn_decls.get(&name).cloned(), self.functions.get(&name).cloned())
            else {
                continue;
            };
            if let Err(error) = self.resolve_function_signature(&name, &decl, sig.params) {
                failures.push((name, error.flatten()));
            }
        }
        self.eval_barrier_active = saved_eval_barrier_active;
        self.refreshed_inferred_callees = saved_refreshed;
        failures
    }

    /// Reports whether every parameter of `decl`, the variadic one included, declares its type.
    ///
    /// The re-walk of a failed body reuses the parameter types its failed call specialized. A
    /// declared parameter is bound to its declared type, which no later pass changes; an
    /// untyped one carries the argument type the first pass inferred, which can be a stale
    /// placeholder (`int` for a closure a method returns), so its body is walked again at its
    /// next direct call instead.
    fn declares_every_parameter_type(decl: &FnDecl) -> bool {
        decl.param_types.iter().all(Option::is_some)
            && (decl.variadic.is_none() || decl.variadic_type.is_some())
    }

    /// Keeps the re-walk errors of the functions the final top-level pass did not complete.
    ///
    /// A call whose argument types changed since the failed walk re-specializes the function
    /// in the final pass, and a body that checks cleanly then retires the re-walk's errors,
    /// which came from the stale parameter types.
    pub(super) fn unresolved_rechecked_body_errors(
        &self,
        failures: Vec<(String, Vec<CompileError>)>,
    ) -> Vec<CompileError> {
        failures
            .into_iter()
            .filter(|(name, _)| !self.completed_function_signatures.contains(name))
            .flat_map(|(_, errors)| errors)
            .collect()
    }

    /// Reports whether a real call site ever invoked this declaration with an argument list.
    ///
    /// An include-variant declaration is registered under a GENERATED symbol
    /// (`__elephc_include_variant_{hash}_{local}`) while the call site names the function the way
    /// the source wrote it, so the two never match directly. The mapping is read back out of
    /// `function_variant_groups`, whose key IS the public PHP name and whose values are exactly
    /// the symbols the resolver generated for it — not parsed back out of the symbol's spelling,
    /// which a user function named like a generated variant could imitate.
    ///
    /// A call to `append_item` reaches whichever variant of `append_item` is live, so any variant
    /// of a called name counts as called. That is the conservative direction: the only effect is
    /// to leave a return type alone. A variant reachable solely through a dynamic callable
    /// therefore keeps the placeholder, exactly as it did before the widening existed.
    fn function_was_called_directly(&self, name: &str) -> bool {
        if self.functions_called_directly.contains(name) {
            return true;
        }
        self.function_variant_groups
            .iter()
            .any(|(public_name, variants)| {
                variants.iter().any(|variant| variant == name)
                    && self.functions_called_directly.contains(public_name)
            })
    }

    /// Records `mixed` for every function that returns one of its own untyped parameters and was
    /// never called with an argument list.
    ///
    /// An untyped parameter starts as the `Int` PLACEHOLDER, which a real call site replaces with
    /// the argument's type. A function no call site ever passed anything to keeps it — so a return
    /// inferred from that parameter records `Int` for a value that is really whatever the caller
    /// passes. Reached through `call_user_func`, `array_map` or a first-class callable, the
    /// runtime-callable invoker then coerces through the recorded type and a returned string
    /// arrives as `int(0)`, silently (issue #576).
    ///
    /// The gate is `functions_called_directly`, not membership in `functions`. Those differ for
    /// exactly the shape that matters: `array_map(h(...), […])` RESOLVES `h` while checking the
    /// callable expression, inserting a placeholder-based signature, without ever calling it.
    ///
    /// Gated at all ON PURPOSE. Widening every pass-through body instead feeds back:
    /// `function grow($arr) { … ; return $arr; }` called as `$arr = grow($arr);` would record
    /// `mixed`, the caller's local would become `mixed`, the next call would re-specialize the
    /// parameter to `mixed`, and `array_push($arr, …)` inside the body would stop type-checking.
    pub(super) fn widen_dynamic_only_passthrough_returns(&mut self) {
        let candidates: Vec<String> = self
            .fn_decls
            .keys()
            .filter(|name| !self.function_was_called_directly(name))
            .cloned()
            .collect();
        for name in candidates {
            let Some(decl) = self.fn_decls.get(&name).cloned() else {
                continue;
            };
            let Some(signature) = self.functions.get(&name) else {
                continue;
            };
            if !crate::types::dynamic_params::return_exposes_dynamic_param(
                &decl.body,
                signature,
                &name,
                &self.callable_param_sigs,
            ) {
                continue;
            }
            if let Some(signature) = self.functions.get_mut(&name) {
                signature.return_type = crate::types::PhpType::Mixed;
            }
        }
    }

    /// Iterates all variant groups that are not yet in `functions` and calls
    /// `ensure_function_variant_group_signature` to compute and insert their unified signatures.
    /// Appends errors to `errors`.
    fn resolve_function_variant_groups(&mut self, errors: &mut Vec<CompileError>) {
        let mut names: Vec<String> = self.function_variant_groups.keys().cloned().collect();
        // Same reason as `resolve_unchecked_functions`: group signatures specialize callees in
        // the order they are resolved, and the group table is a randomly seeded `HashMap`.
        names.sort();
        for name in names {
            // A generic group has no runtime signature until a call binds its parameters.
            if self.fn_decls.get(&name).is_some_and(|decl| !decl.type_params.is_empty()) {
                continue;
            }
            if let Err(error) =
                self.ensure_function_variant_group_signature(&name, crate::span::Span::dummy())
            {
                errors.extend(error.flatten());
            }
        }
    }

    /// Ensures a unified signature exists for a variant group named `name`. If no unified signature
    /// is cached yet, computes a provisional signature from the first variant and inserts it into
    /// `functions`, after checking declared contracts before any recursive body uses it.
    /// Then resolves each individual variant's signature and verifies all variants
    /// share an identical signature. On mismatch, returns an error; on success, inserts the unified
    /// signature, walks again the functions that read a differing provisional return, and returns
    /// `Ok`.
    pub(crate) fn ensure_function_variant_group_signature(
        &mut self,
        name: &str,
        span: crate::span::Span,
    ) -> Result<(), CompileError> {
        if let Some(error) = self.failed_variant_contracts.get(name) {
            return Err(error.clone());
        }
        if self.completed_function_signatures.contains(name)
            || (self.functions.contains_key(name)
                && self.function_variant_groups.get(name).is_some_and(|variants| {
                    variants.iter().any(|variant| self.resolving_functions.contains(variant))
                }))
        {
            return Ok(());
        }
        let variants = self
            .function_variant_groups
            .get(name)
            .cloned()
            .ok_or_else(|| CompileError::new(span, &format!("Undefined function: {}", name)))?;
        let first_variant = variants
            .first()
            .ok_or_else(|| CompileError::new(span, &format!("Function '{}' has no variants", name)))?
            .clone();

        let mut placeholder_return = None;
        if let Some(provisional) = self.provisional_variant_group_sig(&first_variant)? {
            let declared = self.declared_variant_signature(&first_variant)?;
            for variant in variants.iter().skip(1) {
                if let Some(candidate) = self.declared_variant_signature(variant)? {
                    if Some(candidate) != declared {
                        let conflict_span = self.fn_decls.get(variant)
                            .map_or(span, |decl| decl.span);
                        let error = CompileError::new(
                            conflict_span,
                            &format!("Function variants for '{}' must have identical signatures", name),
                        );
                        self.failed_variant_contracts.insert(name.to_string(), error.clone());
                        return Err(error);
                    }
                }
            }
            placeholder_return = Some(provisional.return_type.clone());
            self.publish_function_signature(name.to_string(), provisional);
        }

        for variant in &variants {
            if self.functions.contains_key(variant) {
                continue;
            }
            let decl = self.fn_decls.get(variant).cloned().ok_or_else(|| {
                CompileError::new(
                    span,
                    &format!(
                        "Compiler error: function variant '{}' for '{}' has no declaration",
                        variant, name
                    ),
                )
            })?;
            let param_types = self.initial_function_param_types(variant, &decl)?;
            self.resolve_function_signature(variant, &decl, param_types)?;
        }

        self.reresolve_variants_behind_variadic_tail(&variants)?;

        // In-flight and failed bodies both leave placeholders. An in-flight group is
        // revisited after unchecked function resolution, rather than cached as complete.
        // Failed bodies must not invent a signature disagreement from those placeholders.
        if variants.iter().any(|variant| !self.completed_function_signatures.contains(variant)) {
            return Ok(());
        }

        let first = self.unify_variant_signatures(name, &variants, span)?;
        self.publish_function_signature(name.to_string(), first);
        self.completed_function_signatures.insert(name.to_string());
        if let Some(placeholder) = placeholder_return {
            if let Err(error) = self.refresh_readers_of_placeholder_return(name, &placeholder) {
                self.completed_function_signatures.remove(name);
                return Err(error);
            }
        }
        Ok(())
    }

    /// Returns the one signature every variant of group `name` shares, or the
    /// "identical signatures" error naming the first variant that disagrees.
    ///
    /// Unhinted variants may infer different returns (`return "b"` beside `return 1; return
    /// "a"`). PHP declares no return contract there, so the group shares the join of the
    /// inferred types instead of refusing the program, and every variant is republished with
    /// it: each body lowers its returns into its own signature's return type, which must be the
    /// representation the group's callers read.
    pub(crate) fn unify_variant_signatures(
        &mut self,
        name: &str,
        variants: &[String],
        span: crate::span::Span,
    ) -> Result<FunctionSig, CompileError> {
        let mut sigs = Vec::with_capacity(variants.len());
        for variant in variants {
            let sig = self.functions.get(variant).cloned().ok_or_else(|| {
                CompileError::new(
                    span,
                    &format!(
                        "Compiler error: function variant '{}' for '{}' has no signature",
                        variant, name
                    ),
                )
            })?;
            sigs.push(sig);
        }
        let mut sigs = sigs.into_iter();
        let mut first = sigs
            .next()
            .ok_or_else(|| CompileError::new(span, &format!("Function '{}' has no variants", name)))?;
        let mut joined_return = false;
        for (index, sig) in sigs.enumerate() {
            if sig.return_type != first.return_type
                && !sig.declared_return
                && !first.declared_return
                && (FunctionSig { return_type: first.return_type.clone(), ..sig.clone() }) == first
            {
                first.return_type = Self::wider_type(&first.return_type, &sig.return_type);
                joined_return = true;
                continue;
            }
            if sig != first {
                let conflict_span = self.fn_decls.get(&variants[index + 1])
                    .map_or(span, |decl| decl.span);
                return Err(CompileError::new(
                    conflict_span,
                    &format!(
                        "Function variants for '{}' must have identical signatures",
                        name
                    ),
                ));
            }
        }
        if joined_return {
            for variant in variants {
                if let Some(mut sig) = self.functions.get(variant).cloned() {
                    sig.return_type = first.return_type.clone();
                    self.publish_function_signature(variant.clone(), sig);
                }
            }
        }
        Ok(first)
    }

    /// Builds a provisional `FunctionSig` for the first variant in a group using its declaration and
    /// initial param types. Used as a placeholder when a unified variant-group signature is needed
    /// before individual variants are fully resolved. Returns `Ok(None)` if no declaration exists
    /// for the variant.
    ///
    /// A recursive call inside an include-loaded variant names the group, so this placeholder is
    /// what types that self-call while the variant's body is walked. It is built by the same
    /// `provisional_function_sig` the free-function path uses, so the declared return hint (or
    /// `Generator` for a body with `yield`) seeds it instead of a blanket `Int` (issue #635).
    fn provisional_variant_group_sig(
        &mut self,
        first_variant: &str,
    ) -> Result<Option<FunctionSig>, CompileError> {
        let Some(decl) = self.fn_decls.get(first_variant).cloned() else {
            return Ok(None);
        };
        let param_types = self.initial_function_param_types(first_variant, &decl)?;
        Ok(Some(self.provisional_function_sig(&decl, param_types)))
    }

    /// Resolves actual annotations independently of body-driven Generator or Int placeholders.
    fn declared_variant_signature(&mut self, variant: &str) -> Result<Option<FunctionSig>, CompileError> {
        let Some(decl) = self.fn_decls.get(variant).cloned() else { return Ok(None); };
        let params = self.initial_function_param_types(variant, &decl)?;
        let mut sig = self.provisional_function_sig(&decl, params);
        sig.return_type = match &decl.return_type {
            Some(annotation) => self.resolve_declared_return_type_hint(annotation, decl.span, &format!("Function '{}'", variant))?,
            None => crate::types::PhpType::Mixed,
        };
        for (index, (_, ty)) in sig.params.iter_mut().enumerate() {
            *ty = match sig.param_type_exprs.get(index).and_then(Option::as_ref) {
                Some(annotation) => {
                    let resolved = self.resolve_declared_param_storage_hint(
                        annotation,
                        decl.span,
                        &format!("Function '{}' parameter", variant),
                        decl.ref_params.get(index).copied().unwrap_or(false),
                    )?;
                    if index == decl.params.len() { crate::types::PhpType::Array(Box::new(resolved)) } else { resolved }
                }
                None => crate::types::PhpType::Mixed,
            };
        }
        Ok(Some(sig))
    }

    /// Emits one copy of each group or variant-declaration diagnosis in original error order.
    pub(super) fn deduplicate_variant_signature_errors(&self, errors: &mut Vec<CompileError>) {
        let messages: HashSet<_> = self.function_variant_groups.keys().map(|name| {
            format!("Function variants for '{}' must have identical signatures", name)
        }).collect();
        let declaration_spans: HashSet<_> = self.function_variant_groups.values()
            .flatten().filter_map(|variant| self.fn_decls.get(variant))
            .map(|decl| decl.span).collect();
        let mut seen = HashSet::new();
        errors.retain(|error| {
            (!messages.contains(&error.message) && !declaration_spans.contains(&error.span))
                || seen.insert((error.span, error.file.clone(), error.message.clone()))
        });
    }
}
