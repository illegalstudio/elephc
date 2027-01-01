//! Purpose:
//! Stabilizes loop storage and refines local reads for every possible iteration.
//!
//! Called from:
//! - Statement control-flow checking before loop conditions and bodies.
//!
//! Key details:
//! - Physical contracts include all writes; read views include only continuing paths.
//! - Speculative expression inference restores source-ordered guard and capture facts.

use std::collections::HashSet;
use crate::parser::ast::{Expr, ExprKind, Stmt};
use crate::types::{PhpType, TypeEnv};
use super::super::Checker;

/// Computes and records fixed-point array storage contracts before checking a loop body.
///
/// The shared analysis iterates over rebinds and growth sites with an evolving environment, so
/// cascading promotions, non-literal RHSs, and raw-to-raw element changes converge before any
/// header/body read is checked. EIR lowering later consumes the recorded contract for the same
/// loop span rather than repeating expression inference.
///
/// `condition_first` is false for `do … while`, whose body runs before `condition` is tested.
pub(super) fn stabilize_loop_storage(
    checker: &mut Checker,
    loop_span: crate::span::Span,
    body: &[Stmt],
    update: Option<&Stmt>,
    condition: Option<&Expr>,
    condition_first: bool,
    env: &mut TypeEnv,
    packed_counter: Option<&str>,
) {
    let key = (checker.current_loop_storage_scope.clone(), loop_span);
    let snapshot = env.clone();
    let mut evidence = super::super::loop_storage::LoopWrites::default();
    for stmt in body { super::super::loop_storage::collect_value_assignment_stmt(stmt, &mut evidence); }
    if let Some(update) = update { super::super::loop_storage::collect_value_assignment_stmt(update, &mut evidence); }
    if let Some(condition) = condition { super::super::loop_storage::collect_value_assignments_from_expr(condition, &mut evidence); }
    // A read at the top of the body also follows every store an earlier iteration made.
    checker.end_loop_stored_views(evidence.values.iter().map(|(name, _)| *name));
    let incremented: HashSet<_> = evidence.values.iter().filter_map(|(name, value)| {
        matches!(value, super::super::loop_storage::AssignedValue::Increment(_)).then_some(*name)
    }).collect();
    // A coalesced read may be Int while its physical parameter slot is still tagged nullable.
    let tagged_integer_locals: HashSet<_> = snapshot.iter().filter_map(|(name, ty)| {
        // Incoming and explicitly aliased cells keep their external representation. Their
        // checked updates diagnose overflow instead of replacing the cell with a float box.
        if checker.has_fixed_tagged_reference_storage(name, &snapshot) {
            return None;
        }
        let physical = checker.guarded_local_storage_type(&Expr::var(name), &snapshot).unwrap_or(ty);
        (physical.codegen_repr() == PhpType::TaggedScalar
            && (physical != ty || incremented.contains(name.as_str())))
            .then(|| name.clone())
    }).collect();
    let mut call_types: std::collections::HashMap<crate::span::Span, PhpType> =
        std::collections::HashMap::new();
    // Taken before `infer` borrows the checker: the candidates a promotable write keeps typed.
    let mut promotable_candidates = checker.promotable_array_candidates.clone();
    promotable_candidates.disqualify(checker.ref_aliased_locals.iter());
    // A declared `array<K, V>` local keeps its value payload under keyed writes: the body check
    // rejects a value the declaration does not admit, so the contract must not widen it first.
    let element_storage = super::super::loop_storage::ElementStorageFacts {
        declared_hash_values: checker.typed_local_names.iter()
            .filter(|(name, declared)| matches!(declared,
                PhpType::AssocArray { value, .. } if value.codegen_repr() != PhpType::Mixed)
                && matches!(snapshot.get(name.as_str()), Some(PhpType::AssocArray { .. })))
            .map(|(name, _)| name.clone()).collect(),
        // A source the body check stores as `mixed` must widen the loop's contract too.
        boxed_volatile_locals: snapshot.keys()
            .filter(|name| checker.local_storage_is_boxed_volatile(name)).cloned().collect(),
        // Integer arithmetic the body check converts to a declared `array<int>` element.
        integer_appends: super::super::integer_locals::loop_integer_appends(checker, body, update, &snapshot),
    };
    // A declared local converts each store to its declared kind, like a parameter.
    let declared_locals: HashSet<String> = checker.typed_local_names.keys().cloned().collect();
    let entry_storage = checker.guarded_union_types.clone();
    let entry_origins = checker.narrowed_local_origins.clone();
    let entry_captures = checker.by_ref_captured_locals.clone();
    let entry_pending_captures = checker.pending_ref_capture_invalidations.clone();
    let entry_bound = checker.definitely_bound_locals.clone();
    let entry_pending_probes = checker.pending_null_probe_roots.len();
    let narrowed: HashSet<_> = snapshot.iter().filter_map(|(name, ty)| {
        checker.guarded_local_storage_type(&Expr::var(name), &snapshot)
            .filter(|physical| *physical != ty).map(|_| name.clone())
    }).collect();
    let backedges = super::loop_catches::backedge_writes(
        checker, loop_span, body, update, condition, &snapshot, &evidence);
    let mut raw_proof_kills: HashSet<String> = backedges.values.iter().map(|(name, _)| (*name).to_string())
        .chain(backedges.references.iter().map(|name| (*name).to_string()))
        .chain(backedges.unbound.iter().map(|name| (*name).to_string())).collect();
    // The class queries read the class graph while `infer` holds the mutable checker borrow.
    // One cell shares the checker; the analysis never runs two of the closures at the same time.
    let shared = std::cell::RefCell::new(&mut *checker);
    let mut infer = |expr: &Expr, analysis_env: &TypeEnv| {
        let mut guard = shared.borrow_mut();
        let checker: &mut Checker = &mut guard;
        let is_call = matches!(
            expr.kind,
            ExprKind::FunctionCall { .. }
                | ExprKind::MethodCall { .. }
                | ExprKind::StaticMethodCall { .. }
                | ExprKind::ClosureCall { .. }
                | ExprKind::ExprCall { .. }
        );
        // The memo is keyed by span, so it may only answer for a span that names one call.
        // Under `Span::dummy()` every method / static / closure call in a prelude loop body
        // shared a single entry and the FIRST call's inferred type was handed to all of
        // them ; 42 times while checking one `new PDO("sqlite::memory:")` program.
        let memoizable = is_call && expr.span.identifies_a_node();
        if memoizable {
            if let Some(cached) = call_types.get(&expr.span) {
                return Some(cached.clone());
            }
        }
        // This body and its lexical closures see an unguarded environment. Independently
        // checked callees still need their facts, including a user function named `main`.
        checker.member_receiver_analysis_scopes.push((
            checker.current_function.clone(), checker.current_loop_storage_scope.clone(),
        ));
        let inferred = checker.infer_type(expr, analysis_env);
        let _ = checker.member_receiver_analysis_scopes.pop();
        let inferred = inferred.ok()?;
        if memoizable {
            call_types.insert(expr.span, inferred.clone());
        }
        Some(inferred)
    };
    let object_is_a = |class: &str, ancestor: &str| shared.borrow().object_is_a(class, ancestor);
    let object_common = |left: &str, right: &str| {
        match shared.borrow().common_object_type(left, right) {
            Some(PhpType::Object(common)) => Some(common),
            _ => None,
        }
    };
    let objects = super::super::loop_storage::ObjectRelations {
        is_a: &object_is_a, common: &object_common,
    };
    let analysis = super::super::loop_storage::analyze_loop_storage(body, update, condition,
        &snapshot, packed_counter, &tagged_integer_locals, &declared_locals, &promotable_candidates,
        &element_storage, &mut infer, objects);
    let mut incoming = Vec::new();
    for name in &backedges.references {
        if !narrowed.contains(*name) { continue; }
        let storage = entry_storage.get(*name).map(|entry| &entry.ty)
            .or_else(|| entry_origins.get(*name).map(|entry| &entry.origin));
        if let Some(storage) = storage { incoming.push(((*name).to_string(), storage.clone())); }
    }
    // A raw scalar at the loop head that a possible `null` of the body reaches on the back edge.
    // The loop-wide types ignore the body's guards, so `$x = $y` under `if ($y !== null)` would
    // look nullable: a separate walk applies the guards.
    let mut nullable_scalars: HashSet<String> = evidence.values.iter().filter_map(|(name, value)| {
        (matches!(value, super::super::loop_storage::AssignedValue::Expr(_))
            && matches!(snapshot.get(*name),
                Some(PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool | PhpType::False)))
            .then(|| (*name).to_string())
    }).collect();
    if !nullable_scalars.is_empty() {
        nullable_scalars = super::loop_null_stores::NullStoreScan {
            checker: &shared, infer: &mut infer, fixed: analysis.fixed.clone(),
            entry: &snapshot,
            candidates: nullable_scalars, found: HashSet::new(),
            copied: HashSet::new(), returned: HashSet::new(),
        }.run(body, update, condition, condition_first);
    }
    let mut incoming_values = Vec::new();
    for (name, value) in &backedges.values {
        if !narrowed.contains(*name) { continue; }
        use super::super::loop_storage::AssignedValue;
        let ty = match value {
            AssignedValue::Expr(expr) => infer(expr, &analysis.fixed).unwrap_or(PhpType::Mixed),
            AssignedValue::Known(ty) => ty.clone(),
            AssignedValue::Opaque => PhpType::Mixed,
            AssignedValue::Increment(_) => analysis.fixed.get(*name).cloned().unwrap_or(PhpType::Mixed),
        };
        incoming_values.push((*name, value, ty));
    }
    for call in &evidence.calls { let _ = infer(call, &analysis.fixed); }
    let mut written_sources: HashSet<_> = evidence.values.iter().map(|(name, _)| (*name).to_string())
        .chain(evidence.references.iter().map(|name| (*name).to_string()))
        .chain(evidence.unbound.iter().map(|name| (*name).to_string())).collect();
    for call in &evidence.calls {
        if let Some(outputs) = checker.boxed_reference_outputs.get(&(
            checker.current_loop_storage_scope.clone(), call.span)) {
            written_sources.extend(outputs.keys().cloned());
        }
    }
    for call in &backedges.calls {
        if let Some(outputs) = checker.boxed_reference_outputs.get(&(
            checker.current_loop_storage_scope.clone(), call.span)) {
            raw_proof_kills.extend(outputs.keys().cloned());
            incoming.extend(outputs.iter().filter(|(name, _)| narrowed.contains(*name))
                .map(|(name, ty)| (name.clone(), ty.clone())));
        }
    }
    // Speculative RHS/call inference must not make a later capture precede earlier updates.
    checker.guarded_union_types = entry_storage;
    checker.narrowed_local_origins = entry_origins;
    checker.by_ref_captured_locals = entry_captures;
    checker.pending_ref_capture_invalidations = entry_pending_captures;
    checker.definitely_bound_locals = entry_bound;
    checker.pending_null_probe_roots.truncate(entry_pending_probes);
    for (name, value, mut ty) in incoming_values {
        if let super::super::loop_storage::AssignedValue::Expr(expr) = value {
            let nullable_storage = checker.guarded_local_storage_type(&Expr::var(name), &snapshot)
                .is_some_and(Checker::binding_storage_admits_null);
            // Composite RHSs must not hide a source whose entry proof a body write kills.
            let proven = checker.stored_value_is_non_null_with_source_filter(expr, &ty, &analysis.fixed,
                &|source| !evidence.unbind_all && !written_sources.contains(source));
            if nullable_storage && super::type_is_definitely_non_null(&ty)
                && !proven
            {
                ty = checker.normalize_union_type(vec![ty, PhpType::Void]);
            }
        }
        incoming.push((name.to_string(), ty));
    }
    checker.guarded_union_types.retain(|name, storage| {
        !Checker::is_raw_non_null_contract(&storage.ty)
            || (!backedges.unbind_all && !raw_proof_kills.contains(name))
    });
    let mut unbound = backedges.unbound;
    if backedges.unbind_all { unbound.extend(snapshot.keys().map(String::as_str)); }
    for name in unbound {
        checker.definitely_bound_locals.remove(name);
        let Some(read) = snapshot.get(name) else { continue; };
        let physical = checker.guarded_local_storage_type(&Expr::var(name), &snapshot).unwrap_or(read);
        if Checker::binding_storage_admits_null(physical) {
            incoming.push((name.to_string(), PhpType::Void));
        }
    }
    let mut contracts = analysis.contracts;
    // A store of another kind only reaches the next iteration through a continuing path; one
    // followed by `break` or `return` is read after the loop by the ordinary exit join.
    let continuing: HashSet<&str> = backedges.values.iter().map(|(name, _)| *name).collect();
    contracts.retain(|(name, _)| {
        !analysis.widened.contains(name) || continuing.contains(name.as_str())
    });
    // A reference-bound local (captured `use (&$t)` or bound with `=&`) lives in a reference
    // cell the loop-entry box cannot retype, so it keeps the handling it had before the
    // widening contracts.
    contracts.retain(|(name, contract)| {
        let raw_scalar_entry = snapshot.get(name).is_some_and(|entry| {
            matches!(entry.codegen_repr(), PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Str)
        });
        !(raw_scalar_entry
            && contract.codegen_repr() == PhpType::Mixed
            && !tagged_integer_locals.contains(name)
            && (checker.by_ref_captured_locals.contains(name)
                || evidence.references.iter().any(|reference| reference == name)
                || backedges.references.iter().any(|reference| reference == name)))
    });
    // The scalar slot cannot hold that `null`, so the loop head boxes the local, as it does for
    // one that enters holding `null`. A local narrowed from nullable storage already has room for it.
    nullable_scalars.retain(|name| !narrowed.contains(name)
        && checker.local_flow_read_is_stable(name)
        && !checker.typed_local_names.contains_key(name)
        && contracts.iter().all(|(contract, ty)| contract != name || ty.is_int_float_union()));
    if checker.strict_locals {
        for name in &nullable_scalars {
            if let Some(scalar) = snapshot.get(name) {
                checker.nulled_scalar_locals.insert((key.0.clone(), name.clone()), scalar.clone());
            }
        }
    }
    // An `int|float` contract has no room for that `null` either.
    contracts.retain(|(name, _)| !nullable_scalars.contains(name));
    contracts.extend(nullable_scalars.into_iter().map(|name| (name, PhpType::Mixed)));
    // An update-only binding can be read by a later iteration before this source position.
    // Preserve the existing for-header visibility without applying its writes out of order.
    if let Some(update) = update {
        let mut writes = super::super::loop_storage::LoopWrites::default();
        super::super::loop_storage::collect_value_assignment_stmt(update, &mut writes);
        for (name, _) in writes.values {
            if !env.contains_key(name) {
                if let Some(ty) = analysis.fixed.get(name) { env.insert(name.to_string(), ty.clone()); }
            }
        }
    }
    for (name, ty) in incoming {
        let Some(current) = env.get(&name) else { continue; };
        let joined = checker.join_flow_views(current, &ty);
        if &joined != current {
            checker.record_local_storage_effect(&name, &joined);
            env.insert(name, joined);
        }
    }
    let (scope, span) = key;
    if !checker.loop_storage_types.contains_key(&(scope.clone(), span)) {
        checker
            .loop_storage_scope_spans
            .entry(scope.clone())
            .or_default()
            .push(span);
    }
    let recorded = checker.loop_storage_types.entry((scope, span)).or_default();
    for (name, storage_type) in contracts {
        recorded.types.insert(name.clone(), storage_type.clone());
        env.insert(name, storage_type);
    }
}


/// Includes checked counter overflow in a later for iteration without evaluating its update early.
///
/// A declared `int` local is left alone: its step stores an int or throws, so the condition and
/// the next iteration still read an `int`, and the update must still find the declaration to
/// bind the step (`Checker::declared_scalar_binding`).
pub(super) fn prepare_for_update_reads(checker: &mut Checker, update: Option<&Stmt>, env: &mut TypeEnv) {
    let Some(update) = update else { return; };
    let mut writes = super::super::loop_storage::LoopWrites::default();
    super::super::loop_storage::collect_value_assignment_stmt(update, &mut writes);
    for (name, value) in writes.values {
        if matches!(value, super::super::loop_storage::AssignedValue::Increment(_))
            && env.get(name) == Some(&PhpType::Int)
            && !checker.has_fixed_tagged_reference_storage(name, env)
            && checker.declared_scalar_binding(name, env) != Some(PhpType::Int)
        {
            env.insert(name.to_string(), PhpType::Union(vec![PhpType::Int, PhpType::Float]));
        }
    }
}
