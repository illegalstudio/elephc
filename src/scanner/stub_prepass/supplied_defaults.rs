//! Purpose:
//! Supplied-default prepass: indexes every reachable call's argument shape and clears
//! parameter defaults that every call supplies.
//!
//! Called from:
//! - `crate::scanner::stub_prepass::prepare_stub_program`.
//!
//! Key details:
//! - Spreads, dynamic calls, reflection/first-class callables, and unknown call shapes keep
//!   defaults intact.

use std::collections::{HashMap, HashSet};

use crate::parser::ast::{CallableTarget, Expr, ExprKind, InstanceOfTarget, Stmt, StmtKind};

/// One callable's normalized call-site argument supply.
#[derive(Clone, Debug)]
struct CallSupply {
    calls: usize,
    min_positional: usize,
    common_named: HashSet<String>,
    unknown: bool,
}

impl Default for CallSupply {
    /// Starts empty before the first call shape is recorded.
    fn default() -> Self {
        Self {
            calls: 0,
            min_positional: usize::MAX,
            common_named: HashSet::new(),
            unknown: false,
        }
    }
}

impl CallSupply {
    /// Records one call's positional and named argument shape.
    fn record(&mut self, args: &[Expr]) {
        self.calls += 1;
        if args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_))) {
            self.unknown = true;
            return;
        }
        let mut positional = 0;
        let mut named = HashSet::new();
        for arg in args {
            if let ExprKind::NamedArg { name, .. } = &arg.kind {
                named.insert(name.clone());
            } else {
                positional += 1;
            }
        }
        if self.calls == 1 {
            self.min_positional = positional;
            self.common_named = named;
        } else {
            self.min_positional = self.min_positional.min(positional);
            self.common_named.retain(|name| named.contains(name));
        }
    }

    /// Whether every recorded call supplies positional index `index` or named `name`.
    fn supplies(&self, index: usize, name: &str) -> bool {
        self.calls > 0 && !self.unknown && (self.min_positional > index || self.common_named.contains(name))
    }

    /// Merges another receiver class's call shapes for the same effective method owner.
    fn merge(&mut self, other: &CallSupply) {
        if self.calls == 0 {
            *self = other.clone();
            return;
        }
        self.calls += other.calls;
        self.min_positional = self.min_positional.min(other.min_positional);
        self.common_named.retain(|name| other.common_named.contains(name));
        self.unknown |= other.unknown;
    }
}

/// Program-wide function/method call-shape index used to drop always-supplied defaults.
#[derive(Default)]
pub(super) struct CallSites {
    functions: HashMap<String, CallSupply>,
    methods: HashMap<(String, String), CallSupply>,
    unknown_methods: HashMap<String, CallSupply>,
    variable_classes: HashMap<String, String>,
    current_class: Option<String>,
    parents: HashMap<String, String>,
    trait_uses: HashMap<String, Vec<String>>,
    declared_methods: HashSet<(String, String)>,
    pub(super) dynamic: bool,
}

/// Collects every call site's argument shape over the whole program.
pub(super) fn collect_call_sites(program: &[Stmt]) -> CallSites {
    let mut sites = CallSites::default();
    for statement in program {
        collect_stmt_calls(statement, &mut sites);
    }
    sites.resolve_inherited_method_calls();
    sites
}

impl CallSites {
    /// Resolves receiver classes to the declaring method owner before clearing defaults.
    fn resolve_inherited_method_calls(&mut self) {
        let raw = std::mem::take(&mut self.methods);
        for ((class, method), supply) in raw {
            let mut visited = HashSet::new();
            self.resolve_method_supply(&class, &method, &supply, &mut visited);
        }
    }

    /// Follows class parents and trait compositions to merge one call shape into the
    /// declaration that owns the called method, giving an own method precedence over a
    /// trait method and a trait method precedence over an inherited parent method.
    fn resolve_method_supply(
        &mut self,
        class: &str,
        method: &str,
        supply: &CallSupply,
        visited: &mut HashSet<String>,
    ) {
        if !visited.insert(class.to_string()) {
            return;
        }
        let key = (class.to_string(), method.to_string());
        if self.declared_methods.contains(&key) {
            self.methods.entry(key).or_default().merge(supply);
            return;
        }
        let traits = self.trait_uses.get(class).cloned().unwrap_or_default();
        let mut matched_trait = false;
        for trait_name in traits {
            if self.trait_declares_method(&trait_name, method) {
                matched_trait = true;
                self.resolve_method_supply(&trait_name, method, supply, visited);
            }
        }
        if matched_trait {
            return;
        }
        if let Some(parent) = self.parents.get(class).cloned() {
            self.resolve_method_supply(&parent, method, supply, visited);
        }
    }

    /// Returns whether `trait_name` or a trait it composes declares `method`.
    fn trait_declares_method(&self, trait_name: &str, method: &str) -> bool {
        let mut stack = vec![trait_name.to_string()];
        let mut seen = HashSet::new();
        while let Some(current) = stack.pop() {
            if !seen.insert(current.clone()) {
                continue;
            }
            if self
                .declared_methods
                .contains(&(current.clone(), method.to_string()))
            {
                return true;
            }
            if let Some(uses) = self.trait_uses.get(&current) {
                stack.extend(uses.iter().cloned());
            }
        }
        false
    }
}

/// Intersects local receiver-class maps, keeping only class facts common to every path.
fn intersect_variable_classes(
    left: &HashMap<String, String>,
    right: &HashMap<String, String>,
) -> HashMap<String, String> {
    left.iter()
        .filter(|(name, class)| right.get(*name) == Some(*class))
        .map(|(name, class)| (name.clone(), class.clone()))
        .collect()
}

/// Merges alternative branch outcomes by intersecting their variable-class maps.
fn merge_variable_class_outcomes(
    outcomes: &[HashMap<String, String>],
) -> HashMap<String, String> {
    let mut iter = outcomes.iter();
    let Some(first) = iter.next() else {
        return HashMap::new();
    };
    iter.fold(first.clone(), |merged, next| {
        intersect_variable_classes(&merged, next)
    })
}

/// Records the trait names one class, trait or enum composes.
fn record_trait_uses(
    sites: &mut CallSites,
    owner: &str,
    trait_uses: &[crate::parser::ast::TraitUse],
) {
    for trait_use in trait_uses {
        for trait_name in &trait_use.trait_names {
            sites
                .trait_uses
                .entry(owner.to_string())
                .or_default()
                .push(crate::names::php_symbol_key(trait_name.as_str()));
        }
    }
}

/// Records one class-like declaration's methods and property defaults for call-shape collection.
fn collect_class_members(
    sites: &mut CallSites,
    class_key: &str,
    methods: &[crate::parser::ast::ClassMethod],
    properties: &[crate::parser::ast::ClassProperty],
) {
    for method in methods {
        sites.declared_methods.insert((
            class_key.to_string(),
            crate::names::php_symbol_key(&method.name),
        ));
    }
    for method in methods {
        let previous_vars = std::mem::take(&mut sites.variable_classes);
        let previous_class = sites.current_class.replace(class_key.to_string());
        for (_, _, default, _) in &method.params {
            if let Some(default) = default {
                collect_expr_calls(default, sites);
            }
        }
        for stmt in &method.body {
            collect_stmt_calls(stmt, sites);
        }
        sites.variable_classes = previous_vars;
        sites.current_class = previous_class;
    }
    for property in properties {
        if let Some(default) = &property.default {
            collect_expr_calls(default, sites);
        }
    }
}

/// Collects call shapes from one statement recursively.
fn collect_stmt_calls(statement: &Stmt, sites: &mut CallSites) {
    match &statement.kind {
        StmtKind::FunctionDecl { params, body, .. } => {
            for (_, _, default, _) in params {
                if let Some(default) = default {
                    collect_expr_calls(default, sites);
                }
            }
            let previous_vars = std::mem::take(&mut sites.variable_classes);
            let previous_class = sites.current_class.take();
            for stmt in body {
                collect_stmt_calls(stmt, sites);
            }
            sites.variable_classes = previous_vars;
            sites.current_class = previous_class;
        }
        StmtKind::ClassDecl { name, extends, trait_uses, methods, properties, .. } => {
            let class_key = crate::names::php_symbol_key(name.as_str());
            if let Some(parent) = extends {
                sites.parents.insert(
                    class_key.clone(),
                    crate::names::php_symbol_key(parent.as_str()),
                );
            }
            record_trait_uses(sites, &class_key, trait_uses);
            collect_class_members(sites, &class_key, methods, properties);
        }
        StmtKind::TraitDecl { name, trait_uses, methods, properties, .. } => {
            let class_key = crate::names::php_symbol_key(name.as_str());
            record_trait_uses(sites, &class_key, trait_uses);
            collect_class_members(sites, &class_key, methods, properties);
        }
        StmtKind::InterfaceDecl { name, methods, properties, .. } => {
            let class_key = crate::names::php_symbol_key(name.as_str());
            collect_class_members(sites, &class_key, methods, properties);
        }
        StmtKind::EnumDecl { name, trait_uses, methods, .. } => {
            let class_key = crate::names::php_symbol_key(name.as_str());
            record_trait_uses(sites, &class_key, trait_uses);
            collect_class_members(sites, &class_key, methods, &[]);
        }
        StmtKind::Assign { name, value } | StmtKind::TypedAssign { name, value, .. } => {
            collect_expr_calls(value, sites);
            if let ExprKind::NewObject { class_name, .. } = &value.kind {
                sites
                    .variable_classes
                    .insert(name.clone(), crate::names::php_symbol_key(class_name.as_str()));
            } else {
                sites.variable_classes.remove(name);
            }
        }
        StmtKind::RefAssign { target, source } => {
            sites.variable_classes.remove(target);
            collect_expr_calls(source, sites);
        }
        StmtKind::ListUnpack { vars, value } => {
            for var in vars {
                sites.variable_classes.remove(var);
            }
            collect_expr_calls(value, sites);
        }
        StmtKind::Foreach { key_var, value_var, array, body, .. } => {
            collect_expr_calls(array, sites);
            let incoming = sites.variable_classes.clone();
            sites.variable_classes = incoming.clone();
            if let Some(key) = key_var {
                sites.variable_classes.remove(key);
            }
            sites.variable_classes.remove(value_var);
            for stmt in body {
                collect_stmt_calls(stmt, sites);
            }
            let body_end = sites.variable_classes.clone();
            sites.variable_classes = intersect_variable_classes(&incoming, &body_end);
        }
        StmtKind::Echo(expr)
        | StmtKind::Throw(expr)
        | StmtKind::ExprStmt(expr)
        | StmtKind::ConstDecl { value: expr, .. }
        | StmtKind::StaticVar { init: expr, .. }
        | StmtKind::Include { path: expr, .. }
        | StmtKind::ArrayPush { value: expr, .. }
        | StmtKind::StaticPropertyAssign { value: expr, .. }
        | StmtKind::StaticPropertyArrayPush { value: expr, .. } => {
            collect_expr_calls(expr, sites);
        }
        StmtKind::Return(Some(expr)) => collect_expr_calls(expr, sites),
        StmtKind::ArrayAssign { index, value, .. }
        | StmtKind::StaticPropertyArrayAssign { index, value, .. } => {
            collect_expr_calls(index, sites);
            collect_expr_calls(value, sites);
        }
        StmtKind::NestedArrayAssign { target, value } => {
            collect_expr_calls(target, sites);
            collect_expr_calls(value, sites);
        }
        StmtKind::PropertyAssign { object, value, .. }
        | StmtKind::PropertyArrayPush { object, value, .. } => {
            collect_expr_calls(object, sites);
            collect_expr_calls(value, sites);
        }
        StmtKind::PropertyArrayAssign {
            object,
            index,
            value,
            ..
        } => {
            collect_expr_calls(object, sites);
            collect_expr_calls(index, sites);
            collect_expr_calls(value, sites);
        }
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => {
            collect_expr_calls(condition, sites);
            let incoming = sites.variable_classes.clone();
            let mut outcomes = Vec::new();
            sites.variable_classes = incoming.clone();
            for stmt in then_body {
                collect_stmt_calls(stmt, sites);
            }
            outcomes.push(sites.variable_classes.clone());
            for (condition, body) in elseif_clauses {
                sites.variable_classes = incoming.clone();
                collect_expr_calls(condition, sites);
                for stmt in body {
                    collect_stmt_calls(stmt, sites);
                }
                outcomes.push(sites.variable_classes.clone());
            }
            if let Some(body) = else_body {
                sites.variable_classes = incoming.clone();
                for stmt in body {
                    collect_stmt_calls(stmt, sites);
                }
                outcomes.push(sites.variable_classes.clone());
            } else {
                outcomes.push(incoming.clone());
            }
            sites.variable_classes = merge_variable_class_outcomes(&outcomes);
        }
        StmtKind::IfDef {
            then_body, else_body, ..
        } => {
            let incoming = sites.variable_classes.clone();
            let mut outcomes = Vec::new();
            sites.variable_classes = incoming.clone();
            for stmt in then_body {
                collect_stmt_calls(stmt, sites);
            }
            outcomes.push(sites.variable_classes.clone());
            sites.variable_classes = incoming.clone();
            if let Some(body) = else_body {
                for stmt in body {
                    collect_stmt_calls(stmt, sites);
                }
            }
            outcomes.push(sites.variable_classes.clone());
            sites.variable_classes = merge_variable_class_outcomes(&outcomes);
        }
        StmtKind::While { condition, body } => {
            collect_expr_calls(condition, sites);
            let incoming = sites.variable_classes.clone();
            sites.variable_classes = incoming.clone();
            for stmt in body {
                collect_stmt_calls(stmt, sites);
            }
            let body_end = sites.variable_classes.clone();
            sites.variable_classes = intersect_variable_classes(&incoming, &body_end);
        }
        StmtKind::DoWhile { body, condition } => {
            let incoming = sites.variable_classes.clone();
            sites.variable_classes = incoming.clone();
            for stmt in body {
                collect_stmt_calls(stmt, sites);
            }
            collect_expr_calls(condition, sites);
            let body_end = sites.variable_classes.clone();
            sites.variable_classes = intersect_variable_classes(&incoming, &body_end);
        }
        StmtKind::For {
            init,
            condition,
            update,
            body,
        } => {
            if let Some(init) = init {
                collect_stmt_calls(init, sites);
            }
            let incoming = sites.variable_classes.clone();
            sites.variable_classes = incoming.clone();
            if let Some(condition) = condition {
                collect_expr_calls(condition, sites);
            }
            if let Some(update) = update {
                collect_stmt_calls(update, sites);
            }
            for stmt in body {
                collect_stmt_calls(stmt, sites);
            }
            let body_end = sites.variable_classes.clone();
            sites.variable_classes = intersect_variable_classes(&incoming, &body_end);
        }
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => {
            collect_expr_calls(subject, sites);
            let incoming = sites.variable_classes.clone();
            let mut outcomes = Vec::new();
            for (conditions, body) in cases {
                sites.variable_classes = incoming.clone();
                for condition in conditions {
                    collect_expr_calls(condition, sites);
                }
                for stmt in body {
                    collect_stmt_calls(stmt, sites);
                }
                outcomes.push(sites.variable_classes.clone());
            }
            sites.variable_classes = incoming.clone();
            if let Some(body) = default {
                for stmt in body {
                    collect_stmt_calls(stmt, sites);
                }
            }
            outcomes.push(sites.variable_classes.clone());
            sites.variable_classes = merge_variable_class_outcomes(&outcomes);
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            let incoming = sites.variable_classes.clone();
            let mut outcomes = Vec::new();
            sites.variable_classes = incoming.clone();
            for stmt in try_body {
                collect_stmt_calls(stmt, sites);
            }
            outcomes.push(sites.variable_classes.clone());
            for catch in catches {
                sites.variable_classes = incoming.clone();
                for stmt in &catch.body {
                    collect_stmt_calls(stmt, sites);
                }
                outcomes.push(sites.variable_classes.clone());
            }
            sites.variable_classes = merge_variable_class_outcomes(&outcomes);
            if let Some(body) = finally_body {
                let merged_in = sites.variable_classes.clone();
                for stmt in body {
                    collect_stmt_calls(stmt, sites);
                }
                let _ = merged_in;
            }
        }
        StmtKind::Synthetic(body)
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. } => {
            for stmt in body {
                collect_stmt_calls(stmt, sites);
            }
        }
        _ => {}
    }
}

/// Records one free-function call shape.
fn record_function_call(sites: &mut CallSites, key: String, args: &[Expr]) {
    sites.functions.entry(key).or_default().record(args);
}

/// Records one method call shape against its receiver class, or the unknown-receiver fallback.
fn record_method_call(sites: &mut CallSites, class: Option<String>, method: String, args: &[Expr]) {
    if let Some(class) = class {
        sites
            .methods
            .entry((class, method))
            .or_default()
            .record(args);
    } else {
        sites.unknown_methods.entry(method).or_default().record(args);
    }
}

/// Resolves a receiver expression's statically known class from current local bindings.
fn receiver_class_for_call(sites: &CallSites, object: &Expr) -> Option<String> {
    match &object.kind {
        ExprKind::NewObject { class_name, .. } => {
            Some(crate::names::php_symbol_key(class_name.as_str()))
        }
        ExprKind::Variable(name) => sites.variable_classes.get(name).cloned(),
        ExprKind::This => sites.current_class.clone(),
        ExprKind::NewScopedObject { receiver, .. } => static_receiver_call_class(sites, receiver),
        _ => None,
    }
}

/// Resolves a static receiver to its class key when statically known.
fn static_receiver_call_class(
    sites: &CallSites,
    receiver: &crate::parser::ast::StaticReceiver,
) -> Option<String> {
    match receiver {
        crate::parser::ast::StaticReceiver::Named(name) => {
            Some(crate::names::php_symbol_key(name.as_str()))
        }
        crate::parser::ast::StaticReceiver::Self_
        | crate::parser::ast::StaticReceiver::Static => sites.current_class.clone(),
        _ => None,
    }
}

/// Collects call shapes from one expression recursively.
fn collect_expr_calls(expr: &Expr, sites: &mut CallSites) {
    match &expr.kind {
        ExprKind::FunctionCall { name, args } => {
            let key = crate::names::php_symbol_key(name.as_str().trim_start_matches('\\'));
            if matches!(key.as_str(), "call_user_func" | "call_user_func_array" | "eval") {
                sites.dynamic = true;
            }
            if let Some(definition) = crate::builtins::registry::lookup(&key) {
                if !crate::builtins::registry::callback_parameter_indices(definition).is_empty() {
                    sites.dynamic = true;
                }
            }
            record_function_call(sites, key, args);
            for arg in args {
                collect_expr_calls(arg, sites);
            }
        }
        ExprKind::MethodCall { object, method, args }
        | ExprKind::NullsafeMethodCall { object, method, args } => {
            let class = receiver_class_for_call(sites, object);
            if class.as_deref().is_some_and(|class| class.starts_with("reflection"))
                && matches!(
                    crate::names::php_symbol_key(method).as_str(),
                    "invoke" | "invokeargs" | "getclosure" | "newinstance" | "newinstanceargs"
                )
            {
                sites.dynamic = true;
            }
            record_method_call(
                sites,
                class,
                crate::names::php_symbol_key(method),
                args,
            );
            collect_expr_calls(object, sites);
            for arg in args {
                collect_expr_calls(arg, sites);
            }
        }
        ExprKind::StaticMethodCall { receiver, method, args } => {
            let class = static_receiver_call_class(sites, receiver);
            if class.as_deref().is_some_and(|class| class.starts_with("reflection")) {
                sites.dynamic = true;
            }
            record_method_call(
                sites,
                class,
                crate::names::php_symbol_key(method),
                args,
            );
            if let crate::parser::ast::StaticReceiver::Dynamic(receiver) = receiver {
                collect_expr_calls(receiver, sites);
            }
            for arg in args {
                collect_expr_calls(arg, sites);
            }
        }
        ExprKind::NewObject { class_name, args } => {
            let class = crate::names::php_symbol_key(class_name.as_str());
            if matches!(
                class.as_str(),
                "reflectionfunction" | "reflectionmethod" | "reflectionclass"
            ) {
                sites.dynamic = true;
            }
            record_method_call(sites, Some(class), "__construct".to_string(), args);
            for arg in args {
                collect_expr_calls(arg, sites);
            }
        }
        ExprKind::NewGeneric { args, .. } => {
            record_method_call(sites, None, "__construct".to_string(), args);
            for arg in args {
                collect_expr_calls(arg, sites);
            }
        }
        ExprKind::NewScopedObject { receiver, args } => {
            let class = static_receiver_call_class(sites, receiver);
            record_method_call(sites, class, "__construct".to_string(), args);
            if let crate::parser::ast::StaticReceiver::Dynamic(receiver) = receiver {
                collect_expr_calls(receiver, sites);
            }
            for arg in args {
                collect_expr_calls(arg, sites);
            }
        }
        ExprKind::NewDynamic { name_expr, args } => {
            sites.dynamic = true;
            collect_expr_calls(name_expr, sites);
            for arg in args {
                collect_expr_calls(arg, sites);
            }
        }
        ExprKind::NewDynamicObject {
            class_name, args, ..
        } => {
            sites.dynamic = true;
            collect_expr_calls(class_name, sites);
            for arg in args {
                collect_expr_calls(arg, sites);
            }
        }
        ExprKind::ExprCall { callee, args } => {
            sites.dynamic = true;
            collect_expr_calls(callee, sites);
            for arg in args {
                collect_expr_calls(arg, sites);
            }
        }
        ExprKind::ClosureCall { args, .. } | ExprKind::NullsafeDynamicMethodCall { args, .. } => {
            sites.dynamic = true;
            for arg in args {
                collect_expr_calls(arg, sites);
            }
        }
        ExprKind::FirstClassCallable(CallableTarget::Function(name)) => {
            let key = crate::names::php_symbol_key(name.as_str().trim_start_matches('\\'));
            sites.functions.entry(key).or_default().unknown = true;
        }
        ExprKind::FirstClassCallable(CallableTarget::Method { object, method }) => {
            sites
                .unknown_methods
                .entry(crate::names::php_symbol_key(method))
                .or_default()
                .unknown = true;
            collect_expr_calls(object, sites);
        }
        ExprKind::FirstClassCallable(CallableTarget::StaticMethod { receiver, method }) => {
            let class = static_receiver_call_class(sites, receiver);
            if let Some(class) = class {
                sites
                    .methods
                    .entry((class, crate::names::php_symbol_key(method)))
                    .or_default()
                    .unknown = true;
            } else {
                sites
                    .unknown_methods
                    .entry(crate::names::php_symbol_key(method))
                    .or_default()
                    .unknown = true;
            }
            if let crate::parser::ast::StaticReceiver::Dynamic(receiver) = receiver {
                collect_expr_calls(receiver, sites);
            }
        }
        ExprKind::Runtime(runtime) => {
            sites.dynamic = true;
            for value in runtime.exprs() {
                collect_expr_calls(value, sites);
            }
        }
        ExprKind::Reference(inner)
        | ExprKind::Negate(inner)
        | ExprKind::Not(inner)
        | ExprKind::BitNot(inner)
        | ExprKind::Throw(inner)
        | ExprKind::ErrorSuppress(inner)
        | ExprKind::Print(inner)
        | ExprKind::Spread(inner)
        | ExprKind::Cast { expr: inner, .. }
        | ExprKind::PtrCast { expr: inner, .. }
        | ExprKind::ObjectClassName { object: inner }
        | ExprKind::PropertyAccess { object: inner, .. }
        | ExprKind::NullsafePropertyAccess { object: inner, .. }
        | ExprKind::NamedArg { value: inner, .. }
        | ExprKind::Clone(inner)
        | ExprKind::YieldFrom(inner)
        | ExprKind::IncludeValue { path: inner, .. } => collect_expr_calls(inner, sites),
        ExprKind::BinaryOp { left, right, .. } => {
            collect_expr_calls(left, sites);
            collect_expr_calls(right, sites);
        }
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default } => {
            collect_expr_calls(value, sites);
            collect_expr_calls(default, sites);
        }
        ExprKind::Pipe { value, callable } => {
            collect_expr_calls(value, sites);
            collect_expr_calls(callable, sites);
        }
        ExprKind::InstanceOf { value, target } => {
            collect_expr_calls(value, sites);
            if let InstanceOfTarget::Expr(target) = target {
                collect_expr_calls(target, sites);
            }
        }
        ExprKind::Assignment {
            target,
            value,
            result_target,
            prelude,
            ..
        } => {
            collect_expr_calls(target, sites);
            collect_expr_calls(value, sites);
            if let Some(result_target) = result_target {
                collect_expr_calls(result_target, sites);
            }
            if let ExprKind::Variable(name) = &target.kind {
                if let ExprKind::NewObject { class_name, .. } = &value.kind {
                    sites.variable_classes.insert(
                        name.clone(),
                        crate::names::php_symbol_key(class_name.as_str()),
                    );
                } else {
                    sites.variable_classes.remove(name);
                }
            }
            for stmt in prelude {
                collect_stmt_calls(stmt, sites);
            }
        }
        ExprKind::ArrayAccess { array, index } => {
            collect_expr_calls(array, sites);
            collect_expr_calls(index, sites);
        }
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => {
            collect_expr_calls(condition, sites);
            collect_expr_calls(then_expr, sites);
            collect_expr_calls(else_expr, sites);
        }
        ExprKind::ArrayLiteral(items) => {
            for item in items {
                collect_expr_calls(item, sites);
            }
        }
        ExprKind::ArrayLiteralAssoc(entries) => {
            for (key, value) in entries {
                collect_expr_calls(key, sites);
                collect_expr_calls(value, sites);
            }
        }
        ExprKind::ArrayLiteralMixed(entries) => {
            for entry in entries {
                for value in entry.exprs() {
                    collect_expr_calls(value, sites);
                }
            }
        }
        ExprKind::Match {
            subject,
            arms,
            default,
        } => {
            collect_expr_calls(subject, sites);
            for (conditions, body) in arms {
                for condition in conditions {
                    collect_expr_calls(condition, sites);
                }
                collect_expr_calls(body, sites);
            }
            if let Some(default) = default {
                collect_expr_calls(default, sites);
            }
        }
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            collect_expr_calls(object, sites);
            collect_expr_calls(property, sites);
        }
        ExprKind::BufferNew { len, .. } => collect_expr_calls(len, sites),
        ExprKind::Yield { key, value } => {
            if let Some(key) = key {
                collect_expr_calls(key, sites);
            }
            if let Some(value) = value {
                collect_expr_calls(value, sites);
            }
        }
        ExprKind::Closure { params, body, .. } => {
            let _ = params;
            let previous_vars = std::mem::take(&mut sites.variable_classes);
            let previous_class = sites.current_class.take();
            for stmt in body {
                collect_stmt_calls(stmt, sites);
            }
            sites.variable_classes = previous_vars;
            sites.current_class = previous_class;
        }
        _ => {}
    }
}

/// Clears defaults that every recorded call supplies across all declarations.
pub(super) fn clear_supplied_defaults(program: &mut [Stmt], sites: &CallSites) {
    for statement in program {
        clear_stmt_defaults(statement, sites);
    }
}

/// Recursively clears always-supplied defaults in one statement tree.
fn clear_stmt_defaults(statement: &mut Stmt, sites: &CallSites) {
    match &mut statement.kind {
        StmtKind::FunctionDecl { name, params, body, .. } => {
            let key = crate::names::php_symbol_key(name);
            if let Some(supply) = sites.functions.get(&key) {
                clear_callable_defaults(params, supply);
            }
            for stmt in body {
                clear_stmt_defaults(stmt, sites);
            }
        }
        StmtKind::ClassDecl { name, methods, .. }
        | StmtKind::TraitDecl { name, methods, .. }
        | StmtKind::InterfaceDecl { name, methods, .. }
        | StmtKind::EnumDecl { name, methods, .. } => {
            let class_key = crate::names::php_symbol_key(name.as_str());
            for method in methods {
                let key = crate::names::php_symbol_key(&method.name);
                clear_method_defaults(&mut method.params, &class_key, &key, sites);
                for stmt in &mut method.body {
                    clear_stmt_defaults(stmt, sites);
                }
            }
        }
        StmtKind::If {
            then_body,
            elseif_clauses,
            else_body,
            ..
        } => {
            for stmt in then_body {
                clear_stmt_defaults(stmt, sites);
            }
            for (_, body) in elseif_clauses {
                for stmt in body {
                    clear_stmt_defaults(stmt, sites);
                }
            }
            if let Some(body) = else_body {
                for stmt in body {
                    clear_stmt_defaults(stmt, sites);
                }
            }
        }
        StmtKind::IfDef {
            then_body, else_body, ..
        } => {
            for stmt in then_body {
                clear_stmt_defaults(stmt, sites);
            }
            if let Some(body) = else_body {
                for stmt in body {
                    clear_stmt_defaults(stmt, sites);
                }
            }
        }
        StmtKind::While { body, .. }
        | StmtKind::DoWhile { body, .. }
        | StmtKind::Foreach { body, .. }
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. }
        | StmtKind::Synthetic(body) => {
            for stmt in body {
                clear_stmt_defaults(stmt, sites);
            }
        }
        StmtKind::For { init, update, body, .. } => {
            if let Some(init) = init {
                clear_stmt_defaults(init, sites);
            }
            if let Some(update) = update {
                clear_stmt_defaults(update, sites);
            }
            for stmt in body {
                clear_stmt_defaults(stmt, sites);
            }
        }
        StmtKind::Switch { cases, default, .. } => {
            for (_, body) in cases {
                for stmt in body {
                    clear_stmt_defaults(stmt, sites);
                }
            }
            if let Some(body) = default {
                for stmt in body {
                    clear_stmt_defaults(stmt, sites);
                }
            }
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            for stmt in try_body {
                clear_stmt_defaults(stmt, sites);
            }
            for catch in catches {
                for stmt in &mut catch.body {
                    clear_stmt_defaults(stmt, sites);
                }
            }
            if let Some(body) = finally_body {
                for stmt in body {
                    clear_stmt_defaults(stmt, sites);
                }
            }
        }
        _ => {}
    }
}

/// Drops method defaults only when every class-specific and unknown-receiver call supplies them.
fn clear_method_defaults(
    params: &mut [(String, Option<crate::parser::ast::TypeExpr>, Option<Expr>, bool)],
    class_key: &str,
    method_key: &str,
    sites: &CallSites,
) {
    let exact = sites
        .methods
        .get(&(class_key.to_string(), method_key.to_string()));
    let unknown = sites.unknown_methods.get(method_key);
    if exact.is_none() && unknown.is_none() {
        return;
    }
    for (index, (name, _, default, _)) in params.iter_mut().enumerate() {
        let supplied = exact.is_none_or(|supply| supply.supplies(index, name))
            && unknown.is_none_or(|supply| supply.supplies(index, name));
        if default.is_some() && supplied {
            *default = None;
        }
    }
}

/// Drops defaults for parameters every call supplies.
fn clear_callable_defaults(
    params: &mut [(String, Option<crate::parser::ast::TypeExpr>, Option<Expr>, bool)],
    supply: &CallSupply,
) {
    for (index, (name, _, default, _)) in params.iter_mut().enumerate() {
        if default.is_some() && supply.supplies(index, name) {
            *default = None;
        }
    }
}
