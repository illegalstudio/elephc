//! Purpose:
//! Finds the `static` locals whose persistent storage must be a PHP reference, and the stores
//! and `=&` bindings of each local of a body.
//!
//! Called from:
//! - `types::checker::mixed_storage_scan`, before a body is checked, to widen their types.
//! - `ir_lower::numeric_storage::lower_body`, before a body is lowered, to pick their storage.
//!
//! Key details:
//! - PHP makes a `static` name a reference to persistent storage. Most bodies only read and
//!   assign the name, so its value can live inline in a symbol. A body that takes a reference to
//!   the name, passes it where the callee may, rebinds it or unsets it needs the reference itself,
//!   and so does one that declares a name `static` after the name already had a value.
//! - The scan over-approximates. A name it reports without need only costs an indirection; one
//!   it missed would lose writes, so every statement kind is listed and an unknown callee counts.
//! - The checker and lowering share it so that a static with a reference cell is also typed for
//!   values that a write through another name stored in it. Unused classes are pruned between the
//!   two, so lowering answers method lookups from facts recorded before that.

use std::collections::{HashMap, HashSet};

use crate::names::php_symbol_key;
use crate::parser::ast::{ArrayEntry, Expr, ExprKind, Stmt, StmtKind};
use crate::types::checker::loop_storage::visit_child_expressions;
use crate::types::ClassInfo;

/// Call-shaped language constructs that read their operands without taking a reference.
const READING_CONSTRUCTS: &[&str] = &["isset", "empty", "exit", "die"];

/// Builtins that can take references to, or rebind, arbitrary locals of the calling scope.
const SCOPE_BUILTINS: &[&str] = &["eval", "extract", "parse_str"];

/// The callables a scanned body can name, as far as its caller has resolved them.
#[derive(Clone, Copy)]
pub(crate) struct KnownCallees<'a> {
    /// The by-reference flags of a user function's parameters, or `None` when it is not known.
    /// A by-reference variadic parameter is the last flag.
    pub function_ref_params: &'a dyn Fn(&str) -> Option<&'a [bool]>,
    /// Whether a method with this name key can take a reference to an argument, or `None` when
    /// no known class declares one.
    pub method_takes_references: &'a dyn Fn(&str) -> Option<bool>,
}

/// A value a body stores in one of its locals, as far as its syntax tells.
#[derive(Clone, Copy)]
pub(crate) enum StoredValue<'a> {
    /// The value of this expression.
    Expr(&'a Expr),
    /// The result of `++` or `--`.
    IncDec,
    /// An element, key or exception bound by a construct.
    Bound,
}

/// What one scan of a body found.
pub(crate) struct LocalStorageUses<'a> {
    /// The static locals that need a reference cell as persistent storage.
    pub referenced_statics: HashSet<String>,
    /// Every store into a local by name, in source order.
    pub stores: Vec<(&'a str, StoredValue<'a>)>,
    /// The target and source of every `$target = &$source`.
    pub aliases: Vec<(&'a str, &'a str)>,
    /// Both names of every alias bound in a loop, whose next iteration reads them above it.
    pub loop_aliases: HashSet<&'a str>,
    /// The locals declared with a type (`int $n = 0;`), which every store must keep.
    pub typed_locals: HashSet<&'a str>,
    /// The name and initializer of every `static` declaration.
    pub static_initializers: Vec<(&'a str, &'a Expr)>,
    /// Every value written into an element of a local.
    pub element_stores: Vec<(&'a str, &'a Expr)>,
}

/// Returns whether any class declares `method` with a by-reference parameter, or `None` when no
/// class declares the method. `method` is a PHP symbol key.
pub(crate) fn method_takes_references(
    classes: &HashMap<String, ClassInfo>,
    method: &str,
) -> Option<bool> {
    let mut declared = None;
    for class in classes.values() {
        for sig in [class.methods.get(method), class.static_methods.get(method)].into_iter().flatten() {
            if sig.ref_params.contains(&true) {
                return Some(true);
            }
            declared = Some(false);
        }
    }
    declared
}

/// Records the answers of [`method_takes_references`] for every method of `classes`.
pub(crate) fn reference_methods(classes: &HashMap<String, ClassInfo>) -> HashMap<String, bool> {
    let mut methods = HashMap::new();
    for class in classes.values() {
        for (method, sig) in class.methods.iter().chain(&class.static_methods) {
            *methods.entry(method.clone()).or_insert(false) |= sig.ref_params.contains(&true);
        }
    }
    methods
}

/// Scans `body` for the statics that need a reference cell, the stores and the aliases.
///
/// `by_ref_return` says that the body returns by reference, which can hand out any of them.
/// `bound` names the variables that hold a value when the body starts, such as its parameters.
pub(crate) fn scan_local_storage<'a, 'b>(
    callees: KnownCallees<'b>,
    by_ref_return: bool,
    bound: &'b dyn Fn(&str) -> bool,
    body: &'a [Stmt],
) -> LocalStorageUses<'a> {
    let mut scan = Scan {
        callees,
        bound,
        assigned: HashSet::new(),
        statics: HashSet::new(),
        referenced: HashSet::new(),
        method_arguments: Vec::new(),
        scope_escape: by_ref_return,
        stores: Vec::new(),
        aliases: Vec::new(),
        loop_depth: 0,
        loop_aliases: HashSet::new(),
        typed_locals: HashSet::new(),
        static_initializers: Vec::new(),
        element_stores: Vec::new(),
    };
    scan.block(body);
    LocalStorageUses {
        loop_aliases: std::mem::take(&mut scan.loop_aliases),
        typed_locals: std::mem::take(&mut scan.typed_locals),
        static_initializers: std::mem::take(&mut scan.static_initializers),
        element_stores: std::mem::take(&mut scan.element_stores),
        stores: std::mem::take(&mut scan.stores),
        aliases: std::mem::take(&mut scan.aliases),
        referenced_statics: referenced_statics(scan),
    }
}

/// Resolves a finished walk to the static locals that need a reference cell.
fn referenced_statics(mut scan: Scan<'_, '_>) -> HashSet<String> {
    if scan.scope_escape || scan.statics.is_empty() {
        return scan.statics;
    }
    // Resolved last: a method name is looked up in every class, which few bodies need.
    for (method, args) in std::mem::take(&mut scan.method_arguments) {
        let names: Vec<_> = args.iter().filter_map(root_local).map(str::to_string).collect();
        if names.iter().any(|name| scan.statics.contains(name) && !scan.referenced.contains(name))
            && scan.a_method_takes_references(method)
        {
            scan.referenced.extend(names);
        }
    }
    scan.referenced.retain(|name| scan.statics.contains(name));
    scan.referenced
}

/// Walk state: the names declared `static` and the names used as references so far.
struct Scan<'a, 'b> {
    callees: KnownCallees<'b>,
    /// Whether a name holds a value when the body starts.
    bound: &'b dyn Fn(&str) -> bool,
    /// Names written so far, in source order.
    assigned: HashSet<&'a str>,
    statics: HashSet<String>,
    referenced: HashSet<String>,
    /// Calls to a method known only by name, with the arguments it may take by reference.
    method_arguments: Vec<(&'a str, &'a [Expr])>,
    /// Set when code this scan does not see can reach any local by name or by reference.
    scope_escape: bool,
    stores: Vec<(&'a str, StoredValue<'a>)>,
    aliases: Vec<(&'a str, &'a str)>,
    /// The number of loops around the statement being walked.
    loop_depth: usize,
    loop_aliases: HashSet<&'a str>,
    typed_locals: HashSet<&'a str>,
    static_initializers: Vec<(&'a str, &'a Expr)>,
    element_stores: Vec<(&'a str, &'a Expr)>,
}

impl<'a> Scan<'a, '_> {
    /// Walks a statement list.
    fn block(&mut self, body: &'a [Stmt]) {
        for stmt in body {
            self.stmt(stmt);
        }
    }

    /// Walks one statement. The match lists every kind so a new one cannot hide a reference.
    fn stmt(&mut self, stmt: &'a Stmt) {
        match &stmt.kind {
            StmtKind::Echo(expr) | StmtKind::Throw(expr) | StmtKind::ExprStmt(expr) => self.expr(expr),
            StmtKind::Return(expr) => {
                if let Some(expr) = expr {
                    self.expr(expr);
                }
            }
            StmtKind::Assign { name, value } | StmtKind::TypedAssign { name, value, .. } => {
                if matches!(value.kind, ExprKind::Reference(_)) {
                    self.referenced.insert(name.clone());
                }
                if matches!(stmt.kind, StmtKind::TypedAssign { .. }) {
                    self.typed_locals.insert(name);
                }
                self.store(name, StoredValue::Expr(value));
                self.expr(value);
            }
            StmtKind::ListUnpack { vars, value } => {
                for name in vars {
                    self.store(name, StoredValue::Bound);
                }
                self.expr(value);
            }
            StmtKind::ArrayPush { array, value } => {
                self.assigned.insert(array);
                self.element_stores.push((array, value));
                self.expr(value);
            }
            StmtKind::ConstDecl { value, .. }
            | StmtKind::StaticPropertyAssign { value, .. }
            | StmtKind::StaticPropertyArrayPush { value, .. } => self.expr(value),
            StmtKind::ArrayAssign { array, index, value } => {
                self.assigned.insert(array);
                self.element_stores.push((array, value));
                self.expr(index);
                self.expr(value);
            }
            StmtKind::StaticPropertyArrayAssign { index, value, .. } => {
                self.expr(index);
                self.expr(value);
            }
            StmtKind::NestedArrayAssign { target, value } => {
                self.element_store(target, value);
                self.expr(target);
                self.expr(value);
            }
            StmtKind::PropertyAssign { object, value, .. }
            | StmtKind::PropertyArrayPush { object, value, .. } => {
                self.expr(object);
                self.expr(value);
            }
            StmtKind::PropertyArrayAssign { object, index, value, .. } => {
                self.expr(object);
                self.expr(index);
                self.expr(value);
            }
            StmtKind::RefAssign { target, source } => {
                self.referenced.insert(target.clone());
                if let ExprKind::Variable(source) = &source.kind {
                    self.alias(target, source);
                }
                self.reference(source);
                self.expr(source);
            }
            StmtKind::StaticVar { name, init } => {
                // Declaring a name that already has a value rebinds it to the static's storage.
                if (self.bound)(name) || self.assigned.contains(name.as_str()) {
                    self.referenced.insert(name.clone());
                }
                // A buffer cannot be boxed, so a cell cannot hold it.
                if !matches!(init.kind, ExprKind::BufferNew { .. }) {
                    self.statics.insert(name.clone());
                }
                self.static_initializers.push((name, init));
                self.expr(init);
            }
            // `global $x` rebinds the name to the program's variable.
            StmtKind::Global { vars } => self.referenced.extend(vars.iter().cloned()),
            StmtKind::If { condition, then_body, elseif_clauses, else_body } => {
                self.expr(condition);
                self.block(then_body);
                for (condition, body) in elseif_clauses {
                    self.expr(condition);
                    self.block(body);
                }
                if let Some(body) = else_body {
                    self.block(body);
                }
            }
            StmtKind::IfDef { then_body, else_body, .. } => {
                self.block(then_body);
                if let Some(body) = else_body {
                    self.block(body);
                }
            }
            StmtKind::While { condition, body } | StmtKind::DoWhile { condition, body } => {
                self.loop_depth += 1;
                self.expr(condition);
                self.block(body);
                self.loop_depth -= 1;
            }
            StmtKind::For { init, condition, update, body } => {
                if let Some(init) = init {
                    self.stmt(init);
                }
                self.loop_depth += 1;
                if let Some(condition) = condition {
                    self.expr(condition);
                }
                if let Some(update) = update {
                    self.stmt(update);
                }
                self.block(body);
                self.loop_depth -= 1;
            }
            StmtKind::Foreach { array, key_var, value_var, value_by_ref, body } => {
                if let Some(key) = key_var {
                    // `foreach ($a as $v => &$v)` rebinds the name before anything can read it.
                    if *value_by_ref && key == value_var {
                        self.assigned.insert(key);
                    } else {
                        self.store(key, StoredValue::Bound);
                    }
                }
                self.assigned.insert(value_var);
                if !*value_by_ref {
                    self.store(value_var, StoredValue::Bound);
                } else {
                    self.referenced.insert(value_var.clone());
                    self.reference(array);
                }
                self.expr(array);
                self.loop_depth += 1;
                self.block(body);
                self.loop_depth -= 1;
            }
            StmtKind::Switch { subject, cases, default } => {
                self.expr(subject);
                for (labels, body) in cases {
                    self.exprs(labels);
                    self.block(body);
                }
                if let Some(body) = default {
                    self.block(body);
                }
            }
            StmtKind::Try { try_body, catches, finally_body } => {
                self.block(try_body);
                for catch in catches {
                    if let Some(name) = &catch.variable {
                        self.store(name, StoredValue::Bound);
                    }
                    self.block(&catch.body);
                }
                if let Some(body) = finally_body {
                    self.block(body);
                }
            }
            StmtKind::IncludeOnceGuard { body, .. }
            | StmtKind::NamespaceBlock { body, .. }
            | StmtKind::Synthetic(body) => self.block(body),
            StmtKind::Include { path, .. } => {
                self.expr(path);
                self.scope_escape = true;
            }
            StmtKind::Break(_)
            | StmtKind::Continue(_)
            | StmtKind::Goto(_)
            | StmtKind::GotoLabel(_)
            | StmtKind::IncludeOnceMark { .. }
            | StmtKind::NamespaceDecl { .. }
            | StmtKind::UseDecl { .. }
            | StmtKind::FunctionDecl { .. }
            | StmtKind::FunctionVariantGroup { .. }
            | StmtKind::FunctionVariantMark { .. }
            | StmtKind::ClassDecl { .. }
            | StmtKind::EnumDecl { .. }
            | StmtKind::PackedClassDecl { .. }
            | StmtKind::InterfaceDecl { .. }
            | StmtKind::TraitDecl { .. }
            | StmtKind::ExternFunctionDecl { .. }
            | StmtKind::ExternClassDecl { .. }
            | StmtKind::ExternGlobalDecl { .. } => {}
        }
    }

    /// Records a store into the local `name`.
    fn store(&mut self, name: &'a str, value: StoredValue<'a>) {
        self.assigned.insert(name);
        self.stores.push((name, value));
    }

    /// Records `$target = &$source`.
    fn alias(&mut self, target: &'a str, source: &'a str) {
        self.aliases.push((target, source));
        if self.loop_depth > 0 {
            self.loop_aliases.extend([target, source]);
        }
    }

    /// Records a store into the place `target` as an element of the local it is rooted at.
    fn element_store(&mut self, target: &'a Expr, value: &'a Expr) {
        if let Some(name) = root_local(target) {
            self.element_stores.push((name, value));
        }
    }

    /// Walks a list of expressions.
    fn exprs(&mut self, exprs: &'a [Expr]) {
        for expr in exprs {
            self.expr(expr);
        }
    }

    /// Walks one expression, recording the places in it that a reference is taken to.
    fn expr(&mut self, expr: &'a Expr) {
        match &expr.kind {
            ExprKind::FunctionCall { name, args } => {
                let key = php_symbol_key(name.trim_start_matches('\\'));
                if SCOPE_BUILTINS.contains(&key.as_str()) {
                    self.scope_escape = true;
                } else if key == "unset" {
                    // Unsetting an element or a property only writes the container.
                    for arg in args {
                        if let ExprKind::Variable(name) = &arg.kind {
                            self.referenced.insert(name.clone());
                        }
                    }
                } else if !READING_CONSTRUCTS.contains(&key.as_str()) {
                    match crate::builtins::registry::lookup(&key) {
                        Some(def) => self.arguments(args, &def.ref_params),
                        None => match (self.callees.function_ref_params)(name.as_str()) {
                            Some(ref_params) => self.arguments(args, ref_params),
                            None => self.unknown_arguments(args),
                        },
                    }
                }
            }
            ExprKind::MethodCall { method, args, .. }
            | ExprKind::NullsafeMethodCall { method, args, .. }
            | ExprKind::StaticMethodCall { method, args, .. } => {
                self.method_arguments.push((method, args));
            }
            ExprKind::NewObject { args, .. }
            | ExprKind::NewGeneric { args, .. }
            | ExprKind::NewScopedObject { args, .. }
            | ExprKind::NewDynamic { args, .. }
            | ExprKind::NewDynamicObject { args, .. } => {
                self.method_arguments.push(("__construct", args));
            }
            ExprKind::NullsafeDynamicMethodCall { args, .. }
            | ExprKind::ClosureCall { args, .. }
            | ExprKind::ExprCall { args, .. } => self.unknown_arguments(args),
            ExprKind::Closure { capture_refs, .. } => {
                // The body is another function, whose statics are its own.
                self.referenced.extend(capture_refs.iter().cloned());
                return;
            }
            ExprKind::Reference(inner) => self.reference(inner),
            ExprKind::ArrayLiteralMixed(entries) => {
                for entry in entries {
                    if let ArrayEntry::Reference(place) | ArrayEntry::KeyReference(_, place) = entry {
                        self.reference(place);
                    }
                }
            }
            ExprKind::Assignment { target, value, prelude, .. } => {
                self.block(prelude);
                if let ExprKind::Variable(name) = &target.kind {
                    self.store(name, StoredValue::Expr(value));
                } else {
                    self.element_store(target, value);
                }
                if let ExprKind::Reference(source) = &value.kind {
                    if let (ExprKind::Variable(target), ExprKind::Variable(source)) =
                        (&target.kind, &source.kind)
                    {
                        self.alias(target, source);
                    }
                    self.reference(target);
                }
            }
            ExprKind::PreIncrement(name)
            | ExprKind::PostIncrement(name)
            | ExprKind::PreDecrement(name)
            | ExprKind::PostDecrement(name) => self.store(name, StoredValue::IncDec),
            ExprKind::Runtime(_) | ExprKind::IncludeValue { .. } => self.scope_escape = true,
            _ => {}
        }
        if let ExprKind::Reference(inner) = &expr.kind {
            self.expr(inner);
        }
        let mut children = Vec::new();
        visit_child_expressions(expr, &mut |child| children.push(child));
        for child in children {
            self.expr(child);
        }
    }

    /// Records the local a referenced place is rooted at: binding `$a[0]` or `$o->p` by
    /// reference writes through `$a` or `$o`.
    fn reference(&mut self, place: &Expr) {
        if let Some(name) = root_local(place) {
            self.referenced.insert(name.to_string());
        }
    }

    /// Records the arguments passed by reference to a callee with known `ref_params`.
    ///
    /// Positions are only matched for plain positional calls; otherwise one by-reference
    /// parameter makes every argument count. A position past the flags belongs to a variadic
    /// tail, which the last flag describes.
    fn arguments(&mut self, args: &[Expr], ref_params: &[bool]) {
        if !ref_params.contains(&true) {
            return;
        }
        let tail = ref_params.last().copied().unwrap_or(false);
        let positional = args
            .iter()
            .all(|arg| !matches!(arg.kind, ExprKind::NamedArg { .. } | ExprKind::Spread(_)));
        for (index, arg) in args.iter().enumerate() {
            if !positional || ref_params.get(index).copied().unwrap_or(tail) {
                self.reference(arg);
            }
        }
    }

    /// Records every argument of a call whose callee is not known here.
    fn unknown_arguments(&mut self, args: &[Expr]) {
        for arg in args {
            self.reference(arg);
        }
    }

    /// Returns whether any known method called `method` has a by-reference parameter, or a
    /// magic handler or an unknown class could receive the call instead.
    fn a_method_takes_references(&self, method: &str) -> bool {
        (self.callees.method_takes_references)(&php_symbol_key(method)).unwrap_or(true)
    }
}

/// Returns the local variable a referenceable place is rooted at, looking through the argument
/// forms that wrap one.
fn root_local(place: &Expr) -> Option<&str> {
    match &place.kind {
        ExprKind::Variable(name) => Some(name),
        ExprKind::ArrayAccess { array: root, .. }
        | ExprKind::PropertyAccess { object: root, .. }
        | ExprKind::DynamicPropertyAccess { object: root, .. }
        | ExprKind::NamedArg { value: root, .. }
        | ExprKind::Spread(root)
        | ExprKind::Reference(root)
        | ExprKind::ErrorSuppress(root) => root_local(root),
        _ => None,
    }
}
