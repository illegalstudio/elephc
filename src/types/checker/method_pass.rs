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
                    self.patch_stream_contract_method_env(class, method, &mut method_env);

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
                        self.update_method_by_ref_param_types(class, method, &method_env);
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

    /// Patches an untyped stream-wrapper contract parameter with the type PHP documents for it.
    ///
    /// A wrapper's methods are reached through a runtime vtable with raw fixed-ABI arguments, so
    /// `normalize_method_map_for_eir` deliberately leaves their untyped parameters alone rather
    /// than widening them to boxed Mixed, which would desynchronize the dispatcher from the body.
    /// The consequence was that they kept the `Int` an untyped parameter is seeded with, and an
    /// ordinary `stream_write($data) { return strlen($data); }` — the signature the manual shows —
    /// failed to compile with `strlen() argument must be string`.
    ///
    /// The dispatcher's argument types are not unknown, only undeclared: PHP specifies them. So
    /// they are seeded here instead of widened, which leaves the fixed ABI exactly as it was and
    /// lets the body use its own arguments. Only parameters WITHOUT a type hint are touched, and
    /// only in a class that really is a wrapper — a lone `stream_write()` on an unrelated class
    /// keeps its inference, because a method name is not a contract.
    fn patch_stream_contract_method_env(
        &mut self,
        class: &FlattenedClass,
        method: &ClassMethod,
        method_env: &mut TypeEnv,
    ) {
        let Some(ci) = self.classes.get(&class.name).cloned() else {
            return;
        };
        if !declares_stream_wrapper_marker(&ci) && !declares_stream_filter_marker(&ci) {
            return;
        }
        let key = crate::names::php_symbol_key(&method.name);
        let Some(contract) = stream_wrapper_contract_param_types(&key) else {
            return;
        };
        for (i, (pname, type_ann, _, _)) in method.params.iter().enumerate() {
            if type_ann.is_some() {
                continue;
            }
            let Some(Some(ty)) = contract.get(i) else { continue };
            method_env.insert(pname.clone(), ty.clone());
            if let Some(ci_mut) = self.classes.get_mut(&class.name) {
                if let Some(sig) = ci_mut.methods.get_mut(&key) {
                    if i < sig.params.len() {
                        sig.params[i].1 = ty.clone();
                    }
                }
            }
        }
    }

    /// Pins the return type of an undeclared stream-wrapper contract method to the contract's.
    ///
    /// The wrapper's methods are reached through a runtime vtable with a FIXED ABI, and that ABI
    /// is chosen by the return type: `stream_read()` and `dir_readdir()` are read back out of the
    /// string-result pair (x1/x2 on AArch64, rax/rdx on x86_64), while every scalar return travels
    /// in the single result register. Inference does not know that, so an ordinary
    /// `stream_read($n) { return fread($this->fh, $n); }` — `fread()` answers `string|false`, so the
    /// method infers `mixed` — returned a BOXED cell where the dispatcher reads a pointer/length
    /// pair, and the wrapper handed back the box's own bytes instead of the data it read.
    ///
    /// On AArch64 the boxed cell lands in x0 while the dispatcher reads x1/x2, which the body
    /// happened to leave holding the last string it built, so the defect stayed invisible; on
    /// x86_64 the boxed cell lands in rax, which IS the pointer half of the pair, and the wrapper
    /// answered three bytes of the box. Pinning the type here converts at the return instead, so
    /// both arches hand over the same pair — the same seeding [`patch_stream_contract_method_env`]
    /// already does for the contract's PARAMETERS, and for the same reason.
    ///
    /// Only methods WITHOUT a return hint are touched, only on a class that really is a wrapper,
    /// and only when the body returns values at all: a hint is the author's own answer, a lone
    /// `stream_read()` on an unrelated class is not a contract, and a body with no value return
    /// keeps the `void` it infers rather than being promised a string it never produces.
    fn stream_contract_return_type(
        &self,
        class: &FlattenedClass,
        method: &ClassMethod,
        raw_inferred: &Option<PhpType>,
    ) -> Option<PhpType> {
        if method.is_static {
            return None;
        }
        if raw_inferred.is_none() {
            return None;
        }
        let class_info = self.classes.get(&class.name)?;
        if !declares_stream_wrapper_marker(class_info) {
            return None;
        }
        stream_wrapper_contract_return_type(
            &crate::names::php_symbol_key(&method.name),
            raw_inferred.as_ref(),
        )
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

    /// Re-types a method's BY-REFERENCE array parameters to what its body left them holding.
    ///
    /// A by-reference parameter is compiled against the CALLER's storage. When the body widens
    /// its element representation — a loop storage contract, an element write of a `Mixed` value
    /// — the caller's array is rewritten to boxed slots, and a caller still typed `array<int>`
    /// reads those boxes back as ADDRESSES: `$o->go($ints)` printed two.
    ///
    /// Only a widening is recorded, exactly as `resolve_function_signature` does for a free
    /// function. A method that merely sorts its parameter keeps the narrow element type the
    /// backend can sort.
    fn update_method_by_ref_param_types(
        &mut self,
        class: &FlattenedClass,
        method: &ClassMethod,
        method_env: &TypeEnv,
    ) {
        let widened: Vec<(usize, PhpType)> = method
            .params
            .iter()
            .enumerate()
            .filter(|(_, (_, _, _, is_ref))| *is_ref)
            .filter_map(|(index, (name, _, _, _))| {
                let exit_ty = method_env.get(name)?;
                Some((index, exit_ty.clone()))
            })
            .collect();
        if widened.is_empty() {
            return;
        }
        let key = php_symbol_key(&method.name);
        let Some(class_info) = self.classes.get_mut(&class.name) else {
            return;
        };
        let sig = if method.is_static {
            class_info.static_methods.get_mut(&key)
        } else {
            class_info.methods.get_mut(&key)
        };
        let Some(sig) = sig else {
            return;
        };
        let mut recorded = Vec::new();
        for (index, exit_ty) in widened {
            let Some((_, param_ty)) = sig.params.get_mut(index) else {
                continue;
            };
            if crate::types::checker::array_element_representation_widens(param_ty, &exit_ty) {
                *param_ty = exit_ty;
                recorded.push(index);
            }
        }
        let owner = format!("{}::{}", class.name, key);
        for index in recorded {
            self.by_ref_widened_params.insert((owner.clone(), index));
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
        let raw_inferred = if return_infos.is_empty() {
            None
        } else {
            let mut widest = return_infos[0].ty.clone();
            for return_info in &return_infos[1..] {
                widest = Self::wider_type(&widest, &return_info.ty);
            }
            Some(widest)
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
                        // See the free-function site: php accepts the declaration and throws at
                        // the call. Record the message when the type can be spelled php's way;
                        // otherwise keep the refusal rather than invent a wording.
                        let qualified = format!("{}::{}", class.name, method.name);
                        match Self::fallthrough_return_type_message(&qualified, &declared) {
                            Some(message) => {
                                self.fallthrough_return_types.insert(qualified, message);
                            }
                            None => {
                                pass_errors.extend(error.flatten());
                                self.current_class = None;
                                self.current_method = None;
                                self.current_method_is_static = false;
                                return;
                            }
                        }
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
            self.stream_contract_return_type(class, method, &raw_inferred)
                .unwrap_or(inferred_return)
        };
        let method_key = php_symbol_key(&method.name);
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

/// Whether a class declares a method the `streamWrapper` protocol reserves.
///
/// Shares [`is_user_wrapper_marker_method`] with the EIR normalizer on purpose: the two gates
/// decide the SAME question — does the fixed raw-argument ABI apply to this class — and a class
/// only one of them accepts gets a body expecting a boxed Mixed fed a (ptr,len) pair.
///
/// [`is_user_wrapper_marker_method`]: crate::codegen_support::runtime::is_user_wrapper_marker_method
fn declares_stream_wrapper_marker(class_info: &crate::types::schema::ClassInfo) -> bool {
    class_info
        .methods
        .keys()
        .any(|key| crate::codegen_support::runtime::is_user_wrapper_marker_method(key))
}

/// Whether a class carries the userspace stream-FILTER contract.
///
/// A filter declares `filter()`; unlike the wrapper hooks the name is not reserved on its own, so
/// the class must also descend from `php_user_filter`, which is what `stream_filter_register()`
/// requires of it.
fn declares_stream_filter_marker(class_info: &crate::types::schema::ClassInfo) -> bool {
    class_info.methods.contains_key("filter")
        && class_info
            .parent
            .as_deref()
            .is_some_and(|parent| {
                crate::names::php_symbol_key(parent.trim_start_matches('\\')) == "php_user_filter"
            })
}

/// The parameter types PHP documents for each `streamWrapper` contract method.
///
/// Only methods that TAKE parameters appear; the rest need no seeding. `stream_open`'s fourth
/// parameter is by-reference `?string`, and is seeded as a string because that is what the body
/// may assign into it. Filter classes are deliberately absent: `filter()`'s first two parameters
/// are bucket brigades, which have no PHP type to seed.
fn stream_wrapper_contract_param_types(method_key: &str) -> Option<Vec<Option<PhpType>>> {
    let ints = |n: usize| vec![Some(PhpType::Int); n];
    let strs = |types: Vec<PhpType>| types.into_iter().map(Some).collect::<Vec<_>>();
    Some(match method_key {
        "stream_open" => strs(vec![PhpType::Str, PhpType::Str, PhpType::Int, PhpType::Str]),
        "stream_write" => strs(vec![PhpType::Str]),
        "stream_read" | "stream_truncate" | "stream_lock" | "stream_cast" => ints(1),
        "stream_seek" => ints(2),
        // `$arg2` is php's `mixed`: NULL for STREAM_OPTION_BLOCKING, an int for the buffer and
        // timeout options. MEASURED — `set_option(1, 0, NULL)` beside `set_option(4, 1, 500)`.
        // Only Mixed spans both, and a boxed Mixed travels in the same register an int does, so
        // the call shape is unchanged; `__rt_user_wrapper_set_option` does the boxing.
        "stream_set_option" => strs(vec![PhpType::Int, PhpType::Int, PhpType::Mixed]),
        "unlink" => strs(vec![PhpType::Str]),
        "rename" => strs(vec![PhpType::Str, PhpType::Str]),
        "url_stat" | "rmdir" | "dir_opendir" => strs(vec![PhpType::Str, PhpType::Int]),
        "mkdir" => strs(vec![PhpType::Str, PhpType::Int, PhpType::Int]),
        // A FILTER's `filter($in, $out, &$consumed, $closing)`: the first three have no PHP type
        // to pin — two bucket brigades and a by-reference counter whose ABI the dispatcher fixes
        // — but `$closing` is documented `bool`, and an untyped parameter otherwise infers Int.
        // The register value is the same 0/1 either way; the TYPE is what `var_dump($closing)`
        // renders and what `$closing === true` compares, so php printed `bool(false)` where
        // elephc printed `int(0)` and a strict comparison against `true` could never hold.
        "filter" => vec![None, None, None, Some(PhpType::Bool)],
        // `$value` carries whatever the option needs: an [mtime, atime] array for
        // STREAM_META_TOUCH, an int for ACCESS/OWNER/GROUP, a string for the
        // *_NAME options. Only Mixed spans all three, and the ABI keeps a boxed
        // Mixed in one register, so the pair-carrying `$path` stays aligned.
        "stream_metadata" => strs(vec![PhpType::Str, PhpType::Int, PhpType::Mixed]),
        _ => return None,
    })
}

/// The return type each `streamWrapper` contract method's FIXED runtime ABI is built around.
///
/// Only the slots the dispatcher reads out of the string-result pair appear. The scalar slots need
/// no entry: `bool`, `int` and a boxed `mixed` all travel in the same single result register, so an
/// inference that lands on the wrong one of those still reaches the dispatcher intact. The stat
/// slots are deliberately absent for the opposite reason — `stream_stat()`/`url_stat()` hand back a
/// boxed Mixed cell on purpose, which is why the vtable documents them as having to stay untyped.
fn stream_wrapper_contract_return_type(
    method_key: &str,
    raw_inferred: Option<&PhpType>,
) -> Option<PhpType> {
    match method_key {
        // php's own signature is `stream_read(int $count): string|false`, and the FALSE is not
        // decoration: `php_userstreamop_read` (php-src main/streams/userspace.c:605) returns -1 on
        // `IS_FALSE` BEFORE it asks `stream_eof()` at all. Pinning a body that answers `false` to
        // `string` coerced it to the empty string before the dispatcher could see it, so the
        // refusal became a successful empty read and elephc went on to ask the eof question php
        // never asks — MEASURED on `php -n` 8.5.6, a wrapper whose `stream_read` answers `false`
        // and which has no `stream_eof` prints NOTHING and answers `bool(false)`, where elephc
        // printed `Warning: fread(): C::stream_eof is not implemented! Assuming EOF`.
        //
        // ⚠️ Only a body that CAN answer false gets the union, and that restriction is measured
        // too. The union's representation is `Mixed`, which routes the read through the BOXED arm
        // of the dispatcher, and that arm converts with `__rt_mixed_cast_string` — which neither
        // calls `__toString` nor throws. Pinning EVERY `stream_read` to the union therefore broke
        // two answers that the plain `string` pin gets right, both MEASURED:
        //     stream_read returning `new stdClass`  php throws `Object of class stdClass could
        //                                           not be converted to string`; the union arm
        //                                           answered `string(0) ""`
        //     stream_read returning a __toString'd  php answers `"hello"`; the union arm answered
        //     object                                `string(0) ""`
        // Both keep the `string` pin, whose coercion happens in the CHECKER and does both things
        // correctly. Widening this further waits on the boxed arm learning php's string cast.
        "stream_read" if inferred_can_answer_false(raw_inferred) => {
            Some(PhpType::Union(vec![PhpType::Str, PhpType::False]))
        }
        "stream_read" | "dir_readdir" => Some(PhpType::Str),
        _ => None,
    }
}

/// Returns true when the inferred body type can produce php's `false`.
///
/// `False` alone is the literal `return false;`; `Bool` is a body that returns both; a union is
/// read member by member because `string|false` — php's own spelling — is the common shape.
fn inferred_can_answer_false(inferred: Option<&PhpType>) -> bool {
    match inferred {
        Some(PhpType::False | PhpType::Bool) => true,
        Some(PhpType::Union(members)) => members
            .iter()
            .any(|member| matches!(member, PhpType::False | PhpType::Bool)),
        _ => false,
    }
}
