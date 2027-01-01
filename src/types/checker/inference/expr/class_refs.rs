//! Purpose:
//! Infers expression class refs forms for the checker.
//! Handles type facts and diagnostics for expression shapes that need more than scalar/operator inference.
//!
//! Called from:
//! - `crate::types::checker::inference::expr`
//!
//! Key details:
//! - Expression inference shares environments with statement checking, so variable and effect updates must stay synchronized.

use crate::errors::CompileError;
use crate::parser::ast::{Expr, ExprKind, StaticReceiver};
use crate::span::Span;
use crate::types::{PhpType, TypeEnv};

use super::super::super::Checker;

impl Checker {
    /// Validates `new` expressions on late-bound static constructor targets by inferring
    /// the object type for every class that descends from `base_class`.
    ///
    /// Used when `$obj::new(...)` or similar late-bound constructor syntax is used,
    /// to ensure each possible class variant is well-typed.
    pub(super) fn validate_late_bound_constructor_targets(
        &mut self,
        base_class: &str,
        args: &[Expr],
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<(), CompileError> {
        // Every registered class at or below `base_class`, from the children index rather than a
        // parent-chain walk from every class in the table (`new static` sits in hot factories).
        let mut class_names: Vec<String> = self.class_and_descendants(base_class);
        class_names.sort();

        for class_name in class_names {
            // Abstract receivers fail at runtime. Their concrete descendants still need
            // constructor validation, but an abstract candidate is never instantiated here.
            if self.classes.get(&class_name).is_some_and(|class| class.is_abstract) {
                continue;
            }
            let constructor = self
                .classes
                .get(&class_name)
                .and_then(|class| class.methods.get("__construct"))
                .cloned();
            if let Some(constructor) = constructor {
                for (arg_index, arg) in args.iter().enumerate() {
                    let (param_index, value) = match &arg.kind {
                        ExprKind::NamedArg { name, value } => (
                            constructor
                                .params
                                .iter()
                                .position(|(param, _)| param == name)
                                .unwrap_or(arg_index),
                            value.as_ref(),
                        ),
                        _ => (arg_index, arg),
                    };
                    if constructor
                        .ref_params
                        .get(param_index)
                        .copied()
                        .unwrap_or(false)
                        && matches!(value.kind, ExprKind::ArrayAccess { .. })
                    {
                        return Err(CompileError::new(
                            value.span,
                            "new static() cannot bind an array element by reference because the runtime constructor target is late-bound",
                        ));
                    }
                }
            }
            self.infer_new_object_type(&class_name, args, expr, env)?;
        }

        Ok(())
    }

    /// Infers the type of a class constant or enum case accessed via scope resolution
    /// (e.g., `MyClass::CONSTANT` or `Color::Red`).
    ///
    /// Searches the class/interface hierarchy for the named constant, preferring enum cases
    /// when the receiver is an enum. Falls back to interface constants and finally returns
    /// an error if the constant is not found.
    pub(crate) fn infer_scoped_constant_access(
        &mut self,
        receiver: &StaticReceiver,
        name: &str,
        expr: &Expr,
    ) -> Result<PhpType, CompileError> {
        let class_name = self.resolve_static_receiver_class(receiver, expr.span)?;
        if !self.scoped_constant_receiver_is_known(&class_name) && self.eval_barrier_active {
            return Ok(PhpType::Mixed);
        }
        // First: enum case access (`Color::Red`). Enums shadow classes for
        // this syntax in PHP since 8.1. A name that is not a declared case is an enum *constant*
        // (`Scale::FACTOR`), which is resolved through the class-constant table below.
        if let Some(enum_info) = self.enums.get(&class_name) {
            if enum_info.cases.iter().any(|case| case.name == name) {
                return self.infer_enum_case_type(&class_name, name, expr);
            }
        }
        if let Some((message, span)) = self.self_referencing_constant(&class_name, name) {
            // `static::` reads the called class's constant, which a descendant may override, so
            // lowering dispatches on it and throws PHP's `Error` only when the cycle is reached.
            if matches!(receiver, StaticReceiver::Static) {
                return Ok(PhpType::Mixed);
            }
            return Err(CompileError::new(span, &message));
        }
        // Walk parent chain to find a class constant.
        let mut current_class = Some(class_name.clone());
        while let Some(cn) = current_class.as_deref() {
            if let Some(info) = self.classes.get(cn) {
                if let Some(type_expr) = info.constant_types.get(name).cloned() {
                    let previous = self.current_class.replace(cn.to_string());
                    let result = self.resolve_type_expr(&type_expr, expr.span);
                    self.current_class = previous;
                    return result;
                }
                if let Some(value_expr) = info.constants.get(name).cloned() {
                    // A builtin constant php-src deprecates (`Pdo\Pgsql::TRANSACTION_IDLE`) is
                    // reported at run time with php-src's message, so its prelude attribute
                    // adds no compile-time warning.
                    let reported_at_run_time = info.is_internal
                        && elephc_builtin_contract::class_constant_deprecation(cn, name).is_some();
                    if let Some(reason) = info
                        .constant_deprecations
                        .get(name)
                        .filter(|_| !reported_at_run_time)
                        .cloned()
                    {
                        let message = if reason.is_empty() {
                            format!("Use of deprecated class constant: {}::{}", cn, name)
                        } else {
                            format!(
                                "Use of deprecated class constant: {}::{} — {}",
                                cn, name, reason
                            )
                        };
                        self.warnings
                            .push(crate::errors::CompileWarning::new(expr.span, &message));
                    }
                    return self.infer_constant_initializer_type(cn, name, &value_expr, expr.span);
                }
            }
            current_class = self.classes.get(cn).and_then(|i| i.parent.clone());
        }
        // Fallback: search implemented interfaces (and parent interfaces).
        if let Some(class_info) = self.classes.get(&class_name).cloned() {
            for iface_name in &class_info.interfaces {
                if let Some((owner, value, type_expr)) = self.lookup_interface_constant(iface_name, name) {
                    return self.infer_interface_constant_type(&owner, name, &value, type_expr.as_ref(), expr.span);
                }
            }
        }
        // Direct interface receiver (`Limits::MAX`).
        if let Some((owner, value, type_expr)) = self.lookup_interface_constant(&class_name, name) {
            return self.infer_interface_constant_type(&owner, name, &value, type_expr.as_ref(), expr.span);
        }
        // On an enum, a `::name` that is neither a declared case nor a constant is an undefined
        // case — report that rather than the generic class-constant message.
        if self.enums.contains_key(&class_name) {
            return Err(CompileError::new(
                expr.span,
                &format!("Undefined enum case: {}::{}", class_name, name),
            ));
        }
        Err(CompileError::new(
            expr.span,
            &format!("Undefined class constant: {}::{}", class_name, name),
        ))
    }

    /// Infers a constant initializer in its declaration scope and restores the consumer scope.
    ///
    /// A constant whose initializer reaches itself again (`const LOOP = self::LOOP`, also through
    /// another constant or a computed property name) is reported instead of inferred, since that
    /// inference would never return. PHP raises the same error when it evaluates such a constant.
    fn infer_constant_initializer_type(
        &mut self, owner: &str, name: &str, value: &Expr, span: Span,
    ) -> Result<PhpType, CompileError> {
        let constant = (owner.to_string(), name.to_string());
        if self.active_constant_inferences.contains(&constant) {
            return Err(CompileError::new(
                span,
                &format!("Cannot declare self-referencing constant {}::{}", owner, name),
            ));
        }
        self.active_constant_inferences.push(constant);
        let previous = self.current_class.replace(owner.to_string());
        let result = self.infer_type(value, &TypeEnv::default());
        self.current_class = previous;
        self.active_constant_inferences.pop();
        result
    }

    /// Resolves a declared interface constant type or initializer in the original interface.
    fn infer_interface_constant_type(
        &mut self, owner: &str, name: &str, value: &Expr,
        declared: Option<&crate::parser::ast::TypeExpr>, span: Span,
    ) -> Result<PhpType, CompileError> {
        let Some(declared) = declared else {
            return self.infer_constant_initializer_type(owner, name, value, span);
        };
        let previous = self.current_class.replace(owner.to_string());
        let result = self.resolve_type_expr(declared, span);
        self.current_class = previous;
        result
    }

    /// Returns whether a scoped-constant receiver is known in static class-like metadata.
    fn scoped_constant_receiver_is_known(&self, class_name: &str) -> bool {
        self.classes.contains_key(class_name)
            || self.interfaces.contains_key(class_name)
            || self.declared_traits.contains(class_name)
            || self.enums.contains_key(class_name)
    }

    /// Looks up a constant by name on an interface, traversing parent interfaces breadth-first
    /// to find it. Returns its declaring interface, value and optional declared type.
    fn lookup_interface_constant(
        &self,
        interface_name: &str,
        const_name: &str,
    ) -> Option<(String, crate::parser::ast::Expr, Option<crate::parser::ast::TypeExpr>)> {
        let mut visited = std::collections::HashSet::new();
        let mut queue: Vec<String> = vec![interface_name.to_string()];
        while let Some(name) = queue.pop() {
            if !visited.insert(name.clone()) {
                continue;
            }
            if let Some(iface) = self.interfaces.get(&name) {
                if let Some(value) = iface.constants.get(const_name) {
                    return Some((
                        iface.constant_declaring_interfaces.get(const_name).cloned().unwrap_or_else(|| name.clone()),
                        value.clone(),
                        iface.constant_types.get(const_name).cloned(),
                    ));
                }
                queue.extend(iface.parents.iter().cloned());
            }
        }
        None
    }

    /// Resolves a `StaticReceiver` to its canonical class name string.
    ///
    /// - `Named` returns the class name directly.
    /// - `Self_` / `Static` return the current class, or error if not inside a class.
    /// - `Parent` returns the parent of the current class, or error if there is no parent.
    fn resolve_static_receiver_class(
        &self,
        receiver: &StaticReceiver,
        span: Span,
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
            StaticReceiver::Self_ | StaticReceiver::Static => self
                .current_class
                .clone()
                .ok_or_else(|| CompileError::new(span, "Cannot use self:: outside a class context")),
            StaticReceiver::Parent => {
                let current = self.current_class.as_ref().ok_or_else(|| {
                    CompileError::new(span, "Cannot use parent:: outside a class context")
                })?;
                self.classes
                    .get(current)
                    .and_then(|info| info.parent.clone())
                    .ok_or_else(|| {
                        CompileError::new(
                            span,
                            &format!("Class '{}' has no parent class", current),
                        )
                    })
            }
        }
    }

    /// Validates that `self::class`, `static::class`, or `parent::class` is used in an
    /// appropriate class context. Returns an error for invalid scope (e.g., outside a class
    /// or on a class with no parent for `parent::class`).
    pub(super) fn validate_class_constant_receiver(
        &self,
        receiver: &StaticReceiver,
        span: Span,
    ) -> Result<(), CompileError> {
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
            StaticReceiver::Named(_) => Ok(()),
            StaticReceiver::Dynamic(_) => Err(CompileError::new(
                span,
                "Dynamic class access is not supported for a class constant",
            )),
            StaticReceiver::Self_ | StaticReceiver::Static => {
                if self.current_class.is_some() {
                    Ok(())
                } else {
                    Err(CompileError::new(
                        span,
                        "Cannot use self::class or static::class outside a class context",
                    ))
                }
            }
            StaticReceiver::Parent => {
                let current = self.current_class.as_ref().ok_or_else(|| {
                    CompileError::new(
                        span,
                        "Cannot use parent::class outside a class context",
                    )
                })?;
                if self
                    .classes
                    .get(current)
                    .and_then(|info| info.parent.as_ref())
                    .is_some()
                {
                    Ok(())
                } else {
                    Err(CompileError::new(
                        span,
                        &format!("Class '{}' has no parent class", current),
                    ))
                }
            }
        }
    }
}
