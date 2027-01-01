//! Purpose:
//! Finds the `static` locals whose persistent storage must be a PHP reference.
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
//! - A static that starts as a scalar and is assigned a `mixed` value or `null` needs boxed
//!   storage too, but no cell (`StaticLocalFacts::retyped`). Only values evidently `mixed`
//!   count: boxing on a guess would refuse programs that use the static as its scalar type.
//! - The checker and lowering share it so that a static with a reference cell is also typed for
//!   values that a write through another name stored in it.

use std::collections::{HashMap, HashSet};

use crate::names::php_symbol_key;
use crate::parser::ast::{ArrayEntry, BinOp, Expr, ExprKind, Stmt, StmtKind};
use crate::types::checker::loop_storage::visit_child_expressions;
use crate::types::{ClassInfo, FunctionSig};

/// Call-shaped language constructs that read their operands without taking a reference.
const READING_CONSTRUCTS: &[&str] = &["isset", "empty", "exit", "die"];

/// Builtins that can take references to, or rebind, arbitrary locals of the calling scope.
const SCOPE_BUILTINS: &[&str] = &["eval", "extract", "parse_str"];

/// How a call argument reaches its parameter.
#[derive(Clone, Copy)]
pub(crate) enum ParamKey<'a> {
    /// A positional argument, by its index.
    Position(usize),
    /// A named argument, by its parameter name.
    Name(&'a str),
}

/// The callables a scanned body can name, as far as its caller has resolved them.
#[derive(Clone, Copy)]
pub(crate) struct KnownCallees<'a> {
    /// The by-reference flags of a user function's parameters, or `None` when it is not known.
    /// A by-reference variadic parameter is the last flag.
    pub function_ref_params: &'a dyn Fn(&str) -> Option<&'a [bool]>,
    pub classes: &'a HashMap<String, ClassInfo>,
    /// Whether a user function's parameter is declared `int`, `float`, `string` or `bool`.
    /// Such a by-reference parameter writes the static's own symbol in place, and could not
    /// bind the boxed value a reference cell holds.
    pub scalar_param: &'a dyn Fn(&str, ParamKey<'_>) -> bool,
    /// Whether a parameter of the scanned body holds `mixed`.
    pub mixed_param: &'a dyn Fn(&str) -> bool,
    /// Whether a user function is declared to return `mixed` or a union.
    pub returns_mixed: &'a dyn Fn(&str) -> bool,
}

/// Returns the static locals of `body` that need a reference cell as persistent storage.
///
/// `by_ref_return` says that the body returns by reference, which can hand out any of them.
/// `bound` names the variables that hold a value when the body starts, such as its parameters.
pub(crate) fn referenced_static_locals<'a>(
    callees: KnownCallees<'a>,
    by_ref_return: bool,
    bound: &dyn Fn(&str) -> bool,
    body: &'a [Stmt],
) -> StaticLocalFacts {
    let mut scan = Scan {
        callees,
        bound,
        assigned: HashSet::new(),
        statics: HashSet::new(),
        referenced: HashSet::new(),
        method_arguments: Vec::new(),
        scope_escape: by_ref_return,
        scalar_statics: HashSet::new(),
        writes: Vec::new(),
        mixed_locals: HashSet::new(),
    };
    scan.block(body);
    if scan.scope_escape || scan.statics.is_empty() {
        return StaticLocalFacts { referenced: scan.statics, retyped: HashSet::new() };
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
    // Writes are in source order, so a local copied from a `mixed` value passes that on.
    let mut retyped = HashSet::new();
    for (name, source) in std::mem::take(&mut scan.writes) {
        if !scan.is_mixed(source) {
            continue;
        }
        if !scan.statics.contains(name) {
            scan.mixed_locals.insert(name);
        } else if scan.scalar_statics.contains(name) && !scan.referenced.contains(name) {
            retyped.insert(name.to_string());
        }
    }
    StaticLocalFacts { referenced: scan.referenced, retyped }
}

/// What a body does with its `static` locals.
#[derive(Default)]
pub(crate) struct StaticLocalFacts {
    /// Statics used as references, which need a managed cell.
    pub referenced: HashSet<String>,
    /// Statics that start as a scalar and are assigned a `mixed` value or `null`.
    pub retyped: HashSet<String>,
}

/// Returns whether a static starting as `init` has inline scalar storage a write could coerce
/// into. A constant counts: its value is not known here.
fn is_scalar_init(init: &Expr) -> bool {
    match &init.kind {
        ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::StringLiteral(_)
        | ExprKind::ConstRef(_)
        | ExprKind::ScopedConstantAccess { .. } => true,
        ExprKind::Negate(inner) => is_scalar_init(inner),
        ExprKind::BinaryOp { op: BinOp::Concat, .. } => true,
        _ => false,
    }
}

/// Walk state: the names declared `static` and the names used as references so far.
struct Scan<'a, 'b> {
    callees: KnownCallees<'a>,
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
    /// The statics whose initializer is a scalar.
    scalar_statics: HashSet<&'a str>,
    /// Writes of a name, with the expression the written value comes from.
    writes: Vec<(&'a str, &'a Expr)>,
    /// Locals already written a `mixed` value.
    mixed_locals: HashSet<&'a str>,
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
                self.assigned.insert(name);
                self.writes.push((name, value));
                self.expr(value);
            }
            StmtKind::ListUnpack { vars, value } => {
                self.writes.extend(vars.iter().map(|var| (var.as_str(), value)));
                self.assigned.extend(vars.iter().map(String::as_str));
                self.expr(value);
            }
            StmtKind::ArrayPush { array, value } => {
                self.assigned.insert(array);
                self.expr(value);
            }
            StmtKind::ConstDecl { value, .. }
            | StmtKind::StaticPropertyAssign { value, .. }
            | StmtKind::StaticPropertyArrayPush { value, .. } => self.expr(value),
            StmtKind::ArrayAssign { array, index, value } => {
                self.assigned.insert(array);
                self.expr(index);
                self.expr(value);
            }
            StmtKind::StaticPropertyArrayAssign { index, value, .. } => {
                self.expr(index);
                self.expr(value);
            }
            StmtKind::NestedArrayAssign { target, value } => {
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
                if is_scalar_init(init) {
                    self.scalar_statics.insert(name);
                }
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
                self.expr(condition);
                self.block(body);
            }
            StmtKind::For { init, condition, update, body } => {
                if let Some(init) = init {
                    self.stmt(init);
                }
                if let Some(condition) = condition {
                    self.expr(condition);
                }
                if let Some(update) = update {
                    self.stmt(update);
                }
                self.block(body);
            }
            StmtKind::Foreach { array, key_var, value_var, value_by_ref, body } => {
                self.assigned.extend(key_var.as_deref());
                self.assigned.insert(value_var);
                self.writes.extend(key_var.as_deref().map(|var| (var, array)));
                self.writes.push((value_var, array));
                if *value_by_ref {
                    self.referenced.insert(value_var.clone());
                    self.reference(array);
                }
                self.expr(array);
                self.block(body);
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
                            Some(ref_params) => self.user_arguments(name.as_str(), args, ref_params),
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
                    self.assigned.insert(name);
                    self.writes.push((name, value));
                }
                if matches!(value.kind, ExprKind::Reference(_)) {
                    self.reference(target);
                }
            }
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

    /// Returns whether `value` evidently holds `mixed` or `null`. A type only the checker can
    /// work out answers no, which leaves the static's storage as the initializer typed it.
    fn is_mixed(&self, value: &Expr) -> bool {
        match &value.kind {
            ExprKind::Null => true,
            ExprKind::Variable(name) => {
                self.mixed_locals.contains(name.as_str()) || (self.callees.mixed_param)(name)
            }
            ExprKind::ArrayAccess { array: inner, .. }
            | ExprKind::Negate(inner)
            | ExprKind::ErrorSuppress(inner)
            | ExprKind::Assignment { value: inner, .. } => self.is_mixed(inner),
            ExprKind::FunctionCall { name, .. } => {
                let key = php_symbol_key(name.trim_start_matches('\\'));
                matches!(key.as_str(), "json_decode" | "unserialize")
                    || (self.callees.returns_mixed)(name.as_str())
            }
            ExprKind::BinaryOp { left, op: BinOp::Add | BinOp::Sub | BinOp::Mul, right } => {
                self.is_mixed(left) || self.is_mixed(right)
            }
            ExprKind::Ternary { then_expr, else_expr, .. } => {
                self.is_mixed(then_expr) || self.is_mixed(else_expr)
            }
            ExprKind::ShortTernary { value, default }
            | ExprKind::NullCoalesce { value, default } => {
                self.is_mixed(value) || self.is_mixed(default)
            }
            _ => false,
        }
    }

    /// Records the local a referenced place is rooted at: binding `$a[0]` or `$o->p` by
    /// reference writes through `$a` or `$o`.
    fn reference(&mut self, place: &Expr) {
        if let Some(name) = root_local(place) {
            self.referenced.insert(name.to_string());
        }
    }

    /// Records the arguments a user function takes by reference, except those its `int`,
    /// `float`, `string` or `bool` parameters write in place. A spread argument hides which
    /// parameter the others reach, so the call is then treated like any other.
    fn user_arguments(&mut self, function: &str, args: &'a [Expr], ref_params: &[bool]) {
        if !ref_params.contains(&true) {
            return;
        }
        if args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_))) {
            return self.arguments(args, ref_params);
        }
        let tail = ref_params.last().copied().unwrap_or(false);
        for (index, arg) in args.iter().enumerate() {
            let slot = match &arg.kind {
                ExprKind::NamedArg { name, .. } => (self.callees.scalar_param)(function, ParamKey::Name(name)),
                _ => (self.callees.scalar_param)(function, ParamKey::Position(index)),
            };
            // A named argument can reach any parameter, so it counts unless it is scalar.
            let by_ref = matches!(arg.kind, ExprKind::NamedArg { .. })
                || ref_params.get(index).copied().unwrap_or(tail);
            if by_ref && !slot {
                self.reference(arg);
            }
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
        let key = php_symbol_key(method);
        let takes_references = |sig: &FunctionSig| sig.ref_params.iter().any(|by_ref| *by_ref);
        let mut declared = false;
        for class in self.callees.classes.values() {
            for sig in [class.methods.get(&key), class.static_methods.get(&key)].into_iter().flatten() {
                if takes_references(sig) {
                    return true;
                }
                declared = true;
            }
        }
        !declared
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
