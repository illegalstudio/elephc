//! Purpose:
//! Rejects a local-binding decision whose `(span, name)` key names more than ONE syntactic site in
//! the program, so such a decision can never lower as a re-bind.
//!
//! Called from:
//! - `crate::types::checker::check_types_with_options`, once, after every checker walk has settled.
//!
//! Key details:
//! - Binding kills, reference detaches, retypes and mixed-storage stores are
//!   keyed by `(Span, local name)` and EIR lowering consults them by that key. Every parsed
//!   inclusion instance receives a distinct source identity, so equal coordinates in the root and
//!   an include — or in two executions of the same `require` — do not alias. This pass still
//!   rejects a key that names multiple AST nodes within one parsed source instance.
//! - Abandoning a binding releases the old value and re-binds the name to a fresh frame slot.
//!   Firing that at a site the checker never approved can change the program's answer, so any
//!   ambiguity that remains within one parsed source instance is a hard compile error.
//! - The scan counts MATCHING NODES, not decisions. One decision matching two nodes is the hazard;
//!   one node visited by several checker walks is not (the walks re-decide one AST node).
//! - Span-keyed decisions are counted on the original `program`, once per node. Scope-keyed
//!   alias decisions also walk the checker's actual flattened method-body inventory, because a
//!   trait import is checked as `C::m`, not `T::m`, and generic clones can share one span.
//!   An `eval` fragment is parsed from a string literal into its own span space, which neither
//!   walk reaches. Nothing is missing: the eval-AOT lowerers receive EMPTY decision maps
//!   (`ir_lower::function::eval_aot_decision_maps`), so a fragment never consults a decision this
//!   pass could have been asked to arbitrate.
//! - RETIRED mixed-storage keys are checked alongside the live ones. A re-decision REMOVES the
//!   decisions filed against the sites it is about to re-decide, and the removal matches by
//!   `(span, name)` — so one body's scan can strip another body's decision and leave this pass
//!   nothing to look at. Checking the retired keys restores the invariant: a key that was
//!   legitimately re-decided names ONE node and passes, while a key retired by collision names
//!   two or more and is rejected here, exactly as a live one would be.

use std::collections::{HashMap, HashSet};

use crate::errors::CompileError;
use crate::parser::ast::{
    CatchClause, ClassConst, ClassMethod, ClassProperty, Expr, ExprKind, Program, Stmt, StmtKind,
    TypeExpr,
};
use crate::span::Span;

use super::is_unset_call;

/// Rejects every recorded decision whose key matches more than one node OF ITS OWN ROLE.
///
/// Each decision map is checked against the tally for its node role and key shape, never against
/// another role's. That matches how lowering consults them and is not a weakening: `lower_assign`
/// reads the retype decisions and fires only
/// at a `StmtKind::Assign`, `unset_local` reads the kill decisions and fires only at an `unset`
/// argument, as do reference detaches. A retype and a kill filed under one span could never make
/// either site re-bind for the other's reason, so cross-role coincidence is not a hazard to detect.
///
/// The MIXED-STORAGE store sites share the retype tally rather than getting one of their own,
/// because they name the same node kind: both are statement-form assignments, and both are read
/// at a `StmtKind::Assign` during lowering. Giving them a separate tally would count the same
/// nodes twice over and change nothing, while lumping them with the `unset` arguments would be
/// wrong. A span shared by a retype and a mixed store site for one name cannot happen — a marked
/// name binds `Mixed`, so its assignments always merge and never record a retype — and if it
/// somehow did, both decisions would still name that one assignment.
///
/// `retired_mixed_storage_store_sites` carries the mixed-storage keys a later scan REMOVED. They
/// are checked against the assignment tally like the live ones, because a removal matched by
/// `(span, name)` cannot tell "this walk re-decided its own site" from "another body's generic
/// clone or synthetic node carries the same span and local name". The first names one node
/// and passes; the second names two and is the hazard — measured, before this was checked, as a
/// compiler PANIC (`strlen cannot lower checked operand type Int`) on valid PHP, because
/// `CheckResult::mixed_storage_local_names` is derived from the map that had just been emptied.
///
/// The kill and retype maps are re-decided the same way and are deliberately NOT given a retired
/// set. Losing one of those costs only precision in LOWERING — the site falls back to the
/// null-store / slot-widening path it used before those decisions were lowered at all, which is
/// correct — whereas losing a mixed-storage decision changes what the rest of the compiler
/// believes about a local the checker still types `Mixed`. Rejecting the safe case for uniformity
/// would turn working programs into compile errors
/// (`test_stripped_retype_decision_still_compiles_and_runs` pins one).
///
/// Ref-alias decisions additionally carry a body scope. Their tally follows function, method and
/// closure boundaries so generic monomorphizations that keep one template span do not collide
/// merely because several instantiated bodies contain the same source node.
pub(super) fn reject_ambiguous_local_binding_decisions(
    program: &Program,
    method_bodies: &[crate::types::traits::FlattenedClass],
    kill_sites: &HashMap<Span, HashSet<String>>,
    ref_detach_sites: &HashMap<Span, HashSet<String>>,
    retired_ref_detach_sites: &HashSet<(Span, String)>,
    retype_sites: &HashMap<Span, HashSet<String>>,
    mixed_storage_store_sites: &HashMap<Span, HashSet<String>>,
    retired_mixed_storage_store_sites: &HashSet<(Span, String)>,
    ref_alias_mixed_storage_store_sites: &crate::types::RefAliasMixedStorageStoreSites,
    retired_ref_alias_mixed_storage_store_sites: &crate::types::RefAliasMixedStorageStoreSites,
    ref_alias_group_decisions: &crate::types::RefAliasGroupDecisions,
) -> Result<(), CompileError> {
    if kill_sites.is_empty()
        && ref_detach_sites.is_empty()
        && retired_ref_detach_sites.is_empty()
        && retype_sites.is_empty()
        && mixed_storage_store_sites.is_empty()
        && retired_mixed_storage_store_sites.is_empty()
        && ref_alias_mixed_storage_store_sites.is_empty()
        && retired_ref_alias_mixed_storage_store_sites.is_empty()
        && ref_alias_group_decisions.decisions.is_empty()
    {
        return Ok(());
    }
    // Only spans a decision was filed against are worth counting, and there are a handful of them
    // in a whole program. Everything else short-circuits on this set lookup.
    let watched: HashSet<Span> = kill_sites
        .keys()
        .chain(ref_detach_sites.keys())
        .chain(retired_ref_detach_sites.iter().map(|(span, _)| span))
        .chain(retype_sites.keys())
        .chain(mixed_storage_store_sites.keys())
        .chain(
            retired_mixed_storage_store_sites
                .iter()
                .map(|(span, _)| span),
        )
        .chain(
            ref_alias_mixed_storage_store_sites
                .iter()
                .chain(retired_ref_alias_mixed_storage_store_sites.iter())
                .map(|(_, span, _)| span),
        )
        .chain(ref_alias_group_decisions.decisions.keys().map(|(_, span, _, _)| span))
        .copied()
        .collect();
    // Span-keyed decisions name ONE program node, even when a trait body is checked once per
    // using class. Scope-keyed alias decisions instead name one node PER CHECKED BODY, so they
    // need the flattened inventory. Keeping two tallies prevents the inventory walk from
    // multiplying the span-keyed counts and rejecting a valid shared trait method.
    let mut span_tally = new_tally(watched.clone(), true);
    let mut scope_tally = new_tally(watched, false);
    count_block(program, &mut span_tally);
    count_block(program, &mut scope_tally);
    // Method bodies are counted from the actual flattened inventory, not from their original
    // declarations. This counts a trait import once per concrete using class and keeps generic
    // templates/clones independent even when every body preserves the same span.
    for class in method_bodies {
        for method in &class.methods {
            // Mirror `type_check_methods_until_stable`: abstract methods and generic templates
            // are not checked in this round; their instantiations are ordinary methods later.
            if method.is_abstract || !method.type_params.is_empty() {
                continue;
            }
            scope_tally.scope = format!("{}::{}", class.name, method.name);
            count_block(&method.body, &mut scope_tally);
        }
    }
    scope_tally.scope = crate::types::TOP_LEVEL_SCOPE.to_string();
    // Counted BY ROLE, matching how lowering consults each map: `lower_assign` reads the retype
    // and mixed-storage decisions at a statement-form assignment, `unset_local` reads the kill
    // decisions at an `unset` argument. Lumping the roles together is wrong rather than merely
    // imprecise — the parser gives `$x .= "a"` a synthesized `$x` READ at the very span of the
    // assignment statement, so one ordinary compound assignment would look like two colliding
    // sites.
    // EVERY decision map carries a SET of names per span: parser-synthesized nodes and clones can
    // give different locals one span within a parsed source. Each name is its own decision to
    // check against the tally; source identity already separates distinct physical files.
    let decisions = retype_sites
        .iter()
        .flat_map(|(span, names)| names.iter().map(move |name| (span, name)))
        .chain(
            mixed_storage_store_sites
                .iter()
                .flat_map(|(span, names)| names.iter().map(move |name| (span, name))),
        )
        // A retired mixed-storage key names the same node kind a live one does, so it is checked
        // against the same tally. A key that is both live and retired (re-decided, then recorded
        // again) is simply checked twice, with the same answer.
        .chain(
            retired_mixed_storage_store_sites
                .iter()
                .map(|(span, name)| (span, name)),
        )
        .map(|(span, name)| (span, name, &span_tally.assigns))
        .chain(
            kill_sites
                .iter()
                .chain(ref_detach_sites.iter())
                .flat_map(|(span, names)| names.iter().map(move |name| (span, name)))
                .chain(retired_ref_detach_sites.iter().map(|(span, name)| (span, name)))
                .map(|(span, name)| (span, name, &span_tally.unset_args)),
        );
    for (span, name, sites) in decisions {
        // Parser-generated incdec captures are statement-local temporaries. The same
        // include spliced twice clones the node and repeats its assignment, but the two
        // captures never interact, so the position-ambiguity refusal does not apply.
        if name.starts_with("__elephc_element_incdec_") {
            continue;
        }
        let count = sites.get(&(*span, name.clone())).copied().unwrap_or(0);
        if count > 1 {
            // Distinct physical files have distinct source identities. This refusal therefore
            // names the remaining hazard precisely: multiple AST nodes of one role sharing a key
            // within a parsed source instance, including synthetic nodes and generic clones.
            return Err(CompileError::new(
                *span,
                &format!(
                    "Cannot re-bind ${} here: {} statements of this role have source identity {}, \
                     line {} column {} and name ${}. A local binding decision (an `unset`, an \
                     incompatible reassignment, or a branch-divergent assignment compiled as boxed \
                     mixed storage) is keyed by source identity, position and local name. Multiple \
                     AST nodes sharing that key are ambiguous; elephc refuses the re-bind instead \
                     of guessing which site to update.",
                    name,
                    count,
                    span.source_id(),
                    span.line,
                    span.col,
                    name,
                ),
            ));
        }
    }
    for (scope, span, name) in ref_alias_mixed_storage_store_sites
        .iter()
        .chain(retired_ref_alias_mixed_storage_store_sites.iter())
    {
        let count = scope_tally
            .scoped_assigns
            .get(&(scope.clone(), *span, name.clone()))
            .copied()
            .unwrap_or(0);
        if count > 1 {
            return Err(CompileError::new(
                *span,
                &format!(
                    "Cannot box ${} here: {} assignments in body scope `{}` share source identity {}, line {} column {} and the same local name. Conditional reference-alias store decisions are keyed by body scope, source identity, position and local name; duplicated AST nodes within one scope are ambiguous.",
                    name, count, scope, span.source_id(), span.line, span.col,
                ),
            ));
        }
    }
    for ((scope, span, target, source), _) in &ref_alias_group_decisions.decisions {
        let count = scope_tally
            .ref_aliases
            .get(&(scope.clone(), *span, target.clone(), source.clone()))
            .copied()
            .unwrap_or(0);
        if count > 1 {
            return Err(CompileError::new(
                *span,
                &format!(
                    "Cannot publish reference alias ${} =& ${} here: {} statements in body scope `{}` have source identity {}, line {} column {} and the same target and source. Alias-publication decisions are keyed by body scope, source identity and position. A duplicated AST node within one scope is ambiguous; elephc refuses it instead of guessing which site to publish.",
                    target, source, count, scope, span.source_id(), span.line, span.col,
                ),
            ));
        }
    }
    Ok(())
}

/// Builds an empty tally, optionally including original class-like method bodies in its walk.
///
/// The span tally includes those bodies once; the scope tally skips them because the flattened
/// inventory supplies every checked `Class::method` body separately.
fn new_tally(watched: HashSet<Span>, count_method_bodies: bool) -> Tally {
    Tally {
        scope: crate::types::TOP_LEVEL_SCOPE.to_string(),
        watched,
        count_method_bodies,
        assigns: HashMap::new(),
        scoped_assigns: HashMap::new(),
        unset_args: HashMap::new(),
        ref_aliases: HashMap::new(),
    }
}

/// Counts, for each watched key, how many nodes in the block carry it.
fn count_block(stmts: &[Stmt], tally: &mut Tally) {
    for stmt in stmts {
        count_stmt(stmt, tally);
    }
}

/// Counts one statement and everything nested inside it.
///
/// Exhaustive on purpose: a new `StmtKind` must fail to compile here rather than silently stop
/// being counted, which would let an ambiguous decision through.
fn count_stmt(stmt: &Stmt, tally: &mut Tally) {
    // A RETYPE decision is filed against the statement-form assignment's own span.
    if let StmtKind::Assign { name, .. } = &stmt.kind {
        bump_assign(tally, stmt.span, name);
    }
    if let StmtKind::RefAssign { target, source } = &stmt.kind {
        if let ExprKind::Variable(source) = &source.kind {
            bump_ref_alias(tally, stmt.span, target, source);
        }
    }
    match &stmt.kind {
        StmtKind::Echo(expr) | StmtKind::Throw(expr) | StmtKind::ExprStmt(expr) => {
            count_expr(expr, tally);
        }
        StmtKind::Assign { name: _, value } => count_expr(value, tally),
        StmtKind::RefAssign { target: _, source } => count_expr(source, tally),
        StmtKind::TypedAssign { type_expr: _, name: _, value } => count_expr(value, tally),
        StmtKind::ConstDecl { name: _, value } => count_expr(value, tally),
        StmtKind::StaticVar { name: _, init } => count_expr(init, tally),
        StmtKind::ListUnpack { vars: _, value } => count_expr(value, tally),
        StmtKind::ArrayAssign { array: _, index, value } => {
            count_expr(index, tally);
            count_expr(value, tally);
        }
        StmtKind::NestedArrayAssign { target, value } => {
            count_expr(target, tally);
            count_expr(value, tally);
        }
        StmtKind::ArrayPush { array: _, value } => count_expr(value, tally),
        StmtKind::PropertyAssign { object, property: _, value } => {
            count_expr(object, tally);
            count_expr(value, tally);
        }
        StmtKind::PropertyArrayPush { object, property: _, value } => {
            count_expr(object, tally);
            count_expr(value, tally);
        }
        StmtKind::PropertyArrayAssign { object, property: _, index, value } => {
            count_expr(object, tally);
            count_expr(index, tally);
            count_expr(value, tally);
        }
        StmtKind::StaticPropertyAssign { receiver: _, property: _, value }
        | StmtKind::StaticPropertyArrayPush { receiver: _, property: _, value } => {
            count_expr(value, tally);
        }
        StmtKind::StaticPropertyArrayAssign { receiver: _, property: _, index, value } => {
            count_expr(index, tally);
            count_expr(value, tally);
        }
        StmtKind::Return(value) => {
            if let Some(value) = value {
                count_expr(value, tally);
            }
        }
        StmtKind::Include { path, once: _, required: _ } => count_expr(path, tally),
        StmtKind::Synthetic(body)
        | StmtKind::NamespaceBlock { name: _, body }
        | StmtKind::IncludeOnceGuard { label: _, body } => count_block(body, tally),
        StmtKind::While { condition, body } | StmtKind::DoWhile { body, condition } => {
            count_expr(condition, tally);
            count_block(body, tally);
        }
        StmtKind::For { init, condition, update, body } => {
            if let Some(init) = init {
                count_stmt(init, tally);
            }
            if let Some(condition) = condition {
                count_expr(condition, tally);
            }
            if let Some(update) = update {
                count_stmt(update, tally);
            }
            count_block(body, tally);
        }
        StmtKind::Foreach { array, key_var: _, value_var: _, value_by_ref: _, body } => {
            count_expr(array, tally);
            count_block(body, tally);
        }
        StmtKind::If { condition, then_body, elseif_clauses, else_body } => {
            count_expr(condition, tally);
            count_block(then_body, tally);
            for (condition, body) in elseif_clauses {
                count_expr(condition, tally);
                count_block(body, tally);
            }
            if let Some(else_body) = else_body {
                count_block(else_body, tally);
            }
        }
        StmtKind::IfDef { symbol: _, then_body, else_body } => {
            count_block(then_body, tally);
            if let Some(else_body) = else_body {
                count_block(else_body, tally);
            }
        }
        StmtKind::Switch { subject, cases, default } => {
            count_expr(subject, tally);
            for (patterns, body) in cases {
                for pattern in patterns {
                    count_expr(pattern, tally);
                }
                count_block(body, tally);
            }
            if let Some(default) = default {
                count_block(default, tally);
            }
        }
        StmtKind::Try { try_body, catches, finally_body } => {
            count_block(try_body, tally);
            for CatchClause { exception_type_args: _, exception_types: _, variable: _, body } in catches {
                count_block(body, tally);
            }
            if let Some(finally_body) = finally_body {
                count_block(finally_body, tally);
            }
        }
        // Every declaration that can hold statements is classified explicitly. The span tally
        // walks original method bodies once; the scope tally delegates them to the flattened
        // inventory so imported traits and generic clones use the producer's exact body scope.
        // The match stays exhaustive so a new declaration variant must be classified here.
        StmtKind::FunctionDecl { name, params, body, .. } => {
            count_param_defaults(params, tally);
            let parent_scope = std::mem::replace(&mut tally.scope, name.clone());
            count_block(body, tally);
            tally.scope = parent_scope;
        }
        StmtKind::ClassDecl { name, properties, methods, constants, .. }
        | StmtKind::InterfaceDecl { name, properties, methods, constants, .. }
        | StmtKind::TraitDecl { name, properties, methods, constants, .. } => {
            count_class_members(name, properties, methods, constants, tally);
        }
        StmtKind::EnumDecl { name, cases, methods, constants, .. } => {
            for case in cases {
                if let Some(value) = &case.value {
                    count_expr(value, tally);
                }
            }
            count_class_members(name, &[], methods, constants, tally);
        }
        // A packed class declares typed FIELDS only — no defaults, no bodies, no expressions.
        StmtKind::PackedClassDecl { name: _, fields: _ }
        // Externs are C declarations: types and names, never PHP statements.
        | StmtKind::ExternFunctionDecl { .. }
        | StmtKind::ExternClassDecl { .. }
        | StmtKind::ExternGlobalDecl { .. }
        // Leaves: no sub-statements and no sub-expressions.
        | StmtKind::Break(_)
        | StmtKind::Goto(_)
        | StmtKind::GotoLabel(_)
        | StmtKind::Continue(_)
        | StmtKind::Global { vars: _ }
        | StmtKind::IncludeOnceMark { label: _ }
        | StmtKind::NamespaceDecl { name: _ }
        | StmtKind::UseDecl { imports: _ }
        // Variant groups/marks carry function NAMES; the bodies live in their own `FunctionDecl`s.
        | StmtKind::FunctionVariantGroup { .. }
        | StmtKind::FunctionVariantMark { .. } => {}
    }
}

/// Counts the statement- and expression-bearing members shared by every class-like declaration.
fn count_class_members(
    class_name: &str,
    properties: &[ClassProperty],
    methods: &[ClassMethod],
    constants: &[ClassConst],
    tally: &mut Tally,
) {
    for property in properties {
        if let Some(default) = &property.default {
            count_expr(default, tally);
        }
    }
    for method in methods {
        // Defaults retain their original enclosing-scope counting in both walks. Only bodies are
        // partitioned: once in the original program for span keys, then per flattened body for
        // scope keys.
        count_param_defaults(&method.params, tally);
        if !tally.count_method_bodies {
            continue;
        }
        let parent_scope = std::mem::replace(
            &mut tally.scope,
            format!("{}::{}", class_name, method.name),
        );
        count_block(&method.body, tally);
        tally.scope = parent_scope;
    }
    for constant in constants {
        count_expr(&constant.value, tally);
    }
}

/// Counts the default-value expressions of a parameter list.
fn count_param_defaults(
    params: &[(String, Option<TypeExpr>, Option<Expr>, bool)],
    tally: &mut Tally,
) {
    for (_, _, default, _) in params {
        if let Some(default) = default {
            count_expr(default, tally);
        }
    }
}

/// Counts one expression and everything nested inside it.
///
/// A KILL decision is filed against the `unset` ARGUMENT's span. Only the arguments of an actual
/// `unset` call are counted, not every `Variable` node: an ordinary read of the same name at the
/// same position is not a site lowering could ever re-bind, and counting it would reject valid
/// programs.
fn count_expr(expr: &Expr, tally: &mut Tally) {
    // A KILL decision is filed against the `unset` ARGUMENT's span. Only arguments of an actual
    // `unset` call qualify, so a plain read of the same variable elsewhere is not a rival site.
    if let ExprKind::FunctionCall { name, args } = &expr.kind {
        if is_unset_call(name.as_str()) {
            for arg in args {
                if let ExprKind::Variable(arg_name) = &arg.kind {
                    bump_unset_arg(tally, arg.span, arg_name);
                }
            }
        }
    }
    match &expr.kind {
        ExprKind::Runtime(runtime) => {
            for value in runtime.exprs() {
                count_expr(value, tally);
            }
        },
        ExprKind::Reference(inner) => count_expr(inner, tally),
        ExprKind::Assignment { target, value, result_target, prelude, conditional_value_temp: _ } => {
            count_expr(target, tally);
            count_expr(value, tally);
            if let Some(result_target) = result_target {
                count_expr(result_target, tally);
            }
            count_block(prelude, tally);
        }
        ExprKind::FunctionCall { name: _, args }
        | ExprKind::StaticMethodCall { receiver: _, method: _, args }
        | ExprKind::NewScopedObject { receiver: _, args }
        | ExprKind::NewObject { class_name: _, args }
        | ExprKind::NewGeneric { class_type: _, args }
        | ExprKind::ClosureCall { var: _, args } => count_exprs(args, tally),
        ExprKind::MethodCall { object, method: _, args }
        | ExprKind::NullsafeMethodCall { object, method: _, args } => {
            count_expr(object, tally);
            count_exprs(args, tally);
        }
        ExprKind::NullsafeDynamicMethodCall { object, method, args } => {
            count_expr(object, tally);
            count_expr(method, tally);
            count_exprs(args, tally);
        }
        ExprKind::ExprCall { callee, args } => {
            count_expr(callee, tally);
            count_exprs(args, tally);
        }
        ExprKind::NewDynamic { name_expr, args } => {
            count_expr(name_expr, tally);
            count_exprs(args, tally);
        }
        ExprKind::NewDynamicObject { class_name, fallback_class: _, required_parent: _, args } => {
            count_expr(class_name, tally);
            count_exprs(args, tally);
        }
        ExprKind::Pipe { value, callable } => {
            count_expr(value, tally);
            count_expr(callable, tally);
        }
        ExprKind::IncludeValue { path, once: _, required: _ } => count_expr(path, tally),
        ExprKind::Yield { key, value } => {
            if let Some(key) = key {
                count_expr(key, tally);
            }
            if let Some(value) = value {
                count_expr(value, tally);
            }
        }
        ExprKind::Closure { params, body, .. } => {
            for (_, _, default, _) in params {
                if let Some(default) = default {
                    count_expr(default, tally);
                }
            }
            let closure_scope = crate::types::nested_loop_storage_scope(&tally.scope, expr.span);
            let parent_scope = std::mem::replace(&mut tally.scope, closure_scope);
            count_block(body, tally);
            tally.scope = parent_scope;
        }
        ExprKind::BinaryOp { left, op: _, right } => {
            count_expr(left, tally);
            count_expr(right, tally);
        }
        ExprKind::InstanceOf { value, target } => {
            count_expr(value, tally);
            if let crate::parser::ast::InstanceOfTarget::Expr(target) = target {
                count_expr(target, tally);
            }
        }
        ExprKind::YieldFrom(inner)
        | ExprKind::Clone(inner)
        | ExprKind::Negate(inner)
        | ExprKind::Not(inner)
        | ExprKind::BitNot(inner)
        | ExprKind::Throw(inner)
        | ExprKind::ErrorSuppress(inner)
        | ExprKind::Print(inner)
        | ExprKind::Spread(inner)
        | ExprKind::Cast { target: _, expr: inner }
        | ExprKind::PtrCast { target_type: _, expr: inner }
        | ExprKind::NamedArg { name: _, value: inner }
        | ExprKind::BufferNew { element_type: _, len: inner } => count_expr(inner, tally),
        ExprKind::NullCoalesce { value, default } | ExprKind::ShortTernary { value, default } => {
            count_expr(value, tally);
            count_expr(default, tally);
        }
        ExprKind::Ternary { condition, then_expr, else_expr } => {
            count_expr(condition, tally);
            count_expr(then_expr, tally);
            count_expr(else_expr, tally);
        }
        ExprKind::Match { subject, arms, default } => {
            count_expr(subject, tally);
            for (patterns, body) in arms {
                count_exprs(patterns, tally);
                count_expr(body, tally);
            }
            if let Some(default) = default {
                count_expr(default, tally);
            }
        }
        ExprKind::ArrayLiteral(items) => count_exprs(items, tally),
        ExprKind::ArrayLiteralAssoc(items) => {
            for (key, value) in items {
                count_expr(key, tally);
                count_expr(value, tally);
            }
        }
        ExprKind::ArrayLiteralMixed(entries) => {
            for entry in entries.iter() {
                for expr in entry.exprs() {
                    count_expr(expr, tally);
                }
            }
        }
        ExprKind::ArrayAccess { array, index } => {
            count_expr(array, tally);
            count_expr(index, tally);
        }
        ExprKind::PropertyAccess { object, property: _ }
        | ExprKind::NullsafePropertyAccess { object, property: _ }
        | ExprKind::ObjectClassName { object } => count_expr(object, tally),
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            count_expr(object, tally);
            count_expr(property, tally);
        }
        ExprKind::FirstClassCallable(target) => {
            if let crate::parser::ast::CallableTarget::Method { object, method: _ } = target {
                count_expr(object, tally);
            }
        }
        ExprKind::Variable(_)
        | ExprKind::PreIncrement(_)
        | ExprKind::PostIncrement(_)
        | ExprKind::PreDecrement(_)
        | ExprKind::PostDecrement(_)
        | ExprKind::StringLiteral(_)
        | ExprKind::IntLiteral(_)
        | ExprKind::FloatLiteral(_)
        | ExprKind::BoolLiteral(_)
        | ExprKind::Null
        | ExprKind::ConstRef(_)
        | ExprKind::This
        | ExprKind::StaticPropertyAccess { .. }
        | ExprKind::ClassConstant { .. }
        | ExprKind::ScopedConstantAccess { .. }
        | ExprKind::MagicConstant(_) => {}
    }
}

/// Counts a list of expressions.
fn count_exprs(exprs: &[Expr], tally: &mut Tally) {
    for expr in exprs {
        count_expr(expr, tally);
    }
}

/// Records one more statement-form assignment to `name` at `span`.
fn bump_assign(tally: &mut Tally, span: Span, name: &str) {
    if !tally.watched.contains(&span) {
        return;
    }
    *tally.assigns.entry((span, name.to_string())).or_insert(0) += 1;
    *tally
        .scoped_assigns
        .entry((tally.scope.clone(), span, name.to_string()))
        .or_insert(0) += 1;
}

/// Records one more plain-local reference assignment at `span`.
fn bump_ref_alias(tally: &mut Tally, span: Span, target: &str, source: &str) {
    if !tally.watched.contains(&span) {
        return;
    }
    *tally
        .ref_aliases
        .entry((
            tally.scope.clone(),
            span,
            target.to_string(),
            source.to_string(),
        ))
        .or_insert(0) += 1;
}

/// Records one more `unset` argument naming `name` at `span`.
fn bump_unset_arg(tally: &mut Tally, span: Span, name: &str) {
    if !tally.watched.contains(&span) {
        return;
    }
    *tally.unset_args.entry((span, name.to_string())).or_insert(0) += 1;
}

/// The watched spans plus the per-ROLE `(span, name)` node counts collected for them.
struct Tally {
    /// Body scope of the nodes currently being counted, spelled like the decision-map key.
    scope: String,
    /// Spans a decision was filed against; every other node short-circuits here.
    watched: HashSet<Span>,
    /// Whether original class-like method bodies are walked instead of supplied by the inventory.
    count_method_bodies: bool,
    /// Statement-form assignments, the only nodes a RETYPE decision can name.
    assigns: HashMap<(Span, String), usize>,
    /// The same assignments keyed with their body scope for derived conditional-alias stores.
    scoped_assigns: HashMap<(String, Span, String), usize>,
    /// `unset` arguments, the only nodes a KILL decision can name.
    unset_args: HashMap<(Span, String), usize>,
    /// Plain-local reference assignments, keyed exactly like their publication decisions.
    ref_aliases: HashMap<(String, Span, String, String), usize>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs the ambiguity gate with only live/retired derived-store maps populated.
    fn reject_derived(
        program: &Program,
        live: &crate::types::RefAliasMixedStorageStoreSites,
        retired: &crate::types::RefAliasMixedStorageStoreSites,
    ) -> Result<(), CompileError> {
        reject_ambiguous_local_binding_decisions(
            program,
            &[],
            &HashMap::new(),
            &HashMap::new(),
            &HashSet::new(),
            &HashMap::new(),
            &HashMap::new(),
            &HashSet::new(),
            live,
            retired,
            &Default::default(),
        )
    }

    /// Parses one synthetic ambiguity fixture.
    fn parse_program(source: &str) -> Program {
        crate::parser::parse(&crate::lexer::tokenize(source).expect("tokenize ambiguity fixture"))
            .expect("parse ambiguity fixture")
    }

    /// A retired key still names an assignment role. Two nodes in that scope must fail even
    /// when no live map entry remains to trigger the check.
    #[test]
    fn retired_derived_store_rejects_a_duplicate_within_its_scope() {
        let source = "<?php function f($flag) { $r = 0; if ($flag) { $r = 1; } else { $r = \"s\"; } }";
        let mut program = parse_program(source);
        let StmtKind::FunctionDecl { body, .. } = &mut program[0].kind else {
            panic!("function declaration");
        };
        let StmtKind::If { then_body, else_body, .. } = &mut body[1].kind else {
            panic!("if statement");
        };
        let span = then_body[0].span;
        else_body.as_mut().unwrap()[0].span = span;
        let retired = HashSet::from([("f".to_string(), span, "r".to_string())]);
        let error = reject_derived(&program, &HashSet::new(), &retired)
            .expect_err("retired duplicate store must be refused");
        assert!(error.message.contains("Cannot box $r"), "{}", error.message);
        assert!(error.message.contains("body scope `f`"), "{}", error.message);
    }

    /// The same span/name in another body is independent, and a key that is both live and
    /// retired after a legitimate rewalk still names only one node.
    #[test]
    fn derived_store_scopes_and_live_retired_rewalk_are_not_duplicates() {
        let source = "<?php function f() { $r = 0; } function g() { $r = 0; }";
        let mut program = parse_program(source);
        let StmtKind::FunctionDecl { body: first, .. } = &program[0].kind else {
            panic!("first function");
        };
        let span = first[0].span;
        let StmtKind::FunctionDecl { body: second, .. } = &mut program[1].kind else {
            panic!("second function");
        };
        second[0].span = span;
        let live = HashSet::from([("f".to_string(), span, "r".to_string())]);
        let retired = HashSet::from([
            ("f".to_string(), span, "r".to_string()),
            ("g".to_string(), span, "r".to_string()),
        ]);
        reject_derived(&program, &live, &retired)
            .expect("same-span stores in distinct scopes and a live/retired rewalk must pass");
        assert_eq!(live.len(), 1);
        assert_eq!(retired.len(), 2);
    }

    /// The producer spells a flattened trait method `C::m`, not the original `T::m`. The tally
    /// must use that same inventory or a duplicate alias key incorrectly looks like zero matches.
    #[test]
    fn trait_alias_duplicates_use_the_flattened_method_scope() {
        let source = "<?php trait T { function m($flag) { $c = null; $r =& $c; $r =& $c; if ($flag) { $r = 1; } } } class C { use T; }";
        let mut program = parse_program(source);
        let StmtKind::TraitDecl { methods, .. } = &mut program[0].kind else {
            panic!("trait declaration");
        };
        let alias_span = methods[0].body[1].span;
        methods[0].body[2].span = alias_span;
        let (classes, _, _, _) = crate::types::traits::flatten_classes(&program, &HashSet::new());
        let decisions = crate::types::RefAliasGroupDecisions {
            decisions: HashMap::from([(
                (
                    "C::m".to_string(),
                    alias_span,
                    "r".to_string(),
                    "c".to_string(),
                ),
                crate::types::RefAliasGroupDecision::PublishConditional,
            )]),
            ..Default::default()
        };
        let error = reject_ambiguous_local_binding_decisions(
            &program,
            &classes,
            &HashMap::new(),
            &HashMap::new(),
            &HashSet::new(),
            &HashMap::new(),
            &HashMap::new(),
            &HashSet::new(),
            &HashSet::new(),
            &HashSet::new(),
            &decisions,
        )
        .expect_err("duplicate trait alias must be visible under the flattened scope");
        assert!(
            error.message.contains("Cannot publish reference alias $r =& $c")
                && error.message.contains("body scope `C::m`"),
            "unexpected diagnostic: {}",
            error.message
        );

        // An early round with no flattened inventory must not turn a zero lookup into a new
        // false refusal; production monomorphization rechecks after splicing the declaration.
        reject_ambiguous_local_binding_decisions(
            &program,
            &[],
            &HashMap::new(),
            &HashMap::new(),
            &HashSet::new(),
            &HashMap::new(),
            &HashMap::new(),
            &HashSet::new(),
            &HashSet::new(),
            &HashSet::new(),
            &decisions,
        )
        .expect("zero inventory is rechecked later, not rejected blindly");
    }

    /// One trait node checked as two concrete methods is not two span-keyed assignment sites.
    #[test]
    fn shared_trait_method_does_not_duplicate_span_keyed_decisions() {
        let source = "<?php trait T { function m($flag) { $x = 1; if ($flag) { $x = \"s\"; } } } class C { use T; } class D { use T; }";
        let program = parse_program(source);
        let StmtKind::TraitDecl { methods, .. } = &program[0].kind else {
            panic!("trait declaration");
        };
        let StmtKind::If { then_body, .. } = &methods[0].body[1].kind else {
            panic!("conditional assignment");
        };
        let span = then_body[0].span;
        let (classes, _, _, _) = crate::types::traits::flatten_classes(&program, &HashSet::new());
        let mixed = HashMap::from([(span, HashSet::from(["x".to_string()]))]);
        reject_ambiguous_local_binding_decisions(
            &program,
            &classes,
            &HashMap::new(),
            &HashMap::new(),
            &HashSet::new(),
            &HashMap::new(),
            &mixed,
            &HashSet::new(),
            &HashSet::new(),
            &HashSet::new(),
            &Default::default(),
        )
        .expect("C::m and D::m are two checker walks over one span-keyed program node");
    }
}
