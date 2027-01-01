//! Purpose:
//! Finds the `--web` request superglobals a program may pass whole to a by-reference
//! parameter. Those are stored as boxed Mixed cells, like ordinary globals, so the callee's
//! reference and every read of the superglobal share one storage.
//!
//! Called from:
//! - `crate::types::result::check_with_target_and_options()`, before the program is checked.
//!
//! Key details:
//! - Only a parameter with a declared type reads a boxed cell. An untyped one takes the
//!   superglobal's hash layout, so it binds the symbol itself and needs no box.
//! - The scan is syntactic and deliberately over-approximates: a superglobal boxed without
//!   need only loses its fixed hash layout, a missed one would be passed as a copy.
//! - An alias of a boxed superglobal (`$x = &$_GET`) is bound to the whole cell, so passing
//!   the alias to a typed by-reference parameter boxes the superglobal it names too.
//! - A call through a value (`$f(...)`) may reach any by-reference parameter of the program.

use std::cell::RefCell;
use std::collections::HashSet;

use crate::magic_constants::walker::{walk_program, Pass};
use crate::parser::ast::{Expr, ExprKind, MagicConstant, Program, Stmt, StmtKind, TypeExpr};
use crate::span::Span;

use super::is_superglobal;

/// What the walk has seen of by-reference declarations and superglobal arguments.
#[derive(Default)]
struct Facts {
    /// Keys of the functions that declare a by-reference parameter.
    functions: HashSet<String>,
    /// Keys of the methods that declare a by-reference parameter.
    methods: HashSet<String>,
    /// Whether any function, method or closure declares a by-reference parameter.
    any_by_ref: bool,
    /// `(callee, position, variable)` for every variable written as a call argument.
    calls: Vec<(Callee, usize, String)>,
    /// `(alias, source)` for every variable the program aliases by reference.
    aliases: Vec<(String, String)>,
}

/// How a call names what it runs.
#[derive(Clone)]
enum Callee {
    Function(String),
    Method(String),
    Value,
}

/// The walker hook that fills [`Facts`].
#[derive(Default)]
struct Scan(RefCell<Facts>);

/// Returns whether a parameter list, fixed or variadic, takes anything by typed reference.
fn takes_reference(
    params: &[(String, Option<TypeExpr>, Option<Expr>, bool)],
    variadic_by_ref: bool,
    variadic_type: &Option<TypeExpr>,
) -> bool {
    (variadic_by_ref && variadic_type.is_some())
        || params.iter().any(|(_, ty, _, by_ref)| *by_ref && ty.is_some())
}

impl Scan {
    /// Records the variables written directly as arguments of one call.
    fn call(&self, callee: Callee, args: &[Expr]) {
        for (position, arg) in args.iter().enumerate() {
            let value = match &arg.kind {
                ExprKind::NamedArg { value, .. } => value,
                _ => arg,
            };
            if let ExprKind::Variable(name) = &value.kind {
                self.0.borrow_mut().calls.push((callee.clone(), position, name.clone()));
            }
        }
    }
}

impl Pass for Scan {
    /// Leaves a magic constant as written; this walk only reads.
    fn transform_magic(&self, _span: Span, mc: MagicConstant) -> ExprKind {
        ExprKind::MagicConstant(mc)
    }

    /// Records which functions and methods declare by-reference parameters.
    fn transform_stmt(&self, stmt: Stmt) -> Stmt {
        let mut facts = self.0.borrow_mut();
        match &stmt.kind {
            StmtKind::FunctionDecl { name, params, variadic_by_ref, variadic_type, .. } => {
                if takes_reference(params, *variadic_by_ref, variadic_type) {
                    facts.any_by_ref = true;
                    facts.functions.insert(crate::names::php_symbol_key(name));
                }
            }
            StmtKind::ClassDecl { methods, .. }
            | StmtKind::TraitDecl { methods, .. }
            | StmtKind::InterfaceDecl { methods, .. }
            | StmtKind::EnumDecl { methods, .. } => {
                for method in methods {
                    if takes_reference(&method.params, method.variadic_by_ref, &method.variadic_type) {
                        facts.any_by_ref = true;
                        facts.methods.insert(crate::names::php_symbol_key(&method.name));
                    }
                }
            }
            StmtKind::RefAssign { target, source } => {
                if let ExprKind::Variable(name) = &source.kind {
                    facts.aliases.push((target.clone(), name.clone()));
                }
            }
            _ => {}
        }
        drop(facts);
        stmt
    }

    /// Records closure declarations and the superglobals each call passes.
    fn transform_expr(&self, expr: Expr) -> Expr {
        match &expr.kind {
            ExprKind::Closure { params, variadic_by_ref, variadic_type, .. } => {
                if takes_reference(params, *variadic_by_ref, variadic_type) {
                    self.0.borrow_mut().any_by_ref = true;
                }
            }
            ExprKind::FunctionCall { name, args } => {
                self.call(Callee::Function(crate::names::php_symbol_key(name.as_str())), args);
            }
            ExprKind::MethodCall { method, args, .. }
            | ExprKind::NullsafeMethodCall { method, args, .. }
            | ExprKind::StaticMethodCall { method, args, .. } => {
                self.call(Callee::Method(crate::names::php_symbol_key(method)), args);
            }
            ExprKind::NewObject { args, .. } => {
                self.call(Callee::Method("__construct".to_string()), args);
            }
            ExprKind::ClosureCall { args, .. }
            | ExprKind::ExprCall { args, .. }
            | ExprKind::NewDynamic { args, .. }
            | ExprKind::NullsafeDynamicMethodCall { args, .. } => {
                self.call(Callee::Value, args);
            }
            _ => {}
        }
        expr
    }
}

/// Adds to `names` every variable that one of them was bound to by reference, at any depth.
///
/// Names are matched across scopes, which only ever boxes a superglobal without need.
fn follow_aliases(names: &mut HashSet<String>, aliases: &[(String, String)]) {
    loop {
        let before = names.len();
        for (alias, source) in aliases {
            if names.contains(alias) {
                names.insert(source.clone());
            }
        }
        if names.len() == before {
            return;
        }
    }
}

/// Returns the superglobals some call of `program` may bind to a by-reference parameter.
pub fn reference_bound_superglobals(program: &Program) -> HashSet<String> {
    let mut scan = Scan::default();
    // The walker rebuilds what it visits, so it gets a copy of the program.
    walk_program(program.clone(), &mut scan);
    let facts = scan.0.into_inner();
    let mut bound: HashSet<String> = facts
        .calls
        .iter()
        .filter(|(callee, _, _)| match callee {
            Callee::Function(key) => facts.functions.contains(key),
            Callee::Method(key) => facts.methods.contains(key),
            Callee::Value => facts.any_by_ref,
        })
        .map(|(_, _, name)| name.clone())
        .collect();
    follow_aliases(&mut bound, &facts.aliases);
    bound.retain(|name| is_superglobal(name));
    bound
}
