//! Purpose:
//! Type-checks callable closures behavior.
//! Infers callable signatures and validates invocation details that affect later lowering and optimizer effects.
//!
//! Called from:
//! - `crate::types::checker::callables`
//! - `crate::types::checker::inference`
//!
//! Key details:
//! - Closure captures, first-class callable syntax, and extern calls must agree with shared call argument planning.

use crate::errors::CompileError;
use crate::names::php_symbol_key;
use crate::parser::ast::{CallableTarget, Expr, ExprKind, StaticReceiver, Stmt, StmtKind, TypeExpr};
use crate::span::Span;
use crate::types::{FunctionSig, PhpType, TypeEnv};

use super::super::Checker;

/// Holds the resolved signature components for a closure: parameters with types, captured
/// environment bindings, default value expressions, by-reference flags, and declared-param flags.
pub(crate) struct ClosureSignatureContext {
    pub params: Vec<(String, PhpType)>,
    pub param_type_exprs: Vec<Option<TypeExpr>>,
    pub env: TypeEnv,
    pub defaults: Vec<Option<Expr>>,
    pub ref_params: Vec<bool>,
    pub declared_params: Vec<bool>,
}

impl Checker {
    /// Builds the closure signature/environment, typing unannotated parameters
    /// from `contextual_param_types` when a hint is available at that position.
    ///
    /// Callback builtins that know the argument types their comparator/visitor
    /// receives (for example `usort`/`uasort` over an array of objects) pass the
    /// element type as a hint so an unannotated parameter is checked against the
    /// real value type instead of the default `Int`/`Mixed` placeholder. An
    /// explicitly annotated parameter always keeps its declared type. An untyped by-reference
    /// parameter uses canonical Mixed storage; other untyped parameters consult the hint.
    pub(crate) fn prepare_closure_signature_context_with_param_hints(
        &mut self,
        params: &[(String, Option<TypeExpr>, Option<Expr>, bool)],
        variadic: &Option<String>,
        variadic_by_ref: bool,
        variadic_type: &Option<TypeExpr>,
        captures: &[String],
        span: Span,
        env: &TypeEnv,
        contextual_param_types: &[PhpType],
    ) -> Result<ClosureSignatureContext, CompileError> {
        for cap in captures {
            if !env.contains_key(cap) {
                return Err(CompileError::new(
                    span,
                    &format!("Undefined variable in use(): ${}", cap),
                ));
            }
        }

        let mut closure_env = env.clone();
        let mut param_types = Vec::new();
        let mut param_type_exprs = Vec::new();
        let mut defaults = Vec::new();
        let mut ref_params = Vec::new();
        let mut declared_params = Vec::new();

        for (idx, (name, type_ann, default, is_ref)) in params.iter().enumerate() {
            let source_default = default;
            let owner = self.current_class.as_deref();
            let parent = owner.and_then(|owner| self.classes.get(owner))
                .and_then(|class| class.parent.as_deref());
            let default = super::super::schema::normalize_lexical_callable_default(default, owner, parent)?;
            let (env_ty, sig_ty) = match type_ann {
                Some(type_ann) => {
                    let declared_ty = self.resolve_declared_param_storage_hint(
                        type_ann,
                        span,
                        &format!("Closure parameter ${}", name),
                        *is_ref,
                    )?;
                    // A synthesized lexical-scope Error has no value to compare with
                    // the declared type. Actual value defaults keep normal validation.
                    let deferred_scope_error = default.as_ref().is_some_and(|value| matches!(value.kind, ExprKind::Throw(_)))
                        && !source_default.as_ref().is_some_and(|value| matches!(value.kind, ExprKind::Throw(_)));
                    if !deferred_scope_error {
                        self.validate_resolved_declared_default_type(
                            &declared_ty,
                            default.as_ref(),
                            span,
                            &format!("Closure parameter ${}", name),
                        )?;
                    }
                    (declared_ty.clone(), declared_ty)
                }
                None if *is_ref => (PhpType::Mixed, PhpType::Mixed),
                None => match contextual_param_types.get(idx) {
                    Some(hint) => (hint.clone(), hint.clone()),
                    // No context types it: PHP semantics are `mixed`. The body must be
                    // checked against the same Mixed the signature publishes, never an
                    // `int` placeholder that makes valid string uses fail.
                    None => (PhpType::Mixed, PhpType::Mixed),
                },
            };

            closure_env.insert(name.clone(), env_ty);
            param_types.push((name.clone(), sig_ty));
            param_type_exprs.push(type_ann.clone());
            defaults.push(default);
            ref_params.push(*is_ref);
            declared_params.push(type_ann.is_some());
        }

        if let Some(name) = variadic {
            // A closure VALUE is a callable descriptor, so its collector is always
            // descriptor-reachable and always takes the descriptor container. There is no
            // reachability question to answer here and nothing to promote later: the body and the
            // published signature are built from the same storage in one place.
            //
            // The body environment used to be seeded with `array<int>` while the signature
            // published `array<mixed>`, so the frame read boxed Mixed slots as raw integers even
            // before any named argument was involved. One binding, both sides.
            let storage = crate::types::signatures::descriptor_variadic_container();
            // The declared element hint is the SOURCE contract, not the storage: it is what
            // `$closure(...)` call sites are checked against, and dropping it (this pushed a bare
            // `None`/`false` pair) silently turned `int ...$xs` into an untyped tail that accepted
            // anything. Resolving it here also keeps a bad hint an error at the declaration.
            if let Some(type_ann) = variadic_type {
                self.resolve_declared_param_type_hint(
                    type_ann,
                    span,
                    &format!("Closure variadic parameter ${}", name),
                )?;
            }
            // A call may still hand that storage a hash. The body of a closure that can be called
            // with string keys reads it as PHP's exact `array`; see `keyed_closure_tail`.
            let body_type =
                self.closure_collector_body_type(name, variadic_by_ref, span, &storage);
            closure_env.insert(name.clone(), body_type);
            param_types.push((name.clone(), storage));
            param_type_exprs.push(variadic_type.clone());
            defaults.push(None);
            ref_params.push(variadic_by_ref);
            declared_params.push(variadic_type.is_some());
        }

        Ok(ClosureSignatureContext {
            params: param_types,
            param_type_exprs,
            env: closure_env,
            defaults,
            ref_params,
            declared_params,
        })
    }

    /// Resolves a closure signature while applying contextual types only to unannotated params.
    ///
    /// Array-callback builtins use this after checking the closure body with the same hints so
    /// invocation validation and return inference observe one consistent parameter environment.
    pub(crate) fn resolve_closure_signature_with_param_hints(
        &mut self,
        params: &[(String, Option<TypeExpr>, Option<Expr>, bool)],
        variadic: &Option<String>,
        variadic_by_ref: bool,
        variadic_type: &Option<TypeExpr>,
        return_type: &Option<TypeExpr>,
        body: &[Stmt],
        captures: &[String],
        by_ref_return: bool,
        span: Span,
        env: &TypeEnv,
        param_hints: &[PhpType],
    ) -> Result<FunctionSig, CompileError> {
        let closure_sig = self.prepare_closure_signature_context_with_param_hints(
            params,
            variadic,
            variadic_by_ref,
            variadic_type,
            captures,
            span,
            env,
            param_hints,
        )?;
        let (return_type, declared_return) =
            self.resolve_closure_return_type(body, return_type, span, &closure_sig.env)?;
        Ok(FunctionSig {
            params: closure_sig.params,
            param_type_exprs: closure_sig.param_type_exprs,
            param_attributes: Vec::new(),
            defaults: closure_sig.defaults,
            return_type,
            declared_return,
            by_ref_return,
            ref_params: closure_sig.ref_params,
            declared_params: closure_sig.declared_params,
            variadic: variadic.clone(),
            deprecation: None,
            is_generator: super::super::yield_validation::body_contains_yield(body),
        })
    }

    /// Infers the return type of a closure body by collecting all return statements, then
    /// comparing against an optional declared return type annotation. Validates coverage,
    /// compatibility, never-return constraints, and Generator yield semantics. Returns
    /// the inferred (or declared) return type and a boolean indicating whether a declared
    /// return type was present.
    pub(crate) fn resolve_closure_return_type(
        &mut self,
        body: &[Stmt],
        return_type: &Option<TypeExpr>,
        span: Span,
        env: &TypeEnv,
    ) -> Result<(PhpType, bool), CompileError> {
        if super::super::yield_validation::body_contains_yield(body) {
            self.closure_generator_spans.insert(span);
            let generator_ty = PhpType::Object("Generator".to_string());
            if let Some(type_ann) = return_type {
                let declared_ret =
                    self.resolve_declared_return_type_hint(type_ann, span, "Closure")?;
                self.require_compatible_return_hint(
                    type_ann,
                    &declared_ret,
                    &generator_ty,
                    true,
                    span,
                    "Closure return type",
                )?;
                return Ok((generator_ty, true));
            }
            return Ok((generator_ty, false));
        }

        let mut all_return_infos = Vec::new();
        for stmt in body {
            self.collect_return_infos(stmt, env, &mut all_return_infos);
        }

        if let Some(type_ann) = return_type {
            let declared_ret =
                self.resolve_declared_return_type_hint(type_ann, span, "Closure")?;
            if matches!(declared_ret, PhpType::Never) && Self::body_contains_return(body) {
                return Err(CompileError::new(
                    span,
                    "Closure declared never must not return",
                ));
            }
            self.require_return_hint_coverage(type_ann, &declared_ret, body, span, "Closure")?;
            if all_return_infos.is_empty() {
                return Ok((declared_ret, true));
            }

            for return_info in &all_return_infos {
                self.require_compatible_return_hint(
                    type_ann,
                    &declared_ret,
                    &return_info.ty,
                    return_info.has_value,
                    span,
                    "Closure return type",
                )?;
            }

            let mut inferred_return = all_return_infos[0].ty.clone();
            for return_info in &all_return_infos[1..] {
                inferred_return = Self::wider_type(&inferred_return, &return_info.ty);
            }

            Ok((
                Self::specialize_generic_array_hint(&declared_ret, &inferred_return),
                true,
            ))
        } else if all_return_infos.is_empty() {
            Ok((PhpType::Int, false))
        } else {
            let mut inferred_return = all_return_infos[0].ty.clone();
            for return_info in &all_return_infos[1..] {
                inferred_return = Self::wider_type(&inferred_return, &return_info.ty);
            }
            Ok((self.caller_visible_direct_call_return(body, inferred_return), false))
        }
    }

    /// Applies the caller-visible container rule to a closure whose body is `return <user call>;`.
    ///
    /// EIR lowering stamps exactly that body shape with the callee's
    /// `crate::types::dynamic_params::caller_visible_checker_return_type` (see
    /// `crate::ir_lower::function::direct_closure_return_expr_type`), built from the two
    /// predicates applied here: a callee with an untyped by-value parameter receives it as a
    /// boxed Mixed cell, so an array it builds from it holds Mixed elements. The checker
    /// inferred the element from the parameter placeholder instead
    /// (`int` for an untyped closure parameter), so `strlen($f("hello")[0])` was refused although
    /// lowering reads the element back as the string it is (issue #1270). Only a container is
    /// widened, and only for that shape, because only that shape is stamped this way.
    ///
    /// A container inside a union is widened too, keeping the union: a callee returning `[$v]`
    /// or `null` gives `?array<mixed>`, whose elements a `string` parameter accepts, while the
    /// boxed `Mixed` lowering stamps for that union is its codegen representation.
    fn caller_visible_direct_call_return(&self, body: &[Stmt], inferred: PhpType) -> PhpType {
        if !crate::types::dynamic_params::type_contains_container(&inferred) {
            return inferred;
        }
        let [stmt] = body else {
            return inferred;
        };
        let StmtKind::Return(Some(expr)) = &stmt.kind else {
            return inferred;
        };
        let ExprKind::FunctionCall { name, .. } = &expr.kind else {
            return inferred;
        };
        if self.builtin_call_types.contains_key(&expr.span) {
            return inferred;
        }
        let Some(signature) = self.functions.get(name.as_str()) else {
            return inferred;
        };
        if signature.declared_return
            || !crate::types::dynamic_params::signature_has_dynamic_untyped_param(signature)
        {
            return inferred;
        }
        match crate::types::dynamic_params::dynamic_param_container_php_type(&inferred) {
            // Two container members can widen to the same type; fold them back into one.
            PhpType::Union(members) => self.normalize_union_type(members),
            widened => widened,
        }
    }

    /// Extracts the callable signature from an expression that may be a closure literal,
    /// first-class callable, variable referencing a callable, array-access callable,
    /// assignment-wrapped callable, or ternary/merge chains. Returns `None` for expressions
    /// that cannot be invoked as a callable at the type-check level.
    pub(crate) fn resolve_expr_callable_sig(
        &mut self,
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<Option<FunctionSig>, CompileError> {
        match &expr.kind {
            ExprKind::Closure {
                params,
                variadic,
                variadic_by_ref,
                variadic_type,
                return_type,
                body,
                captures,
                capture_refs: _,
                by_ref_return,
                ..
            } => self
                .resolve_closure_signature_with_param_hints(
                    params,
                    variadic,
                    *variadic_by_ref,
                    variadic_type,
                    return_type,
                    body,
                    captures,
                    *by_ref_return,
                    expr.span,
                    env,
                    &[],
                )
                .map(Some),
            ExprKind::FirstClassCallable(target) => self
                .resolve_first_class_callable_sig(target, expr.span, env)
                .map(Some),
            ExprKind::FunctionCall { name, .. } => {
                let resolved_name = self
                    .canonical_function_name_folded(name.as_str())
                    .unwrap_or_else(|| name.as_str().to_string());
                Ok(self.callable_return_sigs.get(&resolved_name).cloned())
            }
            ExprKind::MethodCall { object, method, .. } => {
                self.resolve_method_return_callable_sig(object, method, env, false)
            }
            ExprKind::StaticMethodCall {
                receiver, method, ..
            } => self.resolve_static_method_return_callable_sig(receiver, method, false),
            ExprKind::Variable(var_name) => Ok(self.callable_sigs.get(var_name).cloned()),
            ExprKind::ArrayAccess { array, .. } => {
                if let ExprKind::Variable(array_name) = &array.kind {
                    Ok(self.callable_sigs.get(array_name).cloned())
                } else {
                    Ok(None)
                }
            }
            ExprKind::Assignment { value, .. } => self.resolve_expr_callable_sig(value, env),
            ExprKind::Ternary {
                then_expr,
                else_expr,
                ..
            } => self.resolve_matching_branch_callable_sig(then_expr, else_expr, env),
            ExprKind::ShortTernary { value, default }
            | ExprKind::NullCoalesce { value, default } => {
                self.resolve_matching_branch_callable_sig(value, default, env)
            }
            _ => Ok(None),
        }
    }

    /// Returns the callable target tracked for a two-element callable-array local.
    ///
    /// This is intentionally narrower than general callable-signature resolution. In
    /// particular, it does not validate the target as a zero-argument invocation and it does
    /// not classify every `Array(Mixed)` value as callable. The matching EIR path materializes
    /// this target as a descriptor before crossing a `callable` parameter boundary.
    pub(crate) fn tracked_callable_array_target(
        &self,
        expr: &Expr,
    ) -> Option<CallableTarget> {
        let ExprKind::Variable(name) = &expr.kind else {
            return None;
        };
        self.callable_array_targets.get(name).cloned()
    }

    /// Resolves a callable array that parameter lowering can materialize as a descriptor.
    ///
    /// Stored arrays need tracked target metadata. A two-element literal is also safe because
    /// lowering consumes it directly at the parameter boundary and evaluates its receiver once.
    ///
    /// The signature is opaque when the receiver's runtime class may select a static override
    /// that returns another type: the class known here then does not describe the callback.
    pub(crate) fn callable_array_param_target(
        &mut self,
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<Option<(CallableTarget, FunctionSig)>, CompileError> {
        let target = if let Some(target) = self.tracked_callable_array_target(expr) {
            target
        } else {
            let ExprKind::ArrayLiteral(items) = &expr.kind else {
                return Ok(None);
            };
            let [receiver, method] = items.as_slice() else {
                return Ok(None);
            };
            let ExprKind::StringLiteral(method) = &method.kind else {
                return Ok(None);
            };
            if let Some(receiver) = self.static_callable_array_receiver(receiver, expr.span)? {
                CallableTarget::StaticMethod {
                    receiver,
                    method: method.clone(),
                }
            } else {
                let receiver_ty = self.infer_type(receiver, env)?;
                let Some(_) = self.invokable_class_for_type(&receiver_ty) else {
                    return Ok(None);
                };
                CallableTarget::Method {
                    object: Box::new(receiver.clone()),
                    method: method.clone(),
                }
            }
        };
        if let Some((class_name, method)) = self.object_static_method_target(&target, env)? {
            // PHP resolves `[$object, 'staticMethod']` through the object's class.
            self.promote_descriptor_variadic_containers_for_receiver(&class_name, &method);
            let varies = self.static_override_changes_return(&class_name, &method);
            let target = CallableTarget::StaticMethod {
                receiver: StaticReceiver::Named(crate::names::Name::from(class_name)),
                method,
            };
            let sig = self.resolve_first_class_callable_sig(&target, expr.span, env)?;
            return Ok(Some((target, if varies { FunctionSig::opaque_callable() } else { sig })));
        }
        let sig = self.resolve_first_class_callable_sig(&target, expr.span, env)?;
        Ok(Some((target, sig)))
    }

    /// Returns the receiver's class and the method when `target` names a static method through
    /// an object, or `None` for an instance method, a class name or an unknown method.
    fn object_static_method_target(
        &mut self,
        target: &CallableTarget,
        env: &TypeEnv,
    ) -> Result<Option<(String, String)>, CompileError> {
        let CallableTarget::Method { object, method } = target else {
            return Ok(None);
        };
        let receiver_ty = self.infer_type(object, env)?;
        let Some(class_name) = self.invokable_class_for_type(&receiver_ty) else {
            return Ok(None);
        };
        let key = php_symbol_key(method);
        let is_static = self.classes.get(&class_name).is_some_and(|info| {
            !info.methods.contains_key(&key) && info.static_methods.contains_key(&key)
        });
        Ok(is_static.then(|| (class_name, method.clone())))
    }

    /// Returns whether a descendant of `class_name` gives the static `method` another return type.
    fn static_override_changes_return(&mut self, class_name: &str, method: &str) -> bool {
        let key = php_symbol_key(method);
        let returns = |checker: &Self, class: &str| {
            checker
                .classes
                .get(class)
                .and_then(|info| info.static_methods.get(&key))
                .map(|sig| sig.return_type.clone())
        };
        let base = returns(self, class_name);
        self.class_and_descendants(class_name)
            .iter()
            .any(|class| returns(self, class) != base)
    }

    /// Extracts the element callable signature from an expression that yields an array of callables.
    ///
    /// The checker stores homogeneous callable-array metadata under the array variable name.
    /// Function calls use `callable_array_return_sigs` so callers can recover the element
    /// signature without treating the function return itself as a callable.
    pub(crate) fn resolve_expr_callable_array_sig(
        &mut self,
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<Option<FunctionSig>, CompileError> {
        match &expr.kind {
            ExprKind::ArrayLiteral(elems) => {
                self.resolve_matching_callable_array_element_sig(elems.iter(), env)
            }
            ExprKind::ArrayLiteralAssoc(entries) => {
                self.resolve_matching_callable_array_element_sig(
                    entries.iter().map(|(_, value)| value),
                    env,
                )
            }
            ExprKind::FunctionCall { name, .. } => {
                let resolved_name = self
                    .canonical_function_name_folded(name.as_str())
                    .unwrap_or_else(|| name.as_str().to_string());
                Ok(self.callable_array_return_sigs.get(&resolved_name).cloned())
            }
            ExprKind::MethodCall { object, method, .. } => {
                self.resolve_method_return_callable_sig(object, method, env, true)
            }
            ExprKind::StaticMethodCall {
                receiver, method, ..
            } => self.resolve_static_method_return_callable_sig(receiver, method, true),
            ExprKind::Variable(var_name) => Ok(self.callable_sigs.get(var_name).cloned()),
            ExprKind::Assignment { value, .. } => self.resolve_expr_callable_array_sig(value, env),
            ExprKind::Ternary {
                then_expr,
                else_expr,
                ..
            } => self.resolve_matching_branch_callable_array_sig(then_expr, else_expr, env),
            ExprKind::ShortTernary { value, default }
            | ExprKind::NullCoalesce { value, default } => {
                self.resolve_matching_branch_callable_array_sig(value, default, env)
            }
            _ => Ok(None),
        }
    }

    /// Resolves one shared callable signature for all values in a callable array expression.
    fn resolve_matching_callable_array_element_sig<'a>(
        &mut self,
        values: impl Iterator<Item = &'a Expr>,
        env: &TypeEnv,
    ) -> Result<Option<FunctionSig>, CompileError> {
        let mut shared_sig: Option<FunctionSig> = None;
        let mut saw_value = false;
        for value in values {
            saw_value = true;
            let Some(sig) = self.resolve_expr_callable_sig(value, env)? else {
                return Ok(None);
            };
            match &shared_sig {
                Some(existing) if existing != &sig => return Ok(None),
                Some(_) => {}
                None => shared_sig = Some(sig),
            }
        }
        if saw_value {
            Ok(shared_sig)
        } else {
            Ok(None)
        }
    }

    /// Resolves a callable-array signature only when both branches share one element contract.
    fn resolve_matching_branch_callable_array_sig(
        &mut self,
        left: &Expr,
        right: &Expr,
        env: &TypeEnv,
    ) -> Result<Option<FunctionSig>, CompileError> {
        let Some(left_sig) = self.resolve_expr_callable_array_sig(left, env)? else {
            return Ok(None);
        };
        let Some(right_sig) = self.resolve_expr_callable_array_sig(right, env)? else {
            return Ok(None);
        };
        if left_sig == right_sig {
            Ok(Some(left_sig))
        } else {
            Ok(None)
        }
    }

    /// Resolves callable-return metadata for an instance method call expression.
    fn resolve_method_return_callable_sig(
        &mut self,
        object: &Expr,
        method: &str,
        env: &TypeEnv,
        array_return: bool,
    ) -> Result<Option<FunctionSig>, CompileError> {
        let object_ty = self.infer_type(object, env)?;
        let Some(class_name) = self.invokable_class_for_type(&object_ty) else {
            return Ok(None);
        };
        let method_key = php_symbol_key(method);
        let impl_class = self
            .classes
            .get(&class_name)
            .and_then(|class_info| class_info.method_impl_classes.get(&method_key))
            .cloned()
            .unwrap_or(class_name);
        Ok(self.method_return_callable_sig(&impl_class, &method_key, array_return))
    }

    /// Resolves callable-return metadata for a static method call expression.
    fn resolve_static_method_return_callable_sig(
        &self,
        receiver: &StaticReceiver,
        method: &str,
        array_return: bool,
    ) -> Result<Option<FunctionSig>, CompileError> {
        let Some(class_name) = self.resolve_static_method_metadata_class(receiver)? else {
            return Ok(None);
        };
        let method_key = php_symbol_key(method);
        let Some(class_info) = self.classes.get(&class_name) else {
            return Ok(None);
        };
        let impl_class = class_info
            .static_method_impl_classes
            .get(&method_key)
            .or_else(|| class_info.method_impl_classes.get(&method_key))
            .cloned()
            .unwrap_or(class_name);
        Ok(self.method_return_callable_sig(&impl_class, &method_key, array_return))
    }

    /// Looks up a stored callable-return signature in class method metadata.
    fn method_return_callable_sig(
        &self,
        class_name: &str,
        method_key: &str,
        array_return: bool,
    ) -> Option<FunctionSig> {
        let class_info = self.classes.get(class_name)?;
        if array_return {
            class_info
                .callable_array_method_return_sigs
                .get(method_key)
                .cloned()
        } else {
            class_info.callable_method_return_sigs.get(method_key).cloned()
        }
    }

    /// Resolves the concrete class whose method metadata should be inspected.
    fn resolve_static_method_metadata_class(
        &self,
        receiver: &StaticReceiver,
    ) -> Result<Option<String>, CompileError> {
        // A receiver written `Box<int>::of()` names `Box` until instantiation renames
        // it, and this pass can run on a generic function's template body — which is
        // walked and then stripped, never instantiated.
        let receiver = &receiver.written_class_receiver();
        match receiver {
            // A generic receiver is instantiated into an ordinary named one before type checking;
            // a template has no class to reach through.
            StaticReceiver::Generic(_) => unreachable!(
                "StaticReceiver::Generic must be instantiated by generics::classes"
            ),
            StaticReceiver::Named(name) => Ok(self.resolve_class_name_for_metadata(name.as_str())),
            StaticReceiver::Self_ | StaticReceiver::Static => Ok(self.current_class.clone()),
            StaticReceiver::Dynamic(_) => Ok(None),
            StaticReceiver::Parent => {
                let Some(current_class) = self.current_class.as_ref() else {
                    return Ok(None);
                };
                Ok(self
                    .classes
                    .get(current_class)
                    .and_then(|class_info| class_info.parent.clone())
                )
            }
        }
    }

    /// Resolves a class name case-insensitively for metadata lookups.
    fn resolve_class_name_for_metadata(&self, class_name: &str) -> Option<String> {
        let class_key = php_symbol_key(class_name.trim_start_matches('\\'));
        self.classes
            .keys()
            .find(|existing| php_symbol_key(existing) == class_key)
            .cloned()
    }

    /// Resolves the callable signature for a ternary or merge branch pair by recursively
    /// resolving each branch and returning the signature only if both branches resolve to
    /// the same signature. Used for `?:` and `??` expressions whose both branches must
    /// agree on the callable type for the expression to be callable.
    fn resolve_matching_branch_callable_sig(
        &mut self,
        left: &Expr,
        right: &Expr,
        env: &TypeEnv,
    ) -> Result<Option<FunctionSig>, CompileError> {
        let Some(left_sig) = self.resolve_expr_callable_sig(left, env)? else {
            return Ok(None);
        };
        let Some(right_sig) = self.resolve_expr_callable_sig(right, env)? else {
            return Ok(None);
        };
        if left_sig == right_sig {
            Ok(Some(left_sig))
        } else {
            Ok(None)
        }
    }
}
