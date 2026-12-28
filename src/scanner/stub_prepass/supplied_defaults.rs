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
    /// Parameter indexes every recorded call supplies, counting positional arguments and
    /// mapping named arguments through the callee's parameter order.
    common_supplied: HashSet<usize>,
    unknown: bool,
}

impl Default for CallSupply {
    /// Starts empty before the first call shape is recorded.
    fn default() -> Self {
        Self {
            calls: 0,
            min_positional: usize::MAX,
            common_named: HashSet::new(),
            common_supplied: HashSet::new(),
            unknown: false,
        }
    }
}

impl CallSupply {
    /// Records one call's positional and named argument shape.
    fn record(&mut self, args: &[Expr], param_count: usize, param_names: &[String]) {
        self.calls += 1;
        if args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_))) {
            self.unknown = true;
            return;
        }
        let mut positional = 0;
        let mut named = HashSet::new();
        let mut supplied = HashSet::new();
        for arg in args {
            if let ExprKind::NamedArg { name, .. } = &arg.kind {
                named.insert(name.clone());
                if let Some(index) = crate::types::call_args::named_param_position(
                    param_names.iter().take(param_count).map(String::as_str),
                    name,
                ) {
                    supplied.insert(index);
                }
            } else {
                if positional < param_count {
                    supplied.insert(positional);
                }
                positional += 1;
            }
        }
        if self.calls == 1 {
            self.min_positional = positional;
            self.common_named = named;
            self.common_supplied = supplied;
        } else {
            self.min_positional = self.min_positional.min(positional);
            self.common_named.retain(|name| named.contains(name));
            self.common_supplied.retain(|index| supplied.contains(index));
        }
    }

    /// Whether every recorded call supplies positional index `index` or named `name`.
    fn supplies(&self, index: usize, name: &str) -> bool {
        if self.calls == 0 || self.unknown {
            return false;
        }
        if self.common_supplied.contains(&index) {
            return true;
        }
        self.min_positional > index
            || crate::types::call_args::named_param_position(
                self.common_named.iter().map(String::as_str),
                name,
            )
            .is_some()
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
        self.common_supplied.retain(|index| other.common_supplied.contains(index));
        self.unknown |= other.unknown;
    }
}

/// Collects variable names whose receiver/closure bindings may change inside a try body.
#[derive(Default)]
struct BindingWatch {
    names: HashSet<String>,
    all: bool,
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
    /// Parameter count and names per declared `(class, method)`, used to map named call
    /// arguments to parameter indexes when computing always-supplied defaults.
    method_param_shapes: HashMap<(String, String), (usize, Vec<String>)>,
    /// By-reference parameter flags per declared `(class, method)`.
    method_ref_params: HashMap<(String, String), Vec<bool>>,
    /// Parameter count and names per declared free function.
    function_param_shapes: HashMap<String, (usize, Vec<String>)>,
    /// By-reference parameter flags per declared free function.
    function_ref_params: HashMap<String, Vec<bool>>,
    /// Parameter count and names per closure literal, keyed by the literal expression span.
    closure_param_shapes: HashMap<crate::span::Span, (usize, Vec<String>)>,
    /// By-reference parameter flags per closure literal.
    closure_ref_params: HashMap<crate::span::Span, Vec<bool>>,
    /// Captured by-reference locals per closure literal: defining scope and names.
    closure_capture_refs: HashMap<crate::span::Span, (String, Vec<String>)>,
    /// Possible closure literal spans currently bound to each lexical variable binding.
    closure_bindings: HashMap<String, HashSet<crate::span::Span>>,
    /// Call shapes recorded against each closure literal value.
    closure_calls: HashMap<crate::span::Span, CallSupply>,
    /// Supplied shapes of immediate `(closure)(...)` calls, keyed by the closure expression span.
    immediate_closure_supplies: HashMap<crate::span::Span, CallSupply>,
    /// Active try-body watches collecting variable names whose receiver/closure bindings may
    /// have changed before an exception reaches a catch block.
    binding_watches: Vec<BindingWatch>,
    /// Globals each user function/method may write, from shared callable metadata.
    function_global_writes: HashMap<String, HashSet<String>>,
    function_writes_globals_all: HashSet<String>,
    method_global_writes: HashMap<String, HashSet<String>>,
    method_writes_globals_all: HashSet<String>,
    class_method_global_writes: HashMap<String, HashSet<String>>,
    class_method_writes_globals_all: HashSet<String>,
    pub(super) dynamic: bool,
}

impl CallSites {
    /// Records a receiver/closure binding change on every active try-body watch.
    fn touch_binding(&mut self, name: &str) {
        for watch in &mut self.binding_watches {
            watch.names.insert(name.to_string());
        }
    }

    /// Records an unknown write that may change any binding on every active try-body watch.
    fn touch_all_bindings(&mut self) {
        for watch in &mut self.binding_watches {
            watch.all = true;
        }
    }
}

/// Root lexical scope used to qualify closure bindings outside any callable.
const ROOT_CLOSURE_SCOPE: &str = "main";

/// Builds a deterministic nested scope identity from an AST declaration or closure span.
fn child_closure_scope(parent: &str, span: crate::span::Span) -> String {
    format!("{parent}/{:?}", span)
}

/// Builds the lexical scope identity of one class-like method body.
fn method_closure_scope(
    parent: &str,
    class_key: &str,
    method: &crate::parser::ast::ClassMethod,
) -> String {
    format!(
        "{parent}/{class_key}::{}@{:?}",
        crate::names::php_symbol_key(&method.name),
        method.span
    )
}

/// Keys a closure-valued local by its lexical scope and exact case-sensitive variable name.
fn closure_binding_key(scope: &str, name: &str) -> String {
    format!("{scope}\0{name}")
}

/// Returns the unique span of a closure literal behind transparent expression wrappers.
fn closure_literal_span(expr: &Expr) -> Option<crate::span::Span> {
    let literal = unwrap_transparent_expr(expr);
    matches!(literal.kind, ExprKind::Closure { .. }).then_some(literal.span)
}

/// Merges possible closure-value sets across alternative control-flow outcomes by union.
fn merge_closure_bindings(
    outcomes: &[HashMap<String, HashSet<crate::span::Span>>],
) -> HashMap<String, HashSet<crate::span::Span>> {
    let mut merged = HashMap::new();
    for outcome in outcomes {
        for (name, spans) in outcome {
            merged
                .entry(name.clone())
                .or_insert_with(HashSet::new)
                .extend(spans.iter().copied());
        }
    }
    merged
}

/// Returns the root local variable name of an argument that a by-reference parameter can
/// overwrite, unwrapping transparent value wrappers.
fn argument_variable_root(expr: &Expr) -> Option<&str> {
    let mut current = expr;
    loop {
        match &current.kind {
            ExprKind::Variable(name) => return Some(name.as_str()),
            ExprKind::Reference(inner)
            | ExprKind::ErrorSuppress(inner)
            | ExprKind::NamedArg { value: inner, .. } => current = inner,
            _ => return None,
        }
    }
}

/// Returns the root local variable of a reference source lvalue, if any.
fn reference_source_root(expr: &Expr) -> Option<&str> {
    match &expr.kind {
        ExprKind::Variable(name) => Some(name.as_str()),
        ExprKind::ArrayAccess { array, .. } => reference_source_root(array),
        ExprKind::Reference(inner)
        | ExprKind::ErrorSuppress(inner)
        | ExprKind::NamedArg { value: inner, .. } => reference_source_root(inner),
        _ => None,
    }
}

/// Clears receiver and closure bindings for arguments that a call may replace by reference.
///
/// When the callee's by-reference metadata is unavailable, any plain variable argument is
/// treated as potentially replaced so later method/closure calls keep their defaults.
fn invalidate_by_ref_arguments(
    sites: &mut CallSites,
    scope: &str,
    args: &[Expr],
    param_names: Option<&[String]>,
    ref_flags: Option<&[bool]>,
) {
    let mut positional = 0usize;
    for arg in args {
        let (value, param_index) = match &arg.kind {
            ExprKind::NamedArg { name, value } => {
                let index = param_names.and_then(|names| {
                    crate::types::call_args::named_param_position(
                        names.iter().map(String::as_str),
                        name,
                    )
                });
                (value.as_ref(), index)
            }
            _ => {
                let index = positional;
                positional += 1;
                (arg, Some(index))
            }
        };
        let may_replace = match ref_flags {
            Some(flags) => param_index
                .and_then(|index| flags.get(index))
                .copied()
                .unwrap_or(false),
            None => true,
        };
        if !may_replace {
            continue;
        }
        if let Some(root) = argument_variable_root(value) {
            sites.touch_binding(root);
            sites.variable_classes.remove(root);
            sites
                .closure_bindings
                .remove(&closure_binding_key(scope, root));
        }
    }
}

/// Clears outer bindings captured by reference when a known closure is invoked.
fn invalidate_capture_refs(
    sites: &mut CallSites,
    closure_scope: &str,
    capture_refs: &[String],
) {
    for name in capture_refs {
        sites.touch_binding(name);
        sites.variable_classes.remove(name);
        sites
            .closure_bindings
            .remove(&closure_binding_key(closure_scope, name));
    }
}

/// Clears receiver/closure bindings a callee may replace through writes to global storage.
fn invalidate_global_writes(
    sites: &mut CallSites,
    scope: &str,
    names: Option<&HashSet<String>>,
    writes_all: bool,
) {
    if writes_all {
        sites.touch_all_bindings();
        sites.variable_classes.clear();
        let prefix = format!("{scope}\0");
        sites
            .closure_bindings
            .retain(|key, _| !key.starts_with(&prefix));
        return;
    }
    if let Some(names) = names {
        for name in names {
            sites.touch_binding(name);
            sites.variable_classes.remove(name);
            sites
                .closure_bindings
                .remove(&closure_binding_key(scope, name));
        }
    }
}

/// Clears bindings for global names a method call may write, preferring class-qualified
/// metadata and falling back to the method-name summary.
fn invalidate_method_global_writes(
    sites: &mut CallSites,
    scope: &str,
    class: Option<&str>,
    method: &str,
) {
    let qualified = class.map(|class| format!("{}::{}", class, method));
    let names = qualified
        .as_ref()
        .and_then(|key| sites.class_method_global_writes.get(key))
        .cloned()
        .or_else(|| sites.method_global_writes.get(method).cloned());
    let writes_all = qualified
        .as_ref()
        .is_some_and(|key| sites.class_method_writes_globals_all.contains(key))
        || sites.method_writes_globals_all.contains(method);
    invalidate_global_writes(sites, scope, names.as_ref(), writes_all);
}

/// Returns the by-reference flags of a user function or builtin signature.
fn function_ref_flags(sites: &CallSites, key: &str) -> Option<Vec<bool>> {
    sites.function_ref_params.get(key).cloned().or_else(|| {
        crate::builtins::registry::function_sig(key).map(|sig| sig.ref_params)
    })
}

/// Returns the by-reference flags of a known class method, following parents and the same
/// case-insensitive owner fallback as parameter-shape lookup.
fn method_ref_flags(sites: &CallSites, class: Option<&str>, method: &str) -> Option<Vec<bool>> {
    let class = class?;
    let mut current = Some(class.to_string());
    let mut visited = HashSet::new();
    while let Some(owner) = current {
        if !visited.insert(owner.clone()) {
            break;
        }
        if let Some(flags) = sites
            .method_ref_params
            .get(&(owner.clone(), method.to_string()))
        {
            return Some(flags.clone());
        }
        current = sites.parents.get(&owner).cloned();
    }
    sites
        .method_ref_params
        .iter()
        .find(|((owner, name), _)| {
            owner.eq_ignore_ascii_case(class) && name.eq_ignore_ascii_case(method)
        })
        .map(|(_, flags)| flags.clone())
}

/// Returns the parameter count, names and by-reference flags of a closure literal span.
fn closure_ref_flags(sites: &CallSites, span: crate::span::Span) -> Option<Vec<bool>> {
    sites.closure_ref_params.get(&span).cloned()
}

/// Collects every call site's argument shape over the whole program.
pub(super) fn collect_call_sites(program: &[Stmt]) -> CallSites {
    let metadata = crate::global_decls::collect_user_callable_metadata(program);
    let mut sites = CallSites {
        function_global_writes: metadata.function_globals,
        function_writes_globals_all: metadata.function_globals_all,
        method_global_writes: metadata.method_globals,
        method_writes_globals_all: metadata.method_globals_all,
        class_method_global_writes: metadata.class_method_globals,
        class_method_writes_globals_all: metadata.class_method_globals_all,
        ..CallSites::default()
    };
    for statement in program {
        collect_stmt_calls(statement, &mut sites, ROOT_CLOSURE_SCOPE);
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
    scope: &str,
) {
    for method in methods {
        let method_key = crate::names::php_symbol_key(&method.name);
        sites.declared_methods.insert((
            class_key.to_string(),
            method_key.clone(),
        ));
        sites.method_param_shapes.insert(
            (class_key.to_string(), method_key.clone()),
            (
                method.params.len(),
                method
                    .params
                    .iter()
                    .map(|(name, _, _, _)| name.clone())
                    .collect(),
            ),
        );
        sites.method_ref_params.insert(
            (class_key.to_string(), method_key),
            method
                .params
                .iter()
                .map(|(_, _, _, is_ref)| *is_ref)
                .collect(),
        );
    }
    for method in methods {
        let previous_vars = std::mem::take(&mut sites.variable_classes);
        let previous_class = sites.current_class.replace(class_key.to_string());
        let method_scope = method_closure_scope(scope, class_key, method);
        for (_, _, default, _) in &method.params {
            if let Some(default) = default {
                collect_expr_calls(default, sites, &method_scope);
            }
        }
        for stmt in &method.body {
            collect_stmt_calls(stmt, sites, &method_scope);
        }
        sites.variable_classes = previous_vars;
        sites.current_class = previous_class;
    }
    for property in properties {
        if let Some(default) = &property.default {
            collect_expr_calls(default, sites, scope);
        }
    }
}

/// Unwraps transparent expression wrappers around a closure literal (`@$f`, reference, named arg).
fn unwrap_transparent_expr(expr: &Expr) -> &Expr {
    let mut current = expr;
    loop {
        current = match &current.kind {
            ExprKind::ErrorSuppress(inner)
            | ExprKind::Reference(inner)
            | ExprKind::NamedArg { value: inner, .. } => inner.as_ref(),
            _ => return current,
        };
    }
}

/// Mutable sibling of [`unwrap_transparent_expr`] for clearing supplied parameter defaults.
fn unwrap_transparent_expr_mut(expr: &mut Expr) -> &mut Expr {
    let transparent = matches!(
        &expr.kind,
        ExprKind::ErrorSuppress(_) | ExprKind::Reference(_) | ExprKind::NamedArg { .. }
    );
    if !transparent {
        return expr;
    }
    let inner = match &mut expr.kind {
        ExprKind::ErrorSuppress(inner)
        | ExprKind::Reference(inner)
        | ExprKind::NamedArg { value: inner, .. } => inner.as_mut(),
        _ => unreachable!("checked transparent wrapper above"),
    };
    unwrap_transparent_expr_mut(inner)
}

/// Collects call shapes from one statement recursively.
fn collect_stmt_calls(statement: &Stmt, sites: &mut CallSites, scope: &str) {
    match &statement.kind {
        StmtKind::FunctionDecl { name, params, body, .. } => {
            let key = crate::names::php_symbol_key(name);
            let function_scope = child_closure_scope(scope, statement.span);
            sites.function_param_shapes.insert(
                key.clone(),
                (
                    params.len(),
                    params.iter().map(|(name, _, _, _)| name.clone()).collect(),
                ),
            );
            sites.function_ref_params.insert(
                key,
                params.iter().map(|(_, _, _, is_ref)| *is_ref).collect(),
            );
            for (_, _, default, _) in params {
                if let Some(default) = default {
                    collect_expr_calls(default, sites, &function_scope);
                }
            }
            let previous_vars = std::mem::take(&mut sites.variable_classes);
            let previous_class = sites.current_class.take();
            for stmt in body {
                collect_stmt_calls(stmt, sites, &function_scope);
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
            collect_class_members(sites, &class_key, methods, properties, scope);
        }
        StmtKind::TraitDecl { name, trait_uses, methods, properties, .. } => {
            let class_key = crate::names::php_symbol_key(name.as_str());
            record_trait_uses(sites, &class_key, trait_uses);
            collect_class_members(sites, &class_key, methods, properties, scope);
        }
        StmtKind::InterfaceDecl { name, methods, properties, .. } => {
            let class_key = crate::names::php_symbol_key(name.as_str());
            collect_class_members(sites, &class_key, methods, properties, scope);
        }
        StmtKind::EnumDecl { name, trait_uses, methods, .. } => {
            let class_key = crate::names::php_symbol_key(name.as_str());
            record_trait_uses(sites, &class_key, trait_uses);
            collect_class_members(sites, &class_key, methods, &[], scope);
        }
        StmtKind::Assign { name, value } | StmtKind::TypedAssign { name, value, .. } => {
            collect_expr_calls(value, sites, scope);
            sites.touch_binding(name);
            let key = closure_binding_key(scope, name);
            match closure_literal_span(value) {
                Some(span) => {
                    sites.closure_bindings.insert(key, HashSet::from([span]));
                }
                None => {
                    sites.closure_bindings.remove(&key);
                }
            }
            if let ExprKind::NewObject { class_name, .. } = &value.kind {
                sites
                    .variable_classes
                    .insert(name.clone(), crate::names::php_symbol_key(class_name.as_str()));
            } else {
                sites.variable_classes.remove(name);
            }
        }
        StmtKind::RefAssign { target, source } => {
            sites.touch_binding(target);
            sites.variable_classes.remove(target);
            sites
                .closure_bindings
                .remove(&closure_binding_key(scope, target));
            if let Some(root) = reference_source_root(source) {
                sites.touch_binding(root);
                sites.variable_classes.remove(root);
                sites
                    .closure_bindings
                    .remove(&closure_binding_key(scope, root));
            }
            collect_expr_calls(source, sites, scope);
        }
        StmtKind::ListUnpack { vars, value } => {
            for var in vars {
                sites.touch_binding(var);
                sites.variable_classes.remove(var);
                sites
                    .closure_bindings
                    .remove(&closure_binding_key(scope, var));
            }
            collect_expr_calls(value, sites, scope);
        }
        StmtKind::Foreach { key_var, value_var, array, body, .. } => {
            collect_expr_calls(array, sites, scope);
            let incoming = sites.variable_classes.clone();
            let incoming_bindings = sites.closure_bindings.clone();
            let mut loop_classes = incoming.clone();
            let mut loop_bindings = incoming_bindings;
            let (body_end, loop_bindings) = loop {
                sites.variable_classes = loop_classes.clone();
                sites.closure_bindings = loop_bindings.clone();
                if let Some(key) = key_var {
                    sites.touch_binding(key);
                    sites.variable_classes.remove(key);
                    sites
                        .closure_bindings
                        .remove(&closure_binding_key(scope, key));
                }
                sites.touch_binding(value_var);
                sites.variable_classes.remove(value_var);
                sites
                    .closure_bindings
                    .remove(&closure_binding_key(scope, value_var));
                for stmt in body {
                    collect_stmt_calls(stmt, sites, scope);
                }
                let body_end = sites.variable_classes.clone();
                let body_bindings = sites.closure_bindings.clone();
                let next_bindings = merge_closure_bindings(&[loop_bindings.clone(), body_bindings]);
                let next_classes = intersect_variable_classes(&loop_classes, &body_end);
                if next_bindings == loop_bindings && next_classes == loop_classes {
                    break (body_end, loop_bindings);
                }
                loop_bindings = next_bindings;
                loop_classes = next_classes;
            };
            sites.variable_classes = intersect_variable_classes(&incoming, &body_end);
            sites.closure_bindings = loop_bindings;
        }
        StmtKind::Global { vars } => {
            for name in vars {
                sites.touch_binding(name);
                sites.variable_classes.remove(name);
                sites
                    .closure_bindings
                    .remove(&closure_binding_key(scope, name));
            }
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
            collect_expr_calls(expr, sites, scope);
        }
        StmtKind::Return(Some(expr)) => collect_expr_calls(expr, sites, scope),
        StmtKind::ArrayAssign { index, value, .. }
        | StmtKind::StaticPropertyArrayAssign { index, value, .. } => {
            collect_expr_calls(index, sites, scope);
            collect_expr_calls(value, sites, scope);
        }
        StmtKind::NestedArrayAssign { target, value } => {
            collect_expr_calls(target, sites, scope);
            collect_expr_calls(value, sites, scope);
        }
        StmtKind::PropertyAssign { object, value, .. }
        | StmtKind::PropertyArrayPush { object, value, .. } => {
            collect_expr_calls(object, sites, scope);
            collect_expr_calls(value, sites, scope);
        }
        StmtKind::PropertyArrayAssign {
            object,
            index,
            value,
            ..
        } => {
            collect_expr_calls(object, sites, scope);
            collect_expr_calls(index, sites, scope);
            collect_expr_calls(value, sites, scope);
        }
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => {
            collect_expr_calls(condition, sites, scope);
            let incoming = sites.variable_classes.clone();
            let incoming_bindings = sites.closure_bindings.clone();
            let mut outcomes = Vec::new();
            let mut binding_outcomes = Vec::new();
            sites.variable_classes = incoming.clone();
            sites.closure_bindings = incoming_bindings.clone();
            for stmt in then_body {
                collect_stmt_calls(stmt, sites, scope);
            }
            outcomes.push(sites.variable_classes.clone());
            binding_outcomes.push(sites.closure_bindings.clone());
            for (condition, body) in elseif_clauses {
                sites.variable_classes = incoming.clone();
                sites.closure_bindings = incoming_bindings.clone();
                collect_expr_calls(condition, sites, scope);
                for stmt in body {
                    collect_stmt_calls(stmt, sites, scope);
                }
                outcomes.push(sites.variable_classes.clone());
                binding_outcomes.push(sites.closure_bindings.clone());
            }
            if let Some(body) = else_body {
                sites.variable_classes = incoming.clone();
                sites.closure_bindings = incoming_bindings.clone();
                for stmt in body {
                    collect_stmt_calls(stmt, sites, scope);
                }
                outcomes.push(sites.variable_classes.clone());
                binding_outcomes.push(sites.closure_bindings.clone());
            } else {
                outcomes.push(incoming.clone());
                binding_outcomes.push(incoming_bindings.clone());
            }
            sites.variable_classes = merge_variable_class_outcomes(&outcomes);
            sites.closure_bindings = merge_closure_bindings(&binding_outcomes);
        }
        StmtKind::IfDef {
            then_body, else_body, ..
        } => {
            let incoming = sites.variable_classes.clone();
            let incoming_bindings = sites.closure_bindings.clone();
            let mut outcomes = Vec::new();
            let mut binding_outcomes = Vec::new();
            sites.variable_classes = incoming.clone();
            sites.closure_bindings = incoming_bindings.clone();
            for stmt in then_body {
                collect_stmt_calls(stmt, sites, scope);
            }
            outcomes.push(sites.variable_classes.clone());
            binding_outcomes.push(sites.closure_bindings.clone());
            sites.variable_classes = incoming.clone();
            sites.closure_bindings = incoming_bindings.clone();
            if let Some(body) = else_body {
                for stmt in body {
                    collect_stmt_calls(stmt, sites, scope);
                }
            }
            outcomes.push(sites.variable_classes.clone());
            binding_outcomes.push(sites.closure_bindings.clone());
            sites.variable_classes = merge_variable_class_outcomes(&outcomes);
            sites.closure_bindings = merge_closure_bindings(&binding_outcomes);
        }
        StmtKind::While { condition, body } => {
            let before_classes = sites.variable_classes.clone();
            let before_bindings = sites.closure_bindings.clone();
            let mut loop_classes = before_classes.clone();
            let mut loop_bindings = before_bindings;
            let (
                condition_end_classes,
                body_end_classes,
                condition_end_bindings,
                body_end_bindings,
            ) = loop {
                sites.variable_classes = loop_classes.clone();
                sites.closure_bindings = loop_bindings.clone();
                collect_expr_calls(condition, sites, scope);
                let condition_end_classes = sites.variable_classes.clone();
                let condition_end_bindings = sites.closure_bindings.clone();
                for stmt in body {
                    collect_stmt_calls(stmt, sites, scope);
                }
                let body_end_classes = sites.variable_classes.clone();
                let body_end_bindings = sites.closure_bindings.clone();
                let next_bindings = merge_closure_bindings(&[
                    loop_bindings.clone(),
                    body_end_bindings.clone(),
                ]);
                let next_classes = intersect_variable_classes(&loop_classes, &body_end_classes);
                if next_bindings == loop_bindings && next_classes == loop_classes {
                    break (
                        condition_end_classes,
                        body_end_classes,
                        condition_end_bindings,
                        body_end_bindings,
                    );
                }
                loop_bindings = next_bindings;
                loop_classes = next_classes;
            };
            sites.variable_classes =
                intersect_variable_classes(&condition_end_classes, &body_end_classes);
            sites.closure_bindings =
                merge_closure_bindings(&[condition_end_bindings, body_end_bindings]);
        }
        StmtKind::DoWhile { body, condition } => {
            let before_classes = sites.variable_classes.clone();
            let before_bindings = sites.closure_bindings.clone();
            let mut loop_classes = before_classes.clone();
            let mut loop_bindings = before_bindings;
            let (body_end_classes, condition_end_bindings) = loop {
                sites.variable_classes = loop_classes.clone();
                sites.closure_bindings = loop_bindings.clone();
                for stmt in body {
                    collect_stmt_calls(stmt, sites, scope);
                }
                collect_expr_calls(condition, sites, scope);
                let body_end_classes = sites.variable_classes.clone();
                let condition_end_bindings = sites.closure_bindings.clone();
                let next_bindings = merge_closure_bindings(&[
                    loop_bindings.clone(),
                    condition_end_bindings.clone(),
                ]);
                let next_classes = intersect_variable_classes(&loop_classes, &body_end_classes);
                if next_bindings == loop_bindings && next_classes == loop_classes {
                    break (body_end_classes, condition_end_bindings);
                }
                loop_bindings = next_bindings;
                loop_classes = next_classes;
            };
            sites.variable_classes =
                intersect_variable_classes(&before_classes, &body_end_classes);
            sites.closure_bindings = condition_end_bindings;
        }
        StmtKind::For {
            init,
            condition,
            update,
            body,
        } => {
            if let Some(init) = init {
                collect_stmt_calls(init, sites, scope);
            }
            // PHP evaluates a `for` header as init -> condition -> body -> update -> condition,
            // so the body runs before the update that carries the receiver into the next call.
            let incoming = sites.variable_classes.clone();
            let incoming_bindings = sites.closure_bindings.clone();
            let mut loop_classes = incoming.clone();
            let mut loop_bindings = incoming_bindings;
            let (body_end, loop_bindings) = loop {
                sites.variable_classes = loop_classes.clone();
                sites.closure_bindings = loop_bindings.clone();
                if let Some(condition) = condition {
                    collect_expr_calls(condition, sites, scope);
                }
                for stmt in body {
                    collect_stmt_calls(stmt, sites, scope);
                }
                if let Some(update) = update {
                    collect_stmt_calls(update, sites, scope);
                }
                let body_end = sites.variable_classes.clone();
                let body_bindings = sites.closure_bindings.clone();
                let next_bindings = merge_closure_bindings(&[loop_bindings.clone(), body_bindings]);
                let next_classes = intersect_variable_classes(&loop_classes, &body_end);
                if next_bindings == loop_bindings && next_classes == loop_classes {
                    break (body_end, loop_bindings);
                }
                loop_bindings = next_bindings;
                loop_classes = next_classes;
            };
            sites.variable_classes = intersect_variable_classes(&incoming, &body_end);
            sites.closure_bindings = loop_bindings;
        }
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => {
            collect_expr_calls(subject, sites, scope);
            let incoming = sites.variable_classes.clone();
            let incoming_bindings = sites.closure_bindings.clone();
            let mut fallthrough_classes = incoming.clone();
            let mut fallthrough_bindings = incoming_bindings.clone();
            let mut outcomes = Vec::new();
            let mut binding_outcomes = Vec::new();
            for (conditions, body) in cases {
                sites.variable_classes = fallthrough_classes.clone();
                sites.closure_bindings = fallthrough_bindings.clone();
                for condition in conditions {
                    collect_expr_calls(condition, sites, scope);
                }
                for stmt in body {
                    collect_stmt_calls(stmt, sites, scope);
                }
                let case_classes = sites.variable_classes.clone();
                let case_bindings = sites.closure_bindings.clone();
                fallthrough_classes =
                    intersect_variable_classes(&fallthrough_classes, &case_classes);
                fallthrough_bindings =
                    merge_closure_bindings(&[fallthrough_bindings, case_bindings.clone()]);
                outcomes.push(case_classes);
                binding_outcomes.push(case_bindings);
            }
            sites.variable_classes = fallthrough_classes;
            sites.closure_bindings = fallthrough_bindings;
            if let Some(body) = default {
                for stmt in body {
                    collect_stmt_calls(stmt, sites, scope);
                }
            }
            outcomes.push(sites.variable_classes.clone());
            binding_outcomes.push(sites.closure_bindings.clone());
            sites.variable_classes = merge_variable_class_outcomes(&outcomes);
            sites.closure_bindings = merge_closure_bindings(&binding_outcomes);
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            let incoming = sites.variable_classes.clone();
            let incoming_bindings = sites.closure_bindings.clone();
            let mut outcomes = Vec::new();
            let mut binding_outcomes = Vec::new();
            sites.variable_classes = incoming.clone();
            sites.closure_bindings = incoming_bindings.clone();
            sites.binding_watches.push(BindingWatch::default());
            for stmt in try_body {
                collect_stmt_calls(stmt, sites, scope);
            }
            let try_written = sites.binding_watches.pop().unwrap_or_default();
            outcomes.push(sites.variable_classes.clone());
            binding_outcomes.push(sites.closure_bindings.clone());
            for catch in catches {
                sites.variable_classes = incoming.clone();
                sites.closure_bindings = incoming_bindings.clone();
                if try_written.all {
                    sites.variable_classes.clear();
                    let prefix = format!("{scope}\0");
                    sites
                        .closure_bindings
                        .retain(|key, _| !key.starts_with(&prefix));
                } else {
                    for name in &try_written.names {
                        sites.variable_classes.remove(name);
                        sites
                            .closure_bindings
                            .remove(&closure_binding_key(scope, name));
                    }
                }
                if let Some(variable) = &catch.variable {
                    sites.touch_binding(variable);
                    sites
                        .closure_bindings
                        .remove(&closure_binding_key(scope, variable));
                }
                for stmt in &catch.body {
                    collect_stmt_calls(stmt, sites, scope);
                }
                outcomes.push(sites.variable_classes.clone());
                binding_outcomes.push(sites.closure_bindings.clone());
            }
            sites.variable_classes = merge_variable_class_outcomes(&outcomes);
            sites.closure_bindings = merge_closure_bindings(&binding_outcomes);
            if let Some(body) = finally_body {
                let merged_in = sites.variable_classes.clone();
                for stmt in body {
                    collect_stmt_calls(stmt, sites, scope);
                }
                let _ = merged_in;
            }
        }
        StmtKind::Synthetic(body)
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. } => {
            for stmt in body {
                collect_stmt_calls(stmt, sites, scope);
            }
        }
        _ => {}
    }
}

/// Records one free-function call shape.
fn record_function_call(sites: &mut CallSites, key: String, args: &[Expr]) {
    let (param_count, param_names) = function_param_shape(sites, &key);
    sites
        .functions
        .entry(key)
        .or_default()
        .record(args, param_count, &param_names);
}

/// Returns the parameter count and names of a declared free function, or a wide fallback.
fn function_param_shape(sites: &CallSites, key: &str) -> (usize, Vec<String>) {
    sites
        .function_param_shapes
        .get(key)
        .cloned()
        .or_else(|| {
            crate::builtins::registry::function_sig(key)
                .map(|sig| (sig.params.len(), sig.params.iter().map(|(name, _)| name.clone()).collect()))
        })
        .unwrap_or((usize::MAX, Vec::new()))
}

/// Records one method call shape against its receiver class, or the unknown-receiver fallback.
fn record_method_call(sites: &mut CallSites, class: Option<String>, method: String, args: &[Expr]) {
    let (param_count, param_names) = method_param_shape(sites, class.as_deref(), &method);
    if let Some(class) = class {
        sites
            .methods
            .entry((class, method))
            .or_default()
            .record(args, param_count, &param_names);
    } else {
        sites
            .unknown_methods
            .entry(method)
            .or_default()
            .record(args, param_count, &param_names);
    }
}

/// Returns the parameter shape of a declared method, or a wide fallback for user classes.
///
/// User methods resolve through the collected declaration table; the fallback is deliberately
/// wide, so a parameter is only treated as always supplied when the shape is known.
fn method_param_shape(sites: &CallSites, class: Option<&str>, method: &str) -> (usize, Vec<String>) {
    class
        .and_then(|class| {
            sites
                .method_param_shapes
                .get(&(class.to_string(), method.to_string()))
                .cloned()
                .or_else(|| {
                    sites
                        .method_param_shapes
                        .iter()
                        .find(|((owner, name), _)| {
                            owner.eq_ignore_ascii_case(class) && name.eq_ignore_ascii_case(method)
                        })
                        .map(|(_, shape)| shape.clone())
                })
        })
        .unwrap_or((usize::MAX, Vec::new()))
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
fn collect_expr_calls(expr: &Expr, sites: &mut CallSites, scope: &str) {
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
            record_function_call(sites, key.clone(), args);
            for arg in args {
                collect_expr_calls(arg, sites, scope);
            }
            let param_names = sites
                .function_param_shapes
                .get(&key)
                .map(|(_, names)| names.clone());
            let ref_flags = function_ref_flags(sites, &key);
            invalidate_by_ref_arguments(
                sites,
                scope,
                args,
                param_names.as_deref(),
                ref_flags.as_deref(),
            );
            let global_names = sites.function_global_writes.get(&key).cloned();
            let writes_all = sites.function_writes_globals_all.contains(&key);
            invalidate_global_writes(
                sites,
                scope,
                global_names.as_ref(),
                writes_all,
            );
        }
        ExprKind::MethodCall { object, method, args } => {
            let class = receiver_class_for_call(sites, object);
            if class.as_deref().is_some_and(|class| class.starts_with("reflection"))
                && matches!(
                    crate::names::php_symbol_key(method).as_str(),
                    "invoke" | "invokeargs" | "getclosure" | "newinstance" | "newinstanceargs"
                )
            {
                sites.dynamic = true;
            }
            let method_key = crate::names::php_symbol_key(method);
            record_method_call(sites, class.clone(), method_key.clone(), args);
            collect_expr_calls(object, sites, scope);
            for arg in args {
                collect_expr_calls(arg, sites, scope);
            }
            let param_names = sites
                .method_param_shapes
                .get(&(class.clone().unwrap_or_default(), method_key.clone()))
                .map(|(_, names)| names.clone())
                .or_else(|| {
                    sites
                        .method_param_shapes
                        .iter()
                        .find(|((owner, name), _)| {
                            name.eq_ignore_ascii_case(&method_key)
                                && class.as_deref().is_some_and(|class| owner.eq_ignore_ascii_case(class))
                        })
                        .map(|(_, (_, names))| names.clone())
                });
            let ref_flags = method_ref_flags(sites, class.as_deref(), &method_key);
            invalidate_by_ref_arguments(
                sites,
                scope,
                args,
                param_names.as_deref(),
                ref_flags.as_deref(),
            );
            invalidate_method_global_writes(sites, scope, class.as_deref(), &method_key);
        }
        ExprKind::NullsafeMethodCall { object, method, args } => {
            let class = receiver_class_for_call(sites, object);
            let method_key = crate::names::php_symbol_key(method);
            if class.as_deref().is_some_and(|class| class.starts_with("reflection"))
                && matches!(
                    method_key.as_str(),
                    "invoke" | "invokeargs" | "getclosure" | "newinstance" | "newinstanceargs"
                )
            {
                sites.dynamic = true;
            }
            record_method_call(sites, class.clone(), method_key.clone(), args);
            collect_expr_calls(object, sites, scope);
            let skipped_bindings = sites.closure_bindings.clone();
            let skipped_classes = sites.variable_classes.clone();
            for arg in args {
                collect_expr_calls(arg, sites, scope);
            }
            let param_names = sites
                .method_param_shapes
                .get(&(class.clone().unwrap_or_default(), method_key.clone()))
                .map(|(_, names)| names.clone())
                .or_else(|| {
                    sites
                        .method_param_shapes
                        .iter()
                        .find(|((owner, name), _)| {
                            name.eq_ignore_ascii_case(&method_key)
                                && class.as_deref().is_some_and(|class| owner.eq_ignore_ascii_case(class))
                        })
                        .map(|(_, (_, names))| names.clone())
                });
            let ref_flags = method_ref_flags(sites, class.as_deref(), &method_key);
            invalidate_by_ref_arguments(
                sites,
                scope,
                args,
                param_names.as_deref(),
                ref_flags.as_deref(),
            );
            invalidate_method_global_writes(sites, scope, class.as_deref(), &method_key);
            let evaluated_bindings = sites.closure_bindings.clone();
            let evaluated_classes = sites.variable_classes.clone();
            sites.closure_bindings =
                merge_closure_bindings(&[skipped_bindings, evaluated_bindings]);
            sites.variable_classes =
                intersect_variable_classes(&skipped_classes, &evaluated_classes);
        }
        ExprKind::StaticMethodCall { receiver, method, args } => {
            let class = static_receiver_call_class(sites, receiver);
            if class.as_deref().is_some_and(|class| class.starts_with("reflection")) {
                sites.dynamic = true;
            }
            let method_key = crate::names::php_symbol_key(method);
            record_method_call(sites, class.clone(), method_key.clone(), args);
            if let crate::parser::ast::StaticReceiver::Dynamic(receiver) = receiver {
                collect_expr_calls(receiver, sites, scope);
            }
            for arg in args {
                collect_expr_calls(arg, sites, scope);
            }
            let param_names = sites
                .method_param_shapes
                .get(&(class.clone().unwrap_or_default(), method_key.clone()))
                .map(|(_, names)| names.clone())
                .or_else(|| {
                    sites
                        .method_param_shapes
                        .iter()
                        .find(|((owner, name), _)| {
                            name.eq_ignore_ascii_case(&method_key)
                                && class.as_deref().is_some_and(|class| owner.eq_ignore_ascii_case(class))
                        })
                        .map(|(_, (_, names))| names.clone())
                });
            let ref_flags = method_ref_flags(sites, class.as_deref(), &method_key);
            invalidate_by_ref_arguments(
                sites,
                scope,
                args,
                param_names.as_deref(),
                ref_flags.as_deref(),
            );
            invalidate_method_global_writes(sites, scope, class.as_deref(), &method_key);
        }
        ExprKind::NewObject { class_name, args } => {
            let class = crate::names::php_symbol_key(class_name.as_str());
            if matches!(
                class.as_str(),
                "reflectionfunction" | "reflectionmethod" | "reflectionclass"
            ) {
                sites.dynamic = true;
            }
            record_method_call(sites, Some(class.clone()), "__construct".to_string(), args);
            for arg in args {
                collect_expr_calls(arg, sites, scope);
            }
            let param_names = sites
                .method_param_shapes
                .get(&(class.clone(), "__construct".to_string()))
                .map(|(_, names)| names.clone());
            let ref_flags = method_ref_flags(sites, Some(&class), "__construct");
            invalidate_by_ref_arguments(
                sites,
                scope,
                args,
                param_names.as_deref(),
                ref_flags.as_deref(),
            );
            invalidate_method_global_writes(sites, scope, Some(&class), "__construct");
        }
        ExprKind::NewGeneric { args, .. } => {
            record_method_call(sites, None, "__construct".to_string(), args);
            for arg in args {
                collect_expr_calls(arg, sites, scope);
            }
        }
        ExprKind::NewScopedObject { receiver, args } => {
            let class = static_receiver_call_class(sites, receiver);
            record_method_call(sites, class, "__construct".to_string(), args);
            if let crate::parser::ast::StaticReceiver::Dynamic(receiver) = receiver {
                collect_expr_calls(receiver, sites, scope);
            }
            for arg in args {
                collect_expr_calls(arg, sites, scope);
            }
        }
        ExprKind::NewDynamic { name_expr, args } => {
            sites.dynamic = true;
            collect_expr_calls(name_expr, sites, scope);
            for arg in args {
                collect_expr_calls(arg, sites, scope);
            }
        }
        ExprKind::NewDynamicObject {
            class_name, args, ..
        } => {
            sites.dynamic = true;
            collect_expr_calls(class_name, sites, scope);
            for arg in args {
                collect_expr_calls(arg, sites, scope);
            }
        }
        ExprKind::ExprCall { callee, args } => {
            if let ExprKind::Closure { params, .. } = &unwrap_transparent_expr(callee).kind {
                let shape = (
                    params.len(),
                    params.iter().map(|(name, _, _, _)| name.clone()).collect::<Vec<_>>(),
                );
                sites
                    .immediate_closure_supplies
                    .entry(callee.span)
                    .or_default()
                    .record(args, shape.0, &shape.1);
                // Clear the immediate closure's defaults right away: the call shape is known at
                // this expression and the callee expression is mutable here only during collect;
                // the clearing pass handles the mutation through the same span.
            } else {
                sites.dynamic = true;
            }
            collect_expr_calls(callee, sites, scope);
            for arg in args {
                collect_expr_calls(arg, sites, scope);
            }
            if let ExprKind::Closure { capture_refs, .. } =
                &unwrap_transparent_expr(callee).kind
            {
                invalidate_capture_refs(sites, scope, capture_refs);
            }
        }
        ExprKind::ClosureCall { var, args } => {
            let key = closure_binding_key(scope, var);
            let spans = sites.closure_bindings.get(&key).cloned();
            let mut ref_checks = Vec::new();
            let mut capture_checks = Vec::new();
            match spans {
                Some(spans) if !spans.is_empty() => {
                    for span in spans {
                        if let Some((param_count, param_names)) =
                            sites.closure_param_shapes.get(&span).cloned()
                        {
                            sites
                                .closure_calls
                                .entry(span)
                                .or_default()
                                .record(args, param_count, &param_names);
                            let ref_flags = closure_ref_flags(sites, span);
                            ref_checks.push((param_names, ref_flags));
                            if let Some(captures) = sites.closure_capture_refs.get(&span).cloned()
                            {
                                capture_checks.push(captures);
                            }
                        } else {
                            sites.dynamic = true;
                        }
                    }
                }
                _ => {
                    sites.dynamic = true;
                }
            }
            for arg in args {
                collect_expr_calls(arg, sites, scope);
            }
            for (param_names, ref_flags) in ref_checks {
                invalidate_by_ref_arguments(
                    sites,
                    scope,
                    args,
                    Some(&param_names),
                    ref_flags.as_deref(),
                );
            }
            for (closure_scope, capture_refs) in capture_checks {
                invalidate_capture_refs(sites, &closure_scope, &capture_refs);
            }
        }
        ExprKind::NullsafeDynamicMethodCall { args, .. } => {
            sites.dynamic = true;
            for arg in args {
                collect_expr_calls(arg, sites, scope);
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
            collect_expr_calls(object, sites, scope);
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
                collect_expr_calls(receiver, sites, scope);
            }
        }
        ExprKind::Runtime(runtime) => {
            sites.dynamic = true;
            for value in runtime.exprs() {
                collect_expr_calls(value, sites, scope);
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
        | ExprKind::IncludeValue { path: inner, .. } => collect_expr_calls(inner, sites, scope),
        ExprKind::BinaryOp { left, right, op } => {
            collect_expr_calls(left, sites, scope);
            if matches!(
                op,
                crate::parser::ast::BinOp::And | crate::parser::ast::BinOp::Or
            ) {
                let skipped_bindings = sites.closure_bindings.clone();
                let skipped_classes = sites.variable_classes.clone();
                collect_expr_calls(right, sites, scope);
                let evaluated_bindings = sites.closure_bindings.clone();
                let evaluated_classes = sites.variable_classes.clone();
                sites.closure_bindings =
                    merge_closure_bindings(&[skipped_bindings, evaluated_bindings]);
                sites.variable_classes =
                    intersect_variable_classes(&skipped_classes, &evaluated_classes);
            } else {
                collect_expr_calls(right, sites, scope);
            }
        }
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default } => {
            collect_expr_calls(value, sites, scope);
            let skipped_bindings = sites.closure_bindings.clone();
            let skipped_classes = sites.variable_classes.clone();
            collect_expr_calls(default, sites, scope);
            let evaluated_bindings = sites.closure_bindings.clone();
            let evaluated_classes = sites.variable_classes.clone();
            sites.closure_bindings =
                merge_closure_bindings(&[skipped_bindings, evaluated_bindings]);
            sites.variable_classes =
                intersect_variable_classes(&skipped_classes, &evaluated_classes);
        }
        ExprKind::Pipe { value, callable } => {
            collect_expr_calls(value, sites, scope);
            collect_expr_calls(callable, sites, scope);
        }
        ExprKind::InstanceOf { value, target } => {
            collect_expr_calls(value, sites, scope);
            if let InstanceOfTarget::Expr(target) = target {
                collect_expr_calls(target, sites, scope);
            }
        }
        ExprKind::Assignment {
            target,
            value,
            result_target,
            prelude,
            ..
        } => {
            collect_expr_calls(target, sites, scope);
            collect_expr_calls(value, sites, scope);
            if let Some(result_target) = result_target {
                collect_expr_calls(result_target, sites, scope);
            }
            if let ExprKind::Variable(name) = &target.kind {
                sites.touch_binding(name);
                if let ExprKind::NewObject { class_name, .. } = &value.kind {
                    sites.variable_classes.insert(
                        name.clone(),
                        crate::names::php_symbol_key(class_name.as_str()),
                    );
                } else {
                    sites.variable_classes.remove(name);
                }
                let key = closure_binding_key(scope, name);
                match closure_literal_span(value) {
                    Some(span) => {
                        sites.closure_bindings.insert(key, HashSet::from([span]));
                    }
                    None => {
                        sites.closure_bindings.remove(&key);
                    }
                }
            }
            for stmt in prelude {
                collect_stmt_calls(stmt, sites, scope);
            }
        }
        ExprKind::ArrayAccess { array, index } => {
            collect_expr_calls(array, sites, scope);
            collect_expr_calls(index, sites, scope);
        }
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => {
            collect_expr_calls(condition, sites, scope);
            let base_bindings = sites.closure_bindings.clone();
            let base_classes = sites.variable_classes.clone();
            sites.closure_bindings = base_bindings.clone();
            sites.variable_classes = base_classes.clone();
            collect_expr_calls(then_expr, sites, scope);
            let then_bindings = sites.closure_bindings.clone();
            let then_classes = sites.variable_classes.clone();
            sites.closure_bindings = base_bindings;
            sites.variable_classes = base_classes;
            collect_expr_calls(else_expr, sites, scope);
            let else_bindings = sites.closure_bindings.clone();
            let else_classes = sites.variable_classes.clone();
            sites.closure_bindings =
                merge_closure_bindings(&[then_bindings, else_bindings]);
            sites.variable_classes =
                intersect_variable_classes(&then_classes, &else_classes);
        }
        ExprKind::ArrayLiteral(items) => {
            for item in items {
                collect_expr_calls(item, sites, scope);
            }
        }
        ExprKind::ArrayLiteralAssoc(entries) => {
            for (key, value) in entries {
                collect_expr_calls(key, sites, scope);
                collect_expr_calls(value, sites, scope);
            }
        }
        ExprKind::ArrayLiteralMixed(entries) => {
            for entry in entries {
                for value in entry.exprs() {
                    collect_expr_calls(value, sites, scope);
                }
            }
        }
        ExprKind::Match {
            subject,
            arms,
            default,
        } => {
            collect_expr_calls(subject, sites, scope);
            let base_bindings = sites.closure_bindings.clone();
            let base_classes = sites.variable_classes.clone();
            let mut binding_outcomes = Vec::new();
            let mut class_outcomes = Vec::new();
            for (conditions, body) in arms {
                sites.closure_bindings = base_bindings.clone();
                sites.variable_classes = base_classes.clone();
                for condition in conditions {
                    collect_expr_calls(condition, sites, scope);
                }
                collect_expr_calls(body, sites, scope);
                binding_outcomes.push(sites.closure_bindings.clone());
                class_outcomes.push(sites.variable_classes.clone());
            }
            if let Some(default) = default {
                sites.closure_bindings = base_bindings.clone();
                sites.variable_classes = base_classes.clone();
                collect_expr_calls(default, sites, scope);
                binding_outcomes.push(sites.closure_bindings.clone());
                class_outcomes.push(sites.variable_classes.clone());
            }
            if binding_outcomes.is_empty() {
                sites.closure_bindings = base_bindings;
                sites.variable_classes = base_classes;
            } else {
                sites.closure_bindings = merge_closure_bindings(&binding_outcomes);
                sites.variable_classes = merge_variable_class_outcomes(&class_outcomes);
            }
        }
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            collect_expr_calls(object, sites, scope);
            collect_expr_calls(property, sites, scope);
        }
        ExprKind::BufferNew { len, .. } => collect_expr_calls(len, sites, scope),
        ExprKind::Yield { key, value } => {
            if let Some(key) = key {
                collect_expr_calls(key, sites, scope);
            }
            if let Some(value) = value {
                collect_expr_calls(value, sites, scope);
            }
        }
        ExprKind::Closure { params, body, capture_refs, .. } => {
            sites.closure_param_shapes.insert(
                expr.span,
                (params.len(), params.iter().map(|(name, _, _, _)| name.clone()).collect()),
            );
            sites.closure_ref_params.insert(
                expr.span,
                params.iter().map(|(_, _, _, is_ref)| *is_ref).collect(),
            );
            sites.closure_capture_refs.insert(
                expr.span,
                (scope.to_string(), capture_refs.clone()),
            );
            let previous_vars = std::mem::take(&mut sites.variable_classes);
            let previous_class = sites.current_class.take();
            let closure_scope = child_closure_scope(scope, expr.span);
            for (_, _, default, _) in params {
                if let Some(default) = default {
                    collect_expr_calls(default, sites, &closure_scope);
                }
            }
            for stmt in body {
                collect_stmt_calls(stmt, sites, &closure_scope);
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
        clear_stmt_defaults(statement, sites, ROOT_CLOSURE_SCOPE);
    }
}

/// Clears supplied closure defaults inside every expression of one statement.
fn clear_expr_defaults_in_stmt(statement: &mut Stmt, sites: &CallSites, scope: &str) {
    match &mut statement.kind {
        StmtKind::Echo(expr)
        | StmtKind::Throw(expr)
        | StmtKind::ExprStmt(expr)
        | StmtKind::Return(Some(expr))
        | StmtKind::ConstDecl { value: expr, .. }
        | StmtKind::StaticVar { init: expr, .. }
        | StmtKind::Include { path: expr, .. }
        | StmtKind::ArrayPush { value: expr, .. }
        | StmtKind::StaticPropertyAssign { value: expr, .. }
        | StmtKind::StaticPropertyArrayPush { value: expr, .. }
        | StmtKind::ListUnpack { value: expr, .. } => clear_expr_defaults(expr, sites, scope),
        StmtKind::Assign { value: expr, .. } | StmtKind::TypedAssign { value: expr, .. } => {
            clear_expr_defaults(expr, sites, scope);
            let literal = unwrap_transparent_expr_mut(expr);
            let closure_span = literal.span;
            if let ExprKind::Closure { params, .. } = &mut literal.kind {
                if let Some(supply) = sites.closure_calls.get(&closure_span).cloned() {
                    clear_closure_params_by_supply(params, &supply);
                }
            }
        }
        StmtKind::RefAssign { source, .. } => clear_expr_defaults(source, sites, scope),
        StmtKind::If { condition, .. } => clear_expr_defaults(condition, sites, scope),
        StmtKind::While { condition, .. } | StmtKind::DoWhile { condition, .. } => {
            clear_expr_defaults(condition, sites, scope)
        }
        StmtKind::For { condition: Some(condition), .. } => clear_expr_defaults(condition, sites, scope),
        StmtKind::Switch { subject, .. } => clear_expr_defaults(subject, sites, scope),
        StmtKind::Foreach { array, .. } => clear_expr_defaults(array, sites, scope),
        StmtKind::ArrayAssign { index, value, .. }
        | StmtKind::StaticPropertyArrayAssign { index, value, .. } => {
            clear_expr_defaults(index, sites, scope);
            clear_expr_defaults(value, sites, scope);
        }
        StmtKind::NestedArrayAssign { target, value } => {
            clear_expr_defaults(target, sites, scope);
            clear_expr_defaults(value, sites, scope);
        }
        StmtKind::PropertyAssign { object, value, .. }
        | StmtKind::PropertyArrayPush { object, value, .. } => {
            clear_expr_defaults(object, sites, scope);
            clear_expr_defaults(value, sites, scope);
        }
        StmtKind::PropertyArrayAssign { object, index, value, .. } => {
            clear_expr_defaults(object, sites, scope);
            clear_expr_defaults(index, sites, scope);
            clear_expr_defaults(value, sites, scope);
        }
        _ => {}
    }
}

/// Clears supplied closure defaults inside one expression tree.
fn clear_expr_defaults(expr: &mut Expr, sites: &CallSites, scope: &str) {
    let expr_span = expr.span;
    match &mut expr.kind {
        ExprKind::Closure { params: _, body, .. } => {
            let closure_scope = child_closure_scope(scope, expr_span);
            for stmt in body.iter_mut() {
                clear_stmt_defaults(stmt, sites, &closure_scope);
            }
        }
        ExprKind::ClosureCall { var: _, args } => {
            for arg in args.iter_mut() {
                clear_expr_defaults(arg, sites, scope);
            }
        }
        ExprKind::Assignment { target, value, result_target, prelude, .. } => {
            for stmt in prelude {
                clear_stmt_defaults(stmt, sites, scope);
            }
            clear_expr_defaults(target, sites, scope);
            clear_expr_defaults(value, sites, scope);
            if let Some(result_target) = result_target {
                clear_expr_defaults(result_target, sites, scope);
            }
            let literal = unwrap_transparent_expr_mut(value);
            let closure_span = literal.span;
            if let ExprKind::Closure { params, .. } = &mut literal.kind {
                if let Some(supply) = sites.closure_calls.get(&closure_span).cloned() {
                    clear_closure_params_by_supply(params, &supply);
                }
            }
        }
        ExprKind::FunctionCall { args, .. }
        | ExprKind::MethodCall { args, .. }
        | ExprKind::NullsafeMethodCall { args, .. }
        | ExprKind::StaticMethodCall { args, .. }
        | ExprKind::NewObject { args, .. }
        | ExprKind::NewGeneric { args, .. }
        | ExprKind::NewScopedObject { args, .. }
        | ExprKind::ArrayLiteral(args) => {
            for arg in args {
                clear_expr_defaults(arg, sites, scope);
            }
        }
        ExprKind::ExprCall { callee, args } => {
            let callee_span = callee.span;
            if let ExprKind::Closure { params, .. } =
                &mut unwrap_transparent_expr_mut(callee).kind
            {
                if let Some(supply) = sites.immediate_closure_supplies.get(&callee_span).cloned() {
                    clear_closure_params_by_supply(params, &supply);
                }
            }
            clear_expr_defaults(callee, sites, scope);
            for arg in args {
                clear_expr_defaults(arg, sites, scope);
            }
        }
        ExprKind::BinaryOp { left, right, .. } => {
            clear_expr_defaults(left, sites, scope);
            clear_expr_defaults(right, sites, scope);
        }
        ExprKind::Ternary { condition, then_expr, else_expr } => {
            clear_expr_defaults(condition, sites, scope);
            clear_expr_defaults(then_expr, sites, scope);
            clear_expr_defaults(else_expr, sites, scope);
        }
        ExprKind::NullCoalesce { value, default } | ExprKind::ShortTernary { value, default } => {
            clear_expr_defaults(value, sites, scope);
            clear_expr_defaults(default, sites, scope);
        }
        ExprKind::Match { subject, arms, default } => {
            clear_expr_defaults(subject, sites, scope);
            for (patterns, value) in arms {
                for pattern in patterns {
                    clear_expr_defaults(pattern, sites, scope);
                }
                clear_expr_defaults(value, sites, scope);
            }
            if let Some(default) = default {
                clear_expr_defaults(default, sites, scope);
            }
        }
        ExprKind::ArrayAccess { array, index } => {
            clear_expr_defaults(array, sites, scope);
            clear_expr_defaults(index, sites, scope);
        }
        ExprKind::Reference(inner)
        | ExprKind::Negate(inner)
        | ExprKind::Not(inner)
        | ExprKind::ErrorSuppress(inner)
        | ExprKind::Spread(inner)
        | ExprKind::NamedArg { value: inner, .. }
        | ExprKind::Cast { expr: inner, .. } => clear_expr_defaults(inner.as_mut(), sites, scope),
        _ => {}
    }
}

/// Clears closure parameter defaults using a variable-held closure's recorded call shapes.
fn clear_closure_params_by_supply(
    params: &mut [(String, Option<crate::parser::ast::TypeExpr>, Option<Expr>, bool)],
    supply: &CallSupply,
) {
    for (index, (name, _, default, _)) in params.iter_mut().enumerate() {
        if default.is_some() && supply.supplies(index, name) {
            *default = None;
        }
    }
}

/// Recursively clears always-supplied defaults in one statement tree, including expression
/// trees so closure literals assigned to variables or invoked immediately are covered.
fn clear_stmt_defaults(statement: &mut Stmt, sites: &CallSites, scope: &str) {
    let statement_span = statement.span;
    clear_expr_defaults_in_stmt(statement, sites, scope);
    match &mut statement.kind {
        StmtKind::FunctionDecl { name, params, body, .. } => {
            let key = crate::names::php_symbol_key(name);
            let function_scope = child_closure_scope(scope, statement_span);
            if let Some(supply) = sites.functions.get(&key) {
                clear_callable_defaults(params, supply);
            }
            for stmt in body {
                clear_stmt_defaults(stmt, sites, &function_scope);
            }
        }
        StmtKind::ClassDecl { name, methods, .. }
        | StmtKind::TraitDecl { name, methods, .. }
        | StmtKind::InterfaceDecl { name, methods, .. }
        | StmtKind::EnumDecl { name, methods, .. } => {
            let class_key = crate::names::php_symbol_key(name.as_str());
            for method in methods {
                let key = crate::names::php_symbol_key(&method.name);
                let method_scope = method_closure_scope(scope, &class_key, method);
                clear_method_defaults(&mut method.params, &class_key, &key, sites);
                for stmt in &mut method.body {
                    clear_stmt_defaults(stmt, sites, &method_scope);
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
                clear_stmt_defaults(stmt, sites, scope);
            }
            for (_, body) in elseif_clauses {
                for stmt in body {
                    clear_stmt_defaults(stmt, sites, scope);
                }
            }
            if let Some(body) = else_body {
                for stmt in body {
                    clear_stmt_defaults(stmt, sites, scope);
                }
            }
        }
        StmtKind::IfDef {
            then_body, else_body, ..
        } => {
            for stmt in then_body {
                clear_stmt_defaults(stmt, sites, scope);
            }
            if let Some(body) = else_body {
                for stmt in body {
                    clear_stmt_defaults(stmt, sites, scope);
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
                clear_stmt_defaults(stmt, sites, scope);
            }
        }
        StmtKind::For { init, update, body, .. } => {
            if let Some(init) = init {
                clear_stmt_defaults(init, sites, scope);
            }
            if let Some(update) = update {
                clear_stmt_defaults(update, sites, scope);
            }
            for stmt in body {
                clear_stmt_defaults(stmt, sites, scope);
            }
        }
        StmtKind::Switch { cases, default, .. } => {
            for (_, body) in cases {
                for stmt in body {
                    clear_stmt_defaults(stmt, sites, scope);
                }
            }
            if let Some(body) = default {
                for stmt in body {
                    clear_stmt_defaults(stmt, sites, scope);
                }
            }
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            for stmt in try_body {
                clear_stmt_defaults(stmt, sites, scope);
            }
            for catch in catches {
                for stmt in &mut catch.body {
                    clear_stmt_defaults(stmt, sites, scope);
                }
            }
            if let Some(body) = finally_body {
                for stmt in body {
                    clear_stmt_defaults(stmt, sites, scope);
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
