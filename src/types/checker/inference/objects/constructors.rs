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
        // `new Box(5)` on a generic class, BEFORE the unknown-class check below: a template is
        // stripped from the program, so the class table has no entry for it and the ordinary
        // path would report it as undefined. Written arguments never reach here — those were
        // already rewritten to the instantiated class by `generics::classes`.
        if let Some(instantiated) =
            self.infer_generic_construction(&class_name, args, expr, env)?
        {
            return Ok(instantiated);
        }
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
            if self.allows_absent_runtime_class() {
                for arg in args {
                    self.infer_type(arg, env)?;
                }
                return Ok(PhpType::Object(class_name));
            }
            // php's `Class "X" not found` when the `new` runs, if no file supplies the class.
            return Err(CompileError::new(
                expr.span,
                &format!("Undefined class: {}", class_name),
            )
            .with_runtime_fault(crate::errors::RuntimeFault::UnknownClass {
                class: class_name.clone(),
            }));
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
            // The one-argument `ReflectionMethod` form reads its own names; every other
            // reflection constructor raises php's run-time `Unknown named parameter` `Error`.
            let unknown = (class_name != "ReflectionMethod" || args.len() != 1)
                .then(|| self.classes.get(class_name.as_str())
                    .and_then(|info| info.methods.get("__construct"))
                    .and_then(|sig| Self::unknown_named_constructor_argument(sig, args)))
                .flatten();
            if let Some(unknown) = unknown {
                for arg in args {
                    let value = match &arg.kind {
                        ExprKind::NamedArg { value, .. } => value.as_ref(),
                        _ => arg,
                    };
                    self.infer_type(value, env)?;
                }
                crate::types::checker::record_throw_access_site(
                    &mut self.throw_access_sites,
                    self.current_loop_storage_scope.clone(),
                    expr.span,
                    crate::types::ThrowAccessInfo {
                        span: expr.span,
                        kind: crate::types::ThrowAccessKind::UnknownNamedParameter {
                            message: format!("Unknown named parameter ${unknown}"),
                        },
                    },
                );
                return Ok(PhpType::Object(class_name));
            }
            // php binds the reflected class or method when the constructor RUNS and answers an
            // unusable target with a ReflectionException, so a target the compiler cannot resolve is
            // left to the runtime constructor instead of being refused here.
            match self.validate_reflection_owner_constructor(&class_name, args, expr, env) {
                Err(error) if reflection_target_is_left_to_runtime(&error.message) => {}
                other => other?,
            }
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
                        // elephc normally rejects an inaccessible constructor at compile
                        // time. `tidyNode` is the one prelude class whose php-src corpus
                        // observes PHP's runtime `Call to private ...::__construct()`
                        // Error, so its call site is recorded and lowered to that throw
                        // before the constructor is entered (keeping `#0 {main}`).
                        if self.defers_private_constructor_to_runtime(&class_name) {
                            let scope = self.current_loop_storage_scope.clone();
                            crate::types::checker::record_throw_access_site(
                                &mut self.throw_access_sites,
                                &scope,
                                expr.span,
                                crate::types::ThrowAccessInfo {
                                    span: expr.span,
                                    kind: crate::types::ThrowAccessKind::PrivateConstructor {
                                        visibility: Self::visibility_label(visibility).to_string(),
                                        class_name: declaring_class.to_string(),
                                    },
                                },
                            );
                        } else {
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
                }
                let declared_flags =
                    Self::declared_method_param_flags(owner_info, "__construct", false);
                let effective_sig = Self::callable_sig_for_declared_params(sig, &declared_flags);
                let param_to_prop = owner_info.constructor_param_to_prop.clone();
                let mixed_owner = self.classes.get(declaring_class).unwrap_or(owner_info);
                let owned_mixed_references = param_to_prop.iter().map(|property| property.as_ref()
                    .is_some_and(|property| mixed_owner.visible_property(property)
                        .is_some_and(|(slot, (_, ty))| ty == &PhpType::Mixed
                            && mixed_owner.property_slot_is_declared(slot, property)
                            && !mixed_owner.is_internal
                            && !mixed_owner.readonly_properties.contains(property)
                            && !mixed_owner.property_set_visibilities.contains_key(property)
                            && mixed_owner.property_hooks.get(property).is_none_or(|hooks| !hooks.any()))))
                    .collect::<Vec<_>>();
                // php raises `Error: Unknown named parameter $x` when the call runs, so the program
                // loads and the error is catchable: record the site and let lowering throw it.
                if let Some(unknown) = Self::unknown_named_constructor_argument(&effective_sig, args) {
                    for arg in args {
                        let value = match &arg.kind {
                            ExprKind::NamedArg { value, .. } => value.as_ref(),
                            _ => arg,
                        };
                        self.infer_type(value, env)?;
                    }
                    crate::types::checker::record_throw_access_site(
                        &mut self.throw_access_sites,
                        self.current_loop_storage_scope.clone(),
                        expr.span,
                        crate::types::ThrowAccessInfo {
                            span: expr.span,
                            kind: crate::types::ThrowAccessKind::UnknownNamedParameter {
                                message: format!("Unknown named parameter ${unknown}"),
                            },
                        },
                    );
                    return Ok(PhpType::Object(class_name));
                }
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
                    let owns_mixed_reference = owned_mixed_references.get(i).copied().unwrap_or(false);
                    let persistent_reference = param_to_prop
                        .get(i)
                        .is_some_and(|mapped| mapped.is_some())
                        && effective_sig.ref_params.get(i).copied().unwrap_or(false);
                    let unstable_reference_source = matches!(arg.kind, ExprKind::ArrayAccess { .. })
                        || matches!(&arg.kind, ExprKind::Variable(name)
                            if self.active_ref_params.contains(name)
                                || self.ref_aliased_locals.contains(name));
                    if persistent_reference && unstable_reference_source && !owns_mixed_reference {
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
                self.require_strict_prelude_constructor_args(
                    &effective_sig,
                    &normalized_args,
                    env,
                    class_name.as_str(),
                    expr.span,
                )?;
                self.check_user_declared_call(
                    &effective_sig,
                    args,
                    expr.span,
                    env,
                    &constructor_label,
                    class_name.as_str(),
                )?;
                for (i, arg) in normalized_args.iter().enumerate() {
                    let arg_ty = self.infer_type(arg, env)?;
                    if param_to_prop.get(i).is_some_and(|mapped| mapped.is_some()) {
                        let param_has_declared_type = declared_flags.get(i).copied().unwrap_or(false);
                        self.propagate_constructor_arg_type(
                            class_name.as_str(),
                            i,
                            &arg_ty,
                            param_has_declared_type,
                        );
                    }
                }
                // A parameter the site leaves out takes its default, which writes the promoted
                // property like an argument would (`new P` over `public $p = 4`).
                for i in normalized_args.len()..effective_sig.params.len() {
                    if !param_to_prop.get(i).is_some_and(|mapped| mapped.is_some()) {
                        continue;
                    }
                    let Some(default) = effective_sig.defaults.get(i).and_then(Option::as_ref) else {
                        continue;
                    };
                    let default_ty = self.infer_type(default, env).unwrap_or(PhpType::Mixed);
                    let param_has_declared_type = declared_flags.get(i).copied().unwrap_or(false);
                    self.propagate_constructor_arg_type(
                        class_name.as_str(),
                        i,
                        &default_ty,
                        param_has_declared_type,
                    );
                }
                return Ok(PhpType::Object(class_name));
            }
            // A class with no constructor at all still accepts arguments: php evaluates them for
            // their effects and discards them (`new A(f())` calls `f()`). Symfony's container
            // writes `new ReflectionTypeResolver($factory)` for a class that declares none.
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

    /// Applies PHP's strict parameter comparison to a widened prelude constructor.
    ///
    /// `finfo::__construct` stores `$flags` and `$magic_database` in boxed ABI slots so the
    /// prelude can reproduce PHP's own coercion and TypeError paths. The call still binds
    /// against the declared types, which is what `declare(strict_types=1)` compares.
    fn require_strict_prelude_constructor_args(
        &mut self,
        sig: &FunctionSig,
        args: &[Expr],
        env: &TypeEnv,
        class_name: &str,
        span: crate::span::Span,
    ) -> Result<(), CompileError> {
        if !self.strict_types
            || !self
                .classes
                .get(class_name)
                .is_some_and(|info| info.is_internal)
                || self.internal_class_decls.contains(class_name)
        {
            return Ok(());
        }
        for (index, arg) in args.iter().enumerate() {
            if crate::fileinfo_prelude::abi::widened_method_param(
                class_name, "__construct", index,
            )
            .is_none()
            {
                continue;
            }
            let Some(annotation) = sig.param_type_exprs.get(index).and_then(|expr| expr.as_ref())
            else {
                continue;
            };
            let declared = self.resolve_declared_param_type_hint(
                annotation,
                span,
                &format!("Constructor '{}::__construct'", class_name),
            )?;
            let actual = self.infer_type(arg, env)?;
            self.require_strict_types_param_binding(
                &declared,
                &actual,
                arg.span,
                &format!("Constructor '{}::__construct'", class_name),
            )?;
        }
        Ok(())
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

    /// Returns the first named argument that no declared constructor parameter accepts.
    ///
    /// A source-declared variadic absorbs unknown names, so it is exempt; the compiler's hidden
    /// argument collector is not a source variadic and absorbs nothing.
    fn unknown_named_constructor_argument(sig: &crate::types::FunctionSig, args: &[Expr]) -> Option<String> {
        let absorbs_unknown = sig.variadic.is_some() && !crate::func_args::sig_collects_surplus_args(sig);
        if absorbs_unknown {
            return None;
        }
        let regular = crate::types::call_args::regular_param_count(sig);
        args.iter().find_map(|arg| match &arg.kind {
            ExprKind::NamedArg { name, .. }
                if crate::types::call_args::named_param_index(sig, regular, name).is_none() =>
            {
                Some(name.clone())
            }
            _ => None,
        })
    }

    /// Allows PDOStatement::fetch() to allocate the private internal PDORow view.
    /// Whether an inaccessible constructor is lowered to PHP's runtime `Error`.
    ///
    /// `tidyNode`'s constructor is declared private by the extension and the php-src
    /// corpus asserts the runtime `Call to private tidyNode::__construct()` fatal. Other
    /// classes keep elephc's compile-time rejection.
    fn defers_private_constructor_to_runtime(&self, class_name: &str) -> bool {
        elephc_builtin_contract::lookup_class(class_name).is_some_and(|contract| {
            contract.module == elephc_builtin_contract::PhpModule::Tidy
                && contract.name == "tidyNode"
        })
    }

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
        // `new ReflectionMethod($x)` is the deprecated one-argument `"Class::method"` form, but
        // `new ReflectionMethod(...$pair)` is NOT one argument: a spread expands at run time, and
        // Symfony's `ControllerEvent` spreads a two-element `[$object, $method]` array into the
        // ordinary two-argument constructor. Counting the spread as one argument sent that call
        // to the string-name validator, which then rejected it for not being a string.
        if class_name == "ReflectionMethod"
            && args.len() == 1
            && !matches!(args[0].kind, ExprKind::Spread(_))
        {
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
        if self.reflection_constructor_uses_runtime_metadata(&normalized_args, env)? {
            return Ok(());
        }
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

        if class_name == "ReflectionClass"
            && self.reflection_class_arg_is_dynamic_string(&normalized_args[0], env)?
        {
            return Ok(());
        }

        if self.reflection_class_arg_is_deferred_absent_constant(&normalized_args[0])? {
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

    /// Returns whether Reflection constructor operands require runtime metadata validation.
    fn reflection_constructor_uses_runtime_metadata(
        &mut self,
        args: &[Expr],
        env: &TypeEnv,
    ) -> Result<bool, CompileError> {
        for arg in args {
            let ty = self.infer_type(arg, env)?;
            if matches!(
                ty.codegen_repr(),
                PhpType::Mixed | PhpType::Union(_) | PhpType::Callable | PhpType::Object(_)
            ) {
                return Ok(true);
            }
            if matches!(ty.codegen_repr(), PhpType::Str)
                && !matches!(arg.kind, ExprKind::StringLiteral(_) | ExprKind::ClassConstant { .. })
            {
                return Ok(true);
            }
        }
        Ok(false)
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
        let Some(function_arg) = args.first() else {
            return Err(CompileError::new(
                expr.span,
                "ReflectionFunction::__construct() expects exactly one argument",
            ));
        };
        match self.infer_type(function_arg, env)?.codegen_repr() {
            PhpType::Callable => return Ok(()),
            PhpType::Str if !matches!(function_arg.kind, ExprKind::StringLiteral(_)) => {
                return Ok(())
            }
            _ => {}
        }
        let function_name = self.reflection_string_literal_arg(
            "ReflectionFunction",
            "function name",
            Some(function_arg),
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
            ExprKind::StringLiteral(name) => Ok(ReflectionParameterSelector::Name(
                crate::names::literal_symbol_name(name).unwrap_or_else(|| name.clone()))),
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

    /// Returns whether a ReflectionClass operand is a runtime string rather than static metadata.
    fn reflection_class_arg_is_dynamic_string(
        &mut self,
        arg: &Expr,
        env: &TypeEnv,
    ) -> Result<bool, CompileError> {
        if !matches!(self.infer_type(arg, env)?.codegen_repr(), PhpType::Str) {
            return Ok(false);
        }
        Ok(!matches!(
            arg.kind,
            ExprKind::StringLiteral(_) | ExprKind::ClassConstant { .. }
        ))
    }

    /// Returns whether a class-constant reflection target must be resolved at runtime.
    ///
    /// A class-like name referenced inside a function may be supplied by a runtime loader and is
    /// already allowed by the general absent-class policy. Static reflection metadata validation
    /// cannot inspect such a declaration, so defer it to the reflection runtime instead of
    /// reporting a compile-time undefined-class error. Top-level construction remains strict.
    fn reflection_class_arg_is_deferred_absent_constant(
        &self,
        arg: &Expr,
    ) -> Result<bool, CompileError> {
        if !self.allows_absent_runtime_class() {
            return Ok(false);
        }
        let ExprKind::ClassConstant { receiver } = &arg.kind else {
            return Ok(false);
        };
        let class_name = self.resolve_reflection_class_constant(receiver, arg.span)?;
        Ok(self.resolve_reflection_class_name(&class_name).is_none())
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
            let resolved_class = match class_name.as_str() {
                "self" | "static" => self.current_class.clone(),
                "parent" => self
                    .current_class
                    .as_deref()
                    .and_then(|current| self.classes.get(current))
                    .and_then(|info| info.parent.clone()),
                _ => Some(class_name),
            };
            if let Some(resolved_class) = resolved_class {
                if self.classes.contains_key(resolved_class.as_str()) {
                    return Ok(resolved_class);
                }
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
            ExprKind::StringLiteral(class_name) => crate::names::literal_symbol_name(class_name)
                .unwrap_or_else(|| class_name.clone()),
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
        if let Some(resolved) = self.resolve_reflection_class_name(&raw_class_name) {
            return Ok(resolved.to_string());
        }
        // THIS IS THE GATE, not the per-owner validators downstream. Resolution happens BEFORE
        // `validate_reflection_class_attrs` and friends are reached, so opening only those left
        // this refusal in place: `new ReflectionClass("S1Plain")` in compiled code, with
        // `S1Plain` declared by a file included at run time, still reported
        // `error[4:26]: ReflectionClass::__construct(): undefined class 'S1Plain'` where
        // `php -n` 8.5.6 printed `loaded;S1Plain;done`.
        //
        // When the program can bring a class into existence at run time — a non-literal
        // `include`, or a registered autoloader; see `Checker::program_defers_unknown_classes` —
        // the WRITTEN name is carried through unresolved. The downstream validators accept it on
        // the same flag, and the reflection itself resolves through the eval bridge at run time,
        // where a name nothing supplies raises PHP's own `ReflectionException`.
        if self.reflection_defers_unknown_classes() {
            return Ok(raw_class_name.trim_start_matches('\\').to_string());
        }
        Err(CompileError::new(
            arg.span,
            &format!(
                "{}::__construct(): undefined class '{}'",
                reflection_type, raw_class_name
            ),
        ))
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
            ExprKind::StringLiteral(value) => Ok(crate::names::literal_symbol_name(value)
                .unwrap_or_else(|| value.clone())),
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
            StaticReceiver::Named(name) => Ok(name.as_canonical()),
            StaticReceiver::Dynamic(_) => Err(CompileError::new(
                span,
                "Dynamic class access is not supported for a class constant",
            )),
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
        let class_name = class_name.trim_start_matches('\\');
        // The spelling is almost always the declared one: answer that by lookup. Otherwise
        // compare folded in place; folding every known name into a fresh string per question was
        // a visible share of the checker's copying.
        if let Some((name, _)) = self.classes.get_key_value(class_name) {
            return Some(name.as_str());
        }
        self.classes
            .keys()
            .chain(self.interfaces.keys())
            .chain(self.declared_traits.iter())
            .find(|existing| existing.eq_ignore_ascii_case(class_name))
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
            if callback_ty.is_callable_like()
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
            StaticReceiver::Dynamic(_) => Err(CompileError::new(
                span,
                "Dynamic class access is not supported for a fiber callable",
            )),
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

/// Returns `true` if the attribute name/arg slices are mismatched or any
/// arg is `None` (indicating unsupported metadata).
fn attributes_have_unsupported_args(
    names: &[String],
    args: &[Option<Vec<crate::types::AttrArgEntry>>],
) -> bool {
    names.len() != args.len() || args.iter().any(Option::is_none)
}

/// Whether `message` refuses a reflection constructor target only because the compiler cannot
/// resolve it, which php reports at run time as a `ReflectionException`.
fn reflection_target_is_left_to_runtime(message: &str) -> bool {
    message.contains("__construct(): undefined class '")
        || message.contains("__construct(): undefined method '")
        || message.ends_with("one-argument form requires ClassName::method")
        || message.ends_with("requires a string literal method name (dynamic lookup is not yet supported)")
}
