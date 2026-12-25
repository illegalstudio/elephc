//! Purpose:
//! Infers object constructors expression types.
//! Validates class, method, constructor, property, and magic-access contracts against schema metadata.
//!
//! Called from:
//! - `crate::types::checker::inference::objects`
//!
//! Key details:
//! - Object inference depends on flattened class metadata, visibility, inheritance, and declared property types.

use crate::errors::CompileError;
use crate::names::{php_symbol_key, Name};
use crate::parser::ast::{CallableTarget, Expr, ExprKind, StaticReceiver};
use crate::types::{fibers, FunctionSig, PhpType, TypeEnv};

use super::super::super::Checker;

mod reflection;

/// Compile-time selector accepted by `ReflectionParameter::__construct()`.
enum ReflectionParameterSelector {
    Name(String),
    Position(i64),
}

/// Compile-time function or method target accepted by `ReflectionParameter::__construct()`.
enum ReflectionParameterTarget {
    Function(String),
    Method {
        class_name: String,
        method_name: String,
    },
}

impl Checker {
    /// Infers the type of a `new Class(...)` expression.
    ///
    /// Errors on enums, interfaces, abstract classes, or undefined classes.
    /// Validates constructor visibility, normalizes named arguments, checks
    /// the callable signature, and propagates argument types to constructor
    /// properties via `propagate_constructor_arg_type`. Special-cases `Fiber`
    /// (calls `validate_fiber_constructor_args`) and reflection owners
    /// (`ReflectionClass`, `ReflectionMethod`, `ReflectionProperty`).
    pub(crate) fn infer_new_object_type(
        &mut self,
        class_name: &str,
        args: &[Expr],
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        let class_name = class_name.to_string();
        if self.enums.contains_key(class_name.as_str()) {
            return Err(CompileError::new(
                expr.span,
                &format!("Cannot instantiate enum: {}", class_name),
            ));
        }
        if self.interfaces.contains_key(class_name.as_str()) {
            return Err(CompileError::new(
                expr.span,
                &format!("Cannot instantiate interface: {}", class_name),
            ));
        }
        if !self.classes.contains_key(class_name.as_str()) {
            if self.eval_barrier_active {
                self.infer_eval_barrier_dynamic_constructor_args(args, expr, env)?;
                return Ok(PhpType::Mixed);
            }
            return Err(CompileError::new(
                expr.span,
                &format!("Undefined class: {}", class_name),
            ));
        }
        if crate::types::checker::builtin_types::RESERVED_FOR_INTERNAL_USE
            .iter()
            .any(|reserved| *reserved == class_name)
        {
            return Err(CompileError::new(
                expr.span,
                &format!(
                    "The \"{}\" class is reserved for internal use and cannot be manually instantiated",
                    class_name
                ),
            ));
        }
        // php defers an INTERNAL class's constructor argument-count error to run time, where
        // it is a catchable `ArgumentCountError` with php's own wording (`new AppendIterator(null)`
        // reports `AppendIterator::__construct() expects exactly 0 arguments, 1 given`); elephc's
        // compile-time refusal is reserved for user-declared classes. Only a spread-free positional
        // `new` takes the recorded-throw path — a spread or named argument's count is not statically
        // decidable here, so those keep the compile-time check.
        let ctor_owner = crate::types::constructor_owner(&self.classes, class_name.as_str());
        // A user-declared subclass that inherits an internal constructor defers the
        // argument-count error to run time as well (`new MyRII()` reports the internal
        // parent's `__construct` wording), so the check keys off the class that DECLARES
        // the constructor (`method_declaring_classes`), not the class being instantiated.
        let ctor_declaring_class = ctor_owner.and_then(|(_, info)| {
            info.method_declaring_classes
                .get("__construct")
                .map(String::as_str)
        });
        let ctor_owner_internal = ctor_declaring_class
            .map(|declaring| !self.class_is_user_declared(declaring))
            .unwrap_or(false);
        let ctor_sig = ctor_owner.and_then(|(_, info)| info.methods.get("__construct").cloned());
        let owner_name = ctor_declaring_class
            .map(str::to_string)
            .unwrap_or_else(|| class_name.clone());
        drop(ctor_owner);
        drop(ctor_declaring_class);
        if ctor_owner_internal
            && !args
                .iter()
                .any(|arg| matches!(arg.kind, ExprKind::Spread(_) | ExprKind::NamedArg { .. }))
        {
            let ctor_sig = ctor_sig.as_ref();
            let variadic = ctor_sig.is_some_and(|sig| sig.variadic.is_some());
            let (param_count, required) = match ctor_sig {
                Some(sig) => {
                    let regular = if variadic {
                        sig.params.len().saturating_sub(1)
                    } else {
                        sig.params.len()
                    };
                    let required = sig
                        .defaults
                        .iter()
                        .take(regular)
                        .filter(|default| default.is_none())
                        .count();
                    (sig.params.len(), required)
                }
                None => (0, 0),
            };
            let given = args.len();
            let arity_mismatch = if variadic {
                given < required
            } else {
                given < required || given > param_count
            };
            if !arity_mismatch {
                // php also defers an internal constructor's parameter TypeError to run
                // time; statically-decidable mismatches are recorded as runtime throws,
                // and coercible-but-not-identical scalar pairs (int into string, ...) skip
                // the compile-time check because php coerces them at run time.
                let mut coercion_needed = false;
                for (i, arg) in args.iter().enumerate() {
                    let Some((param_name, expected)) = ctor_sig.and_then(|sig| {
                        sig.params.get(i).map(|(name, ty)| (name.as_str(), ty.clone()))
                    }) else {
                        break;
                    };
                    if !ctor_sig.is_some_and(|sig| sig.variadic.is_some()) && i >= param_count {
                        break;
                    }
                    let actual = self.infer_type(arg, env)?;
                    if !crate::types::checker::Checker::types_compatible(&expected, &actual)
                        && !self.type_accepts(&expected, &actual)
                    {
                        coercion_needed = true;
                    }
                    if self.internal_param_type_mismatch(&expected, &actual, arg) {
                        let message = format!(
                            "{}::__construct(): Argument #{} (${}) must be of type {}, {} given",
                            owner_name,
                            i + 1,
                            param_name,
                            Self::php_error_type_name(&expected),
                            Self::php_error_type_name(&actual),
                        );
                        crate::types::checker::record_throw_access_site(
                            &mut self.throw_access_sites,
                            expr.span,
                            crate::types::ThrowAccessInfo {
                                span: expr.span,
                                kind: crate::types::ThrowAccessKind::ParamType { message },
                            },
                        );
                        return Ok(PhpType::Object(class_name));
                    }
                }
                if coercion_needed {
                    return Ok(PhpType::Object(class_name));
                }
            }
            if arity_mismatch {
                let argument = |count: usize| if count == 1 { "argument" } else { "arguments" };
                let message = if variadic {
                    format!(
                        "{}::__construct() expects at least {} {}, {} given",
                        owner_name,
                        required,
                        argument(required),
                        given
                    )
                } else if given < required {
                    let wording = if param_count == required { "exactly" } else { "at least" };
                    format!(
                        "{}::__construct() expects {} {} {}, {} given",
                        owner_name,
                        wording,
                        required,
                        argument(required),
                        given
                    )
                } else if param_count == required {
                    format!(
                        "{}::__construct() expects exactly {} {}, {} given",
                        owner_name,
                        param_count,
                        argument(param_count),
                        given
                    )
                } else {
                    format!(
                        "{}::__construct() expects at most {} {}, {} given",
                        owner_name,
                        param_count,
                        argument(param_count),
                        given
                    )
                };
                crate::types::checker::record_throw_access_site(
                    &mut self.throw_access_sites,
                    expr.span,
                    crate::types::ThrowAccessInfo {
                        span: expr.span,
                        kind: crate::types::ThrowAccessKind::ArgumentCount { message },
                    },
                );
                return Ok(PhpType::Object(class_name));
            }
        }
        if class_name == "Fiber" {
            self.validate_fiber_constructor_args(args, expr, env)?;
        }
        if is_phar_archive_class(&class_name) {
            self.require_phar_archive_libraries();
        }
        if matches!(
            class_name.as_str(),
            "CallbackFilterIterator" | "RecursiveCallbackFilterIterator"
        ) {
            self.specialize_callback_filter_iterator_callback(args)?;
        }
        if is_reflection_owner_class(&class_name) {
            self.validate_reflection_owner_constructor(&class_name, args, expr, env)?;
            return Ok(PhpType::Object(class_name));
        }
        if let Some(class_info) = self.classes.get(class_name.as_str()) {
            if class_info.is_abstract {
                return Err(CompileError::new(
                    expr.span,
                    &format!("Cannot instantiate abstract class: {}", class_name),
                ));
            }
            // A private constructor is not inherited, so a descendant's own method map has
            // no `__construct` entry. PHP still instantiates the descendant through the
            // ancestor that declares it, and reports that declaring class when the call site
            // may not reach it, so resolve the owner before reading the constructor contract.
            let constructor_owner = crate::types::constructor_owner(&self.classes, class_name.as_str())
                .and_then(|(owner_name, owner_info)| {
                    owner_info
                        .methods
                        .get("__construct")
                        .map(|sig| (sig, owner_name, owner_info))
                });
            if let Some((sig, owner_name, owner_info)) = constructor_owner {
                // The class PHP NAMES for this constructor, which is where it is declared — not
                // the class being instantiated. `new Child()` on a `private __construct` declared
                // by `Owner` reports `Owner::__construct()` in php-src, for the visibility error
                // and for the arity error alike (`Too few arguments to function
                // Owner::__construct()`). #796 made the visibility half say so; the arity half
                // still said `Child::__construct` (issue #870).
                //
                // This moves the name for EVERY INHERITED constructor, not only a private one.
                // An inherited PUBLIC or PROTECTED constructor IS in the descendant's own method
                // map, so the owner walk stops at the descendant — but `method_declaring_classes`
                // still points at the ancestor that wrote it, and php-src names that ancestor
                // too (`new Sub()` on `Base`'s constructor reports
                // `Too few arguments to function Base::__construct()`, where elephc said
                // `Sub::__construct`). Only a class that declares its OWN constructor is
                // unchanged, because there the two names are the same class.
                let declaring_class = owner_info
                    .method_declaring_classes
                    .get("__construct")
                    .map(String::as_str)
                    .unwrap_or(owner_name);
                let constructor_label = format!("Constructor '{}::__construct'", declaring_class);
                if let Some(visibility) = owner_info.method_visibilities.get("__construct") {
                    if !self.can_access_member(declaring_class, visibility)
                        && !self.can_construct_internal_iterator_from_builtin_get_iterator(&class_name)
                        && !self.can_construct_pdo_row_from_prelude_fetch(&class_name)
                    {
                        return Err(CompileError::new(
                            expr.span,
                            &format!(
                                "Cannot access {} constructor: {}::__construct",
                                Self::visibility_label(visibility),
                                declaring_class
                            ),
                        ));
                    }
                }
                let declared_flags =
                    Self::declared_method_param_flags(owner_info, "__construct", false);
                let effective_sig = Self::callable_sig_for_declared_params(sig, &declared_flags);
                let param_to_prop = owner_info.constructor_param_to_prop.clone();
                let normalized_args = self.normalize_named_call_args(
                    &effective_sig,
                    args,
                    expr.span,
                    &constructor_label,
                    env,
                )?;
                let effective_sig = if matches!(
                    class_name.as_str(),
                    "CallbackFilterIterator" | "RecursiveCallbackFilterIterator"
                ) {
                    self.callback_filter_constructor_sig_for_args(
                        &effective_sig,
                        &normalized_args,
                        env,
                    )?
                } else {
                    effective_sig
                };
                for (i, arg) in normalized_args.iter().enumerate() {
                    let persistent_reference = param_to_prop
                        .get(i)
                        .is_some_and(|mapped| mapped.is_some())
                        && effective_sig.ref_params.get(i).copied().unwrap_or(false);
                    let unstable_reference_source = matches!(arg.kind, ExprKind::ArrayAccess { .. })
                        || matches!(&arg.kind, ExprKind::Variable(name)
                            if self.active_ref_params.contains(name)
                                || self.ref_aliased_locals.contains(name));
                    if persistent_reference && unstable_reference_source {
                        let param_name = effective_sig
                            .params
                            .get(i)
                            .map(|(name, _)| name.as_str())
                            .unwrap_or("arg");
                        return Err(CompileError::new(
                            arg.span,
                            &format!(
                                "{} parameter ${} cannot retain managed or already-reference-bound storage in a promoted property",
                                constructor_label, param_name
                            ),
                        ));
                    }
                }
                self.check_user_declared_call(
                    &effective_sig,
                    args,
                    expr.span,
                    env,
                    &constructor_label,
                    class_name.as_str(),
                )?;
                let mut backing_arg_ty: Option<PhpType> = None;
                for (i, arg) in normalized_args.iter().enumerate() {
                    let arg_ty = self.infer_type(arg, env)?;
                    if i == 0 && is_object_backing_storage_class(&class_name) {
                        backing_arg_ty = Some(arg_ty.clone());
                    }
                    if param_to_prop.get(i).is_some_and(|mapped| mapped.is_some()) {
                        let param_has_declared_type =
                            declared_flags.get(i).copied().unwrap_or(false);
                        self.propagate_constructor_arg_type(
                            class_name.as_str(),
                            i,
                            &arg_ty,
                            param_has_declared_type,
                        );
                    }
                }
                // An `ArrayObject`/`ArrayIterator` constructor KEEPS an object argument as its
                // backing store and later writes `$store->{$name} = $value` on it from the
                // synthetic keyed-write body. That write lowers through the mixed ladder, which
                // dispatches on the RUNTIME class, so the wrapped object's class must reserve
                // its dynamic-property hash even though no write is visible to the checker here.
                // This is the same record the ordinary `$o->{$k} = v` site makes.
                if let Some(backing_ty) = backing_arg_ty {
                    crate::types::checker::scope_dynamic_storage::record_scope_dynamic_runtime_name_receiver_mutation(
                        self,
                        &backing_ty,
                    );
                }
                return Ok(PhpType::Object(class_name));
            } else if !args.is_empty() {
                return Err(CompileError::new(
                    expr.span,
                    &format!(
                        "Constructor '{}::__construct' expects 0 arguments, got {}",
                        class_name,
                        args.len()
                    ),
                ));
            }
        }
        let param_to_prop = self
            .classes
            .get(class_name.as_str())
            .map(|c| c.constructor_param_to_prop.clone())
            .unwrap_or_default();
        for (i, arg) in args.iter().enumerate() {
            let arg_ty = self.infer_type(arg, env)?;
            if param_to_prop.get(i).is_some_and(|mapped| mapped.is_some()) {
                self.propagate_constructor_arg_type(class_name.as_str(), i, &arg_ty, false);
            }
        }
        Ok(PhpType::Object(class_name))
    }

    /// Infers constructor arguments for a class that may have been declared by a prior eval call.
    fn infer_eval_barrier_dynamic_constructor_args(
        &mut self,
        args: &[Expr],
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<(), CompileError> {
        if crate::types::call_args::has_named_args(args)
            || args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_)))
        {
            return Err(CompileError::new(
                expr.span,
                "Cannot use named or spread arguments for eval-declared class construction",
            ));
        }
        for arg in args {
            self.infer_type(arg, env)?;
        }
        Ok(())
    }

    /// Records the PHAR bridge and decompression libraries needed by PHAR archive helpers.
    pub(crate) fn require_phar_archive_libraries(&mut self) {
        self.require_builtin_library("elephc_phar");
        self.require_builtin_library("z");
        self.require_builtin_library("bz2");
    }

    /// Returns true when construct internal iterator from builtin get iterator.
    fn can_construct_internal_iterator_from_builtin_get_iterator(&self, class_name: &str) -> bool {
        let get_iterator_key = php_symbol_key("getIterator");
        class_name == "InternalIterator"
            && self.current_class.as_deref() == Some("SplFixedArray")
            && self.current_method.as_deref() == Some(get_iterator_key.as_str())
    }

    /// Allows PDOStatement::fetch() to allocate the private internal PDORow view.
    fn can_construct_pdo_row_from_prelude_fetch(&self, class_name: &str) -> bool {
        class_name == "PDORow"
            && self.current_class.as_deref() == Some("PDOStatement")
            && self.current_method.as_deref() == Some(php_symbol_key("fetch").as_str())
    }

    /// Validates constructor arguments for reflection owner classes.
    ///
    /// Extracts the reflected class/member metadata from literal arguments and
    /// delegates to the focused ReflectionClass/Method/Property/Parameter
    /// validation helpers.
    fn validate_reflection_owner_constructor(
        &mut self,
        class_name: &str,
        args: &[Expr],
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<(), CompileError> {
        if class_name == "ReflectionMethod" && args.len() == 1 {
            return self.validate_reflection_method_constructor_from_method_name(args, expr, env);
        }
        let sig = self
            .classes
            .get(class_name)
            .and_then(|class_info| class_info.methods.get("__construct"))
            .cloned()
            .expect("builtin reflection class is missing its constructor signature");
        let normalized_args = self.normalize_named_call_args(
            &sig,
            args,
            expr.span,
            &format!("Constructor '{}::__construct'", class_name),
            env,
        )?;
        self.check_user_declared_call(
            &sig,
            args,
            expr.span,
            env,
            &format!("Constructor '{}::__construct'", class_name),
            class_name,
        )?;

        if class_name == "ReflectionParameter" {
            return self.validate_reflection_parameter_constructor(&normalized_args, expr, env);
        }
        if class_name == "ReflectionFunction" {
            return self.validate_reflection_function_constructor(&normalized_args, expr, env);
        }
        if class_name == "ReflectionObject" {
            return Ok(());
        }

        let reflected_class =
            self.reflection_class_literal_arg(class_name, &normalized_args[0], env)?;
        match class_name {
            "ReflectionClass" => self.validate_reflection_class_attrs(&reflected_class, expr),
            "ReflectionEnum" => self.validate_reflection_enum_attrs(&reflected_class, expr),
            "ReflectionMethod" => {
                let method_name = self.reflection_string_literal_arg(
                    class_name,
                    "method name",
                    normalized_args.get(1),
                    env,
                )?;
                self.validate_reflection_method_attrs(&reflected_class, &method_name, expr)
            }
            "ReflectionProperty" => {
                let property_name = self.reflection_string_literal_arg(
                    class_name,
                    "property name",
                    normalized_args.get(1),
                    env,
                )?;
                self.validate_reflection_property_attrs(&reflected_class, &property_name, expr)
            }
            "ReflectionClassConstant" => {
                let constant_name = self.reflection_string_literal_arg(
                    class_name,
                    "constant name",
                    normalized_args.get(1),
                    env,
                )?;
                self.validate_reflection_class_constant_attrs(
                    &reflected_class,
                    &constant_name,
                    expr,
                )
            }
            "ReflectionEnumUnitCase" => {
                let case_name = self.reflection_string_literal_arg(
                    class_name,
                    "case name",
                    normalized_args.get(1),
                    env,
                )?;
                self.validate_reflection_enum_case_attrs(&reflected_class, &case_name, false, expr)
            }
            "ReflectionEnumBackedCase" => {
                let case_name = self.reflection_string_literal_arg(
                    class_name,
                    "case name",
                    normalized_args.get(1),
                    env,
                )?;
                self.validate_reflection_enum_case_attrs(&reflected_class, &case_name, true, expr)
            }
            _ => Ok(()),
        }
    }

    /// Validates deprecated `new ReflectionMethod("Class::method")` calls.
    fn validate_reflection_method_constructor_from_method_name(
        &mut self,
        args: &[Expr],
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<(), CompileError> {
        let arg = match &args[0].kind {
            ExprKind::NamedArg { name, value } if name == "class_name" => value.as_ref(),
            ExprKind::NamedArg { name, value } if name == "objectOrMethod" => value.as_ref(),
            ExprKind::NamedArg { name, .. } => {
                return Err(CompileError::new(
                    args[0].span,
                    &format!(
                        "Constructor 'ReflectionMethod::__construct' has no parameter ${}",
                        name
                    ),
                ));
            }
            _ => &args[0],
        };
        let (class_name, method_name) = self.reflection_method_name_literal_arg(arg, env)?;
        self.validate_reflection_method_attrs(&class_name, &method_name, expr)
    }

    /// Extracts a literal `ClassName::methodName` target for `ReflectionMethod`.
    fn reflection_method_name_literal_arg(
        &mut self,
        arg: &Expr,
        env: &TypeEnv,
    ) -> Result<(String, String), CompileError> {
        let arg_ty = self.infer_type(arg, env)?;
        if !matches!(arg_ty.codegen_repr(), PhpType::Str) {
            return Err(CompileError::new(
                arg.span,
                "ReflectionMethod::__construct() first argument must be a string method name",
            ));
        }
        let ExprKind::StringLiteral(target) = &arg.kind else {
            return Err(CompileError::new(
                arg.span,
                "ReflectionMethod::__construct() requires a string literal method name (dynamic lookup is not yet supported)",
            ));
        };
        let Some((raw_class_name, method_name)) = target.rsplit_once("::") else {
            return Err(CompileError::new(
                arg.span,
                "ReflectionMethod::__construct() one-argument form requires ClassName::method",
            ));
        };
        if raw_class_name.is_empty() || method_name.is_empty() {
            return Err(CompileError::new(
                arg.span,
                "ReflectionMethod::__construct() one-argument form requires ClassName::method",
            ));
        }
        let class_name = self
            .resolve_reflection_class_name(raw_class_name)
            .map(str::to_string)
            .ok_or_else(|| {
                CompileError::new(
                    arg.span,
                    &format!(
                        "ReflectionMethod::__construct(): undefined class '{}'",
                        raw_class_name
                    ),
                )
            })?;
        Ok((class_name, method_name.to_string()))
    }

    /// Validates `new ReflectionFunction(function)` for supported static function metadata.
    fn validate_reflection_function_constructor(
        &mut self,
        args: &[Expr],
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<(), CompileError> {
        let function_name = self.reflection_string_literal_arg(
            "ReflectionFunction",
            "function name",
            args.first(),
            env,
        )?;
        if self
            .reflection_function_signature(&function_name)?
            .is_some()
        {
            return self.validate_reflection_function_attrs(&function_name, expr);
        }
        Err(CompileError::new(
            expr.span,
            &format!(
                "ReflectionFunction::__construct(): Function {}() does not exist",
                function_name
            ),
        ))
    }

    /// Validates `new ReflectionParameter(target, param)`.
    ///
    /// Supported targets are statically known user function names, supported
    /// callable-builtin function names, and class/interface/trait method arrays.
    /// The parameter selector must be an integer position or string name known
    /// at compile time.
    fn validate_reflection_parameter_constructor(
        &mut self,
        args: &[Expr],
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<(), CompileError> {
        let target = self.reflection_parameter_target(args.first(), env)?;
        let sig = match target {
            ReflectionParameterTarget::Function(function_name) => self
                .reflection_function_signature(&function_name)?
                .ok_or_else(|| {
                    CompileError::new(
                        expr.span,
                        &format!(
                            "ReflectionParameter::__construct(): Function {}() does not exist",
                            function_name
                        ),
                    )
                })?,
            ReflectionParameterTarget::Method {
                class_name,
                method_name,
            } => self
                .reflection_method_signature(&class_name, &method_name)
                .ok_or_else(|| {
                    CompileError::new(
                        expr.span,
                        &format!(
                            "ReflectionParameter::__construct(): undefined method '{}::{}'",
                            class_name, method_name
                        ),
                    )
                })?,
        };
        let selector = self.reflection_parameter_selector_arg(args.get(1), env)?;
        match selector {
            ReflectionParameterSelector::Name(name) => {
                if sig.params.iter().any(|(param_name, _)| param_name == &name) {
                    Ok(())
                } else {
                    Err(CompileError::new(
                        expr.span,
                        "ReflectionParameter::__construct(): parameter specified by name could not be found",
                    ))
                }
            }
            ReflectionParameterSelector::Position(position) => {
                if position >= 0 && (position as usize) < sig.params.len() {
                    Ok(())
                } else {
                    Err(CompileError::new(
                        expr.span,
                        "ReflectionParameter::__construct(): parameter specified by offset could not be found",
                    ))
                }
            }
        }
    }

    /// Extracts the function or class-method target from a ReflectionParameter call.
    fn reflection_parameter_target(
        &mut self,
        arg: Option<&Expr>,
        env: &TypeEnv,
    ) -> Result<ReflectionParameterTarget, CompileError> {
        let arg = arg.expect("reflection parameter constructor arity was validated");
        let arg_ty = self.infer_type(arg, env)?;
        match arg_ty.codegen_repr() {
            PhpType::Str => self
                .reflection_string_literal_arg(
                    "ReflectionParameter",
                    "function name",
                    Some(arg),
                    env,
                )
                .map(ReflectionParameterTarget::Function),
            PhpType::Array(_) | PhpType::Mixed => {
                self.reflection_parameter_method_target(arg, env)
            }
            _ => Err(CompileError::new(
                arg.span,
                "ReflectionParameter::__construct() first argument must be a function name string or class-method array",
            )),
        }
    }

    /// Extracts the class and method names from the ReflectionParameter target array.
    fn reflection_parameter_method_target(
        &mut self,
        arg: &Expr,
        env: &TypeEnv,
    ) -> Result<ReflectionParameterTarget, CompileError> {
        let arg_ty = self.infer_type(arg, env)?;
        if !matches!(arg_ty.codegen_repr(), PhpType::Array(_) | PhpType::Mixed) {
            return Err(CompileError::new(
                arg.span,
                "ReflectionParameter::__construct() first argument must be a class-method array",
            ));
        }
        let ExprKind::ArrayLiteral(items) = &arg.kind else {
            return Err(CompileError::new(
                arg.span,
                "ReflectionParameter::__construct() requires a literal class-method array target",
            ));
        };
        if items.len() != 2 {
            return Err(CompileError::new(
                arg.span,
                "ReflectionParameter::__construct() expects array(class, method) as first argument",
            ));
        }
        let class_name = self.reflection_parameter_owner_class_name(&items[0], env)?;
        let method_name = self.reflection_string_literal_arg(
            "ReflectionParameter",
            "method name",
            items.get(1),
            env,
        )?;
        Ok(ReflectionParameterTarget::Method {
            class_name,
            method_name,
        })
    }

    /// Resolves the class-like name from a class literal or statically known object target.
    fn reflection_parameter_owner_class_name(
        &mut self,
        arg: &Expr,
        env: &TypeEnv,
    ) -> Result<String, CompileError> {
        match &arg.kind {
            ExprKind::StringLiteral(_) | ExprKind::ClassConstant { .. } => {
                self.reflection_class_literal_arg("ReflectionParameter", arg, env)
            }
            _ => self.reflection_parameter_concrete_object_class_name(arg, env),
        }
    }

    /// Resolves a statically known object expression to the reflected class name.
    fn reflection_parameter_concrete_object_class_name(
        &mut self,
        arg: &Expr,
        env: &TypeEnv,
    ) -> Result<String, CompileError> {
        let target_ty = self.infer_type(arg, env)?.codegen_repr();
        let PhpType::Object(class_name) = target_ty else {
            return Err(CompileError::new(
                arg.span,
                "ReflectionParameter::__construct() object target must have a concrete class type",
            ));
        };
        if class_name.is_empty() || !self.classes.contains_key(class_name.as_str()) {
            return Err(CompileError::new(
                arg.span,
                "ReflectionParameter::__construct() object target must have a concrete class type",
            ));
        }
        Ok(class_name)
    }

    /// Returns the reflected signature for a user function or supported callable builtin.
    fn reflection_function_signature(
        &mut self,
        function_name: &str,
    ) -> Result<Option<FunctionSig>, CompileError> {
        let lookup_name = function_name.trim_start_matches('\\');
        let builtin_key = php_symbol_key(lookup_name);
        if let Some(sig) = crate::types::first_class_callable_builtin_sig(&builtin_key) {
            return Ok(Some(sig));
        }
        let canonical =
            match self.canonical_function_name_folded(lookup_name) {
                Some(canonical) => canonical,
                None => return Ok(None),
            };
        if let Some(sig) = self.functions.get(&canonical).cloned() {
            return Ok(Some(sig));
        }
        if self.function_variant_groups.contains_key(&canonical) {
            self.ensure_function_variant_group_signature(&canonical, crate::span::Span::dummy())?;
            return Ok(self.functions.get(&canonical).cloned());
        }
        if let Some(decl) = self.fn_decls.get(&canonical).cloned() {
            let param_types = self.initial_function_param_types(&canonical, &decl)?;
            self.resolve_function_signature(&canonical, &decl, param_types)?;
            return Ok(self.functions.get(&canonical).cloned());
        }
        Ok(None)
    }

    /// Extracts the name or position selector for `ReflectionParameter`.
    fn reflection_parameter_selector_arg(
        &mut self,
        arg: Option<&Expr>,
        env: &TypeEnv,
    ) -> Result<ReflectionParameterSelector, CompileError> {
        let arg = arg.expect("reflection parameter constructor arity was validated");
        let arg_ty = self.infer_type(arg, env)?;
        if !matches!(arg_ty, PhpType::Str | PhpType::Int) {
            return Err(CompileError::new(
                arg.span,
                "ReflectionParameter::__construct() second argument must be a string or int",
            ));
        }
        match &arg.kind {
            ExprKind::StringLiteral(name) => Ok(ReflectionParameterSelector::Name(name.clone())),
            ExprKind::IntLiteral(position) => Ok(ReflectionParameterSelector::Position(*position)),
            _ => Err(CompileError::new(
                arg.span,
                "ReflectionParameter::__construct() requires a literal parameter name or position",
            )),
        }
    }

    /// Returns the reflected method signature for class/interface/trait metadata.
    fn reflection_method_signature(
        &self,
        class_name: &str,
        method_name: &str,
    ) -> Option<FunctionSig> {
        let method_key = php_symbol_key(method_name);
        if let Some(class_info) = self.classes.get(class_name) {
            return class_info
                .methods
                .get(&method_key)
                .or_else(|| class_info.static_methods.get(&method_key))
                .cloned();
        }
        if let Some(interface_info) = self.interfaces.get(class_name) {
            return interface_info
                .methods
                .get(&method_key)
                .or_else(|| interface_info.static_methods.get(&method_key))
                .cloned();
        }
        if let Some(trait_methods) = self.declared_trait_methods.get(class_name) {
            return trait_methods.get(&method_key).cloned();
        }
        None
    }

    /// Extracts the class name argument from a reflection constructor call.
    ///
    /// Accepts a string literal or `ClassName::class` constant; returns the
    /// resolved class name. Errors if the argument is not a string or if the
    /// class is undefined.
    fn reflection_class_literal_arg(
        &mut self,
        reflection_type: &str,
        arg: &Expr,
        env: &TypeEnv,
    ) -> Result<String, CompileError> {
        let arg_ty = self.infer_type(arg, env)?;
        if let PhpType::Object(class_name) = arg_ty.codegen_repr() {
            if reflection_type == "ReflectionClass"
                && !class_name.is_empty()
                && self.classes.contains_key(class_name.as_str())
            {
                return Ok(class_name);
            }
            return Err(CompileError::new(
                arg.span,
                &format!(
                    "{}::__construct() first argument must be a string class name",
                    reflection_type
                ),
            ));
        }
        if !matches!(arg_ty.codegen_repr(), PhpType::Str) {
            return Err(CompileError::new(
                arg.span,
                &format!(
                    "{}::__construct() first argument must be a string class name",
                    reflection_type
                ),
            ));
        }
        let raw_class_name = match &arg.kind {
            ExprKind::StringLiteral(class_name) => class_name.clone(),
            ExprKind::ClassConstant { receiver } => {
                self.resolve_reflection_class_constant(receiver, arg.span)?
            }
            _ => {
                return Err(CompileError::new(
                    arg.span,
                    &format!(
                        "{}::__construct() requires a string literal class name (dynamic lookup is not yet supported)",
                        reflection_type
                    ),
                ));
            }
        };
        self.resolve_reflection_class_name(&raw_class_name)
            .map(str::to_string)
            .ok_or_else(|| {
                CompileError::new(
                    arg.span,
                    &format!(
                        "{}::__construct(): undefined class '{}'",
                        reflection_type, raw_class_name
                    ),
                )
            })
    }

    /// Extracts a string literal argument from a reflection constructor call.
    ///
    /// The argument must be a `string` literal (dynamic lookup is not yet
    /// supported). Used for method names and property names in reflection
    /// constructors.
    fn reflection_string_literal_arg(
        &mut self,
        reflection_type: &str,
        label: &str,
        arg: Option<&Expr>,
        env: &TypeEnv,
    ) -> Result<String, CompileError> {
        let arg = arg.expect("reflection constructor arity was validated");
        let arg_ty = self.infer_type(arg, env)?;
        if !matches!(arg_ty, PhpType::Str) {
            return Err(CompileError::new(
                arg.span,
                &format!(
                    "{}::__construct() {} argument must be a string",
                    reflection_type, label
                ),
            ));
        }
        match &arg.kind {
            ExprKind::StringLiteral(value) => Ok(value.clone()),
            _ => Err(CompileError::new(
                arg.span,
                &format!(
                    "{}::__construct() requires a string literal {} (dynamic lookup is not yet supported)",
                    reflection_type, label
                ),
            )),
        }
    }

    /// Resolves a static receiver to a class name for reflection class constant.
    ///
    /// `Named` returns the canonical name. `Self_`/`Static` require a class
    /// context. `Parent` returns the parent of the current class.
    fn resolve_reflection_class_constant(
        &self,
        receiver: &StaticReceiver,
        span: crate::span::Span,
    ) -> Result<String, CompileError> {
        match receiver {
            StaticReceiver::Named(name) => Ok(name.as_canonical()),
            StaticReceiver::Self_ | StaticReceiver::Static => {
                self.current_class.clone().ok_or_else(|| {
                    CompileError::new(span, "Cannot use self::class outside a class context")
                })
            }
            StaticReceiver::Parent => {
                let current = self.current_class.as_ref().ok_or_else(|| {
                    CompileError::new(span, "Cannot use parent::class outside a class context")
                })?;
                self.classes
                    .get(current)
                    .and_then(|info| info.parent.clone())
                    .ok_or_else(|| {
                        CompileError::new(span, &format!("Class '{}' has no parent class", current))
                    })
            }
        }
    }

    /// Looks up a class name by PHP case-insensitive symbol key.
    ///
    /// Strips leading backslashes and uses `php_symbol_key` for comparison.
    /// Returns the canonical class-like name string if found.
    fn resolve_reflection_class_name<'a>(&'a self, class_name: &str) -> Option<&'a str> {
        let class_key = php_symbol_key(class_name.trim_start_matches('\\'));
        self.classes
            .keys()
            .chain(self.interfaces.keys())
            .chain(self.declared_traits.iter())
            .find(|existing| php_symbol_key(existing) == class_key)
            .map(String::as_str)
    }

    /// Validates arguments passed to the `Fiber` constructor.
    ///
    /// The first argument must be a callable value. Statically known closures
    /// and first-class callables are validated immediately; descriptor-backed
    /// runtime callable values are accepted so the uniform invoker can use their
    /// runtime signature metadata at Fiber entry time.
    fn validate_fiber_constructor_args(
        &mut self,
        args: &[Expr],
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<(), CompileError> {
        let Some(callback) = args.first() else {
            return Ok(());
        };
        let Some(sig) = self.resolve_fiber_callable_sig(callback, env)? else {
            let callback_ty = self.infer_type(callback, env)?;
            if callback_ty == PhpType::Callable
                || callback_ty == PhpType::Str
                || crate::types::checker::builtins::runtime_callable_array_type(&callback_ty)
            {
                return Ok(());
            }
            return Err(CompileError::new(
                callback.span,
                "Fiber callback must be callable",
            ));
        };

        let visible_param_count = match &callback.kind {
            ExprKind::Closure {
                params, variadic, ..
            } => fibers::visible_param_count(params.len(), variadic.is_some()),
            ExprKind::Variable(_) => sig.params.len(),
            ExprKind::FirstClassCallable(_) => sig.params.len(),
            _ => sig.params.len(),
        };

        fibers::validate_callback_signature(&sig, visible_param_count, expr.span)
    }

    /// Resolves the callable signature for Fiber callback forms supported by codegen.
    fn resolve_fiber_callable_sig(
        &mut self,
        callback: &Expr,
        env: &TypeEnv,
    ) -> Result<Option<FunctionSig>, CompileError> {
        if let Some(sig) = self.resolve_expr_callable_sig(callback, env)? {
            return Ok(Some(sig));
        }

        match &callback.kind {
            ExprKind::StringLiteral(name) => {
                self.resolve_fiber_string_callable_sig(name, callback.span, env)
            }
            ExprKind::ArrayLiteral(_) => {
                self.resolve_fiber_callable_array_literal_sig(callback, env)
            }
            ExprKind::Variable(name) => {
                if let Some(target) = self.callable_array_targets.get(name).cloned() {
                    return self.resolve_fiber_callable_array_variable_sig(
                        &target,
                        callback.span,
                        env,
                    );
                }
                self.resolve_fiber_invokable_object_sig(callback, env)
            }
            ExprKind::This => self.resolve_fiber_invokable_object_sig(callback, env),
            _ => self.resolve_fiber_invokable_object_sig(callback, env),
        }
    }

    /// Resolves a string callback literal to a function or static-method signature.
    fn resolve_fiber_string_callable_sig(
        &mut self,
        name: &str,
        span: crate::span::Span,
        env: &TypeEnv,
    ) -> Result<Option<FunctionSig>, CompileError> {
        if let Some((class_name, method_name)) = name.split_once("::") {
            let Some(class_name) = self.resolve_fiber_callable_class_name(class_name) else {
                return Ok(None);
            };
            let target = CallableTarget::StaticMethod {
                receiver: StaticReceiver::Named(Name::from(class_name.to_string())),
                method: method_name.to_string(),
            };
            return self
                .resolve_first_class_callable_sig(&target, span, env)
                .map(Some);
        }

        let function_name = self
            .canonical_function_name_folded(name)
            .or_else(|| crate::name_resolver::canonical_builtin_function_name(name))
            .unwrap_or_else(|| name.trim_start_matches('\\').to_string());
        let target = CallableTarget::Function(Name::from(function_name));
        self.resolve_first_class_callable_sig(&target, span, env)
            .map(Some)
    }

    /// Resolves a literal callable array to a static-method or receiver-bound method signature.
    fn resolve_fiber_callable_array_literal_sig(
        &mut self,
        callback: &Expr,
        env: &TypeEnv,
    ) -> Result<Option<FunctionSig>, CompileError> {
        let Some(target) = self.fiber_callable_array_literal_target(callback, env)? else {
            return Ok(None);
        };
        self.resolve_first_class_callable_sig(&target, callback.span, env)
            .map(Some)
    }

    /// Resolves a tracked callable-array variable when codegen can materialize it without hidden temps.
    fn resolve_fiber_callable_array_variable_sig(
        &mut self,
        target: &CallableTarget,
        span: crate::span::Span,
        env: &TypeEnv,
    ) -> Result<Option<FunctionSig>, CompileError> {
        self.resolve_first_class_callable_sig(target, span, env)
            .map(Some)
    }

    /// Resolves an invokable object callback signature for `$object` or `$this`.
    fn resolve_fiber_invokable_object_sig(
        &mut self,
        callback: &Expr,
        env: &TypeEnv,
    ) -> Result<Option<FunctionSig>, CompileError> {
        let callback_ty = self.infer_type(callback, env)?;
        let Some(class_name) = self.fiber_object_class_name(&callback_ty) else {
            return Ok(None);
        };
        if !self
            .classes
            .get(&class_name)
            .is_some_and(|class_info| class_info.methods.contains_key("__invoke"))
        {
            return Ok(None);
        }
        let target = CallableTarget::Method {
            object: Box::new(callback.clone()),
            method: "__invoke".to_string(),
        };
        self.resolve_first_class_callable_sig(&target, callback.span, env)
            .map(Some)
    }

    /// Builds a first-class-callable target for a supported literal callable array.
    fn fiber_callable_array_literal_target(
        &mut self,
        callback: &Expr,
        env: &TypeEnv,
    ) -> Result<Option<CallableTarget>, CompileError> {
        let Some((receiver, method)) = fiber_callable_array_parts(callback) else {
            return Ok(None);
        };
        if let Some(receiver) = self.fiber_static_callable_receiver(receiver, callback.span)? {
            return Ok(Some(CallableTarget::StaticMethod {
                receiver,
                method: method.to_string(),
            }));
        }
        let receiver_ty = self.infer_type(receiver, env)?;
        if self.fiber_object_class_name(&receiver_ty).is_none() {
            return Ok(None);
        }
        Ok(Some(CallableTarget::Method {
            object: Box::new(receiver.clone()),
            method: method.to_string(),
        }))
    }

    /// Resolves a literal callable-array receiver to a static class receiver.
    fn fiber_static_callable_receiver(
        &self,
        receiver: &Expr,
        span: crate::span::Span,
    ) -> Result<Option<StaticReceiver>, CompileError> {
        let class_name = match &receiver.kind {
            ExprKind::StringLiteral(class_name) => self
                .resolve_fiber_callable_class_name(class_name)
                .map(str::to_string),
            ExprKind::ClassConstant { receiver } => {
                Some(self.resolve_fiber_callable_static_receiver_class(receiver, span)?)
            }
            _ => None,
        };
        Ok(class_name.map(|class_name| StaticReceiver::Named(Name::from(class_name))))
    }

    /// Resolves `self`, `parent`, `static`, or named class receivers for Fiber callable arrays.
    fn resolve_fiber_callable_static_receiver_class(
        &self,
        receiver: &StaticReceiver,
        span: crate::span::Span,
    ) -> Result<String, CompileError> {
        match receiver {
            StaticReceiver::Named(class_name) => self
                .resolve_fiber_callable_class_name(class_name.as_str())
                .map(str::to_string)
                .ok_or_else(|| {
                    CompileError::new(span, &format!("Undefined class: {}", class_name.as_str()))
                }),
            StaticReceiver::Self_ | StaticReceiver::Static => {
                self.current_class.clone().ok_or_else(|| {
                    CompileError::new(span, "Cannot use self::class outside class scope")
                })
            }
            StaticReceiver::Parent => {
                let current = self.current_class.as_ref().ok_or_else(|| {
                    CompileError::new(span, "Cannot use parent::class outside class scope")
                })?;
                self.classes
                    .get(current)
                    .and_then(|class_info| class_info.parent.clone())
                    .ok_or_else(|| {
                        CompileError::new(span, &format!("Class '{}' has no parent class", current))
                    })
            }
        }
    }

    /// Resolves a class name case-insensitively for Fiber callable strings and arrays.
    fn resolve_fiber_callable_class_name<'a>(&'a self, class_name: &str) -> Option<&'a str> {
        let class_key = php_symbol_key(class_name.trim_start_matches('\\'));
        self.classes
            .keys()
            .find(|existing| php_symbol_key(existing) == class_key)
            .map(String::as_str)
    }

    /// Extracts an object class name from a Fiber callback type.
    fn fiber_object_class_name(&self, ty: &PhpType) -> Option<String> {
        match ty {
            PhpType::Object(class_name) => Some(class_name.clone()),
            _ => None,
        }
    }

    /// Provides the Specialize callback filter iterator callback helper used by the constructors module.
    fn specialize_callback_filter_iterator_callback(
        &mut self,
        args: &[Expr],
    ) -> Result<(), CompileError> {
        let Some(callback) = args.get(1) else {
            return Ok(());
        };

        if self.expr_call_complex_callee_needs_runtime_capture(callback)
            && !crate::types::checker::builtins::callback_supports_complex_descriptor_env(callback)
        {
            return Err(CompileError::new(
                callback.span,
                "CallbackFilterIterator callback does not support complex expressions that select captured callables at runtime",
            ));
        }

        match &callback.kind {
            ExprKind::FirstClassCallable(crate::parser::ast::CallableTarget::Function(name)) => {
                self.specialize_callback_filter_function(name.as_str(), callback.span)?;
            }
            ExprKind::Variable(var_name) => {
                if let Some(crate::parser::ast::CallableTarget::Function(name)) =
                    self.first_class_callable_targets.get(var_name).cloned()
                {
                    self.specialize_callback_filter_function(name.as_str(), callback.span)?;
                }
            }
            _ => {}
        }

        Ok(())
    }

    /// Adjusts callback-filter constructor typing for callable-array callback variables.
    fn callback_filter_constructor_sig_for_args(
        &mut self,
        sig: &crate::types::FunctionSig,
        args: &[Expr],
        env: &TypeEnv,
    ) -> Result<crate::types::FunctionSig, CompileError> {
        let Some(callback) = args.get(1) else {
            return Ok(sig.clone());
        };
        let actual_ty = self.infer_type(callback, env)?;
        if !self.callback_filter_accepts_runtime_callable_array(callback, &actual_ty) {
            return Ok(sig.clone());
        }
        let mut adjusted_sig = sig.clone();
        if let Some((_, callback_ty)) = adjusted_sig.params.get_mut(1) {
            *callback_ty = actual_ty;
        }
        Ok(adjusted_sig)
    }

    /// Returns true when CallbackFilterIterator codegen can resolve a runtime callable array.
    fn callback_filter_accepts_runtime_callable_array(
        &self,
        callback: &Expr,
        actual_ty: &PhpType,
    ) -> bool {
        match &callback.kind {
            ExprKind::Variable(var_name) => {
                self.callable_array_targets.contains_key(var_name)
                    || crate::types::checker::builtins::runtime_callable_array_type(actual_ty)
            }
            ExprKind::ArrayLiteral(elems) if elems.len() == 2 => {
                crate::types::checker::builtins::runtime_callable_array_type(actual_ty)
            }
            _ => false,
        }
    }

    /// Provides the Specialize callback filter function helper used by the constructors module.
    fn specialize_callback_filter_function(
        &mut self,
        name: &str,
        span: crate::span::Span,
    ) -> Result<(), CompileError> {
        if crate::name_resolver::is_builtin_function(name) {
            return Ok(());
        }

        let name = self
            .canonical_function_name_folded(name)
            .unwrap_or_else(|| name.to_string());
        if !self.functions.contains_key(name.as_str()) {
            if let Some(decl) = self.fn_decls.get(name.as_str()).cloned() {
                let param_types = self.initial_function_param_types(&name, &decl)?;
                self.resolve_function_signature(&name, &decl, param_types)?;
            }
        }

        let Some(sig) = self.functions.get_mut(name.as_str()) else {
            return Err(CompileError::new(
                span,
                &format!(
                    "Undefined function for CallbackFilterIterator callback: {}",
                    name
                ),
            ));
        };
        let callback_arg_types = [
            PhpType::Mixed,
            PhpType::Mixed,
            PhpType::Object("Iterator".to_string()),
        ];
        for (idx, callback_arg_ty) in callback_arg_types.into_iter().enumerate() {
            if idx >= sig.params.len() {
                break;
            }
            if !sig.declared_params.get(idx).copied().unwrap_or(false)
                && !sig.ref_params.get(idx).copied().unwrap_or(false)
                && sig.params[idx].1 == PhpType::Int
            {
                sig.params[idx].1 = callback_arg_ty;
            }
        }
        Ok(())
    }

    /// Infers the type of an enum case access (`EnumName::Case`).
    ///
    /// Errors if the enum or case is undefined. Returns `PhpType::Object(enum_name)`.
    pub(crate) fn infer_enum_case_type(
        &mut self,
        enum_name: &str,
        case_name: &str,
        expr: &Expr,
    ) -> Result<PhpType, CompileError> {
        let enum_name = enum_name.to_string();
        let enum_info = self.enums.get(enum_name.as_str()).ok_or_else(|| {
            CompileError::new(expr.span, &format!("Undefined enum: {}", enum_name))
        })?;
        if !enum_info.cases.iter().any(|case| case.name == *case_name) {
            return Err(CompileError::new(
                expr.span,
                &format!("Undefined enum case: {}::{}", enum_name, case_name),
            ));
        }
        Ok(PhpType::Object(enum_name))
    }
}

/// Returns receiver and method from `[receiver, "method"]` Fiber callbacks.
fn fiber_callable_array_parts(expr: &Expr) -> Option<(&Expr, &str)> {
    let ExprKind::ArrayLiteral(elems) = &expr.kind else {
        return None;
    };
    if elems.len() != 2 {
        return None;
    }
    let ExprKind::StringLiteral(method) = &elems[1].kind else {
        return None;
    };
    Some((&elems[0], method.as_str()))
}

/// Returns `true` if `class_name` is a reflection owner class
/// (`ReflectionClass`, `ReflectionObject`, `ReflectionEnum`, `ReflectionMethod`, `ReflectionProperty`,
/// `ReflectionParameter`, `ReflectionClassConstant`, `ReflectionEnumUnitCase`,
/// `ReflectionEnumBackedCase`).
fn is_reflection_owner_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "ReflectionClass"
            | "ReflectionObject"
            | "ReflectionEnum"
            | "ReflectionFunction"
            | "ReflectionMethod"
            | "ReflectionProperty"
            | "ReflectionParameter"
            | "ReflectionClassConstant"
            | "ReflectionEnumUnitCase"
            | "ReflectionEnumBackedCase"
    )
}

/// Returns `true` if `class_name` is backed by the PHAR bridge.
fn is_phar_archive_class(class_name: &str) -> bool {
    matches!(class_name, "Phar" | "PharData")
}

/// Returns `true` if `class_name` keeps an object constructor argument as its backing store.
///
/// `ArrayObject` and `ArrayIterator` write through such a store with a runtime-named dynamic
/// property write, so their construction sites reserve the wrapped class's dynamic hash.
pub(super) fn is_object_backing_storage_class(class_name: &str) -> bool {
    matches!(class_name, "ArrayObject" | "ArrayIterator")
}

/// Returns `true` if the attribute name/arg slices are mismatched or any
/// arg is `None` (indicating unsupported metadata).
fn attributes_have_unsupported_args(
    names: &[String],
    args: &[Option<Vec<crate::types::AttrArgEntry>>],
) -> bool {
    names.len() != args.len() || args.iter().any(Option::is_none)
}
