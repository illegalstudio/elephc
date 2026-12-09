//! Purpose:
//! Dispatches expression inference for assignments, class references, closures, and side-effecting forms.
//! Feeds statement checking, function call validation, and optimizer-visible type metadata.
//!
//! Called from:
//! - `crate::types::checker::Checker::infer_type()`
//!
//! Key details:
//! - Inference must preserve PHP evaluation errors and avoid treating effectful expressions as pure type facts.

use crate::errors::CompileError;
use crate::parser::ast::{Expr, ExprKind};
use crate::span::Span;
use crate::types::{PhpType, TypeEnv};
mod assignments;
mod array_access;
mod basic;
mod buffer_merges;
mod class_refs;
mod conditional_flow;
mod conditional_operands;
pub(in crate::types::checker) use conditional_flow::{ConditionalFlow, FlowSnapshot};
pub(in crate::types::checker) mod effects;
mod eager_operands;
mod calls_objects;
mod null_coalesce;
mod stored_value_proofs;
mod static_closure;
use super::super::Checker;
use super::syntactic::null_coalesce_merge_type;
use static_closure::body_must_not_use_this;
pub(crate) use static_closure::closure_body_uses_this;
impl Checker {
    /// Infers the PHP return type of `expr` in the given `env`.
    ///
    /// This is the top-level dispatcher for expression type inference. It
    /// handles literals, variables, operators, array access, ternaries,
    /// function calls, closures, and all other expression forms. Errors are
    /// returned for type mismatches (e.g. negating a string) or undefined
    /// references. The result feeds statement checking, function call
    /// validation, and optimizer-visible type metadata.
    pub fn infer_type(&mut self, expr: &Expr, env: &TypeEnv) -> Result<PhpType, CompileError> {
        let result = self.infer_type_of_kind(expr, env);
        if !self.iterable_as_mixed_spans.is_empty()
            && matches!(result, Ok(PhpType::Iterable))
            && self.iterable_as_mixed_spans.contains(&expr.span)
        {
            return Ok(PhpType::Mixed);
        }
        match result {
            Err(error) if error.kind == crate::errors::CompileErrorKind::UnknownNamedArgument => {
                self.defer_unknown_named_argument(expr, env, error)
            }
            Err(error)
                if self.tolerating_runtime_faults_in.is_some()
                    && self.current_function.is_none()
                    && error.runtime_fault.is_some()
                    && error.span == expr.span
                    && self.tolerable_fault_spans.contains(&error.span)
                    && error.related.is_empty() =>
            {
                self.tolerate_runtime_fault(expr, env, error)
            }
            result => result,
        }
    }

    /// Defers a named argument no parameter declares to the call's run time.
    ///
    /// php raises `Error: Unknown named parameter $x` when the call RUNS, so the program loads and
    /// the error is catchable. The planner reports the refusal at the offending argument; this
    /// runs at the CALL expression that owns that argument (a nested call converts its own first),
    /// checks the argument values, and records the site lowering turns into the throw. The call's
    /// value is never observed -- the throw leaves first -- so it is typed `mixed`.
    fn defer_unknown_named_argument(
        &mut self,
        expr: &Expr,
        env: &TypeEnv,
        error: CompileError,
    ) -> Result<PhpType, CompileError> {
        let args: &[Expr] = match &expr.kind {
            ExprKind::FunctionCall { args, .. }
            | ExprKind::ClosureCall { args, .. }
            | ExprKind::ExprCall { args, .. }
            | ExprKind::MethodCall { args, .. }
            | ExprKind::NullsafeMethodCall { args, .. }
            | ExprKind::StaticMethodCall { args, .. } => args,
            _ => return Err(error),
        };
        let Some(unknown) = args.iter().find_map(|arg| match &arg.kind {
            ExprKind::NamedArg { name, .. } if arg.span == error.span => Some(name.clone()),
            _ => None,
        }) else {
            return Err(error);
        };
        for arg in args {
            let value = match &arg.kind {
                ExprKind::NamedArg { value, .. } => value.as_ref(),
                _ => arg,
            };
            self.infer_type(value, env)?;
        }
        crate::types::checker::record_throw_access_site(
            &mut self.throw_access_sites,
            self.current_loop_storage_scope.clone(),
            expr.span,
            crate::types::ThrowAccessInfo {
                span: expr.span,
                kind: crate::types::ThrowAccessKind::UnknownNamedParameter {
                    message: if error.message.ends_with("does not accept unknown named parameters") {
                        error.message.clone()
                    } else {
                        format!("Unknown named parameter ${unknown}")
                    },
                },
            },
        );
        Ok(PhpType::Mixed)
    }

    /// Records a fault `CheckOptions::tolerate_runtime_faults` lets through, and types `expr` as
    /// the node `autoload::runtime_faults` compiles it to (`runtime_faults::tolerated_form`): a
    /// by-name helper call for an instance member, a `throw` for the rest. That node is TYPED, not
    /// assumed: the helper's signature is resolved by the call as the rewritten program resolves
    /// it, and a closure among the call's arguments is checked where it now sits.
    fn tolerate_runtime_fault(
        &mut self,
        expr: &Expr,
        env: &TypeEnv,
        error: CompileError,
    ) -> Result<PhpType, CompileError> {
        let Some(form) = error
            .runtime_fault
            .as_ref()
            .and_then(|fault| crate::autoload::runtime_faults::tolerated_form(expr, fault))
        else {
            return Err(error);
        };
        let ty = self.infer_type(&form, env)?;
        let declaration = self.tolerating_runtime_faults_in.clone().unwrap_or_default();
        let error = error.within_declaration(declaration);
        if !self
            .body_tolerated_faults
            .iter()
            .any(|seen| seen.span == error.span && seen.message == error.message)
        {
            self.body_tolerated_faults.push(error);
        }
        Ok(ty)
    }

    fn infer_type_of_kind(&mut self, expr: &Expr, env: &TypeEnv) -> Result<PhpType, CompileError> {
        match &expr.kind {
            ExprKind::Runtime(_) => Err(CompileError::new(expr.span, "Runtime fragment syntax must be lowered by Magician")),
            ExprKind::Reference(inner) => {
                // `[&$x]` and `['k' => &$x]` reach here through the literal's elements.
                self.record_reference_element_local(inner);
                self.infer_type(inner, env)
            }
            ExprKind::IncludeValue { .. }
            | ExprKind::BoolLiteral(_)
            | ExprKind::Null
            | ExprKind::StringLiteral(_)
            | ExprKind::IntLiteral(_)
            | ExprKind::FloatLiteral(_)
            | ExprKind::Variable(_)
            | ExprKind::ArrayReference(_)
            | ExprKind::Negate(_)
            | ExprKind::Not(_)
            | ExprKind::ErrorSuppress(_)
            | ExprKind::Print(_)
            | ExprKind::PreIncrement(_)
            | ExprKind::PreDecrement(_)
            | ExprKind::PostIncrement(_)
            | ExprKind::PostDecrement(_)
            | ExprKind::ArrayLiteralAssoc(_)
            | ExprKind::ArrayLiteralMixed(_)
            | ExprKind::Match { .. }
            | ExprKind::ArrayLiteral(_)
            | ExprKind::ArrayAccess { .. }
            | ExprKind::Ternary { .. }
            | ExprKind::ShortTernary { .. }
            | ExprKind::Throw(_)
            | ExprKind::Cast { .. } => self.infer_basic_expr_type(expr, env),
            ExprKind::FunctionCall { .. }
            | ExprKind::BufferNew { .. }
            | ExprKind::BitNot(_)
            | ExprKind::NullCoalesce { .. }
            | ExprKind::Pipe { .. }
            | ExprKind::Assignment { .. }
            | ExprKind::ConstRef(_)
            | ExprKind::FirstClassCallable(_)
            | ExprKind::Closure { .. }
            | ExprKind::Spread(_)
            | ExprKind::NamedArg { .. }
            | ExprKind::ClosureCall { .. }
            | ExprKind::ExprCall { .. }
            | ExprKind::BinaryOp { .. }
            | ExprKind::InstanceOf { .. }
            | ExprKind::NewObject { .. }
            | ExprKind::NewGeneric { .. }
            | ExprKind::Clone(_)
            | ExprKind::NewDynamic { .. }
            | ExprKind::NewDynamicObject { .. }
            | ExprKind::PropertyAccess { .. }
            | ExprKind::DynamicPropertyAccess { .. }
            | ExprKind::NullsafePropertyAccess { .. }
            | ExprKind::NullsafeDynamicPropertyAccess { .. }
            | ExprKind::StaticPropertyAccess { .. }
            | ExprKind::DynamicStaticPropertyAccess { .. }
            | ExprKind::MethodCall { .. }
            | ExprKind::NullsafeMethodCall { .. }
            | ExprKind::NullsafeDynamicMethodCall { .. }
            | ExprKind::StaticMethodCall { .. }
            | ExprKind::This
            | ExprKind::PtrCast { .. }
            | ExprKind::ClassConstant { .. }
            | ExprKind::ObjectClassName { .. }
            | ExprKind::ScopedConstantAccess { .. }
            | ExprKind::DynamicScopedConstantAccess { .. }
            | ExprKind::NewScopedObject { .. }
            | ExprKind::Yield { .. }
            | ExprKind::YieldFrom(_)
            | ExprKind::MagicConstant(_) =>
                self.infer_call_or_object_expr_type(expr, env),
        }
    }
    /// Returns a variable type, allowing dynamic eval-created locals after an eval barrier.
    fn variable_type_or_eval_dynamic(
        &self,
        name: &str,
        span: Span,
        env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        env.get(name)
            .map(|ty| self.binding_read_type(name, ty, env))
            .or_else(|| self.globals_alias_type(name))
            .or_else(|| self.eval_barrier_active.then_some(PhpType::Mixed))
            .ok_or_else(|| {
                CompileError::new(
                    span,
                    &format!("Undefined variable: {}", crate::globals_array::display_name(name)),
                )
            })
    }

    /// Returns the storage type of a literal-key `$GLOBALS` alias.
    ///
    /// Ordinary globals use boxed `Mixed` storage; request superglobal aliases preserve their
    /// associative-array contract. An absent literal key remains gradual instead of becoming a
    /// compile-time undefined-variable error, matching PHP's runtime global creation semantics.
    fn globals_alias_type(&self, name: &str) -> Option<PhpType> {
        let target = crate::globals_array::alias_target(name)?;
        if crate::superglobals::is_superglobal(target) {
            return Some(crate::superglobals::superglobal_type());
        }
        Some(PhpType::Mixed)
    }

    /// Merges ordinary elements and spread values for a literal that may carry string keys.
    ///
    /// `scanned_sources` holds, in order, the results for the spread sources the caller's
    /// hash-spread scan typed already: always a leading run of the literal's spreads, up to the
    /// first hash source. Those results are reused, so no spread source is typed twice; typing
    /// it again doubled the work at every level of a nested literal.
    fn assoc_spread_literal_value_type(
        &mut self,
        elems: &[Expr],
        scanned_sources: Vec<Result<PhpType, CompileError>>,
        env: &TypeEnv,
    ) -> PhpType {
        let mut scanned_sources = scanned_sources.into_iter();
        let mut value_ty = PhpType::Never;
        for elem in elems {
            let next = match &elem.kind {
                ExprKind::Spread(inner) => {
                    match scanned_sources
                        .next()
                        .unwrap_or_else(|| self.infer_type(inner, env))
                    {
                        Ok(PhpType::Array(elem)) => *elem,
                        Ok(PhpType::AssocArray { value, .. }) => *value,
                        _ => PhpType::Mixed,
                    }
                }
                _ => self.infer_type(elem, env).unwrap_or(PhpType::Mixed),
            };
            if matches!(value_ty, PhpType::Never) {
                value_ty = next;
            } else if value_ty != next {
                // Pointers and `null` share one pointer-word element.
                value_ty = crate::types::merge_pointer_elements(&value_ty, &next)
                    .unwrap_or(PhpType::Mixed);
            }
        }
        if matches!(value_ty, PhpType::Never) {
            PhpType::Mixed
        } else {
            value_ty
        }
    }

    /// Returns the return type of the `offsetGet` method for `class_name`,
    /// or `Mixed` if no `offsetGet` method is found.
    ///
    /// Looks up `offsetGet` in the class's method table first, then falls back
    /// to the `ArrayAccess` interface. Used when indexing an `Object` that
    /// implements `ArrayAccess`.
    fn array_access_offset_get_type(&self, class_name: &str) -> PhpType {
        if crate::types::builtin_classes::has_native_dimensions(class_name, &self.classes) {
            return PhpType::Union(vec![PhpType::Object(class_name.to_string()), PhpType::Void]);
        }
        self.classes
            .get(class_name)
            .and_then(|class_info| class_info.methods.get("offsetget"))
            .map(|sig| sig.return_type.clone())
            .or_else(|| {
                self.interfaces
                    .get("ArrayAccess")
                    .and_then(|interface_info| interface_info.methods.get("offsetget"))
                    .map(|sig| sig.return_type.clone())
            })
            .unwrap_or(PhpType::Mixed)
    }

    /// Infers a match/ternary arm result type for branch merging. Throw arms
    /// produce no value, so their checker type (`Void`, shared with `null`) is
    /// normalized to `Never` here: the merge must distinguish "arm never yields"
    /// (defer to the other arms) from "arm yields null" (keep the merge nullable).
    fn match_arm_result_type(
        &mut self,
        result: &Expr,
        env: &TypeEnv,
    ) -> Result<PhpType, CompileError> {
        let ty = self.infer_type(result, env)?;
        if matches!(result.kind, ExprKind::Throw(_)) {
            return Ok(PhpType::Never);
        }
        Ok(ty)
    }
}

/// Returns `true` if `index` is a valid string offset index for a string receiver.
///
/// A valid index is an integer or float type, or a string literal whose value
/// can be parsed as a PHP string offset (e.g. `"0"`, `"-1"`, `"10"`). Shared by string offset
/// reads and writes (`$s[$i] = $v`), so both accept the same offsets.
pub(crate) fn is_valid_string_offset_index(index: &Expr, idx_ty: &PhpType) -> bool {
    *idx_ty == PhpType::Int
        || *idx_ty == PhpType::Float
        // A boxed offset is decided at runtime, and a union IS boxed — `int|float`, what an
        // incremented counter carries, reaches `$s[$i]` in several preludes. Refusing it while
        // accepting `mixed` would make the narrower type the stricter one.
        || matches!(idx_ty.codegen_repr(), PhpType::Mixed)
        || matches!(
            &index.kind,
            ExprKind::StringLiteral(value)
                if crate::types::parse_php_string_offset_literal(value).is_some()
        )
}

/// Removes null and false from the arm a short ternary selects only when truthy.
fn truthy_short_ternary_type(checker: &Checker, ty: PhpType) -> PhpType {
    match ty {
        PhpType::Void | PhpType::False => PhpType::Never,
        PhpType::Union(members) => {
            let members: Vec<_> = members.into_iter()
                .filter(|ty| !matches!(ty, PhpType::Void | PhpType::False)).collect();
            if members.is_empty() { PhpType::Never } else { checker.normalize_union_type(members) }
        }
        other => other,
    }
}

/// Merges two match arm result types: identical arms keep their type,
/// `Never`-typed arms (`throw`, normalized at the call site) defer to the
/// other arm's type, `Void`-typed arms (checker `null`) keep the merge
/// nullable so the null arm's value survives return-type-driven coercion.
/// Array pairs widen their element types while keeping the array container; array/false pairs
/// retain the declared PHP sentinel union instead of collapsing to bare Mixed.
/// Object pairs, including supported `false`/null sentinels, retain a normalized
/// union so declared object-union returns and member validation remain precise;
/// every other heterogeneous pair widens to `Mixed` so each arm's runtime value
/// survives instead of being coerced to the first arm's type.
fn merge_match_arm_result_type(checker: &Checker, acc: PhpType, next: PhpType) -> PhpType {
    if acc == next {
        return acc;
    }
    if acc == PhpType::Never {
        return next;
    }
    if next == PhpType::Never {
        return acc;
    }
    if acc == PhpType::Void {
        return nullable_match_arm_type(next);
    }
    if next == PhpType::Void {
        return nullable_match_arm_type(acc);
    }
    if let Some(merged) = merge_array_branch_types(&acc, &next) {
        return merged;
    }
    if matches!(acc, PhpType::Array(_) | PhpType::AssocArray { .. })
        && next == PhpType::False
        || matches!(next, PhpType::Array(_) | PhpType::AssocArray { .. })
            && acc == PhpType::False
    {
        return checker.normalize_union_type(vec![acc, next]);
    }
    if object_union_match_arm_type(&acc) && object_union_match_arm_type(&next) {
        return merge_object_union_match_arm_types(checker, acc, next);
    }
    PhpType::Mixed
}

/// Merges two array branch types elementwise so a heterogeneous `match`/ternary/`?:`/`??`
/// merge stays an array instead of collapsing to bare `Mixed`.
///
/// The checker and lowering share `PhpType::widen_array_branch_element`, so
/// empty-array placeholders defer to populated branches while real element-type
/// disagreements widen to `Mixed`. This keeps the result valid for by-ref `array`
/// parameters, array builtins, and spread. Returns `None` for pairs outside the
/// indexed/indexed or associative/associative shapes, leaving the caller's existing
/// object-union and `Mixed` handling untouched.
fn merge_array_branch_types(acc: &PhpType, next: &PhpType) -> Option<PhpType> {
    match (acc, next) {
        (PhpType::Array(acc_elem), PhpType::Array(next_elem)) => Some(PhpType::Array(Box::new(
            PhpType::widen_array_branch_element(
                (**acc_elem).clone(),
                (**next_elem).clone(),
            ),
        ))),
        (
            PhpType::AssocArray {
                key: acc_key,
                value: acc_value,
            },
            PhpType::AssocArray {
                key: next_key,
                value: next_value,
            },
        ) => Some(PhpType::AssocArray {
            key: Box::new(PhpType::widen_array_branch_element(
                (**acc_key).clone(),
                (**next_key).clone(),
            )),
            value: Box::new(PhpType::widen_array_branch_element(
                (**acc_value).clone(),
                (**next_value).clone(),
            )),
        }),
        _ => None,
    }
}

/// Joins the non-null value and default types of `??`.
///
/// Array pairs use the same elementwise branch join as `match` and ternaries.
///
/// Every other pair goes through [`null_coalesce_merge_type`] rather than
/// `wider_type_syntactic`. `??` is not a widening: both arms are reachable, so a
/// join that answers with ONE arm's type describes the other arm wrongly. The
/// coercion order `wider_type_syntactic` implements is right for the operators
/// that own it (a binary `+` really does coerce its operands to one type) and
/// wrong here — `$m[$k] ?? 'MISS'` over a float map would have been typed `Str`,
/// so a hit was read back through a string representation. When the two arms have
/// no common type, `Mixed` is the honest answer: it keeps the value boxed with its
/// tag, and both arms survive.
///
/// Object operands merge the way the two branches of a ternary do: `?Contract ?? new
/// Implementation()` is a `Contract`, since one side already accepts the other, and two
/// unrelated implementations stay a union of both rather than widening to `mixed` (#822).
/// An arm that already mixes an object with a scalar keeps that union too, so
/// `?(Contract|int) ?? new Implementation()` is `Contract|int` (#1463).
fn merge_null_coalesce_result_type(checker: &Checker, value: PhpType, default: PhpType) -> PhpType {
    if object_union_match_arm_type(&value) && object_union_match_arm_type(&default) {
        return merge_object_union_match_arm_types(checker, value, default);
    }
    if let Some(merged) = null_coalesce::merge_object_scalar_union_types(checker, &value, &default)
    {
        return merged;
    }
    merge_null_coalesce_value_types(value, default)
}

/// Joins `??` operands that are not both objects: arrays elementwise, everything else through
/// [`null_coalesce_merge_type`].
fn merge_null_coalesce_value_types(value: PhpType, default: PhpType) -> PhpType {
    merge_array_branch_types(&value, &default)
        .unwrap_or_else(|| null_coalesce_merge_type(&value, &default))
}

/// Joins object/sentinel branch types at their existing compatible supertype
/// when one accepts the other, otherwise retaining a normalized union. A null
/// member from either side is restored after comparing the non-null members.
fn merge_object_union_match_arm_types(
    checker: &Checker,
    acc: PhpType,
    next: PhpType,
) -> PhpType {
    let nullable = Checker::union_contains_void(&acc) || Checker::union_contains_void(&next);
    let acc_object = checker.strip_void_from_union(&acc);
    let next_object = checker.strip_void_from_union(&next);
    let merged = if checker.type_accepts(&acc_object, &next_object) {
        acc_object
    } else if checker.type_accepts(&next_object, &acc_object) {
        next_object
    } else {
        checker.normalize_union_type(vec![acc_object, next_object])
    };
    if nullable {
        nullable_match_arm_type(merged)
    } else {
        merged
    }
}

/// Returns whether a branch type contains only concrete objects plus supported
/// `false`/null sentinel members, which can be preserved as a checker-level
/// union even though codegen materializes it through boxed `Mixed` storage.
fn object_union_match_arm_type(ty: &PhpType) -> bool {
    match ty {
        PhpType::Object(_) | PhpType::False => true,
        PhpType::Union(members) => members
            .iter()
            .all(|member| matches!(member, PhpType::Object(_) | PhpType::False | PhpType::Void)),
        _ => false,
    }
}

/// Widens a match arm type to also admit PHP null, for merges where another
/// arm is a `null` literal.
fn nullable_match_arm_type(ty: PhpType) -> PhpType {
    match ty {
        PhpType::Mixed => PhpType::Mixed,
        PhpType::Union(members) if members.contains(&PhpType::Void) => PhpType::Union(members),
        PhpType::Union(mut members) => {
            members.push(PhpType::Void);
            PhpType::Union(members)
        }
        other => PhpType::Union(vec![other, PhpType::Void]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two indexed arrays with divergent element types must merge to `array<mixed>`
    /// (issue #587), keeping the branch result usable as an array.
    #[test]
    fn test_merge_array_branch_types_widens_heterogeneous_indexed() {
        let merged = merge_array_branch_types(
            &PhpType::Array(Box::new(PhpType::Int)),
            &PhpType::Array(Box::new(PhpType::Str)),
        );
        assert_eq!(merged, Some(PhpType::Array(Box::new(PhpType::Mixed))));
    }

    /// Two associative arrays whose value types differ must widen elementwise to
    /// `array<string, mixed>` rather than collapsing to bare `Mixed`.
    #[test]
    fn test_merge_array_branch_types_widens_heterogeneous_assoc() {
        let merged = merge_array_branch_types(
            &PhpType::AssocArray {
                key: Box::new(PhpType::Str),
                value: Box::new(PhpType::Int),
            },
            &PhpType::AssocArray {
                key: Box::new(PhpType::Str),
                value: Box::new(PhpType::Str),
            },
        );
        assert_eq!(
            merged,
            Some(PhpType::AssocArray {
                key: Box::new(PhpType::Str),
                value: Box::new(PhpType::Mixed),
            })
        );
    }

    /// Arrays that agree on their element type keep it (the `widen` no-op), so the
    /// fix never over-widens a homogeneous merge.
    #[test]
    fn test_merge_array_branch_types_keeps_shared_element() {
        let merged = merge_array_branch_types(
            &PhpType::Array(Box::new(PhpType::Int)),
            &PhpType::Array(Box::new(PhpType::Int)),
        );
        assert_eq!(merged, Some(PhpType::Array(Box::new(PhpType::Int))));
    }

    /// An empty array's `Never` element placeholder contributes no value and must
    /// defer to the populated branch, matching merge-temp storage.
    #[test]
    fn test_merge_array_branch_types_keeps_populated_element_against_empty() {
        let merged = merge_array_branch_types(
            &PhpType::Array(Box::new(PhpType::Never)),
            &PhpType::Array(Box::new(PhpType::Int)),
        );
        assert_eq!(merged, Some(PhpType::Array(Box::new(PhpType::Int))));
    }

    /// A real null element is not an empty-array placeholder, so null/int
    /// alternatives require boxed `Mixed` elements.
    #[test]
    fn test_merge_array_branch_types_widens_null_and_int_elements() {
        let merged = merge_array_branch_types(
            &PhpType::Array(Box::new(PhpType::Void)),
            &PhpType::Array(Box::new(PhpType::Int)),
        );
        assert_eq!(merged, Some(PhpType::Array(Box::new(PhpType::Mixed))));
    }

    /// Null coalescing uses the same array-specific join instead of letting the
    /// left element type win through the syntactic fallback.
    #[test]
    fn test_merge_null_coalesce_result_type_widens_array_elements() {
        let merged = merge_null_coalesce_value_types(
            PhpType::Array(Box::new(PhpType::Int)),
            PhpType::Array(Box::new(PhpType::Str)),
        );
        assert_eq!(merged, PhpType::Array(Box::new(PhpType::Mixed)));
    }

    /// An indexed-vs-associative mix is not covered by the elementwise rule and must
    /// return `None`, matching the lowering side and preserving `Mixed` handling.
    #[test]
    fn test_merge_array_branch_types_rejects_indexed_assoc_mix() {
        let merged = merge_array_branch_types(
            &PhpType::Array(Box::new(PhpType::Int)),
            &PhpType::AssocArray {
                key: Box::new(PhpType::Int),
                value: Box::new(PhpType::Str),
            },
        );
        assert_eq!(merged, None);
    }

    /// Non-array pairs (scalars, objects, `null`) must return `None` so scalar unions,
    /// object unions, and nullable merges are left to their existing handling.
    #[test]
    fn test_merge_array_branch_types_rejects_non_array() {
        assert_eq!(merge_array_branch_types(&PhpType::Int, &PhpType::Str), None);
        assert_eq!(
            merge_array_branch_types(
                &PhpType::Object("A".to_string()),
                &PhpType::Object("B".to_string())
            ),
            None
        );
        assert_eq!(
            merge_array_branch_types(&PhpType::Array(Box::new(PhpType::Int)), &PhpType::Void),
            None
        );
    }
}

impl Checker {

    /// Rejects `++` / `--` on a `string` local whose storage cannot be boxed to `Mixed`.
    ///
    /// The operator can retype its target (`"9"++` is `int(10)`), which elephc implements by
    /// giving the local boxed `Mixed` frame storage. Two storage shapes cannot take that
    /// contract: a by-reference parameter aliases a caller slot whose declared `string` type
    /// the callee must not change, and a `static` local's initializer writes its symbol with
    /// the declared `string` representation before any boxing store runs. Both are rejected
    /// here so the program gets a source-level diagnostic instead of a backend error or a
    /// silently wrong value.
    fn reject_unboxable_string_incdec(
        &self,
        name: &str,
        span: Span,
    ) -> Result<(), CompileError> {
        let storage = if self.active_ref_params.contains(name) {
            "a by-reference parameter"
        } else if self.active_statics.contains(name) {
            "a static local"
        } else {
            return Ok(());
        };
        Err(CompileError::new(
            span,
            &format!(
                "Cannot increment/decrement ${} of type string: it is {}, and PHP's string \
                 increment can change the value's type (\"9\"++ is int(10)), which that \
                 storage cannot hold. Copy it into a plain local first.",
                name, storage
            ),
        ))
    }

    /// Rejects native object counters whose referenced or static storage cannot change shape.
    fn reject_unboxable_native_incdec(&self, name: &str, ty: &PhpType, span: Span) -> Result<(), CompileError> {
        let storage = if self.active_ref_params.contains(name) { "a by-reference parameter" }
            else if self.active_statics.contains(name) { "a static local" }
            else { return Ok(()); };
        Err(CompileError::new(span, &format!(
            "Cannot increment/decrement ${name} of type {ty}: it is {storage}, and the native operator replaces the object with a number, which that storage cannot hold. Copy it into a plain local first.",
        )))
    }

    /// Records that `name` is a local whose `++` / `--` can RETYPE it, in the function-like
    /// scope currently being checked.
    ///
    /// Two reasons, one contract. A `string` target changes type outright — `"9"++` is
    /// `int(10)` — and an `int` target promotes at the overflow boundary, where
    /// `PHP_INT_MAX++` is `float(9.223372036854776E+18)` in php-src and in elephc.
    ///
    /// EIR lowering reads this contract (through `CheckResult::string_incdec_locals`) and
    /// gives the local boxed `Mixed` frame storage from its first store. Without it the
    /// slot only widens at the increment, and every earlier or later concretely typed read
    /// of the same slot reads the wrong representation: the string case leaked one heap
    /// block per read, and the int case TRUNCATED the promoted float back into the raw
    /// slot, so `for ($i = PHP_INT_MAX - 1; …; $i++)` wrapped to the negative minimum.
    ///
    /// The cost is recovered by `checked_int_sink`, which narrows the slot back to `I64`
    /// when every access to it observes an int — measured: an ordinary counter loop keeps a
    /// raw slot and an `ichecked_add_to_int`, while a loop whose counter reaches `var_dump`
    /// keeps the box and prints php's float.
    fn record_string_incdec_local(&mut self, name: &str) {
        self.string_incdec_locals
            .insert((self.current_loop_storage_scope.clone(), name.to_string()));
    }
}
