//! Purpose:
//! Applies PHP's parameter-binding rules when a declared user-defined parameter is handed an
//! argument whose inferred type does not already satisfy it: coercive scalar binding
//! (`string $s` accepting `42`), weak `Stringable` object conversion, and callable-name
//! strings (`callable $f` accepting `"strtoupper"`).
//!
//! Called from:
//! - `crate::types::checker::functions::resolution` (user function and method calls)
//!
//! Key details:
//! - The accept/reject decision lives in `crate::types::param_binding`, shared with the
//!   matching EIR argument rewrite. This file only turns that decision into a diagnostic and
//!   registers the callable signature a bound callable string implies.
//! - Coercive binding runs *after* `types_compatible` / `type_accepts` have already failed, so
//!   it can only widen what is accepted, never narrow it.
//! - The `declare(strict_types=1)` rejection runs *before* them instead, because the widenings
//!   PHP drops in strict mode (`bool`→`int`, `int`→`bool`, …) are ones `types_compatible`
//!   already accepts on its own.
//! - A tracked callable-array local or statically resolved two-element literal may bind to
//!   `callable` only when lowering can materialize its target as a real descriptor at the same
//!   parameter boundary.

use crate::errors::CompileError;
use crate::names::php_symbol_key;
use crate::parser::ast::{Expr, ExprKind, Visibility};
use crate::span::Span;
use crate::types::param_binding::{
    classify_param_binding, gradual_object_requires_runtime_nominal_guard,
    gradual_union_requires_runtime_param_guard,
    nullable_int_requires_runtime_param_guard,
    object_requires_runtime_nominal_guard,
    param_accepts_weak_string_coercion,
    strict_param_binding_rejection, ParamBinding,
};
use crate::types::{FunctionSig, PhpType, TypeEnv};

use super::super::Checker;
use super::super::inference::php_declared_type_spelling;

impl Checker {
    /// Validates one declared parameter against an argument, allowing PHP's coercive
    /// parameter binding and callable-name strings before reporting a type mismatch.
    ///
    /// `owner` names the `(function, parameter)` pair used to register the signature of a
    /// callable-name string, so the callee can type-check invocations of that parameter the
    /// same way it does for a first-class callable. Pass `None` where that registration does
    /// not apply (variadic elements, spread-expanded positions).
    ///
    /// `by_ref` must be true for a pass-by-reference parameter. Those arguments retain a shared
    /// caller cell; boxed object references defer value validation to the entry guard.
    ///
    /// When the call site's file declared `strict_types=1`, the strict rejection runs first and
    /// no coercive binding is considered at all.
    ///
    /// # Errors
    /// Returns the standard `<context> expects <expected>, got <actual>` mismatch, extended
    /// with the PHP behaviour elephc cannot reproduce when a binding rule exists but is not
    /// statically decidable.
    pub(crate) fn require_bound_param_arg_type_checked(
        &mut self,
        expected: &PhpType,
        actual: &PhpType,
        arg: &Expr,
        env: &TypeEnv,
        context: &str,
        owner: Option<(&str, &str)>,
        by_ref: bool,
    ) -> Result<(), CompileError> {
        self.require_strict_types_param_binding(expected, actual, arg.span, context)?;
        if !by_ref && self.strict_locals {
            if let Some(detail) = self.strict_locals_static_param_contradiction(expected, actual) {
                return Err(Self::binding_mismatch_error(
                    expected, actual, arg.span, context, detail,
                ));
            }
        }
        // Null-only promoted parameters are checked before constructor ABI materialization.
        // Keep by-reference storage outside this value-binding exception.
        if !by_ref && *expected == PhpType::Void && actual.codegen_repr() == PhpType::Mixed {
            return Ok(());
        }

        if Self::types_compatible(expected, actual) || self.type_accepts(expected, actual) {
            return Ok(());
        }
        if by_ref && matches!(expected, PhpType::Object(_))
            && actual.codegen_repr() == PhpType::Mixed
            && matches!(arg.kind, crate::parser::ast::ExprKind::Variable(_))
        {
            return Ok(());
        }
        if by_ref {
            // php binds `array &$p` to a `mixed` variable and checks the value at run time.
            // The declared PHP-array union lowers to the same boxed `Mixed` cell the variable
            // already holds, so the reference needs no storage change; only the compile-time
            // contract stood in the way, and it refused a `mixed` return value handed straight
            // to such a parameter.
            //
            // A nullable or union parameter (`?array &$read`, `int|string &$v`) lowers to the
            // same boxed cell too, so a `mixed` variable binds to it on the same terms.
            if (expected.is_php_array() || expected.codegen_repr() == PhpType::Mixed)
                && matches!(actual.codegen_repr(), PhpType::Mixed)
                && matches!(arg.kind, crate::parser::ast::ExprKind::Variable(_))
            {
                return Ok(());
            }
            return self.require_compatible_arg_type(expected, actual, arg.span, context);
        }
        // Two instantiations (`Box<Dog>` for `Box<Animal>`) that `type_accepts` just refused are
        // an invariant mismatch the checker owns: a run-time nominal guard would only turn the
        // compile-time diagnostic (and its variance hint) into a late `TypeError`.
        let both_instantiations = matches!(
            (expected, actual),
            (PhpType::Object(e), PhpType::Object(a)) if e.contains('<') && a.contains('<')
        );
        if (!both_instantiations && object_requires_runtime_nominal_guard(expected, actual))
            || gradual_object_requires_runtime_nominal_guard(expected, actual)
            || nullable_int_requires_runtime_param_guard(expected, actual)
            || gradual_union_requires_runtime_param_guard(expected, actual)
            || self.nominal_boundary_narrows_to_one_class(expected, actual)
        {
            return Ok(());
        }
        // A `?int` into `string` (symfony/validator's `->setParameter('{{ limit }}',
        // $constraint->max)` once a call dropped the `null !==` narrowing): php converts the int
        // and throws its TypeError for a null. Lowering's `weak_tagged_scalar` arm
        // (`coerce_scalar_arg_to_param_storage`) is that check and cast, under the same condition.
        if !self.strict_types
            && actual.codegen_repr() == PhpType::TaggedScalar
            && crate::types::param_binding::scalar_param_cast(expected, &PhpType::Int)
                == Some(crate::parser::ast::CastType::String)
        {
            return Ok(());
        }
        if !self.strict_types && param_accepts_weak_string_coercion(expected) {
            if let PhpType::Object(class_name) = actual.codegen_repr() {
                if self.object_supports_weak_string_coercion(&class_name) {
                    return Ok(());
                }
            }
            // A union of `Stringable` objects (and null where the declaration takes it) binds
            // through the same string arm when no class-like member accepts an object as it is:
            // lowering converts each object and keeps null (`call_arg_coercion`).
            if let Some(classes) =
                crate::types::param_binding::object_union_string_binding_classes(expected, actual)
            {
                let class_members: Vec<&str> = match expected {
                    PhpType::Union(members) => members
                        .iter()
                        .filter_map(|member| match member {
                            PhpType::Object(name) => Some(name.trim_start_matches('\\')),
                            _ => None,
                        })
                        .collect(),
                    _ => Vec::new(),
                };
                let binds_through_string = classes.iter().all(|class_name| {
                    let class_name = class_name.trim_start_matches('\\');
                    self.object_supports_weak_string_coercion(class_name)
                        && !class_members.iter().any(|member| {
                            member.eq_ignore_ascii_case(class_name)
                                || self.is_subclass_of(class_name, member)
                                || self.object_type_implements_interface(class_name, member)
                        })
                });
                if binds_through_string {
                    return Ok(());
                }
            }
        }
        match classify_param_binding(expected, actual, arg) {
            ParamBinding::Identity | ParamBinding::Cast(_) | ParamBinding::Const(_) => Ok(()),
            ParamBinding::Callable(target) => {
                let sig = self
                    .resolve_first_class_callable_sig(&target, arg.span, env)
                    .map_err(|err| {
                        Self::param_binding_error(
                            expected,
                            actual,
                            arg,
                            context,
                            err.message.as_str(),
                        )
                    })?;
                self.register_bound_callable_param_sig(owner, arg.span, sig);
                Ok(())
            }
            ParamBinding::ObjectGuard => Ok(()),
            ParamBinding::Deprecated(detail)
            | ParamBinding::TypeError(detail)
            | ParamBinding::NeedsRuntimeCheck(detail) => Err(Self::param_binding_error(
                expected, actual, arg, context, &detail,
            )),
            ParamBinding::Rejected => {
                // A callable array keeps ordinary array storage until this exact boundary.
                // Accept only a tracked local or a statically resolvable two-element literal,
                // resolve its signature without invoking it, and let EIR materialize the
                // corresponding descriptor.
                if *expected == PhpType::Callable {
                    // An object whose class declares `__invoke` IS a callable: php binds it to a
                    // `callable` parameter, and the call through the parameter runs `__invoke`.
                    // Guzzle's handlers (`CurlHandler`, `StreamHandler`) are passed that way.
                    // Lowering normalizes the object to a descriptor at this same boundary.
                    if matches!(actual.codegen_repr(), PhpType::Object(_))
                        && self.invokable_class_for_type(actual).is_some()
                    {
                        let target = crate::parser::ast::CallableTarget::Method {
                            object: Box::new(arg.clone()),
                            method: "__invoke".to_string(),
                        };
                        let sig = self
                            .resolve_first_class_callable_sig(&target, arg.span, env)
                            .map_err(|err| {
                                Self::param_binding_error(
                                    expected,
                                    actual,
                                    arg,
                                    context,
                                    err.message.as_str(),
                                )
                            })?;
                        self.register_bound_callable_param_sig(owner, arg.span, sig);
                        return Ok(());
                    }
                    let Some(target) = self.callable_array_param_target(arg, env)? else {
                        return self.require_compatible_arg_type(
                            expected, actual, arg.span, context,
                        );
                    };
                    let sig = self
                        .resolve_first_class_callable_sig(&target, arg.span, env)
                        .map_err(|err| {
                            Self::param_binding_error(
                                expected,
                                actual,
                                arg,
                                context,
                                err.message.as_str(),
                            )
                        })?;
                    self.register_bound_callable_param_sig(owner, arg.span, sig);
                    return Ok(());
                }
                self.require_compatible_arg_type(expected, actual, arg.span, context)
            }
        }
    }

    /// The static contradiction `--strict-locals` refuses at a declared by-value parameter.
    ///
    /// php binds the argument when the call runs and throws a `TypeError` only if the value
    /// really is null (a `?int` local at `int`) or really is not an instance of the declared
    /// class (a `Base` local at the interface `Marker`), so the default build compiles the call
    /// and the boundary guard throws. `--strict-locals` is the static-analysis mode and keeps the
    /// refusal. A bare `mixed` argument carries no static contradiction and stays accepted.
    fn strict_locals_static_param_contradiction(
        &self,
        expected: &PhpType,
        actual: &PhpType,
    ) -> Option<&'static str> {
        match actual {
            PhpType::Union(members)
                if members.iter().any(|member| matches!(member, PhpType::Void))
                    && !Self::declared_type_accepts_null(expected)
                    // A nullable class value at a class parameter is the `ObjectGuard` binding
                    // php itself accepts in every mode; only the scalar and array shapes refuse.
                    && (matches!(
                        expected,
                        PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Str
                    ) || expected.is_php_array()) =>
            {
                Some("the value may be null here, and php throws a TypeError for null at run time")
            }
            // Another member php cannot bind to the declared scalar or class: an object or array
            // at a scalar, a scalar, array or unrelated class at a class.
            PhpType::Union(members)
                if members.iter().any(|member| match (expected, member) {
                    (PhpType::Int | PhpType::Float | PhpType::Bool, PhpType::Object(_))
                    | (
                        PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Str,
                        PhpType::Array(_) | PhpType::AssocArray { .. },
                    ) => true,
                    (PhpType::Object(expected_name), member)
                        if !expected_name.is_empty() && !expected_name.contains('<') =>
                    {
                        match member {
                            PhpType::Object(name) => {
                                !name.is_empty()
                                    && !name.contains('<')
                                    && !self.type_accepts(expected, member)
                            }
                            PhpType::Int
                            | PhpType::Float
                            | PhpType::Str
                            | PhpType::Bool
                            | PhpType::False
                            | PhpType::Array(_)
                            | PhpType::AssocArray { .. } => true,
                            _ => false,
                        }
                    }
                    _ => false,
                }) =>
            {
                Some("php throws a TypeError at run time when the value is another member of its type")
            }
            PhpType::Object(actual_name) if !actual_name.is_empty() => match expected {
                PhpType::Object(expected_name)
                    if !expected_name.is_empty()
                        && !expected_name.contains('<')
                        && !actual_name.contains('<')
                        && !self.type_accepts(expected, actual) =>
                {
                    Some("php throws a TypeError when the value is not an instance of the class at run time")
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// [`Self::require_bound_param_arg_type_checked`] with php's run-time `TypeError` substituted
    /// for a compile refusal when the mismatch is statically definite.
    ///
    /// php never refuses `f("8")` under `strict_types=1` (or `g([1])` for `function g(Foo $x)`)
    /// at compile time: the call evaluates its arguments and throws. A refusal here made the
    /// compiler hand a whole vendor file to the interpreter for code that php loads fine.
    pub(crate) fn require_bound_param_arg_type(
        &mut self,
        expected: &PhpType,
        actual: &PhpType,
        arg: &Expr,
        env: &TypeEnv,
        context: &str,
        owner: Option<(&str, &str)>,
        by_ref: bool,
    ) -> Result<(), CompileError> {
        // The argument's own span is the site key: every call shape (function, method, static,
        // constructor) binds through here, and the exception-flow analysis asks per argument.
        if !by_ref
            && crate::types::param_binding::scalar_binding_may_raise_type_error(
                expected,
                actual,
                arg,
                self.strict_types,
            )
        {
            self.binding_type_error_sites.insert(arg.span);
            self.record_binding_callee_declaration(context, arg);
        }
        // php hands a null to an INTERNAL function's or method's non-nullable scalar parameter as
        // the type's zero, with an 8.1 deprecation (`new Exception(null)`); lowering does both.
        if !by_ref && self.internal_callee_coerces_null(expected, actual, context) {
            return Ok(());
        }
        // Two classes with no subtype relation never bind, yet the checker would accept the pair
        // and leave a run-time nominal guard whose message is not php's.
        if matches!((expected, actual), (PhpType::Object(_), PhpType::Object(_)))
            && self.defer_definite_param_mismatch(expected, actual, arg, context, by_ref)
        {
            return Ok(());
        }
        match self.require_bound_param_arg_type_checked(
            expected, actual, arg, env, context, owner, by_ref,
        ) {
            Ok(()) => {
                self.forget_definite_param_mismatch(arg);
                Ok(())
            }
            Err(err) => {
                if self.defer_definite_param_mismatch(expected, actual, arg, context, by_ref)
                    || self.defer_runtime_int_coercion(expected, actual, arg, context, by_ref)
                {
                    Ok(())
                } else {
                    Err(err)
                }
            }
        }
    }

    /// Records a weak-mode string argument to an `int` parameter as php's run-time coercion and
    /// returns whether it did.
    ///
    /// php converts `f($s)` for `function f(int $n)` when the call runs: a numeric string binds,
    /// anything else is a `TypeError`. Refusing it handed whole vendor files to the interpreter
    /// (symfony's ICU polyfill `IntlDateFormatter::format()` passes a string timestamp) and cost a
    /// recompile. A float binds the same way, to `int` or `?int`: an integral value as it stands,
    /// a fractional one with php's "loses precision" deprecation, NaN, the infinities and an
    /// out-of-range value with the `TypeError` (Symfony's `LoginThrottlingListener` passes
    /// `ceil(...)`).
    pub(crate) fn defer_runtime_int_coercion(
        &mut self,
        expected: &PhpType,
        actual: &PhpType,
        arg: &Expr,
        context: &str,
        by_ref: bool,
    ) -> bool {
        if self.strict_types
            || by_ref
            || self.binding_position == 0
            || self.internal_callback_binding
            || !arg.span.identifies_a_node()
            || matches!(arg.kind, ExprKind::Spread(_))
            || !(*expected == PhpType::Int
                || (actual.codegen_repr() == PhpType::Float
                    && crate::types::param_binding::is_nullable_int(expected)))
            || !matches!(actual.codegen_repr(), PhpType::Str | PhpType::Float)
            // A float bound to `?int` is never the null arm: it converts like one bound to `int`.
            || !matches!(
                classify_param_binding(
                    if crate::types::param_binding::is_nullable_int(expected) {
                        &PhpType::Int
                    } else {
                        expected
                    },
                    actual,
                    arg,
                ),
                ParamBinding::NeedsRuntimeCheck(_)
            )
            // A float literal php deprecates (`2.5`) or refuses (`NAN`) takes the same run-time
            // conversion, which prints that deprecation or throws that TypeError when it runs.
            && !(actual.codegen_repr() == PhpType::Float
                && matches!(
                    classify_param_binding(&PhpType::Int, actual, arg),
                    ParamBinding::Deprecated(_) | ParamBinding::TypeError(_)
                ))
        {
            return false;
        }
        let Some((callee, param)) = php_callee_label(context) else {
            return false;
        };
        let callee = self.declaring_callee_label(callee);
        let internal_callee = self.callee_is_php_internal(&callee);
        let prefix = format!(
            "{}(): Argument #{} (${}) must be of type int, ",
            callee, self.binding_position, param
        );
        crate::types::checker::record_throw_access_site(
            &mut self.throw_access_sites,
            self.current_loop_storage_scope.clone(),
            arg.span,
            crate::types::ThrowAccessInfo {
                span: arg.span,
                kind: crate::types::ThrowAccessKind::CallArgumentIntCoercion {
                    prefix,
                    callee_decl: if internal_callee || callee.contains("::") { None } else {
                        self.function_decl_spans.get(&crate::names::php_symbol_key(&callee)).copied()
                    },
                    internal_callee,
                },
            },
        );
        true
    }

    /// Whether `arg` is a call to the function or method whose body is being walked: its type is
    /// the provisional `int` return seed until the body settles, which proves nothing about the
    /// value php would pass. A definite-mismatch deferral built on it threw at run time for
    /// `array_merge($imports, $this->resolve(...))` inside `resolve()`.
    pub(crate) fn argument_is_provisional_recursive_call(&self, arg: &Expr) -> bool {
        match &arg.kind {
            ExprKind::MethodCall { method, .. } => self
                .current_method
                .as_deref()
                .is_some_and(|current| current.eq_ignore_ascii_case(method)),
            ExprKind::StaticMethodCall { method, .. } => self
                .current_method
                .as_deref()
                .is_some_and(|current| current.eq_ignore_ascii_case(method)),
            ExprKind::FunctionCall { name, .. } => {
                self.resolving_functions.contains(name.as_str().trim_start_matches('\\'))
            }
            _ => false,
        }
    }

    /// Records a builtin call's argument php rejects with `TypeError` when the call runs (an
    /// array at a `string` parameter). The message is php's complete wording; the callee is
    /// internal, so lowering appends no `called in` clause.
    pub(crate) fn record_builtin_argument_type_error(
        &mut self,
        span: crate::span::Span,
        message: String,
    ) {
        crate::types::checker::record_throw_access_site(
            &mut self.throw_access_sites,
            self.current_loop_storage_scope.clone(),
            span,
            crate::types::ThrowAccessInfo {
                span,
                kind: crate::types::ThrowAccessKind::CallArgumentType {
                    message,
                    internal_callee: true,
                    callee_decl: None,
                    implementations: Vec::new(),
                },
            },
        );
    }

    /// Drops a deferred mismatch recorded for `arg` by an earlier visit of the same call: the
    /// checker re-checks bodies as types settle, and only the last visit's verdict is true.
    pub(crate) fn forget_definite_param_mismatch(&mut self, arg: &Expr) {
        if self.throw_access_sites.is_empty() {
            return;
        }
        let key = (self.current_loop_storage_scope.clone(), arg.span);
        if matches!(
            self.throw_access_sites.get(&key).map(|info| &info.kind),
            Some(
                crate::types::ThrowAccessKind::CallArgumentType { .. }
                    | crate::types::ThrowAccessKind::CallArgumentIntCoercion { .. }
            )
        ) {
            self.throw_access_sites.remove(&key);
        }
    }

    /// Records `arg` as a definite binding failure to throw at run time and returns whether it
    /// did. Only provable cases qualify: see [`Self::definite_param_mismatch_given`].
    pub(crate) fn defer_definite_param_mismatch(
        &mut self,
        expected: &PhpType,
        actual: &PhpType,
        arg: &Expr,
        context: &str,
        by_ref: bool,
    ) -> bool {
        if by_ref
            || self.binding_position == 0
            || self.internal_callback_binding
            || !arg.span.identifies_a_node()
            || matches!(arg.kind, ExprKind::Spread(_))
        {
            return false;
        }
        let Some((callee, param)) = php_callee_label(context) else {
            return false;
        };
        let Some(given) = self.definite_param_mismatch_given(expected, actual, arg) else {
            return false;
        };
        // A method call binds inside whichever override runs, and php lets an override widen a
        // parameter (`f(int $a)` in an interface, `f(mixed $a)` in an implementer): a mismatch
        // against the declared signature is only definite when nothing can override it.
        let mut implementations = Vec::new();
        if self.method_parameter_may_be_widened(&callee) {
            match self.implementation_argument_errors(&callee, actual, arg) {
                Some(found) if found.iter().any(|(_, message)| message.is_none()) => {
                    implementations = found;
                }
                // Every implementation refuses it: the call is a definite mismatch after all.
                Some(_) => {}
                None => return false,
            }
        }
        let callee = self.declaring_callee_label(callee);
        let internal_callee = self.callee_is_php_internal(&callee);
        let message = format!(
            "{}(): Argument #{} (${}) must be of type {}, {} given",
            callee,
            self.binding_position,
            param,
            if expected.is_php_array() {
                "array".to_string()
            } else {
                php_declared_type_spelling(expected)
            },
            given
        );
        crate::types::checker::record_throw_access_site(
            &mut self.throw_access_sites,
            self.current_loop_storage_scope.clone(),
            arg.span,
            crate::types::ThrowAccessInfo {
                span: arg.span,
                kind: crate::types::ThrowAccessKind::CallArgumentType {
                    message,
                    internal_callee,
                    callee_decl: if internal_callee || callee.contains("::") { None } else {
                        self.function_decl_spans.get(&crate::names::php_symbol_key(&callee)).copied()
                    },
                    implementations,
                },
            },
        );
        true
    }

    /// Returns whether a binding `TypeError`'s declaring callee label (`f`, `Class::method`)
    /// names a function or method php implements internally, whose argument errors carry no
    /// `, called in` clause.
    ///
    /// elephc supplies part of php's internal surface as injected PHP (GD's `imagepng()`, curl's
    /// `curl_exec()`, the classes of the PDO or tidy preludes), so those callees are user code to
    /// the compiler. A function counts when a compiler-generated statement declared it and the
    /// builtin contract files it as `PreludeProvided`; a method, when its class is internal.
    /// `imagepng(123)` then reads `imagepng(): Argument #1 ($image) must be of type GdImage, int
    /// given`, as in php.
    pub(in crate::types::checker) fn callee_is_php_internal(&self, callee: &str) -> bool {
        let callee = callee.trim_start_matches('\\');
        if let Some((class_name, _)) = callee.split_once("::") {
            return self.classes.get(class_name).is_some_and(|info| info.is_internal);
        }
        self.internal_function_decls.contains(&crate::names::php_symbol_key(callee))
            && elephc_builtin_contract::lookup(callee).is_some_and(|contract| {
                contract.kind == elephc_builtin_contract::BuiltinKind::PreludeProvided
                    && !contract.internal
            })
    }

    /// Rewrites `Receiver::method` to `Declaring::method`: php names the class that DECLARES the
    /// method in a binding `TypeError`, so an inherited method called on a subclass says
    /// `Parent::m()`. A name this checker cannot resolve to a class method is returned unchanged.
    /// Whether the method named by a `Class::method` callee label has an implementation or
    /// override, somewhere in the program, whose parameter types differ from the declaration's:
    /// an interface method always may (any implementer), a class method when a descendant
    /// redeclares it differently. A plain function never does.
    fn method_parameter_may_be_widened(&self, callee: &str) -> bool {
        let Some((class_name, method)) = callee.split_once("::") else {
            return false;
        };
        let key = crate::names::php_symbol_key(method);
        let class_key = crate::names::php_symbol_key(class_name.trim_start_matches('\\'));
        let is_interface = self.interfaces.keys().any(|name| crate::names::php_symbol_key(name) == class_key);
        if is_interface {
            return true;
        }
        let Some(base) = self.classes.get(class_name.trim_start_matches('\\')) else {
            return false;
        };
        let base_sig = base.methods.get(&key).or_else(|| base.static_methods.get(&key));
        self.classes.iter().any(|(name, info)| {
            if crate::names::php_symbol_key(name) == class_key {
                return false;
            }
            let mut ancestor = info.parent.as_deref();
            let mut descends = false;
            while let Some(parent) = ancestor {
                if crate::names::php_symbol_key(parent) == class_key {
                    descends = true;
                    break;
                }
                ancestor = self.classes.get(parent).and_then(|parent| parent.parent.as_deref());
            }
            if !descends {
                return false;
            }
            let own = info.methods.get(&key).or_else(|| info.static_methods.get(&key));
            match (own, base_sig) {
                (Some(own), Some(base)) => {
                    own.params.iter().map(|(_, ty)| ty).ne(base.params.iter().map(|(_, ty)| ty))
                }
                (Some(_), None) => true,
                _ => false,
            }
        })
    }

    /// For a `Class::method` callee that overrides may redeclare, what each implementation does
    /// with `arg`: its own `TypeError` message when its parameter can never accept the argument's
    /// type, `None` when it can. Keyed by the lower-cased declaring class. `None` overall when the
    /// callee is an interface method or the signatures cannot be read.
    fn implementation_argument_errors(
        &self,
        callee: &str,
        actual: &PhpType,
        arg: &Expr,
    ) -> Option<Vec<(String, Option<String>)>> {
        let (class_name, method) = callee.split_once("::")?;
        let class_name = class_name.trim_start_matches('\\');
        let key = crate::names::php_symbol_key(method);
        let class_key = crate::names::php_symbol_key(class_name);
        let mut declaring: Vec<String> = Vec::new();
        let is_interface =
            self.interfaces.keys().any(|name| crate::names::php_symbol_key(name) == class_key);
        if is_interface {
            // Every implementer (enums included) binds in its own declaration.
            for (name, info) in &self.classes {
                if !info.interfaces.iter().any(|iface| crate::names::php_symbol_key(iface) == class_key) {
                    continue;
                }
                let Some(own) = info
                    .method_declaring_classes
                    .get(&key)
                    .or_else(|| info.static_method_declaring_classes.get(&key))
                else {
                    continue;
                };
                let own = if own.is_empty() { name.clone() } else { own.trim_start_matches('\\').to_string() };
                if !declaring.iter().any(|seen| seen.eq_ignore_ascii_case(&own)) {
                    declaring.push(own);
                }
            }
            if declaring.is_empty() {
                return None;
            }
        } else {
            let base = self.classes.get(class_name)?;
            let base_declaring = base
                .method_declaring_classes
                .get(&key)
                .or_else(|| base.static_method_declaring_classes.get(&key))?;
            declaring.push(base_declaring.trim_start_matches('\\').to_string());
        }
        for (name, info) in self.classes.iter().filter(|_| !is_interface) {
            let mut ancestor = info.parent.as_deref();
            let mut descends = false;
            while let Some(parent) = ancestor {
                if crate::names::php_symbol_key(parent) == class_key {
                    descends = true;
                    break;
                }
                ancestor = self.classes.get(parent).and_then(|parent| parent.parent.as_deref());
            }
            if !descends {
                continue;
            }
            let own = info
                .method_declaring_classes
                .get(&key)
                .or_else(|| info.static_method_declaring_classes.get(&key))
                .map(|declaring| declaring.trim_start_matches('\\').to_string())
                .unwrap_or_else(|| name.clone());
            if !declaring.iter().any(|seen| seen.eq_ignore_ascii_case(&own)) {
                declaring.push(own);
            }
        }
        let position = self.binding_position.checked_sub(1)?;
        let mut found = Vec::new();
        for class in declaring {
            let info = self.classes.get(&class)?;
            let sig = info.methods.get(&key).or_else(|| info.static_methods.get(&key))?;
            let (param, expected) = sig.params.get(position)?;
            let message = self.definite_param_mismatch_given(expected, actual, arg).map(|given| {
                format!(
                    "{}::{}(): Argument #{} (${}) must be of type {}, {} given",
                    class,
                    method,
                    self.binding_position,
                    param,
                    if expected.is_php_array() {
                        "array".to_string()
                    } else {
                        php_declared_type_spelling(expected)
                    },
                    given
                )
            });
            found.push((crate::names::php_symbol_key(&class), message));
        }
        Some(found)
    }

    /// Records where the callee named by `context` is declared, keyed by the argument that binds
    /// against it, unless the site already carries another verdict.
    fn record_binding_callee_declaration(&mut self, context: &str, arg: &Expr) {
        let Some((callee, _)) = php_callee_label(context) else {
            return;
        };
        let callee = self.declaring_callee_label(callee);
        let decl = match callee.split_once("::") {
            None => self
                .function_decl_spans
                .get(&crate::names::php_symbol_key(&callee))
                .copied(),
            Some((class_name, method)) => self.classes.get(class_name).and_then(|info| {
                info.method_decls
                    .iter()
                    .find(|decl| decl.name.eq_ignore_ascii_case(method))
                    .map(|decl| decl.span)
            }),
        };
        let Some(decl) = decl else {
            return;
        };
        if !decl.is_from_source() {
            return;
        }
        // A synthesized argument carries no span of its own, so no record can be keyed by it
        // without attaching to every node that shares the dummy span; such a binding keeps the
        // call-site line.
        if arg.span.line == 0 {
            return;
        }
        let key = (self.current_loop_storage_scope.clone(), arg.span);
        if self.throw_access_sites.contains_key(&key) {
            return;
        }
        crate::types::checker::record_throw_access_site(
            &mut self.throw_access_sites,
            key.0,
            arg.span,
            crate::types::ThrowAccessInfo {
                span: arg.span,
                kind: crate::types::ThrowAccessKind::CallArgumentDeclaration { decl },
            },
        );
    }

    /// Whether `actual` (statically null) binds to the non-nullable scalar parameter `expected` of
    /// an internal callee the way php does: the zero value of the type plus a deprecation.
    pub(crate) fn internal_callee_coerces_null(
        &self,
        expected: &PhpType,
        actual: &PhpType,
        context: &str,
    ) -> bool {
        if !matches!(actual, PhpType::Void)
            || !matches!(expected, PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool)
        {
            return false;
        }
        let Some((callee, _)) = php_callee_label(context) else {
            return false;
        };
        let callee = self.declaring_callee_label(callee);
        callee.contains("::") && self.callee_is_php_internal(&callee)
    }

    fn declaring_callee_label(&self, callee: String) -> String {
        let Some((class_name, method)) = callee.split_once("::") else {
            return callee;
        };
        let key = crate::names::php_symbol_key(method);
        let declaring = self.classes.get(class_name).and_then(|info| {
            info.method_declaring_classes
                .get(&key)
                .or_else(|| info.static_method_declaring_classes.get(&key))
        });
        match declaring {
            Some(declaring) => format!("{}::{}", declaring.trim_start_matches('\\'), method),
            None => callee,
        }
    }

    /// Returns php's name for the value's type when binding `actual` to `expected` can never
    /// succeed at run time, whatever the value turns out to be.
    ///
    /// Deliberately narrow: the static type must pin down the run-time kind. Under
    /// `strict_types=1` that is any scalar pair php does not convert. In either mode it is an
    /// array, a scalar or a literal `null` handed to a class or array parameter, an object handed
    /// to an array parameter, and two unrelated classes (neither a subtype of the other, so no
    /// run-time subclass of the argument's class can be the parameter's class either). Anything
    /// involving an interface, a union, `mixed` or a boolean of unknown value stays a refusal.
    pub(crate) fn definite_param_mismatch_given(
        &self,
        expected: &PhpType,
        actual: &PhpType,
        arg: &Expr,
    ) -> Option<String> {
        let literal_null = matches!(arg.kind, ExprKind::Null);
        let given_scalar = |ty: &PhpType| -> Option<String> {
            match ty {
                PhpType::Int => Some("int".to_string()),
                PhpType::Float => Some("float".to_string()),
                PhpType::Str => Some("string".to_string()),
                PhpType::Bool => match arg.kind {
                    ExprKind::BoolLiteral(true) => Some("true".to_string()),
                    ExprKind::BoolLiteral(false) => Some("false".to_string()),
                    _ => None,
                },
                // The literal `false` singleton (`$v->isValid($s, false, true)` in Symfony's
                // `EmailValidator`, on a branch egulias/email-validator 4 never reaches).
                PhpType::False => Some("false".to_string()),
                _ => None,
            }
        };
        let actual_is_array =
            actual.is_php_array() || matches!(actual, PhpType::Array(_) | PhpType::AssocArray { .. });
        if self.strict_types && strict_param_binding_rejection(expected, actual).is_some() {
            return given_scalar(actual);
        }
        // Weak mode: a string or float LITERAL php refuses at an `int`/`float` parameter (the
        // non-numeric `"x"`, `"42abc"`, NAN, an out-of-range spelling) is a certain run-time
        // `TypeError`, not a compile refusal. A numeric literal never reaches this arm: it binds
        // (`f("5")` is 5) or deprecates, and `classify_param_binding` says which.
        if !self.strict_types
            && !self.strict_locals
            && matches!(expected, PhpType::Int | PhpType::Float)
            && matches!(arg.kind, ExprKind::StringLiteral(_) | ExprKind::FloatLiteral(_))
            && matches!(actual, PhpType::Str | PhpType::Float)
            && matches!(
                classify_param_binding(expected, actual, arg),
                ParamBinding::TypeError(_)
            )
        {
            return given_scalar(actual);
        }
        let given = if literal_null {
            "null".to_string()
        } else if actual_is_array {
            "array".to_string()
        } else if let Some(scalar) = given_scalar(actual) {
            scalar
        } else if let PhpType::Object(name) = actual {
            if name.is_empty() {
                return None;
            }
            name.clone()
        } else {
            return None;
        };
        match expected {
            PhpType::Object(expected_name) if !expected_name.is_empty() => {
                let PhpType::Object(actual_name) = actual else {
                    return Some(given);
                };
                if literal_null {
                    return Some(given);
                }
                let both_classes = self.classes.contains_key(expected_name.as_str())
                    && self.classes.contains_key(actual_name.as_str())
                    && !self.interfaces.contains_key(expected_name.as_str())
                    && !self.interfaces.contains_key(actual_name.as_str());
                let related = self.is_subclass_of(expected_name, actual_name)
                    || self.is_subclass_of(actual_name, expected_name)
                    || expected_name == actual_name;
                // An instantiation (`Box<Dog>`) is an elephc extension, not a php class: whether
                // `Box<Dog>` binds `Box<Animal>` is the checker's variance rule, which accepts
                // `+T` widenings and refuses invariant mismatches at COMPILE time. Deferring
                // would throw at run time for the former and silence the latter's diagnostic.
                let instantiation = expected_name.contains('<') || actual_name.contains('<');
                (both_classes && !instantiation && !related).then_some(given)
            }
            expected if expected.is_php_array() => {
                if actual_is_array {
                    None
                } else {
                    Some(given)
                }
            }
            // An array never converts to a scalar, in either binding mode: `fs([1])` for
            // `string $s` is a certain run-time `TypeError`, not a compile refusal.
            PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool
                if actual_is_array && !literal_null =>
            {
                Some(given)
            }
            PhpType::Union(members)
                if actual_is_array
                    && !literal_null
                    && members.iter().any(|member| {
                        matches!(member, PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool)
                    })
                    && members.iter().all(|member| {
                        matches!(
                            member,
                            PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool | PhpType::Void
                        )
                    }) =>
            {
                Some(given)
            }
            _ => None,
        }
    }

    /// Returns whether a concrete object type can participate in PHP's weak object-to-string
    /// parameter conversion.
    ///
    /// Explicit `Stringable` implementation is authoritative. A public, string-returning
    /// `__toString` is checked directly as well because PHP grants `Stringable` implicitly,
    /// while the checker may validate a call before its final implicit-interface enrichment.
    pub(crate) fn object_supports_weak_string_coercion(&self, class_name: &str) -> bool {
        if self.object_type_implements_interface(class_name, "Stringable") {
            return true;
        }
        let method_key = php_symbol_key("__toString");
        let mut current = Some(class_name);
        while let Some(candidate) = current {
            let Some(class_info) = self.classes.get(candidate) else {
                return false;
            };
            if class_info
                .methods
                .get(&method_key)
                .is_some_and(|sig| sig.return_type == PhpType::Str)
                && class_info.method_visibilities.get(&method_key) == Some(&Visibility::Public)
            {
                return true;
            }
            current = class_info.parent.as_deref();
        }
        false
    }

    /// Rejects a declared-parameter argument that `declare(strict_types=1)` forbids at this
    /// call site.
    ///
    /// No-op unless the statement being checked came from a file that declared the directive,
    /// and no-op for every conversion PHP still performs in strict mode (the `int`→`float`
    /// widening and every non-scalar declared type). It is called from the coercive binding
    /// path *and* from the call surfaces that never had coercive binding — declared variadic
    /// element types and the sig-based closure/first-class-callable path — so the directive
    /// reaches every declared parameter, not only the coercively bound ones.
    ///
    /// # Errors
    /// Returns the standard `<context> expects <expected>, got <actual>` mismatch extended with
    /// the `TypeError` PHP would throw at run time.
    pub(crate) fn require_strict_types_param_binding(
        &self,
        expected: &PhpType,
        actual: &PhpType,
        span: Span,
        context: &str,
    ) -> Result<(), CompileError> {
        if !self.strict_types {
            return Ok(());
        }
        match strict_param_binding_rejection(expected, actual) {
            Some(detail) => Err(Self::binding_mismatch_error(
                expected, actual, span, context, &detail,
            )),
            None => Ok(()),
        }
    }

    /// Returns the strict-call validation signature for Tidy's deliberately widened adapters.
    ///
    /// The injected prelude declares `$config` and `$encoding` as `mixed` so its runtime
    /// adapters can reproduce internal Tidy's weak scalar coercion and TypeError ordering.
    /// Under `declare(strict_types=1)` PHP's internal parameter parser still rejects scalars
    /// against `array|string|null` and `?string`; restore those contract types for the
    /// checker's strict validation only, leaving weak-mode runtime behavior untouched.
    pub(crate) fn tidy_strict_adapter_signature(
        &self,
        function: Option<&str>,
        owner: Option<&str>,
        callee_desc: Option<&str>,
        sig: &FunctionSig,
    ) -> Option<FunctionSig> {
        if !self.strict_types {
            return None;
        }
        let tidy_function = function.is_some_and(|name| {
            matches!(
                name.trim_start_matches('\\').to_ascii_lowercase().as_str(),
                "tidy_parse_string" | "tidy_parse_file" | "tidy_repair_string" | "tidy_repair_file"
            )
        });
        let tidy_method = owner
            .zip(callee_desc)
            .is_some_and(|(owner, callee_desc)| self.tidy_prelude_declares_method(owner, callee_desc));
        if !tidy_function && !tidy_method {
            return None;
        }
        let mut adjusted = sig.clone();
        let mut changed = false;
        for (name, ty) in &mut adjusted.params {
            if *ty != PhpType::Mixed {
                continue;
            }
            if name.eq_ignore_ascii_case("config") {
                *ty = self.normalize_union_type(vec![
                    PhpType::php_array(),
                    PhpType::Str,
                    PhpType::Void,
                ]);
                changed = true;
            } else if name.eq_ignore_ascii_case("encoding") {
                *ty = self.normalize_union_type(vec![PhpType::Str, PhpType::Void]);
                changed = true;
            }
        }
        changed.then_some(adjusted)
    }

    /// Returns whether `callee_desc` names a method declared by the injected `tidy` class.
    ///
    /// A subclass receiver may inherit the prelude adapter or override/add its own methods.
    /// The declaring-class table distinguishes the two: only methods whose implementation
    /// class is `tidy` get the contract-type strict check.
    fn tidy_prelude_declares_method(&self, owner: &str, callee_desc: &str) -> bool {
        let Some((_, method)) = callee_desc.rsplit_once("::") else {
            return false;
        };
        let method = method.trim_matches(|character: char| {
            !character.is_ascii_alphanumeric() && character != '_'
        });
        if method.is_empty() {
            return false;
        }
        let Some(class_info) = self.classes.get(owner.trim_start_matches('\\')) else {
            return false;
        };
        let key = crate::names::php_symbol_key(method);
        let declares = |declaring: Option<&String>| {
            declaring.is_some_and(|declaring| declaring.trim_start_matches('\\').eq_ignore_ascii_case("tidy"))
        };
        declares(class_info.method_declaring_classes.get(&key))
            || declares(class_info.static_method_declaring_classes.get(&key))
    }

    /// Runs `operation` with `declare(strict_types=1)` parameter binding suspended.
    ///
    /// PHP invokes a callback handed to an internal function (`array_map`, `usort`,
    /// `array_walk`, `preg_replace_callback`, …) from the engine's own frame, which is never
    /// strict, so the calling file's directive does not reach the callback's parameters —
    /// `array_map('g', [true])` still coerces `true` into `g(int $i)` under `strict_types=1`.
    /// `call_user_func`/`call_user_func_array` are the documented exception: they forward the
    /// caller's frame and therefore stay on the strict path. Verified on PHP 8.4.20.
    pub(crate) fn with_internal_callback_binding<T>(
        &mut self,
        operation: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let outer_strict_types = self.strict_types;
        let outer_internal_callback_binding = self.internal_callback_binding;
        self.strict_types = false;
        self.internal_callback_binding = true;
        let result = operation(self);
        self.strict_types = outer_strict_types;
        self.internal_callback_binding = outer_internal_callback_binding;
        result
    }

    /// Builds the extended parameter mismatch diagnostic, appending the PHP behaviour that
    /// explains why elephc refuses the binding.
    fn param_binding_error(
        expected: &PhpType,
        actual: &PhpType,
        arg: &Expr,
        context: &str,
        detail: &str,
    ) -> CompileError {
        Self::binding_mismatch_error(expected, actual, arg.span, context, detail)
    }

    /// Formats one parameter-binding rejection at `span`, shared by the coercive and strict
    /// paths so both diagnostics read identically apart from the explanation.
    fn binding_mismatch_error(
        expected: &PhpType,
        actual: &PhpType,
        span: Span,
        context: &str,
        detail: &str,
    ) -> CompileError {
        CompileError::new(
            span,
            &format!(
                "{} expects {}, got {} — {}",
                context, expected, actual, detail
            ),
        )
    }

    /// Records the signature a bound callable-name string gives a declared `callable`
    /// parameter, so the callee resolves `$f(...)` exactly as it does for a first-class
    /// callable argument.
    fn register_bound_callable_param_sig(
        &mut self,
        owner: Option<(&str, &str)>,
        span: Span,
        sig: FunctionSig,
    ) {
        let Some((owner_name, param_name)) = owner else {
            return;
        };
        let key = (owner_name.to_string(), param_name.to_string());
        self.record_callable_param_sig(key, span, sig);
    }

    /// Records the signature the argument at `site` gives a `callable` parameter and returns
    /// whether the parameter's joined signature changed.
    ///
    /// The callee body is checked against ONE signature per parameter, so a parameter reached by
    /// closures of different shapes needs the join of all of them. Keeping only the site checked
    /// last typed `function attempt(callable $f) { return $f(); }` for the final caller's closure:
    /// `attempt(fn() => new R())` beside `attempt(fn() => true)` returned the object where a
    /// boolean was read (and the other way round), whichever call came last.
    ///
    /// Sites are keyed by span so a site re-checked with a refined signature REPLACES its own
    /// earlier answer instead of widening the join with a stale one.
    pub(crate) fn record_callable_param_sig(
        &mut self,
        key: (String, String),
        site: Span,
        sig: FunctionSig,
    ) -> bool {
        let sites = self.callable_param_site_sigs.entry(key.clone()).or_default();
        sites.insert(site, sig);
        // Span order, not the map's, so the join does not depend on hash iteration order.
        let mut ordered: Vec<(&Span, &FunctionSig)> = sites.iter().collect();
        ordered.sort_by_key(|(span, _)| (span.line, span.col, span.end_line, span.end_col));
        let mut joined = ordered[0].1.clone();
        for (_, other) in ordered.iter().skip(1) {
            joined = Self::join_callable_sigs(joined, other);
        }
        if self.callable_param_sigs.get(&key) == Some(&joined) {
            return false;
        }
        self.callable_param_sigs.insert(key, joined);
        true
    }

    /// Joins two callable signatures a parameter may be called through.
    ///
    /// Equal signatures stay as they are. Otherwise every position they disagree on becomes
    /// `mixed`, and the result keeps the longer parameter list, so the body reads the result and
    /// the arguments through the boxed representation both closures can be invoked with.
    fn join_callable_sigs(base: FunctionSig, other: &FunctionSig) -> FunctionSig {
        if &base == other {
            return base;
        }
        let (mut joined, shorter) = if other.params.len() > base.params.len() {
            (other.clone(), &base)
        } else {
            (base.clone(), other)
        };
        for (index, (_, param_ty)) in joined.params.iter_mut().enumerate() {
            if shorter.params.get(index).map(|(_, ty)| ty) != Some(&*param_ty) {
                *param_ty = PhpType::Mixed;
            }
        }
        if base.return_type != other.return_type {
            joined.return_type = PhpType::Mixed;
        }
        joined
    }

    /// Returns whether a multi-class union boundary narrows to ONE class for this argument, so the
    /// runtime nominal guard has a class to test and PHP decides the rest at the call.
    ///
    /// Gated on the same predicate the lowering uses to pick that class
    /// (`nominal_object_boundary_target_for_source`), so the two cannot disagree about which calls
    /// are accepted.
    fn nominal_boundary_narrows_to_one_class(&self, expected: &PhpType, actual: &PhpType) -> bool {
        if !matches!(
            actual.codegen_repr(),
            PhpType::Object(_) | PhpType::Mixed | PhpType::Union(_)
        ) {
            return false;
        }
        crate::types::param_binding::nominal_object_boundary_target_for_source(
            expected,
            actual,
            &|candidate, source| self.nominal_boundary_classes_are_related(candidate, source),
        )
        .is_some()
    }

    /// Returns whether two class names name the same class or one descends from the other.
    fn nominal_boundary_classes_are_related(&self, candidate: &str, source: &str) -> bool {
        if candidate.eq_ignore_ascii_case(source) {
            return true;
        }
        if !self.classes.contains_key(candidate) || !self.classes.contains_key(source) {
            return true;
        }
        self.nominal_boundary_class_descends_from(candidate, source)
            || self.nominal_boundary_class_descends_from(source, candidate)
    }

    /// Walks the parent chain of `class_name` looking for `ancestor`.
    fn nominal_boundary_class_descends_from(&self, class_name: &str, ancestor: &str) -> bool {
        let mut current = Some(class_name.to_string());
        while let Some(name) = current {
            if name.eq_ignore_ascii_case(ancestor) {
                return true;
            }
            current = self
                .classes
                .get(name.as_str())
                .and_then(|class_info| class_info.parent.clone());
        }
        false
    }
}

/// Splits a call-validator context (`Function 'ns\\f' parameter $x`, `Method C::m parameter $x`,
/// `Constructor 'C::__construct' parameter $x`) into php's callee name and the parameter name.
///
/// Returns `None` for contexts php words differently (variadic collectors, closures), which keep
/// their compile-time diagnostic.
fn php_callee_label(context: &str) -> Option<(String, String)> {
    let (head, param) = context.rsplit_once(" parameter $")?;
    if head.ends_with(" variadic") || param.contains(' ') {
        return None;
    }
    let callee = if let Some(rest) = head.strip_prefix("Function '") {
        rest.strip_suffix('\'')?.trim_start_matches('\\').to_string()
    } else if let Some(rest) = head.strip_prefix("Constructor '") {
        rest.strip_suffix('\'')?.trim_start_matches('\\').to_string()
    } else {
        let rest = ["Static method ", "Parent method ", "Self method ", "Ancestor method ", "Method "]
            .iter()
            .find_map(|prefix| head.strip_prefix(prefix))?;
        rest.trim_start_matches('\\').to_string()
    };
    if callee.is_empty() || callee.contains(' ') || callee.contains('{') {
        return None;
    }
    Some((callee, param.to_string()))
}
