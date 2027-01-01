//! Purpose:
//! Validates statement assignments behavior.
//! Keeps control-flow and assignment effects synchronized with expression inference and return analysis.
//!
//! Called from:
//! - `crate::types::checker::stmt_check`
//!
//! Key details:
//! - Branch and loop handling must preserve PHP execution order and conservative type environments.

mod arrays;
mod locals;
mod properties;
mod properties_null_coalesce;
mod static_properties;
mod store_narrowing;

pub(in crate::types::checker) use arrays::expr_is_string_offset_target;

use crate::errors::CompileError;
use crate::parser::ast::{Expr, ExprKind, Stmt, StmtKind, NESTED_APPEND_TEMP_PREFIX};
use crate::span::Span;
use crate::types::{normalized_array_key_type, PhpType, TypeEnv};

use super::super::Checker;

impl Checker {
    /// Prepares the property or static property array behind a by-reference element: an untyped
    /// one is widened, so the element can live in a reference cell of its own, and a property is
    /// bound by reference so the cell stays in it.
    pub(super) fn promote_referenced_element_root(
        &mut self, element: &Expr, span: Span, env: &TypeEnv,
    ) -> Result<(), CompileError> {
        static_properties::promote_static_nested_write_root(self, element, span)?;
        properties::promote_property_nested_write_root(self, element, span, env)?;
        let mut root = element;
        while let ExprKind::ArrayAccess { array, .. } = &root.kind {
            root = array;
        }
        if let ExprKind::PropertyAccess { object, property } = &root.kind {
            self.promote_referenced_property(object, property, env)?;
        }
        Ok(())
    }

    /// Records that a property is bound by reference program-wide.
    pub(super) fn promote_referenced_property(
        &mut self, object: &Expr, property: &str, env: &TypeEnv,
    ) -> Result<(), CompileError> {
        let object_ty = self.infer_type(object, env)?;
        // A CLOSURE's `$this` is never settled by the scope it was written in: `Closure::bind`
        // can hand it any receiver, and the enclosing class is only the default. Promoting only
        // there would leave a bound receiver of another class with an ordinary (non-cell) slot.
        let rebindable_this = self.closure_depth > 0 && matches!(object.kind, ExprKind::This);
        let declared_class = if rebindable_this {
            None
        } else {
            crate::types::checker::single_object_class_name(&object_ty)
        };
        if let Some(class) = declared_class {
            self.reference_property_promotions.insert((class, property.to_string()));
        } else {
            // The receiver is only known at run time, so promote the property on every class
            // that declares it and let class-id dispatch resolve the reference.
            let owners: Vec<String> = self
                .classes
                .iter()
                .filter(|(_, info)| info.properties.iter().any(|(n, _)| n == property))
                .map(|(name, _)| name.clone())
                .collect();
            for owner in owners {
                self.reference_property_promotions.insert((owner, property.to_string()));
            }
        }
        Ok(())
    }

    /// Type-checks the parser-generated `$array[$index][] = $value` sequence when
    /// an empty indexed base needs its element type auto-vivified to an array.
    ///
    /// Returns `true` only after consuming a recognized synthetic suffix. All
    /// other synthetic groups, associative keys, and already-typed bases remain
    /// on the ordinary statement-by-statement path.
    pub(crate) fn check_empty_indexed_nested_append(
        &mut self,
        body: &[Stmt],
        env: &mut TypeEnv,
    ) -> Result<bool, CompileError> {
        if body.len() < 3 {
            return Ok(false);
        }
        let split = body.len() - 3;
        let (prefix, triple) = body.split_at(split);
        let (temp, base, index) = match &triple[0].kind {
            StmtKind::Assign { name, value }
                if name.starts_with(NESTED_APPEND_TEMP_PREFIX) =>
            {
                match &value.kind {
                    ExprKind::ArrayAccess { array, index } => match &array.kind {
                        ExprKind::Variable(base) => (name.as_str(), base.as_str(), index.as_ref()),
                        _ => return Ok(false),
                    },
                    _ => return Ok(false),
                }
            }
            _ => return Ok(false),
        };
        if !matches!(
            &triple[1].kind,
            StmtKind::ArrayPush { array, .. } if array == temp
        ) || !matches!(
            &triple[2].kind,
            StmtKind::ArrayAssign { array, value, .. }
                if array == base
                    && matches!(&value.kind, ExprKind::Variable(name) if name == temp)
        ) {
            return Ok(false);
        }
        if !matches!(env.get(base), Some(PhpType::Array(element)) if **element == PhpType::Never) {
            return Ok(false);
        }

        for stmt in prefix {
            self.check_stmt(stmt, env)?;
        }
        let index_type = self.infer_type_with_assignment_effects(index, env)?;
        if normalized_array_key_type(index, index_type) != PhpType::Int {
            return Ok(false);
        }

        // PHP auto-vivifies the missing bucket as an empty indexed array. Seeding
        // the parser's hidden read temporary with that shape lets the ordinary
        // push checker infer `Array(T)` and the ordinary write-back checker infer
        // the outer `Array(Array(T))` without weakening user-visible assignments.
        env.insert(
            temp.to_string(),
            PhpType::Array(Box::new(PhpType::Never)),
        );
        self.check_stmt(&triple[1], env)?;
        self.check_stmt(&triple[2], env)?;
        Ok(true)
    }

    /// Returns true when `name` is bound as a `foreach` loop key in the current
    /// scope. A foreach key is a boxed `Mixed` cell at runtime even when the
    /// checker types it as `Int`/`Str` from the source array, so an array write
    /// under such a key must defer the indexed-vs-hash decision to
    /// `Op::ArraySetMixedKey` (destination `Array(Mixed)`) instead of promoting
    /// the destination to `AssocArray` like a statically-known string key.
    pub(crate) fn is_foreach_key(&self, name: &str) -> bool {
        self.foreach_key_locals.contains(name)
    }

    /// Returns true when `index` is the counter of the `for` loop this write runs directly in.
    ///
    /// That is the one index a write into a still-EMPTY array can carry without leaving packed
    /// storage: the counter is `0` at the first write and advances one slot per iteration, so it
    /// never runs ahead of the array's length and no gap is reachable. The depth comparison is
    /// what "directly in" means — a write nested one conditional deeper may be skipped, and a
    /// skipped iteration is exactly how a gap appears.
    pub(crate) fn index_is_packed_loop_counter(&self, array: &str, index: &Expr) -> bool {
        let ExprKind::Variable(name) = &index.kind else {
            return false;
        };
        self.packed_loop_counter.as_ref().is_some_and(|counter| {
            counter.name == *name
                && counter.depth == self.local_conditional_depth
                && !counter.rebound_locals.contains(array)
        })
    }

    /// Validates assignment-like statements, dispatching to specialized checkers per variant.
    ///
    /// # Parameters
    /// - `stmt`: The assignment statement to check
    /// - `env`: The current type environment (mutated in place)
    ///
    /// # Behavior
    /// Each `StmtKind` variant is dispatched to the appropriate sub-checker:
    /// - Simple assignments → `locals::check_assign`
    /// - Array operations → `arrays::*`
    /// - Property operations → `properties::*` / `static_properties::*`
    ///
    /// Sub-checkers validate type compatibility, mutability, and update `env` with new bindings.
    ///
    /// # Panics
    /// Panics if a non-assignment `StmtKind` reaches this function.
    pub(crate) fn check_assignment_like_stmt(
        &mut self,
        stmt: &Stmt,
        env: &mut TypeEnv,
    ) -> Result<(), CompileError> {
        self.check_assignment_like_stmt_with_property_update(stmt, env, false)
    }

    /// Preserves a compound expression's property-write mode after its value becomes a temp.
    pub(crate) fn check_assignment_like_stmt_with_property_update(
        &mut self,
        stmt: &Stmt,
        env: &mut TypeEnv,
        compound_property_update: bool,
    ) -> Result<(), CompileError> {
        let result = match &stmt.kind {
            // A nested append below a second dimension first reads its bucket in write context,
            // where a missing or not yet widened parent is created rather than refused.
            StmtKind::Assign { name, value }
                if name.starts_with(NESTED_APPEND_TEMP_PREFIX)
                    && matches!(&value.kind, ExprKind::ArrayAccess { array, .. }
                        if matches!(array.kind, ExprKind::ArrayAccess { .. })) =>
            {
                static_properties::promote_static_nested_write_root(self, value, stmt.span)?;
                properties::promote_property_nested_write_root(self, value, stmt.span, env)?;
                self.infer_nested_write_parent_with_effects(value, env)?;
                env.insert(name.clone(), PhpType::Mixed);
                Ok(())
            }
            StmtKind::Assign { name, value } => {
                // The one statement-form local assignment: `stmt_form: true` makes an
                // incompatible reassignment eligible for the permissive retype (warn and
                // re-bind) instead of the hard `cannot reassign` error.
                let result = locals::check_assign(self, name, value, stmt.span, env, true);
                if result.is_ok() {
                    // A plain copy of a proven local holds the same proven value.
                    self.record_copied_local_view(name, value, env);
                }
                result
            }
            StmtKind::RefAssign { target, source } => {
                locals::check_ref_assign(self, target, source, stmt.span, env)
            }
            StmtKind::ArrayAssign {
                array,
                index,
                value,
            } => arrays::check_array_assign(self, array, index, value, stmt.span, env),
            StmtKind::NestedArrayAssign { target, value } => {
                arrays::check_nested_array_assign(self, target, value, stmt.span, env)
            }
            StmtKind::ArrayPush { array, value } => {
                arrays::check_array_push(self, array, value, stmt.span, env)
            }
            StmtKind::TypedAssign {
                type_expr,
                name,
                value,
            } => locals::check_typed_assign(self, type_expr, name, value, stmt.span, env),
            StmtKind::ConstDecl { name, value } => {
                locals::check_const_decl(self, name, value, env)
            }
            StmtKind::ListUnpack { vars, value } => {
                locals::check_list_unpack(self, vars, value, stmt.span, env)
            }
            StmtKind::Global { vars } => locals::check_global(self, vars, env),
            StmtKind::StaticVar { name, init } => {
                locals::check_static_var(self, name, init, env)
            }
            StmtKind::StaticPropertyAssign {
                receiver,
                property,
                value,
            } => static_properties::check_static_property_assign(
                self,
                receiver,
                property,
                value,
                stmt.span,
                env,
            ),
            StmtKind::StaticPropertyArrayPush {
                receiver,
                property,
                value,
            } => static_properties::check_static_property_array_push(
                self,
                receiver,
                property,
                value,
                stmt.span,
                env,
            ),
            StmtKind::StaticPropertyArrayAssign {
                receiver,
                property,
                index,
                value,
            } => static_properties::check_static_property_array_assign(
                self,
                receiver,
                property,
                index,
                value,
                stmt.span,
                env,
            ),
            StmtKind::PropertyAssign {
                object,
                property,
                value,
            } => properties::check_property_assign(
                self,
                object,
                property,
                value,
                stmt.span,
                env,
                compound_property_update,
            ),
            StmtKind::PropertyArrayPush {
                object,
                property,
                value,
            } => properties::check_property_array_push(
                self,
                object,
                property,
                value,
                stmt.span,
                env,
            ),
            StmtKind::PropertyArrayAssign {
                object,
                property,
                index,
                value,
            } => properties::check_property_array_assign(
                self,
                object,
                property,
                index,
                value,
                stmt.span,
                env,
            ),
            _ => unreachable!("non-assignment statement routed to assignment checker"),
        };
        if result.is_ok() {
            self.record_completed_binding(stmt);
            self.invalidate_property_narrowings_after_assignment(stmt, env);
        }
        result
    }

    /// Invalidates synthetic property facts affected by a completed statement assignment, then
    /// re-establishes the fact for the storage the statement itself wrote.
    ///
    /// Property writes can mutate an aliased object and therefore clear every fact; local
    /// rebindings clear only facts rooted at the rebound local. A plain
    /// `$this->p = <non-null>` / `self::$p = <non-null>` write is the one case where the
    /// post-write type of a place is known, so `record_property_assignment_narrowing` puts that
    /// single fact back — this is what lets `if (self::$p === null) { self::$p = new S(); }`
    /// leave `self::$p` non-null on both paths.
    fn invalidate_property_narrowings_after_assignment(&mut self, stmt: &Stmt, env: &mut TypeEnv) {
        match &stmt.kind {
            StmtKind::PropertyAssign { .. } | StmtKind::StaticPropertyAssign { .. } => {
                Self::purge_property_narrowings(env);
                self.record_property_assignment_narrowing(stmt, env);
            }
            StmtKind::PropertyArrayPush { .. } | StmtKind::PropertyArrayAssign { .. } => {
                Self::purge_property_narrowings(env)
            }
            StmtKind::StaticPropertyArrayPush { .. }
            | StmtKind::StaticPropertyArrayAssign { .. } => Self::purge_property_narrowings(env),
            StmtKind::NestedArrayAssign { target, .. }
                if assignment_target_may_write_property(target) =>
            {
                Self::purge_property_narrowings(env)
            }
            StmtKind::Assign { name, .. }
            | StmtKind::TypedAssign { name, .. }
            | StmtKind::StaticVar { name, .. } => {
                Self::purge_property_narrowings_for_root(env, name)
            }
            StmtKind::RefAssign { target, .. } => {
                Self::purge_property_narrowings_for_root(env, target)
            }
            StmtKind::ListUnpack { vars, .. } | StmtKind::Global { vars } => {
                for name in vars {
                    Self::purge_property_narrowings_for_root(env, name);
                }
            }
            _ => {}
        }
    }
}

/// Returns whether a nested assignment target reaches an object property rather than only a local
/// array, in which case every aliased property fact must be invalidated.
fn assignment_target_may_write_property(target: &Expr) -> bool {
    match &target.kind {
        ExprKind::Variable(_) => false,
        ExprKind::ArrayAccess { array, .. } => assignment_target_may_write_property(array),
        _ => true,
    }
}
