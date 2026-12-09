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
use crate::names::{php_symbol_key, Name};
use crate::parser::ast::{CallableTarget, Expr, ExprKind, TypeExpr, Visibility};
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
        position: usize,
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
        if !by_ref
            && (*expected == PhpType::DeclaredCallable || expected.declares_callable())
            && matches!(actual.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
            && !matches!(arg.kind, crate::parser::ast::ExprKind::StringLiteral(_))
        {
            self.mixed_reaches_declared_callable = true;
        }
        if !by_ref && *expected == PhpType::DeclaredCallable {
            return self.require_declared_callable_arg(expected, actual, arg, env, context, owner);
        }
        if !by_ref && expected.declares_callable() {
            // `?callable`, `callable|false` and the other callable unions keep a literal name as
            // the string too, so the runtime dispatch must know it like an exact `callable`.
            self.record_declared_callable_literal_name(arg, env);
        }

        // A property reference cannot be coerced into the parameter's type the way a plain
        // value can, so PHP checks the property's CURRENT type at the call boundary and raises
        // its argument `TypeError` before the callee body runs. Record the guard whenever the
        // declared storage is not exactly the parameter representation, including a union that
        // may hold a compatible member (`int|string` for `int &$x`) and a boxed `mixed` slot.
        let mut property_place = arg;
        while let crate::parser::ast::ExprKind::NamedArg { value, .. }
        | crate::parser::ast::ExprKind::ErrorSuppress(value) = &property_place.kind
        {
            property_place = value;
        }
        // An UNTYPED slot holds whatever its last write left, and the flow type of the read
        // (`$o->p = 42` narrows it to `int`) says nothing about a write a call in between made
        // through a reference: php judges its CURRENT value at the call boundary every time.
        let untyped_property_slot = by_ref
            && matches!(
                property_place.kind,
                crate::parser::ast::ExprKind::PropertyAccess { .. }
            )
            && !matches!(expected, PhpType::Mixed)
            && crate::types::param_binding::by_ref_property_writeback_supported(expected)
            && crate::types::param_binding::by_ref_property_writeback_supported(actual)
            && self.by_ref_property_slot_is_untyped(property_place, env)?;
        if by_ref
            && matches!(
                property_place.kind,
                crate::parser::ast::ExprKind::PropertyAccess { .. }
            )
            && !matches!(expected, PhpType::Mixed)
            && crate::types::param_binding::by_ref_property_writeback_supported(expected)
            && crate::types::param_binding::by_ref_property_writeback_supported(actual)
            && (untyped_property_slot
                || matches!(actual, PhpType::Union(_) | PhpType::Mixed)
                || !Self::types_compatible(expected, actual)
                || !self.type_accepts(expected, actual))
        {
            let display = context
                .split(" parameter $")
                .next()
                .unwrap_or(context)
                .trim();
            let display = display
                .strip_prefix("Function '")
                .or_else(|| display.strip_prefix("Method '"))
                .or_else(|| display.strip_prefix("Static method "))
                .unwrap_or(display)
                .trim_end_matches('\'');
            let display = if display.starts_with("Closure") {
                "{closure}"
            } else {
                display
            };
            let param_name = context.rsplit(" parameter $").next().unwrap_or("arg");
            // The current value decides the `given` type when the storage can hold a compatible
            // member; a concrete disjoint type always throws and reports its declared type.
            let coerces_weakly = untyped_property_slot;
            // An untyped slot's current value decides the weak acceptance, even when its
            // flow-inferred type is one concrete member.
            let conditional = coerces_weakly
                || matches!(actual, PhpType::Union(_) | PhpType::Mixed)
                || actual.codegen_repr() == PhpType::Mixed
                // A declared object may hold a subclass (or the parameter may name a
                // subclass of the property's type): PHP checks the CURRENT class at the
                // call boundary instead of refusing statically.
                || matches!((expected, actual), (PhpType::Object(_), PhpType::Object(_)));
            let given = crate::types::diagnostic_names::php_type_name(actual);
            let prefix = format!(
                "{display}(): Argument #{position} (${param_name}) must be of type {}, ",
                crate::types::diagnostic_names::php_type_name(expected),
            );
            let scope = self.current_loop_storage_scope.clone();
            crate::types::checker::record_throw_access_site(
                &mut self.throw_access_sites,
                &scope,
                property_place.span,
                crate::types::ThrowAccessInfo {
                    span: property_place.span,
                    kind: crate::types::ThrowAccessKind::ReferenceArgumentType {
                        prefix,
                        expected: expected.clone(),
                        conditional,
                        coerces_weakly,
                        given,
                    },
                },
            );
            return Ok(());
        }

        // Exact scalar-to-scalar matches are the overwhelming common case and need none of
        // the union/callable/numeric probes. Keep the classification for the shapes that
        // can bind through a rewrite or a run-time guard.
        let needs_classification = self.strict_types
            || matches!(expected, PhpType::Union(_) | PhpType::Callable)
            || matches!(
                actual,
                PhpType::Union(_) | PhpType::Callable | PhpType::Mixed | PhpType::TaggedScalar
            );
        if !needs_classification
            && (Self::types_compatible(expected, actual) || self.type_accepts(expected, actual))
        {
            return Ok(());
        }
        // A union can accept the value at runtime only through the rewrite below; an
        // early `type_accepts` return would leave the raw scalar in `Mixed` storage.
        let classified = classify_param_binding(expected, actual, arg);
        let requires_binding = matches!(
            classified,
            ParamBinding::Cast(_)
                | ParamBinding::Const(_)
                | ParamBinding::Callable(_)
                | ParamBinding::Deprecated(_)
                | ParamBinding::TypeError(_)
                | ParamBinding::NeedsRuntimeCheck(_)
        );
        if !requires_binding
            && (Self::types_compatible(expected, actual) || self.type_accepts(expected, actual))
        {
            return Ok(());
        }
        // The compound-guard classifier reports `NeedsRuntimeCheck` for a union that still
        // satisfies the declared type (`int|float` into `int`). The checker accepts that
        // binding, and the ABI materializes the integer payload; only a union the checker does
        // NOT already accept needs the explicit-cast diagnostic.
        if matches!(&classified, ParamBinding::NeedsRuntimeCheck(_))
            && (Self::types_compatible(expected, actual) || self.type_accepts(expected, actual))
        {
            return Ok(());
        }
        // PHP checks an object parameter at run time. A variable holding a union that names
        // the declared class (plus scalar/array alternatives) is accepted here; EIR lowering
        // emits the instance guard and extracts the payload on the accepted branch. Only
        // re-runnable argument shapes are relaxed because that guard re-reads the variable.
        if let PhpType::Object(class_name) = expected {
            if let PhpType::Union(members) = actual {
                let expected_object = PhpType::Object(class_name.clone());
                let mentions_class = members
                    .iter()
                    .any(|member| Self::types_compatible(&expected_object, member));
                let single_object = members
                    .iter()
                    .filter(|member| matches!(member, PhpType::Object(_)))
                    .count()
                    <= 1;
                let rerunnable = matches!(
                    arg.kind,
                    crate::parser::ast::ExprKind::Variable(_)
                        | crate::parser::ast::ExprKind::This
                        | crate::parser::ast::ExprKind::BoolLiteral(_)
                        | crate::parser::ast::ExprKind::Null
                        | crate::parser::ast::ExprKind::IntLiteral(_)
                        | crate::parser::ast::ExprKind::FloatLiteral(_)
                        | crate::parser::ast::ExprKind::StringLiteral(_)
                );
                if mentions_class && single_object && rerunnable {
                    return Ok(());
                }
            }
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
            // PHP's internal `parse_str()` has an untyped by-reference result:
            // `zend_try_array_init()` replaces whatever the caller held (array, scalar,
            // object, null, or an unset variable) with the parsed array. The prelude's
            // documented `array` hint must not reject those call shapes; lowering seeds the
            // slot with the empty array the parser creates and boxes it for the call.
            //
            // A reference-bound cell shared with a closure keeps the capture's static read
            // type, so only an array cell (no storage change) or a Mixed cell (dynamic read)
            // can receive the parsed array; a captured scalar keeps the diagnostic instead
            // of misreading the replacement.
            if context.eq_ignore_ascii_case("Function 'parse_str' parameter $result") {
                if let crate::parser::ast::ExprKind::Variable(name) = &arg.kind {
                    // Only a cell shared with a closure capture or a `=&` alias keeps
                    // another static read type; an ordinary by-reference call promotion
                    // does not.
                    let shared_cell = self.by_ref_captured_locals.contains(name)
                        || self.ref_assign_aliased_locals.contains(name);
                    if !shared_cell
                        || actual.is_php_array()
                        || actual.codegen_repr() == PhpType::Mixed
                    {
                        return Ok(());
                    }
                }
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
        match classified {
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
                self.register_bound_callable_param_sig(owner, arg.span, sig)?;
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
                        self.register_bound_callable_param_sig(owner, arg.span, sig)?;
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
                    self.register_bound_callable_param_sig(owner, arg.span, sig)?;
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
        position: usize,
    ) -> Result<(), CompileError> {
        // A variadic element passes 0: its position is the one the call lowering recorded.
        let position = if position == 0 { self.binding_position } else { position };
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
        } else if !by_ref
            && (matches!(expected, PhpType::Object(name) if !name.is_empty())
                || matches!(expected, PhpType::Union(members)
                    if members.iter().any(|m| matches!(m, PhpType::Object(n) if !n.is_empty()))
                    && members.iter().all(|m| matches!(m, PhpType::Void)
                        || matches!(m, PhpType::Object(n) if !n.is_empty()))))
            && matches!(actual, PhpType::Object(_) | PhpType::Union(_) | PhpType::Mixed)
            && !self.type_accepts(expected, actual)
        {
            // A class argument that only SOME values satisfy meets a run-time class guard, whose
            // `TypeError` php raises inside the callee: lowering needs the callee's declaration.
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
            expected, actual, arg, env, context, owner, by_ref, position,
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
        let Some((callee, param)) = php_callee_label(context).or_else(|| {
            php_variadic_callee_label(context).map(|callee| (callee, String::new()))
        }) else {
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
        let param_label = if param.is_empty() { String::new() } else { format!(" (${})", param) };
        let message = format!(
            "{}(): Argument #{}{} must be of type {}, {} given",
            callee,
            self.binding_position,
            param_label,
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
            // A surface the contract crate publishes only under a cargo feature (`curl_*`) has no
            // contract in a build without it, yet its injected declarations are internal all the same.
            && elephc_builtin_contract::lookup(callee).is_none_or(|contract| {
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
        let actual_is_object = matches!(actual, PhpType::Object(name) if !name.is_empty());
        if self.strict_types && strict_param_binding_rejection(expected, actual).is_some() {
            // An array handed to a scalar declaration is the same certain run-time `TypeError`
            // under the directive as without it; php reports it when the call runs.
            return given_scalar(actual).or_else(|| {
                (actual_is_array && !literal_null).then(|| "array".to_string())
            });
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
            // `string $s` is a certain run-time `TypeError`, not a compile refusal. Neither does
            // an object to an `int`, `float` or `bool` (only `string` has `__toString()`).
            PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool
                if (actual_is_array
                    || (actual_is_object && !matches!(expected, PhpType::Str)))
                    && !literal_null =>
            {
                Some(given)
            }
            // A named class at a union of unrelated plain classes (`A|B` given `C`): a certain
            // run-time `TypeError`, as at a single class.
            PhpType::Union(members)
                if !literal_null
                    && matches!(actual, PhpType::Object(actual_name)
                        if self.classes.contains_key(actual_name.as_str())
                            && !self.interfaces.contains_key(actual_name.as_str())
                            && !actual_name.contains('<'))
                    && members.iter().any(|member| matches!(member, PhpType::Object(_)))
                    && members.iter().all(|member| match member {
                        PhpType::Void => true,
                        PhpType::Object(name) => {
                            let PhpType::Object(actual_name) = actual else { return false };
                            self.classes.contains_key(name.as_str())
                                && !self.interfaces.contains_key(name.as_str())
                                && !name.contains('<')
                                && !(self.is_subclass_of(name, actual_name)
                                    || self.is_subclass_of(actual_name, name)
                                    || name == actual_name)
                        }
                        _ => false,
                    }) =>
            {
                Some(given)
            }
            PhpType::Union(members)
                if (actual_is_array || (actual_is_object && !members.contains(&PhpType::Str)))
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

    /// Returns whether a by-reference property argument addresses an UNTYPED declaration.
    ///
    /// PHP coerces an untyped property's current value to a declared scalar by-reference
    /// parameter in weak mode; a declared property, including `mixed`, is checked against its
    /// current value without coercion.
    fn by_ref_property_slot_is_untyped(
        &mut self,
        arg: &Expr,
        env: &TypeEnv,
    ) -> Result<bool, CompileError> {
        let crate::parser::ast::ExprKind::PropertyAccess { object, property } = &arg.kind else {
            return Ok(false);
        };
        let Some((class_name, addressable)) =
            self.ref_property_slot_addressability(object, property, env)?
        else {
            return Ok(false);
        };
        Ok(addressable
            && self
                .classes
                .get(class_name.trim_start_matches('\\'))
                .is_some_and(|info| !info.visible_property_is_declared(property)))
    }

    /// Records an argument whose binding EIR lowering checks at run time, and whether a callee
    /// exception summary can contain it (it sits in a function, method, closure or class body).
    pub(crate) fn record_scalar_guard_arg_site(&mut self, span: Span) {
        self.scalar_guard_arg_sites.insert(span);
        if self.current_function.is_some()
            || self.current_method.is_some()
            || self.current_class.is_some()
            || self.closure_depth > 0
        {
            self.summary_scalar_guard_arg_sites.insert(span);
        }
    }

    /// Returns whether by-value parameter `index` declares PHP's `array` contract, alone or
    /// in a union with classes and `null`: an unpacked element bound to it is checked at run
    /// time from its value.
    pub(crate) fn by_value_array_boundary_param(sig: &crate::types::FunctionSig, index: usize) -> bool {
        sig.declared_params.get(index).copied().unwrap_or(false)
            && !sig.ref_params.get(index).copied().unwrap_or(false)
            && sig.params.get(index).is_some_and(|(_, ty)| {
                crate::types::object_boundary::declared_param_boundary(ty)
                    .is_some_and(|boundary| boundary.array)
            })
    }

    /// Records a spread whose elements bind to a declared scalar parameter at or after
    /// `param_idx`, or to an `array` contract there: they are checked at run time from their
    /// values, so the call stays observable.
    pub(crate) fn record_spread_scalar_guard_arg_site(
        &mut self,
        sig: &crate::types::FunctionSig,
        param_idx: usize,
        regular_param_count: usize,
        span: Span,
    ) {
        if (param_idx..regular_param_count).any(|index| {
            crate::types::param_binding::runtime_scalar_guard_param(sig, index).is_some()
                || Self::by_value_array_boundary_param(sig, index)
        }) {
            self.record_scalar_guard_arg_site(span);
        }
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
        &mut self,
        expected: &PhpType,
        actual: &PhpType,
        span: Span,
        context: &str,
    ) -> Result<(), CompileError> {
        // Every declared parameter binding passes through here, in both modes. EIR lowering
        // checks a `mixed`/union argument bound to a declared scalar at run time; record the
        // argument so the AST optimizer neither drops the call as pure nor prunes a
        // `catch (TypeError)` around it. Nullable and by-reference parameters are filtered
        // by lowering; recording them too only keeps a call observable.
        let scalar_guard_declaration = matches!(
            expected,
            PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool
        ) || matches!(expected, PhpType::Union(members)
            if !members.is_empty()
                && members.iter().all(|member| matches!(
                    member,
                    PhpType::Int
                        | PhpType::Float
                        | PhpType::Str
                        | PhpType::Bool
                        | PhpType::False
                        | PhpType::Void
                )));
        if scalar_guard_declaration
            && crate::types::param_binding::runtime_scalar_guard_needed(
                expected,
                actual,
                self.strict_types,
            )
        {
            self.record_scalar_guard_arg_site(span);
        }
        // A `mixed` argument bound to PHP's `array` contract is checked at run time as well
        // (`ParamBinding::ObjectGuard`). The optimizer has no entry check for an `array`
        // parameter, which a statically typed array always satisfies, so the argument is
        // recorded like a guarded scalar.
        if crate::types::object_boundary::runtime_param_boundary(expected, actual)
            .is_some_and(|boundary| boundary.array)
        {
            self.record_scalar_guard_arg_site(span);
        }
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

    /// [`Self::require_strict_types_param_binding`] for an argument whose strict mismatch php
    /// reports only when the call runs: a definite mismatch is recorded as the run-time
    /// `TypeError` (like the coercive binding path does) instead of refusing the program.
    pub(crate) fn require_strict_types_param_binding_deferred(
        &mut self,
        expected: &PhpType,
        actual: &PhpType,
        arg: &Expr,
        context: &str,
        position: usize,
    ) -> Result<bool, CompileError> {
        let Err(err) = self.require_strict_types_param_binding(expected, actual, arg.span, context)
        else {
            return Ok(false);
        };
        let outer_position = self.binding_position;
        self.binding_position = position;
        let deferred = self.defer_definite_param_mismatch(expected, actual, arg, context, false);
        self.binding_position = outer_position;
        if deferred { Ok(true) } else { Err(err) }
    }

    /// Applies `declare(strict_types=1)` to the elements of fully static positional unpacks.
    ///
    /// The planned-argument loops keep `...[0]` as one spread node and skip it, so without this
    /// pass a literal unpack bypassed the strict check that the same value passed directly gets.
    /// Only literal indexed arrays are flattened (`expand_planned_positional_spreads`); dynamic
    /// unpacks keep their runtime binding. Each element is checked against the parameter it
    /// binds, or against the declared variadic element type past the regular parameters.
    ///
    /// # Errors
    /// Returns the strict binding mismatch for the first rejected element.
    pub(crate) fn require_strict_types_static_spread_bindings(
        &mut self,
        sig: &FunctionSig,
        args: &[Expr],
        span: Span,
        caller_env: &TypeEnv,
        callee_desc: &str,
    ) -> Result<(), CompileError> {
        if !self.strict_types || !args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_))) {
            return Ok(());
        }
        let Some(expanded) = crate::types::call_args::expand_planned_positional_spreads(args) else {
            return Ok(());
        };
        let regular_param_count = crate::types::call_args::regular_param_count(sig);
        let variadic_index = crate::types::signatures::variadic_param_index(sig);
        let variadic_elem_ty = self.variadic_argument_element_type(sig, span, callee_desc)?;
        for (position, arg) in expanded.iter().enumerate() {
            let (index, expected, context) = if position < regular_param_count {
                let (name, ty) = &sig.params[position];
                (position, ty.clone(), format!("{} parameter ${}", callee_desc, name))
            } else if let (Some(index), Some(elem_ty)) = (variadic_index, variadic_elem_ty.as_ref()) {
                let name = &sig.params[index].0;
                (index, elem_ty.clone(), format!("{} variadic parameter ${}", callee_desc, name))
            } else {
                break;
            };
            if !sig.declared_params.get(index).copied().unwrap_or(false) {
                continue;
            }
            let actual = self.infer_type(arg, caller_env)?;
            if let Err(err) =
                self.require_strict_types_param_binding(&expected, &actual, arg.span, &context)
            {
                // php binds the unpacked element when the call RUNS and throws there.
                let outer_position = self.binding_position;
                self.binding_position = position + 1;
                let deferred =
                    self.defer_definite_param_mismatch(&expected, &actual, arg, &context, false);
                self.binding_position = outer_position;
                if deferred {
                    continue;
                }
                return Err(err);
            }
            // The scalar rule above only judges scalar-to-scalar pairs. A scalar, `false` or
            // `null` element unpacked into a declared type with no compatible member (`int` or
            // `false` into `array|string|null`, `null` into `string`) is a TypeError too.
            // Callable slots keep their own string binding rules and are left to the planned
            // binding.
            let scalar_actual = matches!(
                actual,
                PhpType::Int
                    | PhpType::Float
                    | PhpType::Bool
                    | PhpType::False
                    | PhpType::Str
                    | PhpType::Void
            );
            if scalar_actual && !Self::type_has_callable_member(&expected) {
                self.require_compatible_arg_type(&expected, &actual, arg.span, &context)?;
            }
        }
        Ok(())
    }

    /// Returns whether `ty` is `callable` or a union with a `callable` member.
    fn type_has_callable_member(ty: &PhpType) -> bool {
        match ty {
            PhpType::Union(members) => members.iter().any(Self::type_has_callable_member),
            other => other.codegen_repr() == PhpType::Callable,
        }
    }

    /// Returns the strict-call validation signature for prelude functions whose PHP-visible
    /// parameters are deliberately widened to `mixed`.
    ///
    /// The injected Tidy prelude declares `$config` and `$encoding` as `mixed`, and the locale
    /// prelude declares `setlocale()`'s `$locales` and `...$rest` as `mixed`, so their runtime
    /// adapters can reproduce the internal functions' weak scalar coercion and TypeError
    /// ordering. Under `declare(strict_types=1)` PHP's internal parameter parser still rejects
    /// scalars against `array|string|null` and `?string`; restore those contract types for the
    /// checker's strict validation only, leaving weak-mode runtime behavior untouched.
    pub(crate) fn prelude_strict_adapter_signature(
        &self,
        function: Option<&str>,
        owner: Option<&str>,
        callee_desc: Option<&str>,
        sig: &FunctionSig,
    ) -> Option<FunctionSig> {
        if !self.strict_types {
            return None;
        }
        let function_key = function.map(|name| name.trim_start_matches('\\').to_ascii_lowercase());
        let tidy_function = function_key.as_deref().is_some_and(|name| {
            matches!(
                name,
                "tidy_parse_string" | "tidy_parse_file" | "tidy_repair_string" | "tidy_repair_file"
            )
        });
        // A program's own global `setlocale()` replaces the prelude and keeps its declared types.
        let setlocale_function = function_key.as_deref() == Some("setlocale")
            && function
                .and_then(|name| self.fn_decls.get(name))
                .is_some_and(|decl| decl.internal_prelude);
        let tidy_method = owner
            .zip(callee_desc)
            .is_some_and(|(owner, callee_desc)| self.tidy_prelude_declares_method(owner, callee_desc));
        if !tidy_function && !tidy_method && !setlocale_function {
            return None;
        }
        let mut adjusted = sig.clone();
        let mut changed = false;
        for (name, ty) in &mut adjusted.params {
            if *ty != PhpType::Mixed {
                continue;
            }
            let array_string_or_null = if setlocale_function {
                name.eq_ignore_ascii_case("locales")
            } else {
                name.eq_ignore_ascii_case("config")
            };
            if array_string_or_null {
                *ty = self.normalize_union_type(vec![
                    PhpType::php_array(),
                    PhpType::Str,
                    PhpType::Void,
                ]);
                changed = true;
            } else if !setlocale_function && name.eq_ignore_ascii_case("encoding") {
                *ty = self.normalize_union_type(vec![PhpType::Str, PhpType::Void]);
                changed = true;
            }
        }
        // Call validation reads a declared variadic's element type from its source type
        // expression, so `...$rest` is narrowed there rather than in its collector storage type.
        if setlocale_function {
            if let Some(slot) = crate::types::signatures::variadic_param_index(&adjusted)
                .and_then(|index| adjusted.param_type_exprs.get_mut(index))
                .filter(|slot| slot.as_ref().is_some_and(Self::is_mixed_type_expr))
            {
                *slot = Some(TypeExpr::Union(vec![
                    TypeExpr::Named(Name::unqualified("array")),
                    TypeExpr::Str,
                    TypeExpr::Named(Name::unqualified("null")),
                ]));
                changed = true;
            }
        }
        changed.then_some(adjusted)
    }

    /// Returns the strict-call validation signature for a first-class callable whose target
    /// is a prelude function with widened `mixed` parameters, or `None` for any other target.
    pub(crate) fn first_class_prelude_strict_adapter_signature(
        &self,
        target: &CallableTarget,
        sig: &FunctionSig,
    ) -> Option<FunctionSig> {
        let CallableTarget::Function(name) = target else {
            return None;
        };
        let function = self
            .canonical_function_name_folded(name.as_str())
            .unwrap_or_else(|| name.as_str().to_string());
        self.prelude_strict_adapter_signature(Some(&function), None, None, sig)
    }

    /// Returns whether `type_expr` is the bare `mixed` a prelude adapter declares.
    fn is_mixed_type_expr(type_expr: &TypeExpr) -> bool {
        matches!(type_expr, TypeExpr::Named(name) if name.as_str().eq_ignore_ascii_case("mixed"))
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

    /// Runs `operation` with `declare(strict_types=1)` parameter binding suspended, and with
    /// nothing else relaxed.
    ///
    /// `forward_static_call()` and `forward_static_call_array()` call their callback from
    /// php-src's internal frame, which is never strict, but otherwise bind it as
    /// `call_user_func()` does: by value, warning for a by-reference parameter. Verified on
    /// PHP 8.5.
    pub(crate) fn with_weak_param_binding<T>(&mut self, operation: impl FnOnce(&mut Self) -> T) -> T {
        let outer_strict_types = self.strict_types;
        self.strict_types = false;
        let result = operation(self);
        self.strict_types = outer_strict_types;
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
    /// Validates one argument bound to a declared `callable` parameter.
    ///
    /// The value is stored as PHP passed it, so no argument is rewritten. A literal function or
    /// `Class::method` name and a statically resolvable callable array are still resolved
    /// here: an unknown name is a compile error, and a known target registers its signature
    /// so invocations of the parameter keep their static result type. Every other string,
    /// array, object or boxed value is left to PHP's runtime callable check.
    pub(crate) fn require_declared_callable_arg(
        &mut self,
        expected: &PhpType,
        actual: &PhpType,
        arg: &Expr,
        env: &TypeEnv,
        context: &str,
        owner: Option<(&str, &str)>,
    ) -> Result<(), CompileError> {
        let events_before = self.callable_param_record_events;
        self.bind_declared_callable_arg(expected, actual, arg, env, context, owner)?;
        // A closure or callable array was recorded (or poisoned) by the call walk before it got
        // here. Any other value (a runtime string, an object, a boxed value, a ternary of
        // names) reached the parameter without a signature, so the record must stop
        // describing the other callers' callbacks as if they were the only ones.
        if let Some((owner_name, param_name)) = owner {
            if self.callable_param_record_events == events_before
                && actual.codegen_repr() != PhpType::Callable
            {
                if self.poison_callable_param_sig((owner_name.to_string(), param_name.to_string())) {
                    self.reresolve_after_callable_record_change(owner_name)?;
                }
            }
        }
        Ok(())
    }

    /// Binds one argument to a declared `callable` parameter (see
    /// [`Self::require_declared_callable_arg`], which adds the record of an unresolved one).
    fn bind_declared_callable_arg(
        &mut self,
        expected: &PhpType,
        actual: &PhpType,
        arg: &Expr,
        env: &TypeEnv,
        context: &str,
        owner: Option<(&str, &str)>,
    ) -> Result<(), CompileError> {
        // A spread element bound through a projection (`["ucfirst", ...][0]`) is not a bare
        // literal; record what it may carry, since the projected type can be `mixed`.
        self.record_static_callable_literals(arg);
        if let Some(arms) = selected_value_arms(static_callable_argument(self, arg, env)) {
            // Each arm of `?:`, `??` or `match` is the bound value itself: a literal arm is
            // resolved like a direct literal (an unknown name is a compile error and its
            // libraries are linked). No signature is registered, since the arms may differ.
            for arm in arms {
                // An arm can itself be an assignment or `@` (`$c ? ($n = "ucfirst") : ...`).
                let value = static_callable_argument(self, arm, env);
                if matches!(value.kind, crate::parser::ast::ExprKind::StringLiteral(_))
                    || selected_value_arms(value).is_some()
                {
                    let arm_ty = if matches!(value.kind, crate::parser::ast::ExprKind::StringLiteral(_)) {
                        PhpType::Str
                    } else {
                        actual.clone()
                    };
                    self.require_declared_callable_arg(expected, &arm_ty, arm, env, context, None)?;
                }
            }
        }
        let target = match (actual.codegen_repr(), &static_callable_argument(self, arg, env).kind) {
            (PhpType::Str, crate::parser::ast::ExprKind::StringLiteral(name)) => {
                match crate::types::param_binding::callable_target_from_name(name) {
                    Some(target) => Some(target),
                    None => {
                        return Err(Self::param_binding_error(
                            expected,
                            actual,
                            arg,
                            context,
                            &format!("\"{}\" is not a valid callable name", name.escape_debug()),
                        ))
                    }
                }
            }
            (PhpType::Array(_) | PhpType::AssocArray { .. }, _) => {
                self.callable_array_param_target(arg, env)?
            }
            _ => None,
        };
        if let Some(target) = target {
            let sig = self
                .resolve_first_class_callable_sig(&target, arg.span, env)
                .map_err(|err| {
                    Self::param_binding_error(expected, actual, arg, context, err.message.as_str())
                })?;
            self.register_bound_callable_param_sig(owner, arg.span, sig)?;
            if let crate::parser::ast::CallableTarget::Function(name) = &target {
                self.declared_callable_names.insert(name.as_str().to_string());
            }
            return Ok(());
        }
        if Self::types_compatible(expected, actual) || self.type_accepts(expected, actual) {
            return Ok(());
        }
        self.require_compatible_arg_type(expected, actual, arg.span, context)
    }

    /// Records a function name written as a string literal where a declared `callable` keeps
    /// the string: a `callable` return value, or an argument for a callable union parameter.
    ///
    /// The value stays the plain string, so invoking it later resolves the name at run time;
    /// the runtime dispatch only knows builtin names written as literals where a declared
    /// callable keeps the string. An unknown name is left to the runtime `TypeError`, as PHP
    /// raises it.
    pub(crate) fn record_declared_callable_literal_name(&mut self, value: &Expr, env: &TypeEnv) {
        let value = static_callable_argument(self, value, env);
        if let Some(arms) = selected_value_arms(value) {
            // Each arm of a conditional is the value itself, so it is a certain callable.
            for arm in arms {
                self.record_declared_callable_literal_name(arm, env);
            }
            return;
        }
        if !value.span.is_from_source() {
            return;
        }
        let crate::parser::ast::ExprKind::StringLiteral(name) = &value.kind else {
            self.record_static_callable_literals(value);
            return;
        };
        if let Some(crate::parser::ast::CallableTarget::Function(function)) =
            crate::types::param_binding::callable_target_from_name(name)
        {
            // The wrapper the dispatch builds for a builtin needs its libraries linked, as
            // `name(...)` links them.
            let key = crate::names::php_symbol_key(function.as_str().trim_start_matches('\\'));
            self.require_first_class_callable_builtin_libraries(&key);
            self.declared_callable_names.insert(function.as_str().to_string());
        }
    }

    /// Validates one argument collected by a declared `callable ...$fs` variadic (or a callable
    /// union element such as `?callable ...$fs`), or one literal element of a static spread, as
    /// a regular parameter of that type binds it.
    ///
    /// An exact `callable` element resolves a literal name or callable array like a regular
    /// `callable` parameter (an unknown literal name is a compile error); a callable union
    /// element records a literal name for the runtime dispatch. A by-reference element binds a
    /// variable, never a literal, so it is left to the entry check.
    pub(crate) fn require_declared_callable_variadic_arg(
        &mut self,
        expected: &PhpType,
        actual: &PhpType,
        arg: &Expr,
        env: &TypeEnv,
        context: &str,
        by_ref: bool,
    ) -> Result<(), CompileError> {
        if by_ref {
            return Ok(());
        }
        if *expected == PhpType::DeclaredCallable {
            return self.require_declared_callable_arg(expected, actual, arg, env, context, None);
        }
        if expected.declares_callable() {
            self.record_declared_callable_literal_name(arg, env);
        }
        Ok(())
    }

    /// Lists the still open regular parameters a spread fills, from `start`, as (declared type,
    /// by-reference). An undeclared parameter reports `Mixed`, which binds no callable literal.
    pub(crate) fn declared_spread_targets(
        sig: &FunctionSig,
        start: usize,
        regular_param_count: usize,
    ) -> Vec<(PhpType, bool)> {
        (start..regular_param_count)
            .map(|index| {
                let declared = sig.declared_params.get(index).copied().unwrap_or(false);
                let ty = sig
                    .params
                    .get(index)
                    .filter(|_| declared)
                    .map_or(PhpType::Mixed, |(_, ty)| ty.clone());
                (ty, sig.ref_params.get(index).copied().unwrap_or(false))
            })
            .collect()
    }

    /// Returns whether any parameter of a call target (`regular`, then the variadic element)
    /// declares `callable`, alone or in a union.
    pub(crate) fn call_declares_callable(regular: &[(PhpType, bool)], variadic: Option<&PhpType>) -> bool {
        regular.iter().any(|(ty, _)| ty.declares_callable())
            || variadic.is_some_and(PhpType::declares_callable)
    }

    /// Records every string literal held by a static array literal behind a spread, a named
    /// argument or an access into that literal (the shape call planning gives a spread element
    /// bound to a regular parameter).
    ///
    /// This over-approximates on purpose: a later runtime key, another spread or a named argument
    /// decides which element binds where, so these names are only possible callables. They are
    /// recorded through [`Self::record_possible_callable_literal_name`], which never adds a
    /// library or prelude requirement. A bare literal argument is resolved by
    /// [`Self::require_declared_callable_arg`] instead.
    pub(crate) fn record_static_callable_literals(&mut self, expr: &Expr) {
        use crate::parser::ast::ExprKind;
        match &expr.kind {
            ExprKind::Spread(inner) => self.record_static_array_literal_elements(inner),
            ExprKind::NamedArg { value, .. } => self.record_static_callable_literals(value),
            ExprKind::ArrayAccess { array, .. } => self.record_static_array_literal_elements(array),
            // Planning binds an optional parameter filled by a spread as
            // `count($spread) > 0 ? $spread[0] : default`.
            ExprKind::Ternary { then_expr, else_expr, .. } => {
                self.record_static_callable_literal_element(then_expr);
                self.record_static_callable_literal_element(else_expr);
            }
            ExprKind::ShortTernary { value, default } => {
                self.record_static_callable_literal_element(value);
                self.record_static_callable_literal_element(default);
            }
            _ => {}
        }
    }

    /// Records the string literals of one static array literal (indexed, keyed or mixed). A
    /// bare array argument is a callable array, not a list of names, so only the spread and
    /// projection forms above reach this.
    fn record_static_array_literal_elements(&mut self, array: &Expr) {
        use crate::parser::ast::{ArrayEntry, ExprKind};
        match &array.kind {
            ExprKind::ArrayLiteral(items) => {
                for item in items {
                    self.record_static_callable_literal_element(item);
                }
            }
            ExprKind::ArrayLiteralAssoc(entries) => {
                for (_, value) in entries {
                    self.record_static_callable_literal_element(value);
                }
            }
            ExprKind::ArrayLiteralMixed(entries) => {
                for entry in entries {
                    match entry {
                        ArrayEntry::Spread(value)
                        | ArrayEntry::Keyed(_, value)
                        | ArrayEntry::Value(value)
                        | ArrayEntry::Reference(value)
                        | ArrayEntry::KeyReference(_, value) => {
                            self.record_static_callable_literal_element(value);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// Records one element of a static array literal: a string literal names a callable, and a
    /// nested spread contributes its own elements.
    fn record_static_callable_literal_element(&mut self, element: &Expr) {
        match &element.kind {
            crate::parser::ast::ExprKind::StringLiteral(_) => {
                self.record_possible_callable_literal_name(element);
            }
            crate::parser::ast::ExprKind::Spread(inner) => {
                self.record_static_array_literal_elements(inner);
            }
            _ => self.record_static_callable_literals(element),
        }
    }

    /// Records a string literal that may reach a declared callable, when linking its wrapper
    /// costs nothing beyond the wrapper itself.
    ///
    /// A spread or projection element may just as well be ordinary text for another parameter,
    /// so a builtin that needs a bridge or system library, or whose wrapper calls a prelude
    /// helper (`array_rand`, XML, GMP), is not recorded: its requirement would change what the program links (or fail to build the
    /// wrapper) for a name that may never be called. Such a builtin bound only this way stops
    /// with the runtime-only builtin error, like a name selected at run time.
    fn record_possible_callable_literal_name(&mut self, value: &Expr) {
        if let Some(name) = Self::possible_callable_literal_name(value) {
            self.declared_callable_names.insert(name);
        }
    }

    /// Records a builtin named by a string literal handed to a callee no signature resolves
    /// (a dynamic `new`, a runtime-dispatched method, a variable function).
    ///
    /// The callee may bind the literal to a declared `callable` parameter, so the builtin joins
    /// the names a declared callable resolves and its libraries and prelude helpers are linked
    /// as `name(...)` links them. Only a registry builtin counts: a user function is already
    /// among the names, and caller-scope builtins have no standalone wrapper.
    pub(crate) fn record_unresolved_callee_literal_builtin(&mut self, value: &Expr) {
        // A compiler prelude's own unresolved calls name builtins too (`preg_*` among them);
        // only the program's source decides what the binary links.
        if !value.span.is_from_source() {
            return;
        }
        let crate::parser::ast::ExprKind::StringLiteral(name) = &value.kind else {
            return;
        };
        let Some(crate::parser::ast::CallableTarget::Function(function)) =
            crate::types::param_binding::callable_target_from_name(name)
        else {
            return;
        };
        let key = crate::names::php_symbol_key(function.as_str().trim_start_matches('\\'));
        if crate::builtins::registry::lookup(&key).is_none()
            || crate::builtin_callable_prelude::is_caller_scope_builtin(&key)
        {
            return;
        }
        self.require_first_class_callable_builtin_libraries(&key);
        self.declared_callable_names.insert(function.as_str().to_string());
    }

    /// The builtin a string literal names when its wrapper costs nothing beyond itself (see
    /// [`Self::record_possible_callable_literal_name`]).
    fn possible_callable_literal_name(value: &Expr) -> Option<String> {
        // A compiler prelude's own string literals name builtins too (`"array_diff_assoc"` in
        // the operand checks); only the program's source decides which callables it declares.
        if !value.span.is_from_source() {
            return None;
        }
        let crate::parser::ast::ExprKind::StringLiteral(name) = &value.kind else {
            return None;
        };
        let Some(crate::parser::ast::CallableTarget::Function(function)) =
            crate::types::param_binding::callable_target_from_name(name)
        else {
            return None;
        };
        let key = crate::names::php_symbol_key(function.as_str().trim_start_matches('\\'));
        if crate::builtins::registry::lookup(&key).is_some_and(|def| {
            !crate::builtins::registry::builtin_requirements_are_empty(def)
                || !crate::builtins::registry::callable_wrapper_prelude_helpers(&key).is_empty()
        }) || crate::builtin_callable_prelude::is_caller_scope_builtin(&key)
        {
            return None;
        }
        Some(function.as_str().to_string())
    }

    /// Notes the builtin a list literal element names; see `list_builtin_names`.
    pub(crate) fn note_list_builtin_name(&mut self, value: &Expr) {
        if let Some(name) = Self::possible_callable_literal_name(value) {
            self.list_builtin_names.insert(name);
        }
    }

    /// Records the signature a bound callable gives the owner's parameter and, when that
    /// changes the merged record of a function already resolved, walks the callee again: its
    /// body and return type were inferred from the previous record (`return $f($s)` typed by
    /// the first caller's callback).
    fn register_bound_callable_param_sig(
        &mut self,
        owner: Option<(&str, &str)>,
        span: Span,
        sig: FunctionSig,
    ) -> Result<(), CompileError> {
        let Some((owner_name, param_name)) = owner else {
            return Ok(());
        };
        let key = (owner_name.to_string(), param_name.to_string());
        if self.record_callable_param_sig(key, span, sig) {
            self.reresolve_after_callable_record_change(owner_name)?;
        }
        Ok(())
    }

    /// Returns whether callbacks can reach function `owner` from a call the checker does not
    /// see, so one visible call site proves nothing about what its callable parameters hold.
    ///
    /// That is the case for a function named outside a direct call (string literal, literal
    /// callable argument, first-class callable: `call_user_func('f', $cb)`, `f(...)`), for an
    /// `#[Export]`ed function (a library caller supplies the callback), for a function a
    /// literal `eval` fragment calls, and for every function when an `eval` of a runtime
    /// string is present or Reflection that can invoke a function is (see
    /// `callbacks_reach_from_unseen_code`). A callee
    /// reached through a callable whose NAME is only computed at run time is not detectable
    /// here.
    fn callable_param_has_unseen_callers(&self, owner: &str) -> bool {
        if self.callbacks_reach_from_unseen_code {
            return true;
        }
        let key = crate::names::php_symbol_key(owner.trim_start_matches('\\'));
        if self.indirect_function_names.contains(&key) {
            return true;
        }
        self.fn_decls
            .get(owner)
            .is_some_and(|decl| crate::exports::attributes_mark_export(&decl.attributes))
    }

    /// Degrades a callable parameter's record because a callback bound to it has no
    /// statically known signature. Returns whether the record changed.
    pub(crate) fn poison_callable_param_sig(&mut self, key: (String, String)) -> bool {
        self.callable_param_record_events += 1;
        self.callable_param_declared_origin.remove(&key);
        self.callable_param_site_sigs.remove(&key);
        if self
            .callable_param_sigs
            .get(&key)
            .is_some_and(|existing| existing.is_opaque_callable())
        {
            return false;
        }
        self.callable_param_sigs.insert(key, FunctionSig::opaque_callable());
        true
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
    /// earlier answer instead of widening the join with a stale one. A fact recorded here must
    /// hold for EVERY callback that can reach the parameter: callbacks the checker cannot see
    /// (a function named outside a direct call, an exported function, an eval, Reflection) turn
    /// the record opaque, which readers treat as "no signature". Returns whether the record
    /// changed, so a respecialization loop converges: opaque is absorbing.
    pub(crate) fn record_callable_param_sig(
        &mut self,
        key: (String, String),
        site: Span,
        sig: FunctionSig,
    ) -> bool {
        self.callable_param_record_events += 1;
        let incoming = if self.callable_param_has_unseen_callers(&key.0) {
            FunctionSig::opaque_callable()
        } else {
            sig
        };
        let replaced_declared = self.callable_param_declared_origin.remove(&key);
        if replaced_declared {
            self.callable_param_site_sigs.remove(&key);
        }
        let sites = self.callable_param_site_sigs.entry(key.clone()).or_default();
        sites.insert(site, incoming);
        // Span order, not the map's, so the join does not depend on hash iteration order.
        let mut ordered: Vec<(&Span, &FunctionSig)> = sites.iter().collect();
        ordered.sort_by_key(|(span, _)| (span.line, span.col, span.end_line, span.end_col));
        let joined = if ordered.iter().any(|(_, other)| other.is_opaque_callable()) {
            FunctionSig::opaque_callable()
        } else {
            let mut joined = ordered[0].1.clone();
            for (_, other) in ordered.iter().skip(1) {
                joined = Self::join_callable_sigs(joined, other);
            }
            joined
        };
        if self
            .callable_param_sigs
            .get(&key)
            .is_some_and(|existing| existing.is_opaque_callable())
            && !replaced_declared
        {
            return false;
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
/// The callee php names for a VARIADIC collector context (`Function 'f' variadic parameter $rest`).
/// php words a rejected variadic argument without a parameter name (`Argument #3 must be of type
/// ...`), so only the callee is returned.
fn php_variadic_callee_label(context: &str) -> Option<String> {
    let (head, param) = context.rsplit_once(" variadic parameter $")?;
    php_callee_label(&format!("{head} parameter ${param}")).map(|(callee, _)| callee)
}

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

/// Returns the value an argument binds: through a named argument, an assignment whose result
/// is the assigned value (`apply($name = "strlen")`, `apply($box->cb = "strlen")`) or the `@`
/// operator, which all evaluate to their inner value.
///
/// Call planning wraps a keyed variadic entry as a named argument, so a literal callable name
/// written there sits behind that node too. A string-offset write evaluates to one byte, never
/// to the name it writes, so an element write is looked through only when its base is proven
/// not to be a string (see `assignment_yields_assigned_value`).
fn static_callable_argument<'e>(checker: &Checker, arg: &'e Expr, env: &TypeEnv) -> &'e Expr {
    use crate::parser::ast::ExprKind;
    match &arg.kind {
        ExprKind::NamedArg { value, .. } => static_callable_argument(checker, value, env),
        ExprKind::Assignment { target, value, result_target, .. }
            if assignment_yields_assigned_value(checker, target, result_target.is_some(), env) =>
        {
            static_callable_argument(checker, value, env)
        }
        ExprKind::ErrorSuppress(inner) => static_callable_argument(checker, inner, env),
        _ => arg,
    }
}

/// Returns whether an assignment to `target` evaluates to the value it assigns, so a literal on
/// its right-hand side is the value an enclosing argument or return binds.
///
/// A plain local and a property write do (a compound write stores the combined value, which is
/// no literal). An element write does only when its base is a local typed as an array or an
/// object, or a property declared with an array type: on a string (or on a `mixed`, union,
/// callable or untyped base that may hold one) it is a string-offset write, which evaluates to
/// the one byte it stored.
fn assignment_yields_assigned_value(
    checker: &Checker,
    target: &Expr,
    has_result_target: bool,
    env: &TypeEnv,
) -> bool {
    use crate::parser::ast::ExprKind;
    let holds_array_or_object = |ty: &PhpType| {
        ty.is_php_array() || matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Object(_))
    };
    match &target.kind {
        ExprKind::Variable(_) => !has_result_target,
        ExprKind::PropertyAccess { .. } | ExprKind::DynamicPropertyAccess { .. } => true,
        ExprKind::ArrayAccess { array, .. } => match &array.kind {
            ExprKind::Variable(name) => env.get(name).is_some_and(holds_array_or_object),
            ExprKind::PropertyAccess { object, property } => {
                let ExprKind::Variable(owner) = &object.kind else {
                    return false;
                };
                let Some(PhpType::Object(class_name)) = env.get(owner) else {
                    return false;
                };
                checker.classes.get(class_name).is_some_and(|info| {
                    info.visible_property_is_declared(property)
                        && info.visible_property(property).is_some_and(|(_, (_, ty))| {
                            ty.is_php_array() || matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. })
                        })
                })
            }
            _ => false,
        },
        _ => false,
    }
}

/// Returns the expressions a conditional can evaluate to (`?:`, `??`, `match`), or `None` for
/// any other expression. Each of them is the selected value itself, not data beside it.
pub(crate) fn selected_value_arms(expr: &Expr) -> Option<Vec<&Expr>> {
    use crate::parser::ast::ExprKind;
    match &expr.kind {
        ExprKind::Ternary { then_expr, else_expr, .. } => Some(vec![then_expr, else_expr]),
        ExprKind::ShortTernary { value, default } | ExprKind::NullCoalesce { value, default } => {
            Some(vec![value, default])
        }
        ExprKind::Match { arms, default, .. } => {
            Some(arms.iter().map(|(_, result)| result).chain(default.as_deref()).collect())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    /// Type checks one source fixture through the real frontend and returns the builtin names
    /// it records as declared callables.
    fn recorded_names(source: &str) -> std::collections::BTreeSet<String> {
        let tokens = crate::lexer::tokenize(source).expect("fixture must tokenize");
        let program = crate::parser::parse(&tokens).expect("fixture must parse");
        let program = crate::name_resolver::resolve(program).expect("fixture must resolve");
        let program = crate::func_args::desugar(program).expect("fixture must desugar");
        let program = crate::optimize::fold_constants(program);
        crate::types::check(&program).expect("fixture must type check").declared_callable_names
    }

    /// Verifies a literal behind an assignment is recorded when the assignment evaluates to it (a
    /// local, a property, an element of an array or object local, of an `array` parameter or of
    /// a property declared `array`) and not for a string-offset write, which evaluates to one
    /// byte: recording that name would link a wrapper (and its libraries) the program never
    /// calls.
    #[test]
    fn records_literals_behind_assignments_that_yield_them() {
        let names = recorded_names(
            r#"<?php
class Box { public $cb; }
function apply(callable $f): string { return (string) $f("abc"); }
function pick(): callable|string { $s = "x"; return ($s[0] = "ucfirst"); }
function named(): callable|string { return ($n = "lcfirst"); }
function held(): callable|string { $a = []; return ($a[0] = "ucwords"); }
$s = "x";
$a = [""];
$box = new Box();
echo apply($n = "strrev"), apply($s[0] = "bin2hex"), pick(), named(), held();
echo apply($a[0] = "nl2br"), apply($box->cb = "strtolower");
class Bag { public array $items = []; }
function pass(array $items): string { return apply($items[0] = "strtoupper"); }
$bag = new Bag();
echo pass([""]), apply($bag->items[0] = "lcfirst");
echo apply($argc > 0 ? ($m = "addslashes") : "trim"), apply($argc > 0 ? ($s[0] = "sha1") : "trim");
"#,
        );
        for name in ["strrev", "lcfirst", "ucwords", "nl2br", "strtolower", "strtoupper", "addslashes"] {
            assert!(names.contains(name), "missing {name} in {names:?}");
        }
        for name in ["ucfirst", "bin2hex", "sha1"] {
            assert!(!names.contains(name), "unexpected {name} in {names:?}");
        }
    }

    /// Verifies a literal handed to a `string` parameter of a function that declares a
    /// `callable` return is recorded (the string may come back as the callable), while the same
    /// call to a function returning `string` records nothing.
    #[test]
    fn records_literals_handed_to_a_callable_returning_function() {
        let names = recorded_names(
            r#"<?php
function named(string $name): callable { return $name; }
function plain(string $name): string { return $name; }
$f = named($argc > 0 ? "strtoupper" : "strtolower");
echo $f("a"), plain("ucwords");
"#,
        );
        for name in ["strtoupper", "strtolower"] {
            assert!(names.contains(name), "missing {name} in {names:?}");
        }
        assert!(!names.contains("ucwords"), "unexpected ucwords in {names:?}");
    }
}
