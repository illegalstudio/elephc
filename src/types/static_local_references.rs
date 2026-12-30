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
//! - The cell holds a boxed `Mixed`, with one exception: a static whose every reference use is an
//!   argument for an `int &`, `float &`, `string &` or `bool &` parameter gets a cell with that raw
//!   payload, which the callee can address. The checker then holds every other store to that
//!   exact type (`Checker::require_exact_static_store`), so no write changes what the cell holds.
//! - The scan over-approximates. A name it reports without need only costs an indirection; one
//!   it missed would lose writes, so every statement kind is listed and an unknown callee counts.
//! - The checker and lowering share it so that a static with a reference cell is also typed for
//!   values that a write through another name stored in it.

use std::collections::{HashMap, HashSet};

use crate::names::php_symbol_key;
use crate::parser::ast::{ArrayEntry, Expr, ExprKind, Stmt, StmtKind, TypeExpr};
use crate::types::checker::loop_storage::visit_child_expressions;
use crate::types::{ClassInfo, FunctionSig, PhpType};

/// Call-shaped language constructs that read their operands without taking a reference.
const READING_CONSTRUCTS: &[&str] = &["isset", "empty", "exit", "die"];

/// Builtins that can take references to, or rebind, arbitrary locals of the calling scope.
const SCOPE_BUILTINS: &[&str] = &["eval", "extract", "parse_str"];

/// The declared parameters of one callee.
#[derive(Clone)]
pub(crate) struct CalleeParams<'a> {
    /// The by-reference flags. A by-reference variadic parameter is the last flag.
    by_ref: &'a [bool],
    names: Vec<&'a str>,
    /// The written type of each parameter, as far as it is known.
    types: &'a [Option<TypeExpr>],
}

impl<'a> CalleeParams<'a> {
    /// Describes a declaration that has no resolved signature yet.
    pub(crate) fn declared(names: &'a [String], types: &'a [Option<TypeExpr>], by_ref: &'a [bool]) -> Self {
        Self { by_ref, names: names.iter().map(String::as_str).collect(), types }
    }

    /// Describes a resolved signature.
    pub(crate) fn of_signature(sig: &'a FunctionSig) -> Self {
        Self {
            by_ref: &sig.ref_params,
            names: sig.params.iter().map(|(name, _)| name.as_str()).collect(),
            types: &sig.param_type_exprs,
        }
    }

    /// Returns the position of the parameter argument `index` binds to.
    fn position(&self, index: usize, arg: &Expr) -> Option<usize> {
        match &arg.kind {
            ExprKind::NamedArg { name, .. } => self.names.iter().position(|param| param == name),
            _ => Some(index),
        }
    }

    /// Returns whether argument `index` binds to a declared by-value parameter.
    fn takes_value(&self, index: usize, arg: &Expr) -> bool {
        self.position(index, arg).and_then(|position| self.by_ref.get(position)) == Some(&false)
    }

    /// Returns the raw scalar payload the by-reference parameter bound to argument `index`
    /// addresses, or `None` when it accepts a boxed cell or cannot be told.
    fn scalar_payload(&self, index: usize, arg: &Expr) -> Option<PhpType> {
        let position = self.position(index, arg)?;
        if !self.by_ref.get(position).copied().unwrap_or(false) {
            return None;
        }
        match self.types.get(position)?.as_ref()? {
            TypeExpr::Int => Some(PhpType::Int),
            TypeExpr::Float => Some(PhpType::Float),
            TypeExpr::Str => Some(PhpType::Str),
            TypeExpr::Bool => Some(PhpType::Bool),
            _ => None,
        }
    }
}

/// The callables a scanned body can name, as far as its caller has resolved them.
#[derive(Clone, Copy)]
pub(crate) struct KnownCallees<'a> {
    /// The parameters of a user function, or `None` when it is not known.
    pub function_params: &'a dyn Fn(&str) -> Option<CalleeParams<'a>>,
    pub classes: &'a HashMap<String, ClassInfo>,
}

/// Returns the static locals of `body` that need a reference cell as persistent storage, with
/// the type of the cell's payload: a raw scalar, or `Mixed` for a boxed value.
///
/// `by_ref_return` says that the body returns by reference, which can hand out any of them.
/// `bound` names the variables that hold a value when the body starts, such as its parameters.
pub(crate) fn referenced_static_locals<'a>(
    callees: KnownCallees<'a>,
    by_ref_return: bool,
    bound: &dyn Fn(&str) -> bool,
    body: &'a [Stmt],
) -> HashMap<String, PhpType> {
    let mut scan = Scan {
        callees,
        bound,
        assigned: HashSet::new(),
        statics: HashMap::new(),
        referenced: HashMap::new(),
        opaque_writes: HashSet::new(),
        stepped: HashSet::new(),
        method_arguments: Vec::new(),
        depth: 0,
        scope_escape: by_ref_return,
    };
    scan.block(body);
    if scan.scope_escape || scan.statics.is_empty() {
        return scan.statics.into_keys().map(|name| (name, PhpType::Mixed)).collect();
    }
    // Resolved last: a method name is looked up in every class, which few bodies need.
    for (method, args) in std::mem::take(&mut scan.method_arguments) {
        let passes_static = args
            .iter()
            .filter_map(root_local)
            .any(|name| scan.statics.contains_key(name));
        if passes_static && scan.a_method_takes_references(method) {
            for (index, arg) in args.iter().enumerate() {
                let payload = scan.method_payload(method, index, args).filter(|_| {
                    // A receiver that may take the argument by value does not constrain what the
                    // body stores in the static, so a raw cell must not either.
                    !scan.a_method_takes_value(method, index, args)
                        || root_local(arg).is_some_and(|name| {
                            !scan.assigned.contains(name) && !scan.stepped.contains(name)
                        })
                });
                scan.reference_argument(arg, payload);
            }
        }
    }
    let Scan { statics, referenced, opaque_writes, stepped, .. } = scan;
    referenced
        .into_iter()
        .filter_map(|(name, payload)| {
            let initial = statics.get(&name)?;
            // A step can turn a string into a number, so it does not keep the payload type.
            let keeps_payload = initial.as_ref() == Some(&payload)
                && !opaque_writes.contains(&name)
                && !(payload == PhpType::Str && stepped.contains(name.as_str()));
            Some((name, if keeps_payload { payload } else { PhpType::Mixed }))
        })
        .collect()
}

/// Returns the scalar type a `static` initializer gives a raw cell, judged on its syntax alone
/// so that the checker and lowering agree.
fn scalar_initializer(init: &Expr) -> Option<PhpType> {
    match &init.kind {
        ExprKind::IntLiteral(_) => Some(PhpType::Int),
        ExprKind::FloatLiteral(_) => Some(PhpType::Float),
        ExprKind::StringLiteral(_) => Some(PhpType::Str),
        ExprKind::BoolLiteral(_) => Some(PhpType::Bool),
        ExprKind::Negate(inner) => {
            scalar_initializer(inner).filter(|ty| matches!(ty, PhpType::Int | PhpType::Float))
        }
        _ => None,
    }
}

/// Walk state: the names declared `static` and the names used as references so far.
struct Scan<'a, 'b> {
    callees: KnownCallees<'a>,
    /// Whether a name holds a value when the body starts.
    bound: &'b dyn Fn(&str) -> bool,
    /// Names written so far, in source order.
    assigned: HashSet<&'a str>,
    /// The declared statics, with the scalar type of an initializer that can use a raw cell.
    statics: HashMap<String, Option<PhpType>>,
    /// The names used as references, with the payload every use so far can address.
    referenced: HashMap<String, PhpType>,
    /// Names written by a statement that is not checked against a raw cell's payload.
    opaque_writes: HashSet<String>,
    /// Names incremented or decremented.
    stepped: HashSet<&'a str>,
    /// Calls to a method known only by name, with the arguments it may take by reference.
    method_arguments: Vec<(&'a str, &'a [Expr])>,
    /// Set when code this scan does not see can reach any local by name or by reference.
    scope_escape: bool,
    /// How many blocks enclose the current statement.
    depth: usize,
}

impl<'a> Scan<'a, '_> {
    /// Walks a statement list.
    fn block(&mut self, body: &'a [Stmt]) {
        self.depth += 1;
        for stmt in body {
            self.stmt(stmt);
        }
        self.depth -= 1;
    }

    /// Records a use of `name` that needs a boxed cell.
    fn boxed(&mut self, name: &str) {
        self.referenced.insert(name.to_string(), PhpType::Mixed);
    }

    /// Records a write of `name` whose value no assignment check sees.
    fn opaque_write(&mut self, name: &'a str) {
        self.assigned.insert(name);
        self.opaque_writes.insert(name.to_string());
    }

    /// Records one by-reference argument. `payload` is the raw scalar its parameter addresses.
    fn reference_argument(&mut self, arg: &Expr, payload: Option<PhpType>) {
        let mut place = arg;
        while let ExprKind::NamedArg { value, .. } | ExprKind::ErrorSuppress(value) = &place.kind {
            place = value;
        }
        let (Some(payload), ExprKind::Variable(name)) = (payload, &place.kind) else {
            return self.reference(arg);
        };
        match self.referenced.get(name) {
            Some(known) if *known != payload => self.boxed(name),
            _ => { self.referenced.insert(name.clone(), payload); }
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
                    self.boxed(name);
                }
                self.assigned.insert(name);
                self.expr(value);
            }
            StmtKind::ListUnpack { vars, value } => {
                for var in vars {
                    self.opaque_write(var);
                }
                self.expr(value);
            }
            StmtKind::ArrayPush { array, value } => {
                self.opaque_write(array);
                self.expr(value);
            }
            StmtKind::ConstDecl { value, .. }
            | StmtKind::StaticPropertyAssign { value, .. }
            | StmtKind::StaticPropertyArrayPush { value, .. } => self.expr(value),
            StmtKind::ArrayAssign { array, index, value } => {
                self.opaque_write(array);
                self.expr(index);
                self.expr(value);
            }
            StmtKind::StaticPropertyArrayAssign { index, value, .. } => {
                self.expr(index);
                self.expr(value);
            }
            StmtKind::NestedArrayAssign { target, value } => {
                if let Some(name) = root_local(target) {
                    self.opaque_writes.insert(name.to_string());
                }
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
                self.boxed(target);
                self.reference(source);
                self.expr(source);
            }
            StmtKind::StaticVar { name, init } => {
                // Declaring a name that already has a value rebinds it to the static's storage.
                if (self.bound)(name) || self.assigned.contains(name.as_str()) {
                    self.boxed(name);
                }
                // A raw cell also needs its one declaration to run before every other use.
                let scalar = scalar_initializer(init)
                    .filter(|_| self.depth == 1
                        && !self.statics.contains_key(name)
                        && !self.referenced.contains_key(name)
                        && !self.stepped.contains(name.as_str()));
                // A buffer cannot be boxed, so a cell cannot hold it.
                if !matches!(init.kind, ExprKind::BufferNew { .. }) {
                    self.statics.insert(name.clone(), scalar);
                }
                self.expr(init);
            }
            // `global $x` rebinds the name to the program's variable.
            StmtKind::Global { vars } => {
                for var in vars {
                    self.boxed(var);
                }
            }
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
                if let Some(key_var) = key_var {
                    self.opaque_write(key_var);
                }
                self.opaque_write(value_var);
                if *value_by_ref {
                    self.boxed(value_var);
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
                    if let Some(variable) = &catch.variable {
                        self.opaque_writes.insert(variable.clone());
                    }
                    self.block(&catch.body);
                }
                if let Some(body) = finally_body {
                    self.block(body);
                }
            }
            StmtKind::IncludeOnceGuard { body, .. }
            | StmtKind::NamespaceBlock { body, .. } => self.block(body),
            // Several statements in place of one (`static $a = 1, $b = 2;`), not a nested block.
            StmtKind::Synthetic(body) => {
                for stmt in body {
                    self.stmt(stmt);
                }
            }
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
                            self.boxed(name);
                        }
                    }
                } else if !READING_CONSTRUCTS.contains(&key.as_str()) {
                    match crate::builtins::registry::lookup(&key) {
                        Some(def) => self.arguments(args, &CalleeParams {
                            by_ref: &def.ref_params, names: Vec::new(), types: &[],
                        }),
                        None => match (self.callees.function_params)(name.as_str()) {
                            Some(params) => self.arguments(args, &params),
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
            ExprKind::NewObject { class_name, args } => {
                // `new C` names its constructor exactly.
                let classes = self.callees.classes;
                match classes.get(class_name.as_str()).and_then(|class| class.methods.get("__construct")) {
                    Some(sig) => self.arguments(args, &CalleeParams::of_signature(sig)),
                    None => self.method_arguments.push(("__construct", args)),
                }
            }
            ExprKind::NewGeneric { args, .. }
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
                for name in capture_refs {
                    self.boxed(name);
                }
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
                }
                if matches!(value.kind, ExprKind::Reference(_)) {
                    self.reference(target);
                }
            }
            ExprKind::PreIncrement(name)
            | ExprKind::PostIncrement(name)
            | ExprKind::PreDecrement(name)
            | ExprKind::PostDecrement(name) => {
                self.stepped.insert(name);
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

    /// Records the local a referenced place is rooted at: binding `$a[0]` or `$o->p` by
    /// reference writes through `$a` or `$o`.
    fn reference(&mut self, place: &Expr) {
        if let Some(name) = root_local(place) {
            self.boxed(name);
        }
    }

    /// Records the arguments passed by reference to a callee with known parameters.
    ///
    /// Positions are only matched for plain positional calls; otherwise one by-reference
    /// parameter makes every argument count. A position past the flags belongs to a variadic
    /// tail, which the last flag describes.
    fn arguments(&mut self, args: &[Expr], params: &CalleeParams<'_>) {
        let ref_params = params.by_ref;
        if !ref_params.contains(&true) {
            return;
        }
        let tail = ref_params.last().copied().unwrap_or(false);
        let positional = args
            .iter()
            .all(|arg| !matches!(arg.kind, ExprKind::NamedArg { .. } | ExprKind::Spread(_)));
        for (index, arg) in args.iter().enumerate() {
            if !positional || ref_params.get(index).copied().unwrap_or(tail) {
                let payload = if has_spread(args) { None } else { params.scalar_payload(index, arg) };
                self.reference_argument(arg, payload);
            }
        }
    }

    /// Records every argument of a call whose callee is not known here.
    fn unknown_arguments(&mut self, args: &[Expr]) {
        for arg in args {
            self.reference(arg);
        }
    }

    /// Returns the raw scalar payload that argument `index` of a call to `method` is addressed
    /// with, if every known method of that name that takes it by reference declares the same one.
    fn method_payload(&self, method: &str, index: usize, args: &[Expr]) -> Option<PhpType> {
        if has_spread(args) {
            return None;
        }
        let key = php_symbol_key(method);
        let mut payloads = self.callees.classes.values()
            .flat_map(|class| [class.methods.get(&key), class.static_methods.get(&key)])
            .flatten()
            .map(CalleeParams::of_signature)
            .filter(|params| !params.takes_value(index, &args[index]))
            .map(|params| params.scalar_payload(index, &args[index]));
        let first = payloads.next()??;
        payloads.all(|payload| payload.as_ref() == Some(&first)).then_some(first)
    }

    /// Returns whether a call to `method` may pass argument `index` by value: a known method of
    /// that name does, or a class handles unknown methods with a magic method.
    fn a_method_takes_value(&self, method: &str, index: usize, args: &[Expr]) -> bool {
        let key = php_symbol_key(method);
        self.callees.classes.values().any(|class| {
            class.methods.contains_key("__call")
                || class.static_methods.contains_key("__callstatic")
                || [class.methods.get(&key), class.static_methods.get(&key)]
                    .into_iter()
                    .flatten()
                    .any(|sig| CalleeParams::of_signature(sig).takes_value(index, &args[index]))
        })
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

/// Returns whether an argument list unpacks a value, which hides the later positions.
fn has_spread(args: &[Expr]) -> bool {
    args.iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_)))
}
