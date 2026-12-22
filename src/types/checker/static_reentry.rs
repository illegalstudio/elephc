//! Purpose:
//! Types the re-entry edge of a function `static` local: the storage every later call finds
//! at the declaration, not only the value the initializer stores on the first call.
//!
//! Called from:
//! - `crate::types::checker::stmt_check::assignments::locals::check_static_var()`.
//! - `Checker::with_local_storage_context()`, which keeps the body via [`body_declares_static`].
//!
//! Key details:
//! - Calling the function again is a back edge from the end of the body to the declaration,
//!   so the loop-storage fixed point (`analyze_loop_storage`) runs over the whole body with the
//!   initializer's type as the entry fact (issue #562).
//! - A value the resulting storage cannot hold on re-entry (a scalar of another type, `null`
//!   into a scalar, array or object slot, an `unset()`) widens the storage to boxed `Mixed`:
//!   unlike a frame local, a static has no flow fact on re-entry that tells two shapes apart.
//! - The result is recorded in `loop_storage_types` under the declaration's span, so EIR
//!   lowering (`lower_static_var`) declares the slot with the same storage.

use std::cell::RefCell;
use std::collections::HashSet;

use crate::span::Span;
use crate::parser::ast::{BinOp, Expr, ExprKind, Stmt, StmtKind};
use crate::types::{PhpType, TypeEnv};

use super::loop_storage::{
    analyze_loop_storage, collect_value_assignments, AssignedValue, LoopWrites, ObjectRelations,
};
use super::Checker;

/// Returns whether a function-like body declares a `static` local outside nested functions.
pub(super) fn body_declares_static(body: &[Stmt]) -> bool {
    body.iter().any(stmt_declares_static)
}

/// Returns whether one statement is, or nests in its own scope, a `static` declaration.
fn stmt_declares_static(stmt: &Stmt) -> bool {
    match &stmt.kind {
        StmtKind::StaticVar { .. } => true,
        StmtKind::If { then_body, elseif_clauses, else_body, .. } => {
            body_declares_static(then_body)
                || elseif_clauses.iter().any(|(_, body)| body_declares_static(body))
                || else_body.as_deref().is_some_and(body_declares_static)
        }
        StmtKind::IfDef { then_body, else_body, .. } => {
            body_declares_static(then_body) || else_body.as_deref().is_some_and(body_declares_static)
        }
        StmtKind::While { body, .. }
        | StmtKind::DoWhile { body, .. }
        | StmtKind::Foreach { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. }
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::Synthetic(body) => body_declares_static(body),
        StmtKind::For { init, update, body, .. } => {
            init.as_deref().is_some_and(stmt_declares_static)
                || update.as_deref().is_some_and(stmt_declares_static)
                || body_declares_static(body)
        }
        StmtKind::Switch { cases, default, .. } => {
            cases.iter().any(|(_, body)| body_declares_static(body))
                || default.as_deref().is_some_and(body_declares_static)
        }
        StmtKind::Try { try_body, catches, finally_body } => {
            body_declares_static(try_body)
                || catches.iter().any(|catch| body_declares_static(&catch.body))
                || finally_body.as_deref().is_some_and(body_declares_static)
        }
        _ => false,
    }
}

/// Returns the storage a `static` local needs across calls, or `None` when the initializer's
/// own type already holds every value the body stores into it.
pub(super) fn static_reentry_storage(
    checker: &mut Checker,
    name: &str,
    init_ty: &PhpType,
    span: Span,
    env: &TypeEnv,
) -> Option<ReentryStorage> {
    let full_body = checker.static_reentry_body.clone()?;
    // A store written before a top-level declaration writes the plain local of that call, not
    // the static (`$v ??= x; static $v = null;`), so only the statements after it reach the
    // slot. A declaration nested in a loop or branch keeps the whole body: conservative.
    let start = full_body
        .iter()
        .position(|stmt| stmt.span == span && matches!(&stmt.kind, StmtKind::StaticVar { name: decl, .. } if decl == name))
        .map_or(0, |index| index + 1);
    let body = &full_body[start..];
    let mut snapshot = env.clone();
    snapshot.insert(name.to_string(), init_ty.clone());
    let mut evidence = LoopWrites::default();
    collect_value_assignments(body, &mut evidence);
    // An empty `[]` passed by reference has no element type to read the callee's writes with, and
    // codegen cannot write a relocated array back into a static. Recording nothing leaves the
    // slot boxed (`lower_static_var`), where a mutating array builtin is refused.
    if matches!(init_ty, PhpType::Array(element) if matches!(**element, PhpType::Never))
        && passed_by_reference(checker, &evidence, name)
    {
        return None;
    }

    // Speculative inference must not leave guard, capture or binding facts behind; the same
    // state `stabilize_loop_storage` restores after its own fixed point.
    let entry_storage = checker.guarded_union_types.clone();
    let entry_origins = checker.narrowed_local_origins.clone();
    let entry_captures = checker.by_ref_captured_locals.clone();
    let entry_pending_captures = checker.pending_ref_capture_invalidations.clone();
    let entry_bound = checker.definitely_bound_locals.clone();
    let entry_pending_probes = checker.pending_null_probe_roots.len();

    let shared = RefCell::new(&mut *checker);
    let mut infer = |expr: &Expr, analysis_env: &TypeEnv| {
        let mut guard = shared.borrow_mut();
        let checker: &mut Checker = &mut guard;
        checker.member_receiver_analysis_scopes.push((
            checker.current_function.clone(),
            checker.current_loop_storage_scope.clone(),
        ));
        let inferred = checker.infer_type(expr, analysis_env);
        let _ = checker.member_receiver_analysis_scopes.pop();
        inferred.ok()
    };
    let object_is_a = |class: &str, ancestor: &str| shared.borrow().object_is_a(class, ancestor);
    let object_common = |left: &str, right: &str| match shared.borrow().common_object_type(left, right) {
        Some(PhpType::Object(common)) => Some(common),
        _ => None,
    };
    let objects = ObjectRelations { is_a: &object_is_a, common: &object_common };
    let analysis = analyze_loop_storage(
        body,
        None,
        None,
        &snapshot,
        None,
        &HashSet::new(),
        &Default::default(),
        &Default::default(),
        &mut infer,
        objects,
    );
    let mut storage = analysis
        .contracts
        .iter()
        .find(|(contract_name, _)| contract_name == name)
        .map(|(_, ty)| ty.clone())
        .unwrap_or_else(|| init_ty.clone());
    // An element write can change a static array's layout or element payload in ways the
    // fixed point does not predict exactly (a string key EIR lowering turns into a hash, a
    // `mixed` key or value). The next call reads the result with no flow fact, so a static
    // array the body changes at all keeps the one representation every layout fits: `Mixed`.
    // The checker keeps seeing such a static as the array the fixed point found, so array-only
    // contexts (`: array`, `array_push`, `ksort`) still accept it; only its slot is boxed.
    let mut array_flow = None;
    if let Some(fixed) = analysis.fixed.get(name) {
        if is_array_layout(init_ty)
            && (fixed != init_ty || storage != *init_ty)
            && !passed_by_reference(&shared.borrow(), &evidence, name)
        {
            if is_array_layout(fixed) {
                array_flow = Some(fixed.clone());
            }
            storage = PhpType::Mixed;
        }
    }
    let mut arithmetic_env = analysis.fixed.clone();
    arithmetic_env.insert(name.to_string(), init_ty.clone());
    let stores_unrepresentable =
        evidence.values.iter().filter(|(target, _)| *target == name).any(|(_, value)| {
            let stored = match value {
                // `+`, `-` or `*` of two integers (the static as initialized, every other local
                // at the body's fixed point, so a reassigned operand counts),
                // keeps an `int` static native as before this analysis: boxing every such
                // counter measured 27% slower per call. Its overflow to float is not carried
                // across calls (nor is `$n++`'s), a gap that predates this analysis.
                AssignedValue::Expr(expr) if is_integer_arithmetic(expr, &arithmetic_env, &mut infer) => {
                    PhpType::Int
                }
                AssignedValue::Expr(expr) => infer(expr, &analysis.fixed).unwrap_or(PhpType::Mixed),
                AssignedValue::Known(ty) => ty.clone(),
                AssignedValue::Opaque => PhpType::Mixed,
                AssignedValue::Increment(_) => {
                    analysis.fixed.get(name).cloned().unwrap_or(PhpType::Mixed)
                }
            };
            !storage_holds(&storage, &stored)
        });
    // `++` / `--` on an object static goes through the object's native operator, which only a
    // flow-typed object reaches; a boxed slot's `mixed` flow would bypass it, so such a static
    // keeps the old handling and its diagnostic (`reject_unboxable_native_incdec`).
    let increments_object = evidence.values.iter().any(|(target, value)| {
        *target == name && matches!(value, AssignedValue::Increment(_))
    }) && (matches!(init_ty, PhpType::Object(_))
        || evidence.values.iter().filter(|(target, _)| *target == name).any(|(_, value)| {
            matches!(value, AssignedValue::Expr(expr)
                if matches!(infer(expr, &analysis.fixed), Some(PhpType::Object(_))))
        }));
    if increments_object {
        storage = init_ty.clone();
    }
    if stores_unrepresentable && !increments_object {
        storage = PhpType::Mixed;
        array_flow = None;
    }
    // `unset()` of a static still lowers as a store through the static's slot, so a later
    // rebinding would write into the value the next call reads (PHP detaches the name and
    // keeps the static). Such a static keeps the old handling and its `cannot reassign`
    // diagnostic until `unset` detaches the binding.
    if evidence.unbind_all || evidence.unbound.contains(name) {
        storage = init_ty.clone();
        array_flow = None;
    }
    // A `null` initializer whose contract is a nullable pointer word is left to the existing
    // `?ptr` null-entry handling (boxed slot, stores read back as PHP `null`): the static
    // initializer has no `null` to pointer-word conversion.
    if *init_ty == PhpType::Void && matches!(storage.codegen_repr(), PhpType::Pointer(_)) {
        storage = PhpType::Void;
    }

    let checker = shared.into_inner();
    checker.guarded_union_types = entry_storage;
    checker.narrowed_local_origins = entry_origins;
    checker.by_ref_captured_locals = entry_captures;
    checker.pending_ref_capture_invalidations = entry_pending_captures;
    checker.definitely_bound_locals = entry_bound;
    checker.pending_null_probe_roots.truncate(entry_pending_probes);

    (storage != *init_ty).then(|| ReentryStorage {
        flow: array_flow.unwrap_or_else(|| storage.clone()),
        slot: storage,
    })
}

/// The storage a static local's re-entry edge needs, and the type the checker sees it as.
pub(super) struct ReentryStorage {
    /// The slot's storage type, recorded for EIR lowering.
    pub slot: PhpType,
    /// The declaration-point flow type: the fixed-point array for a boxed static array, else
    /// the slot type.
    pub flow: PhpType,
}

/// Returns whether a static slot of `storage` can hold `stored` and still be read back
/// correctly by a later call that has no flow fact about which shape it holds.
fn storage_holds(storage: &PhpType, stored: &PhpType) -> bool {
    let storage = storage.codegen_repr();
    let stored = stored.codegen_repr();
    if storage == PhpType::Mixed || storage == stored || matches!(stored, PhpType::Never) {
        return true;
    }
    // A whole array stored into a static array slot must already have the slot's element
    // payload (an empty literal has none); object classes and pointer targets share one word.
    match (&storage, &stored) {
        (PhpType::Array(slot), PhpType::Array(element)) => {
            element.codegen_repr() == slot.codegen_repr()
                || matches!(element.codegen_repr(), PhpType::Never)
        }
        (PhpType::AssocArray { value: slot, .. }, PhpType::AssocArray { value, .. }) => {
            value.codegen_repr() == slot.codegen_repr()
        }
        _ => matches!(
            (&storage, &stored),
            (PhpType::Object(_), PhpType::Object(_))
                | (PhpType::Pointer(_), PhpType::Pointer(_) | PhpType::Packed(_))
        ),
    }
}

/// Returns whether a type is a concrete packed or hash array layout.
fn is_array_layout(ty: &PhpType) -> bool {
    matches!(ty.codegen_repr(), PhpType::Array(_) | PhpType::AssocArray { .. })
}

/// Returns whether `expr` is `+`, `-` or `*` of two operands the checker types `int`.
fn is_integer_arithmetic(
    expr: &Expr,
    env: &TypeEnv,
    infer: &mut impl FnMut(&Expr, &TypeEnv) -> Option<PhpType>,
) -> bool {
    match &expr.kind {
        ExprKind::BinaryOp { left, op: BinOp::Add | BinOp::Sub | BinOp::Mul, right } => {
            infer(left, env) == Some(PhpType::Int) && infer(right, env) == Some(PhpType::Int)
        }
        _ => false,
    }
}

/// Returns whether the body passes `$name` itself to a by-reference parameter of a function
/// or builtin.
///
/// A by-reference container builtin (`array_push`, `ksort`, `array_shift`) writes its
/// relocated receiver back only into a plain local slot, so such a static array keeps its own
/// layout as before instead of a boxed `mixed` slot the backend cannot write back to.
fn passed_by_reference(checker: &Checker, evidence: &LoopWrites<'_>, name: &str) -> bool {
    evidence.calls.iter().any(|call| {
        let ExprKind::FunctionCall { name: callee, args } = &call.kind else {
            return false;
        };
        let raw = callee.as_str();
        let trimmed = raw.trim_start_matches('\\');
        let Some(sig) = checker
            .functions
            .get(raw)
            .or_else(|| checker.functions.get(trimmed))
            .cloned()
            .or_else(|| crate::types::builtin_call_sig(trimmed))
        else {
            return false;
        };
        args.iter().enumerate().any(|(position, arg)| {
            // A named argument binds the parameter it names, wherever it is written.
            let (index, value) = match &arg.kind {
                ExprKind::NamedArg { name: param, value } => {
                    match sig.params.iter().position(|(declared, _)| declared == param) {
                        Some(index) => (index, value.as_ref()),
                        None => return false,
                    }
                }
                _ => (position, arg),
            };
            matches!(&value.kind, ExprKind::Variable(arg_name) if arg_name == name)
                && sig.ref_params.get(index.min(sig.ref_params.len().saturating_sub(1))).copied().unwrap_or(false)
                && (index < sig.params.len() || sig.variadic.is_some())
        })
    })
}
