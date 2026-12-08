//! Purpose:
//! Scans expression trees for declaration edges, builtin libraries, and dynamic lookup hazards.
//!
//! Called from:
//! - `crate::optimize::reachability::usage::Scanner` while walking statements and declarations.
//!
//! Key details:
//! - Local new-object facts refine ordinary method calls without weakening dynamic-call hazards.
//! - Registry-backed builtin requirements are recorded so checker libraries can be reconciled.

use std::collections::HashSet;

use crate::names::{php_symbol_key, property_hook_get_method, property_hook_set_method};
use crate::parser::ast::{
    CallableTarget, CastType, Expr, ExprKind, InstanceOfTarget, StaticReceiver, TypeExpr,
};
use crate::types::FunctionSig;

use super::{type_expr_declares_callable, type_is_definitely_non_object, Scanner};

/// Returns whether a direct builtin call is a non-executing existence probe whose literal
/// symbol operands must not be rescanned as ordinary class/function uses.
fn is_probe_builtin(name: &str) -> bool {
    matches!(
        name,
        "function_exists"
            | "is_callable"
            | "method_exists"
            | "property_exists"
            | "class_exists"
            | "interface_exists"
            | "enum_exists"
            | "trait_exists"
            | "is_a"
            | "is_subclass_of"
            | "get_class_methods"
            | "get_class_vars"
            | "get_parent_class"
            | "class_implements"
            | "class_parents"
            | "class_uses"
    )
}

impl Scanner<'_> {
    /// Scans one expression and records all declaration edges it contains.
    pub(super) fn scan_expr(&mut self, expr: &Expr) {
        // `unserialize` builds an object of whichever class its payload names, so a program that
        // can reach it by ANY spelling (a string callable, `unserialize(...)`, a concatenated
        // name) keeps every declared class, exactly as a direct call does. The same predicate
        // types the program's untyped properties `mixed` in the checker.
        if crate::types::hydration::expr_names_unserialize(expr) {
            self.usage.hazards.dynamic_class = true;
        }
        match &expr.kind {
            ExprKind::Runtime(runtime) => {
                self.unresolved_callable_hazard();
                for value in runtime.exprs() { self.scan_expr(value); }
            },
            ExprKind::Reference(inner) => self.scan_expr(inner),
            ExprKind::FunctionCall { name, args } => self.scan_function_call(name.as_str(), args),
            ExprKind::FirstClassCallable(target) => self.scan_callable_target(target),
            ExprKind::ExprCall { callee, args } => {
                let exact = matches!(&callee.kind, ExprKind::StringLiteral(_))
                    || matches!(&callee.kind, ExprKind::ArrayLiteral(values) if values.len() == 2
                        && matches!(&values[1].kind, ExprKind::StringLiteral(_)));
                if exact {
                    self.callable_or_hazard(Some(callee));
                } else {
                    self.unresolved_callable_hazard();
                }
                // `('ini_set')(...)` is lowered as `call_user_func('ini_set', ...)` is.
                if let Some(installer) = assert_callback_installer(callee) {
                    self.scan_assert_callback_install(&installer, args);
                }
                self.scan_class_introspection_callable(callee, args);
                self.scan_expr(callee);
                self.scan_exprs(args);
            }
            ExprKind::ClosureCall { var, args } => {
                self.unresolved_callable_hazard();
                let callable = Expr::new(ExprKind::Variable(var.clone()), expr.span);
                self.scan_class_introspection_callable(&callable, args);
                self.scan_exprs(args);
            }
            // A generic construction keeps its class alive through the TYPE it names, which
            // the type scanner already records head and arguments of.
            ExprKind::NewGeneric { class_type, args } => {
                self.scan_type(class_type);
                for arg in args {
                    self.scan_expr(arg);
                }
            }
            ExprKind::NewObject { class_name, args } => {
                let key = self.record_class(class_name.as_str());
                self.usage.instantiated_classes.insert(key.clone());
                if key == php_symbol_key("IteratorIterator") {
                    if let Some(source) = args.first().map(unwrap_named_arg) {
                        self.record_iterator_protocol(source);
                    }
                }
                self.scan_method_signature_arguments(
                    &[key.clone()].into_iter().collect(),
                    "__construct",
                    false,
                    args,
                );
                self.scan_exprs(args);
            }
            ExprKind::NewDynamic { name_expr, args } => {
                self.usage.hazards.dynamic_class = true;
                self.scan_expr(name_expr);
                self.scan_exprs(args);
                self.scan_method_signature_arguments(
                    &HashSet::new(),
                    "__construct",
                    false,
                    args,
                );
            }
            ExprKind::NewDynamicObject { class_name, fallback_class, required_parent, args } => {
                self.usage.hazards.dynamic_class = true;
                self.record_class(fallback_class.as_str()); self.record_class(required_parent.as_str());
                self.scan_expr(class_name); self.scan_exprs(args);
                self.scan_method_signature_arguments(
                    &HashSet::new(),
                    "__construct",
                    false,
                    args,
                );
            }
            ExprKind::NewScopedObject { receiver, args } => {
                let lexical_class = self.receiver_class(receiver);
                let classes = if matches!(receiver, StaticReceiver::Static) {
                    lexical_class
                        .as_deref()
                        .and_then(|class| {
                            self.call_signatures
                                .map(|signatures| signatures.subclasses_including(class))
                        })
                        .filter(|classes| !classes.is_empty())
                        .unwrap_or_else(|| lexical_class.iter().cloned().collect())
                } else {
                    lexical_class.iter().cloned().collect()
                };
                if let Some(class) = lexical_class {
                    if matches!(receiver, StaticReceiver::Static) {
                        self.usage.instantiated_subclass_roots.insert(class);
                    }
                    self.usage.classes.extend(classes.iter().cloned());
                    self.usage
                        .instantiated_classes
                        .extend(classes.iter().cloned());
                } else if matches!(receiver, StaticReceiver::Parent) {
                    self.usage.hazards.dynamic_method = true;
                }
                self.scan_method_signature_arguments(&classes, "__construct", false, args);
                self.scan_exprs(args);
            }
            ExprKind::MethodCall { object, method, args }
            | ExprKind::NullsafeMethodCall { object, method, args } => {
                let classes = self.expr_classes(object);
                if ["invoke", "invokeargs", "getclosure"]
                    .iter()
                    .any(|name| method.eq_ignore_ascii_case(name))
                {
                    self.usage.hazards.reflection_invoke_name = true;
                }
                self.record_instance_method(object, method);
                self.scan_method_signature_arguments(&classes, method, false, args);
                self.scan_expr(object);
                self.scan_exprs(args);
            }
            ExprKind::NullsafeDynamicMethodCall { object, method, args } => {
                self.usage.hazards.dynamic_method = true;
                self.scan_expr(object); self.scan_expr(method); self.scan_exprs(args);
            }
            ExprKind::StaticMethodCall { receiver, method, args } => {
                let classes: HashSet<String> = self.receiver_class(receiver).into_iter().collect();
                // `Closure::fromCallable('f')` invokes what it names, like `call_user_func`.
                if classes.contains(&php_symbol_key("Closure"))
                    && (php_symbol_key(method) == php_symbol_key("fromCallable")
                        || method == crate::parser::ast::DYNAMIC_CALLABLE_FACTORY)
                {
                    self.callable_or_hazard(args.first().map(unwrap_named_arg));
                }
                self.record_static_method(receiver, method);
                self.scan_method_signature_arguments(&classes, method, true, args);
                self.scan_exprs(args);
            }
            ExprKind::InstanceOf { value, target } => {
                self.scan_expr(value);
                match target {
                    InstanceOfTarget::Name(name) => {
                        self.record_class(name.as_str());
                    }
                    // Head and arguments both keep a class alive, as in any type position.
                    InstanceOfTarget::Generic(class_type) => self.scan_type(class_type),
                    InstanceOfTarget::Expr(expr) => {
                        self.usage.hazards.dynamic_class = true;
                        self.scan_expr(expr);
                    }
                }
            }
            ExprKind::ClassConstant { receiver } | ExprKind::ScopedConstantAccess { receiver, .. }
            | ExprKind::StaticPropertyAccess { receiver, .. } => self.scan_receiver(receiver),
            ExprKind::PropertyAccess { object, property }
            | ExprKind::NullsafePropertyAccess { object, property } => {
                self.record_instance_method(object, &property_hook_get_method(property));
                self.scan_expr(object);
            }
            ExprKind::ObjectClassName { object } => self.scan_expr(object),
            ExprKind::DynamicPropertyAccess { object, property }
            | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
                self.usage.hazards.dynamic_method = true;
                self.scan_expr(object);
                self.scan_expr(property);
            }
            ExprKind::BinaryOp { left, right, .. } => { self.scan_expr(left); self.scan_expr(right); }
            ExprKind::Negate(e) | ExprKind::Not(e) | ExprKind::BitNot(e) | ExprKind::Throw(e)
            | ExprKind::Clone(e) | ExprKind::ErrorSuppress(e) | ExprKind::Print(e)
            | ExprKind::Spread(e) | ExprKind::YieldFrom(e) => self.scan_expr(e),
            // `ptr_cast<T>` may be the only mention of a packed or extern class `T`, and field
            // access through the resulting `ptr<T>` needs that class's layout at lowering time.
            ExprKind::PtrCast { target_type, expr: e } => {
                self.record_class(target_type.as_str());
                self.scan_expr(e);
            }
            ExprKind::IncludeValue { path, .. } => {
                // The resolver inlines every include it can read, so one still here resolves at
                // runtime; inside a literal fragment the loaded file can name anything.
                if self.in_eval_fragment {
                    self.widen_dynamic_hazards();
                }
                self.scan_expr(path)
            }
            // A `(object)` cast has no call syntax, but `ir_lower::expr::lower_cast` lowers it
            // to a call into the `object_cast_prelude` helpers. Recording both here is what
            // keeps the cast's callee reachable — otherwise the prelude is pruned and the
            // lowered call resolves to nothing. The dynamic helper calls the static one, so
            // the static helper is reachable through either arm, but both are recorded so a
            // future change to the lowering's arm selection cannot silently prune one.
            ExprKind::Cast { target, expr: e } => {
                if matches!(target, CastType::Object) {
                    self.record_callable(crate::object_cast_prelude::CAST_HELPER);
                    self.record_callable(crate::object_cast_prelude::DYNAMIC_CAST_HELPER);
                }
                self.scan_expr(e);
            }
            ExprKind::NullCoalesce { value, default } | ExprKind::ShortTernary { value, default }
            | ExprKind::Pipe { value, callable: default } => { self.scan_expr(value); self.scan_expr(default); }
            ExprKind::Assignment { target, value, result_target, prelude, .. } => {
                self.scan_assignment_target(target);
                self.scan_expr(target); self.scan_expr(value);
                if let ExprKind::Variable(name) = &target.kind { self.remember_assignment(name, value); }
                if let Some(target) = result_target { self.scan_expr(target); }
                self.scan_nested(prelude, true);
            }
            ExprKind::ArrayLiteral(values) => {
                if values.len() == 2
                    && matches!(unwrap_named_arg(&values[1]).kind, ExprKind::StringLiteral(_))
                {
                    self.scan_array_callable(values);
                }
                self.scan_exprs(values);
            }
            ExprKind::ArrayLiteralAssoc(values) => { for (key, value) in values { self.scan_expr(key); self.scan_expr(value); } }
            ExprKind::ArrayLiteralMixed(entries) => { for entry in entries { for expr in entry.exprs() { self.scan_expr(expr); } } }
            ExprKind::Match { subject, arms, default } => {
                self.scan_expr(subject);
                for (patterns, value) in arms { self.scan_exprs(patterns); self.scan_expr(value); }
                if let Some(default) = default { self.scan_expr(default); }
            }
            ExprKind::ArrayAccess { array, index } => {
                if matches!(&array.kind, ExprKind::Variable(name) if name == "GLOBALS") {
                    self.record_globals_index(index);
                } else {
                    self.record_protocol_methods(
                        array,
                        &["offsetExists", "offsetGet", "offsetSet", "offsetUnset"],
                    );
                }
                self.scan_expr(array);
                self.scan_expr(index);
            }
            ExprKind::Ternary { condition, then_expr, else_expr } => { self.scan_expr(condition); self.scan_expr(then_expr); self.scan_expr(else_expr); }
            ExprKind::Closure { params, variadic_type, return_type, body, .. } => {
                let prior_return_callable = self.current_return_declares_callable;
                self.current_return_declares_callable =
                    return_type.as_ref().is_some_and(type_expr_declares_callable);
                self.scan_params(params, variadic_type.as_ref(), return_type.as_ref());
                self.scan_nested(body, true);
                self.current_return_declares_callable = prior_return_callable;
            }
            ExprKind::NamedArg { value, .. } => self.scan_expr(value),
            ExprKind::BufferNew { element_type, len } => { self.scan_type(element_type); self.scan_expr(len); }
            ExprKind::Yield { key, value } => { if let Some(key) = key { self.scan_expr(key); } if let Some(value) = value { self.scan_expr(value); } }
            ExprKind::PreIncrement(name) | ExprKind::PostIncrement(name)
            | ExprKind::PreDecrement(name) | ExprKind::PostDecrement(name) => {
                self.forget_variable(name);
            }
            ExprKind::StringLiteral(name) => {
                if let Some((class, method)) = name.rsplit_once("::") {
                    let class = self.record_class(class);
                    self.usage
                        .methods
                        .insert((class, php_symbol_key(method), true));
                } else {
                    self.record_indirect_function_name(name);
                    // Named ::class constants have already folded to strings. Keep the
                    // class edge even when a runtime call obscures the resulting value.
                    // Text alone does not perform Reflection discovery. Strings without
                    // a matching declaration add no graph node.
                    self.usage.classes.insert(php_symbol_key(name));
                }
            }
            ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_)
            | ExprKind::Variable(_) | ExprKind::BoolLiteral(_) | ExprKind::Null
            | ExprKind::ConstRef(_) | ExprKind::This
            | ExprKind::MagicConstant(_) => {}
        }
    }

    /// Scans a direct call, distinguishing literal introspection from dynamic hazards.
    pub(super) fn scan_function_call(&mut self, name: &str, args: &[Expr]) {
        let key = self.record_callable(name);
        if matches!(key.as_str(), "debug_backtrace" | "debug_print_backtrace") {
            let class = self.record_class("SensitiveParameterValue");
            self.usage.instantiated_classes.insert(class);
        }
        self.record_builtin_requirements(name, args);
        self.scan_builtin_callback_arguments(&key, args);
        self.scan_declaration_arguments(&key, args);
        self.scan_function_signature_arguments(&key, args);
        // The backend lowering calls this private PDOStatement method directly. Keep the
        // reachability edge next to that lowering contract until it becomes registry metadata.
        if key == "__elephc_initialize_pdo_statement" {
            let class = self.record_class("PDOStatement");
            self.usage.methods.insert((
                class,
                php_symbol_key("__elephcInitialize"),
                false,
            ));
        }
        // The xml registry builtins' EIR lowerings call the xml prelude's helpers directly;
        // the same rule keeps those edges next to that lowering contract.
        for helper in crate::builtins::xml::prelude_helpers_for(&key) {
            self.record_callable(helper);
        }
        // The GMP registry builtins' EIR lowerings call their prelude helpers directly;
        // root the whole family next to that lowering contract.
        for helper in crate::builtins::gmp::prelude_helpers_for(&key) {
            self.record_callable(helper);
        }
        for helper in crate::builtins::sodium::prelude_helpers_for(&key) {
            self.record_callable(helper);
        }
        for helper in crate::builtins::system::prelude_helpers_for(&key) {
            self.record_callable(helper);
        }
        // The Intl registry builtins' EIR lowerings call the synthetic AST bridge helpers.
        for helper in crate::intl::prelude_helpers_for(&key) {
            self.record_callable(helper);
        }
        let normalized = self.normalized_function_arguments(&key, args);
        let first = normalized.first().map(unwrap_named_arg);
        match key.as_str() {
            "count" => {
                if let Some(receiver) = first {
                    self.record_protocol_methods(receiver, &["count"]);
                }
            }
            "iterator_apply" | "iterator_count" | "iterator_to_array" => {
                if let Some(receiver) = first {
                    self.record_iterator_protocol(receiver);
                }
            }
            "json_encode" => {
                self.usage
                    .wildcard_methods
                    .insert((php_symbol_key("jsonSerialize"), false));
            }
            "function_exists" => self.literal_function_or_hazard(first),
            "get_defined_functions" => self.usage.hazards.enumerates_functions = true,
            "array_map" => self.scan_array_map_class_introspection(&normalized),
            "is_callable" => self.is_callable_probe(first),
            "call_user_func" | "call_user_func_array" | "forward_static_call"
            | "forward_static_call_array" => {
                self.callable_or_hazard(first);
                self.scan_call_user_func_class_introspection(
                    crate::builtins::call_user_func_equivalent(&key),
                    &normalized,
                );
                self.scan_call_user_func_assert_callback(&key, &normalized);
            }
            "method_exists" => self.method_exists(args),
            // The `assert.callback` callback is called when an assertion fails: a value given to
            // `assert_options(ASSERT_CALLBACK, ...)` or `ini_set('assert.callback', ...)` names it.
            "assert_options" | "ini_set" | "ini_alter" => self.scan_assert_callback_install(&key, args),
            "get_class_methods" => self.get_class_methods_probe(args),
            // `ArrayObject`'s unserialize check only probes a name that failed its
            // `ArrayIterator` test, to pick PHP's message; the family itself is rooted.
            "class_exists" | "interface_exists"
                if self
                    .current_class
                    .as_deref()
                    .is_some_and(|class| php_symbol_key(class) == php_symbol_key("ArrayObject")) => {}
            "class_exists" | "interface_exists" | "enum_exists" | "trait_exists" => self.literal_class_or_hazard(first),
            "get_declared_classes" | "get_declared_interfaces" | "get_declared_traits" | "unserialize"
                => self.usage.hazards.dynamic_class = true,
            "__elephc_simplexml_allocate" => {
                // The factory functions validate `$class_name` through
                // `__elephc_simplexml_class` before this allocation, so the allocation only
                // ever reaches the compatible SimpleXML family.
                if matches!(
                    self.current_function.as_deref(),
                    Some("__elephc_simplexml_wrap" | "simplexml_load_string" | "simplexml_load_file")
                ) {
                    self.usage.instantiated_subclass_roots.insert(php_symbol_key("SimpleXMLElement"));
                } else {
                    self.usage.hazards.dynamic_class = true;
                }
            }
            "__elephc_array_iterator_allocate" => {
                // `ArrayObject` validates its iterator class with `is_a(..., "ArrayIterator",
                // true)` before storing it, so this allocation only reaches that family.
                self.usage.instantiated_subclass_roots.insert(php_symbol_key("ArrayIterator"));
            }
            "eval" => self.literal_eval_or_hazard(first),
            _ => {}
        }
        if is_probe_builtin(&key) {
            self.scan_probe_arguments(args);
        } else {
            self.scan_exprs(args);
        }
    }

    /// Scans probe arguments while skipping literal symbol operands: the specialized probe
    /// handler already recorded their structural targets, and generically scanning a string
    /// would promote the probed class/function into an executable edge.
    fn scan_probe_arguments(&mut self, args: &[Expr]) {
        for arg in args {
            let value = unwrap_named_arg(arg);
            let literal_symbol = match &value.kind {
                ExprKind::StringLiteral(_) => true,
                ExprKind::ArrayLiteral(items) if items.len() == 2 => items
                    .iter()
                    .all(|item| matches!(unwrap_named_arg(item).kind, ExprKind::StringLiteral(_))),
                _ => false,
            };
            if !literal_symbol {
                self.scan_expr(arg);
            }
        }
    }

    /// Records class-like declarations and runtime protocols selected by builtin arguments.
    fn scan_declaration_arguments(&mut self, name: &str, args: &[Expr]) {
        match name {
            "class_attribute_args" | "class_attribute_names" | "class_get_attributes"
            | "ptr_sizeof" | "class_implements" | "class_parents" | "class_uses"
            | "get_parent_class" | "property_exists"
            | "spl_autoload" | "spl_autoload_call" => {
                self.scan_class_argument(name, args, 0, false);
            }
            "get_class_vars" => {
                self.scan_get_class_vars_argument(name, args, 0);
            }
            "is_a" | "is_subclass_of" => {
                let normalized = self.normalized_function_arguments(name, args);
                // This prelude helper rejects every name outside the SimpleXML family.
                // Ordinary string class probes must retain their dynamic lookup hazard.
                if name == "is_a"
                    && self.current_function.as_deref() == Some("__elephc_simplexml_class")
                    && normalized.get(1).map(unwrap_named_arg).is_some_and(|class| {
                        matches!(&class.kind, ExprKind::StringLiteral(class) if class == "SimpleXMLElement")
                    })
                {
                    self.usage.instantiated_subclass_roots.insert(php_symbol_key("SimpleXMLElement"));
                    return;
                }
                // `ArrayObject`'s iterator-class validation only accepts the `ArrayIterator`
                // family, which the iterator allocation roots; a failed probe throws.
                if name == "is_a"
                    && self
                        .current_class
                        .as_deref()
                        .is_some_and(|class| php_symbol_key(class) == php_symbol_key("ArrayObject"))
                    && normalized.get(1).map(unwrap_named_arg).is_some_and(|class| {
                        matches!(&class.kind, ExprKind::StringLiteral(class) if class == "ArrayIterator")
                    })
                {
                    self.usage.instantiated_subclass_roots.insert(php_symbol_key("ArrayIterator"));
                    return;
                }
                let allow_string = match normalized.get(2).map(unwrap_named_arg) {
                    Some(Expr { kind: ExprKind::BoolLiteral(false), .. }) => false,
                    Some(_) => true,
                    None => name == "is_subclass_of",
                };
                let first = normalized.first().map(unwrap_named_arg);
                if let Some(first) = first {
                    let classes = self.expr_classes_checked(first).unwrap_or_default();
                    if !classes.is_empty() {
                        self.usage.declaration_only_classes.extend(classes);
                    } else if allow_string && !matches!(first.kind, ExprKind::This | ExprKind::NewObject { .. } | ExprKind::NewGeneric { .. }) {
                        self.literal_class_or_hazard(Some(first));
                    }
                } else if allow_string { self.usage.hazards.probe_dynamic_classes = true; }
                self.scan_class_argument(name, args, 1, false);
            }
            "stream_wrapper_register" | "stream_register_wrapper" | "stream_filter_register" => {
                self.scan_class_argument(name, args, 1, true);
                self.usage.hazards.dynamic_method = true;
            }
            "__elephc_new_without_constructor" => {
                // `PDO::prepare` validates the driver-selected runtime class against
                // `PDOStatement` before this internal allocation. Keep that compatible
                // subclass family without rooting unrelated dynamically named classes.
                if self
                    .current_class
                    .as_deref()
                    .is_some_and(|class| php_symbol_key(class) == php_symbol_key("PDO"))
                    && self
                        .current_method
                        .as_deref()
                        .is_some_and(|method| php_symbol_key(method) == php_symbol_key("prepare"))
                {
                    self.usage
                        .instantiated_subclass_roots
                        .insert(php_symbol_key("PDOStatement"));
                } else {
                    self.scan_class_argument(name, args, 0, true);
                }
            }
            "__elephc_class_has_constructor" => {
                if let Some(class) = self.scan_class_argument(name, args, 0, false) {
                    self.usage.methods.insert((
                        class,
                        php_symbol_key("__construct"),
                        false,
                    ));
                } else {
                    self.usage
                        .wildcard_methods
                        .insert((php_symbol_key("__construct"), false));
                }
            }
            _ => {}
        }
    }

    /// Roots class metadata selected through a statically known `call_user_func*()` callback.
    fn scan_call_user_func_class_introspection(&mut self, function: &str, args: &[Expr]) {
        let Some((callback, remaining)) = args.split_first() else {
            return;
        };
        match function {
            "call_user_func" => self.scan_class_introspection_callable(callback, remaining),
            "call_user_func_array" => {
                let Some(arg_array) = remaining.first().map(unwrap_named_arg) else {
                    return;
                };
                if let Some(callback_args) = static_call_user_func_array_args(arg_array) {
                    self.scan_class_introspection_callable(callback, &callback_args);
                }
            }
            _ => {}
        }
    }

    /// Follows the `assert.callback` value through a literal `call_user_func*()` (or
    /// `forward_static_call*()`) call of `ini_set()`, `ini_alter()` or `assert_options()`, which
    /// stores it as a direct call would. An argument array known only at run time may hold any
    /// callback, so it keeps every callable.
    fn scan_call_user_func_assert_callback(&mut self, function: &str, args: &[Expr]) {
        let Some((callback, remaining)) = args.split_first() else {
            return;
        };
        let Some(installer) = assert_callback_installer(unwrap_named_arg(callback)) else {
            return;
        };
        match function {
            "call_user_func" | "forward_static_call" => self.scan_assert_callback_install(&installer, remaining),
            "call_user_func_array" | "forward_static_call_array" => {
                match remaining.first().map(unwrap_named_arg).and_then(static_call_user_func_array_args) {
                    Some(forwarded) => self.scan_assert_callback_install(&installer, &forwarded),
                    None => self.unresolved_callable_hazard(),
                }
            }
            _ => {}
        }
    }

    /// Follows the `assert.callback` value a call of `installer` (`ini_set`, `ini_alter` or
    /// `assert_options`) stores, given the arguments that call receives.
    ///
    /// Spreads of literal arrays are flattened as the lowering flattens them. A spread left in
    /// the option's place may name `assert.callback` and supply its value only at run time, so
    /// it keeps every callable.
    fn scan_assert_callback_install(&mut self, installer: &str, args: &[Expr]) {
        // Lowering flattens the static spreads of a call without named arguments before it
        // plans it, and leaves them to the planner otherwise, where a name-keyed spread may
        // precede an indexed tail.
        let expanded;
        let args = if crate::types::call_args::has_named_args(args) {
            args
        } else {
            expanded = crate::ir_lower::expand_static_call_spread_args(args);
            &expanded
        };
        let forwarded = self.normalized_function_arguments(installer, args);
        if forwarded.is_empty() && !args.is_empty() {
            // A call the planner refuses here may still bind an option lowering accepts.
            return self.unresolved_callable_hazard();
        }
        let option = forwarded.first().map(unwrap_named_arg);
        if option.is_some_and(|option| matches!(option.kind, ExprKind::Spread(_))) {
            return self.unresolved_callable_hazard();
        }
        let may_name = if installer == "assert_options" {
            may_name_assert_callback(option)
        } else {
            may_name_assert_callback_directive(option)
        };
        if may_name {
            if let Some(value) = forwarded.get(1) {
                self.scan_callable_argument(value);
            }
        }
    }

    /// Roots class metadata passed by a literal map source to an introspection callback.
    fn scan_array_map_class_introspection(&mut self, args: &[Expr]) {
        let [callback, source] = args else {
            return;
        };
        let callback = unwrap_named_arg(callback);
        match &unwrap_named_arg(source).kind {
            ExprKind::ArrayLiteral(items) => {
                for item in items {
                    self.scan_class_introspection_callable(callback, std::slice::from_ref(item));
                }
            }
            ExprKind::ArrayLiteralAssoc(items) => {
                for (_, item) in items {
                    self.scan_class_introspection_callable(callback, std::slice::from_ref(item));
                }
            }
            _ => {}
        }
    }

    /// Roots class metadata selected by a known class-introspection callable invocation.
    fn scan_class_introspection_callable(&mut self, callable: &Expr, args: &[Expr]) {
        let names = self.callable_function_names(unwrap_named_arg(callable));
        for name in names {
            match name.as_str() {
                "get_class_vars" => {
                    self.scan_get_class_vars_argument(&name, args, 0);
                }
                "get_class_methods" => {
                    self.get_class_methods_probe(args);
                }
                _ => {}
            }
        }
    }

    /// Returns statically tracked free-function names represented by one callable expression.
    fn callable_function_names(&self, callable: &Expr) -> HashSet<String> {
        match &callable.kind {
            ExprKind::StringLiteral(name) if !name.contains("::") => {
                [php_symbol_key(name.trim_start_matches('\\'))]
                    .into_iter()
                    .collect()
            }
            ExprKind::FirstClassCallable(CallableTarget::Function(name)) => {
                [php_symbol_key(name.as_str().trim_start_matches('\\'))]
                    .into_iter()
                    .collect()
            }
            ExprKind::Variable(name) => self
                .variable_callables
                .get(name)
                .cloned()
                .unwrap_or_default(),
            ExprKind::Ternary {
                then_expr,
                else_expr,
                ..
            } => {
                let mut names = self.callable_function_names(then_expr);
                names.extend(self.callable_function_names(else_expr));
                names
            }
            ExprKind::NullCoalesce { value, default }
            | ExprKind::ShortTernary { value, default } => {
                let mut names = self.callable_function_names(value);
                names.extend(self.callable_function_names(default));
                names
            }
            _ => HashSet::new(),
        }
    }

    /// Resolves one normalized class-name argument and optionally marks it runtime-instantiated.
    fn scan_class_argument(
        &mut self,
        function: &str,
        args: &[Expr],
        index: usize,
        instantiated: bool,
    ) -> Option<String> {
        let argument = self.normalized_function_arguments(function, args).get(index).cloned();
        let Some(argument) = argument.as_ref().map(unwrap_named_arg) else {
            self.usage.hazards.dynamic_class = true;
            return None;
        };
        let classes = self.expr_classes_checked(argument).unwrap_or_default();
        if classes.is_empty() {
            if instantiated {
                self.usage.hazards.dynamic_class = true;
            } else {
                self.usage.hazards.probe_dynamic_classes = true;
            }
            return None;
        }
        let mut first = None;
        for class in classes {
            if instantiated {
                self.usage.classes.insert(class.clone());
                self.usage.instantiated_classes.insert(class.clone());
            } else {
                self.usage.declaration_only_classes.insert(class.clone());
            }
            if first.is_none() {
                first = Some(class);
            }
        }
        first
    }

    /// Records `get_class_vars()` targets structurally while remembering that their
    /// property/constant defaults must survive pruning for the introspection result.
    fn scan_get_class_vars_argument(&mut self, function: &str, args: &[Expr], index: usize) {
        let argument = self
            .normalized_function_arguments(function, args)
            .get(index)
            .cloned();
        let Some(argument) = argument.as_ref().map(unwrap_named_arg) else {
            self.usage.hazards.dynamic_class = true;
            self.usage.introspection_default_all_classes = true;
            return;
        };
        let classes = self.expr_classes_checked(argument).unwrap_or_default();
        if classes.is_empty() {
            self.usage.hazards.probe_dynamic_classes = true;
            self.usage.introspection_default_all_classes = true;
            return;
        }
        for class in classes {
            self.usage.declaration_only_classes.insert(class.clone());
            self.usage.introspection_default_classes.insert(class);
        }
    }

    /// Records a literal or computed `get_class_methods()` target structurally without
    /// widening dynamic method hazards or making the target class behavioral.
    pub(super) fn get_class_methods_probe(&mut self, args: &[Expr]) {
        let Some(normalized) = self.normalized_builtin_arguments("get_class_methods", args)
        else {
            self.usage.hazards.probe_dynamic_classes = true;
            self.usage.hazards.probe_dynamic_methods = true;
            return;
        };
        let Some(target) = normalized.first().map(unwrap_named_arg) else {
            self.usage.hazards.probe_dynamic_classes = true;
            self.usage.hazards.probe_dynamic_methods = true;
            return;
        };
        if let ExprKind::StringLiteral(name) = &target.kind {
            let key = php_symbol_key(name.trim_start_matches('\\'));
            self.usage.declaration_only_classes.insert(key.clone());
            self.usage.probe_method_classes.insert(key);
            return;
        }
        let classes = self.expr_classes_checked(target).unwrap_or_default();
        if classes.is_empty() {
            self.usage.hazards.probe_dynamic_classes = true;
            self.usage.hazards.probe_dynamic_methods = true;
        } else {
            for class in classes {
                self.usage.declaration_only_classes.insert(class.clone());
                self.usage.probe_method_classes.insert(class.clone());
                self.usage.probe_method_subclass_roots.insert(class);
            }
        }
    }

    /// Records arguments bound to registry parameters recognized as callbacks.
    pub(super) fn scan_builtin_callback_arguments(&mut self, name: &str, args: &[Expr]) {
        let Some(definition) = crate::builtins::registry::lookup(name) else {
            return;
        };
        let callback_indices =
            crate::builtins::registry::callback_parameter_indices(definition);
        if callback_indices.is_empty() {
            return;
        }
        let Some(signature) = crate::builtins::registry::function_sig(name) else {
            return;
        };
        let call_span = args
            .first()
            .map(|arg| arg.span)
            .unwrap_or_else(crate::span::Span::dummy);
        let Ok(plan) = crate::types::call_args::plan_call_args(
            &signature,
            args,
            call_span,
            false,
            false,
        ) else {
            self.unresolved_callable_hazard();
            return;
        };
        let normalized = plan.normalized_args();
        for index in callback_indices {
            let Some(callback) = normalized.get(index).map(unwrap_named_arg) else {
                if args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_))) {
                    self.unresolved_callable_hazard();
                }
                continue;
            };
            match &callback.kind {
                ExprKind::Closure { .. } | ExprKind::Null => {}
                ExprKind::FirstClassCallable(target) => self.scan_callable_target(target),
                ExprKind::StringLiteral(_) | ExprKind::ArrayLiteral(_) => {
                    self.callable_or_hazard(Some(callback));
                }
                _ => {
                    self.unresolved_callable_hazard();
                }
            }
        }
    }

    /// Records link libraries contributed by one registry-backed builtin call.
    pub(super) fn record_builtin_requirements(&mut self, name: &str, args: &[Expr]) {
        let Some(definition) = crate::builtins::registry::lookup(name) else {
            return;
        };
        let requirements = match definition.spec.semantics.requirements {
            crate::builtins::semantics::BuiltinRequirements::Static(requirements) => {
                requirements.to_vec()
            }
            crate::builtins::semantics::BuiltinRequirements::Shared(resolve) => {
                let normalized = self
                    .normalized_builtin_arguments(name, args)
                    .unwrap_or_else(|| args.to_vec());
                resolve(&crate::builtins::semantics::BuiltinRequirementInput {
                    args: &normalized,
                })
            }
        };
        for requirement in requirements {
            match requirement {
                crate::builtins::semantics::BuiltinRequirement::Bridge(library) => {
                    self.usage.required_libraries.insert(library.to_string());
                    self.usage.runtime_bridge_libraries.insert(library.to_string());
                }
                crate::builtins::semantics::BuiltinRequirement::BridgeIdentity(library)
                | crate::builtins::semantics::BuiltinRequirement::SystemLibrary(library)
                | crate::builtins::semantics::BuiltinRequirement::MacOsLibrary(library) => {
                    self.usage.required_libraries.insert(library.to_string());
                }
                crate::builtins::semantics::BuiltinRequirement::RuntimeFeature(_) => {}
            }
        }
    }

    /// Records the startup `assert.callback` (`--ini`, `elephc.toml`) as a callable target of
    /// the executable roots: `{main}` binds it when it starts.
    pub(super) fn record_startup_assert_callback(&mut self) {
        let Some(text) = crate::codegen_support::startup_assertion_texts()[4].clone() else {
            return;
        };
        if !text.is_empty() {
            let callback = Expr::new(ExprKind::StringLiteral(text), crate::span::Span::dummy());
            self.callable_or_hazard(Some(&callback));
        }
    }

    /// Records a literal free-function name or enables dynamic function reachability.
    pub(super) fn literal_function_or_hazard(&mut self, expr: Option<&Expr>) {
        if let Some(Expr { kind: ExprKind::StringLiteral(name), .. }) = expr {
            let key = php_symbol_key(name.trim_start_matches('\\'));
            if key.is_empty() {
                return;
            }
            self.usage.declaration_only_functions.insert(key.clone());
            self.usage.externs.insert(key);
            self.record_indirect_function_name(name);
        } else { self.usage.hazards.probe_dynamic_functions = true; }
    }

    /// Records a literal `is_callable` probe structurally. It never calls the target.
    pub(super) fn is_callable_probe(&mut self, expr: Option<&Expr>) {
        let Some(expr) = expr.map(unwrap_named_arg) else {
            self.usage.hazards.probe_dynamic_functions = true;
            self.usage.hazards.probe_dynamic_classes = true;
            self.usage.hazards.probe_dynamic_methods = true;
            if self.in_eval_fragment {
                self.usage.hazards.dynamic_function = true;
                self.usage.hazards.dynamic_method = true;
                self.usage.hazards.dynamic_class = true;
            }
            return;
        };
        match &expr.kind {
            ExprKind::StringLiteral(name) => {
                if let Some((class, method)) = name.rsplit_once("::") {
                    let class = php_symbol_key(class.trim_start_matches('\\'));
                    let method = php_symbol_key(method);
                    self.usage.declaration_only_classes.insert(class.clone());
                    self.usage.declaration_only_methods.insert((class.clone(), method.clone(), true));
                    self.usage.declaration_only_methods.insert((class, method, false));
                } else {
                    let key = php_symbol_key(name.trim_start_matches('\\'));
                    if !key.is_empty() {
                        self.usage.declaration_only_functions.insert(key.clone());
                        self.usage.externs.insert(key);
                    }
                }
            }
            ExprKind::ArrayLiteral(values) if values.len() == 2 => {
                let first = unwrap_named_arg(&values[0]);
                let second = unwrap_named_arg(&values[1]);
                if let ExprKind::StringLiteral(class) = &first.kind {
                    let class = php_symbol_key(class.trim_start_matches('\\'));
                    self.usage.declaration_only_classes.insert(class.clone());
                    if let ExprKind::StringLiteral(method) = &second.kind {
                        let method = php_symbol_key(method);
                        self.usage.declaration_only_methods.insert((class.clone(), method.clone(), true));
                        self.usage.declaration_only_methods.insert((class, method, false));
                    } else {
                        self.usage.probe_method_classes.insert(class);
                    }
                } else {
                    let classes = self.expr_classes_checked(first).unwrap_or_default();
                    if classes.is_empty() {
                        self.usage.hazards.probe_dynamic_classes = true;
                        self.usage.hazards.probe_dynamic_methods = true;
                    } else {
                        for class in classes {
                            self.usage.declaration_only_classes.insert(class.clone());
                            if let ExprKind::StringLiteral(method) = &second.kind {
                                let method = php_symbol_key(method);
                                self.usage.declaration_only_methods.insert((class.clone(), method.clone(), true));
                                self.usage.declaration_only_methods.insert((class, method, false));
                            } else {
                                self.usage.probe_method_classes.insert(class);
                            }
                        }
                    }
                }
            }
            _ => {
                self.usage.hazards.probe_dynamic_functions = true;
                self.usage.hazards.probe_dynamic_classes = true;
                self.usage.hazards.probe_dynamic_methods = true;
                if self.in_eval_fragment {
                    self.usage.hazards.dynamic_function = true;
                    self.usage.hazards.dynamic_method = true;
                    self.usage.hazards.dynamic_class = true;
                }
            }
        }
    }

    /// Records a function name that is spelled where it is not a direct call: a string
    /// literal, a literal callable argument or a first-class callable. The callee can then be
    /// reached by a path the call-site scan cannot see, so its callers are not exhaustive.
    pub(super) fn record_indirect_function_name(&mut self, name: &str) {
        let name = name.trim_start_matches('\\');
        if name.is_empty()
            || name.len() > 192
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'\\' || b >= 0x80)
        {
            return;
        }
        self.usage.indirect_functions.insert(php_symbol_key(name));
    }

    /// Scans a literal `eval` source as inline code, or widens every dynamic hazard when the
    /// source is only known at runtime, or does not parse (the interpreter reports that).
    ///
    /// A fragment that parses can reach exactly what the same code would reach inline: the
    /// names it calls, instantiates, extends or declares, plus whatever hazards it carries
    /// itself (`$f()`, `new $c`, a runtime `include`, a nested non-literal `eval`). Before this,
    /// any `eval` at all kept every declared function and class, and with them the whole
    /// lowered builtin surface: one `eval('echo 1;')` turned a four-line program into 65 MB of
    /// assembly. `literal_eval` records that an interpreter will still run, so the graph keeps
    /// the core classes it can conjure without naming them.
    pub(super) fn literal_eval_or_hazard(&mut self, expr: Option<&Expr>) {
        if let Some(Expr { kind: ExprKind::StringLiteral(source), .. }) = expr {
            if let Some(fragment) =
                crate::eval_aot::parse_literal_fragment(source, crate::strict_php::is_enabled())
            {
                let outer = std::mem::replace(&mut self.in_eval_fragment, true);
                self.scan_nested(&fragment, true);
                self.in_eval_fragment = outer;
                self.usage.hazards.literal_eval = true;
                return;
            }
        }
        self.widen_dynamic_hazards();
    }

    /// Widens the function, method and class hazards together, as a runtime-named lookup of
    /// unknown shape requires.
    pub(super) fn widen_dynamic_hazards(&mut self) {
        self.usage.hazards.unseen_callers = true;
        self.usage.hazards.dynamic_function = true;
        self.usage.hazards.dynamic_method = true;
        self.usage.hazards.dynamic_class = true;
    }

    /// Widens the hazards of a callable whose shape is only known at runtime (`$f()`,
    /// `call_user_func($argv[1])`, `usort($a, $cb)`, `Closure::fromCallable($x)`). Inline, the
    /// compiled dispatcher can only reach the functions and methods of the classes the program
    /// names elsewhere, so the class hazard stays untouched. Inside a literal eval fragment the
    /// interpreter resolves `Hidden::ping` out of the string itself, reaching a class nothing
    /// else keeps, so the class hazard widens there as well (this is what every eval used to do
    /// unconditionally).
    pub(super) fn unresolved_callable_hazard(&mut self) {
        self.usage.hazards.dynamic_function = true;
        self.usage.hazards.dynamic_method = true;
        if self.in_eval_fragment {
            self.usage.hazards.dynamic_class = true;
        }
    }

    /// Records a literal callable descriptor or widens both callable hazard classes.
    pub(super) fn callable_or_hazard(&mut self, expr: Option<&Expr>) {
        match expr.map(|expr| &expr.kind) {
            Some(ExprKind::StringLiteral(name)) if name.contains("::") => {
                if let Some((class, method)) = name.rsplit_once("::") {
                    let class = self.record_class(class);
                    self.record_named_callable_method(class, method);
                }
            }
            Some(ExprKind::StringLiteral(name)) => {
                self.record_callable(name);
                self.record_indirect_function_name(name);
                self.record_callable_builtin_requirements(name);
            }
            Some(ExprKind::ArrayLiteral(values)) if values.len() == 2 => self.scan_array_callable(values),
            _ => self.unresolved_callable_hazard(),
        }
    }

    /// Records a `Class::method` / `['Class', 'method']` callable target as BOTH the static and
    /// the instance method. The runtime validates such a callable against the declared method:
    /// a non-static method reached this way must still exist to be refused as "cannot be called
    /// statically" rather than reported as missing, which is exactly what PHP prints.
    fn record_named_callable_method(&mut self, class: String, method: &str) {
        let method = php_symbol_key(method);
        self.usage.methods.insert((class.clone(), method.clone(), true));
        self.usage.methods.insert((class, method, false));
    }

    /// Scans one argument whose checker-validated parameter type permits a callable.
    fn scan_callable_argument(&mut self, argument: &Expr) {
        let argument = unwrap_named_arg(argument);
        match &argument.kind {
            ExprKind::Closure { .. } | ExprKind::Null => {}
            ExprKind::FirstClassCallable(target) => self.scan_callable_target(target),
            ExprKind::StringLiteral(_) | ExprKind::ArrayLiteral(_) => {
                self.callable_or_hazard(Some(argument));
            }
            _ => {
                self.unresolved_callable_hazard();
            }
        }
    }

    /// Records `method_exists` literal method probes without treating them as dynamic lookup.
    pub(super) fn method_exists(&mut self, args: &[Expr]) {
        let Some(normalized) = self.normalized_builtin_arguments("method_exists", args) else {
            self.usage.hazards.probe_dynamic_classes = true;
            self.usage.hazards.probe_dynamic_methods = true;
            return;
        };
        let Some(target) = normalized.first().map(unwrap_named_arg) else {
            self.usage.hazards.probe_dynamic_classes = true;
            self.usage.hazards.probe_dynamic_methods = true;
            return;
        };
        let classes = self.expr_classes_checked(target).unwrap_or_default();
        self.usage.declaration_only_classes.extend(classes.iter().cloned());
        if !matches!(target.kind, ExprKind::StringLiteral(_)) {
            self.usage
                .probe_method_subclass_roots
                .extend(classes.iter().cloned());
        }
        let Some(method) = normalized.get(1).map(unwrap_named_arg) else {
            if classes.is_empty() {
                self.usage.hazards.probe_dynamic_classes = true;
                self.usage.hazards.probe_dynamic_methods = true;
            } else {
                self.usage.probe_method_classes.extend(classes);
            }
            return;
        };
        let ExprKind::StringLiteral(method) = &method.kind else {
            if classes.is_empty() {
                self.usage.hazards.probe_dynamic_classes = true;
                self.usage.hazards.probe_dynamic_methods = true;
            } else {
                self.usage.probe_method_classes.extend(classes);
            }
            return;
        };
        let method = php_symbol_key(method);
        if classes.is_empty() {
            self.usage
                .declaration_only_wildcard_methods
                .insert((method.clone(), false));
            self.usage
                .declaration_only_wildcard_methods
                .insert((method, true));
            // `ArrayObject::getIteratorClass()` probes its stored iterator class, which is
            // already rooted as the `ArrayIterator` family; it must not pin unrelated classes.
            if !self
                .current_class
                .as_deref()
                .is_some_and(|class| php_symbol_key(class) == php_symbol_key("ArrayObject"))
            {
                self.usage.hazards.probe_dynamic_classes = true;
            }
        }
        else {
            for class in classes {
                self.usage
                    .declaration_only_methods
                    .insert((class.clone(), method.clone(), false));
                self.usage.declaration_only_methods.insert((class, method.clone(), true));
            }
        }
    }

    /// Records a literal class probe structurally or enables dynamic class reachability.
    pub(super) fn literal_class_or_hazard(&mut self, expr: Option<&Expr>) {
        if let Some(Expr { kind: ExprKind::StringLiteral(name), .. }) = expr {
            let key = php_symbol_key(name.trim_start_matches('\\'));
            if !key.is_empty() {
                self.usage.declaration_only_classes.insert(key);
            }
        } else {
            self.usage.hazards.probe_dynamic_classes = true;
        }
    }

    /// Scans one first-class callable target.
    pub(super) fn scan_callable_target(&mut self, target: &CallableTarget) {
        match target {
            CallableTarget::Function(name) => {
                self.record_callable(name.as_str());
                self.record_indirect_function_name(name.as_str());
                self.record_callable_builtin_requirements(name.as_str());
            }
            CallableTarget::StaticMethod { receiver, method } => self.record_static_method(receiver, method),
            CallableTarget::Method { object, method } => { self.record_instance_method(object, method); self.scan_expr(object); }
        }
    }

    /// Recognizes a two-element literal callable array and records its method target.
    pub(super) fn scan_array_callable(&mut self, values: &[Expr]) {
        if values.len() != 2 { return; }
        // Inside a literal fragment the interpreter resolves `[$argv[1], $argv[2]]`, `[$c, 'm']`
        // or a receiver only partly known (`[$x ?: 'Missing', 'm']`) against every class, so a
        // pair that is not a literal class name or a variable of known class widens the class
        // hazard exactly like a runtime callable string does.
        if self.in_eval_fragment {
            let receiver = unwrap_named_arg(&values[0]);
            let receiver_known = match &receiver.kind {
                ExprKind::StringLiteral(_) => true,
                ExprKind::Variable(_) => !self.expr_classes(receiver).is_empty(),
                _ => false,
            };
            let method_literal =
                matches!(unwrap_named_arg(&values[1]).kind, ExprKind::StringLiteral(_));
            if !(receiver_known && method_literal) {
                self.unresolved_callable_hazard();
            }
        }
        let ExprKind::StringLiteral(method) = &unwrap_named_arg(&values[1]).kind else {
            let receiver_classes = self.expr_classes(unwrap_named_arg(&values[0]));
            self.usage.classes.extend(receiver_classes);
            self.usage.hazards.dynamic_method = true;
            return;
        };
        let first = unwrap_named_arg(&values[0]);
        match &first.kind {
            ExprKind::StringLiteral(class) => {
                let class = self.record_class(class);
                self.record_named_callable_method(class, method);
            }
            _ => {
                let classes = self.expr_classes(first);
                if classes.is_empty() {
                    let method = php_symbol_key(method);
                    self.usage.wildcard_methods.insert((method.clone(), false));
                    self.usage.wildcard_methods.insert((method, true));
                    self.usage.hazards.dynamic_class = true;
                }
                else {
                    let method = php_symbol_key(method);
                    for class in classes {
                        self.usage
                            .methods
                            .insert((class.clone(), method.clone(), false));
                        self.usage.methods.insert((class, method.clone(), true));
                    }
                }
            }
        }
    }

    /// Records one instance-method reference using local new-object facts when available.
    pub(super) fn record_instance_method(&mut self, object: &Expr, method: &str) {
        let method = php_symbol_key(method);
        if let ExprKind::Variable(variable) = &object.kind {
            let methods = self
                .usage
                .variable_methods
                .entry(variable.clone())
                .or_default();
            methods.insert((method.clone(), false));
            methods.insert((method.clone(), true));
        }
        let classes = self.expr_classes(object);
        if classes.is_empty() {
            self.usage.wildcard_methods.insert((method.clone(), false));
            self.usage.wildcard_methods.insert((method, true));
        } else {
            for class in classes {
                self.usage
                    .methods
                    .insert((class.clone(), method.clone(), false));
                self.usage.methods.insert((class, method.clone(), true));
            }
        }
    }

    /// Records implicit instance calls emitted for one compiler-managed runtime protocol.
    pub(super) fn record_protocol_methods(&mut self, receiver: &Expr, methods: &[&str]) {
        if !self.expr_may_be_object(receiver) {
            return;
        }
        self.record_protocol_methods_for_classes(self.expr_classes(receiver), methods);
    }

    /// Records implicit protocol calls for a variable-backed receiver without fabricating AST.
    pub(super) fn record_variable_protocol_methods(&mut self, variable: &str, methods: &[&str]) {
        if self
            .definitely_non_object_variables
            .contains(variable)
        {
            return;
        }
        let classes = self
            .variable_classes
            .get(variable)
            .cloned()
            .unwrap_or_default();
        self.record_protocol_methods_for_classes(classes, methods);
    }

    /// Adds exact or wildcard method edges for the resolved runtime-protocol receiver set.
    fn record_protocol_methods_for_classes(
        &mut self,
        classes: HashSet<String>,
        methods: &[&str],
    ) {
        for method in methods {
            let method = php_symbol_key(method);
            if classes.is_empty() {
                self.usage.wildcard_methods.insert((method, false));
            } else {
                self.usage.methods.extend(
                    classes
                        .iter()
                        .cloned()
                        .map(|class| (class, method.clone(), false)),
                );
            }
        }
    }

    /// Records the complete Iterator and IteratorAggregate call surface for one source.
    fn record_iterator_protocol(&mut self, receiver: &Expr) {
        self.record_protocol_methods(
            receiver,
            &["getIterator", "rewind", "valid", "current", "key", "next"],
        );
    }

    /// Records one static-method reference and its receiver class when statically known.
    pub(super) fn record_static_method(&mut self, receiver: &StaticReceiver, method: &str) {
        if let Some(class) = self.receiver_class(receiver) {
            self.usage.classes.insert(class.clone());
            let method = php_symbol_key(method);
            let methods = if matches!(receiver, StaticReceiver::Parent) {
                &mut self.usage.scoped_methods
            } else {
                &mut self.usage.methods
            };
            methods.insert((class.clone(), method.clone(), true));
            methods.insert((class, method, false));
        } else {
            let method = php_symbol_key(method);
            self.usage.wildcard_methods.insert((method.clone(), true));
            self.usage.wildcard_methods.insert((method, false));
        }
    }

    /// Scans a static receiver for a named class dependency.
    pub(super) fn scan_receiver(&mut self, receiver: &StaticReceiver) {
        if let Some(class) = self.receiver_class(receiver) { self.usage.classes.insert(class); }
    }

    /// Resolves a static receiver to its named, current, or immediate parent class.
    pub(super) fn receiver_class(&self, receiver: &StaticReceiver) -> Option<String> {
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
            StaticReceiver::Named(name) => Some(self.class_key(name.as_str())),
            StaticReceiver::Self_ | StaticReceiver::Static => self.current_class.as_deref().map(php_symbol_key),
            StaticReceiver::Parent => self.parent_class.as_deref().map(php_symbol_key),
            StaticReceiver::Dynamic(_) => None,
        }
    }

    /// Unions statically evident receiver classes without reviving an opaque variable fact.
    pub(super) fn remember_assignment(&mut self, name: &str, value: &Expr) {
        self.definitely_non_object_variables.remove(name);
        let classes = self.expr_classes_checked(value);
        // A checker-known non-object return (for example `DateTime::__elephc_timezone_ids():
        // array`) makes the assigned local non-iterable through the protocol methods, so a
        // later `foreach ($ids as ...)` must not record wildcard iterator edges. String and
        // array callables still need the callable tracking below.
        if !self.expr_may_be_object(value) {
            self.variable_classes.remove(name);
            self.definitely_non_object_variables.insert(name.to_string());
        } else if let Some(classes) = classes.filter(|classes| !classes.is_empty()) {
            if !self.invalidated_variables.contains(name) {
                self.variable_classes
                    .entry(name.to_string())
                    .or_default()
                    .extend(classes);
            }
        } else {
            self.forget_variable(name);
        }
        let callables = self.callable_function_names(value);
        if !callables.is_empty() {
            self.variable_callables
                .entry(name.to_string())
                .or_default()
                .extend(callables);
        }
    }

    /// Records the declared receiver domain of a typed local even when its initializer is null.
    pub(super) fn remember_typed_assignment(
        &mut self,
        name: &str,
        type_expr: &TypeExpr,
        value: &Expr,
    ) {
        self.definitely_non_object_variables.remove(name);
        let mut classes = self.type_classes(type_expr);
        if let Some(value_classes) = self.expr_classes_checked(value) {
            classes.extend(value_classes);
        }
        if classes.is_empty() {
            if type_is_definitely_non_object(type_expr) {
                self.variable_classes.remove(name);
                self.definitely_non_object_variables
                    .insert(name.to_string());
            } else {
                self.forget_variable(name);
            }
        } else if !self.invalidated_variables.contains(name) {
            self.variable_classes
                .entry(name.to_string())
                .or_default()
                .extend(classes);
        }
    }

    /// Permanently makes one local receiver opaque for the remainder of this conservative scan.
    pub(super) fn forget_variable(&mut self, name: &str) {
        self.variable_classes.remove(name);
        self.variable_callables.remove(name);
        self.definitely_non_object_variables.remove(name);
        self.invalidated_variables.insert(name.to_string());
    }

    /// Returns whether an expression may carry an object that implements a runtime protocol.
    fn expr_may_be_object(&self, expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Variable(name) => !self.definitely_non_object_variables.contains(name),
            ExprKind::This
            | ExprKind::NewObject { .. }
            | ExprKind::NewDynamic { .. }
            | ExprKind::NewDynamicObject { .. }
            | ExprKind::NewScopedObject { .. } => true,
            ExprKind::Ternary {
                then_expr,
                else_expr,
                ..
            } => self.expr_may_be_object(then_expr) || self.expr_may_be_object(else_expr),
            ExprKind::NullCoalesce { value, default }
            | ExprKind::ShortTernary { value, default } => {
                self.expr_may_be_object(value) || self.expr_may_be_object(default)
            }
            ExprKind::IntLiteral(_)
            | ExprKind::FloatLiteral(_)
            | ExprKind::StringLiteral(_)
            | ExprKind::BoolLiteral(_)
            | ExprKind::Null
            | ExprKind::ArrayLiteral(_)
            | ExprKind::ArrayLiteralAssoc(_)
            | ExprKind::ArrayLiteralMixed(_)
            | ExprKind::ClassConstant { .. }
            | ExprKind::ObjectClassName { .. }
            | ExprKind::BufferNew { .. }
            | ExprKind::Cast { .. }
            | ExprKind::PtrCast { .. } => false,
            // A call whose checker-known return cannot be an object never needs an
            // iteration-protocol edge. Without this, `foreach (DateTime::__elephc_timezone_ids()
            // as ...)` recorded wildcard `getIterator`/`rewind`/... methods on every live class,
            // pulling the PDO statement iterator graph into a program that never iterates it.
            ExprKind::FunctionCall { name, .. } => self
                .call_signatures
                .and_then(|index| index.function_returns_object(name))
                .unwrap_or(true),
            ExprKind::StaticMethodCall { receiver, method, .. } => {
                let classes = self.receiver_class(receiver).into_iter().collect::<HashSet<_>>();
                self.call_signatures
                    .and_then(|index| index.method_returns_object(&classes, method, true))
                    .unwrap_or(true)
            }
            ExprKind::MethodCall { object, method, .. } => {
                let classes = self.expr_classes(object);
                self.call_signatures
                    .and_then(|index| index.method_returns_object(&classes, method, false))
                    .unwrap_or(true)
            }
            _ => true,
        }
    }

    /// Returns statically evident runtime classes for a narrow set of value expressions.
    pub(super) fn expr_classes(&self, expr: &Expr) -> HashSet<String> {
        match &expr.kind {
            ExprKind::Variable(name) => self.variable_classes.get(name).cloned().unwrap_or_default(),
            ExprKind::This => self.current_class.iter().map(|name| php_symbol_key(name)).collect(),
            ExprKind::NewObject { class_name, .. } => [php_symbol_key(class_name.as_str())].into_iter().collect(),
            ExprKind::StringLiteral(name) => [php_symbol_key(name.trim_start_matches('\\'))].into_iter().collect(),
            ExprKind::ClassConstant { receiver } => {
                self.receiver_class(receiver).into_iter().collect()
            }
            ExprKind::ObjectClassName { object } => self.expr_classes(object),
            ExprKind::Ternary {
                then_expr,
                else_expr,
                ..
            } => {
                let mut classes = self.expr_classes(then_expr);
                classes.extend(self.expr_classes(else_expr));
                classes
            }
            ExprKind::NullCoalesce { value, default }
            | ExprKind::ShortTernary { value, default } => {
                let mut classes = self.expr_classes(value);
                classes.extend(self.expr_classes(default));
                classes
            }
            _ => HashSet::new(),
        }
    }

    /// Returns statically evident classes only when every branch is resolved, or `None`
    /// when an unresolved branch could produce any other class value.
    pub(super) fn expr_classes_checked(&self, expr: &Expr) -> Option<HashSet<String>> {
        match &expr.kind {
            ExprKind::Ternary {
                then_expr,
                else_expr,
                ..
            } => {
                let then_classes = self.expr_classes_checked(then_expr)?;
                let else_classes = self.expr_classes_checked(else_expr)?;
                Some(then_classes.into_iter().chain(else_classes).collect())
            }
            ExprKind::NullCoalesce { value, default }
            | ExprKind::ShortTernary { value, default } => {
                let value_classes = self.expr_classes_checked(value)?;
                let default_classes = self.expr_classes_checked(default)?;
                Some(value_classes.into_iter().chain(default_classes).collect())
            }
            ExprKind::ObjectClassName { object } => self.expr_classes_checked(object),
            ExprKind::Null => Some(HashSet::new()),
            _ => {
                let classes = self.expr_classes(expr);
                (!classes.is_empty()).then_some(classes)
            }
        }
    }

    /// Returns concrete class/interface receiver candidates declared by a local type hint.
    pub(super) fn type_classes(&self, type_expr: &TypeExpr) -> HashSet<String> {
        match type_expr {
            TypeExpr::Named(name)
                if !matches!(
                    name.as_str().to_ascii_lowercase().as_str(),
                    "array" | "mixed" | "callable" | "object" | "void"
                ) => [self.class_key(name.as_str())].into_iter().collect(),
            TypeExpr::Nullable(inner) => self.type_classes(inner),
            TypeExpr::Union(types) | TypeExpr::Intersection(types) => types
                .iter()
                .flat_map(|type_expr| self.type_classes(type_expr))
                .collect(),
            _ => HashSet::new(),
        }
    }

    /// Applies callable and by-reference parameter effects of a direct function call.
    fn scan_function_signature_arguments(&mut self, function: &str, args: &[Expr]) {
        let signatures: Vec<_> = self
            .call_signatures
            .and_then(|signatures| signatures.function(function))
            .into_iter()
            .collect();
        self.scan_signature_arguments(&signatures, args);
    }

    /// Applies callable and by-reference parameter effects of a direct method call.
    fn scan_method_signature_arguments(
        &mut self,
        classes: &HashSet<String>,
        method: &str,
        is_static: bool,
        args: &[Expr],
    ) {
        let method = php_symbol_key(method);
        let signatures = self
            .call_signatures
            .map(|index| index.method(classes, &method, is_static))
            .unwrap_or_default();
        self.scan_signature_arguments(&signatures, args);
    }

    /// Applies every reachability-relevant parameter contract shared by calls.
    fn scan_signature_arguments(&mut self, signatures: &[FunctionSig], args: &[Expr]) {
        for signature in signatures {
            let callable_indices: Vec<_> = signature
                .params
                .iter()
                .enumerate()
                .filter_map(|(index, (_, ty))| php_type_may_be_callable(ty).then_some(index))
                .collect();
            if callable_indices.is_empty() {
                continue;
            }
            let normalized = self.normalized_arguments(signature, args);
            if normalized.is_empty() && !args.is_empty() {
                self.unresolved_callable_hazard();
                continue;
            }
            for index in callable_indices {
                if let Some(argument) = normalized.get(index) {
                    self.scan_callable_argument(argument);
                } else if args.iter().any(|argument| matches!(argument.kind, ExprKind::Spread(_))) {
                    self.unresolved_callable_hazard();
                }
            }
        }
        self.invalidate_ref_arguments(signatures, args);
    }

    /// Normalizes one call against a known signature, preserving named and static-spread mapping.
    fn normalized_arguments(&self, signature: &FunctionSig, args: &[Expr]) -> Vec<Expr> {
        let call_span = args
            .first()
            .map(|argument| argument.span)
            .unwrap_or_else(crate::span::Span::dummy);
        crate::types::call_args::plan_call_args(signature, args, call_span, false, true)
            .map(|plan| plan.normalized_args())
            .unwrap_or_default()
    }

    /// Normalizes arguments using the checker, extern, or registry signature for a function.
    fn normalized_function_arguments(&self, function: &str, args: &[Expr]) -> Vec<Expr> {
        self.call_signatures
            .and_then(|signatures| signatures.function(function))
            .or_else(|| crate::builtins::registry::function_sig(function))
            .map(|signature| self.normalized_arguments(&signature, args))
            .unwrap_or_else(|| args.to_vec())
    }

    /// Normalizes one registry builtin exactly like checker-side builtin validation.
    fn normalized_builtin_arguments(&self, function: &str, args: &[Expr]) -> Option<Vec<Expr>> {
        let signature = crate::builtins::registry::function_sig(function)?;
        let call_span = args
            .first()
            .map(|argument| argument.span)
            .unwrap_or_else(crate::span::Span::dummy);
        crate::types::call_args::plan_call_args(
            &signature,
            args,
            call_span,
            true,
            false,
        )
        .ok()
        .map(|plan| plan.normalized_args())
    }

    /// Uses the shared argument planner to find storage that a reachable callable may rebind.
    fn invalidate_ref_arguments(&mut self, signatures: &[FunctionSig], args: &[Expr]) {
        let mut variables = HashSet::new();
        for signature in signatures {
            if !signature.ref_params.iter().any(|by_ref| *by_ref) {
                continue;
            }
            let call_span = args
                .first()
                .map(|argument| argument.span)
                .unwrap_or_else(crate::span::Span::dummy);
            let Ok(plan) = crate::types::call_args::plan_call_args(
                signature,
                args,
                call_span,
                false,
                true,
            ) else {
                self.usage.hazards.dynamic_method = true;
                continue;
            };
            for (index, argument) in plan.normalized_args().iter().enumerate() {
                if !signature
                    .ref_params
                    .get(index)
                    .copied()
                    .unwrap_or_else(|| {
                        signature.variadic.is_some()
                            && signature.ref_params.last().copied().unwrap_or(false)
                    })
                {
                    continue;
                }
                if let ExprKind::Variable(variable) = &unwrap_named_arg(argument).kind {
                    variables.insert(variable.clone());
                }
                if let ExprKind::ArrayAccess { array, .. } = &unwrap_named_arg(argument).kind {
                    self.record_protocol_methods(array, &["__elephc_reference"]);
                }
            }
        }
        for variable in variables {
            self.forget_variable(&variable);
        }
    }

    /// Records a free-function/extern callable key.
    pub(super) fn record_callable(&mut self, name: &str) -> String {
        let key = php_symbol_key(name.trim_start_matches('\\'));
        if self.in_eval_fragment {
            // A fragment's call is made by the interpreter, with arguments built there.
            self.usage.indirect_functions.insert(key.clone());
        }
        self.usage.functions.insert(key.clone()); self.usage.externs.insert(key.clone());
        // The proc_open() family's lowerings call their `__elephc_proc_*` prelude twins (and
        // `proc_open()` a second pipes helper) directly. Root them here rather than at direct
        // call sites, so `call_user_func('proc_nice', 0)` and other callable references to a
        // proc builtin keep the helpers alive too.
        for helper in crate::builtins::proc::prelude_helpers_for(&key) {
            self.usage.functions.insert(helper.to_string());
            self.usage.externs.insert(helper.to_string());
        }
        key
    }

    /// Records a class key and applies conservative Reflection hazards.
    pub(super) fn record_class(&mut self, name: &str) -> String {
        let key = self.class_key(name);
        if self.in_eval_fragment {
            self.usage.fragment_classes.insert(key.clone());
        }
        if let Some(operators) = elephc_builtin_contract::lookup_class(&key).and_then(|class| class.operators) {
            if let Some(method) = operators.json {
                self.usage.methods.insert((key.clone(), php_symbol_key(method), false));
            }
            for (_, method) in operators.native_casts {
                self.usage.methods.insert((key.clone(), php_symbol_key(method), false));
            }
            for (_, method) in operators.arithmetic {
                self.usage.methods.insert((key.clone(), php_symbol_key(method), true));
            }
            for (_, method) in operators.bitwise {
                self.usage.methods.insert((key.clone(), php_symbol_key(method), true));
            }
            for (_, method) in operators.shift {
                self.usage.methods.insert((key.clone(), php_symbol_key(method), true));
            }
            if let Some(method) = operators.compare {
                self.usage.methods.insert((key.clone(), php_symbol_key(method), true));
            }
            if let Some(method) = operators.boolean {
                self.usage.methods.insert((key.clone(), php_symbol_key(method), false));
            }
            if let Some(method) = operators.bit_not {
                self.usage.methods.insert((key.clone(), php_symbol_key(method), false));
            }
            if let Some(casts) = operators.casts {
                for method in [casts.to_int, casts.to_float, casts.to_number, casts.to_bool]
                    .into_iter()
                    .flatten()
                {
                    self.usage.methods.insert((key.clone(), php_symbol_key(method), false));
                }
            }
        }
        if matches!(key.rsplit('\\').next(), Some("reflectionfunction" | "reflectionmethod")) {
            self.usage.hazards.reflection_callable_class = true;
        }
        if key
            .rsplit('\\')
            .next()
            .is_some_and(|name| name.starts_with("reflection"))
        {
            self.usage.hazards.dynamic_function = true;
            self.usage.hazards.dynamic_method = true;
            self.usage.hazards.dynamic_class = true;
        }
        self.usage.classes.insert(key.clone()); key
    }

    /// Normalizes a named or scope-relative class reference in the current method context.
    pub(super) fn class_key(&self, name: &str) -> String {
        match name.trim_start_matches('\\').to_ascii_lowercase().as_str() {
            "self" | "static" => self.current_class.as_deref().map(php_symbol_key).unwrap_or_else(|| php_symbol_key(name)),
            "parent" => self.parent_class.as_deref().map(php_symbol_key).unwrap_or_else(|| php_symbol_key(name)),
            _ => php_symbol_key(name.trim_start_matches('\\')),
        }
    }

    /// Records builtin-library needs of a literal callable in a declared callable position.
    pub(super) fn record_declared_callable_literal(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::NamedArg { value, .. }
            | ExprKind::ErrorSuppress(value)
            | ExprKind::Assignment { value, .. } => {
                self.record_declared_callable_literal(value);
            }
            ExprKind::StringLiteral(name) if !name.contains("::") => {
                self.record_callable_builtin_requirements(name);
            }
            ExprKind::Ternary { then_expr, else_expr, .. } => {
                self.record_declared_callable_literal(then_expr);
                self.record_declared_callable_literal(else_expr);
            }
            ExprKind::NullCoalesce { value, default }
            | ExprKind::ShortTernary { value, default } => {
                self.record_declared_callable_literal(value);
                self.record_declared_callable_literal(default);
            }
            ExprKind::Match { arms, default, .. } => {
                for (_, result) in arms {
                    self.record_declared_callable_literal(result);
                }
                if let Some(default) = default {
                    self.record_declared_callable_literal(default);
                }
            }
            _ => {}
        }
    }

    /// Records requirements of a builtin named as a callable value using empty-argument
    /// conservative resolution (first-class syntax, string callback, declared callable literal).
    pub(super) fn record_callable_builtin_requirements(&mut self, name: &str) {
        let key = php_symbol_key(name.trim_start_matches('\\'));
        let Some(definition) = crate::builtins::registry::lookup(&key) else {
            return;
        };
        let requirements = match definition.spec.semantics.requirements {
            crate::builtins::semantics::BuiltinRequirements::Static(requirements) => {
                requirements.to_vec()
            }
            crate::builtins::semantics::BuiltinRequirements::Shared(resolve) => resolve(
                &crate::builtins::semantics::BuiltinRequirementInput { args: &[] },
            ),
        };
        for requirement in requirements {
            match requirement {
                crate::builtins::semantics::BuiltinRequirement::Bridge(library) => {
                    self.usage.required_libraries.insert(library.to_string());
                    self.usage.runtime_bridge_libraries.insert(library.to_string());
                }
                crate::builtins::semantics::BuiltinRequirement::BridgeIdentity(library)
                | crate::builtins::semantics::BuiltinRequirement::SystemLibrary(library)
                | crate::builtins::semantics::BuiltinRequirement::MacOsLibrary(library) => {
                    self.usage.required_libraries.insert(library.to_string());
                }
                crate::builtins::semantics::BuiltinRequirement::RuntimeFeature(_) => {}
            }
        }
    }

    /// Scans a slice of expressions in source order.
    pub(super) fn scan_exprs(&mut self, expressions: &[Expr]) {
        for expression in expressions { self.scan_expr(expression); }
    }

    /// Records setter hooks reachable through an assignment target before scanning its value shape.
    pub(super) fn scan_assignment_target(&mut self, target: &Expr) {
        match &target.kind {
            ExprKind::PropertyAccess { object, property }
            | ExprKind::NullsafePropertyAccess { object, property } => {
                self.record_instance_method(object, &property_hook_set_method(property));
            }
            ExprKind::DynamicPropertyAccess { .. }
            | ExprKind::NullsafeDynamicPropertyAccess { .. } => {
                self.usage.hazards.dynamic_method = true;
            }
            ExprKind::ArrayAccess { array, .. } => {
                self.record_protocol_methods(array, &["__elephc_reference", "__elephc_fetch_for_write"]);
                self.scan_assignment_target(array);
            }
            _ => {}
        }
    }

}

/// Returns whether a declared PHP parameter type can receive a callable descriptor.
fn php_type_may_be_callable(ty: &crate::types::PhpType) -> bool {
    match ty {
        crate::types::PhpType::Callable | crate::types::PhpType::DeclaredCallable => true,
        crate::types::PhpType::Union(types) => types.iter().any(php_type_may_be_callable),
        _ => false,
    }
}

/// Removes a named-argument wrapper when inspecting builtin control arguments.
fn unwrap_named_arg(expr: &Expr) -> &Expr {
    if let ExprKind::NamedArg { value, .. } = &expr.kind { value } else { expr }
}

/// Converts a literal `call_user_func_array()` argument array into ordinary call arguments.
fn static_call_user_func_array_args(arg_array: &Expr) -> Option<Vec<Expr>> {
    match &arg_array.kind {
        ExprKind::ArrayLiteral(items) => Some(items.clone()),
        ExprKind::ArrayLiteralAssoc(pairs) => {
            let mut args = Vec::with_capacity(pairs.len());
            for (key, value) in pairs {
                match &key.kind {
                    ExprKind::StringLiteral(name) => args.push(Expr::new(
                        ExprKind::NamedArg {
                            name: name.clone(),
                            value: Box::new(value.clone()),
                        },
                        value.span,
                    )),
                    ExprKind::IntLiteral(_) => args.push(value.clone()),
                    _ => return None,
                }
            }
            Some(args)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    const CALLBACK_BUILTINS: &[&str] = &[
        "array_all",
        "array_any",
        "array_diff_uassoc",
        "array_diff_ukey",
        "array_filter",
        "array_find",
        "array_find_key",
        "array_intersect_uassoc",
        "array_intersect_ukey",
        "array_map",
        "array_reduce",
        "array_udiff",
        "array_udiff_assoc",
        "array_udiff_uassoc",
        "array_uintersect",
        "array_uintersect_assoc",
        "array_uintersect_uassoc",
        "array_walk",
        "array_walk_recursive",
        "call_user_func",
        "call_user_func_array",
        "forward_static_call",
        "forward_static_call_array",
        "iterator_apply",
        "mb_ereg_replace_callback",
        "ob_start",
        "pcntl_signal",
        "preg_replace_callback",
        "register_shutdown_function",
        "register_tick_function",
        "set_error_handler",
        "set_exception_handler",
        "spl_autoload_register",
        "spl_autoload_unregister",
        "uasort",
        "uksort",
        "unregister_tick_function",
        "usort",
    ];

    /// Verifies every callback-consuming AOT builtin exposes structural scanner metadata.
    #[test]
    fn callback_builtin_registry_contract_is_complete() {
        let mut registry_callbacks = crate::builtins::registry::names()
            .filter(|name| {
                crate::builtins::registry::lookup(name).is_some_and(|definition| {
                    !crate::builtins::registry::callback_parameter_indices(definition).is_empty()
                })
            })
            .collect::<Vec<_>>();
        registry_callbacks.sort_unstable();

        assert_eq!(
            registry_callbacks,
            CALLBACK_BUILTINS,
            "callback-taking builtins must expose structural callback metadata or a callable type",
        );
    }

    /// Verifies the legacy `$callback` convention cannot bypass structural callback metadata.
    #[test]
    fn callback_named_registry_parameters_are_declared() {
        for builtin_name in crate::builtins::registry::names() {
            let definition = crate::builtins::registry::lookup(builtin_name)
                .expect("registry names must resolve to builtin definitions");
            let callback_indices =
                crate::builtins::registry::callback_parameter_indices(definition);
            for (index, (parameter, _)) in definition.params.iter().enumerate() {
                if parameter == "callback" {
                    assert!(
                        callback_indices.contains(&index),
                        "{}() parameter ${parameter} must declare structural callback metadata or a callable type",
                        definition.name,
                    );
                }
            }
        }
    }
}

/// Returns the key of the installer a literal callable string names when it is `ini_set`,
/// `ini_alter` or `assert_options`, which can store `assert.callback`.
fn assert_callback_installer(callback: &Expr) -> Option<String> {
    let ExprKind::StringLiteral(name) = &callback.kind else {
        return None;
    };
    let installer = php_symbol_key(name.trim_start_matches('\\'));
    matches!(installer.as_str(), "ini_set" | "ini_alter" | "assert_options").then_some(installer)
}

/// Returns whether an `assert_options()` option can be `ASSERT_CALLBACK` (2): it is that value
/// or constant, or not known before run time.
fn may_name_assert_callback(option: Option<&Expr>) -> bool {
    match option.map(|option| &option.kind) {
        Some(ExprKind::IntLiteral(value)) => *value == 2,
        Some(ExprKind::ConstRef(name)) => {
            let name = name.as_str().trim_start_matches('\\');
            !name.starts_with("ASSERT_") || name == "ASSERT_CALLBACK"
        }
        _ => true,
    }
}

/// Returns whether an `ini_set()` directive can be `assert.callback`: it is that name, or not
/// known before run time, since the ini wrapper stores and binds the callback either way.
fn may_name_assert_callback_directive(directive: Option<&Expr>) -> bool {
    match directive.map(|directive| &directive.kind) {
        Some(ExprKind::StringLiteral(name)) => name.eq_ignore_ascii_case("assert.callback"),
        _ => true,
    }
}
