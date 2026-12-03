//! Purpose:
//! Runs method-body validation once class and interface schemas are available.
//! Checks instance/static context, declared returns, visibility-sensitive access, and inherited method contracts.
//!
//! Called from:
//! - `crate::types::checker::driver::functions`
//!
//! Key details:
//! - Method checking depends on flattened class metadata and must preserve `self`, `parent`, and `$this` context.

use crate::errors::CompileError;
use crate::names::php_symbol_key;
use crate::parser::ast::ClassMethod;
use crate::types::{traits::FlattenedClass, FunctionSig, PhpType, TypeEnv};

use super::Checker;

impl Checker {
    /// Gives untyped source interface parameters one boxed ABI in every implementing class.
    ///
    /// Interface callers have no implementation-specific call-site types. Keep their untyped
    /// parameters and the matching physical parameters as `Mixed`, including inherited copies,
    /// before direct calls can specialize a concrete method's signature.
    pub(super) fn box_untyped_interface_method_params(&mut self) {
        let mut boxed = std::collections::HashSet::new();
        for class_info in self.classes.values() {
            for interface_name in &class_info.interfaces {
                let Some(interface_info) = self.interfaces.get(interface_name) else {
                    continue;
                };
                for (method_name, interface_sig) in &interface_info.methods {
                    let source_owner = interface_info
                        .method_declaring_interfaces
                        .get(method_name)
                        .map(String::as_str)
                        .unwrap_or(interface_name);
                    if self
                        .interfaces
                        .get(source_owner)
                        .is_none_or(|owner| owner.declaration_span.line == 0)
                    {
                        continue;
                    }
                    let Some(impl_class) = class_info.method_impl_classes.get(method_name) else {
                        continue;
                    };
                    let Some(physical) = self
                        .classes
                        .get(impl_class)
                        .and_then(|info| info.methods.get(method_name))
                    else {
                        continue;
                    };
                    let regular_params = interface_sig.params.len()
                        - usize::from(interface_sig.variadic.is_some());
                    for (index, is_declared) in interface_sig
                        .declared_params
                        .iter()
                        .take(regular_params)
                        .enumerate()
                    {
                        if !is_declared
                            && !physical.declared_params.get(index).copied().unwrap_or(false)
                        {
                            boxed.insert((format!("{}::{}", impl_class, method_name), index));
                        }
                    }
                }
            }
        }
        for class_info in self.classes.values_mut() {
            for (method_name, sig) in &mut class_info.methods {
                let Some(owner) = class_info.method_impl_classes.get(method_name) else {
                    continue;
                };
                for (index, (_, ty)) in sig.params.iter_mut().enumerate() {
                    if boxed.contains(&(format!("{}::{}", owner, method_name), index)) {
                        *ty = PhpType::Mixed;
                    }
                }
            }
        }
        self.interface_method_boxed_params = boxed;
    }

    /// Runs method-body validation in passes until class type information stabilizes.
    ///
    /// Each pass type-checks every non-abstract method body, collecting return types and
    /// errors. If a pass changes `self.classes` (e.g., via inferred return types), another
    /// pass runs. Iteration stops when types stabilize or `2 * class_count + 1` passes
    /// are exhausted.
    ///
    /// For non-static methods, `$this` is inserted into the per-method `TypeEnv` as an
    /// `Object` of the declaring class. Parameters are resolved against declared type hints
    /// or inferred from the class signature; variadic parameters use `PhpType::Array(Int)`
    /// as a fallback.
    ///
    /// Sets `self.current_class`, `self.current_method`, and `self.current_method_is_static`
    /// during body checking to enable context-sensitive diagnostics.
    pub(super) fn type_check_methods_until_stable(
        &mut self,
        flattened_classes: &[FlattenedClass],
        errors: &mut Vec<CompileError>,
    ) -> Result<(), CompileError> {
        let previous = self.method_property_refinements.take();
        let result = self.type_check_methods_until_stable_inner(flattened_classes, errors);
        self.method_property_refinements = previous;
        result
    }

    /// Keeps precise cross-class storage across passes without replaying constructor placeholders as new writes.
    fn type_check_methods_until_stable_inner(
        &mut self,
        flattened_classes: &[FlattenedClass],
        errors: &mut Vec<CompileError>,
    ) -> Result<(), CompileError> {
        let mut method_passes_remaining = (flattened_classes.len().max(1) * 2) + 1;
        loop {
            self.method_property_refinements = Some(std::collections::HashSet::new());
            self.override_slot_members = None;
            let classes_before_pass = self.classes.clone();
            // A pass that denies a method local the promotable `?int` read view needs another
            // pass, whose walk then keeps that local's reads `mixed`.
            let view_denials_before_pass = self.promotable_view_denied.len();
            let mut pass_errors = Vec::new();

            for class in flattened_classes {
                for method in &class.methods {
                    if method.is_abstract {
                        continue;
                    }
                    // A generic method is a TEMPLATE: its parameter and return types name type
                    // parameters only a call site can bind, so checking its body here reports
                    // `Unknown type: U`. Its instantiations are ordinary methods on this class
                    // and this same loop checks them. Mirrors the generic-function skip in
                    // `resolve_unchecked_functions`.
                    if !method.type_params.is_empty() {
                        continue;
                    }
                    let method_key = php_symbol_key(&method.name);
                    let mut method_env = Self::seed_method_env();
                    if !method.is_static {
                        method_env.insert("this".to_string(), PhpType::Object(class.name.clone()));
                    }
                    let sig_params = if method.is_static {
                        self.classes
                            .get(&class.name)
                            .and_then(|c| c.static_methods.get(&method_key))
                            .map(|s| s.params.clone())
                    } else {
                        self.classes
                            .get(&class.name)
                            .and_then(|c| c.methods.get(&method_key))
                            .map(|s| s.params.clone())
                    };
                    for (i, (pname, type_ann, _, is_ref)) in method.params.iter().enumerate() {
                        let ty = if let Some(type_ann) = type_ann {
                            let declared = self.resolve_declared_param_storage_hint(
                                type_ann,
                                method.span,
                                &format!("Method parameter ${}", pname),
                                *is_ref,
                            )?;
                            // A generic `array` hint is sharpened to the call-site array shape
                            // recorded on the stored signature, mirroring how free-function
                            // `array` parameters are specialized (issue #406). Without this a
                            // method `array` parameter stays an integer-indexed list and rejects
                            // string-key access / mis-encodes associative arrays.
                            if Self::is_generic_array_hint(&declared) {
                                sig_params
                                    .as_ref()
                                    .and_then(|p| p.get(i))
                                    .map(|(_, t)| t.clone())
                                    .filter(|t| {
                                        matches!(
                                            t,
                                            PhpType::Array(_) | PhpType::AssocArray { .. }
                                        )
                                    })
                                    .map(|t| {
                                        Self::specialize_generic_array_param_hint(&declared, &t)
                                    })
                                    .unwrap_or(declared)
                            } else {
                                declared
                            }
                        } else {
                            sig_params
                                .as_ref()
                                .and_then(|p| p.get(i))
                                .map(|(_, t)| t.clone())
                                .unwrap_or(PhpType::Int)
                        };
                        // An unused untyped magic argument list has no element evidence yet.
                        // Its Never seed must not turn a runtime callback into a null read.
                        let ty = if type_ann.is_none() && i == 1
                            && matches!(method_key.as_str(), "__call" | "__callstatic")
                            && matches!(&ty, PhpType::Array(element)
                                if matches!(element.as_ref(), PhpType::Never | PhpType::Void))
                        { PhpType::Mixed } else { ty };
                        // Match build_method_sig and the runtime hydration adapter:
                        // user hooks consume boxed PHP arrays, synthetic SPL keeps
                        // the raw representation declared by its generated signature.
                        let ty = if method_key == "__unserialize" && i == 0 && method.span.line != 0 {
                            PhpType::php_array()
                        } else {
                            ty
                        };
                        // Keep the body environment aligned with the widened ABI slot the
                        // signature builders publish for fileinfo's runtime-checked params.
                        // A userland class named `finfo` keeps its declared storage.
                        let ty = if self
                            .classes
                            .get(&class.name)
                            .is_some_and(|info| info.is_internal)
                            || self.internal_class_decls.contains(&class.name)
                        {
                            crate::fileinfo_prelude::abi::widened_method_param(
                                &class.name,
                                &method.name,
                                i,
                            )
                            .unwrap_or(ty)
                        } else {
                            ty
                        };
                        // A DECLARED `callable(A): B` parameter also types its own invocation.
                        // Methods never populated this channel at all, so `$f($this->value)`
                        // inside a generic method answered `mixed` and the value it produced was
                        // boxed back into a field the instantiation had pinned — monomorphic on
                        // the outside, erased on the inside.
                        if let Some(sig) = type_ann
                            .as_ref()
                            .and_then(|t| self.declared_callable_signature(t, method.span))
                        {
                            self.closure_return_types
                                .insert(pname.clone(), sig.return_type.clone());
                            self.callable_sigs.insert(pname.clone(), sig);
                        }
                        method_env.insert(pname.clone(), ty);
                    }
                    if let Some(variadic_name) = &method.variadic {
                        let fallback_ty = if method.variadic_by_ref {
                            PhpType::Array(Box::new(PhpType::Mixed))
                        } else {
                            PhpType::Array(Box::new(PhpType::Int))
                        };
                        let ty = sig_params
                            .as_ref()
                            .and_then(|p| p.get(method.params.len()))
                            .map(|(_, t)| t.clone())
                            .unwrap_or(fallback_ty);
                        method_env.insert(variadic_name.clone(), ty);
                    }
                    if method_key == "__construct" {
                        self.patch_constructor_method_env(class, method, &mut method_env);
                    }

                    self.current_class = Some(class.name.clone());
                    self.current_method = Some(method_key.clone());
                    self.current_method_is_static = method.is_static;
                    self.current_by_ref_return = method.by_ref_return;
                    self.current_return_declares_callable = method
                        .return_type
                        .as_ref()
                        .is_some_and(crate::types::checker::type_expr_declares_callable);
                    let loop_storage_scope = format!("{}::{}", class.name, method.name);
                    self.clear_loop_storage_scope(&loop_storage_scope);
                    self.begin_promotable_walk(&loop_storage_scope);
                    let previous_loop_storage_scope = std::mem::replace(
                        &mut self.current_loop_storage_scope,
                        loop_storage_scope,
                    );
                    let method_ref_params: Vec<String> = method
                        .params
                        .iter()
                        .filter(|(_, _, _, is_ref)| *is_ref)
                        .map(|(name, _, _, _)| name.clone())
                        .collect();
                    // Every parameter is bound unconditionally on entry, so all of them are
                    // recorded at binding depth 0 (a missing entry means "seeded, not bound
                    // here", which is not kill/retype eligible).
                    let method_param_names: Vec<String> = method
                        .params
                        .iter()
                        .map(|(name, _, _, _)| name.clone())
                        .chain(method.variadic.iter().cloned())
                        .collect();
                    let mut method_errors = Vec::new();
                    // The storage this frame already holds on entry: the parameters. `$this`,
                    // the superglobals and the seeded globals `method_env` also carries are not
                    // this frame's own storage, and none of them is markable anyway.
                    let pre_bound_own_storage: std::collections::HashMap<String, PhpType> =
                        method_param_names
                            .iter()
                            .filter_map(|name| {
                                method_env.get(name).map(|ty| (name.clone(), ty.clone()))
                            })
                            .collect();
                    let return_facts = crate::optimize::ReturnBoundaryFacts::new(method.return_type.as_ref(),
                        method.params.iter().map(|(name, hint, ..)| (name.as_str(), hint.as_ref())), &method.body);
                    let body_walk = crate::optimize::with_return_boundary_facts(Some(&return_facts), || self.with_local_storage_context(
                        method_ref_params,
                        method_param_names,
                        pre_bound_own_storage,
                        &method.body,
                        |checker| {
                            checker.boxed_parameter_locals.extend(method.params.iter()
                                .filter(|(_, annotation, _, _)| annotation.is_none())
                                .map(|(name, _, _, _)| name.clone()));
                            checker.seed_parameter_value_proofs(&method_env);
                            for s in &method.body {
                                if let Err(error) = checker.check_stmt(s, &mut method_env) {
                                    method_errors.extend(error.flatten());
                                }
                            }
                            Ok(())
                        },
                    ));
                    let method_scope = self.current_loop_storage_scope.clone();
                    self.end_promotable_walk(&method_scope);
                    body_walk?;
                    let method_has_errors = !method_errors.is_empty();
                    pass_errors.extend(method_errors);

                    if !method_has_errors {
                        self.update_method_return_type(class, method, &method_env, &mut pass_errors);
                    }
                    self.current_class = None;
                    self.current_method = None;
                    self.current_method_is_static = false;
                    self.current_by_ref_return = false;
                    self.current_return_declares_callable = false;
                    self.current_loop_storage_scope = previous_loop_storage_scope;
                }
            }

            // A pass that denied a view is never the kept one, and it does not spend the class
            // stability budget: denials only grow, so these extra passes are bounded.
            if self.promotable_view_denied.len() != view_denials_before_pass {
                continue;
            }
            let stabilized = self.classes == classes_before_pass;
            let out_of_passes = method_passes_remaining == 0;
            if stabilized || out_of_passes {
                errors.extend(pass_errors);
                break;
            }

            method_passes_remaining -= 1;
        }
        Ok(())
    }

    /// Builds the PHP-local base environment shared by all method bodies.
    ///
    /// Methods can read request superglobals without a `global` declaration, but
    /// ordinary top-level locals belong to file scope and must not leak into a
    /// method. Explicit `global` statements resolve through `self.top_level_env`.
    fn seed_method_env() -> TypeEnv {
        crate::superglobals::SUPERGLOBALS
            .iter()
            .map(|name| ((*name).to_string(), crate::superglobals::superglobal_type()))
            .collect()
    }

    /// Patches untyped constructor parameters with property types when the constructor
    /// property-promotion rule applies.
    ///
    /// For each constructor parameter without an explicit type hint, if the class has a
    /// matching promoted property (`constructor_param_to_prop`), that property's declared
    /// type is injected into `method_env` for the parameter and also propagated back into
    /// the class signature's `params[i].1`. Skips parameters that have explicit type
    /// annotations or whose promoted property is redeclared as a normal property.
    fn patch_constructor_method_env(
        &mut self,
        class: &FlattenedClass,
        method: &ClassMethod,
        method_env: &mut TypeEnv,
    ) {
        if let Some(ci) = self.classes.get(&class.name).cloned() {
            for (i, (pname, type_ann, _, is_ref)) in method.params.iter().enumerate() {
                if type_ann.is_some() {
                    continue;
                }
                if let Some(Some(prop_name)) = ci.constructor_param_to_prop.get(i) {
                    if ci.visible_property_is_declared(prop_name) {
                        continue;
                    }
                    if let Some((_, (_, ty))) = ci.visible_property(prop_name) {
                        // An untyped property with no default starts as `Void`; feeding that
                        // back into the parameter would make the constructor assign `Void` to
                        // `Void` and lose the runtime dispatch PHP gives an untyped parameter.
                        let param_ty = if *is_ref || matches!(ty, PhpType::Void) {
                            PhpType::Mixed
                        } else {
                            ty.clone()
                        };
                        method_env.insert(pname.clone(), param_ty.clone());
                        if let Some(ci_mut) = self.classes.get_mut(&class.name) {
                            if let Some(sig) = ci_mut.methods.get_mut("__construct") {
                                if i < sig.params.len() {
                                    sig.params[i].1 = param_ty;
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Infers the return type from method body `return` statements, validates it against
    /// any declared return type hint, and writes the effective return type back into
    /// `self.classes`.
    ///
    /// Return type inference scans `method.body` for `return` statements, widens all
    /// observed types to the common supertype, and falls back to `PhpType::Void` when
    /// the body is empty. If a declared hint exists, `require_declared_return_coverage`
    /// checks for unreachable returns and `require_compatible_return_type` checks each
    /// observed return for assignability to the declared type. A `Never` declared return
    /// suppresses the compatibility check (the body is allowed to have no returns when
    /// it always throws/exits/loops). `Never` combined with a body that *does* contain
    /// return statements produces a compile error. Generic array hints are passed
    /// through as-is to preserve inference.
    ///
    /// A method body containing `yield` is a generator: calling it produces a
    /// `Generator` object regardless of what the body's `return` statements say, so
    /// generator detection short-circuits the whole inference/validation chain the
    /// same way the free-function path in `functions::resolution::signature` does.
    /// Without that short-circuit an unhinted generator method infers `void` (the
    /// body has no value return) and a `: Generator` hint trips the
    /// "must return a value on every path" coverage check.
    fn update_method_return_type(
        &mut self,
        class: &FlattenedClass,
        method: &ClassMethod,
        method_env: &TypeEnv,
        pass_errors: &mut Vec<CompileError>,
    ) {
        let mut return_infos = Vec::new();
        let mut callable_return_sigs = Vec::new();
        let mut callable_array_return_sigs = Vec::new();
        for stmt in &method.body {
            self.collect_return_infos(stmt, method_env, &mut return_infos);
            self.collect_return_callable_sigs(stmt, method_env, &mut callable_return_sigs);
            self.collect_return_callable_array_sigs(
                stmt,
                method_env,
                &mut callable_array_return_sigs,
            );
        }
        // A method sharing an inherited vtable slot with an override keeps the coercing fold:
        // a call through the ancestor reads whichever member the object carries, so the members
        // must agree on one representation, and `wider_type` would let an override that returns
        // `1` and `"c"` disagree with a parent returning only `"p"`. The slot is only looked up
        // when the two folds disagree, which takes a `string` beside another arm.
        let kept = crate::types::checker::functions::fold_inferred_return_infos(&return_infos, true);
        let coerced =
            crate::types::checker::functions::fold_inferred_return_infos(&return_infos, false);
        let raw_inferred = if kept != coerced
            && self.method_shares_override_slot(
                &class.name,
                &php_symbol_key(&method.name),
                method.is_static,
            ) {
            coerced
        } else {
            kept
        };
        let inferred_return = raw_inferred.clone().unwrap_or(PhpType::Void);
        let inferred_php_array = return_infos
            .iter()
            .any(|return_info| return_info.ty.is_php_array())
            && return_infos.iter().all(|return_info| {
                return_info.ty.is_php_array()
                    || matches!(
                        return_info.ty,
                        PhpType::Void | PhpType::Array(_) | PhpType::AssocArray { .. }
                    )
            });
        let effective_return = if crate::types::checker::yield_validation::body_contains_yield(
            &method.body,
        ) {
            match self.generator_method_return_type(class, method) {
                Ok(generator_ty) => generator_ty,
                Err(error) => {
                    pass_errors.extend(error.flatten());
                    self.current_class = None;
                    self.current_method = None;
                    self.current_method_is_static = false;
                    return;
                }
            }
        } else if let Some(type_ann) = method.return_type.as_ref() {
            match self.resolve_declared_return_type_hint(
                type_ann,
                method.span,
                &format!("Method '{}::{}'", class.name, method.name),
            ) {
                Ok(declared) => {
                    if matches!(declared, PhpType::Never)
                        && Self::body_contains_return(&method.body)
                    {
                        pass_errors.push(CompileError::new(
                            method.span,
                            &format!(
                                "Method '{}::{}' declared never must not return",
                                class.name, method.name
                            ),
                        ));
                        self.current_class = None;
                        self.current_method = None;
                        self.current_method_is_static = false;
                        return;
                    }
                    if let Err(error) = self.require_return_hint_coverage(
                        type_ann,
                        &declared,
                        &method.body,
                        method.span,
                        &format!("Method '{}::{}'", class.name, method.name),
                    ) {
                        pass_errors.extend(error.flatten());
                        self.current_class = None;
                        self.current_method = None;
                        self.current_method_is_static = false;
                        return;
                    }
                    // :never methods are allowed to have no return statements (they always throw/exit/loop).
                    let skip_compat_check = matches!(declared, PhpType::Never);
                    if !skip_compat_check {
                        for return_info in &return_infos {
                            if let Err(error) = self.require_compatible_return_hint(
                                type_ann,
                                &declared,
                                &return_info.ty,
                                return_info.has_value,
                                method.span,
                                &format!("Method '{}::{}' return type", class.name, method.name),
                            ) {
                                pass_errors.extend(error.flatten());
                                self.current_class = None;
                                self.current_method = None;
                                self.current_method_is_static = false;
                                return;
                            }
                        }
                    }
                    if Self::is_generic_array_hint(&declared) && inferred_php_array {
                        PhpType::php_array()
                    } else if Self::is_generic_array_hint(&declared)
                        && (inferred_return.is_php_array()
                            || matches!(
                                inferred_return,
                                PhpType::Array(_) | PhpType::AssocArray { .. }
                            ))
                    {
                        inferred_return
                    } else {
                        declared
                    }
                }
                Err(error) => {
                    pass_errors.extend(error.flatten());
                    self.current_class = None;
                    self.current_method = None;
                    self.current_method_is_static = false;
                    return;
                }
            }
        } else {
            inferred_return
        };
        let method_key = php_symbol_key(&method.name);
        // An untyped override family whose members return in different shapes shares `mixed`.
        let effective_return = if method.is_static || method.by_ref_return {
            effective_return
        } else {
            let unified = self.unify_untyped_override_return(
                &class.name,
                &method_key,
                method.return_type.is_some(),
                effective_return.clone(),
            );
            if unified != effective_return {
                self.widen_untyped_override_family(&class.name, &method_key);
            }
            unified
        };
        // A subclass copies the method signature before body inference runs. Calls through
        // that subclass must use the implementing method's return ABI, or a boxed result can
        // be read as a scalar even though both names dispatch to the same body.
        let mut receivers = self.method_impl_users(&class.name, &method_key, method.is_static);
        if !receivers.iter().any(|name| name == &class.name) {
            receivers.push(class.name.clone());
        }
        for name in receivers {
            let Some(ci) = self.classes.get_mut(&name) else {
                continue;
            };
            let sig = if method.is_static {
                ci.static_methods.get_mut(&method_key)
            } else {
                ci.methods.get_mut(&method_key)
            };
            if let Some(sig) = sig {
                sig.return_type = effective_return.clone();
            }
        }
        self.update_method_callable_return_metadata(
            &class.name,
            &method_key,
            method.is_static,
            &effective_return,
            &callable_return_sigs,
            &callable_array_return_sigs,
        );
    }

    /// The classes whose `method_key` dispatches to `impl_class`'s body (see
    /// `Checker::method_impl_users_index`).
    fn method_impl_users(
        &mut self,
        impl_class: &str,
        method_key: &str,
        is_static: bool,
    ) -> Vec<String> {
        let class_count = self.classes.len();
        if self
            .method_impl_users_index
            .as_ref()
            .is_none_or(|(built_for, _)| *built_for != class_count)
        {
            let mut index: std::collections::HashMap<(String, String, bool), Vec<String>> =
                std::collections::HashMap::new();
            for (name, info) in &self.classes {
                for (key, implementation) in &info.method_impl_classes {
                    index
                        .entry((implementation.clone(), key.clone(), false))
                        .or_default()
                        .push(name.clone());
                }
                for (key, implementation) in &info.static_method_impl_classes {
                    index
                        .entry((implementation.clone(), key.clone(), true))
                        .or_default()
                        .push(name.clone());
                }
            }
            self.method_impl_users_index = Some((class_count, index));
        }
        self.method_impl_users_index
            .as_ref()
            .and_then(|(_, index)| {
                index.get(&(impl_class.to_string(), method_key.to_string(), is_static))
            })
            .cloned()
            .unwrap_or_default()
    }

    /// Resolves the return type of a method whose body contains `yield`.
    ///
    /// The result is always `Generator`, because that is the object PHP hands back when
    /// the generator method is called. A declared return hint is still resolved and
    /// validated: hints that accept a `Generator` (`Generator`, `Traversable`,
    /// `iterable`, `mixed`, …) pass through, anything else is reported as an
    /// incompatible return type. Unlike the non-generator path there is no
    /// return-coverage check — a generator body legitimately has no `return` at all.
    fn generator_method_return_type(
        &mut self,
        class: &FlattenedClass,
        method: &ClassMethod,
    ) -> Result<PhpType, CompileError> {
        let generator_ty = PhpType::Object("Generator".to_string());
        if let Some(type_ann) = method.return_type.as_ref() {
            let declared = self.resolve_declared_return_type_hint(
                type_ann,
                method.span,
                &format!("Method '{}::{}'", class.name, method.name),
            )?;
            if !self.generator_return_type_accepts(&declared) {
                self.require_compatible_return_hint(
                    type_ann,
                    &declared,
                    &generator_ty,
                    true,
                    method.span,
                    &format!("Method '{}::{}' return type", class.name, method.name),
                )?;
            }
        }
        Ok(generator_ty)
    }

    /// Updates callable-return metadata on the implementing class and its inheriting views.
    fn update_method_callable_return_metadata(
        &mut self,
        class_name: &str,
        method_key: &str,
        is_static: bool,
        return_type: &PhpType,
        callable_return_sigs: &[FunctionSig],
        callable_array_return_sigs: &[FunctionSig],
    ) {
        let callable_sig = return_type.is_callable_like()
            .then(|| matching_callable_sig(callable_return_sigs))
            .flatten();
        let callable_array_sig = is_callable_array_return_type(return_type)
            .then(|| matching_callable_sig(callable_array_return_sigs))
            .flatten();
        let mut receivers = self.method_impl_users(class_name, method_key, is_static);
        if !receivers.iter().any(|name| name == class_name) {
            receivers.push(class_name.to_string());
        }
        for name in receivers {
            let Some(class_info) = self.classes.get_mut(&name) else {
                continue;
            };
            if let Some(sig) = &callable_sig {
                class_info
                    .callable_method_return_sigs
                    .insert(method_key.to_string(), sig.clone());
            } else {
                class_info.callable_method_return_sigs.remove(method_key);
            }
            if let Some(sig) = &callable_array_sig {
                class_info
                    .callable_array_method_return_sigs
                    .insert(method_key.to_string(), sig.clone());
            } else {
                class_info.callable_array_method_return_sigs.remove(method_key);
            }
        }
    }
}

/// Returns true when a method return type is a homogeneous array of callables.
fn is_callable_array_return_type(return_type: &PhpType) -> bool {
    match return_type {
        PhpType::Array(elem_ty) => elem_ty.as_ref() == &PhpType::Callable,
        PhpType::AssocArray { value, .. } => value.as_ref() == &PhpType::Callable,
        _ => false,
    }
}

/// Returns one callable signature only when every return path has the same contract.
fn matching_callable_sig(return_sigs: &[FunctionSig]) -> Option<FunctionSig> {
    let first = return_sigs.first()?.clone();
    if return_sigs.iter().all(|sig| sig == &first) {
        Some(callable_return_codegen_sig(first))
    } else {
        None
    }
}

/// Normalizes untyped mixed parameters in callable-return metadata for codegen.
fn callable_return_codegen_sig(mut sig: FunctionSig) -> FunctionSig {
    for (idx, (_, ty)) in sig.params.iter_mut().enumerate() {
        if !sig.declared_params.get(idx).copied().unwrap_or(false)
            && !sig.ref_params.get(idx).copied().unwrap_or(false)
            && matches!(ty, PhpType::Mixed)
        {
            *ty = PhpType::Int;
        }
    }
    sig
}

type MethodTables<'a> = (
    &'a std::collections::HashMap<String, FunctionSig>,
    &'a std::collections::HashMap<String, crate::parser::ast::Visibility>,
    &'a std::collections::HashMap<String, String>,
);

/// The instance or static method signature, visibility and implementing-class tables.
fn method_tables(info: &crate::types::ClassInfo, is_static: bool) -> MethodTables<'_> {
    if is_static {
        (&info.static_methods, &info.static_method_visibilities, &info.static_method_impl_classes)
    } else {
        (&info.methods, &info.method_visibilities, &info.method_impl_classes)
    }
}

impl Checker {
    /// Returns the ancestors of `class_name`, nearest first, stopping at an unknown class or a cycle.
    fn class_ancestors(&self, class_name: &str) -> Vec<String> {
        let mut ancestors = Vec::new();
        let mut current = self.classes.get(class_name).and_then(|info| info.parent.clone());
        while let Some(name) = current {
            if name == class_name || ancestors.contains(&name) {
                break;
            }
            current = self.classes.get(&name).and_then(|info| info.parent.clone());
            ancestors.push(name);
        }
        ancestors
    }

    /// Returns true when `class_name::method_key` overrides a non-private ancestor method, or a
    /// descendant overrides it with its own body, so both members dispatch through one slot.
    ///
    /// The members of every shared slot are collected once per method pass (the class tables
    /// do not change inside a pass), so the lookup stays linear in the number of classes.
    fn method_shares_override_slot(&mut self, class_name: &str, method_key: &str, is_static: bool) -> bool {
        if self.override_slot_members.is_none() {
            self.override_slot_members = Some(self.collect_override_slot_members());
        }
        self.override_slot_members.as_ref().is_some_and(|members| {
            members.contains(&(class_name.to_string(), method_key.to_string(), is_static))
        })
    }

    /// Lists every `(implementing class, method key, is_static)` whose body shares a vtable slot
    /// with a different body: an override of a non-private ancestor method, and that ancestor.
    fn collect_override_slot_members(&self) -> std::collections::HashSet<(String, String, bool)> {
        let mut members = std::collections::HashSet::new();
        for (class_name, info) in &self.classes {
            let ancestors = self.class_ancestors(class_name);
            for is_static in [false, true] {
                let (methods, _, impl_classes) = method_tables(info, is_static);
                for method_key in methods.keys() {
                    let implementer = impl_classes.get(method_key).unwrap_or(class_name);
                    if implementer != class_name {
                        continue;
                    }
                    for ancestor in &ancestors {
                        let Some(ancestor_info) = self.classes.get(ancestor) else { continue };
                        let (ancestor_methods, visibilities, ancestor_impls) =
                            method_tables(ancestor_info, is_static);
                        if !ancestor_methods.contains_key(method_key)
                            || visibilities.get(method_key)
                                == Some(&crate::parser::ast::Visibility::Private)
                        {
                            continue;
                        }
                        let ancestor_impl = ancestor_impls.get(method_key).unwrap_or(ancestor);
                        members.insert((class_name.clone(), method_key.clone(), is_static));
                        members.insert((ancestor_impl.clone(), method_key.clone(), is_static));
                    }
                }
            }
        }
        members
    }
}
