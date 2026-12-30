//! Purpose:
//! Eliminates unreachable or redundant statements after effect and control-flow analysis.
//! Coordinates write tracking, branch guards, switch/try handling, method effects, and tail sinking.
//!
//! Called from:
//! - `crate::eliminate_dead_code()`
//!
//! Key details:
//! - DCE may drop code only when effects, writes, terminal control flow, and guard exclusions prove it unobservable.

#[allow(unused_imports)]

#[allow(unused_imports)]

use super::*;

mod guards;
mod ifs;
mod methods;
mod state;
mod switches;
mod tail;
mod ternary;
mod tries;
mod writes;

pub use methods::{dce_method, dce_method_without_context};
use guards::*;
use ifs::dce_if_stmt;
use state::{GuardLiteral, GuardState};
use switches::direct_switch_entry_blocks;
use switches::dce_switch_stmt;
use tail::dce_stmt_with_tail;
use tries::dce_try_stmt;
use writes::*;
use crate::exception_flow::invalidate_active_caught_throw_bindings_for_stmt;

/// Applies DCE to a statement block with default guard state.
pub fn dce_block(body: Vec<Stmt>) -> Vec<Stmt> {
    dce_block_with_guards(body, GuardState::default())
}

/// Core DCE loop for a statement block. Iterates statements, applies per-statement DCE,
/// tracks guard state, handles tail-sinking for if/switch/try, and breaks early on terminal control flow.
fn dce_block_with_guards(body: Vec<Stmt>, mut guards: GuardState) -> Vec<Stmt> {
    let mut eliminated = Vec::new();
    let mut stmts = body.into_iter();
    while let Some(stmt) = stmts.next() {
        let stmt = ternary::discarded_ternary_as_if(stmt);
        let has_tail = !stmts.as_slice().is_empty();
        let mut use_tail_sink = has_tail
            && matches!(
                stmt.kind,
                StmtKind::If { .. } | StmtKind::IfDef { .. } | StmtKind::Switch { .. } | StmtKind::Try { .. }
            );
        let dce_stmt = if use_tail_sink {
            // Tail-sinking copies the tail into each branch of the if/switch/try.
            // Declarations (functions, classes, interfaces, enums, traits, externs)
            // are hoisted and must stay singular — sinking one into multiple
            // branches would emit duplicate symbols and fail the assembler. A `const`
            // or literal `define()` stays singular too: the constant prescan only reads
            // it where it stands.
            // Control-flow statements (if/switch/try/loops) must also stay singular:
            // sinking them duplicates nested control flow and produces exponential
            // AST growth (each successive if duplicates the remaining tail).
            // Statements the CHECKER filed a local-binding decision against must stay
            // singular too, and that is a rule on EVERY cloning pass rather than on this
            // one: `local_bind_kill_sites` / `local_retype_sites` /
            // `mixed_storage_store_sites` are keyed BY SPAN and a copy carries the
            // original's span, so both copies would re-bind the local. Abandoning a
            // binding is not idempotent — it releases the old value and re-binds the name
            // to a FRESH slot — so the second copy lowers against the first copy's
            // post-rebind maps and a read ABOVE the retype in source resolves to the fresh
            // slot. Measured as a `local load from PHP type Int as Str` backend error, and
            // with two retypes as silently printing `|s` for `a1|s`. The other pass that
            // clones is the single-case switch rewrite in `control::switch`, which vetoes
            // itself through the same walker.
            // A branch that boxes a local on ONE of its paths receives no tail either
            // (`CheckResult::branch_boxed_store_sites`). The local is `mixed` after the join and
            // the tail was checked against that. A copy sunk into the path that skips the store
            // would be lowered against the concrete value that path still holds:
            // `preg_match_all($p, $s, $m); if ($c) { $m = "x"; } return strlen($m);` reached
            // the checked-builtin path with the capture array and panicked the compiler. Left
            // where it stands, the tail reads the joined local.
            // Fall back to plain per-statement DCE when the tail contains any of them.
            // A tail containing a property read on a nullable receiver also stays after the
            // branch: the path that did not assign the object holds `Void`, which property
            // lowering cannot read, while the tail was checked against the joined nullable type.
            if stmts_contain_declaration(stmts.as_slice())
                || stmts_contain_control_flow(stmts.as_slice())
                || stmts_carry_local_binding_decision(stmts.as_slice())
                || stmts_carry_nullable_property_read(stmts.as_slice())
                || stmt_boxes_a_local_on_one_path(&stmt)
            {
                use_tail_sink = false;
                dce_stmt_with_guards(stmt, &guards)
            } else {
                let tail = stmts.by_ref().collect();
                let profile = stmt.profile();
                elephc_preludes::source::with_parse_mode(profile, || dce_stmt_with_tail(stmt, tail, &guards))
            }
        } else {
            dce_stmt_with_guards(stmt, &guards)
        };
        let stops_here = dce_stmt
            .last()
            .is_some_and(|stmt| !matches!(stmt_terminal_effect(stmt), TerminalEffect::FallsThrough));
        for stmt in &dce_stmt {
            advance_guards_after_stmt(stmt, &mut guards);
            invalidate_active_caught_throw_bindings_for_stmt(stmt);
        }
        eliminated.extend(dce_stmt);
        if stops_here {
            break;
        }
        if use_tail_sink {
            break;
        }
    }
    eliminated
}

/// Returns true when `stmts` contain — at any nesting depth — a declaration that
/// emits a global symbol (function, class, interface, enum, trait, or extern
/// declaration). Such declarations are hoisted and position-independent, so
/// tail-sinking must never duplicate them: two copies would define the same
/// assembler symbol twice.
fn stmts_contain_declaration(stmts: &[Stmt]) -> bool {
    stmts.iter().any(stmt_contains_declaration)
}

/// Returns true when `stmts` contains, or recursively contains, a control-flow
/// statement (`if`, `switch`, `try`, or any loop). Tail-sinking such statements
/// into multiple if/switch/try branches duplicates code and can cause exponential
/// AST growth; the DCE pass skips tail-sinking in that case.
fn stmts_contain_control_flow(stmts: &[Stmt]) -> bool {
    stmts.iter().any(stmt_contains_control_flow)
}

/// Returns true when `stmt` is, or recursively contains, a control-flow statement.
fn stmt_contains_control_flow(stmt: &Stmt) -> bool {
    match &stmt.kind {
        StmtKind::If { .. }
        | StmtKind::IfDef { .. }
        | StmtKind::Switch { .. }
        | StmtKind::Try { .. }
        | StmtKind::While { .. }
        | StmtKind::DoWhile { .. }
        | StmtKind::For { .. }
        | StmtKind::Foreach { .. } => true,
        StmtKind::ExprStmt(Expr { kind: ExprKind::Ternary { .. }, .. }) => true,
        StmtKind::Synthetic(body)
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. } => stmts_contain_control_flow(body),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    #[allow(unused_imports)]
    use super::*;

    /// Regression: parser-generated `Synthetic` grouping must not hide nested
    /// control flow from the tail-sinking exponential-growth guard.
    #[test]
    fn synthetic_statement_recursively_reports_control_flow() {
        let tokens = elephc_chopper::syntax::lexer::tokenize(
            "<?php declare(ticks=1) { if ($argc > 1) { echo 'x'; } }",
        )
        .expect("tokenize synthetic control-flow fixture");
        let statements = elephc_chopper::syntax::parser::parse(&tokens).expect("parse synthetic control-flow fixture");

        assert!(matches!(statements[0].kind, StmtKind::Synthetic(_)));
        assert!(stmt_contains_control_flow(&statements[0]));
    }

    /// Keeps large control-flow-heavy bodies linear by inspecting the remaining tail by reference.
    #[test]
    fn large_control_flow_tail_is_processed_without_ast_cloning() {
        let mut source = String::from("<?php function stress(int $argc): void {");
        for value in 0..512 {
            source.push_str(&format!("if ($argc > {value}) {{ echo {value}; }}"));
        }
        source.push_str("echo 'done'; }");
        let tokens = elephc_chopper::syntax::lexer::tokenize(&source).expect("tokenize large DCE fixture");
        let mut statements = elephc_chopper::syntax::parser::parse(&tokens).expect("parse large DCE fixture");
        let StmtKind::FunctionDecl { body, .. } = statements.remove(0).kind else {
            panic!("expected function declaration fixture");
        };

        let eliminated = dce_block(body);
        // The final echo is legally tail-sunk into the last if, while the preceding 511 ifs stay
        // singular because their remaining tail still contains control flow.
        assert_eq!(eliminated.len(), 512);
    }

    /// A `const` or literal `define()` after an `if` stays at the top level, where the constant
    /// prescan reads it, while a tail of ordinary statements is still sunk.
    #[test]
    fn constant_declarations_are_not_tail_sunk() {
        for (tail, kept) in [
            ("define('PLUG_DIR', '/x/plugins'); echo PLUG_DIR;", 3),
            ("const PLUG_DIR = '/x/plugins'; echo PLUG_DIR;", 3),
            ("echo 'tail';", 1),
        ] {
            let source = format!("<?php if ($argc > 5) {{ echo 'many'; }} {tail}");
            let tokens = elephc_chopper::syntax::lexer::tokenize(&source).expect("tokenize constant tail fixture");
            let statements = elephc_chopper::syntax::parser::parse(&tokens).expect("parse constant tail fixture");
            let eliminated = dce_block(statements);
            assert_eq!(eliminated.len(), kept, "{tail}");
            if kept == 3 {
                assert!(elephc_codegen_support::prescan::stmt_declares_scanned_constant(&eliminated[1]), "{tail}");
            }
        }
    }
}

/// Returns true when `stmt` is, or recursively contains, a symbol-emitting
/// declaration or a constant declaration the prescan reads in place. Recurses
/// through control-flow and grouping bodies.
fn stmt_contains_declaration(stmt: &Stmt) -> bool {
    match &stmt.kind {
        StmtKind::FunctionDecl { .. }
        | StmtKind::ClassDecl { .. }
        | StmtKind::EnumDecl { .. }
        | StmtKind::PackedClassDecl { .. }
        | StmtKind::InterfaceDecl { .. }
        | StmtKind::TraitDecl { .. }
        | StmtKind::ExternFunctionDecl { .. }
        | StmtKind::ExternClassDecl { .. }
        | StmtKind::ExternGlobalDecl { .. } => true,
        // The constant prescan reads `const` and literal `define()` statements only where they
        // stand, so a copy sunk into branches would hide the constant from every function.
        StmtKind::ConstDecl { .. } | StmtKind::ExprStmt(_) => {
            elephc_codegen_support::prescan::stmt_declares_scanned_constant(stmt)
        }
        StmtKind::Synthetic(body)
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. }
        | StmtKind::While { body, .. }
        | StmtKind::DoWhile { body, .. }
        | StmtKind::For { body, .. }
        | StmtKind::Foreach { body, .. } => stmts_contain_declaration(body),
        StmtKind::If {
            then_body,
            elseif_clauses,
            else_body,
            ..
        } => {
            stmts_contain_declaration(then_body)
                || elseif_clauses
                    .iter()
                    .any(|(_, body)| stmts_contain_declaration(body))
                || else_body
                    .as_ref()
                    .is_some_and(|body| stmts_contain_declaration(body))
        }
        StmtKind::IfDef {
            then_body,
            else_body,
            ..
        } => {
            stmts_contain_declaration(then_body)
                || else_body
                    .as_ref()
                    .is_some_and(|body| stmts_contain_declaration(body))
        }
        StmtKind::Switch { cases, default, .. } => {
            cases
                .iter()
                .any(|(_, body)| stmts_contain_declaration(body))
                || default
                    .as_ref()
                    .is_some_and(|body| stmts_contain_declaration(body))
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            stmts_contain_declaration(try_body)
                || catches
                    .iter()
                    .any(|catch| stmts_contain_declaration(&catch.body))
                || finally_body
                    .as_ref()
                    .is_some_and(|body| stmts_contain_declaration(body))
        }
        _ => false,
    }
}

/// Converts a GuardLiteral to a ScalarValue for guard-based constant resolution.
fn guard_literal_to_scalar(value: &GuardLiteral) -> ScalarValue {
    match value {
        GuardLiteral::Bool(value) => ScalarValue::Bool(*value),
        GuardLiteral::Null => ScalarValue::Null,
        GuardLiteral::Int(value) => ScalarValue::Int(*value),
        GuardLiteral::Float(value) => ScalarValue::Float(*value),
        GuardLiteral::String(value) => ScalarValue::String(value.clone()),
    }
}

/// Attempts to resolve a known scalar value for a subject expression.
/// First checks if the expression is a compile-time constant; otherwise looks up
/// the variable in guard state for a known exact guard value.
fn known_scalar_subject_value(subject: &Expr, guards: &GuardState) -> Option<ScalarValue> {
    scalar_value(subject).or_else(|| match &subject.kind {
        ExprKind::Variable(name) => known_exact_guard(guards, name).map(guard_literal_to_scalar),
        _ => None,
    })
}

/// Determines whether a subject expression is known to be true or false.
/// Resolves via known scalar value or via guard membership (bool_true/false_vars, truthy/falsy_vars).
fn known_subject_truthiness(subject: &Expr, guards: &GuardState) -> Option<bool> {
    if let Some(subject_value) = known_scalar_subject_value(subject, guards) {
        let guard_literal = match subject_value {
            ScalarValue::Bool(value) => GuardLiteral::Bool(value),
            ScalarValue::Null => GuardLiteral::Null,
            ScalarValue::Int(value) => GuardLiteral::Int(value),
            ScalarValue::Float(value) => GuardLiteral::Float(value),
            ScalarValue::String(value) => GuardLiteral::String(value),
        };
        return Some(guard_literal_truthy(&guard_literal));
    }

    let ExprKind::Variable(name) = &subject.kind else {
        return None;
    };

    if guards.bool_true_vars.iter().any(|known| known == name)
        || guards.truthy_vars.iter().any(|known| known == name)
    {
        return Some(true);
    }

    if guards.bool_false_vars.iter().any(|known| known == name)
        || guards.falsy_vars.iter().any(|known| known == name)
    {
        return Some(false);
    }

    None
}

/// Builds the entry guard state for a pre-tested loop body.
///
/// Loop-carried body/update writes and condition-evaluation writes are invalidated
/// before the taken-true condition is recorded. Impure or throwing conditions do
/// not contribute facts, matching ordinary branch guard admission.
fn guards_for_pretested_loop_body(
    guards: &GuardState,
    body: &[Stmt],
    condition: Option<&Expr>,
    update: Option<&Stmt>,
) -> GuardState {
    let mut next = invalidated_guards_for_block(guards, body);
    if let Some(update) = update {
        invalidate_guards_for_stmt(update, &mut next);
    }
    let Some(condition) = condition else {
        return next;
    };

    next = invalidated_guards_for_expr(&next, condition);
    let effect = expr_effect(condition);
    if effect.has_side_effects || effect.may_throw {
        return next;
    }

    extend_guards(&next, condition, true)
}

/// Applies DCE to a single statement with default guard state.
pub fn dce_stmt(stmt: Stmt) -> Vec<Stmt> {
    dce_stmt_with_guards(stmt, &GuardState::default())
}

/// Main statement dispatcher for DCE. For each statement kind, prunes expressions,
/// recursively applies DCE to nested blocks with updated guard state, and drops
/// side-effect-free expression statements. Guard state is propagated and invalidated
/// based on writes and branch structure.
fn dce_stmt_with_guards(stmt: Stmt, guards: &GuardState) -> Vec<Stmt> {
    let profile = stmt.profile();
    elephc_preludes::source::with_parse_mode(profile, || {
        dce_stmt_in_source_mode(stmt, guards)
    })
}

/// Applies DCE after reconstructed statements have inherited the input source mode.
fn dce_stmt_in_source_mode(stmt: Stmt, guards: &GuardState) -> Vec<Stmt> {
    let span = stmt.span;
    let source_mode = stmt.source_mode;
    let strict_types = stmt.strict_types;
    match stmt.kind {
        StmtKind::Echo(expr) => vec![Stmt {
            kind: StmtKind::Echo(prune_expr(expr)),
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::Assign { name, value } => vec![Stmt {
            kind: StmtKind::Assign {
                name,
                value: prune_expr(value),
            },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::RefAssign { target, source } => vec![Stmt {
            kind: StmtKind::RefAssign { target, source },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::TypedAssign {
            name,
            type_expr,
            value,
        } => vec![Stmt {
            kind: StmtKind::TypedAssign {
                name,
                type_expr,
                value: prune_expr(value),
            },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::PropertyAssign {
            object,
            property,
            value,
        } => vec![Stmt {
            kind: StmtKind::PropertyAssign {
                object: Box::new(prune_expr(*object)),
                property,
                value: prune_expr(value),
            },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::StaticPropertyAssign {
            receiver,
            property,
            value,
        } => vec![Stmt {
            kind: StmtKind::StaticPropertyAssign {
                receiver,
                property,
                value: prune_expr(value),
            },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::StaticPropertyArrayPush {
            receiver,
            property,
            value,
        } => vec![Stmt {
            kind: StmtKind::StaticPropertyArrayPush {
                receiver,
                property,
                value: prune_expr(value),
            },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::StaticPropertyArrayAssign {
            receiver,
            property,
            index,
            value,
        } => vec![Stmt {
            kind: StmtKind::StaticPropertyArrayAssign {
                receiver,
                property,
                index: prune_expr(index),
                value: prune_expr(value),
            },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::PropertyArrayAssign {
            object,
            property,
            index,
            value,
        } => vec![Stmt {
            kind: StmtKind::PropertyArrayAssign {
                object: Box::new(prune_expr(*object)),
                property,
                index: prune_expr(index),
                value: prune_expr(value),
            },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::PropertyArrayPush {
            object,
            property,
            value,
        } => vec![Stmt {
            kind: StmtKind::PropertyArrayPush {
                object: Box::new(prune_expr(*object)),
                property,
                value: prune_expr(value),
            },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::ArrayAssign { array, index, value } => vec![Stmt {
            kind: StmtKind::ArrayAssign {
                array,
                index: prune_expr(index),
                value: prune_expr(value),
            },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::NestedArrayAssign { target, value } => vec![Stmt {
            kind: StmtKind::NestedArrayAssign {
                target: prune_expr(target),
                value: prune_expr(value),
            },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::ArrayPush { array, value } => vec![Stmt {
            kind: StmtKind::ArrayPush {
                array,
                value: prune_expr(value),
            },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::ListUnpack { vars, value } => vec![Stmt {
            kind: StmtKind::ListUnpack {
                vars,
                value: prune_expr(value),
            },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::StaticVar { name, init } => vec![Stmt {
            kind: StmtKind::StaticVar {
                name,
                init: prune_expr(init),
            },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::ConstDecl { name, value } => vec![Stmt {
            kind: StmtKind::ConstDecl {
                name,
                value: prune_expr(value),
            },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::IncludeOnceMark { label } => vec![Stmt {
            kind: StmtKind::IncludeOnceMark { label },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::IncludeOnceGuard { label, body } => vec![Stmt {
            kind: StmtKind::IncludeOnceGuard {
                label,
                body: dce_block_with_guards(body, guards.clone()),
            },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => dce_if_stmt(condition, then_body, elseif_clauses, else_body, span, guards),
        StmtKind::IfDef {
            symbol,
            then_body,
            else_body,
        } => {
            let then_body = dce_block_with_guards(then_body, guards.clone());
            let else_body =
                normalize_optional_block(else_body.map(|body| dce_block_with_guards(body, guards.clone())));
            if then_body.is_empty() && else_body.is_none() {
                Vec::new()
            } else {
                vec![Stmt {
                    kind: StmtKind::IfDef {
                        symbol,
                        then_body,
                        else_body,
                    },
                    span,
            source_mode,
            strict_types,
                    attributes: Vec::new(),
                }]
            }
        }
        StmtKind::While { condition, body } => {
            let condition = prune_expr(condition);
            let loop_guards =
                guards_for_pretested_loop_body(guards, &body, Some(&condition), None);
            vec![Stmt {
                kind: StmtKind::While {
                    condition,
                    body: dce_block_with_guards(body, loop_guards),
                },
                span,
                source_mode,
                strict_types,
                attributes: Vec::new(),
            }]
        }
        StmtKind::DoWhile { body, condition } => {
            let loop_guards = invalidated_guards_for_block(guards, &body);
            let loop_guards = invalidated_guards_for_expr(&loop_guards, &condition);
            vec![Stmt {
                kind: StmtKind::DoWhile {
                    body: dce_block_with_guards(body, loop_guards),
                    condition: prune_expr(condition),
                },
                span,
                source_mode,
                strict_types,
                attributes: Vec::new(),
            }]
        }
        StmtKind::For {
            init,
            condition,
            update,
            body,
        } => {
            let mut entry_guards = guards.clone();
            if let Some(stmt) = init.as_deref() {
                advance_guards_after_stmt(stmt, &mut entry_guards);
            }
            let condition = condition.map(prune_expr);
            let loop_guards = guards_for_pretested_loop_body(
                &entry_guards,
                &body,
                condition.as_ref(),
                update.as_deref(),
            );
            vec![Stmt {
                kind: StmtKind::For {
                    init: init.and_then(|stmt| dce_stmt(*stmt).into_iter().next().map(Box::new)),
                    condition,
                    update: update
                        .and_then(|stmt| dce_stmt(*stmt).into_iter().next().map(Box::new)),
                    body: dce_block_with_guards(body, loop_guards),
                },
                span,
                source_mode,
                strict_types,
                attributes: Vec::new(),
            }]
        }
        StmtKind::Foreach {
            array,
            key_var,
            value_var,
            value_by_ref,
            body,
        } => {
            let loop_guards = invalidated_guards_for_foreach_body(
                guards,
                &array,
                key_var.as_deref(),
                &value_var,
                value_by_ref,
                &body,
            );
            vec![Stmt {
                kind: StmtKind::Foreach {
                    array: prune_expr(array),
                    key_var,
                    value_var,
                    value_by_ref,
                    body: dce_block_with_guards(body, loop_guards),
                },
                span,
                source_mode,
                strict_types,
                attributes: Vec::new(),
            }]
        }
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => dce_switch_stmt(subject, cases, default, span, guards),
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => dce_try_stmt(try_body, catches, finally_body, span, guards),
        StmtKind::NamespaceBlock { name, body } => vec![Stmt {
            kind: StmtKind::NamespaceBlock {
                name,
                body: dce_block_with_guards(body, guards.clone()),
            },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::FunctionDecl {
            by_ref_return,
            name,
            type_params,
            params,
            param_attributes,
            variadic,
            variadic_by_ref,
            variadic_type,
            return_type,
            body,
        } => {
            let function_guards = GuardState::for_params(&params);
            let reference_parameters = reference_parameter_names(&params, variadic.as_deref(), variadic_by_ref);
            let return_facts = ReturnBoundaryFacts::new(return_type.as_ref(),
                params.iter().map(|(name, hint, ..)| (name.as_str(), hint.as_ref())), &body);
            vec![Stmt {
                kind: StmtKind::FunctionDecl {
                    by_ref_return,
                    name,
                    type_params,
                    params,
                    param_attributes,
                    variadic,
                    variadic_by_ref,
                    variadic_type,
                    return_type,
                    body: with_return_boundary_facts(Some(&return_facts), ||
                        with_reference_parameter_scope(by_ref_return, reference_parameters, || {
                        crate::generator_bodies::rewrite_preserving_yield(body, |body| {
                            dce_block_with_guards(body, function_guards)
                        })
                    })),
                },
                span,
                source_mode,
                strict_types,
                attributes: Vec::new(),
            }]
        }
        StmtKind::Return(expr) => vec![Stmt {
            kind: StmtKind::Return(expr.map(prune_expr)),
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::Throw(expr) => vec![Stmt {
            kind: StmtKind::Throw(prune_expr(expr)),
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::ClassDecl {
            generics,
            name,
            extends,
            implements,
            is_abstract,
            is_final,
            is_readonly_class,
            trait_uses,
            properties,
            methods,
        constants,
        } => {
            let parent_name = extends.as_ref().map(|parent| parent.as_str().to_string());
            let methods = methods
                .into_iter()
                .map(|method| dce_method(method, &name, parent_name.as_deref()))
                .collect();
            vec![Stmt {
                kind: StmtKind::ClassDecl {
                    generics,
                    name,
                    extends,
                    implements,
                    is_abstract,
                    is_final,
                    is_readonly_class,
                    trait_uses,
                    properties,
                    methods,
                constants,
                },
                span,
            source_mode,
            strict_types,
                attributes: Vec::new(),
            }]
        }
        StmtKind::ExprStmt(expr) => {
            let expr = prune_expr(expr);
            if expr_is_observable(&expr) {
                vec![Stmt {
                    kind: StmtKind::ExprStmt(expr),
                    span,
            source_mode,
            strict_types,
                    attributes: Vec::new(),
                }]
            } else {
                Vec::new()
            }
        }
        StmtKind::EnumDecl {
            name,
            generics,
            backing_type,
            cases,
            implements,
            trait_uses,
            methods,
            constants,
        } => vec![Stmt {
            kind: StmtKind::EnumDecl {
                name,
                generics,
                backing_type,
                cases,
                implements,
                trait_uses,
                methods: methods.into_iter().map(dce_method_without_context).collect(),
                constants,
            },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::PackedClassDecl { name, fields } => vec![Stmt {
            kind: StmtKind::PackedClassDecl { name, fields },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::InterfaceDecl {
            generics,
            name,
            extends,
            properties,
            methods,
        constants,
        } => vec![Stmt {
            kind: StmtKind::InterfaceDecl {
                generics,
                name,
                extends,
                properties,
                methods: methods
                    .into_iter()
                    .map(dce_method_without_context)
                    .collect(),
            constants,
            },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        StmtKind::TraitDecl {
            name,
            generics,
            trait_uses,
            properties,
            methods,
        constants,
        } => vec![Stmt {
            kind: StmtKind::TraitDecl {
                name,
                generics,
                trait_uses,
                properties,
                methods: methods
                    .into_iter()
                    .map(dce_method_without_context)
                    .collect(),
            constants,
            },
            span,
            source_mode,
            strict_types,
            attributes: Vec::new(),
        }],
        kind => vec![Stmt { kind, span, source_mode, strict_types, attributes: Vec::new() }],
    }
}
