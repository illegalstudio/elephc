//! Purpose:
//! Computes fixed-point storage contracts for locals carried around loop back-edges.
//!
//! Called from:
//! - `crate::types::checker::stmt_check::control_flow` before checking a loop body.
//!
//! Key details:
//! - The analysis iterates assignment and array-growth evidence until local types stop changing.
//! - Array locals whose stable representation needs boxed payloads
//!   (or a boxed whole value) get that representation; a local that enters holding `null` and is
//!   assigned something else inside the body gets boxed `Mixed`, so the header holds both the
//!   entering null and the value the back edge carries in (issue #562). Ordinary scalar-flow
//!   inference remains checker-owned.
//! - EIR lowering consumes the checker-recorded contract instead of repeating expression
//!   inference, keeping non-literal RHSs and cascading promotions aligned across both layers.
//! - Tagged nullable integers gain boxed contracts when loop writes can produce a float or Mixed.
//! - A raw `int`/`float`/`bool`/`string` local gets boxed storage when a loop store may hand it
//!   `null` or a `mixed` value read from storage, and a raw `int`/`bool` one when a store hands it
//!   another raw scalar kind (`int` → `float` gives `int|float`, issue #950).
//! - An indexed object element keeps its class when a write stores a subclass or interface
//!   implementation of it, the same nominal upcast EIR's indexed local write keeps.
//! - An `(array)` cast inside a literal uses the same `ArrayCast` classification as the checker,
//!   so a loop-carried array of those casts does not collapse to `array<int>`.

use std::collections::{HashMap, HashSet};

use crate::parser::ast::{ArrayEntry, CastType, Expr, ExprKind, Stmt, StmtKind};
use crate::types::{
    array_key_contiguity_is_unproven, merge_array_key_types, normalized_array_key_type, PhpType,
    TypeEnv,
};

/// Source recorded for a local assignment that may affect a later loop-carried array rebind.
#[derive(Clone)]
pub(super) enum AssignedValue<'a> {
    /// An ordinary assignment whose RHS can be inferred under the evolving environment.
    Expr(&'a Expr),
    /// A binding whose semantic type is declared by its enclosing control-flow construct.
    Known(PhpType),
    /// A binding without a statically available RHS, such as a `foreach` value.
    Opaque,
    /// `$i++` and friends: the type is the variable's OWN, which only the environment knows.
    ///
    /// Distinct from `Opaque` because an increment is not an unknown value. Treating it as one
    /// made `$i` `Mixed` inside the storage fixed point, and a `$out[] = $i` then pinned `$out`
    /// to `array<mixed>` — so `for ($i = 0; …) { $out[] = $i; } return $out;` could not satisfy
    /// a declared `array<int>`, while appending a constant or a parameter always could.
    Increment(&'a str),
}

/// One local array write, including an optional explicit key expression.
struct ArrayWrite<'a> {
    /// Local receiving the element.
    name: &'a str,
    /// Explicit offset for `$array[$key] = value`, or `None` for append forms.
    index: Option<&'a Expr>,
    /// Value stored in the array.
    value: &'a Expr,
    /// Whether an iteration can reach the loop's end without performing this write.
    ///
    /// True under a branch or inside a nested loop. A counter only tracks an array's length while
    /// every iteration writes once, so a skippable write can leave a gap and cannot keep packed
    /// storage. Append forms carry `false` and never consult it — they have no key to gap.
    skippable: bool,
}

/// Computes representation changes for locals already present at loop entry.
///
/// `infer_value` receives the evolving fixed-point environment, so a promotion can cascade
/// through intermediate locals and through later iterations. The result contains only locals
/// that require an up-front representation contract: indexed/associative arrays with boxed
/// `mixed` payloads, boxed values that started null, or tagged integers widened by writes.
/// `tagged_integer_locals` includes physical nullable storage hidden by a coalesced read view.
#[cfg(test)]
fn loop_carried_storage_types(
    body: &[Stmt],
    update: Option<&Stmt>,
    entry: &TypeEnv,
    packed_counter: Option<&str>,
    tagged_integer_locals: &HashSet<String>,
    infer_value: &mut dyn FnMut(&Expr, &TypeEnv) -> Option<PhpType>,
) -> Vec<(String, PhpType)> {
    analyze_loop_storage(body, update, None, entry, packed_counter,
        tagged_integer_locals, &HashSet::new(), &Default::default(), &Default::default(), infer_value,
        ObjectRelations { is_a: &|_, _| false, common: &|_, _| None }).contracts
}

/// Assignment values and executable calls collected without entering nested function bodies.
#[derive(Clone, Default)]
pub(super) struct LoopWrites<'a> {
    pub values: Vec<(&'a str, AssignedValue<'a>)>,
    pub calls: Vec<&'a Expr>,
    pub references: Vec<&'a str>,
    pub containers: Vec<&'a str>,
    /// Local bindings that a reaching path explicitly removes.
    pub unbound: HashSet<&'a str>,
    /// Opaque caller-local effects can replace or remove every binding.
    pub unbind_all: bool,
    /// Shared cells, including by-reference foreach roots, cannot prove local retirement.
    pub shared_bindings: HashSet<&'a str>,
    /// Avoids extra exception inference for the common case of a loop without handlers.
    pub has_catches: bool,
    /// Locals an `&$x` expression or a by-reference array entry hands to other storage.
    ///
    /// Read only by `integer_locals`; the loop fixed point keeps its own reference rules.
    pub taken_references: Vec<&'a str>,
    /// Whether a runtime `include` runs here: the included code can rebind any local.
    pub runtime_include: bool,
}

/// Facts about element writes that the body check applies and the fixed point must share.
#[derive(Default)]
pub(super) struct ElementStorageFacts {
    /// Locals declared `array<K, V>` with a concrete `V`.
    ///
    /// A keyed write cannot widen their value payload: `check_array_assign` rejects a value the
    /// declaration does not admit, and this pass runs before the body's guards are known, so a
    /// value it can only type `mixed` here (`if (!is_bool($v)) { throw … } $map[$k] = $v;`) is
    /// either the declared type when the write is checked or a compile error. Widening the
    /// contract up front instead silently replaced the declared storage for the whole loop.
    pub declared_hash_values: HashSet<String>,
    /// Locals whose value lives in a boxed cell other code can replace (a global, a
    /// by-reference capture). Written as an element they contribute `mixed`, as
    /// `Checker::element_storage_type` decides for the body, so the loop's contract already
    /// holds the boxed payload the write stores.
    pub boxed_volatile_locals: HashSet<String>,
    /// Appended values, by identity, that the body check converts to a declared `array<int>`
    /// local's integer element (`integer_locals::loop_integer_appends`). They contribute `int`,
    /// so integer arithmetic appended in a loop keeps the declared storage.
    pub integer_appends: HashSet<*const Expr>,
}

/// Stable physical contracts and the evidence used to reason about iteration entry reads.
pub(super) struct LoopStorageAnalysis {
    pub contracts: Vec<(String, PhpType)>,
    pub fixed: TypeEnv,
    /// Locals whose contract only comes from a store of another raw kind or of a `mixed` value
    /// read from storage (`scalar_widening_store_contract`, `mixed_store_may_change_kind`).
    ///
    /// Such a store only matters when the next iteration reads it, so the caller keeps these
    /// contracts only for locals some write on a continuing path reaches.
    pub widened: HashSet<String>,
}

/// Nominal class relations of the checked program, as the loop-storage lattice consults them.
///
/// Every object element is one counted object pointer, so these are the two cases in which an
/// indexed array keeps object slots although its items differ in class. EIR lowering applies
/// the same rules (`ir_lower::expr::object_element_join`), which is what keeps the storage this
/// pass predicts equal to the storage the loop body is lowered against.
#[derive(Clone, Copy)]
pub(super) struct ObjectRelations<'a> {
    /// `is_a(class, ancestor)`: the nominal upcast an indexed object element write keeps (see
    /// [`join_indexed_element_write`]).
    pub is_a: &'a dyn Fn(&str, &str) -> bool,
    /// `common(left, right)`: the class an indexed literal holding both keeps as its element
    /// (see [`merge_literal_element_storage`]), or `None` when the two share none.
    pub common: &'a dyn Fn(&str, &str) -> Option<String>,
}

/// Computes loop storage while exposing the same write evidence to read-flow analysis.
///
/// `declared_locals` names the locals with a declared type (`int $x = 1;`): they bind like a
/// parameter, converting each stored value to the declared kind, so no store-driven widening
/// contract applies to them or flows out of them through a copy.
#[allow(clippy::too_many_arguments)]
pub(super) fn analyze_loop_storage<'a>(
    body: &'a [Stmt], update: Option<&'a Stmt>, condition: Option<&'a Expr>,
    entry: &TypeEnv, packed_counter: Option<&str>, tagged_integer_locals: &HashSet<String>,
    declared_locals: &HashSet<String>,
    promotable_candidates: &super::promotable_arrays::PromotableCandidates,
    element_storage: &ElementStorageFacts,
    infer_value: &mut dyn FnMut(&Expr, &TypeEnv) -> Option<PhpType>,
    objects: ObjectRelations<'_>,
) -> LoopStorageAnalysis {
    let mut assignments = LoopWrites::default();
    collect_value_assignments(body, &mut assignments);
    if let Some(update) = update { collect_value_assignment_stmt(update, &mut assignments); }
    if let Some(condition) = condition { collect_value_assignments_from_expr(condition, &mut assignments); }
    let mut writes = Vec::new();
    collect_array_writes(body, &mut writes, false);
    if let Some(update) = update {
        collect_array_write_stmt(update, &mut writes, false);
    }
    let mut foreach_keys = HashSet::new();
    collect_foreach_key_names(body, &mut foreach_keys);
    let mut foreach_values = HashSet::new();
    collect_foreach_value_names(body, &mut foreach_values);

    let mut fixed = entry.clone();
    let mut whole_mixed_sources = HashSet::new();
    loop {
        let previous = fixed.clone();
        apply_assignment_evidence(
            &assignments.values,
            &mut fixed,
            infer_value,
            &mut whole_mixed_sources,
            tagged_integer_locals,
            objects,
        );
        apply_array_write_evidence(
            &writes,
            &mut fixed,
            packed_counter,
            &foreach_keys,
            &foreach_values,
            promotable_candidates,
            element_storage,
            infer_value,
            objects,
        );
        if fixed == previous {
            break;
        }
    }

    // Locals some stored value may set to `null` (the join above can widen `int|null` to a
    // plain `mixed`, which no longer shows the null), or to any kind through a `mixed` value
    // read from storage (`mixed_store_may_change_kind`). A literal `null` store is left to EIR
    // lowering (`apply_null_store_boxing`), which boxes after the loop's closure calls are
    // judged against the raw entry scalar, so those calls keep their direct form. The stored
    // kinds also feed the numeric widening contract (`scalar_widening_store_contract`).
    let mut null_stored: HashSet<&str> = HashSet::new();
    let mut mixed_kind_stored: HashSet<&str> = HashSet::new();
    let mut scalar_stores: HashMap<&str, Vec<PhpType>> = HashMap::new();
    for (name, value) in &assignments.values {
        let stored = match value {
            // Boxed by EIR lowering instead; see above.
            AssignedValue::Expr(expr) if matches!(expr.kind, ExprKind::Null) => continue,
            AssignedValue::Expr(expr) => infer_value(expr, &fixed)
                .or_else(|| precise_scalar_expr_type(expr)),
            AssignedValue::Known(ty) if ty.codegen_repr() == PhpType::Void => continue,
            AssignedValue::Known(ty) => Some(ty.clone()),
            AssignedValue::Opaque | AssignedValue::Increment(_) => continue,
        };
        let Some(stored) = stored else { continue; };
        if type_admits_null(&stored) {
            null_stored.insert(*name);
        }
        let stores = scalar_stores.entry(*name).or_default();
        // Under the fixed point a self-read store (`$t = $t + 1.5`) reads the joined `mixed`
        // and so infers `mixed` too; the first iteration, read against the entry, still shows
        // the kind it stores.
        if let AssignedValue::Expr(expr) = value {
            if let Some(first) = infer_value(expr, entry) {
                if first == PhpType::Mixed && mixed_store_may_change_kind(expr) {
                    mixed_kind_stored.insert(*name);
                }
                stores.push(first);
            }
        }
        stores.push(stored);
    }
    let mut widened = HashSet::new();
    let mut contracts = entry
        .iter()
        .filter_map(|(name, entry_ty)| {
            let fixed_ty = fixed.get(name)?;
            if tagged_integer_locals.contains(name)
                && fixed_ty.codegen_repr() == PhpType::Mixed
                && join_tagged_numeric_flow_type(fixed_ty, fixed_ty).is_some()
            {
                return Some((name.clone(), fixed_ty.clone()));
            }
            if is_array_like(entry_ty) {
                return representation_contract(
                    entry_ty,
                    fixed_ty,
                    whole_mixed_sources.contains(name),
                )
                .map(|contract| (name.clone(), contract));
            }
            null_entry_contract(entry_ty, fixed_ty)
                .or_else(|| {
                    // Tagged `?int` storage already holds `null` in its own representation.
                    let stores_null = null_stored.contains(name.as_str())
                        && !tagged_integer_locals.contains(name);
                    scalar_null_store_contract(entry_ty, stores_null)
                })
                .or_else(|| {
                    if tagged_integer_locals.contains(name) || declared_locals.contains(name) {
                        return None;
                    }
                    let contract = scalar_null_store_contract(
                        entry_ty,
                        mixed_kind_stored.contains(name.as_str()),
                    )
                    .or_else(|| {
                        let stores = scalar_stores.get(name.as_str())?;
                        scalar_widening_store_contract(entry_ty, stores)
                    })?;
                    widened.insert(name.clone());
                    Some(contract)
                })
                .map(|contract| (name.clone(), contract))
        })
        .collect::<Vec<_>>();
    propagate_copy_contracts(&assignments.values, entry, tagged_integer_locals, declared_locals,
        &mut contracts, &mut widened);
    contracts.sort_by(|left, right| left.0.cmp(&right.0));
    LoopStorageAnalysis { contracts, fixed, widened }
}

/// Hands the widening of a loop-carried local on to every raw scalar local the loop copies it
/// into, to a fixed point.
///
/// The stores above are read against the entry, where the source still has its entry kind:
/// `$a = $b; $b = 1.5;` shows `$a` an `int` store, yet the third iteration copies the float.
/// A local assigned a plain variable whose own contract widens it gets at least that contract
/// (`copy_widening_contract`); the copy then carries it on in turn. A declared local neither
/// receives one (its stores convert to the declared kind) nor hands one on (it only ever holds
/// that kind).
fn propagate_copy_contracts(
    assignments: &[(&str, AssignedValue<'_>)], entry: &TypeEnv,
    tagged_integer_locals: &HashSet<String>, declared_locals: &HashSet<String>,
    contracts: &mut Vec<(String, PhpType)>,
    widened: &mut HashSet<String>,
) {
    let copies: Vec<(&str, &str)> = assignments
        .iter()
        .filter_map(|(name, value)| match value {
            AssignedValue::Expr(Expr { kind: ExprKind::Variable(source), .. })
                if source.as_str() != *name => Some((*name, source.as_str())),
            _ => None,
        })
        .collect();
    if copies.is_empty() {
        return;
    }
    loop {
        let mut changed = false;
        for (target, source) in &copies {
            if tagged_integer_locals.contains(*target)
                || declared_locals.contains(*target)
                || declared_locals.contains(*source)
            {
                continue;
            }
            let Some(source_contract) = contracts.iter().find(|(name, _)| name == source)
                .map(|(_, contract)| contract.clone()) else { continue; };
            let Some(entry_ty) = entry.get(*target) else { continue; };
            let Some(candidate) = copy_widening_contract(entry_ty, &source_contract) else {
                continue;
            };
            match contracts.iter_mut().find(|(name, _)| name == target) {
                Some((_, existing)) => {
                    // Only a raw scalar this pass widened is joined; any other contract (null,
                    // array storage) already boxes or owns the slot.
                    if widened.contains(*target)
                        && existing.is_int_float_union()
                        && candidate == PhpType::Mixed
                    {
                        *existing = PhpType::Mixed;
                        changed = true;
                    }
                }
                None => {
                    contracts.push(((*target).to_string(), candidate));
                    widened.insert((*target).to_string());
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
}

/// Returns the contract a raw scalar local of `entry_ty` needs to hold a copy of a local whose
/// loop contract is `source_contract`, or `None` when its entry storage already holds it.
///
/// An `int` copy of an `int|float` local becomes `int|float`; any other raw scalar copy of a
/// number, or a copy of a `mixed` cell, becomes `mixed`.
fn copy_widening_contract(entry_ty: &PhpType, source_contract: &PhpType) -> Option<PhpType> {
    let entry = entry_ty.codegen_repr();
    if !matches!(entry, PhpType::Int | PhpType::Bool | PhpType::Str)
        || matches!(entry_ty, PhpType::Union(_))
    {
        return None;
    }
    if source_contract.is_int_float_union() {
        return Some(if entry == PhpType::Int {
            PhpType::Union(vec![PhpType::Int, PhpType::Float])
        } else {
            PhpType::Mixed
        });
    }
    (source_contract.codegen_repr() == PhpType::Mixed).then_some(PhpType::Mixed)
}

/// Applies every collected local assignment monotonically to one fixed-point iteration.
fn apply_assignment_evidence(
    assignments: &[(&str, AssignedValue<'_>)],
    env: &mut TypeEnv,
    infer_value: &mut dyn FnMut(&Expr, &TypeEnv) -> Option<PhpType>,
    whole_mixed_sources: &mut HashSet<String>,
    tagged_integer_locals: &HashSet<String>,
    objects: ObjectRelations<'_>,
) {
    for (name, source) in assignments {
        let incoming = match source {
            AssignedValue::Expr(expr) if tagged_integer_locals.contains(*name) => infer_value(expr, env)
                .or_else(|| precise_scalar_expr_type(expr)).unwrap_or(PhpType::Mixed),
            AssignedValue::Expr(expr) => infer_storage_value_type(expr, env, infer_value, objects)
                .or_else(|| precise_scalar_expr_type(expr))
                .unwrap_or(PhpType::Mixed),
            AssignedValue::Known(ty) => ty.clone(),
            AssignedValue::Opaque => PhpType::Mixed,
            // A checked update can overflow a tagged integer to float. Preserve its null
            // alternative so the loop contract widens storage without inventing a read guard.
            AssignedValue::Increment(variable) if tagged_integer_locals.contains(*variable) => {
                env.get(*variable).and_then(|ty|
                    join_tagged_numeric_flow_type(ty,
                        &PhpType::Union(vec![PhpType::Int, PhpType::Float])))
                    .unwrap_or(PhpType::Mixed)
            }
            // Keep the existing bounded raw-counter approximation used by array inference.
            AssignedValue::Increment(variable) => match env.get(*variable) {
                Some(PhpType::Int) => PhpType::Int,
                Some(PhpType::Float) => PhpType::Float,
                _ => PhpType::Mixed,
            },
        };
        if env.get(*name).is_some_and(is_array_like)
            && matches!(incoming.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
            && !matches!(source, AssignedValue::Opaque | AssignedValue::Increment(_))
        {
            whole_mixed_sources.insert((*name).to_string());
        }
        let merged = env
            .get(*name)
            .cloned()
            .map(|existing| {
                if tagged_integer_locals.contains(*name) {
                    if let Some(joined) = join_tagged_numeric_flow_type(&existing, &incoming) {
                        return joined;
                    }
                }
                join_loop_flow_type(existing, incoming.clone())
            })
            .unwrap_or(incoming);
        env.insert((*name).to_string(), merged);
    }
}

/// Joins the numeric alternatives of a tagged local without erasing its nullable read type.
fn join_tagged_numeric_flow_type(left: &PhpType, right: &PhpType) -> Option<PhpType> {
    let members = |ty: &PhpType| match ty {
        PhpType::Union(members) => members.clone(),
        _ => vec![ty.clone()],
    };
    let source: Vec<_> = members(left).into_iter().chain(members(right)).collect();
    if source.iter().any(|ty| !matches!(ty, PhpType::Int | PhpType::Float | PhpType::Void)) {
        return None;
    }
    let joined: Vec<_> = [PhpType::Int, PhpType::Float, PhpType::Void].into_iter()
        .filter(|ty| source.contains(ty)).collect();
    Some(if joined.len() == 1 { joined[0].clone() } else { PhpType::Union(joined) })
}

/// Applies indexed-array growth and element-write evidence to one fixed-point iteration.
///
/// `element_storage` carries the two facts about element writes the body check applies and this
/// pass cannot derive from types alone (see [`ElementStorageFacts`]).
#[allow(clippy::too_many_arguments)]
fn apply_array_write_evidence(
    writes: &[ArrayWrite<'_>],
    env: &mut TypeEnv,
    packed_counter: Option<&str>,
    foreach_keys: &HashSet<&str>,
    foreach_values: &HashSet<&str>,
    promotable_candidates: &super::promotable_arrays::PromotableCandidates,
    element_storage: &ElementStorageFacts,
    infer_value: &mut dyn FnMut(&Expr, &TypeEnv) -> Option<PhpType>,
    objects: ObjectRelations<'_>,
) {
    for write in writes {
        let incoming = infer_storage_value_type(write.value, env, infer_value, objects)
            .or_else(|| precise_scalar_expr_type(write.value))
            .unwrap_or(PhpType::Mixed);
        // The same payloads `Checker::element_storage_type` stores as `mixed` in the body.
        let boxed_volatile = matches!(&write.value.kind,
            ExprKind::Variable(name) if element_storage.boxed_volatile_locals.contains(name))
            && matches!(incoming,
                PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Str
                    | PhpType::Array(_) | PhpType::AssocArray { .. });
        let incoming = if boxed_volatile { PhpType::Mixed } else { incoming };
        let integer_append = write.index.is_none()
            && element_storage.integer_appends.contains(&(write.value as *const Expr));
        let incoming = if integer_append { PhpType::Int } else { incoming };
        let Some(current) = env.get(write.name).cloned() else {
            continue;
        };
        let key_type = write.index.map(|index| {
            let inferred = infer_storage_value_type(index, env, infer_value, objects)
                .or_else(|| precise_scalar_expr_type(index))
                .unwrap_or(PhpType::Mixed);
            normalized_array_key_type(index, inferred)
        });
        let array_is_still_empty =
            matches!(&current, PhpType::Array(element) if matches!(element.as_ref(), PhpType::Never));
        let forces_hash = write.index.is_some_and(|index| {
            let literal_string_key = matches!(key_type.as_ref(), Some(PhpType::Str))
                && matches!(index.kind, ExprKind::StringLiteral(_) | ExprKind::Null);
            // The same rule `check_array_assign` applies, and it has to be applied HERE too: this
            // pass fixes the storage for the whole loop and emits the conversion, so a decision it
            // makes alone is the one the body then has to live with.
            // A `foreach` VALUE is any element of its iterable, so nothing bounds it against the
            // array's length either. This pass often has no type for it (`Mixed`), and the write
            // then reached `ArraySetMixedKey`, which keeps an integer key on packed storage and
            // zero-filled the gap: `foreach ([7] as $k) {} $a[$k] = $k;` in a loop built
            // `[null × 7, 7]` where php has `[7 => 7]`.
            let foreach_value_key = matches!(
                &index.kind,
                ExprKind::Variable(name) if foreach_values.contains(name.as_str())
            );
            // Not even a write the loop may skip escapes it: one inside the `foreach` body is
            // marked skippable, yet `foreach ([7] as $k) { $a[$k] = $k; }` still lands at 7.
            let unbounded_integer_key = ((matches!(key_type.as_ref(), Some(PhpType::Int))
                && !write.skippable)
                || foreach_value_key)
                && array_is_still_empty
                && !index_is_trusted_counter(index, packed_counter, foreach_keys)
                && array_key_contiguity_is_unproven(index);
            literal_string_key || unbounded_integer_key
        });
        // `check_array_assign` keeps a promotable candidate's `array<int>` storage under a boxed
        // or unbounded key when the value is an integer or `?int` (codegen promotes the storage at
        // run time instead), so this pass must not widen the loop's contract to `mixed` either.
        let promotable_keep = !forces_hash
            && promotable_candidates.contains(write.name)
            && matches!(&current, PhpType::Array(element) if element.codegen_repr() == PhpType::Int)
            && matches!(incoming.codegen_repr(), PhpType::Int | PhpType::TaggedScalar)
            && write.index.is_some_and(|index| {
                !matches!(&index.kind, ExprKind::Variable(name) if foreach_keys.contains(name.as_str()))
                    && !crate::types::nonempty_array_key_stays_in_range(index)
                    && infer_value(index, env).is_some_and(|key| {
                        matches!(key, PhpType::Mixed | PhpType::Int) || key.is_int_float_union()
                    })
            });
        if promotable_keep {
            continue;
        }
        let updated = match current {
            PhpType::Array(element) if forces_hash => {
                let was_empty = matches!(element.as_ref(), PhpType::Never);
                PhpType::AssocArray {
                    key: Box::new(if was_empty {
                        key_type.unwrap_or(PhpType::Mixed)
                    } else {
                        merge_array_key_types(
                            PhpType::Int,
                            key_type.unwrap_or(PhpType::Mixed),
                        )
                    }),
                    value: Box::new(if was_empty {
                        incoming
                    } else {
                        join_array_payload_type(*element, incoming)
                    }),
                }
            }
            PhpType::Array(element) => {
                PhpType::Array(Box::new(join_indexed_element_write(*element, incoming, objects.is_a)))
            }
            PhpType::AssocArray { key, value } => PhpType::AssocArray {
                key: Box::new(merge_array_key_types(
                    *key,
                    key_type.unwrap_or(PhpType::Int),
                )),
                value: if write.index.is_some()
                    && element_storage.declared_hash_values.contains(write.name)
                {
                    value
                } else {
                    Box::new(join_array_payload_type(*value, incoming))
                },
            },
            other => other,
        };
        env.insert(write.name.to_string(), updated);
    }
}

/// Infers the representation an expression materializes under the evolving loop environment.
///
/// Semantic checker types are authoritative for ordinary expressions, but array literals need
/// storage-aware element inference: direct variables and array reads can change representation
/// as the fixed point evolves, while the remaining literal elements follow the same syntactic
/// fallback used by EIR literal lowering.
fn infer_storage_value_type(
    expr: &Expr,
    env: &TypeEnv,
    infer_value: &mut dyn FnMut(&Expr, &TypeEnv) -> Option<PhpType>,
    objects: ObjectRelations<'_>,
) -> Option<PhpType> {
    match &expr.kind {
        ExprKind::Variable(name) => env.get(name).cloned().or_else(|| infer_value(expr, env)),
        ExprKind::ArrayLiteral(items) => {
            let mut element = PhpType::Never;
            for item in items {
                let next = infer_array_literal_element_storage(item, env, infer_value, objects);
                element = merge_literal_element_storage(element, next, objects);
            }
            Some(PhpType::Array(Box::new(element)))
        }
        ExprKind::ArrayLiteralAssoc(entries) => {
            let mut key = PhpType::Never;
            let mut value = PhpType::Never;
            for (key_expr, value_expr) in entries {
                let next_key = infer_value(key_expr, env)
                    .unwrap_or_else(|| {
                        crate::types::checker::infer_expr_type_syntactic(key_expr)
                    })
                    .codegen_repr();
                let next_value =
                    infer_array_literal_element_storage(value_expr, env, infer_value, objects);
                key = merge_materialized_array_element(key, next_key);
                value = merge_materialized_array_element(value, next_value);
            }
            Some(PhpType::AssocArray {
                key: Box::new(key),
                value: Box::new(value),
            })
        }
        ExprKind::ErrorSuppress(inner) => {
            infer_storage_value_type(inner, env, infer_value, objects)
        }
        ExprKind::Ternary {
            then_expr,
            else_expr,
            ..
        } => {
            let then_ty = infer_storage_value_type(then_expr, env, infer_value, objects)?;
            let else_ty = infer_storage_value_type(else_expr, env, infer_value, objects)?;
            Some(join_loop_flow_type(then_ty, else_ty))
        }
        _ => infer_value(expr, env),
    }
}

/// Infers one indexed/associative literal element's concrete runtime storage representation.
///
/// An `(array)` cast is classified with `ArrayCast` from the source's type in this
/// environment. The syntactic fallback answers `int` for a cast it does not recognise,
/// which would record the surrounding literal as an array of ints.
fn infer_array_literal_element_storage(
    item: &Expr,
    env: &TypeEnv,
    infer_value: &mut dyn FnMut(&Expr, &TypeEnv) -> Option<PhpType>,
    objects: ObjectRelations<'_>,
) -> PhpType {
    match &item.kind {
        ExprKind::Variable(name) => env
            .get(name)
            .cloned()
            .or_else(|| infer_value(item, env))
            .unwrap_or(PhpType::Mixed)
            .codegen_repr(),
        ExprKind::ArrayAccess { array, .. } => {
            let source = infer_storage_value_type(array, env, infer_value, objects)
                .or_else(|| infer_value(array, env))
                .unwrap_or(PhpType::Mixed)
                .codegen_repr();
            match source {
                PhpType::Array(element) => array_read_storage_type(*element),
                PhpType::AssocArray { value, .. } => array_read_storage_type(*value),
                PhpType::Str => PhpType::Str,
                _ => PhpType::Mixed,
            }
        }
        ExprKind::ArrayLiteral(_) | ExprKind::ArrayLiteralAssoc(_) => {
            infer_storage_value_type(item, env, infer_value, objects)
                .unwrap_or(PhpType::Mixed)
                .codegen_repr()
        }
        ExprKind::Spread(inner) => match infer_storage_value_type(inner, env, infer_value, objects)
            .unwrap_or(PhpType::Mixed)
            .codegen_repr()
        {
            PhpType::Array(element) => *element,
            PhpType::AssocArray { value, .. } => *value,
            _ => PhpType::Mixed,
        },
        ExprKind::Cast {
            target: CastType::Array,
            expr: inner,
        } => crate::types::array_cast_result_type(&array_cast_source_type_for_storage(
            inner, env, infer_value,
        ))
        .codegen_repr(),
        ExprKind::FunctionCall { .. }
        | ExprKind::MethodCall { .. }
        | ExprKind::StaticMethodCall { .. }
        | ExprKind::PropertyAccess { .. }
        | ExprKind::ConstRef(_) => infer_value(item, env)
            .unwrap_or_else(|| crate::types::checker::infer_expr_type_syntactic(item))
            .codegen_repr(),
        _ => crate::types::checker::infer_expr_type_syntactic(item).codegen_repr(),
    }
}

/// Returns the PHP type an `(array)` cast inside a literal classifies.
///
/// Variables prefer the fixed-point environment, which is the storage the next iteration
/// will load. The literal `null` is `Void` so the cast is an empty array; the element
/// storage of a null literal is `Mixed` and would take the runtime-dispatch arm instead.
/// Every cast, including nested `(object)` and `(array)`, uses the same result type as
/// EIR lowering. A source the checker cannot type is `Mixed` rather than the syntactic
/// `int` guess.
fn array_cast_source_type_for_storage(
    expr: &Expr,
    env: &TypeEnv,
    infer_value: &mut dyn FnMut(&Expr, &TypeEnv) -> Option<PhpType>,
) -> PhpType {
    match &expr.kind {
        ExprKind::Null => PhpType::Void,
        ExprKind::Variable(name) => env
            .get(name)
            .cloned()
            .or_else(|| infer_value(expr, env))
            .unwrap_or(PhpType::Mixed),
        ExprKind::Cast { target, expr: inner } => crate::types::php_cast_result_type(
            target,
            &array_cast_source_type_for_storage(inner, env, infer_value),
        ),
        _ => infer_value(expr, env).unwrap_or(PhpType::Mixed),
    }
}

/// Adds the miss-capable tagged representation used by integer array reads on tagged targets.
fn array_read_storage_type(element: PhpType) -> PhpType {
    if crate::codegen::sentinels::null_repr_is_tagged()
        && matches!(element.codegen_repr(), PhpType::Int)
    {
        PhpType::TaggedScalar
    } else {
        element.codegen_repr()
    }
}

/// Merges the storage of two items of one indexed array literal.
///
/// Items of related classes keep object slots typed as their common class, as the checker's
/// `merge_array_element_type` and EIR's `merge_ir_literal_element_type` both decide for the
/// same literal. Every other pair follows [`merge_materialized_array_element`].
fn merge_literal_element_storage(
    left: PhpType, right: PhpType, objects: ObjectRelations<'_>,
) -> PhpType {
    if let (PhpType::Object(left_class), PhpType::Object(right_class)) = (&left, &right) {
        if left_class != right_class {
            if let Some(common) = (objects.common)(left_class, right_class) {
                return PhpType::Object(common);
            }
        }
    }
    merge_materialized_array_element(left, right)
}

/// Merges two materialized literal element representations.
fn merge_materialized_array_element(left: PhpType, right: PhpType) -> PhpType {
    if matches!(left, PhpType::Never) {
        return right;
    }
    if matches!(right, PhpType::Never) {
        return left;
    }
    if left.codegen_repr() == right.codegen_repr() {
        left
    } else {
        PhpType::Mixed
    }
}

/// Joins two possible values of a local on the loop-storage lattice.
fn join_loop_flow_type(existing: PhpType, incoming: PhpType) -> PhpType {
    if existing == incoming {
        return existing;
    }
    if let Some(pointer) = join_pointer_flow_types(&existing, &incoming) {
        return pointer;
    }
    if existing.is_php_array() || incoming.is_php_array() {
        // A boxed representation need not erase a proven packed-or-hash array contract.
        return if is_array_like(&existing) && is_array_like(&incoming) {
            PhpType::php_array()
        } else {
            PhpType::Mixed
        };
    }
    match (existing, incoming) {
        (PhpType::Array(left), PhpType::Array(right)) => {
            PhpType::Array(Box::new(join_array_payload_type(*left, *right)))
        }
        (
            PhpType::AssocArray {
                key: left_key,
                value: left_value,
            },
            PhpType::AssocArray {
                key: right_key,
                value: right_value,
            },
        ) if left_key.codegen_repr() == right_key.codegen_repr() => PhpType::AssocArray {
            key: left_key,
            value: Box::new(join_array_payload_type(*left_value, *right_value)),
        },
        (PhpType::Array(element), PhpType::AssocArray { key, value })
        | (PhpType::AssocArray { key, value }, PhpType::Array(element)) => {
            let array_was_empty = matches!(element.as_ref(), PhpType::Never);
            PhpType::AssocArray {
                key: if array_was_empty {
                    key
                } else {
                    Box::new(merge_array_key_types(PhpType::Int, *key))
                },
                value: Box::new(if array_was_empty {
                    *value
                } else {
                    join_array_payload_type(*element, *value)
                }),
            }
        }
        (PhpType::Array(array), PhpType::Void | PhpType::Never)
        | (PhpType::Void | PhpType::Never, PhpType::Array(array)) => PhpType::Array(array),
        (PhpType::AssocArray { key, value }, PhpType::Void | PhpType::Never)
        | (PhpType::Void | PhpType::Never, PhpType::AssocArray { key, value }) => {
            PhpType::AssocArray { key, value }
        }
        (left, right) if left.codegen_repr() == right.codegen_repr() => left,
        _ => PhpType::Mixed,
    }
}

/// Joins `null` and pointer values of one local into the pointer word they share.
///
/// A `?ptr<T>` is one pointer word where `null` is address 0, so `null`, pointers and `?ptr<T>`
/// values join to that pointer (`?ptr<T>` when either side can be `null`) instead of boxed
/// `mixed`. Two different targets, or a target and an untyped `ptr`, join to the untyped `ptr`,
/// which nothing narrows again: the fixed point replays every assignment until the environment
/// stops changing, so the join must only move up (`$p = $a; $p = $b; $p = $c;` over three
/// targets would otherwise flip between `ptr` and the last target forever). Returns `None`
/// unless both sides are one of these shapes and at least one of them holds a pointer.
fn join_pointer_flow_types(existing: &PhpType, incoming: &PhpType) -> Option<PhpType> {
    /// Splits a flow type into its pointer (none for `null`) and whether it can be `null`.
    fn split(ty: &PhpType) -> Option<(Option<PhpType>, bool)> {
        match ty {
            PhpType::Pointer(_) => Some((Some(ty.clone()), false)),
            PhpType::Void | PhpType::Never => Some((None, true)),
            PhpType::Union(members) => {
                crate::types::nullable_pointer_union_member(members).map(|p| (Some(p), true))
            }
            _ => None,
        }
    }
    let (left, left_null) = split(existing)?;
    let (right, right_null) = split(incoming)?;
    let pointer = match (left, right) {
        (Some(left), Some(right)) if left == right => left,
        (Some(_), Some(_)) => PhpType::Pointer(None),
        (Some(pointer), None) | (None, Some(pointer)) => pointer,
        (None, None) => return None,
    };
    Some(if left_null || right_null {
        PhpType::Union(vec![pointer, PhpType::Void])
    } else {
        pointer
    })
}

/// Joins array payload types so every live element has one stable runtime representation.
fn join_array_payload_type(existing: PhpType, incoming: PhpType) -> PhpType {
    if existing == incoming || existing.codegen_repr() == incoming.codegen_repr() {
        return existing;
    }
    if matches!(existing, PhpType::Never) {
        return incoming;
    }
    if matches!(incoming, PhpType::Never) {
        return existing;
    }
    PhpType::Mixed
}

/// Joins a value written into an indexed array's elements with the element type it already has.
///
/// An object element keeps its class when the written object is an instance of it (the class,
/// a subclass, or an implementation of the element interface): every object element is one
/// counted pointer, and EIR lowering keeps the same element view for that write instead of
/// emitting `Op::ArrayToMixed` (`ir_lower::stmt::array_write_storage`). Any other pair, including
/// a wider or sibling class, still joins on the representation lattice.
fn join_indexed_element_write(
    existing: PhpType, incoming: PhpType, object_is_a: &dyn Fn(&str, &str) -> bool,
) -> PhpType {
    if let (PhpType::Object(element), PhpType::Object(value)) = (&existing, &incoming) {
        if !element.is_empty() && object_is_a(value, element) {
            return existing;
        }
    }
    join_array_payload_type(existing, incoming)
}

/// Returns the concrete pre-loop storage contract required by a fixed-point result.
fn representation_contract(
    entry: &PhpType,
    fixed: &PhpType,
    has_whole_mixed_source: bool,
) -> Option<PhpType> {
    if fixed.is_php_array() {
        return (!entry.is_php_array()).then(|| fixed.clone());
    }
    match (entry.codegen_repr(), fixed.codegen_repr()) {
        (PhpType::Array(entry_element), PhpType::Array(fixed_element))
            if entry_element.codegen_repr() != PhpType::Mixed
                && fixed_element.codegen_repr() == PhpType::Mixed =>
        {
            Some(PhpType::Array(Box::new(PhpType::Mixed)))
        }
        (
            PhpType::AssocArray {
                value: entry_value,
                ..
            },
            PhpType::AssocArray {
                key: fixed_key,
                value: fixed_value,
            },
        ) if entry_value.codegen_repr() != PhpType::Mixed
            && fixed_value.codegen_repr() == PhpType::Mixed =>
        {
            Some(PhpType::AssocArray {
                key: fixed_key,
                value: Box::new(PhpType::Mixed),
            })
        }
        (PhpType::Array(_), fixed @ PhpType::AssocArray { .. }) => Some(fixed),
        (entry_repr, PhpType::Mixed)
            if entry_repr != PhpType::Mixed && has_whole_mixed_source =>
        {
            Some(PhpType::Mixed)
        }
        _ => None,
    }
}

/// Recognizes concrete array storage and the boxed, non-null PHP array contract.
fn is_array_like(ty: &PhpType) -> bool {
    ty.is_php_array() || matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. })
}

/// The contract for a local that enters the loop holding `null` and is assigned something else
/// inside it.
///
/// The body is checked ONCE, with the entry environment, so without this the header keeps the
/// first iteration's `null` for the whole loop — and every later iteration re-enters holding
/// whatever the previous one stored. `$n = null; for (…) { if ($n === null) { $n = 0; } $n++;
/// echo $n; }` printed `111` where PHP prints `123`: the guard was folded as always-true
/// because the loaded value was typed `null` (issue #562).
///
/// Boxed `Mixed` rather than the fixed-point join: the join of `null` and `int` is already
/// `Mixed`, but the join of `null` and `array` is `array` — right for an array-typed entry that
/// is merely growing, wrong here, because the FIRST read still happens before the assignment
/// and still sees null. `Mixed` is the one representation that holds both on every path, which
/// is also what makes the `=== null` guard a real runtime tag test instead of a folded
/// constant.
///
/// A local assigned only pointers (packed record addresses read from a buffer included) gets
/// `?ptr<T>` instead: one pointer word holds both on every path, with `null` as address 0, so
/// `=== null` tests the address and field reads reach the record rather than a boxed cell.
fn null_entry_contract(entry_ty: &PhpType, fixed_ty: &PhpType) -> Option<PhpType> {
    if !matches!(entry_ty.codegen_repr(), PhpType::Void) {
        return None;
    }
    if matches!(fixed_ty.codegen_repr(), PhpType::Void) {
        return None;
    }
    if crate::types::is_nullable_pointer_type(fixed_ty) {
        return Some(fixed_ty.clone());
    }
    Some(PhpType::Mixed)
}

/// Returns the boxed `Mixed` contract of a local that enters a loop holding a raw scalar the
/// body may set to `null` through any value (`$t = $c ? null : 1`, a `?int` call, `$x ?? null`).
///
/// An `int`, `float`, `bool` or `string` slot has no `null` of its own, so the null a later
/// iteration reads back would be `int(0)`; the literal-`null` store is the same shape, boxed by
/// `ir_lower::stmt::conditionals::apply_null_store_boxing`. A local whose stores never admit
/// `null` gets no contract, so numeric widening (`int` to `float`) is not boxed here.
fn scalar_null_store_contract(entry_ty: &PhpType, stores_null: bool) -> Option<PhpType> {
    let raw_scalar = matches!(
        entry_ty.codegen_repr(),
        PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::Str
    );
    (raw_scalar && stores_null).then_some(PhpType::Mixed)
}

/// Returns the contract of a local that enters a loop holding a raw `int`, `bool` or `string`
/// while the body may store a raw scalar of another of the kinds `int`, `float` and `bool`
/// (`$t = 0; … $t += 1.5;`, `$s = "a"; … $s = $i + 1;`).
///
/// The body is checked once against the entry slot, so without a contract the next iteration
/// reloaded the stored float through the `int` slot and each pass lost its fraction (issue
/// #950). The slot must keep the entry kind too: a loop that never runs leaves `int(0)`, not
/// `float(0)`. An `int` that may become a `float` gets the `int|float` union; a `bool` or
/// `string` on either side gets `Mixed`. Both are one boxed cell.
///
/// For an `int` entry only exact kinds count. An `int|float` store is what checked integer
/// arithmetic already produces (`$t += 1` may overflow), and its storage has its own handling;
/// boxing every integer accumulator for it would cost every counting loop. A `bool` or `string`
/// entry has no such case, so any number widens it, `int|float` or the plain `mixed` checked
/// arithmetic can also be typed. A `float` entry already holds an `int` store correctly, and a
/// `string` store, or a plain `mixed` one into an `int`, is left to the paths that handle it.
fn scalar_widening_store_contract(entry_ty: &PhpType, stores: &[PhpType]) -> Option<PhpType> {
    let entry = entry_ty.codegen_repr();
    if !matches!(entry, PhpType::Int | PhpType::Bool | PhpType::Str)
        || matches!(entry_ty, PhpType::Union(_))
    {
        return None;
    }
    // For a `bool` or `string` entry a number is a kind change whatever its static shape:
    // checked arithmetic is typed `int|float`, or plain `mixed` (`$s = $i + 1`).
    if entry != PhpType::Int
        && stores.iter().any(|store| store.is_int_float_union() || *store == PhpType::Mixed)
    {
        return Some(PhpType::Mixed);
    }
    let widening: Vec<PhpType> = stores
        .iter()
        .filter(|store| !matches!(store, PhpType::Union(_)))
        .map(PhpType::codegen_repr)
        .filter(|kind| matches!(kind, PhpType::Int | PhpType::Float | PhpType::Bool) && *kind != entry)
        .collect();
    if widening.is_empty() {
        return None;
    }
    if entry == PhpType::Int && widening.iter().all(|kind| *kind == PhpType::Float) {
        Some(PhpType::Union(vec![PhpType::Int, PhpType::Float]))
    } else {
        Some(PhpType::Mixed)
    }
}

/// Returns whether a store typed plain `mixed` hands the local a value read from storage rather
/// than computed: an array element, a property, a call result, a variable, or a `?:`/`??`/`match`
/// choosing between them.
///
/// Such a value may be `null`, a string or a float, which a raw `int` slot read back as `int(0)`
/// or truncated (#2572: `$u = $arr[$i]` over `[1, null, 3]`, or `[1, "s"]`). Arithmetic typed
/// `mixed` is left out: it only yields numbers, and boxing every `$total += $f($i)` made the
/// bounded closure counter loop 12x slower.
fn mixed_store_may_change_kind(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::ArrayAccess { .. }
        | ExprKind::Variable(_)
        | ExprKind::FunctionCall { .. }
        | ExprKind::ClosureCall { .. }
        | ExprKind::ExprCall { .. }
        | ExprKind::MethodCall { .. }
        | ExprKind::NullsafeMethodCall { .. }
        | ExprKind::NullsafeDynamicMethodCall { .. }
        | ExprKind::StaticMethodCall { .. }
        | ExprKind::PropertyAccess { .. }
        | ExprKind::DynamicPropertyAccess { .. }
        | ExprKind::NullsafePropertyAccess { .. }
        | ExprKind::NullsafeDynamicPropertyAccess { .. }
        | ExprKind::StaticPropertyAccess { .. }
        | ExprKind::Ternary { .. }
        | ExprKind::ShortTernary { .. }
        | ExprKind::NullCoalesce { .. }
        | ExprKind::Match { .. } => true,
        ExprKind::ErrorSuppress(inner) => mixed_store_may_change_kind(inner),
        _ => false,
    }
}

/// Returns whether a value of `ty` is typed to admit PHP `null`: `null` itself or a union
/// with it. `mixed` is not counted here: boxing every local stored a `mixed` value measured 3x
/// slower on loops whose values are never `null`; [`mixed_store_may_change_kind`] keeps only
/// the `mixed` values read from storage.
fn type_admits_null(ty: &PhpType) -> bool {
    match ty {
        PhpType::Void => true,
        PhpType::Union(members) => members.iter().any(type_admits_null),
        _ => false,
    }
}

/// Returns a self-evident scalar type when semantic inference is unavailable.
fn precise_scalar_expr_type(value: &Expr) -> Option<PhpType> {
    match &value.kind {
        ExprKind::IntLiteral(_) => Some(PhpType::Int),
        ExprKind::FloatLiteral(_) => Some(PhpType::Float),
        ExprKind::StringLiteral(_) => Some(PhpType::Str),
        ExprKind::BoolLiteral(_) => Some(PhpType::Bool),
        ExprKind::Null => Some(PhpType::Void),
        ExprKind::Cast { target, .. } => match target {
            CastType::Int => Some(PhpType::Int),
            CastType::Float => Some(PhpType::Float),
            CastType::String => Some(PhpType::Str),
            CastType::Bool => Some(PhpType::Bool),
            CastType::Array | CastType::Object => None,
        },
        ExprKind::ErrorSuppress(inner) => precise_scalar_expr_type(inner),
        _ => None,
    }
}

/// Returns every local a loop may assign on some iteration: in its condition, body, or update.
///
/// EIR lowering uses it for the entry shape the checker's environment cannot see: a local whose
/// LOWERING fact is `null` at the loop head (`$o = new C; $o = null; for (…) { … $o = new C; }`
/// keeps the checker's `C` type) while the body assigns it. See
/// `ir_lower::stmt::conditionals::apply_null_entry_boxing`.
pub(crate) fn loop_assigned_local_names(
    condition: Option<&Expr>,
    body: &[Stmt],
    update: Option<&Stmt>,
) -> HashSet<String> {
    let mut assignments = LoopWrites::default();
    if let Some(condition) = condition {
        collect_value_assignments_from_expr(condition, &mut assignments);
    }
    collect_value_assignments(body, &mut assignments);
    if let Some(update) = update {
        collect_value_assignment_stmt(update, &mut assignments);
    }
    assignments
        .values
        .into_iter()
        .map(|(name, _)| name.to_string())
        .collect()
}

/// Returns every local a loop may assign the literal `null` on some iteration.
///
/// EIR lowering uses it beside [`loop_assigned_local_names`] for the opposite entry shape: a
/// local that enters holding a raw scalar while the body may store `null`
/// (`$t = 1; while ($n > 5) { $t = null; }`). Such a slot holds both untagged, and a loop exit
/// keeps the body's facts, so the read after a loop that never ran saw `null`. See
/// `ir_lower::stmt::conditionals::apply_null_store_boxing`.
pub(crate) fn loop_null_assigned_local_names(
    condition: Option<&Expr>,
    body: &[Stmt],
    update: Option<&Stmt>,
) -> HashSet<String> {
    let mut assignments = LoopWrites::default();
    if let Some(condition) = condition {
        collect_value_assignments_from_expr(condition, &mut assignments);
    }
    collect_value_assignments(body, &mut assignments);
    if let Some(update) = update {
        collect_value_assignment_stmt(update, &mut assignments);
    }
    assignments
        .values
        .into_iter()
        .filter(|(_, value)| match value {
            AssignedValue::Expr(expr) => matches!(expr.kind, ExprKind::Null),
            AssignedValue::Known(ty) => ty.codegen_repr() == PhpType::Void,
            AssignedValue::Opaque | AssignedValue::Increment(_) => false,
        })
        .map(|(name, _)| name.to_string())
        .collect()
}

/// Collects local assignments from every statement in source traversal order.
fn collect_value_assignments<'a>(
    statements: &'a [Stmt],
    out: &mut LoopWrites<'a>,
) {
    for statement in statements {
        collect_value_assignment_stmt(statement, out);
    }
}

/// Collects local assignments from one statement and its executable nested bodies.
pub(super) fn collect_value_assignment_stmt<'a>(
    statement: &'a Stmt,
    out: &mut LoopWrites<'a>,
) {
    match &statement.kind {
        StmtKind::Assign { name, value } | StmtKind::TypedAssign { name, value, .. } => {
            collect_value_assignments_from_expr(value, out);
            out.values.push((name, AssignedValue::Expr(value)));
        }
        StmtKind::RefAssign { target, source } => {
            collect_value_assignments_from_expr(source, out);
            out.values.push((target, AssignedValue::Opaque));
            if let ExprKind::Variable(name) = &source.kind { out.references.push(name); }
        }
        StmtKind::ListUnpack { vars, value } => {
            collect_value_assignments_from_expr(value, out);
            out.values.extend(
                vars.iter()
                    .map(|name| (name.as_str(), AssignedValue::Opaque)),
            );
        }
        StmtKind::ArrayAssign { array, index, value } => {
            out.containers.push(array);
            collect_value_assignments_from_expr(index, out);
            collect_value_assignments_from_expr(value, out);
        }
        StmtKind::NestedArrayAssign { target, value } => {
            if let Some(root) = local_container_write_root(target) { out.containers.push(root); }
            collect_value_assignments_from_expr(target, out);
            collect_value_assignments_from_expr(value, out);
        }
        StmtKind::ArrayPush { array, value } => {
            out.containers.push(array);
            collect_value_assignments_from_expr(value, out);
        }
        StmtKind::PropertyAssign { object, value, .. }
        | StmtKind::PropertyArrayPush { object, value, .. } => {
            collect_value_assignments_from_expr(object, out);
            collect_value_assignments_from_expr(value, out);
        }
        StmtKind::PropertyArrayAssign {
            object,
            index,
            value,
            ..
        } => {
            collect_value_assignments_from_expr(object, out);
            collect_value_assignments_from_expr(index, out);
            collect_value_assignments_from_expr(value, out);
        }
        StmtKind::StaticPropertyAssign { value, .. }
        | StmtKind::StaticPropertyArrayPush { value, .. } => {
            collect_value_assignments_from_expr(value, out);
        }
        StmtKind::StaticPropertyArrayAssign { index, value, .. } => {
            collect_value_assignments_from_expr(index, out);
            collect_value_assignments_from_expr(value, out);
        }
        StmtKind::Foreach {
            array,
            key_var,
            value_var,
            value_by_ref,
            body,
            ..
        } => {
            if *value_by_ref {
                out.shared_bindings.insert(value_var);
                if let Some(root) = local_container_write_root(array) { out.shared_bindings.insert(root); }
            }
            collect_value_assignments_from_expr(array, out);
            if let Some(key_var) = key_var {
                out.values.push((key_var, AssignedValue::Opaque));
            }
            out.values.push((value_var, AssignedValue::Opaque));
            collect_value_assignments(body, out);
        }
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => {
            collect_value_assignments_from_expr(condition, out);
            collect_value_assignments(then_body, out);
            for (condition, body) in elseif_clauses {
                collect_value_assignments_from_expr(condition, out);
                collect_value_assignments(body, out);
            }
            if let Some(else_body) = else_body {
                collect_value_assignments(else_body, out);
            }
        }
        StmtKind::IfDef {
            then_body,
            else_body,
            ..
        } => {
            collect_value_assignments(then_body, out);
            if let Some(else_body) = else_body {
                collect_value_assignments(else_body, out);
            }
        }
        StmtKind::While { condition, body } | StmtKind::DoWhile { condition, body } => {
            collect_value_assignments_from_expr(condition, out);
            collect_value_assignments(body, out);
        }
        StmtKind::For {
            init,
            condition,
            update,
            body,
        } => {
            if let Some(init) = init {
                collect_value_assignment_stmt(init, out);
            }
            if let Some(condition) = condition {
                collect_value_assignments_from_expr(condition, out);
            }
            collect_value_assignments(body, out);
            if let Some(update) = update {
                collect_value_assignment_stmt(update, out);
            }
        }
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => {
            collect_value_assignments_from_expr(subject, out);
            for (values, body) in cases {
                for value in values {
                    collect_value_assignments_from_expr(value, out);
                }
                collect_value_assignments(body, out);
            }
            if let Some(default) = default {
                collect_value_assignments(default, out);
            }
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            out.has_catches |= !catches.is_empty();
            collect_value_assignments(try_body, out);
            for catch in catches {
                if let Some(variable) = &catch.variable {
                    let catch_type = if catch.exception_types.len() == 1 {
                        PhpType::Object(
                            catch.exception_types[0]
                                .as_str()
                                .trim_start_matches('\\')
                                .to_string(),
                        )
                    } else {
                        PhpType::Object("Throwable".to_string())
                    };
                    out.values.push((variable, AssignedValue::Known(catch_type)));
                }
                collect_value_assignments(&catch.body, out);
            }
            if let Some(finally_body) = finally_body {
                collect_value_assignments(finally_body, out);
            }
        }
        StmtKind::IncludeOnceGuard { body, .. }
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::Synthetic(body) => collect_value_assignments(body, out),
        StmtKind::Include { path, .. } => {
            out.runtime_include = true;
            collect_value_assignments_from_expr(path, out);
        }
        StmtKind::ExprStmt(expr)
        | StmtKind::Echo(expr)
        | StmtKind::Throw(expr)
        | StmtKind::ConstDecl { value: expr, .. } => {
            collect_value_assignments_from_expr(expr, out);
        }
        StmtKind::Global { vars } => out.shared_bindings.extend(vars.iter().map(String::as_str)),
        StmtKind::StaticVar { name, init } => {
            out.shared_bindings.insert(name);
            collect_value_assignments_from_expr(init, out);
        }
        StmtKind::Return(Some(expr)) => collect_value_assignments_from_expr(expr, out),
        _ => {}
    }
}

/// Collects assignment expressions and increment/decrement writes from an expression tree.
pub(super) fn collect_value_assignments_from_expr<'a>(
    expr: &'a Expr,
    out: &mut LoopWrites<'a>,
) {
    if let ExprKind::FunctionCall { name, args, .. } = &expr.kind {
        let name = name.trim_start_matches('\\');
        if name.eq_ignore_ascii_case("unset") {
            out.unbound.extend(args.iter().filter_map(|arg| match &arg.kind {
                ExprKind::Variable(name) => Some(name.as_str()),
                _ => None,
            }));
        } else if name.eq_ignore_ascii_case("eval") || name.eq_ignore_ascii_case("extract") {
            out.unbind_all = true;
        }
    }
    if let ExprKind::Closure { capture_refs, .. } = &expr.kind {
        out.references.extend(capture_refs.iter().map(String::as_str));
    }
    match &expr.kind {
        ExprKind::Reference(inner) => out.taken_references.extend(local_container_write_root(inner)),
        ExprKind::ArrayLiteralMixed(entries) => {
            for entry in entries {
                if let ArrayEntry::Reference(value) | ArrayEntry::KeyReference(_, value) = entry {
                    out.taken_references.extend(local_container_write_root(value));
                }
            }
        }
        _ => {}
    }
    if matches!(expr.kind,
        ExprKind::FunctionCall { .. } | ExprKind::MethodCall { .. }
        | ExprKind::NullsafeMethodCall { .. } | ExprKind::NullsafeDynamicMethodCall { .. }
        | ExprKind::StaticMethodCall { .. } | ExprKind::ClosureCall { .. }
        | ExprKind::ExprCall { .. } | ExprKind::NewObject { .. }
        | ExprKind::NewScopedObject { .. } | ExprKind::NewGeneric { .. }
        | ExprKind::NewDynamic { .. } | ExprKind::NewDynamicObject { .. }
        | ExprKind::Closure { .. })
    { out.calls.push(expr); }
    match &expr.kind {
        ExprKind::Assignment {
            target,
            value,
            prelude,
            result_target,
            ..
        } => {
            collect_value_assignments(prelude, out);
            collect_value_assignments_from_expr(value, out);
            if let ExprKind::Variable(name) = &target.kind {
                out.values.push((name, AssignedValue::Expr(value)));
            } else if matches!(target.kind, ExprKind::ArrayAccess { .. }) {
                if let Some(root) = local_container_write_root(target) { out.containers.push(root); }
            }
            collect_value_assignments_from_expr(target, out);
            if let Some(result_target) = result_target {
                collect_value_assignments_from_expr(result_target, out);
            }
        }
        ExprKind::PreIncrement(name)
        | ExprKind::PostIncrement(name)
        | ExprKind::PreDecrement(name)
        | ExprKind::PostDecrement(name) => out.values.push((name, AssignedValue::Increment(name))),
        _ => visit_child_expressions(expr, &mut |child| {
            collect_value_assignments_from_expr(child, out)
        }),
    }
}

/// Finds a local container whose payload an indexed or nested target can mutate.
fn local_container_write_root(expr: &Expr) -> Option<&str> {
    match &expr.kind {
        ExprKind::Variable(name) => Some(name),
        ExprKind::ArrayAccess { array, .. } | ExprKind::ErrorSuppress(array)
        | ExprKind::NamedArg { value: array, .. } => local_container_write_root(array),
        _ => None,
    }
}

/// Collects local indexed/associative array element writes from executable statements.
fn collect_array_writes<'a>(
    statements: &'a [Stmt],
    out: &mut Vec<ArrayWrite<'a>>,
    skippable: bool,
) {
    for statement in statements {
        collect_array_write_stmt(statement, out, skippable);
    }
}

/// Returns true when this index is the loop counter that provably tracks the array's length.
///
/// `packed_counter` is only ever `Some` for a `for` loop this pass is stabilizing, and only when
/// `packed_counter::packed_for_counter` proved the shape: initialized to `0`, advanced by `$i++`,
/// never reassigned, never jumped past by a `continue`. A `foreach` key is excluded even when it
/// matches: it is a runtime-tagged cell that may hold a string, so `Op::ArraySetMixedKey` decides
/// its storage at run time and this pass must not pin it.
fn index_is_trusted_counter(
    index: &Expr,
    packed_counter: Option<&str>,
    foreach_keys: &HashSet<&str>,
) -> bool {
    let ExprKind::Variable(name) = &index.kind else {
        return false;
    };
    foreach_keys.contains(name.as_str()) || packed_counter == Some(name.as_str())
}

/// Collects every local bound as a `foreach` VALUE anywhere in a loop body.
fn collect_foreach_value_names<'a>(statements: &'a [Stmt], out: &mut HashSet<&'a str>) {
    for statement in statements {
        if let StmtKind::Foreach {
            value_var, body, ..
        } = &statement.kind
        {
            out.insert(value_var.as_str());
            collect_foreach_value_names(body, out);
            continue;
        }
        for nested in nested_statement_bodies(statement) {
            collect_foreach_value_names(nested, out);
        }
    }
}

/// Collects every local bound as a `foreach` KEY anywhere in a loop body.
///
/// The checker's own set is built as each `foreach` is CHECKED, which is after this pass runs for
/// an enclosing loop, so the names have to be read back off the syntax here.
fn collect_foreach_key_names<'a>(statements: &'a [Stmt], out: &mut HashSet<&'a str>) {
    for statement in statements {
        if let StmtKind::Foreach { key_var, body, .. } = &statement.kind {
            out.extend(key_var.as_deref());
            collect_foreach_key_names(body, out);
            continue;
        }
        for nested in nested_statement_bodies(statement) {
            collect_foreach_key_names(nested, out);
        }
    }
}

/// Returns the statement lists nested directly inside one statement.
fn nested_statement_bodies(statement: &Stmt) -> Vec<&[Stmt]> {
    match &statement.kind {
        StmtKind::If {
            then_body,
            elseif_clauses,
            else_body,
            ..
        } => {
            let mut bodies: Vec<&[Stmt]> = vec![then_body.as_slice()];
            bodies.extend(elseif_clauses.iter().map(|(_, clause)| clause.as_slice()));
            bodies.extend(else_body.as_deref().map(|stmts| stmts as &[Stmt]));
            bodies
        }
        StmtKind::Switch { cases, default, .. } => {
            let mut bodies: Vec<&[Stmt]> =
                cases.iter().map(|(_, case)| case.as_slice()).collect();
            bodies.extend(default.as_deref().map(|stmts| stmts as &[Stmt]));
            bodies
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            let mut bodies: Vec<&[Stmt]> = vec![try_body.as_slice()];
            bodies.extend(catches.iter().map(|catch| catch.body.as_slice()));
            bodies.extend(finally_body.as_deref().map(|stmts| stmts as &[Stmt]));
            bodies
        }
        StmtKind::While { body, .. }
        | StmtKind::DoWhile { body, .. }
        | StmtKind::For { body, .. }
        | StmtKind::IncludeOnceGuard { body, .. }
        | StmtKind::NamespaceBlock { body, .. } => vec![body.as_slice()],
        StmtKind::Synthetic(body) => vec![body.as_slice()],
        _ => Vec::new(),
    }
}

/// Collects array growth/write sites from one statement and its nested bodies.
fn collect_array_write_stmt<'a>(
    statement: &'a Stmt,
    out: &mut Vec<ArrayWrite<'a>>,
    skippable: bool,
) {
    match &statement.kind {
        StmtKind::ArrayPush { array, value } => {
            out.push(ArrayWrite {
                name: array,
                index: None,
                value,
                skippable,
            });
            collect_growth_calls_from_expr(value, out);
        }
        StmtKind::ArrayAssign {
            array,
            index,
            value,
        } => {
            out.push(ArrayWrite {
                name: array,
                index: Some(index),
                value,
                skippable,
            });
            collect_growth_calls_from_expr(index, out);
            collect_growth_calls_from_expr(value, out);
        }
        StmtKind::NestedArrayAssign { target, value } => {
            collect_growth_calls_from_expr(target, out);
            collect_growth_calls_from_expr(value, out);
        }
        StmtKind::PropertyAssign { object, value, .. }
        | StmtKind::PropertyArrayPush { object, value, .. } => {
            collect_growth_calls_from_expr(object, out);
            collect_growth_calls_from_expr(value, out);
        }
        StmtKind::PropertyArrayAssign {
            object,
            index,
            value,
            ..
        } => {
            collect_growth_calls_from_expr(object, out);
            collect_growth_calls_from_expr(index, out);
            collect_growth_calls_from_expr(value, out);
        }
        StmtKind::StaticPropertyAssign { value, .. }
        | StmtKind::StaticPropertyArrayPush { value, .. } => {
            collect_growth_calls_from_expr(value, out);
        }
        StmtKind::StaticPropertyArrayAssign { index, value, .. } => {
            collect_growth_calls_from_expr(index, out);
            collect_growth_calls_from_expr(value, out);
        }
        StmtKind::If {
            condition,
            then_body,
            elseif_clauses,
            else_body,
        } => {
            collect_growth_calls_from_expr(condition, out);
            collect_array_writes(then_body, out, true);
            for (condition, body) in elseif_clauses {
                collect_growth_calls_from_expr(condition, out);
                collect_array_writes(body, out, true);
            }
            if let Some(else_body) = else_body {
                collect_array_writes(else_body, out, true);
            }
        }
        StmtKind::IfDef {
            then_body,
            else_body,
            ..
        } => {
            collect_array_writes(then_body, out, true);
            if let Some(else_body) = else_body {
                collect_array_writes(else_body, out, true);
            }
        }
        StmtKind::While { condition, body } | StmtKind::DoWhile { condition, body } => {
            collect_growth_calls_from_expr(condition, out);
            collect_array_writes(body, out, true);
        }
        StmtKind::Foreach { array, body, .. } => {
            collect_growth_calls_from_expr(array, out);
            collect_array_writes(body, out, true);
        }
        StmtKind::For {
            init,
            condition,
            update,
            body,
        } => {
            if let Some(init) = init {
                collect_array_write_stmt(init, out, skippable);
            }
            if let Some(condition) = condition {
                collect_growth_calls_from_expr(condition, out);
            }
            collect_array_writes(body, out, true);
            if let Some(update) = update {
                collect_array_write_stmt(update, out, true);
            }
        }
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => {
            collect_growth_calls_from_expr(subject, out);
            for (values, body) in cases {
                for value in values {
                    collect_growth_calls_from_expr(value, out);
                }
                collect_array_writes(body, out, true);
            }
            if let Some(default) = default {
                collect_array_writes(default, out, true);
            }
        }
        StmtKind::Try {
            try_body,
            catches,
            finally_body,
        } => {
            collect_array_writes(try_body, out, true);
            for catch in catches {
                collect_array_writes(&catch.body, out, true);
            }
            if let Some(finally_body) = finally_body {
                collect_array_writes(finally_body, out, true);
            }
        }
        StmtKind::IncludeOnceGuard { body, .. }
        | StmtKind::NamespaceBlock { body, .. }
        | StmtKind::Synthetic(body) => collect_array_writes(body, out, skippable),
        StmtKind::Assign { value, .. }
        | StmtKind::TypedAssign { value, .. }
        | StmtKind::ConstDecl { value, .. }
        | StmtKind::ListUnpack { value, .. }
        | StmtKind::StaticVar { init: value, .. }
        | StmtKind::Echo(value)
        | StmtKind::ExprStmt(value)
        | StmtKind::Throw(value)
        | StmtKind::Include { path: value, .. } => collect_growth_calls_from_expr(value, out),
        StmtKind::Return(Some(value)) => collect_growth_calls_from_expr(value, out),
        _ => {}
    }
}

/// Collects `array_push($local, ...)` sites from an expression tree.
fn collect_growth_calls_from_expr<'a>(expr: &'a Expr, out: &mut Vec<ArrayWrite<'a>>) {
    if let ExprKind::FunctionCall { name, args } = &expr.kind {
        if name.as_str().eq_ignore_ascii_case("array_push") {
            if let Some(array_name) = array_push_target_name(args) {
                out.extend(args.iter().skip(1).map(|argument| ArrayWrite {
                    name: array_name,
                    index: None,
                    value: call_arg_value(argument),
                    // An append has no key, so `skippable` is never consulted for it.
                    skippable: false,
                }));
            }
        }
    }
    visit_child_expressions(expr, &mut |child| {
        collect_growth_calls_from_expr(child, out)
    });
}

/// Visits direct executable child expressions without descending into closure bodies.
pub(super) fn visit_child_expressions<'a>(expr: &'a Expr, visitor: &mut dyn FnMut(&'a Expr)) {
    match &expr.kind {
        ExprKind::BinaryOp { left, right, .. }
        | ExprKind::NullCoalesce {
            value: left,
            default: right,
        }
        | ExprKind::ShortTernary {
            value: left,
            default: right,
        }
        | ExprKind::Pipe {
            value: left,
            callable: right,
        } => {
            visitor(left);
            visitor(right);
        }
        ExprKind::Ternary {
            condition,
            then_expr,
            else_expr,
        } => {
            visitor(condition);
            visitor(then_expr);
            visitor(else_expr);
        }
        ExprKind::FunctionCall { args, .. }
        | ExprKind::StaticMethodCall { args, .. }
        | ExprKind::ClosureCall { args, .. }
        | ExprKind::NewObject { args, .. }
        | ExprKind::NewScopedObject { args, .. } => {
            for argument in args {
                visitor(call_arg_value(argument));
            }
        }
        ExprKind::MethodCall { object, args, .. }
        | ExprKind::NullsafeMethodCall { object, args, .. } => {
            visitor(object);
            for argument in args {
                visitor(call_arg_value(argument));
            }
        }
        ExprKind::NullsafeDynamicMethodCall {
            object,
            method,
            args,
        } => {
            visitor(object);
            visitor(method);
            for argument in args {
                visitor(call_arg_value(argument));
            }
        }
        ExprKind::NewDynamic { name_expr, args } => {
            visitor(name_expr);
            for argument in args {
                visitor(call_arg_value(argument));
            }
        }
        ExprKind::NewDynamicObject {
            class_name, args, ..
        } => {
            visitor(class_name);
            for argument in args {
                visitor(call_arg_value(argument));
            }
        }
        ExprKind::ExprCall { callee, args } => {
            visitor(callee);
            for argument in args {
                visitor(call_arg_value(argument));
            }
        }
        ExprKind::ArrayLiteral(items) => {
            for item in items {
                visitor(item);
            }
        }
        ExprKind::ArrayLiteralAssoc(entries) => {
            for (key, value) in entries {
                visitor(key);
                visitor(value);
            }
        }
        ExprKind::ArrayLiteralMixed(entries) => {
            for entry in entries {
                for expr in entry.exprs() {
                    visitor(expr);
                }
            }
        }
        ExprKind::NamedArg { value, .. }
        | ExprKind::Spread(value)
        | ExprKind::ErrorSuppress(value)
        | ExprKind::Print(value)
        | ExprKind::Negate(value)
        | ExprKind::BitNot(value)
        | ExprKind::Not(value)
        | ExprKind::Clone(value)
        | ExprKind::Throw(value)
        | ExprKind::YieldFrom(value)
        | ExprKind::Cast { expr: value, .. }
        | ExprKind::IncludeValue { path: value, .. }
        | ExprKind::PtrCast { expr: value, .. }
        | ExprKind::BufferNew { len: value, .. } => visitor(value),
        ExprKind::InstanceOf { value, target } => {
            visitor(value);
            if let crate::parser::ast::InstanceOfTarget::Expr(target) = target {
                visitor(target);
            }
        }
        ExprKind::ArrayAccess { array, index } => {
            visitor(array);
            visitor(index);
        }
        ExprKind::PropertyAccess { object, .. }
        | ExprKind::NullsafePropertyAccess { object, .. }
        | ExprKind::ObjectClassName { object } => visitor(object),
        ExprKind::DynamicPropertyAccess { object, property }
        | ExprKind::NullsafeDynamicPropertyAccess { object, property } => {
            visitor(object);
            visitor(property);
        }
        ExprKind::FirstClassCallable(crate::parser::ast::CallableTarget::Method {
            object,
            ..
        }) => visitor(object),
        ExprKind::Match {
            subject,
            arms,
            default,
        } => {
            visitor(subject);
            for (conditions, value) in arms {
                for condition in conditions {
                    visitor(condition);
                }
                visitor(value);
            }
            if let Some(default) = default {
                visitor(default);
            }
        }
        ExprKind::Assignment {
            target,
            value,
            result_target,
            ..
        } => {
            visitor(target);
            visitor(value);
            if let Some(result_target) = result_target {
                visitor(result_target);
            }
        }
        ExprKind::Yield { key, value } => {
            if let Some(key) = key {
                visitor(key);
            }
            if let Some(value) = value {
                visitor(value);
            }
        }
        _ => {}
    }
}

/// Returns the local array name targeted by `array_push`'s first argument.
fn array_push_target_name(args: &[Expr]) -> Option<&str> {
    let first = args.first()?;
    match &call_arg_value(first).kind {
        ExprKind::Variable(name) => Some(name),
        _ => None,
    }
}

/// Unwraps a named call argument to its value expression.
fn call_arg_value(argument: &Expr) -> &Expr {
    match &argument.kind {
        ExprKind::NamedArg { value, .. } => value,
        _ => argument,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        infer_storage_value_type, join_loop_flow_type, loop_carried_storage_types,
        representation_contract, ObjectRelations,
    };
    use crate::parser::ast::{CastType, Expr, ExprKind, Stmt, StmtKind};
    use crate::span::Span;
    use crate::types::{PhpType, TypeEnv};

    /// Builds an `(array)` cast expression for storage-inference fixtures.
    fn array_cast(inner: Expr) -> Expr {
        Expr::new(
            ExprKind::Cast {
                target: CastType::Array,
                expr: Box::new(inner),
            },
            Span::dummy(),
        )
    }

    /// Class relations of a program without related classes.
    const NO_OBJECTS: ObjectRelations<'static> =
        ObjectRelations { is_a: &|_, _| false, common: &|_, _| None };

    /// Infers storage with the syntactic type standing in for the checker on literal sources.
    fn storage_type(expr: &Expr, env: &TypeEnv) -> PhpType {
        let mut infer = |expr: &Expr, _env: &TypeEnv| {
            Some(crate::types::checker::infer_expr_type_syntactic(expr))
        };
        infer_storage_value_type(expr, env, &mut infer, NO_OBJECTS).expect("literal storage")
    }

    /// An `(array)` cast used as a literal element keeps the cast's array, for both indexed
    /// and associative literals. The syntactic fallback used to answer `int` here.
    #[test]
    fn array_cast_literal_elements_keep_the_cast_result() {
        let string_cast = array_cast(Expr::string_lit("x"));
        let null_cast = array_cast(Expr::new(ExprKind::Null, Span::dummy()));
        let int_cast = array_cast(Expr::int_lit(1));
        assert_eq!(
            storage_type(
                &Expr::new(ExprKind::ArrayLiteral(vec![string_cast]), Span::dummy()),
                &TypeEnv::new(),
            ),
            PhpType::Array(Box::new(PhpType::Array(Box::new(PhpType::Str))))
        );
        assert_eq!(
            storage_type(
                &Expr::new(ExprKind::ArrayLiteral(vec![null_cast]), Span::dummy()),
                &TypeEnv::new(),
            ),
            PhpType::Array(Box::new(PhpType::Array(Box::new(PhpType::Never))))
        );
        let nested = Expr::new(
            ExprKind::ArrayLiteral(vec![
                array_cast(Expr::string_lit("x")),
                array_cast(Expr::new(ExprKind::Null, Span::dummy())),
            ]),
            Span::dummy(),
        );
        assert_eq!(
            storage_type(&nested, &TypeEnv::new()),
            PhpType::Array(Box::new(PhpType::Mixed))
        );
        assert_eq!(
            storage_type(
                &Expr::new(
                    ExprKind::ArrayLiteralAssoc(vec![(Expr::string_lit("k"), int_cast)]),
                    Span::dummy(),
                ),
                &TypeEnv::new(),
            ),
            PhpType::AssocArray {
                key: Box::new(PhpType::Str),
                value: Box::new(PhpType::Array(Box::new(PhpType::Int))),
            }
        );

        let mut env = TypeEnv::new();
        env.insert("arr".to_string(), PhpType::Array(Box::new(PhpType::Int)));
        env.insert("obj".to_string(), PhpType::Object("Box".to_string()));
        env.insert("mix".to_string(), PhpType::Mixed);
        assert_eq!(
            storage_type(
                &Expr::new(
                    ExprKind::ArrayLiteral(vec![array_cast(Expr::var("arr"))]),
                    Span::dummy(),
                ),
                &env,
            ),
            PhpType::Array(Box::new(PhpType::Array(Box::new(PhpType::Int))))
        );
        assert_eq!(
            storage_type(
                &Expr::new(
                    ExprKind::ArrayLiteralAssoc(vec![(
                        Expr::string_lit("k"),
                        array_cast(Expr::var("obj")),
                    )]),
                    Span::dummy(),
                ),
                &env,
            ),
            PhpType::AssocArray {
                key: Box::new(PhpType::Str),
                value: Box::new(PhpType::AssocArray {
                    key: Box::new(PhpType::Str),
                    value: Box::new(PhpType::Mixed),
                }),
            }
        );
        assert_eq!(
            storage_type(
                &Expr::new(
                    ExprKind::ArrayLiteral(vec![array_cast(Expr::var("mix"))]),
                    Span::dummy(),
                ),
                &env,
            ),
            PhpType::Array(Box::new(PhpType::Mixed))
        );
        let object_cast = array_cast(Expr::new(
            ExprKind::Cast {
                target: CastType::Object,
                expr: Box::new(Expr::var("obj")),
            },
            Span::dummy(),
        ));
        assert_eq!(
            storage_type(
                &Expr::new(ExprKind::ArrayLiteral(vec![object_cast]), Span::dummy()),
                &env,
            ),
            PhpType::Array(Box::new(PhpType::AssocArray {
                key: Box::new(PhpType::Str),
                value: Box::new(PhpType::Mixed),
            }))
        );
    }

    /// Joining concrete storage with a declared array preserves the logical array proof.
    #[test]
    fn declared_array_loop_joins_preserve_the_contract_in_both_orders() {
        for concrete in [
            PhpType::Array(Box::new(PhpType::Never)),
            PhpType::Array(Box::new(PhpType::Int)),
            PhpType::AssocArray {
                key: Box::new(PhpType::Str),
                value: Box::new(PhpType::Int),
            },
        ] {
            assert_eq!(
                join_loop_flow_type(concrete.clone(), PhpType::php_array()),
                PhpType::php_array(),
            );
            assert_eq!(
                join_loop_flow_type(PhpType::php_array(), concrete.clone()),
                PhpType::php_array(),
            );
            let contract = representation_contract(&concrete, &PhpType::php_array(), true)
                .expect("concrete entry storage must widen before the loop");
            assert!(contract.is_php_array());
            assert_eq!(contract.codegen_repr(), PhpType::Mixed);
        }
        assert_eq!(
            representation_contract(&PhpType::php_array(), &PhpType::php_array(), true),
            None,
        );
    }

    /// Boxed storage alone never proves that nullable, scalar or unknown values are arrays.
    #[test]
    fn declared_array_loop_joins_reject_non_array_evidence() {
        for non_array in [
            PhpType::Mixed,
            PhpType::Int,
            PhpType::Void,
            PhpType::Union(vec![PhpType::php_array(), PhpType::Void]),
        ] {
            assert_eq!(
                join_loop_flow_type(PhpType::php_array(), non_array.clone()),
                PhpType::Mixed,
            );
            assert_eq!(
                join_loop_flow_type(non_array, PhpType::php_array()),
                PhpType::Mixed,
            );
        }
    }

    /// `null` and pointers join to one pointer word on the loop lattice, and the join only moves
    /// up: different targets, or a target and an untyped `ptr`, stay the untyped `ptr`.
    #[test]
    fn null_and_pointer_loop_joins_keep_one_monotone_pointer_word() {
        let typed = |name: &str| PhpType::Pointer(Some(name.to_string()));
        let nullable = |pointer: PhpType| PhpType::Union(vec![pointer, PhpType::Void]);
        assert_eq!(join_loop_flow_type(PhpType::Void, typed("A")), nullable(typed("A")));
        assert_eq!(join_loop_flow_type(typed("A"), PhpType::Void), nullable(typed("A")));
        assert_eq!(join_loop_flow_type(nullable(typed("A")), typed("A")), nullable(typed("A")));
        assert_eq!(
            join_loop_flow_type(nullable(typed("A")), typed("B")),
            nullable(PhpType::Pointer(None)),
        );
        assert_eq!(
            join_loop_flow_type(nullable(PhpType::Pointer(None)), typed("A")),
            nullable(PhpType::Pointer(None)),
        );
        assert_eq!(join_loop_flow_type(typed("A"), PhpType::Int), PhpType::Mixed);
    }

    /// A local that enters a loop holding `null` and is assigned pointers to three different
    /// targets reaches a fixed point (a join that narrowed `ptr` back to a typed target made the
    /// analysis flip forever) and gets one untyped `?ptr` contract.
    #[test]
    fn null_entry_loop_over_three_pointer_targets_reaches_a_fixed_point() {
        let assign = |source: &str| {
            Stmt::new(
                StmtKind::Assign {
                    name: "p".to_string(),
                    value: Expr::var(source),
                },
                Span::dummy(),
            )
        };
        let body = vec![assign("a"), assign("b"), assign("c")];
        let mut entry = TypeEnv::new();
        entry.insert("p".to_string(), PhpType::Void);
        entry.insert("a".to_string(), PhpType::Pointer(Some("A".to_string())));
        entry.insert("b".to_string(), PhpType::Pointer(Some("B".to_string())));
        entry.insert("c".to_string(), PhpType::Pointer(Some("C".to_string())));
        let mut infer = |_expr: &Expr, _env: &TypeEnv| -> Option<PhpType> { None };
        let contracts = loop_carried_storage_types(&body, None, &entry, None,
            &std::collections::HashSet::new(), &mut infer);
        assert_eq!(
            contracts,
            vec![(
                "p".to_string(),
                PhpType::Union(vec![PhpType::Pointer(None), PhpType::Void]),
            )],
        );
    }

    /// Returns the loop contracts of `$items[] = $value;` for one element and value class.
    ///
    /// `Player` is the only subclass the fixture oracle knows: it is-a `Actor`.
    fn object_append_contracts(element: &str, value: &str) -> Vec<(String, PhpType)> {
        let body = vec![Stmt::new(
            StmtKind::ArrayPush { array: "items".to_string(), value: Expr::var("value") },
            Span::dummy(),
        )];
        let mut entry = TypeEnv::new();
        entry.insert("items".to_string(), PhpType::Array(Box::new(PhpType::Object(element.into()))));
        entry.insert("value".to_string(), PhpType::Object(value.into()));
        let mut infer = |_expr: &Expr, _env: &TypeEnv| -> Option<PhpType> { None };
        let object_is_a = |class: &str, ancestor: &str| {
            class == ancestor || (class == "Player" && ancestor == "Actor")
        };
        let objects = ObjectRelations { is_a: &object_is_a, common: &|_, _| None };
        super::analyze_loop_storage(&body, None, None, &entry, None,
            &std::collections::HashSet::new(), &std::collections::HashSet::new(), &Default::default(), &Default::default(),
            &mut infer, objects)
            .contracts
    }

    /// A loop append of a subclass instance keeps an `array<Actor>` builder's object storage,
    /// while the wider and unrelated directions still box the builder before the loop, exactly
    /// as EIR's indexed write keeps or widens the same element.
    #[test]
    fn indexed_object_append_keeps_the_element_only_for_a_nominal_upcast() {
        assert_eq!(object_append_contracts("Actor", "Player"), Vec::new());
        assert_eq!(object_append_contracts("Actor", "Actor"), Vec::new());
        let boxed = vec![("items".to_string(), PhpType::Array(Box::new(PhpType::Mixed)))];
        assert_eq!(object_append_contracts("Player", "Actor"), boxed);
        assert_eq!(object_append_contracts("Actor", "Stranger"), boxed);
        assert_eq!(object_append_contracts("", "Player"), boxed);
    }

    /// An indexed literal of related classes keeps object slots typed as their common class,
    /// while unrelated classes still box the literal, exactly as EIR types the same literal.
    #[test]
    fn indexed_literal_of_related_classes_keeps_object_storage() {
        let mut env = TypeEnv::new();
        env.insert("player".to_string(), PhpType::Object("Player".into()));
        env.insert("enemy".to_string(), PhpType::Object("Enemy".into()));
        env.insert("stranger".to_string(), PhpType::Object("Stranger".into()));
        let common = |left: &str, right: &str| {
            let actor = |class: &str| matches!(class, "Player" | "Enemy" | "Actor");
            (actor(left) && actor(right)).then(|| "Actor".to_string())
        };
        let objects = ObjectRelations { is_a: &|_, _| false, common: &common };
        let mut infer = |_expr: &Expr, _env: &TypeEnv| -> Option<PhpType> { None };
        let mut storage = |names: &[&str]| {
            let items = names.iter().map(|name| Expr::var(*name)).collect();
            let literal = Expr::new(ExprKind::ArrayLiteral(items), Span::dummy());
            infer_storage_value_type(&literal, &env, &mut infer, objects)
        };
        assert_eq!(
            storage(&["player", "player", "enemy"]),
            Some(PhpType::Array(Box::new(PhpType::Object("Actor".into()))))
        );
        assert_eq!(
            storage(&["player"]),
            Some(PhpType::Array(Box::new(PhpType::Object("Player".into()))))
        );
        assert_eq!(
            storage(&["player", "stranger"]),
            Some(PhpType::Array(Box::new(PhpType::Mixed)))
        );
    }
}
