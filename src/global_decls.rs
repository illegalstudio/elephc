//! Purpose:
//! Collects the PHP variable names that any function-like body in a program declares with
//! `global`, so the checker and EIR lowering answer "does program storage back this name?" from
//! ONE walk instead of two that can drift.
//!
//! Called from:
//! - `crate::types::checker::driver::check_types_impl` (once per check, before the first walk)
//! - `crate::ir_lower::function::lower_main` and the per-body lowering entry points
//!
//! Key details:
//! - `global $x;` inside a function/method/closure binds `$x` to the program-global cell the TOP
//!   LEVEL also writes through its own local slot. The checker must therefore not end a top-level
//!   binding of such a name (`unset` would leave the name unbound while another body still reaches
//!   the storage by name), and lowering must not abandon its slot. Both sides read this set.
//! - ONE walk, SHARED, so the checker can never approve a decision lowering refuses (or vice
//!   versa). It descends into every statement body AND every expression, so a `global` written
//!   inside a closure literal, an assignment prelude or an enum method counts exactly like one
//!   written in a named function.
//! - That expression descent used to be a deliberate blind spot, and both directions of widening
//!   it were measured and rejected at the time:
//!   - Widening the set LOWERING reads changes STORAGE CLASS: a top-level name moves into the
//!     `_eir_global_*` symbol and is typed `Mixed` there, and the array builtins then had
//!     `Mixed`-array backend gaps, so `$d = function () { global $a; }; $a = [3, 1, 2];
//!     echo implode(",", $a);` crashed and `array_sum`/`sort`/`usort`/`in_array`/`array_map`/
//!     `array_keys`/`array_reverse` on such a name were a hard `unsupported EIR backend feature`.
//!     Those gaps are closed: every one of those builtins now runs on a global-backed local.
//!   - Widening the set the CHECKER's `unset`-kill veto reads withholds the kill from every name
//!     a nested body merely MENTIONS, so `$a = $argc; unset($a); $f = function () { global $a; };
//!     $a = "s";` is a permissive retype warning and a hard `cannot reassign` under
//!     `--strict-locals`. That is the price of correctness: with the blind spot, the closure's
//!     write went to storage main no longer read, and a `set_error_handler` or `ob_start`
//!     callback that rebinds a global callable was silently ignored after its `try`.
//! - The walk is EXHAUSTIVE on `StmtKind` AND `ExprKind` on purpose. Every arm that carries no
//!   body is listed as a deliberate no-op rather than swept into a catch-all, so a new variant
//!   that CAN hold a body has to be classified here instead of silently becoming an unnoticed
//!   blind spot — which is how the enum-method arm went unexamined for a whole campaign.
//! - `StmtKind::PackedClassDecl` is not one of those blind spots at all: a packed class declares
//!   typed FIELDS only, with no method bodies and no expressions, so there is nothing in it to walk.

use std::collections::{HashMap, HashSet};

use crate::parser::ast::{BinOp, Expr, ExprKind, InstanceOfTarget, Stmt, StmtKind};
use crate::span::Span;

/// Call targets recorded in one callable body for transitive global-effect propagation.
#[derive(Default, Clone, Debug)]
struct CallEdges {
    functions: HashSet<String>,
    methods: HashSet<String>,
}

/// Global-storage side effects of one callable or closure body.
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub(crate) struct GlobalEffects {
    pub(crate) names: HashSet<String>,
    pub(crate) all: bool,
    /// Variables assigned a freshly constructed class by the closure, for exact propagation.
    pub(crate) assignments: HashMap<String, String>,
}

/// One shared walk's results: declared global names, names created through `$GLOBALS`, and the
/// first dynamic `$GLOBALS` key that lowering cannot route.
#[derive(Default)]
struct GlobalScan {
    names: HashSet<String>,
    writes: HashSet<String>,
    dynamic_key: Option<Span>,
    callables: HashMap<String, CallableParams>,
    methods: HashMap<String, CallableParams>,
    function_globals: HashMap<String, HashSet<String>>,
    function_globals_all: HashSet<String>,
    /// Definite `new Class()` receiver facts left in global storage by one function body.
    function_global_assignments: HashMap<String, HashMap<String, String>>,
    /// Definite `new Class()` receiver facts left on every uncaught throw exit.
    function_global_throw_assignments: HashMap<String, HashMap<String, String>>,
    /// User functions whose every reachable path throws.
    function_always_throws: HashSet<String>,
    /// Global names an early-return path may leave with the caller's previous value.
    function_global_retained: HashMap<String, HashSet<String>>,
    /// Definite `new Class()` receiver facts written to by-reference function parameters.
    function_ref_assignments: HashMap<String, HashMap<String, String>>,
    /// By-reference function parameters that may retain the caller's old receiver on an
    /// uncaught throw path before the callee's definite write lands.
    function_ref_throw_retained: HashMap<String, HashSet<String>>,
    method_globals: HashMap<String, HashSet<String>>,
    method_globals_all: HashSet<String>,
    call_edges: HashMap<String, CallEdges>,
    /// Bodies whose global-flow facts are recomputed to a fixed point over always-throw callees.
    flow_bodies: Vec<FlowBodySnapshot>,
    /// User methods whose every reachable path throws, keyed `class::method`.
    method_always_throws: HashSet<String>,
    /// Closure bodies bound to local variables in the current callable scope.
    closure_bindings: HashMap<String, Vec<Vec<Stmt>>>,
    /// Non-zero while scanning an alternative branch, where overwrites union instead of replace.
    branch_depth: usize,
    class_parents: HashMap<String, String>,
    declared_classes: HashSet<String>,
    class_constructors: HashSet<String>,
    trait_users: HashMap<String, Vec<String>>,
    class_traits: HashMap<String, Vec<String>>,
    class_methods: HashMap<String, HashSet<String>>,
    /// Methods each class-like declares directly in source, before trait composition copies.
    own_class_methods: HashMap<String, HashSet<String>>,
    class_method_params: HashMap<String, CallableParams>,
    class_method_globals: HashMap<String, HashSet<String>>,
    class_method_globals_all: HashSet<String>,
    /// Definite `new Class()` receiver facts left in global storage by one method body.
    class_method_global_assignments: HashMap<String, HashMap<String, String>>,
    /// Definite `new Class()` receiver facts left on every uncaught throw exit.
    class_method_global_throw_assignments: HashMap<String, HashMap<String, String>>,
    /// Global names an early-return path may leave with the caller's previous value.
    class_method_global_retained: HashMap<String, HashSet<String>>,
    /// Definite `new Class()` receiver facts written to by-reference method parameters.
    class_method_ref_assignments: HashMap<String, HashMap<String, String>>,
    /// By-reference method parameters that may retain the caller's old receiver on an
    /// uncaught throw path before the callee's definite write lands.
    class_method_ref_throw_retained: HashMap<String, HashSet<String>>,
    current_callable: Option<String>,
    current_method: Option<String>,
    current_method_owner: Option<String>,
    declared_globals: HashSet<String>,
    global_aliases: HashMap<String, String>,
    current_namespace: String,
}

/// Stable key for one declaring class and method.
fn class_method_key(class: &str, method: &str) -> String {
    format!(
        "{}::{}",
        crate::names::php_symbol_key(class),
        crate::names::php_symbol_key(method)
    )
}

impl GlobalScan {
    /// Records a write to a declared `global` variable in the current callable.
    fn record_global_write(&mut self, name: &str) {
        if !self.declared_globals.contains(name) {
            return;
        }
        self.record_direct_global_write(name);
    }

    /// Records a write that reaches global storage regardless of a `global` declaration
    /// (`$GLOBALS['name'] = ...`).
    fn record_direct_global_write(&mut self, name: &str) {
        if let Some(callable) = &self.current_callable {
            self.function_globals
                .entry(callable.clone())
                .or_default()
                .insert(name.to_string());
        } else if let Some(method) = &self.current_method {
            self.method_globals
                .entry(method.clone())
                .or_default()
                .insert(name.to_string());
            if let Some(owner) = &self.current_method_owner {
                self.class_method_globals
                    .entry(class_method_key(owner, method))
                    .or_default()
                    .insert(name.to_string());
            }
        }
    }

    /// Records a write through a local reference alias to a global and breaks the alias.
    fn record_alias_write(&mut self, name: &str) {
        if let Some(global) = self.global_aliases.remove(name) {
            self.record_direct_global_write(&global);
        }
    }

    /// Records a global write caused by a write through an already-defined alias without
    /// breaking the reference binding (used by nested writes/unset through the alias).
    fn record_alias_write_keep(&mut self, name: &str) {
        if let Some(global) = self.global_aliases.get(name).cloned() {
            self.record_direct_global_write(&global);
        }
    }

    /// Resolves the program-global name a reference source lvalue addresses, if statically known.
    fn global_reference_target(&self, expr: &Expr) -> Option<String> {
        if let Some(name) = globals_root_name(expr) {
            return Some(name.to_string());
        }
        if let ExprKind::Variable(name) = &expr.kind {
            if self.declared_globals.contains(name) {
                return Some(name.clone());
            }
            if let Some(global) = self.global_aliases.get(name) {
                return Some(global.clone());
            }
        }
        None
    }

    /// Records a dynamic global write that can rebind any variable in the current callable.
    fn record_global_write_all(&mut self) {
        if let Some(callable) = &self.current_callable {
            self.function_globals_all.insert(callable.clone());
        } else if let Some(method) = &self.current_method {
            self.method_globals_all.insert(method.clone());
            if let Some(owner) = &self.current_method_owner {
                self.class_method_globals_all
                    .insert(class_method_key(owner, method));
            }
        }
    }

    /// Returns the effect-table key for the callable currently being scanned.
    fn effect_key(&self) -> Option<String> {
        if let Some(callable) = &self.current_callable {
            Some(format!("f:{callable}"))
        } else {
            self.current_method.as_ref().map(|method| match &self.current_method_owner {
                Some(owner) => format!("m:{}", class_method_key(owner, method)),
                None => format!("m:{method}"),
            })
        }
    }

    /// Records one called function name for transitive global-effect propagation.
    fn record_call_function(&mut self, name: &str) {
        if let Some(key) = self.effect_key() {
            let name = crate::names::php_symbol_key(name.trim_start_matches('\\'));
            self.call_edges
                .entry(key)
                .or_default()
                .functions
                .insert(name);
        }
    }

    /// Records one called method name for transitive global-effect propagation.
    fn record_call_method(&mut self, name: &str) {
        if let Some(key) = self.effect_key() {
            let name = crate::names::php_symbol_key(name.trim_start_matches('\\'));
            self.call_edges
                .entry(key)
                .or_default()
                .methods
                .insert(name);
        }
    }

    /// Binds or clears a local variable's literal closure body for later invocation effects.
    fn record_closure_binding(&mut self, name: &str, value: &Expr) {
        match &value.kind {
            ExprKind::Closure { body, .. } => {
                if self.branch_depth == 0 {
                    self.closure_bindings
                        .insert(name.to_string(), vec![body.clone()]);
                } else {
                    self.closure_bindings
                        .entry(name.to_string())
                        .or_default()
                        .push(body.clone());
                }
            }
            _ => {
                if self.branch_depth == 0 {
                    self.closure_bindings.remove(name);
                }
            }
        }
    }

    /// Propagates an invoked local closure's global writes and call edges into the enclosing callable.
    fn invoke_bound_closure(&mut self, name: &str) {
        let Some(bodies) = self.closure_bindings.get(name).cloned() else {
            return;
        };
        for body in bodies {
            let previous_globals = std::mem::take(&mut self.declared_globals);
            let previous_aliases = std::mem::take(&mut self.global_aliases);
            let previous_bindings = std::mem::take(&mut self.closure_bindings);
            collect_in_body(&body, self);
            self.declared_globals = previous_globals;
            self.global_aliases = previous_aliases;
            self.closure_bindings = previous_bindings;
        }
    }
}

/// User callable signature metadata: fixed parameter names/by-ref flags plus whether the
/// variadic tail is by reference.
pub(crate) type CallableParams = (Vec<(String, bool)>, bool);

/// Precollected user callable metadata used for receiver/global-write invalidation.
#[derive(Default)]
pub(crate) struct UserCallableMetadata {
    pub(crate) callables: HashMap<String, CallableParams>,
    pub(crate) methods: HashMap<String, CallableParams>,
    pub(crate) function_globals: HashMap<String, HashSet<String>>,
    pub(crate) function_globals_all: HashSet<String>,
    pub(crate) function_global_assignments: HashMap<String, HashMap<String, String>>,
    pub(crate) function_global_throw_assignments: HashMap<String, HashMap<String, String>>,
    pub(crate) function_always_throws: HashSet<String>,
    pub(crate) method_always_throws: HashSet<String>,
    pub(crate) function_global_retained: HashMap<String, HashSet<String>>,
    pub(crate) function_ref_assignments: HashMap<String, HashMap<String, String>>,
    pub(crate) function_ref_throw_retained: HashMap<String, HashSet<String>>,
    pub(crate) method_globals: HashMap<String, HashSet<String>>,
    pub(crate) method_globals_all: HashSet<String>,
    pub(crate) class_methods: HashMap<String, HashSet<String>>,
    /// Methods each class-like declares directly in source, before trait composition copies.
    pub(crate) own_class_methods: HashMap<String, HashSet<String>>,
    pub(crate) class_method_params: HashMap<String, CallableParams>,
    pub(crate) class_method_globals: HashMap<String, HashSet<String>>,
    pub(crate) class_method_globals_all: HashSet<String>,
    pub(crate) class_method_global_assignments: HashMap<String, HashMap<String, String>>,
    pub(crate) class_method_global_throw_assignments: HashMap<String, HashMap<String, String>>,
    pub(crate) class_method_global_retained: HashMap<String, HashSet<String>>,
    pub(crate) class_method_ref_assignments: HashMap<String, HashMap<String, String>>,
    pub(crate) class_method_ref_throw_retained: HashMap<String, HashSet<String>>,
    pub(crate) class_parents: HashMap<String, String>,
    pub(crate) declared_classes: HashSet<String>,
    pub(crate) class_constructors: HashSet<String>,
    pub(crate) trait_users: HashMap<String, Vec<String>>,
}

/// Resolves a class-like AST name against the namespace active at that declaration.
fn class_name_key(namespace: &str, name: &crate::names::Name) -> String {
    let canonical = name.as_canonical();
    if name.is_fully_qualified() || namespace.is_empty() {
        crate::names::php_symbol_key(canonical.trim_start_matches('\\'))
    } else {
        crate::names::php_symbol_key(&format!("{}\\{canonical}", namespace))
    }
}

/// Resolves one class declaration's short name against the active namespace; names already
/// flattened to a qualified spelling after name resolution stay idempotent.
fn declared_class_key(namespace: &str, name: &str) -> String {
    let trimmed = name.trim_start_matches('\\');
    if namespace.is_empty() || name.starts_with('\\') || trimmed.contains('\\') {
        crate::names::php_symbol_key(trimmed)
    } else {
        crate::names::php_symbol_key(&format!("{}\\{trimmed}", namespace))
    }
}

/// Collects user-declared function and method signatures, global writes and class parents
/// before walking call sites, so forward declarations are honored.
pub(crate) fn collect_user_callable_metadata(statements: &[Stmt]) -> UserCallableMetadata {
    let mut scan = GlobalScan::default();
    collect_in_body(statements, &mut scan);
    compute_flow_metadata(&mut scan);
    propagate_global_effects(&mut scan);
    finalize_trait_metadata(&mut scan);
    UserCallableMetadata {
        callables: scan.callables,
        methods: scan.methods,
        function_globals: scan.function_globals,
        function_globals_all: scan.function_globals_all,
        function_global_assignments: scan.function_global_assignments,
        function_global_throw_assignments: scan.function_global_throw_assignments,
        function_always_throws: scan.function_always_throws,
        method_always_throws: scan.method_always_throws,
        function_global_retained: scan.function_global_retained,
        function_ref_assignments: scan.function_ref_assignments,
        function_ref_throw_retained: scan.function_ref_throw_retained,
        method_globals: scan.method_globals,
        method_globals_all: scan.method_globals_all,
        class_methods: scan.class_methods,
        own_class_methods: scan.own_class_methods,
        class_method_params: scan.class_method_params,
        class_method_globals: scan.class_method_globals,
        class_method_globals_all: scan.class_method_globals_all,
        class_method_global_assignments: scan.class_method_global_assignments,
        class_method_global_throw_assignments: scan.class_method_global_throw_assignments,
        class_method_global_retained: scan.class_method_global_retained,
        class_method_ref_assignments: scan.class_method_ref_assignments,
        class_method_ref_throw_retained: scan.class_method_ref_throw_retained,
        class_parents: scan.class_parents,
        declared_classes: scan.declared_classes,
        class_constructors: scan.class_constructors,
        trait_users: scan.trait_users,
    }
}

/// Copies trait method metadata into concrete users and makes `trait_users` transitive,
/// so nested trait composition reaches the concrete class receiver.
fn finalize_trait_metadata(scan: &mut GlobalScan) {
    let direct_users = scan.trait_users.clone();
    let mut trait_closure: HashMap<String, Vec<String>> = HashMap::new();
    for trait_key in direct_users.keys() {
        let mut users = Vec::new();
        let mut stack = vec![trait_key.clone()];
        let mut seen = HashSet::new();
        while let Some(current) = stack.pop() {
            if !seen.insert(current.clone()) {
                continue;
            }
            if let Some(next) = direct_users.get(&current) {
                for user in next {
                    if !users.contains(user) {
                        users.push(user.clone());
                    }
                    if direct_users.contains_key(user) {
                        stack.push(user.clone());
                    }
                }
            }
        }
        trait_closure.insert(trait_key.clone(), users);
    }
    scan.trait_users = trait_closure;
    let trait_closures = trait_closures_for(scan);
    let owners: Vec<String> = scan
        .class_methods
        .keys()
        .chain(scan.class_traits.keys())
        .cloned()
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    for owner in owners {
        let Some(traits) = trait_closures.get(&owner).cloned() else {
            continue;
        };
        let own_methods = scan.class_methods.get(&owner).cloned().unwrap_or_default();
        for trait_key in traits {
            let trait_methods = scan.class_methods.get(&trait_key).cloned().unwrap_or_default();
            for method in trait_methods {
                if own_methods.contains(&method) {
                    continue;
                }
                let key = class_method_key(&owner, &method);
                let trait_entry = class_method_key(&trait_key, &method);
                scan.class_methods
                    .entry(owner.clone())
                    .or_default()
                    .insert(method.clone());
                if let Some(params) = scan.class_method_params.get(&trait_entry).cloned() {
                    scan.class_method_params.entry(key.clone()).or_insert(params);
                }
                if let Some(globals) = scan.class_method_globals.get(&trait_entry).cloned() {
                    scan.class_method_globals.entry(key.clone()).or_insert(globals);
                }
                if let Some(ref_assignments) = scan.class_method_ref_assignments.get(&trait_entry).cloned() {
                    scan.class_method_ref_assignments
                        .entry(key.clone())
                        .or_insert(ref_assignments);
                }
                if let Some(ref_throw_retained) = scan.class_method_ref_throw_retained.get(&trait_entry).cloned() {
                    scan.class_method_ref_throw_retained
                        .entry(key.clone())
                        .or_insert(ref_throw_retained);
                }
                if let Some(assignments) = scan.class_method_global_assignments.get(&trait_entry).cloned() {
                    scan.class_method_global_assignments
                        .entry(key.clone())
                        .or_insert(assignments);
                }
                if let Some(assignments) = scan.class_method_global_throw_assignments.get(&trait_entry).cloned() {
                    scan.class_method_global_throw_assignments
                        .entry(key.clone())
                        .or_insert(assignments);
                }
                if let Some(retained) = scan.class_method_global_retained.get(&trait_entry).cloned() {
                    scan.class_method_global_retained
                        .entry(key.clone())
                        .or_insert(retained);
                }
                if method == "__construct" && !own_methods.contains("__construct") {
                    scan.class_constructors.insert(owner.clone());
                }
                if scan.class_method_globals_all.contains(&trait_entry) {
                    scan.class_method_globals_all.insert(key.clone());
                }
                if scan.method_always_throws.contains(&trait_entry) {
                    scan.method_always_throws.insert(key);
                }
            }
        }
    }
}

/// Returns each class-like owner's transitive trait composition in declaration order.
fn trait_closures_for(scan: &GlobalScan) -> HashMap<String, Vec<String>> {
    scan.class_traits
        .iter()
        .map(|(owner, direct)| {
            let mut all = Vec::new();
            let mut stack = direct.clone();
            let mut seen = HashSet::new();
            while let Some(next) = stack.pop() {
                if !seen.insert(next.clone()) {
                    continue;
                }
                if !all.contains(&next) {
                    all.push(next.clone());
                }
                if let Some(more) = scan.class_traits.get(&next) {
                    stack.extend(more.iter().cloned());
                }
            }
            (owner.clone(), all)
        })
        .collect()
}

/// Propagates global-write effects through user function/method call edges to a fixed point.
fn propagate_global_effects(scan: &mut GlobalScan) {
    let mut function_effects: HashMap<String, GlobalEffects> = HashMap::new();
    for (name, names) in &scan.function_globals {
        let entry = function_effects.entry(name.clone()).or_default();
        entry.names.extend(names.iter().cloned());
    }
    for name in &scan.function_globals_all {
        function_effects.entry(name.clone()).or_default().all = true;
    }
    let mut method_effects: HashMap<String, GlobalEffects> = HashMap::new();
    for (key, names) in &scan.class_method_globals {
        let entry = method_effects.entry(key.clone()).or_default();
        entry.names.extend(names.iter().cloned());
    }
    for key in &scan.class_method_globals_all {
        method_effects.entry(key.clone()).or_default().all = true;
    }
    let edges: Vec<(String, CallEdges)> = scan
        .call_edges
        .iter()
        .map(|(key, edges)| (key.clone(), edges.clone()))
        .collect();
    for (key, _) in &edges {
        if let Some(name) = key.strip_prefix("f:") {
            function_effects.entry(name.to_string()).or_default();
        } else if let Some(name) = key.strip_prefix("m:") {
            method_effects.entry(name.to_string()).or_default();
        }
    }
    let short_name = |key: &str| key.rsplit("::").next().unwrap_or(key).to_string();
    loop {
        let mut changed = false;
        for (caller, calls) in &edges {
            let mut additions = GlobalEffects::default();
            for target in &calls.functions {
                if let Some(effects) = function_effects.get(target) {
                    additions.names.extend(effects.names.iter().cloned());
                    additions.all |= effects.all;
                }
            }
            for target in &calls.methods {
                let matching: Vec<String> = method_effects
                    .keys()
                    .filter(|key| short_name(key) == *target)
                    .cloned()
                    .collect();
                for key in matching {
                    if let Some(effects) = method_effects.get(&key) {
                        additions.names.extend(effects.names.iter().cloned());
                        additions.all |= effects.all;
                    }
                }
            }
            if additions.names.is_empty() && !additions.all {
                continue;
            }
            let target = if let Some(name) = caller.strip_prefix("f:") {
                function_effects.entry(name.to_string()).or_default()
            } else if let Some(name) = caller.strip_prefix("m:") {
                method_effects.entry(name.to_string()).or_default()
            } else {
                continue;
            };
            if additions.all && !target.all {
                target.all = true;
                changed = true;
            }
            for name in additions.names {
                if target.names.insert(name) {
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    scan.function_globals = function_effects
        .iter()
        .filter(|(_, effects)| !effects.names.is_empty())
        .map(|(name, effects)| (name.clone(), effects.names.clone()))
        .collect();
    scan.function_globals_all = function_effects
        .iter()
        .filter(|(_, effects)| effects.all)
        .map(|(name, _)| name.clone())
        .collect();
    let mut fallback_names: HashMap<String, HashSet<String>> = HashMap::new();
    let mut fallback_all: HashSet<String> = HashSet::new();
    let mut class_names: HashMap<String, HashSet<String>> = HashMap::new();
    let mut class_all: HashSet<String> = HashSet::new();
    for (key, effects) in &method_effects {
        let short = short_name(key);
        fallback_names
            .entry(short.clone())
            .or_default()
            .extend(effects.names.iter().cloned());
        if effects.all {
            fallback_all.insert(short);
        }
        if key.contains("::") {
            if !effects.names.is_empty() {
                class_names
                    .entry(key.clone())
                    .or_default()
                    .extend(effects.names.iter().cloned());
            }
            if effects.all {
                class_all.insert(key.clone());
            }
        }
    }
    for (name, names) in &scan.method_globals {
        fallback_names
            .entry(name.clone())
            .or_default()
            .extend(names.iter().cloned());
    }
    for name in &scan.method_globals_all {
        fallback_all.insert(name.clone());
    }
    scan.method_globals = fallback_names;
    scan.method_globals_all = fallback_all;
    scan.class_method_globals = class_names;
    scan.class_method_globals_all = class_all;
}

/// Identifies one flow-analyzed callable body.
#[derive(Clone, Debug)]
enum FlowBodyKind {
    Function(String),
    Method(String),
}

/// Snapshot of one callable body replayed as always-throw facts converge.
#[derive(Clone)]
struct FlowBodySnapshot {
    kind: FlowBodyKind,
    class: Option<String>,
    body: Vec<Stmt>,
    namespace: String,
    declared: HashSet<String>,
}

/// Why a `FlowState` path can no longer reach following statements.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum FlowTermination {
    /// The path can continue executing.
    #[default]
    Live,
    /// The path ended in a `return`.
    Return,
    /// The path ended in a `throw`.
    Throw,
    /// The path ended in `exit`/`die`, which skips `finally` blocks.
    Exit,
    /// The path ended in `break` or `continue`; its target scope recorded the state.
    Jump,
}

/// Flow-sensitive definite global values plus local-to-global reference aliases.
#[derive(Clone, Default, PartialEq, Eq)]
struct FlowState {
    values: HashMap<String, Option<String>>,
    aliases: HashMap<String, String>,
    /// Globals definitely bound by an executed `global` statement on this path.
    active_globals: HashSet<String>,
    /// Names whose local binding was detached from global storage by `unset($name)` on this
    /// path, so later local assignments do not write the global until `global $name` rebinds it.
    detached_globals: HashSet<String>,
    /// Locals currently aliasing a runtime-selected `$GLOBALS` key. A write through one
    /// of them may replace any global, so it clears every definite receiver fact.
    dynamic_aliases: HashSet<String>,
    /// Globals definitely written on every path represented by this state, used to
    /// decide whether the caller's previous receiver value can survive the call.
    written: HashSet<String>,
    /// Globals explicitly assigned on every path represented by this state (opaque call
    /// invalidation does not count), so a throw path can tell whether the caller's old
    /// value was certainly overwritten before it escaped.
    assigned: HashSet<String>,
    /// How this control-flow path ended, if at all.
    termination: FlowTermination,
}

impl FlowState {
    /// Returns whether this path can no longer fall through to following code.
    fn is_terminated(&self) -> bool {
        self.termination != FlowTermination::Live
    }

    /// Marks this path as ending in `return`, `throw`, `exit`, `break`, or `continue`.
    fn terminate(&mut self, reason: FlowTermination) {
        self.termination = reason;
    }
}

/// Definite assignments and possibly-preserved globals across all normal and throw exits.
#[derive(Default)]
struct FlowAssignments {
    /// Globals assigned the same fresh `new Class()` on every normal exit path.
    definite: HashMap<String, String>,
    /// Globals assigned the same fresh `new Class()` on every uncaught throw exit path.
    throw_definite: HashMap<String, String>,
    /// Globals not definitely written on at least one normal exit path, so the caller's
    /// old value may survive the call.
    retained: HashSet<String>,
    /// Names not definitely written on at least one uncaught throw path, so a catch handler
    /// may still observe the caller's previous value.
    throw_retained: HashSet<String>,
    /// True when every reachable path ends in `throw` (no return, fallthrough, or exit path).
    always_throws: bool,
    /// Globals definitely written on every normal exit path.
    written: HashSet<String>,
}

/// One enclosing loop or switch that `break`/`continue` can target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FlowScopeKind {
    /// A while/do-while/for/foreach loop.
    Loop,
    /// A switch statement.
    Switch,
}

/// Exit states recorded for one active loop or switch.
#[derive(Clone)]
struct FlowScope {
    kind: FlowScopeKind,
    /// States leaving the construct through `break` (or `continue` targeting a switch).
    breaks: Vec<FlowState>,
    /// States jumping to the loop condition through `continue`.
    continues: Vec<FlowState>,
}

/// Control-flow exits collected while flowing one callable body.
#[derive(Default)]
struct FlowContext {
    /// Normal function exits produced by `return` statements.
    returns: Vec<FlowState>,
    /// Explicit thrown-exception paths awaiting the nearest enclosing try/catch/finally.
    throws: Vec<FlowState>,
    /// Whether any path terminated through `exit`/`die`.
    has_exit: bool,
    /// Known always-throwing user functions for path termination.
    always_throw_functions: HashSet<String>,
    /// Known always-throwing user methods keyed `class::method`.
    always_throw_methods: HashSet<String>,
    /// Declaring class of the body being flowed, for `$this` method resolution.
    current_class: Option<String>,
    /// Globals definitely written by each user function on all normal exits, from the previous
    /// fixed-point iteration, used to distinguish definite callee writes from possible ones.
    function_global_written: HashMap<String, HashSet<String>>,
    /// Active loop/switch targets, innermost last.
    scopes: Vec<FlowScope>,
}

impl FlowContext {
    /// Records the current state at one `break` or `continue` targeting `level` scopes out.
    fn record_jump(&mut self, level: usize, is_continue: bool, state: &FlowState) {
        let target = self.scopes.len().checked_sub(level.max(1));
        if let Some(index) = target {
            let scope = &mut self.scopes[index];
            if is_continue && scope.kind == FlowScopeKind::Loop {
                scope.continues.push(state.clone());
            } else {
                scope.breaks.push(state.clone());
            }
        }
    }
}

impl std::ops::Deref for FlowState {
    type Target = HashMap<String, Option<String>>;

    /// Exposes the definite value map for read-only lookups and iteration.
    fn deref(&self) -> &Self::Target {
        &self.values
    }
}

impl std::ops::DerefMut for FlowState {
    /// Exposes the definite value map for in-place insert and clear updates.
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.values
    }
}

/// Clears exact receiver facts for every global after a write to an unknown global.
fn flow_invalidate_all_globals(state: &mut FlowState, declared: &HashSet<String>) {
    let mut names: HashSet<String> = state.values.keys().cloned().collect();
    names.extend(declared.iter().cloned());
    names.extend(state.aliases.values().cloned());
    for name in names {
        state.values.insert(name.clone(), None);
        state.written.insert(name);
    }
}

/// Adds or clears one declared or aliased global's definite post-closure receiver class.
fn flow_set_global(
    state: &mut FlowState,
    declared: &HashSet<String>,
    name: &str,
    value: Option<String>,
) {
    if state.dynamic_aliases.contains(name) {
        flow_invalidate_all_globals(state, declared);
        return;
    }
    if state.active_globals.contains(name) {
        state.values.insert(name.to_string(), value.clone());
        state.written.insert(name.to_string());
        state.assigned.insert(name.to_string());
    } else if state.detached_globals.contains(name) {
        // An earlier `unset($name)` detached the local binding from global storage. Until a
        // later `global $name` rebinds it, a plain local assignment leaves the global untouched.
    } else if declared.contains(name) {
        // A conditionally declared global is local on some merged paths and global on others.
        // It may contain the fresh class, but it is not definitely written: keep the name as
        // an uncertain value without adding it to `written`/`assigned` so the caller's old
        // receiver can be retained.
        state.values.insert(name.to_string(), None);
    }
    if let Some(global) = state.aliases.get(name).cloned() {
        state.values.insert(global.clone(), value);
        state.written.insert(global.clone());
        state.assigned.insert(global);
    }
}

/// Records a direct write to a global reached through `$GLOBALS['name']`.
fn flow_set_direct_global(state: &mut FlowState, name: &str, value: Option<String>) {
    state.values.insert(name.to_string(), value);
    state.written.insert(name.to_string());
    state.assigned.insert(name.to_string());
}

/// Clears exact receiver facts for every possibly written global after an opaque call.
///
/// A possibly written global has an unknown post-call receiver, but it is not definitely
/// written: the call may leave the caller's previous value alive, so `written` stays untouched.
fn flow_invalidate_written(
    state: &mut FlowState,
    invalidated: &HashSet<String>,
    definitely_written: &HashSet<String>,
) {
    for name in invalidated {
        state.values.insert(name.clone(), None);
        if definitely_written.contains(name) {
            state.written.insert(name.clone());
        }
    }
    for global in state.aliases.values() {
        if invalidated.contains(global) {
            state.values.insert(global.clone(), None);
            if definitely_written.contains(global) {
                state.written.insert(global.clone());
            }
        }
    }
}

/// Merges value maps of two states, keeping only classes both paths agree on.
fn flow_merge_values(left: &FlowState, right: &FlowState) -> HashMap<String, Option<String>> {
    let mut values = HashMap::new();
    let mut keys: HashSet<&String> = left.values.keys().collect();
    keys.extend(right.values.keys());
    for key in keys {
        let value = match (left.values.get(key), right.values.get(key)) {
            (Some(Some(a)), Some(Some(b))) if a == b => Some(a.clone()),
            (Some(None), Some(None)) => None,
            _ => None,
        };
        values.insert(key.clone(), value);
    }
    values
}

/// Merges two branch states, keeping a value or alias only when both live paths agree.
fn flow_merge_states(left: &FlowState, right: &FlowState) -> FlowState {
    if left.is_terminated() && right.is_terminated() {
        let termination = if left.termination == FlowTermination::Throw
            || right.termination == FlowTermination::Throw
        {
            FlowTermination::Throw
        } else {
            left.termination
        };
        if termination == FlowTermination::Throw {
            // Preserve a conservative thrown-path state so an enclosing finally block
            // runs on it even when sibling branches returned, exited, or broke.
            return FlowState {
                values: flow_merge_values(left, right),
                aliases: left
                    .aliases
                    .iter()
                    .filter(|(name, global)| right.aliases.get(*name) == Some(*global))
                    .map(|(name, global)| (name.clone(), global.clone()))
                    .collect(),
                active_globals: left
                    .active_globals
                    .intersection(&right.active_globals)
                    .cloned()
                    .collect(),
                detached_globals: left
                    .detached_globals
                    .intersection(&right.detached_globals)
                    .cloned()
                    .collect(),
                dynamic_aliases: left
                    .dynamic_aliases
                    .intersection(&right.dynamic_aliases)
                    .cloned()
                    .collect(),
                written: left.written.intersection(&right.written).cloned().collect(),
                assigned: left.assigned.intersection(&right.assigned).cloned().collect(),
                termination,
            };
        }
        return FlowState { termination, ..FlowState::default() };
    }
    if left.is_terminated() {
        return right.clone();
    }
    if right.is_terminated() {
        return left.clone();
    }
    let values = flow_merge_values(left, right);
    let aliases = left
        .aliases
        .iter()
        .filter(|(name, global)| right.aliases.get(*name) == Some(*global))
        .map(|(name, global)| (name.clone(), global.clone()))
        .collect();
    FlowState {
        values,
        aliases,
        active_globals: left
            .active_globals
            .intersection(&right.active_globals)
            .cloned()
            .collect(),
        detached_globals: left
            .detached_globals
            .intersection(&right.detached_globals)
            .cloned()
            .collect(),
        dynamic_aliases: left
            .dynamic_aliases
            .intersection(&right.dynamic_aliases)
            .cloned()
            .collect(),
        written: left.written.intersection(&right.written).cloned().collect(),
        assigned: left.assigned.intersection(&right.assigned).cloned().collect(),
        termination: FlowTermination::Live,
    }
}

/// Returns the literal global name of a `$GLOBALS['name']` lvalue chain.
fn flow_globals_name(expr: &Expr) -> Option<&str> {
    if let ExprKind::ArrayAccess { array, index } = &expr.kind {
        if matches!(&array.kind, ExprKind::Variable(root) if root == "GLOBALS") {
            if let ExprKind::StringLiteral(name) = &index.kind {
                return Some(name.as_str());
            }
        }
    }
    None
}

/// Returns whether a reference source addresses `$GLOBALS` through a runtime key.
fn flow_dynamic_globals_source(expr: &Expr) -> bool {
    target_roots_at_globals(expr) && globals_root_name(expr).is_none()
}

/// Resolves a reference source to the global name it aliases, if statically known.
fn flow_global_reference_target(expr: &Expr, state: &FlowState) -> Option<String> {
    if let Some(name) = flow_globals_name(expr) {
        return Some(name.to_string());
    }
    let ExprKind::Variable(name) = &expr.kind else {
        return None;
    };
    let mut current = name.as_str();
    let mut seen = HashSet::new();
    while seen.insert(current.to_string()) {
        if let Some(global) = state.aliases.get(current) {
            return Some(global.clone());
        }
        let mut next = None;
        for (alias, global) in &state.aliases {
            if global == current {
                next = Some(alias.as_str());
                break;
            }
        }
        match next {
            Some(alias) => current = alias,
            None => break,
        }
    }
    None
}

/// Returns the definite class assigned by a fresh `new Class()` expression.
fn flow_new_class(namespace: &str, value: &Expr) -> Option<String> {
    if let ExprKind::NewObject { class_name, .. } = &value.kind {
        Some(class_name_key(namespace, class_name))
    } else {
        None
    }
}

/// Visits a statement list updating flow-sensitive definite global assignments.
fn flow_statements(
    statements: &[Stmt],
    namespace: &str,
    declared: &HashSet<String>,
    invalidated: &HashSet<String>,
    state: &mut FlowState,
    context: &mut FlowContext,
) {
    for statement in statements {
        if state.is_terminated() {
            break;
        }
        flow_statement(statement, namespace, declared, invalidated, state, context);
    }
}

/// Records an explicit throw path before terminating the current control-flow path.
fn flow_record_throw(state: &mut FlowState, context: &mut FlowContext) {
    if state.is_terminated() {
        return;
    }
    let mut thrown = state.clone();
    thrown.termination = FlowTermination::Live;
    context.throws.push(thrown);
    state.terminate(FlowTermination::Throw);
}

/// Classification of a foreach iterable's iteration count for flow-state merging.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FlowForeachIterations {
    Empty,
    NonEmpty,
    Unknown,
}

/// Classifies a foreach iterable literal as surely empty, surely non-empty, or unknown.
fn flow_foreach_iterations(array: &Expr) -> FlowForeachIterations {
    match &array.kind {
        ExprKind::ArrayLiteral(items) => {
            if items.is_empty() {
                FlowForeachIterations::Empty
            } else if items
                .iter()
                .any(|item| !matches!(item.kind, ExprKind::Spread(_)))
            {
                FlowForeachIterations::NonEmpty
            } else {
                FlowForeachIterations::Unknown
            }
        }
        ExprKind::ArrayLiteralAssoc(items) => {
            if items.is_empty() {
                FlowForeachIterations::Empty
            } else {
                FlowForeachIterations::NonEmpty
            }
        }
        ExprKind::ArrayLiteralMixed(entries) => {
            if entries.is_empty() {
                FlowForeachIterations::Empty
            } else if entries.iter().any(|entry| {
                !matches!(entry, crate::parser::ast::ArrayEntry::Spread(_))
            }) {
                FlowForeachIterations::NonEmpty
            } else {
                FlowForeachIterations::Unknown
            }
        }
        _ => FlowForeachIterations::Unknown,
    }
}

/// Clears loop-carried definite values after a bounded fixed point fails to converge.
fn flow_clear_loop_state(state: &mut FlowState) {
    let names: Vec<String> = state.values.keys().cloned().collect();
    for name in names {
        state.values.insert(name.clone(), None);
        state.written.remove(&name);
        state.assigned.remove(&name);
    }
    state.aliases.clear();
    state.dynamic_aliases.clear();
}

/// Drains the active loop scope's continue and break exits for one iteration.
fn flow_take_loop_exits(context: &mut FlowContext) -> (Vec<FlowState>, Vec<FlowState>) {
    let scope = context.scopes.last_mut().expect("active loop scope");
    (
        std::mem::take(&mut scope.continues),
        std::mem::take(&mut scope.breaks),
    )
}

/// Merges loop exit outcomes, preserving the termination reason when no path falls through.
fn flow_finish_loop(outcomes: Vec<FlowState>, fallback: FlowTermination) -> FlowState {
    flow_merge_outcomes(outcomes).unwrap_or(FlowState {
        termination: fallback,
        ..FlowState::default()
    })
}

/// Merges live continuation states into one state, returning `None` when there are none.
fn flow_merge_outcomes(states: Vec<FlowState>) -> Option<FlowState> {
    let mut iter = states.into_iter();
    let mut merged = iter.next()?;
    merged.termination = FlowTermination::Live;
    for state in iter {
        let mut live = state;
        live.termination = FlowTermination::Live;
        merged = flow_merge_states(&merged, &live);
    }
    merged.termination = FlowTermination::Live;
    Some(merged)
}

/// Merges input states into one conservative starting state for a catch clause.
fn flow_merge_catch_input(incoming: &FlowState, thrown: &[FlowState]) -> FlowState {
    let mut states = Vec::with_capacity(thrown.len() + 1);
    states.push(incoming.clone());
    states.extend(thrown.iter().cloned());
    flow_merge_outcomes(states).unwrap_or_else(|| incoming.clone())
}

/// How control reaches a `finally` body from its associated try/catch.
#[derive(Clone, Copy)]
enum FinallyEntry {
    /// Normal completion of try/catch continues after the try statement.
    Normal,
    /// A pending return from try/catch resumes after finally unless finally terminates.
    PendingReturn,
    /// A thrown exception keeps propagating after finally unless finally terminates.
    PendingThrow,
    /// A pending `break`/`continue` targets the active scope at `scope`.
    PendingJump {
        scope: usize,
        is_continue: bool,
    },
}

/// Visits one statement for definite global assignment facts.
fn flow_statement(
    statement: &Stmt,
    namespace: &str,
    declared: &HashSet<String>,
    invalidated: &HashSet<String>,
    state: &mut FlowState,
    context: &mut FlowContext,
) {
    match &statement.kind {
        StmtKind::Return(None) => {
            let mut ended = state.clone();
            ended.termination = FlowTermination::Live;
            context.returns.push(ended);
            state.terminate(FlowTermination::Return);
        }
        StmtKind::Return(Some(expr)) => {
            flow_expr(expr, namespace, declared, invalidated, state, context);
            if !state.is_terminated() {
                let mut ended = state.clone();
                ended.termination = FlowTermination::Live;
                context.returns.push(ended);
                state.terminate(FlowTermination::Return);
            }
        }
        StmtKind::Throw(expr) => {
            flow_expr(expr, namespace, declared, invalidated, state, context);
            flow_record_throw(state, context);
        }
        StmtKind::Break(level) => {
            context.record_jump(*level, false, state);
            state.terminate(FlowTermination::Jump);
        }
        StmtKind::Continue(level) => {
            context.record_jump(*level, true, state);
            state.terminate(FlowTermination::Jump);
        }
        StmtKind::Global { vars } => {
            state.active_globals.extend(vars.iter().cloned());
            for name in vars {
                state.detached_globals.remove(name);
            }
        }
        StmtKind::Assign { name, value } | StmtKind::TypedAssign { name, value, .. } => {
            flow_expr(value, namespace, declared, invalidated, state, context);
            if state.is_terminated() {
                return;
            }
            flow_set_global(state, declared, name, flow_new_class(namespace, value));
        }
        StmtKind::RefAssign { target, source } => {
            flow_expr(source, namespace, declared, invalidated, state, context);
            if state.is_terminated() {
                return;
            }
            flow_set_global(state, declared, target, None);
            let dynamic_source = flow_dynamic_globals_source(source)
                || matches!(&source.kind, ExprKind::Variable(name)
                    if state.dynamic_aliases.contains(name));
            let alias_target = flow_global_reference_target(source, state);
            match alias_target {
                Some(global) if !dynamic_source => {
                    state.aliases.insert(target.clone(), global);
                    state.dynamic_aliases.remove(target);
                }
                _ => {
                    state.aliases.remove(target);
                    if dynamic_source {
                        state.dynamic_aliases.insert(target.clone());
                        flow_invalidate_all_globals(state, declared);
                    } else {
                        state.dynamic_aliases.remove(target);
                    }
                }
            }
        }
        StmtKind::ArrayAssign { array, index, value } => {
            flow_expr(index, namespace, declared, invalidated, state, context);
            if state.is_terminated() {
                return;
            }
            flow_expr(value, namespace, declared, invalidated, state, context);
            if state.is_terminated() {
                return;
            }
            if array == "GLOBALS" {
                if let ExprKind::StringLiteral(name) = &index.kind {
                    flow_set_direct_global(
                        state,
                        name,
                        flow_new_class(namespace, value),
                    );
                } else {
                    for name in declared {
                        flow_set_direct_global(state, name, None);
                    }
                }
            } else {
                flow_set_global(state, declared, array, None);
            }
        }
        StmtKind::NestedArrayAssign { target, value } => {
            // PHP evaluates the lvalue container and its indices before the RHS.
            flow_expr(target, namespace, declared, invalidated, state, context);
            if state.is_terminated() {
                return;
            }
            flow_expr(value, namespace, declared, invalidated, state, context);
            if state.is_terminated() {
                return;
            }
            if let Some(name) = flow_globals_name(target) {
                flow_set_direct_global(state, name, None);
            } else if let ExprKind::Variable(name) = &target.kind {
                flow_set_global(state, declared, name, None);
            }
        }
        StmtKind::ListUnpack { vars, value } => {
            flow_expr(value, namespace, declared, invalidated, state, context);
            if state.is_terminated() {
                return;
            }
            for name in vars {
                flow_set_global(state, declared, name, None);
            }
        }
        StmtKind::Foreach {
            array,
            key_var,
            value_var,
            body,
            ..
        } => {
            flow_expr(array, namespace, declared, invalidated, state, context);
            if state.is_terminated() {
                return;
            }
            let iterations = flow_foreach_iterations(array);
            if iterations == FlowForeachIterations::Empty {
                // A statically empty literal executes zero iterations: key/value bindings never
                // happen, so the incoming state (and caller globals) stay untouched.
                return;
            }
            let incoming = state.clone();
            let mut exit_states = Vec::new();
            if iterations != FlowForeachIterations::NonEmpty {
                exit_states.push(incoming.clone());
            }
            let bind_loop_vars = |state: &mut FlowState| {
                for name in key_var.iter().chain(std::iter::once(value_var)) {
                    flow_set_global(state, declared, name, None);
                }
            };
            let mut entry = incoming.clone();
            bind_loop_vars(&mut entry);
            let mut breaks = Vec::new();
            let mut converged = false;
            let mut fallback_termination = FlowTermination::Live;
            context.scopes.push(FlowScope {
                kind: FlowScopeKind::Loop,
                breaks: Vec::new(),
                continues: Vec::new(),
            });
            for _ in 0..256 {
                let mut body_state = entry.clone();
                body_state.termination = FlowTermination::Live;
                flow_statements(body, namespace, declared, invalidated, &mut body_state, context);
                let (continues, iteration_breaks) = flow_take_loop_exits(context);
                breaks.extend(iteration_breaks);
                let mut body_end = Vec::new();
                if body_state.is_terminated() {
                    fallback_termination = body_state.termination;
                } else {
                    body_end.push(body_state);
                }
                body_end.extend(continues);
                let Some(body_state) = flow_merge_outcomes(body_end) else {
                    converged = true;
                    break;
                };
                exit_states.push(body_state.clone());
                let mut next = body_state;
                bind_loop_vars(&mut next);
                if next == entry {
                    converged = true;
                    break;
                }
                entry = next;
            }
            if !converged {
                flow_clear_loop_state(&mut entry);
                for exit in &mut exit_states {
                    flow_clear_loop_state(exit);
                }
                for exit in &mut breaks {
                    flow_clear_loop_state(exit);
                }
            }
            context.scopes.pop();
            exit_states.extend(breaks);
            *state = flow_finish_loop(exit_states, fallback_termination);
        }
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => {
            flow_expr(condition, namespace, declared, invalidated, state, context);
            if state.is_terminated() {
                return;
            }
            let incoming = state.clone();
            let mut then_state = incoming.clone();
            flow_statements(then_body, namespace, declared, invalidated, &mut then_state, context);
            let mut merged = then_state;
            for (condition, body) in elseif_clauses {
                let mut branch = incoming.clone();
                flow_expr(condition, namespace, declared, invalidated, &mut branch, context);
                flow_statements(body, namespace, declared, invalidated, &mut branch, context);
                merged = flow_merge_states(&merged, &branch);
            }
            let mut else_state = incoming;
            if let Some(body) = else_body {
                flow_statements(body, namespace, declared, invalidated, &mut else_state, context);
            }
            *state = flow_merge_states(&merged, &else_state);
        }
        StmtKind::IfDef { then_body, else_body, .. } => {
            let incoming = state.clone();
            let mut then_state = incoming.clone();
            flow_statements(then_body, namespace, declared, invalidated, &mut then_state, context);
            let mut else_state = incoming;
            if let Some(body) = else_body {
                flow_statements(body, namespace, declared, invalidated, &mut else_state, context);
            }
            *state = flow_merge_states(&then_state, &else_state);
        }
        StmtKind::While { condition, body } => {
            flow_expr(condition, namespace, declared, invalidated, state, context);
            if state.is_terminated() {
                return;
            }
            let incoming = state.clone();
            let mut exit_states = vec![incoming.clone()];
            let mut breaks = Vec::new();
            let mut entry = incoming;
            let mut converged = false;
            let mut fallback_termination = FlowTermination::Live;
            context.scopes.push(FlowScope {
                kind: FlowScopeKind::Loop,
                breaks: Vec::new(),
                continues: Vec::new(),
            });
            for _ in 0..256 {
                let mut body_state = entry.clone();
                body_state.termination = FlowTermination::Live;
                flow_statements(body, namespace, declared, invalidated, &mut body_state, context);
                let (continues, iteration_breaks) = flow_take_loop_exits(context);
                breaks.extend(iteration_breaks);
                let mut body_end = Vec::new();
                if body_state.is_terminated() {
                    fallback_termination = body_state.termination;
                } else {
                    body_end.push(body_state);
                }
                body_end.extend(continues);
                let Some(mut next) = flow_merge_outcomes(body_end) else {
                    converged = true;
                    break;
                };
                flow_expr(condition, namespace, declared, invalidated, &mut next, context);
                if next.is_terminated() {
                    fallback_termination = next.termination;
                    converged = true;
                    break;
                }
                exit_states.push(next.clone());
                if next == entry {
                    converged = true;
                    break;
                }
                entry = next;
            }
            if !converged {
                flow_clear_loop_state(&mut entry);
                for exit in &mut exit_states {
                    flow_clear_loop_state(exit);
                }
                for exit in &mut breaks {
                    flow_clear_loop_state(exit);
                }
            }
            context.scopes.pop();
            exit_states.extend(breaks);
            *state = flow_finish_loop(exit_states, fallback_termination);
        }
        StmtKind::DoWhile { body, condition } => {
            let mut exit_states = Vec::new();
            let mut breaks = Vec::new();
            let mut entry = state.clone();
            let mut converged = false;
            let mut fallback_termination = FlowTermination::Live;
            context.scopes.push(FlowScope {
                kind: FlowScopeKind::Loop,
                breaks: Vec::new(),
                continues: Vec::new(),
            });
            for _ in 0..256 {
                let mut body_state = entry.clone();
                body_state.termination = FlowTermination::Live;
                flow_statements(body, namespace, declared, invalidated, &mut body_state, context);
                let (continues, iteration_breaks) = flow_take_loop_exits(context);
                breaks.extend(iteration_breaks);
                let mut body_end = Vec::new();
                if body_state.is_terminated() {
                    fallback_termination = body_state.termination;
                } else {
                    body_end.push(body_state);
                }
                body_end.extend(continues);
                let Some(mut next) = flow_merge_outcomes(body_end) else {
                    converged = true;
                    break;
                };
                flow_expr(condition, namespace, declared, invalidated, &mut next, context);
                if next.is_terminated() {
                    fallback_termination = next.termination;
                    converged = true;
                    break;
                }
                exit_states.push(next.clone());
                if next == entry {
                    converged = true;
                    break;
                }
                entry = next;
            }
            if !converged {
                flow_clear_loop_state(&mut entry);
                for exit in &mut exit_states {
                    flow_clear_loop_state(exit);
                }
                for exit in &mut breaks {
                    flow_clear_loop_state(exit);
                }
            }
            context.scopes.pop();
            exit_states.extend(breaks);
            *state = flow_finish_loop(exit_states, fallback_termination);
        }
        StmtKind::For { init, condition, update, body } => {
            if let Some(init) = init {
                flow_statement(init, namespace, declared, invalidated, state, context);
                if state.is_terminated() {
                    return;
                }
            }
            if let Some(condition) = condition {
                flow_expr(condition, namespace, declared, invalidated, state, context);
                if state.is_terminated() {
                    return;
                }
            }
            let incoming = state.clone();
            let mut exit_states = vec![incoming.clone()];
            let mut breaks = Vec::new();
            let mut entry = incoming;
            let mut converged = false;
            let mut fallback_termination = FlowTermination::Live;
            context.scopes.push(FlowScope {
                kind: FlowScopeKind::Loop,
                breaks: Vec::new(),
                continues: Vec::new(),
            });
            for _ in 0..256 {
                let mut body_state = entry.clone();
                body_state.termination = FlowTermination::Live;
                flow_statements(body, namespace, declared, invalidated, &mut body_state, context);
                let (continues, iteration_breaks) = flow_take_loop_exits(context);
                breaks.extend(iteration_breaks);
                let mut body_end = Vec::new();
                if body_state.is_terminated() {
                    fallback_termination = body_state.termination;
                } else {
                    body_end.push(body_state);
                }
                body_end.extend(continues);
                let Some(mut next) = flow_merge_outcomes(body_end) else {
                    converged = true;
                    break;
                };
                if let Some(update) = update {
                    flow_statement(update, namespace, declared, invalidated, &mut next, context);
                    if next.is_terminated() {
                        fallback_termination = next.termination;
                        converged = true;
                        break;
                    }
                }
                if let Some(condition) = condition {
                    flow_expr(condition, namespace, declared, invalidated, &mut next, context);
                    if next.is_terminated() {
                        fallback_termination = next.termination;
                        converged = true;
                        break;
                    }
                }
                exit_states.push(next.clone());
                if next == entry {
                    converged = true;
                    break;
                }
                entry = next;
            }
            if !converged {
                flow_clear_loop_state(&mut entry);
                for exit in &mut exit_states {
                    flow_clear_loop_state(exit);
                }
                for exit in &mut breaks {
                    flow_clear_loop_state(exit);
                }
            }
            context.scopes.pop();
            exit_states.extend(breaks);
            *state = flow_finish_loop(exit_states, fallback_termination);
        }
        StmtKind::Switch { subject, cases, default } => {
            flow_expr(subject, namespace, declared, invalidated, state, context);
            if state.is_terminated() {
                return;
            }
            let incoming = state.clone();
            context.scopes.push(FlowScope {
                kind: FlowScopeKind::Switch,
                breaks: Vec::new(),
                continues: Vec::new(),
            });
            let mut merged: Option<FlowState> = None;
            for (labels, body) in cases {
                let mut branch = incoming.clone();
                for label in labels {
                    flow_expr(label, namespace, declared, invalidated, &mut branch, context);
                }
                flow_statements(body, namespace, declared, invalidated, &mut branch, context);
                merged = Some(match merged {
                    Some(previous) => flow_merge_states(&previous, &branch),
                    None => branch,
                });
            }
            let mut else_state = incoming;
            if let Some(body) = default {
                flow_statements(body, namespace, declared, invalidated, &mut else_state, context);
            }
            let outcome = flow_merge_states(merged.as_ref().unwrap_or(&else_state), &else_state);
            let scope = context.scopes.pop().expect("switch scope");
            let mut outcomes = Vec::new();
            if !outcome.is_terminated() {
                outcomes.push(outcome.clone());
            }
            outcomes.extend(scope.breaks);
            if let Some(merged) = flow_merge_outcomes(outcomes) {
                *state = merged;
            } else {
                *state = outcome;
            }
        }
        StmtKind::Try { try_body, catches, finally_body } => {
            let incoming = state.clone();
            let return_start = context.returns.len();
            let throw_start = context.throws.len();
            let scope_snapshots: Vec<(usize, usize)> = context
                .scopes
                .iter()
                .map(|scope| (scope.breaks.len(), scope.continues.len()))
                .collect();
            flow_statements(try_body, namespace, declared, invalidated, state, context);
            let try_throws: Vec<FlowState> = context.throws.split_off(throw_start);
            let catch_incoming = flow_merge_catch_input(&incoming, &try_throws);
            let mut merged = state.clone();
            for catch in catches {
                let mut branch = catch_incoming.clone();
                if let Some(variable) = catch.variable.as_deref() {
                    flow_set_global(&mut branch, declared, variable, None);
                }
                flow_statements(&catch.body, namespace, declared, invalidated, &mut branch, context);
                merged = flow_merge_states(&merged, &branch);
            }
            *state = merged;
            if let Some(body) = finally_body {
                // A finally block runs on normal fallthrough, pending returns, thrown
                // exceptions, and break/continue exits, but NOT on exit()/die(). Apply it
                // to every live exit and keep only paths that survive finally normally or
                // leave through finally itself.
                let pending_returns: Vec<FlowState> =
                    context.returns.drain(return_start..).collect();
                let catch_throws: Vec<FlowState> = context.throws.drain(throw_start..).collect();
                let mut pending_jumps: Vec<(usize, bool, FlowState)> = Vec::new();
                for (index, (break_len, continue_len)) in scope_snapshots.into_iter().enumerate() {
                    if let Some(scope) = context.scopes.get_mut(index) {
                        for state in scope.breaks.drain(break_len..) {
                            pending_jumps.push((index, false, state));
                        }
                        for state in scope.continues.drain(continue_len..) {
                            pending_jumps.push((index, true, state));
                        }
                    }
                }
                let abrupt_termination = state.termination;
                let mut entries: Vec<(FinallyEntry, FlowState)> = Vec::new();
                if !state.is_terminated() {
                    entries.push((FinallyEntry::Normal, state.clone()));
                }
                entries.extend(
                    pending_returns
                        .into_iter()
                        .map(|exit| (FinallyEntry::PendingReturn, exit)),
                );
                entries.extend(
                    try_throws
                        .into_iter()
                        .chain(catch_throws)
                        .map(|exit| (FinallyEntry::PendingThrow, exit)),
                );
                entries.extend(pending_jumps.into_iter().map(
                    |(scope, is_continue, exit)| {
                        (
                            FinallyEntry::PendingJump { scope, is_continue },
                            exit,
                        )
                    },
                ));
                let entries_were_empty = entries.is_empty();
                let mut normal_exits = Vec::new();
                let mut last_termination = FlowTermination::Live;
                let mut propagated_jump = false;
                let mut propagated_return = false;
                let mut propagated_throw = false;
                for (entry_kind, mut entry) in entries {
                    entry.termination = FlowTermination::Live;
                    flow_statements(body, namespace, declared, invalidated, &mut entry, context);
                    if entry.is_terminated() {
                        last_termination = entry.termination;
                        continue;
                    }
                    match entry_kind {
                        FinallyEntry::Normal => normal_exits.push(entry),
                        FinallyEntry::PendingReturn => {
                            propagated_return = true;
                            context.returns.push(entry);
                        }
                        FinallyEntry::PendingThrow => {
                            propagated_throw = true;
                            context.throws.push(entry);
                        }
                        FinallyEntry::PendingJump { scope, is_continue } => {
                            propagated_jump = true;
                            if let Some(target) = context.scopes.get_mut(scope) {
                                if is_continue {
                                    target.continues.push(entry);
                                } else {
                                    target.breaks.push(entry);
                                }
                            }
                        }
                    }
                }
                if let Some(normal) = flow_merge_outcomes(normal_exits) {
                    *state = normal;
                } else if entries_were_empty {
                    *state = FlowState {
                        termination: abrupt_termination,
                        ..FlowState::default()
                    };
                } else {
                    let termination = if last_termination != FlowTermination::Live {
                        last_termination
                    } else if propagated_jump {
                        FlowTermination::Jump
                    } else if propagated_return {
                        FlowTermination::Return
                    } else if propagated_throw {
                        FlowTermination::Throw
                    } else {
                        // An abrupt throw whose finally completed normally keeps propagating.
                        FlowTermination::Throw
                    };
                    *state = FlowState { termination, ..FlowState::default() };
                }
            } else if !try_throws.is_empty() {
                // Re-attach uncaught explicit throws for any enclosing finally block.
                context.throws.extend(try_throws);
            }
        }
        StmtKind::Echo(expr)
        | StmtKind::ExprStmt(expr)
        | StmtKind::Include { path: expr, .. }
        | StmtKind::ConstDecl { value: expr, .. }
        | StmtKind::StaticVar { init: expr, .. }
        | StmtKind::ArrayPush { value: expr, .. }
        | StmtKind::StaticPropertyAssign { value: expr, .. }
        | StmtKind::StaticPropertyArrayPush { value: expr, .. } => {
            flow_expr(expr, namespace, declared, invalidated, state, context);
        }
        StmtKind::StaticPropertyArrayAssign { index, value, .. }
        | StmtKind::PropertyArrayAssign { index, value, .. } => {
            flow_expr(index, namespace, declared, invalidated, state, context);
            flow_expr(value, namespace, declared, invalidated, state, context);
        }
        StmtKind::PropertyAssign { object, value, .. }
        | StmtKind::PropertyArrayPush { object, value, .. } => {
            flow_expr(object, namespace, declared, invalidated, state, context);
            flow_expr(value, namespace, declared, invalidated, state, context);
        }
        StmtKind::Synthetic(body)
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. } => {
            flow_statements(body, namespace, declared, invalidated, state, context);
        }
        _ => {}
    }
}

/// Visits one expression in evaluation order for definite global assignment facts.
fn flow_expr(
    expr: &Expr,
    namespace: &str,
    declared: &HashSet<String>,
    invalidated: &HashSet<String>,
    state: &mut FlowState,
    context: &mut FlowContext,
) {
    if state.is_terminated() {
        return;
    }
    match &expr.kind {
        ExprKind::Assignment { target, value, result_target, prelude, .. } => {
            flow_statements(prelude, namespace, declared, invalidated, state, context);
            if state.is_terminated() {
                return;
            }
            flow_expr(target, namespace, declared, invalidated, state, context);
            if state.is_terminated() {
                return;
            }
            flow_expr(value, namespace, declared, invalidated, state, context);
            if state.is_terminated() {
                return;
            }
            if let ExprKind::Variable(name) = &target.kind {
                flow_set_global(state, declared, name, flow_new_class(namespace, value));
            } else if let Some(name) = flow_globals_name(target) {
                flow_set_direct_global(state, name, flow_new_class(namespace, value));
            } else if let ExprKind::ArrayAccess { array, .. } = &target.kind {
                if let ExprKind::Variable(root) = &array.kind {
                    if root == "GLOBALS" {
                        for name in declared {
                            flow_set_direct_global(state, name, None);
                        }
                    } else {
                        flow_set_global(state, declared, root, None);
                    }
                }
            }
            if let Some(result_target) = result_target {
                flow_expr(result_target, namespace, declared, invalidated, state, context);
            }
        }
        ExprKind::FunctionCall { name, args } => {
            for arg in args {
                flow_expr(arg, namespace, declared, invalidated, state, context);
                if state.is_terminated() {
                    return;
                }
            }
            let key = crate::names::php_symbol_key(name.as_str().trim_start_matches('\\'));
            if matches!(key.as_str(), "exit" | "die") {
                context.has_exit = true;
                state.terminate(FlowTermination::Exit);
                return;
            }
            if context.always_throw_functions.contains(&key) {
                flow_invalidate_written(state, invalidated, invalidated);
                flow_record_throw(state, context);
                return;
            }
            if key == "unset" {
                for arg in args {
                    if let ExprKind::Variable(name) = &arg.kind {
                        // In PHP `unset($name)` detaches the local binding only; it neither
                        // clears nor reassigns global storage reachable by the same name.
                        if declared.contains(name) {
                            state.active_globals.remove(name);
                            state.detached_globals.insert(name.clone());
                        }
                        state.aliases.remove(name);
                        state.dynamic_aliases.remove(name);
                    } else if let Some(name) = flow_globals_name(arg) {
                        flow_set_direct_global(state, name, None);
                    } else if target_roots_at_globals(arg) {
                        // A computed `$GLOBALS[...]` unset can remove any global, including
                        // one whose definite class came from `flow_set_direct_global`.
                        let mut names: HashSet<String> = state.values.keys().cloned().collect();
                        names.extend(declared.iter().cloned());
                        names.extend(state.aliases.values().cloned());
                        for name in names {
                            flow_set_direct_global(state, &name, None);
                        }
                    }
                }
            } else if let Some(written) = context.function_global_written.get(&key) {
                flow_invalidate_written(state, invalidated, written);
            } else {
                // Builtins and unknown functions clear definite receiver facts but are not
                // treated as definite writers of every possibly writable global.
                flow_invalidate_written(state, invalidated, &HashSet::new());
            }
        }
        ExprKind::ExprCall { callee, args } => {
            flow_expr(callee, namespace, declared, invalidated, state, context);
            for arg in args {
                flow_expr(arg, namespace, declared, invalidated, state, context);
            }
            flow_invalidate_written(state, invalidated, invalidated);
        }
        ExprKind::ClosureCall { args, .. } => {
            for arg in args {
                flow_expr(arg, namespace, declared, invalidated, state, context);
            }
            flow_invalidate_written(state, invalidated, invalidated);
        }
        ExprKind::MethodCall { object, method, args }
        | ExprKind::NullsafeMethodCall { object, method, args } => {
            let object_class = match &object.kind {
                ExprKind::NewObject { class_name, .. } => {
                    Some(class_name_key(namespace, class_name))
                }
                ExprKind::Variable(name) if name == "this" => context.current_class.clone(),
                _ => None,
            };
            flow_expr(object, namespace, declared, invalidated, state, context);
            for arg in args {
                flow_expr(arg, namespace, declared, invalidated, state, context);
            }
            flow_invalidate_written(state, invalidated, invalidated);
            if object_class.is_some_and(|class| {
                context
                    .always_throw_methods
                    .contains(&class_method_key(&class, method))
            }) {
                flow_record_throw(state, context);
            }
        }
        ExprKind::NewScopedObject { receiver, args } => {
            if let crate::parser::ast::StaticReceiver::Dynamic(receiver) = receiver {
                flow_expr(receiver, namespace, declared, invalidated, state, context);
            }
            for arg in args {
                flow_expr(arg, namespace, declared, invalidated, state, context);
            }
            flow_invalidate_written(state, invalidated, invalidated);
        }
        ExprKind::StaticMethodCall { args, .. } => {
            for arg in args {
                flow_expr(arg, namespace, declared, invalidated, state, context);
            }
            flow_invalidate_written(state, invalidated, invalidated);
        }
        ExprKind::NewObject { args, .. } | ExprKind::NewGeneric { args, .. } => {
            for arg in args {
                flow_expr(arg, namespace, declared, invalidated, state, context);
            }
            // Construction of a known builtin class (for example an exception subclass
            // inheriting its parent constructor) runs no user body that could touch direct
            // `$GLOBALS` storage; keep the pre-existing declared-global invalidation there
            // so a throw path's direct global write survives.
            flow_invalidate_written(state, declared, declared);
        }
        ExprKind::NewDynamic { name_expr, args } => {
            flow_expr(name_expr, namespace, declared, invalidated, state, context);
            for arg in args {
                flow_expr(arg, namespace, declared, invalidated, state, context);
            }
            flow_invalidate_written(state, invalidated, invalidated);
        }
        ExprKind::NewDynamicObject { class_name, args, .. } => {
            flow_expr(class_name, namespace, declared, invalidated, state, context);
            for arg in args {
                flow_expr(arg, namespace, declared, invalidated, state, context);
            }
            flow_invalidate_written(state, invalidated, invalidated);
        }
        ExprKind::Ternary { condition, then_expr, else_expr } => {
            flow_expr(condition, namespace, declared, invalidated, state, context);
            if state.is_terminated() {
                return;
            }
            let incoming = state.clone();
            let mut then_state = incoming.clone();
            flow_expr(then_expr, namespace, declared, invalidated, &mut then_state, context);
            let mut else_state = incoming;
            flow_expr(else_expr, namespace, declared, invalidated, &mut else_state, context);
            *state = flow_merge_states(&then_state, &else_state);
        }
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default } => {
            flow_expr(value, namespace, declared, invalidated, state, context);
            if state.is_terminated() {
                return;
            }
            let incoming = state.clone();
            let mut branch = incoming.clone();
            flow_expr(default, namespace, declared, invalidated, &mut branch, context);
            *state = flow_merge_states(&incoming, &branch);
        }
        ExprKind::BinaryOp { left, right, op } => {
            flow_expr(left, namespace, declared, invalidated, state, context);
            if state.is_terminated() {
                return;
            }
            if matches!(op, BinOp::And | BinOp::Or | BinOp::NullCoalesce) {
                let incoming = state.clone();
                let mut branch = incoming.clone();
                flow_expr(right, namespace, declared, invalidated, &mut branch, context);
                *state = flow_merge_states(&incoming, &branch);
            } else {
                flow_expr(right, namespace, declared, invalidated, state, context);
            }
        }
        ExprKind::ArrayLiteral(items) => {
            for item in items {
                flow_expr(item, namespace, declared, invalidated, state, context);
            }
        }
        ExprKind::ArrayLiteralAssoc(items) => {
            for (key, value) in items {
                flow_expr(key, namespace, declared, invalidated, state, context);
                flow_expr(value, namespace, declared, invalidated, state, context);
            }
        }
        ExprKind::ArrayLiteralMixed(entries) => {
            for entry in entries {
                for value in entry.exprs() {
                    flow_expr(value, namespace, declared, invalidated, state, context);
                }
            }
        }
        ExprKind::Match { subject, arms, default } => {
            flow_expr(subject, namespace, declared, invalidated, state, context);
            if state.is_terminated() {
                return;
            }
            let incoming = state.clone();
            let mut merged: Option<FlowState> = None;
            for (patterns, value) in arms {
                let mut branch = incoming.clone();
                for pattern in patterns {
                    flow_expr(pattern, namespace, declared, invalidated, &mut branch, context);
                    if branch.is_terminated() {
                        break;
                    }
                }
                if !branch.is_terminated() {
                    flow_expr(value, namespace, declared, invalidated, &mut branch, context);
                }
                merged = Some(match merged {
                    Some(previous) => flow_merge_states(&previous, &branch),
                    None => branch,
                });
            }
            let mut else_state = incoming;
            if let Some(default) = default {
                flow_expr(default, namespace, declared, invalidated, &mut else_state, context);
            }
            *state = flow_merge_states(merged.as_ref().unwrap_or(&else_state), &else_state);
        }
        ExprKind::Throw(inner) => {
            flow_expr(inner, namespace, declared, invalidated, state, context);
            flow_record_throw(state, context);
        }
        ExprKind::Reference(inner)
        | ExprKind::Negate(inner)
        | ExprKind::Not(inner)
        | ExprKind::BitNot(inner)
        | ExprKind::ErrorSuppress(inner)
        | ExprKind::Print(inner)
        | ExprKind::Spread(inner)
        | ExprKind::Cast { expr: inner, .. }
        | ExprKind::PtrCast { expr: inner, .. }
        | ExprKind::Clone(inner)
        | ExprKind::ObjectClassName { object: inner }
        | ExprKind::PropertyAccess { object: inner, .. }
        | ExprKind::NullsafePropertyAccess { object: inner, .. }
        | ExprKind::NamedArg { value: inner, .. }
        | ExprKind::IncludeValue { path: inner, .. }
        | ExprKind::YieldFrom(inner) => {
            flow_expr(inner, namespace, declared, invalidated, state, context);
        }
        ExprKind::ArrayAccess { array, index } => {
            flow_expr(array, namespace, declared, invalidated, state, context);
            flow_expr(index, namespace, declared, invalidated, state, context);
        }
        ExprKind::Pipe { value, callable } => {
            flow_expr(value, namespace, declared, invalidated, state, context);
            flow_expr(callable, namespace, declared, invalidated, state, context);
        }
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            flow_expr(object, namespace, declared, invalidated, state, context);
            flow_expr(property, namespace, declared, invalidated, state, context);
        }
        ExprKind::NullsafeDynamicMethodCall { object, method, args } => {
            flow_expr(object, namespace, declared, invalidated, state, context);
            flow_expr(method, namespace, declared, invalidated, state, context);
            for arg in args {
                flow_expr(arg, namespace, declared, invalidated, state, context);
            }
            flow_invalidate_written(state, invalidated, invalidated);
        }
        ExprKind::Yield { key, value } => {
            if let Some(key) = key {
                flow_expr(key, namespace, declared, invalidated, state, context);
            }
            if let Some(value) = value {
                flow_expr(value, namespace, declared, invalidated, state, context);
            }
        }
        ExprKind::BufferNew { len, .. } => {
            flow_expr(len, namespace, declared, invalidated, state, context);
        }
        ExprKind::InstanceOf { value, target } => {
            flow_expr(value, namespace, declared, invalidated, state, context);
            if let InstanceOfTarget::Expr(target) = target {
                flow_expr(target, namespace, declared, invalidated, state, context);
            }
        }
        ExprKind::Runtime(runtime) => {
            for value in runtime.exprs() {
                flow_expr(value, namespace, declared, invalidated, state, context);
            }
        }
        ExprKind::Closure { .. }
        | ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::Variable(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::ConstRef(_)
        | ExprKind::ClassConstant { .. }
        | ExprKind::ScopedConstantAccess { .. }
        | ExprKind::StaticPropertyAccess { .. }
        | ExprKind::FirstClassCallable(_)
        | ExprKind::This
        | ExprKind::MagicConstant(_)
        | ExprKind::PreIncrement(_)
        | ExprKind::PostIncrement(_)
        | ExprKind::PreDecrement(_)
        | ExprKind::PostDecrement(_) => {}
    }
}

/// Records a callable's definite `new Class()` writes to its by-reference parameters and
/// which by-reference parameters may retain an old receiver on an uncaught throw path.
fn record_ref_assignments(
    target: &mut HashMap<String, HashMap<String, String>>,
    throw_retained_target: &mut HashMap<String, HashSet<String>>,
    key: String,
    body: &[Stmt],
    namespace: &str,
    params: &[(String, Option<crate::parser::ast::TypeExpr>, Option<Expr>, bool)],
) {
    let ref_params: HashSet<String> = params
        .iter()
        .filter(|(_, _, _, by_ref)| *by_ref)
        .map(|(name, _, _, _)| name.clone())
        .collect();
    if ref_params.is_empty() {
        return;
    }
    let assignments =
        flow_global_assignments_with_active(body, namespace, &ref_params, &ref_params, &ref_params);
    if !assignments.definite.is_empty() {
        target.insert(key.clone(), assignments.definite);
    }
    if !assignments.throw_retained.is_empty() {
        throw_retained_target.insert(key, assignments.throw_retained);
    }
}

/// Computes definite final `new Class()` global assignments across all normal exit paths
/// of one callable, plus globals an early return may leave untouched.
fn flow_global_assignments(
    body: &[Stmt],
    namespace: &str,
    declared: &HashSet<String>,
    invalidated: &HashSet<String>,
) -> FlowAssignments {
    flow_global_assignments_with_active(
        body,
        namespace,
        declared,
        invalidated,
        &HashSet::new(),
    )
}

/// Computes definite normal/throw assignments with an explicit set of globals active at entry.
fn flow_global_assignments_with_active(
    body: &[Stmt],
    namespace: &str,
    declared: &HashSet<String>,
    invalidated: &HashSet<String>,
    active_at_entry: &HashSet<String>,
) -> FlowAssignments {
    flow_global_assignments_with_context(
        body,
        namespace,
        declared,
        invalidated,
        active_at_entry,
        &HashSet::new(),
        &HashSet::new(),
        &HashMap::new(),
        None,
    )
}

/// Computes flow assignments with already-converged always-throw callable facts.
fn flow_global_assignments_with_context(
    body: &[Stmt],
    namespace: &str,
    declared: &HashSet<String>,
    invalidated: &HashSet<String>,
    active_at_entry: &HashSet<String>,
    always_throw_functions: &HashSet<String>,
    always_throw_methods: &HashSet<String>,
    function_global_written: &HashMap<String, HashSet<String>>,
    current_class: Option<&str>,
) -> FlowAssignments {
    let mut state = FlowState {
        active_globals: active_at_entry.clone(),
        ..FlowState::default()
    };
    let mut context = FlowContext {
        always_throw_functions: always_throw_functions.clone(),
        always_throw_methods: always_throw_methods.clone(),
        current_class: current_class.map(str::to_string),
        function_global_written: function_global_written.clone(),
        ..FlowContext::default()
    };
    flow_statements(
        body,
        namespace,
        declared,
        invalidated,
        &mut state,
        &mut context,
    );
    let throw_retained: HashSet<String> = context
        .throws
        .iter()
        .flat_map(|exit| {
            declared
                .iter()
                .filter(|name| !exit.assigned.contains(name.as_str()))
                .cloned()
        })
        .collect();
    let throw_definite = if let Some((first, rest)) = context.throws.split_first() {
        let mut merged = first.clone();
        merged.termination = FlowTermination::Live;
        for exit in rest {
            let mut live = exit.clone();
            live.termination = FlowTermination::Live;
            merged = flow_merge_states(&merged, &live);
        }
        merged
            .values
            .into_iter()
            .filter_map(|(name, class)| class.map(|class| (name, class)))
            .collect()
    } else {
        HashMap::new()
    };
    let has_throws = !context.throws.is_empty();
    let has_exit = context.has_exit;
    let mut exits = context.returns;
    if !state.is_terminated() {
        exits.push(state);
    }
    let always_throws = exits.is_empty() && has_throws && !has_exit;
    let Some((first, rest)) = exits.split_first() else {
        return FlowAssignments {
            throw_definite,
            throw_retained,
            always_throws,
            ..FlowAssignments::default()
        };
    };
    let mut candidate_names: HashSet<String> = declared.iter().cloned().collect();
    for exit in &exits {
        candidate_names.extend(exit.values.keys().cloned());
    }
    let retained = candidate_names
        .into_iter()
        .filter(|name| exits.iter().any(|exit| !exit.written.contains(name)))
        .collect();
    let written = rest.iter().fold(first.written.clone(), |acc, exit| {
        acc.intersection(&exit.written).cloned().collect()
    });
    let mut merged = first.clone();
    merged.termination = FlowTermination::Live;
    for exit in rest {
        let mut live = exit.clone();
        live.termination = FlowTermination::Live;
        merged = flow_merge_states(&merged, &live);
    }
    FlowAssignments {
        definite: merged
            .values
            .into_iter()
            .filter_map(|(name, class)| class.map(|class| (name, class)))
            .collect(),
        throw_definite,
        retained,
        throw_retained,
        always_throws: false,
        written,
    }
}

/// Recomputes every callable's global-flow facts as always-throw call targets converge.
fn compute_flow_metadata(scan: &mut GlobalScan) {
    let mut function_always = HashSet::new();
    let mut method_always = HashSet::new();
    // Opaque calls can mutate every program global any callable writes or the state tracks,
    // including direct `$GLOBALS['literal']` writes not declared through `global`.
    let mut invalidated: HashSet<String> = scan.names.iter().cloned().collect();
    invalidated.extend(scan.writes.iter().cloned());
    for globals in scan
        .function_globals
        .values()
        .chain(scan.method_globals.values())
        .chain(scan.class_method_globals.values())
    {
        invalidated.extend(globals.iter().cloned());
    }
    let mut function_written: HashMap<String, HashSet<String>> = HashMap::new();
    loop {
        let mut function_definite = HashMap::new();
        let mut function_throw = HashMap::new();
        let mut function_retained = HashMap::new();
        let mut next_function_written: HashMap<String, HashSet<String>> = HashMap::new();
        let mut method_definite = HashMap::new();
        let mut method_throw = HashMap::new();
        let mut method_retained = HashMap::new();
        let mut grew = false;
        for snapshot in &scan.flow_bodies {
            let flow = flow_global_assignments_with_context(
                &snapshot.body,
                &snapshot.namespace,
                &snapshot.declared,
                &invalidated,
                &HashSet::new(),
                &function_always,
                &method_always,
                &function_written,
                snapshot.class.as_deref(),
            );
            match &snapshot.kind {
                FlowBodyKind::Function(key) => {
                    if flow.always_throws && function_always.insert(key.clone()) {
                        grew = true;
                    }
                    next_function_written.insert(key.clone(), flow.written.clone());
                    record_flow_assignments(
                        flow,
                        &mut function_definite,
                        &mut function_throw,
                        &mut function_retained,
                        key.clone(),
                    );
                }
                FlowBodyKind::Method(key) => {
                    if flow.always_throws && method_always.insert(key.clone()) {
                        grew = true;
                    }
                    record_flow_assignments(
                        flow,
                        &mut method_definite,
                        &mut method_throw,
                        &mut method_retained,
                        key.clone(),
                    );
                }
            }
        }
        if next_function_written != function_written {
            function_written = next_function_written;
            grew = true;
        }
        scan.function_global_assignments = function_definite;
        scan.function_global_throw_assignments = function_throw;
        scan.function_global_retained = function_retained;
        scan.class_method_global_assignments = method_definite;
        scan.class_method_global_throw_assignments = method_throw;
        scan.class_method_global_retained = method_retained;
        for (owner, traits) in trait_closures_for(scan) {
            let own_methods = scan.class_methods.get(&owner).cloned().unwrap_or_default();
            for trait_key in traits {
                let trait_methods = scan.class_methods.get(&trait_key).cloned().unwrap_or_default();
                for method in trait_methods {
                    if own_methods.contains(&method) {
                        continue;
                    }
                    let trait_entry = class_method_key(&trait_key, &method);
                    if method_always.contains(&trait_entry) {
                        let owner_entry = class_method_key(&owner, &method);
                        if method_always.insert(owner_entry) {
                            grew = true;
                        }
                    }
                }
            }
        }
        for owner in scan.class_methods.keys().cloned().collect::<Vec<_>>() {
            let own_methods = scan.class_methods.get(&owner).cloned().unwrap_or_default();
            let mut resolved: HashSet<String> = own_methods;
            let mut visited: HashSet<String> = HashSet::from([owner.clone()]);
            let mut ancestor = scan.class_parents.get(&owner).cloned();
            while let Some(parent) = ancestor {
                if !visited.insert(parent.clone()) {
                    break;
                }
                let parent_methods = scan.class_methods.get(&parent).cloned().unwrap_or_default();
                for method in parent_methods {
                    if !resolved.insert(method.clone()) {
                        continue;
                    }
                    let parent_entry = class_method_key(&parent, &method);
                    if method_always.contains(&parent_entry) {
                        let owner_entry = class_method_key(&owner, &method);
                        if method_always.insert(owner_entry) {
                            grew = true;
                        }
                    }
                }
                ancestor = scan.class_parents.get(&parent).cloned();
            }
        }
        scan.function_always_throws = function_always.clone();
        scan.method_always_throws = method_always.clone();
        if !grew {
            break;
        }
    }
}

/// Stores one callable's definite and possibly-retained global assignments, omitting empties.
fn record_flow_assignments(
    flow: FlowAssignments,
    definite_target: &mut HashMap<String, HashMap<String, String>>,
    throw_definite_target: &mut HashMap<String, HashMap<String, String>>,
    retained_target: &mut HashMap<String, HashSet<String>>,
    key: String,
) {
    if !flow.definite.is_empty() {
        definite_target.insert(key.clone(), flow.definite);
    }
    if !flow.throw_definite.is_empty() {
        throw_definite_target.insert(key.clone(), flow.throw_definite);
    }
    if !flow.retained.is_empty() {
        retained_target.insert(key, flow.retained);
    }
}

/// Computes the transitive global-storage effects of one closure body against the program's
/// function/method effect tables, so a closure invocation can invalidate its caller receivers.
pub(crate) fn closure_global_effects(
    params: &[(String, Option<crate::parser::ast::TypeExpr>, Option<Expr>, bool)],
    body: &[Stmt],
    namespace: &str,
    function_globals: &HashMap<String, HashSet<String>>,
    function_globals_all: &HashSet<String>,
    method_globals: &HashMap<String, HashSet<String>>,
    method_globals_all: &HashSet<String>,
) -> GlobalEffects {
    let mut scan = GlobalScan {
        current_callable: Some("__closure".to_string()),
        current_namespace: namespace.to_string(),
        ..GlobalScan::default()
    };
    for (_, _, default, _) in params {
        if let Some(default) = default {
            collect_in_expr(default, &mut scan);
        }
    }
    collect_in_body(body, &mut scan);
    let mut effects = GlobalEffects::default();
    if let Some(names) = scan.function_globals.get("__closure") {
        effects.names.extend(names.iter().cloned());
    }
    effects.assignments = flow_global_assignments(
        body,
        &scan.current_namespace,
        &scan.declared_globals,
        &effects.names,
    )
    .definite;
    effects.all |= scan.function_globals_all.contains("__closure");
    if let Some(edges) = scan.call_edges.get("f:__closure") {
        for target in &edges.functions {
            if let Some(names) = function_globals.get(target) {
                effects.names.extend(names.iter().cloned());
            }
            effects.all |= function_globals_all.contains(target);
        }
        for target in &edges.methods {
            if let Some(names) = method_globals.get(target) {
                effects.names.extend(names.iter().cloned());
            }
            effects.all |= method_globals_all.contains(target);
        }
    }
    effects
}

/// Collects user-declared function and method parameter names with by-reference flags for
/// call-site invalidation, including declarations that appear after their call sites.
pub(crate) fn collect_user_callable_parameter_modes(
    statements: &[Stmt],
) -> (
    HashMap<String, CallableParams>,
    HashMap<String, CallableParams>,
) {
    let metadata = collect_user_callable_metadata(statements);
    (metadata.callables, metadata.methods)
}

/// Merges one callable signature into its name-keyed parameter table conservatively by
/// OR-ing by-reference positions and the variadic tail flag across duplicate variants.
fn record_signature_params(
    table: &mut HashMap<String, CallableParams>,
    name: &str,
    params: &[(String, Option<crate::parser::ast::TypeExpr>, Option<Expr>, bool)],
    variadic_by_ref: bool,
) {
    let entry = table.entry(crate::names::php_symbol_key(name)).or_default();
    for (index, (param_name, _, _, by_ref)) in params.iter().enumerate() {
        if entry.0.len() <= index {
            entry.0.push((param_name.clone(), *by_ref));
        } else if *by_ref {
            entry.0[index].1 = true;
        }
    }
    entry.1 |= variadic_by_ref;
}

/// Returns the `global` names of one function-like body whose binding is conditional or
/// delayed past the leading unconditional declarations.
pub(crate) fn collect_conditional_global_names(statements: &[Stmt]) -> HashSet<String> {
    let mut all = HashSet::new();
    collect_own_scope_globals(statements, &mut all);
    let mut leading = HashSet::new();
    for statement in statements {
        if let StmtKind::Global { vars } = &statement.kind {
            leading.extend(vars.iter().cloned());
        } else {
            break;
        }
    }
    all.retain(|name| !leading.contains(name));
    all
}

/// Collects literal `$GLOBALS['name']` targets unset inside one callable body's own scope.
///
/// Existing bound locals retain their value after `unset($GLOBALS['name'])`, so a leading
/// unconditional `global $name` needs dynamic ref-cell binding when the body unsets it.
pub(crate) fn collect_unset_global_names(statements: &[Stmt]) -> HashSet<String> {
    let mut names = HashSet::new();
    walk_unset_global_stmts(statements, &mut names);
    names
}

/// Walks one statement list for literal `unset($GLOBALS['name'])` targets without entering
/// nested callable bodies.
fn walk_unset_global_stmts(statements: &[Stmt], names: &mut HashSet<String>) {
    for statement in statements {
        walk_unset_global_stmt(statement, names);
    }
}

/// Records unset global targets in one statement and recurses into same-scope bodies.
fn walk_unset_global_stmt(statement: &Stmt, names: &mut HashSet<String>) {
    match &statement.kind {
        StmtKind::Echo(expr)
        | StmtKind::Throw(expr)
        | StmtKind::ExprStmt(expr)
        | StmtKind::Return(Some(expr))
        | StmtKind::Include { path: expr, .. }
        | StmtKind::ConstDecl { value: expr, .. }
        | StmtKind::ArrayPush { value: expr, .. }
        | StmtKind::StaticVar { init: expr, .. }
        | StmtKind::ListUnpack { value: expr, .. }
        | StmtKind::Assign { value: expr, .. }
        | StmtKind::TypedAssign { value: expr, .. } => walk_unset_global_expr(expr, names),
        StmtKind::RefAssign { source, .. } => walk_unset_global_expr(source, names),
        StmtKind::ArrayAssign { index, value, .. } => {
            walk_unset_global_expr(index, names);
            walk_unset_global_expr(value, names);
        }
        StmtKind::NestedArrayAssign { target, value } => {
            walk_unset_global_expr(target, names);
            walk_unset_global_expr(value, names);
        }
        StmtKind::PropertyAssign { object, value, .. }
        | StmtKind::PropertyArrayPush { object, value, .. } => {
            walk_unset_global_expr(object, names);
            walk_unset_global_expr(value, names);
        }
        StmtKind::PropertyArrayAssign { object, index, value, .. } => {
            walk_unset_global_expr(object, names);
            walk_unset_global_expr(index, names);
            walk_unset_global_expr(value, names);
        }
        StmtKind::StaticPropertyAssign { value, .. }
        | StmtKind::StaticPropertyArrayPush { value, .. } => {
            walk_unset_global_expr(value, names);
        }
        StmtKind::StaticPropertyArrayAssign { index, value, .. } => {
            walk_unset_global_expr(index, names);
            walk_unset_global_expr(value, names);
        }
        StmtKind::If { condition, then_body, elseif_clauses, else_body } => {
            walk_unset_global_expr(condition, names);
            walk_unset_global_stmts(then_body, names);
            for (condition, body) in elseif_clauses {
                walk_unset_global_expr(condition, names);
                walk_unset_global_stmts(body, names);
            }
            if let Some(body) = else_body {
                walk_unset_global_stmts(body, names);
            }
        }
        StmtKind::IfDef { then_body, else_body, .. } => {
            walk_unset_global_stmts(then_body, names);
            if let Some(body) = else_body {
                walk_unset_global_stmts(body, names);
            }
        }
        StmtKind::While { condition, body } | StmtKind::DoWhile { body, condition } => {
            walk_unset_global_expr(condition, names);
            walk_unset_global_stmts(body, names);
        }
        StmtKind::For { init, condition, update, body } => {
            if let Some(init) = init {
                walk_unset_global_stmt(init, names);
            }
            if let Some(condition) = condition {
                walk_unset_global_expr(condition, names);
            }
            if let Some(update) = update {
                walk_unset_global_stmt(update, names);
            }
            walk_unset_global_stmts(body, names);
        }
        StmtKind::Foreach { array, body, .. } => {
            walk_unset_global_expr(array, names);
            walk_unset_global_stmts(body, names);
        }
        StmtKind::Switch { subject, cases, default, .. } => {
            walk_unset_global_expr(subject, names);
            for (labels, body) in cases {
                for label in labels {
                    walk_unset_global_expr(label, names);
                }
                walk_unset_global_stmts(body, names);
            }
            if let Some(body) = default {
                walk_unset_global_stmts(body, names);
            }
        }
        StmtKind::Try { try_body, catches, finally_body } => {
            walk_unset_global_stmts(try_body, names);
            for catch in catches {
                walk_unset_global_stmts(&catch.body, names);
            }
            if let Some(body) = finally_body {
                walk_unset_global_stmts(body, names);
            }
        }
        StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. }
        | StmtKind::Synthetic(body) => walk_unset_global_stmts(body, names),
        _ => {}
    }
}

/// Records literal unset global targets in one expression without entering closure bodies.
fn walk_unset_global_expr(expr: &Expr, names: &mut HashSet<String>) {
    match &expr.kind {
        ExprKind::FunctionCall { name, args } => {
            if crate::names::php_symbol_key(name.as_str().trim_start_matches('\\')) == "unset" {
                for arg in args {
                    if let Some(target) = unset_globals_literal(arg) {
                        names.insert(target.to_string());
                    }
                }
            }
            for arg in args {
                walk_unset_global_expr(arg, names);
            }
        }
        ExprKind::Closure { .. } => {}
        ExprKind::Runtime(runtime) => {
            for value in runtime.exprs() {
                walk_unset_global_expr(value, names);
            }
        }
        ExprKind::Reference(inner) | ExprKind::Negate(inner) | ExprKind::Not(inner)
        | ExprKind::BitNot(inner) | ExprKind::Throw(inner) | ExprKind::ErrorSuppress(inner)
        | ExprKind::Print(inner) | ExprKind::Cast { expr: inner, .. }
        | ExprKind::PtrCast { expr: inner, .. } | ExprKind::NamedArg { value: inner, .. }
        | ExprKind::IncludeValue { path: inner, .. } | ExprKind::Spread(inner)
        | ExprKind::Clone(inner) | ExprKind::PropertyAccess { object: inner, .. }
        | ExprKind::NullsafePropertyAccess { object: inner, .. }
        | ExprKind::ObjectClassName { object: inner }
        | ExprKind::BufferNew { len: inner, .. } | ExprKind::YieldFrom(inner) => {
            walk_unset_global_expr(inner, names)
        }
        ExprKind::BinaryOp { left, right, .. } => {
            walk_unset_global_expr(left, names);
            walk_unset_global_expr(right, names);
        }
        ExprKind::InstanceOf { value, target } => {
            walk_unset_global_expr(value, names);
            if let crate::parser::ast::InstanceOfTarget::Expr(target) = target {
                walk_unset_global_expr(target, names);
            }
        }
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default } => {
            walk_unset_global_expr(value, names);
            walk_unset_global_expr(default, names);
        }
        ExprKind::Pipe { value, callable } => {
            walk_unset_global_expr(value, names);
            walk_unset_global_expr(callable, names);
        }
        ExprKind::Assignment { target, value, result_target, prelude, .. } => {
            walk_unset_global_stmts(prelude, names);
            walk_unset_global_expr(target, names);
            walk_unset_global_expr(value, names);
            if let Some(result_target) = result_target {
                walk_unset_global_expr(result_target, names);
            }
        }
        ExprKind::ArrayLiteral(args) => {
            for arg in args {
                walk_unset_global_expr(arg, names);
            }
        }
        ExprKind::ArrayLiteralAssoc(entries) => {
            for (key, value) in entries {
                walk_unset_global_expr(key, names);
                walk_unset_global_expr(value, names);
            }
        }
        ExprKind::ArrayLiteralMixed(entries) => {
            for entry in entries {
                for operand in entry.exprs() {
                    walk_unset_global_expr(operand, names);
                }
            }
        }
        ExprKind::NewObject { args, .. }
        | ExprKind::NewGeneric { args, .. }
        | ExprKind::StaticMethodCall { args, .. }
        | ExprKind::NewScopedObject { args, .. }
        | ExprKind::ClosureCall { args, .. } => {
            for arg in args {
                walk_unset_global_expr(arg, names);
            }
            if let ExprKind::StaticMethodCall { receiver, .. } = &expr.kind {
                if let crate::parser::ast::StaticReceiver::Dynamic(expr) = receiver {
                    walk_unset_global_expr(expr, names);
                }
            }
        }
        ExprKind::Match { subject, arms, default } => {
            walk_unset_global_expr(subject, names);
            for (patterns, value) in arms {
                for pattern in patterns {
                    walk_unset_global_expr(pattern, names);
                }
                walk_unset_global_expr(value, names);
            }
            if let Some(default) = default {
                walk_unset_global_expr(default, names);
            }
        }
        ExprKind::ArrayAccess { array, index } => {
            walk_unset_global_expr(array, names);
            walk_unset_global_expr(index, names);
        }
        ExprKind::Ternary { condition, then_expr, else_expr } => {
            walk_unset_global_expr(condition, names);
            walk_unset_global_expr(then_expr, names);
            walk_unset_global_expr(else_expr, names);
        }
        ExprKind::ExprCall { callee, args } => {
            walk_unset_global_expr(callee, names);
            for arg in args {
                walk_unset_global_expr(arg, names);
            }
        }
        ExprKind::NewDynamic { name_expr, args }
        | ExprKind::NewDynamicObject { class_name: name_expr, args, .. }
        | ExprKind::MethodCall { object: name_expr, args, .. }
        | ExprKind::NullsafeMethodCall { object: name_expr, args, .. } => {
            walk_unset_global_expr(name_expr, names);
            for arg in args {
                walk_unset_global_expr(arg, names);
            }
        }
        ExprKind::NullsafeDynamicMethodCall { object, method, args } => {
            walk_unset_global_expr(object, names);
            walk_unset_global_expr(method, names);
            for arg in args {
                walk_unset_global_expr(arg, names);
            }
        }
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            walk_unset_global_expr(object, names);
            walk_unset_global_expr(property, names);
        }
        ExprKind::StaticPropertyAccess { receiver, .. }
        | ExprKind::ScopedConstantAccess { receiver, .. }
        | ExprKind::ClassConstant { receiver } => {
            if let crate::parser::ast::StaticReceiver::Dynamic(expr) = receiver {
                walk_unset_global_expr(expr, names);
            }
        }
        ExprKind::FirstClassCallable(target) => match target {
            crate::parser::ast::CallableTarget::Function(_) => {}
            crate::parser::ast::CallableTarget::StaticMethod { receiver, .. } => {
                if let crate::parser::ast::StaticReceiver::Dynamic(expr) = receiver {
                    walk_unset_global_expr(expr, names);
                }
            }
            crate::parser::ast::CallableTarget::Method { object, .. } => {
                walk_unset_global_expr(object, names)
            }
        },
        ExprKind::Yield { key, value } => {
            if let Some(key) = key {
                walk_unset_global_expr(key, names);
            }
            if let Some(value) = value {
                walk_unset_global_expr(value, names);
            }
        }
        ExprKind::StringLiteral(_) | ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_)
        | ExprKind::Variable(_) | ExprKind::BoolLiteral(_) | ExprKind::Null
        | ExprKind::ConstRef(_) | ExprKind::PreIncrement(_) | ExprKind::PostIncrement(_)
        | ExprKind::PreDecrement(_) | ExprKind::PostDecrement(_) | ExprKind::This
        | ExprKind::MagicConstant(_) => {}
    }
}

/// Returns the literal key of an `unset($GLOBALS['name'])` argument.
fn unset_globals_literal(arg: &Expr) -> Option<&str> {
    let ExprKind::ArrayAccess { array, index } = &arg.kind else { return None; };
    if !matches!(&array.kind, ExprKind::Variable(root) if root == "GLOBALS") {
        return None;
    }
    let ExprKind::StringLiteral(name) = &index.kind else { return None; };
    Some(name.as_str())
}

/// Collects local names that become by-reference-bound in one callable body's own scope.
///
/// Conditional/delayed `global` preparation cannot safely share a local with a later
/// reference alias (or by-ref foreach binding), so lowering refuses those names.
pub(crate) fn collect_by_reference_bound_names(statements: &[Stmt]) -> HashSet<String> {
    let mut names = HashSet::new();
    collect_by_ref_in_body(statements, &mut names);
    names
}

/// Recurses through one statement list's own-scope by-reference bindings.
fn collect_by_ref_in_body(statements: &[Stmt], names: &mut HashSet<String>) {
    for statement in statements {
        collect_by_ref_in_stmt(statement, names);
    }
}

/// Records by-reference bindings in one statement without entering nested callables.
fn collect_by_ref_in_stmt(statement: &Stmt, names: &mut HashSet<String>) {
    collect_by_ref_in_stmt_expressions(statement, names);
    match &statement.kind {
        StmtKind::RefAssign { target, source } => {
            names.insert(target.clone());
            if let ExprKind::Variable(source) = &source.kind {
                names.insert(source.clone());
            }
        }
        StmtKind::Foreach {
            value_var,
            value_by_ref,
            body,
            ..
        } => {
            if *value_by_ref {
                names.insert(value_var.clone());
            }
            collect_by_ref_in_body(body, names);
        }
        StmtKind::If {
            then_body,
            elseif_clauses,
            else_body,
            ..
        } => {
            collect_by_ref_in_body(then_body, names);
            for (_, body) in elseif_clauses {
                collect_by_ref_in_body(body, names);
            }
            if let Some(body) = else_body {
                collect_by_ref_in_body(body, names);
            }
        }
        StmtKind::IfDef { then_body, else_body, .. } => {
            collect_by_ref_in_body(then_body, names);
            if let Some(body) = else_body {
                collect_by_ref_in_body(body, names);
            }
        }
        StmtKind::While { body, .. } | StmtKind::DoWhile { body, .. } => {
            collect_by_ref_in_body(body, names);
        }
        StmtKind::For { init, update, body, .. } => {
            if let Some(init) = init {
                collect_by_ref_in_stmt(init, names);
            }
            if let Some(update) = update {
                collect_by_ref_in_stmt(update, names);
            }
            collect_by_ref_in_body(body, names);
        }
        StmtKind::Switch { cases, default, .. } => {
            for (_, body) in cases {
                collect_by_ref_in_body(body, names);
            }
            if let Some(body) = default {
                collect_by_ref_in_body(body, names);
            }
        }
        StmtKind::Try { try_body, catches, finally_body } => {
            collect_by_ref_in_body(try_body, names);
            for catch in catches {
                collect_by_ref_in_body(&catch.body, names);
            }
            if let Some(body) = finally_body {
                collect_by_ref_in_body(body, names);
            }
        }
        StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. }
        | StmtKind::Synthetic(body) => collect_by_ref_in_body(body, names),
        _ => {}
    }
}

/// Scans one statement's expressions for closures that capture outer names by reference.
fn collect_by_ref_in_stmt_expressions(statement: &Stmt, names: &mut HashSet<String>) {
    match &statement.kind {
        StmtKind::Echo(expr)
        | StmtKind::Throw(expr)
        | StmtKind::ExprStmt(expr)
        | StmtKind::Return(Some(expr))
        | StmtKind::Include { path: expr, .. }
        | StmtKind::ConstDecl { value: expr, .. }
        | StmtKind::ArrayPush { value: expr, .. }
        | StmtKind::StaticVar { init: expr, .. }
        | StmtKind::ListUnpack { value: expr, .. }
        | StmtKind::Assign { value: expr, .. }
        | StmtKind::TypedAssign { value: expr, .. } => {
            collect_by_ref_in_expr(expr, names)
        }
        StmtKind::RefAssign { source, .. } => collect_by_ref_in_expr(source, names),
        StmtKind::If { condition, elseif_clauses, .. } => {
            collect_by_ref_in_expr(condition, names);
            for (condition, _) in elseif_clauses {
                collect_by_ref_in_expr(condition, names);
            }
        }
        StmtKind::While { condition, .. } | StmtKind::DoWhile { condition, .. } => {
            collect_by_ref_in_expr(condition, names)
        }
        StmtKind::For { condition, .. } => {
            if let Some(condition) = condition {
                collect_by_ref_in_expr(condition, names);
            }
        }
        StmtKind::Switch { subject, cases, .. } => {
            collect_by_ref_in_expr(subject, names);
            for (labels, _) in cases {
                for label in labels {
                    collect_by_ref_in_expr(label, names);
                }
            }
        }
        StmtKind::Foreach { array, .. } => collect_by_ref_in_expr(array, names),
        StmtKind::ArrayAssign { index, value, .. } => {
            collect_by_ref_in_expr(index, names);
            collect_by_ref_in_expr(value, names);
        }
        StmtKind::StaticPropertyArrayAssign { receiver, index, value, .. } => {
            collect_by_ref_in_static_receiver(receiver, names);
            collect_by_ref_in_expr(index, names);
            collect_by_ref_in_expr(value, names);
        }
        StmtKind::NestedArrayAssign { target, value } => {
            collect_by_ref_in_expr(target, names);
            collect_by_ref_in_expr(value, names);
        }
        StmtKind::PropertyAssign { object, value, .. }
        | StmtKind::PropertyArrayPush { object, value, .. } => {
            collect_by_ref_in_expr(object, names);
            collect_by_ref_in_expr(value, names);
        }
        StmtKind::PropertyArrayAssign { object, index, value, .. } => {
            collect_by_ref_in_expr(object, names);
            collect_by_ref_in_expr(index, names);
            collect_by_ref_in_expr(value, names);
        }
        StmtKind::StaticPropertyArrayPush { receiver, value, .. }
        | StmtKind::StaticPropertyAssign { receiver, value, .. } => {
            collect_by_ref_in_static_receiver(receiver, names);
            collect_by_ref_in_expr(value, names);
        }
        _ => {}
    }
}

/// Scans a static receiver's dynamic expression for by-reference closure captures.
fn collect_by_ref_in_static_receiver(
    receiver: &crate::parser::ast::StaticReceiver,
    names: &mut HashSet<String>,
) {
    if let crate::parser::ast::StaticReceiver::Dynamic(expr) = receiver {
        collect_by_ref_in_expr(expr, names);
    }
}

/// Scans one expression for closures whose `capture_refs` alias an enclosing local by reference.
///
/// Closure bodies are separate scopes and are not entered; only the capture list belongs to the
/// enclosing callable's local binding set.
fn collect_by_ref_in_expr(expr: &Expr, names: &mut HashSet<String>) {
    match &expr.kind {
        ExprKind::Closure { capture_refs, .. } => {
            names.extend(capture_refs.iter().cloned());
        }
        ExprKind::Runtime(runtime) => {
            for value in runtime.exprs() {
                collect_by_ref_in_expr(value, names);
            }
        }
        ExprKind::Reference(inner) | ExprKind::Negate(inner) | ExprKind::Not(inner)
        | ExprKind::BitNot(inner) | ExprKind::Throw(inner) | ExprKind::ErrorSuppress(inner)
        | ExprKind::Print(inner) | ExprKind::Cast { expr: inner, .. }
        | ExprKind::PtrCast { expr: inner, .. } | ExprKind::NamedArg { value: inner, .. }
        | ExprKind::IncludeValue { path: inner, .. } | ExprKind::Spread(inner)
        | ExprKind::Clone(inner) | ExprKind::PropertyAccess { object: inner, .. }
        | ExprKind::NullsafePropertyAccess { object: inner, .. }
        | ExprKind::ObjectClassName { object: inner }
        | ExprKind::BufferNew { len: inner, .. } | ExprKind::YieldFrom(inner) => {
            collect_by_ref_in_expr(inner, names)
        }
        ExprKind::BinaryOp { left, right, .. } => {
            collect_by_ref_in_expr(left, names);
            collect_by_ref_in_expr(right, names);
        }
        ExprKind::InstanceOf { value, target } => {
            collect_by_ref_in_expr(value, names);
            if let crate::parser::ast::InstanceOfTarget::Expr(target) = target {
                collect_by_ref_in_expr(target, names);
            }
        }
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default } => {
            collect_by_ref_in_expr(value, names);
            collect_by_ref_in_expr(default, names);
        }
        ExprKind::Pipe { value, callable } => {
            collect_by_ref_in_expr(value, names);
            collect_by_ref_in_expr(callable, names);
        }
        ExprKind::Assignment { target, value, result_target, prelude, .. } => {
            collect_by_ref_in_body(prelude, names);
            collect_by_ref_in_expr(target, names);
            collect_by_ref_in_expr(value, names);
            if let Some(result_target) = result_target {
                collect_by_ref_in_expr(result_target, names);
            }
        }
        ExprKind::FunctionCall { args, .. }
        | ExprKind::ArrayLiteral(args)
        | ExprKind::NewObject { args, .. }
        | ExprKind::NewGeneric { args, .. }
        | ExprKind::StaticMethodCall { args, .. }
        | ExprKind::NewScopedObject { args, .. }
        | ExprKind::ClosureCall { args, .. } => {
            for arg in args {
                collect_by_ref_in_expr(arg, names);
            }
            if let ExprKind::StaticMethodCall { receiver, .. } = &expr.kind {
                collect_by_ref_in_static_receiver(receiver, names);
            }
        }
        ExprKind::ArrayLiteralAssoc(entries) => {
            for (key, value) in entries {
                collect_by_ref_in_expr(key, names);
                collect_by_ref_in_expr(value, names);
            }
        }
        ExprKind::ArrayLiteralMixed(entries) => {
            for entry in entries {
                for operand in entry.exprs() {
                    collect_by_ref_in_expr(operand, names);
                }
            }
        }
        ExprKind::Match { subject, arms, default } => {
            collect_by_ref_in_expr(subject, names);
            for (patterns, value) in arms {
                for pattern in patterns {
                    collect_by_ref_in_expr(pattern, names);
                }
                collect_by_ref_in_expr(value, names);
            }
            if let Some(default) = default {
                collect_by_ref_in_expr(default, names);
            }
        }
        ExprKind::ArrayAccess { array, index } => {
            collect_by_ref_in_expr(array, names);
            collect_by_ref_in_expr(index, names);
        }
        ExprKind::Ternary { condition, then_expr, else_expr } => {
            collect_by_ref_in_expr(condition, names);
            collect_by_ref_in_expr(then_expr, names);
            collect_by_ref_in_expr(else_expr, names);
        }
        ExprKind::ExprCall { callee, args } => {
            collect_by_ref_in_expr(callee, names);
            for arg in args {
                collect_by_ref_in_expr(arg, names);
            }
        }
        ExprKind::NewDynamic { name_expr, args }
        | ExprKind::NewDynamicObject { class_name: name_expr, args, .. }
        | ExprKind::MethodCall { object: name_expr, args, .. }
        | ExprKind::NullsafeMethodCall { object: name_expr, args, .. } => {
            collect_by_ref_in_expr(name_expr, names);
            for arg in args {
                collect_by_ref_in_expr(arg, names);
            }
        }
        ExprKind::NullsafeDynamicMethodCall { object, method, args } => {
            collect_by_ref_in_expr(object, names);
            collect_by_ref_in_expr(method, names);
            for arg in args {
                collect_by_ref_in_expr(arg, names);
            }
        }
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            collect_by_ref_in_expr(object, names);
            collect_by_ref_in_expr(property, names);
        }
        ExprKind::StaticPropertyAccess { receiver, .. }
        | ExprKind::ScopedConstantAccess { receiver, .. }
        | ExprKind::ClassConstant { receiver } => {
            collect_by_ref_in_static_receiver(receiver, names)
        }
        ExprKind::FirstClassCallable(target) => match target {
            crate::parser::ast::CallableTarget::Function(_) => {}
            crate::parser::ast::CallableTarget::StaticMethod { receiver, .. } => {
                collect_by_ref_in_static_receiver(receiver, names)
            }
            crate::parser::ast::CallableTarget::Method { object, .. } => {
                collect_by_ref_in_expr(object, names)
            }
        },
        ExprKind::Yield { key, value } => {
            if let Some(key) = key {
                collect_by_ref_in_expr(key, names);
            }
            if let Some(value) = value {
                collect_by_ref_in_expr(value, names);
            }
        }
        ExprKind::StringLiteral(_) | ExprKind::IntLiteral(_) | ExprKind::FloatLiteral(_)
        | ExprKind::Variable(_) | ExprKind::BoolLiteral(_) | ExprKind::Null
        | ExprKind::ConstRef(_) | ExprKind::PreIncrement(_) | ExprKind::PostIncrement(_)
        | ExprKind::PreDecrement(_) | ExprKind::PostDecrement(_) | ExprKind::This
        | ExprKind::MagicConstant(_) => {}
    }
}

/// Walks one function-like body's own statement tree, skipping nested function-like scopes.
fn collect_own_scope_globals(statements: &[Stmt], names: &mut HashSet<String>) {
    for statement in statements {
        collect_own_scope_global_stmt(statement, names);
    }
}

/// Records `global` declarations inside one statement without entering nested callable bodies.
fn collect_own_scope_global_stmt(statement: &Stmt, names: &mut HashSet<String>) {
    match &statement.kind {
        StmtKind::Global { vars } => names.extend(vars.iter().cloned()),
        StmtKind::If {
            then_body,
            elseif_clauses,
            else_body,
            ..
        } => {
            collect_own_scope_globals(then_body, names);
            for (_, body) in elseif_clauses {
                collect_own_scope_globals(body, names);
            }
            if let Some(body) = else_body {
                collect_own_scope_globals(body, names);
            }
        }
        StmtKind::IfDef {
            then_body,
            else_body,
            ..
        } => {
            collect_own_scope_globals(then_body, names);
            if let Some(body) = else_body {
                collect_own_scope_globals(body, names);
            }
        }
        StmtKind::While { body, .. }
        | StmtKind::DoWhile { body, .. }
        | StmtKind::Foreach { body, .. } => collect_own_scope_globals(body, names),
        StmtKind::For {
            init,
            update,
            body,
            ..
        } => {
            if let Some(init) = init {
                collect_own_scope_global_stmt(init, names);
            }
            if let Some(update) = update {
                collect_own_scope_global_stmt(update, names);
            }
            collect_own_scope_globals(body, names);
        }
        StmtKind::Switch { cases, default, .. } => {
            for (_, body) in cases {
                collect_own_scope_globals(body, names);
            }
            if let Some(body) = default {
                collect_own_scope_globals(body, names);
            }
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            collect_own_scope_globals(try_body, names);
            for catch in catches {
                collect_own_scope_globals(&catch.body, names);
            }
            if let Some(body) = finally_body {
                collect_own_scope_globals(body, names);
            }
        }
        StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. }
        | StmtKind::Synthetic(body) => collect_own_scope_globals(body, names),
        _ => {}
    }
}

/// Collects the PHP variable names that any function-like body in `statements` declares `global`.
///
/// The one set both EIR lowering and the checker's `unset`-kill veto read. A closure literal, an
/// assignment prelude and an enum method count like any named function — see the module preamble
/// for why the expression descent is part of the contract.
pub(crate) fn collect_global_var_names(statements: &[Stmt]) -> HashSet<String> {
    let mut scan = GlobalScan::default();
    collect_in_body(statements, &mut scan);
    scan.names
}

/// Collects the literal names assigned through `$GLOBALS['name']` anywhere in `statements`.
///
/// The write set lets lowering distinguish a global that some body created from a name only
/// read through `$GLOBALS` (which must keep PHP's undefined-key warning when no storage exists).
pub(crate) fn collect_global_write_names(statements: &[Stmt]) -> HashSet<String> {
    let mut scan = GlobalScan::default();
    collect_in_body(statements, &mut scan);
    scan.writes
}

/// Returns the first `$GLOBALS[...]` access whose key is not a string literal.
///
/// Program globals live in compile-time-named symbols, so a runtime key cannot address them.
/// Lowering refuses the program instead of reading or writing a detached `$GLOBALS` projection.
pub(crate) fn find_dynamic_globals_key(statements: &[Stmt]) -> Option<Span> {
    let mut scan = GlobalScan::default();
    collect_in_body(statements, &mut scan);
    scan.dynamic_key
}

/// Records one class-like method's by-ref signature and declaring-class method name.
fn record_class_method_signature(
    scan: &mut GlobalScan,
    owner: &str,
    method_name: &str,
    params: &[(String, Option<crate::parser::ast::TypeExpr>, Option<Expr>, bool)],
    variadic_by_ref: bool,
) {
    let method = crate::names::php_symbol_key(method_name);
    scan.class_methods
        .entry(owner.to_string())
        .or_default()
        .insert(method.clone());
    scan.own_class_methods
        .entry(owner.to_string())
        .or_default()
        .insert(method);
    record_signature_params(&mut scan.methods, method_name, params, variadic_by_ref);
    let key = class_method_key(owner, method_name);
    record_signature_params(&mut scan.class_method_params, &key, params, variadic_by_ref);
}

/// Scans one alternative branch body; closure overwrites there union with earlier bindings.
fn collect_in_branch_body(statements: &[Stmt], scan: &mut GlobalScan) {
    scan.branch_depth += 1;
    collect_in_body(statements, scan);
    scan.branch_depth -= 1;
}

/// Recursively scans statement bodies for `global` declarations.
fn collect_in_body(statements: &[Stmt], scan: &mut GlobalScan) {
    for stmt in statements {
        collect_in_stmt(stmt, scan);
    }
}

/// Scans one statement, every statement body nested inside it, and every expression it holds.
///
/// Exhaustive on `StmtKind`: a new statement that can carry a body or an expression has to be
/// classified here rather than defaulting to "declares nothing".
fn collect_in_stmt(stmt: &Stmt, scan: &mut GlobalScan) {
    match &stmt.kind {
        StmtKind::Global { vars } => {
            scan.names.extend(vars.iter().cloned());
            if scan.current_callable.is_some() || scan.current_method.is_some() {
                scan.declared_globals.extend(vars.iter().cloned());
            }
        }
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => {
            collect_in_expr(condition, scan);
            let incoming = scan.declared_globals.clone();
            let mut merged = incoming.clone();
            collect_in_branch_body(then_body, scan);
            merged.extend(scan.declared_globals.iter().cloned());
            for (condition, body) in elseif_clauses {
                scan.declared_globals = incoming.clone();
                collect_in_expr(condition, scan);
                collect_in_branch_body(body, scan);
                merged.extend(scan.declared_globals.iter().cloned());
            }
            scan.declared_globals = incoming.clone();
            if let Some(body) = else_body {
                collect_in_branch_body(body, scan);
                merged.extend(scan.declared_globals.iter().cloned());
            }
            scan.declared_globals = merged;
        }
        StmtKind::IfDef {
            then_body,
            else_body,
            ..
        } => {
            let incoming = scan.declared_globals.clone();
            let mut merged = incoming.clone();
            collect_in_branch_body(then_body, scan);
            merged.extend(scan.declared_globals.iter().cloned());
            scan.declared_globals = incoming.clone();
            if let Some(body) = else_body {
                collect_in_branch_body(body, scan);
                merged.extend(scan.declared_globals.iter().cloned());
            }
            scan.declared_globals = merged;
        }
        StmtKind::While { condition, body } => {
            collect_in_expr(condition, scan);
            let incoming = scan.declared_globals.clone();
            collect_in_branch_body(body, scan);
            let mut merged = incoming;
            merged.extend(scan.declared_globals.iter().cloned());
            scan.declared_globals = merged;
            collect_in_expr(condition, scan);
        }
        StmtKind::DoWhile { body, condition } => {
            let incoming = scan.declared_globals.clone();
            collect_in_branch_body(body, scan);
            let mut merged = incoming;
            merged.extend(scan.declared_globals.iter().cloned());
            scan.declared_globals = merged;
            collect_in_expr(condition, scan);
        }
        StmtKind::FunctionDecl {
            name,
            params,
            variadic_by_ref,
            body,
            ..
        } => {
            record_signature_params(
                &mut scan.callables,
                name,
                params,
                *variadic_by_ref,
            );
            let key = crate::names::php_symbol_key(name);
            let previous = scan.current_callable.replace(key.clone());
            let previous_owner = scan.current_method_owner.take();
            let previous_method = scan.current_method.take();
            let previous_globals = std::mem::take(&mut scan.declared_globals);
            let previous_aliases = std::mem::take(&mut scan.global_aliases);
            let previous_bindings = std::mem::take(&mut scan.closure_bindings);
            let previous_branch_depth = std::mem::replace(&mut scan.branch_depth, 0);
            for (_, _, default, _) in params {
                if let Some(default) = default {
                    collect_in_expr(default, scan);
                }
            }
            collect_in_body(body, scan);
            scan.flow_bodies.push(FlowBodySnapshot {
                kind: FlowBodyKind::Function(key.clone()),
                class: None,
                body: body.clone(),
                namespace: scan.current_namespace.clone(),
                declared: scan.declared_globals.clone(),
            });
            record_ref_assignments(
                &mut scan.function_ref_assignments,
                &mut scan.function_ref_throw_retained,
                key,
                body,
                &scan.current_namespace,
                params,
            );
            scan.current_callable = previous;
            scan.current_method_owner = previous_owner;
            scan.current_method = previous_method;
            scan.declared_globals = previous_globals;
            scan.global_aliases = previous_aliases;
            scan.closure_bindings = previous_bindings;
            scan.branch_depth = previous_branch_depth;
        }
        StmtKind::NamespaceBlock { name, body } => {
            let outer = std::mem::replace(
                &mut scan.current_namespace,
                name.as_ref()
                    .map(|name| name.as_canonical())
                    .unwrap_or_default(),
            );
            collect_in_body(body, scan);
            scan.current_namespace = outer;
        }
        StmtKind::IncludeOnceGuard { body, .. }
        | StmtKind::Synthetic(body) => {
            collect_in_body(body, scan);
        }
        StmtKind::For {
            init,
            condition,
            update,
            body,
        } => {
            if let Some(init) = init {
                collect_in_stmt(init, scan);
            }
            let incoming = scan.declared_globals.clone();
            if let Some(condition) = condition {
                collect_in_expr(condition, scan);
            }
            collect_in_branch_body(body, scan);
            if let Some(update) = update {
                collect_in_stmt(update, scan);
            }
            let mut merged = incoming;
            merged.extend(scan.declared_globals.iter().cloned());
            scan.declared_globals = merged;
            if let Some(condition) = condition {
                collect_in_expr(condition, scan);
            }
        }
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => {
            collect_in_expr(subject, scan);
            let incoming = scan.declared_globals.clone();
            let mut merged = incoming.clone();
            for (labels, body) in cases {
                for label in labels {
                    collect_in_expr(label, scan);
                }
                scan.declared_globals = incoming.clone();
                collect_in_branch_body(body, scan);
                merged.extend(scan.declared_globals.iter().cloned());
            }
            scan.declared_globals = incoming;
            if let Some(body) = default {
                collect_in_branch_body(body, scan);
                merged.extend(scan.declared_globals.iter().cloned());
            }
            scan.declared_globals = merged;
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            let incoming = scan.declared_globals.clone();
            collect_in_branch_body(try_body, scan);
            let try_state = scan.declared_globals.clone();
            let mut merged = try_state.clone();
            for catch in catches {
                scan.declared_globals = try_state.clone();
                if let Some(variable) = catch.variable.as_deref() {
                    scan.record_global_write(variable);
                }
                collect_in_branch_body(&catch.body, scan);
                merged.extend(scan.declared_globals.iter().cloned());
            }
            scan.declared_globals = incoming;
            scan.declared_globals.extend(merged.iter().cloned());
            if let Some(body) = finally_body {
                collect_in_branch_body(body, scan);
            }
        }
        // Method bodies are function-like bodies. Enum methods included: they run like class
        // methods and reach program storage the same way.
        StmtKind::ClassDecl {
            name,
            extends,
            trait_uses,
            properties,
            constants,
            methods,
            ..
        } => {
            let class_key = declared_class_key(&scan.current_namespace, name);
            scan.declared_classes.insert(class_key.clone());
            if methods.iter().any(|method| method.name.eq_ignore_ascii_case("__construct")) {
                scan.class_constructors.insert(class_key.clone());
            }
            for trait_use in trait_uses {
                for trait_name in &trait_use.trait_names {
                    let trait_key = class_name_key(&scan.current_namespace, trait_name);
                    let users = scan.trait_users.entry(trait_key.clone()).or_default();
                    if !users.contains(&class_key) {
                        users.push(class_key.clone());
                    }
                    let traits = scan.class_traits.entry(class_key.clone()).or_default();
                    if !traits.contains(&trait_key) {
                        traits.push(trait_key);
                    }
                }
            }
            if let Some(parent) = extends {
                scan.class_parents.insert(
                    class_key.clone(),
                    class_name_key(&scan.current_namespace, parent),
                );
            }
            for property in properties {
                if let Some(default) = &property.default {
                    collect_in_expr(default, scan);
                }
            }
            for constant in constants {
                collect_in_expr(&constant.value, scan);
            }
            for method in methods {
                record_class_method_signature(
                    scan,
                    &class_key,
                    &method.name,
                    &method.params,
                    method.variadic_by_ref,
                );
                let previous = scan.current_callable.take();
                let previous_owner = scan.current_method_owner.replace(class_key.clone());
                let previous_method = scan
                    .current_method
                    .replace(crate::names::php_symbol_key(&method.name));
                let previous_globals = std::mem::take(&mut scan.declared_globals);
                let previous_aliases = std::mem::take(&mut scan.global_aliases);
                let previous_bindings = std::mem::take(&mut scan.closure_bindings);
                let previous_branch_depth = std::mem::replace(&mut scan.branch_depth, 0);
                for (_, _, default, _) in &method.params {
                    if let Some(default) = default {
                        collect_in_expr(default, scan);
                    }
                }
                collect_in_body(&method.body, scan);
                let method_key = class_method_key(&class_key, &method.name);
                scan.flow_bodies.push(FlowBodySnapshot {
                    kind: FlowBodyKind::Method(method_key.clone()),
                    class: Some(class_key.clone()),
                    body: method.body.clone(),
                    namespace: scan.current_namespace.clone(),
                    declared: scan.declared_globals.clone(),
                });
                record_ref_assignments(
                    &mut scan.class_method_ref_assignments,
                    &mut scan.class_method_ref_throw_retained,
                    method_key,
                    &method.body,
                    &scan.current_namespace,
                    &method.params,
                );
                scan.current_callable = previous;
                scan.current_method_owner = previous_owner;
                scan.current_method = previous_method;
                scan.declared_globals = previous_globals;
                scan.global_aliases = previous_aliases;
                scan.closure_bindings = previous_bindings;
                scan.branch_depth = previous_branch_depth;
            }
        }
        StmtKind::InterfaceDecl { name, methods, properties, constants, .. } => {
            let class_key = declared_class_key(&scan.current_namespace, name);
            scan.declared_classes.insert(class_key.clone());
            for property in properties {
                if let Some(default) = &property.default {
                    collect_in_expr(default, scan);
                }
            }
            for constant in constants {
                collect_in_expr(&constant.value, scan);
            }
            for method in methods {
                record_class_method_signature(
                    scan,
                    &class_key,
                    &method.name,
                    &method.params,
                    method.variadic_by_ref,
                );
                let previous = scan.current_callable.take();
                let previous_owner = scan.current_method_owner.replace(class_key.clone());
                let previous_method = scan
                    .current_method
                    .replace(crate::names::php_symbol_key(&method.name));
                let previous_globals = std::mem::take(&mut scan.declared_globals);
                let previous_aliases = std::mem::take(&mut scan.global_aliases);
                let previous_bindings = std::mem::take(&mut scan.closure_bindings);
                let previous_branch_depth = std::mem::replace(&mut scan.branch_depth, 0);
                for (_, _, default, _) in &method.params {
                    if let Some(default) = default {
                        collect_in_expr(default, scan);
                    }
                }
                collect_in_body(&method.body, scan);
                let method_key = class_method_key(&class_key, &method.name);
                scan.flow_bodies.push(FlowBodySnapshot {
                    kind: FlowBodyKind::Method(method_key.clone()),
                    class: Some(class_key.clone()),
                    body: method.body.clone(),
                    namespace: scan.current_namespace.clone(),
                    declared: scan.declared_globals.clone(),
                });
                scan.current_callable = previous;
                scan.current_method_owner = previous_owner;
                scan.current_method = previous_method;
                scan.declared_globals = previous_globals;
                scan.global_aliases = previous_aliases;
                scan.closure_bindings = previous_bindings;
                scan.branch_depth = previous_branch_depth;
            }
        }
        StmtKind::TraitDecl {
            name,
            trait_uses,
            properties,
            constants,
            methods,
            ..
        } => {
            let class_key = declared_class_key(&scan.current_namespace, name);
            scan.declared_classes.insert(class_key.clone());
            for trait_use in trait_uses {
                for trait_name in &trait_use.trait_names {
                    let trait_key = class_name_key(&scan.current_namespace, trait_name);
                    let users = scan.trait_users.entry(trait_key.clone()).or_default();
                    if !users.contains(&class_key) {
                        users.push(class_key.clone());
                    }
                    let traits = scan.class_traits.entry(class_key.clone()).or_default();
                    if !traits.contains(&trait_key) {
                        traits.push(trait_key);
                    }
                }
            }
            for property in properties {
                if let Some(default) = &property.default {
                    collect_in_expr(default, scan);
                }
            }
            for constant in constants {
                collect_in_expr(&constant.value, scan);
            }
            for method in methods {
                record_class_method_signature(
                    scan,
                    &class_key,
                    &method.name,
                    &method.params,
                    method.variadic_by_ref,
                );
                let previous = scan.current_callable.take();
                let previous_owner = scan.current_method_owner.replace(class_key.clone());
                let previous_method = scan
                    .current_method
                    .replace(crate::names::php_symbol_key(&method.name));
                let previous_globals = std::mem::take(&mut scan.declared_globals);
                let previous_aliases = std::mem::take(&mut scan.global_aliases);
                let previous_bindings = std::mem::take(&mut scan.closure_bindings);
                let previous_branch_depth = std::mem::replace(&mut scan.branch_depth, 0);
                for (_, _, default, _) in &method.params {
                    if let Some(default) = default {
                        collect_in_expr(default, scan);
                    }
                }
                collect_in_body(&method.body, scan);
                let method_key = class_method_key(&class_key, &method.name);
                scan.flow_bodies.push(FlowBodySnapshot {
                    kind: FlowBodyKind::Method(method_key.clone()),
                    class: Some(class_key.clone()),
                    body: method.body.clone(),
                    namespace: scan.current_namespace.clone(),
                    declared: scan.declared_globals.clone(),
                });
                scan.current_callable = previous;
                scan.current_method_owner = previous_owner;
                scan.current_method = previous_method;
                scan.declared_globals = previous_globals;
                scan.global_aliases = previous_aliases;
                scan.closure_bindings = previous_bindings;
                scan.branch_depth = previous_branch_depth;
            }
        }
        StmtKind::EnumDecl { name, methods, cases, constants, .. } => {
            let class_key = declared_class_key(&scan.current_namespace, name);
            scan.declared_classes.insert(class_key.clone());
            for case in cases {
                if let Some(value) = &case.value {
                    collect_in_expr(value, scan);
                }
            }
            for constant in constants {
                collect_in_expr(&constant.value, scan);
            }
            for method in methods {
                record_class_method_signature(
                    scan,
                    &class_key,
                    &method.name,
                    &method.params,
                    method.variadic_by_ref,
                );
                let previous = scan.current_callable.take();
                let previous_owner = scan.current_method_owner.replace(class_key.clone());
                let previous_method = scan
                    .current_method
                    .replace(crate::names::php_symbol_key(&method.name));
                let previous_globals = std::mem::take(&mut scan.declared_globals);
                let previous_aliases = std::mem::take(&mut scan.global_aliases);
                let previous_bindings = std::mem::take(&mut scan.closure_bindings);
                let previous_branch_depth = std::mem::replace(&mut scan.branch_depth, 0);
                for (_, _, default, _) in &method.params {
                    if let Some(default) = default {
                        collect_in_expr(default, scan);
                    }
                }
                collect_in_body(&method.body, scan);
                let method_key = class_method_key(&class_key, &method.name);
                scan.flow_bodies.push(FlowBodySnapshot {
                    kind: FlowBodyKind::Method(method_key.clone()),
                    class: Some(class_key.clone()),
                    body: method.body.clone(),
                    namespace: scan.current_namespace.clone(),
                    declared: scan.declared_globals.clone(),
                });
                scan.current_callable = previous;
                scan.current_method_owner = previous_owner;
                scan.current_method = previous_method;
                scan.declared_globals = previous_globals;
                scan.global_aliases = previous_aliases;
                scan.closure_bindings = previous_bindings;
                scan.branch_depth = previous_branch_depth;
            }
        }
        // Statements whose children are EXPRESSIONS: a closure literal or an assignment prelude
        // inside any of them can declare a global.
        StmtKind::Echo(expr)
        | StmtKind::Throw(expr)
        | StmtKind::ExprStmt(expr)
        | StmtKind::Return(Some(expr))
        | StmtKind::Include { path: expr, .. } => collect_in_expr(expr, scan),
        StmtKind::Assign { name, value } | StmtKind::TypedAssign { name, value, .. } => {
            scan.record_global_write(name);
            scan.record_alias_write(name);
            scan.record_closure_binding(name, value);
            collect_in_expr(value, scan);
        }
        StmtKind::ListUnpack { vars, value } => {
            for name in vars {
                scan.record_global_write(name);
            }
            collect_in_expr(value, scan);
        }
        StmtKind::Foreach {
            array,
            key_var,
            value_var,
            body,
            ..
        } => {
            if let Some(name) = key_var {
                scan.record_global_write(name);
                scan.record_alias_write_keep(name);
                if scan.branch_depth == 0 {
                    scan.closure_bindings.remove(name);
                }
            }
            scan.record_global_write(value_var);
            scan.record_alias_write_keep(value_var);
            if scan.branch_depth == 0 {
                scan.closure_bindings.remove(value_var);
            }
            collect_in_expr(array, scan);
            let incoming = scan.declared_globals.clone();
            scan.branch_depth += 1;
            collect_in_body(body, scan);
            scan.branch_depth -= 1;
            scan.declared_globals.extend(incoming);
        }
        StmtKind::ConstDecl { value, .. }
        | StmtKind::ArrayPush { value, .. }
        | StmtKind::StaticPropertyAssign { value, .. }
        | StmtKind::StaticPropertyArrayPush { value, .. } => collect_in_expr(value, scan),
        StmtKind::RefAssign { target, source } => {
            scan.record_global_write(target);
            if let Some(name) = globals_root_name(source) {
                collect_globals_read_name(name, &mut scan.names);
            } else if target_roots_at_globals(source) {
                // The runtime key can alias any global, so every later write through the
                // target may replace any receiver; treat the callable as writing all globals.
                scan.record_global_write_all();
            }
            let source_global = scan.global_reference_target(source);
            scan.record_alias_write_keep(target);
            match source_global {
                Some(global) => {
                    scan.global_aliases.insert(target.clone(), global);
                }
                None => {
                    scan.global_aliases.remove(target);
                }
            }
            collect_in_expr(source, scan);
        }
        StmtKind::StaticVar { init, .. } => collect_in_expr(init, scan),
        StmtKind::ArrayAssign { array, index, value } => {
            scan.record_global_write(array);
            if array == "GLOBALS" {
                if !matches!(&index.kind, ExprKind::StringLiteral(_)) {
                    scan.dynamic_key.get_or_insert(stmt.span);
                    scan.record_global_write_all();
                } else if let ExprKind::StringLiteral(name) = &index.kind {
                    scan.record_direct_global_write(name);
                }
                collect_globals_write_key(index, scan);
            }
            collect_in_expr(index, scan);
            collect_in_expr(value, scan);
        }
        StmtKind::StaticPropertyArrayAssign { index, value, .. } => {
            collect_in_expr(index, scan);
            collect_in_expr(value, scan);
        }
        StmtKind::NestedArrayAssign { target, value } => {
            if let Some(name) = globals_root_name(target) {
                collect_globals_name(name, &mut scan.names, &mut scan.writes);
                scan.record_direct_global_write(name);
            } else if target_roots_at_globals(target) {
                scan.dynamic_key.get_or_insert(stmt.span);
                scan.record_global_write_all();
            }
            if let Some(name) = written_root_variable(target) {
                scan.record_global_write(name);
            }
            collect_in_expr(target, scan);
            collect_in_expr(value, scan);
        }
        StmtKind::PropertyAssign { object, value, .. }
        | StmtKind::PropertyArrayPush { object, value, .. } => {
            collect_in_expr(object, scan);
            collect_in_expr(value, scan);
        }
        StmtKind::PropertyArrayAssign {
            object,
            index,
            value,
            ..
        } => {
            collect_in_expr(object, scan);
            collect_in_expr(index, scan);
            collect_in_expr(value, scan);
        }
        // A packed class declares typed FIELDS only — no bodies, no expressions, nothing to walk.
        StmtKind::PackedClassDecl { .. }
        // Externs are C declarations: types and names, never PHP statements.
        | StmtKind::ExternFunctionDecl { .. }
        | StmtKind::ExternClassDecl { .. }
        | StmtKind::ExternGlobalDecl { .. }
        // Leaves: no sub-statements and no sub-expressions.
        | StmtKind::Return(None)
        | StmtKind::Break(_)
        | StmtKind::Goto(_)
        | StmtKind::GotoLabel(_)
        | StmtKind::Continue(_)
        | StmtKind::IncludeOnceMark { .. }
        | StmtKind::UseDecl { .. }
        // Variant groups/marks carry function NAMES; the bodies live in their own `FunctionDecl`s.
        | StmtKind::FunctionVariantGroup { .. }
        | StmtKind::FunctionVariantMark { .. } => {}
        StmtKind::NamespaceDecl { name } => {
            scan.current_namespace = name
                .as_ref()
                .map(|name| name.as_canonical())
                .unwrap_or_default();
        }
    }
}

/// Returns whether an expression lvalue is a `$GLOBALS[...]` access chain whose key may be
/// dynamic or nested.
fn target_roots_at_globals(target: &Expr) -> bool {
    match &target.kind {
        ExprKind::Variable(name) => name == "GLOBALS",
        ExprKind::ArrayAccess { array, .. } => target_roots_at_globals(array),
        ExprKind::Reference(inner) | ExprKind::NamedArg { value: inner, .. } => {
            target_roots_at_globals(inner)
        }
        _ => false,
    }
}

/// Returns the root variable name written by an lvalue chain (`$x->...`, `$x[...]`, `$x =`).
fn written_root_variable(target: &Expr) -> Option<&str> {
    match &target.kind {
        ExprKind::Variable(name) => Some(name.as_str()),
        ExprKind::ArrayAccess { array, .. }
        | ExprKind::PropertyAccess { object: array, .. }
        | ExprKind::NullsafePropertyAccess { object: array, .. } => {
            written_root_variable(array)
        }
        ExprKind::Reference(inner) | ExprKind::NamedArg { value: inner, .. } => {
            written_root_variable(inner)
        }
        _ => None,
    }
}

/// Records a `$GLOBALS['name']` root that this body writes, adding it to both the global-name
/// set and the created-global/write set.
fn collect_globals_name(name: &str, names: &mut HashSet<String>, writes: &mut HashSet<String>) {
    names.insert(name.to_string());
    writes.insert(name.to_string());
}

/// Records a `$GLOBALS['name']` root that this body only READS.
///
/// A read must not enter the created-global/write set: PHP does not materialize a key just
/// because an expression looks it up, and the top-level `$GLOBALS` projection would otherwise
/// expose a phantom null entry to `array_key_exists`, `count`, and iteration.
fn collect_globals_read_name(name: &str, names: &mut HashSet<String>) {
    names.insert(name.to_string());
}

/// Records the `$GLOBALS['name']` root of a WRITE or reference-binding target.
fn collect_globals_write_root(expr: &Expr, scan: &mut GlobalScan) {
    if let Some(name) = globals_root_name(expr) {
        collect_globals_name(name, &mut scan.names, &mut scan.writes);
        scan.record_direct_global_write(name);
    } else if target_roots_at_globals(expr) {
        scan.dynamic_key.get_or_insert(Span::dummy());
        scan.record_global_write_all();
    }
}

/// Records a `$GLOBALS['name'] = ...` key as a created global.
fn collect_globals_write_key(index: &Expr, scan: &mut GlobalScan) {
    if let ExprKind::StringLiteral(name) = &index.kind {
        collect_globals_name(name, &mut scan.names, &mut scan.writes);
    }
}

/// Returns the literal global name addressed by a `$GLOBALS['name']` access chain.
fn globals_root_name(expr: &Expr) -> Option<&str> {
    let ExprKind::ArrayAccess { array, index } = &expr.kind else {
        return None;
    };
    if matches!(&array.kind, ExprKind::Variable(root) if root == "GLOBALS") {
        if let ExprKind::StringLiteral(name) = &index.kind {
            return Some(name);
        }
    }
    globals_root_name(array)
}


/// Scans one expression for the function-like bodies it holds.
///
/// Only two expression forms carry STATEMENTS: a closure literal's body and an assignment's
/// synthesized prelude. Every other arm merely recurses into its operands so a closure nested
/// anywhere inside an expression is still found. Exhaustive on `ExprKind` for the same reason
/// `collect_in_stmt` is exhaustive on `StmtKind`.
fn collect_in_expr(expr: &Expr, scan: &mut GlobalScan) {
    match &expr.kind {
        ExprKind::FunctionCall { name, args } => {
            scan.record_call_function(name.as_str());
            if crate::names::php_symbol_key(name.as_str().trim_start_matches('\\')) == "unset" {
                for arg in args {
                    match &arg.kind {
                        ExprKind::Variable(variable) => {
                            // Unsetting the local binding does not write or unbind the global.
                            scan.global_aliases.remove(variable);
                        }
                        ExprKind::ArrayAccess { .. } => {
                            if let Some(global) = globals_root_name(arg) {
                                scan.record_direct_global_write(global);
                                scan.writes.insert(global.to_string());
                            } else if target_roots_at_globals(arg) {
                                scan.dynamic_key.get_or_insert(arg.span);
                                scan.record_global_write_all();
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        ExprKind::StaticMethodCall { method, .. }
        | ExprKind::MethodCall { method, .. }
        | ExprKind::NullsafeMethodCall { method, .. } => scan.record_call_method(method),
        ExprKind::NewObject { .. }
        | ExprKind::NewGeneric { .. }
        | ExprKind::NewScopedObject { .. }
        | ExprKind::NewDynamicObject { .. } => scan.record_call_method("__construct"),
        _ => {}
    }
    match &expr.kind {
        ExprKind::Runtime(runtime) => {
            for value in runtime.exprs() {
                collect_in_expr(value, scan);
            }
        },
        ExprKind::Reference(inner) => collect_in_expr(inner, scan),
        // `new Box<int>(…)` before instantiation: its arguments are ordinary expressions and the
        // declarations inside them still count.
        ExprKind::NewGeneric { args, .. } => {
            for arg in args {
                collect_in_expr(arg, scan);
            }
        }
        ExprKind::Closure { params, body, .. } => {
            let previous_callable = scan.current_callable.take();
            let previous_owner = scan.current_method_owner.take();
            let previous_method = scan.current_method.take();
            let previous_globals = std::mem::take(&mut scan.declared_globals);
            let previous_aliases = std::mem::take(&mut scan.global_aliases);
            let previous_bindings = std::mem::take(&mut scan.closure_bindings);
            let previous_branch_depth = std::mem::replace(&mut scan.branch_depth, 0);
            // Parameter defaults execute on invocation, never while creating the closure.
            for (_, _, default, _) in params {
                if let Some(default) = default {
                    collect_in_expr(default, scan);
                }
            }
            collect_in_body(body, scan);
            scan.current_callable = previous_callable;
            scan.current_method_owner = previous_owner;
            scan.current_method = previous_method;
            scan.declared_globals = previous_globals;
            scan.global_aliases = previous_aliases;
            scan.closure_bindings = previous_bindings;
            scan.branch_depth = previous_branch_depth;
        }
        ExprKind::Assignment {
            target,
            value,
            result_target,
            prelude,
            ..
        } => {
            collect_in_body(prelude, scan);
            if let Some(name) = written_root_variable(target) {
                scan.record_global_write(name);
                if let ExprKind::Variable(_) = &target.kind {
                    scan.record_alias_write(name);
                    scan.record_closure_binding(name, value);
                }
            }
            collect_globals_write_root(target, scan);
            collect_in_expr(target, scan);
            collect_in_expr(value, scan);
            if let Some(result_target) = result_target {
                collect_in_expr(result_target, scan);
            }
        }
        ExprKind::BinaryOp { left, right, .. } => {
            collect_in_expr(left, scan);
            collect_in_expr(right, scan);
        }
        ExprKind::InstanceOf { value, .. }
        | ExprKind::Negate(value)
        | ExprKind::Not(value)
        | ExprKind::BitNot(value)
        | ExprKind::Throw(value)
        | ExprKind::ErrorSuppress(value)
        | ExprKind::Print(value)
        | ExprKind::Cast { expr: value, .. }
        | ExprKind::NamedArg { value, .. }
        | ExprKind::IncludeValue { path: value, .. }
        | ExprKind::Spread(value)
        | ExprKind::Clone(value)
        | ExprKind::PropertyAccess { object: value, .. }
        | ExprKind::NullsafePropertyAccess { object: value, .. }
        | ExprKind::PtrCast { expr: value, .. }
        | ExprKind::BufferNew { len: value, .. }
        | ExprKind::ObjectClassName { object: value }
        | ExprKind::YieldFrom(value) => collect_in_expr(value, scan),
        ExprKind::NullCoalesce { value, default }
        | ExprKind::ShortTernary { value, default } => {
            collect_in_expr(value, scan);
            collect_in_expr(default, scan);
        }
        ExprKind::Pipe { value, callable } => {
            collect_in_expr(value, scan);
            collect_in_expr(callable, scan);
        }
        ExprKind::ArrayAccess { array, index } => {
            if matches!(&array.kind, ExprKind::Variable(root) if root == "GLOBALS")
                && !matches!(&index.kind, ExprKind::StringLiteral(_))
            {
                scan.dynamic_key.get_or_insert(expr.span);
            }
            if let Some(name) = globals_root_name(expr) {
                collect_globals_read_name(name, &mut scan.names);
            }
            collect_in_expr(array, scan);
            collect_in_expr(index, scan);
        }
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            collect_in_expr(object, scan);
            collect_in_expr(property, scan);
        }
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => {
            collect_in_expr(condition, scan);
            collect_in_expr(then_expr, scan);
            collect_in_expr(else_expr, scan);
        }
        ExprKind::Match {
            subject,
            arms,
            default,
        } => {
            collect_in_expr(subject, scan);
            for (conditions, result) in arms {
                for condition in conditions {
                    collect_in_expr(condition, scan);
                }
                collect_in_expr(result, scan);
            }
            if let Some(default) = default {
                collect_in_expr(default, scan);
            }
        }
        ExprKind::ClosureCall { var, args } => {
            for arg in args {
                collect_in_expr(arg, scan);
            }
            scan.invoke_bound_closure(var);
        }
        ExprKind::FunctionCall { args, .. }
        | ExprKind::NewObject { args, .. }
        | ExprKind::StaticMethodCall { args, .. }
        | ExprKind::NewScopedObject { args, .. }
        | ExprKind::ArrayLiteral(args) => {
            for arg in args {
                collect_in_expr(arg, scan);
            }
        }
        ExprKind::ArrayLiteralAssoc(entries) => {
            for (key, value) in entries {
                collect_in_expr(key, scan);
                collect_in_expr(value, scan);
            }
        }
        ExprKind::ArrayLiteralMixed(entries) => {
            for entry in entries {
                for operand in entry.exprs() {
                    collect_in_expr(operand, scan);
                }
            }
        }
        ExprKind::ExprCall { callee, args } => {
            collect_in_expr(callee, scan);
            for arg in args {
                collect_in_expr(arg, scan);
            }
            match &callee.kind {
                ExprKind::Variable(name) => scan.invoke_bound_closure(name),
                ExprKind::Closure { body, .. } => {
                    let previous_globals = std::mem::take(&mut scan.declared_globals);
                    let previous_aliases = std::mem::take(&mut scan.global_aliases);
                    let previous_bindings = std::mem::take(&mut scan.closure_bindings);
                    collect_in_body(body, scan);
                    scan.declared_globals = previous_globals;
                    scan.global_aliases = previous_aliases;
                    scan.closure_bindings = previous_bindings;
                }
                _ => {}
            }
        }
        ExprKind::NewDynamic {
            name_expr: receiver,
            args,
        }
        | ExprKind::NewDynamicObject {
            class_name: receiver,
            args,
            ..
        }
        | ExprKind::MethodCall {
            object: receiver,
            args,
            ..
        }
        | ExprKind::NullsafeMethodCall {
            object: receiver,
            args,
            ..
        } => {
            collect_in_expr(receiver, scan);
            for arg in args {
                collect_in_expr(arg, scan);
            }
        }
        ExprKind::NullsafeDynamicMethodCall {
            object,
            method,
            args,
        } => {
            collect_in_expr(object, scan);
            collect_in_expr(method, scan);
            for arg in args {
                collect_in_expr(arg, scan);
            }
        }
        ExprKind::Yield { key, value } => {
            if let Some(key) = key {
                collect_in_expr(key, scan);
            }
            if let Some(value) = value {
                collect_in_expr(value, scan);
            }
        }
        // Leaves: literals, names, receivers and constants hold no expression a closure could
        // hide in. A static receiver names a class; the call's arguments are walked above.
        ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::Variable(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::PreIncrement(_)
        | ExprKind::PostIncrement(_)
        | ExprKind::PreDecrement(_)
        | ExprKind::PostDecrement(_)
        | ExprKind::ConstRef(_)
        | ExprKind::StaticPropertyAccess { .. }
        | ExprKind::FirstClassCallable(_)
        | ExprKind::This
        | ExprKind::ClassConstant { .. }
        | ExprKind::ScopedConstantAccess { .. }
        | ExprKind::MagicConstant(_) => {}
    }
}

#[cfg(test)]
mod flow_tests {
    use super::*;

    /// Parses one function body and evaluates its global assignment flow with `i` declared.
    fn flow_assignments(source: &str) -> FlowAssignments {
        flow_assignments_with_declared(source, &["i"])
    }

    /// Evaluates one function body's global assignment flow with explicit declared names.
    fn flow_assignments_with_declared(source: &str, names: &[&str]) -> FlowAssignments {
        let tokens = crate::lexer::tokenize(source).expect("flow test source must tokenize");
        let program = crate::parser::parse(&tokens).expect("flow test source must parse");
        let body = program
            .iter()
            .find_map(|statement| match &statement.kind {
                StmtKind::FunctionDecl { body, .. } => Some(body),
                _ => None,
            })
            .expect("flow test source must contain a function");
        let declared: HashSet<String> = names.iter().map(|name| name.to_string()).collect();
        flow_global_assignments(body, "", &declared, &declared)
    }

    /// `break` and `continue` paths prevent a loop from publishing a false definite class.
    #[test]
    fn flow_loop_jumps_keep_distinct_classes_uncertain() {
        let break_flow = flow_assignments(
            "<?php function f($flag) { global $i; $i = new Mine(); while ($argc > 0) { if ($flag) { $i = new Imagick(); break; } $i = new Mine(); } }",
        );
        assert!(
            !break_flow.definite.contains_key("i"),
            "break path carrying Imagick must prevent definite Mine: {:?}",
            break_flow.definite
        );
        let continue_flow = flow_assignments(
            "<?php function f($flag) { global $i; $i = new Mine(); do { if ($flag) { $i = new Imagick(); continue; } $i = new Mine(); } while ($argc > 0); }",
        );
        assert!(
            !continue_flow.definite.contains_key("i"),
            "continue path carrying Imagick must prevent definite Mine: {:?}",
            continue_flow.definite
        );
        let switch_flow = flow_assignments(
            "<?php function f($flag) { global $i; $i = new Mine(); switch ($flag) { case 1: $i = new Imagick(); break; $i = new Mine(); default: $i = new Mine(); } }",
        );
        assert!(
            !switch_flow.definite.contains_key("i"),
            "code after switch break must stay unreachable: {:?}",
            switch_flow.definite
        );
    }

    /// A finally block transforms a break exit before the enclosing loop continues.
    #[test]
    fn flow_finally_runs_on_break_exit() {
        let flow = flow_assignments(
            "<?php function f() { global $i; do { try { $i = new Mine(); break; } finally { $i = new Imagick(); } } while ($argc > 0); }",
        );
        assert_eq!(
            flow.definite.get("i").map(String::as_str),
            Some(crate::names::php_symbol_key("Imagick").as_str())
        );
    }

    /// An early return whose branch conditionally skips the write retains the caller value.
    #[test]
    fn flow_conditional_early_return_retains_global() {
        let flow = flow_assignments(
            "<?php function f($flag, $other) { global $i; if ($flag) { if ($other) { $i = new Mine(); } return; } $i = new Mine(); }",
        );
        assert!(flow.retained.contains("i"));
        assert!(!flow.definite.contains_key("i"));
    }

    /// A catch variable bound to a global overwrites the caller value.
    #[test]
    fn flow_catch_variable_counts_as_global_write() {
        let flow = flow_assignments(
            "<?php function f() { global $i; try { throw new Exception(); } catch (Exception $i) {} }",
        );
        assert!(!flow.retained.contains("i"));
        assert!(!flow.definite.contains_key("i"));
    }

    /// Returning from finally on every path never publishes a stale pre-throw receiver.
    #[test]
    fn flow_finally_return_merges_thrown_and_catch_paths() {
        let flow = flow_assignments(
            "<?php function f() { global $i; $i = new Mine(); try { $i = new Imagick(); throw new Exception(); } catch (Exception $e) { return; } finally { return; } }",
        );
        assert!(!flow.definite.contains_key("i"));
    }

    /// A runtime-selected `$GLOBALS` reference alias can overwrite any global through the alias.
    #[test]
    fn flow_dynamic_globals_reference_alias_invalidates_all_globals() {
        let flow = flow_assignments(
            "<?php function f($key) { global $i, $alias; $i = new Mine(); $alias =& $GLOBALS[$key]; $alias = new Imagick(); }",
        );
        assert!(!flow.definite.contains_key("i"), "dynamic alias write must clear i: {:?}", flow.definite);
        assert!(!flow.retained.contains("i"), "dynamic alias write may write i, so it cannot retain it: {:?}", flow.retained);
    }

    /// Loop-carried divergence must not publish a definite global receiver after iteration.
    #[test]
    fn flow_loops_reach_a_fixed_point_without_publishing_divergent_receivers() {
        let while_flow = flow_assignments(
            "<?php function f($c) { global $i, $k; $k = 1; $i = new Imagick(); while ($c) { $i = $k ? new Imagick() : new Mine(); $k = 1 - $k; } }",
        );
        assert!(
            !while_flow.definite.contains_key("i"),
            "loop-carried divergence must stay uncertain: {:?}",
            while_flow.definite
        );
        let for_flow = flow_assignments(
            "<?php function f($c) { global $i, $k; $k = 1; $i = new Imagick(); for (; $c; $k = 1 - $k) { $i = $k ? new Imagick() : new Mine(); } }",
        );
        assert!(
            !for_flow.definite.contains_key("i"),
            "for-update loop divergence must stay uncertain: {:?}",
            for_flow.definite
        );
        let foreach_flow = flow_assignments(
            "<?php function f($items) { global $i; $i = new Imagick(); foreach ($items as $i) { $i = new Mine(); } }",
        );
        assert!(
            !foreach_flow.definite.contains_key("i"),
            "foreach rebinding must clear the prior definite receiver: {:?}",
            foreach_flow.definite
        );
    }

    /// A conditional `global` declaration makes a later assignment a may-write, not a definite
    /// global assignment, and keeps the caller value retained.
    #[test]
    fn flow_conditional_global_declaration_does_not_publish_definite_write() {
        let conditional = flow_assignments(
            "<?php function f($flag) { if ($flag) { global $i; } $i = 1; }",
        );
        assert!(!conditional.definite.contains_key("i"));
        assert!(conditional.retained.contains("i"));
        let conditional_object = flow_assignments(
            "<?php function f($flag) { if ($flag) { global $i; } $i = new Imagick(); }",
        );
        assert!(!conditional_object.definite.contains_key("i"));
        let conditional_import = flow_assignments_with_declared(
            "<?php function f() { global $i; $i = new Imagick(); }",
            &["i"],
        );
        assert_eq!(
            conditional_import.definite.get("i").map(String::as_str),
            Some(crate::names::php_symbol_key("Imagick").as_str())
        );
        let unconditional = flow_assignments(
            "<?php function f($flag) { if ($flag) { global $i; } else { global $i; } $i = new Imagick(); }",
        );
        assert_eq!(
            unconditional.definite.get("i").map(String::as_str),
            Some(crate::names::php_symbol_key("Imagick").as_str())
        );
    }

    /// A statically empty foreach preserves the incoming global state; a non-empty one writes it.
    #[test]
    fn flow_foreach_zero_iterations_preserve_global_and_nonempty_overwrite() {
        let empty = flow_assignments(
            "<?php function f() { global $i; foreach ([] as $i) {} }",
        );
        assert!(!empty.definite.contains_key("i"));
        assert!(empty.retained.contains("i"));
        let nonempty = flow_assignments(
            "<?php function f() { global $i; foreach ([1] as $i) {} }",
        );
        assert!(!nonempty.definite.contains_key("i"));
        assert!(!nonempty.retained.contains("i"));
    }

    /// Definite global assignments on throw exits are recorded separately from normal exits.
    #[test]
    fn flow_records_definite_global_assignments_on_throw_exits() {
        let post_write = flow_assignments_with_declared(
            "<?php function f() { $GLOBALS['i'] = new Imagick(); throw new Boom(); }",
            &[],
        );
        assert_eq!(
            post_write.throw_definite.get("i").map(String::as_str),
            Some(crate::names::php_symbol_key("Imagick").as_str())
        );
        assert!(!post_write.throw_retained.contains("i"));
        let pre_write = flow_assignments(
            "<?php function f() { throw new Boom(); $GLOBALS['i'] = new Imagick(); }",
        );
        assert!(pre_write.throw_definite.is_empty());
        assert!(pre_write.throw_retained.contains("i"));
    }

    /// Unsetting a local binding detached from global storage leaves the caller's global fact
    /// untouched, and a later local assignment does not write the global until rebinding.
    #[test]
    fn flow_local_unset_detaches_global_without_writing_it() {
        let written_before_unset = flow_assignments_with_declared(
            "<?php function f() { global $i; $i = new Imagick(); unset($i); }",
            &["i"],
        );
        assert_eq!(
            written_before_unset.definite.get("i").map(String::as_str),
            Some(crate::names::php_symbol_key("Imagick").as_str()),
            "the global write before unset must remain definite: {:?}",
            written_before_unset.definite
        );
        let detached_only = flow_assignments_with_declared(
            "<?php function f() { global $i; unset($i); }",
            &["i"],
        );
        assert!(!detached_only.definite.contains_key("i"));
        assert!(
            detached_only.retained.contains("i"),
            "local unset must not mark the caller global as overwritten: {:?}",
            detached_only.retained
        );
        let local_after_unset = flow_assignments_with_declared(
            "<?php function f() { global $i; unset($i); $i = 1; }",
            &["i"],
        );
        assert!(!local_after_unset.definite.contains_key("i"));
        assert!(
            local_after_unset.retained.contains("i"),
            "a local assignment after detaching must leave the caller global retained: {:?}",
            local_after_unset.retained
        );
        let rebound = flow_assignments_with_declared(
            "<?php function f() { global $i; unset($i); global $i; $i = new Imagick(); }",
            &["i"],
        );
        assert_eq!(
            rebound.definite.get("i").map(String::as_str),
            Some(crate::names::php_symbol_key("Imagick").as_str()),
            "a fresh global declaration must rebind the name for global writes: {:?}",
            rebound.definite
        );
    }

    /// A read-only opaque call after a conditional global write clears the definite class but
    /// must not mark the global definitely written, so the caller's value remains retained.
    #[test]
    fn flow_opaque_invalidation_does_not_mark_global_written() {
        let flow = flow_assignments(
            "<?php function f($flag) { global $i; if ($flag) { $i = new Mine(); } echo getenv('SCAN_LABEL'); }",
        );
        assert!(!flow.definite.contains_key("i"));
        assert!(
            flow.retained.contains("i"),
            "a possibly writing call must still preserve the caller value: {:?}",
            flow.retained
        );
    }

    /// Dynamic `$GLOBALS` unset clears a class fact written by a direct global assignment,
    /// and always-throwing callable summaries require every path to end in `throw`.
    #[test]
    fn flow_dynamic_globals_unset_and_always_throws_summary() {
        let unset = flow_assignments_with_declared(
            "<?php function f($key) { $GLOBALS['i'] = new Imagick(); $key = 'i'; unset($GLOBALS[$key]); }",
            &[],
        );
        assert!(
            !unset.definite.contains_key("i"),
            "dynamic global unset must clear the direct write: {:?}",
            unset.definite
        );
        let always = flow_assignments_with_declared(
            "<?php function f() { throw new Boom(); }",
            &[],
        );
        assert!(always.always_throws, "an unconditional throw never returns normally");
        let conditional = flow_assignments_with_declared(
            "<?php function f($flag) { if ($flag) { throw new Boom(); } }",
            &[],
        );
        assert!(!conditional.always_throws, "a conditional throw can return normally");
        let mixed_exit = flow_assignments_with_declared(
            "<?php function f($flag) { if ($flag) { exit; } throw new Boom(); }",
            &[],
        );
        assert!(!mixed_exit.always_throws, "an exit path is not a throw for catch routing");
        let returns = flow_assignments_with_declared(
            "<?php function f() { return; throw new Boom(); }",
            &[],
        );
        assert!(!returns.always_throws, "a return path ends the callable normally");
    }

    /// Nested array assignment evaluates its lvalue container and indices before the RHS.
    #[test]
    fn flow_nested_array_assignment_walks_target_before_value() {
        let target_mine = flow_assignments(
            "<?php function f() { global $i; $GLOBALS[$i = new Mine()][0] = ($i = new Imagick()); }",
        );
        assert_eq!(
            target_mine.definite.get("i").map(String::as_str),
            Some(crate::names::php_symbol_key("Imagick").as_str()),
            "the RHS Imagick write runs after the target-index Mine write"
        );
        let target_imagick = flow_assignments(
            "<?php function f() { global $i; $GLOBALS[$i = new Imagick()][0] = ($i = new Mine()); }",
        );
        assert_eq!(
            target_imagick.definite.get("i").map(String::as_str),
            Some(crate::names::php_symbol_key("Mine").as_str()),
            "the RHS Mine write runs after the target-index Imagick write"
        );
    }
}
