//! Purpose:
//! Rewrites `foreach ($object as $key => &$value)` over a named user class into a by-reference
//! loop over the object's visible properties with a write-back of every changed value.
//!
//! Called from:
//! - `crate::generics::monomorphize`, as the fifth kind of fixpoint work: the checker records the
//!   statement spans (`Checker::by_ref_object_foreach_sites`), this pass rewrites them and the
//!   program is checked again.
//!
//! Key details:
//! - php iterates the properties visible from the loop's scope by reference. A declared property
//!   lives in a fixed typed slot of the instance, which a reference cell cannot share, so the loop
//!   walks `get_object_vars()` (the same projection a by-value loop uses) by reference and each
//!   iteration ends by assigning `$value` back through `$object->{$name}` when it changed.
//! - The write-back sits in a `finally`, so `continue`, `break`, `return` and a thrown exception
//!   all publish the last value. The assignment goes through the ordinary dynamic property write,
//!   so a typed property coerces the value or throws `TypeError`, a readonly property throws, and
//!   a private or protected property is reachable exactly where the loop is.
//! - The statement keeps its span on the inner `foreach`, which is the loop the checker's
//!   span-keyed storage tables describe; every other node gets a distinct point span inside the
//!   `foreach` keyword so no table keyed by span sees two nodes at one position.

use std::cell::Cell;
use std::collections::BTreeSet;

use crate::magic_constants::walker::{walk_program, Pass};
use crate::names::{Name, NameKind};
use crate::parser::ast::{BinOp, CatchClause, Expr, ExprKind, MagicConstant, Program, Stmt, StmtKind};
use crate::span::Span;

/// Rewrites every recorded by-reference object `foreach` and returns how many it rewrote.
pub fn rewrite_by_ref_object_foreach(
    program: Program,
    sites: &BTreeSet<Span>,
) -> (Program, usize) {
    if sites.is_empty() {
        return (program, 0);
    }
    let mut pass = Rewrite {
        sites,
        rewritten: Cell::new(0),
    };
    let program = walk_program(program, &mut pass);
    let rewritten = pass.rewritten.get();
    (program, rewritten)
}

/// Pass state: the statement spans to rewrite and the running count.
struct Rewrite<'a> {
    sites: &'a BTreeSet<Span>,
    rewritten: Cell<usize>,
}

impl Pass for Rewrite<'_> {
    /// Keeps magic constants, which earlier pipeline phases have already substituted.
    fn transform_magic(&self, _span: Span, mc: MagicConstant) -> ExprKind {
        ExprKind::MagicConstant(mc)
    }

    /// Replaces one recorded by-reference `foreach` once its body has been rebuilt.
    fn transform_stmt(&self, stmt: Stmt) -> Stmt {
        let StmtKind::Foreach { value_by_ref: true, .. } = &stmt.kind else {
            return stmt;
        };
        if !self.sites.contains(&stmt.span) {
            return stmt;
        }
        self.rewritten.set(self.rewritten.get() + 1);
        rewrite_one(stmt)
    }
}

/// A point span next to `base`, distinct from every real node (the `foreach` keyword has no nodes).
fn nearby(base: Span, offset: u32) -> Span {
    Span::new_in_source(base.line, base.col + offset, base.source_id())
}

/// Builds an expression node at `span`.
fn expr(kind: ExprKind, span: Span) -> Expr {
    Expr::new(kind, span)
}

/// Builds a statement node at `span`.
fn stmt(kind: StmtKind, span: Span) -> Stmt {
    Stmt::new(kind, span)
}

/// Builds `$name`.
fn var(name: &str, span: Span) -> Expr {
    expr(ExprKind::Variable(name.to_string()), span)
}

/// Builds `$object->{$key}` as a dynamic property access.
fn dynamic_property(object: &str, key: &str, span: Span) -> Expr {
    expr(
        ExprKind::DynamicPropertyAccess {
            object: Box::new(var(object, span)),
            property: Box::new(var(key, span)),
        },
        span,
    )
}

/// Rewrites one `foreach` statement (see the module comment for the shape).
fn rewrite_one(original: Stmt) -> Stmt {
    let span = original.span;
    let StmtKind::Foreach {
        array,
        key_var,
        value_var,
        body,
        ..
    } = original.kind
    else {
        return original;
    };
    let tag = format!("{}_{}_{}", span.line, span.col, span.source_id());
    let object = format!("__elephc_fe_obj_{tag}");
    let vars = format!("__elephc_fe_vars_{tag}");
    let key = format!("__elephc_fe_key_{tag}");

    let object_assign = stmt(
        StmtKind::Assign {
            name: object.clone(),
            value: array,
        },
        nearby(span, 1),
    );
    let get_vars = expr(
        ExprKind::FunctionCall {
            name: Name::from_parts(NameKind::FullyQualified, vec!["get_object_vars".to_string()]),
            args: vec![var(&object, nearby(span, 2))],
        },
        nearby(span, 3),
    );
    let vars_assign = stmt(
        StmtKind::Assign {
            name: vars.clone(),
            value: get_vars,
        },
        nearby(span, 4),
    );

    // `if ($value !== $object->{$key}) { $object->{$key} = $value; }`
    let changed = expr(
        ExprKind::BinaryOp {
            left: Box::new(var(&value_var, nearby(span, 5))),
            op: BinOp::StrictNotEq,
            right: Box::new(dynamic_property(&object, &key, nearby(span, 6))),
        },
        nearby(span, 7),
    );
    let write_back = stmt(
        StmtKind::ExprStmt(expr(
            ExprKind::Assignment {
                target: Box::new(dynamic_property(&object, &key, nearby(span, 8))),
                value: Box::new(var(&value_var, nearby(span, 9))),
                result_target: None,
                prelude: Vec::new(),
                conditional_value_temp: None,
            },
            nearby(span, 10),
        )),
        nearby(span, 10),
    );
    let publish = stmt(
        StmtKind::If {
            condition: changed,
            then_body: vec![write_back],
            elseif_clauses: Vec::new(),
            else_body: None,
        },
        nearby(span, 11),
    );
    let guarded = stmt(
        StmtKind::Try {
            try_body: body,
            catches: Vec::<CatchClause>::new(),
            finally_body: Some(vec![publish]),
        },
        nearby(span, 12),
    );

    let mut loop_body = Vec::new();
    if let Some(user_key) = &key_var {
        loop_body.push(stmt(
            StmtKind::Assign {
                name: user_key.clone(),
                value: var(&key, nearby(span, 13)),
            },
            nearby(span, 14),
        ));
    }
    loop_body.push(guarded);
    let inner = Stmt::new(
        StmtKind::Foreach {
            array: var(&vars, nearby(span, 15)),
            key_var: Some(key),
            value_var,
            value_by_ref: true,
            body: loop_body,
        },
        span,
    );
    stmt(
        StmtKind::Synthetic(vec![object_assign, vars_assign, inner]),
        nearby(span, 16),
    )
}
