//! Purpose:
//! Composes type-guard facts for short-circuit boolean conditions.
//!
//! Called from:
//! - Statement checking and expression inference through `Checker::guard_narrowings`.
//!
//! Key details:
//! - Ambiguous outcomes join both execution paths; unknown effects invalidate earlier facts.
//! - A later operand that may run user code still keeps the facts about locals it cannot reach:
//!   an unaliased local it neither assigns nor passes by reference (`GuardSurvival`).

use super::{guard_receiver_and_target, Checker, CompileError, Expr, ExprKind, GuardNarrowing, GuardTarget};
use crate::parser::ast::BinOp;
use crate::span::Span;
use crate::types::checker::OperandBinding;
use crate::types::{PhpType, TypeEnv};
use std::collections::{HashMap, HashSet};

/// Which earlier guard facts still hold after a later boolean operand has been evaluated.
enum GuardSurvival {
    /// The operand cannot write a guarded place or run user code.
    All,
    /// The operand may run user code but rebinds only these locals directly. User code reaches
    /// a local solely through an alias, so facts about the other unaliased locals hold, while
    /// facts about property places do not.
    UnwrittenLocals(HashSet<String>),
    /// The operand's effects are unknown.
    Nothing,
}

impl GuardSurvival {
    /// Returns whether the fact recorded under narrowing key `key` holds after the operand.
    fn keeps(&self, checker: &Checker, key: &str) -> bool {
        match self {
            Self::All => true,
            Self::UnwrittenLocals(written) => {
                !Checker::narrowed_place_key_is_property(key)
                    && !written.contains(key)
                    && checker.local_binding_is_unaliased(key)
            }
            Self::Nothing => false,
        }
    }
}

/// Flattens one associative boolean chain without recursing through its left prefix.
fn chain_operands<'a>(condition: &'a Expr, op: &BinOp) -> Vec<&'a Expr> {
    let mut pending = vec![condition];
    let mut operands = Vec::new();
    while let Some(expr) = pending.pop() {
        if let ExprKind::BinaryOp { left, op: nested, right } = &expr.kind {
            if nested == op {
                pending.push(right);
                pending.push(left);
                continue;
            }
        }
        operands.push(expr);
    }
    operands
}

impl Checker {
    /// Proves a strict null comparison from null or a retained local refinement.
    pub(in crate::types::checker) fn known_null_guard_truth(&self, condition: &Expr, env: &TypeEnv) -> Option<bool> {
        if let ExprKind::Not(inner) = &condition.kind {
            return self.known_null_guard_truth(inner, env).map(|truth| !truth);
        }
        let ExprKind::BinaryOp { left, op, right } = &condition.kind else { return None; };
        if !matches!(op, BinOp::StrictEq | BinOp::StrictNotEq) { return None; }
        // This query precedes operand effects, so an assignment cannot use its target's old value.
        if !matches!((&left.kind, &right.kind),
            (ExprKind::Variable(_), ExprKind::Null) | (ExprKind::Null, ExprKind::Variable(_)))
        { return None; }
        let (receiver, GuardTarget::Exact(PhpType::Void), negated) = guard_receiver_and_target(condition)? else { return None; };
        // Only local reads are stable and free of user-code effects at this point.
        let ExprKind::Variable(name) = &receiver.kind else { return None; };
        if !self.local_flow_read_is_stable(name) || !self.definitely_bound_locals.contains(name) { return None; }
        let current = env.get(name)?;
        let is_null = if *current == PhpType::Void { true }
            else if super::type_is_definitely_non_null(current)
                && self.guarded_local_storage_type(receiver, env).is_some() { false }
            else { return None; };
        Some(is_null ^ negated)
    }

    /// Requires both stable storage shape and absence of hidden reference writes.
    pub(in crate::types::checker) fn local_flow_read_is_stable(&self, name: &str) -> bool {
        !self.mixed_storage_locals.contains(name) && self.local_binding_is_unaliased(name)
    }

    /// Separates reference volatility from a local's boxed physical representation.
    pub(in crate::types::checker) fn local_binding_is_unaliased(&self, name: &str) -> bool {
        !(self.eval_barrier_active || self.ref_aliased_locals.contains(name)
            || self.by_ref_captured_locals.contains(name)
            || self.reference_element_locals.contains(name)
            || self.boxed_ref_aliased_locals.contains(name)
            || self.active_ref_params.contains(name)
            || self.active_external_ref_bindings.contains(name)
            || self.active_globals.contains(name) || self.static_local_names.contains(name)
            || self.top_level_binding_is_program_global(name))
    }

    /// Computes every binding's true and false views once per boolean-chain operand.
    pub(crate) fn guard_narrowings(
        &mut self,
        condition: &Expr,
        env: &TypeEnv,
    ) -> Result<Vec<GuardNarrowing>, CompileError> {
        if let ExprKind::Not(inner) = &condition.kind {
            let mut guards = self.guard_narrowings(inner, env)?;
            for guard in &mut guards {
                std::mem::swap(&mut guard.then_ty, &mut guard.else_ty);
            }
            return Ok(guards);
        }
        let ExprKind::BinaryOp { op, .. } = &condition.kind else {
            return Ok(self.guard_narrowing(condition, env)?.into_iter().collect());
        };
        if !matches!(op, BinOp::And | BinOp::Or) {
            return Ok(self.guard_narrowing(condition, env)?.into_iter().collect());
        }
        let operands = chain_operands(condition, op);
        let mut guards = self.guard_narrowings(operands[0], env)?;
        for right in &operands[1..] {
            let survival = self.operand_guard_survival(right, env);
            guards = self.compose_boolean_guards(guards, right, op, env, None, &survival)?;
        }
        Ok(guards)
    }

    /// Infers boolean operands while carrying their accumulated guard summary forward.
    ///
    /// Returning summaries from nested chains avoids recomputing every left prefix during
    /// inference. The separate statement/ternary guard query then traverses the chain once.
    pub(crate) fn infer_short_circuit_type(
        &mut self, condition: &Expr, env: &mut TypeEnv, with_effects: bool,
    ) -> Result<PhpType, CompileError> {
        self.infer_boolean_guard_summary(condition, env, with_effects)?;
        Ok(PhpType::Bool)
    }

    /// Infers a condition and returns the guard facts established by its final value.
    fn infer_boolean_guard_summary(
        &mut self, condition: &Expr, env: &mut TypeEnv, with_effects: bool,
    ) -> Result<Vec<GuardNarrowing>, CompileError> {
        if let ExprKind::Not(inner) = &condition.kind {
            let mut guards = self.infer_boolean_guard_summary(inner, env, with_effects)?;
            for guard in &mut guards {
                std::mem::swap(&mut guard.then_ty, &mut guard.else_ty);
            }
            return Ok(guards);
        }
        if let ExprKind::BinaryOp { op, .. } = &condition.kind {
            if matches!(op, BinOp::And | BinOp::Or) {
                let operands = chain_operands(condition, op);
                let mut guards = self.infer_boolean_guard_summary(operands[0], env, with_effects)?;
                for right in &operands[1..] {
                    let survival = self.operand_guard_survival(right, env);
                    let mut flow = self.snapshot_conditional_flow(env);
                    let rebindable: HashSet<String> = self.operand_bound_locals.keys()
                        .filter(|name| self.operand_binding_is_current(name, env)).cloned().collect();
                    let mut right_env = env.clone();
                    let right_guards = self.with_conditional_flow_arm(&mut flow,
                        &mut right_env, |checker, env| {
                            checker.with_flow_narrowings(&guards, *op == BinOp::And, env,
                                |checker, env| checker.infer_boolean_guard_summary(right, env, with_effects))
                        })?;
                    if with_effects {
                        Self::merge_short_circuit_storage_effects(env, &right_env);
                        self.finish_conditional_flow(flow, env);
                        self.publish_operand_bindings(env, &right_env, &rebindable, right.span);
                    } else {
                        self.restore_conditional_bindings(&flow);
                    }
                    // Effects may invalidate the views used to check the operand's inputs.
                    // Such operands need a fresh summary from an environment that keeps only
                    // the views their effects cannot reach.
                    let known_right = guards.iter().all(|guard| survival.keeps(self, &guard.var))
                        .then_some(right_guards);
                    guards = self.compose_boolean_guards(guards, right, op, env, known_right, &survival)?;
                }
                return Ok(guards);
            }
        }
        if with_effects {
            self.infer_type_with_assignment_effects(condition, env)?;
        } else {
            self.infer_type(condition, env)?;
        }
        self.guard_narrowings(condition, env)
    }

    /// Publishes the locals a later operand binds for the first time.
    ///
    /// The operand ran wherever the chain's value proves it did, so `if ($a && $t = f())` reads
    /// the assigned `$t` in its body, as a store under `if ($a)` is read after it. Without the
    /// entry the local would be an undefined variable there, typed `null`. The published type
    /// includes `null` for the paths that skipped the operand: an inferred return or property
    /// type taken from the bare binding would convert that `null` away. A body starts with the
    /// binding as `mixed`, and takes its type only when refused without it (`guard_facts`): a
    /// callee parameter inferred from that type could refuse what it stores. A second chain that
    /// binds the same local to another type joins both, since either operand may have run:
    /// `rebindable` names the locals that still held only such a binding before this operand.
    fn publish_operand_bindings(
        &mut self, env: &mut TypeEnv, operand: &TypeEnv, rebindable: &HashSet<String>, span: Span,
    ) {
        let mut published = Vec::new();
        let mut typed = None;
        for (name, bound) in operand {
            if Self::narrowed_place_key_is_property(name) { continue; }
            let ty = match env.get(name) {
                None if !*typed.get_or_insert_with(|| self.uses_optional_guard_facts()) => PhpType::Mixed,
                None => self.normalize_union_type(vec![bound.clone(), PhpType::Void]),
                Some(current) if current != bound && rebindable.contains(name) =>
                    self.join_flow_views(current, bound),
                Some(_) => continue,
            };
            published.push((name.clone(), ty));
        }
        if published.is_empty() { return; }
        env.extend(published.iter().cloned());
        self.publish_binding_read_views(env);
        for (name, _) in published {
            let (published, bound) = (env[&name].clone(), operand[&name].clone());
            self.operand_bound_locals.insert(name, OperandBinding { published, bound, operand: span });
        }
    }

    /// Whether `name` still holds only what a boolean operand bound it to, seen directly or
    /// through a guard's narrower view of that binding.
    pub(in crate::types::checker) fn operand_binding_is_current(&self, name: &str, env: &TypeEnv) -> bool {
        self.operand_bound_locals.get(name).is_some_and(|binding| {
            let same = |ty: &PhpType| self.type_contains_values(ty, &binding.published)
                && self.type_contains_values(&binding.published, ty);
            env.get(name).is_some_and(same)
                || self.guarded_local_storage_type(&Expr::var(name), env).is_some_and(same)
        })
    }

    /// Returns the locals `operand` itself bound at the type it left them, which excludes the
    /// `null` of the paths that skipped it. A binding published as `mixed` stays `mixed` here too.
    fn operand_bindings(&self, operand: &Expr, env: &TypeEnv) -> HashMap<String, PhpType> {
        if !operand.span.identifies_a_node() { return HashMap::new(); }
        self.operand_bound_locals.iter()
            .filter(|(name, binding)| binding.operand == operand.span
                && self.operand_binding_is_current(name, env))
            .map(|(name, binding)| {
                let ty = if binding.published == PhpType::Mixed { &binding.published } else { &binding.bound };
                (name.clone(), ty.clone())
            }).collect()
    }

    /// Returns the storage type of a shared operand binding published as `mixed` when `stored`
    /// does not fit it: a reference still reads the storage at the type the operand bound.
    pub(in crate::types::checker) fn operand_storage_refusing(
        &self, name: &str, stored: &PhpType, env: &TypeEnv,
    ) -> Option<PhpType> {
        if !self.operand_binding_is_current(name, env) { return None; }
        let binding = self.operand_bound_locals.get(name)?;
        let storage = self.normalize_union_type(vec![binding.bound.clone(), PhpType::Void]);
        (binding.published == PhpType::Mixed && self.merged_assignment_type(&storage, stored).is_none())
            .then_some(storage)
    }

    /// Returns the type a condition operand stored in the local `arg` names, while that local
    /// still reads as the `mixed` it was published as. `None` for any other argument.
    pub(in crate::types::checker) fn operand_storage_behind_mixed(
        &self, arg: &Expr, env: &TypeEnv,
    ) -> Option<PhpType> {
        let mut arg = arg;
        while let ExprKind::NamedArg { value, .. } | ExprKind::ErrorSuppress(value) = &arg.kind {
            arg = value;
        }
        let ExprKind::Variable(name) = &arg.kind else { return None };
        if !self.operand_binding_is_current(name, env) { return None; }
        self.operand_bound_locals.get(name)
            .filter(|binding| binding.published == PhpType::Mixed)
            .map(|binding| binding.bound.clone())
    }

    /// Joins one new operand with an already-composed boolean prefix using indexed key lookups.
    fn compose_boolean_guards(
        &mut self, left_guards: Vec<GuardNarrowing>, right: &Expr, op: &BinOp,
        env: &TypeEnv, known_right: Option<Vec<GuardNarrowing>>, survival: &GuardSurvival,
    ) -> Result<Vec<GuardNarrowing>, CompileError> {
        let bound = self.operand_bindings(right, env);
        let right_guards = if let Some(guards) = known_right {
            guards
        } else {
            let mut right_env = env.clone();
            right_env.extend(bound.clone());
            for guard in &left_guards {
                if survival.keeps(self, &guard.var) {
                    right_env.insert(guard.var.clone(), if *op == BinOp::And {
                        guard.then_ty.clone()
                    } else {
                        guard.else_ty.clone()
                    });
                }
            }
            self.guard_narrowings(right, &right_env)?
        };
        let left: HashMap<_, _> = left_guards.into_iter().map(|guard| (guard.var.clone(), guard)).collect();
        let right: HashMap<_, _> = right_guards.into_iter().map(|guard| (guard.var.clone(), guard)).collect();
        let mut keys: Vec<_> = left.keys().chain(right.keys()).chain(bound.keys()).cloned().collect();
        keys.sort();
        keys.dedup();
        let mut guards = Vec::with_capacity(keys.len());
        for var in keys {
            let left = left.get(&var);
            let right = right.get(&var);
            // A key without a guard was bound by the operand, so the environment holds it.
            let original = env.get(&var).cloned().unwrap_or_else(|| {
                let guard = left.or(right).expect("key collected from a guard");
                self.normalize_union_type(vec![guard.then_ty.clone(), guard.else_ty.clone()])
            });
            let left_true = left.map_or(&original, |guard| &guard.then_ty);
            let left_false = left.map_or(&original, |guard| &guard.else_ty);
            let evaluated_left = if let Some(bound) = bound.get(&var) { bound }
                else if !survival.keeps(self, &var) { &original }
                else if *op == BinOp::And { left_true } else { left_false };
            let right_true = right.map_or(evaluated_left, |guard| &guard.then_ty);
            let right_false = right.map_or(evaluated_left, |guard| &guard.else_ty);
            let (then_ty, else_ty) = if *op == BinOp::And {
                (right_true.clone(), self.join_guard_alternatives(&var, &original, left_false, right_false))
            } else {
                (self.join_guard_alternatives(&var, &original, left_true, right_true), right_false.clone())
            };
            if then_ty != else_ty {
                guards.push(GuardNarrowing { var, then_ty, else_ty });
            }
        }
        Ok(guards)
    }

    /// Preserves opaque value bindings and original object supertypes across alternatives.
    fn join_guard_alternatives(&mut self, key: &str, original: &PhpType, left: &PhpType, right: &PhpType) -> PhpType {
        if left == original || right == original {
            return original.clone();
        }
        let joined = self.normalize_union_type(vec![left.clone(), right.clone()]);
        // A new union would lose Mixed's existing weak bindings, including nullable and
        // Stringable conversions. Keep that contract until one alternative is known, unless no
        // alternative has such a conversion: arrays and objects bind by their type alone.
        // Even then only a return reads the union: see `guard_alternative_views`.
        if *original == PhpType::Mixed
            && matches!(&joined, PhpType::Union(members) if members.len() > 1)
            && !joined.is_php_array()
        {
            let PhpType::Union(members) = &joined else { unreachable!("matched above") };
            if Self::narrowed_place_key_is_property(key)
                || !self.local_binding_is_unaliased(key)
                || !members.iter().all(|member| self.binds_without_weak_conversion(member))
                || !self.uses_optional_guard_facts()
            {
                return original.clone();
            }
            self.guard_alternative_views.insert(key.to_string(), joined.clone());
        }
        if matches!(original, PhpType::Object(_))
            && matches!(&joined, PhpType::Union(members) if members.iter().all(|member| matches!(member, PhpType::Object(_))))
            && self.type_accepts(original, &joined)
        {
            original.clone()
        } else {
            joined
        }
    }

    /// Hides the alternatives of a guarded `mixed` local from a read that was not asked for them.
    pub(in crate::types::checker) fn read_guard_alternatives(
        &self, name: &str, span: Span, ty: PhpType,
    ) -> PhpType {
        // A nested guard can leave some of the alternatives: they are still a union.
        if matches!(ty, PhpType::Union(_))
            && self.guard_alternative_views.get(name).is_some_and(|view|
                *view == ty || self.type_contains_values(view, &ty))
            && !self.guard_alternative_reads.contains(&span)
        {
            PhpType::Mixed
        } else {
            ty
        }
    }

    /// Records what a `mixed` return is under the alternatives its guards proved.
    ///
    /// A `mixed` value is refused at a declared `array|Foo` return, so the variables the
    /// expression forwards are read again as the union. Every other operand keeps its `mixed`
    /// read, and the recorded type is consulted only where `mixed` itself is refused.
    pub(in crate::types::checker) fn record_guard_alternative_return(
        &mut self, stmt: &crate::parser::ast::Stmt, value: &Expr, returned: &PhpType, env: &TypeEnv,
    ) {
        let key = stmt as *const crate::parser::ast::Stmt as usize;
        self.guard_alternative_returns.remove(&key);
        if *returned != PhpType::Mixed || self.guard_alternative_views.is_empty() { return; }
        let mut reads = HashSet::new();
        collect_forwarded_reads(value, &mut reads);
        if reads.is_empty() { return; }
        let previous = std::mem::replace(&mut self.guard_alternative_reads, reads);
        let ty = self.infer_type(value, env);
        self.guard_alternative_reads = previous;
        if let Ok(ty) = ty {
            if ty != PhpType::Mixed {
                self.guard_alternative_returns.insert(key, (stmt.span, ty));
            }
        }
    }

    /// Whether no weak scalar conversion applies to a guarded alternative of a `mixed` value.
    ///
    /// Every array qualifies, and every object of a named type that is not known to be
    /// `Stringable`, which a `string` boundary would convert.
    fn binds_without_weak_conversion(&self, member: &PhpType) -> bool {
        match member {
            PhpType::Array(_) | PhpType::AssocArray { .. } => true,
            PhpType::Object(class) => {
                !class.is_empty()
                    && !self.type_accepts(&PhpType::Object("Stringable".to_string()), member)
                    && self.classes.get(class).is_none_or(|info| !info.methods.contains_key("__tostring"))
                    && self.interfaces.get(class).is_none_or(|info| !info.methods.contains_key("__tostring"))
            }
            _ => false,
        }
    }

    /// Classifies what a later operand leaves of the guard facts established before it.
    fn operand_guard_survival(&mut self, right: &Expr, env: &TypeEnv) -> GuardSurvival {
        if self.condition_preserves_guards(right, env) {
            return GuardSurvival::All;
        }
        match self.boolean_operand_local_writes(right) {
            Some(written) => GuardSurvival::UnwrittenLocals(written),
            None => GuardSurvival::Nothing,
        }
    }

    /// Proves a later operand cannot overwrite an earlier guard's binding or run user code.
    ///
    /// Unknown expressions are barriers. In particular, a call may write a reference argument,
    /// and a property getter may mutate another guarded place before the condition finishes.
    fn condition_preserves_guards(&mut self, expr: &Expr, env: &TypeEnv) -> bool {
        match &expr.kind {
            ExprKind::Variable(_) | ExprKind::This | ExprKind::Null
            | ExprKind::BoolLiteral(_) | ExprKind::IntLiteral(_)
            | ExprKind::FloatLiteral(_) | ExprKind::StringLiteral(_) => true,
            ExprKind::Not(inner) | ExprKind::ErrorSuppress(inner) => {
                self.condition_preserves_guards(inner, env)
            }
            ExprKind::BinaryOp { left, op, right }
                if matches!(op, BinOp::And | BinOp::Or | BinOp::StrictEq | BinOp::StrictNotEq) =>
            {
                self.condition_preserves_guards(left, env)
                    && self.condition_preserves_guards(right, env)
            }
            ExprKind::FunctionCall { .. } => {
                guard_receiver_and_target(expr).is_some_and(|(receiver, _, _)| {
                    // Only plain-local predicates are known not to invoke a getter or autoload.
                    matches!(receiver.kind, ExprKind::Variable(_))
                        && !matches!(&expr.kind, ExprKind::FunctionCall { name, .. }
                            if crate::names::php_symbol_key(name.as_str()) == "is_callable")
                })
            }
            ExprKind::PropertyAccess { object, .. } => {
                matches!(object.kind, ExprKind::Variable(_) | ExprKind::This)
                    && matches!(self.infer_type(object, env), Ok(PhpType::Object(_)))
                    && !self.property_guard_receiver_is_unstable(expr, env).unwrap_or(true)
            }
            ExprKind::StaticPropertyAccess { .. } => true,
            ExprKind::InstanceOf { value, target: crate::parser::ast::InstanceOfTarget::Name(_) } => {
                self.condition_preserves_guards(value, env)
            }
            _ => false,
        }
    }
}

/// Collects the variable reads whose value an expression returns unchanged, through its branches.
fn forwarded_reads<'a>(value: &'a Expr, reads: &mut Vec<(&'a str, Span)>) {
    match &value.kind {
        ExprKind::Variable(name) => reads.push((name, value.span)),
        ExprKind::Ternary { then_expr, else_expr, .. } => {
            forwarded_reads(then_expr, reads);
            forwarded_reads(else_expr, reads);
        }
        ExprKind::Match { arms, default, .. } => {
            for (_, arm) in arms { forwarded_reads(arm, reads); }
            if let Some(default) = default { forwarded_reads(default, reads); }
        }
        _ => {}
    }
}

/// Collects the positions of the reads an expression forwards.
fn collect_forwarded_reads(value: &Expr, reads: &mut HashSet<Span>) {
    let mut forwarded = Vec::new();
    forwarded_reads(value, &mut forwarded);
    reads.extend(forwarded.into_iter().map(|(_, span)| span).filter(|span| span.identifies_a_node()));
}

/// Collects the names of the locals whose value an expression forwards.
pub(in crate::types::checker) fn collect_forwarded_locals(value: &Expr, names: &mut HashSet<String>) {
    let mut forwarded = Vec::new();
    forwarded_reads(value, &mut forwarded);
    names.extend(forwarded.into_iter().map(|(name, _)| name.to_string()));
}
