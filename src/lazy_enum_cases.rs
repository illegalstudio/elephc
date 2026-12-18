//! Purpose:
//! Turns an undefined enum case read in a lazily evaluated branch into the `Error` PHP throws
//! when that branch runs, so `$c ? E::A : E::Missing` compiles and fails only if selected.
//!
//! Called from:
//! - `crate::pipeline::compile()`, after the `assert()` rewrite and before the AST optimizer
//!   and the checker.
//!
//! Key details:
//! - Only branches PHP may skip are rewritten: ternary and `?:` / `??` alternatives, the right
//!   side of `&&` / `||`, and `match` arms after the first condition. A read that always runs
//!   keeps the checker's compile-time "Undefined enum case" error.
//! - Only executable code is rewritten (top-level statements and function, method and closure
//!   bodies); class constants, property and parameter defaults keep their own deferred paths.
//! - A name is undefined only when the enum, its used traits and its implemented interfaces
//!   are all user declarations that do not declare it. Any unknown trait or interface leaves
//!   the read to the checker.

use std::collections::{HashMap, HashSet};

use crate::magic_constants::walker::{walk_expression, walk_program, Pass};
use crate::names::{Name, NameKind};
use crate::parser::ast::{
    BinOp, Expr, ExprKind, MagicConstant, Program, StaticReceiver, Stmt, StmtKind, TraitUse,
};
use crate::span::Span;

/// Rewrites undefined enum case reads in lazily evaluated branches of `program`.
pub fn apply(program: Program) -> Program {
    let mut members = Members::default();
    members.collect(&program);
    if members.enums.is_empty() {
        return program;
    }
    let mut pass = LazyBranches { members: &members, scopes: Vec::new(), param_defaults: 0 };
    walk_program(program, &mut pass)
}

/// The constant-like names one enum, trait or interface declares itself.
#[derive(Default)]
struct Declared {
    /// The declared spelling, used in PHP's error message.
    name: String,
    /// Case and constant names, compared case-sensitively as PHP does.
    names: HashSet<String>,
    /// Lowercased names of used traits and implemented or extended interfaces.
    parents: Vec<String>,
}

/// User enums, traits and interfaces keyed by lowercased name without a leading backslash.
#[derive(Default)]
struct Members {
    enums: HashMap<String, Declared>,
    others: HashMap<String, Declared>,
}

/// Normalizes a class-like name for lookup.
fn key(name: &str) -> String {
    name.trim_start_matches('\\').to_ascii_lowercase()
}

/// Lowercased names of every trait in `uses`.
fn trait_keys(uses: &[TraitUse]) -> impl Iterator<Item = String> + '_ {
    uses.iter().flat_map(|used| used.trait_names.iter().map(|name| key(name.as_str())))
}

impl Members {
    /// Records the enums, traits and interfaces declared in `stmts` and nested namespaces.
    fn collect(&mut self, stmts: &[Stmt]) {
        for stmt in stmts {
            match &stmt.kind {
                StmtKind::NamespaceBlock { body, .. } => self.collect(body),
                StmtKind::EnumDecl { name, cases, implements, trait_uses, constants, .. } => {
                    let declared = Declared {
                        name: name.trim_start_matches('\\').to_string(),
                        names: cases.iter().map(|case| case.name.clone())
                            .chain(constants.iter().map(|constant| constant.name.clone()))
                            .collect(),
                        parents: implements.iter().map(|name| key(name.as_str()))
                            .chain(trait_keys(trait_uses)).collect(),
                    };
                    self.enums.insert(key(name), declared);
                }
                StmtKind::TraitDecl { name, trait_uses, constants, .. } => {
                    let declared = Declared {
                        name: name.clone(),
                        names: constants.iter().map(|constant| constant.name.clone()).collect(),
                        parents: trait_keys(trait_uses).collect(),
                    };
                    self.others.insert(key(name), declared);
                }
                StmtKind::InterfaceDecl { name, extends, constants, .. } => {
                    let declared = Declared {
                        name: name.clone(),
                        names: constants.iter().map(|constant| constant.name.clone()).collect(),
                        parents: extends.iter().map(|name| key(name.as_str())).collect(),
                    };
                    self.others.insert(key(name), declared);
                }
                _ => {}
            }
        }
    }

    /// Returns the enum's declared name when `name` is certainly not one of its members.
    fn undefined_case(&self, receiver: &StaticReceiver, name: &str) -> Option<&str> {
        let StaticReceiver::Named(class) = receiver else { return None; };
        let declared = self.enums.get(&key(class.as_str()))?;
        let mut pending: Vec<&Declared> = vec![declared];
        let mut seen = HashSet::new();
        while let Some(current) = pending.pop() {
            if current.names.contains(name) {
                return None;
            }
            for parent in &current.parents {
                if seen.insert(parent.as_str()) {
                    // An unknown trait or interface may declare the name: leave it to the checker.
                    pending.push(self.others.get(parent)?);
                }
            }
        }
        Some(declared.name.as_str())
    }

    /// Replaces every undefined enum case read inside `expr` by its lazy `Error`.
    fn replace_in(&self, expr: Expr) -> Expr {
        walk_expression(expr, &mut UndefinedCases { members: self })
    }
}

/// Builds `throw new \Error("Undefined constant E::NAME")` as an expression.
fn undefined_constant_error(enum_name: &str, case: &str, span: Span) -> Expr {
    let message = format!("Undefined constant {enum_name}::{case}");
    Expr::new(
        ExprKind::Throw(Box::new(Expr::new(
            ExprKind::NewObject {
                class_name: Name::from_parts(NameKind::FullyQualified, vec!["Error".to_string()]),
                args: vec![Expr::new(ExprKind::StringLiteral(message), span)],
            },
            span,
        ))),
        span,
    )
}

/// Rewrites every undefined enum case read of one lazily evaluated subtree.
struct UndefinedCases<'a> {
    members: &'a Members,
}

impl Pass for UndefinedCases<'_> {
    /// Leaves magic constants to their own passes.
    fn transform_magic(&self, _span: Span, constant: MagicConstant) -> ExprKind {
        ExprKind::MagicConstant(constant)
    }

    /// Replaces an undefined enum case read by its lazy `Error`.
    fn transform_expr(&self, expr: Expr) -> Expr {
        if let ExprKind::ScopedConstantAccess { receiver, name } = &expr.kind {
            if let Some(enum_name) = self.members.undefined_case(receiver, name) {
                return undefined_constant_error(enum_name, name, expr.span);
            }
        }
        expr
    }
}

/// Finds the lazily evaluated operands of executable expressions.
struct LazyBranches<'a> {
    members: &'a Members,
    /// One entry per entered declaration: `true` for an executable body, `false` for a
    /// class-like declaration whose member initializers are not rewritten.
    scopes: Vec<bool>,
    /// Depth of parameter defaults being walked.
    param_defaults: usize,
}

impl LazyBranches<'_> {
    /// Returns whether expressions met now belong to executable code.
    fn in_executable_code(&self) -> bool {
        self.param_defaults == 0 && self.scopes.last().copied().unwrap_or(true)
    }
}

impl Pass for LazyBranches<'_> {
    /// Leaves magic constants to their own passes.
    fn transform_magic(&self, _span: Span, constant: MagicConstant) -> ExprKind {
        ExprKind::MagicConstant(constant)
    }

    /// Rewrites the skippable operands of a branch expression.
    fn transform_expr(&self, expr: Expr) -> Expr {
        if !self.in_executable_code() {
            return expr;
        }
        let members = self.members;
        let lazy = |operand: Box<Expr>| Box::new(members.replace_in(*operand));
        let kind = match expr.kind {
            ExprKind::Ternary { condition, then_expr, else_expr } => ExprKind::Ternary {
                condition,
                then_expr: lazy(then_expr),
                else_expr: lazy(else_expr),
            },
            ExprKind::ShortTernary { value, default } =>
                ExprKind::ShortTernary { value, default: lazy(default) },
            ExprKind::NullCoalesce { value, default } =>
                ExprKind::NullCoalesce { value, default: lazy(default) },
            ExprKind::BinaryOp { left, op: op @ (BinOp::And | BinOp::Or | BinOp::NullCoalesce), right } =>
                ExprKind::BinaryOp { left, op, right: lazy(right) },
            ExprKind::Match { subject, arms, default } => ExprKind::Match {
                subject,
                arms: arms.into_iter().enumerate().map(|(arm, (conditions, result))| {
                    let conditions = conditions.into_iter().enumerate()
                        .map(|(index, condition)| if arm == 0 && index == 0 {
                            condition
                        } else {
                            members.replace_in(condition)
                        })
                        .collect();
                    (conditions, members.replace_in(result))
                }).collect(),
                default: default.map(lazy),
            },
            kind => kind,
        };
        Expr { kind, span: expr.span }
    }

    fn enter_param_default(&mut self, _declared: Option<&crate::parser::ast::TypeExpr>) {
        self.param_defaults += 1;
    }

    fn leave_param_default(&mut self) {
        self.param_defaults -= 1;
    }

    fn enter_function(&mut self, _name: &str) {
        self.scopes.push(true);
    }

    fn leave_function(&mut self) {
        self.scopes.pop();
    }

    fn enter_class(&mut self, _name: &str) {
        self.scopes.push(false);
    }

    fn leave_class(&mut self) {
        self.scopes.pop();
    }

    fn enter_trait(&mut self, _name: &str) {
        self.scopes.push(false);
    }

    fn leave_trait(&mut self) {
        self.scopes.pop();
    }

    fn enter_method(&mut self, _name: &str, _type_params: &[crate::parser::ast::TypeParam]) {
        self.scopes.push(true);
    }

    fn leave_method(&mut self) {
        self.scopes.pop();
    }

    fn enter_closure(&mut self, _span: Span) {
        self.scopes.push(true);
    }

    fn leave_closure(&mut self) {
        self.scopes.pop();
    }
}
