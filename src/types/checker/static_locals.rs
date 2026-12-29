//! Purpose:
//! Finds the type a function `static` holds on ENTRY to its body, which is the join of its
//! initializer with everything the body stores into it, not the initializer alone.
//!
//! Called from:
//! - `crate::types::checker::stmt_check::assignments::locals` (declarations and stores).
//! - `crate::types::checker::Checker::check_stmt`, for writes that are not plain stores.
//!
//! Key details:
//! - `static $s = 0;` is an `int` on the first call only: a later call reads what an earlier one
//!   stored. A store the declared type cannot hold widens the static and asks for another walk
//!   of the body (`Checker::body_recheck_requests_within`), which then declares it widened.
//!   A widening only moves towards `mixed`, so the walks are bounded.
//! - A widened static is boxed `Mixed` storage. EIR lowering learns that from the storage
//!   contract recorded here under the declaration's span, in the loop-contract map.
//! - `T|null` keeps `T` as the flow type after a store of `T`, so the memo idiom
//!   (`if ($c === null) { $c = f(); } return $c;`) stays typed. Any other mixture is `mixed`.
//! - A static the body takes by reference lives in a managed reference cell, which every call
//!   binds the name to. It is `mixed` when the other name can store any type.
//! - An `int` static keeps its type when integer arithmetic could overflow to `float`.

use crate::errors::CompileError;
use crate::names::php_symbol_key;
use crate::parser::ast::{BinOp, Expr, ExprKind, Stmt, StmtKind};
use crate::span::Span;
use crate::types::{PhpType, TypeEnv};

use super::stmt_check::narrowing::{type_is_definitely_non_null, GuardNarrowing};
use super::Checker;

/// The declaration a body's current walk last checked for one `static` name.
#[derive(Clone)]
pub(crate) struct StaticLocalDecl {
    /// Span of the `static` statement, which lowering looks the contract up by.
    span: Span,
    /// Type of the initializer expression.
    initializer: PhpType,
}

/// Identifies one static: body scope, declaration span and variable name.
pub(crate) type StaticLocalKey = (String, Span, String);

impl Checker {
    /// Registers a `static` declaration and returns the type the variable has right after it.
    pub(crate) fn declare_static_local(&mut self, name: &str, span: Span, initializer: PhpType) -> PhpType {
        self.static_local_names.insert(name.to_string());
        self.static_local_decls.insert(
            name.to_string(),
            StaticLocalDecl { span, initializer: initializer.clone() },
        );
        let scope = self.current_loop_storage_scope.clone();
        let Some(widened) = self.static_local_types.get(&(scope, span, name.to_string())).cloned()
        else {
            return initializer;
        };
        // The initializer can itself be typed wider on a later walk.
        let entry = self.join_static_types(&widened, &initializer);
        self.static_local_contract(span).types.insert(name.to_string(), entry.clone());
        entry
    }

    /// Rejects a second `static` declaration of one name in a function body, as PHP does. Top-level
    /// code is exempt: included files are merged into it, and each may declare its own.
    pub(crate) fn reject_duplicate_static_local(&self, name: &str, span: Span) -> Result<(), CompileError> {
        let in_body = self.current_function.is_some() || self.current_method.is_some() || self.closure_depth > 0;
        if in_body && self.static_local_decls.get(name).is_some_and(|decl| decl.span != span) {
            return Err(CompileError::new(span, &format!("Duplicate declaration of static variable ${name}")));
        }
        Ok(())
    }

    /// Widens the static `name` when `stored` does not fit its type, requesting another walk.
    pub(crate) fn record_static_local_store(&mut self, name: &str, stored: &PhpType) {
        let Some(decl) = self.static_local_decls.get(name).cloned() else { return; };
        let key = (self.current_loop_storage_scope.clone(), decl.span, name.to_string());
        let current = self.static_local_types.get(&key).unwrap_or(&decl.initializer).clone();
        // Lowering already boxes a static that starts empty, and flow typing gives its reads
        // the array type the body builds. Only a non-array store changes what it can hold.
        if is_empty_array(&current)
            && (stored.is_php_array() || matches!(stored, PhpType::Array(_) | PhpType::AssocArray { .. }))
        {
            return;
        }
        self.widen_static_local(key, &current, stored);
    }

    /// Joins `stored` into a static's type, asking for another walk when that changes it.
    fn widen_static_local(&mut self, key: StaticLocalKey, current: &PhpType, stored: &PhpType) {
        let widened = self.join_static_types(current, stored);
        if widened != *current {
            self.static_local_recheck_scopes.push(key.0.clone());
            self.static_local_types.insert(key, widened);
        }
    }

    /// Records what a completed statement left in each static, for writes other than plain
    /// stores: appends, `foreach` and `list()` targets, and by-reference arguments.
    pub(crate) fn record_static_local_flow_types(&mut self, env: &TypeEnv) {
        if self.static_local_decls.is_empty() {
            return;
        }
        let names: Vec<String> = self.static_local_decls.keys().cloned().collect();
        for name in names {
            if let Some(ty) = env.get(&name).cloned() {
                self.record_static_local_store(&name, &ty);
            }
        }
    }

    /// Records that the body takes the static `name` by reference, so lowering keeps its value
    /// in a reference cell that outlives the call.
    pub(crate) fn record_static_local_reference(&mut self, name: &str) {
        let Some(decl) = self.static_local_decls.get(name) else { return; };
        let span = decl.span;
        let scope = self.current_loop_storage_scope.clone();
        self.referenced_static_locals.insert((scope, span, name.to_string()));
        self.static_local_contract(span).referenced_statics.insert(name.to_string());
    }

    /// Records a reference that can store any type through another name: `$r = &$s`, a
    /// by-reference capture or array element, or a by-reference parameter without a concrete
    /// type. The static is then `mixed` on entry.
    pub(crate) fn record_static_local_alias(&mut self, name: &str) {
        self.record_static_local_reference(name);
        self.record_static_local_store(name, &PhpType::Mixed);
    }

    /// Records a static passed to a by-reference parameter of type `expected`, `None` when the
    /// parameter or the callee is not known.
    pub(crate) fn record_static_local_argument(&mut self, arg: &Expr, expected: Option<&PhpType>) {
        let mut value = arg;
        while let ExprKind::NamedArg { value: inner, .. } | ExprKind::ErrorSuppress(inner) = &value.kind {
            value = inner;
        }
        let ExprKind::Variable(name) = &value.kind else { return; };
        match expected {
            None => self.record_static_local_alias(name),
            // A declared `array` promises an array of any shape, also to a static starting empty.
            Some(ty) if ty.is_php_array() => {
                let Some(decl) = self.static_local_decls.get(name).cloned() else { return; };
                let key = (self.current_loop_storage_scope.clone(), decl.span, name.to_string());
                let current = self.static_local_types.get(&key).unwrap_or(&decl.initializer).clone();
                self.widen_static_local(key, &current, ty);
            }
            // `?int &$x` needs a nullable-integer cell, which a boxed static cannot give it.
            Some(ty) if ty.codegen_repr() == PhpType::TaggedScalar => {}
            Some(ty) => self.record_static_local_store(name, ty),
        }
    }

    /// Records a static returned by reference from the current body. Its cell must hold what the
    /// declared return type promises the caller, and anything when there is none.
    pub(crate) fn record_static_local_return(&mut self, value: &Expr) -> Result<(), CompileError> {
        let ExprKind::Variable(name) = &value.kind else { return Ok(()); };
        if !self.static_local_decls.contains_key(name) {
            return Ok(());
        }
        let declared = match self.current_by_ref_return_type.clone() {
            Some(declared) => {
                Some(self.resolve_declared_return_type_hint(&declared, value.span, "Return type")?)
            }
            None => None,
        };
        self.record_static_local_reference(name);
        self.record_static_local_argument(value, declared.as_ref());
        Ok(())
    }

    /// Returns the storage contract filed under a declaration of the current body, tracked so
    /// that the next walk of the body starts without it.
    fn static_local_contract(&mut self, span: Span) -> &mut crate::types::result::LoopStorageContract {
        let scope = self.current_loop_storage_scope.clone();
        let spans = self.loop_storage_scope_spans.entry(scope.clone()).or_default();
        if !spans.contains(&span) {
            spans.push(span);
        }
        self.loop_storage_types.entry((scope, span)).or_default()
    }

    /// Returns the flow type of a widened static after a successful store of `stored`, or `None`
    /// for a local that is not a widened static.
    ///
    /// Code running between the store and a later read can only leave a member of the widened
    /// type behind, so a `mixed` static stays `mixed`. A null store has to undo an earlier
    /// store's narrowing, which the ordinary merge would keep.
    pub(crate) fn static_local_type_after_store(&self, name: &str, stored: &PhpType) -> Option<PhpType> {
        let decl = self.static_local_decls.get(name)?;
        let key = (self.current_loop_storage_scope.clone(), decl.span, name.to_string());
        let widened = self.static_local_types.get(&key)?;
        let (_, stored_nullable) = self.split_static_null(stored);
        Some(if *widened == PhpType::Mixed || stored_nullable { widened.clone() } else { stored.clone() })
    }

    /// Reads a nullable static as an array after `$s[] = …` or `$s[k] = …`, which turned the
    /// null into one.
    pub(crate) fn publish_static_append(&self, stmt: &Stmt, env: &mut TypeEnv) {
        let (StmtKind::ArrayPush { array, .. } | StmtKind::ArrayAssign { array, .. }) = &stmt.kind
        else {
            return;
        };
        if let Some(value) = self.nullable_static_value(array, env) {
            env.insert(array.clone(), value);
        }
    }

    /// Joins two types a static can hold, answering `mixed` unless one storage view fits both.
    fn join_static_types(&self, current: &PhpType, stored: &PhpType) -> PhpType {
        if current == stored || *stored == PhpType::Never {
            return current.clone();
        }
        let (current_value, current_nullable) = self.split_static_null(current);
        let (stored_value, stored_nullable) = self.split_static_null(stored);
        let nullable = current_nullable || stored_nullable;
        let value = match (current_value, stored_value) {
            (Some(current), Some(stored)) => self.join_static_values(&current, &stored, nullable),
            (Some(value), None) | (None, Some(value)) => value,
            (None, None) => return PhpType::Void,
        };
        if nullable && value != PhpType::Mixed {
            self.normalize_union_type(vec![value, PhpType::Void])
        } else {
            value
        }
    }

    /// Joins two non-null types. `boxed` tells that the static is boxed whatever the answer is.
    fn join_static_values(&self, current: &PhpType, stored: &PhpType, boxed: bool) -> PhpType {
        if current == stored {
            return current.clone();
        }
        match (current, stored) {
            (PhpType::Mixed, _) | (_, PhpType::Mixed) => PhpType::Mixed,
            (PhpType::False | PhpType::Bool, PhpType::False | PhpType::Bool) => PhpType::Bool,
            (PhpType::Int, stored) if stored.is_int_float_union() => {
                if boxed { stored.clone() } else { PhpType::Int }
            }
            (PhpType::Object(_), PhpType::Object(_)) if self.type_accepts(current, stored) => current.clone(),
            (PhpType::Object(_), PhpType::Object(_)) if self.type_accepts(stored, current) => stored.clone(),
            (PhpType::Array(_) | PhpType::AssocArray { .. }, empty) if is_empty_array(empty) => current.clone(),
            (empty, PhpType::Array(_) | PhpType::AssocArray { .. }) if boxed && is_empty_array(empty) => stored.clone(),
            (PhpType::Array(_) | PhpType::AssocArray { .. }, array)
                | (array, PhpType::Array(_) | PhpType::AssocArray { .. }) if array.is_php_array() => array.clone(),
            (PhpType::Union(_), _) if self.type_contains_values(current, stored) => current.clone(),
            _ if current.codegen_repr() == stored.codegen_repr()
                && !matches!(current.codegen_repr(), PhpType::Mixed) => current.clone(),
            _ => PhpType::Mixed,
        }
    }

    /// Splits a type into its non-null part, absent for plain `null`, and whether it admits null.
    fn split_static_null(&self, ty: &PhpType) -> (Option<PhpType>, bool) {
        match ty {
            PhpType::Void => (None, true),
            PhpType::TaggedScalar => (Some(PhpType::Int), true),
            PhpType::Mixed => (Some(PhpType::Mixed), true),
            ty if Self::union_contains_void(ty) => (Some(self.strip_void_from_union(ty)), true),
            ty => (Some(ty.clone()), false),
        }
    }

    /// Refuses `unset()` of a static that is boxed only because its stores widened it.
    ///
    /// PHP detaches the name and keeps the static's value. The backend clears the storage
    /// instead, which it can only express in a boxed static, so a widened one would silently
    /// lose the value a narrow one refuses to clear.
    pub(crate) fn reject_widened_static_unset(&self, name: &str, span: Span) -> Result<(), CompileError> {
        let Some(decl) = self.static_local_decls.get(name) else { return Ok(()); };
        let key = (self.current_loop_storage_scope.clone(), decl.span, name.to_string());
        let starts_boxed = is_empty_array(&decl.initializer)
            || matches!(decl.initializer.codegen_repr(), PhpType::Void | PhpType::Mixed);
        // A referenced static is bound to its cell, so `unset()` only drops that binding.
        if starts_boxed || self.referenced_static_locals.contains(&key)
            || !self.static_local_types.contains_key(&key)
        {
            return Ok(());
        }
        Err(CompileError::new(span, &format!(
            "Cannot unset static local ${name}: its value must outlive the call, and it holds more than one type"
        )))
    }

    /// Returns the non-null part of a widened static that currently reads as `T|null`.
    fn nullable_static_value(&self, name: &str, env: &TypeEnv) -> Option<PhpType> {
        if !self.static_local_decls.contains_key(name) {
            return None;
        }
        let current = env.get(name).filter(|ty| Self::union_contains_void(ty))?;
        Some(self.strip_void_from_union(current)).filter(type_is_definitely_non_null)
    }

    /// Narrows a nullable static on the memo guards the general narrowing does not know:
    /// `$s`, `empty($s)`, `$s == null` and `is_object($s)`. A truthy value is never null; a
    /// falsy one may still be an empty array or `0`, so that side keeps the whole type.
    pub(crate) fn nullable_static_guard(
        &self, condition: &Expr, negated: bool, env: &TypeEnv,
    ) -> Option<GuardNarrowing> {
        let (place, proves_value, is_object) = match &condition.kind {
            ExprKind::Variable(_) => (condition, true, false),
            ExprKind::FunctionCall { name, args } if args.len() == 1 => {
                match php_symbol_key(name.trim_start_matches('\\')).as_str() {
                    "empty" => (&args[0], false, false),
                    "is_object" => (&args[0], true, true),
                    _ => return None,
                }
            }
            ExprKind::BinaryOp { left, op: op @ (BinOp::Eq | BinOp::NotEq), right } => {
                let place = match (&left.kind, &right.kind) {
                    (_, ExprKind::Null) => left,
                    (ExprKind::Null, _) => right,
                    _ => return None,
                };
                (place.as_ref(), matches!(op, BinOp::NotEq), false)
            }
            _ => return None,
        };
        let ExprKind::Variable(name) = &place.kind else { return None; };
        let value = self.nullable_static_value(name, env)?;
        if is_object && !matches!(value, PhpType::Object(_)) {
            return None;
        }
        let whole = env.get(name)?.clone();
        let (then_ty, else_ty) = if proves_value ^ negated { (value, whole) } else { (whole, value) };
        Some(GuardNarrowing { var: name.clone(), then_ty, else_ty })
    }

    /// Counts the walks widened statics of `scope` and its lexical closures have asked for.
    pub(crate) fn static_local_rechecks_within(&self, scope: &str) -> usize {
        self.static_local_recheck_scopes
            .iter()
            .filter(|walked| crate::types::loop_storage_scope_is_within(walked, scope))
            .count()
    }
}

/// The nullable statics every path out of an `if` has left non-null so far.
///
/// `if (!$c) { $c = f(); }` proves `$c` on the skipped path and stores it on the taken one, so
/// the code after the construct reads the value without its null.
pub(crate) struct StaticNullJoin {
    /// Each candidate with its non-null type.
    candidates: Vec<(String, PhpType)>,
}

impl StaticNullJoin {
    /// Starts with the statics that read as `T|null` where the construct begins.
    pub(crate) fn begin(checker: &Checker, env: &TypeEnv) -> Self {
        let candidates = checker.static_local_decls.keys()
            .filter_map(|name| Some((name.clone(), checker.nullable_static_value(name, env)?)))
            .collect();
        Self { candidates }
    }

    /// Drops the statics that may be null on a path leaving the construct with `env`.
    pub(crate) fn exit(&mut self, env: &TypeEnv) {
        self.candidates.retain(|(name, _)| env.get(name).is_some_and(type_is_definitely_non_null));
    }

    /// Publishes the surviving statics as non-null and returns their names.
    pub(crate) fn publish(self, env: &mut TypeEnv) -> Vec<String> {
        self.candidates.into_iter().map(|(name, value)| {
            env.insert(name.clone(), value);
            name
        }).collect()
    }
}

/// Returns whether `ty` is the type of the literal `[]`.
fn is_empty_array(ty: &PhpType) -> bool {
    matches!(ty, PhpType::Array(element) if **element == PhpType::Never)
}
