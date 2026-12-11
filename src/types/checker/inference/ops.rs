//! Purpose:
//! Infers ops type-system behavior.
//! Converts AST forms into `PhpType` facts used by validation, warnings, and codegen metadata.
//!
//! Called from:
//! - `crate::types::checker::inference`
//!
//! Key details:
//! - PHP compatibility matters for coercions, operator results, object access, and nullable/union handling.

use crate::errors::{CompileError, CompileErrorKind};
use crate::names::{php_symbol_key, Name};
use crate::numeric_string::scan_numeric_prefix;
use crate::parser::ast::{
    BinOp, CallableTarget, Expr, ExprKind, InstanceOfTarget, StaticReceiver, Stmt, TypeExpr,
};
use crate::span::Span;
use crate::types::{merge_array_key_types, FunctionSig, PhpType, TypeEnv};

use super::super::Checker;
use super::syntactic::infer_return_type_syntactic;

impl Checker {
    /// Infers the result type of a binary operator expression.
    ///
    /// Validates operand types according to PHP operator semantics (e.g., numeric
    /// operands for arithmetic, integer operands for bitwise). Returns the `PhpType`
    /// of the result or a compile error if operands are incompatible.
    pub(crate) fn infer_binary_op_type(
        &mut self,
        left: &Expr,
        op: &BinOp,
        right: &Expr,
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        if matches!(op, BinOp::And | BinOp::Or) {
            return self.infer_short_circuit_type(expr, &mut env.clone(), false);
        }
        let lt = self.infer_type(left, env)?;
        let rt = self.infer_type(right, env)?;
        validate_mixed_binary_operands(self, op, &lt, &rt, expr.span)?;
        if *op == BinOp::Xor {
            self.require_boolean_type(&lt, left.span)?;
            self.require_boolean_type(&rt, right.span)?;
        }
        crate::semantics::comparisons::validate(self.semantic_profile, self.semantic_source_mode,
            op, &lt, &rt, expr.span)?;
        if let Some(plan) = crate::types::object_operators::binary_plan_with_classes(op, &lt, &rt, &self.classes) {
            return Ok(plan.result_type(op));
        }
        if matches!(op, BinOp::Div | BinOp::Mod)
            && (matches!(lt.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
                || matches!(rt.codegen_repr(), PhpType::Mixed | PhpType::Union(_)))
            && supports_dynamic_arithmetic_operand(self, &lt, op)
            && supports_dynamic_arithmetic_operand(self, &rt, op)
            && self.classes.keys().any(|name| elephc_builtin_contract::lookup_class(name).is_some_and(|class| class.operators.is_some()))
        {
            return Ok(PhpType::Mixed);
        }
        if *op == BinOp::Add && (is_array_operand_type(&lt) || is_array_operand_type(&rt)) {
            return self.infer_array_union_type(&lt, &rt, left, right, expr);
        }
        if let Some(rule) = crate::semantics::numeric::operand_rule(self.semantic_profile, self.semantic_source_mode, op) {
            crate::semantics::numeric::validate_binary_types(rule, &lt, &rt, expr.span)?;
        }
        match op {
            BinOp::Pow => {
                let lt_ok = is_arithmetic_operand_type(self, &lt);
                let rt_ok = is_arithmetic_operand_type(self, &rt);
                if !lt_ok || !rt_ok {
                    return Err(CompileError::new(
                        expr.span,
                        "Exponentiation requires numeric operands",
                    ));
                }
                self.check_arithmetic_string_operands(left, &lt, right, &rt, expr)?;
                // PHP's `**` is int-preserving: `2 ** 3` is `int(8)`, not `float(8)`.
                // It only becomes a float when an operand is already a float, when the
                // exponent is negative, or when the integer result overflows `i64` — so
                // an int/int power is `Mixed` for the same reason `+`/`-`/`*` are. A
                // numeric-string operand is coerced at runtime, so it is `Mixed` too.
                if uses_mixed_numeric_dispatch(&lt)
                    || uses_mixed_numeric_dispatch(&rt)
                    || lt == PhpType::Str
                    || rt == PhpType::Str
                {
                    Ok(crate::semantics::mixed::numeric_result(self.semantic_profile, self.semantic_source_mode))
                } else if lt == PhpType::Float || rt == PhpType::Float {
                    Ok(PhpType::Float)
                } else if let Some(literal_ty) =
                    checked_literal_int_arithmetic_type(op, left, right)
                {
                    Ok(literal_ty)
                } else {
                    Ok(crate::semantics::mixed::power_result(self.semantic_profile, self.semantic_source_mode))
                }
            }
            BinOp::Add => {
                let lt_ok = is_arithmetic_operand_type(self, &lt);
                let rt_ok = is_arithmetic_operand_type(self, &rt);
                if !lt_ok || !rt_ok {
                    return Err(CompileError::new(
                        expr.span,
                        "Arithmetic operators require numeric operands",
                    ));
                }
                self.check_arithmetic_string_operands(left, &lt, right, &rt, expr)?;
                if uses_mixed_numeric_dispatch(&lt)
                    || uses_mixed_numeric_dispatch(&rt)
                    || lt == PhpType::Str
                    || rt == PhpType::Str
                {
                    Ok(crate::semantics::mixed::numeric_result(self.semantic_profile, self.semantic_source_mode))
                } else if lt == PhpType::Float || rt == PhpType::Float {
                    Ok(PhpType::Float)
                } else if let Some(literal_ty) =
                    checked_literal_int_arithmetic_type(op, left, right)
                {
                    Ok(literal_ty)
                } else if int_arithmetic_identity_is_always_int(op, left, right) {
                    Ok(PhpType::Int)
                } else {
                    Ok(crate::semantics::mixed::integer_result(self.semantic_profile, self.semantic_source_mode))
                }
            }
            BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => {
                let lt_ok = is_arithmetic_operand_type(self, &lt);
                let rt_ok = is_arithmetic_operand_type(self, &rt);
                if !lt_ok || !rt_ok {
                    return Err(CompileError::new(
                        expr.span,
                        "Arithmetic operators require numeric operands",
                    ));
                }
                self.check_arithmetic_string_operands(left, &lt, right, &rt, expr)?;
                // Division always returns float (PHP compat: 10/3 → 3.333...); keep that
                // policy even when an operand is a numeric string.
                if *op == BinOp::Mod {
                    Ok(PhpType::Int)
                } else if *op == BinOp::Div || lt == PhpType::Float || rt == PhpType::Float {
                    Ok(PhpType::Float)
                } else if matches!(op, BinOp::Sub | BinOp::Mul) {
                    if uses_mixed_numeric_dispatch(&lt)
                        || uses_mixed_numeric_dispatch(&rt)
                        || lt == PhpType::Str
                        || rt == PhpType::Str
                    {
                        Ok(crate::semantics::mixed::numeric_result(self.semantic_profile, self.semantic_source_mode))
                    } else if let Some(literal_ty) =
                        checked_literal_int_arithmetic_type(op, left, right)
                    {
                        Ok(literal_ty)
                    } else if int_arithmetic_identity_is_always_int(op, left, right) {
                        Ok(PhpType::Int)
                    } else {
                        Ok(crate::semantics::mixed::integer_result(self.semantic_profile, self.semantic_source_mode))
                    }
                } else {
                    Ok(PhpType::Int)
                }
            }
            BinOp::Eq | BinOp::NotEq => {
                if Self::is_pointer_type(&lt) || Self::is_pointer_type(&rt) {
                    return Err(CompileError::new(
                        expr.span,
                        "Loose pointer comparison is not supported; use === or !==",
                    ));
                }
                // Loose comparison accepts any types — coerces at runtime
                Ok(PhpType::Bool)
            }
            BinOp::Lt | BinOp::Gt | BinOp::LtEq | BinOp::GtEq => {
                let numeric_ok =
                    is_numeric_operand_type(self, &lt) && is_numeric_operand_type(self, &rt);
                let datetime_ok =
                    is_datetime_family_object(&lt) && is_datetime_family_object(&rt);
                // Two strings order by PHP's own rule — numeric comparison when BOTH sides
                // are numeric strings, byte comparison otherwise — which
                // `__rt_php_compare`'s two-string leg already implements. Rejecting them
                // made the ordinary character-range idiom (`$c >= '0' && $c <= '9'`) a
                // compile error and pushed callers onto `ord()` (issue #507).
                let strings_ok = orders_as_strings(&lt, &rt);
                let object_null = crate::types::object_operators::null_comparison_allowed(&lt, &rt);
                if !numeric_ok && !datetime_ok && !strings_ok && !object_null {
                    return Err(CompileError::new(
                        expr.span,
                        "Comparison operators require numeric or string operands",
                    ));
                }
                Ok(PhpType::Bool)
            }
            BinOp::StrictEq | BinOp::StrictNotEq => {
                // Strict comparison accepts any types — compares both type and value
                Ok(PhpType::Bool)
            }
            BinOp::Concat => {
                for (value, ty) in [(left, &lt), (right, &rt)] {
                    crate::semantics::strings::validate_concatenation(self.semantic_profile,
                        self.semantic_source_mode, ty, value.span)?;
                }
                Ok(PhpType::Str)
            }
            BinOp::And | BinOp::Or | BinOp::Xor => Ok(PhpType::Bool),
            // PHP applies `&`, `|` and `^` to two strings byte by byte; the lowering calls a
            // synthetic helper for them (`crate::ir_lower::string_bitwise`).
            BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor if lt == PhpType::Str && rt == PhpType::Str => {
                Ok(PhpType::Str)
            }
            BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::ShiftLeft | BinOp::ShiftRight => {
                let lt_ok = is_integer_operand_type(self, &lt);
                let rt_ok = is_integer_operand_type(self, &rt);
                if !lt_ok || !rt_ok {
                    return Err(CompileError::new(
                        expr.span,
                        "Bitwise operators require integer operands",
                    ));
                }
                Ok(PhpType::Int)
            }
            BinOp::Spaceship => {
                let numeric_ok =
                    is_numeric_operand_type(self, &lt) && is_numeric_operand_type(self, &rt);
                let datetime_ok =
                    is_datetime_family_object(&lt) && is_datetime_family_object(&rt);
                // `<=>` is the same ordering as `<` and `>`, only reported as -1/0/1, so it
                // accepts the same two-string pair rather than leaving `"a" <=> "b"` a
                // compile error while `"a" < "b"` works (issue #507).
                let strings_ok = orders_as_strings(&lt, &rt);
                let object_null = crate::types::object_operators::null_comparison_allowed(&lt, &rt);
                if !numeric_ok && !datetime_ok && !strings_ok && !object_null {
                    return Err(CompileError::new(
                        expr.span,
                        "Spaceship operator requires numeric or string operands",
                    ));
                }
                Ok(PhpType::Int)
            }
            BinOp::NullCoalesce => {
                // Handled by ExprKind::NullCoalesce — shouldn't reach here
                // but handle gracefully
                if lt == PhpType::Void {
                    Ok(rt)
                } else {
                    Ok(lt)
                }
            }
        }
    }

    /// Validates string operands used with arithmetic operators (`+ - * / % **`).
    ///
    /// PHP 8 accepts numeric and leading-numeric strings as arithmetic operands, coercing
    /// them at runtime, but raises a `TypeError` for a fully non-numeric string. For a
    /// compile-time-known string literal this reproduces that behavior at compile time: a
    /// fully non-numeric literal is rejected with the same "requires numeric operands"
    /// diagnostic, and a leading-numeric literal is accepted with the
    /// `A non-numeric value encountered` warning PHP emits. A string operand whose value is
    /// only known at runtime is left for the runtime numeric-string coercion.
    fn check_arithmetic_string_operands(
        &mut self,
        left: &Expr,
        lt: &PhpType,
        right: &Expr,
        rt: &PhpType,
        expr: &Expr,
    ) -> Result<(), CompileError> {
        self.check_arithmetic_string_operand(left, lt, expr)?;
        self.check_arithmetic_string_operand(right, rt, expr)
    }

    /// Classifies one arithmetic string-literal operand (see `check_arithmetic_string_operands`).
    pub(super) fn check_arithmetic_string_operand(
        &mut self,
        operand: &Expr,
        ty: &PhpType,
        expr: &Expr,
    ) -> Result<(), CompileError> {
        if *ty != PhpType::Str {
            return Ok(());
        }
        let ExprKind::StringLiteral(value) = &operand.kind else {
            return Ok(());
        };
        match classify_numeric_string_literal(value) {
            NumericStringClass::Numeric => Ok(()),
            NumericStringClass::LeadingNumeric => {
                self.push_arithmetic_warning(operand.span, "A non-numeric value encountered");
                Ok(())
            }
            NumericStringClass::NonNumeric => Err(CompileError::new(
                expr.span,
                "Arithmetic operators require numeric operands",
            )),
        }
    }

    /// Records a de-duplicated arithmetic warning at `span`.
    fn push_arithmetic_warning(&mut self, span: Span, message: &str) {
        if !self
            .warnings
            .iter()
            .any(|warning| warning.span == span && warning.message == message)
        {
            self.warnings
                .push(crate::errors::CompileWarning::new(span, message));
        }
    }

    /// Merges two array-like types for the `+` operator (array union).
    ///
    /// Handles `PhpType::Array` vs `PhpType::Array`, `PhpType::AssocArray` vs
    /// `PhpType::AssocArray`, and cross-typed combinations. Produces a merged
    /// element type or an error if the array kinds are incompatible.
    fn infer_array_union_type(
        &self,
        lt: &PhpType,
        rt: &PhpType,
        left: &Expr,
        right: &Expr,
        expr: &Expr,
    ) -> Result<PhpType, CompileError> {
        // A declared `array` is either storage shape until run time, so its union with any
        // array is the same unrestricted contract; the boxed operand takes the runtime union.
        if (lt.is_php_array() || rt.is_php_array()) && is_array_operand_type(lt) && is_array_operand_type(rt) {
            return Ok(PhpType::php_array());
        }
        match (lt, rt) {
            (PhpType::Array(left_elem), PhpType::Array(right_elem)) => {
                if is_empty_indexed_array_literal(left) {
                    return Ok(PhpType::Array(right_elem.clone()));
                }
                if is_empty_indexed_array_literal(right) {
                    return Ok(PhpType::Array(left_elem.clone()));
                }
                self.merge_array_element_type(left_elem, right_elem)
                    .map(|elem| PhpType::Array(Box::new(elem)))
                    .ok_or_else(|| {
                        CompileError::new(
                            expr.span,
                            "Array union requires compatible indexed array element types",
                        )
                    })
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
            ) => {
                let key = self
                    .merge_array_element_type(left_key, right_key)
                    .unwrap_or_else(|| merge_array_key_types(*left_key.clone(), *right_key.clone()));
                let value = self
                    .merge_array_element_type(left_value, right_value)
                    .unwrap_or(PhpType::Mixed);
                Ok(PhpType::AssocArray {
                    key: Box::new(key),
                    value: Box::new(value),
                })
            }
            (PhpType::Array(left_elem), PhpType::AssocArray { key, value }) => {
                let value = self
                    .merge_array_element_type(left_elem, value)
                    .unwrap_or(PhpType::Mixed);
                Ok(PhpType::AssocArray {
                    key: Box::new(merge_array_key_types(PhpType::Int, *key.clone())),
                    value: Box::new(value),
                })
            }
            (PhpType::AssocArray { key, value }, PhpType::Array(right_elem)) => {
                let value = self
                    .merge_array_element_type(value, right_elem)
                    .unwrap_or(PhpType::Mixed);
                Ok(PhpType::AssocArray {
                    key: Box::new(merge_array_key_types(*key.clone(), PhpType::Int)),
                    value: Box::new(value),
                })
            }
            _ => Err(CompileError::new(
                expr.span,
                "Array union requires both operands to be arrays",
            )),
        }
    }

    /// Infers the result type of an `instanceof` expression.
    ///
    /// Validates the target class name resolves correctly (`self`, `parent`,
    /// `static`, or a concrete class). Always returns `PhpType::Bool`.
    pub(crate) fn infer_instanceof_type(
        &mut self,
        value: &Expr,
        target: &InstanceOfTarget,
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        self.infer_type(value, env)?;
        match target {
            InstanceOfTarget::Name(name) => {
                self.resolve_instanceof_target_name(name, expr.span)?;
            }
            // Instantiation rewrites a generic target to the class it names before this
            // checker runs; one arriving here means no template answered it.
            InstanceOfTarget::Generic(class_type) => {
                return Err(CompileError::new(
                    expr.span,
                    &format!(
                        "'{}' is written with type arguments but declares no type parameters",
                        match class_type {
                            crate::parser::ast::TypeExpr::GenericClass { name, .. } =>
                                name.as_str().to_string(),
                            other => crate::generics::describe_type(other),
                        }
                    ),
                ));
            }
            InstanceOfTarget::Expr(target_expr) => {
                self.infer_type(target_expr, env)?;
            }
        }
        Ok(PhpType::Bool)
    }

    /// Resolves the class name for an `instanceof` target.
    ///
    /// Rewrites `self`, `parent`, and `static` to their concrete class names
    /// in the current context. Returns the class name string or an error if
    /// used outside a class context or if `parent` has no parent class.
    pub(crate) fn resolve_instanceof_target_name(
        &self,
        target: &Name,
        span: crate::span::Span,
    ) -> Result<String, CompileError> {
        match target.as_str() {
            "self" => self.current_class.clone().ok_or_else(|| {
                CompileError::new(span, "Cannot use self in instanceof outside of a class context")
            }),
            "parent" => {
                let current_class = self.current_class.as_ref().ok_or_else(|| {
                    CompileError::new(
                        span,
                        "Cannot use parent in instanceof outside of a class context",
                    )
                })?;
                self.classes
                    .get(current_class)
                    .and_then(|class_info| class_info.parent.clone())
                    .ok_or_else(|| CompileError::new(span, "Class has no parent class"))
            }
            "static" => self.current_class.clone().ok_or_else(|| {
                CompileError::new(
                    span,
                    "Cannot use static in instanceof outside of a class context",
                )
            }),
            _ => Ok(target.as_str().to_string()),
        }
    }

    /// Infers the type of a closure expression, including captured environment.
    ///
    /// Builds a closure signature from params, variadic, and return type. Checks
    /// the closure body with a local storage context that includes reference
    /// parameters and capture refs. Returns `PhpType::Callable`.
    pub(crate) fn infer_closure_type(
        &mut self,
        params: &[(String, Option<TypeExpr>, Option<Expr>, bool)],
        variadic: &Option<String>,
        variadic_by_ref: bool,
        variadic_type: &Option<TypeExpr>,
        return_type: &Option<TypeExpr>,
        body: &[Stmt],
        captures: &[String],
        capture_refs: &[String],
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        self.infer_closure_type_with_param_hints(
            params,
            variadic,
            variadic_by_ref,
            variadic_type,
            return_type,
            body,
            captures,
            capture_refs,
            expr,
            env,
            &[],
        )
    }

    /// Infers a closure type while typing unannotated parameters from `param_hints`.
    ///
    /// Used by callback builtins (such as `usort`/`uasort` over an array of
    /// objects) that know the value type their comparator receives: the hint lets
    /// an unannotated parameter's body be checked against the real element type so
    /// object comparisons (`<=>`) and property/method access type-check instead of
    /// falling back to the default `Int` placeholder. Annotated parameters keep
    /// their declared type.
    pub(crate) fn infer_closure_type_with_param_hints(
        &mut self,
        params: &[(String, Option<TypeExpr>, Option<Expr>, bool)],
        variadic: &Option<String>,
        variadic_by_ref: bool,
        variadic_type: &Option<TypeExpr>,
        return_type: &Option<TypeExpr>,
        body: &[Stmt],
        captures: &[String],
        capture_refs: &[String],
        expr: &Expr,
        env: &TypeEnv,
        param_hints: &[PhpType],
    ) -> Result<PhpType, CompileError> {
        // Save producer contracts while the enclosing frame's origins are still installed.
        let capture_contracts: std::collections::HashMap<_, _> = captures.iter()
            .filter_map(|name| env.get(name).map(|ty|
                (name.clone(), (self.local_binding_origin(name, ty), self.runtime_local_binding_origin(name))))).collect();
        let mut capture_storage = Vec::new();
        for capture in captures {
            let read = env.get(capture).map(|ty| self.binding_read_type(capture, ty, env));
            let projected = !capture_refs.contains(capture) && read.as_ref()
                .is_some_and(|ty| self.record_local_value_read(capture, expr.span, ty, env));
            let variable = Expr::new(ExprKind::Variable(capture.clone()), expr.span);
            let physical = self.guarded_local_storage_type(&variable, env).cloned();
            let boxed_snapshot = !capture_refs.contains(capture) && !projected && read == Some(PhpType::Int)
                && physical.as_ref().is_some_and(|ty| ty.codegen_repr() == PhpType::TaggedScalar);
            if boxed_snapshot { self.record_local_value_read(capture, expr.span, &PhpType::Mixed, env); }
            let captured = if capture_refs.contains(capture) { physical }
                else if boxed_snapshot { Some(PhpType::Mixed) } else { read };
            if let Some(captured) = captured {
                if env.get(capture) != Some(&captured) { capture_storage.push((capture.clone(), captured)); }
            }
        }
        // Reference captures keep their cell ABI; uncertain value snapshots use checked boxed values.
        let capture_env = (!capture_storage.is_empty()).then(|| {
            let mut captured = env.clone();
            captured.extend(capture_storage);
            captured
        });
        let env = capture_env.as_ref().unwrap_or(env);
        let mut closure_sig = self.prepare_closure_signature_context_with_param_hints(
            params,
            variadic,
            variadic_by_ref,
            variadic_type,
            captures,
            expr.span,
            env,
            param_hints,
        )?;
        let mut closure_ref_params: Vec<String> = params
            .iter()
            .filter(|(_, _, _, is_ref)| *is_ref)
            .map(|(name, _, _, _)| name.clone())
            .collect();
        if variadic_by_ref {
            if let Some(name) = variadic {
                closure_ref_params.push(name.clone());
            }
        }
        closure_ref_params.extend(capture_refs.iter().cloned());
        let ref_assign_captures: Vec<String> = capture_refs.iter()
            .filter(|capture| self.ref_assign_aliased_locals.contains(*capture))
            .cloned().collect();
        // A `use (&$x)` capture aliases the ENCLOSING body's local: the closure can outlive
        // this statement and write through the reference, so `$x` is aliased there from here
        // on. Recorded before entering the closure scope, which saves and restores the
        // enclosing set.
        for capture in capture_refs {
            // A local bound to a `?int &$v` parameter holds the caller-side tagged cell, which is
            // the 16-byte nullable-integer pair. A by-reference capture needs one boxed `Mixed`
            // cell the closure can write any value through, and widening the tagged slot in place
            // would reinterpret the words the callee already wrote. PHP rebinds the variable; a
            // native frame would have to move it, so the capture is refused instead.
            if self.tagged_reference_locals.contains(capture) {
                return Err(CompileError::new(
                    expr.span,
                    &format!(
                        "Cannot capture ${capture} by reference after it was bound to a `?int &$v` \
                         parameter: the variable holds that nullable-integer cell, while a \
                         by-reference capture needs a boxed cell. Capture a separate variable"
                    ),
                ));
            }
            self.pending_ref_capture_invalidations.insert(capture.clone());
            self.ref_aliased_locals.insert(capture.clone());
            self.by_ref_captured_locals.insert(capture.clone());
            self.non_builtin_ref_aliased_locals.insert(capture.clone());
            if expr.span.identifies_a_node() {
                self.array_push_capture_sites.entry(capture.clone())
                    .or_default().insert(expr.span);
            }
        }
        // Every closure parameter is bound unconditionally on entry, so all of them are
        // recorded at binding depth 0. A `use ($x)` CAPTURE is deliberately absent: it is
        // seeded into the body's environment from the enclosing frame, and a missing entry
        // means "not bound here", which is not kill/retype eligible.
        let closure_param_names: Vec<String> = params
            .iter()
            .map(|(name, _, _, _)| name.clone())
            .chain(variadic.iter().map(|name| (*name).clone()))
            .collect();
        // Inside a closure body, `$this` is permitted even with no enclosing
        // class method: the closure may be bound to an object later. Track the
        // nesting so `infer_this_type` can allow it (as a runtime-dispatched
        // receiver) rather than rejecting it.
        self.closure_depth += 1;
        let prev_by_ref_return = self.current_by_ref_return;
        self.current_by_ref_return =
            matches!(&expr.kind, ExprKind::Closure { by_ref_return: true, .. });
        let prev_return_declares_callable = std::mem::replace(
            &mut self.current_return_declares_callable,
            matches!(&expr.kind, ExprKind::Closure { return_type: Some(declared), .. }
                if crate::types::checker::type_expr_declares_callable(declared)),
        );
        let previous_loop_storage_scope = self.current_loop_storage_scope.clone();
        let loop_storage_scope = crate::types::nested_loop_storage_scope(
            &previous_loop_storage_scope,
            expr.span,
        );
        self.clear_loop_storage_scope(&loop_storage_scope);
        self.begin_promotable_walk(&loop_storage_scope);
        self.current_loop_storage_scope = loop_storage_scope;
        // The storage this closure's frame ALREADY holds on entry: its by-VALUE captures, each
        // with the type it arrives with, read from the ENCLOSING environment. Deliberately not
        // `closure_sig.env`, which `prepare_closure_signature_context_with_param_hints` builds by
        // cloning the whole enclosing scope — keying on that made every enclosing local look
        // pre-bound, and silenced a FRESH closure local whose name merely collided with one.
        // Parameters use the resolved closure environment, where their own hints override any
        // same-named outer variable. Their entry contracts can request an owning recreation slot.
        let mut pre_bound_own_storage: crate::types::checker::PreBoundLocals = captures.iter()
            .filter_map(|name| env.get(name).map(|ty| {
                let (contract, runtime) = capture_contracts.get(name).cloned().unwrap_or_else(|| (ty.clone(), false));
                (name.clone(), crate::types::checker::PreBoundLocal::capture(ty, contract, runtime))
            })).collect();
        pre_bound_own_storage.extend(params.iter().map(|(name, hint, ..)| (name, hint.is_some()))
            .chain(variadic.iter().map(|name| (name, true))).filter_map(|(name, declared)|
                closure_sig.env.get(name).map(|ty|
                    (name.clone(), crate::types::checker::PreBoundLocal::parameter(ty, declared)))));
        let return_facts = crate::optimize::ReturnBoundaryFacts::new(return_type.as_ref(),
            params.iter().map(|(name, hint, ..)| (name.as_str(), hint.as_ref())), body);
        let body_result = crate::optimize::with_return_boundary_facts(Some(&return_facts), || self.with_local_storage_context(
            closure_ref_params,
            closure_param_names,
            pre_bound_own_storage,
            body,
            |checker| {
                checker.boxed_parameter_locals.extend(params.iter()
                    .filter(|(_, annotation, _, _)| annotation.is_none())
                    .map(|(name, _, _, _)| name.clone()));
                checker.ref_assign_aliased_locals.extend(ref_assign_captures);
                checker.seed_parameter_value_proofs(&closure_sig.env);
                for stmt in body {
                    checker.check_stmt(stmt, &mut closure_sig.env)?;
                }
                Ok(())
            },
        ));
        // The enclosing body's walk repeats when this closure denies a view.
        let closure_scope = self.current_loop_storage_scope.clone();
        self.end_promotable_walk(&closure_scope);
        self.current_loop_storage_scope = previous_loop_storage_scope;
        self.current_by_ref_return = prev_by_ref_return;
        self.current_return_declares_callable = prev_return_declares_callable;
        self.closure_depth -= 1;
        body_result?;
        // A `use (&$cap)` capture is aliased, so a body write is observable outside. Record
        // every capture whose type the body widened so the enclosing scope can adopt it —
        // including for an INLINE closure argument (passed straight to a call, never bound
        // to a local, so there is no assignment to drain it from). Only a widening is
        // recorded: an outer `Array(Never)` (an empty array) or unset/`Void` binding
        // replaced by an array shape the body produced. Drained at the next statement.
        for cap in capture_refs {
            let Some(widened) = closure_sig.env.get(cap).cloned() else {
                continue;
            };
            if !matches!(
                widened,
                PhpType::Array(_) | PhpType::AssocArray { .. }
            ) {
                continue;
            }
            let is_widening = match env.get(cap) {
                Some(PhpType::Array(inner)) => **inner == PhpType::Never,
                Some(PhpType::Void) | None => true,
                _ => false,
            };
            if is_widening {
                self.byref_capture_writeback.insert(cap.clone(), widened);
            }
        }
        self.resolve_closure_return_type(body, return_type, expr.span, &closure_sig.env)?;
        Ok(PhpType::Callable)
    }

    /// Infers the return type of a variable callable call: `$var(...)`.
    ///
    /// Looks up the variable's type in `env`, validates it is `PhpType::Callable`
    /// or an invokable object, then dispatches to signature specialization and
    /// `check_known_callable_call`. Falls back to the closure return type or
    /// `PhpType::Mixed` if the callable signature is unknown.
    pub(crate) fn infer_closure_call_type(
        &mut self,
        var: &str,
        args: &[Expr],
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        let var_ty = env.get(var).cloned().ok_or_else(|| {
            CompileError::new(expr.span, &format!("Undefined variable: ${}", var))
        })?;
        self.require_mixed_callable_type(&var_ty, expr.span)?;
        if !var_ty.is_callable_like() {
            if matches!(var_ty.codegen_repr(), PhpType::Str | PhpType::Mixed) {
                // A boxed array read can carry any runtime callable shape.
                // The callee is only known at runtime, but PHP rejects
                // unpacking after named arguments while compiling the call.
                self.require_valid_unresolved_call_argument_order(args, &format!("callable ${}", var))?;
                self.record_unresolved_callee_argument_aliases(args, env);
                for arg in args {
                    self.infer_descriptor_call_arg_type(arg, env)?;
                }
                // The callee is resolved at runtime, so `clone` is reachable through this
                // variable and the destination object is not knowable here. An override that
                // this call can carry has to find runtime-shaped property storage waiting
                // for it, exactly like a `clone($object, [...])` whose object type is boxed.
                crate::types::checker::clone_override_storage::record_runtime_callable_clone_override_destination(
                    self, args,
                );
                return Ok(PhpType::Mixed);
            }
            if let Some(target) = self.callable_array_targets.get(var).cloned() {
                return self.infer_callable_array_target_call(&target, args, expr, env);
            }
            if Self::is_runtime_callable_array_type(&var_ty) {
                return self.infer_runtime_callable_array_call(args, env);
            }
            if let Some(class_name) = self.invokable_class_for_type(&var_ty) {
                if self
                    .classes
                    .get(&class_name)
                    .is_some_and(|class_info| class_info.methods.contains_key("__invoke"))
                {
                    return self.infer_method_call_on_class_type(
                        &class_name,
                        "__invoke",
                        args,
                        expr,
                        env,
                    );
                }
            }
            return Err(CompileError::new(
                expr.span,
                &format!("Cannot call ${} — not a callable (got {})", var, var_ty),
            ));
        }
        if let Some(sig) = self.callable_sigs.get(var).cloned() {
            if let Some(target) = self.first_class_callable_targets.get(var).cloned() {
                if let Some(ret_ty) =
                    self.infer_contextual_first_class_builtin_call(&target, args, expr.span, env)?
                {
                    return Ok(ret_ty);
                }
                let descriptor_args = self.callable_param_names.contains(var)
                    || self.first_class_callable_args_need_descriptor_binder(&target, args, env)?;
                let specialized_sig = if descriptor_args {
                    self.specialize_first_class_callable_target_for_descriptor_call(
                        &target, args, expr.span, env,
                    )?
                } else {
                    self.specialize_first_class_callable_target(&target, args, expr.span, env)?
                };
                self.callable_sigs
                    .insert(var.to_string(), specialized_sig.clone());
                self.closure_return_types
                    .insert(var.to_string(), specialized_sig.return_type.clone());
                // A captured prelude adapter (`$f = setlocale(...)`) keeps its contract types
                // under the calling file's `strict_types`, exactly like a direct call.
                let strict_sig =
                    self.first_class_prelude_strict_adapter_signature(&target, &specialized_sig);
                let validation_sig = strict_sig.as_ref().unwrap_or(&specialized_sig);
                if descriptor_args {
                    return self.check_known_callable_call_allowing_by_ref_spread(
                        validation_sig,
                        args,
                        expr.span,
                        env,
                        &format!("callable ${}", var),
                    );
                }
                return self.check_known_callable_call(
                    validation_sig,
                    args,
                    expr.span,
                    env,
                    &format!("callable ${}", var),
                );
            }
            let specialized_sig = self.specialize_callable_var_sig_from_args(
                var,
                sig,
                args,
                expr.span,
                env,
                &format!("callable ${}", var),
            )?;
            if self.callable_param_names.contains(var)
                || self.callable_local_requires_descriptor_binder(var)
            {
                return self.check_known_callable_call_allowing_by_ref_spread(
                    &specialized_sig,
                    args,
                    expr.span,
                    env,
                    &format!("callable ${}", var),
                );
            }
            return self.check_known_callable_call(
                &specialized_sig,
                args,
                expr.span,
                env,
                &format!("callable ${}", var),
            );
        }
        // No signature is known for this callable, so the planner never runs;
        // still apply PHP's syntactic unpack-after-named rule.
        self.require_valid_unresolved_call_argument_order(args, &format!("callable ${}", var))?;
        self.record_unresolved_callee_argument_aliases(args, env);
        for arg in args {
            self.infer_descriptor_call_arg_type(arg, env)?;
        }
        Ok(self
            .closure_return_types
            .get(var)
            .cloned()
            .unwrap_or(PhpType::Mixed))
    }

    /// Mirrors closure-call lowering when an instance FCC spread needs descriptor binding.
    fn first_class_callable_args_need_descriptor_binder(
        &mut self,
        target: &CallableTarget,
        args: &[Expr],
        env: &TypeEnv,
    ) -> Result<bool, CompileError> {
        if !matches!(target, CallableTarget::Method { .. }) {
            return Ok(false);
        }
        for arg in args {
            let ExprKind::Spread(source) = &arg.kind else {
                continue;
            };
            if matches!(source.kind, ExprKind::ArrayLiteralAssoc(_)) {
                continue;
            }
            if !matches!(self.infer_type(source, env)?.codegen_repr(), PhpType::Array(_)) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Mirrors closure lowering when captured storage cannot be rematerialized directly.
    fn callable_local_requires_descriptor_binder(&self, var: &str) -> bool {
        let Some(captures) = self.callable_captures.get(var) else {
            return true;
        };
        captures.iter().any(|(_, _, captured_from_cell)| *captured_from_cell)
    }

    /// Mirrors the lowerer's direct-call classification for callable expressions with a known
    /// signature. Assignment expressions lower their RHS target directly; closure captures use
    /// the storage kind observed when the closure value itself is created.
    fn expr_callable_requires_descriptor_binder(&self, callee: &Expr) -> bool {
        match &callee.kind {
            ExprKind::Closure {
                captures,
                capture_refs,
                ..
            } => {
                !capture_refs.is_empty()
                    || captures
                        .iter()
                        .any(|name| self.ref_aliased_locals.contains(name))
            }
            ExprKind::FirstClassCallable(target) => {
                matches!(target, CallableTarget::Method { .. })
            }
            ExprKind::Assignment { value, .. } => {
                self.expr_callable_requires_descriptor_binder(value)
            }
            _ => true,
        }
    }

    /// Infers the return type of an arbitrary expression callable call: `expr(...)`.
    ///
    /// Handles variable callables, first-class callables, closures, and
    /// invokable objects. Complex callees (closures with captures, captured
    /// callables) may require a runtime capture and are rejected if unsupported.
    /// Returns the specialized return type, possibly wrapped in a nullable union.
    pub(crate) fn infer_expr_call_type(
        &mut self,
        callee: &Expr,
        args: &[Expr],
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        if let Some(ret_ty) = self.infer_callable_array_expr_call(callee, args, expr, env)? {
            return Ok(ret_ty);
        }
        let callee_ty = self.infer_type(callee, env)?;
        self.require_mixed_callable_type(&self.mixed_selection_receiver_view(callee, &callee_ty), expr.span)?;
        if matches!(callee_ty.codegen_repr(), PhpType::Str | PhpType::Mixed) {
            // String and boxed callables resolve at runtime; PHP still rejects unpacking
            // after named arguments while compiling the call expression.
            let callee_desc = match &callee.kind {
                ExprKind::Variable(var_name) => format!("callable ${}", var_name),
                _ => "callable expression".to_string(),
            };
            self.require_valid_unresolved_call_argument_order(args, &callee_desc)?;
            self.record_unresolved_callee_argument_aliases(args, env);
            for arg in args {
                self.infer_descriptor_call_arg_type(arg, env)?;
            }
            return Ok(PhpType::Mixed);
        }
        if is_two_slot_runtime_callable_array_literal(callee)
            && Self::is_runtime_callable_array_type(&callee_ty)
        {
            return self.infer_runtime_callable_array_call(args, env);
        }
        if let ExprKind::Variable(var_name) = &callee.kind {
            if let Some(target) = self.callable_array_targets.get(var_name).cloned() {
                return self.infer_callable_array_target_call(&target, args, expr, env);
            }
            if Self::is_runtime_callable_array_type(&callee_ty) {
                return self.infer_runtime_callable_array_call(args, env);
            }
        }
        if let Some(class_name) = self.invokable_class_for_type(&callee_ty) {
            if self
                .classes
                .get(&class_name)
                .is_some_and(|class_info| class_info.methods.contains_key("__invoke"))
            {
                return self.infer_method_call_on_class_type(
                    &class_name,
                    "__invoke",
                    args,
                    expr,
                    env,
                );
            }
        }
        let nullable_callable =
            Self::is_nullable_callable_from_nullsafe_chain(callee, &callee_ty);
        if !callee_ty.is_callable_like() && !nullable_callable {
            return Err(CompileError::new(
                expr.span,
                &format!(
                    "Cannot call expression — not a callable (got {})",
                    callee_ty
                ),
            ));
        }
        match &callee.kind {
            ExprKind::Variable(var_name) => {
                if let Some(sig) = self.callable_sigs.get(var_name).cloned() {
                    if let Some(target) = self.first_class_callable_targets.get(var_name).cloned() {
                        if let Some(ret_ty) = self.infer_contextual_first_class_builtin_call(
                            &target, args, expr.span, env,
                        )? {
                            return Ok(self.nullable_callable_result(ret_ty, nullable_callable));
                        }
                        let descriptor_args = self.callable_param_names.contains(var_name)
                            || self.first_class_callable_args_need_descriptor_binder(
                                &target, args, env,
                            )?;
                        let specialized_sig = if descriptor_args {
                            self.specialize_first_class_callable_target_for_descriptor_call(
                                &target, args, expr.span, env,
                            )?
                        } else {
                            self.specialize_first_class_callable_target(
                                &target, args, expr.span, env,
                            )?
                        };
                        self.callable_sigs
                            .insert(var_name.clone(), specialized_sig.clone());
                        self.closure_return_types
                            .insert(var_name.clone(), specialized_sig.return_type.clone());
                        let strict_sig = self
                            .first_class_prelude_strict_adapter_signature(&target, &specialized_sig);
                        let validation_sig = strict_sig.as_ref().unwrap_or(&specialized_sig);
                        let ret_ty = if descriptor_args {
                            self.check_known_callable_call_allowing_by_ref_spread(
                                validation_sig,
                                args,
                                expr.span,
                                env,
                                &format!("callable ${}", var_name),
                            )?
                        } else {
                            self.check_known_callable_call(
                                validation_sig,
                                args,
                                expr.span,
                                env,
                                &format!("callable ${}", var_name),
                            )?
                        };
                        return Ok(self.nullable_callable_result(ret_ty, nullable_callable));
                    }
                    let specialized_sig = self.specialize_callable_var_sig_from_args(
                        var_name,
                        sig,
                        args,
                        expr.span,
                        env,
                        &format!("callable ${}", var_name),
                    )?;
                    let ret_ty = if self.callable_param_names.contains(var_name)
                        || self.callable_local_requires_descriptor_binder(var_name)
                    {
                        self.check_known_callable_call_allowing_by_ref_spread(
                            &specialized_sig,
                            args,
                            expr.span,
                            env,
                            &format!("callable ${}", var_name),
                        )?
                    } else {
                        self.check_known_callable_call(
                            &specialized_sig,
                            args,
                            expr.span,
                            env,
                            &format!("callable ${}", var_name),
                        )?
                    };
                    return Ok(self.nullable_callable_result(ret_ty, nullable_callable));
                }
            }
            ExprKind::FirstClassCallable(target) => {
                if let Some(ret_ty) =
                    self.infer_contextual_first_class_builtin_call(target, args, expr.span, env)?
                {
                    return Ok(self.nullable_callable_result(ret_ty, nullable_callable));
                }
                let descriptor_dispatch = matches!(target, CallableTarget::Method { .. });
                let sig = if descriptor_dispatch {
                    self.specialize_first_class_callable_target_for_descriptor_call(
                        target, args, expr.span, env,
                    )?
                } else {
                    self.specialize_first_class_callable_target(target, args, expr.span, env)?
                };
                let strict_sig = self.first_class_prelude_strict_adapter_signature(target, &sig);
                let sig = strict_sig.unwrap_or(sig);
                let ret_ty = if descriptor_dispatch {
                    self.check_known_callable_call_allowing_by_ref_spread(
                        &sig,
                        args,
                        expr.span,
                        env,
                        "first-class callable",
                    )?
                } else {
                    self.check_known_callable_call(
                        &sig,
                        args,
                        expr.span,
                        env,
                        "first-class callable",
                    )?
                };
                return Ok(self.nullable_callable_result(ret_ty, nullable_callable));
            }
            _ => {}
        }
        if let Some(sig) = self.resolve_expr_callable_sig(callee, env)? {
            let descriptor_dispatch = self.expr_callable_requires_descriptor_binder(callee);
            let ret_ty = if descriptor_dispatch {
                self.check_known_callable_call_allowing_by_ref_spread(
                    &sig,
                    args,
                    expr.span,
                    env,
                    "callable expression",
                )?
            } else {
                self.check_known_callable_call(
                    &sig,
                    args,
                    expr.span,
                    env,
                    "callable expression",
                )?
            };
            return Ok(self.nullable_callable_result(ret_ty, nullable_callable));
        }
        // Everything below this point failed to produce a signature: the return type may still be
        // recoverable from a recorded closure shape, but the PARAMETER binding modes are not.
        self.require_valid_unresolved_call_argument_order(args, "callable expression")?;
        self.record_unresolved_callee_argument_aliases(args, env);
        for arg in args {
            self.infer_descriptor_call_arg_type(arg, env)?;
        }
        // Try to determine return type from closure signature
        match &callee.kind {
            ExprKind::Variable(var_name) => {
                if let Some(ret_ty) = self.closure_return_types.get(var_name) {
                    return Ok(self.nullable_callable_result(ret_ty.clone(), nullable_callable));
                }
            }
            ExprKind::ArrayAccess { array, .. } => {
                if let ExprKind::Variable(arr_name) = &array.kind {
                    if let Some(ret_ty) = self.closure_return_types.get(arr_name) {
                        return Ok(self.nullable_callable_result(ret_ty.clone(), nullable_callable));
                    }
                }
            }
            ExprKind::Closure { body, .. } => {
                let ret_ty = infer_return_type_syntactic(body, self.semantic_profile);
                return Ok(self.nullable_callable_result(ret_ty, nullable_callable));
            }
            _ => {}
        }
        Ok(self.nullable_callable_result(PhpType::Mixed, nullable_callable)) // fallback for unknown callables
    }

    /// Infers a runtime-selected callable-array call by checking argument expressions only.
    ///
    /// The `[$receiver, "method"]` pair is picked at runtime, so no signature — and no parameter
    /// binding mode — is available: every argument is recorded as reference-aliased.
    fn infer_runtime_callable_array_call(
        &mut self,
        args: &[Expr],
        env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        self.require_valid_unresolved_call_argument_order(args, "callable array")?;
        self.record_unresolved_callee_argument_aliases(args, env);
        for arg in args {
            self.infer_descriptor_call_arg_type(arg, env)?;
        }
        Ok(PhpType::Mixed)
    }

    /// Returns true when an array type can represent a callable array selected at runtime.
    fn is_runtime_callable_array_type(ty: &PhpType) -> bool {
        match ty.codegen_repr() {
            PhpType::Array(elem_ty) => matches!(elem_ty.codegen_repr(), PhpType::Mixed | PhpType::Str),
            _ => false,
        }
    }

    /// Infers a direct call through a PHP callable-array literal.
    fn infer_callable_array_expr_call(
        &mut self,
        callee: &Expr,
        args: &[Expr],
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<Option<PhpType>, CompileError> {
        let Some((receiver, method)) = callable_array_parts(callee) else {
            return Ok(None);
        };
        if let Some(receiver) = self.static_callable_array_receiver(receiver, callee.span)? {
            return self
                .infer_static_method_call_type_allowing_by_ref_spread(
                    &receiver,
                    method,
                    args,
                    expr,
                    env,
                )
                .map(Some);
        }
        let receiver_ty = self.infer_type(receiver, env)?;
        let Some(class_name) = self.invokable_class_for_type(&receiver_ty) else {
            return Ok(None);
        };
        self.infer_method_call_on_class_type_allowing_by_ref_spread(
            &class_name,
            method,
            args,
            expr,
            env,
        )
        .map(Some)
    }

    /// Infers a direct call through a stored PHP callable-array target.
    ///
    /// Callable arrays carry their static target metadata separately from their
    /// array value. Direct invocation validates the same method/static-method
    /// signature that the descriptor invoker will apply at runtime, while
    /// allowing spread by-reference decisions to stay behind descriptor metadata.
    fn infer_callable_array_target_call(
        &mut self,
        target: &CallableTarget,
        args: &[Expr],
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        // Calling THROUGH a callable-array value is a descriptor invocation, so the callee's
        // variadic collector has to be on the descriptor container before any signature below is
        // read: this call site may deliver named arguments, which the invoker's tail collector
        // hands over as hash entries.
        self.promote_descriptor_variadic_container_for_callable_target(target, env)?;
        match target {
            CallableTarget::Method { object, method } => {
                let receiver_ty = self.infer_type(object, env)?;
                let Some(class_name) = self.invokable_class_for_type(&receiver_ty) else {
                    return Err(CompileError::new(
                        expr.span,
                        "callable array receiver must be an object",
                    ));
                };
                self.infer_method_call_on_class_type_allowing_by_ref_spread(
                    &class_name,
                    method,
                    args,
                    expr,
                    env,
                )
            }
            CallableTarget::StaticMethod { receiver, method } => {
                self.infer_static_method_call_type_allowing_by_ref_spread(
                    receiver,
                    method,
                    args,
                    expr,
                    env,
                )
            }
            CallableTarget::Function(name) => {
                self.check_function_call(name.as_str(), args, expr.span, env)
            }
        }
    }

    /// Type-checks first-class builtin invocations that need builtin-specific argument context.
    pub(crate) fn infer_contextual_first_class_builtin_call(
        &mut self,
        target: &CallableTarget,
        args: &[Expr],
        span: Span,
        env: &TypeEnv,
    ) -> Result<Option<PhpType>, CompileError> {
        let CallableTarget::Function(name) = target else {
            return Ok(None);
        };
        let builtin = php_symbol_key(name.as_str());
        if crate::name_resolver::is_builtin_function(name.as_str()) && builtin == "clone" {
            // Clone's callable signature owns normal argument validation, while this side channel
            // records the property destination its dedicated lowering needs.
            crate::types::checker::clone_override_storage::record_callable_clone_override_destination(
                self, args, env,
            )?;
            return Ok(None);
        }
        if builtin == "preg_replace_callback" {
            return crate::types::checker::builtins::check_preg_replace_callback_first_class_call(
                self, args, span, env,
            )
            .map(Some);
        }
        // An EXTERN function shadowing a builtin name is resolved as an extern call by lowering,
        // which never reads this map; answering from the registry would only make the checker
        // disagree with the call that is actually emitted.
        if self.canonical_extern_function_name_folded(name.as_str()).is_some()
            || crate::builtins::registry::lookup(name.as_str()).is_none()
        {
            return Ok(None);
        }
        // Ask the builtin contract at this first-class call site so argument-dependent results
        // such as array_slice preserve their checked storage layout.
        let result = match self.check_builtin_callable(name.as_str(), args, span, env) {
            Ok(Some(result)) => result,
            Ok(None) => return Ok(None),
            // An argument the backend needs as a compile-time literal (a `preserve_keys` flag,
            // a constant name) is needed by every lowering of this callee: the direct call
            // refuses it in codegen and the callable wrapper drops or misreads it. Report it
            // here, with the diagnostic the direct call already gives.
            // A semantic guarantee applies to the operation through every call spelling.
            Err(error) if error.kind == CompileErrorKind::AotLiteralRequired
                || matches!(error.kind, CompileErrorKind::SemanticViolation(_)) => {
                return Err(error);
            }
            // Any other rejection is the direct call's own view of its arguments, which can be
            // narrower than the callable ABI: `$f = array_reverse(...); $f($mixed)` compiles and
            // runs although `array_reverse($mixed)` is refused. The generic path decides.
            Err(_) => return Ok(None),
        };
        self.first_class_builtin_call_types.insert(span, result.clone());
        Ok(Some(result))
    }

    /// Resolves a callable-array receiver expression to a static class receiver.
    pub(crate) fn static_callable_array_receiver(
        &self,
        receiver: &Expr,
        span: Span,
    ) -> Result<Option<StaticReceiver>, CompileError> {
        let class_name = match &receiver.kind {
            ExprKind::StringLiteral(class_name) => self
                .resolve_callable_array_class_name(class_name)
                .map(str::to_string),
            ExprKind::ClassConstant { receiver } => Some(
                self.resolve_callable_array_static_receiver_class(receiver, span)?,
            ),
            _ => None,
        };
        Ok(class_name.map(|class_name| StaticReceiver::Named(Name::from(class_name))))
    }

    /// Resolves a static callable-array receiver to a concrete class name.
    fn resolve_callable_array_static_receiver_class(
        &self,
        receiver: &StaticReceiver,
        span: Span,
    ) -> Result<String, CompileError> {
        // A receiver written `Box<int>::of()` names `Box` until instantiation renames
        // it, and this pass can run on a generic function's template body — which is
        // walked and then stripped, never instantiated.
        let receiver = &receiver.written_class_receiver();
        match receiver {
            // A generic receiver is instantiated into an ordinary named one before type checking;
            // a template has no class to reach through.
            StaticReceiver::Generic(_) => unreachable!(
                "StaticReceiver::Generic must be instantiated by generics::classes"
            ),
            StaticReceiver::Dynamic(_) => Err(CompileError::new(
                span,
                "Dynamic class access is not supported for a callable array",
            )),
            StaticReceiver::Named(name) => self
                .resolve_callable_array_class_name(name.as_str())
                .map(str::to_string)
                .ok_or_else(|| CompileError::new(span, &format!("Undefined class: {}", name))),
            StaticReceiver::Self_ | StaticReceiver::Static => self.current_class.clone().ok_or_else(
                || CompileError::new(span, "Cannot use self::class outside a class context"),
            ),
            StaticReceiver::Parent => {
                let current_class = self.current_class.as_ref().ok_or_else(|| {
                    CompileError::new(span, "Cannot use parent::class outside a class context")
                })?;
                self.classes
                    .get(current_class)
                    .and_then(|class_info| class_info.parent.clone())
                    .ok_or_else(|| {
                        CompileError::new(
                            span,
                            &format!("Class '{}' has no parent class", current_class),
                        )
                    })
            }
        }
    }

    /// Resolves a class name case-insensitively against declared classes.
    fn resolve_callable_array_class_name<'a>(&'a self, class_name: &str) -> Option<&'a str> {
        let class_key = php_symbol_key(class_name.trim_start_matches('\\'));
        self.classes
            .keys()
            .find(|existing| php_symbol_key(existing) == class_key)
            .map(String::as_str)
    }

    /// Returns the class name if `ty` is an invokable object or a single-member
    /// object union; otherwise returns `None`.
    ///
    /// Used to detect `__invoke` on class-type values during callable inference.
    pub(crate) fn invokable_class_for_type(&self, ty: &PhpType) -> Option<String> {
        match ty {
            PhpType::Object(class_name) => Some(class_name.clone()),
            PhpType::Union(members) => {
                let mut class_name = None;
                for member in members {
                    match member {
                        PhpType::Void => {}
                        PhpType::Object(candidate) => {
                            if class_name
                                .as_ref()
                                .is_some_and(|existing: &String| existing != candidate)
                            {
                                return None;
                            }
                            class_name = Some(candidate.clone());
                        }
                        _ => return None,
                    }
                }
                class_name
            }
            _ => None,
        }
    }

    /// Wraps `ret_ty` in a nullable union if the callable result is nullable
    /// (e.g., from a nullsafe chain). Otherwise returns `ret_ty` unchanged.
    fn nullable_callable_result(&self, ret_ty: PhpType, nullable_callable: bool) -> PhpType {
        if nullable_callable {
            self.normalize_union_type(vec![ret_ty, PhpType::Void])
        } else {
            ret_ty
        }
    }

    /// Returns `true` if the callee expression would require a runtime capture
    /// to be passed to `__rt_call` because the callable cannot be materialized
    /// as a direct symbol address (e.g., closures with captures, captured callables).
    pub(crate) fn expr_call_complex_callee_needs_runtime_capture(&self, callee: &Expr) -> bool {
        match &callee.kind {
            ExprKind::Closure { .. } | ExprKind::FirstClassCallable(_) | ExprKind::Variable(_) => {
                false
            }
            ExprKind::Assignment { value, .. } => self.expr_produces_captured_callable(value),
            ExprKind::Ternary {
                then_expr,
                else_expr,
                ..
            } => {
                self.expr_produces_captured_callable(then_expr)
                    || self.expr_produces_captured_callable(else_expr)
            }
            ExprKind::ShortTernary { value, default }
            | ExprKind::NullCoalesce { value, default } => {
                self.expr_produces_captured_callable(value)
                    || self.expr_produces_captured_callable(default)
            }
            _ => false,
        }
    }

    /// Returns `true` if `expr` evaluates to a callable that needs a runtime
    /// capture (closure with captures, first-class callable with method/receiver,
    /// variable with capture refs).
    fn expr_produces_captured_callable(&self, expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Closure { captures, .. } => !captures.is_empty(),
            ExprKind::FirstClassCallable(target) => {
                Self::first_class_callable_target_needs_runtime_capture(target)
            }
            ExprKind::Variable(var_name) => {
                self.callable_captures
                    .get(var_name)
                    .is_some_and(|captures| !captures.is_empty())
                    || self
                        .first_class_callable_targets
                        .get(var_name)
                        .is_some_and(Self::first_class_callable_target_needs_runtime_capture)
            }
            ExprKind::Assignment { value, .. } => self.expr_produces_captured_callable(value),
            ExprKind::Ternary {
                then_expr,
                else_expr,
                ..
            } => {
                self.expr_produces_captured_callable(then_expr)
                    || self.expr_produces_captured_callable(else_expr)
            }
            ExprKind::ShortTernary { value, default }
            | ExprKind::NullCoalesce { value, default } => {
                self.expr_produces_captured_callable(value)
                    || self.expr_produces_captured_callable(default)
            }
            _ => false,
        }
    }

    /// Returns `true` if a first-class callable target requires a runtime capture
    /// (instance method or static method with static receiver).
    fn first_class_callable_target_needs_runtime_capture(target: &CallableTarget) -> bool {
        matches!(
            target,
            CallableTarget::Method { .. }
                | CallableTarget::StaticMethod {
                    receiver: StaticReceiver::Static,
                    ..
                }
        )
    }

    /// Type-checks the PHP 8.5 pipe operator: `value |> callable`.
    ///
    /// Semantics: `callable` must evaluate to a callable, and the result is
    /// computed by invoking it with `value` as its only positional argument.
    /// By-reference parameters on the callable are rejected per the RFC.
    pub(crate) fn infer_pipe_type(
        &mut self,
        value: &Expr,
        callable: &Expr,
        expr: &Expr,
        env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        // Evaluate the LHS — any type is acceptable as the piped value.
        let _value_ty = self.infer_type(value, env)?;

        // The RHS must be a callable.
        let callable_ty = self.infer_type(callable, env)?;
        if !callable_ty.is_callable_like() {
            return Err(CompileError::new(
                expr.span,
                &format!(
                    "Pipe operator right-hand side must be a callable, got {}",
                    callable_ty
                ),
            ));
        }

        // Synthesize the equivalent call: `callable(value)`.
        let synth_args = vec![value.clone()];

        // Resolve the callable's signature using the same dispatch as ExprCall.
        match &callable.kind {
            ExprKind::Variable(var_name) => {
                if let Some(sig) = self.callable_sigs.get(var_name).cloned() {
                    if let Some(target) = self
                        .first_class_callable_targets
                        .get(var_name)
                        .cloned()
                    {
                        let specialized_sig = self.specialize_first_class_callable_target(
                            &target,
                            &synth_args,
                            expr.span,
                            env,
                        )?;
                        return self.check_pipe_known_callable_call(
                            &specialized_sig,
                            &synth_args,
                            expr.span,
                            env,
                            &format!("pipe target ${}", var_name),
                        );
                    }
                    return self.check_pipe_known_callable_call(
                        &sig,
                        &synth_args,
                        expr.span,
                        env,
                        &format!("pipe target ${}", var_name),
                    );
                }
            }
            ExprKind::FirstClassCallable(target) => {
                let sig = self.specialize_first_class_callable_target(
                    target,
                    &synth_args,
                    expr.span,
                    env,
                )?;
                return self.check_pipe_known_callable_call(
                    &sig,
                    &synth_args,
                    expr.span,
                    env,
                    "pipe target",
                );
            }
            ExprKind::Closure { .. } => {
                if let Some(sig) = self.resolve_expr_callable_sig(callable, env)? {
                    return self.check_pipe_known_callable_call(
                        &sig,
                        &synth_args,
                        expr.span,
                        env,
                        "pipe target",
                    );
                }
            }
            _ => {}
        }

        // No statically-known signature — fall back to syntactic return-type inference
        // (matches the unknown-callable path in infer_expr_call_type).
        //
        // The pipe is a call, so the unknown-callee rule applies to it too: with no signature there
        // are no `ref_params` to consult, and the piped value is the one argument such a callee
        // would bind. Recording it through the shared helper keeps this in step with the ordinary
        // unresolvable-callee sites and with the branch-divergent pre-scan, whose `Pipe` arm
        // asks the same `callee_may_bind_arguments_by_ref` helper — so the two sides agree
        // exactly on the `Function(name)` class. Targets this path resolves through
        // `check_pipe_known_callable_call` (`Method`/`StaticMethod` first-class callables,
        // closures with inferred signatures) stay permissive here while the pre-scan keeps them
        // conservative; that residual asymmetry only ever withholds a mark, never a kill/retype
        // the pre-scan would have allowed. The KNOWN-signature paths above need nothing:
        // `check_pipe_known_callable_call` rejects a by-reference parameter outright per the RFC.
        self.record_unresolved_callee_argument_aliases(&synth_args, env);
        match &callable.kind {
            ExprKind::Closure { body, .. } => {
                return Ok(infer_return_type_syntactic(body, self.semantic_profile));
            }
            ExprKind::Variable(var_name) => {
                if let Some(ret_ty) = self.closure_return_types.get(var_name) {
                    return Ok(ret_ty.clone());
                }
            }
            _ => {}
        }
        Ok(PhpType::Int)
    }

    /// Validates and delegates to `check_known_callable_call` for pipe operator
    /// calls. Rejects signatures with by-reference parameters per the RFC.
    fn check_pipe_known_callable_call(
        &mut self,
        sig: &FunctionSig,
        args: &[Expr],
        span: crate::span::Span,
        env: &TypeEnv,
        callee_desc: &str,
    ) -> Result<PhpType, CompileError> {
        if sig.ref_params.iter().any(|is_ref| *is_ref) {
            return Err(CompileError::new(
                span,
                "Pipe operator does not support by-reference parameters",
            ));
        }
        self.check_known_callable_call(sig, args, span, env, callee_desc)
    }

    /// Specializes a callable variable's signature by inferring actual argument
    /// types and updating `sig.params` entries that are `PhpType::Mixed` with
    /// the inferred type. Stores the updated signature and return type in
    /// `closure_return_types` and `callable_sigs` if anything changed.
    ///
    /// A `null` argument is deliberately NOT one of those types. Unlike a function's
    /// parameters, a closure's specialization is final — it never widens to a union — so the
    /// type the first call picks is the only one every later call may use. `Void` is the one
    /// candidate no later call can ever satisfy: `$f(null); $f(5);` became
    /// *"parameter $v expects Void, got Int"* where PHP prints `nx` (issue #567).
    ///
    /// Skipping it also removes an asymmetry between two spellings of the same call. For
    /// `function ($v = null)`, `$f()` and `$f(null)` pass the same value, and the omitted form
    /// already left the parameter open for the next call to specialize. This makes the
    /// explicit form behave identically instead of closing it to null alone.
    fn specialize_callable_var_sig_from_args(
        &mut self,
        var: &str,
        mut sig: FunctionSig,
        args: &[Expr],
        span: crate::span::Span,
        env: &TypeEnv,
        callee_desc: &str,
    ) -> Result<FunctionSig, CompileError> {
        let descriptor_args = self.callable_param_names.contains(var);
        let plan = if descriptor_args {
            self.plan_descriptor_call_args(&sig, args, span, callee_desc)?
        } else {
            self.plan_named_call_args(&sig, args, span, callee_desc, env)?
        };
        let normalized_args = plan.normalized_args();
        let regular_param_count = crate::types::call_args::regular_param_count(&sig);
        let mut changed = false;
        let mut param_idx = 0usize;
        for arg in &normalized_args {
            let actual_ty = if descriptor_args {
                self.infer_descriptor_call_arg_type(arg, env)?
            } else {
                self.infer_type(arg, env)?
            };
            if matches!(arg.kind, ExprKind::Spread(_)) {
                continue;
            }
            if param_idx < regular_param_count
                && !sig
                    .declared_params
                    .get(param_idx)
                    .copied()
                    .unwrap_or(false)
                && !sig.ref_params.get(param_idx).copied().unwrap_or(false)
                && sig.params[param_idx].1 == PhpType::Mixed
                && actual_ty != PhpType::Never
                // `Void` would close the parameter to null alone; see the doc comment.
                && actual_ty != PhpType::Void
            {
                sig.params[param_idx].1 = actual_ty;
                changed = true;
            }
            param_idx += 1;
        }
        if changed {
            self.closure_return_types
                .insert(var.to_string(), sig.return_type.clone());
            self.callable_sigs.insert(var.to_string(), sig.clone());
        }
        Ok(sig)
    }

    /// Shares the nullsafe selection-chain check with by-reference receiver validation.
    pub(crate) fn reference_receiver_uses_nullsafe(receiver: &Expr) -> bool {
        expr_contains_nullsafe_member(receiver)
    }

    /// Returns `true` if `callee_ty` is a union containing both `Callable` and
    /// `Void` and the callee expression contains a nullsafe member access.
    fn is_nullable_callable_from_nullsafe_chain(callee: &Expr, callee_ty: &PhpType) -> bool {
        let PhpType::Union(members) = callee_ty else {
            return false;
        };
        members.iter().any(PhpType::is_callable_like)
            && members.iter().any(|member| *member == PhpType::Void)
            && expr_contains_nullsafe_member(callee)
    }
}

/// Returns receiver and method from a two-element PHP callable array literal.
fn callable_array_parts(callee: &Expr) -> Option<(&Expr, &str)> {
    let elems = match &callee.kind {
        ExprKind::ArrayLiteral(elems) => elems,
        _ => return None,
    };
    if elems.len() != 2 {
        return None;
    }
    let ExprKind::StringLiteral(method) = &elems[1].kind else {
        return None;
    };
    Some((&elems[0], method.as_str()))
}

/// Returns true when an expression is a two-element indexed-array literal.
fn is_two_slot_runtime_callable_array_literal(callee: &Expr) -> bool {
    matches!(&callee.kind, ExprKind::ArrayLiteral(elems) if elems.len() == 2)
}

/// Returns `true` if `expr` contains a nullsafe member access anywhere in
/// its subtree (nullsafe property, dynamic property, method call).
fn expr_contains_nullsafe_member(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::NullsafePropertyAccess { .. }
        | ExprKind::NullsafeDynamicPropertyAccess { .. }
        | ExprKind::NullsafeMethodCall { .. }
        | ExprKind::NullsafeDynamicMethodCall { .. } => true,
        ExprKind::PropertyAccess { object, .. }
        | ExprKind::DynamicPropertyAccess { object, .. }
        | ExprKind::MethodCall { object, .. } => expr_contains_nullsafe_member(object),
        ExprKind::ArrayAccess { array, .. } => expr_contains_nullsafe_member(array),
        ExprKind::ExprCall { callee, .. } => expr_contains_nullsafe_member(callee),
        _ => false,
    }
}

/// Returns `true` if `ty` is an array-like type (flat `Array` or `AssocArray`).
fn is_array_like_type(ty: &PhpType) -> bool {
    matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. })
}

/// Returns `true` if `ty` is an array-like type or the declared `array` contract, whose storage
/// shape is known only at run time.
fn is_array_operand_type(ty: &PhpType) -> bool {
    is_array_like_type(ty) || ty.is_php_array()
}

/// Returns `true` if `ty` is a valid operand type for numeric binary operators
/// (addition, subtraction, multiplication, division, modulo, comparison, spaceship).
/// Numeric operands include `Int`, `Float`, `Bool`, `Void`, `Mixed`, or a union
/// with mixed integer dispatch behavior.
fn is_numeric_operand_type(checker: &Checker, ty: &PhpType) -> bool {
    matches!(
        ty,
        PhpType::Int
            | PhpType::Float
            | PhpType::Bool
            | PhpType::False
            | PhpType::Void
            | PhpType::Mixed
    ) || checker.is_union_with_mixed_numeric_dispatch(ty)
}

/// Returns `true` when an ordering comparison (`<`, `<=`, `>`, `>=`, `<=>`) of `lt` and `rt`
/// takes the string leg: two strings, or a string beside a `mixed` value, whose run-time
/// kind `__rt_php_compare` resolves as it does for `mixed` beside a number. A string beside a
/// concrete number stays a type error.
fn orders_as_strings(lt: &PhpType, rt: &PhpType) -> bool {
    matches!(
        (lt, rt),
        (PhpType::Str, PhpType::Str) | (PhpType::Str, PhpType::Mixed) | (PhpType::Mixed, PhpType::Str)
    )
}

/// Returns `true` if `ty` is a valid operand type for arithmetic operators (`+ - * / % **`).
///
/// This is the numeric-operand set plus `PhpType::Str`: PHP 8 coerces numeric and
/// leading-numeric strings in arithmetic. Relational comparison and the spaceship operator
/// also accept two strings with PHP's numeric-string or byte ordering, but mixed
/// string-versus-number pairs such as `"a" < 1` remain type errors.
/// A fully non-numeric string *literal* is still rejected in
/// `Checker::check_arithmetic_string_operands`.
fn is_arithmetic_operand_type(checker: &Checker, ty: &PhpType) -> bool {
    is_numeric_operand_type(checker, ty) || matches!(ty, PhpType::Str)
}

/// Keeps boxed division/modulo dispatch for numeric scalars and internal operator objects.
fn supports_dynamic_arithmetic_operand(checker: &Checker, ty: &PhpType, op: &BinOp) -> bool {
    match ty {
        PhpType::Union(members) => members.iter().all(|member| supports_dynamic_arithmetic_operand(checker, member, op)),
        PhpType::Void => true,
        PhpType::Object(_) => crate::types::object_operators::binary_plan_with_classes(
            op, ty, &PhpType::Mixed, &checker.classes,
        ).is_some(),
        _ => is_arithmetic_operand_type(checker, ty),
    }
}

/// PHP's `is_numeric_string` classification of a string literal used in arithmetic.
#[derive(Debug, Clone, Copy, PartialEq)]
enum NumericStringClass {
    /// A fully numeric string (`"123"`, `"1.5"`, `" 42 "`); PHP coerces it silently.
    Numeric,
    /// A leading-numeric string (`"12abc"`, `"  +12foo"`); PHP coerces the numeric prefix
    /// and emits `Warning: A non-numeric value encountered`.
    LeadingNumeric,
    /// A string with no numeric prefix (`"hi"`, `""`); PHP raises a `TypeError`.
    NonNumeric,
}

/// Classifies a string operand against PHP's numeric-string grammar.
///
/// The grammar itself lives in [`crate::numeric_string`], the single compile-time twin of the
/// runtime `__rt_php_num_scan` helper, so a string literal and the same value seen only at
/// runtime cannot disagree. Only the arithmetic-specific verdict is decided here: no numeric
/// prefix at all is PHP's `TypeError`, a partial run is PHP's warning, a complete run is
/// silent. `"0x1A"` therefore classifies as leading-numeric (its run is `0`) and `"INF"` as
/// non-numeric.
fn classify_numeric_string_literal(value: &str) -> NumericStringClass {
    let Some(scan) = scan_numeric_prefix(value) else {
        return NumericStringClass::NonNumeric;
    };
    if scan.is_fully_numeric() {
        NumericStringClass::Numeric
    } else {
        NumericStringClass::LeadingNumeric
    }
}

/// Returns `true` if `ty` is a concrete `DateTime`/`DateTimeImmutable` object, the family PHP orders
/// and compares by its absolute instant. Used to allow relational and spaceship operators on these
/// objects; EIR lowering then reduces each operand to its `timestamp`/`microsecond` instant key.
fn is_datetime_family_object(ty: &PhpType) -> bool {
    matches!(
        ty,
        PhpType::Object(name)
            if matches!(name.trim_start_matches('\\'), "DateTime" | "DateTimeImmutable")
    )
}

/// Returns `true` if `ty` is a valid operand type for bitwise binary operators.
/// Accepts `Int`, `Bool`, `Void`, `Mixed`, or a union with mixed integer dispatch.
fn is_integer_operand_type(checker: &Checker, ty: &PhpType) -> bool {
    matches!(
        ty,
        PhpType::Int | PhpType::Bool | PhpType::False | PhpType::Void | PhpType::Mixed
    )
        // `int|float` is what an incremented integer local carries, and `$i & $mask` on one is
        // ordinary PHP: the float side converts to int, exactly as it does for a `mixed` operand,
        // which this already accepts. `type_supports_mixed_int_dispatch` deliberately excludes
        // `Float` — integer-only dispatch is narrower — so the arithmetic union has to be named
        // here rather than admitted there, where it would widen ordering too.
        || ty.is_int_float_union()
        || checker.is_union_with_mixed_int_dispatch(ty)
        || crate::types::object_operators::supports_cast_with_classes(ty,
            elephc_builtin_contract::ObjectCast::Int, &checker.classes)
        || matches!(ty, PhpType::Union(members) if members.iter().all(|member| is_integer_operand_type(checker, member)))
}

/// Returns `true` if `ty` uses mixed numeric dispatch — i.e., the result type
/// cannot be narrowed to a single concrete numeric type at compile time.
fn uses_mixed_numeric_dispatch(ty: &PhpType) -> bool {
    matches!(ty, PhpType::Mixed | PhpType::Union(_))
}

/// Returns the exact result type for literal-only checked integer arithmetic.
fn checked_literal_int_arithmetic_type(op: &BinOp, left: &Expr, right: &Expr) -> Option<PhpType> {
    let lhs = int_literal_value(left)?;
    let rhs = int_literal_value(right)?;
    let fits = match op {
        BinOp::Add => lhs.checked_add(rhs).is_some(),
        BinOp::Sub => lhs.checked_sub(rhs).is_some(),
        BinOp::Mul => lhs.checked_mul(rhs).is_some(),
        BinOp::Pow => int_pow_result_fits(lhs, rhs),
        _ => return None,
    };
    Some(if fits { PhpType::Int } else { PhpType::Float })
}

/// Returns whether PHP's `int ** int` keeps an integer result for these literals.
///
/// Mirrors `zend_pow_function_base` (and `crate::optimize::fold::ops::try_fold_int_pow`):
/// a negative exponent is always a double, `exp == 0` and `base == 0` answer immediately,
/// and otherwise the square-and-multiply loop reports the first `i64` multiplication that
/// would overflow — the exact point where PHP promotes the result to a double.
fn int_pow_result_fits(base: i64, exponent: i64) -> bool {
    if exponent < 0 {
        return false;
    }
    if exponent == 0 || base == 0 {
        return true;
    }
    let (mut accumulated, mut factor, mut remaining) = (1i64, base, exponent);
    while remaining >= 1 {
        if remaining % 2 == 1 {
            remaining -= 1;
            match accumulated.checked_mul(factor) {
                Some(product) => accumulated = product,
                None => return false,
            }
        } else {
            remaining /= 2;
            match factor.checked_mul(factor) {
                Some(product) => factor = product,
                None => return false,
            }
        }
        if remaining == 0 {
            return true;
        }
    }
    true
}

/// Returns `true` when an integer arithmetic expression cannot overflow.
fn int_arithmetic_identity_is_always_int(op: &BinOp, left: &Expr, right: &Expr) -> bool {
    match op {
        BinOp::Add => is_zero_int_literal(left) || is_zero_int_literal(right),
        BinOp::Sub => is_zero_int_literal(right),
        BinOp::Mul => {
            is_zero_int_literal(left)
                || is_zero_int_literal(right)
                || is_one_int_literal(left)
                || is_one_int_literal(right)
        }
        _ => false,
    }
}

/// Extracts an integer literal value from a literal expression.
fn int_literal_value(expr: &Expr) -> Option<i64> {
    match &expr.kind {
        ExprKind::IntLiteral(value) => Some(*value),
        _ => None,
    }
}

/// Returns `true` for the literal integer zero.
fn is_zero_int_literal(expr: &Expr) -> bool {
    matches!(&expr.kind, ExprKind::IntLiteral(0))
}

/// Returns `true` for the literal integer one.
fn is_one_int_literal(expr: &Expr) -> bool {
    matches!(&expr.kind, ExprKind::IntLiteral(1))
}

/// Returns `true` if `expr` is an empty array literal (`[]`).
fn is_empty_indexed_array_literal(expr: &Expr) -> bool {
    matches!(&expr.kind, ExprKind::ArrayLiteral(elems) if elems.is_empty())
}

/// Requires every logical operand pair to support a kind-dependent numeric operation.
fn validate_mixed_binary_operands(checker: &Checker, op: &BinOp, left: &PhpType,
    right: &PhpType, span: crate::span::Span) -> Result<(), CompileError> {
    if *op == BinOp::Concat {
        for ty in [left, right] {
            crate::semantics::mixed::validate_use(checker.semantic_profile, checker.semantic_source_mode,
                ty, span, "concatenation", |member| matches!(member, PhpType::Resource(_))
                    || checker.valid_dynamic_property_name_type(member))?;
        }
        return Ok(());
    }
    if crate::semantics::numeric::operator(op).is_none() { return Ok(()); }
    let supports = |left: &PhpType, right: &PhpType| {
        if crate::types::object_operators::binary_plan_with_classes(op, left, right, &checker.classes).is_some() {
            return true;
        }
        if *op == BinOp::Add && is_array_like_type(left) && is_array_like_type(right) { return true; }
        if matches!(op, BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::ShiftLeft | BinOp::ShiftRight) {
            return (is_integer_operand_type(checker, left) || *left == PhpType::Float)
                && (is_integer_operand_type(checker, right) || *right == PhpType::Float);
        }
        is_arithmetic_operand_type(checker, left) && is_arithmetic_operand_type(checker, right)
    };
    crate::semantics::mixed::validate_use(checker.semantic_profile, checker.semantic_source_mode,
        left, span, "numeric operations", |left| crate::semantics::mixed::every_alternative(
            right, &mut |right| supports(left, right)))?;
    crate::semantics::mixed::validate_use(checker.semantic_profile, checker.semantic_source_mode,
        right, span, "numeric operations", |right| crate::semantics::mixed::every_alternative(
            left, &mut |left| supports(left, right)))
}
