//! Purpose:
//! Infers primitive, array, branching, cast, and unary expression types.
//!
//! Called from:
//! - "super::Checker::infer_type()" for the basic expression family.
//!
//! Key details:
//! - Preserves PHP array widening, nullability, match joins, and string-offset validation.
//! - Ternary, `?:` and `match` arms that hold a buffer keep its exact `buffer<T>` type or are
//!   rejected (`buffer_merges`), since a boxed buffer can no longer be indexed.

use super::buffer_merges::buffer_merge_result_type;
use super::{merge_match_arm_result_type, Checker};
use crate::errors::CompileError;
use crate::parser::ast::{ArrayEntry, Expr, ExprKind};
use crate::types::{merge_array_key_types, normalized_array_key_type, PhpType, TypeEnv};

impl Checker {
    /// Resolves the helper lowering routes a spread source through (`crate::spread_prelude`).
    ///
    /// Signatures are resolved at the calls the checker meets, and this call only appears at
    /// lowering, once the source's type is known: unresolved, it was an undefined function.
    fn resolve_spread_source_helper(&mut self, env: &TypeEnv) {
        let name = crate::spread_prelude::SPREAD_SOURCE_NAME;
        if self.functions.contains_key(name) || !self.fn_decls.contains_key(name) {
            return;
        }
        let call = crate::synthetic_class::e_call(name, vec![crate::synthetic_class::e_null()]);
        let _ = self.infer_type(&call, env);
    }

    /// Adds to `first` what the other conditions of a `match` refuse.
    ///
    /// A build without the interpreter compiles a refused construct as php's run-time fault and checks the whole
    /// program again. Stopping at the first condition made that one full check per arm:
    /// `SymfonyCaster` matches four undefined constants, four rounds of 25 s each.
    pub(super) fn with_other_match_condition_errors(
        &mut self,
        first: CompileError,
        arms: &[(Vec<Expr>, Expr)],
        env: &TypeEnv,
    ) -> CompileError {
        let mut errors = first.flatten();
        for condition in arms.iter().flat_map(|(conditions, _)| conditions) {
            let mut probe = env.clone();
            if let Err(error) = self.infer_type_with_assignment_effects(condition, &mut probe) {
                for error in error.flatten() {
                    if !errors.iter().any(|known| {
                        known.span == error.span && known.message == error.message
                    }) {
                        errors.push(error);
                    }
                }
            }
        }
        CompileError::from_many(errors)
    }

    /// Infers types for literals, variables, arrays, branches, unary operators, and casts.
    pub(super) fn infer_basic_expr_type(
        &mut self,
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        match &expr.kind {
            ExprKind::IncludeValue { .. } => unreachable!(
                "ExprKind::IncludeValue must be expanded by the resolver"
            ),
            ExprKind::BoolLiteral(false) => Ok(PhpType::False),
            ExprKind::BoolLiteral(true) => Ok(PhpType::Bool),
            ExprKind::Null => Ok(PhpType::Void),
            ExprKind::StringLiteral(_) => Ok(PhpType::Str),
            ExprKind::IntLiteral(_) => Ok(PhpType::Int),
            ExprKind::FloatLiteral(_) => Ok(PhpType::Float),
            // `$GLOBALS` is the program's global symbol table projected as an array. It is
            // not an ordinary variable, so it never produces the undefined-variable warning.
            ExprKind::Variable(name) if name == "GLOBALS" => Ok(PhpType::AssocArray {
                key: Box::new(PhpType::Str),
                value: Box::new(PhpType::Mixed),
            }),
            ExprKind::Variable(name) => {
                let ty = match self.variable_type_or_eval_dynamic(name, expr.span, env) {
                    Ok(ty) => ty,
                    // PHP 8 reads an undefined variable as `null` and raises E_WARNING. The
                    // warning is emitted by EIR lowering at the read site so it carries the
                    // caller's file/line and participates in `@` suppression and handlers.
                    Err(error) if !self.strict_locals
                        && error.message.starts_with("Undefined variable: $") => PhpType::Void,
                    Err(error) => return Err(error),
                };
                let ty = self.promotable_array_value_view(name, expr.span, ty);
                self.record_local_value_read(name, expr.span, &ty, env);
                self.note_possibly_missing_read(name, expr.span, env);
                Ok(ty)
        }
            ExprKind::ArrayReference(inner) => {
                self.infer_type(inner, env)?;
                // `[&$this->pauseExpiry, ...]` (Symfony's `NativeResponse`): the literal's slot
                // shares the property's cell, which must then hold a boxed value.
                if let ExprKind::PropertyAccess { object, property } = &inner.kind {
                    if !crate::types::checker::stmt_check::widen_property_for_element_reference(
                        self, object, property, env,
                    )? {
                        return Err(CompileError::new(
                            expr.span,
                            "A reference to a typed property in an array literal is not supported \
                             by the native backend",
                        ));
                    }
                }
                Ok(PhpType::Mixed)
            }
            ExprKind::Negate(inner) => {
                let ty = self.infer_type(inner, env)?;
                if let Some(plan) = crate::types::object_operators::binary_plan_with_classes(
                    &crate::parser::ast::BinOp::Sub, &PhpType::Int, &ty, &self.classes,
                ) {
                    return Ok(plan.result_type(&crate::parser::ast::BinOp::Sub));
                }
                match ty {
                    PhpType::Int => {
                        if matches!(&inner.kind, ExprKind::IntLiteral(_)) {
                            Ok(PhpType::Int)
                        } else {
                            Ok(PhpType::Mixed)
                        }
                    }
                    PhpType::Float => Ok(PhpType::Float),
                    PhpType::Mixed | PhpType::Bool | PhpType::False | PhpType::Void => {
                        Ok(PhpType::Mixed)
                    }
                    // php negates a string as `$s * -1`: a numeric or leading-numeric string
                    // (with the warning) gives the number, any other raises `string * int`.
                    PhpType::Str => Ok(PhpType::Mixed),
                    // Negating a counter is ordinary arithmetic — `$i = 4; $i++; echo -$i;` is
                    // `-5` in php — and the union stays the union: negation cannot turn a float
                    // into an int or the other way round.
                    ref ty if ty.is_int_float_union() => Ok(ty.clone()),
                    PhpType::Union(members)
                        if members.iter().all(is_numeric_negate_member_type) =>
                    {
                        Ok(PhpType::Mixed)
                    }
                    _ => Err(CompileError::new(
                        expr.span,
                        "Cannot negate a non-numeric value",
                    )),
                }
            }
            ExprKind::Not(inner) => {
                self.infer_type(inner, env)?;
                Ok(PhpType::Bool)
            }
            ExprKind::ErrorSuppress(inner) => self.infer_type(inner, env),
            ExprKind::Print(inner) => {
                self.infer_type(inner, env)?;
                Ok(PhpType::Int)
            }
            ExprKind::PreIncrement(name) | ExprKind::PreDecrement(name) => match env.get(name) {
                Some(ty) if crate::types::object_operators::binary_plan_with_classes(
                    &crate::parser::ast::BinOp::Add, ty, &PhpType::Int, &self.classes,
                ).is_some() => {
                    let plan = crate::types::object_operators::binary_plan_with_classes(
                        &crate::parser::ast::BinOp::Add, ty, &PhpType::Int, &self.classes,
                    ).unwrap();
                    let result = plan.result_type(&crate::parser::ast::BinOp::Add);
                    if result.is_int_float_union() {
                        self.reject_unboxable_native_incdec(name, ty, expr.span)?;
                        self.record_string_incdec_local(name);
                    }
                    Ok(result)
                },
                // A declared `int` local refuses an overflowed step, so it reads back an `int`.
                Some(PhpType::Int) => Ok(if self.has_fixed_tagged_reference_storage(name, env)
                    || self.declared_scalar_binding(name, env) == Some(PhpType::Int)
                {
                    PhpType::Int
                } else { PhpType::Mixed }),
                Some(PhpType::Mixed) => Ok(PhpType::Mixed),
                // A declared `string` local binds the step's result back to `string`.
                Some(PhpType::Str) if self.declared_scalar_binding(name, env) == Some(PhpType::Str) => {
                    Ok(PhpType::Str)
                }
                // PHP's string increment can change the value's type (`"9"++` is
                // `int(10)`), so the pre-form's value is dynamically tagged. EIR lowering
                // gives the local boxed Mixed frame storage for the same reason.
                Some(PhpType::Str) => {
                    self.reject_unboxable_string_incdec(name, expr.span)?;
                    self.record_string_incdec_local(name);
                    Ok(PhpType::Mixed)
                }
                // PHP's `++`/`--` on a float adds or subtracts 1.0 and keeps the float.
                Some(PhpType::Float) => Ok(PhpType::Float),
                // PHP 8 leaves a bool unchanged (with a warning).
                Some(ty @ (PhpType::Bool | PhpType::False)) => Ok(ty.clone()),
                Some(PhpType::Void) => Ok(PhpType::Int),
                // What a PREVIOUS `++` left behind: an int that may have promoted at the
                // overflow boundary. Incrementing it again stays `int|float`, and refusing it
                // would make the second `$i++` in a row a compile error.
                Some(ty) if ty.is_int_float_union() => Ok(ty.clone()),
                Some(PhpType::Union(members)) if members.iter().all(is_inc_dec_member_type) => {
                    Ok(PhpType::Mixed)
                }
                Some(other) => Err(CompileError::new(
                    expr.span,
                    &increment_type_error(name, other),
                )),
                None => Err(CompileError::new(
                    expr.span,
                    &format!("Undefined variable: ${}", name),
                )),
            },
            ExprKind::PostIncrement(name) | ExprKind::PostDecrement(name) => match env.get(name) {
                Some(ty) if crate::types::object_operators::binary_plan_with_classes(
                    &crate::parser::ast::BinOp::Add, ty, &PhpType::Int, &self.classes,
                ).is_some() => {
                    let plan = crate::types::object_operators::binary_plan_with_classes(
                        &crate::parser::ast::BinOp::Add, ty, &PhpType::Int, &self.classes,
                    ).unwrap();
                    if plan.result_type(&crate::parser::ast::BinOp::Add).is_int_float_union() {
                        self.reject_unboxable_native_incdec(name, ty, expr.span)?;
                        self.record_string_incdec_local(name);
                    }
                    Ok(ty.clone())
                },
                Some(ty @ (PhpType::Bool | PhpType::False)) => Ok(ty.clone()),
                Some(PhpType::Int) | Some(PhpType::Void) => Ok(PhpType::Int),
                Some(PhpType::Mixed) => Ok(PhpType::Mixed),
                // The post-forms yield the value the local held BEFORE the update, so a
                // string local still answers `string` even though the update itself can
                // retype the local (see the pre-form arm). A declared `string` local keeps its
                // string storage: the step binds back to `string`.
                Some(PhpType::Str) if self.declared_scalar_binding(name, env) == Some(PhpType::Str) => {
                    Ok(PhpType::Str)
                }
                Some(PhpType::Str) => {
                    self.reject_unboxable_string_incdec(name, expr.span)?;
                    self.record_string_incdec_local(name);
                    Ok(PhpType::Str)
                }
                // The post-forms yield the float the local held before the update.
                Some(PhpType::Float) => Ok(PhpType::Float),
                // See the pre-form arm: this is the type a previous `++` produced.
                Some(ty) if ty.is_int_float_union() => Ok(ty.clone()),
                Some(PhpType::Union(members)) if members.iter().all(is_inc_dec_member_type) => {
                    Ok(PhpType::Mixed)
                }
                Some(other) => Err(CompileError::new(
                    expr.span,
                    &increment_type_error(name, other),
                )),
                None if self.eval_barrier_active => Ok(PhpType::Int),
                None => Err(CompileError::new(
                    expr.span,
                    &format!("Undefined variable: ${}", name),
                )),
            },
            ExprKind::ArrayLiteralAssoc(pairs) => {
                if pairs.is_empty() {
                    return Err(CompileError::new(
                        expr.span,
                        "Cannot infer type of empty associative array literal",
                    ));
                }
                let mut key_ty: Option<PhpType> = None;
                let mut val_ty: Option<PhpType> = None;
                for (k, v) in pairs {
                    // A keyed table of callables (`['len' => 'strlen']`) hands its builtin names to
                    // a declared `callable` through a `mixed` read exactly as a list does.
                    if matches!(v.kind, ExprKind::StringLiteral(_)) {
                        self.note_list_builtin_name(v);
                    }
                    let kt = normalized_array_key_type(k, self.infer_type(k, env)?);
                    let vt = self.infer_type(v, env)?;
                    self.record_element_value_view(v, &vt, env);
                    let vt = self.element_storage_type(v, vt);
                    key_ty = Some(match key_ty {
                        Some(current) if current == kt => current,
                        Some(current) => merge_array_key_types(current, kt),
                        None => kt,
                    });
                    val_ty = Some(match val_ty {
                        Some(current) if current == vt => current,
                        // Pointers and `null` share one pointer-word element, as in an indexed
                        // literal; anything else widens to `mixed`.
                        Some(current) => crate::types::merge_pointer_elements(&current, &vt)
                            .unwrap_or(PhpType::Mixed),
                        None => vt,
                    });
                }
                // A reference value is stored as a managed cell, so the hash's value layout is
                // boxed `mixed` even when every alias currently holds the same scalar type.
                if pairs.iter().any(|(_, value)| literal_value_is_reference(value)) {
                    val_ty = Some(PhpType::Mixed);
                }
                Ok(PhpType::AssocArray {
                    key: Box::new(key_ty.unwrap_or(PhpType::Mixed)),
                    value: Box::new(val_ty.unwrap_or(PhpType::Mixed)),
                })
            }
            ExprKind::ArrayLiteralMixed(entries) => {
                if entries.iter().any(|entry| matches!(entry, ArrayEntry::Spread(_))) {
                    self.resolve_spread_source_helper(env);
                }
                // A literal that mixes a spread with explicit keys is always associative: the
                // explicit key rules out packed storage, and the spread means the key set is
                // not a compile-time fact. The KEY type is therefore `Mixed` regardless of how
                // the written keys look -- a spread contributes integer keys of its own, which
                // are renumbered, on top of whatever string keys its source carries.
                let mut val_ty: Option<PhpType> = None;
                for entry in entries {
                    let next = match entry {
                        ArrayEntry::Spread(source) => {
                            // The entry contains an ExprKind::Spread node. Its inference already
                            // returns the source's element type, including nested array elements.
                            self.infer_type(source, env)?
                        }
                        ArrayEntry::Keyed(key, value) => {
                            self.infer_type(key, env)?;
                            if matches!(value.kind, ExprKind::StringLiteral(_)) {
                                self.note_list_builtin_name(value);
                            }
                            self.infer_type(value, env)?
                        }
                        ArrayEntry::Value(value) => {
                            if matches!(value.kind, ExprKind::StringLiteral(_)) {
                                self.note_list_builtin_name(value);
                            }
                            self.infer_type(value, env)?
                        }
                        ArrayEntry::Reference(value) | ArrayEntry::KeyReference(_, value) => {
                            self.record_reference_element_local(value);
                            self.infer_type(value, env)?
                        }
                    };
                    val_ty = Some(match val_ty {
                        Some(acc) if acc == next => acc,
                        // Pointers and `null` share one pointer-word element.
                        Some(acc) => crate::types::merge_pointer_elements(&acc, &next)
                            .unwrap_or(PhpType::Mixed),
                        None => next,
                    });
                }
                // Explicit reference entries force boxed cell storage for the whole hash.
                if entries.iter().any(|entry| match entry {
                    ArrayEntry::Keyed(_, value) | ArrayEntry::Value(value) => {
                        literal_value_is_reference(value)
                    }
                    ArrayEntry::Reference(_) | ArrayEntry::KeyReference(_, _) => true,
                    ArrayEntry::Spread(_) => false,
                }) {
                    val_ty = Some(PhpType::Mixed);
                }
                Ok(PhpType::AssocArray {
                    key: Box::new(PhpType::Mixed),
                    value: Box::new(val_ty.unwrap_or(PhpType::Mixed)),
                })
            }
            ExprKind::Match {
                subject,
                arms,
                default,
            } => {
                self.infer_type(subject, env)?;
                let mut result_ty: Option<PhpType> = None;
                let mut arm_types: Vec<(&Expr, PhpType)> = Vec::new();
                for (conditions, result) in arms {
                    for c in conditions {
                        if let Err(error) = self.infer_type(c, env) {
                            return Err(self.with_other_match_condition_errors(error, arms, env));
                        }
                    }
                    let arm_env = self.match_arm_narrowed_env(subject, conditions, env)?;
                    let ty = self.match_arm_result_type(result, &arm_env)?;
                    arm_types.push((result, ty.clone()));
                    result_ty = Some(match result_ty {
                        Some(acc) => merge_match_arm_result_type(self, acc, ty),
                        None => ty,
                    });
                }
                if let Some(d) = default {
                    let ty = self.match_arm_result_type(d, env)?;
                    arm_types.push((&**d, ty.clone()));
                    result_ty = Some(match result_ty {
                        Some(acc) => merge_match_arm_result_type(self, acc, ty),
                        None => ty,
                    });
                }
                if let Some(buffer) = buffer_merge_result_type("a match", &arm_types, expr.span)? {
                    return Ok(buffer);
                }
                Ok(result_ty.unwrap_or(PhpType::Void))
            }
            ExprKind::ArrayLiteral(elems) => {
                if elems.is_empty() {
                    return Ok(PhpType::Array(Box::new(PhpType::Never)));
                }
                if elems.iter().any(|elem| matches!(elem.kind, ExprKind::Spread(_))) {
                    self.resolve_spread_source_helper(env);
                }
                // A list that holds the name of a builtin may hand it to a declared `callable`
                // later, through a `mixed` read (`$pool[$i]`): the runtime dispatch only knows the
                // builtin names recorded for it.
                for elem in elems {
                    if matches!(elem.kind, ExprKind::StringLiteral(_)) {
                        self.note_list_builtin_name(elem);
                    }
                }
                // Every spread source is typed ONCE. The hash-spread scan types the sources in
                // order, up to the first one that makes the literal a hash, and whichever merge
                // follows reuses those results. Typing a source again in the merge doubled the
                // work at every nesting level, so `[...($m ?? [...E, null]), null]` grew
                // exponentially with its depth.
                let mut scanned_sources: Vec<Result<PhpType, CompileError>> = Vec::new();
                let mut has_hash_spread = false;
                for elem in elems {
                    let ExprKind::Spread(inner) = &elem.kind else {
                        continue;
                    };
                    let source_ty = self.infer_type(inner, env);
                    // An `iterable` source (a variadic that received named arguments) and an object
                    // that is iterable can carry string keys too, so they make the literal a hash.
                    has_hash_spread = match source_ty.as_ref().map(|ty| ty.codegen_repr()) {
                        Ok(PhpType::AssocArray { .. } | PhpType::Iterable | PhpType::Mixed) => true,
                        Ok(PhpType::Object(name)) => self.object_type_implements_iterable(&name),
                        _ => false,
                    };
                    scanned_sources.push(source_ty);
                    if has_hash_spread {
                        break;
                    }
                }
                if has_hash_spread {
                    let value_ty =
                        self.assoc_spread_literal_value_type(elems, scanned_sources, env);
                    return Ok(PhpType::AssocArray {
                        key: Box::new(PhpType::Mixed),
                        value: Box::new(value_ty),
                    });
                }
                // No source is a hash, so the scan typed every spread source, in the order the
                // spreads appear: each spread element takes the next recorded result, and keeps
                // the diagnostic a spread reports at its own span.
                let mut scanned_sources = scanned_sources.into_iter();
                let mut elem_ty: Option<PhpType> = None;
                for elem in elems {
                    let ty = match &elem.kind {
                        ExprKind::Spread(inner) => {
                            let source_ty = scanned_sources
                                .next()
                                .unwrap_or_else(|| self.infer_type(inner, env))?;
                            self.spread_source_element_type(source_ty, elem.span, false)?
                        }
                        _ => {
                            let ty = self.infer_type(elem, env)?;
                            self.record_element_value_view(elem, &ty, env);
                            self.element_storage_type(elem, ty)
                        }
                    };
                    elem_ty = Some(match elem_ty {
                        None => ty,
                        Some(current) if current == ty => current,
                        Some(current) => self
                            .merge_array_element_type(&current, &ty)
                            .unwrap_or(PhpType::Mixed),
                    });
                }
                // A reference element is stored as a managed cell in hash-of-Mixed storage,
                // not as the scalar its alias currently holds, so the literal's own type must
                // describe that layout for every downstream builtin.
                if elems.iter().any(literal_value_is_reference) {
                    return Ok(PhpType::AssocArray {
                        key: Box::new(PhpType::Int),
                        value: Box::new(PhpType::Mixed),
                    });
                }
                Ok(PhpType::Array(Box::new(elem_ty.unwrap_or(PhpType::Never))))
            }
            ExprKind::ArrayAccess { .. } => self.infer_array_access_type(expr, env),
            ExprKind::Ternary {
                condition,
                then_expr,
                else_expr,
            } => {
                self.infer_type(condition, env)?;
                // Flow-narrowing across the branches: `$x instanceof X ? ... : ...` (and the other
                // recognized guards) narrow `$x` — or a simple `$x->prop` — in the then/else
                // branches. A ternary is a single expression (no intervening writes), so the
                // narrowing is safe to scope to each branch's inference.
                let mut then_env = env.clone();
                let mut else_env = env.clone();
                let mut guards = self.guard_narrowings(condition, env)?;
                // A branch the guard rules out cannot run for this binding: league/commonmark's
                // `is_int($stackBottom) ? $stackBottom : self::getIndex($stackBottom)` over an
                // `int` specialization. It is checked with the binding `mixed`, so nothing it
                // does with it is refused, and only the live branch types the result.
                let (then_dead, else_dead) = match guards.as_mut_slice() {
                    [guard] => {
                        let dead = (guard.then_dead, guard.else_dead);
                        if guard.then_dead { guard.then_ty = PhpType::Mixed; }
                        if guard.else_dead { guard.else_ty = PhpType::Mixed; }
                        dead
                    }
                    _ => (false, false),
                };
                let then_result = self.with_preserved_binding_flow(|checker|
                    checker.with_flow_narrowings(&guards, true, &mut then_env,
                        |checker, env| checker.match_arm_result_type(then_expr, env)))?;
                let else_result = self.with_preserved_binding_flow(|checker|
                    checker.with_flow_narrowings(&guards, false, &mut else_env,
                        |checker, env| checker.match_arm_result_type(else_expr, env)))?;
                let (then_ty, else_ty) = match (then_dead, else_dead) {
                    (false, true) => (then_result.clone(), then_result),
                    (true, false) => (else_result.clone(), else_result),
                    _ => (then_result, else_result),
                };
                let arms = [(&**then_expr, then_ty), (&**else_expr, else_ty)];
                if let Some(buffer) = buffer_merge_result_type("a ternary", &arms, expr.span)? {
                    return Ok(buffer);
                }
                let [(_, then_ty), (_, else_ty)] = arms;
                // Same Mixed/nullable merge as match arms: heterogeneous heap
                // types must not collapse through the Str-absorbing syntactic join.
                Ok(merge_match_arm_result_type(self, then_ty, else_ty))
            }
            ExprKind::ShortTernary { value, default } => {
                let value_ty = self.match_arm_result_type(value, env)?;
                let default_ty = self.match_arm_result_type(default, env)?;
                let arms = [(&**value, value_ty), (&**default, default_ty)];
                if let Some(buffer) = buffer_merge_result_type("a `?:`", &arms, expr.span)? {
                    return Ok(buffer);
                }
                let [(_, value_ty), (_, default_ty)] = arms;
                Ok(merge_match_arm_result_type(self, super::truthy_short_ternary_type(self, value_ty), default_ty))
            }
            // A `throw` EXPRESSION never produces a value: it is the bottom type, accepted wherever
            // a value is wanted (`new LogicException(throw new RuntimeException(..))`, an argument
            // of a call, the arm of a `??`), and it must not read as a `null` of type `void`.
            ExprKind::Throw(inner) => {
                let thrown_ty = self.infer_type(inner, env)?;
                // An object whose class the build without the interpreter never saw is left to php's runtime.
                if let PhpType::Object(type_name) = &thrown_ty {
                    if self.unresolved_new_object_defers_to_runtime(inner, type_name) {
                        return Ok(PhpType::Never);
                    }
                }
                // Shared with the finally-flow walk, so both sites refuse the same operands.
                self.validate_finally_throw_type(&thrown_ty, expr.span)?;
                Ok(PhpType::Never)
            }
            ExprKind::Cast { target, expr } => {
                let source_ty = self.infer_type(expr, env)?;
                use crate::parser::ast::CastType;
                Ok(match target {
                    CastType::Int => PhpType::Int,
                    CastType::Float => PhpType::Float,
                    CastType::String => PhpType::Str,
                    CastType::Bool => PhpType::Bool,
                    // Shared with EIR lowering so the static type always names the storage
                    // the lowered conversion produces.
                    CastType::Array => crate::types::array_cast_result_type(&source_ty),
                    // `(object)` is the identity on an object, so the static class survives the
                    // cast; a runtime-typed source may already hold an unrelated class, which
                    // only `mixed` can describe. Every other source becomes a fresh stdClass.
                    CastType::Object
                        if matches!(source_ty.codegen_repr(), PhpType::Object(_)) =>
                    {
                        source_ty.clone()
                    }
                    // A declared `array` is represented as the exact packed-or-associative
                    // storage union. `codegen_repr()` erases that union to Mixed, but every
                    // member still casts to stdClass, so retain the precise result type.
                    CastType::Object if source_ty.is_php_array() => {
                        PhpType::Object("stdClass".to_string())
                    }
                    CastType::Object
                        if matches!(
                            source_ty.codegen_repr(),
                            PhpType::Mixed | PhpType::Union(_)
                        ) =>
                    {
                        PhpType::Mixed
                    }
                    CastType::Object => PhpType::Object("stdClass".to_string()),
                })
            }
            _ => unreachable!("non-basic expression routed to basic inference"),
        }
    }
}

/// Returns whether one union member supports PHP numeric unary negation.
fn is_numeric_negate_member_type(ty: &PhpType) -> bool {
    matches!(
        ty,
        PhpType::Int
            | PhpType::Float
            | PhpType::Bool
            | PhpType::False
            | PhpType::Void
            | PhpType::Mixed
    )
}

/// Returns whether one union member supports PHP's local increment/decrement operators.
fn is_inc_dec_member_type(ty: &PhpType) -> bool {
    matches!(
        ty,
        PhpType::Int
            | PhpType::Float
            | PhpType::Bool
            | PhpType::False
            | PhpType::Void
            | PhpType::Str
            | PhpType::Mixed
    )
}

/// Returns whether an array-literal value is a direct `&$value` reference element.
///
/// The expression alone infers as the aliased scalar type, but the literal stores a managed
/// reference cell, so callers widen the container to hash-of-`mixed` storage when this is true.
fn literal_value_is_reference(value: &Expr) -> bool {
    matches!(value.kind, ExprKind::Reference(_))
}

/// Formats the diagnostic for `++`/`--` applied to a local elephc cannot update in place.
///
/// `int`, `float`, `bool`, `null`, `string`, and boxed `mixed` locals all have an increment
/// path; everything else (arrays, objects, buffers, pointers) reaches this diagnostic.
fn increment_type_error(name: &str, ty: &PhpType) -> String {
    format!("Cannot increment/decrement ${} of type {}", name, ty)
}
