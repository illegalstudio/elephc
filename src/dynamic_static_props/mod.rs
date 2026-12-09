//! Purpose:
//! Resolves `$class::$property` (a static property reached through a run-time class-string or
//! object) through ONE per-property dispatch function, so the checker and EIR lowering only ever
//! see a call, and a site costs the same however many classes declare the property.
//!
//! Called from:
//! - `crate::pipeline::compile()` after the autoload pass and before type checking.
//!
//! Key details:
//! - `sites.rs` rewrites every site into operand evaluation plus one call; `build.rs` builds the
//!   dispatch functions (only for the property names and operations the program uses) and the
//!   shared error helpers, as AST, never parsed from PHP text.
//! - A class scope gets private static methods, global code global functions; see `build.rs`.

mod build;
mod sites;
mod table;

use crate::parser::ast::{
    visit::{self, Node, NodeMut},
    ClassMethod, Program, Stmt, StmtKind,
};

use build::Scope;
use sites::Rewriter;
use table::ClassTable;

/// Whether `node` is a dynamic static property access in any statement or expression form.
fn is_site(node: Node<'_>) -> bool {
    use crate::parser::ast::{ExprKind, StaticReceiver};
    match node {
        Node::Expr(expr) => matches!(
            &expr.kind,
            ExprKind::StaticPropertyAccess { receiver: StaticReceiver::Dynamic(_), .. }
        ),
        Node::Stmt(stmt) => matches!(
            &stmt.kind,
            StmtKind::StaticPropertyAssign { receiver: StaticReceiver::Dynamic(_), .. }
                | StmtKind::StaticPropertyArrayPush { receiver: StaticReceiver::Dynamic(_), .. }
                | StmtKind::StaticPropertyArrayAssign { receiver: StaticReceiver::Dynamic(_), .. }
                | StmtKind::StaticPropertyElementRefAssign { receiver: StaticReceiver::Dynamic(_), .. }
        ),
    }
}

/// Rewrites every dynamic static-property access in `program`.
pub fn rewrite(mut program: Program) -> Program {
    let mut any = false;
    visit::walk_nodes(&program, &mut |node| any = any || is_site(node));
    if !any {
        return program;
    }
    let table = ClassTable::collect(&program);
    let mut user_fns = std::collections::HashMap::new();
    visit::walk_stmts(&program, &mut |stmt| match &stmt.kind {
        StmtKind::FunctionDecl { name, params, .. } => {
            user_fns.insert(
                name.trim_start_matches('\\').to_ascii_lowercase(),
                params.iter().map(|param| param.3).collect::<Vec<bool>>(),
            );
        }
        // Methods are keyed `::name` and merged across classes: the receiver's class is not known
        // here, so a position that is by-reference in ANY method of that name counts (a by-value
        // callee then only pays a copy-in and a write-back of the same value).
        StmtKind::ClassDecl { methods, .. }
        | StmtKind::TraitDecl { methods, .. }
        | StmtKind::EnumDecl { methods, .. } => {
            for method in methods {
                let flags: &mut Vec<bool> =
                    user_fns.entry(format!("::{}", method.name.to_ascii_lowercase())).or_default();
                for (index, param) in method.params.iter().enumerate() {
                    if flags.len() <= index {
                        flags.push(false);
                    }
                    flags[index] |= param.3;
                }
            }
        }
        _ => {}
    });
    let mut global = Rewriter { in_class: false, user_fns: user_fns.clone(), used: Default::default() };
    for stmt in program.iter_mut() {
        rewrite_top_level(stmt, &table, &user_fns, &mut global);
    }
    let scope = Scope { table: &table, class: None, in_trait: false };
    let mut declared: Vec<Stmt> = global
        .used
        .iter()
        .map(|(op, property)| build::function_for(&scope, *op, property))
        .collect();
    declared.extend(build::helpers());
    declared.append(&mut program);
    declared
}

/// Rewrites one top-level statement under the class scope it declares, if any; global code
/// feeds `global`.
fn rewrite_top_level(
    stmt: &mut Stmt,
    table: &ClassTable,
    user_fns: &std::collections::HashMap<String, Vec<bool>>,
    global: &mut Rewriter,
) {
    let scoped = match &mut stmt.kind {
        StmtKind::ClassDecl { name, methods, .. }
        | StmtKind::TraitDecl { name, methods, .. }
        | StmtKind::EnumDecl { name, methods, .. } => Some((name.clone(), methods)),
        _ => None,
    };
    let Some((name, methods)) = scoped else {
        run(global, std::slice::from_mut(stmt));
        return;
    };
    let mut rewriter = Rewriter { in_class: true, user_fns: user_fns.clone(), used: Default::default() };
    for method in methods.iter_mut() {
        run(&mut rewriter, &mut method.body);
    }
    let scope = Scope { table, class: Some(&name), in_trait: table.is_trait(&name) };
    let generated: Vec<ClassMethod> = rewriter
        .used
        .iter()
        .map(|(op, property)| build::method_for(&scope, *op, property))
        .collect();
    methods.extend(generated);
}

/// Walks `stmts` at any depth, rewriting every site.
fn run(rewriter: &mut Rewriter, stmts: &mut [Stmt]) {
    visit::walk_nodes_mut(stmts, &mut |node: NodeMut<'_>| rewriter.on_node(node));
}
