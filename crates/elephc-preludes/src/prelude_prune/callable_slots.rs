//! Purpose:
//! Finds the string literals a program hands to declared `callable` parameters of its own
//! functions and methods, or returns from a `callable` return type, before name resolution.
//!
//! Called from:
//! - `crate::prelude_prune::usage::collect`, which records the literals in
//!   `Usage::callable_slot_literals`.
//! - `crate::gmp_prelude::program_uses_gmp` and `crate::xml_prelude::program_uses_surface`,
//!   through that set, so a literal such as `apply("gmp_abs")` injects the prelude its wrapper
//!   calls, as the call `gmp_abs(...)` would.
//!
//! Key details:
//! - Builtin callback slots are recognized elsewhere from the builtin catalog; this covers the
//!   user declarations the catalog cannot know.
//! - Callees are keyed by their last name segment, because this runs before name resolution. A
//!   call that names its class (`Text::take(...)`, `new Text(...)`) binds that class's own
//!   declaration; a call on an object (`$o->take(...)`) matches methods by name across every
//!   class. That over-approximates only for calls that pass a builtin's exact name as a string
//!   to a parameter declared `callable` somewhere under the same name.
//! - An import alias (`use A\Runner as Alias`, `use function A\apply as run`) maps an
//!   unqualified call to the imported name's key. The usage walk keeps those imports in a
//!   `CallableImports` scoped like the name resolver's (`namespace X;` resets them, a namespace
//!   block starts empty), so an alias never reaches a qualified call or another namespace.
//! - Only callees named before types count: a call through a variable (`$f("x")`) may pass
//!   ordinary text, so it injects nothing; such a prelude-backed name stops with the runtime-only
//!   builtin error and must be named directly or as `gmp_abs(...)`.
//! - A spread contributes nothing: the parameter each element binds is only known at run time,
//!   and the checker never links a prelude-backed wrapper for such a name.

use std::collections::{HashMap, HashSet};

use elephc_chopper::syntax::names::{php_symbol_key, Name, NameKind};
use elephc_chopper::syntax::parser::ast::{Expr, ExprKind, Stmt, StmtKind, TypeExpr, UseItem, UseKind};

/// One callee's declared `callable` parameters.
#[derive(Clone, Debug, Default)]
struct Slots {
    /// Positions of regular parameters declared `callable` (alone or in a union).
    positions: HashSet<usize>,
    /// Names of those parameters, for named arguments.
    names: HashSet<String>,
    /// Every regular parameter name, so a named argument not among them reaches the variadic.
    params: HashSet<String>,
    /// The first variadic position when the variadic element is declared `callable`.
    variadic_from: Option<usize>,
}

impl Slots {
    /// Merges another declaration of the same name (methods share a name across classes).
    fn merge(&mut self, other: Slots) {
        self.positions.extend(other.positions);
        self.names.extend(other.names);
        self.params.extend(other.params);
        self.variadic_from = match (self.variadic_from, other.variadic_from) {
            (Some(left), Some(right)) => Some(left.min(right)),
            (left, right) => left.or(right),
        };
    }

    /// Returns whether a positional argument at `index` binds a callable parameter.
    fn positional(&self, index: usize) -> bool {
        self.positions.contains(&index) || self.variadic_from.is_some_and(|from| index >= from)
    }

    /// Returns whether a named argument binds a callable parameter (or a callable variadic).
    fn named(&self, name: &str) -> bool {
        self.names.contains(name) || (self.variadic_from.is_some() && !self.params.contains(name))
    }
}

/// The callable parameter table of one program, by callee key.
#[derive(Clone, Debug, Default)]
pub struct UserCallableSlots {
    functions: HashMap<String, Slots>,
    methods: HashMap<String, Slots>,
    /// Every method a class-like declares in its own body, keyed by (class, method), with its
    /// callable slots when it has any: a call that names its class (`Text::take(...)`,
    /// `new Text(...)`) binds that declaration, not a same-named method of another class.
    class_methods: HashMap<(String, String), Option<Slots>>,
}

/// The import aliases in scope at one point of the usage walk, by alias key.
///
/// Only an alias spelled differently from the imported name's last segment is kept: a plain
/// `use A\Runner;` already maps `Runner` to the key every lookup uses.
#[derive(Clone, Debug, Default)]
pub struct CallableImports {
    /// `use A\Runner as Alias`: `alias` to `runner`.
    classes: HashMap<String, String>,
    /// `use function A\apply as run`: `run` to `apply`.
    functions: HashMap<String, String>,
}

impl CallableImports {
    /// Adds the aliases of one `use` statement to the scope that follows it.
    pub fn register(&mut self, imports: &[UseItem]) {
        for import in imports {
            let alias = php_symbol_key(&import.alias);
            let target = callee_key(import.name.as_str());
            if alias == target {
                continue;
            }
            match import.kind {
                UseKind::Class => {
                    self.classes.insert(alias, target);
                }
                UseKind::Function => {
                    self.functions.insert(alias, target);
                }
                UseKind::Const => {}
            }
        }
    }

    /// Returns the key an unqualified name imported through `table` stands for.
    fn resolve(table: &HashMap<String, String>, name: &Name) -> String {
        let key = callee_key(name.as_str());
        if name.kind != NameKind::Unqualified {
            return key;
        }
        table.get(&key).cloned().unwrap_or(key)
    }
}

impl UserCallableSlots {
    /// Collects every function and method declaration with a parameter declared `callable`.
    pub fn from_program(program: &[Stmt]) -> Self {
        let mut slots = Self::default();
        slots.collect(program);
        slots
    }

    /// Returns whether the program declares no callable parameter at all.
    pub fn is_empty(&self) -> bool {
        self.functions.is_empty() && self.methods.is_empty()
    }

    /// Walks the declarations a program can hold at statement level.
    fn collect(&mut self, stmts: &[Stmt]) {
        for stmt in stmts {
            match &stmt.kind {
                StmtKind::FunctionDecl { name, params, variadic, variadic_type, .. } => {
                    if let Some(slots) = slots_for(params, variadic.is_some(), variadic_type.as_ref()) {
                        let key = callee_key(name);
                        self.functions.entry(key).or_default().merge(slots);
                    }
                }
                StmtKind::ClassDecl { name, methods, .. }
                | StmtKind::EnumDecl { name, methods, .. }
                | StmtKind::InterfaceDecl { name, methods, .. }
                | StmtKind::TraitDecl { name, methods, .. } => {
                    for method in methods {
                        let slots = slots_for(
                            &method.params, method.variadic.is_some(), method.variadic_type.as_ref(),
                        );
                        let key = (callee_key(name), php_symbol_key(&method.name));
                        if let Some(slots) = &slots {
                            self.methods.entry(key.1.clone()).or_default().merge(slots.clone());
                        }
                        // A redeclared class keeps the union, as the name-keyed table does.
                        match (self.class_methods.entry(key).or_insert(None), slots) {
                            (Some(existing), Some(slots)) => existing.merge(slots),
                            (entry @ None, Some(slots)) => *entry = Some(slots),
                            (_, None) => {}
                        }
                    }
                }
                StmtKind::NamespaceBlock { body, .. }
                | StmtKind::Synthetic(body)
                | StmtKind::IncludeOnceGuard { body, .. } => self.collect(body),
                _ => {}
            }
        }
    }

    /// Records the literals one call hands to callable parameters of a user function, through
    /// the function import alias in scope when the name is unqualified.
    pub fn function_call(
        &self,
        name: &Name,
        imports: &CallableImports,
        args: &[Expr],
        out: &mut HashSet<String>,
    ) {
        let key = CallableImports::resolve(&imports.functions, name);
        if let Some(slots) = self.functions.get(&key) {
            record_arguments(slots, args, out);
        }
    }

    /// Records the literals one call hands to callable parameters of a user method; `new`
    /// reaches `__construct`.
    pub fn method_call(&self, method: &str, args: &[Expr], out: &mut HashSet<String>) {
        if let Some(slots) = self.methods.get(&php_symbol_key(method)) {
            record_arguments(slots, args, out);
        }
    }

    /// Records the literals one call with a named class (`Text::take(...)`, `new Text(...)`)
    /// hands to callable parameters. When that class declares the method itself, only its own
    /// declaration counts; an inherited or trait method, or `self`/`static`/`parent`, falls back
    /// to every method of that name. An unqualified class name goes through the class import
    /// alias in scope first.
    pub fn class_method_call(
        &self,
        class: &Name,
        imports: &CallableImports,
        method: &str,
        args: &[Expr],
        out: &mut HashSet<String>,
    ) {
        let class_key = CallableImports::resolve(&imports.classes, class);
        if !matches!(class_key.as_str(), "self" | "static" | "parent") {
            if let Some(slots) = self.class_methods.get(&(class_key, php_symbol_key(method))) {
                if let Some(slots) = slots {
                    record_arguments(slots, args, out);
                }
                return;
            }
        }
        self.method_call(method, args, out);
    }
}

/// Builds the slots of one parameter list, or `None` when nothing in it is callable.
fn slots_for(
    params: &[(String, Option<TypeExpr>, Option<Expr>, bool)],
    has_variadic: bool,
    variadic_type: Option<&TypeExpr>,
) -> Option<Slots> {
    let mut slots = Slots::default();
    for (index, (name, hint, _, _)) in params.iter().enumerate() {
        slots.params.insert(name.clone());
        if hint.as_ref().is_some_and(TypeExpr::declares_callable) {
            slots.positions.insert(index);
            slots.names.insert(name.clone());
        }
    }
    if has_variadic && variadic_type.is_some_and(TypeExpr::declares_callable) {
        slots.variadic_from = Some(params.len());
    }
    (!slots.positions.is_empty() || slots.variadic_from.is_some()).then_some(slots)
}

/// Keys a function by its last name segment, case-insensitively, as an unresolved call names it.
fn callee_key(name: &str) -> String {
    php_symbol_key(name.trim_start_matches('\\').rsplit('\\').next().unwrap_or(name))
}

/// Records the literal names a call's arguments hand to the callee's callable parameters.
fn record_arguments(slots: &Slots, args: &[Expr], out: &mut HashSet<String>) {
    for (index, arg) in args.iter().enumerate() {
        match &arg.kind {
            ExprKind::NamedArg { name, value } if slots.named(name) => record_literal(value, out),
            ExprKind::NamedArg { .. } => {}
            // A spread element binds a parameter only at run time; the checker records such a
            // name only when its wrapper needs no prelude, so none is injected for it here.
            ExprKind::Spread(_) => {}
            _ if slots.positional(index) => record_literal(arg, out),
            _ => {}
        }
    }
}

/// Records one string literal naming a function (a `Class::method` string names no function),
/// through the arms of a conditional, an assignment to a plain variable or a property, or `@`,
/// which all evaluate to it.
///
/// A callable string is fully qualified, so only one leading `\` is dropped: a namespaced name
/// such as `"Vendor\\xml_parser_create"` names a user function, never the global builtin.
pub fn record_literal(expr: &Expr, out: &mut HashSet<String>) {
    match &expr.kind {
        // An assignment to a plain variable or a property and `@` evaluate to their inner
        // value. An element write is not looked through: before types its base may be a
        // string, and a string-offset write evaluates to the one byte it stored.
        ExprKind::Assignment { target, value, result_target: None, .. }
            if matches!(target.kind, ExprKind::Variable(_)) =>
        {
            record_literal(value, out)
        }
        ExprKind::Assignment { target, value, .. }
            if matches!(
                target.kind,
                ExprKind::PropertyAccess { .. } | ExprKind::DynamicPropertyAccess { .. }
            ) =>
        {
            record_literal(value, out)
        }
        ExprKind::ErrorSuppress(inner) => record_literal(inner, out),
        ExprKind::Ternary { then_expr, else_expr, .. } => {
            record_literal(then_expr, out);
            record_literal(else_expr, out);
        }
        ExprKind::ShortTernary { value, default } | ExprKind::NullCoalesce { value, default } => {
            record_literal(value, out);
            record_literal(default, out);
        }
        ExprKind::Match { arms, default, .. } => {
            for (_, result) in arms {
                record_literal(result, out);
            }
            if let Some(default) = default {
                record_literal(default, out);
            }
        }
        ExprKind::StringLiteral(_) | ExprKind::BinaryOp { .. } => {
            // A concatenation of literals folds to one name before type checking sees it.
            let Some(text) = super::usage::folded_concat_literal(expr) else {
                return;
            };
            let Some(name) = elephc_chopper::syntax::names::literal_symbol_name(&text) else {
                return;
            };
            let name = name.strip_prefix('\\').unwrap_or(&name);
            if !name.is_empty() && !name.contains("::") {
                out.insert(php_symbol_key(name));
            }
        }
        _ => {}
    }
}


